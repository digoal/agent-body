//! Phase 87 / 88 / 89: 活跃会话相关 HTTP 端点
//!
//! - `GET /api/v1/sessions/active` —— 活跃会话快照
//! - `GET /api/v1/sessions/statements` —— 慢工具 Top-N 与跨 Agent P95 趋势
//! - `GET /api/v1/sessions/dashboard` —— 会话维度 Top-N 排行 + 洞察 + 健康分
//! - `GET /api/v1/sessions/stream` —— SSE 实时推送（快照 / 增量 / 仪表盘）
//!
//! 端点从 `server.rs` 迁出：`server.rs` 生产代码已逼近 1000 行红线（`code_hygiene.py`
//! `MAX_PROD_LOC`），迁移后与 `topology.rs` / `locks_api.rs` 的组织方式保持一致。

use std::sync::Arc;

use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;

use crate::storage::StorageProvider;
use crate::web::http::{HttpRequest, HttpResponse, StatusCode};

use super::session_insights::build_session_dashboard;
use super::session_insights::build_session_dashboard_from_rows;
use super::sessions::{
    aggregate_session_rows, build_statements_report, fetch_window_events, unix_now_secs,
};

/// Phase 89: SSE 每 N 个 tick 推送一次仪表盘（tick = 1000ms，默认约 5s 一次）
const DASHBOARD_PUSH_TICKS: u64 = 5;
/// SSE 空闲保活心跳间隔（tick = 1000ms，默认约 15s 一次）
const KEEPALIVE_PUSH_TICKS: u64 = 15;
/// Phase 89: 仪表盘每个维度的榜单条数
const DASHBOARD_TOP_N: usize = 5;

/// Lightweight cursor probe via SQLite index-only lookup.
/// Returns `None` for non-SQLite backends (or query error) so callers never skip polling.
fn audit_cursor_from_storage(storage: &dyn StorageProvider) -> Option<Option<(String, String)>> {
    let any_st: &dyn std::any::Any = storage;
    any_st
        .downcast_ref::<crate::storage::sqlite_provider::SqliteStorageProvider>()
        .and_then(|sq| sq.latest_audit_event_cursor().ok())
}

/// v1.6 兼容信封：保留旧版顶层字段（Web UI / 旧客户端零改动），同时追加标准
/// `{code, message, data, timestamp}` 信封（与 `/sessions/:id/resources` 等端点一致）。
/// 新客户端应读取 `data`；顶层旧字段计划在 v1.7 移除（见 docs/design_doc/29-sessions-envelope-unification.md）。
fn dual_envelope<T: serde::Serialize>(payload: &T) -> HttpResponse {
    let data = serde_json::to_value(payload).unwrap_or(serde_json::Value::Null);
    let mut out = match &data {
        serde_json::Value::Object(m) => m.clone(),
        _ => serde_json::Map::new(),
    };
    out.insert("code".into(), serde_json::json!(200));
    out.insert("message".into(), serde_json::json!("success"));
    out.insert("timestamp".into(), serde_json::json!(chrono::Local::now().to_rfc3339()));
    out.insert("data".into(), data);
    out.insert("deprecated_top_level_fields".into(), serde_json::json!(true));
    HttpResponse::json(StatusCode::OK, &serde_json::Value::Object(out))
}

/// Phase 89: GET /api/v1/sessions/dashboard — 会话排行 + 洞察 + 健康分（只读）
pub fn handle_sessions_dashboard(req: &HttpRequest, storage: &dyn StorageProvider) -> HttpResponse {
    let window_secs = req
        .query_params
        .get("ttl_secs")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(60)
        .clamp(5, 86_400);
    let limit = req
        .query_params
        .get("limit")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(50)
        .clamp(1, 500);
    let top_n = req
        .query_params
        .get("top_n")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(DASHBOARD_TOP_N)
        .clamp(1, 100);

    let report = build_session_dashboard(storage, window_secs, limit, top_n);
    dual_envelope(&report)
}

/// Phase 87: GET /api/v1/sessions/active — 活跃会话列表（只读）
pub fn handle_sessions_active(req: &HttpRequest, storage: &dyn StorageProvider) -> HttpResponse {
    let ttl_secs = req
        .query_params
        .get("ttl_secs")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(60)
        .clamp(5, 86_400);
    let limit = req
        .query_params
        .get("limit")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(50)
        .clamp(1, 500);
    let rows = super::sessions::build_active_sessions(storage, ttl_secs, limit);
    let count = rows.len();
    let body = serde_json::json!({
        "active_sessions": rows,
        "count": count,
        "ttl_secs": ttl_secs,
    });
    dual_envelope(&body)
}

/// Phase 88: GET /api/v1/sessions/tool-stats (兼容 /api/v1/sessions/statements) — 工具耗时画像 Top-N 与跨 Agent P95 趋势（只读）
pub fn handle_sessions_tool_stats(req: &HttpRequest, storage: &dyn StorageProvider) -> HttpResponse {
    let window_secs = req
        .query_params
        .get("window_secs")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(3600)
        .clamp(60, 604_800);
    let top_n = req
        .query_params
        .get("top_n")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(10)
        .clamp(1, 100);
    let buckets = req
        .query_params
        .get("buckets")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(8)
        .clamp(1, 48);
    let sort_by = req
        .query_params
        .get("sort_by")
        .map(|s| s.as_str())
        .unwrap_or("p95");

    let report = build_statements_report(storage, window_secs, top_n, buckets, sort_by);
    dual_envelope(&report)
}

/// 兼容旧函数名
pub fn handle_sessions_statements(req: &HttpRequest, storage: &dyn StorageProvider) -> HttpResponse {
    handle_sessions_tool_stats(req, storage)
}

/// Phase 87: GET /api/v1/sessions/stream — 活跃会话 SSE 实时推送（1000ms diff 增量 + 空闲游标快路径）
///
/// Phase 89: 快照消息附带仪表盘（排行 + 洞察 + 健康分），此后每约 5s 推送一次
/// `dashboard` 消息；两者复用同一批审计事件，**不产生额外 SQL 查询**。
pub async fn handle_sessions_stream(
    mut stream: TcpStream,
    req: &HttpRequest,
    storage: Arc<dyn StorageProvider>,
    origin: Option<&str>,
    bound_port: Option<u16>,
    non_loopback: bool,
) -> anyhow::Result<()> {
    let ttl_secs = req
        .query_params
        .get("ttl_secs")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(60)
        .clamp(5, 86_400);
    let limit = req
        .query_params
        .get("limit")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(50)
        .clamp(1, 500);
    let top_n = req
        .query_params
        .get("top_n")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(DASHBOARD_TOP_N)
        .clamp(1, 100);

    let host_hdr = req.headers.get("host").map(String::as_str);
    let cors_line = match origin.map(str::trim).filter(|s| {
        crate::web::http::is_trusted_origin_for_server(s, host_hdr, bound_port, non_loopback)
    }) {
        Some(orig) => format!("Access-Control-Allow-Origin: {}\r\nVary: Origin\r\n", orig),
        None => "Vary: Origin\r\n".to_string(),
    };
    let headers = format!(
        "HTTP/1.1 200 OK\r\n\
Content-Type: text/event-stream\r\n\
Cache-Control: no-cache\r\n\
Connection: keep-alive\r\n\
X-Accel-Buffering: no\r\n\
{}\r\n",
        cors_line
    );
    stream.write_all(headers.as_bytes()).await?;
    stream.flush().await?;

    let st_init = storage.clone();
    let initial = tokio::task::spawn_blocking(move || {
        // Capture cursor before reading events so concurrent writes trigger a refresh next tick.
        let cursor = audit_cursor_from_storage(st_init.as_ref());
        let events = fetch_window_events(st_init.as_ref(), ttl_secs);
        let rows = aggregate_session_rows(&events, ttl_secs, limit, unix_now_secs());
        let dashboard = build_session_dashboard_from_rows(&rows, &events, ttl_secs, top_n);
        (rows, dashboard, cursor)
    })
    .await;
    let (initial_rows, initial_dashboard, mut last_cursor) = match initial {
        Ok(v) => v,
        Err(_) => return Ok(()),
    };

    let mut last_map: std::collections::HashMap<String, String> =
        std::collections::HashMap::with_capacity(initial_rows.len());
    for row in &initial_rows {
        if let Ok(s) = serde_json::to_string(row) {
            last_map.insert(row.session_id.clone(), s);
        }
    }

    let snapshot_payload = format!(
        "data: {}\n\n",
        serde_json::json!({
            "type": "snapshot",
            "sessions": initial_rows,
            "dashboard": initial_dashboard,
            "ttl_secs": ttl_secs,
            "timestamp": chrono::Utc::now().to_rfc3339(),
        })
    );
    stream.write_all(snapshot_payload.as_bytes()).await?;
    stream.flush().await?;

    let mut interval = tokio::time::interval(tokio::time::Duration::from_millis(1000));
    // 跳过首次立即触发的 tick，避免刚发完 snapshot 又立即重查
    interval.tick().await;
    let mut ticks: u64 = 0;

    loop {
        interval.tick().await;
        ticks += 1;

        let want_dashboard = ticks.is_multiple_of(DASHBOARD_PUSH_TICKS);
        let skip_when_idle = last_map.is_empty() && !want_dashboard;
        let prev_cursor = last_cursor.clone();
        let st_poll = storage.clone();
        let polled = tokio::task::spawn_blocking(move || {
            let current_cursor = audit_cursor_from_storage(st_poll.as_ref());
            if skip_when_idle && current_cursor.is_some() && current_cursor == prev_cursor {
                return None;
            }
            let events = fetch_window_events(st_poll.as_ref(), ttl_secs);
            let rows = aggregate_session_rows(&events, ttl_secs, limit, unix_now_secs());
            let dashboard = if want_dashboard {
                Some(build_session_dashboard_from_rows(&rows, &events, ttl_secs, top_n))
            } else {
                None
            };
            Some((rows, dashboard, current_cursor))
        })
        .await;
        let (rows, dashboard, next_cursor) = match polled {
            Ok(Some(v)) => v,
            Ok(None) => {
                if ticks.is_multiple_of(KEEPALIVE_PUSH_TICKS) {
                    let ping = b": keepalive-ping\n\n";
                    if stream.write_all(ping).await.is_err() || stream.flush().await.is_err() {
                        break;
                    }
                }
                continue;
            }
            Err(_) => break,
        };
        last_cursor = next_cursor;

        let mut next_map: std::collections::HashMap<String, String> =
            std::collections::HashMap::with_capacity(rows.len());
        let mut outbound: Vec<String> = Vec::new();
        let now_ts = chrono::Utc::now().to_rfc3339();

        for row in &rows {
            if let Ok(serialized) = serde_json::to_string(row) {
                let changed = last_map
                    .get(&row.session_id)
                    .map(|prev| prev != &serialized)
                    .unwrap_or(true);
                if changed {
                    let msg = format!(
                        "data: {}\n\n",
                        serde_json::json!({
                            "type": "delta",
                            "session": row,
                            "timestamp": &now_ts,
                        })
                    );
                    outbound.push(msg);
                }
                next_map.insert(row.session_id.clone(), serialized);
            }
        }

        for old_id in last_map.keys() {
            if !next_map.contains_key(old_id) {
                let msg = format!(
                    "data: {}\n\n",
                    serde_json::json!({
                        "type": "gone",
                        "session_id": old_id,
                        "timestamp": &now_ts,
                    })
                );
                outbound.push(msg);
            }
        }

        last_map = next_map;

        if let Some(dash) = dashboard {
            let msg = format!(
                "data: {}\n\n",
                serde_json::json!({
                    "type": "dashboard",
                    "dashboard": dash,
                    "timestamp": &now_ts,
                })
            );
            outbound.push(msg);
        }

        if outbound.is_empty() {
            if ticks.is_multiple_of(KEEPALIVE_PUSH_TICKS) {
                let ping = b": keepalive-ping\n\n";
                if stream.write_all(ping).await.is_err() || stream.flush().await.is_err() {
                    break;
                }
            }
            continue;
        }

        let mut write_failed = false;
        for msg in outbound {
            if stream.write_all(msg.as_bytes()).await.is_err() {
                write_failed = true;
                break;
            }
        }
        if write_failed || stream.flush().await.is_err() {
            break;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::capabilities::AuditStore;
    use crate::storage::models::AuditEventRecord;
    use crate::storage::sqlite_provider::SqliteStorageProvider;

    #[test]
    fn test_dual_envelope_keeps_legacy_fields_and_adds_standard_envelope() {
        let resp = dual_envelope(&serde_json::json!({"active_sessions": [], "count": 0, "ttl_secs": 60}));
        let v: serde_json::Value = serde_json::from_slice(&resp.body).expect("json");
        // 旧顶层字段保持不变（Web UI / 旧客户端零改动）
        assert_eq!(v["count"], 0);
        assert_eq!(v["ttl_secs"], 60);
        assert!(v["active_sessions"].is_array());
        // 标准信封
        assert_eq!(v["code"], 200);
        assert_eq!(v["message"], "success");
        assert!(v["timestamp"].is_string());
        assert_eq!(v["data"]["count"], 0);
        assert_eq!(v["data"]["ttl_secs"], 60);
        assert_eq!(v["deprecated_top_level_fields"], true);
    }

    #[test]
    fn test_audit_cursor_from_storage_and_tick_constants() {
        assert_eq!(DASHBOARD_PUSH_TICKS, 5);
        assert_eq!(KEEPALIVE_PUSH_TICKS, 15);

        let sq = SqliteStorageProvider::open_in_memory().expect("open_in_memory");
        assert_eq!(audit_cursor_from_storage(&sq), Some(None));

        sq.insert_audit_event(&AuditEventRecord {
            event_id: "sse-cur-1".to_string(),
            trace_id: "t1".to_string(),
            session_id: "s1".to_string(),
            domain: "IN_AGENT".to_string(),
            actor_kind: "cli_user".to_string(),
            actor_id: "u1".to_string(),
            source_channel: "cli".to_string(),
            category: "asset_op".to_string(),
            action: "read".to_string(),
            target_type: "file".to_string(),
            target_id: "a.rs".to_string(),
            concurrency_mode: None,
            outcome: "success".to_string(),
            before_after_delta: serde_json::json!({}),
            elapsed_us: 10,
            evidence_sha256: "0".repeat(64),
            created_at: "2026-12-27T11:00:00+00:00".to_string(),
        })
        .expect("insert audit");

        assert_eq!(
            audit_cursor_from_storage(&sq),
            Some(Some((
                "sse-cur-1".to_string(),
                "2026-12-27T11:00:00+00:00".to_string()
            )))
        );
    }
}
