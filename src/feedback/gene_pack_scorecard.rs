//! 领域基因包达尔文记分卡评估器 (`GenePackScorecardEngine` · RFC 27 / Rule #16)
//!
//! 复用唯一真相源 `decide_feature_verdict_with_overhead` 与零额外 LLM Token 的 `hook_telemetry`
//! (`kind = "gene_pack.<pack_id>"`) 事件流，对任意零编译基因包执行 6 态反纸上谈兵裁决：
//! - `Proven`：达标且零红线突破，允许执行 `gene-crystallize` 结晶沉淀与跨团队分发；
//! - `Neutral` / `InsufficientData` / `Uninstrumented`：诚实披露样本不足或增益有限，禁止虚报有效；
//! - `Vaporware` / `Harmful`：给出降级隔离（Quarantine）或淘汰（Sunset）建议。

use serde::{Deserialize, Serialize};

use crate::ecosystem::gene_pack::GenePackManifest;
use crate::feedback::feature_scorecard::{
    decide_feature_verdict_with_overhead, round4, AttributionMode, FeatureKpiContract,
    FeatureVerdict,
};
use crate::hooks::telemetry_sink::{
    load_recent_hook_telemetry_events, record_feature_event_with_storage_best_effort,
};
use crate::scanner::redactor::SecretRedactor;
use crate::storage::Storage;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GenePackScorecardReport {
    pub pack_id: String,
    pub pack_name: String,
    pub pack_version: String,
    pub domain: String,
    pub manifest_sha256: String,
    pub telemetry_kind: String,
    pub verdict: FeatureVerdict,
    pub attribution_mode: AttributionMode,
    pub primary_kpi_name: String,
    pub primary_value: Option<f64>,
    pub baseline: f64,
    pub target: f64,
    pub counter_metric_name: String,
    pub counter_value: Option<f64>,
    pub counter_redline: f64,
    pub telemetry_events: usize,
    pub observational_events: usize,
    pub sample_size: usize,
    pub min_sample_size: usize,
    pub guard_blocked: usize,
    pub verified_commit: usize,
    pub verify_failed: usize,
    pub override_bypass: usize,
    pub eligible_for_crystallize: bool,
    pub recommendation: String,
    pub rationale: String,
}

pub struct GenePackScorecardEngine;

impl GenePackScorecardEngine {
    /// 显式记录人工或调用方绕过基因包护栏（计入反指标 `override_bypass`，防止假高分）
    pub fn record_override_bypass(
        storage: &Storage,
        pack_id: &str,
        tool_name: &str,
        brain_client: &str,
        detail: &str,
    ) {
        let kind = format!("gene_pack.{}", pack_id.trim());
        let client = if brain_client.trim().is_empty() {
            "cli"
        } else {
            brain_client.trim()
        };
        let safe_detail = SecretRedactor::redact_single_line(detail);
        record_feature_event_with_storage_best_effort(
            storage,
            &kind,
            client,
            tool_name.trim(),
            "operator_override",
            "override_bypass",
            &safe_detail,
        );
    }

    /// 零额外 Token 评估单个基因包的 6 态反纸上谈兵达尔文记分卡
    pub fn evaluate_pack(
        storage: &Storage,
        pack: &GenePackManifest,
        since_iso: Option<&str>,
    ) -> GenePackScorecardReport {
        let telemetry_kind = pack.telemetry_kind();
        let manifest_sha256 = pack
            .manifest_sha256()
            .unwrap_or_else(|_| "invalid-manifest".to_string());
        let events =
            load_recent_hook_telemetry_events(storage, Some(&telemetry_kind), since_iso, 0);

        let mut guard_blocked = 0usize;
        let mut verified_commit = 0usize;
        let mut verify_failed = 0usize;
        let mut override_bypass = 0usize;
        let mut observational_events = 0usize;

        for stored in &events {
            let outcome = stored.event.outcome.trim().to_ascii_lowercase();
            match outcome.as_str() {
                "guard_blocked" => guard_blocked += 1,
                "verified_commit" => verified_commit += 1,
                "verify_failed" => verify_failed += 1,
                "override_bypass" | "false_positive" | "bypassed" => override_bypass += 1,
                "staged" | "projected" => observational_events += 1,
                _ => observational_events += 1,
            }
        }

        let telemetry_events = events.len();
        let good = guard_blocked + verified_commit;
        let bad = verify_failed + override_bypass;
        let sample_size = good + bad;

        let primary_value = (sample_size > 0).then(|| round4(good as f64 / sample_size as f64));
        let counter_value = (sample_size > 0).then(|| round4(bad as f64 / sample_size as f64));

        // 复用 FEATURE_CATALOG 同一套 6 态优先级裁决公式，杜绝双重标准
        let dynamic_contract = FeatureKpiContract {
            id: "gene_pack_dynamic",
            owner_module: "ecosystem/gene_pack",
            primary_kpi: "gene_pack_primary_kpi",
            counter_metric: "gene_pack_counter_metric",
            min_sample_size: pack.scorecard.min_sample_size,
            baseline: pack.scorecard.baseline,
            target: pack.scorecard.primary_threshold,
            counter_redline: pack.scorecard.max_counter_metric,
            token_saving_claim: false,
            max_avg_injected_tokens: 0,
            next_hop_window_secs: 0,
            override_window_secs: 60,
            attribution_mode: AttributionMode::DeterministicVerified,
            data_sources: &["hook_telemetry(kind=gene_pack.<id>)"],
        };

        let verdict = decide_feature_verdict_with_overhead(
            &dynamic_contract,
            telemetry_events,
            sample_size,
            sample_size,
            primary_value,
            counter_value,
            0,
            0,
        );

        let eligible_for_crystallize = verdict == FeatureVerdict::Proven;
        let recommendation = match verdict {
            FeatureVerdict::Proven => format!(
                "PROVEN: 现实事务护栏与后置验证已通过实证（样本 {}/{}），可执行 `agent-body skill gene-crystallize` 结晶分发。",
                sample_size, pack.scorecard.min_sample_size
            ),
            FeatureVerdict::Neutral =>
                "NEUTRAL: 指标正向但尚未跨过目标阈值，建议继续在当前工作区观察调优后再结晶推广。"
                    .to_string(),
            FeatureVerdict::Vaporware =>
                "VAPORWARE: 规则触发后相对基线无实质增益（<= +2pp），建议精简冗余规则或淘汰该基因包。"
                    .to_string(),
            FeatureVerdict::Harmful =>
                "HARMFUL: 反指标（后置校验失败或误拦绕过率）突破红线或主指标倒退，建议立即隔离降级（Quarantine）并修正正则/阈值。"
                    .to_string(),
            FeatureVerdict::InsufficientData => format!(
                "INSUFFICIENT_DATA: 当前有效决策样本 {}/{}（另含预演/投影观测事件 {} 条），禁止在样本不足时宣称 Proven。",
                sample_size, pack.scorecard.min_sample_size, observational_events
            ),
            FeatureVerdict::Uninstrumented =>
                "UNINSTRUMENTED: 尚未采集到任何真实网关调用遥测，请先在 `[gateway].gene_pack_paths` 挂载并运行真实工作流。"
                    .to_string(),
        };

        let rationale = format!(
            "guard_blocked={guard_blocked}, verified_commit={verified_commit}, verify_failed={verify_failed}, override_bypass={override_bypass}, observational={observational_events}, sample={sample_size}/{}",
            pack.scorecard.min_sample_size
        );

        GenePackScorecardReport {
            pack_id: pack.pack.id.clone(),
            pack_name: pack.pack.name.clone(),
            pack_version: pack.pack.version.clone(),
            domain: pack.pack.domain.clone(),
            manifest_sha256,
            telemetry_kind,
            verdict,
            attribution_mode: AttributionMode::DeterministicVerified,
            primary_kpi_name: pack.scorecard.primary_kpi.clone(),
            primary_value,
            baseline: pack.scorecard.baseline,
            target: pack.scorecard.primary_threshold,
            counter_metric_name: pack.scorecard.counter_metric.clone(),
            counter_value,
            counter_redline: pack.scorecard.max_counter_metric,
            telemetry_events,
            observational_events,
            sample_size,
            min_sample_size: pack.scorecard.min_sample_size,
            guard_blocked,
            verified_commit,
            verify_failed,
            override_bypass,
            eligible_for_crystallize,
            recommendation,
            rationale,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::telemetry_sink::record_feature_event_with_storage_best_effort;

    const PACK_TOML: &str = r#"
schema_version = "agent-body.gene-pack.v1"

[pack]
id = "pg-score-unit"
name = "PG Scorecard Unit"
version = "0.1.0"
domain = "database.postgresql"
description = "Unit test scorecard"
upstreams = ["postgres"]

[scorecard]
primary_kpi = "safe_reality_tx_rate"
counter_metric = "failed_or_bypassed_rate"
baseline = 0.70
min_sample_size = 5
primary_threshold = 0.90
max_counter_metric = 0.10

[[outcome_verifiers]]
id = "pg_ok"
upstream = "postgres"
tools = ["execute_sql"]
forbidden_substrings = ["ERROR:"]
"#;

    #[test]
    fn test_gene_pack_scorecard_6_state_progression() {
        let dir = tempfile::tempdir().expect("tempdir");
        let storage = Storage::open(&dir.path().join("body.db")).expect("open storage");
        let pack = GenePackManifest::from_toml_str(PACK_TOML).expect("pack");

        // 1. Zero events -> Uninstrumented
        let r0 = GenePackScorecardEngine::evaluate_pack(&storage, &pack, None);
        assert_eq!(r0.verdict, FeatureVerdict::Uninstrumented);
        assert!(!r0.eligible_for_crystallize);

        // 2. Only observational projections + 3 decisions (< min_sample_size=5) -> InsufficientData
        record_feature_event_with_storage_best_effort(
            &storage,
            &pack.telemetry_kind(),
            "agy",
            "postgres::inspect_schema",
            "fdw_projected",
            "projected",
            "nodes=4",
        );
        for _ in 0..3 {
            record_feature_event_with_storage_best_effort(
                &storage,
                &pack.telemetry_kind(),
                "agy",
                "postgres::execute_sql",
                "guard_deny",
                "guard_blocked",
                "rule=no_unfiltered_delete",
            );
        }
        let r1 = GenePackScorecardEngine::evaluate_pack(&storage, &pack, None);
        assert_eq!(r1.verdict, FeatureVerdict::InsufficientData);
        assert_eq!(r1.observational_events, 1);
        assert_eq!(r1.sample_size, 3);

        // 3. Add 3 verified commits -> 6/6 = 100% primary, 0% counter -> Proven!
        for _ in 0..3 {
            record_feature_event_with_storage_best_effort(
                &storage,
                &pack.telemetry_kind(),
                "agy",
                "postgres::execute_sql",
                "verified_commit",
                "verified_commit",
                "ok",
            );
        }
        let r2 = GenePackScorecardEngine::evaluate_pack(&storage, &pack, None);
        assert_eq!(r2.verdict, FeatureVerdict::Proven);
        assert!(r2.eligible_for_crystallize);
        assert_eq!(r2.primary_value, Some(1.0));
        assert_eq!(r2.counter_value, Some(0.0));

        // 4. Add 2 operator overrides -> 2/8 = 25% counter > 10% redline -> Harmful!
        GenePackScorecardEngine::record_override_bypass(
            &storage,
            &pack.pack.id,
            "postgres::execute_sql",
            "agy",
            "manual bypass",
        );
        GenePackScorecardEngine::record_override_bypass(
            &storage,
            &pack.pack.id,
            "postgres::execute_sql",
            "agy",
            "manual bypass 2",
        );
        let r3 = GenePackScorecardEngine::evaluate_pack(&storage, &pack, None);
        assert_eq!(r3.verdict, FeatureVerdict::Harmful);
        assert!(!r3.eligible_for_crystallize);
    }
}
