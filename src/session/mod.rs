use std::fs;
use std::sync::Arc;
use serde::{Deserialize, Serialize};
use anyhow::Result;
use crate::storage::{Storage, models::MemoryRecord};
use crate::changes::ChangesEngine;

pub mod ephemeral_ledger;
pub mod events;
pub mod lifecycle;
pub use lifecycle::{SessionLifecycleManager, SessionState};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionCloseResult {
    pub session_id: String,
    pub cleaned_files_count: usize,
    pub freed_bytes: u64,
    pub cleaned_paths: Vec<String>,
    pub changes_summary: String,
    pub saved_memory_id: Option<String>,
    #[serde(default)]
    pub is_dry_run: bool,
    #[serde(default)]
    pub saved_checkpoint_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ephemeral_residue_warning: Option<String>,
}

pub struct SessionManager {
    storage: Arc<Storage>,
}

impl SessionManager {
    pub fn new(storage: Arc<Storage>) -> Self {
        Self { storage }
    }

    /// 会话完工结算与环境治理 (默认直接物理删除临时文件)
    pub fn close_session(&self, session_id: &str, clean_temp: bool) -> Result<SessionCloseResult> {
        self.close_session_with_dry_run(session_id, clean_temp, false)
    }

    /// 支持 dry-run 保护的会话结算与治理 (规约 #8)
    pub fn close_session_with_dry_run(
        &self,
        session_id: &str,
        clean_temp: bool,
        dry_run: bool,
    ) -> Result<SessionCloseResult> {
        self.close_session_with_handoff(session_id, clean_temp, dry_run, None, None, None)
    }

    /// 支持 dry-run 与可选跨大脑接力胶囊沉淀的会话结算 (Phase 44)
    pub fn close_session_with_handoff(
        &self,
        session_id: &str,
        clean_temp: bool,
        dry_run: bool,
        handoff_goal: Option<&str>,
        from_brain: Option<&str>,
        next_step_hint: Option<&str>,
    ) -> Result<SessionCloseResult> {
        self.close_session_with_handoff_details(
            session_id,
            clean_temp,
            dry_run,
            handoff_goal,
            from_brain,
            next_step_hint,
            &[],
        )
    }

    /// 完整会话结算（支持透传活跃文件列表，并在 Hook Stop 自动触发时防止覆盖或重复写入）
    #[allow(clippy::too_many_arguments)]
    pub fn close_session_with_handoff_details(
        &self,
        session_id: &str,
        clean_temp: bool,
        dry_run: bool,
        handoff_goal: Option<&str>,
        from_brain: Option<&str>,
        next_step_hint: Option<&str>,
        extra_active_files: &[String],
    ) -> Result<SessionCloseResult> {
        self.close_session_with_handoff_details_in_workspace(
            session_id,
            clean_temp,
            dry_run,
            handoff_goal,
            from_brain,
            next_step_hint,
            extra_active_files,
            None,
        )
    }

    /// 完整会话结算（支持工作区隔离路径，并在 Hook Stop / SessionEnd 触发时正确隔离读写）
    #[allow(clippy::too_many_arguments)]
    pub fn close_session_with_handoff_details_in_workspace(
        &self,
        session_id: &str,
        clean_temp: bool,
        dry_run: bool,
        handoff_goal: Option<&str>,
        from_brain: Option<&str>,
        next_step_hint: Option<&str>,
        extra_active_files: &[String],
        workspace_root: Option<&str>,
    ) -> Result<SessionCloseResult> {
        let mut cleaned_files_count = 0;
        let mut freed_bytes = 0;
        let mut cleaned_paths = Vec::new();

        if clean_temp {
            let tmp_dir_buf = crate::config::Config::load_effective_or_default().effective_temp_dir();
            Self::clean_session_temp_files(
                tmp_dir_buf.as_path(),
                session_id,
                dry_run,
                &mut cleaned_files_count,
                &mut freed_bytes,
                &mut cleaned_paths,
            );
        }

        let resolved_from_brain = from_brain
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("session_close");
        let is_hook_auto = resolved_from_brain.starts_with("hook:");
        let is_turn_stop = is_hook_auto && resolved_from_brain.ends_with(":stop");
        let is_session_end = is_hook_auto && resolved_from_brain.ends_with(":session_end");

        // 提取当前会话隔离变更摘要（不吸收其他会话或全局无会话变更，防止空会话生成垃圾摘要）
        let changes_engine = ChangesEngine::new(self.storage.clone());
        let changes = changes_engine.get_changes_for_session(session_id, 10)?;
        let changes_summary =
            changes_engine.generate_summary_markdown_for_session(session_id, 10)?;
        let has_meaningful_work =
            !is_turn_stop && (cleaned_files_count > 0 || freed_bytes > 0 || !changes.is_empty());

        let saved_memory_id = if has_meaningful_work {
            let mem_id = format!("mem-session-{}", session_id);
            // 幂等归档同会话历史遗留随机 ID 完工总结，避免 Stop hook 重复触发导致记忆膨胀 (规约 #21)
            let session_prefix = format!("会话 [{}] 完工环境总结", session_id);
            if let Ok(active_mems) = self.storage.list_all_active_memories(500) {
                for old_mem in active_mems {
                    if old_mem.id != mem_id && old_mem.content.starts_with(&session_prefix) {
                        if let Err(e) = self.storage.update_memory_status(&old_mem.id, "archived") {
                            eprintln!(
                                "[Session][WARN] 归档旧会话完工总结失败 ({}): {}",
                                old_mem.id, e
                            );
                        }
                    }
                }
            }

            // 确定性 ID upsert 并标为 low/0.4/0.3，防止流水账挤占高质量高可信记忆
            let mem_content = format!(
                "会话 [{}] 完工环境总结 (dry_run: {}):\n- 清理/待清理临时文件数: {}\n- 涉及空间: {} 字节\n- 环境变更:\n{}",
                session_id, dry_run, cleaned_files_count, freed_bytes, changes_summary
            );

            let memory_rec = MemoryRecord {
                provenance: "session:close".to_string(),
                confidence: 0.4,
                trust_level: "low".to_string(),
                expires_at: None,
                last_verified_at: Some(chrono::Utc::now().to_rfc3339()),
                contradiction_refs: Vec::new(),
                access_count: 0,
                last_accessed_at: None,
                demote_count: 0,
                demote_reason: None,
                demoted_at: None,
                id: mem_id.clone(),
                memory_type: "task".to_string(),
                content: mem_content,
                summary: Some(format!("会话 [{}] 完工环境归档结算", session_id)),
                source_agent: Some("session_close".to_string()),
                source_session: Some(session_id.to_string()),
                tags: vec!["session".to_string(), "close".to_string(), session_id.to_string()],
                weight: 0.3,
                pinned: false,
                status: "active".to_string(),
                embedding: vec![],
            };

            self.storage.insert_memory(&memory_rec)?;
            Some(mem_id)
        } else {
            None
        };

        let mut merged_active_files: Vec<String> = Vec::new();
        for f in extra_active_files.iter().chain(cleaned_paths.iter()) {
            let trimmed = f.trim();
            if trimmed.is_empty() {
                continue;
            }
            if is_hook_auto
                && (Self::is_agent_body_managed_path(trimmed)
                    || Self::is_unmodified_agent_body_instruction_file(workspace_root, trimmed))
            {
                continue;
            }
            if !merged_active_files.iter().any(|existing| existing == trimmed) {
                merged_active_files.push(trimmed.to_string());
                if merged_active_files.len() >= 8 {
                    break;
                }
            }
        }

        if is_session_end && !dry_run {
            if let Ok(locks) = self.storage.list_coordination_locks(None) {
                let coord =
                    crate::coordination::CoordinationEngine::new(self.storage.provider().clone());
                for lock in locks {
                    if crate::coordination::CoordinationEngine::extract_session_id(
                        lock.metadata.as_ref(),
                    ) == Some(session_id)
                    {
                        if let Err(e) = coord.release_for_session(
                            &lock.lock_id,
                            &lock.holder_agent,
                            Some(session_id),
                        ) {
                            eprintln!(
                                "[Session][WARN] SessionEnd 释放协调锁失败 (lock={}): {}",
                                lock.lock_id, e
                            );
                        }
                    }
                }
            }
        }

        let mut effective_goal = handoff_goal
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if is_hook_auto && effective_goal.is_some() && merged_active_files.is_empty() {
            self.collect_hook_fallback_files(session_id, workspace_root, &mut merged_active_files);
        }

        let saved_checkpoint_id = if let Some(raw_goal) = effective_goal.take() {
            let next_hint_trimmed = next_step_hint.unwrap_or("").trim();
            let is_generic_goal = raw_goal.starts_with("会话 ") && raw_goal.contains("结束自动接力");
            let is_generic_next = next_hint_trimmed.is_empty()
                || next_hint_trimmed.starts_with("新会话启动时会自动注入该接力胶囊");

            let goal = if is_hook_auto && is_generic_goal && !merged_active_files.is_empty() {
                let preview = merged_active_files
                    .iter()
                    .take(4)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("变更 {}（会话 {} 自动接力）", preview, session_id)
            } else {
                raw_goal
            };

            let mut skip_duplicate_or_richer = dry_run
                || (is_hook_auto
                    && is_generic_goal
                    && is_generic_next
                    && merged_active_files.is_empty());
            if !dry_run && !skip_duplicate_or_richer && is_hook_auto {
                if let Some(existing) = self
                    .storage
                    .list_body_checkpoints(Some("active"), 50)
                    .ok()
                    .and_then(|cps| cps.into_iter().find(|c| c.session_id == session_id))
                {
                    let existing_is_manual = !existing.from_brain.starts_with("hook:");
                    let custom_fact_count = existing
                        .verified_facts
                        .iter()
                        .filter(|f| {
                            !f.ends_with("已完成归档结算")
                                && !f.starts_with("自动捕获工作区变更文件")
                                && !f.starts_with(crate::hooks::handoff_verify::GIT_HEAD_FACT_PREFIX)
                                && !f.starts_with(crate::hooks::handoff_verify::GIT_DIRTY_FACT_PREFIX)
                        })
                        .count();
                    let existing_has_rich_findings =
                        custom_fact_count > 0 || !existing.open_blockers.is_empty();
                    if existing_is_manual || existing_has_rich_findings {
                        skip_duplicate_or_richer = true;
                    } else {
                        for prev_file in &existing.active_files {
                            let pf = prev_file.trim();
                            if !pf.is_empty()
                                && !merged_active_files.iter().any(|cur| cur == pf)
                                && merged_active_files.len() < 8
                            {
                                merged_active_files.push(pf.to_string());
                            }
                        }
                        let norm_ws = workspace_root
                            .and_then(crate::body::ContinuityManager::normalize_workspace_root);
                        let existing_ws = existing
                            .workspace_root
                            .as_deref()
                            .and_then(crate::body::ContinuityManager::normalize_workspace_root);
                        skip_duplicate_or_richer = existing.goal_summary.trim() == goal
                            && existing.next_step_hint.trim() == next_hint_trimmed
                            && existing.active_files == merged_active_files
                            && existing_ws == norm_ws;
                    }
                }
            }

            if skip_duplicate_or_richer {
                None
            } else {
                let mut verified_facts = vec![format!("会话 {} 已完成归档结算", session_id)];
                if is_hook_auto {
                    verified_facts.extend(crate::hooks::handoff_verify::capture_git_anchor(
                        workspace_root,
                    ));
                    if !merged_active_files.is_empty() && verified_facts.len() < 4 {
                        verified_facts.push(format!(
                            "自动捕获工作区变更文件 {} 个",
                            merged_active_files.len()
                        ));
                    }
                }
                crate::body::ContinuityManager::save_capsule(
                    &self.storage,
                    crate::body::ContinuityInput {
                        from_brain: resolved_from_brain.to_string(),
                        session_id: session_id.to_string(),
                        goal_summary: goal,
                        active_files: merged_active_files,
                        active_locks: vec![],
                        verified_facts,
                        open_blockers: vec![],
                        next_step_hint: next_hint_trimmed.to_string(),
                        token_budget: Some(300),
                        workspace_root: workspace_root.map(|s| s.to_string()),
                    },
                )
                .ok()
                .map(|c| c.checkpoint_id)
            }
        } else {
            None
        };

        crate::audit::AuditLogger::record_best_effort(
            &self.storage,
            crate::audit::AuditEventInput::in_agent("session", "session_close", "close_session")
                .with_session(session_id)
                .with_target("session", session_id)
                .with_outcome(if dry_run { "dry_run" } else { "success" })
                .with_delta(serde_json::json!({
                    "cleaned_files_count": cleaned_files_count,
                    "freed_bytes": freed_bytes,
                    "cleaned_paths": cleaned_paths,
                    "saved_memory_id": saved_memory_id,
                    "saved_checkpoint_id": saved_checkpoint_id,
                })),
        );
        events::append_best_effort(
            &self.storage,
            events::closed_event_id(session_id),
            "session.closed",
            session_id,
            serde_json::json!({
                "dry_run": dry_run,
                "cleaned_files_count": cleaned_files_count,
                "freed_bytes": freed_bytes,
                "saved_memory_id": saved_memory_id,
                "saved_checkpoint_id": saved_checkpoint_id,
            }),
        );
        if !dry_run {
            let receipt_in = crate::body::work_receipt::GenerateWorkReceiptInput {
                session_id: session_id.to_string(),
                ticket_ref: None,
                agent_id: Some(resolved_from_brain.to_string()),
                modified_files: extra_active_files.to_vec(),
                brain_client: Some("session_close".to_string()),
                generated_at: None,
            };
            if let Err(err) = crate::body::work_receipt::generate_work_receipt(&self.storage, &receipt_in) {
                eprintln!("[SessionClose][WARN] 自动生成工单回执失败 ({}): {}", session_id, err);
            }
        }

        let ephemeral_residue_warning = crate::session::ephemeral_ledger::audit_session_residue(session_id)
            .ok()
            .and_then(|rep| crate::session::ephemeral_ledger::format_residue_warning(&rep));

        Ok(SessionCloseResult {
            session_id: session_id.to_string(),
            cleaned_files_count,
            freed_bytes,
            cleaned_paths,
            changes_summary,
            saved_memory_id,
            is_dry_run: dry_run,
            saved_checkpoint_id,
            ephemeral_residue_warning,
        })
    }

    /// 判断路径是否为 agent-body 自身生成的托管产物（避免 `Stop` 自动接力胶囊把它们误当用户业务变更）。
    pub(crate) fn is_agent_body_managed_path(path: &str) -> bool {
        let norm = path.trim().trim_start_matches("./").replace('\\', "/");
        if norm.is_empty() {
            return true;
        }
        let exact_or_prefix = [
            ".agent-body/",
            ".claude/hooks/",
            ".gemini/config/hooks/",
            ".codex/hooks/",
            ".hermes/hooks/",
        ];
        if exact_or_prefix
            .iter()
            .any(|p| norm.starts_with(p) || norm.contains(&format!("/{}", p)))
        {
            return true;
        }
        let exact_files = [
            ".agent-body",
            ".claude/settings.local.json",
            ".gemini/config/hooks.json",
            ".cursor/hooks.json",
            ".hermes/agent-body-rules.md",
            ".ripgreprc",
        ];
        exact_files
            .iter()
            .any(|f| norm == *f || norm.ends_with(&format!("/{}", f)))
    }

    /// 判断 `CLAUDE.md` / `AGENTS.md` / `.cursorrules` 是否为 `init`/`hooks generate` 生成且未经用户修改的纯模板文件。
    pub(crate) fn is_unmodified_agent_body_instruction_file(workspace_root: Option<&str>, candidate: &str) -> bool {
        let norm = candidate.trim().trim_start_matches("./").replace('\\', "/");
        let client_type = if norm == "CLAUDE.md" || norm.ends_with("/CLAUDE.md") {
            crate::hooks::client_gen::ClientType::Claude
        } else if norm == "AGENTS.md" || norm.ends_with("/AGENTS.md") {
            crate::hooks::client_gen::ClientType::Codex
        } else if norm == ".cursorrules" || norm.ends_with("/.cursorrules") {
            crate::hooks::client_gen::ClientType::Cursor
        } else {
            return false;
        };

        let path = std::path::Path::new(candidate.trim());
        let full_path = if path.is_absolute() {
            path.to_path_buf()
        } else if let Some(ws) = workspace_root.map(str::trim).filter(|s| !s.is_empty()) {
            std::path::Path::new(ws).join(&norm)
        } else {
            return false;
        };

        let Ok(content) = std::fs::read_to_string(&full_path) else {
            return false;
        };
        let (template, _) = crate::hooks::client_gen::ClientHookGenerator::render_template(client_type);
        let trimmed = content.trim();
        let inner = trimmed
            .strip_prefix("<!-- agent-body:begin -->")
            .and_then(|s| s.strip_suffix("<!-- agent-body:end -->"))
            .map(str::trim)
            .unwrap_or(trimmed);
        if inner == template.trim() {
            return true;
        }
        // 老仓库已有 tracked CLAUDE.md / AGENTS.md / .cursorrules 且仅由 init/hooks generate 注入托管区块时，
        // 剥离托管区块后若与 HEAD 内容完全一致，说明用户未改动业务规则，同样应予过滤。
        if let Some(ws) = workspace_root.map(str::trim).filter(|s| !s.is_empty()) {
            let ws_path = std::path::Path::new(ws);
            let rel = full_path
                .strip_prefix(ws_path)
                .ok()
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|| norm.clone());
            if let Some(stripped_cur) = Self::strip_agent_body_managed_block(&content) {
                if let Ok(out) = std::process::Command::new("git")
                    .args(["-C", ws, "show", &format!("HEAD:{}", rel)])
                    .output()
                {
                    if out.status.success() {
                        let head_raw = String::from_utf8_lossy(&out.stdout);
                        let stripped_head = Self::strip_agent_body_managed_block(&head_raw)
                            .unwrap_or_else(|| head_raw.trim().to_string());
                        if stripped_cur == stripped_head {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    fn strip_agent_body_managed_block(content: &str) -> Option<String> {
        let begin = content.find("<!-- agent-body:begin -->")?;
        let after_begin = &content[begin..];
        let end_rel = after_begin.find("<!-- agent-body:end -->")?;
        let end = begin + end_rel + "<!-- agent-body:end -->".len();
        let mut combined = String::with_capacity(content.len());
        combined.push_str(&content[..begin]);
        combined.push_str(&content[end..]);
        Some(combined.trim().to_string())
    }

    /// 当 `Stop`/`SessionEnd` 自动接力缺少显式文件列表时，从最近 `hook_post_exec` 审计记录及工作区 `git status` 补充活跃变更文件。
    fn collect_hook_fallback_files(
        &self,
        session_id: &str,
        workspace_root: Option<&str>,
        out: &mut Vec<String>,
    ) {
        let push_unique = |candidate: &str, buf: &mut Vec<String>| {
            let trimmed = candidate.trim();
            if !trimmed.is_empty()
                && !Self::is_agent_body_managed_path(trimmed)
                && !Self::is_unmodified_agent_body_instruction_file(workspace_root, trimmed)
                && crate::hooks::token_guard::detect_noise_path(trimmed, &[]).is_none()
                && buf.len() < 8
                && !buf.iter().any(|existing| existing == trimmed)
            {
                buf.push(trimmed.to_string());
            }
        };

        let norm_ws = workspace_root
            .and_then(crate::body::ContinuityManager::normalize_workspace_root);

        let sid = session_id.trim();
        let events = if sid.is_empty() {
            Vec::new()
        } else {
            self.storage
                .query_audit_events(&crate::storage::AuditQueryFilter {
                    category: Some("hook_post_exec".to_string()),
                    session_id: Some(sid.to_string()),
                    window: Some("1h".to_string()),
                    limit: 20,
                    ..Default::default()
                })
                .unwrap_or_default()
        };
        if !events.is_empty() {
            for ev in events {
                if ev.target_type != "file" {
                    continue;
                }
                let path_str = ev.target_id.trim();
                if path_str.is_empty() {
                    continue;
                }
                if let Some(ws) = norm_ws.as_deref() {
                    if std::path::Path::new(path_str).is_absolute() {
                        let norm_path =
                            crate::body::ContinuityManager::normalize_workspace_root(path_str);
                        let matches_norm = norm_path
                            .as_deref()
                            .map(|p| p.starts_with(ws))
                            .unwrap_or(false);
                        let matches_raw = workspace_root
                            .map(|raw| {
                                let raw_trimmed = raw.trim().replace('\\', "/");
                                let raw_base = raw_trimmed.trim_end_matches('/');
                                !raw_base.is_empty() && path_str.replace('\\', "/").starts_with(raw_base)
                            })
                            .unwrap_or(false);
                        if !matches_norm && !matches_raw {
                            continue;
                        }
                    }
                }
                push_unique(path_str, out);
                if out.len() >= 8 {
                    return;
                }
            }
        }

        if let Some(ws) = workspace_root.map(str::trim).filter(|s| !s.is_empty()) {
            if let Ok(output) = std::process::Command::new("git")
                .arg("-C")
                .arg(ws)
                .args(["status", "--porcelain", "-uall"])
                .output()
            {
                if output.status.success() {
                    let stdout = String::from_utf8_lossy(&output.stdout);
                    for line in stdout.lines() {
                        if line.len() <= 3 {
                            continue;
                        }
                        let raw_path = line[3..].trim();
                        let path = raw_path
                            .rsplit(" -> ")
                            .next()
                            .unwrap_or(raw_path)
                            .trim_matches('"');
                        push_unique(path, out);
                        if out.len() >= 8 {
                            break;
                        }
                    }
                }
            }
        }
    }

    /// 仅清理当前会话归属的普通临时文件：禁止空/过短 session_id 误删、禁止符号链接、禁止越权清扫其他会话的 test_/tmp_ 文件
    pub(crate) fn clean_session_temp_files(
        tmp_dir: &std::path::Path,
        session_id: &str,
        dry_run: bool,
        cleaned_files_count: &mut usize,
        freed_bytes: &mut u64,
        cleaned_paths: &mut Vec<String>,
    ) {
        let sid = session_id.trim();
        if sid.len() < 4 || sid.contains('/') || sid.contains('\\') || sid.contains("..") {
            return;
        }
        let Ok(dir_meta) = fs::symlink_metadata(tmp_dir) else {
            return;
        };
        if dir_meta.file_type().is_symlink() || !dir_meta.file_type().is_dir() {
            return;
        }
        let raw_dir = tmp_dir.to_string_lossy();
        if crate::body::AutonomyEnvelope::is_forbidden_target(&raw_dir).is_some()
            || crate::hooks::shell_guard::check_critical_path(&raw_dir).is_some()
        {
            return;
        }
        let Ok(canon_dir) = fs::canonicalize(tmp_dir) else {
            return;
        };
        let canon_dir_str = canon_dir.to_string_lossy();
        if crate::body::AutonomyEnvelope::is_forbidden_target(&canon_dir_str).is_some()
            || crate::hooks::shell_guard::check_critical_path(&canon_dir_str).is_some()
        {
            return;
        }
        if let Ok(entries) = fs::read_dir(&canon_dir) {
            for entry in entries.flatten() {
                let Ok(ft) = entry.file_type() else {
                    continue;
                };
                // 严格拒绝符号链接和子目录，仅处理普通文件
                if !ft.is_file() {
                    continue;
                }
                let path = entry.path();
                let file_name = path.file_name().unwrap_or_default().to_string_lossy();
                if file_name.contains(sid) {
                    let file_len = entry.metadata().map(|m| m.len()).unwrap_or(0);
                    if dry_run {
                        *freed_bytes += file_len;
                        *cleaned_files_count += 1;
                        cleaned_paths.push(path.to_string_lossy().to_string());
                    } else {
                        match fs::remove_file(&path) {
                            Ok(()) => {
                                *freed_bytes += file_len;
                                *cleaned_files_count += 1;
                                cleaned_paths.push(path.to_string_lossy().to_string());
                            }
                            Err(e) => {
                                eprintln!("[Session][WARN] 清理临时文件失败 ({:?}): {}", path, e);
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::models::ChangeRecord;

    #[test]
    fn test_session_close_and_archive() {
        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        let sm = SessionManager::new(storage.clone());

        // 无实质工作与变更时应跳过写入记忆，避免零信息污染
        let zero_res = sm.close_session("session-empty-01", false).unwrap();
        assert!(zero_res.saved_memory_id.is_none());
        let empty_mems = storage.list_all_active_memories(10).unwrap();
        assert!(empty_mems.is_empty());

        // 存在宿主变更时写入确定性 ID 且低置信的收尾摘要
        storage
            .record_change(&ChangeRecord {
                id: None,
                change_type: "file_modified".to_string(),
                target: "/tmp/demo.rs".to_string(),
                description: Some("updated demo".to_string()),
                details: serde_json::json!({}),
                source: "test".to_string(),
                source_session: Some("session-test-01".to_string()),
                created_at: None,
            })
            .unwrap();

        let res = sm.close_session("session-test-01", false).unwrap();
        assert_eq!(res.session_id, "session-test-01");
        assert_eq!(
            res.saved_memory_id.as_deref(),
            Some("mem-session-session-test-01")
        );

        let mem = storage
            .get_memory_by_id("mem-session-session-test-01")
            .unwrap()
            .expect("session summary saved");
        assert!(mem.content.contains("完工环境总结"));
        assert_eq!(mem.trust_level, "low");
        assert!((mem.confidence - 0.4).abs() < 1e-6);
        assert!((mem.weight - 0.3).abs() < 1e-6);
        assert!(
            storage
                .search_memories_fts("\"session-test-01\"", 5)
                .unwrap()
                .is_empty(),
            "low-trust 会话总结不应污染常规 FTS 热召回"
        );
    }

    #[test]
    fn test_close_session_idempotent_archives_previous_summary() {
        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        storage
            .record_change(&ChangeRecord {
                id: None,
                change_type: "file_created".to_string(),
                target: "/tmp/demo2.rs".to_string(),
                description: Some("created demo2".to_string()),
                details: serde_json::json!({}),
                source: "test".to_string(),
                source_session: Some("session-dup-01".to_string()),
                created_at: None,
            })
            .unwrap();
        let sm = SessionManager::new(storage.clone());

        let first = sm.close_session("session-dup-01", false).expect("first close");
        let second = sm.close_session("session-dup-01", false).expect("second close");
        assert_eq!(
            first.saved_memory_id.as_deref(),
            Some("mem-session-session-dup-01")
        );
        assert_eq!(first.saved_memory_id, second.saved_memory_id);

        let active = storage.list_all_active_memories(100).expect("list active");
        let active_matches: Vec<_> = active
            .iter()
            .filter(|m| m.content.starts_with("会话 [session-dup-01] 完工环境总结"))
            .collect();
        assert_eq!(
            active_matches.len(),
            1,
            "重复调用 close_session 后 active 完工总结应仅有 1 条"
        );
        assert_eq!(
            Some(active_matches[0].id.clone()),
            second.saved_memory_id,
            "保留的应为最新一次结算记录"
        );
    }

    #[test]
    fn test_close_session_isolates_changes_across_sessions() {
        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        storage
            .record_change(&ChangeRecord {
                id: None,
                change_type: "file_modified".to_string(),
                target: "/tmp/alpha.py".to_string(),
                description: Some("edit alpha".to_string()),
                details: serde_json::json!({}),
                source: "agent_hook".to_string(),
                source_session: Some("sess-A".to_string()),
                created_at: None,
            })
            .unwrap();

        let sm = SessionManager::new(storage.clone());
        let empty_b = sm.close_session("sess-B", false).expect("close sess-B");
        assert!(
            empty_b.saved_memory_id.is_none(),
            "sess-B 无自身变更，不应吸收 sess-A 变更生成记忆"
        );
        assert!(storage
            .get_memory_by_id("mem-session-sess-B")
            .unwrap()
            .is_none());

        let closed_a = sm.close_session("sess-A", false).expect("close sess-A");
        assert_eq!(closed_a.saved_memory_id.as_deref(), Some("mem-session-sess-A"));
    }

    #[test]
    fn test_issue_20_close_handoff_details_merges_active_files_and_guards_hook_duplicates() {
        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        let sm = SessionManager::new(storage.clone());

        // 1. First hook Stop close saves capsule with explicit active files
        let first = sm
            .close_session_with_handoff_details(
                "sess-stop-guard",
                false,
                false,
                Some("实现认证中间件"),
                Some("hook:claude:stop"),
                Some("补充单测"),
                &["src/auth.rs".to_string(), "src/auth.rs".to_string(), "src/lib.rs".to_string()],
            )
            .expect("first hook close");
        assert!(first.saved_checkpoint_id.is_some());

        // 2. Identical hook Stop replay must be deduplicated
        let dup = sm
            .close_session_with_handoff_details(
                "sess-stop-guard",
                false,
                false,
                Some("实现认证中间件"),
                Some("hook:claude:stop"),
                Some("补充单测"),
                &["src/auth.rs".to_string(), "src/lib.rs".to_string()],
            )
            .expect("dup hook close");
        assert!(dup.saved_checkpoint_id.is_none());

        // 3. Explicit manual handoff_save (not hook:) then blocks later hook:stop from overwriting it
        let manual = sm
            .close_session_with_handoff_details(
                "sess-stop-guard",
                false,
                false,
                Some("人工精炼接力目标"),
                Some("claude-main"),
                Some("直接跑集成测试"),
                &["src/auth.rs".to_string()],
            )
            .expect("manual close");
        assert!(manual.saved_checkpoint_id.is_some());

        let after_manual_hook = sm
            .close_session_with_handoff_details(
                "sess-stop-guard",
                false,
                false,
                Some("hook 不应覆盖人工胶囊"),
                Some("hook:claude:stop"),
                None,
                &[],
            )
            .expect("post manual hook close");
        assert!(after_manual_hook.saved_checkpoint_id.is_none());

        let cps = storage
            .list_body_checkpoints(Some("active"), 10)
            .expect("list active checkpoints");
        let latest = cps
            .into_iter()
            .find(|c| c.session_id == "sess-stop-guard")
            .expect("latest active checkpoint");
        assert_eq!(latest.goal_summary, "人工精炼接力目标");
        assert_eq!(latest.active_files, vec!["src/auth.rs".to_string()]);
    }

    #[test]
    fn test_hook_auto_skips_empty_placeholder_and_collects_post_exec_files() {
        let temp = tempfile::tempdir().expect("tempdir");
        let storage = Arc::new(
            Storage::open(&temp.path().join("agent_body.db")).expect("open storage"),
        );
        let ws = temp.path().join("repo");
        std::fs::create_dir_all(&ws).expect("create ws");
        let ws_str = ws.to_string_lossy().to_string();
        let sm = SessionManager::new(storage.clone());

        // 1) 空会话的 hook:claude:stop 不应落盘空壳胶囊
        let empty_res = sm
            .close_session_with_handoff_details_in_workspace(
                "sess-empty-hook",
                false,
                false,
                Some("会话 sess-empty-hook 结束自动接力（cwd: /tmp）"),
                Some("hook:claude:stop"),
                Some("新会话启动时会自动注入该接力胶囊"),
                &[],
                Some(&ws_str),
            )
            .expect("close empty hook session");
        assert!(empty_res.saved_checkpoint_id.is_none());
        let empty_cps = storage
            .list_body_checkpoints(Some("active"), 10)
            .expect("list active checkpoints");
        assert!(
            empty_cps.iter().all(|c| c.session_id != "sess-empty-hook"),
            "empty hook-auto session should not persist a placeholder capsule"
        );

        // 2) 记录 hook_post_exec 文件审计后，hook:claude:stop 应自动聚合该文件并升级目标摘要
        let edited_file = ws.join("pool.py");
        std::fs::write(&edited_file, "def connect(): pass\n").expect("write pool.py");
        crate::audit::AuditLogger::record_best_effort(
            &storage,
            crate::audit::AuditEventInput::in_agent("hook", "hook_post_exec", "Write")
                .with_session("sess-with-edit")
                .with_target("file", edited_file.to_string_lossy().as_ref()),
        );

        let populated_res = sm
            .close_session_with_handoff_details_in_workspace(
                "sess-with-edit",
                false,
                false,
                Some("会话 sess-with-edit 结束自动接力（cwd: /tmp）"),
                Some("hook:claude:stop"),
                Some("新会话启动时会自动注入该接力胶囊"),
                &[],
                Some(&ws_str),
            )
            .expect("close populated hook session");
        assert!(populated_res.saved_checkpoint_id.is_some());

        let cps = storage
            .list_body_checkpoints(Some("active"), 10)
            .expect("list active checkpoints");
        let latest = cps
            .into_iter()
            .find(|c| c.session_id == "sess-with-edit")
            .expect("populated checkpoint should be persisted");
        assert!(
            latest.active_files.iter().any(|f| f.ends_with("pool.py")),
            "expected pool.py in active_files, got {:?}",
            latest.active_files
        );
        assert!(
            latest.goal_summary.contains("pool.py"),
            "expected upgraded goal_summary mentioning pool.py, got {}",
            latest.goal_summary
        );
    }

    #[test]
    fn test_is_agent_body_managed_path_filters_only_managed_artifacts() {
        assert!(SessionManager::is_agent_body_managed_path(
            ".agent-body/memory-digest.md"
        ));
        assert!(SessionManager::is_agent_body_managed_path(
            "./.claude/hooks/body_claude_bridge.py"
        ));
        assert!(SessionManager::is_agent_body_managed_path(
            "/tmp/repo/.claude/settings.local.json"
        ));
        assert!(SessionManager::is_agent_body_managed_path(
            ".gemini/config/hooks.json"
        ));
        assert!(SessionManager::is_agent_body_managed_path(".ripgreprc"));
        assert!(!SessionManager::is_agent_body_managed_path("src/main.rs"));
        assert!(!SessionManager::is_agent_body_managed_path("CLAUDE.md"));
        assert!(!SessionManager::is_agent_body_managed_path("README.md"));
    }

    #[test]
    fn test_stop_hook_ignores_unmodified_init_instruction_files() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let ws = tmp.path();
        let ws_str = ws.to_string_lossy().to_string();

        let (claude_tpl, _) = crate::hooks::client_gen::ClientHookGenerator::render_template(
            crate::hooks::client_gen::ClientType::Claude,
        );
        std::fs::write(
            ws.join("CLAUDE.md"),
            format!("<!-- agent-body:begin -->\n{}\n<!-- agent-body:end -->\n", claude_tpl.trim()),
        )
        .expect("write wrapped CLAUDE.md");
        assert!(SessionManager::is_unmodified_agent_body_instruction_file(
            Some(&ws_str),
            "CLAUDE.md"
        ));

        // 用户向 CLAUDE.md 追加自定义内容后，应被识别为用户变更而非纯模板
        std::fs::write(
            ws.join("CLAUDE.md"),
            format!(
                "<!-- agent-body:begin -->\n{}\n<!-- agent-body:end -->\n\n## Custom Rule\n",
                claude_tpl.trim()
            ),
        )
        .expect("write modified CLAUDE.md");
        assert!(!SessionManager::is_unmodified_agent_body_instruction_file(
            Some(&ws_str),
            "CLAUDE.md"
        ));
    }

    #[test]
    fn test_collect_hook_fallback_files_filters_noise_paths() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let ws = tmp.path();
        std::process::Command::new("git").arg("-C").arg(ws).arg("init").output().expect("git init");
        std::fs::create_dir_all(ws.join("node_modules/pkg")).unwrap();
        std::fs::create_dir_all(ws.join("target/debug")).unwrap();
        std::fs::write(ws.join("node_modules/pkg/index.js"), "x").unwrap();
        std::fs::write(ws.join("target/debug/bin"), "x").unwrap();
        std::fs::write(ws.join("main.rs"), "fn main() {}").unwrap();

        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        let sm = SessionManager::new(storage);
        let mut out = Vec::new();
        sm.collect_hook_fallback_files("sess-noise-filter", Some(&ws.to_string_lossy()), &mut out);
        assert!(out.contains(&"main.rs".to_string()), "out={out:?}");
        assert!(!out.iter().any(|p| p.contains("node_modules") || p.contains("target")), "out={out:?}");
    }

    #[test]
    fn test_stop_hook_ignores_tracked_instruction_file_with_only_managed_block_added() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let ws = tmp.path();
        let ws_str = ws.to_string_lossy().to_string();
        std::process::Command::new("git").args(["-C", &ws_str, "init"]).output().expect("git init");
        std::fs::write(ws.join("CLAUDE.md"), "# Team Rules\nAlways test.\n").unwrap();
        std::process::Command::new("git").args(["-C", &ws_str, "add", "CLAUDE.md"]).output().unwrap();
        std::process::Command::new("git")
            .args(["-C", &ws_str, "-c", "user.name=t", "-c", "user.email=t@t.com", "commit", "-m", "init"])
            .output()
            .unwrap();

        std::fs::write(
            ws.join("CLAUDE.md"),
            "# Team Rules\nAlways test.\n\n<!-- agent-body:begin -->\nmanaged\n<!-- agent-body:end -->\n",
        )
        .unwrap();
        assert!(SessionManager::is_unmodified_agent_body_instruction_file(
            Some(&ws_str),
            "CLAUDE.md"
        ));

        std::fs::write(
            ws.join("CLAUDE.md"),
            "# Team Rules\nAlways test.\nUser added line.\n\n<!-- agent-body:begin -->\nmanaged\n<!-- agent-body:end -->\n",
        )
        .unwrap();
        assert!(!SessionManager::is_unmodified_agent_body_instruction_file(
            Some(&ws_str),
            "CLAUDE.md"
        ));
    }

    #[test]
    fn test_p0_21_clean_session_temp_files_strictly_scoped_and_ignores_short_sid_and_cross_session() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = tmp.path();
        let own_file = dir.join("work_sess-alpha-1.log");
        let other_test = dir.join("test_other_session.log");
        let other_tmp = dir.join("tmp_concurrent_job.dat");
        std::fs::write(&own_file, "mine").unwrap();
        std::fs::write(&other_test, "other").unwrap();
        std::fs::write(&other_tmp, "other2").unwrap();

        // 1) 空或过短 session_id 不得删除任何文件
        let mut count = 0;
        let mut bytes = 0;
        let mut paths = Vec::new();
        SessionManager::clean_session_temp_files(dir, "", false, &mut count, &mut bytes, &mut paths);
        SessionManager::clean_session_temp_files(dir, "ab", false, &mut count, &mut bytes, &mut paths);
        assert_eq!(count, 0);
        assert!(own_file.exists() && other_test.exists() && other_tmp.exists());

        // 2) 合法 session_id 只删归属自己的文件，绝不删 test_* / tmp_* 跨会话文件
        SessionManager::clean_session_temp_files(
            dir,
            "sess-alpha-1",
            false,
            &mut count,
            &mut bytes,
            &mut paths,
        );
        assert_eq!(count, 1);
        assert!(!own_file.exists());
        assert!(other_test.exists(), "must not delete cross-session test_* file");
        assert!(other_tmp.exists(), "must not delete cross-session tmp_* file");
    }

    #[test]
    fn test_hook_auto_filters_managed_paths_before_cap_of_eight() {
        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        let sm = SessionManager::new(storage.clone());
        let mut extras: Vec<String> = (0..8)
            .map(|i| format!("/tmp/home/.agent-body/managed_{i}.db"))
            .collect();
        extras.push("/tmp/workspace/real_user_file.rs".to_string());
        let res = sm
            .close_session_with_handoff_details_in_workspace(
                "sess-filter-cap-01",
                false,
                false,
                Some("会话 sess-filter-cap-01 结束自动接力"),
                Some("hook:agy:session_end"),
                None,
                &extras,
                None,
            )
            .expect("close session");
        let cid = res.saved_checkpoint_id.expect("checkpoint saved");
        let cp = storage
            .list_body_checkpoints(None, 10)
            .expect("list cps")
            .into_iter()
            .find(|c| c.checkpoint_id == cid)
            .expect("exists");
        assert!(
            cp.active_files.iter().any(|p| p.ends_with("real_user_file.rs")),
            "managed paths must not evict real user file before cap: {:?}",
            cp.active_files
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_clean_session_temp_files_does_not_count_failed_remove() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().expect("tempdir");
        let ro_dir = tmp.path().join("readonly_dir");
        std::fs::create_dir(&ro_dir).expect("mkdir");
        let target = ro_dir.join("work_sess-ro-01.tmp");
        std::fs::write(&target, b"1234567890").expect("write");
        let mut perms = std::fs::metadata(&ro_dir).expect("meta").permissions();
        perms.set_mode(0o555);
        std::fs::set_permissions(&ro_dir, perms).expect("chmod 555");

        let mut count = 0;
        let mut bytes = 0;
        let mut paths = Vec::new();
        SessionManager::clean_session_temp_files(&ro_dir, "sess-ro-01", false, &mut count, &mut bytes, &mut paths);

        // 恢复目录权限以便 tempdir 正常清理
        let mut restore = std::fs::metadata(&ro_dir).expect("meta").permissions();
        restore.set_mode(0o755);
        std::fs::set_permissions(&ro_dir, restore).expect("chmod 755");

        // 若以 root 运行则会真实删除；非 root 下删除失败，统计必须为 0
        if target.exists() {
            assert_eq!(count, 0);
            assert_eq!(bytes, 0);
            assert!(paths.is_empty());
        } else {
            assert_eq!(count, 1);
            assert_eq!(bytes, 10);
        }
    }

    #[test]
    fn test_readonly_session_stop_does_not_inherit_other_session_hook_post_exec_files() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let ws = tmp.path();
        let ws_str = ws.to_string_lossy().to_string();
        std::process::Command::new("git").args(["-C", &ws_str, "init"]).output().expect("git init");
        let file_a = ws.join("a.rs");
        let file_legacy = ws.join("legacy.rs");
        std::fs::write(&file_a, "pub fn a() {}\n").unwrap();
        std::fs::write(&file_legacy, "pub fn legacy() {}\n").unwrap();
        std::process::Command::new("git").args(["-C", &ws_str, "add", "a.rs", "legacy.rs"]).output().unwrap();
        std::process::Command::new("git")
            .args(["-C", &ws_str, "-c", "user.name=t", "-c", "user.email=t@t.com", "commit", "-m", "init"])
            .output()
            .unwrap();

        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        crate::audit::AuditLogger::record_best_effort(
            &storage,
            crate::audit::AuditEventInput::in_agent("hook", "hook_post_exec", "write_file")
                .with_session("sess-agy-edit")
                .with_target("file", file_a.to_string_lossy().as_ref()),
        );
        crate::audit::AuditLogger::record_best_effort(
            &storage,
            crate::audit::AuditEventInput::in_agent("hook", "hook_post_exec", "write_file")
                .with_target("file", file_legacy.to_string_lossy().as_ref()),
        );

        let sm = SessionManager::new(storage.clone());
        let ro_res = sm
            .close_session_with_handoff_details_in_workspace(
                "sess-claude-ro",
                false,
                false,
                Some("只读核验任务"),
                Some("hook:claude:stop"),
                Some("核验完成"),
                &[],
                Some(&ws_str),
            )
            .expect("close readonly session");
        assert!(ro_res.saved_checkpoint_id.is_some());
        let cps = storage.list_body_checkpoints(Some("active"), 10).expect("list checkpoints");
        let ro_cp = cps.into_iter().find(|c| c.session_id == "sess-claude-ro").expect("ro cp");
        assert!(
            ro_cp.active_files.is_empty(),
            "readonly session must not inherit other session files: {:?}",
            ro_cp.active_files
        );

        let mut out_a = Vec::new();
        sm.collect_hook_fallback_files("sess-agy-edit", Some(&ws_str), &mut out_a);
        assert!(out_a.iter().any(|p| p.ends_with("a.rs")), "expected a.rs in {out_a:?}");
        assert!(!out_a.iter().any(|p| p.ends_with("legacy.rs")), "legacy.rs must not leak into {out_a:?}");
    }
}
