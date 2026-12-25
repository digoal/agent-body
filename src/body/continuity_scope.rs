//! 跨大脑接力胶囊工作区作用域、TTL 判定与跨区探查辅助

use anyhow::Result;
use chrono::Utc;

use crate::body::continuity::{
    ContinuityManager, OtherWorkspaceCapsuleHint, DEFAULT_AUTO_CAPSULE_TTL_DAYS,
};
use crate::storage::models::BodyCheckpointRecord;
use crate::storage::Storage;

impl ContinuityManager {
    /// 归一化工作区根路径，用于跨项目接力胶囊的严格作用域匹配
    pub fn normalize_workspace_root(raw: &str) -> Option<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let path = std::path::Path::new(trimmed);
        if path.exists() {
            if let Ok(canon) = std::fs::canonicalize(path) {
                let s = canon.to_string_lossy().replace('\\', "/");
                let stripped = s.trim_end_matches('/');
                return Some(if stripped.is_empty() {
                    "/".to_string()
                } else {
                    stripped.to_string()
                });
            }
        }
        let replaced = trimmed.replace('\\', "/");
        let is_abs = replaced.starts_with('/');
        let mut parts: Vec<&str> = Vec::new();
        for comp in replaced.split('/') {
            match comp {
                "" | "." => {}
                ".." => {
                    if matches!(parts.last(), Some(&last) if last != "..") {
                        parts.pop();
                    } else if !is_abs {
                        parts.push("..");
                    }
                }
                other => parts.push(other),
            }
        }
        if is_abs {
            Some(if parts.is_empty() {
                "/".to_string()
            } else {
                format!("/{}", parts.join("/"))
            })
        } else if parts.is_empty() {
            None
        } else {
            Some(parts.join("/"))
        }
    }

    fn path_is_within(child: &str, parent: &str) -> bool {
        if child == parent {
            return true;
        }
        if parent == "/" {
            return child.starts_with('/');
        }
        child.starts_with(&format!("{}/", parent.trim_end_matches('/')))
    }

    fn has_client_workspace_marker(dir: &std::path::Path) -> bool {
        [
            ".claude/settings.json",
            ".cursor/hooks.json",
            ".codex",
            ".hermes",
            ".gemini/config/hooks.json",
        ]
        .iter()
        .any(|rel| dir.join(rel).exists())
    }

    fn is_user_home_boundary(dir: &std::path::Path) -> bool {
        if dir == std::path::Path::new("/root") {
            return true;
        }
        matches!(
            dir.parent().and_then(|p| p.to_str()),
            Some("/home") | Some("/Users")
        )
    }

    /// 向上追溯工作区根目录（#30）：
    /// 1. 若 env `CLAUDE_PROJECT_DIR` 存在且 `cwd` 等于或位于其子树下，返回规范化后的 `CLAUDE_PROJECT_DIR`；
    /// 2. 向上查找最近的 `.git`（兼容 worktree 与子模块，在 `$HOME`、用户主目录边界与 `/` 前止步）；
    /// 3. 若不在 git 仓库中，向上查找最近的客户端宿主锚点（`.claude/settings.json` 等，同样止步于 `$HOME` 与用户主目录边界）；
    /// 4. 回退为规范化后的 `cwd` 本身。
    pub fn resolve_workspace_root(raw_cwd: &str) -> Option<String> {
        let env_proj = std::env::var("CLAUDE_PROJECT_DIR").ok();
        let home_env = std::env::var("HOME").ok();
        Self::resolve_workspace_root_with_env(raw_cwd, env_proj.as_deref(), home_env.as_deref())
    }

    pub(crate) fn resolve_workspace_root_with_env(
        raw_cwd: &str,
        env_project_dir: Option<&str>,
        home_dir: Option<&str>,
    ) -> Option<String> {
        let norm_cwd = Self::normalize_workspace_root(raw_cwd)?;
        let home_norm = home_dir.and_then(Self::normalize_workspace_root);

        if let Some(proj_raw) = env_project_dir {
            if !proj_raw.trim().is_empty() && std::path::Path::new(proj_raw.trim()).exists() {
                if let Some(proj_norm) = Self::normalize_workspace_root(proj_raw) {
                    if Self::path_is_within(&norm_cwd, &proj_norm) {
                        return Some(proj_norm);
                    }
                }
            }
        }

        let cwd_path = std::path::Path::new(&norm_cwd);
        for ancestor in cwd_path.ancestors() {
            let anc_str = ancestor.to_string_lossy();
            if ancestor == std::path::Path::new("/") {
                break;
            }
            if home_norm.as_deref() == Some(anc_str.as_ref())
                || Self::is_user_home_boundary(ancestor)
            {
                break;
            }
            if ancestor.join(".git").exists() {
                return Self::normalize_workspace_root(&anc_str);
            }
        }

        for ancestor in cwd_path.ancestors() {
            let anc_str = ancestor.to_string_lossy();
            if ancestor == std::path::Path::new("/") {
                break;
            }
            if home_norm.as_deref() == Some(anc_str.as_ref())
                || Self::is_user_home_boundary(ancestor)
            {
                break;
            }
            if Self::has_client_workspace_marker(ancestor) {
                return Self::normalize_workspace_root(&anc_str);
            }
        }

        Some(norm_cwd)
    }

    /// 默认当前进程的工作区根目录
    pub fn default_workspace_root() -> Option<String> {
        std::env::current_dir()
            .ok()
            .and_then(|p| Self::resolve_workspace_root(&p.to_string_lossy()))
    }

    /// 严格判断胶囊工作区是否与当前会话 `cwd` 匹配（先解析至工作区根目录，再比较；未知绝不跨项目匹配）
    pub fn workspace_roots_match(capsule_ws: Option<&str>, current_cwd: &str) -> bool {
        let Some(cur) = Self::resolve_workspace_root(current_cwd) else {
            return false;
        };
        let Some(cap) = capsule_ws.and_then(Self::resolve_workspace_root) else {
            return false;
        };
        cap == cur
    }

    /// 自动接力胶囊 TTL（天），默认 7 天
    pub fn auto_capsule_ttl_days() -> i64 {
        std::env::var("AGENT_BODY_CAPSULE_TTL_DAYS")
            .ok()
            .and_then(|v| v.trim().parse::<i64>().ok())
            .filter(|&d| d > 0)
            .unwrap_or(DEFAULT_AUTO_CAPSULE_TTL_DAYS)
    }

    /// 判断是否为 hook 自动生成的接力胶囊
    pub fn is_auto_capsule(cp: &BodyCheckpointRecord) -> bool {
        cp.checkpoint_id.starts_with("cp-auto-") || cp.from_brain.starts_with("hook:")
    }

    /// 判断自动接力胶囊是否已超 TTL（手动 `handoff_save` 胶囊不受 TTL 自动淘汰）
    pub fn is_capsule_expired(
        cp: &BodyCheckpointRecord,
        now: chrono::DateTime<Utc>,
        ttl_days: i64,
    ) -> bool {
        if !Self::is_auto_capsule(cp) {
            return false;
        }
        let Ok(dt) = chrono::DateTime::parse_from_rfc3339(&cp.created_at) else {
            return false;
        };
        let age = now.signed_duration_since(dt.with_timezone(&Utc));
        age > chrono::Duration::days(ttl_days.max(1))
    }

    /// 格式化胶囊创建时间 + 相对时间
    pub fn format_capsule_timestamp(created_at: &str, now: chrono::DateTime<Utc>) -> String {
        let Ok(dt) = chrono::DateTime::parse_from_rfc3339(created_at) else {
            return created_at.to_string();
        };
        let utc = dt.with_timezone(&Utc);
        let local = dt.with_timezone(&chrono::Local);
        let secs = now.signed_duration_since(utc).num_seconds().max(0);
        let rel = if secs < 60 {
            "刚刚".to_string()
        } else if secs < 3600 {
            format!("{}m前", secs / 60)
        } else if secs < 48 * 3600 {
            format!("{}h前", secs / 3600)
        } else {
            format!("{}d前", secs / 86400)
        };
        format!("{} ({})", local.format("%Y-%m-%d %H:%M %:z"), rel)
    }

    /// SQL 下推优先按工作区查询最新胶囊，若无命中则兜底兼容历史未归一化行
    pub fn find_latest_for_workspace(
        storage: &Storage,
        body_id: &str,
        workspace_root: &str,
        status: &str,
    ) -> Result<Option<BodyCheckpointRecord>> {
        let Some(norm_ws) = Self::resolve_workspace_root(workspace_root) else {
            return Ok(None);
        };
        if let Some(cp) = storage.get_latest_body_checkpoint_for_workspace(body_id, &norm_ws, status)? {
            return Ok(Some(cp));
        }
        if !body_id.is_empty() {
            if let Some(cp) = storage.get_latest_body_checkpoint_for_workspace("", &norm_ws, status)? {
                return Ok(Some(cp));
            }
        }
        let cps = storage.list_body_checkpoints(Some(status), 100)?;
        let matched_ws: Vec<BodyCheckpointRecord> = cps
            .into_iter()
            .filter(|cp| Self::workspace_roots_match(cp.workspace_root.as_deref(), &norm_ws))
            .collect();
        if let Some(preferred) = matched_ws
            .iter()
            .find(|cp| body_id.is_empty() || cp.body_id.is_empty() || cp.body_id == body_id)
        {
            return Ok(Some(preferred.clone()));
        }
        Ok(matched_ws.into_iter().next())
    }

    /// 查找工作区最新且未超过自动胶囊 TTL 的胶囊（若最新自动胶囊已过期，继续扫描更早的未过期或手动胶囊）
    pub fn find_latest_non_expired_for_workspace(
        storage: &Storage,
        body_id: &str,
        workspace_root: &str,
        status: &str,
        ttl_days: i64,
        now: chrono::DateTime<Utc>,
    ) -> Result<Option<BodyCheckpointRecord>> {
        let Some(norm_ws) = Self::resolve_workspace_root(workspace_root) else {
            return Ok(None);
        };
        if let Some(cp) = Self::find_latest_for_workspace(storage, body_id, &norm_ws, status)? {
            if !Self::is_capsule_expired(&cp, now, ttl_days) {
                return Ok(Some(cp));
            }
        }
        let cps = storage.list_body_checkpoints(Some(status), 100)?;
        let matched_ws: Vec<BodyCheckpointRecord> = cps
            .into_iter()
            .filter(|cp| {
                Self::workspace_roots_match(cp.workspace_root.as_deref(), &norm_ws)
                    && !Self::is_capsule_expired(cp, now, ttl_days)
            })
            .collect();
        if let Some(preferred) = matched_ws
            .iter()
            .find(|cp| body_id.is_empty() || cp.body_id.is_empty() || cp.body_id == body_id)
        {
            return Ok(Some(preferred.clone()));
        }
        Ok(matched_ws.into_iter().next())
    }

    /// 检测工作区内是否存在因超过 TTL 而被跳过的活跃自动胶囊（用于 miss payload 归因）
    pub fn find_latest_expired_auto_in_workspace(
        storage: &Storage,
        body_id: &str,
        workspace_root: Option<&str>,
        ttl_days: i64,
        now: chrono::DateTime<Utc>,
    ) -> Result<Option<BodyCheckpointRecord>> {
        let norm_ws = workspace_root
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(Self::resolve_workspace_root);
        let cps = storage.list_body_checkpoints(Some("active"), 100)?;
        let expired: Vec<BodyCheckpointRecord> = cps
            .into_iter()
            .filter(|cp| {
                Self::is_capsule_expired(cp, now, ttl_days)
                    && match norm_ws.as_deref() {
                        Some(ws) => Self::workspace_roots_match(cp.workspace_root.as_deref(), ws),
                        None => true,
                    }
            })
            .collect();
        if let Some(preferred) = expired
            .iter()
            .find(|cp| body_id.is_empty() || cp.body_id.is_empty() || cp.body_id == body_id)
        {
            return Ok(Some(preferred.clone()));
        }
        Ok(expired.into_iter().next())
    }

    /// 检测其他工作区是否存在未消费且未过期的活跃胶囊（用于 #28 / #38 明确提示而非跨区误消费或误报过期自动胶囊）
    pub fn inspect_other_workspace_active_hint(
        storage: &Storage,
        current_ws: &str,
    ) -> Result<Option<OtherWorkspaceCapsuleHint>> {
        let now = Utc::now();
        let ttl_days = Self::auto_capsule_ttl_days();
        let cps = storage.list_body_checkpoints(Some("active"), 50)?;
        let found = cps.into_iter().find_map(|cp| {
            if Self::is_capsule_expired(&cp, now, ttl_days) {
                return None;
            }
            let ws = cp.workspace_root.as_deref().map(str::trim).filter(|s| !s.is_empty())?;
            if Self::workspace_roots_match(Some(ws), current_ws) {
                None
            } else {
                Some(OtherWorkspaceCapsuleHint {
                    checkpoint_id: cp.checkpoint_id,
                    workspace_root: ws.to_string(),
                    created_at: cp.created_at,
                })
            }
        });
        Ok(found)
    }
}
