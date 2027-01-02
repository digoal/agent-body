//! MCP 意识觉醒与自动逆熵处理器（RFC 42，挂接于 `body_ops_state` / `body_state`）
//!
//! 动作（4 项）：
//! - `awaken_status` -> DMN 自由能、热力学账本、驱动钉扎状态与最新脉动
//! - `awaken_pulse`  -> 触发 0-Token 自由能评估与 Tier-0 逆熵（默认 `dry_run=true`）
//! - `awaken_run`    -> 调用经 SHA-256 钉扎的外置 `awaken_driver.v1` 驱动（默认 `dry_run=true`）
//! - `awaken_settle` -> 传出副本反反刍门禁结案入库

use anyhow::{bail, Result};
use serde_json::Value;

use crate::body::awaken_driver::run_awaken_driver;
use crate::body::consciousness::{consciousness_status_report, pulse_consciousness};
use crate::body::consciousness_verify::{settle_awakening, SettleAwakeningInput};
use crate::config::Config;
use crate::storage::Storage;

use super::{arg_bool, arg_str_any_trimmed, arg_str_trimmed, arg_u64, arg_usize, pretty_json};

fn parse_str_vec(args: &Value, key: &str) -> Vec<String> {
    args.get(key)
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn dispatch_awaken_action(
    storage: &Storage,
    action: &str,
    args: &Value,
) -> Option<Result<String>> {
    let res = match action {
        "awaken_status" => handle_awaken_status(storage, args),
        "awaken_pulse" => handle_awaken_pulse(storage, args),
        "awaken_run" => handle_awaken_run(storage, args),
        "awaken_settle" => handle_awaken_settle(storage, args),
        _ => return None,
    };
    Some(res)
}

fn handle_awaken_status(storage: &Storage, args: &Value) -> Result<String> {
    let cfg = Config::load_effective_or_default();
    let limit = arg_usize(args, "limit", 12);
    let report = consciousness_status_report(storage, &cfg.consciousness, limit);
    pretty_json(&report)
}

fn handle_awaken_pulse(storage: &Storage, args: &Value) -> Result<String> {
    let cfg = Config::load_effective_or_default();
    let dry_run = arg_bool(args, "dry_run", true);
    let outcome = pulse_consciousness(storage, &cfg.consciousness, dry_run)?;
    pretty_json(&outcome)
}

fn handle_awaken_run(storage: &Storage, args: &Value) -> Result<String> {
    let cfg = Config::load_effective_or_default();
    let driver_id = arg_str_any_trimmed(args, &["driver_id", "target", "name"]);
    let impulse_id = arg_str_trimmed(args, "impulse_id");
    let max_tokens = match arg_u64(args, "max_tokens", 0) {
        0 => None,
        v => Some(v),
    };
    let dry_run = arg_bool(args, "dry_run", true);
    let outcome = run_awaken_driver(
        storage,
        &cfg.consciousness,
        driver_id,
        impulse_id,
        None,
        max_tokens,
        dry_run,
    )?;
    pretty_json(&outcome)
}

fn handle_awaken_settle(storage: &Storage, args: &Value) -> Result<String> {
    let Some(impulse_id) = arg_str_any_trimmed(args, &["impulse_id", "target"]) else {
        bail!("action=awaken_settle 缺少必填参数 impulse_id");
    };
    let Some(summary) = arg_str_any_trimmed(args, &["summary", "note", "goal_summary"]) else {
        bail!("action=awaken_settle 缺少必填参数 summary");
    };
    let mut resolved_conflicts = parse_str_vec(args, "resolved_conflicts");
    for id in parse_str_vec(args, "retire_ids") {
        if !resolved_conflicts.contains(&id) {
            resolved_conflicts.push(id);
        }
    }
    let cfg = Config::load_effective_or_default();
    let outcome = settle_awakening(
        storage,
        &cfg.consciousness,
        SettleAwakeningInput {
            impulse_id: impulse_id.to_string(),
            monologue_summary: summary.to_string(),
            evidence_refs: parse_str_vec(args, "evidence_refs"),
            resolved_conflicts,
            proposed_memory_note: arg_str_trimmed(args, "note").map(str::to_string),
            expected_prediction: arg_str_trimmed(args, "expected_prediction").map(str::to_string),
            tokens_spent: arg_u64(args, "tokens_spent", 0),
            driver_id: arg_str_trimmed(args, "driver_id").map(str::to_string),
            dry_run: arg_bool(args, "dry_run", true),
        },
    )?;
    pretty_json(&outcome)
}
