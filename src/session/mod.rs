use std::fs;
use std::sync::Arc;
use serde::{Deserialize, Serialize};
use anyhow::Result;
use crate::storage::{Storage, models::MemoryRecord};
use crate::changes::ChangesEngine;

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
            let tmp_dir = tmp_dir_buf.as_path();
            if tmp_dir.exists() && tmp_dir.is_dir() {
                if let Ok(entries) = fs::read_dir(tmp_dir) {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        if path.is_file() {
                            let file_name = path.file_name().unwrap_or_default().to_string_lossy();
                            // 匹配属于该 session 或测试遗留的临时文件
                            if file_name.contains(session_id) || file_name.starts_with("test_") || file_name.starts_with("tmp_") {
                                if let Ok(meta) = entry.metadata() {
                                    freed_bytes += meta.len();
                                }
                                cleaned_files_count += 1;
                                cleaned_paths.push(path.to_string_lossy().to_string());
                                if !dry_run {
                                    if let Err(e) = fs::remove_file(&path) {
                                        eprintln!("[Session][WARN] 清理临时文件失败 ({:?}): {}", path, e);
                                    }
                                }
                            }
                        }
                    }
                }
            }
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
            if !trimmed.is_empty() && !merged_active_files.iter().any(|existing| existing == trimmed) {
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

        let saved_checkpoint_id = if let Some(goal) = handoff_goal
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let mut skip_duplicate_or_richer = dry_run;
            if !dry_run && is_hook_auto {
                if let Some(existing) = self
                    .storage
                    .list_body_checkpoints(Some("active"), 50)
                    .ok()
                    .and_then(|cps| cps.into_iter().find(|c| c.session_id == session_id))
                {
                    let existing_is_manual = !existing.from_brain.starts_with("hook:");
                    let existing_has_rich_findings = existing.verified_facts.len() > 1
                        || !existing.open_blockers.is_empty();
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
                        let next_hint_trimmed = next_step_hint.unwrap_or("").trim();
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
                crate::body::ContinuityManager::save_capsule(
                    &self.storage,
                    crate::body::ContinuityInput {
                        from_brain: resolved_from_brain.to_string(),
                        session_id: session_id.to_string(),
                        goal_summary: goal.to_string(),
                        active_files: merged_active_files,
                        active_locks: vec![],
                        verified_facts: vec![format!("会话 {} 已完成归档结算", session_id)],
                        open_blockers: vec![],
                        next_step_hint: next_step_hint.unwrap_or("").trim().to_string(),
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

        Ok(SessionCloseResult {
            session_id: session_id.to_string(),
            cleaned_files_count,
            freed_bytes,
            cleaned_paths,
            changes_summary,
            saved_memory_id,
            is_dry_run: dry_run,
            saved_checkpoint_id,
        })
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
}
