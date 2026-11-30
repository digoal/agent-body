//! Phase 94: 处方归因（DiD 净贡献）端到端集成测试
//!
//! 覆盖三条链路：
//! 1. 处理组下降 + 对照组持平 → 判定「可归因」（处方的功劳）
//! 2. 处理组与对照组同步下降 → 判定「不可归因」（会话自身漂移）
//! 3. 效能画像携带归因结论（三端共用的数据源）

use agent_body::audit::eagle::attribution;
use agent_body::audit::eagle::effect::{append_effect_at, build_pending_effect, RemedyEffect};
use agent_body::storage::models::AuditEventRecord;
use agent_body::storage::Storage;

mod common;

/// 处方推送时刻相对当前时刻的偏移（秒）
const PUSH_OFFSET: i64 = -600;

fn conv_id() -> String {
    format!("eagle-attr-test-{}", std::process::id())
}

/// 构造带可控时间戳的审计事件
fn mk(conv: &str, action: &str, target: &str, ts: i64) -> AuditEventRecord {
    AuditEventRecord {
        event_id: format!("ev-{}-{}", action, ts),
        trace_id: "tr-attribution-test".to_string(),
        session_id: conv.to_string(),
        domain: "IN_AGENT".to_string(),
        actor_kind: "agent_session".to_string(),
        actor_id: "agt-attribution-test".to_string(),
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
/// before 窗：处理组（edit_file 同一文件）与对照组（read_file 同一文件）各 6 次重复调用
/// after 窗：各自的重复命中数由参数决定（`hits` = 同目标事件数 − 1）
fn seed_events(
    storage: &Storage,
    conv: &str,
    now: i64,
    treatment_after_hits: usize,
    control_after_hits: usize,
    with_control: bool,
) {
    let push = now + PUSH_OFFSET;
    let before_start = push - 200;
    let after_start = push + 10;

    for i in 0..6 {
        let rec = mk(conv, "edit_file", "/tmp/a.rs", before_start + (i as i64) * 10);
        storage.insert_audit_event(&rec).expect("insert");
    }
    if with_control {
        for i in 0..6 {
            let rec = mk(conv, "read_file", "/tmp/b.rs", before_start + (i as i64) * 10);
            storage.insert_audit_event(&rec).expect("insert");
        }
    }

    for i in 0..6 {
        let target = if i <= treatment_after_hits {
            "/tmp/a.rs".to_string()
        } else {
            format!("/tmp/a-{}.rs", i)
        };
        let rec = mk(conv, "edit_file", &target, after_start + (i as i64) * 10);
        storage.insert_audit_event(&rec).expect("insert");
    }
    if with_control {
        for i in 0..6 {
            let target = if i <= control_after_hits {
                "/tmp/b.rs".to_string()
            } else {
                format!("/tmp/b-{}.rs", i)
            };
            let rec = mk(conv, "read_file", &target, after_start + (i as i64) * 10);
            storage.insert_audit_event(&rec).expect("insert");
        }
    }
}

/// 构造并落盘一条待测疗效记录
fn make_effect(storage: &Storage, conv: &str, now: i64, ledger: &std::path::Path) -> RemedyEffect {
    let events = agent_body::audit::eagle::remedy::load_session_events(storage, conv);
    let eff = build_pending_effect(
        &events,
        conv,
        "agt-attribution-test",
        "repeat_call",
        "hook_pre_guard:edit_file",
        "/tmp/a.rs",
        now + PUSH_OFFSET,
    );
    assert!(append_effect_at(ledger, &eff), "处方应写入疗效账本");
    eff
}

fn temp_ledger(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("eagle-attr-{}", tag));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("effects.jsonl");
    let _ = std::fs::remove_file(&path);
    path
}

#[test]
fn test_prescription_drop_beyond_control_is_attributed() {
    let _env = common::env_lock();
    let storage = Storage::open_in_memory().expect("open storage");
    let conv = conv_id();
    let now = chrono::Utc::now().timestamp();
    let ledger = temp_ledger("attributed");

    // before 窗两者都重复；after 窗处理组不再重复，对照组维持重复
    seed_events(&storage, &conv, now, 0, 5, true);
    let eff = make_effect(&storage, &conv, now, &ledger);

    let results = attribution::attribute_from_storage(&storage, &[eff], now);
    assert_eq!(results.len(), 1, "应产出 1 条归因结论");
    let res = &results[0];
    assert_eq!(res.verdict, "attributed", "note: {}", res.note);
    assert_eq!(res.control_fingerprint, "hook_pre_guard:read_file");
    assert_eq!(res.control_scope, "same_category");
    assert!(res.did_estimate <= -attribution::ATTRIBUTION_DELTA_THRESHOLD);
    assert!(
        res.treatment_before_hits > res.treatment_after_hits,
        "处理组命中应下降：{} → {}",
        res.treatment_before_hits,
        res.treatment_after_hits
    );
    assert_eq!(res.control_before_hits, res.control_after_hits, "对照组应持平");

    let summary = attribution::summarize_attributions(&results);
    assert_eq!(summary.attributed, 1);
    assert_eq!(summary.attribution_rate, 100.0);

    let _ = std::fs::remove_file(&ledger);
}

#[test]
fn test_joint_drop_is_not_attributed() {
    let _env = common::env_lock();
    let storage = Storage::open_in_memory().expect("open storage");
    let conv = conv_id();
    let now = chrono::Utc::now().timestamp();
    let ledger = temp_ledger("drift");

    // before 窗两者都重复；after 窗同步下降 → 会话整体漂移，处方无法独占功劳
    seed_events(&storage, &conv, now, 2, 2, true);
    let eff = make_effect(&storage, &conv, now, &ledger);

    let results = attribution::attribute_from_storage(&storage, &[eff], now);
    assert_eq!(results.len(), 1);
    let res = &results[0];
    assert_eq!(res.verdict, "not_attributed", "note: {}", res.note);
    assert!(res.did_estimate.abs() < attribution::ATTRIBUTION_DELTA_THRESHOLD);

    let summary = attribution::summarize_attributions(&results);
    assert_eq!(summary.attributed, 0);
    assert_eq!(summary.not_attributed, 1);
    assert_eq!(summary.attribution_rate, 0.0);

    let _ = std::fs::remove_file(&ledger);
}

#[test]
fn test_session_without_control_yields_no_conclusion() {
    let _env = common::env_lock();
    let storage = Storage::open_in_memory().expect("open storage");
    let conv = conv_id();
    let now = chrono::Utc::now().timestamp();
    let ledger = temp_ledger("nocontrol");

    // 只有一种动作形态 → 没有可用对照组 → 不下结论（不拿自己当对照）
    seed_events(&storage, &conv, now, 0, 0, false);
    let eff = make_effect(&storage, &conv, now, &ledger);

    let results = attribution::attribute_from_storage(&storage, &[eff], now);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].verdict, "insufficient_control", "note: {}", results[0].note);
    assert!(results[0].control_fingerprint.is_empty());

    let _ = std::fs::remove_file(&ledger);
}

#[test]
fn test_efficiency_profile_carries_attribution() {
    let _env = common::env_lock();
    let dir = std::env::temp_dir().join(format!("eagle-attr-profile-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let snapshots = dir.join("snapshots.jsonl");
    let ledger = dir.join("effects.jsonl");
    let _ = std::fs::remove_file(&snapshots);
    let _ = std::fs::remove_file(&ledger);
    std::env::set_var("AGENT_BODY_EAGLE_SNAPSHOTS", &snapshots);
    std::env::set_var("AGENT_BODY_EAGLE_EFFECTS", &ledger);

    let storage = Storage::open_in_memory().expect("open storage");
    let conv = conv_id();
    let now = chrono::Utc::now().timestamp();

    seed_events(&storage, &conv, now, 0, 5, true);
    let eff = make_effect(&storage, &conv, now, &ledger);

    let profile = agent_body::audit::eagle::efficiency::build_efficiency_profile_from_storage(
        storage.provider().as_ref(),
        None,
        "all",
        10,
    )
    .expect("build profile");

    assert_eq!(profile.attributions.len(), 1, "画像应携带 1 条归因结论");
    assert_eq!(profile.attributions[0].verdict, "attributed");
    assert_eq!(profile.attribution_summary.attributed, 1);
    assert_eq!(profile.attribution_summary.attribution_rate, 100.0);
    // 归因必须建立在已判定的疗效之上
    assert!(
        profile
            .effects
            .iter()
            .any(|e| e.effect_id == eff.effect_id && e.verdict != "pending"),
        "疗效记录应已被就地测量"
    );

    let _ = std::fs::remove_file(&ledger);
    let _ = std::fs::remove_file(&snapshots);
    let _ = std::fs::remove_dir(&dir);
    std::env::remove_var("AGENT_BODY_EAGLE_SNAPSHOTS");
    std::env::remove_var("AGENT_BODY_EAGLE_EFFECTS");
}
