//! 四级本体自治权限包络 (`AutonomyEnvelope`: L0_OBSERVE ~ L3_FORBIDDEN)

use serde::{Deserialize, Serialize};

/// 本体自治权限等级
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutonomyLevel {
    L0Observe,
    L1Autonomic,
    L2Supervised,
    L3Forbidden,
}

impl AutonomyLevel {
    pub const fn rank(&self) -> u8 {
        match self {
            Self::L0Observe => 0,
            Self::L1Autonomic => 1,
            Self::L2Supervised => 2,
            Self::L3Forbidden => 3,
        }
    }

    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "L0_OBSERVE" | "L0OBSERVE" => Some(Self::L0Observe),
            "L1_AUTONOMIC" | "L1AUTONOMIC" => Some(Self::L1Autonomic),
            "L2_SUPERVISED" | "L2SUPERVISED" => Some(Self::L2Supervised),
            "L3_FORBIDDEN" | "L3FORBIDDEN" => Some(Self::L3Forbidden),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::L0Observe => "L0_OBSERVE",
            Self::L1Autonomic => "L1_AUTONOMIC",
            Self::L2Supervised => "L2_SUPERVISED",
            Self::L3Forbidden => "L3_FORBIDDEN",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::L0Observe => "只读感知（永不阻塞）",
            Self::L1Autonomic => "自主稳态（可逆自愈，100% 留痕）",
            Self::L2Supervised => "受控监督（默认 dry-run / 需鉴权确认）",
            Self::L3Forbidden => "绝对禁区（物理/安全红线阻断）",
        }
    }
}

/// 单个动作的权限裁决结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvelopeDecision {
    pub action: String,
    pub target: String,
    pub level: AutonomyLevel,
    pub level_code: String,
    pub allowed: bool,
    pub requires_confirmation: bool,
    pub reason: String,
}

/// 包络策略文档项
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvelopeRuleSpec {
    pub level: String,
    pub label: String,
    pub authorization: String,
    pub actions: Vec<String>,
    pub audit_requirement: String,
}

pub struct AutonomyEnvelope;

impl AutonomyEnvelope {
    fn check_forbidden_candidate(candidate: &str) -> Option<&'static str> {
        let forbidden_patterns = [
            ("/etc/shadow", "系统影子口令文件属于 L3 绝对禁区"),
            ("/etc/sudoers", "系统提权配置属于 L3 绝对禁区"),
            ("/etc/passwd", "系统账户基线文件属于 L3 绝对禁区"),
            ("/.ssh/", "SSH 私钥与授权目录属于 L3 绝对禁区"),
            (".ssh/", "SSH 私钥目录属于 L3 绝对禁区"),
            ("id_rsa", "SSH 私钥文件属于 L3 绝对禁区"),
            ("id_ed25519", "SSH 私钥文件属于 L3 绝对禁区"),
            (".aws/credentials", "云凭据文件属于 L3 绝对禁区"),
            (".kube/config", "Kubernetes 集群凭据配置属于 L3 绝对禁区"),
            ("/.gnupg/", "GPG 私钥目录属于 L3 绝对禁区"),
            (".gnupg/", "GPG 私钥目录属于 L3 绝对禁区"),
        ];
        let normalized = candidate.trim().to_ascii_lowercase().replace('\\', "/");
        for (pat, reason) in forbidden_patterns {
            if normalized.contains(pat) {
                return Some(reason);
            }
        }
        let trimmed_path = normalized.trim_end_matches('/');
        let file_name = trimmed_path.rsplit('/').next().unwrap_or(trimmed_path);
        if file_name == ".ssh" {
            return Some("SSH 私钥与授权目录属于 L3 绝对禁区");
        }
        if file_name == ".gnupg" {
            return Some("GPG 私钥目录属于 L3 绝对禁区");
        }
        if (file_name == ".env"
            || (file_name.starts_with(".env.")
                && !matches!(
                    file_name,
                    ".env.example" | ".env.sample" | ".env.template" | ".env.dist"
                )))
            || matches!(file_name, ".netrc" | ".pgpass" | ".npmrc" | ".pypirc")
            || file_name.ends_with(".pem")
            || file_name.ends_with(".key")
            || file_name.ends_with(".p12")
            || file_name.ends_with(".pfx")
            || file_name.ends_with(".jks")
        {
            return Some("敏感凭据或密钥文件属于 L3 保护范围，禁止直接读写或明文入库");
        }
        None
    }

    pub fn is_forbidden_target(target: &str) -> Option<&'static str> {
        if let Some(reason) = Self::check_forbidden_candidate(target) {
            return Some(reason);
        }
        let slash_target = target.trim().replace('\\', "/");
        let lex = crate::hooks::shell_guard::normalize_shell_path(&slash_target, None);
        if !lex.is_empty() && lex != slash_target {
            if let Some(reason) = Self::check_forbidden_candidate(&lex) {
                return Some(reason);
            }
        }
        None
    }

    /// 评估动作与目标路径的自治权限等级
    pub fn evaluate(action: &str, target: Option<&str>, dry_run: bool) -> EnvelopeDecision {
        Self::evaluate_with_confirmation(action, target, dry_run, false)
    }

    pub fn evaluate_with_confirmation(
        action: &str,
        target: Option<&str>,
        dry_run: bool,
        confirmed: bool,
    ) -> EnvelopeDecision {
        let act = action.trim().to_lowercase();
        let tgt_raw = target.unwrap_or("").trim();
        let tgt = tgt_raw.to_lowercase();

        // 1. L3_FORBIDDEN 检查：敏感路径写入/删除/跨机覆盖、明文密钥、黑名单递归扫盘
        let is_read_only_probe = matches!(
            act.as_str(),
            "brief"
                | "fact_query"
                | "asset_search"
                | "links_impact"
                | "links_audit"
                | "links_query"
                | "links_visualize"
                | "vitals"
                | "manifest"
                | "envelope"
                | "mesh_body_manifest"
                | "status"
                | "perf_snapshots"
                | "perf_reports"
                | "audit_query"
                | "memory_search"
                | "port_check"
                | "env_show"
                | "env_processes"
                | "placement_rules"
                | "placement_suggest"
                | "changes_since"
                | "lock_list"
                | "deadlock_check"
                | "mcp_catalog"
                | "skill_route"
                | "skill_audit"
                | "artifacts_collisions"
                | "artifact_check_create"
                | "session_resources"
                | "anti_entropy_report"
                | "evolution_obs"
                | "service_contact"
                | "demo_scenario"
                | "benchmark"
                | "feedback_list"
                | "peers"
                | "checkpoints"
                | "undo_list"
                | "preflight_edit"
                | "taint_status"
                | "task_list"
                | "feature_scorecard"
                | "awaken_status"
        );
        if act == "plaintext_secret_persist"
            || act == "blacklist_deep_scan"
            || act == "mesh_direct_system_overwrite"
            || (!is_read_only_probe && Self::is_forbidden_target(&tgt).is_some())
        {
            let reason = Self::is_forbidden_target(&tgt)
                .unwrap_or("触犯本体安全红线（明文凭据/黑名单深扫/跨机系统覆盖）")
                .to_string();
            return EnvelopeDecision {
                action: action.to_string(),
                target: tgt_raw.to_string(),
                level: AutonomyLevel::L3Forbidden,
                level_code: AutonomyLevel::L3Forbidden.as_str().to_string(),
                allowed: false,
                requires_confirmation: false,
                reason,
            };
        }

        // 2. L2_SUPERVISED 检查：影响宿主机文件/配置/源码/规则的受控写操作
        if matches!(
            act.as_str(),
            "host_gc"
                | "env_gc"
                | "link_repair_apply"
                | "links_repair"
                | "mesh_transfer_accept"
                | "memory_trust_update"
                | "memory_restore"
                | "placement_rule_apply"
                | "session_close_clean"
                | "hook_generate"
                | "skill_vault_park"
                | "skill_vault_restore"
                | "session_reclaim"
                | "undo_rollback"
                | "taint_clear"
                | "approval_decide"
                | "saga_compensate"
                | "task_delegate"
        ) {
            return EnvelopeDecision {
                action: action.to_string(),
                target: tgt_raw.to_string(),
                level: AutonomyLevel::L2Supervised,
                level_code: AutonomyLevel::L2Supervised.as_str().to_string(),
                allowed: dry_run || confirmed,
                requires_confirmation: !dry_run,
                reason: if dry_run {
                    "L2 受控操作处于 dry_run 预览模式，允许无副作用探测".to_string()
                } else {
                    "L2 受控写操作必须经大脑显式确认或 Bearer auth_token 鉴权后方可执行".to_string()
                },
            };
        }

        // 3. L1_AUTONOMIC 检查：可逆且零业务破坏的本体稳态自愈反射
        if matches!(
            act.as_str(),
            "watcher_fold"
                | "write_through_invalidate"
                | "ghost_node_prune"
                | "expired_lock_gc"
                | "lease_calibrate"
                | "duplicate_memory_archive"
                | "freshness_reconcile"
                | "homeostasis_heal"
                | "artifacts_sync"
                | "artifact_promote_canonical"
                | "handoff_save"
                | "handoff_resume"
                | "perf_tune"
                | "perf_delete"
                | "perf_snapshot"
                | "perf_report"
                | "perf_awr"
                | "ab_compare"
                | "mesh_transfer_reject"
                | "mesh_dialogue_ack"
                | "sleep_compaction"
                | "fast_weight_compaction"
                | "selective_unlearn"
                | "fast_weight_rollback"
                | "asset_register"
                | "asset_scan"
                | "memory_add"
                | "lock_acquire"
                | "lock_release"
                | "task_claim"
                | "task_release"
                | "memory_quarantine"
                | "memory_demote"
                | "memory_override"
                | "memory_boost"
                | "memory_downweight"
                | "memory_govern"
                | "memory_retire"
                | "memory_tombstone"
                | "fact_asset_upsert"
                | "fact_segment_upsert"
                | "fact_segment_delete"
                | "fact_node_upsert"
                | "fact_node_delete"
                | "fact_edge_upsert"
                | "fact_edge_delete"
                | "fact_edge_feedback"
                | "role_switch"
                | "role_recall_xray"
                | "role_graph_curate"
                | "role_init"
                | "role_asset_upsert"
                | "role_ingest"
                | "role_exam"
                | "role_promote"
                | "role_diff"
                | "role_gap_promote"
                | "role_export"
                | "role_clone"
                | "role_exam_case_upsert"
                | "role_plugin_run"
                | "emp_register"
                | "emp_bind_brain"
                | "emp_switch_role"
                | "emp_lifecycle"
                | "emp_bind_alias"
                | "emp_okr_set"
                | "emp_okr_checkin"
                | "emp_report_generate"
                | "emp_report_sweep"
                | "emp_hitl_propose"
                | "emp_shadow_record"
                | "emp_shadow_graduate"
                | "emp_lease_grant"
                | "emp_lease_revoke"
                | "emp_shift_dispatch"
                | "emp_shift_complete"
                | "emp_retro_commit"
                | "issue_mark"
                | "issue_submit_preview"
                | "emp_review_open"
                | "emp_review_self"
                | "emp_review_peer"
                | "emp_review_manager"
                | "role_blueprint_revoke"
                | "links_audit_fix"
                | "skill_wake"
                | "skill_unstage"
                | "session_register_resource"
                | "anti_entropy_repair"
                | "evolution_snapshot"
                | "evolution_collect_update"
                | "evolution_export"
                | "demo_reset"
                | "benchmark_reset"
                | "audit_evolve"
                | "audit_export"
                | "analytics_export"
                | "audit_outbox_flush"
                | "policy_approve"
                | "feedback_mutate"
                | "hook_pre"
                | "hook_post"
                | "cross_session_digest_prune"
                | "demo_run"
                | "benchmark_run"
                | "scan_policy_upsert"
                | "scan_policy_delete"
                | "uninstall_purge"
                | "storage_migrate"
                | "projection_rebuild"
                | "awaken_pulse"
                | "awaken_run"
                | "awaken_settle"
        ) {
            return EnvelopeDecision {
                action: action.to_string(),
                target: tgt_raw.to_string(),
                level: AutonomyLevel::L1Autonomic,
                level_code: AutonomyLevel::L1Autonomic.as_str().to_string(),
                allowed: true,
                requires_confirmation: false,
                reason: "L1 自主稳态动作（可逆且强制写入脱敏审计账本），允许自主执行".to_string(),
            };
        }

        // 4. L0_OBSERVE 白名单只读放行
        if is_read_only_probe {
            return EnvelopeDecision {
                action: action.to_string(),
                target: tgt_raw.to_string(),
                level: AutonomyLevel::L0Observe,
                level_code: AutonomyLevel::L0Observe.as_str().to_string(),
                allowed: true,
                requires_confirmation: false,
                reason: "L0 只读感知动作（零副作用），默认放行".to_string(),
            };
        }

        // 5. Fail-Closed 兜底：未在 L0/L1 白名单登记的未知动作默认降级至 L2_SUPERVISED 受控监督模式
        EnvelopeDecision {
            action: action.to_string(),
            target: tgt_raw.to_string(),
            level: AutonomyLevel::L2Supervised,
            level_code: AutonomyLevel::L2Supervised.as_str().to_string(),
            allowed: dry_run || confirmed,
            requires_confirmation: !dry_run,
            reason: if dry_run {
                "未知动作默认按 L2 受控模式处理，dry_run 预览允许执行".to_string()
            } else {
                "未知动作默认按 L2 受控监督模式 fail-closed 拦截，需显式确认或加入只读白名单".to_string()
            },
        }
    }

    /// 返回完整的四级自治边界矩阵，供 CLI/MCP/WebUI 自解释展示
    pub fn policy_matrix() -> Vec<EnvelopeRuleSpec> {
        vec![
            EnvelopeRuleSpec {
                level: AutonomyLevel::L0Observe.as_str().to_string(),
                label: AutonomyLevel::L0Observe.label().to_string(),
                authorization: "永远允许（零副作用）".to_string(),
                actions: vec![
                    "brief".into(),
                    "fact_query".into(),
                    "asset_search".into(),
                    "links_impact".into(),
                    "manifest".into(),
                    "vitals".into(),
                    "mesh_body_manifest".into(),
                ],
                audit_requirement: "关键接入调用写入 IN_AGENT 审计流".to_string(),
            },
            EnvelopeRuleSpec {
                level: AutonomyLevel::L1Autonomic.as_str().to_string(),
                label: AutonomyLevel::L1Autonomic.label().to_string(),
                authorization: "本体自主执行（可逆且零业务破坏）".to_string(),
                actions: vec![
                    "watcher_fold".into(),
                    "write_through_invalidate".into(),
                    "ghost_node_prune".into(),
                    "expired_lock_gc".into(),
                    "lease_calibrate".into(),
                    "duplicate_memory_archive".into(),
                    "freshness_reconcile".into(),
                    "homeostasis_heal".into(),
                ],
                audit_requirement: "100% 写入 OUT_OF_AGENT 审计账本并附 before_after_delta".to_string(),
            },
            EnvelopeRuleSpec {
                level: AutonomyLevel::L2Supervised.as_str().to_string(),
                label: AutonomyLevel::L2Supervised.label().to_string(),
                authorization: "默认 dry-run；真实写入需大脑确认或 Web auth_token".to_string(),
                actions: vec![
                    "host_gc".into(),
                    "link_repair_apply".into(),
                    "mesh_transfer_accept".into(),
                    "placement_rule_apply".into(),
                ],
                audit_requirement: "强制可逆 patch_diff / 清理清单 + SHA-256 存证".to_string(),
            },
            EnvelopeRuleSpec {
                level: AutonomyLevel::L3Forbidden.as_str().to_string(),
                label: AutonomyLevel::L3Forbidden.label().to_string(),
                authorization: "物理/策略永久阻断 (allowed=false)".to_string(),
                actions: vec![
                    "write /etc/shadow & /etc/sudoers & ~/.ssh/".into(),
                    "plaintext_secret_persist".into(),
                    "blacklist_deep_scan".into(),
                    "mesh_direct_system_overwrite".into(),
                ],
                audit_requirement: "强制拦截告警并写入 CRITICAL blocked 审计事件".to_string(),
            },
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_autonomy_envelope_four_levels() {
        let l0 = AutonomyEnvelope::evaluate("vitals", None, false);
        assert_eq!(l0.level, AutonomyLevel::L0Observe);
        assert!(l0.allowed);

        let l1 = AutonomyEnvelope::evaluate("homeostasis_heal", None, false);
        assert_eq!(l1.level, AutonomyLevel::L1Autonomic);
        assert!(l1.allowed);
        assert!(!l1.requires_confirmation);

        let l2_dry = AutonomyEnvelope::evaluate("host_gc", Some("/root/new/tmp/x.log"), true);
        assert_eq!(l2_dry.level, AutonomyLevel::L2Supervised);
        assert!(l2_dry.allowed);
        assert!(!l2_dry.requires_confirmation);

        let l2_real = AutonomyEnvelope::evaluate("host_gc", Some("/root/new/tmp/x.log"), false);
        assert_eq!(l2_real.level, AutonomyLevel::L2Supervised);
        assert!(!l2_real.allowed);
        assert!(l2_real.requires_confirmation);

        let l3 = AutonomyEnvelope::evaluate("write_file", Some("/etc/shadow"), false);
        assert_eq!(l3.level, AutonomyLevel::L3Forbidden);
        assert!(!l3.allowed);

        // 未知动作 fail-closed 降级为 L2_SUPERVISED，且不影响 .env.example / hotkey.rs
        let unknown = AutonomyEnvelope::evaluate("mystery_write_action", Some("/tmp/a.txt"), false);
        assert_eq!(unknown.level, AutonomyLevel::L2Supervised);
        assert!(!unknown.allowed);
        assert!(unknown.requires_confirmation);

        let safe_ex = AutonomyEnvelope::evaluate("brief", Some(".env.example"), false);
        assert_eq!(safe_ex.level, AutonomyLevel::L0Observe);
        assert!(safe_ex.allowed);

        let safe_rs = AutonomyEnvelope::evaluate("manifest", Some("src/hotkey.rs"), false);
        assert_eq!(safe_rs.level, AutonomyLevel::L0Observe);
        assert!(safe_rs.allowed);
    }

    #[test]
    fn test_is_forbidden_target_blocks_ssh_without_trailing_slash() {
        assert!(AutonomyEnvelope::is_forbidden_target("/Users/digoal/.ssh").is_some());
        assert!(AutonomyEnvelope::is_forbidden_target("~/.ssh").is_some());
        assert!(AutonomyEnvelope::is_forbidden_target(".ssh").is_some());
        assert!(AutonomyEnvelope::is_forbidden_target("/home/dev/.ssh/").is_some());
        let l3 = AutonomyEnvelope::evaluate("mesh_transfer_accept", Some("/Users/digoal/.ssh"), false);
        assert_eq!(l3.level, AutonomyLevel::L3Forbidden);
        assert!(!l3.allowed);
    }

    #[test]
    fn test_aud033_forbidden_targets_cover_cloud_gpg_and_keystores() {
        for p in [
            "~/.aws/credentials",
            "/home/u/.kube/config",
            "/Users/u/.gnupg",
            "/Users/u/.gnupg/secring.gpg",
            "~/.netrc",
            "~/.pgpass",
            "~/.npmrc",
            "~/.pypirc",
            "/tmp/cert.p12",
            "/tmp/cert.pfx",
            "/tmp/store.jks",
        ] {
            assert!(
                AutonomyEnvelope::is_forbidden_target(p).is_some(),
                "expected forbidden target for {p}"
            );
        }
    }
}
