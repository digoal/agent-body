# 09 — 模块化Agent 本体演进路线图 (Modular Roadmap)

> Agent Body 产品设计 · 交付件 9/9  
> 版本: v2.0 · 编制: 联合创始人 (digoal德哥 & Antigravity) · 日期: 2026-11-15  
> 战略方向: **事实图谱为基石护城河 · 偏好规约为协作准则 · 记忆模块开放插拔成熟生态**

---

## 一、战略路线全景总览 (Overview)

```mermaid
gantt
    title Agent Body (Agent 本体) 演进路线图
    dateFormat  YYYY-MM-DD
    section Phase 1: 事实图谱核心 (核心护城河)
    工具能力语义注解库 (Capability Graph)       :active, p1_1, 2026-11-16, 10d
    内核级进程与网络端口无噪拓扑 (/proc)         :active, p1_2, 2026-11-20, 7d
    Systemd 服务依赖与 Crontab 偷跑探测网络     :p1_3, 2026-11-25, 8d
    源码工程(CodeGraph)与本地资料库编目         :p1_4, 2026-11-28, 7d
    只读语义问答接口 (body_fact_query)       :p1_5, 2026-12-02, 6d
    section Phase 2: 偏好规约与自演化 (协作灵魂)
    放置引擎 2.0 (多级规则/意图推导/命名)       :p2_1, 2026-12-08, 8d
    工程操作习惯与安全真实性门禁规约           :p2_2, 2026-12-14, 6d
    人工纠偏行为捕获与规则自演化器             :p2_3, 2026-12-18, 10d
    section Phase 3: 可插拔记忆与生态集成
    Memory Provider SPI 抽象设计                :p3_1, 2026-12-28, 6d
    内置轻量引擎 (SQLite FTS5 + Local Embed)   :p3_2, 2027-01-02, 6d
    成熟开源生态适配器 (Mem0 / Letta / PowerCtx):p3_3, 2027-01-08, 12d
    section Phase 4: 终极形态与全局协同
    按需情境自适应组装 (事实+偏好+记忆)         :p4_1, 2027-01-20, 8d
    宿主事件常驻守护总线与轻量 TUI/CLI 全景     :p4_2, 2027-01-26, 10d
```

---

## 二、四大阶段里程碑详述

### 【Phase 1: 宿主机事实图谱核心（Host Reality Graph Core）】—— 铸就绝对护城河
> **目标**：彻底消除 Agent 对宿主机物理世界的“全盲”状态。提供零幻觉、带语义注解的只读事实接口。  
> **核心原则**：不写主观推断，只采集客观物理真理；不仅给物理路径，更给**工具能力语义**与**推荐用法**。

| 模块 | 核心任务与交付件 | 验收标准 (DoD) |
|------|----------------|----------------|
| **1. 工具能力语义注解库 (Capability Graph)** | • 扫描系统 `$PATH` 及已安装系统包；<br>• 内置 100+ 类实用工具的“能力知识库”（涵盖 PDF 解析、图像处理、音视频转码、JSON 处理、网络抓包、极速检索等）；<br>• 提炼常用命令的最佳实践参数（如 `pdftotext -layout`，`ffmpeg -c:v libx264`）。 | Agent 发起 `body_fact_query(type="capability", intent="处理 PDF 提取排版文字")`，秒级返回 `pdftotext`、物理路径、版本、推荐参数及备选工具。 |
| **2. 运行时进程与网络拓扑 (/proc & Ports)** | • 基于 Linux `/proc` 文件系统与内核网络套接字微秒级扫描；<br>• 过滤系统内核底噪（`kworker` 等），专注应用进程；<br>• 端口反查：PID、完整执行命令行、Cwd 工作目录、运行时间、监听 IP。 | 询问“8080 端口被谁占了”，准确返回占用进程的 PID、命令行和工作目录；起服务前调用 `body_port_check` 实现冲突预警。 |
| **3. 系统自动化依赖网络 (Systemd & Cron)** | • 解析 `/etc/systemd/system/` 单元文件的 `ExecStart`、`EnvironmentFile`、`WorkingDirectory`；<br>• 扫描系统级与用户级 `crontab` 任务（识别何时跑、跑哪个脚本、输出到何处）；<br>• 建立“配置文件 -> 服务”的依赖双向边。 | Agent 问“改了某个 config 会影响哪个后台服务”，能指出依赖它的 systemd 服务；能列出所有“偷跑的 cron 任务”。 |
| **4. 源码库与本地资料编目 (Code & Assets)** | • 自动发现 `/root/new/src`、`/root/new/work` 下的 Git 仓库；<br>• 检测仓库是否存在 `.codegraph`，提示 Agent 优先调用 codegraph；<br>• 编目 `/root/new/note/` 权威网站清单与离线知识库。 | Agent 问“本地有哪些数据库源码或参考资料”，Agent 本体直接返回已克隆项目列表、代码地图就绪状态与权威清单路径。 |
| **5. 统一只读查询接口 (Read-Only API)** | • 实现 `body_fact_query`、`body_port_check`、`body_automation_map` 原生 MCP 工具；<br>• 严格只读，零破坏性，单次查询延迟 < 50ms。 | 在 Claude / Cursor / Antigravity 中挂载 MCP，均能流畅调用且回答零幻觉。 |

---

### 【Phase 2: 偏好模块深度化与纠偏自演化（Preference & Governance）】—— 协作灵魂
> **目标**：解决“用户偏好把文件放哪”、“用户偏好遵守什么工程习惯”，实现人机默契，杜绝地皮污染。  
> **核心原则**：规范是活的，从用户的纠正行为中自主学习进化。

| 模块 | 核心任务与交付件 | 验收标准 (DoD) |
|------|----------------|----------------|
| **1. 放置规则引擎 2.0 (Placement Engine)** | • 支持基准物理路径规约（`/root/new/shared_proj`, `/root/new/skills`, `/root/new/tmp` 等）；<br>• 引入意图打分与模糊匹配；<br>• 自动执行命名规范校验（小写、下划线、禁止非法字符）。 | Agent 请求放置建议时，根据其任务意图推荐符合用户偏好的绝对路径与命名规范。 |
| **2. 工程操作习惯规约 (Conventions)** | • 固化用户工程习惯：有 `.codegraph` 优先用 CodeGraph，禁止全盘 `grep`；<br>• 写入技术文档时强制数据源溯源，禁止捏造数字；<br>• 时区强制统一为北京时间（Asia/Shanghai）。 | 在 brief 和放置建议中主动附加工程规范提醒，形成统一协作纪律。 |
| **3. 纠偏自演化学习器 (Rule Learner)** | • inotify 监听 Agent 产生文件的后续移动与重命名行为；<br>• 识别“Agent 放在 A，用户移动到 B”的纠偏模式；<br>• 自动提炼新规则草案，更新偏好规则库。 | 当用户多次纠正某一类文件位置后，Agent 本体自动沉淀为新规则，后续 Agent 咨询时直接应用新偏好。 |

---

### 【Phase 3: 记忆模块可插拔架构与生态集成（Pluggable Memory）】—— 生态共赢
> **目标**：绝不重复发明轮子，开放拥抱成熟开源记忆生态（Mem0, Letta, PowerContext, Zep 等）。  
> **核心原则**：统一接口 SPI，开箱自带轻量默认实现，一行配置无缝外挂第三方。

| 模块 | 核心任务与交付件 | 验收标准 (DoD) |
|------|----------------|----------------|
| **1. Memory Provider SPI 抽象** | • 在 Rust 核心中抽象 `MemoryProvider` Trait；<br>• 统一 `search`、`store`、`get_context`、`evict` 契约；<br>• 保证上层 MCP 工具与具体记忆实现彻底解耦。 | 无论底层是 SQLite 还是外部服务，上层统一调用 `body_memory_search` / `body_memory_store`。 |
| **2. 内置轻量引擎 (Built-in Local Provider)** | • 基于 SQLite FTS5 + 本地 Ollama/微型 Embedding；<br>• 支持 BM25 + 向量 RRF 混合重排序；<br>• 零外部网络依赖，单机开箱即用。 | 在无任何外部服务时，Agent 本体自包含完成跨会话关键决策沉淀与检索。 |
| **3. 成熟开源适配器 (Ecosystem Adapters)** | • **Mem0 Adapter**: 桥接 Mem0 REST API，享受工业级事实提取与用户画像；<br>• **Letta Adapter**: 桥接 Letta 核心与归档记忆；<br>• **PowerContext Adapter**: 桥接针对本地工程优化的上下文体系。 | 在 `config.toml` 中配置 `provider = "mem0"`，透明切换到 Mem0 服务，无需修改 Agent 客户端。 |

---

### 【Phase 4: 终极形态与全局协同（Unified Agent Body Engine）】—— 智能中枢
> **目标**：事实、偏好、记忆深度交融，成为 Agent 在 Linux 宿主机上不可或缺的智能中枢。

| 模块 | 核心任务与交付件 | 验收标准 (DoD) |
|------|----------------|----------------|
| **1. 自适应情境组装 (Adaptive Context Injection)** | • 在 Agent 开工时，根据任务意图动态从“事实图谱 + 偏好规约 + 记忆经验”中提取 Top-K 精准上下文；<br>• 严格控制 Prompt 体积（< 1500 tokens），防止上下文污染。 | 开工一次调用 `body_brief`，Agent 立即获得当前机器最相关的事实、偏好与避坑经验。 |
| **2. 常驻守护总线与自动化巡检 (Daemon & Bus)** | • systemd 常驻守护，常驻内存 < 30MB，CPU 空闲 < 0.5%；<br>• inotify 变更事件流自动维护事实图谱更新；<br>• 孤儿进程诊断与临时文件 TTL 定时回收。 | 系统长期运行无内存泄漏，临时文件不堆积，图谱随物理环境实时保鲜。 |
| **3. 全景可视化 CLI / TUI** | • 提供 `agent-body tui` / `agent-body status`；<br>• 终端一屏展示：事实图谱节点数、活跃端口、偏好规则、记忆连接状态。 | 开发者随时在终端输入命令，直观查看 Agent 本体对宿主机的全景认知状态。 |

---

## 三、各阶段实施原则（先设计、先规约、后代码）

1. **先规约、后代码**：每一个子模块实施前，必须先定义好数据 Schema 与接口契约；
2. **零破坏、纯只读事实**：事实图谱模块严禁对宿主机产生任何副作用操作，保障绝对安全；
3. **分层验证、可复现落地**：每个阶段均设立明确可测量的 DoD，并在宿主机上实操验证。

---

## 四、连接器边界与 v2.0 战略路线图（Honest Connector Boundary）

为避免将“离线夹具 / 适配器模板”误读为“生产级企业 SaaS 直连”，明确划分当前边界与 RFC 38（Wave 1–4）落地现状：

- **已落地（Current · 含 RFC 38）**：
  - `agent-body audit siem-export`：从 `siem_outbox` 导出标准 **JSONL** / **OTLP-JSON**（`resourceLogs`/`scopeLogs`/`logRecords`），并支持 `--output` 落盘与 `--webhook-url`（HTTP/HTTPS POST，含 URL/CRLF 校验与超时控制）推送；
  - 规范审计 `siem_outbox` 投影与 `audit verify` 校验闭环；
  - 本地 WebUI / REST / SSE 控制面与 `emp card` + `shift handover` 本地协作流；
  - **外部 OIDC / SSO 身份集成（RFC 38 Wave 1）**：支持 EdDSA JWKS / HS256 JWT、RFC 7662 Token Introspection、UserInfo 端点与加密级 SoD `decided_by` 绑定（`GET /api/v1/auth/whoami`）；
  - **双向 IM 审批网关（RFC 38 Wave 2）**：基于 `contrib/workforce_hr_adapter` + `src/web/im_gateway.rs` 实现飞书 / 钉钉 / Slack 卡片投递、回调验签与幂等回执（`body approval-dispatch`、`POST /api/v1/connectors/im/dispatch`、`POST /api/v1/connectors/im/callback/{feishu|dingtalk|slack}`）；
  - **多节点 HA 控制面（RFC 38 Wave 3）**：基于原子文件 CAS + `coordination_locks` 租约与单调 `fencing_epoch` 实现主备选举、写请求转发/拒绝、主动让位与就绪探针（`mesh ha-status`、`mesh ha-step-down`、`GET /healthz`、`GET /readyz?role=leader`、`GET /api/v1/cluster/status`、`POST /api/v1/cluster/step-down`）；
  - **数字员工三视角闭环（RFC 40）**：面向 CEO（ROI 经济账、`team_goal_ref` 战略汇总、单脑集中度风险敞口）、HR（5 阶段人才漏斗、结构化 PIP 与 SoD 安全达标验真）与数字员工自己（零 Token 证据锚定自省、防幻觉校验、`body_brief` `<= 240 B` 承诺注入与下期履约核验），全栈对齐 CLI / MCP / REST / WebUI 三视角驾驶舱与 Prometheus 指标。
  - **全栈零 Token Issue 自进化飞轮 v2（RFC 41）**：8 类硬摩擦分类与分母基线统计、CLI 参数骨架与 MCP 60s fail-then-succeed 键名差采集、本地 `issue_flywheel_state` 冷却/静默/跨版本 `[Regression]` 账本、`<= 2 KiB` 隔离式 LLM 润色包、二次 Rust 隐私 fail-closed 验毒与 `gh` 去重提单器（默认 dry-run），全栈对齐 CLI / MCP / REST / WebUI `#body-issue-flywheel-card` 与 Prometheus 计数器。
- **诚实连接器边界（Honest Connector Boundary · Zero New Crates）**：
  - **OIDC / JWKS 签名算法**：在 **0 新增外部 Cargo 依赖** 约束下，离线 JWKS 原生验签支持 EdDSA 与 HS256；对于 RS256 / ES256 令牌，需自动回退至在线 RFC 7662 Introspection 或 UserInfo 端点完成校验；
  - **HA 租约后端验证面**：PostgreSQL / DuckDB / SQLite `coordination_locks` 适配器共享同一租约契约；仓内 E2E（`tests/cluster_ha_failover_e2e.rs`）基于 `shared_lease_file` 原子 CAS 模式完成故障切换实测；
  - **生产 IM 回调接入**：仓内已验证协议载荷、HMAC 验签与端到端闭环（`tests/im_approval_gateway_e2e.rs`）；接入生产飞书 / 钉钉 / Slack 双向审批需部署方提供公网 HTTPS 回调域名与平台应用凭证。
