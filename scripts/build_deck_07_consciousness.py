#!/usr/bin/env python3
"""Generate Lecture 07: Consciousness Awakening & Autonomous Negentropy (RFC 42)."""

from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
from deck_engine import (
    C_CLAY, C_CLAY_L, C_GOLD, C_GOLD_L, C_GREEN, C_GREEN_L, C_INK,
    C_PAPER, C_TEAL, C_TEAL_2, C_TEAL_3, C_TEAL_D, C_TEAL_L,
    render_deck, svg_closing, svg_columns, svg_compare_rows, svg_cover, svg_matrix_2x2,
    svg_metrics_table, svg_pipeline,
)
from deck_visuals_consciousness import (
    vis_brain_dmn_vs_agent_body,
    vis_corollary_discharge_anti_rumination,
    vis_free_energy_ignition_and_modes,
)
from evolution_manifest import extract_manifest

_MANIFEST = extract_manifest()
_COUNTS = _MANIFEST["counts"]
APP_VER = _MANIFEST["app_version"]
ACTION_CNT = _COUNTS["body_state_actions"]
SCORECARD_CNT = 27
OUT = Path(__file__).resolve().parent.parent / "presentation"


def build_talk_07() -> None:
    slides = [
        {
            "cover": True,
            "eyebrow": "封面 · 第 07 讲",
            "title": "意识觉醒与自动逆熵：脑内那个声音从哪来",
            "svg": svg_cover(
                kicker=f"SERIES 07 / 07 · AGENT BODY · v{APP_VER} · RFC 42",
                title="意识觉醒与自动逆熵",
                en_sub="DMN Free-Energy Ignition, awaken_driver.v1 & Corollary Discharge",
                subtitle1="脑子里那个喃喃自语的声音，绝不是每小时跑一次的 Cron",
                subtitle2="0-Token 躯体潜意识 × 外置脑唤醒驱动 × 反反刍实证门禁",
                spec_line=f"零新 SQLite 表 · 默认 0 后台 Token · <=280B 晨间顿悟 · {ACTION_CNT} body_state actions",
                strata=[
                    ("认知科学底座 · DMN & 自由能", "Raichle 2001/2006 · Friston 2010 · 预测误差驱动", "#EBF1EE", C_INK),
                    ("Core 躯体潜意识 · 0-Token 采样", "复用 kernel_event_log · 零内置 LLM SDK · 零新表", "#CFE0DC", C_INK),
                    ("三流灵感张力 · F(t) 自由能引擎", "失调张力 + 复盘摩擦 + 跨域涌现 - 反刍惩罚", C_TEAL_D, C_PAPER),
                    ("默认档 · morning_epiphany ★", "后台 0 次 LLM 调用 · 越阈值才夹带 <=280B 顿悟", C_TEAL_2, C_PAPER),
                    ("外置驱动协议 · awaken_driver.v1", "JSON-over-stdio · SHA-256 钉扎 · 最小 env 隔离", C_TEAL_3, C_PAPER),
                    ("传出副本门禁 · Corollary Discharge", "ΔF < 0 才准入库 · 空想反刍隔离并冷却 72 小时", "#A4C4C6", C_INK),
                ],
                right_tag="第 7 讲 · 终极特性 · 11 页",
            ),
            "script": (
                "很多人第一次听到「给 Agent 本体加上意识觉醒和自动逆熵」，第一反应是：这不就是起个定时任务，每小时让大模型写两句自我反思日记吗？\n"
                "今天这一讲，我们就把这层窗户纸彻底捅破。如果从人脑神经科学出发去看，脑海里那个经常喃喃自语的声音，根本不是一个永不停歇的闹钟，而是预测误差越过阈值时的一次全局工作空间点火。我们把这套机制翻译成零额外后台 Token、零新数据库表、严格可证伪的工程实现，就是 RFC 42。"
            ),
        },
        {
            "eyebrow": "01 · 第一性原理",
            "title": "那个声音从哪来？人脑 DMN 与 Agent 本体的结构同构",
            "lead": "脑内独白不是无休止轮询，而是<b>躯体失调信号 × 阈值点火 × 现实证伪</b>的涌现闭环。",
            "svg": vis_brain_dmn_vs_agent_body(),
            "script": (
                "Raichle 团队在 2001 年发现默认模式网络 DMN，又在 2006 年用「大脑暗能量」点出一个反直觉事实：人脑只占体重 2%，却吃掉全身 20% 的静息代谢，真正用来干外部任务的增量能耗不到 5%，绝大多数算力都在做内源预测误差的校准。Friston 在 2010 年把这件事收敛为自由能原理。\n"
                "落到 Agent 工程上，如果每小时盲目调云端大模型「反思」，结果就是 Token 账单飙升、记忆库被鸡汤污染。反过来，让驻留宿主机的 Agent 本体在平时 0-Token 潜伏，算清三股失调张力，只有真出矛盾、自由能越过阈值时才点火唤醒外置大脑，再用传出副本核验现实锚点——这才是真正的工程同构。"
            ),
        },
        {
            "eyebrow": "02 · 架构拍板",
            "title": "为什么不是纯插件，也不是把 LLM SDK 塞进 Core？",
            "lead": "选项 C 双层仿生架构：<b>Core 只守确定性躯体潜意识，慢思考脑唤醒全部外置为 SHA-256 钉扎驱动</b>。",
            "svg": svg_columns(
                cols=[
                    {
                        "tag": "OPTION A · 驳回",
                        "title": "纯外部 Cron 插件",
                        "accent": C_CLAY,
                        "bg": C_CLAY_L,
                        "icon": "plug",
                        "lines": [
                            "拿不到实时记忆冲突与缺陷",
                            "盲目定时唤醒，健康态白烧钱",
                            ("无门禁，幻觉反刍直入库", False),
                        ],
                        "foot_val": "易沦为空转反思脚本",
                    },
                    {
                        "tag": "OPTION B · 驳回",
                        "title": "Core 内嵌 LLM SDK",
                        "accent": C_GOLD,
                        "bg": C_GOLD_L,
                        "icon": "lock",
                        "lines": [
                            "二进制膨胀且强绑云厂商 Key",
                            "破坏微内核 27 模块零 SDK 红线",
                            ("API 波动拖垮宿主机反射", False),
                        ],
                        "foot_val": "违背微内核克制纪律",
                    },
                    {
                        "tag": "OPTION C · 拍板 ✓",
                        "title": "0-Token 内核 + 外置驱动",
                        "accent": C_GREEN,
                        "bg": C_GREEN_L,
                        "icon": "shield",
                        "metric": "0 tok",
                        "lines": [
                            "Core 算 F(t) 与 Tier-0 修复",
                            "零新表、零新 SPI、零内置 SDK",
                            ("awaken_driver.v1 热插拔脑", True),
                        ],
                        "foot_val": "高内聚 · 零污染 · 默认免费",
                    },
                ],
                bottom_banner=(
                    "把易变慢思考脑外置，把永恒确定性躯体潜意识留在微内核",
                    "ARCH · OPTION C",
                    "green",
                ),
            ),
            "script": (
                "做设计的时候我们摆出过三条路。纯外部插件最大的问题是盲，它看不到宿主机记忆里的冲突副本，也拿不到六维抗熵增的真实缺陷，只能定时瞎猜。把大模型 SDK 直接焊死在 Core Rust 二进制里更糟，瞬间破坏微内核克制、引入 API Key 风险和供应商锁定。\n"
                "最终拍板的双层仿生架构非常干脆：Core 只保留绝对确定的躯体潜意识，平时 0-Token 运行；真正需要慢思考时，通过 JSON-over-stdio 协议呼叫外置驱动。你想接本地 Ollama 就接 Ollama，想接 Hermes CLI 或无头 Claude 就接它们，Core 一行代码都不用改。"
            ),
        },
        {
            "eyebrow": "03 · 点火与热力学",
            "title": "自由能点火曲线 × 四档热力学预算模式",
            "lead": "默认 <b>morning_epiphany</b> 后台 0 LLM 调用；越过阈值 θ = 72 才在下次开工简报顺路夹带 <b>&lt;= 280 B</b>。",
            "svg": vis_free_energy_ignition_and_modes(),
            "script": (
                "怎么回答大家最关心的问题——会烧掉多少 Token？答案取决于自由能热力学四档模式。\n"
                "默认启用的 morning_epiphany 模式，后台永远是 0 次 LLM 调用、0 额外账单。平时系统稳态健康，自由能曲线远远贴在阈值 72 下面，啥也不会发生；一旦记忆冲突、复盘摩擦或跨域涌现叠加越过阈值，它只暂存一条严格不超过 280 字节的晨间顿悟脉冲，顺着你下一次打开会话的 body_brief 搭便车送达，不单独发一次请求。\n"
                "如果你真的有闲置本地显卡，可以切到 local_subconscious 接 Ollama；如果你预算充裕想让 AI 主动深思，再切到 active_monologue，每天硬封顶 16,000 Token、单次 4,000 Token，一旦烧穿预算或连续两次反刍无效，系统立刻自动降级回 morning_epiphany。"
            ),
        },
        {
            "eyebrow": "04 · 核心护城河",
            "title": "传出副本门禁：把「真逆熵顿悟」与「病理反刍」彻底切开",
            "lead": "不是每一次“我觉得”都配写入长期记忆。<b>没有宿主实证锚点且无法压降自由能，一律隔离冷却 72 小时</b>。",
            "svg": vis_corollary_discharge_anti_rumination(),
            "script": (
                "人为什么不会把自己的每一次胡思乱想都当成客观事实？神经科学里有个精妙机制叫传出副本，Corollary Discharge。你产生一个念头或动作指令的同时，大脑会发出一份副本去和现实感觉回传做对账。\n"
                "我们把这套机制写进了 consciousness_verify.rs。无论外置驱动吐出多么头头是道的长篇大论，想落盘成长期记忆之前必须连过三道铁门：第一道是密钥脱敏和防提示词注入扫描；第二道是逐条回查它引用的 mem:<id> 实证锚点是不是真实存在；第三道是核算冲突关闭与自由能变化 ΔF 是否真的为负。只要有一个环节编造证据、空谈鸡汤，立刻打标 quarantined_rumination，零记忆写入，并给这个问题的指纹上 72 小时冷却锁。"
            ),
        },
        {
            "eyebrow": "05 · 安全边界",
            "title": "awaken_driver.v1：外置脑唤醒驱动的供应链硬钉扎",
            "lead": "JSON-over-stdio 协议 + <b>恒定时间 SHA-256 校验</b> + 最小环境变量隔离 + 2 MiB 封顶 + 超时强杀。",
            "svg": svg_pipeline(
                steps=[
                    {
                        "tag": "MANIFEST",
                        "title": "awaken_driver.toml",
                        "lines": ["声明 protocol / tier", "锁定入口真实 sha256"],
                        "accent": C_TEAL_D,
                        "bg": C_TEAL_L,
                        "icon": "database",
                    },
                    {
                        "tag": "PIN CHECK",
                        "title": "恒定时间 SHA-256",
                        "lines": ["比对字节零短路", "篡改即抛 MISMATCH"],
                        "accent": C_CLAY,
                        "bg": C_CLAY_L,
                        "icon": "lock",
                    },
                    {
                        "tag": "SANDBOX",
                        "title": "最小 env 隔离",
                        "lines": ["禁路径穿越与软链", "2 MiB 封顶 · 超时强杀"],
                        "accent": C_GOLD,
                        "bg": C_GOLD_L,
                        "icon": "shield",
                    },
                    {
                        "tag": "VERIFY",
                        "title": "CorollaryVerifier",
                        "lines": ["脱敏 + 锚点回查", "强制 ΔF < 0 门禁"],
                        "accent": C_GREEN,
                        "bg": C_GREEN_L,
                        "icon": "check",
                    },
                ],
                bottom_panels=[
                    {
                        "title": "Fail-Closed 供应链防线",
                        "accent": C_CLAY,
                        "icon": "lock",
                        "lines": [
                            "单字节篡改 → 当场拒执 SHA256_MISMATCH",
                            ("IO 限额 2 MiB · timeout 强杀防挂死", True),
                            "驱动永远无法绕过脱敏与反注入扫描",
                        ],
                    },
                    {
                        "title": "三大随仓参考驱动",
                        "accent": C_TEAL,
                        "icon": "plug",
                        "lines": [
                            ("ollama_local · 本地显卡零账单", True),
                            ("hermes_cli · 本地智能体深整合", True),
                            ("claude_headless · 高阶无头慢思考", True),
                        ],
                    },
                ],
                mid="dmn_drv",
            ),
            "script": (
                "外置驱动虽然灵活，但也意味着供应链攻击面。所以我们复用仓库 M3 级的硬钉扎思路：每个驱动目录必须带 awaken_driver.toml 清单，写死入口脚本的真实 SHA-256 摘要。\n"
                "每次调用前做恒定时间比对，只要被人改了一个字节直接 Fail-Closed 拒绝执行；子进程只继承最小安全环境变量，严格拦截路径穿越和软链逃逸，读写各自封顶 2 MiB，超时直接强杀。最关键的是，哪怕驱动完全被攻破，它吐出来的任何文本也必须回流进传出副本门禁，不可能绕过脱敏、防注入和证据核验。"
            ),
        },
        {
            "eyebrow": "06 · 三大参考驱动",
            "title": "一套协议通吃本地模型、CLI Agent 与无头云端大脑",
            "lead": "三大参考实现随仓交付，均附真实 SHA-256 钉扎与 <b>--dry-run</b> 零成本演练模式。",
            "svg": svg_columns(
                cols=[
                    {
                        "tag": "TIER · LOCAL",
                        "title": "ollama_local",
                        "accent": C_GREEN,
                        "bg": C_GREEN_L,
                        "icon": "bolt",
                        "metric": "LOCAL",
                        "lines": [
                            "对接本机 Ollama HTTP 接口",
                            "零云端费用、数据不出宿主机",
                            ("真实 SHA-256 清单已钉扎", True),
                        ],
                        "foot_val": "--driver ollama_local",
                    },
                    {
                        "tag": "TIER · CLI",
                        "title": "hermes_cli",
                        "accent": C_TEAL,
                        "bg": C_TEAL_L,
                        "icon": "terminal",
                        "metric": "CLI",
                        "lines": [
                            "桥接本地 Hermes CLI 智能体",
                            "受 daily_token_budget 封顶",
                            ("支持 --dry-run 零成本演练", True),
                        ],
                        "foot_val": "--driver hermes_cli",
                    },
                    {
                        "tag": "TIER · CLOUD",
                        "title": "claude_headless",
                        "accent": C_CLAY,
                        "bg": C_CLAY_L,
                        "icon": "brain",
                        "metric": "CLOUD",
                        "lines": [
                            "桥接无头 Claude 慢思考模式",
                            "连续 2 次反刍自动降级回默认",
                            ("必经脱敏与锚点回查门禁", True),
                        ],
                        "foot_val": "--driver claude_headless",
                    },
                ],
                bottom_banner=(
                    "按 JSON-over-stdio 协议，半小时即可接入任意本地或云端大脑",
                    "examples/awaken_drivers/",
                    "teal",
                ),
            ),
            "script": (
                "为了让大家拿到仓库就能复现，我们直接随仓附带了三个参考驱动：ollama_local 走本地显卡，hermes_cli 桥接本地命令行智能体，claude_headless 接高阶云端无头推理。\n"
                "三个脚本都支持 dry-run，不需要你先配好显卡或云端 Key，就能立刻把自由能点火、协议往返、传出副本核验整条链路跑通。未来你也可以按同样的 JSON-over-stdio 规范，半小时写出自己的 Gemini、Qwen 或 DeepSeek 驱动。"
            ),
        },
        {
            "eyebrow": "07 · 工程克制",
            "title": "不膨胀的史诗特性：冻结计数零突破，全端 1:1 对齐",
            "lead": "只复用现有基础设施，把新能力严丝合缝嵌进 <b>CLI / MCP / REST / PDP / Metrics / WebUI / Demo</b>。",
            "svg": svg_metrics_table(
                kpis=[
                    ("0 张", "新增 SQLite 表", "复用 kernel_event_log"),
                    ("0 tok", "默认后台开销", "morning_epiphany 默认档"),
                    ("27", "特征记分卡总数", "新增 #27 RFC 42 记分项"),
                    ("8 幕", "真引擎演练剧场", "新增 scene-8 内存沙盒"),
                ],
                headers=["架构维度", "RFC 42 变更策略", "工程约束", "状态"],
                rows=[
                    ["模块 / 表 / SPI", "复用 body_consciousness 事件流", "27 / 33 / 66 零突破", "PASS"],
                    ["MCP 与 action", "挂接 body_ops_state (+4 动作)", f"47 工具不变 · 7/78/{ACTION_CNT}", "PASS"],
                    ["CLI / REST / PDP", "body awaken · /api/v1/body/awaken/*", "L0 观测 / L1 自治", "PASS"],
                    ["Prometheus 指标", "导出 5 项意识觉醒原子指标", "ignitions / crystals / rumination", "PASS"],
                    ["记分卡与演练剧场", f"Scorecard #{SCORECARD_CNT} · Demo scene-8", "隔离沙盒 · 演完零污染", "PASS"],
                ],
                col_xs=[40, 320, 860, 1240],
                footnote="零内置 LLM SDK · 零新顶层模块 · 4KiB domain schema 预算全档通过",
            ),
            "script": (
                "史诗级特性最怕写成失控的大泥球。RFC 42 刻意给自己套了最严的紧箍咒：不加一张新 SQLite 表，不加一个新顶层模块，不破 47 个 MCP 工具的冻结上限，也不在 Core 里塞进一行 LLM SDK。\n"
                "所有状态全部落在既有的 kernel_event_log 流上，四个新动作挂进 body_ops_state，同时严守 4KiB schema 预算。CLI、REST、PDP、Prometheus 指标、功能记分卡第 27 项、WebUI DMN 中枢以及第 8 幕真引擎剧场，全部同源齐备。"
            ),
        },
        {
            "eyebrow": "08 · 现场对比",
            "title": "盲目定时反思 vs 自由能点火与反反刍闭环",
            "lead": "在独立内存沙盒实跑第 8 幕：同一份失调冲突，两种设计截然不同的结果。",
            "svg": svg_compare_rows(
                headers=("对比维度", "传统 Cron 反思日记", "Agent Body DMN (RFC 42)"),
                rows=[
                    ("后台日常开销", "每小时 Cron 空转，健康态白烧 tok", "静息态 0 LLM 调用 · 0 额外 Token"),
                    ("提醒注入方式", "独立拉起长会话刷屏打扰", "越阈值暂存 <=280B 搭便车进 brief"),
                    ("无锚点空想", "照单全收写进向量库制造噪音", "当场隔离并冷却 72 小时"),
                    ("有证据冲突", "与旧记忆混存难以判定真伪", "回查 mem:<id> · ΔF < 0 写入结晶"),
                    ("供应链安全", "直传明文，脚本篡改无感知", "脱敏防注入 + SHA-256 硬钉扎"),
                ],
                takeaway=("真逆熵 ≠ 话多，而是沉默有度、点火有据、落盘可证伪", "DEMO ACT 8 · scene-8"),
            ),
            "script": (
                "在 WebUI 路演剧场第 8 幕里，我们会在独立内存沙盒里现场埋进两组真实记忆冲突和一条复盘摩擦，然后当场演练两次结案。第一次故意喂进去一段听起来很深刻、但引用了虚假锚点的空想独白——门禁一毫秒就把它打回 quarantined_rumination 并挂上 72 小时冷却；第二次提交真实锚点并关闭冲突副本，立刻完成 ΔF 小于零的真逆熵结晶。\n"
                "你不用相信任何概念包装，打开浏览器点一下第 8 幕，或者在终端跑一条 demo 命令，就能亲眼看到全过程。"
            ),
        },
        {
            "eyebrow": "09 · 适用边界",
            "title": "坦诚交代前提假设与适用边界",
            "lead": "第一性原理意味着不仅讲它能做什么，更要写清<b>什么时候不该开高消耗档位</b>。",
            "svg": svg_matrix_2x2(
                quads=[
                    {
                        "tag": "✓ 默认推荐 · 0 TOK",
                        "title": "morning_epiphany",
                        "accent": C_GREEN,
                        "bg": C_GREEN_L,
                        "icon": "check",
                        "lines": [
                            "适合所有日常开发机与生产宿主",
                            "0 后台 Token 开销，绝不偷跑账单",
                            "越阈值才夹带 <=280B 晨间顿悟",
                        ],
                    },
                    {
                        "tag": "✓ 本地算力档",
                        "title": "local_subconscious",
                        "accent": C_TEAL_D,
                        "bg": C_TEAL_L,
                        "icon": "bolt",
                        "lines": [
                            "适合常驻 Ollama 的个人工作站",
                            "利用空闲显卡静默整理离线冲突",
                            "敏感上下文全程不出宿主机",
                        ],
                    },
                    {
                        "tag": "△ 谨慎开启高耗档",
                        "title": "active_monologue",
                        "accent": C_GOLD,
                        "bg": C_GOLD_L,
                        "icon": "gauge",
                        "lines": [
                            "仅用于多库/长期演进复杂项目",
                            "务必配置 16k 日预算与 72h 冷却",
                            "连续 2 次反刍自动降级回默认档",
                        ],
                    },
                    {
                        "tag": "✗ 明确认识论边界",
                        "title": "不是通用 AGI 灵魂",
                        "accent": C_CLAY,
                        "bg": C_CLAY_L,
                        "icon": "shield",
                        "lines": [
                            "它是可证伪的负熵稳态控制环",
                            "借用 DMN/自由能/传出副本同构",
                            "不宣称 LLM 拥有主观体验或意识",
                        ],
                    },
                ],
                footer_banner="假设变化时结论也随之变化：先守 0-Token 稳态，再按预算逐级放开慢思考",
            ),
            "script": (
                "最后一定要把话说透：RFC 42 取名「意识觉醒，自动逆熵」，借用的是人脑 DMN、自由能原理和传出副本这三条经得起文献查验的工程同构，而不是去吹嘘机器产生了人类的主观感受。\n"
                "在绝大多数场景里，保持默认的 morning_epiphany 就足够好——它零后台账单、零隐私外泄、零记忆污染；只有当你明确知道自己在做什么、并且备好本地算力或预算上限时，才建议切到更积极的驱动档位。一旦连续两次空想反刍，自动降级机制也会替你踩住刹车。"
            ),
        },
        {
            "eyebrow": "10 · 收官与复现",
            "title": "一条命令唤醒你的第七涌现中枢",
            "lead": "从今天起，Agent 本体不仅拥有六大生理器官，更拥有了<b>懂得何时沉默、何时警醒、何时证伪</b>的内生稳态中枢。",
            "svg": svg_closing(
                kicker=f"SERIES 07 FINALE · RFC 42 · v{APP_VER}",
                headline="静息零开销 · 失调才点火 · 无证据不入库",
                pillars=[
                    ("采样与状态", "agent-body body awaken status --json", "0-Token 查看当前自由能与账本"),
                    ("驱动演练", "body awaken run --driver ollama_local --dry-run", "零成本验证 SHA-256 钉扎契约"),
                    ("第 8 幕沙盒", "agent-body demo run scene-8", "亲眼验证反刍隔离与结晶闭环"),
                ],
                open_question="你觉得「懂得什么时候保持沉默」算不算 Agent 走向真正成熟的标志？",
                next_talk="深度文档：docs/idea_doc/06-* · docs/design_doc/42-* · docs/best_practices/10-*",
            ),
            "script": (
                "复现门槛极低，屏幕上的三条主命令可以直接复制执行：先看 status 查当前自由能，再用 dry-run 演练外置驱动契约，最后跑 demo run scene-8 在内存沙盒里亲眼验证反反刍门禁。\n"
                "如果你把人脑的暗能量与工程里的确定性放到同一张桌上，你会发现最克制的架构反而最接近生命的优雅。谢谢大家。"
            ),
        },
    ]

    render_deck(
        doc_title=f"第 07 讲 · 意识觉醒与自动逆熵（RFC 42） — Agent Body",
        brand_label="SERIES 07 / 07 · 意识觉醒",
        foot_label=f"AGENT BODY · 第 07 讲：意识觉醒与自动逆熵 (RFC 42 · v{APP_VER})",
        slides_data=slides,
        out_path=OUT / "07-consciousness-awakening-and-negentropy.html",
    )


if __name__ == "__main__":
    build_talk_07()
    print("✅ Built presentation/07-consciousness-awakening-and-negentropy.html")
