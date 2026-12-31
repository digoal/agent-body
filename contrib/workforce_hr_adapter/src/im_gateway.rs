//! RFC 38 Wave 2: 飞书 / 钉钉 / Slack 双向审批网关协议编解码与验签器。
//!
//! - 零新增外部 Cargo crate，完全复用 `im_cards` 中的纯 Rust RFC 2104 HMAC-SHA256 与 Base64。
//! - 所有密钥仅在签名/验签瞬间使用，绝不写入卡片 JSON、ack 响应或日志。

use std::collections::BTreeMap;
use std::fmt;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::im_cards::{
    constant_time_eq, hmac_sha256, sign_dingtalk_webhook, sign_feishu_webhook,
    verify_dingtalk_signature, verify_feishu_signature,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GatewayChannel {
    Feishu,
    DingTalk,
    Slack,
}

impl GatewayChannel {
    pub fn parse(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "feishu" | "lark" => Ok(Self::Feishu),
            "dingtalk" | "ding" => Ok(Self::DingTalk),
            "slack" => Ok(Self::Slack),
            other => bail!("不支持的 IM 审批渠道 '{}'（可选: feishu | dingtalk | slack）", other),
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Feishu => "feishu",
            Self::DingTalk => "dingtalk",
            Self::Slack => "slack",
        }
    }
}

/// 审批卡片摘要（严禁包含明文密钥）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalCardSummary {
    pub approval_id: String,
    pub title: String,
    pub action: String,
    pub risk_tier: String,
    pub requested_by: String,
    pub summary: String,
    pub callback_url: String,
    pub created_at_ms: i64,
}

/// 验签通过后的标准化审批回调裁决。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VerifiedCallbackDecision {
    pub approval_id: String,
    /// 标准化取值：`"approve"` 或 `"reject"`
    pub decision: String,
    pub actor_id: String,
    pub event_id: String,
    pub timestamp_secs: i64,
    pub reason: Option<String>,
}

/// 回调验签与解析结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallbackOutcome {
    /// 飞书 `url_verification` 握手挑战回显
    Challenge(String),
    /// 已验签的审批动作
    Decision(VerifiedCallbackDecision),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallbackVerifyError {
    Unauthorized(String),
    BadRequest(String),
}

impl fmt::Display for CallbackVerifyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unauthorized(msg) => write!(f, "unauthorized: {msg}"),
            Self::BadRequest(msg) => write!(f, "bad request: {msg}"),
        }
    }
}

impl std::error::Error for CallbackVerifyError {}

/// 纯 Rust 小写十六进制编码。
pub fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// 飞书回调体 HMAC-SHA256 签名：`HMAC-SHA256(secret, "{timestamp}:{nonce}:{raw_body}")`（小写 hex）。
pub fn sign_feishu_callback(timestamp_secs: i64, nonce: &str, secret: &str, raw_body: &[u8]) -> String {
    let mut msg = Vec::with_capacity(32 + nonce.len() + raw_body.len());
    msg.extend_from_slice(timestamp_secs.to_string().as_bytes());
    msg.push(b':');
    msg.extend_from_slice(nonce.as_bytes());
    msg.push(b':');
    msg.extend_from_slice(raw_body);
    hex_encode(&hmac_sha256(secret.as_bytes(), &msg))
}

/// Slack 请求 HMAC-SHA256 签名：`v0=` + hex(`HMAC-SHA256(secret, "v0:{timestamp}:{raw_body}")`)。
pub fn sign_slack_request(timestamp_secs: i64, raw_body: &[u8], signing_secret: &str) -> String {
    let mut msg = Vec::with_capacity(24 + raw_body.len());
    msg.extend_from_slice(b"v0:");
    msg.extend_from_slice(timestamp_secs.to_string().as_bytes());
    msg.push(b':');
    msg.extend_from_slice(raw_body);
    format!("v0={}", hex_encode(&hmac_sha256(signing_secret.as_bytes(), &msg)))
}

/// 渲染三渠道出站审批卡片载荷（若提供 secret 仅写入签名摘要，绝不写入明文 secret）。
pub fn render_approval_dispatch_payload(
    channel: GatewayChannel,
    summary: &ApprovalCardSummary,
    secret_opt: Option<&str>,
    now_ms: i64,
) -> Value {
    let sec = secret_opt.map(str::trim).filter(|s| !s.is_empty());
    let detail_md = format!(
        "**审批单**: `{}`\n**动作**: `{}`\n**风险等级**: `{}`\n**申请人**: `{}`\n**摘要**: {}",
        summary.approval_id,
        summary.action,
        summary.risk_tier,
        summary.requested_by,
        summary.summary
    );

    match channel {
        GatewayChannel::Feishu => {
            let mut payload = json!({
                "msg_type": "interactive",
                "card": {
                    "header": {
                        "template": if summary.risk_tier.eq_ignore_ascii_case("high")
                            || summary.risk_tier.eq_ignore_ascii_case("critical") {
                            "red"
                        } else {
                            "blue"
                        },
                        "title": { "tag": "plain_text", "content": summary.title }
                    },
                    "elements": [
                        { "tag": "div", "text": { "tag": "lark_md", "content": detail_md } },
                        {
                            "tag": "action",
                            "actions": [
                                {
                                    "tag": "button",
                                    "type": "primary",
                                    "text": { "tag": "plain_text", "content": "批准" },
                                    "value": { "approval_id": summary.approval_id, "decision": "approve" }
                                },
                                {
                                    "tag": "button",
                                    "type": "danger",
                                    "text": { "tag": "plain_text", "content": "拒绝" },
                                    "value": { "approval_id": summary.approval_id, "decision": "reject" }
                                }
                            ]
                        },
                        {
                            "tag": "note",
                            "elements": [{
                                "tag": "plain_text",
                                "content": format!("callback: {} | created_at_ms: {}", summary.callback_url, summary.created_at_ms)
                            }]
                        }
                    ]
                }
            });
            if let Some(secret) = sec {
                let ts_secs = now_ms / 1000;
                if let Some(obj) = payload.as_object_mut() {
                    obj.insert("timestamp".to_string(), json!(ts_secs.to_string()));
                    obj.insert("sign".to_string(), json!(sign_feishu_webhook(ts_secs, secret)));
                }
            }
            payload
        }
        GatewayChannel::DingTalk => {
            let signed_query = sec
                .map(|secret| {
                    json!({
                        "timestamp": now_ms,
                        "sign": sign_dingtalk_webhook(now_ms, secret),
                    })
                })
                .unwrap_or(Value::Null);
            let sep = if summary.callback_url.contains('?') { "&" } else { "?" };
            json!({
                "msgtype": "actionCard",
                "actionCard": {
                    "title": summary.title,
                    "text": format!("### {}\n\n{}", summary.title, detail_md),
                    "btnOrientation": "1",
                    "btns": [
                        {
                            "title": "批准",
                            "actionURL": format!("{}{}approval_id={}&decision=approve", summary.callback_url, sep, summary.approval_id)
                        },
                        {
                            "title": "拒绝",
                            "actionURL": format!("{}{}approval_id={}&decision=reject", summary.callback_url, sep, summary.approval_id)
                        }
                    ]
                },
                "signed_query": signed_query,
            })
        }
        GatewayChannel::Slack => {
            json!({
                "text": format!("[{}] {}", summary.risk_tier, summary.title),
                "blocks": [
                    {
                        "type": "header",
                        "text": { "type": "plain_text", "text": summary.title }
                    },
                    {
                        "type": "section",
                        "text": { "type": "mrkdwn", "text": detail_md }
                    },
                    {
                        "type": "actions",
                        "block_id": format!("approval_{}", summary.approval_id),
                        "elements": [
                            {
                                "type": "button",
                                "style": "primary",
                                "action_id": "approve_approval",
                                "text": { "type": "plain_text", "text": "Approve" },
                                "value": summary.approval_id
                            },
                            {
                                "type": "button",
                                "style": "danger",
                                "action_id": "reject_approval",
                                "text": { "type": "plain_text", "text": "Reject" },
                                "value": summary.approval_id
                            }
                        ]
                    }
                ]
            })
        }
    }
}

/// 渲染三渠道回调 ACK 响应载荷（绝不包含明文 secret）。
pub fn render_callback_ack_card(
    channel: GatewayChannel,
    approval_id: &str,
    decision: &str,
    actor: &str,
    status_text: &str,
) -> Value {
    match channel {
        GatewayChannel::Feishu => json!({
            "toast": {
                "type": if decision == "approve" { "success" } else { "info" },
                "content": status_text
            },
            "card": {
                "header": {
                    "template": if decision == "approve" { "green" } else { "grey" },
                    "title": { "tag": "plain_text", "content": format!("审批已处理: {approval_id}") }
                },
                "elements": [{
                    "tag": "div",
                    "text": {
                        "tag": "lark_md",
                        "content": format!("**裁决**: `{decision}`\n**审批人**: `{actor}`\n**状态**: {status_text}")
                    }
                }]
            }
        }),
        GatewayChannel::DingTalk => json!({
            "ok": true,
            "channel": "dingtalk",
            "approval_id": approval_id,
            "decision": decision,
            "actor": actor,
            "status_text": status_text,
        }),
        GatewayChannel::Slack => json!({
            "response_type": "in_channel",
            "replace_original": true,
            "text": status_text,
            "blocks": [{
                "type": "section",
                "text": {
                    "type": "mrkdwn",
                    "text": format!("*Approval `{approval_id}`*\n• Decision: `{decision}`\n• Actor: `{actor}`\n• Status: {status_text}")
                }
            }]
        }),
    }
}

fn header_get<'a>(headers: &'a BTreeMap<String, String>, name: &str) -> Option<&'a str> {
    let target = name.to_ascii_lowercase();
    headers
        .iter()
        .find(|(k, _)| k.to_ascii_lowercase() == target)
        .map(|(_, v)| v.trim())
        .filter(|v| !v.is_empty())
}

fn check_timestamp_skew(ts_secs: i64, max_skew_secs: u64, now_secs: i64) -> Result<(), CallbackVerifyError> {
    let diff = (now_secs - ts_secs).unsigned_abs();
    if diff > max_skew_secs {
        return Err(CallbackVerifyError::Unauthorized(format!(
            "timestamp outside allowed skew window ({diff}s > {max_skew_secs}s)"
        )));
    }
    Ok(())
}

fn normalize_decision(raw: &str) -> Result<String, CallbackVerifyError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "approve" | "approved" | "approve_approval" => Ok("approve".to_string()),
        "reject" | "rejected" | "reject_approval" | "deny" => Ok("reject".to_string()),
        other => Err(CallbackVerifyError::BadRequest(format!(
            "unsupported approval decision: '{other}'"
        ))),
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hi = hex_val(bytes[i + 1]);
                let lo = hex_val(bytes[i + 2]);
                if let (Some(h), Some(l)) = (hi, lo) {
                    out.push((h << 4) | l);
                    i += 3;
                } else {
                    out.push(bytes[i]);
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn extract_slack_json(headers: &BTreeMap<String, String>, raw_body: &[u8]) -> Result<Value, CallbackVerifyError> {
    let body_str = std::str::from_utf8(raw_body)
        .map_err(|_| CallbackVerifyError::BadRequest("invalid UTF-8 callback body".to_string()))?;
    let ct = header_get(headers, "content-type")
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_form = ct.contains("application/x-www-form-urlencoded")
        || body_str.trim_start().starts_with("payload=");
    if is_form {
        let payload_encoded = body_str
            .split('&')
            .find_map(|pair| pair.strip_prefix("payload="))
            .ok_or_else(|| CallbackVerifyError::BadRequest("missing 'payload' form field".to_string()))?;
        let decoded = percent_decode(payload_encoded);
        serde_json::from_str(&decoded)
            .map_err(|e| CallbackVerifyError::BadRequest(format!("invalid slack form payload JSON: {e}")))
    } else {
        serde_json::from_str(body_str)
            .map_err(|e| CallbackVerifyError::BadRequest(format!("invalid slack JSON body: {e}")))
    }
}

/// 统一验签并解析三渠道 IM 回调请求（Fail-Closed：签名缺失/错误或时间戳超窗一律返回 Unauthorized）。
pub fn verify_and_parse_callback(
    channel: GatewayChannel,
    headers: &BTreeMap<String, String>,
    raw_body: &[u8],
    secret: &str,
    max_skew_secs: u64,
    now_secs: i64,
) -> Result<CallbackOutcome, CallbackVerifyError> {
    if secret.trim().is_empty() {
        return Err(CallbackVerifyError::Unauthorized(format!(
            "{} callback secret is not configured",
            channel.as_str()
        )));
    }

    match channel {
        GatewayChannel::Feishu => {
            let val: Value = serde_json::from_slice(raw_body).map_err(|e| {
                CallbackVerifyError::BadRequest(format!("invalid feishu JSON body: {e}"))
            })?;
            let sig_opt = header_get(headers, "x-lark-signature")
                .or_else(|| header_get(headers, "x-feishu-signature"))
                .or_else(|| val.get("sign").and_then(Value::as_str));

            if val.get("type").and_then(Value::as_str) == Some("url_verification") {
                if let Some(sig) = sig_opt {
                    let ts_str = header_get(headers, "x-lark-request-timestamp")
                        .or_else(|| header_get(headers, "x-feishu-timestamp"))
                        .or_else(|| val.get("timestamp").and_then(Value::as_str))
                        .ok_or_else(|| CallbackVerifyError::Unauthorized("missing feishu timestamp".to_string()))?;
                    let ts_secs: i64 = ts_str.parse().map_err(|_| {
                        CallbackVerifyError::Unauthorized("invalid feishu timestamp".to_string())
                    })?;
                    check_timestamp_skew(ts_secs, max_skew_secs, now_secs)?;
                    let nonce = header_get(headers, "x-lark-request-nonce").unwrap_or("");
                    let body_sig = sign_feishu_callback(ts_secs, nonce, secret, raw_body);
                    let valid = constant_time_eq(body_sig.as_bytes(), sig.as_bytes())
                        || verify_feishu_signature(ts_secs, secret, sig);
                    if !valid {
                        return Err(CallbackVerifyError::Unauthorized("invalid feishu signature".to_string()));
                    }
                }
                let challenge = val
                    .get("challenge")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| CallbackVerifyError::BadRequest("missing url_verification challenge".to_string()))?;
                return Ok(CallbackOutcome::Challenge(challenge.to_string()));
            }

            let ts_str = header_get(headers, "x-lark-request-timestamp")
                .or_else(|| header_get(headers, "x-feishu-timestamp"))
                .or_else(|| val.get("timestamp").and_then(Value::as_str))
                .ok_or_else(|| CallbackVerifyError::Unauthorized("missing feishu timestamp".to_string()))?;
            let ts_secs: i64 = ts_str
                .parse()
                .map_err(|_| CallbackVerifyError::Unauthorized("invalid feishu timestamp".to_string()))?;
            check_timestamp_skew(ts_secs, max_skew_secs, now_secs)?;
            let sig = sig_opt.ok_or_else(|| {
                CallbackVerifyError::Unauthorized("missing feishu signature".to_string())
            })?;
            let nonce = header_get(headers, "x-lark-request-nonce").unwrap_or("");
            let body_sig = sign_feishu_callback(ts_secs, nonce, secret, raw_body);
            if !constant_time_eq(body_sig.as_bytes(), sig.as_bytes())
                && !verify_feishu_signature(ts_secs, secret, sig)
            {
                return Err(CallbackVerifyError::Unauthorized(
                    "invalid feishu signature".to_string(),
                ));
            }

            let action_val = val.get("action").and_then(|a| a.get("value"));
            let approval_id = action_val
                .and_then(|v| v.get("approval_id"))
                .or_else(|| val.get("approval_id"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| CallbackVerifyError::BadRequest("missing approval_id".to_string()))?;
            let raw_decision = action_val
                .and_then(|v| v.get("decision"))
                .or_else(|| val.get("decision"))
                .and_then(Value::as_str)
                .ok_or_else(|| CallbackVerifyError::BadRequest("missing decision".to_string()))?;
            let actor_id = val
                .get("operator")
                .and_then(|o| o.get("open_id").or_else(|| o.get("user_id")))
                .or_else(|| val.get("actor_id"))
                .or_else(|| val.get("open_id"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| CallbackVerifyError::BadRequest("missing actor_id".to_string()))?;
            let event_id = val
                .get("event_id")
                .or_else(|| val.get("header").and_then(|h| h.get("event_id")))
                .or_else(|| val.get("token"))
                .and_then(Value::as_str)
                .or_else(|| header_get(headers, "x-lark-request-nonce"))
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(approval_id);
            let reason = val
                .get("reason")
                .or_else(|| val.get("note"))
                .and_then(Value::as_str)
                .map(str::to_string);

            Ok(CallbackOutcome::Decision(VerifiedCallbackDecision {
                approval_id: approval_id.trim().to_string(),
                decision: normalize_decision(raw_decision)?,
                actor_id: actor_id.trim().to_string(),
                event_id: event_id.trim().to_string(),
                timestamp_secs: ts_secs,
                reason,
            }))
        }
        GatewayChannel::DingTalk => {
            let val: Value = serde_json::from_slice(raw_body).map_err(|e| {
                CallbackVerifyError::BadRequest(format!("invalid dingtalk JSON body: {e}"))
            })?;
            let ts_raw = header_get(headers, "timestamp")
                .or_else(|| header_get(headers, "x-dingtalk-timestamp"))
                .or_else(|| val.get("timestamp").and_then(Value::as_str))
                .map(str::to_string)
                .or_else(|| val.get("timestamp").and_then(Value::as_i64).map(|n| n.to_string()))
                .ok_or_else(|| CallbackVerifyError::Unauthorized("missing dingtalk timestamp".to_string()))?;
            let ts_num: i64 = ts_raw
                .parse()
                .map_err(|_| CallbackVerifyError::Unauthorized("invalid dingtalk timestamp".to_string()))?;
            let ts_secs = if ts_num > 1_000_000_000_000 { ts_num / 1000 } else { ts_num };
            check_timestamp_skew(ts_secs, max_skew_secs, now_secs)?;
            let sign = header_get(headers, "sign")
                .or_else(|| header_get(headers, "x-dingtalk-sign"))
                .or_else(|| val.get("sign").and_then(Value::as_str))
                .ok_or_else(|| CallbackVerifyError::Unauthorized("missing dingtalk sign".to_string()))?;
            if !verify_dingtalk_signature(ts_num, secret, sign) {
                return Err(CallbackVerifyError::Unauthorized(
                    "invalid dingtalk signature".to_string(),
                ));
            }

            let approval_id = val
                .get("approval_id")
                .or_else(|| val.get("value").and_then(|v| v.get("approval_id")))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| CallbackVerifyError::BadRequest("missing approval_id".to_string()))?;
            let raw_decision = val
                .get("decision")
                .or_else(|| val.get("value").and_then(|v| v.get("decision")))
                .and_then(Value::as_str)
                .ok_or_else(|| CallbackVerifyError::BadRequest("missing decision".to_string()))?;
            let actor_id = val
                .get("actor_id")
                .or_else(|| val.get("senderStaffId"))
                .or_else(|| val.get("senderId"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| CallbackVerifyError::BadRequest("missing actor_id".to_string()))?;
            let event_id = val
                .get("event_id")
                .or_else(|| val.get("msgId"))
                .or_else(|| val.get("nonce"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(approval_id);
            let reason = val
                .get("reason")
                .or_else(|| val.get("note"))
                .and_then(Value::as_str)
                .map(str::to_string);

            Ok(CallbackOutcome::Decision(VerifiedCallbackDecision {
                approval_id: approval_id.trim().to_string(),
                decision: normalize_decision(raw_decision)?,
                actor_id: actor_id.trim().to_string(),
                event_id: event_id.trim().to_string(),
                timestamp_secs: ts_secs,
                reason,
            }))
        }
        GatewayChannel::Slack => {
            let ts_str = header_get(headers, "x-slack-request-timestamp")
                .ok_or_else(|| CallbackVerifyError::Unauthorized("missing X-Slack-Request-Timestamp".to_string()))?;
            let ts_secs: i64 = ts_str.parse().map_err(|_| {
                CallbackVerifyError::Unauthorized("invalid X-Slack-Request-Timestamp".to_string())
            })?;
            check_timestamp_skew(ts_secs, max_skew_secs, now_secs)?;
            let sig = header_get(headers, "x-slack-signature")
                .ok_or_else(|| CallbackVerifyError::Unauthorized("missing X-Slack-Signature".to_string()))?;
            let expected = sign_slack_request(ts_secs, raw_body, secret);
            if !constant_time_eq(expected.as_bytes(), sig.as_bytes()) {
                return Err(CallbackVerifyError::Unauthorized(
                    "invalid X-Slack-Signature".to_string(),
                ));
            }

            let val = extract_slack_json(headers, raw_body)?;
            let first_action = val
                .get("actions")
                .and_then(Value::as_array)
                .and_then(|arr| arr.first());
            let approval_id = first_action
                .and_then(|a| a.get("value"))
                .or_else(|| val.get("approval_id"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| CallbackVerifyError::BadRequest("missing approval_id".to_string()))?;
            let raw_decision = first_action
                .and_then(|a| a.get("action_id"))
                .or_else(|| val.get("decision"))
                .and_then(Value::as_str)
                .ok_or_else(|| CallbackVerifyError::BadRequest("missing decision".to_string()))?;
            let actor_id = val
                .get("user")
                .and_then(|u| u.get("username").or_else(|| u.get("id")))
                .or_else(|| val.get("actor_id"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| CallbackVerifyError::BadRequest("missing actor_id".to_string()))?;
            let event_id = val
                .get("trigger_id")
                .or_else(|| val.get("event_id"))
                .or_else(|| val.get("action_ts"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(approval_id);
            let reason = val
                .get("reason")
                .or_else(|| val.get("note"))
                .and_then(Value::as_str)
                .map(str::to_string);

            Ok(CallbackOutcome::Decision(VerifiedCallbackDecision {
                approval_id: approval_id.trim().to_string(),
                decision: normalize_decision(raw_decision)?,
                actor_id: actor_id.trim().to_string(),
                event_id: event_id.trim().to_string(),
                timestamp_secs: ts_secs,
                reason,
            }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_summary() -> ApprovalCardSummary {
        ApprovalCardSummary {
            approval_id: "apr-test-001".to_string(),
            title: "数据库变更审批".to_string(),
            action: "ddl_execute".to_string(),
            risk_tier: "high".to_string(),
            requested_by: "agent-alpha".to_string(),
            summary: "为订单表新增索引".to_string(),
            callback_url: "https://body.example.com/api/v1/connectors/im/callback/feishu".to_string(),
            created_at_ms: 1_767_168_000_000,
        }
    }

    #[test]
    fn dispatch_payloads_never_embed_raw_secrets() {
        let secret = "super-secret-value-never-leak";
        let summary = sample_summary();
        for ch in [GatewayChannel::Feishu, GatewayChannel::DingTalk, GatewayChannel::Slack] {
            let payload = render_approval_dispatch_payload(ch, &summary, Some(secret), 1_767_168_000_000);
            let serialized = serde_json::to_string(&payload).expect("serialize");
            assert!(!serialized.contains(secret), "{} leaked raw secret", ch.as_str());
        }
    }

    #[test]
    fn feishu_url_verification_and_signed_callback() {
        let challenge_body = br#"{"type":"url_verification","challenge":"xyz-123"}"#;
        let out = verify_and_parse_callback(
            GatewayChannel::Feishu,
            &BTreeMap::new(),
            challenge_body,
            "sec",
            300,
            1_700_000_000,
        )
        .expect("challenge ok");
        assert_eq!(out, CallbackOutcome::Challenge("xyz-123".to_string()));

        let now = 1_700_000_000i64;
        let body = br#"{"event_id":"ev-1","approval_id":"apr-1","decision":"approve","actor_id":"alice"}"#;
        let sig = sign_feishu_callback(now, "nonce-1", "sec", body);
        let mut headers = BTreeMap::new();
        headers.insert("X-Lark-Request-Timestamp".to_string(), now.to_string());
        headers.insert("X-Lark-Request-Nonce".to_string(), "nonce-1".to_string());
        headers.insert("X-Lark-Signature".to_string(), sig);

        let parsed = verify_and_parse_callback(GatewayChannel::Feishu, &headers, body, "sec", 300, now)
            .expect("valid feishu callback");
        assert!(matches!(parsed, CallbackOutcome::Decision(d) if d.approval_id == "apr-1" && d.decision == "approve"));
    }

    #[test]
    fn slack_form_encoded_and_bad_signature_rejected() {
        let now = 1_700_000_000i64;
        let payload = json!({
            "trigger_id": "trg-9",
            "user": { "username": "bob" },
            "actions": [{ "action_id": "reject_approval", "value": "apr-9" }]
        });
        let raw_body = format!("payload={}", payload.to_string().replace('"', "%22").replace(' ', "%20"));
        let sig = sign_slack_request(now, raw_body.as_bytes(), "slack-sec");
        let mut headers = BTreeMap::new();
        headers.insert("Content-Type".to_string(), "application/x-www-form-urlencoded".to_string());
        headers.insert("X-Slack-Request-Timestamp".to_string(), now.to_string());
        headers.insert("X-Slack-Signature".to_string(), sig);

        let out = verify_and_parse_callback(
            GatewayChannel::Slack,
            &headers,
            raw_body.as_bytes(),
            "slack-sec",
            300,
            now,
        )
        .expect("slack ok");
        assert!(matches!(out, CallbackOutcome::Decision(d) if d.decision == "reject" && d.actor_id == "bob"));

        headers.insert("X-Slack-Signature".to_string(), "v0=deadbeef".to_string());
        let err = verify_and_parse_callback(
            GatewayChannel::Slack,
            &headers,
            raw_body.as_bytes(),
            "slack-sec",
            300,
            now,
        )
        .unwrap_err();
        assert!(matches!(err, CallbackVerifyError::Unauthorized(_)));
    }
}
