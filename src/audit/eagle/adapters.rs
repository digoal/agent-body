//! 多源适配器与游标缓存：
//! - Transcript 适配器：`agy`（`transcript_full.jsonl` / `transcript.jsonl`）与 `claude`（`~/.claude/projects/*/*.jsonl`）
//! - 游标缓存：`~/.agent-body/eagle/<sha256(path)>.json`（字节偏移增量解析，与全量解析结果一致）
//! - 审计融合：`events_from_chain` 与 `events_from_storage`（覆盖 `memory_recall` / `hook` / `a2a` / `mcp`）

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::audit::chain;
use crate::benchmark::provenance::sha256_hex;
use crate::scanner::metadata::SecretRedactor;
use crate::storage::models::{AuditEventRecord, AuditQueryFilter};
use crate::storage::Storage;

use super::{normalize_agent_id, EagleEvent, EagleKind};

const BYTES_PER_TOKEN: f64 = 3.5;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AdapterMeta {
    pub path: String,
    pub client: String,
    pub session_id: String,
    pub format_version: String,
    pub file_size: u64,
    pub cache_hit: bool,
    pub unknown_count: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoveredSession {
    pub client: String,
    pub session_id: String,
    pub path: PathBuf,
    pub modified_secs: u64,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct CursorCache {
    file_size: u64,
    byte_offset: u64,
    unknown_count: u64,
    pending_tools: HashMap<String, PendingTool>,
    events: Vec<EagleEvent>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PendingTool {
    name: String,
    kind: EagleKind,
    ref_hash: String,
    in_bytes: u64,
    ts: String,
}

pub fn cache_dir() -> PathBuf {
    if let Ok(p) = std::env::var("AGENT_BODY_EAGLE_CACHE") {
        if !p.trim().is_empty() {
            return PathBuf::from(p.trim());
        }
    }
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(home).join(".agent-body").join("eagle")
}

fn cache_file_for(path: &Path) -> PathBuf {
    let key = sha256_hex(&path.to_string_lossy());
    cache_dir().join(format!("{}.json", &key[..24]))
}

/// 发现本机可用会话（agy + claude），按修改时间倒序
pub fn discover_sessions(client_filter: Option<&str>, limit: usize) -> Vec<DiscoveredSession> {
    let mut out = Vec::new();
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| "/tmp".to_string());
    let want_agy = client_filter.map(|c| c.eq_ignore_ascii_case("agy")).unwrap_or(true);
    let want_claude = client_filter
        .map(|c| c.eq_ignore_ascii_case("claude"))
        .unwrap_or(true);

    if want_agy {
        let brain = PathBuf::from(&home).join(".gemini/antigravity-cli/brain");
        if let Ok(entries) = fs::read_dir(&brain) {
            for ent in entries.flatten() {
                let p = ent.path();
                if !p.is_dir() {
                    continue;
                }
                let sid = p
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                let logs = p.join(".system_generated/logs");
                let cand = [
                    logs.join("transcript_full.jsonl"),
                    logs.join("transcript.jsonl"),
                    p.join("transcript_full.jsonl"),
                    p.join("transcript.jsonl"),
                ]
                .into_iter()
                .find(|c| c.is_file());
                if let Some(tp) = cand {
                    if let Ok(meta) = fs::metadata(&tp) {
                        let mtime = meta
                            .modified()
                            .ok()
                            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                            .map(|d| d.as_secs())
                            .unwrap_or(0);
                        out.push(DiscoveredSession {
                            client: "agy".to_string(),
                            session_id: sid,
                            path: tp,
                            modified_secs: mtime,
                            size_bytes: meta.len(),
                        });
                    }
                }
            }
        }
    }

    if want_claude {
        let proj_root = PathBuf::from(&home).join(".claude/projects");
        if let Ok(projs) = fs::read_dir(&proj_root) {
            for proj in projs.flatten() {
                if !proj.path().is_dir() {
                    continue;
                }
                if let Ok(files) = fs::read_dir(proj.path()) {
                    for f in files.flatten() {
                        let fp = f.path();
                        if fp.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                            continue;
                        }
                        if let Ok(meta) = fs::metadata(&fp) {
                            let sid = fp
                                .file_stem()
                                .and_then(|s| s.to_str())
                                .unwrap_or("")
                                .to_string();
                            let mtime = meta
                                .modified()
                                .ok()
                                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                                .map(|d| d.as_secs())
                                .unwrap_or(0);
                            out.push(DiscoveredSession {
                                client: "claude".to_string(),
                                session_id: sid,
                                path: fp,
                                modified_secs: mtime,
                                size_bytes: meta.len(),
                            });
                        }
                    }
                }
            }
        }
    }

    out.sort_by(|a, b| b.modified_secs.cmp(&a.modified_secs));
    if limit > 0 && out.len() > limit {
        out.truncate(limit);
    }
    out
}

/// 解析单个 transcript 文件（支持游标增量缓存）
pub fn parse_transcript_file(
    path: &Path,
    client_hint: Option<&str>,
    agent_id: Option<&str>,
    session_override: Option<&str>,
    use_cache: bool,
) -> Result<(Vec<EagleEvent>, AdapterMeta)> {
    let meta_fs = fs::metadata(path)?;
    let file_size = meta_fs.len();
    let client = detect_client(path, client_hint);
    let session_id = session_override
        .map(|s| s.to_string())
        .unwrap_or_else(|| infer_session_id(path));
    let agent = normalize_agent_id(agent_id.unwrap_or(""));

    let cpath = cache_file_for(path);
    let mut state = if use_cache && !cfg!(test) {
        fs::read_to_string(&cpath)
            .ok()
            .and_then(|s| serde_json::from_str::<CursorCache>(&s).ok())
            .filter(|c| c.byte_offset <= file_size)
            .unwrap_or_default()
    } else if use_cache && std::env::var("AGENT_BODY_EAGLE_CACHE").is_ok() {
        fs::read_to_string(&cpath)
            .ok()
            .and_then(|s| serde_json::from_str::<CursorCache>(&s).ok())
            .filter(|c| c.byte_offset <= file_size)
            .unwrap_or_default()
    } else {
        CursorCache::default()
    };

    if state.byte_offset == file_size && state.file_size == file_size && file_size > 0 {
        let meta = AdapterMeta {
            path: path.display().to_string(),
            client,
            session_id,
            format_version: "v1".to_string(),
            file_size,
            cache_hit: true,
            unknown_count: state.unknown_count,
        };
        return Ok((state.events, meta));
    }

    let mut f = File::open(path)?;
    f.seek(SeekFrom::Start(state.byte_offset))?;
    let mut reader = BufReader::new(f);
    let mut buf = String::new();
    let mut offset = state.byte_offset;

    loop {
        buf.clear();
        let n = reader.read_line(&mut buf)?;
        if n == 0 {
            break;
        }
        offset += n as u64;
        let trimmed = buf.trim();
        if trimmed.is_empty() {
            continue;
        }
        match serde_json::from_str::<Value>(trimmed) {
            Ok(v) => {
                if client == "claude" {
                    parse_claude_line(&v, &agent, &session_id, &mut state);
                } else {
                    parse_agy_line(&v, &agent, &session_id, &mut state);
                }
            }
            Err(_) => {
                state.unknown_count += 1;
                state.events.push(EagleEvent {
                    ts: String::new(),
                    agent_id: agent.clone(),
                    session_id: session_id.clone(),
                    client: client.clone(),
                    kind: EagleKind::Unknown,
                    name: "malformed_line".to_string(),
                    ok: false,
                    elapsed_us: 0,
                    in_bytes: n as u64,
                    out_bytes: 0,
                    est_tokens: 0,
                    hits: None,
                    ref_hash: sha256_hex(trimmed),
                    context_tokens: None,
                    distilled: false,
                    blocked: false,
                });
            }
        }
    }

    state.file_size = file_size;
    state.byte_offset = offset;

    if use_cache && (!cfg!(test) || std::env::var("AGENT_BODY_EAGLE_CACHE").is_ok()) {
        if let Some(parent) = cpath.parent() {
            if let Err(err) = fs::create_dir_all(parent) {
                eprintln!("[Eagle] 创建游标缓存目录失败 ({}): {}", parent.display(), err);
            }
        }
        match serde_json::to_string(&state) {
            Ok(serialized) => {
                if let Err(err) = fs::write(&cpath, serialized) {
                    eprintln!("[Eagle] 写入游标缓存失败 ({}): {}", cpath.display(), err);
                }
            }
            Err(err) => {
                eprintln!("[Eagle] 序列化游标缓存失败 ({}): {}", cpath.display(), err);
            }
        }
    }

    let meta = AdapterMeta {
        path: path.display().to_string(),
        client,
        session_id,
        format_version: "v1".to_string(),
        file_size,
        cache_hit: false,
        unknown_count: state.unknown_count,
    };
    Ok((state.events, meta))
}

fn detect_client(path: &Path, hint: Option<&str>) -> String {
    if let Some(h) = hint {
        let h = h.trim().to_ascii_lowercase();
        if !h.is_empty() {
            return h;
        }
    }
    let s = path.to_string_lossy();
    if s.contains(".claude") {
        "claude".to_string()
    } else {
        "agy".to_string()
    }
}

fn infer_session_id(path: &Path) -> String {
    let comps: Vec<String> = path
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_string())
        .collect();
    for (i, seg) in comps.iter().enumerate() {
        if seg == "brain" && i + 1 < comps.len() {
            return comps[i + 1].clone();
        }
    }
    path.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown")
        .to_string()
}

fn classify_tool_kind(tool_name: &str, target: &str) -> (EagleKind, String) {
    let lower = tool_name.to_ascii_lowercase();
    if target.ends_with("SKILL.md") || target.contains("/skills/") && target.ends_with(".md") {
        let skill = target
            .split('/')
            .rev()
            .nth(1)
            .unwrap_or("skill")
            .to_string();
        return (EagleKind::SkillRead, skill);
    }
    if lower == "call_mcp_tool" || lower.starts_with("mcp__") || lower.starts_with("body_") {
        return (EagleKind::Mcp, tool_name.to_string());
    }
    (EagleKind::Tool, tool_name.to_string())
}

fn extract_target_from_args(args: &Value) -> String {
    for k in [
        "Path",
        "file_path",
        "path",
        "CommandLine",
        "command",
        "query",
        "Query",
        "ToolName",
        "url",
        "Url",
    ] {
        if let Some(v) = args.get(k).and_then(|x| x.as_str()) {
            return SecretRedactor::redact_single_line(v);
        }
    }
    String::new()
}

fn parse_agy_line(v: &Value, agent: &str, session_id: &str, state: &mut CursorCache) {
    let typ = v.get("type").and_then(|x| x.as_str()).unwrap_or("");
    let ts = v
        .get("created_at")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();

    match typ {
        "PLANNER_RESPONSE" => {
            let in_tok = v.get("input_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
            let cache_tok = v
                .get("cache_read_tokens")
                .and_then(|x| x.as_u64())
                .unwrap_or(0);
            let out_tok = v.get("output_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
            let model = v
                .get("model")
                .and_then(|x| x.as_str())
                .unwrap_or("unknown")
                .to_string();
            let ctx = in_tok + cache_tok;
            state.events.push(EagleEvent {
                ts: ts.clone(),
                agent_id: agent.to_string(),
                session_id: session_id.to_string(),
                client: "agy".to_string(),
                kind: EagleKind::LlmTurn,
                name: model,
                ok: true,
                elapsed_us: 0,
                in_bytes: 0,
                out_bytes: 0,
                est_tokens: out_tok,
                hits: None,
                ref_hash: String::new(),
                context_tokens: if ctx > 0 { Some(ctx) } else { None },
                distilled: false,
                blocked: false,
            });
            if let Some(tcs) = v.get("tool_calls").and_then(|x| x.as_array()) {
                for tc in tcs {
                    let tname = tc
                        .get("name")
                        .and_then(|x| x.as_str())
                        .unwrap_or("unknown");
                    let args = tc.get("args").cloned().unwrap_or(Value::Null);
                    let target = extract_target_from_args(&args);
                    let (kind, norm_name) = classify_tool_kind(tname, &target);
                    let id = tc
                        .get("id")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string();
                    let in_bytes = serde_json::to_string(&args).map(|s| s.len() as u64).unwrap_or(0);
                    let ref_hash = if target.is_empty() {
                        sha256_hex(tname)
                    } else {
                        sha256_hex(&format!("{}::{}", norm_name, target))
                    };
                    let key = if id.is_empty() {
                        format!("__last_{}", state.pending_tools.len())
                    } else {
                        id
                    };
                    state.pending_tools.insert(
                        key,
                        PendingTool {
                            name: norm_name,
                            kind,
                            ref_hash,
                            in_bytes,
                            ts: ts.clone(),
                        },
                    );
                }
            }
        }
        "GENERIC" => {
            let content = v.get("content").and_then(|x| x.as_str()).unwrap_or("");
            let out_bytes = content.len() as u64;
            let est_tokens = (out_bytes as f64 / BYTES_PER_TOKEN).ceil() as u64;
            let distilled = content.contains("[agent-body distill:");
            let failed = content.contains("Command exited with code ")
                && !content.contains("Command exited with code 0")
                || content.contains("\"isError\":true")
                || content.starts_with("error:")
                || content.contains("\nerror:");

            // AGY GENERIC 通常紧跟对应的 tool_call；取最早插入的 pending（兼容无 id 情况）
            let pending_key = state.pending_tools.keys().next().cloned();
            let pending = pending_key.and_then(|k| state.pending_tools.remove(&k));
            let (kind, name, ref_hash, in_bytes) = match pending {
                Some(p) => (p.kind, p.name, p.ref_hash, p.in_bytes),
                None => (EagleKind::Tool, "tool_output".to_string(), String::new(), 0),
            };
            state.events.push(EagleEvent {
                ts,
                agent_id: agent.to_string(),
                session_id: session_id.to_string(),
                client: "agy".to_string(),
                kind,
                name,
                ok: !failed,
                elapsed_us: 0,
                in_bytes,
                out_bytes,
                est_tokens,
                hits: None,
                ref_hash,
                context_tokens: None,
                distilled,
                blocked: false,
            });
        }
        "CHECKPOINT" => {
            state.events.push(EagleEvent {
                ts,
                agent_id: agent.to_string(),
                session_id: session_id.to_string(),
                client: "agy".to_string(),
                kind: EagleKind::Checkpoint,
                name: "checkpoint".to_string(),
                ok: true,
                elapsed_us: 0,
                in_bytes: 0,
                out_bytes: 0,
                est_tokens: 0,
                hits: None,
                ref_hash: String::new(),
                context_tokens: None,
                distilled: false,
                blocked: false,
            });
        }
        "USER_INPUT" | "SYSTEM_MESSAGE" | "" => {}
        _ => {
            state.unknown_count += 1;
        }
    }
}

fn parse_claude_line(v: &Value, agent: &str, session_id: &str, state: &mut CursorCache) {
    let typ = v.get("type").and_then(|x| x.as_str()).unwrap_or("");
    let ts = v
        .get("timestamp")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let msg = v.get("message");
    match typ {
        "assistant" => {
            if let Some(m) = msg {
                if let Some(u) = m.get("usage") {
                    let in_tok = u.get("input_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
                    let cache_tok = u
                        .get("cache_read_input_tokens")
                        .and_then(|x| x.as_u64())
                        .unwrap_or(0);
                    let out_tok = u.get("output_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
                    let model = m
                        .get("model")
                        .and_then(|x| x.as_str())
                        .unwrap_or("claude")
                        .to_string();
                    let ctx = in_tok + cache_tok;
                    state.events.push(EagleEvent {
                        ts: ts.clone(),
                        agent_id: agent.to_string(),
                        session_id: session_id.to_string(),
                        client: "claude".to_string(),
                        kind: EagleKind::LlmTurn,
                        name: model,
                        ok: true,
                        elapsed_us: 0,
                        in_bytes: 0,
                        out_bytes: 0,
                        est_tokens: out_tok,
                        hits: None,
                        ref_hash: String::new(),
                        context_tokens: if ctx > 0 { Some(ctx) } else { None },
                        distilled: false,
                        blocked: false,
                    });
                }
                if let Some(blocks) = m.get("content").and_then(|x| x.as_array()) {
                    for b in blocks {
                        if b.get("type").and_then(|x| x.as_str()) == Some("tool_use") {
                            let id = b.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
                            let tname = b.get("name").and_then(|x| x.as_str()).unwrap_or("unknown");
                            let input = b.get("input").cloned().unwrap_or(Value::Null);
                            let target = extract_target_from_args(&input);
                            let (kind, norm_name) = classify_tool_kind(tname, &target);
                            let in_bytes =
                                serde_json::to_string(&input).map(|s| s.len() as u64).unwrap_or(0);
                            let ref_hash = if target.is_empty() {
                                sha256_hex(tname)
                            } else {
                                sha256_hex(&format!("{}::{}", norm_name, target))
                            };
                            if !id.is_empty() {
                                state.pending_tools.insert(
                                    id,
                                    PendingTool {
                                        name: norm_name,
                                        kind,
                                        ref_hash,
                                        in_bytes,
                                        ts: ts.clone(),
                                    },
                                );
                            }
                        }
                    }
                }
            }
        }
        "user" => {
            if let Some(blocks) = msg
                .and_then(|m| m.get("content"))
                .and_then(|x| x.as_array())
            {
                for b in blocks {
                    if b.get("type").and_then(|x| x.as_str()) == Some("tool_result") {
                        let id = b
                            .get("tool_use_id")
                            .and_then(|x| x.as_str())
                            .unwrap_or("");
                        let is_err = b.get("is_error").and_then(|x| x.as_bool()).unwrap_or(false);
                        let content = match b.get("content") {
                            Some(Value::String(s)) => s.clone(),
                            Some(other) => serde_json::to_string(other).unwrap_or_default(),
                            None => String::new(),
                        };
                        let out_bytes = content.len() as u64;
                        let est_tokens = (out_bytes as f64 / BYTES_PER_TOKEN).ceil() as u64;
                        let distilled = content.contains("[agent-body distill:");
                        let pending = state.pending_tools.remove(id);
                        let (kind, name, ref_hash, in_bytes) = match pending {
                            Some(p) => (p.kind, p.name, p.ref_hash, p.in_bytes),
                            None => (EagleKind::Tool, "tool_result".to_string(), String::new(), 0),
                        };
                        state.events.push(EagleEvent {
                            ts: ts.clone(),
                            agent_id: agent.to_string(),
                            session_id: session_id.to_string(),
                            client: "claude".to_string(),
                            kind,
                            name,
                            ok: !is_err,
                            elapsed_us: 0,
                            in_bytes,
                            out_bytes,
                            est_tokens,
                            hits: None,
                            ref_hash,
                            context_tokens: None,
                            distilled,
                            blocked: false,
                        });
                    }
                }
            }
        }
        "attachment" | "mode" | "permission-mode" | "atis-latch" | "last-prompt"
        | "file-history-snapshot" | "file-history-delta" | "" => {}
        _ => {
            state.unknown_count += 1;
        }
    }
}

/// 从 Phase 85 审计链读取事件并转换为 `EagleEvent`
pub fn events_from_chain(path: &Path, agent_filter: Option<&str>) -> Result<Vec<EagleEvent>> {
    let entries = chain::read_entries(path, None)?;
    let mut out = Vec::new();
    for e in entries {
        let aid = normalize_agent_id(&e.agent_id);
        if let Some(f) = agent_filter {
            if aid != normalize_agent_id(f) {
                continue;
            }
        }
        let (kind, name) = classify_audit_action(&e.action);
        let blocked = e.outcome == "blocked";
        let ok = matches!(e.outcome.as_str(), "success" | "recovered" | "dry_run" | "warn");
        out.push(EagleEvent {
            ts: e.ts,
            agent_id: aid,
            session_id: e.session_id,
            client: "audit_chain".to_string(),
            kind,
            name,
            ok,
            elapsed_us: 0,
            in_bytes: 0,
            out_bytes: 0,
            est_tokens: 0,
            hits: None,
            ref_hash: if e.target.is_empty() {
                e.evidence_sha256
            } else {
                sha256_hex(&e.target)
            },
            context_tokens: None,
            distilled: false,
            blocked,
        });
    }
    Ok(out)
}

/// 从 Storage 的 `audit_events` 读取事件转换为 `EagleEvent`
pub fn events_from_storage(
    storage: &Storage,
    agent_filter: Option<&str>,
    window: Option<&str>,
    limit: usize,
) -> Result<Vec<EagleEvent>> {
    let rows = storage.query_audit_events(&AuditQueryFilter {
        domain: Some("IN_AGENT".to_string()),
        window: window.map(|s| s.to_string()),
        limit,
        ..Default::default()
    })?;
    Ok(rows
        .into_iter()
        .filter_map(|r| audit_record_to_eagle(&r, agent_filter))
        .collect())
}

fn audit_record_to_eagle(r: &AuditEventRecord, agent_filter: Option<&str>) -> Option<EagleEvent> {
    let aid = normalize_agent_id(&r.actor_id);
    if let Some(f) = agent_filter {
        if aid != normalize_agent_id(f) {
            return None;
        }
    }
    let full_action = format!("{}:{}", r.category, r.action);
    let (kind, name) = classify_audit_action(&full_action);
    let hits = r.before_after_delta.get("hits").and_then(|v| v.as_u64());
    let qhash = r
        .before_after_delta
        .get("query_hash")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| {
            if r.target_id.is_empty() {
                r.evidence_sha256.clone()
            } else {
                sha256_hex(&r.target_id)
            }
        });
    let client = r
        .before_after_delta
        .get("agent_client")
        .and_then(|v| v.as_str())
        .unwrap_or(&r.source_channel)
        .to_string();
    let blocked = r.outcome == "blocked";
    let ok = matches!(r.outcome.as_str(), "success" | "recovered" | "dry_run" | "warn");
    Some(EagleEvent {
        ts: r.created_at.clone(),
        agent_id: aid,
        session_id: r.session_id.clone(),
        client,
        kind,
        name,
        ok,
        elapsed_us: r.elapsed_us.max(0) as u64,
        in_bytes: r
            .before_after_delta
            .get("in_bytes")
            .and_then(|v| v.as_u64())
            .unwrap_or(0),
        // Phase 90 补链：从审计 delta 读取真实输出字节与 token 估算
        out_bytes: r
            .before_after_delta
            .get("out_bytes")
            .and_then(|v| v.as_u64())
            .unwrap_or(0),
        est_tokens: r
            .before_after_delta
            .get("est_tokens")
            .and_then(|v| v.as_u64())
            .unwrap_or(0),
        hits,
        ref_hash: qhash,
        context_tokens: None,
        distilled: false,
        blocked,
    })
}

fn classify_audit_action(action: &str) -> (EagleKind, String) {
    if action.starts_with("memory_recall:") {
        return (EagleKind::MemoryRecall, "body_memory_search".to_string());
    }
    if action.starts_with("hook_pre_guard:")
        || action.starts_with("hook_post_exec:")
        || action.starts_with("hook_pre_token_guard:")
        || action.starts_with("hook_post_recovery:")
    {
        let name = action.split(':').nth(1).unwrap_or(action).to_string();
        return (EagleKind::Hook, name);
    }
    if action.starts_with("mesh_collab:") {
        let name = action.split(':').nth(1).unwrap_or(action).to_string();
        return (EagleKind::A2a, name);
    }
    if action.starts_with("tool_call:") {
        let name = action.split(':').nth(1).unwrap_or(action).to_string();
        return (EagleKind::Mcp, name);
    }
    (EagleKind::Tool, action.to_string())
}
