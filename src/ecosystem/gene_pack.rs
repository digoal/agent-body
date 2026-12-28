//! 零编译四槽位领域基因包契约 (`gene_pack.toml` · RFC 27)
//!
//! 承载数字员工四大原生扩展槽位的声明式定义、确定性静态校验、SHA-256 指纹度量与 `crystallize` 结晶导出：
//! 1. `[[sense_projectors]]`：外部 MCP 输出 -> `World Graph` (`fact_nodes` + `fact_edges`) 零代码投影；
//! 2. `[[domain_guards]]`：`R0`~`R3` 四级现实事务风险定级、前置预演/审批门禁与零幻觉恢复处方；
//! 3. `[[compensators]]`：`R2` 可逆写变更的确定性 Saga 逆向补偿模板；
//! 4. `[[outcome_verifiers]]`：写动作后置不变量断言与防篡改 `WorkOrderReceipt` 回执联动；
//! 5. `[scorecard]`：零额外 LLM Token 的反纸上谈兵 6 态达尔文评估契约。

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use agent_body_sdk::{canonical_json_string, sha256_hex};
use anyhow::{bail, Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::fact::manual_entry::{VALID_EDGE_RELATIONS, VALID_EVIDENCE_TIERS, VALID_NODE_TYPES};

pub const GENE_PACK_SCHEMA_VERSION: &str = "agent-body.gene-pack.v1";
pub const REALITY_SAGA_STREAM: &str = "reality_saga";
pub const REALITY_STAGE_STREAM: &str = "reality_stage";

/// 四级现实事务可逆性等级 (`R0` ~ `R3`)
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ReversibilityTier {
    #[serde(rename = "r0_snapshot")]
    R0Snapshot,
    #[serde(rename = "r1_shadow_dry_run")]
    R1ShadowDryRun,
    #[serde(rename = "r2_saga_compensate")]
    R2SagaCompensate,
    #[serde(rename = "r3_bound_irreversible")]
    R3BoundIrreversible,
}

impl ReversibilityTier {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::R0Snapshot => "r0_snapshot",
            Self::R1ShadowDryRun => "r1_shadow_dry_run",
            Self::R2SagaCompensate => "r2_saga_compensate",
            Self::R3BoundIrreversible => "r3_bound_irreversible",
        }
    }
}

/// 领域事务护栏裁决动作（按严格度递增排序，多规则同时命中时最严裁决优先）
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum GuardVerdictKind {
    #[serde(rename = "allow")]
    Allow,
    #[serde(rename = "record_stage")]
    RecordStage,
    #[serde(rename = "require_stage")]
    RequireStage,
    #[serde(rename = "require_saga")]
    RequireSaga,
    #[serde(rename = "require_bound_approval")]
    RequireBoundApproval,
    #[serde(rename = "deny")]
    Deny,
}

impl GuardVerdictKind {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::RecordStage => "record_stage",
            Self::RequireStage => "require_stage",
            Self::RequireSaga => "require_saga",
            Self::RequireBoundApproval => "require_bound_approval",
            Self::Deny => "deny",
        }
    }
}

fn default_author() -> String {
    "agent-body".to_string()
}

fn default_evidence_tier() -> String {
    "L1_EXPLICIT".to_string()
}

fn default_saga_window_secs() -> u64 {
    3600
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GenePackMetadata {
    pub id: String,
    pub name: String,
    pub version: String,
    pub domain: String,
    #[serde(default = "default_author")]
    pub author: String,
    pub description: String,
    #[serde(default)]
    pub upstreams: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crystallized_from: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GenePackScorecardContract {
    pub primary_kpi: String,
    pub counter_metric: String,
    pub baseline: f64,
    pub min_sample_size: usize,
    pub primary_threshold: f64,
    pub max_counter_metric: f64,
}

/// Slot 1: Reality FDW — 上游 MCP 结构化响应投影至 `fact_nodes` + `fact_edges`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SenseProjectorSpec {
    pub id: String,
    pub upstream: String,
    pub tool: String,
    #[serde(default)]
    pub items_path: String,
    pub node_type: String,
    pub domain_kind: String,
    pub id_field: String,
    #[serde(default)]
    pub label_field: String,
    #[serde(default)]
    pub property_fields: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge_relation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge_target_field: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge_target_node_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge_target_domain_kind: Option<String>,
    #[serde(default = "default_evidence_tier")]
    pub evidence_tier: String,
}

/// Slot 2: Domain Transaction Guard — 领域风险识别与 `R0~R3` 现实事务门禁
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomainGuardSpec {
    pub id: String,
    pub upstream: String,
    pub tools: Vec<String>,
    #[serde(default)]
    pub arg_field: String,
    pub pattern: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub negative_pattern: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_extract_pattern: Option<String>,
    pub tier: ReversibilityTier,
    pub verdict: GuardVerdictKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage_scope_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compensator_id: Option<String>,
    pub reason: String,
    pub prescription: String,
}

/// Slot 3: Deterministic Saga Compensator — `R2` 可逆变更的逆向补偿契约
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompensatorSpec {
    pub id: String,
    pub inverse_tool: String,
    #[serde(default)]
    pub required_arg_fields: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extract_arg_field: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extract_pattern: Option<String>,
    pub inverse_template: String,
    #[serde(default = "default_saga_window_secs")]
    pub max_window_secs: u64,
}

/// Slot 4: Outcome Verifier — 后置不变量断言与 `WorkOrderReceipt` 回执锚定
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutcomeVerifierSpec {
    pub id: String,
    pub upstream: String,
    pub tools: Vec<String>,
    #[serde(default)]
    pub forbidden_substrings: Vec<String>,
    #[serde(default)]
    pub required_substrings: Vec<String>,
    #[serde(default)]
    pub emit_work_receipt: bool,
}

/// 零编译四槽位领域基因包完整清单
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GenePackManifest {
    pub schema_version: String,
    pub pack: GenePackMetadata,
    pub scorecard: GenePackScorecardContract,
    #[serde(default)]
    pub sense_projectors: Vec<SenseProjectorSpec>,
    #[serde(default)]
    pub domain_guards: Vec<DomainGuardSpec>,
    #[serde(default)]
    pub compensators: Vec<CompensatorSpec>,
    #[serde(default)]
    pub outcome_verifiers: Vec<OutcomeVerifierSpec>,
}

fn is_valid_slug(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    if bytes.len() < 2 || bytes.len() > 64 {
        return false;
    }
    if !bytes[0].is_ascii_lowercase() && !bytes[0].is_ascii_digit() {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-' || *b == b'_')
}

impl GenePackManifest {
    /// 从 TOML 文本解析并执行全量静态契约校验（Fail-Closed）
    pub fn from_toml_str(raw: &str) -> Result<Self> {
        let manifest: Self = toml::from_str(raw).context("解析 gene_pack.toml 语法失败")?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// 从磁盘路径加载并校验基因包清单
    pub fn from_path(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("读取基因包文件失败: {}", path.display()))?;
        Self::from_toml_str(&raw)
            .with_context(|| format!("基因包契约校验未通过: {}", path.display()))
    }

    /// 对应 `hook_telemetry` 的零 Token 遥测事件类型标识 (`gene_pack.<pack_id>`)
    pub fn telemetry_kind(&self) -> String {
        format!("gene_pack.{}", self.pack.id.trim())
    }

    /// 计算与排版/键序无关的规范化基因包 SHA-256 指纹
    pub fn manifest_sha256(&self) -> Result<String> {
        let val = serde_json::to_value(self).context("序列化 GenePackManifest 为 JSON 失败")?;
        let canonical = canonical_json_string(&val);
        Ok(sha256_hex(canonical.as_bytes()))
    }

    /// 执行四槽位、图谱枚举、正则表达式与补偿引用的严格静态校验
    pub fn validate(&self) -> Result<()> {
        if self.schema_version.trim() != GENE_PACK_SCHEMA_VERSION {
            bail!(
                "不支持的基因包 schema_version `{}`（预期 `{}`）",
                self.schema_version,
                GENE_PACK_SCHEMA_VERSION
            );
        }
        if !is_valid_slug(self.pack.id.trim()) {
            bail!(
                "pack.id `{}` 非法：必须为 2~64 位小写字母、数字、`-` 或 `_`",
                self.pack.id
            );
        }
        if self.pack.name.trim().is_empty()
            || self.pack.version.trim().is_empty()
            || self.pack.domain.trim().is_empty()
            || self.pack.description.trim().is_empty()
        {
            bail!("pack 元数据 (name / version / domain / description) 不能为空");
        }

        // Rule #16 可观测先行契约校验
        if self.scorecard.primary_kpi.trim().is_empty()
            || self.scorecard.counter_metric.trim().is_empty()
        {
            bail!("scorecard.primary_kpi 与 counter_metric 不能为空");
        }
        if self.scorecard.min_sample_size == 0 {
            bail!("scorecard.min_sample_size 必须 > 0（反纸上谈兵门禁）");
        }
        if !(0.0..=1.0).contains(&self.scorecard.baseline)
            || !(0.0..=1.0).contains(&self.scorecard.primary_threshold)
            || !(0.0..=1.0).contains(&self.scorecard.max_counter_metric)
        {
            bail!("scorecard 比率阈值必须在 [0.0, 1.0] 区间内");
        }

        if self.sense_projectors.is_empty()
            && self.domain_guards.is_empty()
            && self.outcome_verifiers.is_empty()
        {
            bail!("基因包至少需要声明一个有效槽位（sense_projectors / domain_guards / outcome_verifiers）");
        }

        self.validate_projectors()?;
        let comp_ids = self.validate_compensators()?;
        self.validate_guards(&comp_ids)?;
        self.validate_verifiers()?;
        Ok(())
    }

    fn validate_projectors(&self) -> Result<()> {
        let mut seen = BTreeSet::new();
        for proj in &self.sense_projectors {
            if !is_valid_slug(proj.id.trim()) {
                bail!("sense_projectors.id `{}` 非法", proj.id);
            }
            if !seen.insert(proj.id.as_str()) {
                bail!("sense_projectors 存在重复 id `{}`", proj.id);
            }
            if proj.upstream.trim().is_empty()
                || proj.tool.trim().is_empty()
                || proj.domain_kind.trim().is_empty()
                || proj.id_field.trim().is_empty()
            {
                bail!("sense_projector `{}` 缺少必填字段", proj.id);
            }
            if !VALID_NODE_TYPES.contains(&proj.node_type.trim()) {
                bail!(
                    "sense_projector `{}` 的 node_type `{}` 不在 schema.sql 合法枚举内",
                    proj.id,
                    proj.node_type
                );
            }
            if !VALID_EVIDENCE_TIERS.contains(&proj.evidence_tier.trim()) {
                bail!(
                    "sense_projector `{}` 的 evidence_tier `{}` 非法",
                    proj.id,
                    proj.evidence_tier
                );
            }
            if let Some(ref rel) = proj.edge_relation {
                if !VALID_EDGE_RELATIONS.contains(&rel.trim()) {
                    bail!(
                        "sense_projector `{}` 的 edge_relation `{}` 不在 schema.sql 合法枚举内",
                        proj.id,
                        rel
                    );
                }
                if proj
                    .edge_target_field
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or("")
                    .is_empty()
                {
                    bail!(
                        "sense_projector `{}` 声明了 edge_relation 但未指定 edge_target_field",
                        proj.id
                    );
                }
            }
            if let Some(ref target_nt) = proj.edge_target_node_type {
                if !VALID_NODE_TYPES.contains(&target_nt.trim()) {
                    bail!(
                        "sense_projector `{}` 的 edge_target_node_type `{}` 非法",
                        proj.id,
                        target_nt
                    );
                }
            }
        }
        Ok(())
    }

    fn validate_compensators(&self) -> Result<BTreeSet<String>> {
        let mut ids = BTreeSet::new();
        for comp in &self.compensators {
            if !is_valid_slug(comp.id.trim()) {
                bail!("compensators.id `{}` 非法", comp.id);
            }
            if !ids.insert(comp.id.clone()) {
                bail!("compensators 存在重复 id `{}`", comp.id);
            }
            if comp.inverse_tool.trim().is_empty() || comp.inverse_template.trim().is_empty() {
                bail!("compensator `{}` 的 inverse_tool 与 inverse_template 不能为空", comp.id);
            }
            if comp.max_window_secs == 0 {
                bail!("compensator `{}` 的 max_window_secs 必须 > 0", comp.id);
            }
            if let Some(ref pat) = comp.extract_pattern {
                Regex::new(pat).with_context(|| {
                    format!("compensator `{}` 的 extract_pattern 正则编译失败", comp.id)
                })?;
            }
        }
        Ok(ids)
    }

    fn validate_guards(&self, comp_ids: &BTreeSet<String>) -> Result<()> {
        let mut seen = BTreeSet::new();
        for guard in &self.domain_guards {
            if !is_valid_slug(guard.id.trim()) {
                bail!("domain_guards.id `{}` 非法", guard.id);
            }
            if !seen.insert(guard.id.as_str()) {
                bail!("domain_guards 存在重复 id `{}`", guard.id);
            }
            if guard.upstream.trim().is_empty() || guard.tools.is_empty() {
                bail!("domain_guard `{}` 的 upstream 与 tools 不能为空", guard.id);
            }
            if guard.reason.trim().is_empty() || guard.prescription.trim().is_empty() {
                bail!("domain_guard `{}` 的 reason 与 prescription 不能为空", guard.id);
            }
            Regex::new(&guard.pattern).with_context(|| {
                format!("domain_guard `{}` 的 pattern 正则编译失败", guard.id)
            })?;
            if let Some(ref neg) = guard.negative_pattern {
                Regex::new(neg).with_context(|| {
                    format!("domain_guard `{}` 的 negative_pattern 正则编译失败", guard.id)
                })?;
            }
            if let Some(ref ext) = guard.target_extract_pattern {
                let re = Regex::new(ext).with_context(|| {
                    format!(
                        "domain_guard `{}` 的 target_extract_pattern 正则编译失败",
                        guard.id
                    )
                })?;
                if re.captures_len() < 2 {
                    bail!(
                        "domain_guard `{}` 的 target_extract_pattern 至少需包含 1 个捕获组",
                        guard.id
                    );
                }
            }
            if guard.verdict == GuardVerdictKind::RequireSaga {
                let cid = guard
                    .compensator_id
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or("");
                if cid.is_empty() || !comp_ids.contains(cid) {
                    bail!(
                        "domain_guard `{}` 为 require_saga，但未引用有效 compensator_id (`{}`)",
                        guard.id,
                        cid
                    );
                }
            }
        }
        Ok(())
    }

    fn validate_verifiers(&self) -> Result<()> {
        let mut seen = BTreeSet::new();
        for ver in &self.outcome_verifiers {
            if !is_valid_slug(ver.id.trim()) {
                bail!("outcome_verifiers.id `{}` 非法", ver.id);
            }
            if !seen.insert(ver.id.as_str()) {
                bail!("outcome_verifiers 存在重复 id `{}`", ver.id);
            }
            if ver.upstream.trim().is_empty() || ver.tools.is_empty() {
                bail!("outcome_verifier `{}` 的 upstream 与 tools 不能为空", ver.id);
            }
            if ver.forbidden_substrings.is_empty()
                && ver.required_substrings.is_empty()
                && !ver.emit_work_receipt
            {
                bail!(
                    "outcome_verifier `{}` 至少需配置断言条件或启用 emit_work_receipt",
                    ver.id
                );
            }
        }
        Ok(())
    }

    /// 将已验证的基因包结晶（`crystallize`）为带源指纹溯源的可复现 TOML 制品，并做往返确定性自检
    pub fn to_crystallized_toml(&self, source_label: &str) -> Result<String> {
        self.validate()?;
        let base_digest = self.manifest_sha256()?;
        let mut cloned = self.clone();
        let src = if source_label.trim().is_empty() {
            "local-proven"
        } else {
            source_label.trim()
        };
        cloned.pack.crystallized_from = Some(format!("{src}@sha256:{base_digest}"));
        let rendered =
            toml::to_string_pretty(&cloned).context("序列化结晶 gene_pack.toml 失败")?;
        let roundtrip = Self::from_toml_str(&rendered)
            .context("结晶 gene_pack.toml 往返解析自检失败")?;
        if roundtrip != cloned {
            bail!("结晶 gene_pack.toml 往返等价性校验不一致");
        }
        Ok(rendered)
    }

    /// 解析 CLI 传入的基因包路径：若为目录则自动探测 `<dir>/gene_pack.toml`，否则原样返回。
    pub fn resolve_manifest_path(path: &Path) -> Result<PathBuf> {
        if path.is_dir() {
            let candidate = path.join("gene_pack.toml");
            if candidate.is_file() {
                return Ok(candidate);
            }
            bail!(
                "目录 `{}` 中未找到 `gene_pack.toml`，请指定基因包清单文件路径",
                path.display()
            );
        }
        Ok(path.to_path_buf())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_TOML: &str = r#"
schema_version = "agent-body.gene-pack.v1"

[pack]
id = "pg-mini"
name = "PG Mini Pack"
version = "1.0.0"
domain = "database.postgresql"
description = "Test gene pack"
upstreams = ["postgres"]

[scorecard]
primary_kpi = "hazard_block_rate"
counter_metric = "false_positive_rate"
baseline = 0.65
min_sample_size = 5
primary_threshold = 0.80
max_counter_metric = 0.15

[[sense_projectors]]
id = "proj_tables"
upstream = "postgres"
tool = "inspect_schema"
items_path = "tables"
node_type = "service"
domain_kind = "db_table"
id_field = "name"
edge_relation = "depends_on"
edge_target_field = "upstream_service"
edge_target_node_type = "service"

[[compensators]]
id = "drop_idx_comp"
inverse_tool = "execute_sql"
required_arg_fields = ["index_name"]
extract_arg_field = "sql"
extract_pattern = "(?i)CREATE\\s+INDEX\\s+CONCURRENTLY\\s+(?P<index_name>[a-zA-Z0-9_]+)"
inverse_template = "DROP INDEX CONCURRENTLY IF EXISTS {{index_name}};"

[[domain_guards]]
id = "saga_concurrent_index"
upstream = "postgres"
tools = ["execute_sql"]
arg_field = "sql"
pattern = "(?i)^\\s*CREATE\\s+INDEX\\s+CONCURRENTLY\\b"
tier = "r2_saga_compensate"
verdict = "require_saga"
compensator_id = "drop_idx_comp"
reason = "并发建索引需登记逆向回滚契约"
prescription = "确保语句包含明确索引名以便生成 DROP INDEX CONCURRENTLY 补偿计划。"

[[outcome_verifiers]]
id = "verify_sql_ok"
upstream = "postgres"
tools = ["execute_sql"]
forbidden_substrings = ["ERROR:", "FATAL:"]
emit_work_receipt = true
"#;

    #[test]
    fn parse_validate_hash_and_crystallize_roundtrip() {
        let pack = GenePackManifest::from_toml_str(SAMPLE_TOML).expect("valid pack");
        let h1 = pack.manifest_sha256().expect("sha256");
        assert_eq!(h1.len(), 64);
        assert_eq!(pack.telemetry_kind(), "gene_pack.pg-mini");

        let crystallized = pack
            .to_crystallized_toml("canary-prod")
            .expect("crystallize");
        let reparsed = GenePackManifest::from_toml_str(&crystallized).expect("reparse");
        assert!(reparsed
            .pack
            .crystallized_from
            .as_deref()
            .unwrap_or("")
            .starts_with("canary-prod@sha256:"));
    }

    #[test]
    fn invalid_node_type_or_broken_compensator_fails_closed() {
        let bad_node = SAMPLE_TOML.replace("node_type = \"service\"", "node_type = \"table_raw\"");
        assert!(GenePackManifest::from_toml_str(&bad_node).is_err());

        let bad_comp = SAMPLE_TOML.replace(
            "compensator_id = \"drop_idx_comp\"",
            "compensator_id = \"non_existent\"",
        );
        assert!(GenePackManifest::from_toml_str(&bad_comp).is_err());
    }

    #[test]
    fn test_resolve_manifest_path_supports_directory_and_file() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let missing_err = GenePackManifest::resolve_manifest_path(dir.path()).unwrap_err();
        assert!(
            missing_err.to_string().contains("gene_pack.toml"),
            "unexpected err: {missing_err}"
        );

        let manifest = dir.path().join("gene_pack.toml");
        fs::write(&manifest, SAMPLE_TOML)?;
        assert_eq!(GenePackManifest::resolve_manifest_path(dir.path())?, manifest);
        assert_eq!(GenePackManifest::resolve_manifest_path(&manifest)?, manifest);
        Ok(())
    }
}
