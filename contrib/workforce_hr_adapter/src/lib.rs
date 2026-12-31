//! `contrib/workforce_hr_adapter` — 企业级 HR/OKR 轨 B 沙盒、三大厂校准模板与飞书/钉钉卡片扩展
//!
//! 对齐 RFC 35（Core 契约 + `contrib/` 企业适配器分层边界规范）：
//! - Core 保持厂商无关；特定大厂考评档位、IM 推送签名与外部 OKR 同步一律沉淀于本扩展。

pub mod im_cards;
pub mod im_gateway;
pub mod rubric;

use std::path::Path;
use std::sync::Arc;

use agent_body_protocol::{
    CapabilitiesSection, ExtensionControlManifest, ExtensionSection, SandboxSection, SchemaSection,
};
use agent_body_sdk::{
    body_module_magic, AutonomyLevel, BodyExtension, ExtensionKind, ExtensionMeta,
    ExtensionRegistrar, FunctionCallInfo, KernelServices, MigrationScript, ProcRoutine, ProcSpec,
    ProcVolatility, TypeRoutine, SDK_API_VERSION,
};
use anyhow::anyhow;
use serde_json::{json, Value};

const MIGRATION_SQL: &str = include_str!("../sql/workforce_hr_adapter--0.1.0.sql");

/// 内嵌零依赖 Python 3 轨 B 进程外 HR / OKR 适配器源码
pub const HR_OKR_FDW_SCRIPT: &str = include_str!("../scripts/hr_okr_fdw.py");

/// 构建经过严格校验的轨 B 进程外沙盒 `.control.toml` 清单。
pub fn build_hr_okr_track_b_manifest(
    script_path: &Path,
    fixture_path: Option<&Path>,
    timeout_ms: u64,
) -> anyhow::Result<ExtensionControlManifest> {
    let mut args = vec![script_path.to_string_lossy().to_string()];
    if let Some(fix) = fixture_path {
        args.push(fix.to_string_lossy().to_string());
    }
    let manifest = ExtensionControlManifest {
        extension: ExtensionSection {
            id: "workforce_hr_adapter".to_string(),
            version: "0.1.0".to_string(),
            kind: ExtensionKind::OutOfProcess,
            min_sdk_version: SDK_API_VERSION.to_string(),
            requires: vec![],
            relocatable: true,
        },
        schema: SchemaSection {
            migration_dir: Some("sql".to_string()),
            table_prefix: "ext_workforce_hr_adapter__".to_string(),
            default_autonomy: AutonomyLevel::L0Observe,
        },
        capabilities: CapabilitiesSection {
            provides_types: vec![
                "entity:hr_okr_goal".to_string(),
                "entity:hr_perf_signal".to_string(),
            ],
            provides_fdws: vec!["fdw:hr_okr".to_string()],
            provides_workers: vec![],
            provides_hooks: vec![],
            provides_procs: vec![],
            input_examples: vec![],
        },
        sandbox: Some(SandboxSection {
            transport: "stdio_jsonrpc".to_string(),
            command: "python3".to_string(),
            args,
            timeout_ms,
            max_output_bytes: 262_144,
            env_whitelist: vec![],
        }),
    };
    manifest.validate()?;
    Ok(manifest)
}

/// 企业级 HR / OKR / 校准模板 / IM 卡片扩展入口
pub struct WorkforceHrAdapterExtension;

impl WorkforceHrAdapterExtension {
    pub fn new() -> Self {
        Self
    }
}

impl Default for WorkforceHrAdapterExtension {
    fn default() -> Self {
        Self::new()
    }
}

impl BodyExtension for WorkforceHrAdapterExtension {
    fn meta(&self) -> ExtensionMeta {
        ExtensionMeta {
            ext_id: "workforce_hr_adapter".to_string(),
            version: "0.1.0".to_string(),
            kind: ExtensionKind::CompiledCrate,
            min_sdk_version: SDK_API_VERSION.to_string(),
            table_prefix: "ext_workforce_hr_adapter__".to_string(),
            requires: vec![],
        }
    }

    fn register(&self, reg: &mut ExtensionRegistrar) -> anyhow::Result<()> {
        reg.register_migration(MigrationScript {
            version: "0.1.0".to_string(),
            upgrade_from: None,
            sql: MIGRATION_SQL.to_string(),
        });
        reg.register_type(Arc::new(HrEntityType("entity:hr_okr_goal")));
        reg.register_type(Arc::new(HrEntityType("entity:hr_perf_signal")));
        reg.register_proc(Arc::new(RubricCalibrateProc));
        reg.register_proc(Arc::new(ImCardRenderProc));
        Ok(())
    }
}

body_module_magic!();

struct HrEntityType(&'static str);

impl TypeRoutine for HrEntityType {
    fn type_id(&self) -> &'static str {
        self.0
    }

    fn validate_in(&self, raw: &Value) -> anyhow::Result<Value> {
        Ok(raw.clone())
    }

    fn render_compact_summary(&self, val: &Value) -> String {
        val.get("obj_id")
            .or_else(|| val.get("signal_kind"))
            .and_then(Value::as_str)
            .unwrap_or(self.0)
            .to_string()
    }
}

struct RubricCalibrateProc;

impl ProcRoutine for RubricCalibrateProc {
    fn spec(&self) -> ProcSpec {
        ProcSpec {
            proc_name: "body_workforce_rubric_calibrate",
            cli_path: &["workforce", "rubric-calibrate"],
            rest_route: ("POST", "/api/v1/workforce/rubric-calibrate"),
            profiles: &["full"],
            volatility: ProcVolatility::Immutable,
            autonomy_level: AutonomyLevel::L0Observe,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "rubric_id": { "type": "string" },
                    "period": { "type": "string" },
                    "rows": { "type": "array" }
                }
            }),
            provenance_rule: Some("仅按企业模板映射绝对结果分，默认禁用强制 271 淘汰"),
        }
    }

    fn invoke(&self, fcinfo: FunctionCallInfo, _ctx: &KernelServices) -> anyhow::Result<Value> {
        let rubric_id = fcinfo
            .args
            .get("rubric_id")
            .and_then(Value::as_str)
            .unwrap_or("alibaba_375");
        let period = fcinfo
            .args
            .get("period")
            .and_then(Value::as_str)
            .unwrap_or("2026-Q4");
        let rows_val = fcinfo
            .args
            .get("rows")
            .cloned()
            .unwrap_or_else(|| json!([]));
        let rows: Vec<rubric::RubricInputRow> = serde_json::from_value(rows_val)
            .map_err(|e| anyhow!("rows 参数反序列化失败: {e}"))?;
        let cfg = rubric::load_rubric_by_id(rubric_id)?;
        let report = rubric::evaluate_calibration_batch(&cfg, period, &rows);
        Ok(json!(report))
    }
}

struct ImCardRenderProc;

impl ProcRoutine for ImCardRenderProc {
    fn spec(&self) -> ProcSpec {
        ProcSpec {
            proc_name: "body_workforce_im_card",
            cli_path: &["workforce", "im-card"],
            rest_route: ("POST", "/api/v1/workforce/im-card"),
            profiles: &["full"],
            volatility: ProcVolatility::Immutable,
            autonomy_level: AutonomyLevel::L0Observe,
            input_schema: json!({
                "type": "object",
                "properties": {
                    "channel": { "type": "string" },
                    "rubric_id": { "type": "string" },
                    "period": { "type": "string" },
                    "timestamp": { "type": "integer" },
                    "rows": { "type": "array" }
                }
            }),
            provenance_rule: Some("签名密钥仅从环境变量读取，卡片严禁包含明文 secret"),
        }
    }

    fn invoke(&self, fcinfo: FunctionCallInfo, _ctx: &KernelServices) -> anyhow::Result<Value> {
        let channel_raw = fcinfo
            .args
            .get("channel")
            .and_then(Value::as_str)
            .unwrap_or("feishu");
        let channel = im_cards::ImChannel::parse_str(channel_raw)?;
        let rubric_id = fcinfo
            .args
            .get("rubric_id")
            .and_then(Value::as_str)
            .unwrap_or("alibaba_375");
        let period = fcinfo
            .args
            .get("period")
            .and_then(Value::as_str)
            .unwrap_or("2026-Q4");
        let ts = fcinfo
            .args
            .get("timestamp")
            .and_then(Value::as_i64)
            .unwrap_or(1_767_000_000);
        let rows_val = fcinfo
            .args
            .get("rows")
            .cloned()
            .unwrap_or_else(|| json!([]));
        let rows: Vec<rubric::RubricInputRow> = serde_json::from_value(rows_val)
            .map_err(|e| anyhow!("rows 参数反序列化失败: {e}"))?;
        let cfg = rubric::load_rubric_by_id(rubric_id)?;
        let report = rubric::evaluate_calibration_batch(&cfg, period, &rows);
        let secret = std::env::var("AGENT_BODY_IM_WEBHOOK_SECRET").ok();
        Ok(im_cards::render_calibration_card(
            channel,
            &report,
            ts,
            secret.as_deref(),
        ))
    }
}
