//! Phase 93: 画像快照基线与劣化告警的端到端集成测试
//!
//! 覆盖三段链路：
//! 1. Agent 动作 → 画像快照（固定 24h 口径）落账本
//! 2. 历史快照不足 → 不下结论；足够 → 出基线偏差报告
//! 3. 画像相对基线劣化 → 告警处方回灌到 Agent 下一轮上下文（rx_cache 通道）

use std::path::PathBuf;

use agent_body::audit::{AuditEventInput, AuditLogger};
use agent_body::audit::eagle::snapshot;
use agent_body::storage::Storage;

mod common;

fn agent_id() -> String {
    "agt-phase93".to_string()
}

fn conv_id() -> String {
    format!("eagle-baseline-test-{}", std::process::id())
}

fn now_ts() -> i64 {
    chrono::Utc::now().timestamp()
}

/// 隔离快照账本到临时文件（避免污染真实账本）
fn isolate_ledger(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("eagle-baseline-{}-{}", tag, std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let ledger = dir.join("snapshots.jsonl");
    let _ = std::fs::remove_file(&ledger);
    std::env::set_var("AGENT_BODY_EAGLE_SNAPSHOTS", &ledger);
    // 疗效账本一并隔离——处方回灌会写疗效基线，不能落到真实账本
    std::env::set_var("AGENT_BODY_EAGLE_EFFECTS", dir.join("effects.jsonl"));
    // 注入账本同样隔离——处方消费时会记账，不能污染真实 ~/.agent-body
    std::env::set_var("AGENT_BODY_EAGLE_INJECTIONS", dir.join("injections.jsonl"));
    // 配置同样隔离——apply_remedy 会读真实配置，随机化对照组开关必须不受宿主配置影响
    let cfg_path = dir.join("config.toml");
    let _ = std::fs::write(&cfg_path, "[runtime]\ntoken_guard_eagle_ab_enabled = false\n");
    std::env::set_var("AGENT_BODY_CONFIG", &cfg_path);
    ledger
}

fn cleanup_ledger(ledger: &std::path::Path) {
    let _ = std::fs::remove_file(ledger);
    if let Some(parent) = ledger.parent() {
        let _ = std::fs::remove_dir(parent);
    }
    std::env::remove_var("AGENT_BODY_EAGLE_SNAPSHOTS");
    std::env::remove_var("AGENT_BODY_EAGLE_EFFECTS");
    std::env::remove_var("AGENT_BODY_EAGLE_INJECTIONS");
    std::env::remove_var("AGENT_BODY_CONFIG");
    // 清理本会话的回灌状态文件（避免残留到真实 ~/.agent-body/tmp）
    let _ = std::fs::remove_file(agent_body::hooks::remedy_feedback::state_path(&conv_id()));
}

/// 播一批互不重复的读事件（撑够样本量，不产生浪费）
fn seed_reads(storage: &Storage, agent: &str, conv: &str, n: usize) {
    for i in 0..n {
        AuditLogger::record(
            storage,
            AuditEventInput::in_agent("hook", "hook_pre_guard", "read_file")
                .with_actor(agent)
                .with_session(conv)
                .with_target("tool_arg", format!("/tmp/phase93/read-{}.rs", i))
                .with_elapsed_us(1000),
        )
        .expect("record");
    }
}

/// 播一批对同一目标的反复改写（写类重复浪费）
fn seed_repeat_edits(storage: &Storage, agent: &str, conv: &str, n: usize) {
    for i in 0..n {
        AuditLogger::record(
            storage,
            AuditEventInput::in_agent("hook", "hook_pre_guard", "edit_file")
                .with_actor(agent)
                .with_session(conv)
                .with_target("tool_arg", "/tmp/phase93/hot.rs")
                .with_elapsed_us(1000 * (i as i64 + 1)),
        )
        .expect("record");
    }
}

/// 写一份历史快照（健康画像：与只读事件形态一致，零浪费）
fn seed_healthy_snapshot(ledger: &std::path::Path, agent: &str, ts: i64) {
    let snap = snapshot::ProfileSnapshot {
        snapshot_id: snapshot::snapshot_id(agent, snapshot::SNAPSHOT_WINDOW, snapshot::bucket_of(ts)),
        agent_id: agent.to_string(),
        window: snapshot::SNAPSHOT_WINDOW.to_string(),
        captured_at: chrono::DateTime::from_timestamp(ts, 0)
            .map(|d| d.to_rfc3339())
            .unwrap_or_default(),
        captured_ts: ts,
        events: 120,
        sessions: 6,
        failed_calls: 0,
        failed_ratio: 0.0,
        wasted_calls: 0,
        wasted_ratio: 0.0,
        repeat_ratio: 0.0,
        zero_hit_rate: 0.0,
        body_dependence: 0.0,
        est_tokens: 0,
        avg_tokens_per_event: 0.0,
        large_output_calls: 0,
        source: snapshot::SOURCE_RUNTIME.to_string(),
    };
    assert!(snapshot::append_snapshot_at(ledger, &snap));
}

#[test]
fn test_baseline_needs_history_before_concluding() {
    let _env = common::env_lock();
    let ledger = isolate_ledger("history");
    let storage = Storage::open_in_memory().expect("storage");
    let agent = agent_id();
    let conv = conv_id();
    seed_reads(&storage, &agent, &conv, 30);

    // 1. 无历史快照 → 基线不足，不下结论、不告警
    let rep = snapshot::analyze_from_storage(storage.provider().as_ref(), Some(&agent), now_ts())
        .expect("应有基线报告");
    assert_eq!(rep.verdict, "insufficient_baseline");
    assert!(rep.alerts.is_empty(), "基线不足不得告警");
    assert!(rep.verdict_reason.contains("历史快照仅 0 份"));

    // 2. 补 3 份健康历史快照 → 具备基线，可出结论
    for i in 1..=3 {
        seed_healthy_snapshot(&ledger, &agent, now_ts() - i * 3600);
    }
    let rep2 = snapshot::analyze_from_storage(storage.provider().as_ref(), Some(&agent), now_ts())
        .expect("应有基线报告");
    assert_ne!(
        rep2.verdict, "insufficient_baseline",
        "3 份历史快照后应给出基线结论"
    );
    assert_eq!(rep2.baseline_candidates, 3);
    assert_eq!(rep2.baseline.as_ref().expect("基线").wasted_ratio, 0.0);
    assert_eq!(rep2.verdict, "stable", "当前画像与健康基线一致，应判稳定");

    cleanup_ledger(&ledger);
}

#[test]
fn test_degradation_alert_reaches_agent_context() {
    let _env = common::env_lock();
    let ledger = isolate_ledger("degrade");
    let storage = Storage::open_in_memory().expect("storage");
    let agent = agent_id();
    let conv = conv_id();

    // 历史基线：健康画像（零浪费）
    for i in 1..=3 {
        seed_healthy_snapshot(&ledger, &agent, now_ts() - i * 3600);
    }

    // 当前：大量重复改写同一文件 → 浪费占比显著高于基线
    seed_reads(&storage, &agent, &conv, 30);
    seed_repeat_edits(&storage, &agent, &conv, 6);

    let outcome = agent_body::hooks::remedy_feedback::apply_remedy(&storage, &conv)
        .expect("应有处置结果");
    assert!(outcome.pushed, "应写入 rx_cache 通道");
    assert_eq!(outcome.baseline_verdict, "degraded", "相对基线应判劣化");
    assert!(outcome.alerts >= 1, "应产生劣化告警");
    assert!(outcome.alerts_pushed, "告警应注入 Agent 上下文");

    let popped = agent_body::hooks::prescription::pop_rx_cache(&serde_json::json!({
        "conversationId": &conv
    }))
    .expect("回灌文本应可弹出");
    assert!(popped.contains("画像劣化"), "回灌文本: {}", popped);
    assert!(popped.contains("浪费调用占比"), "回灌文本: {}", popped);
    assert!(popped.contains("效能处方"), "会话级处方与画像告警应并存: {}", popped);

    cleanup_ledger(&ledger);
}

#[test]
fn test_insufficient_current_sample_yields_no_alert() {
    let _env = common::env_lock();
    let ledger = isolate_ledger("small");
    let storage = Storage::open_in_memory().expect("storage");
    let agent = agent_id();
    let conv = conv_id();

    for i in 1..=3 {
        seed_healthy_snapshot(&ledger, &agent, now_ts() - i * 3600);
    }
    // 当前窗口事件远不足 20 条 → 偏差是噪声，不下结论、不告警
    seed_repeat_edits(&storage, &agent, &conv, 3);

    let outcome = agent_body::hooks::remedy_feedback::apply_remedy(&storage, &conv)
        .expect("应有处置结果");
    assert_eq!(outcome.baseline_verdict, "insufficient_data");
    assert_eq!(outcome.alerts, 0, "样本不足不得告警");
    assert!(!outcome.alerts_pushed);
    assert!(!outcome.pushed, "既无处方也无告警，不应写入通道");

    cleanup_ledger(&ledger);
}

#[test]
fn test_placeholder_session_gets_no_baseline_alert() {
    let _env = common::env_lock();
    let ledger = isolate_ledger("placeholder");
    let storage = Storage::open_in_memory().expect("storage");
    let agent = agent_id();

    for i in 1..=3 {
        seed_healthy_snapshot(&ledger, &agent, now_ts() - i * 3600);
    }
    seed_reads(&storage, &agent, "mcp-live", 30);
    seed_repeat_edits(&storage, &agent, "mcp-live", 6);

    // 占位会话没有 rx_cache 通道，不应回灌
    assert!(
        agent_body::hooks::remedy_feedback::apply_remedy(&storage, "mcp-live").is_none(),
        "占位会话不应开处方、不应注入告警"
    );

    cleanup_ledger(&ledger);
}
