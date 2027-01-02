//! FDE 岗位包入库、属性图编织、策略耦合五路召回与开工工牌渲染（RFC 31 M1）。
//!
//! 严格零新增表原则：全部写入现有生产表 `assets` / `asset_segments` / `fact_nodes` /
//! `fact_edges` / `external_services` / `kernel_event_log(stream="fde_role_lifecycle")`。

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use agent_body_sdk::KernelEventRecord;
use anyhow::{bail, Context, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::ecosystem::role_pack::{
    has_secret_leak, resolve_corpus_files, sha256_hex, CorpusSourceSpec, RolePackBundle,
    FDE_ROLE_LIFECYCLE_STREAM,
};
use crate::scanner::redactor::PromptInjectionScanner;
use crate::storage::models::{
    AssetRecord, AssetSegmentRecord, ExternalServiceRecord,
};
use crate::storage::Storage;
use super::role_pack_chunking::{
    chunk_corpus_content, extract_ddl_entities, extract_match_tokens, extract_openapi_paths,
    slot_to_asset_type, upsert_edge, upsert_node,
};
pub(crate) use super::role_pack_chunking::summarize_snippet;

const ROLE_PACK_SOURCE_EXT: &str = "fde_role_pack";

// ── Public Options & Reports ──────────────────────────────────────────────────

#[derive(Debug, Clone, Default)]
pub struct RoleIngestOptions {
    pub dry_run: bool,
    pub allow_untrusted_text: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoleIngestReport {
    pub role_id: String,
    pub version: String,
    pub pack_sha256: String,
    pub dry_run: bool,
    pub ingested_assets: usize,
    pub ingested_segments: usize,
    pub graph_nodes_upserted: usize,
    pub graph_edges_upserted: usize,
    pub connectors_registered: usize,
    pub guard_nodes_upserted: usize,
    pub superseded_sources: Vec<String>,
    pub injection_warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttachedPolicy {
    pub policy_id: String,
    pub label: String,
    pub tier: String,
    pub verdict: String,
    pub tools: Vec<String>,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoleRecallHit {
    pub source_id: String,
    pub slot: String,
    pub asset_path: String,
    pub authority_rank: u8,
    pub score: f64,
    pub matched_channels: Vec<String>,
    pub snippet: String,
    pub superseded: bool,
    pub attached_policies: Vec<AttachedPolicy>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoleRecallReport {
    pub role_id: String,
    pub query: String,
    pub include_superseded: bool,
    pub hits: Vec<RoleRecallHit>,
    pub excluded_superseded_ids: Vec<String>,
    #[serde(default)]
    pub latency_ms: f64,
}

// ── Internal Prepared Corpus File ─────────────────────────────────────────────

struct PreparedCorpusFile {
    source: CorpusSourceSpec,
    rel_path: String,
    content: String,
}

// ── Ingestion & Graph Weaving ─────────────────────────────────────────────────

pub fn ingest_role_pack(
    storage: &Storage,
    pack_dir: &Path,
    opts: &RoleIngestOptions,
) -> Result<RoleIngestReport> {
    let bundle = RolePackBundle::load_from_dir(pack_dir)?;
    let role_id = bundle.role.role.id.clone();

    // 1. Fail-closed 安全门禁：在任何 DB 写入前完成全量语料密钥与间接注入扫描
    let mut prepared = Vec::new();
    let mut injection_warnings = Vec::new();
    for src in &bundle.corpus.sources {
        let files = resolve_corpus_files(&bundle.pack_dir, src)?;
        for file_path in files {
            let rel_path = file_path
                .strip_prefix(&bundle.pack_dir)
                .unwrap_or(&file_path)
                .to_string_lossy()
                .replace('\\', "/");
            let raw = fs::read_to_string(&file_path)
                .with_context(|| format!("读取语料文本失败: {}", file_path.display()))?;
            if has_secret_leak(&raw) {
                bail!(
                    "语料安全门禁阻断: source='{}' file='{}' 检测到明文密钥或私钥内容，请脱敏后重试",
                    src.id,
                    rel_path
                );
            }
            let scan = PromptInjectionScanner::scan_and_sanitize(&raw);
            let content = if scan.suspected {
                if !opts.allow_untrusted_text {
                    bail!(
                        "语料抗投毒门禁阻断: source='{}' file='{}' 检测到可疑间接提示词注入 {:?}（如确为可信测试语料请显式传 --allow-untrusted-text）",
                        src.id,
                        rel_path,
                        scan.matched_patterns
                    );
                }
                injection_warnings.push(format!("{}: {:?}", rel_path, scan.matched_patterns));
                scan.sanitized
            } else {
                raw
            };
            prepared.push(PreparedCorpusFile {
                source: src.clone(),
                rel_path,
                content,
            });
        }
    }

    if opts.dry_run {
        let superseded_sources: Vec<String> = bundle
            .corpus
            .sources
            .iter()
            .filter_map(|s| s.supersedes.clone())
            .collect();
        return Ok(RoleIngestReport {
            role_id,
            version: bundle.role.role.version.clone(),
            pack_sha256: bundle.pack_sha256.clone(),
            dry_run: true,
            ingested_assets: prepared.len(),
            ingested_segments: prepared
                .iter()
                .map(|p| chunk_corpus_content(&p.source, &p.content).len())
                .sum(),
            graph_nodes_upserted: 0,
            graph_edges_upserted: 0,
            connectors_registered: bundle.connectors.connector_names().len(),
            guard_nodes_upserted: bundle.guards.domain_guards.len(),
            superseded_sources,
            injection_warnings,
        });
    }

    let mut nodes_upserted = 0usize;
    let mut edges_upserted = 0usize;
    let mut segments_total = 0usize;
    let mut superseded_sources = Vec::new();
    let mut source_text_map: HashMap<String, String> = HashMap::new();
    let mut table_docs: Vec<(String, String, String)> = Vec::new(); // (table_node_id, table_name, source_id)
    let mut api_docs: Vec<(String, String, String)> = Vec::new(); // (api_node_id, api_path, source_id)

    // 2. 写入岗位锚点节点
    let role_node_id = format!("role:{role_id}");
    upsert_node(
        storage,
        &role_node_id,
        "domain_term",
        &role_id,
        &bundle.role.role.display_name,
        json!({
            "kind": "fde_role",
            "version": bundle.role.role.version,
            "autonomy_level": bundle.role.role.autonomy_level,
            "org_unit": bundle.role.role.org_unit,
            "pack_sha256": bundle.pack_sha256,
        }),
    )?;
    nodes_upserted += 1;

    // 3. 写入 6 槽位语料资产、切片与结构化属性图节点
    for item in &prepared {
        let asset_path = format!("role-pack://{}/{}/{}", role_id, item.source.id, item.rel_path);
        let asset_type = slot_to_asset_type(&item.source.slot);
        let mut tags = vec![
            format!("role:{role_id}"),
            format!("slot:{}", item.source.slot),
            format!("source:{}", item.source.id),
            format!("authority:{}", item.source.authority_rank),
            format!("pack_sha256:{}", bundle.pack_sha256),
        ];
        for t in &item.source.tags {
            if !tags.contains(t) {
                tags.push(t.clone());
            }
        }
        let desc_kv = json!({
            "fde_role_id": role_id,
            "source_id": item.source.id,
            "slot": item.source.slot,
            "authority_rank": item.source.authority_rank,
            "effective_date": item.source.effective_date,
            "supersedes": item.source.supersedes,
            "pack_sha256": bundle.pack_sha256,
            "modality": "text",
        });

        let asset = AssetRecord {
            id: sha256_hex(asset_path.as_bytes()),
            path: asset_path.clone(),
            asset_type: asset_type.to_string(),
            owner: item
                .source
                .owner
                .clone()
                .unwrap_or_else(|| bundle.role.role.owner.clone()),
            security_level: item.source.security_level.clone(),
            scan_tier: "deep".to_string(),
            description: Some(format!(
                "[{} | {}] {}",
                role_id, item.source.slot, item.rel_path
            )),
            desc_kv,
            usage: Some(format!("FDE 岗位包 {role_id} 槽位 {} 语料", item.source.slot)),
            size_bytes: Some(item.content.len() as i64),
            file_count: Some(1),
            tags,
            status: "active".to_string(),
        };
        storage.upsert_asset(&asset)?;
        storage.update_asset_content(&asset_path, &item.content)?;

        let chunks = chunk_corpus_content(&item.source, &item.content);
        let now_iso = Utc::now().to_rfc3339();
        let seg_records: Vec<AssetSegmentRecord> = chunks
            .into_iter()
            .enumerate()
            .map(|(idx, ch)| AssetSegmentRecord {
                id: format!("{}#seg:{idx}", asset.id),
                asset_path: asset_path.clone(),
                segment_index: idx as i64,
                segment_kind: ch.kind,
                locator: ch.locator,
                title: ch.title,
                semantic_summary: summarize_snippet(&ch.text, 140),
                content_sha256: sha256_hex(ch.text.as_bytes()),
                content_text: ch.text,
                entities_json: "[]".to_string(),
                modality: "text".to_string(),
                extraction_tier: "L1".to_string(),
                embedding: Vec::new(),
                updated_at: Some(now_iso.clone()),
            })
            .collect();
        segments_total += seg_records.len();
        storage.replace_asset_segments(&asset_path, &seg_records)?;

        source_text_map
            .entry(item.source.id.clone())
            .and_modify(|s| {
                s.push('\n');
                s.push_str(&item.content);
            })
            .or_insert_with(|| item.content.clone());

        let src_node_id = format!("role_asset:{role_id}:{}", item.source.id);
        let src_node_type = if item.source.slot == "sop_runbook" {
            "knowhow"
        } else {
            "file"
        };
        upsert_node(
            storage,
            &src_node_id,
            src_node_type,
            &item.source.id,
            &format!("[{}] {}", item.source.slot, item.source.id),
            json!({
                "role_id": role_id,
                "source_id": item.source.id,
                "slot": item.source.slot,
                "authority_rank": item.source.authority_rank,
                "asset_path": asset_path,
            }),
        )?;
        nodes_upserted += 1;

        upsert_edge(
            storage,
            &src_node_id,
            &role_node_id,
            "part_of",
            "L1_EXPLICIT",
            json!({ "slot": item.source.slot }),
        )?;
        edges_upserted += 1;

        if let Some(old_id) = &item.source.supersedes {
            let old_node_id = format!("role_asset:{role_id}:{old_id}");
            upsert_node(
                storage,
                &old_node_id,
                src_node_type,
                old_id,
                &format!("[superseded] {old_id}"),
                json!({ "role_id": role_id, "source_id": old_id }),
            )?;
            upsert_edge(
                storage,
                &src_node_id,
                &old_node_id,
                "supersedes",
                "L1_EXPLICIT",
                json!({ "role_id": role_id }),
            )?;
            nodes_upserted += 1;
            edges_upserted += 1;
            if !superseded_sources.contains(old_id) {
                superseded_sources.push(old_id.clone());
            }
        }

        if item.source.slot == "data_schema" {
            let extracted = extract_ddl_entities(&item.content);
            for tbl in extracted.tables {
                let tbl_node_id = format!("table:{role_id}:{}", tbl.name);
                upsert_node(
                    storage,
                    &tbl_node_id,
                    "domain_term",
                    &tbl.name,
                    &format!("table:{}", tbl.name),
                    json!({
                        "role_id": role_id,
                        "kind": "db_table",
                        "source_id": item.source.id,
                        "pii_columns": tbl.pii_columns,
                    }),
                )?;
                upsert_edge(
                    storage,
                    &tbl_node_id,
                    &src_node_id,
                    "documented_by",
                    "L1_EXPLICIT",
                    json!({}),
                )?;
                nodes_upserted += 1;
                edges_upserted += 1;
                table_docs.push((tbl_node_id, tbl.name, item.source.id.clone()));
            }
            for (child, parent) in extracted.references {
                let c_id = format!("table:{role_id}:{child}");
                let p_id = format!("table:{role_id}:{parent}");
                upsert_edge(storage, &c_id, &p_id, "depends_on", "L1_EXPLICIT", json!({}))?;
                edges_upserted += 1;
            }
        }

        if item.source.slot == "system_api" {
            for api_path in extract_openapi_paths(&item.content) {
                let api_node_id = format!("api:{role_id}:{api_path}");
                upsert_node(
                    storage,
                    &api_node_id,
                    "service",
                    &api_path,
                    &format!("api:{api_path}"),
                    json!({
                        "role_id": role_id,
                        "kind": "api_endpoint",
                        "source_id": item.source.id,
                    }),
                )?;
                upsert_edge(
                    storage,
                    &api_node_id,
                    &src_node_id,
                    "documented_by",
                    "L1_EXPLICIT",
                    json!({}),
                )?;
                nodes_upserted += 1;
                edges_upserted += 1;
                api_docs.push((api_node_id, api_path, item.source.id.clone()));
            }
        }
    }

    // 4. 编织 guards.toml 策略护栏节点与 applies_when 边（供策略耦合召回使用）
    let mut guard_nodes_upserted = 0usize;
    for guard in &bundle.guards.domain_guards {
        let guard_node_id = format!("guard:{role_id}:{}", guard.id);
        upsert_node(
            storage,
            &guard_node_id,
            "knowhow",
            &guard.id,
            &format!("[{}] {}", guard.tier.as_str(), guard.id),
            json!({
                "role_id": role_id,
                "kind": "guard_policy",
                "pack_id": bundle.guards.pack.id,
                "tier": guard.tier.as_str(),
                "verdict": guard.verdict.as_str(),
                "upstream": guard.upstream,
                "tools": guard.tools,
                "reason": guard.reason,
                "prescription": guard.prescription,
            }),
        )?;
        guard_nodes_upserted += 1;
        nodes_upserted += 1;

        let guard_tokens = extract_match_tokens(&format!(
            "{} {} {} {} {}",
            guard.id,
            guard.upstream,
            guard.tools.join(" "),
            guard.pattern,
            guard.reason
        ));

        for src in &bundle.corpus.sources {
            if src.slot != "sop_runbook" && src.slot != "data_schema" && src.slot != "system_api" {
                continue;
            }
            let text_lower = source_text_map
                .get(&src.id)
                .map(|s| s.to_lowercase())
                .unwrap_or_default();
            let id_lower = src.id.to_lowercase();
            let matched = guard_tokens
                .iter()
                .any(|tok| text_lower.contains(tok.as_str()) || id_lower.contains(tok.as_str()))
                || src.slot == "sop_runbook";
            if matched {
                let src_node_id = format!("role_asset:{role_id}:{}", src.id);
                upsert_edge(
                    storage,
                    &src_node_id,
                    &guard_node_id,
                    "applies_when",
                    "L1_EXPLICIT",
                    json!({ "tier": guard.tier.as_str() }),
                )?;
                edges_upserted += 1;
            }
        }
        for (tbl_node_id, tbl_name, _) in &table_docs {
            let tbl_l = tbl_name.to_lowercase();
            if guard_tokens.iter().any(|t| tbl_l.contains(t.as_str())) {
                upsert_edge(
                    storage,
                    tbl_node_id,
                    &guard_node_id,
                    "applies_when",
                    "L1_EXPLICIT",
                    json!({ "tier": guard.tier.as_str() }),
                )?;
                edges_upserted += 1;
            }
        }
        for (api_node_id, api_path, _) in &api_docs {
            let api_l = api_path.to_lowercase();
            if guard_tokens.iter().any(|t| api_l.contains(t.as_str())) {
                upsert_edge(
                    storage,
                    api_node_id,
                    &guard_node_id,
                    "applies_when",
                    "L1_EXPLICIT",
                    json!({ "tier": guard.tier.as_str() }),
                )?;
                edges_upserted += 1;
            }
        }
    }

    // 5. 注册脱敏外部连接器到 external_services 并连线 uses_tool
    let mut connectors_registered = 0usize;
    for c in &bundle.connectors.mcp {
        let svc_name = format!("fde:{role_id}:{}", c.name);
        let endpoint = if c.endpoint.is_empty() {
            format!("stdio://{}", c.command)
        } else {
            c.endpoint.clone()
        };
        let rec = ExternalServiceRecord {
            id: sha256_hex(svc_name.as_bytes()),
            service_name: svc_name.clone(),
            category: "mcp".to_string(),
            endpoint,
            protocol: "mcp".to_string(),
            capabilities: c.capabilities.clone(),
            auth_type: c.auth_type.clone(),
            auth_env_var: c.auth_env_var.clone(),
            health_endpoint: c.health_endpoint.clone(),
            usage_example: c.usage_example.clone(),
            status: "active".to_string(),
            last_checked_at: None,
        };
        super::contacts::ExternalContactsManager::validate_record(&rec)?;
        storage.upsert_external_service(&rec)?;
        let conn_node_id = format!("conn:{role_id}:{}", c.name);
        upsert_node(
            storage,
            &conn_node_id,
            "tool",
            &c.name,
            &format!("mcp:{}", c.name),
            json!({ "role_id": role_id, "mode": c.mode, "protocol": "mcp" }),
        )?;
        upsert_edge(
            storage,
            &role_node_id,
            &conn_node_id,
            "uses_tool",
            "L1_EXPLICIT",
            json!({ "mode": c.mode }),
        )?;
        connectors_registered += 1;
        nodes_upserted += 1;
        edges_upserted += 1;
    }
    for c in &bundle.connectors.api {
        let svc_name = format!("fde:{role_id}:{}", c.name);
        let rec = ExternalServiceRecord {
            id: sha256_hex(svc_name.as_bytes()),
            service_name: svc_name,
            category: "http_api".to_string(),
            endpoint: c.endpoint.clone(),
            protocol: "http".to_string(),
            capabilities: c.capabilities.clone(),
            auth_type: c.auth_type.clone(),
            auth_env_var: c.auth_env_var.clone(),
            health_endpoint: c.health_endpoint.clone(),
            usage_example: c.usage_example.clone(),
            status: "active".to_string(),
            last_checked_at: None,
        };
        super::contacts::ExternalContactsManager::validate_record(&rec)?;
        storage.upsert_external_service(&rec)?;
        let conn_node_id = format!("conn:{role_id}:{}", c.name);
        upsert_node(
            storage,
            &conn_node_id,
            "service",
            &c.name,
            &format!("api:{}", c.name),
            json!({ "role_id": role_id, "mode": c.mode, "protocol": "http" }),
        )?;
        upsert_edge(
            storage,
            &role_node_id,
            &conn_node_id,
            "uses_tool",
            "L1_EXPLICIT",
            json!({ "mode": c.mode }),
        )?;
        connectors_registered += 1;
        nodes_upserted += 1;
        edges_upserted += 1;
    }
    for c in &bundle.connectors.databases {
        let svc_name = format!("fde:{role_id}:{}", c.name);
        let rec = ExternalServiceRecord {
            id: sha256_hex(svc_name.as_bytes()),
            service_name: svc_name,
            category: "database".to_string(),
            endpoint: c.endpoint.clone(),
            protocol: if c.engine.is_empty() {
                "postgres".to_string()
            } else {
                c.engine.clone()
            },
            capabilities: c.capabilities.clone(),
            auth_type: c.auth_type.clone(),
            auth_env_var: c.dsn_env.clone(),
            health_endpoint: c.health_endpoint.clone(),
            usage_example: c.usage_example.clone(),
            status: "active".to_string(),
            last_checked_at: None,
        };
        super::contacts::ExternalContactsManager::validate_record(&rec)?;
        storage.upsert_external_service(&rec)?;
        let conn_node_id = format!("conn:{role_id}:{}", c.name);
        upsert_node(
            storage,
            &conn_node_id,
            "service",
            &c.name,
            &format!("db:{}", c.name),
            json!({ "role_id": role_id, "mode": c.mode, "engine": c.engine }),
        )?;
        upsert_edge(
            storage,
            &role_node_id,
            &conn_node_id,
            "uses_tool",
            "L1_EXPLICIT",
            json!({ "mode": c.mode }),
        )?;
        connectors_registered += 1;
        nodes_upserted += 1;
        edges_upserted += 1;
    }

    // 6. 记录规范事件流 fde_role_lifecycle
    append_lifecycle_event(
        storage,
        "role_ingested",
        &role_id,
        json!({
            "role_id": role_id,
            "version": bundle.role.role.version,
            "pack_sha256": bundle.pack_sha256,
            "ingested_assets": prepared.len(),
            "ingested_segments": segments_total,
            "connectors_registered": connectors_registered,
            "guard_nodes_upserted": guard_nodes_upserted,
            "superseded_sources": superseded_sources,
        }),
    )?;

    crate::ecosystem::role_pack_m3::emit_fde_role_telemetry(storage, "role_ingest", "ok", &role_id, &bundle.role.role.version);
    Ok(RoleIngestReport {
        role_id,
        version: bundle.role.role.version,
        pack_sha256: bundle.pack_sha256,
        dry_run: false,
        ingested_assets: prepared.len(),
        ingested_segments: segments_total,
        graph_nodes_upserted: nodes_upserted,
        graph_edges_upserted: edges_upserted,
        connectors_registered,
        guard_nodes_upserted,
        superseded_sources,
        injection_warnings,
    })
}

pub use crate::ecosystem::role_pack_recall::{recall_for_role, render_active_role_brief_badge};

// ── Event Log Helper ──────────────────────────────────────────────────────────

pub(crate) fn append_lifecycle_event(
    storage: &Storage,
    event_type: &str,
    role_id: &str,
    payload: Value,
) -> Result<()> {
    let payload_bytes = serde_json::to_vec(&payload)?;
    let rec = KernelEventRecord {
        schema_version: agent_body_sdk::KERNEL_EVENT_SCHEMA_VERSION,
        event_id: format!("fde-{}-{}", event_type, Uuid::new_v4().simple()),
        stream: FDE_ROLE_LIFECYCLE_STREAM.to_string(),
        event_type: event_type.to_string(),
        source_ext: ROLE_PACK_SOURCE_EXT.to_string(),
        entity_id: Some(format!("role:{role_id}")),
        occurred_at: Utc::now().to_rfc3339(),
        payload,
        evidence_sha256: sha256_hex(&payload_bytes),
        action: None,
    };
    storage
        .provider()
        .event_append(FDE_ROLE_LIFECYCLE_STREAM, &rec)
}

