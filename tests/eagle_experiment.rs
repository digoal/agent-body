//! Phase 97: 随机化对照组（严格 A/B · 因果校准）端到端集成测试
//!
//! 覆盖五条链路：
//! 1. **分析侧**：真随机分组下产出 ① 随机化 ATE（因果）、② 观察性 DiD 估计、③ 安慰剂估计
//!    与偏差校准；治疗臂降幅 → ATE 为负 → 判「因果成立」
//! 2. **账本隔离**：延迟臂的处方**不进**疗效账本（不污染 Phase 92/94/95/96 的既有结论）
//! 3. **默认关闭**：实验关闭时运行时行为与 Phase 96 完全一致（照常回灌、不写 AB 账本）
//! 4. **延迟投递**：到期必投——延迟窗过后处方照常进入 Agent 上下文
//! 5. **JSON 键稳定**：三端同源的结构契约

use std::sync::Mutex;

use agent_body::audit::eagle::experiment::{self, AbAssignment};
use agent_body::hooks::ab_experiment;
use agent_body::storage::models::AuditEventRecord;
use agent_body::storage::Storage;

mod common;

/// 依赖进程级环境变量的用例需串行（账本路径隔离）
static ENV_LOCK: Mutex<()> = Mutex::new(());

/// 处方分配时刻相对当前时刻的偏移（秒）
const ASSIGN_OFFSET: i64 = -600;

/// 处方针对的动作指纹
const TREAT_FP: &str = "hook_pre_guard:edit_file";

fn mk(conv: &str, action: &str, target: &str, ts: i64) -> AuditEventRecord {
    AuditEventRecord {
        event_id: format!("ev-{}-{}-{}", conv, action, ts),
        trace_id: "tr-eagle-ab-test".to_string(),
        session_id: conv.to_string(),
        domain: "IN_AGENT".to_string(),
        actor_kind: "agent_session".to_string(),
        actor_id: "agt-eagle-ab-test".to_string(),
        source_channel: "agy".to_string(),
        category: "hook_pre_guard".to_string(),
        action: action.to_string(),
        target_type: "file".to_string(),
        target_id: target.to_string(),
        concurrency_mode: None,
        outcome: "success".to_string(),
        before_after_delta: serde_json::json!({"hits": 1, "out_bytes": 128}),
        elapsed_us: 1_000,
        evidence_sha256: String::new(),
        created_at: chrono::DateTime::from_timestamp(ts, 0)
            .map(|d| d.to_rfc3339())
            .unwrap_or_default(),
    }
}

/// 写入 before / after 两窗事件
///
/// `treated` = true 时 after 窗不再重复同一目标（处方起了作用）；
/// `treated` = false 时 after 窗继续重复同一目标（无处方，浪费继续）。
fn seed_session(storage: &Storage, conv: &str, assign_ts: i64, treated: bool) {
    let before_start = assign_ts - 200;
    let after_start = assign_ts + 10;

    // before 窗：被处方的形态 6 次同目标重复（5 命中）+ 对照形态 6 次同目标重复
    for i in 0..6 {
        let rec = mk(conv, "edit_file", "/tmp/a.rs", before_start + (i as i64) * 10);
        storage.insert_audit_event(&rec).expect("insert");
        let rec = mk(conv, "read_file", "/tmp/b.rs", before_start + (i as i64) * 10);
        storage.insert_audit_event(&rec).expect("insert");
    }

    // after 窗：对照形态保持不变（5 命中），被处方的形态按 treated 决定
    for i in 0..6 {
        let target = if treated {
            format!("/tmp/a-{}.rs", i)
        } else {
            "/tmp/a.rs".to_string()
        };
        let rec = mk(conv, "edit_file", &target, after_start + (i as i64) * 10);
        storage.insert_audit_event(&rec).expect("insert");
        let rec = mk(conv, "read_file", "/tmp/b.rs", after_start + (i as i64) * 10);
        storage.insert_audit_event(&rec).expect("insert");
    }
}

fn assignment(conv: &str, arm: &str, assign_ts: i64) -> AbAssignment {
    AbAssignment {
        exp_id: format!("exp-{}-{}", conv, arm),
        conv_id: conv.to_string(),
        agent_id: "agt-eagle-ab-test".to_string(),
        arm: arm.to_string(),
        kind: "repeat_call".to_string(),
        action_fingerprint: TREAT_FP.to_string(),
        target_id: "/tmp/a.rs".to_string(),
        assigned_ts: assign_ts,
        assigned_at: chrono::DateTime::from_timestamp(assign_ts, 0)
            .map(|d| d.to_rfc3339())
            .unwrap_or_default(),
        deliver_at: assign_ts,
        delivered_ts: assign_ts,
        delivered_bytes: 320,
        status: experiment::STATUS_DELIVERED.to_string(),
        salt: "v1".to_string(),
        control_pct: 50,
    }
}

fn temp_dir(tag: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("eagle-ab-{}-{}", tag, std::process::id()))
}

#[test]
fn test_randomized_experiment_reports_negative_ate_and_placebo_zero() {
    let _env = common::env_lock();
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("ate");
    let ab_ledger = dir.join("ab.jsonl");
    let injections = dir.join("injections.jsonl");
    let _ = std::fs::remove_file(&ab_ledger);
    let _ = std::fs::remove_file(&injections);
    std::env::set_var("AGENT_BODY_EAGLE_AB", &ab_ledger);
    std::env::set_var("AGENT_BODY_EAGLE_INJECTIONS", &injections);

    let storage = Storage::open_in_memory().expect("open storage");
    let now = chrono::Utc::now().timestamp();
    let assign_ts = now + ASSIGN_OFFSET;

    // 6 个立即臂会话（处方后不再重复）+ 6 个延迟臂会话（无处方，浪费继续）
    let mut inj = String::new();
    for i in 0..6 {
        let t_conv = format!("eagle-ab-t-{}", i);
        let c_conv = format!("eagle-ab-c-{}", i);
        seed_session(&storage, &t_conv, assign_ts, true);
        seed_session(&storage, &c_conv, assign_ts, false);
        experiment::append_assignment_at(&ab_ledger, &assignment(&t_conv, "treatment", assign_ts));
        experiment::append_assignment_at(&ab_ledger, &assignment(&c_conv, "control", assign_ts));
        // 立即臂的治疗在结局窗内落地（注入账本核实）
        inj.push_str(&format!(
            "{}\n",
            serde_json::json!({
                "conv_id": t_conv,
                "injected_at": "2026-01-01T00:00:00+00:00",
                "injected_ts": assign_ts + 20,
                "bytes": 320,
                "est_tokens": 128
            })
        ));
    }
    std::fs::write(&injections, inj).expect("write injections");

    let report = experiment::build_experiment_from_storage(&storage, 7, now);
    let s = &report.summary;

    assert_eq!(s.treatment.sessions, 6, "立即臂会话数");
    assert_eq!(s.control.sessions, 6, "延迟臂会话数");
    assert!(s.treatment.decidable_records >= 6, "立即臂可判定记录");
    assert!(s.control.decidable_records >= 6, "延迟臂可判定记录");

    let ate = s.ate.expect("应给出随机化因果效应");
    assert!(ate < -0.10, "随机化 ATE 应显著为负，实际 {}", ate);
    assert_eq!(s.verdict, "causal_confirmed", "{}", s.verdict_note);

    let placebo = s.placebo_did.expect("应给出安慰剂估计");
    assert!(placebo.abs() < 0.01, "延迟臂真实效应为 0，安慰剂估计应≈0，实际 {}", placebo);

    let obs = s.observational_did.expect("应给出观察性 DiD 估计");
    assert!(obs < -0.10, "观察性估计应显示降幅，实际 {}", obs);

    let bias = s.bias.expect("应给出偏差校准");
    assert!(bias.is_finite(), "偏差必须可估，实际 {}", bias);
    assert_eq!(s.ate_common.is_some(), true, "同子集 ATE 必须存在");
    assert_eq!(s.treatment.onset_verified, 6, "立即臂治疗落地核实");

    let _ = std::fs::remove_file(&ab_ledger);
    let _ = std::fs::remove_file(&injections);
    let _ = std::fs::remove_dir(&dir);
    std::env::remove_var("AGENT_BODY_EAGLE_AB");
    std::env::remove_var("AGENT_BODY_EAGLE_INJECTIONS");
    std::env::remove_var("AGENT_BODY_EAGLE_SNAPSHOTS");
}

#[test]
fn test_control_arm_does_not_enter_effectiveness_ledger() {
    let _env = common::env_lock();
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("isolate");
    let ab_ledger = dir.join("ab.jsonl");
    let effects = dir.join("effects.jsonl");
    let defer_dir = dir.join("defer");
    let injections = dir.join("injections.jsonl");
    let snapshots = dir.join("snapshots.jsonl");
    let _ = std::fs::remove_file(&ab_ledger);
    let _ = std::fs::remove_file(&effects);
    let _ = std::fs::remove_file(&injections);
    let _ = std::fs::remove_file(&snapshots);
    std::env::set_var("AGENT_BODY_EAGLE_AB", &ab_ledger);
    std::env::set_var("AGENT_BODY_EAGLE_EFFECTS", &effects);
    std::env::set_var("AGENT_BODY_DEFER_DIR", &defer_dir);
    std::env::set_var("AGENT_BODY_EAGLE_INJECTIONS", &injections);
    // 画像快照账本隔离——处方扫描会采集画像，不能污染生产基线
    std::env::set_var("AGENT_BODY_EAGLE_SNAPSHOTS", &snapshots);

    let storage = Storage::open_in_memory().expect("open storage");
    let conv = format!("eagle-ab-ctrl-{}", std::process::id());
    for i in 0..6 {
        let rec = mk(&conv, "edit_file", "/tmp/ctrl.rs", 1_700_000_000 + (i as i64) * 10);
        storage.insert_audit_event(&rec).expect("insert");
    }

    // control_pct = 100 → 该会话必落延迟臂
    let mut cfg = agent_body::config::Config::default();
    cfg.runtime.token_guard_eagle_ab_enabled = true;
    cfg.runtime.token_guard_eagle_ab_control_pct = 100;
    cfg.runtime.token_guard_eagle_ab_defer_seconds = 600;
    cfg.runtime.token_guard_eagle_ab_salt = "v1".to_string();

    let outcome = agent_body::hooks::remedy_feedback::apply_remedy_with(&storage, &cfg, &conv)
        .expect("应检出重复调用浪费点");
    assert_eq!(outcome.ab_arm, "control", "会话应被分入延迟臂");
    assert_eq!(outcome.reason, "deferred", "延迟臂不应立即回灌");
    assert!(!outcome.pushed, "延迟臂不应写入 rx 信箱");

    // 延迟臂**不写**疗效账本——避免污染 Phase 92/94/95/96
    let effects_rows = agent_body::audit::eagle::effect::load_effects_at(&effects);
    assert!(
        effects_rows.is_empty(),
        "延迟臂不应进疗效账本，实际 {} 条",
        effects_rows.len()
    );

    // 但延迟臂必须留痕于 AB 账本，且状态为待投递
    let ab_rows = experiment::load_assignments_at(&ab_ledger);
    assert_eq!(ab_rows.len(), 1, "延迟臂应有 1 条 AB 记录");
    assert_eq!(ab_rows[0].arm, "control");
    assert_eq!(ab_rows[0].status, experiment::STATUS_DEFERRED);
    assert!(ab_rows[0].deliver_at > ab_rows[0].assigned_ts, "延迟臂应有投递时点");

    let _ = std::fs::remove_file(&ab_ledger);
    let _ = std::fs::remove_file(&effects);
    let _ = std::fs::remove_file(&injections);
    let _ = std::fs::remove_dir_all(&defer_dir);
    let _ = std::fs::remove_dir(&dir);
    std::env::remove_var("AGENT_BODY_EAGLE_AB");
    std::env::remove_var("AGENT_BODY_EAGLE_EFFECTS");
    std::env::remove_var("AGENT_BODY_DEFER_DIR");
    std::env::remove_var("AGENT_BODY_EAGLE_INJECTIONS");
    std::env::remove_var("AGENT_BODY_EAGLE_SNAPSHOTS");
}

#[test]
fn test_experiment_disabled_keeps_phase96_behavior() {
    let _env = common::env_lock();
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("off");
    let ab_ledger = dir.join("ab.jsonl");
    let effects = dir.join("effects.jsonl");
    let snapshots = dir.join("snapshots.jsonl");
    let _ = std::fs::remove_file(&ab_ledger);
    let _ = std::fs::remove_file(&effects);
    let _ = std::fs::remove_file(&snapshots);
    std::env::set_var("AGENT_BODY_EAGLE_AB", &ab_ledger);
    std::env::set_var("AGENT_BODY_EAGLE_EFFECTS", &effects);
    // 画像快照账本隔离——处方扫描会采集画像，不能污染生产基线
    std::env::set_var("AGENT_BODY_EAGLE_SNAPSHOTS", &snapshots);

    let storage = Storage::open_in_memory().expect("open storage");
    let conv = format!("eagle-ab-off-{}", std::process::id());
    for i in 0..6 {
        let rec = mk(&conv, "edit_file", "/tmp/off.rs", 1_700_000_000 + (i as i64) * 10);
        storage.insert_audit_event(&rec).expect("insert");
    }

    // 实验默认关闭
    let cfg = agent_body::config::Config::default();
    assert!(!cfg.runtime.token_guard_eagle_ab_enabled, "实验必须默认关闭");

    let outcome = agent_body::hooks::remedy_feedback::apply_remedy_with(&storage, &cfg, &conv)
        .expect("应检出重复调用浪费点");
    assert_eq!(outcome.reason, "pushed", "实验关闭时应照常回灌");
    assert!(outcome.pushed, "实验关闭时应写入 rx 信箱");
    assert_eq!(outcome.ab_arm, "", "实验关闭时不应有分组");

    let ab_rows = experiment::load_assignments_at(&ab_ledger);
    assert!(ab_rows.is_empty(), "实验关闭时不应写 AB 账本");

    let effects_rows = agent_body::audit::eagle::effect::load_effects_at(&effects);
    assert_eq!(effects_rows.len(), 1, "实验关闭时应照常写疗效账本");

    // 清理回灌信箱残留（真实 ~/.agent-body/tmp 不得留测试垃圾）
    let _ = std::fs::remove_file(agent_body::hooks::prescription::rx_cache_path_for_conv(&conv));

    let _ = std::fs::remove_file(&ab_ledger);
    let _ = std::fs::remove_file(&effects);
    let _ = std::fs::remove_dir(&dir);
    std::env::remove_var("AGENT_BODY_EAGLE_AB");
    std::env::remove_var("AGENT_BODY_EAGLE_EFFECTS");
}

#[test]
fn test_deferred_prescription_is_delivered_when_due() {
    let _env = common::env_lock();
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("deliver");
    let ab_ledger = dir.join("ab.jsonl");
    let defer_dir = dir.join("defer");
    let injections = dir.join("injections.jsonl");
    let snapshots = dir.join("snapshots.jsonl");
    let _ = std::fs::remove_file(&ab_ledger);
    let _ = std::fs::remove_file(&injections);
    let _ = std::fs::remove_file(&snapshots);
    std::env::set_var("AGENT_BODY_EAGLE_AB", &ab_ledger);
    std::env::set_var("AGENT_BODY_DEFER_DIR", &defer_dir);
    // 注入账本隔离——处方消费会记账，不能污染生产账本
    std::env::set_var("AGENT_BODY_EAGLE_INJECTIONS", &injections);
    // 画像快照账本隔离——处方扫描会采集画像，不能污染生产基线
    std::env::set_var("AGENT_BODY_EAGLE_SNAPSHOTS", &snapshots);

    let storage = Storage::open_in_memory().expect("open storage");
    let conv = format!("eagle-ab-deliver-{}", std::process::id());
    for i in 0..6 {
        let rec = mk(&conv, "edit_file", "/tmp/deliver.rs", 1_700_000_000 + (i as i64) * 10);
        storage.insert_audit_event(&rec).expect("insert");
    }

    let mut cfg = agent_body::config::Config::default();
    cfg.runtime.token_guard_eagle_ab_enabled = true;
    cfg.runtime.token_guard_eagle_ab_control_pct = 100;
    cfg.runtime.token_guard_eagle_ab_defer_seconds = 600;
    cfg.runtime.token_guard_eagle_ab_salt = "v1".to_string();

    let outcome = agent_body::hooks::remedy_feedback::apply_remedy_with(&storage, &cfg, &conv)
        .expect("应检出重复调用浪费点");
    assert_eq!(outcome.reason, "deferred");

    // 未到期不投
    let pending = ab_experiment::pending_for_conv(&conv);
    assert_eq!(pending.len(), 1, "延迟队列应有 1 条待投递");
    let early = ab_experiment::flush_due(&conv, chrono::Utc::now().timestamp());
    assert!(early.is_empty(), "未到期不得投递");

    // 到期必投
    let due_ts = pending[0].1.deliver_at;
    let outcomes = ab_experiment::flush_due(&conv, due_ts);
    assert_eq!(outcomes.len(), 1, "到期应投递 1 条");
    assert_eq!(outcomes[0].status, experiment::STATUS_DELIVERED);

    let popped = agent_body::hooks::prescription::pop_rx_cache(&serde_json::json!({
        "conversationId": &conv
    }))
    .expect("延迟处方到期后应进入 Agent 上下文");
    assert!(popped.contains("agent-body 效能处方"), "回灌文本: {}", popped);

    let ab_rows = experiment::load_assignments_at(&ab_ledger);
    assert_eq!(ab_rows.len(), 1);
    assert_eq!(ab_rows[0].status, experiment::STATUS_DELIVERED);
    assert!(ab_rows[0].delivered_ts >= due_ts);

    let _ = std::fs::remove_file(&ab_ledger);
    let _ = std::fs::remove_file(&injections);
    let _ = std::fs::remove_dir_all(&defer_dir);
    let _ = std::fs::remove_dir(&dir);
    std::env::remove_var("AGENT_BODY_EAGLE_AB");
    std::env::remove_var("AGENT_BODY_DEFER_DIR");
    std::env::remove_var("AGENT_BODY_EAGLE_INJECTIONS");
    std::env::remove_var("AGENT_BODY_EAGLE_SNAPSHOTS");
}

#[test]
fn test_report_json_has_stable_keys() {
    let _env = common::env_lock();
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("json");
    let ab_ledger = dir.join("ab.jsonl");
    let _ = std::fs::remove_file(&ab_ledger);
    std::env::set_var("AGENT_BODY_EAGLE_AB", &ab_ledger);

    let storage = Storage::open_in_memory().expect("open storage");
    let report = experiment::build_experiment_from_storage(&storage, 7, chrono::Utc::now().timestamp());
    let v = serde_json::to_value(&report).expect("serialize");
    for key in ["scope", "summary", "discipline", "records", "truncated", "basis_note"] {
        assert!(v.get(key).is_some(), "报告缺键 {}", key);
    }
    let s = v.get("summary").unwrap();
    for key in [
        "window_days",
        "has_assignments",
        "salt",
        "treatment",
        "control",
        "ate",
        "ate_common",
        "observational_did",
        "placebo_did",
        "bias",
        "ate_onset_verified",
        "verdict",
        "verdict_note",
    ] {
        assert!(s.get(key).is_some(), "summary 缺键 {}", key);
    }
    assert_eq!(report.discipline.len(), 10, "诚实性纪律应为 10 条");

    let _ = std::fs::remove_file(&ab_ledger);
    let _ = std::fs::remove_dir(&dir);
    std::env::remove_var("AGENT_BODY_EAGLE_AB");
}
