use std::sync::Arc;
use regex::Regex;
use crate::storage::{Storage, models::LinkRecord};
use anyhow::Result;

pub mod audit;
pub mod codegraph_bridge;
pub mod impact;
pub mod relate_bridge;
pub mod repair;

/// 目录聚合统计与样例结构
#[derive(Debug, Clone)]
pub struct LinkQuerySummary {
    pub direct_links: Vec<LinkRecord>,
    pub aggregated: bool,
    pub aggregated_total: usize,
    pub internal_count: usize,
    pub outbound_count: usize,
    pub inbound_count: usize,
    pub aggregated_samples: Vec<LinkRecord>,
}

pub struct LinksEngine {
    storage: Arc<Storage>,
    workspace_bases: Vec<String>,
}

/// 词法规范化路径（消除 `.` 与 `..`，不要求路径已存在）
fn normalize_lexical_path(path: &std::path::Path) -> std::path::PathBuf {
    let mut out = std::path::PathBuf::new();
    for comp in path.components() {
        match comp {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if !out.pop() {
                    out.push(comp.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// 判断路径是否为动态格式化模板、示例占位符或临时日志路径（避免产生假阳性依赖边）
pub(crate) fn is_non_static_link_target(target: &str, trailing_char: Option<char>) -> bool {
    if target.is_empty() {
        return true;
    }
    if target.ends_with('_') || target.ends_with('-') {
        return true;
    }
    if let Some(ch) = trailing_char {
        if matches!(ch, '%' | '{' | '<' | '$' | '*') {
            return true;
        }
    }
    let lower = target.to_lowercase();
    if target.contains("...")
        || lower.contains("/xxx")
        || lower.contains("_xxx")
        || lower.contains("placeholder")
        || target.contains("YYYY")
        || target.contains("MM-DD")
        || target.contains('{')
        || target.contains('}')
        || target.contains('<')
        || target.contains('>')
        || target.contains("%s")
        || target.contains("%d")
        || target.contains("%f")
    {
        return true;
    }
    is_ephemeral_or_log_path(target)
}

pub(crate) fn is_ephemeral_or_log_path(target: &str) -> bool {
    if target.starts_with("/tmp/")
        || target.starts_with("/var/tmp/")
        || target.starts_with("/private/tmp/")
        || target.starts_with("/private/var/tmp/")
        || target.contains("/_scratch/")
        || target.ends_with(".log")
        || target.ends_with(".tmp")
    {
        return true;
    }
    let norm = crate::hooks::bridge_helpers::canonicalize_with_existing_ancestor(target);
    if norm.starts_with("/tmp/")
        || norm.starts_with("/var/tmp/")
        || norm.starts_with("/private/tmp/")
        || norm.starts_with("/private/var/tmp/")
    {
        return true;
    }
    let allowed = crate::config::Config::load_effective_or_default().allowed_temp_roots();
    allowed.iter().any(|root| {
        let r = root.to_string_lossy().replace('\\', "/");
        let rt = r.trim_end_matches('/');
        if rt.is_empty() {
            return false;
        }
        let prefix = format!("{}/", rt);
        if target.starts_with(&prefix) || norm.starts_with(&prefix) {
            return true;
        }
        if let Ok(canon_root) = std::fs::canonicalize(root) {
            let cr = canon_root.to_string_lossy().replace('\\', "/");
            let crt = cr.trim_end_matches('/');
            return !crt.is_empty() && norm.starts_with(&format!("{}/", crt));
        }
        false
    })
}

pub(crate) fn is_pure_data_file(path: &str) -> bool {
    let lower = path.to_lowercase();
    lower.ends_with(".json")
        || lower.ends_with(".jsonl")
        || lower.ends_with(".csv")
        || lower.ends_with(".log")
}

/// 判断是否为显式 Markdown 文件链接 (`[text](/abs/...)`, `[text](file:///abs/...)`, 或相对路径 `[text](./foo.md)` / `(../foo.md)` / `(docs/foo.md)`)
pub(crate) fn is_explicit_markdown_link(snippet: Option<&str>) -> bool {
    match snippet {
        Some(s) => {
            s.contains("](/")
                || s.contains("](file:///")
                || s.contains("](./")
                || s.contains("](../")
                || s.contains(".md)")
                || s.contains(".md#")
        }
        None => false,
    }
}

/// 判断静态抽取出的引用边是否属于测试夹具、注释、UI 占位符或 Markdown 文档示例（避免假断链自污染）
pub(crate) fn is_test_or_example_link(
    source_path: &str,
    target_path: &str,
    snippet: Option<&str>,
) -> bool {
    let in_sys_tmp = source_path.starts_with("/tmp/") || source_path.starts_with("/private/tmp/");
    if !in_sys_tmp
        && (source_path.contains("/tests/")
            || source_path.ends_with("_test.rs")
            || source_path.ends_with("_test.py"))
    {
        return true;
    }

    if let Some(snip) = snippet {
        let trimmed = snip.trim();
        let lower = trimmed.to_lowercase();
        if !in_sys_tmp
            && (trimmed.starts_with("//")
                || trimmed.starts_with("///")
                || trimmed.starts_with("//!")
                || trimmed.starts_with("* "))
        {
            return true;
        }
        if source_path.ends_with(".rs")
            && !in_sys_tmp
            && (lower.contains("placeholder=")
                || lower.contains("assert!")
                || lower.contains("assert_eq!")
                || lower.contains("assert_ne!")
                || lower.contains("expect(")
                || lower.contains("${esc(")
                || lower.contains("broken_ref")
                || lower.contains("repaired_ref")
                || lower.contains("示例")
                || lower.contains("adversarial_")
                || trimmed.starts_with("target_id:"))
        {
            return true;
        }
    }

    if source_path.ends_with(".rs")
        && !in_sys_tmp
        && (source_path.contains("/demo/") || source_path.contains("/benchmark/"))
        && !std::path::Path::new(target_path).exists()
    {
        return true;
    }

    if source_path.ends_with(".md")
        && std::path::Path::new(source_path).exists()
        && !std::path::Path::new(target_path).exists()
        && !crate::links::audit::is_explicit_markdown_link_or_bare_file(snippet)
    {
        return true;
    }

    false
}

impl LinksEngine {
    pub fn new(storage: Arc<Storage>) -> Self {
        let cfg = crate::config::Config::load_effective_or_default();
        let base = cfg
            .effective_workspace_base()
            .to_string_lossy()
            .replace('\\', "/")
            .trim_end_matches('/')
            .to_string();
        let mut bases = Vec::new();
        if !base.is_empty() {
            bases.push(base);
        }
        Self {
            storage,
            workspace_bases: bases,
        }
    }

    pub fn with_workspace_bases(storage: Arc<Storage>, workspace_bases: Vec<String>) -> Self {
        Self {
            storage,
            workspace_bases,
        }
    }

    fn effective_bases_for_asset(&self, asset_path: &str) -> Vec<String> {
        let mut bases = self.workspace_bases.clone();
        let norm = asset_path.replace('\\', "/");
        for marker in ["/work/", "/shared_proj/", "/src/", "/note/", "/shared_git/", "/skills/", "/cron/", "/tmp/"] {
            if let Some(idx) = norm.find(marker) {
                let candidate = norm[..idx].trim_end_matches('/').to_string();
                if candidate.starts_with('/') && !candidate.is_empty() && !bases.contains(&candidate) {
                    bases.push(candidate);
                }
            }
        }
        bases.sort_by_key(|b| std::cmp::Reverse(b.len()));
        bases.dedup();
        bases
    }

    /// 手动建立关联
    pub fn create_link(
        &self,
        source_type: &str,
        source_id: &str,
        target_type: &str,
        target_id: &str,
        relation: &str,
        confidence: f32,
    ) -> Result<()> {
        let link = LinkRecord {
            id: None,
            source_type: source_type.to_string(),
            source_id: source_id.to_string(),
            target_type: target_type.to_string(),
            target_id: target_id.to_string(),
            relation: relation.to_string(),
            confidence,
            auto_discovered: false,
            line_number: None,
            snippet: None,
            provenance: Some("manual".to_string()),
            created_at: None,
        };
        self.storage.add_link(&link)
    }

    /// 查询某实体的关联关系
    pub fn query_links(&self, node_type: &str, node_id: &str) -> Result<Vec<LinkRecord>> {
        self.storage.query_links_for_node(node_type, node_id)
    }

    /// 综合查询：精确关联 + 目录前缀子孙聚合（当节点为目录且存在子孙资产链接时自动聚合）
    pub fn query_links_aggregated(
        &self,
        node_type: &str,
        node_id: &str,
        sample_limit: usize,
    ) -> Result<LinkQuerySummary> {
        let direct_links = self.storage.query_links_for_node(node_type, node_id)?;
        let clean_id = node_id.trim_end_matches('/');
        if clean_id.is_empty() || (!clean_id.contains('/') && !std::path::Path::new(clean_id).is_dir()) {
            return Ok(LinkQuerySummary {
                direct_links,
                aggregated: false,
                aggregated_total: 0,
                internal_count: 0,
                outbound_count: 0,
                inbound_count: 0,
                aggregated_samples: Vec::new(),
            });
        }

        let prefix_links = self.storage.query_links_for_prefix(node_type, clean_id)?;
        let direct_keys: std::collections::HashSet<(String, String, String, String)> = direct_links
            .iter()
            .map(|l| {
                (
                    l.source_type.clone(),
                    l.source_id.clone(),
                    l.target_id.clone(),
                    l.relation.clone(),
                )
            })
            .collect();

        let prefix_slash = format!("{}/", clean_id);
        let mut internal_count = 0usize;
        let mut outbound_count = 0usize;
        let mut inbound_count = 0usize;
        let mut inbound_list = Vec::new();
        let mut outbound_list = Vec::new();
        let mut internal_list = Vec::new();

        for l in prefix_links {
            let key = (
                l.source_type.clone(),
                l.source_id.clone(),
                l.target_id.clone(),
                l.relation.clone(),
            );
            if direct_keys.contains(&key) {
                continue;
            }
            let src_in = l.source_type == node_type && l.source_id.starts_with(&prefix_slash);
            let tgt_in = l.target_type == node_type && l.target_id.starts_with(&prefix_slash);
            match (src_in, tgt_in) {
                (true, true) => {
                    internal_count += 1;
                    internal_list.push(l);
                }
                (true, false) => {
                    outbound_count += 1;
                    outbound_list.push(l);
                }
                (false, true) => {
                    inbound_count += 1;
                    inbound_list.push(l);
                }
                (false, false) => {}
            }
        }

        let aggregated_total = internal_count + outbound_count + inbound_count;
        let aggregated = aggregated_total > 0;
        let mut aggregated_samples = Vec::with_capacity(sample_limit.min(aggregated_total));
        for l in inbound_list
            .into_iter()
            .chain(outbound_list)
            .chain(internal_list)
            .take(sample_limit)
        {
            aggregated_samples.push(l);
        }

        Ok(LinkQuerySummary {
            direct_links,
            aggregated,
            aggregated_total,
            internal_count,
            outbound_count,
            inbound_count,
            aggregated_samples,
        })
    }

    /// 构造属性图谱根节点候选（支持目录 asset 路径自动桥接至同名 project:<basename>）
    pub fn resolve_fact_graph_candidates(node_type: &str, node_id: &str) -> Vec<String> {
        let clean = node_id.trim_end_matches('/');
        if node_id.contains(':') {
            return vec![node_id.to_string()];
        }
        let mut cands = vec![format!("{}:{}", node_type, clean)];
        if node_type == "asset" && clean.starts_with('/') {
            cands.push(format!("file:{}", clean));
            if let Some(base) = std::path::Path::new(clean).file_name().and_then(|s| s.to_str()) {
                if !base.is_empty() {
                    cands.push(format!("project:{}", base));
                }
            }
        }
        cands
    }

    /// 格式化关联拓扑与属性图谱分层关系（供 MCP 与 CLI 共用）
    pub fn format_query_report(
        &self,
        node_type: &str,
        node_id: &str,
        max_hops: usize,
        min_weight: f32,
        include_semantic: bool,
    ) -> Result<String> {
        const SAMPLE_LIMIT: usize = 25;
        let summary = self.query_links_aggregated(node_type, node_id, SAMPLE_LIMIT)?;
        let mut out = if summary.aggregated {
            format!(
                "文件级实体关联拓扑 (直接 {} 条，目录聚合 {} 条 [internal={}, outbound={}, inbound={}]):\n",
                summary.direct_links.len(),
                summary.aggregated_total,
                summary.internal_count,
                summary.outbound_count,
                summary.inbound_count,
            )
        } else {
            format!("文件级实体关联拓扑 (共 {} 条):\n", summary.direct_links.len())
        };

        for l in &summary.direct_links {
            out.push_str(&format!(
                "  - [{}] {} --({})--> [{}] {} (置信度: {:.2})\n",
                l.source_type, l.source_id, l.relation, l.target_type, l.target_id, l.confidence
            ));
        }

        if summary.aggregated && !summary.aggregated_samples.is_empty() {
            out.push_str(&format!(
                "\n目录子孙聚合边样例 (展示 {}/{} 条):\n",
                summary.aggregated_samples.len(),
                summary.aggregated_total
            ));
            for l in &summary.aggregated_samples {
                out.push_str(&format!(
                    "  - [{}] {} --({})--> [{}] {} (置信度: {:.2})\n",
                    l.source_type, l.source_id, l.relation, l.target_type, l.target_id, l.confidence
                ));
            }
        }

        let tiers: Vec<&str> = if include_semantic {
            vec!["L1_EXPLICIT", "L1_INTERVENTIONAL", "L2_STRUCTURAL", "L3_SEMANTIC"]
        } else {
            vec!["L1_EXPLICIT", "L1_INTERVENTIONAL", "L2_STRUCTURAL"]
        };

        for cand in Self::resolve_fact_graph_candidates(node_type, node_id) {
            if let Ok(sub) = self
                .storage
                .traverse_fact_graph_filtered(&cand, max_hops, min_weight, Some(&tiers))
            {
                if !sub.edges.is_empty() {
                    out.push_str(&format!(
                        "\n属性图谱分层关系 (根节点 {}, {} 跳, 共 {} 条边):\n",
                        cand,
                        max_hops,
                        sub.edges.len()
                    ));
                    for e in &sub.edges {
                        out.push_str(&format!(
                            "  - [{} w={:.2} {}] {} --({})--> {}\n",
                            e.evidence_tier,
                            e.weight,
                            e.direction_kind,
                            e.source_id,
                            e.relation,
                            e.target_id
                        ));
                    }
                    break;
                }
            }
        }
        Ok(out)
    }

    /// 幂等刷新单个物理资产的自动发现依赖边：
    /// 仅解析文本类脚本/配置/文档（<= 512KB），先清理该 source 的旧 auto_discovered 边再重建。
    pub fn refresh_links_for_asset(&self, asset_path: &std::path::Path) -> Result<usize> {
        let ext = asset_path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_lowercase();
        let is_supported = matches!(
            ext.as_str(),
            "rs" | "py" | "sh" | "bash" | "js" | "ts" | "toml" | "yaml" | "yml" | "json" | "service" | "conf" | "md"
        );
        if !is_supported {
            return Ok(0);
        }
        let meta = match std::fs::metadata(asset_path) {
            Ok(m) => m,
            Err(_) => return Ok(0),
        };
        if !meta.is_file() || meta.len() > 512 * 1024 {
            return Ok(0);
        }
        let content = match std::fs::read_to_string(asset_path) {
            Ok(c) => c,
            Err(_) => return Ok(0),
        };
        let path_str = asset_path.to_string_lossy().to_string();
        if let Err(e) = self.storage.delete_auto_links_for_source(&path_str) {
            eprintln!("[Links][WARN] 清理旧自动链接失败 ({}): {}", path_str, e);
        }
        self.discover_links_from_script(&path_str, &content)
    }

    /// 自动分析脚本/代码文件内容中的跨资产引用或服务依赖 (支持精准行号、切片与多语言语法抽取)
    pub fn discover_links_from_script(&self, asset_path: &str, content: &str) -> Result<usize> {
        let _wait_guard = crate::body::WaitEventGuard::enter(crate::body::WaitEventId::CpuLinkRegex);
        // 测试目录内的集成测试夹具（非 /tmp/ 沙盒）不纳入宿主拓扑图
        if !asset_path.starts_with("/tmp/")
            && (asset_path.contains("/tests/")
                || asset_path.ends_with("_test.rs")
                || asset_path.ends_with("_test.py"))
        {
            return Ok(0);
        }

        let mut count = 0;
        let is_rust = asset_path.ends_with(".rs");
        let is_python = asset_path.ends_with(".py");
        let is_shell = asset_path.ends_with(".sh") || asset_path.ends_with(".bash");
        let is_js = asset_path.ends_with(".js") || asset_path.ends_with(".ts");
        let is_md = asset_path.ends_with(".md");
        let is_data = is_pure_data_file(asset_path);

        // 编译常用提取正则
        use anyhow::Context;
        let effective_bases = self.effective_bases_for_asset(asset_path);
        let base_prefixes: Vec<String> = effective_bases
            .iter()
            .map(|b| format!("{}/", b.trim_end_matches('/')))
            .collect();
        let path_re = if effective_bases.is_empty() {
            None
        } else {
            let escaped: Vec<String> = effective_bases.iter().map(|b| regex::escape(b)).collect();
            let pattern = format!(r#"((?:{})/[a-zA-Z0-9_\-\./]+)"#, escaped.join("|"));
            Some(Regex::new(&pattern).context("编译 path_re 失败")?)
        };
        let py_import_re = Regex::new(r#"^(?:from\s+(\.+[a-zA-Z0-9_\.]*|[a-zA-Z0-9_\.]+)\s+import(?:\s+([a-zA-Z0-9_,\s\*]+))?|import\s+([a-zA-Z0-9_\.]+))"#).context("编译 py_import_re 失败")?;
        let md_link_re = Regex::new(r#"\[[^\]]*\]\(([^)\s]+)\)"#).context("编译 md_link_re 失败")?;
        let sh_source_re = Regex::new(r#"^(?:source|\.)\s+["']?([^"'\s]+)"#).context("编译 sh_source_re 失败")?;
        let sh_exec_re = Regex::new(r#"^(?:bash|sh|python3|python)\s+["']?([^"'\s]+)"#).context("编译 sh_exec_re 失败")?;
        let js_import_re = Regex::new(r#"(?:require\(|from\s+)["']([^"']+)["']"#).context("编译 js_import_re 失败")?;
        let mut in_fenced_code = false;

        for (line_idx, line) in content.lines().enumerate() {
            let line_num = (line_idx + 1) as i32;
            let trimmed = line.trim();
            if is_md && (trimmed.starts_with("```") || trimmed.starts_with("~~~")) {
                in_fenced_code = !in_fenced_code;
                continue;
            }
            if trimmed.is_empty() || (is_md && in_fenced_code) {
                continue;
            }
            // Rust 源码进入 #[cfg(test)] 单元测试块后立即停止抽取，防止测试字符串假路径污染生产拓扑
            if is_rust && trimmed.starts_with("#[cfg(test)]") {
                break;
            }

            let snippet_str = if trimmed.chars().count() > 120 {
                let s: String = trimmed.chars().take(120).collect();
                format!("{}...", s)
            } else {
                trimmed.to_string()
            };

            // 1. 语法级 Python 模块导入 (from xxx import ... / from . import helper / import xxx)
            if is_python {
                if let Some(cap) = py_import_re.captures(trimmed) {
                    let raw_mod = cap.get(1).or_else(|| cap.get(3)).map(|m| m.as_str()).unwrap_or("");
                    let imported_sym = cap.get(2).map(|m| m.as_str().trim()).unwrap_or("");
                    let is_relative = raw_mod.starts_with('.');
                    let top_pkg = raw_mod.split('.').next().unwrap_or("");
                    let is_stdlib_or_3p = !is_relative && matches!(
                        top_pkg,
                        "os" | "sys" | "json" | "time" | "re" | "math" | "io" | "argparse"
                            | "hashlib" | "collections" | "urllib" | "pathlib" | "datetime"
                            | "subprocess" | "logging" | "sqlite3" | "typing" | "functools"
                            | "itertools" | "random" | "string" | "shutil" | "tempfile"
                            | "glob" | "csv" | "traceback" | "threading" | "multiprocessing"
                            | "asyncio" | "socket" | "http" | "email" | "xml" | "html"
                            | "unittest" | "dataclasses" | "enum" | "abc" | "copy" | "pprint"
                            | "textwrap" | "inspect" | "importlib" | "warnings" | "contextlib"
                            | "concurrent" | "queue" | "heapq" | "bisect" | "struct"
                            | "codecs" | "base64" | "hmac" | "secrets" | "uuid" | "zlib"
                            | "gzip" | "tarfile" | "zipfile" | "signal" | "errno" | "stat"
                            | "fcntl" | "select" | "ssl" | "urllib3" | "requests" | "numpy"
                            | "pandas" | "scipy" | "torch" | "pydantic" | "fastapi" | "uvicorn"
                            | "flask" | "pytest" | "yaml" | "toml" | "dotenv" | "rich"
                            | "click" | "tqdm" | "httpx" | "aiohttp" | "bs4" | "lxml"
                            | "playwright" | "selenium" | "psycopg2" | "psycopg" | "duckdb"
                            | "openai" | "anthropic" | "PIL" | "cv2" | "matplotlib" | "__future__"
                    );
                    if !raw_mod.is_empty() && !is_stdlib_or_3p {
                        let first_sym = imported_sym.split(',').next().map(str::trim).filter(|s| !s.is_empty() && *s != "*");
                        let target_candidate = resolve_python_import_target_with_sym(asset_path, raw_mod, first_sym, &effective_bases);
                        if let Some(target_id) = target_candidate {
                            let link = LinkRecord {
                                id: None,
                                source_type: "asset".to_string(),
                                source_id: asset_path.to_string(),
                                target_type: "asset".to_string(),
                                target_id,
                                relation: "depends_on".to_string(),
                                confidence: 0.95,
                                auto_discovered: true,
                                line_number: Some(line_num),
                                snippet: Some(snippet_str.clone()),
                                provenance: Some("ast_import".to_string()),
                                created_at: None,
                            };
                            if let Err(e) = self.storage.add_link(&link) {
                                eprintln!("[Links][WARN] 写入依赖边失败 ({} -> {}): {}", link.source_id, link.target_id, e);
                            }
                            count += 1;
                        }
                    }
                }
            }

            // 2. 语法级 Shell source 或外部脚本调用
            if is_shell {
                if let Some(cap) = sh_source_re.captures(trimmed).or_else(|| sh_exec_re.captures(trimmed)) {
                let raw_target = cap[1].to_string();
                let script_target = if !raw_target.starts_with('/') && !raw_target.contains('$') {
                    if let Some(parent) = std::path::Path::new(asset_path).parent() {
                        let candidate = normalize_lexical_path(&parent.join(&raw_target));
                        let cand_str = candidate.to_string_lossy().to_string();
                        if candidate.exists() || base_prefixes.iter().any(|p| cand_str.starts_with(p)) {
                            cand_str
                        } else {
                            raw_target.clone()
                        }
                    } else {
                        raw_target.clone()
                    }
                } else {
                    raw_target.clone()
                };
                let in_workspace = base_prefixes.iter().any(|p| script_target.starts_with(p));
                if in_workspace || script_target.ends_with(".sh") || script_target.ends_with(".py") {
                    let link = LinkRecord {
                        id: None,
                        source_type: "asset".to_string(),
                        source_id: asset_path.to_string(),
                        target_type: "asset".to_string(),
                        target_id: script_target,
                        relation: "depends_on".to_string(),
                        confidence: 0.95,
                        auto_discovered: true,
                        line_number: Some(line_num),
                        snippet: Some(snippet_str.clone()),
                        provenance: Some("ast_import".to_string()),
                        created_at: None,
                    };
                    if let Err(e) = self.storage.add_link(&link) {
                        eprintln!("[Links][WARN] 写入依赖边失败 ({} -> {}): {}", link.source_id, link.target_id, e);
                    }
                    count += 1;
                }
                }
            }

            // 3. 语法级 Node.js / JS import & require
            if is_js {
                if let Some(cap) = js_import_re.captures(trimmed) {
                let js_target = cap[1].to_string();
                let in_workspace = base_prefixes.iter().any(|p| js_target.starts_with(p));
                if in_workspace || js_target.starts_with('.') {
                    let link = LinkRecord {
                        id: None,
                        source_type: "asset".to_string(),
                        source_id: asset_path.to_string(),
                        target_type: "asset".to_string(),
                        target_id: js_target,
                        relation: "depends_on".to_string(),
                        confidence: 0.9,
                        auto_discovered: true,
                        line_number: Some(line_num),
                        snippet: Some(snippet_str.clone()),
                        provenance: Some("ast_import".to_string()),
                        created_at: None,
                    };
                    if let Err(e) = self.storage.add_link(&link) {
                        eprintln!("[Links][WARN] 写入依赖边失败 ({} -> {}): {}", link.source_id, link.target_id, e);
                    }
                    count += 1;
                }
                }
            }

            // 4. 绝对路径正则探测 (工作区基准路径下...)，严格过滤模板截断、占位符与临时输出路径
            if let Some(ref re) = path_re {
                for m in re.find_iter(line) {
                let matched_path = m.as_str();
                let trailing_char = line[m.end()..].chars().next();
                if is_non_static_link_target(matched_path, trailing_char) {
                    continue;
                }
                if is_test_or_example_link(asset_path, matched_path, Some(&snippet_str)) {
                    continue;
                }
                if is_md && matched_path.ends_with('/') && !std::path::Path::new(matched_path).exists() {
                    continue;
                }
                if matched_path != asset_path {
                    let link = LinkRecord {
                        id: None,
                        source_type: "asset".to_string(),
                        source_id: asset_path.to_string(),
                        target_type: "asset".to_string(),
                        target_id: matched_path.to_string(),
                        relation: "references".to_string(),
                        confidence: 0.9,
                        auto_discovered: true,
                        line_number: Some(line_num),
                        snippet: Some(snippet_str.clone()),
                        provenance: Some("path_regex".to_string()),
                        created_at: None,
                    };
                    if let Err(e) = self.storage.add_link(&link) {
                        eprintln!("[Links][WARN] 写入依赖边失败 ({} -> {}): {}", link.source_id, link.target_id, e);
                    }
                    count += 1;
                }
                }
            }

            // 4b. Markdown 相对文件链接 ([text](./path.md) / [text](../path.md) / [text](docs/a.md#sec))
            if is_md {
                let mut stripped = String::with_capacity(line.len());
                let mut in_inline_code = false;
                for ch in line.chars() {
                    if ch == '`' {
                        in_inline_code = !in_inline_code;
                    } else if !in_inline_code {
                        stripped.push(ch);
                    }
                }
                if let Some(parent) = std::path::Path::new(asset_path).parent() {
                    for cap in md_link_re.captures_iter(&stripped) {
                        let raw_target = cap[1].trim().trim_matches(['<', '>']);
                        let low = raw_target.to_ascii_lowercase();
                        if raw_target.is_empty()
                            || raw_target.starts_with('/')
                            || raw_target.starts_with('#')
                            || raw_target.contains('{')
                            || raw_target.contains('$')
                            || raw_target.contains('<')
                            || ["http://", "https://", "mailto:", "data:", "file://", "javascript:", "conversation://", "sidecar://"]
                                .iter()
                                .any(|p| low.starts_with(p))
                        {
                            continue;
                        }
                        let path_only = raw_target
                            .split(['#', '?'])
                            .next()
                            .unwrap_or("")
                            .trim();
                        if path_only.is_empty() || path_only.ends_with('/') {
                            continue;
                        }
                        let joined = parent.join(path_only);
                        let resolved = std::fs::canonicalize(&joined).unwrap_or_else(|_| {
                            let mut norm = std::path::PathBuf::new();
                            for c in joined.components() {
                                match c {
                                    std::path::Component::ParentDir => { norm.pop(); }
                                    std::path::Component::CurDir => {}
                                    other => norm.push(other),
                                }
                            }
                            norm
                        });
                        let target_id = resolved.to_string_lossy().to_string();
                        if target_id != asset_path
                            && !is_test_or_example_link(asset_path, &target_id, Some(&snippet_str))
                        {
                            let link = LinkRecord {
                                id: None,
                                source_type: "asset".to_string(),
                                source_id: asset_path.to_string(),
                                target_type: "asset".to_string(),
                                target_id,
                                relation: "references".to_string(),
                                confidence: 0.92,
                                auto_discovered: true,
                                line_number: Some(line_num),
                                snippet: Some(snippet_str.clone()),
                                provenance: Some("markdown_link".to_string()),
                                created_at: None,
                            };
                            if let Err(e) = self.storage.add_link(&link) {
                                eprintln!("[Links][WARN] 写入 Markdown 相对链接失败 ({} -> {}): {}", link.source_id, link.target_id, e);
                            }
                            count += 1;
                        }
                    }
                }
            }

            // 5. 常见数据库与网络服务依赖（纯数据文件如 .json/.csv、.md 文档以及链接检测器自身源码跳过字面量误判）
            let skip_port_detect = is_data || is_md || asset_path.ends_with("/links/mod.rs") || trimmed.starts_with("target_id:");
            if !skip_port_detect && (line.contains("5432") || line.contains("postgresql://")) {
                let link = LinkRecord {
                    id: None,
                    source_type: "asset".to_string(),
                    source_id: asset_path.to_string(),
                    target_type: "service".to_string(),
                    target_id: "postgresql:5432".to_string(),
                    relation: "depends_on".to_string(),
                    confidence: 0.88,
                    auto_discovered: true,
                    line_number: Some(line_num),
                    snippet: Some(snippet_str.clone()),
                    provenance: Some("port_detect".to_string()),
                    created_at: None,
                };
                if let Err(e) = self.storage.add_link(&link) {
                    eprintln!("[Links][WARN] 写入依赖边失败 ({} -> {}): {}", link.source_id, link.target_id, e);
                }
                count += 1;
            }

            if !skip_port_detect && (line.contains("11434") || line.contains("ollama")) {
                let link = LinkRecord {
                    id: None,
                    source_type: "asset".to_string(),
                    source_id: asset_path.to_string(),
                    target_type: "service".to_string(),
                    target_id: "ollama:11434".to_string(),
                    relation: "depends_on".to_string(),
                    confidence: 0.88,
                    auto_discovered: true,
                    line_number: Some(line_num),
                    snippet: Some(snippet_str.clone()),
                    provenance: Some("port_detect".to_string()),
                    created_at: None,
                };
                if let Err(e) = self.storage.add_link(&link) {
                    eprintln!("[Links][WARN] 写入依赖边失败 ({} -> {}): {}", link.source_id, link.target_id, e);
                }
                count += 1;
            }

            if !skip_port_detect && (line.contains("6379") || line.contains("redis://")) {
                let link = LinkRecord {
                    id: None,
                    source_type: "asset".to_string(),
                    source_id: asset_path.to_string(),
                    target_type: "service".to_string(),
                    target_id: "redis:6379".to_string(),
                    relation: "depends_on".to_string(),
                    confidence: 0.88,
                    auto_discovered: true,
                    line_number: Some(line_num),
                    snippet: Some(snippet_str.clone()),
                    provenance: Some("port_detect".to_string()),
                    created_at: None,
                };
                if let Err(e) = self.storage.add_link(&link) {
                    eprintln!("[Links][WARN] 写入依赖边失败 ({} -> {}): {}", link.source_id, link.target_id, e);
                }
                count += 1;
            }
        }

        Ok(count)
    }

    /// 导出实体关系图为 Mermaid 图表格式
    pub fn export_mermaid(&self, limit: usize) -> Result<String> {
        let links = self.storage.list_all_links(limit)?;
        if links.is_empty() {
            return Ok("```mermaid\ngraph LR\n    empty[\"暂无关联数据\"]\n```".to_string());
        }

        let mut lines = Vec::new();
        lines.push("```mermaid".to_string());
        lines.push("graph LR".to_string());

        for (idx, link) in links.iter().enumerate() {
            let src_label = sanitize_label(&link.source_id);
            let tgt_label = sanitize_label(&link.target_id);
            let edge = match link.relation.as_str() {
                "depends_on" => "-->|depends_on|",
                "references" => "-.->|references|",
                "produced_by" => "==>|produced_by|",
                _ => "---",
            };
            lines.push(format!("    node_s{}[\"{}\"] {} node_t{}[\"{}\"]", idx, src_label, edge, idx, tgt_label));
        }

        lines.push("```".to_string());
        Ok(lines.join("\n"))
    }
}

fn resolve_python_import_target_with_sym(
    asset_path: &str,
    mod_name: &str,
    imported_sym: Option<&str>,
    bases: &[String],
) -> Option<String> {
    if mod_name.starts_with('.') {
        let dot_count = mod_name.bytes().take_while(|b| *b == b'.').count();
        let rest = mod_name[dot_count..].replace('.', "/");
        let mut base = std::path::Path::new(asset_path).parent()?;
        for _ in 1..dot_count {
            base = base.parent()?;
        }
        let target_dir = if rest.is_empty() {
            base.to_path_buf()
        } else {
            base.join(&rest)
        };
        let mut cands = Vec::new();
        if !rest.is_empty() {
            cands.push(base.join(format!("{rest}.py")));
            cands.push(target_dir.join("__init__.py"));
        }
        if let Some(sym) = imported_sym {
            cands.push(target_dir.join(format!("{sym}.py")));
            cands.push(target_dir.join(sym).join("__init__.py"));
        }
        for c in &cands {
            if c.exists() {
                let resolved = std::fs::canonicalize(c).unwrap_or_else(|_| c.clone());
                return Some(resolved.to_string_lossy().to_string());
            }
        }
        return cands.first().map(|c| c.to_string_lossy().to_string());
    }
    resolve_python_import_target(asset_path, mod_name, bases)
}

fn resolve_python_import_target(asset_path: &str, mod_name: &str, bases: &[String]) -> Option<String> {
    let mod_rel = mod_name.replace('.', "/");
    // 1. 优先沿源码路径向上查找同仓库内模块 (<ancestor>/<mod>.py 或 <ancestor>/<mod>/__init__.py)
    if let Some(parent) = std::path::Path::new(asset_path).parent() {
        for ancestor in parent.ancestors().take(6) {
            if ancestor.as_os_str().is_empty() || ancestor == std::path::Path::new("/") {
                break;
            }
            let cand_py = ancestor.join(format!("{}.py", mod_rel));
            if cand_py.exists() {
                let resolved = std::fs::canonicalize(&cand_py).unwrap_or(cand_py);
                return Some(resolved.to_string_lossy().to_string());
            }
            let cand_pkg = ancestor.join(&mod_rel).join("__init__.py");
            if cand_pkg.exists() {
                let resolved = std::fs::canonicalize(&cand_pkg).unwrap_or(cand_pkg);
                return Some(resolved.to_string_lossy().to_string());
            }
        }
    }
    if mod_name.starts_with("shared_proj") {
        for b in bases {
            let py_file = format!("{}/{}.py", b, mod_rel);
            if std::path::Path::new(&py_file).exists() {
                return Some(py_file);
            }
            let dir_path = format!("{}/{}", b, mod_rel);
            if std::path::Path::new(&dir_path).exists() {
                return Some(dir_path);
            }
        }
        if let Some(first_base) = bases.first() {
            return Some(format!("{}/{}", first_base, mod_rel));
        }
    }
    // 2. 其次检查工作区 shared_proj/ 下是否存在对应模块
    for b in bases {
        let shared_py = format!("{}/shared_proj/{}.py", b, mod_rel);
        if std::path::Path::new(&shared_py).exists() {
            return Some(shared_py);
        }
        let shared_dir = format!("{}/shared_proj/{}", b, mod_rel);
        if std::path::Path::new(&shared_dir).exists() {
            return Some(shared_dir);
        }
    }
    None
}

fn sanitize_label(text: &str) -> String {
    text.replace('\"', "'").replace('\n', " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_query_links_aggregated_directory_and_bridge() {
        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        let engine = LinksEngine::new(storage.clone());

        engine
            .create_link("asset", "/root/new/note/a.md", "asset", "/root/new/src/demo_repo", "references", 0.9)
            .expect("create direct");
        engine
            .create_link("asset", "/root/new/src/demo_repo/src/lib.rs", "asset", "/root/new/src/demo_repo/src/mod.rs", "depends_on", 0.95)
            .expect("create internal");
        engine
            .create_link("asset", "/root/new/src/demo_repo/README.md", "asset", "/root/new/note/ref.md", "references", 0.8)
            .expect("create outbound");
        engine
            .create_link("asset", "/root/new/work/caller.py", "asset", "/root/new/src/demo_repo/cli.py", "depends_on", 0.85)
            .expect("create inbound");

        let summary = engine
            .query_links_aggregated("asset", "/root/new/src/demo_repo", 10)
            .expect("aggregated query");
        assert_eq!(summary.direct_links.len(), 1);
        assert!(summary.aggregated);
        assert_eq!(summary.aggregated_total, 3);
        assert_eq!(summary.internal_count, 1);
        assert_eq!(summary.outbound_count, 1);
        assert_eq!(summary.inbound_count, 1);
        assert_eq!(summary.aggregated_samples.len(), 3);

        engine
            .create_link("asset", "/root/new/src/demo_repo_extra/x.rs", "asset", "/root/new/note/y.md", "references", 0.7)
            .expect("create sibling dir");
        let summary2 = engine
            .query_links_aggregated("asset", "/root/new/src/demo_repo", 10)
            .expect("aggregated isolated");
        assert_eq!(summary2.aggregated_total, 3, "兄弟目录 demo_repo_extra 不得混入 demo_repo 聚合");

        let cands = LinksEngine::resolve_fact_graph_candidates("asset", "/root/new/src/demo_repo");
        assert!(cands.contains(&"project:demo_repo".to_string()));
    }

    #[test]
    fn test_create_and_query_links() {
        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        let engine = LinksEngine::new(storage);

        engine.create_link("asset", "/root/new/work/proj_a", "asset", "/root/new/shared_proj/helper", "depends_on", 1.0).unwrap();
        engine.create_link("asset", "/root/new/work/proj_a", "service", "postgresql:5432", "depends_on", 0.9).unwrap();

        let links = engine.query_links("asset", "/root/new/work/proj_a").unwrap();
        assert_eq!(links.len(), 2);

        let mermaid = engine.export_mermaid(10).unwrap();
        assert!(mermaid.contains("graph LR"));
        assert!(mermaid.contains("depends_on"));
    }

    #[test]
    fn test_discover_links_with_line_numbers_and_provenance() {
        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        let engine = LinksEngine::new(storage);

        let script_code = r#"# Line 1: Comment
import os
from shared_proj.sec_fetcher import utils
# Line 4: Note read
with open("/root/new/note/test.md") as f:
    pass
# Line 7: DB Connect
conn = "postgresql://localhost:5432/mydb"
"#;
        let count = engine.discover_links_from_script("/root/new/work/demo.py", script_code).unwrap();
        assert!(count >= 3, "应当识别到 import, 路径引用以及 postgres 依赖");

        let links = engine.query_links("asset", "/root/new/work/demo.py").unwrap();
        let sec_link = links.iter().find(|l| l.target_id.contains("sec_fetcher")).expect("sec_fetcher link");
        assert_eq!(sec_link.line_number, Some(3));
        assert_eq!(sec_link.provenance.as_deref(), Some("ast_import"));
        assert!(sec_link.snippet.as_ref().unwrap().contains("from shared_proj"));

        let note_link = links.iter().find(|l| l.target_id == "/root/new/note/test.md").expect("note link");
        assert_eq!(note_link.line_number, Some(5));
        assert_eq!(note_link.provenance.as_deref(), Some("path_regex"));

        let pg_link = links.iter().find(|l| l.target_id == "postgresql:5432").expect("pg link");
        assert_eq!(pg_link.line_number, Some(8));
        assert_eq!(pg_link.provenance.as_deref(), Some("port_detect"));
    }

    #[test]
    fn test_refresh_links_for_asset_idempotent() {
        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        let engine = LinksEngine::new(storage.clone());

        let tmp = tempfile::tempdir().expect("tempdir");
        let script_path = tmp.path().join("job.py");
        std::fs::write(&script_path, "conn = 'postgresql://127.0.0.1:5432/db'\n").unwrap();

        let n1 = engine.refresh_links_for_asset(&script_path).unwrap();
        assert_eq!(n1, 1);

        // 修改文件去掉 5432 改为 11434 (ollama)，再次刷新应自动清理旧 auto_discovered 边
        std::fs::write(&script_path, "url = 'http://127.0.0.1:11434/api/tags'\n").unwrap();
        let n2 = engine.refresh_links_for_asset(&script_path).unwrap();
        assert_eq!(n2, 1);

        let links = engine.query_links("asset", &script_path.to_string_lossy()).unwrap();
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].target_id, "ollama:11434");
    }

    #[test]
    fn test_discover_links_utf8_long_chinese_line_no_panic() {
        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        let engine = LinksEngine::new(storage.clone());
        let long_cn = format!(
            "# {} 这是一段非常长的中文注释用于测试超过一百四十字节边界时的安全截断 /root/new/shared_proj/a.py",
            "存储与依赖拓扑".repeat(12)
        );
        let cnt = engine.discover_links_from_script("/root/new/work/cn_test.md", &long_cn).unwrap();
        assert_eq!(cnt, 1);
    }

    #[test]
    fn test_discover_links_filters_templates_placeholders_and_json_ports() {
        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        let engine = LinksEngine::new(storage.clone());

        let py_code = r#"
p1 = "/root/new/shared_proj/sat_%s_%s.json" % (a, b)
p2 = f"/root/new/cron/earnings-analysis/_scratch/pool_timing_{run}.json"
p3 = "/root/new/tmp/kvaxis/warm1_%s.log" % tag
p4 = "/root/new/video/xxx"
p5 = "/root/new/skills/..."
p6 = "/root/new/new_tmp_placeholder"
p7 = "/root/new/cron/introspections/YYYY-MM-DD-HH-hot.md"
p8 = "/root/new/work/KFS_articles_" + suffix
"#;
        let cnt_py = engine
            .discover_links_from_script("/root/new/shared_proj/sample.py", py_code)
            .unwrap();
        assert_eq!(cnt_py, 0, "模板/占位符/临时路径不应被抽取为静态依赖边");

        let json_data = r#"[{"job":"x","tot":6379,"port":5432,"ts":11434}]"#;
        let cnt_json = engine
            .discover_links_from_script("/root/new/shared_proj/data.json", json_data)
            .unwrap();
        assert_eq!(cnt_json, 0, "纯数据 JSON 中的数字不应误判为服务端口依赖");
    }

    #[test]
    fn test_discover_links_ignores_rust_tests_comments_and_md_examples() {
        let storage = Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        let engine = LinksEngine::new(storage.clone());

        let rs_code = r##"
/// 示例路径: /root/new/shared_proj/doc_example.py
fn helper() {
    let html = r#"<input placeholder="/root/new/shared_proj/my_script.py" />"#;
    let _ = html;
}

#[cfg(test)]
mod tests {
    #[test]
    fn fake_test() {
        let p = "/root/new/work/fake_unit_test_fixture.rs";
        assert!(!p.is_empty());
    }
}
"##;
        let cnt_rs = engine
            .discover_links_from_script("/root/new/work/agent-body/src/demo_mod.rs", rs_code)
            .unwrap();
        assert_eq!(cnt_rs, 0, "Rust 注释、placeholder 与 #[cfg(test)] 内假路径不应入图");

        let cnt_tests_dir = engine
            .discover_links_from_script(
                "/root/new/work/agent-body/tests/integration_fixture.rs",
                "let x = \"/root/new/work/fake_integ.rs\";",
            )
            .unwrap();
        assert_eq!(cnt_tests_dir, 0, "/tests/ 夹具不应纳入生产拓扑");

        let md_example = "示例 CLI:\n`agent-body links impact /root/new/shared_proj/nonexistent_demo.py`\n如 redis:6379 被误判";
        let tmp_md = std::env::temp_dir().join(format!("agent_body_md_test_{}.md", uuid::Uuid::new_v4()));
        std::fs::write(&tmp_md, md_example).expect("write tmp md");
        let cnt_md = engine
            .discover_links_from_script(&tmp_md.to_string_lossy(), md_example)
            .unwrap();
        let _ = std::fs::remove_file(&tmp_md);
        assert_eq!(cnt_md, 0, "真实 .md 中的 CLI 示例与端口文本不应产生假边");
    }

    #[test]
    fn test_resolve_python_import_target_same_repo_ancestor() {
        let dir = tempfile::tempdir().expect("tempdir");
        let shared = dir.path().join("shared_proj");
        let src = dir.path().join("src");
        std::fs::create_dir_all(&shared).expect("create shared_proj");
        std::fs::create_dir_all(&src).expect("create src");
        let helper = shared.join("helper.py");
        let app = src.join("app.py");
        std::fs::write(&helper, "def connect_pg(): pass\n").expect("write helper");
        std::fs::write(&app, "from shared_proj.helper import connect_pg\n").expect("write app");

        let storage = std::sync::Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        let engine = LinksEngine::new(storage);
        let cnt = engine.refresh_links_for_asset(&app).expect("refresh_links_for_asset");
        assert_eq!(cnt, 1);
        let canonical_helper = std::fs::canonicalize(&helper).unwrap_or_else(|_| helper.clone());
        let links = engine
            .query_links("asset", &canonical_helper.to_string_lossy())
            .expect("query_links");
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].source_id, app.to_string_lossy());
    }

    #[test]
    fn test_discover_links_shell_relative_python_script_and_impact() {
        let dir = tempfile::tempdir().expect("tempdir");
        let app_py = dir.path().join("app.py");
        let run_sh = dir.path().join("run.sh");
        std::fs::write(&app_py, "print('ok')\n").expect("write app.py");
        std::fs::write(&run_sh, "#!/bin/sh\npython3 app.py\n").expect("write run.sh");

        let storage = std::sync::Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        let engine = LinksEngine::new(storage);
        let cnt = engine.refresh_links_for_asset(&run_sh).expect("refresh run.sh");
        assert_eq!(cnt, 1, "run.sh 调用 relative python3 app.py 应建立依赖边");

        let app_str = app_py.to_string_lossy().to_string();
        let inbound = engine.query_links("asset", &app_str).expect("query inbound");
        assert!(
            inbound.iter().any(|l| l.source_id == run_sh.to_string_lossy() && l.target_id == app_str),
            "app.py 应能反查到 run.sh 的绝对路径依赖边，实际: {:?}",
            inbound
        );
    }

    #[test]
    fn test_markdown_relative_links_and_python_relative_imports() {
        let dir = tempfile::tempdir().expect("tempdir");
        let doc = dir.path().join("doc.md");
        std::fs::write(
            &doc,
            "See [broken](./missing_doc.md) and [ext](https://example.com).\n```md\n[code](./ignored.md)\n```\n",
        )
        .expect("write doc.md");

        let pkg = dir.path().join("pkg");
        std::fs::create_dir_all(&pkg).expect("create pkg");
        let helper = pkg.join("helper.py");
        let app = pkg.join("a.py");
        std::fs::write(&helper, "def run(): pass\n").expect("write helper.py");
        std::fs::write(&app, "from . import helper\n").expect("write a.py");

        let storage = std::sync::Arc::new(Storage::open_in_memory().expect("open_in_memory"));
        let engine = LinksEngine::new(storage);

        let _ = engine.refresh_links_for_asset(&doc).expect("refresh doc.md");
        let doc_links = engine
            .query_links("asset", &doc.to_string_lossy())
            .expect("query doc links");
        assert!(
            doc_links.iter().any(|l| {
                l.target_id.ends_with("missing_doc.md")
                    && l.provenance.as_deref() == Some("markdown_link")
            }),
            "relative markdown link should be recorded with markdown_link provenance: {:?}",
            doc_links
        );
        assert!(
            !doc_links.iter().any(|l| l.target_id.contains("example.com")),
            "external links should be ignored: {:?}",
            doc_links
        );
        assert!(
            !doc_links.iter().any(|l| l.target_id.contains("ignored.md")),
            "fenced code block links should be ignored: {:?}",
            doc_links
        );

        let _ = engine.refresh_links_for_asset(&app).expect("refresh a.py");
        let helper_canon = std::fs::canonicalize(&helper).unwrap_or_else(|_| helper.clone());
        let py_links = engine
            .query_links("asset", &helper_canon.to_string_lossy())
            .expect("query py links");
        assert!(
            py_links.iter().any(|l| l.source_id == app.to_string_lossy()),
            "relative python import pkg/a.py -> pkg/helper.py should be linked: {:?}",
            py_links
        );
    }
}
