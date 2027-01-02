# Agent Body — 官方使用手册：第 8 章 Web UI 2.0 全景交互指挥舱

> 版本: v1.7.2 (Web UI 2.0 · Phase 64~100 + M0–M4 + RFC 24/28/29 · Agent 本体中枢版)  
> 技术架构: Tokio 异步内嵌 HTTP 引擎 (`parity_api/*` + `assets/{index.html,style.css,js/*.js}`) · 原生 Canvas 力导向交互拓扑 · 12 大顶层视图（16 大功能工作台） · 白天工程蓝图 / 夜间深空双主题 · 单二进制 100% 离线自包含 · 零外部 CDN

---

## 1. 概述与核心工作台（12 大顶层视图 · 16 大功能工作台）

**Web UI 2.0** 是 **Agent Body（Agent 本体）** 提供的轻量级浏览器全景指挥舱，所有 HTML/CSS/JS/Canvas 渲染引擎均编译内嵌于单二进制中，零外部 CDN/Node.js 依赖（12 个顶层视图内置 4 个子工作台，合计 **16 大功能工作台**）：

1. **🕸️ 宿主机事实拓扑图谱 (Host Reality Topology)**：
   - 100% 源自 `/proc` 进程、监听端口、Systemd 服务、Cron 任务、`fact_nodes`/`fact_edges` 属性图与 `links` 依赖边；
   - 支持滚轮缩放、画布平移、节点拖拽、类型过滤开关、关键词搜索高亮、点击节点查看物理元数据，并支持一键触发 **3 跳爆炸半径子图推演**（`/api/v1/topology/impact`）。
2. **📡 运行时事实雷达 (Runtime Facts Radar)**：
   - 分 5 个页签实时透视：监听端口表、去噪后的活跃任务进程（自动过滤线程与系统底噪并关联端口）、Systemd & Cron 自动化拓扑、Git 工程仓库（含 `CodeGraph Ready` 标记）与本地 CLI 工具能力。
3. **🔒 多 Agent 协作锁与死锁雷达 (Coordination & WFG)**：
   - 实时监控活跃锁与剩余 TTL 进度条（支持可选 Bearer Token 的持有者匹配释放；force 默认关闭且当前 PDP 拒绝强制释放）、`lock_wait_queue` 等待队列、Wait-For Graph (WFG) 死锁环路自检结果及锁审计历史。
4. **🧭 生态防爆路由器 (Ecosystem & Context Budget Router)**：
   - 浏览已纳管的 MCP Server、120+ SKILL 目录与脱敏后的外部服务通讯录；
   - 内置交互式 **Context Budget Router 演练沙盒**，输入任务意图与 Token 预算即可实时预览 Top-K 召回清单与节省 Token 百分比。
5. **📐 规约 · 记忆 · 变更审计与 Mesh (Governance & Mesh)**：
   - 集中展示 `body_brief` 自适应简报组装（含 AOPCC 乐观直通租约与可选 `include_receipt` 脱敏召回回执抽屉）、8 大放置规则推导与自演化、跨会话记忆（写入/RRF 混合检索/`include_receipt` 开关/衰减与矛盾审计）、DuckDB 变更热力图/趋势/导出、宿主 GC/会话结清 `dry-run` 预览、`MeshEnvelope v1.0` 联邦图谱/对话/沙盒收件箱与 **`47/47`** 黑白屏同步矩阵。
6. **🎬 路演演示剧场 (Roadshow Live Demo Theater · Phase 22 / Phase 25 / Phase 45 升级)**：
   - 顶部提供「脑体分离 · Agent 本体 —— 比较优势的终极工程形态」导览与宿主机商业价值 ROI 实时账单（Context Token 节省率、工具/资产/图谱规模、`47/47` 对齐认证）；
   - 采用 **三层渐进式故事舞台**：第 1 层展示每幕「💡 一句话生活比喻 (`analogy`)」「🎯 核心用意 (`intent_summary`)」、3 张核心收益数字卡 (`hero_metrics`) 与演讲者 30 秒提词卡；第 2 层左右分屏对比「盲人 Agent 三步翻车故事线」vs「7 套真引擎驱动的专属可视化组件」（含第 7 幕「换脑不失忆 · 跨大脑 1ms 本体接力」）；第 3 层提供默认收起的 `<details>` 技术专家原始 JSON 核验抽屉；
   - 支持 8 秒/幕自动巡航（`Space` 暂停 / `←→` 切幕）、演讲者大屏模式与一键无痕重置 `demo:*` 沙盒；
   - 左侧内置 `/deck`（[presentation/agent-body-deck.html](../../presentation/agent-body-deck.html)，31 页深度技术交流版）与 `/presentation`（[presentation/presentation.html](../../presentation/presentation.html)，22 页对外路演版）离线 PPT 直达入口（Decks-as-Code 生成，全套 6 讲 30 分钟专题见 [presentation/index.html](../../presentation/index.html)），页脚内置全局「⌨️ 黑屏命令镜像器」实时回显等价 CLI 与 MCP JSON-RPC。
7. **📊 实证基准、竞品对标与自进化探针 (Empirical Benchmark v4.1 & Feedback · Phase 27~78)**：
   - **轨道 A — A/B 对照基准跑批**：支持一键运行 `full` / `competitors` / `macro` / `micro` / `dq` / 单项负载（`W1`~`W22`，含 `W19` 多模态与 Know-How 回填、`W20` PG 事务记忆、`W21` 睡眠整理与旁路帕累托、`W22` 旁路快权重三门禁/定向遗忘与回滚），同机实时比对 Without Agent Body 裸奔基线 vs With Agent Body 真引擎的 Token 节省率、延迟加速比、四维上下文质量净胜（$\Delta Q$）、有效信息密度倍数、6 大微基准 SLA（`M1`~`M6`）与 12 项质量、睡眠整理与快权重血缘门禁（`DQ1`~`DQ12`），每批生成 **SHA-256 防篡改指纹**；
   - **轨道 B — 生产效能存证账本**：按 `24h` / `7d` / `30d` / `all` 时间窗展示日常每一次 MCP/CLI/Web/Hook 调用自动记账的 `PR-01`~`PR-16` 归因收益与溯源流水；
   - **轨道 C — 热门竞品对标 & 使用反馈/自进化面板 (`body_feedback`)**：同屏展示 `COMP-C1~C4` 竞品对比与 12 维源码能力矩阵，并直接驱动 `user_feedback.md` 列表、五点对比探针（`P1~P5`）、信息新鲜度对账（`reconcile`）与已验证反馈沉淀入记忆（`sync`），与 47 个原生 MCP 工具及 CLI 保持 **47/47 (100%)** 双向同步。
8. **📜 双域行为审计与自进化工作台 (Dual-Domain Audit & Self-Evolution · Phase 43)**：
   - 支持按 `IN_AGENT` / `OUT_OF_AGENT` 双域过滤审计流水、`trace_id` 因果链路钻取、DuckDB OLAP 聚合视图、一键触发审计自进化（AOPCC 租约滑窗升降级 + Placement/Feedback 反哺）与 Parquet/CSV 导出，同步回显等价 `agent-body audit` CLI 与 `body_audit_query` MCP 请求体。
9. **🧬 本体中枢与稳态工作台 (Agent Embodiment Center · Phase 44~64)**：
   - 展示确定性 `body_id`、六大生理器官实时自省、五维生命体征雷达与一键 `L1_AUTONOMIC` 稳态自愈、`L0~L3` 四级自治权限包络表、跨大脑 `ContinuityCapsule (<=300 tok)` 接力保存/恢复表单（附非授权历史指针防注入契约提示与 `open_blockers`/`active_locks` 整段防截断保护）、内生 Wait Events (18/18) + `/proc/self` + 性能快照黄金基线差分/报告库（含 `delete_snapshot` / `delete_perf_report`）、`DIAG` `L1` 自调优、多本体 `/api/v1/mesh/body_manifest` 联邦名片视图，以及 **Phase 58/63 三态运行模式（`bypass`/`shadow_ab`/`body_only`）、MCP Schema 减税档位（`core`/`dev`/`ops`/`full`）与 Shadow A/B 证伪自愈（`H1~H5`）交互控制台**；
   - 拓扑/资产雷达同步支持按 `modality`、`asset_type`、`kv_filter`（如 `schema_version=2.0`）、`fuzzy`、`include_links` 过滤 Omni-RRF 召回，并支持一键触发 `--extract-knowhow` / `--backfill-multimodal` 扫描。
10. **⚡ 实时会话活动 (Active Session Live View · `sessions`)**：
   - 基于 SSE（`GET /api/v1/sessions/stream?ttl_secs=60&limit=50`）500ms 增量推送在线主会话与 SubAgent 父子树，以绿色/灰色/红色实时着色活跃、空闲与最近 10s 失败/拦截事件（详见下文「实时会话活动」小节）。
11. **🤖 数字员工与绩效指挥台 (`workforce` · RFC 32 一等公民)**：
   - 顶层独立一级视图（顶栏可点击 KPI `#k-workforce` 直达），集成在岗运行与目标偏离雷达（`#workforce-live-drift-panel`）、待审 HITL 双人职责分离队列（`#workforce-hitl-queue-panel`）、花名册、五维 KPI 雷达/趋势 SVG 图、OKR 反指标一票否决与团队治理驾驶舱。
12. **🪪 FDE 岗位与企业资产录入台 (`fde` · RFC 31/33 一等公民)**：支持 `#fde-exam-trials`（`pass^1/3/5` 稳定性试验次数）与 `process_rubric` / `cost_normalized_score` 考卷指标展示。
    - 配套数字员工工作台（`workforce`）提供 `#workforce-shadow-panel` 影子实习期（Shadow Mode）对账记录与 Fail-Closed 受控转正按钮（`GET/POST /api/v1/body/employees/:id/shadow`、`POST /api/v1/body/employees/:id/shadow/graduate`），以及 `#workforce-lease-panel` 可撤销自治租约、`#workforce-delegation-rollup-panel` 递归委托子树 KPI/风险上卷与 FDE `#fde-lifecycle-pipeline` 蓝图批量熔断（`GET/POST /api/v1/body/employees/:id/leases`、`POST /api/v1/body/employees/:id/leases/revoke`、`GET /api/v1/body/employees/:id/delegation-rollup`、`POST /api/v1/body/roles/:id/revoke-blueprint`）。
   - 顶层独立一级视图（顶栏可点击 KPI `#k-fde` 直达），集成 Web 原生新建/导入受管岗位包、6 槽位企业语料录入（含本地 `.md/.txt` 载入与明文密钥/注入阻断）、连接器（env-var-only）与护栏规则配置、上岗门禁流水线（入库 → 沙盒考卷 → 签字晋升）、五路召回透视镜、冲突纠偏与盲区飞轮。

### 1.1 ☀️ 白天工程蓝图（默认） / 🌙 夜间深空双色调切换 (Phase 25+)
- 顶栏右侧提供 `#btn-theme-toggle` 一键昼夜主题切换（非输入焦点时可按快捷键 **`T`** 瞬间切换，状态自动持久化至 `localStorage`）；
- **白天模式（默认）**采用暖纸工程蓝图色系（`#F6F4EF` 暖纸底 + 纯白 `#FFFFFF` 卡片 + `#1F5D6E` 深蓝图青 + `#C25E32` 暖陶橙 + `#21735C` 松林绿），久看护眼；**夜间模式**采用深空指挥舱高对比暗色系；切换瞬间 Canvas 拓扑图节点描边、文字底衬、连边与选中外环自动同步重绘；
- 端口防撞、Pre-Hook、放置推导、DuckDB 热力图与趋势、宿主 GC 等交互结果默认展示可视化摘要卡片与进度条，原始 JSON 收纳在可折叠 `<details>` 抽屉中。

---

## 2. 快速启动与配置

```bash
# 1. 前台启动 (默认 127.0.0.1:8765)
agent-body web

# 2. 自定义监听地址、端口与管理鉴权 Token
agent-body web --host 0.0.0.0 --port 8765 --auth-token "my-admin-token"
```

> [!TIP]
> 若本地终端配置了 `http_proxy` / `https_proxy` 环境变量，在终端用 `curl` 探活回环地址时请加上 `--noproxy '*'`（或设置 `no_proxy=127.0.0.1,localhost`），避免本地请求误走外部代理返回 `503`。

在 `~/.agent-body/config.toml` 中配置 `[web]` 节点后，`agent-body daemon` 将自动拉起 Web 控制台，并通过 `EventBus` 将 `FileWatcher` 与后台巡检事件实时推流至右侧 SSE 事件栏：

```toml
[web]
enabled = true
host = "0.0.0.0"
port = 8765
auth_token = "secret123" # 写端点必需；未配置时写请求返回 403，已配置但缺失/错误 Bearer Token 时返回 401
```

---

## 3. RESTful API 参考规范

| 请求方法 | 路径 | 功能说明 | 鉴权要求 |
|:---:|:---|:---|:---:|
| `GET` | `/api/v1/health` | 探活与基础运行健康度检查 | 开放 |
| `GET` | `/api/v1/overview` | 宿主机硬件、事实图谱、协作锁与生态全局 KPI 概览 | 开放 |
| `GET` | `/api/v1/topology` | 宿主机全景真实事实拓扑图谱 (Nodes & Edges，含 `L1/L2/L3`) | 开放 |
| `GET` | `/api/v1/topology/impact?target=<id>` | 指定实体或路径的 3 跳加权衰减爆炸半径上下游子图 | 开放 |
| `GET` | `/api/v1/facts` | 监听端口、去噪进程、Systemd/Cron、工程仓库与 CLI 工具能力 | 开放 |
| `GET` | `/api/v1/locks` | 当前所有生效中的活跃协作锁矩阵 | 开放 |
| `GET` | `/api/v1/locks/wait-queue` | 协作锁等待队列 (`lock_wait_queue`) | 开放 |
| `GET` | `/api/v1/locks/deadlocks` | WFG 死锁环路检测报告 | 开放 |
| `GET` | `/api/v1/locks/history` | 最近锁生命周期与协调审计历史 | 开放 |
| `POST` | `/api/v1/locks/release` | 按持有者匹配释放指定资源锁（force 默认拒绝） | Bearer Token |
| `GET` | `/api/v1/ecosystem?q=<kw>` | MCP Server、SKILL 目录与外部服务通讯录清单 | 开放 |
| `GET` | `/api/v1/ecosystem/route?intent=<q>&budget=600` | Context 防爆路由器演练与 Token 节省估算 | 开放 |
| `GET` | `/api/v1/brief?intent=<q>&budget=1500&include_receipt=true` | 组装自适应开工简报（传 `include_receipt=true` 附 `agent-body.recall_receipt.v1` 脱敏回执） | 开放 |
| `GET` | `/api/v1/governance?q=<kw>` | 放置规则、扫描策略、长期记忆、变更审计流与 Preflight 预检 | 开放 |
| `POST` | `/api/v1/memories/add` | 写入长期记忆（必填 `content`，`type`/`memory_type` 兼容别名，可选 `supersedes_id`、`expected_version` CAS 409、逗号/数组 `evidence_refs` 与 `expires_at`） | Bearer Token |
| `GET` | `/api/v1/memories/search?q=<kw>&include_receipt=true` | 混合/FTS/双时态记忆检索（传 `include_receipt=true` 返回 `search_mode`/`fallback_reason` 与 `RecallReceipt`） | 开放 |
| `GET` | `/api/v1/memories/audit` | 认知记忆体检，或传 `?history_id=<id>` 沿 `supersedes` 边追溯版本链（另有 `tx_status`/`sleep_action`/`fast_weight_action` 只读探测） | 开放 |
| `POST` | `/api/v1/memories/audit` | 记忆归档、`retire_id` CAS 淘汰（`outdated` 区别于 `archived`，mismatch 返回 409）、墓碑写穿（`tombstone_fact_key`）、M2 睡眠整理（含零 LLM 确定性准入门控）与 M3 旁路快权重控制 | Bearer Token |
| `GET` | `/api/v1/memories/demoted` | 列出已降级 / 已熔断 (`demote_count > 0`) 的错误召回记忆清单 | 开放 |
| `POST` | `/api/v1/memories/:id/demote` | 对错误召回的记忆执行分级降级与熔断 | Bearer Token |
| `POST` | `/api/v1/memories/:id/restore` | 恢复已降级或已熔断记忆为正常召回状态 | Bearer Token |
| `GET` | `/api/v1/memories/conflicts` | 列出相互矛盾或待修订裁决的记忆冲突对 | 开放 |
| `POST` | `/api/v1/memories/override` | 原子权威覆盖（Append-Only 不可变血缘 + `keep_existing`/`replace_with_new` + 孤儿 `contradiction_refs` 自动清扫） | Bearer Token |
| `GET` | `/api/v1/assets/segments` | 查询指定资产的内容级切片与多模态语义元数据（`asset_segments`） | 开放 |
| `POST` | `/api/v1/assets/segments` | 手工录入或更新内容级切片 / 多模态语义元数据 | Bearer Token |
| `DELETE` | `/api/v1/assets/segments` | 删除指定内容级切片记录 | Bearer Token |
| `POST` | `/api/v1/facts/manual/asset` | 事实层手工收工录入：原子写入/更新资产记录（支持 `merge` 与 `fencing_token`） | Bearer Token |
| `GET` | `/api/v1/facts/nodes` | 列出事实属性图节点（`fact_nodes`） | 开放 |
| `POST` | `/api/v1/facts/nodes` | 手工录入或更新事实图节点（`fact_nodes`） | Bearer Token |
| `DELETE` | `/api/v1/facts/nodes` | 删除指定事实图节点 | Bearer Token |
| `GET` | `/api/v1/facts/edges` | 列出事实属性图关系边（`fact_edges`） | 开放 |
| `POST` | `/api/v1/facts/edges` | 手工录入或更新事实图关系边（`fact_edges`） | Bearer Token |
| `DELETE` | `/api/v1/facts/edges` | 删除指定事实图关系边 | Bearer Token |
| `GET` | `/api/v1/skills/audit` | SKILL 冷库审计：识别热目录常驻描述税与低频候选 SKILL | 开放 |
| `POST` | `/api/v1/skills/vault/park` | 将低频 SKILL 移入冷库 `~/.agent-body/skill_vault/` 消除描述常驻税 | Bearer Token |
| `POST` | `/api/v1/skills/vault/restore` | 将冷库托管 SKILL 迁回 Agent 热目录 | Bearer Token |
| `POST` | `/api/v1/skills/wake` | 真实按需唤醒冷库 SKILL（支持 `inject` / `stage` + TTL） | Bearer Token |
| `POST` | `/api/v1/skills/unstage` | 卸载已 stage 的临时 SKILL（`SessionEnd` 自动兜底调用） | Bearer Token |
| `GET` | `/api/v1/ecosystem/artifacts` | 查询多 Agent 统一沉淀资产注册表（`agent_artifacts`）；带 `sync=true` 属遗留兼容（附 `Deprecation` 头） | 开放（`?sync=true` 需 Token） |
| `POST` | `/api/v1/ecosystem/artifacts/sync` | 同步并刷新多 Agent 统一沉淀资产注册表（`agent_artifacts`） | Bearer Token |
| `GET` | `/api/v1/ecosystem/collisions` | 运行 4D 碰撞防重扫描（名称/语义/路径/入口碰撞） | 开放 |
| `POST` | `/api/v1/ecosystem/check-create` | 新建 SKILL/MCP/脚本/实证环境前的防重预检 | Bearer Token |
| `POST` | `/api/v1/ecosystem/promote` | 将重复资产中的优胜版本晋升为 Canonical 唯一正版 | Bearer Token |
| `GET` | `/api/v1/sessions/:id/resources` | 查看指定会话的临时实证环境资源账本（`session_resources/<id>.jsonl`） | 开放 |
| `POST` | `/api/v1/sessions/:id/resources` | 向会话资源账本登记临时文件、服务或 `reusable_env` | Bearer Token |
| `POST` | `/api/v1/sessions/:id/reclaim` | 执行任务后资源回收（默认 `dry_run`；`reusable_env` 自动写 `<workspace>/note/` 后停服） | Bearer Token |
| `GET` | `/api/v1/feedback/anti-entropy` | 执行活元数据 6D 反熵增巡检并输出健康报告（直连 `Storage`） | 开放 |
| `POST` | `/api/v1/feedback/anti-entropy/repair` | 执行 6D 反熵增自纠错修复（支持预览 / 实修，与 CLI/MCP 三端对等） | Bearer Token |
| `GET` | `/api/v1/mesh/status` / `/api/v1/mesh/query` | 本机跨平台探针、Peer Mesh 状态与联邦动作查询 | 开放 |
| `GET` | `/api/v1/mesh/ping` / `facts` / `locks` / `graph` / `body_manifest` | 节点间图谱、事实与本体名片联邦端点（带 `MeshEnvelope` 校验） | Token / HMAC |
| `POST` | `/api/v1/mesh/dialogue` / `transfer` | `MeshEnvelope v1.0` HMAC 签名防重放对话与 `<=10MB` 沙盒投递 | HMAC-SHA256 |
| `GET` | `/api/v1/parity/matrix` | 黑白屏 47 工具 100% 映射对齐自检矩阵 | 开放 |
| `GET` | `/api/v1/audit/events` / `summary` / `trace/:id` / `olap` | 双域审计流水查询、时间窗统计、因果链钻取与 DuckDB OLAP 聚合 | 开放 |
| `POST` | `/api/v1/audit/evolve` / `export` | 手动触发审计驱动自进化飞轮与 Parquet/CSV 安全导出 | Bearer Token |
| `GET` | `/api/v1/body/manifest` / `vitals` / `envelope` / `checkpoints` / `peers` / `perf/report` | 本体六器官自省、五维稳态分、L0~L3 权限矩阵、胶囊历史、对等节点名片与性能体检报告（兼容 `/perf/awr`） | 开放 |
| `GET` | `/api/v1/body/evolution?window=7d&history=10` | **终局罗盘 v2 (`v2_endgame`)** 只读体检报告：B/C/A/R1 10 项护城河断言、Layer 0 `G1~G3` 反指标护栏、`FIX_DEBT`/`ACTIVATE`/`INVEST`/`SUNSET` 决策队列与跨模型趋势差分 | 开放 |
| `GET` | `/api/v1/body/roles/:id/gaps` | **RFC 31 M3 盲区飞轮**：按时间窗口（`?since=<rfc3339>&limit=10`）聚合 `zero_hit`、`guard_blocked`、`handoff_escalated` 与待审核 `supersedes` 冲突，对应 WebUI `#fde-gaps-box` 面板 | 开放 |
| `GET` | `/api/v1/body/feature-scorecard` | **Wave 3/4/5 反虚胖 Feature Scorecard** 只读报告：23 项 `FEATURE_CATALOG` 特征的 6 态裁决（`Proven`/`Neutral`/`Vaporware`/`Harmful`/`InsufficientData`/`Uninstrumented`）、慢漂移告警与 `failure_taxonomy_summary` O(1) 失败分类汇总 | 开放 |
| `GET` | `/api/v1/body/undo` / `/api/v1/body/taint` / `/api/v1/body/tasks` | Wave 2/3 数字员工运行态只读视图：微快照历史（Undo Checkpoint）、会话污点状态（Session Taint v2）与多 Agent Fencing Token 任务认领列表 | 开放 |
| `GET` | `/api/v1/body/receipts?verify=<id>&limit=20` | **Wave 4/5 可验工单回执** 只读列表与离线验真（`work_receipt`，SHA-256 + RFC 2104 `hmac_sha256` 会话作用域绑定，0 新建表） | 开放 |
| `GET` | `/api/v1/body/idempotency?limit=20` | **Wave 4 幂等去重守卫** 只读记录列表（`idempotency_guard`，核验高风险副作用拦截与缓存重放） | 开放 |
| `GET` | `/api/v1/body/approvals/pending` / `sagas` / `change-window` / `delegations` | **Wave 5 企业执行治理只读视图**：待审批人机队列、Saga 补偿生命周期台账、变更冻结窗口状态与任务委派契约列表 | 开放 |
| `POST` | `/api/v1/body/approvals/request` / `decide` | **Wave 5 人机审批队列写入口**：发起待审批请求与执行同意/拒绝裁决（受 Bearer Token 与中央 PDP 保护） | Bearer Token + PDP |
| `POST` | `/api/v1/body/evolution/snapshot` | 手动保存 `evolution_obs` 纵向快照至 `kernel_event_log`（受 `L1Autonomic` 包络保护） | Bearer Token |
| `GET` | `/api/v1/body/evolution/collect` | 只读查询日常零额外 Token 进化采集档位（`off`/`standard`/`deep`）、快照/摩擦样本/Shadow 样本统计与磁盘占用 | 开放 |
| `POST` | `/api/v1/body/evolution/collect` | 更新并持久化 `[evolution]` 日常采集配置（受 `L1Autonomic` 包络保护，保持 `0600` 与零额外 Token 红线） | Bearer Token |
| `POST` | `/api/v1/body/evolution/export` | 导出脱敏产品改进包（`evolution_digest.md` + `harvest_regression.jsonl` + `manifest.json`），校验 `out_dir` 限定于 `data_dir` 或 `default_temp_dir()` 并返回隐私审计与摘要预览 | Bearer Token |
| `GET` | `/api/v1/body/runtime-mode` / `ab-report?window=7d` | 读取当前三态运行模式（`mode`/`mcp_profile`/`shadow_primary`）与 Shadow A/B 证伪/自愈统计 | 开放 |
| `POST` | `/api/v1/body/runtime-mode` / `ab-compare` | 切换三态运行模式与 MCP 减税档位；实时跑一次 Shadow A/B 对比并返回 `H1~H5` 自愈计数 | Bearer Token |
| `GET` | `/api/v1/assets/search?q=<kw>&kv_filter=...` | 全信号 Omni-RRF 检索纳管资产（支持 `modality`/`asset_type`/`kv_filter`/`graph_hops`/`fuzzy`/`include_links`） | 开放 |
| `POST` | `/api/v1/assets/scan` | 触发指定目录白黑名单扫描（支持 `extract_knowhow`/`backfill_multimodal`/`enrich_with_ollama`） | Bearer Token |
| `POST` | `/api/v1/links/repair` | 执行拓扑断链修复预览；写操作统一鉴权 | Bearer Token |
| `POST` | `/api/v1/body/handoff` / `resume` / `heal` / `perf/snapshot` / `perf/report` / `perf/tune` / `perf/delete` | 保存/恢复接力胶囊、`L1` 自愈、抓取/对比性能快照、瓶颈自诊调优与删除报告/快照（兼容 `/perf/awr`） | Bearer Token |
| `GET` | `/api/v1/demo/scenarios` / `/api/v1/demo/roi` | 7 大路演剧目列表与实时 ROI 商业价值核算 | 开放 |
| `POST` | `/api/v1/demo/run` / `/api/v1/demo/reset` | 真引擎实跑指定路演剧目与一键重置 `demo:*` 沙盒 | Bearer Token |
| `GET` | `/api/v1/benchmark/workloads` | 获取 22 大标准 A/B 负载 (`W1~W22`) 与 `PR-01~16` 规则字典 | 开放 |
| `POST` | `/api/v1/benchmark/run` | 真机运行 `full` / `competitors` / `macro` / `micro` / `dq` / `W1~W22` 基准 | Bearer Token |
| `GET` | `/api/v1/benchmark/report` | 查询指定或最近批次报告及历史列表（含 SHA-256 指纹） | 开放 |
| `GET` | `/api/v1/benchmark/ledger` | 审计指定时间窗内的生产效能存证账本流水 | 开放 |
| `GET` | `/api/v1/benchmark/compare` | 对比两个批次（`run_a` vs `run_b`）的回归差异 | 开放 |
| `GET` | `/api/v1/benchmark/competitors` | 运行或查看 `COMP-C1~C4` 热门开源竞品横向对标与 12 维矩阵 | 开放 |
| `POST` | `/api/v1/benchmark/reset` | 清理 `bench:*` 隔离沙盒记录 | Bearer Token |
| `GET` | `/api/v1/feedback` | 列出反馈总账条目（存在 `user_feedback.md` 时读取文件，否则回退至 `audit_events` 中 `feedback_record` 事件） | 开放 |
| `POST` | `/api/v1/feedback` | 触发反馈追加 (`add`)、同步入记忆 (`sync`)、对账 (`reconcile`) 与 `P1~P5` 探针 (`probes`) | Bearer Token |
| `GET` | `/deck` / `/presentation` | 内嵌离线版路演与架构演示 PPT | 开放 |
| `GET` | `/api/v1/analytics/heatmap` / `/api/v1/analytics/trend` | DuckDB 变更热力图与记忆/资产时序趋势统计 | 开放 |
| `POST` | `/api/v1/analytics/export` | 导出 DuckDB 分析结果至白名单目录 Parquet/CSV | Bearer Token |
| `POST` | `/api/v1/assets/register` | 手动注册或合并纳管资产（支持 `merge` 与 `fencing_token`） | Bearer Token |
| `GET` | `/api/v1/audit/agent-trace` / `/api/v1/audit/chain/verify` | Agent 调用链追踪快照与审计哈希链完整性核验 | 开放 |
| `POST` | `/api/v1/audit/outbox/flush` | 立即排空待投递的规范审计 Outbox 队列 | Bearer Token |
| `GET` / `POST` | `/api/v1/env/gc` | `GET` 预览宿主垃圾回收候选（`dry-run`）；`POST` 按策略执行清理 | 非回环或受控模式需 `[web].auth_token`（否则返回 `403`）；`POST` 需 Bearer Token |
| `POST` | `/api/v1/hooks/pre` / `/api/v1/hooks/post` | 触发 Pre/Post Hook 门禁与 `<2ms` 碰壁自愈处方 | Bearer Token |
| `GET` | `/api/v1/hooks/generate` / `/api/v1/hooks/replay-bench` | 预览客户端 Hook 生成配置与离线 Transcript 回放 A/B Benchmark | 开放 |
| `GET` | `/api/v1/links/audit` / `/api/v1/links/codegraph` | 拓扑断链体检报告与 CodeGraph 函数级符号桥接查询 | 开放 |
| `POST` | `/api/v1/mesh/locks/acquire` | 对等节点跨机协作锁申请（含 Bearer/HMAC 或 Ed25519 联邦令牌鉴权） | Token / HMAC / Ed25519 |
| `POST` | `/api/v1/mesh/locks/renew` | 对等节点跨机协作锁续租（复用 `lock_acquire` PDP 分类） | Token / HMAC / Ed25519 |
| `POST` | `/api/v1/mesh/locks/release` | 对等节点跨机协作锁释放（复用 `lock_release` PDP 分类，强制 fencing token） | Token / HMAC / Ed25519 |
| `POST` / `GET` | `/api/v1/placement/suggest` / `/api/v1/placement/learn` | `POST` 获取对象规范放置建议；`GET` 查询聚类挖掘的规则候选 | `POST` Bearer Token / `GET` 开放 |
| `POST` | `/api/v1/policy/approve` | 签发带外 `approval_token` 供 `L2_SUPERVISED` 高危动作显式审批（Wave 4 新增可选参数绑定字段：`payload_sha256`、`ticket_ref`、`risk_summary`、`bound_agent`，防批东干西） | Bearer Token |
| `GET` / `POST` / `DELETE` | `/api/v1/scan-policies` | 查询、新增/更新或删除分级扫描策略规则 | `GET` 开放 / 写 Bearer Token |
| `POST` | `/api/v1/session/close` | 会话完工结清与临时资产清理 | Bearer Token |
| `GET` | `/metrics` / `/api/v1/metrics` | Prometheus / OpenMetrics 0.0.4 实时指标暴露（含 18 种 `WaitEventId` 单调累计直方图、RSS/FD/WAL、协作锁、24h 审计，6 项 `agent_body_product_evolution_*` 自进化指标，以及 Wave 3/4 指标 `agent_body_feature_verdict_count`、`agent_body_evolution_slow_drift_alerts`） | 开放 |
| `GET` | `/api/v1/stream` | Server-Sent Events (SSE) 实时事件推流 | 开放 |

> 💡 **安全与可观测说明**：所有写端点（包括回环地址）都必须配置 `[web].auth_token`（未配置返回 403）并携带 `Authorization: Bearer <token>`（未携带或 Token 无效返回 401）；不可信 Origin 返回 403；带 Body 的写请求必须使用 `application/json`，否则返回 415。所有 HTTP 响应头默认透传/生成 `X-Trace-Id` 与 W3C `traceparent`，设置 `AGENT_BODY_LOG_FORMAT=json` 可启用单行 JSONL 结构化日志输出。

---

## 实时会话活动（Active Session Live View · Phase 87）

Web 驾驶舱左侧导航「**⚡ 实时会话活动**」用于实时观测当前 TTL 窗口（默认 60s）内在线的 Agent 与 SubAgent 会话：

- **SSE 实时推送**：`GET /api/v1/sessions/stream?ttl_secs=60&limit=50` 每 500ms 增量 diff 推送 `snapshot` / `delta` / `gone` 事件；离线降级/快照接口为 `GET /api/v1/sessions/active`。
- **父子会话树与状态着色**：主会话与 SubAgent（通过 `parent_session_id` 识别）自动缩进成树；绿色表示活跃（`active`）、灰色表示空闲（`idle`）、红色高亮表示最近 10s 存在失败/拦截事件（`error`）。
- **调用流与水位徽章**：每张会话卡片展示 `agent_id`、`session_id`、`client`、`elapsed_secs`、MCP/Hook 计数、上下文水位（`Normal`/`Compact`/`Emergency`/`Unknown`）以及可折叠的最近 20 条调用流日志。
- **一等公民对齐**：
  - CLI：`agent-body body sessions [--ttl-secs 60] [--limit 50] [--json]`
  - MCP：`body_ops_state(action="sessions", ttl_secs=60, limit=50)`（兼容 `body_state`，不额外增加 MCP 工具数，保持 47 个）


## Phase 88：工具耗时画像 Top-N 与跨 Agent P95 趋势

在 Phase 87 实时会话活动的基础上，Phase 88 引入了原生的工具级性能分析面板，聚合每次调用的频率、错误率与分位数延迟，让 Agent 执行路径的性能瓶颈一眼可见。

### 新增 HTTP 端点

```
GET /api/v1/sessions/tool-stats   # 兼容别名 /api/v1/sessions/statements
  ?window_secs=3600   # 统计窗口（秒），默认 3600
  &top_n=10           # 返回最慢 Top-N 工具，默认 10
  &buckets=8          # 趋势时间桶数，默认 8
  &sort_by=p95        # 排序字段：p95 | total | calls | errors
```

返回 JSON 结构 `SessionStatementsReport`：

| 字段 | 说明 |
|---|---|
| `generated_at` | 报告生成时间（ISO 8601） |
| `window_secs` | 统计窗口（秒） |
| `sort_by` | 排序字段（`p95` / `total` / `calls` / `errors`） |
| `total_events` | 窗口内纳入统计的总事件数 |
| `top_slow_tools` | `ToolStatRow[]` — 慢工具 Top-N |
| `agent_p95_trends` | `AgentP95Trend[]` — 跨 Agent P95 时序趋势 |

**ToolStatRow 字段**：`tool_key`（`category:tool_name`）、`category`、`tool_name`、`calls`、`error_count`、`error_rate_pct`、`total_time_ms`、`mean_time_ms`、`min_time_ms`、`max_time_ms`、`p95_time_ms`、`p99_time_ms`、`stddev_time_ms`、`total_out_bytes`、`agents_used`、`last_seen_at`

**AgentP95Trend 字段**：`agent_id`、`client`、`total_calls`、`error_count`、`mean_time_ms`、`p50_time_ms`、`p95_time_ms`、`max_time_ms`、`buckets`（时间分桶 `{ bucket_start, calls, errors, p95_ms, mean_ms }` 数组）、`trend_direction`（`improving` / `degrading` / `stable` / `insufficient`）、`delta_pct`

### ActiveSessionRow 新增字段

| 字段 | 说明 |
|---|---|
| `p95_elapsed_ms` | 该会话窗口内工具调用耗时 P95（毫秒） |
| `slowest_tool` | 最慢工具名称 |
| `slowest_tool_ms` | 最慢工具单次耗时（毫秒） |

### Web UI

活跃会话视图底部新增两个卡片区：

1. **慢工具 Top-N 表格**（`#statements-tools-table`）：展示 `tool_key`、调用次数、错误数、P50/P95/P99 延迟、总耗时；支持窗口时长和排序字段切换。
2. **跨 Agent P95 趋势卡片**（`#agent-trend-grid`）：每个 Agent 一张卡片，含 SVG Sparkline + 趋势徽章（`improving 📉` / `degrading 📈` / `stable ➡️` / `—`）。

### CLI

```bash
# 表格模式（默认，兼容别名 statements）
agent-body body tool-stats --window-secs 3600 --top-n 10 --sort-by p95

# JSON 输出（供脚本消费）
agent-body body tool-stats --window-secs 7200 --top-n 5 --buckets 12 --json
```

### MCP

`body_state` 工具新增 `action="tool_stats"` 分支（兼容别名 `"statements"`），支持参数：

| 参数 | 类型 | 默认 | 说明 |
|---|---|---|---|
| `window_secs` | integer | 3600 | 统计窗口（秒） |
| `top_n` | integer | 10 | 慢工具 Top-N 数量 |
| `buckets` | integer | 8 | 趋势时间桶数 |
| `sort_by` | string | `"p95"` | 排序字段 |

> [!NOTE] 本 Phase 零新增 SQLite 表（维持 28 张）、零新增 Cargo 依赖、历史基线为 43 工具（当前 `v1.5.1` 为 **47**）。

## Phase 89：会话维度 Top-N 排行 + 实时洞察诊断

Phase 87 解决「谁在跑」、Phase 88 解决「工具/Agent 维度谁慢」，但实时会话活动本身仍是一张**平铺的卡片列表**——没有排名、没有结论。Phase 89 补上第三块拼图：**会话维度排行** + **确定性洞察** + **可复算健康分**，形成完整的运行态瓶颈诊断闭环。

### 新增 HTTP 端点

```
GET /api/v1/sessions/dashboard
  ?ttl_secs=60   # 统计窗口（秒），默认 60
  &limit=50      # 纳入统计的会话上限，默认 50
  &top_n=5       # 每个维度榜单条数，默认 5
```

返回 JSON 结构 `SessionDashboard`：

| 字段 | 说明 |
|---|---|
| `window_secs` / `generated_at` | 统计窗口 / 生成时间 |
| `total_sessions` / `active_sessions` / `idle_sessions` / `error_sessions` / `stalled_sessions` | 会话状态分布 |
| `total_events` / `total_errors` | 窗口内事件与失败总数 |
| `health` | `SessionHealthScore`：`score`（0~100）、`formula`（计分公式）、`deductions[]`（实际扣分明细） |
| `rankings` | `SessionRankBoard[]` — 5 个维度的 Top-N 榜单 |
| `insights` | `SessionInsight[]` — 洞察结论列表 |

**SessionRankEntry 字段**：`rank`、`session_id`、`agent_id`、`client`、`status`、`metric_value`、`metric_label`、`event_count`、`mcp_calls`、`error_count`、`p95_elapsed_ms`、`est_tokens`、`idle_secs`、`elapsed_secs`、`slowest_tool`、`watermark`

**SessionInsight 字段**：`rule_id`（S0~S8）、`severity`（`critical` / `warn` / `info`）、`title`、`evidence`（带数字的证据）、`prescription`（处置处方）、`scope`、`refs[]`

### 排行维度

| dim | 排序依据 | 回答的问题 |
|---|---|---|
| `slowest` | 会话 P95 耗时 | 谁跑得慢 |
| `busiest` | 事件数 | 谁最忙 |
| `errors` | 失败/阻断数 | 哪里在报错 |
| `stalled` | 距最近事件的静默时长 | 谁卡住了 / 疑似僵尸 |
| `tokens` | 估算 Token | 谁在烧上下文 |

### 洞察规则

| ID | 标题 | 触发条件 | severity |
|---|---|---|---|
| S0 | 当前窗口无活跃会话 | 窗口内无任何会话 | info |
| S1 | 会话停滞疑似阻塞 | 静默时长 ≥ `max(30s, 窗口/2)` | warn |
| S2 | 单工具耗时高度集中 | 单工具占总耗时 ≥ 40% 且总耗时 ≥ 200ms | warn |
| S3 | 错误集中于某 Agent | 某 Agent 错误率 ≥ 30% 且错误数 ≥ 3 | critical |
| S4 | 上下文水位告警 | 存在 Emergency 水位会话（Compact ≥ 2 降级为 warn） | critical |
| S5 | 延迟趋势恶化 | Agent 后半段 P95 较前半段恶化 ≥ 15%（样本 ≥ 6 且绝对劣化 ≥ 10ms，避免毫秒级抖动误报） | warn |
| S6 | SubAgent 扇出 | 单父会话挂载 ≥ 3 个子会话 | info |
| S7 | 长时会话持续运行 | 运行时长 ≥ 1800s 且事件数 ≥ 20 | info |
| S8 | 会话吞吐偏低 | 事件数 ≥ 5 且平均事件间隔 ≥ 10s | info |

> [!TIP] 全部结论由确定性规则与统计指标推导（无 LLM-as-judge），阈值集中在 `SessionInsightThresholds`，可一处调整全局生效。

### Web UI

活跃会话视图**顶部**新增「🏆 会话排行 Top-N & 💡 实时洞察」面板：

1. **KPI 行**：会话总数 / 活跃 / 错误会话 / 停滞会话 / 健康分（悬停显示计分公式与扣分明细）/ 洞察条数；
2. **排行表**（`#dashboard-rank-box`）：维度 Tab 切换（最慢 / 最忙 / 错误 / 停滞 / Token），列出名次、会话与 Agent、客户端、主指标、事件数、失败数、P95、静默时长、水位；
3. **洞察卡片**（`#dashboard-insights-box`）：每条含规则徽章（S3/critical 红、S1/warn 橙、S6/info 蓝）、标题、**证据**、**处方**与关联实体徽章；
4. 底部「查看会话仪表盘完整 JSON」抽屉，供专家复核。

实时性：SSE `snapshot` 消息内直接附带仪表盘，其后每约 5s 推送一条 `{"type":"dashboard"}` 消息，**复用同一批审计事件、不产生额外查询**；SSE 不可用时前端降级为 5s 轮询 `/api/v1/sessions/dashboard`。

### CLI

```bash
# 表格模式（默认）：健康分 + 5 个榜单 + 洞察清单
agent-body body dashboard --ttl-secs 60 --top-n 5

# JSON 输出（供脚本/Agent 消费）
agent-body body dashboard --ttl-secs 300 --top-n 10 --json
```

### MCP

`body_state` 工具新增 `action="dashboard"` 分支，支持参数：

| 参数 | 类型 | 默认 | 说明 |
|---|---|---|---|
| `ttl_secs` | integer | 60 | 统计窗口（秒） |
| `limit` | integer | 50 | 纳入统计的会话上限 |
| `top_n` | integer | 5 | 每个维度榜单条数 |

> [!NOTE] 该仪表盘能力本身零新增 SQLite 表（Phase 89 历史基线为 28 张；当前全库为 **33 张**：`27` 张实表 + `6` 张 FTS5 虚表）、零新增 Cargo 依赖、当前全量 **47** 个原生 MCP 工具；且仪表盘复用 SSE 已拉取的审计事件，**不新增 SQL 查询**。

---

## 9. 活体治理交互工作台（Living Governance & Self-Healing · 2026-12）

在既有 12 大顶层视图与 16 大功能工作台基础上，Web UI 2.0 全面暴露 **活体治理九大核心特色**、**记忆血缘与品质治理（`v1.3.0`）**、**终局罗盘 v2 产品自进化可观测性体检台（`evolution_obs` / `v2_endgame`）** 与 **跨大脑主权效能账本 (`sovereign_ledger`)**，与 CLI、`body_state` **105 个 action** 保持 1:1:1 语义对等；其中**手工事实录入**（`07_fact_manual.js`）、**冲突记忆覆盖/巡检**（`08_memory_override.js`）、**记忆血缘/品质治理**（`09_memory_governance.js`）、**终局罗盘 v2 体检台**（`05_body.js` · `🧭 终局罗盘 v2 · 产品自进化可观测性（B/C/A 护城河 + Layer 0 护栏）`）与**跨大脑主权护城河账本**（`03_locks_eco_gov.js` · 治理 → Hooks 运维）提供独立 WebUI 交互面板，**Shadow A/B** 面板（`05_body.js`）内置多维协变量分层切片表 (`by_stratum`) 与 Simpson 混杂反转告警横幅，其余治理能力当前通过 REST API 暴露（供脚本与自动化工作台调用）：

| 治理能力 | 交互形态 | Web UI / API 入口 | 等价 CLI | 等价 MCP `body_state` action |
|---|---|---|---|---|
| **记忆血缘与品质治理 (`v1.3.0`)** | **WebUI + REST** (`09_memory_governance.js`) | `GET /api/v1/memories/{detail,quality}` · `POST /api/v1/memories/{boost,downweight,govern}` | `agent-body memory {detail,quality,boost,downweight,govern}` | `memory_detail` / `memory_quality` / `memory_boost` / `memory_downweight` / `memory_govern` |
| **错误记忆分级降级与熔断** | REST-only | `GET /api/v1/memories/demoted` · `POST /api/v1/memories/:id/demote` · `restore` | `agent-body memory demote/restore/demoted` | `memory_demote` / `memory_restore` / `memory_demoted` |
| **冲突记忆原子权威覆盖** | **WebUI + REST** (`08_memory_override.js`) | `GET /api/v1/memories/conflicts` · `POST /api/v1/memories/override` | `agent-body memory conflicts/override` | `memory_conflicts` / `memory_override` |
| **内容级切片与多模态语义元数据** | **WebUI + REST** (`07_fact_manual.js`) | `GET/POST/DELETE /api/v1/assets/segments` | `agent-body asset segments` · `fact manual segment` | `asset_segments` / `fact_segment_upsert` / `fact_segment_delete` |
| **事实层手工录入与认识论反馈** | **WebUI + REST** (`07_fact_manual.js`) | `POST /api/v1/facts/manual/asset` · `GET/POST/DELETE /api/v1/facts/{nodes,edges}` · `POST /api/v1/facts/edges/feedback` | `agent-body fact manual {asset,segment,node,edge,edge-feedback,...}` | `fact_asset_upsert` / `fact_node_*` / `fact_edge_*` (共 10 个，含 `fact_edge_feedback`) |
| **SKILL 冷库托管与真实按需唤醒** | REST-only | `GET /api/v1/skills/audit` · `POST /api/v1/skills/{vault/park,vault/restore,wake,unstage}` | `agent-body skill {audit,vault-park,vault-restore,wake,unstage}` | `skill_audit` / `skill_vault_park` / `skill_vault_restore` / `skill_wake` / `skill_unstage` |
| **多 Agent 沉淀资产 4D 碰撞防重** | REST-only | `GET /api/v1/ecosystem/{artifacts,collisions}` · `POST /api/v1/ecosystem/{artifacts/sync,check-create,promote}` | `agent-body skill {artifacts,collisions,check-create,promote-canonical}` | `artifacts_sync` / `artifacts_collisions` / `artifact_check_create` / `artifact_promote_canonical` |
| **任务后临时实证环境回收账本** | REST-only | `GET/POST /api/v1/sessions/:id/resources` · `POST /api/v1/sessions/:id/reclaim` | `agent-body body session {resources,register-resource,reclaim}` | `session_resources` / `session_register_resource` / `session_reclaim` |
| **6D 反熵增巡检与自纠错** | REST-only | `GET /api/v1/feedback/anti-entropy` · `POST /api/v1/feedback/anti-entropy/repair` | `agent-body feedback anti-entropy [--repair]` | `anti_entropy_report` / `anti_entropy_repair` |
| **终局罗盘 v2 (`evolution_obs` / `v2_endgame`)** | **WebUI + REST** (`05_body.js`) | `GET /api/v1/body/evolution?window=7d&history=10` · `POST /api/v1/body/evolution/snapshot` (`L1Autonomic`) | `agent-body body evolution [--window 7d] [--snapshot] [--history 10] [--json]` | `evolution_obs` / `evolution_snapshot`（`dev`/`ops`/`full`） |
| **跨大脑主权效能与护城河账本** | **WebUI + REST** (`03_locks_eco_gov.js`) | `GET /api/v1/body/sovereign-ledger?client=&latest=` · `GET /api/v1/hooks/token-audit?client=&sovereign=1` | `agent-body hooks token-audit --client all --latest 12 --sovereign` | `sovereign_ledger` |
| **FDE 岗位建档与企业资产录入 (`RFC 31`)** | **WebUI + REST** (`10_fde_roles.js` + `13_fde_onboarding.js`) | `GET/POST /api/v1/body/roles` · `GET/POST /api/v1/body/roles/:id/assets` · `POST /api/v1/body/roles/:id/{ingest,exam,promote,switch,recall-xray}` · `GET/POST .../graph` · `GET .../{acceptance-report,gaps}` | `agent-body body role {init,ingest,exam,promote,list,switch,report,gaps}` | `role_init` / `role_asset_upsert` / `role_ingest` / `role_exam` / `role_promote` |
| **治理与证据面板 (`Wave 3–5`)** | **WebUI + REST** (`05_body.js` · 只读聚合) | `GET /api/v1/body/{feature-scorecard,receipts,idempotency,sagas,change-window,delegations}` | `agent-body body {evolution --features,receipt,idempotency-list,saga-list,change-window,delegation-list}` | `body_governance` / `body_ops_state` / `body_handoff` |
| **数字员工花名册、偏离雷达、360 考评校准与 HITL 审批 (`RFC 32/34/35`)** | **WebUI + REST** (`11_workforce.js` + `12_workforce_fleet.js` + `14_workforce_reviews.js`) | `GET/POST /api/v1/body/employees` · `GET /api/v1/body/employees/{fleet,calibration[?rubric=&card=],:id,:id/kpi,:id/risks,:id/reports,:id/reviews}` · `POST .../{hitl-propose,reports(cadence=monthly),reviews,reviews/self,reviews/peer,reviews/manager}` · `GET /api/v1/body/approvals/pending` · `POST /api/v1/body/approvals/decide` | `agent-body body emp {list,kpi,okr,report,fleet,sweep,review-start,review-self,review-peer,review-manager,review-list,calibration [--rubric ID] [--rubric-file TOML] [--im-card feishu|dingtalk]}` | `emp_*` / `approval_decide` |
| **意识觉醒与自动逆熵工作台（第 7 涌现中枢 · `RFC 42`）** | **WebUI + REST**（`18_consciousness.js` · 顶栏 F(t) 药丸 · 演示舞台第 8 幕「意识觉醒」） | `/api/v1/body/awaken/*`（status / pulse / stream / drivers / settle 等；写操作同样强制 `[web].auth_token` Bearer） | `agent-body body awaken {status,pulse,run,settle,stream,drivers}`；0-Token 自由能仪表、意识流时间线、驱动 SHA-256 钉扎面板与反反刍核验结案表单 |

> [!TIP] WebServer 在 `feedback/anti-entropy` 路由上直连 `Storage` 实例执行 6D 全量扫描与修复，避免跨进程重复建连；所有写操作均强制执行统一 `[web].auth_token` Bearer 鉴权、`policy_guard` PDP `L1/L2/L3` 策略门禁、`X-Trace-Id` 审计留痕、`Content-Security-Policy` 响应头与 `application/json` 契约。Wave 8 起：空库首屏仅按需加载 `/api/v1/body/issues/candidates`（消除未鉴权 `401` 控制台噪声），拓扑空态给出 `asset scan` Day-1 指引，HITL 队列卡片呈现风险徽标 / `payload_sha256` / 过期时间并支持 5s 二次确认，HR 空库 `review_coverage_pct` 诚实展示 `N/A (0/0)`。写副作用接口推荐使用幂等清晰的 `POST /api/v1/ecosystem/artifacts/sync` 与 `POST /api/v1/links/mermaid`（`{"discover_semantic":true}`）；遗留 `GET /api/v1/ecosystem/artifacts?sync=true|1|yes` 与 `GET /api/v1/links/mermaid?discover_semantic=true|1|yes` 暂保留向后兼容（同样强制 Bearer 鉴权与 PDP 门禁）并附加 `Deprecation: true` / `Warning` / `Link` 响应头。此外 `POST /api/v1/sessions/:id/reclaim` 会拒绝相互矛盾的 `{"apply":true,"dry_run":true}`（返回 `400 Bad Request`），`POST /api/v1/benchmark/run` 在 SLA/质量门禁未通过时返回 `422 Unprocessable Entity`。

---

## 附录 A：REST 路由对账补齐表（v1.7.2，由 `src/web` 路由表逐条核对）

> 前文各章按功能叙述了主要端点；本表补齐其余已注册但此前未列出的 `/api/v1/*` 路由，按 `scripts/evolution_manifest.py` 的 `Check M` 与源码 `Method::X, "/path"` 路由表双向对账（新增路由而未登记于本手册会使门禁失败）。写端点一律要求 `Authorization: Bearer <auth_token>`；未配置 `auth_token` 时写请求返回 `403`，令牌缺失或错误返回 `401`。各端点字段以 `agent-body mcp-schema` / 对应 `body_state` action 的 schema 实测为准。

| 方法 | 路径 | 分类 |
|---|---|---|
| `GET` | `/api/v1/body/issues/draft` | Issue 自进化飞轮 |
| `POST` | `/api/v1/body/issues/mark` | Issue 自进化飞轮 |
| `POST` | `/api/v1/body/issues/submit` | Issue 自进化飞轮 |
| `GET` | `/api/v1/facts/port-check` | 事实图谱查询 |
| `GET` | `/api/v1/facts/query` | 事实图谱查询 |
| `POST` | `/api/v1/locks/acquire` | 协作锁 |
| `POST` | `/api/v1/audit/export` | 审计 |
| `GET` | `/api/v1/audit/summary` | 审计 |
| `GET / POST` | `/api/v1/body/perf/awr` | 性能剖析与调优 |
| `DELETE / POST` | `/api/v1/body/perf/delete` | 性能剖析与调优 |
| `GET / POST` | `/api/v1/body/perf/report` | 性能剖析与调优 |
| `POST` | `/api/v1/body/perf/snapshot` | 性能剖析与调优 |
| `POST` | `/api/v1/body/perf/tune` | 性能剖析与调优 |
| `GET` | `/api/v1/body/awaken/drivers` | 意识觉醒 / 逆熵（RFC 42） |
| `POST` | `/api/v1/body/awaken/pulse` | 意识觉醒 / 逆熵（RFC 42） |
| `POST` | `/api/v1/body/awaken/run` | 意识觉醒 / 逆熵（RFC 42） |
| `POST` | `/api/v1/body/awaken/settle` | 意识觉醒 / 逆熵（RFC 42） |
| `GET` | `/api/v1/body/awaken/status` | 意识觉醒 / 逆熵（RFC 42） |
| `GET` | `/api/v1/body/awaken/stream` | 意识觉醒 / 逆熵（RFC 42） |
| `POST` | `/api/v1/body/employees/fleet/sweep` | 数字员工生命周期 / 评审 / 影子模式 |
| `POST` | `/api/v1/body/ab-compare` | 本体稳态与治理（`body_state`） |
| `GET` | `/api/v1/body/ab-report` | 本体稳态与治理（`body_state`） |
| `GET` | `/api/v1/body/branches` | 本体稳态与治理（`body_state`） |
| `GET` | `/api/v1/body/change-window` | 本体稳态与治理（`body_state`） |
| `GET` | `/api/v1/body/checkpoints` | 本体稳态与治理（`body_state`） |
| `GET` | `/api/v1/body/delegations` | 本体稳态与治理（`body_state`） |
| `GET` | `/api/v1/body/envelope` | 本体稳态与治理（`body_state`） |
| `POST` | `/api/v1/body/heal` | 本体稳态与治理（`body_state`） |
| `GET` | `/api/v1/body/peers` | 本体稳态与治理（`body_state`） |
| `POST` | `/api/v1/body/resume` | 本体稳态与治理（`body_state`） |
| `GET` | `/api/v1/body/sagas` | 本体稳态与治理（`body_state`） |
| `GET` | `/api/v1/body/vitals` | 本体稳态与治理（`body_state`） |
| `GET` | `/api/v1/ecosystem/service-check` | 生态服务自检 |
| `GET` | `/api/v1/mesh/facts` | 联邦 Mesh（需 token 与 peer_scopes） |
| `GET` | `/api/v1/mesh/graph` | 联邦 Mesh（需 token 与 peer_scopes） |
| `POST` | `/api/v1/mesh/transfer` | 联邦 Mesh（需 token 与 peer_scopes） |
| `POST` | `/api/v1/memories/boost` | 记忆治理 |
| `GET` | `/api/v1/memories/detail` | 记忆治理 |
| `POST` | `/api/v1/memories/downweight` | 记忆治理 |
| `POST` | `/api/v1/memories/govern` | 记忆治理 |
| `GET` | `/api/v1/memories/quality` | 记忆治理 |
| `POST` | `/api/v1/memory` | 记忆治理 |
| `GET` | `/api/v1/memory/search` | 记忆治理 |
| `POST` | `/api/v1/asset/scan` | 资产（兼容别名） |
| `GET` | `/api/v1/asset/search` | 资产（兼容别名） |
| `GET` | `/api/v1/hooks/read-ledger/cross-session` | 跨会话读账本 |
| `POST` | `/api/v1/hooks/read-ledger/cross-session/prune` | 跨会话读账本 |
| `GET` | `/api/v1/status` | 运行状态 |
| `GET` | `/api/v1/auth/whoami` | 鉴权 |

### 鉴权补充（`v1.7.2` 起）

- **HITL 审批 SoD**：`approval_decide`（含 REST 审批端点）在静态 `--auth-token` 模式下，除 Bearer 外还必须配置环境变量 `AGENT_BODY_APPROVER_TOKEN` 并在请求头携带 `X-Agent-Body-Approver-Token`，否则返回 `403`；审批记录中的真实 `requested_by` 与审批人不得相同（职责分离）。OIDC/SSO 模式下沿用 IdP 角色映射。
- **协作锁释放**：REST 释放路径校验持有者 `session_id`，跨会话释放被拒绝（`force` 默认关闭且受 PDP 管控）。
- **联邦 Mesh**：`/api/v1/mesh/*` 的 6 个端点要求 token，并在配置了 `peer_keys` / `peer_scopes` 时校验对端范围；`X-Body-Node` 头在已配置 `peer_keys` 时不可被伪造。
