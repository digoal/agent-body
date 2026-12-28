//! Opt-in Shell Shim 生命周期管理（RFC 24 / v1.4 B3）
//!
//! 职责：
//! - 管理 `~/.agent-body/shims/` 下受控薄垫片（`git`/`docker`/`psql`/`cargo`/`curl`）；
//! - 采用单二进制硬链接（跨设备退化为符号链接）实现零外部脚本运行时依赖；
//! - 绝不修改用户 `~/.zshrc`/`~/.bashrc`/全局 `PATH`，仅打印可复制的显式 opt-in 注入片段；
//! - 卸载严格仅清理受管垫片与清单，保留用户未受管文件，支持 100% 无残留回滚。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::hooks::client_uninstall::resolve_uninstall_paths;

/// 首批受控 Shell Shim 命令白名单集合
pub const SHIM_COMMANDS: &[&str] = &["git", "docker", "psql", "cargo", "curl"];

/// 自定义 Shim 目录环境变量（优先于默认 `<data_dir>/shims`）
pub const ENV_SHIM_DIR: &str = "AGENT_BODY_SHIM_DIR";

/// 紧急显式旁路环境变量（设为 `1` 时直接穿透执行真实命令）
pub const ENV_SHIM_BYPASS: &str = "AGENT_BODY_SHIM_BYPASS";

/// 受管垫片清单文件名
pub const SHIM_MANIFEST_FILE: &str = ".agent-body-shims.json";

/// 清单 Schema 版本
pub const SHIM_MANIFEST_SCHEMA: &str = "agent-body.shell_shims.v1";

/// 持久化于 `<shim_dir>/.agent-body-shims.json` 的受管垫片清单
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShimManifest {
    pub schema_version: String,
    pub installed_at: String,
    pub binary_path: String,
    pub commands: Vec<String>,
    #[serde(default)]
    pub link_modes: BTreeMap<String, String>,
}

/// 单个受控命令的垫片体检状态
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShimCommandStatus {
    pub command: String,
    pub installed: bool,
    pub managed: bool,
    pub link_kind: String,
    pub real_binary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// `agent-body shim install` 选项
#[derive(Debug, Clone, Default)]
pub struct ShimInstallOptions {
    pub shim_dir: Option<PathBuf>,
    pub commands: Vec<String>,
    pub binary_path: Option<PathBuf>,
    pub dry_run: bool,
    pub force: bool,
}

/// `agent-body shim install` 执行报告
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShimInstallReport {
    pub shim_dir: String,
    pub binary_path: String,
    pub dry_run: bool,
    pub installed: Vec<String>,
    pub skipped: Vec<String>,
    pub link_modes: BTreeMap<String, String>,
    pub warnings: Vec<String>,
    pub path_active: bool,
    pub activation_snippet: String,
}

/// `agent-body shim status` 体检报告
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShimStatusReport {
    pub shim_dir: String,
    pub installed: bool,
    pub path_active: bool,
    pub managed_commands: Vec<String>,
    pub active_commands: Vec<String>,
    pub missing_or_drifted: Vec<String>,
    pub commands: Vec<ShimCommandStatus>,
    pub enforcement_tier: String,
    pub activation_snippet: String,
}

/// `agent-body shim uninstall` 执行报告
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShimUninstallReport {
    pub shim_dir: String,
    pub dry_run: bool,
    pub removed: Vec<String>,
    pub preserved_unmanaged: Vec<String>,
    pub manifest_removed: bool,
    pub dir_removed: bool,
}

/// 判断命令名是否属于首批受控 Shell Shim 集合
pub fn is_supported_shim_command(cmd: &str) -> bool {
    SHIM_COMMANDS.contains(&cmd)
}

/// 解析默认 Shim 目录：优先 `AGENT_BODY_SHIM_DIR`，其次 `<data_dir>/shims`
pub fn default_shim_dir(custom_config: Option<&Path>) -> PathBuf {
    if let Ok(env_dir) = std::env::var(ENV_SHIM_DIR) {
        let trimmed = env_dir.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    let (_cfg_path, data_dir) = resolve_uninstall_paths(custom_config);
    data_dir.join("shims")
}

/// 生成显式 opt-in PATH 注入片段（绝不自动改写 shell 启动脚本）
pub fn format_activation_snippet(shim_dir: &Path) -> String {
    format!("export PATH=\"{}:$PATH\"", shim_dir.display())
}

/// 读取 `<shim_dir>/.agent-body-shims.json`（缺失或损坏返回 `None`）
pub fn read_shim_manifest(shim_dir: &Path) -> Option<ShimManifest> {
    let manifest_path = shim_dir.join(SHIM_MANIFEST_FILE);
    let content = fs::read_to_string(manifest_path).ok()?;
    serde_json::from_str::<ShimManifest>(&content).ok()
}

/// 检查 `path_env` 中是否已包含 `shim_dir`
pub fn is_shim_dir_on_path(shim_dir: &Path, path_env: &str) -> bool {
    let target_canon = fs::canonicalize(shim_dir).ok();
    let target_norm = normalize_dir_lexical(shim_dir);
    for entry in std::env::split_paths(path_env) {
        if entry.as_os_str().is_empty() {
            continue;
        }
        if normalize_dir_lexical(&entry) == target_norm {
            return true;
        }
        if let (Some(tc), Ok(ec)) = (&target_canon, fs::canonicalize(&entry)) {
            if &ec == tc {
                return true;
            }
        }
    }
    false
}

/// 扫描 `PATH` 解析真实外部二进制路径，严格跳过 `shim_dir` 以及与当前 `agent-body` 同 inode/规范路径的副本，
/// 从物理层面杜绝无限递归。
pub fn resolve_real_binary(cmd: &str, shim_dir: &Path, path_env: &str) -> Option<PathBuf> {
    if cmd.trim().is_empty() || cmd.contains('/') || cmd.contains('\\') {
        return None;
    }
    let shim_canon = fs::canonicalize(shim_dir).ok();
    let shim_norm = normalize_dir_lexical(shim_dir);
    let self_exe = std::env::current_exe().ok();
    let self_canon = self_exe.as_ref().and_then(|p| fs::canonicalize(p).ok());
    let self_identity = self_exe.as_ref().and_then(|p| file_inode_identity(p));

    for dir in std::env::split_paths(path_env) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        if normalize_dir_lexical(&dir) == shim_norm {
            continue;
        }
        if let (Some(sc), Ok(dc)) = (&shim_canon, fs::canonicalize(&dir)) {
            if &dc == sc {
                continue;
            }
        }
        let candidate = dir.join(cmd);
        let Ok(meta) = fs::metadata(&candidate) else {
            continue;
        };
        if !meta.is_file() || !is_executable_meta(&meta) {
            continue;
        }
        if is_same_binary(&candidate, self_canon.as_deref(), self_identity) {
            continue;
        }
        return Some(candidate);
    }
    None
}

/// 检查指定 `shim_dir` 是否已安装且至少存在 1 个完好的受管垫片（供 `SovereignLedgerEngine` 诚实分级使用）
pub fn has_active_shims(shim_dir: &Path) -> bool {
    let Some(manifest) = read_shim_manifest(shim_dir) else {
        return false;
    };
    if manifest.commands.is_empty() {
        return false;
    }
    manifest.commands.iter().any(|cmd| {
        let link = shim_dir.join(cmd);
        fs::metadata(&link).map(|m| m.is_file()).unwrap_or(false)
    })
}

/// 解析用户请求的命令列表（空则默认安装全部 5 个受控命令）
pub fn parse_shim_commands(raw: &[String]) -> Result<Vec<String>> {
    if raw.is_empty() {
        return Ok(SHIM_COMMANDS.iter().map(|s| (*s).to_string()).collect());
    }
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for item in raw {
        for part in item.split(',') {
            let cmd = part.trim().to_ascii_lowercase();
            if cmd.is_empty() {
                continue;
            }
            if cmd == "all" {
                return Ok(SHIM_COMMANDS.iter().map(|s| (*s).to_string()).collect());
            }
            if !is_supported_shim_command(&cmd) {
                bail!(
                    "不支持的 Shell Shim 命令 `{cmd}`（首批受控命令集合: {}）",
                    SHIM_COMMANDS.join(", ")
                );
            }
            if seen.insert(cmd.clone()) {
                out.push(cmd);
            }
        }
    }
    if out.is_empty() {
        return Ok(SHIM_COMMANDS.iter().map(|s| (*s).to_string()).collect());
    }
    Ok(out)
}

/// 安装 opt-in Shell Shims 到目标目录（不改写用户全局 `PATH` 或 shell rc 文件）
pub fn install_shims(opts: &ShimInstallOptions) -> Result<ShimInstallReport> {
    let commands = parse_shim_commands(&opts.commands)?;
    let shim_dir = opts
        .shim_dir
        .clone()
        .unwrap_or_else(|| default_shim_dir(None));
    let binary_path = match &opts.binary_path {
        Some(p) => p.clone(),
        None => std::env::current_exe().context("无法解析当前 agent-body 可执行文件路径")?,
    };
    if !binary_path.is_file() {
        bail!("目标 agent-body 二进制不存在: {}", binary_path.display());
    }
    let binary_canon = fs::canonicalize(&binary_path).unwrap_or_else(|_| binary_path.clone());
    let binary_identity = file_inode_identity(&binary_canon);
    let existing_manifest = read_shim_manifest(&shim_dir);
    let prev_managed: BTreeSet<String> = existing_manifest
        .as_ref()
        .map(|m| m.commands.iter().cloned().collect())
        .unwrap_or_default();

    let path_env = std::env::var("PATH").unwrap_or_default();
    let path_active = is_shim_dir_on_path(&shim_dir, &path_env);

    if !opts.dry_run {
        fs::create_dir_all(&shim_dir)
            .with_context(|| format!("创建 shim 目录失败: {}", shim_dir.display()))?;
        set_dir_permissions_0700(&shim_dir);
    }

    let mut installed = Vec::new();
    let mut skipped = Vec::new();
    let mut warnings = Vec::new();
    let mut link_modes = BTreeMap::new();

    for cmd in &commands {
        let link_path = shim_dir.join(cmd);
        let exists = fs::symlink_metadata(&link_path).is_ok();
        if exists {
            let already_managed = prev_managed.contains(cmd)
                || is_same_binary(&link_path, Some(&binary_canon), binary_identity);
            if !already_managed && !opts.force {
                skipped.push(cmd.clone());
                warnings.push(format!(
                    "跳过已存在的非托管文件 {}（如需替换请追加 --force）",
                    link_path.display()
                ));
                continue;
            }
            if !opts.dry_run {
                fs::remove_file(&link_path)
                    .with_context(|| format!("移除旧垫片失败: {}", link_path.display()))?;
            }
        }

        let mode = if opts.dry_run {
            "dry_run".to_string()
        } else {
            create_binary_link(&binary_canon, &link_path)?
        };
        link_modes.insert(cmd.clone(), mode);
        installed.push(cmd.clone());

        if resolve_real_binary(cmd, &shim_dir, &path_env).is_none() {
            warnings.push(format!(
                "当前 PATH 未检测到真实命令 `{cmd}`；运行前请确认宿主机已安装该工具"
            ));
        }
    }

    if !opts.dry_run {
        let mut merged_commands: BTreeSet<String> = prev_managed;
        for cmd in &installed {
            merged_commands.insert(cmd.clone());
        }
        let mut merged_modes = existing_manifest
            .map(|m| m.link_modes)
            .unwrap_or_default();
        for (k, v) in &link_modes {
            merged_modes.insert(k.clone(), v.clone());
        }
        let manifest = ShimManifest {
            schema_version: SHIM_MANIFEST_SCHEMA.to_string(),
            installed_at: Utc::now().to_rfc3339(),
            binary_path: binary_canon.to_string_lossy().to_string(),
            commands: merged_commands.into_iter().collect(),
            link_modes: merged_modes,
        };
        write_manifest_atomic(&shim_dir, &manifest)?;
    }

    Ok(ShimInstallReport {
        shim_dir: shim_dir.to_string_lossy().to_string(),
        binary_path: binary_canon.to_string_lossy().to_string(),
        dry_run: opts.dry_run,
        installed,
        skipped,
        link_modes,
        warnings,
        path_active,
        activation_snippet: format_activation_snippet(&shim_dir),
    })
}

/// 体检目标 `shim_dir` 的安装状态、PATH 激活状态与真实二进制解析结果
pub fn shim_status(shim_dir: &Path, path_env: &str) -> ShimStatusReport {
    let manifest = read_shim_manifest(shim_dir);
    let managed_set: BTreeSet<String> = manifest
        .as_ref()
        .map(|m| m.commands.iter().cloned().collect())
        .unwrap_or_default();
    let path_active = is_shim_dir_on_path(shim_dir, path_env);

    let mut all_cmds: Vec<String> = SHIM_COMMANDS.iter().map(|s| (*s).to_string()).collect();
    for m_cmd in &managed_set {
        if !all_cmds.contains(m_cmd) {
            all_cmds.push(m_cmd.clone());
        }
    }

    let mut commands = Vec::with_capacity(all_cmds.len());
    let mut active_commands = Vec::new();
    let mut missing_or_drifted = Vec::new();

    for cmd in all_cmds {
        let link_path = shim_dir.join(&cmd);
        let managed = managed_set.contains(&cmd);
        let real_binary = resolve_real_binary(&cmd, shim_dir, path_env)
            .map(|p| p.to_string_lossy().to_string());

        let (installed, link_kind, mut warning) = match fs::symlink_metadata(&link_path) {
            Ok(smeta) => {
                let kind = if smeta.file_type().is_symlink() {
                    "symlink"
                } else {
                    "hardlink_or_file"
                };
                let target_ok = fs::metadata(&link_path).map(|m| m.is_file()).unwrap_or(false);
                if target_ok {
                    (true, kind.to_string(), None)
                } else {
                    (
                        false,
                        "broken_symlink".to_string(),
                        Some("符号链接目标已失效，请重新执行 `agent-body shim install`".to_string()),
                    )
                }
            }
            Err(_) => (false, "absent".to_string(), None),
        };

        if managed && installed {
            active_commands.push(cmd.clone());
        } else if managed && !installed {
            missing_or_drifted.push(cmd.clone());
            if warning.is_none() {
                warning = Some("清单已登记但垫片文件缺失".to_string());
            }
        }
        if installed && real_binary.is_none() && warning.is_none() {
            warning = Some(format!("PATH 中未解析到 `{cmd}` 的真实二进制"));
        }

        commands.push(ShimCommandStatus {
            command: cmd,
            installed,
            managed,
            link_kind,
            real_binary,
            warning,
        });
    }

    let installed = !active_commands.is_empty();
    let enforcement_tier = if installed {
        "enforced_via_shim".to_string()
    } else {
        "soft_rules_only".to_string()
    };

    ShimStatusReport {
        shim_dir: shim_dir.to_string_lossy().to_string(),
        installed,
        path_active,
        managed_commands: managed_set.into_iter().collect(),
        active_commands,
        missing_or_drifted,
        commands,
        enforcement_tier,
        activation_snippet: format_activation_snippet(shim_dir),
    }
}

/// 无残留卸载受管 Shell Shims（绝不删除目录内用户未受管文件）
pub fn uninstall_shims(shim_dir: &Path, dry_run: bool) -> Result<ShimUninstallReport> {
    if !shim_dir.exists() {
        return Ok(ShimUninstallReport {
            shim_dir: shim_dir.to_string_lossy().to_string(),
            dry_run,
            removed: Vec::new(),
            preserved_unmanaged: Vec::new(),
            manifest_removed: false,
            dir_removed: false,
        });
    }

    let manifest = read_shim_manifest(shim_dir);
    let mut managed_names: BTreeSet<String> = manifest
        .as_ref()
        .map(|m| m.commands.iter().cloned().collect())
        .unwrap_or_default();

    let self_exe = std::env::current_exe().ok();
    let self_canon = self_exe.as_ref().and_then(|p| fs::canonicalize(p).ok());
    let self_identity = self_exe.as_ref().and_then(|p| file_inode_identity(p));
    let manifest_bin_canon = manifest
        .as_ref()
        .and_then(|m| fs::canonicalize(&m.binary_path).ok());

    for &cmd in SHIM_COMMANDS {
        let candidate = shim_dir.join(cmd);
        if fs::symlink_metadata(&candidate).is_ok()
            && (is_same_binary(&candidate, self_canon.as_deref(), self_identity)
                || manifest_bin_canon
                    .as_deref()
                    .map(|b| is_same_binary(&candidate, Some(b), file_inode_identity(b)))
                    .unwrap_or(false))
        {
            managed_names.insert(cmd.to_string());
        }
    }

    let mut removed = Vec::new();
    for cmd in &managed_names {
        let target = shim_dir.join(cmd);
        if fs::symlink_metadata(&target).is_ok() {
            if !dry_run {
                fs::remove_file(&target)
                    .with_context(|| format!("删除受管垫片失败: {}", target.display()))?;
            }
            removed.push(cmd.clone());
        }
    }

    let manifest_path = shim_dir.join(SHIM_MANIFEST_FILE);
    let mut manifest_removed = false;
    if fs::symlink_metadata(&manifest_path).is_ok() {
        if !dry_run {
            fs::remove_file(&manifest_path)
                .with_context(|| format!("删除垫片清单失败: {}", manifest_path.display()))?;
        }
        manifest_removed = true;
    }

    let mut preserved_unmanaged = Vec::new();
    let mut remaining_count = 0usize;
    if let Ok(entries) = fs::read_dir(shim_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if dry_run && (removed.contains(&name) || (manifest_removed && name == SHIM_MANIFEST_FILE)) {
                continue;
            }
            remaining_count += 1;
            preserved_unmanaged.push(name);
        }
    }
    preserved_unmanaged.sort();

    let mut dir_removed = false;
    if remaining_count == 0 {
        if !dry_run {
            if fs::remove_dir(shim_dir).is_ok() {
                dir_removed = true;
            }
        } else {
            dir_removed = true;
        }
    }

    Ok(ShimUninstallReport {
        shim_dir: shim_dir.to_string_lossy().to_string(),
        dry_run,
        removed,
        preserved_unmanaged,
        manifest_removed,
        dir_removed,
    })
}

/// 人类可读格式化：`shim install`
pub fn format_install_report(rep: &ShimInstallReport) -> String {
    let mut out = String::new();
    let mode = if rep.dry_run { "Dry-Run 预览" } else { "安装完成" };
    out.push_str(&format!("[agent-body shim install] {mode}\n"));
    out.push_str(&format!("  垫片目录: {}\n", rep.shim_dir));
    out.push_str(&format!("  绑定主体: {}\n", rep.binary_path));
    let action_label = if rep.dry_run { "计划安装" } else { "已安装" };
    out.push_str(&format!(
        "  {action_label}({}): {}\n",
        rep.installed.len(),
        if rep.installed.is_empty() {
            "-".to_string()
        } else {
            rep.installed.join(", ")
        }
    ));
    if !rep.skipped.is_empty() {
        out.push_str(&format!("  已跳过: {}\n", rep.skipped.join(", ")));
    }
    out.push_str(&format!(
        "  当前 PATH 状态: {}\n",
        if rep.path_active {
            "已前置激活"
        } else {
            "未激活（默认不改写全局 PATH，请按需显式启用）"
        }
    ));
    if !rep.path_active {
        out.push_str(&format!("  启用片段: {}\n", rep.activation_snippet));
    }
    for warn in &rep.warnings {
        out.push_str(&format!("  [WARN] {warn}\n"));
    }
    out
}

/// 人类可读格式化：`shim status`
pub fn format_status_report(rep: &ShimStatusReport) -> String {
    let mut out = String::new();
    out.push_str("[agent-body shim status]\n");
    out.push_str(&format!("  垫片目录: {}\n", rep.shim_dir));
    out.push_str(&format!(
        "  安装状态: {} | PATH 激活: {} | 强制力分级: {}\n",
        if rep.installed { "installed" } else { "not_installed" },
        if rep.path_active { "active" } else { "inactive" },
        rep.enforcement_tier
    ));
    for item in &rep.commands {
        let state = if item.installed && item.managed {
            "ACTIVE"
        } else if item.installed {
            "UNMANAGED"
        } else if item.managed {
            "MISSING"
        } else {
            "OFF"
        };
        let real = item.real_binary.as_deref().unwrap_or("<not found in PATH>");
        out.push_str(&format!(
            "  - {:<8} [{:<9}] kind={:<16} real={}\n",
            item.command, state, item.link_kind, real
        ));
        if let Some(w) = &item.warning {
            out.push_str(&format!("      warn: {w}\n"));
        }
    }
    if !rep.path_active {
        out.push_str(&format!("  显式启用: {}\n", rep.activation_snippet));
    }
    out
}

/// 人类可读格式化：`shim uninstall`
pub fn format_uninstall_report(rep: &ShimUninstallReport) -> String {
    let mut out = String::new();
    let mode = if rep.dry_run { "Dry-Run 预览" } else { "卸载完成" };
    out.push_str(&format!("[agent-body shim uninstall] {mode}\n"));
    out.push_str(&format!("  垫片目录: {}\n", rep.shim_dir));
    out.push_str(&format!(
        "  已移除垫片({}): {}\n",
        rep.removed.len(),
        if rep.removed.is_empty() {
            "-".to_string()
        } else {
            rep.removed.join(", ")
        }
    ));
    out.push_str(&format!(
        "  清理清单: {} | 移除空目录: {}\n",
        rep.manifest_removed, rep.dir_removed
    ));
    if !rep.preserved_unmanaged.is_empty() {
        out.push_str(&format!(
            "  已保留非托管文件: {}\n",
            rep.preserved_unmanaged.join(", ")
        ));
    }
    out
}

fn write_manifest_atomic(shim_dir: &Path, manifest: &ShimManifest) -> Result<()> {
    let final_path = shim_dir.join(SHIM_MANIFEST_FILE);
    let tmp_path = shim_dir.join(format!("{SHIM_MANIFEST_FILE}.tmp"));
    let body = serde_json::to_string_pretty(manifest)?;
    fs::write(&tmp_path, body)
        .with_context(|| format!("写入临时清单失败: {}", tmp_path.display()))?;
    fs::rename(&tmp_path, &final_path)
        .with_context(|| format!("落盘垫片清单失败: {}", final_path.display()))?;
    Ok(())
}

fn create_binary_link(binary: &Path, link_path: &Path) -> Result<String> {
    if fs::hard_link(binary, link_path).is_ok() {
        return Ok("hardlink".to_string());
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(binary, link_path).with_context(|| {
            format!(
                "创建符号链接失败: {} -> {}",
                link_path.display(),
                binary.display()
            )
        })?;
        Ok("symlink".to_string())
    }
    #[cfg(not(unix))]
    {
        fs::copy(binary, link_path).with_context(|| {
            format!(
                "复制垫片二进制失败: {} -> {}",
                binary.display(),
                link_path.display()
            )
        })?;
        Ok("copy".to_string())
    }
}

fn normalize_dir_lexical(path: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    if s.len() > 1 {
        s.trim_end_matches('/').to_string()
    } else {
        s
    }
}

#[cfg(unix)]
fn file_inode_identity(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::metadata(path).ok()?;
    Some((meta.dev(), meta.ino()))
}

#[cfg(not(unix))]
fn file_inode_identity(_path: &Path) -> Option<(u64, u64)> {
    None
}

#[cfg(unix)]
fn is_executable_meta(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    (meta.permissions().mode() & 0o111) != 0
}

#[cfg(not(unix))]
fn is_executable_meta(_meta: &fs::Metadata) -> bool {
    true
}

#[cfg(unix)]
fn set_dir_permissions_0700(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let perms = fs::Permissions::from_mode(0o700);
    if let Err(err) = fs::set_permissions(path, perms) {
        eprintln!(
            "[agent-body][WARN] 设置 shim 目录权限 0700 失败 ({}): {err}",
            path.display()
        );
    }
}

#[cfg(not(unix))]
fn set_dir_permissions_0700(_path: &Path) {}

fn is_same_binary(
    candidate: &Path,
    reference_canon: Option<&Path>,
    reference_identity: Option<(u64, u64)>,
) -> bool {
    if let (Some(ref_id), Some(cand_id)) = (reference_identity, file_inode_identity(candidate)) {
        if ref_id == cand_id {
            return true;
        }
    }
    if let (Some(ref_c), Ok(cand_c)) = (reference_canon, fs::canonicalize(candidate)) {
        if cand_c == ref_c {
            return true;
        }
    }
    false
}
