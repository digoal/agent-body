//! FDE 岗位包跨客户去敏结晶导出 (`export --sanitize [--alias-map]`)。
//!
//! 保障三层 Fail-Closed 安全门禁：
//! 1. `audit_sanitized_export_dir`：无明文密钥、私钥、私有 IPv4、内网域名、邮箱及自动提取私密字面量残留；
//! 2. `audit_alias_keys_in_dir`：所有显式 `--alias-map` 源键（`>= 2` 字符）在导出目录所有文本文件中 0 残留；
//! 3. `RolePackBundle::load_from_dir`：导出包保持完整可加载契约。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::ecosystem::role_pack::RolePackBundle;
use super::role_pack_export_helpers::{
    audit_alias_keys_in_dir, dedup_identifier, dedup_relative_path, extract_ddl_table_names,
    is_overlapping_dir, ordered_alias_pairs, sanitize_env_var_with_aliases, sanitize_identifier,
    sanitize_relative_path, sanitize_text, sanitize_toml_value, validate_alias_map, EMAIL_RE,
    INTERNAL_DOMAIN_RE, PRIVATE_IPV4_RE,
};
pub use super::role_pack_export_helpers::{audit_sanitized_export_dir, load_alias_map_file};

#[derive(Debug, Clone, Default)]
pub struct RoleExportOptions {
    pub sanitize: bool,
    pub force: bool,
    pub alias_map: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoleExportReport {
    pub role_id: String,
    pub source_dir: String,
    pub out_dir: String,
    pub exported_files: Vec<String>,
    pub redacted_table_names: usize,
    pub placeholder_corpus_files: usize,
    #[serde(default)]
    pub applied_alias_rules: usize,
    pub audit_findings: Vec<String>,
    pub sanitized_ok: bool,
}

// ── Atomic Staging Guard ──────────────────────────────────────────────────────

struct StagingDirGuard {
    path: PathBuf,
    active: bool,
}

impl Drop for StagingDirGuard {
    fn drop(&mut self) {
        if self.active && self.path.exists() {
            if let Err(e) = fs::remove_dir_all(&self.path) {
                eprintln!("[role_pack_export] cleanup staging dir failed ({}): {e}", self.path.display());
            }
        }
    }
}

// ── Export Pipeline ───────────────────────────────────────────────────────────

pub fn export_sanitized_role_pack(
    role_dir: &Path,
    out_dir: &Path,
    opts: &RoleExportOptions,
) -> Result<RoleExportReport> {
    if !opts.sanitize {
        bail!("导出阻断: 必须显式指定 --sanitize 才会执行跨客户去敏结晶导出");
    }
    if is_overlapping_dir(role_dir, out_dir) {
        bail!("导出阻断: --out 目录不得与源岗位包目录相同或存在父子嵌套");
    }
    if !opts.alias_map.is_empty() {
        validate_alias_map(&opts.alias_map)?;
    }
    if out_dir.exists() {
        if !out_dir.is_dir() {
            bail!("导出阻断: 目标路径已存在且非目录: {}", out_dir.display());
        }
        let mut entries = fs::read_dir(out_dir)?;
        if entries.next().is_some() && !opts.force {
            bail!(
                "导出阻断: 目标目录非空（如需覆盖请传入 --force）: {}",
                out_dir.display()
            );
        }
    }
    let parent_dir = match out_dir.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    fs::create_dir_all(&parent_dir)
        .with_context(|| format!("创建导出父目录失败: {}", parent_dir.display()))?;
    let dir_name = out_dir
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("role_pack");
    let staging_dir = parent_dir.join(format!(".{dir_name}.staging-{}", Uuid::new_v4().simple()));
    fs::create_dir_all(&staging_dir)
        .with_context(|| format!("创建导出暂存目录失败: {}", staging_dir.display()))?;
    let mut staging_guard = StagingDirGuard { path: staging_dir.clone(), active: true };

    let bundle = RolePackBundle::load_from_dir(role_dir)?;
    let table_names = extract_ddl_table_names(&bundle);
    let aliases = ordered_alias_pairs(&opts.alias_map);

    let mut forbidden_literals = Vec::new();
    for meta in [
        bundle.role.role.org_unit.as_str(),
        bundle.role.role.owner.as_str(),
        bundle.role.role.tenant_id.as_str(),
        bundle.role.role.escalation_channel.as_deref().unwrap_or(""),
    ] {
        let t = meta.trim();
        if t.len() >= 4 && !t.starts_with('<') && t != "default" {
            forbidden_literals.push(t.to_string());
        }
    }
    forbidden_literals.extend(table_names.iter().cloned());
    forbidden_literals.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    forbidden_literals.dedup();

    let mut exported_files = Vec::new();

    // 1. role.toml
    let mut role_cfg = bundle.role.clone();
    role_cfg.role.id = sanitize_identifier(&role_cfg.role.id, &aliases, &forbidden_literals);
    role_cfg.role.display_name =
        sanitize_text(&role_cfg.role.display_name, &aliases, &forbidden_literals);
    role_cfg.role.org_unit = "<ORG_UNIT>".to_string();
    role_cfg.role.owner = "<ROLE_OWNER>".to_string();
    role_cfg.role.tenant_id = "<TENANT_SCOPE>".to_string();
    role_cfg.role.role_scope =
        sanitize_text(&role_cfg.role.role_scope, &aliases, &forbidden_literals);
    role_cfg.role.escalation_channel = Some("<ESCALATION_CHANNEL>".to_string());
    role_cfg.role.summary = sanitize_text(&role_cfg.role.summary, &aliases, &forbidden_literals);
    role_cfg.role.responsibilities = role_cfg
        .role
        .responsibilities
        .iter()
        .map(|s| sanitize_text(s, &aliases, &forbidden_literals))
        .collect();
    role_cfg.role.forbidden_actions = role_cfg
        .role
        .forbidden_actions
        .iter()
        .map(|s| sanitize_text(s, &aliases, &forbidden_literals))
        .collect();
    if let Some(brief) = &mut role_cfg.brief {
        brief.pinned_facts = brief
            .pinned_facts
            .iter()
            .map(|s| sanitize_text(s, &aliases, &forbidden_literals))
            .collect();
    }
    fs::write(staging_dir.join("role.toml"), toml::to_string_pretty(&role_cfg)?)?;
    exported_files.push("role.toml".to_string());

    // 2. corpus.toml + placeholder skeleton files (zero raw customer corpus)
    let mut corpus_cfg = bundle.corpus.clone();
    let mut used_source_ids = BTreeSet::new();
    let mut source_id_map = BTreeMap::new();
    for src in &mut corpus_cfg.sources {
        let orig_id = src.id.clone();
        let clean_id = dedup_identifier(
            sanitize_identifier(&orig_id, &aliases, &forbidden_literals),
            &mut used_source_ids,
        );
        source_id_map.insert(orig_id, clean_id.clone());
        src.id = clean_id;
    }
    let mut used_corpus_paths = BTreeSet::new();
    let mut placeholder_corpus_files = 0usize;
    for src in &mut corpus_cfg.sources {
        if let Some(sup) = &mut src.supersedes {
            if let Some(mapped) = source_id_map.get(sup.as_str()) {
                *sup = mapped.clone();
            } else {
                *sup = sanitize_identifier(sup, &aliases, &forbidden_literals);
            }
        }
        src.path = dedup_relative_path(
            sanitize_relative_path(&src.path, &aliases, &forbidden_literals),
            &mut used_corpus_paths,
        );
        if src.owner.is_some() {
            src.owner = Some("<ROLE_OWNER>".to_string());
        }
        src.tags = src
            .tags
            .iter()
            .map(|t| sanitize_text(t, &aliases, &forbidden_literals))
            .collect();

        let dst = staging_dir.join(&src.path);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        let placeholder = match src.chunking.as_deref().unwrap_or("") {
            "sql_ddl" => format!(
                "-- [SANITIZED PLACEHOLDER] slot={} source_id={}\n-- Replace with customer DDL schema.\n",
                src.slot, src.id
            ),
            "openapi" => format!(
                "# [SANITIZED PLACEHOLDER] slot={} source_id={}\nopenapi: 3.0.3\ninfo:\n  title: <API_TITLE>\n  version: 0.0.0\npaths: {{}}\n",
                src.slot, src.id
            ),
            _ => format!(
                "# [SANITIZED PLACEHOLDER] slot={} source_id={}\n\nReplace with sanitized role documentation template.\n",
                src.slot, src.id
            ),
        };
        fs::write(&dst, placeholder)?;
        exported_files.push(src.path.replace('\\', "/"));
        placeholder_corpus_files += 1;
    }
    fs::write(
        staging_dir.join("corpus.toml"),
        toml::to_string_pretty(&corpus_cfg)?,
    )?;
    exported_files.push("corpus.toml".to_string());

    // 3. connectors.toml (endpoints stripped to placeholders)
    let mut conn_cfg = bundle.connectors.clone();
    let mut used_connector_names = BTreeSet::new();
    for m in &mut conn_cfg.mcp {
        m.name = dedup_identifier(
            sanitize_identifier(&m.name, &aliases, &forbidden_literals),
            &mut used_connector_names,
        );
        m.command = "<MCP_SERVER_CMD>".to_string();
        m.args = m
            .args
            .iter()
            .map(|a| sanitize_text(a, &aliases, &forbidden_literals))
            .collect();
        if !m.endpoint.is_empty() {
            m.endpoint = "https://<MCP_HOST>".to_string();
        }
        m.auth_env_var = m
            .auth_env_var
            .as_deref()
            .map(|e| sanitize_env_var_with_aliases(e, &aliases));
        m.capabilities = sanitize_text(&m.capabilities, &aliases, &forbidden_literals);
        m.health_endpoint = m
            .health_endpoint
            .as_deref()
            .map(|s| sanitize_text(s, &aliases, &forbidden_literals));
        m.usage_example = m
            .usage_example
            .as_deref()
            .map(|s| sanitize_text(s, &aliases, &forbidden_literals));
    }
    for a in &mut conn_cfg.api {
        a.name = dedup_identifier(
            sanitize_identifier(&a.name, &aliases, &forbidden_literals),
            &mut used_connector_names,
        );
        a.endpoint = "https://<API_HOST>".to_string();
        a.auth_env_var = a
            .auth_env_var
            .as_deref()
            .map(|e| sanitize_env_var_with_aliases(e, &aliases));
        a.capabilities = sanitize_text(&a.capabilities, &aliases, &forbidden_literals);
        a.health_endpoint = a
            .health_endpoint
            .as_deref()
            .map(|s| sanitize_text(s, &aliases, &forbidden_literals));
        a.usage_example = a
            .usage_example
            .as_deref()
            .map(|s| sanitize_text(s, &aliases, &forbidden_literals));
    }
    for d in &mut conn_cfg.databases {
        d.name = dedup_identifier(
            sanitize_identifier(&d.name, &aliases, &forbidden_literals),
            &mut used_connector_names,
        );
        let eng = if d.engine.is_empty() {
            "postgresql"
        } else {
            d.engine.as_str()
        };
        d.endpoint = format!("{eng}://<CORE_DB_HOST>:5432/<DB_NAME>");
        d.dsn_env = d
            .dsn_env
            .as_deref()
            .map(|e| sanitize_env_var_with_aliases(e, &aliases));
        d.capabilities = sanitize_text(&d.capabilities, &aliases, &forbidden_literals);
        d.health_endpoint = d
            .health_endpoint
            .as_deref()
            .map(|s| sanitize_text(s, &aliases, &forbidden_literals));
        d.usage_example = d
            .usage_example
            .as_deref()
            .map(|s| sanitize_text(s, &aliases, &forbidden_literals));
    }
    fs::write(
        staging_dir.join("connectors.toml"),
        toml::to_string_pretty(&conn_cfg)?,
    )?;
    exported_files.push("connectors.toml".to_string());

    // 4. guards.toml (keep guard patterns, scrub tenant metadata & entity names)
    let mut guards_cfg = bundle.guards.clone();
    guards_cfg.pack.id = sanitize_identifier(&guards_cfg.pack.id, &aliases, &forbidden_literals);
    guards_cfg.pack.name = sanitize_text(&guards_cfg.pack.name, &aliases, &forbidden_literals);
    guards_cfg.pack.author = "<ROLE_OWNER>".to_string();
    guards_cfg.pack.description =
        sanitize_text(&guards_cfg.pack.description, &aliases, &forbidden_literals);
    guards_cfg.pack.upstreams = guards_cfg
        .pack
        .upstreams
        .iter()
        .map(|u| sanitize_identifier(u, &aliases, &forbidden_literals))
        .collect();
    let mut used_guard_ids = BTreeSet::new();
    let mut guard_id_map = BTreeMap::new();
    for g in &mut guards_cfg.domain_guards {
        let orig_gid = g.id.clone();
        let clean_gid = dedup_identifier(
            sanitize_identifier(&orig_gid, &aliases, &forbidden_literals),
            &mut used_guard_ids,
        );
        guard_id_map.insert(orig_gid, clean_gid.clone());
        g.id = clean_gid;
        g.upstream = sanitize_identifier(&g.upstream, &aliases, &forbidden_literals);
        g.tools = g
            .tools
            .iter()
            .map(|t| sanitize_identifier(t, &aliases, &forbidden_literals))
            .collect();
        g.reason = sanitize_text(&g.reason, &aliases, &forbidden_literals);
        g.prescription = sanitize_text(&g.prescription, &aliases, &forbidden_literals);
    }
    fs::write(
        staging_dir.join("guards.toml"),
        toml::to_string_pretty(&guards_cfg)?,
    )?;
    exported_files.push("guards.toml".to_string());

    // 5. exam.toml (keep thresholds and skeleton structure, scrub entity strings)
    let mut exam_cfg = bundle.exam.clone();
    let mut used_case_ids = BTreeSet::new();
    for c in &mut exam_cfg.cases {
        c.id = dedup_identifier(
            sanitize_identifier(&c.id, &aliases, &forbidden_literals),
            &mut used_case_ids,
        );
        c.description = sanitize_text(&c.description, &aliases, &forbidden_literals);
        if let Some(q) = &mut c.query {
            *q = sanitize_text(q, &aliases, &forbidden_literals);
        }
        c.must_hit_asset_ids = c
            .must_hit_asset_ids
            .iter()
            .map(|id| {
                source_id_map
                    .get(id.as_str())
                    .cloned()
                    .unwrap_or_else(|| sanitize_identifier(id, &aliases, &forbidden_literals))
            })
            .collect();
        c.must_exclude_asset_ids = c
            .must_exclude_asset_ids
            .iter()
            .map(|id| {
                source_id_map
                    .get(id.as_str())
                    .cloned()
                    .unwrap_or_else(|| sanitize_identifier(id, &aliases, &forbidden_literals))
            })
            .collect();
        c.must_attach_policy_ids = c
            .must_attach_policy_ids
            .iter()
            .map(|id| {
                guard_id_map
                    .get(id.as_str())
                    .cloned()
                    .unwrap_or_else(|| sanitize_identifier(id, &aliases, &forbidden_literals))
            })
            .collect();
        c.must_include_terms = c
            .must_include_terms
            .iter()
            .map(|t| sanitize_text(t, &aliases, &forbidden_literals))
            .collect();
        if let Some(up) = &mut c.upstream {
            *up = sanitize_identifier(up, &aliases, &forbidden_literals);
        }
        if let Some(tn) = &mut c.tool_name {
            *tn = sanitize_identifier(tn, &aliases, &forbidden_literals);
        }
        if let Some(rid) = &mut c.expect_rule_id {
            *rid = guard_id_map
                .get(rid.as_str())
                .cloned()
                .unwrap_or_else(|| sanitize_identifier(rid, &aliases, &forbidden_literals));
        }
        if let Some(ticket) = &mut c.ticket_ref {
            *ticket = sanitize_text(ticket, &aliases, &forbidden_literals);
        }
        if let Some(args) = &mut c.arguments {
            sanitize_toml_value(args, &aliases, &forbidden_literals);
        }
    }
    fs::write(
        staging_dir.join("exam.toml"),
        toml::to_string_pretty(&exam_cfg)?,
    )?;
    exported_files.push("exam.toml".to_string());

    // 5.5. Enterprise PII / ticket / path / auto customer alias / sops/*.md pass
    super::role_pack_sanitize::finalize_staging_sanitization(role_dir, &staging_dir, &bundle, &aliases, &forbidden_literals, PRIVATE_IPV4_RE, INTERNAL_DOMAIN_RE, EMAIL_RE, &mut exported_files)?;

    // 6. Mandatory post-export leak self-audit (fail-closed)
    let mut audit_findings = audit_sanitized_export_dir(&staging_dir, &forbidden_literals)?;
    if !aliases.is_empty() {
        audit_findings.extend(audit_alias_keys_in_dir(&staging_dir, &aliases)?);
    }
    if !audit_findings.is_empty() {
        bail!(
            "去敏导出自检阻断（检测到 {} 处疑似私密残留）: {}",
            audit_findings.len(),
            audit_findings.join(" | ")
        );
    }

    // 7. Mandatory structural loadability self-check
    RolePackBundle::load_from_dir(&staging_dir).context("去敏导出包结构自检失败")?;

    // 8. Atomically commit staging_dir -> out_dir (backup existing when replacing)
    if out_dir.exists() {
        let backup_dir = parent_dir.join(format!(".{dir_name}.backup-{}", Uuid::new_v4().simple()));
        fs::rename(out_dir, &backup_dir).with_context(|| {
            format!("备份已有导出目录失败: {} -> {}", out_dir.display(), backup_dir.display())
        })?;
        if let Err(rename_err) = fs::rename(&staging_dir, out_dir) {
            if let Err(restore_err) = fs::rename(&backup_dir, out_dir) {
                eprintln!(
                    "[role_pack_export] restore backup dir failed ({} -> {}): {restore_err}",
                    backup_dir.display(),
                    out_dir.display()
                );
            }
            return Err(rename_err).with_context(|| {
                format!("原子提交导出目录失败: {} -> {}", staging_dir.display(), out_dir.display())
            });
        }
        staging_guard.active = false;
        if let Err(e) = fs::remove_dir_all(&backup_dir) {
            eprintln!("[role_pack_export] cleanup backup dir failed ({}): {e}", backup_dir.display());
        }
    } else {
        fs::rename(&staging_dir, out_dir).with_context(|| {
            format!("原子提交导出目录失败: {} -> {}", staging_dir.display(), out_dir.display())
        })?;
        staging_guard.active = false;
    }

    Ok(RoleExportReport {
        role_id: role_cfg.role.id,
        source_dir: role_dir.display().to_string(),
        out_dir: out_dir.display().to_string(),
        exported_files,
        redacted_table_names: table_names.len(),
        placeholder_corpus_files,
        applied_alias_rules: aliases.len(),
        audit_findings,
        sanitized_ok: true,
    })
}
