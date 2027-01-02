//! RFC 42 外置脑唤醒驱动协议 (`awaken_driver.v1` JSON-over-stdio)
//!
//! 严格对齐脑体分离原则：
//! - Core Rust 二进制内零 LLM SDK、零 API Key 硬编码；
//! - 仅通过子进程 `stdin`/`stdout` JSON 协议调用经 SHA-256 恒定时间钉扎核验的外置驱动；
//! - 防路径穿越/软链逃逸、最小环境变量隔离、超时强杀、2 MiB 输出封顶；
//! - 驱动输出强制回流至 `CorollaryVerifier::settle_awakening`，外置驱动无法绕过反反刍与防注入门禁。

use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::body::consciousness::{
    compute_thermodynamics_ledger, emit_consciousness_telemetry, find_impulse_by_id,
    latest_staged_impulse, pulse_consciousness, sha256_hex_str, AwakeningImpulse,
    ConsciousnessMode,
};
use crate::body::consciousness_verify::{
    settle_awakening, SettleAwakeningInput, SettleAwakeningOutcome,
};
use crate::config::ConsciousnessConfig;
use crate::storage::Storage;

pub const AWAKEN_DRIVER_PROTOCOL: &str = "awaken_driver.v1";
pub const MAX_DRIVER_IO_BYTES: usize = 2 * 1024 * 1024;
const MIN_DRIVER_TIMEOUT_MS: u64 = 100;
const MAX_DRIVER_TIMEOUT_MS: u64 = 120_000;
const POLL_MS: u64 = 10;

static AWAKEN_DRIVER_RUNS_OK: AtomicU64 = AtomicU64::new(0);
static AWAKEN_DRIVER_RUNS_REJECTED: AtomicU64 = AtomicU64::new(0);
static AWAKEN_DRIVER_RUNS_ERROR: AtomicU64 = AtomicU64::new(0);

pub fn awaken_driver_metrics_snapshot() -> (u64, u64, u64) {
    (
        AWAKEN_DRIVER_RUNS_OK.load(Ordering::Relaxed),
        AWAKEN_DRIVER_RUNS_REJECTED.load(Ordering::Relaxed),
        AWAKEN_DRIVER_RUNS_ERROR.load(Ordering::Relaxed),
    )
}

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn short_prefix(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

fn constant_time_eq_ascii(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// `awaken_driver.toml` 驱动清单结构。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AwakenDriverManifest {
    pub protocol_version: String,
    pub driver_id: String,
    pub display_name: String,
    pub version: String,
    pub tier: String,
    pub entrypoint: String,
    pub entrypoint_sha256: String,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    #[serde(default)]
    pub max_tokens_cap: Option<u64>,
    #[serde(default)]
    pub description: String,
}

/// 经路径与 SHA-256 核验后的驱动描述符。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AwakenDriverDescriptor {
    pub driver_id: String,
    pub display_name: String,
    pub version: String,
    pub tier: String,
    pub description: String,
    pub driver_dir: String,
    pub entrypoint: String,
    pub expected_sha256: String,
    pub actual_sha256: String,
    pub sha256_verified: bool,
    pub timeout_ms: u64,
    pub max_tokens_cap: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AwakenDriverRequest {
    protocol_version: String,
    impulse: AwakeningImpulse,
    #[serde(default)]
    context_cards: Vec<crate::body::consciousness_context::SomaticContextCard>,
    #[serde(default)]
    introspection_thread: crate::body::consciousness_hypothesis::IntrospectionThreadSummary,
    max_tokens: u64,
    dry_run: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AwakenDriverResponse {
    protocol_version: String,
    status: String,
    #[serde(default)]
    monologue_summary: String,
    #[serde(default)]
    evidence_refs: Vec<String>,
    #[serde(default)]
    resolved_conflicts: Vec<String>,
    #[serde(default)]
    proposed_memory_note: Option<String>,
    #[serde(default)]
    expected_prediction: Option<String>,
    #[serde(default)]
    tokens_spent: u64,
    #[serde(default)]
    driver_model: String,
}

/// 执行外置驱动并通过伴随放电验真后的综合结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AwakenDriverRunReport {
    pub driver_id: String,
    pub driver_model: String,
    pub sha256_verified: bool,
    pub elapsed_ms: u64,
    #[serde(default)]
    pub context_cards_hydrated: usize,
    pub settlement: SettleAwakeningOutcome,
}

fn is_valid_driver_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

fn is_safe_relative_entry(rel: &str) -> bool {
    let p = Path::new(rel);
    if p.is_absolute() || rel.is_empty() {
        return false;
    }
    p.components()
        .all(|c| matches!(c, Component::Normal(_)))
}

/// 位置无关地解析 `awaken_drivers` 目录（零编译期项目根目录宏硬编码）。
pub fn resolve_awaken_drivers_dir(configured: &str) -> PathBuf {
    let trimmed = configured.trim();
    if !trimmed.is_empty() {
        let p = PathBuf::from(trimmed);
        if p.is_absolute() || p.is_dir() {
            return p;
        }
    }
    let cwd_examples = PathBuf::from("examples").join("awaken_drivers");
    if cwd_examples.is_dir() {
        return cwd_examples;
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join("examples").join("awaken_drivers");
            if sibling.is_dir() {
                return sibling;
            }
        }
    }
    crate::config::effective_data_dir().join("awaken_drivers")
}

/// 发现并验签目录下的所有 `awaken_driver.v1` 驱动。
pub fn list_awaken_drivers(drivers_dir: &Path) -> Result<Vec<AwakenDriverDescriptor>> {
    if !drivers_dir.is_dir() {
        return Ok(Vec::new());
    }
    let canon_root = fs::canonicalize(drivers_dir)
        .with_context(|| format!("解析驱动根目录失败: {}", drivers_dir.display()))?;
    let mut out = Vec::new();
    let entries = fs::read_dir(&canon_root)
        .with_context(|| format!("读取驱动目录失败: {}", canon_root.display()))?;
    for entry in entries.flatten() {
        let sub = entry.path();
        if !sub.is_dir() {
            continue;
        }
        let manifest_path = sub.join("awaken_driver.toml");
        if !manifest_path.is_file() {
            continue;
        }
        let raw_toml = match fs::read_to_string(&manifest_path) {
            Ok(s) => s,
            Err(_) => continue,
        };
        let manifest: AwakenDriverManifest = match toml::from_str(&raw_toml) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if manifest.protocol_version != AWAKEN_DRIVER_PROTOCOL
            || !is_valid_driver_id(&manifest.driver_id)
            || !is_safe_relative_entry(&manifest.entrypoint)
        {
            continue;
        }
        let canon_sub = match fs::canonicalize(&sub) {
            Ok(p) if p.starts_with(&canon_root) => p,
            _ => continue,
        };
        let entry_path = canon_sub.join(&manifest.entrypoint);
        let canon_entry = match fs::canonicalize(&entry_path) {
            Ok(p) if p.starts_with(&canon_sub) && p.is_file() => p,
            _ => continue,
        };
        let bytes = match fs::read(&canon_entry) {
            Ok(b) => b,
            Err(_) => continue,
        };
        let actual_sha = {
            use sha2::{Digest, Sha256};
            let mut h = Sha256::new();
            h.update(&bytes);
            let d = h.finalize();
            let mut s = String::with_capacity(64);
            for b in d {
                use std::fmt::Write as _;
                let _e = write!(&mut s, "{:02x}", b);
            }
            s
        };
        let expected_sha = manifest.entrypoint_sha256.trim().to_ascii_lowercase();
        let sha256_verified =
            is_valid_sha256_hex(&expected_sha) && constant_time_eq_ascii(&actual_sha, &expected_sha);
        out.push(AwakenDriverDescriptor {
            driver_id: manifest.driver_id,
            display_name: manifest.display_name,
            version: manifest.version,
            tier: manifest.tier,
            description: manifest.description,
            driver_dir: canon_sub.to_string_lossy().to_string(),
            entrypoint: canon_entry.to_string_lossy().to_string(),
            expected_sha256: expected_sha,
            actual_sha256: actual_sha,
            sha256_verified,
            timeout_ms: manifest
                .timeout_ms
                .unwrap_or(20_000)
                .clamp(MIN_DRIVER_TIMEOUT_MS, MAX_DRIVER_TIMEOUT_MS),
            max_tokens_cap: manifest.max_tokens_cap.unwrap_or(4_000).min(16_000),
        });
    }
    out.sort_by(|a, b| a.driver_id.cmp(&b.driver_id));
    Ok(out)
}

fn spawn_bounded_driver(
    desc: &AwakenDriverDescriptor,
    req_json: &[u8],
    timeout: Duration,
) -> Result<Vec<u8>> {
    let entry_path = Path::new(&desc.entrypoint);
    let mut cmd = if entry_path.extension().and_then(|s| s.to_str()) == Some("py") {
        let mut c = Command::new("python3");
        c.arg(entry_path);
        c
    } else {
        Command::new(entry_path)
    };
    cmd.env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".to_string()))
        .env("LANG", "C.UTF-8")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Ok(host) = std::env::var("OLLAMA_HOST") {
        cmd.env("OLLAMA_HOST", host);
    }
    if std::env::var("AGENT_BODY_AWAKEN_LIVE").as_deref() == Ok("1") {
        cmd.env("AGENT_BODY_AWAKEN_LIVE", "1");
        for var in [
            "HOME",
            "USER",
            "AGENT_BODY_AWAKEN_MODEL",
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "NO_PROXY",
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_BASE_URL",
        ] {
            if let Ok(val) = std::env::var(var) {
                cmd.env(var, val);
            }
        }
    }

    let mut child: Child = cmd
        .spawn()
        .with_context(|| format!("启动觉醒驱动 {} 失败", desc.driver_id))?;

    let stdout_pipe = child.stdout.take().context("读取觉醒驱动 stdout 管道失败")?;
    let stderr_pipe = child.stderr.take().context("读取觉醒驱动 stderr 管道失败")?;
    let cap = (MAX_DRIVER_IO_BYTES + 1) as u64;
    let out_reader = thread::spawn(move || -> Vec<u8> {
        let mut buf = Vec::new();
        let _r = stdout_pipe.take(cap).read_to_end(&mut buf);
        buf
    });
    let err_reader = thread::spawn(move || -> Vec<u8> {
        let mut buf = Vec::new();
        let _r = stderr_pipe.take(16_384).read_to_end(&mut buf);
        buf
    });

    if let Some(mut stdin) = child.stdin.take() {
        let _w = stdin.write_all(req_json);
    }

    let start = Instant::now();
    let status = loop {
        match child.try_wait()? {
            Some(st) => break st,
            None if start.elapsed() >= timeout => {
                let _k = child.kill();
                let _w = child.wait();
                let _oj = out_reader.join();
                let _ej = err_reader.join();
                AWAKEN_DRIVER_RUNS_ERROR.fetch_add(1, Ordering::Relaxed);
                bail!("DRIVER_TIMEOUT: 觉醒驱动 {} 执行超过 {}ms 已强杀", desc.driver_id, timeout.as_millis());
            }
            None => thread::sleep(Duration::from_millis(POLL_MS)),
        }
    };

    let stdout = out_reader.join().unwrap_or_default();
    let stderr = err_reader.join().unwrap_or_default();
    if stdout.len() > MAX_DRIVER_IO_BYTES {
        AWAKEN_DRIVER_RUNS_ERROR.fetch_add(1, Ordering::Relaxed);
        bail!("DRIVER_OUTPUT_OVERFLOW: 觉醒驱动输出超过 2 MiB 上限");
    }
    if !status.success() {
        AWAKEN_DRIVER_RUNS_ERROR.fetch_add(1, Ordering::Relaxed);
        let err_msg = String::from_utf8_lossy(&stderr);
        bail!(
            "DRIVER_EXIT_ERROR: 觉醒驱动 {} 退出码 {:?}: {}",
            desc.driver_id,
            status.code(),
            err_msg.trim()
        );
    }
    Ok(stdout)
}

/// 调度指定（或默认）外置 `awaken_driver.v1` 驱动执行一次觉醒逆熵，并强制通过伴随放电验真结算。
pub fn run_awaken_driver(
    storage: &Storage,
    cfg: &ConsciousnessConfig,
    driver_override: Option<&str>,
    impulse_id_override: Option<&str>,
    drivers_dir_override: Option<&Path>,
    max_tokens_override: Option<u64>,
    dry_run: bool,
) -> Result<AwakenDriverRunReport> {
    if !cfg.enabled {
        bail!("CONSCIOUSNESS_DISABLED: [consciousness].enabled = false");
    }
    if ConsciousnessMode::from_str_lossy(&cfg.mode) == ConsciousnessMode::SomaticOnly {
        AWAKEN_DRIVER_RUNS_REJECTED.fetch_add(1, Ordering::Relaxed);
        bail!("SOMATIC_ONLY_MODE: 当前运行模式为 somatic_only，禁止调度外置唤醒驱动");
    }
    let ledger = compute_thermodynamics_ledger(storage, cfg);
    if ledger.auto_downgraded_to_morning_epiphany {
        AWAKEN_DRIVER_RUNS_REJECTED.fetch_add(1, Ordering::Relaxed);
        bail!(
            "THERMODYNAMICS_GUARD: {}",
            ledger
                .downgrade_reason
                .unwrap_or_else(|| "已触发自动降级保护".to_string())
        );
    }

    let driver_id = driver_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| cfg.active_driver.trim());
    if !is_valid_driver_id(driver_id) {
        AWAKEN_DRIVER_RUNS_REJECTED.fetch_add(1, Ordering::Relaxed);
        bail!("INVALID_DRIVER_ID: 非法驱动 ID `{driver_id}`");
    }

    let drivers_dir = drivers_dir_override
        .map(PathBuf::from)
        .unwrap_or_else(|| resolve_awaken_drivers_dir(&cfg.drivers_dir));
    let drivers = list_awaken_drivers(&drivers_dir)?;
    let desc = drivers
        .into_iter()
        .find(|d| d.driver_id == driver_id)
        .with_context(|| format!("DRIVER_NOT_FOUND: 未在 {} 中找到驱动 `{driver_id}`", drivers_dir.display()))?;

    if cfg.require_sha256_pin && !desc.sha256_verified {
        AWAKEN_DRIVER_RUNS_REJECTED.fetch_add(1, Ordering::Relaxed);
        if !dry_run {
            emit_consciousness_telemetry(
                storage,
                "driver_run",
                "driver_error",
                &format!("driver={driver_id};err=sha256_invalid"),
            );
        }
        if !is_valid_sha256_hex(&desc.expected_sha256) {
            bail!("SHA256_PIN_MISSING: 驱动 `{driver_id}` 缺少有效的 64 位 SHA-256 钉扎");
        }
        bail!(
            "SHA256_MISMATCH: 驱动 `{driver_id}` 入口哈希校验失败 (expected={}, actual={})",
            short_prefix(&desc.expected_sha256, 12),
            short_prefix(&desc.actual_sha256, 12)
        );
    }

    let per_run_cap = max_tokens_override
        .filter(|&v| v > 0)
        .map(|v| v.min(cfg.max_tokens_per_awakening))
        .unwrap_or(cfg.max_tokens_per_awakening)
        .min(desc.max_tokens_cap);
    let max_tokens = if cfg.daily_token_budget > 0 {
        let rem = per_run_cap.min(ledger.budget_remaining_24h);
        if rem == 0 {
            AWAKEN_DRIVER_RUNS_REJECTED.fetch_add(1, Ordering::Relaxed);
            bail!("THERMODYNAMICS_GUARD: 24h 主动独白 Token 预算剩余为 0，禁止调用外置驱动");
        }
        rem
    } else {
        per_run_cap
    };

    // 解析目标觉醒脉冲（无指定且无待投递脉冲时现场触发一次自由能脉冲）
    let impulse = if let Some(id) = impulse_id_override.map(str::trim).filter(|s| !s.is_empty()) {
        find_impulse_by_id(storage, id)
            .with_context(|| format!("IMPULSE_NOT_FOUND: 未找到脉冲 `{id}`"))?
    } else if let Some(staged) = latest_staged_impulse(storage) {
        staged
    } else {
        let pulsed = pulse_consciousness(storage, cfg, dry_run)?;
        match pulsed.impulse {
            Some(imp) => imp,
            None => bail!("NO_ACTIVE_IMPULSE: {}", pulsed.message),
        }
    };

    let context_cards = crate::body::consciousness_context::hydrate_somatic_context_cards(
        storage,
        &impulse.evidence_refs,
    );
    let context_cards_hydrated = context_cards.len();
    let introspection_thread =
        crate::body::consciousness_hypothesis::build_introspection_thread(storage);
    let req = AwakenDriverRequest {
        protocol_version: AWAKEN_DRIVER_PROTOCOL.to_string(),
        impulse: impulse.clone(),
        context_cards,
        introspection_thread,
        max_tokens,
        dry_run,
    };
    let req_bytes = serde_json::to_vec(&req)?;
    let timeout = Duration::from_millis(
        cfg.driver_timeout_ms
            .min(desc.timeout_ms)
            .clamp(MIN_DRIVER_TIMEOUT_MS, MAX_DRIVER_TIMEOUT_MS),
    );

    let t0 = Instant::now();
    let stdout = match spawn_bounded_driver(&desc, &req_bytes, timeout) {
        Ok(bytes) => bytes,
        Err(err) => {
            if !dry_run {
                emit_consciousness_telemetry(
                    storage,
                    "driver_run",
                    "driver_error",
                    &format!("driver={driver_id};err={}", short_prefix(&err.to_string(), 120)),
                );
            }
            return Err(err);
        }
    };
    let elapsed_ms = t0.elapsed().as_millis() as u64;

    let resp: AwakenDriverResponse = match serde_json::from_slice(&stdout) {
        Ok(r) => r,
        Err(err) => {
            AWAKEN_DRIVER_RUNS_ERROR.fetch_add(1, Ordering::Relaxed);
            if !dry_run {
                emit_consciousness_telemetry(
                    storage,
                    "driver_run",
                    "driver_error",
                    &format!("driver={driver_id};err=bad_json"),
                );
            }
            return Err(anyhow::Error::new(err).context(format!(
                "解析觉醒驱动 `{driver_id}` 输出 JSON 失败 (sha256={})",
                short_prefix(&sha256_hex_str(&String::from_utf8_lossy(&stdout)), 12)
            )));
        }
    };
    if resp.protocol_version != AWAKEN_DRIVER_PROTOCOL {
        AWAKEN_DRIVER_RUNS_REJECTED.fetch_add(1, Ordering::Relaxed);
        if !dry_run {
            emit_consciousness_telemetry(
                storage,
                "driver_run",
                "driver_error",
                &format!("driver={driver_id};err=protocol_mismatch"),
            );
        }
        bail!(
            "PROTOCOL_MISMATCH: 期望 {AWAKEN_DRIVER_PROTOCOL}，收到 `{}`",
            resp.protocol_version
        );
    }

    let settlement = settle_awakening(
        storage,
        cfg,
        SettleAwakeningInput {
            impulse_id: impulse.impulse_id,
            monologue_summary: resp.monologue_summary,
            evidence_refs: resp.evidence_refs,
            resolved_conflicts: resp.resolved_conflicts,
            proposed_memory_note: resp.proposed_memory_note,
            expected_prediction: resp.expected_prediction,
            tokens_spent: resp.tokens_spent.min(max_tokens),
            driver_id: Some(desc.driver_id.clone()),
            dry_run,
        },
    )?;
    if settlement.accepted {
        AWAKEN_DRIVER_RUNS_OK.fetch_add(1, Ordering::Relaxed);
    } else {
        AWAKEN_DRIVER_RUNS_REJECTED.fetch_add(1, Ordering::Relaxed);
    }

    Ok(AwakenDriverRunReport {
        driver_id: desc.driver_id,
        driver_model: if resp.driver_model.trim().is_empty() {
            "external-driver".to_string()
        } else {
            resp.driver_model
        },
        sha256_verified: desc.sha256_verified,
        context_cards_hydrated,
        elapsed_ms,
        settlement,
    })
}
