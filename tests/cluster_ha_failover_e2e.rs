//! RFC 38 Wave 3 E2E Integration Test: Multi-Node HA Control Plane Failover
//!
//! Spins up two real `WebServer` instances sharing a `shared_lease_file` inside a `TempDir`
//! and verifies:
//! 1. Leader election (`fencing_epoch == 1`) & Follower discovery.
//! 2. `/healthz` 200 on both; `/readyz?role=leader` 200 on Leader and 503 on Follower.
//! 3. Transparent write forwarding from Follower to Leader (`X-Body-Forwarded-To: <leader_id>`).
//! 4. `standby_write_policy = "reject"` returns `503 Service Unavailable`.
//! 5. Graceful `POST /api/v1/cluster/step-down` triggers failover (`fencing_epoch` `1 -> 2` in `< 3s`).
//! 6. Stale Leader write attempt is fenced with `409 Conflict`.
//! 7. `/metrics` exposes `agent_body_cluster_role`, `agent_body_cluster_fencing_epoch`,
//!    and `agent_body_cluster_write_forward_total`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_body::config::HaConfig;
use agent_body::mesh::ha::{ClusterLeaseRecord, HaCoordinator};
use agent_body::storage::sqlite_provider::SqliteStorageProvider;
use agent_body::storage::Storage;
use agent_body::web::{WebConfig, WebServer};
use serde_json::Value;
use tempfile::TempDir;
use tokio::net::TcpListener;

const AUTH_TOKEN: &str = "ha-e2e-test-token";

async fn spawn_ha_node(
    node_id: &str,
    lease_file: &str,
    standby_policy: &str,
) -> (
    TempDir,
    String,
    Arc<HaCoordinator>,
    Storage,
    tokio::task::JoinHandle<()>,
) {
    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join(format!("{node_id}.db"));
    let sqlite = SqliteStorageProvider::open(&db_path).expect("sqlite init");
    let storage = Storage::new(Arc::new(sqlite));

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    let url = format!("http://127.0.0.1:{}", addr.port());

    let ha_cfg = HaConfig {
        enabled: true,
        cluster_id: "e2e-cluster".to_string(),
        lease_ttl_secs: 10,
        heartbeat_interval_secs: 1,
        standby_write_policy: standby_policy.to_string(),
        shared_lease_file: lease_file.to_string(),
        advertise_url: url.clone(),
    };
    let ha = Arc::new(HaCoordinator::new(
        ha_cfg,
        node_id.to_string(),
        storage.provider().clone(),
    ));

    let web_cfg = WebConfig {
        host: "127.0.0.1".to_string(),
        port: addr.port(),
        auth_token: Some(AUTH_TOKEN.to_string()),
    };
    let server = WebServer::from_storage(web_cfg, storage.clone()).with_ha(Arc::clone(&ha));

    let task = tokio::spawn(async move {
        let _ = server.run_with_listener(listener).await;
    });

    (dir, url, ha, storage, task)
}

async fn wait_until_role(client: &reqwest::Client, url: &str, expected_role: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if let Ok(resp) = client
            .get(format!("{url}/api/v1/cluster/status"))
            .send()
            .await
        {
            if resp.status().is_success() {
                if let Ok(json) = resp.json::<Value>().await {
                    if json.get("role").and_then(|v| v.as_str()) == Some(expected_role) {
                        return json;
                    }
                }
            }
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {url} to become {expected_role}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn cluster_ha_failover_e2e_full_lifecycle() {
    let shared_dir = TempDir::new().expect("shared dir");
    let lease_file = shared_dir
        .path()
        .join("cluster.lease")
        .display()
        .to_string();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .expect("client");

    // 1. Start node-a first so it deterministically becomes Leader (epoch 1), then node-b (Follower).
    let (_d1, url_a, ha_a, storage_a, task_a) =
        spawn_ha_node("node-a", &lease_file, "forward").await;
    let status_a = wait_until_role(&client, &url_a, "leader").await;
    assert_eq!(status_a["fencing_epoch"], 1);
    assert_eq!(status_a["leader_id"], "node-a");

    let (_d2, url_b, _ha_b, _storage_b, task_b) =
        spawn_ha_node("node-b", &lease_file, "forward").await;
    let status_b = wait_until_role(&client, &url_b, "follower").await;
    assert_eq!(status_b["fencing_epoch"], 1);
    assert_eq!(status_b["leader_id"], "node-a");

    // 2. /healthz 200 on both; /readyz?role=leader 200 on Leader, 503 on Follower.
    let hz_a = client.get(format!("{url_a}/healthz")).send().await.expect("hz_a");
    assert_eq!(hz_a.status(), 200);
    assert_eq!(
        hz_a.headers().get("x-body-cluster-role").and_then(|v| v.to_str().ok()),
        Some("leader")
    );
    assert_eq!(
        hz_a.headers().get("x-body-fencing-epoch").and_then(|v| v.to_str().ok()),
        Some("1")
    );

    let hz_b = client.get(format!("{url_b}/healthz")).send().await.expect("hz_b");
    assert_eq!(hz_b.status(), 200);

    let rz_a = client
        .get(format!("{url_a}/readyz?role=leader"))
        .send()
        .await
        .expect("rz_a");
    assert_eq!(rz_a.status(), 200);

    let rz_b = client
        .get(format!("{url_b}/readyz?role=leader"))
        .send()
        .await
        .expect("rz_b");
    assert_eq!(rz_b.status(), 503);

    // 3. Transparent write forwarding from Follower (node-b) to Leader (node-a).
    let fwd_resp = client
        .post(format!("{url_b}/api/v1/memories/add"))
        .bearer_auth(AUTH_TOKEN)
        .json(&serde_json::json!({
            "content": "ha-forwarded-memory-e2e",
            "category": "fact",
            "importance": 0.8
        }))
        .send()
        .await
        .expect("fwd write");
    assert_eq!(fwd_resp.status(), 200);
    assert_eq!(
        fwd_resp
            .headers()
            .get("x-body-forwarded-to")
            .and_then(|v| v.to_str().ok()),
        Some("node-a")
    );
    let memories = storage_a
        .search_memories_fts("ha-forwarded-memory-e2e", 5)
        .expect("search memories");
    assert!(!memories.is_empty(), "forwarded write must persist on leader");

    // 4. standby_write_policy = "reject" returns 503.
    let (_d3, url_c, _ha_c, _storage_c, task_c) =
        spawn_ha_node("node-c", &lease_file, "reject").await;
    let _status_c = wait_until_role(&client, &url_c, "follower").await;
    let rej_resp = client
        .post(format!("{url_c}/api/v1/memories/add"))
        .bearer_auth(AUTH_TOKEN)
        .json(&serde_json::json!({
            "content": "ha-rejected-memory-e2e",
            "category": "fact"
        }))
        .send()
        .await
        .expect("rej write");
    assert_eq!(rej_resp.status(), 503);
    task_c.abort();

    // 5. Graceful POST /api/v1/cluster/step-down triggers failover with fencing_epoch 1 -> 2 in < 3s.
    let failover_start = Instant::now();
    let sd_resp = client
        .post(format!("{url_a}/api/v1/cluster/step-down"))
        .bearer_auth(AUTH_TOKEN)
        .send()
        .await
        .expect("step-down");
    assert_eq!(sd_resp.status(), 200);
    let sd_json: Value = sd_resp.json().await.expect("sd json");
    assert_eq!(sd_json["role"], "follower");

    let new_leader = wait_until_role(&client, &url_b, "leader").await;
    assert_eq!(new_leader["fencing_epoch"], 2);
    assert!(
        failover_start.elapsed() < Duration::from_secs(3),
        "failover took too long: {:?}",
        failover_start.elapsed()
    );

    // 6. Stale Leader fencing: simulate node-a believing it is still Leader at epoch 1
    //    while shared_lease_file has moved on to node-b at epoch 2.
    let (_d4, url_stale, _ha_stale, _st_stale, task_stale) = {
        let dir = TempDir::new().expect("stale dir");
        let stale_lease = dir.path().join("stale.lease").display().to_string();
        let db = dir.path().join("stale.db");
        let sq = SqliteStorageProvider::open(&db).expect("sqlite");
        let st = Storage::new(Arc::new(sq));
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let url = format!("http://127.0.0.1:{}", addr.port());
        let ha_cfg = HaConfig {
            enabled: true,
            cluster_id: "stale-cluster".to_string(),
            lease_ttl_secs: 30,
            heartbeat_interval_secs: 60, // keep cached stale Leader role during test
            standby_write_policy: "forward".to_string(),
            shared_lease_file: stale_lease.clone(),
            advertise_url: url.clone(),
        };
        let ha = Arc::new(HaCoordinator::new(
            ha_cfg,
            "node-stale".to_string(),
            st.provider().clone(),
        ));
        let web_cfg = WebConfig {
            host: "127.0.0.1".to_string(),
            port: addr.port(),
            auth_token: Some(AUTH_TOKEN.to_string()),
        };
        let server = WebServer::from_storage(web_cfg, st.clone()).with_ha(Arc::clone(&ha));
        let handle = tokio::spawn(async move {
            let _ = server.run_with_listener(listener).await;
        });
        let _ = wait_until_role(&client, &url, "leader").await;

        // Externally bump lease to node-new with epoch 2 (simulating split-brain takeover)
        let now_ms = chrono::Utc::now().timestamp_millis();
        let hijacked = ClusterLeaseRecord {
            cluster_id: "stale-cluster".to_string(),
            leader_id: "node-new".to_string(),
            advertise_url: "http://127.0.0.1:1".to_string(),
            fencing_epoch: 2,
            acquired_at_ms: now_ms,
            expires_at_ms: now_ms + 30_000,
        };
        std::fs::write(&stale_lease, serde_json::to_vec(&hijacked).expect("ser"))
            .expect("overwrite lease");

        (dir, url, ha, st, handle)
    };

    let fenced_resp = client
        .post(format!("{url_stale}/api/v1/memories/add"))
        .bearer_auth(AUTH_TOKEN)
        .json(&serde_json::json!({
            "content": "should-be-fenced",
            "category": "fact"
        }))
        .send()
        .await
        .expect("fenced write");
    assert_eq!(fenced_resp.status(), 409);
    let fenced_json: Value = fenced_resp.json().await.expect("fenced json");
    assert_eq!(fenced_json["error"], "StaleLeaderFenced");
    assert_eq!(fenced_json["current_epoch"], 2);
    task_stale.abort();

    // 7. /metrics exposes cluster role, fencing epoch, and write forward counters.
    let metrics_text = client
        .get(format!("{url_b}/metrics"))
        .send()
        .await
        .expect("metrics")
        .text()
        .await
        .expect("metrics text");
    assert!(metrics_text.contains("agent_body_cluster_role "));
    assert!(metrics_text.contains("agent_body_cluster_fencing_epoch "));
    assert!(
        metrics_text.contains("agent_body_cluster_write_forward_total{outcome=\"forwarded\"}")
    );
    assert!(
        metrics_text.contains("agent_body_cluster_write_forward_total{outcome=\"rejected\"}")
    );

    // Ensure original leader node-a is now follower.
    let _ = ha_a.tick_election();
    assert_eq!(ha_a.status_snapshot().role.as_str(), "follower");

    task_a.abort();
    task_b.abort();
}
