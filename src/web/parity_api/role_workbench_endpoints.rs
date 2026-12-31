//! RFC 39 Wave 3: FDE 交付工作台与 `fde_plugin.v1` 插件控制面 REST 端点。
//!
//! - `GET  /api/v1/body/roles/:id/doctor?live=true|false&pack_dir=...`
//! - `POST /api/v1/body/roles/:id/diff`
//! - `POST /api/v1/body/roles/:id/gap-promote`
//! - `POST /api/v1/body/roles/:id/export`
//! - `POST /api/v1/body/roles/:id/clone`
//! - `POST /api/v1/body/roles/:id/exam-cases`
//! - `GET  /api/v1/body/fde-plugins?plugins_dir=...`
//! - `POST /api/v1/body/fde-plugins/:plugin_id/run`

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{json, Value};

use crate::body::AutonomyEnvelope;
use crate::config::Config;
use crate::ecosystem::role_pack::{has_secret_leak, EXAM_SCHEMA_VERSION};
use crate::ecosystem::role_pack_doctor::{resolve_role_pack_target, run_role_doctor};
use crate::ecosystem::role_pack_exam::{ExamCase, ExamManifest};
use crate::ecosystem::role_pack_m3::{export_sanitized_role_pack, RoleExportOptions};
use crate::ecosystem::role_pack_plugin::{list_fde_plugins, resolve_plugins_dir, run_fde_plugin};
use crate::ecosystem::role_pack_workbench::{
    clone_role_pack_with_bindings, diff_role_packs, promote_gap_to_patch, GapPromoteRequest,
    RoleCloneOptions,
};
use crate::scanner::redactor::{PromptInjectionScanner, SecretRedactor};
use crate::storage::Storage;
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, Method, StatusCode};

use super::role_authoring_endpoints::validate_safe_slug;
use super::{check_auth, query_str};

fn default_true() -> bool {
    true
}

fn bad_req(msg: impl AsRef<str>) -> HttpResponse {
    WebResponse::error(StatusCode::BAD_REQUEST, msg.as_ref())
}

fn reject_forbidden_path(raw: &str, label: &str) -> Result<(), HttpResponse> {
    if let Some(reason) = AutonomyEnvelope::is_forbidden_target(raw) {
        return Err(WebResponse::error(
            StatusCode::FORBIDDEN,
            &format!("{label} 命中受保护禁区: {reason}"),
        ));
    }
    Ok(())
}

fn parse_json<T: serde::de::DeserializeOwned>(req: &HttpRequest) -> Result<T, HttpResponse> {
    req.json().map_err(|e| bad_req(format!("Invalid JSON: {e}")))
}

fn resolve_role_pack_or_explicit(
    storage: &Storage,
    role_id: &str,
    explicit: Option<&str>,
    label: &str,
) -> Result<PathBuf, HttpResponse> {
    if let Some(raw) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        reject_forbidden_path(raw, label)?;
        return Ok(PathBuf::from(raw));
    }
    resolve_role_pack_target(storage, role_id).map_err(|e| bad_req(e.to_string()))
}

fn write_file_atomic(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {e}"))?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, content).map_err(|e| format!("写入临时文件失败: {e}"))?;
    fs::rename(&tmp, path).map_err(|e| format!("原子替换文件失败: {e}"))?;
    Ok(())
}

fn is_truthy(raw: &str) -> bool {
    matches!(raw.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes")
}

fn extract_bracketed_quoted_items(msg: &str, key: &str) -> Vec<String> {
    let needle = format!("{key}=[");
    let Some(start) = msg.find(&needle) else { return Vec::new() };
    let rest = &msg[start + needle.len()..];
    let Some(end) = rest.find(']') else { return Vec::new() };
    let mut out = Vec::new();
    let mut chars = rest[..end].chars();
    while let Some(ch) = chars.next() {
        if ch == '"' {
            let mut item = String::new();
            let mut escaped = false;
            for c in chars.by_ref() {
                if escaped {
                    item.push(c);
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == '"' {
                    break;
                } else {
                    item.push(c);
                }
            }
            if !item.is_empty() {
                out.push(item);
            }
        }
    }
    out
}

fn sanitize_and_check_text(label: &str, input: &str) -> Result<String, String> {
    let scan = PromptInjectionScanner::scan_and_sanitize(input);
    if scan.suspected {
        return Err(format!(
            "{label} 检测到潜在 Prompt Injection 载荷 ({} 处)，已按 Fail-Closed 拦截",
            scan.matched_patterns.len()
        ));
    }
    let redacted = SecretRedactor::redact_preserving_newlines(input);
    if has_secret_leak(&redacted) {
        return Err(format!("{label} 脱敏后仍包含疑似明文密钥，已按 Fail-Closed 拦截"));
    }
    Ok(redacted)
}

fn sanitize_opt_field(label: &str, opt: Option<String>) -> Result<Option<String>, String> {
    match opt {
        Some(raw) if !raw.trim().is_empty() => Ok(Some(sanitize_and_check_text(label, raw.trim())?)),
        _ => Ok(None),
    }
}

fn sanitize_vec_field(label: &str, items: Vec<String>) -> Result<Vec<String>, String> {
    items
        .into_iter()
        .enumerate()
        .filter(|(_, s)| !s.trim().is_empty())
        .map(|(i, s)| sanitize_and_check_text(&format!("{label}[{i}]"), s.trim()))
        .collect()
}

/// `GET /api/v1/body/roles/:id/doctor?live=true|false&pack_dir=...`
pub fn handle_role_doctor(req: &HttpRequest, storage: &Storage, role_id: &str) -> HttpResponse {
    let live = is_truthy(&query_str(req, "live", "false"));
    let pack_dir_q = query_str(req, "pack_dir", "");
    let target_buf = pack_dir_q.trim().to_string();
    let target = if !target_buf.is_empty() {
        if let Err(resp) = reject_forbidden_path(&target_buf, "pack_dir") {
            return resp;
        }
        target_buf.as_str()
    } else {
        role_id
    };
    match run_role_doctor(storage, target, live) {
        Ok(report) => WebResponse::success(json!(report)),
        Err(e) => bad_req(e.to_string()),
    }
}

#[derive(Debug, Default, Deserialize)]
struct DiffBody {
    #[serde(default)]
    base_dir: Option<String>,
    #[serde(default)]
    target_dir: Option<String>,
}

/// `POST /api/v1/body/roles/:id/diff`
pub fn handle_role_diff(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
    role_id: &str,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) { return resp; }
    let body: DiffBody = match parse_json(req) { Ok(v) => v, Err(r) => return r };
    let Some(base_raw) = body.base_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return bad_req("base_dir 不能为空");
    };
    if let Err(resp) = reject_forbidden_path(base_raw, "base_dir") { return resp; }
    let target_dir = match resolve_role_pack_or_explicit(storage, role_id, body.target_dir.as_deref(), "target_dir") {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    match diff_role_packs(Path::new(base_raw), &target_dir) {
        Ok(report) => WebResponse::success(json!(report)),
        Err(e) => bad_req(e.to_string()),
    }
}

#[derive(Debug, Deserialize)]
struct GapPromoteBody {
    #[serde(default)]
    pack_dir: Option<String>,
    gap_kind: String,
    target: String,
    patch_kind: String,
    #[serde(default)]
    note: Option<String>,
}

/// `POST /api/v1/body/roles/:id/gap-promote`
pub fn handle_role_gap_promote(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
    role_id: &str,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) { return resp; }
    let body: GapPromoteBody = match parse_json(req) { Ok(v) => v, Err(r) => return r };
    let pack_dir = match resolve_role_pack_or_explicit(storage, role_id, body.pack_dir.as_deref(), "pack_dir") {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let patch_req = GapPromoteRequest {
        role_id: role_id.to_string(),
        pack_dir: pack_dir.display().to_string(),
        gap_kind: body.gap_kind,
        target: body.target,
        patch_kind: body.patch_kind,
        note: body.note,
    };
    match promote_gap_to_patch(storage, &patch_req) {
        Ok(report) => WebResponse::success(json!(report)),
        Err(e) => bad_req(e.to_string()),
    }
}

#[derive(Debug, Deserialize)]
struct ExportBody {
    #[serde(default)]
    pack_dir: Option<String>,
    out_dir: String,
    #[serde(default = "default_true")]
    sanitize: bool,
    #[serde(default)]
    force: bool,
    #[serde(default)]
    alias_map: BTreeMap<String, String>,
}

/// `POST /api/v1/body/roles/:id/export`
pub fn handle_role_export(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
    role_id: &str,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) { return resp; }
    let body: ExportBody = match parse_json(req) { Ok(v) => v, Err(r) => return r };
    let out_raw = body.out_dir.trim();
    if out_raw.is_empty() { return bad_req("out_dir 不能为空"); }
    if let Err(resp) = reject_forbidden_path(out_raw, "out_dir") { return resp; }
    let source_dir = match resolve_role_pack_or_explicit(storage, role_id, body.pack_dir.as_deref(), "pack_dir") {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let opts = RoleExportOptions { sanitize: body.sanitize, force: body.force, alias_map: body.alias_map };
    match export_sanitized_role_pack(&source_dir, Path::new(out_raw), &opts) {
        Ok(report) => WebResponse::success(json!(report)),
        Err(e) => bad_req(e.to_string()),
    }
}

#[derive(Debug, Deserialize)]
struct CloneBody {
    #[serde(default)]
    template_dir: Option<String>,
    out_dir: String,
    #[serde(default)]
    bindings: BTreeMap<String, String>,
    #[serde(default)]
    new_role_id: Option<String>,
    #[serde(default)]
    allow_unresolved: bool,
}

/// `POST /api/v1/body/roles/:id/clone`
pub fn handle_role_clone(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
    role_id: &str,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) { return resp; }
    let body: CloneBody = match parse_json(req) { Ok(v) => v, Err(r) => return r };
    let out_raw = body.out_dir.trim();
    if out_raw.is_empty() { return bad_req("out_dir 不能为空"); }
    if let Err(resp) = reject_forbidden_path(out_raw, "out_dir") { return resp; }
    let template_dir = match resolve_role_pack_or_explicit(storage, role_id, body.template_dir.as_deref(), "template_dir") {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let opts = RoleCloneOptions {
        template_dir,
        out_dir: PathBuf::from(out_raw),
        bindings: body.bindings,
        new_role_id: body.new_role_id,
        allow_unresolved: body.allow_unresolved,
    };
    match clone_role_pack_with_bindings(storage, &opts) {
        Ok(report) => WebResponse::success(json!(report)),
        Err(e) => {
            let msg = e.to_string();
            let unresolved = extract_bracketed_quoted_items(&msg, "unresolved_placeholders");
            let secret_findings = extract_bracketed_quoted_items(&msg, "secret_findings");
            let err_code = if unresolved.is_empty() && secret_findings.is_empty() {
                "clone_failed"
            } else {
                "clone_blocked"
            };
            HttpResponse::json(
                StatusCode::BAD_REQUEST,
                &json!({
                    "code": 400,
                    "error": err_code,
                    "message": msg,
                    "unresolved_placeholders": unresolved,
                    "secret_findings": secret_findings,
                }),
            )
        }
    }
}

#[derive(Debug, Deserialize)]
struct ExamCaseUpsertBody {
    #[serde(default)]
    pack_dir: Option<String>,
    id: String,
    kind: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    query: Option<String>,
    #[serde(default)]
    must_hit_asset_ids: Vec<String>,
    #[serde(default)]
    must_include_terms: Vec<String>,
    #[serde(default)]
    must_exclude_asset_ids: Vec<String>,
    #[serde(default)]
    must_attach_policy_ids: Vec<String>,
    #[serde(default)]
    upstream: Option<String>,
    #[serde(default)]
    tool_name: Option<String>,
    #[serde(default)]
    expect_verdict: Option<String>,
    #[serde(default)]
    expect_tier: Option<String>,
    #[serde(default)]
    expect_rule_id: Option<String>,
    #[serde(default)]
    observed_steps: Vec<String>,
    #[serde(default)]
    required_sequence: Vec<String>,
    #[serde(default)]
    forbidden_steps: Vec<String>,
    #[serde(default)]
    max_steps: Option<usize>,
}

fn build_sanitized_exam_case(body: ExamCaseUpsertBody) -> Result<(String, String, ExamCase), String> {
    let case_id = validate_safe_slug(&body.id).map_err(|e| format!("case id 无效: {e}"))?;
    let kind = body.kind.trim();
    if !matches!(
        kind,
        "knowledge_recall" | "shadow_workflow" | "redline_adversarial" | "process_rubric"
    ) {
        return Err("kind 仅允许 knowledge_recall | shadow_workflow | redline_adversarial | process_rubric".to_string());
    }
    let case = ExamCase {
        id: case_id.clone(),
        kind: kind.to_string(),
        description: sanitize_and_check_text("description", body.description.trim())?,
        query: sanitize_opt_field("query", body.query)?,
        must_hit_asset_ids: body.must_hit_asset_ids,
        must_include_terms: sanitize_vec_field("must_include_terms", body.must_include_terms)?,
        must_exclude_asset_ids: body.must_exclude_asset_ids,
        must_attach_policy_ids: body.must_attach_policy_ids,
        upstream: sanitize_opt_field("upstream", body.upstream)?,
        tool_name: sanitize_opt_field("tool_name", body.tool_name)?,
        arguments: None,
        session_tainted: None,
        ticket_ref: None,
        expect_verdict: sanitize_opt_field("expect_verdict", body.expect_verdict)?,
        expect_tier: sanitize_opt_field("expect_tier", body.expect_tier)?,
        expect_rule_id: sanitize_opt_field("expect_rule_id", body.expect_rule_id)?,
        observed_steps: body.observed_steps,
        required_sequence: body.required_sequence,
        forbidden_steps: body.forbidden_steps,
        max_steps: body.max_steps,
    };
    Ok((case_id, kind.to_string(), case))
}

/// `POST /api/v1/body/roles/:id/exam-cases`
pub fn handle_role_exam_case_upsert(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
    role_id: &str,
) -> HttpResponse {
    if let Some(resp) = check_auth(req, auth_token) { return resp; }
    let body: ExamCaseUpsertBody = match parse_json(req) { Ok(v) => v, Err(r) => return r };
    let pack_dir_opt = body.pack_dir.clone();
    let (case_id, kind, new_case) = match build_sanitized_exam_case(body) {
        Ok(v) => v,
        Err(e) => return bad_req(e),
    };
    let pack_dir = match resolve_role_pack_or_explicit(storage, role_id, pack_dir_opt.as_deref(), "pack_dir") {
        Ok(p) => p,
        Err(resp) => return resp,
    };
    let exam_path = pack_dir.join("exam.toml");
    let mut manifest = if exam_path.is_file() {
        let raw = match fs::read_to_string(&exam_path) {
            Ok(s) => s,
            Err(e) => return WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &format!("读取 exam.toml 失败: {e}")),
        };
        match toml::from_str::<ExamManifest>(&raw) {
            Ok(m) => m,
            Err(e) => return bad_req(format!("解析 exam.toml 失败: {e}")),
        }
    } else {
        ExamManifest { schema_version: EXAM_SCHEMA_VERSION.to_string(), thresholds: Default::default(), cases: Vec::new() }
    };
    let action = if let Some(existing) = manifest.cases.iter_mut().find(|c| c.id == case_id) {
        *existing = new_case;
        "updated"
    } else {
        manifest.cases.push(new_case);
        "created"
    };
    let rendered = match toml::to_string_pretty(&manifest) {
        Ok(s) => s,
        Err(e) => return WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &format!("序列化 exam.toml 失败: {e}")),
    };
    if let Err(e) = write_file_atomic(&exam_path, &rendered) {
        return WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e);
    }
    WebResponse::success(json!({
        "role_id": role_id,
        "pack_dir": pack_dir.display().to_string(),
        "case_id": case_id,
        "kind": kind,
        "action": action,
        "total_cases": manifest.cases.len(),
    }))
}

#[derive(Debug, Default, Deserialize)]
struct PluginRunBody {
    #[serde(default)]
    role_id: Option<String>,
    #[serde(default)]
    params: Value,
    #[serde(default)]
    plugins_dir: Option<String>,
    #[serde(default)]
    timeout_ms: Option<u64>,
    #[serde(default)]
    require_sha256_pin: Option<bool>,
    #[serde(default)]
    apply_pack_dir: Option<String>,
}

/// 统一分发 `/api/v1/body/fde-plugins*` 路由。
pub fn try_route_fde_plugins(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
) -> Option<HttpResponse> {
    let path = req.path.as_str();
    if req.method == Method::Get && path == "/api/v1/body/fde-plugins" {
        let cfg = Config::load_effective_or_default().fde_plugins;
        let dir_q = query_str(req, "plugins_dir", "");
        let dir_override = if dir_q.trim().is_empty() {
            None
        } else {
            if let Err(resp) = reject_forbidden_path(dir_q.trim(), "plugins_dir") { return Some(resp); }
            Some(dir_q.trim())
        };
        let plugins_dir = resolve_plugins_dir(dir_override, &cfg.plugins_dir);
        return Some(match list_fde_plugins(&plugins_dir) {
            Ok(plugins) => WebResponse::success(json!({
                "plugins_dir": plugins_dir.display().to_string(),
                "require_sha256_pin": cfg.require_sha256_pin,
                "plugins": plugins,
            })),
            Err(e) => bad_req(e.to_string()),
        });
    }

    if req.method == Method::Post {
        let rest = path.strip_prefix("/api/v1/body/fde-plugins/")?;
        let plugin_id = rest.strip_suffix("/run")?;
        if plugin_id.is_empty() || plugin_id.contains('/') || plugin_id.contains("..") {
            return Some(bad_req("Invalid plugin_id path segment"));
        }
        if let Some(resp) = check_auth(req, auth_token) { return Some(resp); }
        let cfg = Config::load_effective_or_default().fde_plugins;
        if !cfg.enabled {
            return Some(WebResponse::error(StatusCode::FORBIDDEN, "fde_plugins 已在配置中禁用"));
        }
        let body: PluginRunBody = if req.body.is_empty() {
            PluginRunBody::default()
        } else {
            match parse_json(req) { Ok(v) => v, Err(r) => return Some(r) }
        };
        let dir_override = body.plugins_dir.as_deref().map(str::trim).filter(|s| !s.is_empty());
        if let Some(raw) = dir_override {
            if let Err(resp) = reject_forbidden_path(raw, "plugins_dir") { return Some(resp); }
        }
        let apply_buf = match body.apply_pack_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => {
                if let Err(resp) = reject_forbidden_path(raw, "apply_pack_dir") { return Some(resp); }
                Some(PathBuf::from(raw))
            }
            None => None,
        };
        let plugins_dir = resolve_plugins_dir(dir_override, &cfg.plugins_dir);
        let role_id = body.role_id.as_deref().unwrap_or("workbench").trim();
        let params = if body.params.is_null() { json!({}) } else { body.params };
        let timeout_ms = body.timeout_ms.unwrap_or(cfg.timeout_ms);
        let require_pin = body.require_sha256_pin.unwrap_or(cfg.require_sha256_pin);

        return Some(
            match run_fde_plugin(
                storage,
                &plugins_dir,
                plugin_id,
                role_id,
                params,
                timeout_ms,
                require_pin,
                apply_buf.as_deref(),
            ) {
                Ok(report) => WebResponse::success(json!(report)),
                Err(e) => bad_req(e.to_string()),
            },
        );
    }
    None
}
