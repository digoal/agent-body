//! SKILL 冷库托管底层文件系统、校验、哈希与令牌估算辅助函数。

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::scanner::SkillCatalogScanner;
use crate::config::restrict_private_permissions;
use crate::scanner::metadata::{PromptInjectionScanner, SecretRedactor};

/// 严格校验 `conv_id`（拒绝路径穿越、斜杠、空字节与非法字符）
pub fn validate_safe_conv_id(conv_id: &str) -> Result<String> {
    let trimmed = conv_id.trim();
    if trimmed.is_empty() {
        bail!("conv_id 不能为空");
    }
    if trimmed.len() > 64 {
        bail!("conv_id 长度超出上限 (64)");
    }
    if trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
    {
        bail!("conv_id 包含非法路径字符: '{}'", trimmed);
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        bail!(
            "conv_id 仅允许 ASCII 字母/数字/点/下划线/连字符: '{}'",
            trimmed
        );
    }
    if trimmed == "." {
        bail!("conv_id 不能为 '.'");
    }
    Ok(trimmed.to_string())
}

/// 严格校验 Skill 名称（拒绝路径分隔符、路径穿越与空字节）
pub fn validate_safe_skill_name(name: &str) -> Result<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        bail!("非法 skill_name: '{}'", trimmed);
    }
    if trimmed.len() > 128 {
        bail!("skill_name 长度超出上限 (128)");
    }
    if trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.contains('\0')
    {
        bail!("skill_name 包含非法路径字符: '{}'", trimmed);
    }
    Ok(trimmed.to_string())
}

/// 确定性 token 估算（兼顾中文 CJK 与英文/ASCII）
pub fn estimate_skill_tokens(text: &str) -> usize {
    if text.trim().is_empty() {
        return 0;
    }
    let mut cjk_chars = 0usize;
    let mut other_chars = 0usize;
    for c in text.chars() {
        if is_cjk_char(c) {
            cjk_chars += 1;
        } else if !c.is_whitespace() {
            other_chars += 1;
        }
    }
    let cjk_tok = (cjk_chars * 2).div_ceil(3);
    let other_tok = other_chars.div_ceil(4);
    (cjk_tok + other_tok).max(1)
}

fn is_cjk_char(c: char) -> bool {
    matches!(
        c as u32,
        0x2E80..=0x2EFF
            | 0x3000..=0x303F
            | 0x3040..=0x30FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0xFF00..=0xFFEF
    )
}

pub fn detect_client_from_path(path: &Path) -> String {
    let s = path.to_string_lossy().to_ascii_lowercase();
    if s.contains(".gemini") {
        "antigravity".to_string()
    } else if s.contains(".claude") {
        "claude".to_string()
    } else if s.contains(".cursor") {
        "cursor".to_string()
    } else if s.contains(".hermes") {
        "hermes".to_string()
    } else if s.contains(".agents") {
        "agents".to_string()
    } else if s.contains(".agent-body") {
        "agent-body".to_string()
    } else {
        "custom".to_string()
    }
}

pub(super) fn is_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

pub(super) fn atomic_write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("创建目录失败: {}", parent.display()))?;
    }
    let tmp = path.with_extension(format!("json.tmp.{}", uuid::Uuid::new_v4()));
    let body = serde_json::to_vec_pretty(value)?;
    {
        let mut f = fs::File::create(&tmp)
            .with_context(|| format!("创建临时文件失败: {}", tmp.display()))?;
        f.write_all(&body)?;
        f.sync_all()?;
    }
    restrict_private_permissions(&tmp, false);
    fs::rename(&tmp, path)
        .with_context(|| format!("原子写入失败: {} -> {}", tmp.display(), path.display()))?;
    restrict_private_permissions(path, false);
    Ok(())
}

pub(super) fn sanitize_text_with_flag(raw: &str) -> (String, bool) {
    let scan = PromptInjectionScanner::scan_and_sanitize(raw);
    let redacted = SecretRedactor::redact(&scan.sanitized);
    let flagged = scan.suspected || redacted != scan.sanitized;
    (redacted, flagged)
}

pub(super) fn extract_skill_frontmatter(content: &str, fallback_name: &str) -> (String, String) {
    SkillCatalogScanner::extract_frontmatter(content, fallback_name)
}

fn collect_dir_files_sorted(
    root: &Path,
    current: &Path,
    out: &mut Vec<(PathBuf, PathBuf)>,
) -> Result<()> {
    let entries = fs::read_dir(current)
        .with_context(|| format!("读取目录失败: {}", current.display()))?;
    for entry_res in entries {
        let entry = entry_res?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            bail!("拒绝处理不安全符号链接: {}", path.display());
        }
        if meta.is_dir() {
            collect_dir_files_sorted(root, &path, out)?;
        } else if meta.is_file() {
            let rel = path.strip_prefix(root)?.to_path_buf();
            out.push((rel, path));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(())
}

/// 计算目录内所有文件的确定性 SHA-256（拒绝目录内包含符号链接）
pub fn sha256_dir_contents(dir: &Path) -> Result<String> {
    if is_symlink(dir) {
        bail!("拒绝哈希符号链接目录: {}", dir.display());
    }
    let mut files = Vec::new();
    collect_dir_files_sorted(dir, dir, &mut files)?;
    let mut hasher = Sha256::new();
    for (rel, full) in files {
        let rel_str = rel.to_string_lossy();
        hasher.update(rel_str.as_bytes());
        hasher.update(b"\0");
        let bytes = fs::read(&full)
            .with_context(|| format!("读取文件失败: {}", full.display()))?;
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(&bytes);
        hasher.update(b"\n");
    }
    let digest = hasher.finalize();
    Ok(digest.iter().map(|b| format!("{:02x}", b)).collect())
}

fn copy_dir_recursive_no_symlinks(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst).with_context(|| format!("创建目标目录失败: {}", dst.display()))?;
    for entry_res in fs::read_dir(src)? {
        let entry = entry_res?;
        let src_path = entry.path();
        let meta = fs::symlink_metadata(&src_path)?;
        if meta.file_type().is_symlink() {
            bail!("拒绝复制不安全符号链接: {}", src_path.display());
        }
        let dst_path = dst.join(entry.file_name());
        if meta.is_dir() {
            copy_dir_recursive_no_symlinks(&src_path, &dst_path)?;
        } else if meta.is_file() {
            fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

/// 物理搬移目录（优先 `fs::rename`，跨盘 `EXDEV` 时回退 copy + verify SHA-256 + remove）
pub fn move_dir_with_exdev_fallback(src: &Path, dst: &Path) -> Result<()> {
    if is_symlink(src) {
        bail!("拒绝搬移符号链接: {}", src.display());
    }
    if !src.is_dir() {
        bail!("源路径不是目录: {}", src.display());
    }
    if dst.exists() || is_symlink(dst) {
        bail!("目标路径已存在，拒绝覆盖: {}", dst.display());
    }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(err) => {
            let is_exdev = err.raw_os_error() == Some(18)
                || err.to_string().to_ascii_lowercase().contains("cross-device");
            if !is_exdev {
                return Err(err).with_context(|| {
                    format!("搬移目录失败: {} -> {}", src.display(), dst.display())
                });
            }
            let src_hash = sha256_dir_contents(src)?;
            copy_dir_recursive_no_symlinks(src, dst)?;
            let dst_hash = sha256_dir_contents(dst)?;
            if src_hash != dst_hash {
                if let Err(rm_err) = fs::remove_dir_all(dst) {
                    eprintln!(
                        "[SkillVault][WARN] 跨盘搬移校验失败后清理临时目标失败 ({}): {}",
                        dst.display(),
                        rm_err
                    );
                }
                bail!("跨盘搬移 SHA-256 校验不一致，已中止并保留源目录");
            }
            fs::remove_dir_all(src)?;
            Ok(())
        }
    }
}

pub(super) fn find_native_skill_dir(
    skill_name_or_path: &str,
    native_dirs: &[PathBuf],
) -> Result<PathBuf> {
    let trimmed = skill_name_or_path.trim();
    if trimmed.is_empty() {
        bail!("必须指定 skill 名称或路径");
    }
    let as_path = Path::new(trimmed);
    if as_path.is_absolute() || trimmed.contains('/') || trimmed.contains('\\') {
        if is_symlink(as_path) {
            bail!("拒绝停泊符号链接路径: {}", as_path.display());
        }
        if !as_path.is_dir() || !as_path.join("SKILL.md").is_file() {
            bail!(
                "目标路径不是有效的 SKILL 目录（缺少 SKILL.md）: {}",
                as_path.display()
            );
        }
        let canon_target = fs::canonicalize(as_path)
            .with_context(|| format!("解析 SKILL 目录真实路径失败: {}", as_path.display()))?;
        let in_native_root = native_dirs
            .iter()
            .filter_map(|root| fs::canonicalize(root).ok())
            .any(|canon_root| canon_target.starts_with(&canon_root) && canon_target != canon_root);
        if !in_native_root {
            bail!(
                "拒绝停泊非原生技能目录之外的路径: {}",
                as_path.display()
            );
        }
        return Ok(canon_target);
    }
    let safe_name = validate_safe_skill_name(trimmed)?;
    for root in native_dirs {
        let candidate = root.join(&safe_name);
        if is_symlink(&candidate) {
            continue;
        }
        if candidate.is_dir() && candidate.join("SKILL.md").is_file() {
            return Ok(candidate);
        }
    }
    for root in native_dirs {
        if !root.is_dir() {
            continue;
        }
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry_res in entries {
            let Ok(entry) = entry_res else {
                continue;
            };
            let candidate = entry.path();
            if is_symlink(&candidate) || !candidate.is_dir() {
                continue;
            }
            let skill_md = candidate.join("SKILL.md");
            if let Ok(raw) = fs::read_to_string(&skill_md) {
                let fallback = candidate.file_name().and_then(|n| n.to_str()).unwrap_or("");
                let (fm_name, _) = extract_skill_frontmatter(&raw, fallback);
                if fm_name == safe_name {
                    return Ok(candidate);
                }
            }
        }
    }
    bail!("在原生 SKILL 目录中未找到 '{}'", safe_name)
}

#[cfg(unix)]
pub(super) fn create_dir_symlink(target: &Path, link: &Path) -> Result<()> {
    std::os::unix::fs::symlink(target, link)
        .with_context(|| format!("创建软链失败: {} -> {}", link.display(), target.display()))
}

#[cfg(not(unix))]
pub(super) fn create_dir_symlink(_target: &Path, _link: &Path) -> Result<()> {
    bail!("当前平台暂不支持 Stage 临时软链模式，请改用 Inject 模式")
}
