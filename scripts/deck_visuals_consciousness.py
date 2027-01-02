#!/usr/bin/env python3
"""Custom light-blueprint SVG visuals for Lecture 07 & Flagship slides:
   Consciousness Awakening & Autonomous Negentropy (RFC 42).
   Zero external deps, crisp typography, generous padding (zero overlap).
"""

from __future__ import annotations

from deck_visuals import (
    C_CARD,
    C_CLAY,
    C_CLAY_L,
    C_GOLD,
    C_GOLD_L,
    C_GREEN,
    C_GREEN_L,
    C_INK,
    C_INK2,
    C_LINE,
    C_MUTE,
    C_PAPER,
    C_PAPER2,
    C_TEAL,
    C_TEAL_2,
    C_TEAL_D,
    C_TEAL_L,
    C_WHITE,
    _arrow_defs,
    esc,
)


def vis_brain_dmn_vs_agent_body() -> str:
    """Compare Human Brain DMN & Free Energy vs Agent Body 0-Token substrate + awaken_driver.v1."""
    return f'''<svg viewBox="0 0 1472 600" width="100%" xmlns="http://www.w3.org/2000/svg">
  {_arrow_defs()}
  <rect x="0" y="0" width="1472" height="600" rx="18" fill="{C_PAPER2}"/>

  <!-- Left panel: Human Brain Neuroscience -->
  <rect x="34" y="34" width="668" height="532" rx="16" fill="{C_WHITE}" stroke="{C_LINE}" stroke-width="1.6"/>
  <rect x="34" y="34" width="668" height="54" rx="16" fill="{C_TEAL_L}"/>
  <rect x="34" y="70" width="668" height="18" fill="{C_TEAL_L}"/>
  <text x="64" y="69" font-family="var(--f-m)" font-size="14" fill="{C_TEAL_D}" font-weight="700" letter-spacing="1.2">HUMAN BRAIN · 默认模式网络 (DMN)</text>

  <rect x="64" y="116" width="608" height="92" rx="12" fill="{C_PAPER}" stroke="{C_TEAL_2}" stroke-width="1.4"/>
  <text x="86" y="148" font-family="var(--f-r)" font-size="18" fill="{C_INK}" font-weight="700">1. 暗能量静息代谢（Raichle 2001 / 2006）</text>
  <text x="86" y="176" font-family="var(--f-s)" font-size="14" fill="{C_INK2}">占体重 2% 耗能 20%；外源任务增量 &lt; 5%，内源预测校准占主导</text>
  <text x="86" y="196" font-family="var(--f-m)" font-size="11.5" fill="{C_MUTE}">DOI: 10.1073/pnas.98.2.676 · 10.1126/science.1134405</text>

  <line x1="368" y1="208" x2="368" y2="238" stroke="{C_TEAL}" stroke-width="2.4" marker-end="url(#arr-teal)"/>

  <rect x="64" y="242" width="608" height="92" rx="12" fill="{C_PAPER}" stroke="{C_GOLD}" stroke-width="1.4"/>
  <text x="86" y="274" font-family="var(--f-r)" font-size="18" fill="{C_INK}" font-weight="700">2. 自由能预测误差（Friston 2010）</text>
  <text x="86" y="302" font-family="var(--f-s)" font-size="14" fill="{C_INK2}">“喃喃自语”不是定时闹钟，而是预期模型与现实冲突越阈值的点火</text>
  <text x="86" y="322" font-family="var(--f-m)" font-size="11.5" fill="{C_MUTE}">DOI: 10.1038/nrn2787 · Minimize Surprise / Free Energy F(t)</text>

  <line x1="368" y1="334" x2="368" y2="364" stroke="{C_TEAL}" stroke-width="2.4" marker-end="url(#arr-teal)"/>

  <rect x="64" y="368" width="608" height="92" rx="12" fill="{C_PAPER}" stroke="{C_GREEN}" stroke-width="1.4"/>
  <text x="86" y="400" font-family="var(--f-r)" font-size="18" fill="{C_INK}" font-weight="700">3. 传出副本核验（Corollary Discharge）</text>
  <text x="86" y="428" font-family="var(--f-s)" font-size="14" fill="{C_INK2}">大脑用感觉回传验证“我刚才想的”是否属实，避免把幻听当事实</text>
  <text x="86" y="448" font-family="var(--f-m)" font-size="11.5" fill="{C_MUTE}">区分有效顿悟（误差收敛）与病理反刍（空转焦虑）</text>

  <rect x="64" y="484" width="608" height="58" rx="10" fill="{C_TEAL_D}"/>
  <text x="368" y="519" font-family="var(--f-s)" font-size="15" fill="{C_PAPER}" font-weight="700" text-anchor="middle">核心启示：内省声音 = 躯体失调信号 × 阈值点火 × 现实证伪</text>

  <!-- Center bridge -->
  <line x1="704" y1="300" x2="764" y2="300" stroke="{C_CLAY}" stroke-width="4" marker-end="url(#arr-clay)"/>
  <text x="734" y="284" font-family="var(--f-m)" font-size="12" fill="{C_CLAY}" font-weight="700" text-anchor="middle">同构</text>

  <!-- Right panel: Agent Body RFC 42 -->
  <rect x="770" y="34" width="668" height="532" rx="16" fill="{C_WHITE}" stroke="{C_LINE}" stroke-width="1.6"/>
  <rect x="770" y="34" width="668" height="54" rx="16" fill="{C_CLAY_L}"/>
  <rect x="770" y="70" width="668" height="18" fill="{C_CLAY_L}"/>
  <text x="800" y="69" font-family="var(--f-m)" font-size="14" fill="{C_CLAY}" font-weight="700" letter-spacing="1.2">AGENT BODY · 第七涌现中枢 (RFC 42)</text>

  <rect x="800" y="116" width="608" height="92" rx="12" fill="{C_GREEN_L}" stroke="{C_GREEN}" stroke-width="1.5"/>
  <text x="822" y="148" font-family="var(--f-r)" font-size="18" fill="{C_INK}" font-weight="700">1. Core 躯体潜意识（0-Token · 零新表）</text>
  <text x="822" y="176" font-family="var(--f-s)" font-size="14" fill="{C_INK2}">复用 kernel_event_log(stream=body_consciousness) · 零内置 LLM SDK</text>
  <text x="822" y="196" font-family="var(--f-m)" font-size="11.5" fill="{C_GREEN}">F(t) = 失调张力 + 复盘摩擦 + 跨域涌现 - 反刍冷却惩罚</text>

  <line x1="1104" y1="208" x2="1104" y2="238" stroke="{C_CLAY}" stroke-width="2.4" marker-end="url(#arr-clay)"/>

  <rect x="800" y="242" width="608" height="92" rx="12" fill="{C_GOLD_L}" stroke="{C_GOLD}" stroke-width="1.5"/>
  <text x="822" y="274" font-family="var(--f-r)" font-size="18" fill="{C_INK}" font-weight="700">2. 外置可拔插脑唤醒驱动（awaken_driver.v1）</text>
  <text x="822" y="302" font-family="var(--f-s)" font-size="14" fill="{C_INK2}">JSON-over-stdio + SHA-256 恒定时间钉扎 · 最小 env 隔离 · 超时强杀</text>
  <text x="822" y="322" font-family="var(--f-m)" font-size="11.5" fill="{C_INK2}">ollama_local  |  hermes_cli  |  claude_headless</text>

  <line x1="1104" y1="334" x2="1104" y2="364" stroke="{C_CLAY}" stroke-width="2.4" marker-end="url(#arr-clay)"/>

  <rect x="800" y="368" width="608" height="92" rx="12" fill="{C_TEAL_L}" stroke="{C_TEAL}" stroke-width="1.5"/>
  <text x="822" y="400" font-family="var(--f-r)" font-size="18" fill="{C_INK}" font-weight="700">3. 传出副本反反刍门禁（ΔF &lt; 0 才准入库）</text>
  <text x="822" y="428" font-family="var(--f-s)" font-size="14" fill="{C_INK2}">锚点验真 + 防注入脱敏 + 冲突收敛；无证据则隔离并冷却 72 小时</text>
  <text x="822" y="448" font-family="var(--f-m)" font-size="11.5" fill="{C_TEAL_D}">settled_negentropy 💎  vs  quarantined_rumination 🚫</text>

  <rect x="800" y="484" width="608" height="58" rx="10" fill="{C_CLAY}"/>
  <text x="1104" y="519" font-family="var(--f-s)" font-size="15" fill="{C_WHITE}" font-weight="700" text-anchor="middle">工程结论：默认 morning_epiphany = 0 后台 Token + &lt;=280B 顺路夹带</text>
</svg>'''


def vis_free_energy_ignition_and_modes() -> str:
    """Plot F(t) ignition curve vs threshold Theta alongside the 4 thermodynamic modes."""
    return f'''<svg viewBox="0 0 1472 600" width="100%" xmlns="http://www.w3.org/2000/svg">
  {_arrow_defs()}
  <rect x="0" y="0" width="1472" height="600" rx="18" fill="{C_PAPER2}"/>

  <!-- Top: Free Energy Curve -->
  <rect x="34" y="30" width="1404" height="278" rx="16" fill="{C_WHITE}" stroke="{C_LINE}" stroke-width="1.6"/>
  <text x="64" y="64" font-family="var(--f-m)" font-size="13.5" fill="{C_TEAL_D}" font-weight="700" letter-spacing="1.2">FREE-ENERGY IGNITION CURVE · 自由能 F(t) 越过阈值 θ = 72 才点火</text>

  <!-- Axes -->
  <line x1="90" y1="254" x2="1380" y2="254" stroke="{C_LINE}" stroke-width="2"/>
  <line x1="90" y1="88" x2="90" y2="254" stroke="{C_LINE}" stroke-width="2"/>
  <text x="72" y="102" font-family="var(--f-m)" font-size="11" fill="{C_MUTE}" text-anchor="end">100</text>
  <text x="72" y="140" font-family="var(--f-m)" font-size="11" fill="{C_CLAY}" font-weight="700" text-anchor="end">72</text>
  <text x="72" y="256" font-family="var(--f-m)" font-size="11" fill="{C_MUTE}" text-anchor="end">0</text>

  <!-- Threshold line -->
  <line x1="90" y1="136" x2="1380" y2="136" stroke="{C_CLAY}" stroke-width="2.2" stroke-dasharray="10 7"/>
  <text x="1370" y="126" font-family="var(--f-m)" font-size="12" fill="{C_CLAY}" font-weight="700" text-anchor="end">点火阈值 θ = 72.0</text>

  <!-- Curve -->
  <path d="M 100 226 C 220 222, 320 206, 440 212 C 560 218, 630 162, 710 108 C 770 68, 840 112, 910 158 C 980 202, 1080 216, 1210 228 L 1360 232"
        fill="none" stroke="{C_TEAL}" stroke-width="4.2" stroke-linecap="round"/>

  <!-- Resting region -->
  <circle cx="290" cy="212" r="7" fill="{C_GREEN}"/>
  <text x="290" y="242" font-family="var(--f-s)" font-size="13" fill="{C_GREEN}" font-weight="700" text-anchor="middle">静息潜伏 · 0 Token</text>

  <!-- Ignition peak -->
  <circle cx="718" cy="103" r="9" fill="{C_CLAY}"/>
  <rect x="738" y="76" width="236" height="44" rx="8" fill="{C_CLAY_L}" stroke="{C_CLAY}" stroke-width="1.4"/>
  <text x="856" y="96" font-family="var(--f-m)" font-size="12" fill="{C_CLAY}" font-weight="700" text-anchor="middle">GLOBAL IGNITION</text>
  <text x="856" y="112" font-family="var(--f-s)" font-size="11.5" fill="{C_INK}">暂存 &lt;=280B 晨间顿悟脉冲</text>

  <!-- Negentropy drop -->
  <circle cx="1140" cy="222" r="7" fill="{C_TEAL_D}"/>
  <text x="1140" y="244" font-family="var(--f-s)" font-size="13" fill="{C_TEAL_D}" font-weight="700" text-anchor="middle">冲突收敛 · ΔF &lt; 0 回落</text>

  <!-- Bottom: 4 Operating Modes -->
  <text x="40" y="346" font-family="var(--f-m)" font-size="13.5" fill="{C_TEAL_D}" font-weight="700" letter-spacing="1.2">FOUR THERMODYNAMIC MODES · 四档热力学预算（超额自动降级回默认档）</text>

  <!-- Mode 1 -->
  <rect x="34" y="366" width="330" height="202" rx="14" fill="{C_WHITE}" stroke="{C_LINE}" stroke-width="1.5"/>
  <rect x="34" y="366" width="330" height="8" rx="4" fill="{C_GREEN}"/>
  <text x="58" y="406" font-family="var(--f-m)" font-size="14" fill="{C_GREEN}" font-weight="700">MODE 1 · somatic_only</text>
  <text x="58" y="438" font-family="var(--f-r)" font-size="19" fill="{C_INK}" font-weight="700">纯躯体潜意识</text>
  <text x="58" y="472" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">只跑 0-Token 自由能采样</text>
  <text x="58" y="496" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">与 Tier-0 确定性抗熵增修复</text>
  <rect x="58" y="518" width="150" height="30" rx="8" fill="{C_GREEN_L}"/>
  <text x="133" y="538" font-family="var(--f-m)" font-size="12" fill="{C_GREEN}" font-weight="700" text-anchor="middle">0 tok / day</text>

  <!-- Mode 2 (Default highlighted) -->
  <rect x="392" y="366" width="330" height="202" rx="14" fill="{C_TEAL_L}" stroke="{C_TEAL}" stroke-width="2.4"/>
  <rect x="392" y="366" width="330" height="8" rx="4" fill="{C_TEAL}"/>
  <text x="416" y="406" font-family="var(--f-m)" font-size="14" fill="{C_TEAL_D}" font-weight="700">MODE 2 · morning_epiphany ★</text>
  <text x="416" y="438" font-family="var(--f-r)" font-size="19" fill="{C_INK}" font-weight="700">晨间顿悟（默认推荐）</text>
  <text x="416" y="472" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">后台 0 次 LLM 调用；仅越阈值</text>
  <text x="416" y="496" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">时向次日 body_brief 夹带一句</text>
  <rect x="416" y="518" width="214" height="30" rx="8" fill="{C_TEAL_D}"/>
  <text x="523" y="538" font-family="var(--f-m)" font-size="12" fill="{C_PAPER}" font-weight="700" text-anchor="middle">0 后台 tok · &lt;= 280 B</text>

  <!-- Mode 3 -->
  <rect x="750" y="366" width="330" height="202" rx="14" fill="{C_WHITE}" stroke="{C_LINE}" stroke-width="1.5"/>
  <rect x="750" y="366" width="330" height="8" rx="4" fill="{C_GOLD}"/>
  <text x="774" y="406" font-family="var(--f-m)" font-size="14" fill="{C_GOLD}" font-weight="700">MODE 3 · local_subconscious</text>
  <text x="774" y="438" font-family="var(--f-r)" font-size="19" fill="{C_INK}" font-weight="700">本地小模型潜意识</text>
  <text x="774" y="472" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">外挂 ollama_local 等本地驱动</text>
  <text x="774" y="496" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">零云端账单，数据不出宿主机</text>
  <rect x="774" y="518" width="178" height="30" rx="8" fill="{C_GOLD_L}"/>
  <text x="863" y="538" font-family="var(--f-m)" font-size="12" fill="{C_INK}" font-weight="700" text-anchor="middle">$0 云费 · 本地算力</text>

  <!-- Mode 4 -->
  <rect x="1108" y="366" width="330" height="202" rx="14" fill="{C_WHITE}" stroke="{C_LINE}" stroke-width="1.5"/>
  <rect x="1108" y="366" width="330" height="8" rx="4" fill="{C_CLAY}"/>
  <text x="1132" y="406" font-family="var(--f-m)" font-size="14" fill="{C_CLAY}" font-weight="700">MODE 4 · active_monologue</text>
  <text x="1132" y="438" font-family="var(--f-r)" font-size="19" fill="{C_INK}" font-weight="700">预算封顶主动独白</text>
  <text x="1132" y="472" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">调用 hermes_cli / claude_headless</text>
  <text x="1132" y="496" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">耗尽或连反刍 2 次自动降级</text>
  <rect x="1132" y="518" width="224" height="30" rx="8" fill="{C_CLAY_L}"/>
  <text x="1244" y="538" font-family="var(--f-m)" font-size="12" fill="{C_CLAY}" font-weight="700" text-anchor="middle">&lt;= 16k tok/日 · 4k/次</text>
</svg>'''


def vis_corollary_discharge_anti_rumination() -> str:
    """Visualize the Corollary Discharge verification gate: Negentropy Crystal vs 72h Rumination Quarantine."""
    return f'''<svg viewBox="0 0 1472 600" width="100%" xmlns="http://www.w3.org/2000/svg">
  {_arrow_defs()}
  <rect x="0" y="0" width="1472" height="600" rx="18" fill="{C_PAPER2}"/>

  <!-- Input node -->
  <rect x="38" y="216" width="286" height="168" rx="16" fill="{C_WHITE}" stroke="{C_TEAL}" stroke-width="2"/>
  <text x="181" y="262" font-family="var(--f-m)" font-size="13" fill="{C_TEAL_D}" font-weight="700" text-anchor="middle">INPUT · 候选独白</text>
  <text x="181" y="300" font-family="var(--f-r)" font-size="21" fill="{C_INK}" font-weight="700" text-anchor="middle">外置大脑输出</text>
  <text x="181" y="332" font-family="var(--f-s)" font-size="13" fill="{C_INK2}" text-anchor="middle">monologue_summary</text>
  <text x="181" y="356" font-family="var(--f-s)" font-size="13" fill="{C_INK2}" text-anchor="middle">evidence_refs + conflicts</text>

  <line x1="324" y1="300" x2="394" y2="300" stroke="{C_TEAL}" stroke-width="3.2" marker-end="url(#arr-teal)"/>

  <!-- 3-gate verifier -->
  <rect x="398" y="108" width="406" height="384" rx="18" fill="{C_WHITE}" stroke="{C_INK}" stroke-width="2"/>
  <rect x="398" y="108" width="406" height="52" rx="18" fill="{C_TEAL_D}"/>
  <rect x="398" y="142" width="406" height="18" fill="{C_TEAL_D}"/>
  <text x="601" y="141" font-family="var(--f-m)" font-size="13.5" fill="{C_PAPER}" font-weight="700" text-anchor="middle">COROLLARY DISCHARGE VERIFIER</text>

  <rect x="426" y="182" width="350" height="78" rx="12" fill="{C_PAPER}" stroke="{C_LINE}" stroke-width="1.4"/>
  <text x="448" y="212" font-family="var(--f-r)" font-size="16.5" fill="{C_INK}" font-weight="700">① 隐私脱敏与防提示注入门禁</text>
  <text x="448" y="240" font-family="var(--f-s)" font-size="13" fill="{C_INK2}">SecretRedactor + PromptInjectionScanner</text>

  <rect x="426" y="280" width="350" height="78" rx="12" fill="{C_PAPER}" stroke="{C_LINE}" stroke-width="1.4"/>
  <text x="448" y="310" font-family="var(--f-r)" font-size="16.5" fill="{C_INK}" font-weight="700">② 宿主实证锚点核验</text>
  <text x="448" y="338" font-family="var(--f-s)" font-size="13" fill="{C_INK2}">逐条回查 mem:&lt;id&gt; 真实存在且未伪造</text>

  <rect x="426" y="378" width="350" height="78" rx="12" fill="{C_PAPER}" stroke="{C_LINE}" stroke-width="1.4"/>
  <text x="448" y="408" font-family="var(--f-r)" font-size="16.5" fill="{C_INK}" font-weight="700">③ 逆熵判定 (ΔF &lt; 0)</text>
  <text x="448" y="436" font-family="var(--f-s)" font-size="13" fill="{C_INK2}">关闭冲突副本或显著压降自由能残差</text>

  <!-- Pass branch -->
  <path d="M 804 220 C 860 220, 868 158, 926 158" fill="none" stroke="{C_GREEN}" stroke-width="3.2" marker-end="url(#arr-green)"/>
  <text x="866" y="148" font-family="var(--f-m)" font-size="12" fill="{C_GREEN}" font-weight="700" text-anchor="middle">PASS</text>

  <rect x="932" y="64" width="502" height="206" rx="16" fill="{C_GREEN_L}" stroke="{C_GREEN}" stroke-width="2"/>
  <text x="962" y="106" font-family="var(--f-m)" font-size="13.5" fill="{C_GREEN}" font-weight="700">SETTLED NEGENTROPY · 真逆熵结晶</text>
  <text x="962" y="144" font-family="var(--f-r)" font-size="22" fill="{C_INK}" font-weight="700">归档冲突 + 写入 [consciousness:crystal]</text>
  <text x="962" y="182" font-family="var(--f-s)" font-size="14" fill="{C_INK2}">• 记录 ΔF &lt; 0 实证收据至 body_consciousness 流</text>
  <text x="962" y="210" font-family="var(--f-s)" font-size="14" fill="{C_INK2}">• 更新 Prometheus 指标 crystals_settled_total++</text>
  <text x="962" y="238" font-family="var(--f-s)" font-size="14" fill="{C_INK2}">• 仅此路径允许改变长期记忆与降低自由能</text>

  <!-- Fail branch -->
  <path d="M 804 380 C 860 380, 868 432, 926 432" fill="none" stroke="{C_CLAY}" stroke-width="3.2" marker-end="url(#arr-clay)"/>
  <text x="866" y="458" font-family="var(--f-m)" font-size="12" fill="{C_CLAY}" font-weight="700" text-anchor="middle">REJECT</text>

  <rect x="932" y="330" width="502" height="206" rx="16" fill="{C_CLAY_L}" stroke="{C_CLAY}" stroke-width="2"/>
  <text x="962" y="372" font-family="var(--f-m)" font-size="13.5" fill="{C_CLAY}" font-weight="700">QUARANTINED RUMINATION · 反刍隔离</text>
  <text x="962" y="410" font-family="var(--f-r)" font-size="22" fill="{C_INK}" font-weight="700">零记忆污染 + 72 小时指纹冷却</text>
  <text x="962" y="448" font-family="var(--f-s)" font-size="14" fill="{C_INK2}">• 拒绝写入长期记忆，防止鸡汤/幻觉自循环</text>
  <text x="962" y="476" font-family="var(--f-s)" font-size="14" fill="{C_INK2}">• 相同指纹 72h 内施加强阻尼惩罚防复发</text>
  <text x="962" y="504" font-family="var(--f-s)" font-size="14" fill="{C_INK2}">• 连续 2 次反刍自动降级回 morning_epiphany</text>
</svg>'''
