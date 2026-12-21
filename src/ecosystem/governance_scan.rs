//! Multi-Agent 沉淀资产扫描与入库子模块（供 `ecosystem::governance` 复用）。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use regex::Regex;

use super::governance::{
    detect_collisions_in_storage, make_artifact_id, normalize_location, sanitize_description,
    sha256_hex, ArtifactScanSources, ArtifactSyncReport,
};
use crate::scanner::metadata::SecretRedactor;
use crate::storage::models::AgentArtifactRecord;
use crate::storage::Storage;

fn infer_agent_from_path(path: &Path) -> String {
    let s = path.to_string_lossy().to_ascii_lowercase();
    if s.contains(".gemini/antigravity") || s.contains("antigravity") {
        "antigravity".to_string()
    } else if s.contains(".gemini") {
        "gemini".to_string()
    } else if s.contains(".claude") {
        "claude".to_string()
    } else if s.contains(".codex") {
        "codex".to_string()
    } else if s.contains(".hermes") {
        "hermes".to_string()
    } else if s.contains(".cursor") {
        "cursor".to_string()
    } else if s.contains(".agents") {
        "agents_shared".to_string()
    } else if s.contains("skill_vault") {
        "cold_vault".to_string()
    } else {
        "host_shared".to_string()
    }
}

/// 构造默认宿主机多 Agent 扫描来源（零个人绝对路径硬编码）。
pub fn default_scan_sources() -> ArtifactScanSources {
    let home = crate::config::home_dir();
    let cfg = crate::config::Config::load_effective_or_default();
    let ws_base = cfg.effective_workspace_base();

    let mut seen_skill_dirs = HashSet::new();
    let mut skill_roots = Vec::new();
    let mut candidate_skills: Vec<PathBuf> = cfg.effective_skills_dirs();
    for rel in [
        ".gemini/antigravity-cli/skills",
        ".gemini/skills",
        ".claude/skills",
        ".codex/skills",
        ".hermes/skills",
        ".agents/skills",
        ".cursor/skills",
    ] {
        candidate_skills.push(home.join(rel));
    }
    candidate_skills.push(ws_base.join("skills"));

    for dir in candidate_skills {
        if !dir.is_dir() {
            continue;
        }
        let canon = fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
        if seen_skill_dirs.insert(canon) {
            let agent = infer_agent_from_path(&dir);
            skill_roots.push((agent, dir));
        }
    }

    let mcp_configs = vec![
        ("hermes".to_string(), home.join(".hermes/config.yaml")),
        (
            "antigravity".to_string(),
            home.join(".gemini/config/mcp_config.json"),
        ),
        (
            "antigravity".to_string(),
            home.join(".gemini/antigravity-cli/mcp_config.json"),
        ),
        (
            "claude".to_string(),
            home.join("Library/Application Support/Claude/claude_desktop_config.json"),
        ),
        (
            "claude".to_string(),
            home.join(".config/Claude/claude_desktop_config.json"),
        ),
        (
            "claude".to_string(),
            home.join(".config/claude/claude_desktop_config.json"),
        ),
        ("claude".to_string(), home.join(".claude.json")),
        ("cursor".to_string(), home.join(".cursor/mcp.json")),
    ]
    .into_iter()
    .filter(|(_, p)| p.is_file())
    .collect();

    let mut script_roots = Vec::new();
    for (agent, p) in [
        ("host_shared", ws_base.join("shared_proj")),
        ("shared_git", ws_base.join("shared_git")),
    ] {
        if p.is_dir() {
            script_roots.push((agent.to_string(), p));
        }
    }

    let mut verify_env_roots = Vec::new();
    let host_work = ws_base.join("work");
    if host_work.is_dir() {
        verify_env_roots.push(("host_work".to_string(), host_work));
    }

    ArtifactScanSources {
        skill_roots,
        mcp_configs,
        script_roots,
        verify_envs: Vec::new(),
        verify_env_roots,
    }
}

/// 全量扫描默认宿主机多 Agent 沉淀资产并写入 `agent_artifacts`。
pub fn sync_all_artifacts(storage: &Storage) -> Result<ArtifactSyncReport> {
    let sources = default_scan_sources();
    sync_from_sources(storage, &sources)
}

/// 按显式来源扫描并入库（保留已有 `is_canonical` 与 `superseded` 状态，零静默覆盖）。
pub fn sync_from_sources(
    storage: &Storage,
    sources: &ArtifactScanSources,
) -> Result<ArtifactSyncReport> {
    let now = chrono::Utc::now().to_rfc3339();
    let mut report = ArtifactSyncReport::default();
    let mut active_by_agent: HashMap<String, Vec<String>> = HashMap::new();
    let mut scanned_agents: HashSet<String> = HashSet::new();
    let mut scanned_pairs: HashSet<(String, String)> = HashSet::new();

    // 1. Skills
    for (agent, root) in &sources.skill_roots {
        if !root.is_dir() {
            continue;
        }
        scanned_agents.insert(agent.clone());
        scanned_pairs.insert((agent.clone(), "skill".to_string()));
        let entries = match fs::read_dir(root) {
            Ok(e) => e,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let dir_name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if dir_name.starts_with('.') || dir_name == "node_modules" {
                continue;
            }
            let skill_md = dir.join("SKILL.md");
            if !skill_md.is_file() {
                continue;
            }
            let Ok(bytes) = fs::read(&skill_md) else {
                continue;
            };
            let content = String::from_utf8_lossy(&bytes);
            let (name, raw_desc) =
                super::scanner::SkillCatalogScanner::extract_frontmatter(&content, dir_name);
            let desc = sanitize_description(&raw_desc);
            let hash = sha256_hex(&bytes);
            let location = skill_md.to_string_lossy().to_string();
            let id = make_artifact_id("skill", &name, agent, &location);
            let meta = serde_json::json!({
                "root": root.to_string_lossy(),
                "has_scripts": dir.join("scripts").is_dir(),
                "has_references": dir.join("references").is_dir(),
            });
            upsert_preserving_governance(
                storage,
                AgentArtifactRecord {
                    id: id.clone(),
                    artifact_kind: "skill".to_string(),
                    canonical_name: name,
                    source_agent: agent.clone(),
                    location,
                    description: desc,
                    content_sha256: hash,
                    listen_port: None,
                    is_canonical: false,
                    status: "active".to_string(),
                    discovered_at: now.clone(),
                    updated_at: now.clone(),
                    metadata_json: meta,
                },
            )?;
            active_by_agent.entry(agent.clone()).or_default().push(id);
            report.skills_synced += 1;
        }
    }

    // 2. MCP configs
    for (agent, cfg_path) in &sources.mcp_configs {
        if !cfg_path.is_file() {
            continue;
        }
        scanned_agents.insert(agent.clone());
        scanned_pairs.insert((agent.clone(), "mcp".to_string()));
        let Ok(content) = fs::read_to_string(cfg_path) else {
            continue;
        };
        let (parsed, sanitized_cnt) = parse_mcp_entries_from_content(&content, cfg_path, agent, &now);
        report.sanitized_env_keys += sanitized_cnt;
        for rec in parsed {
            active_by_agent
                .entry(agent.clone())
                .or_default()
                .push(rec.id.clone());
            upsert_preserving_governance(storage, rec)?;
            report.mcps_synced += 1;
        }
    }

    // 3. Scripts
    for (agent, root) in &sources.script_roots {
        if !root.is_dir() {
            continue;
        }
        scanned_agents.insert(agent.clone());
        scanned_pairs.insert((agent.clone(), "script".to_string()));
        for rec in scan_scripts_under_root(agent, root, &now) {
            active_by_agent
                .entry(agent.clone())
                .or_default()
                .push(rec.id.clone());
            upsert_preserving_governance(storage, rec)?;
            report.scripts_synced += 1;
        }
    }

    // 4. Verify environments (explicit + compose files)
    for spec in &sources.verify_envs {
        scanned_agents.insert(spec.source_agent.clone());
        scanned_pairs.insert((spec.source_agent.clone(), "verify_env".to_string()));
        let loc = normalize_location(&spec.location);
        let desc = sanitize_description(&spec.description);
        let hash = if spec.content_sha256.trim().is_empty() {
            sha256_hex(format!("{}|{}|{:?}", spec.name, loc, spec.listen_port).as_bytes())
        } else {
            spec.content_sha256.trim().to_string()
        };
        let id = make_artifact_id("verify_env", &spec.name, &spec.source_agent, &loc);
        let meta = SecretRedactor::redact_json_value(&spec.metadata_json);
        let rec = AgentArtifactRecord {
            id: id.clone(),
            artifact_kind: "verify_env".to_string(),
            canonical_name: spec.name.trim().to_string(),
            source_agent: spec.source_agent.trim().to_string(),
            location: loc,
            description: desc,
            content_sha256: hash,
            listen_port: spec.listen_port,
            is_canonical: false,
            status: "active".to_string(),
            discovered_at: now.clone(),
            updated_at: now.clone(),
            metadata_json: meta,
        };
        upsert_preserving_governance(storage, rec)?;
        active_by_agent
            .entry(spec.source_agent.clone())
            .or_default()
            .push(id);
        report.verify_envs_synced += 1;
    }

    for (agent, root) in &sources.verify_env_roots {
        if !root.is_dir() {
            continue;
        }
        scanned_agents.insert(agent.clone());
        scanned_pairs.insert((agent.clone(), "verify_env".to_string()));
        for rec in scan_verify_envs_under_root(agent, root, &now) {
            active_by_agent
                .entry(agent.clone())
                .or_default()
                .push(rec.id.clone());
            upsert_preserving_governance(storage, rec)?;
            report.verify_envs_synced += 1;
        }
    }

    // 仅对本次真正扫描到的 (source_agent, artifact_kind) 标记缺失项，保留同 agent 下未扫描种类的已有记录
    let existing_all = storage.list_agent_artifacts(None, None, 100_000)?;
    for agent in scanned_agents {
        let mut ids = active_by_agent.remove(&agent).unwrap_or_default();
        for rec in &existing_all {
            if rec.source_agent == agent
                && !scanned_pairs.contains(&(agent.clone(), rec.artifact_kind.clone()))
            {
                ids.push(rec.id.clone());
            }
        }
        report.missing_marked += storage.mark_missing_agent_artifacts_not_in(&agent, &ids)?;
    }

    report.total_synced =
        report.skills_synced + report.mcps_synced + report.scripts_synced + report.verify_envs_synced;
    let col_rep = detect_collisions_in_storage(storage, None, false)?;
    report.active_collisions = col_rep.total_collisions;
    Ok(report)
}

fn upsert_preserving_governance(storage: &Storage, mut rec: AgentArtifactRecord) -> Result<()> {
    rec.description = sanitize_description(&rec.description);
    rec.metadata_json = SecretRedactor::redact_json_value(&rec.metadata_json);
    if let Some(existing) = storage.get_agent_artifact(&rec.id)? {
        rec.discovered_at = existing.discovered_at;
        rec.is_canonical = existing.is_canonical;
        if existing.status == "superseded" {
            rec.status = "superseded".to_string();
            if let (Some(dst), Some(src)) = (rec.metadata_json.as_object_mut(), existing.metadata_json.as_object()) {
                for key in ["superseded_by", "superseded_at", "superseded_reason"] {
                    if let Some(val) = src.get(key) {
                        dst.insert(key.to_string(), val.clone());
                    }
                }
            }
        }
    }
    storage.upsert_agent_artifact(&rec)
}

pub(super) fn extract_port_from_text(text: &str) -> Option<i32> {
    let re_url = Regex::new(r"(?i)(?:localhost|127\.0\.0\.1|0\.0\.0\.0):(\d{2,5})").ok()?;
    if let Some(cap) = re_url.captures(text) {
        if let Some(p) = cap.get(1).and_then(|m| m.as_str().parse::<i32>().ok()) {
            if (1..=65535).contains(&p) {
                return Some(p);
            }
        }
    }
    let re_flag = Regex::new(r"(?i)--port[= ](\d{2,5})").ok()?;
    if let Some(cap) = re_flag.captures(text) {
        if let Some(p) = cap.get(1).and_then(|m| m.as_str().parse::<i32>().ok()) {
            if (1..=65535).contains(&p) {
                return Some(p);
            }
        }
    }
    None
}

fn parse_mcp_entries_from_content(
    content: &str,
    cfg_path: &Path,
    agent: &str,
    now: &str,
) -> (Vec<AgentArtifactRecord>, usize) {
    let ext = cfg_path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let location = cfg_path.to_string_lossy().to_string();
    let mut out = Vec::new();
    let mut sanitized_keys = 0usize;

    if ext == "json" {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(content) {
            if let Some(servers) = val.get("mcpServers").and_then(|v| v.as_object()) {
                for (name, spec) in servers {
                    let cmd = spec.get("command").and_then(|v| v.as_str()).unwrap_or("");
                    let url = spec.get("url").and_then(|v| v.as_str()).unwrap_or("");
                    let args: Vec<String> = spec
                        .get("args")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|x| x.as_str().map(String::from))
                                .collect()
                        })
                        .unwrap_or_default();
                    let mut env_keys: Vec<String> = spec
                        .get("env")
                        .and_then(|v| v.as_object())
                        .map(|o| o.keys().cloned().collect())
                        .unwrap_or_default();
                    env_keys.sort();
                    sanitized_keys += env_keys.len();

                    let transport = if !url.is_empty() { "sse" } else { "stdio" };
                    let target = if !url.is_empty() {
                        url.to_string()
                    } else if args.is_empty() {
                        cmd.to_string()
                    } else {
                        format!("{} {}", cmd, args.join(" "))
                    };
                    let listen_port = extract_port_from_text(&target);
                    let desc = spec
                        .get("description")
                        .and_then(|v| v.as_str())
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("MCP server ({}) via {}", transport, target));
                    let hash = sha256_hex(
                        format!("{}|{}|{}", transport, target.trim(), env_keys.join(","))
                            .as_bytes(),
                    );
                    let id = make_artifact_id("mcp", name, agent, &location);
                    out.push(AgentArtifactRecord {
                        id,
                        artifact_kind: "mcp".to_string(),
                        canonical_name: name.clone(),
                        source_agent: agent.to_string(),
                        location: location.clone(),
                        description: sanitize_description(&desc),
                        content_sha256: hash,
                        listen_port,
                        is_canonical: false,
                        status: "active".to_string(),
                        discovered_at: now.to_string(),
                        updated_at: now.to_string(),
                        metadata_json: serde_json::json!({
                            "transport": transport,
                            "command_or_url": SecretRedactor::redact(&target),
                            "env_keys_required": env_keys,
                        }),
                    });
                }
            }
        }
    } else if ext == "yaml" || ext == "yml" {
        let mut in_mcp = false;
        let mut cur_name: Option<String> = None;
        let mut cur_cmd = String::new();
        let mut cur_url = String::new();
        let mut cur_env: Vec<String> = Vec::new();
        let mut in_env = false;

        let flush = |out: &mut Vec<AgentArtifactRecord>,
                     srv: &mut Option<String>,
                     cmd: &mut String,
                     url: &mut String,
                     env_keys: &mut Vec<String>| {
            if let Some(name) = srv.take() {
                env_keys.sort();
                let transport = if !url.is_empty() { "sse" } else { "stdio" };
                let target = if !url.is_empty() {
                    url.clone()
                } else {
                    cmd.clone()
                };
                let listen_port = extract_port_from_text(&target);
                let hash = sha256_hex(
                    format!("{}|{}|{}", transport, target.trim(), env_keys.join(",")).as_bytes(),
                );
                let id = make_artifact_id("mcp", &name, agent, &location);
                out.push(AgentArtifactRecord {
                    id,
                    artifact_kind: "mcp".to_string(),
                    canonical_name: name,
                    source_agent: agent.to_string(),
                    location: location.clone(),
                    description: sanitize_description(&format!(
                        "MCP server ({}) via {}",
                        transport, target
                    )),
                    content_sha256: hash,
                    listen_port,
                    is_canonical: false,
                    status: "active".to_string(),
                    discovered_at: now.to_string(),
                    updated_at: now.to_string(),
                    metadata_json: serde_json::json!({
                        "transport": transport,
                        "command_or_url": SecretRedactor::redact(&target),
                        "env_keys_required": env_keys.clone(),
                    }),
                });
                cmd.clear();
                url.clear();
                env_keys.clear();
            }
        };

        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let indent = line.len().saturating_sub(line.trim_start().len());
            if indent == 0 {
                if trimmed.starts_with("mcp_servers:") {
                    in_mcp = true;
                    continue;
                } else if in_mcp {
                    flush(&mut out, &mut cur_name, &mut cur_cmd, &mut cur_url, &mut cur_env);
                    break;
                }
            }
            if !in_mcp {
                continue;
            }
            if indent == 2 && trimmed.ends_with(':') {
                flush(&mut out, &mut cur_name, &mut cur_cmd, &mut cur_url, &mut cur_env);
                cur_name = Some(trimmed.trim_end_matches(':').to_string());
                in_env = false;
            } else if indent == 4 && cur_name.is_some() {
                in_env = trimmed.starts_with("env:");
                if let Some(val) = trimmed.strip_prefix("command:") {
                    cur_cmd = val.trim().trim_matches('"').trim_matches('\'').to_string();
                } else if let Some(val) = trimmed.strip_prefix("url:") {
                    cur_url = val.trim().trim_matches('"').trim_matches('\'').to_string();
                }
            } else if indent >= 6 && in_env {
                if let Some((k, _)) = trimmed.split_once(':') {
                    let key_clean = k.trim().to_string();
                    if !key_clean.is_empty() {
                        cur_env.push(key_clean);
                        sanitized_keys += 1;
                    }
                }
            }
        }
        flush(&mut out, &mut cur_name, &mut cur_cmd, &mut cur_url, &mut cur_env);
    }

    (out, sanitized_keys)
}

fn is_script_file(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref(),
        Some("sh" | "py" | "rb" | "pl" | "js" | "ts" | "sql" | "go")
    )
}

fn extract_script_summary(content: &str) -> String {
    for line in content.lines().take(20) {
        let t = line.trim();
        if t.is_empty() || t.starts_with("#!") || t == "\"\"\"" || t == "'''" {
            continue;
        }
        if let Some(rest) = t
            .strip_prefix('#')
            .or_else(|| t.strip_prefix("//"))
            .or_else(|| t.strip_prefix("--"))
        {
            let clean = rest.trim();
            if !clean.is_empty() {
                return clean.chars().take(180).collect();
            }
        } else if !t.starts_with("import ") && !t.starts_with("from ") && !t.starts_with("set -") {
            return t.chars().take(180).collect();
        }
    }
    String::new()
}

fn scan_scripts_under_root(agent: &str, root: &Path, now: &str) -> Vec<AgentArtifactRecord> {
    let mut out = Vec::new();
    let entries = match fs::read_dir(root) {
        Ok(e) => e,
        Err(_) => return out,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.starts_with('.') || name == "node_modules" || name == "target" {
            continue;
        }
        if path.is_file() && is_script_file(&path) {
            if let Some(rec) = build_script_record(agent, &path, now) {
                out.push(rec);
            }
        } else if path.is_dir() {
            if let Ok(sub_entries) = fs::read_dir(&path) {
                for sub in sub_entries.flatten() {
                    let sub_path = sub.path();
                    if sub_path.is_file() && is_script_file(&sub_path) {
                        if let Some(rec) = build_script_record(agent, &sub_path, now) {
                            out.push(rec);
                        }
                    }
                }
            }
        }
    }
    out
}

fn build_script_record(agent: &str, path: &Path, now: &str) -> Option<AgentArtifactRecord> {
    let meta = fs::metadata(path).ok()?;
    if meta.len() > 2 * 1024 * 1024 {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let hash = sha256_hex(&bytes);
    let content = String::from_utf8_lossy(&bytes);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("script");
    let desc = sanitize_description(&extract_script_summary(&content));
    let location = path.to_string_lossy().to_string();
    let id = make_artifact_id("script", stem, agent, &location);
    Some(AgentArtifactRecord {
        id,
        artifact_kind: "script".to_string(),
        canonical_name: stem.to_string(),
        source_agent: agent.to_string(),
        location,
        description: desc,
        content_sha256: hash,
        listen_port: extract_port_from_text(&content),
        is_canonical: false,
        status: "active".to_string(),
        discovered_at: now.to_string(),
        updated_at: now.to_string(),
        metadata_json: serde_json::json!({
            "size_bytes": meta.len(),
            "extension": path.extension().and_then(|s| s.to_str()).unwrap_or(""),
        }),
    })
}

fn scan_verify_envs_under_root(agent: &str, root: &Path, now: &str) -> Vec<AgentArtifactRecord> {
    let mut out = Vec::new();
    let re_port = match Regex::new(r#"["']?(\d{2,5}):\d{2,5}["']?"#) {
        Ok(r) => r,
        Err(_) => return out,
    };
    let entries = match fs::read_dir(root) {
        Ok(e) => e,
        Err(_) => return out,
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.starts_with('.') {
            continue;
        }
        for fname in ["docker-compose.yml", "docker-compose.yaml", "compose.yml", "compose.yaml"] {
            let compose = dir.join(fname);
            if !compose.is_file() {
                continue;
            }
            let Ok(bytes) = fs::read(&compose) else {
                continue;
            };
            let content = String::from_utf8_lossy(&bytes);
            let listen_port = re_port
                .captures(&content)
                .and_then(|c| c.get(1))
                .and_then(|m| m.as_str().parse::<i32>().ok())
                .filter(|p| (1..=65535).contains(p));
            let location = normalize_location(&dir.to_string_lossy());
            let hash = sha256_hex(&bytes);
            let id = make_artifact_id("verify_env", name, agent, &location);
            out.push(AgentArtifactRecord {
                id,
                artifact_kind: "verify_env".to_string(),
                canonical_name: name.to_string(),
                source_agent: agent.to_string(),
                location,
                description: sanitize_description(&format!("Compose verification env ({})", fname)),
                content_sha256: hash,
                listen_port,
                is_canonical: false,
                status: "active".to_string(),
                discovered_at: now.to_string(),
                updated_at: now.to_string(),
                metadata_json: serde_json::json!({ "compose_file": fname }),
            });
            break;
        }
    }
    out
}
