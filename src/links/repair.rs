use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use serde::{Deserialize, Serialize};
use anyhow::Result;
use crate::storage::Storage;
use crate::links::audit::{LinkAuditor, LinkAuditIssue};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinkRepairSuggestion {
    pub source_file: String,
    pub missing_target: String,
    pub line_number: Option<i32>,
    pub original_snippet: Option<String>,
    pub candidate_target: String,
    pub similarity: f64,
    pub confidence: String, // "HIGH" | "MEDIUM" | "LOW"
    pub patch_diff: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub apply_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinkRepairReport {
    pub total_missing: usize,
    pub reparable_count: usize,
    pub applied_count: usize,
    pub suggestions: Vec<LinkRepairSuggestion>,
}

pub struct LinkRepairer {
    storage: Arc<Storage>,
    auditor: LinkAuditor,
}

static ATOMIC_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn write_file_atomic(path: &Path, content: &str) -> std::io::Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let orig_perms = fs::metadata(path).ok().map(|m| m.permissions());
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("link_repair");
    let seq = ATOMIC_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(
        ".{file_name}.agent-body-tmp-{}-{seq}",
        std::process::id()
    ));
    let mut tmp = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp_path)?;
    if let Err(err) = tmp.write_all(content.as_bytes()).and_then(|()| tmp.flush()) {
        drop(tmp);
        if let Err(rm_err) = fs::remove_file(&tmp_path) {
            eprintln!("[Links][WARN] 清理临时文件失败 ({}): {}", tmp_path.display(), rm_err);
        }
        return Err(err);
    }
    drop(tmp);
    if let Some(perms) = orig_perms {
        if let Err(perm_err) = fs::set_permissions(&tmp_path, perms) {
            eprintln!("[Links][WARN] 同步临时文件权限失败 ({}): {}", tmp_path.display(), perm_err);
        }
    }
    if let Err(err) = fs::rename(&tmp_path, path) {
        if let Err(rm_err) = fs::remove_file(&tmp_path) {
            eprintln!("[Links][WARN] 清理临时文件失败 ({}): {}", tmp_path.display(), rm_err);
        }
        return Err(err);
    }
    Ok(())
}

impl LinkRepairer {
    pub fn new(storage: Arc<Storage>) -> Self {
        let auditor = LinkAuditor::new(storage.clone());
        Self { storage, auditor }
    }

    /// 计算两个字符串的 Levenshtein 相似度 (0.0 ~ 1.0)
    pub fn levenshtein_similarity(s1: &str, s2: &str) -> f64 {
        if s1 == s2 {
            return 1.0;
        }
        let len1 = s1.chars().count();
        let len2 = s2.chars().count();
        if len1 == 0 || len2 == 0 {
            return 0.0;
        }

        let mut matrix = vec![vec![0usize; len2 + 1]; len1 + 1];
        for (i, row) in matrix.iter_mut().enumerate() {
            row[0] = i;
        }
        for (j, cell) in matrix[0].iter_mut().enumerate() {
            *cell = j;
        }

        let s1_chars: Vec<char> = s1.chars().collect();
        let s2_chars: Vec<char> = s2.chars().collect();

        for i in 1..=len1 {
            for j in 1..=len2 {
                let cost = if s1_chars[i - 1] == s2_chars[j - 1] { 0 } else { 1 };
                matrix[i][j] = (matrix[i - 1][j] + 1)
                    .min(matrix[i][j - 1] + 1)
                    .min(matrix[i - 1][j - 1] + cost);
            }
        }

        let dist = matrix[len1][len2];
        let max_len = len1.max(len2);
        1.0 - (dist as f64 / max_len as f64)
    }

    fn is_same_path(a: &str, b: &str) -> bool {
        let a_trim = a.trim();
        let b_trim = b.trim();
        if a_trim == b_trim {
            return true;
        }
        if let (Ok(ca), Ok(cb)) = (fs::canonicalize(a_trim), fs::canonicalize(b_trim)) {
            return ca == cb;
        }
        false
    }

    /// 在已知有效资产库中寻找最匹配的替代候选（严格排除源文件自身，避免自指环）
    pub fn find_best_candidate(
        &self,
        source_file: &str,
        missing_target: &str,
    ) -> Option<(String, f64, String)> {
        let missing_path = Path::new(missing_target);
        let missing_filename = missing_path.file_name()?.to_str()?;

        // 从资产库获取现有资产
        let assets = self.storage.list_assets(2000).ok()?;
        let mut best_match: Option<(String, f64, String)> = None;

        for asset in assets {
            // 严禁把引用源文件自身作为断链修复候选（避免 a.py -> a.py 自指环）
            if Self::is_same_path(&asset.path, source_file) {
                continue;
            }
            // 候选资产在磁盘上必须真实存在
            if !Path::new(&asset.path).exists() {
                continue;
            }

            let candidate_path = Path::new(&asset.path);
            let candidate_filename = match candidate_path.file_name().and_then(|f| f.to_str()) {
                Some(f) => f,
                None => continue,
            };

            // 策略 1: 同名文件迁移（文件名完全相同，只是目录移动）
            if candidate_filename == missing_filename && !Self::is_same_path(&asset.path, missing_target) {
                return Some((asset.path, 1.0, "HIGH".to_string()));
            }

            // 策略 2: 文件名相似度（小幅度重命名或中划线规范化）
            let sim = Self::levenshtein_similarity(missing_filename, candidate_filename);
            if sim >= 0.70 {
                let confidence = if sim >= 0.88 {
                    "HIGH".to_string()
                } else {
                    "MEDIUM".to_string()
                };

                if let Some((_, best_sim, _)) = &best_match {
                    if sim > *best_sim {
                        best_match = Some((asset.path, sim, confidence));
                    }
                } else {
                    best_match = Some((asset.path, sim, confidence));
                }
            }
        }

        best_match
    }

    /// 判断路径是否允许自动断链改写：禁止符号链接、L3 受保护目录、关键系统路径及凭据文件
    fn is_safe_repair_path(path_str: &str, must_be_regular_file: bool) -> bool {
        let norm = crate::hooks::shell_guard::normalize_shell_path(path_str, None);
        for candidate in [path_str, norm.as_str()] {
            if crate::body::AutonomyEnvelope::is_forbidden_target(candidate).is_some()
                || crate::hooks::shell_guard::check_critical_path(candidate).is_some()
                || crate::hooks::shell_guard::check_credential_read_path(candidate).is_some()
            {
                return false;
            }
        }
        let path = Path::new(path_str);
        if must_be_regular_file {
            let Ok(meta) = fs::symlink_metadata(path) else {
                return false;
            };
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                return false;
            }
        }
        if let Ok(canon) = fs::canonicalize(path) {
            let canon_str = canon.to_string_lossy();
            if crate::body::AutonomyEnvelope::is_forbidden_target(&canon_str).is_some()
                || crate::hooks::shell_guard::check_critical_path(&canon_str).is_some()
                || crate::hooks::shell_guard::check_credential_read_path(&canon_str).is_some()
            {
                return false;
            }
        }
        true
    }

    /// 精确替换源文件内容：优先按行号定位替换，禁止跨整文件的无约束短文件名误替换
    fn replace_reference_safely(
        content: &str,
        target: &str,
        candidate: &str,
        line_number: Option<i32>,
        confidence: &str,
    ) -> Option<String> {
        let missing_name = Path::new(target)
            .file_name()
            .and_then(|f| f.to_str())
            .unwrap_or("");
        let candidate_name = Path::new(candidate)
            .file_name()
            .and_then(|f| f.to_str())
            .unwrap_or("");

        // 1. 存在明确行号时，仅修改目标行，防止误伤正文其他位置的同名文本
        if let Some(ln) = line_number.filter(|&n| n >= 1) {
            let target_idx = (ln - 1) as usize;
            let segments: Vec<&str> = content.split_inclusive('\n').collect();
            if target_idx < segments.len() {
                let line = segments[target_idx];
                let replaced_line = if line.contains(target) {
                    line.replacen(target, candidate, 1)
                } else if confidence == "HIGH"
                    && !missing_name.is_empty()
                    && !candidate_name.is_empty()
                    && line.contains(missing_name)
                {
                    line.replacen(missing_name, candidate_name, 1)
                } else {
                    line.to_string()
                };
                if replaced_line != line {
                    let mut out = String::with_capacity(content.len() + candidate.len());
                    for (idx, seg) in segments.iter().enumerate() {
                        if idx == target_idx {
                            out.push_str(&replaced_line);
                        } else {
                            out.push_str(seg);
                        }
                    }
                    return Some(out);
                }
            }
        }

        // 2. 无行号或行号漂移时，仅允许替换完整路径 target（绝不做全文件裸文件名替换）
        if content.contains(target) {
            let new_content = content.replace(target, candidate);
            if new_content != content {
                return Some(new_content);
            }
        }
        None
    }

    /// 诊断断链并生成/应用修复建议
    pub fn repair_links(&self, apply: bool) -> Result<LinkRepairReport> {
        let audit_report = self.auditor.audit_links(false)?;
        let missing_issues: Vec<&LinkAuditIssue> = audit_report
            .issues
            .iter()
            .filter(|i| i.issue_type == "MISSING_ASSET")
            .collect();

        let total_missing = missing_issues.len();
        let mut suggestions = Vec::new();
        let mut applied_count = 0;

        for issue in missing_issues {
            if let Some((candidate, sim, confidence)) =
                self.find_best_candidate(&issue.source, &issue.target)
            {
                let patch = format!(
                    "--- a/{}\n+++ b/{}\n@@ -{} @@\n- {}\n+ {}",
                    issue.source,
                    issue.source,
                    issue.line_number.unwrap_or(1),
                    issue.target,
                    candidate
                );

                let confidence_for_apply = confidence.clone();
                let mut apply_status: Option<String> = None;
                let mut skip_reason: Option<String> = None;

                if apply {
                    if !Self::is_safe_repair_path(&issue.source, true) {
                        apply_status = Some("skipped".to_string());
                        skip_reason = Some(
                            "源文件路径不安全（符号链接/非常规文件或含路径穿越）".to_string(),
                        );
                    } else if !Self::is_safe_repair_path(&candidate, false) {
                        apply_status = Some("skipped".to_string());
                        skip_reason = Some("候选目标路径不安全".to_string());
                    } else if matches!(
                        self.storage.get_coordination_lock("file", &issue.source),
                        Ok(Some(_))
                    ) {
                        // 若目标源文件正被并发协作锁持有，跳过自动覆盖以免踩踏其他 Agent 编辑
                        apply_status = Some("skipped".to_string());
                        skip_reason = Some("源文件正被并发协作锁持有".to_string());
                    } else {
                        let source_path = Path::new(&issue.source);
                        let before_meta = fs::metadata(source_path)
                            .ok()
                            .map(|m| (m.modified().ok(), m.len()));
                        match fs::read_to_string(source_path) {
                            Err(_) => {
                                apply_status = Some("skipped".to_string());
                                skip_reason = Some("无法读取源文件内容".to_string());
                            }
                            Ok(content) => {
                                match Self::replace_reference_safely(
                                    &content,
                                    &issue.target,
                                    &candidate,
                                    issue.line_number,
                                    &confidence_for_apply,
                                ) {
                                    None => {
                                        apply_status = Some("skipped".to_string());
                                        skip_reason = Some(if confidence_for_apply == "MEDIUM" {
                                            "置信度为 MEDIUM 且目标行不含完整失效路径（拒绝盲替换裸模块/文件名，请人工确认）".to_string()
                                        } else {
                                            "源文件目标行未匹配到可安全替换的失效引用".to_string()
                                        });
                                    }
                                    Some(new_content) => {
                                        // 写入前复检协作锁与文件元数据，降低并发 TOCTOU 覆盖风险
                                        if matches!(
                                            self.storage.get_coordination_lock("file", &issue.source),
                                            Ok(Some(_))
                                        ) {
                                            apply_status = Some("skipped".to_string());
                                            skip_reason =
                                                Some("源文件正被并发协作锁持有".to_string());
                                        } else {
                                            let after_meta = fs::metadata(source_path)
                                                .ok()
                                                .map(|m| (m.modified().ok(), m.len()));
                                            if before_meta.is_some() && before_meta != after_meta {
                                                apply_status = Some("skipped".to_string());
                                                skip_reason = Some(
                                                    "源文件在替换期间发生并发变更（TOCTOU 保护已跳过）"
                                                        .to_string(),
                                                );
                                            } else if write_file_atomic(source_path, &new_content)
                                                .is_ok()
                                            {
                                                applied_count += 1;
                                                apply_status = Some("applied".to_string());
                                                // 同步更新 links 表
                                                if let Err(e) = self.storage.update_link_target(
                                                    &issue.source,
                                                    &issue.target,
                                                    &candidate,
                                                ) {
                                                    eprintln!(
                                                        "[Links][WARN] 同步更新 links 表失败: {}",
                                                        e
                                                    );
                                                }
                                            } else {
                                                apply_status = Some("skipped".to_string());
                                                skip_reason =
                                                    Some("原子写入源文件失败".to_string());
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                suggestions.push(LinkRepairSuggestion {
                    source_file: issue.source.clone(),
                    missing_target: issue.target.clone(),
                    line_number: issue.line_number,
                    original_snippet: issue.snippet.clone(),
                    candidate_target: candidate,
                    similarity: sim,
                    confidence,
                    patch_diff: patch,
                    apply_status,
                    skip_reason,
                });
            }
        }

        let reparable_count = suggestions.len();
        let report = LinkRepairReport {
            total_missing,
            reparable_count,
            applied_count,
            suggestions,
        };
        let patched_files: Vec<&str> = report
            .suggestions
            .iter()
            .take(15)
            .map(|s| s.source_file.as_str())
            .collect();
        crate::audit::AuditLogger::record_best_effort(
            &self.storage,
            crate::audit::AuditEventInput::out_of_agent(
                "governance_engine",
                "links_repair",
                "link_repair",
                if apply { "apply_patches" } else { "dry_run_scan" },
            )
            .with_target("graph", "links")
            .with_outcome(if apply { "success" } else { "dry_run" })
            .with_delta(serde_json::json!({
                "total_missing": report.total_missing,
                "reparable_count": report.reparable_count,
                "applied_count": report.applied_count,
                "patched_files": patched_files,
            })),
        );
        Ok(report)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use tempfile::tempdir;
    use crate::storage::models::{AssetRecord, LinkRecord};

    #[test]
    fn test_levenshtein_similarity() {
        assert_eq!(LinkRepairer::levenshtein_similarity("test.py", "test.py"), 1.0);
        assert_eq!(LinkRepairer::levenshtein_similarity("", "abc"), 0.0);
        let sim = LinkRepairer::levenshtein_similarity("my_script.py", "my-script.py");
        assert!(sim > 0.85);
    }

    #[test]
    fn test_link_repair_dry_run_and_apply() -> Result<()> {
        let dir = tempdir()?;
        let db_path = dir.path().join("test_repair.db");
        let storage = Arc::new(Storage::open(&db_path)?);

        // 创建引用源文件
        let src_file = dir.path().join("caller.py");
        let missing_target = dir.path().join("old_utils.py");
        let candidate_target = dir.path().join("new_utils.py");

        fs::write(&src_file, format!("import {}\n", missing_target.to_str().unwrap()))?;
        fs::write(&candidate_target, "# new utils implementation\n")?;

        // 注册资产进 storage
        let candidate_asset = AssetRecord {
            id: "asset_test_1".to_string(),
            path: candidate_target.to_str().unwrap().to_string(),
            asset_type: "script".to_string(),
            owner: "test".to_string(),
            security_level: "internal".to_string(),
            scan_tier: "deep".to_string(),
            description: Some("test utils".to_string()),
            desc_kv: serde_json::json!({}),
            usage: None,
            size_bytes: Some(30),
            file_count: Some(1),
            tags: vec![],
            status: "active".to_string(),
        };
        storage.upsert_asset(&candidate_asset)?;

        // 插入断链（指向不存在的 old_utils.py）
        let broken_link = LinkRecord {
            id: None,
            source_type: "asset".to_string(),
            source_id: src_file.to_str().unwrap().to_string(),
            target_type: "asset".to_string(),
            target_id: missing_target.to_str().unwrap().to_string(),
            relation: "depends_on".to_string(),
            confidence: 0.9,
            auto_discovered: true,
            line_number: Some(1),
            snippet: Some(format!("import {}", missing_target.to_str().unwrap())),
            provenance: Some("ast_parser".to_string()),
            created_at: None,
        };
        storage.add_link(&broken_link)?;

        let repairer = LinkRepairer::new(storage.clone());

        // 1. Dry run 测试
        let report = repairer.repair_links(false)?;
        assert_eq!(report.total_missing, 1);
        assert_eq!(report.reparable_count, 1);
        assert_eq!(report.applied_count, 0);
        assert_eq!(report.suggestions[0].candidate_target, candidate_target.to_str().unwrap());

        // 2. Apply 测试
        let apply_report = repairer.repair_links(true)?;
        assert_eq!(apply_report.applied_count, 1);

        // 验证源文件内容已被替换
        let updated_content = fs::read_to_string(&src_file)?;
        assert!(updated_content.contains(candidate_target.to_str().unwrap()));

        // 验证 links audit 断链消除
        let auditor = LinkAuditor::new(storage);
        let audit_report = auditor.audit_links(false)?;
        assert_eq!(audit_report.issues.len(), 0);

        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn test_p0_17_link_repair_blocks_symlink_and_avoids_blind_global_basename_replace() -> Result<()> {
        let dir = tempdir()?;
        let db_path = dir.path().join("test_repair_p0_17.db");
        let storage = Arc::new(Storage::open(&db_path)?);

        // 1) 符号链接源文件必须被拒绝改写
        let real_file = dir.path().join("real.py");
        let sym_source = dir.path().join("sym_caller.py");
        let missing = dir.path().join("old_helper.py");
        let candidate = dir.path().join("new_helper.py");
        fs::write(&real_file, format!("import {}\n", missing.to_str().unwrap()))?;
        fs::write(&candidate, "# candidate\n")?;
        std::os::unix::fs::symlink(&real_file, &sym_source)?;

        storage.upsert_asset(&AssetRecord {
            id: "asset_cand_1".to_string(),
            path: candidate.to_str().unwrap().to_string(),
            asset_type: "script".to_string(),
            owner: "test".to_string(),
            security_level: "internal".to_string(),
            scan_tier: "deep".to_string(),
            description: None,
            desc_kv: serde_json::json!({}),
            usage: None,
            size_bytes: Some(12),
            file_count: Some(1),
            tags: vec![],
            status: "active".to_string(),
        })?;
        storage.add_link(&LinkRecord {
            id: None,
            source_type: "asset".to_string(),
            source_id: sym_source.to_str().unwrap().to_string(),
            target_type: "asset".to_string(),
            target_id: missing.to_str().unwrap().to_string(),
            relation: "depends_on".to_string(),
            confidence: 0.9,
            auto_discovered: true,
            line_number: Some(1),
            snippet: None,
            provenance: Some("test".to_string()),
            created_at: None,
        })?;

        // 2) 非 HIGH 置信度且仅凭文件名匹配时，不得对全文无关行盲替换
        let doc_file = dir.path().join("notes.md");
        fs::write(&doc_file, "header mentions old_helper.py\nline2 mentions old_helper.py\n")?;
        storage.add_link(&LinkRecord {
            id: None,
            source_type: "asset".to_string(),
            source_id: doc_file.to_str().unwrap().to_string(),
            target_type: "asset".to_string(),
            target_id: missing.to_str().unwrap().to_string(),
            relation: "references".to_string(),
            confidence: 0.75,
            auto_discovered: true,
            line_number: Some(2),
            snippet: None,
            provenance: Some("test".to_string()),
            created_at: None,
        })?;

        let repairer = LinkRepairer::new(storage);
        let applied = repairer.repair_links(true)?;
        assert_eq!(applied.applied_count, 0, "symlink and MEDIUM basename-only fallback must not apply");
        assert!(fs::read_to_string(&real_file)?.contains("old_helper.py"));
        assert_eq!(
            fs::read_to_string(&doc_file)?,
            "header mentions old_helper.py\nline2 mentions old_helper.py\n"
        );
        Ok(())
    }

    #[test]
    fn test_link_repair_never_suggests_source_file_self_loop() -> Result<()> {
        let dir = tempdir()?;
        let db_path = dir.path().join("test_repair_self_loop.db");
        let storage = Arc::new(Storage::open(&db_path)?);

        let src_file = dir.path().join("app.py");
        let missing_target = dir.path().join("app2.py");
        fs::write(&src_file, "import app2\n")?;

        storage.upsert_asset(&AssetRecord {
            id: "asset_self_1".to_string(),
            path: src_file.to_str().unwrap().to_string(),
            asset_type: "script".to_string(),
            owner: "test".to_string(),
            security_level: "internal".to_string(),
            scan_tier: "deep".to_string(),
            description: None,
            desc_kv: serde_json::json!({}),
            usage: None,
            size_bytes: Some(12),
            file_count: Some(1),
            tags: vec![],
            status: "active".to_string(),
        })?;
        storage.add_link(&LinkRecord {
            id: None,
            source_type: "asset".to_string(),
            source_id: src_file.to_str().unwrap().to_string(),
            target_type: "asset".to_string(),
            target_id: missing_target.to_str().unwrap().to_string(),
            relation: "depends_on".to_string(),
            confidence: 0.9,
            auto_discovered: true,
            line_number: Some(1),
            snippet: Some("import app2".to_string()),
            provenance: Some("test".to_string()),
            created_at: None,
        })?;

        let repairer = LinkRepairer::new(storage);
        let rep = repairer.repair_links(false)?;
        assert_eq!(rep.total_missing, 1);
        assert_eq!(rep.reparable_count, 0, "must never recommend source_file -> source_file");
        assert!(rep.suggestions.is_empty());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn test_link_repair_apply_reports_skip_reasons() -> Result<()> {
        let dir = tempdir()?;
        let db_path = dir.path().join("test_repair_skip_reasons.db");
        let storage = Arc::new(Storage::open(&db_path)?);

        let real_file = dir.path().join("real.py");
        let sym_source = dir.path().join("sym_caller.py");
        let doc_file = dir.path().join("notes.md");
        let missing = dir.path().join("old_helper.py");
        let candidate = dir.path().join("new_helper.py");
        fs::write(&real_file, format!("import {}\n", missing.to_str().unwrap()))?;
        fs::write(&doc_file, "header mentions old_helper.py\nline2 mentions old_helper.py\n")?;
        fs::write(&candidate, "# candidate\n")?;
        std::os::unix::fs::symlink(&real_file, &sym_source)?;

        storage.upsert_asset(&AssetRecord {
            id: "asset_cand_skip".to_string(),
            path: candidate.to_str().unwrap().to_string(),
            asset_type: "script".to_string(),
            owner: "test".to_string(),
            security_level: "internal".to_string(),
            scan_tier: "deep".to_string(),
            description: None,
            desc_kv: serde_json::json!({}),
            usage: None,
            size_bytes: Some(12),
            file_count: Some(1),
            tags: vec![],
            status: "active".to_string(),
        })?;
        for (src, line) in [(sym_source.to_str().unwrap(), 1), (doc_file.to_str().unwrap(), 2)] {
            storage.add_link(&LinkRecord {
                id: None,
                source_type: "asset".to_string(),
                source_id: src.to_string(),
                target_type: "asset".to_string(),
                target_id: missing.to_str().unwrap().to_string(),
                relation: "depends_on".to_string(),
                confidence: 0.75,
                auto_discovered: true,
                line_number: Some(line),
                snippet: None,
                provenance: Some("test".to_string()),
                created_at: None,
            })?;
        }

        let repairer = LinkRepairer::new(storage);
        let applied = repairer.repair_links(true)?;
        assert_eq!(applied.applied_count, 0);
        assert_eq!(applied.suggestions.len(), 2);
        for sug in &applied.suggestions {
            assert_eq!(sug.apply_status.as_deref(), Some("skipped"));
            assert!(
                sug.skip_reason.as_deref().is_some_and(|r| !r.is_empty()),
                "expected non-empty skip_reason for {}",
                sug.source_file
            );
        }
        assert!(applied.suggestions.iter().any(|s| {
            s.skip_reason.as_deref().unwrap_or("").contains("符号链接")
        }));
        assert!(applied.suggestions.iter().any(|s| {
            s.skip_reason.as_deref().unwrap_or("").contains("MEDIUM")
        }));
        Ok(())
    }
}
