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

/// 校验 Origin 是否属于受信任的本机回环源（防止外部恶意网页跨域窃取只读事实/记忆）
pub fn is_loopback_origin(origin: &str) -> bool {
    let trimmed = origin.trim();
    let Some(rest) = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
    else {
        return false;
    };
    if rest.contains('/') || rest.contains('@') || rest.contains('?') || rest.contains('#') {
        return false;
    }
    if rest == "localhost" || rest.starts_with("localhost:") {
        return true;
    }
    if rest == "127.0.0.1" || rest.starts_with("127.0.0.1:") {
        return true;
    }
    if rest == "[::1]" || rest.starts_with("[::1]:") {
        return true;
    }
    false
}

fn has_invalid_authority_chars(s: &str) -> bool {
    s.is_empty()
        || s.chars()
            .any(|c| c.is_whitespace() || matches!(c, '/' | '@' | '?' | '#'))
}

fn strip_default_port(authority: &str, default_port_suffix: &str) -> String {
    let lower = authority.to_ascii_lowercase();
    lower
        .strip_suffix(default_port_suffix)
        .unwrap_or(&lower)
        .to_string()
}

/// 校验请求 Origin 是否受信任：放行本机回环 Origin，以及与 Host 请求头严格同源的非回环 Origin
pub fn is_trusted_origin(origin: &str, host_header: Option<&str>) -> bool {
    if is_loopback_origin(origin) {
        return true;
    }
    let trimmed = origin.trim();
    let (authority, default_port_suffix) = if let Some(rest) = trimmed.strip_prefix("http://") {
        (rest, ":80")
    } else if let Some(rest) = trimmed.strip_prefix("https://") {
        (rest, ":443")
    } else {
        return false;
    };
    if has_invalid_authority_chars(authority) {
        return false;
    }
    let Some(host) = host_header.map(str::trim).filter(|s| !has_invalid_authority_chars(s)) else {
        return false;
    };
    strip_default_port(authority, default_port_suffix)
        == strip_default_port(host, default_port_suffix)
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

    pub fn ok() -> Self {
        Self::new(StatusCode::OK)
    }

    pub fn not_found(msg: &str) -> Self {
        Self::json(StatusCode::NOT_FOUND, &serde_json::json!({
            "code": 404,
            "error": "Not Found",
            "message": msg
        }))
    }

    pub fn bad_request(msg: &str) -> Self {
        Self::json(StatusCode::BAD_REQUEST, &serde_json::json!({
            "code": 400,
            "error": "Bad Request",
            "message": msg
        }))
    }

    pub fn server_error(msg: &str) -> Self {
        Self::json(StatusCode::INTERNAL_SERVER_ERROR, &serde_json::json!({
            "code": 500,
            "error": "Internal Server Error",
            "message": msg
        }))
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
        resp.extend_from_slice(b"\r\n");
        resp.extend_from_slice(&self.body);
        resp
    }
}
