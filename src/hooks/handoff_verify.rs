//! 自动交接胶囊 Git 物理状态核销（零 Schema / 零 SPI，`<5ms` 只读校验）
//!
//! - 在 `hook:*` 自动交接胶囊保存时，将 `git_head:<sha7>` / `git_dirty:<n>` 写入 `verified_facts`。
//! - 在 `SessionStart` 注入前，仅对自动胶囊 (`cp-auto-*` 或 `from_brain = hook:*`) 核验物理仓库状态：
//!   若提交已推进且相关文件/工作区已干净，则降级为 1 行 `likely_completed` 历史提示，不占活跃目标配额。

use std::path::Path;
use std::process::{Command, Stdio};

use chrono::DateTime;

use crate::hooks::telemetry_sink::record_feature_event_best_effort;
use crate::storage::models::BodyCheckpointRecord;

pub(crate) const GIT_HEAD_FACT_PREFIX: &str = "git_head:";
pub(crate) const GIT_DIRTY_FACT_PREFIX: &str = "git_dirty:";

/// 自动接力胶囊的 Git 物理核销结果
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AutoCapsuleGitVerdict {
    Active,
    LikelyCompleted {
        current_head: String,
        reason: String,
    },
}

/// 在自动胶囊落盘时采集轻量只读 Git 锚点（非 Git 仓库或失败时静默返回空 Vec）
pub(crate) fn capture_git_anchor(workspace_root: Option<&str>) -> Vec<String> {
    let Some(ws) = workspace_root.map(str::trim).filter(|s| !s.is_empty()) else {
        return Vec::new();
    };
    if !is_inside_git_repo(ws) {
        return Vec::new();
    }
    let Some(head) = run_git_readonly(ws, &["rev-parse", "--short", "HEAD"]) else {
        return Vec::new();
    };
    let head = head.trim();
    if head.is_empty() {
        return Vec::new();
    }
    let dirty_count = run_git_readonly(ws, &["status", "--porcelain"])
        .map(|out| out.lines().filter(|l| !l.trim().is_empty()).count())
        .unwrap_or(0);
    vec![
        format!("{GIT_HEAD_FACT_PREFIX}{head}"),
        format!("{GIT_DIRTY_FACT_PREFIX}{dirty_count}"),
    ]
}

/// 在 SessionStart 注入前对自动胶囊做只读 Git 完成度核验
pub(crate) fn verify_auto_capsule_git_state(
    cp: &BodyCheckpointRecord,
    workspace_root: Option<&str>,
) -> AutoCapsuleGitVerdict {
    let is_auto =
        cp.checkpoint_id.starts_with("cp-auto-") || cp.from_brain.starts_with("hook:");
    if !is_auto {
        return AutoCapsuleGitVerdict::Active;
    }

    let ws_candidate = workspace_root
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            cp.workspace_root
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        });
    let Some(ws) = ws_candidate else {
        return AutoCapsuleGitVerdict::Active;
    };
    if !is_inside_git_repo(ws) {
        return AutoCapsuleGitVerdict::Active;
    }

    let Some(current_head_raw) = run_git_readonly(ws, &["rev-parse", "--short", "HEAD"]) else {
        return AutoCapsuleGitVerdict::Active;
    };
    let current_head = current_head_raw.trim().to_string();
    if current_head.is_empty() {
        return AutoCapsuleGitVerdict::Active;
    }

    let Some(status_out) = run_git_readonly(ws, &["status", "--porcelain"]) else {
        return AutoCapsuleGitVerdict::Active;
    };
    let dirty_paths: Vec<String> = status_out
        .lines()
        .filter_map(parse_porcelain_path)
        .collect();

    let active_file_still_dirty = !cp.active_files.is_empty()
        && cp.active_files.iter().any(|af| {
            let af_norm = af.trim().trim_start_matches("./");
            dirty_paths.iter().any(|dp| {
                let dp_norm = dp.trim().trim_start_matches("./");
                af_norm == dp_norm
                    || af_norm.ends_with(&format!("/{dp_norm}"))
                    || dp_norm.ends_with(&format!("/{af_norm}"))
            })
        });
    if active_file_still_dirty {
        return AutoCapsuleGitVerdict::Active;
    }

    // 规则 A：带 `git_head:<old>` 锚点且 HEAD 已推进，工作区干净或胶囊活跃文件全部干净
    if let Some(recorded_head) = cp
        .verified_facts
        .iter()
        .find_map(|f| f.trim().strip_prefix(GIT_HEAD_FACT_PREFIX))
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if recorded_head != current_head && (dirty_paths.is_empty() || !cp.active_files.is_empty()) {
            let reason = format!("HEAD 已自 `{recorded_head}` 推进至 `{current_head}`");
            record_feature_event_best_effort(
                "handoff_verify",
                "hooks",
                "session_start",
                "git_verify",
                "likely_completed",
                &format!("cp={};head={current_head}", cp.checkpoint_id),
            );
            return AutoCapsuleGitVerdict::LikelyCompleted {
                current_head: current_head.clone(),
                reason,
            };
        }
        record_feature_event_best_effort(
            "handoff_verify",
            "hooks",
            "session_start",
            "git_verify",
            "active",
            &format!("cp={};head={current_head}", cp.checkpoint_id),
        );
        return AutoCapsuleGitVerdict::Active;
    }

    // 规则 B：兼容存量无锚点自动胶囊 — 存在 active_files、工作区完全干净且最新 commit 不早于胶囊创建时间
    if !cp.active_files.is_empty() && dirty_paths.is_empty() {
        let cp_epoch = DateTime::parse_from_rfc3339(&cp.created_at)
            .map(|dt| dt.timestamp())
            .ok();
        let head_epoch = run_git_readonly(ws, &["log", "-1", "--format=%ct"])
            .and_then(|s| s.trim().parse::<i64>().ok());
        if let (Some(c_ts), Some(h_ts)) = (cp_epoch, head_epoch) {
            if h_ts >= c_ts {
                let reason = format!("工作区已干净且最新提交 `{current_head}` 覆盖胶囊时间");
                record_feature_event_best_effort(
                    "handoff_verify",
                    "hooks",
                    "session_start",
                    "git_verify",
                    "likely_completed",
                    &format!("cp={};legacy=true;head={current_head}", cp.checkpoint_id),
                );
                return AutoCapsuleGitVerdict::LikelyCompleted {
                    current_head: current_head.clone(),
                    reason,
                };
            }
        }
    }

    record_feature_event_best_effort(
        "handoff_verify",
        "hooks",
        "session_start",
        "git_verify",
        "active",
        &format!("cp={};head={current_head}", cp.checkpoint_id),
    );
    AutoCapsuleGitVerdict::Active
}

fn is_inside_git_repo(ws: &str) -> bool {
    let mut cur = Some(Path::new(ws));
    while let Some(dir) = cur {
        if dir.join(".git").exists() {
            return true;
        }
        cur = dir.parent();
    }
    false
}

fn run_git_readonly(ws: &str, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(ws)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

fn parse_porcelain_path(line: &str) -> Option<String> {
    if line.len() < 4 {
        return None;
    }
    let rest = line[3..].trim();
    if rest.is_empty() {
        return None;
    }
    // 重命名格式 `old -> new` 取目标路径
    let path = rest.rsplit(" -> ").next().unwrap_or(rest).trim();
    let unquoted = path.trim_matches('"');
    (!unquoted.is_empty()).then(|| unquoted.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn git(dir: &Path, args: &[&str]) {
        let st = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("run git");
        assert!(st.success(), "git {:?} failed", args);
    }

    fn init_repo() -> TempDir {
        let tmp = TempDir::new().expect("tempdir");
        git(tmp.path(), &["init", "-b", "main"]);
        git(tmp.path(), &["config", "user.email", "test@example.com"]);
        git(tmp.path(), &["config", "user.name", "Test"]);
        fs::write(tmp.path().join("README.md"), "init\n").expect("write");
        git(tmp.path(), &["add", "."]);
        git(tmp.path(), &["commit", "-m", "init"]);
        tmp
    }

    fn sample_cp(id: &str, from_brain: &str, ws: &str, facts: Vec<String>, created_at: &str) -> BodyCheckpointRecord {
        BodyCheckpointRecord {
            checkpoint_id: id.to_string(),
            body_id: "body-1".to_string(),
            from_brain: from_brain.to_string(),
            session_id: "sess-1".to_string(),
            goal_summary: "完成功能改造".to_string(),
            active_files: vec!["src/main.rs".to_string()],
            active_locks: vec![],
            verified_facts: facts,
            open_blockers: vec![],
            next_step_hint: "继续测试".to_string(),
            token_budget: 300,
            status: "active".to_string(),
            resumed_by_brain: None,
            resumed_at: None,
            workspace_root: Some(ws.to_string()),
            tx_epoch: 0,
            evidence_sha256: "deadbeef".to_string(),
            fast_weight_snapshot_id: None,
            fast_weight_base_model: None,
            created_at: created_at.to_string(),
        }
    }

    #[test]
    fn test_git_anchor_and_dirty_repo_stays_active() {
        let repo = init_repo();
        let ws = repo.path().to_string_lossy().to_string();
        let anchors = capture_git_anchor(Some(&ws));
        assert_eq!(anchors.len(), 2);
        assert!(anchors[0].starts_with(GIT_HEAD_FACT_PREFIX));
        assert_eq!(anchors[1], "git_dirty:0");

        fs::create_dir_all(repo.path().join("src")).expect("mkdir");
        fs::write(repo.path().join("src/main.rs"), "fn main() {}\n").expect("write");
        let cp = sample_cp(
            "cp-auto-1",
            "hook:agy:stop",
            &ws,
            anchors,
            "2026-01-01T00:00:00Z",
        );
        assert_eq!(
            verify_auto_capsule_git_state(&cp, Some(&ws)),
            AutoCapsuleGitVerdict::Active
        );
    }

    #[test]
    fn test_committed_auto_capsule_downgrades_with_and_without_anchor() {
        let repo = init_repo();
        let ws = repo.path().to_string_lossy().to_string();
        let old_anchors = capture_git_anchor(Some(&ws));
        fs::create_dir_all(repo.path().join("src")).expect("mkdir");
        fs::write(repo.path().join("src/main.rs"), "fn main() {}\n").expect("write");
        git(repo.path(), &["add", "."]);
        git(repo.path(), &["commit", "-m", "done"]);

        let cp_anchored = sample_cp(
            "cp-auto-2",
            "hook:agy:stop",
            &ws,
            old_anchors,
            "2099-01-01T00:00:00Z",
        );
        assert!(matches!(
            verify_auto_capsule_git_state(&cp_anchored, Some(&ws)),
            AutoCapsuleGitVerdict::LikelyCompleted { .. }
        ));

        // Legacy auto capsule without git_head anchor
        let cp_legacy = sample_cp(
            "cp-auto-3",
            "hook:claude:stop",
            &ws,
            vec!["会话 sess-1 已完成归档结算".to_string()],
            "2020-01-01T00:00:00Z",
        );
        assert!(matches!(
            verify_auto_capsule_git_state(&cp_legacy, Some(&ws)),
            AutoCapsuleGitVerdict::LikelyCompleted { .. }
        ));
    }

    #[test]
    fn test_manual_capsule_always_stays_active() {
        let repo = init_repo();
        let ws = repo.path().to_string_lossy().to_string();
        let cp_manual = sample_cp(
            "cp-manual-1",
            "claude",
            &ws,
            vec![],
            "2020-01-01T00:00:00Z",
        );
        assert_eq!(
            verify_auto_capsule_git_state(&cp_manual, Some(&ws)),
            AutoCapsuleGitVerdict::Active
        );
    }
}
