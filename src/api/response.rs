use std::time::Instant;
use serde::{Deserialize, Serialize};

/// 标准化响应溯源元数据
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ResponseProvenance {
    /// 数据客观来源 (如 "reality:proc", "reality:systemd", "reality:socket", "storage:sqlite", "storage:postgres")
    pub source: String,
    /// 宿主机标识
    pub host: String,
    /// 响应生成时间戳 (RFC 3339)
    pub timestamp: String,
    /// 端到端计算与检索耗时 (微秒)
    pub duration_us: u64,
}

/// Agent-Native 强类型标准化统一响应封套 (Envelope)
/// 专为 LLM Agent 设计：消除非结构化文本歧义，提供确定性错误码、Token 预估与物理可证元数据
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BodyResponse<T> {
    /// 操作是否成功
    pub success: bool,
    /// 机器可解析的标准状态码 (如 "OK", "PORT_CONFLICT", "NOISE_FILTERED", "RULE_MATCHED", "ASSET_NOT_FOUND")
    pub code: String,
    /// 面向 Agent 友好的自解释概括文本
    pub message: String,
    /// 强类型具体业务负载 (支持 Option 缺失处理)
    pub data: Option<T>,
    /// 估算的 Token 消耗（便于 Agent 规划上下文窗口与预算控制）
    pub token_estimate: usize,
    /// 客观事实溯源标记
    pub provenance: ResponseProvenance,
}

impl<T: Serialize> BodyResponse<T> {
    /// 构造成功的 Agent 统一响应
    pub fn ok(code: impl Into<String>, message: impl Into<String>, data: T, source: &str, start: Instant) -> Self {
        let msg_str = message.into();
        let json_str = serde_json::to_string(&data).unwrap_or_default();
        let token_estimate = (msg_str.len() + json_str.len()) / 3 + 10;
        let duration_us = start.elapsed().as_micros() as u64;

        Self {
            success: true,
            code: code.into(),
            message: msg_str,
            data: Some(data),
            token_estimate,
            provenance: ResponseProvenance {
                source: source.to_string(),
                host: "localhost".to_string(),
                timestamp: chrono::Utc::now().to_rfc3339(),
                duration_us,
            },
        }
    }

    /// 构造失败的 Agent 统一响应
    pub fn err(code: impl Into<String>, message: impl Into<String>, source: &str, start: Instant) -> BodyResponse<()> {
        let msg_str = message.into();
        let token_estimate = msg_str.len() / 3 + 10;
        let duration_us = start.elapsed().as_micros() as u64;

        BodyResponse {
            success: false,
            code: code.into(),
            message: msg_str,
            data: None,
            token_estimate,
            provenance: ResponseProvenance {
                source: source.to_string(),
                host: "localhost".to_string(),
                timestamp: chrono::Utc::now().to_rfc3339(),
                duration_us,
            },
        }
    }
}

/// Unified truncation output envelope for M2 tool responses.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolOutputEnvelope<T> {
    pub ok: bool,
    pub data: Option<T>,
    pub error: Option<String>,
    pub truncated: bool,
    pub original_bytes: usize,
    pub hint: Option<String>,
}

impl<T> ToolOutputEnvelope<T> {
    pub fn ok(data: T) -> Self {
        Self {
            ok: true,
            data: Some(data),
            error: None,
            truncated: false,
            original_bytes: 0,
            hint: None,
        }
    }

    pub fn ok_with_bytes(data: T, original_bytes: usize) -> Self {
        Self {
            ok: true,
            data: Some(data),
            error: None,
            truncated: false,
            original_bytes,
            hint: None,
        }
    }

    pub fn ok_truncated(data: T, original_bytes: usize, hint: impl Into<String>) -> Self {
        Self {
            ok: true,
            data: Some(data),
            error: None,
            truncated: true,
            original_bytes,
            hint: Some(hint.into()),
        }
    }

    pub fn err(error: impl Into<String>) -> Self {
        Self {
            ok: false,
            data: None,
            error: Some(error.into()),
            truncated: false,
            original_bytes: 0,
            hint: None,
        }
    }
}

/// UTF-8 char-boundary safe truncation returning `(output, truncated, original_bytes, hint)`.
pub fn truncate_utf8_with_hint(raw: &str, max_bytes: usize) -> (String, bool, usize, Option<String>) {
    let original_bytes = raw.len();
    if original_bytes <= max_bytes {
        return (raw.to_string(), false, original_bytes, None);
    }
    let mut end = max_bytes.min(original_bytes);
    while end > 0 && !raw.is_char_boundary(end) {
        end -= 1;
    }
    let hint = format!(
        "output truncated from {} to {} bytes (UTF-8 safe); narrow query or paginate for full content",
        original_bytes, end
    );
    (raw[..end].to_string(), true, original_bytes, Some(hint))
}

/// Token budget split separating always-on preload recall from on-demand load recall.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryBudgetSplit {
    pub preload_max_tokens: usize,
    pub load_max_tokens: usize,
}

impl Default for MemoryBudgetSplit {
    fn default() -> Self {
        Self {
            preload_max_tokens: 300,
            load_max_tokens: 1500,
        }
    }
}

impl MemoryBudgetSplit {
    pub fn total_max_tokens(&self) -> usize {
        self.preload_max_tokens.saturating_add(self.load_max_tokens)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Serialize, Deserialize, PartialEq, Debug)]
    struct DemoData {
        port: u16,
        is_free: bool,
    }

    #[test]
    fn test_body_response_ok_serialization() {
        let start = Instant::now();
        let resp = BodyResponse::ok(
            "OK",
            "端口检测成功，端口 9876 可用",
            DemoData { port: 9876, is_free: true },
            "reality:socket",
            start,
        );

        assert!(resp.success);
        assert_eq!(resp.code, "OK");
        assert!(resp.data.is_some());
        assert_eq!(resp.data.as_ref().unwrap().port, 9876);
        assert_eq!(resp.provenance.source, "reality:socket");
        assert!(resp.token_estimate > 0);

        let json = serde_json::to_string_pretty(&resp).expect("serialize");
        assert!(json.contains("\"success\": true"));
        assert!(json.contains("\"code\": \"OK\""));
    }

    #[test]
    fn test_body_response_err_serialization() {
        let start = Instant::now();
        let err_resp = BodyResponse::<()>::err(
            "PORT_CONFLICT",
            "目标端口 5432 已被 postgres (PID 1234) 占用",
            "reality:proc",
            start,
        );

        assert!(!err_resp.success);
        assert_eq!(err_resp.code, "PORT_CONFLICT");
        assert!(err_resp.data.is_none());
    }

    #[test]
    fn test_tool_output_envelope_and_utf8_truncation() {
        let text = "你好世界Agent本体记忆测试";
        let (out, truncated, orig, hint) = truncate_utf8_with_hint(text, 7);
        assert!(truncated);
        assert_eq!(orig, text.len());
        assert_eq!(out, "你好");
        assert!(hint.is_some());

        let env = ToolOutputEnvelope::ok_truncated(out.clone(), orig, hint.unwrap_or_default());
        assert!(env.ok);
        assert!(env.truncated);
        assert_eq!(env.data.as_deref(), Some("你好"));

        let err_env: ToolOutputEnvelope<()> = ToolOutputEnvelope::err("quota exceeded");
        assert!(!err_env.ok);
        assert_eq!(err_env.error.as_deref(), Some("quota exceeded"));

        let (edge_out, edge_trunc, _, _) = truncate_utf8_with_hint("你好", 1);
        assert!(edge_trunc);
        assert_eq!(edge_out, "");

        let split = MemoryBudgetSplit::default();
        assert_eq!(split.preload_max_tokens, 300);
        assert_eq!(split.load_max_tokens, 1500);
        assert_eq!(split.total_max_tokens(), 1800);
    }
}
