//! MCP `body_state` 记忆品质与摘要明细下钻处理器。
//!
//! 1:1:1 同源映射：
//! - `memory_detail`     -> `agent-body memory detail`     -> `GET  /api/v1/memories/detail`
//! - `memory_quality`    -> `agent-body memory quality`    -> `GET  /api/v1/memories/quality`
//! - `memory_boost`      -> `agent-body memory boost`      -> `POST /api/v1/memories/boost`
//! - `memory_downweight` -> `agent-body memory downweight` -> `POST /api/v1/memories/downweight`
//! - `memory_govern`     -> `agent-body memory govern`     -> `POST /api/v1/memories/govern`

use anyhow::{bail, Result};
use serde_json::Value;

use crate::memory::{
    boost_memory, downweight_memory, evaluate_memory_quality, govern_memories, inspect_memory_detail,
    MemoryBoostRequest, MemoryDownweightRequest, MemoryGovernOptions,
};
use crate::storage::Storage;

pub(crate) fn dispatch_body_state_memory_governance(
    storage: &Storage,
    action: &str,
    args: &Value,
) -> Result<String> {
    match action {
        "memory_detail" => {
            let memory_id = args
                .get("memory_id")
                .or_else(|| args.get("target"))
                .or_else(|| args.get("id"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if memory_id.is_empty() {
                bail!("memory_detail 需要传入 memory_id");
            }
            let query = args.get("query").and_then(|v| v.as_str());
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
            let include_revisions = args
                .get("include_revisions")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let rep = inspect_memory_detail(storage, memory_id, query, limit, include_revisions)?;
            Ok(serde_json::to_string_pretty(&rep)?)
        }
        "memory_quality" => {
            let tier = args.get("tier").and_then(|v| v.as_str());
            let query = args.get("query").and_then(|v| v.as_str());
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
            let rep = evaluate_memory_quality(storage, tier, query, limit)?;
            Ok(serde_json::to_string_pretty(&rep)?)
        }
        "memory_boost" => {
            let memory_id = args
                .get("memory_id")
                .or_else(|| args.get("target"))
                .or_else(|| args.get("id"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let req = MemoryBoostRequest {
                memory_id,
                delta: args.get("delta").and_then(|v| v.as_f64()).map(|v| v as f32),
                reason: args
                    .get("reason")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                pin: args.get("pin").and_then(|v| v.as_bool()),
                trust_level: args
                    .get("trust_level")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                actor: Some("mcp:body_state".to_string()),
            };
            let res = boost_memory(storage, &req)?;
            Ok(serde_json::to_string_pretty(&res)?)
        }
        "memory_downweight" => {
            let memory_id = args
                .get("memory_id")
                .or_else(|| args.get("target"))
                .or_else(|| args.get("id"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let req = MemoryDownweightRequest {
                memory_id,
                factor: args.get("factor").and_then(|v| v.as_f64()).map(|v| v as f32),
                delta: args.get("delta").and_then(|v| v.as_f64()).map(|v| v as f32),
                reason: args
                    .get("reason")
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                actor: Some("mcp:body_state".to_string()),
            };
            let res = downweight_memory(storage, &req)?;
            Ok(serde_json::to_string_pretty(&res)?)
        }
        "memory_govern" => {
            let apply = args.get("apply").and_then(|v| v.as_bool()).unwrap_or(false);
            let opts = MemoryGovernOptions {
                apply,
                evict_threshold: args
                    .get("evict_threshold")
                    .and_then(|v| v.as_f64())
                    .map(|v| v as f32)
                    .unwrap_or(0.35),
                decay_days: args
                    .get("decay_days")
                    .and_then(|v| v.as_f64())
                    .map(|v| v as f32)
                    .unwrap_or(30.0),
                max_evict: args
                    .get("max_evict")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(20) as usize,
                limit: args
                    .get("limit")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(200) as usize,
                actor: Some("mcp:body_state".to_string()),
            };
            let rep = govern_memories(storage, &opts)?;
            Ok(serde_json::to_string_pretty(&rep)?)
        }
        _ => bail!("未知记忆治理 action: {action}"),
    }
}
