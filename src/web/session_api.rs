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

/// Phase 89: SSE 每 N 个 tick 推送一次仪表盘（tick = 500ms，默认约 5s 一次）
const DASHBOARD_PUSH_TICKS: u64 = 10;
/// Phase 89: 仪表盘每个维度的榜单条数
const DASHBOARD_TOP_N: usize = 5;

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
    HttpResponse::json(StatusCode::OK, &report)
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
    HttpResponse::json(StatusCode::OK, &body)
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
    HttpResponse::json(StatusCode::OK, &report)
}

/// 兼容旧函数名
pub fn handle_sessions_statements(req: &HttpRequest, storage: &dyn StorageProvider) -> HttpResponse {
    handle_sessions_tool_stats(req, storage)
}

/// Phase 87: GET /api/v1/sessions/stream — 活跃会话 SSE 实时推送（500ms diff 增量）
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
        let events = fetch_window_events(st_init.as_ref(), ttl_secs);
        let rows = aggregate_session_rows(&events, ttl_secs, limit, unix_now_secs());
        let dashboard = build_session_dashboard_from_rows(&rows, &events, ttl_secs, top_n);
        (rows, dashboard)
    })
    .await;
    let (initial_rows, initial_dashboard) = match initial {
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

    let mut interval = tokio::time::interval(tokio::time::Duration::from_millis(500));
    // 跳过首次立即触发的 tick，避免刚发完 snapshot 又立即重查
    interval.tick().await;
    let mut ticks: u64 = 0;

    loop {
        interval.tick().await;
        ticks += 1;

        let want_dashboard = ticks.is_multiple_of(DASHBOARD_PUSH_TICKS);
        let st_poll = storage.clone();
        let polled = tokio::task::spawn_blocking(move || {
            let events = fetch_window_events(st_poll.as_ref(), ttl_secs);
            let rows = aggregate_session_rows(&events, ttl_secs, limit, unix_now_secs());
            let dashboard = if want_dashboard {
                Some(build_session_dashboard_from_rows(&rows, &events, ttl_secs, top_n))
            } else {
                None
            };
            (rows, dashboard)
        })
        .await;
        let (rows, dashboard) = match polled {
            Ok(v) => v,
            Err(_) => break,
        };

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
            if ticks.is_multiple_of(30) {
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
