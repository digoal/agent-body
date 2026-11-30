//! Phase 92: 处方回灌 → 疗效基线记录的端到端集成测试
//!
//! 覆盖三段链路：
//! 1. 会话浪费形态 → Eagle 开出处方（`build_session_remedy`）
//! 2. 处方 → 写入 `rx_cache` 通道（下一轮 PreInvocation 注入）+ 沉淀为 `memories`
//! 3. 处方 → 记录疗效基线（before 窗），等待 after 窗走满后判定

use agent_body::audit::{AuditEventInput, AuditLogger};
use agent_body::storage::models::AuditQueryFilter;
use agent_body::storage::Storage;

mod common;

fn conv_id() -> String {
    format!("eagle-effect-test-{}", std::process::id())
}

#[test]
fn test_prescription_is_pushed_remembered_and_baselined() {
    let _env = common::env_lock();
    // 疗效账本隔离到临时文件（避免污染真实账本）
    let dir = std::env::temp_dir().join(format!("eagle-effect-ledger-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let ledger = dir.join("effects.jsonl");
    let injections = dir.join("injections.jsonl");
    let _ = std::fs::remove_file(&ledger);
    let _ = std::fs::remove_file(&injections);
    std::env::set_var("AGENT_BODY_EAGLE_EFFECTS", &ledger);
    // 注入账本隔离——处方消费会记账，不能污染真实 ~/.agent-body
    std::env::set_var("AGENT_BODY_EAGLE_INJECTIONS", &injections);
    // 配置隔离——apply_remedy 会读真实配置，随机化对照组开关必须不受宿主配置影响
    // 画像快照账本隔离——处方扫描会采集画像，不能污染生产基线
    let snapshots = dir.join("snapshots.jsonl");
    let _ = std::fs::remove_file(&snapshots);
    std::env::set_var("AGENT_BODY_EAGLE_SNAPSHOTS", &snapshots);
    let cfg_path = dir.join("config.toml");
    std::fs::write(&cfg_path, "[runtime]\ntoken_guard_eagle_ab_enabled = false\n").expect("write config");
    std::env::set_var("AGENT_BODY_CONFIG", &cfg_path);

    let storage = Storage::open_in_memory().expect("open storage");
    let conv = conv_id();

    // 1. 制造「同一文件被反复改写」形态：6 次同目标 edit_file（写类阈值 ≥5 次重复）
    for i in 0..6 {
        let rec = AuditLogger::record(
            &storage,
            AuditEventInput::in_agent("hook", "hook_pre_guard", "edit_file")
                .with_session(&conv)
                .with_target("tool_arg", "/tmp/eagle-effect-target.rs")
                .with_outcome("success")
                .with_elapsed_us(1000 * (i + 1)),
        )
        .expect("record");
        assert!(rec.is_some(), "审计事件应落库");
    }

    // 2. 开出处方并回灌
    let outcome = agent_body::hooks::remedy_feedback::apply_remedy(&storage, &conv)
        .expect("应有处方（检出重复调用浪费点）");
    assert_eq!(outcome.reason, "pushed");
    assert!(outcome.pushed, "处方应写入 rx_cache 通道");
    assert_eq!(outcome.severity, "critical", "5 次重复改写同一文件应判 critical");
    assert!(
        outcome.memory_id.is_some(),
        "critical 级处方应沉淀为 memories(type=experience)"
    );

    // 3. 处方文本确实落在该会话的 rx_cache 通道里
    let popped = agent_body::hooks::prescription::pop_rx_cache(&serde_json::json!({
        "conversationId": &conv
    }))
    .expect("处方应可被 PreInvocation 弹出");
    assert!(popped.contains("agent-body 效能处方"), "回灌文本: {}", popped);
    assert!(popped.contains("重复调用"), "回灌文本: {}", popped);

    // 4. 记忆确实沉淀了（可被召回）
    let mems = storage.list_all_memories(50).expect("list memories");
    assert!(
        mems.iter().any(|m| m.source_session.as_deref() == Some(conv.as_str())),
        "应沉淀带 source_session 的经验记忆"
    );

    // 5. 疗效基线已记录（before 窗命中重复调用）
    let effects = agent_body::audit::eagle::effect::load_effects_at(&ledger);
    assert_eq!(effects.len(), 1, "应记录 1 条疗效基线，实际 {}", effects.len());
    let eff = &effects[0];
    assert_eq!(eff.conv_id, conv);
    assert_eq!(eff.kind, "repeat_call");
    assert_eq!(eff.action_fingerprint, "hook_pre_guard:edit_file");
    assert_eq!(eff.verdict, "pending", "刚推送时尚未到判定时点");
    assert!(eff.baseline_calls >= 6, "before 窗基数: {}", eff.baseline_calls);
    assert!(eff.baseline_hits >= 5, "before 窗命中: {}", eff.baseline_hits);

    // 6. after 窗未走满前不下结论（诚实性纪律）
    let measured = agent_body::audit::eagle::effect::measure_effect(&[], eff, eff.pushed_ts + 10);
    assert_eq!(measured.verdict, "pending");
    assert!(measured.note.contains("还差"));

    let _ = std::fs::remove_file(&ledger);
    let _ = std::fs::remove_file(&injections);
    let _ = std::fs::remove_file(&snapshots);
    let _ = std::fs::remove_dir(&dir);
    std::env::remove_var("AGENT_BODY_EAGLE_EFFECTS");
    std::env::remove_var("AGENT_BODY_EAGLE_INJECTIONS");
    std::env::remove_var("AGENT_BODY_EAGLE_SNAPSHOTS");
    std::env::remove_var("AGENT_BODY_CONFIG");
}

#[test]
fn test_placeholder_session_gets_no_prescription() {
    let _env = common::env_lock();
    let storage = Storage::open_in_memory().expect("open storage");
    for _i in 0..5 {
        AuditLogger::record(
            &storage,
            AuditEventInput::in_agent("hook", "hook_pre_guard", "edit_file")
                .with_session("mcp-live")
                .with_target("tool_arg", "/tmp/placeholder.rs")
                .with_elapsed_us(500),
        )
        .expect("record");
    }
    let rows = storage
        .query_audit_events(&AuditQueryFilter {
            domain: Some("IN_AGENT".to_string()),
            session_id: Some("mcp-live".to_string()),
            limit: 50,
            ..Default::default()
        })
        .expect("query");
    assert!(!rows.is_empty(), "前置条件：事件应已落库");
    assert!(
        agent_body::hooks::remedy_feedback::apply_remedy(&storage, "mcp-live").is_none(),
        "本体占位会话无 rx_cache 通道，不应开处方"
    );
}
