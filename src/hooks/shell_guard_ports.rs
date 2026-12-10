//! Explicit allowlist-based TCP/UDP listen-port extractor for [`super::shell_guard`].
//!
//! Only known server/listener binaries and explicit listen subcommands/flags are matched.
//! Unknown commands and client flags (e.g. `pg_dump -p`, `psql -p`, `ssh -p`, `ps -p`,
//! `patch -p1`, `cargo run -p crate`) return `None` to eliminate false positives.

use super::shell_guard::ShellToken;

pub(super) fn extract_segment_listen_port(
    cmd_bin: &str,
    args: &[&ShellToken],
    env_port: Option<u16>,
) -> Option<u16> {
    extract_listen_port_inner(cmd_bin, args, env_port, 0)
}

fn extract_listen_port_inner(
    cmd_bin: &str,
    args: &[&ShellToken],
    env_port: Option<u16>,
    depth: usize,
) -> Option<u16> {
    if depth > 2 {
        return None;
    }

    match cmd_bin {
        "python" | "python3" | "python2" => extract_python_port(args, env_port),
        "uvicorn" | "gunicorn" | "hypercorn" | "daphne" | "waitress-serve" => {
            extract_flag_port(args, &["--port", "-p", "--bind", "-b", "--listen"])
                .or(env_port)
                .or(Some(8000))
        }
        "streamlit" => {
            if has_arg(args, "run") {
                extract_flag_port(args, &["--server.port", "--port"])
                    .or(env_port)
                    .or(Some(8501))
            } else {
                None
            }
        }
        "flask" => {
            if has_arg(args, "run") {
                extract_flag_port(args, &["--port", "-p"])
                    .or(env_port)
                    .or(Some(5000))
            } else {
                None
            }
        }
        "java" => {
            for a in args {
                if let Some(val) = a.text.strip_prefix("-Dserver.port=") {
                    if let Some(p) = parse_valid_port(val) {
                        return Some(p);
                    }
                }
            }
            extract_flag_port(args, &["--server.port", "--port"]).or(env_port)
        }
        "node" | "deno" | "bun" => extract_js_runtime_port(cmd_bin, args, env_port),
        "npm" | "pnpm" | "yarn" => extract_pkg_manager_port(cmd_bin, args, env_port),
        "npx" => extract_npx_port(args, env_port, depth),
        "vite" | "webpack-dev-server" | "http-server" | "serve" | "live-server" => {
            let sub = args.first().map(|a| a.text.as_str()).unwrap_or("");
            if cmd_bin == "vite" && matches!(sub, "build" | "optimize") {
                return None;
            }
            extract_flag_port(args, &["--port", "-p", "--listen", "-l", "--bind"]).or(env_port)
        }
        "next" | "nuxt" | "astro" => {
            if args
                .first()
                .map(|a| matches!(a.text.as_str(), "dev" | "start" | "preview"))
                .unwrap_or(false)
            {
                extract_flag_port(args, &["--port", "-p", "--hostname"]).or(env_port)
            } else {
                None
            }
        }
        "cargo" => extract_cargo_run_port(args, env_port),
        "go" => {
            if args.first().map(|a| a.text.as_str()) == Some("run") {
                extract_flag_port(
                    args,
                    &["--port", "-port", "--addr", "-addr", "--listen", "-listen"],
                )
                .or(env_port)
            } else {
                None
            }
        }
        "dotnet" => {
            if args.first().map(|a| a.text.as_str()) == Some("run") {
                extract_dotnet_urls_port(args)
                    .or_else(|| extract_flag_port(args, &["--port"]))
                    .or(env_port)
            } else {
                None
            }
        }
        "php" => extract_flag_port(args, &["-S"]),
        "rails" => {
            if args
                .first()
                .map(|a| matches!(a.text.as_str(), "server" | "s"))
                .unwrap_or(false)
            {
                extract_flag_port(args, &["--port", "-p"])
                    .or(env_port)
                    .or(Some(3000))
            } else {
                None
            }
        }
        "rackup" => extract_flag_port(args, &["--port", "-p"])
            .or(env_port)
            .or(Some(9292)),
        "bundle" => {
            if args.first().map(|a| a.text.as_str()) == Some("exec") && args.len() > 1 {
                let inner_bin = cmd_basename_local(&args[1].text);
                extract_listen_port_inner(&inner_bin, &args[2..], env_port, depth + 1)
            } else {
                None
            }
        }
        "docker" | "podman" => extract_container_run_port(args),
        "kubectl" => extract_kubectl_port_forward(args),
        "ssh" => extract_ssh_tunnel_port(args),
        "socat" => extract_socat_listen_port(args),
        "nc" | "ncat" | "netcat" => extract_nc_listen_port(args),
        "caddy" | "traefik" | "minio" | "redis-server" | "mongod" => {
            extract_flag_port(
                args,
                &["--port", "-p", "--address", "--server.address", "--console-address", "--listen"],
            )
            .or(env_port)
        }
        "postgres" | "mysqld" | "mariadbd" => {
            extract_flag_port(args, &["--port", "-p", "-P"]).or(env_port)
        }
        _ => None,
    }
}

fn cmd_basename_local(raw: &str) -> String {
    raw.rsplit('/').next().unwrap_or(raw).to_ascii_lowercase()
}

fn has_arg(args: &[&ShellToken], target: &str) -> bool {
    args.iter().any(|a| a.text == target)
}

fn extract_python_port(args: &[&ShellToken], env_port: Option<u16>) -> Option<u16> {
    if let Some(m_idx) = args.iter().position(|a| a.text == "-m") {
        if let Some(module) = args.get(m_idx + 1) {
            let rest = &args[m_idx + 2..];
            match module.text.as_str() {
                "http.server" => {
                    return extract_http_server_positional(rest)
                        .or_else(|| extract_flag_port(rest, &["--port", "-p"]))
                        .or(Some(8000));
                }
                "uvicorn" | "gunicorn" | "hypercorn" => {
                    return extract_flag_port(rest, &["--port", "-p", "--bind", "-b"])
                        .or(env_port)
                        .or(Some(8000));
                }
                "flask" if has_arg(rest, "run") => {
                    return extract_flag_port(rest, &["--port", "-p"])
                        .or(env_port)
                        .or(Some(5000));
                }
                "streamlit" if has_arg(rest, "run") => {
                    return extract_flag_port(rest, &["--server.port", "--port"])
                        .or(env_port)
                        .or(Some(8501));
                }
                _ => {}
            }
        }
    }

    if let Some(rs_idx) = args.iter().position(|a| a.text == "runserver") {
        let is_manage = args[..rs_idx]
            .iter()
            .any(|a| a.text == "manage.py" || a.text.ends_with("/manage.py"));
        if is_manage {
            for candidate in &args[rs_idx + 1..] {
                if !candidate.text.starts_with('-') {
                    if let Some(p) = parse_host_or_port(&candidate.text) {
                        return Some(p);
                    }
                }
            }
            return env_port.or(Some(8000));
        }
    }

    if args.iter().any(|a| a.text == "-c") {
        return None;
    }
    extract_flag_port(args, &["--port", "--server.port", "--listen", "--bind"]).or(env_port)
}

fn extract_http_server_positional(rest: &[&ShellToken]) -> Option<u16> {
    let mut i = 0;
    while i < rest.len() {
        let t = rest[i].text.as_str();
        if matches!(t, "-b" | "--bind" | "-d" | "--directory" | "-p" | "--protocol") {
            i += 2;
            continue;
        }
        if t.starts_with('-') {
            i += 1;
            continue;
        }
        if let Some(p) = parse_valid_port(t) {
            return Some(p);
        }
        i += 1;
    }
    None
}

fn extract_js_runtime_port(
    cmd_bin: &str,
    args: &[&ShellToken],
    env_port: Option<u16>,
) -> Option<u16> {
    if args.iter().any(|a| matches!(a.text.as_str(), "-e" | "--eval")) {
        return None;
    }
    if cmd_bin == "deno" && args.first().map(|a| a.text.as_str()) == Some("serve") {
        return extract_flag_port(args, &["--port", "-p"])
            .or(env_port)
            .or(Some(8000));
    }
    extract_flag_port(args, &["--port", "--listen", "--bind"]).or(env_port)
}

fn extract_pkg_manager_port(
    cmd_bin: &str,
    args: &[&ShellToken],
    env_port: Option<u16>,
) -> Option<u16> {
    let sub = args.first().map(|a| a.text.as_str())?;
    let script = if sub == "run" || sub == "run-script" {
        args.get(1).map(|a| a.text.as_str()).unwrap_or("")
    } else if (cmd_bin == "yarn" && !sub.starts_with('-'))
        || matches!(sub, "dev" | "start" | "serve" | "preview")
    {
        sub
    } else {
        return None;
    };

    let lower_script = script.to_ascii_lowercase();
    if matches!(
        lower_script.as_str(),
        "dev" | "start" | "serve" | "preview" | "server"
    ) || lower_script.starts_with("dev:")
        || lower_script.starts_with("start:")
    {
        return extract_flag_port(args, &["--port", "-p"]).or(env_port);
    }
    None
}

fn extract_npx_port(args: &[&ShellToken], env_port: Option<u16>, depth: usize) -> Option<u16> {
    let mut i = 0;
    while i < args.len() {
        let t = args[i].text.as_str();
        if matches!(t, "-p" | "--package") {
            i += 2;
            continue;
        }
        if t.starts_with('-') {
            i += 1;
            continue;
        }
        let inner = cmd_basename_local(t);
        return extract_listen_port_inner(&inner, &args[i + 1..], env_port, depth + 1);
    }
    None
}

fn extract_cargo_run_port(args: &[&ShellToken], env_port: Option<u16>) -> Option<u16> {
    if args.first().map(|a| a.text.as_str()) != Some("run") {
        return None;
    }
    // Only parse app flags after `--`; `cargo run -p pkg` passes `-p` to Cargo itself!
    if let Some(dash_idx) = args.iter().position(|a| a.text == "--") {
        let app_args = &args[dash_idx + 1..];
        if let Some(p) = extract_flag_port(app_args, &["--port", "-p", "--addr", "--bind", "--listen"])
        {
            return Some(p);
        }
    }
    env_port
}

fn extract_dotnet_urls_port(args: &[&ShellToken]) -> Option<u16> {
    for (i, a) in args.iter().enumerate() {
        let raw = if let Some(val) = a.text.strip_prefix("--urls=") {
            Some(val)
        } else if a.text == "--urls" {
            args.get(i + 1).map(|v| v.text.as_str())
        } else {
            None
        };
        if let Some(urls) = raw {
            for item in urls.split(';') {
                if let Some(p) = parse_url_or_host_port(item) {
                    return Some(p);
                }
            }
        }
    }
    None
}

fn extract_container_run_port(args: &[&ShellToken]) -> Option<u16> {
    if args.first().map(|a| a.text.as_str()) != Some("run") {
        return None;
    }
    let mut i = 0;
    while i < args.len() {
        let t = args[i].text.as_str();
        let spec = if matches!(t, "-p" | "--publish") {
            i += 1;
            args.get(i).map(|v| v.text.as_str())
        } else {
            t.strip_prefix("--publish=").or_else(|| t.strip_prefix("-p="))
        };
        if let Some(s) = spec {
            if let Some(p) = parse_docker_publish_host_port(s) {
                return Some(p);
            }
        }
        i += 1;
    }
    None
}

fn extract_kubectl_port_forward(args: &[&ShellToken]) -> Option<u16> {
    let pf_idx = args.iter().position(|a| a.text == "port-forward")?;
    let mut i = pf_idx + 1;
    let mut seen_target = false;
    while i < args.len() {
        let t = args[i].text.as_str();
        if matches!(t, "-n" | "--namespace" | "--context" | "--address" | "-c" | "--container") {
            i += 2;
            continue;
        }
        if t.starts_with('-') {
            i += 1;
            continue;
        }
        if !seen_target {
            // Skip resource/pod name unless it already looks like a port spec
            if !t.contains(':') && parse_valid_port(t).is_none() {
                seen_target = true;
                i += 1;
                continue;
            }
        }
        if let Some((local, _remote)) = t.split_once(':') {
            if !local.is_empty() {
                if let Some(p) = parse_valid_port(local) {
                    return Some(p);
                }
            }
        } else if let Some(p) = parse_valid_port(t) {
            return Some(p);
        }
        i += 1;
    }
    None
}

fn extract_ssh_tunnel_port(args: &[&ShellToken]) -> Option<u16> {
    let mut i = 0;
    while i < args.len() {
        let t = args[i].text.as_str();
        let l_spec = if t == "-L" {
            i += 1;
            args.get(i).map(|v| v.text.as_str())
        } else {
            t.strip_prefix("-L")
        };
        if let Some(spec) = l_spec {
            let parts: Vec<&str> = spec.split(':').collect();
            let local_part = match parts.len() {
                3 => Some(parts[0]),
                4 => Some(parts[1]),
                _ => None,
            };
            if let Some(lp) = local_part.and_then(parse_valid_port) {
                return Some(lp);
            }
            i += 1;
            continue;
        }

        let d_spec = if t == "-D" {
            i += 1;
            args.get(i).map(|v| v.text.as_str())
        } else {
            t.strip_prefix("-D")
        };
        if let Some(spec) = d_spec {
            if let Some(dp) = parse_host_or_port(spec) {
                return Some(dp);
            }
        }
        i += 1;
    }
    None
}

fn extract_socat_listen_port(args: &[&ShellToken]) -> Option<u16> {
    for a in args {
        let upper = a.text.to_ascii_uppercase();
        for prefix in [
            "TCP-LISTEN:",
            "TCP4-LISTEN:",
            "TCP6-LISTEN:",
            "UDP-LISTEN:",
            "UDP4-LISTEN:",
            "UDP6-LISTEN:",
        ] {
            if let Some(rest) = upper.strip_prefix(prefix) {
                let port_tok = rest.split(',').next().unwrap_or(rest);
                if let Some(p) = parse_valid_port(port_tok) {
                    return Some(p);
                }
            }
        }
    }
    None
}

fn extract_nc_listen_port(args: &[&ShellToken]) -> Option<u16> {
    let mut has_listen = false;
    for a in args {
        let t = a.text.as_str();
        if t == "--listen" || (t.starts_with('-') && !t.starts_with("--") && t[1..].contains('l')) {
            has_listen = true;
        }
    }
    if !has_listen {
        return None;
    }
    if let Some(p) = extract_flag_port(args, &["-p", "--port"]) {
        return Some(p);
    }
    for a in args.iter().rev() {
        if !a.text.starts_with('-') {
            if let Some(p) = parse_valid_port(&a.text) {
                return Some(p);
            }
        }
    }
    None
}

fn extract_flag_port(args: &[&ShellToken], flags: &[&str]) -> Option<u16> {
    for (i, a) in args.iter().enumerate() {
        let t = a.text.as_str();
        for flag in flags {
            if t == *flag {
                if let Some(next_tok) = args.get(i + 1) {
                    if let Some(p) = parse_host_or_port(&next_tok.text) {
                        return Some(p);
                    }
                }
            } else if let Some(rest) = t.strip_prefix(flag) {
                if let Some(val) = rest.strip_prefix('=') {
                    if let Some(p) = parse_host_or_port(val) {
                        return Some(p);
                    }
                } else if !flag.starts_with("--") && !rest.is_empty() {
                    if let Some(p) = parse_host_or_port(rest) {
                        return Some(p);
                    }
                }
            }
        }
    }
    None
}

fn parse_valid_port(s: &str) -> Option<u16> {
    let trimmed = s.trim().trim_end_matches("/tcp").trim_end_matches("/udp");
    let port = trimmed.parse::<u16>().ok()?;
    if port >= 1 {
        Some(port)
    } else {
        None
    }
}

fn parse_host_or_port(s: &str) -> Option<u16> {
    let tail = s.rsplit(':').next().unwrap_or(s);
    parse_valid_port(tail)
}

fn parse_url_or_host_port(s: &str) -> Option<u16> {
    let no_scheme = s
        .trim()
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or_else(|| s.trim());
    let authority = no_scheme.split('/').next().unwrap_or(no_scheme);
    if !authority.contains(':') {
        return None;
    }
    parse_host_or_port(authority)
}

fn parse_docker_publish_host_port(spec: &str) -> Option<u16> {
    let clean = spec
        .trim()
        .trim_end_matches("/tcp")
        .trim_end_matches("/udp");
    let parts: Vec<&str> = clean.split(':').collect();
    match parts.len() {
        1 => parse_valid_port(parts[0]),
        2 => parse_valid_port(parts[0]),
        3 => parse_valid_port(parts[1]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toks(parts: &[&str]) -> Vec<ShellToken> {
        parts
            .iter()
            .map(|s| ShellToken::new_unquoted(s.to_string()))
            .collect()
    }

    fn run(cmd: &str, args: &[&str], env_port: Option<u16>) -> Option<u16> {
        let storage = toks(args);
        let refs: Vec<&ShellToken> = storage.iter().collect();
        extract_segment_listen_port(cmd, &refs, env_port)
    }

    #[test]
    fn test_allowlist_servers_and_tunnels() {
        assert_eq!(run("python3", &["manage.py", "runserver", "18080"], None), Some(18080));
        assert_eq!(run("python3", &["manage.py", "runserver", "0.0.0.0:18081"], None), Some(18081));
        assert_eq!(run("python3", &["-m", "http.server", "18082"], None), Some(18082));
        assert_eq!(run("cargo", &["run", "-p", "agent-body", "--", "--port", "18083"], None), Some(18083));
        assert_eq!(run("cargo", &["run", "-p", "18083"], None), None);
        assert_eq!(run("kubectl", &["port-forward", "svc/web", "18084:80"], None), Some(18084));
        assert_eq!(run("ssh", &["-L", "18085:127.0.0.1:80", "user@host"], None), Some(18085));
        assert_eq!(run("ssh", &["-D", "18086", "user@host"], None), Some(18086));
        assert_eq!(run("socat", &["TCP-LISTEN:18087,fork", "TCP:127.0.0.1:80"], None), Some(18087));
        assert_eq!(run("go", &["run", ".", "--addr", ":18088"], None), Some(18088));
        assert_eq!(run("streamlit", &["run", "app.py", "--server.port", "18089"], None), Some(18089));
        assert_eq!(run("dotnet", &["run", "--urls", "http://0.0.0.0:18090"], None), Some(18090));
        assert_eq!(run("nc", &["-lk", "18091"], None), Some(18091));
        assert_eq!(run("php", &["-S", "127.0.0.1:18092"], None), Some(18092));
        assert_eq!(run("docker", &["run", "-p", "18093:80", "nginx"], None), Some(18093));
        assert_eq!(run("npm", &["run", "dev"], Some(18094)), Some(18094));
    }

    #[test]
    fn test_client_commands_never_false_positive() {
        assert_eq!(run("pg_dump", &["-h", "127.0.0.1", "-p", "15433", "postgres"], None), None);
        assert_eq!(run("ps", &["-p", "1234"], None), None);
        assert_eq!(run("patch", &["-p1", "-i", "foo.patch"], None), None);
        assert_eq!(run("ssh", &["-p", "2222", "user@host"], None), None);
        assert_eq!(run("nc", &["127.0.0.1", "18080"], None), None);
        assert_eq!(run("docker-compose", &["ps"], None), None);
        assert_eq!(run("custom_tool", &["-p", "18080"], None), None);
        assert_eq!(run("npm", &["install"], Some(18080)), None);
    }
}
