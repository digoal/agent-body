use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::config::{resolve_config_path_with, Config};
use crate::hooks::bridge_clients::BridgeClient;
use crate::hooks::client_gen::{ClientHookGenerator, ClientType};
use crate::hooks::client_merge::{classify_relative_path, MergeKind, MD_BEGIN, MD_END, RG_BEGIN, RG_END};

const ALL_CLIENT_TYPES: [ClientType; 6] = [
    ClientType::Agy,
    ClientType::Cursor,
    ClientType::Claude,
    ClientType::Codex,
    ClientType::Hermes,
    ClientType::Git,
];

/// 客户端接管产物与本地数据安全卸载选项（Issue #33）
#[derive(Debug, Clone)]
pub struct UninstallOptions {
    pub clients: Vec<ClientType>,
    pub out_dir: Option<PathBuf>,
    pub purge_data: bool,
    pub dry_run: bool,
    pub data_dir: PathBuf,
    pub config_path: PathBuf,
}

/// 卸载执行结果报告
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UninstallReport {
    pub dry_run: bool,
    pub removed_files: Vec<String>,
    pub cleaned_files: Vec<String>,
    pub skipped_files: Vec<String>,
    pub data_dir_removed: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// 解析 `--client` 参数（支持 `all` 或逗号分隔列表）
pub fn parse_uninstall_clients(spec: &str) -> Result<Vec<ClientType>> {
    let trimmed = spec.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("all") {
        return Ok(ALL_CLIENT_TYPES.to_vec());
    }
    let mut out = Vec::new();
    for part in trimmed.split(',') {
        let item = part.trim();
        if item.is_empty() {
            continue;
        }
        if item.eq_ignore_ascii_case("all") {
            return Ok(ALL_CLIENT_TYPES.to_vec());
        }
        let ct: ClientType = item.parse()?;
        if !out.contains(&ct) {
            out.push(ct);
        }
    }
    if out.is_empty() {
        return Ok(ALL_CLIENT_TYPES.to_vec());
    }
    Ok(out)
}

/// 无需初始化即可解析本地 `config_path` 与关联的 `data_dir`
pub fn resolve_uninstall_paths(custom_config: Option<&Path>) -> (PathBuf, PathBuf) {
    let ab_env = std::env::var("AGENT_BODY_CONFIG").ok();
    let config_path = resolve_config_path_with(custom_config, ab_env.as_deref());
    let data_dir = read_configured_data_dir(&config_path)
        .or_else(|| {
            if custom_config.is_some() || ab_env.is_some() {
                config_path.parent().map(Path::to_path_buf)
            } else {
                None
            }
        })
        .unwrap_or_else(|| Config::default().data_dir);
    (config_path, data_dir)
}

fn read_configured_data_dir(config_path: &Path) -> Option<PathBuf> {
    if !config_path.exists() {
        return None;
    }
    let content = fs::read_to_string(config_path).ok()?;
    let cfg: Config = toml::from_str(&content).ok()?;
    Some(cfg.data_dir)
}

/// 检查 `root` 下是否仍存在未在本次 `uninstalled` 列表中的其他受管客户端产物（用于保护共享 `.ripgreprc`）。
fn has_other_managed_clients(root: &Path, uninstalled: &[ClientType], _dry_run: bool) -> bool {
    for &ct in &ALL_CLIENT_TYPES {
        if ct == ClientType::Git || uninstalled.contains(&ct) {
            continue;
        }
        let rel = ClientHookGenerator::default_relative_path(ct);
        let candidate = root.join(rel);
        if candidate.exists() {
            if let Ok(content) = fs::read_to_string(&candidate) {
                if content.contains(MD_BEGIN)
                    || content.contains("agent-body")
                    || content.contains("Agent Body")
                {
                    return true;
                }
            }
        }
        if ct == ClientType::Cursor {
            let cursor_hooks = root.join(".cursor/hooks.json");
            if let Ok(content) = fs::read_to_string(&cursor_hooks) {
                if content.contains("agent-body") {
                    return true;
                }
            }
        }
        // 无论是否 dry_run，只要未在 uninstalled 中的客户端仍存在托管的 Claude 配置，即视为存在
        if ct == ClientType::Claude {
            let claude_settings = root.join(".claude/settings.local.json");
            if let Ok(content) = fs::read_to_string(&claude_settings) {
                if content.contains("agent-body") {
                    return true;
                }
            }
        }
    }
    false
}

/// 从 `out_dir` 及指定的客户端列表安全清理托管区块、Hook 条目和可选本地数据目录
pub fn run_uninstall(opts: &UninstallOptions) -> Result<UninstallReport> {
    let mut report = UninstallReport {
        dry_run: opts.dry_run,
        ..Default::default()
    };

    if let Some(raw_out_dir) = opts.out_dir.as_deref() {
        let mut seen_paths: HashSet<PathBuf> = HashSet::new();
        let mut pending_ripgreprc: Vec<PathBuf> = Vec::new();
        for &client in &opts.clients {
            let root = ClientHookGenerator::normalize_target_dir(client, raw_out_dir);
            let mut rel_paths = Vec::new();
            rel_paths.push(ClientHookGenerator::default_relative_path(client));
            for (rel, _, _) in ClientHookGenerator::companion_templates(client) {
                if !rel_paths.contains(&rel) {
                    rel_paths.push(rel);
                }
            }
            if client == ClientType::Claude && !rel_paths.contains(&".claude/settings.json") {
                rel_paths.push(".claude/settings.json");
            }
            for rel in rel_paths {
                let full_path = root.join(rel);
                if rel == ".ripgreprc" {
                    if !pending_ripgreprc.contains(&full_path) {
                        pending_ripgreprc.push(full_path);
                    }
                    continue;
                }
                if !seen_paths.insert(full_path.clone()) || !full_path.exists() {
                    continue;
                }
                let kind = classify_relative_path(rel);
                uninstall_single_artifact(&full_path, kind, opts.dry_run, &mut report)?;
                if !opts.dry_run {
                    cleanup_empty_parent_dirs(&full_path, &root);
                }
            }
        }
        for rg_path in pending_ripgreprc {
            if !rg_path.exists() {
                continue;
            }
            let root = rg_path.parent().unwrap_or(raw_out_dir);
            if has_other_managed_clients(root, &opts.clients, opts.dry_run) {
                report.skipped_files.push(format!(
                    "{} (仍有其他托管客户端使用，保留共享 .ripgreprc)",
                    rg_path.display()
                ));
                continue;
            }
            uninstall_single_artifact(&rg_path, MergeKind::RipgrepBlock, opts.dry_run, &mut report)?;
            if !opts.dry_run {
                cleanup_empty_parent_dirs(&rg_path, root);
            }
        }
        let digest_path = raw_out_dir.join(".agent-body/memory-digest.md");
        if digest_path.exists() {
            if has_other_managed_clients(raw_out_dir, &opts.clients, opts.dry_run) {
                report.skipped_files.push(format!(
                    "{} (仍有其他托管客户端使用，保留共享 memory-digest.md)",
                    digest_path.display()
                ));
            } else {
                let digest_display = digest_path.to_string_lossy().to_string();
                remove_if_signature_matches(
                    &digest_path,
                    &["# Agent Body Memory Digest", "单向只读摘要"],
                    "非 agent-body 生成的摘要文件",
                    opts.dry_run,
                    &digest_display,
                    &mut report,
                )?;
                if !opts.dry_run {
                    cleanup_empty_parent_dirs(&digest_path, raw_out_dir);
                }
            }
        }
    }

    if opts.purge_data {
        purge_local_data(&opts.data_dir, &opts.config_path, opts.dry_run, &mut report)?;
    }

    Ok(report)
}

/// 格式化人类可读的卸载结果摘要
pub fn format_uninstall_report(report: &UninstallReport) -> String {
    let mut lines = Vec::new();
    let mode = if report.dry_run { "预览 (dry-run)" } else { "完成" };
    lines.push(format!(
        "🧹 Agent Body 卸载{}: 删除 {} 项，剥离 {} 项，跳过 {} 项{}",
        mode,
        report.removed_files.len(),
        report.cleaned_files.len(),
        report.skipped_files.len(),
        if report.data_dir_removed {
            if report.dry_run {
                "，将清理本地数据目录"
            } else {
                "，已清理本地数据目录"
            }
        } else {
            ""
        }
    ));
    for p in &report.removed_files {
        lines.push(format!("  - removed: {}", p));
    }
    for p in &report.cleaned_files {
        lines.push(format!("  - cleaned: {}", p));
    }
    for p in &report.skipped_files {
        lines.push(format!("  - skipped: {}", p));
    }
    for w in &report.warnings {
        lines.push(format!("  [WARN] {}", w));
    }
    if report.data_dir_removed {
        lines.push(String::new());
        lines.push("💡 下一步：如曾在 AI 客户端中注册过 `agent-body` MCP Server，请同步停用或移除对应配置条目：".to_string());
        lines.push("  - Claude Code: `claude mcp remove agent-body`（或移除 `~/.claude.json` / `<repo>/.mcp.json` 中的 `mcpServers.agent-body`）".to_string());
        lines.push("  - Codex: `~/.codex/config.toml` 中的 `[mcp_servers.agent-body]`".to_string());
        lines.push("  - Cursor: `~/.cursor/mcp.json` 或 `<repo>/.cursor/mcp.json`".to_string());
        lines.push("  - Antigravity / Gemini: `~/.gemini/config/mcp_config.json` (CLI) 或 `~/.gemini/antigravity/mcp_config.json` (IDE)".to_string());
        lines.push("  （说明：未初始化状态下即使上述 MCP / 旧 Hook 仍被触发，也只会返回空工具/放行透传，不会重建 `~/.agent-body/`）".to_string());
    }
    lines.join("\n")
}

fn uninstall_single_artifact(
    full_path: &Path,
    kind: MergeKind,
    dry_run: bool,
    report: &mut UninstallReport,
) -> Result<()> {
    let display = full_path.to_string_lossy().to_string();
    match kind {
        MergeKind::MarkdownBlock => {
            strip_marked_file(full_path, MD_BEGIN, MD_END, dry_run, &display, report)
        }
        MergeKind::RipgrepBlock => {
            strip_marked_file(full_path, RG_BEGIN, RG_END, dry_run, &display, report)
        }
        MergeKind::ClaudeSettingsJson => {
            strip_json_artifact(full_path, JsonArtifactKind::Claude, dry_run, &display, report)
        }
        MergeKind::CursorHooksJson => {
            strip_json_artifact(full_path, JsonArtifactKind::Cursor, dry_run, &display, report)
        }
        MergeKind::AgyHooksJson => {
            strip_json_artifact(full_path, JsonArtifactKind::Agy, dry_run, &display, report)
        }
        MergeKind::ManagedBridgeScript => {
            remove_if_signature_matches(
                full_path,
                &["agent-body hooks generate", "agent-body hooks bridge"],
                "非 agent-body 生成的桥接脚本",
                dry_run,
                &display,
                report,
            )?;
            Ok(())
        }
        MergeKind::GitPostCommit => {
            let removed = remove_if_signature_matches(
                full_path,
                &["generated by agent-body", "agent-body asset scan"],
                "自定义 .git/hooks/post-commit",
                dry_run,
                &display,
                report,
            )?;
            if removed {
                restore_latest_git_hook_backup(full_path, dry_run, &display, report)?;
            }
            Ok(())
        }
    }
}

fn strip_marked_file(
    full_path: &Path,
    begin: &str,
    end: &str,
    dry_run: bool,
    display: &str,
    report: &mut UninstallReport,
) -> Result<()> {
    let existing = fs::read_to_string(full_path)
        .with_context(|| format!("读取托管规则文件失败: {:?}", full_path))?;
    let Some(stripped) = remove_marked_span(&existing, begin, end) else {
        report.skipped_files.push(display.to_string());
        return Ok(());
    };

    if stripped.trim().is_empty() {
        if !dry_run {
            fs::remove_file(full_path)
                .with_context(|| format!("删除空托管文件失败: {:?}", full_path))?;
        }
        report.removed_files.push(display.to_string());
    } else {
        let mut normalized = stripped.trim_matches('\n').to_string();
        normalized.push('\n');
        if !dry_run {
            fs::write(full_path, normalized)
                .with_context(|| format!("回写裁剪后规则文件失败: {:?}", full_path))?;
        }
        report.cleaned_files.push(display.to_string());
    }
    Ok(())
}

fn remove_marked_span(existing: &str, begin: &str, end: &str) -> Option<String> {
    let start_idx = existing.find(begin)?;
    let search_after = start_idx + begin.len();
    let rel_end = existing[search_after..].find(end)?;
    let mut end_idx = search_after + rel_end + end.len();
    if existing[end_idx..].starts_with("\r\n") {
        end_idx += 2;
    } else if existing[end_idx..].starts_with('\n') {
        end_idx += 1;
    }
    let prefix = existing[..start_idx].trim_end_matches('\n');
    let suffix = existing[end_idx..].trim_start_matches('\n');
    let mut out = String::new();
    out.push_str(prefix);
    if !prefix.is_empty() && !suffix.is_empty() {
        out.push_str("\n\n");
    }
    out.push_str(suffix);
    Some(out)
}

#[derive(Debug, Clone, Copy)]
enum JsonArtifactKind {
    Claude,
    Cursor,
    Agy,
}

fn strip_json_artifact(
    full_path: &Path,
    kind: JsonArtifactKind,
    dry_run: bool,
    display: &str,
    report: &mut UninstallReport,
) -> Result<()> {
    let existing = fs::read_to_string(full_path)
        .with_context(|| format!("读取 JSON Hook 文件失败: {:?}", full_path))?;
    let Ok(mut parsed) = serde_json::from_str::<Value>(&existing) else {
        report.skipped_files.push(display.to_string());
        report.warnings.push(format!(
            "{}: JSON 格式无效，已跳过卸载修改",
            display
        ));
        return Ok(());
    };
    let Some(root) = parsed.as_object_mut() else {
        report.skipped_files.push(display.to_string());
        return Ok(());
    };

    let changed = match kind {
        JsonArtifactKind::Claude => prune_claude_hooks(root),
        JsonArtifactKind::Cursor => prune_cursor_hooks(root),
        JsonArtifactKind::Agy => prune_agy_hooks(root),
    };
    if !changed {
        report.skipped_files.push(display.to_string());
        return Ok(());
    }

    let is_effectively_empty = match kind {
        JsonArtifactKind::Cursor => root.is_empty() || (root.len() == 1 && root.contains_key("version")),
        JsonArtifactKind::Claude | JsonArtifactKind::Agy => root.is_empty(),
    };

    if is_effectively_empty {
        if !dry_run {
            fs::remove_file(full_path)
                .with_context(|| format!("删除空 Hook 文件失败: {:?}", full_path))?;
        }
        report.removed_files.push(display.to_string());
    } else {
        let mut pretty = serde_json::to_string_pretty(&parsed)
            .context("序列化裁剪后 JSON Hook 配置失败")?;
        pretty.push('\n');
        if !dry_run {
            fs::write(full_path, pretty)
                .with_context(|| format!("写入裁剪后 JSON Hook 配置失败: {:?}", full_path))?;
        }
        report.cleaned_files.push(display.to_string());
        report.warnings.push(format!(
            "{}: 已剥离 agent-body Hook 并重新序列化 JSON，如原文件有自定义格式请检查 git diff",
            display
        ));
    }
    Ok(())
}

fn cleanup_empty_parent_dirs(removed_file: &Path, stop_root: &Path) {
    let mut cur = removed_file.parent();
    while let Some(dir) = cur {
        if dir == stop_root || !dir.starts_with(stop_root) {
            break;
        }
        if fs::remove_dir(dir).is_err() {
            break;
        }
        cur = dir.parent();
    }
}

fn entry_is_agent_body(entry: &Value) -> bool {
    entry
        .get("command")
        .and_then(|v| v.as_str())
        .map(|cmd| {
            let trimmed = cmd.trim();
            let mut tokens = trimmed.split_whitespace();
            let Some(first) = tokens.next() else {
                return false;
            };
            let exe = first
                .trim_matches('"')
                .trim_matches('\'')
                .rsplit('/')
                .next()
                .unwrap_or("");
            if matches!(exe, "agent-body" | "agent-body.exe") {
                return true;
            }
            trimmed.contains("agent-body hooks ")
                || trimmed.contains("agent-body-bridge")
                || trimmed.contains("body_bridge.py")
        })
        .unwrap_or(false)
}

fn prune_claude_hooks(root: &mut Map<String, Value>) -> bool {
    let Some(hooks_obj) = root.get_mut("hooks").and_then(|v| v.as_object_mut()) else {
        return false;
    };
    let mut changed = false;
    let event_keys: Vec<String> = hooks_obj.keys().cloned().collect();
    for ev in event_keys {
        let Some(groups) = hooks_obj.get_mut(&ev).and_then(|v| v.as_array_mut()) else {
            continue;
        };
        let orig_len = groups.len();
        let mut ev_changed = false;
        groups.retain_mut(|group| {
            if entry_is_agent_body(group) {
                ev_changed = true;
                return false;
            }
            if let Some(inner) = group.get_mut("hooks").and_then(|v| v.as_array_mut()) {
                let inner_before = inner.len();
                inner.retain(|h| !entry_is_agent_body(h));
                if inner.len() != inner_before {
                    ev_changed = true;
                    return !inner.is_empty();
                }
                return true;
            }
            true
        });
        if groups.len() != orig_len {
            ev_changed = true;
        }
        if ev_changed {
            changed = true;
            if groups.is_empty() {
                hooks_obj.remove(&ev);
            }
        }
    }
    if hooks_obj.is_empty() {
        root.remove("hooks");
    }
    changed
}

fn prune_cursor_hooks(root: &mut Map<String, Value>) -> bool {
    let Some(hooks_obj) = root.get_mut("hooks").and_then(|v| v.as_object_mut()) else {
        return false;
    };
    let mut changed = false;
    let event_keys: Vec<String> = hooks_obj.keys().cloned().collect();
    for ev in event_keys {
        let Some(entries) = hooks_obj.get_mut(&ev).and_then(|v| v.as_array_mut()) else {
            continue;
        };
        let before = entries.len();
        entries.retain(|item| !entry_is_agent_body(item));
        if entries.len() != before {
            changed = true;
        }
        if entries.is_empty() {
            hooks_obj.remove(&ev);
        }
    }
    if hooks_obj.is_empty() {
        root.remove("hooks");
    }
    changed
}

fn prune_agy_hooks(root: &mut Map<String, Value>) -> bool {
    root.remove("agent-body").is_some()
}

fn remove_if_signature_matches(
    full_path: &Path,
    signatures: &[&str],
    skip_label: &str,
    dry_run: bool,
    display: &str,
    report: &mut UninstallReport,
) -> Result<bool> {
    let content = fs::read_to_string(full_path)
        .with_context(|| format!("读取脚本文件失败: {:?}", full_path))?;
    if signatures.iter().any(|sig| content.contains(sig)) {
        if !dry_run {
            fs::remove_file(full_path)
                .with_context(|| format!("删除托管脚本失败: {:?}", full_path))?;
        }
        report.removed_files.push(display.to_string());
        Ok(true)
    } else {
        report.skipped_files.push(display.to_string());
        report.warnings.push(format!(
            "{}: 检测到{}，已跳过以免误删",
            display, skip_label
        ));
        Ok(false)
    }
}

fn restore_latest_git_hook_backup(
    full_path: &Path,
    dry_run: bool,
    display: &str,
    report: &mut UninstallReport,
) -> Result<()> {
    let Some(parent) = full_path.parent() else {
        return Ok(());
    };
    let Some(fname) = full_path.file_name().and_then(|s| s.to_str()) else {
        return Ok(());
    };
    let prefix = format!("{}.agent-body.bak.", fname);
    let mut latest: Option<(String, std::path::PathBuf)> = None;
    if let Ok(entries) = fs::read_dir(parent) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with(&prefix) && latest.as_ref().is_none_or(|(prev, _)| name > *prev) {
                latest = Some((name, entry.path()));
            }
        }
    }
    let Some((bak_name, bak_path)) = latest else {
        return Ok(());
    };
    if !dry_run {
        fs::rename(&bak_path, full_path)
            .with_context(|| format!("还原备份 Git Hook 失败: {:?}", bak_path))?;
    }
    if report.removed_files.last().is_some_and(|p| p == display) {
        report.removed_files.pop();
    }
    report
        .cleaned_files
        .push(format!("{} (restored from {})", display, bak_name));
    Ok(())
}

fn purge_local_data(
    data_dir: &Path,
    config_path: &Path,
    dry_run: bool,
    report: &mut UninstallReport,
) -> Result<()> {
    if data_dir.exists() {
        if !dry_run {
            fs::remove_dir_all(data_dir)
                .with_context(|| format!("删除本地数据目录失败: {:?}", data_dir))?;
        }
        report.data_dir_removed = true;
        report
            .removed_files
            .push(data_dir.to_string_lossy().to_string());
    }
    if config_path.exists() && !config_path.starts_with(data_dir) {
        if !dry_run {
            fs::remove_file(config_path)
                .with_context(|| format!("删除配置文件失败: {:?}", config_path))?;
        }
        report
            .removed_files
            .push(config_path.to_string_lossy().to_string());
    }
    Ok(())
}

/// 当本地尚未初始化或已 `--purge-data` 卸载时，Hook Bridge 直接以零 IO / 零重建方式放行
pub fn render_uninitialized_bridge_passthrough(event: &str, client: BridgeClient) -> Value {
    let lower = event.trim().to_ascii_lowercase();
    let is_pre_tool = matches!(
        lower.as_str(),
        "pre_tool"
            | "pre_tool_use"
            | "pretooluse"
            | "beforeshellexecution"
            | "before_shell_execution"
            | "beforereadfile"
            | "before_read_file"
    );
    if !is_pre_tool {
        return json!({});
    }
    match client {
        BridgeClient::Claude => json!({
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "allow"
            }
        }),
        BridgeClient::Cursor => json!({ "permission": "allow" }),
        BridgeClient::Agy | BridgeClient::Codex | BridgeClient::Hermes => {
            json!({ "decision": "allow" })
        }
    }
}

/// 排空 stdin 并打印未初始化 / 已卸载态的静态放行 JSON
pub fn emit_uninitialized_bridge_passthrough(event: &str, client: BridgeClient) -> Result<()> {
    let mut discard = String::new();
    if let Err(err) = std::io::stdin().read_to_string(&mut discard) {
        eprintln!("[Bridge][WARN] 读取 stdin 失败: {}", err);
    }
    let out = render_uninitialized_bridge_passthrough(event, client);
    println!("{}", serde_json::to_string(&out)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_issue_33_uninstall_preserves_user_content_and_purges_managed_artifacts() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let repo = tmp.path().join("repo");
        let data_dir = tmp.path().join("agent-body-data");
        fs::create_dir_all(&repo).expect("mkdir repo");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        let config_path = data_dir.join("config.toml");
        fs::write(&config_path, "db_path = 'body.db'\n").expect("write cfg");

        // Pre-seed user content before running Claude generator (including legacy settings.json & memory-digest)
        fs::write(repo.join("CLAUDE.md"), "# Team Rules\n- Keep tests fast.\n")
            .expect("seed claude md");
        fs::write(repo.join(".ripgreprc"), "--hidden\n").expect("seed ripgreprc");
        fs::create_dir_all(repo.join(".claude")).expect("mkdir .claude");
        fs::write(
            repo.join(".claude/settings.json"),
            r#"{"hooks":{"PreToolUse":[{"matcher":"Write","hooks":[{"type":"command","command":"custom-linter"}]}]}}"#,
        )
        .expect("seed legacy settings");
        fs::create_dir_all(repo.join(".agent-body")).expect("mkdir .agent-body");
        fs::write(
            repo.join(".agent-body/memory-digest.md"),
            "# Agent Body Memory Digest (只读投影)\n",
        )
        .expect("seed memory digest");

        ClientHookGenerator::generate(ClientType::Claude, Some(&repo), false)
            .expect("generate claude hooks");
        assert!(repo.join(".claude/settings.local.json").exists());

        // Dry run must preserve all files and data_dir intact and avoid "已清理"
        let dry_report = run_uninstall(&UninstallOptions {
            clients: vec![ClientType::Claude],
            out_dir: Some(repo.clone()),
            purge_data: true,
            dry_run: true,
            data_dir: data_dir.clone(),
            config_path: config_path.clone(),
        })
        .expect("dry uninstall");
        assert!(dry_report.data_dir_removed);
        let dry_text = format_uninstall_report(&dry_report);
        assert!(dry_text.contains("将清理本地数据目录"));
        assert!(!dry_text.contains("已清理本地数据目录"));
        assert!(dry_text.contains("claude mcp remove agent-body"));
        assert!(data_dir.exists());
        assert!(repo.join(".claude/hooks/body_claude_bridge.py").exists());
        assert!(repo.join(".agent-body/memory-digest.md").exists());

        // Real uninstall removes only managed artifacts, memory-digest & data_dir
        let report = run_uninstall(&UninstallOptions {
            clients: vec![ClientType::Claude],
            out_dir: Some(repo.clone()),
            purge_data: true,
            dry_run: false,
            data_dir: data_dir.clone(),
            config_path: config_path.clone(),
        })
        .expect("real uninstall");
        assert!(report.data_dir_removed);
        assert!(!data_dir.exists());
        assert!(!repo.join(".claude/hooks/body_claude_bridge.py").exists());
        assert!(!repo.join(".claude/settings.local.json").exists());
        assert!(!repo.join(".agent-body/memory-digest.md").exists());

        let claude_after = fs::read_to_string(repo.join("CLAUDE.md")).expect("read claude");
        assert!(claude_after.contains("# Team Rules"));
        assert!(!claude_after.contains("agent-body:begin"));

        let rg_after = fs::read_to_string(repo.join(".ripgreprc")).expect("read rg");
        assert_eq!(rg_after.trim(), "--hidden");

        let settings_after: Value = serde_json::from_str(
            &fs::read_to_string(repo.join(".claude/settings.json")).expect("read settings"),
        )
        .expect("parse settings");
        let serialized = settings_after.to_string();
        assert!(serialized.contains("custom-linter"));
        assert!(!serialized.contains("agent-body"));
    }

    #[test]
    fn test_uninstall_preserves_custom_claude_settings_local_empty_hooks() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let repo = tmp.path().join("repo_custom");
        let data_dir = tmp.path().join("ab_data");
        let config_path = data_dir.join("config.toml");
        fs::create_dir_all(repo.join(".claude")).expect("mkdir .claude");
        fs::create_dir_all(&data_dir).expect("mkdir data_dir");
        fs::write(&config_path, "[runtime]\nmcp_profile = \"core\"\n").expect("seed config");
        fs::write(
            repo.join(".claude/settings.local.json"),
            r#"{"permissions":{"allow":["Read(*)"]},"hooks":{"PreToolUse":[{"matcher":"Custom","hooks":[]}]}}"#,
        )
        .expect("seed settings.local.json");

        ClientHookGenerator::generate(ClientType::Claude, Some(&repo), false)
            .expect("generate claude hooks");

        run_uninstall(&UninstallOptions {
            clients: vec![ClientType::Claude],
            out_dir: Some(repo.clone()),
            purge_data: true,
            dry_run: false,
            data_dir,
            config_path,
        })
        .expect("uninstall");

        let after: Value = serde_json::from_str(
            &fs::read_to_string(repo.join(".claude/settings.local.json")).expect("read after"),
        )
        .expect("parse after");
        let serialized = after.to_string();
        assert!(serialized.contains("Custom"), "custom matcher should survive: {serialized}");
        assert!(serialized.contains("PreToolUse"), "hooks.PreToolUse should survive: {serialized}");
        assert!(!serialized.contains("agent-body"), "agent-body hooks should be stripped: {serialized}");
    }

    #[test]
    fn test_issue_33_uninstall_skips_unmanaged_scripts_and_deletes_pure_files() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let repo = tmp.path().join("repo2");
        fs::create_dir_all(repo.join(".git/hooks")).expect("mkdir git hooks");
        fs::write(
            repo.join(".git/hooks/post-commit"),
            "#!/bin/sh\necho custom hook\n",
        )
        .expect("write custom git hook");

        ClientHookGenerator::generate(ClientType::Cursor, Some(&repo), false)
            .expect("generate cursor");
        assert!(repo.join(".cursorrules").exists());
        assert!(repo.join(".cursor/hooks.json").exists());

        let report = run_uninstall(&UninstallOptions {
            clients: vec![ClientType::Cursor, ClientType::Git],
            out_dir: Some(repo.clone()),
            purge_data: false,
            dry_run: false,
            data_dir: tmp.path().join("missing-data"),
            config_path: tmp.path().join("missing-cfg.toml"),
        })
        .expect("uninstall");
        assert!(!repo.join(".cursorrules").exists());
        assert!(!repo.join(".cursor/hooks.json").exists());
        assert!(!repo.join(".ripgreprc").exists());
        assert!(repo.join(".git/hooks/post-commit").exists());
        assert!(report
            .skipped_files
            .iter()
            .any(|p| p.ends_with(".git/hooks/post-commit")));
    }

    #[test]
    fn test_issue_33_uninitialized_bridge_passthrough_protocols() {
        assert_eq!(
            render_uninitialized_bridge_passthrough("pre_tool", BridgeClient::Claude),
            json!({
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "allow"
                }
            })
        );
        assert_eq!(
            render_uninitialized_bridge_passthrough("beforeShellExecution", BridgeClient::Cursor),
            json!({ "permission": "allow" })
        );
        assert_eq!(
            render_uninitialized_bridge_passthrough("pre_tool", BridgeClient::Codex),
            json!({ "decision": "allow" })
        );
        assert_eq!(
            render_uninitialized_bridge_passthrough("session_start", BridgeClient::Claude),
            json!({})
        );
    }

    #[test]
    fn test_uninstall_single_client_preserves_shared_ripgreprc_when_other_client_remains() {
        let temp = tempfile::tempdir().expect("tempdir");
        let repo = temp.path().join("repo");
        std::fs::create_dir_all(&repo).expect("create repo");
        let data_dir = temp.path().join("data");
        let config_path = temp.path().join("config.toml");

        ClientHookGenerator::generate(ClientType::Claude, Some(&repo), false)
            .expect("generate claude hooks");
        ClientHookGenerator::generate(ClientType::Cursor, Some(&repo), false)
            .expect("generate cursor hooks");
        assert!(repo.join(".ripgreprc").exists());

        let report = run_uninstall(&UninstallOptions {
            clients: vec![ClientType::Cursor],
            out_dir: Some(repo.clone()),
            purge_data: false,
            dry_run: false,
            data_dir,
            config_path,
        })
        .expect("uninstall cursor");

        assert!(
            repo.join(".ripgreprc").exists(),
            ".ripgreprc must be preserved while claude client artifacts remain"
        );
        assert!(
            report
                .skipped_files
                .iter()
                .any(|p| p.contains(".ripgreprc")),
            "expected .ripgreprc in skipped_files, got {:?}",
            report.skipped_files
        );

        // 再卸载最后一个托管客户端 claude，此时应清理 .ripgreprc
        let data_dir2 = temp.path().join("data");
        let config_path2 = temp.path().join("config.toml");
        let report2 = run_uninstall(&UninstallOptions {
            clients: vec![ClientType::Claude],
            out_dir: Some(repo.clone()),
            purge_data: false,
            dry_run: false,
            data_dir: data_dir2,
            config_path: config_path2,
        })
        .expect("uninstall claude");

        assert!(
            !repo.join(".ripgreprc").exists(),
            ".ripgreprc should be removed after all managed clients are uninstalled"
        );
        assert!(
            report2
                .removed_files
                .iter()
                .any(|p| p.ends_with(".ripgreprc")),
            "expected .ripgreprc in removed_files, got {:?}",
            report2.removed_files
        );
    }

    #[test]
    fn test_uninstall_restores_git_post_commit_backup() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let repo = tmp.path().join("repo_git_restore");
        fs::create_dir_all(repo.join(".git/hooks")).expect("mkdir git hooks");
        let hook_path = repo.join(".git/hooks/post-commit");
        fs::write(&hook_path, "#!/bin/sh\necho my-original-hook\n").expect("write custom hook");

        // Force overwrite creates backup
        ClientHookGenerator::generate_with_force(
            ClientType::Git,
            Some(&repo),
            false,
            true,
        )
        .expect("force generate git hook");
        let has_bak = fs::read_dir(repo.join(".git/hooks"))
            .expect("read_dir")
            .flatten()
            .any(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("post-commit.agent-body.bak.")
            });
        assert!(has_bak, "force generate should create backup");
        assert!(fs::read_to_string(&hook_path)
            .expect("read")
            .contains("generated by agent-body"));

        // Dry-run should not restore yet
        let dry = run_uninstall(&UninstallOptions {
            clients: vec![ClientType::Git],
            out_dir: Some(repo.clone()),
            purge_data: false,
            dry_run: true,
            data_dir: tmp.path().join("missing-data"),
            config_path: tmp.path().join("missing-cfg.toml"),
        })
        .expect("dry uninstall");
        assert!(dry
            .cleaned_files
            .iter()
            .any(|p| p.contains("post-commit") && p.contains("restored from")));
        assert!(fs::read_to_string(&hook_path)
            .expect("read")
            .contains("generated by agent-body"));

        // Real uninstall restores original hook and removes backup
        let report = run_uninstall(&UninstallOptions {
            clients: vec![ClientType::Git],
            out_dir: Some(repo.clone()),
            purge_data: false,
            dry_run: false,
            data_dir: tmp.path().join("missing-data"),
            config_path: tmp.path().join("missing-cfg.toml"),
        })
        .expect("uninstall");
        assert!(report
            .cleaned_files
            .iter()
            .any(|p| p.contains("post-commit") && p.contains("restored from")));
        assert_eq!(
            fs::read_to_string(&hook_path).expect("read restored"),
            "#!/bin/sh\necho my-original-hook\n"
        );
        let bak_left = fs::read_dir(repo.join(".git/hooks"))
            .expect("read_dir")
            .flatten()
            .any(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("post-commit.agent-body.bak.")
            });
        assert!(!bak_left, "backup file should be renamed back to post-commit");
    }
}
