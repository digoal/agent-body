# Agent Body — 7 项深度治理与架构升级需求台账 (`roadmap-deep-governance-7reqs.md`)

> **立项日期**：2026-12-19（Asia/Shanghai）
> **执行策略**：严格串行子代理执行（`req-engineer`），每完成一项经过验证并独立原子 `git commit`，支持断点续传。
> **工程红线**：零 Panic（生产代码禁 `.unwrap`/`.expect`）、零告警（`cargo rustc -D warnings` / `clippy`）、零新增三方 Crate 依赖（保持 `--locked`）、顶层模块 `27` 不变、原生 MCP 工具 `43` 不变、顶层 CLI 命令数不变、`StorageProvider` 核心方法 `66` 不变（新持久化能力走 `capabilities.rs` 窄能力 Trait）、`kernel/` 零改动。

---

## 一、进度总表（断点续传锚点）

| # | 需求主题 | 状态 | 核心改动文件 | 最小验收命令 | Commit |
|:---:|---|:---:|---|---|---|
| 1 | 错误记忆召回降级与熔断闭环 | ✅ 已完成 | `src/memory/demote.rs`, `src/storage/{schema,pg_schema,duckdb_schema}.sql`, `schema_reconcile.rs`, `sync_pipeline.rs`, `models.rs`, `{sqlite,pg,duckdb}_provider/memory.rs`, `hybrid.rs`, CLI/MCP/Web | `cargo test --lib memory::demote && cargo test --test schema_migration_regression && cargo test --test duckdb_integration` | `aaebe86` |
| 2 | 内容级切片与多模态语义元数据 | ✅ 已完成 | `src/scanner/{office_extract,semantic_chunks}.rs`, `asset_segments` 三端表, `AssetSegmentStore`, `ollama_annotator.rs`, `auto_sync.rs`, `asset_search/`, CLI/MCP/Web | `cargo test --lib scanner:: && cargo test --test multimodal_integration && cargo test --test duckdb_integration` | `441e2b3` |
| 3 | SKILL 按需唤醒真相审计与冷库按需注入 | ✅ 已完成 | `src/ecosystem/{skill_vault,skill_vault_fs}.rs`, `scanner.rs`, `router.rs`, `hooks/bridge_lifecycle.rs`, CLI/MCP/Web, `docs/manual/*` | `cargo test --lib ecosystem:: && cargo test --lib hooks:: && cargo test --test ecosystem_integration` | `d1c4ae8` |
| 4 | 同步实时 Write-Through 失效与读时校验屏障 | ✅ 已完成 | `src/hooks/{write_through,write_through_shell}.rs`, `bridge.rs`, `auto_sync.rs`, `src/scanner/asset_search/stat_barrier.rs`, `metadata.rs`, 文档校准 | `cargo test --lib hooks:: && cargo test --lib scanner:: && cargo test --test hooks_integration` | `0e3a282` |
| 5 | 多 Agent 沉淀资产统一治理与碰撞防重 | ✅ 已完成 | `src/ecosystem/{governance,governance_scan,governance_collision}.rs`, `agent_artifacts` 三端表, `ArtifactRegistryStore`, CLI/MCP/Web | `cargo test --lib ecosystem:: && cargo test --test schema_migration_regression && cargo test --test duckdb_integration` | `f53152a` |
| 6 | 任务后未清理实证环境与临时代码/文件回收 | ✅ 已完成 | `src/session/{ephemeral_ledger,ephemeral_ledger_capture,ephemeral_ledger_ops}.rs`, `hooks/bridge*.rs`, `env/gc.rs`, `daemon/scheduler.rs`, CLI/MCP/Web | `cargo test --lib session:: && cargo test --lib env::gc && cargo test --test hooks_integration` | `d0b59f7` |
| 7 | 活的元数据：抗熵增引擎与自纠错闭环 | ✅ 已完成 | `src/feedback/{anti_entropy,anti_entropy_ops,probes}.rs`, `stat_barrier.rs`, `metadata.rs`, `daemon/scheduler.rs`, CLI/MCP/Web | `cargo test --lib feedback:: && cargo test --test mcp_all_tools_e2e` | (本 commit) |

---

## 二、7 项原始需求与第一性原理架构决策

### 需求 1：错误记忆召回后降级，下次不再召回（要不要加字段？）

- **原始需求**：错误的记忆召回后，给这条记忆做降级，下次就不会召回，但得加一个字段来解决吗？
- **现状诚实审计**：`memories` 表已有 `status`、`weight`、`confidence`、`trust_level`、`contradiction_refs`、`access_count`、`last_verified_at`，但**缺少召回后负反馈降级/恢复的闭环接口**。
- **架构决策（加字段 vs 不加字段）**：
  - *方案 A（零 Schema 改动，复用 `trust_level='low'` / `status='outdated'`）*：虽可阻断默认召回，但造成语义混叠——无法区分「刚采集尚未核验的低信草稿」与「曾被召回且被事后证伪的错误记忆」，也丢失误召回次数、降级原因、降级时间戳，难以审计和平反恢复。
  - *方案 B（推荐，三端无损加 3 列）*：在 `memories` 表新增 `demote_count INTEGER NOT NULL DEFAULT 0`、`demote_reason TEXT`、`demoted_at TEXT`（0 新表、0 新核心 SPI）。一旦 `demote_count >= 1`，自动衰减 `weight` / `confidence`、取消 `pinned`、降为 `trust_level='low'`（`hard=true` 或 `demote_count >= 2` 时直接置 `status='outdated'`），并**在全部默认召回通道（`is_recallable()`、SQLite/PG/DuckDB FTS/Fuzzy SQL 下推、`HybridSearchEngine` 向量与 archived backfill、`MemoryManager::search`）强制过滤 `demote_count == 0`**；同时提供 `restore` 平反恢复通道。
- **验收标准**：命中召回 → `demote_memory` → FTS / Fuzzy / Hybrid / Vector / Backfill 全通道 0 召回 → `restore_memory` 后恢复可召回；老库无损迁移测试通过。

### 需求 2：内容层面与多模态意义层面元数据（依赖新表吗？依赖 LLM 吗？）

- **原始需求**：事实层面不仅仅细粒度到文件级，还可能要到内容层面，甚至到多模态文件的意义层面（例如图片、音频、视频、word 文档等等），得先分析他们的意义，再进行元数据的存储，便于召回。依赖新的表设计吗？依赖 LLM 来处理吗？
- **现状诚实审计**：
  - 纯文本仅以单块 `assets.content_text` 存文件级摘录；
  - `.docx` / `.pptx` / `.xlsx` 目前只统计 ZIP 页数/幻灯片数/表数及 `core.xml` 元信息，**没有抽取正文**；
  - PDF 摘录放在 `desc_kv.pdf_excerpt`，未回填 `content_text`；
  - 缺乏独立片段表承载分页/分节/分帧/时间码级定位与语义检索。
- **架构决策**：
  - **依赖新表吗？是的**。新增 `asset_segments` 表与 `asset_segments_fts` FTS5 虚表（三端 Schema 对齐；核心 SPI 维持 `66`，新增窄能力 `AssetSegmentStore`）。
  - **依赖 LLM 吗？分层解耦，核心 L1 零 LLM 依赖**：
    - **L1 确定性抽取层（纯 Rust + 有界本地工具）**：用既有 `flate2` 解压 `.docx`/`.pptx`/`.xlsx` 提取正文与段/页/表切片；PDF 分页；Markdown/代码按标题与符号切 `Lstart-Lend`；音视频抽取容器标签与伴随 `.srt`/`.vtt`/`.lrc` 字幕时间码切片；图片抽取 SVG 文本与 PNG `tEXt`/`iTXt` 文本；聚合文本回填 `assets.content_text`。
    - **L2 可插拔模型语义层（可选，优雅降级）**：复用 `OllamaAnnotator`（Vision/文本模型）把语义摘要同步落入 `asset_segments`，无模型时无感退化回 L1。
- **验收标准**：真实 deflate 压缩的 `.docx`/`.pptx`/`.xlsx`、伴随 `.srt` 视频、含 `tEXt` chunk 的 PNG、多节 Markdown 全部可抽取、脱敏防注入、入库并按精确 `locator` 召回；老库无损迁移测试通过。

### 需求 3：SKILL 按需唤醒功能疑惑（固定目录是否仍全量塞入上下文？HOOK 解决了吗？）

- **原始需求**：SKILL 按需唤醒功能疑惑，如果还是放在 agent 固定的目录，是不是照样会触发所有 skill desc 的捕获塞入与 LLM 交互的上下文？难道 agent-body 的 HOOK 解决了这个问题吗？请仔细确认一下这个功能设计目标和实际效果是否一致。
- **现状诚实审计（直面真相）**：**判断 100% 正确！** 只要 `SKILL.md` 仍留在宿主 Agent 原生自动扫描目录（如 `~/.agents/skills/`、`~/.gemini/.../skills`、`~/.claude/skills`），宿主运行时在构造 System Prompt 时仍会全量读取所有 `description` 并塞入上下文；`agent-body` 的 HOOK **无法拦截或删除**宿主原生构造的 System Prompt。现有 `ContextBudgetRouter` 只在 `brief`/MCP 路由时按预算推荐 Top-K，并没有把 SKILL 移出固定目录。
- **架构决策**：落地 **Cold-Vault 冷库托管 + Context-Leak 上下文泄漏审计 + 真·按需唤醒（`PreInvocation` 注入 / TTL 临时软链 Staging）**：
  - 将低频 Skill 物理迁入 `~/.agent-body/skill_vault/`（保留完整 `vault_manifest.json` 支持无损恢复）；
  - `skill audit` 精确量化原生目录的常驻泄漏 Skill 与 Token 开销；
  - `skill wake` 支持 `Inject`（写入一次性缓存队列，由 `PreInvocation` Hook 按需注入且消费即焚）与 `Stage`（受控 TTL 软链，`SessionEnd` 自动卸载）。
- **验收标准**：模拟 5 个原生 Skill → `audit` 精准报出 5 个泄漏 → `vault-park` 迁走 4 个 → `audit` 降至 1 个 → `wake(Inject)` 被 `PreInvocation` 消费且二次为空 → `wake(Stage)` 与 `unstage` 闭环 → `vault-restore` 完好复原；文档诚实校准。

### 需求 4：Write-Through 失效技术真相（是 eBPF 吗？是异步还是实时？）

- **原始需求**：write-through 失效是用的什么技术，类似 ebpf 的内核层技术吗？不是异步触发的吧？应该是实时触发吧？
- **现状诚实审计（直面真相）**：**不是 eBPF/内核层技术**（eBPF 强依赖 Linux root/`CAP_BPF` 且不支持 macOS），而是用户态机制。而且现状 `try_post_tool_fast` 虽然同步失效了 `ReadLedger`，但 DB 写穿调用了 `spawn_async_post_sync()`（后台派生子进程不等待），**确实存在异步竞态窗口**；且 `run_command` 的 shell 文件写入完全没有触发实时失效。
- **架构决策**：建立**用户态三道确定性实时屏障**：
  1. **同步有界 `PostToolUse` 写穿**：文件写/改工具返回前默认同步执行 `ReadLedger` 失效 + `AutoSyncEngine::sync_file_output`（仅超大文件打 `stale_pending` 标记并异步补齐，保留 `AGENT_BODY_ASYNC_POST_SYNC=1` 紧急回退开关）；
  2. **Shell 写命令目标路径实时提取与失效**：`PostToolUse(run_command)` 解析 `>`/`>>`/`rm`/`mv`/`cp`/`touch`/`sed -i`/`tee`/`git checkout` 目标路径并同步更新/标记 `missing`；
  3. **读时 `stat` 新鲜度校验屏障**：`AssetSearchEngine` 返回 Top-K 前做微秒级 `fs::metadata` 核验，即使外部进程绕过 Hook 或 daemon 未运行，也能在返回前就地刷新或剔除过期结果。
- **验收标准**：`write_file` 后 0ms sleep 立刻查 DB 命中新内容；`run_command` 写/删/改名后 ReadLedger 与 DB 实时反映；绕过 Hook 直接改/删文件后 `AssetSearchEngine` 实时刷新/剔除。

### 需求 5：多 Agent 沉淀资产统一管理与碰撞管理

- **原始需求**：当使用多个 agent 时，每个 agent 自己都会沉淀 skill, mcp tools, script, 实证环境等。你是怎么进行统一管理、碰撞管理等的？以免出现重复建设和资源浪费。
- **现状诚实审计**：`skills_catalog`（`skill_name UNIQUE`）和 `mcp_catalog`（`server_name UNIQUE`）在多客户端/多目录扫描时采用 **last-writer-wins 静默覆盖**，无出处保留、无重复建设检测、无新建前防撞校验。
- **架构决策**：新增三端表 `agent_artifacts`（核心 SPI 维持 `66`，新增窄能力 `ArtifactRegistryStore`），唯一键 `(artifact_kind, canonical_name, source_agent, location)`，实现 **4 维碰撞检测**（同名异源冲突、内容哈希完全重复、描述词 Jaccard 语义重叠、实证环境端口/路径冲突）+ **新建前预检（`check_before_create`）** + **权威版本晋升收敛（`promote_canonical`）**，并联动 `body_placement_suggest`。
- **验收标准**：多 Agent 同名不同内容 Skill、异名同哈希 Script、异名语义重叠 MCP/Script、撞端口实证环境全部无静默覆盖且精准检出碰撞；预检与晋升收敛单测通过。

### 需求 6：任务完成后未清理实证环境或临时下载的代码/文件

- **原始需求**：agent 任务完成后，如果没有清理实证环境或临时下载的代码、文件等，你是怎么做的？
- **现状诚实审计**：`SessionManager::close_session` 仅清理临时目录下文件名包含 `session_id` 的文件；`HostGarbageCollector` 仅清理超时临时文件并只读报告孤儿进程/`target/`/`node_modules/`，缺乏对任务期间创建的临时克隆、临时文件、监听服务/端口、Docker 容器与可复用实证环境的账本追踪和分级闭环。
- **架构决策（0 新表、0 新 SPI）**：建立 `~/.agent-body/session_resources/<session_id>.jsonl` 临时资源与实证环境账本，`PostToolUse` 自动捕获并支持显式登记；`Stop`/`SessionEnd`/`session reclaim`/`env gc` 分级处置：
  - `ephemeral`：默认 `dry-run` 列出清单；显式 `--apply` 时在严格临时根白名单与 PID 核验下安全清理（绝不误删业务源码）；
  - `reusable_env`：先自动在笔记目录（默认 `~/new/note/`）写入脱敏环境备忘笔记（用途、物料、路径、端口、重启用法），再优雅停止常驻进程防空转。
- **验收标准**：捕获/登记 → 存活残留审计 → `dry-run` 零破坏 → `--apply` 安全清理白名单内临时资源、拒绝白名单外源码、为 `reusable_env` 生成脱敏笔记并标记 `parked_with_note`。

### 需求 7：保证存储的元数据是活的、抗熵增、保鲜和纠错

- **原始需求**：怎么保证你存储的元数据是活的，能抵抗熵增，能保持新鲜和纠错的？
- **现状诚实审计（查出 3 个真 Bug/缺口）**：
  1. `FreshnessReconciler::reconcile` 在检测到文件修改后，**漏刷新 `assets.content_text` 与 `asset_segments`**；
  2. `skills_catalog` / `mcp_catalog` / `agent_artifacts` 在磁盘删除后**只增不删**，持续积累僵尸条目；
  3. 缺乏内容哈希（`content_sha256`）漂移检测（无法识别同大小同秒级 mtime 篡改）与量化的全维度熵增健康分。
- **架构决策**：建立 **AntiEntropyEngine（6 维量化评估 + 确定性自愈）**，修复 `FreshnessReconciler` 漏刷正文/片段问题，补齐僵尸生态目录清理，支持内容哈希漂移检测，并接入 `BackgroundScheduler`、CLI/MCP/Web 与 `AuditLogger`/`FeedbackEngine`。
- **验收标准**：同字节数改文件内容可被检出并同步刷新 `content_text` 与 `asset_segments`；孤儿片段、断链、僵尸 Skill/MCP、过期与高频误召回记忆可被量化扣分并一键修复回升。
