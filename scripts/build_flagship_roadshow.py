#!/usr/bin/env python3
"""Build presentation/presentation.html (17-slide Visual-First Executive Roadshow Deck).

Decks-as-Code generator using bespoke vector diagrams & iconic blueprints.
Grounded 100% in Agent Body source code (via evolution_manifest SSoT), live Benchmark v4.1,
and live performance telemetry.
"""

from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from deck_visuals_consciousness import vis_brain_dmn_vs_agent_body
from deck_engine import (
    C_CLAY,
    C_GOLD,
    C_GREEN,
    C_GREEN_L,
    C_CLAY_L,
    C_TEAL,
    C_TEAL_2,
    C_TEAL_D,
    C_TEAL_L,
    C_GOLD_L,
    render_deck,
    svg_bars,
    svg_closing,
    svg_columns,
    svg_compare_rows,
    svg_matrix_2x2,
    vis_agent_usage_mcp_hook_skill,
    vis_aopcc_highway,
    vis_perf_telemetry,
    vis_benchmark_pareto,
    vis_blind_agent_scene,
    vis_brain_body_anatomy,
    vis_comparative_scale,
    vis_competitor_arena,
    vis_cover_visual,
    vis_do_dont_wall,
    vis_env_change_to_db_pipeline,
    vis_handoff_capsule,
    vis_host_graph_federation,
    vis_microkernel_hub,
    vis_parity_console,
    vis_quality_gates,
    vis_security_dual_audit,
    vis_strategic_moat_triad,
    vis_wave2_safety_loop,
    vis_enterprise_digital_employee_loop,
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


def build_roadshow_deck() -> None:
    slides = [
        # 01 视觉封面 · 脑体分离主插画
        {
            "cover": True,
            "eyebrow": "封面 · 路演总览",
            "title": "Agent Body · 脑体分离的宿主机具身底座",
            "svg": vis_cover_visual(
                kicker=f"AGENT BODY · EXECUTIVE ROADSHOW · v{APP_VER}",
                title="Agent 本体",
                en_sub="Brain-Body Separation · Embodied Host Substrate",
                tagline="瞬态大模型是可热切换的大脑 · 本系统是永驻宿主机的身体",
                badges=[
                    ("-47.3%", "长任务 A/B 省费", C_TEAL),
                    ("-99.2%", "微基准检索压缩", C_GREEN),
                    (f"{TOOL_CNT} MCP", f"{MOD_CNT} 模块 · {TEST_CNT} 测", C_CLAY),
                ],
                theme="roadshow",
                right_tag=f"图解蓝图 · 对外路演版 (30 页) · Bench v{BENCH_VER}",
            ),
            "script": (
                "各位好，今天用十五到二十分钟，向大家完整汇报一个从真实工程痛点里长出来的开源项目——Agent Body，中文我们叫它「Agent 本体」。\n"
                "先看封面右边这幅脑体分离解剖图：最上面是随时可热插拔的大模型大脑（Claude Code、Antigravity、Cursor、Cron）；中间是统一神经总线；下面永驻宿主机的六大生理器官，共同构成 Agent 贴地的「物理身体」。\n"
                f"在微内核与可观测体系之外，v{APP_VER} 补齐了脑体神经总线（MCP Gateway + Opt-In Shell Shim）与安全控制面：全工作区 {TEST_CNT} 项测试与门禁全绿。我们也坚持双口径诚实汇报——真实长任务 Track 3 实测 cache_inclusive -47.28% / uncached -19.29%（冷启动 Track 1 为 +1.11%），微基准 Bench v{BENCH_VER} 检索探索压缩 -99.23%、质量升至 98.0 (+64.2)。"
            ),
        },
        # 02 比较优势 · 算力分工天平
        {
            "eyebrow": "01 · COMPARATIVE ADVANTAGE",
            "title": "比较优势：让昂贵大脑专攻创造，把物理杂务交给底座",
            "lead": "云端推理极贵且失忆 · <b>本地本体 0.2ms 确定性 0 Token</b>",
            "svg": vis_comparative_scale(animated=True),
            "anim_caps": [
                "Step 1/4：云端 LLM 大脑擅长高阶推理，但冷启动失忆、看不见宿主机物理态",
                "Step 2/4：物理探索延迟 3,000ms vs 0.2ms（快 15,000 倍），检索探索 Token 省 99.23%",
                "Step 3/4：Rust 单二进制永驻本机，零云端 Token 守候感官、防撞与连续状态",
                "Step 4/4：硅谷物业 → 决策幕僚 → 脑体分离，实现信息密度 94.5 倍跃升",
            ],
            "next": "当大脑没有这具身体时，每天在真实开发机上会发生什么？看翻车现场。",
            "script": (
                "这个项目的起心动念，来自经济学里最朴素的一个词：比较优势。\n"
                "硅谷创业者能一周沉浸写代码，是因为物业把吃住琐事全包了；主帅专攻拍板，是因为幕僚管好档案与避坑。\n"
                "转头看今天的 AI Agent：我们花着昂贵的 Token 请最聪明的大模型干活，结果它大量时间都在反复 ls、grep、查端口、猜路径。它缺的不是更高智商，而是一具永驻机器、0.2 毫秒看清环境并拦住低级失误的「身体」。"
            ),
        },
        # 03 痛点 · 蒙眼大脑五连翻车现场
        {
            "eyebrow": "02 · THE BLIND AGENT SCENE",
            "title": "PostgreSQL 调研惨案：蒙眼大脑的五连翻车现场",
            "lead": "50 个记忆项目只管「聊过什么」，<b>对物理现实视而不见</b>",
            "svg": vis_blind_agent_scene(animated=True),
            "anim_caps": [
                "Step 1/4：无本体的 LLM 就像戴着眼罩的大脑，只记得聊天记录，看不见宿主机",
                "Step 2/4：重复 git clone PG 源码爆磁盘，直接 bind 撞上已占用的 :5432 端口",
                "Step 3/4：误改共享脚本剪断上游 Cron 电缆，随手乱丢文件扫爆 60 万 Token 噪音",
                "Step 4/4：切换 IDE 或会话中断即 100% 失忆——Agent Body 专治这五大物理硬伤",
            ],
            "next": "为了彻底根治这五种翻车，我们把架构升维为「脑体分离」。",
            "script": (
                "看这幅真实开发机事故现场图：我经常让 Agent 调研 PostgreSQL 源码，以前每次开新会话，它不知道本地早就浅克隆好了源码、建好了 CodeGraph，上来又重 clone 编译浪费半小时。\n"
                "更致命的是另外四撞：撞端口、剪断上游 Cron 线、扫爆 node_modules 污染目录、换个客户端直接失忆。\n"
                "市面上几十个记忆项目都在卷「对话摘要」，却漏掉了宿主机物理世界这五件硬事。这正是 Agent Body 存在的根本理由。"
            ),
        },
        # 04 范式跃迁 · 脑体分离解剖图
        {
            "eyebrow": "03 · BRAIN-BODY ANATOMY",
            "title": "范式跃迁：可热插拔的瞬态大脑 × 永驻宿主的六大器官",
            "lead": f"Rust 单二进制 · <b>{MOD_CNT} 模块 · {TOOL_CNT} MCP · {SPI_CNT} SPI</b>",
            "svg": vis_brain_body_anatomy(animated=True),
            "anim_caps": [
                "Step 1/3：顶部 Claude / Antigravity / Cursor / Cron 均是可随时热插拔的无状态大脑",
                f"Step 2/3：统一神经总线将 {TOOL_CNT} MCP、34 CLI、7 大 Hook 与 Web 指挥舱无缝桥接",
                "Step 3/3：永驻宿主机的六大生理器官：感官、小脑、海马体、脊柱、免疫与联邦",
            ],
            "next": "接上身体后，一次真实任务里 Agent 怎么经 MCP 和硬 Hook 使用它？删掉自带 skills 目录还能找对技能吗？",
            "script": (
                "想明白痛点之后，我们确立了第一性原理：脑体分离。\n"
                "不论今天用 Antigravity、Claude Code、Cursor 还是凌晨 Cron，它们都是随时可拔插的大脑；而 Agent Body 通过统一神经总线常驻你的宿主机。\n"
                "机身内部严格划分为六大器官：感官图谱、小脑反射、海马体接力、规约脊柱、免疫代谢与多体联邦——全部收进一个零外部依赖的 Rust 单二进制。"
            ),
        },
        # 05 调用实战 · MCP × 硬 Hook 协同与清空客户端 Skills 目录后的精准路由
        {
            "eyebrow": "04 · USAGE IN ACTION · MCP × HOOK × SKILL ROUTE",
            "title": "调用实战：Agent 如何经 MCP × 硬 Hook 与冷库按需唤醒 SKILL",
            "lead": "用 <b>skill audit → vault-park → wake</b> 瘦身常驻描述税 · <b>FTS5 + 4 因子打分返回 Top-K</b>",
            "svg": vis_agent_usage_mcp_hook_skill(animated=True),
            "anim_caps": [
                f"Step 1/4：硬 Hook（开工 brief / 写前防撞 / 写后建档与自愈）× {TOOL_CNT} 个 MCP 按需调用双轨协同",
                "Step 2/4：先 skill audit 量化常驻税，再 vault-park 迁入 skill_vault 冷库（不删源技能）",
                "Step 3/4：运行任务时调 body_skill_route，经 FTS5 BM25 粗召回 + rank_skills 打分 + 预算裁剪",
                "Step 4/4：按需 Inject 或带 TTL 临时 Stage 唤醒 Top-K，SessionEnd 自动 unstage 省税",
            ],
            "next": "看清一次完整调用后，深入第一器官：宿主机三层证据感官图谱与环境变化实时同步。",
            "script": (
                "很多人好奇：接上 Agent Body 后，大模型干活到底是一条什么链路？我们直接用一次真实任务来拆解。\n"
                "第一步是 `SessionStart` 硬 Hook：你在 Claude 或 Antigravity 里刚一开会话，`hooks.json` 自动拉起 `body_bridge.py` 执行 `agent-body brief`，零轮次把宿主机工具、活跃端口、≤120 Token 的 AOPCC 乐观租约和上一棒 150 Token 接力胶囊注入上下文。\n"
                "第二步是任务中主动调 MCP：比如要排查 PostgreSQL 慢 SQL，大脑调用 `body_skill_route` 查技能、调 `body_fact_query` 查端口、调 `body_codegraph_bridge` 看函数调用、用 `body_lock_acquire` 锁目录。\n"
                "第三步和第四步是动手前后的确定性硬 Hook：准备 `write_file` 或 `run_command` 时，`PreToolUse` 自动放行安全读或直连，拦截端口撞车、目录锁冲突与 `~/.ssh` 等红线；执行完成后 `PostToolUse` 异步写穿建档，万一碰壁则在 2 毫秒内塞回替代端口自愈处方。\n"
                "再回答一个高频实战问题：客户端把上百个 SKILL 的描述全塞进 System Prompt 怎么瘦身？\n"
                "正确姿势不是硬删用户目录，而是走无损冷库：`agent-body skill audit` 先诚实量化常驻描述税，`vault-park` 把低频技能搬进 `~/.agent-body/skill_vault/`，也可托管在 `<workspace>/skills/`。运行任务时，大脑调用 `body_skill_route(intent, budget=600)` 确定性返回 Top-K 路径，再经 `skill wake` 走 `Inject`（一次性注入）或 `Stage`（TTL 软链 + `SessionEnd` 自动 `unstage`），随时可 `vault-restore` 还原。"
            ),
        },
        # 06 器官 1 · 宿主机三层证据图谱与 CodeGraph 显微镜
        {
            "eyebrow": "05 · ORGAN 1 · HOST REALITY GRAPH",
            "title": "感觉神经：L1 / L2 / L3 证据分层图谱 × CodeGraph 显微镜",
            "lead": "绝不把「语义相似」当「物理因果」 · <b>连通度 0.5% → 100%</b>",
            "svg": vis_host_graph_federation(animated=True),
            "anim_caps": [
                "Step 1/4：L1 物理硬依赖（实线粗边 w=0.95+）：Systemd → 活进程 PID → :5432 端口",
                "Step 2/4：L2 结构上卷（中虚线 w=0.72）：将 4,985 条文件引用聚合成宏观项目关系",
                "Step 3/4：L3 语义近邻（琥珀点线 Top-3）：仅作跨项目探索，严禁冒充硬因果",
                "Step 4/4：右侧 CodeGraph 显微镜直接穿透微观 AST 函数调用，3 跳推演仅 148 μs",
            ],
            "next": "地图画好了，但宿主机上的文件、进程和端口每分钟都在变——这些变化如何实时落入数据库？",
            "script": (
                "很多图谱方案把语义相似混成物理依赖，查爆炸半径全是误报。\n"
                "我们用三层线型彻底隔离证据强度：L1 实线是 Systemd 到进程到端口的物理硬依赖；L2 把近五千条文件引用上卷成项目拓扑，把 216 个工程的连通率从 0.5% 拉到 100%；L3 语义边严格限 Top-3 防污染。\n"
                "需要下钻到函数 AST 调用链时，右侧透镜直接桥接 CodeGraph，做到宏微联邦、各司其职。"
            ),
        },
        # 07 环境同步 · 宿主机环境变化如何实时落入数据库
        {
            "eyebrow": "06 · REALTIME SYNC · ENV CHANGE TO DB",
            "title": "环境同步：宿主机变化如何实时落入本体数据库？",
            "lead": "4 通道感知 × 净化筛选 × <b>SQLite FTS5 Trigger 自动同步 × 删改写穿级联</b>",
            "svg": vis_env_change_to_db_pipeline(animated=True),
            "anim_caps": [
                "Step 1/4：四大采集通道——inotify 文件监听 / PostToolUse 回写 / 60s /proc 探针 / 1800s 巡检",
                "Step 2/4：净化筛选与写穿级联——内容改写自动将旧向量标 stale；文件删除瞬时清理边、节点与记忆",
                f"Step 3/4：{SPI_CNT} SPI 落盘三引擎——assets/skills_catalog 靠数据库 AFTER Trigger 自动同步 FTS5 虚表",
                "Step 4/4：EventBus 触发配置流水线与 Web SSE 实时推送，下次 brief/changes_since 毫秒可见",
            ],
            "next": "看清了物理世界与实时同步，但事事事前查询会不会太慢？看小脑反射 AOPCC 的破局。",
            "script": (
                "既然身体是宿主机的物理底座，那么机器上一旦新建文件、删除脚本、重启服务或者换了端口，数据库怎么才能不发霉、实时反映这些变化？\n"
                "Agent Body 靠「四通道采集 + 用户态三道同步写穿屏障 + 数据库触发器」完成闭环（非 eBPF、零内核特权、无后台异步竞态）：\n"
                "首先看实时屏障：1) Pre/Post Hook 内联同步写穿失效（写入完毕当场刷新元数据与失效旧索引）；2) Shell 写重定向路径追踪（`>`/`>>`/`tee`/`cp`/`mv`/`sed -i` 等）；3) 读时 `stat`（mtime/size/sha256）屏障实时兜底。\n"
                "再看四条采集通道：第一条是常驻守护进程的 `FileWatcher`（Linux `inotify` / macOS `FSEvents`），启动时就跳过 `.git`/`target`/`node_modules` 等黑名单目录，新目录自动补挂，500 毫秒防抖后交给 `ChangeHandler`；第二条是 Agent 每次 `write_file`/`edit_file` 或 `git post-commit` 后，由 `PostToolUse` 钩子触发 `AutoSyncEngine` 秒级回写；第三条是每 60 秒 `EnvCollector` 0.2 毫秒直读 `/proc` 与监听端口，过滤 95% 系统底噪并脱敏后事务级替换 `active_processes` 快照；第四条是每 1800 秒在独立 OS 线程跑 `BackgroundScheduler`，由 `FreshnessReconciler` 兜底比对磁盘与数据库。\n"
                "中间是净化与写穿机制：新增或修改时，先过白黑灰门禁与 `NoiseFilter`，抽取元数据与正文，一旦 `merge_with_existing_asset` 发现内容哈希变了，立刻把旧向量标成 `stale`；如果是删除文件或关闭端口，则把资产标 `missing`（FTS 检索强制只查 `active`），同步删掉 `links` 断链、`fact_nodes` 幽灵节点并归档旧摘要记忆。\n"
                "最后看右边落盘：`assets` 和 `skills_catalog` 均配了 SQLite `AFTER INSERT/UPDATE/DELETE` 触发器，主表一动，6 列 `assets_fts` 和 `skills_catalog_fts` 自动原子同步，并通过 `EventBus` 推给 Web 指挥舱 SSE，保证大脑下一毫秒拿到的永远是热腾腾的物理真值。"
            ),
        },
        # 08 器官 2 · 小脑反射 AOPCC 高速 ETC 立交
        {
            "eyebrow": "07 · ORGAN 2 · CEREBELLUM & AOPCC",
            "title": "小脑反射：ETC 乐观直通 + 红灯悲观门禁，消灭整轮对话税",
            "lead": "W15 实测：<b>Token -83.9% · 质量 52 → 100 · 加速 3.22x</b>",
            "svg": vis_aopcc_highway(animated=True),
            "anim_caps": [
                "Step 1/4：事前全查虽仅 1ms，却迫使 LLM 多走一整轮推理（2~4s + 10k tok 对话税）",
                "Step 2/4：SessionStart 签发 <=120 tok MVCC 租约，由三态分类器实时分流",
                "Step 3/4：可逆客户端走 ETC 绿道 0 额外轮直飞；bind / 高危写走红灯铁闸 1ms 拦截",
                "Step 4/4：偶发碰壁时 PostToolUse <2ms 反查宿主吐出替代处方并自动降级旧租约",
            ],
            "next": "单次执行又快又稳，那切换大模型或会话中断时，如何做到「换脑不失忆」？",
            "script": (
                "这一页的灵感直接来自数据库并发控制。事前全查虽然本地只要 1 毫秒，但大模型为此多走一整轮对话要付 2 到 4 秒和上万 Token——这就是整轮对话税。\n"
                "所以我们把执行回路做成高速 ETC 立交：开工签发 120 Token 以内的 MVCC 租约，psql 直连和写 /tmp 走 ETC 绿道飞驰；bind 端口和高危写走红灯铁闸 1 毫秒拦死；万一绿道碰壁，底部应急环 2 毫秒反查宿主机塞回替代端口并自动降级租约。"
            ),
        },
        # 07 器官 3 · 海马体发光接力胶囊
        {
            "eyebrow": "08 · ORGAN 3 · HIPPOCAMPUS CAPSULE",
            "title": "海马体接力：50,000 tok 聊天山 vs 150 tok 发光胶囊",
            "lead": "DQ5 鲜活度 100% · <b>W17 接力省 92.7% Token · 10ms 唤醒</b>",
            "svg": vis_handoff_capsule(animated=True),
            "anim_caps": [
                "Step 1/2：传统换脑拖着 5 万 Token 历史噪音重扫 20 分钟；本体压缩为 150 tok 脱敏胶囊",
                "Step 2/2：上午 Claude 封存 → 底座保险箱 → 下午 Antigravity 10ms 续跑 → 凌晨 Cron 接棒",
            ],
            "next": "记忆保鲜且可接力，再看如何让记忆学会纠错免疫、把事实细化到多模态内容与手工收工录入。",
            "script": (
                "传统记忆库既会发霉，又绑定在单一客户端壳里。我们不仅在底层用写穿失效把 589 项现网鲜活度做到 100%，更把跨大脑接力做成了一枚发光的 150 Token 胶囊。\n"
                "看上方体积对比：左边是五万 Token 的聊天垃圾山，右边是只含未竟目标、变更文件、避坑红线和脱敏锁印的微型胶囊。上午 Claude 写到一半，下午换 Antigravity 10 毫秒着陆直接续跑。接下来这页，我们看看如何进一步治好「错误记忆反复召回」和「多模态事实看不见」两个硬骨头。"
            ),
        },
        # 新增页 A · 记忆免疫与事实深化
        {
            "eyebrow": "08.5 · LIVING GOVERNANCE I · MEMORY & FACT",
            "title": "记忆免疫与事实深化：降级熔断、权威覆盖与多模态收工录入",
            "lead": "不只「记住」，更能<b>纠错、防成环、切片到段落、收工三端录入</b>",
            "svg": svg_matrix_2x2(
                [
                    {
                        "tag": "MEMORY DEMOTION",
                        "title": "错误召回分级降级与熔断",
                        "accent": C_CLAY,
                        "bg": C_CLAY_L,
                        "lines": [
                            "memories 新增 demote_count/reason/at",
                            "误导召回即刻降权，多次错误自动熔断",
                            "全检索通道过滤 + 支持 restore 恢复",
                        ],
                    },
                    {
                        "tag": "ATOMIC OVERRIDE",
                        "title": "矛盾/修订记忆原子权威覆盖",
                        "accent": C_TEAL,
                        "bg": C_TEAL_L,
                        "lines": [
                            "Append-Only 不可变血缘，拒绝硬删篡改",
                            "keep_existing 前向克隆防成环 · N→1 覆盖",
                            "自动清扫被淘汰节点孤儿 contradiction_refs",
                        ],
                    },
                    {
                        "tag": "MULTIMODAL SEGMENTS",
                        "title": "内容级与多模态语义切片",
                        "accent": C_GREEN,
                        "bg": C_GREEN_L,
                        "lines": [
                            "asset_segments + FTS5 独立双表检索",
                            "纯 Rust 抽 .docx/.xlsx/.pptx/PDF/字幕/PNG",
                            "可选本地 Ollama L2 语义增强，零云端上传",
                        ],
                    },
                    {
                        "tag": "MANUAL FACT ENTRY",
                        "title": "事实层三端手工收工录入",
                        "accent": C_GOLD,
                        "bg": C_GOLD_L,
                        "lines": [
                            "Assets / Segments / Nodes / Edges 统一维护",
                            "MCP(10 fact_*) · CLI · WebUI 1:1:1 同源",
                            "merge 增量合并 + fencing_token 防脑裂",
                        ],
                    },
                ],
                footer_banner="CLI：memory demote/conflicts/override · asset segments · fact manual  |  WebUI 指挥舱实时同源",
            ),
            "next": "看清记忆纠错与事实深化后，再看第四器官：规约脊柱如何粉碎 60 万 Token 上下文爆炸。",
            "script": (
                "做久了生产级 Agent，你会发现光能「存和搜」远远不够——真正毁掉信任的是四件事：错误记忆反复冒头、新旧结论打架、多模态文档只存个文件名、以及收工时 AI 发现的新事实没法手工沉淀。\n"
                "我们在最新版本里把这四块拼图一次补齐：左上，错误召回支持分级降级与熔断，彻底不再二次误导；右上，遇到矛盾或修订过的记忆，走 Append-Only 原子权威覆盖，`keep_existing` 前向克隆破环、`replace_with_new` 支持 N→1 多源覆盖，并自动清扫孤儿冲突引用；左下，把事实细化到 `asset_segments` 内容切片与多模态语义，纯 Rust 直解 Office/PDF/字幕/PNG 元数据；右下，开放事实层 1:1:1 三端手工收工录入工作台，带协作锁 `fencing_token` 防脑裂。"
            ),
        },
        # 08 器官 4 · 规约脊柱与 Context 防爆压缩柱状图
        {
            "eyebrow": "09 · ORGAN 4 · GOVERNANCE SPINE",
            "title": "规约脊柱：百级 SKILL 609k → 358 tok (-99.9%) 与 41 μs 放置",
            "lead": "三层渐进披露防爆路由 · <b>搬移纠偏自演化学习</b>",
            "svg": svg_bars(
                title_left=f"治理与防爆实测压缩率（Benchmark v{BENCH_VER} 真机数据）",
                rows=[
                    ("W7 百级 SKILL 防爆路由 (609k → 358t)", 99.9, "-99.9%", "密度 838x", C_TEAL_D),
                    ("W1 宿主工具语义发现 (21k → 119t)", 99.4, "-99.4%", "加速 565x", C_TEAL),
                    ("W5 三跳爆炸半径推演 (613 → 23t)", 96.2, "-96.2%", "M1 148 μs", C_TEAL_2),
                    ("W3 敲门不进屋阻断噪音 (534 文件)", 95.8, "-95.8%", "10/10 命中", C_GREEN),
                    ("W4 8 类资产放置合规门禁", 73.1, "-73.1%", "M3 41 μs", C_CLAY),
                ],
                footer_text="白名单深挖 · 黑名单敲门不进屋 · 用户手动搬移文件自动聚类沉淀新规约 (PlacementLearner)",
            ),
            "next": "能力越强，安全边界越必须铁板一块。看第五器官：纵深防御与双域审计。",
            "script": (
                "今天很多团队给 Agent 挂了一百多个 SKILL，一开工上下文就被塞掉几十万 Token。看图上第一根柱子：W7 场景下，Context 防爆路由按任务意图只披露最相关的微型索引，把 60.9 万 Token 压到 358，压缩率 99.9%，信息密度飙升 838 倍。\n"
                "同时 8 大资产放置引擎 41 微秒管住文件放哪儿，主人一搬移还能自动学会新习惯。"
            ),
        },
        # 09 器官 5 · 纵深安全盾牌与双域审计漏斗
        {
            "eyebrow": "10 · ORGAN 5 · SECURITY & DUAL AUDIT",
            "title": "免疫系统：四道纵深安全铁闸 × IN / OUT 双域审计黑匣子",
            "lead": "DQ4 凭据零落盘 100% · <b>DQ7 双域留痕 100% · 60s 折叠防洪</b>",
            "svg": vis_security_dual_audit(animated=True),
            "anim_caps": [
                "Step 1/2：左侧四道铁闸——全链路脱敏、抗提示词投毒、防命令注入、0600 最小权限",
                "Step 2/2：右侧双域监控——大脑调用 + 后台守护进程同步汇聚 60s 漏斗并盖 SHA-256 钢印",
            ],
            "next": "单机安全稳如磐石后，看本体自身如何通过内生等待事件与基线差分完成自我体检。",
            "script": (
                "把一台机器托付给 Agent 本体，安全与透明是底线。左边是四道安全铁闸：密钥零落盘、清洗外部仓库提示词投毒、POSIX 转义防注入、/etc/shadow 和 ~/.ssh 物理禁区 100% 拦停。\n"
                "右边是双域审计黑匣子：不只审大模型，连本体自己的后台巡检、GC 和自愈也 100% 经过 60 秒折叠防洪后盖上 SHA-256 指纹记账，彻底消灭黑盒自治。"
            ),
        },
        # 10 器官 6 · 内生性能体检与 600% CPU 根治曲线
        {
            "eyebrow": "11 · ORGAN 6 · BUILT-IN PERF & TELEMETRY",
            "title": "内生代谢：把无锁等待事件与基线体检装进本体，根治 600% CPU 尖峰",
            "lead": "6 类 18 等待事件 (&lt;100ns) · <b>Prometheus /metrics + W3C Trace</b>",
            "svg": vis_perf_telemetry(animated=True),
            "anim_caps": [
                "Step 1/2：左侧 6 类 18 等待事件无锁直方图 (<100ns) + /proc/self 零特权实时探针",
                "Step 2/2：右侧真实事故曲线——DIAG 秒级定位 600% CPU / 1.3G 尖峰并 L1 压降至 <2%",
            ],
            "next": "单机安全稳如磐石、内生体检实时兜底之前，先看活体生态四大自愈治理闭环。",
            "script": (
                "作为系统老兵，我们在生产排查过一次 DuckDB 并发把 CPU 打到 600%、内存冲到 1.3G 的事故后，决定将无锁 Wait Events、性能黄金基线快照差分和 DIAG 瓶颈自诊原生写进本体。\n"
                "看右边这条真实压降曲线：不到 100 纳秒的无锁埋点精准定位锁与内存瓶颈，一键 L1 调优触发内存收缩与堆页归还，常驻压回 2% CPU 与 90MB 以内。"
            ),
        },
        # 新增页 B · 活体生态治理四大闭环
        {
            "eyebrow": "11.5 · LIVING GOVERNANCE II · ECOSYSTEM & ANTI-ENTROPY",
            "title": "活体生态治理：冷库真唤醒、4D 资产防重、实证回收与 6D 反熵增",
            "lead": "治好「越用越乱、越用越胖、服务空转、图谱发霉」四大长期熵增病",
            "svg": svg_compare_rows(
                headers=("传统多 Agent 越用越乱", "治理维度", "Agent Body 活体自愈闭环"),
                rows=[
                    ("固定目录自动扫入百个 SKILL 爆上下文", "SKILL 唤醒", "冷库 skill_vault + audit 量化 + Stage TTL 自动卸载"),
                    ("多个 Agent 各自造脚本/工具、端口冲突", "资产防重", "agent_artifacts 统一注册 + 同名/哈希/Jaccard/端口 4D 碰撞"),
                    ("临时实证服务与下载代码遗忘空转占资源", "资源回收", "session_resources 账本 dry-run/白名单 + 笔记沉淀再停服"),
                    ("文件漂移、孤儿切片、悬空边长期堆积发霉", "反熵增引擎", "AntiEntropyEngine 6D 巡检 + 一键修复（三端全对等）"),
                ],
                takeaway=("用得越久不越乱，反而越用越准、越用越干净。", "Phase 2026-12 · 9 大特色闭环"),
            ),
            "next": f"架构图讲得再透，最终要拿真机实测说话。看 Benchmark v{BENCH_VER} 帕累托成绩单。",
            "script": (
                "很多人用多 Agent 半个月后就会放弃，原因很真实：系统越用越乱——技能目录越塞越胖、不同 Agent 反复造轮子、测试完的临时服务忘关、索引越久越脏。\n"
                "这张对比图展示了我们的四重反熵增治理闭环：第一行，诚实把 SKILL 搬进 `~/.agent-body/skill_vault/` 冷库，用 `skill audit` 量化泄漏，按需 `Inject` 或带 TTL 临时 `Stage`；第二行，用 `agent_artifacts` 表做四维碰撞检测，造新工具前先 `check-create` 防重；第三行，每个会话记下 `session_resources` 账本，收工预览后白名单回收，可复用环境先自动写笔记到 `<workspace>/note/`（可通过 `--note-dir` 指定）再停服；第四行，`AntiEntropyEngine` 六维扫描漂移、孤儿切片、悬空边、过期锁、陈旧记忆和技能漂移，一键自愈。"
            ),
        },
        # 11 实证一 · Benchmark v4.1 帕累托二维象限跃迁图
        {
            "eyebrow": f"12 · EMPIRICAL PROOF · BENCHMARK v{BENCH_VER}",
            "title": "实证成绩单：长任务省 47.3% · 检索压缩 99.2% · 质量 +64.2 分",
            "lead": "双口径诚实披露：<b>端到端 A/B 与微基准分开汇报 · 严禁靠丢事实骗压缩率</b>",
            "svg": vis_benchmark_pareto(animated=True),
            "anim_caps": [
                "Step 1/3：二维帕累托象限——裸奔大脑落左下红区 (35.6 分)，本体跃迁右上黄金区 (98.0 分)",
                f"Step 2/3：微基准检索压缩 -99.23%（质量 +64.2 分）；真实 Track 3 长任务省 -47.28%",
                "Step 3/3：内核微秒 SLA——无锁探针 7μs、放置 33μs、3 跳图 139μs、FTS5 259μs",
            ],
            "next": "不止看实验室跑分，还要敢用终局罗盘 v2（B/C/A 护城河 + Layer 0 护栏）持续证伪。",
            "script": (
                "我们定下死规矩：严禁靠删信息刷压缩率。看左边这张二维帕累托象限图，右下角是「丢事实骗省钱」的红区，会被门禁直接熔断。\n"
                f"真机跑出来的 Benchmark v{BENCH_VER} 成绩单上，Agent Body 从左下角 35.6 分一路跃迁到右上角黄金区 98.0 分，同时把 66.25 万 Token 压到 5,114，有效信息密度暴涨 94.5 倍，全部内核微基准跑在微秒级；PG 18.6 百万事件流检索 P99 稳定在 4.42 ms。同时我们也如实披露真实编码任务 A/B 实测：Track 3 cache_inclusive 省 -47.28%、uncached 省 -19.29%，单次轻量探索 Track 1 为 +1.11%，不把实验室微基准与端到端任务混为一谈。"
            ),
        },
        # 11.5 终局罗盘 v2 · 产品自进化可观测性
        {
            "eyebrow": "12.5 · ENDGAME COMPASS V2 · EVOLUTION_OBS",
            "title": "终局罗盘 v2：10 断言护城河评分 + Layer 0 反指标护栏",
            "lead": "0 新表 / 0 新 SPI / 0 新 MCP · <b>v2_endgame 四支柱加权 · 6 项 Prometheus</b>",
            "svg": svg_columns(
                [
                    {
                        "tag": "TELEMETRY · 零新表",
                        "title": "hook_telemetry 持久化",
                        "icon": "database",
                        "metric": "0 新表",
                        "accent": C_TEAL_D,
                        "lines": [
                            "复用 kernel_event_log 事件流",
                            "path-only 快路径免读大文本",
                            ("跨模型标 model_changed 防误报", True),
                        ],
                        "foot_val": "stream: hook_telemetry",
                    },
                    {
                        "tag": "V2_ENDGAME · 10 断言",
                        "title": "B/C/A 护城河与去噪自愈",
                        "icon": "audit",
                        "metric": "4 支柱",
                        "accent": C_CLAY,
                        "lines": [
                            "象限 B 35% · C 40% · A 15%",
                            "底盘 R1 10% (Miss 扣 10 分)",
                            ("C4 剔除编译/测试失败噪音", True),
                        ],
                        "foot_val": "agent-body body evolution",
                    },
                    {
                        "tag": "GUARDRAIL · 决策队列",
                        "title": "G1~G3 护栏 + 6 项指标",
                        "icon": "radar",
                        "metric": "6 指标",
                        "accent": C_GREEN,
                        "lines": [
                            "G1/G2/G3 触发封顶 degraded",
                            "FIX_DEBT/ACTIVATE/INVEST/SUNSET",
                            ("6h 自动快照 + Prometheus 暴露", True),
                        ],
                        "foot_val": "GET /api/v1/body/evolution",
                    },
                ],
                bottom_banner=(
                    "旧 v1_claims 基线暴露 35.2% 恢复 / 8.3% 复用 / 40.0% superseded，驱动升级为 v2_endgame 护城河罗盘。",
                    "V2_ENDGAME",
                    "teal",
                ),
            ),
            "next": "跟裸奔的自己比完，再拉上四大开源热门赛道同机真跑对决！",
            "script": (
                "离线微基准全绿很容易让人产生幻觉，所以我们把产品自进化可观测性升级为终局罗盘 v2（`v2_endgame`），严守零新表（33）、零新 SPI（66 核心）、零新顶层 MCP 工具（43）。\n"
                "它按四大加权支柱核验 10 项终局断言：象限 B 主权与独立裁判 35%（`B1~B4`）、象限 C 跨进程物理控制面 40%（`C1~C4`，其中 `C4_AOPCC_TRUE_RECOVERY` 剔除了正常 TDD 编译/测试退出并验证 120s 下一跳）、象限 A 过渡杠杆 15%（`<5%` 标 `SUNSET`）、底盘门槛 10%（`R1` `Miss` 扣 10 分）。\n"
                "顶部叠加 Layer 0 反指标护栏 `G1~G3`，任一触发即封顶 `degraded` 并插入 `P0 FIX_DEBT`；决策队列分流 `FIX_DEBT`/`ACTIVATE`/`INVEST`/`SUNSET`，跨模型差分标记 `model_changed` 防止与旧 `v1_claims` 快照误报回归，同时暴露 6 项 Prometheus 指标。"
            ),
        },
        # 12 实证二 · 四大赛道同机 VS 擂台图
        {
            "eyebrow": "13 · COMPETITIVE ARENA · COMP-C1 ~ C4",
            "title": "四赛道同机横向对决：数量级代差一目了然，拒绝拉踩",
            "lead": "同机同数据真跑 (LIVE_BENCHMARKED) · <b>记忆生态 SPI 开放兼容</b>",
            "svg": vis_competitor_arena(animated=True),
            "anim_caps": [
                "Step 1/4：C1 长期记忆——对标裸流水 5/5 明文泄露，本体 0 泄露且省 97.8% Token",
                "Step 2/4：C2 上下文路由——OpenViking 144,730 tok vs 本体零副本 931 tok (-99.4%)",
                "Step 3/4：C3 文件治理——AgentFS 290 全量入库 vs 本体 10 净入库拦黑名单 (-96.5%)",
                "Step 4/4：C4 宿主探针——多子进程 89ms 0 跳 vs 本体 20ms 单进程 + 3 跳影响图",
            ],
            "next": "内核与跑分都硬核，开发者和决策者平时怎么直观地操控与演示它？",
            "script": (
                "四条红绿对比长条一眼看清差异：脱敏赛道 5/5 明文泄露 vs 0 泄露；路由赛道 14.4 万 Token vs 931 Token；文件治理 290 噪音全吞 vs 10 份净入库；宿主探针 89ms 盲扫 vs 20ms 带 3 跳上游影响图。\n"
                "同时态度极度开放：Mem0、Letta、PowerContext 通过 SPI 一行配置兼容拥抱。"
            ),
        },
        # 13 产品形态 · {TOOL_CNT}/{TOOL_CNT} 黑白屏双屏同源与 7 幕剧场
        {
            "eyebrow": f"14 · PRODUCT EXPERIENCE · {TOOL_CNT}/{TOOL_CNT} PARITY",
            "title": f"产品形态：{TOOL_CNT}/{TOOL_CNT} 黑白屏双向镜像 × 8 幕真引擎路演剧场",
            "lead": "黑屏给大脑极速调用 · <b>白屏 Web 指挥舱实时治理与一键路演</b>",
            "svg": vis_parity_console(animated=True),
            "anim_caps": [
                f"Step 1/3：左侧黑屏接口——{TOOL_CNT} MCP 工具、34 CLI 命令、7 大硬 Hook 与 3 套内置 SKILL",
                f"Step 2/3：中央 /api/v1/parity/matrix 自动化门禁锁死 {TOOL_CNT}/{TOOL_CNT} 1:1:1 零漂移同源",
                "Step 3/3：右侧 Web 指挥舱 (:8765) 含 12 大顶层视图（16 工作台）与 8 幕剧场",
            ],
            "next": "面向政务云与轻量服务器，我们如何借鉴 PostgreSQL 拆出微内核与四大发行版？",
            "script": (
                f"看这幅左右镜像图：左边黑屏是给 AI 大脑的高速神经接口，右边白屏是单二进制内嵌的 Web 指挥舱，中间由 Parity 校验锁死 {TOOL_CNT}/{TOOL_CNT} 完全同源（其中 `body_state` 扩展至 {ACTION_CNT} 个原生 action，全面覆盖事实手工录入、认识论反馈、记忆品质治理与冲突覆盖、冷库唤醒、资产防重、实证回收、6D 反熵增、跨大脑主权账本 `sovereign_ledger`、终局罗盘 v2 `evolution_obs` / `evolution_snapshot`，以及写前微快照撤回 `undo_list`/`undo_rollback`、复合编辑前哨 `preflight_edit` 与 CaMeL 会话污点状态 `taint_status`）。\n"
                "网页上每点一个按钮，旁边同步回显等价 CLI 和 MCP 请求；内置的 8 幕路演剧场全是真实引擎隔离真跑，演完一键无痕复原。"
            ),
        },
        # 14 微内核与四大发行版 · 星型插件与积木塔
        {
            "eyebrow": "15 · POSTGRESQL-STYLE MICROKERNEL",
            "title": f"微内核与周边分离：{KERNEL_CNT} 核 × {CONTRIB_CNT} 磁吸扩展 → {DIST_CNT} 款发行版（3 款冻结参考）",
            "lead": f"主线旗舰版 `agent-body` · <b>Probe 6.7M / DBA 6.4M / Minimal 3.9M（Maintenance-Only 冻结参考）</b>",
            "svg": vis_microkernel_hub(animated=True),
            "anim_caps": [
                f"Step 1/3：中心六边形纯机制微内核（{KERNEL_CNT} Crates · 8 Catalog · 6 Routine · 7 Hook）",
                f"Step 2/3：{CONTRIB_CNT} 个独立 Contrib 扩展（Linux/PG/JVM/mTLS/SIEM/OTel）磁吸插入 Hook 槽",
                "Step 3/3：右侧积木塔按需装配——日常主用旗舰版，3 款精简发行版为冻结参考构建",
            ],
            "next": "微内核拆干净之后，看这套大仓如何靠确定性流水线门禁守住零腐烂。",
            "script": (
                f"我们借鉴 PostgreSQL 做了清晰的微内核分层：左边中心六边形只留最纯粹的机制，{CONTRIB_CNT} 个行业与运维能力做成外围 Contrib 扩展，受 arch-check 严防跨层污染。\n"
                "看右边四座积木对比：日常开发主力推荐使用全功能旗舰版 `agent-body`；`distributions/` 下的 `probe`（6.7MB）、`dba`（6.4MB）和 `kernel-minimal`（3.9MB）定位为 **Maintenance-Only 冻结参考构建**（需传 `--manifest-path` 独立编译），零 libc++、零 DuckDB 运行时依赖。"
            ),
        },
        # 15 工程账单 · 七重确定性安检流水线
        {
            "eyebrow": "16 · ENGINEERING BILL & QUALITY GATES",
            "title": "工程账单：7 道确定性机器门禁 × 极致轻量单二进制",
            "lead": f"零生产 Panic · <b>{TEST_CNT}/{TEST_CNT} 全工作区测试全绿 · 位置无关交付</b>",
            "svg": vis_quality_gates(test_cnt=TEST_CNT, mod_cnt=MOD_CNT, tool_cnt=TOOL_CNT, animated=True),
            "anim_caps": [
                f"Step 1/2：顶部 7 道全自动质量安检门（零漂移/零污染/零 unwrap/零>1000L/{TEST_CNT} 测试/Playwright）",
                "Step 2/2：底部三项硬核运行账单——6.7MB 零 C++ 探针、100% 位置无关、2 轮零重扫定位",
            ],
            "next": "做底层架构，克制比堆功能更难。看我们的递弱代偿红线墙。",
            "script": (
                f"我们按数据库内核的纪律来打磨 AI 基础设施：上方 7 道机器门禁把零漂移、零内核污染、零 Panic、零超长文件、{TEST_CNT} 项全测和 Playwright 像素级防重叠检查全写进了自动化脚本。\n"
                "底部三个大数字是最终交付账单：6.7MB 极简探针、100% 搬移即跑的位置无关单二进制，以及 2 轮精准锁触点的零重扫演进体系。"
            ),
        },
        # 16 架构克制 · 递弱代偿边界城墙
        {
            "eyebrow": "17 · ARCHITECTURAL RESTRAINT",
            "title": "递弱代偿边界墙：把护城河挖深，坚决不越界抢大脑",
            "lead": "越基础的能力越被深度依赖 · <b>绝不膨胀成臃肿全栈框架</b>",
            "svg": vis_do_dont_wall(animated=True),
            "anim_caps": [
                "Step 1/3：左侧蓝绿堡垒——死磕物理感官、反射门禁、保鲜海马体、性能体检与轻量联邦",
                "Step 2/3：中央警戒红线——递弱代偿克制法则，严防底座沦为大泥球框架",
                "Step 3/3：右侧红叉禁区——不做主战大脑、不替代编排器、不造重型 Raft 与沙箱",
            ],
            "next": "最后，一页看清终局愿景与 5 分钟三步上手路径。",
            "script": (
                "看中间这道醒目的警戒红线：左边蓝绿堡垒是我们死磕到底的物理具身护城河；右边红叉禁区写进规约 #2 坚决不碰——不内置 LLM ReAct 循环、不替代 LangGraph、不造容器沙箱和 Raft。\n"
                "正因为边界极其纯粹，它才能零冲突地装进任何 AI 开发与运维体系。"
            ),
        },
        # 16.5 三象限护城河 · 反商业利益与物理硬限
        {
            "eyebrow": "17.5 · STRATEGIC MOAT · THREE-QUADRANT BOUNDARY",
            "title": "终局护城河：什么厂商会内化，什么永远不会做",
            "lead": "借势象限 A · <b>死磕象限 B（反商业利益）与象限 C（物理硬限）</b>",
            "svg": vis_strategic_moat_triad(animated=True),
            "anim_caps": [
                "Step 1/4：象限 A——订阅制 COGS 会逼厂商 18~24 月内化单端省 Token，只做过渡杠杆随时可退",
                "Step 2/4：象限 B——真正永久护城河是跨大脑零锁定、1.0x/1.25x/0.1x 加权成本主权、第三方问责与本地隐私脱敏",
                "Step 3/4：象限 C——概率 LLM 非分离性要求环外能力代理（区分 os_pretool_hook 与 soft_rules_only）与超 Git 宿主控制面",
                "Step 4/4：最大不可替代价值 = 跨大脑零锁定主权 × 独立防浪费账本 × 跨进程物理控制面",
            ],
            "next": f"接下来两页总览 v{APP_VER} 落地的 M0–M4 终局闭环硬指标。",
            "script": (
                "做底层基建最怕和模型厂商正面内卷，更怕误判商业激励。这张三象限图先做一次清醒的二分：\n"
                "左边象限 A，别忘了固定订阅席位（比如 Claude Max / ChatGPT Pro）的厂商有极强动力压缩单端 Token 成本——18~24 个月内单端自动折叠、惰性加载大概率被原生内化（>80% 概率），所以我们把它们当过渡杠杆，随时可退。\n"
                "中间象限 B 才是真正持久的反商业利益护城河：跨大脑零锁定热切换、1.0x/1.25x/0.1x 加权成本横向路由、独立第三方记忆问责熔断，以及本地零上传脱敏。\n"
                "右边象限 C 是物理硬限：概率 LLM 天然分不开指令与数据，必须靠环外确定性能力代理（并且诚实区分 os_pretool_hook 与 Codex 这类 soft_rules_only 客户端），以及跨进程锁与超 Git 的宿主因果时间线。"
            ),
        },
        # 17.8 v1.3.0 · M1 安全内核 / M2 记忆 v2 / M3 供应链
        {
            "eyebrow": f"17.8 · v{APP_VER} · M1 安全内核 / M2 记忆 v2 / M3 供应链",
            "title": f"v{APP_VER} 核心升级：微秒级裁决、记忆治理与供应链钉扎",
            "lead": "零新增外部 Cargo 依赖 · <b>全部关键 SLA 由独立对抗与压测套件实证</b>",
            "svg": svg_columns(
                [
                    {
                        "tag": "M1 SECURITY · 中央 PDP / IFC",
                        "title": "42/42 拦截 (0% ASR)",
                        "accent": C_TEAL_D,
                        "icon": "shield",
                        "lines": [
                            "PDP P50=7µs / P99=28µs / MAX=54µs",
                            "叠加总延迟 P99=59.83µs",
                            "IFC 污点保险库 + TrajectoryGuard 防环",
                        ],
                    },
                    {
                        "tag": "M2 MEMORY V2 · 品质治理",
                        "title": "P95=2.408ms (<15ms)",
                        "accent": C_GREEN,
                        "icon": "brain",
                        "lines": [
                            "66 body_state action + WebUI 治理面板",
                            "memory recompile 显式重编译屏障",
                            "Surprise Gate + 本地稀疏 PPR 重排",
                        ],
                    },
                    {
                        "tag": "M3 ECOSYSTEM · 供应链验真",
                        "title": "SHA-256 Fail-Closed",
                        "accent": C_CLAY,
                        "icon": "cube",
                        "lines": [
                            "插件静态扫描 + SHA-256 钉扎拦截",
                            "MCP defer_loading + input_examples (≤5)",
                            "ConformanceKit 跨发行版一致性验真",
                        ],
                    },
                ],
                (f"v{APP_VER} 在不增加任何外部 Cargo 依赖前提下，把安全、记忆与生态一致性全部做成可量化硬门禁。", "M1 · M2 · M3 实证", "teal"),
            ),
            "next": f"下一页展示 v{APP_VER} 的 M4 多机控制面与 M0 收敛底座。",
            "script": (
                f"v{APP_VER} 是一次扎扎实实的终局闭环发版。M1 用中央 PDP 和 IFC 污点保险库实现 42/42 对抗拦截、0.00% ASR，裁决 P99 仅 28µs；M2 落地 `MemoryRecord v2`、显式 `memory recompile`、66 个 `body_state` action 品质治理与本地稀疏 PPR（P95=2.408ms）；M3 完成供应链 SHA-256 钉扎 Fail-Closed 与 `ConformanceKit` 验真。"
            ),
        },
        # 17.9 v1.3.0 · M4 多机控制面与 M0 收敛底座
        {
            "eyebrow": "17.9 · v1.3.0 · M4 多机控制面与 M0 收敛底座",
            "title": "双轨调度防饿死 × 原子零脑裂 × 离线一致性快照",
            "lead": "从单机好用迈向多机可信 · <b>{0} 项全工作区测试与 13 窄能力 SPI 守护</b>".format(TEST_CNT),
            "svg": svg_columns(
                [
                    {
                        "tag": "M4 VQUEUE · 双轨调度",
                        "title": "P99 抖动 -8.87%",
                        "accent": C_TEAL_D,
                        "icon": "bolt",
                        "lines": [
                            "前台交互 / 后台维护双轨隔离",
                            "高压实测抖动 -8.87% (<15% SLA)",
                            "杜绝后台巡检拖垮前台响应",
                        ],
                    },
                    {
                        "tag": "M4 FEDERATION · 零脑裂联邦",
                        "title": "12 Agent 0 脑裂",
                        "accent": C_GREEN,
                        "icon": "network",
                        "lines": [
                            "SQLite 原子 CAS task_claim 认领",
                            "200/200 唯一 ID (ab-<8-hex>)",
                            "Ed25519 签名联邦防伪造防重放",
                        ],
                    },
                    {
                        "tag": "M4 COW & M0 · 沙盒与收敛",
                        "title": "ColdExportReport API",
                        "accent": C_CLAY,
                        "icon": "capsule",
                        "lines": [
                            "state_branch.rs TTL 写时复制分支",
                            "ColdExportReport Rust API 离线快照",
                            "agent-body-evolution-radar 演进雷达",
                        ],
                    },
                ],
                ("M0–M4 全部能力已并入主线并同步 33 张 SQLite 表与 13 个窄能力 SPI，随时可真机复现。", "M4 · M0 实证", "teal"),
            ),
            "next": f"下一页展示 v{APP_VER} 的 RFC 24 脑体神经总线：MCP Gateway × Opt-In Shell Shim。",
            "script": (
                "多机协作下，M4 的双轨 `VQueue` 把高压 P99 抖动控制在 -8.87%（远优于 15% SLA）；原子 `task_claim` 在双机 12 Agent 压测下做到零脑裂与 200/200 唯一 ID；Ed25519 签名保证联邦可信。同时 M0 收敛了 `state_branch.rs` TTL CoW 分支、`ColdExportReport` Rust 库级离线一致性快照与演进雷达 SKILL。"
            ),
        },
        # 17.10 v1.4.0 · RFC 24 脑体神经总线：MCP Gateway × Opt-In Shell Shim
        {
            "eyebrow": f"17.10 · v{APP_VER} · 脑体神经总线：MCP Gateway × Shell Shim",
            "title": "四原语总线 × 聚合代理 × 零残留边界垫片",
            "lead": "零新增外部依赖 · <b>{1} MCP / 34 CLI / {0} 项全工作区测试全绿</b>".format(TEST_CNT, TOOL_CNT),
            "svg": svg_columns(
                [
                    {
                        "tag": "B1 BUS · 四原语神经总线",
                        "title": "6 客户端声明式矩阵",
                        "accent": C_TEAL_D,
                        "icon": "network",
                        "lines": [
                            "SENSE / GUARD / COMMIT / GOVERN",
                            "ReflexPipeline 统一拦截流水线",
                            "3 级执行力分层无损迁入 connectors/",
                        ],
                    },
                    {
                        "tag": "B2 GATEWAY · 聚合代理",
                        "title": "P99 < 2ms · Gateway minimal",
                        "accent": C_GREEN,
                        "icon": "shield",
                        "lines": [
                            "agent-body mcp --gateway (config.toml 配置上游)",
                            "SHA-256 钉扎 Fail-Closed + 注入扫描",
                            "10 核心前门 3,589 B + 上游 defer_loading",
                        ],
                    },
                    {
                        "tag": "B3 SHIM · Opt-In 边界垫片",
                        "title": "快路径 p50=1µs / p99=21µs",
                        "accent": C_CLAY,
                        "icon": "bolt",
                        "lines": [
                            "第 34 组 CLI：shim install/status/uninstall",
                            "零 DB 启停 · 零改 shell rc · 无残留卸载",
                            "SovereignLedger 诚实分级 3 档控制力",
                        ],
                    },
                ],
                (f"v{APP_VER} 补齐跨客户端最后一公里：能走原生 Hook 走 Hook，能聚合走 Gateway，软规则客户端可选装 Shell Shim。", "RFC 24 · B1/B2/B3 实证", "teal"),
            ),
            "next": "下一页展示主线 Wave 2 数字员工安全编辑闭环：前哨感知 × 微快照撤回 × CaMeL 污点提级。",
            "script": (
                f"v{APP_VER} 在零新增外部依赖的前提下，按 RFC 24 完成了脑体神经总线三阶段闭环。\n"
                "B1 把 6 家客户端收敛到声明式能力矩阵与四条正交原语；\n"
                "B2 的 `agent-body mcp --gateway [--gateway-profile minimal|full]` 接管第三方 MCP 工具流量（上游与 Pinning 配置于 `config.toml` `[gateway]` / `[[gateway.upstreams]]`），执行 SHA-256 钉扎 Fail-Closed、递归注入扫描、PDP/IFC 与蒸馏审计（回环额外延迟 P99 < 2ms）；Gateway `minimal` 暴露 10 个 `core` 前门工具（3,589 B）+ 上游 `defer_loading: true` 与确定性错误导航；\n"
                "B3 交付第 34 组 CLI `agent-body shim {install,status,uninstall}`，为软规则客户端提供 opt-in 边界垫片，零 DB 启停、零改写 shell rc、100% 无残留卸载，只读快路径实测 p50=1µs / p99=21µs，让主权账本诚实区分三种执行力等级。\n"
                "在此基础上，主线 Wave 1 & Wave 2 进一步补齐数字员工执勤闭环：经验分流与可验真交接胶囊、海马体→小脑动态 Playbook、写前微快照 `undo_list`/`undo_rollback`、复合编辑前哨 `preflight_edit` 及 CaMeL 会话污点动态提级 `taint_status`。"
            ),
        },
        # 17.11 Wave 2 数字员工安全编辑闭环
        {
            "eyebrow": f"17.11 · v{APP_VER} · WAVE 2 · 安全编辑闭环",
            "title": "数字员工安全编辑闭环：前哨感知 × 微快照撤回 × CaMeL 污点提级",
            "lead": f"body_state 扩展至 {ACTION_CNT} 个原生 action · <b>改前有预警 · 改坏可撤回 · 染污外发强确认</b>",
            "svg": vis_wave2_safety_loop(animated=True),
            "anim_caps": [
                "Step 1/4：复合编辑前哨 preflight_edit 将锁、影响面、历史经验与高危提醒合为 1 次 L0 只读返回",
                "Step 2/4：Write/Edit 前自动落盘 <=2MiB 微快照（0700/0600 滚动 200 条），支持 dry_run diff 与二次备份回滚",
                "Step 3/4：CaMeL 会话污点染色（untrusted_data / sensitive_context）遇到外发与远端写自动提级为 L2 人工确认",
                f"Step 4/4：body_state 扩展至 {ACTION_CNT} 个原生 action，零新增依赖、零静默旁路",
            ],
            "next": "再往企业业务流程走一步：看 AI 数字员工上岗的 6 大确定性优势与 Wave 3 闭环。",
            "script": (
                "如果把前面讲的脑体分离落到数字员工每天最频繁的三件事上，就是这页的 Wave 2 安全编辑闭环：\n"
                "第一，动刀前不再反复敲 4 轮探查命令——一次 `preflight_edit` 直接告诉你有没有锁冲突、改坏会波及多少下游、以前踩过什么坑，高危文件在 `PreToolUse` 也会做每会话一次的轻提示；\n"
                "第二，万一改坏了不用慌——`Write/Edit` 前自动把 `<=2MiB` 原文存进 `0700/0600` 微快照保险库，不污染 git，`undo_rollback` 默认先走 `dry_run=true` 给 diff，回滚前再做一次备份；\n"
                "第三，防间接提示注入——一旦会话接触了外部网页或敏感凭证，后续外发与远端写命令（如 `curl -d`、`scp`、`git push`）自动提级 `decision=\"ask\"` 交人确认，而且严禁被 `auto_yield=all` 降级绕过。"
            ),
        },
        # 17.12 企业业务流程与 AI 数字员工落地（Wave 3）
        {
            "eyebrow": f"17.12 · v{APP_VER} · ENTERPRISE · AI 数字员工闭环",
            "title": "企业业务流程落地：AI 数字员工上岗的 6 大确定性优势",
            "lead": f"可交接 · 不泄密 · 可撤回 · 防跑飞 · 不撞车 · <b>{FEAT_CNT} 特征零 Token 验收</b>",
            "svg": vis_enterprise_digital_employee_loop(animated=True),
            "anim_caps": [
                "Step 1/4：经 mcp --gateway 与 [[gateway.secret_bindings]] 零明文接驳企业工具链，编排层留给既有 BPM/LangGraph",
                "Step 2/4：preflight-edit + undo v2 成组回滚 + loop_breaker / verify_gate / budget_guard + 变更冻结窗口守卫",
                "Step 3/4：task_claim 原子领单/续期/委派 + 审批队列 + Saga 补偿生命周期 + L0~L3 PDP 与双域审计追责",
                f"Step 4/4：FEATURE_CATALOG {FEAT_CNT} 项特征边用边验（0 额外 LLM Token），严守递弱代偿边界",
            ],
            "next": "再往企业生产上线走一步：Wave 4/5 闭环（RFC 26/27/28/30）让每次副作用都可防重、可绑票、可补偿、可验真。",
            "script": (
                "把镜头拉到企业业务流程：工单、CMDB、数据库巡检、CI/CD——为什么很多 AI 数字员工演示惊艳、上岗却总翻车？核心不是模型不够聪明，而是少了宿主机侧的确定性底座。\n"
                "第一层接驳安全：第三方企业 MCP 走 `mcp --gateway` 钉扎防投毒，凭据通过 `[[gateway.secret_bindings]]` 句柄注入，明文不进模型上下文，再叠加会话污点 v2 守住外发与持久化路径；\n"
                "第二层执勤护栏：动刀前 `preflight-edit`，改坏用 `undo v2` 按 `group_id` 整组回滚（兼容删除新建文件），无人值守还有 `loop_breaker`、`verify_gate`（默认 warn）、`budget_guard` 与变更冻结窗口四道刹车；\n"
                f"第三层多体与验收：`task_claim` 配合续期/委派避免多个数字员工抢单撞车，人机审批队列与 Saga 补偿管住高危执行，双域审计确保责任可溯，最后用 `body evolution --features` 跑 {FEAT_CNT} 项特征零 Token 记分卡——有用没用、该修该砍，全部拿真实运行数据说话，而且绝不越界替代企业既有的 BPM、Vault、容器沙箱或 SIEM。最新 R1~R7 加固已闭合 `shell_guard` 绕过、HTTP 班次交接 200、原子导出与角色晋升门禁、冷启动防虚胖、6 项数字员工 MCP 动作与 `audit siem-export`。"
            ),
        },
        # 17.13 Wave 4/5 企业级工作流与执行治理闭环
        {
            "eyebrow": f"17.13 · v{APP_VER} · WAVE 4/5 · RFC 26–30 ENTERPRISE LOOP",
            "title": "Wave 4/5 企业级数字员工闭环：防重 · 绑票 · 补偿 · 验真",
            "lead": f"0 新建表 · 0 新 SPI · core 冻结 · <b>body_state 7 / {DEV_ACTION_CNT} / {ACTION_CNT} actions</b>",
            "svg": vis_wave4_enterprise_loop(animated=True),
            "anim_caps": [
                "Step 1/4：idempotency_guard 拦截重复副作用提交 + temporal_policy / change_window 守住变更冻结窗口",
                "Step 2/4：approval_binding 绑死载荷哈希/工单/Agent + approval_{request,pending,decide} 人机审批队列",
                "Step 3/4：work_receipt 生成 RFC 2104 hmac_sha256 可验工单回执，支持会话关闭自动签发",
                f"Step 4/4：saga_{{list,compensate}} + task_{{renew,delegate}} + failure_taxonomy 直通 {FEAT_CNT} 项记分卡与 CC-9",
            ],
            "next": "再看最关键的一步：从装配入职到班次交接与自愈飞轮，企业级 AI Agent 数字员工闭环是如何跑通的。",
            "script": (
                f"Wave 3 解决的是「跑飞与虚胖」，Wave 4/5（RFC 26/27/28/30）补上的是企业生产交付最在意的执行治理拼图——而且全程零新增 SQLite 表（{TABLE_CNT}）、零新增 SPI（{SPI_CNT}+13）、零新增顶层 MCP/CLI 工具（{TOOL_CNT} / 34），`core` 档位继续冻结在 10 工具 / 7 action：\n"
                "1) 幂等与冻结窗口：`idempotency_guard` 防双写，`temporal_policy_guard` 与 `change_window_guard` 在窗口期内阻断或告警高危变更；\n"
                "2) 参数绑定审批与队列：`body approve` 绑死载荷/工单/执行体，并补齐 `approval-{request,pending,decide}` 人机审批队列；\n"
                "3) 可验工单回执 `work_receipt`：升级 RFC 2104 `hmac_sha256` 会话作用域签名，支持 `work_receipt_auto_on_close` 自动签发与离线验真；\n"
                f"4) 补偿、委派与 {FEAT_CNT} 项记分卡：`saga-{{list,compensate}}`、`task-{{renew,delegate}}` 与 `failure_taxonomy` O(1) 归类汇总进 {FEAT_CNT} 项 `FEATURE_CATALOG` 记分卡，并由 `CC-9` 锁死发射端与评估端一致。"
            ),
        },
        # 17.14 企业级 AI Agent 数字员工闭环（RFC 27–37）
        {
            "eyebrow": f"17.14 · v{APP_VER} · ENTERPRISE CLOSURE · RFC 27–37",
            "title": "企业级 AI Agent 数字员工闭环：入职 · 治理 · 班次交接 · 自愈飞轮",
            "lead": f"从零编译基因包到热路径反射与 {FEAT_CNT} 特征进化罗盘 · <b>{SUITE_CNT} 套集成测试 / {TEST_CNT} 用例护航</b>",
            "svg": vis_digital_employee_enterprise_closure(animated=True),
            "anim_caps": [
                "Step 1/4：RFC 27 gene_pack 零编译四槽位 + RFC 31 role-pack/pass^k 岗位考卷 + RFC 32 DEID 身份与权限谱系",
                "Step 2/4：RFC 33 Shadow 毕业与自治租约 + RFC 34 OKR/360 绩效复盘 + RFC 35 workforce_hr_adapter 企业外接",
                "Step 3/4：RFC 37 reflex_bus 零 Token 热路径反射 + A2A-Lite 名片/班次交接（card/shift-dispatch/shift-complete）+ SessionStart 自动验签",
                f"Step 4/4：RFC 36 零 Token 遥测 Issue 飞轮 + {FEAT_CNT} 特征 EvolutionAction 防纸上谈兵罗盘，真实回执驱动岗位持续进化",
            ],
            "next": "最后，一页看清终局愿景与 5 分钟三步上手路径。",
            "script": (
                "如果有人问，Agent Body 到底怎么把一个临时调用的大模型变成真正能扛活的企业级数字员工？看这一张四步闭环图就够了。\n"
                "先把人招进来、装对工具：RFC 27 用 `gene_pack` 零编译四槽位把感知、护栏、事务和评分装成可插拔的领域基因包；RFC 31 再用 `role-pack` 和 `pass^k` 考卷做准入，连续回放达标才能上岗；RFC 32 给它分配统一的 `DEID` 工号和权限谱系，从此不再是匿名的野模型。\n"
                "上岗之后别急着一把放权：RFC 33 先走 Shadow 影子演练，跑稳了再签发自治租约；RFC 34 把 OKR 和 360 绩效复盘接到真实工单结果上；真要对接公司既有的 HR 和排班系统，RFC 35 的 `workforce_hr_adapter` 在核心契约之外零耦合适配。\n"
                "到了每天高频执勤和换班的现场，RFC 37 直接在热路径上接通了零 Token 反射总线 `reflex_bus`，用 A2A-Lite 名片和班次命令 `card`、`shift-dispatch`、`shift-complete` 把接力标准定死，而且 `SessionStart` 会自动对交接回执验签，彻底告别「上一班口头说做完了、下一班其实没接上」。\n"
                f"最后怎么让这套数字员工越用越聪明、又不越堆越臃肿？RFC 36 把零 Token 遥测接成 Issue 飞轮，再配上 {FEAT_CNT} 项特征的 `EvolutionAction` 防纸上谈兵罗盘——真实班次回执直接回流去修考卷、调护栏、改租约。而且全套闭环仍然守在 {TABLE_CNT} 张表、{SPI_CNT}+13 SPI、{TOOL_CNT} 个 MCP 工具、{SUITE_CNT} 套集成测试 / {TEST_CNT} 条用例的克制边界里。"
            ),
        },
        # 17.15 意识觉醒与自动逆熵（RFC 42 v3.0 · 第七涌现中枢）
        {
            "eyebrow": f"17.15 · v{APP_VER} · RFC 42 v3.0 · CONSCIOUSNESS & NEGENTROPY",
            "title": "第七涌现中枢：连续内观线程 × 可证伪主动推断 × 全通道逆熵",
            "lead": "IntrospectionThread(<=1KiB) · 4 谓词假设(+18 惊奇) · <b>诚实 Tier-0/结晶 ΔF 账本 · auto_dispatch=false</b>",
            "svg": vis_brain_dmn_vs_agent_body(),
            "next": "最后，一页看清终局愿景与 5 分钟三步上手路径。",
            "script": (
                "如果给 Agent 本体的六大生理器官再加一个「第七涌现中枢」，它绝不是每小时跑一次且每次失忆的 Cron 脚本，而是演进到 v3.0 的 RFC 42「意识觉醒，自动逆熵」：\n"
                "它把连续内观线程（`<=1 KiB` 携带前序结晶与待验假设）、可证伪主动推断（4 类谓词；违例证伪即刻产生 `+18.0` 认识论惊奇抬升 F(t)）、变构稳态阈值（反刍 +4/次上限 +12，零反刍且结晶+证实假设≥2 增敏 -3/-6，区间 `[66, 84]`）与全通道逆熵闭环（`conflict` / `coexist` / `retro` / `gap` / `hyp`）同构进微内核；账本诚实拆分 Tier-0 与结晶 ΔF，涌现引擎过滤自动化睡眠摘要噪音；默认 `auto_dispatch_in_daemon=false` 后台 0 次 LLM 调用，顿悟夹带可执行 `impulse_id`。详情见第 07 讲、WebUI 结算工作台与 Demo 第 8 幕。"
            ),
        },
        # 17 终局与 5 分钟三步上手
        {
            "eyebrow": "18 · VISION & 5-MIN QUICK START",
            "title": "终局：智能体时代的下一代 OS 原生具身底座",
            "lead": "今天是模块化微内核单二进制 · <b>明天是智能体 OS 原生标配</b>",
            "svg": svg_closing(
                kicker="NEXT-GEN OS EMBODIED SUBSTRATE FOR AI AGENTS",
                headline="让每个瞬态大脑，一着陆就拥有耳聪目明的物理身体",
                pillars=[
                    ("1. 一键安装 (1 分钟)", "bash scripts/install.sh && agent-body init --client claude --profile core", "默认 core/minimal 10 工具 (3,589 B)"),
                    ("2. 按需加护栏 (2 分钟)", "mcp --gateway · shim install · skill audit/vault-park", "不改 ~/.zshrc · 上游 config.toml"),
                    ("3. 现网验真 (2 分钟)", "agent-body web  &&  agent-body bench run --suite full", "Web :8765 · 12 视图/16 工作台"),
                ],
                open_question="想深挖内核与源码？请移步「深度技术交流版 agent-body-deck.html (40 页)」或「7 讲专题 index.html」",
                next_talk="开源仓库：github.com/digoal/agent-body · 完整手册见 docs/manual/01~10",
            ),
            "script": (
                "过去五十年的操作系统是为人类设计的；在智能体时代，操作系统需要一层原生面向 AI 大脑的具身底座，管好感官、反射、连续性和代谢稳态。\n"
                "只需三步五分钟：先跑 `scripts/install.sh` 与 `agent-body init --client claude --profile core` 挂载 10 个核心前门工具；按需开启 `mcp --gateway` 聚合第三方 MCP、opt-in `shim install` 守卫高危命令或用 `skill audit`/`vault-park` 瘦身常驻税；最后打开 `agent-body web`（`:8765`）与 `bench run`，亲自验证真实长任务省费（Track 3 -47.3%）与微基准检索压缩（-99.2%）效果。感谢聆听！"
            ),
        },
    ]

    render_deck(
        doc_title=f"Agent Body · Agent 本体对外路演版 (v{APP_VER})",
        brand_label="AGENT BODY · 对外路演版",
        foot_label=f"AGENT BODY · BRAIN-BODY SEPARATION · ROADSHOW v{APP_VER}",
        slides_data=slides,
        out_path=PRES_DIR / "presentation.html",
    )
    print(f"✅ Generated {PRES_DIR / 'presentation.html'} ({len(slides)} slides)")


if __name__ == "__main__":
    build_roadshow_deck()
