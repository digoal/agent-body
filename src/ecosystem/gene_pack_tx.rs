//! 四级现实事务状态机 (`RealityTransactionEngine` · RFC 27)
//!
//! 在不新增任何 SQLite 表与核心 SPI 的前提下，将外部工具调用纳入 `R0~R3` 确定性现实事务代数：
//! - `R0Snapshot`：只读快照直通；
//! - `R1ShadowDryRun`：强制会话内同目标 `record_stage`（如 `EXPLAIN` / `dry_run=true`）前置预演证据；
//! - `R2SagaCompensate`：前置提取参数并将脱敏后的确定性逆向补偿计划落盘至 `kernel_event_log(stream="reality_saga")`；
//! - `R3BoundIrreversible`：`session_taint` 污点会话熔断 + 绑定 `canonical_payload_sha256` 的一次性带外 `approval_token` 原子消费；
//! - `Post-Flight`：执行 `OutcomeVerifier` 断言、签发防篡改 `WorkOrderReceipt` 并沉降零 Token `hook_telemetry`。

use std::collections::BTreeMap;

use agent_body_sdk::{
    canonical_json_string, EventQueryFilter, KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION,
};
use anyhow::{Context, Result};
use chrono::Utc;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use crate::benchmark::provenance::sha256_hex;
use crate::body::approval::{
    canonical_payload_sha256, consume_approval_token_bound_at, APPROVAL_AGENT_MISMATCH,
    APPROVAL_PAYLOAD_MISMATCH,
};
use crate::body::work_receipt::{
    generate_work_receipt, GenerateWorkReceiptInput, WorkOrderReceipt,
};
use crate::config::Config;
use crate::ecosystem::gene_pack::{
    CompensatorSpec, DomainGuardSpec, GenePackManifest, GuardVerdictKind, OutcomeVerifierSpec,
    ReversibilityTier, REALITY_SAGA_STREAM, REALITY_STAGE_STREAM,
};
use crate::hooks::prescription::truncate_utf8_bytes;
use crate::hooks::session_taint::{load_json_live, SessionTaintState, TAINT_TTL_SECS};
use crate::hooks::telemetry_sink::{
    record_hook_telemetry_with_storage_best_effort, HookTelemetryEvent,
};
use crate::scanner::redactor::SecretRedactor;
use crate::storage::canonical::CANONICAL_AUDIT_SOURCE;
use crate::storage::Storage;

const MAX_TELEMETRY_DETAIL_BYTES: usize = 240;

#[derive(Debug, Clone)]
pub struct RealityTxRequest<'a> {
    pub session_id: &'a str,
    pub upstream: &'a str,
    pub tool_name: &'a str,
    pub arguments: &'a Value,
    pub agent_id: &'a str,
    pub brain_client: &'a str,
    pub session_tainted: bool,
    pub ticket_ref: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RealitySagaPlan {
    pub saga_id: String,
    pub session_id: String,
    pub pack_id: String,
    pub rule_id: String,
    pub compensator_id: String,
    pub upstream: String,
    pub forward_tool: String,
    pub inverse_tool: String,
    pub inverse_command: String,
    pub extracted_params: BTreeMap<String, String>,
    pub max_window_secs: u64,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub enum RealityPreDecision {
    Allow {
        tier: ReversibilityTier,
        matched_pack_id: Option<String>,
        matched_rule_id: Option<String>,
        is_stage_only: bool,
        staged_target: Option<String>,
        saga_plan: Option<Box<RealitySagaPlan>>,
        consumed_approval_hash: Option<String>,
    },
    Block {
        pack_id: String,
        rule_id: String,
        tier: ReversibilityTier,
        code: String,
        reason: String,
        prescription: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RealityPostOutcome {
    pub verified: bool,
    pub checked_verifiers: usize,
    pub violations: Vec<String>,
    pub work_receipt: Option<WorkOrderReceipt>,
}

/// 四级现实事务执行引擎（线程安全、无锁只读持有已校验的基因包清单）
#[derive(Debug, Clone, Default)]
pub struct RealityTransactionEngine {
    packs: Vec<GenePackManifest>,
}

impl RealityTransactionEngine {
    pub fn new(packs: Vec<GenePackManifest>) -> Result<Self> {
        for pack in &packs {
            pack.validate()?;
        }
        Ok(Self { packs })
    }

    pub fn is_empty(&self) -> bool {
        self.packs.is_empty()
    }

    pub fn packs(&self) -> &[GenePackManifest] {
        &self.packs
    }

    /// 检查给定会话在当前 `Config` 下是否携带活跃不可信/敏感污点 (`session_taint`)
    pub fn is_session_tainted(cfg: &Config, session_id: &str) -> bool {
        let now_epoch = Utc::now().timestamp();
        load_json_live::<SessionTaintState>(
            cfg,
            "session_taint",
            session_id,
            TAINT_TTL_SECS,
            now_epoch,
            |s| s.updated_at_epoch,
        )
        .is_some_and(|st| st.untrusted_data || st.sensitive_context)
    }

    /// 剥离瞬态审批令牌字段后计算规范动作载荷 SHA-256（消除令牌签名循环依赖）
    pub fn compute_action_payload_sha256(
        upstream: &str,
        tool_name: &str,
        arguments: &Value,
    ) -> String {
        let clean_args = strip_ephemeral_auth_fields(arguments);
        let action_key = Self::approval_action_key(upstream, tool_name);
        let resource_key = format!("mcp://{}/{}", upstream.trim(), tool_name.trim());
        canonical_payload_sha256(&action_key, &resource_key, Some(&clean_args))
    }

    /// 审批动作规范命名空间
    pub fn approval_action_key(upstream: &str, tool_name: &str) -> String {
        format!(
            "reality_r3:{}:{}",
            upstream.trim().to_ascii_lowercase(),
            tool_name.trim().to_ascii_lowercase()
        )
    }

    /// 查询指定会话已持久化的 `R2` Saga 补偿计划列表
    pub fn list_saga_plans(storage: &Storage, session_id: Option<&str>) -> Vec<RealitySagaPlan> {
        let filter = EventQueryFilter {
            stream: Some(REALITY_SAGA_STREAM.to_string()),
            limit: 200,
            ..Default::default()
        };
        let events = match storage.provider().event_query(&filter) {
            Ok(list) => list,
            Err(err) => {
                eprintln!("[RealitySaga][WARN] 查询 Saga 补偿流失败: {}", err);
                return Vec::new();
            }
        };
        events
            .into_iter()
            .filter_map(|ev| serde_json::from_value::<RealitySagaPlan>(ev.payload).ok())
            .filter(|plan| session_id.is_none_or(|sid| plan.session_id == sid.trim()))
            .collect()
    }

    /// Pre-Flight 四级现实事务裁决
    pub fn evaluate_pre(
        &self,
        storage: &Storage,
        req: &RealityTxRequest<'_>,
    ) -> RealityPreDecision {
        if self.packs.is_empty() {
            return RealityPreDecision::Allow {
                tier: ReversibilityTier::R0Snapshot,
                matched_pack_id: None,
                matched_rule_id: None,
                is_stage_only: false,
                staged_target: None,
                saga_plan: None,
                consumed_approval_hash: None,
            };
        }

        let mut matched: Vec<(&GenePackManifest, &DomainGuardSpec)> = Vec::new();
        for pack in &self.packs {
            for guard in &pack.domain_guards {
                if guard_matches(guard, req.upstream, req.tool_name, req.arguments) {
                    matched.push((pack, guard));
                }
            }
        }

        if matched.is_empty() {
            return RealityPreDecision::Allow {
                tier: ReversibilityTier::R0Snapshot,
                matched_pack_id: None,
                matched_rule_id: None,
                is_stage_only: false,
                staged_target: None,
                saga_plan: None,
                consumed_approval_hash: None,
            };
        }

        // 最严格裁决优先（Deny > RequireBoundApproval > RequireSaga > RequireStage > RecordStage > Allow）
        matched.sort_by(|a, b| {
            b.1.verdict
                .cmp(&a.1.verdict)
                .then_with(|| b.1.tier.cmp(&a.1.tier))
        });
        let (pack, guard) = matched[0];
        let target_key = extract_target_key(guard, req.tool_name, req.arguments);
        let scope_key = guard
            .stage_scope_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("default_stage");

        match guard.verdict {
            GuardVerdictKind::Deny => {
                self.emit_pack_telemetry(
                    storage,
                    pack,
                    req,
                    "guard_deny",
                    "guard_blocked",
                    &format!("rule={} reason={}", guard.id, guard.reason),
                );
                RealityPreDecision::Block {
                    pack_id: pack.pack.id.clone(),
                    rule_id: guard.id.clone(),
                    tier: guard.tier,
                    code: "REALITY_GUARD_DENIED".to_string(),
                    reason: guard.reason.clone(),
                    prescription: guard.prescription.clone(),
                }
            }
            GuardVerdictKind::RequireBoundApproval => {
                self.handle_r3_bound_approval(storage, pack, guard, req)
            }
            GuardVerdictKind::RequireSaga => self.handle_r2_saga(storage, pack, guard, req),
            GuardVerdictKind::RequireStage => {
                let explicit_dry_run = req
                    .arguments
                    .get("dry_run")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if explicit_dry_run {
                    if let Err(err) = record_stage_evidence(
                        storage,
                        req.session_id,
                        &pack.pack.id,
                        scope_key,
                        &target_key,
                    ) {
                        eprintln!("[RealityTx][WARN] 写入 dry_run 预演证据失败: {}", err);
                    }
                    self.emit_pack_telemetry(
                        storage,
                        pack,
                        req,
                        "dry_run_stage",
                        "staged",
                        &format!("rule={} target={}", guard.id, target_key),
                    );
                    return RealityPreDecision::Allow {
                        tier: guard.tier,
                        matched_pack_id: Some(pack.pack.id.clone()),
                        matched_rule_id: Some(guard.id.clone()),
                        is_stage_only: true,
                        staged_target: Some(target_key),
                        saga_plan: None,
                        consumed_approval_hash: None,
                    };
                }
                if !has_stage_evidence(
                    storage,
                    req.session_id,
                    &pack.pack.id,
                    scope_key,
                    &target_key,
                ) {
                    self.emit_pack_telemetry(
                        storage,
                        pack,
                        req,
                        "r1_stage_missing",
                        "guard_blocked",
                        &format!("rule={} target={}", guard.id, target_key),
                    );
                    return RealityPreDecision::Block {
                        pack_id: pack.pack.id.clone(),
                        rule_id: guard.id.clone(),
                        tier: guard.tier,
                        code: "REALITY_R1_STAGE_REQUIRED".to_string(),
                        reason: format!("{} (target={})", guard.reason, target_key),
                        prescription: guard.prescription.clone(),
                    };
                }
                RealityPreDecision::Allow {
                    tier: guard.tier,
                    matched_pack_id: Some(pack.pack.id.clone()),
                    matched_rule_id: Some(guard.id.clone()),
                    is_stage_only: false,
                    staged_target: Some(target_key),
                    saga_plan: None,
                    consumed_approval_hash: None,
                }
            }
            GuardVerdictKind::RecordStage => {
                if let Err(err) = record_stage_evidence(
                    storage,
                    req.session_id,
                    &pack.pack.id,
                    scope_key,
                    &target_key,
                ) {
                    eprintln!("[RealityTx][WARN] 写入 R1 预演证据失败: {}", err);
                }
                self.emit_pack_telemetry(
                    storage,
                    pack,
                    req,
                    "dry_run_stage",
                    "staged",
                    &format!("rule={} target={}", guard.id, target_key),
                );
                RealityPreDecision::Allow {
                    tier: guard.tier,
                    matched_pack_id: Some(pack.pack.id.clone()),
                    matched_rule_id: Some(guard.id.clone()),
                    is_stage_only: true,
                    staged_target: Some(target_key),
                    saga_plan: None,
                    consumed_approval_hash: None,
                }
            }
            GuardVerdictKind::Allow => RealityPreDecision::Allow {
                tier: guard.tier,
                matched_pack_id: Some(pack.pack.id.clone()),
                matched_rule_id: Some(guard.id.clone()),
                is_stage_only: false,
                staged_target: None,
                saga_plan: None,
                consumed_approval_hash: None,
            },
        }
    }

    fn handle_r3_bound_approval(
        &self,
        storage: &Storage,
        pack: &GenePackManifest,
        guard: &DomainGuardSpec,
        req: &RealityTxRequest<'_>,
    ) -> RealityPreDecision {
        if req.session_tainted {
            self.emit_pack_telemetry(
                storage,
                pack,
                req,
                "r3_taint_circuit_break",
                "guard_blocked",
                &format!("rule={} tainted_session={}", guard.id, req.session_id),
            );
            return RealityPreDecision::Block {
                pack_id: pack.pack.id.clone(),
                rule_id: guard.id.clone(),
                tier: ReversibilityTier::R3BoundIrreversible,
                code: "REALITY_R3_SESSION_TAINTED".to_string(),
                reason: format!(
                    "会话 `{}` 携带外部不可信/敏感污点，R3 不可逆操作已被硬件级熔断: {}",
                    req.session_id, guard.reason
                ),
                prescription:
                    "请切换至全新洁净会话或清理 session_taint 后，再使用载荷绑定审批令牌执行。"
                        .to_string(),
            };
        }

        let raw_token = req
            .arguments
            .get("approval_token")
            .or_else(|| req.arguments.get("_approval_token"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let expected_sha256 =
            Self::compute_action_payload_sha256(req.upstream, req.tool_name, req.arguments);
        let action_key = Self::approval_action_key(req.upstream, req.tool_name);
        let resource_key = format!("mcp://{}/{}", req.upstream.trim(), req.tool_name.trim());

        if raw_token.is_empty() {
            self.emit_pack_telemetry(
                storage,
                pack,
                req,
                "r3_approval_missing",
                "guard_blocked",
                &format!("rule={} payload_sha256={}", guard.id, &expected_sha256[..12]),
            );
            return RealityPreDecision::Block {
                pack_id: pack.pack.id.clone(),
                rule_id: guard.id.clone(),
                tier: ReversibilityTier::R3BoundIrreversible,
                code: "REALITY_R3_APPROVAL_REQUIRED".to_string(),
                reason: guard.reason.clone(),
                prescription: format!(
                    "{}（需签发绑定 action=`{}`、resource=`{}`、payload_sha256=`{}` 的一次性 approval_token）",
                    guard.prescription, action_key, resource_key, expected_sha256
                ),
            };
        }

        let consumer = if req.agent_id.trim().is_empty() {
            req.brain_client
        } else {
            req.agent_id
        };
        match consume_approval_token_bound_at(
            storage.provider().as_ref(),
            raw_token,
            &action_key,
            Some(&resource_key),
            consumer,
            Some(&expected_sha256),
            Utc::now(),
        ) {
            Ok(ticket) => RealityPreDecision::Allow {
                tier: ReversibilityTier::R3BoundIrreversible,
                matched_pack_id: Some(pack.pack.id.clone()),
                matched_rule_id: Some(guard.id.clone()),
                is_stage_only: false,
                staged_target: None,
                saga_plan: None,
                consumed_approval_hash: Some(ticket.token_hash),
            },
            Err(err) => {
                let err_msg = err.to_string();
                let code = if err_msg.contains(APPROVAL_PAYLOAD_MISMATCH) {
                    APPROVAL_PAYLOAD_MISMATCH.to_string()
                } else if err_msg.contains(APPROVAL_AGENT_MISMATCH) {
                    APPROVAL_AGENT_MISMATCH.to_string()
                } else {
                    "REALITY_R3_APPROVAL_INVALID".to_string()
                };
                self.emit_pack_telemetry(
                    storage,
                    pack,
                    req,
                    "r3_approval_rejected",
                    "guard_blocked",
                    &format!("rule={} code={}", guard.id, code),
                );
                RealityPreDecision::Block {
                    pack_id: pack.pack.id.clone(),
                    rule_id: guard.id.clone(),
                    tier: ReversibilityTier::R3BoundIrreversible,
                    code,
                    reason: format!("R3 载荷绑定审批校验未通过: {}", err_msg),
                    prescription: guard.prescription.clone(),
                }
            }
        }
    }

    fn handle_r2_saga(
        &self,
        storage: &Storage,
        pack: &GenePackManifest,
        guard: &DomainGuardSpec,
        req: &RealityTxRequest<'_>,
    ) -> RealityPreDecision {
        let comp_id = guard
            .compensator_id
            .as_deref()
            .map(str::trim)
            .unwrap_or("");
        let Some(comp) = pack.compensators.iter().find(|c| c.id == comp_id) else {
            return RealityPreDecision::Block {
                pack_id: pack.pack.id.clone(),
                rule_id: guard.id.clone(),
                tier: ReversibilityTier::R2SagaCompensate,
                code: "REALITY_R2_SAGA_MISSING".to_string(),
                reason: format!("未找到 R2 补偿器 `{}`", comp_id),
                prescription: guard.prescription.clone(),
            };
        };

        let params = extract_compensator_params(comp, req.arguments);
        let missing: Vec<&str> = comp
            .required_arg_fields
            .iter()
            .map(String::as_str)
            .filter(|k| params.get(*k).map(|v| v.trim().is_empty()).unwrap_or(true))
            .collect();
        if !missing.is_empty() {
            self.emit_pack_telemetry(
                storage,
                pack,
                req,
                "r2_saga_incomplete",
                "guard_blocked",
                &format!("rule={} missing={}", guard.id, missing.join(",")),
            );
            return RealityPreDecision::Block {
                pack_id: pack.pack.id.clone(),
                rule_id: guard.id.clone(),
                tier: ReversibilityTier::R2SagaCompensate,
                code: "REALITY_R2_SAGA_INCOMPLETE".to_string(),
                reason: format!(
                    "无法构造确定性 R2 逆向补偿计划，缺少关键参数: {}",
                    missing.join(", ")
                ),
                prescription: guard.prescription.clone(),
            };
        }

        let mut rendered = comp.inverse_template.clone();
        for (k, v) in &params {
            rendered = rendered.replace(&format!("{{{{{k}}}}}"), v);
        }
        let safe_inverse = SecretRedactor::redact_single_line(&rendered);
        let plan = RealitySagaPlan {
            saga_id: format!("saga-{}", Uuid::new_v4().simple()),
            session_id: req.session_id.trim().to_string(),
            pack_id: pack.pack.id.clone(),
            rule_id: guard.id.clone(),
            compensator_id: comp.id.clone(),
            upstream: req.upstream.trim().to_string(),
            forward_tool: req.tool_name.trim().to_string(),
            inverse_tool: comp.inverse_tool.clone(),
            inverse_command: safe_inverse,
            extracted_params: params,
            max_window_secs: comp.max_window_secs,
            created_at: Utc::now().to_rfc3339(),
        };

        if let Err(err) = persist_saga_plan(storage, &plan) {
            return RealityPreDecision::Block {
                pack_id: pack.pack.id.clone(),
                rule_id: guard.id.clone(),
                tier: ReversibilityTier::R2SagaCompensate,
                code: "REALITY_R2_SAGA_PERSIST_FAILED".to_string(),
                reason: format!("持久化 R2 Saga 逆向补偿计划失败: {}", err),
                prescription: "检查存储写权限或事件日志可用性后重试。".to_string(),
            };
        }

        RealityPreDecision::Allow {
            tier: ReversibilityTier::R2SagaCompensate,
            matched_pack_id: Some(pack.pack.id.clone()),
            matched_rule_id: Some(guard.id.clone()),
            is_stage_only: false,
            staged_target: None,
            saga_plan: Some(Box::new(plan)),
            consumed_approval_hash: None,
        }
    }

    /// Post-Flight 后置不变量断言与 `WorkOrderReceipt` 防篡改回执锚定
    pub fn verify_post_outcome(
        &self,
        storage: &Storage,
        req: &RealityTxRequest<'_>,
        pre: &RealityPreDecision,
        result_text: &str,
        upstream_is_error: bool,
    ) -> RealityPostOutcome {
        let is_stage_only = matches!(
            pre,
            RealityPreDecision::Allow {
                is_stage_only: true,
                ..
            }
        );
        let matched_pack_from_pre = match pre {
            RealityPreDecision::Allow {
                matched_pack_id, ..
            } => matched_pack_id.as_deref(),
            RealityPreDecision::Block { pack_id, .. } => Some(pack_id.as_str()),
        };

        let mut violations = Vec::new();
        let mut checked = 0usize;
        let mut want_receipt = false;
        let mut active_packs: Vec<&GenePackManifest> = Vec::new();

        for pack in &self.packs {
            let verifiers: Vec<&OutcomeVerifierSpec> = pack
                .outcome_verifiers
                .iter()
                .filter(|v| matches_upstream_and_tool(&v.upstream, &v.tools, req.upstream, req.tool_name))
                .collect();
            if verifiers.is_empty() && matched_pack_from_pre != Some(pack.pack.id.as_str()) {
                continue;
            }
            active_packs.push(pack);
            for ver in verifiers {
                checked += 1;
                if ver.emit_work_receipt && !is_stage_only {
                    want_receipt = true;
                }
                if upstream_is_error {
                    violations.push(format!(
                        "[{}::{}] upstream returned isError=true",
                        pack.pack.id, ver.id
                    ));
                }
                for bad in &ver.forbidden_substrings {
                    if !bad.is_empty() && result_text.contains(bad.as_str()) {
                        violations.push(format!(
                            "[{}::{}] output matched forbidden token `{}`",
                            pack.pack.id, ver.id, bad
                        ));
                    }
                }
                for req_sub in &ver.required_substrings {
                    if !req_sub.is_empty() && !result_text.contains(req_sub.as_str()) {
                        violations.push(format!(
                            "[{}::{}] output missing required token `{}`",
                            pack.pack.id, ver.id, req_sub
                        ));
                    }
                }
            }
        }

        let verified = violations.is_empty() && !upstream_is_error;
        if !is_stage_only {
            for pack in &active_packs {
                if verified {
                    self.emit_pack_telemetry(
                        storage,
                        pack,
                        req,
                        "verified_commit",
                        "verified_commit",
                        &format!("tool={}::{}", req.upstream, req.tool_name),
                    );
                } else {
                    let safe_v = SecretRedactor::redact_single_line(&violations.join("; "));
                    self.emit_pack_telemetry(
                        storage,
                        pack,
                        req,
                        "post_verify_failed",
                        "verify_failed",
                        &safe_v,
                    );
                }
            }
        }

        let work_receipt = if verified && want_receipt {
            match generate_work_receipt(
                storage,
                &GenerateWorkReceiptInput {
                    session_id: req.session_id.to_string(),
                    ticket_ref: req.ticket_ref.map(str::to_string),
                    agent_id: (!req.agent_id.trim().is_empty()).then(|| req.agent_id.to_string()),
                    modified_files: Vec::new(),
                    brain_client: Some(req.brain_client.to_string()),
                    generated_at: None,
                },
            ) {
                Ok(r) => Some(r),
                Err(err) => {
                    eprintln!("[RealityTx][WARN] 生成工单回执失败: {}", err);
                    None
                }
            }
        } else {
            None
        };

        RealityPostOutcome {
            verified,
            checked_verifiers: checked,
            violations,
            work_receipt,
        }
    }

    fn emit_pack_telemetry(
        &self,
        storage: &Storage,
        pack: &GenePackManifest,
        req: &RealityTxRequest<'_>,
        action_kind: &str,
        outcome: &str,
        detail: &str,
    ) {
        let safe_detail = SecretRedactor::redact_single_line(detail);
        let ev = HookTelemetryEvent {
            kind: pack.telemetry_kind(),
            brain_client: if req.brain_client.trim().is_empty() {
                "gateway".to_string()
            } else {
                req.brain_client.trim().to_string()
            },
            tool_name: format!("{}::{}", req.upstream.trim(), req.tool_name.trim()),
            action_kind: action_kind.to_string(),
            raw_bytes: 0,
            out_bytes: 0,
            saved_bytes: 0,
            est_tokens_saved: 0,
            exit_code: None,
            outcome: outcome.to_string(),
            detail: truncate_utf8_bytes(safe_detail.trim(), MAX_TELEMETRY_DETAIL_BYTES),
        };
        record_hook_telemetry_with_storage_best_effort(storage, &ev);
    }
}

pub fn strip_ephemeral_auth_fields(arguments: &Value) -> Value {
    let Some(obj) = arguments.as_object() else {
        return arguments.clone();
    };
    let mut filtered = Map::new();
    for (k, v) in obj {
        if k == "approval_token" || k == "_approval_token" {
            continue;
        }
        filtered.insert(k.clone(), v.clone());
    }
    Value::Object(filtered)
}

fn matches_upstream_and_tool(
    rule_upstream: &str,
    rule_tools: &[String],
    upstream: &str,
    tool_name: &str,
) -> bool {
    let up_ok = rule_upstream.trim() == "*" || rule_upstream.trim().eq_ignore_ascii_case(upstream.trim());
    let tool_ok = rule_tools
        .iter()
        .any(|t| t.trim() == "*" || t.trim().eq_ignore_ascii_case(tool_name.trim()));
    up_ok && tool_ok
}

fn extract_arg_haystack(arg_field: &str, arguments: &Value) -> String {
    let field = arg_field.trim();
    if field.is_empty() {
        return canonical_json_string(arguments);
    }
    match arguments.get(field) {
        Some(Value::String(s)) => s.clone(),
        Some(other) => canonical_json_string(other),
        None => String::new(),
    }
}

fn guard_matches(
    guard: &DomainGuardSpec,
    upstream: &str,
    tool_name: &str,
    arguments: &Value,
) -> bool {
    if !matches_upstream_and_tool(&guard.upstream, &guard.tools, upstream, tool_name) {
        return false;
    }
    let haystack = extract_arg_haystack(&guard.arg_field, arguments);
    if haystack.is_empty() {
        return false;
    }
    let Ok(re) = Regex::new(&guard.pattern) else {
        return false;
    };
    if !re.is_match(&haystack) {
        return false;
    }
    if let Some(ref neg) = guard.negative_pattern {
        let Ok(neg_re) = Regex::new(neg) else {
            return false;
        };
        if neg_re.is_match(&haystack) {
            return false;
        }
    }
    true
}

fn extract_target_key(guard: &DomainGuardSpec, tool_name: &str, arguments: &Value) -> String {
    let haystack = extract_arg_haystack(&guard.arg_field, arguments);
    if let Some(ref pat) = guard.target_extract_pattern {
        if let Ok(re) = Regex::new(pat) {
            if let Some(caps) = re.captures(&haystack) {
                if let Some(m) = caps.get(1) {
                    let cleaned = m
                        .as_str()
                        .trim_matches(|c: char| c == '"' || c == '\'' || c.is_whitespace())
                        .to_ascii_lowercase();
                    if !cleaned.is_empty() {
                        return cleaned;
                    }
                }
            }
        }
    }
    tool_name.trim().to_ascii_lowercase()
}

fn extract_compensator_params(
    comp: &CompensatorSpec,
    arguments: &Value,
) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    if let Some(obj) = arguments.as_object() {
        for (k, v) in obj {
            let rendered = match v {
                Value::String(s) => s.trim().to_string(),
                Value::Number(n) => n.to_string(),
                Value::Bool(b) => b.to_string(),
                _ => continue,
            };
            if !rendered.is_empty() {
                map.insert(
                    k.clone(),
                    SecretRedactor::redact_single_line(&rendered),
                );
            }
        }
    }
    if let Some(ref pat) = comp.extract_pattern {
        let field = comp.extract_arg_field.as_deref().unwrap_or("");
        let haystack = extract_arg_haystack(field, arguments);
        if let Ok(re) = Regex::new(pat) {
            if let Some(caps) = re.captures(&haystack) {
                for name in re.capture_names().flatten() {
                    if let Some(m) = caps.name(name) {
                        let val = m
                            .as_str()
                            .trim_matches(|c: char| c == '"' || c == '\'' || c.is_whitespace());
                        if !val.is_empty() {
                            map.insert(
                                name.to_string(),
                                SecretRedactor::redact_single_line(val),
                            );
                        }
                    }
                }
            }
        }
    }
    map
}

fn stage_entity_key(session_id: &str, pack_id: &str, scope_key: &str, target: &str) -> String {
    format!(
        "{}:{}:{}:{}",
        session_id.trim(),
        pack_id.trim(),
        scope_key.trim(),
        target.trim().to_ascii_lowercase()
    )
}

fn record_stage_evidence(
    storage: &Storage,
    session_id: &str,
    pack_id: &str,
    scope_key: &str,
    target: &str,
) -> Result<()> {
    let entity = stage_entity_key(session_id, pack_id, scope_key, target);
    let payload = json!({
        "session_id": session_id.trim(),
        "pack_id": pack_id.trim(),
        "scope_key": scope_key.trim(),
        "target": target.trim().to_ascii_lowercase(),
    });
    let payload_str = serde_json::to_string(&payload).context("编码 R1 预演证据失败")?;
    let rec = KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: format!("r1-stage-{}", Uuid::new_v4().simple()),
        stream: REALITY_STAGE_STREAM.to_string(),
        event_type: "reality.r1.staged".to_string(),
        source_ext: CANONICAL_AUDIT_SOURCE.to_string(),
        entity_id: Some(entity),
        occurred_at: Utc::now().to_rfc3339(),
        payload,
        evidence_sha256: sha256_hex(&payload_str),
        action: None,
    };
    storage
        .provider()
        .event_append(REALITY_STAGE_STREAM, &rec)
        .context("写入 reality_stage 事件流失败")
}

fn has_stage_evidence(
    storage: &Storage,
    session_id: &str,
    pack_id: &str,
    scope_key: &str,
    target: &str,
) -> bool {
    let expected_entity = stage_entity_key(session_id, pack_id, scope_key, target);
    let filter = EventQueryFilter {
        stream: Some(REALITY_STAGE_STREAM.to_string()),
        event_type: Some("reality.r1.staged".to_string()),
        limit: 200,
        ..Default::default()
    };
    match storage.provider().event_query(&filter) {
        Ok(list) => list
            .iter()
            .any(|ev| ev.entity_id.as_deref() == Some(expected_entity.as_str())),
        Err(_) => false,
    }
}

fn persist_saga_plan(storage: &Storage, plan: &RealitySagaPlan) -> Result<()> {
    let payload = serde_json::to_value(plan).context("序列化 RealitySagaPlan 失败")?;
    let payload_str = serde_json::to_string(&payload).context("编码 RealitySagaPlan 失败")?;
    let rec = KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: plan.saga_id.clone(),
        stream: REALITY_SAGA_STREAM.to_string(),
        event_type: "reality.r2.saga_registered".to_string(),
        source_ext: CANONICAL_AUDIT_SOURCE.to_string(),
        entity_id: Some(plan.session_id.clone()),
        occurred_at: plan.created_at.clone(),
        payload,
        evidence_sha256: sha256_hex(&payload_str),
        action: None,
    };
    storage
        .provider()
        .event_append(REALITY_SAGA_STREAM, &rec)
        .context("写入 reality_saga 事件流失败")
}
