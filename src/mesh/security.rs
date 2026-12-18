//! Peer Mesh 出站 SSRF 防护与文件传输路径白名单校验 (Phase R6-2 / M1)

use std::net::{IpAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};

/// 判断 IP 是否属于 Mesh SSRF 绝对禁区（云厂商 Metadata、链路本地、未指定、组播、广播、0.x 及 IPv4-mapped 变形）
pub fn is_forbidden_mesh_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
                || v4.octets()[0] == 0
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_forbidden_mesh_ip(IpAddr::V4(v4));
            }
            if let Some(v4) = v6.to_ipv4() {
                return !v6.is_loopback() && is_forbidden_mesh_ip(IpAddr::V4(v4));
            }
            let segs = v6.segments();
            // 拦截 AWS IPv6 IMDS (fd00:ec2::254)、链路本地 fe80::/10、未指定、组播
            let is_aws_imds_v6 = segs == [0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254];
            v6.is_unspecified()
                || v6.is_multicast()
                || (segs[0] & 0xffc0) == 0xfe80
                || is_aws_imds_v6
        }
    }
}

/// 判断 peer 基地址是否指向本机回环地址（用于绕过 HTTP_PROXY/HTTPS_PROXY）
pub fn is_loopback_peer(peer: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(peer.trim()) else {
        return false;
    };
    let Some(host_raw) = url.host_str() else {
        return false;
    };
    let host = host_raw.trim_start_matches('[').trim_end_matches(']');
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => v4.is_loopback(),
            IpAddr::V6(v6) => {
                v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
            }
        };
    }
    false
}

/// 校验出站 peer URL 是否位于显式 `[mesh].peers` 白名单且不触犯 SSRF 规则
pub fn validate_peer_url(peer: &str, allowed_peers: &[String]) -> Result<reqwest::Url> {
    let norm_peer = peer.trim().trim_end_matches('/');
    if norm_peer.is_empty() {
        bail!("peer URL 不能为空");
    }
    if !allowed_peers
        .iter()
        .any(|p| p.trim().trim_end_matches('/') == norm_peer)
    {
        bail!("未注册的 Mesh peer '{}' 不在 [mesh].peers 白名单中", norm_peer);
    }

    let url = reqwest::Url::parse(norm_peer).with_context(|| format!("非法 peer URL: {}", norm_peer))?;
    if !matches!(url.scheme(), "http" | "https") {
        bail!("Mesh peer 仅允许 http/https 协议，拒绝: {}", url.scheme());
    }
    if !url.username().is_empty() || url.password().is_some() {
        bail!("Mesh peer URL 禁止携带 userinfo 凭据");
    }
    if url.query().is_some() || url.fragment().is_some() {
        bail!("Mesh peer 基地址禁止携带 query 或 fragment");
    }
    if !matches!(url.path(), "" | "/") {
        bail!("Mesh peer 基地址禁止包含子路径: {}", url.path());
    }

    let host_raw = url
        .host_str()
        .ok_or_else(|| anyhow!("peer URL 缺少主机名: {}", norm_peer))?;
    let host = host_raw
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    if matches!(
        host.as_str(),
        "metadata.google.internal" | "metadata.goog" | "instance-data" | "metadata.azure.internal"
    ) {
        bail!("禁止访问云厂商 Metadata 主机名: {}", host);
    }

    if let Ok(ip) = host.parse::<IpAddr>() {
        if is_forbidden_mesh_ip(ip) {
            bail!("禁止访问受限 Mesh IP 地址: {}", ip);
        }
    } else if host != "localhost" {
        let port = url.port_or_known_default().unwrap_or(80);
        let addrs: Vec<_> = (host.as_str(), port)
            .to_socket_addrs()
            .map_err(|e| anyhow::anyhow!("无法解析对等节点域名 '{}': {}", host, e))?
            .collect();
        if addrs.is_empty() {
            bail!("对等节点域名 '{}' 未解析到任何 IP 地址", host);
        }
        for addr in addrs {
            if is_forbidden_mesh_ip(addr.ip()) {
                bail!("域名 '{}' 解析命中受限 Mesh IP 地址: {}", host, addr.ip());
            }
        }
    }

    Ok(url)
}

fn expand_root_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("~/") {
        return crate::config::home_dir().join(rest);
    } else if trimmed == "~" {
        return crate::config::home_dir();
    }
    PathBuf::from(trimmed)
}

fn resolve_transfer_allowed_roots(allowed_roots: &[String]) -> Vec<PathBuf> {
    if !allowed_roots.is_empty() {
        return allowed_roots
            .iter()
            .map(|r| r.trim())
            .filter(|r| !r.is_empty())
            .filter_map(|r| std::fs::canonicalize(expand_root_path(r)).ok())
            .collect();
    }

    let mut defaults = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        if let Ok(canon) = std::fs::canonicalize(cwd) {
            defaults.push(canon);
        }
    }
    if let Ok(canon) = std::fs::canonicalize(crate::config::home_dir().join(".agent-body")) {
        defaults.push(canon);
    }
    defaults
}

/// 校验并规范化跨机文件投递源文件：realpath 消解符号链接、拦截 L3 敏感文件、限制根目录白名单
pub fn validate_transfer_source_file(file_path: &Path, allowed_roots: &[String]) -> Result<PathBuf> {
    if file_path.as_os_str().is_empty() {
        bail!("传输源文件路径不能为空");
    }
    let raw_str = file_path.to_string_lossy();
    if let Some(reason) = crate::body::AutonomyEnvelope::is_forbidden_target(&raw_str) {
        bail!("禁止传输 L3 受保护文件 ({}): {}", file_path.display(), reason);
    }

    let canonical = std::fs::canonicalize(file_path)
        .with_context(|| format!("传输源文件不存在或无法解析规范路径: {}", file_path.display()))?;
    if !canonical.is_file() {
        bail!("传输目标必须是普通文件: {}", canonical.display());
    }

    let canon_str = canonical.to_string_lossy();
    if let Some(reason) = crate::body::AutonomyEnvelope::is_forbidden_target(&canon_str) {
        bail!("禁止传输 L3 受保护规范路径 ({}): {}", canonical.display(), reason);
    }

    let roots = resolve_transfer_allowed_roots(allowed_roots);
    if !roots.iter().any(|root| canonical.starts_with(root)) {
        bail!(
            "传输源文件 '{}' 不在允许的根目录白名单中 ([mesh].transfer_allowed_roots)",
            canonical.display()
        );
    }

    Ok(canonical)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_validate_peer_url_allowlist_and_ssrf_blocks() {
        let allowed = vec![
            "http://127.0.0.1:8765".to_string(),
            "http://192.168.31.161:8765".to_string(),
        ];
        assert!(validate_peer_url("http://127.0.0.1:8765/", &allowed).is_ok());
        assert!(validate_peer_url("http://192.168.31.161:8765", &allowed).is_ok());
        assert!(is_loopback_peer("http://127.0.0.1:8765"));
        assert!(is_loopback_peer("http://localhost:8765"));
        assert!(!is_loopback_peer("http://192.168.31.161:8765"));

        // 未注册 peer 必须拦截
        assert!(validate_peer_url("http://10.0.0.5:8765", &allowed).is_err());

        // 即使被列入 peers，SSRF 危险目标仍必须被拦截
        for dangerous in [
            "http://169.254.169.254",
            "http://[::ffff:169.254.169.254]:80",
            "http://[fe80::1]:8765",
            "http://0.0.0.0:8765",
            "http://metadata.google.internal",
            "http://user:pass@127.0.0.1:8765",
            "file:///etc/passwd",
        ] {
            let list = vec![dangerous.to_string()];
            assert!(
                validate_peer_url(dangerous, &list).is_err(),
                "危险 URL '{}' 必须被拦截",
                dangerous
            );
        }

        // Fail-closed: 无法通过 DNS 解析的非本地域名即使被列入 peers 也必须拦截
        let unresolvable = "https://nonexistent.invalid:9999";
        let unresolvable_list = vec![unresolvable.to_string()];
        assert!(
            validate_peer_url(unresolvable, &unresolvable_list).is_err(),
            "无法解析的对等节点域名必须 fail-closed 拦截"
        );
    }

    #[test]
    fn test_validate_transfer_source_file_blocks_escapes_and_l3_files() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let safe_root = tmp.path().join("safe");
        let outside_dir = tmp.path().join("outside");
        std::fs::create_dir_all(&safe_root).expect("mkdir safe");
        std::fs::create_dir_all(&outside_dir).expect("mkdir outside");

        let safe_file = safe_root.join("report.sql");
        std::fs::write(&safe_file, b"SELECT 1;").expect("write safe");
        let env_file = safe_root.join(".env");
        std::fs::write(&env_file, b"SECRET=1").expect("write env");
        let outside_file = outside_dir.join("secret.txt");
        std::fs::write(&outside_file, b"outside").expect("write outside");

        let roots = vec![safe_root.to_string_lossy().to_string()];

        // 白名单内普通文件放行
        let resolved = validate_transfer_source_file(&safe_file, &roots).expect("safe file allowed");
        assert_eq!(resolved, std::fs::canonicalize(&safe_file).expect("canon"));

        // `..` 路径逃逸拦截
        let traversal = safe_root.join("../outside/secret.txt");
        assert!(validate_transfer_source_file(&traversal, &roots).is_err());

        // L3 受保护文件拦截 (.env / id_rsa)
        assert!(validate_transfer_source_file(&env_file, &roots).is_err());
        let pem_file = safe_root.join("cert.pem");
        std::fs::write(&pem_file, b"PEM").expect("write pem");
        assert!(validate_transfer_source_file(&pem_file, &roots).is_err());

        // 符号链接越界逃逸拦截
        #[cfg(unix)]
        {
            let link_path = safe_root.join("escape.txt");
            std::os::unix::fs::symlink(&outside_file, &link_path).expect("symlink");
            assert!(validate_transfer_source_file(&link_path, &roots).is_err());
        }
    }
}
