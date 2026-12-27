use super::*;

#[cfg(test)]
#[test]
fn test_background_scheduler_cycle() {
    let storage = Storage::open_in_memory().expect("open_in_memory");
    let scheduler = BackgroundScheduler::with_vqueue(
        storage,
        Arc::new(VirtualQueueScheduler::with_defaults(8, 1)),
        QuotaScope::new("test-host", "test-repo", "test_background_scheduler_cycle"),
    );

    let report = scheduler.run_inspection_cycle().expect("run_cycle");
    // 验证巡检报告结构与指标
    assert!(report.graph_nodes_updated > 0 || report.synced_processes > 0);
    assert!(report.audit_outbox_flushed < usize::MAX);
}

#[cfg(test)]
#[test]
fn test_scheduler_flushes_audit_outbox_integration() {
    let storage = Storage::open_in_memory().expect("open_in_memory");
    let tmp = tempfile::tempdir().expect("tempdir");
    let outbox_path = tmp.path().join("audit-outbox.jsonl");
    let trace_id = "trace-sched-outbox-1";
    let action = agent_body_sdk::ActionEnvelope::new(trace_id, "daemon:test:outbox");
    let intent_rec = crate::audit::AuditLogger::build_sanitized_record(
        crate::audit::AuditEventInput::out_of_agent("daemon", "scheduler", "audit", "outbox_test")
            .with_trace(trace_id)
            .with_target("file", outbox_path.display().to_string())
            .with_outcome("intent")
            .with_action(action.clone()),
    );
    crate::storage::canonical::record_audit_intent(
        storage.provider().as_ref(),
        &intent_rec,
        &action,
    )
    .expect("record intent");
    let comp_rec = crate::audit::AuditLogger::build_sanitized_record(
        crate::audit::AuditEventInput::out_of_agent("daemon", "scheduler", "audit", "outbox_test")
            .with_trace(trace_id)
            .with_target("file", outbox_path.display().to_string())
            .with_outcome("success")
            .with_action(action.clone()),
    );
    let entry = crate::storage::canonical::AuditOutboxEntry {
        record: comp_rec,
        action,
        failed_at: chrono::Utc::now().to_rfc3339(),
        last_error: "simulated spill".to_string(),
    };
    std::fs::write(
        &outbox_path,
        format!("{}\n", serde_json::to_string(&entry).expect("json")),
    )
    .expect("write outbox");

    let scheduler = BackgroundScheduler::new(storage.clone());
    let flushed = crate::storage::canonical::flush_audit_outbox(
        scheduler.storage.provider().as_ref(),
        &outbox_path,
    )
    .expect("flush outbox");
    assert_eq!(flushed, 1);
    assert!(!outbox_path.exists());
    assert_eq!(
        crate::storage::canonical::pending_audit_intents(
            scheduler.storage.provider().as_ref(),
            10,
        )
        .expect("pending after")
        .len(),
        0
    );
}

#[cfg(test)]
#[test]
fn test_scheduler_vqueue_offline_saturation_never_blocks_online_track() {
    let storage = Storage::open_in_memory().expect("open_in_memory");
    let vqueue = Arc::new(VirtualQueueScheduler::with_defaults(2, 1));
    let scope = QuotaScope::new("test-host", "test-repo", "daemon");
    let _held_offline = vqueue
        .try_acquire(&scope, TrafficTrack::OfflineConsolidation)
        .expect("acquire offline slot");

    let scheduler = BackgroundScheduler::with_vqueue(storage, Arc::clone(&vqueue), scope.clone());
    let err = scheduler
        .run_inspection_cycle()
        .expect_err("offline saturation should reject concurrent inspection");
    assert!(err.to_string().contains("离线双轨配额"));

    let online_1 = vqueue.try_acquire(&scope, TrafficTrack::OnlineInteractive);
    let online_2 = vqueue.try_acquire(&scope, TrafficTrack::OnlineInteractive);
    assert!(online_1.is_ok(), "离线轨道打满不得阻塞在线轨道请求 1");
    assert!(online_2.is_ok(), "离线轨道打满不得阻塞在线轨道请求 2");
}

#[cfg(test)]
#[test]
fn test_scheduler_cleans_expired_state_branches_in_storage_data_dir() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db_path = tmp.path().join("body.db");
    let storage = Storage::open(&db_path).expect("open file storage");
    let branch_dir = crate::storage::state_branch::default_branch_dir(tmp.path());
    let past_epoch = chrono::Utc::now().timestamp() - 10;
    let meta = crate::storage::state_branch::StateBranchManager::create_branch(
        &db_path,
        &branch_dir,
        "expired-test",
        1,
        past_epoch,
    )
    .expect("create expired branch");
    assert!(meta.branch_db.exists());

    let scheduler = BackgroundScheduler::with_vqueue(
        storage,
        Arc::new(VirtualQueueScheduler::with_defaults(8, 1)),
        QuotaScope::new(
            "test-host",
            "test-repo",
            "test_scheduler_cleans_expired_state_branches_in_storage_data_dir",
        ),
    );
    let report = scheduler.run_inspection_cycle().expect("run cycle");
    assert!(
        report.expired_branches_cleaned >= 1,
        "expected expired branch cleanup >= 1, got {}",
        report.expired_branches_cleaned
    );
    assert!(
        !meta.branch_db.exists(),
        "expired branch db should be deleted by scheduler GC"
    );
}

#[cfg(test)]
#[test]
fn test_scheduler_cycle_report_timing_and_serde_defaults() {
    assert_eq!(MAX_DAEMON_SYNC_ENRICH_BATCH, 2);

    let legacy_json = serde_json::json!({
        "synced_processes": 1,
        "graph_nodes_updated": 2,
        "graph_edges_updated": 3,
        "memory_conflicts_found": 0,
        "scan_job_resumed": false,
        "expired_locks_cleaned": 0,
        "assets_enriched": 0
    });
    let decoded: SchedulerCycleReport =
        serde_json::from_value(legacy_json).expect("deserialize legacy report");
    assert_eq!(decoded.core_elapsed_ms, 0);
    assert_eq!(decoded.enrichment_elapsed_ms, 0);

    let storage = Storage::open_in_memory().expect("open_in_memory");
    let scheduler = BackgroundScheduler::with_vqueue(
        storage,
        Arc::new(VirtualQueueScheduler::with_defaults(8, 1)),
        QuotaScope::new(
            "test-host",
            "test-repo",
            "test_scheduler_cycle_report_timing_and_serde_defaults",
        ),
    );
    let report = scheduler.run_inspection_cycle().expect("run cycle");
    let val = serde_json::to_value(&report).expect("serialize report");
    assert_eq!(
        val.get("core_elapsed_ms").and_then(|v| v.as_u64()),
        Some(report.core_elapsed_ms)
    );
    assert_eq!(
        val.get("enrichment_elapsed_ms").and_then(|v| v.as_u64()),
        Some(report.enrichment_elapsed_ms)
    );
    assert_eq!(decoded.anti_entropy_repairs_applied, 0);
    assert!(!decoded.audit_evolution_ran);
    assert_eq!(decoded.audit_evolution_hotspots, 0);
}

#[cfg(test)]
#[test]
fn test_scheduler_periodic_audit_evolution_throttling() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let db_path = tmp.path().join("body.db");
    let storage = Storage::open(&db_path).expect("open file storage");
    let scheduler = BackgroundScheduler::with_vqueue(
        storage.clone(),
        Arc::new(VirtualQueueScheduler::with_defaults(8, 1)),
        QuotaScope::new(
            "test-host",
            "test-repo",
            "test_scheduler_periodic_audit_evolution_throttling",
        ),
    );

    let first = scheduler.run_inspection_cycle().expect("first run cycle");
    assert!(
        !first.homeostasis_healed,
        "fresh file db should not trigger homeostasis heal before periodic audit evolution"
    );
    assert!(
        first.audit_evolution_ran,
        "first inspection cycle on file db should run periodic audit evolution"
    );

    let second = scheduler.run_inspection_cycle().expect("second run cycle");
    assert!(
        !second.audit_evolution_ran,
        "immediate second inspection cycle should be throttled by 60m window"
    );

    let evo_events = storage
        .query_audit_events(&crate::storage::models::AuditQueryFilter {
            category: Some("audit_evolution".to_string()),
            limit: 10,
            ..Default::default()
        })
        .expect("query audit_evolution events");
    assert_eq!(
        evo_events.len(),
        1,
        "throttled cycle must not append duplicate audit_evolution records"
    );
}

#[cfg(test)]
#[test]
fn test_should_auto_repair_anti_entropy_parsing() {
    assert!(!should_auto_repair_anti_entropy(None));
    assert!(!should_auto_repair_anti_entropy(Some("")));
    assert!(!should_auto_repair_anti_entropy(Some("0")));
    assert!(!should_auto_repair_anti_entropy(Some("false")));
    assert!(!should_auto_repair_anti_entropy(Some("no")));
    assert!(!should_auto_repair_anti_entropy(Some("maybe")));

    assert!(should_auto_repair_anti_entropy(Some("1")));
    assert!(should_auto_repair_anti_entropy(Some("true")));
    assert!(should_auto_repair_anti_entropy(Some("TRUE")));
    assert!(should_auto_repair_anti_entropy(Some(" Yes ")));
}

#[cfg(test)]
#[test]
fn test_scheduler_anti_entropy_default_readonly_and_opt_in_zero_destruction() {
    use crate::storage::models::AssetSegmentRecord;

    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("body.db");
    let storage = Storage::open(&db_path).expect("open file storage");

    let real_file = dir.path().join("keep_me.md");
    std::fs::write(&real_file, "# Keep this file on disk\n").expect("write real_file");

    // 注入 2 条孤儿 asset_segments，使健康分 <= 94.0 且 total_defects >= 2
    for idx in 1..=2 {
        let orphan_path = dir
            .path()
            .join(format!("orphan_{}.md", idx))
            .to_string_lossy()
            .to_string();
        storage
            .replace_asset_segments(
                &orphan_path,
                &[AssetSegmentRecord {
                    id: format!("seg-orphan-{}", idx),
                    asset_path: orphan_path.clone(),
                    segment_index: 0,
                    segment_kind: "paragraph".into(),
                    locator: "L1-L1".into(),
                    title: Some("orphan".into()),
                    content_text: "orphan segment".into(),
                    semantic_summary: "orphan".into(),
                    entities_json: "[]".into(),
                    modality: "text".into(),
                    extraction_tier: "L1".into(),
                    content_sha256: format!("sha-{}", idx),
                    embedding: Vec::new(),
                    updated_at: None,
                }],
            )
            .expect("seed orphan segment");
    }

    let ae_before = crate::feedback::anti_entropy::AntiEntropyEngine::audit(&storage)
        .expect("audit before");
    assert!(ae_before.total_defects >= 2);
    assert!(ae_before.health_score < 95.0);

    // 默认关闭：严格只读，0 写入
    let (score_ro, applied_ro) = maybe_auto_repair_anti_entropy(&storage, &ae_before, false);
    assert_eq!(applied_ro, 0);
    assert_eq!(score_ro, ae_before.health_score);
    let orphan_1 = dir.path().join("orphan_1.md").to_string_lossy().to_string();
    assert_eq!(
        storage
            .list_asset_segments(&orphan_1, 10)
            .expect("list orphan 1")
            .len(),
        1,
        "默认只读模式下不得清理孤儿切片"
    );

    // opt-in 开启：零破坏修复清理孤儿切片，绝不删除磁盘文件
    let (score_after, applied_after) =
        maybe_auto_repair_anti_entropy(&storage, &ae_before, true);
    assert!(applied_after >= 2, "expected >= 2 repairs, got {}", applied_after);
    assert!(score_after > ae_before.health_score);
    assert!(
        real_file.exists(),
        "opt-in 零破坏自愈绝不能删除磁盘文件"
    );
    assert!(
        storage
            .list_asset_segments(&orphan_1, 10)
            .expect("list orphan 1 after")
            .is_empty(),
        "孤儿切片应被清理"
    );
}

#[cfg(test)]
#[test]
fn test_canonical_projection_drift_helper_in_sync_and_drifted() {
    use crate::audit::{AuditEventInput, AuditLogger};
    use crate::storage::models::AuditEventRecord;

    let storage = Storage::open_in_memory().expect("open_in_memory");
    let input = AuditEventInput::in_agent("cli", "asset_op", "scan_sync")
        .with_session("sess-sched-canon")
        .with_target("file", "/tmp/sched-canon.rs")
        .with_outcome("success");
    AuditLogger::record(&storage, input)
        .expect("record audit")
        .expect("emitted");

    assert_eq!(check_canonical_projection_drift(&storage, 5_000), (true, 0));

    let extra = AuditEventRecord {
        event_id: "aud-sched-drift-1".to_string(),
        trace_id: "trace-sched-drift-1".to_string(),
        session_id: "sess-sched-canon".to_string(),
        domain: "IN_AGENT".to_string(),
        actor_kind: "cli_user".to_string(),
        actor_id: "tester".to_string(),
        source_channel: "cli".to_string(),
        category: "asset_op".to_string(),
        action: "scan".to_string(),
        target_type: "file".to_string(),
        target_id: "/tmp/sched-drift.rs".to_string(),
        concurrency_mode: None,
        outcome: "success".to_string(),
        before_after_delta: serde_json::json!({}),
        elapsed_us: 10,
        evidence_sha256: "0".repeat(64),
        created_at: "2026-12-27T09:00:00+00:00".to_string(),
    };
    storage
        .insert_audit_event(&extra)
        .expect("insert projection only");

    let (checked, drifts) = check_canonical_projection_drift(&storage, 5_000);
    assert!(checked);
    assert!(drifts >= 1);
}

#[cfg(test)]
#[test]
fn test_scheduler_report_serde_compat_without_canonical_fields() {
    let legacy_json = serde_json::json!({
        "synced_processes": 1,
        "graph_nodes_updated": 2,
        "graph_edges_updated": 3,
        "memory_conflicts_found": 0,
        "scan_job_resumed": false,
        "expired_locks_cleaned": 0,
        "assets_enriched": 0
    });
    let decoded: SchedulerCycleReport =
        serde_json::from_value(legacy_json).expect("deserialize legacy report");
    assert!(!decoded.canonical_projection_checked);
    assert_eq!(decoded.canonical_projection_drifts, 0);
}
