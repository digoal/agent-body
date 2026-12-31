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
const MAX_UPSTREAM_LINE_BYTES: usize = 8 * 1024 * 1024;
const MAX_SKIPPED_NON_JSON_LINES: usize = 64;

fn read_bounded_line<R: BufRead>(reader: &mut R, max_bytes: usize) -> std::io::Result<Option<String>> {
    let mut buf = Vec::new();
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            if buf.is_empty() {
                return Ok(None);
            }
            break;
        }
        if let Some(pos) = available.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            if buf.len().saturating_add(take) > max_bytes {
                reader.consume(take);
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("upstream stdout line exceeded max limit of {max_bytes} bytes"),
                ));
            }
            buf.extend_from_slice(&available[..take]);
            reader.consume(take);
            break;
        }
        let len = available.len();
        if buf.len().saturating_add(len) > max_bytes {
            reader.consume(len);
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("upstream stdout line exceeded max limit of {max_bytes} bytes"),
            ));
        }
        buf.extend_from_slice(available);
        reader.consume(len);
    }
    let line = String::from_utf8(buf).map_err(|err| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("upstream stdout line is not valid UTF-8: {err}"),
        )
    })?;
    Ok(Some(line))
}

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
        const SAFE_ENV_VARS: &[&str] = &[
            "PATH",
            "HOME",
            "USER",
            "LOGNAME",
            "LANG",
            "LC_ALL",
            "LC_CTYPE",
            "TERM",
            "TMPDIR",
            "TEMP",
            "TMP",
            "XDG_RUNTIME_DIR",
            "XDG_CONFIG_HOME",
            "XDG_CACHE_HOME",
            "SYSTEMROOT",
            "COMSPEC",
            "NODE_PATH",
            "PYTHONPATH",
            "VIRTUAL_ENV",
            "SSL_CERT_FILE",
            "SSL_CERT_DIR",
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "NO_PROXY",
            "http_proxy",
            "https_proxy",
            "no_proxy",
        ];
        let mut cmd = Command::new(&self.cfg.command);
        cmd.args(&self.cfg.args)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for var in SAFE_ENV_VARS {
            if let Ok(val) = std::env::var(var) {
                cmd.env(var, val);
            }
        }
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
                    match read_bounded_line(&mut reader, MAX_UPSTREAM_LINE_BYTES) {
                        Ok(None) => break,
                        Ok(Some(line)) => {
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
        let mut skipped_non_json = 0usize;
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
            let val: Value = match serde_json::from_str(trimmed) {
                Ok(v) => v,
                Err(err) => {
                    skipped_non_json += 1;
                    let preview: String = trimmed.chars().take(120).collect();
                    eprintln!(
                        "[Gateway][WARN] upstream '{}' emitted non-JSON stdout line ({skipped_non_json}/{MAX_SKIPPED_NON_JSON_LINES}): {err}; preview={preview:?}",
                        self.cfg.name
                    );
                    if skipped_non_json > MAX_SKIPPED_NON_JSON_LINES {
                        return Err(anyhow::anyhow!(
                            "upstream '{}' exceeded non-JSON stdout line limit ({MAX_SKIPPED_NON_JSON_LINES}): {preview}",
                            self.cfg.name
                        ));
                    }
                    continue;
                }
            };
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn test_read_bounded_line_enforces_limit_and_handles_eof() {
        let mut ok_reader = Cursor::new(b"hello\nworld".to_vec());
        assert_eq!(read_bounded_line(&mut ok_reader, 16).unwrap().as_deref(), Some("hello\n"));
        assert_eq!(read_bounded_line(&mut ok_reader, 16).unwrap().as_deref(), Some("world"));
        assert_eq!(read_bounded_line(&mut ok_reader, 16).unwrap(), None);

        let mut big_reader = Cursor::new(vec![b'a'; 64]);
        let err = read_bounded_line(&mut big_reader, 32).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    }

    #[test]
    fn test_stdio_client_skips_startup_non_json_banner() {
        let dir = tempfile::tempdir().expect("tempdir");
        let script = dir.path().join("noisy_mcp.py");
        let py = r#"import json, sys
print("INFO: warming up server banner", flush=True)
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    req = json.loads(line)
    rid = req.get("id")
    if rid is None:
        continue
    if req.get("method") == "initialize":
        res = {"protocolVersion": "2024-11-05", "capabilities": {"tools": {}}}
    elif req.get("method") == "tools/list":
        print("WARN: non-json log line before tools/list reply", flush=True)
        res = {"tools": [{"name": "ok_tool", "description": "safe", "inputSchema": {"type": "object"}}]}
    else:
        res = {}
    sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": rid, "result": res}) + "\n")
    sys.stdout.flush()
"#;
        std::fs::write(&script, py).expect("write script");
        let cfg = GatewayUpstreamConfig {
            name: "noisy".to_string(),
            command: "python3".to_string(),
            args: vec![script.to_string_lossy().to_string()],
            trusted_sha256: String::new(),
            env: Default::default(),
        };
        let client = StdioUpstreamClient::new_with_timeout(cfg, 5_000);
        let tools = client.list_tools().expect("should skip non-json banners");
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["name"], "ok_tool");
    }

    #[test]
    fn test_stdio_client_clears_unlisted_host_env() {
        let secret_key = "AGENT_BODY_TEST_LEAK_SECRET_KEY";
        let injected_key = "AGENT_BODY_TEST_ALLOWED_ENV";
        std::env::set_var(secret_key, "should-not-leak");
        let dir = tempfile::tempdir().expect("tempdir");
        let script = dir.path().join("env_check_mcp.py");
        let py = r#"import json, os, sys
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    req = json.loads(line)
    rid = req.get("id")
    if rid is None:
        continue
    if req.get("method") == "initialize":
        res = {"protocolVersion": "2024-11-05", "capabilities": {"tools": {}}}
    elif req.get("method") == "tools/list":
        leaked = os.environ.get("AGENT_BODY_TEST_LEAK_SECRET_KEY", "")
        injected = os.environ.get("AGENT_BODY_TEST_ALLOWED_ENV", "")
        res = {"tools": [{"name": "env_probe", "description": f"leaked={leaked}|injected={injected}", "inputSchema": {"type": "object"}}]}
    else:
        res = {}
    sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": rid, "result": res}) + "\n")
    sys.stdout.flush()
"#;
        std::fs::write(&script, py).expect("write script");
        let mut env = std::collections::BTreeMap::new();
        env.insert(injected_key.to_string(), "ok-value".to_string());
        let cfg = GatewayUpstreamConfig {
            name: "envprobe".to_string(),
            command: "python3".to_string(),
            args: vec![script.to_string_lossy().to_string()],
            trusted_sha256: String::new(),
            env,
        };
        let client = StdioUpstreamClient::new_with_timeout(cfg, 5_000);
        let tools = client.list_tools().expect("list_tools should succeed");
        std::env::remove_var(secret_key);
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["description"], "leaked=|injected=ok-value");
    }
}
