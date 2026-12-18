#[cfg(test)]
use std::fs;
use std::path::{Path, PathBuf};
use anyhow::Result;
use serde::{Deserialize, Serialize};

/// 支持的 Agent 客户端类型
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClientType {
    Agy,
    Cursor,
    Claude,
    Codex,
    Hermes,
    Git,
}

impl std::str::FromStr for ClientType {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_lowercase().as_str() {
            "agy" | "antigravity" => Ok(ClientType::Agy),
            "cursor" => Ok(ClientType::Cursor),
            "claude" | "claude-code" | "claudecode" => Ok(ClientType::Claude),
            "codex" | "openai-codex" => Ok(ClientType::Codex),
            "hermes" | "hermes-agent" => Ok(ClientType::Hermes),
            "git" | "githook" | "git-hook" => Ok(ClientType::Git),
            other => anyhow::bail!(
                "不支持的客户端类型 `{}`。支持的类型包括: agy, cursor, claude, codex, hermes, git",
                other
            ),
        }
    }
}

impl std::fmt::Display for ClientType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClientType::Agy => write!(f, "agy"),
            ClientType::Cursor => write!(f, "cursor"),
            ClientType::Claude => write!(f, "claude"),
            ClientType::Codex => write!(f, "codex"),
            ClientType::Hermes => write!(f, "hermes"),
            ClientType::Git => write!(f, "git"),
        }
    }
}

/// 配套生成文件（例如 AGY hooks.json 对应的桥接脚本）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeneratedCompanionFile {
    pub relative_path: String,
    pub content: String,
    pub executable: bool,
    pub written_path: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub write_action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_path: Option<String>,
}

/// 客户端 Hook 配置生成结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeneratedHookConfig {
    pub client: String,
    pub relative_path: String,
    pub content: String,
    pub executable: bool,
    pub is_dry_run: bool,
    pub written_path: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub write_action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_path: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conflicts: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub backups: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub companion_files: Vec<GeneratedCompanionFile>,
}

use super::client_templates::{AGY_BRIDGE_SCRIPT_TEMPLATE, AGY_HOOKS_JSON_TEMPLATE};
use super::client_templates_ext::{
    CLAUDE_BRIDGE_SCRIPT_TEMPLATE, CLAUDE_SETTINGS_JSON_TEMPLATE, CODEX_BRIDGE_SCRIPT_TEMPLATE,
    CURSOR_HOOKS_JSON_TEMPLATE, HERMES_BRIDGE_SCRIPT_TEMPLATE,
};
use super::token_guard_templates::{AGY_TOKEN_OPTIMIZER_SCRIPT_TEMPLATE, RIPGREPRC_TEMPLATE};

/// Agent 客户端 Hook 自动生成器 (规约 #13 MCP 与 CLI 1:1 映射)
pub struct ClientHookGenerator;

impl ClientHookGenerator {
    /// 根据客户端类型生成默认相对文件名
    pub fn default_relative_path(client: ClientType) -> &'static str {
        match client {
            ClientType::Agy => ".gemini/config/hooks.json",
            ClientType::Cursor => ".cursorrules",
            ClientType::Claude => "CLAUDE.md",
            ClientType::Codex => "AGENTS.md",
            ClientType::Hermes => ".hermes/agent-body-rules.md",
            ClientType::Git => ".git/hooks/post-commit",
        }
    }

    /// 解析当前 `agent-body` 可执行文件绝对路径；测试二进制下回退为 `"agent-body"`。
    pub(crate) fn resolve_hook_binary() -> String {
        if let Ok(exe) = std::env::current_exe() {
            let name = exe
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("");
            if matches!(name, "agent-body" | "agent-body.exe") {
                let raw = exe.to_string_lossy();
                if raw.contains(' ') {
                    return format!("\"{}\"", raw);
                }
                return raw.into_owned();
            }
        }
        "agent-body".to_string()
    }

    /// 通用 Hook JSON 模板渲染：将裸 `agent-body hooks bridge` 替换为已解析并经过 JSON 字符串转义的可执行文件路径。
    pub(crate) fn render_hooks_json(template: &str, bin: &str) -> String {
        let cmd_prefix = if bin.trim().is_empty() {
            "agent-body"
        } else {
            bin.trim()
        };
        let escaped_prefix = serde_json::to_string(cmd_prefix)
            .map(|s| s.trim_matches('"').to_string())
            .unwrap_or_else(|_| cmd_prefix.to_string());
        template.replace(
            "\"agent-body hooks bridge ",
            &format!("\"{} hooks bridge ", escaped_prefix),
        )
    }

    /// 渲染 Claude `.claude/settings.local.json`：使用绝对路径并仅对写/执行类 `PreToolUse` 声明 `onFailure: "block"`。
    pub(crate) fn render_claude_settings_json(bin: &str) -> String {
        Self::render_hooks_json(CLAUDE_SETTINGS_JSON_TEMPLATE, bin)
    }

    /// 配套生成文件清单（如 AGY / Claude / Hermes 的配置与桥接脚本）
    pub fn companion_templates(client: ClientType) -> Vec<(&'static str, String, bool)> {
        match client {
            ClientType::Agy => vec![
                (
                    ".gemini/config/hooks/body_bridge.py",
                    AGY_BRIDGE_SCRIPT_TEMPLATE.to_string(),
                    true,
                ),
                (
                    ".gemini/config/hooks/token_optimizer.py",
                    AGY_TOKEN_OPTIMIZER_SCRIPT_TEMPLATE.to_string(),
                    true,
                ),
                (".ripgreprc", RIPGREPRC_TEMPLATE.to_string(), false),
            ],
            ClientType::Claude => vec![
                (
                    ".claude/settings.local.json",
                    Self::render_claude_settings_json(&Self::resolve_hook_binary()),
                    false,
                ),
                (
                    ".claude/hooks/body_claude_bridge.py",
                    CLAUDE_BRIDGE_SCRIPT_TEMPLATE.to_string(),
                    true,
                ),
                (".ripgreprc", RIPGREPRC_TEMPLATE.to_string(), false),
            ],
            ClientType::Cursor => vec![
                (
                    ".cursor/hooks.json",
                    Self::render_hooks_json(CURSOR_HOOKS_JSON_TEMPLATE, &Self::resolve_hook_binary()),
                    false,
                ),
                (".ripgreprc", RIPGREPRC_TEMPLATE.to_string(), false),
            ],
            ClientType::Codex => vec![
                (
                    ".codex/hooks/body_codex_bridge.py",
                    CODEX_BRIDGE_SCRIPT_TEMPLATE.to_string(),
                    true,
                ),
                (".ripgreprc", RIPGREPRC_TEMPLATE.to_string(), false),
            ],
            ClientType::Hermes => vec![
                (
                    ".hermes/hooks/body_bridge.py",
                    HERMES_BRIDGE_SCRIPT_TEMPLATE.to_string(),
                    true,
                ),
                (".ripgreprc", RIPGREPRC_TEMPLATE.to_string(), false),
            ],
            _ => Vec::new(),
        }
    }

    /// 生成配置内容模板
    pub fn render_template(client: ClientType) -> (&'static str, bool) {
        match client {
            ClientType::Agy => (AGY_HOOKS_JSON_TEMPLATE, false),
            ClientType::Cursor => (
                r#"# Cursor Rules for Agent Body

# 1. Host Awareness & Safety
- Before starting services or tests, verify ports using agent-body:
  Command: `agent-body env port <port>` (or `agent-body fact "<port>"`) or check MCP `body_port_check`.
- Always respect the workspace directory hierarchy (`agent-body place rules`):
  - Code/Projects: `<workspace_base>/work/` or `<workspace_base>/src/`
  - Shared Tools: `<workspace_base>/shared_proj/`
  - Temporary files: `<temp_dir>/` (auto-cleaned)

# 2. Automated Hook Integration & Token Guard
- Native Cursor hooks are wired in `.cursor/hooks.json` via `agent-body hooks bridge <event> --client cursor` (zero-SQLite fast path):
  - `beforeShellExecution` / `beforeReadFile`: Token Guard, `distill` command output compression, `ReadLedger` duplicate/overlap protection, `outline` skeleton pre-read, and O(1) dynamic context watermark scaling (`Normal`/`Compact`/`Emergency`).
  - `afterFileEdit`: automatic `ReadLedger` invalidation + asset/topology sync.
- Diagnostics: inspect `agent-body hooks token-audit --path <transcript.jsonl>` (or `--session <ID>`), `agent-body hooks replay-bench --path <transcript.jsonl>` (or `--session <ID>`), and `agent-body hooks outline <path>`.
- Token Hygiene: prefer `codegraph explore` / `body_asset_search` / `rg` (with `.ripgreprc`) and slice large reads (`StartLine`/`EndLine`); set `mcp_profile = "dev"` (18 tools) or `"core"` (10 tools) in `[runtime]` to trim context schema overhead.
- Avoid committing or tracking noisy directories: `node_modules`, `target`, `.git`, `.venv`, `dist`, `build`.
"#,
                false,
            ),
            ClientType::Claude => (
                r#"# CLAUDE.md - Agent Body Integration Guidelines

## System Rules & Constraints
- **Agent Body Integration**: This host runs `agent-body` to manage environment facts, locks, continuity capsules, and assets.
- **Claude Code Native Hooks**: `.claude/settings.local.json` invokes the zero-DB Rust bridge directly (`agent-body hooks bridge <event> --client claude` for `SessionStart`, `PreToolUse`, `PostToolUse`, `UserPromptSubmit`, `Stop`, `SessionEnd`, with `.claude/hooks/body_claude_bridge.py` fallback).
  - `Read`: automatically blocked on noisy dirs/lockfiles/minified bundles, sliced on large files (>600 lines or >36 KB, `updatedInput` `offset`/`limit`) with `outline` skeleton navigation, and guarded by `ReadLedger` against duplicate/overlapping re-reads.
  - `Bash`: automatically wrapped with `agent-body distill` on build/test/diff/http/compound commands (exit-code & failure-stack preserved, full output logged to `~/.agent-body/tmp/distill/`).
  - **Dynamic Context Watermark**: `transcript_path` drives `Normal` (<50%) / `Compact` (>=50%) / `Emergency` (>=75%) tiers automatically, resetting immediately on `CHECKPOINT`.
- **Port & Concurrency Safety**: Before binding any network port or launching background services, check for conflicts using `body_port_check` or run `agent-body env port <port>` / `agent-body platform ports`. Before editing shared files across concurrent sessions, acquire a coordination lock via `body_state` (`action`: `"locks"`, `lock_action`: `"acquire"` / `"renew"` / `"release"`) or `agent-body coordination acquire`.
- **Cross-Brain Continuity & Memory**:
  - Save important architecture decisions or pitfalls into long-term memory with `body_memory_add` (or `agent-body memory add`).
  - Save explicit cross-session handoff capsules with `body_state(action="handoff_save")` before ending complex work. Native `Stop` hooks auto-checkpoint active sessions and `SessionStart` automatically injects active capsules into context (consumed on your first prompt), so do **not** call `body_state(action="handoff_resume")` when startup already injected context; use `handoff_resume` only when startup did not auto-inject, when resuming a manual capsule, or when recovering cross-workspace with `checkpoint_id`.
  - Inspect host status via `agent-body body manifest` / `agent-body body vitals` or `body_state`.
- **Diagnostics & Replay Benchmark**: Use `agent-body hooks token-audit --path <transcript.jsonl>` (or `--session <ID>`), `agent-body hooks replay-bench --path <transcript.jsonl>` (or `--session <ID>`), `agent-body hooks read-ledger <id>`; to activate repo `.ripgreprc`, set `export RIPGREP_CONFIG_PATH="<repo>/.ripgreprc"` (or generate a global one in `~`); set `[runtime].mcp_profile = "dev"` (18 tools) or `"core"` (10 tools) to minimize token tax.
- **Temporary Files**: Put throwaway files in your configured temp sandbox (`agent-body place suggest --type tmp --name <name> --intent "<intent>"` or `/tmp/`). Never pollute root project directories with ad-hoc logs.
"#,
                false,
            ),
            ClientType::Codex => (
                r#"# AGENTS.md - Agent Body Integration Guidelines (OpenAI Codex)

## Host Reality & Embodiment Protocol
- **Session Bootstrap**: Start tasks by reading host context with `agent-body brief` (or `python3 .codex/hooks/body_codex_bridge.py session_start`, or MCP `body_brief`) instead of blindly re-scanning the filesystem.
- **Port & Concurrency Safety**: Before starting listeners or background daemons, check ports with `agent-body env port <port>` / `agent-body coordination list` (or MCP `body_port_check` / `body_state` with `action="locks"`).
- **Unified Native Bridge, Distill & ReadLedger**:
  - Pre-check reads/commands/writes via `agent-body hooks bridge pre_tool --client codex` (or `.codex/hooks/body_codex_bridge.py pre_tool <tool> '<args>'`) to enforce Token Guard, `distill` wrapping, `ReadLedger` deduplication, `outline` skeleton hints, and `transcriptPath` dynamic watermark tiers (`Normal`/`Compact`/`Emergency`).
  - Post-hook updates via `agent-body hooks bridge post_tool --client codex` (or `agent-body hooks post`) for `ReadLedger` invalidation, AOPCC recovery prescriptions, and write-through asset sync.
  - Wrap noisy build/test commands directly with `agent-body distill --kind auto --shell "<cmd>"` and inspect sessions with `agent-body hooks token-audit --path <transcript.jsonl>` / `agent-body hooks replay-bench --path <transcript.jsonl>` (or `--session <ID>`).
- **Cross-Brain Handoff**: Native hooks auto-checkpoint active sessions and `SessionStart` auto-injects active capsules (consumed on first prompt); use `agent-body body handoff` to save explicit manual capsules, and `agent-body body resume` only when startup did not auto-inject, for manual capsules, or for cross-workspace recovery with `--checkpoint-id`.
- **Code, Token Guard & Placement Discipline**: Check `.codegraph/` with `codegraph explore` first; use `rg` with `.ripgreprc` and bounded slices for large files; set `mcp_profile = "dev"`/`"core"` to cut MCP schema tokens; verify target directories with `agent-body place suggest`; keep temporary artifacts in your configured temp sandbox (`agent-body gc --max-age-hours 72`).
"#,
                false,
            ),
            ClientType::Hermes => (
                r#"# Agent Body Integration Rules for Hermes Agent

## Runtime Embodiment Integration
- **Startup Brief**: Invoke `python3 .hermes/hooks/body_bridge.py brief` or `agent-body brief` at session start to obtain host facts, optimistic AOPCC leases, and active continuity capsules (when native `SessionStart` is wired, active capsules are injected automatically and consumed on your first prompt; only call `handoff_resume` when recovering manual or cross-workspace capsules).
- **Native Rust Bridge, Distill, ReadLedger & Dynamic Watermark**:
  - Pre-check reads/commands/writes: `python3 .hermes/hooks/body_bridge.py pre <tool_name> '<args_json>'` (routes directly to `agent-body hooks bridge pre_tool --client hermes` for Token Guard, `distill` command wrapping, `ReadLedger` duplicate/overlap protection, `outline` skeletons, and dynamic watermark scaling).
  - Post-sync & AOPCC failure recovery: `python3 .hermes/hooks/body_bridge.py post <tool_name> '<args_json>'` (routes to `agent-body hooks bridge post_tool --client hermes`).
  - Quick helpers: `python3 .hermes/hooks/body_bridge.py distill|outline|read-ledger|token-audit|replay-bench ...`
  - Configure `[runtime].mcp_profile = "dev"`/`"core"` and `~/.ripgreprc` to avoid scanning `node_modules`/`dist`/`target`.
- **Multi-Agent Coordination**: Acquire/release locks via `agent-body coordination acquire` / `agent-body coordination release` (or MCP `body_state` with `action="locks"`, `lock_action="acquire"` / `"release"`).
- **Telemetry & Perf Diagnostics**: Inspect host health with `agent-body body vitals` and `agent-body body perf-report`.
"#,
                false,
            ),
            ClientType::Git => (
                r#"#!/usr/bin/env bash
# Git post-commit hook generated by agent-body
# Automatically indexes newly committed assets and emits on_file_modified events.

set -e

BODY_BIN=$(command -v agent-body 2>/dev/null || true)
[ -x "$BODY_BIN" ] || BODY_BIN="$HOME/.local/bin/agent-body"
[ -x "$BODY_BIN" ] || BODY_BIN="$HOME/.cargo/bin/agent-body"

if [ -x "$BODY_BIN" ]; then
    # Trigger lightweight scan on current repo root without blocking commit flow
    REPO_ROOT=$(git rev-parse --show-toplevel 2>/dev/null || pwd)
    "$BODY_BIN" asset scan "$REPO_ROOT" >/dev/null 2>&1 &
fi

exit 0
"#,
                true,
            ),
        }
    }

    pub(crate) fn normalize_target_dir<'a>(client: ClientType, raw: &'a Path) -> std::borrow::Cow<'a, Path> {
        let client_subdir: Option<&str> = match client {
            ClientType::Claude => Some(".claude"),
            ClientType::Cursor => Some(".cursor"),
            ClientType::Codex => Some(".codex"),
            ClientType::Hermes => Some(".hermes"),
            ClientType::Agy => Some(".gemini"),
            ClientType::Git => Some(".git"),
        };
        let fname = raw.file_name().and_then(|s| s.to_str()).unwrap_or("");
        let mut adjusted: Option<PathBuf> = None;
        if client == ClientType::Agy && fname == "config" {
            if let Some(p) = raw.parent().filter(|p| p.file_name().and_then(|s| s.to_str()) == Some(".gemini")) {
                adjusted = p.parent().map(|gp| if gp.as_os_str().is_empty() { PathBuf::from(".") } else { gp.to_path_buf() });
            }
        } else if client == ClientType::Git && fname == "hooks" {
            if let Some(p) = raw.parent().filter(|p| p.file_name().and_then(|s| s.to_str()) == Some(".git")) {
                adjusted = p.parent().map(|gp| if gp.as_os_str().is_empty() { PathBuf::from(".") } else { gp.to_path_buf() });
            }
        } else if Some(fname) == client_subdir {
            adjusted = raw.parent().map(|p| if p.as_os_str().is_empty() { PathBuf::from(".") } else { p.to_path_buf() });
        }
        if let Some(root) = adjusted {
            eprintln!(
                "[Hooks][WARN] --out-dir 应传入项目根目录而非 {:?}，已自动规范化为 {:?}",
                raw, root
            );
            std::borrow::Cow::Owned(root)
        } else {
            std::borrow::Cow::Borrowed(raw)
        }
    }

    fn display_written_path(path: &Path) -> String {
        let abs = if path.is_relative() {
            std::env::current_dir()
                .map(|cwd| cwd.join(path))
                .unwrap_or_else(|_| path.to_path_buf())
        } else {
            path.to_path_buf()
        };
        let mut clean = PathBuf::new();
        for comp in abs.components() {
            match comp {
                std::path::Component::CurDir => {}
                std::path::Component::ParentDir => {
                    clean.pop();
                }
                other => clean.push(other.as_os_str()),
            }
        }
        clean.to_string_lossy().to_string()
    }

    /// 执行 Hook 配置生成（默认非破坏合并 + 冲突保护）
    pub fn generate(
        client: ClientType,
        target_dir: Option<&Path>,
        dry_run: bool,
    ) -> Result<GeneratedHookConfig> {
        Self::generate_with_force(client, target_dir, dry_run, false)
    }

    /// 执行 Hook 配置生成（`force=true` 时对已有文件先备份再覆盖）
    pub fn generate_with_force(
        client: ClientType,
        target_dir: Option<&Path>,
        dry_run: bool,
        force: bool,
    ) -> Result<GeneratedHookConfig> {
        let relative_path = Self::default_relative_path(client);
        let (template_content, executable) = Self::render_template(client);
        let rendered_agy;
        let content: &str = if client == ClientType::Agy {
            rendered_agy = Self::render_hooks_json(template_content, &Self::resolve_hook_binary());
            &rendered_agy
        } else {
            template_content
        };
        let normalized_dir = target_dir.map(|d| Self::normalize_target_dir(client, d));
        let base_dir_ref = normalized_dir.as_deref();
        if client == ClientType::Git && !dry_run {
            if let Some(base_dir) = base_dir_ref {
                if !base_dir.join(".git").exists() {
                    anyhow::bail!(
                        "目录 '{}' 不是 Git 仓库（缺少 .git 目录），无法写入 Git Hook",
                        base_dir.display()
                    );
                }
            }
        }

        let mut written_path = None;
        let mut write_action = if dry_run { "preview_stdout" } else { "stdout" }.to_string();
        let mut backup_path = None;
        let mut conflicts = Vec::new();
        let mut backups = Vec::new();

        if let Some(base_dir) = base_dir_ref {
            let full_path = base_dir.join(relative_path);
            let display = Self::display_written_path(&full_path);
            let outcome = super::client_merge::apply_safe_write(
                &full_path,
                relative_path,
                content,
                executable,
                dry_run,
                force,
                &display,
            )?;
            write_action = outcome.action;
            backup_path = outcome.backup_path.clone();
            if let Some(bak) = outcome.backup_path {
                backups.push(bak);
            }
            if let Some(conflict) = outcome.conflict_note {
                conflicts.push(conflict);
            }
            if outcome.written_disk {
                written_path = Some(display);
            }
        }

        let mut companion_files = Vec::new();
        for (comp_rel, comp_content, comp_exec) in Self::companion_templates(client) {
            let mut comp_written = None;
            let mut comp_action = if dry_run { "preview_stdout" } else { "stdout" }.to_string();
            let mut comp_backup = None;
            if let Some(base_dir) = base_dir_ref {
                let comp_full = base_dir.join(comp_rel);
                let comp_display = Self::display_written_path(&comp_full);
                let outcome = super::client_merge::apply_safe_write(
                    &comp_full,
                    comp_rel,
                    &comp_content,
                    comp_exec,
                    dry_run,
                    force,
                    &comp_display,
                )?;
                comp_action = outcome.action;
                comp_backup = outcome.backup_path.clone();
                if let Some(bak) = outcome.backup_path {
                    backups.push(bak);
                }
                if let Some(conflict) = outcome.conflict_note {
                    conflicts.push(conflict);
                }
                if outcome.written_disk {
                    comp_written = Some(comp_display);
                }
            }
            companion_files.push(GeneratedCompanionFile {
                relative_path: comp_rel.to_string(),
                content: comp_content,
                executable: comp_exec,
                written_path: comp_written,
                write_action: comp_action,
                backup_path: comp_backup,
            });
        }

        Ok(GeneratedHookConfig {
            client: client.to_string(),
            relative_path: relative_path.to_string(),
            content: content.to_string(),
            executable,
            is_dry_run: dry_run,
            written_path,
            write_action,
            backup_path,
            conflicts,
            backups,
            companion_files,
        })
    }
}

/// 解析当前 `agent-body` 可执行文件绝对路径（GUI 客户端通常不继承交互式 shell `PATH`）。
fn resolve_agent_body_command() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.into_os_string().into_string().ok())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "agent-body".to_string())
}

fn format_stdio_mcp_json(command: &str) -> String {
    serde_json::to_string_pretty(&serde_json::json!({
        "mcpServers": {
            "agent-body": {
                "command": command,
                "args": ["mcp"]
            }
        }
    }))
    .unwrap_or_else(|_| {
        format!(
            "{{\n  \"mcpServers\": {{\n    \"agent-body\": {{\n      \"command\": \"{}\",\n      \"args\": [\"mcp\"]\n    }}\n  }}\n}}",
            command
        )
    })
}

/// 默认全局初始化（未指定 `--client`）时返回的通用 MCP 接入片段。
pub fn default_mcp_snippet() -> Option<(&'static str, String)> {
    let cmd = resolve_agent_body_command();
    let snippet = format_stdio_mcp_json(&cmd);
    Some((
        "Claude Code: `claude mcp add agent-body -- \"$(which agent-body)\" mcp`；或写入客户端 mcpServers JSON",
        snippet,
    ))
}

/// 检查本次写入的文件中哪些已被 Git 跟踪（用于团队仓库防误提交提示）。
pub fn detect_git_tracked_files(out_dir: Option<&std::path::Path>, paths: &[String]) -> Vec<String> {
    let Some(base) = out_dir else {
        return Vec::new();
    };
    if paths.is_empty() {
        return Vec::new();
    }
    let root = if base.is_dir() {
        base.to_path_buf()
    } else if let Some(p) = base.parent() {
        p.to_path_buf()
    } else {
        return Vec::new();
    };
    let mut tracked = Vec::new();
    for p in paths {
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(&root)
            .args(["ls-files", "--error-unmatch", p])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            tracked.push(p.clone());
        }
    }
    tracked
}

/// 按客户端类型返回即插即用的 stdio MCP 配置提示与片段（`command` 使用当前二进制绝对路径）。
pub fn client_mcp_snippet(ct: ClientType) -> Option<(&'static str, String)> {
    let cmd = resolve_agent_body_command();
    let stdio_json = format_stdio_mcp_json(&cmd);
    match ct {
        ClientType::Claude => Some((
            "~/.claude.json 或执行 `claude mcp add agent-body -- \"$(which agent-body)\" mcp`",
            stdio_json,
        )),
        ClientType::Cursor => Some((
            "~/.cursor/mcp.json 或 <repo>/.cursor/mcp.json（Cursor Settings -> MCP）",
            stdio_json,
        )),
        ClientType::Codex => {
            let escaped = cmd.replace('\\', "\\\\").replace('"', "\\\"");
            Some((
                "~/.codex/config.toml",
                format!("[mcp_servers.agent-body]\ncommand = \"{}\"\nargs = [\"mcp\"]", escaped),
            ))
        }
        ClientType::Agy => Some((
            "~/.gemini/config/mcp_config.json (AGY CLI) 或 ~/.gemini/antigravity/mcp_config.json (IDE)",
            stdio_json,
        )),
        ClientType::Hermes => Some(("Hermes MCP 配置", stdio_json)),
        ClientType::Git => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_client_type_from_str() {
        assert_eq!("agy".parse::<ClientType>().unwrap(), ClientType::Agy);
        assert_eq!("cursor".parse::<ClientType>().unwrap(), ClientType::Cursor);
        assert_eq!("claude".parse::<ClientType>().unwrap(), ClientType::Claude);
        assert_eq!("codex".parse::<ClientType>().unwrap(), ClientType::Codex);
        assert_eq!("hermes".parse::<ClientType>().unwrap(), ClientType::Hermes);
        assert_eq!("git".parse::<ClientType>().unwrap(), ClientType::Git);
        assert!("unknown".parse::<ClientType>().is_err());
    }

    #[test]
    fn test_generate_dry_run() {
        let res = ClientHookGenerator::generate(ClientType::Agy, None, true).unwrap();
        assert_eq!(res.client, "agy");
        assert_eq!(res.relative_path, ".gemini/config/hooks.json");
        let parsed: serde_json::Value =
            serde_json::from_str(&res.content).expect("AGY hooks.json 必须是合法 JSON");
        assert!(parsed["agent-body"]["PreToolUse"].is_array());
        assert_eq!(
            parsed["agent-body"]["PreToolUse"][0]["matcher"],
            "read_file|view_file|write_file|edit_file|run_command|grep_search|find_by_name"
        );
        assert_eq!(
            parsed["agent-body"]["PreToolUse"][0]["hooks"][0]["command"],
            "agent-body hooks bridge pre_tool --client agy"
        );
        assert!(parsed["agent-body"]["PostToolUse"].is_array());
        assert_eq!(
            parsed["agent-body"]["PostToolUse"][0]["matcher"],
            "write_file|edit_file|run_command"
        );
        assert_eq!(
            parsed["agent-body"]["PostToolUse"][0]["hooks"][0]["command"],
            "agent-body hooks bridge post_tool --client agy"
        );
        assert_eq!(
            parsed["agent-body"]["SessionStart"][0]["command"],
            "agent-body hooks bridge session_start --client agy"
        );
        assert_eq!(
            parsed["agent-body"]["PreInvocation"][0]["command"],
            "agent-body hooks bridge pre_invocation --client agy"
        );
        assert_eq!(
            parsed["agent-body"]["Stop"][0]["command"],
            "agent-body hooks bridge stop --client agy"
        );
        assert!(parsed.get("token-optimizer").is_none());
        assert_eq!(res.companion_files.len(), 3);
        assert_eq!(
            res.companion_files[0].relative_path,
            ".gemini/config/hooks/body_bridge.py"
        );
        assert!(res.companion_files[0].content.contains("extract_failure_text"));
        assert!(res.companion_files[0].content.contains("--error-output"));
        assert!(res.companion_files[0].content.contains("is_destructive_or_sensitive_command"));
        assert!(res.companion_files[0].content.contains("handle_pre_invocation"));
        assert!(res.companion_files[0].content.contains("handle_stop"));
        assert!(res.companion_files[0].executable);
        assert_eq!(
            res.companion_files[1].relative_path,
            ".gemini/config/hooks/token_optimizer.py"
        );
        assert!(res.companion_files[1].content.contains("handle_read_file"));
        assert!(res.companion_files[1].executable);
        assert_eq!(res.companion_files[2].relative_path, ".ripgreprc");
        assert!(res.companion_files[2].content.contains("--max-columns=300"));
        assert!(!res.companion_files[2].executable);
        assert!(res.written_path.is_none());
        assert!(res.is_dry_run);
    }

    #[test]
    fn test_generate_agy_write_to_directory() {
        let dir = tempdir().unwrap();
        let res = ClientHookGenerator::generate(ClientType::Agy, Some(dir.path()), false).unwrap();
        assert_eq!(res.client, "agy");
        assert!(res.written_path.is_some());
        assert_eq!(res.companion_files.len(), 3);
        assert!(res.companion_files[0].written_path.is_some());
        assert!(res.companion_files[1].written_path.is_some());
        assert!(res.companion_files[2].written_path.is_some());

        let hooks_file = dir.path().join(".gemini/config/hooks.json");
        let bridge_file = dir.path().join(".gemini/config/hooks/body_bridge.py");
        let opt_file = dir.path().join(".gemini/config/hooks/token_optimizer.py");
        let rg_file = dir.path().join(".ripgreprc");
        assert!(hooks_file.exists());
        assert!(bridge_file.exists());
        assert!(opt_file.exists());
        assert!(rg_file.exists());

        let parsed: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&hooks_file).unwrap()).unwrap();
        assert_eq!(parsed["agent-body"]["enabled"], true);
        assert_eq!(
            parsed["agent-body"]["PreToolUse"][0]["hooks"][0]["command"],
            "agent-body hooks bridge pre_tool --client agy"
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&bridge_file).unwrap().permissions().mode();
            assert_eq!(mode & 0o111, 0o111, "body_bridge.py 必须具有可执行权限");
            let opt_mode = fs::metadata(&opt_file).unwrap().permissions().mode();
            assert_eq!(opt_mode & 0o111, 0o111, "token_optimizer.py 必须具有可执行权限");
        }

        let opt_src = fs::read_to_string(&opt_file).unwrap();
        assert!(
            opt_src.contains("toolCall") && opt_src.contains("toolName"),
            "token_optimizer.py 必须兼容 AGY toolCall.toolName"
        );
        if let Ok(mut child) = std::process::Command::new("python3")
            .arg(&opt_file)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
        {
            use std::io::Write;
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(
                    br#"{"toolCall":{"toolName":"read_file","args":{"Path":"/tmp/demo/package-lock.json"}}}"#,
                );
            }
            let out = child.wait_with_output().unwrap();
            assert!(out.status.success());
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                stdout.contains("\"deny\""),
                "token_optimizer.py 应对 AGY toolCall.toolName 未切片读取锁文件返回 deny, got: {stdout}"
            );
        }
    }

    #[test]
    fn test_generate_write_to_directory() {
        let dir = tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let res = ClientHookGenerator::generate(ClientType::Git, Some(dir.path()), false).unwrap();
        assert_eq!(res.client, "git");
        assert!(res.executable);
        assert!(res.written_path.is_some());

        let target_file = dir.path().join(".git/hooks/post-commit");
        assert!(target_file.exists());
        let read_back = fs::read_to_string(&target_file).unwrap();
        assert!(read_back.contains("asset scan"));
        assert!(read_back.contains("BODY_BIN"));
        assert!(!read_back.contains("--depth"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let meta = fs::metadata(&target_file).unwrap();
            let mode = meta.permissions().mode();
            assert_eq!(mode & 0o111, 0o111, "Git hook 必须具有可执行权限");
        }
    }

    #[test]
    fn test_generate_git_requires_git_dir() {
        let dir = tempdir().unwrap();
        let err = ClientHookGenerator::generate(ClientType::Git, Some(dir.path()), false)
            .expect_err("non-git directory should reject git hook write");
        assert!(err.to_string().contains(".git"));
        assert!(!dir.path().join(".git/hooks/post-commit").exists());

        // dry_run should still succeed for preview
        let dry = ClientHookGenerator::generate(ClientType::Git, Some(dir.path()), true).unwrap();
        assert_eq!(dry.write_action, "preview_create");
    }

    #[test]
    fn test_generate_codex_hermes_and_claude_settings() {
        let dir = tempdir().unwrap();

        let claude = ClientHookGenerator::generate(ClientType::Claude, Some(dir.path()), false).unwrap();
        assert_eq!(claude.relative_path, "CLAUDE.md");
        assert_eq!(claude.companion_files.len(), 3);
        let settings_path = dir.path().join(".claude/settings.local.json");
        let bridge_path = dir.path().join(".claude/hooks/body_claude_bridge.py");
        assert!(settings_path.exists());
        assert!(bridge_path.exists());
        let bridge_src = fs::read_to_string(&bridge_path).unwrap();
        assert!(bridge_src.contains("hookSpecificOutput"));
        assert!(bridge_src.contains("permissionDecision"));
        assert!(bridge_src.contains("~/.local/bin/agent-body"));
        assert!(!bridge_src.contains("\"decision\": \"deny\""));
        assert!(dir.path().join(".ripgreprc").exists());
        let settings_str = fs::read_to_string(&settings_path).unwrap();
        let settings_json: serde_json::Value =
            serde_json::from_str(&settings_str).expect("valid claude settings.local.json");
        assert!(settings_json["hooks"]["PreToolUse"].is_array());
        assert!(settings_json["hooks"]["PostToolUse"].is_array());
        assert!(settings_json["hooks"]["UserPromptSubmit"].is_array());
        assert!(settings_json["hooks"]["Stop"].is_array());
        assert_eq!(
            settings_json["hooks"]["PreToolUse"][0]["hooks"][0]["command"],
            "agent-body hooks bridge pre_tool --client claude"
        );
        assert_eq!(
            settings_json["hooks"]["PreToolUse"][0]["hooks"][0]["onFailure"],
            "block"
        );
        assert!(settings_json["hooks"]["PreToolUse"][1]["hooks"][0].get("onFailure").is_none());

        let abs_rendered = ClientHookGenerator::render_claude_settings_json("/usr/local/bin/agent-body");
        let abs_json: serde_json::Value = serde_json::from_str(&abs_rendered).unwrap();
        assert_eq!(
            abs_json["hooks"]["PreToolUse"][0]["hooks"][0]["command"],
            "/usr/local/bin/agent-body hooks bridge pre_tool --client claude"
        );
        assert_eq!(
            abs_json["hooks"]["PreToolUse"][0]["hooks"][0]["onFailure"],
            "block"
        );
        assert!(abs_json["hooks"]["PreToolUse"][1]["hooks"][0].get("onFailure").is_none());

        let cursor = ClientHookGenerator::generate(ClientType::Cursor, Some(dir.path()), false).unwrap();
        assert_eq!(cursor.relative_path, ".cursorrules");
        assert_eq!(cursor.companion_files.len(), 2);
        let cursor_hooks_path = dir.path().join(".cursor/hooks.json");
        assert!(cursor_hooks_path.exists());
        let cursor_json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&cursor_hooks_path).unwrap()).expect("valid cursor hooks.json");
        assert_eq!(
            cursor_json["hooks"]["beforeShellExecution"][0]["command"],
            "agent-body hooks bridge pre_tool --client cursor"
        );
        assert_eq!(
            cursor_json["hooks"]["beforeReadFile"][0]["command"],
            "agent-body hooks bridge pre_tool --client cursor"
        );

        let codex = ClientHookGenerator::generate(ClientType::Codex, Some(dir.path()), false).unwrap();
        assert_eq!(codex.relative_path, "AGENTS.md");
        assert_eq!(codex.companion_files.len(), 2);
        assert!(dir.path().join("AGENTS.md").exists());
        let codex_bridge = dir.path().join(".codex/hooks/body_codex_bridge.py");
        assert!(codex_bridge.exists());
        assert!(codex.content.contains("agent-body hooks bridge pre_tool --client codex"));
        assert!(codex.content.contains("body_state"));
        assert!(!codex.content.contains("body_lock_acquire"));
        let codex_src = fs::read_to_string(&codex_bridge).unwrap();
        assert!(codex_src.contains("expect_json=False"));

        let hermes = ClientHookGenerator::generate(ClientType::Hermes, Some(dir.path()), false).unwrap();
        assert_eq!(hermes.relative_path, ".hermes/agent-body-rules.md");
        assert_eq!(hermes.companion_files.len(), 2);
        assert!(dir.path().join(".hermes/agent-body-rules.md").exists());
        assert!(hermes.content.contains("body_state"));
        assert!(!hermes.content.contains("body_lock_acquire"));
        let hermes_bridge = dir.path().join(".hermes/hooks/body_bridge.py");
        assert!(hermes_bridge.exists());
        let hermes_src = fs::read_to_string(&hermes_bridge).unwrap();
        assert!(hermes_src.contains("--client\", \"hermes\"") || hermes_src.contains("--client"));
        assert!(hermes_src.contains("replay-bench"));
        assert!(hermes_src.contains("expect_json=False"));
        assert!(hermes_src.contains("additional_context"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for exec_path in [&bridge_path, &codex_bridge, &hermes_bridge] {
                let mode = fs::metadata(exec_path).unwrap().permissions().mode();
                assert_eq!(mode & 0o111, 0o111, "{:?} 必须具有可执行权限", exec_path);
            }
        }
    }

    #[test]
    fn test_generate_without_out_dir_does_not_claim_written_and_avoids_dot_claude_nesting() {
        let no_dir = ClientHookGenerator::generate(ClientType::Claude, None, false).unwrap();
        assert!(no_dir.written_path.is_none());
        assert!(no_dir.companion_files.iter().all(|c| c.written_path.is_none()));

        let repo = tempdir().unwrap();
        let dot_claude = repo.path().join(".claude");
        fs::create_dir_all(&dot_claude).unwrap();
        let nested = ClientHookGenerator::generate(ClientType::Claude, Some(&dot_claude), false).unwrap();
        assert!(nested.written_path.is_some());
        assert!(repo.path().join("CLAUDE.md").exists());
        assert!(repo.path().join(".claude/settings.local.json").exists());
        assert!(!repo.path().join(".claude/.claude").exists());
    }

    #[test]
    fn test_issue_18_safe_merge_preserves_existing_files_and_idempotent() {
        let repo = tempdir().unwrap();
        let p = repo.path();
        fs::create_dir_all(p.join(".claude")).unwrap();
        fs::create_dir_all(p.join(".cursor")).unwrap();
        fs::create_dir_all(p.join(".git/hooks")).unwrap();

        fs::write(p.join("CLAUDE.md"), "# My Project\n- keep team rule 1\n").unwrap();
        let team_settings_raw = r#"{"permissions":{"allow":["Bash(ls:*)"]},"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"my-own-guard.sh"}]}]}}"#;
        fs::write(p.join(".claude/settings.json"), team_settings_raw).unwrap();
        fs::write(p.join("AGENTS.md"), "# AGENTS\nTeam: use pnpm, never npm.\n").unwrap();
        fs::write(p.join(".cursorrules"), "always use tabs.\n").unwrap();
        fs::write(
            p.join(".cursor/hooks.json"),
            r#"{"version":1,"hooks":{"beforeShellExecution":[{"command":"my-cursor-hook"}]}}"#,
        )
        .unwrap();
        fs::write(
            p.join(".git/hooks/post-commit"),
            "#!/bin/sh\necho \"MY POST-COMMIT HOOK\"\n",
        )
        .unwrap();
        fs::write(p.join(".ripgreprc"), "--max-columns=200\n").unwrap();

        // dry-run must report conflicts without touching any files
        let git_dry = ClientHookGenerator::generate(ClientType::Git, Some(p), true).unwrap();
        assert_eq!(git_dry.write_action, "preview_conflict");
        assert!(!git_dry.conflicts.is_empty());

        for client in [
            ClientType::Claude,
            ClientType::Cursor,
            ClientType::Codex,
            ClientType::Git,
        ] {
            ClientHookGenerator::generate(client, Some(p), false).unwrap();
        }
        // Second run must remain completely idempotent
        for client in [ClientType::Claude, ClientType::Cursor, ClientType::Codex] {
            ClientHookGenerator::generate(client, Some(p), false).unwrap();
        }

        let claude_md = fs::read_to_string(p.join("CLAUDE.md")).unwrap();
        assert!(claude_md.contains("keep team rule 1"));
        assert_eq!(claude_md.matches("<!-- agent-body:begin -->").count(), 1);
        assert_eq!(claude_md.matches("<!-- agent-body:end -->").count(), 1);

        // Team shared .claude/settings.json must remain byte-for-byte untouched
        assert_eq!(
            fs::read_to_string(p.join(".claude/settings.json")).unwrap(),
            team_settings_raw
        );
        let settings: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(p.join(".claude/settings.local.json")).unwrap(),
        )
        .unwrap();
        let pre_groups = settings["hooks"]["PreToolUse"].as_array().unwrap();
        let all_cmds: Vec<&str> = pre_groups
            .iter()
            .filter_map(|g| g["hooks"].as_array())
            .flatten()
            .filter_map(|h| h["command"].as_str())
            .collect();
        assert_eq!(
            all_cmds
                .iter()
                .filter(|c| c.contains("agent-body hooks bridge pre_tool"))
                .count(),
            2
        );

        assert!(fs::read_to_string(p.join("AGENTS.md"))
            .unwrap()
            .contains("never npm"));
        assert!(fs::read_to_string(p.join(".cursorrules"))
            .unwrap()
            .contains("always use tabs"));
        let cursor_hooks: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(p.join(".cursor/hooks.json")).unwrap())
                .unwrap();
        let before_shell = cursor_hooks["hooks"]["beforeShellExecution"]
            .as_array()
            .unwrap();
        assert!(before_shell
            .iter()
            .any(|v| v["command"] == "my-cursor-hook"));
        assert_eq!(
            before_shell
                .iter()
                .filter(|v| v["command"] == "agent-body hooks bridge pre_tool --client cursor")
                .count(),
            1
        );

        let post_commit = fs::read_to_string(p.join(".git/hooks/post-commit")).unwrap();
        assert!(post_commit.contains("MY POST-COMMIT HOOK"));

        let rg = fs::read_to_string(p.join(".ripgreprc")).unwrap();
        assert!(rg.contains("--max-columns=200"));
        assert_eq!(rg.matches("# >>> agent-body:begin >>>").count(), 1);

        // --force backs up custom post-commit before overwriting
        let forced =
            ClientHookGenerator::generate_with_force(ClientType::Git, Some(p), false, true)
                .unwrap();
        assert_eq!(forced.write_action, "backed_up_and_overwritten");
        let bak_path = forced.backup_path.expect("backup path created");
        assert!(Path::new(&bak_path).exists());
        assert!(fs::read_to_string(&bak_path)
            .unwrap()
            .contains("MY POST-COMMIT HOOK"));
        assert!(fs::read_to_string(p.join(".git/hooks/post-commit"))
            .unwrap()
            .contains("asset scan"));
    }

    #[test]
    fn test_render_hooks_json_resolves_binary_for_agy_and_cursor() {
        let agy_rendered = ClientHookGenerator::render_hooks_json(
            AGY_HOOKS_JSON_TEMPLATE,
            "/usr/local/bin/agent-body",
        );
        assert!(agy_rendered.contains("/usr/local/bin/agent-body hooks bridge pre_tool --client agy"));
        assert!(!agy_rendered.contains("\"agent-body hooks bridge "));

        let cursor_rendered = ClientHookGenerator::render_hooks_json(
            CURSOR_HOOKS_JSON_TEMPLATE,
            "/usr/local/bin/agent-body",
        );
        assert!(
            cursor_rendered.contains("/usr/local/bin/agent-body hooks bridge pre_tool --client cursor")
        );
        assert!(!cursor_rendered.contains("\"agent-body hooks bridge "));
    }
}
