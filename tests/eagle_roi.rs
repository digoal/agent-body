//! Phase 96: 本体净值账（本体自身开销 vs 本体收益）端到端集成测试
//!
//! 覆盖：收益/成本/净值三件套的端到端计算、注入账本写入不阻断主链路、
//! 重建口径回溯、窗口过滤、空数据不下结论、负净值如实报负、JSON 键稳定性。

use std::sync::Mutex;

use agent_body::audit::eagle::effect::{append_effect_at, build_pending_effect, RemedyEffect};
use agent_body::audit::eagle::roi;
use agent_body::storage::models::{AuditEventRecord, EffectivenessLedgerRecord};
use agent_body::storage::Storage;

mod common;

/// 依赖进程级环境变量的用例需串行（账本路径隔离）
static ENV_LOCK: Mutex<()> = Mutex::new(());

fn conv_id(tag: &str) -> String {
    format!("eagle-roi-test-{}-{}", tag, std::process::id())
}

/// 构造带可控时间戳的审计事件
fn mk(conv: &str, category: &str, action: &str, target: &str, ts: i64, delta: serde_json::Value) -> AuditEventRecord {
    AuditEventRecord {
        event_id: format!("roi-ev-{}-{}-{}", conv, action, ts),
        trace_id: "tr-roi-test".to_string(),
        session_id: conv.to_string(),
        domain: "IN_AGENT".to_string(),
        actor_kind: "agent_session".to_string(),
        actor_id: "agt-roi-test".to_string(),
        source_channel: "agy".to_string(),
        category: category.to_string(),
        action: action.to_string(),
        target_type: "file".to_string(),
        target_id: target.to_string(),
        concurrency_mode: None,
        outcome: "success".to_string(),
        before_after_delta: delta,
        elapsed_us: 1_500,
        evidence_sha256: String::new(),
        created_at: chrono::DateTime::from_timestamp(ts, 0)
            .map(|d| d.to_rfc3339())
            .unwrap_or_default(),
    }
}

/// 写入一条有效性账本记录（收益 B 口径）
fn seed_ledger(storage: &Storage, id: &str, tokens_saved: i64, created_at: String) {
    let rec = EffectivenessLedgerRecord {
        event_id: id.to_string(),
        session_id: "roi-sess".to_string(),
        source_channel: "mcp".to_string(),
        tool_or_action: "body_skill_route".to_string(),
        provenance_rule: "PR-01".to_string(),
        baseline_tokens: tokens_saved + 100,
        body_tokens: 100,
        tokens_saved,
        baseline_rounds: 3,
        body_rounds: 1,
        rounds_saved: 2,
        hazard_intercepted: 0,
        noise_blocked: 0,
        elapsed_us: 450,
        evidence_summary: "roi test".to_string(),
        created_at,
    };
    storage
        .insert_effectiveness_event(&rec)
        .expect("insert effectiveness ledger");
}

/// 写入一条注入账本记录（成本 ① 实测口径）
fn write_injection(path: &std::path::Path, conv: &str, ts: i64, tokens: u64) {
    let rec = serde_json::json!({
        "conv_id": conv,
        "injected_at": chrono::DateTime::from_timestamp(ts, 0)
            .map(|d| d.to_rfc3339())
            .unwrap_or_default(),
        "injected_ts": ts,
        "bytes": tokens * 3,
        "est_tokens": tokens,
    });
    let mut content = std::fs::read_to_string(path).unwrap_or_default();
    content.push_str(&format!("{}\n", rec));
    std::fs::write(path, content).expect("write injection ledger");
}

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("eagle-roi-{}", tag));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

#[test]
fn test_end_to_end_net_value() {
    let _env = common::env_lock();
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("e2e");
    let injections = dir.join("injections.jsonl");
    let effects = dir.join("effects.jsonl");
    let _ = std::fs::remove_file(&injections);
    let _ = std::fs::remove_file(&effects);
    std::env::set_var("AGENT_BODY_EAGLE_INJECTIONS", &injections);
    std::env::set_var("AGENT_BODY_EAGLE_EFFECTS", &effects);

    let storage = Storage::open_in_memory().expect("open storage");
    let now = chrono::Utc::now().timestamp();
    let now_iso = chrono::DateTime::from_timestamp(now, 0)
        .map(|d| d.to_rfc3339())
        .unwrap_or_default();

    // 收益 B：规则基线节省 5000 tok
    seed_ledger(&storage, "roi-ev-1", 5000, now_iso.clone());
    // 成本 ①：注入 300 tok
    write_injection(&injections, "roi-conv", now, 300);
    // 成本 ②：本体自身调用输出 200 tok
    let ev = mk(
        "roi-conv",
        "tool_call",
        "body_asset_search",
        "/tmp/x",
        now - 10,
        serde_json::json!({"out_bytes": 800, "est_tokens": 200}),
    );
    storage.insert_audit_event(&ev).expect("insert");
    // 成本 ③：hook 延迟
    let hook = mk(
        "roi-conv",
        "hook_pre_guard",
        "read_file",
        "/tmp/y",
        now - 20,
        serde_json::json!({"hits": 1}),
    );
    storage.insert_audit_event(&hook).expect("insert");

    let rep = roi::build_roi_from_storage(&storage, 7, now);
    let s = &rep.summary;

    assert_eq!(rep.scope, "global");
    assert_eq!(s.benefit.ledger_saved_tokens, 5000);
    assert_eq!(s.cost.injection_tokens, 300);
    assert_eq!(s.injection.adopted, "measured");
    assert_eq!(s.injection.measured_tokens, 300);
    assert_eq!(s.cost.body_output_tokens, 200);
    assert_eq!(s.cost.body_output_calls, 1);
    assert_eq!(s.cost.body_hook_calls, 1);
    assert_eq!(s.cost.body_hook_p95_us, 1500);
    // 全本体净值 = B − ① − ② = 5000 − 300 − 200
    assert_eq!(s.net.body_net_tokens, Some(4500));
    assert_eq!(s.net.body_roi, Some(1000.0));
    assert!(!s.net.negative);
    assert_eq!(s.verdict, "positive");
    assert!(s.verdict_note.contains("净收益为正"));

    let _ = std::fs::remove_file(&injections);
    let _ = std::fs::remove_file(&effects);
    let _ = std::fs::remove_dir(&dir);
    std::env::remove_var("AGENT_BODY_EAGLE_INJECTIONS");
    std::env::remove_var("AGENT_BODY_EAGLE_EFFECTS");
}

#[test]
fn test_injection_ledger_write_does_not_block_pop() {
    let _env = common::env_lock();
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("pop");
    let injections = dir.join("injections.jsonl");
    let _ = std::fs::remove_file(&injections);
    std::env::set_var("AGENT_BODY_EAGLE_INJECTIONS", &injections);

    let conv = "roi-pop-conv";
    // rx_cache 通道固定落在 HOME 下——用例结束后必须清理，避免残留
    let rx_path = agent_body::hooks::prescription::rx_cache_path_for_conv(conv);
    let _ = std::fs::remove_file(&rx_path);
    let hint = "🧪 本体处方：重复调用同一文件，先读回当前内容再决定是否重写。";
    let pushed = agent_body::hooks::prescription::push_rx_hint(conv, hint);
    assert!(pushed, "处方应写入 rx_cache 通道");

    let popped = agent_body::hooks::prescription::pop_rx_cache(&serde_json::json!({
        "conversationId": conv
    }));
    assert!(popped.is_some(), "pop 必须返回处方内容（写账本不得阻断主链路）");
    let _ = std::fs::remove_file(&rx_path);

    let records = agent_body::hooks::prescription::load_injections();
    assert_eq!(records.len(), 1, "应记录 1 条注入");
    assert_eq!(records[0].conv_id, conv);
    assert!(records[0].est_tokens > 0, "注入 token 估算应大于 0");
    assert!(records[0].bytes > 0);

    let _ = std::fs::remove_file(&injections);
    let _ = std::fs::remove_dir(&dir);
    std::env::remove_var("AGENT_BODY_EAGLE_INJECTIONS");
}

#[test]
fn test_reconstructed_caliber_used_without_measurement() {
    let _env = common::env_lock();
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("rebuild");
    let injections = dir.join("injections.jsonl");
    let effects = dir.join("effects.jsonl");
    let _ = std::fs::remove_file(&injections);
    let _ = std::fs::remove_file(&effects);
    std::env::set_var("AGENT_BODY_EAGLE_INJECTIONS", &injections);
    std::env::set_var("AGENT_BODY_EAGLE_EFFECTS", &effects);

    let storage = Storage::open_in_memory().expect("open storage");
    let now = chrono::Utc::now().timestamp();
    let push = now - 3_600;
    let conv = conv_id("rebuild");

    // before 窗重复调用同一文件 → 触发 repeat_call 浪费形态 → 处方文本可重建
    for i in 0..6 {
        let ev = mk(
            &conv,
            "hook_pre_guard",
            "edit_file",
            "/tmp/a.rs",
            push - 200 + (i as i64) * 10,
            serde_json::json!({"hits": 1}),
        );
        storage.insert_audit_event(&ev).expect("insert");
    }
    let events = agent_body::audit::eagle::remedy::load_session_events(&storage, &conv);
    let eff: RemedyEffect = build_pending_effect(
        &events,
        &conv,
        "agt-roi-test",
        "repeat_call",
        "hook_pre_guard:edit_file",
        "/tmp/a.rs",
        push,
    );
    assert!(append_effect_at(&effects, &eff), "处方应写入疗效账本");

    let rep = roi::build_roi_from_storage(&storage, 7, now);
    let s = &rep.summary;
    assert_eq!(s.injection.measured_tokens, 0, "无实测注入");
    assert!(s.injection.reconstructed_tokens > 0, "重建口径应给出注入体积估计");
    assert_eq!(s.injection.adopted, "reconstructed");
    assert_eq!(s.cost.injection_tokens, s.injection.reconstructed_tokens);
    assert_eq!(s.injection.deviation_pct, None, "无实测时无偏差可比");

    let _ = std::fs::remove_file(&injections);
    let _ = std::fs::remove_file(&effects);
    let _ = std::fs::remove_dir(&dir);
    std::env::remove_var("AGENT_BODY_EAGLE_INJECTIONS");
    std::env::remove_var("AGENT_BODY_EAGLE_EFFECTS");
}

#[test]
fn test_window_filters_old_injections() {
    let _env = common::env_lock();
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("window");
    let injections = dir.join("injections.jsonl");
    let effects = dir.join("effects.jsonl");
    let _ = std::fs::remove_file(&injections);
    let _ = std::fs::remove_file(&effects);
    std::env::set_var("AGENT_BODY_EAGLE_INJECTIONS", &injections);
    std::env::set_var("AGENT_BODY_EAGLE_EFFECTS", &effects);

    let storage = Storage::open_in_memory().expect("open storage");
    let now = chrono::Utc::now().timestamp();
    // 100 天前的注入 → 不在 7 天窗口内
    write_injection(&injections, "roi-old", now - 100 * 86_400, 999);

    let rep = roi::build_roi_from_storage(&storage, 7, now);
    assert_eq!(rep.summary.injection.measured_tokens, 0, "窗口外注入不应计入");
    assert_eq!(rep.summary.injection.measured_count, 0);

    let _ = std::fs::remove_file(&injections);
    let _ = std::fs::remove_file(&effects);
    let _ = std::fs::remove_dir(&dir);
    std::env::remove_var("AGENT_BODY_EAGLE_INJECTIONS");
    std::env::remove_var("AGENT_BODY_EAGLE_EFFECTS");
}

#[test]
fn test_empty_data_yields_no_conclusion() {
    let _env = common::env_lock();
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("empty");
    let injections = dir.join("injections.jsonl");
    let effects = dir.join("effects.jsonl");
    let _ = std::fs::remove_file(&injections);
    let _ = std::fs::remove_file(&effects);
    std::env::set_var("AGENT_BODY_EAGLE_INJECTIONS", &injections);
    std::env::set_var("AGENT_BODY_EAGLE_EFFECTS", &effects);

    let storage = Storage::open_in_memory().expect("open storage");
    let now = chrono::Utc::now().timestamp();
    let rep = roi::build_roi_from_storage(&storage, 7, now);
    assert_eq!(rep.summary.verdict, "insufficient_data");
    assert_eq!(rep.summary.net.body_net_tokens, None, "无数据不得拿 0 充数");
    assert_eq!(rep.summary.net.prescription_chain_net_tokens, None);
    assert_eq!(rep.summary.injection.adopted, "none");

    let _ = std::fs::remove_file(&injections);
    let _ = std::fs::remove_file(&effects);
    let _ = std::fs::remove_dir(&dir);
    std::env::remove_var("AGENT_BODY_EAGLE_INJECTIONS");
    std::env::remove_var("AGENT_BODY_EAGLE_EFFECTS");
}

#[test]
fn test_negative_net_is_reported_as_is() {
    let _env = common::env_lock();
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("negative");
    let injections = dir.join("injections.jsonl");
    let effects = dir.join("effects.jsonl");
    let _ = std::fs::remove_file(&injections);
    let _ = std::fs::remove_file(&effects);
    std::env::set_var("AGENT_BODY_EAGLE_INJECTIONS", &injections);
    std::env::set_var("AGENT_BODY_EAGLE_EFFECTS", &effects);

    let storage = Storage::open_in_memory().expect("open storage");
    let now = chrono::Utc::now().timestamp();
    let now_iso = chrono::DateTime::from_timestamp(now, 0)
        .map(|d| d.to_rfc3339())
        .unwrap_or_default();
    seed_ledger(&storage, "roi-ev-neg", 100, now_iso);
    write_injection(&injections, "roi-conv", now, 300);
    let ev = mk(
        "roi-conv",
        "tool_call",
        "body_asset_search",
        "/tmp/x",
        now - 10,
        serde_json::json!({"est_tokens": 200}),
    );
    storage.insert_audit_event(&ev).expect("insert");

    let rep = roi::build_roi_from_storage(&storage, 7, now);
    let s = &rep.summary;
    assert_eq!(s.net.body_net_tokens, Some(-400), "净亏必须如实报负");
    assert!(s.net.negative);
    assert_eq!(s.verdict, "negative");
    assert!(s.verdict_note.contains("净亏"));
    assert!(s.net.top_cost_item.contains("注入成本"), "应指出最大成本项");

    let _ = std::fs::remove_file(&injections);
    let _ = std::fs::remove_file(&effects);
    let _ = std::fs::remove_dir(&dir);
    std::env::remove_var("AGENT_BODY_EAGLE_INJECTIONS");
    std::env::remove_var("AGENT_BODY_EAGLE_EFFECTS");
}

#[test]
fn test_report_json_has_stable_keys() {
    let _env = common::env_lock();
    let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = temp_dir("json");
    let injections = dir.join("injections.jsonl");
    let effects = dir.join("effects.jsonl");
    let _ = std::fs::remove_file(&injections);
    let _ = std::fs::remove_file(&effects);
    std::env::set_var("AGENT_BODY_EAGLE_INJECTIONS", &injections);
    std::env::set_var("AGENT_BODY_EAGLE_EFFECTS", &effects);

    let storage = Storage::open_in_memory().expect("open storage");
    let now = chrono::Utc::now().timestamp();
    let rep = roi::build_roi_from_storage(&storage, 7, now);
    let v = serde_json::to_value(&rep).expect("serialize");
    for k in ["scope", "summary", "discipline", "basis_note"] {
        assert!(v.get(k).is_some(), "报告缺少字段 {}", k);
    }
    let s = v.get("summary").cloned().unwrap_or(serde_json::Value::Null);
    for k in [
        "benefit",
        "cost",
        "injection",
        "net",
        "verdict",
        "verdict_note",
        "audit_truncated",
    ] {
        assert!(s.get(k).is_some(), "汇总缺少字段 {}", k);
    }
    assert_eq!(rep.discipline.len(), 9);

    let _ = std::fs::remove_file(&injections);
    let _ = std::fs::remove_file(&effects);
    let _ = std::fs::remove_dir(&dir);
    std::env::remove_var("AGENT_BODY_EAGLE_INJECTIONS");
    std::env::remove_var("AGENT_BODY_EAGLE_EFFECTS");
}
