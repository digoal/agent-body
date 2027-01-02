use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use crate::config::Config;
use crate::scanner::redactor::SecretRedactor;
use crate::storage::Storage;
use crate::storage::models::ExternalServiceRecord;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceHealthReport {
    pub service_name: String,
    pub endpoint: String,
    pub status: String,
    pub auth_env_var: Option<String>,
    pub auth_env_ready: bool,
    pub latency_ms: u64,
    pub detail: String,
}

/// 外部可用服务通讯录管理器（类似 Agent 的“外部联系人名单”，严禁存储明文密钥）
pub struct ExternalContactsManager {
    storage: Storage,
}

/// 脱敏 PostgreSQL 连接串中的密码字段（URI 支持密码含 `@` 及 `?password=` 参数，libpq 支持带引号值）
pub fn sanitize_pg_endpoint(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(scheme_idx) = trimmed.find("://") {
        let after_scheme = &trimmed[scheme_idx + 3..];
        let auth_end = after_scheme
            .find(['/', '?', '#'])
            .unwrap_or(after_scheme.len());
        let authority = &after_scheme[..auth_end];
        let rest = &after_scheme[auth_end..];
        let sanitized_auth = if let Some(at_idx) = authority.rfind('@') {
            let userinfo = &authority[..at_idx];
            let host = &authority[at_idx + 1..];
            if let Some((user, _)) = userinfo.split_once(':') {
                format!("{user}:***@{host}")
            } else {
                format!("***@{host}")
            }
        } else {
            authority.to_string()
        };
        let sanitized_rest = if let Some(q_idx) = rest.find('?') {
            let path = &rest[..q_idx];
            let q_and_frag = &rest[q_idx + 1..];
            let (query, frag) = match q_and_frag.find('#') {
                Some(f_idx) => (&q_and_frag[..f_idx], &q_and_frag[f_idx..]),
                None => (q_and_frag, ""),
            };
            let masked_q: Vec<String> = query
                .split('&')
                .filter(|pair| !pair.is_empty())
                .filter(|pair| {
                    pair.split_once('=')
                        .map(|(k, _)| !k.eq_ignore_ascii_case("password"))
                        .unwrap_or(true)
                })
                .map(|pair| pair.to_string())
                .collect();
            if masked_q.is_empty() {
                format!("{path}{frag}")
            } else {
                format!("{path}?{}{frag}", masked_q.join("&"))
            }
        } else {
            rest.to_string()
        };
        return format!("{}://{sanitized_auth}{sanitized_rest}", &trimmed[..scheme_idx]);
    }
    // libpq key=value 解析：支持单/双引号及转义字符
    let chars: Vec<char> = trimmed.chars().collect();
    let mut parts = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        let start = i;
        while i < chars.len() && chars[i] != '=' && !chars[i].is_whitespace() {
            i += 1;
        }
        let key: String = chars[start..i].iter().collect();
        if i < chars.len() && chars[i] == '=' {
            i += 1;
            let val_start = i;
            if i < chars.len() && (chars[i] == '\'' || chars[i] == '"') {
                let quote = chars[i];
                i += 1;
                while i < chars.len() {
                    if chars[i] == '\\' && i + 1 < chars.len() {
                        i += 2;
                        continue;
                    }
                    if chars[i] == quote {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
            } else {
                while i < chars.len() && !chars[i].is_whitespace() {
                    i += 1;
                }
            }
            if !key.eq_ignore_ascii_case("password") {
                let raw_val: String = chars[val_start..i].iter().collect();
                parts.push(format!("{key}={raw_val}"));
            }
        } else {
            parts.push(key);
        }
    }
    parts.join(" ")
}

impl ExternalContactsManager {
    pub fn new(storage: Storage) -> Self {
        Self { storage }
    }

    /// 校验字段中是否包含疑似硬编码明文凭证（基于统一 SecretRedactor，绝不充当 Vault 存明文密钥）
    pub fn validate_no_secret_leak(text: &str) -> Result<()> {
        let norm = text.replace("\r\n", "\n");
        let redacted = SecretRedactor::redact_preserving_newlines(&norm);
        if redacted != norm {
            anyhow::bail!(
                "安全拦截：检测到疑似明文凭据！external_services 仅允许通过 auth_env_var 引用环境变量名，严禁存储明文密钥。"
            );
        }
        let lower = text.to_lowercase();
        if lower.contains("aiza") {
            anyhow::bail!(
                "安全拦截：检测到疑似 Google API 密钥前缀！external_services 仅允许通过 auth_env_var 引用环境变量名，严禁存储明文密钥。"
            );
        }
        if lower.contains("password=") && !lower.contains("${") {
            anyhow::bail!("安全拦截：检测到明文 password= 参数，请改用环境变量引用。");
        }
        Ok(())
    }

    /// 校验外部服务名片全部字段（含 auth_env_var 仅允许环境变量名引用）
    pub fn validate_record(rec: &ExternalServiceRecord) -> Result<()> {
        for (field, val) in [
            ("service_name", rec.service_name.as_str()),
            ("category", rec.category.as_str()),
            ("endpoint", rec.endpoint.as_str()),
            ("protocol", rec.protocol.as_str()),
            ("capabilities", rec.capabilities.as_str()),
            ("auth_type", rec.auth_type.as_str()),
        ] {
            if let Err(err) = Self::validate_no_secret_leak(val) {
                anyhow::bail!("字段 '{}' 触发{}", field, err);
            }
        }
        if let Some(ref env_var) = rec.auth_env_var {
            Self::validate_no_secret_leak(env_var).map_err(|_| {
                anyhow::anyhow!(
                    "安全拦截：auth_env_var 仅允许环境变量名引用，严禁填入明文凭据。"
                )
            })?;
            let trimmed = env_var.trim();
            let valid_env_name = trimmed.is_empty()
                || (trimmed
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_')
                    && trimmed
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_'));
            if !valid_env_name {
                anyhow::bail!(
                    "安全拦截：auth_env_var 仅允许合法环境变量名引用（如 OPENAI_API_KEY），严禁填入明文凭据或复杂表达式。"
                );
            }
        }
        if let Some(ref hp) = rec.health_endpoint {
            if let Err(err) = Self::validate_no_secret_leak(hp) {
                anyhow::bail!("字段 'health_endpoint' 触发{}", err);
            }
        }
        if let Some(ref ex) = rec.usage_example {
            if let Err(err) = Self::validate_no_secret_leak(ex) {
                anyhow::bail!("字段 'usage_example' 触发{}", err);
            }
        }
        Ok(())
    }

    /// 登记或更新一条外部服务名片
    pub fn register_service(&self, rec: &ExternalServiceRecord) -> Result<()> {
        Self::validate_record(rec)?;
        self.storage.upsert_external_service(rec)
    }

    /// 从当前 Config 冷启动自动推导宿主机关联的外部服务（如 Ollama / PostgreSQL）
    pub fn bootstrap_from_config(&self, cfg: &Config) -> Result<usize> {
        let mut added = 0usize;

        // 1. Ollama 嵌入服务
        let ollama_url = cfg.embedding.ollama_url.trim_end_matches('/').to_string();
        let ollama = ExternalServiceRecord {
            id: "svc:ollama".to_string(),
            service_name: "ollama-embedding".to_string(),
            category: "embedding".to_string(),
            endpoint: ollama_url.clone(),
            protocol: "http".to_string(),
            capabilities: format!("本地文本向量嵌入与大模型推理 (模型: {})", cfg.embedding.model),
            auth_type: "none".to_string(),
            auth_env_var: None,
            health_endpoint: Some(format!("{}/api/tags", ollama_url)),
            usage_example: Some(format!("curl -s {}/api/tags", ollama_url)),
            status: "unknown".to_string(),
            last_checked_at: None,
        };
        self.register_service(&ollama)?;
        added += 1;

        // 2. 若配置了 PostgreSQL URL，则脱敏凭证后登记
        if let Some(ref pg_url) = cfg.storage.pg_url {
            let sanitized_endpoint = Self::sanitize_pg_endpoint(pg_url);
            let pg = ExternalServiceRecord {
                id: "svc:postgres".to_string(),
                service_name: "postgres-shared-store".to_string(),
                category: "database".to_string(),
                endpoint: sanitized_endpoint,
                protocol: "postgres".to_string(),
                capabilities: "PostgreSQL + pgvector 向量与关系共享存储、Advisory Lock 分布式锁".to_string(),
                auth_type: "env".to_string(),
                auth_env_var: Some("AGENT_BODY_PG_URL".to_string()),
                health_endpoint: None,
                usage_example: Some("psql \"$AGENT_BODY_PG_URL\" -c 'SELECT version();'".to_string()),
                status: "unknown".to_string(),
                last_checked_at: None,
            };
            self.register_service(&pg)?;
            added += 1;
        }

        Ok(added)
    }

    /// 脱敏 PostgreSQL 连接串中的密码字段
    pub fn sanitize_pg_endpoint(raw: &str) -> String {
        sanitize_pg_endpoint(raw)
    }

    /// 检查所需鉴权环境变量是否已在当前进程环境就绪（不读取具体值）
    pub fn is_auth_env_ready(auth_env_var: Option<&str>) -> bool {
        match auth_env_var {
            None | Some("") => true,
            Some(var_name) => std::env::var_os(var_name).is_some(),
        }
    }

    /// 轻量真实探活（HTTP GET 或 TCP Connect，1.5s 超时，零捏造规约 #5）
    pub fn check_health(&self, service_name: &str) -> Result<ServiceHealthReport> {
        let all = self.storage.list_external_services(None)?;
        let mut rec = all
            .into_iter()
            .find(|s| s.service_name == service_name)
            .ok_or_else(|| anyhow::anyhow!("未在外部服务通讯录中找到服务: {}", service_name))?;

        let start = std::time::Instant::now();
        let probe_target = rec.health_endpoint.as_deref().unwrap_or(&rec.endpoint);
        let probe_lower = probe_target.to_ascii_lowercase();
        let is_cloud_imds = probe_lower.contains("169.254.169.254")
            || probe_lower.contains("169.254.170.2")
            || probe_lower.contains("fd00:ec2::254")
            || probe_lower.contains("metadata.google.internal")
            || probe_lower.contains("metadata.goog")
            || probe_lower.contains("100.100.100.200");
        let (status, detail) = if is_cloud_imds {
            (
                "blocked".to_string(),
                "安全拦截: 禁止向云元数据服务 (IMDS) 发起探活请求".to_string(),
            )
        } else if probe_target.starts_with("http://") || probe_target.starts_with("https://") {
            let target_url = probe_target.to_string();
            let http_probe = move || -> Result<(String, String)> {
                let client = crate::config::build_blocking_http_client(
                    &target_url,
                    Duration::from_millis(1500),
                )?;
                match client.get(&target_url).send() {
                    Ok(resp) if resp.status().is_success() => {
                        Ok(("healthy".to_string(), format!("HTTP {}", resp.status().as_u16())))
                    }
                    Ok(resp) => Ok((
                        "degraded".to_string(),
                        format!("HTTP {} 非 2xx 响应", resp.status().as_u16()),
                    )),
                    Err(e) => Ok(("offline".to_string(), format!("HTTP 探测不可达: {}", e))),
                }
            };
            if tokio::runtime::Handle::try_current().is_ok() {
                std::thread::scope(|s| match s.spawn(http_probe).join() {
                    Ok(res) => res,
                    Err(_) => Ok(("offline".to_string(), "HTTP 探测线程异常终止".to_string())),
                })?
            } else {
                http_probe()?
            }
        } else {
            // 尝试解析 host:port 进行 TCP 探活
            let host_port = probe_target
                .trim_start_matches("postgres://")
                .trim_start_matches("postgresql://")
                .trim_start_matches("redis://")
                .split('@')
                .next_back()
                .unwrap_or(probe_target)
                .split('/')
                .next()
                .unwrap_or(probe_target);

            match host_port.to_socket_addrs() {
                Ok(mut addrs) => {
                    if let Some(addr) = addrs.next() {
                        match TcpStream::connect_timeout(&addr, Duration::from_millis(1200)) {
                            Ok(_) => ("healthy".to_string(), format!("TCP {} 连通", addr)),
                            Err(e) => ("offline".to_string(), format!("TCP 连接失败: {}", e)),
                        }
                    } else {
                        ("unknown".to_string(), "未解析出可用 socket 地址".to_string())
                    }
                }
                Err(e) => ("unknown".to_string(), format!("地址不可用于直接 TCP 探活: {}", e)),
            }
        };

        let latency_ms = start.elapsed().as_millis() as u64;
        let now = chrono::Utc::now().to_rfc3339();
        rec.status = status.clone();
        rec.last_checked_at = Some(now);
        self.storage.upsert_external_service(&rec)?;

        let auth_env_ready = Self::is_auth_env_ready(rec.auth_env_var.as_deref());
        Ok(ServiceHealthReport {
            service_name: rec.service_name,
            endpoint: rec.endpoint,
            status,
            auth_env_var: rec.auth_env_var,
            auth_env_ready,
            latency_ms,
            detail,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reject_plaintext_secrets() {
        let storage = Storage::open_in_memory().expect("open");
        let mgr = ExternalContactsManager::new(storage);
        let bad = ExternalServiceRecord {
            id: "svc-bad".to_string(),
            service_name: "bad-openai".to_string(),
            category: "llm".to_string(),
            endpoint: "https://api.openai.com/v1".to_string(),
            protocol: "https".to_string(),
            capabilities: "chat".to_string(),
            auth_type: "bearer_env".to_string(),
            auth_env_var: Some("OPENAI_API_KEY".to_string()),
            health_endpoint: None,
            usage_example: Some("curl -H 'Authorization: Bearer sk-1234567890abcdef'".to_string()),
            status: "unknown".to_string(),
            last_checked_at: None,
        };
        assert!(mgr.register_service(&bad).is_err(), "包含 sk- 明文密钥必须被拦截");
    }

    #[tokio::test]
    async fn test_check_health_http_inside_tokio_runtime_no_panic() {
        let storage = Storage::open_in_memory().expect("open");
        let mgr = ExternalContactsManager::new(storage);
        let svc = ExternalServiceRecord {
            id: "svc-tokio".to_string(),
            service_name: "tokio-http-svc".to_string(),
            category: "api".to_string(),
            endpoint: "http://127.0.0.1:59996/health".to_string(),
            protocol: "http".to_string(),
            capabilities: "health".to_string(),
            auth_type: "none".to_string(),
            auth_env_var: None,
            health_endpoint: None,
            usage_example: None,
            status: "unknown".to_string(),
            last_checked_at: None,
        };
        mgr.register_service(&svc).expect("register");
        let rep = mgr.check_health("tokio-http-svc").expect("check_health inside tokio");
        assert_eq!(rep.status, "offline");
    }

    #[test]
    fn test_bootstrap_from_config_and_sanitize_pg() {
        let storage = Storage::open_in_memory().expect("open");
        let mgr = ExternalContactsManager::new(storage.clone());
        let mut cfg = Config::default();
        cfg.storage.pg_url = Some("postgresql://agent_body:supersecret@127.0.0.1:5432/agent_body".to_string());

        let count = mgr.bootstrap_from_config(&cfg).expect("bootstrap");
        assert_eq!(count, 2);
        let svcs = storage.list_external_services(None).expect("list");
        let pg = svcs.iter().find(|s| s.service_name == "postgres-shared-store").expect("pg");
        assert!(!pg.endpoint.contains("supersecret"), "PG 密码必须脱敏");
    }

    #[test]
    fn test_aud009_aud010_sanitize_pg_endpoint_edge_cases() {
        // Password containing '@'
        let uri_at = sanitize_pg_endpoint("postgresql://alice:p@ss@word@127.0.0.1:5432/mydb?sslmode=require&password=leak");
        assert!(!uri_at.contains("p@ss"), "uri password with @ must be masked: {uri_at}");
        assert!(!uri_at.contains("leak"), "query password must be omitted: {uri_at}");
        assert!(uri_at.contains("sslmode=require"), "non-secret query param preserved: {uri_at}");

        // libpq key=value with quoted password containing spaces
        let kv = sanitize_pg_endpoint("host=127.0.0.1 user=bob password='my secret pass' dbname=app");
        assert!(!kv.contains("my secret pass"), "libpq password must be omitted: {kv}");
        assert!(!kv.contains("password="), "libpq password key must be omitted: {kv}");
        assert!(kv.contains("host=127.0.0.1") && kv.contains("dbname=app"));
    }
}
