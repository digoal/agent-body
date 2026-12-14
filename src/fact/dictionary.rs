use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// 可编辑的语义字典文件模型（默认位于 `~/.agent-body/dictionary.toml`）
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DictionaryFile {
    #[serde(default)]
    pub stopwords: Vec<String>,
    #[serde(default)]
    pub aliases: BTreeMap<String, String>,
}

impl Default for DictionaryFile {
    fn default() -> Self {
        Self {
            stopwords: default_builtin_stopwords()
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            aliases: default_builtin_aliases()
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect(),
        }
    }
}

pub fn default_builtin_aliases() -> &'static [(&'static str, &'static str)] {
    &[
        ("pg", "postgresql"),
        ("psql", "postgresql"),
        ("postgres", "postgresql"),
        ("postgresql", "postgresql"),
        ("k8s", "kubectl"),
        ("kubectl", "kubectl"),
        ("ck", "clickhouse"),
        ("clickhouse", "clickhouse"),
        ("es", "elasticsearch"),
        ("elasticsearch", "elasticsearch"),
        ("prom", "prometheus"),
        ("prometheus", "prometheus"),
        ("py", "python3"),
        ("python", "python3"),
        ("python3", "python3"),
        ("js", "node"),
        ("node", "node"),
        ("nodejs", "node"),
        ("ts", "typescript"),
        ("typescript", "typescript"),
        ("tf", "terraform"),
        ("terraform", "terraform"),
        ("dk", "docker"),
        ("docker", "docker"),
        ("my", "mysql"),
        ("mysql", "mysql"),
        ("rd", "redis"),
        ("redis", "redis"),
        ("fts", "fts5"),
        ("fts5", "fts5"),
        ("vec", "embedding"),
        ("vector", "embedding"),
        ("vectors", "embedding"),
        ("embedding", "embedding"),
        ("embeddings", "embedding"),
        ("向量", "embedding"),
        ("词向量", "embedding"),
        ("rag", "graphrag"),
        ("graphrag", "graphrag"),
        ("sqlite", "sqlite"),
        ("sqlite3", "sqlite"),
        ("duckdb", "duckdb"),
        ("wal", "wal"),
        ("checkpoint", "checkpoint"),
        ("mvcc", "mvcc"),
        ("rrf", "rrf"),
        ("bm25", "bm25"),
        ("mcp", "mcp"),
        ("olap", "olap"),
        ("oltp", "oltp"),
        ("hbm", "hbm"),
        ("gpu", "gpu"),
        ("svg", "svg"),
        ("agent-body", "agent-body"),
        ("agent_body", "agent-body"),
        ("know-how", "knowhow"),
        ("knowhow", "knowhow"),
        ("aopcc", "aopcc"),
        ("shadow_ab", "shadow_ab"),
        ("shadow-ab", "shadow_ab"),
    ]
}

pub fn default_builtin_stopwords() -> &'static [&'static str] {
    &[
        "the", "and", "for", "with", "from", "that", "this", "are", "was", "were", "into", "use",
        "using", "not", "but", "can", "will", "has", "have", "true", "false", "none", "null", "pub",
        "fn", "let", "mut", "self", "str", "string", "vec", "result", "option", "struct", "impl",
        "mod", "http", "https", "com", "org", "users", "digoal", "new", "src", "doc", "docs",
        "markdown", "md", "如果", "但是", "因为", "所以", "可以", "需要", "进行", "实现", "支持",
        "相关", "使用", "通过", "问题", "方案", "我们", "你们", "他们", "以及", "或者", "一个",
        "什么", "如何", "怎么",
    ]
}

pub fn render_dictionary_toml(dict: &DictionaryFile) -> Result<String> {
    let body = toml::to_string_pretty(dict).context("序列化 dictionary.toml 失败")?;
    Ok(format!(
        "# Agent Body 语义字典配置（可直接编辑；启动时自动同步导入数据库并建立索引）\n\
         # - stopwords: 分词与知识图谱构图停用词列表\n\
         # - [aliases]: 术语别名归一化映射（左侧为原词/缩写，右侧为规范词）\n\n{}",
        body
    ))
}

/// 若字典文件不存在则按默认模板生成；返回是否新创建了文件
pub fn ensure_dictionary_file(path: &Path) -> Result<bool> {
    if path.exists() {
        return Ok(false);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("创建字典目录失败: {:?}", parent))?;
        crate::config::restrict_private_permissions(parent, true);
    }
    let content = render_dictionary_toml(&DictionaryFile::default())?;
    std::fs::write(path, content)
        .with_context(|| format!("写入默认字典文件失败: {:?}", path))?;
    crate::config::restrict_private_permissions(path, false);
    Ok(true)
}

pub fn load_dictionary_file(path: &Path) -> Result<DictionaryFile> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("读取字典文件失败: {:?}", path))?;
    let parsed: DictionaryFile = toml::from_str(&raw)
        .with_context(|| format!("解析字典文件失败: {:?}", path))?;
    Ok(parsed)
}

/// 标准化合并磁盘字典与 `[knowledge_graph].aliases`，产出待入库条目 `(kind, term, canonical, source)` 与内容指纹
pub fn build_dictionary_sync_payload(
    file_dict: &DictionaryFile,
    config_aliases: &HashMap<String, String>,
) -> (Vec<(String, String, String, String)>, String) {
    let mut aliases: BTreeMap<String, (String, String)> = BTreeMap::new();
    for (k, v) in &file_dict.aliases {
        let term = k.trim().to_ascii_lowercase();
        let canonical = v.trim().to_ascii_lowercase();
        if !term.is_empty() && !canonical.is_empty() {
            aliases.insert(term, (canonical, "file".to_string()));
        }
    }
    for (k, v) in config_aliases {
        let term = k.trim().to_ascii_lowercase();
        let canonical = v.trim().to_ascii_lowercase();
        if !term.is_empty() && !canonical.is_empty() {
            aliases.insert(term, (canonical, "config".to_string()));
        }
    }

    let mut stopwords: BTreeSet<String> = BTreeSet::new();
    for s in &file_dict.stopwords {
        let term = s.trim().to_ascii_lowercase();
        if !term.is_empty() {
            stopwords.insert(term);
        }
    }

    let mut rows = Vec::with_capacity(aliases.len() + stopwords.len());
    let mut hasher = Sha256::new();
    hasher.update(b"semantic_dictionary_v1\n");
    for (term, (canonical, source)) in aliases {
        hasher.update(b"alias\t");
        hasher.update(term.as_bytes());
        hasher.update(b"\t");
        hasher.update(canonical.as_bytes());
        hasher.update(b"\t");
        hasher.update(source.as_bytes());
        hasher.update(b"\n");
        rows.push(("alias".to_string(), term, canonical, source));
    }
    for term in stopwords {
        hasher.update(b"stopword\t");
        hasher.update(term.as_bytes());
        hasher.update(b"\n");
        rows.push((
            "stopword".to_string(),
            term.clone(),
            term,
            "file".to_string(),
        ));
    }

    let digest = hasher.finalize();
    let fingerprint = digest
        .iter()
        .map(|b| format!("{:02x}", b))
        .collect::<String>();
    (rows, fingerprint)
}
