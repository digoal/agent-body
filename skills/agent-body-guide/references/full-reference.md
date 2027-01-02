# Agent Body 全量参考手册 (agent-body-guide Reference)

> **定位**: 本文档是 [SKILL.md](../SKILL.md) 的渐进披露参考卷，承接依赖矩阵、后台守护服务模板、47 个原生 MCP 工具全表、`body_state` 105 个 action 明细（含 `v1.5.0` RFC 28 Phase 2 拆分出的 4 个领域工具与 RFC 30 Wave 5 企业级执行动作）、34 个顶层 CLI 子命令分组与活体治理速查。
> 详细部署与参数口径另见 [INSTALL.md](../../../INSTALL.md)、[config.example.toml](../../../config.example.toml) 与 [04-mcp-integration.md](../../../docs/manual/04-mcp-integration.md)。

---

## 一、运行依赖与精简发行版构建

### 1.1 环境依赖要求

| 依赖组件 | 规格要求 | 用途与说明 |
|---|---|---|
| **操作系统与架构** | Linux & macOS（`x86_64` & `ARM64/aarch64`） | Linux 使用 `/proc` + `inotify`；macOS 自动切换 `FSEvents` + `lsof` + `LaunchAgent`；提供四平台预编译发版包 |
| **C/C++ 工具链 (旗舰版编译期)** | GCC/G++ >= 9 或 Apple Clang (Xcode CLT), CMake >= 3.15, make | 旗舰版 DuckDB bundled 构建必须；macOS 请勿设置 `CPLUS_INCLUDE_PATH` 指向 SDK `c++/v1`（`Makefile` 已自动清理并在需要时注入 `xcrun --show-sdk-path` 头文件；直接跑 `cargo test` 若遇 `<memory>` 缺失请改用 `make test` 或显式传 `CXXFLAGS="-isystem $(xcrun --show-sdk-path)/usr/include/c++/v1"`）；精简发行版无需 CMake/DuckDB |
| **C++ 运行时 (`libstdc++.so.6`)** | 仅旗舰全功能版必选 | 精简发行版 `agent-body-probe` / `agent-body-dba` / `agent-body-kernel-minimal` **零 C++ 运行时依赖** |
| **Rust 工具链 (编译期)** | Rust >= 1.89 + Cargo | 源码编译构建工具，安装于 `$HOME/.cargo/bin` |
| **SQLite3 运行环境** | 内置 Bundled FTS5 (无需外装系统级动态库) | `rusqlite` 以 bundled 特性编译，单二进制自包含 |
| **本地 Ollama (可选)** | `http://127.0.0.1:11434` (模型推荐 `nomic-embed-text` 或 `bge-m3`) | 提供语义向量混合检索（RRF）。若未安装自动降级为 FTS5 |
| **PostgreSQL (可选)** | PostgreSQL >= 14 (`pgvector` 可选) | 跨机多 Agent 高并发共享存储后端（默认应用层余弦运算，无需强装扩展） |
| **CodeGraph (可选)** | 本机安装有 `codegraph` CLI 并在目标项目建立索引 | 提供微观函数与符号级调用链穿透 |

### 1.2 精简发行版编译与全工作区测试

```bash
# 按需编译精简发行版（distributions 独立于主工作区，需 --manifest-path）
cargo build --release --manifest-path distributions/kernel-minimal/Cargo.toml --target-dir target
cargo build --release --manifest-path distributions/aiops-probe/Cargo.toml --target-dir target
cargo build --release --manifest-path distributions/dba-sentinel/Cargo.toml --target-dir target
./target/release/agent-body-probe self-check && ./target/release/agent-body-dba self-check
./target/release/agent-body-probe metrics | head -n 20
./target/release/agent-body-probe diagnose

# 运行主工作区自动化测试（若开启本地 HTTP/SOCKS 代理，建议先 unset 代理环境变量）
env -u http_proxy -u https_proxy -u all_proxy -u HTTP_PROXY -u HTTPS_PROXY -u ALL_PROXY RUST_TEST_THREADS=1 make test
# 按需校验解耦扩展与精简发行版
make check-extensions
# 可选 WebUI 工作台 + 老库无损迁移 E2E
make verify-webui
```

---

## 二、后台常驻守护服务模板（按需启用）

仅通过 Antigravity (`agy`) / Claude / Cursor 等客户端使用 **MCP (`agent-body mcp`) + 生命周期 Hooks (`agent-body hooks bridge`)** 时，无需常驻后台 `daemon`。需要 24h 文件系统实时监听（Linux `inotify` / macOS `FSEvents`）或自动定期巡检时再启用守护服务（全功能常驻含 Web/DuckDB 内存 `< 90 MB`）。

### 2.1 Linux Systemd（普通用户单元）

配置文件路径：`~/.config/systemd/user/agent-body.service`（禁止 root 运行）：

```ini
[Unit]
Description=Agent Body Daemon (User)
After=network.target

[Service]
Type=simple
ExecStart=%h/.local/bin/agent-body daemon
WorkingDirectory=%h
Restart=always
RestartSec=5s
LimitNOFILE=65535
NoNewPrivileges=true
PrivateTmp=true
ProtectSystem=full
ProtectKernelTunables=true
ProtectControlGroups=true

[Install]
WantedBy=default.target
```

```bash
systemctl --user daemon-reload
systemctl --user enable --now agent-body
systemctl --user status agent-body
```

### 2.2 macOS LaunchAgent（`launchd` 用户级托管）

执行 `make restart` 时会自动生成 `~/Library/LaunchAgents/com.digoal.agent-body.plist` 并完成加载：

```bash
# 查看守护状态
launchctl print "gui/$(id -u)/com.digoal.agent-body"

# 启动 / 重启
launchctl bootstrap "gui/$(id -u)" "$HOME/Library/LaunchAgents/com.digoal.agent-body.plist"
launchctl kickstart -k "gui/$(id -u)/com.digoal.agent-body"

# 停用并卸载常驻守护（保留二进制与 MCP/Hooks 按需运行）
launchctl bootout "gui/$(id -u)/com.digoal.agent-body"
```

---

## 三、47 个原生 MCP 工具全景矩阵

默认 `core` 档（`minimal` 为其向后兼容别名）仅暴露 10 个高频工具（`tools` 数组 `3,589 B`，较 `full` `65,665 B` wire 立省 `94.5%`，详见 `src/api/mcp_schemas.rs`）；按需通过 `AGENT_BODY_MCP_PROFILE` 切换为 `core` (10) / `dev` (21) / `ops` (23) / `full` (47)。`v1.5.0~v1.5.1` 新增 4 个高内聚领域拆分工具（`body_handoff` / `body_governance` / `body_fact_write` / `body_ops_state`，详见 `src/api/mcp_schemas_domains.rs`，纯 Schema `<= 4,014 B` / wire 含 `defer_loading:true` `<= 4,035 B <= 4,096 B`），在 `dev` / `ops` 中替代 `body_state` 暴露并保留 Thin Facade 兼容调用（`full` 档位中 `body_state` 亦标记 `defer_loading: true`）；支持聚合代理模式 `agent-body mcp --gateway [--gateway-profile minimal|full]`（上游、SHA-256 钉扎、零明文凭据绑定 `[[gateway.secret_bindings]]` 与脱敏蒸馏配置见 `config.toml` 的 `[gateway]` / `[[gateway.upstreams]]`）。

| 分类 | 工具名称 | 核心功能说明 |
|---|---|---|
| **RFC 28 领域拆分** | `body_handoff` | 跨脑连续性交接、协作锁、任务认领/续租/委托与会话临时资源治理（11 actions） |
| | `body_governance` | 记忆品质与冲突治理、撤销回滚、编辑预检、污点护栏、防篡改回执与幂等账本（28 actions，`dev` 24） |
| | `body_fact_write` | 宿主机事实图谱手工录入与维护（11 actions） |
| | `body_ops_state` | 本体状态与运维中枢：`manifest`/`vitals`/`envelope`/`heal`/运行模式/A-B/性能体检/技能冷库/资产治理/进化观测（39 actions，`dev` 22） |
| **开工与全景** | `body_brief` | 一键获取宿主机全局上下文、自适应融合简报与 AOPCC 乐观直通租约 (`<=120 tok`)；全档位（含 `core` 档）支持 `include_receipt` 输出脱敏 `RecallReceipt` |
| **规范放置** | `body_placement_suggest` | 咨询新文件/工程的规范存放路径与命名建议 |
| | `body_placement_rules` | 查看生效的 8 大目录放置规则清单 |
| | `body_placement_learn` | 放置规范自演化：聚类挖掘新规则候选与持久化；`accept=true` 时触发 `L2_SUPERVISED` (`placement_rule_apply`)，支持 `candidate_id` 与 `expected_rule_count` CAS 防撞 |
| **资产纳管** | `body_asset_search` | Omni-RRF 多路融合 + 多模态/领域/`asset_type`/`kv_filter` 多谓词精确过滤检索 |
| | `body_asset_register` | 手动纳管或标记特定路径资产 |
| | `body_asset_scan` | 触发指定目录白黑名单三级分级扫描（支持 `mine_knowledge`/`extract_knowhow`/`backfill_multimodal`） |
| **客观事实图谱** | `body_fact_query` | 宿主机事实图谱语义只读查询 (工具能力/端口/Systemd/Cron/资料) |
| **生命周期门禁** | `body_hook_pre` | AOPCC 三态并发路由与防撞门禁 (端口绑定/高爆炸半径/敏路径/锁冲突校验) |
| | `body_hook_post` | 操作后状态同步；当 `success=false` 且含 `error_output` 时 `<2ms` 注入碰壁自愈处方 |
| | `body_hook_generate` | 自动生成 Antigravity / Cursor / Claude / Codex / Hermes / Git 的 Hook 配置 |
| **环境与防撞** | `body_env_processes` | 抓取活跃非系统动态任务脚本进程（过滤底噪与脱敏 cmdline） |
| | `body_env_show` | 查看宿主机 CPU、内存、磁盘与系统规格 |
| | `body_env_gc` | 宿主垃圾回收：安全清理超期临时文件与孤儿进程 (默认 dry-run) |
| | `body_port_check` | 探测网络端口冲突并推荐连续空闲端口 |
| **长期记忆** | `body_memory_add` | 写入架构决策、踩坑教训或项目笔记 (支持内置 SQLite / PG 事务海马体 `pg_tx` / Mem0 / Letta + 脱敏)；全档位（含 `core` 档）支持 `supersedes_id` 与 `expected_version` CAS |
| | `body_memory_search` | BGE-M3/Nomic 向量 + FTS5 RRF 混合检索；全档位（含 `core` 档）支持 `include_receipt` 返回脱敏回执；启用 `pg_tx` 时（非 `core` 档）支持 `as_of_epoch` 时间旅行与 `include_history` |
| | `body_memory_audit` | 长期记忆体检：认知矛盾对、衰减淘汰仲裁、PG 事务健康状态 (`tx_status`)、逻辑键墓碑失效 (`tombstone_fact_key`)、轻量修订退场与双向修订谱系、M2 睡眠整理与 M3 旁路快权重 |
| **图智能与联邦** | `body_links_query` | 查询实体双向依赖与 `L1/L2/L3` 分层有向加权属性图谱 |
| | `body_links_visualize` | 将资产与项目依赖关系导出为 Mermaid 图表 (支持触发 L2/L3 挖掘) |
| | `body_links_impact` | 变更爆炸半径推演：跳数衰减加权计算 (`L1+L2` 强影响 + 可选 `L3` 语义) |
| | `body_links_audit` | 拓扑健康体检：扫描断链、缺失资产与离线服务 (免疫测试/示例假边) |
| | `body_links_repair` | 断链智能修复与重定向推演 (生成 patch 或自动应用) |
| | `body_codegraph_bridge` | 宏微双层联邦：穿透调用 CodeGraph 探索微观代码符号 |
| **列存时序分析** | `body_analytics_heatmap` | 宿主文件变更日历热力图分析 (DuckDB 列存聚合) |
| | `body_analytics_trend` | 资产与代码时序演进趋势对比 |
| | `body_analytics_export` | 宿主全景数据高性能导出 (Parquet / CSV，白名单沙盒校验) |
| **多 Agent 协作锁** | `body_lock_acquire` | 跨 Agent 资源互斥/共享锁申请 (端口/目录/文件/服务，带 TTL) |
| | `body_lock_release` | 协作锁释放或提前退租 |
| | `body_lock_list` | 查看当前全系统活跃协作锁看板 |
| | `body_lock_wait` | 协作锁排队等待与释放唤醒（含 WFG 死锁环路预检） |
| | `body_lock_deadlock_check` | 执行 Wait-For Graph 全局死锁环路与等待队列检测 |
| **会话与审计** | `body_changes_since` | 回溯指定时间窗口内的资产创建/修改/删除审计流 |
| | `body_session_close` | 会话完工结算：归档工单、自洁 `/tmp` 垃圾 |
| **生态防爆路由** | `body_mcp_catalog` | 扫描与路由宿主机客户端已配置的 MCP Server 目录（脱敏） |
| | `body_skill_route` | 按任务意图与 Token 预算路由 Top-K SKILL（防止 Context 被打爆） |
| | `body_service_contact` | 管理外部可用服务通讯录与轻量健康探活（严禁存明文密钥） |
| **多机联邦 Mesh** | `body_mesh_query` | `MeshEnvelope v1.0` HMAC 防重放联邦协同：ping/facts/locks/port/acquire/跨机图谱/脱敏对话/`<=10MB` 沙盒投递 |
| **路演与对齐** | `body_demo_scenario` | Web/黑屏同源 7 大路演剧目真引擎实跑、ROI 核算、47/47 Parity 对齐与沙盒复位 |
| **实证基准与账本** | `body_benchmark` | `v4.1` 基准评测：`W1~W22` A/B 负载 + `M1~M6` 微基准 + `DQ1~DQ12` + `COMP-C1~C4` 竞品对标与 `PR-01~16` 账本 |
| **反馈与自进化** | `body_feedback` | `user_feedback.md` 双向总账读写、已验证反馈沉淀记忆、`reconcile` 新鲜度对账（含多模态回填）与 `P1~P5` 探针 |
| **双域行为审计** | `body_audit_query` | `IN_AGENT` + `OUT_OF_AGENT` 双域审计查询、因果回溯、DuckDB OLAP 导出与租约自进化 |
| **Agent 本体中枢** | `body_state` | 共 **105** 个 action（完整分组见下节；`core=7` / `dev=78` / `ops=105` / `full=105`） |

### 3.1 `body_state` 全量 105 个 action 分组（对齐 `src/api/mcp_schemas.rs`）

- **Issue 自进化飞轮 v2 (3)**：`issue_candidates`、`issue_draft`、`issue_mark`（经 `body_governance` 暴露；开放于 `dev`/`ops`/`full`）

- **核心 / 稳态 / 接力 (8)**：`manifest`、`vitals`、`envelope`、`handoff_save`、`handoff_resume`、`heal`、`locks`、`peers`（`core` 档仅开放前 7 个）
- **记忆治理 (12)**：`memory_trust_update`、`memory_quarantine`、`memory_demote`、`memory_restore`、`memory_demoted`、`memory_conflicts`、`memory_override`、`memory_detail`、`memory_quality`、`memory_boost`、`memory_downweight`、`memory_govern`
- **审计 / 模式 / A/B (5)**：`audit_pending_intents`、`runtime_mode`、`runtime_status`、`ab_report`、`ab_compare`
- **性能与 AWR (10)**：`perf_snapshot`、`perf_report`、`perf_awr`、`perf_snapshots`、`perf_reports`、`perf_delete`、`delete_snapshot`、`delete_perf_report`、`delete_awr_report`、`perf_tune`
- **指标 (1)**：`metrics`
- **会话观测 (4)**：`sessions`、`tool_stats`、`statements`、`dashboard`
- **内容切片 (1)**：`asset_segments`
- **SKILL 冷库 (5)**：`skill_audit`、`skill_vault_park`、`skill_vault_restore`、`skill_wake`、`skill_unstage`
- **4D 资产防重 (4)**：`artifacts_sync`、`artifacts_collisions`、`artifact_check_create`、`artifact_promote_canonical`
- **会话资源账本 (3)**：`session_resources`、`session_register_resource`、`session_reclaim`
- **6D 反熵增 (2)**：`anti_entropy_report`、`anti_entropy_repair`
- **事实手工录入与认识论反馈 (10)**：`fact_asset_upsert`、`fact_segment_upsert`、`fact_segment_delete`、`fact_node_upsert`、`fact_node_delete`、`fact_nodes_list`、`fact_edge_upsert`、`fact_edge_delete`、`fact_edge_feedback`、`fact_edges_list`
- **主权总账 (1)**：`sovereign_ledger`
- **终局罗盘 v2 · 产品自进化可观测性与特性记分卡 (3)**：`evolution_obs`、`evolution_snapshot`、`feature_scorecard`（`v2_endgame`：B/C/A/R1 10 项断言 + `G1~G3` 护栏 + 4 类决策队列 + `FEATURE_CATALOG` 24 项 6 态裁决 + `failure_taxonomy_summary`；仅 Dev/Ops/Full 档开放，不进 `core`）
- **Wave 5 企业级执行内核 (RFC 27/29/30，8)**：`task_renew`、`task_delegate`（归属 `body_handoff`）；`approval_request`、`approval_pending`、`approval_decide`、`saga_list`、`saga_compensate`、`change_window_status`（归属 `body_governance`）。其中 `approval_decide` / `saga_compensate` / `task_delegate` 强制归类 `L2_SUPERVISED`。
- **工作区微快照 / 编辑前哨 / CaMeL 污点观测 / 任务认领 / Wave 4 工单回执与幂等守卫 (12)**：`undo_list`、`undo_rollback`（`L2_SUPERVISED`，默认 `dry_run=true`）、`preflight_edit`、`taint_status`、`taint_clear`、`task_claim`、`task_release`、`task_list`、`work_receipt_generate`、`work_receipt_verify`、`work_receipt_list`、`idempotency_list`（仅 Dev/Ops/Full 档开放，不进 `core`）
- **RFC 42 意识觉醒与自动逆熵 · 第七涌现中枢 (4)**：`awaken_status`（L0 观测）、`awaken_pulse`、`awaken_run`、`awaken_settle`（L1 自主；`dev`/`ops`/`full` 开放，分别归属 `body_ops_state` 等领域工具，无新增顶层工具）。默认 `morning_epiphany` 0 后台 LLM；结案必须携带真实 `evidence_refs`，否则 `quarantined_rumination`

> **PDP 安全闭环**：8 个 `fact_*` 写动作（含 `fact_edge_feedback`）、`memory_override`、`memory_boost`、`memory_downweight`、`memory_govern`（`apply=true`）、`body_asset_scan` 与 `session_close_clean` 均接入统一 PDP / L3 禁区多字段全量扫描；L2 写动作须提供带外一次性 `approval_token`。
>
> **可观测与追踪**：旗舰 Web 端暴露 Prometheus `GET /metrics` 与 W3C `traceparent` / `X-Trace-Id` 响应头，支持 `AGENT_BODY_LOG_FORMAT=json`；精简发行版按需挂载 `contrib/obs_telemetry` 提供 `body_obs_metrics` 与 `body_obs_diagnose` (`OBS-01~05`)。

---

## 四、34 个顶层 CLI 子命令全览

可通过 `agent-body <cmd> --help` 查看完整子命令与参数。

| 分组 | 顶层子命令 | 数量 |
|---|---|---:|
| **初始化 / 生命周期 / 服务** | `init`、`uninstall`、`status`、`preflight`、`daemon`、`mcp`、`web`、`tui`、`close`、`gc`、`platform` | 11 |
| **感知 / 检索 / 放置 / 拓扑** | `brief`、`place`、`asset`、`env`、`memory`、`links`、`changes`、`fact`、`storage`、`analytics` | 10 |
| **协作 / 生态 / 联邦** | `coordination`、`hooks`、`shim`、`distill`、`mcp-catalog`、`skill`、`service`、`mesh` | 8 |
| **本体 / 基准 / 审计 / 演示** | `body`、`demo`、`bench`、`feedback`、`audit` | 5 |

---

## 五、进阶 CLI 实战速查

### 5.1 信息新鲜度对账与五点自进化探针

```bash
# 运行 Agent 执行回路五点对比探针 (P1~P5)
agent-body feedback probes

# 执行全生命周期信息新鲜度对账（失效重算标记、幽灵节点剪枝、重复记忆归档）
agent-body feedback reconcile
```

### 5.2 实证 Benchmark v4.1 与 Shadow A/B

```bash
# 真机运行全量套件 (W1~W22 + M1~M6 + DQ1~DQ12 + COMP-C1~C4)
agent-body bench run --suite full --save false

# 查看生产运行态效能存证账本 (PR-01~PR-16)
agent-body bench ledger --window 7d --limit 20

# 运行 Shadow A/B 实测对照与帮倒忙诊断 (H1~H5，默认只读；显式 --auto-heal 才写入)
agent-body body ab-compare "ShadowAbEngine" --limit 10
agent-body body ab-report --window 7d
```

### 5.3 多模态资产深度检索 (`kv_filter`) 与 Know-How 建网

```bash
# 按多模态类别 + 多谓词结构化过滤 + Omni-RRF 8 维融合检索
agent-body asset search "" --asset-type document --kv-filter "schema_version=2.0,importance_score>=0.7,has:doc_title" --limit 10

# 分级扫描 + 知识网络构建 + 小模型 L2 Know-How 抽取 + 存量多模态无损回填
agent-body asset scan /path/to/repo --mine-knowledge --extract-knowhow --backfill-multimodal
```

### 5.4 活体治理九大特色速查

```bash
# 1) 错误记忆分级降级 / 恢复 / 查看已降级清单
agent-body memory demote <mem_id> --reason "版本过时导致误判"
agent-body memory demoted
agent-body memory restore <mem_id>

# 2) 相互矛盾或修订记忆的原子权威覆盖（Append-Only 血缘 + keep_existing / replace_with_new）
agent-body memory conflicts
agent-body memory override --supersede <id1> --supersede <id2> --content "权威结论..."
# 或保留既有胜出条目：
# agent-body memory override --keep <win_id> --retire <old_id>

# 3) 内容级切片与多模态语义元数据查看
agent-body asset segments <asset_id_or_path>

# 4) 事实层统一手工收工录入与认识论反馈（默认合并，--no-merge 覆盖）
agent-body fact manual asset --path /abs/path/to/file --desc "说明"
agent-body fact manual node --id svc:demo --node-type service --label demo
agent-body fact manual edge --source-id svc:demo --target-id port:8080 --relation binds
# 认识论反馈：观察确认 / 非对称证伪 (2x 惩罚，达阈值自动 quarantine) / 受控干预晋升 L1_INTERVENTIONAL
agent-body fact manual edge-feedback --source-id svc:demo --target-id port:8080 --relation binds --outcome confirmed --note "实测连通"
agent-body fact manual edge-feedback --source-id svc:demo --target-id port:8080 --relation binds --outcome refuted --note "排查后无因果"
agent-body fact manual edge-feedback --source-id svc:demo --target-id port:8080 --relation binds --outcome interventional_verified \
  --pre-state "端口停服" --intervention "启动 svc:demo" --post-state "8080 监听正常"

# 5) SKILL 冷库托管与真实按需唤醒（消除热目录 desc 常驻上下文税）
agent-body skill audit
agent-body skill vault-park <skill_name>
agent-body skill wake <skill_name> --mode stage --ttl-secs 1800
agent-body skill unstage <skill_name>

# 6) 多 Agent 沉淀资产统一注册表与 4D 碰撞防重
agent-body skill artifacts
agent-body skill collisions
agent-body skill check-create --kind skill --name my-tool --description "意图描述"
agent-body skill promote-canonical <artifact_id>

# 7) 任务后临时实证环境回收账本（默认 dry-run；reusable_env 自动记 <workspace>/note/ 后停服）
agent-body body session resources <session_id>
agent-body body session reclaim <session_id>           # 先预览
agent-body body session reclaim <session_id> --apply   # 确认后回收

# 8) 活元数据 6D 反熵增巡检与自纠错（CLI / MCP / WebUI 三端直连对等）
agent-body feedback anti-entropy
agent-body feedback anti-entropy --repair --dry-run

# 9) v1.3/v1.4 记忆品质治理、MCP Gateway 与 Opt-In Shell Shim
agent-body memory quality --json
agent-body memory boost <mem_id>
agent-body memory downweight <mem_id>
agent-body memory govern                               # 默认 dry-run，加 --apply 执行
agent-body memory recompile --json
agent-body mcp --gateway --gateway-profile minimal     # 上游与钉扎见 config.toml [gateway]
agent-body shim install [--commands git,docker,psql,cargo,curl] [--dry-run]
agent-body shim status
agent-body shim uninstall [--dry-run]
```

### 5.5 Wave 3/4 反纸上谈兵记分卡、护栏与企业工作流速查

```bash
agent-body body evolution --window 7d --features             # 终局罗盘 + 18 项特性记分卡 + failure_taxonomy_summary
agent-body body undo-list --limit 20                         # 查看微快照
agent-body body undo-rollback --snapshot-id <ID> --dry-run true
agent-body body preflight-edit README.md                     # 编辑前哨风险提示
agent-body body taint-status                                 # 查看会话污点状态
agent-body body taint-clear <SESSION_ID>                     # 清除会话污点
agent-body body task-claim <TASK_ID> --agent-id agy-1 --fencing-token 1
agent-body body task-list
agent-body body task-release <TASK_ID> --agent-id agy-1 --fencing-token 1
agent-body body receipt --session-id <SID> --ticket-ref JIRA-101 --file README.md   # 生成 SHA-256 防篡改工单回执
agent-body body receipt --verify <RECEIPT_ID>                # 离线验真回执完整性与哈希链
agent-body body receipt --list --limit 20                    # 列出最近回执
agent-body body idempotency-list --limit 20                  # 查看写操作幂等去重守卫记录
agent-body body approve --action lock_force_release --target port:8080 --payload-sha256 <SHA> --ticket-ref JIRA-101 --bound-agent agy-1 --risk-summary "释放僵尸锁"
```

**Wave 3/4 护栏与工作流原语**：注入前缀 `[agent-body 污点护栏]` / `[agent-body 循环熔断]` / `[agent-body 验证门禁]` / `[agent-body 预算护栏]`；Wave 4 企业级闭环 `idempotency_guard` / `approval_binding` / `work_receipt` / `failure_taxonomy`（0 新表/0 新 SPI/0 新 MCP/0 新 CLI 组；对应 Web GET 端点 `/api/v1/body/{undo,taint,tasks,feature-scorecard,receipts,idempotency}`，`POST /api/v1/policy/approve` 支持可选 `payload_sha256`/`ticket_ref`/`risk_summary`/`bound_agent`）。

> **用户态三道同步写穿屏障**：写穿失效为纯用户态同步机制（非 eBPF、零特权、无异步竞态）：① Hook 内联写穿 → ② Shell 写重定向追踪 → ③ 读时 `stat` 兜底。
>
> **认识论隔离与 Simpson 混杂解读**：`interventional_verified` 必须同时提供非空 `pre_state`/`intervention`/`post_state` 方可晋升为 `L1_INTERVENTIONAL` / `verified`；`refuted` 达隔离阈值后标记为 `quarantined`，并在图召回、拓扑、Mesh、子图与 DQ6 全链路自动过滤。`body ab-report` 仅在同质 `asset_search` 分层内计算 Simpson 反转告警（不混入 `hook_pre` / `lease_mislead`）；`body ab-compare` 默认只读，需显式 `--auto-heal` / `auto_heal=true` 才触发自愈写入。
