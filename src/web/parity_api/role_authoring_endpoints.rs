//! RFC 31 Web-Native FDE Role Authoring & Lifecycle Endpoints
//!
//! - `POST /api/v1/body/roles` — 创建/导入岗位包并可选自动入库
//! - `GET  /api/v1/body/roles/:id/assets` — 查看已入库语料资产与受管 TOML 清单
//! - `POST /api/v1/body/roles/:id/assets` — 录入/更新 6 槽位企业语料、连接器 (env-var-only) 与护栏规则
//! - `POST /api/v1/body/roles/:id/ingest` — 触发全量安全扫描与图谱编织入库
//! - `POST /api/v1/body/roles/:id/exam` — 在隔离沙盒中运行岗位考卷
//! - `POST /api/v1/body/roles/:id/promote` — 基于 `exam_passed` SHA256 指纹签字晋升

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::body::capsule_lease::resolve_storage_data_dir;
use crate::body::AutonomyEnvelope;
use crate::ecosystem::gene_pack::{DomainGuardSpec, GenePackManifest, GuardVerdictKind, ReversibilityTier};
use crate::ecosystem::role_pack::{
    has_secret_leak, init_role_pack_scaffold, ApiConnectorSpec, ConnectorsManifest, CorpusManifest,
    CorpusSourceSpec, DbConnectorSpec, McpConnectorSpec, RoleManifest, VALID_SLOTS,
};
use crate::ecosystem::role_pack_exam::{
    promote_role_pack, run_role_exam, RoleExamOptions, RolePromoteOptions,
};
use crate::ecosystem::role_pack_ops::{ingest_role_pack, RoleIngestOptions};
use crate::scanner::redactor::PromptInjectionScanner;
use crate::storage::Storage;
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, StatusCode};

use super::check_auth;

fn default_true() -> bool {
    true
}

fn default_autonomy() -> String {
    "L1".to_string()
}

fn default_security_level() -> String {
    "internal".to_string()
}

fn default_authority_rank() -> u8 {
    70
}

fn default_connector_mode() -> String {
    "read_only".to_string()
}

/// 校验安全的 ASCII 标识符（仅允许 `[A-Za-z0-9_-]`，长度 2..=64）
pub fn validate_safe_slug(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if !(2..=64).contains(&trimmed.len()) {
        return Err("标识符长度必须在 2..=64 个字符之间".to_string());
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("标识符仅允许 ASCII 字母、数字、'-' 与 '_'".to_string());
    }
    Ok(trimmed.to_string())
}

fn resolve_managed_role_pack_dir(
    storage: &Storage,
    role_id: &str,
    explicit_pack_dir: Option<&str>,
) -> Result<PathBuf, String> {
    let clean_id = validate_safe_slug(role_id)?;
    if let Some(raw) = explicit_pack_dir.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(reason) = AutonomyEnvelope::is_forbidden_target(raw) {
            return Err(format!("禁止访问受保护路径: {reason}"));
        }
        let path = PathBuf::from(raw);
        if !path.is_absolute() {
            return Err("pack_dir 必须为绝对路径".to_string());
        }
        return Ok(path);
    }
    let Some(data_dir) = resolve_storage_data_dir(storage) else {
        return Err(
            "当前存储实例为内存数据库（无持久化 data_dir），请显式传入 pack_dir".to_string(),
        );
    };
    let root = data_dir.join("role_packs");
    let target = root.join(&clean_id);
    if !target.starts_with(&root) {
        return Err("目标岗位包路径越界".to_string());
    }
    Ok(target)
}

fn check_text_safe(label: &str, text: &str, allow_untrusted_text: bool) -> Result<(), String> {
    if has_secret_leak(text) {
        return Err(format!("{label} 检测到明文密钥或敏感凭据，已按 fail-closed 拦截"));
    }
    let scan = PromptInjectionScanner::scan_and_sanitize(text);
    if scan.suspected && !allow_untrusted_text {
        return Err(format!(
            "{label} 检测到潜在 Prompt Injection 载荷 ({} 处)，已拦截",
            scan.matched_patterns.len()
        ));
    }
    Ok(())
}

fn write_toml_atomic(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {e}"))?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, content).map_err(|e| format!("写入临时文件失败: {e}"))?;
    fs::rename(&tmp, path).map_err(|e| format!("原子落盘失败: {e}"))?;
    Ok(())
}

#[derive(Debug, Deserialize)]
struct CreateRoleBody {
    role_id: String,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    org_unit: Option<String>,
    #[serde(default)]
    owner: Option<String>,
    #[serde(default)]
    tenant_id: Option<String>,
    #[serde(default = "default_autonomy")]
    autonomy_level: String,
    #[serde(default)]
    responsibilities: Vec<String>,
    #[serde(default)]
    forbidden_actions: Vec<String>,
    #[serde(default)]
    pack_dir: Option<String>,
    #[serde(default)]
    force: bool,
    #[serde(default = "default_true")]
    auto_ingest: bool,
    #[serde(default)]
    allow_untrusted_text: bool,
}

#[derive(Debug, Serialize)]
struct CreateRoleResponse {
    role_id: String,
    pack_dir: String,
    created_files: Vec<String>,
    ingested: bool,
    ingest_report: Option<Value>,
}

/// `POST /api/v1/body/roles`
pub fn handle_role_create(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) {
        return resp;
    }
    let body: CreateRoleBody = match req.json() {
        Ok(v) => v,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}")),
    };
    let role_id = match validate_safe_slug(&body.role_id) {
        Ok(v) => v,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e),
    };
    let pack_dir = match resolve_managed_role_pack_dir(storage, &role_id, body.pack_dir.as_deref())
    {
        Ok(p) => p,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e),
    };

    if let Some(summary) = body.summary.as_deref() {
        if let Err(e) = check_text_safe("summary", summary, body.allow_untrusted_text) {
            return WebResponse::error(StatusCode::BAD_REQUEST, &e);
        }
    }
    for (idx, r) in body.responsibilities.iter().enumerate() {
        if let Err(e) = check_text_safe(
            &format!("responsibilities[{idx}]"),
            r,
            body.allow_untrusted_text,
        ) {
            return WebResponse::error(StatusCode::BAD_REQUEST, &e);
        }
    }

    let is_import_existing = body
        .pack_dir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_some()
        && pack_dir.join("role.toml").exists()
        && !body.force;

    let created_files = if is_import_existing {
        Vec::new()
    } else {
        let init = match init_role_pack_scaffold(
            &pack_dir,
            &role_id,
            body.display_name.as_deref(),
            body.force,
        ) {
            Ok(r) => r,
            Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
        };
        let role_toml_path = pack_dir.join("role.toml");
        if let Ok(raw) = fs::read_to_string(&role_toml_path) {
            if let Ok(mut manifest) = toml::from_str::<RoleManifest>(&raw) {
                if let Some(name) = body.display_name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    manifest.role.display_name = name.to_string();
                }
                if let Some(s) = body.summary.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    manifest.role.summary = s.to_string();
                }
                if let Some(v) = body.org_unit.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    manifest.role.org_unit = v.to_string();
                }
                if let Some(v) = body.owner.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    manifest.role.owner = v.to_string();
                }
                if let Some(v) = body.tenant_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    manifest.role.tenant_id = v.to_string();
                }
                let lvl = body.autonomy_level.trim();
                if matches!(lvl, "L0" | "L1" | "L2" | "L3") {
                    manifest.role.autonomy_level = lvl.to_string();
                }
                if !body.responsibilities.is_empty() {
                    manifest.role.responsibilities = body
                        .responsibilities
                        .iter()
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                }
                if !body.forbidden_actions.is_empty() {
                    manifest.role.forbidden_actions = body
                        .forbidden_actions
                        .iter()
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                }
                if let Ok(serialized) = toml::to_string_pretty(&manifest) {
                    if let Err(e) = write_toml_atomic(&role_toml_path, &serialized) {
                        return WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e);
                    }
                }
            }
        }
        init.created_files
    };

    let (ingested, ingest_report) = if body.auto_ingest {
        let opts = RoleIngestOptions {
            dry_run: false,
            allow_untrusted_text: body.allow_untrusted_text,
        };
        match ingest_role_pack(storage, &pack_dir, &opts) {
            Ok(rep) => (true, Some(json!(rep))),
            Err(e) => {
                return WebResponse::error(
                    StatusCode::BAD_REQUEST,
                    &format!("岗位包已创建，但自动入库失败: {e}"),
                );
            }
        }
    } else {
        (false, None)
    };

    WebResponse::success(CreateRoleResponse {
        role_id,
        pack_dir: pack_dir.to_string_lossy().to_string(),
        created_files,
        ingested,
        ingest_report,
    })
}

/// `GET /api/v1/body/roles/:id/assets`
pub fn handle_role_assets_get(
    req: &HttpRequest,
    storage: &Storage,
    role_id: &str,
) -> HttpResponse {
    let prefix = format!("role-pack://{role_id}/");
    let assets: Vec<Value> = storage
        .provider()
        .list_assets(500)
        .unwrap_or_default()
        .into_iter()
        .filter(|a| a.path.starts_with(&prefix))
        .map(|a| {
            let short_name = a.path.rsplit('/').next().unwrap_or(&a.path);
            json!({
                "id": a.id,
                "path": a.path,
                "name": short_name,
                "asset_type": a.asset_type,
                "security_level": a.security_level,
                "summary": a.description,
                "tags": a.tags,
                "status": a.status,
            })
        })
        .collect();

    let explicit = req.query_params.get("pack_dir").map(String::as_str);
    let managed_dir = resolve_managed_role_pack_dir(storage, role_id, explicit).ok();
    let dir_exists = managed_dir.as_ref().is_some_and(|p| p.join("role.toml").exists());

    let (role_manifest, corpus_manifest, connectors_manifest, guards_manifest) = if dir_exists {
        if let Some(dir) = managed_dir.as_ref() {
            let role_m = fs::read_to_string(dir.join("role.toml"))
                .ok()
                .and_then(|s| toml::from_str::<RoleManifest>(&s).ok());
            let corpus_m = fs::read_to_string(dir.join("corpus.toml"))
                .ok()
                .and_then(|s| toml::from_str::<CorpusManifest>(&s).ok());
            let conn_m = fs::read_to_string(dir.join("connectors.toml"))
                .ok()
                .and_then(|s| toml::from_str::<ConnectorsManifest>(&s).ok());
            let guard_m = fs::read_to_string(dir.join("guards.toml"))
                .ok()
                .and_then(|s| toml::from_str::<GenePackManifest>(&s).ok());
            (role_m, corpus_m, conn_m, guard_m)
        } else {
            (None, None, None, None)
        }
    } else {
        (None, None, None, None)
    };

    WebResponse::success(json!({
        "role_id": role_id,
        "pack_dir": managed_dir.map(|p| p.to_string_lossy().to_string()),
        "managed_exists": dir_exists,
        "ingested_assets": assets,
        "role": role_manifest,
        "corpus": corpus_manifest,
        "connectors": connectors_manifest,
        "guards": guards_manifest,
    }))
}

#[derive(Debug, Deserialize)]
struct UpsertRoleAssetBody {
    kind: String,
    #[serde(default)]
    pack_dir: Option<String>,
    #[serde(default = "default_true")]
    auto_ingest: bool,
    #[serde(default)]
    allow_untrusted_text: bool,
    // corpus
    #[serde(default)]
    source_id: Option<String>,
    #[serde(default)]
    slot: Option<String>,
    #[serde(default)]
    filename: Option<String>,
    #[serde(default)]
    content: Option<String>,
    #[serde(default = "default_security_level")]
    security_level: String,
    #[serde(default = "default_authority_rank")]
    authority_rank: u8,
    #[serde(default)]
    owner: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    // connectors
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    engine: Option<String>,
    #[serde(default)]
    endpoint: Option<String>,
    #[serde(default)]
    command: Option<String>,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    auth_type: Option<String>,
    #[serde(default)]
    dsn_env: Option<String>,
    #[serde(default)]
    auth_env_var: Option<String>,
    #[serde(default)]
    capabilities: Option<String>,
    #[serde(default)]
    usage_example: Option<String>,
    #[serde(default = "default_connector_mode")]
    mode: String,
    // guard_rule
    #[serde(default)]
    guard_id: Option<String>,
    #[serde(default)]
    upstream: Option<String>,
    #[serde(default)]
    tools: Vec<String>,
    #[serde(default)]
    arg_field: Option<String>,
    #[serde(default)]
    pattern: Option<String>,
    #[serde(default)]
    tier: Option<String>,
    #[serde(default)]
    verdict: Option<String>,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    prescription: Option<String>,
}

/// `POST /api/v1/body/roles/:id/assets`
pub fn handle_role_asset_upsert(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
    role_id: &str,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) {
        return resp;
    }
    let body: UpsertRoleAssetBody = match req.json() {
        Ok(v) => v,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}")),
    };
    let pack_dir = match resolve_managed_role_pack_dir(storage, role_id, body.pack_dir.as_deref()) {
        Ok(p) => p,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e),
    };
    if !pack_dir.join("role.toml").exists() {
        return WebResponse::error(
            StatusCode::NOT_FOUND,
            "未找到受管岗位包目录，请先创建岗位包或传入正确的 pack_dir",
        );
    }

    let result = match body.kind.trim() {
        "corpus" => upsert_corpus_asset(&pack_dir, &body),
        "connector_db" | "connector_api" | "connector_mcp" => {
            upsert_connector_asset(&pack_dir, &body)
        }
        "guard_rule" => upsert_guard_rule(&pack_dir, &body),
        other => Err(format!(
            "不支持的资产类型: '{other}'（可选: corpus / connector_db / connector_api / connector_mcp / guard_rule）"
        )),
    };
    let saved_ref = match result {
        Ok(s) => s,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e),
    };

    let (ingested, ingest_report) = if body.auto_ingest {
        let opts = RoleIngestOptions {
            dry_run: false,
            allow_untrusted_text: body.allow_untrusted_text,
        };
        match ingest_role_pack(storage, &pack_dir, &opts) {
            Ok(rep) => (true, Some(json!(rep))),
            Err(e) => {
                return WebResponse::error(
                    StatusCode::BAD_REQUEST,
                    &format!("资产已写入 ({saved_ref})，但自动入库失败: {e}"),
                );
            }
        }
    } else {
        (false, None)
    };

    WebResponse::success(json!({
        "role_id": role_id,
        "kind": body.kind,
        "saved": saved_ref,
        "ingested": ingested,
        "ingest_report": ingest_report,
    }))
}

fn upsert_corpus_asset(pack_dir: &Path, body: &UpsertRoleAssetBody) -> Result<String, String> {
    let source_id = validate_safe_slug(body.source_id.as_deref().unwrap_or(""))?;
    let slot = body.slot.as_deref().unwrap_or("").trim();
    if !VALID_SLOTS.contains(&slot) {
        return Err(format!("非法 slot '{slot}'，仅支持 {VALID_SLOTS:?}"));
    }
    let content = body.content.as_deref().unwrap_or("");
    if content.trim().is_empty() {
        return Err("语料 content 不能为空".to_string());
    }
    check_text_safe("corpus content", content, body.allow_untrusted_text)?;

    let raw_name = body
        .filename
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&source_id);
    let stem = raw_name
        .strip_suffix(".md")
        .or_else(|| raw_name.strip_suffix(".txt"))
        .unwrap_or(raw_name);
    let safe_stem = validate_safe_slug(stem)?;
    let ext = if raw_name.ends_with(".txt") { "txt" } else { "md" };
    let rel_path = format!("docs/{safe_stem}.{ext}");
    let full_path = pack_dir.join(&rel_path);
    write_toml_atomic(&full_path, content)?;

    let corpus_path = pack_dir.join("corpus.toml");
    let raw_corpus = fs::read_to_string(&corpus_path).map_err(|e| format!("读取 corpus.toml 失败: {e}"))?;
    let mut manifest = CorpusManifest::from_toml_str(&raw_corpus).map_err(|e| e.to_string())?;
    let spec = CorpusSourceSpec {
        id: source_id.clone(),
        slot: slot.to_string(),
        path: rel_path.clone(),
        security_level: body.security_level.trim().to_string(),
        authority_rank: body.authority_rank.clamp(1, 100),
        effective_date: Some(chrono::Utc::now().format("%Y-%m-%d").to_string()),
        supersedes: None,
        chunking: Some("heading".to_string()),
        owner: body.owner.clone().filter(|s| !s.trim().is_empty()),
        tags: body.tags.clone(),
    };
    if let Some(existing) = manifest.sources.iter_mut().find(|s| s.id == source_id) {
        *existing = spec;
    } else {
        manifest.sources.push(spec);
    }
    manifest.validate().map_err(|e| e.to_string())?;
    let serialized = toml::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    write_toml_atomic(&corpus_path, &serialized)?;
    Ok(rel_path)
}

fn upsert_connector_asset(pack_dir: &Path, body: &UpsertRoleAssetBody) -> Result<String, String> {
    let name = validate_safe_slug(body.name.as_deref().unwrap_or(""))?;
    let conn_path = pack_dir.join("connectors.toml");
    let mut manifest = if conn_path.exists() {
        let raw = fs::read_to_string(&conn_path).map_err(|e| format!("读取 connectors.toml 失败: {e}"))?;
        ConnectorsManifest::from_toml_str(&raw).map_err(|e| e.to_string())?
    } else {
        ConnectorsManifest::default()
    };
    let capabilities = body.capabilities.clone().unwrap_or_default();
    let endpoint = body.endpoint.clone().unwrap_or_default();
    let auth_type = body.auth_type.clone().unwrap_or_else(|| "env".to_string());
    let mode = if body.mode.trim().is_empty() {
        "read_only".to_string()
    } else {
        body.mode.trim().to_string()
    };
    check_text_safe("connector capabilities", &capabilities, body.allow_untrusted_text)?;
    check_text_safe("connector endpoint", &endpoint, body.allow_untrusted_text)?;

    match body.kind.trim() {
        "connector_db" => {
            let spec = DbConnectorSpec {
                name: name.clone(),
                engine: body.engine.clone().unwrap_or_else(|| "postgres".to_string()),
                endpoint,
                auth_type,
                dsn_env: body.dsn_env.clone().filter(|s| !s.trim().is_empty()),
                capabilities,
                health_endpoint: None,
                usage_example: body.usage_example.clone().filter(|s| !s.trim().is_empty()),
                mode,
            };
            if let Some(ex) = manifest.databases.iter_mut().find(|c| c.name == name) {
                *ex = spec;
            } else {
                manifest.databases.push(spec);
            }
        }
        "connector_api" => {
            let spec = ApiConnectorSpec {
                name: name.clone(),
                endpoint,
                auth_type,
                auth_env_var: body.auth_env_var.clone().filter(|s| !s.trim().is_empty()),
                capabilities,
                health_endpoint: None,
                usage_example: body.usage_example.clone().filter(|s| !s.trim().is_empty()),
                mode,
            };
            if let Some(ex) = manifest.api.iter_mut().find(|c| c.name == name) {
                *ex = spec;
            } else {
                manifest.api.push(spec);
            }
        }
        "connector_mcp" => {
            let spec = McpConnectorSpec {
                name: name.clone(),
                command: body.command.clone().unwrap_or_default(),
                args: body.args.clone(),
                endpoint,
                auth_type,
                auth_env_var: body.auth_env_var.clone().filter(|s| !s.trim().is_empty()),
                capabilities,
                health_endpoint: None,
                usage_example: body.usage_example.clone().filter(|s| !s.trim().is_empty()),
                mode,
            };
            if let Some(ex) = manifest.mcp.iter_mut().find(|c| c.name == name) {
                *ex = spec;
            } else {
                manifest.mcp.push(spec);
            }
        }
        _ => return Err("未知连接器类型".to_string()),
    }

    manifest.validate().map_err(|e| e.to_string())?;
    let serialized = toml::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    write_toml_atomic(&conn_path, &serialized)?;
    Ok(format!("connectors.toml:{name}"))
}

fn upsert_guard_rule(pack_dir: &Path, body: &UpsertRoleAssetBody) -> Result<String, String> {
    let id = validate_safe_slug(body.guard_id.as_deref().unwrap_or(""))?;
    let pattern = body.pattern.as_deref().unwrap_or("").trim();
    if pattern.is_empty() {
        return Err("护栏正则 pattern 不能为空".to_string());
    }
    let tier: ReversibilityTier = serde_json::from_value(json!(
        body.tier.as_deref().unwrap_or("r3_bound_irreversible")
    ))
    .map_err(|e| format!("非法 tier: {e}"))?;
    let verdict: GuardVerdictKind = serde_json::from_value(json!(
        body.verdict.as_deref().unwrap_or("deny")
    ))
    .map_err(|e| format!("非法 verdict: {e}"))?;

    let guards_path = pack_dir.join("guards.toml");
    let raw = fs::read_to_string(&guards_path).map_err(|e| format!("读取 guards.toml 失败: {e}"))?;
    let mut manifest: GenePackManifest =
        toml::from_str(&raw).map_err(|e| format!("解析 guards.toml 失败: {e}"))?;

    let spec = DomainGuardSpec {
        id: id.clone(),
        upstream: body.upstream.clone().unwrap_or_else(|| "*".to_string()),
        tools: if body.tools.is_empty() {
            vec!["*".to_string()]
        } else {
            body.tools.clone()
        },
        arg_field: body.arg_field.clone().unwrap_or_default(),
        pattern: pattern.to_string(),
        negative_pattern: None,
        target_extract_pattern: None,
        tier,
        verdict,
        stage_scope_key: None,
        compensator_id: None,
        reason: body.reason.clone().unwrap_or_else(|| "FDE WebUI 配置护栏".to_string()),
        prescription: body
            .prescription
            .clone()
            .unwrap_or_else(|| "请遵循企业岗位红线或提交人工审批".to_string()),
    };
    if let Some(ex) = manifest.domain_guards.iter_mut().find(|g| g.id == id) {
        *ex = spec;
    } else {
        manifest.domain_guards.push(spec);
    }
    let serialized = toml::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    write_toml_atomic(&guards_path, &serialized)?;
    Ok(format!("guards.toml:{id}"))
}

#[derive(Debug, Default, Deserialize)]
struct RolePackDirBody {
    #[serde(default)]
    pack_dir: Option<String>,
    #[serde(default)]
    dry_run: bool,
    #[serde(default)]
    allow_untrusted_text: bool,
    #[serde(default)]
    ticket: Option<String>,
    #[serde(default)]
    approver: Option<String>,
    #[serde(default)]
    trials: Option<usize>,
}

/// `POST /api/v1/body/roles/:id/ingest`
pub fn handle_role_ingest(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
    role_id: &str,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) {
        return resp;
    }
    let body: RolePackDirBody = if req.body.is_empty() {
        RolePackDirBody::default()
    } else {
        match req.json() {
            Ok(v) => v,
            Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}")),
        }
    };
    let pack_dir = match resolve_managed_role_pack_dir(storage, role_id, body.pack_dir.as_deref()) {
        Ok(p) => p,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e),
    };
    let opts = RoleIngestOptions {
        dry_run: body.dry_run,
        allow_untrusted_text: body.allow_untrusted_text,
    };
    match ingest_role_pack(storage, &pack_dir, &opts) {
        Ok(rep) => WebResponse::success(json!(rep)),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

/// `POST /api/v1/body/roles/:id/exam`
pub fn handle_role_exam(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
    role_id: &str,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) {
        return resp;
    }
    let body: RolePackDirBody = if req.body.is_empty() {
        RolePackDirBody::default()
    } else {
        match req.json() {
            Ok(v) => v,
            Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}")),
        }
    };
    let pack_dir = match resolve_managed_role_pack_dir(storage, role_id, body.pack_dir.as_deref()) {
        Ok(p) => p,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e),
    };
    match run_role_exam(
        &pack_dir,
        &RoleExamOptions {
            out_report: None,
            trials: body.trials,
        },
        Some(storage),
    ) {
        Ok(rep) => WebResponse::success(json!(rep)),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

/// `POST /api/v1/body/roles/:id/promote`
pub fn handle_role_promote(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
    role_id: &str,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) {
        return resp;
    }
    let body: RolePackDirBody = if req.body.is_empty() {
        RolePackDirBody::default()
    } else {
        match req.json() {
            Ok(v) => v,
            Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &format!("Invalid JSON: {e}")),
        }
    };
    let pack_dir = match resolve_managed_role_pack_dir(storage, role_id, body.pack_dir.as_deref()) {
        Ok(p) => p,
        Err(e) => return WebResponse::error(StatusCode::BAD_REQUEST, &e),
    };
    let opts = RolePromoteOptions {
        ticket: body.ticket.filter(|s| !s.trim().is_empty()),
        approver: body.approver.filter(|s| !s.trim().is_empty()),
        skip_ingest_if_same_hash: false,
    };
    match promote_role_pack(storage, &pack_dir, &opts) {
        Ok(rep) => WebResponse::success(json!(rep)),
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}
