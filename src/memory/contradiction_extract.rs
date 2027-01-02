//! KV、IPv4、端口、英文声明、锚点与 CJK bigram 确定性抽取辅助模块。

use std::collections::{BTreeMap, BTreeSet};

use super::contradiction::{extract_polarity, has_negation_prefix, PolaritySign};

pub(super) fn extract_kv_pairs(text: &str) -> BTreeMap<String, Vec<String>> {
    let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();

    let polarity = extract_polarity(text);

    // 1. Explicit ports ("端口 8000", "端口: 8000", "port 8000", "port=8000", "port: 8000")
    // Only treat prose port references as config assignments when not framed as a permission/prohibition statement.
    if polarity.is_none() {
        for port in extract_explicit_ports(text) {
            map.entry("port".to_string()).or_default().push(port);
        }
    }

    // 2. Explicit ASCII key=value / key: value pairs (ignoring URL schemes and timestamps).
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'=' || bytes[i] == b':' {
            // Skip URL `://`
            if bytes[i] == b':' && text[i..].starts_with("://") {
                i += 3;
                continue;
            }
            if let Some((raw_key, raw_val, next_i)) = extract_ascii_kv_at(text, i) {
                let norm_key = raw_key.to_ascii_lowercase();
                let norm_val = normalize_config_value(&raw_val);
                let skip_negated_port = norm_key == "port"
                    && polarity.as_ref().is_some_and(|p| p.sign == PolaritySign::Negative);
                if !is_ignored_kv_key(&norm_key) && !norm_val.is_empty() && !skip_negated_port {
                    let vals = map.entry(norm_key).or_default();
                    if !vals.contains(&norm_val) {
                        vals.push(norm_val);
                    }
                }
                i = next_i;
                continue;
            }
        }
        i += 1;
    }

    // 3. Common CJK / mixed ops entity keys ("超时时间: 5s", "主库 IP 是 10.0.1.1", "默认分支=main")
    const CJK_KEYS: &[(&str, &str)] = &[
        ("超时时间", "timeout"), ("超时", "timeout"), ("最大连接数", "max_connections"),
        ("连接池", "pool_size"), ("默认端口", "port"), ("监听端口", "port"), ("端口", "port"),
        ("默认数据库", "database"), ("数据库", "database"), ("默认分支", "default_branch"),
        ("日志级别", "log_level"), ("主库ip", "ip"), ("主库地址", "primary_addr"),
        ("主库", "primary"), ("主机", "host"), ("地址", "address"), ("ip", "ip"),
        ("域名", "domain"), ("版本", "version"),
    ];
    let lower = text.to_lowercase();
    for (cjk_key, norm_key) in CJK_KEYS {
        let is_entity = matches!(
            *norm_key,
            "ip" | "primary" | "primary_addr" | "host" | "address" | "domain" | "version"
        );
        let mut start = 0usize;
        while let Some(rel) = lower[start..].find(cjk_key) {
            let abs = start + rel;
            let after_idx = abs + cjk_key.len();
            let left_ok = !cjk_key.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
                || lower[..abs]
                    .chars()
                    .next_back()
                    .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_');
            let right_ok = !cjk_key.as_bytes().last().is_some_and(u8::is_ascii_alphanumeric)
                || lower[after_idx..]
                    .chars()
                    .next()
                    .is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_');
            if !left_ok || !right_ok {
                start = after_idx;
                continue;
            }
            let rest = lower[after_idx..].trim_start();
            let (prose_sep, after_sep) = if let Some(r) = rest
                .strip_prefix(':')
                .or_else(|| rest.strip_prefix('：'))
                .or_else(|| rest.strip_prefix('='))
            {
                (false, r)
            } else if is_entity {
                match rest.strip_prefix('是').or_else(|| rest.strip_prefix('为')) {
                    Some(r) => (true, r),
                    None => { start = after_idx; continue; }
                }
            } else {
                start = after_idx;
                continue;
            };
            let trimmed_val = after_sep.trim_start();
            if prose_sep
                && (has_negation_prefix(&lower, abs)
                    || trimmed_val
                        .chars()
                        .next()
                        .is_some_and(|c| matches!(c, '不' | '非' | '未' | '无' | '否')))
            {
                start = after_idx;
                continue;
            }
            let token: String = trimmed_val
                .chars()
                .take_while(|c| !c.is_whitespace() && !matches!(c, '，' | '。' | '；' | ',' | ';' | ')' | '）'))
                .collect();
            let val = normalize_config_value(&token);
            if !val.is_empty() {
                let vals = map.entry((*norm_key).to_string()).or_default();
                if !vals.contains(&val) {
                    vals.push(val);
                }
            }
            start = after_idx;
        }
    }

    // 4. English declarative assignment ("prod primary DB is 10.0.1.1").
    extract_english_is_kvs(&lower, &mut map);

    map
}

fn extract_english_is_kvs(lower: &str, map: &mut BTreeMap<String, Vec<String>>) {
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find(" is ") {
        let abs = pos + rel;
        let after = lower[abs + 4..].trim_start();
        let raw_val: String = after
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':' | '/'))
            .take(64)
            .collect();
        let val = normalize_config_value(&raw_val);
        pos = abs + 4;
        if val.is_empty() || !is_declarative_is_value(&val) {
            continue;
        }
        let clause_before = lower[..abs]
            .rsplit(['。', '；', ';', '\n', ',', '，'])
            .next()
            .unwrap_or(&lower[..abs]);
        if has_negation_prefix(lower, abs)
            || ["never ", "not ", "no ", "do not ", "don't ", "avoid ", "forbid", "禁止", "严禁", "不要"]
                .iter()
                .any(|n| clause_before.contains(n))
        {
            continue;
        }
        let before = lower[..abs].trim_end();
        let key: String = before.chars().rev().take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-')).collect::<String>().chars().rev().collect();
        if key.len() < 2 || key.len() > 32 || !key.chars().any(|c| c.is_ascii_alphabetic()) || is_ignored_kv_key(&key)
            || matches!(key.as_str(), "this" | "that" | "it" | "there" | "here" | "which" | "what" | "who"
                | "when" | "where" | "not" | "now" | "only" | "also" | "still" | "already"
                | "value" | "status" | "state" | "type" | "mode" | "kind" | "name")
        {
            continue;
        }
        let vals = map.entry(key).or_default();
        if !vals.contains(&val) {
            vals.push(val);
        }
    }
}

fn is_declarative_is_value(val: &str) -> bool {
    if val.len() < 2 || val.contains("://") {
        return false;
    }
    if is_ipv4_addr(val) || is_host_port(val) || is_version_token(val) {
        return true;
    }
    // Identifier token with digit / separator (`pg-17`, `us-east-1`, `node_a`, `db.internal`, `5s`).
    let has_sig = val.chars().any(|c| c.is_ascii_digit() || matches!(c, '_' | '-' | '.' | '/'));
    has_sig
        && !val.starts_with('-')
        && !val.ends_with('-')
        && !val.starts_with('_')
        && !val.ends_with('_')
        && val.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | ':'))
}

pub(super) fn is_ipv4_addr(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() == 4
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 3 && p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u8>().is_ok())
}

fn is_host_port(s: &str) -> bool {
    s.rsplit_once(':').is_some_and(|(h, p)| {
        !h.is_empty()
            && h.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
            && p.parse::<u16>().is_ok_and(|n| n >= 1)
    })
}

fn is_version_token(s: &str) -> bool {
    let body = s.strip_prefix('v').unwrap_or(s);
    body.bytes().next().is_some_and(|b| b.is_ascii_digit())
        && !body.ends_with('.')
        && body.bytes().all(|b| b.is_ascii_digit() || b == b'.')
}

pub(super) fn extract_ipv4_addresses(text: &str) -> BTreeSet<String> {
    let mut ips = BTreeSet::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if !(bytes[i].is_ascii_digit() || bytes[i] == b'.') { i += 1; continue; }
        let start = i;
        while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') { i += 1; }
        let left_ok = start == 0 || !(bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'.');
        let right_ok = i == bytes.len() || !(bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.');
        if left_ok && right_ok && is_ipv4_addr(&text[start..i]) {
            ips.insert(text[start..i].to_string());
        }
    }
    ips
}

fn extract_ascii_kv_at(text: &str, sep_idx: usize) -> Option<(String, String, usize)> {
    let before = text[..sep_idx].trim_end();
    let key_rev: String = before
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        .collect();
    let key: String = key_rev.chars().rev().collect();
    if key.len() < 2
        || key.len() > 48
        || !key.chars().any(|c| c.is_ascii_alphabetic())
        || key.chars().next().is_some_and(|c| c.is_ascii_digit())
    {
        return None;
    }

    // Ensure key starts on token boundary
    let key_start = before.len().saturating_sub(key.len());
    if key_start > 0 {
        let prev = before[..key_start].chars().next_back()?;
        if prev.is_ascii_alphanumeric() || matches!(prev, '_' | '-' | '.') {
            return None;
        }
    }

    let after = &text[sep_idx + 1..];
    // For `:`, require separator space or simple value token (skip prose sentences after spaces).
    let trimmed_after = after.trim_start();
    if trimmed_after.is_empty() {
        return None;
    }
    let val: String = trimmed_after
        .chars()
        .take_while(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/' | ':')
        })
        .take(64)
        .collect();
    if val.is_empty() {
        return None;
    }
    // Reject `http://` or RFC3339 date-time prefixes
    if val.starts_with("//") {
        return None;
    }
    let consumed = (after.len() - trimmed_after.len()) + val.len();
    Some((key, val, sep_idx + 1 + consumed))
}

fn is_ignored_kv_key(norm_key: &str) -> bool {
    matches!(
        norm_key,
        "http" | "https" | "ftp" | "ws" | "wss" | "file" | "id" | "note" | "warning" | "todo"
            | "tip" | "duration" | "elapsed" | "elapsed_ms" | "elapsed_us" | "latency"
            | "exit_code" | "code" | "count" | "total" | "lines" | "bytes" | "size" | "offset"
            | "timestamp" | "time" | "date" | "dry_run" | "session" | "pid" | "preview"
            | "command" | "output" | "result" | "reason" | "phase" | "error" | "err"
    ) || norm_key.starts_with('t')
        && norm_key.len() == 3
        && norm_key[1..].chars().all(|c| c.is_ascii_digit())
}

fn normalize_config_value(raw: &str) -> String {
    raw.trim()
        .trim_matches(|c| matches!(c, '"' | '\'' | '`' | ',' | ';' | '.' | ')' | '('))
        .to_ascii_lowercase()
}

pub(super) fn extract_explicit_ports(text: &str) -> BTreeSet<String> {
    let mut ports = BTreeSet::new();
    let lower = text.to_lowercase();

    for marker in ["端口", "port", "listen"] {
        let mut pos = 0usize;
        while let Some(rel) = lower[pos..].find(marker) {
            let abs = pos + rel;
            let after_idx = abs + marker.len();
            let rest = &lower[after_idx..];
            // Scan at most 16 bytes after marker for `:`, `=`, spaces, and a 2-5 digit port
            let window: String = rest.chars().take(16).collect();
            let mut digits = String::new();
            let mut started = false;
            for ch in window.chars() {
                if ch.is_ascii_digit() {
                    started = true;
                    digits.push(ch);
                } else if started {
                    break;
                } else if !matches!(ch, ':' | '：' | '=' | ' ' | '\t' | '为') {
                    // Unrelated text between keyword and number (except simple connectors)
                    if !ch.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            if let Ok(port_num) = digits.parse::<u32>() {
                if (80..=65535).contains(&port_num) {
                    ports.insert(digits);
                }
            }
            pos = after_idx;
        }
    }
    ports
}

pub(super) fn extract_strong_anchors(text: &str) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    let lower = text.to_lowercase();
    let mut current = String::new();

    for ch in lower.chars().chain(std::iter::once(' ')) {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '/' | '.') {
            current.push(ch);
        } else if !current.is_empty() {
            let trimmed = current.trim_matches(|c| matches!(c, '.' | '-' | '/'));
            if is_strong_ascii_anchor(trimmed) {
                set.insert(trimmed.to_string());
            }
            current.clear();
        }
    }
    set
}

fn is_strong_ascii_anchor(token: &str) -> bool {
    if token.len() < 3 {
        return false;
    }
    if token.chars().all(|c| c.is_ascii_digit()) {
        // Accept 3-5 digit numbers like ports (8000, 5432, 3000) or HTTP status codes.
        return (3..=5).contains(&token.len());
    }
    !matches!(
        token,
        "the" | "and" | "for" | "with" | "from" | "that" | "this" | "use" | "using" | "used"
            | "must" | "not" | "allow" | "allowed" | "forbid" | "forbidden" | "enable"
            | "enabled" | "disable" | "disabled" | "avoid" | "prefer" | "never" | "always"
            | "service" | "local" | "true" | "false"
    )
}

pub(super) fn is_significant_value_anchor(val: &str) -> bool {
    val.len() >= 2 && !matches!(val, "0" | "1" | "on" | "off" | "yes" | "no")
}

pub(super) fn extract_cjk_content_bigrams(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut run: Vec<char> = Vec::new();
    for ch in text.chars().chain(std::iter::once(' ')) {
        if is_cjk_char(ch) {
            run.push(ch);
        } else if !run.is_empty() {
            for win in run.windows(2) {
                let bg: String = win.iter().collect();
                if !is_cjk_stop_bigram(&bg) {
                    out.insert(bg);
                }
            }
            run.clear();
        }
    }
    out
}

pub(super) fn extract_cjk_search_chunks(text: &str) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut run = String::new();
    for ch in text.chars().chain(std::iter::once(' ')) {
        if is_cjk_char(ch) {
            run.push(ch);
        } else if !run.is_empty() {
            let trimmed = strip_polarity_noise(&run);
            if trimmed.chars().count() >= 2 {
                let clipped: String = trimmed.chars().take(6).collect();
                chunks.push(clipped);
            }
            run.clear();
        }
    }
    chunks
}

fn strip_polarity_noise(run: &str) -> String {
    let mut s = run.to_string();
    for noise in [
        "禁止使用", "允许使用", "不要使用", "必须使用", "不能使用", "不允许",
        "禁止", "允许", "启用", "禁用", "进行", "启动", "本地", "必须", "不要", "应该",
    ] {
        s = s.replace(noise, "");
    }
    s
}

fn is_cjk_char(c: char) -> bool {
    ('\u{4E00}'..='\u{9FFF}').contains(&c)
}

pub(super) fn is_generic_cjk_bigram(bg: &str) -> bool {
    is_cjk_stop_bigram(bg)
        || matches!(
            bg,
            "据库" | "数据" | "服务" | "配置" | "系统" | "功能" | "模块" | "默认"
                | "管理" | "处理" | "支持" | "设置" | "运行" | "执行" | "接口" | "文件"
                | "代码" | "版本" | "状态" | "策略" | "规则" | "问题" | "方法" | "方案"
                | "模式" | "工具" | "环境" | "进程" | "节点" | "连接" | "查询" | "日志"
                | "监控" | "检查" | "记录" | "测试" | "开发" | "生产" | "本地" | "线上"
                | "当前" | "所有" | "相关" | "其他" | "参数" | "信息" | "内容" | "任务"
                | "机制" | "逻辑" | "流程" | "结果" | "输出" | "输入" | "路径" | "目录"
                | "对象" | "结构" | "类型" | "字段" | "用户" | "项目" | "工程" | "组件"
                | "插件" | "脚本" | "程序" | "应用" | "网络" | "请求" | "响应" | "错误"
                | "异常" | "告警" | "资源" | "权限" | "安全" | "验证" | "更新" | "修改"
                | "删除" | "新增" | "创建" | "启动" | "停止" | "重启" | "部署" | "发布"
        )
}

/// 抽取 >= 3 字具体领域 CJK 词片段（剥离极性与泛化噪声并按噪声断词），用于防止双字碎片跨主题误杀。
pub(super) fn extract_cjk_domain_trigrams(text: &str) -> BTreeSet<String> {
    let mut cleaned_text = text.to_string();
    for noise in [
        "禁止使用", "严禁使用", "允许使用", "不要使用", "必须使用", "不能使用", "不允许",
        "默认使用", "默认采用", "优先使用", "继续使用", "统一使用", "一律使用",
        "禁止", "严禁", "允许", "启用", "禁用", "使用", "采用", "通过", "进行", "启动",
        "必须", "不要", "不能", "应该", "需要", "可以", "以及", "或者", "本地",
        "数据库", "服务端", "服务器", "配置文件", "配置项", "生产环境", "开发环境",
        "测试环境", "线上环境", "本地开发", "功能模块", "系统配置", "系统内",
    ] {
        cleaned_text = cleaned_text.replace(noise, " ");
    }
    let mut out = BTreeSet::new();
    let mut run = String::new();
    for ch in cleaned_text.chars().chain(std::iter::once(' ')) {
        if is_cjk_char(ch) {
            run.push(ch);
        } else if !run.is_empty() {
            let chars: Vec<char> = run.chars().collect();
            if chars.len() >= 3 {
                for win in chars.windows(3) {
                    let tg: String = win.iter().collect();
                    out.insert(tg);
                }
            }
            run.clear();
        }
    }
    out
}

pub(super) fn has_specific_cjk_topic_overlap(a: &str, b: &str) -> bool {
    let ta = extract_cjk_domain_trigrams(a);
    let tb = extract_cjk_domain_trigrams(b);
    ta.intersection(&tb).next().is_some()
}

fn is_cjk_stop_bigram(bg: &str) -> bool {
    matches!(
        bg,
        "禁止" | "严禁" | "允许" | "禁用" | "启用" | "不要" | "不能" | "必须" | "需要"
            | "应该" | "可以" | "使用" | "进行" | "启动" | "用于" | "以及" | "或者"
            | "通过" | "采用" | "放弃" | "废弃" | "移除" | "保留" | "关闭" | "开启"
            | "拒绝" | "接受"
    )
}

