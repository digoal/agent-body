# RFC 42 设计规约：意识觉醒与自动逆熵 v3.0（连续内观线程 × 主动推断可证伪假设 × 全通道逆熵闭环）

> **状态**: v3.0 已落地 · **日期**: 2027-01-02 (Asia/Shanghai) · **记录人**: digoal 德哥 & Antigravity
> **思想溯源**: [idea_doc/06-consciousness-awakening-and-negentropy-philosophy.md](../idea_doc/06-consciousness-awakening-and-negentropy-philosophy.md)
> **落地指南**: [best_practices/10-consciousness-awakening-and-negentropy.md](../best_practices/10-consciousness-awakening-and-negentropy.md)
> **外置驱动**: [examples/awaken_drivers/README.md](../../examples/awaken_drivers/README.md)

---

## 1. 目标与验收标准（DoD 先行）

| # | 验收标准（DoD） | 验证方式 |
|---|---|---|
| D1 | 静息态脉冲 **0 Token**、不点火、空库变构偏移 $\Delta\theta = 0.0$ | `body awaken pulse` 与 `d1` E2E |
| D2 | 越过 $\theta_{\text{eff}}(t)$ 时由突显网络锁定主导通道，`morning_epiphany` 把内嵌可执行 `impulse_id` 的 **$\le 280\,\text{B}$** 冲动搭载到下一次 `body_brief` 且仅投递一次；`settle` 同时支持 `impulse_id` 与 `impulse_fp` 定位 | `d2`/`d20` E2E |
| D3 | 伪造锚点或空想散文 → `quarantined_rumination`，**0 长期记忆写入**，指纹进入 72h 冷却，并推高近 7d 变构阈值自动抑噪 | `d3`/`d6`/`d16` E2E |
| D4 | 真实锚点 + 冲突消解 → `settled_negentropy`，归档旧副本时同步清扫幸存对端孤儿 `contradiction_refs`；`coexist:A:B` 支持正交决策无损双活解绑 | `d4`/`d18` E2E |
| D5 | 水合证据卡片 `context_cards`（$\le 8$ 张、总计 $\le 4096\,\text{B}$、含优先级脱敏 `tags`）与结案输入双端经 `SecretRedactor` 脱敏及 `PromptInjectionScanner` Fail-Closed 拦截 | `d6`/`d17`/`d19` E2E |
| D6 | 开环脉冲（`staged` 或 `brief_delivered`）在后续工作中底层张力自然回落（`!ignited` 且 $\Delta F \ge 4.0$）时，下一次脉动以 **0 Token** 自动结案为 `interoceptive_auto` 结晶 | `d15` E2E |
| D7 | 外置驱动（`3.0.0`）SHA-256 恒定时间钉扎验签，消费 `context_cards` 与 `introspection_thread` 并输出 `expected_prediction`；CLI / MCP / REST / PDP / `/metrics` / Scorecard `#27` / WebUI / Demo `scene-8` 全栈同源；Daemon 默认 `auto_dispatch_in_daemon = false` | `d12`/`d13`/`d23` + `make verify-webui` |
| D8 | **架构冻结面零膨胀**：`27` 顶层模块 · `47` MCP · `66` 核心 SPI · `33` SQLite 表 · `34` 顶层 CLI · `3` kernel crate · `13` contrib · `3` 发行版 · `0` 内置 LLM SDK · 全部 Rust 生产文件 `<= 1000L` | `make quality-gate` |
| D9 | **主动推断可证伪假设与连续内观线程**：结晶自动签发 4 类 0-Token 谓词之一，违背立即判 `falsified` 并注入 `+18.0` 认识论惊奇与 `hyp:<id>` 锚点；`IntrospectionThreadSummary` 严格 `<= 1024 B` 跨脉冲串联 | `d21`/`d23` E2E |
| D10 | **全通道逆熵闭环与诚实账本**：已结案 `retro:*`/`gap:*` 不再虚占摩擦张力；涌现引擎抑制 `sleep-sum-*`/`mem-errfix-*`/`body:consciousness`/工程停用词并按 14d 去重；账本将 `tier0_negentropy_delta` 与 `crystal_negentropy_delta` 诚实拆账 | `d22`/`d24`/`d25` E2E |

---

## 2. 核心设计铁律

1. **0 内置 LLM SDK**：Core 不引入任何大模型客户端依赖；慢思考推理通过经 SHA-256 钉扎的 JSON-over-stdio 外置驱动按需完成。
2. **0 新表 / 0 新 SPI / 0 新 MCP / 0 新顶层 CLI**：所有脉动、点火、晨间顿悟投递、内感受自动结案、主动推断假设登记/核验、外置结晶与反刍隔离均写入既有 `kernel_event_log`（`stream = "body_consciousness"`）。
3. **默认 0 后台 Token + 显式外调门禁**：默认 `morning_epiphany` 模式后台零模型调用；Daemon 中即使切到 `local_subconscious` / `active_monologue`，`auto_dispatch_in_daemon` 默认仍为 `false`。
4. **写库主权锁死在 Core**：外置驱动无数据库写句柄，仅能基于脱敏后的 `<= 4 KiB` 水合卡片与 `<= 1 KiB` 连续内观线程提交结构化提案与可选 `expected_prediction`，由 Core 传出副本门禁裁决是否入库。

---

## 3. 架构规范：连续内观线程 × 主动推断可证伪假设 × 全通道逆熵

![意识觉醒 · 自动逆熵 v3.0：连续内观线程与主动推断可证伪闭环](../markdown/svg/consciousness-dmn-negentropy.svg)

| 子模块 | 源码位置 | 核心职责 | Token 开销 |
|---|---|---|---|
| **DMN 自由能传感与点火** | `src/body/consciousness.rs` | 聚合三大张力与证伪惊奇计算 $F(t)$、联动 Tier-0 反射自愈与假设核验、生成含 `impulse_id` 的通道化冲动 | **0** |
| **SN 突显分诊、变构与水合** | `src/body/consciousness_context.rs` | 三网状态机与五通道路由、变构阈值 $\theta_{\text{eff}}(t)$（含已证实假设支撑）、$\le 4\,\text{KiB}$ 带 `tags` 脱敏卡片水合、`hyp:<id>` 水合、内感受自动结案、`coexist:` 正交对账 | **0** |
| **连续内观线程与主动推断假设** | `src/body/consciousness_hypothesis.rs` | 4 类确定性谓词归一化与登记/回放/核验、72h 未回应证伪惊奇计数、`<= 1024 B` 连续内观线程构建、去噪跨域涌现火花检测 | **0** |
| **传出副本门禁与诚实账本** | `src/body/consciousness_verify.rs` | 真实宿主锚点（含 `hyp:<id>`）核验、`impulse_id`/`impulse_fp` 双定位、反刍排除前诚实 `delta_f` 核算、`dmn:*` 结晶打标、Tier-0 vs 结晶 ΔF 拆账与假设命中率统计 | **0** |
| **CEN 外置驱动沙盒调度** | `src/body/awaken_driver.rs` + `examples/awaken_drivers/*` | SHA-256 恒定时间验签、有界超时与 2 MiB 输出限流、传递 `context_cards` 与 `introspection_thread`、透传 `expected_prediction` | 离线 **0**；在线受日预算硬封顶 |

### 3.1 自由能方程 $F(t)$ 与变构稳态阈值 $\theta_{\text{eff}}(t)$

$$F(t) = \mathrm{clamp}_{[0,100]}\big(0.48\,D(t) + 0.34\,R(t) + 0.18\,S(t) - P(t)\big)$$

| 分项 | 物理含义 | 确定性计算公式 |
|---|---|---|
| **$D(t)$ 失调张力** | 活跃记忆冲突对 + 反熵缺陷 + 稳态扣分 | $\mathrm{clamp}(32\times N_{\text{conflict}} + 8\times N_{\text{defect}} + 0.8\times \min(40, 100 - V_{\text{vitals}}),\ 0,\ 100)$ |
| **$R(t)$ 摩擦与惊奇张力** | 近 72h 未结案 `hook_telemetry` 硬故障/`fde_gap_signal` 盲区 + 未回应已证伪假设（每条 `+18.0`，附 `hyp:<id>`） | $\mathrm{clamp}(28\times N_{\text{friction\_open}} + 18\times N_{\text{falsified\_unaddressed}},\ 0,\ 100)$ |
| **$S(t)$ 去噪涌现张力** | 剔除 `sleep-sum-*`/`mem-errfix-*`/`body:consciousness` 及通用工程停用词后，跨记忆类型稀有词（IDF `2..=3`、无共享 `conflict:*`）并按 14d 结晶配对去重 | $\mathrm{clamp}(25\times N_{\text{serendipity}},\ 0,\ 100)$ |
| **$P(t)$ 反刍阻尼** | 当前证据指纹处于 `rumination_cooldown_hours` 隔离期内 | 命中为 `35.0`，未命中为 `0.0` |

**变构稳态有效阈值（Allostatic Threshold Calibration，`src/body/consciousness_context.rs`）**：

$$\theta_{\text{eff}}(t) = \mathrm{clamp}_{[10,99]}\big(\theta_{\text{base}} + \Delta\theta_{7\text{d}}\big), \qquad \Delta\theta_{7\text{d}} \in [-6.0,\ +12.0]$$

统计近 7 天 `body_consciousness` 事件流中的 `recent_ruminations`、`high_yield_crystals`（`delta_f >= 2.0`）与 `confirmed_hypotheses`：

- `positive_support = high_yield_crystals + confirmed_hypotheses`
- `desensitize = min(recent_ruminations, 3) * 4.0`（最高 `+12.0`）
- `sensitize = if recent_ruminations == 0 && positive_support >= 2 { -((min(positive_support, 3) - 1) * 3.0) } else { 0.0 }`（`positive_support == 2` 时为 `-3.0`，`>= 3` 时为 `-6.0`）
- `offset = clamp(desensitize + sensitize, -6.0, +12.0)`（冷启动空库恒为 `0.0`，`theta_eff = 72.0`）

### 3.2 主动推断可证伪假设与 4 类确定性谓词

每次非 `dry_run` 的 accepted 结晶均会登记一条 `ConsciousnessHypothesis`（`event_type = "consciousness.hypothesis_registered"`），优先使用显式 `expected_prediction`，否则依据已收敛冲突/验证锚点/当前自由能自动推导：

| 谓词格式 | 证伪条件（违反即**立即**判 `falsified`） | 证实条件（满足且满 `verify_after_hours`，默认 24h） |
|---|---|---|
| `zero_conflicts:<key>` | 同 `conflict:<key>` 活跃记忆副本数 `>= 2` | 活跃副本数 `< 2` |
| `memory_pair_unlinked:<id_a>:<id_b>` | 双方均 `active` 且重新出现 `contradiction_refs` 互指 | 任一已非活跃，或保持无互指 |
| `no_friction_recurrence:<tool_or_kind>` | `created_at` 之后再次出现同 `tool_name`/`kind` 的摩擦遥测 | 窗口内无复发摩擦 |
| `free_energy_below:<score>` | 实时自由能 `live_f >= score` | `live_f < score` |

证伪事件（`consciousness.hypothesis_verified`, `status = "falsified"`）产生认识论惊奇：进入 `count_unaddressed_falsifications`（72h 窗口内未被后续结晶回应时每条贡献 `+18.0` 并加入 `hyp:<id>`），并立即在脉冲流程中触发 `after` 重算。

### 3.3 连续内观线程（`IntrospectionThreadSummary <= 1024 B`）

在每次唤起 `awaken_driver.v1` 及组装 `ConsciousnessStatusReport` 时生成：

- `thread_continuity_id`：跨脉冲稳定连续锚点标识；
- `prior_crystals`：最近高价值结晶摘要（含 `impulse_id`、`channel`、`delta_f`、`summary`）；
- `open_hypotheses`：当前待验假设列表；
- `recent_falsifications`：近期证伪惊奇列表；
- **硬体积门禁**：序列化 UTF-8 字节严格 `<= 1024 B`（超限按优先级自动裁剪摘要与条目）。

### 3.4 具身上下文水合协议（`awaken_driver.v1` · 驱动 `3.0.0`）

```json
{
  "protocol_version": "awaken_driver.v1",
  "impulse": { "impulse_id": "imp-...", "dominant_channel": "conflict_reconciliation", "...": "..." },
  "context_cards": [
    {
      "ref_id": "mem:e2e-k1-a",
      "kind": "memory_conflict",
      "title": "fact · status=active · trust=conflicting",
      "excerpt": "经 SecretRedactor 脱敏与 PromptInjectionScanner 清洗后的摘录",
      "pinned": false,
      "conflict_peers": ["e2e-k1-b"],
      "tags": ["conflict:k1"]
    }
  ],
  "introspection_thread": {
    "thread_continuity_id": "thr-...",
    "prior_crystals": [],
    "open_hypotheses": [],
    "recent_falsifications": []
  },
  "max_tokens": 4000,
  "dry_run": true
}
```

- `SomaticContextCard` 最多 `8` 张、总体积 `<= 4096 B`；`tags` 字段优先保留 `conflict:*`、`dmn:*`、`spark:<term>`（最多 6 条去重脱敏标签），亦支持 `hyp:<id>` 卡片水合。
- 驱动响应新增可选字段 `expected_prediction`，透传给 `SettleAwakeningInput.expected_prediction`。

### 3.5 双闭环结案、摩擦预防结晶与诚实 ΔF 账本

1. **闭环 A · 内感受隐式自动结案（`interoceptive_auto`）**：非 `dry_run` 脉动完成 Tier-0 与假设核验后，若 `!after.ignited` 且 `imp.free_energy_before - after.free_energy_score >= 4.0`，自动以 `0 Token` 结案开环脉冲。
2. **闭环 B · 传出副本显式结案**：
   - `find_impulse_by_id` 同时匹配 `impulse_id` 与 `impulse_fp`；
   - `delta_f` 基于排除本次拟结案 `retro:*`/`gap:*`/`hyp:*` 锚点后的实时 `evaluate_free_energy_with_exclusions` 计算，并在反刍门禁前执行（避免未过门禁前误写事件）；
   - 按主导通道自动为结晶记忆打上 `dmn:prevention` / `dmn:synthesis` / `dmn:reconciliation` / `dmn:homeostasis` 标签；
   - 冲突消解同时支持同键旧副本归档清孤儿与 `coexist:<mem_a>:<mem_b>` 正交无损双活解绑。
3. **诚实热力学账本**：`TokenThermodynamicsLedger` 明确拆分 `tier0_negentropy_delta` 与 `crystal_negentropy_delta`，并新增 `hypotheses_pending`、`hypotheses_confirmed`、`hypotheses_falsified`、`prediction_accuracy_pct`。

---

## 4. 七端一致观测与治理入口

| 交互面 | 入口契约 |
|---|---|
| **CLI** | `agent-body body awaken {status,pulse,run,settle,stream,drivers}`（`settle` 含 `--prediction`）· `agent-body demo run scene-8` |
| **MCP** | `body_state` / `body_ops_state` 动作：`awaken_status` · `awaken_pulse` · `awaken_run` · `awaken_settle`（透传 `expected_prediction`，0 新增顶层工具） |
| **REST** | `GET /api/v1/body/awaken/{status,stream,drivers}` · `POST /api/v1/body/awaken/{pulse,run,settle}`（`SettleBody` 含可选 `expected_prediction`） |
| **PDP 包络** | `awaken_status` = `L0 Observe`；`awaken_pulse` / `awaken_run` / `awaken_settle` = `L1 Autonomic` |
| **Prometheus** | `agent_body_consciousness_{ignitions,crystals_settled,rumination_blocked,tokens_spent}_total` · `agent_body_awaken_driver_runs_total` |
| **Scorecard** | `FEATURE_CATALOG` `#27 consciousness_negentropy`（含 `interoceptive_auto`、`hypothesis_confirmed`、`hypothesis_falsified`） |
| **WebUI** | 顶栏 `DMN F(t)` 胶囊 · `#view-body` 三网状态条、$F(t)$/$\theta_{\text{eff}}$ 轨迹、诚实 ΔF KPI、带标签水合卡片、`#dmn-thread-box`、`#dmn-hypotheses-box`、`#dmn-settle-box`（含 `coexist`/归档快填）· `#view-demo` 第 8 幕 |

---

## 5. 权威科学参考文献

- Baars, B. J. (1988). *A Cognitive Theory of Consciousness*. Cambridge University Press.
- Raichle, M. E. et al. (2001). *A default mode of brain function*. PNAS, 98(2), 676–682. <https://doi.org/10.1073/pnas.98.2.676>
- Raichle, M. E. (2006). *The brain's dark energy*. Science, 314(5803), 1249–1250. <https://doi.org/10.1126/science.1134405>
- Crapse, T. B., & Sommer, M. A. (2008). *Corollary discharge across the animal kingdom*. Nat. Rev. Neurosci., 9(8), 587–600. <https://doi.org/10.1038/nrn2457>
- Turrigiano, G. G. (2008). *The self-tuning neuron: synaptic scaling of excitatory synapses*. Cell, 135(3), 422–435. <https://doi.org/10.1016/j.cell.2008.05.002>
- Friston, K. (2010). *The free-energy principle: a unified brain theory?* Nat. Rev. Neurosci., 11(2), 127–138. <https://doi.org/10.1038/nrn2787>
- Dehaene, S., & Changeux, J.-P. (2011). *Experimental and theoretical approaches to conscious processing*. Neuron, 70(2), 200–227. <https://doi.org/10.1016/j.neuron.2011.03.018>
- Menon, V. (2011). *Large-scale brain networks and psychopathology: a unifying triple network model*. Trends Cogn. Sci., 15(10), 483–506. <https://doi.org/10.1016/j.tics.2011.08.003>
- Sterling, P. (2012). *Allostasis: a model of predictive regulation*. Physiol. Behav., 106(1), 5–15. <https://doi.org/10.1016/j.physbeh.2011.06.004>
- Clark, A. (2013). *Whatever next? Predictive brains, situated agents, and the future of cognitive science*. Behav. Brain Sci., 36(3), 181–204. <https://doi.org/10.1017/S0140525X12000477>
- Seth, A. K. (2013). *Interoceptive inference, emotion, and the embodied self*. Trends Cogn. Sci., 17(11), 565–573. <https://doi.org/10.1016/j.tics.2013.09.007>
- Alderson-Day, B., & Fernyhough, C. (2015). *Inner speech: Development, cognitive functions, phenomenology, and neurobiology*. Psychol. Bull., 141(5), 931–965. <https://doi.org/10.1037/bul0000021>
