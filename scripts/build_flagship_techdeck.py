#!/usr/bin/env python3
"""Build presentation/agent-body-deck.html (25-slide Visual-First Deep Technical Deck).

Decks-as-Code generator using bespoke architectural SVG diagrams & visual code maps.
Grounded 100% in Agent Body source code (via evolution_manifest SSoT), live Benchmark v4.1, and built-in performance telemetry.
"""

from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from deck_visuals_consciousness import vis_brain_dmn_vs_agent_body
from deck_engine import (
    C_CLAY,
    C_CLAY_L,
    C_GOLD,
    C_GOLD_L,
    C_GREEN,
    C_GREEN_L,
    C_TEAL,
    C_TEAL_2,
    C_TEAL_D,
    C_TEAL_L,
    render_deck,
    svg_bars,
    svg_closing,
    svg_code_and_flow,
    svg_columns,
    svg_compare_rows,
    svg_matrix_2x2,
    svg_pipeline,
    vis_agent_usage_mcp_hook_skill,
    vis_aopcc_highway,
    vis_perf_telemetry,
    vis_benchmark_pareto,
    vis_blind_agent_scene,
    vis_competitor_arena,
    vis_cover_visual,
    vis_do_dont_wall,
    vis_env_change_to_db_pipeline,
    vis_evolution_flywheel,
    vis_freshness_purifier,
    vis_handoff_capsule,
    vis_host_graph_federation,
    vis_lock_and_wfg,
    vis_mesh_network,
    vis_microkernel_hub,
    vis_quality_gates,
    vis_security_dual_audit,
    vis_storage_tri_engine,
    vis_strategic_moat_triad,
    vis_tiered_scan_doors,
    vis_vitals_radar_autonomy,
    vis_wave2_safety_loop,
    vis_wave3_anti_vaporware_scorecard,
    vis_wave4_enterprise_loop,
)
from deck_visuals import vis_digital_employee_enterprise_closure

from evolution_manifest import extract_manifest

_MANIFEST = extract_manifest()
_COUNTS = _MANIFEST["counts"]
APP_VER = _MANIFEST["app_version"]
BENCH_VER = _MANIFEST["bench_spec_version"]
MOD_CNT = _COUNTS["modules"]
TOOL_CNT = _COUNTS["mcp_tools"]
ACTION_CNT = _COUNTS["body_state_actions"]
DEV_ACTION_CNT = _COUNTS["dev_body_state_actions"]
FEAT_CNT = _COUNTS["feature_catalog"]
CLI_CNT = _COUNTS["cli_commands"]
SPI_CNT = _COUNTS["spi_methods"]
TABLE_CNT = _COUNTS["tables"]
WL_CNT = _COUNTS["workloads"]
MICRO_CNT = _COUNTS["micro"]
DQ_CNT = _COUNTS["dq"]
COMP_CNT = _COUNTS["competitors"]
PR_CNT = _COUNTS["pr_rules"]
KERNEL_CNT = _COUNTS["kernel_crates"]
CONTRIB_CNT = _COUNTS["contrib_exts"]
DIST_CNT = _COUNTS["distributions"]
TEST_CNT = _COUNTS["verified_tests"]

ROOT = Path(__file__).resolve().parent.parent
PRES_DIR = ROOT / "presentation"
SUITE_CNT = len(list((ROOT / "tests").glob("*.rs")))


def build_tech_deck() -> None:
    slides = [
        # 01 视觉封面 · 微内核与三引擎架构插画
        {
            "cover": True,
            "eyebrow": "封面 · 深度技术架构全景",
            "title": "Agent Body · 深度技术架构与内核工程全景",
            "svg": vis_cover_visual(
                kicker=f"AGENT BODY · DEEP TECHNICAL EXCHANGE · v{APP_VER}",
                title="Agent 本体技术全景",
                en_sub=f"{MOD_CNT} Modules · {TOOL_CNT} MCP · {SPI_CNT} SPI · {KERNEL_CNT} Kernel / {CONTRIB_CNT} Contrib",
                tagline="面向数据库内核与 AI Infra 架构师的图解工程全景",
                badges=[
                    (f"{SPI_CNT} SPI", f"{TABLE_CNT} 表 · 三存储热切", C_TEAL),
                    (f"{CONTRIB_CNT} 扩展", f"{KERNEL_CNT} 微内核 · 4 发行版", C_GREEN),
                    (f"{TEST_CNT} 测", f"Bench v{BENCH_VER} 全绿", C_CLAY),
                ],
                theme="tech_arch",
                right_tag=f"图解工程蓝图 · 深度技术交流版 (40 页)",
            ),
            "script": (
                "各位技术同行好，这份 40 页的 Deck 是 Agent Body 的完整架构深度交流版，大约 55 到 70 分钟。\n"
                f"今天我们全部用工程原理图、网络拓扑和实测曲线直穿核心：{MOD_CNT} 个 Rust 模块、{SPI_CNT} 个核心存储 SPI + 13 个窄能力 SPI、{TABLE_CNT} 张 SQLite 表、{ACTION_CNT} 个 `body_state` 原生治理 action（含 Wave 2 写前微快照 Undo / `preflight_edit` 复合编辑前哨 / CaMeL 会话污点动态提级）、AOPCC 期望代价数学边界、活体治理 9 大产品特色、终局罗盘 v2 (`evolution_obs` / `v2_endgame`)、跨大脑主权账本 `SovereignLedgerEngine`、内生 Wait Events / 性能体检差分 / Prometheus `/metrics` 与 W3C Trace 性能工程，以及 v1.3.0 M0–M4 终局控制面与 v{APP_VER} RFC 24 脑体神经总线（MCP Gateway × Opt-In Shell Shim）实践。"
            ),
        },
        # 02 第一性原理 · 蒙眼大脑为何注定撞墙
        {
            "eyebrow": "01 · FIRST PRINCIPLES · BRAIN-BODY SEPARATION",
            "title": "第一性原理：把状态窄化为「对话记忆」为何注定撞墙",
            "lead": "物理真值 · 执行门禁 · 写穿保鲜 · 换脑接力 · <b>纯聊天向量库全盲</b>",
            "svg": vis_blind_agent_scene(animated=True),
            "anim_caps": [
                "Step 1/4：传统 Agent Memory 只给聊天记录建索引，大脑对宿主机物理世界完全失明",
                "Step 2/4：不知本机已有源码重 clone 爆盘，不知 :5432 被占直接 bind 撞车",
                "Step 3/4：不知上游 Cron/Systemd 依赖改崩服务，扫爆 node_modules 稀释上下文",
                "Step 4/4：跨 IDE 切换即失忆——宿主机需要一层永驻、确定性的具身底座",
            ],
            "next": f"确立脑体分离后，看整套系统的四层分层拓扑与 {SPI_CNT} 方法三引擎 Storage SPI。",
            "script": (
                "做系统架构最怕切错问题边界。过去一年开源社区涌现大量 Agent Memory 项目，但它们把持久化状态窄化成了聊天记录向量检索。\n"
                "图中五处红色事故点没有一个是给聊天记录建向量索引能解决的。因此我们把抽象层下沉一级：LLM 是瞬态大脑，Agent Body 是永驻宿主机的具身底座。"
            ),
        },
        # 03 系统全景 · 四层拓扑与三引擎存储 SPI
        {
            "eyebrow": f"02 · SYSTEM ARCHITECTURE · {MOD_CNT} MODULES & {SPI_CNT} SPI",
            "title": f"系统全景：四层解耦拓扑 × {SPI_CNT} 方法三引擎热迁移",
            "lead": f"接入层零业务逻辑 · <b>SQLite / PostgreSQL / DuckDB 无损热切</b>",
            "svg": vis_storage_tri_engine(animated=True),
            "anim_caps": [
                f"Step 1/4：Layer 1 接入层——{TOOL_CNT} MCP / {CLI_CNT} CLI / 7 Hooks / Web 零业务逻辑同源",
                f"Step 2/4：Layer 2 六大器官引擎——{MOD_CNT} 个 Rust 顶层模块高内聚协同",
                f"Step 3/4：Layer 3 StorageProvider SPI——{SPI_CNT} 强类型方法 + {TABLE_CNT} 张三端同步表",
                "Step 4/4：Layer 4 三引擎圆柱——SQLite 零配单机 / PG 并发集群 / DuckDB 列存 OLAP",
            ],
            "next": "看清整体骨架后，先看一次真实任务中 Agent 如何经 MCP 与硬 Hook 调用本体（含删掉客户端 skills 目录的路由机制）。",
            "script": (
                f"这是 Agent Body 的四层全景图：接入层零业务逻辑，{MOD_CNT} 个模块按六大器官内聚，存储层通过 {SPI_CNT} 方法 SPI 统一门面驾驭 SQLite、PostgreSQL 和 DuckDB 三引擎。\n"
                "个人开发机用内嵌 SQLite WAL+FTS5 零运维；多 Agent 高并发集群热切 PostgreSQL 利用 pgvector 与 Advisory Lock；审计分析由受限 2 线程/256MB 的 DuckDB 负责。"
            ),
        },
        # 04 调用链路 · MCP × 硬 Hook 协同与去客户端 Skills 目录精准路由
        {
            "eyebrow": "03 · RUNTIME INVOCATION · MCP × HOOK × SKILL ROUTE",
            "title": "调用链路：MCP × 硬 Hook 协同与去客户端 Skills 目录精准路由",
            "lead": "client_templates.rs 硬 Hook 拦截 + <b>ContextBudgetRouter 4 因子排序</b>",
            "svg": vis_agent_usage_mcp_hook_skill(animated=True),
            "anim_caps": [
                f"Step 1/4：SessionStart(brief) / Active MCP({TOOL_CNT}工具) / PreToolUse(门禁) / PostToolUse(AutoSync+<2ms处方)",
                "Step 2/4：先 skill audit 量化常驻税，再 vault-park 迁入 skill_vault 冷库（不删源技能）",
                "Step 3/4：body_skill_route 先跑 skills_catalog_fts MATCH，再 rank_skills(+60/+25/+20/+15) + 预算裁剪",
                "Step 4/4：返回 Top-3 摘要与绝对路径，大脑按需 read_file 加载，609k → 358 tok (-99.9%)",
            ],
            "next": "调用闭环走通后，下钻第一器官：零幻觉物理事实探针与底噪过滤。",
            "script": (
                "先看源码级的接入调用链路：`src/hooks/client_templates.rs` 为 Antigravity、Claude、Cursor、Codex、Hermes 一键生成 `hooks.json` 与 `body_bridge.py`。\n"
                "每次任务：开工 `SessionStart` 跑 `agent-body brief` 注入事实、租约与胶囊；任务中大脑通过 stdio JSON-RPC 按需调 `body_skill_route`、`body_fact_query`、`body_codegraph_bridge`、`body_lock_acquire` 等 MCP；动手前 `PreToolUse` 经 `src/api/hooks.rs` 做端口/目录锁/红线校验；完成后 `PostToolUse` 异步拉起 `AutoSyncEngine` 或在 2ms 内回注碰壁处方。\n"
                "建议不要硬删用户技能目录，而是用 `skill audit` 量化固定目录泄漏 Token，再将低频技能 `vault-park` 迁入 `~/.agent-body/skill_vault/` 冷库（也可托管在 `[workspace].skills_dirs`，如 `<workspace>/skills/`），按需经 `skill wake` 走 `Inject` 注入或 `Stage` TTL 临时软链（`SessionEnd` 自动 `unstage`）。`src/ecosystem/scanner.rs` 抽 Frontmatter 脱敏入库，`src/ecosystem/router.rs` 经 FTS5 BM25 粗召回和 `rank_skills`（全名 +60、词命中 +25、触发词 +20、描述 +15）返回 Top-K 路径，大脑按需 `read_file` 加载。"
            ),
        },
        # 05 感官层① · 零幻觉物理事实采集
        {
            "eyebrow": "04 · SENSORY I · GROUND-TRUTH PROBES",
            "title": "感官层①：Linux /proc 0.2ms 直读与 95% 内核底噪过滤",
            "lead": "索引优先替代暴力 fork · <b>cmdline 全链路强制脱敏</b>",
            "svg": svg_columns(
                [
                    {
                        "tag": "FACT 01 · 工具能力",
                        "title": "CapabilityEngine",
                        "icon": "terminal",
                        "metric": "565x",
                        "accent": C_TEAL_D,
                        "lines": [
                            "扫描 $PATH 版本与路径",
                            "附推荐参数免 pip 折腾",
                            ("W1 Token 实测 -99.4%", True),
                        ],
                        "foot_val": "src/fact/capability.rs",
                    },
                    {
                        "tag": "FACT 02 · 进程网络",
                        "title": "ProcessNetTopology",
                        "icon": "radar",
                        "metric": "0.2ms",
                        "accent": C_TEAL,
                        "lines": [
                            "Linux 直读 /proc（macOS lsof ~25–30ms）",
                            "过滤 kworker / 系统后台底噪",
                            ("折叠长脚本 + 强制脱敏", True),
                        ],
                        "foot_val": "src/fact/process_net.rs",
                    },
                    {
                        "tag": "FACT 03 · 服务编目",
                        "title": "Automation & Catalog",
                        "icon": "server",
                        "metric": "21,403",
                        "accent": C_GREEN,
                        "lines": [
                            "解析 systemd ExecStart",
                            "纳管 crontab 后台任务",
                            ("编目 Git 仓与 CodeGraph", True),
                        ],
                        "foot_val": "src/fact/automation.rs",
                    },
                ],
                bottom_banner=(
                    "单一只读入口 body_fact_query / body_port_check：Index-First 取代反复 fork 子进程。",
                    "ZERO SIMULATION",
                    "teal",
                ),
            ),
            "next": "面对数十万磁盘文件，如何做到「敲门不进屋」且零云端 Token 精炼语义？",
            "script": (
                "感官层底层做两件实战硬事：一是在 /proc 采集层滤除 95% kworker 底噪、折叠超长内联脚本并过 SecretRedactor 脱敏；二是把 $PATH 工具语义化，连推荐参数一并告知大脑，直接把 W1 加速 565 倍。"
            ),
        },
        # 06 感官层② · 白黑灰敲门不进屋 + 三层元数据管道
        {
            "eyebrow": "05 · SENSORY II · TIERED SCAN & METADATA",
            "title": "感官层②：白/黑/灰「敲门不进屋」× 零云端三层标注",
            "lead": "消灭 7,825 无效 inotify 句柄 · <b>W3 阻断 534 噪音 (-95.8%)</b>",
            "svg": vis_tiered_scan_doors(animated=True),
            "anim_caps": [
                "Step 1/4：宿主机磁盘 21,403 纳管资产经白/黑/灰三道门精准分流，Watcher 同步剪枝",
                "Step 2/4：白名单敞开绿门深挖到底，DQ1 元数据 100% · DQ2 本地向量 99.5%",
                "Step 3/4：黑名单 node_modules/.git/target 紧锁红门「敲门不进屋」，挡下 7,825 句柄",
                "Step 4/4：灰名单源码仓转交 CodeGraph；右侧 L0/L1/L2 本地 Ollama 0.8b 零云端精炼",
            ],
            "next": "当宿主机文件增删改、进程启停、端口切换时，这些变化如何实时落入数据库？",
            "script": (
                "看这三扇门：绿色白名单业务目录深挖到底；红色黑名单只记目录节点绝不下钻，连 inotify 一并剪枝；琥珀灰名单开源源码只读入口，微观代码转交 CodeGraph。\n"
                "右边是零云端 Token 的三层正交标注管道：L0 管写穿哈希，L1 由 Rust 微秒静态提取，L2 由本地 Ollama 0.8b 异步脱敏精炼。"
            ),
        },
        # 07 实时入库机制 · 四通道感知 × FTS5 触发器 × 级联写穿对账
        {
            "eyebrow": "06 · REALTIME DB SYNC · 4 CHANNELS & TRIGGERS",
            "title": "实时入库机制：四通道感知 × FTS5 触发器 × 级联写穿对账",
            "lead": "用户态三道同步写穿屏障（非 eBPF）× 4 通道 × <b>SQLite FTS5 Trigger 原子同步</b>",
            "svg": vis_env_change_to_db_pipeline(animated=True),
            "anim_caps": [
                "Step 1/4：三道同步屏障——Hook 内联写穿 / Shell 重定向路径追踪 / 读时 stat(mtime+size+sha256)",
                "Step 2/4：四通道互补——FileWatcher(500ms) / AutoSync / 60s /proc / 1800s 巡检对账",
                f"Step 3/4：{SPI_CNT} SPI 落盘——SQLite AFTER INS/UPD/DEL 触发器自动同步 6 列 assets_fts 与 trigram",
                "Step 4/4：EventBus → [[hooks]]/[[pipelines]] + Web SSE 推送，零内核特权、无异步竞态窗口",
            ],
            "next": "文件改删能实时同步后，再看如何把事实层下探到内容级多模态切片与三端手工收工录入。",
            "script": (
                "很多人追问：write-through 失效用的是 eBPF 吗？是异步触发的吗？答案很诚实：我们刻意不依赖需要 root/CAP_BPF 的内核 eBPF，而是构建「用户态三道同步写穿屏障」：1) Pre/Post Hook 内联同步写穿失效，写入完毕即刻刷新元数据并失效旧索引；2) Shell 写重定向追踪（`>`/`>>`/`tee`/`cp`/`mv`/`sed -i` 等）；3) 读时 `stat`（mtime/size/sha256）屏障实时兜底。\n"
                "在此之上叠四条互补采集通道：`src/watcher/mod.rs` 的 `FileWatcher`（500ms 防抖）、`src/hooks/auto_sync.rs`、`src/env/mod.rs` 60s `/proc`、`src/daemon/scheduler.rs` 1800s `FreshnessReconciler::reconcile`。改写发现哈希变更立即标 `stale`；删除则置 `missing` 并配合 SQLite Trigger 实时同步 FTS5、清断链与幽灵节点。"
            ),
        },
        # 新增技术页 1 · 多模态语义切片与事实层三端手工录入
        {
            "eyebrow": "06.5 · MULTIMODAL SEGMENTS & MANUAL FACT WORKBENCH",
            "title": "内容级多模态语义切片 × 事实层三端手工收工录入",
            "lead": "asset_segments + FTS5 · <b>MCP(10 fact_*) / CLI / WebUI 1:1:1 同源 + Fencing Token</b>",
            "svg": svg_pipeline(
                steps=[
                    {"tag": "EXTRACT · 纯 RUST", "title": "多模态内容解析", "icon": "microscope", "accent": C_TEAL_D, "lines": [".docx/.xlsx/.pptx/PDF", "字幕 / PNG tEXt 元数据"]},
                    {"tag": "STORE · 双表索引", "title": "asset_segments", "icon": "database", "accent": C_TEAL, "lines": ["独立表 + FTS5 触发器", "支持定位锚点 locator"]},
                    {"tag": "ENRICH · 零云端", "title": "可选 Ollama L2", "icon": "brain", "accent": C_GREEN, "lines": ["本地提炼语义摘要", "纯 Rust 路径零强依赖"]},
                    {"tag": "WORKBENCH · 1:1:1", "title": "手工收工录入台", "icon": "terminal", "accent": C_CLAY, "lines": ["Assets/Segments/图谱", "merge + fencing_token"]},
                ],
                bottom_panels=[
                    {
                        "title": "三端同源契约（MCP / CLI / WebUI）",
                        "icon": "plug",
                        "accent": C_TEAL,
                        "lines": [
                            "CLI: agent-body fact manual asset|segment|node|edge",
                            ("MCP: body_state 10 个 fact_* action · body_asset_register 增强", True),
                        ],
                    },
                    {
                        "title": "并发防脑裂与 Web REST API",
                        "icon": "shield",
                        "accent": C_CLAY,
                        "lines": [
                            "POST /api/v1/facts/manual/asset · /api/v1/assets/segments",
                            ("GET/POST/DELETE /api/v1/facts/{nodes,edges} + 锁令牌校验", True),
                        ],
                    },
                ],
                mid="tech_mm_fact",
            ),
            "next": "节点、切片与实时同步齐备后，看如何织成 L1/L2/L3 有向加权图谱并桥接 CodeGraph。",
            "script": (
                "过去事实层只停在文件级（assets 表），遇到 50 页 PDF、Word、PPT、音视频字幕或带元数据的 PNG，只靠文件名根本搜不到核心段落。\n"
                "现在我们新增 `asset_segments` 与 `asset_segments_fts` 双表，纯 Rust 零外部工具提取 `.docx/.xlsx/.pptx`/PDF/字幕/PNG `tEXt` 切片并支持可选本地 Ollama L2 语义增强，`body_asset_search` 自动融合分段召回。\n"
                "同时补齐了收工手工录入与认识论反馈接口：Asset、Segment、`fact_nodes`、`fact_edges` 四类事实全部开放 1:1:1 同源的 CLI（`fact manual`）、MCP（10 个 `fact_*` action，含 `fact_edge_feedback`）与 WebUI 工作台，默认 `merge` 增量合并并支持 `fencing_token` 防并发脑裂。"
            ),
        },
        # 08 图谱智能 · L1/L2/L3 有向图与宏微联邦
        {
            "eyebrow": "07 · GRAPH INTELLIGENCE · L1/L2/L3 & FEDERATION",
            "title": "图谱智能：三层证据有向加权图 × CodeGraph 显微镜",
            "lead": "4,985 文件边自动上卷 · <b>孤岛率 99.5% → 0% · M1 148 μs</b>",
            "svg": vis_host_graph_federation(animated=True),
            "anim_caps": [
                "Step 1/4：L1 实线硬依赖 (0.85~1.00)：Systemd → 进程 → 端口，零误报基石",
                "Step 2/4：L2 虚线结构上卷 (0.55~0.84)：4,985 文件引用汇聚成宏观工程拓扑",
                "Step 3/4：L3 语义点线 (cos>=0.78, Top-3)：防稠密化，默认不计入强爆炸半径",
                "Step 4/4：右侧 CodeGraph 显微镜接管微观 AST 函数图，DQ6=100% / DQ3=99.5%",
            ],
            "next": "感官与图谱就绪，进入执行回路最核心机制：AOPCC 自适应并发控制。",
            "script": (
                "Phase 40 之前 215 个工程节点有 214 个孤立；重构引入 L1 物理硬依赖、L2 文件引用上卷与同体桥接、L3 稀疏语义近邻三层图谱后，216 个工程 100% 连通。\n"
                "爆炸半径按 0.8 跳数指数衰减，3 跳推演 148 微秒，微观 AST 下钻无缝桥接 CodeGraph。"
            ),
        },
        # 07 并发控制 · AOPCC 高速 ETC 立交与碰壁自愈
        {
            "eyebrow": "08 · CONCURRENCY · AOPCC MATH & SELF-HEAL",
            "title": "并发控制：AOPCC 期望代价立交 × <2ms 碰壁秒愈环",
            "lead": "p·C_turn > (1-p)·C_fail → <b>ETC 乐观直飞完胜全悲观</b>",
            "svg": vis_aopcc_highway(animated=True),
            "anim_caps": [
                "Step 1/4：量化整轮对话税 C_turn (2~4s + 10k tok)，划定乐观直通严格数学边界",
                "Step 2/4：SessionStart 签发 <=120 tok MVCC 租约，三态分类器精准分流",
                "Step 3/4：客户端直连走 ETC 绿道 0 额外轮，bind / 高危写死守红灯悲观铁闸",
                "Step 4/4：偶发碰壁 2ms 内 PostToolUse 反查宿主注入替代处方并降级租约",
            ],
            "next": "单 Agent 回路用 AOPCC 加速，多 Agent 并发如何防踩踏与破死锁？",
            "script": (
                "即便本地查端口在 Linux 下只要 0.2ms（macOS lsof 约 25–30ms），大模型多走一轮对话就要付 2~4 秒和上万 Token。对于可逆且成功率 >95% 的客户端连接，全悲观在数学上必亏。\n"
                "AOPCC 用 MVCC 乐观租约放行 ETC 绿道，用 1ms Pre-Hook 守死红灯高危写，用 <2ms Post-Hook 兜底偶发碰壁，W15 实测省 Token 83.9%、加速 3.22x。"
            ),
        },
        # 08 多 Agent 协作锁 · 目录树传播 + WFG 死锁破环
        {
            "eyebrow": "09 · COORDINATION · HIERARCHICAL LOCKS & WFG",
            "title": "多 Agent 协作锁：目录树层级传播 × WFG 死锁闪电破环",
            "lead": "5 类资源 · 共享/排他模式 · <b>W6 破局加速 46.49x · 零轮询唤醒</b>",
            "svg": vis_lock_and_wfg(animated=True),
            "anim_caps": [
                "Step 1/3：左侧目录树锁——锁住 src/ 排他锁自动向下阻断 lib.rs/main.rs，docs/ 共享读并行",
                "Step 2/3：右侧 Wait-For Graph——瞬时检测 A→R2→B→R1→A 红色死锁环并闪电破环",
                "Step 3/3：Wait-Queue 推送唤醒 + TTL 自动回收僵尸锁，PG 后端联动 Advisory Lock",
            ],
            "next": "多 Agent 互斥稳了，再看第四器官：规约脊柱如何防目录失控与 SKILL 爆炸。",
            "script": (
                "多智能体同机并发最怕覆盖源码或互等死锁。左边树图展示父子目录递归互斥传播，右边环图展示 WFG 死锁环路检测：一旦成环瞬间拒绝并给出破局建议，释放时由 Wait-Queue 推送唤醒，W6 加速 46.49 倍。"
            ),
        },
        # 09 规约脊柱 · 防爆压缩与 41μs 放置柱状图
        {
            "eyebrow": "10 · GOVERNANCE SPINE · PLACEMENT & ROUTER",
            "title": "规约脊柱：百级 SKILL 609k → 358t 防爆 × 41 μs 放置自演化",
            "lead": "PlacementLearner 2.0 纠偏聚类 · <b>W7 信息密度跃升 838x</b>",
            "svg": svg_bars(
                title_left=f"规约与预算路由核心指标（Benchmark v{BENCH_VER} 真机实测）",
                rows=[
                    ("W7 百级 SKILL / MCP 预算路由 (609k→358t)", 99.9, "-99.9%", "密度 838.0x", C_TEAL_D),
                    ("W1 宿主工具能力语义路由 (21k→119t)", 99.4, "-99.4%", "加速 565.2x", C_TEAL),
                    ("W3 分级黑名单防爆阻断 (534 噪音)", 95.8, "-95.8%", "10/10 事实", C_GREEN),
                    ("W4 8 类资产放置建议 (质量 16.5→100)", 73.1, "-73.1%", "M3 41 μs", C_CLAY),
                ],
                footer_text="PlacementEngineV2 (41μs) + PlacementLearner 捕获主人搬移纠偏聚类新规约 + ContextBudgetRouter 防爆",
            ),
            "next": "进入海马体器官：先看可插拔 Memory SPI 与 RRF 混合检索。",
            "script": (
                "规约脊柱用两招管住秩序与上下文：一是 41 微秒放置引擎配纠偏自学习器，主人手动挪文件它自动归纳新习惯；二是 Context 防爆路由器按意图 Top-K 披露，把 130+ SKILL 的 60.9 万 Token 压到 358 Token。"
            ),
        },
        # 10 海马体① · 可插拔记忆 SPI 与 RRF 流水线
        {
            "eyebrow": "11 · HIPPOCAMPUS I · MEMORY SPI & RRF",
            "title": "海马体①：可插拔 Memory SPI × FTS5 + 向量 RRF 融合",
            "lead": "内置零依赖 335 μs · <b>一行配置热插 Mem0 / Letta / PowerContext</b>",
            "svg": svg_pipeline(
                steps=[
                    {"tag": "INTAKE", "title": "脱敏准入门禁", "icon": "shield", "accent": C_CLAY, "lines": ["过滤噪音 · 强制脱敏", "同路径幂等归档"]},
                    {"tag": "SPI", "title": "可插拔门面", "icon": "plug", "accent": C_TEAL_D, "lines": ["Builtin 零依赖默认", "热插 Mem0 / Letta"]},
                    {"tag": "SEARCH", "title": "RRF 混合召回", "icon": "microscope", "accent": C_TEAL, "lines": ["FTS5 BM25 + 向量", "M2 P50 仅 335 μs"]},
                    {"tag": "LIFECYCLE", "title": "半衰与仲裁", "icon": "clock", "accent": C_GREEN, "lines": ["时间衰减 + 矛盾仲裁", "40% 简报记忆预算"]},
                ],
                bottom_panels=[
                    {
                        "title": "RRF 倒数排名融合 (工程场景双杀)",
                        "icon": "graph",
                        "accent": C_TEAL,
                        "lines": [
                            "精确符号靠 FTS5 + 短缩写扩展，语义改写靠向量",
                            ("RRF(d) + 向量>=0.55 相关性熔断门禁", True),
                        ],
                    },
                    {
                        "title": "本地向量覆盖与零锁定生态",
                        "icon": "database",
                        "accent": C_GREEN,
                        "lines": [
                            "DQ2 Ollama 向量覆盖 99.5% · 外部挂掉自动降级",
                            ("src/memory/{spi,builtin_provider,lifecycle}.rs", True),
                        ],
                    },
                ],
                mid="tech_mem",
            ),
            "next": "存得进、搜得到只是起点，真正的硬骨头是文件改删后如何防止记忆发霉。",
            "script": (
                "记忆层坚持开放 SPI 与混合召回：工程排障既有精确报错码又有自然语言改写，FTS5 加本地向量的 RRF 倒数排名融合在 W9 拿下满分 100；同时外部记忆服务不可用时无缝回落内置 SQLite。"
            ),
        },
        # 11 海马体② · 七大陈旧漏斗与写穿净水器
        {
            "eyebrow": "12 · HIPPOCAMPUS II · FRESHNESS PURIFIER",
            "title": "海马体②：三级写穿净水引擎，彻底根治七大陈旧漏斗",
            "lead": "DQ5 抽检 589/589 = 100.0% · <b>W12 Token -91.2% · 质量 27.5 → 100</b>",
            "svg": vis_freshness_purifier(animated=True),
            "anim_caps": [
                "Step 1/3：左侧七大发霉源——文件改后旧向量、删档僵尸、断链与重复记忆堆积",
                "Step 2/3：中央三级净水滤芯——content_hash 标 STALE → ChangeHandler 级联冲刷 → 现实对账",
                "Step 3/3：右侧出水口实测——589 项现网鲜活度 100.0%、向量覆盖 99.5%、0 僵尸召回",
            ],
            "next": "防霉只是第一关，还要治好「错误记忆反复召回」与「新旧记忆互相矛盾」。看海马体免疫引擎。",
            "script": (
                "看这台三滤芯净水器：左边的改档旧向量、删档 FTS 僵尸、重复记忆一进来，先被哈希探针打标 STALE，再经 ChangeHandler 跨表级联冲洗，最后由 FreshnessReconciler 周期对账磁盘真值（已修复同步刷新正文与分段）。现网 589 项全部 100% 鲜活。"
            ),
        },
        # 新增技术页 2 · 错误召回降级与原子权威覆盖引擎
        {
            "eyebrow": "12.5 · HIPPOCAMPUS III · DEMOTION & ATOMIC OVERRIDE",
            "title": "海马体免疫：错误召回分级降级 × 原子权威覆盖引擎",
            "lead": "Append-Only 不可变血缘 DAG · <b>防成环前向克隆 · N→1 覆盖 · 孤儿引用清扫</b>",
            "svg": svg_columns(
                [
                    {
                        "tag": "DEMOTE · 记忆免疫",
                        "title": "召回分级降级与熔断",
                        "icon": "filter",
                        "metric": "3 列",
                        "accent": C_CLAY,
                        "lines": [
                            "demote_count / reason / at",
                            "错误召回自动降权与熔断过滤",
                            ("支持 restore 一键平反恢复", True),
                        ],
                        "foot_val": "memory demote|restore|demoted",
                    },
                    {
                        "tag": "KEEP_EXISTING · DAG",
                        "title": "防成环前向克隆回滚",
                        "icon": "graph",
                        "metric": "DAG",
                        "accent": C_TEAL_D,
                        "lines": [
                            "若旧权威曾被 supersede",
                            "克隆新版本前向指向防成环",
                            ("原版本保留完整历史血缘", True),
                        ],
                        "foot_val": "memory override --keep",
                    },
                    {
                        "tag": "REPLACE_WITH_NEW · N→1",
                        "title": "N→1 原子覆盖与清扫",
                        "icon": "audit",
                        "metric": "N→1",
                        "accent": C_GREEN,
                        "lines": [
                            "单事务写入新权威并淘汰多条旧记忆",
                            "自动清扫残留孤儿 contradiction_refs",
                            ("MCP / CLI / WebUI 交互卡片同源", True),
                        ],
                        "foot_val": "POST /api/v1/memories/override",
                    },
                ],
                bottom_banner=(
                    "历史版本永不硬删篡改；任何矛盾仲裁与修订覆盖均以 Append-Only 血缘可审计回溯。",
                    "CYCLE-FREE DAG",
                    "teal",
                ),
            ),
            "next": "单机保鲜与纠错闭环后，看换脑中断时如何用 <=300 tok 发光胶囊 10ms 接棒。",
            "script": (
                "生产记忆系统最头疼的两类毒药：一是「错的记忆反复被召回」，二是「新旧结论互相打架，或者以前覆盖错了想回滚」。\n"
                "第一类毒药由分级降级治理：`memories` 表新增 `demote_count`/`demote_reason`/`demoted_at` 三列，召回错误即刻降级，全通道过滤，误伤还能 `restore`。\n"
                "第二类毒药由原子权威覆盖引擎治理：坚持 Append-Only 不可变血缘。`keep_existing` 模式下，如果选中胜出的记忆历史上曾被其他记忆 supersede，引擎绝不反向改边制造环路，而是前向克隆出新权威版本指向双方；`replace_with_new` 模式则支持 N→1 单事务写入新权威并淘汰多条旧/矛盾记忆，同时自动清扫被淘汰节点残留的孤儿 `contradiction_refs`。"
            ),
        },
        # 12 跨大脑连续性 · 发光胶囊接力图
        {
            "eyebrow": "13 · CONTINUITY · CROSS-BRAIN CAPSULE",
            "title": "跨大脑连续性：BodyManifest × <=300 tok 脱敏接力胶囊",
            "lead": "Brain-Agnostic · <b>W17 Token -92.7% · 10ms 无缝唤醒续跑</b>",
            "svg": vis_handoff_capsule(animated=True),
            "anim_caps": [
                "Step 1/2：50,000 tok 历史垃圾山 vs 150 tok 四芯发光胶囊（目标/变更/红线/脱敏锁）",
                "Step 2/2：大脑 A 封存进 body_checkpoints 三引擎表 → 大脑 B 10ms 着陆继承租约续跑",
            ],
            "next": "跨大脑状态连续打通后，看如何用四级硬法律包络与五维体征雷达管住自治边界。",
            "script": (
                "跨大脑切换的痛点在于聊天记录太脏太重。我们把工作态抽炼成 300 Token 以内的脱敏抗投毒胶囊，落盘三引擎统一的 body_checkpoints 表。换到任意新客户端，10 毫秒还原现场目标、已改文件和活跃租约。"
            ),
        },
        # 13 自治边界 · 五维生命体征雷达 + L0~L3 同心圆环
        {
            "eyebrow": "14 · AUTONOMY & HOMEOSTASIS VITALS",
            "title": "自治边界：五维生命体征几何雷达 × L0~L3 同心权限包络",
            "lead": "现网 DQ8 稳态分 93.9 · <b>L1 自主自愈 · L3 物理禁区 100% 拦截</b>",
            "svg": vis_vitals_radar_autonomy(animated=True),
            "anim_caps": [
                "Step 1/2：左侧五边形生命体征雷达——新鲜度/连通度/向量/遥测/脱敏实时综合 98.7",
                "Step 2/2：右侧四重同心权限包络——L0 绿心只读 → L1 自愈 → L2 审批 → L3 红圈禁区",
            ],
            "next": "权限边界刻进类型系统后，看覆盖采集/存储/Hook/Web/Mesh 的纵深安全防线。",
            "script": (
                "左边五维雷达图实时给身体打分，一旦跌破阈值触发可逆自愈；右边四重同心圆环把「身体能做什么」刻成 Rust 类型硬法律：L0 永不阻塞，L1 自主自愈且留痕，L2 默认 dry-run 需授权，L3 碰 /etc/shadow 或 ~/.ssh 100% 物理拦截。"
            ),
        },
        # 14 纵深安全与双域审计 · 四道盾牌 + 折叠漏斗
        {
            "eyebrow": "15 · DEFENSE-IN-DEPTH & DUAL AUDIT",
            "title": "纵深安全：四道铁闸零泄露 × 抗间接提示词投毒",
            "lead": "DQ4 101/101 零明文残留 · <b>W11 抗投毒质量 21.5 → 100 (+78.5)</b>",
            "svg": vis_security_dual_audit(animated=True),
            "anim_caps": [
                "Step 1/2：左侧四道纵深安全铁闸——全链路脱敏、抗提示词投毒、POSIX 防注入、0600 落盘",
                "Step 2/2：右侧双域监控同步留痕，所有安全防线纳入 W11 / W14 / DQ4 自动化回归门禁",
            ],
            "next": "单机安全铁桶一块后，看多台宿主机如何通过零信任 MeshEnvelope v1.0 协同。",
            "script": (
                "安全绝不是事后补丁。我们针对审计缺口构建了脱敏、抗投毒、防命令逃逸和最小权限四道铁闸，全部纳入 W11、W14 和 DQ4 基准回归，任何退化直接阻断发版。"
            ),
        },
        # 15 多体联邦 · MeshEnvelope v1.0 零信任拓扑图
        {
            "eyebrow": "16 · FEDERATED MESH · MESHENVELOPE v1.0",
            "title": "多体联邦：HMAC-SHA256 防重放信封 × 10MB 沙盒收件箱",
            "lead": "拒绝重型 Raft / Rsync · <b>W14 篡改重放 100% 拦截 · Q 12.5 → 100</b>",
            "svg": vis_mesh_network(animated=True),
            "anim_caps": [
                "Step 1/2：开发机 / GPU 算力机 / 跳板机各自独立自治，零分布式共识运维负担",
                "Step 2/2：跨机通信统一封装 HMAC-SHA256 + ±300s Nonce 防重放信封，文件只落沙盒收件箱",
            ],
            "next": "单机与多机安全收口后，看双域全链路审计如何消灭后台黑盒与保存洪泛。",
            "script": (
                "多主机协同我们拒绝造 Raft 共识。每台宿主机自治独立，跨机只发带 HMAC-SHA256 签名、正负 300 秒时间窗、Nonce 防重放和 Peer Scopes 白名单的轻量信封；跨机传文件硬限 10MB 且强制落 0600 沙盒收件箱，杜绝越权直写。"
            ),
        },
        # 16 双域全链路审计 · 图标三支柱
        {
            "eyebrow": "17 · DUAL-DOMAIN AUDIT · IN + OUT",
            "title": "双域审计：接入域 + 域外自治 100% 留痕与 60s 折叠防洪",
            "lead": "根治 94.7% 编辑器保存洪泛 · <b>DQ7 500/500 零泄露 · <80 μs</b>",
            "svg": svg_columns(
                [
                    {
                        "tag": "DOMAIN A · IN_AGENT",
                        "title": "Agent 接入全通道",
                        "icon": "brain",
                        "metric": "<80μs",
                        "accent": C_TEAL_D,
                        "lines": [
                            "Brief 租约与 Pre/Post 裁决",
                            f"{TOOL_CNT} MCP / CLI / Web / Mesh",
                            ("零阻塞异步降级记账", True),
                        ],
                        "foot_val": "trace_id / session_id",
                    },
                    {
                        "tag": "DOMAIN B · OUT_OF_AGENT",
                        "title": "后台守护自治审计",
                        "icon": "filter",
                        "metric": "10→1",
                        "accent": C_CLAY,
                        "lines": [
                            "30m 巡检 · GC · 断链修复",
                            "Watcher 60s 折叠防洪",
                            ("彻底消灭后台静默黑盒", True),
                        ],
                        "foot_val": "REACTIVE_WATCHER",
                    },
                    {
                        "tag": "PROVENANCE · OLAP",
                        "title": "SHA-256 存证 + DuckDB",
                        "icon": "audit",
                        "metric": "100%",
                        "accent": C_GREEN,
                        "lines": [
                            "<=4KB 脱敏前后 Delta",
                            "单事务增量同步 DuckDB",
                            ("DQ7 500/500 完整零漏", True),
                        ],
                        "foot_val": "body_audit_query",
                    },
                ],
                bottom_banner=(
                    "底层 I/O 变更流与高价值行为审计彻底解耦，W16 实测质量 36.0 → 100.0。",
                    "DQ7 = 100.0%",
                    "teal",
                ),
            ),
            "next": "审计账本不仅用来事后查案，更直接驱动 P1~P5 探针自进化飞轮。",
            "script": (
                "以前 changes 表 94.7% 被编辑器保存洪泛淹没，后台巡检和 GC 又是 0 审计。Phase 43 拆清双域并加上 60 秒折叠防洪后，单条落盘不到 80 微秒，附带 SHA-256 指纹直通 DuckDB 列存分析。"
            ),
        },
        # 17 闭环自进化 · P1~P5 环形飞轮图
        {
            "eyebrow": "18 · SELF-EVOLUTION · P1~P5 FLYWHEEL",
            "title": "闭环自进化：P1~P5 五点对比探针驱动的数据调优飞轮",
            "lead": "严禁拍脑袋调参 · <b>实时消费 24h 审计滑窗动态升降级 AOPCC 租约</b>",
            "svg": vis_evolution_flywheel(animated=True),
            "anim_caps": [
                "Step 1/3：中心自进化引擎持续吞吐物理真值与历史快照，输出 Before/After Delta",
                "Step 2/3：外环 P1~P5 五点探针覆盖事实漂移、召回退化、租约碰壁、规则摩擦与遥测",
                "Step 3/3：右侧四大自动动作——升降级租约、聚类新规约、去重反馈、量化存证",
            ],
            "next": "自进化飞轮之外，看多 Agent 资产防重、实证环境账本回收与 6D 反熵增巡检引擎。",
            "script": (
                "把双域审计和外环 P1 到 P5 五个探针连起来，才真正构成自进化飞轮。上线首轮 P3 探针就自动捕获并修复了现网 3 条 stale 向量；同时每 24 小时按审计滑窗动态升降级 AOPCC 租约，让系统越用越稳。"
            ),
        },
        # 新增技术页 3 · 多 Agent 资产 4D 防重、实证回收与 6D 反熵增
        {
            "eyebrow": "18.5 · ARTIFACT 4D DEDUP · EPHEMERAL LEDGER · 6D ANTI-ENTROPY",
            "title": "多 Agent 资产防重 × 实证环境账本 × 6D 反熵增自愈",
            "lead": "agent_artifacts · <b>session_resources/*.jsonl</b> · <b>AntiEntropyEngine 6D</b>",
            "svg": svg_columns(
                [
                    {
                        "tag": "4D COLLISION · f53152a",
                        "title": "agent_artifacts 统一注册",
                        "icon": "plug",
                        "metric": "4 维",
                        "accent": C_TEAL_D,
                        "lines": [
                            "同名异源 / SHA-256 内容哈希",
                            "描述 Jaccard / 端口路径冲突",
                            ("check-create 防重 + promote 归正", True),
                        ],
                        "foot_val": "skill artifacts|collisions",
                    },
                    {
                        "tag": "EPHEMERAL LEDGER · d0b59f7",
                        "title": "临时实证环境账本回收",
                        "icon": "clock",
                        "metric": "白名单",
                        "accent": C_CLAY,
                        "lines": [
                            "session_resources/<id>.jsonl 记账",
                            "dry-run 预览 + --apply 安全清理",
                            ("reusable_env 写 <ws>/note/ 停服", True),
                        ],
                        "foot_val": "body session reclaim",
                    },
                    {
                        "tag": "ANTI-ENTROPY · 6D",
                        "title": "6D 反熵增巡检与自纠错",
                        "icon": "radar",
                        "metric": "6 维",
                        "accent": C_GREEN,
                        "lines": [
                            "漂移/孤儿切片/悬空边/过期锁",
                            "陈旧记忆/技能漂移全盘扫描",
                            ("WebServer 直连 Storage 全对等", True),
                        ],
                        "foot_val": "feedback anti-entropy --repair",
                    },
                ],
                bottom_banner=(
                    "全部通过 body_state 原生 action 与 /api/v1/{ecosystem,sessions,feedback/anti-entropy} 暴露。",
                    "ZERO ENTROPY",
                    "teal",
                ),
            ),
            "next": "反熵增之后，再看用现网证据持续证伪的产品自进化可观测性引擎。",
            "script": (
                "多 Agent 并行工作一段时间后，三个工程隐患必然爆发：重复造脚本、临时测试环境忘了关、元数据慢慢漂移发霉。\n"
                "左边是 `agent_artifacts` 统一注册表，按同名异源、内容哈希、描述 Jaccard 相似度、端口路径四维检测碰撞；中间是 `session_resources/<session_id>.jsonl` 会话资源账本，支持 `dry-run` 与 `--apply` 白名单回收，如果标记为 `reusable_env`，系统先自动生成 `<workspace>/note/`（可通过 `--note-dir` 指定）备忘笔记交代物料和用法，再安全停服；右边是 `AntiEntropyEngine` 六维扫描与一键修复，且修复了 `FreshnessReconciler` 同步刷新正文与分段，达成 CLI/MCP/Web 三端 6D 全对等。"
            ),
        },
        # 新增技术页 3.5 · 终局罗盘 v2 (evolution_obs / v2_endgame)
        {
            "eyebrow": "18.8 · ENDGAME COMPASS V2 (evolution_obs / v2_endgame)",
            "title": "终局罗盘 v2：4 支柱 10 断言 × G1~G3 护栏 × 决策队列",
            "lead": "telemetry_sink.rs · <b>product_evolution_moats.rs (v2_endgame)</b> · <b>kernel_event_log</b>",
            "svg": svg_columns(
                [
                    {
                        "tag": "SINK · hook_telemetry",
                        "title": "零新表遥测与快路径",
                        "icon": "database",
                        "metric": "0 新表",
                        "accent": C_TEAL_D,
                        "lines": [
                            "distill/read_ledger/guard 持久化",
                            "path-only 回填避免大文本加载",
                            ("model_changed 跨模型防误报", True),
                        ],
                        "foot_val": "src/hooks/telemetry_sink.rs",
                    },
                    {
                        "tag": "ENGINE · v2_endgame",
                        "title": "B/C/A/R1 护城河评分卡",
                        "icon": "audit",
                        "metric": "10 断言",
                        "accent": C_CLAY,
                        "lines": [
                            "B(35%) · C(40%) · A(15%) · R1(10%)",
                            "C4 剔除编译/测试失败噪音",
                            ("G1~G3 触发封顶 degraded", True),
                        ],
                        "foot_val": "product_evolution_moats.rs",
                    },
                    {
                        "tag": "SURFACE · 1:1:1 + 指标",
                        "title": "决策队列 + Prometheus",
                        "icon": "radar",
                        "metric": "6 指标",
                        "accent": C_GREEN,
                        "lines": [
                            "FIX_DEBT/ACTIVATE/INVEST/SUNSET",
                            "scheduler 步骤 7.8 每 6h 快照",
                            ("core10 维持 3,589 B 零膨胀", True),
                        ],
                        "foot_val": "body evolution / /metrics",
                    },
                ],
                bottom_banner=(
                    "v1_claims 旧快照保留对比标签 · 新增 pillar_score 与 guardrails_tripped 共 6 项 Prometheus Gauge。",
                    "V2_ENDGAME",
                    "teal",
                ),
            ),
            "next": "业务与生态有了反熵增引擎，再看本体自身内核性能如何观测：数据库级 Wait Events。",
            "script": (
                "为了避免离线 Benchmark 满分的虚假安全感，我们在零新表（33）、零新 SPI（66 核心）、零新顶层 MCP 工具（43）约束下将 `evolution_obs` 升级为终局罗盘 v2（`v2_endgame`）：\n"
                "`product_evolution_moats.rs` 按四大支柱加权评估 10 项断言——象限 B（35%：`B1~B4`）、象限 C（40%：`C1~C4`，去噪 `C4_AOPCC_TRUE_RECOVERY` 剔除 TDD 编译/测试退出并验 120s 下一跳）、象限 A（15%：`A1` `<5%` 标 `SUNSET`）、底盘 `R1`（10%，`Miss` 扣 10 分）；\n"
                "Layer 0 护栏 `G1~G3` 触发即封顶 `degraded` 并插入 `P0 FIX_DEBT`，与 `v1_claims` 历史快照比较时自动置 `model_changed: true` 并附 `comparison_note`；后台巡检 7.8 每 6 小时落盘快照并暴露 6 项 Prometheus 指标。"
            ),
        },
        # 18 内生性能工程① · 无锁 Wait Events 代码-机制联动图
        {
            "eyebrow": "19 · BUILT-IN PERF I · WAIT EVENTS (<100ns)",
            "title": "内生性能工程①：无锁 6 类 18 等待事件 × /proc/self 探针",
            "lead": "零堆分配 RAII 埋点 (&lt;100ns) · <b>单二进制零 eBPF / OTel 依赖</b>",
            "svg": svg_code_and_flow(
                left_title="无锁等待事件直方图 (src/body/perf/)",
                file_ref="ISSUE #32 · Phase 50",
                code_lines=[
                    "// 6 大类 18 种子事件: Lock / IO / Net / CPU / IPC / Idle",
                    "pub struct WaitEventSlot {",
                    "  calls: AtomicU64, total_us: AtomicU64, max_us: AtomicU64,",
                    "  buckets: [AtomicU64; 8], // 50us .. >500ms 对数分位桶",
                    "}",
                    "// RAII 埋点: 零堆分配, 单次开销 <100 ns",
                    "let _g = WaitEventGuard::enter(WaitEventId::LockSqliteMutex);",
                    "// 零特权 /proc/self 探针: VmRSS / VmHWM / FDs / ctxt_switches",
                ],
                right_title="BODY TIME MODEL & ZERO OVERHEAD",
                right_cards=[
                    ("Body Time 正交分解", "CPU / Lock / IO / Net / IPC 一眼定位真瓶颈", "杜绝把 SQLite 锁争用误判成 Ollama 慢"),
                    ("操作级 P50 / P95 / P99", "原生工具耗时画像聚合高频调用分位延迟", "18/18 WaitEventId 全覆盖 (hygiene 强检)"),
                    ("零特权单二进制移植", "无需 root / libbpf，非特权容器直接开箱生效", "M6 无锁探针实测 P50 仅 7 μs"),
                ],
                animated=True,
            ),
            "anim_caps": [
                "Step 1/4：左侧无锁 AtomicU64 8 档对数分位桶 + RAII Guard 实现 <100ns 零分配埋点",
                "Step 2/4：Body Time 百分比模型将耗时正交分解，告别盲猜排障",
                "Step 3/4：操作级分位统计直连 SQLite / LinksEngine / Reconciler",
                "Step 4/4：零特权直读 /proc/self 获取 VmRSS 与 FD，兼容任意容器环境",
            ],
            "next": "看性能黄金基线、DIAG 瓶颈自调优以及 600% CPU 生产事故的真实压降曲线。",
            "script": (
                "左边短短 8 行代码就是核心机密：纯 AtomicU64 加 8 档对数桶，RAII 埋点不到 100 纳秒、零堆分配，配合零特权 /proc/self 探针，把数据库内核的等待事件模型原生搬进了单二进制本体。"
            ),
        },
        # 19 内生性能工程② · 性能体检仪表盘与 600% CPU 根治曲线
        {
            "eyebrow": "20 · BUILT-IN PERF II · BASELINE DIFF & 600% CPU POSTMORTEM",
            "title": "内生性能工程②：性能黄金基线 × 600% CPU 事故压降曲线",
            "lead": "32 份滚动快照 · <b>DIAG 5 规则自动定位 · L1 一键内存回收</b>",
            "svg": vis_perf_telemetry(animated=True),
            "anim_caps": [
                "Step 1/2：左侧 6 类 18 等待事件占比条 + /proc/self + Prometheus /metrics 遥测底座",
                "Step 2/2：右侧真实事故复盘——DuckDB 8 线程+3.5万单事务导致 600% CPU，三层根治压回 <2%",
            ],
            "next": f"六大器官与内核性能工程全景看完，进入 Benchmark v{BENCH_VER} 实证评测。",
            "script": (
                "看右边这条真实复盘曲线：Phase 48 曾抓到 Web 页触发 DuckDB 8 线程和 3.5 万次独立事务把 CPU 打爆到 600%、内存 1.3G。三层收敛后常驻降到 2% 以下，并把整套体检固化成黄金基线快照差分与 DIAG 一键 L1 自调优。"
            ),
        },
        # 20 实证评测① · Benchmark v4.1 帕累托二维象限
        {
            "eyebrow": f"21 · BENCHMARK v{BENCH_VER} · PARETO DUAL-GATE",
            "title": f"实证评测①：Benchmark v{BENCH_VER} 帕累托跃迁与微秒 SLA",
            "lead": f"Q = 40%事实 + 30%信噪 + 20%行动 + 10%安全 · <b>W1~W{WL_CNT} 全赢</b>",
            "svg": vis_benchmark_pareto(animated=True),
            "anim_caps": [
                "Step 1/3：二维帕累托坐标——从裸奔 35.6 分跃迁至本体 98.0 分，拒绝伪省 Token 失真区",
                f"Step 2/3：微基准检索压缩 -99.23%（质量 +64.2）；真实 Track 3 长任务 -47.28%",
                "Step 3/3：内核微秒级 SLA——M6 7μs / M3 33μs / M1 139μs / M2 259μs 全远低红线",
            ],
            "next": "看完自对照与生产存证，再看四大赛道开源竞品的同机真跑擂台。",
            "script": (
                f"我们用确定的四维质量函数守住帕累托双门禁：{WL_CNT} 个业务负载全部实现省 Token 与质量双赢，总体 Token 省 99.23%，信息密度提 94.5 倍，{MICRO_CNT} 大内核微基准全部微秒级通过，PG 18.6 M3 百万事件流 P99 4.42 ms。同时如实披露真实编码任务 A/B 实测：Track 3 cache_inclusive -47.28%、uncached -19.29%，单次轻量探索 Track 1 为 +1.11%，不把实验室微基准与端到端任务混为一谈。"
            ),
        },
        # 21 实证评测② · 四大赛道同机 VS 擂台
        {
            "eyebrow": "22 · COMPETITORS · 4-TRACK LIVE ARENA",
            "title": "实证评测②：四赛道同机对标擂台与开放生态边界",
            "lead": "严格区分 LIVE_BENCHMARKED 与 ARCH_VERIFIED · <b>不捏造、不拉踩</b>",
            "svg": vis_competitor_arena(animated=True),
            "anim_caps": [
                "Step 1/4：C1 长期记忆——0 明文泄露 (-97.8% tok)，与 Mem0/Letta SPI 兼容拥抱",
                "Step 2/4：C2 上下文路由——零副本搬迁 931 vs 144,730 tok (-99.4%)",
                "Step 3/4：C3 文件治理——黑白灰分级阻断 4 类黑名单目录 (-96.5% tok)",
                "Step 4/4：C4 宿主探针——0 子进程 20ms 快 4.4x，多出跨服务 3 跳上游影响图",
            ],
            "next": "进入 Phase 70~75 最新架构跃迁：PostgreSQL 式微内核与四大发行版。",
            "script": (
                "四条赛道同机实跑的结果用红绿比例柱直观呈现：我们在物理具身、零泄露脱敏和防爆路由上拉开数量级优势，同时对记忆框架通过 SPI 兼容拥抱，对微观 AST 通过 CodeGraph 联邦协作。"
            ),
        },
        # 22 微内核与周边分离架构 · 星型插槽与四发行版积木塔
        {
            "eyebrow": "23 · MICROKERNEL & CONTRIB · PHASE 70~75",
            "title": f"微内核与周边分离：{KERNEL_CNT} 核 × {CONTRIB_CNT} 扩展 × 4 大发行版",
            "lead": "kernel/ 0 业务词污染 · <b>contrib/ 五件套隔离 · Probe 6.7MB 零 C++</b>",
            "svg": vis_microkernel_hub(animated=True),
            "anim_caps": [
                f"Step 1/3：中心六边形微内核（{KERNEL_CNT} Crates · 8 Catalog · 6 Routine · 7 Hook · ScopedSql）",
                f"Step 2/3：{CONTRIB_CNT} 个标准五件套周边扩展通过双轨沙盒热插拔挂载",
                "Step 3/3：右侧四座发行版积木塔——旗舰全量兼容 + Probe 6.7M / DBA 6.4M / Minimal 3.9M",
            ],
            "next": "内核边界拆清后，看这套历经 75 个 Phase 的大仓如何用机器门禁保持零腐烂。",
            "script": (
                f"Phase 70 到 75 我们把纯机制收进 {KERNEL_CNT} 个微内核 crate，把 OS/中间件/国产库/mTLS/SIEM/CMDB/可观测遥测全拆成 {CONTRIB_CNT} 个五件套扩展。\n"
                "同一套底座既保住旗舰版 100% 兼容，又直接编译出 6.7MB 零 libc++、零 DuckDB 的政务云探针。"
            ),
        },
        # 23 工程化实践 · 7 道确定性机器门禁
        {
            "eyebrow": "24 · ENGINEERING EXCELLENCE · QUALITY GATES",
            "title": "工程化实践：零重扫演进 × 7 道确定性质量门禁流水线",
            "lead": f"A~G 交叉防漂移 · <b>{TEST_CNT} 测试全绿 · Playwright 10/10 像素门禁</b>",
            "svg": vis_quality_gates(test_cnt=TEST_CNT, mod_cnt=MOD_CNT, tool_cnt=TOOL_CNT, animated=True),
            "anim_caps": [
                f"Step 1/2：7 道自动化门禁锁死零漂移、零内核污染、零 Panic、零>1000L 文件与 {TEST_CNT} 全测",
                "Step 2/2：6.7MB 精简探针 + 100% 位置无关交付 + 2 轮精准锁触点的零重扫体系",
            ],
            "next": "倒数第二页，重申跨平台位置无关交付与递弱代偿最终红线。",
            "script": (
                "AI 连续演进 75 个 Phase 还不腐烂的秘诀，就是把所有工程纪律写进机器门禁。从文档数字漂移、微内核边界、零 unwrap 到连 PPT 都要过 Playwright 防重叠测试，全部自动化守卫。"
            ),
        },
        # 24 边界与克制 · 递弱代偿红线墙
        {
            "eyebrow": "25 · PORTABILITY & ANTI-CREEP BOUNDARY",
            "title": "递弱代偿红线墙：只做最纯粹的具身微内核底座",
            "lead": "100% 位置无关交付 · <b>三层命名零破坏承诺 · 绝不沦为重框架</b>",
            "svg": vis_do_dont_wall(animated=True),
            "anim_caps": [
                "Step 1/3：左侧深耕护城河——物理感官、反射门禁、保鲜记忆、双域体检与轻量联邦",
                "Step 2/3：中央递弱代偿红线——保持极简克制，微内核 0 业务污染",
                "Step 3/3：右侧绝不越界——不抢大脑推理、不替代编排器、不重造沙箱与共识",
            ],
            "next": "最后一页，总结终局愿景与 6 讲 × 30 分钟专题系列入口。",
            "script": (
                f"全工作区已实现 100% 位置无关交付，搬到任意目录或容器 {TEST_CNT} 项测试全绿。我们同时把「绝不做什么」刻成边界红线，把创造力留给大脑，把确定性留给身体。"
            ),
        },
        # 24.5 三象限战略护城河与跨大脑主权账本
        {
            "eyebrow": "25.5 · STRATEGIC MOAT & SOVEREIGN LEDGER",
            "title": "三象限护城河与 SovereignLedgerEngine 工程落地",
            "lead": "零新增表 / 零新增 SPI / 零新增 MCP 工具 · <b>三大脑同口径实测账本</b>",
            "svg": vis_strategic_moat_triad(animated=True),
            "anim_caps": [
                "Step 1/4：象限 A——订阅制 COGS 驱动单端省 Token 内化，保持薄适配与可卸载设计",
                "Step 2/4：象限 B——独立剥离 cache_creation_tokens，按 1.0x/1.25x/0.1x 核算 EFF_UNITS 并诚实标注 enforced vs log_only",
                "Step 3/4：象限 C——精确 SELECT COUNT(*) 消除 5000/10000 截断，严格区分同源恢复与异构跨大脑接力闭环",
                "Step 4/4：CLI + MCP body_state(sovereign_ledger) + WebUI 治理面板 1:1:1 同源交付",
            ],
            "next": f"最后两页深潜 v{APP_VER} M0–M4 终局控制面的源码模块与实证 SLA。",
            "script": (
                "作为总设计师，我们不只画三象限战略图，而是零新增表、零新增 SPI、零新增 MCP 工具直接把它做成诚实可验证的 `SovereignLedgerEngine`。\n"
                "第一，把 API 按量计费与固定订阅席位的商业激励分开：单端省 Token 是过渡杠杆，跨大脑加权成本路由、零锁定主权、第三方问责与离线脱敏才是永久护城河。\n"
                "第二，工程上堵死四个失真口子：独立剥离 Claude `cache_creation_input_tokens` 并按 `1.0x / 1.25x / 0.1x` 输出 `EFF_UNITS`；如实区分 `os_pretool_hook` 与 `soft_rules_only`、`active_enforced` 与 `read_only_log`；事实节点/边/资产直接走数据库精确 `COUNT(*)`；接力胶囊严格统计异构跨大脑闭环次数。\n"
                "第三，CLI、MCP `body_state(action=\"sovereign_ledger\")` 与 WebUI 治理面板三端 1:1:1 同源落地。"
            ),
        },
        # 25.8 v1.3.0 · M1 PDP/IFC · M2 MEMORY V2 · M3 CONFORMANCE
        {
            "eyebrow": f"25.8 · v{APP_VER} · M1 PDP/IFC · M2 MEMORY V2 · M3 CONFORMANCE",
            "title": f"M1–M3 与 RFC 28/30 内核落地：源码拓扑、7 / 68 / {ACTION_CNT} Actions 与 13 窄能力 SPI",
            "lead": f"v{APP_VER} 零新增外部 Cargo 依赖 · <b>全部路径与指标直连源码与独立测试套件</b>",
            "svg": svg_columns(
                [
                    {
                        "tag": "M1 · src/body/{pdp,ifc,guard}",
                        "title": "42/42 拦截 · P99=28µs",
                        "accent": C_TEAL_D,
                        "icon": "shield",
                        "lines": [
                            "pdp_engine / pdp_invariants.rs",
                            "ifc_vault / trajectory_guard.rs",
                            "P50=7µs · 叠加 P99=59.83µs · 0% ASR",
                        ],
                    },
                    {
                        "tag": "M2 · src/memory/* v2",
                        "title": f"P95=2.408ms · {ACTION_CNT} Actions",
                        "accent": C_GREEN,
                        "icon": "brain",
                        "lines": [
                            "taxonomy / recompile / surprise / ppr.rs",
                            f"7/68/{ACTION_CNT} body_state · 13 窄能力 SPI",
                            "09_memory_governance.js 治理面板",
                        ],
                    },
                    {
                        "tag": "M3 · kernel/body-protocol",
                        "title": "供应链钉扎 & 一致性套件",
                        "accent": C_CLAY,
                        "icon": "cube",
                        "lines": [
                            "supply_chain.rs SHA-256 Fail-Closed",
                            "conformance.rs ConformanceKit 验真",
                            "MCP defer_loading + input_examples (≤5)",
                        ],
                    },
                ],
                ("关键验证套件：tests/m1_security_adversarial.rs · m2_memory_v2_eval.rs · m3_conformance_kit.rs", "源码直连 · M1–M3", "teal"),
            ),
            "next": f"下一页直穿 v{APP_VER} 的 M4 多机控制面与 M0 收敛源码模块。",
            "script": (
                "把 M1–M3 映射回具体 Rust 模块：\n"
                "M1 落在 `src/body/{pdp_engine,pdp_invariants,ifc_vault,trajectory_guard}.rs`，中央 PDP P50=7µs、P99=28µs、MAX=54µs，叠加总延迟 P99=59.83µs，42 项对抗用例 42/42 拦截；\n"
                f"M2 落在 `src/memory/{{taxonomy,recompile,surprise,ppr}}.rs`，`body_state` 在 M2 期扩展至 66 个 action（叠加后续演进与 Wave 2 `undo_list`/`undo_rollback`/`preflight_edit`/`taint_status` 后当前为 {ACTION_CNT} 个），存储层保持 66 核心方法 + 13 个窄能力 SPI，PPR 离线 P95=2.408ms；\n"
                "M3 落在 `kernel/body-protocol/src/supply_chain.rs` 与 `kernel/body-kernel/src/conformance.rs`，确保供应链钉扎与 MCP `input_examples` (≤5) 严格受检。"
            ),
        },
        # 25.9 v1.3.0 · M4 MULTI-HOST CONTROL PLANE & M0 CONVERGENCE
        {
            "eyebrow": "25.9 · v1.3.0 · M4 MULTI-HOST CONTROL PLANE & M0 CONVERGENCE",
            "title": "M4 联邦控制面与 M0 收敛：双轨队列、CAS 认领与 CoW 分支",
            "lead": "零新增外部依赖，以原生 Rust + SQLite 原子事务实现可回滚的多机协调底座。",
            "svg": svg_columns(
                [
                    {
                        "tag": "M4 · src/coordination/*",
                        "title": "VQueue 抖动 -8.87%",
                        "accent": C_TEAL_D,
                        "icon": "bolt",
                        "lines": [
                            "vqueue.rs 前后台双轨队列隔离",
                            "task_claim.rs SQLite 原子 CAS 认领",
                            "200/200 唯一 ab-<8-hex> · 0 脑裂",
                        ],
                    },
                    {
                        "tag": "M4 · src/mesh & kernel",
                        "title": "Ed25519 联邦与 CoW",
                        "accent": C_GREEN,
                        "icon": "network",
                        "lines": [
                            "src/mesh/federation.rs 签名验证",
                            "kernel/body-protocol/src/federation.rs",
                            "src/storage/state_branch.rs TTL CoW",
                        ],
                    },
                    {
                        "tag": "M0 · 收敛快照与演进雷达",
                        "title": "ColdExportReport API",
                        "accent": C_CLAY,
                        "icon": "capsule",
                        "lines": [
                            "sqlite_provider/cold_export.rs 库级 API",
                            "kernel/body-kernel/src/fault_injection.rs",
                            "skills/agent-body-evolution-radar",
                        ],
                    },
                ],
                ("注：ColdExportReport 为 Rust 库级离线一致性快照 API（非 CLI 子命令），压测见 m4_control_plane_stress.rs。", "源码直连 · M4 & M0", "teal"),
            ),
            "next": f"下一页深入 v{APP_VER} RFC 24 脑体神经总线、MCP Gateway 与 Shell Shim 的源码落点。",
            "script": (
                "再看 M4 与 M0 的源码落点：`src/coordination/{vqueue,task_claim}.rs` 完成双轨防饿死（P99 抖动 -8.87% < 15% SLA）和原子 CAS 认领（双机 12 Agent 0 脑裂，200/200 唯一 `ab-<8-hex>`）；`src/mesh/federation.rs` 与 `kernel/body-protocol/src/federation.rs` 承担 Ed25519 联邦验签；`src/storage/state_branch.rs` 实现 TTL CoW 状态分支。\n"
                "M0 的 `src/storage/sqlite_provider/cold_export.rs` 提供 `ColdExportReport` Rust API 离线一致性快照（特别提醒：这是库级 API，不是 CLI 子命令），配合 `fault_injection.rs` 与 `skills/agent-body-evolution-radar/SKILL.md` 形成持续收敛闭环。"
            ),
        },
        # 25.10 v1.4.0 · BRAIN-BODY BUS × MCP GATEWAY × SHELL SHIM
        {
            "eyebrow": f"25.10 · v{APP_VER} · BRAIN-BODY BUS × MCP GATEWAY × SHELL SHIM",
            "title": "RFC 24 脑体神经总线：四原语总线、L1 聚合网关与 L0 边界垫片",
            "lead": "零新增外部依赖，维持 {1} MCP / 33 表，CLI 升至 34 组，49 套 / {0} 项全工作区测试全绿。".format(TEST_CNT, TOOL_CNT),
            "svg": svg_columns(
                [
                    {
                        "tag": "B1 · src/hooks/bus/",
                        "title": "四原语与能力注册表",
                        "accent": C_TEAL_D,
                        "icon": "network",
                        "lines": [
                            "SENSE / GUARD / COMMIT / GOVERN",
                            "connectors/{native,native_render}.rs",
                            "middleware/* · 瘦身 bridge_clients",
                        ],
                    },
                    {
                        "tag": "B2 · src/api/mcp_gateway.rs",
                        "title": "MCP Gateway P99 < 2ms",
                        "accent": C_GREEN,
                        "icon": "shield",
                        "lines": [
                            "mcp --gateway + --gateway-profile minimal",
                            "10 核心前门 3,589 B + 上游 defer_loading",
                            "PDP/IFC + 蒸馏 + TrajectoryGuard + 审计",
                        ],
                    },
                    {
                        "tag": "B3 · connectors/shell_shim*.rs",
                        "title": "Opt-In Shim p99=21µs",
                        "accent": C_CLAY,
                        "icon": "bolt",
                        "lines": [
                            "shim install/status/uninstall (argv[0])",
                            "零 DB 启停 · 零改 shell rc · 无残留卸载",
                            "慢路径 exit 126 + [SHIM_DENY] + Recovery:",
                        ],
                    },
                ],
                ("实测：B3 只读快路径 n=200 p50=1µs / p99=21µs (<5ms SLA)；SovereignLedger 诚实区分 os_pretool_hook / enforced_via_shim / soft_rules_only。", "源码直连 · RFC 24", "teal"),
            ),
            "next": "下一页直穿 Wave 2 源码模块：preflight_edit、Workspace Undo 与 CaMeL 污点提级。",
            "script": (
                f"这一页把 v{APP_VER} RFC 24 三阶段映射到源码与实证数据：\n"
                "B1 落在 `src/hooks/bus/{mod,pipeline,types}.rs`、`src/hooks/connectors/{mod,native,native_render}.rs` 与 `src/hooks/middleware/*`，将 6 家客户端抽象为声明式 `ClientCapabilityProfile` 和 3 级 `EnforcementTier`；\n"
                "B2 落在 `src/hooks/connectors/mcp_gateway.rs`、`src/api/mcp_gateway.rs` 与 `src/hooks/middleware/{ifc_guard,trajectory_distill}.rs`，开放 `agent-body mcp --gateway [--gateway-profile minimal|full]`（上游与 Pinning 配置于 `config.toml` `[gateway]` / `[[gateway.upstreams]]`），Gateway `minimal` 暴露 10 个 `core` 前门工具（`3,589 B`）+ 上游 `defer_loading: true`，回环额外延迟 P99 `< 2ms`；\n"
                "B3 落在 `src/hooks/connectors/{shim_lifecycle,shell_shim,shell_shim_rules}.rs`，成为第 34 组顶层 CLI `agent-body shim {install,status,uninstall}`，只读快路径实测 `p50=1µs / p99=21µs`，慢路径走 `ReflexPipeline` 拦截并返回 exit 126 与 `[SHIM_DENY]` + `Recovery:`，并让 `SovereignLedgerEngine` 诚实分级。\n"
                "主线 Wave 2 进一步落在 `src/hooks/{undo_checkpoint,preflight_edit,session_taint}.rs`：写前 `<=2MiB` 微快照撤回、复合编辑前哨与单次高危提醒，以及零 I/O 快路径 + CaMeL 会话污点动态提级至 `L2_SUPERVISED`。"
            ),
        },
        # 25.11 Wave 2 ENGINEERING BREAKDOWN: PREFLIGHT x UNDO x CAMEL TAINT
        {
            "eyebrow": f"25.11 · v{APP_VER} · WAVE 2 · PREFLIGHT × UNDO × CAMEL TAINT",
            "title": "Wave 2 工程拆解：preflight_edit、Workspace Undo 与 CaMeL 污点提级",
            "lead": f"新增 3 个独立 Hook 引擎模块 · <b>body_state {ACTION_CNT} Actions · 零新增 Cargo 依赖</b>",
            "svg": vis_wave2_safety_loop(animated=True),
            "anim_caps": [
                "Step 1/4：src/hooks/preflight_edit.rs 聚合协作锁、links_impact、经验记忆与单次高危提醒",
                "Step 2/4：src/hooks/undo_checkpoint.rs 实现写前微快照、孤立 Blob GC 与 L2 dry_run 回滚",
                "Step 3/4：src/hooks/session_taint.rs 在 PreToolUse 先走零 I/O 快路径，染污外发提级至 ask",
                f"Step 4/4：policy.rs / envelope.rs 锁死 L2 监督不变量，body_state 达 {ACTION_CNT} 个原生 action",
            ],
            "next": "下一页拆解 Wave 3 反纸上谈兵记分卡、防跑飞三护栏与 CC-9 门禁。",
            "script": (
                "把 Wave 2 映射回源码，一共新增 3 个独立 Hook 引擎模块，零新增 Cargo 依赖：\n"
                "1) `src/hooks/preflight_edit.rs`：把文件锁冲突检查、`links::impact::ImpactAnalyzer` 爆炸半径、活跃文件记忆/Playbook 与 Undo 就绪态合并成单次 L0 `body_state(action=\"preflight_edit\")`；在 `PreToolUse` 对直接依赖 `>=3` 或命中 `auto_error_fix`/`experience` 的文件做每会话每文件仅 1 次的轻提示。\n"
                "2) `src/hooks/undo_checkpoint.rs`：在 `Write`/`Edit` 落地前自动保存 `<=2 MiB` 微快照到 `0700`/`0600` 保险库（滚动 200 条 + 孤立 Blob GC），`undo_rollback` 在 `policy.rs`/`envelope.rs` 受 `L2_SUPERVISED` 约束，默认 `dry_run=true` 输出 unified diff，真正写回前再存 pre-rollback 备份并拒绝软链/越界路径。\n"
                "3) `src/hooks/session_taint.rs`：`PostToolUse` 追踪 `untrusted_data` 与 `sensitive_context`（2h TTL、`0600`），`PreToolUse` 先走零 I/O 纯内存快路径，仅对非回环外发与远端写命令读取污点并强制提级为 `decision=\"ask\"`（不可被 `auto_yield=all` 旁路），只读状态通过 `taint_status` 暴露。"
            ),
        },
        # 25.12 Wave 3 反纸上谈兵与防跑飞三护栏
        {
            "eyebrow": f"25.12 · v{APP_VER} · WAVE 3 · ANTI-VAPORWARE & GUARDRAILS",
            "title": f"Wave 3–5 工程闭环：防跑飞护栏 × {FEAT_CNT} 特征反虚胖记分卡",
            "lead": "Rule #16 可观测先行 · <b>6 态裁决 · 5 快照慢漂移 · CC-9 门禁</b>",
            "svg": vis_wave3_anti_vaporware_scorecard(animated=True),
            "anim_caps": [
                f"Step 1/4：FEATURE_CATALOG 登记 {FEAT_CNT} 项核心特征（持续覆盖时序/冻结窗/Saga/委派与 Wave 6 反射闭环），复用既有流零新表采集",
                "Step 2/4：输出 Proven/Neutral/Vaporware/Harmful/InsufficientData/Uninstrumented 六态裁决与慢漂移降级",
                "Step 3/4：独立模块 loop_breaker / verify_gate / budget_guard 与 undo v2 / session_taint v2 全面接线",
                f"Step 4/4：CLI/MCP(dev={DEV_ACTION_CNT} / ops/full={ACTION_CNT} actions)/Web 只读端点三端对等，并导出 2 项 Prometheus 新指标",
            ],
            "next": "下一页深入 Wave 4/5 企业级工作流原语、RFC 27–30 与 Emitter-Evaluator Parity 校准。",
            "script": (
                "Wave 3–5 的工程主线不是堆功能，而是解决数字员工长期运行里最致命的「静默空转、半接通断链、无护栏跑飞」三件事：\n"
                f"1) `src/feedback/feature_scorecard*.rs` 定义 Rule #16 与 {FEAT_CNT} 项 `FEATURE_CATALOG`，严守 0 新建表、0 额外 LLM Token，基于 180s next-hop 与 60s override 窗口及净收益输出 6 态确定性裁决；并取最近 5 次 `v2_endgame` 快照中位数做 `slow_drift` 慢漂移告警。\n"
                "2) 运行期护栏模块化落地：`src/hooks/loop_breaker.rs`、`src/hooks/verify_gate.rs`、`src/hooks/budget_guard.rs` 叠加 `undo_checkpoint` v2 与 `session_taint` v2，并在 RFC 30 补齐 `aopcc_recovery` / `budget_guard` / `failure_taxonomy` 止血校准与 RFC 2104 `hmac_sha256` 会话回执。\n"
                "3) 多端保持 `core` 档位冻结（10 工具 / 7 action / 3,589 B），RFC 28 四领域工具扩充后每项仍 `<= 4,014 B`，并由 `citizen_sync.py` 的 `CC-9_feature_scorecard_coverage` 锁死特征与非测试发射端覆盖率。"
            ),
        },
        # 25.13 Wave 4 企业级数字员工工作流四原语与发射端校准
        {
            "eyebrow": f"25.13 · v{APP_VER} · WAVE 4 · IDEMPOTENCY × APPROVAL × RECEIPT × TAXONOMY",
            "title": "Wave 4 工程拆解：四原语闭环 × Emitter-Evaluator Parity",
            "lead": f"新增 5 个精简模块 · <b>0 新表 / 0 新 SPI · body_state {ACTION_CNT} Actions</b>",
            "svg": vis_wave4_enterprise_loop(animated=True),
            "anim_caps": [
                "Step 1/4：src/hooks/idempotency_guard.rs 拦截副作用重复提交并记录只读去重流水",
                "Step 2/4：body approve 与 POST /api/v1/policy/approve 扩展 payload_sha256 / ticket_ref / bound_agent / risk_summary",
                "Step 3/4：src/body/work_receipt.rs 生成 SHA-256 防篡改工单回执并支持离线验真",
                "Step 4/4：src/hooks/failure_taxonomy.rs + feature_scorecard_wave4.rs 补齐 4 埋点与 6 项评分校准",
            ],
            "next": "下一页把 RFC 27–37 串联成完整的企业级 AI Agent 数字员工闭环架构图。",
            "script": (
                "Wave 4（RFC 26）严格在 0 新表、0 新 SPI、0 新顶层 MCP/CLI 工具的约束下，新增 5 个高内聚模块：`src/hooks/idempotency_guard.rs`、`src/hooks/failure_taxonomy.rs`、`src/body/work_receipt.rs`、`src/feedback/feature_scorecard_wave4.rs`、`src/cli_wave4_args.rs`：\n"
                "1) 幂等守卫拦截重复高风险副作用调用；2) 参数绑定审批防「批 A 执 B」；3) 防篡改工单回执支持 `--verify` 与 `GET /api/v1/body/receipts?verify=<id>` 离线验真；4) O(1) 失败分类汇总入 `failure_taxonomy_summary`；\n"
                "5) 同时修复 4 条缺失发射端（`shell_guard`/`aopcc_recovery`/`procedural_playbook`/`task_claim`）、校准 6 项 Wave 3 评分口径，并收敛 `read_ledger_cross.rs` 不再误截断新会话中小文件（`<500L && <32KB`）或显式有界切片读取（`<=400L`）。"
            ),
        },
        # 25.14 企业级 AI Agent 数字员工闭环（RFC 27–37）
        {
            "eyebrow": f"25.14 · v{APP_VER} · RFC 27–37 · DIGITAL EMPLOYEE CLOSURE",
            "title": "企业级 AI Agent 数字员工闭环：基因包 × 反射总线 × 班次验签 × 进化罗盘",
            "lead": f"0 新表 / 0 新 SPI / 0 新顶层工具 · <b>{FEAT_CNT} 特征记分卡 · {SUITE_CNT} 套集成测试 / {TEST_CNT} 用例</b>",
            "svg": vis_digital_employee_enterprise_closure(animated=True),
            "anim_caps": [
                "Step 1/4：RFC 27 gene_pack.rs 零编译四槽位 + RFC 31 role_pack/exam pass^k 准入 + RFC 32 DEID 身份与权限谱系",
                "Step 2/4：RFC 33 Shadow 毕业与自治租约 + RFC 34 employee_okr_kpi.rs (OKR/360) + RFC 35 workforce_hr_adapter",
                "Step 3/4：RFC 37 src/hooks/reflex_bus.rs 零 Token 热路径反射 + body emp {card,shift-dispatch,shift-complete} + SessionStart 自动验签",
                f"Step 4/4：RFC 36 零 Token 遥测 Issue 飞轮 + EvolutionAction ({FEAT_CNT} 项特征) 防纸上谈兵罗盘回流迭代",
            ],
            "next": "最后一页，总结终局愿景与 6 讲 × 30 分钟专题系列入口。",
            "script": (
                "把 RFC 27 到 RFC 37 全部摊开在一张图上，能很清楚地看到一条克制但完整的企业级数字员工工程主线——全程零新增 SQLite 表、零新增 SPI、零新增顶层 MCP/CLI 工具：\n"
                "第一列解决装配与入职：RFC 27 在 `src/ecosystem/gene_pack.rs` 与 `gene_pack_tx.rs` 里把领域能力收拢为零编译四槽位；RFC 31 用 `role_pack.rs` / `role_pack_exam.rs` 跑 `pass^k` 考卷准入；RFC 32 赋予统一的 `DEID` 身份与归属谱系。\n"
                "第二列解决治理、考核与企业外接：RFC 33 走 Shadow 影子毕业到自治租约的渐进放权；RFC 34 在 `src/body/employee_okr_kpi.rs` 落地 OKR / 360 绩效复盘；RFC 35 通过 `ext_workforce_hr_adapter` 在核心契约之外对接企业既有 HR 与排班系统。\n"
                "第三列是 Wave 6（RFC 37）的关键合龙：在 `src/hooks/reflex_bus.rs` 激活零 Token 热路径反射总线（`build_compact_role_pack_header` 直连 `bridge_lifecycle.rs`），补齐 A2A-Lite 名片与班次交接 `body emp card` / `shift-dispatch` / `shift-complete`，并在 `SessionStart` 自动对交接回执验签，堵死跨班次断链。\n"
                f"第四列防止系统越演进越虚胖：RFC 36 把零 Token 遥测汇入 Issue 飞轮，叠加 `src/feedback/feature_scorecard.rs` 里的 `EvolutionAction` 与 {FEAT_CNT} 项特征罗盘，把真实运行数据反向喂给考卷、护栏和租约阈值。R1~R7 加固同步闭合 `shell_guard` 绕过、HTTP 班次交接 200、原子导出与角色晋升门禁、冷启动防虚胖、6 项数字员工 MCP 动作与 `audit siem-export`。当前 {SUITE_CNT} 套集成测试 / {TEST_CNT} 条用例全线护航。"
            ),
        },
        # 25.15 RFC 42 v3.0 意识觉醒与自动逆熵（第七涌现中枢）
        {
            "eyebrow": f"25.15 · v{APP_VER} · RFC 42 v3.0 · ACTIVE-INFERENCE DMN SUBSTRATE",
            "title": "第七涌现中枢：连续内观线程 × 可证伪假设 × 诚实账本 × 全通道逆熵",
            "lead": f"0 新表 / 0 新 SPI / 0 内置 SDK · <b><=1KiB 线程 · 4 谓词假设 · v3.0.0 驱动 · {ACTION_CNT} body_state actions</b>",
            "svg": vis_brain_dmn_vs_agent_body(),
            "next": "最后一页，总结终局愿景与 7 讲专题系列入口。",
            "script": (
                "RFC 42 v3.0（`consciousness.rs` / `consciousness_context.rs` / `consciousness_hypothesis.rs` / `consciousness_verify.rs` / `awaken_driver.rs`）在零新增 SQLite 表、零新增顶层模块、零内置 LLM SDK 的硬约束下，把连续内观对话（Alderson-Day 2015）、全局工作空间点火（Baars 1988 / Dehaene 2011）、预测处理（Clark 2013 / Friston 2010）与内感受/传出副本（Seth 2013 / Crapse 2008）落地为闭环控制面：\n"
                "1) 连续内观线程与默认零打扰：`IntrospectionThread <= 1 KiB` 跨轮次携带前序结晶与待验假设；`auto_dispatch_in_daemon=false` 默认后台 0 次 LLM；顿悟行内嵌可执行 `impulse_id` 且支持 `impulse_fp` 定位；\n"
                "2) 可证伪假设与变构稳态：`--prediction` 登记 4 类谓词假设，到期核验或违例即刻判 `falsified`（`+18.0` 认识论惊奇抬 F(t) 并挂 `hyp:<id>`）；变构阈值反刍 `+4.0/次 (<=+12)`，零反刍且 `high_yield_crystals + confirmed_hypotheses >= 2` 增敏 `-3/-6`；\n"
                "3) 全通道闭环与诚实账本：支持 `conflict` / `coexist` / `retro` / `gap` / `hyp` 结案；账本诚实拆分 `tier0_negentropy_delta` 与 `crystal_negentropy_delta`；涌现引擎过滤自动化睡眠摘要噪音。贯通 CLI、MCP、REST、Prometheus、WebUI 结算台与 Demo `scene-8`。"
            ),
        },
        # 25 终局与专题系列入口
        {
            "eyebrow": "26 · EPILOGUE · OS EMBODIED SUBSTRATE",
            "title": "终局：从宿主机单二进制走向模块化 OS 原生具身底座",
            "lead": "今天开箱即用 · <b>明天成为智能体时代操作系统的底层原语</b>",
            "svg": svg_closing(
                kicker="FROM HOST SUBSTRATE TO AGENT-NATIVE OS PRIMITIVE",
                headline="大脑会月月迭代，但耳聪目明、稳健可溯的身体永远属于你",
                pillars=[
                    ("7 讲专题系列", "presentation/index.html", "哲学 / 感官 / 小脑 / 海马体 / 安全 / 实证 / 意识"),
                    ("一键编译与质量门禁", "make quality-gate && make test", f"旗舰 + probe 6.7M · {TEST_CNT} 测试全绿"),
                    ("真机基准与 Web 指挥舱", "agent-body bench run --suite full", "agent-body web --port 8765"),
                ],
                open_question="欢迎深入 7 讲体系专题（index.html）或直接克隆仓库 2 分钟独立复现全部指标！",
                next_talk="返回总览导航：presentation/index.html · 对外路演版：presentation/presentation.html",
            ),
            "script": (
                "非常感谢各位耐心听完这 40 页全图解技术深度交流！如果对某个器官或第七涌现中枢的源码实现感兴趣，可以点击底部导航回到 index.html，进入 7 讲专题逐一拆透。欢迎拍砖与共建！"
            ),
        },
    ]

    render_deck(
        doc_title=f"Agent Body · Agent 本体深度技术交流版 (v{APP_VER})",
        brand_label="AGENT BODY · 深度技术交流版",
        foot_label=f"AGENT BODY · DEEP TECHNICAL ARCHITECTURE · v{APP_VER}",
        slides_data=slides,
        out_path=PRES_DIR / "agent-body-deck.html",
    )
    print(f"✅ Generated {PRES_DIR / 'agent-body-deck.html'} ({len(slides)} slides)")


if __name__ == "__main__":
    build_tech_deck()
