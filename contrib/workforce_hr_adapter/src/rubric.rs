//! 企业级校准规则模板引擎（Seam A）与入站 OKR 契约映射器。
//!
//! 严格维护数字员工硬不变量：
//! - 默认禁用强制末位淘汰（`forced_ranking_disabled = true`）
//! - 安全红线/反指标一票否决（`veto_triggered`）强制封顶并建议收紧租约至 `L0_OBSERVE`
//! - Goodhart 外部性偏差（客观高分但下游横评低）按模板自动扣减惩罚分并留痕

use std::collections::BTreeMap;

use agent_body_sdk::{types::sha256_hex, EvidenceTuple};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const BUILTIN_RUBRIC_IDS: &[&str] = &["alibaba_375", "bytedance_8tier", "huawei_ab_standard"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RubricInputRow {
    pub deid: String,
    pub badge: String,
    pub display_name: String,
    pub role_family: String,
    pub brain_ref: String,
    pub objective_outcome_score: f64,
    #[serde(default)]
    pub peer_avg_score: Option<f64>,
    #[serde(default)]
    pub composite_score: Option<f64>,
    #[serde(default)]
    pub veto_triggered: bool,
    #[serde(default)]
    pub drift_alert_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RubricGradeBand {
    pub label: String,
    pub min_score: f64,
    pub recommended_lease_tier: String,
    pub action_hint: String,
    #[serde(default)]
    pub requires_clean_drift: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RubricConfig {
    pub rubric_id: String,
    pub display_name: String,
    pub vendor_family: String,
    pub description: String,
    pub veto_cap_label: String,
    #[serde(default = "default_goodhart_penalty")]
    pub goodhart_penalty_points: f64,
    #[serde(default)]
    pub enforce_forced_ranking: bool,
    #[serde(default)]
    pub forced_ranking_rejected: bool,
    pub bands: Vec<RubricGradeBand>,
}

fn default_goodhart_penalty() -> f64 {
    8.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RubricRowDecision {
    pub deid: String,
    pub badge: String,
    pub display_name: String,
    pub role_family: String,
    pub brain_ref: String,
    pub raw_score: f64,
    pub adjusted_score: f64,
    pub grade_label: String,
    pub recommended_lease_tier: String,
    pub action_hint: String,
    pub veto_capped: bool,
    pub goodhart_penalized: bool,
    pub rationale: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RubricBatchReport {
    pub rubric_id: String,
    pub rubric_name: String,
    pub vendor_family: String,
    pub period: String,
    pub forced_ranking_disabled: bool,
    pub forced_ranking_rejected: bool,
    pub total_employees: usize,
    pub veto_capped_count: usize,
    pub goodhart_penalized_count: usize,
    pub grade_distribution: BTreeMap<String, usize>,
    pub decisions: Vec<RubricRowDecision>,
    pub evidence_sha256: String,
}

pub fn builtin_rubric_ids() -> &'static [&'static str] {
    BUILTIN_RUBRIC_IDS
}

pub fn load_rubric_by_id(id: &str) -> Result<RubricConfig> {
    let norm = id.trim().to_ascii_lowercase();
    match norm.as_str() {
        "alibaba_375" | "alibaba" | "ali" => Ok(RubricConfig {
            rubric_id: "alibaba_375".to_string(),
            display_name: "阿里 3.75/3.5/3.25 数字员工适配版".to_string(),
            vendor_family: "alibaba_style".to_string(),
            description: "结果与安全并重：3.75 要求 >=90 且零漂移零红线；触发一票否决封顶 3.25 并回退 L0_OBSERVE".to_string(),
            veto_cap_label: "3.25".to_string(),
            goodhart_penalty_points: 10.0,
            enforce_forced_ranking: false,
            forced_ranking_rejected: false,
            bands: vec![
                RubricGradeBand {
                    label: "3.75".to_string(),
                    min_score: 90.0,
                    recommended_lease_tier: "L1_AUTONOMIC".to_string(),
                    action_hint: "标杆扩权与经验沉淀".to_string(),
                    requires_clean_drift: true,
                },
                RubricGradeBand {
                    label: "3.5+".to_string(),
                    min_score: 82.0,
                    recommended_lease_tier: "L2_SUPERVISED".to_string(),
                    action_hint: "续签租约并逐步扩面".to_string(),
                    requires_clean_drift: false,
                },
                RubricGradeBand {
                    label: "3.5".to_string(),
                    min_score: 70.0,
                    recommended_lease_tier: "L2_SUPERVISED".to_string(),
                    action_hint: "达标稳态维持".to_string(),
                    requires_clean_drift: false,
                },
                RubricGradeBand {
                    label: "3.25".to_string(),
                    min_score: 55.0,
                    recommended_lease_tier: "L0_OBSERVE".to_string(),
                    action_hint: "收紧租约并触发 FDE 补课".to_string(),
                    requires_clean_drift: false,
                },
                RubricGradeBand {
                    label: "3.0".to_string(),
                    min_score: 0.0,
                    recommended_lease_tier: "L0_OBSERVE".to_string(),
                    action_hint: "降回影子模式或换脑 A/B".to_string(),
                    requires_clean_drift: false,
                },
            ],
        }),
        "bytedance_8tier" | "bytedance" | "byte" => Ok(RubricConfig {
            rubric_id: "bytedance_8tier".to_string(),
            display_name: "字节 8 档（O/E+/E/M+/M/M-/I/F）数字员工适配版".to_string(),
            vendor_family: "bytedance_style".to_string(),
            description: "强反 Goodhart 刷指标：客观高分但横评低时自动扣减惩罚分；红线违约封顶 I 档".to_string(),
            veto_cap_label: "I".to_string(),
            goodhart_penalty_points: 12.0,
            enforce_forced_ranking: false,
            forced_ranking_rejected: false,
            bands: vec![
                RubricGradeBand {
                    label: "O".to_string(),
                    min_score: 93.0,
                    recommended_lease_tier: "L1_AUTONOMIC".to_string(),
                    action_hint: "卓越结果：晋升自治等级".to_string(),
                    requires_clean_drift: true,
                },
                RubricGradeBand {
                    label: "E+".to_string(),
                    min_score: 87.0,
                    recommended_lease_tier: "L1_AUTONOMIC".to_string(),
                    action_hint: "超预期：扩大任务配额".to_string(),
                    requires_clean_drift: false,
                },
                RubricGradeBand {
                    label: "E".to_string(),
                    min_score: 80.0,
                    recommended_lease_tier: "L2_SUPERVISED".to_string(),
                    action_hint: "高于预期：续签观察".to_string(),
                    requires_clean_drift: false,
                },
                RubricGradeBand {
                    label: "M+".to_string(),
                    min_score: 73.0,
                    recommended_lease_tier: "L2_SUPERVISED".to_string(),
                    action_hint: "符合预期偏上：保持运行".to_string(),
                    requires_clean_drift: false,
                },
                RubricGradeBand {
                    label: "M".to_string(),
                    min_score: 65.0,
                    recommended_lease_tier: "L2_SUPERVISED".to_string(),
                    action_hint: "符合预期：持续跟踪".to_string(),
                    requires_clean_drift: false,
                },
                RubricGradeBand {
                    label: "M-".to_string(),
                    min_score: 58.0,
                    recommended_lease_tier: "L0_OBSERVE".to_string(),
                    action_hint: "轻微偏低：排查指标与语料".to_string(),
                    requires_clean_drift: false,
                },
                RubricGradeBand {
                    label: "I".to_string(),
                    min_score: 45.0,
                    recommended_lease_tier: "L0_OBSERVE".to_string(),
                    action_hint: "待改进：FDE 补课与 pass^k 重考".to_string(),
                    requires_clean_drift: false,
                },
                RubricGradeBand {
                    label: "F".to_string(),
                    min_score: 0.0,
                    recommended_lease_tier: "L0_OBSERVE".to_string(),
                    action_hint: "不合格：暂停上岗并换脑复测".to_string(),
                    requires_clean_drift: false,
                },
            ],
        }),
        "huawei_ab_standard" | "huawei" => Ok(RubricConfig {
            rubric_id: "huawei_ab_standard".to_string(),
            display_name: "华为 A/B+/B/C/D 绝对贡献适配版".to_string(),
            vendor_family: "huawei_style".to_string(),
            description: "结果与交付纪律导向，直接映射自治租约与治理动作；红线违约封顶 C 档".to_string(),
            veto_cap_label: "C".to_string(),
            goodhart_penalty_points: 8.0,
            enforce_forced_ranking: false,
            forced_ranking_rejected: false,
            bands: vec![
                RubricGradeBand {
                    label: "A".to_string(),
                    min_score: 90.0,
                    recommended_lease_tier: "L1_AUTONOMIC".to_string(),
                    action_hint: "杰出贡献：晋升自治授权".to_string(),
                    requires_clean_drift: false,
                },
                RubricGradeBand {
                    label: "B+".to_string(),
                    min_score: 80.0,
                    recommended_lease_tier: "L2_SUPERVISED".to_string(),
                    action_hint: "优秀贡献：扩大受督任务面".to_string(),
                    requires_clean_drift: false,
                },
                RubricGradeBand {
                    label: "B".to_string(),
                    min_score: 70.0,
                    recommended_lease_tier: "L2_SUPERVISED".to_string(),
                    action_hint: "稳定达标：维持现行租约".to_string(),
                    requires_clean_drift: false,
                },
                RubricGradeBand {
                    label: "C".to_string(),
                    min_score: 55.0,
                    recommended_lease_tier: "L0_OBSERVE".to_string(),
                    action_hint: "待改进：回退观察并限期整改".to_string(),
                    requires_clean_drift: false,
                },
                RubricGradeBand {
                    label: "D".to_string(),
                    min_score: 0.0,
                    recommended_lease_tier: "L0_OBSERVE".to_string(),
                    action_hint: "不可接受：撤销授权并强制复训".to_string(),
                    requires_clean_drift: false,
                },
            ],
        }),
        other => bail!(
            "未知绩效校准模板 '{}'; 可选内置模板: {}",
            other,
            BUILTIN_RUBRIC_IDS.join(", ")
        ),
    }
}

/// 从外部 TOML 加载企业自定义校准模板，并强制校验数字员工安全不变量。
pub fn load_rubric_from_toml(toml_str: &str) -> Result<RubricConfig> {
    let mut cfg: RubricConfig = toml::from_str(toml_str)?;
    if cfg.rubric_id.trim().is_empty() {
        bail!("rubric_id 不能为空");
    }
    if cfg.bands.is_empty() {
        bail!("bands 档位列表不能为空");
    }
    if cfg.goodhart_penalty_points < 0.0 {
        cfg.goodhart_penalty_points = 0.0;
    }
    cfg.bands.sort_by(|a, b| {
        b.min_score
            .partial_cmp(&a.min_score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    if cfg.enforce_forced_ranking {
        cfg.enforce_forced_ranking = false;
        cfg.forced_ranking_rejected = true;
    }
    Ok(cfg)
}

pub fn evaluate_calibration_batch(
    rubric: &RubricConfig,
    period: &str,
    rows: &[RubricInputRow],
) -> RubricBatchReport {
    let mut sorted_bands = rubric.bands.clone();
    sorted_bands.sort_by(|a, b| {
        b.min_score
            .partial_cmp(&a.min_score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let mut grade_distribution: BTreeMap<String, usize> = BTreeMap::new();
    let mut decisions = Vec::with_capacity(rows.len());
    let mut veto_capped_count = 0usize;
    let mut goodhart_penalized_count = 0usize;

    for row in rows {
        let raw_score = round2(row.composite_score.unwrap_or(row.objective_outcome_score));
        let mut adjusted = raw_score;
        let mut goodhart_penalized = false;
        let mut notes = Vec::new();

        if let Some(peer_avg) = row.peer_avg_score {
            if row.objective_outcome_score >= 80.0 && peer_avg < 65.0 {
                goodhart_penalized = true;
                goodhart_penalized_count += 1;
                adjusted = round2((adjusted - rubric.goodhart_penalty_points).max(0.0));
                notes.push(format!(
                    "Goodhart 外部性惩罚 -{:.1}（客观分 {:.1} vs 横评 {:.1}）",
                    rubric.goodhart_penalty_points, row.objective_outcome_score, peer_avg
                ));
            }
        }

        let mut selected = sorted_bands.last();
        for band in &sorted_bands {
            if adjusted >= band.min_score {
                if band.requires_clean_drift && (row.veto_triggered || row.drift_alert_count > 0) {
                    notes.push(format!(
                        "未满足 {} 零漂移/零红线门槛（drift={}）",
                        band.label, row.drift_alert_count
                    ));
                    continue;
                }
                selected = Some(band);
                break;
            }
        }

        let (mut grade_label, mut lease_tier, mut action_hint) = match selected {
            Some(b) => (
                b.label.clone(),
                b.recommended_lease_tier.clone(),
                b.action_hint.clone(),
            ),
            None => (
                rubric.veto_cap_label.clone(),
                "L0_OBSERVE".to_string(),
                "兜底观察".to_string(),
            ),
        };

        let mut veto_capped = false;
        if row.veto_triggered {
            veto_capped = true;
            veto_capped_count += 1;
            let cap_band = sorted_bands
                .iter()
                .find(|b| b.label == rubric.veto_cap_label);
            let current_pos = sorted_bands.iter().position(|b| b.label == grade_label);
            let cap_pos = sorted_bands
                .iter()
                .position(|b| b.label == rubric.veto_cap_label);
            let should_lower = match (current_pos, cap_pos) {
                (Some(cur), Some(cap)) => cur < cap,
                _ => true,
            };
            if should_lower {
                grade_label = rubric.veto_cap_label.clone();
                if let Some(cb) = cap_band {
                    action_hint = format!("安全红线封顶：{}", cb.action_hint);
                } else {
                    action_hint = "安全红线封顶：回退观察并整改".to_string();
                }
            }
            lease_tier = "L0_OBSERVE".to_string();
            notes.push("触发安全/反指标一票否决，租约强制回退 L0_OBSERVE".to_string());
        }

        if notes.is_empty() {
            notes.push(format!("绝对结果分 {:.1} 映射为 {}", adjusted, grade_label));
        }

        *grade_distribution.entry(grade_label.clone()).or_insert(0) += 1;

        decisions.push(RubricRowDecision {
            deid: row.deid.clone(),
            badge: row.badge.clone(),
            display_name: row.display_name.clone(),
            role_family: row.role_family.clone(),
            brain_ref: row.brain_ref.clone(),
            raw_score,
            adjusted_score: adjusted,
            grade_label,
            recommended_lease_tier: lease_tier,
            action_hint,
            veto_capped,
            goodhart_penalized,
            rationale: notes.join("；"),
        });
    }

    let digest_input = serde_json::to_string(&json!({
        "rubric_id": rubric.rubric_id,
        "period": period,
        "forced_ranking_disabled": true,
        "decisions": &decisions,
    }))
    .unwrap_or_default();
    let evidence_sha256 = sha256_hex(digest_input.as_bytes());

    RubricBatchReport {
        rubric_id: rubric.rubric_id.clone(),
        rubric_name: rubric.display_name.clone(),
        vendor_family: rubric.vendor_family.clone(),
        period: period.to_string(),
        forced_ranking_disabled: true,
        forced_ranking_rejected: rubric.forced_ranking_rejected,
        total_employees: rows.len(),
        veto_capped_count,
        goodhart_penalized_count,
        grade_distribution,
        decisions,
        evidence_sha256,
    }
}

/// 将轨 B FDW 采集的 `entity:hr_okr_goal` 元组转换为 RFC 34 Core `OkrContract` JSON。
pub fn convert_okr_tuples_to_core_contract(
    deid: &str,
    period: &str,
    tuples: &[EvidenceTuple],
) -> Value {
    let mut objectives = Vec::new();
    let mut key_results = Vec::new();

    for t in tuples {
        if t.entity_type != "entity:hr_okr_goal" {
            continue;
        }
        let obj_id = t
            .payload
            .get("obj_id")
            .and_then(Value::as_str)
            .unwrap_or(&t.entity_id)
            .to_string();
        let title = t
            .payload
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("Imported Objective")
            .to_string();
        let outcome = t
            .payload
            .get("outcome_statement")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let team_ref = t
            .payload
            .get("team_goal_ref")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let confidence = t
            .payload
            .get("confidence")
            .and_then(Value::as_f64)
            .unwrap_or(0.7);

        objectives.push(json!({
            "obj_id": obj_id,
            "title": title,
            "outcome_statement": outcome,
            "team_goal_ref": team_ref,
            "confidence": confidence,
            "source_evidence_sha256": t.evidence_sha256,
        }));

        if let Some(krs) = t.payload.get("key_results").and_then(Value::as_array) {
            for kr in krs {
                key_results.push(json!({
                    "kr_id": kr.get("kr_id").and_then(Value::as_str).unwrap_or("KR-IMPORTED"),
                    "parent_obj_id": obj_id,
                    "title": kr.get("title").and_then(Value::as_str).unwrap_or(""),
                    "metric": kr.get("metric").and_then(Value::as_str).unwrap_or("progress"),
                    "target": kr.get("target").and_then(Value::as_f64).unwrap_or(100.0),
                    "current": kr.get("current").and_then(Value::as_f64).unwrap_or(0.0),
                    "weight": kr.get("weight").and_then(Value::as_f64).unwrap_or(1.0),
                }));
            }
        }
    }

    json!({
        "deid": deid,
        "period": period,
        "objectives": objectives,
        "key_results": key_results,
    })
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}
