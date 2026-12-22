use std::fs;
use std::sync::atomic::AtomicU64;
use std::sync::Arc;

use agent_body::body::perf::wait_events::{record_rss_hwm_kb, KernelSelfTelemetry};
use agent_body::ecosystem::plugin_security::{
    compute_descriptor_capability_digest as app_digest,
    verify_plugin_admission as app_verify_admission, CapabilityPin as AppPin,
    PluginTrustState as AppTrustState,
};
use agent_body::feedback::probes::{prune_ghost_fact_nodes, FreshnessReconcileReport};
use agent_body::links::repair::LinkRepairer;
use agent_body::storage::models::{AssetRecord, CoordinationLock, FactNodeRecord, LinkRecord};
use agent_body::storage::Storage;
use chrono::{Duration, Utc};
use serde_json::json;

#[test]
fn wave4_f035_rejects_empty_or_whitespace_plugin_id_pin_app_layer() {
    let manifest = b"[extension]\nid = \"safe_ext\"\nversion = \"1.0.0\"\n";
    let desc = vec![(
        "probe".to_string(),
        "Read status".to_string(),
        json!({"type": "object"}),
    )];
    let app_d = app_digest(manifest, &desc);

    for bad_id in ["", "   "] {
        let a_pin = AppPin {
            plugin_id: bad_id.to_string(),
            expected_sha256: app_d.clone(),
            schema_version: "1.0".to_string(),
        };
        let a_res = app_verify_admission("safe_ext", manifest, &desc, Some(&a_pin));
        assert!(!a_res.admitted);
        assert!(matches!(a_res.trust_state, AppTrustState::Quarantined { .. }));
    }
}

#[test]
fn wave4_f035_link_repair_skips_locked_and_writes_atomically() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("wave4_repair.db");
    let storage = Arc::new(Storage::open(&db_path).expect("open db"));

    let src = dir.path().join("caller.py");
    let missing = dir.path().join("old_helper.py");
    let candidate = dir.path().join("new_helper.py");
    let orig = format!("import {}\n", missing.to_string_lossy());
    fs::write(&src, &orig).expect("write src");
    fs::write(&candidate, "# candidate\n").expect("write candidate");

    storage
        .upsert_asset(&AssetRecord {
            id: "a-cand".to_string(),
            path: candidate.to_string_lossy().to_string(),
            asset_type: "script".to_string(),
            owner: "user:test".to_string(),
            security_level: "internal".to_string(),
            scan_tier: "deep".to_string(),
            description: Some("candidate".to_string()),
            desc_kv: json!({}),
            usage: None,
            size_bytes: Some(12),
            file_count: Some(1),
            tags: vec![],
            status: "active".to_string(),
        })
        .expect("upsert candidate");
    storage
        .add_link(&LinkRecord {
            id: None,
            source_type: "asset".to_string(),
            source_id: src.to_string_lossy().to_string(),
            target_type: "asset".to_string(),
            target_id: missing.to_string_lossy().to_string(),
            relation: "depends_on".to_string(),
            confidence: 0.9,
            auto_discovered: true,
            line_number: Some(1),
            snippet: Some(orig.trim().to_string()),
            provenance: Some("test".to_string()),
            created_at: None,
        })
        .expect("add link");

    let now = Utc::now();
    storage
        .insert_coordination_lock(&CoordinationLock {
            lock_id: "lock-wave4".to_string(),
            resource_type: "file".to_string(),
            resource_id: src.to_string_lossy().to_string(),
            scope: "exclusive".to_string(),
            holder_agent: "other-agent".to_string(),
            holder_pid: None,
            acquired_at: now.to_rfc3339(),
            expires_at: (now + Duration::minutes(10)).to_rfc3339(),
            metadata: None,
        })
        .expect("lock src");

    let repairer = LinkRepairer::new(storage.clone());
    let locked_rep = repairer.repair_links(true).expect("repair while locked");
    assert_eq!(locked_rep.applied_count, 0);
    assert_eq!(fs::read_to_string(&src).expect("read locked"), orig);

    storage.delete_coordination_lock("lock-wave4").expect("unlock");
    let applied_rep = repairer.repair_links(true).expect("repair unlocked");
    assert_eq!(applied_rep.applied_count, 1);
    assert!(fs::read_to_string(&src)
        .expect("read patched")
        .contains(&*candidate.to_string_lossy()));

    let leftover_tmps: Vec<_> = fs::read_dir(dir.path())
        .expect("read dir")
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().contains("agent-body-tmp"))
        .collect();
    assert!(leftover_tmps.is_empty(), "atomic write must leave no temp files");
}

#[test]
fn wave4_f035_reconcile_flags_fact_node_truncation_and_prunes_ghosts() {
    let storage = Storage::open_in_memory().expect("open memory");
    let dir = tempfile::tempdir().expect("tempdir");
    let existing = dir.path().join("exists.txt");
    fs::write(&existing, "ok").expect("write existing");

    for path in [
        dir.path().join("missing_1.txt"),
        dir.path().join("missing_2.txt"),
        existing,
    ] {
        let p = path.to_string_lossy().to_string();
        storage
            .upsert_fact_node(&FactNodeRecord {
                id: format!("file:{p}"),
                node_type: "file".to_string(),
                name: p.clone(),
                label: p,
                properties: json!({}),
                updated_at: None,
            })
            .expect("upsert node");
    }

    let mut rep = FreshnessReconcileReport::default();
    prune_ghost_fact_nodes(&storage, 2, &mut rep);
    assert!(rep.fact_nodes_truncated, "limit reached must set truncation flag");
    assert!(rep.ghost_fact_nodes_pruned >= 1);
}

#[test]
fn wave4_f035_sysinfo_hwm_is_monotonic() {
    let tracker = AtomicU64::new(0);
    assert_eq!(record_rss_hwm_kb(&tracker, 1200), 1200);
    assert_eq!(record_rss_hwm_kb(&tracker, 900), 1200);
    assert_eq!(record_rss_hwm_kb(&tracker, 1500), 1500);

    let snap = KernelSelfTelemetry::collect_via_sysinfo_raw();
    assert!(snap.hwm_kb >= snap.rss_kb);
}
