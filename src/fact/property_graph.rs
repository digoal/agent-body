use super::property_graph_helpers::{
    describe_cron_schedule, describe_well_known_port, detect_system_file_kind,
    extract_project_from_path, file_kind_zh, infer_placement_zone, probe_git_remote,
    probe_project_readme_summary, probe_top_level_entries, which_binary,
};
use std::fs;
use std::path::Path;
use anyhow::Result;
use chrono::{DateTime, Local};
use crate::storage::Storage;
use crate::storage::models::{FactNodeRecord, FactEdgeRecord, SubGraph};
use crate::fact::capability::CapabilityEngine;
use crate::fact::process_net::ProcessNetTopology;
use crate::fact::automation::AutomationTopology;
use crate::fact::assets_catalog::AssetsCatalogEngine;

/// 宿主机层次化属性图组织器 (Property Graph Organizer)
pub struct PropertyGraphOrganizer {
    storage: Storage,
}

impl PropertyGraphOrganizer {
    pub fn new(storage: Storage) -> Self {
        Self { storage }
    }

    /// 从宿主机事实全量构建或增量刷新属性图（默认开启 L2 结构上卷与 L3 语义发现）
    pub fn build_host_graph(&self) -> Result<(usize, usize)> {
        self.build_host_graph_with_options(true)
    }

    /// 从宿主机事实构建/刷新属性图（支持按需开关 L3 隐式语义发现）
    pub fn build_host_graph_with_options(&self, include_semantic: bool) -> Result<(usize, usize)> {
        let mut node_count = 0usize;
        let mut edge_count = 0usize;
        let mut active_port_ids = std::collections::HashSet::new();
        let mut active_project_ids = std::collections::HashSet::new();
        let mut active_service_ids = std::collections::HashSet::new();
        let mut active_cron_ids = std::collections::HashSet::new();

        // 1. 挖掘系统源码工程节点 (Projects)
        if let Ok(repos) = AssetsCatalogEngine::scan_repos(None) {
            for r in repos {
                let node_id = format!("project:{}", r.name);
                active_project_ids.insert(node_id.clone());
                let repo_path = Path::new(&r.abs_path);
                let placement_zone = infer_placement_zone(&r.abs_path);
                let git_remote = if r.is_git_repo {
                    probe_git_remote(repo_path)
                } else {
                    None
                };
                let readme_summary = probe_project_readme_summary(repo_path);
                let top_entries = probe_top_level_entries(repo_path, 8);
                let has_readme = repo_path.join("README.md").exists() || repo_path.join("README_zh.md").exists();
                let lang_desc = r.primary_lang.as_deref().unwrap_or("多语言/通用");
                let description = readme_summary.unwrap_or_else(|| {
                    format!(
                        "{} 工程仓库 ({}, 位于 {} 区{})",
                        lang_desc,
                        r.name,
                        placement_zone,
                        if r.codegraph_ready { ", 已构建 CodeGraph" } else { "" }
                    )
                });
                let node = FactNodeRecord {
                    id: node_id.clone(),
                    node_type: "project".to_string(),
                    name: r.name.clone(),
                    label: format!("工程仓库: {}", r.name),
                    properties: serde_json::json!({
                        "description": description,
                        "canonical_path": r.abs_path,
                        "abs_path": r.abs_path,
                        "domain": format!("workspace_{}", placement_zone),
                        "category": if r.is_git_repo { "git_repo" } else { "project_dir" },
                        "placement_zone": placement_zone,
                        "is_git_repo": r.is_git_repo,
                        "codegraph_ready": r.codegraph_ready,
                        "current_branch": r.current_branch,
                        "primary_lang": r.primary_lang,
                        "git_remote_url": git_remote,
                        "has_readme": has_readme,
                        "top_level_entries": top_entries,
                        "recommendation": r.recommendation,
                    }),
                    updated_at: None,
                };
                let mut node = node;
                self.preserve_fact_node_embedding_meta(&mut node);
                self.storage.upsert_fact_node(&node)?;
                node_count += 1;
            }
        }

        // 2. 挖掘运行时端口与服务拓扑 (Ports & Services)
        if let Ok(ports) = ProcessNetTopology::scan_listening_ports() {
            for p in ports {
                let port_id = format!("port:{}", p.port);
                active_port_ids.insert(port_id.clone());
                let exposure_scope = if p.bind_ip == "127.0.0.1" || p.bind_ip == "::1" {
                    "loopback_safe"
                } else {
                    "public_exposed"
                };
                let assoc_project = p.cwd.as_deref().and_then(extract_project_from_path);
                let well_known_role = describe_well_known_port(p.port, p.process_name.as_deref());
                let port_desc = match (&p.process_name, well_known_role) {
                    (Some(pname), Some(role)) => format!(
                        "{} 端口 {} ({}, {})，由进程 {} (PID {}) 监听 — {}",
                        p.protocol.to_uppercase(),
                        p.port,
                        p.bind_ip,
                        exposure_scope,
                        pname,
                        p.pid.unwrap_or(0),
                        role
                    ),
                    (Some(pname), None) => format!(
                        "{} 端口 {} ({}, {})，由进程 {} (PID {}) 监听",
                        p.protocol.to_uppercase(),
                        p.port,
                        p.bind_ip,
                        exposure_scope,
                        pname,
                        p.pid.unwrap_or(0)
                    ),
                    (None, Some(role)) => format!(
                        "{} 端口 {} ({}, {}) — {}",
                        p.protocol.to_uppercase(),
                        p.port,
                        p.bind_ip,
                        exposure_scope,
                        role
                    ),
                    (None, None) => format!(
                        "{} 端口 {} 处于监听状态 (绑定 {}, 暴露面: {})",
                        p.protocol.to_uppercase(),
                        p.port,
                        p.bind_ip,
                        exposure_scope
                    ),
                };
                let mut port_node = FactNodeRecord {
                    id: port_id.clone(),
                    node_type: "port".to_string(),
                    name: p.port.to_string(),
                    label: format!("{} 端口 {}", p.protocol.to_uppercase(), p.port),
                    properties: serde_json::json!({
                        "description": port_desc,
                        "canonical_path": format!("port://{}/{}", p.protocol, p.port),
                        "domain": "host_network",
                        "category": "listening_socket",
                        "port": p.port,
                        "protocol": p.protocol,
                        "bind_ip": p.bind_ip,
                        "exposure_scope": exposure_scope,
                        "pid": p.pid,
                        "process_name": p.process_name,
                        "user": p.user,
                        "cwd": p.cwd,
                        "associated_project": assoc_project,
                        "is_system_daemon": p.is_system_daemon,
                    }),
                    updated_at: None,
                };
                self.preserve_fact_node_embedding_meta(&mut port_node);
                self.storage.upsert_fact_node(&port_node)?;
                node_count += 1;

                if let Some(ref proc_name) = p.process_name {
                    let service_id = format!("service:{}", proc_name);
                    active_service_ids.insert(service_id.clone());
                    let svc_desc = format!(
                        "运行时监听服务 {} (PID {}, 端口 {}, 用户 {})",
                        proc_name,
                        p.pid.unwrap_or(0),
                        p.port,
                        p.user.as_deref().unwrap_or("unknown")
                    );
                    let mut service_node = FactNodeRecord {
                        id: service_id.clone(),
                        node_type: "service".to_string(),
                        name: proc_name.clone(),
                        label: format!("服务进程: {}", proc_name),
                        properties: serde_json::json!({
                            "description": svc_desc,
                            "canonical_path": p.cwd.clone().unwrap_or_else(|| format!("service://{}", proc_name)),
                            "domain": "host_service",
                            "category": if p.is_system_daemon { "system_daemon" } else { "runtime_service" },
                            "pid": p.pid,
                            "command": p.command,
                            "cwd": p.cwd,
                            "user": p.user,
                            "bound_port": p.port,
                            "protocol": p.protocol,
                            "associated_project": assoc_project,
                        }),
                        updated_at: None,
                    };
                    self.preserve_fact_node_embedding_meta(&mut service_node);
                    self.storage.upsert_fact_node(&service_node)?;
                    node_count += 1;

                    // 边: service -> port (listens_on)
                    let edge = FactEdgeRecord::new_explicit(
                        service_id.clone(),
                        port_id.clone(),
                        "listens_on",
                        serde_json::json!({"pid": p.pid}),
                        1.0,
                    );
                    self.storage.upsert_fact_edge(&edge)?;
                    edge_count += 1;

                    // 若 cwd 包含工程路径，关联 service -> project (depends_on)
                    if let Some(ref cwd) = p.cwd {
                        if let Some(proj_name) = extract_project_from_path(cwd) {
                            let proj_id = format!("project:{}", proj_name);
                            let proj_edge = FactEdgeRecord::new_explicit(
                                service_id.clone(),
                                proj_id,
                                "depends_on",
                                serde_json::json!({"path": cwd}),
                                0.95,
                            );
                            if let Err(e) = self.storage.upsert_fact_edge(&proj_edge) {
                                eprintln!("[PropertyGraph][WARN] 写入 service->project 依赖边失败: {}", e);
                            } else {
                                edge_count += 1;
                            }
                        }
                    }
                }
            }
        }

        // 3. 挖掘 Systemd 服务与 Cron 定时调度 (Automation)
        if let Ok(services) = AutomationTopology::scan_systemd_services() {
            for s in services {
                let sid = format!("service:{}", s.service_name);
                active_service_ids.insert(sid.clone());
                let assoc_project = s.working_directory.as_deref().and_then(extract_project_from_path);
                let svc_desc = if s.description.trim().is_empty() {
                    format!("Systemd 守护服务 {} ({})", s.service_name, s.exec_start)
                } else {
                    s.description.clone()
                };
                let mut snode = FactNodeRecord {
                    id: sid.clone(),
                    node_type: "service".to_string(),
                    name: s.service_name.clone(),
                    label: format!("Systemd服务: {}", s.service_name),
                    properties: serde_json::json!({
                        "description": svc_desc,
                        "canonical_path": s.unit_file_path,
                        "domain": "host_automation",
                        "category": "systemd_unit",
                        "unit_file_path": s.unit_file_path,
                        "exec_start": s.exec_start,
                        "working_directory": s.working_directory,
                        "user": s.user.as_deref().unwrap_or("root"),
                        "referenced_files_count": s.referenced_files.len(),
                        "environment_files": s.environment_files,
                        "associated_project": assoc_project,
                    }),
                    updated_at: None,
                };
                self.preserve_fact_node_embedding_meta(&mut snode);
                self.storage.upsert_fact_node(&snode)?;
                node_count += 1;

                // 关联依赖文件与引用文件（不再只写 full_path）
                for dep in s.referenced_files {
                    let fnode = self.build_file_fact_node(&dep, "systemd_dependency");
                    let fid = fnode.id.clone();
                    self.storage.upsert_fact_node(&fnode)?;
                    node_count += 1;

                    let edge = FactEdgeRecord::new_explicit(
                        sid.clone(),
                        fid,
                        "depends_on",
                        serde_json::json!({}),
                        1.0,
                    );
                    self.storage.upsert_fact_edge(&edge)?;
                    edge_count += 1;
                }
            }
        }

        if let Ok(crons) = AutomationTopology::scan_cron_jobs() {
            for (i, c) in crons.into_iter().enumerate() {
                let cid = format!("cron:{}_{}", c.user, i);
                active_cron_ids.insert(cid.clone());
                let schedule_human = describe_cron_schedule(&c.schedule);
                let script_purpose = c
                    .target_script
                    .as_deref()
                    .and_then(|p| self.storage.get_asset_by_path(p).ok().flatten())
                    .and_then(|a| a.description);
                let cron_desc = match (&c.target_script, &script_purpose) {
                    (_, Some(sp)) => format!("Cron 定时任务 ({}, 用户 {}): {}", schedule_human, c.user, sp),
                    (Some(ts), None) => format!("Cron 定时任务 ({}, 用户 {}): 执行 {}", schedule_human, c.user, ts),
                    (None, None) => format!("Cron 定时任务 ({}, 用户 {}): {}", schedule_human, c.user, c.command),
                };
                let mut cnode = FactNodeRecord {
                    id: cid.clone(),
                    node_type: "cron".to_string(),
                    name: format!("{}-job-{}", c.user, i),
                    label: format!("Cron 定时调度: {}", c.schedule),
                    properties: serde_json::json!({
                        "description": cron_desc,
                        "canonical_path": c.target_script.clone().unwrap_or_else(|| c.source_file.clone()),
                        "domain": "host_automation",
                        "category": "cron_job",
                        "user": c.user,
                        "schedule": c.schedule,
                        "schedule_human": schedule_human,
                        "command": c.command,
                        "target_script": c.target_script,
                        "script_purpose": script_purpose,
                        "source_file": c.source_file,
                    }),
                    updated_at: None,
                };
                self.preserve_fact_node_embedding_meta(&mut cnode);
                self.storage.upsert_fact_node(&cnode)?;
                node_count += 1;

                if let Some(target_script) = c.target_script {
                    let fnode = self.build_file_fact_node(&target_script, "cron_target_script");
                    let fid = fnode.id.clone();
                    self.storage.upsert_fact_node(&fnode)?;
                    node_count += 1;

                    let edge = FactEdgeRecord::new_explicit(
                        cid,
                        fid,
                        "scheduled_by",
                        serde_json::json!({"schedule": c.schedule}),
                        1.0,
                    );
                    self.storage.upsert_fact_edge(&edge)?;
                    edge_count += 1;
                }
            }
        }

        // 4. 挖掘核心 CLI 工具能力 (Tools)
        let mut cap_engine = CapabilityEngine::new();
        cap_engine.scan_host();
        for tool in cap_engine.all_capabilities() {
            let tid = format!("tool:{}", tool.tool_name);
            let bin_path = if tool.installed {
                which_binary(&tool.tool_name)
            } else {
                None
            };
            let mut tnode = FactNodeRecord {
                id: tid,
                node_type: "tool".to_string(),
                name: tool.tool_name.clone(),
                label: format!("CLI工具: {}", tool.tool_name),
                properties: serde_json::json!({
                    "description": tool.description,
                    "canonical_path": bin_path.clone().unwrap_or_else(|| format!("tool://{}", tool.tool_name)),
                    "binary_path": bin_path,
                    "domain": "host_capability",
                    "category": tool.category,
                    "installed": tool.installed,
                    "best_practice_args": tool.best_practice_args,
                }),
                updated_at: None,
            };
            self.preserve_fact_node_embedding_meta(&mut tnode);
            self.storage.upsert_fact_node(&tnode)?;
            node_count += 1;
        }

        // 5. 剪除幽灵节点（规约 #21：已关闭端口、已删文件、失踪工程、失活服务与失效 Cron）
        if let Ok(existing_nodes) = self.storage.list_all_fact_nodes(2000) {
            for node in existing_nodes {
                if node.id.contains("bench:") || node.id.contains("demo:") {
                    continue;
                }
                match node.node_type.as_str() {
                    "port" if !active_port_ids.is_empty() && !active_port_ids.contains(&node.id) => {
                        if let Err(e) = self.storage.delete_fact_node(&node.id) {
                            eprintln!("[PropertyGraph][WARN] 剪枝幽灵端口节点失败 ({}): {}", node.id, e);
                        }
                    }
                    "service" if !active_service_ids.is_empty() && !active_service_ids.contains(&node.id) => {
                        if let Err(e) = self.storage.delete_fact_node(&node.id) {
                            eprintln!("[PropertyGraph][WARN] 剪枝幽灵服务节点失败 ({}): {}", node.id, e);
                        }
                    }
                    "cron" if !active_cron_ids.is_empty() && !active_cron_ids.contains(&node.id) => {
                        if let Err(e) = self.storage.delete_fact_node(&node.id) {
                            eprintln!("[PropertyGraph][WARN] 剪枝幽灵 Cron 节点失败 ({}): {}", node.id, e);
                        }
                    }
                    "file" => {
                        if let Some(p) = node.id.strip_prefix("file:") {
                            if p.starts_with('/') && !Path::new(p).exists() {
                                if let Err(e) = self.storage.delete_fact_node(&node.id) {
                                    eprintln!("[PropertyGraph][WARN] 剪枝幽灵文件节点失败 ({}): {}", node.id, e);
                                }
                            }
                        }
                    }
                    "project" if !active_project_ids.is_empty() && !active_project_ids.contains(&node.id) => {
                        let canon = node
                            .properties
                            .get("canonical_path")
                            .and_then(|v| v.as_str())
                            .unwrap_or("");
                        if canon.is_empty() || !Path::new(canon).exists() {
                            if let Err(e) = self.storage.delete_fact_node(&node.id) {
                                eprintln!("[PropertyGraph][WARN] 剪枝幽灵工程节点失败 ({}): {}", node.id, e);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        // 6. 执行多维关系挖掘（L2 结构上卷与服务同体桥接 + 可选 L3 隐式语义发现）
        if let Ok(mining_rep) = crate::fact::semantic_discovery::GraphRelationshipMiner::new(&self.storage)
            .mine_all(include_semantic)
        {
            edge_count += mining_rep.total_edges();
        }

        Ok((node_count, edge_count))
    }

    /// 更新事实节点前，若既有节点存在且 description 未变，无损保留其 embedding 元数据；
    /// 若 description 发生变化且旧节点曾为 ready，则标为 stale 以便后续重新生成向量。
    fn preserve_fact_node_embedding_meta(&self, node: &mut FactNodeRecord) {
        let Ok(Some(old)) = self.storage.get_fact_node(&node.id) else {
            return;
        };
        let Some(old_obj) = old.properties.as_object() else {
            return;
        };
        let old_desc = old_obj.get("description").and_then(|v| v.as_str());
        let new_desc = node.properties.get("description").and_then(|v| v.as_str());
        if old_desc != new_desc {
            if old_obj.get("embedding_status").and_then(|v| v.as_str()) == Some("ready") {
                if let Some(new_obj) = node.properties.as_object_mut() {
                    new_obj.insert("embedding_status".to_string(), serde_json::json!("stale"));
                }
            }
            return;
        }
        if let Some(new_obj) = node.properties.as_object_mut() {
            for key in [
                "embedding_status",
                "embedding_model",
                "embedding_dim",
                "embedding_norm",
                "embedding_preview",
            ] {
                if !new_obj.contains_key(key) {
                    if let Some(val) = old_obj.get(key) {
                        new_obj.insert(key.to_string(), val.clone());
                    }
                }
            }
        }
    }

    /// 为 fact_nodes 批量生成本地 Ollama Embedding 并注入摘要属性
    pub fn embed_fact_nodes(&self, limit: usize) -> Result<usize> {
        let client = crate::memory::embedding::EmbeddingClient::default();
        let mut client_available: Option<bool> = None;
        let nodes = self.storage.list_all_fact_nodes(limit.max(5_000))?;
        let mut updated = 0usize;
        for mut n in nodes {
            if updated >= limit {
                break;
            }
            let status = n
                .properties
                .get("embedding_status")
                .and_then(|v| v.as_str());
            if status != Some("stale") {
                if let Ok(existing_vec) = self.storage.get_fact_node_embedding(&n.id) {
                    if !existing_vec.is_empty() {
                        if status != Some("ready") {
                            if !n.properties.is_object() {
                                n.properties = serde_json::json!({});
                            }
                            if let Some(obj) = n.properties.as_object_mut() {
                                obj.insert(
                                    "embedding_status".to_string(),
                                    serde_json::json!("ready"),
                                );
                            }
                            self.storage.upsert_fact_node(&n)?;
                        }
                        continue;
                    }
                }
            }
            let available = *client_available.get_or_insert_with(|| client.is_available());
            if !available {
                return Ok(updated);
            }
            let desc = n
                .properties
                .get("description")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let domain = n
                .properties
                .get("domain")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let cpath = n
                .properties
                .get("canonical_path")
                .or_else(|| n.properties.get("abs_path"))
                .or_else(|| n.properties.get("full_path"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let text = format!(
                "[{}] {} | {} | {} | {} | {}",
                n.node_type, n.name, n.label, domain, cpath, desc
            );
            if let Some(vec) = client.embed_text(&text) {
                self.storage.update_fact_node_embedding(&n.id, &vec)?;
                if let Some(obj) = n.properties.as_object_mut() {
                    crate::memory::embedding::inject_embedding_meta(
                        obj,
                        client.model_name(),
                        &vec,
                    );
                }
                self.storage.upsert_fact_node(&n)?;
                updated += 1;
            }
        }
        Ok(updated)
    }

    /// 构造高信息密度的 `file:*` 事实节点（优先融合 `assets` 表，缺失时实时物理探针补全）
    fn build_file_fact_node(&self, raw_path: &str, role_hint: &str) -> FactNodeRecord {
        let norm = raw_path.trim().trim_end_matches('/');
        let path_str = if norm.is_empty() { raw_path } else { norm };
        let path = Path::new(path_str);
        let file_name = path
            .file_name()
            .and_then(|f| f.to_str())
            .unwrap_or(path_str)
            .to_string();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();

        let mut props = serde_json::Map::new();
        props.insert("canonical_path".to_string(), serde_json::json!(path_str));
        props.insert("full_path".to_string(), serde_json::json!(path_str));
        props.insert("file_name".to_string(), serde_json::json!(file_name));
        if !ext.is_empty() {
            props.insert("extension".to_string(), serde_json::json!(ext));
        }
        props.insert("role_hint".to_string(), serde_json::json!(role_hint));

        // 1. 尝试从 assets 表回填完整语义元数据
        if let Ok(Some(asset)) = self.storage.get_asset_by_path(path_str) {
            if let Some(obj) = asset.desc_kv.as_object() {
                for (k, v) in obj {
                    props.insert(k.clone(), v.clone());
                }
            }
            props.insert("asset_type".to_string(), serde_json::json!(asset.asset_type));
            props.insert("owner".to_string(), serde_json::json!(asset.owner));
            props.insert("security_level".to_string(), serde_json::json!(asset.security_level));
            props.insert("scan_tier".to_string(), serde_json::json!(asset.scan_tier));
            if let Some(sz) = asset.size_bytes {
                props.insert("size_bytes".to_string(), serde_json::json!(sz));
            }
            if !asset.tags.is_empty() {
                props.insert("tags".to_string(), serde_json::json!(asset.tags));
            }
            if let Some(ref u) = asset.usage {
                props.insert("usage".to_string(), serde_json::json!(u));
            }
            let desc = asset
                .description
                .clone()
                .filter(|d| !d.trim().is_empty())
                .unwrap_or_else(|| format!("宿主机纳管资产 {} ({})", file_name, path_str));
            props.insert("description".to_string(), serde_json::json!(desc));

            return FactNodeRecord {
                id: format!("file:{}", path_str),
                node_type: "file".to_string(),
                name: file_name,
                label: format!("依赖资产: {}", path_str),
                properties: serde_json::Value::Object(props),
                updated_at: None,
            };
        }

        // 2. 系统级/外部路径：实时物理探针补全
        let meta = fs::symlink_metadata(path).ok();
        let exists = meta.is_some();
        let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
        let is_symlink = meta.as_ref().map(|m| m.file_type().is_symlink()).unwrap_or(false);
        let size_bytes = fs::metadata(path).ok().map(|m| m.len());
        let last_modified_at = fs::metadata(path)
            .ok()
            .and_then(|m| m.modified().ok())
            .map(|t| {
                let dt: DateTime<Local> = t.into();
                dt.to_rfc3339()
            });
        #[cfg(unix)]
        let (file_mode, is_executable) = fs::metadata(path)
            .ok()
            .map(|m| {
                use std::os::unix::fs::PermissionsExt;
                let mode = m.permissions().mode() & 0o7777;
                (Some(format!("{:04o}", mode)), (mode & 0o111) != 0)
            })
            .unwrap_or((None, false));
        #[cfg(not(unix))]
        let (file_mode, is_executable): (Option<String>, bool) = (None, false);

        let file_kind = detect_system_file_kind(path, is_dir, is_executable, &ext);
        let domain = if path_str.starts_with("/etc/") {
            "system_config"
        } else if path_str.starts_with("/usr/") || path_str.starts_with("/bin/") || path_str.starts_with("/sbin/") {
            "system_runtime"
        } else if path_str.starts_with("/run/") || path_str.starts_with("/var/") {
            "system_state"
        } else {
            "host_file"
        };

        let description = if !exists {
            format!("引用路径 {} (当前物理路径不存在或待挂载)", path_str)
        } else if is_dir {
            format!("系统目录 {} (由 {} 引用)", path_str, role_hint)
        } else {
            format!(
                "{} {} ({}, {} bytes{})",
                file_kind_zh(&file_kind),
                file_name,
                path_str,
                size_bytes.unwrap_or(0),
                if is_executable { ", 可执行" } else { "" }
            )
        };

        props.insert("description".to_string(), serde_json::json!(description));
        props.insert("domain".to_string(), serde_json::json!(domain));
        props.insert("category".to_string(), serde_json::json!(file_kind));
        props.insert("exists".to_string(), serde_json::json!(exists));
        props.insert("is_dir".to_string(), serde_json::json!(is_dir));
        props.insert("is_symlink".to_string(), serde_json::json!(is_symlink));
        props.insert("is_executable".to_string(), serde_json::json!(is_executable));
        if let Some(sz) = size_bytes {
            props.insert("size_bytes".to_string(), serde_json::json!(sz));
        }
        if let Some(mode) = file_mode {
            props.insert("file_mode".to_string(), serde_json::json!(mode));
        }
        if let Some(mtime) = last_modified_at {
            props.insert("last_modified_at".to_string(), serde_json::json!(mtime));
        }

        FactNodeRecord {
            id: format!("file:{}", path_str),
            node_type: "file".to_string(),
            name: file_name,
            label: format!("配置/执行依赖: {}", path_str),
            properties: serde_json::Value::Object(props),
            updated_at: None,
        }
    }

    /// 查询以指定实体为核心的 N 跳关系子图
    pub fn query_subgraph(&self, query: &str, max_hops: usize) -> Result<SubGraph> {
        let trimmed = query.trim();
        // 尝试精确匹配 ID
        if let Some(node) = self.storage.get_fact_node(trimmed)? {
            return self
                .storage
                .traverse_fact_graph_filtered(&node.id, max_hops, 0.0, None);
        }

        // 模糊搜索候选节点
        let candidates = self.storage.find_fact_nodes_by_name(trimmed)?;
        if let Some(first) = candidates.first() {
            self.storage
                .traverse_fact_graph_filtered(&first.id, max_hops, 0.0, None)
        } else {
            Ok(SubGraph::default())
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_property_graph_organizer_and_mermaid_rendering() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let organizer = PropertyGraphOrganizer::new(storage.clone());

        // 手工注入测试节点与边
        let n1 = FactNodeRecord {
            id: "project:agent-body".to_string(),
            node_type: "project".to_string(),
            name: "agent-body".to_string(),
            label: "Agent 本体工程".to_string(),
            properties: serde_json::json!({}),
            updated_at: None,
        };
        let n2 = FactNodeRecord {
            id: "service:agent-body".to_string(),
            node_type: "service".to_string(),
            name: "agent-body".to_string(),
            label: "Agent 本体守护进程".to_string(),
            properties: serde_json::json!({}),
            updated_at: None,
        };
        let n3 = FactNodeRecord {
            id: "port:8000".to_string(),
            node_type: "port".to_string(),
            name: "8000".to_string(),
            label: "服务端口8000".to_string(),
            properties: serde_json::json!({}),
            updated_at: None,
        };

        storage.upsert_fact_node(&n1).unwrap();
        storage.upsert_fact_node(&n2).unwrap();
        storage.upsert_fact_node(&n3).unwrap();

        storage.upsert_fact_edge(&FactEdgeRecord::new_explicit(
            "service:agent-body",
            "project:agent-body",
            "depends_on",
            serde_json::json!({}),
            1.0,
        )).unwrap();

        storage.upsert_fact_edge(&FactEdgeRecord::new_explicit(
            "service:agent-body",
            "port:8000",
            "listens_on",
            serde_json::json!({}),
            1.0,
        )).unwrap();

        // 提取子图
        let sub = organizer.query_subgraph("agent-body", 2).expect("query subgraph");
        assert_eq!(sub.nodes.len(), 3);
        assert_eq!(sub.edges.len(), 2);

        // 验证报告与 Mermaid 输出
        let report = organizer.format_graph_report(&sub);
        assert!(report.contains("flowchart LR"));
        assert!(report.contains("service_agent_body"));
        assert!(report.contains("port_8000"));
        assert!(report.contains("监听"));
        assert!(report.contains("依赖"));

        // 隔离边不得出现在 query_subgraph 中
        storage
            .upsert_fact_node(&FactNodeRecord {
                id: "service:ghost".to_string(),
                node_type: "service".to_string(),
                name: "ghost".to_string(),
                label: "ghost".to_string(),
                properties: serde_json::json!({}),
                updated_at: None,
            })
            .unwrap();
        storage
            .upsert_fact_edge(&FactEdgeRecord::new_explicit(
                "service:agent-body",
                "service:ghost",
                "causes",
                serde_json::json!({"epistemic_status": "quarantined"}),
                0.2,
            ))
            .unwrap();
        let sub_filtered = organizer.query_subgraph("agent-body", 2).expect("filtered");
        assert!(sub_filtered.edges.iter().all(|e| e.target_id != "service:ghost"));
        assert!(sub_filtered.nodes.iter().all(|n| n.id != "service:ghost"));
    }

    #[test]
    fn test_embed_fact_nodes_skips_existing_and_preserves_meta() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let organizer = PropertyGraphOrganizer::new(storage.clone());

        // 1. 节点已有向量但缺少 embedding_status -> embed_fact_nodes 应跳过 HTTP 并补齐 ready，同时保留 model/dim
        let existing_vec = vec![0.1_f32, 0.2, 0.3, 0.4];
        storage
            .upsert_fact_node(&FactNodeRecord {
                id: "project:demo-embed".to_string(),
                node_type: "project".to_string(),
                name: "demo-embed".to_string(),
                label: "Demo".to_string(),
                properties: serde_json::json!({
                    "description": "unchanged description",
                    "embedding_model": "nomic-embed-text",
                    "embedding_dim": 4,
                }),
                updated_at: None,
            })
            .expect("upsert");
        storage
            .update_fact_node_embedding("project:demo-embed", &existing_vec)
            .expect("set embedding");

        let newly_embedded = organizer.embed_fact_nodes(10).expect("embed_fact_nodes");
        assert_eq!(newly_embedded, 0, "已有向量且非 stale 应跳过 HTTP 重算");

        let after = storage
            .get_fact_node("project:demo-embed")
            .expect("get_fact_node")
            .expect("exists");
        assert_eq!(
            after.properties.get("embedding_status").and_then(|v| v.as_str()),
            Some("ready")
        );
        assert_eq!(
            after.properties.get("embedding_model").and_then(|v| v.as_str()),
            Some("nomic-embed-text")
        );
        assert_eq!(
            after.properties.get("embedding_dim").and_then(|v| v.as_u64()),
            Some(4)
        );
        assert_eq!(
            storage
                .get_fact_node_embedding("project:demo-embed")
                .expect("get vec"),
            existing_vec
        );

        // 2. preserve_fact_node_embedding_meta 在 description 未变时无损保留 embedding 元数据
        let mut refreshed_same = FactNodeRecord {
            id: "project:demo-embed".to_string(),
            node_type: "project".to_string(),
            name: "demo-embed".to_string(),
            label: "Demo Updated Label".to_string(),
            properties: serde_json::json!({
                "description": "unchanged description",
            }),
            updated_at: None,
        };
        organizer.preserve_fact_node_embedding_meta(&mut refreshed_same);
        assert_eq!(
            refreshed_same.properties.get("embedding_status").and_then(|v| v.as_str()),
            Some("ready")
        );
        assert_eq!(
            refreshed_same.properties.get("embedding_model").and_then(|v| v.as_str()),
            Some("nomic-embed-text")
        );
        assert_eq!(
            refreshed_same.properties.get("embedding_dim").and_then(|v| v.as_u64()),
            Some(4)
        );

        // 3. description 变化时不应保留 ready，而是标记 stale
        let mut refreshed_changed = FactNodeRecord {
            id: "project:demo-embed".to_string(),
            node_type: "project".to_string(),
            name: "demo-embed".to_string(),
            label: "Demo".to_string(),
            properties: serde_json::json!({
                "description": "new description",
            }),
            updated_at: None,
        };
        organizer.preserve_fact_node_embedding_meta(&mut refreshed_changed);
        assert_eq!(
            refreshed_changed.properties.get("embedding_status").and_then(|v| v.as_str()),
            Some("stale")
        );
        assert!(refreshed_changed.properties.get("embedding_model").is_none());
    }

    #[test]
    fn test_embed_fact_nodes_backfills_ready_beyond_500_without_ollama() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let organizer = PropertyGraphOrganizer::new(storage.clone());
        let total = 550usize;
        let vec = vec![0.25_f32, 0.5_f32, 0.75_f32, 1.0_f32];
        for i in 0..total {
            let id = format!("domain_term:bulk-{i:04}");
            storage
                .upsert_fact_node(&FactNodeRecord {
                    id: id.clone(),
                    node_type: "domain_term".to_string(),
                    name: format!("bulk-{i:04}"),
                    label: format!("Bulk {i}"),
                    properties: serde_json::json!({ "description": "existing vec" }),
                    updated_at: None,
                })
                .expect("upsert node");
            storage
                .update_fact_node_embedding(&id, &vec)
                .expect("set vec");
        }

        // Small limit must still widen scan window to max(5_000) and backfill all 550 existing-vec nodes
        let embedded = organizer.embed_fact_nodes(10).expect("embed_fact_nodes");
        assert_eq!(embedded, 0, "no Ollama call should be needed when vectors exist");

        let nodes = storage.list_all_fact_nodes(1_000).expect("list nodes");
        assert_eq!(nodes.len(), total);
        let ready_count = nodes
            .iter()
            .filter(|n| {
                n.properties.get("embedding_status").and_then(|v| v.as_str()) == Some("ready")
            })
            .count();
        assert_eq!(ready_count, total, "all 550 nodes should converge to ready");
    }
}
