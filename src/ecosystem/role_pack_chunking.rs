//! FDE 岗位包语料分块、DDL/OpenAPI 抽取、分词摘要与图谱写入辅助模块。

use std::collections::{BTreeMap, HashSet};

use anyhow::Result;
use regex::Regex;
use serde_json::Value;

use crate::ecosystem::role_pack::CorpusSourceSpec;
use crate::storage::models::{FactEdgeRecord, FactNodeRecord};
use crate::storage::Storage;

pub(super) struct CorpusChunk {
    pub(super) kind: String,
    pub(super) locator: String,
    pub(super) title: Option<String>,
    pub(super) text: String,
}

pub(super) fn slot_to_asset_type(slot: &str) -> &'static str {
    match slot {
        "data_schema" => "dataset",
        "system_api" => "config",
        _ => "document",
    }
}

pub(super) fn chunk_corpus_content(source: &CorpusSourceSpec, content: &str) -> Vec<CorpusChunk> {
    let mode = source.chunking.as_deref().unwrap_or(match source.slot.as_str() {
        "data_schema" => "sql_ddl",
        "system_api" => "openapi",
        _ => "heading",
    });
    let chunks = match mode {
        "sql_ddl" => split_by_prefixes(content, &["CREATE TABLE", "CREATE VIEW", "ALTER TABLE"], "ddl_block"),
        "openapi" => split_openapi_chunks(content),
        "paragraph" => split_paragraphs(content),
        _ => split_markdown_headings(content),
    };
    if chunks.is_empty() && !content.trim().is_empty() {
        vec![CorpusChunk {
            kind: "paragraph".to_string(),
            locator: "L1".to_string(),
            title: Some(source.id.clone()),
            text: content.trim().to_string(),
        }]
    } else {
        chunks
    }
}

fn split_markdown_headings(content: &str) -> Vec<CorpusChunk> {
    let mut out = Vec::new();
    let mut title: Option<String> = None;
    let mut buf = Vec::new();
    let mut start_line = 1usize;
    for (idx, line) in content.lines().enumerate() {
        let lineno = idx + 1;
        if line.starts_with('#') {
            if !buf.is_empty() {
                let text = buf.join("\n").trim().to_string();
                if !text.is_empty() {
                    out.push(CorpusChunk {
                        kind: "heading".to_string(),
                        locator: format!("L{start_line}-L{}", lineno.saturating_sub(1)),
                        title: title.clone(),
                        text,
                    });
                }
                buf.clear();
            }
            title = Some(line.trim_start_matches('#').trim().to_string());
            start_line = lineno;
        }
        buf.push(line);
    }
    if !buf.is_empty() {
        let text = buf.join("\n").trim().to_string();
        if !text.is_empty() {
            out.push(CorpusChunk {
                kind: "heading".to_string(),
                locator: format!("L{start_line}"),
                title,
                text,
            });
        }
    }
    out
}

fn split_by_prefixes(content: &str, prefixes: &[&str], kind: &str) -> Vec<CorpusChunk> {
    let mut out = Vec::new();
    let mut buf = Vec::new();
    let mut start_line = 1usize;
    for (idx, line) in content.lines().enumerate() {
        let lineno = idx + 1;
        let upper = line.trim_start().to_ascii_uppercase();
        if prefixes.iter().any(|p| upper.starts_with(p)) && !buf.is_empty() {
            let text = buf.join("\n").trim().to_string();
            if !text.is_empty() {
                out.push(CorpusChunk {
                    kind: kind.to_string(),
                    locator: format!("L{start_line}-L{}", lineno.saturating_sub(1)),
                    title: None,
                    text,
                });
            }
            buf.clear();
            start_line = lineno;
        }
        buf.push(line);
    }
    if !buf.is_empty() {
        let text = buf.join("\n").trim().to_string();
        if !text.is_empty() {
            out.push(CorpusChunk {
                kind: kind.to_string(),
                locator: format!("L{start_line}"),
                title: None,
                text,
            });
        }
    }
    out
}

fn split_openapi_chunks(content: &str) -> Vec<CorpusChunk> {
    let mut out = Vec::new();
    let mut buf = Vec::new();
    let mut title: Option<String> = None;
    let mut start_line = 1usize;
    for (idx, line) in content.lines().enumerate() {
        let lineno = idx + 1;
        let trimmed = line.trim();
        let is_path = trimmed.starts_with('/') && trimmed.ends_with(':');
        if is_path && !buf.is_empty() {
            let text = buf.join("\n").trim().to_string();
            if !text.is_empty() {
                out.push(CorpusChunk {
                    kind: "openapi_path".to_string(),
                    locator: format!("L{start_line}-L{}", lineno.saturating_sub(1)),
                    title: title.clone(),
                    text,
                });
            }
            buf.clear();
            start_line = lineno;
        }
        if is_path {
            title = Some(trimmed.trim_end_matches(':').to_string());
        }
        buf.push(line);
    }
    if !buf.is_empty() {
        let text = buf.join("\n").trim().to_string();
        if !text.is_empty() {
            out.push(CorpusChunk {
                kind: "openapi_path".to_string(),
                locator: format!("L{start_line}"),
                title,
                text,
            });
        }
    }
    out
}

fn split_paragraphs(content: &str) -> Vec<CorpusChunk> {
    content
        .split("\n\n")
        .enumerate()
        .filter_map(|(i, block)| {
            let t = block.trim();
            if t.is_empty() {
                None
            } else {
                Some(CorpusChunk {
                    kind: "paragraph".to_string(),
                    locator: format!("P{}", i + 1),
                    title: None,
                    text: t.to_string(),
                })
            }
        })
        .collect()
}

pub(super) struct ExtractedTable {
    pub(super) name: String,
    pub(super) pii_columns: Vec<String>,
}

pub(super) struct ExtractedDdl {
    pub(super) tables: Vec<ExtractedTable>,
    pub(super) references: Vec<(String, String)>,
}

pub(super) fn extract_ddl_entities(sql: &str) -> ExtractedDdl {
    let mut tables = Vec::new();
    let mut references = Vec::new();
    let Ok(tbl_re) = Regex::new(r"(?is)CREATE\s+TABLE\s+(?:IF\s+NOT\s+EXISTS\s+)?([a-zA-Z0-9_.]+)\s*\((.*?)\);") else {
        return ExtractedDdl { tables, references };
    };
    let Ok(ref_re) = Regex::new(r"(?is)REFERENCES\s+([a-zA-Z0-9_.]+)") else {
        return ExtractedDdl { tables, references };
    };
    for cap in tbl_re.captures_iter(sql) {
        let Some(name_m) = cap.get(1) else { continue };
        let Some(body_m) = cap.get(2) else { continue };
        let name = name_m.as_str().to_string();
        let body = body_m.as_str();
        let mut pii_columns = Vec::new();
        for line in body.lines() {
            let low = line.to_ascii_lowercase();
            for marker in ["email", "phone", "mobile", "id_card", "ssn", "passport"] {
                if low.contains(marker) {
                    if let Some(col) = line.split_whitespace().next() {
                        let c = col.trim_matches(|ch: char| ch == '"' || ch == ',').to_string();
                        if !pii_columns.contains(&c) {
                            pii_columns.push(c);
                        }
                    }
                }
            }
        }
        for rcap in ref_re.captures_iter(body) {
            if let Some(parent) = rcap.get(1) {
                references.push((name.clone(), parent.as_str().to_string()));
            }
        }
        tables.push(ExtractedTable { name, pii_columns });
    }
    ExtractedDdl { tables, references }
}

pub(super) fn extract_openapi_paths(raw: &str) -> Vec<String> {
    let mut paths = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if (trimmed.starts_with("/v") || trimmed.starts_with("/api")) && trimmed.ends_with(':') {
            let p = trimmed.trim_end_matches(':').to_string();
            if !paths.contains(&p) {
                paths.push(p);
            }
        }
    }
    paths
}

pub(super) fn extract_match_tokens(text: &str) -> HashSet<String> {
    let stop: HashSet<&str> = [
        "the", "and", "for", "with", "from", "into", "that", "this", "not", "all", "are",
        "must", "without", "clause", "table", "deny", "allow", "require", "block", "sql",
        "execute", "postgres", "ops",
    ]
    .into_iter()
    .collect();
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|t| t.len() >= 3 && !stop.contains(*t))
        .map(str::to_string)
        .collect()
}

pub(crate) fn summarize_snippet(text: &str, max_chars: usize) -> String {
    let clean = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = clean.chars().take(max_chars).collect();
    if clean.chars().count() > max_chars {
        out.push('…');
    }
    out
}

pub(super) fn upsert_node(
    storage: &Storage,
    id: &str,
    node_type: &str,
    name: &str,
    label: &str,
    properties: Value,
) -> Result<()> {
    storage.upsert_fact_node(&FactNodeRecord {
        id: id.to_string(),
        node_type: node_type.to_string(),
        name: name.to_string(),
        label: label.to_string(),
        properties,
        updated_at: None,
    })
}

pub(super) fn upsert_edge(
    storage: &Storage,
    source_id: &str,
    target_id: &str,
    relation: &str,
    evidence_tier: &str,
    properties: Value,
) -> Result<()> {
    let mut merged = BTreeMap::new();
    if let Value::Object(map) = properties {
        for (k, v) in map {
            merged.insert(k, v);
        }
    }
    storage.upsert_fact_edge(&FactEdgeRecord {
        id: None,
        source_id: source_id.to_string(),
        target_id: target_id.to_string(),
        relation: relation.to_string(),
        properties: serde_json::to_value(merged)?,
        confidence: 1.0,
        evidence_tier: evidence_tier.to_string(),
        weight: 1.0,
        direction_kind: "forward_dependency".to_string(),
        updated_at: None,
    })
}
