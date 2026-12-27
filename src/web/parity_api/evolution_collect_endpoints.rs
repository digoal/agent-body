//! 零额外 Token 日常演进数据采集配置与离线改进包导出 HTTP API。

use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;

use crate::config::{default_temp_dir, Config, EvolutionCollectionMode};
use crate::feedback::evolution_collector::{EvolutionCollector, EvolutionExportOptions};
use crate::storage::Storage;
use crate::web::api::WebResponse;
use crate::web::http::{HttpRequest, HttpResponse, Method, StatusCode};

use super::{check_auth, parse_optional_json_or};

const DIGEST_PREVIEW_MAX_BYTES: usize = 4096;

#[derive(Debug, Deserialize, Default)]
pub struct BodyEvolutionCollectBody {
    pub mode: Option<String>,
    pub snapshot_interval_secs: Option<u64>,
    pub shadow_sample_rate: Option<f64>,
    pub harvest_enabled: Option<bool>,
}

#[derive(Debug, Deserialize, Default)]
pub struct BodyEvolutionExportBody {
    pub window: Option<String>,
    pub out_dir: Option<String>,
}

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn canonicalize_with_existing_ancestor(path: &Path) -> PathBuf {
    let mut existing = path.to_path_buf();
    let mut tail = Vec::new();
    while !existing.exists() {
        if let Some(name) = existing.file_name() {
            tail.push(name.to_os_string());
        }
        if !existing.pop() {
            break;
        }
    }
    let mut base = fs::canonicalize(&existing).unwrap_or(existing);
    for seg in tail.into_iter().rev() {
        base.push(seg);
    }
    base
}

fn validate_export_out_dir(raw: &str, cfg: &Config) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("out_dir 不能为空白字符串".to_string());
    }
    let candidate = PathBuf::from(trimmed);
    if candidate.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err("拒绝非法的 out_dir: 不允许包含 '..' 父目录跳转".to_string());
    }
    let joined = if candidate.is_absolute() {
        candidate
    } else {
        cfg.data_dir.join(candidate)
    };
    let resolved = canonicalize_with_existing_ancestor(&joined);
    let data_root = canonicalize_with_existing_ancestor(&cfg.data_dir);
    let temp_root = canonicalize_with_existing_ancestor(&default_temp_dir());
    if resolved.starts_with(&data_root) || resolved.starts_with(&temp_root) {
        Ok(resolved)
    } else {
        Err("拒绝非法的 out_dir: 导出目录必须位于 data_dir 或临时目录内".to_string())
    }
}

/// 分发 `/api/v1/body/evolution/collect` 与 `/api/v1/body/evolution/export`
pub fn try_route_evolution_collect(
    req: &HttpRequest,
    storage: &Storage,
    auth_token: &Option<String>,
) -> Option<HttpResponse> {
    match (&req.method, req.path.as_str()) {
        (Method::Get, "/api/v1/body/evolution/collect") => {
            let cfg = Config::load_effective_or_default();
            Some(handle_body_evolution_collect_get(storage, &cfg))
        }
        (Method::Post, "/api/v1/body/evolution/collect") => {
            if let Some(resp) = check_auth(req, auth_token) {
                return Some(resp);
            }
            let cfg = Config::load_effective_or_default();
            Some(handle_body_evolution_collect_post_with_config(
                req, storage, &cfg, None,
            ))
        }
        (Method::Post, "/api/v1/body/evolution/export") => {
            if let Some(resp) = check_auth(req, auth_token) {
                return Some(resp);
            }
            let cfg = Config::load_effective_or_default();
            Some(handle_body_evolution_export_with_config(req, storage, &cfg))
        }
        _ => None,
    }
}

/// GET /api/v1/body/evolution/collect —— 严格只读，返回零额外 Token 采集运行态与存量统计
pub fn handle_body_evolution_collect_get(storage: &Storage, cfg: &Config) -> HttpResponse {
    let status = EvolutionCollector::status(storage, cfg);
    WebResponse::success(serde_json::json!(status))
}

/// POST /api/v1/body/evolution/collect（支持显式 `config_path` 便于单测隔离）
pub fn handle_body_evolution_collect_post_with_config(
    req: &HttpRequest,
    storage: &Storage,
    cur_cfg: &Config,
    config_path: Option<&Path>,
) -> HttpResponse {
    let body: BodyEvolutionCollectBody = match parse_optional_json_or(req, Default::default) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let next_mode = match body.mode.as_deref() {
        Some(raw) => match EvolutionCollectionMode::parse_str(raw) {
            Some(m) => m,
            None => {
                return WebResponse::error(
                    StatusCode::BAD_REQUEST,
                    &format!("未知 mode '{}'，仅支持: off | standard | deep", raw),
                );
            }
        },
        None => cur_cfg.effective_evolution_mode(),
    };
    match Config::update_evolution_config(
        config_path,
        next_mode,
        body.snapshot_interval_secs,
        body.shadow_sample_rate,
        body.harvest_enabled,
    ) {
        Ok((_, updated)) => {
            let status = EvolutionCollector::status(storage, &updated);
            WebResponse::success(serde_json::json!(status))
        }
        Err(e) => WebResponse::error(StatusCode::BAD_REQUEST, &e.to_string()),
    }
}

/// POST /api/v1/body/evolution/export（校验导出路径位于 `data_dir` 或 `default_temp_dir()`）
pub fn handle_body_evolution_export_with_config(
    req: &HttpRequest,
    storage: &Storage,
    cfg: &Config,
) -> HttpResponse {
    let body: BodyEvolutionExportBody = match parse_optional_json_or(req, Default::default) {
        Ok(b) => b,
        Err(resp) => return resp,
    };
    let out_dir = match body.out_dir.as_deref() {
        Some(raw) => match validate_export_out_dir(raw, cfg) {
            Ok(p) => Some(p),
            Err(msg) => return WebResponse::error(StatusCode::BAD_REQUEST, &msg),
        },
        None => None,
    };
    let window = body
        .window
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("14d")
        .to_string();
    let opts = EvolutionExportOptions { window, out_dir };
    match EvolutionCollector::export_pack(storage, cfg, &opts) {
        Ok(res) => {
            let digest_full = fs::read_to_string(&res.digest_path).unwrap_or_default();
            let preview = truncate_utf8_bytes(&digest_full, DIGEST_PREVIEW_MAX_BYTES).to_string();
            let mut payload = match serde_json::to_value(&res) {
                Ok(v) => v,
                Err(e) => {
                    return WebResponse::error(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        &format!("序列化导出结果失败: {}", e),
                    );
                }
            };
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("digest_preview".to_string(), serde_json::json!(preview));
            }
            WebResponse::success(payload)
        }
        Err(e) => WebResponse::error(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use tempfile::TempDir;

    fn make_req(method: Method, path: &str, body: serde_json::Value) -> HttpRequest {
        HttpRequest {
            method,
            path: path.to_string(),
            raw_query: String::new(),
            query_params: HashMap::new(),
            headers: HashMap::new(),
            body: serde_json::to_vec(&body).expect("serialize body"),
        }
    }

    fn parse_json(resp: &HttpResponse) -> serde_json::Value {
        let env: serde_json::Value = serde_json::from_slice(&resp.body).expect("parse response json");
        env["data"].clone()
    }

    #[test]
    fn get_collect_status_reports_zero_token_and_local_only() {
        let storage = Storage::open_in_memory().expect("in memory storage");
        let cfg = Config::default();
        let resp = handle_body_evolution_collect_get(&storage, &cfg);
        assert_eq!(resp.status, StatusCode::OK);
        let body = parse_json(&resp);
        assert_eq!(body["zero_token_guarantee"], true);
        assert_eq!(body["local_only"], true);
    }

    #[test]
    fn post_collect_updates_isolated_config_preserving_auth_token_and_rejects_invalid_mode() {
        let tmp = TempDir::new().expect("tempdir");
        let cfg_path = tmp.path().join("config.toml");
        let mut init_cfg = Config {
            data_dir: tmp.path().join("data"),
            ..Default::default()
        };
        init_cfg.web.auth_token = Some("dummy-keep-token-123".to_string());
        let toml_str = toml::to_string_pretty(&init_cfg).expect("serialize init cfg");
        fs::write(&cfg_path, toml_str).expect("write init cfg");

        let storage = Storage::open_in_memory().expect("in memory storage");
        let req = make_req(
            Method::Post,
            "/api/v1/body/evolution/collect",
            serde_json::json!({
                "mode": "deep",
                "snapshot_interval_secs": 3600,
                "shadow_sample_rate": 0.25,
                "harvest_enabled": false
            }),
        );
        let resp = handle_body_evolution_collect_post_with_config(
            &req,
            &storage,
            &init_cfg,
            Some(&cfg_path),
        );
        assert_eq!(resp.status, StatusCode::OK);
        let body = parse_json(&resp);
        assert_eq!(body["mode"], "deep");
        assert_eq!(body["snapshot_interval_secs"], 3600);
        assert_eq!(body["harvest_enabled"], false);

        let reloaded = Config::load_or_default(Some(&cfg_path)).expect("reload cfg");
        assert_eq!(reloaded.web.auth_token.as_deref(), Some("dummy-keep-token-123"));
        assert_eq!(reloaded.evolution.collection_mode, "deep");

        let bad_req = make_req(
            Method::Post,
            "/api/v1/body/evolution/collect",
            serde_json::json!({ "mode": "turbo_illegal" }),
        );
        let bad_resp = handle_body_evolution_collect_post_with_config(
            &bad_req,
            &storage,
            &reloaded,
            Some(&cfg_path),
        );
        assert_eq!(bad_resp.status, StatusCode::BAD_REQUEST);
    }

    #[test]
    fn post_export_rejects_traversal_and_outside_paths() {
        let tmp = TempDir::new().expect("tempdir");
        let cfg = Config {
            data_dir: tmp.path().join("data"),
            ..Default::default()
        };
        fs::create_dir_all(&cfg.data_dir).expect("mkdir data");
        let storage = Storage::open_in_memory().expect("in memory storage");

        for bad_out in ["../../etc", "/etc/evil_out", "   "] {
            let req = make_req(
                Method::Post,
                "/api/v1/body/evolution/export",
                serde_json::json!({ "window": "7d", "out_dir": bad_out }),
            );
            let resp = handle_body_evolution_export_with_config(&req, &storage, &cfg);
            assert_eq!(
                resp.status,
                StatusCode::BAD_REQUEST,
                "out_dir={bad_out} should return 400"
            );
        }
    }

    #[test]
    fn post_export_succeeds_inside_data_dir_with_privacy_audit_and_preview() {
        let tmp = TempDir::new().expect("tempdir");
        let cfg = Config {
            data_dir: tmp.path().join("data"),
            ..Default::default()
        };
        let out_dir = cfg.data_dir.join("packs").join("test-export-ok");
        fs::create_dir_all(&cfg.data_dir).expect("mkdir data");
        let storage = Storage::open_in_memory().expect("in memory storage");

        let req = make_req(
            Method::Post,
            "/api/v1/body/evolution/export",
            serde_json::json!({
                "window": "7d",
                "out_dir": out_dir.to_string_lossy()
            }),
        );
        let resp = handle_body_evolution_export_with_config(&req, &storage, &cfg);
        assert_eq!(resp.status, StatusCode::OK);
        let body = parse_json(&resp);
        assert_eq!(body["privacy_audit"]["raw_secrets_verified_zero"], true);
        assert!(
            body["digest_preview"]
                .as_str()
                .map(|s| !s.is_empty())
                .unwrap_or(false),
            "digest_preview must be non-empty"
        );
    }
}
