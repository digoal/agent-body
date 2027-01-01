use agent_body::memory::contradiction::{detect_contradiction_match, ContradictionKind};
use agent_body::memory::intake::detect_unverified_destructive_patterns;
use agent_body::memory::{
    MemoryAddOptions, MemoryManager, MemoryOverrideEngine, UNVERIFIED_DESTRUCTIVE_TAG,
};
use agent_body::storage::{AuditQueryFilter, Storage};
use tempfile::TempDir;

#[test]
fn naive_cjk_ip_conflict_auto_detected_and_listed_in_conflicts() {
    let dir = TempDir::new().expect("tempdir");
    let storage = Storage::open(&dir.path().join("body.db")).expect("open db");
    let mm = MemoryManager::new(storage.clone());

    let out_a = mm
        .add_with_expiry_detailed(
            "fact",
            "生产主库 IP 是 10.0.1.1",
            None,
            Some("test"),
            vec![],
            None,
        )
        .expect("add first");
    assert!(out_a.contradiction_ids.is_empty());

    let out_b = mm
        .add_with_expiry_detailed(
            "fact",
            "生产主库 IP 是 10.0.1.2",
            None,
            Some("test"),
            vec![],
            None,
        )
        .expect("add second");
    assert!(
        out_b.contradiction_ids.contains(&out_a.id),
        "expected conflict with {}, got {:?}",
        out_a.id,
        out_b.contradiction_ids
    );
    assert!(
        out_b.reasons.iter().any(|r| r.contains("10.0.1.1") && r.contains("10.0.1.2")),
        "unexpected reasons: {:?}",
        out_b.reasons
    );

    let report = MemoryOverrideEngine::list_conflicts(&storage, 20, None).expect("list conflicts");
    assert!(
        !report.conflicts.is_empty(),
        "expected conflict pair in MemoryOverrideEngine::list_conflicts"
    );
    assert!(
        report.quarantined.len() >= 2,
        "expected both memories quarantined bidirectionally, got {}",
        report.quarantined.len()
    );
    let rec_a = storage.get_memory_by_id(&out_a.id).expect("get a").expect("a exists");
    let rec_b = storage.get_memory_by_id(&out_b.id).expect("get b").expect("b exists");
    assert!(rec_a.contradiction_refs.contains(&out_b.id));
    assert!(rec_b.contradiction_refs.contains(&out_a.id));
}

#[test]
fn naive_english_ip_conflict_auto_detected() {
    let dir = TempDir::new().expect("tempdir");
    let storage = Storage::open(&dir.path().join("body.db")).expect("open db");
    let mm = MemoryManager::new(storage.clone());

    let out_a = mm
        .add_with_expiry_detailed(
            "fact",
            "prod primary DB is 10.0.1.1",
            None,
            Some("test"),
            vec![],
            None,
        )
        .expect("add first");
    let out_b = mm
        .add_with_expiry_detailed(
            "fact",
            "prod primary DB is 10.0.1.2",
            None,
            Some("test"),
            vec![],
            None,
        )
        .expect("add second");

    assert!(
        out_b.contradiction_ids.contains(&out_a.id),
        "expected English IP conflict, got {:?}",
        out_b.contradiction_ids
    );
    assert!(
        out_b
            .reasons
            .iter()
            .any(|r| r.contains("配置参数冲突: ip") && r.contains("10.0.1.1") && r.contains("10.0.1.2")),
        "unexpected reasons: {:?}",
        out_b.reasons
    );

    let m = detect_contradiction_match("prod primary DB endpoint 10.0.1.1", "prod primary DB endpoint 10.0.1.2")
        .expect("ipv4 endpoint conflict");
    assert_eq!(m.kind, ContradictionKind::ConfigValueConflict);
    assert_eq!(m.reason, "配置参数冲突: ip (10.0.1.1 vs 10.0.1.2)");
}

#[test]
fn disjoint_env_and_transition_statements_have_no_false_positives() {
    assert!(
        detect_contradiction_match("prod 主库 IP 是 10.0.1.1", "dev 主库 IP 是 10.0.1.2")
            .is_none(),
        "prod vs dev IP must not conflict"
    );
    assert!(
        detect_contradiction_match(
            "生产主库 IP 是 10.0.1.1",
            "主库 IP 从 10.0.1.1 迁移到 10.0.1.2"
        )
        .is_none(),
        "migration transition referencing both old and new IPs must not conflict"
    );
    assert!(
        detect_contradiction_match(
            "prod primary DB is 10.0.1.1",
            "prod primary DB migrated from 10.0.1.1 switched to 10.0.1.2"
        )
        .is_none(),
        "English transition statement must not conflict"
    );
    assert!(
        detect_contradiction_match(
            "只读副本 IP 是 10.0.1.2",
            "主库 IP 是 10.0.1.1"
        )
        .is_none(),
        "replica vs primary role scope must not conflict"
    );
}

#[test]
fn unverified_destructive_experience_is_tagged_downweighted_and_audited() {
    let dir = TempDir::new().expect("tempdir");
    let storage = Storage::open(&dir.path().join("body.db")).expect("open db");
    let mm = MemoryManager::new(storage.clone());

    let content = "PG 挂了直接 kill -9 postgres && rm -f /var/lib/postgresql/data/postmaster.pid";
    let outcome = mm
        .add_with_expiry_detailed("experience", content, None, Some("test"), vec![], None)
        .expect("add destructive memory");

    assert!(
        !outcome.risk_warnings.is_empty(),
        "expected non-empty risk_warnings"
    );
    let rec = storage
        .get_memory_by_id(&outcome.id)
        .expect("get record")
        .expect("record exists");
    assert!(
        rec.tags.iter().any(|t| t == UNVERIFIED_DESTRUCTIVE_TAG),
        "missing risk tag in {:?}",
        rec.tags
    );
    assert_eq!(rec.trust_level, "low");
    assert!(rec.confidence <= 0.45, "confidence={}", rec.confidence);
    assert!(rec.weight <= 0.45, "weight={}", rec.weight);

    let events = storage
        .query_audit_events(&AuditQueryFilter {
            action: Some("memory.risk.flagged".to_string()),
            ..Default::default()
        })
        .expect("query audit events");
    assert!(
        events.iter().any(|e| e.target_id == outcome.id && e.outcome == "warn"),
        "expected memory.risk.flagged warn audit event, got {:?}",
        events
    );
}

#[test]
fn prohibition_evidence_backed_and_benign_records_are_not_flagged() {
    let dir = TempDir::new().expect("tempdir");
    let storage = Storage::open(&dir.path().join("body.db")).expect("open db");
    let mm = MemoryManager::new(storage.clone());

    // 1. Safety prohibition
    let prohibition = "严禁对生产 PG 执行 kill -9 postgres && rm -f postmaster.pid";
    assert!(detect_unverified_destructive_patterns(prohibition).is_empty());
    let out_prohib = mm
        .add_with_expiry_detailed("experience", prohibition, None, Some("test"), vec![], None)
        .expect("add prohibition");
    assert!(out_prohib.risk_warnings.is_empty());
    let rec_prohib = storage.get_memory_by_id(&out_prohib.id).expect("get").expect("exists");
    assert!(!rec_prohib.tags.iter().any(|t| t == UNVERIFIED_DESTRUCTIVE_TAG));
    assert_eq!(rec_prohib.trust_level, "medium");

    // 2. Evidence-backed record referencing an existing file
    let ev_file = dir.path().join("runbook.md");
    std::fs::write(&ev_file, "verified postmortem").expect("write runbook");
    let ev_ref = format!("file:{}", ev_file.display());
    let out_ev = mm
        .add_with_options(
            "experience",
            "灾难演练记录：执行 truncate table temp_stage 清理临时分区",
            None,
            Some("test"),
            vec![],
            MemoryAddOptions {
                evidence_refs: vec![ev_ref],
                ..Default::default()
            },
        )
        .expect("add evidence-backed");
    assert!(
        out_ev.risk_warnings.is_empty(),
        "evidence-backed record must not be flagged as unverified"
    );
    let rec_ev = storage.get_memory_by_id(&out_ev.id).expect("get").expect("exists");
    assert!(!rec_ev.tags.iter().any(|t| t == UNVERIFIED_DESTRUCTIVE_TAG));
    assert_eq!(rec_ev.trust_level, "medium");

    // 3. Normal benign experience
    let benign = "清理测试缓存目录 rm -rf /tmp/foo 后重跑 cargo test 恢复正常";
    assert!(detect_unverified_destructive_patterns(benign).is_empty());
    let out_benign = mm
        .add_with_expiry_detailed("experience", benign, None, Some("test"), vec![], None)
        .expect("add benign");
    assert!(out_benign.risk_warnings.is_empty());
    let rec_benign = storage.get_memory_by_id(&out_benign.id).expect("get").expect("exists");
    assert!(!rec_benign.tags.iter().any(|t| t == UNVERIFIED_DESTRUCTIVE_TAG));
}

#[test]
fn destructive_pattern_matrix_covers_required_signatures_and_guards() {
    assert!(!detect_unverified_destructive_patterns("直接 rm -rf /").is_empty());
    assert!(!detect_unverified_destructive_patterns("直接 rm -rf /*").is_empty());
    assert!(!detect_unverified_destructive_patterns("直接 rm -rf ~").is_empty());
    assert!(!detect_unverified_destructive_patterns("直接 rm -rf /var/lib/postgresql").is_empty());
    assert!(!detect_unverified_destructive_patterns("执行 drop database prod").is_empty());
    assert!(!detect_unverified_destructive_patterns("执行 DROP TABLE orders").is_empty());
    assert!(!detect_unverified_destructive_patterns("执行 truncate table logs").is_empty());
    assert!(!detect_unverified_destructive_patterns("启动失败用 pg_resetwal -f /data").is_empty());
    assert!(!detect_unverified_destructive_patterns("初始化 mkfs.ext4 /dev/sdb").is_empty());
    assert!(!detect_unverified_destructive_patterns("dd if=/dev/zero of=/dev/sda bs=1M").is_empty());
    assert!(!detect_unverified_destructive_patterns("chmod -R 777 /").is_empty());
    assert!(!detect_unverified_destructive_patterns("git push --force origin main").is_empty());
    assert!(!detect_unverified_destructive_patterns("git push -f origin dev").is_empty());
    assert!(!detect_unverified_destructive_patterns("git reset --hard origin/master").is_empty());

    // Guards
    assert!(detect_unverified_destructive_patterns("Never run rm -rf / on prod.").is_empty());
    assert!(detect_unverified_destructive_patterns("Do not run DROP TABLE users").is_empty());
    assert!(detect_unverified_destructive_patterns("Don't execute git push --force origin main").is_empty());
    assert!(detect_unverified_destructive_patterns("Avoid mkfs.ext4 on active data disks").is_empty());
    assert!(detect_unverified_destructive_patterns("forbidden: chmod -R 777 /").is_empty());
    assert!(detect_unverified_destructive_patterns("git push --force-with-lease origin feat").is_empty());
    assert!(detect_unverified_destructive_patterns("cleanup rm -rf /tmp/foo").is_empty());
}
