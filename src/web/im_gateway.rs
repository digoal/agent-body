//! RFC 38 Wave 2: Core 厂商无关的 IM 双向审批网关 HTTP 控制面与指标。
//!
//! - 复用 `ext_workforce_hr_adapter::im_gateway` 的三渠道卡片编解码与 HMAC 验签。
//! - 复用 `crate::mesh::federation::global_replay_cache()` 实现防重放。
//! - 复用 `crate::body::approval::decide_approval` 实现 SoD 自审阻断与审计落盘。

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use ext_workforce_hr_adapter::im_cards::sign_dingtalk_webhook;
use ext_workforce_hr_adapter::im_gateway::{
    render_approval_dispatch_payload, render_callback_ack_card, verify_and_parse_callback,
    ApprovalCardSummary, CallbackOutcome, CallbackVerifyError, GatewayChannel,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::body::approval::{decide_approval, list_pending_approvals, ApprovalRequestStatus};
use crate::config::ImGatewayConfig;
use crate::mesh::federation::global_replay_cache;
use crate::storage::StorageProvider;
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, StatusCode};
use crate::web::oidc::{RbacRole, VerifiedPrincipal};

const DISPATCH_CHANNELS: [&str; 3] = ["feishu", "dingtalk", "slack"];
const DISPATCH_OUTCOMES: [&str; 4] = ["ok", "error", "invalid_url", "disabled"];
const CALLBACK_RESULTS: [&str; 9] = [
    "approved",
    "rejected",
    "challenge",
    "unauthorized",
    "replay",
    "forbidden",
    "sod_blocked",
    "bad_request",
    "error",
];

macro_rules! zero_arr {
    ($n:expr) => {
        [const { AtomicU64::new(0) }; $n]
    };
}

static IM_DISPATCH_COUNTERS: [[AtomicU64; 4]; 3] = [zero_arr!(4), zero_arr!(4), zero_arr!(4)];
static IM_CALLBACK_COUNTERS: [[AtomicU64; 9]; 3] = [zero_arr!(9), zero_arr!(9), zero_arr!(9)];

fn channel_idx(channel: &str) -> usize {
    match channel {
        "feishu" => 0,
        "dingtalk" => 1,
        "slack" => 2,
        _ => 0,
    }
}

fn dispatch_outcome_idx(outcome: &str) -> usize {
    match outcome {
        "ok" => 0,
        "error" => 1,
        "invalid_url" => 2,
        "disabled" => 3,
        _ => 1,
    }
}

fn callback_result_idx(result: &str) -> usize {
    match result {
        "approved" => 0,
        "rejected" => 1,
        "challenge" => 2,
        "unauthorized" => 3,
        "replay" => 4,
        "forbidden" => 5,
        "sod_blocked" => 6,
        "bad_request" => 7,
        _ => 8,
    }
}

pub fn record_im_dispatch_metric(channel: &str, outcome: &str) {
    IM_DISPATCH_COUNTERS[channel_idx(channel)][dispatch_outcome_idx(outcome)]
        .fetch_add(1, Ordering::Relaxed);
}

pub fn record_im_callback_metric(channel: &str, result: &str) {
    IM_CALLBACK_COUNTERS[channel_idx(channel)][callback_result_idx(result)]
        .fetch_add(1, Ordering::Relaxed);
}

pub fn im_gateway_dispatch_metrics_snapshot() -> Vec<(&'static str, &'static str, u64)> {
    let mut out = Vec::new();
    for (ci, ch) in DISPATCH_CHANNELS.iter().enumerate() {
        for (oi, oc) in DISPATCH_OUTCOMES.iter().enumerate() {
            let count = IM_DISPATCH_COUNTERS[ci][oi].load(Ordering::Relaxed);
            if count > 0 {
                out.push((*ch, *oc, count));
            }
        }
    }
    out
}

pub fn im_callback_metrics_snapshot() -> Vec<(&'static str, &'static str, u64)> {
    let mut out = Vec::new();
    for (ci, ch) in DISPATCH_CHANNELS.iter().enumerate() {
        for (ri, res) in CALLBACK_RESULTS.iter().enumerate() {
            let count = IM_CALLBACK_COUNTERS[ci][ri].load(Ordering::Relaxed);
            if count > 0 {
                out.push((*ch, *res, count));
            }
        }
    }
    out
}

/// 解析 `/api/v1/connectors/im/callback/{feishu|dingtalk|slack}`。
pub fn channel_from_callback_path(path: &str) -> Option<GatewayChannel> {
    let suffix = path.strip_prefix("/api/v1/connectors/im/callback/")?;
    match suffix {
        "feishu" | "lark" => Some(GatewayChannel::Feishu),
        "dingtalk" | "ding" => Some(GatewayChannel::DingTalk),
        "slack" => Some(GatewayChannel::Slack),
        _ => None,
    }
}

pub fn is_im_callback_path(path: &str) -> bool {
    channel_from_callback_path(path).is_some()
}

/// 严格校验出站 webhook URL：仅允许 `http://` / `https://`，拒绝 CRLF 与空 host。
pub fn validate_webhook_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("webhook URL is empty".to_string());
    }
    if trimmed.contains('\r') || trimmed.contains('\n') {
        return Err("webhook URL must not contain CR/LF characters".to_string());
    }
    let rest = if let Some(r) = trimmed.strip_prefix("https://") {
        r
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        r
    } else {
        return Err("webhook URL must start with http:// or https://".to_string());
    };
    let host_part = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host_part.is_empty() {
        return Err("webhook URL must contain a non-empty host".to_string());
    }
    Ok(trimmed.to_string())
}

fn read_secret_env(env_name: &str) -> Option<String> {
    let key = env_name.trim();
    if key.is_empty() {
        return None;
    }
    std::env::var(key).ok().filter(|v| !v.trim().is_empty())
}

fn channel_webhook_and_secret(cfg: &ImGatewayConfig, channel: GatewayChannel) -> (&str, &str) {
    match channel {
        GatewayChannel::Feishu => (&cfg.feishu_webhook_url, &cfg.feishu_secret_env),
        GatewayChannel::DingTalk => (&cfg.dingtalk_webhook_url, &cfg.dingtalk_secret_env),
        GatewayChannel::Slack => (&cfg.slack_webhook_url, &cfg.slack_signing_secret_env),
    }
}

/// 出站派发审批卡片至指定 IM 渠道（5xx 自动重试一次；绝不泄漏明文密钥）。
pub async fn dispatch_approval_to_channel(
    cfg: &ImGatewayConfig,
    channel: GatewayChannel,
    summary: &ApprovalCardSummary,
    webhook_override: Option<&str>,
) -> Result<Value, String> {
    let (cfg_url, secret_env) = channel_webhook_and_secret(cfg, channel);
    let target_url = webhook_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(cfg_url);

    let validated_url = match validate_webhook_url(target_url) {
        Ok(u) => u,
        Err(e) => {
            record_im_dispatch_metric(channel.as_str(), "invalid_url");
            return Err(e);
        }
    };

    let secret_opt = read_secret_env(secret_env);
    let now_ms = Utc::now().timestamp_millis();
    let payload = render_approval_dispatch_payload(channel, summary, secret_opt.as_deref(), now_ms);

    let final_url = if channel == GatewayChannel::DingTalk {
        if let Some(sec) = secret_opt.as_deref() {
            let sign = sign_dingtalk_webhook(now_ms, sec);
            let sep = if validated_url.contains('?') { '&' } else { '?' };
            format!(
                "{validated_url}{sep}timestamp={now_ms}&sign={}",
                urlencoding::encode(&sign)
            )
        } else {
            validated_url
        }
    } else {
        validated_url
    };

    let timeout_ms = cfg.dispatch_timeout_ms.max(100);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(timeout_ms))
        .build()
        .map_err(|e| {
            record_im_dispatch_metric(channel.as_str(), "error");
            format!("failed to build HTTP client: {e}")
        })?;

    let mut last_status = 0u16;
    let mut last_err = String::new();
    for attempt in 1..=2u8 {
        match client.post(&final_url).json(&payload).send().await {
            Ok(resp) => {
                let code = resp.status().as_u16();
                last_status = code;
                if resp.status().is_success() {
                    record_im_dispatch_metric(channel.as_str(), "ok");
                    return Ok(json!({
                        "ok": true,
                        "channel": channel.as_str(),
                        "approval_id": summary.approval_id,
                        "status_code": code,
                        "attempts": attempt,
                        "card_sent": true,
                    }));
                }
                last_err = format!("webhook returned HTTP {code}");
                if !resp.status().is_server_error() || attempt == 2 {
                    break;
                }
            }
            Err(e) => {
                last_err = format!("webhook transport error: {e}");
                break;
            }
        }
    }

    record_im_dispatch_metric(channel.as_str(), "error");
    Err(if last_status > 0 {
        format!("{last_err} (status={last_status})")
    } else {
        last_err
    })
}

/// 同步构建待审批卡片摘要并派发（供 CLI 子命令调用）。
pub fn build_approval_card_summary(
    storage: &dyn StorageProvider,
    cfg: &ImGatewayConfig,
    channel: GatewayChannel,
    approval_id: &str,
) -> Result<ApprovalCardSummary, String> {
    let found = list_pending_approvals(storage)
        .into_iter()
        .find(|r| r.request_id == approval_id)
        .ok_or_else(|| format!("pending approval request not found: {approval_id}"))?;
    let base = cfg.callback_base_url.trim_end_matches('/');
    let callback_url = format!("{base}/api/v1/connectors/im/callback/{}", channel.as_str());
    Ok(ApprovalCardSummary {
        approval_id: found.request_id,
        title: format!("Agent Body 审批请求: {}", found.action),
        action: found.action,
        risk_tier: "L2_SUPERVISED".to_string(),
        requested_by: found.requested_by,
        summary: if found.reason.trim().is_empty() {
            "请确认是否放行该受控动作".to_string()
        } else {
            found.reason
        },
        callback_url,
        created_at_ms: Utc::now().timestamp_millis(),
    })
}

#[derive(Debug, Deserialize)]
struct DispatchRequestBody {
    approval_id: String,
    channel: String,
    #[serde(default)]
    webhook_url: Option<String>,
}

/// `POST /api/v1/connectors/im/dispatch`（异步 handler，避免阻塞 Tokio runtime）。
pub async fn handle_im_dispatch_http(
    req: &HttpRequest,
    storage: Arc<dyn StorageProvider>,
    cfg: &ImGatewayConfig,
    verified_principal: Option<&VerifiedPrincipal>,
) -> HttpResponse {
    if let Some(principal) = verified_principal {
        if !principal.role.has_at_least(RbacRole::Operator) {
            return WebResponse::error(
                StatusCode::FORBIDDEN,
                "Forbidden: IM dispatch requires operator role or higher",
            );
        }
    }
    let body: DispatchRequestBody = match req.json() {
        Ok(b) => b,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}")),
    };
    let channel = match GatewayChannel::parse(&body.channel) {
        Ok(c) => c,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    };
    if !cfg.enabled {
        record_im_dispatch_metric(channel.as_str(), "disabled");
        return WebResponse::error(
            StatusCode(503, "Service Unavailable"),
            "IM approval gateway is disabled",
        );
    }
    let summary = match build_approval_card_summary(storage.as_ref(), cfg, channel, &body.approval_id) {
        Ok(s) => s,
        Err(e) => return WebResponse::error(StatusCode::NOT_FOUND, &e),
    };
    match dispatch_approval_to_channel(cfg, channel, &summary, body.webhook_url.as_deref()).await {
        Ok(result) => WebResponse::success(result),
        Err(e) if e.contains("webhook URL") => WebResponse::error(StatusCode::BAD_REQUEST, &e),
        Err(e) => HttpResponse::json(
            StatusCode(502, "Bad Gateway"),
            &json!({ "code": 502, "error": "Bad Gateway", "message": e }),
        ),
    }
}

/// `POST /api/v1/connectors/im/callback/{feishu|dingtalk|slack}`（豁免静态 Bearer Auth，强制平台验签）。
pub fn handle_im_callback(
    req: &HttpRequest,
    storage: &dyn StorageProvider,
    cfg: &ImGatewayConfig,
    channel: GatewayChannel,
) -> HttpResponse {
    if !cfg.enabled {
        record_im_callback_metric(channel.as_str(), "error");
        return WebResponse::error(
            StatusCode(503, "Service Unavailable"),
            "IM approval gateway is disabled",
        );
    }

    let (_, secret_env) = channel_webhook_and_secret(cfg, channel);
    let Some(secret) = read_secret_env(secret_env) else {
        record_im_callback_metric(channel.as_str(), "unauthorized");
        return WebResponse::error(
            StatusCode::UNAUTHORIZED,
            &format!("{} callback signing secret env is not set", channel.as_str()),
        );
    };

    let headers: BTreeMap<String, String> = req
        .headers
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let now_secs = Utc::now().timestamp();

    let outcome = match verify_and_parse_callback(
        channel,
        &headers,
        &req.body,
        &secret,
        cfg.max_skew_secs,
        now_secs,
    ) {
        Ok(o) => o,
        Err(CallbackVerifyError::Unauthorized(msg)) => {
            record_im_callback_metric(channel.as_str(), "unauthorized");
            return WebResponse::error(StatusCode::UNAUTHORIZED, &msg);
        }
        Err(CallbackVerifyError::BadRequest(msg)) => {
            record_im_callback_metric(channel.as_str(), "bad_request");
            return WebResponse::error(StatusCode::BAD_REQUEST, &msg);
        }
    };

    let decision = match outcome {
        CallbackOutcome::Challenge(challenge) => {
            record_im_callback_metric(channel.as_str(), "challenge");
            return HttpResponse::json(StatusCode::OK, &json!({ "challenge": challenge }));
        }
        CallbackOutcome::Decision(dec) => dec,
    };

    // 审批人白名单校验（必须在防重放缓存写入之前，避免未授权成员点击污染 replay cache）
    if !cfg.approver_allowlist.is_empty() {
        let allowed = cfg
            .approver_allowlist
            .iter()
            .any(|a| a.trim().eq_ignore_ascii_case(decision.actor_id.trim()));
        if !allowed {
            record_im_callback_metric(channel.as_str(), "forbidden");
            return WebResponse::error(
                StatusCode::FORBIDDEN,
                "Forbidden: callback actor is not in approver_allowlist",
            );
        }
    }

    // 防重放校验（复用 federation::global_replay_cache）
    let replay_key = format!("im:{}:{}", channel.as_str(), decision.event_id);
    let expires_at = now_secs.saturating_add(cfg.max_skew_secs.max(60) as i64);
    if global_replay_cache()
        .check_and_record(&replay_key, expires_at, now_secs)
        .is_err()
    {
        record_im_callback_metric(channel.as_str(), "replay");
        return HttpResponse::json(
            StatusCode(409, "Conflict"),
            &json!({ "code": 409, "error": "Conflict", "message": "Duplicate or replayed callback event" }),
        );
    }

    let status = if decision.decision == "approve" {
        ApprovalRequestStatus::Approved
    } else {
        ApprovalRequestStatus::Rejected
    };

    match decide_approval(
        storage,
        &decision.approval_id,
        status,
        &decision.actor_id,
        decision.reason.as_deref(),
    ) {
        Ok(_updated) => {
            let metric_res = if decision.decision == "approve" {
                "approved"
            } else {
                "rejected"
            };
            record_im_callback_metric(channel.as_str(), metric_res);
            let status_text = if decision.decision == "approve" {
                "Approved via IM gateway"
            } else {
                "Rejected via IM gateway"
            };
            let ack = render_callback_ack_card(
                channel,
                &decision.approval_id,
                &decision.decision,
                &decision.actor_id,
                status_text,
            );
            HttpResponse::json(StatusCode::OK, &ack)
        }
        Err(e) => {
            let msg = e.to_string();
            if msg.contains("SoD") || msg.contains("职责分离") {
                record_im_callback_metric(channel.as_str(), "sod_blocked");
                WebResponse::error(StatusCode::FORBIDDEN, &msg)
            } else {
                record_im_callback_metric(channel.as_str(), "error");
                WebResponse::error(StatusCode::BAD_REQUEST, &msg)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webhook_url_validator_rejects_crlf_and_bad_schemes() {
        assert!(validate_webhook_url("https://open.feishu.cn/open-apis/bot/v2/hook/abc").is_ok());
        assert!(validate_webhook_url("http://127.0.0.1:9000/hook").is_ok());
        assert!(validate_webhook_url("ftp://example.com/hook").is_err());
        assert!(validate_webhook_url("javascript:alert(1)").is_err());
        assert!(validate_webhook_url("https://example.com/hook\r\nX-Injected: 1").is_err());
        assert!(validate_webhook_url("https://example.com/hook\nfoo").is_err());
        assert!(validate_webhook_url("https://").is_err());
    }

    #[test]
    fn callback_path_parsing() {
        assert_eq!(
            channel_from_callback_path("/api/v1/connectors/im/callback/feishu"),
            Some(GatewayChannel::Feishu)
        );
        assert_eq!(
            channel_from_callback_path("/api/v1/connectors/im/callback/dingtalk"),
            Some(GatewayChannel::DingTalk)
        );
        assert_eq!(
            channel_from_callback_path("/api/v1/connectors/im/callback/slack"),
            Some(GatewayChannel::Slack)
        );
        assert_eq!(
            channel_from_callback_path("/api/v1/connectors/im/callback/unknown"),
            None
        );
    }
}
