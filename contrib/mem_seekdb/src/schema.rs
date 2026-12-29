//! OceanBase SeekDB 双时态账本与原生混合检索段 DDL 与确定性向量辅助工具。
//!
//! 所有数据表严格使用 `ext_mem_seekdb__` 前缀隔离，避免与宿主库或其他扩展冲突。

use sha2::{Digest, Sha256};

/// 供 `arch_boundary_check` 与集成测试校验的逻辑 Schema 契约文本。
pub const SEEKDB_SCHEMA_CONTRACT_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS ext_mem_seekdb__epoch_seq (
    id TINYINT NOT NULL PRIMARY KEY,
    current_epoch BIGINT NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS ext_mem_seekdb__events (
    event_id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
    body_id VARCHAR(128) NOT NULL,
    tenant_scope VARCHAR(128) NOT NULL,
    fact_key VARCHAR(256) NOT NULL,
    memory_type VARCHAR(64) NOT NULL,
    evidence_tier VARCHAR(32) NOT NULL,
    content LONGTEXT NOT NULL,
    summary TEXT NULL,
    tags_json TEXT NOT NULL,
    evidence_sha256 CHAR(64) NOT NULL,
    valid_from DATETIME(6) NOT NULL,
    valid_to DATETIME(6) NULL,
    tx_epoch BIGINT NOT NULL,
    tombstoned TINYINT(1) NOT NULL DEFAULT 0,
    embedding_status VARCHAR(32) NOT NULL DEFAULT 'pending',
    salience_score DOUBLE NOT NULL DEFAULT 0.75,
    consolidation_st VARCHAR(32) NOT NULL DEFAULT 'raw',
    source_agent VARCHAR(128) NULL,
    source_session VARCHAR(128) NULL,
    embedding_ref TEXT NULL,
    created_at DATETIME(6) NOT NULL
);
CREATE TABLE IF NOT EXISTS ext_mem_seekdb__segments (
    segment_id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY,
    event_id BIGINT NOT NULL,
    tenant_scope VARCHAR(128) NOT NULL,
    fact_key VARCHAR(256) NOT NULL,
    memory_type VARCHAR(64) NOT NULL,
    content LONGTEXT NOT NULL,
    tags_text TEXT NOT NULL,
    salience_score DOUBLE NOT NULL DEFAULT 0.75,
    tx_epoch BIGINT NOT NULL,
    is_deleted TINYINT(1) NOT NULL DEFAULT 0
);
"#;

/// 返回单调纪元表 DDL（单行行锁递增，保证严格串行 `tx_epoch`）。
pub fn epoch_seq_ddl() -> &'static str {
    "CREATE TABLE IF NOT EXISTS ext_mem_seekdb__epoch_seq (\
        id TINYINT NOT NULL PRIMARY KEY, \
        current_epoch BIGINT NOT NULL DEFAULT 0\
    )"
}

/// 返回双时态事件账本表 DDL。
pub fn events_table_ddl() -> &'static str {
    "CREATE TABLE IF NOT EXISTS ext_mem_seekdb__events (\
        event_id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY, \
        body_id VARCHAR(128) NOT NULL, \
        tenant_scope VARCHAR(128) NOT NULL, \
        fact_key VARCHAR(256) NOT NULL, \
        memory_type VARCHAR(64) NOT NULL, \
        evidence_tier VARCHAR(32) NOT NULL, \
        content LONGTEXT NOT NULL, \
        summary TEXT NULL, \
        tags_json TEXT NOT NULL, \
        evidence_sha256 CHAR(64) NOT NULL, \
        valid_from DATETIME(6) NOT NULL, \
        valid_to DATETIME(6) NULL, \
        tx_epoch BIGINT NOT NULL, \
        tombstoned TINYINT(1) NOT NULL DEFAULT 0, \
        embedding_status VARCHAR(32) NOT NULL DEFAULT 'pending', \
        salience_score DOUBLE NOT NULL DEFAULT 0.75, \
        consolidation_st VARCHAR(32) NOT NULL DEFAULT 'raw', \
        source_agent VARCHAR(128) NULL, \
        source_session VARCHAR(128) NULL, \
        embedding_ref TEXT NULL, \
        created_at DATETIME(6) NOT NULL, \
        INDEX idx_ext_mem_seekdb_events_active (tenant_scope, fact_key, valid_to, tombstoned), \
        INDEX idx_ext_mem_seekdb_events_epoch (tenant_scope, tx_epoch)\
    )"
}

/// 返回活跃检索段表 DDL；当 `vector_dim > 0` 时包含 SeekDB 原生 `VECTOR(dim)` 列。
pub fn segments_table_ddl(vector_dim: usize) -> String {
    let vec_col = if vector_dim > 0 {
        format!(", embedding VECTOR({}) NULL", vector_dim)
    } else {
        String::new()
    };
    format!(
        "CREATE TABLE IF NOT EXISTS ext_mem_seekdb__segments (\
            segment_id BIGINT NOT NULL AUTO_INCREMENT PRIMARY KEY, \
            event_id BIGINT NOT NULL, \
            tenant_scope VARCHAR(128) NOT NULL, \
            fact_key VARCHAR(256) NOT NULL, \
            memory_type VARCHAR(64) NOT NULL, \
            content LONGTEXT NOT NULL, \
            tags_text TEXT NOT NULL, \
            salience_score DOUBLE NOT NULL DEFAULT 0.75, \
            tx_epoch BIGINT NOT NULL, \
            is_deleted TINYINT(1) NOT NULL DEFAULT 0{}\
            , INDEX idx_ext_mem_seekdb_seg_event (event_id), \
            INDEX idx_ext_mem_seekdb_seg_scope (tenant_scope, is_deleted, tx_epoch)\
        )",
        vec_col
    )
}

/// 尝试创建 SeekDB 原生 IK 中文全文索引 DDL。
pub fn fulltext_index_ik_ddl() -> &'static str {
    "CREATE FULLTEXT INDEX idx_ext_mem_seekdb_seg_ft ON ext_mem_seekdb__segments (content, tags_text) WITH PARSER ik"
}

/// 标准 FULLTEXT 索引回退 DDL。
pub fn fulltext_index_default_ddl() -> &'static str {
    "CREATE FULLTEXT INDEX idx_ext_mem_seekdb_seg_ft ON ext_mem_seekdb__segments (content, tags_text)"
}

/// SeekDB 原生 HNSW 向量索引 DDL（基于 `vsag` 库与 `cosine` 距离）。
pub fn vector_index_hnsw_ddl() -> &'static str {
    "CREATE VECTOR INDEX idx_ext_mem_seekdb_seg_vec ON ext_mem_seekdb__segments (embedding) WITH (DISTANCE=cosine, TYPE=hnsw, LIB=vsag)"
}

/// 将任意浮点切片格式化为 SeekDB/OceanBase `VECTOR(N)` 字面量 `[v0,v1,...]`。
pub fn format_vector_literal(vec: &[f32]) -> String {
    let mut out = String::with_capacity(vec.len() * 10 + 2);
    out.push('[');
    for (i, v) in vec.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let safe = if v.is_finite() { *v } else { 0.0 };
        out.push_str(&format!("{:.6}", safe));
    }
    out.push(']');
    out
}

/// 从 `embedding_ref` 解析 JSON 浮点数组（若存在且维度匹配 `dim`）。
pub fn parse_embedding_ref(embedding_ref: Option<&str>, dim: usize) -> Option<Vec<f32>> {
    if dim == 0 {
        return None;
    }
    let raw = embedding_ref?.trim();
    if !raw.starts_with('[') {
        return None;
    }
    let parsed: Vec<f32> = serde_json::from_str(raw).ok()?;
    if parsed.len() == dim && parsed.iter().all(|v| v.is_finite()) {
        Some(parsed)
    } else {
        None
    }
}

/// 基于 SHA-256 + 字符/词 n-gram 特征哈希生成确定性、零外部模型依赖的 L2 归一化向量。
///
/// 仅在未提供外部 embedding 且启用 `vector_dim > 0` 时作为开箱即用演示与回归向量使用；
/// 生产环境建议通过 `embedding_ref` 传入真实语义模型（如 `bge-m3` / `nomic-embed-text`）向量。
pub fn deterministic_feature_vector(text: &str, dim: usize) -> Vec<f32> {
    if dim == 0 {
        return Vec::new();
    }
    let mut acc = vec![0.0f32; dim];
    let normalized = text.trim().to_lowercase();
    if normalized.is_empty() {
        acc[0] = 1.0;
        return acc;
    }
    // 词级哈希特征
    for token in normalized
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '.' | ';' | ':' | '/' | '_' | '-' | '(' | ')' | '[' | ']'))
        .filter(|s| !s.is_empty())
    {
        add_hashed_feature(&mut acc, token.as_bytes(), 1.5);
    }
    // 字符 bigram 覆盖中文与短标识符
    let chars: Vec<char> = normalized.chars().collect();
    if chars.len() >= 2 {
        for win in chars.windows(2) {
            let mut buf = [0u8; 8];
            let mut len = 0usize;
            for ch in win {
                let encoded = ch.encode_utf8(&mut buf[len..]);
                len += encoded.len();
            }
            add_hashed_feature(&mut acc, &buf[..len], 0.8);
        }
    } else {
        add_hashed_feature(&mut acc, normalized.as_bytes(), 1.0);
    }

    let norm = acc.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm > 1e-9 {
        for v in &mut acc {
            *v /= norm;
        }
    } else {
        acc[0] = 1.0;
    }
    acc
}

fn add_hashed_feature(acc: &mut [f32], bytes: &[u8], weight: f32) {
    let dim = acc.len();
    if dim == 0 {
        return;
    }
    let digest = Sha256::digest(bytes);
    let idx_a = u32::from_le_bytes([digest[0], digest[1], digest[2], digest[3]]) as usize % dim;
    let sign_a = if digest[4] & 1 == 0 { 1.0 } else { -1.0 };
    acc[idx_a] += sign_a * weight;

    let idx_b = u32::from_le_bytes([digest[8], digest[9], digest[10], digest[11]]) as usize % dim;
    let sign_b = if digest[12] & 1 == 0 { 1.0 } else { -1.0 };
    acc[idx_b] += sign_b * (weight * 0.5);
}

/// 生成写前证据链 SHA-256 摘要。
pub fn compute_evidence_sha256(
    body_id: &str,
    tenant_scope: &str,
    fact_key: &str,
    content: &str,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(body_id.as_bytes());
    hasher.update(b"\x1f");
    hasher.update(tenant_scope.as_bytes());
    hasher.update(b"\x1f");
    hasher.update(fact_key.as_bytes());
    hasher.update(b"\x1f");
    hasher.update(content.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{:02x}", b));
    }
    out
}

/// 脱敏 MySQL/SeekDB 连接 URL，避免日志或错误信息泄漏口令。
pub fn redact_seekdb_url(raw: &str) -> String {
    let s = raw.trim();
    let Some(scheme_pos) = s.find("://") else {
        return "<redacted>".to_string();
    };
    let rest = &s[scheme_pos + 3..];
    let Some(at_pos) = rest.find('@') else {
        return s.to_string();
    };
    let authority = &rest[..at_pos];
    let after_at = &rest[at_pos + 1..];
    if let Some(colon_pos) = authority.find(':') {
        format!(
            "{}://{}:<redacted>@{}",
            &s[..scheme_pos],
            &authority[..colon_pos],
            after_at
        )
    } else {
        s.to_string()
    }
}

/// 校验 `seekdb_url` 基本安全性与合法性（拦截畸形 scheme 与云元数据地址）。
pub fn validate_seekdb_url(raw: &str) -> anyhow::Result<()> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        anyhow::bail!("seekdb_url 不能为空");
    }
    if !(trimmed.starts_with("mysql://") || trimmed.starts_with("mysqls://")) {
        anyhow::bail!("seekdb_url 必须以 mysql:// 或 mysqls:// 开头");
    }
    if trimmed.contains('\r') || trimmed.contains('\n') {
        anyhow::bail!("seekdb_url 禁止包含换行符");
    }
    let lower = trimmed.to_ascii_lowercase();
    for blocked in ["169.254.169.254", "metadata.google.internal", "100.100.100.200"] {
        if lower.contains(blocked) {
            anyhow::bail!("安全拦截: seekdb_url 禁止指向云元数据地址");
        }
    }
    Ok(())
}
