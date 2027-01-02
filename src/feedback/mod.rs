use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use crate::audit::{AuditEventInput, AuditLogger};
use crate::memory::MemoryManager;
use crate::storage::models::AuditQueryFilter;
use crate::storage::Storage;

pub mod anti_entropy;
pub mod anti_entropy_ops;
pub mod evolution_collector;
pub mod feature_scorecard;
pub mod feature_scorecard_rules;
pub mod feature_scorecard_wave3;
pub mod feature_scorecard_wave4;
pub mod feature_scorecard_wave5;
pub mod feature_scorecard_wave6;
pub mod feature_scorecard_wave7;
pub mod gene_pack_scorecard;
pub mod issue_flywheel;
pub mod probes;
pub mod product_evolution;
pub mod product_evolution_moats;
pub mod product_evolution_ops;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeedbackItem {
    pub id: String,
    pub category: String,
    pub priority: String,
    pub title: String,
    pub status: String,
    pub summary: String,
}

pub struct FeedbackEngine;

impl FeedbackEngine {
    /// 仅当仓库或工作区规范路径下已真实存在 `user_feedback.md` 时返回路径（绝不在外部仓库 cwd 静默创建）
    pub fn find_existing_feedback_path() -> Option<PathBuf> {
        let cfg = crate::config::Config::load_effective_or_default();
        Self::find_existing_feedback_path_in(Path::new("."), &cfg)
    }

    fn find_existing_feedback_path_in(cwd: &Path, cfg: &crate::config::Config) -> Option<PathBuf> {
        let cwd_path = if cwd == Path::new(".") {
            PathBuf::from("user_feedback.md")
        } else {
            cwd.join("user_feedback.md")
        };
        if cwd_path.exists() {
            return Some(cwd_path);
        }
        for root in cfg.effective_workspace_roots() {
            let candidate = root.join("agent-body").join("user_feedback.md");
            if candidate.exists() {
                return Some(candidate);
            }
        }
        let base_candidate = cfg
            .effective_workspace_base()
            .join("work/agent-body/user_feedback.md");
        if base_candidate.exists() {
            return Some(base_candidate);
        }
        None
    }

    /// 定位当前工作区或宿主规范下的 user_feedback.md（找不到时回退至 `data_dir/feedback/user_feedback.md`，避免污染外部仓库 cwd）
    pub fn default_feedback_path() -> PathBuf {
        let cfg = crate::config::Config::load_effective_or_default();
        Self::find_existing_feedback_path_in(Path::new("."), &cfg)
            .unwrap_or_else(|| cfg.data_dir.join("feedback").join("user_feedback.md"))
    }

    /// 将反馈记录持久化到既有 `audit_events` / `kernel_event_log`（0 新表、0 新 SPI、不污染外部仓库）
    pub fn record_item_to_storage(
        storage: &Storage,
        category: &str,
        priority: &str,
        title: &str,
        evidence: &str,
        target: &str,
    ) -> Result<FeedbackItem> {
        let (cat_upper, prio, trimmed_title, status) =
            validate_feedback_fields(category, priority, title)?;
        let existing = Self::list_items_from_storage(storage, 1000)?;
        let next_num = existing
            .iter()
            .filter(|it| it.category == cat_upper)
            .filter_map(|it| it.id.split('-').nth(1)?.parse::<u32>().ok())
            .max()
            .unwrap_or(0)
            + 1;
        let id = format!("{}-{:02}", cat_upper, next_num);
        let evidence_text = if evidence.trim().is_empty() {
            "来自实时交互反馈"
        } else {
            evidence.trim()
        };
        let target_text = if target.trim().is_empty() {
            "待评估排期并纳入回归测试"
        } else {
            target.trim()
        };
        let item = FeedbackItem {
            id: id.clone(),
            category: cat_upper.clone(),
            priority: prio.clone(),
            title: trimmed_title.clone(),
            status: status.to_string(),
            summary: evidence_text.to_string(),
        };
        let delta = serde_json::json!({
            "id": item.id,
            "category": item.category,
            "priority": item.priority,
            "title": item.title,
            "status": item.status,
            "summary": item.summary,
            "evidence": evidence_text,
            "target": target_text,
        });
        AuditLogger::record(
            storage,
            AuditEventInput::in_agent("feedback", "feedback", "feedback_record")
                .with_target("feedback", &id)
                .with_outcome("success")
                .with_delta(delta),
        )?;
        Ok(item)
    }

    /// 从既有 `audit_events` 中读取结构化反馈条目（过滤 `category="feedback"`, `action="feedback_record"`, `source_channel="feedback"`）
    pub fn list_items_from_storage(storage: &Storage, limit: usize) -> Result<Vec<FeedbackItem>> {
        let rows = storage.query_audit_events(&AuditQueryFilter {
            category: Some("feedback".to_string()),
            action: Some("feedback_record".to_string()),
            limit,
            ..Default::default()
        })?;
        let mut items = Vec::new();
        for ev in rows.into_iter().rev() {
            if ev.source_channel != "feedback" {
                continue;
            }
            if let Ok(item) = serde_json::from_value::<FeedbackItem>(ev.before_after_delta) {
                items.push(item);
            }
        }
        Ok(items)
    }

    /// 解析 user_feedback.md 中的 PRO / CON / BENCH / REQ 条目
    pub fn list_items(path: &Path) -> Result<Vec<FeedbackItem>> {
        if !path.exists() {
            return Ok(Vec::new());
        }
        let content = fs::read_to_string(path)?;
        let mut items = Vec::new();
        let mut current: Option<FeedbackItem> = None;

        for line in content.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("### `") {
                if let Some(prev) = current.take() {
                    items.push(prev);
                }
                if let Some(end_id) = rest.find('`') {
                    let id = rest[..end_id].trim().to_string();
                    let after_id = rest[end_id + 1..].trim();
                    let category = id.split('-').next().unwrap_or("OTHER").to_string();
                    let (priority, title) = parse_priority_and_title(after_id);
                    current = Some(FeedbackItem {
                        id,
                        category,
                        priority,
                        title,
                        status: "📥 Open".to_string(),
                        summary: String::new(),
                    });
                }
            } else if let Some(ref mut item) = current {
                if trimmed.starts_with("- **状态**:") {
                    if let Some(s_start) = trimmed.find('`') {
                        if let Some(s_end) = trimmed[s_start + 1..].find('`') {
                            item.status = trimmed[s_start + 1..s_start + 1 + s_end].to_string();
                        }
                    }
                } else if !trimmed.is_empty()
                    && !trimmed.starts_with("---")
                    && item.summary.len() < 240
                {
                    if !item.summary.is_empty() {
                        item.summary.push(' ');
                    }
                    item.summary.push_str(trimmed.trim_start_matches("- "));
                }
            }
        }
        if let Some(last) = current.take() {
            items.push(last);
        }
        Ok(items)
    }

    /// 结构化追加一条新反馈到 user_feedback.md（自动分配递增编号）
    pub fn add_item(
        path: &Path,
        category: &str,
        priority: &str,
        title: &str,
        evidence: &str,
        target: &str,
    ) -> Result<FeedbackItem> {
        let (cat_upper, prio, trimmed_title, status) =
            validate_feedback_fields(category, priority, title)?;

        let existing = Self::list_items(path)?;
        let next_num = existing
            .iter()
            .filter(|it| it.category == cat_upper)
            .filter_map(|it| it.id.split('-').nth(1)?.parse::<u32>().ok())
            .max()
            .unwrap_or(0)
            + 1;
        let id = format!("{}-{:02}", cat_upper, next_num);
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();

        let block = format!(
            "\n### `{id}` `[{prio} · {cat_upper}]` {title}\n\
             - **状态**: `{status}` · **记录日期**: {today}\n\
             - **现象与复现证据**: {evidence}\n\
             - **预期目标与 Benchmark 联动**: {target}\n",
            id = id,
            prio = prio,
            cat_upper = cat_upper,
            title = trimmed_title,
            status = status,
            today = today,
            evidence = if evidence.trim().is_empty() {
                "来自实时交互反馈"
            } else {
                evidence.trim()
            },
            target = if target.trim().is_empty() {
                "待评估排期并纳入回归测试"
            } else {
                target.trim()
            },
        );

        let mut content = if path.exists() {
            fs::read_to_string(path)?
        } else {
            "# Agent Body — 实际使用反馈总账 (`user_feedback.md`)\n\n".to_string()
        };

        let marker = "## 七、第五部分：后续新增反馈标准模板";
        if let Some(pos) = content.find(marker) {
            content.insert_str(pos, &format!("{}\n---\n\n", block));
        } else {
            content.push_str(&block);
        }
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        fs::write(path, content)?;

        Ok(FeedbackItem {
            id,
            category: cat_upper,
            priority: prio,
            title: trimmed_title,
            status: status.to_string(),
            summary: evidence.trim().to_string(),
        })
    }

    /// 幂等去重追加反馈（用于自进化探针自动入账：相同未闭环标题或探针标签不重复刷屏）
    pub fn add_item_deduped(
        path: &Path,
        category: &str,
        priority: &str,
        title: &str,
        evidence: &str,
        target: &str,
    ) -> Result<(FeedbackItem, bool)> {
        let cat_upper = category.trim().to_uppercase();
        let trimmed_title = title.trim();
        let probe_prefix = extract_probe_prefix(trimmed_title);
        let existing = Self::list_items(path)?;
        if let Some(found) = existing.into_iter().find(|it| {
            !it.status.contains("Verified")
                && it.category == cat_upper
                && (it.title.eq_ignore_ascii_case(trimmed_title)
                    || (probe_prefix.is_some()
                        && extract_probe_prefix(&it.title) == probe_prefix))
        }) {
            return Ok((found, false));
        }
        let added = Self::add_item(path, category, priority, title, evidence, target)?;
        Ok((added, true))
    }

    /// 将 user_feedback.md 中已验证（✅ Verified）的条目沉淀入长期记忆库（去重幂等）
    pub fn sync_verified_to_memories(path: &Path, storage: &Storage) -> Result<usize> {
        let items = Self::list_items(path)?;
        let mm = MemoryManager::new(storage.clone());
        let existing_all = storage.list_all_active_memories(1000).unwrap_or_default();
        let mut added = 0usize;

        for item in items {
            if !item.status.contains("Verified") {
                continue;
            }
            let marker = format!("[feedback:{}]", item.id);
            if existing_all.iter().any(|m| m.content.contains(&marker)) {
                continue;
            }
            let content = format!(
                "{} {} ({}) - {}",
                marker,
                item.title,
                item.status,
                item.summary.chars().take(180).collect::<String>()
            );
            mm.add(
                "experience",
                &content,
                Some(&format!("使用反馈沉淀 {}", item.id)),
                Some("user_feedback.md"),
                vec!["feedback".to_string(), item.id.clone()],
            )?;
            added += 1;
        }
        Ok(added)
    }
}

fn validate_feedback_fields(
    category: &str,
    priority: &str,
    title: &str,
) -> Result<(String, String, String, &'static str)> {
    let cat_upper = category.trim().to_uppercase();
    if !matches!(cat_upper.as_str(), "PRO" | "CON" | "BENCH" | "REQ") {
        bail!(
            "不支持的反馈类别 '{}'（仅支持 PRO / CON / BENCH / REQ）",
            category
        );
    }
    let trimmed_title = title.trim().to_string();
    if trimmed_title.is_empty() {
        bail!("反馈标题不能为空");
    }
    let prio = if priority.trim().is_empty() {
        "P1".to_string()
    } else {
        priority.trim().to_string()
    };
    let status = if cat_upper == "PRO" {
        "✅ Verified"
    } else {
        "📥 Open"
    };
    Ok((cat_upper, prio, trimmed_title, status))
}

fn parse_priority_and_title(raw: &str) -> (String, String) {
    let trimmed = raw.trim();
    if let Some(after_bt) = trimmed.strip_prefix('`') {
        if let Some(end_bt) = after_bt.find('`') {
            let tag = after_bt[..end_bt].trim().to_string();
            let title = after_bt[end_bt + 1..].trim().to_string();
            return (tag, title);
        }
    }
    ("P1".to_string(), trimmed.to_string())
}

fn extract_probe_prefix(title: &str) -> Option<&str> {
    if title.starts_with("[Probe:") {
        if let Some(end) = title.find(']') {
            return Some(&title[..=end]);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_feedback_add_list_and_sync_memories() {
        let dir = tempfile::tempdir().expect("tempdir");
        let md = dir.path().join("user_feedback.md");
        fs::write(
            &md,
            "# 反馈总账\n\n### `PRO-01` `[P1]` 检索极快\n- **状态**: `✅ Verified`\n- **实测表现**: P50 < 300us\n\n## 七、第五部分：后续新增反馈标准模板\n",
        )
        .expect("write");

        let added = FeedbackEngine::add_item(
            &md,
            "CON",
            "P0",
            "冷启动慢",
            "W8 耗时 474ms",
            "优化到 < 10ms",
        )
        .expect("add CON");
        assert_eq!(added.id, "CON-01");

        let list = FeedbackEngine::list_items(&md).expect("list");
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, "PRO-01");
        assert_eq!(list[1].id, "CON-01");

        let storage = Storage::open_in_memory().expect("sqlite");
        let synced1 = FeedbackEngine::sync_verified_to_memories(&md, &storage).expect("sync 1");
        assert_eq!(synced1, 1);
        let synced2 = FeedbackEngine::sync_verified_to_memories(&md, &storage).expect("sync 2");
        assert_eq!(synced2, 0, "重复同步应幂等去重");
    }

    #[test]
    fn test_find_existing_feedback_path_none_in_empty_tempdir() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cfg = crate::config::Config {
            data_dir: dir.path().join("data"),
            workspace: crate::config::WorkspaceConfig {
                base_dir: dir.path().join("ws-base"),
                workspace_roots: vec![dir.path().join("ws-root")],
                ..Default::default()
            },
            ..Default::default()
        };

        let missing = FeedbackEngine::find_existing_feedback_path_in(dir.path(), &cfg);
        assert!(missing.is_none(), "空目录不应返回或创建 user_feedback.md");
        assert!(!dir.path().join("user_feedback.md").exists());

        let expected = dir.path().join("ws-root").join("agent-body").join("user_feedback.md");
        fs::create_dir_all(expected.parent().expect("parent")).expect("mkdir");
        fs::write(&expected, "# feedback\n").expect("write");
        assert_eq!(
            FeedbackEngine::find_existing_feedback_path_in(dir.path(), &cfg),
            Some(expected)
        );
    }

    #[test]
    fn test_record_and_list_items_from_storage_round_trip() {
        let storage = Storage::open_in_memory().expect("sqlite");
        let count_tables = || -> i64 {
            let sq = storage.sqlite_provider().expect("sqlite provider");
            let conn_arc = sq.conn();
            let conn = conn_arc.lock().expect("conn lock");
            conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table'",
                [],
                |r| r.get(0),
            )
            .expect("table count")
        };
        let tables_before = count_tables();

        assert!(FeedbackEngine::record_item_to_storage(&storage, "BAD", "P1", "t", "e", "x").is_err());
        assert!(FeedbackEngine::record_item_to_storage(&storage, "CON", "P1", "   ", "e", "x").is_err());

        let first = FeedbackEngine::record_item_to_storage(
            &storage,
            "CON",
            "P0",
            "外部仓库不应污染 cwd",
            "在空仓库执行反馈命令时曾回退到 ./user_feedback.md",
            "无文件时写入既有 audit_events",
        )
        .expect("record CON-01");
        assert_eq!(first.id, "CON-01");
        assert_eq!(first.status, "📥 Open");

        let second = FeedbackEngine::record_item_to_storage(
            &storage,
            "PRO",
            "P2",
            "DB 回退零新表",
            "复用 audit_events",
            "保持 schema 精简",
        )
        .expect("record PRO-01");
        assert_eq!(second.id, "PRO-01");
        assert_eq!(second.status, "✅ Verified");

        let items = FeedbackEngine::list_items_from_storage(&storage, 50).expect("list storage");
        assert_eq!(items.len(), 2);
        assert!(items.iter().any(|i| i.id == "CON-01" && i.title == "外部仓库不应污染 cwd"));
        assert!(items.iter().any(|i| i.id == "PRO-01" && i.priority == "P2"));
        assert_eq!(count_tables(), tables_before, "不得新增任何 SQLite 表");
    }

    #[test]
    fn test_add_item_appends_without_chinese_anchor() {
        let dir = tempfile::tempdir().expect("tempdir");
        let md = dir.path().join("nested").join("user_feedback.md");
        fs::create_dir_all(md.parent().expect("parent")).expect("mkdir");
        fs::write(&md, "# Feedback Ledger\n\nExisting notes.\n").expect("write");

        let added = FeedbackEngine::add_item(
            &md,
            "REQ",
            "P1",
            "Support English ledger",
            "No Chinese anchor present",
            "Append cleanly at EOF",
        )
        .expect("add REQ-01");
        assert_eq!(added.id, "REQ-01");

        let content = fs::read_to_string(&md).expect("read");
        assert!(content.starts_with("# Feedback Ledger\n\nExisting notes.\n"));
        assert!(content.contains("### `REQ-01` `[P1 · REQ]` Support English ledger"));

        let listed = FeedbackEngine::list_items(&md).expect("list");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, "REQ-01");
    }
}
