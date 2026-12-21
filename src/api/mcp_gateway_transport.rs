//! 上游 MCP 传输抽象与带超时的持久化 stdio 子进程客户端（从 `mcp_gateway.rs` 拆分）。
//!
//! 职责：
//! - 严格执行 `gateway.timeout_ms`（后台 reader 线程 + 有界 `sync_channel` + `recv_timeout`）；
//! - 在超时、EOF、写管道破裂或 JSON-RPC 错误后的连接失效时立即 `kill`/`wait` 回收子进程并重置状态；
//! - 下次调用时自动重新拉起并完成 `initialize` 握手，防止上游挂起或崩溃拖死整个 Gateway。

use std::io::{BufRead, BufReader as StdBufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

use crate::config::GatewayUpstreamConfig;

const DEFAULT_TIMEOUT_MS: u64 = 15_000;
const MIN_TIMEOUT_MS: u64 = 100;
const STDOUT_CHANNEL_BOUND: usize = 64;

/// 上游 MCP 传输抽象（支持真实 stdio 子进程与内存回环测试/基准实现）
pub trait UpstreamTransport: Send + Sync {
    fn list_tools(&self) -> Result<Vec<Value>>;
    fn call_tool(&self, tool_name: &str, arguments: Value) -> Result<Value>;
}

struct StdioProcessState {
    child: Child,
    stdin: ChildStdin,
    stdout_rx: Receiver<std::io::Result<String>>,
    initialized: bool,
}

impl Drop for StdioProcessState {
    fn drop(&mut self) {
        if let Err(err) = self.child.kill() {
            if err.kind() != std::io::ErrorKind::InvalidInput {
                eprintln!("[Gateway][WARN] failed to terminate upstream child: {err}");
            }
        }
        if let Err(err) = self.child.wait() {
            eprintln!("[Gateway][WARN] failed to reap upstream child: {err}");
        }
    }
}

/// 基于单行 JSON-RPC 2.0 stdio 的持久化上游 MCP 子进程客户端（带超时与崩溃自动重启）
pub struct StdioUpstreamClient {
    cfg: GatewayUpstreamConfig,
    timeout: Duration,
    state: Mutex<Option<StdioProcessState>>,
    next_id: AtomicU64,
}

impl StdioUpstreamClient {
    pub fn new(cfg: GatewayUpstreamConfig) -> Self {
        Self::new_with_timeout(cfg, DEFAULT_TIMEOUT_MS)
    }

    pub fn new_with_timeout(cfg: GatewayUpstreamConfig, timeout_ms: u64) -> Self {
        let clamped_ms = timeout_ms.max(MIN_TIMEOUT_MS);
        Self {
            cfg,
            timeout: Duration::from_millis(clamped_ms),
            state: Mutex::new(None),
            next_id: AtomicU64::new(1),
        }
    }

    fn spawn_process(&self) -> Result<StdioProcessState> {
        let mut cmd = Command::new(&self.cfg.command);
        cmd.args(&self.cfg.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for (k, v) in &self.cfg.env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().with_context(|| {
            format!(
                "failed to spawn upstream MCP '{}' ({})",
                self.cfg.name, self.cfg.command
            )
        })?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| anyhow::anyhow!("upstream '{}' missing stdin pipe", self.cfg.name))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow::anyhow!("upstream '{}' missing stdout pipe", self.cfg.name))?;

        let (tx, rx) = mpsc::sync_channel::<std::io::Result<String>>(STDOUT_CHANNEL_BOUND);
        let upstream_name = self.cfg.name.clone();
        thread::Builder::new()
            .name(format!("gw-stdout-{upstream_name}"))
            .spawn(move || {
                let mut reader = StdBufReader::new(stdout);
                loop {
                    let mut line = String::new();
                    match reader.read_line(&mut line) {
                        Ok(0) => break,
                        Ok(_) => {
                            if tx.send(Ok(line)).is_err() {
                                break;
                            }
                        }
                        Err(err) => {
                            let _send_res = tx.send(Err(err));
                            break;
                        }
                    }
                }
            })
            .with_context(|| format!("failed to spawn stdout reader for upstream '{}'", self.cfg.name))?;

        Ok(StdioProcessState {
            child,
            stdin,
            stdout_rx: rx,
            initialized: false,
        })
    }

    fn send_json_rpc_locked(
        &self,
        proc_state: &mut StdioProcessState,
        id: u64,
        method: &str,
        params: Value,
    ) -> Result<(Value, bool)> {
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let line = serde_json::to_string(&req)?;
        if let Err(err) = proc_state
            .stdin
            .write_all(line.as_bytes())
            .and_then(|()| proc_state.stdin.write_all(b"\n"))
            .and_then(|()| proc_state.stdin.flush())
        {
            return Err(anyhow::anyhow!(
                "upstream '{}' stdin write failed during '{method}': {err}",
                self.cfg.name
            ));
        }

        let deadline = Instant::now() + self.timeout;
        loop {
            let now = Instant::now();
            if now >= deadline {
                return Err(anyhow::anyhow!(
                    "upstream '{}' RPC '{method}' timed out after {}ms",
                    self.cfg.name,
                    self.timeout.as_millis()
                ));
            }
            let remaining = deadline.saturating_duration_since(now);
            let resp_line = match proc_state.stdout_rx.recv_timeout(remaining) {
                Ok(Ok(l)) => l,
                Ok(Err(err)) => {
                    return Err(anyhow::anyhow!(
                        "upstream '{}' stdout read failed during '{method}': {err}",
                        self.cfg.name
                    ));
                }
                Err(RecvTimeoutError::Timeout) => {
                    return Err(anyhow::anyhow!(
                        "upstream '{}' RPC '{method}' timed out after {}ms",
                        self.cfg.name,
                        self.timeout.as_millis()
                    ));
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(anyhow::anyhow!(
                        "upstream MCP '{}' closed stdout unexpectedly while waiting for '{method}'",
                        self.cfg.name
                    ));
                }
            };
            let trimmed = resp_line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let val: Value = serde_json::from_str(trimmed)
                .with_context(|| format!("invalid JSON-RPC response from upstream: {trimmed}"))?;
            if val.get("id").and_then(|v| v.as_u64()) != Some(id) {
                continue;
            }
            if let Some(err) = val.get("error").filter(|v| !v.is_null()) {
                // JSON-RPC 业务错误不代表传输损坏，保留子进程复用
                return Ok((err.clone(), true));
            }
            return Ok((val.get("result").cloned().unwrap_or_else(|| json!({})), false));
        }
    }

    fn execute_rpc(&self, method: &str, params: Value) -> Result<Value> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            *guard = Some(self.spawn_process()?);
        }

        // 若进程尚未完成握手，先发 initialize + notifications/initialized
        let needs_init = guard.as_ref().map(|p| !p.initialized).unwrap_or(false);
        if needs_init {
            let init_id = self.next_id.fetch_add(1, Ordering::Relaxed);
            let init_res = match guard.as_mut() {
                Some(proc_state) => self.send_json_rpc_locked(
                    proc_state,
                    init_id,
                    "initialize",
                    json!({
                        "protocolVersion": "2024-11-05",
                        "capabilities": {},
                        "clientInfo": {
                            "name": "agent-body-gateway",
                            "version": env!("CARGO_PKG_VERSION"),
                        }
                    }),
                ),
                None => bail!("upstream '{}' failed to initialize", self.cfg.name),
            };
            match init_res {
                Ok((_, true)) => {
                    *guard = None;
                    bail!("upstream '{}' returned JSON-RPC error during initialize", self.cfg.name);
                }
                Ok((_, false)) => {}
                Err(err) => {
                    *guard = None;
                    return Err(err);
                }
            }

            let notif = json!({
                "jsonrpc": "2.0",
                "method": "notifications/initialized",
            });
            let notif_line = serde_json::to_string(&notif)?;
            let notif_res = match guard.as_mut() {
                Some(proc_state) => proc_state
                    .stdin
                    .write_all(notif_line.as_bytes())
                    .and_then(|()| proc_state.stdin.write_all(b"\n"))
                    .and_then(|()| proc_state.stdin.flush())
                    .map(|()| {
                        proc_state.initialized = true;
                    }),
                None => bail!("upstream '{}' disappeared during initialize", self.cfg.name),
            };
            if let Err(err) = notif_res {
                *guard = None;
                return Err(err).with_context(|| {
                    format!("upstream '{}' failed to send initialized notification", self.cfg.name)
                });
            }
        }

        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let call_res = match guard.as_mut() {
            Some(proc_state) => self.send_json_rpc_locked(proc_state, id, method, params),
            None => bail!("upstream '{}' unavailable", self.cfg.name),
        };
        match call_res {
            Ok((val, false)) => Ok(val),
            Ok((err_val, true)) => {
                bail!("upstream MCP error for '{method}': {err_val}");
            }
            Err(err) => {
                // 超时 / EOF / 写失败 / 非法 JSON 帧均主动回收子进程，下次调用自动重启
                *guard = None;
                Err(err)
            }
        }
    }
}

impl UpstreamTransport for StdioUpstreamClient {
    fn list_tools(&self) -> Result<Vec<Value>> {
        let result = self.execute_rpc("tools/list", json!({}))?;
        Ok(result
            .get("tools")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default())
    }

    fn call_tool(&self, tool_name: &str, arguments: Value) -> Result<Value> {
        self.execute_rpc(
            "tools/call",
            json!({
                "name": tool_name,
                "arguments": arguments,
            }),
        )
    }
}
