//! Reflex Activation Bus (`reflex_bus`) — Hook/PreTool 确定性反射激活总线
//!
//! 设计约束：
//! - 零新增 SQLite 表、零新增 Storage SPI 方法、零额外 LLM Token、零新增依赖；
//! - 只读快路径 O(1)：0 DB 读取、0 字节注入；
//! - 写/副作用路径严格在 `shell_guard` / `session_taint` **之后**调用，按固定顺序串行检查：
//!   1. 自治租约（`employee_lease`）
//!   2. 变更冻结窗口（`change_window`）
//!   3. 时序单调策略（`temporal_policy`）
//!   4. FDE 角色包红线（`role_pack`）
//!   5. 短窗幂等守卫（`idempotency_guard`）
//! - 未配置对应策略时零开销跳过（空策略 `P99 < 1 ms` 且 `+0` 注入字节）；
//! - `Allow` 时注入字节严格为 0；
//! - 统一发出 `kind = "reflex_activation_bus"` 零 Token 遥测。

use std::path::Path;
use std::time::Instant;

use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::body::employee_lease::{
    check_bound_employee_lease_gate, resolve_bound_employee_ref, EmployeeLeaseGateOutcome,
};
use crate::config::Config;
use crate::ecosystem::role_pack::RoleManifest;
use crate::hooks::change_window::{evaluate_change_window_and_record, ChangeWindowAction};
use crate::hooks::idempotency_guard::{
    check_or_block, extract_explicit_idempotency_key, is_mutating_tool, IdempotencyCheckInput,
    IdempotencyDecision, DEFAULT_IDEMPOTENCY_TTL_SECS,
};
use crate::hooks::prescription::truncate_utf8_bytes;
use crate::hooks::telemetry_sink::{
    record_hook_telemetry_best_effort, record_hook_telemetry_with_storage_best_effort,
    HookTelemetryEvent,
};
use crate::hooks::temporal_policy::{
    default_policy_state_dir, evaluate_and_record_temporal_policy, load_policy_state,
};
use crate::storage::Storage;

pub const TELEMETRY_KIND_REFLEX_BUS: &str = "reflex_activation_bus";
pub const MAX_ROLE_PACK_HEADER_BYTES: usize = 420;
const MAX_DETAIL_BYTES: usize = 240;

/// 反射激活总线执行上下文
pub struct ReflexContext<'a> {
    pub cfg: &'a Config,
    pub storage: Option<&'a Storage>,
    pub session_id: &'a str,
    pub tool_name: &'a str,
    pub args: &'a Value,
    pub cwd: Option<&'a str>,
    pub brain_client: &'a str,
    pub employee_ref: Option<&'a str>,
    pub is_mutating: bool,
}

/// 反射激活总线裁决
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReflexDecision {
    /// 放行（严格 0 字节注入）
    Allow,
    /// 软告警（仅在需要提醒模型时注入紧凑提示）
    Warn(String),
    /// 硬阻断（结构化错误码 + 简洁原因）
    Block { code: String, reason: String },
}

impl ReflexDecision {
    pub fn injected_bytes(&self) -> usize {
        match self {
            Self::Allow => 0,
            Self::Warn(msg) => msg.len(),
            Self::Block { reason, .. } => reason.len(),
        }
    }

    pub fn is_allow(&self) -> bool {
        matches!(self, Self::Allow)
    }

    pub fn is_block(&self) -> bool {
        matches!(self, Self::Block { .. })
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_reflex_telemetry(
    storage: Option<&Storage>,
    brain_client: &str,
    tool_name: &str,
    action_kind: &str,
    outcome: &str,
    sid: &str,
    rule: &str,
    inj_bytes: usize,
    lat_us: u128,
) {
    let client = if brain_client.trim().is_empty() {
        "hook"
    } else {
        brain_client.trim()
    };
    let detail = truncate_utf8_bytes(
        &format!("sid={sid};rule={rule};inj_bytes={inj_bytes};lat_us={lat_us}"),
        MAX_DETAIL_BYTES,
    );
    let ev = HookTelemetryEvent {
        kind: TELEMETRY_KIND_REFLEX_BUS.to_string(),
        brain_client: client.to_string(),
        tool_name: tool_name.to_string(),
        action_kind: action_kind.to_string(),
        raw_bytes: 0,
        out_bytes: inj_bytes as u64,
        saved_bytes: 0,
        est_tokens_saved: 0,
        exit_code: None,
        outcome: outcome.to_string(),
        detail,
    };
    if let Some(store) = storage {
        record_hook_telemetry_with_storage_best_effort(store, &ev);
    } else {
        // 仅在显式开启快路径遥测时落盘，避免空策略热路径引入额外磁盘 I/O
        if std::env::var("AGENT_BODY_REFLEX_TRACE")
            .ok()
            .as_deref()
            .is_some_and(|v| matches!(v.trim(), "1" | "true" | "yes"))
        {
            record_hook_telemetry_best_effort(&ev);
        }
    }
}

/// 定位当前会话或工作区绑定的 FDE 角色包 `role.toml`（未绑定返回 `None`）
pub fn resolve_bound_role_manifest_path(cwd: Option<&str>) -> Option<std::path::PathBuf> {
    if let Ok(env_path) = std::env::var("AGENT_BODY_ROLE_PACK") {
        let trimmed = env_path.trim();
        if !trimmed.is_empty() {
            let p = Path::new(trimmed);
            if p.is_file() {
                return Some(p.to_path_buf());
            }
            let nested = p.join("role.toml");
            if nested.is_file() {
                return Some(nested);
            }
        }
    }
    let root = cwd.map(str::trim).filter(|s| !s.is_empty())?;
    let base = Path::new(root);
    for rel in [".agent-body/role.toml", ".agent-body/role_pack/role.toml"] {
        let cand = base.join(rel);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

/// 解析绑定的角色包清单（读取或解析失败返回 `None`，不阻塞常规会话）
pub fn load_bound_role_manifest(cwd: Option<&str>) -> Option<RoleManifest> {
    let path = resolve_bound_role_manifest_path(cwd)?;
    let raw = std::fs::read_to_string(&path).ok()?;
    toml::from_str::<RoleManifest>(&raw).ok()
}

/// 为 `SessionStart` 构建紧凑的 `<= 120 tok` RolePack header（未绑定返回 `None`）
pub fn build_compact_role_pack_header(cwd: Option<&str>) -> Option<String> {
    let manifest = load_bound_role_manifest(cwd)?;
    let role = &manifest.role;
    let level = role.autonomy_level.trim();
    let header = if role.forbidden_actions.is_empty() {
        format!(
            "[RolePack:{} v{} | level={} | unit={}]",
            role.id, role.version, level, role.org_unit
        )
    } else {
        let preview = role
            .forbidden_actions
            .iter()
            .take(4)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(",");
        format!(
            "[RolePack:{} v{} | level={} | forbidden={}]",
            role.id, role.version, level, preview
        )
    };
    Some(truncate_utf8_bytes(&header, MAX_ROLE_PACK_HEADER_BYTES))
}

fn check_role_pack_redline(ctx: &ReflexContext<'_>) -> Option<ReflexDecision> {
    let manifest = load_bound_role_manifest(ctx.cwd)?;
    let role = &manifest.role;
    let tool_lower = ctx.tool_name.trim().to_ascii_lowercase();

    // L0 只读角色禁止一切写/副作用动作
    let level_upper = role.autonomy_level.trim().to_ascii_uppercase();
    if ctx.is_mutating && (level_upper == "L0" || level_upper == "L0_OBSERVE") {
        return Some(ReflexDecision::Block {
            code: "ROLE_PACK_REDLINE".to_string(),
            reason: format!(
                "ROLE_PACK_REDLINE: role `{}` is {} (read-only); mutating tool `{}` blocked",
                role.id, role.autonomy_level, ctx.tool_name
            ),
        });
    }

    // 检查 forbidden_actions（支持精确工具名或命令前缀子串匹配）
    if !role.forbidden_actions.is_empty() {
        let cmd_text = ctx
            .args
            .get("CommandLine")
            .or_else(|| ctx.args.get("command"))
            .or_else(|| ctx.args.get("cmd"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        for forbidden in &role.forbidden_actions {
            let pat = forbidden.trim().to_ascii_lowercase();
            if pat.is_empty() {
                continue;
            }
            if tool_lower == pat || (!cmd_text.is_empty() && cmd_text.contains(&pat)) {
                return Some(ReflexDecision::Block {
                    code: "ROLE_PACK_REDLINE".to_string(),
                    reason: format!(
                        "ROLE_PACK_REDLINE: action `{}` forbidden by role `{}` forbidden_actions",
                        forbidden.trim(),
                        role.id
                    ),
                });
            }
        }
    }
    None
}

fn check_idempotency_enabled(args: &Value) -> Option<String> {
    if let Some(k) = extract_explicit_idempotency_key(args, None) {
        return Some(k);
    }
    None
}

/// 评估反射激活总线。
///
/// - 只读快路径：当 `!ctx.is_mutating && !is_mutating_tool(ctx.tool_name, ctx.args)` 时
///   立即返回 `ReflexDecision::Allow`，零 DB 读取、零字节注入。
/// - 写/副作用路径：按固定 5 级顺序执行，任一策略未配置即跳过。
pub fn evaluate_reflex_bus(ctx: &ReflexContext<'_>) -> ReflexDecision {
    let start = Instant::now();
    let effective_mutating = ctx.is_mutating || is_mutating_tool(ctx.tool_name, ctx.args);
    if !effective_mutating {
        let lat_us = start.elapsed().as_micros();
        // 只读快路径不触碰 DB，零注入
        if std::env::var("AGENT_BODY_REFLEX_TRACE")
            .ok()
            .as_deref()
            .is_some_and(|v| matches!(v.trim(), "1" | "true" | "yes"))
        {
            emit_reflex_telemetry(
                None,
                ctx.brain_client,
                ctx.tool_name,
                "fast_path",
                "allow",
                ctx.session_id,
                "readonly_fast_path",
                0,
                lat_us,
            );
        }
        return ReflexDecision::Allow;
    }

    let now = Utc::now();
    let mut pending_warn: Option<(String, &'static str)> = None;
    let mut checked_any = false;

    // 1. 自治租约（employee_lease）
    if resolve_bound_employee_ref(ctx.employee_ref).is_some() {
        if let Some(storage) = ctx.storage {
            checked_any = true;
            match check_bound_employee_lease_gate(storage, ctx.employee_ref, ctx.tool_name, true) {
                EmployeeLeaseGateOutcome::Deny { code, reason, .. } => {
                    let decision = ReflexDecision::Block {
                        code: code.to_string(),
                        reason,
                    };
                    emit_reflex_telemetry(
                        Some(storage),
                        ctx.brain_client,
                        ctx.tool_name,
                        "block",
                        "block",
                        ctx.session_id,
                        "employee_lease",
                        decision.injected_bytes(),
                        start.elapsed().as_micros(),
                    );
                    return decision;
                }
                EmployeeLeaseGateOutcome::Allow { .. } | EmployeeLeaseGateOutcome::Unbound => {}
            }
        }
    }

    // 2. 变更冻结窗口（change_window）
    if !ctx.cfg.runtime.change_freeze_windows.is_empty() {
        if let Some(storage) = ctx.storage {
            checked_any = true;
            let cw = evaluate_change_window_and_record(
                storage,
                &ctx.cfg.runtime.change_freeze_windows,
                ctx.tool_name,
                ctx.brain_client,
                now,
            );
            match cw.action {
                ChangeWindowAction::Block => {
                    let decision = ReflexDecision::Block {
                        code: "CHANGE_WINDOW_BLOCKED".to_string(),
                        reason: cw.reason,
                    };
                    emit_reflex_telemetry(
                        Some(storage),
                        ctx.brain_client,
                        ctx.tool_name,
                        "block",
                        "block",
                        ctx.session_id,
                        "change_window",
                        decision.injected_bytes(),
                        start.elapsed().as_micros(),
                    );
                    return decision;
                }
                ChangeWindowAction::Warn => {
                    if pending_warn.is_none() {
                        pending_warn = Some((cw.reason, "change_window"));
                    }
                }
                ChangeWindowAction::Allow => {}
            }
        }
    }

    // 3. 时序单调策略（temporal_policy）
    if ctx.cfg.runtime.temporal_policy_enabled {
        let dir = default_policy_state_dir(ctx.cfg);
        if let Some(state) = load_policy_state(&dir, ctx.session_id) {
            if let Some(storage) = ctx.storage {
                checked_any = true;
                let eval = evaluate_and_record_temporal_policy(
                    storage,
                    &state,
                    ctx.tool_name,
                    ctx.brain_client,
                    now,
                );
                if !eval.decision.is_allowed() {
                    let decision = ReflexDecision::Block {
                        code: "TEMPORAL_POLICY_DENIED".to_string(),
                        reason: eval.reason,
                    };
                    emit_reflex_telemetry(
                        Some(storage),
                        ctx.brain_client,
                        ctx.tool_name,
                        "block",
                        "block",
                        ctx.session_id,
                        "temporal_policy",
                        decision.injected_bytes(),
                        start.elapsed().as_micros(),
                    );
                    return decision;
                }
            }
        }
    }

    // 4. FDE 角色包红线（role_pack）
    if let Some(rp_decision) = check_role_pack_redline(ctx) {
        let action_kind = if rp_decision.is_block() {
            "block"
        } else {
            "warn"
        };
        let outcome = action_kind;
        emit_reflex_telemetry(
            ctx.storage,
            ctx.brain_client,
            ctx.tool_name,
            action_kind,
            outcome,
            ctx.session_id,
            "role_pack",
            rp_decision.injected_bytes(),
            start.elapsed().as_micros(),
        );
        return rp_decision;
    }

    // 5. 短窗幂等守卫（idempotency_guard）——仅在显式携带 idempotency_key 时触发
    if let Some(explicit_key) = check_idempotency_enabled(ctx.args) {
        if let Some(storage) = ctx.storage {
            checked_any = true;
            let input = IdempotencyCheckInput {
                server: ctx.brain_client,
                tool: ctx.tool_name,
                args: ctx.args,
                caller_scope: ctx.session_id,
                header_key: Some(explicit_key.as_str()),
                ttl_secs: DEFAULT_IDEMPOTENCY_TTL_SECS,
                brain_client: ctx.brain_client,
            };
            if let IdempotencyDecision::Block { code, reason, .. } = check_or_block(storage, &input)
            {
                let decision = ReflexDecision::Block { code, reason };
                emit_reflex_telemetry(
                    Some(storage),
                    ctx.brain_client,
                    ctx.tool_name,
                    "block",
                    "block",
                    ctx.session_id,
                    "idempotency_guard",
                    decision.injected_bytes(),
                    start.elapsed().as_micros(),
                );
                return decision;
            }
        }
    }

    let lat_us = start.elapsed().as_micros();
    if let Some((msg, rule)) = pending_warn {
        let decision = ReflexDecision::Warn(msg);
        emit_reflex_telemetry(
            ctx.storage,
            ctx.brain_client,
            ctx.tool_name,
            "warn",
            "warn",
            ctx.session_id,
            rule,
            decision.injected_bytes(),
            lat_us,
        );
        return decision;
    }

    if checked_any || ctx.storage.is_some() {
        let (action_kind, rule_id) = if checked_any {
            ("allow", "all_passed")
        } else {
            ("fast_path", "mutating_no_active_policy")
        };
        emit_reflex_telemetry(
            ctx.storage,
            ctx.brain_client,
            ctx.tool_name,
            action_kind,
            "allow",
            ctx.session_id,
            rule_id,
            0,
            lat_us,
        );
    }
    ReflexDecision::Allow
}

/// 判断显式身份标识是否为数字员工 DEID（避免将 `antigravity` 等通用客户端 ID 误判为绑定员工）。
pub fn is_explicit_employee_ref(raw: &str) -> bool {
    raw.trim().to_ascii_lowercase().starts_with("deid:")
}

/// 快速判断是否启用了任何需要在慢路径执行 Reflex Bus 的写操作策略。
pub fn has_active_mutating_policy(cfg: &Config, cwd: Option<&str>) -> bool {
    !cfg.runtime.change_freeze_windows.is_empty()
        || cfg.runtime.temporal_policy_enabled
        || crate::body::employee_lease::resolve_bound_employee_ref(None).is_some()
        || resolve_bound_role_manifest_path(cwd).is_some()
}

/// 面向单次写操作调用的快路径判定：在基础策略之外，额外识别显式 `idempotency_key` 与 `deid:` 员工标识。
pub fn has_active_mutating_policy_for_call(
    cfg: &Config,
    cwd: Option<&str>,
    args: &Value,
    employee_ref: Option<&str>,
) -> bool {
    has_active_mutating_policy(cfg, cwd)
        || crate::hooks::idempotency_guard::extract_explicit_idempotency_key(args, None).is_some()
        || employee_ref.is_some_and(is_explicit_employee_ref)
}

/// 供 `bridge_tool` 调用的写操作 Reflex Bus 封装（携带可选员工标识），避免热路径重复构造上下文。
#[allow(clippy::too_many_arguments)]
pub fn check_mutating_reflex_for_bridge_with_employee(
    cfg: &Config,
    storage: &Storage,
    session_id: &str,
    tool_name: &str,
    args: &Value,
    cwd: Option<&str>,
    brain_client: &str,
    employee_ref: Option<&str>,
) -> ReflexDecision {
    evaluate_reflex_bus(&ReflexContext {
        cfg,
        storage: Some(storage),
        session_id,
        tool_name,
        args,
        cwd,
        brain_client,
        employee_ref,
        is_mutating: true,
    })
}

/// 供 `bridge_tool` 调用的写操作 Reflex Bus 封装，避免热路径重复构造上下文。
pub fn check_mutating_reflex_for_bridge(
    cfg: &Config,
    storage: &Storage,
    session_id: &str,
    tool_name: &str,
    args: &Value,
    cwd: Option<&str>,
    brain_client: &str,
) -> ReflexDecision {
    check_mutating_reflex_for_bridge_with_employee(
        cfg,
        storage,
        session_id,
        tool_name,
        args,
        cwd,
        brain_client,
        None,
    )
}

/// 收集 PostToolUse 成功路径上的护栏提示，同时完成 AOPCC 待决处方核销。
pub fn collect_guardrails_post_success_hints(
    cfg: &Config,
    sid: &str,
    mapped_lower: &str,
    fpath: &str,
    cmd: &str,
    is_write: bool,
    is_shell: bool,
) -> Vec<String> {
    let mut hints = Vec::new();
    let lb_cfg = cfg.runtime.loop_breaker_config();
    let vg_mode = cfg.runtime.verify_gate_mode_parsed();
    if is_write && !fpath.is_empty() {
        if let Some(d) = crate::hooks::loop_breaker::record_file_edit(cfg, &lb_cfg, sid, fpath) {
            hints.push(d.reason);
        }
        crate::hooks::verify_gate::record_code_edit(cfg, vg_mode, sid, fpath);
    } else if is_shell && !cmd.trim().is_empty() {
        let is_v = crate::hooks::verify_gate::is_verification_command(cmd);
        crate::hooks::loop_breaker::record_command_outcome(cfg, &lb_cfg, sid, cmd, true, is_v);
        crate::hooks::verify_gate::record_command_result(cfg, vg_mode, sid, cmd, true);
    }
    let bg_cfg = cfg.runtime.budget_guard_config();
    let bd = crate::hooks::budget_guard::record_tool_outcome(cfg, &bg_cfg, sid, mapped_lower, true);
    if bd.level == crate::hooks::budget_guard::BudgetLevel::Warn && bd.should_notify {
        if let Some(msg) = bd.message {
            hints.push(msg);
        }
    }
    crate::hooks::prescription::resolve_pending_prescription_on_success(cfg, sid, mapped_lower);
    hints
}

/// 收集 PostToolUse 失败路径上的护栏提示，并记录失败输出污点。
pub fn collect_guardrails_post_failure_hints(
    cfg: &Config,
    sid: &str,
    mapped_lower: &str,
    cmd: &str,
    is_shell: bool,
    err_text: &str,
) -> Vec<String> {
    let mut hints = Vec::new();
    crate::hooks::session_taint::record_failed_output_taint(cfg, sid, mapped_lower, err_text);
    if is_shell && !cmd.trim().is_empty() {
        let lb_cfg = cfg.runtime.loop_breaker_config();
        let is_v = crate::hooks::verify_gate::is_verification_command(cmd);
        if let Some(d) =
            crate::hooks::loop_breaker::record_command_outcome(cfg, &lb_cfg, sid, cmd, false, is_v)
        {
            hints.push(d.reason);
        }
    }
    let bg_cfg = cfg.runtime.budget_guard_config();
    let bd = crate::hooks::budget_guard::record_tool_outcome(cfg, &bg_cfg, sid, mapped_lower, false);
    if bd.level == crate::hooks::budget_guard::BudgetLevel::Warn && bd.should_notify {
        if let Some(msg) = bd.message {
            hints.push(msg);
        }
    }
    hints
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn readonly_fast_path_returns_allow_zero_bytes_no_storage() {
        let cfg = Config::default();
        let args = json!({"Path": "/tmp/foo.rs"});
        let ctx = ReflexContext {
            cfg: &cfg,
            storage: None,
            session_id: "sid-ro-1",
            tool_name: "read_file",
            args: &args,
            cwd: None,
            brain_client: "test",
            employee_ref: None,
            is_mutating: false,
        };
        let decision = evaluate_reflex_bus(&ctx);
        assert_eq!(decision, ReflexDecision::Allow);
        assert_eq!(decision.injected_bytes(), 0);
    }

    #[test]
    fn empty_policy_mutating_call_returns_allow_zero_bytes() {
        let cfg = Config::default();
        let storage = match Storage::open_in_memory() {
            Ok(s) => s,
            Err(e) => panic!("open_in_memory failed: {e}"),
        };
        let args = json!({"Path": "/tmp/bar.rs", "Content": "hi"});
        let ctx = ReflexContext {
            cfg: &cfg,
            storage: Some(&storage),
            session_id: "sid-empty-1",
            tool_name: "write_file",
            args: &args,
            cwd: None,
            brain_client: "test",
            employee_ref: None,
            is_mutating: true,
        };
        let decision = evaluate_reflex_bus(&ctx);
        assert_eq!(decision, ReflexDecision::Allow);
        assert_eq!(decision.injected_bytes(), 0);
    }

    #[test]
    fn change_window_blocks_mutating_call_and_emits_telemetry() {
        let mut cfg = Config::default();
        cfg.runtime.change_freeze_windows = vec!["Mon-Sun 00:00-23:59 UTC:block".to_string()];
        let storage = match Storage::open_in_memory() {
            Ok(s) => s,
            Err(e) => panic!("open_in_memory failed: {e}"),
        };
        let args = json!({"Path": "/tmp/freeze.rs", "Content": "x"});
        let ctx = ReflexContext {
            cfg: &cfg,
            storage: Some(&storage),
            session_id: "sid-cw-1",
            tool_name: "write_file",
            args: &args,
            cwd: None,
            brain_client: "test",
            employee_ref: None,
            is_mutating: true,
        };
        let decision = evaluate_reflex_bus(&ctx);
        match decision {
            ReflexDecision::Block { code, reason } => {
                assert_eq!(code, "CHANGE_WINDOW_BLOCKED");
                assert!(!reason.is_empty());
            }
            other => panic!("expected Block, got {other:?}"),
        }
        let events = crate::hooks::telemetry_sink::load_recent_hook_telemetry_events(&storage, Some(TELEMETRY_KIND_REFLEX_BUS), None, 20);
        assert!(events
            .iter()
            .any(|e| e.event.kind == TELEMETRY_KIND_REFLEX_BUS && e.event.action_kind == "block"));
    }

    #[test]
    fn employee_lease_l0_blocks_mutating_call() {
        use crate::body::employee_identity::{register_employee, RegisterEmployeeInput};
        let cfg = Config::default();
        let storage = match Storage::open_in_memory() {
            Ok(s) => s,
            Err(e) => panic!("open_in_memory failed: {e}"),
        };
        let profile = match register_employee(
            &storage,
            &RegisterEmployeeInput {
                tenant: "acme".to_string(),
                role_family: "dba".to_string(),
                display_name: "Observer".to_string(),
                autonomy_tier: Some("L0_OBSERVE".to_string()),
                ..Default::default()
            },
        ) {
            Ok(p) => p,
            Err(e) => panic!("register_employee failed: {e}"),
        };
        let args = json!({"Path": "/tmp/no.rs", "Content": "no"});
        let ctx = ReflexContext {
            cfg: &cfg,
            storage: Some(&storage),
            session_id: "sid-lease-1",
            tool_name: "write_file",
            args: &args,
            cwd: None,
            brain_client: "test",
            employee_ref: Some(profile.deid.as_str()),
            is_mutating: true,
        };
        let decision = evaluate_reflex_bus(&ctx);
        match decision {
            ReflexDecision::Block { code, .. } => assert_eq!(code, "EMPLOYEE_LEASE_DENY"),
            other => panic!("expected Block, got {other:?}"),
        }
    }

    #[test]
    fn role_pack_never_auto_blocks_mutating_command_and_header_is_compact() {
        let tmp = match tempfile::TempDir::new() {
            Ok(d) => d,
            Err(e) => panic!("tempdir failed: {e}"),
        };
        let ab_dir = tmp.path().join(".agent-body");
        if let Err(e) = std::fs::create_dir_all(&ab_dir) {
            panic!("mkdir failed: {e}");
        }
        let manifest = r#"
schema_version = "agent-body.role-pack.v1"

[role]
id = "pg-dba-guard"
version = "1.0.0"
display_name = "PG DBA Guard"
org_unit = "postgresql"
owner = "ops"
autonomy_level = "L2"
forbidden_actions = ["drop table", "rm -rf"]
"#;
        if let Err(e) = std::fs::write(ab_dir.join("role.toml"), manifest) {
            panic!("write role.toml failed: {e}");
        }
        let cwd = tmp.path().to_string_lossy().to_string();
        let header = build_compact_role_pack_header(Some(&cwd));
        assert!(header.is_some());
        if let Some(h) = header {
            assert!(h.len() <= MAX_ROLE_PACK_HEADER_BYTES);
            assert!(h.contains("pg-dba-guard"));
        }

        let cfg = Config::default();
        let args = json!({"CommandLine": "psql -c 'DROP TABLE users'"});
        let ctx = ReflexContext {
            cfg: &cfg,
            storage: None,
            session_id: "sid-rp-1",
            tool_name: "run_command",
            args: &args,
            cwd: Some(&cwd),
            brain_client: "test",
            employee_ref: None,
            is_mutating: true,
        };
        let decision = evaluate_reflex_bus(&ctx);
        match decision {
            ReflexDecision::Block { code, .. } => assert_eq!(code, "ROLE_PACK_REDLINE"),
            other => panic!("expected Block, got {other:?}"),
        }
    }

    #[test]
    fn wave12_mutating_without_active_policy_emits_fast_path_zero_inj() {
        use agent_body_sdk::EventQueryFilter;
        use crate::hooks::telemetry_sink::HOOK_TELEMETRY_STREAM;

        let cfg = Config::default();
        let storage = match Storage::open_in_memory() {
            Ok(s) => s,
            Err(e) => panic!("open_in_memory failed: {e}"),
        };
        let args = json!({"Path": "/tmp/demo.txt", "Content": "ok"});
        let ctx = ReflexContext {
            cfg: &cfg,
            storage: Some(&storage),
            session_id: "sid-mut-fast",
            tool_name: "write_file",
            args: &args,
            cwd: None,
            brain_client: "test",
            employee_ref: None,
            is_mutating: true,
        };
        assert_eq!(evaluate_reflex_bus(&ctx), ReflexDecision::Allow);

        let ro_args = json!({"Path": "/tmp/demo.txt"});
        let ro_ctx = ReflexContext {
            cfg: &cfg,
            storage: Some(&storage),
            session_id: "sid-ro-fast",
            tool_name: "read_file",
            args: &ro_args,
            cwd: None,
            brain_client: "test",
            employee_ref: None,
            is_mutating: false,
        };
        assert_eq!(evaluate_reflex_bus(&ro_ctx), ReflexDecision::Allow);

        let evs = match storage.provider().event_query(&EventQueryFilter {
            stream: Some(HOOK_TELEMETRY_STREAM.to_string()),
            ..Default::default()
        }) {
            Ok(list) => list,
            Err(e) => panic!("event_query failed: {e}"),
        };
        let reflex_evs: Vec<_> = evs
            .iter()
            .filter(|e| e.payload.get("kind").and_then(Value::as_str) == Some("reflex_activation_bus"))
            .collect();
        assert_eq!(reflex_evs.len(), 1, "expected only mutating event, got {reflex_evs:?}");
        assert_eq!(reflex_evs[0].payload.get("action_kind").and_then(Value::as_str), Some("fast_path"));
        assert_eq!(reflex_evs[0].payload.get("outcome").and_then(Value::as_str), Some("allow"));
        let detail = reflex_evs[0].payload.get("detail").and_then(Value::as_str).unwrap_or("");
        assert!(detail.contains("inj_bytes=0"), "detail={detail}");
        assert!(detail.contains("rule=mutating_no_active_policy"), "detail={detail}");
    }

    #[test]
    fn wave19_has_active_mutating_policy_for_call_catches_idempotency_and_deid_only() {
        let cfg = Config::default();
        let plain_args = json!({"CommandLine": "echo hi"});
        assert!(!has_active_mutating_policy_for_call(&cfg, None, &plain_args, None));
        assert!(!has_active_mutating_policy_for_call(&cfg, None, &plain_args, Some("antigravity")));
        assert!(!has_active_mutating_policy_for_call(&cfg, None, &plain_args, Some("agt-12345")));

        let idem_args = json!({"CommandLine": "curl -X POST https://example.com", "idempotency_key": "k-1"});
        assert!(has_active_mutating_policy_for_call(&cfg, None, &idem_args, None));
        assert!(has_active_mutating_policy_for_call(&cfg, None, &plain_args, Some("deid:acme:pg-dba:001")));
        assert!(has_active_mutating_policy_for_call(&cfg, None, &plain_args, Some("DEID:acme:ops:002")));
    }
}
