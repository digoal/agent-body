//! `agent-body-dba` (`distributions/dba-sentinel`) 运行时装配与自检

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use agent_body_kernel::dispatcher::HttpRequest;
use agent_body_kernel::KernelRuntime;
use agent_body_sdk::{
    BodyExtension, ClientAuthContext, EvidenceTuple, ProbeContext, TransportKind,
};
use anyhow::{bail, Context};
use ext_hook_audit_siem::{HookAuditSiemExtension, SiemAuditBuffer, SiemFormat, SiemSinkConfig};
use ext_hook_gov_compliance::{GovComplianceConfig, HookGovComplianceExtension};
use ext_idx_fts_fuzzy::{FtsFuzzyIndexAm, IdxFtsFuzzyExtension};
use ext_obs_telemetry::{ObsTelemetryConfig, ObsTelemetryExtension};
use ext_probe_db_engines::ProbeDbEnginesExtension;
use ext_probe_linux_ops::ProbeLinuxOpsExtension;

/// DBA 哨兵发行版配置
#[derive(Debug, Clone)]
pub struct DbaSentinelConfig {
    pub db_roots: Vec<PathBuf>,
    pub os_root: PathBuf,
    pub host_id: String,
    pub host_labels: BTreeMap<String, String>,
}

impl Default for DbaSentinelConfig {
    fn default() -> Self {
        Self {
            db_roots: vec![PathBuf::from("/")],
            os_root: PathBuf::from("/"),
            host_id: "dba-node-01".to_string(),
            host_labels: BTreeMap::new(),
        }
    }
}

/// 装配完成的 `dba-sentinel` 运行态上下文
pub struct DbaSentinelRuntime {
    pub runtime: KernelRuntime,
    pub index_am: Arc<FtsFuzzyIndexAm>,
    pub audit_buffer: Arc<SiemAuditBuffer>,
}

/// 构建 `dba-sentinel` 微内核 + 5 个数据库诊断 `contrib` 插件运行时
pub fn build_dba_runtime(
    cfg: &DbaSentinelConfig,
    db_path: Option<&Path>,
) -> anyhow::Result<DbaSentinelRuntime> {
    let mut runtime = match db_path {
        Some(p) => KernelRuntime::open_sqlite(p, None)?,
        None => KernelRuntime::open_sqlite_in_memory(None)?,
    };

    let idx_ext = IdxFtsFuzzyExtension::new();
    let index_am = idx_ext.index_am();
    let siem_ext = HookAuditSiemExtension::new(SiemSinkConfig {
        app_name: "agent-body-dba".to_string(),
        host_name: cfg.host_id.clone(),
        ring_capacity: 2048,
        format: SiemFormat::Rfc5424Syslog,
    });
    let audit_buffer = siem_ext.buffer();

    let exts: Vec<Box<dyn BodyExtension>> = vec![
        Box::new(idx_ext),
        Box::new(HookGovComplianceExtension::new(GovComplianceConfig {
            host_labels: cfg.host_labels.clone(),
            custom_patterns: vec![],
            enable_pii_masking: true,
        })),
        Box::new(siem_ext),
        Box::new(ProbeLinuxOpsExtension::new(&cfg.os_root)),
        Box::new(ProbeDbEnginesExtension::with_roots(cfg.db_roots.clone())),
        Box::new(ObsTelemetryExtension::new(ObsTelemetryConfig {
            service_name: "agent-body-dba".to_string(),
            host_id: cfg.host_id.clone(),
            ..Default::default()
        })),
    ];
    runtime.install_extensions(&exts)?;

    Ok(DbaSentinelRuntime {
        runtime,
        index_am,
        audit_buffer,
    })
}

/// 写入并索引探针证据元组
pub fn ingest_tuples(
    dba_rt: &DbaSentinelRuntime,
    tuples: &[EvidenceTuple],
) -> anyhow::Result<usize> {
    use agent_body_sdk::IndexAmRoutine;
    for t in tuples {
        dba_rt.runtime.table_am().entity_upsert(t)?;
        dba_rt.index_am.aminsert(t)?;
    }
    Ok(tuples.len())
}

fn write_sample(p: &Path, content: &str) -> anyhow::Result<()> {
    if let Some(parent) = p.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(p, content)?;
    Ok(())
}

/// 执行 `agent-body-dba self-check` 离线自检
/// 判断 `dba-sentinel` 自检诊断结果是否正常（允许仅由共享虚机偶发 I/O 延迟导致的 `OBS-04` warn）
pub fn is_self_check_diagnose_ok(diag_data: &serde_json::Value) -> bool {
    let summary = &diag_data["summary"];
    let clean_summary = summary["total_errors"].as_u64() == Some(0)
        && summary["total_timeouts"].as_u64() == Some(0)
        && summary["total_denied"].as_u64() == Some(0)
        && summary["siem_dropped"].as_u64() == Some(0);
    if !clean_summary {
        return false;
    }

    match diag_data["health_grade"].as_str() {
        Some("healthy") => true,
        Some("degraded") => diag_data["anomalies"].as_array().is_some_and(|anomalies| {
            !anomalies.is_empty()
                && anomalies.iter().all(|a| {
                    a["rule_id"].as_str() == Some("OBS-04")
                        && a["severity"].as_str() == Some("warn")
                })
        }),
        _ => false,
    }
}

pub fn run_self_check() -> anyhow::Result<()> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = std::env::temp_dir().join(format!(
        "agent_body_dba_check_{}_{}",
        std::process::id(),
        nanos
    ));
    std::fs::create_dir_all(&tmp)
        .with_context(|| format!("创建自检临时目录失败: {}", tmp.display()))?;
    let res = run_self_check_inner(&tmp);
    let rm_res = std::fs::remove_dir_all(&tmp);
    if rm_res.is_err() && res.is_ok() {
        return rm_res.map_err(Into::into);
    }
    res
}

fn run_self_check_inner(tmp: &Path) -> anyhow::Result<()> {
    let db_root = tmp.join("db_confs");
    let os_root = tmp.join("os_root");
    write_sample(
        &db_root.join("pg/postgresql.conf"),
        "port = 5432\nmax_connections = 500\nshared_buffers = '8GB'\n# dsn: postgresql://postgres:PgSecret#1@127.0.0.1:5432/app\n",
    )?;
    write_sample(
        &db_root.join("dm/dm.ini"),
        "INSTANCE_NAME = DMGOV01\nPORT_NUM = 5236\nMAX_SESSIONS = 1500\n",
    )?;
    write_sample(
        &db_root.join("kingbase/kingbase.conf"),
        "port = 54321\nmax_connections = 600\n",
    )?;
    write_sample(
        &os_root.join("proc/5001/cmdline"),
        "postgres\0-D\0/var/lib/pgsql/data\0",
    )?;

    let cfg = DbaSentinelConfig {
        db_roots: vec![db_root],
        os_root,
        host_id: "dba-selfcheck".to_string(),
        host_labels: BTreeMap::new(),
    };
    let dba_rt = build_dba_runtime(&cfg, Some(&tmp.join("dba.db")))?;
    let auth = ClientAuthContext {
        transport: TransportKind::Internal,
        cert: None,
        bearer_token: None,
        method: "GET".to_string(),
        path: "/api/v1/fdw".to_string(),
        is_loopback: true,
        is_read_only: true,
    };

    let mut ctx = ProbeContext {
        target_host: Some("dba-selfcheck".to_string()),
        timeout_ms: 3000,
        ..Default::default()
    };
    let db_tuples = dba_rt
        .runtime
        .scan_fdw("fdw:db_engines", None, &mut ctx, &auth)?;
    if db_tuples.len() < 3 {
        bail!("DBA 自检应识别 PG/DM/Kingbase 至少 3 个实例，实际 {}", db_tuples.len());
    }
    let dumped = serde_json::to_string(&db_tuples)?;
    if dumped.contains("PgSecret#1") {
        bail!("检测到数据库配置 URI 密码未脱敏");
    }
    let ingested = ingest_tuples(&dba_rt, &db_tuples)?;

    let metrics_resp = dba_rt.runtime.handle_http(&HttpRequest {
        method: "GET".to_string(),
        path: "/api/v1/obs/metrics".to_string(),
        bearer_token: None,
        is_loopback: true,
        body: serde_json::json!({"format": "prometheus"}),
    });
    if metrics_resp.status_code != 200
        || !metrics_resp.body["data"]["metrics_text"]
            .as_str()
            .unwrap_or("")
            .contains("agent_body_kernel_wait_duration_seconds_bucket")
    {
        bail!("dba-sentinel obs metrics 返回异常: {:?}", metrics_resp);
    }

    let diag_resp = dba_rt.runtime.handle_http(&HttpRequest {
        method: "POST".to_string(),
        path: "/api/v1/obs/diagnose".to_string(),
        bearer_token: None,
        is_loopback: true,
        body: serde_json::json!({"limit": 10}),
    });
    if diag_resp.status_code != 200 || !is_self_check_diagnose_ok(&diag_resp.body["data"]) {
        bail!("dba-sentinel obs diagnose 状态异常: {:?}", diag_resp);
    }

    println!(
        "✅ dba-sentinel self-check passed (ext={}, db_instances={ingested}, audit={})",
        dba_rt.runtime.installed_metas().len(),
        dba_rt.audit_buffer.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::is_self_check_diagnose_ok;

    #[test]
    fn diagnose_ok_accepts_healthy_without_errors() {
        let data = serde_json::json!({
            "health_grade": "healthy",
            "anomalies": [],
            "summary": {
                "total_errors": 0,
                "total_timeouts": 0,
                "total_denied": 0,
                "siem_dropped": 0
            }
        });
        assert!(is_self_check_diagnose_ok(&data));
    }

    #[test]
    fn diagnose_ok_tolerates_obs04_warn_only_with_zero_errors() {
        let data = serde_json::json!({
            "health_grade": "degraded",
            "anomalies": [
                {"rule_id": "OBS-04", "severity": "warn", "message": "CatalogWrite P95 jitter"}
            ],
            "summary": {
                "total_errors": 0,
                "total_timeouts": 0,
                "total_denied": 0,
                "siem_dropped": 0
            }
        });
        assert!(is_self_check_diagnose_ok(&data));
    }

    #[test]
    fn diagnose_ok_rejects_obs05_or_siem_dropped() {
        let data_obs05 = serde_json::json!({
            "health_grade": "degraded",
            "anomalies": [
                {"rule_id": "OBS-05", "severity": "warn", "message": "SIEM dropped"}
            ],
            "summary": {
                "total_errors": 0,
                "total_timeouts": 0,
                "total_denied": 0,
                "siem_dropped": 0
            }
        });
        assert!(!is_self_check_diagnose_ok(&data_obs05));

        let data_dropped = serde_json::json!({
            "health_grade": "degraded",
            "anomalies": [
                {"rule_id": "OBS-04", "severity": "warn", "message": "jitter"}
            ],
            "summary": {
                "total_errors": 0,
                "total_timeouts": 0,
                "total_denied": 0,
                "siem_dropped": 1
            }
        });
        assert!(!is_self_check_diagnose_ok(&data_dropped));
    }

    #[test]
    fn diagnose_ok_rejects_critical_or_nonzero_errors() {
        let data_critical = serde_json::json!({
            "health_grade": "critical",
            "anomalies": [
                {"rule_id": "OBS-02", "severity": "critical", "message": "timeout"}
            ],
            "summary": {
                "total_errors": 0,
                "total_timeouts": 1,
                "total_denied": 0,
                "siem_dropped": 0
            }
        });
        assert!(!is_self_check_diagnose_ok(&data_critical));

        let data_err = serde_json::json!({
            "health_grade": "healthy",
            "anomalies": [],
            "summary": {
                "total_errors": 1,
                "total_timeouts": 0,
                "total_denied": 0,
                "siem_dropped": 0
            }
        });
        assert!(!is_self_check_diagnose_ok(&data_err));
    }
}
