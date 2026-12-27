//! 零额外 Token 日常演进数据采集与离线分析包导出器 (`EvolutionCollector`)
//!
//! 红线：0 云端 LLM / 0 本地 Ollama 调用；0 新 SQLite 表 / 0 新 SPI / 0 新 MCP 工具；
//! 导出前强制 `SecretRedactor` + 路径掩码 (`<WORKSPACE>` / `<HOME>`)，落盘后 fail-closed 复检。

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{bail, Context, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::benchmark::provenance::sha256_hex;
use crate::body::capsule_lease::resolve_storage_data_dir;
use crate::body::runtime_ab::ShadowAbEngine;
use crate::body::runtime_ab_report::AbAnalysisReport;
use crate::config::{home_dir, Config, EvolutionCollectionMode};
use crate::feedback::product_evolution::{ClaimStatus, ProductEvolutionEngine, ProductEvolutionReport};
use crate::feedback::{FeedbackEngine, FeedbackItem};
use crate::hooks::failure_harvest::{write_isomorphic_jsonl, FailureHarvester, HarvestOptions, HarvestedCase};
use crate::hooks::token_audit::TokenAuditAnalyzer;
use crate::hooks::token_guard::TokenGuardPolicy;
use crate::scanner::metadata::SecretRedactor;
use crate::storage::models::AuditQueryFilter;
use crate::storage::Storage;

const EVOLUTION_DIR_NAME: &str = "evolution";
const DAILY_HARVEST_FILE: &str = "harvest_daily.jsonl";
const PACKS_DIR_NAME: &str = "packs";
const LAST_RUN_MARKER_FILE: &str = ".harvest_last_run";
const DIGEST_FILE_NAME: &str = "evolution_digest.md";
const REGRESSION_JSONL_NAME: &str = "harvest_regression.jsonl";
const MANIFEST_FILE_NAME: &str = "manifest.json";
const MAX_DIGEST_ITEMS: usize = 20;
const MAX_SHADOW_AUDIT_SCAN: usize = 5000;

/// 演进采集运行态与配额状态摘要
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvolutionCollectStatus {
    pub mode: String,
    pub zero_token_guarantee: bool,
    pub local_only: bool,
    pub snapshot_interval_secs: u64,
    pub harvest_enabled: bool,
    pub harvest_interval_secs: u64,
    pub harvest_max_cases: usize,
    pub harvest_max_bytes: usize,
    pub shadow_sample_rate: f64,
    pub harvest_file_path: String,
    pub harvest_case_count: usize,
    pub harvest_bytes: u64,
    pub snapshot_count: usize,
    pub latest_snapshot_at: Option<String>,
    pub audit_events_30d: usize,
    pub shadow_ab_samples_30d: usize,
    pub packs_dir: String,
}

/// 单次 daemon 日常样本收割结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DailyHarvestTickReport {
    pub skipped: bool,
    pub reason: String,
    pub cases_before: usize,
    pub cases_after: usize,
    pub harvest_bytes: usize,
}

/// 离线演进分析包导出参数
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvolutionExportOptions {
    pub window: String,
    pub out_dir: Option<PathBuf>,
}

impl Default for EvolutionExportOptions {
    fn default() -> Self {
        Self { window: "7d".to_string(), out_dir: None }
    }
}

/// 导出包隐私复检审计结论
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvolutionPrivacyAudit {
    pub secret_redactions: usize,
    pub path_masks: usize,
    pub raw_secrets_verified_zero: bool,
    pub raw_home_verified_zero: bool,
}

/// 离线演进分析包导出结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvolutionExportResult {
    pub output_dir: String,
    pub digest_path: String,
    pub harvest_jsonl_path: String,
    pub manifest_path: String,
    pub harvest_case_count: usize,
    pub snapshot_count: usize,
    pub feedback_open_count: usize,
    pub digest_sha256: String,
    pub harvest_sha256: String,
    pub replay_bench_command: String,
    pub privacy_audit: EvolutionPrivacyAudit,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EvolutionPackManifest {
    generated_at: String,
    window: String,
    scoring_model: String,
    zero_token_guarantee: bool,
    digest_file: String,
    harvest_jsonl_file: String,
    digest_sha256: String,
    harvest_sha256: String,
    harvest_case_count: usize,
    snapshot_count: usize,
    feedback_open_count: usize,
    replay_bench_command: String,
    privacy_audit: EvolutionPrivacyAudit,
}

/// 对工作区根目录与用户 `$HOME` 执行最长前缀优先路径掩码（返回脱敏文本与替换次数）
pub fn mask_sensitive_paths(input: &str, home_dir: Option<&Path>, workspace_roots: &[PathBuf]) -> (String, usize) {
    let mut out = input.to_string();
    let mut count = 0usize;
    let mut roots: Vec<String> = workspace_roots
        .iter()
        .map(|p| p.to_string_lossy().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty() && s != "/")
        .collect();
    roots.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    roots.dedup();
    for root in &roots {
        let hits = out.matches(root.as_str()).count();
        if hits > 0 {
            out = out.replace(root.as_str(), "<WORKSPACE>");
            count = count.saturating_add(hits);
        }
    }
    if let Some(h) = home_dir.and_then(clean_non_root_str) {
        let hits = out.matches(h.as_str()).count();
        if hits > 0 {
            out = out.replace(h.as_str(), "<HOME>");
            count = count.saturating_add(hits);
        }
    }
    (out, count)
}

/// 零额外 Token 日常演进数据采集器
pub struct EvolutionCollector;

impl EvolutionCollector {
    pub fn daily_harvest_path(data_dir: &Path) -> PathBuf {
        data_dir.join(EVOLUTION_DIR_NAME).join(DAILY_HARVEST_FILE)
    }

    pub fn default_packs_dir(data_dir: &Path) -> PathBuf {
        data_dir.join(EVOLUTION_DIR_NAME).join(PACKS_DIR_NAME)
    }

    pub fn last_run_marker_path(data_dir: &Path) -> PathBuf {
        data_dir.join(EVOLUTION_DIR_NAME).join(LAST_RUN_MARKER_FILE)
    }

    /// 汇总当前演进采集配置、本地存量样本、快照与近 30d 审计/Shadow 样本量
    pub fn status(storage: &Storage, cfg: &Config) -> EvolutionCollectStatus {
        let resolved_dir = resolve_storage_data_dir(storage);
        let display_dir = resolved_dir.clone().unwrap_or_else(|| cfg.data_dir.clone());
        let home = effective_home_dir();
        let roots = cfg.effective_workspace_roots();

        let (harvest_case_count, harvest_bytes) = resolved_dir.as_ref().map_or((0, 0), |dir| {
            let p = Self::daily_harvest_path(dir);
            (load_harvest_jsonl(&p).len(), fs::metadata(&p).map(|m| m.len()).unwrap_or(0))
        });
        let snapshots = ProductEvolutionEngine::list_snapshots(storage, 100);
        let audit_events_30d = storage.audit_domain_summary("30d").map(|s| s.total_events).unwrap_or(0);
        let shadow_ab_samples_30d = storage
            .query_audit_events(&AuditQueryFilter {
                category: Some("ab_shadow".to_string()),
                window: Some("30d".to_string()),
                limit: MAX_SHADOW_AUDIT_SCAN,
                ..Default::default()
            })
            .map(|rows| rows.len())
            .unwrap_or(0);

        EvolutionCollectStatus {
            mode: cfg.effective_evolution_mode().as_str().to_string(),
            zero_token_guarantee: true,
            local_only: true,
            snapshot_interval_secs: cfg.evolution.snapshot_interval_secs,
            harvest_enabled: cfg.evolution.harvest_enabled,
            harvest_interval_secs: cfg.evolution.harvest_interval_secs,
            harvest_max_cases: cfg.evolution.harvest_max_cases,
            harvest_max_bytes: cfg.evolution.harvest_max_bytes,
            shadow_sample_rate: cfg.evolution.shadow_sample_rate,
            harvest_file_path: format_masked_display(&Self::daily_harvest_path(&display_dir), &display_dir, home.as_deref(), &roots),
            harvest_case_count,
            harvest_bytes,
            snapshot_count: snapshots.len(),
            latest_snapshot_at: snapshots.first().map(|s| s.captured_at.clone()),
            audit_events_30d,
            shadow_ab_samples_30d,
            packs_dir: format_masked_display(&Self::default_packs_dir(&display_dir), &display_dir, home.as_deref(), &roots),
        }
    }

    /// Daemon 周期入口：校验采集档位、`harvest_enabled`、非 `:memory:` 与间隔 staleness
    pub fn maybe_harvest_daily(storage: &Storage, cfg: &Config) -> Result<DailyHarvestTickReport> {
        let skipped = |reason: &str, cases: usize, bytes: usize| DailyHarvestTickReport {
            skipped: true,
            reason: reason.to_string(),
            cases_before: cases,
            cases_after: cases,
            harvest_bytes: bytes,
        };
        if cfg.effective_evolution_mode() == EvolutionCollectionMode::Off {
            return Ok(skipped("mode_off", 0, 0));
        }
        if !cfg.evolution.harvest_enabled {
            return Ok(skipped("harvest_disabled", 0, 0));
        }
        let Some(data_dir) = resolve_storage_data_dir(storage) else {
            return Ok(skipped("in_memory_storage", 0, 0));
        };
        if !is_marker_stale(&Self::last_run_marker_path(&data_dir), cfg.evolution.harvest_interval_secs) {
            let p = Self::daily_harvest_path(&data_dir);
            let bytes = fs::metadata(&p).map(|m| m.len() as usize).unwrap_or(0);
            return Ok(skipped("not_stale", load_harvest_jsonl(&p).len(), bytes));
        }
        Self::harvest_daily_into_dir(storage, cfg, &data_dir, "24h")
    }

    /// 在指定 `data_dir` 下执行一次确定性失败样本增量合并、脱敏、配额裁剪与原子落盘
    pub fn harvest_daily_into_dir(storage: &Storage, cfg: &Config, data_dir: &Path, window: &str) -> Result<DailyHarvestTickReport> {
        let harvest_path = Self::daily_harvest_path(data_dir);
        let existing = load_harvest_jsonl(&harvest_path);
        let cases_before = existing.len();
        let fresh = run_harvester(storage, Some(data_dir), window, 5)?;
        let (kept, jsonl_body, _, _) = merge_and_trim_cases(
            existing,
            fresh.cases,
            effective_home_dir().as_deref(),
            &cfg.effective_workspace_roots(),
            cfg.evolution.harvest_max_cases,
            cfg.evolution.harvest_max_bytes,
        )?;
        write_atomic_private(&harvest_path, &jsonl_body)?;
        write_atomic_private(&Self::last_run_marker_path(data_dir), &format!("{}\n", Utc::now().to_rfc3339()))?;
        Ok(DailyHarvestTickReport {
            skipped: false,
            reason: "harvested".to_string(),
            cases_before,
            cases_after: kept.len(),
            harvest_bytes: jsonl_body.len(),
        })
    }

    /// 导出 100% 确定性离线演进分析包（`evolution_digest.md` + `harvest_regression.jsonl` + `manifest.json`）
    pub fn export_pack(storage: &Storage, cfg: &Config, opts: &EvolutionExportOptions) -> Result<EvolutionExportResult> {
        if let Some(ref custom_dir) = opts.out_dir {
            if custom_dir.components().any(|c| matches!(c, Component::ParentDir)) {
                bail!("拒绝非法的导出目录 '{}': 不允许包含 '..' 父目录跳转", custom_dir.display());
            }
        }
        let window = if opts.window.trim().is_empty() { "7d" } else { opts.window.trim() };
        let resolved_dir = resolve_storage_data_dir(storage);
        let base_data_dir = resolved_dir.clone().unwrap_or_else(|| cfg.data_dir.clone());
        let output_dir = opts.out_dir.clone().unwrap_or_else(|| {
            Self::default_packs_dir(&base_data_dir).join(format!("pack-{}", Utc::now().format("%Y%m%d-%H%M%S")))
        });
        fs::create_dir_all(&output_dir).with_context(|| format!("创建演进导出包目录失败: {}", output_dir.display()))?;
        apply_private_permissions(&output_dir, true);

        let home = effective_home_dir();
        let roots = cfg.effective_workspace_roots();
        let evo_report = ProductEvolutionEngine::evaluate(storage, window, 10);
        let snapshot_count = ProductEvolutionEngine::list_snapshots(storage, 100).len();
        let ab_report = ShadowAbEngine::build_ab_report(storage, cfg, window, 200)
            .map_err(|err| eprintln!("[EvolutionCollector][WARN] 汇总 Shadow A/B 报告失败: {}", err))
            .ok();
        let open_feedback = load_open_feedback_items(storage);

        let existing_daily = resolved_dir.as_ref().map(|d| load_harvest_jsonl(&Self::daily_harvest_path(d))).unwrap_or_default();
        let fresh = run_harvester(storage, resolved_dir.as_deref(), window, 10)?;
        let (merged_cases, _, merge_redactions, mut path_masks) = merge_and_trim_cases(
            existing_daily,
            fresh.cases,
            home.as_deref(),
            &roots,
            cfg.evolution.harvest_max_cases,
            cfg.evolution.harvest_max_bytes,
        )?;
        let mut secret_redactions = fresh.redacted_secrets_count.saturating_add(merge_redactions);

        let harvest_jsonl_path = output_dir.join(REGRESSION_JSONL_NAME);
        write_isomorphic_jsonl(&harvest_jsonl_path, &merged_cases)?;
        apply_private_permissions(&harvest_jsonl_path, false);
        let harvest_jsonl_content = fs::read_to_string(&harvest_jsonl_path)
            .with_context(|| format!("读取回归 JSONL 失败: {}", harvest_jsonl_path.display()))?;
        let replay_bench_command = format!("agent-body hooks replay-bench --path {}", harvest_jsonl_path.display());

        let raw_digest = render_evolution_digest(window, &evo_report, ab_report.as_ref(), &open_feedback, merged_cases.len(), &replay_bench_command);
        let digest_content = sanitize_and_mask_text(&raw_digest, home.as_deref(), &roots, &mut secret_redactions, &mut path_masks);
        let digest_path = output_dir.join(DIGEST_FILE_NAME);
        write_atomic_private(&digest_path, &digest_content)?;

        let digest_check = fs::read_to_string(&digest_path).with_context(|| format!("复检读取摘要失败: {}", digest_path.display()))?;
        let raw_secrets_verified_zero = verify_no_residual_secrets_in_text(&digest_check) && verify_no_residual_secrets_in_jsonl(&harvest_jsonl_content);
        let raw_home_verified_zero = check_raw_home_absent(&digest_check, home.as_deref()) && check_raw_home_absent(&harvest_jsonl_content, home.as_deref());
        if !raw_secrets_verified_zero || !raw_home_verified_zero {
            for p in [&digest_path, &harvest_jsonl_path] {
                if let Err(err) = fs::remove_file(p) {
                    eprintln!("[EvolutionCollector][WARN] 清理未通过隐私复检的文件 {} 失败: {}", p.display(), err);
                }
            }
            bail!("演进分析包隐私复检失败 (raw_secrets_verified_zero={}, raw_home_verified_zero={})，已中止输出", raw_secrets_verified_zero, raw_home_verified_zero);
        }

        let digest_sha256 = sha256_hex(&digest_check);
        let harvest_sha256 = sha256_hex(&harvest_jsonl_content);
        let privacy_audit = EvolutionPrivacyAudit { secret_redactions, path_masks, raw_secrets_verified_zero, raw_home_verified_zero };
        let (masked_replay_cmd, _) = mask_sensitive_paths(&replay_bench_command, home.as_deref(), &roots);
        let manifest = EvolutionPackManifest {
            generated_at: Utc::now().to_rfc3339(),
            window: window.to_string(),
            scoring_model: evo_report.scoring_model.clone(),
            zero_token_guarantee: true,
            digest_file: DIGEST_FILE_NAME.to_string(),
            harvest_jsonl_file: REGRESSION_JSONL_NAME.to_string(),
            digest_sha256: digest_sha256.clone(),
            harvest_sha256: harvest_sha256.clone(),
            harvest_case_count: merged_cases.len(),
            snapshot_count,
            feedback_open_count: open_feedback.len(),
            replay_bench_command: masked_replay_cmd,
            privacy_audit: privacy_audit.clone(),
        };
        let manifest_path = output_dir.join(MANIFEST_FILE_NAME);
        write_atomic_private(&manifest_path, &format!("{}\n", serde_json::to_string_pretty(&manifest).context("序列化 manifest.json 失败")?))?;

        Ok(EvolutionExportResult {
            output_dir: output_dir.to_string_lossy().to_string(),
            digest_path: digest_path.to_string_lossy().to_string(),
            harvest_jsonl_path: harvest_jsonl_path.to_string_lossy().to_string(),
            manifest_path: manifest_path.to_string_lossy().to_string(),
            harvest_case_count: merged_cases.len(),
            snapshot_count,
            feedback_open_count: open_feedback.len(),
            digest_sha256,
            harvest_sha256,
            replay_bench_command,
            privacy_audit,
        })
    }
}

fn clean_non_root_str(path: &Path) -> Option<String> {
    let s = path.to_string_lossy().trim_end_matches('/').to_string();
    (!s.is_empty() && s != "/").then_some(s)
}

fn effective_home_dir() -> Option<PathBuf> {
    let h = home_dir();
    clean_non_root_str(&h).map(|_| h)
}

fn build_analyzer_for_dir(data_dir: Option<&Path>) -> TokenAuditAnalyzer {
    if cfg!(test) {
        let base = data_dir.map(Path::to_path_buf).unwrap_or_else(|| std::env::temp_dir().join("agent-body-evo-test-empty"));
        TokenAuditAnalyzer::with_dirs(base.join("cache"), base.join("ledger"), base.join("brain"))
    } else {
        TokenAuditAnalyzer::default_host()
    }
}

fn run_harvester(storage: &Storage, data_dir: Option<&Path>, window: &str, latest: usize) -> Result<crate::hooks::failure_harvest::HarvestReport> {
    let analyzer = build_analyzer_for_dir(data_dir);
    FailureHarvester::harvest(
        &analyzer,
        Some(storage),
        &HarvestOptions { latest, window: window.to_string(), min_raw_bytes: 4096, include_audit: true, out: None, ..HarvestOptions::default() },
        &TokenGuardPolicy::default(),
    )
}

fn load_harvest_jsonl(path: &Path) -> Vec<HarvestedCase> {
    fs::read_to_string(path)
        .map(|raw| raw.lines().filter(|l| !l.trim().is_empty()).filter_map(|l| serde_json::from_str::<HarvestedCase>(l).ok()).collect())
        .unwrap_or_default()
}

fn load_open_feedback_items(storage: &Storage) -> Vec<FeedbackItem> {
    let items = match FeedbackEngine::find_existing_feedback_path() {
        Some(path) => FeedbackEngine::list_items(&path),
        None => FeedbackEngine::list_items_from_storage(storage, 200),
    };
    items
        .unwrap_or_default()
        .into_iter()
        .filter(|it| {
            let lower = it.status.to_ascii_lowercase();
            !lower.contains("done") && !lower.contains("closed") && !lower.contains("won't") && !it.status.contains("已完成") && !it.status.contains("已关闭")
        })
        .collect()
}

fn sanitize_and_mask_text(input: &str, home_dir: Option<&Path>, workspace_roots: &[PathBuf], secret_redactions: &mut usize, path_masks: &mut usize) -> String {
    let redacted = SecretRedactor::redact_preserving_newlines(input);
    if redacted != input {
        *secret_redactions = secret_redactions.saturating_add(1);
    }
    let (masked, hits) = mask_sensitive_paths(&redacted, home_dir, workspace_roots);
    *path_masks = path_masks.saturating_add(hits);
    masked
}

fn sanitize_and_mask_json(val: &Value, home_dir: Option<&Path>, workspace_roots: &[PathBuf], secret_redactions: &mut usize, path_masks: &mut usize) -> Value {
    match val {
        Value::String(s) => Value::String(sanitize_and_mask_text(s, home_dir, workspace_roots, secret_redactions, path_masks)),
        Value::Array(arr) => Value::Array(arr.iter().map(|v| sanitize_and_mask_json(v, home_dir, workspace_roots, secret_redactions, path_masks)).collect()),
        Value::Object(map) => Value::Object(map.iter().map(|(k, v)| (k.clone(), sanitize_and_mask_json(v, home_dir, workspace_roots, secret_redactions, path_masks))).collect()),
        other => other.clone(),
    }
}

fn merge_and_trim_cases(
    existing: Vec<HarvestedCase>,
    incoming: Vec<HarvestedCase>,
    home_dir: Option<&Path>,
    workspace_roots: &[PathBuf],
    max_cases: usize,
    max_bytes: usize,
) -> Result<(Vec<HarvestedCase>, String, usize, usize)> {
    let mut map: BTreeMap<String, HarvestedCase> = BTreeMap::new();
    let (mut secret_redactions, mut path_masks) = (0usize, 0usize);

    for mut case in existing.into_iter().chain(incoming) {
        case.target_summary = sanitize_and_mask_text(&case.target_summary, home_dir, workspace_roots, &mut secret_redactions, &mut path_masks);
        case.sanitized_output = sanitize_and_mask_text(&case.sanitized_output, home_dir, workspace_roots, &mut secret_redactions, &mut path_masks);
        case.sanitized_args = sanitize_and_mask_json(&case.sanitized_args, home_dir, workspace_roots, &mut secret_redactions, &mut path_masks);

        if let Some(prev) = map.get_mut(&case.signature_sha256) {
            prev.occurrences = prev.occurrences.saturating_add(case.occurrences);
            if (case.has_failure_anchor && !prev.has_failure_anchor) || (case.has_failure_anchor == prev.has_failure_anchor && case.raw_bytes > prev.raw_bytes) {
                prev.raw_bytes = case.raw_bytes;
                prev.has_failure_anchor = case.has_failure_anchor;
                prev.sanitized_args = case.sanitized_args;
                prev.sanitized_output = case.sanitized_output;
                prev.target_summary = case.target_summary;
            }
        } else {
            map.insert(case.signature_sha256.clone(), case);
        }
    }

    let mut all: Vec<HarvestedCase> = map.into_values().collect();
    all.sort_by(|a, b| b.occurrences.cmp(&a.occurrences).then_with(|| b.raw_bytes.cmp(&a.raw_bytes)).then_with(|| a.signature_sha256.cmp(&b.signature_sha256)));

    let (mut kept, mut jsonl_body) = (Vec::new(), String::new());
    for case in all {
        if kept.len() >= max_cases {
            break;
        }
        let line = format!("{}\n", serde_json::to_string(&case)?);
        if jsonl_body.len().saturating_add(line.len()) > max_bytes {
            continue;
        }
        jsonl_body.push_str(&line);
        kept.push(case);
    }
    Ok((kept, jsonl_body, secret_redactions, path_masks))
}

fn is_marker_stale(marker_path: &Path, interval_secs: u64) -> bool {
    fs::metadata(marker_path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .map(|elapsed| elapsed >= Duration::from_secs(interval_secs))
        .unwrap_or(true)
}

fn write_atomic_private(path: &Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).with_context(|| format!("创建目录失败: {}", parent.display()))?;
        apply_private_permissions(parent, true);
    }
    let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let tmp_path = path.with_file_name(format!(".{}.tmp.{}.{}", path.file_name().and_then(|n| n.to_str()).unwrap_or("file"), std::process::id(), nanos));
    let mut opts = OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let write_res = (|| -> Result<()> {
        let mut f = opts.open(&tmp_path).with_context(|| format!("创建临时文件失败: {}", tmp_path.display()))?;
        f.write_all(content.as_bytes())?;
        f.flush()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        if let Err(rm_err) = fs::remove_file(&tmp_path) {
            eprintln!("[EvolutionCollector][WARN] 清理临时文件 {} 失败: {}", tmp_path.display(), rm_err);
        }
        return Err(err);
    }
    fs::rename(&tmp_path, path).with_context(|| format!("原子替换文件失败: {}", path.display()))?;
    apply_private_permissions(path, false);
    Ok(())
}

#[cfg(unix)]
fn apply_private_permissions(path: &Path, is_dir: bool) {
    use std::os::unix::fs::PermissionsExt;
    let mode = if is_dir { 0o700 } else { 0o600 };
    if let Err(err) = fs::set_permissions(path, fs::Permissions::from_mode(mode)) {
        eprintln!("[EvolutionCollector][WARN] 设置私有权限 {:o} 失败 ({}): {}", mode, path.display(), err);
    }
}

#[cfg(not(unix))]
fn apply_private_permissions(_path: &Path, _is_dir: bool) {}

fn format_masked_display(path: &Path, data_dir: &Path, home_dir: Option<&Path>, workspace_roots: &[PathBuf]) -> String {
    if let Ok(rel) = path.strip_prefix(data_dir) {
        return format!("<DATA_DIR>/{}", rel.display());
    }
    mask_sensitive_paths(&path.to_string_lossy(), home_dir, workspace_roots).0
}

fn verify_no_residual_secrets_in_text(text: &str) -> bool {
    SecretRedactor::redact_preserving_newlines(text) == text
}

fn verify_json_value_no_secrets(val: &Value) -> bool {
    match val {
        Value::String(s) => verify_no_residual_secrets_in_text(s),
        Value::Array(arr) => arr.iter().all(verify_json_value_no_secrets),
        Value::Object(map) => map.values().all(verify_json_value_no_secrets),
        _ => true,
    }
}

fn verify_no_residual_secrets_in_jsonl(jsonl: &str) -> bool {
    jsonl
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .all(|line| serde_json::from_str::<Value>(line).is_ok_and(|v| verify_json_value_no_secrets(&v)))
}

fn check_raw_home_absent(text: &str, home_dir: Option<&Path>) -> bool {
    home_dir.and_then(clean_non_root_str).is_none_or(|h| !text.contains(h.as_str()))
}

fn render_evolution_digest(
    window: &str,
    report: &ProductEvolutionReport,
    ab_report: Option<&AbAnalysisReport>,
    open_feedback: &[FeedbackItem],
    harvest_case_count: usize,
    replay_bench_command: &str,
) -> String {
    let esc = |s: &str| s.replace('|', "/");
    let mut lines = vec![
        format!("# Agent Body 离线演进分析包 ({})", window),
        format!("- **评分模型**: `{}` | **零额外 Token 保证**: `true` | **生成时间**: `{}`", report.scoring_model, report.generated_at),
        format!("- **综合就绪分**: `{:.1}/100` (`{}`) | **Layer 0 护栏触发**: `{}/{}` | **回归样本**: `{}` | **开放反馈**: `{}`", report.overall_readiness_score, report.overall_verdict, report.guardrails_tripped, report.guardrails.len(), harvest_case_count, open_feedback.len()),
    ];
    if let Some(ref tr) = report.trend {
        lines.push(format!("- **趋势差分 (vs `{}`)**: score `{:+.1}` | net_tokens `{:+}` | regressions={} | improvements={}", tr.previous_snapshot_at, tr.readiness_score_delta, tr.net_tokens_saved_delta, tr.regressions.len(), tr.improvements.len()));
    }
    if !report.guardrails.is_empty() {
        lines.extend(["", "## Layer 0 反指标护栏", "| 护栏 | 状态 | 实测值 | 阈值 |", "| --- | --- | --- | --- |"].into_iter().map(str::to_string));
        for g in &report.guardrails {
            let st = if g.tripped { "TRIPPED" } else { g.status.as_str() };
            lines.push(format!("| `{}` {} | `{}` | {} | {} |", g.id, esc(&g.title), st, esc(&g.value_summary), esc(&g.threshold)));
        }
    }
    if !report.pillar_scores.is_empty() {
        lines.extend(["", "## 四象限支柱计分板", "| 支柱 | 名称 | 权重 | 得分 | 状态 |", "| --- | --- | ---: | ---: | --- |"].into_iter().map(str::to_string));
        for p in &report.pillar_scores {
            lines.push(format!("| `{}` | {} | {:.0}% | {:.1} | `{}` |", p.pillar_id, esc(&p.title), p.weight * 100.0, p.score, p.status));
        }
    }
    let non_pass: Vec<_> = report.claims.iter().filter(|c| c.status != ClaimStatus::Pass).collect();
    if !non_pass.is_empty() {
        lines.extend(["", "## 非 PASS 断言与差距", "| 断言 | 状态 | 得分 | 实测 | 差距 |", "| --- | --- | ---: | --- | --- |"].into_iter().map(str::to_string));
        for c in non_pass {
            lines.push(format!("| `{}` {} | `{:?}` | {:.1} | {} | {} |", c.id, esc(&c.name), c.status, c.score_pct, esc(&c.observed_summary), esc(&c.gap_summary)));
        }
    }
    if !report.missing_capability_clusters.is_empty() {
        lines.extend(["", "## Top 缺失能力聚类", "| 动作 | 签名 | 次数 | 建议能力 |", "| --- | --- | ---: | --- |"].into_iter().map(str::to_string));
        for cl in report.missing_capability_clusters.iter().take(10) {
            lines.push(format!("| `{}` | `{}` | {} | {} |", cl.action, cl.signature, cl.count, esc(&cl.suggested_capability)));
        }
    }
    if let Some(ab) = ab_report {
        lines.extend(["", "## Shadow A/B H1~H5 实证摘要"].into_iter().map(str::to_string));
        lines.push(format!("- **裁决**: `{}` | **对照样本**: `{}` | **胜/平/退/陈旧**: `{}/{}/{}/{}` | **胜率**: `{:.1}%` | **回退率**: `{:.1}%` | **Simpson 反转**: `{}`", ab.verdict, ab.shadow_comparisons, ab.body_wins, ab.ties, ab.body_regressions, ab.body_stale_incidents, ab.win_rate_pct, ab.regression_rate_pct, ab.simpson_reversal_detected));
        if !ab.by_kind.is_empty() {
            lines.extend(["| 类别 | 样本 | 胜 | 平 | 退 | 陈旧 | 省 Token% |", "| --- | ---: | ---: | ---: | ---: | ---: | ---: |"].into_iter().map(str::to_string));
            for k in &ab.by_kind {
                lines.push(format!("| `{}` | {} | {} | {} | {} | {} | {:.1}% |", k.kind, k.comparisons, k.body_wins, k.ties, k.regressions, k.stale_hits, k.avg_token_savings_pct));
            }
        }
    }
    if !open_feedback.is_empty() {
        lines.extend(["", "## 开放主观反馈"].into_iter().map(str::to_string));
        for item in open_feedback.iter().take(MAX_DIGEST_ITEMS) {
            lines.push(format!("- **`{}`** `{}` {} — {}", item.id, item.priority, item.title, item.status));
        }
    }
    if !report.feature_scorecards.is_empty() {
        lines.push(String::new());
        lines.push(crate::feedback::feature_scorecard::render_feature_scorecards_markdown(
            &report.feature_scorecards,
            &report.slow_drift_alerts,
        ));
    }
    if !report.decision_queue.is_empty() {
        lines.extend(["", "## 优先级决策队列", "| 优先级 | 动作 | 目标 | 依据 |", "| --- | --- | --- | --- |"].into_iter().map(str::to_string));
        for d in report.decision_queue.iter().take(MAX_DIGEST_ITEMS) {
            lines.push(format!("| `{}` | `{}` | {} (`{}`) | {} |", d.priority, d.action, esc(&d.title), d.target_id, esc(&d.rationale)));
        }
    }
    lines.extend(["", "## 同构回归回放验证命令", &format!("```bash\n{}\n```", replay_bench_command)].into_iter().map(str::to_string));
    lines.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::{AuditEventInput, AuditLogger};
    use crate::hooks::replay_bench::{ReplayBenchEngine, ReplayBenchOptions};

    fn test_config() -> Config {
        let mut cfg = Config::default();
        cfg.evolution.collection_mode = "standard".to_string();
        cfg.evolution.harvest_enabled = true;
        cfg.evolution.harvest_interval_secs = 3600;
        cfg.evolution.harvest_max_cases = 20;
        cfg.evolution.harvest_max_bytes = 32_768;
        cfg
    }

    fn record_recovery_failure(storage: &Storage, target: &str, snippet: &str) {
        AuditLogger::record_best_effort(
            storage,
            AuditEventInput::in_agent("hook", "hook_post_recovery", "run_command")
                .with_actor("test")
                .with_target("command", target)
                .with_outcome("failed")
                .with_delta(serde_json::json!({
                    "error_snippet": snippet,
                    "command_skeleton": "cmd <arg>",
                    "exit_code": 1,
                    "target_hint": target,
                })),
        );
    }

    #[test]
    fn test_maybe_harvest_daily_skips_when_mode_off() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let storage = Storage::open(&tmp.path().join("body.db"))?;
        let mut cfg = test_config();
        cfg.evolution.collection_mode = "off".to_string();
        let rep = EvolutionCollector::maybe_harvest_daily(&storage, &cfg)?;
        assert!(rep.skipped);
        assert_eq!(rep.reason, "mode_off");
        assert!(!EvolutionCollector::daily_harvest_path(tmp.path()).exists());
        Ok(())
    }

    #[test]
    fn test_harvest_daily_dedups_and_enforces_case_and_byte_caps() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let storage = Storage::open_in_memory()?;
        record_recovery_failure(&storage, "cmd_a", "duplicate failure 1");
        record_recovery_failure(&storage, "cmd_a", "duplicate failure 2");
        for i in 0..12 {
            record_recovery_failure(&storage, &format!("cmd_extra_{i}"), &"x".repeat(1200));
        }
        let mut cfg = test_config();
        cfg.evolution.harvest_max_cases = 10;
        cfg.evolution.harvest_max_bytes = 16_384;
        let rep = EvolutionCollector::harvest_daily_into_dir(&storage, &cfg, tmp.path(), "7d")?;
        assert!(!rep.skipped);
        assert!(rep.cases_after <= cfg.evolution.harvest_max_cases);
        assert!(rep.harvest_bytes <= cfg.evolution.harvest_max_bytes);
        let loaded = load_harvest_jsonl(&EvolutionCollector::daily_harvest_path(tmp.path()));
        let dup = loaded.iter().find(|c| c.target_summary.contains("cmd_a")).expect("cmd_a case present");
        assert_eq!(dup.occurrences, 2);

        cfg.evolution.harvest_max_bytes = 5_000;
        let rep2 = EvolutionCollector::harvest_daily_into_dir(&storage, &cfg, tmp.path(), "7d")?;
        assert!(rep2.harvest_bytes <= 5_000);
        let loaded2 = load_harvest_jsonl(&EvolutionCollector::daily_harvest_path(tmp.path()));
        assert!(loaded2.len() < 10);
        Ok(())
    }

    #[test]
    fn test_export_pack_privacy_verified_and_replayable() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let storage = Storage::open(&tmp.path().join("body.db"))?;
        let real_home = home_dir().to_string_lossy().to_string();
        let fake_sk = "sk-live-abcdef1234567890";
        let fake_bearer = "Bearer secret_tok_987654";

        // 直接写入未脱敏原始审计行，真实演练 FailureHarvester + EvolutionCollector 的双重脱敏与路径掩码
        storage.insert_audit_event(&crate::storage::models::AuditEventRecord {
            event_id: "evt-raw-privacy-test".to_string(),
            trace_id: "trace-raw-privacy-test".to_string(),
            session_id: "sess-raw-privacy-test".to_string(),
            domain: "IN_AGENT".to_string(),
            actor_kind: "agent_session".to_string(),
            actor_id: "test".to_string(),
            source_channel: "hook".to_string(),
            category: "hook_post_recovery".to_string(),
            action: "run_command".to_string(),
            target_type: "command".to_string(),
            target_id: format!("{}/proj/secret_cmd.sh", real_home),
            concurrency_mode: None,
            outcome: "failed".to_string(),
            before_after_delta: serde_json::json!({
                "error_snippet": format!("api call failed: {} and {} at {}/proj/a.rs", fake_sk, fake_bearer, real_home),
                "command_skeleton": "cmd <arg>",
                "exit_code": 1,
                "target_hint": format!("{}/proj/secret_cmd.sh", real_home),
            }),
            elapsed_us: 1200,
            evidence_sha256: "deadbeef".to_string(),
            created_at: Utc::now().to_rfc3339(),
        })?;
        let cfg = test_config();
        let res = EvolutionCollector::export_pack(
            &storage,
            &cfg,
            &EvolutionExportOptions { window: "7d".to_string(), out_dir: Some(tmp.path().join("exported_pack")) },
        )?;
        assert!(Path::new(&res.digest_path).exists());
        assert!(Path::new(&res.harvest_jsonl_path).exists());
        assert!(Path::new(&res.manifest_path).exists());
        assert!(res.privacy_audit.raw_secrets_verified_zero);
        assert!(res.privacy_audit.raw_home_verified_zero);
        assert!(res.privacy_audit.secret_redactions >= 1);
        assert!(res.privacy_audit.path_masks >= 1);

        let digest = fs::read_to_string(&res.digest_path)?;
        let harvest = fs::read_to_string(&res.harvest_jsonl_path)?;
        for (name, body) in [("digest", &digest), ("harvest", &harvest)] {
            assert!(!body.contains(fake_sk), "raw sk leaked into {name}");
            assert!(!body.contains("secret_tok_987654"), "raw bearer leaked into {name}");
            if !real_home.is_empty() && real_home != "/" {
                assert!(!body.contains(&real_home), "raw $HOME leaked into {name}");
            }
        }
        let analyzer = build_analyzer_for_dir(Some(tmp.path()));
        let replay = ReplayBenchEngine::run(
            &analyzer,
            &ReplayBenchOptions { path: Some(PathBuf::from(&res.harvest_jsonl_path)), latest: 1, json: true, ..ReplayBenchOptions::default() },
            &TokenGuardPolicy::default(),
        )?;
        assert_eq!(replay.scanned_sessions, 1);
        assert!(replay.sessions[0].tool_executions >= 1);
        Ok(())
    }

    #[test]
    fn test_export_pack_rejects_parent_dir_traversal() -> Result<()> {
        let storage = Storage::open_in_memory()?;
        let err = EvolutionCollector::export_pack(
            &storage,
            &test_config(),
            &EvolutionExportOptions { window: "7d".to_string(), out_dir: Some(PathBuf::from("/tmp/safe/../escape")) },
        )
        .expect_err("must reject parent dir traversal");
        assert!(err.to_string().contains(".."));
        Ok(())
    }
}
