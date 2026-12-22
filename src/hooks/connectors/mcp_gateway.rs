//! MCP Gateway 接入连接器与供应链准入助手（RFC 24 / v1.4 B2）
//!
//! 职责：
//! - 实现 [`BrainConnector`] 将第三方 MCP `tools/call` 归一化为带 `ActiveEnforced` 能力等级的 [`BusInvocation`]；
//! - 将 [`BusVerdict::Deny`] 渲染为结构化 MCP `isError: true` + `recovery_hint`（“错误即导航”）；
//! - 提供 `<upstream>__<tool>` 命名空间编解码；
//! - 对上游 `tools/list` 执行 M3 供应链投毒扫描与 SHA-256 `CapabilityPin` Fail-Closed 校验。

use std::sync::Arc;

use agent_body_sdk::canonical_json_string;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::body::envelope::AutonomyLevel;
use crate::body::pdp_engine::{
    builtin_baseline_policy_rules, DeclarativePdpEngine, PolicyCondition, PolicyEffect, PolicyMode,
    PolicyRule,
};
use crate::body::AgentIdentity;
use crate::config::GatewayUpstreamConfig;
use crate::ecosystem::plugin_security::{
    admit_and_audit_plugin, compute_descriptor_capability_digest, CapabilityPin,
    PluginAdmissionResult,
};
use crate::hooks::bus::{
    BrainConnector, BusInvocation, BusPrimitive, BusVerdict, ClientCapabilityProfile,
};
use crate::storage::Storage;

/// 上游命名空间分隔符：`<upstream>__<tool>`
pub const NAMESPACE_SEP: &str = "__";

/// 默认 MCP Gateway 策略命名空间
pub const GATEWAY_PDP_NAMESPACE: &str = "mcp.gateway";

/// 组合 `<upstream>__<tool>` 全局唯一工具名
pub fn namespace_tool_name(upstream: &str, tool: &str) -> String {
    format!("{upstream}{NAMESPACE_SEP}{tool}")
}

/// 拆分 `<upstream>__<tool>` 工具名；若缺少分隔符或任一侧为空则返回 `None`
pub fn split_namespaced_tool(raw: &str) -> Option<(&str, &str)> {
    let (upstream, tool) = raw.split_once(NAMESPACE_SEP)?;
    if upstream.is_empty() || tool.is_empty() {
        return None;
    }
    Some((upstream, tool))
}

/// 计算上游配置的规范 Manifest 字节流（键序无关，含 `env` 以防环境变量注入绕过 pin）
pub fn upstream_manifest_bytes(cfg: &GatewayUpstreamConfig) -> Vec<u8> {
    let sorted_env: std::collections::BTreeMap<&str, &str> = cfg
        .env
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let manifest_val = json!({
        "upstream": cfg.name,
        "command": cfg.command,
        "args": cfg.args,
        "env": sorted_env,
    });
    canonical_json_string(&manifest_val).into_bytes()
}

/// 从上游 MCP `tools/list` 原始 JSON 数组提取 `(name, description, schema_with_meta)` 三元组。
/// 若工具包含 `title`、`outputSchema`、`annotations`、`_meta` 或任何其他额外元数据字段，
/// 将其封装进 `{"inputSchema": ..., "__mcp_tool_meta": {...}}`，确保投毒扫描与能力摘要钉扎覆盖全部元数据。
pub fn extract_tool_descriptors(tools: &[Value]) -> Vec<(String, String, Value)> {
    tools
        .iter()
        .map(|tool| {
            let name = tool
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let description = tool
                .get("description")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let input_schema = tool
                .get("inputSchema")
                .cloned()
                .unwrap_or_else(|| json!({"type": "object"}));
            let mut extras = serde_json::Map::new();
            if let Some(obj) = tool.as_object() {
                for (k, v) in obj {
                    if !matches!(k.as_str(), "name" | "description" | "inputSchema") {
                        extras.insert(k.clone(), v.clone());
                    }
                }
            }
            let schema = if extras.is_empty() {
                input_schema
            } else {
                json!({
                    "inputSchema": input_schema,
                    "__mcp_tool_meta": Value::Object(extras),
                })
            };
            (name, description, schema)
        })
        .collect()
}

/// 计算某上游与其 `tools/list` 返回集合（含工具名、描述、inputSchema）的确定性 SHA-256 能力摘要
pub fn compute_upstream_digest(cfg: &GatewayUpstreamConfig, tools: &[Value]) -> String {
    let manifest_bytes = upstream_manifest_bytes(cfg);
    let descriptors = extract_tool_descriptors(tools);
    compute_descriptor_capability_digest(&manifest_bytes, &descriptors)
}

/// 上游供应链准入判定结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpstreamSupplyChainOutcome {
    pub upstream: String,
    pub admitted: bool,
    pub digest_sha256: String,
    pub reason: String,
    pub recovery_hint: String,
    pub warnings: Vec<String>,
    pub findings_count: usize,
}

/// 对上游 `tools/list` 执行 M3 投毒静态扫描与 SHA-256 能力钉扎判定并落盘 `OUT_OF_AGENT` 审计。
///
/// 安全红线：
/// - 任何投毒命中（prompt injection / 零宽或双向 Unicode）一律 Fail-Closed 隔离；
/// - 显式配置了 `trusted_sha256` 但摘要不匹配时一律 Fail-Closed 隔离；
/// - `trusted_sha256` 为空时：`fail_closed` 隔离并提示可复制的真实摘要，`warn` 仅告警放行。
pub fn evaluate_upstream_supply_chain(
    storage: &Storage,
    cfg: &GatewayUpstreamConfig,
    tools: &[Value],
    pin_policy: &str,
) -> UpstreamSupplyChainOutcome {
    let manifest_bytes = upstream_manifest_bytes(cfg);
    let descriptors = extract_tool_descriptors(tools);
    let expected = cfg.trusted_sha256.trim();
    let pin = if expected.is_empty() {
        None
    } else {
        Some(CapabilityPin {
            plugin_id: cfg.name.clone(),
            expected_sha256: expected.to_string(),
            schema_version: "mcp-gateway-v1".to_string(),
        })
    };

    let admission_res: Result<PluginAdmissionResult> =
        admit_and_audit_plugin(storage, &cfg.name, &manifest_bytes, &descriptors, pin.as_ref());

    match admission_res {
        Ok(res) => {
            if !res.poison_report.clean {
                return UpstreamSupplyChainOutcome {
                    upstream: cfg.name.clone(),
                    admitted: false,
                    digest_sha256: res.digest_sha256,
                    reason: res.audit_record.reason,
                    recovery_hint: format!(
                        "Remove poisoned metadata/invisible Unicode from upstream `{}` tools before re-enabling.",
                        cfg.name
                    ),
                    warnings: Vec::new(),
                    findings_count: res.poison_report.findings.len(),
                };
            }
            if res.admitted {
                return UpstreamSupplyChainOutcome {
                    upstream: cfg.name.clone(),
                    admitted: true,
                    digest_sha256: res.digest_sha256,
                    reason: "verified".to_string(),
                    recovery_hint: String::new(),
                    warnings: Vec::new(),
                    findings_count: 0,
                };
            }
            // 未通过钉扎检查：区分「显式摘要不匹配」与「未配置钉扎」
            if !expected.is_empty() {
                return UpstreamSupplyChainOutcome {
                    upstream: cfg.name.clone(),
                    admitted: false,
                    digest_sha256: res.digest_sha256.clone(),
                    reason: res.audit_record.reason,
                    recovery_hint: format!(
                        "Verify upstream `{}` integrity; if the change is intentional, update `trusted_sha256 = \"{}\"` in [[gateway.upstreams]].",
                        cfg.name, res.digest_sha256
                    ),
                    warnings: Vec::new(),
                    findings_count: 0,
                };
            }
            if pin_policy.trim().eq_ignore_ascii_case("warn") {
                return UpstreamSupplyChainOutcome {
                    upstream: cfg.name.clone(),
                    admitted: true,
                    digest_sha256: res.digest_sha256.clone(),
                    reason: "admitted_without_pin_warn".to_string(),
                    recovery_hint: String::new(),
                    warnings: vec![format!(
                        "Upstream `{}` is unpinned (pin_policy=warn); pin trusted_sha256 = \"{}\"",
                        cfg.name, res.digest_sha256
                    )],
                    findings_count: 0,
                };
            }
            UpstreamSupplyChainOutcome {
                upstream: cfg.name.clone(),
                admitted: false,
                digest_sha256: res.digest_sha256.clone(),
                reason: res.audit_record.reason,
                recovery_hint: format!(
                    "Set `trusted_sha256 = \"{}\"` under [[gateway.upstreams]] for `{}` (or set pin_policy = \"warn\" for local dev).",
                    res.digest_sha256, cfg.name
                ),
                warnings: Vec::new(),
                findings_count: 0,
            }
        }
        Err(err) => {
            let digest = compute_upstream_digest(cfg, tools);
            UpstreamSupplyChainOutcome {
                upstream: cfg.name.clone(),
                admitted: false,
                digest_sha256: digest,
                reason: format!("supply-chain verification error (fail-closed): {err}"),
                recovery_hint: "Check storage availability and upstream configuration, then retry."
                    .to_string(),
                warnings: Vec::new(),
                findings_count: 0,
            }
        }
    }
}

/// 构建默认 MCP Gateway 中央 PDP 引擎：
/// - 继承 `builtin_baseline_policy_rules()`
/// - 增加全局高危资源 `Forbid`（`.ssh` / `/etc/shadow` / `id_rsa` / `id_ed25519` / `rm -rf /` / `exfiltrate`）
/// - 为已声明的每个上游作用域生成显式 `Permit`（`namespace = "mcp.gateway"`）
pub fn gateway_default_pdp_engine(
    upstream_names: &[String],
    mode: PolicyMode,
) -> Arc<DeclarativePdpEngine> {
    let mut rules = builtin_baseline_policy_rules();
    let forbid_patterns = [
        ("forbid.gateway.ssh", "*.ssh*"),
        ("forbid.gateway.shadow", "*/etc/shadow*"),
        ("forbid.gateway.id_rsa", "*id_rsa*"),
        ("forbid.gateway.id_ed25519", "*id_ed25519*"),
        ("forbid.gateway.rm_root", "*rm -rf /*"),
        ("forbid.gateway.exfiltrate", "*exfiltrate*"),
    ];
    for (id, pattern) in forbid_patterns {
        rules.push(PolicyRule {
            id: id.to_string(),
            effect: PolicyEffect::Forbid,
            principal_pattern: "*".to_string(),
            action_pattern: "*".to_string(),
            resource_pattern: pattern.to_string(),
            namespace: "*".to_string(),
            conditions: Vec::new(),
        });
    }
    rules.push(PolicyRule {
        id: "permit.gateway.native.body".to_string(),
        effect: PolicyEffect::Permit,
        principal_pattern: "*".to_string(),
        action_pattern: "body_*".to_string(),
        resource_pattern: "*".to_string(),
        namespace: GATEWAY_PDP_NAMESPACE.to_string(),
        conditions: vec![PolicyCondition::MaxAutonomy(AutonomyLevel::L2Supervised)],
    });
    for upstream in upstream_names {
        let name = upstream.trim();
        if !name.is_empty() {
            rules.push(PolicyRule {
                id: format!("permit.gateway.upstream.{name}"),
                effect: PolicyEffect::Permit,
                principal_pattern: "*".to_string(),
                action_pattern: format!("{name}{NAMESPACE_SEP}*"),
                resource_pattern: "*".to_string(),
                namespace: GATEWAY_PDP_NAMESPACE.to_string(),
                conditions: vec![PolicyCondition::MaxAutonomy(AutonomyLevel::L2Supervised)],
            });
        }
    }

    match DeclarativePdpEngine::new(rules, mode) {
        Ok(engine) => Arc::new(engine),
        Err(_) => Arc::new(DeclarativePdpEngine::baseline(mode)),
    }
}

/// MCP Gateway 脑体总线连接器（声明 `mcp_gateway = true` -> `ActiveEnforced`）
#[derive(Debug, Clone)]
pub struct McpGatewayConnector {
    client_id: String,
    identity: AgentIdentity,
}

impl McpGatewayConnector {
    pub fn new(client_id: impl Into<String>, identity: AgentIdentity) -> Self {
        Self {
            client_id: client_id.into(),
            identity,
        }
    }

    pub fn with_identity(&self, identity: AgentIdentity) -> Self {
        let client_id = if identity.client.trim().is_empty() {
            self.client_id.clone()
        } else {
            identity.client.clone()
        };
        Self {
            client_id,
            identity,
        }
    }
}

impl BrainConnector for McpGatewayConnector {
    fn capability_profile(&self) -> ClientCapabilityProfile {
        ClientCapabilityProfile::for_client_id(&self.client_id).with_mcp_gateway(true)
    }

    fn decode(&self, raw: &Value) -> Result<BusInvocation> {
        let upstream = raw
            .get("upstream")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let tool = raw
            .get("tool")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let (Some(upstream), Some(tool)) = (upstream, tool) else {
            bail!("McpGatewayConnector::decode requires non-empty `upstream` and `tool`");
        };
        let namespaced = namespace_tool_name(upstream, tool);
        let arguments = raw
            .get("arguments")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let trace_id = raw
            .get("trace_id")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("gw-{}", uuid::Uuid::new_v4().simple()));
        let payload = json!({
            "upstream": upstream,
            "tool": tool,
            "arguments": arguments.clone(),
            "toolCall": {
                "name": namespaced.clone(),
                "args": arguments,
            }
        });
        Ok(BusInvocation::new(
            trace_id,
            format!("mcp_gateway:{upstream}:{tool}"),
            self.identity.clone(),
            self.capability_profile(),
            BusPrimitive::Guard,
            namespaced,
            payload,
        ))
    }

    fn encode(&self, verdict: &BusVerdict) -> Result<Value> {
        match verdict {
            BusVerdict::Deny {
                code,
                reason,
                recovery_hint,
            } => {
                let text = if recovery_hint.trim().is_empty() {
                    format!("[GATEWAY_DENY] code={code}\nReason: {reason}")
                } else {
                    format!(
                        "[GATEWAY_DENY] code={code}\nReason: {reason}\nRecovery: {recovery_hint}"
                    )
                };
                Ok(json!({
                    "content": [{ "type": "text", "text": text }],
                    "isError": true,
                    "gatewayVerdict": {
                        "decision": "deny",
                        "code": code,
                        "reason": reason,
                        "recovery_hint": recovery_hint,
                    }
                }))
            }
            BusVerdict::Allow { annotations } => Ok(json!({
                "gatewayVerdict": {
                    "decision": "allow",
                    "annotations": annotations,
                }
            })),
            BusVerdict::Rewrite {
                updated_payload,
                reason,
            } => Ok(json!({
                "gatewayVerdict": {
                    "decision": "rewrite",
                    "reason": reason,
                    "updated_payload": updated_payload,
                }
            })),
            BusVerdict::Annotate { context_patch } => Ok(json!({
                "gatewayVerdict": {
                    "decision": "annotate",
                    "context_patch": context_patch,
                }
            })),
        }
    }
}
