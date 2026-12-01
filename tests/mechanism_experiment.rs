//! Phase 98: 机制级随机化实验端到端测试
//!
//! 覆盖：会话级确定性分组、按机制独立盐、对照臂「延迟而非剥夺」、
//! 到期自动生效、干预账本记账、结局窗扫描、报告三端一致性所需字段。
//!
//! 隔离：所有 `AGENT_BODY_*` 环境变量指向临时目录，并用 `common::env_lock()`
//! 串行化（进程级全局状态，并行会互相覆盖）。

mod common;

use std::path::PathBuf;

use agent_body::audit::eagle::mechanism_experiment;
use agent_body::hooks::mech_experiment::{self, Mechanism};

fn temp_dir(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("mech-ab-{}-{}", tag, std::process::id()))
}

fn cfg_with(enabled: bool, pct: u8, defer: u64, mechanisms: &str) -> agent_body::config::Config {
    let mut c = agent_body::config::Config::default();
    c.runtime.token_guard_mech_ab_enabled = enabled;
    c.runtime.token_guard_mech_ab_control_pct = pct;
    c.runtime.token_guard_mech_ab_defer_seconds = defer;
    c.runtime.token_guard_mech_ab_salt = "v1".to_string();
    c.runtime.token_guard_mech_ab_mechanisms = mechanisms.to_string();
    c
}

/// 构造一段最小 transcript：PLANNER_RESPONSE 派发一次 read_file，紧随一条 GENERIC 输出
fn write_transcript(dir: &std::path::Path, conv: &str, created_at: &str, output: &str) -> PathBuf {
    let logs = dir.join(conv).join(".system_generated").join("logs");
    std::fs::create_dir_all(&logs).expect("mkdir");
    let path = logs.join("transcript_full.jsonl");
    let planner = serde_json::json!({
        "type": "PLANNER_RESPONSE",
        "step_index": 1,
        "created_at": created_at,
        "model": "test",
        "input_tokens": 10,
        "cache_read_tokens": 0,
        "output_tokens": 5,
        "tool_calls": [{"name": "read_file", "args": {"Path": "/tmp/x"}}]
    });
    let generic = serde_json::json!({
        "type": "GENERIC",
        "step_index": 2,
        "created_at": created_at,
        "content": output
    });
    let body = format!("{}\n{}\n", planner, generic);
    std::fs::write(&path, body).expect("write transcript");
    path
}

#[test]
fn assignment_is_deterministic_and_mechanism_independent() {
    let _env = common::env_lock();
    let cfg = cfg_with(true, 50, 600, "guard,distill,read_ledger");
    let a1 = mech_experiment::mechanism_arm("conv-1", Mechanism::Guard, &cfg);
    let a2 = mech_experiment::mechanism_arm("conv-1", Mechanism::Guard, &cfg);
    assert_eq!(a1, a2, "同会话同机制的分组必须稳定");
    let d = mech_experiment::mechanism_arm("conv-1", Mechanism::Distill, &cfg);
    assert_ne!(
        mech_experiment::mechanism_salt(Mechanism::Guard, &cfg),
        mech_experiment::mechanism_salt(Mechanism::Distill, &cfg),
        "不同机制必须使用独立盐（否则共臂污染）"
    );
    let _ = d;
}

#[test]
fn disabled_experiment_is_never_in_experiment() {
    let _env = common::env_lock();
    let dir = temp_dir("disabled");
    std::env::set_var("AGENT_BODY_MECH_DIR", &dir);
    let cfg = cfg_with(false, 50, 600, "guard,distill,read_ledger");
    let gate = mech_experiment::gate("conv-x", "agt", Mechanism::Guard, &cfg, 1_000);
    assert_eq!(gate, mech_experiment::Gate::NotInExperiment);
    assert!(!dir.exists(), "实验关闭时不应产生任何状态文件");
    std::env::remove_var("AGENT_BODY_MECH_DIR");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn control_arm_defers_then_becomes_effective() {
    let _env = common::env_lock();
    let dir = temp_dir("defer");
    std::env::set_var("AGENT_BODY_MECH_DIR", &dir);
    let cfg = cfg_with(true, 100, 600, "guard");
    let conv = "conv-control";
    let t0 = 1_000_000i64;

    let gate = mech_experiment::gate(conv, "agt", Mechanism::Guard, &cfg, t0);
    let assignment = mech_experiment::load_assignment(conv, Mechanism::Guard).expect("分配记录");
    assert_eq!(assignment.arm, "control", "control_pct=100 时应全部分到延迟臂");
    assert!(assignment.deliver_at > t0, "延迟臂必须晚于分配时刻生效");
    match gate {
        mech_experiment::Gate::Deferred { deliver_at } => {
            assert_eq!(deliver_at, assignment.deliver_at)
        }
        other => panic!("期望延迟臂，实际 {:?}", other),
    }

    // 到期必生效
    let gate2 = mech_experiment::gate(conv, "agt", Mechanism::Guard, &cfg, assignment.deliver_at);
    assert_eq!(gate2, mech_experiment::Gate::Active, "到期后机制必须自动生效");
    let after = mech_experiment::load_assignment(conv, Mechanism::Guard).expect("分配记录");
    assert_eq!(after.status, "delivered");

    std::env::remove_var("AGENT_BODY_MECH_DIR");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn treatment_arm_is_active_immediately() {
    let _env = common::env_lock();
    let dir = temp_dir("treatment");
    std::env::set_var("AGENT_BODY_MECH_DIR", &dir);
    let cfg = cfg_with(true, 0, 600, "guard");
    let conv = "conv-treat";
    let gate = mech_experiment::gate(conv, "agt", Mechanism::Guard, &cfg, 2_000);
    assert_eq!(gate, mech_experiment::Gate::Active);
    let assignment = mech_experiment::load_assignment(conv, Mechanism::Guard).expect("分配记录");
    assert_eq!(assignment.arm, "treatment");
    assert_eq!(assignment.deliver_at, assignment.assigned_ts);
    std::env::remove_var("AGENT_BODY_MECH_DIR");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn intervention_ledger_roundtrips_and_isolated() {
    let _env = common::env_lock();
    let dir = temp_dir("ledger");
    std::fs::create_dir_all(&dir).expect("mkdir");
    let ledger = dir.join("mech_interventions.jsonl");
    std::env::set_var("AGENT_BODY_MECH_INTERVENTIONS", &ledger);
    std::env::set_var("AGENT_BODY_MECH_DIR", dir.join("state"));

    mech_experiment::record_intervention(
        "conv-1",
        "agt",
        Mechanism::Guard,
        "overwrite",
        4096,
        false,
        "/tmp/x",
        1_700_000_000,
    );
    let loaded = mech_experiment::load_interventions();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].mechanism, "guard");
    assert_eq!(loaded[0].estimated_saved_bytes, 4096);
    assert!(!loaded[0].applied, "延迟臂被搁置的干预 applied=false");

    std::env::remove_var("AGENT_BODY_MECH_INTERVENTIONS");
    std::env::remove_var("AGENT_BODY_MECH_DIR");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn outcome_scan_counts_governed_tool_outputs_in_window() {
    let dir = temp_dir("scan");
    let created = "2026-01-01T00:00:00Z";
    let path = write_transcript(&dir, "conv-scan", created, &"x".repeat(400));
    let ts = chrono::DateTime::parse_from_rfc3339(created)
        .unwrap()
        .timestamp();
    let tokens = mechanism_experiment::scan_outcome_tokens(
        &path,
        ts - 10,
        ts + 10,
        Mechanism::Guard.governed_tools(),
    );
    assert_eq!(tokens, Some(100), "400 字节 → 100 token（bytes/4 口径）");

    let outside = mechanism_experiment::scan_outcome_tokens(
        &path,
        ts + 1000,
        ts + 2000,
        Mechanism::Guard.governed_tools(),
    );
    assert_eq!(outside, None, "窗口外不可估（不拿 0 充数）");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn report_reflects_assignments_and_stable_keys() {
    let _env = common::env_lock();
    let dir = temp_dir("report");
    std::env::set_var("AGENT_BODY_MECH_DIR", &dir);
    let cfg = cfg_with(true, 50, 600, "guard");
    let conv = "conv-report";
    let now_ts = 2_000_000i64;
    mech_experiment::gate(conv, "agt", Mechanism::Guard, &cfg, now_ts - 100);

    let assignments = mech_experiment::load_assignments();
    assert!(!assignments.is_empty(), "闸门应落一份分配状态");
    let report =
        mechanism_experiment::build_report(Mechanism::Guard, 7, now_ts, &assignments, &[]);
    assert!(report.summary.has_assignments);
    assert_eq!(report.summary.mechanism, "guard");
    let v = serde_json::to_value(&report).expect("json");
    for key in ["scope", "summary", "discipline", "records", "truncated", "basis_note"] {
        assert!(v.get(key).is_some(), "缺少顶层键 {}", key);
    }
    let summary = v.get("summary").unwrap();
    for key in [
        "window_days",
        "mechanism",
        "has_assignments",
        "treatment",
        "control",
        "ate_saved_tokens",
        "counterfactual_saved_tokens",
        "bias_tokens",
        "placebo_ate_mean",
        "exceeds_placebo",
        "verdict",
    ] {
        assert!(summary.get(key).is_some(), "缺少汇总键 {}", key);
    }
    assert_eq!(report.discipline.len(), 12);

    std::env::remove_var("AGENT_BODY_MECH_DIR");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn experiment_disabled_keeps_runtime_behavior_unchanged() {
    let _env = common::env_lock();
    let dir = temp_dir("off");
    std::env::set_var("AGENT_BODY_MECH_DIR", &dir);
    let cfg = cfg_with(false, 50, 600, "guard");
    let gate = mech_experiment::gate("conv-off", "agt", Mechanism::Guard, &cfg, 1_000);
    assert_eq!(gate, mech_experiment::Gate::NotInExperiment);
    assert!(mech_experiment::load_assignments().is_empty(), "关闭时不落分配记录");
    std::env::remove_var("AGENT_BODY_MECH_DIR");
    let _ = std::fs::remove_dir_all(&dir);
}
