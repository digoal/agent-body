use std::collections::HashMap;

/// HTTP 请求方法
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Method {
    Get,
    Head,
    Post,
    Put,
    Delete,
    Options,
    Other(String),
}

impl Method {
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Self {
        match s.to_uppercase().as_str() {
            "GET" => Method::Get,
            "HEAD" => Method::Head,
            "POST" => Method::Post,
            "PUT" => Method::Put,
            "DELETE" => Method::Delete,
            "OPTIONS" => Method::Options,
            other => Method::Other(other.to_string()),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Method::Get => "GET",
            Method::Head => "HEAD",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Delete => "DELETE",
            Method::Options => "OPTIONS",
            Method::Other(s) => s.as_str(),
        }
    }
}

/// HTTP 请求结构
#[derive(Debug, Clone)]
pub struct HttpRequest {
    pub method: Method,
    pub path: String,
    pub raw_query: String,
    pub query_params: HashMap<String, String>,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

impl HttpRequest {
    /// 从原始字节流解析 HTTP/1.1 请求（仅对 Header 段做 UTF-8 解码，Body 保留原始字节以支持二进制负载）
    pub fn parse(raw: &[u8]) -> Result<Self, String> {
        let (header_bytes, body_offset) = if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            (&raw[..pos], pos + 4)
        } else if let Some(pos) = raw.windows(2).position(|w| w == b"\n\n") {
            (&raw[..pos], pos + 2)
        } else {
            (raw, raw.len())
        };

        let text = match std::str::from_utf8(header_bytes) {
            Ok(s) => s,
            Err(_) => return Err("Invalid UTF-8 in HTTP header".to_string()),
        };

        let mut lines = text.lines();
        let request_line = lines.next().ok_or("Empty HTTP request")?;
        let mut parts = request_line.split_whitespace();

        let method_str = parts.next().ok_or("Missing HTTP method")?;
        let full_path = parts.next().ok_or("Missing HTTP path")?;
        let _version = parts.next().unwrap_or("HTTP/1.1");

        let method = Method::from_str(method_str);

        // 解析 path 与 query
        let (path, raw_query) = if let Some(idx) = full_path.find('?') {
            (&full_path[..idx], &full_path[idx + 1..])
        } else {
            (full_path, "")
        };

        let mut query_params = HashMap::new();
        if !raw_query.is_empty() {
            for pair in raw_query.split('&') {
                if pair.is_empty() {
                    continue;
                }
                let mut kv = pair.splitn(2, '=');
                let raw_k = kv.next().unwrap_or("");
                let raw_v = kv.next().unwrap_or("");
                let k = urlencoding::decode(raw_k).map(|d| d.into_owned()).unwrap_or_else(|_| raw_k.to_string());
                let v = urlencoding::decode(raw_v).map(|d| d.into_owned()).unwrap_or_else(|_| raw_v.to_string());
                query_params.insert(k, v);
            }
        }

        let mut headers = HashMap::new();
        for line in lines {
            if line.is_empty() {
                break;
            }
            if let Some(idx) = line.find(':') {
                let key = line[..idx].trim().to_lowercase();
                let value = line[idx + 1..].trim().to_string();
                headers.insert(key, value);
            }
        }

        let body = if body_offset < raw.len() {
            raw[body_offset..].to_vec()
        } else {
            Vec::new()
        };

        Ok(Self {
            method,
            path: path.to_string(),
            raw_query: raw_query.to_string(),
            query_params,
            headers,
            body,
        })
    }

    /// 获取 Body 转换为 UTF-8 字符串
    pub fn body_as_str(&self) -> Result<&str, std::str::Utf8Error> {
        std::str::from_utf8(&self.body)
    }

    /// 解析 JSON Body
    pub fn json<T: serde::de::DeserializeOwned>(&self) -> Result<T, String> {
        let s = self.body_as_str().map_err(|e| e.to_string())?;
        serde_json::from_str(s).map_err(|e| e.to_string())
    }
}

/// HTTP 状态码
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatusCode(pub u16, pub &'static str);

impl StatusCode {
    pub const OK: StatusCode = StatusCode(200, "OK");
    pub const CREATED: StatusCode = StatusCode(201, "Created");
    pub const NO_CONTENT: StatusCode = StatusCode(204, "No Content");
    pub const BAD_REQUEST: StatusCode = StatusCode(400, "Bad Request");
    pub const UNSUPPORTED_MEDIA_TYPE: StatusCode = StatusCode(415, "Unsupported Media Type");
    pub const UNAUTHORIZED: StatusCode = StatusCode(401, "Unauthorized");
    pub const FORBIDDEN: StatusCode = StatusCode(403, "Forbidden");
    pub const NOT_FOUND: StatusCode = StatusCode(404, "Not Found");
    pub const METHOD_NOT_ALLOWED: StatusCode = StatusCode(405, "Method Not Allowed");
    pub const CONFLICT: StatusCode = StatusCode(409, "Conflict");
    pub const UNPROCESSABLE_ENTITY: StatusCode = StatusCode(422, "Unprocessable Entity");
    pub const INTERNAL_SERVER_ERROR: StatusCode = StatusCode(500, "Internal Server Error");
}

/// HTTP 响应结构
#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: StatusCode,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

fn has_invalid_authority_chars(s: &str) -> bool {
    s.is_empty()
        || s.chars()
            .any(|c| c.is_whitespace() || matches!(c, '/' | '@' | '?' | '#'))
}

/// 解析 authority (`host[:port]` 或 `[ipv6][:port]`)，拒绝非法端口与多冒号畸形串
pub(crate) fn parse_host_port(authority: &str) -> Option<(String, Option<u16>)> {
    let trimmed = authority.trim();
    if has_invalid_authority_chars(trimmed) {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        if host.is_empty() || !host.contains(':') {
            return None;
        }
        if after.is_empty() {
            return Some((format!("[{}]", host.to_ascii_lowercase()), None));
        }
        let port_str = after.strip_prefix(':')?;
        if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let port = port_str.parse::<u16>().ok()?;
        return Some((format!("[{}]", host.to_ascii_lowercase()), Some(port)));
    }
    if let Some((host, port_str)) = trimmed.split_once(':') {
        if host.is_empty()
            || port_str.is_empty()
            || port_str.contains(':')
            || !port_str.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let port = port_str.parse::<u16>().ok()?;
        return Some((host.to_ascii_lowercase(), Some(port)));
    }
    Some((trimmed.to_ascii_lowercase(), None))
}

pub(crate) fn is_loopback_host(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}

fn parse_origin(origin: &str) -> Option<(&'static str, String, Option<u16>)> {
    let trimmed = origin.trim();
    let (scheme, rest) = if let Some(r) = trimmed.strip_prefix("http://") {
        ("http", r)
    } else {
        let r = trimmed.strip_prefix("https://")?;
        ("https", r)
    };
    let (host, port) = parse_host_port(rest)?;
    Some((scheme, host, port))
}

fn default_port_for_scheme(scheme: &str) -> u16 {
    if scheme == "https" {
        443
    } else {
        80
    }
}

/// 校验 Origin 是否属于受信任的本机回环源（严格校验 authority 与端口语法）
pub fn is_loopback_origin(origin: &str) -> bool {
    matches!(parse_origin(origin), Some((_, host, _)) if is_loopback_host(&host))
}

/// 校验请求 Host 是否允许（防止 DNS rebinding 攻击本地回环端口）
pub fn is_allowed_host_for_server(host_header: Option<&str>, bound_port: Option<u16>, non_loopback: bool) -> bool {
    let Some(raw) = host_header.map(str::trim).filter(|s| !s.is_empty()) else {
        // 无 Host 头时仅在直接单测/未绑定端口模式下放行
        return bound_port.is_none();
    };
    let Some((host, port)) = parse_host_port(raw) else {
        return false;
    };
    if !non_loopback && !is_loopback_host(&host) {
        return false;
    }
    if let (Some(expected), Some(actual)) = (bound_port, port) {
        if actual != expected {
            return false;
        }
    }
    true
}

/// 校验请求 Origin 是否受信任（绑定端口已知时严格要求同主机+同端口，防止跨端口 CSRF）
pub fn is_trusted_origin_for_server(
    origin: &str,
    host_header: Option<&str>,
    bound_port: Option<u16>,
    non_loopback: bool,
) -> bool {
    let Some((scheme, orig_host, orig_port_opt)) = parse_origin(origin) else {
        return false;
    };
    let orig_port = orig_port_opt.unwrap_or_else(|| default_port_for_scheme(scheme));
    if !non_loopback && !is_loopback_host(&orig_host) {
        return false;
    }
    if let Some(expected_port) = bound_port {
        if orig_port != expected_port {
            return false;
        }
        if let Some(host_raw) = host_header.map(str::trim).filter(|s| !s.is_empty()) {
            let Some((h_host, h_port_opt)) = parse_host_port(host_raw) else {
                return false;
            };
            let h_port = h_port_opt.unwrap_or_else(|| default_port_for_scheme(scheme));
            return orig_host == h_host && orig_port == h_port;
        }
        return true;
    }
    // 未指定 bound_port 时（纯函数/离线路由测试）要求与 Host 严格同源；无 Host 时仅放行回环 Origin
    if let Some(host_raw) = host_header.map(str::trim).filter(|s| !s.is_empty()) {
        let Some((h_host, h_port_opt)) = parse_host_port(host_raw) else {
            return false;
        };
        let h_port = h_port_opt.unwrap_or_else(|| default_port_for_scheme(scheme));
        return orig_host == h_host && orig_port == h_port;
    }
    false
}

/// 校验请求 Origin 是否受信任：放行与 Host 请求头严格同源的 Origin（保留对外函数签名兼容）
pub fn is_trusted_origin(origin: &str, host_header: Option<&str>) -> bool {
    is_trusted_origin_for_server(origin, host_header, None, true)
}

/// 将 HTTP 状态码映射为规范化错误码字符串（兼容 `06-api-spec.md` 的 `error.code`）
pub fn status_code_name(status: StatusCode) -> &'static str {
    match status.0 {
        400 => "BAD_REQUEST",
        401 => "UNAUTHORIZED",
        403 => "FORBIDDEN",
        404 => "NOT_FOUND",
        409 => "CONFLICT",
        413 => "PAYLOAD_TOO_LARGE",
        415 => "UNSUPPORTED_MEDIA_TYPE",
        422 => "UNPROCESSABLE_ENTITY",
        429 => "TOO_MANY_REQUESTS",
        500 => "INTERNAL_SERVER_ERROR",
        502 => "BAD_GATEWAY",
        503 => "SERVICE_UNAVAILABLE",
        _ => "HTTP_ERROR",
    }
}

impl HttpResponse {
    pub fn new(status: StatusCode) -> Self {
        let mut headers = HashMap::new();
        headers.insert(
            "Server".to_string(),
            format!("AgentBody-Web/{}", env!("CARGO_PKG_VERSION")),
        );
        headers.insert("Vary".to_string(), "Origin".to_string());
        headers.insert("Access-Control-Allow-Methods".to_string(), "GET, POST, DELETE, OPTIONS".to_string());
        headers.insert(
            "Access-Control-Allow-Headers".to_string(),
            "Content-Type, Authorization, X-Approval-Token, X-Trace-Id, traceparent".to_string(),
        );
        headers.insert(
            "Access-Control-Expose-Headers".to_string(),
            "X-Trace-Id, traceparent".to_string(),
        );
        Self {
            status,
            headers,
            body: Vec::new(),
        }
    }

    /// 仅当请求携带受信任的本机回环 Origin 时回显 `Access-Control-Allow-Origin`
    pub fn apply_cors_for_origin(&mut self, origin: Option<&str>) {
        if let Some(orig) = origin.map(str::trim).filter(|s| !s.is_empty()) {
            if is_loopback_origin(orig) {
                self.headers
                    .insert("Access-Control-Allow-Origin".to_string(), orig.to_string());
            }
        }
    }

    /// 仅当请求 Origin 通过服务器严格同源校验（含绑定端口与 Host 校验）时回显 CORS 头
    pub fn apply_cors_for_trusted_origin(
        &mut self,
        origin: Option<&str>,
        host_header: Option<&str>,
        bound_port: Option<u16>,
        non_loopback: bool,
    ) {
        if let Some(orig) = origin.map(str::trim).filter(|s| !s.is_empty()) {
            if is_trusted_origin_for_server(orig, host_header, bound_port, non_loopback) {
                self.headers
                    .insert("Access-Control-Allow-Origin".to_string(), orig.to_string());
            }
        }
    }

    pub fn ok() -> Self {
        Self::new(StatusCode::OK)
    }

    pub fn error_json(status: StatusCode, msg: &str) -> Self {
        Self::json(
            status,
            &serde_json::json!({
                "code": status.0,
                "message": msg,
                "data": serde_json::Value::Null,
                "error": {
                    "code": status_code_name(status),
                    "message": msg
                }
            }),
        )
    }

    pub fn not_found(msg: &str) -> Self {
        Self::error_json(StatusCode::NOT_FOUND, msg)
    }

    pub fn bad_request(msg: &str) -> Self {
        Self::error_json(StatusCode::BAD_REQUEST, msg)
    }

    pub fn server_error(msg: &str) -> Self {
        Self::error_json(StatusCode::INTERNAL_SERVER_ERROR, msg)
    }

    pub fn header(mut self, key: &str, value: &str) -> Self {
        let safe_k: String = key.chars().filter(|&c| c != '\r' && c != '\n' && c != '\0').collect();
        let safe_v: String = value.chars().filter(|&c| c != '\r' && c != '\n' && c != '\0').collect();
        self.headers.insert(safe_k, safe_v);
        self
    }

    pub fn body_bytes(mut self, bytes: Vec<u8>) -> Self {
        self.headers.insert("Content-Length".to_string(), bytes.len().to_string());
        self.body = bytes;
        self
    }

    pub fn body_str(self, text: &str) -> Self {
        self.body_bytes(text.as_bytes().to_vec())
    }

    pub fn json<T: serde::Serialize>(status: StatusCode, value: &T) -> Self {
        match serde_json::to_vec(value) {
            Ok(bytes) => Self::new(status)
                .header("Content-Type", "application/json; charset=utf-8")
                .body_bytes(bytes),
            Err(e) => Self::new(StatusCode::INTERNAL_SERVER_ERROR)
                .header("Content-Type", "application/json; charset=utf-8")
                .body_str(&format!(r#"{{"code":500,"error":"JSON serialization error: {}"}}"#, e)),
        }
    }

    pub fn html(html: &str) -> Self {
        Self::new(StatusCode::OK)
            .header("Content-Type", "text/html; charset=utf-8")
            .header("Cache-Control", "no-cache, no-store, must-revalidate")
            .body_str(html)
    }

    pub fn css(css: &str) -> Self {
        Self::new(StatusCode::OK)
            .header("Content-Type", "text/css; charset=utf-8")
            .header("Cache-Control", "no-cache, no-store, must-revalidate")
            .body_str(css)
    }

    pub fn js(js: &str) -> Self {
        Self::new(StatusCode::OK)
            .header("Content-Type", "application/javascript; charset=utf-8")
            .header("Cache-Control", "no-cache, no-store, must-revalidate")
            .body_str(js)
    }

    pub fn prometheus(text: &str) -> Self {
        Self::new(StatusCode::OK)
            .header("Content-Type", "text/plain; version=0.0.4; charset=utf-8")
            .header("Cache-Control", "no-cache, no-store, must-revalidate")
            .body_str(text)
    }

    /// 序列化为标准的 HTTP/1.1 响应报文
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut resp = Vec::new();
        let status_line = format!("HTTP/1.1 {} {}\r\n", self.status.0, self.status.1);
        resp.extend_from_slice(status_line.as_bytes());

        for (k, v) in &self.headers {
            let safe_k: String = k.chars().filter(|&c| c != '\r' && c != '\n' && c != '\0').collect();
            let safe_v: String = v.chars().filter(|&c| c != '\r' && c != '\n' && c != '\0').collect();
            resp.extend_from_slice(format!("{}: {}\r\n", safe_k, safe_v).as_bytes());
        }
        let has_header = |name: &str| {
            self.headers
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case(name))
        };
        if !has_header("X-Content-Type-Options") {
            resp.extend_from_slice(b"X-Content-Type-Options: nosniff\r\n");
        }
        if !has_header("X-Frame-Options") {
            resp.extend_from_slice(b"X-Frame-Options: SAMEORIGIN\r\n");
        }
        if !has_header("Content-Security-Policy") {
            resp.extend_from_slice(
                b"Content-Security-Policy: default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; connect-src 'self'; font-src 'self' data:; object-src 'none'; base-uri 'self'; frame-ancestors 'self'\r\n",
            );
        }
        resp.extend_from_slice(b"\r\n");
        resp.extend_from_slice(&self.body);
        resp
    }
}
