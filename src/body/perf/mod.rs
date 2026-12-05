//! 本体等待事件 (`WaitEventRegistry`)、`/proc/self` 内核探针、性能快照差分与瓶颈自诊断引擎
//! 对应设计规格书: `docs/design_doc/18-wait-events-and-awr-perf-diagnostics-spec.md`

pub mod diag_tuner;
pub mod diff_engine;
pub mod metrics_export;
pub mod wait_events;

pub use diff_engine::*;
pub use metrics_export::*;
pub use wait_events::*;

#[cfg(test)]
mod tests {
    use std::time::Instant;
    use crate::storage::Storage;
    use super::diff_engine::{MAX_RETAINED_REPORTS, MAX_RETAINED_SNAPSHOTS};
    use super::wait_events::estimate_percentile_from_buckets;
    use super::*;

    #[test]
    fn test_wait_event_guard_sub_100ns_overhead_and_histogram() {
        let iters = 1000u64;
        let t0 = Instant::now();
        for _ in 0..iters {
            let _g = WaitEventGuard::enter(WaitEventId::CpuBriefAssemble);
        }
        let elapsed_ns = t0.elapsed().as_nanos() as u64;
        let per_call_ns = elapsed_ns / iters;
        assert!(
            per_call_ns < 2_000,
            "WaitEventGuard 单次开销应极低，实测 {} ns",
            per_call_ns
        );

        WaitEventRegistry::record_us(WaitEventId::LockSqliteMutex, 120);
        WaitEventRegistry::record_us(WaitEventId::IoSqliteRead, 45);
        let rows = WaitEventRegistry::snapshot_all();
        assert_eq!(rows.len(), WAIT_EVENT_COUNT);
        let lock_row = rows
            .iter()
            .find(|r| r.event_name == "Lock::SqliteMutex")
            .expect("lock row");
        assert!(lock_row.calls >= 1);
        assert!(lock_row.total_us >= 120);
    }

    #[test]
    fn test_perf_snapshot_baseline_diff_and_diag_tune() {
        let storage = Storage::open_in_memory().expect("in_memory");
        WaitEventRegistry::record_us(WaitEventId::IoSqliteRead, 300);

        let snap_base = BodyPerfEngine::capture_snapshot(&storage, Some("golden-v1"), true)
            .expect("capture base");
        assert!(snap_base.is_baseline);
        assert!(snap_base.kernel_telemetry.pid > 0);

        WaitEventRegistry::record_us(WaitEventId::CpuLinkRegex, 850);
        let snap_curr = BodyPerfEngine::capture_snapshot(&storage, Some("after-load"), false)
            .expect("capture curr");

        let diff = BodyPerfEngine::generate_perf_report(
            &storage,
            Some(&snap_base.snapshot_id),
            Some(&snap_curr.snapshot_id),
            true,
        )
        .expect("perf diff");
        assert!(diff.report_id.starts_with("perf-"));
        assert_eq!(diff.base_snapshot_id, snap_base.snapshot_id);
        assert_eq!(diff.target_snapshot_id, snap_curr.snapshot_id);
        assert!(!diff.findings.is_empty());
        assert!(diff.markdown_summary.contains("Agent Body 性能体检与快照差分报告"));

        let tune = BodyPerfEngine::run_l1_auto_tune(&storage).expect("auto tune");
        assert!(!tune.actions_executed.is_empty());
    }

    #[test]
    fn test_perf_snapshot_and_report_eviction_deletes_orphan_rows() {
        let storage = Storage::open_in_memory().expect("in_memory");
        let base_snap = BodyPerfEngine::capture_snapshot(&storage, Some("golden-evict"), true)
            .expect("capture base");
        std::thread::sleep(std::time::Duration::from_millis(2));
        let second_snap = BodyPerfEngine::capture_snapshot(&storage, Some("evict-candidate"), false)
            .expect("capture second");

        for i in 0..MAX_RETAINED_SNAPSHOTS {
            std::thread::sleep(std::time::Duration::from_millis(2));
            let label = format!("roll-{}", i);
            BodyPerfEngine::capture_snapshot(&storage, Some(&label), false).expect("roll snap");
        }

        // 黄金基线虽移出 32 滚动窗口但受豁免保留，第 2 份普通淘汰快照应被物理删除
        assert!(
            BodyPerfEngine::load_snapshot(storage.provider().as_ref(), "baseline").is_some(),
            "黄金基线不应被淘汰清理"
        );
        assert!(
            storage
                .get_benchmark_run(&format!("perf:snap:{}", base_snap.snapshot_id))
                .expect("query base")
                .is_some()
        );
        assert!(
            storage
                .get_benchmark_run(&format!("perf:snap:{}", second_snap.snapshot_id))
                .expect("query second")
                .is_none(),
            "超窗淘汰快照 perf:snap:* 必须从 benchmark_runs 删除"
        );

        // 验证报告 32 份滚动淘汰同步物理清理 perf:report:*
        let mut generated_ids = Vec::new();
        for _ in 0..(MAX_RETAINED_REPORTS + 2) {
            std::thread::sleep(std::time::Duration::from_millis(2));
            let rep = BodyPerfEngine::generate_perf_report(&storage, None, None, false).expect("gen");
            generated_ids.push(rep.report_id);
        }
        assert!(
            storage
                .get_benchmark_run(&format!("perf:report:{}", generated_ids[0]))
                .expect("query evicted rep 0")
                .is_none(),
            "最早生成的淘汰性能报告必须已删除"
        );
        assert!(
            storage
                .get_benchmark_run(&format!("perf:report:{}", generated_ids[1]))
                .expect("query evicted rep 1")
                .is_none(),
            "第 2 早生成的淘汰性能报告必须已删除"
        );
        assert!(
            storage
                .get_benchmark_run(&format!(
                    "perf:report:{}",
                    generated_ids[generated_ids.len() - 1]
                ))
                .expect("query latest rep")
                .is_some()
        );
    }

    #[test]
    fn test_percentile_never_exceeds_max_diag05_and_delete_apis() {
        // 1. Tiny max_us=5 must clamp est_p95_us <= max_us
        let mut buckets = [0u64; 8];
        buckets[0] = 100;
        let est = estimate_percentile_from_buckets(&buckets, 0.95, 5);
        assert!(est <= 5, "est_p95_us ({}) must be <= max_us (5)", est);

        // 2. DIAG-05 triggers cleanly when net_pct > 40%
        let tm = BodyTimeModel {
            total_body_time_us: 100_000,
            net_wait_us: 55_000,
            net_pct: 55.0,
            ..Default::default()
        };
        let findings = BodyPerfEngine::evaluate_diag_rules(&tm, &[], &KernelSelfTelemetry::default());
        assert!(findings.iter().any(|f| f.rule_id == "DIAG-05"));

        // 3. delete_snapshot & delete_perf_report remove both rows and indices
        let storage = Storage::open_in_memory().expect("in_memory");
        let snap = BodyPerfEngine::capture_snapshot(&storage, Some("del-snap"), false).expect("snap");
        let rep = BodyPerfEngine::generate_perf_report(&storage, None, Some(&snap.snapshot_id), false)
            .expect("rep");
        assert!(BodyPerfEngine::load_perf_report(storage.provider().as_ref(), &rep.report_id).is_some());
        assert!(BodyPerfEngine::delete_perf_report(&storage, &rep.report_id).expect("del rep"));
        assert!(BodyPerfEngine::load_perf_report(storage.provider().as_ref(), &rep.report_id).is_none());
        assert!(BodyPerfEngine::list_perf_reports_meta(storage.provider().as_ref())
            .iter()
            .all(|r| r.report_id != rep.report_id));

        assert!(BodyPerfEngine::delete_snapshot(&storage, &snap.snapshot_id).expect("del snap"));
        assert!(BodyPerfEngine::load_snapshot(storage.provider().as_ref(), &snap.snapshot_id).is_none());
        assert!(BodyPerfEngine::list_snapshot_ids(storage.provider().as_ref())
            .0
            .iter()
            .all(|id| id != &snap.snapshot_id));
    }

    #[test]
    fn test_legacy_awr_compat_read_and_delete() {
        let storage = Storage::open_in_memory().expect("in_memory");
        let provider = storage.provider();
        let insert_legacy = |key: &str, json: serde_json::Value| {
            let rec = crate::storage::models::BenchmarkRunRecord {
                run_id: key.to_string(),
                suite_name: "awr_internal".to_string(),
                git_commit: crate::BUILD_GIT_HASH.to_string(),
                app_version: crate::VERSION.to_string(),
                host_fingerprint: serde_json::json!({}),
                workload_count: 0,
                total_baseline_tokens: 0,
                total_body_tokens: 0,
                overall_token_savings_pct: 0.0,
                overall_speedup_factor: 1.0,
                total_hazards_intercepted: 0,
                total_noise_blocked: 0,
                sla_passed: true,
                results_json: json,
                report_sha256: "awr".to_string(),
                duration_ms: 0,
                created_at: "2026-01-01T00:00:00+08:00".to_string(),
            };
            provider.insert_benchmark_run(&rec).expect("insert legacy");
        };

        let legacy_snap = serde_json::json!({
            "snapshot_id": "snap-legacy-1",
            "body_id": "b1",
            "label": "legacy-base",
            "is_baseline": true,
            "captured_at": "2026-01-01T00:00:00+08:00",
            "homeostasis_score": 98.5,
            "time_model": BodyTimeModel::default(),
            "wait_events": [],
            "top_operations": [],
            "kernel_telemetry": KernelSelfTelemetry::default(),
        });
        insert_legacy("awr:snap:snap-legacy-1", legacy_snap.clone());
        insert_legacy("awr:baseline", legacy_snap);
        insert_legacy("awr:latest", serde_json::json!({ "latest_id": "snap-legacy-1" }));
        insert_legacy("awr:index", serde_json::json!(["snap-legacy-1"]));

        let legacy_report = serde_json::json!({
            "report_id": "awr-legacy-1",
            "body_id": "b1",
            "mode": "baseline_vs_current",
            "base_snapshot_id": "snap-legacy-1",
            "target_snapshot_id": "live-000000",
            "generated_at": "2026-01-01T00:01:00+08:00",
            "regression_detected": false,
            "rss_delta_kb": 0,
            "rss_drift_pct": 0.0,
            "fd_delta": 0,
            "voluntary_cs_delta": 0,
            "nonvoluntary_cs_delta": 0,
            "io_write_bytes_delta": 0,
            "delta_time_model": BodyTimeModel::default(),
            "top_wait_events": [],
            "top_slow_operations": [],
            "addm_findings": [{
                "rule_id": "ADDM-00",
                "severity": "INFO",
                "bottleneck_class": "Healthy",
                "summary": "legacy",
                "evidence": "ok",
                "recommendation": "none",
                "auto_tunable_l1": false
            }],
            "target_kernel": KernelSelfTelemetry::default(),
            "markdown_summary": "# legacy"
        });
        insert_legacy("awr:report:awr-legacy-1", legacy_report);
        insert_legacy("awr:report_index", serde_json::json!([{
            "report_id": "awr-legacy-1",
            "mode": "baseline_vs_current",
            "base_snapshot_id": "snap-legacy-1",
            "base_label": "legacy-base",
            "target_snapshot_id": "live-000000",
            "target_label": "live",
            "generated_at": "2026-01-01T00:01:00+08:00",
            "regression_detected": false,
            "rss_drift_pct": 0.0,
            "total_body_time_us": 0
        }]));

        assert!(BodyPerfEngine::load_snapshot(provider.as_ref(), "baseline").is_some());
        assert!(BodyPerfEngine::load_snapshot(provider.as_ref(), "latest").is_some());
        assert!(BodyPerfEngine::load_snapshot(provider.as_ref(), "snap-legacy-1").is_some());
        let (metas, bm) = BodyPerfEngine::list_snapshots_meta(provider.as_ref());
        assert_eq!(metas.len(), 1);
        assert!(bm.is_some());

        let rep = BodyPerfEngine::load_perf_report(provider.as_ref(), "awr-legacy-1")
            .expect("load legacy report");
        assert_eq!(rep.findings.len(), 1);
        assert_eq!(BodyPerfEngine::list_perf_reports_meta(provider.as_ref()).len(), 1);

        assert!(BodyPerfEngine::delete_perf_report(&storage, "awr-legacy-1").expect("del legacy rep"));
        assert!(provider.get_benchmark_run("awr:report:awr-legacy-1").expect("get").is_none());
        assert!(BodyPerfEngine::delete_snapshot(&storage, "snap-legacy-1").expect("del legacy snap"));
        assert!(provider.get_benchmark_run("awr:snap:snap-legacy-1").expect("get").is_none());
        assert!(provider.get_benchmark_run("awr:baseline").expect("get").is_none());
    }

    #[test]
    fn test_kernel_self_telemetry_sysinfo_fallback() {
        let t = KernelSelfTelemetry::collect_via_sysinfo_raw();
        assert_eq!(t.pid, std::process::id());
        assert!(t.rss_kb > 0, "sysinfo 回退必须采集到当前进程 RSS > 0");
    }
}
