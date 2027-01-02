//! 同步实时 Write-Through 失效与 Shell 写命令目标路径追踪（用户态三道实时屏障之一）
//!
//! 说明：本模块为用户态确定性同步机制（**不是** Linux eBPF/内核层拦截），兼容 macOS 与无 root 环境：
//! 1. 文件写/改工具 `PostToolUse` 返回前同步失效 `ReadLedger` 并调用 `AutoSyncEngine::sync_file_output`
//!    刷新 DB（`assets`、`content_text`、`asset_segments`）；超过单文件字节上限时标记 `stale_pending`
//!    并交由异步回退补齐；保留 `AGENT_BODY_ASYNC_POST_SYNC=1` 显式紧急逃生门。
//! 2. `run_command` / bash 类工具通过 `write_through_shell::extract_shell_write_targets`
//!    提取写/改/删/移目标路径，同步失效 `ReadLedger` 并刷新存在文件、标记已删文件 `missing` 并清理旧切片。

use std::fs;
use std::path::Path;

use serde_json::{json, Value};

use crate::hooks::bridge_helpers::{is_noise_path, spawn_async_post_sync};
use crate::hooks::read_ledger_helpers::normalize_path;
pub(crate) use crate::hooks::write_through_shell::extract_shell_command_str;
pub use crate::hooks::write_through_shell::extract_shell_write_targets;
use crate::hooks::{AutoSyncEngine, ReadLedgerStore};
use crate::scanner::asset_search::mark_asset_missing_and_clean;
use crate::storage::Storage;

/// 单文件同步 Write-Through 默认字节阈值（4 MiB）
pub const DEFAULT_SYNC_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// 显式异步回退开关环境变量
pub const ENV_ASYNC_POST_SYNC: &str = "AGENT_BODY_ASYNC_POST_SYNC";

/// 可选单文件字节阈值环境变量
pub const ENV_WRITE_THROUGH_MAX_BYTES: &str = "AGENT_BODY_WRITE_THROUGH_MAX_BYTES";

/// 同步 Write-Through 执行结果枚举
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteThroughAction {
    /// 已同步刷新 DB（`assets` + `content_text` + `asset_segments` + `changes` + `fact_node`）
    Synced,
    /// 目标文件已不存在，已在 DB 标记 `missing` 并清理旧 `asset_segments`/依赖边/事实节点
    MarkedMissing,
    /// 目标文件不存在且 DB 中无历史记录
    SkippedNotFound,
    /// 命中黑名单目录、目录对象或无效路径
    SkippedIgnored,
    /// 单文件超过字节阈值，已打 `stale_pending` 标记并回退异步补齐
    DeferredOversized { size_bytes: u64, max_bytes: u64 },
    /// 命中 `AGENT_BODY_ASYNC_POST_SYNC=1` 紧急逃生门
    DeferredAsyncEnv,
}

/// 单路径同步 Write-Through 报告
#[derive(Debug, Clone)]
pub struct WriteThroughReport {
    pub path: String,
    pub action: WriteThroughAction,
    pub reason: String,
}

fn parse_truthy_env(val: &str) -> bool {
    matches!(
        val.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

/// 是否显式开启 `AGENT_BODY_ASYNC_POST_SYNC=1` 异步逃生门
pub fn is_async_post_sync_forced() -> bool {
    std::env::var(ENV_ASYNC_POST_SYNC)
        .ok()
        .map(|v| parse_truthy_env(&v))
        .unwrap_or(false)
}

/// 读取当前生效的单文件同步字节阈值（默认 4 MiB）
pub fn configured_sync_max_bytes() -> u64 {
    std::env::var(ENV_WRITE_THROUGH_MAX_BYTES)
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(DEFAULT_SYNC_MAX_BYTES)
}

/// 同步失效 `ReadLedger` 并执行有界 DB Write-Through（使用环境默认阈值与开关）
pub fn invalidate_and_sync_file(
    storage: &Storage,
    ledger_store: &ReadLedgerStore,
    conv_id: &str,
    raw_path: &str,
    cwd: Option<&str>,
    step_idx: u64,
    tool_name: &str,
) -> WriteThroughReport {
    invalidate_and_sync_file_with_limit(
        storage,
        ledger_store,
        conv_id,
        raw_path,
        cwd,
        step_idx,
        tool_name,
        configured_sync_max_bytes(),
        is_async_post_sync_forced(),
    )
}

/// 可测试入口：显式传入单文件字节上限 `max_bytes` 与 `force_async` 开关
#[allow(clippy::too_many_arguments)]
pub fn invalidate_and_sync_file_with_limit(
    storage: &Storage,
    ledger_store: &ReadLedgerStore,
    conv_id: &str,
    raw_path: &str,
    cwd: Option<&str>,
    step_idx: u64,
    tool_name: &str,
    max_bytes: u64,
    force_async: bool,
) -> WriteThroughReport {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return WriteThroughReport {
            path: String::new(),
            action: WriteThroughAction::SkippedIgnored,
            reason: "目标路径为空".to_string(),
        };
    }
    let norm_path = normalize_path(trimmed, cwd);
    // 第一道：无论后续是否回退异步，先同步失效会话 ReadLedger
    ledger_store.invalidate_path(conv_id, &norm_path, None, step_idx);

    if force_async {
        return WriteThroughReport {
            path: norm_path,
            action: WriteThroughAction::DeferredAsyncEnv,
            reason: format!("命中环境变量 {}=1 异步回退开关", ENV_ASYNC_POST_SYNC),
        };
    }

    let path = Path::new(&norm_path);
    if !path.exists() {
        return match mark_asset_missing_and_clean(storage.provider().as_ref(), &norm_path) {
            Ok(true) => WriteThroughReport {
                path: norm_path,
                action: WriteThroughAction::MarkedMissing,
                reason: "目标文件已不存在，已标记 missing 并清理旧切片".to_string(),
            },
            Ok(false) => WriteThroughReport {
                path: norm_path,
                action: WriteThroughAction::SkippedNotFound,
                reason: "目标文件不存在且 DB 无记录".to_string(),
            },
            Err(e) => {
                eprintln!(
                    "[WriteThrough][WARN] 标记已删资产 missing 失败 ({}): {}",
                    norm_path, e
                );
                WriteThroughReport {
                    path: norm_path,
                    action: WriteThroughAction::SkippedIgnored,
                    reason: format!("标记 missing 异常: {}", e),
                }
            }
        };
    }

    let meta = match fs::metadata(path) {
        Ok(m) => m,
        Err(e) => {
            return WriteThroughReport {
                path: norm_path,
                action: WriteThroughAction::SkippedIgnored,
                reason: format!("读取文件 metadata 失败: {}", e),
            };
        }
    };
    if !meta.is_file() {
        return WriteThroughReport {
            path: norm_path,
            action: WriteThroughAction::SkippedIgnored,
            reason: "目标不是普通文件，跳过单文件 Write-Through".to_string(),
        };
    }

    let size_bytes = meta.len();
    if size_bytes > max_bytes {
        if let Ok(Some(mut asset)) = storage.get_asset_by_path(&norm_path) {
            if let Some(obj) = asset.desc_kv.as_object_mut() {
                obj.insert("stale_pending".to_string(), json!(true));
                obj.insert("stale_reason".to_string(), json!("oversized_write_through"));
                obj.insert("pending_size_bytes".to_string(), json!(size_bytes));
            }
            if let Err(e) = storage.upsert_asset(&asset) {
                eprintln!(
                    "[WriteThrough][WARN] 写入 stale_pending 标记失败 ({}): {}",
                    norm_path, e
                );
            }
        }
        return WriteThroughReport {
            path: norm_path,
            action: WriteThroughAction::DeferredOversized {
                size_bytes,
                max_bytes,
            },
            reason: format!(
                "文件大小 {}B 超过同步上限 {}B，已标记 stale_pending 并回退异步",
                size_bytes, max_bytes
            ),
        };
    }

    let engine = AutoSyncEngine::new(storage.clone());
    match engine.sync_file_output(&norm_path, tool_name) {
        Ok(res) if res.asset_registered => WriteThroughReport {
            path: norm_path,
            action: WriteThroughAction::Synced,
            reason: res.reason,
        },
        Ok(res) => WriteThroughReport {
            path: norm_path,
            action: WriteThroughAction::SkippedIgnored,
            reason: res.reason,
        },
        Err(e) => {
            eprintln!(
                "[WriteThrough][WARN] 同步刷新 DB 失败 ({}): {}",
                norm_path, e
            );
            WriteThroughReport {
                path: norm_path,
                action: WriteThroughAction::SkippedIgnored,
                reason: format!("同步刷新失败: {}", e),
            }
        }
    }
}

fn extract_targets_for_tool(tlower: &str, raw_args: &Value, cwd: Option<&str>) -> Vec<String> {
    match tlower {
        "write_file" | "edit_file" => {
            let p = raw_args
                .get("Path")
                .or_else(|| raw_args.get("path"))
                .or_else(|| raw_args.get("file_path"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if p.is_empty() {
                Vec::new()
            } else {
                vec![normalize_path(p, cwd)]
            }
        }
        "run_command" | "bash" | "shell" | "exec" | "execute_command" => {
            let cmd = extract_shell_command_str(raw_args);
            if cmd.is_empty() {
                Vec::new()
            } else {
                extract_shell_write_targets(cmd, cwd)
            }
        }
        _ => Vec::new(),
    }
}

/// `post_tool` 零 DB 快路径判定：仅在噪声路径、只读 shell 或显式异步逃生门下返回 `Some({})`
pub(crate) fn try_post_tool_fast_dispatch(
    tlower: &str,
    raw_args: &Value,
    conv_id: &str,
    cwd: Option<&str>,
    step_idx: u64,
    ledger_store: &ReadLedgerStore,
) -> Option<Value> {
    if !matches!(
        tlower,
        "write_file" | "edit_file" | "run_command" | "bash" | "shell" | "exec" | "execute_command"
    ) {
        return Some(json!({}));
    }
    let targets = extract_targets_for_tool(tlower, raw_args, cwd);
    if targets.is_empty() {
        return Some(json!({}));
    }
    let mut non_noise = Vec::new();
    for target in targets {
        ledger_store.invalidate_path(conv_id, &target, None, step_idx);
        if !is_noise_path(&target) {
            non_noise.push(target);
        }
    }
    if non_noise.is_empty() {
        return Some(json!({}));
    }
    if is_async_post_sync_forced() {
        for target in non_noise {
            spawn_async_post_sync(tlower, &target, conv_id);
        }
        return Some(json!({}));
    }
    None
}

/// 统一处理 `PostToolUse` 写/改工具与 `run_command` 的同步 Write-Through 与审计记账
pub(crate) fn handle_post_tool_write_through(
    tool_name: &str,
    raw_args: &Value,
    conv_id: &str,
    cwd: Option<&str>,
    step_idx: u64,
    storage: &Storage,
    ledger_store: &ReadLedgerStore,
) -> Vec<WriteThroughReport> {
    handle_post_tool_write_through_with_noise_filter(
        tool_name,
        raw_args,
        conv_id,
        cwd,
        step_idx,
        storage,
        ledger_store,
        is_noise_path,
    )
}

#[allow(clippy::too_many_arguments)]
fn handle_post_tool_write_through_with_noise_filter<F>(
    tool_name: &str,
    raw_args: &Value,
    conv_id: &str,
    cwd: Option<&str>,
    step_idx: u64,
    storage: &Storage,
    ledger_store: &ReadLedgerStore,
    noise_fn: F,
) -> Vec<WriteThroughReport>
where
    F: Fn(&str) -> bool,
{
    let tlower = tool_name.trim().to_ascii_lowercase();
    let targets = extract_targets_for_tool(&tlower, raw_args, cwd);
    let mut reports = Vec::with_capacity(targets.len());
    for target in targets {
        if noise_fn(&target) {
            ledger_store.invalidate_path(conv_id, &target, None, step_idx);
            continue;
        }
        let report = invalidate_and_sync_file(
            storage,
            ledger_store,
            conv_id,
            &target,
            None,
            step_idx,
            &tlower,
        );
        if matches!(
            report.action,
            WriteThroughAction::DeferredOversized { .. } | WriteThroughAction::DeferredAsyncEnv
        ) {
            spawn_async_post_sync(&tlower, &report.path, conv_id);
        }
        reports.push(report);
    }
    let synced = reports
        .iter()
        .filter(|r| r.action == WriteThroughAction::Synced)
        .count();
    let missing = reports
        .iter()
        .filter(|r| r.action == WriteThroughAction::MarkedMissing)
        .count();
    let deferred = reports
        .iter()
        .filter(|r| {
            matches!(
                r.action,
                WriteThroughAction::DeferredOversized { .. } | WriteThroughAction::DeferredAsyncEnv
            )
        })
        .count();
    if synced > 0 || missing > 0 || deferred > 0 {
        let mut ev = crate::audit::AuditEventInput::in_agent("hook", "hook_post_exec", &tlower)
            .with_target("file", reports[0].path.clone())
            .with_outcome("success")
            .with_delta(json!({
                "synced": synced,
                "marked_missing": missing,
                "deferred_async": deferred,
                "targets_count": reports.len(),
            }));
        if !conv_id.trim().is_empty() {
            ev = ev.with_session(conv_id.trim());
        }
        crate::audit::AuditLogger::record_best_effort(storage, ev);
    }
    reports
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::asset_search::{AssetSearchEngine, AssetSearchOptions};
    use crate::storage::models::AssetSegmentRecord;

    fn make_ledger_store(tmp: &tempfile::TempDir) -> ReadLedgerStore {
        ReadLedgerStore::with_dir(tmp.path().join("ledgers"))
    }

    fn seed_read_ledger(store: &ReadLedgerStore, conv_id: &str, file: &Path) {
        let p = file.to_string_lossy().to_string();
        let req = crate::hooks::ReadLedgerRequest {
            conversation_id: conv_id,
            agent_id: None,
            transcript_path: None,
            cwd: None,
            step_idx: 1,
            args: &json!({"Path": p, "StartLine": 1, "EndLine": 10}),
            upstream_overwrite: None,
            policy: &crate::hooks::TokenGuardPolicy::default(),
        };
        let _ = store.evaluate_pre_read(&req);
    }

    #[test]
    fn test_sync_write_through_immediate_db_hit_zero_sleep() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let tmp = tempfile::tempdir().expect("tempdir");
        let ledger = make_ledger_store(&tmp);
        let file = tmp.path().join("sync_doc.md");
        fs::write(&file, "# Sync Doc\ninitial_sync_marker_alpha\n").expect("write v1");
        let path_str = file.to_string_lossy().to_string();

        let r1 = invalidate_and_sync_file(
            &storage,
            &ledger,
            "conv-wt-1",
            &path_str,
            None,
            2,
            "write_file",
        );
        assert_eq!(r1.action, WriteThroughAction::Synced);
        seed_read_ledger(&ledger, "conv-wt-1", &file);

        fs::write(&file, "# Sync Doc\nupdated_sync_marker_beta\n").expect("write v2");
        let r2 = invalidate_and_sync_file(
            &storage,
            &ledger,
            "conv-wt-1",
            &path_str,
            None,
            3,
            "edit_file",
        );
        assert_eq!(r2.action, WriteThroughAction::Synced);

        // 0ms sleep 立即查询 DB 必须命中新内容，且旧内容消失
        let mut opts = AssetSearchOptions::new("updated_sync_marker_beta", 5);
        opts.hybrid = false;
        let hits = AssetSearchEngine::search_with_query_vec(
            storage.provider().as_ref(),
            &opts,
            None,
        )
        .expect("search new");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].asset.path, path_str);

        let content = storage
            .get_asset_content(&path_str)
            .expect("get content")
            .unwrap_or_default();
        assert!(content.contains("updated_sync_marker_beta"));
        assert!(!content.contains("initial_sync_marker_alpha"));

        let req = crate::hooks::ReadLedgerRequest {
            conversation_id: "conv-wt-1",
            agent_id: None,
            transcript_path: None,
            cwd: None,
            step_idx: 4,
            args: &json!({"Path": path_str, "StartLine": 1, "EndLine": 10}),
            upstream_overwrite: None,
            policy: &crate::hooks::TokenGuardPolicy::default(),
        };
        assert!(!matches!(
            ledger.evaluate_pre_read(&req),
            crate::hooks::ReadLedgerDecision::DenyDuplicate { .. }
        ));
    }

    #[test]
    fn test_async_env_flag_and_oversized_deferral() {
        assert!(parse_truthy_env("1"));
        assert!(parse_truthy_env("true"));
        assert!(parse_truthy_env(" YES "));
        assert!(!parse_truthy_env("0"));
        assert!(!parse_truthy_env("false"));

        let storage = Storage::open_in_memory().expect("open_in_memory");
        let tmp = tempfile::tempdir().expect("tempdir");
        let ledger = make_ledger_store(&tmp);
        let file = tmp.path().join("big_doc.md");
        fs::write(&file, "x".repeat(2048)).expect("write");
        let path_str = file.to_string_lossy().to_string();

        let init_rep = invalidate_and_sync_file_with_limit(
            &storage,
            &ledger,
            "conv-wt-2",
            &path_str,
            None,
            1,
            "write_file",
            4096,
            false,
        );
        assert_eq!(init_rep.action, WriteThroughAction::Synced);

        let async_rep = invalidate_and_sync_file_with_limit(
            &storage,
            &ledger,
            "conv-wt-2",
            &path_str,
            None,
            2,
            "edit_file",
            4096,
            true,
        );
        assert_eq!(async_rep.action, WriteThroughAction::DeferredAsyncEnv);

        let big_rep = invalidate_and_sync_file_with_limit(
            &storage,
            &ledger,
            "conv-wt-2",
            &path_str,
            None,
            3,
            "edit_file",
            512,
            false,
        );
        assert!(matches!(
            big_rep.action,
            WriteThroughAction::DeferredOversized {
                size_bytes: 2048,
                max_bytes: 512
            }
        ));
        let asset = storage
            .get_asset_by_path(&path_str)
            .expect("get asset")
            .expect("exists");
        assert_eq!(asset.desc_kv.get("stale_pending"), Some(&json!(true)));
    }

    #[test]
    fn test_run_command_write_delete_rename_syncs_db_and_ledger() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let tmp = tempfile::tempdir().expect("tempdir");
        let ledger = make_ledger_store(&tmp);
        let cwd = tmp.path().to_string_lossy().to_string();

        let f_orig = tmp.path().join("orig.md");
        let f_renamed = tmp.path().join("renamed.md");
        fs::write(&f_orig, "# Orig\nshell_orig_marker\n").expect("write orig");
        let orig_str = f_orig.to_string_lossy().to_string();
        let renamed_str = f_renamed.to_string_lossy().to_string();

        let rep_write = handle_post_tool_write_through_with_noise_filter(
            "run_command",
            &json!({"CommandLine": "echo '# Orig' > orig.md"}),
            "conv-sh-1",
            Some(&cwd),
            1,
            &storage,
            &ledger,
            |_| false,
        );
        assert_eq!(rep_write.len(), 1);
        assert_eq!(rep_write[0].action, WriteThroughAction::Synced);
        storage
            .replace_asset_segments(
                &orig_str,
                &[AssetSegmentRecord {
                    id: uuid::Uuid::new_v4().to_string(),
                    asset_path: orig_str.clone(),
                    segment_index: 0,
                    segment_kind: "section".to_string(),
                    locator: "L1-L2".to_string(),
                    title: Some("Orig".to_string()),
                    content_text: "shell_orig_marker".to_string(),
                    semantic_summary: "orig".to_string(),
                    entities_json: "[]".to_string(),
                    modality: "document".to_string(),
                    extraction_tier: "L1".to_string(),
                    content_sha256: "h1".to_string(),
                    embedding: Vec::new(),
                    updated_at: None,
                }],
            )
            .expect("seed seg");
        seed_read_ledger(&ledger, "conv-sh-1", &f_orig);

        fs::rename(&f_orig, &f_renamed).expect("rename");
        let rep_mv = handle_post_tool_write_through_with_noise_filter(
            "run_command",
            &json!({"CommandLine": "mv orig.md renamed.md"}),
            "conv-sh-1",
            Some(&cwd),
            2,
            &storage,
            &ledger,
            |_| false,
        );
        assert_eq!(rep_mv.len(), 2);
        assert!(rep_mv
            .iter()
            .any(|r| r.path == orig_str && r.action == WriteThroughAction::MarkedMissing));
        assert!(rep_mv
            .iter()
            .any(|r| r.path == renamed_str && r.action == WriteThroughAction::Synced));

        let orig_asset = storage
            .get_asset_by_path(&orig_str)
            .expect("get orig")
            .expect("orig exists");
        assert_eq!(orig_asset.status, "missing");
        assert!(storage
            .list_asset_segments(&orig_str, 10)
            .expect("segs")
            .is_empty());

        let ren_asset = storage
            .get_asset_by_path(&renamed_str)
            .expect("get ren")
            .expect("ren exists");
        assert_eq!(ren_asset.status, "active");

        fs::remove_file(&f_renamed).expect("rm");
        let rep_rm = handle_post_tool_write_through_with_noise_filter(
            "run_command",
            &json!({"CommandLine": "rm -f renamed.md"}),
            "conv-sh-1",
            Some(&cwd),
            3,
            &storage,
            &ledger,
            |_| false,
        );
        assert_eq!(rep_rm.len(), 1);
        assert_eq!(rep_rm[0].action, WriteThroughAction::MarkedMissing);
        let ren_after = storage
            .get_asset_by_path(&renamed_str)
            .expect("get ren2")
            .expect("ren2 exists");
        assert_eq!(ren_after.status, "missing");
    }

    #[test]
    fn test_handle_post_tool_write_through_skips_noise_but_invalidates_ledger() {
        assert!(is_noise_path("/tmp/agent_body_noise_probe.md"));

        let storage = Storage::open_in_memory().expect("open_in_memory");
        let tmp = tempfile::tempdir().expect("tempdir");
        let ledger = make_ledger_store(&tmp);
        let cwd = tmp.path().to_string_lossy().to_string();
        let file = tmp.path().join("noise_doc.md");
        fs::write(&file, "# Noise\ntemporary_marker\n").expect("write noise doc");
        let path_str = file.to_string_lossy().to_string();

        seed_read_ledger(&ledger, "conv-noise-1", &file);

        let reports = handle_post_tool_write_through_with_noise_filter(
            "run_command",
            &json!({"CommandLine": "echo '# Noise' > noise_doc.md"}),
            "conv-noise-1",
            Some(&cwd),
            2,
            &storage,
            &ledger,
            |_| true,
        );
        assert!(reports.is_empty());
        assert!(storage.get_asset_by_path(&path_str).expect("get").is_none());

        let req = crate::hooks::ReadLedgerRequest {
            conversation_id: "conv-noise-1",
            agent_id: None,
            transcript_path: None,
            cwd: None,
            step_idx: 3,
            args: &json!({"Path": path_str, "StartLine": 1, "EndLine": 10}),
            upstream_overwrite: None,
            policy: &crate::hooks::TokenGuardPolicy::default(),
        };
        assert!(!matches!(
            ledger.evaluate_pre_read(&req),
            crate::hooks::ReadLedgerDecision::DenyDuplicate { .. }
        ));
    }

    #[test]
    fn test_write_through_records_hook_post_exec_with_session_id() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let tmp = tempfile::tempdir().expect("tempdir");
        let ledger = make_ledger_store(&tmp);
        let cwd = tmp.path().to_string_lossy().to_string();
        let file = tmp.path().join("tracked.rs");
        fs::write(&file, "pub fn answer() -> i32 { 42 }\n").expect("write tracked.rs");
        let path_str = file.to_string_lossy().to_string();

        let reports = handle_post_tool_write_through_with_noise_filter(
            "write_file",
            &json!({"Path": path_str}),
            "sess-wt-iso",
            Some(&cwd),
            1,
            &storage,
            &ledger,
            |_| false,
        );
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].action, WriteThroughAction::Synced);

        let own = storage
            .query_audit_events(&crate::storage::AuditQueryFilter {
                category: Some("hook_post_exec".to_string()),
                session_id: Some("sess-wt-iso".to_string()),
                limit: 10,
                ..Default::default()
            })
            .expect("query own session");
        assert_eq!(own.len(), 1);
        assert_eq!(own[0].session_id, "sess-wt-iso");
        assert_eq!(own[0].target_id, path_str);

        let other = storage
            .query_audit_events(&crate::storage::AuditQueryFilter {
                category: Some("hook_post_exec".to_string()),
                session_id: Some("sess-other".to_string()),
                limit: 10,
                ..Default::default()
            })
            .expect("query other session");
        assert!(other.is_empty());
    }
}
