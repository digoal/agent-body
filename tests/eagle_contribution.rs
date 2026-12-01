//! Phase 95: 本体净贡献趋势（长期归因聚合 · 时间序列）端到端集成测试
//!
//! 覆盖：跨 UTC 日分桶、净避免次数推导、反向归因计负、无对照不下结论、
//! 空账本空报告、趋势方向、Agent 维度聚合、token 不可估、窗口过滤、JSON 键稳定性。

use agent_body::audit::eagle::contribution;
use agent_body::audit::eagle::effect::{build_pending_effect, RemedyEffect};
use agent_body::storage::models::AuditEventRecord;
use agent_body::storage::Storage;

mod common;

/// 取 `days_ago` 天前某个 UTC 日的 12:00（保证落在该 UTC 日内）
fn utc_noon(days_ago: i64, now: i64) -> i64 {
    let day_start = now - now.rem_euclid(86_400);
    day_start - days_ago * 86_400 + 12 * 3600
}

/// 构造带可控时间戳的审计事件
fn mk(conv: &str, action: &str, target: &str, ts: i64, with_tokens: bool) -> AuditEventRecord {
    let delta = if with_tokens {
        serde_json::json!({"hits": 1, "out_bytes": 128})
    } else {
        serde_json::json!({"hits": 1})
    };
    AuditEventRecord {
        event_id: format!("ev-{}-{}-{}", conv, action, ts),
        trace_id: "tr-contribution-test".to_string(),
        session_id: conv.to_string(),
        domain: "IN_AGENT".to_string(),
        actor_kind: "agent_session".to_string(),
        actor_id: "agt-contribution-test".to_string(),
        source_channel: "agy".to_string(),
        category: "hook_pre_guard".to_string(),
        action: action.to_string(),
        target_type: "file".to_string(),
        target_id: target.to_string(),
        concurrency_mode: None,
        outcome: "success".to_string(),
        before_after_delta: delta,
        elapsed_us: 1_000,
        evidence_sha256: String::new(),
        created_at: chrono::DateTime::from_timestamp(ts, 0)
            .map(|d| d.to_rfc3339())
            .unwrap_or_default(),
    }
}

/// 写入 before / after 两窗事件
///
/// before 窗：处理组与对照组各 6 次重复调用同一目标；
/// after 窗：各自的重复命中数由参数决定（`hits` = 同目标事件数 − 1）
fn seed_events(
    storage: &Storage,
    conv: &str,
    push: i64,
    treatment_after_hits: usize,
    control_after_hits: usize,
    with_control: bool,
    with_tokens: bool,
) {
    let before_start = push - 200;
    let after_start = push + 10;

    for i in 0..6 {
        let rec = mk(conv, "edit_file", "/tmp/a.rs", before_start + (i as i64) * 10, with_tokens);
        storage.insert_audit_event(&rec).expect("insert");
    }
    if with_control {
        for i in 0..6 {
            let rec = mk(conv, "read_file", "/tmp/b.rs", before_start + (i as i64) * 10, with_tokens);
            storage.insert_audit_event(&rec).expect("insert");
        }
    }

    for i in 0..6 {
        let target = if i <= treatment_after_hits {
            "/tmp/a.rs".to_string()
        } else {
            format!("/tmp/a-{}.rs", i)
        };
        let rec = mk(conv, "edit_file", &target, after_start + (i as i64) * 10, with_tokens);
        storage.insert_audit_event(&rec).expect("insert");
    }
    if with_control {
        for i in 0..6 {
            let target = if i <= control_after_hits {
                "/tmp/b.rs".to_string()
            } else {
                format!("/tmp/b-{}.rs", i)
            };
            let rec = mk(conv, "read_file", &target, after_start + (i as i64) * 10, with_tokens);
            storage.insert_audit_event(&rec).expect("insert");
        }
    }
}

/// 构造一条待测疗效记录（不入账本，仅供报告聚合）
fn make_effect(storage: &Storage, conv: &str, agent: &str, push: i64) -> RemedyEffect {
    let events = agent_body::audit::eagle::remedy::load_session_events(storage, conv);
    build_pending_effect(
        &events,
        conv,
        agent,
        "repeat_call",
        "hook_pre_guard:edit_file",
        "/tmp/a.rs",
        push,
    )
}

#[test]
fn test_daily_buckets_split_across_utc_days() {
    let _env = common::env_lock();
    let storage = Storage::open_in_memory().expect("open storage");
    let now = chrono::Utc::now().timestamp();
    let day1 = utc_noon(2, now);
    let day2 = utc_noon(1, now);

    let c1 = "eagle-contrib-d1";
    let c2 = "eagle-contrib-d2";
    seed_events(&storage, c1, day1, 0, 5, true, true);
    seed_events(&storage, c2, day2, 0, 5, true, true);
    let e1 = make_effect(&storage, c1, "agt-a", day1);
    let e2 = make_effect(&storage, c2, "agt-b", day2);

    let rep = contribution::build_report_from_effects(
        &storage,
        &[e1.clone(), e2.clone()],
        None,
        30,
        now,
    );
    assert_eq!(rep.daily.len(), 2, "两个 UTC 日应分成两个桶");
    assert_eq!(rep.daily[0].prescriptions, 1);
    assert_eq!(rep.daily[1].prescriptions, 1);
    assert_eq!(rep.daily[0].day.len(), 10);
    assert_ne!(rep.daily[0].day, rep.daily[1].day);
    assert_eq!(rep.summary.total, 2);
}

#[test]
fn test_avoided_calls_derived_from_did() {
    let _env = common::env_lock();
    let storage = Storage::open_in_memory().expect("open storage");
    let now = chrono::Utc::now().timestamp();
    let push = now - 86_400;
    let conv = "eagle-contrib-avoided";
    seed_events(&storage, conv, push, 0, 5, true, true);
    let eff = make_effect(&storage, conv, "agt-a", push);

    let rep =
        contribution::build_report_from_effects(&storage, &[eff], None, 30, now);
    assert_eq!(rep.summary.attributed, 1, "应判定可归因");
    assert!(rep.summary.cumulative_avoided_calls > 0.0);
    assert_eq!(rep.summary.cumulative_excess_calls, 0.0);
    assert_eq!(
        rep.summary.cumulative_net_avoided_calls,
        rep.summary.cumulative_avoided_calls
    );
    // 净避免次数 = after 基数 × (−DiD)
    let rec = &rep.records[0];
    let expect = -(rec.did_estimate * 6.0);
    assert!(
        (rec.net_avoided_calls - expect).abs() < 1e-6,
        "净避免 {} 应等于 {:.4}",
        rec.net_avoided_calls,
        expect
    );
    assert_eq!(rec.contribution_role, "credited");
}

#[test]
fn test_contradicted_counted_as_negative() {
    let _env = common::env_lock();
    let storage = Storage::open_in_memory().expect("open storage");
    let now = chrono::Utc::now().timestamp();
    let push = now - 86_400;
    let conv = "eagle-contrib-contradicted";
    // 处理组不降、对照组大幅下降 → 处方相对对照组反而更差
    seed_events(&storage, conv, push, 5, 0, true, true);
    let eff = make_effect(&storage, conv, "agt-a", push);

    let rep = contribution::build_report_from_effects(&storage, &[eff], None, 30, now);
    assert_eq!(rep.summary.contradicted, 1, "应判定反向归因");
    assert_eq!(rep.summary.attributed, 0);
    assert_eq!(rep.summary.cumulative_avoided_calls, 0.0, "反向不得计入避免");
    assert!(rep.summary.cumulative_excess_calls > 0.0, "反向应计超额");
    assert!(rep.summary.cumulative_net_avoided_calls < 0.0, "净额应为负");
    assert_eq!(rep.records[0].contribution_role, "debited");
}

#[test]
fn test_no_control_yields_no_conclusion() {
    let _env = common::env_lock();
    let storage = Storage::open_in_memory().expect("open storage");
    let now = chrono::Utc::now().timestamp();
    let push = now - 86_400;
    let conv = "eagle-contrib-nocontrol";
    seed_events(&storage, conv, push, 0, 0, false, true);
    let eff = make_effect(&storage, conv, "agt-a", push);

    let rep = contribution::build_report_from_effects(&storage, &[eff], None, 30, now);
    assert_eq!(rep.summary.insufficient_control, 1);
    assert_eq!(rep.summary.attributed, 0);
    assert_eq!(rep.summary.cumulative_avoided_calls, 0.0);
    assert_eq!(rep.summary.cumulative_net_avoided_calls, 0.0);
    assert_eq!(rep.records[0].contribution_role, "excluded");
}

#[test]
fn test_empty_ledger_returns_empty_report() {
    let _env = common::env_lock();
    let storage = Storage::open_in_memory().expect("open storage");
    let now = chrono::Utc::now().timestamp();
    let rep = contribution::build_report_from_effects(&storage, &[], None, 7, now);
    assert_eq!(rep.summary.total, 0);
    assert_eq!(rep.summary.decidable, 0);
    assert!(rep.daily.is_empty());
    assert!(rep.by_agent.is_empty());
    assert_eq!(rep.summary.trend, "insufficient_data");
    assert_eq!(rep.summary.cumulative_net_avoided_calls, 0.0);
    assert_eq!(rep.discipline.len(), 10);
}

#[test]
fn test_trend_direction_across_days() {
    let _env = common::env_lock();
    let storage = Storage::open_in_memory().expect("open storage");
    let now = chrono::Utc::now().timestamp();
    let day1 = utc_noon(2, now);
    let day2 = utc_noon(1, now);

    // 前半段：两条反向归因（净贡献为负）
    let mut effects: Vec<RemedyEffect> = Vec::new();
    for (i, push) in [day1, day1].iter().enumerate() {
        let conv = format!("eagle-contrib-trend-a{}", i);
        seed_events(&storage, &conv, *push, 5, 0, true, true);
        effects.push(make_effect(&storage, &conv, "agt-a", *push));
    }
    // 后半段：两条可归因（净贡献为正）
    for (i, push) in [day2, day2].iter().enumerate() {
        let conv = format!("eagle-contrib-trend-b{}", i);
        seed_events(&storage, &conv, *push, 0, 5, true, true);
        effects.push(make_effect(&storage, &conv, "agt-a", *push));
    }

    let rep = contribution::build_report_from_effects(&storage, &effects, None, 30, now);
    assert_eq!(rep.summary.decidable, 4);
    assert_eq!(rep.summary.trend, "improving", "note: {}", rep.summary.trend_note);
    assert_eq!(rep.daily.len(), 2);
}

#[test]
fn test_agent_breakdown_and_filter() {
    let _env = common::env_lock();
    let storage = Storage::open_in_memory().expect("open storage");
    let now = chrono::Utc::now().timestamp();
    let push = now - 86_400;

    let c1 = "eagle-contrib-agent1";
    let c2 = "eagle-contrib-agent2";
    seed_events(&storage, c1, push, 0, 5, true, true);
    seed_events(&storage, c2, push, 0, 5, true, true);
    let e1 = make_effect(&storage, c1, "agt-1", push);
    let e2 = make_effect(&storage, c2, "agt-2", push);

    let rep = contribution::build_report_from_effects(&storage, &[e1, e2], None, 30, now);
    assert_eq!(rep.by_agent.len(), 2);
    let share: f64 = rep.by_agent.iter().map(|a| a.share_pct).sum();
    assert!((share - 100.0).abs() < 0.01, "份额合计 = {}", share);

    let filtered = contribution::build_report_from_effects(
        &storage,
        &[
            make_effect(&storage, c1, "agt-1", push),
            make_effect(&storage, c2, "agt-2", push),
        ],
        Some("agt-1"),
        30,
        now,
    );
    assert_eq!(filtered.agent_id, "agt-1");
    assert_eq!(filtered.by_agent.len(), 1);
    assert_eq!(filtered.by_agent[0].agent_id, "agt-1");
    assert_eq!(filtered.summary.total, 1);
}

#[test]
fn test_no_token_metering_reports_none() {
    let _env = common::env_lock();
    let storage = Storage::open_in_memory().expect("open storage");
    let now = chrono::Utc::now().timestamp();
    let push = now - 86_400;
    let conv = "eagle-contrib-notoken";
    // 事件不带 est_tokens / out_bytes → token 不可估
    seed_events(&storage, conv, push, 0, 5, true, false);
    let eff = make_effect(&storage, conv, "agt-a", push);

    let rep = contribution::build_report_from_effects(&storage, &[eff], None, 30, now);
    assert_eq!(rep.summary.attributed, 1);
    assert_eq!(
        rep.summary.cumulative_net_avoided_tokens, None,
        "无 token 计量时应报不可估，而非 0"
    );
    assert_eq!(rep.records[0].est_tokens_per_call, 0);
}

#[test]
fn test_window_filters_out_old_effects() {
    let _env = common::env_lock();
    let storage = Storage::open_in_memory().expect("open storage");
    let now = chrono::Utc::now().timestamp();
    let old_push = now - 100 * 86_400;
    let conv = "eagle-contrib-old";
    seed_events(&storage, conv, old_push, 0, 5, true, true);
    let eff = make_effect(&storage, conv, "agt-a", old_push);

    let rep = contribution::build_report_from_effects(&storage, std::slice::from_ref(&eff), None, 7, now);
    assert_eq!(rep.summary.total, 0, "窗口外处方不应进入报告");
    assert!(rep.daily.is_empty());

    let wide = contribution::build_report_from_effects(&storage, &[eff], None, 90, now);
    assert_eq!(wide.summary.total, 0, "100 天前的处方不在 90 天窗口内");
}

#[test]
fn test_report_json_has_stable_keys() {
    let _env = common::env_lock();
    let storage = Storage::open_in_memory().expect("open storage");
    let now = chrono::Utc::now().timestamp();
    let push = now - 86_400;
    let conv = "eagle-contrib-json";
    seed_events(&storage, conv, push, 0, 5, true, true);
    let eff = make_effect(&storage, conv, "agt-a", push);

    let rep = contribution::build_report_from_effects(&storage, &[eff], None, 30, now);
    let v = serde_json::to_value(&rep).expect("serialize");
    for k in [
        "agent_id",
        "window",
        "window_days",
        "generated_at",
        "summary",
        "daily",
        "by_agent",
        "records",
        "truncated",
        "discipline",
        "basis_note",
    ] {
        assert!(v.get(k).is_some(), "报告缺少字段 {}", k);
    }
    assert!(v["basis_note"].as_str().unwrap_or("").contains("UTC"));
}

#[test]
fn test_storage_entry_reads_ledger() {
    let _env = common::env_lock();
    let dir = std::env::temp_dir().join(format!("eagle-contrib-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let ledger = dir.join("effects.jsonl");
    let _ = std::fs::remove_file(&ledger);
    std::env::set_var("AGENT_BODY_EAGLE_EFFECTS", &ledger);

    let storage = Storage::open_in_memory().expect("open storage");
    let now = chrono::Utc::now().timestamp();
    let push = now - 86_400;
    let conv = "eagle-contrib-ledger";
    seed_events(&storage, conv, push, 0, 5, true, true);
    let eff = make_effect(&storage, conv, "agt-a", push);
    assert!(
        agent_body::audit::eagle::effect::append_effect_at(&ledger, &eff),
        "处方应写入疗效账本"
    );

    let rep = contribution::build_report_from_storage(&storage, None, 30, now);
    assert_eq!(rep.summary.total, 1);
    assert_eq!(rep.summary.attributed, 1);
    assert!(rep.summary.cumulative_avoided_calls > 0.0);
    assert_eq!(rep.window, "30d");
    assert_eq!(rep.window_days, 30);

    let _ = std::fs::remove_file(&ledger);
    let _ = std::fs::remove_dir(&dir);
    std::env::remove_var("AGENT_BODY_EAGLE_EFFECTS");
}
