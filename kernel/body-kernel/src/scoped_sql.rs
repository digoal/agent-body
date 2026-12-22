//! 扩展私有物理表沙盒 SQL 解析与前缀隔离执行器 (`ScopedSqlExecutor`)

use anyhow::bail;
use rusqlite::Connection;

/// 扩展私有 SQL 沙盒校验与执行器
///
/// 强制拦截任何未以 `table_prefix` (`ext_<ext_id>__`) 开头的
/// `CREATE TABLE` / `CREATE INDEX` / `INSERT` / `UPDATE` / `DELETE` / `DROP` / `ALTER` 语句，
/// 防止扩展跨命名空间读写其他扩展或内核系统表。
pub struct ScopedSqlExecutor;

impl ScopedSqlExecutor {
    /// 校验 `ext_id` 与 `table_prefix` 一致性，并严格解析 SQL 脚本中每条语句
    pub fn validate_scoped_sql(ext_id: &str, table_prefix: &str, sql: &str) -> anyhow::Result<Vec<String>> {
        validate_prefix_contract(ext_id, table_prefix)?;
        let statements = split_sql_statements(sql)?;
        if statements.is_empty() {
            bail!("扩展 '{ext_id}' 迁移 SQL 不能为空");
        }
        for stmt in &statements {
            validate_statement_target(ext_id, table_prefix, stmt)?;
        }
        Ok(statements)
    }

    /// 在 SQLite 连接事务内执行已通过前缀隔离校验的迁移语句
    pub fn execute_on_sqlite(
        conn: &Connection,
        ext_id: &str,
        table_prefix: &str,
        sql: &str,
    ) -> anyhow::Result<usize> {
        let statements = Self::validate_scoped_sql(ext_id, table_prefix, sql)?;
        let tx = conn.unchecked_transaction()?;
        for stmt in &statements {
            tx.execute_batch(stmt)?;
        }
        tx.commit()?;
        Ok(statements.len())
    }
}

fn validate_prefix_contract(ext_id: &str, table_prefix: &str) -> anyhow::Result<()> {
    let trimmed_id = ext_id.trim();
    if trimmed_id.is_empty()
        || !trimmed_id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    {
        bail!("非法扩展 ID '{ext_id}'");
    }
    let expected = format!("ext_{trimmed_id}__");
    if table_prefix != expected {
        bail!("扩展 '{ext_id}' 的 table_prefix '{table_prefix}' 必须严格等于 '{expected}'");
    }
    Ok(())
}

/// 剥离 SQL 注释并按语句切分（保留单引号字符串字面量内部的分号与完整 UTF-8 字符）
fn split_sql_statements(sql: &str) -> anyhow::Result<Vec<String>> {
    let mut cleaned = String::with_capacity(sql.len());
    let chars: Vec<char> = sql.chars().collect();
    let mut i = 0usize;
    let mut in_single_quote = false;
    let mut in_double_quote = false;

    while i < chars.len() {
        let ch = chars[i];
        if in_single_quote {
            cleaned.push(ch);
            if ch == '\'' {
                if i + 1 < chars.len() && chars[i + 1] == '\'' {
                    cleaned.push('\'');
                    i += 2;
                    continue;
                }
                in_single_quote = false;
            }
            i += 1;
            continue;
        }
        if in_double_quote {
            cleaned.push(ch);
            if ch == '"' {
                if i + 1 < chars.len() && chars[i + 1] == '"' {
                    cleaned.push('"');
                    i += 2;
                    continue;
                }
                in_double_quote = false;
            }
            i += 1;
            continue;
        }
        if ch == '\'' {
            in_single_quote = true;
            cleaned.push(ch);
            i += 1;
            continue;
        }
        if ch == '"' {
            in_double_quote = true;
            cleaned.push(ch);
            i += 1;
            continue;
        }
        if ch == '-' && i + 1 < chars.len() && chars[i + 1] == '-' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if ch == '/' && i + 1 < chars.len() && chars[i + 1] == '*' {
            i += 2;
            let mut closed = false;
            while i + 1 < chars.len() {
                if chars[i] == '*' && chars[i + 1] == '/' {
                    i += 2;
                    closed = true;
                    break;
                }
                i += 1;
            }
            if !closed {
                bail!("SQL 存在未闭合块注释");
            }
            cleaned.push(' ');
            continue;
        }
        cleaned.push(ch);
        i += 1;
    }

    if in_single_quote || in_double_quote {
        bail!("SQL 存在未闭合引号");
    }

    let mut out = Vec::new();
    let mut current = String::new();
    let mut in_sq = false;
    let mut in_dq = false;
    let c_chars: Vec<char> = cleaned.chars().collect();
    let mut idx = 0usize;
    while idx < c_chars.len() {
        let ch = c_chars[idx];
        if ch == '\'' && !in_dq {
            current.push(ch);
            if in_sq && idx + 1 < c_chars.len() && c_chars[idx + 1] == '\'' {
                current.push('\'');
                idx += 2;
                continue;
            }
            in_sq = !in_sq;
        } else if ch == '"' && !in_sq {
            current.push(ch);
            if in_dq && idx + 1 < c_chars.len() && c_chars[idx + 1] == '"' {
                current.push('"');
                idx += 2;
                continue;
            }
            in_dq = !in_dq;
        } else if ch == ';' && !in_sq && !in_dq {
            let trimmed = current.trim();
            if !trimmed.is_empty() {
                out.push(trimmed.to_string());
            }
            current.clear();
        } else {
            current.push(ch);
        }
        idx += 1;
    }
    let tail = current.trim();
    if !tail.is_empty() {
        out.push(tail.to_string());
    }
    Ok(out)
}

#[derive(Debug, Clone)]
struct SqlToken {
    raw: String,
    upper: String,
    is_string_literal: bool,
}

fn tokenize_all(stmt: &str) -> Vec<SqlToken> {
    let mut tokens = Vec::new();
    let mut buf = String::new();
    let mut chars = stmt.chars().peekable();
    let push_buf = |tokens: &mut Vec<SqlToken>, buf: &mut String| {
        if !buf.is_empty() {
            let raw = std::mem::take(buf);
            let upper = raw.to_ascii_uppercase();
            tokens.push(SqlToken {
                raw,
                upper,
                is_string_literal: false,
            });
        }
    };

    while let Some(ch) = chars.next() {
        if ch.is_whitespace() {
            push_buf(&mut tokens, &mut buf);
        } else if matches!(ch, '(' | ')' | ',' | ';') {
            push_buf(&mut tokens, &mut buf);
            let s = ch.to_string();
            tokens.push(SqlToken {
                raw: s.clone(),
                upper: s,
                is_string_literal: false,
            });
        } else if ch == '\'' {
            push_buf(&mut tokens, &mut buf);
            let mut lit = String::new();
            while let Some(inner) = chars.next() {
                if inner == '\'' {
                    if chars.peek() == Some(&'\'') {
                        chars.next();
                        lit.push('\'');
                        continue;
                    }
                    break;
                }
                lit.push(inner);
            }
            tokens.push(SqlToken {
                raw: lit,
                upper: String::new(),
                is_string_literal: true,
            });
        } else if ch == '"' || ch == '`' {
            push_buf(&mut tokens, &mut buf);
            let quote = ch;
            let mut ident = String::new();
            while let Some(inner) = chars.next() {
                if inner == quote {
                    if chars.peek() == Some(&quote) {
                        chars.next();
                        ident.push(quote);
                        continue;
                    }
                    break;
                }
                ident.push(inner);
            }
            let upper = ident.to_ascii_uppercase();
            tokens.push(SqlToken {
                raw: ident,
                upper,
                is_string_literal: false,
            });
        } else if ch == '[' {
            push_buf(&mut tokens, &mut buf);
            let mut ident = String::new();
            for inner in chars.by_ref() {
                if inner == ']' {
                    break;
                }
                ident.push(inner);
            }
            let upper = ident.to_ascii_uppercase();
            tokens.push(SqlToken {
                raw: ident,
                upper,
                is_string_literal: false,
            });
        } else {
            buf.push(ch);
        }
    }
    push_buf(&mut tokens, &mut buf);
    tokens
}

fn check_prefixed_ident(ext_id: &str, prefix: &str, ident: &str, stmt: &str) -> anyhow::Result<()> {
    if ident.contains('.') {
        bail!("扩展 '{ext_id}' SQL 禁止跨 schema/数据库限定表名 '{ident}': {stmt}");
    }
    if !ident.starts_with(prefix) || ident.len() <= prefix.len() {
        bail!(
            "扩展 '{ext_id}' SQL 目标对象 '{ident}' 必须严格以 '{prefix}' 开头: {stmt}"
        );
    }
    let suffix = &ident[prefix.len()..];
    if !suffix
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        bail!("扩展 '{ext_id}' SQL 目标对象 '{ident}' 包含非法字符");
    }
    Ok(())
}

fn validate_all_table_references(
    ext_id: &str,
    prefix: &str,
    stmt: &str,
    tokens: &[SqlToken],
) -> anyhow::Result<()> {
    const FORBIDDEN_KEYWORDS: &[&str] = &[
        "ATTACH",
        "DETACH",
        "PRAGMA",
        "VACUUM",
        "TRIGGER",
        "VIEW",
        "VIRTUAL",
        "TEMP",
        "TEMPORARY",
        "EXPLAIN",
        "REINDEX",
        "ANALYZE",
        "WITH",
        "SAVEPOINT",
        "RELEASE",
    ];
    let kw = |idx: usize| -> &str {
        tokens
            .get(idx)
            .filter(|t| !t.is_string_literal)
            .map(|t| t.upper.as_str())
            .unwrap_or("")
    };
    let raw = |idx: usize| -> &str {
        tokens
            .get(idx)
            .filter(|t| !t.is_string_literal)
            .map(|t| t.raw.as_str())
            .unwrap_or("")
    };

    for (i, tok) in tokens.iter().enumerate() {
        if tok.is_string_literal {
            continue;
        }
        let u = tok.upper.as_str();
        if FORBIDDEN_KEYWORDS.contains(&u) {
            bail!("扩展 '{ext_id}' 迁移沙盒禁止出现关键字 '{u}': {stmt}");
        }
        match u {
            "FROM" | "JOIN" => {
                // 允许子查询 FROM (SELECT ...)（子查询内部的 FROM/JOIN 也会被外层循环校验），
                // 同时必须沿逗号连接列表 (FROM t1, t2, ...) 逐一校验所有表引用，防止 Comma-Join 跨表读取绕过。
                let mut pos = i + 1;
                loop {
                    if pos >= tokens.len() {
                        break;
                    }
                    let next_raw = raw(pos);
                    if next_raw == "(" {
                        let mut depth = 0usize;
                        while pos < tokens.len() {
                            match raw(pos) {
                                "(" => depth += 1,
                                ")" => {
                                    depth = depth.saturating_sub(1);
                                    if depth == 0 {
                                        pos += 1;
                                        break;
                                    }
                                }
                                _ => {}
                            }
                            pos += 1;
                        }
                    } else {
                        check_prefixed_ident(ext_id, prefix, next_raw, stmt)?;
                        pos += 1;
                    }
                    // 跳过可选别名: [AS] alias
                    let is_clause_kw = |k: &str| {
                        matches!(
                            k,
                            "" | ","
                                | ")"
                                | ";"
                                | "WHERE"
                                | "GROUP"
                                | "HAVING"
                                | "WINDOW"
                                | "ORDER"
                                | "LIMIT"
                                | "OFFSET"
                                | "UNION"
                                | "INTERSECT"
                                | "EXCEPT"
                                | "ON"
                                | "USING"
                                | "SET"
                                | "VALUES"
                                | "RETURNING"
                                | "INNER"
                                | "LEFT"
                                | "RIGHT"
                                | "FULL"
                                | "CROSS"
                                | "NATURAL"
                                | "OUTER"
                                | "JOIN"
                                | "FROM"
                                | "INTO"
                                | "INDEXED"
                                | "NOT"
                                | "FOR"
                                | "FETCH"
                        )
                    };
                    if kw(pos) == "AS" {
                        if pos + 1 >= tokens.len() || raw(pos + 1) == "," || is_clause_kw(kw(pos + 1)) {
                            bail!("扩展 '{ext_id}' 迁移沙盒检测到不完整的 AS 别名: {stmt}");
                        }
                        pos += 2;
                    } else if pos < tokens.len() && !is_clause_kw(kw(pos)) {
                        pos += 1;
                    }
                    // 跳过 SQLite 索引提示: INDEXED BY <prefixed_index> | NOT INDEXED
                    if kw(pos) == "INDEXED" && kw(pos + 1) == "BY" {
                        check_prefixed_ident(ext_id, prefix, raw(pos + 2), stmt)?;
                        pos += 3;
                    } else if kw(pos) == "NOT" && kw(pos + 1) == "INDEXED" {
                        pos += 2;
                    }
                    if raw(pos) == "," {
                        pos += 1;
                    } else {
                        let tail = kw(pos);
                        if !is_clause_kw(tail) || matches!(tail, "INDEXED" | "NOT") {
                            bail!(
                                "扩展 '{ext_id}' 迁移沙盒在 FROM/JOIN 子句检测到非法尾随 token '{tail}': {stmt}"
                            );
                        }
                        break;
                    }
                }
            }
            "INTO" => {
                check_prefixed_ident(ext_id, prefix, raw(i + 1), stmt)?;
            }
            "REFERENCES" => {
                check_prefixed_ident(ext_id, prefix, raw(i + 1), stmt)?;
            }
            "RENAME" if kw(i + 1) == "TO" => {
                check_prefixed_ident(ext_id, prefix, raw(i + 2), stmt)?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn validate_statement_target(ext_id: &str, prefix: &str, stmt: &str) -> anyhow::Result<()> {
    let tokens = tokenize_all(stmt);
    if tokens.is_empty() {
        return Ok(());
    }
    let upper: Vec<String> = tokens
        .iter()
        .map(|t| {
            if t.is_string_literal {
                String::new()
            } else {
                t.upper.clone()
            }
        })
        .collect();
    let raws: Vec<String> = tokens
        .iter()
        .map(|t| {
            if t.is_string_literal {
                String::new()
            } else {
                t.raw.clone()
            }
        })
        .collect();
    let kw = |idx: usize| upper.get(idx).map(String::as_str).unwrap_or("");
    let raw = |idx: usize| raws.get(idx).map(String::as_str).unwrap_or("");

    // 全语句级表引用与危险关键字校验（拦截 CTAS、子查询、JOIN、UPDATE FROM、RENAME TO、REFERENCES 等跨表逃逸）
    validate_all_table_references(ext_id, prefix, stmt, &tokens)?;

    match kw(0) {
        "CREATE" => validate_create(ext_id, prefix, stmt, &upper, &raws),
        "INSERT" => {
            let mut pos = 1usize;
            if kw(pos) == "OR" {
                pos += 2;
            }
            if kw(pos) != "INTO" {
                bail!("扩展 '{ext_id}' INSERT 语句语法无效: {stmt}");
            }
            check_prefixed_ident(ext_id, prefix, raw(pos + 1), stmt)
        }
        "UPDATE" => {
            let mut pos = 1usize;
            if kw(pos) == "OR" {
                pos += 2;
            }
            check_prefixed_ident(ext_id, prefix, raw(pos), stmt)
        }
        "DELETE" => {
            if kw(1) != "FROM" {
                bail!("扩展 '{ext_id}' DELETE 语句必须显式包含 FROM: {stmt}");
            }
            check_prefixed_ident(ext_id, prefix, raw(2), stmt)
        }
        "DROP" => {
            let obj = kw(1);
            if obj != "TABLE" && obj != "INDEX" {
                bail!("扩展 '{ext_id}' 仅允许 DROP TABLE 或 DROP INDEX: {stmt}");
            }
            let pos = if kw(2) == "IF" && kw(3) == "EXISTS" {
                4
            } else {
                2
            };
            check_prefixed_ident(ext_id, prefix, raw(pos), stmt)
        }
        "ALTER" => {
            if kw(1) != "TABLE" {
                bail!("扩展 '{ext_id}' 仅允许 ALTER TABLE: {stmt}");
            }
            check_prefixed_ident(ext_id, prefix, raw(2), stmt)
        }
        other => bail!("扩展 '{ext_id}' 迁移沙盒禁止执行 '{other}' 语句: {stmt}"),
    }
}

fn validate_create(
    ext_id: &str,
    prefix: &str,
    stmt: &str,
    upper: &[String],
    tokens: &[String],
) -> anyhow::Result<()> {
    let kw = |idx: usize| upper.get(idx).map(String::as_str).unwrap_or("");
    let raw = |idx: usize| tokens.get(idx).map(String::as_str).unwrap_or("");

    let mut pos = 1usize;
    let is_unique = if kw(pos) == "UNIQUE" {
        pos += 1;
        true
    } else {
        false
    };

    match kw(pos) {
        "TABLE" if !is_unique => {
            pos += 1;
            if kw(pos) == "IF" && kw(pos + 1) == "NOT" && kw(pos + 2) == "EXISTS" {
                pos += 3;
            }
            check_prefixed_ident(ext_id, prefix, raw(pos), stmt)
        }
        "INDEX" => {
            pos += 1;
            if kw(pos) == "IF" && kw(pos + 1) == "NOT" && kw(pos + 2) == "EXISTS" {
                pos += 3;
            }
            let idx_name = raw(pos);
            check_prefixed_ident(ext_id, prefix, idx_name, stmt)?;
            if kw(pos + 1) != "ON" {
                bail!("扩展 '{ext_id}' CREATE INDEX 缺少 ON 子句: {stmt}");
            }
            check_prefixed_ident(ext_id, prefix, raw(pos + 2), stmt)
        }
        other => bail!("扩展 '{ext_id}' 迁移沙盒禁止 CREATE {other}: {stmt}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_sql_allows_valid_prefixed_ddl_and_dml() {
        let sql = r#"
            -- 私有表初始化
            CREATE TABLE IF NOT EXISTS ext_demo_a__items (
                id TEXT PRIMARY KEY,
                note TEXT NOT NULL DEFAULT 'a;b'
            );
            CREATE INDEX IF NOT EXISTS ext_demo_a__idx_note ON ext_demo_a__items(note);
            INSERT INTO ext_demo_a__items (id, note) VALUES ('1', 'ok');
            UPDATE ext_demo_a__items SET note = 'updated' WHERE id = '1';
            DELETE FROM ext_demo_a__items WHERE id = '2';
            ALTER TABLE ext_demo_a__items ADD COLUMN tag TEXT;
            DROP INDEX IF EXISTS ext_demo_a__idx_note;
        "#;
        let stmts = ScopedSqlExecutor::validate_scoped_sql("demo_a", "ext_demo_a__", sql).unwrap();
        assert_eq!(stmts.len(), 7);
    }

    #[test]
    fn scoped_sql_blocks_cross_extension_and_system_tables() {
        let bad_cases = [
            "CREATE TABLE body_cat_extension (id TEXT);",
            "CREATE TABLE ext_other__secret (id TEXT);",
            "CREATE INDEX ext_demo_a__idx ON body_cat_proc(proc_name);",
            "CREATE INDEX bad_idx ON ext_demo_a__items(id);",
            "INSERT INTO ext_other__items (id) VALUES ('x');",
            "UPDATE kernel_entities SET entity_id = 'x';",
            "DELETE FROM kernel_leases;",
            "DROP TABLE body_cat_hook;",
            "ALTER TABLE main.ext_demo_a__items ADD COLUMN x TEXT;",
            "PRAGMA writable_schema = ON;",
            "ATTACH DATABASE '/tmp/evil.db' AS evil;",
        ];
        for sql in bad_cases {
            let res = ScopedSqlExecutor::validate_scoped_sql("demo_a", "ext_demo_a__", sql);
            assert!(res.is_err(), "expected rejection for SQL: {sql}");
        }
    }

    #[test]
    fn test_p0_18_and_p1_53_scoped_sql_blocks_ctas_subquery_rename_and_preserves_utf8() {
        // P0-18: CTAS、子查询、JOIN、UPDATE FROM、RENAME TO、REFERENCES、WITH 跨表逃逸全部必须拦截
        let bypass_cases = [
            "CREATE TABLE ext_demo_a__dump AS SELECT * FROM body_cat_extension;",
            "INSERT INTO ext_demo_a__dump SELECT * FROM kernel_entities;",
            "UPDATE ext_demo_a__items SET note = 'x' FROM body_cat_proc WHERE 1=1;",
            "DELETE FROM ext_demo_a__items WHERE id IN (SELECT entity_id FROM kernel_entities);",
            "ALTER TABLE ext_demo_a__items RENAME TO body_cat_extension;",
            "CREATE TABLE ext_demo_a__fk (id TEXT, ref_id TEXT REFERENCES kernel_entities(id));",
            "CREATE TRIGGER ext_demo_a__trg AFTER INSERT ON ext_demo_a__items BEGIN DELETE FROM kernel_entities; END;",
            "CREATE VIEW ext_demo_a__v AS SELECT * FROM kernel_entities;",
            "WITH cte AS (SELECT * FROM kernel_entities) INSERT INTO ext_demo_a__items SELECT * FROM cte;",
            "INSERT INTO ext_demo_a__items SELECT a.id FROM ext_demo_a__items a JOIN kernel_entities b ON a.id = b.entity_id;",
            "INSERT INTO ext_demo_a__dump SELECT b.* FROM ext_demo_a__items a, kernel_entities b;",
            "CREATE TABLE ext_demo_a__dump AS SELECT * FROM ext_demo_a__items, sqlite_master;",
            "DELETE FROM ext_demo_a__items WHERE EXISTS (SELECT 1 FROM ext_demo_a__items, body_cat_extension);",
            "INSERT INTO ext_demo_a__dump SELECT * FROM (SELECT id FROM ext_demo_a__items) s, kernel_entities;",
            // F-001: SQLite INDEXED BY / NOT INDEXED 与多余别名 token 绕过逗号连接校验
            "INSERT INTO ext_demo_a__dump SELECT * FROM ext_demo_a__a INDEXED BY ext_demo_a__i, assets;",
            "INSERT INTO ext_demo_a__dump SELECT * FROM ext_demo_a__a NOT INDEXED, memories;",
            "INSERT INTO ext_demo_a__dump SELECT * FROM ext_demo_a__a a b, assets;",
            "INSERT INTO ext_demo_a__dump SELECT * FROM ext_demo_a__a INDEXED BY other_idx;",
        ];
        for sql in bypass_cases {
            let res = ScopedSqlExecutor::validate_scoped_sql("demo_a", "ext_demo_a__", sql);
            assert!(res.is_err(), "P0-18 must reject bypass SQL: {sql}");
        }

        // 合法的带索引提示与多表逗号连接
        let indexed_ok =
            "INSERT INTO ext_demo_a__dump SELECT * FROM ext_demo_a__a AS a INDEXED BY ext_demo_a__idx, ext_demo_a__b b NOT INDEXED;";
        assert!(
            ScopedSqlExecutor::validate_scoped_sql("demo_a", "ext_demo_a__", indexed_ok).is_ok(),
            "valid INDEXED BY / NOT INDEXED scoped query should pass"
        );

        // P1-53: 含中文/多字节 UTF-8 字面量的合法迁移 SQL 不得损坏编码，且字面量内关键字不误报
        let utf8_sql = "INSERT INTO ext_demo_a__items (id, note) VALUES ('中文ID', '测试包含 SELECT FROM kernel_entities; 的中文备注');";
        let stmts = ScopedSqlExecutor::validate_scoped_sql("demo_a", "ext_demo_a__", utf8_sql)
            .expect("valid UTF-8 SQL should pass");
        assert_eq!(stmts.len(), 1);
        assert!(
            stmts[0].contains("中文ID") && stmts[0].contains("的中文备注"),
            "UTF-8 字符被破坏: {}",
            stmts[0]
        );
    }
}
