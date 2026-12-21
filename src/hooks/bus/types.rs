//! 脑体神经总线核心类型与契约（Brain-Body Bus · RFC 24 / v1.4 B1）
//!
//! 统一复用微内核 [`agent_body_sdk::ActionEnvelope`] 与 [`crate::body::AgentIdentity`]，
//! 为异构客户端接入面（NativeHook / MCP Gateway / Shell Shim / Optional LSP & LLM Proxy）
//! 提供单一内部 ABI 与声明式能力矩阵。

use std::collections::BTreeMap;

use agent_body_sdk::{ActionEnvelope, CallerIdentity, PolicyDecision};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::body::AgentIdentity;
use crate::hooks::bridge_clients::BridgeClient;

/// 客户端物理拦截强制力分级
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnforcementTier {
    /// 具备原生 Hook、MCP Gateway 或 LLM Proxy 主动强制拦截能力
    ActiveEnforced,
    /// 通过 Shell Shim 或 Git Hook 等薄垫片实现边界强制拦截
    EnforcedViaShim,
    /// 仅依赖提示词 / Rules / SKILL 等软性概率约束
    SoftRulesOnly,
}

impl EnforcementTier {
    /// 返回总线标准分级字符串
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::ActiveEnforced => "active_enforced",
            Self::EnforcedViaShim => "enforced_via_shim",
            Self::SoftRulesOnly => "soft_rules_only",
        }
    }

    /// 返回与 `SovereignLedgerEngine` 对齐的分级字符串
    pub const fn as_ledger_str(&self) -> &'static str {
        match self {
            Self::ActiveEnforced => "os_pretool_hook",
            Self::EnforcedViaShim => "enforced_via_shim",
            Self::SoftRulesOnly => "soft_rules_only",
        }
    }
}

/// 声明式客户端物理拦截能力矩阵（取代按客户端名硬编码分支）
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientCapabilityProfile {
    pub client_id: String,
    pub native_hook: bool,
    pub mcp_gateway: bool,
    pub shell_shim: bool,
    pub git_hook: bool,
    pub lsp_bridge: bool,
    pub llm_proxy: bool,
    pub soft_rules_only: bool,
}

impl ClientCapabilityProfile {
    /// 诚实分级：区分真实强制拦截力与软规则引导
    pub fn enforcement_tier(&self) -> EnforcementTier {
        if self.native_hook || self.mcp_gateway || self.llm_proxy {
            EnforcementTier::ActiveEnforced
        } else if self.shell_shim || self.git_hook {
            EnforcementTier::EnforcedViaShim
        } else {
            EnforcementTier::SoftRulesOnly
        }
    }

    /// 返回已知原生桥接客户端的默认声明式能力画像
    pub fn for_bridge_client(client: BridgeClient) -> Self {
        match client {
            BridgeClient::Agy
            | BridgeClient::Claude
            | BridgeClient::Cursor
            | BridgeClient::Hermes => Self {
                client_id: client.as_str().to_string(),
                native_hook: true,
                soft_rules_only: false,
                ..Self::default()
            },
            BridgeClient::Codex => Self {
                client_id: "codex".to_string(),
                native_hook: false,
                soft_rules_only: true,
                ..Self::default()
            },
        }
    }

    /// 按客户端名称或别名解析能力画像；未知客户端默认降级为 `soft_rules_only`
    pub fn for_client_id(raw: &str) -> Self {
        let normalized = raw.trim().to_ascii_lowercase();
        match normalized.as_str() {
            "agy" | "antigravity" => Self::for_bridge_client(BridgeClient::Agy),
            "claude" | "claude-code" | "claudecode" => {
                Self::for_bridge_client(BridgeClient::Claude)
            }
            "cursor" => Self::for_bridge_client(BridgeClient::Cursor),
            "codex" | "openai-codex" => Self::for_bridge_client(BridgeClient::Codex),
            "hermes" | "hermes-agent" => Self::for_bridge_client(BridgeClient::Hermes),
            "git" | "githook" | "git-hook" => Self {
                client_id: "git".to_string(),
                git_hook: true,
                soft_rules_only: false,
                ..Self::default()
            },
            other => Self {
                client_id: if other.is_empty() {
                    "unknown".to_string()
                } else {
                    other.to_string()
                },
                soft_rules_only: true,
                ..Self::default()
            },
        }
    }

    fn recompute_soft_rules_only(&mut self) {
        self.soft_rules_only =
            !(self.native_hook || self.mcp_gateway || self.shell_shim || self.git_hook || self.llm_proxy);
    }

    pub fn with_mcp_gateway(mut self, enabled: bool) -> Self {
        self.mcp_gateway = enabled;
        self.recompute_soft_rules_only();
        self
    }

    pub fn with_shell_shim(mut self, enabled: bool) -> Self {
        self.shell_shim = enabled;
        self.recompute_soft_rules_only();
        self
    }

    pub fn with_git_hook(mut self, enabled: bool) -> Self {
        self.git_hook = enabled;
        self.recompute_soft_rules_only();
        self
    }

    pub fn with_lsp_bridge(mut self, enabled: bool) -> Self {
        self.lsp_bridge = enabled;
        self.recompute_soft_rules_only();
        self
    }

    pub fn with_llm_proxy(mut self, enabled: bool) -> Self {
        self.llm_proxy = enabled;
        self.recompute_soft_rules_only();
        self
    }
}

/// 脑体总线四条正交原语
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BusPrimitive {
    /// 物理感知与受控召回
    Sense,
    /// 事前反射与硬裁决
    Guard,
    /// 状态落盘与写穿同步
    Commit,
    /// 观测审计与自进化
    Govern,
}

impl BusPrimitive {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Sense => "sense",
            Self::Guard => "guard",
            Self::Commit => "commit",
            Self::Govern => "govern",
        }
    }

    /// 将常见 Hook 事件名映射至总线正交原语
    pub fn from_hook_event(event: &str) -> Self {
        match event.trim().to_ascii_lowercase().as_str() {
            "session_start" | "pre_invocation" | "user_prompt" | "user_prompt_submit" => {
                Self::Sense
            }
            "pre_tool" => Self::Guard,
            "post_tool" | "stop" | "session_end" => Self::Commit,
            _ => Self::Govern,
        }
    }
}

/// 统一总线调用请求（任意 Connector 归一化后的唯一输入）
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BusInvocation {
    pub envelope: ActionEnvelope,
    pub identity: AgentIdentity,
    pub capabilities: ClientCapabilityProfile,
    pub primitive: BusPrimitive,
    pub target: String,
    pub payload: Value,
}

impl BusInvocation {
    /// 构造带合法 [`ActionEnvelope`] 与 [`CallerIdentity`] 映射的总线调用请求
    pub fn new(
        trace_id: impl Into<String>,
        capability: impl Into<String>,
        identity: AgentIdentity,
        capabilities: ClientCapabilityProfile,
        primitive: BusPrimitive,
        target: impl Into<String>,
        payload: Value,
    ) -> Self {
        let trace_raw = trace_id.into();
        let trace = if trace_raw.trim().is_empty() {
            "bus-trace".to_string()
        } else {
            trace_raw
        };
        let cap_raw = capability.into();
        let cap = if cap_raw.trim().is_empty() {
            "bus.invoke".to_string()
        } else {
            cap_raw
        };
        let caller = CallerIdentity {
            caller_id: identity.agent_id.clone(),
            tenant_id: None,
            project_id: payload
                .get("cwd")
                .and_then(|v| v.as_str())
                .map(ToString::to_string),
            env: Some(identity.client.clone()),
            roles: vec![capabilities.enforcement_tier().as_str().to_string()],
            auth_method: "local_connector".to_string(),
            is_loopback: true,
        };
        let envelope = ActionEnvelope::new(trace, cap).with_caller(caller);
        Self {
            envelope,
            identity,
            capabilities,
            primitive,
            target: target.into(),
            payload,
        }
    }
}

/// 统一总线裁决结果（回译给各 Connector 原生协议）
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BusVerdict {
    Allow {
        #[serde(default)]
        annotations: Vec<String>,
    },
    Rewrite {
        updated_payload: Value,
        reason: String,
    },
    Deny {
        code: String,
        reason: String,
        recovery_hint: String,
    },
    Annotate {
        context_patch: String,
    },
}

impl BusVerdict {
    pub fn is_deny(&self) -> bool {
        matches!(self, Self::Deny { .. })
    }

    /// 映射至微内核 [`PolicyDecision`] 裁决语义
    pub fn policy_decision(&self) -> PolicyDecision {
        match self {
            Self::Allow { .. } | Self::Rewrite { .. } | Self::Annotate { .. } => {
                PolicyDecision::Allow
            }
            Self::Deny {
                reason,
                recovery_hint,
                ..
            } => PolicyDecision::Deny {
                reason: format_deny_reason(reason, recovery_hint),
            },
        }
    }

    /// 转换为内部 canonical Hook JSON 响应格式
    pub fn to_canonical_hook_json(&self) -> Value {
        match self {
            Self::Allow { annotations } => {
                if annotations.is_empty() {
                    json!({ "decision": "allow" })
                } else {
                    let joined = annotations.join("\n\n");
                    json!({
                        "decision": "allow",
                        "injectSteps": [{ "systemMessage": { "systemMessage": joined } }],
                    })
                }
            }
            Self::Rewrite {
                updated_payload,
                reason,
            } => {
                json!({
                    "decision": "allow",
                    "overwrite": updated_payload,
                    "reason": reason,
                })
            }
            Self::Deny {
                code,
                reason,
                recovery_hint,
            } => {
                json!({
                    "decision": "deny",
                    "code": code,
                    "reason": format_deny_reason(reason, recovery_hint),
                })
            }
            Self::Annotate { context_patch } => {
                json!({
                    "decision": "allow",
                    "injectSteps": [{ "systemMessage": { "systemMessage": context_patch } }],
                })
            }
        }
    }

    /// 从内部 canonical Hook JSON 响应恢复总线裁决结果
    pub fn from_canonical_hook_json(val: &Value) -> Self {
        let decision = val
            .get("decision")
            .and_then(|v| v.as_str())
            .unwrap_or("allow");
        if matches!(decision, "deny" | "ask") {
            let code = val
                .get("code")
                .and_then(|v| v.as_str())
                .unwrap_or("HOOK_DENY")
                .to_string();
            let raw_reason = val
                .get("reason")
                .and_then(|v| v.as_str())
                .unwrap_or("Blocked by Agent Body")
                .to_string();
            let (reason, recovery_hint) = if let Some((base, hint)) = raw_reason.split_once("\nRecovery: ") {
                (base.to_string(), hint.to_string())
            } else {
                (raw_reason, String::new())
            };
            return Self::Deny {
                code,
                reason,
                recovery_hint,
            };
        }

        if let Some(overwrite) = val.get("overwrite").filter(|v| v.is_object()) {
            let reason = val
                .get("reason")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            return Self::Rewrite {
                updated_payload: overwrite.clone(),
                reason,
            };
        }

        let injected = val
            .get("injectSteps")
            .and_then(|s| s.as_array())
            .and_then(|arr| arr.first())
            .and_then(|step| step.get("systemMessage"))
            .and_then(|sm| sm.get("systemMessage"))
            .and_then(|txt| txt.as_str())
            .map(ToString::to_string);

        if let Some(context_patch) = injected.filter(|s| !s.is_empty()) {
            return Self::Annotate { context_patch };
        }

        Self::Allow {
            annotations: Vec::new(),
        }
    }
}

fn format_deny_reason(reason: &str, recovery_hint: &str) -> String {
    let hint = recovery_hint.trim();
    if hint.is_empty() || reason.contains(hint) {
        reason.to_string()
    } else {
        format!("{reason}\nRecovery: {hint}")
    }
}

/// 反射中间件执行阶段（确定性偏序：`Pre` -> `Post` -> `Observe`）
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MiddlewarePhase {
    Pre,
    Post,
    Observe,
}

/// 单个反射中间件的执行输出
#[derive(Debug, Clone, PartialEq)]
pub enum MiddlewareOutcome {
    Continue,
    Annotate(String),
    ShortCircuit(BusVerdict),
}

/// 反射管线共享上下文
#[derive(Debug, Clone, Default)]
pub struct BusContext {
    pub event: String,
    pub workspace: Option<String>,
    pub annotations: Vec<String>,
    pub metadata: BTreeMap<String, Value>,
    pub trace: Vec<String>,
}

impl BusContext {
    pub fn new(event: impl Into<String>) -> Self {
        Self {
            event: event.into(),
            ..Self::default()
        }
    }
}

/// 接入适配层契约：只负责协议翻译与能力声明，不含业务裁决逻辑
pub trait BrainConnector: Send + Sync {
    fn capability_profile(&self) -> ClientCapabilityProfile;
    fn decode(&self, raw: &Value) -> Result<BusInvocation>;
    fn encode(&self, verdict: &BusVerdict) -> Result<Value>;
}

/// 反射中间件契约：与客户端和传输协议彻底解耦
pub trait ReflexMiddleware: Send + Sync {
    fn name(&self) -> &'static str;
    fn phase(&self) -> MiddlewarePhase;
    fn handle(&self, ctx: &mut BusContext, inv: &BusInvocation) -> MiddlewareOutcome;
}
