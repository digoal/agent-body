//! `[gateway].gene_pack_paths` 配置文件读写与角色护栏原子替换辅助。

use std::fs;
use std::path::Path;

use agent_body::config::Config;
use anyhow::Result;

fn format_toml_string_array(items: &[String]) -> String {
    let encoded: Vec<String> = items
        .iter()
        .map(|s| toml::Value::String(s.clone()).to_string())
        .collect();
    format!("[{}]", encoded.join(", "))
}

fn normalize_guard_path(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    fs::canonicalize(Path::new(trimmed))
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| trimmed.to_string())
}

/// 幂等更新 TOML 文本中 `[gateway]` 表的 `gene_pack_paths`（与可选 `enabled = true`），保留原有注释与格式。
pub(crate) fn upsert_gateway_gene_pack_toml(
    raw: &str,
    pack_path: &str,
    enable_gateway: bool,
) -> Result<(String, bool, bool, bool)> {
    let (out, added, _removed, enabled_changed, final_enabled) =
        replace_role_gateway_gene_pack_toml(raw, pack_path, &[], enable_gateway)?;
    Ok((out, added, enabled_changed, final_enabled))
}

/// 原子替换 `[gateway].gene_pack_paths` 中属于旧角色的护栏路径，同时保留全局非角色基因包与原注释格式。
///
/// 返回 `(updated_toml, added, removed_paths, enabled_changed, final_enabled)`。
pub(crate) fn replace_role_gateway_gene_pack_toml(
    raw: &str,
    active_pack_path: &str,
    stale_pack_paths: &[String],
    enable_gateway: bool,
) -> Result<(String, bool, Vec<String>, bool, bool)> {
    let parsed: toml::Value =
        toml::from_str(raw).map_err(|e| anyhow::anyhow!("解析配置文件 TOML 失败: {}", e))?;
    let gateway_tbl = parsed.get("gateway").and_then(toml::Value::as_table);
    let current_enabled = gateway_tbl
        .and_then(|t| t.get("enabled"))
        .and_then(toml::Value::as_bool)
        .unwrap_or(false);
    let existing_paths: Vec<String> = gateway_tbl
        .and_then(|t| t.get("gene_pack_paths"))
        .and_then(toml::Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();

    let active_norm = normalize_guard_path(active_pack_path);
    let stale_norms: std::collections::HashSet<String> = stale_pack_paths
        .iter()
        .map(|p| normalize_guard_path(p))
        .filter(|p| !p.is_empty() && *p != active_norm)
        .collect();

    let mut paths = Vec::with_capacity(existing_paths.len() + 1);
    let mut removed = Vec::new();
    for existing in existing_paths {
        let norm = normalize_guard_path(&existing);
        if stale_norms.contains(&norm) {
            removed.push(existing);
        } else {
            paths.push(existing);
        }
    }

    let already = paths
        .iter()
        .any(|p| normalize_guard_path(p) == active_norm || p.trim() == active_pack_path.trim());
    let added = !already;
    if added {
        paths.push(active_pack_path.to_string());
    }
    let array_changed = added || !removed.is_empty();
    let enabled_changed = enable_gateway && !current_enabled;
    let final_enabled = current_enabled || enable_gateway;

    if !array_changed && !enabled_changed {
        return Ok((raw.to_string(), false, removed, false, final_enabled));
    }

    let mut lines: Vec<String> = raw.lines().map(str::to_string).collect();
    let had_trailing_newline = raw.ends_with('\n');
    let gw_header = lines.iter().position(|l| l.trim() == "[gateway]");

    if let Some(start) = gw_header {
        let mut end = lines.len();
        for (idx, line) in lines.iter().enumerate().skip(start + 1) {
            let trimmed = line.trim();
            if trimmed.starts_with('[') {
                end = idx;
                break;
            }
        }

        if enabled_changed {
            let mut found_enabled = false;
            for line in &mut lines[start + 1..end] {
                let trimmed = line.trim_start();
                if let Some(rest) = trimmed.strip_prefix("enabled") {
                    if rest.trim_start().starts_with('=') {
                        *line = "enabled = true".to_string();
                        found_enabled = true;
                        break;
                    }
                }
            }
            if !found_enabled {
                lines.insert(start + 1, "enabled = true".to_string());
                end += 1;
            }
        }

        if array_changed {
            let formatted_arr = format_toml_string_array(&paths);
            let mut key_start = None;
            let mut key_end = None;
            for idx in start + 1..end {
                let trimmed = lines[idx].trim_start();
                if let Some(rest) = trimmed.strip_prefix("gene_pack_paths") {
                    if rest.trim_start().starts_with('=') {
                        key_start = Some(idx);
                        let rhs = rest.trim_start().strip_prefix('=').unwrap_or("").trim();
                        if rhs.contains(']') || !rhs.starts_with('[') {
                            key_end = Some(idx);
                        } else {
                            let mut j = idx + 1;
                            while j < end {
                                if lines[j].contains(']') {
                                    key_end = Some(j);
                                    break;
                                }
                                j += 1;
                            }
                        }
                        break;
                    }
                }
            }
            if let (Some(ks), Some(ke)) = (key_start, key_end) {
                lines.splice(
                    ks..=ke,
                    std::iter::once(format!("gene_pack_paths = {}", formatted_arr)),
                );
            } else {
                lines.insert(end, format!("gene_pack_paths = {}", formatted_arr));
            }
        }
    } else {
        if !lines.is_empty() && !lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.push(String::new());
        }
        lines.push("[gateway]".to_string());
        if final_enabled {
            lines.push("enabled = true".to_string());
        }
        lines.push(format!(
            "gene_pack_paths = {}",
            format_toml_string_array(&paths)
        ));
    }

    let mut out = lines.join("\n");
    if had_trailing_newline || !out.is_empty() {
        out.push('\n');
    }

    let validated: Config = toml::from_str(&out)
        .map_err(|e| anyhow::anyhow!("更新后的配置 TOML 校验失败: {}", e))?;
    validated.gateway.validate()?;
    Ok((out, added, removed, enabled_changed, final_enabled))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_upsert_gateway_gene_pack_toml_preserves_comments_and_is_idempotent() {
        let base = "# keep comment\n[gateway]\nenabled = false\npin_policy = \"fail_closed\"\ngene_pack_paths = []\n\n[[gateway.upstreams]]\nname = \"pg\"\ncommand = \"pg-mcp\"\n";
        let (out1, added1, en1, gw1) =
            upsert_gateway_gene_pack_toml(base, "/opt/packs/pg-dba.toml", true)
                .expect("first install");
        assert!(added1 && en1 && gw1);
        assert!(out1.contains("# keep comment"));
        assert_eq!(out1.matches("[gateway]").count(), 1);
        assert!(out1.contains("enabled = true"));
        assert!(out1.contains("\"/opt/packs/pg-dba.toml\""));

        // Repeat install must be a strict no-op
        let (out2, added2, en2, gw2) =
            upsert_gateway_gene_pack_toml(&out1, "/opt/packs/pg-dba.toml", true)
                .expect("second install");
        assert!(!added2 && !en2 && gw2);
        assert_eq!(out1, out2);
    }

    #[test]
    fn test_upsert_gateway_gene_pack_toml_appends_when_missing_and_handles_multiline() {
        let no_gw = "# minimal config\n[runtime]\nmcp_profile = \"core\"\n";
        let (out, added, en, gw) =
            upsert_gateway_gene_pack_toml(no_gw, "/opt/a.toml", true).expect("append gw");
        assert!(added && en && gw);
        assert_eq!(out.matches("[gateway]").count(), 1);
        assert!(out.contains("# minimal config"));

        let multi = "[gateway]\nenabled = true\ngene_pack_paths = [\n  \"/opt/a.toml\",\n]\n";
        let (out2, added2, en2, gw2) =
            upsert_gateway_gene_pack_toml(multi, "/opt/b.toml", false).expect("multiline merge");
        assert!(added2 && !en2 && gw2);
        assert!(out2.contains("\"/opt/a.toml\""));
        assert!(out2.contains("\"/opt/b.toml\""));
    }

    #[test]
    fn test_replace_role_guard_unmounts_stale_role_and_keeps_global_pack() {
        let base = "# comment\n[gateway]\nenabled = true\ngene_pack_paths = [\"/opt/global/pg-dba.toml\", \"/opt/roles/role-a/guards.toml\"]\n";
        let stale = vec!["/opt/roles/role-a/guards.toml".to_string()];
        let (out, added, removed, enabled_changed, gw_enabled) =
            replace_role_gateway_gene_pack_toml(
                base,
                "/opt/roles/role-b/guards.toml",
                &stale,
                false,
            )
            .expect("replace role guard");
        assert!(added);
        assert_eq!(removed, vec!["/opt/roles/role-a/guards.toml".to_string()]);
        assert!(!enabled_changed);
        assert!(gw_enabled);
        assert!(out.contains("\"/opt/global/pg-dba.toml\""));
        assert!(out.contains("\"/opt/roles/role-b/guards.toml\""));
        assert!(!out.contains("/opt/roles/role-a/guards.toml"));
    }
}
