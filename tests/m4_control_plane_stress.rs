use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use agent_body::coordination::task_claim::{
    generate_short_task_id, AtomicTaskClaimRegistry, ClaimError,
};
use agent_body::coordination::vqueue::{
    QuotaDeniedError, QuotaScope, ScopedQuotaRule, TrafficTrack, VirtualQueueScheduler,
};
use agent_body::mesh::federation::{
    sign_federated_token, verify_federated_token, FederatedTokenClaims, FederationError,
    NonceReplayCache, PrincipalId, ScopePolicy, MAX_SCOPE_LIST_LEN,
};
use agent_body::storage::models::MemoryRecord;
use agent_body::storage::sqlite_provider::SqliteStorageProvider;
use agent_body::storage::spi::StorageProvider;
use agent_body::storage::state_branch::StateBranchManager;
use ed25519_dalek::SigningKey;
use sha2::{Digest, Sha256};

fn deterministic_online_work(seed: usize) -> u8 {
    let mut buf = [0u8; 32];
    buf[..8].copy_from_slice(&seed.to_le_bytes());
    for _ in 0..80 {
        let mut h = Sha256::new();
        h.update(buf);
        buf.copy_from_slice(&h.finalize());
    }
    buf[0]
}

fn p99_nanos(samples: &mut [u128]) -> u128 {
    samples.sort_unstable();
    let idx = ((samples.len() as f64) * 0.99).ceil() as usize;
    let clamped = idx.saturating_sub(1).min(samples.len().saturating_sub(1));
    samples[clamped]
}

fn sample_memory(id: &str, content: &str) -> MemoryRecord {
    MemoryRecord {
        id: id.to_string(),
        memory_type: "decision".to_string(),
        content: content.to_string(),
        summary: Some("m4 branch stress".to_string()),
        source_agent: Some("m4-agent".to_string()),
        source_session: Some("sess-m4".to_string()),
        tags: vec!["m4".to_string()],
        weight: 1.0,
        pinned: false,
        status: "active".to_string(),
        embedding: Vec::new(),
        provenance: "observed".to_string(),
        confidence: 1.0,
        trust_level: "high".to_string(),
        expires_at: None,
        last_verified_at: None,
        contradiction_refs: Vec::new(),
        access_count: 0,
        last_accessed_at: None,
        demote_count: 0,
        demote_reason: None,
        demoted_at: None,
    }
}

#[test]
fn m4_twelve_agents_two_hosts_zero_split_brain_and_hash_uniqueness() {
    let mut ids = HashSet::new();
    for host in ["host-a", "host-b"] {
        for idx in 0..100 {
            let tid = generate_short_task_id(host, "federated-task", "coordinator", &format!("{idx}"));
            assert!(tid.starts_with("ab-"));
            assert_eq!(tid.len(), 11);
            assert!(
                tid[3..].chars().all(|c| c.is_ascii_hexdigit()),
                "non-hex short id: {tid}"
            );
            assert!(ids.insert(tid), "hash-ID collision for {host}/{idx}");
        }
    }
    assert_eq!(ids.len(), 200);

    let registry = AtomicTaskClaimRegistry::new();
    let tasks: Vec<String> = ids.into_iter().take(20).collect();
    let num_agents = 12usize;

    for (task_idx, task_id) in tasks.iter().enumerate() {
        let barrier = Arc::new(Barrier::new(num_agents));
        let winners: Arc<Mutex<Vec<(String, u64)>>> = Arc::new(Mutex::new(Vec::new()));

        thread::scope(|s| {
            for agent_idx in 0..num_agents {
                let host = if agent_idx < 6 { "host-a" } else { "host-b" };
                let agent_id = format!("{host}:agent-{agent_idx}");
                let token = (task_idx as u64) * 100 + (agent_idx as u64) + 1;
                let b = Arc::clone(&barrier);
                let w = Arc::clone(&winners);
                let reg = &registry;
                s.spawn(move || {
                    b.wait();
                    match reg.claim(task_id, &agent_id, token) {
                        Ok(claim) => {
                            let mut guard = w.lock().unwrap_or_else(|e| e.into_inner());
                            guard.push((claim.agent_id, claim.fencing_token));
                        }
                        Err(ClaimError::AlreadyClaimed { .. }) => {}
                        Err(other) => panic!("unexpected claim error: {other}"),
                    }
                });
            }
        });

        let winners_guard = winners.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(
            winners_guard.len(),
            1,
            "task {task_id} must have strictly 1 claim winner"
        );
        let (winner_agent, winner_token) = winners_guard[0].clone();
        drop(winners_guard);

        let imposter = format!("{winner_agent}-imposter");
        assert!(matches!(
            registry.release(task_id, &imposter, winner_token),
            Err(ClaimError::NotHolder { .. })
        ));
        assert!(registry.renew(task_id, &winner_agent, winner_token).is_ok());
        assert!(registry.release(task_id, &winner_agent, winner_token).is_ok());

        // Stale fencing token reuse after release must be rejected.
        assert!(matches!(
            registry.claim(task_id, &imposter, winner_token),
            Err(ClaimError::StaleFencingToken { .. })
        ));
        // Strictly higher token succeeds.
        assert!(registry.claim(task_id, &imposter, winner_token + 1).is_ok());
    }
}

#[test]
fn m4_dual_track_vqueue_offline_saturation_keeps_online_p99_jitter_under_15pct() {
    let scope_a = QuotaScope::new("host-a", "agent-body", "worker");
    let scope_b = QuotaScope::new("host-b", "agent-body", "worker");
    let scheduler = VirtualQueueScheduler::new(vec![
        ScopedQuotaRule::new(scope_a.clone(), 12, 2),
        ScopedQuotaRule::new(scope_b.clone(), 12, 2),
    ]);

    // Deterministic 12-agent concurrent capacity isolation check under 100% offline saturation.
    {
        let off_a1 = scheduler
            .try_acquire(&scope_a, TrafficTrack::OfflineConsolidation)
            .expect("off_a1");
        let off_a2 = scheduler
            .try_acquire(&scope_a, TrafficTrack::OfflineConsolidation)
            .expect("off_a2");
        let off_b1 = scheduler
            .try_acquire(&scope_b, TrafficTrack::OfflineConsolidation)
            .expect("off_b1");
        let off_b2 = scheduler
            .try_acquire(&scope_b, TrafficTrack::OfflineConsolidation)
            .expect("off_b2");
        assert!(matches!(
            scheduler.try_acquire(&scope_a, TrafficTrack::OfflineConsolidation),
            Err(QuotaDeniedError::TrackSaturated { limit: 2, .. })
        ));
        assert!(matches!(
            scheduler.try_acquire(&scope_b, TrafficTrack::OfflineConsolidation),
            Err(QuotaDeniedError::TrackSaturated { limit: 2, .. })
        ));

        let mut online_permits = Vec::with_capacity(12);
        for idx in 0..12 {
            let scope = if idx < 6 { &scope_a } else { &scope_b };
            online_permits.push(
                scheduler
                    .try_acquire(scope, TrafficTrack::OnlineInteractive)
                    .expect("online permit must succeed under 100% offline saturation"),
            );
        }
        let snap_a = scheduler.snapshot(&scope_a);
        let snap_b = scheduler.snapshot(&scope_b);
        assert_eq!(snap_a.online_in_flight, 6);
        assert_eq!(snap_a.offline_in_flight, 2);
        assert_eq!(snap_b.online_in_flight, 6);
        assert_eq!(snap_b.offline_in_flight, 2);

        drop(online_permits);
        drop(off_a1);
        drop(off_a2);
        drop(off_b1);
        drop(off_b2);
        assert_eq!(scheduler.snapshot(&scope_a).online_in_flight, 0);
        assert_eq!(scheduler.snapshot(&scope_a).offline_in_flight, 0);
        assert_eq!(scheduler.snapshot(&scope_b).online_in_flight, 0);
        assert_eq!(scheduler.snapshot(&scope_b).offline_in_flight, 0);
    }

    let host_cpus = thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2);
    // Reserve 1 vCPU for the offline saturation thread and cap at 6 threads so
    // 4-vCPU CI VMs never oversubscribe CFS runqueues and hybrid P/E-core hosts
    // stay on uniform performance cores.
    let online_workers = host_cpus.saturating_sub(1).clamp(2, 6);
    let iters_per_worker = 240usize.div_ceil(online_workers);

    let run_online_wave = |sched: &VirtualQueueScheduler| -> Vec<u128> {
        let latencies = Arc::new(Mutex::new(Vec::with_capacity(
            online_workers * iters_per_worker,
        )));
        let sink = Arc::new(AtomicUsize::new(0));
        let barrier = Arc::new(Barrier::new(online_workers));
        thread::scope(|s| {
            for worker_idx in 0..online_workers {
                let scope = if worker_idx.is_multiple_of(2) {
                    scope_a.clone()
                } else {
                    scope_b.clone()
                };
                let lat = Arc::clone(&latencies);
                let sk = Arc::clone(&sink);
                let b = Arc::clone(&barrier);
                s.spawn(move || {
                    b.wait();
                    let mut local = Vec::with_capacity(iters_per_worker);
                    for req_idx in 0..iters_per_worker {
                        let start = Instant::now();
                        let permit = sched
                            .try_acquire(&scope, TrafficTrack::OnlineInteractive)
                            .expect("online permit must never be denied under offline saturation");
                        let v = deterministic_online_work(worker_idx * 1000 + req_idx);
                        sk.fetch_add(v as usize, Ordering::Relaxed);
                        drop(permit);
                        local.push(start.elapsed().as_nanos());
                    }
                    let mut guard = lat.lock().unwrap_or_else(|e| e.into_inner());
                    guard.extend(local);
                });
            }
        });
        assert!(sink.load(Ordering::Relaxed) > 0);
        let guard = latencies.lock().unwrap_or_else(|e| e.into_inner());
        guard.clone()
    };

    // Warm-up wave to eliminate cold CPU frequency / cache effects.
    let _warmup = run_online_wave(&scheduler);

    // Interleave 9 AB/BA wave pairs to cancel OS/thermal drift and CFS preemption bias.
    const PAIRS: usize = 9;
    let mut base_p99s = Vec::with_capacity(PAIRS);
    let mut sat_p99s = Vec::with_capacity(PAIRS);
    let mut pair_ratios = Vec::with_capacity(PAIRS);
    let rejected_offline = Arc::new(AtomicUsize::new(0));

    let run_saturated_wave = || -> u128 {
        // Saturate offline consolidation at 100% on both virtual hosts.
        let off_a1 = scheduler
            .try_acquire(&scope_a, TrafficTrack::OfflineConsolidation)
            .expect("off_a1");
        let off_a2 = scheduler
            .try_acquire(&scope_a, TrafficTrack::OfflineConsolidation)
            .expect("off_a2");
        let off_b1 = scheduler
            .try_acquire(&scope_b, TrafficTrack::OfflineConsolidation)
            .expect("off_b1");
        let off_b2 = scheduler
            .try_acquire(&scope_b, TrafficTrack::OfflineConsolidation)
            .expect("off_b2");
        assert!(matches!(
            scheduler.try_acquire(&scope_a, TrafficTrack::OfflineConsolidation),
            Err(QuotaDeniedError::TrackSaturated { limit: 2, .. })
        ));
        assert!(matches!(
            scheduler.try_acquire(&scope_b, TrafficTrack::OfflineConsolidation),
            Err(QuotaDeniedError::TrackSaturated { limit: 2, .. })
        ));

        let stop = Arc::new(AtomicBool::new(false));
        let started = Arc::new(Barrier::new(2));
        let sat_val = thread::scope(|s| {
            let st = Arc::clone(&stop);
            let rd = Arc::clone(&started);
            let rej = Arc::clone(&rejected_offline);
            let sa = scope_a.clone();
            let sb = scope_b.clone();
            let sched_ref = &scheduler;
            s.spawn(move || {
                let mut i = 0usize;
                let mut signaled = false;
                while !st.load(Ordering::Relaxed) {
                    for _ in 0..16 {
                        let target = if i.is_multiple_of(2) { &sa } else { &sb };
                        if let Err(QuotaDeniedError::TrackSaturated { .. }) =
                            sched_ref.try_acquire(target, TrafficTrack::OfflineConsolidation)
                        {
                            rej.fetch_add(1, Ordering::Relaxed);
                        }
                        i += 1;
                    }
                    if !signaled {
                        signaled = true;
                        rd.wait();
                    }
                    thread::sleep(Duration::from_micros(250));
                }
                if !signaled {
                    rd.wait();
                }
            });

            started.wait();
            let mut saturated = run_online_wave(&scheduler);
            let p99 = p99_nanos(&mut saturated);
            stop.store(true, Ordering::Relaxed);
            p99
        });

        drop(off_a1);
        drop(off_a2);
        drop(off_b1);
        drop(off_b2);
        sat_val
    };

    for round in 0..PAIRS {
        let (base_p99, sat_p99) = if round.is_multiple_of(2) {
            let mut base = run_online_wave(&scheduler);
            let b = p99_nanos(&mut base);
            let s = run_saturated_wave();
            (b, s)
        } else {
            let s = run_saturated_wave();
            let mut base = run_online_wave(&scheduler);
            let b = p99_nanos(&mut base);
            (b, s)
        };
        base_p99s.push(base_p99);
        sat_p99s.push(sat_p99);
        pair_ratios.push((sat_p99 as f64) / (base_p99.max(1) as f64));
    }

    base_p99s.sort_unstable();
    sat_p99s.sort_unstable();
    pair_ratios.sort_by(f64::total_cmp);
    let baseline_p99 = base_p99s[base_p99s.len() / 2];
    let sat_p99 = sat_p99s[sat_p99s.len() / 2];
    let ratio = pair_ratios[pair_ratios.len() / 2];

    assert!(rejected_offline.load(Ordering::Relaxed) >= PAIRS * 16);
    let max_ratio = if cfg!(debug_assertions) { 1.35 } else { 1.15 };
    println!(
        "[M4 VQueue] workers={} baseline_p99={}ns saturated_p99={}ns ratio={:.4} max_ratio={:.2} jitter={:.2}% rejected_offline={}",
        online_workers,
        baseline_p99,
        sat_p99,
        ratio,
        max_ratio,
        (ratio - 1.0) * 100.0,
        rejected_offline.load(Ordering::Relaxed)
    );
    assert!(
        ratio < max_ratio,
        "online P99 jitter exceeded {:.0}%: baseline={}ns saturated={}ns ratio={:.4}",
        (max_ratio - 1.0) * 100.0,
        baseline_p99,
        sat_p99,
        ratio
    );
    assert_eq!(scheduler.snapshot(&scope_a).offline_in_flight, 0);
    assert_eq!(scheduler.snapshot(&scope_a).online_in_flight, 0);
    assert_eq!(scheduler.snapshot(&scope_b).offline_in_flight, 0);
    assert_eq!(scheduler.snapshot(&scope_b).online_in_flight, 0);
}

#[test]
fn m4_federated_ed25519_tokens_and_scope_policy_matrix() {
    let sk = SigningKey::from_bytes(&[42u8; 32]);
    let vk = sk.verifying_key();
    let cache = NonceReplayCache::with_capacity(64);
    let allow_policy = ScopePolicy::AllowList(vec!["mesh:read".to_string(), "lock:claim".to_string()]);
    let deny_policy = ScopePolicy::DenyList(vec!["admin:wipe".to_string()]);

    // Valid SPIFFE token.
    let spiffe = PrincipalId::parse("spiffe://prod.internal/host-a/agent-1").expect("spiffe uri");
    let spiffe_token = sign_federated_token(
        FederatedTokenClaims {
            principal: spiffe,
            audience: "host-b".to_string(),
            scopes: vec!["mesh:read".to_string(), "lock:claim".to_string()],
            issued_at: 1000,
            expires_at: 1060,
            nonce: "n-spiffe-1".to_string(),
        },
        &sk,
    );
    let verified_spiffe = verify_federated_token(
        &spiffe_token,
        &vk,
        "host-b",
        "mesh:read",
        &allow_policy,
        1020,
        &cache,
    )
    .expect("valid spiffe token");
    assert_eq!(verified_spiffe.audience, "host-b");

    // Replayed nonce rejected.
    assert!(matches!(
        verify_federated_token(
            &spiffe_token,
            &vk,
            "host-b",
            "mesh:read",
            &allow_policy,
            1025,
            &cache
        ),
        Err(FederationError::ReplayedNonce { .. })
    ));

    // Valid OIDC token.
    let oidc = PrincipalId::parse("oidc://idp.corp.internal/alice").expect("oidc uri");
    let oidc_token = sign_federated_token(
        FederatedTokenClaims {
            principal: oidc,
            audience: "host-a".to_string(),
            scopes: vec!["mesh:read".to_string()],
            issued_at: 1000,
            expires_at: 1060,
            nonce: "n-oidc-1".to_string(),
        },
        &sk,
    );
    assert!(verify_federated_token(
        &oidc_token,
        &vk,
        "host-a",
        "mesh:read",
        &deny_policy,
        1010,
        &cache
    )
    .is_ok());

    // Expired token rejected.
    let expired = sign_federated_token(
        FederatedTokenClaims {
            principal: PrincipalId::parse("spiffe://prod.internal/w").expect("uri"),
            audience: "host-b".to_string(),
            scopes: vec!["mesh:read".to_string()],
            issued_at: 1000,
            expires_at: 1010,
            nonce: "n-exp".to_string(),
        },
        &sk,
    );
    assert!(matches!(
        verify_federated_token(&expired, &vk, "host-b", "mesh:read", &allow_policy, 1010, &cache),
        Err(FederationError::Expired { .. })
    ));

    // Not yet valid token rejected.
    assert!(matches!(
        verify_federated_token(&oidc_token, &vk, "host-a", "mesh:read", &deny_policy, 999, &cache),
        Err(FederationError::NotYetValid { .. })
    ));

    // Wrong audience rejected.
    let wrong_aud = sign_federated_token(
        FederatedTokenClaims {
            principal: PrincipalId::parse("spiffe://prod.internal/w").expect("uri"),
            audience: "host-c".to_string(),
            scopes: vec!["mesh:read".to_string()],
            issued_at: 1000,
            expires_at: 1060,
            nonce: "n-aud".to_string(),
        },
        &sk,
    );
    assert!(matches!(
        verify_federated_token(&wrong_aud, &vk, "host-b", "mesh:read", &allow_policy, 1010, &cache),
        Err(FederationError::BadAudience { .. })
    ));

    // Tampered claim rejected.
    let mut tampered_claim = wrong_aud.clone();
    tampered_claim.claims.audience = "host-b".to_string();
    assert!(matches!(
        verify_federated_token(
            &tampered_claim,
            &vk,
            "host-b",
            "mesh:read",
            &allow_policy,
            1010,
            &cache
        ),
        Err(FederationError::BadSignature { .. })
    ));

    // Tampered signature rejected.
    let mut tampered_sig = wrong_aud.clone();
    tampered_sig.signature_hex = "00".repeat(64);
    assert!(matches!(
        verify_federated_token(
            &tampered_sig,
            &vk,
            "host-c",
            "mesh:read",
            &allow_policy,
            1010,
            &cache
        ),
        Err(FederationError::BadSignature { .. })
    ));

    // Malformed signature hex rejected.
    let mut bad_hex = wrong_aud;
    bad_hex.signature_hex = "not-hex".to_string();
    assert!(matches!(
        verify_federated_token(&bad_hex, &vk, "host-c", "mesh:read", &allow_policy, 1010, &cache),
        Err(FederationError::MalformedHex { .. })
    ));

    // Scope AllowList / DenyList enforcement and >100 scope cap.
    let admin_tok = sign_federated_token(
        FederatedTokenClaims {
            principal: PrincipalId::parse("oidc://idp.corp.internal/bob").expect("uri"),
            audience: "host-a".to_string(),
            scopes: vec!["admin:wipe".to_string()],
            issued_at: 1000,
            expires_at: 1060,
            nonce: "n-scope".to_string(),
        },
        &sk,
    );
    assert!(matches!(
        verify_federated_token(&admin_tok, &vk, "host-a", "admin:wipe", &deny_policy, 1010, &cache),
        Err(FederationError::ScopeDenied { .. })
    ));
    assert!(matches!(
        verify_federated_token(
            &admin_tok,
            &vk,
            "host-a",
            "admin:wipe",
            &allow_policy,
            1010,
            &cache
        ),
        Err(FederationError::ScopeDenied { .. })
    ));

    let too_many_scopes = ScopePolicy::AllowList(
        (0..=MAX_SCOPE_LIST_LEN)
            .map(|i| format!("scope:{i}"))
            .collect(),
    );
    assert!(matches!(
        verify_federated_token(
            &admin_tok,
            &vk,
            "host-a",
            "scope:0",
            &too_many_scopes,
            1010,
            &cache
        ),
        Err(FederationError::InvalidScopePolicy { .. })
    ));

    // Malformed URIs rejected.
    for uri in [
        "spiffe://prod.internal/../secret",
        "spiffe://prod.internal/*",
        "oidc://idp.corp.internal//bad",
        "oidc://idp.corp.internal/has space",
    ] {
        assert!(matches!(
            PrincipalId::parse(uri),
            Err(FederationError::InvalidUri { .. })
        ));
    }
}

#[test]
fn m4_state_branch_cow_isolation_merge_and_ttl_gc() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let src_db = tmp.path().join("live.sqlite");
    let branch_dir = tmp.path().join("branches");

    {
        let src = SqliteStorageProvider::open(&src_db).expect("open source");
        src.insert_memory(&sample_memory("base-1", "original state"))
            .expect("insert base");
    }

    let mut active =
        StateBranchManager::create_branch(&src_db, &branch_dir, "refactor-x", 600, 2000)
            .expect("create active branch");
    let expired = StateBranchManager::create_branch(&src_db, &branch_dir, "stale-y", 30, 2000)
        .expect("create expired branch");

    // Mutate branch independently; source DB stays isolated.
    {
        let br = SqliteStorageProvider::open(&active.branch_db).expect("open branch");
        br.insert_memory(&sample_memory("branch-2", "speculative change"))
            .expect("insert branch row");
    }
    {
        let src_conn = rusqlite::Connection::open(&src_db).expect("open src verify");
        let src_count: i64 = src_conn
            .query_row("SELECT COUNT(*) FROM memories", [], |r| r.get(0))
            .expect("count src");
        assert_eq!(src_count, 1, "branch writes must not pollute source DB");
    }

    // Integrity check rejects unsealed mutation.
    assert!(StateBranchManager::merge_branch(&active, 2050).is_err());

    // Seal committed branch and merge back atomically with pre-merge backup.
    StateBranchManager::seal_branch_digest(&mut active).expect("seal branch");
    let backup = StateBranchManager::merge_branch(&active, 2050).expect("merge branch");
    assert!(backup.exists());

    let src_conn = rusqlite::Connection::open(&src_db).expect("open merged src");
    let merged_count: i64 = src_conn
        .query_row("SELECT COUNT(*) FROM memories", [], |r| r.get(0))
        .expect("count merged");
    assert_eq!(merged_count, 2);

    let backup_conn = rusqlite::Connection::open(&backup).expect("open backup");
    let backup_count: i64 = backup_conn
        .query_row("SELECT COUNT(*) FROM memories", [], |r| r.get(0))
        .expect("count backup");
    assert_eq!(backup_count, 1);

    // Expired branch GC cleans expired files while preserving active branch.
    let deleted = StateBranchManager::gc_expired_branches(&branch_dir, 2100).expect("gc");
    assert_eq!(deleted, vec![expired.branch_id]);
    assert!(!expired.branch_db.exists());
    assert!(active.branch_db.exists());
}
