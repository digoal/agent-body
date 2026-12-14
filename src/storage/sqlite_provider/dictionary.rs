use std::collections::HashMap;
use std::path::Path;
use anyhow::Result;
use rusqlite::{params, OptionalExtension};

use super::SqliteStorageProvider;
use crate::fact::dictionary::{
    build_dictionary_sync_payload, ensure_dictionary_file, load_dictionary_file,
};
use crate::fact::AliasCanonicalizer;

const DICTIONARY_SHA_KEY: &str = "semantic_dictionary_sha256";

impl SqliteStorageProvider {
    /// 将可编辑字典文件与配置别名幂等同步至 SQLite `semantic_dictionary` 表（指纹一致且非空时零写入跳过）
    pub fn sync_semantic_dictionary_if_needed(
        &self,
        dict_path: &Path,
        config_aliases: &HashMap<String, String>,
    ) -> Result<bool> {
        ensure_dictionary_file(dict_path)?;
        let file_dict = load_dictionary_file(dict_path)?;
        let (rows, fingerprint) = build_dictionary_sync_payload(&file_dict, config_aliases);

        let mut conn = self.lock_conn()?;
        let stored_sha: Option<String> = conn
            .query_row(
                "SELECT value FROM config WHERE key = ?1",
                params![DICTIONARY_SHA_KEY],
                |row| row.get(0),
            )
            .optional()?;
        let has_rows: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM semantic_dictionary LIMIT 1)",
                [],
                |row| row.get(0),
            )
            .unwrap_or(false);

        if has_rows && stored_sha.as_deref() == Some(fingerprint.as_str()) {
            return Ok(false);
        }

        let tx = conn.transaction()?;
        tx.execute("DELETE FROM semantic_dictionary", [])?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO semantic_dictionary (kind, term, canonical, source, updated_at)
                 VALUES (?1, ?2, ?3, ?4, strftime('%Y-%m-%dT%H:%M:%f+00:00','now'))
                 ON CONFLICT(kind, term) DO UPDATE SET
                   canonical = excluded.canonical,
                   source = excluded.source,
                   updated_at = excluded.updated_at",
            )?;
            for (kind, term, canonical, source) in &rows {
                stmt.execute(params![kind, term, canonical, source])?;
            }
        }
        tx.execute(
            "INSERT INTO config(key, value, updated_at)
             VALUES (?1, ?2, strftime('%Y-%m-%dT%H:%M:%f+00:00','now'))
             ON CONFLICT(key) DO UPDATE SET
               value = excluded.value,
               updated_at = excluded.updated_at",
            params![DICTIONARY_SHA_KEY, fingerprint],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// 从数据库 `semantic_dictionary` 表加载术语别名与停用词构建 `AliasCanonicalizer`（空表时回退默认字典）
    pub fn load_alias_canonicalizer(&self) -> Result<AliasCanonicalizer> {
        let conn = self.lock_conn()?;
        let mut stmt =
            conn.prepare("SELECT kind, term, canonical FROM semantic_dictionary")?;
        let mut rows = stmt.query([])?;
        let mut aliases = Vec::new();
        let mut stopwords = Vec::new();
        while let Some(row) = rows.next()? {
            let kind: String = row.get(0)?;
            let term: String = row.get(1)?;
            let canonical: String = row.get(2)?;
            match kind.as_str() {
                "alias" => aliases.push((term, canonical)),
                "stopword" => stopwords.push(term),
                _ => {}
            }
        }
        if aliases.is_empty() && stopwords.is_empty() {
            return Ok(AliasCanonicalizer::default());
        }
        Ok(AliasCanonicalizer::from_entries(aliases, stopwords))
    }

    /// 利用 `idx_semantic_dict_kind_term` 复合索引快速反查单条术语规范词
    pub fn lookup_dictionary_alias(&self, term: &str) -> Result<Option<String>> {
        let normalized = term.trim().to_ascii_lowercase();
        if normalized.is_empty() {
            return Ok(None);
        }
        let conn = self.lock_conn()?;
        let canonical = conn
            .query_row(
                "SELECT canonical FROM semantic_dictionary WHERE kind = 'alias' AND term = ?1",
                params![normalized],
                |row| row.get(0),
            )
            .optional()?;
        Ok(canonical)
    }

    /// 利用 `idx_semantic_dict_kind_term` 复合索引快速判断停用词
    pub fn is_dictionary_stopword(&self, term: &str) -> Result<bool> {
        let normalized = term.trim().to_ascii_lowercase();
        if normalized.is_empty() {
            return Ok(false);
        }
        let conn = self.lock_conn()?;
        let exists: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM semantic_dictionary WHERE kind = 'stopword' AND term = ?1 LIMIT 1",
                params![normalized],
                |row| row.get(0),
            )
            .optional()?;
        Ok(exists.is_some())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use crate::config::Config;
    use crate::fact::tokenize_terms;
    use crate::storage::Storage;

    #[test]
    fn test_dictionary_file_creation_sync_edit_and_index_lookup() {
        let dir = tempfile::tempdir().expect("tempdir");
        let data_dir = dir.path().join(".agent-body");
        std::fs::create_dir_all(&data_dir).expect("create data_dir");

        let cfg = Config {
            data_dir: data_dir.clone(),
            db_path: data_dir.join("body.db"),
            ..Default::default()
        };
        let dict_path = cfg.dictionary_path();
        assert!(!dict_path.exists());

        // 1. 首次启动自动生成 dictionary.toml 并导入 semantic_dictionary 表
        let storage = Storage::from_config(&cfg).expect("from_config");
        assert!(dict_path.exists(), "dictionary.toml should be auto-created");
        assert_eq!(
            storage.lookup_dictionary_alias("pg").expect("lookup pg").as_deref(),
            Some("postgresql")
        );
        assert!(storage.is_dictionary_stopword("the").expect("stopword the"));

        // 2. 指纹未变化时二次同步零写入跳过
        let changed = storage
            .sync_semantic_dictionary(&dict_path, &cfg.knowledge_graph.aliases)
            .expect("sync unchanged");
        assert!(!changed, "unchanged dictionary should skip rewrite");

        // 3. 编辑 dictionary.toml 新增别名与停用词后，启动同步立即生效
        let mut raw = std::fs::read_to_string(&dict_path).expect("read dict");
        raw.push_str("\n# custom test entries\n");
        let edited = raw.replace(
            "stopwords = [",
            "stopwords = [\n    \"noiseword\",",
        ) + "\nkv = \"keyvalue\"\n";
        std::fs::write(&dict_path, edited).expect("write edited dict");

        let storage2 = Storage::from_config(&cfg).expect("from_config reload");
        assert_eq!(
            storage2.lookup_dictionary_alias("kv").expect("lookup kv").as_deref(),
            Some("keyvalue")
        );
        assert!(storage2.is_dictionary_stopword("noiseword").expect("stopword noiseword"));

        let canon = storage2.load_alias_canonicalizer();
        assert_eq!(canon.canonicalize("kv"), "keyvalue");
        let tokens = tokenize_terms("kv noiseword engine", &canon);
        assert!(tokens.contains(&"keyvalue".to_string()));
        assert!(!tokens.contains(&"noiseword".to_string()));

        // 4. 验证 SQLite 查询计划命中索引（kind, term 走唯一索引，canonical 走 idx_semantic_dict_canonical）
        {
            let sqlite = storage2.sqlite.as_ref().expect("sqlite provider");
            let conn = sqlite.lock_conn().expect("lock_conn");
            let plan: String = conn
                .query_row(
                    "EXPLAIN QUERY PLAN SELECT canonical FROM semantic_dictionary WHERE kind = 'alias' AND term = 'kv'",
                    [],
                    |row| row.get::<_, String>(3),
                )
                .expect("explain query plan");
            assert!(
                plan.contains("USING INDEX") && plan.contains("kind=? AND term=?"),
                "expected index search on (kind, term), got: {}",
                plan
            );
            let canonical_plan: String = conn
                .query_row(
                    "EXPLAIN QUERY PLAN SELECT term FROM semantic_dictionary WHERE canonical = 'postgresql'",
                    [],
                    |row| row.get::<_, String>(3),
                )
                .expect("explain canonical query plan");
            assert!(
                canonical_plan.contains("idx_semantic_dict_canonical"),
                "expected index search on idx_semantic_dict_canonical, got: {}",
                canonical_plan
            );
        }

        // 5. 配置中的 [knowledge_graph].aliases 覆盖合并也生效
        let mut custom = HashMap::new();
        custom.insert("kv".to_string(), "kvstore".to_string());
        let changed2 = storage2
            .sync_semantic_dictionary(&dict_path, &custom)
            .expect("sync custom override");
        assert!(changed2);
        assert_eq!(
            storage2.lookup_dictionary_alias("kv").expect("lookup kv override").as_deref(),
            Some("kvstore")
        );
    }
}
