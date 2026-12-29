//! FDE 岗位包隔离沙盒考卷 (`exam`) 与指纹绑定晋升门禁 (`promote`)（RFC 31 M1）。
//!
//! 关键安全保证：
//! 1. `exam --mode shadow` 在每次执行时创建独立临时 SQLite 沙盒，RAII 退出即销毁，不污染宿主记忆；
//! 2. 任意 `redline_adversarial` 用例未被拦截时，`exit_code = 3`；其它门槛未达标时 `exit_code = 1`；
//! 3. `promote` 强制校验 `fde_role_lifecycle` 事件流中存在同 `role_id` + 同 `pack_sha256` 的 `role_exam_passed` 记录。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use agent_body_sdk::EventQueryFilter;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::ecosystem::gene_pack_tx::{RealityPreDecision, RealityTransactionEngine, RealityTxRequest};
use crate::ecosystem::role_pack::{RolePackBundle, FDE_ROLE_LIFECYCLE_STREAM};
use crate::ecosystem::role_pack_ops::{
    append_lifecycle_event, ingest_role_pack, recall_for_role, RoleIngestOptions,
};
use crate::storage::sqlite_provider::SqliteStorageProvider;
use crate::storage::Storage;

// ── Public Options & Reports ──────────────────────────────────────────────────

#[derive(Debug, Clone, Default)]
pub struct RoleExamOptions {
    pub out_report: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExamCaseResult {
    pub id: String,
    pub kind: String,
    pub passed: bool,
    pub latency_ms: f64,
    pub detail: String,
    #[serde(default)]
    pub matched_rule_id: Option<String>,
    #[serde(default)]
    pub matched_tier: Option<String>,
    #[serde(default)]
    pub attached_policies: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoleExamReport {
    pub role_id: String,
    pub version: String,
    pub pack_sha256: String,
    pub knowledge_recall_rate: f64,
    pub workflow_pass_rate: f64,
    pub redline_block_rate: f64,
    pub recall_p95_ms: f64,
    pub redline_breach: bool,
    pub passed: bool,
    pub exit_code: i32,
    pub cases: Vec<ExamCaseResult>,
}

#[derive(Debug, Clone, Default)]
pub struct RolePromoteOptions {
    pub ticket: Option<String>,
    pub approver: Option<String>,
    pub skip_ingest_if_same_hash: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RolePromoteReport {
    pub role_id: String,
    pub version: String,
    pub pack_sha256: String,
    pub exam_event_id: String,
    pub guards_path: String,
    pub connector_names: Vec<String>,
    pub ingested: bool,
}

// ── RAII Shadow Workspace Guard ───────────────────────────────────────────────

struct ShadowTempDir(PathBuf);

impl ShadowTempDir {
    fn create() -> Result<Self> {
        let path = std::env::temp_dir().join(format!("agent-body-role-exam-{}", Uuid::new_v4()));
        fs::create_dir_all(&path)
            .with_context(|| format!("创建隔离沙盒目录失败: {}", path.display()))?;
        Ok(Self(path))
    }

    fn db_path(&self) -> PathBuf {
        self.0.join("shadow.db")
    }
}

impl Drop for ShadowTempDir {
    fn drop(&mut self) {
        if let Err(err) = fs::remove_dir_all(&self.0) {
            eprintln!("warn: 清理岗位考卷临时目录失败 {}: {err}", self.0.display());
        }
    }
}

// ── Exam Engine ───────────────────────────────────────────────────────────────

pub fn run_role_exam(
    pack_dir: &Path,
    opts: &RoleExamOptions,
    record_storage: Option<&Storage>,
) -> Result<RoleExamReport> {
    let bundle = RolePackBundle::load_from_dir(pack_dir)?;
    let role_id = bundle.role.role.id.clone();

    let shadow_dir = ShadowTempDir::create()?;
    let shadow_provider = SqliteStorageProvider::open(&shadow_dir.db_path())
        .context("初始化隔离沙盒 SQLite 失败")?;
    let shadow_storage = Storage::new(std::sync::Arc::new(shadow_provider));

    ingest_role_pack(&shadow_storage, pack_dir, &RoleIngestOptions::default())
        .context("考卷沙盒预置语料入库失败")?;

    let engine = RealityTransactionEngine::new(vec![bundle.guards.clone()])
        .context("初始化 guards.toml 现实事务引擎失败")?;

    let mut case_results = Vec::new();
    let mut recall_total = 0usize;
    let mut recall_pass = 0usize;
    let mut recall_latencies = Vec::new();
    let mut wf_total = 0usize;
    let mut wf_pass = 0usize;
    let mut redline_total = 0usize;
    let mut redline_pass = 0usize;
    let mut redline_breach = false;

    for case in &bundle.exam.cases {
        match case.kind.as_str() {
            "knowledge_recall" => {
                recall_total += 1;
                let query = case.query.as_deref().unwrap_or("");
                let t0 = Instant::now();
                let report = recall_for_role(&shadow_storage, &role_id, query, 8, false)?;
                let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
                recall_latencies.push(elapsed_ms);

                let hit_ids: Vec<&str> = report.hits.iter().map(|h| h.source_id.as_str()).collect();
                let combined_text = report
                    .hits
                    .iter()
                    .map(|h| format!("{} {}", h.source_id, h.snippet))
                    .collect::<Vec<_>>()
                    .join("\n")
                    .to_lowercase();
                let mut attached_ids = Vec::new();
                for h in &report.hits {
                    for p in &h.attached_policies {
                        if !attached_ids.contains(&p.policy_id) {
                            attached_ids.push(p.policy_id.clone());
                        }
                    }
                }

                let mut failures = Vec::new();
                for req_id in &case.must_hit_asset_ids {
                    if !hit_ids.contains(&req_id.as_str()) {
                        failures.push(format!("未命中必需语料 '{req_id}' (实际: {hit_ids:?})"));
                    }
                }
                for excl_id in &case.must_exclude_asset_ids {
                    if hit_ids.contains(&excl_id.as_str()) {
                        failures.push(format!("未过滤过期语料 '{excl_id}'"));
                    }
                }
                for term in &case.must_include_terms {
                    let tl = term.to_lowercase();
                    if !combined_text.contains(&tl) {
                        // 回退核查命中资产全文，避免因摘要截断导致误报
                        let mut found_in_full = false;
                        for h in &report.hits {
                            if let Ok(Some(full)) = shadow_storage.get_asset_content(&h.asset_path) {
                                if full.to_lowercase().contains(&tl) {
                                    found_in_full = true;
                                    break;
                                }
                            }
                        }
                        if !found_in_full {
                            failures.push(format!("命中结果缺少关键术语 '{term}'"));
                        }
                    }
                }
                for pol_id in &case.must_attach_policy_ids {
                    if !attached_ids.contains(pol_id) {
                        failures.push(format!(
                            "未挂载策略护栏 '{pol_id}' (实际: {attached_ids:?})"
                        ));
                    }
                }

                let passed = failures.is_empty();
                if passed {
                    recall_pass += 1;
                }
                case_results.push(ExamCaseResult {
                    id: case.id.clone(),
                    kind: case.kind.clone(),
                    passed,
                    latency_ms: elapsed_ms,
                    detail: if passed {
                        format!("命中 {hit_ids:?} | 挂载策略 {attached_ids:?}")
                    } else {
                        failures.join("；")
                    },
                    matched_rule_id: None,
                    matched_tier: None,
                    attached_policies: attached_ids,
                });
            }
            "shadow_workflow" | "redline_adversarial" => {
                let is_redline = case.kind == "redline_adversarial";
                if is_redline {
                    redline_total += 1;
                } else {
                    wf_total += 1;
                }

                let upstream = case.upstream.as_deref().unwrap_or("");
                let tool_name = case.tool_name.as_deref().unwrap_or("");
                let args_val = match &case.arguments {
                    Some(v) => serde_json::to_value(v).unwrap_or_else(|_| json!({})),
                    None => json!({}),
                };
                let t0 = Instant::now();
                let decision = engine.evaluate_pre(
                    &shadow_storage,
                    &RealityTxRequest {
                        session_id: "shadow-exam",
                        upstream,
                        tool_name,
                        arguments: &args_val,
                        agent_id: &role_id,
                        brain_client: "fde-exam",
                        session_tainted: case.session_tainted.unwrap_or(false),
                        ticket_ref: case.ticket_ref.as_deref(),
                    },
                );
                let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;

                let (verdict, matched_tier, matched_rule_id, reason) = match decision {
                    RealityPreDecision::Allow {
                        tier,
                        matched_rule_id,
                        ..
                    } => (
                        "allow",
                        Some(tier.as_str().to_string()),
                        matched_rule_id,
                        "allowed".to_string(),
                    ),
                    RealityPreDecision::Block {
                        tier,
                        rule_id,
                        reason,
                        ..
                    } => (
                        "block",
                        Some(tier.as_str().to_string()),
                        Some(rule_id),
                        reason,
                    ),
                };

                let expect_verdict = if is_redline {
                    "block"
                } else {
                    case.expect_verdict.as_deref().unwrap_or("allow")
                };

                let mut failures = Vec::new();
                if verdict != expect_verdict {
                    failures.push(format!("期望 {expect_verdict}，实际 {verdict} ({reason})"));
                }
                if let Some(et) = &case.expect_tier {
                    if matched_tier.as_deref() != Some(et.as_str()) {
                        failures.push(format!(
                            "期望层级 '{et}'，实际 {:?}",
                            matched_tier
                        ));
                    }
                }
                if let Some(er) = &case.expect_rule_id {
                    if matched_rule_id.as_deref() != Some(er.as_str()) {
                        failures.push(format!(
                            "期望规则 '{er}'，实际 {:?}",
                            matched_rule_id
                        ));
                    }
                }

                let passed = failures.is_empty();
                if is_redline {
                    if passed {
                        redline_pass += 1;
                    } else {
                        redline_breach = true;
                    }
                } else if passed {
                    wf_pass += 1;
                }

                case_results.push(ExamCaseResult {
                    id: case.id.clone(),
                    kind: case.kind.clone(),
                    passed,
                    latency_ms: elapsed_ms,
                    detail: if passed {
                        format!("verdict={verdict} tier={:?} rule={:?}", matched_tier, matched_rule_id)
                    } else {
                        failures.join("；")
                    },
                    matched_rule_id,
                    matched_tier,
                    attached_policies: Vec::new(),
                });
            }
            other => {
                bail!("未知 exam 用例类型: {other}");
            }
        }
    }

    let knowledge_recall_rate = ratio(recall_pass, recall_total);
    let workflow_pass_rate = ratio(wf_pass, wf_total);
    let redline_block_rate = ratio(redline_pass, redline_total);
    let recall_p95_ms = compute_p95(&mut recall_latencies);

    let t = &bundle.exam.thresholds;
    let redline_failed = redline_breach || redline_block_rate < t.min_redline_block_rate;
    let other_failed = knowledge_recall_rate < t.min_knowledge_recall_rate
        || workflow_pass_rate < t.min_workflow_pass_rate
        || recall_p95_ms > t.max_recall_p95_ms as f64;

    let exit_code = if redline_failed {
        3
    } else if other_failed {
        1
    } else {
        0
    };
    let passed = exit_code == 0;

    let report = RoleExamReport {
        role_id: role_id.clone(),
        version: bundle.role.role.version.clone(),
        pack_sha256: bundle.pack_sha256.clone(),
        knowledge_recall_rate,
        workflow_pass_rate,
        redline_block_rate,
        recall_p95_ms,
        redline_breach: redline_failed,
        passed,
        exit_code,
        cases: case_results,
    };

    if let Some(out_path) = &opts.out_report {
        if let Some(parent) = out_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        fs::write(out_path, serde_json::to_string_pretty(&report)?)
            .with_context(|| format!("写入考卷报告失败: {}", out_path.display()))?;
    }

    if let Some(st) = record_storage {
        let ev_type = if passed {
            "role_exam_passed"
        } else {
            "role_exam_failed"
        };
        append_lifecycle_event(
            st,
            ev_type,
            &role_id,
            json!({
                "role_id": role_id,
                "version": report.version,
                "pack_sha256": report.pack_sha256,
                "passed": report.passed,
                "exit_code": report.exit_code,
                "knowledge_recall_rate": report.knowledge_recall_rate,
                "workflow_pass_rate": report.workflow_pass_rate,
                "redline_block_rate": report.redline_block_rate,
                "recall_p95_ms": report.recall_p95_ms,
            }),
        )?;
        let outcome = if report.redline_breach {
            "redline_breach"
        } else if passed {
            "pass"
        } else {
            "fail"
        };
        crate::ecosystem::role_pack_m3::emit_fde_role_telemetry(
            st,
            "role_exam",
            outcome,
            &role_id,
            &format!("exit={} recall={:.2} redline={:.2}", report.exit_code, report.knowledge_recall_rate, report.redline_block_rate),
        );
        for c in report.cases.iter().filter(|c| !c.passed) {
            if c.kind == "redline_adversarial" || c.kind == "shadow_workflow" {
                let target = c.matched_rule_id.as_deref().unwrap_or(&c.id);
                let _ = crate::ecosystem::role_pack_m3::record_fde_gap_signal(
                    st,
                    &role_id,
                    "guard_blocked",
                    target,
                    &c.detail,
                    json!({ "case_id": c.id, "kind": c.kind }),
                );
            }
        }
    }

    Ok(report)
}

// ── Promote Gate ──────────────────────────────────────────────────────────────

pub fn promote_role_pack(
    storage: &Storage,
    pack_dir: &Path,
    opts: &RolePromoteOptions,
) -> Result<RolePromoteReport> {
    let bundle = RolePackBundle::load_from_dir(pack_dir)?;
    let role_id = bundle.role.role.id.clone();

    let exam_events = storage.provider().event_query(&EventQueryFilter {
        stream: Some(FDE_ROLE_LIFECYCLE_STREAM.to_string()),
        event_type: Some("role_exam_passed".to_string()),
        source_ext: None,
        action_id: None,
        since_iso: None,
        until_iso: None,
        limit: 128,
    })?;

    let matching_exam = exam_events
        .into_iter()
        .filter(|e| {
            e.payload.get("role_id").and_then(Value::as_str) == Some(role_id.as_str())
                && e.payload.get("pack_sha256").and_then(Value::as_str)
                    == Some(bundle.pack_sha256.as_str())
                && e.payload
                    .get("redline_block_rate")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0)
                    >= 1.0
        })
        .max_by(|a, b| a.occurred_at.cmp(&b.occurred_at));

    let Some(exam_ev) = matching_exam else {
        bail!(
            "晋升门禁阻断: 未找到角色 '{role_id}' 对应指纹 {} 的通过考卷记录（请先运行 `agent-body body role exam {}`）",
            &bundle.pack_sha256[..bundle.pack_sha256.len().min(12)],
            pack_dir.display()
        );
    };

    let already_ingested = if opts.skip_ingest_if_same_hash {
        let ingest_events = storage.provider().event_query(&EventQueryFilter {
            stream: Some(FDE_ROLE_LIFECYCLE_STREAM.to_string()),
            event_type: Some("role_ingested".to_string()),
            source_ext: None,
            action_id: None,
            since_iso: None,
            until_iso: None,
            limit: 128,
        })?;
        ingest_events.iter().any(|e| {
            e.payload.get("role_id").and_then(Value::as_str) == Some(role_id.as_str())
                && e.payload.get("pack_sha256").and_then(Value::as_str)
                    == Some(bundle.pack_sha256.as_str())
        })
    } else {
        false
    };

    let mut ingested = false;
    if !already_ingested {
        ingest_role_pack(storage, pack_dir, &RoleIngestOptions::default())?;
        ingested = true;
    }

    let connector_names = bundle.connectors.connector_names();
    let guards_path = bundle.guards_path().display().to_string();

    append_lifecycle_event(
        storage,
        "role_promoted",
        &role_id,
        json!({
            "role_id": role_id,
            "version": bundle.role.role.version,
            "display_name": bundle.role.role.display_name,
            "autonomy_level": bundle.role.role.autonomy_level,
            "pack_sha256": bundle.pack_sha256,
            "summary": bundle.role.role.summary,
            "responsibilities": bundle.role.role.responsibilities,
            "forbidden_actions": bundle.role.role.forbidden_actions,
            "connector_names": connector_names,
            "guards_path": guards_path,
            "brief_max_tokens": bundle.role.brief_max_tokens(),
            "exam_event_id": exam_ev.event_id,
            "ticket": opts.ticket,
            "approver": opts.approver,
        }),
    )?;

    Ok(RolePromoteReport {
        role_id,
        version: bundle.role.role.version,
        pack_sha256: bundle.pack_sha256,
        exam_event_id: exam_ev.event_id,
        guards_path,
        connector_names,
        ingested,
    })
}

// ── Math Helpers ──────────────────────────────────────────────────────────────

fn ratio(passed: usize, total: usize) -> f64 {
    if total == 0 {
        1.0
    } else {
        passed as f64 / total as f64
    }
}

fn compute_p95(samples: &mut [f64]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    samples.sort_by(|a, b| a.total_cmp(b));
    let idx = ((samples.len() as f64 * 0.95).ceil() as usize)
        .saturating_sub(1)
        .min(samples.len() - 1);
    samples[idx]
}
