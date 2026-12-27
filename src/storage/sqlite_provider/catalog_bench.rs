use super::audit::escape_like_literal;
use super::SqliteStorageProvider;
use anyhow::Result;
use rusqlite::params;
use crate::storage::models::*;

const BENCHMARK_RUN_SELECT_COLS: &str =
    "run_id, suite_name, git_commit, app_version, host_fingerprint, \
     workload_count, total_baseline_tokens, total_body_tokens, \
     overall_token_savings_pct, overall_speedup_factor, \
     total_hazards_intercepted, total_noise_blocked, sla_passed, \
     results_json, report_sha256, duration_ms, created_at";

impl SqliteStorageProvider {
    pub(super) fn impl_upsert_mcp_catalog(&self, rec: &McpCatalogRecord) -> Result<()> {
        let conn = self.lock_conn()?;
        let tools_str = serde_json::to_string(&rec.tools_json)?;
        conn.execute(
            "INSERT INTO mcp_catalog (id, server_name, client_source, transport, command_or_url, tools_json, tool_count, est_total_tokens, status, last_scanned_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, strftime('%Y-%m-%dT%H:%M:%f+00:00','now'))
             ON CONFLICT(server_name) DO UPDATE SET
               client_source=excluded.client_source,
               transport=excluded.transport,
               command_or_url=excluded.command_or_url,
               tools_json=excluded.tools_json,
               tool_count=excluded.tool_count,
               est_total_tokens=excluded.est_total_tokens,
               status=excluded.status,
               last_scanned_at=strftime('%Y-%m-%dT%H:%M:%f+00:00','now')",
            params![
                rec.id, rec.server_name, rec.client_source, rec.transport,
                rec.command_or_url, tools_str, rec.tool_count as i64,
                rec.est_total_tokens as i64, rec.status
            ],
        )?;
        Ok(())
    }

    pub(super) fn impl_list_mcp_catalog(&self) -> Result<Vec<McpCatalogRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, server_name, client_source, transport, command_or_url, tools_json, tool_count, est_total_tokens, status, last_scanned_at
             FROM mcp_catalog ORDER BY server_name ASC"
        )?;
        let rows = stmt
            .query_map([], Self::map_mcp_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub(super) fn impl_search_mcp_catalog(&self, query: &str, limit: usize) -> Result<Vec<McpCatalogRecord>> {
        let conn = self.lock_conn()?;
        let kw = format!("%{}%", escape_like_literal(&query.to_lowercase()));
        let mut stmt = conn.prepare(
            "SELECT id, server_name, client_source, transport, command_or_url, tools_json, tool_count, est_total_tokens, status, last_scanned_at
             FROM mcp_catalog
             WHERE lower(server_name) LIKE ?1 ESCAPE '\\' OR lower(tools_json) LIKE ?1 ESCAPE '\\' OR lower(client_source) LIKE ?1 ESCAPE '\\'
             ORDER BY tool_count DESC LIMIT ?2"
        )?;
        let rows = stmt
            .query_map(params![kw, limit as i64], Self::map_mcp_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub(super) fn impl_upsert_skill_catalog(&self, rec: &SkillCatalogRecord) -> Result<()> {
        let conn = self.lock_conn()?;
        let triggers_str = serde_json::to_string(&rec.triggers)?;
        conn.execute(
            "INSERT INTO skills_catalog (id, skill_name, root_source, skill_path, description, triggers_json, est_tokens, has_scripts, has_references, status, last_scanned_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, strftime('%Y-%m-%dT%H:%M:%f+00:00','now'))
             ON CONFLICT(skill_name) DO UPDATE SET
               root_source=excluded.root_source,
               skill_path=excluded.skill_path,
               description=excluded.description,
               triggers_json=excluded.triggers_json,
               est_tokens=excluded.est_tokens,
               has_scripts=excluded.has_scripts,
               has_references=excluded.has_references,
               status=excluded.status,
               last_scanned_at=strftime('%Y-%m-%dT%H:%M:%f+00:00','now')",
            params![
                rec.id, rec.skill_name, rec.root_source, rec.skill_path,
                rec.description, triggers_str, rec.est_tokens as i64,
                rec.has_scripts as i32, rec.has_references as i32, rec.status
            ],
        )?;
        Ok(())
    }

    pub(super) fn impl_list_skills_catalog(&self) -> Result<Vec<SkillCatalogRecord>> {
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(
            "SELECT id, skill_name, root_source, skill_path, description, triggers_json, est_tokens, has_scripts, has_references, status, last_scanned_at
             FROM skills_catalog ORDER BY skill_name ASC"
        )?;
        let rows = stmt
            .query_map([], Self::map_skill_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub(super) fn impl_search_skills_catalog(&self, query: &str, limit: usize) -> Result<Vec<SkillCatalogRecord>> {
        let conn = self.lock_conn()?;
        let clean_q: String = query
            .chars()
            .map(|c| if c.is_alphanumeric() || c as u32 > 0x4E00 || c == ' ' { c } else { ' ' })
            .collect();
        let fts_tokens: Vec<String> = clean_q.split_whitespace().map(|w| format!("\"{}\"", w)).collect();
        if !fts_tokens.is_empty() {
            let fts_expr = fts_tokens.join(" OR ");
            if let Ok(mut stmt) = conn.prepare(
                "SELECT s.id, s.skill_name, s.root_source, s.skill_path, s.description, s.triggers_json, s.est_tokens, s.has_scripts, s.has_references, s.status, s.last_scanned_at
                 FROM skills_catalog s
                 JOIN skills_catalog_fts f ON s.rowid = f.rowid
                 WHERE skills_catalog_fts MATCH ?1
                 ORDER BY rank LIMIT ?2"
            ) {
                if let Ok(rows) = stmt.query_map(params![fts_expr, limit as i64], Self::map_skill_row) {
                    let out: Vec<_> = rows.flatten().collect();
                    if !out.is_empty() {
                        return Ok(out);
                    }
                }
            }
        }
        let kw = format!("%{}%", escape_like_literal(&query.to_lowercase()));
        let mut stmt = conn.prepare(
            "SELECT id, skill_name, root_source, skill_path, description, triggers_json, est_tokens, has_scripts, has_references, status, last_scanned_at
             FROM skills_catalog
             WHERE lower(skill_name) LIKE ?1 ESCAPE '\\' OR lower(description) LIKE ?1 ESCAPE '\\' OR lower(triggers_json) LIKE ?1 ESCAPE '\\'
             ORDER BY skill_name ASC LIMIT ?2"
        )?;
        let rows = stmt
            .query_map(params![kw, limit as i64], Self::map_skill_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub(super) fn impl_upsert_external_service(&self, rec: &ExternalServiceRecord) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO external_services (id, service_name, category, endpoint, protocol, capabilities, auth_type, auth_env_var, health_endpoint, usage_example, status, last_checked_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, COALESCE(?12, strftime('%Y-%m-%dT%H:%M:%f+00:00','now')))
             ON CONFLICT(service_name) DO UPDATE SET
               category=excluded.category,
               endpoint=excluded.endpoint,
               protocol=excluded.protocol,
               capabilities=excluded.capabilities,
               auth_type=excluded.auth_type,
               auth_env_var=excluded.auth_env_var,
               health_endpoint=excluded.health_endpoint,
               usage_example=excluded.usage_example,
               status=excluded.status,
               last_checked_at=COALESCE(excluded.last_checked_at, strftime('%Y-%m-%dT%H:%M:%f+00:00','now'))",
            params![
                rec.id, rec.service_name, rec.category, rec.endpoint, rec.protocol,
                rec.capabilities, rec.auth_type, rec.auth_env_var, rec.health_endpoint,
                rec.usage_example, rec.status, rec.last_checked_at
            ],
        )?;
        Ok(())
    }

    pub(super) fn impl_list_external_services(&self, category: Option<&str>) -> Result<Vec<ExternalServiceRecord>> {
        let conn = self.lock_conn()?;
        match category {
            Some(cat) => {
                let mut stmt = conn.prepare(
                    "SELECT id, service_name, category, endpoint, protocol, capabilities, auth_type, auth_env_var, health_endpoint, usage_example, status, last_checked_at
                     FROM external_services WHERE category = ?1 ORDER BY service_name ASC"
                )?;
                let rows = stmt
                    .query_map(params![cat], Self::map_ext_svc_row)?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(rows)
            }
            None => {
                let mut stmt = conn.prepare(
                    "SELECT id, service_name, category, endpoint, protocol, capabilities, auth_type, auth_env_var, health_endpoint, usage_example, status, last_checked_at
                     FROM external_services ORDER BY service_name ASC"
                )?;
                let rows = stmt
                    .query_map([], Self::map_ext_svc_row)?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(rows)
            }
        }
    }

    pub(super) fn impl_search_external_services(&self, query: &str, limit: usize) -> Result<Vec<ExternalServiceRecord>> {
        let conn = self.lock_conn()?;
        let kw = format!("%{}%", escape_like_literal(&query.to_lowercase()));
        let mut stmt = conn.prepare(
            "SELECT id, service_name, category, endpoint, protocol, capabilities, auth_type, auth_env_var, health_endpoint, usage_example, status, last_checked_at
             FROM external_services
             WHERE lower(service_name) LIKE ?1 ESCAPE '\\' OR lower(category) LIKE ?1 ESCAPE '\\' OR lower(capabilities) LIKE ?1 ESCAPE '\\'
             ORDER BY service_name ASC LIMIT ?2"
        )?;
        let rows = stmt
            .query_map(params![kw, limit as i64], Self::map_ext_svc_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub(super) fn impl_insert_benchmark_run(&self, run: &BenchmarkRunRecord) -> Result<()> {
        let conn = self.lock_conn()?;
        let host_fp = serde_json::to_string(&run.host_fingerprint)?;
        let res_json = serde_json::to_string(&run.results_json)?;
        conn.execute(
            "INSERT OR REPLACE INTO benchmark_runs (
                run_id, suite_name, git_commit, app_version, host_fingerprint,
                workload_count, total_baseline_tokens, total_body_tokens,
                overall_token_savings_pct, overall_speedup_factor,
                total_hazards_intercepted, total_noise_blocked, sla_passed,
                results_json, report_sha256, duration_ms, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
            params![
                run.run_id,
                run.suite_name,
                run.git_commit,
                run.app_version,
                host_fp,
                run.workload_count as i64,
                run.total_baseline_tokens,
                run.total_body_tokens,
                run.overall_token_savings_pct,
                run.overall_speedup_factor,
                run.total_hazards_intercepted,
                run.total_noise_blocked,
                if run.sla_passed { 1i32 } else { 0i32 },
                res_json,
                run.report_sha256,
                run.duration_ms,
                run.created_at,
            ],
        )?;
        Ok(())
    }

    pub(super) fn impl_get_benchmark_run(&self, run_id: &str) -> Result<Option<BenchmarkRunRecord>> {
        let _io_guard = crate::body::WaitEventGuard::enter(crate::body::WaitEventId::IoSqliteRead);
        let conn = self.lock_conn()?;
        if matches!(run_id, "perf:pragma_optimize" | "awr:pragma_optimize") {
            if let Err(e) = conn.execute_batch(
                "PRAGMA optimize; PRAGMA wal_checkpoint(TRUNCATE); PRAGMA shrink_memory;",
            ) {
                eprintln!("[SQLite][WARN] 执行 Perf PRAGMA optimize/shrink_memory 失败: {}", e);
            }
            return Ok(None);
        }
        let sql = format!(
            "SELECT {} FROM benchmark_runs WHERE run_id = ?1",
            BENCHMARK_RUN_SELECT_COLS
        );
        let mut stmt = conn.prepare(&sql)?;
        let mut rows = stmt.query(params![run_id])?;
        if let Some(row) = rows.next()? {
            Ok(Some(Self::map_benchmark_run_row(row)?))
        } else {
            Ok(None)
        }
    }

    pub(super) fn impl_list_benchmark_runs(&self, limit: usize, include_internal: bool) -> Result<Vec<BenchmarkRunRecord>> {
        let _io_guard = crate::body::WaitEventGuard::enter(crate::body::WaitEventId::IoSqliteRead);
        let conn = self.lock_conn()?;
        let sql = if include_internal {
            format!(
                "SELECT {} FROM benchmark_runs ORDER BY created_at DESC LIMIT ?1",
                BENCHMARK_RUN_SELECT_COLS
            )
        } else {
            format!(
                "SELECT {} FROM benchmark_runs WHERE run_id NOT LIKE 'perf:%' AND run_id NOT LIKE 'awr:%' ORDER BY created_at DESC LIMIT ?1",
                BENCHMARK_RUN_SELECT_COLS
            )
        };
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(params![limit as i64], Self::map_benchmark_run_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub(super) fn impl_delete_benchmark_run(&self, run_id: &str) -> Result<bool> {
        let conn = self.lock_conn()?;
        let affected = conn.execute(
            "DELETE FROM benchmark_runs WHERE run_id = ?1",
            params![run_id],
        )?;
        Ok(affected > 0)
    }

    pub(super) fn impl_insert_effectiveness_event(&self, event: &EffectivenessLedgerRecord) -> Result<()> {
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT OR REPLACE INTO effectiveness_ledger (
                event_id, session_id, source_channel, tool_or_action, provenance_rule,
                baseline_tokens, body_tokens, tokens_saved,
                baseline_rounds, body_rounds, rounds_saved,
                hazard_intercepted, noise_blocked, elapsed_us, evidence_summary, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
            params![
                event.event_id,
                event.session_id,
                event.source_channel,
                event.tool_or_action,
                event.provenance_rule,
                event.baseline_tokens,
                event.body_tokens,
                event.tokens_saved,
                event.baseline_rounds,
                event.body_rounds,
                event.rounds_saved,
                event.hazard_intercepted,
                event.noise_blocked,
                event.elapsed_us,
                event.evidence_summary,
                event.created_at,
            ],
        )?;
        Ok(())
    }

    pub(super) fn impl_query_effectiveness_ledger(
        &self,
        window: &str,
        tool_filter: Option<&str>,
        limit: usize,
    ) -> Result<EffectivenessSummary> {
        let conn = self.lock_conn()?;
        let cutoff = crate::storage::window_to_cutoff_iso(window).unwrap_or_default();
        let tool = tool_filter.unwrap_or("");

        let mut clauses: Vec<String> = Vec::new();
        let mut base_params: Vec<rusqlite::types::Value> = Vec::new();
        if !cutoff.is_empty() {
            base_params.push(rusqlite::types::Value::Text(cutoff));
            clauses.push(format!("created_at >= ?{}", base_params.len()));
        }
        if !tool.is_empty() {
            base_params.push(rusqlite::types::Value::Text(tool.to_string()));
            clauses.push(format!("tool_or_action = ?{}", base_params.len()));
        }
        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", clauses.join(" AND "))
        };

        let agg_sql = format!(
            "SELECT COUNT(*),
                    COALESCE(SUM(baseline_tokens), 0),
                    COALESCE(SUM(body_tokens), 0),
                    COALESCE(SUM(tokens_saved), 0),
                    COALESCE(SUM(rounds_saved), 0),
                    COALESCE(SUM(hazard_intercepted), 0),
                    COALESCE(SUM(noise_blocked), 0),
                    COALESCE(AVG(elapsed_us), 0.0)
             FROM effectiveness_ledger{}",
            where_sql
        );
        let (total_events, total_base, total_body, total_saved, total_rounds, total_haz, total_noise, avg_us): (
            i64,
            i64,
            i64,
            i64,
            i64,
            i64,
            i64,
            f64,
        ) = conn.query_row(
            &agg_sql,
            rusqlite::params_from_iter(base_params.iter()),
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                ))
            },
        )?;

        let rule_sql = format!(
            "SELECT provenance_rule,
                    COUNT(*),
                    COALESCE(SUM(tokens_saved), 0),
                    COALESCE(SUM(rounds_saved), 0),
                    COALESCE(SUM(hazard_intercepted), 0),
                    COALESCE(SUM(noise_blocked), 0)
             FROM effectiveness_ledger{}
             GROUP BY provenance_rule
             ORDER BY SUM(tokens_saved) DESC, COUNT(*) DESC",
            where_sql
        );
        let mut rule_stmt = conn.prepare(&rule_sql)?;
        let by_rule = rule_stmt
            .query_map(rusqlite::params_from_iter(base_params.iter()), |r| {
                Ok(RuleAggregate {
                    provenance_rule: r.get(0)?,
                    event_count: r.get::<_, i64>(1)? as usize,
                    tokens_saved: r.get(2)?,
                    rounds_saved: r.get(3)?,
                    hazards_intercepted: r.get(4)?,
                    noise_blocked: r.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let mut ev_params = base_params;
        ev_params.push(rusqlite::types::Value::Integer(limit as i64));
        let ev_sql = format!(
            "SELECT event_id, session_id, source_channel, tool_or_action, provenance_rule,
                    baseline_tokens, body_tokens, tokens_saved,
                    baseline_rounds, body_rounds, rounds_saved,
                    hazard_intercepted, noise_blocked, elapsed_us, evidence_summary, created_at
             FROM effectiveness_ledger{}
             ORDER BY created_at DESC LIMIT ?{}",
            where_sql,
            ev_params.len()
        );
        let mut ev_stmt = conn.prepare(&ev_sql)?;
        let recent_events = ev_stmt
            .query_map(rusqlite::params_from_iter(ev_params.iter()), |r| {
                Ok(EffectivenessLedgerRecord {
                    event_id: r.get(0)?,
                    session_id: r.get(1)?,
                    source_channel: r.get(2)?,
                    tool_or_action: r.get(3)?,
                    provenance_rule: r.get(4)?,
                    baseline_tokens: r.get(5)?,
                    body_tokens: r.get(6)?,
                    tokens_saved: r.get(7)?,
                    baseline_rounds: r.get(8)?,
                    body_rounds: r.get(9)?,
                    rounds_saved: r.get(10)?,
                    hazard_intercepted: r.get(11)?,
                    noise_blocked: r.get(12)?,
                    elapsed_us: r.get(13)?,
                    evidence_summary: r.get(14)?,
                    created_at: r.get(15)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let token_savings_pct = if total_base > 0 {
            (total_saved as f64 / total_base as f64) * 100.0
        } else {
            0.0
        };

        Ok(EffectivenessSummary {
            window: window.to_string(),
            total_events: total_events as usize,
            total_baseline_tokens: total_base,
            total_body_tokens: total_body,
            total_tokens_saved: total_saved,
            token_savings_pct,
            total_rounds_saved: total_rounds,
            total_hazards_intercepted: total_haz,
            total_noise_blocked: total_noise,
            avg_elapsed_us: avg_us,
            by_rule,
            recent_events,
        })
    }

    pub(super) fn impl_delete_bench_sandbox_records(&self) -> Result<usize> {
        let conn = self.lock_conn()?;
        let mut removed = 0usize;
        removed += conn.execute(
            "DELETE FROM coordination_locks WHERE holder_agent LIKE 'bench-%' OR resource_id LIKE '%bench:%'",
            [],
        )?;
        removed += conn.execute(
            "DELETE FROM lock_wait_queue WHERE waiting_agent LIKE 'bench-%' OR resource_id LIKE '%bench:%'",
            [],
        )?;
        removed += conn.execute(
            "DELETE FROM effectiveness_ledger WHERE session_id LIKE 'bench:%' OR tool_or_action LIKE 'bench:%'",
            [],
        )?;
        removed += conn.execute(
            "DELETE FROM benchmark_runs WHERE run_id LIKE 'bench:%' OR suite_name LIKE 'bench:%'",
            [],
        )?;
        removed += conn.execute(
            "DELETE FROM audit_events WHERE session_id LIKE 'bench:%' OR target_id LIKE '%bench:%'",
            [],
        )?;
        removed += conn.execute(
            "DELETE FROM skills_catalog WHERE id LIKE 'bench:%' OR id LIKE 'bench-%' OR root_source LIKE 'bench:%'",
            [],
        )?;
        Ok(removed)
    }
}
