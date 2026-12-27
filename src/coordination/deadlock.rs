use std::collections::{HashMap, HashSet};
use std::path::Path;
use serde::{Deserialize, Serialize};
use crate::storage::models::{CoordinationLock, LockWaitEntry};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeadlockCycle {
    pub cycle_agents: Vec<String>,
    pub cycle_resources: Vec<String>,
    pub suggestion: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeadlockReport {
    pub has_deadlock: bool,
    pub wait_edges_count: usize,
    pub cycles: Vec<DeadlockCycle>,
}

/// 基于 Wait-For Graph (WFG) 的多 Agent 死锁环路检测引擎
pub struct DeadlockDetector;

impl DeadlockDetector {
    /// 将 `(agent, session_id)` 编码为 WFG 节点键，隔离同 Agent 不同会话的持锁/等锁视图
    pub fn owner_key(agent: &str, session_id: Option<&str>) -> String {
        match session_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(sid) => format!("{agent}#{sid}"),
            None => agent.to_string(),
        }
    }

    /// 构建有向等待图 (Waiter -> Holder) 并执行 DFS 环路检测
    /// `pending_request`: 可选 `(applicant_agent, resource_type, norm_resource_id)`，用于入队前死锁预判
    pub fn detect(
        active_locks: &[CoordinationLock],
        wait_queue: &[LockWaitEntry],
        pending_request: Option<(&str, &str, &str)>,
    ) -> DeadlockReport {
        Self::detect_with_session_request(
            active_locks,
            wait_queue,
            pending_request.map(|(applicant, rt, rid)| (applicant, None, rt, rid, "exclusive")),
        )
    }

    /// 带显式请求锁粒度（`exclusive` / `shared`）的死锁环路预检测
    pub fn detect_with_request(
        active_locks: &[CoordinationLock],
        wait_queue: &[LockWaitEntry],
        pending_request: Option<(&str, &str, &str, &str)>,
    ) -> DeadlockReport {
        Self::detect_with_session_request(
            active_locks,
            wait_queue,
            pending_request.map(|(applicant, rt, rid, scope)| (applicant, None, rt, rid, scope)),
        )
    }

    /// 带可选 `session_id` 的死锁环路预检测（同 `holder_agent` 不同 `session_id` 视作独立节点）
    pub fn detect_with_session_request(
        active_locks: &[CoordinationLock],
        wait_queue: &[LockWaitEntry],
        pending_request: Option<(&str, Option<&str>, &str, &str, &str)>,
    ) -> DeadlockReport {
        // 预先归一化全部活跃锁（避免在 wait_queue × active_locks 双层循环内重复触发 canonicalize）
        let normalized_locks: Vec<(String, &str, &str, String)> = active_locks
            .iter()
            .map(|lock| {
                let holder_key = Self::owner_key(
                    &lock.holder_agent,
                    crate::storage::capabilities::extract_lock_session_id(lock.metadata.as_ref()),
                );
                let norm_rid = Self::normalize_for_conflict(&lock.resource_type, &lock.resource_id);
                (
                    holder_key,
                    lock.resource_type.as_str(),
                    lock.scope.as_str(),
                    norm_rid,
                )
            })
            .collect();

        // 邻接表: waiter_key -> Vec<(holder_key, resource_desc)>
        let mut adj: HashMap<String, Vec<(String, String)>> = HashMap::new();
        let mut edge_count = 0usize;

        let mut add_wait_edges = |waiter_key: &str, rt: &str, rid: &str, req_scope: &str| {
            let norm_rid = Self::normalize_for_conflict(rt, rid);
            for (idx, (holder_key, lock_rt, lock_scope, lock_norm_id)) in
                normalized_locks.iter().enumerate()
            {
                if holder_key == waiter_key {
                    continue;
                }
                if req_scope.eq_ignore_ascii_case("shared")
                    && lock_scope.eq_ignore_ascii_case("shared")
                {
                    continue;
                }
                if Self::resources_conflict_normalized(rt, &norm_rid, lock_rt, lock_norm_id) {
                    let lock = &active_locks[idx];
                    let res_desc = format!("{}:{}", lock.resource_type, lock.resource_id);
                    adj.entry(waiter_key.to_string())
                        .or_default()
                        .push((holder_key.clone(), res_desc));
                    edge_count += 1;
                }
            }
        };

        for w in wait_queue {
            if w.status == "waiting" || w.status == "notified" {
                add_wait_edges(&w.waiting_agent, &w.resource_type, &w.resource_id, &w.scope);
            }
        }

        if let Some((applicant, applicant_sid, rt, rid, scope)) = pending_request {
            let applicant_key = Self::owner_key(applicant, applicant_sid);
            add_wait_edges(&applicant_key, rt, rid, scope);
        }

        // DFS 环路检测
        let mut state: HashMap<String, u8> = HashMap::new(); // 0=unvisited, 1=visiting, 2=visited
        let mut path_agents: Vec<String> = Vec::new();
        let mut path_resources: Vec<String> = Vec::new();
        let mut cycles: Vec<DeadlockCycle> = Vec::new();
        let mut seen_cycle_sigs: HashSet<String> = HashSet::new();

        let nodes: Vec<String> = adj.keys().cloned().collect();
        for start in nodes {
            if state.get(&start).copied().unwrap_or(0) == 0 {
                Self::dfs(
                    &start,
                    &adj,
                    &mut state,
                    &mut path_agents,
                    &mut path_resources,
                    &mut cycles,
                    &mut seen_cycle_sigs,
                );
            }
        }

        DeadlockReport {
            has_deadlock: !cycles.is_empty(),
            wait_edges_count: edge_count,
            cycles,
        }
    }

    fn dfs(
        node: &str,
        adj: &HashMap<String, Vec<(String, String)>>,
        state: &mut HashMap<String, u8>,
        path_agents: &mut Vec<String>,
        path_resources: &mut Vec<String>,
        cycles: &mut Vec<DeadlockCycle>,
        seen_cycle_sigs: &mut HashSet<String>,
    ) {
        state.insert(node.to_string(), 1);
        path_agents.push(node.to_string());

        if let Some(neighbors) = adj.get(node) {
            for (next_holder, res_desc) in neighbors {
                let st = state.get(next_holder).copied().unwrap_or(0);
                if st == 1 {
                    // 发现环路！截取从 next_holder 开始的环
                    if let Some(idx) = path_agents.iter().position(|a| a == next_holder) {
                        let mut cycle_agents = path_agents[idx..].to_vec();
                        cycle_agents.push(next_holder.clone());
                        let mut cycle_resources = if idx < path_resources.len() {
                            path_resources[idx..].to_vec()
                        } else {
                            Vec::new()
                        };
                        cycle_resources.push(res_desc.clone());

                        let mut sorted_agents = path_agents[idx..].to_vec();
                        sorted_agents.sort();
                        let sig = sorted_agents.join("->");
                        if seen_cycle_sigs.insert(sig) {
                            let suggestion = format!(
                                "检测到死锁环路 [{}]，建议最后申请方 '{}' 主动放弃等待或先释放已持有资源 ({})。",
                                cycle_agents.join(" -> "),
                                node,
                                cycle_resources.join(", ")
                            );
                            cycles.push(DeadlockCycle {
                                cycle_agents,
                                cycle_resources,
                                suggestion,
                            });
                        }
                    }
                } else if st == 0 {
                    path_resources.push(res_desc.clone());
                    Self::dfs(
                        next_holder,
                        adj,
                        state,
                        path_agents,
                        path_resources,
                        cycles,
                        seen_cycle_sigs,
                    );
                    path_resources.pop();
                }
            }
        }

        path_agents.pop();
        state.insert(node.to_string(), 2);
    }

    /// 仅对目录/文件资源做一次路径归一化，其余资源类型原样保留
    fn normalize_for_conflict(rt: &str, rid: &str) -> String {
        if rt == "directory" || rt == "file" {
            crate::coordination::lock_registry::LockRegistry::normalize_resource_id(
                &crate::coordination::lock_registry::ResourceType::from_str_loose(rt),
                rid,
            )
        } else {
            rid.to_string()
        }
    }

    /// 基于已归一化资源标识判断两个资源是否存在互斥冲突（纯内存比较，零文件系统 syscall）
    fn resources_conflict_normalized(rt_a: &str, norm_a: &str, rt_b: &str, norm_b: &str) -> bool {
        if rt_a == rt_b && norm_a == norm_b {
            return true;
        }
        // 目录/文件层级互斥传递（调用方已完成归一化，直接做组件级祖先/后代比较）
        if (rt_a == "directory" || rt_a == "file") && (rt_b == "directory" || rt_b == "file") {
            let pa = Path::new(norm_a);
            let pb = Path::new(norm_b);
            if pa.starts_with(pb) || pb.starts_with(pa) {
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_lock(rt: &str, rid: &str, holder: &str) -> CoordinationLock {
        CoordinationLock {
            lock_id: format!("l-{}-{}", holder, rid),
            resource_type: rt.to_string(),
            resource_id: rid.to_string(),
            scope: "exclusive".to_string(),
            holder_agent: holder.to_string(),
            holder_pid: None,
            acquired_at: "2026-11-18T00:00:00Z".to_string(),
            expires_at: "2099-01-01T00:00:00Z".to_string(),
            metadata: None,
        }
    }

    fn make_wait(rt: &str, rid: &str, waiter: &str) -> LockWaitEntry {
        LockWaitEntry {
            wait_id: format!("w-{}-{}", waiter, rid),
            resource_type: rt.to_string(),
            resource_id: rid.to_string(),
            scope: "exclusive".to_string(),
            waiting_agent: waiter.to_string(),
            priority: 100,
            enqueued_at: "2026-11-18T00:00:01Z".to_string(),
            timeout_at: "2099-01-01T00:00:00Z".to_string(),
            status: "waiting".to_string(),
        }
    }

    #[test]
    fn test_two_agent_deadlock_detected() {
        // Agent A 持 port:8080 等 port:8081；Agent B 持 port:8081 拟等 port:8080
        let locks = vec![
            make_lock("port", "8080", "agent-a"),
            make_lock("port", "8081", "agent-b"),
        ];
        let waits = vec![make_wait("port", "8081", "agent-a")];

        let rep = DeadlockDetector::detect(&locks, &waits, Some(("agent-b", "port", "8080")));
        assert!(rep.has_deadlock);
        assert_eq!(rep.cycles.len(), 1);
        assert!(rep.cycles[0].cycle_agents.contains(&"agent-a".to_string()));
        assert!(rep.cycles[0].cycle_agents.contains(&"agent-b".to_string()));
    }

    #[test]
    fn test_three_agent_cycle_with_directory_hierarchy() {
        // A 持 dir:/work/ 等 port:9000; B 持 port:9000 等 service:pg.service; C 持 service:pg.service 拟写 file:/work/a.rs
        let locks = vec![
            make_lock("directory", "/work/", "agent-a"),
            make_lock("port", "9000", "agent-b"),
            make_lock("service", "pg.service", "agent-c"),
        ];
        let waits = vec![
            make_wait("port", "9000", "agent-a"),
            make_wait("service", "pg.service", "agent-b"),
        ];

        let rep = DeadlockDetector::detect(&locks, &waits, Some(("agent-c", "file", "/work/a.rs")));
        assert!(rep.has_deadlock, "目录祖先互斥传递必须触发 3-Agent 死锁检出");
        assert_eq!(rep.cycles[0].cycle_agents.len(), 4); // C -> A -> B -> C
    }

    #[test]
    fn test_aud035_same_agent_cross_session_deadlock_detected() {
        let mut l1 = make_lock("port", "8080", "agent-x");
        l1.metadata = Some(serde_json::json!({ "session_id": "s1" }));
        let mut l2 = make_lock("port", "8081", "agent-x");
        l2.metadata = Some(serde_json::json!({ "session_id": "s2" }));
        let locks = vec![l1, l2];

        let waits = vec![make_wait(
            "port",
            "8081",
            &DeadlockDetector::owner_key("agent-x", Some("s1")),
        )];
        let rep = DeadlockDetector::detect_with_session_request(
            &locks,
            &waits,
            Some(("agent-x", Some("s2"), "port", "8080", "exclusive")),
        );
        assert!(rep.has_deadlock, "同 agent 不同 session 交叉等待必须检出死锁");
        assert_eq!(rep.cycles.len(), 1);
        assert!(rep.cycles[0].cycle_agents.contains(&"agent-x#s1".to_string()));
        assert!(rep.cycles[0].cycle_agents.contains(&"agent-x#s2".to_string()));
    }

    #[test]
    fn test_symlink_and_dotdot_directory_ancestor_deadlock_equivalence() {
        let dir = tempfile::tempdir().expect("tempdir");
        let real_dir = dir.path().join("real_work");
        let sub_dir = real_dir.join("sub");
        std::fs::create_dir_all(&sub_dir).expect("create_dir_all");
        let real_file = real_dir.join("target.rs");
        std::fs::write(&real_file, "fn ok() {}\n").expect("write");

        let dotdot_file = sub_dir.join("..").join("target.rs");
        let locks = vec![
            make_lock("directory", &real_dir.to_string_lossy(), "agent-a"),
            make_lock("port", "9100", "agent-b"),
        ];
        let waits = vec![make_wait("port", "9100", "agent-a")];

        let rep_dotdot = DeadlockDetector::detect(
            &locks,
            &waits,
            Some(("agent-b", "file", &dotdot_file.to_string_lossy())),
        );
        assert!(rep_dotdot.has_deadlock, "dot-dot 归一化路径应与真实祖先目录构成死锁");

        #[cfg(unix)]
        {
            let link_dir = dir.path().join("link_work");
            std::os::unix::fs::symlink(&real_dir, &link_dir).expect("symlink");
            let linked_file = link_dir.join("target.rs");
            let rep_symlink = DeadlockDetector::detect(
                &locks,
                &waits,
                Some(("agent-b", "file", &linked_file.to_string_lossy())),
            );
            assert!(
                rep_symlink.has_deadlock,
                "符号链接目录路径应与真实祖先目录构成死锁"
            );
        }
    }
}
