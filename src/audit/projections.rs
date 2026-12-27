use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use crate::audit::{chain, chain_projection, siem};
use crate::benchmark::provenance::sha256_hex;
use crate::storage::canonical::{load_canonical_audit_events, CanonicalAuditPayload};
use crate::storage::models::AuditEventRecord;
use crate::storage::{AuditStore, DuckDbStorageProvider, Storage, SyncPipeline};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectionKind {
    Audit,
    Chain,
    Siem,
    DuckDb,
}

impl ProjectionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ProjectionKind::Audit => "audit",
            ProjectionKind::Chain => "chain",
            ProjectionKind::Siem => "siem",
            ProjectionKind::DuckDb => "duckdb",
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ProjectionSelection {
    pub audit: bool,
    pub chain: bool,
    pub siem: bool,
    pub duckdb: bool,
}

impl ProjectionSelection {
    pub fn parse(raw: &str) -> Result<Self> {
        let mut selection = Self::default();
        for item in raw.split(',').map(str::trim).filter(|item| !item.is_empty()) {
            match item.to_ascii_lowercase().as_str() {
                "all" => {
                    selection = Self {
                        audit: true,
                        chain: true,
                        siem: true,
                        duckdb: true,
                    };
                }
                "audit" => selection.audit = true,
                "chain" | "jsonl" => selection.chain = true,
                "siem" => selection.siem = true,
                "duckdb" => selection.duckdb = true,
                _ => bail!("未知投影类型: {}（可选 all|audit|chain|siem|duckdb）", item),
            }
        }
        if !selection.audit && !selection.chain && !selection.siem && !selection.duckdb {
            bail!("至少选择一个投影类型");
        }
        Ok(selection)
    }

    fn kinds(self) -> Vec<ProjectionKind> {
        let mut kinds = Vec::new();
        if self.audit {
            kinds.push(ProjectionKind::Audit);
        }
        if self.chain {
            kinds.push(ProjectionKind::Chain);
        }
        if self.siem {
            kinds.push(ProjectionKind::Siem);
        }
        if self.duckdb {
            kinds.push(ProjectionKind::DuckDb);
        }
        kinds
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectionRebuildResult {
    pub kind: ProjectionKind,
    pub count: usize,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RebuildReport {
    pub applied: bool,
    pub source_events: usize,
    pub source_sha256: String,
    pub projections: Vec<ProjectionRebuildResult>,
    pub duration_ms: u128,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectionCheckResult {
    pub kind: ProjectionKind,
    pub ok: bool,
    pub expected_count: usize,
    pub actual_count: usize,
    pub first_difference: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckReport {
    pub ok: bool,
    pub source_events: usize,
    pub source_sha256: String,
    pub projections: Vec<ProjectionCheckResult>,
    pub duration_ms: u128,
}

fn snapshot_hash(payloads: &[CanonicalAuditPayload]) -> Result<String> {
    let mut entries = payloads
        .iter()
        .map(|payload| {
            Ok((
                payload.audit_record.event_id.clone(),
                serde_json::to_string(payload)?,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(sha256_hex(&entries.iter().map(|(_, value)| value.as_str()).collect::<Vec<_>>().join("\n")))
}

fn record_map(records: &[AuditEventRecord]) -> Result<BTreeMap<String, String>> {
    let mut map = BTreeMap::new();
    for rec in records {
        if map.insert(rec.event_id.clone(), serde_json::to_string(rec)?).is_some() {
            bail!("审计投影存在重复 event_id: {}", rec.event_id);
        }
    }
    Ok(map)
}

fn first_record_difference(expected: &[AuditEventRecord], actual: &[AuditEventRecord]) -> Result<Option<String>> {
    let expected = record_map(expected)?;
    let actual = record_map(actual)?;
    for (event_id, expected_value) in &expected {
        match actual.get(event_id) {
            None => return Ok(Some(format!("缺少审计事件: {}", event_id))),
            Some(actual_value) if actual_value != expected_value => {
                return Ok(Some(format!("审计事件内容不一致: {}", event_id)))
            }
            _ => {}
        }
    }
    for event_id in actual.keys() {
        if !expected.contains_key(event_id) {
            return Ok(Some(format!("存在多余审计事件: {}", event_id)));
        }
    }
    Ok(None)
}

fn resolve_chain_path(explicit: Option<&Path>) -> Result<PathBuf> {
    explicit
        .map(Path::to_path_buf)
        .or_else(chain::default_path)
        .ok_or_else(|| anyhow::anyhow!("未配置 JSONL 审计链路径，请传 --chain-path 或设置 AGENT_BODY_AUDIT_CHAIN"))
}

fn planned_count(kind: ProjectionKind, payloads: &[CanonicalAuditPayload]) -> usize {
    match kind {
        ProjectionKind::Chain => payloads
            .iter()
            .filter(|payload| chain::should_record_in_chain(&payload.audit_record))
            .count(),
        _ => payloads.len(),
    }
}

pub fn rebuild(
    storage: &Storage,
    selection: ProjectionSelection,
    apply: bool,
    duckdb_path: Option<&Path>,
    chain_path: Option<&Path>,
) -> Result<RebuildReport> {
    let start = Instant::now();
    let payloads = load_canonical_audit_events(storage.provider().as_ref())?;
    let source_sha256 = snapshot_hash(&payloads)?;
    let records = payloads
        .iter()
        .map(|payload| payload.audit_record.clone())
        .collect::<Vec<_>>();
    if !apply {
        return Ok(RebuildReport {
            applied: false,
            source_events: payloads.len(),
            source_sha256,
            projections: selection
                .kinds()
                .into_iter()
                .map(|kind| ProjectionRebuildResult {
                    kind,
                    count: planned_count(kind, &payloads),
                    status: "planned".to_string(),
                })
                .collect(),
            duration_ms: start.elapsed().as_millis(),
        });
    }

    let mut results = Vec::new();
    for kind in selection.kinds() {
        let count = match kind {
            ProjectionKind::Audit => {
                storage.provider().replace_audit_projection(&records)?;
                records.len()
            }
            ProjectionKind::Chain => {
                let path = resolve_chain_path(chain_path)?;
                chain_projection::rebuild(&path, &records)?
            }
            ProjectionKind::Siem => siem::rebuild(storage.provider().as_ref(), &payloads)?,
            ProjectionKind::DuckDb => {
                let path = duckdb_path.ok_or_else(|| {
                    anyhow::anyhow!("重建 DuckDB 投影必须提供 --duckdb-path")
                })?;
                let target = DuckDbStorageProvider::open(path)?;
                let pipeline = SyncPipeline::new(
                    storage.provider().clone(),
                    std::sync::Arc::new(target),
                );
                pipeline.sync_audit_records_only(&records)?
            }
        };
        results.push(ProjectionRebuildResult {
            kind,
            count,
            status: "rebuilt".to_string(),
        });
    }

    let after = load_canonical_audit_events(storage.provider().as_ref())?;
    if snapshot_hash(&after)? != source_sha256 {
        bail!("规范审计源在投影重建期间发生变化，请重试");
    }
    Ok(RebuildReport {
        applied: true,
        source_events: payloads.len(),
        source_sha256,
        projections: results,
        duration_ms: start.elapsed().as_millis(),
    })
}

pub fn check(
    storage: &Storage,
    selection: ProjectionSelection,
    duckdb_path: Option<&Path>,
    chain_path: Option<&Path>,
) -> Result<CheckReport> {
    let start = Instant::now();
    let payloads = load_canonical_audit_events(storage.provider().as_ref())?;
    let source_sha256 = snapshot_hash(&payloads)?;
    let records = payloads
        .iter()
        .map(|payload| payload.audit_record.clone())
        .collect::<Vec<_>>();
    let mut results = Vec::new();
    for kind in selection.kinds() {
        let (actual_count, first_difference) = match kind {
            ProjectionKind::Audit => {
                let actual = storage.provider().list_all_audit_events()?;
                let count = actual.len();
                (count, first_record_difference(&records, &actual)?)
            }
            ProjectionKind::Chain => {
                let path = resolve_chain_path(chain_path)?;
                chain_projection::check(&path, &records)?
            }
            ProjectionKind::Siem => siem::check(storage.provider().as_ref(), &payloads)?,
            ProjectionKind::DuckDb => {
                let path = duckdb_path.ok_or_else(|| {
                    anyhow::anyhow!("检查 DuckDB 投影必须提供 --duckdb-path")
                })?;
                if !path.exists() {
                    if records.is_empty() {
                        (0, None)
                    } else {
                        (0, Some("DuckDB 投影文件不存在".to_string()))
                    }
                } else {
                    match DuckDbStorageProvider::open_read_only(path) {
                        Ok(target) => {
                            let actual = target.list_all_audit_events()?;
                            let count = actual.len();
                            (count, first_record_difference(&records, &actual)?)
                        }
                        Err(e) => (0, Some(format!("DuckDB 投影无法只读打开: {}", e))),
                    }
                }
            }
        };
        results.push(ProjectionCheckResult {
            kind,
            ok: first_difference.is_none(),
            expected_count: planned_count(kind, &payloads),
            actual_count,
            first_difference,
        });
    }
    let after = load_canonical_audit_events(storage.provider().as_ref())?;
    if snapshot_hash(&after)? != source_sha256 {
        bail!("规范审计源在投影检查期间发生变化，请重试");
    }
    let ok = results.iter().all(|result| result.ok);
    Ok(CheckReport {
        ok,
        source_events: payloads.len(),
        source_sha256,
        projections: results,
        duration_ms: start.elapsed().as_millis(),
    })
}
