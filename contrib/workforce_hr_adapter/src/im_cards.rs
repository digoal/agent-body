//! 出站 IM 交互卡片与 RFC 2104 HMAC-SHA256 验签适配器（Seam C）。
//!
//! 密钥仅在签名瞬间使用，绝不写入卡片 JSON、日志或任何持久化存储。

use anyhow::{bail, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::rubric::RubricBatchReport;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImChannel {
    Feishu,
    DingTalk,
}

impl ImChannel {
    pub fn parse_str(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "feishu" | "lark" => Ok(Self::Feishu),
            "dingtalk" | "ding" => Ok(Self::DingTalk),
            other => bail!("不支持的 IM 渠道 '{}'（可选: feishu | dingtalk）", other),
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Feishu => "feishu",
            Self::DingTalk => "dingtalk",
        }
    }
}

/// 纯 Rust RFC 2104 HMAC-SHA256 实现（零额外三方依赖）。
pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    const BLOCK_SIZE: usize = 64;
    let mut padded_key = [0u8; BLOCK_SIZE];
    if key.len() > BLOCK_SIZE {
        let hashed = Sha256::digest(key);
        padded_key[..32].copy_from_slice(&hashed);
    } else {
        padded_key[..key.len()].copy_from_slice(key);
    }

    let mut ipad = [0x36u8; BLOCK_SIZE];
    let mut opad = [0x5cu8; BLOCK_SIZE];
    for i in 0..BLOCK_SIZE {
        ipad[i] ^= padded_key[i];
        opad[i] ^= padded_key[i];
    }

    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(msg);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    let outer_hash = outer.finalize();

    let mut out = [0u8; 32];
    out.copy_from_slice(&outer_hash);
    out
}

/// 最小纯 Rust 标准 Base64 编码器。
pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// 飞书机器人签名规范：`key = "{timestamp}\n{secret}"`, `msg = ""`。
pub fn sign_feishu_webhook(timestamp: i64, secret: &str) -> String {
    let string_to_sign = format!("{timestamp}\n{secret}");
    let mac = hmac_sha256(string_to_sign.as_bytes(), b"");
    base64_encode(&mac)
}

/// 钉钉机器人签名规范：`key = "{secret}"`, `msg = "{timestamp_ms}\n{secret}"`。
pub fn sign_dingtalk_webhook(timestamp_ms: i64, secret: &str) -> String {
    let string_to_sign = format!("{timestamp_ms}\n{secret}");
    let mac = hmac_sha256(secret.as_bytes(), string_to_sign.as_bytes());
    base64_encode(&mac)
}

pub fn verify_feishu_signature(timestamp: i64, secret: &str, sign: &str) -> bool {
    constant_time_eq(sign_feishu_webhook(timestamp, secret).as_bytes(), sign.as_bytes())
}

pub fn verify_dingtalk_signature(timestamp_ms: i64, secret: &str, sign: &str) -> bool {
    constant_time_eq(
        sign_dingtalk_webhook(timestamp_ms, secret).as_bytes(),
        sign.as_bytes(),
    )
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn render_summary_markdown(report: &RubricBatchReport) -> String {
    let mut lines = Vec::new();
    lines.push(format!(
        "**校准模板**: {} (`{}`) · **周期**: `{}`",
        report.rubric_name, report.rubric_id, report.period
    ));
    lines.push(format!(
        "**强制 271**: 已关闭 · **人数**: {} · **红线封顶**: {} · **Goodhart 惩罚**: {}",
        report.total_employees, report.veto_capped_count, report.goodhart_penalized_count
    ));
    if !report.grade_distribution.is_empty() {
        let dist = report
            .grade_distribution
            .iter()
            .map(|(k, v)| format!("{k}:{v}"))
            .collect::<Vec<_>>()
            .join(" | ");
        lines.push(format!("**等级分布**: {dist}"));
    }
    lines.push(String::new());
    for d in &report.decisions {
        let mut flags = Vec::new();
        if d.veto_capped {
            flags.push("红线封顶");
        }
        if d.goodhart_penalized {
            flags.push("Goodhart");
        }
        let flag_str = if flags.is_empty() {
            String::new()
        } else {
            format!(" [{}]", flags.join("/"))
        };
        lines.push(format!(
            "- **{}** (`{}`): **{:.1} → {}**{} · 建议租约 `{}`",
            d.display_name, d.deid, d.adjusted_score, d.grade_label, flag_str, d.recommended_lease_tier
        ));
    }
    lines.join("\n")
}

/// 渲染飞书 Interactive Card（当提供 secret 时附带 timestamp + sign，绝不写入明文 secret）。
pub fn render_feishu_calibration_card(
    report: &RubricBatchReport,
    timestamp: i64,
    secret: Option<&str>,
) -> Value {
    let header_color = if report.veto_capped_count > 0 {
        "orange"
    } else {
        "turquoise"
    };
    let short_sha: String = report.evidence_sha256.chars().take(16).collect();
    let mut payload = json!({
        "msg_type": "interactive",
        "card": {
            "header": {
                "template": header_color,
                "title": {
                    "tag": "plain_text",
                    "content": format!("数字员工绩效校准 · {} ({})", report.period, report.rubric_id),
                }
            },
            "elements": [
                {
                    "tag": "div",
                    "text": {
                        "tag": "lark_md",
                        "content": render_summary_markdown(report),
                    }
                },
                {
                    "tag": "hr"
                },
                {
                    "tag": "note",
                    "elements": [
                        {
                            "tag": "plain_text",
                            "content": format!("evidence_sha256: {} | forced_ranking_disabled: true", short_sha),
                        }
                    ]
                }
            ]
        }
    });

    if let Some(sec) = secret.filter(|s| !s.is_empty()) {
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("timestamp".to_string(), json!(timestamp.to_string()));
            obj.insert("sign".to_string(), json!(sign_feishu_webhook(timestamp, sec)));
        }
    }

    payload
}

/// 渲染钉钉 ActionCard（当提供 secret 时在 signed_query 附带 timestamp + sign，绝不写入明文 secret）。
pub fn render_dingtalk_calibration_card(
    report: &RubricBatchReport,
    timestamp_ms: i64,
    secret: Option<&str>,
) -> Value {
    let short_sha: String = report.evidence_sha256.chars().take(16).collect();
    let text = format!(
        "### 数字员工绩效校准 · {} ({})\n\n{}\n\n---\n\n`evidence_sha256: {}` · `forced_ranking_disabled: true`",
        report.period,
        report.rubric_id,
        render_summary_markdown(report),
        short_sha
    );

    let signed_query = secret
        .filter(|s| !s.is_empty())
        .map(|sec| {
            json!({
                "timestamp": timestamp_ms,
                "sign": sign_dingtalk_webhook(timestamp_ms, sec),
            })
        })
        .unwrap_or(Value::Null);

    json!({
        "msgtype": "actionCard",
        "actionCard": {
            "title": format!("数字员工绩效校准 · {}", report.period),
            "text": text,
            "singleTitle": "查看 Agent Body 绩效工作台",
            "singleURL": "http://127.0.0.1:8765/#workforce",
        },
        "signed_query": signed_query,
    })
}

pub fn render_calibration_card(
    channel: ImChannel,
    report: &RubricBatchReport,
    timestamp: i64,
    secret: Option<&str>,
) -> Value {
    match channel {
        ImChannel::Feishu => render_feishu_calibration_card(report, timestamp, secret),
        ImChannel::DingTalk => render_dingtalk_calibration_card(report, timestamp, secret),
    }
}
