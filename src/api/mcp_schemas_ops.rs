use serde_json::Value;

/// 返回工具 #23~43 的 MCP JSON Schema 定义（从 mcp_schemas.rs 拆分，保持单文件高可读性）
pub(crate) fn ops_tool_schemas() -> Vec<Value> {
    let mut schemas = vec![
            serde_json::json!({
                "name": "body_fact_query",
                "description": "宿主机客观事实图谱只读查询（零幻觉真相底座）。查询：1. 机器已装CLI工具与能力推荐(如'有没有处理PDF的东西'、'如何转视频雪碧图')；2. 端口被谁占用与排障(如'8080')；3. 修改某配置会影响哪些systemd服务或cron调度；4. 本地已克隆哪些开源源码(CodeGraph状态)与权威资料清单等。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": {
                            "type": "string",
                            "description": "自然语言意图或关键词（例如 '处理 PDF 提取文字', '8080', '~/.agent-body/config.toml', '权威网站'）"
                        },
                        "fact_type": {
                            "type": "string",
                            "enum": ["auto", "capability", "port", "automation", "impact", "repo", "doc", "graph", "all"],
                            "default": "auto",
                            "description": "事实类别过滤，留空或 auto 为智能识别"
                        },
                        "cypher": {
                            "type": "string",
                            "description": "可选只读 openCypher 查询语句（启用 knowledge_graph.relate_enabled 时在嵌入式 Relate 图库上执行）"
                        },
                        "budget_tokens": {
                            "type": "integer",
                            "default": 1500,
                            "description": "返回文本 Token 预算上限"
                        }
                    },
                    "required": ["query"]
                }
            }),
            serde_json::json!({
                "name": "body_hook_pre",
                "description": "Agent 工作流前置检查与 Token 守卫钩子。排查端口冲突、系统服务依赖、协作锁与破坏性命令风险，同时对 read_file/run_command/grep_search 执行噪音目录/锁文件/单行压缩文件拦截及大文件切片/搜索截断 overwrite 优化。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "tool_name": {
                            "type": "string",
                            "description": "即将调用的工具名称（如 run_command, read_file, write_file, bind_port, edit_file 等）"
                        },
                        "args": {
                            "type": "object",
                            "description": "工具入参对象（如包含 port, path/Path, command/CommandLine, StartLine/EndLine 等参数键值）"
                        },
                        "holder_agent": {
                            "type": "string",
                            "description": "可选：调用方 Agent 标识（用于协作锁归属判定，未传时默认回落为 default）"
                        },
                        "session_id": {
                            "type": "string",
                            "description": "可选：当前会话 ID（用于 AOPCC 并发路由与审计追踪）"
                        }
                    },
                    "required": ["tool_name", "args"]
                }
            }),
            serde_json::json!({
                "name": "body_hook_post",
                "description": "Agent 工作流后置通知与 AOPCC 碰壁秒级自愈钩子。成功时记录事实变更并增量更新拓扑；当 success=false 且传入 error_output 时，在 <2ms 内反查宿主机真实端口/工具/服务状态并注入自愈处方。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "tool_name": {
                            "type": "string",
                            "description": "刚刚执行完成的工具名称（如 write_file, run_command 等）"
                        },
                        "args": {
                            "type": "object",
                            "description": "工具入参对象"
                        },
                        "success": {
                            "type": "boolean",
                            "default": true,
                            "description": "该工具执行是否成功"
                        },
                        "error_output": {
                            "type": "string",
                            "description": "可选失败报错输出（如 Connection refused / command not found / Address already in use）"
                        }
                    },
                    "required": ["tool_name", "args"]
                }
            }),
            serde_json::json!({
                "name": "body_hook_generate",
                "description": "Agent 客户端 Hook 与 Token 优化套件自动生成器。为 Antigravity (agy，含 body_bridge.py + token_optimizer.py + .ripgreprc)、Cursor、Claude Code (含 .claude/settings.local.json)、Codex (AGENTS.md)、Hermes 或 Git 生成自动化 Pre/Post Hook 集成配置（规约 #13 MCP 与 CLI 1:1 映射）。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "client": {
                            "type": "string",
                            "description": "目标客户端类型 (可选: agy, cursor, claude, codex, hermes, git)"
                        },
                        "out_dir": {
                            "type": "string",
                            "description": "可选写入的目标基准目录。若不填则默认仅返回生成内容"
                        },
                        "dry_run": {
                            "type": "boolean",
                            "default": false,
                            "description": "是否仅预览生成内容而不真正写入磁盘"
                        },
                        "force": {
                            "type": "boolean",
                            "default": false,
                            "description": "覆盖已有非托管客户端文件前先备份（默认仅非破坏式合并并跳过冲突脚本）"
                        }
                    },
                    "required": ["client"]
                }
            }),
            serde_json::json!({
                "name": "body_analytics_heatmap",
                "description": "基于 DuckDB 高性能列存分析引擎，按目录与时间分桶统计近期的变更热力图分布。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "days": {
                            "type": "integer",
                            "default": 30,
                            "description": "回溯天数"
                        }
                    }
                }
            }),
            serde_json::json!({
                "name": "body_analytics_trend",
                "description": "基于 DuckDB 分析引擎的资产增长与记忆演变趋势统计。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "metric": {
                            "type": "string",
                            "enum": ["assets", "memories", "changes"],
                            "default": "assets",
                            "description": "分析指标类型"
                        },
                        "days": {
                            "type": "integer",
                            "default": 30,
                            "description": "分析时间跨度（天数）"
                        }
                    }
                }
            }),
            serde_json::json!({
                "name": "body_analytics_export",
                "description": "基于 DuckDB 原生列式引擎将指定的 Agent 本体数据表秒级导出为 Parquet 或 CSV 格式；若离线环境 Parquet 扩展不可用，将自动降级为 `.csv` 文件并在返回 JSON 中标注 `format`、`output_path` 与 `fallback_warning`。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "table": {
                            "type": "string",
                            "enum": ["assets", "changes", "memories", "fact_nodes", "fact_edges", "links", "active_processes", "audit_events", "effectiveness_ledger", "body_checkpoints"],
                            "description": "待导出的数据表名称"
                        },
                        "output_path": {
                            "type": "string",
                            "description": "可选输出的目标绝对路径（`.parquet` 或 `.csv`，需位于受信任临时目录下，如 '/tmp/assets.parquet'；省略时默认写入受控临时目录）"
                        }
                    },
                    "required": ["table"]
                }
            }),
            serde_json::json!({
                "name": "body_lock_acquire",
                "description": "多 Agent 协作锁：原子申请资源锁（端口/目录/服务/文件/自定义），彻底杜绝端口冲突与文件覆盖竞态。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "resource_type": {
                            "type": "string",
                            "enum": ["port", "directory", "service", "file", "custom"],
                            "description": "资源类别"
                        },
                        "resource_id": {
                            "type": "string",
                            "description": "资源标识（例如 '8080'、'/etc/nginx/conf.d/'、'nginx.service'）"
                        },
                        "scope": {
                            "type": "string",
                            "enum": ["exclusive", "shared"],
                            "default": "exclusive",
                            "description": "锁范围：exclusive（排他独占，默认）或 shared（共享只读）"
                        },
                        "holder_agent": {
                            "type": "string",
                            "description": "持有者 Agent 标识（默认为当前 Agent）"
                        },
                        "holder_pid": {
                            "type": "integer",
                            "description": "持有者进程 PID（可选）"
                        },
                        "ttl_seconds": {
                            "type": "integer",
                            "default": 300,
                            "description": "锁 TTL 有效期（秒，默认 300s，最大 3600s）"
                        },
                        "metadata": {
                            "type": "object",
                            "description": "锁附加元数据（例如任务目的、关联项目）"
                        },
                        "session_id": {
                            "type": "string",
                            "description": "可选会话标识（用于同会话重入与归属校验）"
                        }
                    },
                    "required": ["resource_type", "resource_id"]
                }
            }),
            serde_json::json!({
                "name": "body_lock_release",
                "description": "多 Agent 协作锁：主动释放已持有的资源锁（支持按 lock_id 或 resource_type + resource_id 二选一匹配，可选 force 强制释放）。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "lock_id": {
                            "type": "string",
                            "description": "申请锁时返回的 lock_id UUID（与 resource_type + resource_id 二选一）"
                        },
                        "resource_type": {
                            "type": "string",
                            "enum": ["port", "directory", "service", "file", "custom"],
                            "description": "按资源类型匹配释放（未传 lock_id 时必填）"
                        },
                        "resource_id": {
                            "type": "string",
                            "description": "按资源标识匹配释放（未传 lock_id 时必填）"
                        },
                        "holder_agent": {
                            "type": "string",
                            "description": "持有者 Agent 标识（用于防越权释放，默认为当前 Agent）"
                        },
                        "agent_id": {
                            "type": "string",
                            "description": "持有者 Agent 标识别名（兼容 Web UI agent_id 字段）"
                        },
                        "force": {
                            "type": "boolean",
                            "default": false,
                            "description": "是否强制释放（管理员运维免持有者校验）"
                        },
                        "fencing_token": {
                            "type": "integer",
                            "minimum": 1,
                            "description": "可选单调 fencing_token；非强制释放时若提供则必须与当前活动锁一致"
                        },
                        "session_id": {
                            "type": "string",
                            "description": "可选会话标识（用于同会话归属校验）"
                        }
                    }
                }
            }),
            serde_json::json!({
                "name": "body_lock_list",
                "description": "多 Agent 协作锁：查看宿主机当前所有生效中的活跃资源锁（谁持有、何资源、何时到期）。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "resource_type": {
                            "type": "string",
                            "enum": ["port", "directory", "service", "file", "custom"],
                            "description": "可选按资源类型过滤"
                        }
                    }
                }
            }),
            serde_json::json!({
                "name": "body_mcp_catalog",
                "description": "管理与路由宿主机客户端（Hermes/AGY/Claude/Cursor）已配置的 MCP Server 目录，支持扫描脱敏入库、列清单与按意图检索，防止上下文膨胀。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "action": { "type": "string", "enum": ["scan", "list", "route", "search"], "default": "route" },
                        "query": { "type": "string", "description": "意图或关键词" },
                        "limit": { "type": "integer", "default": 5 }
                    }
                }
            }),
            serde_json::json!({
                "name": "body_skill_route",
                "description": "按任务意图与 Token 预算对宿主机百级 SKILL 目录进行渐进式按需路由，只返回最匹配的 Top-K SKILL 路径与摘要，避免全量注入打爆 Context。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "action": { "type": "string", "enum": ["scan", "list", "route", "search"], "default": "route" },
                        "intent": { "type": "string", "description": "任务意图或关键词" },
                        "budget_tokens": { "type": "integer", "default": 600 },
                        "max_skills": { "type": "integer", "default": 3 }
                    }
                }
            }),
            serde_json::json!({
                "name": "body_service_contact",
                "description": "管理宿主机外部可用服务通讯录（Endpoint、能力标签、鉴权环境变量名引用、调用示例与轻量探活），绝不存储明文密钥。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "action": { "type": "string", "enum": ["register", "list", "query", "check", "bootstrap"], "default": "list" },
                        "service_name": { "type": "string" },
                        "category": { "type": "string" },
                        "endpoint": { "type": "string" },
                        "protocol": { "type": "string", "default": "https" },
                        "capabilities": { "type": "string" },
                        "auth_type": { "type": "string", "default": "none" },
                        "auth_env_var": { "type": "string" },
                        "health_endpoint": { "type": "string" },
                        "usage_example": { "type": "string" },
                        "query": { "type": "string" }
                    }
                }
            }),
            serde_json::json!({
                "name": "body_lock_wait",
                "description": "多 Agent 协作锁排队等待与唤醒获取（Phase 17）：若资源正被占用则入队等待释放通知，并在入队前自动执行 WFG 死锁环路检测，避免循环死等。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "resource_type": { "type": "string", "enum": ["port", "directory", "service", "file", "custom"] },
                        "resource_id": { "type": "string" },
                        "scope": { "type": "string", "enum": ["exclusive", "shared"], "default": "exclusive" },
                        "holder_agent": { "type": "string", "default": "current-agent" },
                        "ttl_seconds": { "type": "integer", "default": 300 },
                        "wait_timeout_ms": { "type": "integer", "default": 5000 },
                        "priority": { "type": "integer", "default": 100 }
                    },
                    "required": ["resource_type", "resource_id"]
                }
            }),
            serde_json::json!({
                "name": "body_lock_deadlock_check",
                "description": "多 Agent 协作锁 Wait-For Graph (WFG) 死锁环路诊断：实时检测活跃锁与等待队列间是否存在循环依赖（含目录祖先后代传递），给出退让建议。",
                "inputSchema": {
                    "type": "object",
                    "properties": {}
                }
            }),
            serde_json::json!({
                "name": "body_mesh_query",
                "description": "轻量多机联邦 Peer Mesh Wire Protocol v1.0（Phase 18 -> Phase 41）：支持 ping/facts/locks/port/acquire/local、跨机图谱联邦探查(graph)、HMAC签名双向脱敏结构化对话(dialogue_*)与 <=10MB 沙盒文件投递(transfer_*)。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "action": { "type": "string", "enum": ["peers", "ping", "facts", "locks", "port", "acquire", "local", "graph", "dialogue_send", "dialogue_inbox", "dialogue_ack", "transfer_send", "transfer_inbox", "transfer_accept", "transfer_reject"], "default": "ping" },
                        "port": { "type": "integer", "description": "action=port 时要查询的端口" },
                        "peer": { "type": "string", "description": "目标对等节点基地址" },
                        "query": { "type": "string", "description": "action=graph 时的图谱实体查询词" },
                        "hops": { "type": "integer", "default": 2, "description": "action=graph 时的最大跳数" },
                        "thread_id": { "type": "string", "description": "对话线程 ID" },
                        "intent": { "type": "string", "enum": ["ASK_CONTEXT", "HANDOFF_TASK", "SHARE_MEMORY", "REPLY"], "default": "ASK_CONTEXT" },
                        "content": { "type": "string", "description": "对话文本内容" },
                        "to_agent": { "type": "string", "default": "" },
                        "dialogue_id": { "type": "string", "description": "action=dialogue_ack 时的对话 ID" },
                        "file_path": { "type": "string", "description": "action=transfer_send 时的本地文件路径" },
                        "transfer_id": { "type": "string", "description": "action=transfer_accept/reject 时的传输 ID" },
                        "dest_dir": { "type": "string", "description": "action=transfer_accept 时的落盘目标目录" },
                        "resource_type": { "type": "string", "enum": ["port", "directory", "service", "file", "custom"] },
                        "resource_id": { "type": "string" },
                        "scope": { "type": "string", "enum": ["exclusive", "shared"], "default": "exclusive" },
                        "holder_agent": { "type": "string", "default": "current-agent" },
                        "ttl_seconds": { "type": "integer", "default": 300 }
                    }
                }
            }),
            serde_json::json!({
                "name": "body_demo_scenario",
                "description": "Web 路演与黑屏同源场景演示引擎（Phase 22）：列出或实跑 7 大黄金路演剧目（防扫爆/Pre-Hook防撞/爆炸半径/WFG死锁/Context防爆/完工简报/跨大脑接力），核算商业价值 ROI，检查黑白屏同步矩阵，或一键重置 demo:* 沙盒。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "action": { "type": "string", "enum": ["list", "run", "roi", "parity", "reset"], "default": "list" },
                        "scenario_id": { "type": "string", "description": "剧目 ID (scene-1 ~ scene-8，action=run 时必填)" }
                    }
                }
            }),
            serde_json::json!({
                "name": "body_benchmark",
                "description": "实证 Benchmark 对照评测与生产效能存证账本引擎（v4.1）：运行 A/B 对照负载(W1~W22)、内核微基准(M1~M6)、数据质量与遥测/睡眠整理/快权重门禁(DQ1~DQ12)、热门竞品横向对标(COMP-C1~C4)或审计生产效能账本(PR-01~PR-16)。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "action": { "type": "string", "enum": ["workloads", "run", "report", "ledger", "compare", "export", "reset", "competitors"], "default": "report" },
                        "suite": { "type": "string", "default": "full", "description": "full | macro | micro | dq | competitors | W1~W22 | COMP-C1~C4" },
                        "track": { "type": "string", "default": "all", "description": "竞品对标赛道: all | C1 | C2 | C3 | C4" },
                        "save": { "type": "boolean", "default": true },
                        "run_id": { "type": "string" },
                        "run_a": { "type": "string" },
                        "run_b": { "type": "string" },
                        "window": { "type": "string", "enum": ["24h", "7d", "30d", "all"], "default": "7d" },
                        "tool_filter": { "type": "string" },
                        "format": { "type": "string", "enum": ["json", "markdown", "csv"], "default": "json" },
                        "limit": { "type": "integer", "default": 20 }
                    }
                }
            }),
            serde_json::json!({
                "name": "body_feedback",
                "description": "实际使用反馈总账 (user_feedback.md) 双向查阅、结构化追加、已验证反馈沉淀记忆，以及 Phase 38~39 信息新鲜度对账 (reconcile) 与五点执行回路对比探针 (probes)",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "action": { "type": "string", "enum": ["list", "add", "sync", "reconcile", "probes"], "default": "list" },
                        "category": { "type": "string", "enum": ["PRO", "CON", "BENCH", "REQ"], "default": "CON" },
                        "priority": { "type": "string", "enum": ["P0", "P1", "P2"], "default": "P1" },
                        "title": { "type": "string" },
                        "evidence": { "type": "string" },
                        "target": { "type": "string" },
                        "auto_heal": { "type": "boolean", "default": true, "description": "action=probes 时是否自动执行 FreshnessReconciler 自愈" },
                        "auto_feedback": { "type": "boolean", "default": false, "description": "action=probes 时是否将越阈值异常自动去重写入 user_feedback.md" }
                    }
                }
            }),
            serde_json::json!({
                "name": "body_audit_query",
                "description": "双域全链路行为审计、因果链路回溯、DuckDB OLAP 聚合导出与审计驱动自进化引擎（Phase 43）：覆盖 IN_AGENT（Brief/Hook/MCP/CLI/Web/Mesh）与 OUT_OF_AGENT（Daemon巡检/Watcher 60s折叠/HostGC/LinkRepair/Reconcile/RuleLearn）全行为有据可查。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "action": { "type": "string", "enum": ["query", "summary", "trace", "evolve", "export"], "default": "query" },
                        "domain": { "type": "string", "enum": ["IN_AGENT", "OUT_OF_AGENT"], "description": "审计域过滤" },
                        "actor_kind": { "type": "string" },
                        "category": { "type": "string" },
                        "filter_action": { "type": "string", "description": "action=query 时按审计动作名过滤" },
                        "outcome": { "type": "string", "enum": ["intent", "success", "warn", "blocked", "failed", "recovered", "dry_run"] },
                        "trace_id": { "type": "string", "description": "action=trace 时指定因果链路 trace_id" },
                        "session_id": { "type": "string" },
                        "target_contains": { "type": "string" },
                        "window": { "type": "string", "enum": ["24h", "7d", "30d", "all"], "default": "7d" },
                        "days": { "type": "integer", "default": 7, "description": "审计汇总窗口天数" },
                        "limit": { "type": "integer", "default": 30 },
                        "auto_feedback": { "type": "boolean", "default": false, "description": "action=evolve 时是否将高频摩擦热点自动沉淀至 user_feedback.md" },
                        "output_path": { "type": "string", "description": "action=export 时输出路径（仅允许受信任临时目录，如 [workspace].temp_dir 或 /tmp/）" }
                    }
                }
            }),
        serde_json::json!({
                "name": "body_state",
                "description": "Agent 本体中枢：manifest/vitals/envelope/接力/自愈/peers/runtime_mode/A-B/metrics/记忆隔离与可信度/审计待办/性能体检调优。",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "action": {
                            "type": "string",
                            "enum": crate::api::mcp_schemas::ALL_BODY_STATE_ACTIONS,
                            "default": "manifest",
                            "description": "操作类型"
                        },
                        "format": { "type": "string", "enum": ["prometheus", "json"], "default": "prometheus" },
                        "mode": { "type": "string", "enum": ["body_only", "bypass", "shadow_ab"] },
                        "shadow_primary": { "type": "string", "enum": ["live", "body"] },
                        "mcp_profile": { "type": "string", "enum": ["core", "minimal", "dev", "ops", "full"] },
                        "query": { "type": "string" },
                        "path": { "type": "string", "description": "资产文件路径（如 asset_segments）" },
                        "scope_path": { "type": "string" },
                        "hybrid": { "type": "boolean", "default": true },
                        "use_fuzzy_index": { "type": "boolean", "default": true },
                        "window": { "type": "string", "enum": ["24h", "7d", "30d", "all"], "default": "7d" },
                        "from_brain": { "type": "string" },
                        "session_id": { "type": "string" },
                        "goal_summary": { "type": "string" },
                        "active_files": { "type": "array", "items": { "type": "string" } },
                        "verified_facts": { "type": "array", "items": { "type": "string" } },
                        "open_blockers": { "type": "array", "items": { "type": "string" } },
                        "next_step_hint": { "type": "string" },
                        "checkpoint_id": { "type": "string" },
                        "workspace_root": { "type": "string" },
                        "lock_action": { "type": "string", "enum": ["list", "check", "acquire", "renew", "release"] },
                        "resource_type": { "type": "string" },
                        "resource_id": { "type": "string" },
                        "holder_agent": { "type": "string", "description": "持有锁的 Agent ID" },
                        "scope": { "type": "string", "description": "锁作用域（如 exclusive / shared）" },
                        "holder_pid": { "type": "integer", "description": "持有锁的进程 PID（可选）" },
                        "ttl_seconds": { "type": "integer" },
                        "lock_id": { "type": "string" },
                        "metadata": { "type": "object", "description": "锁附加元数据" },
                        "fencing_token": { "type": "integer", "minimum": 1, "description": "可选单调 fencing_token" },
                        "force": { "type": "boolean" },
                        "base_model_id": { "type": "string" },
                        "fast_weight_snapshot_id": { "type": "string" },
                        "check_action": { "type": "string", "description": "待审批动作名（approval_request/change_window_status）" },
                        "target": { "type": "string", "description": "目标对象（approval_request 在传 check_action 时为目标路径/资源）" },
                        "memory_id": { "type": "string", "description": "记忆 ID" },
                        "reason": { "type": "string", "description": "操作原因（如 memory_demote 降级理由）" },
                        "hard": { "type": "boolean", "default": false, "description": "是否硬熔断（memory_demote 直接置为 outdated）" },
                        "trust_level": { "type": "string", "enum": ["low", "medium", "high"] },
                        "contradiction_refs": { "type": "array", "items": { "type": "string" }, "description": "矛盾引用；空数组解除" },
                        "approval_token": { "type": "string", "description": "带外签发的一次性 L2 审批令牌（已废除 AI 自确认 confirm=true）" },
                        "dry_run": { "type": "boolean", "default": true },
                        "label": { "type": "string" },
                        "set_baseline": { "type": "boolean", "default": false },
                        "snap_a": { "type": "string" },
                        "snap_b": { "type": "string" },
                        "report_id": { "type": "string" },
                        "vs_baseline": { "type": "boolean", "default": true },
                        "target_kind": { "type": "string", "enum": ["auto", "snapshot", "report"], "default": "auto" },
                        "target_id": { "type": "string" },
                        "snapshot_id": { "type": "string", "description": "perf_delete 或 undo_rollback 目标 snapshot_id（target_id 别名）" },
                        "group_id": { "type": "string", "description": "undo_rollback 可选成组回滚 group_id" },
                        "task_id": { "type": "string", "description": "task_claim / task_release 目标 task_id" },
                        "agent_id": { "type": "string", "description": "task_claim / task_release 调用方 agent_id" },
                        "history": { "type": "integer", "description": "feature_scorecard 历史快照采样数（默认 10）" },
                        "fuzzy": { "type": "boolean", "description": "ab_compare 模糊对比模式开关" },
                        "ttl_secs": { "type": "integer", "default": 300 },
                        "window_secs": { "type": "integer", "default": 3600 },
                        "top_n": { "type": "integer", "default": 10 },
                        "buckets": { "type": "integer", "default": 8 },
                        "sort_by": { "type": "string", "enum": ["p95", "total", "calls", "errors"], "default": "p95" },
                        "skill_name": { "type": "string", "description": "SKILL 名称（用于 skill_vault_park/restore/wake/unstage）" },
                        "wake_mode": { "type": "string", "enum": ["inject", "stage"], "default": "inject", "description": "skill_wake 模式（inject 一次性注入 / stage TTL 软链）" },
                        "conv_id": { "type": "string", "description": "skill_wake(inject) 目标 conversationId" },
                        "target_dir": { "type": "string", "description": "skill_wake(stage) 目标原生目录（可选）" },
                        "vault_root": { "type": "string", "description": "可选显式指定冷库根目录" },
                        "artifact_kind": { "type": "string", "enum": ["skill", "mcp", "script", "verify_env"], "description": "多 Agent 资产类型" },
                        "artifact_id": { "type": "string", "description": "多 Agent 资产 ID（artifact_promote_canonical）" },
                        "name": { "type": "string", "description": "待新建资产名称（artifact_check_create）" },
                        "description": { "type": "string", "description": "待新建资产描述（artifact_check_create）" },
                        "content_sha256": { "type": "string", "description": "待新建资产内容 SHA-256（可选）" },
                        "listen_port": { "type": "integer", "description": "待新建实证环境监听端口（可选）" },
                        "location": { "type": "string", "description": "待新建资产目标路径（可选）" },
                        "include_superseded": { "type": "boolean", "default": false, "description": "碰撞检测是否包含已降标条目" },
                        "limit": { "type": "integer", "description": "返回条数上限（各 action 默认值不同：ab_compare=10, memory_quarantine/audit_pending_intents/sessions/dashboard=50, ab_report=200）" }
                    }
                }
            })

    ];
    if let Some(props) = schemas
        .iter_mut()
        .find(|s| s.get("name").and_then(|v| v.as_str()) == Some("body_state"))
        .and_then(|s| s.get_mut("inputSchema"))
        .and_then(|s| s.get_mut("properties"))
        .and_then(|p| p.as_object_mut())
    {
        props.insert("resource_kind".to_string(), serde_json::json!({ "type": "string", "enum": ["temp_file", "temp_clone", "verify_process", "docker_container", "reusable_env"], "description": "会话临时资源类型" }));
        props.insert("disposition".to_string(), serde_json::json!({ "type": "string", "enum": ["ephemeral", "reusable_env"], "description": "会话资源处置策略" }));
        props.insert("pid".to_string(), serde_json::json!({ "type": "integer", "description": "实证进程 PID（可选）" }));
        props.insert("port".to_string(), serde_json::json!({ "type": "integer", "description": "实证服务监听端口（可选）" }));
        props.insert("command".to_string(), serde_json::json!({ "type": "string", "description": "启动/克隆命令（写入前自动脱敏）" }));
        props.insert("container_id".to_string(), serde_json::json!({ "type": "string", "description": "Docker 容器 ID 或名称" }));
        props.insert("purpose".to_string(), serde_json::json!({ "type": "string", "description": "资源用途说明" }));
        props.insert("apply".to_string(), serde_json::json!({ "type": "boolean", "default": false, "description": "session_reclaim 是否实际执行清理（默认 false 仅预览，true 走 L2 审批）" }));
        props.insert("note_dir".to_string(), serde_json::json!({ "type": "string", "description": "可复用环境备忘笔记目录（可选覆盖）" }));
        props.insert("auto_heal".to_string(), serde_json::json!({ "type": "boolean", "default": false, "description": "ab_compare 检测到 H1/H2 时是否写穿自愈索引（默认 false 只读）" }));
        props.insert("receipt_id".to_string(), serde_json::json!({ "type": "string", "description": "work_receipt_verify 目标回执 ID" }));
        props.insert("ticket_ref".to_string(), serde_json::json!({ "type": "string", "description": "work_receipt_generate 可选工单号引用" }));
        props.insert("modified_files".to_string(), serde_json::json!({ "type": "array", "items": { "type": "string" }, "description": "work_receipt_generate 需计算 SHA-256 的变更文件路径" }));
        props.insert("request_id".to_string(), serde_json::json!({ "type": "string", "description": "approval_decide 目标审批请求 ID" }));
        props.insert("decision".to_string(), serde_json::json!({ "type": "string", "enum": ["approved", "rejected", "revoked"], "description": "approval_decide 裁决" }));
        props.insert("decided_by".to_string(), serde_json::json!({ "type": "string", "description": "approval_decide 裁决人" }));
        props.insert("requested_by".to_string(), serde_json::json!({ "type": "string", "description": "approval_request 申请人" }));
        props.insert("saga_id".to_string(), serde_json::json!({ "type": "string", "description": "saga_compensate 目标 Saga ID" }));
        props.insert("freeze_windows".to_string(), serde_json::json!({ "type": "array", "items": { "type": "string" }, "description": "change_window_status 可选冻结窗口列表" }));
        props.insert("payload_sha256".to_string(), serde_json::json!({ "type": "string", "description": "approval_request 载荷 SHA-256" }));
        props.insert("parent_contract_id".to_string(), serde_json::json!({ "type": "string", "description": "task_delegate 父契约 ID" }));
        props.insert("child_agent".to_string(), serde_json::json!({ "type": "string", "description": "task_delegate 子 Agent ID" }));
        props.insert("allowed_tools".to_string(), serde_json::json!({ "type": "array", "items": { "type": "string" }, "description": "task_delegate 允许工具" }));
        props.insert("allowed_paths".to_string(), serde_json::json!({ "type": "array", "items": { "type": "string" }, "description": "task_delegate 允许路径" }));
        props.insert("acceptance_criteria".to_string(), serde_json::json!({ "type": "string", "description": "task_delegate 验收标准" }));
        // 事实层面手工录入参数（fact_* actions）
        for (k, v) in [
            ("asset_path", serde_json::json!({ "type": "string", "description": "目标资产绝对或逻辑路径" })),
            ("asset_type", serde_json::json!({ "type": "string", "enum": ["directory", "project", "script", "document", "dataset", "config", "media", "other"] })),
            ("owner", serde_json::json!({ "type": "string", "description": "资产归属主体" })),
            ("security_level", serde_json::json!({ "type": "string", "enum": ["public", "internal", "confidential", "secret"] })),
            ("scan_tier", serde_json::json!({ "type": "string", "enum": ["deep", "shallow", "restricted"] })),
            ("status", serde_json::json!({ "type": "string", "enum": ["active", "archived", "missing"] })),
            ("usage", serde_json::json!({ "type": "string", "description": "资产用途与使用方式说明" })),
            ("tags", serde_json::json!({ "type": "array", "items": { "type": "string" }, "description": "标签/关键实体列表" })),
            ("desc_kv", serde_json::json!({ "type": "object", "description": "结构化描述键值" })),
            ("merge", serde_json::json!({ "type": "boolean", "default": true, "description": "是否合并既有字段" })),
            ("segment_id", serde_json::json!({ "type": "string", "description": "语义切片 ID" })),
            ("segment_index", serde_json::json!({ "type": "integer", "description": "语义切片序号（>=0）" })),
            ("segment_kind", serde_json::json!({ "type": "string", "description": "切片类型（如 image_text/media_tag/paragraph/symbol）" })),
            ("modality", serde_json::json!({ "type": "string", "enum": ["text", "code", "document", "image", "audio", "video", "table", "other"] })),
            ("title", serde_json::json!({ "type": "string", "description": "切片标题" })),
            ("locator", serde_json::json!({ "type": "string", "description": "切片定位（如 page:2 / 00:01:10-00:01:45）" })),
            ("summary", serde_json::json!({ "type": "string", "description": "语义摘要" })),
            ("content_text", serde_json::json!({ "type": "string", "description": "切片正文摘录" })),
            ("ensure_asset", serde_json::json!({ "type": "boolean", "default": true, "description": "父资产不存在时自动补建宿主记录避免孤儿切片" })),
            ("delete_all", serde_json::json!({ "type": "boolean", "default": false, "description": "删除该路径下全部切片" })),
            ("manual_only", serde_json::json!({ "type": "boolean", "default": false, "description": "仅筛选或删除手工录入条目" })),
            ("node_id", serde_json::json!({ "type": "string", "description": "事实图谱节点 ID" })),
            ("node_type", serde_json::json!({ "type": "string", "enum": ["project", "tool", "port", "service", "cron", "file", "authoritative_site", "section", "domain_term", "knowhow"] })),
            ("properties", serde_json::json!({ "type": "object", "description": "事实节点/边附加 JSON 属性" })),
            ("source_id", serde_json::json!({ "type": "string", "description": "事实边源节点 ID" })),
            ("target_id", serde_json::json!({ "type": "string", "description": "事实边目标节点 ID" })),
            ("relation", serde_json::json!({ "type": "string", "enum": ["depends_on", "listens_on", "scheduled_by", "reads", "writes", "part_of", "calls", "contains", "uses_tool", "runs_as", "documented_by", "semantically_related", "mentions", "co_occurs_with", "causes", "mitigates", "contrasts_with", "applies_when", "supersedes"] })),
            ("weight", serde_json::json!({ "type": "number", "description": "边权重 (0.0, 1.0]" })),
            ("confidence", serde_json::json!({ "type": "number", "description": "置信度 (0.0, 1.0]" })),
            ("evidence_tier", serde_json::json!({ "type": "string", "enum": ["L1_EXPLICIT", "L1_INTERVENTIONAL", "L2_STRUCTURAL", "L3_SEMANTIC", "L1_KNOWLEDGE", "L2_KNOWLEDGE_PMI", "L2_KNOWHOW"], "default": "L1_EXPLICIT" })),
            ("direction_kind", serde_json::json!({ "type": "string", "description": "边方向语义（缺省按 relation 推断，如 forward_dependency/reverse_schedule/derivation_flow/symmetric_affinity/structural_containment/concept_reference/statistical_association/claimed_causal_mechanism/interventional_causal）" })),
            ("outcome", serde_json::json!({ "type": "string", "enum": ["confirmed", "refuted", "interventional_verified"], "description": "fact_edge_feedback 证据结果（confirmed 支持 / refuted 非对称证伪 / interventional_verified 受控干预验证晋升 L1_INTERVENTIONAL）" })),
            ("evidence_weight", serde_json::json!({ "type": "number", "description": "fact_edge_feedback 证据权重，有限数值且范围 (0.0, 5.0]，默认 1.0" })),
            ("pre_state", serde_json::json!({ "type": "string", "description": "fact_edge_feedback 干预/验证前状态快照（落盘前脱敏）" })),
            ("intervention", serde_json::json!({ "type": "string", "description": "fact_edge_feedback 执行的干预动作描述（落盘前脱敏）" })),
            ("post_state", serde_json::json!({ "type": "string", "description": "fact_edge_feedback 干预/验证后状态快照（落盘前脱敏）" })),
            ("note", serde_json::json!({ "type": "string", "description": "fact_edge_feedback 可选备注说明（落盘前脱敏）" })),
            ("override_mode", serde_json::json!({ "type": "string", "enum": ["keep_existing", "replace_with_new"], "description": "记忆权威覆盖模式" })),
            ("winner_id", serde_json::json!({ "type": "string", "description": "keep_existing 模式下胜出的权威记忆 ID" })),
            ("retire_ids", serde_json::json!({ "type": "array", "items": { "type": "string" }, "description": "待覆盖淘汰的记忆 ID 列表" })),
            ("supersedes_ids", serde_json::json!({ "type": "array", "items": { "type": "string" }, "description": "replace_with_new 模式下被新记忆覆盖替代的记忆 ID 列表（retire_ids 同义）" })),
            ("content", serde_json::json!({ "type": "string", "description": "replace_with_new 模式下的新权威记忆正文" })),
            ("memory_type", serde_json::json!({ "type": "string", "enum": ["decision", "task", "experience", "preference", "fact", "note"], "description": "新权威记忆类型" })),
            ("evidence_refs", serde_json::json!({ "type": "array", "items": { "type": "string" }, "description": "覆盖仲裁依据的证据引用列表" })),
            ("expected_version", serde_json::json!({ "type": "integer", "minimum": 1, "description": "可选 CAS 期望版本号" })),
            ("expires_at", serde_json::json!({ "type": "string", "description": "可选过期时间（RFC3339）" })),
            ("client", serde_json::json!({ "type": "string", "description": "sovereign_ledger 可选大脑客户端过滤（antigravity/claude/codex/all）" })),
            ("latest", serde_json::json!({ "type": "integer", "description": "sovereign_ledger 采样会话上限（默认 9）" })),
            ("delta", serde_json::json!({ "type": "number", "description": "memory_boost / memory_downweight 权重调整步长" })),
            ("factor", serde_json::json!({ "type": "number", "description": "memory_downweight 软降权乘数因子（默认 0.65，范围 0.10~0.95）" })),
            ("pin", serde_json::json!({ "type": "boolean", "description": "memory_boost 是否置顶保护" })),
            ("tier", serde_json::json!({ "type": "string", "enum": ["golden", "healthy", "cooling", "low"], "description": "memory_quality 品质等级过滤" })),
            ("include_revisions", serde_json::json!({ "type": "boolean", "default": true, "description": "memory_detail 是否包含修订链历史" })),
            ("evict_threshold", serde_json::json!({ "type": "number", "default": 0.35, "description": "memory_govern 淘汰/归档品质阈值" })),
            ("decay_days", serde_json::json!({ "type": "number", "default": 30, "description": "memory_govern 冷置衰减触发天数" })),
            ("max_evict", serde_json::json!({ "type": "integer", "default": 20, "description": "memory_govern 单次最大归档/淘汰条数上限" })),
            ("employee_id", serde_json::json!({ "type": "string", "description": "数字员工 DEID 或 UID（emp_card/shift_dispatch/shift_complete）" })),
            ("shift_id", serde_json::json!({ "type": "string", "description": "数字员工值班班次 ID（可选引用）" })),
            ("driver_id", serde_json::json!({ "type": "string", "description": "外置 awaken_driver.v1 驱动 ID（awaken_run/awaken_settle）" })),
            ("impulse_id", serde_json::json!({ "type": "string", "description": "意识觉醒冲动 ID（awaken_run/awaken_settle）" })),
            ("expected_prediction", serde_json::json!({ "type": "string", "description": "可选主动推断可证伪谓词（zero_conflicts:<key>|memory_pair_unlinked:<a>:<b>|no_friction_recurrence:<target>|free_energy_below:<score>）" })),
            ("tokens_spent", serde_json::json!({ "type": "integer", "default": 0, "description": "本次唤醒实际消耗 Token（awaken_settle 账本记账）" })),
        ] {
            props.entry(k.to_string()).or_insert(v);
        }
    }
    schemas
}

/// 按需返回复杂 L1/L2 工具的 Anthropic 风格 `input_examples`（1~3 条典型入参示例）。
/// 不直接内联进 L0 `core10` 默认 schema，避免膨胀工具列表上下文税（保持 `< 12KB`）。
pub fn tool_input_examples(tool_name: &str) -> Option<Vec<Value>> {
    match tool_name {
        "body_handoff" => Some(vec![
            serde_json::json!({ "action": "locks", "lock_action": "list" }),
            serde_json::json!({
                "action": "handoff_save",
                "from_brain": "agy",
                "session_id": "sess-demo-01",
                "goal_summary": "Complete RFC 28 Phase 2 verification",
                "active_files": ["src/api/mcp_schemas_domains.rs"]
            }),
        ]),
        "body_governance" => Some(vec![
            serde_json::json!({ "action": "memory_quality", "limit": 10 }),
            serde_json::json!({ "action": "taint_status", "session_id": "sess-demo-01" }),
        ]),
        "body_fact_write" => Some(vec![
            serde_json::json!({ "action": "fact_nodes_list", "limit": 20 }),
            serde_json::json!({ "action": "fact_node_upsert", "node_type": "project", "label": "agent-body", "summary": "demo" }),
        ]),
        "body_ops_state" => Some(vec![
            serde_json::json!({ "action": "vitals" }),
            serde_json::json!({ "action": "manifest" }),
        ]),
        "body_state" => Some(vec![
            serde_json::json!({ "action": "vitals" }),
            serde_json::json!({ "action": "locks", "lock_action": "list" }),
            serde_json::json!({
                "action": "handoff_save",
                "from_brain": "agy",
                "session_id": "sess-demo-01",
                "goal_summary": "Complete M3 conformance verification",
                "active_files": ["tests/m3_conformance_kit.rs"]
            }),
        ]),
        "body_memory_add" => Some(vec![
            serde_json::json!({
                "type": "decision",
                "content": "Pin external plugin capabilities with SHA-256 digests and fail closed on mismatch.",
                "summary": "Fail-closed capability pinning policy"
            }),
            serde_json::json!({
                "type": "experience",
                "content": "On macOS, unset CPLUS_INCLUDE_PATH and pass SDK c++/v1 via CXXFLAGS when running cargo test.",
                "summary": "macOS cargo test CXXFLAGS fix"
            }),
        ]),
        "body_links_impact" => Some(vec![
            serde_json::json!({ "target": "config.example.toml", "max_depth": 2 }),
            serde_json::json!({ "target": "8080", "max_depth": 1 }),
        ]),
        "body_asset_register" => Some(vec![
            serde_json::json!({
                "path": "/path/to/workspace/agent-body",
                "type": "project",
                "description": "Host embodiment runtime workspace"
            }),
            serde_json::json!({
                "path": "/path/to/workspace/agent-body/EVOLUTION_GUIDE.md",
                "type": "document",
                "description": "Architecture living map",
                "tags": ["architecture", "guide"]
            }),
        ]),
        "body_lock_acquire" => Some(vec![
            serde_json::json!({
                "resource_type": "port",
                "resource_id": "8080",
                "scope": "exclusive",
                "ttl_seconds": 300
            }),
            serde_json::json!({
                "resource_type": "directory",
                "resource_id": "/opt/app/config",
                "scope": "shared",
                "ttl_seconds": 120
            }),
        ]),
        _ => None,
    }
}
