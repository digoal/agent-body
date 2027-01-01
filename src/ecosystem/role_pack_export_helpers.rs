//! FDE 岗位包导出脱敏、别名映射与残留审计辅助函数 (`role_pack_export_helpers`)
//!
//! 自 `role_pack_export.rs` 拆分，保持单文件生产代码卫生规约（零外部行为变化）。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, Context, Result};
use regex::Regex;

use crate::ecosystem::role_pack::{has_secret_leak, RolePackBundle};

pub(super) const PRIVATE_IPV4_RE: &str = r"\b(?:10\.\d{1,3}\.\d{1,3}\.\d{1,3}|127\.\d{1,3}\.\d{1,3}\.\d{1,3}|192\.168\.\d{1,3}\.\d{1,3}|172\.(?:1[6-9]|2\d|3[01])\.\d{1,3}\.\d{1,3})\b";
pub(super) const INTERNAL_DOMAIN_RE: &str =
    r"(?i)\b(?:[a-z0-9-]+\.)+(?:internal|corp|local|lan|example\.com)\b";
pub(super) const EMAIL_RE: &str = r"(?i)\b[a-z0-9._%+-]+@[a-z0-9.-]+\.[a-z]{2,}\b";

// ── Alias Map Loading & Validation ────────────────────────────────────────────

/// 从 TOML 或 JSON 文件加载自定义业务别名替换映射。
/// 同时支持平铺键值对与 `[aliases]` / `{"aliases": {...}}` 分组写法。
pub fn load_alias_map_file(path: &Path) -> Result<BTreeMap<String, String>> {
    let raw = fs::read_to_string(path)
        .with_context(|| format!("读取 alias-map 文件失败: {}", path.display()))?;
    let trimmed = raw.trim_start();
    let is_json = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("json"))
        .unwrap_or(false)
        || trimmed.starts_with('{');

    let mut map = BTreeMap::new();
    if is_json {
        let val: serde_json::Value = serde_json::from_str(&raw)
            .with_context(|| format!("解析 JSON alias-map 失败: {}", path.display()))?;
        let obj = val
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("alias-map JSON 顶层必须是对象"))?;
        let target = if obj.len() == 1 {
            if let Some(sub) = obj.get("aliases").and_then(|v| v.as_object()) {
                sub
            } else {
                obj
            }
        } else {
            obj
        };
        for (k, v) in target {
            let Some(s) = v.as_str() else {
                bail!("alias-map 键 '{k}' 的目标值必须是字符串");
            };
            map.insert(k.clone(), s.to_string());
        }
    } else {
        let val: toml::Value = toml::from_str(&raw)
            .with_context(|| format!("解析 TOML alias-map 失败: {}", path.display()))?;
        let tbl = val
            .as_table()
            .ok_or_else(|| anyhow::anyhow!("alias-map TOML 顶层必须是表"))?;
        let target = if tbl.len() == 1 {
            if let Some(sub) = tbl.get("aliases").and_then(|v| v.as_table()) {
                sub
            } else {
                tbl
            }
        } else {
            tbl
        };
        for (k, v) in target {
            let Some(s) = v.as_str() else {
                bail!("alias-map 键 '{k}' 的目标值必须是字符串");
            };
            map.insert(k.clone(), s.to_string());
        }
    }

    validate_alias_map(&map)?;
    Ok(map)
}

pub(super) fn validate_alias_map(map: &BTreeMap<String, String>) -> Result<()> {
    let re_ip = Regex::new(PRIVATE_IPV4_RE)?;
    let re_domain = Regex::new(INTERNAL_DOMAIN_RE)?;
    let re_email = Regex::new(EMAIL_RE)?;

    for (raw_k, raw_v) in map {
        let k = raw_k.trim();
        let v = raw_v.trim();
        if k.is_empty() || k.chars().count() < 2 {
            bail!("alias-map 源键 '{raw_k}' 非法：去除空白后至少需要 2 个字符");
        }
        if k.starts_with('<') && k.ends_with('>') {
            bail!("alias-map 源键 '{k}' 非法：不得使用占位符形式 '<...>'");
        }
        if v.is_empty() {
            bail!("alias-map 键 '{k}' 的目标值不能为空");
        }
        if v.contains(k) {
            bail!("alias-map 键 '{k}' -> '{v}' 非法：目标值不得包含源键（禁止伪去敏）");
        }
        if has_secret_leak(v) {
            bail!("alias-map 键 '{k}' 的目标值命中明文密钥/私钥特征，已 fail-closed 拒收");
        }
        if let Some(m) = re_ip.find(v) {
            bail!("alias-map 键 '{k}' 的目标值包含私有 IPv4 '{}'，已 fail-closed 拒收", m.as_str());
        }
        if let Some(m) = re_domain.find(v) {
            bail!("alias-map 键 '{k}' 的目标值包含内网域名 '{}'，已 fail-closed 拒收", m.as_str());
        }
        if let Some(m) = re_email.find(v) {
            bail!("alias-map 键 '{k}' 的目标值包含邮箱 '{}'，已 fail-closed 拒收", m.as_str());
        }
    }
    Ok(())
}

pub(super) fn ordered_alias_pairs(alias_map: &BTreeMap<String, String>) -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = alias_map
        .iter()
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    pairs.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
    pairs
}

pub(super) fn alias_value_to_safe_token(value: &str) -> String {
    let stripped = value.replace(['<', '>'], "");
    let normalized: String = stripped
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = normalized
        .trim_matches(|c| c == '_' || c == '-' || c == '.')
        .to_ascii_lowercase();
    if trimmed.is_empty() {
        "alias_entity".to_string()
    } else {
        trimmed
    }
}

pub(super) fn alias_value_to_env_token(value: &str) -> String {
    let stripped = value.replace(['<', '>'], "");
    let normalized: String = stripped
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = normalized.trim_matches('_');
    if trimmed.is_empty() {
        "ALIAS_ENTITY".to_string()
    } else {
        trimmed.to_string()
    }
}

pub(super) fn sanitize_env_var_with_aliases(env: &str, aliases: &[(String, String)]) -> String {
    let mut out = env.to_string();
    let mut changed = false;
    for (k, v) in aliases {
        let upper_k = k.to_ascii_uppercase();
        if out.contains(&upper_k) {
            out = out.replace(&upper_k, &alias_value_to_env_token(v));
            changed = true;
        } else if out.contains(k.as_str()) {
            out = out.replace(k.as_str(), &alias_value_to_env_token(v));
            changed = true;
        }
    }
    if !changed {
        return out;
    }
    let cleaned: String = out
        .chars()
        .map(|c| {
            if c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('_');
    if trimmed.is_empty() {
        "SANITIZED_ENV".to_string()
    } else {
        trimmed.to_string()
    }
}

// ── Sanitization Helpers ──────────────────────────────────────────────────────

pub(super) fn normalize_path_for_overlap(path: &Path) -> PathBuf {
    let anchored = if path.is_absolute() {
        path.to_path_buf()
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(path)
    } else {
        path.to_path_buf()
    };

    let mut collapsed = PathBuf::new();
    for comp in anchored.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(collapsed.components().next_back(), Some(Component::Normal(_))) {
                    collapsed.pop();
                }
            }
            other => collapsed.push(other.as_os_str()),
        }
    }

    let mut existing = collapsed;
    let mut missing = Vec::new();
    while !existing.exists() {
        if let Some(name) = existing.file_name() {
            missing.push(name.to_os_string());
        }
        if !existing.pop() {
            break;
        }
    }
    let mut base = fs::canonicalize(&existing).unwrap_or(existing);
    for seg in missing.into_iter().rev() {
        base.push(seg);
    }
    base
}

pub(super) fn is_overlapping_dir(a: &Path, b: &Path) -> bool {
    let ca = normalize_path_for_overlap(a);
    let cb = normalize_path_for_overlap(b);
    ca == cb || cb.starts_with(&ca) || ca.starts_with(&cb)
}

pub(super) fn extract_ddl_table_names(bundle: &RolePackBundle) -> Vec<String> {
    let mut tables = BTreeSet::new();
    let Ok(re) = Regex::new(
        r"(?im)\bCREATE\s+TABLE\s+(?:IF\s+NOT\s+EXISTS\s+)?(?:[a-zA-Z0-9_]+\.)?([a-zA-Z_][a-zA-Z0-9_]*)",
    ) else {
        return Vec::new();
    };
    for src in &bundle.corpus.sources {
        if src.slot != "data_schema" {
            continue;
        }
        let path = bundle.pack_dir.join(&src.path);
        if let Ok(raw) = fs::read_to_string(&path) {
            for cap in re.captures_iter(&raw) {
                if let Some(m) = cap.get(1) {
                    let name = m.as_str().to_string();
                    if name.len() >= 5 {
                        tables.insert(name);
                    }
                }
            }
        }
    }
    tables.into_iter().collect()
}

pub(super) fn sanitize_text(
    input: &str,
    aliases: &[(String, String)],
    literals: &[String],
) -> String {
    let mut out = crate::ecosystem::role_pack_sanitize::sanitize_secret_and_enterprise_pii(input);
    if let Ok(re_ip) = Regex::new(PRIVATE_IPV4_RE) {
        out = re_ip.replace_all(&out, "<PRIVATE_IP>").into_owned();
    }
    if let Ok(re_email) = Regex::new(EMAIL_RE) {
        out = re_email.replace_all(&out, "<CONTACT_EMAIL>").into_owned();
    }
    if let Ok(re_domain) = Regex::new(INTERNAL_DOMAIN_RE) {
        out = re_domain.replace_all(&out, "<INTERNAL_HOST>").into_owned();
    }
    for (k, v) in aliases {
        out = out.replace(k.as_str(), v.as_str());
    }
    for lit in literals {
        if lit.len() >= 4 && !lit.starts_with('<') {
            out = out.replace(lit, "<PRIMARY_ENTITY>");
        }
    }
    out
}

pub(super) fn sanitize_identifier(
    input: &str,
    aliases: &[(String, String)],
    literals: &[String],
) -> String {
    let mut out = input.to_string();
    if let Ok(re_ip) = Regex::new(PRIVATE_IPV4_RE) {
        out = re_ip.replace_all(&out, "private_ip").into_owned();
    }
    if let Ok(re_email) = Regex::new(EMAIL_RE) {
        out = re_email.replace_all(&out, "contact_email").into_owned();
    }
    if let Ok(re_domain) = Regex::new(INTERNAL_DOMAIN_RE) {
        out = re_domain.replace_all(&out, "internal_host").into_owned();
    }
    for (k, v) in aliases {
        if out.contains(k.as_str()) {
            out = out.replace(k.as_str(), &alias_value_to_safe_token(v));
        }
    }
    for lit in literals {
        let t = lit.trim();
        if t.len() >= 4 && !t.starts_with('<') {
            out = out.replace(t, "primary_entity");
        }
    }
    let normalized: String = out
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = normalized.trim_matches(|c| c == '_' || c == '-' || c == '.');
    if trimmed.is_empty() {
        "sanitized_id".to_string()
    } else {
        trimmed.to_string()
    }
}

pub(super) fn dedup_identifier(base: String, used: &mut BTreeSet<String>) -> String {
    if used.insert(base.clone()) {
        return base;
    }
    let mut idx = 2usize;
    loop {
        let candidate = format!("{base}-{idx}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
        idx += 1;
    }
}

pub(super) fn sanitize_relative_path(
    path: &str,
    aliases: &[(String, String)],
    literals: &[String],
) -> String {
    let mut segments = Vec::new();
    for raw_seg in path.replace('\\', "/").split('/') {
        if raw_seg.is_empty() {
            continue;
        }
        let mut seg = raw_seg.to_string();
        for (k, v) in aliases {
            if seg.contains(k.as_str()) {
                seg = seg.replace(k.as_str(), &alias_value_to_safe_token(v));
            }
        }
        for lit in literals {
            let t = lit.trim();
            if t.len() >= 4 && !t.starts_with('<') {
                seg = seg.replace(t, "primary_entity");
            }
        }
        seg = seg.replace(['<', '>'], "");
        if seg.is_empty() {
            seg = "sanitized_entry".to_string();
        }
        segments.push(seg);
    }
    if segments.is_empty() {
        "sanitized_file.txt".to_string()
    } else {
        segments.join("/")
    }
}

pub(super) fn dedup_relative_path(path: String, used: &mut BTreeSet<String>) -> String {
    if used.insert(path.clone()) {
        return path;
    }
    let (dir_prefix, file_name) = match path.rfind('/') {
        Some(pos) => (&path[..=pos], &path[pos + 1..]),
        None => ("", path.as_str()),
    };
    let (stem, ext) = match file_name.rfind('.') {
        Some(pos) if pos > 0 => (&file_name[..pos], &file_name[pos..]),
        _ => (file_name, ""),
    };
    let mut idx = 2usize;
    loop {
        let candidate = format!("{dir_prefix}{stem}_{idx}{ext}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
        idx += 1;
    }
}

pub(super) fn sanitize_toml_value(
    val: &mut toml::Value,
    aliases: &[(String, String)],
    literals: &[String],
) {
    match val {
        toml::Value::String(s) => {
            *s = sanitize_text(s, aliases, literals);
        }
        toml::Value::Array(items) => {
            for item in items {
                sanitize_toml_value(item, aliases, literals);
            }
        }
        toml::Value::Table(map) => {
            let mut rebuilt = toml::map::Map::new();
            let entries: Vec<(String, toml::Value)> = std::mem::take(map).into_iter().collect();
            for (k, mut v) in entries {
                let new_key = sanitize_identifier(&k, aliases, literals);
                sanitize_toml_value(&mut v, aliases, literals);
                rebuilt.insert(new_key, v);
            }
            *map = rebuilt;
        }
        _ => {}
    }
}

// ── Audit Helpers ─────────────────────────────────────────────────────────────

pub(super) fn collect_files_recursive(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let p = entry.path();
        if p.is_dir() {
            collect_files_recursive(&p, out)?;
        } else {
            out.push(p);
        }
    }
    Ok(())
}

pub fn audit_sanitized_export_dir(
    out_dir: &Path,
    forbidden_literals: &[String],
) -> Result<Vec<String>> {
    let mut files = Vec::new();
    collect_files_recursive(out_dir, &mut files)?;
    files.sort();

    let re_ip = Regex::new(PRIVATE_IPV4_RE)?;
    let re_domain = Regex::new(INTERNAL_DOMAIN_RE)?;
    let re_email = Regex::new(EMAIL_RE)?;

    let mut findings = Vec::new();
    for file in files {
        let rel = file
            .strip_prefix(out_dir)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        let content = match fs::read_to_string(&file) {
            Ok(s) => s,
            Err(_) => continue,
        };
        if has_secret_leak(&content) {
            findings.push(format!("{rel}: 检测到明文密钥/私钥特征"));
        }
        if let Some(m) = re_ip.find(&content) {
            findings.push(format!("{rel}: 残留私有 IPv4 '{}'", m.as_str()));
        }
        if let Some(m) = re_domain.find(&content) {
            findings.push(format!("{rel}: 残留内网域名 '{}'", m.as_str()));
        }
        if let Some(m) = re_email.find(&content) {
            findings.push(format!("{rel}: 残留邮箱 '{}'", m.as_str()));
        }
        for lit in forbidden_literals {
            let t = lit.trim();
            if t.len() >= 4 && !t.starts_with('<') && content.contains(t) {
                findings.push(format!("{rel}: 残留客户私密字面量 '{t}'"));
            }
        }
    }
    findings.extend(super::role_pack_sanitize::audit_enterprise_pii_in_dir(out_dir)?);
    Ok(findings)
}

pub(super) fn audit_alias_keys_in_dir(
    out_dir: &Path,
    aliases: &[(String, String)],
) -> Result<Vec<String>> {
    let mut files = Vec::new();
    collect_files_recursive(out_dir, &mut files)?;
    files.sort();

    let mut findings = Vec::new();
    for file in files {
        let rel = file
            .strip_prefix(out_dir)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        let content = match fs::read_to_string(&file) {
            Ok(s) => s,
            Err(_) => continue,
        };
        for (k, _) in aliases {
            if content.contains(k.as_str()) {
                findings.push(format!("{rel}: 残留 alias-map 源键 '{k}'"));
            }
        }
    }
    Ok(findings)
}
