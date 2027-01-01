use std::path::Path;
use std::sync::Arc;
use serde::{Deserialize, Serialize};
use anyhow::Result;
use crate::storage::Storage;
use crate::env::port::PortChecker;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinkAuditIssue {
    pub source: String,
    pub target: String,
    pub issue_type: String, // "MISSING_ASSET" | "OFFLINE_SERVICE" | "DANGLING_REF"
    pub severity: String,   // "HIGH" | "MEDIUM" | "LOW"
    pub line_number: Option<i32>,
    pub snippet: Option<String>,
    pub description: String,
    pub suggested_fix: String,
}

pub const LINK_AUDIT_SCAN_LIMIT: usize = 2000;

fn default_link_audit_scan_limit() -> usize {
    LINK_AUDIT_SCAN_LIMIT
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinkAuditReport {
    pub total_links: usize,
    pub health_score: u32,
    #[serde(default)]
    pub status: String, // "no_edges" | "healthy" | "degraded"
    pub dangling_count: usize,
    pub fixed_count: usize,
    pub issues: Vec<LinkAuditIssue>,
    pub summary: String,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default = "default_link_audit_scan_limit")]
    pub scan_limit: usize,
}

pub struct LinkAuditor {
    storage: Arc<Storage>,
}

fn is_in_ephemeral_temp_root(path: &str) -> bool {
    let norm = path.replace('\\', "/");
    if norm.starts_with("/tmp/")
        || norm.starts_with("/var/tmp/")
        || norm.starts_with("/private/tmp/")
        || norm.starts_with("/private/var/tmp/")
    {
        return true;
    }
    let tmp_dir = std::env::temp_dir();
    let tmp_raw = tmp_dir.to_string_lossy().replace('\\', "/");
    let tmp_raw_trimmed = tmp_raw.trim_end_matches('/');
    if !tmp_raw_trimmed.is_empty() && norm.starts_with(&format!("{}/", tmp_raw_trimmed)) {
        return true;
    }
    if let Ok(canon) = tmp_dir.canonicalize() {
        let canon_str = canon.to_string_lossy().replace('\\', "/");
        let canon_trimmed = canon_str.trim_end_matches('/');
        if !canon_trimmed.is_empty() && norm.starts_with(&format!("{}/", canon_trimmed)) {
            return true;
        }
    }
    let allowed = crate::config::Config::load_effective_or_default().allowed_temp_roots();
    allowed.iter().any(|root| {
        let r = root.to_string_lossy().replace('\\', "/");
        let rt = r.trim_end_matches('/');
        if !rt.is_empty() && norm.starts_with(&format!("{}/", rt)) {
            return true;
        }
        if let Ok(canon_root) = std::fs::canonicalize(root) {
            let cr = canon_root.to_string_lossy().replace('\\', "/");
            let crt = cr.trim_end_matches('/');
            return !crt.is_empty() && norm.starts_with(&format!("{}/", crt));
        }
        false
    })
}

/// 扩展判断是否为显式 Markdown 文件链接，兼容裸相对文件链接（如 `[ghost](missing_file.py)` 或 `[doc](dir/file.md)`）。
pub(crate) fn is_explicit_markdown_link_or_bare_file(snippet: Option<&str>) -> bool {
    if crate::links::is_explicit_markdown_link(snippet) {
        return true;
    }
    let Some(s) = snippet else {
        return false;
    };
    let mut rest = s;
    while let Some(pos) = rest.find("](") {
        let after = &rest[pos + 2..];
        let Some(end) = after.find(')') else {
            break;
        };
        let raw_target = after[..end].trim();
        let target = raw_target
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_matches(|c| c == '<' || c == '>' || c == '"' || c == '\'');
        let clean = target.split('#').next().unwrap_or(target).split('?').next().unwrap_or(target);
        if !clean.is_empty() && !clean.contains("://") && !clean.starts_with("mailto:") && !clean.starts_with('#') {
            let has_ext = Path::new(clean)
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| !e.is_empty() && e.len() <= 8 && e.chars().all(|c| c.is_ascii_alphanumeric()));
            if has_ext || clean.contains('/') {
                return true;
            }
        }
        rest = &after[end + 1..];
    }
    false
}

impl LinkAuditor {
    pub fn new(storage: Arc<Storage>) -> Self {
        Self { storage }
    }

    /// 审计全局关联依赖的真实有效性（检测幽灵依赖、不存在文件、离线端口）
    pub fn audit_links(&self, fix_dangling: bool) -> Result<LinkAuditReport> {
        let mut all_links = self.storage.list_all_links(LINK_AUDIT_SCAN_LIMIT + 1)?;
        let truncated = all_links.len() > LINK_AUDIT_SCAN_LIMIT;
        if truncated {
            all_links.truncate(LINK_AUDIT_SCAN_LIMIT);
        }
        let total_links = all_links.len();

        let mut issues = Vec::new();
        let mut fixed_count = 0;

        for link in &all_links {
            // 过滤早期版本遗留的模板/占位符/临时日志/纯数据 JSON 端口等假阳性边
            // 注意：当 source 与 target 同处于系统临时沙盒目录 (/tmp、temp_dir 或 allowed_temp_roots) 时保留审计
            // 注意：显式 Markdown 链接 (provenance == "markdown_link") 绝不作为假阳性过滤
            let is_md_link = link.provenance.as_deref() == Some("markdown_link");
            let both_in_sys_tmp = is_in_ephemeral_temp_root(&link.source_id)
                && is_in_ephemeral_temp_root(&link.target_id);
            let is_false_positive = if is_md_link && link.target_type == "asset" {
                false
            } else if link.target_type == "asset" {
                (!both_in_sys_tmp && crate::links::is_non_static_link_target(&link.target_id, None))
                    || (both_in_sys_tmp
                        && crate::links::is_non_static_link_target(&link.target_id, None)
                        && !is_in_ephemeral_temp_root(&link.target_id))
                    || (!both_in_sys_tmp
                        && crate::links::is_test_or_example_link(
                            &link.source_id,
                            &link.target_id,
                            link.snippet.as_deref(),
                        ))
                    || (!is_in_ephemeral_temp_root(&link.source_id)
                        && link.source_id.ends_with(".md")
                        && !Path::new(&link.target_id).exists()
                        && !is_explicit_markdown_link_or_bare_file(link.snippet.as_deref()))
            } else if link.target_type == "service" {
                crate::links::is_pure_data_file(&link.source_id)
                    || link.source_id.ends_with(".md")
                    || (!both_in_sys_tmp
                        && crate::links::is_test_or_example_link(
                            &link.source_id,
                            &link.target_id,
                            link.snippet.as_deref(),
                        ))
            } else {
                false
            };

            if is_false_positive {
                if fix_dangling && link.auto_discovered {
                    if let Some(id) = link.id {
                        if let Err(e) = self.storage.delete_link(id) {
                            eprintln!("[LinkAudit][WARN] 删除误报依赖边失败 (id={}): {}", id, e);
                        }
                    } else if link.target_type == "asset" {
                        if let Err(e) = self.storage.delete_links_for_target(&link.target_id) {
                            eprintln!("[LinkAudit][WARN] 清理目标依赖边失败 ({}): {}", link.target_id, e);
                        }
                    }
                    fixed_count += 1;
                }
                continue;
            }

            if link.target_type == "asset" {
                let p = Path::new(&link.target_id);
                // 仅对绝对路径做物理检查
                if p.is_absolute() && !p.exists() {
                    let severity = if link.source_id.ends_with(".md") {
                        "LOW".to_string()
                    } else {
                        "HIGH".to_string()
                    };
                    issues.push(LinkAuditIssue {
                        source: link.source_id.clone(),
                        target: link.target_id.clone(),
                        issue_type: "MISSING_ASSET".to_string(),
                        severity,
                        line_number: link.line_number,
                        snippet: link.snippet.clone(),
                        description: format!("目标资产文件在宿主文件系统上不存在: {}", link.target_id),
                        suggested_fix: "清理悬空依赖关系，或恢复目标资产文件".to_string(),
                    });

                    if fix_dangling {
                        if let Err(e) = self.storage.delete_links_for_target(&link.target_id) {
                            eprintln!("[LinkAudit][WARN] 清理缺失资产依赖边失败 ({}): {}", link.target_id, e);
                        }
                        fixed_count += 1;
                    }
                }
            } else if link.target_type == "service" {
                // 例如 "postgresql:5432" 或 "ollama:11434"
                if let Some(port_str) = link.target_id.split(':').next_back() {
                    if let Ok(port) = port_str.parse::<u16>() {
                        // 端口探测检查
                        if let Ok(port_res) = PortChecker::check_port(port, 1) {
                            if port_res.status != "OCCUPIED" {
                                issues.push(LinkAuditIssue {
                                    source: link.source_id.clone(),
                                    target: link.target_id.clone(),
                                    issue_type: "OFFLINE_SERVICE".to_string(),
                                    severity: "MEDIUM".to_string(),
                                    line_number: link.line_number,
                                    snippet: link.snippet.clone(),
                                    description: format!("依赖的宿主服务端口 {} 处于离线状态 (TCP_LISTEN 为空)", port),
                                    suggested_fix: format!("启动本地服务或检查连接配置 (端口: {})", port),
                                });
                            }
                        }
                    }
                }
            }
        }

        let dangling_count = issues.len();

        // 评分计算: 基础分 100，HIGH 扣 10，MEDIUM 扣 5
        let mut penalty = 0;
        for iss in &issues {
            match iss.severity.as_str() {
                "HIGH" => penalty += 10,
                "MEDIUM" => penalty += 5,
                _ => penalty += 2,
            }
        }
        let (health_score, status, mut summary) = if total_links == 0 {
            (
                0,
                "no_edges".to_string(),
                "ℹ️ 尚未发现任何依赖关系边 (total_links=0, Status: N/A)，请先运行 asset scan 建立拓扑后再审计。".to_string(),
            )
        } else if dangling_count == 0 {
            (
                100,
                "healthy".to_string(),
                format!("✅ 全局依赖拓扑健康！共审计 {} 条关系，无任何悬空断链 (Health: 100/100)。", total_links),
            )
        } else {
            let score = 100_u32.saturating_sub(penalty);
            (
                score,
                "degraded".to_string(),
                format!(
                    "⚠️ 依赖拓扑存在 {} 处异常断链 (健康分: {}/100)。其中包含 {} 处文件缺失与离线服务。{}",
                    dangling_count,
                    score,
                    issues.iter().filter(|i| i.issue_type == "MISSING_ASSET").count(),
                    if fix_dangling { format!("已自动清理 {} 条死链。", fixed_count) } else { "建议使用 --fix 参数清理废弃链接。".to_string() }
                ),
            )
        };
        if truncated {
            summary.push_str(&format!(" [截断: 仅审计前 {} 条]", LINK_AUDIT_SCAN_LIMIT));
        }

        Ok(LinkAuditReport {
            total_links,
            health_score,
            status,
            dangling_count,
            fixed_count,
            issues,
            summary,
            truncated,
            scan_limit: LINK_AUDIT_SCAN_LIMIT,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::models::LinkRecord;

    #[test]
    fn test_audit_links_missing_asset() {
        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        let auditor = LinkAuditor::new(storage.clone());

        // 添加一条指向不存在文件的链接
        storage.add_link(&LinkRecord {
            id: None,
            source_type: "asset".to_string(),
            source_id: "/root/new/work/test.py".to_string(),
            target_type: "asset".to_string(),
            target_id: "/root/new/non_existent_file_xyz_123.py".to_string(),
            relation: "depends_on".to_string(),
            confidence: 1.0,
            auto_discovered: true,
            line_number: Some(10),
            snippet: Some("from non_existent import something".to_string()),
            provenance: Some("ast_import".to_string()),
            created_at: None,
        }).unwrap();

        let report = auditor.audit_links(false).unwrap();
        assert_eq!(report.dangling_count, 1);
        assert_eq!(report.issues[0].issue_type, "MISSING_ASSET");
        assert_eq!(report.issues[0].line_number, Some(10));
        assert!(report.health_score < 100);

        // 测试 fix_dangling 自动清理
        let fix_report = auditor.audit_links(true).unwrap();
        assert_eq!(fix_report.fixed_count, 1);

        let final_report = auditor.audit_links(false).unwrap();
        assert_eq!(final_report.total_links, 0);
        assert_eq!(final_report.dangling_count, 0);
        assert_eq!(final_report.status, "no_edges");
        assert_eq!(final_report.health_score, 0);
    }

    #[test]
    fn test_audit_links_zero_edges_reports_no_edges_not_100() {
        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        let auditor = LinkAuditor::new(storage.clone());

        let empty_report = auditor.audit_links(false).unwrap();
        assert_eq!(empty_report.total_links, 0);
        assert_eq!(empty_report.status, "no_edges");
        assert_eq!(empty_report.health_score, 0);
        assert!(empty_report.summary.contains("total_links=0"));
        assert!(!empty_report.summary.contains("100/100"));

        // 存在 1 条有效边时应恢复 healthy / 100
        let existing_a = std::env::current_exe().expect("current_exe");
        let existing_a_str = existing_a.to_string_lossy().to_string();
        storage.add_link(&LinkRecord {
            id: None,
            source_type: "asset".to_string(),
            source_id: existing_a_str.clone(),
            target_type: "asset".to_string(),
            target_id: existing_a_str,
            relation: "references".to_string(),
            confidence: 1.0,
            auto_discovered: false,
            line_number: None,
            snippet: None,
            provenance: Some("manual".to_string()),
            created_at: None,
        }).unwrap();
        let healthy_report = auditor.audit_links(false).unwrap();
        assert_eq!(healthy_report.total_links, 1);
        assert_eq!(healthy_report.status, "healthy");
        assert_eq!(healthy_report.health_score, 100);
    }

    #[test]
    fn test_audit_links_ignores_and_fixes_md_service_false_positive_without_deleting_real_py_link() {
        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        let auditor = LinkAuditor::new(storage.clone());

        // 1. 历史遗留 .md 误判 service 边
        storage.add_link(&LinkRecord {
            id: None,
            source_type: "asset".to_string(),
            source_id: "/root/new/work/agent-body/user_feedback.md".to_string(),
            target_type: "service".to_string(),
            target_id: "redis:6379".to_string(),
            relation: "depends_on".to_string(),
            confidence: 0.88,
            auto_discovered: true,
            line_number: Some(115),
            snippet: Some("redis:6379".to_string()),
            provenance: Some("port_detect".to_string()),
            created_at: None,
        }).unwrap();

        // 2. 真实 .py 脚本依赖边
        storage.add_link(&LinkRecord {
            id: None,
            source_type: "asset".to_string(),
            source_id: "/root/new/shared_proj/real_worker.py".to_string(),
            target_type: "service".to_string(),
            target_id: "redis:6379".to_string(),
            relation: "depends_on".to_string(),
            confidence: 0.9,
            auto_discovered: true,
            line_number: Some(10),
            snippet: Some("redis://127.0.0.1:6379".to_string()),
            provenance: Some("port_detect".to_string()),
            created_at: None,
        }).unwrap();

        let fix_rep = auditor.audit_links(true).unwrap();
        assert_eq!(fix_rep.fixed_count, 1, "只应清理 1 条 .md 假阳性边");

        let remaining = storage.query_links_for_node("asset", "/root/new/shared_proj/real_worker.py").unwrap();
        assert_eq!(remaining.len(), 1, "不应误删真实 .py 的 redis:6379 依赖边");
    }

    #[test]
    fn test_ephemeral_tmp_does_not_exempt_nested_project_tmp() {
        assert!(!crate::links::is_ephemeral_or_log_path("/repo/src/tmp/module.rs"));
        assert!(crate::links::is_ephemeral_or_log_path("/tmp/scratch.txt"));

        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        let auditor = LinkAuditor::new(storage.clone());
        storage
            .add_link(&LinkRecord {
                id: None,
                source_type: "asset".to_string(),
                source_id: "/tmp/ab-audit-proj/app.py".to_string(),
                target_type: "asset".to_string(),
                target_id: "/tmp/ab-audit-proj/missing_mod.py".to_string(),
                relation: "depends_on".to_string(),
                confidence: 1.0,
                auto_discovered: true,
                line_number: Some(1),
                snippet: Some("import missing_mod".to_string()),
                provenance: Some("test".to_string()),
                created_at: None,
            })
            .expect("add broken tmp link");
        storage
            .add_link(&LinkRecord {
                id: None,
                source_type: "asset".to_string(),
                source_id: "/repo/README.md".to_string(),
                target_type: "asset".to_string(),
                target_id: "/tmp/scratch_note.txt".to_string(),
                relation: "references".to_string(),
                confidence: 0.8,
                auto_discovered: true,
                line_number: Some(1),
                snippet: Some("[note](/tmp/scratch_note.txt)".to_string()),
                provenance: Some("test".to_string()),
                created_at: None,
            })
            .expect("add cross-boundary tmp link");

        let rep = auditor.audit_links(false).expect("audit");
        assert_eq!(rep.dangling_count, 1, "issues={:?}", rep.issues);
        assert_eq!(rep.issues[0].target, "/tmp/ab-audit-proj/missing_mod.py");
    }

    #[test]
    fn test_audit_links_surfaces_truncation_marker() {
        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        let auditor = LinkAuditor::new(storage.clone());

        for i in 0..=LINK_AUDIT_SCAN_LIMIT {
            storage
                .add_link(&LinkRecord {
                    id: None,
                    source_type: "asset".to_string(),
                    source_id: format!("virtual/src_{i}.py"),
                    target_type: "asset".to_string(),
                    target_id: format!("virtual/dst_{i}.py"),
                    relation: "depends_on".to_string(),
                    confidence: 1.0,
                    auto_discovered: true,
                    line_number: Some(1),
                    snippet: None,
                    provenance: Some("test".to_string()),
                    created_at: None,
                })
                .expect("add_link");
        }

        let report = auditor.audit_links(false).expect("audit_links");
        assert!(report.truncated, "超过 scan_limit 时应显式标记 truncated=true");
        assert_eq!(report.scan_limit, LINK_AUDIT_SCAN_LIMIT);
        assert_eq!(report.total_links, LINK_AUDIT_SCAN_LIMIT);
        assert!(
            report.summary.contains(&format!("[截断: 仅审计前 {} 条]", LINK_AUDIT_SCAN_LIMIT)),
            "summary 应包含截断标记: {}",
            report.summary
        );
    }
}
