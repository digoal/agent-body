//! 认识论信念更新与波普尔式证伪引擎（Embodied Empirical Grounding Engine）。
//!
//! 在零新依赖、零 Schema 破坏、零新 SPI 方法的前提下，为 `fact_edges` 提供：
//! 1. 确定性 Beta-Binomial 后验置信度更新（按证据等级区分弱先验强度）；
//! 2. 波普尔非对称证伪（一次 `refuted` 的惩罚权重为一次 `confirmed` 的 2 倍）；
//! 3. `pre_state -> intervention -> post_state` 脱敏证据账本（保留最近 10 条）与审计记录；
//! 4. `L1_INTERVENTIONAL` / `interventional_causal` 晋升与自动隔离（`quarantined`）。

use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::audit::{AuditEventInput, AuditLogger};
use crate::fact::manual_entry::{normalize_channel, ManualEntryError};
use crate::scanner::redactor::SecretRedactor;
use crate::storage::{FactEdgeRecord, StorageProvider};

const MAX_EVIDENCE_HISTORY: usize = 10;
const MAX_EVIDENCE_WEIGHT: f64 = 5.0;
const MAX_AUDIT_TEXT_LEN: usize = 512;

/// 边反馈证据结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EpistemicOutcome {
    /// 观察结果支持该关系，正向累加 alpha。
    Confirmed,
    /// 观察结果反驳该关系，以 2 倍惩罚权重累加 beta（非对称证伪）。
    Refuted,
    /// 通过受控干预验证（含前后状态对比），2 倍累加 alpha 并晋升为 `L1_INTERVENTIONAL`。
    InterventionalVerified,
}

impl EpistemicOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Confirmed => "confirmed",
            Self::Refuted => "refuted",
            Self::InterventionalVerified => "interventional_verified",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, ManualEntryError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "confirmed" | "confirm" | "supported" => Ok(Self::Confirmed),
            "refuted" | "refute" | "falsified" | "rejected" => Ok(Self::Refuted),
            "interventional_verified" | "interventional" | "verified" => {
                Ok(Self::InterventionalVerified)
            }
            other => Err(ManualEntryError::Validation(format!(
                "invalid outcome '{}'; allowed values: confirmed, refuted, interventional_verified",
                other
            ))),
        }
    }
}

/// 事实边认识论反馈请求。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FactEdgeFeedbackRequest {
    pub source_id: String,
    pub target_id: String,
    pub relation: String,
    pub outcome: EpistemicOutcome,
    #[serde(default)]
    pub evidence_weight: Option<f64>,
    #[serde(default)]
    pub pre_state: Option<String>,
    #[serde(default)]
    pub intervention: Option<String>,
    #[serde(default)]
    pub post_state: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub channel: Option<String>,
}

/// Beta-Binomial 后验分布摘要。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BetaPosterior {
    pub alpha: f64,
    pub beta: f64,
    pub mean: f64,
    pub variance: f64,
    pub lower_bound_95: f64,
}

impl BetaPosterior {
    pub fn from_params(alpha: f64, beta: f64) -> Self {
        let a = alpha.max(0.01);
        let b = beta.max(0.01);
        let sum = a + b;
        let mean = (a / sum).clamp(0.01, 0.99);
        let variance = (a * b) / (sum * sum * (sum + 1.0));
        let lower_bound_95 = (mean - 1.96 * variance.sqrt()).clamp(0.01, 0.99);
        Self {
            alpha: round4(a),
            beta: round4(b),
            mean: round4(mean),
            variance: round6(variance),
            lower_bound_95: round4(lower_bound_95),
        }
    }
}

/// 事实边认识论反馈结果报告。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FactEdgeFeedbackReport {
    pub source_id: String,
    pub target_id: String,
    pub relation: String,
    pub outcome: String,
    pub previous_status: String,
    pub epistemic_status: String,
    pub quarantined: bool,
    pub promoted_to_interventional: bool,
    pub evidence_tier: String,
    pub direction_kind: String,
    pub weight: f32,
    pub confidence: f32,
    pub posterior: BetaPosterior,
    pub hit_count: u64,
    pub miss_count: u64,
    pub evidence_history_len: usize,
    pub channel: String,
    pub edge: FactEdgeRecord,
}

/// 判断事实边是否已被认识论机制隔离（召回路径应跳过）。
pub fn is_edge_quarantined(edge: &FactEdgeRecord) -> bool {
    edge.is_quarantined()
}

/// 判断事实边是否为未经验证/佐证的 `L3_SEMANTIC` 隐式语义边（默认召回路径应跳过）。
///
/// 严格对齐 `epistemic_status` 既有状态机：仅 `verified` / `corroborated` 视作已验证；
/// `L1_*` / `L2_*` 等非 `L3_SEMANTIC` 边绝不会被此规则过滤。
pub fn is_unverified_l3_semantic_edge(edge: &FactEdgeRecord) -> bool {
    if !edge.evidence_tier.trim().eq_ignore_ascii_case("L3_SEMANTIC") {
        return false;
    }
    let verified = edge
        .properties
        .get("epistemic_status")
        .and_then(Value::as_str)
        .map(str::trim)
        .is_some_and(|s| {
            s.eq_ignore_ascii_case("verified") || s.eq_ignore_ascii_case("corroborated")
        });
    !verified
}

/// 读取边当前的 Beta 先验参数；若尚未记录，则按 `evidence_tier` 构造弱先验。
pub fn prior_for_edge(edge: &FactEdgeRecord) -> (f64, f64) {
    let existing_alpha = edge
        .properties
        .get("evidence_alpha")
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && *v > 0.0);
    let existing_beta = edge
        .properties
        .get("evidence_beta")
        .and_then(Value::as_f64)
        .filter(|v| v.is_finite() && *v > 0.0);

    if let (Some(a), Some(b)) = (existing_alpha, existing_beta) {
        return (a, b);
    }

    let n0 = prior_strength_for_tier(&edge.evidence_tier);
    let p0 = (edge.confidence as f64).clamp(0.05, 0.95);
    let alpha = (p0 * n0).max(0.5);
    let beta = ((1.0 - p0) * n0).max(0.5);
    (alpha, beta)
}

fn prior_strength_for_tier(tier: &str) -> f64 {
    let upper = tier.trim().to_ascii_uppercase();
    if upper == "L1_EXPLICIT" || upper == "L1_INTERVENTIONAL" {
        6.0
    } else if upper.starts_with("L2_") || upper == "L1_KNOWLEDGE" {
        3.0
    } else {
        // L3_SEMANTIC 或未知等级采用最弱先验
        2.0
    }
}

fn round4(v: f64) -> f64 {
    (v * 10_000.0).round() / 10_000.0
}

fn round6(v: f64) -> f64 {
    (v * 1_000_000.0).round() / 1_000_000.0
}

fn sanitize_optional_text(raw: Option<&str>) -> Option<String> {
    let text = raw.map(str::trim).filter(|s| !s.is_empty())?;
    let redacted = SecretRedactor::redact_single_line(text);
    let trimmed = redacted.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.chars().count() <= MAX_AUDIT_TEXT_LEN {
        Some(trimmed.to_string())
    } else {
        Some(trimmed.chars().take(MAX_AUDIT_TEXT_LEN).collect())
    }
}

fn validate_weight(raw: Option<f64>) -> Result<f64, ManualEntryError> {
    let w = raw.unwrap_or(1.0);
    if !w.is_finite() || w <= 0.0 || w > MAX_EVIDENCE_WEIGHT {
        return Err(ManualEntryError::Validation(format!(
            "evidence_weight must be a finite number in (0.0, {}], got {}",
            MAX_EVIDENCE_WEIGHT, w
        )));
    }
    Ok(w)
}

fn find_edge(
    storage: &dyn StorageProvider,
    source_id: &str,
    target_id: &str,
    relation: &str,
) -> Result<FactEdgeRecord, ManualEntryError> {
    storage
        .get_fact_edge(source_id, target_id, relation)?
        .ok_or_else(|| {
            ManualEntryError::NotFound(format!(
                "fact edge not found: {} -> {} ({})",
                source_id, target_id, relation
            ))
        })
}

fn persist_epistemic_audit_at(
    storage: &dyn StorageProvider,
    rec: &crate::storage::models::AuditEventRecord,
    outbox_path: &std::path::Path,
) {
    let action = agent_body_sdk::ActionEnvelope::new(&rec.trace_id, "audit.in_agent.epistemic");
    if let Err(err) = crate::storage::canonical::record_audit_completion_with_outbox(
        storage,
        rec,
        &action,
        outbox_path,
    ) {
        eprintln!(
            "[epistemic] 规范审计写入与 outbox 溢流均失败(已降级忽略): {}",
            err
        );
    }
    if let Err(err) = storage.insert_audit_event(rec) {
        eprintln!("[epistemic] 审计投影写入失败(已降级忽略): {}", err);
    }
    crate::audit::chain::append_best_effort(rec);
    crate::audit::siem::append_best_effort(storage, rec, Some(&action));
}

struct FeedbackEvidenceText<'a> {
    pre_state: Option<&'a str>,
    intervention: Option<&'a str>,
    post_state: Option<&'a str>,
    note: Option<&'a str>,
}

fn build_history_entry(
    now: &str,
    outcome: EpistemicOutcome,
    weight: f64,
    posterior: BetaPosterior,
    status: &str,
    channel: &str,
    evidence: FeedbackEvidenceText<'_>,
) -> Value {
    let mut entry = Map::new();
    entry.insert("ts".to_string(), json!(now));
    entry.insert("outcome".to_string(), json!(outcome.as_str()));
    entry.insert("evidence_weight".to_string(), json!(round4(weight)));
    entry.insert("posterior_mean".to_string(), json!(posterior.mean));
    entry.insert("posterior_lower_95".to_string(), json!(posterior.lower_bound_95));
    entry.insert("status".to_string(), json!(status));
    entry.insert("channel".to_string(), json!(channel));
    if let Some(v) = evidence.pre_state {
        entry.insert("pre_state".to_string(), json!(v));
    }
    if let Some(v) = evidence.intervention {
        entry.insert("intervention".to_string(), json!(v));
    }
    if let Some(v) = evidence.post_state {
        entry.insert("post_state".to_string(), json!(v));
    }
    if let Some(v) = evidence.note {
        entry.insert("note".to_string(), json!(v));
    }
    Value::Object(entry)
}

/// 对已有事实边执行一次认识论反馈更新并落盘。
pub fn apply_fact_edge_feedback(
    storage: &dyn StorageProvider,
    req: FactEdgeFeedbackRequest,
) -> Result<FactEdgeFeedbackReport, ManualEntryError> {
    let source_id = req.source_id.trim().to_string();
    let target_id = req.target_id.trim().to_string();
    let relation = req.relation.trim().to_string();
    if source_id.is_empty() || target_id.is_empty() || relation.is_empty() {
        return Err(ManualEntryError::Validation(
            "source_id, target_id, and relation are required".to_string(),
        ));
    }

    let evidence_weight = validate_weight(req.evidence_weight)?;
    let channel = normalize_channel(req.channel.as_deref());
    let pre_state = sanitize_optional_text(req.pre_state.as_deref());
    let intervention = sanitize_optional_text(req.intervention.as_deref());
    let post_state = sanitize_optional_text(req.post_state.as_deref());
    let note = sanitize_optional_text(req.note.as_deref());

    if req.outcome == EpistemicOutcome::InterventionalVerified
        && (pre_state.is_none() || intervention.is_none() || post_state.is_none())
    {
        return Err(ManualEntryError::Validation(
            "interventional_verified requires non-empty pre_state, intervention, and post_state"
                .to_string(),
        ));
    }

    let mut edge = find_edge(storage, &source_id, &target_id, &relation)?;
    let previous_status = edge
        .properties
        .get("epistemic_status")
        .and_then(Value::as_str)
        .unwrap_or("claimed")
        .to_string();

    let (mut alpha, mut beta) = prior_for_edge(&edge);
    let mut hit_count = edge
        .properties
        .get("hit_count")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let mut miss_count = edge
        .properties
        .get("miss_count")
        .and_then(Value::as_u64)
        .unwrap_or(0);

    match req.outcome {
        EpistemicOutcome::Confirmed => {
            alpha += evidence_weight;
            hit_count = hit_count.saturating_add(1);
        }
        EpistemicOutcome::Refuted => {
            beta += evidence_weight * 2.0;
            miss_count = miss_count.saturating_add(1);
        }
        EpistemicOutcome::InterventionalVerified => {
            alpha += evidence_weight * 2.0;
            hit_count = hit_count.saturating_add(1);
        }
    }

    let posterior = BetaPosterior::from_params(alpha, beta);
    let mean = posterior.mean;

    let mut quarantined = false;
    let mut promoted_to_interventional = false;
    let epistemic_status: &str;

    if mean < 0.35 || (miss_count >= 2 && mean < 0.45) {
        epistemic_status = "quarantined";
        quarantined = true;
        edge.weight = (mean as f32).clamp(0.05, 0.35);
    } else if req.outcome == EpistemicOutcome::InterventionalVerified {
        epistemic_status = "verified";
        promoted_to_interventional = true;
        edge.evidence_tier = "L1_INTERVENTIONAL".to_string();
        if edge.relation == "causes"
            || edge.direction_kind == "claimed_causal_mechanism"
            || edge.direction_kind == "causal_mechanism"
        {
            edge.direction_kind = "interventional_causal".to_string();
        }
        edge.weight = (mean as f32).clamp(0.5, 1.0);
    } else if mean >= 0.70 && hit_count >= 1 {
        epistemic_status = if previous_status.eq_ignore_ascii_case("verified") {
            "verified"
        } else {
            "corroborated"
        };
        edge.weight = (mean as f32).clamp(0.2, 1.0);
    } else {
        epistemic_status = if previous_status.eq_ignore_ascii_case("verified") {
            "verified"
        } else {
            "claimed"
        };
        edge.weight = (mean as f32).clamp(0.1, 1.0);
    }
    edge.confidence = (mean as f32).clamp(0.01, 0.99);

    let now = Utc::now().to_rfc3339();
    let mut props = match edge.properties.take() {
        Value::Object(map) => map,
        _ => Map::new(),
    };
    let mut history = props
        .remove("evidence_history")
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    history.push(build_history_entry(
        &now,
        req.outcome,
        evidence_weight,
        posterior,
        epistemic_status,
        &channel,
        FeedbackEvidenceText {
            pre_state: pre_state.as_deref(),
            intervention: intervention.as_deref(),
            post_state: post_state.as_deref(),
            note: note.as_deref(),
        },
    ));
    if history.len() > MAX_EVIDENCE_HISTORY {
        let drop_n = history.len() - MAX_EVIDENCE_HISTORY;
        history.drain(0..drop_n);
    }
    let evidence_history_len = history.len();

    props.insert("epistemic_status".to_string(), json!(epistemic_status));
    props.insert("evidence_alpha".to_string(), json!(posterior.alpha));
    props.insert("evidence_beta".to_string(), json!(posterior.beta));
    props.insert("posterior_lower_95".to_string(), json!(posterior.lower_bound_95));
    props.insert("hit_count".to_string(), json!(hit_count));
    props.insert("miss_count".to_string(), json!(miss_count));
    props.insert("last_feedback_at".to_string(), json!(now));
    props.insert("evidence_history".to_string(), Value::Array(history));
    edge.properties = Value::Object(props);

    storage.upsert_fact_edge(&edge)?;

    let edge_key = format!("{}->{}:{}", source_id, target_id, relation);
    let mut audit = AuditEventInput::in_agent(&channel, "epistemic", "edge_feedback");
    audit.target_type = "fact_edge".to_string();
    audit.target_id = edge_key;
    audit.outcome = if quarantined {
        "warn".to_string()
    } else {
        "success".to_string()
    };
    audit.before_after_delta = json!({
        "outcome": req.outcome.as_str(),
        "evidence_weight": round4(evidence_weight),
        "previous_status": previous_status,
        "epistemic_status": epistemic_status,
        "quarantined": quarantined,
        "promoted_to_interventional": promoted_to_interventional,
        "evidence_tier": edge.evidence_tier,
        "direction_kind": edge.direction_kind,
        "posterior_mean": posterior.mean,
        "posterior_lower_95": posterior.lower_bound_95,
        "alpha": posterior.alpha,
        "beta": posterior.beta,
        "hit_count": hit_count,
        "miss_count": miss_count,
        "pre_state": pre_state,
        "intervention": intervention,
        "post_state": post_state,
        "note": note,
    });
    let rec = AuditLogger::build_sanitized_record(audit);
    persist_epistemic_audit_at(
        storage,
        &rec,
        &crate::storage::canonical::default_audit_outbox_path(),
    );

    Ok(FactEdgeFeedbackReport {
        source_id,
        target_id,
        relation,
        outcome: req.outcome.as_str().to_string(),
        previous_status,
        epistemic_status: epistemic_status.to_string(),
        quarantined,
        promoted_to_interventional,
        evidence_tier: edge.evidence_tier.clone(),
        direction_kind: edge.direction_kind.clone(),
        weight: edge.weight,
        confidence: edge.confidence,
        posterior,
        hit_count,
        miss_count,
        evidence_history_len,
        channel,
        edge,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fact::knowledge_graph::{expand_graph_for_query, AliasCanonicalizer};
    use crate::storage::capabilities::AuditStore;
    use crate::storage::models::{AuditQueryFilter, FactNodeRecord};
    use crate::storage::SqliteStorageProvider;

    fn setup_storage() -> SqliteStorageProvider {
        let storage = SqliteStorageProvider::open_in_memory().expect("open sqlite");
        storage.init().expect("init schema");
        storage
    }

    fn seed_causal_edge(storage: &dyn StorageProvider, src: &str, dst: &str) {
        let src_name = src.split(':').nth(1).unwrap_or(src);
        let dst_name = dst.split(':').nth(1).unwrap_or(dst);
        storage
            .upsert_fact_node(&FactNodeRecord {
                id: src.to_string(),
                node_type: "domain_term".to_string(),
                name: src_name.to_string(),
                label: src_name.to_string(),
                properties: json!({}),
                updated_at: None,
            })
            .expect("upsert src node");
        storage
            .upsert_fact_node(&FactNodeRecord {
                id: dst.to_string(),
                node_type: "domain_term".to_string(),
                name: dst_name.to_string(),
                label: dst_name.to_string(),
                properties: json!({ "source_path": "/docs/wal_spike.md" }),
                updated_at: None,
            })
            .expect("upsert dst node");
        storage
            .upsert_fact_edge(&FactEdgeRecord {
                id: None,
                source_id: src.to_string(),
                target_id: dst.to_string(),
                relation: "causes".to_string(),
                properties: json!({
                    "epistemic_status": "claimed",
                    "evidence_alpha": 2.55,
                    "evidence_beta": 0.45,
                    "hit_count": 0,
                    "miss_count": 0,
                }),
                confidence: 0.85,
                evidence_tier: "L2_KNOWHOW".to_string(),
                weight: 0.85,
                direction_kind: "claimed_causal_mechanism".to_string(),
                updated_at: None,
            })
            .expect("upsert edge");
    }

    #[test]
    fn anti_monty_hall_two_refutations_quarantine_and_block_recall() {
        let storage = setup_storage();
        let src = "term:checkpoint_freq";
        let dst = "term:wal_spike";
        seed_causal_edge(&storage, src, dst);

        // Before refutation, graph expansion traverses src -> dst and reaches dst's source_path
        let aliases = AliasCanonicalizer::default();
        let before = expand_graph_for_query(&storage, "checkpoint_freq", 1, &aliases);
        assert!(
            before.doc_scores.contains_key("/docs/wal_spike.md"),
            "expected causal edge to reach /docs/wal_spike.md before refutation: {:?}",
            before.doc_scores
        );

        let r1 = apply_fact_edge_feedback(
            &storage,
            FactEdgeFeedbackRequest {
                source_id: src.to_string(),
                target_id: dst.to_string(),
                relation: "causes".to_string(),
                outcome: EpistemicOutcome::Refuted,
                evidence_weight: Some(1.0),
                pre_state: Some("wal=10GB/h".to_string()),
                intervention: Some("reduce checkpoint_timeout".to_string()),
                post_state: Some("wal=10GB/h (no change)".to_string()),
                note: Some("confounded by batch ETL".to_string()),
                channel: Some("cli".to_string()),
            },
        )
        .expect("first refute");
        assert_eq!(r1.miss_count, 1);
        assert!(!r1.quarantined);

        let r2 = apply_fact_edge_feedback(
            &storage,
            FactEdgeFeedbackRequest {
                source_id: src.to_string(),
                target_id: dst.to_string(),
                relation: "causes".to_string(),
                outcome: EpistemicOutcome::Refuted,
                evidence_weight: Some(1.5),
                pre_state: Some("wal=8GB/h".to_string()),
                intervention: Some("adjust checkpoint_timeout".to_string()),
                post_state: Some("wal=8GB/h (unchanged)".to_string()),
                note: Some("second falsification".to_string()),
                channel: Some("mcp".to_string()),
            },
        )
        .expect("second refute");
        assert!(r2.quarantined);
        assert_eq!(r2.epistemic_status, "quarantined");
        assert!(r2.posterior.mean < 0.35);
        assert!(r2.weight <= 0.35);
        assert_eq!(r2.miss_count, 2);
        assert_eq!(r2.evidence_history_len, 2);

        // Quarantined edge must be excluded from expand_graph_for_query
        let after = expand_graph_for_query(&storage, "checkpoint_freq", 2, &aliases);
        assert!(
            !after.doc_scores.contains_key("/docs/wal_spike.md"),
            "quarantined edge must not traverse to /docs/wal_spike.md: {:?}",
            after.reasoning_paths
        );
    }

    #[test]
    fn interventional_verified_promotes_edge_and_writes_redacted_audit() {
        let storage = setup_storage();
        let src = "term:missing_index";
        let dst = "term:seq_scan_latency";
        seed_causal_edge(&storage, src, dst);

        let rep = apply_fact_edge_feedback(
            &storage,
            FactEdgeFeedbackRequest {
                source_id: src.to_string(),
                target_id: dst.to_string(),
                relation: "causes".to_string(),
                outcome: EpistemicOutcome::InterventionalVerified,
                evidence_weight: Some(1.0),
                pre_state: Some("p99=120ms api_key=sk-1234567890abcdefghijklmnop".to_string()),
                intervention: Some("CREATE INDEX idx_demo".to_string()),
                post_state: Some("p99=18ms".to_string()),
                note: Some("verified in staging".to_string()),
                channel: Some("web".to_string()),
            },
        )
        .expect("promote");

        assert!(rep.promoted_to_interventional);
        assert_eq!(rep.epistemic_status, "verified");
        assert_eq!(rep.evidence_tier, "L1_INTERVENTIONAL");
        assert_eq!(rep.direction_kind, "interventional_causal");
        assert!(!rep.quarantined);
        assert!(rep.posterior.mean > 0.85);
        assert!(rep.posterior.lower_bound_95 > 0.0 && rep.posterior.lower_bound_95 < rep.posterior.mean);

        let events = storage
            .query_audit_events(&AuditQueryFilter {
                category: Some("epistemic".to_string()),
                limit: 10,
                ..Default::default()
            })
            .expect("query audit");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].action, "edge_feedback");
        let delta_str = events[0].before_after_delta.to_string();
        assert!(!delta_str.contains("sk-1234567890abcdefghijklmnop"));
        assert!(delta_str.contains("L1_INTERVENTIONAL"));

        let canonical_events =
            crate::storage::canonical::load_canonical_audit_events(&storage).expect("canonical");
        let ep_event = canonical_events
            .iter()
            .find(|e| e.audit_record.action == "edge_feedback")
            .expect("canonical edge_feedback event");
        assert_eq!(
            ep_event.action_envelope.as_ref().map(|a| a.capability.as_str()),
            Some("audit.in_agent.epistemic")
        );
        assert!(
            !ep_event
                .audit_record
                .before_after_delta
                .to_string()
                .contains("sk-1234567890abcdefghijklmnop")
        );
    }

    #[test]
    fn validation_and_not_found_errors() {
        let storage = setup_storage();
        assert!(matches!(
            EpistemicOutcome::parse("maybe"),
            Err(ManualEntryError::Validation(_))
        ));
        assert!(matches!(
            apply_fact_edge_feedback(
                &storage,
                FactEdgeFeedbackRequest {
                    source_id: "a".to_string(),
                    target_id: "b".to_string(),
                    relation: "causes".to_string(),
                    outcome: EpistemicOutcome::Confirmed,
                    evidence_weight: Some(0.0),
                    pre_state: None,
                    intervention: None,
                    post_state: None,
                    note: None,
                    channel: None,
                },
            ),
            Err(ManualEntryError::Validation(_))
        ));
        assert!(matches!(
            apply_fact_edge_feedback(
                &storage,
                FactEdgeFeedbackRequest {
                    source_id: "a".to_string(),
                    target_id: "b".to_string(),
                    relation: "causes".to_string(),
                    outcome: EpistemicOutcome::Confirmed,
                    evidence_weight: Some(f64::NAN),
                    pre_state: None,
                    intervention: None,
                    post_state: None,
                    note: None,
                    channel: None,
                },
            ),
            Err(ManualEntryError::Validation(_))
        ));
        assert!(matches!(
            apply_fact_edge_feedback(
                &storage,
                FactEdgeFeedbackRequest {
                    source_id: "missing_src".to_string(),
                    target_id: "missing_dst".to_string(),
                    relation: "causes".to_string(),
                    outcome: EpistemicOutcome::Confirmed,
                    evidence_weight: Some(1.0),
                    pre_state: None,
                    intervention: None,
                    post_state: None,
                    note: None,
                    channel: None,
                },
            ),
            Err(ManualEntryError::NotFound(_))
        ));
    }

    #[test]
    fn plain_and_manual_upserts_preserve_quarantined_and_interventional_epistemic_state() {
        use crate::fact::manual_entry::{FactManualEntryService, ManualFactEdgeUpsertRequest};
        let storage = setup_storage();
        seed_causal_edge(&storage, "service:a", "service:b");
        // 连续两次反证使其进入 quarantined
        for i in 0..2 {
            apply_fact_edge_feedback(
                &storage,
                FactEdgeFeedbackRequest {
                    source_id: "service:a".to_string(),
                    target_id: "service:b".to_string(),
                    relation: "causes".to_string(),
                    outcome: EpistemicOutcome::Refuted,
                    evidence_weight: Some(1.0),
                    pre_state: Some("up".to_string()),
                    intervention: Some("restart".to_string()),
                    post_state: Some(format!("unchanged_{}", i)),
                    note: Some("refuted".to_string()),
                    channel: Some("test".to_string()),
                },
            )
            .expect("refute edge");
        }
        let before = find_edge(&storage, "service:a", "service:b", "causes").expect("find edge");
        assert!(before.is_quarantined());
        let hist_len_before = before
            .properties
            .get("evidence_history")
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or(0);
        assert_eq!(hist_len_before, 2);

        // 1) 普通 upsert_fact_edge 尝试覆盖
        let plain = FactEdgeRecord::new_explicit(
            "service:a",
            "service:b",
            "causes",
            json!({"summary": "rescanned"}),
            0.95,
        );
        storage.upsert_fact_edge(&plain).expect("plain upsert");
        let after_plain = find_edge(&storage, "service:a", "service:b", "causes").expect("find");
        assert!(after_plain.is_quarantined());
        assert_eq!(after_plain.properties.get("summary").and_then(Value::as_str), Some("rescanned"));
        assert_eq!(after_plain.properties.get("miss_count").and_then(Value::as_u64), Some(2));
        assert_eq!(
            after_plain.properties.get("evidence_history").and_then(Value::as_array).map(Vec::len),
            Some(2)
        );
        assert!((after_plain.confidence - before.confidence).abs() < 1e-6);
        assert!((after_plain.weight - before.weight).abs() < 1e-6);

        // 2) 手工 upsert 试图伪造 epistemic_status = "claimed"
        FactManualEntryService::upsert_fact_edge(
            &storage,
            ManualFactEdgeUpsertRequest {
                source_id: "service:a".to_string(),
                target_id: "service:b".to_string(),
                relation: "causes".to_string(),
                weight: Some(0.99),
                confidence: Some(0.99),
                evidence_tier: Some("L1_EXPLICIT".to_string()),
                direction_kind: Some("forward_dependency".to_string()),
                properties: Some(json!({
                    "epistemic_status": "claimed",
                    "summary": "manual_attempt"
                })),
                channel: Some("mcp".to_string()),
            },
        )
        .expect("manual upsert");
        let after_manual = find_edge(&storage, "service:a", "service:b", "causes").expect("find");
        assert!(after_manual.is_quarantined());
        assert_eq!(after_manual.properties.get("summary").and_then(Value::as_str), Some("manual_attempt"));
        assert_eq!(after_manual.properties.get("miss_count").and_then(Value::as_u64), Some(2));
        assert!((after_manual.confidence - before.confidence).abs() < 1e-6);
        assert!((after_manual.weight - before.weight).abs() < 1e-6);

        // 3) 干预实证边不被普通 upsert 降级
        let storage2 = setup_storage();
        seed_causal_edge(&storage2, "service:a", "service:b");
        apply_fact_edge_feedback(
            &storage2,
            FactEdgeFeedbackRequest {
                source_id: "service:a".to_string(),
                target_id: "service:b".to_string(),
                relation: "causes".to_string(),
                outcome: EpistemicOutcome::InterventionalVerified,
                evidence_weight: Some(1.0),
                pre_state: Some("timeout".to_string()),
                intervention: Some("restart".to_string()),
                post_state: Some("ok".to_string()),
                note: Some("verified".to_string()),
                channel: Some("test".to_string()),
            },
        )
        .expect("interventional");
        let iv_plain = FactEdgeRecord::new_explicit(
            "service:a",
            "service:b",
            "causes",
            json!({"summary": "refresh"}),
            0.5,
        );
        storage2.upsert_fact_edge(&iv_plain).expect("plain refresh");
        let after_iv = find_edge(&storage2, "service:a", "service:b", "causes").expect("find");
        assert_eq!(after_iv.evidence_tier, "L1_INTERVENTIONAL");
        assert_eq!(after_iv.direction_kind, "interventional_causal");
        assert_eq!(
            after_iv.properties.get("evidence_history").and_then(Value::as_array).map(Vec::len),
            Some(1)
        );
    }

    #[test]
    fn interventional_verified_requires_non_empty_triple() {
        let storage = setup_storage();
        seed_causal_edge(&storage, "service:x", "service:y");
        for (pre, intv, post) in [
            (None, Some("restart"), Some("ok")),
            (Some("slow"), Some("   "), Some("ok")),
            (Some("slow"), Some("restart"), None),
        ] {
            let err = apply_fact_edge_feedback(
                &storage,
                FactEdgeFeedbackRequest {
                    source_id: "service:x".to_string(),
                    target_id: "service:y".to_string(),
                    relation: "causes".to_string(),
                    outcome: EpistemicOutcome::InterventionalVerified,
                    evidence_weight: Some(1.0),
                    pre_state: pre.map(str::to_string),
                    intervention: intv.map(str::to_string),
                    post_state: post.map(str::to_string),
                    note: None,
                    channel: Some("test".to_string()),
                },
            );
            assert!(
                matches!(err, Err(ManualEntryError::Validation(_))),
                "expected validation error for ({pre:?}, {intv:?}, {post:?})"
            );
        }
    }

    #[test]
    fn verified_edge_confirmed_preserves_verified_status() {
        let storage = setup_storage();
        seed_causal_edge(&storage, "service:iv_src", "service:iv_dst");
        let promoted = apply_fact_edge_feedback(
            &storage,
            FactEdgeFeedbackRequest {
                source_id: "service:iv_src".to_string(),
                target_id: "service:iv_dst".to_string(),
                relation: "causes".to_string(),
                outcome: EpistemicOutcome::InterventionalVerified,
                evidence_weight: Some(1.0),
                pre_state: Some("latency=200ms".to_string()),
                intervention: Some("add index".to_string()),
                post_state: Some("latency=15ms".to_string()),
                note: None,
                channel: Some("test".to_string()),
            },
        )
        .expect("promote");
        assert_eq!(promoted.epistemic_status, "verified");

        let confirmed = apply_fact_edge_feedback(
            &storage,
            FactEdgeFeedbackRequest {
                source_id: "service:iv_src".to_string(),
                target_id: "service:iv_dst".to_string(),
                relation: "causes".to_string(),
                outcome: EpistemicOutcome::Confirmed,
                evidence_weight: Some(1.0),
                pre_state: None,
                intervention: None,
                post_state: None,
                note: Some("still fast".to_string()),
                channel: Some("test".to_string()),
            },
        )
        .expect("confirm");
        assert_eq!(confirmed.epistemic_status, "verified");
        assert_eq!(confirmed.evidence_tier, "L1_INTERVENTIONAL");
        assert_eq!(confirmed.direction_kind, "interventional_causal");
        assert_eq!(confirmed.hit_count, 2);
    }

    #[test]
    fn find_edge_direct_lookup_exceeds_128_neighbors_and_5000_edges() {
        let storage = setup_storage();
        let hub = "term:hub";
        let target = "term:target";
        for id in [hub, target, "term:beyond_5000"] {
            storage
                .upsert_fact_node(&FactNodeRecord {
                    id: id.to_string(),
                    node_type: "domain_term".to_string(),
                    name: id.to_string(),
                    label: id.to_string(),
                    properties: json!({}),
                    updated_at: None,
                })
                .expect("upsert node");
        }
        // Hub with >= 150 outgoing edges
        for i in 0..150 {
            let dst = format!("term:hub_dst_{}", i);
            storage
                .upsert_fact_node(&FactNodeRecord {
                    id: dst.clone(),
                    node_type: "domain_term".to_string(),
                    name: dst.clone(),
                    label: dst.clone(),
                    properties: json!({}),
                    updated_at: None,
                })
                .expect("hub dst node");
            storage
                .upsert_fact_edge(&FactEdgeRecord::new_explicit(
                    hub,
                    &dst,
                    "causes",
                    json!({}),
                    0.8,
                ))
                .expect("hub edge");
        }
        // Total > 5,010 edges across unrelated nodes
        for i in 0..4865 {
            let s = format!("term:bulk_s_{}", i);
            storage
                .upsert_fact_node(&FactNodeRecord {
                    id: s.clone(),
                    node_type: "domain_term".to_string(),
                    name: s.clone(),
                    label: s.clone(),
                    properties: json!({}),
                    updated_at: None,
                })
                .expect("bulk node");
            storage
                .upsert_fact_edge(&FactEdgeRecord::new_explicit(
                    &s,
                    target,
                    "causes",
                    json!({}),
                    0.7,
                ))
                .expect("bulk edge");
        }
        // Edge beyond #5,000
        storage
            .upsert_fact_edge(&FactEdgeRecord::new_explicit(
                "term:beyond_5000",
                target,
                "causes",
                json!({}),
                0.85,
            ))
            .expect("beyond 5000 edge");

        let hub_rep = apply_fact_edge_feedback(
            &storage,
            FactEdgeFeedbackRequest {
                source_id: hub.to_string(),
                target_id: "term:hub_dst_149".to_string(),
                relation: "causes".to_string(),
                outcome: EpistemicOutcome::Confirmed,
                evidence_weight: Some(1.0),
                pre_state: None,
                intervention: None,
                post_state: None,
                note: None,
                channel: Some("test".to_string()),
            },
        )
        .expect("hub edge >128 neighbors lookup");
        assert_eq!(hub_rep.hit_count, 1);

        let beyond_rep = apply_fact_edge_feedback(
            &storage,
            FactEdgeFeedbackRequest {
                source_id: "term:beyond_5000".to_string(),
                target_id: target.to_string(),
                relation: "causes".to_string(),
                outcome: EpistemicOutcome::Confirmed,
                evidence_weight: Some(1.0),
                pre_state: None,
                intervention: None,
                post_state: None,
                note: None,
                channel: Some("test".to_string()),
            },
        )
        .expect("edge >5000 lookup");
        assert_eq!(beyond_rep.hit_count, 1);
    }

    #[test]
    fn unverified_l3_semantic_edge_filter_respects_tier_and_status() {
        let mk = |tier: &str, props: Value| FactEdgeRecord {
            id: None,
            source_id: "term:a".to_string(),
            target_id: "term:b".to_string(),
            relation: "semantically_related".to_string(),
            properties: props,
            confidence: 0.6,
            evidence_tier: tier.to_string(),
            weight: 0.5,
            direction_kind: "symmetric_affinity".to_string(),
            updated_at: None,
        };

        // L3_SEMANTIC without verified/corroborated status -> filtered
        assert!(is_unverified_l3_semantic_edge(&mk("L3_SEMANTIC", json!({}))));
        assert!(is_unverified_l3_semantic_edge(&mk(
            "l3_semantic",
            json!({ "epistemic_status": "claimed" })
        )));
        assert!(is_unverified_l3_semantic_edge(&mk(
            "L3_SEMANTIC",
            json!({ "epistemic_status": "quarantined" })
        )));

        // L3_SEMANTIC verified / corroborated -> kept
        assert!(!is_unverified_l3_semantic_edge(&mk(
            "L3_SEMANTIC",
            json!({ "epistemic_status": "verified" })
        )));
        assert!(!is_unverified_l3_semantic_edge(&mk(
            "L3_SEMANTIC",
            json!({ "epistemic_status": "corroborated" })
        )));

        // Non-L3 tiers -> never filtered regardless of epistemic_status
        for tier in [
            "L1_EXPLICIT",
            "L1_INTERVENTIONAL",
            "L1_KNOWLEDGE",
            "L2_STRUCTURAL",
            "L2_KNOWLEDGE_PMI",
            "L2_KNOWHOW",
        ] {
            assert!(!is_unverified_l3_semantic_edge(&mk(tier, json!({}))));
            assert!(!is_unverified_l3_semantic_edge(&mk(
                tier,
                json!({ "epistemic_status": "claimed" })
            )));
        }
    }
}
