#!/usr/bin/env python3
"""Custom light-blueprint SVG visuals for Lecture 07 & Flagship slides:
   Consciousness Awakening & Autonomous Negentropy (RFC 42 v3.0).
   Includes interactive 4-step animated Triple-Network & Dual-Loop Negentropy diagram.
   Zero external deps, crisp typography, generous padding (zero overlap).
"""

from __future__ import annotations

from deck_visuals import (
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
    """Compare 4 peer-reviewed Brain/Mind mechanisms vs Agent Body RFC 42 v3.0 architecture."""
    uid = "dmn_iso"
    return f'''<svg class="fig" viewBox="0 0 1472 640" width="1472" height="640" xmlns="http://www.w3.org/2000/svg">
  {_arrow_defs(uid)}
  <rect x="0" y="0" width="1472" height="640" rx="18" fill="{C_PAPER2}"/>

  <!-- Left panel: Human Brain & Cognitive Neuroscience -->
  <rect x="28" y="24" width="674" height="592" rx="16" fill="{C_WHITE}" stroke="{C_LINE}" stroke-width="1.6" filter="url(#{uid}_sh)"/>
  <rect x="28" y="24" width="674" height="50" rx="16" fill="{C_TEAL_L}"/>
  <rect x="28" y="56" width="674" height="18" fill="{C_TEAL_L}"/>
  <text x="56" y="56" font-family="var(--f-m)" font-size="13.5" fill="{C_TEAL_D}" font-weight="700" letter-spacing="1.1">HUMAN BRAIN · 四大认知神经机制同构</text>

  <rect x="56" y="92" width="618" height="92" rx="12" fill="{C_PAPER}" stroke="{C_TEAL_2}" stroke-width="1.4"/>
  <text x="78" y="122" font-family="var(--f-r)" font-size="17.5" fill="{C_INK}" font-weight="700">1. DMN 静息暗能量 &amp; 全局工作空间（Raichle 2001 · Baars 1988）</text>
  <text x="78" y="148" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">脑耗能 20% 主做内源对账；点火广播（Dehaene 2011）把关键矛盾推入慢思考</text>
  <text x="78" y="170" font-family="var(--f-m)" font-size="11" fill="{C_MUTE}">DOI: 10.1073/pnas.98.2.676 · 10.1016/j.neuron.2011.03.018</text>

  <rect x="56" y="202" width="618" height="92" rx="12" fill="{C_PAPER}" stroke="{C_GOLD}" stroke-width="1.4"/>
  <text x="78" y="232" font-family="var(--f-r)" font-size="17.5" fill="{C_INK}" font-weight="700">2. 三网耦合与对话式内言（Menon 2011 · Alderson-Day 2015）</text>
  <text x="78" y="258" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">突显网 (SN) 切换 DMN→CEN，形成有前文锚定的连续多轮内部对话</text>
  <text x="78" y="280" font-family="var(--f-m)" font-size="11" fill="{C_MUTE}">DOI: 10.1016/j.tics.2011.08.003 · 10.1037/bul0000021</text>

  <rect x="56" y="312" width="618" height="92" rx="12" fill="{C_PAPER}" stroke="{C_CLAY}" stroke-width="1.4"/>
  <text x="78" y="342" font-family="var(--f-r)" font-size="17.5" fill="{C_INK}" font-weight="700">3. 预测处理与变构稳态（Clark 2013 · Friston 2010 · Sterling 2012）</text>
  <text x="78" y="368" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">每次推断必须产出可证伪预测；反刍脱敏抬阈，结晶与证实假设增敏降阈</text>
  <text x="78" y="390" font-family="var(--f-m)" font-size="11" fill="{C_MUTE}">DOI: 10.1017/S0140525X12000477 · 10.1038/nrn2787</text>

  <rect x="56" y="422" width="618" height="92" rx="12" fill="{C_PAPER}" stroke="{C_GREEN}" stroke-width="1.4"/>
  <text x="78" y="452" font-family="var(--f-r)" font-size="17.5" fill="{C_INK}" font-weight="700">4. 内感受预测与传出副本（Seth 2013 · Crapse 2008）</text>
  <text x="78" y="478" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">躯体误差平息即隐式释然；慢思考独白必经现实证伪与惊奇回流防反刍</text>
  <text x="78" y="500" font-family="var(--f-m)" font-size="11" fill="{C_MUTE}">DOI: 10.1016/j.tics.2013.09.007 · 10.1038/nrn2457</text>

  <rect x="56" y="534" width="618" height="58" rx="10" fill="{C_TEAL_D}"/>
  <text x="365" y="569" font-family="var(--f-s)" font-size="14.5" fill="{C_PAPER}" font-weight="700" text-anchor="middle">科学本质：内言 = 连续内观线程 × 可证伪主动推断 × 变构阈值 × 全通道逆熵</text>

  <!-- Center bridge -->
  <line x1="706" y1="320" x2="762" y2="320" stroke="{C_CLAY}" stroke-width="3.6" stroke-dasharray="7 4" class="flow-line" marker-end="url(#{uid}_c)"/>
  <text x="734" y="302" font-family="var(--f-m)" font-size="12" fill="{C_CLAY}" font-weight="700" text-anchor="middle">1:1 同构</text>

  <!-- Right panel: Agent Body RFC 42 v3.0 -->
  <rect x="770" y="24" width="674" height="592" rx="16" fill="{C_WHITE}" stroke="{C_LINE}" stroke-width="1.6" filter="url(#{uid}_sh)"/>
  <rect x="770" y="24" width="674" height="50" rx="16" fill="{C_CLAY_L}"/>
  <rect x="770" y="56" width="674" height="18" fill="{C_CLAY_L}"/>
  <text x="798" y="56" font-family="var(--f-m)" font-size="13.5" fill="{C_CLAY}" font-weight="700" letter-spacing="1.1">AGENT BODY · 第七涌现中枢 (RFC 42 v3.0)</text>

  <rect x="798" y="92" width="618" height="92" rx="12" fill="{C_GREEN_L}" stroke="{C_GREEN}" stroke-width="1.5"/>
  <text x="820" y="122" font-family="var(--f-r)" font-size="17.5" fill="{C_INK}" font-weight="700">1. Core 躯体 DMN 基底（0-Token · 零新表 · 零内置 SDK）</text>
  <text x="820" y="148" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">复用 kernel_event_log · 诚实拆分 Tier-0 / 结晶 ΔF 账本 · 滤除睡眠噪音</text>
  <text x="820" y="170" font-family="var(--f-m)" font-size="11" fill="{C_GREEN}">默认 auto_dispatch_in_daemon=false · 顺路夹带 &lt;=280B 可执行 impulse_id</text>

  <rect x="798" y="202" width="618" height="92" rx="12" fill="{C_GOLD_L}" stroke="{C_GOLD}" stroke-width="1.5"/>
  <text x="820" y="232" font-family="var(--f-r)" font-size="17.5" fill="{C_INK}" font-weight="700">2. 连续内观线程（&lt;=1KiB）× 脱敏水合卡片（&lt;=4KiB）</text>
  <text x="820" y="258" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">IntrospectionThread 携带前序结晶与待验假设，驱动不再“每次失忆”</text>
  <text x="820" y="280" font-family="var(--f-m)" font-size="11" fill="{C_INK2}">awaken_driver.v1 (v3.0.0) · SHA-256 钉扎 · ollama / hermes / claude</text>

  <rect x="798" y="312" width="618" height="92" rx="12" fill="{C_CLAY_L}" stroke="{C_CLAY}" stroke-width="1.5"/>
  <text x="820" y="342" font-family="var(--f-r)" font-size="17.5" fill="{C_INK}" font-weight="700">3. 可证伪假设（4 谓词）× 变构阈值 θ_eff(t) ∈ [66, 84]</text>
  <text x="820" y="368" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">证伪产生 +18.0 惊奇抬升 F(t) 并挂 hyp:&lt;id&gt;；反刍 +4/次(≤+12)，支持≥2 -3/-6</text>
  <text x="820" y="390" font-family="var(--f-m)" font-size="11" fill="{C_CLAY}">zero_conflicts · free_energy_below · no_friction_recurrence · hypothesis_resolved</text>

  <rect x="798" y="422" width="618" height="92" rx="12" fill="{C_TEAL_L}" stroke="{C_TEAL}" stroke-width="1.5"/>
  <text x="820" y="452" font-family="var(--f-r)" font-size="17.5" fill="{C_INK}" font-weight="700">4. 全通道逆熵闭环：conflict / coexist / retro / gap / hyp</text>
  <text x="820" y="478" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">内感受 0-tok 销账 + 重复归档清孤儿 + 正交 coexist 无损解绑 + 摩擦防复发</text>
  <text x="820" y="500" font-family="var(--f-m)" font-size="11" fill="{C_TEAL_D}">interoceptive_auto (0 tok)  |  settled_negentropy 💎  |  72h 隔离 🚫</text>

  <rect x="798" y="534" width="618" height="58" rx="10" fill="{C_CLAY}"/>
  <text x="1107" y="569" font-family="var(--f-s)" font-size="14.5" fill="{C_WHITE}" font-weight="700" text-anchor="middle">工程落地：连续有记忆 · 推断可证伪 · 账本不掺水 · 全通道闭环</text>
</svg>'''


def vis_triple_network_dual_loop_anim() -> str:
    """Interactive 4-step animated diagram: DMN -> SN & Allostasis -> Hydrated CEN -> Dual-Loop Settlement."""
    uid = "tn_anim"
    return f'''<svg class="fig anim" viewBox="0 0 1472 640" width="1472" height="640" xmlns="http://www.w3.org/2000/svg">
  {_arrow_defs(uid)}
  <rect x="0" y="0" width="1472" height="640" rx="18" fill="{C_PAPER2}"/>

  <!-- STEP 1: DMN 0-Token Somatic Sensing & Interoceptive Fast Loop -->
  <g data-step="1">
    <rect x="26" y="28" width="330" height="486" rx="18" fill="{C_WHITE}" stroke="{C_GREEN}" stroke-width="2.2" filter="url(#{uid}_sh)"/>
    <rect x="26" y="28" width="330" height="10" rx="5" fill="{C_GREEN}"/>
    <circle cx="324" cy="60" r="14" fill="{C_GREEN}"/>
    <text x="324" y="65" font-family="var(--f-m)" font-size="12" fill="{C_PAPER}" font-weight="700" text-anchor="middle">1</text>
    <text x="50" y="66" font-family="var(--f-m)" font-size="12" fill="{C_GREEN}" font-weight="700" letter-spacing="1.1">STEP 1 · DMN 躯体基底</text>
    <text x="50" y="102" font-family="var(--f-r)" font-size="21" fill="{C_INK}" font-weight="700">0-Token 自由能传感</text>

    <rect x="48" y="126" width="286" height="68" rx="10" fill="{C_PAPER}" stroke="{C_LINE}"/>
    <text x="64" y="152" font-family="var(--f-s)" font-size="13.5" fill="{C_INK}" font-weight="700">躯体失调张力 D(t) · 0..55</text>
    <text x="64" y="176" font-family="var(--f-m)" font-size="11.5" fill="{C_INK2}">记忆冲突 + 反熵缺陷 + 稳态扣分</text>

    <rect x="48" y="208" width="286" height="68" rx="10" fill="{C_PAPER}" stroke="{C_LINE}"/>
    <text x="64" y="234" font-family="var(--f-s)" font-size="13.5" fill="{C_INK}" font-weight="700">复盘摩擦 R(t) &amp; 涌现 E(t)</text>
    <text x="64" y="258" font-family="var(--f-m)" font-size="11.5" fill="{C_INK2}">工具失败轨迹 + 跨类主题交汇</text>

    <rect x="48" y="294" width="286" height="96" rx="12" fill="{C_GREEN_L}" stroke="{C_GREEN}" stroke-width="1.5"/>
    <text x="64" y="322" font-family="var(--f-s)" font-size="14" fill="{C_GREEN}" font-weight="700">⚡ 内感受快环（0 Token）</text>
    <text x="64" y="348" font-family="var(--f-s)" font-size="12.5" fill="{C_INK2}">悬案 F 回落 θ 下且 ΔF &gt;= 4.0</text>
    <text x="64" y="372" font-family="var(--f-m)" font-size="11.5" fill="{C_GREEN}">自动结清 interoceptive_auto</text>

    <rect x="48" y="410" width="286" height="80" rx="10" fill="{C_PAPER2}"/>
    <text x="191" y="442" font-family="var(--f-m)" font-size="12.5" fill="{C_INK}" font-weight="700" text-anchor="middle">Tier-0 自愈反射同步执行</text>
    <text x="191" y="468" font-family="var(--f-s)" font-size="12.5" fill="{C_INK2}" text-anchor="middle">坏链与孤儿引用当场零成本收敛</text>
  </g>

  <!-- STEP 2: Salience Network Triage & Allostatic Threshold -->
  <g data-step="2">
    <line x1="358" y1="268" x2="388" y2="268" stroke="{C_GOLD}" stroke-width="3.4" stroke-dasharray="6 4" class="flow-line" marker-end="url(#{uid}_o)"/>
    <rect x="392" y="28" width="330" height="486" rx="18" fill="{C_WHITE}" stroke="{C_GOLD}" stroke-width="2.2" filter="url(#{uid}_sh)"/>
    <rect x="392" y="28" width="330" height="10" rx="5" fill="{C_GOLD}"/>
    <circle cx="690" cy="60" r="14" fill="{C_GOLD}"/>
    <text x="690" y="65" font-family="var(--f-m)" font-size="12" fill="{C_PAPER}" font-weight="700" text-anchor="middle">2</text>
    <text x="416" y="66" font-family="var(--f-m)" font-size="12" fill="{C_GOLD}" font-weight="700" letter-spacing="1.1">STEP 2 · SN 突显切换</text>
    <text x="416" y="102" font-family="var(--f-r)" font-size="21" fill="{C_INK}" font-weight="700">五通道分诊 &amp; 变构阈值</text>

    <rect x="414" y="126" width="286" height="114" rx="12" fill="{C_GOLD_L}" stroke="{C_GOLD}" stroke-width="1.5"/>
    <text x="430" y="154" font-family="var(--f-s)" font-size="14" fill="{C_INK}" font-weight="700">变构阈值 θ_eff(t) = θ_0 + Δθ</text>
    <text x="430" y="180" font-family="var(--f-m)" font-size="12" fill="{C_CLAY}">• 反刍脱敏: +4.0 / 次 (≤+12)</text>
    <text x="430" y="204" font-family="var(--f-m)" font-size="12" fill="{C_GREEN}">• 结晶+证实≥2: -3 / -6 (下限-6)</text>
    <text x="430" y="226" font-family="var(--f-s)" font-size="11.5" fill="{C_INK2}">证伪假设 +18.0 惊奇直抬 F(t)</text>

    <rect x="414" y="256" width="286" height="148" rx="10" fill="{C_PAPER}" stroke="{C_LINE}"/>
    <text x="430" y="284" font-family="var(--f-s)" font-size="13.5" fill="{C_INK}" font-weight="700">主导突显通道分诊</text>
    <text x="430" y="310" font-family="var(--f-m)" font-size="11.5" fill="{C_TEAL_D}">1. somatic_repair (躯体缺陷)</text>
    <text x="430" y="334" font-family="var(--f-m)" font-size="11.5" fill="{C_CLAY}">2. conflict_reconciliation</text>
    <text x="430" y="358" font-family="var(--f-m)" font-size="11.5" fill="{C_GOLD}">3. friction_retrospective</text>
    <text x="430" y="382" font-family="var(--f-m)" font-size="11.5" fill="{C_GREEN}">4. episodic_synthesis (涌现)</text>

    <rect x="414" y="420" width="286" height="70" rx="10" fill="{C_TEAL_L}"/>
    <text x="557" y="448" font-family="var(--f-s)" font-size="13" fill="{C_TEAL_D}" font-weight="700" text-anchor="middle">morning_epiphany 默认档</text>
    <text x="557" y="472" font-family="var(--f-m)" font-size="11.5" fill="{C_INK2}" text-anchor="middle">&lt;=280B 脉冲搭便车进下次 brief</text>
  </g>

  <!-- STEP 3: <=4KiB Context Cards Hydration & External CEN Driver -->
  <g data-step="3">
    <line x1="724" y1="268" x2="754" y2="268" stroke="{C_TEAL}" stroke-width="3.4" stroke-dasharray="6 4" class="flow-line" marker-end="url(#{uid}_t)"/>
    <rect x="758" y="28" width="330" height="486" rx="18" fill="{C_WHITE}" stroke="{C_TEAL}" stroke-width="2.2" filter="url(#{uid}_sh)"/>
    <rect x="758" y="28" width="330" height="10" rx="5" fill="{C_TEAL}"/>
    <circle cx="1056" cy="60" r="14" fill="{C_TEAL}"/>
    <text x="1056" y="65" font-family="var(--f-m)" font-size="12" fill="{C_PAPER}" font-weight="700" text-anchor="middle">3</text>
    <text x="782" y="66" font-family="var(--f-m)" font-size="12" fill="{C_TEAL_D}" font-weight="700" letter-spacing="1.1">STEP 3 · 水合与外置 CEN</text>
    <text x="782" y="102" font-family="var(--f-r)" font-size="21" fill="{C_INK}" font-weight="700">&lt;=4KiB 卡片 &amp; 钉扎驱动</text>

    <rect x="780" y="126" width="286" height="132" rx="12" fill="{C_TEAL_L}" stroke="{C_TEAL}" stroke-width="1.5"/>
    <text x="796" y="154" font-family="var(--f-s)" font-size="14" fill="{C_TEAL_D}" font-weight="700">卡片 &lt;=4KiB + 连续线程 &lt;=1KiB</text>
    <text x="796" y="180" font-family="var(--f-s)" font-size="12.5" fill="{C_INK2}">• IntrospectionThread 接续前文</text>
    <text x="796" y="204" font-family="var(--f-s)" font-size="12.5" fill="{C_INK2}">• SecretRedactor 强脱敏 + tags</text>
    <text x="796" y="228" font-family="var(--f-s)" font-size="12.5" fill="{C_INK2}">• 附待验/已证伪 hyp:&lt;id&gt; 锚点</text>

    <rect x="780" y="274" width="286" height="130" rx="10" fill="{C_PAPER}" stroke="{C_LINE}"/>
    <text x="796" y="302" font-family="var(--f-s)" font-size="13.5" fill="{C_INK}" font-weight="700">awaken_driver.v1 (v3.0.0)</text>
    <text x="796" y="328" font-family="var(--f-m)" font-size="11.5" fill="{C_CLAY}">• 恒定时间 SHA-256 入口验签</text>
    <text x="796" y="352" font-family="var(--f-m)" font-size="11.5" fill="{C_INK2}">• 默认 auto_dispatch_in_daemon=false</text>
    <text x="796" y="376" font-family="var(--f-m)" font-size="11.5" fill="{C_INK2}">• 必吐 --prediction 可证伪谓词</text>

    <rect x="780" y="420" width="286" height="70" rx="10" fill="{C_PAPER2}"/>
    <text x="923" y="448" font-family="var(--f-s)" font-size="13" fill="{C_INK}" font-weight="700" text-anchor="middle">热力学预算硬护栏</text>
    <text x="923" y="472" font-family="var(--f-m)" font-size="11.5" fill="{C_INK2}" text-anchor="middle">&lt;=16k tok/日 · 超支自动降级</text>
  </g>

  <!-- STEP 4: Corollary Discharge & Orthogonal Coexist / Peer Scrub -->
  <g data-step="4">
    <line x1="1090" y1="268" x2="1120" y2="268" stroke="{C_CLAY}" stroke-width="3.4" stroke-dasharray="6 4" class="flow-line" marker-end="url(#{uid}_c)"/>
    <rect x="1124" y="28" width="322" height="486" rx="18" fill="{C_WHITE}" stroke="{C_CLAY}" stroke-width="2.2" filter="url(#{uid}_sh)"/>
    <rect x="1124" y="28" width="322" height="10" rx="5" fill="{C_CLAY}"/>
    <circle cx="1414" cy="60" r="14" fill="{C_CLAY}"/>
    <text x="1414" y="65" font-family="var(--f-m)" font-size="12" fill="{C_PAPER}" font-weight="700" text-anchor="middle">4</text>
    <text x="1148" y="66" font-family="var(--f-m)" font-size="12" fill="{C_CLAY}" font-weight="700" letter-spacing="1.1">STEP 4 · 传出副本结案</text>
    <text x="1148" y="102" font-family="var(--f-r)" font-size="21" fill="{C_INK}" font-weight="700">双模消冲突 &amp; 反刍隔离</text>

    <rect x="1146" y="126" width="278" height="112" rx="12" fill="{C_GREEN_L}" stroke="{C_GREEN}" stroke-width="1.5"/>
    <text x="1162" y="154" font-family="var(--f-s)" font-size="13.5" fill="{C_GREEN}" font-weight="700">✓ 路径 A: 同键重复归档</text>
    <text x="1162" y="180" font-family="var(--f-m)" font-size="11.5" fill="{C_INK2}">conflict:&lt;key&gt; 归档过期副本</text>
    <text x="1162" y="204" font-family="var(--f-s)" font-size="12" fill="{C_INK2}">同步清扫存活记忆孤儿引用</text>
    <text x="1162" y="226" font-family="var(--f-m)" font-size="11" fill="{C_GREEN}">写入 [consciousness:crystal]</text>

    <rect x="1146" y="254" width="278" height="108" rx="12" fill="{C_TEAL_L}" stroke="{C_TEAL}" stroke-width="1.5"/>
    <text x="1162" y="282" font-family="var(--f-s)" font-size="13.5" fill="{C_TEAL_D}" font-weight="700">✓ 路径 B: 正交决策无损解绑</text>
    <text x="1162" y="308" font-family="var(--f-m)" font-size="11.5" fill="{C_INK2}">coexist:&lt;id_a&gt;:&lt;id_b&gt;</text>
    <text x="1162" y="332" font-family="var(--f-s)" font-size="12" fill="{C_INK2}">摘除误报互锁 · 双记忆保持活跃</text>
    <text x="1162" y="352" font-family="var(--f-m)" font-size="11" fill="{C_TEAL_D}">零误删独立架构记忆</text>

    <rect x="1146" y="378" width="278" height="112" rx="12" fill="{C_CLAY_L}" stroke="{C_CLAY}" stroke-width="1.5"/>
    <text x="1162" y="406" font-family="var(--f-s)" font-size="13.5" fill="{C_CLAY}" font-weight="700">✗ 拒绝: 伪造锚点 / 无效鸡汤</text>
    <text x="1162" y="432" font-family="var(--f-m)" font-size="11.5" fill="{C_CLAY}">quarantined_rumination</text>
    <text x="1162" y="456" font-family="var(--f-s)" font-size="12" fill="{C_INK2}">零记忆污染 · 72h 指纹阻尼</text>
    <text x="1162" y="476" font-family="var(--f-s)" font-size="11.5" fill="{C_INK2}">反向抬高 θ_eff (+4.0) 抑制复发</text>

    <!-- Bottom feedback loop bar -->
    <rect x="26" y="538" width="1420" height="74" rx="14" fill="{C_TEAL_D}"/>
    <text x="58" y="571" font-family="var(--f-r)" font-size="18" fill="{C_PAPER}" font-weight="700">闭环负反馈：结算结果实时回写 body_consciousness 事件流，动态校准下一周期 θ_eff(t) 与 F(t) 轨迹</text>
    <text x="58" y="596" font-family="var(--f-m)" font-size="12" fill="#CFE4E7">0 新增 SQLite 表 · 0 内置 LLM SDK · 默认 0 后台 Token · 按 A 播放动画 / S 单步 / R 重置</text>
  </g>
</svg>'''


def vis_free_energy_ignition_and_modes() -> str:
    """Plot F(t) ignition curve vs dynamic Allostatic threshold band Theta_eff(t) + 4 thermodynamic modes."""
    uid = "fe_modes"
    return f'''<svg class="fig" viewBox="0 0 1472 640" width="1472" height="640" xmlns="http://www.w3.org/2000/svg">
  {_arrow_defs(uid)}
  <rect x="0" y="0" width="1472" height="640" rx="18" fill="{C_PAPER2}"/>

  <!-- Top: Free Energy Curve & Allostatic Band -->
  <rect x="30" y="24" width="1412" height="304" rx="16" fill="{C_WHITE}" stroke="{C_LINE}" stroke-width="1.6" filter="url(#{uid}_sh)"/>
  <text x="60" y="58" font-family="var(--f-m)" font-size="13.5" fill="{C_TEAL_D}" font-weight="700" letter-spacing="1.1">ALLOSTATIC FREE-ENERGY CURVE · 变构自适应阈值带 θ_eff(t) ∈ [66, 84] 与双路径回落</text>

  <!-- Allostatic band [66..84] around base 72 -->
  <rect x="92" y="114" width="1290" height="44" fill="{C_CLAY_L}" opacity="0.65"/>
  <text x="108" y="130" font-family="var(--f-m)" font-size="11" fill="{C_CLAY}">反刍脱敏上界 θ_0+12 = 84（抑制空转复发）</text>
  <text x="108" y="153" font-family="var(--f-m)" font-size="11" fill="{C_GREEN}">结晶增敏下界 θ_0-6 = 66（奖励高产收敛）</text>

  <!-- Axes -->
  <line x1="92" y1="278" x2="1382" y2="278" stroke="{C_LINE}" stroke-width="2"/>
  <line x1="92" y1="86" x2="92" y2="278" stroke="{C_LINE}" stroke-width="2"/>
  <text x="76" y="96" font-family="var(--f-m)" font-size="11" fill="{C_MUTE}" text-anchor="end">100</text>
  <text x="76" y="141" font-family="var(--f-m)" font-size="11" fill="{C_CLAY}" font-weight="700" text-anchor="end">72</text>
  <text x="76" y="280" font-family="var(--f-m)" font-size="11" fill="{C_MUTE}" text-anchor="end">0</text>

  <!-- Base Threshold line -->
  <line x1="92" y1="137" x2="1382" y2="137" stroke="{C_CLAY}" stroke-width="2.2" stroke-dasharray="10 7"/>
  <text x="1374" y="128" font-family="var(--f-m)" font-size="12" fill="{C_CLAY}" font-weight="700" text-anchor="end">基准 θ_0 = 72.0 · 动态 θ_eff(t)</text>

  <!-- Curve -->
  <path d="M 102 246 C 220 242, 330 226, 450 232 C 570 236, 635 166, 712 96 C 772 58, 845 114, 920 176 C 995 224, 1105 240, 1230 250 L 1368 254"
        fill="none" stroke="{C_TEAL}" stroke-width="4.2" stroke-linecap="round"/>

  <!-- Resting region -->
  <circle cx="290" cy="232" r="7" fill="{C_GREEN}"/>
  <text x="290" y="264" font-family="var(--f-s)" font-size="13" fill="{C_GREEN}" font-weight="700" text-anchor="middle">DMN 静息潜伏 · 0 Token</text>

  <!-- Ignition peak -->
  <circle cx="716" cy="94" r="9" fill="{C_CLAY}"/>
  <rect x="742" y="68" width="276" height="44" rx="8" fill="{C_WHITE}" stroke="{C_CLAY}" stroke-width="1.6"/>
  <text x="880" y="87" font-family="var(--f-m)" font-size="11.5" fill="{C_CLAY}" font-weight="700" text-anchor="middle">SN SALIENCE IGNITION</text>
  <text x="880" y="104" font-family="var(--f-s)" font-size="11.5" fill="{C_INK}" text-anchor="middle">五通道分诊 · &lt;=280B 顿悟或水合唤醒</text>

  <!-- Negentropy drop -->
  <circle cx="1145" cy="244" r="7" fill="{C_TEAL_D}"/>
  <text x="1145" y="224" font-family="var(--f-s)" font-size="13" fill="{C_TEAL_D}" font-weight="700" text-anchor="middle">内感受 0-tok 闭环 / 传出副本结晶 (ΔF &lt; 0)</text>

  <!-- Bottom: 4 Operating Modes -->
  <text x="36" y="366" font-family="var(--f-m)" font-size="13.5" fill="{C_TEAL_D}" font-weight="700" letter-spacing="1.1">FOUR THERMODYNAMIC MODES · 四档热力学预算（超额或连续反刍自动降级回默认档）</text>

  <!-- Mode 1 -->
  <rect x="30" y="388" width="332" height="224" rx="14" fill="{C_WHITE}" stroke="{C_LINE}" stroke-width="1.5" filter="url(#{uid}_sh)"/>
  <rect x="30" y="388" width="332" height="8" rx="4" fill="{C_GREEN}"/>
  <text x="54" y="428" font-family="var(--f-m)" font-size="13.5" fill="{C_GREEN}" font-weight="700">MODE 1 · somatic_only</text>
  <text x="54" y="460" font-family="var(--f-r)" font-size="19" fill="{C_INK}" font-weight="700">纯躯体潜意识</text>
  <text x="54" y="492" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">只跑 0-Token 自由能采样</text>
  <text x="54" y="518" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">Tier-0 修复 + 内感受隐式结清</text>
  <rect x="54" y="550" width="160" height="34" rx="9" fill="{C_GREEN_L}"/>
  <text x="134" y="572" font-family="var(--f-m)" font-size="12" fill="{C_GREEN}" font-weight="700" text-anchor="middle">0 tok / day</text>

  <!-- Mode 2 (Default highlighted) -->
  <rect x="390" y="388" width="332" height="224" rx="14" fill="{C_TEAL_L}" stroke="{C_TEAL}" stroke-width="2.4" filter="url(#{uid}_sh)"/>
  <rect x="390" y="388" width="332" height="8" rx="4" fill="{C_TEAL}"/>
  <text x="414" y="428" font-family="var(--f-m)" font-size="13.5" fill="{C_TEAL_D}" font-weight="700">MODE 2 · morning_epiphany ★</text>
  <text x="414" y="460" font-family="var(--f-r)" font-size="19" fill="{C_INK}" font-weight="700">晨间顿悟（默认推荐）</text>
  <text x="414" y="492" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">后台 0 次 LLM 调用；越 θ_eff 才</text>
  <text x="414" y="518" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">向下次 body_brief 夹带通道脉冲</text>
  <rect x="414" y="550" width="224" height="34" rx="9" fill="{C_TEAL_D}"/>
  <text x="526" y="572" font-family="var(--f-m)" font-size="12" fill="{C_PAPER}" font-weight="700" text-anchor="middle">0 后台 tok · &lt;= 280 B</text>

  <!-- Mode 3 -->
  <rect x="750" y="388" width="332" height="224" rx="14" fill="{C_WHITE}" stroke="{C_LINE}" stroke-width="1.5" filter="url(#{uid}_sh)"/>
  <rect x="750" y="388" width="332" height="8" rx="4" fill="{C_GOLD}"/>
  <text x="774" y="428" font-family="var(--f-m)" font-size="13.5" fill="{C_GOLD}" font-weight="700">MODE 3 · local_subconscious</text>
  <text x="774" y="460" font-family="var(--f-r)" font-size="19" fill="{C_INK}" font-weight="700">本地小模型潜意识</text>
  <text x="774" y="492" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">水合 &lt;=4KiB 卡片喂 ollama_local</text>
  <text x="774" y="518" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">零云端账单，数据不出宿主机</text>
  <rect x="774" y="550" width="188" height="34" rx="9" fill="{C_GOLD_L}"/>
  <text x="868" y="572" font-family="var(--f-m)" font-size="12" fill="{C_INK}" font-weight="700" text-anchor="middle">$0 云费 · 本地算力</text>

  <!-- Mode 4 -->
  <rect x="1110" y="388" width="332" height="224" rx="14" fill="{C_WHITE}" stroke="{C_LINE}" stroke-width="1.5" filter="url(#{uid}_sh)"/>
  <rect x="1110" y="388" width="332" height="8" rx="4" fill="{C_CLAY}"/>
  <text x="1134" y="428" font-family="var(--f-m)" font-size="13.5" fill="{C_CLAY}" font-weight="700">MODE 4 · active_monologue</text>
  <text x="1134" y="460" font-family="var(--f-r)" font-size="19" fill="{C_INK}" font-weight="700">预算封顶主动独白</text>
  <text x="1134" y="492" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">唤醒 hermes_cli / claude_headless</text>
  <text x="1134" y="518" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">超支或连反刍 2 次自动降级</text>
  <rect x="1134" y="550" width="234" height="34" rx="9" fill="{C_CLAY_L}"/>
  <text x="1251" y="572" font-family="var(--f-m)" font-size="12" fill="{C_CLAY}" font-weight="700" text-anchor="middle">&lt;= 16k tok/日 · 4k/次</text>
</svg>'''


def vis_corollary_discharge_anti_rumination() -> str:
    """Visualize Dual-Loop Closure & Corollary Discharge gate: Peer-Clean / Coexist Crystal vs 72h Quarantine."""
    uid = "cd_gate"
    return f'''<svg class="fig" viewBox="0 0 1472 640" width="1472" height="640" xmlns="http://www.w3.org/2000/svg">
  {_arrow_defs(uid)}
  <rect x="0" y="0" width="1472" height="640" rx="18" fill="{C_PAPER2}"/>

  <!-- Fast loop banner at top: Interoceptive 0-Token Auto-Settlement -->
  <rect x="34" y="24" width="1404" height="76" rx="14" fill="{C_GREEN_L}" stroke="{C_GREEN}" stroke-width="1.8" filter="url(#{uid}_sh)"/>
  <text x="62" y="55" font-family="var(--f-m)" font-size="13" fill="{C_GREEN}" font-weight="700">FAST LOOP · 内感受 0-Token 隐式闭环（Seth 2013 Interoceptive Inference）</text>
  <text x="62" y="81" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">若用户在常规工作中已修复底层冲突/缺陷（下次脉冲 !ignited 且 ΔF &gt;= 4.0）→ 直接记入 interoceptive_auto (0 Token) 自动销账，无需唤醒大模型</text>

  <!-- Input node -->
  <rect x="34" y="226" width="292" height="232" rx="16" fill="{C_WHITE}" stroke="{C_TEAL}" stroke-width="2" filter="url(#{uid}_sh)"/>
  <text x="180" y="268" font-family="var(--f-m)" font-size="12.5" fill="{C_TEAL_D}" font-weight="700" text-anchor="middle">SLOW LOOP INPUT · 候选独白</text>
  <text x="180" y="306" font-family="var(--f-r)" font-size="21" fill="{C_INK}" font-weight="700" text-anchor="middle">水合卡片驱动输出</text>
  <text x="180" y="340" font-family="var(--f-m)" font-size="12" fill="{C_INK2}" text-anchor="middle">monologue_summary</text>
  <text x="180" y="366" font-family="var(--f-m)" font-size="12" fill="{C_INK2}" text-anchor="middle">evidence_refs (mem:&lt;id&gt;)</text>
  <text x="180" y="392" font-family="var(--f-m)" font-size="12" fill="{C_TEAL_D}" text-anchor="middle">conflict:&lt;key&gt; / coexist:A:B</text>
  <text x="180" y="424" font-family="var(--f-s)" font-size="12" fill="{C_MUTE}" text-anchor="middle">基于 &lt;=4KiB 脱敏 context_cards</text>

  <line x1="328" y1="342" x2="392" y2="342" stroke="{C_TEAL}" stroke-width="3.2" stroke-dasharray="6 4" class="flow-line" marker-end="url(#{uid}_t)"/>

  <!-- 3-gate verifier -->
  <rect x="398" y="132" width="410" height="444" rx="18" fill="{C_WHITE}" stroke="{C_INK}" stroke-width="2" filter="url(#{uid}_sh)"/>
  <rect x="398" y="132" width="410" height="52" rx="18" fill="{C_TEAL_D}"/>
  <rect x="398" y="166" width="410" height="18" fill="{C_TEAL_D}"/>
  <text x="603" y="164" font-family="var(--f-m)" font-size="13.5" fill="{C_PAPER}" font-weight="700" text-anchor="middle">COROLLARY DISCHARGE VERIFIER</text>

  <rect x="426" y="206" width="354" height="94" rx="12" fill="{C_PAPER}" stroke="{C_LINE}" stroke-width="1.4"/>
  <text x="448" y="238" font-family="var(--f-r)" font-size="16.5" fill="{C_INK}" font-weight="700">① 隐私脱敏与防提示注入门禁</text>
  <text x="448" y="266" font-family="var(--f-s)" font-size="13" fill="{C_INK2}">SecretRedactor + PromptInjectionScanner</text>
  <text x="448" y="288" font-family="var(--f-m)" font-size="11" fill="{C_MUTE}">拦截越权指令与密钥回写长期记忆</text>

  <rect x="426" y="320" width="354" height="94" rx="12" fill="{C_PAPER}" stroke="{C_LINE}" stroke-width="1.4"/>
  <text x="448" y="352" font-family="var(--f-r)" font-size="16.5" fill="{C_INK}" font-weight="700">② 宿主实证锚点逐条回查</text>
  <text x="448" y="380" font-family="var(--f-s)" font-size="13" fill="{C_INK2}">核验 mem:&lt;id&gt; / defect 真实存在未伪造</text>
  <text x="448" y="402" font-family="var(--f-m)" font-size="11" fill="{C_MUTE}">杜绝凭空捏造引用蒙混过关</text>

  <rect x="426" y="434" width="354" height="110" rx="12" fill="{C_PAPER}" stroke="{C_LINE}" stroke-width="1.4"/>
  <text x="448" y="466" font-family="var(--f-r)" font-size="16.5" fill="{C_INK}" font-weight="700">③ 双模冲突手术 &amp; 逆熵核算 (ΔF &lt; 0)</text>
  <text x="448" y="494" font-family="var(--f-s)" font-size="13" fill="{C_INK2}">• 同键重复 → 归档旧版 + 清扫存活孤儿引用</text>
  <text x="448" y="518" font-family="var(--f-s)" font-size="13" fill="{C_INK2}">• 正交议题 → coexist:A:B 无损摘除互锁</text>

  <!-- Pass branch -->
  <path d="M 808 264 C 864 264, 872 224, 926 224" fill="none" stroke="{C_GREEN}" stroke-width="3.2" marker-end="url(#{uid}_g)"/>
  <text x="868" y="212" font-family="var(--f-m)" font-size="12" fill="{C_GREEN}" font-weight="700" text-anchor="middle">PASS</text>

  <rect x="932" y="128" width="506" height="222" rx="16" fill="{C_GREEN_L}" stroke="{C_GREEN}" stroke-width="2" filter="url(#{uid}_sh)"/>
  <text x="960" y="166" font-family="var(--f-m)" font-size="13.5" fill="{C_GREEN}" font-weight="700">SETTLED NEGENTROPY · 真逆熵结晶 + 假设登记</text>
  <text x="960" y="202" font-family="var(--f-r)" font-size="21" fill="{C_INK}" font-weight="700">全通道结案 + 诚实拆分 Tier-0 / 结晶 ΔF</text>
  <text x="960" y="238" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">• conflict / coexist / retro / gap / hyp 五类锚点全支持</text>
  <text x="960" y="266" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">• 登记 4 谓词可证伪假设，到期核验或违例即刻证伪 (+18 惊奇)</text>
  <text x="960" y="294" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">• 零反刍且(结晶+证实假设≥2)触发增敏 -3/-6，最低 66</text>
  <text x="960" y="322" font-family="var(--f-m)" font-size="11.5" fill="{C_GREEN}">audit_logs: archive / coexist / dmn:prevention / hypothesis</text>

  <!-- Fail branch -->
  <path d="M 808 456 C 864 456, 872 486, 926 486" fill="none" stroke="{C_CLAY}" stroke-width="3.2" marker-end="url(#{uid}_c)"/>
  <text x="868" y="512" font-family="var(--f-m)" font-size="12" fill="{C_CLAY}" font-weight="700" text-anchor="middle">REJECT</text>

  <rect x="932" y="378" width="506" height="218" rx="16" fill="{C_CLAY_L}" stroke="{C_CLAY}" stroke-width="2" filter="url(#{uid}_sh)"/>
  <text x="960" y="416" font-family="var(--f-m)" font-size="13.5" fill="{C_CLAY}" font-weight="700">QUARANTINED RUMINATION · 反刍隔离</text>
  <text x="960" y="452" font-family="var(--f-r)" font-size="21" fill="{C_INK}" font-weight="700">零记忆污染 + 72h 阻尼 + 变构脱敏</text>
  <text x="960" y="488" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">• 拒绝写入长期记忆，斩断伪深刻鸡汤与幻觉自循环</text>
  <text x="960" y="516" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">• 同指纹 72h 强阻尼，且抬高 θ_eff (+4.0) 自动脱敏</text>
  <text x="960" y="544" font-family="var(--f-s)" font-size="13.5" fill="{C_INK2}">• 连续 2 次反刍自动将 active_monologue 降级回默认档</text>
  <text x="960" y="572" font-family="var(--f-m)" font-size="11.5" fill="{C_CLAY}">network_state = refractory_quarantine</text>
</svg>'''
