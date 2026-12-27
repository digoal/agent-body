use std::sync::Arc;
use crate::storage::{Storage, models::ChangeRecord};
use anyhow::Result;

pub struct ChangesEngine {
    storage: Arc<Storage>,
}

impl ChangesEngine {
    pub fn new(storage: Arc<Storage>) -> Self {
        Self { storage }
    }

    /// 查询自某个时间戳 (ISO 8601，如 "2026-11-15T12:00:00") 以来的所有变更（下推存储层，避免 >limit*2 漏行与跨时区字典序错排）
    pub fn get_changes_since(&self, since: Option<&str>, limit: usize) -> Result<Vec<ChangeRecord>> {
        match since.map(str::trim).filter(|s| !s.is_empty()) {
            Some(since_ts) => self.storage.list_changes_since(since_ts, limit),
            None => self.storage.list_changes(limit),
        }
    }

    /// 按来源会话查询变更记录（防止空会话/跨会话混入全局变更）
    pub fn get_changes_for_session(&self, session_id: &str, limit: usize) -> Result<Vec<ChangeRecord>> {
        self.storage.list_changes_by_session(session_id, limit)
    }

    /// 为 Agent 生成开工环境简报 (Markdown 格式)
    pub fn generate_summary_markdown(&self, since: Option<&str>, limit: usize) -> Result<String> {
        let changes = self.get_changes_since(since, limit)?;
        let header_note = if let Some(since_ts) = since {
            format!("> 统计起始点: `{}` | 变更记录数: `{}`\n\n", since_ts, changes.len())
        } else {
            format!("> 最近记录数: `{}`\n\n", changes.len())
        };
        Ok(Self::format_summary_markdown(&header_note, &changes))
    }

    /// 为特定会话生成隔离的环境变更简报 (Markdown 格式)
    pub fn generate_summary_markdown_for_session(
        &self,
        session_id: &str,
        limit: usize,
    ) -> Result<String> {
        let changes = self.get_changes_for_session(session_id, limit)?;
        let header_note = format!("> 会话 `{}` 变更记录数: `{}`\n\n", session_id, changes.len());
        Ok(Self::format_summary_markdown(&header_note, &changes))
    }

    fn format_summary_markdown(header_note: &str, changes: &[ChangeRecord]) -> String {
        let mut md = String::new();

        md.push_str("### 宿主环境变更回溯 (Changes Summary)\n\n");
        md.push_str(header_note);

        if changes.is_empty() {
            md.push_str("*(期间环境平稳，未检测到任何资产或服务变动)*\n");
            return md;
        }

        md.push_str("| 时间 | 类型 | 目标对象 | 来源 | 简要说明 |\n");
        md.push_str("|---|---|---|---|---|\n");

        for c in changes {
            let ts = c.created_at.as_deref().unwrap_or("-");
            let ctype = &c.change_type;
            let target = &c.target;
            let src = &c.source;
            let desc = c.description.as_deref().unwrap_or("-");
            md.push_str(&format!("| {} | `{}` | `{}` | `{}` | {} |\n", ts, ctype, target, src, desc));
        }

        md
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_changes_engine_summary() {
        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        let engine = ChangesEngine::new(storage.clone());

        storage.record_change(&ChangeRecord {
            id: None,
            change_type: "file_created".to_string(),
            target: "/root/new/work/demo.rs".to_string(),
            description: Some("新建演示文件".to_string()),
            details: serde_json::json!({}),
            source: "watcher".to_string(),
            source_session: Some("sess-demo".to_string()),
            created_at: Some("2026-11-15T14:00:00+08:00".to_string()),
        }).unwrap();

        let md = engine.generate_summary_markdown(None, 10).unwrap();
        assert!(md.contains("宿主环境变更回溯"));
        assert!(md.contains("/root/new/work/demo.rs"));
        assert!(md.contains("file_created"));

        assert_eq!(engine.get_changes_for_session("sess-demo", 10).unwrap().len(), 1);
        assert!(engine.get_changes_for_session("sess-other", 10).unwrap().is_empty());
    }

    #[test]
    fn test_changes_since_mixed_timezone_offsets_and_burst_over_double_limit() {
        fn verify_backend(storage: Arc<Storage>, label: &str) {
            let engine = ChangesEngine::new(storage.clone());
            let limit = 3usize;
            // 写入 > limit * 2 条更新记录，确保旧记录会被早期 list_changes(limit*2) 截断逻辑漏掉
            for i in 0..8usize {
                storage
                    .record_change(&ChangeRecord {
                        id: None,
                        change_type: "burst".to_string(),
                        target: format!("/tmp/burst_{}.rs", i),
                        description: None,
                        details: serde_json::json!({}),
                        source: "watcher".to_string(),
                        source_session: None,
                        created_at: Some(format!("2026-11-16T00:00:{:02}Z", i)),
                    })
                    .unwrap();
            }
            // 写入跨时区等价/临界点记录：
            // 2026-11-15T18:00:00+08:00 == 2026-11-15T10:00:00Z（应命中 since=10:00:00Z）
            // 2026-11-15T17:59:59+08:00 == 2026-11-15T09:59:59Z（不应命中 since=10:00:00Z）
            storage
                .record_change(&ChangeRecord {
                    id: None,
                    change_type: "tz_eq".to_string(),
                    target: "/tmp/tz_match.rs".to_string(),
                    description: None,
                    details: serde_json::json!({}),
                    source: "watcher".to_string(),
                    source_session: None,
                    created_at: Some("2026-11-15T18:00:00+08:00".to_string()),
                })
                .unwrap();
            storage
                .record_change(&ChangeRecord {
                    id: None,
                    change_type: "tz_before".to_string(),
                    target: "/tmp/tz_before.rs".to_string(),
                    description: None,
                    details: serde_json::json!({}),
                    source: "watcher".to_string(),
                    source_session: None,
                    created_at: Some("2026-11-15T17:59:59+08:00".to_string()),
                })
                .unwrap();

            let all_since = engine
                .get_changes_since(Some("2026-11-15T10:00:00Z"), 20)
                .unwrap();
            assert_eq!(all_since.len(), 9, "{label}: 应包含 8 条 burst + 1 条 tz_match");
            assert!(
                all_since.iter().any(|c| c.target == "/tmp/tz_match.rs"),
                "{label}: +08:00 等价于 Z 的记录应命中"
            );
            assert!(
                !all_since.iter().any(|c| c.target == "/tmp/tz_before.rs"),
                "{label}: 早 1 秒的 +08:00 记录不应命中"
            );
            // 校验真正按时间倒序排列（最新 burst_7 在前，tz_match 在最后）
            assert_eq!(all_since[0].target, "/tmp/burst_7.rs", "{label}: 首条应为最新记录");
            assert_eq!(
                all_since.last().map(|c| c.target.as_str()),
                Some("/tmp/tz_match.rs"),
                "{label}: 末条应为最早命中记录"
            );

            // limit 下推应精确返回最新 limit 条
            let top = engine
                .get_changes_since(Some("2026-11-15T10:00:00Z"), limit)
                .unwrap();
            assert_eq!(top.len(), limit, "{label}");
            assert_eq!(top[0].target, "/tmp/burst_7.rs", "{label}");
            assert_eq!(top[2].target, "/tmp/burst_5.rs", "{label}");
        }

        let sqlite = Arc::new(Storage::open_in_memory().expect("open sqlite in memory"));
        verify_backend(sqlite, "sqlite");

        let duck = Arc::new(Storage::new(Arc::new(
            crate::storage::duckdb_provider::DuckDbStorageProvider::open_in_memory()
                .expect("open duckdb in memory"),
        )));
        verify_backend(duck, "duckdb");
    }
}
