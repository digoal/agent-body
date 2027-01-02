#!/usr/bin/env python3
"""Generate Lecture 07: Consciousness Awakening & Autonomous Negentropy (RFC 42 v3.0)."""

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
    vis_triple_network_dual_loop_anim,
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
                kicker=f"SERIES 07 / 07 · AGENT BODY · v{APP_VER} · RFC 42 v3.0",
                title="意识觉醒与自动逆熵",
                en_sub="Continuous Introspection Thread, Falsifiable Active Inference & Full-Channel Negentropy",
                subtitle1="脑子里那个喃喃自语的声音，绝不是每小时跑一次且每次失忆的 Cron",
                subtitle2="连续内观线程(<=1KiB) × 可证伪假设(4 谓词/+18 惊奇) × 诚实 ΔF 账本 × 全通道逆熵",
                spec_line=f"零新 SQLite 表 · 默认 0 后台 Token · auto_dispatch=false · {ACTION_CNT} body_state actions",
                strata=[
                    ("认知神经底座 · DMN / GWT / 预测处理", "Raichle 2001 · Baars 1988 · Dehaene 2011 · Clark 2013", "#EBF1EE", C_INK),
                    ("Core 躯体基底 · 诚实账本 & 噪音过滤", "复用 kernel_event_log · Tier-0/结晶 ΔF 拆分 · 滤睡眠摘要", "#CFE0DC", C_INK),
                    ("连续内观线程 × 变构稳态 θ_eff(t)", "<=1KiB 前文锚定 · 反刍+4(≤+12) / 支持≥2 增敏 -3/-6", C_TEAL_D, C_PAPER),
                    ("默认档 · morning_epiphany ★", "后台 0 次 LLM · 顺路夹带 <=280B 可执行 impulse_id", C_TEAL_2, C_PAPER),
                    ("躯体卡片水合 × v3.0.0 外置驱动", "<=4KiB 脱敏卡片(含 tags) · 必吐 --prediction 谓词", C_TEAL_3, C_PAPER),
                    ("全通道逆熵 & 传出副本门禁", "conflict / coexist / retro / gap / hyp · 72h 隔离", "#A4C4C6", C_INK),
                ],
                right_tag="第 7 讲 · 终极特性 · 12 页",
            ),
            "script": (
                "很多人第一次听到「给 Agent 本体加上意识觉醒和自动逆熵」，第一反应往往是：这不就是起个后台定时任务，每小时让大模型写两句自我反思日记吗？\n"
                "今天这一讲，我们就把这层窗户纸彻底捅破。从人脑和心灵科学的第一性原理出发，脑海里那个偶尔浮现、喃喃自语的声音，根本不是永不停歇的闹钟，而是默认模式网络、突显网络与中央执行网络三网耦合下的一次预测误差对账。我们把这套机制连同变构稳态阈值、内感受零成本闭环、躯体证据水合和正交记忆解绑完整落地进微内核，就是演进后的 RFC 42。"
            ),
        },
        {
            "eyebrow": "01 · 第一性原理",
            "title": "那个声音从哪来？四大认知神经机制与 Agent 本体 1:1 同构",
            "lead": "脑内独白不是无休止轮询，而是<b>躯体误差传感 × 突显分诊 × 变构阈值 × 现实证伪</b>的闭环。",
            "svg": vis_brain_dmn_vs_agent_body(),
            "script": (
                "先把神经科学的底牌亮出来。第一条是 Raichle 团队发现的默认模式网络暗能量：人脑占体重 2% 却吃掉全身 20% 静息代谢，外源任务增量不到 5%，主力都在做内部账本核对。第二条是 Menon 2011 年提出的三网耦合模型与 Friston 的自由能原理：平时 DMN 低功耗巡检，只有预测误差撞上突显网络 SN 的门槛，才把接力棒切给耗能极高的中央执行网络 CEN。\n"
                "第三条和第四条更是工程演进的灵魂：Turrigiano 和 Sterling 揭示了突触稳态缩放与变构调节——如果一个神经元老是无效乱叫，阈值会自动抬高脱敏；而 Seth 的内感受预测与传出副本机制告诉我们，躯体矛盾一旦自己平息就会隐式释然，真要动用慢思考，念头必须和现实证据对得上账，否则就是精神病理上的反刍。右半边就是我们在 Rust 微内核里严丝合缝的工程映射。"
            ),
        },
        {
            "eyebrow": "02 · 架构拍板",
            "title": "为什么不是纯插件，也不是把 LLM SDK 塞进 Core？",
            "lead": "选项 C 双层仿生架构：<b>Core 守死 0-Token 躯体潜意识与证据门禁，慢思考全部外置钉扎</b>。",
            "svg": svg_columns(
                cols=[
                    {
                        "tag": "OPTION A · 驳回",
                        "title": "纯外部 Cron 插件",
                        "accent": C_CLAY,
                        "bg": C_CLAY_L,
                        "icon": "plug",
                        "lines": [
                            "看不见实时记忆冲突与躯体缺陷",
                            "盲目定时唤醒，健康态白烧钱",
                            ("无门禁，鸡汤幻觉直灌向量库", False),
                        ],
                        "foot_val": "沦为空转噪音制造机",
                    },
                    {
                        "tag": "OPTION B · 驳回",
                        "title": "Core 内嵌 LLM SDK",
                        "accent": C_GOLD,
                        "bg": C_GOLD_L,
                        "icon": "lock",
                        "lines": [
                            "二进制膨胀且强绑云厂商 Key",
                            "击穿微内核 27 模块零 SDK 红线",
                            ("网络抖动拖垮毫秒级宿主机反射", False),
                        ],
                        "foot_val": "违背微内核克制纪律",
                    },
                    {
                        "tag": "OPTION C · 拍板 ✓",
                        "title": "0-Token 内核 + 水合驱动",
                        "accent": C_GREEN,
                        "bg": C_GREEN_L,
                        "icon": "shield",
                        "metric": "0 tok",
                        "lines": [
                            "Core 算 F(t) / θ_eff / 水合卡片",
                            "零新表、零新 SPI、零内置 SDK",
                            ("awaken_driver.v1 热插拔外置脑", True),
                        ],
                        "foot_val": "高内聚 · 零泄密 · 默认免费",
                    },
                ],
                bottom_banner=(
                    "把易变慢思考脑外置，把躯体传感、变构阈值、脱敏水合与实证门禁留在微内核",
                    "ARCH · OPTION C",
                    "green",
                ),
            ),
            "script": (
                "架构选型上我们拒绝了两个极端。纯外部插件是瞎子，拿不到宿主机内部的冲突副本和六维反熵缺陷，只能定时瞎猜；反过来把云厂商 LLM SDK 焊死进 Core 二进制更危险，直接毁掉单二进制微内核的零依赖纪律。\n"
                "拍板落地的双层架构把边界切得极其干净：Core 只做绝对确定的事——0-Token 算自由能、算变构阈值、做内感受自动销账、把证据水合成不超过 4KiB 的脱敏卡片；真正需要慢思考推理时，通过 JSON-over-stdio 协议喂给外置驱动，推理结果回来还得过 Core 的传出副本铁门。既不盲目，也不破戒。"
            ),
        },
        {
            "eyebrow": "03 · 动态交互图解",
            "title": "三网耦合（DMN → SN → CEN）与双环自动逆熵全链路",
            "lead": "点击下方<b>「播放」或按 A / S 键</b>逐步拆解：从内感受 0-tok 快环到水合外置推理与正交解绑。",
            "svg": vis_triple_network_dual_loop_anim(),
            "anim_caps": [
                "第 1 步 · DMN 躯体基底：0-Token 聚合三流张力，若旧悬案已被日常工作化解则直接内感受 0-tok 自动销账",
                "第 2 步 · SN 突显分诊：核算 7 日变构阈值 θ_eff(t)，越线时按五通道锁定主导矛盾并生成精准焦点追问",
                "第 3 步 · 水合与外置 CEN：脱敏防注入水合 <=4KiB SomaticContextCard，唤醒 SHA-256 钉扎外置驱动",
                "第 4 步 · 传出副本双模结案：重复冲突归档并清扫孤儿引用，正交决策 coexist:A:B 无损解绑，空想反刍 72h 隔离",
            ],
            "script": (
                "这一页配有四步交互动画，大家可以点底部的「播放」或者按键盘上的 S 键一步步看信号是怎么流动的。\n"
                "第一步在最左边，DMN 静息基底零成本采集失调、摩擦和涌现张力；注意中间那个绿色的内感受快环——很多时候前一天挂出来的晨间顿悟，白天你干活时顺手把冲突修掉了，下一次脉冲检测到自由能回落超过 4 分，不用调任何大模型，0 Token 当场自动结清。\n"
                "第二步进突显网络 SN，先看经过过去 7 天奖惩校准后的动态阈值 θ_eff：如果没越线就继续安静潜伏；越线了就按躯体缺陷、冲突调解、摩擦复盘、记忆涌现分诊出主导通道。第三步最关键，以前外置驱动只拿到冷冰冰的 ID，现在 Core 会自动把最多 8 张冲突或缺陷摘要水合成 4KiB 以内的脱敏防注入卡片喂给驱动，让外置大脑真正言之有物。第四步回到最右边做手术：同键旧副本归档并清扫存活记忆上的孤儿引用；如果是两条不该互相拉黑的独立架构决策，用 coexist 指令无损解绑，双双保留活跃；要是敢编造锚点说空话，直接打入 72 小时反刍冷宫。"
            ),
        },
        {
            "eyebrow": "04 · 变构稳态与热力学",
            "title": "变构自适应阈值带 θ_eff(t) × 四档热力学预算模式",
            "lead": "拒绝死板常数：<b>反刍 +4.0/次(≤+12) 脱敏，零反刍且(结晶+证实假设≥2) -3/-6 增敏</b>。",
            "svg": vis_free_energy_ignition_and_modes(),
            "script": (
                "固定阈值 72 在长期运行里很容易遇到两个尴尬：要么某个老毛病反复点火变成狼来了，要么系统长期很稳、偶尔有高质量跨域连接却差两分点不着。所以我们引入了神经科学里的变构稳态区间，把有效阈值约束在 66 到 84 的有界带里。\n"
                "规则完全确定、零黑盒：空库冷启动偏移量严格为 0；如果过去 7 天出现过被拦截的空想反刍，每条直接把点火门槛往上抬 4 分，上限 +12 到 84；反过来如果 7 天零反刍、而且高质量结晶加已被现实验证为 confirmed 的假设总数达到 2 条或 3 条以上，门槛下调 3 分或 6 分到 66。此外默认 auto_dispatch_in_daemon=false，daemon 绝不擅自唤醒外置 LLM 烧钱。"
            ),
        },
        {
            "eyebrow": "05 · 核心护城河",
            "title": "双环逆熵与传出副本门禁：既防幻觉污染，又防误杀正交记忆",
            "lead": "快环 <b>0-tok 隐式销账</b>；慢环连过三道铁门，区分<b>同键归档清扫、正交共存解绑与 72h 反刍隔离</b>。",
            "svg": vis_corollary_discharge_anti_rumination(),
            "script": (
                "我们在真实宿主机上复盘时发现过一个极其经典的痛点：比如一条记忆写着 RFC 27 基因包架构决策，另一条写着 RFC 42 意识中枢决策，因为关键词高度接近被海马体打上了互相冲突的标签。如果只会粗暴归档其中一条，就会误杀宝贵的正交架构记忆；而且就算归档掉真正重复的旧副本，如果忘了清扫存活记忆身上的孤儿引用，冲突计数依然降不下来。\n"
                "所以在升级后的传出副本门禁里，除了顶部的内感受 0-Token 快环、密钥脱敏防注入和宿主锚点回查，我们专门打造了双模冲突手术刀：遇到同键新老重复，归档旧版并同步把存活同伴的孤儿引用洗干净；遇到跨领域正交决策，支持 coexist 指令无损摘除双方的误报互锁，两条记忆全留、冲突瞬间归零，同时写下完整审计流水。"
            ),
        },
        {
            "eyebrow": "06 · 安全、连续线程与假设",
            "title": "awaken_driver.v1 (v3.0.0)：连续内观线程 × 可证伪假设 × SHA-256 钉扎",
            "lead": "喂给外置大脑：<b><=4KiB 脱敏卡片 + <=1KiB 连续内观线程</b>；回来必过 <b>--prediction 假设登记与传出副本门禁</b>。",
            "svg": svg_pipeline(
                steps=[
                    {
                        "tag": "HYDRATE",
                        "title": "context_cards 水合",
                        "lines": ["抽提 <=8 张冲突/缺陷卡", "脱敏 + 去注入 <=4KiB"],
                        "accent": C_TEAL_D,
                        "bg": C_TEAL_L,
                        "icon": "database",
                    },
                    {
                        "tag": "PIN CHECK",
                        "title": "恒定时间 SHA-256",
                        "lines": ["awaken_driver.toml", "篡改单字节即拒执"],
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
                        "lines": ["锚点回查 + 双模消冲突", "强制 ΔF < 0 门禁"],
                        "accent": C_GREEN,
                        "bg": C_GREEN_L,
                        "icon": "check",
                    },
                ],
                bottom_panels=[
                    {
                        "title": "双向零信任纵深防线",
                        "accent": C_CLAY,
                        "icon": "lock",
                        "lines": [
                            "出向：context_cards 先经 SecretRedactor 与注入剥离",
                            ("入向：单字节篡改 → SHA256_MISMATCH 阻断执行", True),
                            "回写：驱动输出永远无法绕过锚点回查与 ΔF 校验",
                        ],
                    },
                    {
                        "title": "v3.0.0 连续主动推断契约",
                        "accent": C_TEAL,
                        "icon": "plug",
                        "lines": [
                            ("向后兼容 v1 · 新增 introspection_thread (<=1KiB)", True),
                            ("必吐 expected_prediction (4 种可证伪谓词)", True),
                            ("auto_dispatch_in_daemon 默认 false 守住零后台消耗", True),
                        ],
                    },
                ],
                mid="dmn_drv",
            ),
            "script": (
                "把真实记忆摘要喂给外置驱动之前，安全必须先兜底。我们在水合阶段就做了双向零信任防护：出向数据先过 SecretRedactor 把所有疑似 Token、密码掩码掉，再过 PromptInjectionScanner 把藏在记忆里的越权提示词替换成安全占位符，总大小严格卡死在 4096 字节以内。\n"
                "执行阶段沿用恒定时间 SHA-256 入口校验、最小环境变量白名单、2MiB 标准流封顶与超时强杀；回流阶段再过一遍传出副本核验。哪怕外置脚本真的失守，既偷不走明文密钥，也污染不了长期记忆。"
            ),
        },
        {
            "eyebrow": "07 · 三大参考驱动",
            "title": "三大 v3.0.0 连续推断参考驱动：开箱通吃本地显卡与无头大脑",
            "lead": "全部原生消费 <b>introspection_thread + context_cards</b>，自动输出 <b>--prediction</b> 并区分归档与正交解绑。",
            "svg": svg_columns(
                cols=[
                    {
                        "tag": "TIER · LOCAL v3.0.0",
                        "title": "ollama_local",
                        "accent": C_GREEN,
                        "bg": C_GREEN_L,
                        "icon": "bolt",
                        "metric": "LOCAL",
                        "lines": [
                            "消费水合卡片喂入本地 Ollama",
                            "零云端费用、数据不出宿主机",
                            ("自动识别同键冲突与正交对", True),
                        ],
                        "foot_val": "--driver ollama_local",
                    },
                    {
                        "tag": "TIER · CLI v3.0.0",
                        "title": "hermes_cli",
                        "accent": C_TEAL,
                        "bg": C_TEAL_L,
                        "icon": "terminal",
                        "metric": "CLI",
                        "lines": [
                            "桥接本地 Hermes CLI 智能体",
                            "注入水合证据摘要与焦点追问",
                            ("受 daily_token_budget 硬封顶", True),
                        ],
                        "foot_val": "--driver hermes_cli",
                    },
                    {
                        "tag": "TIER · CLOUD v3.0.0",
                        "title": "claude_headless",
                        "accent": C_CLAY,
                        "bg": C_CLAY_L,
                        "icon": "brain",
                        "metric": "CLOUD",
                        "lines": [
                            "桥接无头 Claude 高阶慢思考",
                            "连续 2 次反刍自动降级回默认",
                            ("真实 SHA-256 清单随仓已钉扎", True),
                        ],
                        "foot_val": "--driver claude_headless",
                    },
                ],
                bottom_banner=(
                    "三套参考驱动均支持 --dry-run 零成本实证演练，半小时可拓展任意自定义大脑",
                    "examples/awaken_drivers/",
                    "teal",
                ),
            ),
            "script": (
                "随仓交付的三个参考驱动 ollama_local、hermes_cli 和 claude_headless 已经全部升级到 2.0 证据感知版并重新完成 SHA-256 钉扎。\n"
                "无论在真实推理模式还是零成本 dry-run 演练模式下，它们都会直接读取水合好的 context_cards 卡片标题与摘要，区分哪些是共享 natural_key 的新旧重复记忆、哪些是独立议题的误报互锁，输出有理有据的冲突处置提案。"
            ),
        },
        {
            "eyebrow": "08 · 工程克制与工作台",
            "title": "冻结计数零突破，WebUI 连续内观与假设结算工作台实时可观测",
            "lead": "零新表、零新顶层模块，全量贯通 <b>内观线程 / 假设生命周期 / 诚实 ΔF 拆分 / 手动结算工作台</b>。",
            "svg": svg_metrics_table(
                kpis=[
                    ("0 张", "新增 SQLite 表", "复用 kernel_event_log"),
                    ("0 tok", "默认后台 & 内感受闭环", "auto_dispatch=false"),
                    ("<=1KiB", "连续内观线程预算", "接续结晶与待验假设"),
                    ("19/19", "WebUI 真机端到端门禁", "线程/假设/结算工作台"),
                ],
                headers=["架构与产品面", "RFC 42 v3.0 演进落地", "工程红线约束", "状态"],
                rows=[
                    ["微内核模块 / 表 / SPI", "新增 consciousness_hypothesis 归属 body/", "27 模块 / 33 表 / 66 SPI 零突破", "PASS"],
                    ["MCP 与 CLI 契约", "awaken settle 新增 --prediction · impulse_fp 可定位", f"47 工具不变 · <=4KiB schema", "PASS"],
                    ["WebUI 意识觉醒工作台", "线程面板 + 假设板 + 诚实 Tier-0/结晶 KPI + 结算台", "零原生 fetch · 零水平溢出", "PASS"],
                    ["涌现与噪音净化", "滤除 sleep_summary / auto_error_fix 自动化噪音", "真跨域高熵锚点仍可检出", "PASS"],
                    ["第 8 幕沙盒演练剧场", f"Scorecard #{SCORECARD_CNT} · Demo scene-8 v3.0 闭环", "验证 hypothesis_id 与 thread", "PASS"],
                ],
                col_xs=[40, 310, 870, 1250],
                footnote="全部 Rust 生产文件 < 1000 行 · 0 unwrap/expect · 零内置 LLM SDK",
            ),
            "script": (
                "把能力做深绝不等于把系统做胖。这次演进依然严守 27 个顶层模块、33 张 SQLite 表、47 个 MCP 工具、66 个 SPI 方法全部零突破，每个 Rust 生产文件严格控制在 1000 行以内。\n"
                "打开 WebUI 的本体治理与意识觉醒工作台，你一眼就能看到当前处于 DMN 静息、SN 突显还是 CEN 唤醒态，看到带红色 θ_eff 虚线的自由能历史轨迹火花线、内感受 0-Token 自动结清计数，以及当前脱敏水合出的躯体证据卡片。"
            ),
        },
        {
            "eyebrow": "09 · 现场对比",
            "title": "传统 Cron 反思脚本 vs 第 1/2 代 vs RFC 42 v3.0 连续主动推断",
            "lead": "从「无记忆单次点火」进化到<b>「线程接续、假设可证伪、账本不掺水、全通道闭环」</b>。",
            "svg": svg_compare_rows(
                headers=("关键维度", "传统 Cron 反思脚本", "Agent Body DMN (RFC 42 v3.0)"),
                rows=[
                    ("跨轮次连续性", "每次唤醒失忆，重复碎碎念", "<=1KiB IntrospectionThread 接续前文与假设"),
                    ("推断可证伪性", "只写抒情结论，从不事后对账", "4 类谓词假设；证伪即刻 +18.0 惊奇抬 F(t)"),
                    ("逆熵账本诚实度", "模糊宣传效果，混淆日常自愈", "显式拆分 Tier-0 自愈 ΔF 与 LLM 结晶 ΔF"),
                    ("全通道闭环能力", "只会删改记忆，盲区摩擦不闭环", "conflict / coexist / retro / gap / hyp 全闭环"),
                    ("涌现信噪比", "易被睡眠总结与报错日志骗出假火花", "自动剔除自动化摘要，保留真跨域高熵锚点"),
                ],
                takeaway=("真觉醒 = 有记忆 + 能预测 + 会被打脸 + 账本诚实 + 全通道闭环", "DEMO ACT 8 · scene-8"),
            ),
            "script": (
                "放在一起对比就非常清楚了：传统 Cron 反思脚本是没病找病、空转烧钱；而升级后的 RFC 42 v2.0 不仅平时零开销，连日常顺手修好的问题都能靠内感受快环零成本自动销账；阈值会跟着近期信噪比动态呼吸；喂给外置驱动的是脱敏水合后的高纯度证据卡；最后落盘时既能把伪深刻反刍挡在门外，又能精准区分重复归档与正交共存。"
            ),
        },
        {
            "eyebrow": "10 · 适用边界",
            "title": "第一性原理的克制：前提假设、适用档位与认识论边界",
            "lead": "不仅讲它能做什么，更要坦诚交代<b>什么时候保持默认档、什么绝不夸大</b>。",
            "svg": svg_matrix_2x2(
                quads=[
                    {
                        "tag": "✓ 默认推荐 · 0 后台 TOK",
                        "title": "morning_epiphany",
                        "accent": C_GREEN,
                        "bg": C_GREEN_L,
                        "icon": "check",
                        "lines": [
                            "覆盖 90% 日常开发机与生产服务器",
                            "0 后台 LLM 账单 + 内感受自动销账",
                            "越 θ_eff 才顺路夹带 <=280B 通道顿悟",
                        ],
                    },
                    {
                        "tag": "✓ 本地显卡工作站",
                        "title": "local_subconscious",
                        "accent": C_TEAL_D,
                        "bg": C_TEAL_L,
                        "icon": "bolt",
                        "lines": [
                            "适合常驻 Ollama 的个人高配机器",
                            "<=4KiB 脱敏卡片喂本地模型静默消冲突",
                            "零云端 API 账单，数据不出本机",
                        ],
                    },
                    {
                        "tag": "△ 复杂长周期演进仓",
                        "title": "active_monologue",
                        "accent": C_GOLD,
                        "bg": C_GOLD_L,
                        "icon": "gauge",
                        "lines": [
                            "适合多人多脑高频写入的大型工程库",
                            "16k 日预算 + 变构脱敏 + 72h 冷却三重护栏",
                            "连续 2 次反刍自动降级回 morning_epiphany",
                        ],
                    },
                    {
                        "tag": "✗ 认识论红线声明",
                        "title": "功能同构 ≠ 主观意识",
                        "accent": C_CLAY,
                        "bg": C_CLAY_L,
                        "icon": "shield",
                        "lines": [
                            "复现三网耦合、变构稳态与传出副本控制环",
                            "不宣称硅基程序拥有主观感受质 (Qualia)",
                            "门禁保证有锚点可证伪，不替代人类业务终审",
                        ],
                    },
                ],
                footer_banner="假设变化时结论随之调整：先守 0-Token 躯体稳态，再按算力与信噪比逐级授权慢思考",
            ),
            "script": (
                "按第一性原理做工程，最忌讳神话概念。我们必须把边界划清楚：RFC 42 复现的是人脑三网耦合、变构稳态和传出副本这三条可观测、可证伪的控制论结构，绝不吹嘘程序产生了人类的主观感受质。\n"
                "对 90% 的日常环境，保持默认的 morning_epiphany 就是最优解；有闲置本地显卡再开 local_subconscious；只有多脑高频碰撞的重度工程库才需要按预算开启 active_monologue，而且随时有自动降级替你兜底。"
            ),
        },
        {
            "eyebrow": "11 · 收官与复现",
            "title": "三条命令，亲手验证三网耦合与双环逆熵",
            "lead": "一套懂得<b>何时静默、何时变构、如何带据思考、怎样无损解绑</b>的生命态具身中枢。",
            "svg": svg_closing(
                kicker=f"SERIES 07 FINALE · RFC 42 v3.0 · v{APP_VER}",
                headline="连续有记忆 · 推断可证伪 · 账本不掺水 · 全通道闭环",
                pillars=[
                    ("线程与假设观测", "agent-body body awaken status --json", "看连续线程、待验/证伪假设、诚实 ΔF 拆分"),
                    ("v3.0.0 驱动演练", "body awaken run --driver ollama_local --dry-run", "验证 <=1KiB 线程、卡片 tags 与 --prediction"),
                    ("第 8 幕沙盒剧场", "agent-body demo run scene-8", "实测 hypothesis_id、thread 与双模手术"),
                ],
                open_question="当 Agent 学会对噪音自动抬高阈值、对已愈悬案静默销账，它离你心中的理想搭档是不是更近了一步？",
                next_talk="深度文档：docs/idea_doc/06-* · docs/design_doc/42-* · docs/best_practices/10-*",
            ),
            "script": (
                "屏幕上的三条命令现在就可以直接复制复现：跑 status 看当前三网耦合状态、动态阈值和自由能轨迹；跑 dry-run 验证水合卡片与外置驱动契约；跑 demo run scene-8 在隔离内存沙盒里亲眼见证重复冲突归档、正交记忆无损解绑和空想反刍隔离。\n"
                "用最克制的确定性微内核，托举最接近生命稳态的自动逆熵。谢谢大家！"
            ),
        },
    ]

    render_deck(
        doc_title="第 07 讲 · 意识觉醒与自动逆熵（RFC 42） — Agent Body",
        brand_label="SERIES 07 / 07 · 意识觉醒",
        foot_label=f"AGENT BODY · 第 07 讲：意识觉醒与自动逆熵 (RFC 42 v3.0 · v{APP_VER})",
        slides_data=slides,
        out_path=OUT / "07-consciousness-awakening-and-negentropy.html",
    )


if __name__ == "__main__":
    build_talk_07()
    print("✅ Built presentation/07-consciousness-awakening-and-negentropy.html")
