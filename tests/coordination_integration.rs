use std::sync::{mpsc, Arc, Barrier};
use std::thread;
use agent_body::storage::{CoordinationLock, Storage};
use agent_body::coordination::{CoordinationEngine, LockRequest, LockResult, LockScope, ResourceType};
use agent_body::api::hooks::AgentHookEngine;

#[path = "common/pg.rs"]
mod pg;

#[test]
fn test_concurrent_port_lock_exclusion() {
    let storage = Storage::open_in_memory().expect("open storage");
    let engine = Arc::new(CoordinationEngine::new(storage.provider().clone()));

    let mut handles = Vec::new();
    for i in 1..=2 {
        let engine_clone = engine.clone();
        let handle = thread::spawn(move || {
            let req = LockRequest {
                resource_type: ResourceType::Port,
                resource_id: "8088".to_string(),
                scope: LockScope::Exclusive,
                holder_agent: format!("agent-{}", i),
                holder_pid: Some(std::process::id()),
                ttl_seconds: 60,
                metadata: None,
            };
            engine_clone.try_acquire(&req).expect("try acquire")
        });
        handles.push(handle);
    }

    let mut granted_count = 0;
    let mut denied_count = 0;

    for h in handles {
        match h.join().expect("thread join") {
            LockResult::Granted { .. } => granted_count += 1,
            LockResult::Denied { .. } => denied_count += 1,
            LockResult::Deadlock { suggestion, .. } => panic!("Unexpected deadlock: {}", suggestion),
            LockResult::Timeout { suggestion, .. } => panic!("Unexpected timeout: {}", suggestion),
            LockResult::Error { message } => panic!("Unexpected error: {}", message),
        }
    }

    assert_eq!(granted_count, 1, "两个并发竞争排他锁的 Agent 必须恰好 1 个获得锁");
    assert_eq!(denied_count, 1, "未获得排他锁的 Agent 必须收到 Denied");
}

#[test]
fn test_concurrent_directory_lock_shared() {
    let storage = Storage::open_in_memory().expect("open storage");
    let engine = Arc::new(CoordinationEngine::new(storage.provider().clone()));

    let mut handles = Vec::new();
    for i in 1..=3 {
        let engine_clone = engine.clone();
        let handle = thread::spawn(move || {
            let req = LockRequest {
                resource_type: ResourceType::Directory,
                resource_id: "/root/new/shared_data/".to_string(),
                scope: LockScope::Shared,
                holder_agent: format!("reader-agent-{}", i),
                holder_pid: None,
                ttl_seconds: 60,
                metadata: None,
            };
            engine_clone.try_acquire(&req).expect("try acquire shared")
        });
        handles.push(handle);
    }

    let mut granted_count = 0;
    for h in handles {
        if let LockResult::Granted { .. } = h.join().expect("join") {
            granted_count += 1;
        }
    }

    assert_eq!(granted_count, 3, "所有申请共享锁的 Agent 均应成功获取");
}

#[test]
fn test_shared_to_exclusive_upgrade_conflict_is_denied() {
    let storage = Storage::open_in_memory().expect("open storage");
    let engine = CoordinationEngine::new(storage.provider().clone());
    for holder in ["agent-a", "agent-b"] {
        let req = LockRequest {
            resource_type: ResourceType::File,
            resource_id: "/repo/shared.rs".to_string(),
            scope: LockScope::Shared,
            holder_agent: holder.to_string(),
            holder_pid: None,
            ttl_seconds: 120,
            metadata: None,
        };
        assert!(matches!(engine.try_acquire(&req).expect("shared acquire"), LockResult::Granted { .. }));
    }

    let upgrade = LockRequest {
        resource_type: ResourceType::File,
        resource_id: "/repo/shared.rs".to_string(),
        scope: LockScope::Exclusive,
        holder_agent: "agent-a".to_string(),
        holder_pid: None,
        ttl_seconds: 120,
        metadata: None,
    };
    assert!(matches!(engine.try_acquire(&upgrade).expect("upgrade"), LockResult::Denied { .. }));
}

#[test]
fn test_parent_child_file_locks_conflict_in_both_directions() {
    let storage = Storage::open_in_memory().expect("open storage");
    let engine = CoordinationEngine::new(storage.provider().clone());
    let parent = LockRequest {
        resource_type: ResourceType::Directory,
        resource_id: "/repo/".to_string(),
        scope: LockScope::Exclusive,
        holder_agent: "parent-agent".to_string(),
        holder_pid: None,
        ttl_seconds: 120,
        metadata: None,
    };
    assert!(matches!(engine.try_acquire(&parent).expect("parent acquire"), LockResult::Granted { .. }));
    let child = LockRequest {
        resource_type: ResourceType::File,
        resource_id: "/repo/src/lib.rs".to_string(),
        scope: LockScope::Exclusive,
        holder_agent: "child-agent".to_string(),
        holder_pid: None,
        ttl_seconds: 120,
        metadata: None,
    };
    let child_result = engine.try_acquire(&child).expect("child acquire");
    assert!(matches!(child_result, LockResult::Denied { .. }), "expected Denied, got {child_result:?}");

    let parent_lock = storage
        .get_coordination_lock("directory", "/repo/")
        .expect("get parent")
        .expect("parent lock");
    assert!(engine.release(&parent_lock.lock_id, "parent-agent").expect("release parent"));

    let child_first = LockRequest {
        resource_type: ResourceType::File,
        resource_id: "/other/lib.rs".to_string(),
        scope: LockScope::Exclusive,
        holder_agent: "child-agent".to_string(),
        holder_pid: None,
        ttl_seconds: 120,
        metadata: None,
    };
    assert!(matches!(engine.try_acquire(&child_first).expect("child first"), LockResult::Granted { .. }));
    let parent_second = LockRequest {
        resource_type: ResourceType::Directory,
        resource_id: "/other/".to_string(),
        scope: LockScope::Exclusive,
        holder_agent: "parent-agent".to_string(),
        holder_pid: None,
        ttl_seconds: 120,
        metadata: None,
    };
    assert!(matches!(engine.try_acquire(&parent_second).expect("parent second"), LockResult::Denied { .. }));
}

#[test]
fn test_release_requires_holder_and_uses_conditional_delete() {
    let storage = Storage::open_in_memory().expect("open storage");
    let engine = CoordinationEngine::new(storage.provider().clone());
    let req = LockRequest {
        resource_type: ResourceType::File,
        resource_id: "/repo/owned.rs".to_string(),
        scope: LockScope::Exclusive,
        holder_agent: "owner".to_string(),
        holder_pid: None,
        ttl_seconds: 120,
        metadata: None,
    };
    let lock_id = match engine.try_acquire(&req).expect("acquire") {
        LockResult::Granted { lock_id, .. } => lock_id,
        other => panic!("unexpected lock result: {other:?}"),
    };
    assert!(!engine.release(&lock_id, "intruder").expect("denied release"));
    assert!(storage.get_coordination_lock("file", "/repo/owned.rs").expect("get lock").is_some());
    assert!(engine.release(&lock_id, "owner").expect("owner release"));
}

#[test]
fn test_lock_then_hook_integration() {
    let storage = Storage::open_in_memory().expect("open storage");
    let engine = CoordinationEngine::new(storage.provider().clone());

    let req = LockRequest {
        resource_type: ResourceType::Port,
        resource_id: "8089".to_string(),
        scope: LockScope::Exclusive,
        holder_agent: "agent-owner".to_string(),
        holder_pid: None,
        ttl_seconds: 120,
        metadata: None,
    };
    let acq = engine.try_acquire(&req).expect("acquire");
    assert!(matches!(acq, LockResult::Granted { .. }));

    // 模拟第三方 Agent 调用工具前触发 PreHook（显式指定 BodyOnly，隔离宿主机 config.toml 运行态配置）
    let hook_engine = AgentHookEngine::new(storage);
    let pre_res = hook_engine.pre_tool_call_with_runtime(
        "bind_port",
        &serde_json::json!({
            "port": 8089
        }),
        agent_body::config::RuntimeMode::BodyOnly,
        "body",
    );

    assert!(pre_res.has_warnings, "已加锁资源在 pre-hook 阶段必须产生告警");
    assert!(pre_res.warnings.iter().any(|w| w.contains("agent-owner")), "告警信息必须清晰呈现持有者 Agent 标识");
}

#[test]
fn test_ttl_expiry_and_reacquire() {
    let storage = Storage::open_in_memory().expect("open storage");
    let engine = CoordinationEngine::new(storage.provider().clone());

    let req1 = LockRequest {
        resource_type: ResourceType::Service,
        resource_id: "test-microservice.service".to_string(),
        scope: LockScope::Exclusive,
        holder_agent: "agent-first".to_string(),
        holder_pid: None,
        ttl_seconds: 5, // 最小 5 秒
        metadata: None,
    };
    let res1 = engine.try_acquire(&req1).expect("acquire 1");
    let lock_id = match res1 {
        LockResult::Granted { lock_id, .. } => lock_id,
        _ => panic!("acquire 1 failed"),
    };

    // 人工将该锁的 expires_at 篡改为过去的时间戳，模拟 TTL 到期
    let expired_lock = CoordinationLock {
        lock_id,
        resource_type: "service".to_string(),
        resource_id: "test-microservice.service".to_string(),
        scope: "exclusive".to_string(),
        holder_agent: "agent-first".to_string(),
        holder_pid: None,
        acquired_at: "2020-01-01T00:00:00Z".to_string(),
        expires_at: "2020-01-01T00:00:01Z".to_string(),
        metadata: None,
    };
    let _ = storage.insert_coordination_lock(&expired_lock);

    // Agent B 尝试获取同一资源锁，应成功顶替/获取
    let req2 = LockRequest {
        resource_type: ResourceType::Service,
        resource_id: "test-microservice.service".to_string(),
        scope: LockScope::Exclusive,
        holder_agent: "agent-second".to_string(),
        holder_pid: None,
        ttl_seconds: 60,
        metadata: None,
    };
    let res2 = engine.try_acquire(&req2).expect("acquire 2");
    assert!(matches!(res2, LockResult::Granted { .. }), "过期后其他 Agent 必须能够获取该资源锁");
}

#[test]
fn test_renew_extends_ttl() {
    let storage = Storage::open_in_memory().expect("open storage");
    let engine = CoordinationEngine::new(storage.provider().clone());

    let req = LockRequest {
        resource_type: ResourceType::Custom,
        resource_id: "deploy-pipeline-step".to_string(),
        scope: LockScope::Exclusive,
        holder_agent: "ci-agent".to_string(),
        holder_pid: None,
        ttl_seconds: 30,
        metadata: None,
    };
    let res = engine.try_acquire(&req).expect("acquire");
    let lock_id = match res {
        LockResult::Granted { lock_id, expires_at, .. } => {
            assert!(!expires_at.is_empty());
            lock_id
        }
        _ => panic!("acquire should succeed"),
    };

    let ok = engine.renew(&lock_id, "ci-agent", 120).expect("renew");
    assert!(ok, "持有者续约必须成功");
}

#[test]
fn test_force_release_by_admin() {
    let storage = Storage::open_in_memory().expect("open storage");
    let engine = CoordinationEngine::new(storage.provider().clone());

    let req = LockRequest {
        resource_type: ResourceType::Directory,
        resource_id: "/etc/kubernetes/manifests/".to_string(),
        scope: LockScope::Exclusive,
        holder_agent: "troubled-agent".to_string(),
        holder_pid: None,
        ttl_seconds: 300,
        metadata: None,
    };
    let res = engine.try_acquire(&req).expect("acquire");
    let lock_id = match res {
        LockResult::Granted { lock_id, .. } => lock_id,
        _ => panic!("acquire should succeed"),
    };

    // 管理员执行强制解除
    let force_ok = engine.force_release(&lock_id).expect("force release");
    assert!(force_ok);

    // 确认已释放
    let check = engine.check_resource(&ResourceType::Directory, "/etc/kubernetes/manifests/").expect("check");
    assert!(check.is_none());
}

#[test]
fn test_gc_cleans_expired_only() {
    let storage = Storage::open_in_memory().expect("open storage");
    let engine = CoordinationEngine::new(storage.provider().clone());

    // 1. 插入一个过去时间已过期的锁
    let expired = CoordinationLock {
        lock_id: "lock-expired-1".to_string(),
        resource_type: "port".to_string(),
        resource_id: "7001".to_string(),
        scope: "exclusive".to_string(),
        holder_agent: "zombie-agent".to_string(),
        holder_pid: None,
        acquired_at: "2020-01-01T00:00:00Z".to_string(),
        expires_at: "2020-01-01T00:00:05Z".to_string(),
        metadata: None,
    };
    storage.insert_coordination_lock(&expired).expect("insert expired");

    // 2. 插入一个有效的活跃锁
    let active_req = LockRequest {
        resource_type: ResourceType::Port,
        resource_id: "7002".to_string(),
        scope: LockScope::Exclusive,
        holder_agent: "live-agent".to_string(),
        holder_pid: None,
        ttl_seconds: 300,
        metadata: None,
    };
    let _ = engine.try_acquire(&active_req).expect("acquire active");

    // 3. 执行 GC
    let cleaned = engine.gc_expired_locks().expect("gc");
    assert!(cleaned >= 1, "GC 应至少清理掉 1 个已过期的僵尸锁");

    // 4. 验证活跃锁依然存在
    let active_check = engine.check_resource(&ResourceType::Port, "7002").expect("check");
    assert!(active_check.is_some(), "活跃锁在 GC 后必须安全保留");
}

#[test]
fn test_pg_advisory_lock_cross_connection() {
    use agent_body::storage::PgStorageProvider;
    let Some(temp_db) = pg::TempPgDatabase::try_create() else {
        return;
    };
    let p1 = PgStorageProvider::connect(&temp_db.pg_url).expect("connect p1");
    let p2 = PgStorageProvider::connect(&temp_db.pg_url).expect("connect p2");

    let lock_key: i64 = 0x1234_5678_9ABC;

    // 连接 1 获取 advisory lock
    let g1 = p1.try_advisory_lock(lock_key).expect("p1 lock");
    assert!(g1, "连接 1 应成功获取 Advisory Lock");

    // 连接 2 竞争同一 lock_key，应返回 false (互斥)
    let g2 = p2.try_advisory_lock(lock_key).expect("p2 lock");
    assert!(!g2, "连接 2 竞争同一 Advisory Lock 应被拒绝");

    // 连接 1 释放 lock
    let u1 = p1.advisory_unlock(lock_key).expect("p1 unlock");
    assert!(u1, "连接 1 应成功解锁");

    // 连接 2 重新尝试获取，应成功
    let g2_retry = p2.try_advisory_lock(lock_key).expect("p2 retry");
    assert!(g2_retry, "连接 1 释放后，连接 2 应能够获取该锁");

    // 连接 2 解锁清理
    let _ = p2.advisory_unlock(lock_key);
}

#[test]
fn test_cross_connection_exclusive_lock_is_atomic() {
    use agent_body::storage::{SqliteStorageProvider, StorageProvider};

    let tmp = tempfile::tempdir().expect("tempdir");
    let db_path = tmp.path().join("cross_process_locks.db");
    let p1: Arc<dyn StorageProvider> = Arc::new(
        SqliteStorageProvider::open(&db_path).expect("open first sqlite connection"),
    );
    let p2: Arc<dyn StorageProvider> = Arc::new(
        SqliteStorageProvider::open(&db_path).expect("open second sqlite connection"),
    );
    let barrier = Arc::new(Barrier::new(3));
    let (tx, rx) = mpsc::channel();
    let rounds = 40usize;

    for (idx, provider) in [(1usize, p1), (2usize, p2)] {
        let barrier = Arc::clone(&barrier);
        let tx = tx.clone();
        thread::spawn(move || {
            let engine = CoordinationEngine::new(provider);
            for round in 0..rounds {
                barrier.wait();
                let req = LockRequest {
                    resource_type: ResourceType::Port,
                    resource_id: format!("18000{}", round),
                    scope: LockScope::Exclusive,
                    holder_agent: format!("agent-{}", idx),
                    holder_pid: None,
                    ttl_seconds: 60,
                    metadata: None,
                };
                let granted = matches!(engine.try_acquire(&req).expect("acquire"), LockResult::Granted { .. });
                tx.send((round, granted)).expect("send result");
            }
        });
    }

    let mut granted_per_round = vec![0usize; rounds];
    for (round, granted_count) in granted_per_round.iter_mut().enumerate() {
        barrier.wait();
        for _ in 0..2 {
            let (result_round, granted) = rx.recv_timeout(std::time::Duration::from_secs(5)).expect("receive result");
            assert_eq!(result_round, round);
            if granted {
                *granted_count += 1;
            }
        }
    }

    assert!(
        granted_per_round.iter().all(|count| *count == 1),
        "每个资源必须恰好一个跨连接持锁者: {:?}",
        granted_per_round
    );
}

#[test]
fn test_path_traversal_and_symlink_locks_conflict() {
    let dir = tempfile::tempdir().expect("创建临时目录");
    let storage = Storage::open_in_memory().expect("打开内存存储");
    let engine = CoordinationEngine::new(storage.provider().clone());

    let real_dir = dir.path().join("real");
    let sub_dir = real_dir.join("sub");
    std::fs::create_dir_all(&sub_dir).expect("创建子目录");
    let real_file = real_dir.join("file.rs");
    std::fs::write(&real_file, b"// test").expect("写入测试文件");

    let r1 = engine
        .try_acquire(&LockRequest {
            resource_type: ResourceType::File,
            resource_id: real_file.to_string_lossy().to_string(),
            scope: LockScope::Exclusive,
            holder_agent: "agent-a".to_string(),
            holder_pid: Some(std::process::id()),
            ttl_seconds: 60,
            metadata: None,
        })
        .expect("agent-a 加锁");
    assert!(matches!(r1, LockResult::Granted { .. }));

    // 路径穿越 sub/../file.rs 应被识别为同一真实文件并拒绝
    let traversal_path = sub_dir.join("..").join("file.rs");
    let r2 = engine
        .try_acquire(&LockRequest {
            resource_type: ResourceType::File,
            resource_id: traversal_path.to_string_lossy().to_string(),
            scope: LockScope::Exclusive,
            holder_agent: "agent-b".to_string(),
            holder_pid: Some(std::process::id()),
            ttl_seconds: 60,
            metadata: None,
        })
        .expect("路径穿越加锁检查");
    assert!(
        matches!(r2, LockResult::Denied { .. }),
        "路径穿越访问应与真实路径冲突: {:?}",
        r2
    );

    #[cfg(unix)]
    {
        let link_dir = dir.path().join("link");
        std::os::unix::fs::symlink(&real_dir, &link_dir).expect("创建 symlink");
        let symlink_file = link_dir.join("file.rs");
        let r3 = engine
            .try_acquire(&LockRequest {
                resource_type: ResourceType::File,
                resource_id: symlink_file.to_string_lossy().to_string(),
                scope: LockScope::Exclusive,
                holder_agent: "agent-c".to_string(),
                holder_pid: Some(std::process::id()),
                ttl_seconds: 60,
                metadata: None,
            })
            .expect("symlink 加锁检查");
        assert!(
            matches!(r3, LockResult::Denied { .. }),
            "symlink 路径应解析到真实文件并发生锁冲突: {:?}",
            r3
        );
    }
}

#[test]
fn test_fencing_tokens_are_strictly_monotonic_across_renew_and_restart() {
    let dir = tempfile::tempdir().expect("创建临时目录");
    let db_path = dir.path().join("fencing.db");

    let (lock_id, t1, t2, t3);
    {
        let storage = Storage::open(&db_path).expect("打开文件数据库");
        let engine = CoordinationEngine::new(storage.provider().clone());

        let g1 = engine
            .try_acquire(&LockRequest {
                resource_type: ResourceType::File,
                resource_id: "src/fencing_target.rs".to_string(),
                scope: LockScope::Exclusive,
                holder_agent: "agent-fencer".to_string(),
                holder_pid: Some(std::process::id()),
                ttl_seconds: 60,
                metadata: None,
            })
            .expect("首次加锁");
        match g1 {
            LockResult::Granted {
                lock_id: id,
                fencing_token,
                ..
            } => {
                lock_id = id;
                t1 = fencing_token;
            }
            other => panic!("首次加锁应成功: {:?}", other),
        }
        assert!(t1 >= 1, "fencing_token 应 >= 1, got {}", t1);

        let info1 = engine
            .check_resource(&ResourceType::File, "src/fencing_target.rs")
            .expect("查询锁")
            .expect("锁应存在");
        assert_eq!(info1.fencing_token, t1);

        assert!(engine
            .renew(&lock_id, "agent-fencer", 120)
            .expect("续期锁"));
        let info2 = engine
            .check_resource(&ResourceType::File, "src/fencing_target.rs")
            .expect("续期后查询锁")
            .expect("锁应存在");
        t2 = info2.fencing_token;
        assert!(t2 > t1, "续期后 fencing_token 应严格递增: {} -> {}", t1, t2);

        // 同持有者重入续期也应分配更大 fencing_token
        let g3 = engine
            .try_acquire(&LockRequest {
                resource_type: ResourceType::File,
                resource_id: "src/fencing_target.rs".to_string(),
                scope: LockScope::Exclusive,
                holder_agent: "agent-fencer".to_string(),
                holder_pid: Some(std::process::id()),
                ttl_seconds: 60,
                metadata: None,
            })
            .expect("重入加锁");
        match g3 {
            LockResult::Granted { fencing_token, .. } => t3 = fencing_token,
            other => panic!("同持有者重入应成功: {:?}", other),
        }
        assert!(t3 > t2, "重入后 fencing_token 应严格递增: {} -> {}", t2, t3);

        assert!(engine
            .release(&lock_id, "agent-fencer")
            .expect("释放锁"));
    }

    // 模拟进程重启后重开 Storage 与 CoordinationEngine
    let storage2 = Storage::open(&db_path).expect("重开文件数据库");
    let engine2 = CoordinationEngine::new(storage2.provider().clone());
    let g4 = engine2
        .try_acquire(&LockRequest {
            resource_type: ResourceType::File,
            resource_id: "src/fencing_target.rs".to_string(),
            scope: LockScope::Exclusive,
            holder_agent: "agent-fencer-2".to_string(),
            holder_pid: Some(std::process::id()),
            ttl_seconds: 60,
            metadata: None,
        })
        .expect("重启后加锁");
    let t4 = match g4 {
        LockResult::Granted { fencing_token, .. } => fencing_token,
        other => panic!("重启后加锁应成功: {:?}", other),
    };
    assert!(
        t4 > t3,
        "重启后新锁 fencing_token 必须大于释放前的最大值: {} -> {}",
        t3,
        t4
    );
}

#[test]
fn test_hierarchy_shared_vs_exclusive_matrix() {
    let storage = Storage::open_in_memory().expect("打开内存存储");
    let engine = CoordinationEngine::new(storage.provider().clone());

    // 1. agent-1 持有目录 Shared 锁 + agent-2 持有子文件 Shared 锁 -> 均应成功
    let s_dir = engine
        .try_acquire(&LockRequest {
            resource_type: ResourceType::Directory,
            resource_id: "/h/dir/".to_string(),
            scope: LockScope::Shared,
            holder_agent: "agent-1".to_string(),
            holder_pid: Some(std::process::id()),
            ttl_seconds: 60,
            metadata: None,
        })
        .expect("Shared 目录锁");
    let dir_lock_id = match s_dir {
        LockResult::Granted { lock_id, .. } => lock_id,
        other => panic!("Shared 目录锁应成功: {:?}", other),
    };

    let s_child = engine
        .try_acquire(&LockRequest {
            resource_type: ResourceType::File,
            resource_id: "/h/dir/a.rs".to_string(),
            scope: LockScope::Shared,
            holder_agent: "agent-2".to_string(),
            holder_pid: Some(std::process::id()),
            ttl_seconds: 60,
            metadata: None,
        })
        .expect("Shared 子文件锁");
    let child_lock_id = match s_child {
        LockResult::Granted { lock_id, .. } => lock_id,
        other => panic!("Shared 子文件锁应与目录 Shared 共存: {:?}", other),
    };

    // 2. agent-3 请求同目录子文件 Exclusive 锁 -> 应因父目录 Shared 锁被拒绝
    let e_child = engine
        .try_acquire(&LockRequest {
            resource_type: ResourceType::File,
            resource_id: "/h/dir/b.rs".to_string(),
            scope: LockScope::Exclusive,
            holder_agent: "agent-3".to_string(),
            holder_pid: Some(std::process::id()),
            ttl_seconds: 60,
            metadata: None,
        })
        .expect("Exclusive 子文件检查");
    assert!(
        matches!(e_child, LockResult::Denied { .. }),
        "存在父目录 Shared 锁时应拒绝子文件 Exclusive 锁: {:?}",
        e_child
    );

    // 3. 释放两个 Shared 锁后，agent-3 获取深层子文件 Exclusive 锁 -> 成功
    assert!(engine.release(&dir_lock_id, "agent-1").expect("释放目录 Shared"));
    assert!(engine.release(&child_lock_id, "agent-2").expect("释放子文件 Shared"));

    let e_deep = engine
        .try_acquire(&LockRequest {
            resource_type: ResourceType::File,
            resource_id: "/h/dir/sub/c.rs".to_string(),
            scope: LockScope::Exclusive,
            holder_agent: "agent-3".to_string(),
            holder_pid: Some(std::process::id()),
            ttl_seconds: 60,
            metadata: None,
        })
        .expect("Exclusive 深层子文件锁");
    assert!(
        matches!(e_deep, LockResult::Granted { .. }),
        "释放 Shared 后 Exclusive 子文件锁应成功: {:?}",
        e_deep
    );

    // 4. 此时 agent-4 请求父目录 Shared 锁 -> 应因存在子文件 Exclusive 锁而被拒绝
    let s_parent_blocked = engine
        .try_acquire(&LockRequest {
            resource_type: ResourceType::Directory,
            resource_id: "/h/dir/".to_string(),
            scope: LockScope::Shared,
            holder_agent: "agent-4".to_string(),
            holder_pid: Some(std::process::id()),
            ttl_seconds: 60,
            metadata: None,
        })
        .expect("父目录 Shared 检查");
    assert!(
        matches!(s_parent_blocked, LockResult::Denied { .. }),
        "存在子文件 Exclusive 锁时应拒绝父目录 Shared 锁: {:?}",
        s_parent_blocked
    );
}

