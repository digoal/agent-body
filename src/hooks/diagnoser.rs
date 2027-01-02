//! AOPCC 三态并发分类器 (`ConcurrencyPolicyClassifier`) 与碰壁秒级自愈诊断器 (`OptimisticFailureDiagnoser`)
//!
//! 落地设计规格 `15-adaptive-optimistic-pessimistic-concurrency-spec.md`：
//! 1. **三态并发路由 (`ActionConcurrencyMode`)**：
//!    - `OPTIMISTIC`：只读探测、客户端连接（如 `psql -p 5432` / `curl`）、已授权 CLI、`/root/new/tmp/` 验证——零前置门禁阻塞；
//!    - `CAUTIOUS_CAS`：常规工作区文件新建/编辑——静默本地放置规约校验；
//!    - `PESSIMISTIC_LOCK`：服务端端口绑定、高危系统路径、破坏性命令、服务启停、协作锁资源——强制前置悲观拦截。
//! 2. **PostToolUse 碰壁秒级自愈 (`< 2ms` OCC Abort Recovery)**：
//!    针对 `ECONNREFUSED`、`password authentication failed`、`command not found`、`EADDRINUSE`
//!    四类高频乐观碰壁场景，即时反查宿主机真实端口/工具/服务状态并注入替代处方，同时自动降级失效租约。

use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::fact::automation::AutomationTopology;
use crate::fact::capability::CapabilityEngine;
use crate::fact::process_net::ProcessNetTopology;
use crate::storage::models::ChangeRecord;
use crate::storage::Storage;
use super::diagnoser_helpers::{
    contains_destructive_pattern, extract_missing_binary, extract_port_hint,
    infer_capability_intent, is_critical_system_path, is_optimistic_client_or_dev_command,
    is_read_only_tool, is_sandbox_tmp_path, is_server_listen_command,
};

/// AOPCC 三态动作并发控制模式
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ActionConcurrencyMode {
    Optimistic,
    CautiousCas,
    PessimisticLock,
}

impl ActionConcurrencyMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Optimistic => "OPTIMISTIC",
            Self::CautiousCas => "CAUTIOUS_CAS",
            Self::PessimisticLock => "PESSIMISTIC_LOCK",
        }
    }
}

impl std::fmt::Display for ActionConcurrencyMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

/// 动作并发分类结论
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConcurrencyClassification {
    pub mode: ActionConcurrencyMode,
    pub reason: String,
}

/// 乐观直行失败后的秒级自愈处方
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FailureRecoveryPrescription {
    /// `CONNECTION_REFUSED` | `AUTH_ASSUMPTION_FAILED` | `COMMAND_NOT_FOUND` | `PORT_ADDR_IN_USE`
    pub failure_kind: String,
    pub target: String,
    pub root_cause: String,
    pub recovery_actions: Vec<String>,
    pub lease_downgraded: bool,
    pub elapsed_us: u128,
}

pub struct ConcurrencyPolicyClassifier;

impl ConcurrencyPolicyClassifier {
    /// 根据工具名与调用参数确定并发模式 (`OPTIMISTIC` / `CAUTIOUS_CAS` / `PESSIMISTIC_LOCK`)
    pub fn classify(tool_name: &str, args: &Value) -> ConcurrencyClassification {
        let tool_lower = tool_name.trim().to_lowercase();

        // 1. 显式只读工具：直接乐观放行
        if is_read_only_tool(&tool_lower) {
            return ConcurrencyClassification {
                mode: ActionConcurrencyMode::Optimistic,
                reason: "只读探查动作，零副作用，采用乐观直行 (OPTIMISTIC)".to_string(),
            };
        }

        // 2. 命令行执行 (run_command / bash / exec 等)
        if let Some(cmd_str) = args
            .get("command")
            .or_else(|| args.get("cmd"))
            .and_then(|v| v.as_str())
        {
            let norm = cmd_str
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase();

            if contains_destructive_pattern(&norm) {
                return ConcurrencyClassification {
                    mode: ActionConcurrencyMode::PessimisticLock,
                    reason: "高危破坏性命令（C_fail 极高），强制悲观前置拦截 (PESSIMISTIC_LOCK)"
                        .to_string(),
                };
            }

            if is_server_listen_command(&norm) {
                return ConcurrencyClassification {
                    mode: ActionConcurrencyMode::PessimisticLock,
                    reason: "检测到服务端监听端口绑定指令，强制悲观端口防撞核验 (PESSIMISTIC_LOCK)"
                        .to_string(),
                };
            }

            if is_optimistic_client_or_dev_command(&norm) {
                return ConcurrencyClassification {
                    mode: ActionConcurrencyMode::Optimistic,
                    reason: "客户端连接/开发调试/只读探测指令（可逆、低 C_fail），采用乐观直行 (OPTIMISTIC)"
                        .to_string(),
                };
            }
        }

        // 3. 显式携带端口参数（bind_port / start_server 等服务端绑定动作）
        if args.get("port").and_then(|v| v.as_u64()).is_some() {
            return ConcurrencyClassification {
                mode: ActionConcurrencyMode::PessimisticLock,
                reason: "涉及服务监听端口分配，强制悲观端口与协作锁核验 (PESSIMISTIC_LOCK)"
                    .to_string(),
            };
        }

        // 4. 服务启停操作
        if args
            .get("service")
            .or_else(|| args.get("service_name"))
            .and_then(|v| v.as_str())
            .is_some()
            || tool_lower.contains("service")
        {
            return ConcurrencyClassification {
                mode: ActionConcurrencyMode::PessimisticLock,
                reason: "涉及宿主机守护服务启停，强制悲观协作锁检查 (PESSIMISTIC_LOCK)".to_string(),
            };
        }

        // 5. 文件写入/编辑路径分级
        if let Some(path_str) = args
            .get("path")
            .or_else(|| args.get("file_path"))
            .or_else(|| args.get("target"))
            .and_then(|v| v.as_str())
        {
            if is_critical_system_path(path_str) {
                return ConcurrencyClassification {
                    mode: ActionConcurrencyMode::PessimisticLock,
                    reason: "命中高危系统/凭据路径，强制悲观安全红线拦截 (PESSIMISTIC_LOCK)"
                        .to_string(),
                };
            }
            if is_sandbox_tmp_path(path_str) {
                return ConcurrencyClassification {
                    mode: ActionConcurrencyMode::Optimistic,
                    reason: "位于受控临时验证沙盒目录，采用乐观直写 (OPTIMISTIC)"
                        .to_string(),
                };
            }
            if tool_lower.contains("write")
                || tool_lower.contains("edit")
                || tool_lower.contains("create")
            {
                return ConcurrencyClassification {
                    mode: ActionConcurrencyMode::CautiousCas,
                    reason: "常规工作区文件变更，采用轻量条件 CAS 静态校验 (CAUTIOUS_CAS)"
                        .to_string(),
                };
            }
        }

        ConcurrencyClassification {
            mode: ActionConcurrencyMode::CautiousCas,
            reason: "常规操作采用轻量条件校验 (CAUTIOUS_CAS)".to_string(),
        }
    }
}

pub struct OptimisticFailureDiagnoser;

impl OptimisticFailureDiagnoser {
    /// 当工具乐观直行失败 (`success=false`) 时，在毫秒级内反查宿主机真实事实并注入自愈处方
    pub fn diagnose(
        storage: &Storage,
        tool_name: &str,
        args: &Value,
        error_output: &str,
    ) -> Option<FailureRecoveryPrescription> {
        let t0 = Instant::now();
        let combined_err = build_combined_error_text(args, error_output);
        if combined_err.trim().is_empty() {
            return None;
        }
        let err_lower = combined_err.to_lowercase();
        let cmd_str = args
            .get("CommandLine")
            .or_else(|| args.get("command"))
            .or_else(|| args.get("cmd"))
            .or_else(|| args.get("Command"))
            .and_then(|v| v.as_str())
            .unwrap_or("");

        // 模式 5 (Phase 76): PostgreSQL 事务记忆 MVCC / OCC 纪元冲突自愈 (<2ms)
        if err_lower.contains("mvcc_epoch_conflict")
            || err_lower.contains("could not serialize access")
            || err_lower.contains("sqlstate 40001")
        {
            let target = args
                .get("fact_key")
                .and_then(|v| v.as_str())
                .map(|k| format!("fact_key:{}", k))
                .unwrap_or_else(|| "memory:pg_tx".to_string());
            return Some(FailureRecoveryPrescription {
                failure_kind: "MVCC_EPOCH_CONFLICT".to_string(),
                target,
                root_cause: "检测到多 Agent 并发写事务记忆发生 MVCC/OCC 逻辑纪元冲突（严禁持长 2PL 锁）".to_string(),
                recovery_actions: vec![
                    "先运行 `agent-body memory search \"\" --include-history` 或 `body_memory_search(include_history=true)` 获取最新 tx_epoch".to_string(),
                    "使用最新 `expected_epoch` 重试写入，或省略 `expected_epoch` 走双时态自动写穿追加".to_string(),
                ],
                lease_downgraded: false,
                elapsed_us: t0.elapsed().as_micros(),
            });
        }

        // 模式 4：端口占用冲突 (Address already in use / EADDRINUSE)
        if err_lower.contains("address already in use") || err_lower.contains("eaddrinuse") {
            let mut actions = Vec::new();
            let Some(port) = extract_port_hint(args, &combined_err, cmd_str) else {
                actions.push("请运行 `agent-body platform ports` 查看当前占用端口，或使用 `--port <空闲端口>` 重试".to_string());
                return Some(FailureRecoveryPrescription {
                    failure_kind: "PORT_ADDR_IN_USE".to_string(),
                    target: "port:unknown".to_string(),
                    root_cause: "发生端口绑定冲突 (EADDRINUSE)，未能从命令或报错文本中识别具体端口号".to_string(),
                    recovery_actions: actions,
                    lease_downgraded: false,
                    elapsed_us: t0.elapsed().as_micros(),
                });
            };
            let root_cause = match ProcessNetTopology::check_port(port, 3) {
                Ok(res) if res.status.eq_ignore_ascii_case("occupied") => {
                    let proc_info = res
                        .occupied_by
                        .as_ref()
                        .and_then(|p| p.process_name.clone())
                        .unwrap_or_else(|| "未知进程".to_string());
                    let pid = res
                        .occupied_by
                        .as_ref()
                        .and_then(|p| p.pid)
                        .unwrap_or(0);
                    actions.push(format!(
                        "推荐直接切换空闲端口重跑: {:?}",
                        res.recommended_free_ports
                    ));
                    actions.push(format!(
                        "或运行 `agent-body env port {}` 查看完整占用上下文",
                        port
                    ));
                    format!(
                        "端口 `{}` 已被 `{}` (PID {}) 占用，导致绑定冲突",
                        port, proc_info, pid
                    )
                }
                Ok(res) => {
                    if !res.recommended_free_ports.is_empty() {
                        actions.push(format!(
                            "建议改用推荐空闲端口: {:?}",
                            res.recommended_free_ports
                        ));
                    }
                    format!("端口 `{}` 发生绑定冲突 (EADDRINUSE)", port)
                }
                Err(_) => {
                    actions.push("请使用 `--port <空闲端口>` 重试或执行 `agent-body platform ports`".to_string());
                    format!("端口 `{}` 发生绑定冲突 (EADDRINUSE)", port)
                }
            };

            return Some(FailureRecoveryPrescription {
                failure_kind: "PORT_ADDR_IN_USE".to_string(),
                target: format!("port:{}", port),
                root_cause,
                recovery_actions: actions,
                lease_downgraded: false,
                elapsed_us: t0.elapsed().as_micros(),
            });
        }

        // 模式 2：认证/权限假设失败 (如“免密直连 PG”假设失效)
        if err_lower.contains("password authentication failed")
            || err_lower.contains("no password supplied")
            || err_lower.contains("fatal: role")
            || err_lower.contains("access denied for user")
            || err_lower.contains("authentication failed")
        {
            let port_opt = extract_port_hint(args, &combined_err, cmd_str);
            let target = match port_opt {
                Some(p) => format!("port:{}", p),
                None if cmd_str.to_lowercase().contains("psql")
                    || err_lower.contains("postgres")
                    || err_lower.contains("role") =>
                {
                    "port:5432".to_string()
                }
                None => format!("auth:{}", tool_name),
            };
            let lease_downgraded = record_optimistic_miss(
                storage,
                &target,
                "AUTH_ASSUMPTION_FAILED",
                &combined_err,
            );

            let mut actions = Vec::new();
            if target.contains("5432") || err_lower.contains("postgres") || cmd_str.contains("psql") {
                actions.push(
                    "本地 peer 认证免密快捷方式: `sudo -u postgres psql -p 5432` 或显式指定 `-U postgres`"
                        .to_string(),
                );
                actions.push(
                    "如需 TCP 口令登录，可检查 `~/.pgpass` 或由 `agent-body service list` 查询凭据环境变量名"
                        .to_string(),
                );
            } else {
                actions.push(
                    "请通过 `agent-body service list` 查看已登记外部服务对应的 `auth_env_var` 环境变量"
                        .to_string(),
                );
            }

            // 查找外部服务通讯录中已脱敏登记的 auth_env_var（严禁返回任何明文密钥）
            if let Ok(svcs) = storage.list_external_services(None) {
                for s in svcs {
                    if let Some(env_var) = s.auth_env_var {
                        let sl = s.service_name.to_lowercase();
                        if err_lower.contains(&sl) || cmd_str.to_lowercase().contains(&sl) || target.contains("5432") && sl.contains("pg") {
                            actions.push(format!(
                                "检测到相关外部服务 `{}` 使用环境变量 `{}` 进行鉴权",
                                s.service_name, env_var
                            ));
                        }
                    }
                }
            }

            return Some(FailureRecoveryPrescription {
                failure_kind: "AUTH_ASSUMPTION_FAILED".to_string(),
                target,
                root_cause: "乐观假设「本地免密/默认角色直连」校验失败，服务要求合法身份认证"
                    .to_string(),
                recovery_actions: actions,
                lease_downgraded,
                elapsed_us: t0.elapsed().as_micros(),
            });
        }

        let cmd_lower = cmd_str.to_ascii_lowercase();
        let is_test_or_gate_cmd = cmd_lower.contains("cargo test")
            || cmd_lower.contains("pytest")
            || cmd_lower.contains("unittest")
            || cmd_lower.contains("make quality-gate")
            || cmd_lower.contains("make test")
            || cmd_lower.contains("make check");

        // 模式 1：服务连接拒绝 (ECONNREFUSED / Connection refused / could not connect to server)
        if !is_test_or_gate_cmd
            && (err_lower.contains("connection refused")
                || err_lower.contains("econnrefused")
                || err_lower.contains("could not connect to server")
                || err_lower.contains("failed to connect")
                || err_lower.contains("is the server running"))
        {
            let port = extract_port_hint(args, &combined_err, cmd_str).unwrap_or_else(|| {
                if cmd_str.contains("psql") || err_lower.contains("postgres") {
                    5432
                } else if err_lower.contains("ollama") {
                    11434
                } else if err_lower.contains("redis") {
                    6379
                } else {
                    5432
                }
            });
            let target = format!("port:{}", port);
            let lease_downgraded = record_optimistic_miss(
                storage,
                &target,
                "CONNECTION_REFUSED",
                &combined_err,
            );

            let mut actions = Vec::new();
            let active_ports = ProcessNetTopology::scan_listening_ports().unwrap_or_default();
            let target_alive = active_ports.iter().any(|p| p.port == port);
            let mut seen_ports = std::collections::HashSet::new();
            let active_list: Vec<String> = active_ports
                .iter()
                .filter(|p| !p.is_system_daemon)
                .filter(|p| seen_ports.insert((p.port, p.process_name.clone())))
                .take(6)
                .map(|p| {
                    format!(
                        ":{} ({})",
                        p.port,
                        p.process_name.as_deref().unwrap_or("service")
                    )
                })
                .collect();

            if !active_list.is_empty() {
                actions.push(format!(
                    "宿主机当前实际在听非系统端口: {}",
                    active_list.join(", ")
                ));
            } else {
                actions.push("宿主机当前未发现其它在听应用端口，请确认对应服务是否已拉起".to_string());
            }

            if let Ok(units) = AutomationTopology::scan_systemd_services() {
                let svc_matches: Vec<String> = units
                    .into_iter()
                    .filter(|u| {
                        let nl = u.service_name.to_lowercase();
                        (port == 5432 && nl.contains("postgres"))
                            || (port == 11434 && nl.contains("ollama"))
                            || (port == 6379 && nl.contains("redis"))
                            || ((port == 8756 || port == 8765) && nl.contains("agent-body"))
                    })
                    .take(2)
                    .map(|u| u.service_name)
                    .collect();
                if !svc_matches.is_empty() {
                    actions.push(format!(
                        "发现关联 systemd 单元，可运行 `systemctl status {}` 检查/拉起服务",
                        svc_matches.join(" ")
                    ));
                }
            }
            if port == 5432 && !target_alive {
                actions.push(
                    "如仅需本地轻量 SQL/分析验证，也可直接使用已就绪的 `sqlite3` / `duckdb` 或拉起临时 PG 实例"
                        .to_string(),
                );
            }

            let root_cause = if target_alive {
                format!(
                    "端口 `{}` 虽然存在 LISTEN 进程，但目标连接地址/套接字拒绝连接（请核查 bind_ip 或 unix_socket）",
                    port
                )
            } else {
                format!(
                    "目标端口 `{}` 当前在宿主机 /proc 中无监听进程（服务已离线或未启动），已同步降级该乐观租约",
                    port
                )
            };

            return Some(FailureRecoveryPrescription {
                failure_kind: "CONNECTION_REFUSED".to_string(),
                target,
                root_cause,
                recovery_actions: actions,
                lease_downgraded,
                elapsed_us: t0.elapsed().as_micros(),
            });
        }

        // 模式 3：命令/工具未找到 (command not found / exit 127 / shell exec No such file or directory)
        let is_shell_exec_missing = [
            "bash:",
            "sh:",
            "zsh:",
            "exec:",
            "env:",
        ]
        .iter()
        .any(|prefix| {
            err_lower.lines().any(|line| {
                let lt = line.trim_start();
                lt.starts_with(prefix) && lt.contains("no such file or directory")
            })
        });
        let has_exit_127 = err_lower.contains("exit code 127") || err_lower.contains("exit status 127");
        if err_lower.contains("command not found")
            || has_exit_127
            || (err_lower.contains(": not found") && !cmd_str.is_empty())
            || (is_shell_exec_missing && !cmd_str.is_empty())
        {
            if let Some(missing_bin) = extract_missing_binary(&combined_err, cmd_str) {
                let target = format!("tool:{}", missing_bin);
                let lease_downgraded = record_optimistic_miss(
                    storage,
                    &target,
                    "COMMAND_NOT_FOUND",
                    &combined_err,
                );

                let mut cap = CapabilityEngine::new();
                cap.scan_host_paths_only();
                let search_intent = infer_capability_intent(&missing_bin, &err_lower);
                let qres = cap.query(&search_intent);

                let mut actions = Vec::new();
                for alt in qres
                    .all_matching_tools
                    .into_iter()
                    .filter(|t| t.installed && t.tool_name != missing_bin)
                    .take(3)
                {
                    actions.push(format!(
                        "已安装的替代工具 `{}` (路径: {}): `{}` — {}",
                        alt.tool_name,
                        alt.path.as_deref().unwrap_or("PATH"),
                        alt.best_practice_args,
                        alt.description
                    ));
                }
                if actions.is_empty() {
                    actions.push(format!(
                        "可运行 `agent-body fact --fact-type capability {}` 检索宿主已安装同能力工具",
                        search_intent
                    ));
                }

                return Some(FailureRecoveryPrescription {
                    failure_kind: "COMMAND_NOT_FOUND".to_string(),
                    target,
                    root_cause: format!(
                        "乐观调用的命令/二进制 `{}` 在当前 PATH 中未找到，已推荐宿主可用替代工具",
                        missing_bin
                    ),
                    recovery_actions: actions,
                    lease_downgraded,
                    elapsed_us: t0.elapsed().as_micros(),
                });
            }
        }

        // 模式 6~10 (AOPCC 扩展规则): 编辑失配、路径缺失、Git SSH 鉴权、输出截断、超时/取消
        if let Some(rx) = super::diagnoser_rules::diagnose_extended_rules(
            storage,
            tool_name,
            args,
            &err_lower,
            &combined_err,
            t0,
        ) {
            return Some(rx);
        }

        // 动态程序性记忆兜底 (海马体 -> 小脑闭环): 命中未漂移/未过期的历史 Error->Fix 经验
        super::procedural_playbook::lookup_dynamic_playbook(
            storage,
            tool_name,
            args,
            &err_lower,
            &combined_err,
            t0,
        )
    }
}

fn record_optimistic_miss(
    storage: &Storage,
    target: &str,
    failure_kind: &str,
    err_snippet: &str,
) -> bool {
    let preview: String = err_snippet.chars().take(160).collect();
    let rec = ChangeRecord {
        id: None,
        change_type: "optimistic_miss".to_string(),
        target: target.to_string(),
        description: Some(format!("AOPCC 乐观直行碰壁 ({}): {}", failure_kind, preview)),
        details: serde_json::json!({
            "failure_kind": failure_kind,
            "target": target,
        }),
        source: "hook_post".to_string(),
        source_session: None,
        created_at: None,
    };
    storage.record_change(&rec).is_ok()
}

fn build_combined_error_text(args: &Value, error_output: &str) -> String {
    let mut parts = Vec::new();
    if !error_output.trim().is_empty() {
        parts.push(error_output.trim().to_string());
    }
    for key in ["error_output", "error", "stderr"] {
        if let Some(v) = args.get(key).and_then(|v| v.as_str()) {
            if !v.trim().is_empty() {
                parts.push(v.trim().to_string());
            }
        }
    }
    parts.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_concurrency_classifier_distinguishes_client_and_server() {
        let client_psql = ConcurrencyPolicyClassifier::classify(
            "run_command",
            &serde_json::json!({"command": "psql -h 127.0.0.1 -p 5432 -c 'SELECT 1'"}),
        );
        assert_eq!(client_psql.mode, ActionConcurrencyMode::Optimistic);

        let cfg = crate::config::Config::load_effective_or_default();
        let probe_sql = cfg.effective_temp_dir().join("probe.sql");
        let tmp_write = ConcurrencyPolicyClassifier::classify(
            "write_file",
            &serde_json::json!({"path": probe_sql.to_string_lossy()}),
        );
        assert_eq!(tmp_write.mode, ActionConcurrencyMode::Optimistic);

        let work_main = cfg.effective_workspace_base().join("work/app/main.rs");
        let work_write = ConcurrencyPolicyClassifier::classify(
            "write_file",
            &serde_json::json!({"path": work_main.to_string_lossy()}),
        );
        assert_eq!(work_write.mode, ActionConcurrencyMode::CautiousCas);

        let srv_bind = ConcurrencyPolicyClassifier::classify(
            "run_command",
            &serde_json::json!({"command": "uvicorn main:app --port 8000"}),
        );
        assert_eq!(srv_bind.mode, ActionConcurrencyMode::PessimisticLock);

        let critical = ConcurrencyPolicyClassifier::classify(
            "edit_file",
            &serde_json::json!({"path": "/etc/sudoers"}),
        );
        assert_eq!(critical.mode, ActionConcurrencyMode::PessimisticLock);
    }

    #[test]
    fn test_diagnoser_handles_connrefused_auth_cmd_and_eaddrinuse() {
        let storage = Storage::open_in_memory().expect("in-memory");

        // 1. ECONNREFUSED 诊断并写回 optimistic_miss 降级标记
        let rx_conn = OptimisticFailureDiagnoser::diagnose(
            &storage,
            "run_command",
            &serde_json::json!({"command": "psql -h 127.0.0.1 -p 59999 -c 'select 1'"}),
            "psql: error: connection to server at \"127.0.0.1\", port 59999 failed: Connection refused",
        )
        .expect("应返回 ECONNREFUSED 自愈处方");
        assert_eq!(rx_conn.failure_kind, "CONNECTION_REFUSED");
        assert_eq!(rx_conn.target, "port:59999");
        assert!(rx_conn.lease_downgraded);
        assert!(!rx_conn.recovery_actions.is_empty());

        // 2. 免密假设失败诊断
        let rx_auth = OptimisticFailureDiagnoser::diagnose(
            &storage,
            "run_command",
            &serde_json::json!({"command": "psql -h 127.0.0.1 -p 5432"}),
            "psql: error: FATAL: password authentication failed for user \"root\"",
        )
        .expect("应返回 AUTH_ASSUMPTION_FAILED 自愈处方");
        assert_eq!(rx_auth.failure_kind, "AUTH_ASSUMPTION_FAILED");
        assert!(rx_auth
            .recovery_actions
            .iter()
            .any(|a| a.contains("sudo -u postgres")));

        // 3. 命令缺失诊断
        let rx_cmd = OptimisticFailureDiagnoser::diagnose(
            &storage,
            "run_command",
            &serde_json::json!({"command": "wkhtmltopdf a.html a.pdf"}),
            "bash: wkhtmltopdf: command not found",
        )
        .expect("应返回 COMMAND_NOT_FOUND 自愈处方");
        assert_eq!(rx_cmd.failure_kind, "COMMAND_NOT_FOUND");
        assert_eq!(rx_cmd.target, "tool:wkhtmltopdf");
        assert!(!rx_cmd.recovery_actions.is_empty());

        // 4. EADDRINUSE 诊断（借用实时在听端口验证推荐空闲端口）
        let rx_port = OptimisticFailureDiagnoser::diagnose(
            &storage,
            "run_command",
            &serde_json::json!({"command": "python3 -m http.server 8080"}),
            "OSError: [Errno 98] Address already in use (port 8080)",
        )
        .expect("应返回 PORT_ADDR_IN_USE 自愈处方");
        assert_eq!(rx_port.failure_kind, "PORT_ADDR_IN_USE");
        assert_eq!(rx_port.target, "port:8080");
    }

    #[test]
    fn test_extract_missing_binary_handles_zsh_sh_and_bash_formats() {
        assert_eq!(
            extract_missing_binary("zsh:1: command not found: gh", "gh run list"),
            Some("gh".to_string())
        );
        assert_eq!(
            extract_missing_binary("zsh: command not found: rg", "rg foo src/"),
            Some("rg".to_string())
        );
        assert_eq!(
            extract_missing_binary("bash: wkhtmltopdf: command not found", "wkhtmltopdf a b"),
            Some("wkhtmltopdf".to_string())
        );
        assert_eq!(
            extract_missing_binary("sh: 1: jq: not found", "jq . foo.json"),
            Some("jq".to_string())
        );
        assert_eq!(
            extract_missing_binary(
                "bash: line 3: /usr/local/bin/foo: command not found",
                "/usr/local/bin/foo --bar"
            ),
            Some("foo".to_string())
        );
    }

    #[test]
    fn test_infer_capability_intent_avoids_substring_false_positives() {
        assert_eq!(infer_capability_intent("cargo", "bash: cargo: command not found"), "cargo");
        assert_eq!(infer_capability_intent("target", "target: command not found"), "target");
        assert_eq!(infer_capability_intent("rg", "zsh: command not found: rg"), "search");
        assert_eq!(infer_capability_intent("ag", "ag: command not found"), "search");
    }

    #[test]
    fn test_extract_port_hint_handles_positional_and_unknown_ports() {
        assert_eq!(
            extract_port_hint(
                &serde_json::json!({"CommandLine": "python3 -m http.server 8756"}),
                "OSError: [Errno 98] Address already in use",
                "python3 -m http.server 8756"
            ),
            Some(8756)
        );
        assert_eq!(
            extract_port_hint(
                &serde_json::json!({"command": "serve"}),
                "Address already in use",
                "serve"
            ),
            None
        );
        assert_eq!(
            extract_port_hint(
                &serde_json::json!({"command": "python3 test.py"}),
                "offset:6144 time 12:34:56 Connection refused",
                "python3 test.py"
            ),
            None
        );
        assert_eq!(
            extract_port_hint(
                &serde_json::json!({"command": "curl http://127.0.0.1:11434/api/tags"}),
                "Connection refused",
                "curl http://127.0.0.1:11434/api/tags"
            ),
            Some(11434)
        );
        assert_eq!(
            extract_port_hint(
                &serde_json::json!({"command": "psql -h 10.0.0.5"}),
                "connect to 10.0.0.5:5432 failed: Connection refused",
                "psql -h 10.0.0.5"
            ),
            Some(5432)
        );
    }

    #[test]
    fn test_diagnoser_avoids_false_python3_missing_and_handles_edit_mismatch() {
        let storage = Storage::open_in_memory().expect("in-memory");

        let py_file_err = OptimisticFailureDiagnoser::diagnose(
            &storage,
            "run_command",
            &serde_json::json!({"command": "python3 -c \"open('foo.txt')\""}),
            "FileNotFoundError: [Errno 2] No such file or directory: 'foo.txt'",
        )
        .expect("should diagnose PATH_NOT_FOUND instead of COMMAND_NOT_FOUND");
        assert_eq!(py_file_err.failure_kind, "PATH_NOT_FOUND");
        assert_eq!(py_file_err.target, "path:foo.txt");

        let py_stdout_kw = OptimisticFailureDiagnoser::diagnose(
            &storage,
            "run_command",
            &serde_json::json!({"command": "python3 scripts/query.py"}),
            "result row: command not found",
        );
        assert!(py_stdout_kw.is_none(), "expected None, got {:?}", py_stdout_kw);

        let tmp = tempfile::NamedTempFile::new().expect("tempfile");
        std::fs::write(tmp.path(), "line1\nline2\nline3\n").expect("write");
        let rx_miss = OptimisticFailureDiagnoser::diagnose(
            &storage,
            "edit_file",
            &serde_json::json!({"Path": tmp.path().to_string_lossy()}),
            "target content not found in file",
        )
        .expect("should return EDIT_TARGET_MISMATCH");
        assert_eq!(rx_miss.failure_kind, "EDIT_TARGET_MISMATCH");
        assert!(!rx_miss.lease_downgraded);
        assert!(rx_miss.root_cause.contains("3 行"), "{}", rx_miss.root_cause);
        assert!(rx_miss.root_cause.contains("18 字节"), "{}", rx_miss.root_cause);
        assert!(rx_miss
            .recovery_actions
            .iter()
            .any(|a| a.contains("18 字节") && a.contains("3 行")));
        assert!(rx_miss
            .recovery_actions
            .iter()
            .any(|a| a.contains("ReadLedger")));

        let rx_overlap = OptimisticFailureDiagnoser::diagnose(
            &storage,
            "edit_file",
            &serde_json::json!({"Path": tmp.path().to_string_lossy()}),
            "edit 2 is inside edit 1 (overlapping targets)",
        )
        .expect("should return EDIT_TARGET_MISMATCH for overlap");
        assert_eq!(rx_overlap.failure_kind, "EDIT_TARGET_MISMATCH");
        assert!(rx_overlap
            .recovery_actions
            .iter()
            .any(|a| a.contains("重叠")));
    }

    #[test]
    fn test_diagnoser_extended_rules_and_honest_none() {
        let storage = Storage::open_in_memory().expect("in-memory");

        // 1. EDIT_TARGET_MISMATCH: exact phrase on arbitrary tool + multiple occurrences
        let tmp = tempfile::NamedTempFile::new().expect("tempfile");
        std::fs::write(tmp.path(), "alpha\nbeta\ngamma\ndelta").expect("write");
        let rx_edit = OptimisticFailureDiagnoser::diagnose(
            &storage,
            "custom_patch",
            &serde_json::json!({"file_path": tmp.path().to_string_lossy()}),
            "multiple occurrences found, aborting edit",
        )
        .expect("expected EDIT_TARGET_MISMATCH");
        assert_eq!(rx_edit.failure_kind, "EDIT_TARGET_MISMATCH");
        assert!(rx_edit
            .recovery_actions
            .iter()
            .any(|a| a.contains("22 字节") && a.contains("4 行")));
        assert!(rx_edit
            .recovery_actions
            .iter()
            .any(|a| a.contains("rg -n") && a.contains("StartLine")));

        // 2. PATH_NOT_FOUND: recall real active asset from Storage
        let dir = tempfile::TempDir::new().expect("tempdir");
        let real_file = dir.path().join("deploy_notes_v2.md");
        std::fs::write(&real_file, "hello").expect("write real file");
        let real_path_str = real_file.to_string_lossy().to_string();
        storage
            .upsert_asset(&crate::storage::models::AssetRecord {
                id: "asset-test-deploy-notes".to_string(),
                path: real_path_str.clone(),
                asset_type: "document".to_string(),
                owner: "user".to_string(),
                security_level: "internal".to_string(),
                scan_tier: "shallow".to_string(),
                description: Some("deploy notes".to_string()),
                desc_kv: serde_json::json!({}),
                usage: None,
                size_bytes: Some(5),
                file_count: Some(1),
                tags: vec!["deploy".to_string()],
                status: "active".to_string(),
            })
            .expect("upsert asset");
        let rx_path = OptimisticFailureDiagnoser::diagnose(
            &storage,
            "read_file",
            &serde_json::json!({"Path": "/nonexistent/old/deploy_notes_v2.md"}),
            "ENOENT: no such file or directory",
        )
        .expect("expected PATH_NOT_FOUND");
        assert_eq!(rx_path.failure_kind, "PATH_NOT_FOUND");
        assert!(
            rx_path.recovery_actions.iter().any(|a| a.contains(&real_path_str)),
            "expected recalled real asset path in {:?}",
            rx_path.recovery_actions
        );

        // 3. GIT_SSH_AUTH_FAILED
        let rx_git = OptimisticFailureDiagnoser::diagnose(
            &storage,
            "run_command",
            &serde_json::json!({"command": "git push origin main"}),
            "git@github.com: Permission denied (publickey).\nfatal: Could not read from remote repository.",
        )
        .expect("expected GIT_SSH_AUTH_FAILED");
        assert_eq!(rx_git.failure_kind, "GIT_SSH_AUTH_FAILED");
        assert!(rx_git.recovery_actions.iter().any(|a| a.contains("ssh-add -l")));
        assert!(rx_git.recovery_actions.iter().any(|a| a.contains("git remote -v")));

        // 4. OUTPUT_TRUNCATED
        let rx_trunc = OptimisticFailureDiagnoser::diagnose(
            &storage,
            "run_command",
            &serde_json::json!({"command": "cargo test"}),
            "warning: output was truncated due to being too long",
        )
        .expect("expected OUTPUT_TRUNCATED");
        assert_eq!(rx_trunc.failure_kind, "OUTPUT_TRUNCATED");
        assert!(rx_trunc
            .recovery_actions
            .iter()
            .any(|a| a.contains("agent-body distill --kind build_test --max-lines 120")));
        assert!(rx_trunc
            .recovery_actions
            .iter()
            .any(|a| a.contains("tail -n 80")));

        // 5. COMMAND_CANCELED_OR_TIMEOUT
        let rx_timeout = OptimisticFailureDiagnoser::diagnose(
            &storage,
            "run_command",
            &serde_json::json!({"command": "cargo test --all"}),
            "command failed: context deadline exceeded",
        )
        .expect("expected COMMAND_CANCELED_OR_TIMEOUT");
        assert_eq!(rx_timeout.failure_kind, "COMMAND_CANCELED_OR_TIMEOUT");
        assert!(rx_timeout
            .recovery_actions
            .iter()
            .any(|a| a.contains("缩小测试或扫描范围")));

        // 6. Honest negative cases: compile error & test assertion failure must return None
        let rust_compile_err = OptimisticFailureDiagnoser::diagnose(
            &storage,
            "run_command",
            &serde_json::json!({"command": "cargo check"}),
            "error[E0425]: cannot find value `foo` in this scope\n --> src/main.rs:12:5",
        );
        assert!(rust_compile_err.is_none(), "compile error must return None: {:?}", rust_compile_err);

        let test_assert_err = OptimisticFailureDiagnoser::diagnose(
            &storage,
            "run_command",
            &serde_json::json!({"command": "cargo test"}),
            "thread 'tests::calc' panicked at 'assertion `left == right` failed\n  left: 2\n right: 3'",
        );
        assert!(test_assert_err.is_none(), "test assertion must return None: {:?}", test_assert_err);
    }

    #[test]
    fn wave20_connection_refused_skips_test_runner_logs() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let rx = OptimisticFailureDiagnoser::diagnose(
            &storage,
            "run_command",
            &serde_json::json!({"CommandLine": "make quality-gate"}),
            "test mock_net ... Connection refused on port 5432",
        );
        assert!(rx.is_none(), "test runner log must not trigger CONNECTION_REFUSED: {:?}", rx);
    }
}
