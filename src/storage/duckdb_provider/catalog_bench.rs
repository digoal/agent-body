use super::DuckDbStorageProvider;
use anyhow::Result;
use duckdb::params;
use crate::storage::models::*;

const MCP_CATALOG_SELECT_COLS: &str =
    "id, server_name, client_source, transport, command_or_url, tools_json, tool_count, est_total_tokens, status, last_scanned_at";
const SKILL_CATALOG_SELECT_COLS: &str =
    "id, skill_name, root_source, skill_path, description, triggers_json, est_tokens, has_scripts, has_references, status, last_scanned_at";
const EXT_SVC_SELECT_COLS: &str =
    "id, service_name, category, endpoint, protocol, capabilities, auth_type, auth_env_var, health_endpoint, usage_example, status, last_checked_at";
const BENCHMARK_RUN_SELECT_COLS: &str =
    "run_id, suite_name, git_commit, app_version, host_fingerprint, workload_count, total_baseline_tokens, total_body_tokens, overall_token_savings_pct, overall_speedup_factor, total_hazards_intercepted, total_noise_blocked, sla_passed, results_json, report_sha256, duration_ms, created_at";

impl DuckDbStorageProvider {
    pub(super) fn impl_upsert_mcp_catalog(&self, rec: &McpCatalogRecord) -> Result<()> {
        let conn = self.lock_conn()?;
        let tools_str = serde_json::to_string(&rec.tools_json)?;
        let now = chrono::Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO mcp_catalog (id, server_name, client_source, transport, command_or_url, tools_json, tool_count, est_total_tokens, status, last_scanned_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(server_name) DO UPDATE SET
                client_source = excluded.client_source,
                transport = excluded.transport,
                command_or_url = excluded.command_or_url,
                tools_json = excluded.tools_json,
                tool_count = excluded.tool_count,
                est_total_tokens = excluded.est_total_tokens,
                status = excluded.status,
                last_scanned_at = excluded.last_scanned_at",
            params![
                rec.id, rec.server_name, rec.client_source, rec.transport,
                rec.command_or_url, tools_str, rec.tool_count as i32,
                rec.est_total_tokens as i32, rec.status, now
            ],
        )?;
        Ok(())
    }


    pub(super) fn impl_list_mcp_catalog(&self) -> Result<Vec<McpCatalogRecord>> {
        let conn = self.lock_conn()?;
        let sql = format!("SELECT {MCP_CATALOG_SELECT_COLS} FROM mcp_catalog ORDER BY server_name ASC");
        let mut stmt = conn.prepare(&sql)?;
        let res = stmt
            .query_map([], Self::map_mcp_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(res)
    }


    pub(super) fn impl_search_mcp_catalog(&self, query: &str, limit: usize) -> Result<Vec<McpCatalogRecord>> {
        let conn = self.lock_conn()?;
        let kw = format!("%{}%", query.to_lowercase());
        let sql = format!(
            "SELECT {MCP_CATALOG_SELECT_COLS} FROM mcp_catalog WHERE lower(server_name) LIKE ?1 OR lower(tools_json) LIKE ?1 ORDER BY tool_count DESC LIMIT ?2"
        );
        let mut stmt = conn.prepare(&sql)?;
        let res = stmt
            .query_map(params![kw, limit as i64], Self::map_mcp_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(res)
    }


    pub(super) fn impl_upsert_skill_catalog(&self, rec: &SkillCatalogRecord) -> Result<()> {
        let conn = self.lock_conn()?;
        let triggers_str = serde_json::to_string(&rec.triggers)?;
        let now = chrono::Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO skills_catalog (id, skill_name, root_source, skill_path, description, triggers_json, est_tokens, has_scripts, has_references, status, last_scanned_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(skill_name) DO UPDATE SET
                root_source = excluded.root_source,
                skill_path = excluded.skill_path,
                description = excluded.description,
                triggers_json = excluded.triggers_json,
                est_tokens = excluded.est_tokens,
                has_scripts = excluded.has_scripts,
                has_references = excluded.has_references,
                status = excluded.status,
                last_scanned_at = excluded.last_scanned_at",
            params![
                rec.id, rec.skill_name, rec.root_source, rec.skill_path,
                rec.description, triggers_str, rec.est_tokens as i32,
                rec.has_scripts, rec.has_references, rec.status, now
            ],
        )?;
        Ok(())
    }


    pub(super) fn impl_list_skills_catalog(&self) -> Result<Vec<SkillCatalogRecord>> {
        let conn = self.lock_conn()?;
        let sql = format!("SELECT {SKILL_CATALOG_SELECT_COLS} FROM skills_catalog ORDER BY skill_name ASC");
        let mut stmt = conn.prepare(&sql)?;
        let res = stmt
            .query_map([], Self::map_skill_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(res)
    }


    pub(super) fn impl_search_skills_catalog(&self, query: &str, limit: usize) -> Result<Vec<SkillCatalogRecord>> {
        let conn = self.lock_conn()?;
        let kw = format!("%{}%", query.to_lowercase());
        let sql = format!(
            "SELECT {SKILL_CATALOG_SELECT_COLS} FROM skills_catalog WHERE lower(skill_name) LIKE ?1 OR lower(description) LIKE ?1 OR lower(triggers_json) LIKE ?1 ORDER BY skill_name ASC LIMIT ?2"
        );
        let mut stmt = conn.prepare(&sql)?;
        let res = stmt
            .query_map(params![kw, limit as i64], Self::map_skill_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(res)
    }


    pub(super) fn impl_upsert_external_service(&self, rec: &ExternalServiceRecord) -> Result<()> {
        let conn = self.lock_conn()?;
        let now = chrono::Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO external_services (id, service_name, category, endpoint, protocol, capabilities, auth_type, auth_env_var, health_endpoint, usage_example, status, last_checked_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, COALESCE(?12, ?13))
             ON CONFLICT(service_name) DO UPDATE SET
                category = excluded.category,
                endpoint = excluded.endpoint,
                protocol = excluded.protocol,
                capabilities = excluded.capabilities,
                auth_type = excluded.auth_type,
                auth_env_var = excluded.auth_env_var,
                health_endpoint = excluded.health_endpoint,
                usage_example = excluded.usage_example,
                status = excluded.status,
                last_checked_at = excluded.last_checked_at",
            params![
                rec.id, rec.service_name, rec.category, rec.endpoint, rec.protocol,
                rec.capabilities, rec.auth_type, rec.auth_env_var, rec.health_endpoint,
                rec.usage_example, rec.status, rec.last_checked_at, now
            ],
        )?;
        Ok(())
    }


    pub(super) fn impl_list_external_services(&self, category: Option<&str>) -> Result<Vec<ExternalServiceRecord>> {
        let conn = self.lock_conn()?;
        let res = match category {
            Some(cat) => {
                let sql = format!(
                    "SELECT {EXT_SVC_SELECT_COLS} FROM external_services WHERE category = ?1 ORDER BY service_name ASC"
                );
                let mut stmt = conn.prepare(&sql)?;
                let collected = stmt
                    .query_map(params![cat], Self::map_ext_svc_row)?
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                collected
            }
            None => {
                let sql = format!(
                    "SELECT {EXT_SVC_SELECT_COLS} FROM external_services ORDER BY service_name ASC"
                );
                let mut stmt = conn.prepare(&sql)?;
                let collected = stmt
                    .query_map([], Self::map_ext_svc_row)?
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                collected
            }
        };
        Ok(res)
    }


    pub(super) fn impl_search_external_services(&self, query: &str, limit: usize) -> Result<Vec<ExternalServiceRecord>> {
        let conn = self.lock_conn()?;
        let kw = format!("%{}%", query.to_lowercase());
        let sql = format!(
            "SELECT {EXT_SVC_SELECT_COLS} FROM external_services WHERE lower(service_name) LIKE ?1 OR lower(category) LIKE ?1 OR lower(capabilities) LIKE ?1 ORDER BY service_name ASC LIMIT ?2"
        );
        let mut stmt = conn.prepare(&sql)?;
        let res = stmt
            .query_map(params![kw, limit as i64], Self::map_ext_svc_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(res)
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
                run.workload_count as i32,
                run.total_baseline_tokens,
                run.total_body_tokens,
                run.overall_token_savings_pct,
                run.overall_speedup_factor,
                run.total_hazards_intercepted,
                run.total_noise_blocked,
                run.sla_passed,
                res_json,
                run.report_sha256,
                run.duration_ms,
                run.created_at,
            ],
        )?;
        Ok(())
    }


    pub(super) fn impl_get_benchmark_run(&self, run_id: &str) -> Result<Option<BenchmarkRunRecord>> {
        let conn = self.lock_conn()?;
        let sql = format!("SELECT {BENCHMARK_RUN_SELECT_COLS} FROM benchmark_runs WHERE run_id = ?1");
        let mut stmt = conn.prepare(&sql)?;
        let mut rows = stmt.query(params![run_id])?;
        if let Some(row) = rows.next()? {
            Ok(Some(Self::map_benchmark_run_row(row)?))
        } else {
            Ok(None)
        }
    }


    pub(super) fn impl_list_benchmark_runs(&self, limit: usize, include_internal: bool) -> Result<Vec<BenchmarkRunRecord>> {
        let conn = self.lock_conn()?;
        let sql = if include_internal {
            format!("SELECT {BENCHMARK_RUN_SELECT_COLS} FROM benchmark_runs ORDER BY created_at DESC LIMIT ?1")
        } else {
            format!("SELECT {BENCHMARK_RUN_SELECT_COLS} FROM benchmark_runs WHERE run_id NOT LIKE 'perf:%' AND run_id NOT LIKE 'awr:%' ORDER BY created_at DESC LIMIT ?1")
        };
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(params![limit as i64], Self::map_benchmark_run_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }


    pub(super) fn impl_delete_benchmark_run(&self, run_id: &str) -> Result<bool> {
        let conn = self.lock_conn()?;
        let affected = conn.execute("DELETE FROM benchmark_runs WHERE run_id = ?1", params![run_id])?;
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
        let tool = tool_filter.unwrap_or("").to_string();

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
            "SELECT COUNT(*),
                    CAST(COALESCE(SUM(baseline_tokens), 0) AS BIGINT),
                    CAST(COALESCE(SUM(body_tokens), 0) AS BIGINT),
                    CAST(COALESCE(SUM(tokens_saved), 0) AS BIGINT),
                    CAST(COALESCE(SUM(rounds_saved), 0) AS BIGINT),
                    CAST(COALESCE(SUM(hazard_intercepted), 0) AS BIGINT),
                    CAST(COALESCE(SUM(noise_blocked), 0) AS BIGINT),
                    CAST(COALESCE(AVG(elapsed_us), 0.0) AS DOUBLE)
             FROM effectiveness_ledger
             WHERE (?1 = '' OR created_at >= ?1)
               AND (?2 = '' OR tool_or_action = ?2)",
            params![cutoff, tool],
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

        let mut rule_stmt = conn.prepare(
            "SELECT provenance_rule,
                    COUNT(*),
                    CAST(COALESCE(SUM(tokens_saved), 0) AS BIGINT),
                    CAST(COALESCE(SUM(rounds_saved), 0) AS BIGINT),
                    CAST(COALESCE(SUM(hazard_intercepted), 0) AS BIGINT),
                    CAST(COALESCE(SUM(noise_blocked), 0) AS BIGINT)
             FROM effectiveness_ledger
             WHERE (?1 = '' OR created_at >= ?1)
               AND (?2 = '' OR tool_or_action = ?2)
             GROUP BY provenance_rule
             ORDER BY SUM(tokens_saved) DESC, COUNT(*) DESC",
        )?;
        let by_rule = rule_stmt
            .query_map(params![cutoff, tool], |r| {
                Ok(RuleAggregate {
                    provenance_rule: r.get(0)?,
                    event_count: r.get::<_, i64>(1)? as usize,
                    tokens_saved: r.get(2)?,
                    rounds_saved: r.get(3)?,
                    hazards_intercepted: r.get(4)?,
                    noise_blocked: r.get(5)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        let mut ev_stmt = conn.prepare(
            "SELECT event_id, session_id, source_channel, tool_or_action, provenance_rule,
                    baseline_tokens, body_tokens, tokens_saved,
                    baseline_rounds, body_rounds, rounds_saved,
                    hazard_intercepted, noise_blocked, elapsed_us, evidence_summary, created_at
             FROM effectiveness_ledger
             WHERE (?1 = '' OR created_at >= ?1)
               AND (?2 = '' OR tool_or_action = ?2)
             ORDER BY created_at DESC LIMIT ?3",
        )?;
        let recent_events = ev_stmt
            .query_map(params![cutoff, tool, limit as i64], |r| {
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
            .collect::<std::result::Result<Vec<_>, _>>()?;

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
