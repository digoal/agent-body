# RFC 42 设计规约：意识觉醒与自动逆熵（Consciousness Awakening & Autonomous Negentropy）

> **状态**: 已落地（v1.7.x 后续）· **日期**: 2027-01-01 (Asia/Shanghai) · **记录人**: digoal 德哥 & Antigravity
> **思想溯源**: [idea_doc/06-consciousness-awakening-and-negentropy-philosophy.md](../idea_doc/06-consciousness-awakening-and-negentropy-philosophy.md)
> **落地指南**: [best_practices/10-consciousness-awakening-and-negentropy.md](../best_practices/10-consciousness-awakening-and-negentropy.md)
> **外置驱动**: [examples/awaken_drivers/README.md](../../examples/awaken_drivers/README.md)

---

## 1. 目标与验收标准（先于实现）

| # | 验收标准（DoD） | 如何验证 |
|---|---|---|
| D1 | 静息态脉冲 **0 Token**、不点火、不写任何事件以外的状态 | `body awaken pulse` 在空库返回 `ignited=false` |
| D2 | 失调累积越过 θ 后点火，`morning_epiphany` 把 **≤280 B** 冲动搭载到下一次 `body_brief`，且**仅投递一次** | E2E 测试断言 brief 含脉冲、第二次不含 |
| D3 | 独白回流含假锚点 → `quarantined_rumination`，**0 次长期记忆写入**，72h 冷却 | E2E 测试 |
| D4 | 真实锚点 + 冲突消解 → 结晶（`settled_negentropy`），ΔF 为正 | E2E 测试 |
| D5 | 含密钥/注入文本 → 脱敏 / Fail-Closed 隔离 | E2E 测试 |
| D6 | 外置驱动 `--dry-run` 可跑；篡改 `run.py` → `SHA256_MISMATCH` | E2E 测试 |
| D7 | CLI / MCP / REST / PDP / `/metrics` / Scorecard #27 / Demo scene-8 七端口径一致 | E2E + `make verify-webui` |
| D8 | **冻结面不变**：27 模块 · 47 MCP · 66 SPI · 33 表 · 34 CLI · 3 kernel crate · 13 contrib · 3 发行版 | `make arch-check` / `evolution-check` |

## 2. 设计原则与约束

1. **0 内置 LLM SDK**：Core 不 import 任何模型客户端。思考是外部大脑的事。
2. **0 新表 / 0 新 SPI / 0 新 MCP 工具 / 0 新顶层 CLI**：事件复用 `kernel_event_log`（`stream = body_consciousness`）；MCP 入口走既有 `body_state` / `body_ops_state` 的 action；CLI 挂在既有 `body` 组下。
3. **默认 0 后台 Token**：默认模式 `morning_epiphany` 不会在后台调用任何模型。
4. **自产信号必须验真**：任何回流内容在触碰长期记忆前，要通过伴随放电核验。
5. **可降级、可审计、可关闭**：`[consciousness] enabled = false` 即整体关闭；所有动作有事件记录。

## 3. 架构：双层仿生

![意识觉醒 · 自动逆熵：同构映射与闭环](../markdown/svg/consciousness-dmn-negentropy.svg)

| 层 | 位置 | 职责 | Token |
|---|---|---|---|
| **躯体 DMN 基底（Core）** | `src/body/consciousness.rs` · `consciousness_verify.rs` · `awaken_driver.rs` | 汇聚信号算 F(t)、点火、搭载、验真、驱动调度 | **0** |
| **外置觉醒驱动** | `examples/awaken_drivers/<id>/` | 接收冲动，产出独白/提案（可调本地或云端模型） | 由驱动自述，受预算约束 |

### 3.1 自由能 F(t)

$$F(t)=\mathrm{clamp}_{[0,100]}\big(0.48\,D + 0.34\,R + 0.18\,S - P\big)$$

| 项 | 含义 | 计算 |
|---|---|---|
| **D** 失调张力 | 冲突记忆 + 反熵缺陷 + 稳态惩罚 | `clamp(32×open_conflicts + 8×anti_entropy_defects + 0.8×min(40, 100−vitals), 0, 100)` |
| **R** 摩擦张力 | 近期重复失败 / 回顾缺口 / FDE 盲区信号 | `clamp(28×friction_signals, 0, 100)` |
| **S** 灵感张力 | 不同记忆类型共享技术锚点词（宁缺毋滥：无真实交叉严格为 0） | `clamp(20×serendipity_pairs, 0, 100)` |
| **P** 反刍惩罚 | 当前冲动指纹正处于冷却期 | 命中则 35，否则 0 |

- **点火条件**：`enabled && F ≥ θ && evidence_refs 非空`，默认 θ = **72**（配置范围夹紧到 10–99）。
- 设计含义：单个冲突（约 15 分）远不足以点火，需要多个独立信号叠加，避免“一点风吹草动就觉醒”。
- 结果以 `InspirationBreakdown` 逐项拆解，可解释、可复核。
- 阶段 `phase`：`resting_dmn`（静息）→ `tier0_autonomic` (F ≥ 0.7θ) → `pre_ignition`（点火）→ `cooldown_quarantine`（冷却惩罚生效）。

### 3.2 四种运行模式

![觉醒四模式与三道防反刍闸门](../best_practices/svg/bp10-consciousness-modes-and-antirepeat.svg)

| 模式 | 后台 LLM 调用 | 行为 |
|---|---|---|
| `somatic_only` | 0 | 仅计算与展示 F(t) |
| `morning_epiphany`（**默认**） | 0 | F ≥ θ 时，把 ≤280 B 冲动搭载到下一次 `body_brief` |
| `local_subconscious` | 0 云端 | 点火后可唤起本地模型驱动 |
| `active_monologue` | 受预算 | 日预算 `daily_token_budget=16000`、单次 `max_tokens_per_awakening=4000`，超支**自动降级**回 `morning_epiphany` |

### 3.3 晨间顿悟搭载（brief piggyback）

`src/brief/assembler.rs` 在组装 `body_brief` 时检查是否有**已暂存且未投递**的冲动：有则以紧凑文本附加（严格 ≤280 B，按 UTF-8 边界截断），跳过 `bench:` / `demo:` 会话，并把该冲动标记为已投递，故**每条冲动最多自动投递一次**。

### 3.4 `awaken_driver.v1` 外置驱动协议

- **传输**：子进程 stdin/stdout 一来一回的 JSON，单向 I/O 上限 2 MiB，带超时（`driver_timeout_ms`）。
- **请求**：`protocol_version`、`impulse`（冲动快照）、`max_tokens`、`dry_run`。
- **响应**：`status`、`monologue_summary`、`evidence_refs[]`、`resolved_conflicts[]`、`proposed_memory_note?`、`tokens_spent`、`driver_model`。
- **清单** `awaken_driver.toml`：`protocol_version / driver_id / display_name / version / tier / entrypoint / entrypoint_sha256 / timeout_ms? / max_tokens_cap?`。
- **信任模型**：`require_sha256_pin = true`（默认）时，入口文件哈希与清单不符 → `SHA256_MISMATCH` Fail-Closed；驱动自身**没有写库权限**，只能返回提案，是否入库由 Core 的验真决定。

| 内置示例驱动 | 层级 | 说明 |
|---|---|---|
| `ollama_local` | `local_subconscious` | 默认离线确定性综合；`AGENT_BODY_AWAKEN_LIVE=1` 才接真实 Ollama |
| `hermes_cli` | `local_subconscious` | 同上，接本机 `hermes` CLI |
| `claude_headless` | `active_monologue` | 同上，接本机 `claude` CLI，受日预算限制 |

### 3.5 伴随放电验真（CorollaryVerifier）

`settle_awakening` 的判定顺序（任一步失败即终止）：

1. **脱敏 + 注入扫描**：`SecretRedactor` 脱敏；`PromptInjectionScanner` 命中 → `PROMPT_INJECTION_BLOCKED`，直接隔离。
2. **锚点核验**：逐条核验 `evidence_refs`（如 `mem:…`、`retro:…`）是否真实存在于宿主存储。
3. **冲突收口**：有真实锚点时，才可安全关闭声明已解决的**非 pinned** 冲突副本，并重算 F。
4. **逆熵判据**：`verified_refs ≥ 1` 且摘要 ≥ 6 字，并满足 `ΔF > 0.5`，**或** `≥ 2` 个真实锚点且摘要 ≤ 600 字。

| 结果 | 条件 | 副作用 |
|---|---|---|
| `settled_negentropy` | 通过全部判据 | 落 `consciousness.crystal_settled` 事件，可选写入经验记忆（绝不静默篡改 pinned 记忆） |
| `quarantined_rumination` | 无真实锚点 / 散文化 / 锚点不足且 ΔF 不显著 / 命中注入 | 落隔离事件，**不写长期记忆**，指纹冷却 `rumination_cooldown_hours`（默认 72h） |

## 4. 配置

```toml
[consciousness]
enabled = true
mode = "morning_epiphany"       # somatic_only | morning_epiphany | local_subconscious | active_monologue
ignition_threshold = 72.0
daily_token_budget = 16000
max_tokens_per_awakening = 4000
rumination_cooldown_hours = 72
# drivers_dir / active_driver / driver_timeout_ms / require_sha256_pin 见 config.example.toml
```

## 5. 七端一致的接口面

| 面 | 入口 |
|---|---|
| CLI | `body awaken status / pulse / run / settle / stream / drivers`；`demo run scene-8` |
| MCP | `body_state` / `body_ops_state` 的 `awaken_status` · `awaken_pulse` · `awaken_run` · `awaken_settle`（不新增顶层工具） |
| REST | `GET /api/v1/body/awaken/{status,stream,drivers}`；`POST /api/v1/body/awaken/{pulse,run,settle}`（Bearer） |
| PDP | `awaken_status` = L0 Observe；`awaken_pulse` / `awaken_run` / `awaken_settle` = L1 Autonomic |
| Prometheus | `agent_body_consciousness_{ignitions,crystals_settled,rumination_blocked,tokens_spent}_total`、`agent_body_awaken_driver_runs_total` |
| Scorecard | `FEATURE_CATALOG` #27（反纸上谈兵，只认真实事件） |
| WebUI | 顶栏觉醒徽标 · `#view-body` DMN 工作台 · `#view-demo` 第 8 幕 |

## 6. 失败模式与 Fail-Closed 策略

| 失败 | 处置 |
|---|---|
| 配置缺失/非法 | 使用默认值；`enabled=false` 则整体沉默 |
| 驱动缺失 / 超时 / 哈希不符 / 非法 JSON | 返回结构化错误，不写记忆，记入驱动失败指标 |
| 驱动越权（试图返回过长或含注入的文本） | 进入验真的隔离分支 |
| 预算耗尽 | `active_monologue` 自动降级为 `morning_epiphany` |
| 事件写入失败 | 尽力而为，不影响主流程（遥测为 best-effort） |

## 7. 边界与非目标

- **不宣称产生意识体验**；仅复现 DMN 的功能结构（静息持续 / 误差驱动 / 自产信号核验）。
- **不保证结论正确**；只保证无真实锚点的念头进不了长期记忆。
- θ=72 与各权重是**工程默认值**，后续应基于 Scorecard #27 的实测回标定，而不是当作定律。

## 8. 参考

- Raichle et al., 2001, PNAS — <https://doi.org/10.1073/pnas.98.2.676>
- Raichle, 2006, Science — <https://doi.org/10.1126/science.1134405>
- Friston, 2010, Nat Rev Neurosci — <https://doi.org/10.1038/nrn2787>
