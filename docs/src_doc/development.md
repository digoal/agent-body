# Agent Body (Rust 版) — 本地编译、开发与测试指南

> **版本**: v1.6.0 (Rust Edition)
> **更新时间**: 2026-12-29
> **架构基线**: 脑体分离 Agent 本体（27 顶层模块 · 47 MCP · 34 CLI · 66 核心 SPI + 13 窄能力 SPI · 33 SQLite 逻辑表（27 实表 + 6 FTS5 虚表）· 事务式老库无损 Schema 自愈）+ 微内核与周边扩展体系 (`3 kernel / 13 contrib / 3 slim distributions`) + 分层加权图谱 + MeshEnvelope v1.0 + AOPCC + PreToolUse Token Guard + 内生 18 Wait Events / 性能体检快照差分与瓶颈自诊 / Prometheus `/metrics` / W3C Trace + ActionEnvelope 规范审计事件日志 + 旗舰可重建审计投影 + Benchmark v4.1 (`W22 / M6 / DQ12 / COMP-C4 / PR-16`) + **72 套集成测试套件**（MANIFEST `verified_tests=1781` 基线，含 RFC 42 意识觉醒与自动逆熵 E2E、Wave 4/5/6/7/8、RFC 27 与 RFC 31 M1/M2/M3 集成套件）

---

## 一、开发与构建环境要求

### 1. 必备工具链与运行库

1. **Rust 工具链**：
   - `rustc` >= 1.88.0（因 `Cargo.lock` 含 `edition = "2024"` 依赖；现网实测 `rustc 1.99.0`）；
   - `cargo` >= 1.88.0，确保 PATH 包含 Cargo 二进制目录：
     ```bash
     export PATH="$HOME/.cargo/bin:$PATH"
     ```
2. **C/C++ 编译工具链（仅旗舰版 DuckDB bundled 必需）**：
   - `gcc` >= 9、`g++`（提供 `libstdc++6`）、`cmake` >= 3.15、`make`、`pkg-config`；
   - **提示**：若仅构建三大精简发行版（`agent-body-kernel-minimal` / `agent-body-probe` / `agent-body-dba`），**无需 CMake 与 DuckDB，运行时零 C++ 依赖**。
3. **内核与系统能力**：
   - Linux 内核 >= 4.5（`inotify_init1` 与 `/proc` 可读）；macOS 原生适配 `FSEvents` / `libproc` / `LaunchAgent`；Windows 适配 `ReadDirectoryChangesW` / `netstat`。

### 2. 可选扩展服务（按需安装，缺失均自动优雅降级）

- **Ollama**：本地 `http://127.0.0.1:11434`，嵌入模型推荐 `nomic-embed-text` 或 `bge-m3`，轻量标注/Know-How 抽取推荐 `qwen3.5:0.8b`；
- **PostgreSQL**：版本 >= 14（`pgvector` 可选，默认应用层余弦运算，支持多机共享存储与 Advisory Lock）；
- **CodeGraph**：本地安装 `codegraph` CLI 并在目标仓库建立 `.codegraph/` 索引（微观函数符号调用穿透）；
- **Playwright（Python）**：用于运行无头浏览器验收门禁 `make verify-webui` 与 `make verify-decks`。

---

## 二、完整工程目录树规范

```text
agent-body/
├── Cargo.toml               # Rust Workspace 与旗舰依赖配置
├── Cargo.lock               # 依赖版本精确锁定
├── build.rs                 # 编译期 Git Hash / 构建时间 / 目标平台注入
├── Makefile                 # 构建、7 项门禁、1114 测试、Playwright 双门禁、热重启与镜像同步
├── Dockerfile               # 多阶段镜像（旗舰版 + 零 C++ --target probe 精简镜像）
├── docker-compose.yml       # 容器化编排参考配置
├── config.example.toml      # 完整注释的配置模板（含 [workspace]、[memory].pg_tx 与三态/Token Guard [runtime]）
├── EVOLUTION_GUIDE.md       # Tier-0 零重扫演进活地图与 10 大场景变更触点矩阵
├── INSTALL.md               # 生产部署与依赖全景排障手册
├── docs/releases/           # 历史各版本 Release Notes (v0.1.0 ~ v1.6.0)
├── docs/src_doc/            # 研发指南、边界治理、进度总表、活跃路线图与 archive/
├── kernel/                  # 纯机制微内核 (body-sdk / body-protocol / body-kernel)
├── contrib/                 # 13 个独立周边标准五件套扩展 (含 obs_telemetry / mem_pg_tx / mem_seekdb / graph_relate / workforce_hr_adapter)
├── distributions/           # 3 个零 C++/DuckDB 精简发行版 (kernel-minimal / aiops-probe / dba-sentinel)
├── tests/                   # 72 个集成、契约、M1安全对抗、MCP Gateway、Shell Shim、PG 18 压测/SeekDB 双时态混合检索/睡眠整理/M2记忆评估/M3合规与百万流/M4控制面压测、迁移回归、全量 MCP/Web E2E、Wave 1–5 审计回归、Wave 3/4/5/6 数字员工、RFC 27 基因包现实代数、RFC 31 M1/M2/M3 FDE 岗位包控制面、交付台压测、盲区飞轮、RFC 32 M1/M2/M3 数字员工身份绩效、Workforce 可视化与舰队治理、WebUI FDE/Workforce 一等公民对齐、RFC 33 M1/M2 pass^k/process_rubric/影子实习转正/自治租约/委托上卷、RFC 34 目标导向 OKR 信心指数/月度复盘/360 考评校准、RFC 35 企业 HR/OKR 适配器、RFC 36 零 Token Issue 飞轮、RFC 37 Wave 6 反射总线与班次交接、R1~R7 加固套件、RFC 38 企业连接器 v2.0 E2E、RFC 39 FDE 5 阶段交付工作台与插件 E2E、RFC 40 数字员工 CEO/HR/Self 三视角闭环 E2E、RFC 41 全栈 Issue 自进化飞轮 v2 E2E、Wave 7 可信底盘止血加固套件及 Wave 8 企业生产就绪版回归套件
│   ├── wave9_memory_conflict_and_risk_guard.rs # Wave 9 W9-1 朴素 memory add IP/实体冲突自动检测与未验证高危经验零 Token 风险打标告警回归
│   ├── wave9_runtime_probes_locks_and_signing.rs # Wave 9 W9-2 /healthz+/readyz 真实 SQLite 探针 503、僵尸锁本机 PID 回收、init 默认签名与 handoff 敏感路径告警回归
│   ├── shell_guard_ports_unit.rs # Wave 9 W9-3 shell_guard_ports 凭据外传公共 API 单元测试
│   ├── wave8_privacy_storage_and_plugin.rs # Wave 8 G3 统一 PII/工单/路径脱敏、存储瘦身与保留治理、冷备伴生恢复、fde_plugin.v1 子进程隔离、SeekDB fail-closed 与 body handoff 脏 Git 防护回归
│   ├── wave8_economics_hr_and_flywheel.rs # Wave 8 G4 CEO 诚实单位经济学、HR PIP 自动流转/影子红线/空库覆盖率、RFC 41 全局分母与预期安全拦截豁免及 /metrics 空族修复回归
│   ├── wave8_contracts_mcp_rest_and_ux.rs # Wave 8 G5 47/47 MCP annotations 与体积预算、approval_request 参数分离、session_close 默认安全预览、Gateway 蒸馏指针、REST 兼容信封/CSP、links audit 裸相对断链与 role diff/doctor 契约回归
│   ├── wave7_shell_and_taint_hardening.rs # Wave 7 P0-3/P0-4 shell_guard 7 类绕过闭合、B11/X1 误杀修复、psql shim 对齐与 CaMeL 双标签硬 deny 回归
│   ├── wave7_governance_and_auth_hardening.rs # Wave 7 P0-1/P0-5/G1-P1a~c Saga 真实补偿与 fail-closed、审批 SoD/防伪造、PG DSN 脱敏超时、IM 白名单前置与 REST 严格 Bearer 回归
│   ├── wave7_runtime_resilience_hardening.rs # Wave 7 P0-2/G2-P1a~e HA 同机防脑裂、Daemon 单实例锁、distill 保锚点、audit verify 缺失 fail-closed、SQLite 拒降级与 extract_fact_subject 消误冲突回归
│   ├── issue_flywheel_v2_e2e.rs # RFC 41 8 类硬摩擦、分母基线、<=2KiB 隔离润色包、冷却/回归账本、二次验毒与 mock gh 去重提单及 MCP 对齐 E2E
│   ├── digital_employee_ceo_hr_self_e2e.rs # RFC 40 CEO 经济账、HR 5 阶段人才漏斗与 SoD 安全 PIP、零 Token 证据锚定自省与 body_brief 承诺履约 E2E
│   ├── fde_delivery_workbench_e2e.rs # RFC 39 FDE 5 阶段交付工作台（doctor/diff/gap-promote/clone）与 fde_plugin.v1 外置插件 SHA-256 钉扎/双重消毒/回写 E2E
│   ├── cluster_ha_failover_e2e.rs # RFC 38 Wave 3 多节点 HA 控制面原子 CAS 租约、单调 fencing_epoch、写转发/拒绝与故障切换 E2E
│   ├── im_approval_gateway_e2e.rs # RFC 38 Wave 2 飞书/钉钉/Slack 双向 IM 审批卡片投递、回调验签与幂等回执 E2E
│   ├── oidc_sso_auth_e2e.rs # RFC 38 Wave 1 外部 OIDC/SSO (EdDSA JWKS / HS256 / Introspection / UserInfo) 与加密级 SoD 绑定 E2E
│   ├── cli_approval_and_guards_e2e.rs # 真实二进制 approval-decide SoD / budget_guard 累计阈值 / token_guard 触发黑盒 CLI E2E
│   ├── mcp_digital_employee_e2e.rs # R5 6 项数字员工 MCP 动作端到端校验
│   ├── shell_guard_adversarial_e2e.rs # R1 shell_guard 绕过闭合对抗回归
│   ├── siem_export_e2e.rs # R7 audit siem-export JSONL/OTLP-JSON/Webhook 端到端回归
│   ├── web_shift_and_metrics_e2e.rs # R2 HTTP 班次交接 200 与指标端到端回归
│   ├── rfc37_wave6_reflex_and_shift_closure.rs # RFC 37 Wave 6 热路径反射总线、A2A-Lite 名片、班次交接 fencing_token 校验、回执自动验签与 26 项记分卡 EvolutionAction 回归
│   ├── rfc36_zero_token_issue_flywheel.rs # RFC 36 零 Token Issue 候选扫描、跨机指纹 ab-fp:<12hex>、L1 白名单脱敏与单题草案 fail-closed 零泄漏 CLI 回归
│   ├── workforce_hr_adapter_integration.rs # RFC 35 contrib/workforce_hr_adapter 校准规则模板投影、400 校验、Track-B FDW→OKR counter_metrics 落盘与 Mock 飞书 HMAC 零泄漏回归
│   ├── webui_fde_workforce_first_class.rs # RFC 31/32 WebUI 一等公民对齐（overview KPI、Web 原生 FDE 建档/资产录入/考卷晋升与 fail-closed 拦截）
│   ├── rfc33_probation_shadow_and_passk.rs # RFC 33 M1 考卷 pass^k / process_rubric（exit 0/1/3）、影子实习对账脱敏/风险雷达/Fail-Closed 转正门禁及 REST/PDP L3 拦截
│   ├── rfc33_m2_lease_blueprint_and_delegation_rollup.rs # RFC 33 M2 可撤销自治租约（TTL 钳制/漂移回落）、蓝图批量熔断、递归委托防环 KPI 上卷及 REST/PDP L3 拦截
│   ├── rfc34_goal_outcome_performance_review.rs # RFC 34 目标导向 OKR 信心指数、月度复盘与换脑归因、360 证据锚定自评/盲评横评/主管红线封顶校准及 REST 鉴权
│   ├── digital_employee_identity_and_ops_integration.rs # RFC 32 M1 数字员工 DEID 身份、生命周期 FSM、换脑不断账、OKR 强制反指标一票否决、零 Token 日报/周报与 XSS 防护回归
│   ├── digital_employee_m2_workforce_webui.rs # RFC 32 M2 数字员工 REST 端点全生命周期、鉴权与 XSS 转义、FEATURE_CATALOG #24 digital_employee_ops 回归
│   ├── digital_employee_m3_fleet_and_governance.rs # RFC 32 M3 舰队聚合、安全优先排序、跨脑 A/B 对比、HTML XSS 转义、HITL 提案无静默改态、定时报告幂等巡检与 FEATURE_CATALOG #24 回归
│   ├── m2_memory_v2_eval.rs # M2 MemoryRecord v2 认知分层、recompile 屏障、惊喜门禁、UTF-8 截断信封与稀疏 PPR 评估套件
│   ├── fde_role_pack_integration.rs # RFC 31 M1 FDE 岗位包 5 文件契约、安全门禁、策略耦合五路召回、沙盒考卷与工牌渲染回归
│   ├── fde_role_pack_m2_studio_and_stress.rs # RFC 31 M2 多角色热切换、属性图 supersedes 纠偏、Web 鉴权/XSS 报告、CLI 往返与 60 文件企业语料压测
│   ├── fde_role_pack_m3_flywheel_and_scorecard.rs # RFC 31 M3 盲区飞轮 gaps/REST、跨客户去敏结晶导出 fail-closed 自检、FEATURE_CATALOG #23 与 CLI 往返回归
│   ├── seekdb_memory_integration.rs # OceanBase SeekDB 单引擎双时态 MVCC、ik+vsag 混合召回、多租户隔离与离线降级回归
│   ├── m3_conformance_kit.rs          # M3 生态治理：供应链投毒扫描、SHA-256 能力钉扎 Fail-Closed 隔离、`input_examples` 按需加载与标准化一致性套件
│   ├── m4_control_plane_stress.rs     # M4 控制面压测：双宿主 12 Agent 原子认领零脑裂、VQueue 双轨隔离 P99 抖动 <15%、Ed25519 联邦令牌防重放与 TTL CoW 状态分支生命周期
│   ├── superset_search_regression.rs  # Phase 79 超集检索、DB Trigram 模糊、5000+ 无截断与防噪门禁回归
│   ├── relate_graph_integration.rs    # Relate openCypher 图谱扩展与多跳影响分析集成测试
│   ├── schema_migration_regression.rs # 老库列改名/补列无损自愈、FTS5 重建、WAL 上限与 CJK 回退回归
│   ├── storage_spi_contract.rs        # SQLite / PG / DuckDB 窄能力 SPI 与 12 域 StorageProvider 等价契约测试
│   ├── canonical_projection_integration.rs # 规范审计源、四类投影重建/幂等/首差定位、失败注入与老库回填
│   ├── pg_tx_memory_integration.rs    # PostgreSQL 18.6 16线程MVCC压测、写穿无僵尸召回、SQLite降级与老库tx_epoch迁移测试
│   ├── sleep_compaction_integration.rs # M2 空闲睡眠整理、QueryPredictabilityGate 旁路与 OUT_OF_AGENT 审计测试
│   ├── consciousness_awakening_negentropy_e2e.rs # RFC 42 意识觉醒与自动逆熵：DMN 点火、反反刍核验、驱动钉扎与跨面对齐 E2E
│   ├── fast_weight_m3_integration.rs  # M3 旁路快权重三门禁/定向遗忘/epoch回滚/Continuity v2/PG 18 100万事件流实测
│   ├── mcp_all_tools_e2e.rs           # 47/47 原生 MCP 工具全矩阵调用与必填参数校验 E2E
│   ├── web_full_e2e.rs                # Web 写鉴权、Benchmark 报错透传、Mesh 路由与记忆类型归一 E2E
│   ├── test_web_dashboard.rs          # Web UI 2.0 端点与 SSE 推流测试
│   ├── cli_e2e.rs                     # CLI 全链路端到端集成测试
│   ├── coordination_integration.rs    # 多 Agent 协作锁并发与层级互斥测试
│   ├── deadlock_wait_integration.rs   # WFG 死锁检测与等待队列唤醒测试
│   ├── duckdb_integration.rs          # DuckDB 列存分析与单事务增量管道测试
│   ├── ecosystem_integration.rs       # MCP/SKILL 生态目录与防爆路由测试
│   ├── mesh_integration.rs            # 多机 MeshEnvelope HMAC 签名防重放与收件箱隔离测试
│   ├── audit_integration.rs           # 双域审计脱敏、防洪与统计测试
│   ├── body_perf_integration.rs       # 本体身份证、性能体检快照、黄金基线与 L0~L3 包络测试
│   ├── hooks_integration.rs           # Hook 自动同步、Token Guard deny/overwrite 与 <2ms 碰壁处方自愈测试
│   ├── shell_guard_regression.rs      # Shell Guard 高危路径(.ssh/.gnupg/.agent-body)与 rm -rf 逃逸回归测试
│   ├── m1_security_adversarial.rs     # M1 对抗安全套件（42 用例 IFC 双标签/secret_ref Vault/PDP/轨迹守卫/PID 校验/P99 <500μs）
│   ├── mcp_gateway_integration.rs     # B2 MCP Gateway 聚合代理（stdio 上游、供应链钉扎 Fail-Closed、PDP/IFC/Distill/轨迹守卫、双域审计、minimal/full 与 P99 <2ms）
│   ├── shell_shim_integration.rs      # B3 Shell Shim 边界垫片（opt-in install/status/uninstall 零残留、无 Hook 硬阻断/Recovery/端口锁/双域审计、只读快路径 <5ms 与 SovereignLedger 诚实分级）
│   ├── multimodal_integration.rs      # 纯 Rust 多模态 L1A 解析与 kv_filter 检索测试
│   ├── wave1_security_regressions.rs  # Wave 1 P1 安全/沙箱/网关/Web 边界回归套件
│   ├── wave2_storage_lock_regressions.rs # Wave 2 P1 分布式锁/三后端存储/审计链一致性回归套件
│   ├── wave3_mcp_hooks_runtime_regressions.rs # Wave 3 P2 MCP 契约/Hooks/扩展运行时回归套件
│   ├── wave3_digital_employee_integration.rs # Wave 3 反纸上谈兵特征记分卡、慢漂移、会话污点 v2、循环熔断、验证门禁与预算护栏集成套件
│   ├── wave4_enterprise_digital_employee_integration.rs # Wave 4 企业级工作流原语（幂等去重/载荷绑定审批/防篡改回执/故障分类/18 项记分卡校准）集成套件
│   ├── wave5_digital_employee_enterprise_integration.rs # Wave 5 企业级执行治理（时序策略/变更冻结窗口/审批队列/Saga 补偿/租约续期与委派/RFC 2104 回执/22 项记分卡）集成套件
│   ├── gene_pack_reality_algebra_integration.rs # RFC 27 现实与行动代数及零编译四槽位基因包（Reality FDW 因果投影、R0~R3 四级事务、确定性 Saga、达尔文记分卡与结晶守门）集成套件
│   ├── wave4_p3_governance_regressions.rs # Wave 4 P3 供应链钉扎/原子修复/截断告警/HWM 回归套件
│   └── benchmarks.rs                  # 亚毫秒微基准与 v4.1 实证基准套件
└── src/                     # Rust 旗舰源码 (27 个顶层模块，全量 <1000L)
    ├── main.rs / cli_args.rs / cli_subcommands.rs / cli_subcommands/ / cli_handlers/
    ├── lib.rs / config/ / preflight/
    ├── storage/             # 66 核心 SPI + 13 窄能力 SPI + 三端规范事件日志 + SQLite/PG/DuckDB 分域实现 + schema_reconcile.rs 无损自愈 + 热迁移
    ├── audit/ / body/ / brief/ / changes/ / coordination/ / daemon/ / demo/
    │   └── body/employee_shift.rs # RFC 37 A2A-Lite agent_card.v1 名片与班次交接闭环
    ├── ecosystem/ / env/ / fact/ / feedback/ / hooks/ / links/ / memory/
    │   ├── feedback/feature_scorecard_wave6.rs # RFC 37 #25~#26 特征记分卡与 4 态 EvolutionAction 评估器
    │   └── hooks/reflex_bus.rs # RFC 37 零 Token 热路径反射激活总线
    ├── mesh/ / placement/ / platform/ / scanner/ / session/ / tui/ / watcher/ / web/ / api/
    │   └── web/assets/js/15_fde_workbench.js # RFC 39 WebUI FDE 5 阶段交付工作台（15 个 JS 模块）
└── examples/fde_plugins/    # RFC 39 fde_plugin.v1 外置边界拓展插件示例（doc_parser / pg_schema_introspector / ticket_to_exam_importer）
```

---

## 三、常用构建、测试与质量门禁命令

> 当前全工作区基线：1114 项测试（1108 passed / 0 failed / 6 ignored；根包 1043 + doctest 1 + kernel/protocol/sdk 60 + ext-graph-relate/ext-mem-pg-tx 10）。

### 1. 7 项确定性质量门禁（零警告 / 零漂移 / 零 Panic）

```bash
export PATH="$HOME/.cargo/bin:$PATH"
make quality-gate
# 串联执行: evolution-check + citizen-audit + arch-check + lint-panic + lint-hygiene + lint-strict + verify-tooling
```

### 2. 全工作区 1114 项测试（根包 `1043` + doctest `1` + `kernel`/`protocol`/`sdk` `60` + `ext-graph-relate`/`ext-mem-pg-tx` `10`）

```bash
# 推荐设置 RUST_TEST_THREADS=1 避免微基准 SLA 断言受多核 CPU 争抢抖动
RUST_TEST_THREADS=1 make test
# 等价于: RUST_TEST_THREADS=1 cargo test --locked --workspace

# 定向运行高价值回归套件示例：
cargo test --locked --test schema_migration_regression
cargo test --locked --test mcp_all_tools_e2e
cargo test --locked --test web_full_e2e
cargo test --locked --test storage_spi_contract
cargo test --locked --test canonical_projection_integration
cargo test --locked --test pg_tx_memory_integration
```

### 3. Playwright 双端无头验真（WebUI 12 大顶层视图 / 16 大功能工作台 + 17 份演说 HTML）

```bash
# 验证真实老库无损迁移 + WebUI 12 大顶层视图 / 16 大功能工作台交互零报错（scripts/verify_webui_e2e.py）
make verify-webui

# 验证全套 17 份单文件演说 HTML 零溢出/零重叠/快捷键全通（scripts/verify_presentations.py）
make verify-decks
```

### 4. 编译、部署与现网对账

```bash
# 编译旗舰 Release 并安装重启用户级守护服务（自动平滑迁移现网库）
make build && make restart
export PATH="$HOME/.local/bin:$PATH"

# 按需编译零 C++ 精简发行版并自检
cargo build --release -p agent-body-kernel-minimal -p agent-body-probe -p agent-body-dba
./target/release/agent-body-probe self-check && ./target/release/agent-body-dba self-check

# 核验发版二进制哈希与现网数据新鲜度
agent-body --version && agent-body preflight && agent-body feedback reconcile
```

---

## 四、本地多后端切换与 Schema 演进规范

1. **默认 SQLite（带自动无损 Schema 自愈）**：首次运行或版本升级启动时自动触发 `src/storage/sqlite_provider/schema_reconcile.rs`，在单事务内完成老库历史列改名/补列与 FTS5 脱同步自动重建，确保升级零停机、零数据丢失。
2. **PostgreSQL 后端**：
   ```sql
   CREATE DATABASE body_test;
   -- pgvector 可选，未安装时自动使用应用层余弦相似度
   ```
   ```bash
   ./target/release/agent-body storage migrate --to postgres --to-url "host=127.0.0.1 dbname=body_test user=postgres"
   ```
3. **DuckDB 列存分析副本**：
   ```bash
   ./target/release/agent-body storage sync --to duckdb
   ```

---

## 五、开发与提交流程规范

1. **零重扫开工**：新会话先读 [EVOLUTION_GUIDE.md](../../EVOLUTION_GUIDE.md) + 最新活跃 `roadmap-phase*.md`，跑 `make evolution-check` 并用 `codegraph explore` 定位符号；
2. **Schema 变更铁律**：凡修改 `schema.sql` / `pg_schema.sql` / `duckdb_schema.sql`，必须同步更新 `schema_reconcile.rs` 并在 `tests/schema_migration_regression.rs` 补充旧库升级用例；
3. **提交前全绿收口**：依次通过 `make quality-gate && RUST_TEST_THREADS=1 make test`（改动 Web/演说时追加 `make verify-webui` / `make verify-decks`），刷新 [progress.md](progress.md) 并按需执行 `make sync-mirror`。
