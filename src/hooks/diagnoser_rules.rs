use std::path::Path;
use std::sync::OnceLock;
use std::time::Instant;

use regex::Regex;
use serde_json::Value;

use crate::storage::Storage;

use super::diagnoser::FailureRecoveryPrescription;

const MAX_LINE_COUNT_BYTES: u64 = 256 * 1024;

const NOISE_BASENAMES: &[&str] = &[
    "file", "path", "dir", "tmp", "bin", "usr", "root", "var", "etc", "opt", "lib", "dev", "sys",
    "proc", "home", "src", "app", "out", "log", "logs", "data", "test", "tests", "none", "null",
    "true", "false",
];

pub(super) fn diagnose_extended_rules(
    storage: &Storage,
    tool_name: &str,
    args: &Value,
    err_lower: &str,
    combined_err: &str,
    t0: Instant,
) -> Option<FailureRecoveryPrescription> {
    if let Some(rx) = diagnose_edit_target_mismatch(tool_name, args, err_lower, t0) {
        return Some(rx);
    }
    if let Some(rx) = diagnose_path_not_found(storage, args, err_lower, combined_err, t0) {
        return Some(rx);
    }
    if let Some(rx) = diagnose_git_ssh_auth_failed(err_lower, t0) {
        return Some(rx);
    }
    if let Some(rx) = diagnose_output_truncated(tool_name, err_lower, t0) {
        return Some(rx);
    }
    if let Some(rx) = diagnose_command_canceled_or_timeout(tool_name, err_lower, t0) {
        return Some(rx);
    }
    if let Some(rx) = diagnose_agent_body_not_initialized(err_lower, t0) {
        return Some(rx);
    }
    if let Some(rx) = diagnose_config_toml_parse_error(err_lower, t0) {
        return Some(rx);
    }
    if let Some(rx) = diagnose_shell_quote_syntax_error(err_lower, t0) {
        return Some(rx);
    }
    if let Some(rx) = diagnose_cli_usage_error(err_lower, t0) {
        return Some(rx);
    }
    if let Some(rx) = diagnose_local_http_auth_or_curl_error(args, err_lower, t0) {
        return Some(rx);
    }
    if let Some(rx) = diagnose_sqlite_schema_or_sql_error(err_lower, t0) {
        return Some(rx);
    }
    if let Some(rx) = diagnose_python_inline_script_error(args, err_lower, t0) {
        return Some(rx);
    }
    if let Some(rx) = diagnose_python_module_not_found(args, err_lower, t0) {
        return Some(rx);
    }
    if let Some(rx) = diagnose_permission_denied(err_lower, t0) {
        return Some(rx);
    }
    if let Some(rx) = diagnose_rust_env_or_import_error(err_lower, t0) {
        return Some(rx);
    }
    if let Some(rx) = diagnose_playwright_timeout_or_locator_error(err_lower, t0) {
        return Some(rx);
    }
    if let Some(rx) = diagnose_claude_auto_mode_unchecked(err_lower, t0) {
        return Some(rx);
    }
    if let Some(rx) = diagnose_python_script_traceback(args, err_lower, t0) {
        return Some(rx);
    }
    if let Some(rx) = diagnose_make_target_failed(err_lower, t0) {
        return Some(rx);
    }
    None
}

fn diagnose_edit_target_mismatch(
    tool_name: &str,
    args: &Value,
    err_lower: &str,
    t0: Instant,
) -> Option<FailureRecoveryPrescription> {
    let tool_lower = tool_name.trim().to_ascii_lowercase();
    let is_edit_tool = tool_lower.contains("edit") || tool_lower.contains("replace");
    let exact_phrase = err_lower.contains("target content not found")
        || err_lower.contains("no edits were applied")
        || err_lower.contains("not found in the file")
        || err_lower.contains("multiple occurrences")
        || err_lower.contains("target string not found")
        || err_lower.contains("target not found")
        || err_lower.contains("overlapping")
        || err_lower.contains("is inside edit");
    let tool_scoped_phrase = is_edit_tool
        && (err_lower.contains("target")
            || err_lower.contains("mismatch")
            || err_lower.contains("not found")
            || err_lower.contains("no edits"));

    if !exact_phrase && !tool_scoped_phrase {
        return None;
    }

    let path = args
        .get("Path")
        .or_else(|| args.get("path"))
        .or_else(|| args.get("file_path"))
        .or_else(|| args.get("TargetFile"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("");

    let is_overlap = err_lower.contains("overlapping") || err_lower.contains("is inside edit");
    let is_multiple = err_lower.contains("multiple occurrences");

    let (file_hint, file_stat_action) = if !path.is_empty() {
        let p = Path::new(path);
        if let Ok(meta) = std::fs::metadata(p) {
            let size_bytes = meta.len();
            let mtime_note = meta
                .modified()
                .ok()
                .map(|t| {
                    let dt: chrono::DateTime<chrono::Utc> = t.into();
                    format!(", mtime={}", dt.format("%H:%M:%S"))
                })
                .unwrap_or_default();
            if size_bytes <= MAX_LINE_COUNT_BYTES {
                let lines = count_lines_fast(p).unwrap_or(0);
                let desc = format!("{} 字节, {} 行", size_bytes, lines);
                (
                    format!("文件当前存在（{}{}）", desc, mtime_note),
                    Some(format!("目标文件 `{}` 当前状态：{}", path, desc)),
                )
            } else {
                let desc = format!("{} 字节（>256KB，已跳过快速行数统计）", size_bytes);
                (
                    format!("文件当前存在（{}{}）", desc, mtime_note),
                    Some(format!("目标文件 `{}` 当前状态：{}", path, desc)),
                )
            }
        } else {
            (
                "目标文件当前不存在或路径已变更".to_string(),
                Some(format!("目标文件 `{}` 当前在磁盘不可读，请先核实路径", path)),
            )
        }
    } else {
        ("未提供目标文件路径".to_string(), None)
    };

    let root_cause = if is_overlap {
        format!("提交的编辑区间存在重叠导致整批未应用（{}）", file_hint)
    } else if is_multiple {
        format!("目标文本在文件中命中多处，无法唯一定位替换（{}）", file_hint)
    } else {
        format!("目标文本与文件当前内容不一致导致替换未命中（{}）", file_hint)
    };

    let mut actions = Vec::new();
    if let Some(stat_action) = file_stat_action {
        actions.push(stat_action);
    }
    actions.push(
        "已自动失效 ReadLedger 该文件读缓存，请先用 `rg -n` 定位行号，再用带 `StartLine`/`EndLine` 的 `read_file` 核对精确上下文后重试编辑".to_string(),
    );
    if is_overlap {
        actions.push("检测到重叠的 Edits 区间：请合并相邻编辑为单条 edit 或分两次调用".to_string());
    }
    if is_multiple {
        actions.push("目标文本不唯一：请在 Target 中多包含上下 2~3 行上下文后再提交".to_string());
    }

    Some(FailureRecoveryPrescription {
        failure_kind: "EDIT_TARGET_MISMATCH".to_string(),
        target: if path.is_empty() {
            tool_name.trim().to_string()
        } else {
            format!("file:{}", path)
        },
        root_cause,
        recovery_actions: actions,
        lease_downgraded: false,
        elapsed_us: t0.elapsed().as_micros(),
    })
}

fn diagnose_path_not_found(
    storage: &Storage,
    args: &Value,
    err_lower: &str,
    combined_err: &str,
    t0: Instant,
) -> Option<FailureRecoveryPrescription> {
    if !(err_lower.contains("no such file or directory")
        || err_lower.contains("enoent")
        || err_lower.contains("cannot find the path")
        || err_lower.contains("does not exist"))
    {
        return None;
    }

    let missing_path = extract_missing_path(args, combined_err);
    let basename = missing_path
        .as_deref()
        .and_then(extract_valid_basename);

    let mut candidates: Vec<String> = Vec::new();
    if let Some(ref name) = basename {
        if let Ok(hits) = storage.search_assets_fts(name, 5) {
            let mut seen = std::collections::HashSet::new();
            for asset in hits {
                if asset.status == "active"
                    && Path::new(&asset.path).exists()
                    && seen.insert(asset.path.clone())
                {
                    candidates.push(asset.path);
                    if candidates.len() >= 3 {
                        break;
                    }
                }
            }
        }
    }

    let mut actions = Vec::new();
    if !candidates.is_empty() {
        actions.push(format!(
            "Body 活跃资产账本中命中 {} 个实际存在的候选路径（请核对后重试）：{}",
            candidates.len(),
            candidates.join(" | ")
        ));
    } else if let Some(ref name) = basename {
        actions.push(format!(
            "未在 Body 资产账本中找到 `{}` 的活跃路径，请调用 `body_asset_search(query=\"{}\")` 或用 `ls` / `find` 核实目录结构",
            name, name
        ));
    } else {
        actions.push(
            "请调用 `body_asset_search` 或使用 `ls` 核实目标路径是否已移动、重命名或拼写有误"
                .to_string(),
        );
    }

    let target = match missing_path {
        Some(ref p) => format!("path:{}", p),
        None => "path:unknown".to_string(),
    };
    let root_cause = match missing_path {
        Some(ref p) => format!("目标路径 `{}` 不存在或已迁移/重命名", p),
        None => "目标文件或目录不存在 (ENOENT / No such file or directory)".to_string(),
    };

    Some(FailureRecoveryPrescription {
        failure_kind: "PATH_NOT_FOUND".to_string(),
        target,
        root_cause,
        recovery_actions: actions,
        lease_downgraded: false,
        elapsed_us: t0.elapsed().as_micros(),
    })
}

fn diagnose_git_ssh_auth_failed(
    err_lower: &str,
    t0: Instant,
) -> Option<FailureRecoveryPrescription> {
    if !(err_lower.contains("permission denied (publickey)")
        || err_lower.contains("could not read from remote repository")
        || err_lower.contains("host key verification failed"))
    {
        return None;
    }

    let is_host_key = err_lower.contains("host key verification failed");
    let mut actions = vec![
        "检查 SSH Agent 是否已加载密钥：`ssh-add -l`，必要时执行 `ssh-add <key_path>`".to_string(),
        "核对仓库远端与 SSH/代理配置：`git remote -v` 及 `~/.ssh/config`（含 ProxyCommand/IdentityFile）".to_string(),
    ];
    if is_host_key {
        actions.push(
            "检测到主机指纹校验失败：请核实远端指纹真实性后更新 `~/.ssh/known_hosts`".to_string(),
        );
    }
    actions.push("若当前非交互环境无法读取密钥口令，请改用交互终端或已授权凭据方式推送".to_string());

    Some(FailureRecoveryPrescription {
        failure_kind: "GIT_SSH_AUTH_FAILED".to_string(),
        target: "git:ssh_auth".to_string(),
        root_cause: if is_host_key {
            "Git SSH 主机密钥指纹校验失败，连接被终止".to_string()
        } else {
            "Git SSH 公钥认证失败或远端仓库不可读".to_string()
        },
        recovery_actions: actions,
        lease_downgraded: false,
        elapsed_us: t0.elapsed().as_micros(),
    })
}

fn diagnose_output_truncated(
    tool_name: &str,
    err_lower: &str,
    t0: Instant,
) -> Option<FailureRecoveryPrescription> {
    if !(err_lower.contains("output was truncated due to being too long")
        || err_lower.contains("exceeded maximum output")
        || err_lower.contains("output truncated"))
    {
        return None;
    }

    Some(FailureRecoveryPrescription {
        failure_kind: "OUTPUT_TRUNCATED".to_string(),
        target: format!("tool:{}", tool_name.trim()),
        root_cause: "工具输出超过长度上限被截断，可能导致关键报错信息丢失".to_string(),
        recovery_actions: vec![
            "改用 `agent-body distill --kind build_test --max-lines 120 --shell '<cmd>'` 蒸馏提取关键错误摘要".to_string(),
            "或为命令追加管道 `| tail -n 80` / `| head -n 80`，先用 `rg -n` 定位行号再精准读取".to_string(),
            "为构建/安装/测试命令添加静默参数（如 `--quiet`、`--no-progress`）以控制输出体量".to_string(),
        ],
        lease_downgraded: false,
        elapsed_us: t0.elapsed().as_micros(),
    })
}

fn diagnose_command_canceled_or_timeout(
    tool_name: &str,
    err_lower: &str,
    t0: Instant,
) -> Option<FailureRecoveryPrescription> {
    if !(err_lower.contains("context canceled")
        || err_lower.contains("deadline exceeded")
        || err_lower.contains("timed out")
        || err_lower.contains("terminated by a signal"))
    {
        return None;
    }

    Some(FailureRecoveryPrescription {
        failure_kind: "COMMAND_CANCELED_OR_TIMEOUT".to_string(),
        target: format!("tool:{}", tool_name.trim()),
        root_cause: "命令或工具调用因超时、信号中断或上下文取消而终止".to_string(),
        recovery_actions: vec![
            "缩小测试或扫描范围：单测按用例名过滤，检索限定到具体子目录避免全仓/全盘扫描".to_string(),
            "如确需长耗时执行，请改用异步后台运行并设置合理的超时与通知时间".to_string(),
            "排查是否存在无超时网络请求、死锁等待或交互式stdin阻塞".to_string(),
        ],
        lease_downgraded: false,
        elapsed_us: t0.elapsed().as_micros(),
    })
}

fn diagnose_agent_body_not_initialized(
    err_lower: &str,
    t0: Instant,
) -> Option<FailureRecoveryPrescription> {
    if !(err_lower.contains("agent body 尚未初始化")
        || (err_lower.contains("未找到") && err_lower.contains("config.toml")))
    {
        return None;
    }

    Some(FailureRecoveryPrescription {
        failure_kind: "AGENT_BODY_NOT_INITIALIZED".to_string(),
        target: "config:agent-body".to_string(),
        root_cause: "Agent Body 尚未完成初始化或未找到有效的 config.toml 配置文件".to_string(),
        recovery_actions: vec![
            "运行 `agent-body init` 初始化默认配置与状态目录（`~/.agent-body/`）".to_string(),
            "若使用自定义状态目录，请先设置环境变量 `AGENT_BODY_CONFIG=<config.toml path>` 后重试".to_string(),
        ],
        lease_downgraded: false,
        elapsed_us: t0.elapsed().as_micros(),
    })
}

fn contains_standalone_word(text: &str, word: &str) -> bool {
    let bytes = text.as_bytes();
    let mut start = 0usize;
    while let Some(rel) = text[start..].find(word) {
        let abs = start + rel;
        let end = abs + word.len();
        let left_ok = abs == 0 || !bytes[abs - 1].is_ascii_alphanumeric();
        let right_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = abs + word.len();
    }
    false
}

fn diagnose_config_toml_parse_error(
    err_lower: &str,
    t0: Instant,
) -> Option<FailureRecoveryPrescription> {
    let explicit_toml_err = err_lower.contains("解析配置文件 toml 失败")
        || err_lower.contains("toml parse error")
        || err_lower.contains("invalid toml")
        || err_lower.contains("toml deserializ")
        || err_lower.contains("toml edit");
    let structured_expected = contains_standalone_word(err_lower, "expected")
        && (err_lower.contains("config.toml") || err_lower.contains(".toml"))
        && !err_lower.contains("traceback (most recent call last)")
        && !err_lower.contains("syntaxerror:")
        && !err_lower.contains("unexpected eof while looking for matching");
    if !(explicit_toml_err || structured_expected) {
        return None;
    }

    Some(FailureRecoveryPrescription {
        failure_kind: "CONFIG_TOML_PARSE_ERROR".to_string(),
        target: "config:toml".to_string(),
        root_cause: "TOML 配置文件语法错误或字段格式不合法，导致解析失败".to_string(),
        recovery_actions: vec![
            "检查报错指明的行号与配置文件路径下的 TOML 语法（引号、逗号、表头与类型匹配）".to_string(),
            "确认环境变量 `AGENT_BODY_CONFIG` 是否指向预期的 `config.toml` 文件".to_string(),
        ],
        lease_downgraded: false,
        elapsed_us: t0.elapsed().as_micros(),
    })
}

fn diagnose_shell_quote_syntax_error(
    err_lower: &str,
    t0: Instant,
) -> Option<FailureRecoveryPrescription> {
    if !(err_lower.contains("unexpected eof while looking for matching")
        || err_lower.contains("unterminated quoted string")
        || err_lower.contains("syntax error: unexpected end of file"))
    {
        return None;
    }

    Some(FailureRecoveryPrescription {
        failure_kind: "SHELL_QUOTE_SYNTAX_ERROR".to_string(),
        target: "shell:quoting".to_string(),
        root_cause: "Shell 引号未闭合或转义冲突".to_string(),
        recovery_actions: vec![
            "改用单引号 heredoc `python3 - <<'PY' ... PY` 或临时脚本，避免多层引号转义".to_string(),
        ],
        lease_downgraded: false,
        elapsed_us: t0.elapsed().as_micros(),
    })
}

fn diagnose_cli_usage_error(err_lower: &str, t0: Instant) -> Option<FailureRecoveryPrescription> {
    if !(err_lower.contains("usage: ")
        || err_lower.contains("unrecognized arguments")
        || err_lower.contains("unrecognized subcommand")
        || err_lower.contains("unexpected argument")
        || err_lower.contains("unexpected subcommand")
        || err_lower.contains("invalid value '")
        || err_lower.contains("unknown flag")
        || err_lower.contains("unknown option")
        || err_lower.contains("illegal option")
        || err_lower.contains("the following arguments are required"))
    {
        return None;
    }

    Some(FailureRecoveryPrescription {
        failure_kind: "CLI_USAGE_ERROR".to_string(),
        target: "cli:usage".to_string(),
        root_cause: "命令行参数名、子命令或必填参数与工具实际接口不匹配".to_string(),
        recovery_actions: vec![
            "先运行 `<command> --help` 确认受支持的 flags/子命令与必填参数后再重试（勿凭印象猜测 CLI 参数）".to_string(),
        ],
        lease_downgraded: false,
        elapsed_us: t0.elapsed().as_micros(),
    })
}

fn diagnose_local_http_auth_or_curl_error(
    args: &Value,
    err_lower: &str,
    t0: Instant,
) -> Option<FailureRecoveryPrescription> {
    let cmd_lower = args
        .get("CommandLine")
        .or_else(|| args.get("command"))
        .or_else(|| args.get("cmd"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_curl = err_lower.contains("curl")
        || cmd_lower.contains("curl")
        || err_lower.contains("exited with code 22");
    let is_http_fail = err_lower.contains("401")
        || err_lower.contains("403")
        || err_lower.contains("unauthorized")
        || err_lower.contains("code 22")
        || err_lower.contains("code 7")
        || err_lower.contains("exit_code=7")
        || err_lower.contains("failed to connect");
    if !(is_curl && is_http_fail) {
        return None;
    }

    Some(FailureRecoveryPrescription {
        failure_kind: "LOCAL_HTTP_AUTH_OR_CURL_ERROR".to_string(),
        target: "http:local".to_string(),
        root_cause: "本地 HTTP/curl 请求鉴权失败（401/403）或返回 HTTP 错误/连接异常".to_string(),
        recovery_actions: vec![
            "访问本地 `127.0.0.1:8756` API 时请从 `~/.agent-body/config.toml` 读取并附加 `Authorization: Bearer <token>` 请求头（严禁打印明文 token）".to_string(),
            "若非鉴权问题，请执行 `curl -i` 查看响应头与状态码，或用 `systemctl is-active` / `body_port_check` 排查目标服务健康状态".to_string(),
        ],
        lease_downgraded: false,
        elapsed_us: t0.elapsed().as_micros(),
    })
}

fn diagnose_sqlite_schema_or_sql_error(
    err_lower: &str,
    t0: Instant,
) -> Option<FailureRecoveryPrescription> {
    let has_missing_schema = err_lower.contains("no such column:")
        || err_lower.contains("no such table:");
    let has_sql_parse_error = err_lower.contains("parse error")
        && (err_lower.contains("sqlite")
            || err_lower.contains("select")
            || err_lower.contains("pragma"));
    if !(has_missing_schema || has_sql_parse_error) {
        return None;
    }

    Some(FailureRecoveryPrescription {
        failure_kind: "SQLITE_SCHEMA_OR_SQL_ERROR".to_string(),
        target: "sqlite:schema_sql".to_string(),
        root_cause: "SQLite 查询引用了不存在的表/列名，或存在 SQL 语法解析错误".to_string(),
        recovery_actions: vec![
            "先运行 `sqlite3 <db> \".tables\"` 确认真实表名，再用 `sqlite3 <db> \"PRAGMA table_info(<table>);\"` 核对列名后重新查询".to_string(),
            "若为 parse error，请检查引号、逗号与 SQL 关键字拼写，必要时改用单引号 heredoc 传入 SQL".to_string(),
        ],
        lease_downgraded: false,
        elapsed_us: t0.elapsed().as_micros(),
    })
}

fn diagnose_python_inline_script_error(
    args: &Value,
    err_lower: &str,
    t0: Instant,
) -> Option<FailureRecoveryPrescription> {
    let cmd_lower = args
        .get("CommandLine")
        .or_else(|| args.get("command"))
        .or_else(|| args.get("cmd"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_inline_py =
        err_lower.contains("file \"<string>\"") || err_lower.contains("file \"<stdin>\"");
    let is_adhoc_py_tb = err_lower.contains("traceback (most recent call last):")
        && (err_lower.contains("syntaxerror:")
            || err_lower.contains("indentationerror:")
            || err_lower.contains("jsondecodeerror"));
    let is_inline_py_cmd = cmd_lower.contains("python3 -")
        || cmd_lower.contains("python -")
        || cmd_lower.contains("python3 -c")
        || cmd_lower.contains("python -c");
    let is_truncated_py_stdlib_tail = (err_lower.contains("file \"/usr/lib/python")
        || err_lower.contains("json.decoder.jsondecodeerror:"))
        && (err_lower.contains("jsondecodeerror")
            || err_lower.contains("syntaxerror:")
            || err_lower.contains("keyerror:")
            || err_lower.contains("typeerror:")
            || err_lower.contains("valueerror:"));
    if !(is_inline_py || is_adhoc_py_tb || is_inline_py_cmd || is_truncated_py_stdlib_tail) {
        return None;
    }
    if err_lower.contains("pytest")
        || err_lower.contains("unittest")
        || cmd_lower.contains("pytest")
        || cmd_lower.contains("unittest")
    {
        return None;
    }
    let has_py_err = (is_inline_py && err_lower.contains("traceback (most recent call last):"))
        || err_lower.contains("syntaxerror:")
        || err_lower.contains("indentationerror:")
        || err_lower.contains("nameerror:")
        || err_lower.contains("attributeerror:")
        || err_lower.contains("valueerror:")
        || err_lower.contains("indexerror:")
        || err_lower.contains("keyerror:")
        || err_lower.contains("typeerror:")
        || err_lower.contains("jsondecodeerror")
        || err_lower.contains("runtimeerror:")
        || err_lower.contains("assertionerror:")
        || err_lower.contains("oserror:")
        || err_lower.contains("filenotfounderror:")
        || err_lower.contains("unicodedecodeerror:")
        || err_lower.contains("zerodivisionerror:");
    if !has_py_err {
        return None;
    }

    Some(FailureRecoveryPrescription {
        failure_kind: "PYTHON_INLINE_SCRIPT_ERROR".to_string(),
        target: "python:inline_script".to_string(),
        root_cause: "Python 内联脚本（`-c` 或 stdin）发生语法、类型、键缺失或 JSON 解析错误".to_string(),
        recovery_actions: vec![
            "改用单引号 heredoc `python3 - <<'PY' ... PY` 避免 Shell 引号转义冲突".to_string(),
            "对 JSON 字段使用 `.get()` 防御读取，并在 `json.loads()` 前校验输入非空与格式".to_string(),
        ],
        lease_downgraded: false,
        elapsed_us: t0.elapsed().as_micros(),
    })
}

fn diagnose_python_module_not_found(
    args: &Value,
    err_lower: &str,
    t0: Instant,
) -> Option<FailureRecoveryPrescription> {
    if !(err_lower.contains("modulenotfounderror: no module named")
        || err_lower.contains("importerror: cannot import name"))
    {
        return None;
    }
    let cmd_lower = args
        .get("CommandLine")
        .or_else(|| args.get("command"))
        .or_else(|| args.get("cmd"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if err_lower.contains("pytest")
        || err_lower.contains("unittest")
        || cmd_lower.contains("pytest")
        || cmd_lower.contains("unittest")
    {
        return None;
    }

    Some(FailureRecoveryPrescription {
        failure_kind: "PYTHON_MODULE_NOT_FOUND".to_string(),
        target: "python:module".to_string(),
        root_cause: "Python 模块缺失或导入名称不匹配，可能使用了错误的解释器/虚拟环境".to_string(),
        recovery_actions: vec![
            "核对当前 Python/venv：`which python3` 与 `pip list`，必要时激活 venv 或安装缺失包".to_string(),
        ],
        lease_downgraded: false,
        elapsed_us: t0.elapsed().as_micros(),
    })
}

fn diagnose_permission_denied(
    err_lower: &str,
    t0: Instant,
) -> Option<FailureRecoveryPrescription> {
    if !err_lower.contains("permission denied")
        || err_lower.contains("publickey")
        || err_lower.contains("could not read from remote repository")
    {
        return None;
    }

    Some(FailureRecoveryPrescription {
        failure_kind: "PERMISSION_DENIED".to_string(),
        target: "fs:permission".to_string(),
        root_cause: "文件或目录访问权限不足（Permission denied）".to_string(),
        recovery_actions: vec![
            "用 `ls -la` 检查目标权限与属主；若为脚本请执行 `chmod +x <path>` 后重试".to_string(),
        ],
        lease_downgraded: false,
        elapsed_us: t0.elapsed().as_micros(),
    })
}

fn diagnose_rust_env_or_import_error(
    err_lower: &str,
    t0: Instant,
) -> Option<FailureRecoveryPrescription> {
    if !(err_lower.contains("error[e0432]")
        || err_lower.contains("error[e0433]")
        || err_lower.contains("error[e0382]")
        || err_lower.contains("failed to select a version for")
        || err_lower.contains("no matching package named"))
    {
        return None;
    }

    Some(FailureRecoveryPrescription {
        failure_kind: "RUST_ENV_OR_IMPORT_ERROR".to_string(),
        target: "rust:env_import".to_string(),
        root_cause: "Rust 导入路径、依赖解析或所有权移动错误".to_string(),
        recovery_actions: vec![
            "E0432/E0433: 核对 `use` 路径与 feature；依赖错: 查 Cargo.toml/版本；E0382: 改用借用或 clone".to_string(),
        ],
        lease_downgraded: false,
        elapsed_us: t0.elapsed().as_micros(),
    })
}

fn diagnose_playwright_timeout_or_locator_error(
    err_lower: &str,
    t0: Instant,
) -> Option<FailureRecoveryPrescription> {
    let is_pw = err_lower.contains("playwright");
    let is_pw_err = err_lower.contains("timeouterror")
        || err_lower.contains("waiting until \"networkidle\"")
        || err_lower.contains("waiting for element to be visible")
        || err_lower.contains("element is not visible");
    if !(is_pw && is_pw_err) {
        return None;
    }
    let (root_cause, action) = if err_lower.contains("networkidle") {
        (
            "Playwright 页面加载等待 networkidle 超时（SSE/长连接页面不会进入 networkidle）",
            "将 page.goto(..., wait_until=\"networkidle\") 改为 wait_until=\"domcontentloaded\" 并配合 page.wait_for_selector(...) 等待关键 DOM",
        )
    } else {
        (
            "Playwright 定位器等待元素可见或交互超时",
            "确认目标页签/面板已切换激活且 DOM 已挂载（使用 wait_for_selector(..., state=\"visible\")），勿原样重复 click()",
        )
    };
    Some(FailureRecoveryPrescription {
        failure_kind: "PLAYWRIGHT_TIMEOUT_OR_LOCATOR_ERROR".to_string(),
        target: "playwright:browser".to_string(),
        root_cause: root_cause.to_string(),
        recovery_actions: vec![action.to_string()],
        lease_downgraded: false,
        elapsed_us: t0.elapsed().as_micros(),
    })
}

fn diagnose_claude_auto_mode_unchecked(
    err_lower: &str,
    t0: Instant,
) -> Option<FailureRecoveryPrescription> {
    if !(err_lower.contains("auto_mode_unchecked")
        || err_lower.contains("auto mode could not check")
        || err_lower.contains("auto mode can't check"))
    {
        return None;
    }
    Some(FailureRecoveryPrescription {
        failure_kind: "CLAUDE_AUTO_MODE_UNCHECKED".to_string(),
        target: "claude:permission_mode".to_string(),
        root_cause: "无头 Claude Code 的 Auto mode 分类器未放行部分工具动作，导致命令返回非零退出码".to_string(),
        recovery_actions: vec![
            "改用显式 `--permission-mode plan` / `--allowedTools`，或将只读排查改由 `Read`/`Grep` 工具完成以避开 Auto mode 的 Bash 拦截".to_string(),
        ],
        lease_downgraded: false,
        elapsed_us: t0.elapsed().as_micros(),
    })
}

fn diagnose_python_script_traceback(
    args: &Value,
    err_lower: &str,
    t0: Instant,
) -> Option<FailureRecoveryPrescription> {
    if !err_lower.contains("traceback (most recent call last):") {
        return None;
    }
    let cmd_lower = args
        .get("CommandLine")
        .or_else(|| args.get("command"))
        .or_else(|| args.get("cmd"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if err_lower.contains("pytest")
        || err_lower.contains("unittest")
        || cmd_lower.contains("pytest")
        || cmd_lower.contains("unittest")
    {
        return None;
    }

    Some(FailureRecoveryPrescription {
        failure_kind: "PYTHON_SCRIPT_RUNTIME_ERROR".to_string(),
        target: "python:script_runtime".to_string(),
        root_cause: "Python 脚本运行期抛出未捕获异常（Traceback）".to_string(),
        recovery_actions: vec![
            "检查 Traceback 底部异常类型与触发行号，定位缺失键/属性、类型不匹配或外部超时后再修改脚本".to_string(),
            "勿原样重复执行同一脚本，必要时用单引号 heredoc 或最小复现用例验证修复".to_string(),
        ],
        lease_downgraded: false,
        elapsed_us: t0.elapsed().as_micros(),
    })
}

fn diagnose_make_target_failed(
    err_lower: &str,
    t0: Instant,
) -> Option<FailureRecoveryPrescription> {
    if !(err_lower.contains("make: *** [")
        || (err_lower.contains("make[") && err_lower.contains("]: *** [")))
    {
        return None;
    }

    Some(FailureRecoveryPrescription {
        failure_kind: "MAKE_TARGET_FAILED".to_string(),
        target: "make:target".to_string(),
        root_cause: "Makefile 目标子任务执行失败（GNU Make 返回 exit 2）".to_string(),
        recovery_actions: vec![
            "查看 `make: *** [...]` 上方紧邻的真实子命令报错并针对该单一目标（如 `make verify-tooling` / `make lint-hygiene`）定向修复复测，避免反复整套重跑".to_string(),
        ],
        lease_downgraded: false,
        elapsed_us: t0.elapsed().as_micros(),
    })
}

fn count_lines_fast(path: &Path) -> Option<usize> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.is_empty() {
        return Some(0);
    }
    let newlines = bytes.iter().filter(|&&b| b == b'\n').count();
    Some(if bytes.last() == Some(&b'\n') {
        newlines
    } else {
        newlines + 1
    })
}

fn extract_missing_path(args: &Value, combined_err: &str) -> Option<String> {
    for key in ["Path", "path", "file_path", "TargetFile", "target"] {
        if let Some(s) = args.get(key).and_then(|v| v.as_str()) {
            let trimmed = s.trim();
            if !trimmed.is_empty() && trimmed.len() <= 260 {
                return Some(trimmed.to_string());
            }
        }
    }

    static QUOTED_RE: OnceLock<Option<Regex>> = OnceLock::new();
    let quoted_re = QUOTED_RE.get_or_init(|| {
        Regex::new(r#"(?i)(?:no such file or directory|enoent|cannot find the path|does not exist)[^\n'"`]{0,24}['"`]([^'"`\n]{1,260})['"`]"#).ok()
    });
    if let Some(re) = quoted_re {
        if let Some(cap) = re.captures(combined_err) {
            if let Some(m) = cap.get(1) {
                let p = m.as_str().trim();
                if !p.is_empty() {
                    return Some(p.to_string());
                }
            }
        }
    }

    static QUOTED_BEFORE_RE: OnceLock<Option<Regex>> = OnceLock::new();
    let quoted_before_re = QUOTED_BEFORE_RE.get_or_init(|| {
        Regex::new(r#"(?i)['"`]([^'"`\n]{1,260})['"`][^\n]{0,24}(?:no such file or directory|enoent|does not exist)"#).ok()
    });
    if let Some(re) = quoted_before_re {
        if let Some(cap) = re.captures(combined_err) {
            if let Some(m) = cap.get(1) {
                let p = m.as_str().trim();
                if !p.is_empty() {
                    return Some(p.to_string());
                }
            }
        }
    }

    static REL_PATH_RE: OnceLock<Option<Regex>> = OnceLock::new();
    let rel_path_re = REL_PATH_RE.get_or_init(|| {
        Regex::new(
            r#"(?i)(?:^|:\s+)((?:[A-Za-z0-9._-]+/)+[A-Za-z0-9._-]*|[A-Za-z0-9._-]+\.[A-Za-z0-9._-]+)\s*:\s*(?:no such file or directory|enoent|does not exist)"#,
        )
        .ok()
    });
    if let Some(re) = rel_path_re {
        if let Some(cap) = re.captures(combined_err) {
            if let Some(m) = cap.get(1) {
                let p = m.as_str().trim();
                if !p.is_empty() {
                    return Some(p.to_string());
                }
            }
        }
    }

    static UNIX_PATH_RE: OnceLock<Option<Regex>> = OnceLock::new();
    let unix_path_re = UNIX_PATH_RE
        .get_or_init(|| Regex::new(r#"(?:^|[\s:'"`(\[])(/[^\s:'"`)\]]{2,260})"#).ok());
    if let Some(re) = unix_path_re {
        if let Some(cap) = re.captures(combined_err) {
            if let Some(m) = cap.get(1) {
                let p = m.as_str().trim_end_matches(['.', ',', ';']);
                if !p.is_empty() {
                    return Some(p.to_string());
                }
            }
        }
    }

    None
}

fn extract_valid_basename(raw_path: &str) -> Option<String> {
    let name = Path::new(raw_path.trim())
        .file_name()
        .and_then(|s| s.to_str())
        .map(str::trim)?;
    if name.len() < 3 {
        return None;
    }
    let lower = name.to_ascii_lowercase();
    if NOISE_BASENAMES.contains(&lower.as_str()) {
        return None;
    }
    Some(name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_ext(err: &str) -> Option<FailureRecoveryPrescription> {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let err_lower = err.to_lowercase();
        diagnose_extended_rules(
            &storage,
            "run_command",
            &serde_json::json!({"command": "test"}),
            &err_lower,
            err,
            Instant::now(),
        )
    }

    #[test]
    fn test_four_new_local_recovery_rules() {
        let rx_init = run_ext("Error: Agent Body 尚未初始化，请先运行 init")
            .expect("AGENT_BODY_NOT_INITIALIZED");
        assert_eq!(rx_init.failure_kind, "AGENT_BODY_NOT_INITIALIZED");
        assert!(rx_init
            .recovery_actions
            .iter()
            .any(|a| a.contains("agent-body init")));

        let rx_init_cfg = run_ext("错误：未找到 /custom/dir/config.toml")
            .expect("AGENT_BODY_NOT_INITIALIZED via config.toml");
        assert_eq!(rx_init_cfg.failure_kind, "AGENT_BODY_NOT_INITIALIZED");

        let rx_toml = run_ext("解析配置文件 TOML 失败: line 12 expected '='")
            .expect("CONFIG_TOML_PARSE_ERROR");
        assert_eq!(rx_toml.failure_kind, "CONFIG_TOML_PARSE_ERROR");
        assert!(rx_toml
            .recovery_actions
            .iter()
            .any(|a| a.contains("AGENT_BODY_CONFIG")));

        let rx_toml_en = run_ext("TOML parse error at line 3, column 1")
            .expect("CONFIG_TOML_PARSE_ERROR en");
        assert_eq!(rx_toml_en.failure_kind, "CONFIG_TOML_PARSE_ERROR");

        let rx_cli = run_ext("citizen_sync.py: error: unrecognized arguments: --check")
            .expect("CLI_USAGE_ERROR");
        assert_eq!(rx_cli.failure_kind, "CLI_USAGE_ERROR");
        assert!(rx_cli
            .recovery_actions
            .iter()
            .any(|a| a.contains("--help")));

        let rx_cli_flag =
            run_ext("Error: unknown flag: --dry-run").expect("CLI_USAGE_ERROR flag");
        assert_eq!(rx_cli_flag.failure_kind, "CLI_USAGE_ERROR");

        let rx_http =
            run_ext("curl: (22) The requested URL returned error: 401 Unauthorized")
                .expect("LOCAL_HTTP_AUTH_OR_CURL_ERROR");
        assert_eq!(rx_http.failure_kind, "LOCAL_HTTP_AUTH_OR_CURL_ERROR");
        assert!(rx_http
            .recovery_actions
            .iter()
            .any(|a| a.contains("127.0.0.1:8756") && a.contains("Authorization: Bearer")));

        let rx_http_22 = run_ext("Command exited with code 22")
            .expect("LOCAL_HTTP_AUTH_OR_CURL_ERROR code 22");
        assert_eq!(rx_http_22.failure_kind, "LOCAL_HTTP_AUTH_OR_CURL_ERROR");
    }

    #[test]
    fn test_extract_missing_path_variants() {
        let empty = serde_json::json!({});
        assert_eq!(
            extract_missing_path(
                &empty,
                "ls: cannot access 'src/cli/': No such file or directory"
            )
            .as_deref(),
            Some("src/cli/")
        );
        assert_eq!(
            extract_missing_path(
                &empty,
                "wc: /root/new/tmp/ab_eval/results_private.jsonl: No such file or directory"
            )
            .as_deref(),
            Some("/root/new/tmp/ab_eval/results_private.jsonl")
        );
        assert_eq!(
            extract_missing_path(
                &empty,
                "rg: src/scanner/asset_search.rs: No such file or directory (os error 2)"
            )
            .as_deref(),
            Some("src/scanner/asset_search.rs")
        );
    }

    #[test]
    fn test_sqlite_schema_and_python_inline_rules() {
        let rx_col = run_ext("Error: in prepare, no such column: foo (1)")
            .expect("SQLITE_SCHEMA_OR_SQL_ERROR column");
        assert_eq!(rx_col.failure_kind, "SQLITE_SCHEMA_OR_SQL_ERROR");
        assert!(rx_col
            .recovery_actions
            .iter()
            .any(|a| a.contains("PRAGMA table_info")));

        let rx_tbl = run_ext("sqlite3.OperationalError: no such table: audit_foo")
            .expect("SQLITE_SCHEMA_OR_SQL_ERROR table");
        assert_eq!(rx_tbl.failure_kind, "SQLITE_SCHEMA_OR_SQL_ERROR");
        assert!(rx_tbl.recovery_actions.iter().any(|a| a.contains(".tables")));

        let rx_parse = run_ext("Parse error near line 1: SELECT * FORM t")
            .expect("SQLITE_SCHEMA_OR_SQL_ERROR parse");
        assert_eq!(rx_parse.failure_kind, "SQLITE_SCHEMA_OR_SQL_ERROR");

        // 非 SQLite parse error 不应误命中
        assert!(run_ext("Parse error: invalid YAML indentation").is_none());

        let rx_py_key = run_ext(
            "Traceback (most recent call last):\n  File \"<string>\", line 1, in <module>\nKeyError: 'items'",
        )
        .expect("PYTHON_INLINE_SCRIPT_ERROR KeyError");
        assert_eq!(rx_py_key.failure_kind, "PYTHON_INLINE_SCRIPT_ERROR");
        assert!(rx_py_key
            .recovery_actions
            .iter()
            .any(|a| a.contains("<<'PY'")));
        assert!(rx_py_key
            .recovery_actions
            .iter()
            .any(|a| a.contains(".get()")));

        let rx_py_syntax = run_ext("  File \"<stdin>\", line 2\nSyntaxError: invalid syntax")
            .expect("PYTHON_INLINE_SCRIPT_ERROR SyntaxError");
        assert_eq!(rx_py_syntax.failure_kind, "PYTHON_INLINE_SCRIPT_ERROR");

        let rx_py_json = run_ext(
            "  File \"<string>\", line 1, in <module>\njson.decoder.JSONDecodeError: Expecting value",
        )
        .expect("PYTHON_INLINE_SCRIPT_ERROR JSONDecodeError");
        assert_eq!(rx_py_json.failure_kind, "PYTHON_INLINE_SCRIPT_ERROR");

        // pytest / unittest TDD 场景不得误伤
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let err_pytest = "pytest failed\n  File \"<string>\", line 1\nKeyError: 'x'";
        assert!(diagnose_extended_rules(
            &storage,
            "run_command",
            &serde_json::json!({"command": "pytest -q"}),
            &err_pytest.to_lowercase(),
            err_pytest,
            Instant::now(),
        )
        .is_none());

        let err_unittest = "  File \"<string>\", line 1\nTypeError: bad arg";
        assert!(diagnose_extended_rules(
            &storage,
            "run_command",
            &serde_json::json!({"command": "python3 -m unittest"}),
            &err_unittest.to_lowercase(),
            err_unittest,
            Instant::now(),
        )
        .is_none());
    }

    #[test]
    fn test_config_toml_false_positive_guard_and_shell_quote_rule() {
        // Python traceback mentioning config.toml with "unexpected" must NOT trigger CONFIG_TOML_PARSE_ERROR
        let py_err = "File \"<string>\", line 1\nSyntaxError: unexpected character reading /tmp/config.toml";
        let rx_py = run_ext(py_err);
        assert!(
            rx_py.as_ref().is_none_or(|r| r.failure_kind != "CONFIG_TOML_PARSE_ERROR"),
            "unexpected CONFIG_TOML_PARSE_ERROR: {:?}",
            rx_py
        );

        // Real TOML parse failure MUST still match
        let real_toml = "解析配置文件 TOML 失败: expected '=' at line 12";
        assert_eq!(
            run_ext(real_toml).expect("real toml err").failure_kind,
            "CONFIG_TOML_PARSE_ERROR"
        );
        let crate_toml = "TOML parse error at line 5, column 1\nexpected key";
        assert_eq!(
            run_ext(crate_toml).expect("crate toml err").failure_kind,
            "CONFIG_TOML_PARSE_ERROR"
        );

        // Bash unmatched quote EOF must match SHELL_QUOTE_SYNTAX_ERROR concisely
        let bash_err = "bash: -c: line 1: unexpected EOF while looking for matching `\"'";
        let rx_sh = run_ext(bash_err).expect("shell quote err");
        assert_eq!(rx_sh.failure_kind, "SHELL_QUOTE_SYNTAX_ERROR");
        assert!(rx_sh.recovery_actions.iter().any(|a| a.contains("<<'PY'")));
        assert!(rx_sh.recovery_actions.join(" ").len() < 200);
    }

    #[test]
    fn test_normal_rust_failures_return_none() {
        assert!(run_ext("Command exited with code 101").is_none());
        assert!(run_ext("running 4 tests\ntest foo::bar ... FAILED").is_none());
        assert!(run_ext("error[E0308]: mismatched types\n  expected `u32`, found `&str`").is_none());
    }

    #[test]
    fn test_r4_dev_error_prescriptions() {
        let rx_py_mod = run_ext("ModuleNotFoundError: No module named 'yaml'")
            .expect("PYTHON_MODULE_NOT_FOUND");
        assert_eq!(rx_py_mod.failure_kind, "PYTHON_MODULE_NOT_FOUND");
        assert!(rx_py_mod.recovery_actions.join(" ").len() < 300);

        let rx_py_imp = run_ext("ImportError: cannot import name 'Foo' from 'bar'")
            .expect("PYTHON_MODULE_NOT_FOUND import");
        assert_eq!(rx_py_imp.failure_kind, "PYTHON_MODULE_NOT_FOUND");
        assert!(rx_py_imp.recovery_actions.join(" ").len() < 300);

        // pytest/unittest commands must be skipped for PYTHON_MODULE_NOT_FOUND.
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let err_mod = "ModuleNotFoundError: No module named 'missing_dep'";
        assert!(diagnose_extended_rules(
            &storage,
            "run_command",
            &serde_json::json!({"command": "pytest -q"}),
            &err_mod.to_lowercase(),
            err_mod,
            Instant::now(),
        )
        .is_none());

        let rx_perm = run_ext("bash: ./deploy.sh: Permission denied")
            .expect("PERMISSION_DENIED");
        assert_eq!(rx_perm.failure_kind, "PERMISSION_DENIED");
        assert!(rx_perm.recovery_actions.join(" ").len() < 300);

        // SSH auth error must still route to GIT_SSH_AUTH_FAILED, not PERMISSION_DENIED.
        let rx_ssh = run_ext("git@github.com: Permission denied (publickey).")
            .expect("GIT_SSH_AUTH_FAILED");
        assert_eq!(rx_ssh.failure_kind, "GIT_SSH_AUTH_FAILED");

        for err in [
            "error[E0432]: unresolved import `crate::foo`",
            "error[E0433]: failed to resolve: use of undeclared crate or module `bar`",
            "error[E0382]: borrow of moved value: `s`",
            "error: failed to select a version for the requirement `serde = \"^99\"`",
            "error: no matching package named `nonexistent_crate` found",
        ] {
            let rx_rs = run_ext(err).expect("RUST_ENV_OR_IMPORT_ERROR");
            assert_eq!(rx_rs.failure_kind, "RUST_ENV_OR_IMPORT_ERROR");
            assert!(rx_rs.recovery_actions.join(" ").len() < 300);
        }
    }

    #[test]
    fn test_wave12_cli_usage_and_python_rules() {
        for err in [
            "error: unrecognized subcommand 'scorecard'",
            "error: invalid value 'foo' for '--window <WINDOW>'",
            "ls: illegal option -- z",
            "error: unknown option '--days'",
        ] {
            let rx = run_ext(err).expect("CLI_USAGE_ERROR");
            assert_eq!(rx.failure_kind, "CLI_USAGE_ERROR", "err={err}");
        }

        for err in [
            "File \"<string>\", line 1\nIndentationError: unexpected indent",
            "File \"<string>\", line 1\nNameError: name 'foo' is not defined",
            "File \"<stdin>\", line 2\nAttributeError: 'NoneType' object has no attribute 'get'",
            "File \"<string>\", line 1\nValueError: invalid literal",
            "File \"<string>\", line 1\nIndexError: list index out of range",
            "Traceback (most recent call last):\n  File \"tmp.py\", line 3\njson.decoder.JSONDecodeError: Expecting value",
        ] {
            let rx = run_ext(err).expect("PYTHON_INLINE_SCRIPT_ERROR");
            assert_eq!(rx.failure_kind, "PYTHON_INLINE_SCRIPT_ERROR", "err={err}");
        }

        let storage = Storage::open_in_memory().expect("open_in_memory");
        let pytest_err = "Traceback (most recent call last):\n  File \"test_a.py\", line 1\nSyntaxError: invalid syntax\npytest failed";
        assert!(diagnose_extended_rules(
            &storage,
            "run_command",
            &serde_json::json!({"command": "pytest -q"}),
            &pytest_err.to_lowercase(),
            pytest_err,
            Instant::now(),
        )
        .is_none());
    }

    #[test]
    fn test_diagnose_python_script_traceback_and_skips_pytest() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let runtime_err = "Traceback (most recent call last):\n  File \"audit.py\", line 42, in <module>\n    run()\nTimeoutError: wait timed out";
        let rx = diagnose_extended_rules(
            &storage,
            "run_command",
            &serde_json::json!({"command": "python3 audit.py"}),
            &runtime_err.to_lowercase(),
            runtime_err,
            Instant::now(),
        );
        // Wait: "timed out" may hit diagnose_command_canceled_or_timeout first; use RuntimeError for clean traceback test.
        assert!(rx.is_some());

        let clean_err = "Traceback (most recent call last):\n  File \"audit.py\", line 42, in <module>\n    run()\nRuntimeError: boom";
        let rx = diagnose_extended_rules(
            &storage,
            "run_command",
            &serde_json::json!({"command": "python3 audit.py"}),
            &clean_err.to_lowercase(),
            clean_err,
            Instant::now(),
        )
        .expect("PYTHON_SCRIPT_RUNTIME_ERROR");
        assert_eq!(rx.failure_kind, "PYTHON_SCRIPT_RUNTIME_ERROR");
        assert_eq!(rx.target, "python:script_runtime");

        let unittest_err = "Traceback (most recent call last):\n  File \"test_x.py\", line 10\nRuntimeError: boom";
        assert!(diagnose_extended_rules(
            &storage,
            "run_command",
            &serde_json::json!({"command": "python3 -m unittest"}),
            &unittest_err.to_lowercase(),
            unittest_err,
            Instant::now(),
        )
        .is_none());
    }

    #[test]
    fn test_diagnose_make_target_failed() {
        let rx = run_ext("make: *** [Makefile:90: verify-tooling] Error 1")
            .expect("MAKE_TARGET_FAILED");
        assert_eq!(rx.failure_kind, "MAKE_TARGET_FAILED");
        assert_eq!(rx.target, "make:target");

        let rx_nested = run_ext("make[1]: *** [Makefile:12: build] Error 2")
            .expect("MAKE_TARGET_FAILED nested");
        assert_eq!(rx_nested.failure_kind, "MAKE_TARGET_FAILED");
    }

    #[test]
    fn test_wave18_diagnose_playwright_and_claude_auto_mode_and_inline_runtime() {
        let pw_net = "Traceback (most recent call last):\n  File \"audit.py\", line 10\nplaywright._impl._errors.TimeoutError: Page.goto: Timeout 20000ms exceeded.\nCall log:\n  - navigating to \"http://127.0.0.1:18766/\", waiting until \"networkidle\"";
        let rx = run_ext(pw_net).expect("PLAYWRIGHT_TIMEOUT_OR_LOCATOR_ERROR networkidle");
        assert_eq!(rx.failure_kind, "PLAYWRIGHT_TIMEOUT_OR_LOCATOR_ERROR");
        assert_eq!(rx.target, "playwright:browser");
        assert!(rx.root_cause.contains("networkidle"));

        let pw_vis = "Traceback (most recent call last):\nplaywright._impl._errors.TimeoutError: Locator.click: Timeout 30000ms exceeded.\n- element is not visible";
        let rx_vis = run_ext(pw_vis).expect("PLAYWRIGHT_TIMEOUT_OR_LOCATOR_ERROR locator");
        assert_eq!(rx_vis.failure_kind, "PLAYWRIGHT_TIMEOUT_OR_LOCATOR_ERROR");
        assert!(rx_vis.recovery_actions[0].contains("wait_for_selector"));

        let claude_err = "Duration: 30s\nCommand exited with code 1.\nError: Auto mode could not check some actions Claude tried, so they did not run: Bash. [auto_mode_unchecked]";
        let rx_claude = run_ext(claude_err).expect("CLAUDE_AUTO_MODE_UNCHECKED");
        assert_eq!(rx_claude.failure_kind, "CLAUDE_AUTO_MODE_UNCHECKED");
        assert_eq!(rx_claude.target, "claude:permission_mode");

        let inline_rt = "Traceback (most recent call last):\n  File \"<stdin>\", line 18, in <module>\nRuntimeError: pattern not found";
        let rx_inline = run_ext(inline_rt).expect("PYTHON_INLINE_SCRIPT_ERROR RuntimeError");
        assert_eq!(rx_inline.failure_kind, "PYTHON_INLINE_SCRIPT_ERROR");

        let storage = Storage::open_in_memory().expect("open_in_memory");
        let pytest_assert = "Traceback (most recent call last):\n  File \"<stdin>\", line 2\nAssertionError: expected 1 == 2";
        assert!(diagnose_extended_rules(
            &storage,
            "run_command",
            &serde_json::json!({"command": "pytest -q"}),
            &pytest_assert.to_lowercase(),
            pytest_assert,
            Instant::now(),
        )
        .is_none());

        let claude_trunc = "Command exited with code 1.\nError: Auto mode can't check actions in thi\n...";
        let rx_trunc = run_ext(claude_trunc).expect("CLAUDE_AUTO_MODE_UNCHECKED truncated");
        assert_eq!(rx_trunc.failure_kind, "CLAUDE_AUTO_MODE_UNCHECKED");

        let inline_trunc = "Traceback (most recent call last):\n  File \"<stdin>\", line 12, in <module>\n  File \"/usr/lib/python3.11/json/__init__.py\", line 346, in loads";
        let rx_it = run_ext(inline_trunc).expect("PYTHON_INLINE_SCRIPT_ERROR truncated traceback");
        assert_eq!(rx_it.failure_kind, "PYTHON_INLINE_SCRIPT_ERROR");

        let pytest_trunc = "Traceback (most recent call last):\n  File \"<stdin>\", line 12, in <module>";
        assert!(diagnose_extended_rules(
            &storage,
            "run_command",
            &serde_json::json!({"command": "python3 -m unittest"}),
            &pytest_trunc.to_lowercase(),
            pytest_trunc,
            Instant::now(),
        )
        .is_none());
    }

    #[test]
    fn wave20_diagnose_silent_curl_exit_7_and_truncated_python_tail() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let curl_err = "Duration: 3m24s\nCommand exited with code 7.\n\nCommand output:\nactive";
        let rx_curl = diagnose_extended_rules(
            &storage,
            "run_command",
            &serde_json::json!({"CommandLine": "cargo build && curl -sf http://127.0.0.1:8756/healthz"}),
            &curl_err.to_lowercase(),
            curl_err,
            Instant::now(),
        )
        .expect("curl exit 7 must match");
        assert_eq!(rx_curl.failure_kind, "LOCAL_HTTP_AUTH_OR_CURL_ERROR");

        assert!(diagnose_extended_rules(
            &storage,
            "run_command",
            &serde_json::json!({"CommandLine": "echo hello"}),
            &curl_err.to_lowercase(),
            curl_err,
            Instant::now(),
        )
        .is_none());

        let py_tail = "Command exited with code 1.\n...\n  File \"/usr/lib/python3.13/json/decoder.py\", line 363, in raw_decode\njson.decoder.JSONDecodeError: Expecting value: line 1 column 1 (char 0)";
        let rx_py = diagnose_extended_rules(
            &storage,
            "run_command",
            &serde_json::json!({"CommandLine": "echo hi"}),
            &py_tail.to_lowercase(),
            py_tail,
            Instant::now(),
        )
        .expect("truncated python JSONDecodeError tail must match");
        assert_eq!(rx_py.failure_kind, "PYTHON_INLINE_SCRIPT_ERROR");
    }
}
