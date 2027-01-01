//! FDE 岗位包导出企业级 PII / 工单号 / 敏感绝对路径 / 自动客户别名去敏与复检（G3-1）。

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use regex::Regex;

use crate::ecosystem::role_pack::RolePackBundle;
use crate::scanner::redactor::{detect_enterprise_pii, redact_enterprise_pii, SecretRedactor};

const GENERIC_ALIAS_STOPWORDS: &[&str] = &[
    "default",
    "unknown",
    "prod",
    "production",
    "staging",
    "dev",
    "development",
    "test",
    "testing",
    "local",
    "none",
    "null",
    "admin",
    "system",
    "ops",
    "team",
    "all",
    "global",
    "public",
    "internal",
    "example",
    "sample",
    "demo",
    "generic",
    "role",
    "fde",
    "dba",
    "sre",
    "platform",
    "infra",
    "core",
    "org",
    "tenant",
    "customer",
];

fn is_candidate_customer_identifier(raw: &str) -> bool {
    let t = raw.trim();
    if t.chars().count() < 3 || t.starts_with('<') || t.ends_with('>') {
        return false;
    }
    let lower = t.to_ascii_lowercase();
    if GENERIC_ALIAS_STOPWORDS.contains(&lower.as_str()) {
        return false;
    }
    // 跳过版本号 / 纯数字 / 纯标点
    if t.chars().all(|c| c.is_ascii_digit() || c == '.' || c == '-' || c == '_') {
        return false;
    }
    true
}

fn collect_toml_metadata_identifiers(val: &toml::Value, out: &mut BTreeSet<String>) {
    const TARGET_KEYS: &[&str] = &[
        "customer",
        "customer_name",
        "tenant",
        "tenant_id",
        "org",
        "org_unit",
        "organization",
        "company",
        "owner",
        "escalation_channel",
    ];
    match val {
        toml::Value::Table(tbl) => {
            for (k, v) in tbl {
                let kl = k.to_ascii_lowercase();
                if TARGET_KEYS.contains(&kl.as_str()) {
                    if let Some(s) = v.as_str() {
                        if is_candidate_customer_identifier(s) {
                            out.insert(s.trim().to_string());
                        }
                    }
                } else if v.is_table() {
                    collect_toml_metadata_identifiers(v, out);
                }
            }
        }
        toml::Value::Array(arr) => {
            for item in arr {
                collect_toml_metadata_identifiers(item, out);
            }
        }
        _ => {}
    }
}

/// 自动从 `role.toml` 原始元数据与 `RolePackBundle` 中抽取非空客户/租户/组织标识（len >= 3）。
pub fn extract_auto_customer_aliases(role_dir: &Path, bundle: &RolePackBundle) -> Vec<String> {
    let mut set = BTreeSet::new();
    for meta in [
        bundle.role.role.org_unit.as_str(),
        bundle.role.role.owner.as_str(),
        bundle.role.role.tenant_id.as_str(),
        bundle.role.role.escalation_channel.as_deref().unwrap_or(""),
    ] {
        if is_candidate_customer_identifier(meta) {
            set.insert(meta.trim().to_string());
        }
    }
    let role_toml_path = role_dir.join("role.toml");
    if let Ok(raw) = fs::read_to_string(&role_toml_path) {
        if let Ok(val) = toml::from_str::<toml::Value>(&raw) {
            collect_toml_metadata_identifiers(&val, &mut set);
        }
    }
    let mut list: Vec<String> = set.into_iter().collect();
    list.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    list
}

/// 替换已抽取的自动客户/租户/组织标识为 `<CUSTOMER_ALIAS>`。
pub fn apply_customer_aliases(input: &str, auto_aliases: &[String]) -> String {
    let mut out = input.to_string();
    for ident in auto_aliases {
        if is_candidate_customer_identifier(ident) {
            out = out.replace(ident.as_str(), "<CUSTOMER_ALIAS>");
        }
    }
    out
}

/// 统一文本脱敏：密钥 + 企业 PII/工单号/敏感绝对路径。
pub fn sanitize_secret_and_enterprise_pii(input: &str) -> String {
    let secret_cleaned = SecretRedactor::redact_preserving_newlines(input);
    redact_enterprise_pii(&secret_cleaned).0
}

fn sanitize_full_text(
    input: &str,
    aliases: &[(String, String)],
    auto_aliases: &[String],
    literals: &[String],
    private_ip_re: &str,
    internal_domain_re: &str,
    email_re: &str,
) -> String {
    let mut out = sanitize_secret_and_enterprise_pii(input);
    if let Ok(re_ip) = Regex::new(private_ip_re) {
        out = re_ip.replace_all(&out, "<PRIVATE_IP>").into_owned();
    }
    if let Ok(re_email) = Regex::new(email_re) {
        out = re_email.replace_all(&out, "<CONTACT_EMAIL>").into_owned();
    }
    if let Ok(re_domain) = Regex::new(internal_domain_re) {
        out = re_domain.replace_all(&out, "<INTERNAL_HOST>").into_owned();
    }
    for (k, v) in aliases {
        out = out.replace(k.as_str(), v.as_str());
    }
    out = apply_customer_aliases(&out, auto_aliases);
    for lit in literals {
        if lit.len() >= 4 && !lit.starts_with('<') {
            out = out.replace(lit, "<PRIMARY_ENTITY>");
        }
    }
    out
}

fn collect_md_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    if !dir.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let p = entry.path();
        if p.is_dir() {
            collect_md_files(&p, out)?;
        } else if p
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("md"))
        {
            out.push(p);
        }
    }
    Ok(())
}

/// 扫描源目录 `sops/*.md`，对尚未作为占位语料写入或已写入暂存区的 SOP Markdown 执行全链路去敏。
#[allow(clippy::too_many_arguments)]
pub fn sanitize_sops_markdown_dir(
    role_dir: &Path,
    staging_dir: &Path,
    aliases: &[(String, String)],
    auto_aliases: &[String],
    forbidden_literals: &[String],
    private_ip_re: &str,
    internal_domain_re: &str,
    email_re: &str,
    exported_files: &mut Vec<String>,
) -> Result<()> {
    let src_sops = role_dir.join("sops");
    if !src_sops.is_dir() {
        return Ok(());
    }
    let mut files = Vec::new();
    collect_md_files(&src_sops, &mut files)?;
    files.sort();

    for src_file in files {
        let Ok(rel) = src_file.strip_prefix(role_dir) else {
            continue;
        };
        let rel_norm = rel.to_string_lossy().replace('\\', "/");
        let dst_file = staging_dir.join(rel);
        // 若已被 corpus.toml 占位流程写入且不是原始敏感文本，仍做一遍企业 PII 复洗
        let raw = if dst_file.is_file() {
            fs::read_to_string(&dst_file)?
        } else {
            fs::read_to_string(&src_file)?
        };
        let cleaned = sanitize_full_text(
            &raw,
            aliases,
            auto_aliases,
            forbidden_literals,
            private_ip_re,
            internal_domain_re,
            email_re,
        );
        if let Some(parent) = dst_file.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&dst_file, cleaned)?;
        if !exported_files.contains(&rel_norm) {
            exported_files.push(rel_norm);
        }
    }
    Ok(())
}

/// 导出后零泄露企业 PII 复检：手机号 / 工单号 / 敏感绝对路径与私钥证书路径。
pub fn audit_enterprise_pii_in_dir(out_dir: &Path) -> Result<Vec<String>> {
    let mut files = Vec::new();
    collect_all_files(out_dir, &mut files)?;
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
        let stats = detect_enterprise_pii(&content);
        if stats.phones > 0 {
            findings.push(format!("{rel}: 残留未脱敏手机号 ({} 处)", stats.phones));
        }
        if stats.tickets > 0 {
            findings.push(format!("{rel}: 残留未脱敏工单号 ({} 处)", stats.tickets));
        }
        if stats.paths > 0 {
            findings.push(format!("{rel}: 残留敏感本地/私钥路径 ({} 处)", stats.paths));
        }
    }
    Ok(findings)
}

fn collect_all_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let p = entry.path();
        if p.is_dir() {
            collect_all_files(&p, out)?;
        } else {
            out.push(p);
        }
    }
    Ok(())
}

/// 对暂存区中已存在的 5 个核心 TOML 清单执行值级兜底脱敏（绝不破坏键名与 TOML 语法）。
pub fn scrub_manifest_toml_pii(staging_dir: &Path, auto_aliases: &[String]) -> Result<()> {
    const MANIFESTS: &[&str] = &[
        "role.toml",
        "corpus.toml",
        "connectors.toml",
        "guards.toml",
        "exam.toml",
    ];
    for name in MANIFESTS {
        let path = staging_dir.join(name);
        if !path.is_file() {
            continue;
        }
        let raw = fs::read_to_string(&path)?;
        let Ok(mut val) = toml::from_str::<toml::Value>(&raw) else {
            continue;
        };
        scrub_toml_value_strings(&mut val, None, auto_aliases);
        fs::write(&path, toml::to_string_pretty(&val)?)?;
    }
    Ok(())
}

fn is_non_prose_key(key: &str) -> bool {
    matches!(
        key,
        "id"
            | "schema_version"
            | "version"
            | "path"
            | "slot"
            | "engine"
            | "endpoint"
            | "kind"
            | "autonomy_level"
            | "effective_from"
            | "upstream"
            | "upstreams"
            | "tools"
            | "tool_name"
            | "expect_rule_id"
            | "must_hit_asset_ids"
            | "must_exclude_asset_ids"
            | "must_attach_policy_ids"
            | "supersedes"
            | "env_var"
            | "dsn_env"
            | "auth_env_var"
            | "chunking"
            | "name"
            | "pattern"
            | "arg_field"
            | "tier"
            | "verdict"
    )
}

/// 一站式暂存区补充去敏（TOML 值级兜底 + 自动客户别名 + `sops/*.md`）。
#[allow(clippy::too_many_arguments)]
pub fn finalize_staging_sanitization(
    role_dir: &Path,
    staging_dir: &Path,
    bundle: &RolePackBundle,
    aliases: &[(String, String)],
    forbidden_literals: &[String],
    private_ip_re: &str,
    internal_domain_re: &str,
    email_re: &str,
    exported_files: &mut Vec<String>,
) -> Result<usize> {
    let auto_aliases = extract_auto_customer_aliases(role_dir, bundle);
    scrub_manifest_toml_pii(staging_dir, &auto_aliases)?;
    sanitize_sops_markdown_dir(
        role_dir,
        staging_dir,
        aliases,
        &auto_aliases,
        forbidden_literals,
        private_ip_re,
        internal_domain_re,
        email_re,
        exported_files,
    )?;
    Ok(auto_aliases.len())
}

fn scrub_toml_value_strings(val: &mut toml::Value, key: Option<&str>, auto_aliases: &[String]) {
    match val {
        toml::Value::String(s) => {
            if key.is_some_and(is_non_prose_key) {
                return;
            }
            let cleaned = sanitize_secret_and_enterprise_pii(s);
            *s = apply_customer_aliases(&cleaned, auto_aliases);
        }
        toml::Value::Array(arr) => {
            if key.is_some_and(is_non_prose_key) {
                return;
            }
            for item in arr {
                scrub_toml_value_strings(item, None, auto_aliases);
            }
        }
        toml::Value::Table(tbl) => {
            for (k, v) in tbl.iter_mut() {
                scrub_toml_value_strings(v, Some(k.as_str()), auto_aliases);
            }
        }
        _ => {}
    }
}
