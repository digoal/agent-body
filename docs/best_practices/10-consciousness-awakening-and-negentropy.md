# 最佳实践 10：意识觉醒与自动逆熵（RFC 42）——从 0 Token 起步，让本体学会“对账”

> **适用对象**：想让 Agent 本体在无人催促时自己发现“这里有矛盾/在重复踩坑”的使用者与平台工程师。
> **前置阅读**：[思想篇](../idea_doc/06-consciousness-awakening-and-negentropy-philosophy.md) · [设计规约](../design_doc/42-consciousness-awakening-and-autonomous-negentropy-spec.md)
> **实证口径**：下文所有命令输出均来自本机真实运行的 `target/debug/agent-body`（隔离临时数据目录，未触碰你的 `~/.agent-body/`）。

---

## 1. 先定预期：它是什么，不是什么

它是**误差驱动的对账机制**：本体持续（且免费地）计算失调张力 F(t)，越过阈值才点火，点火后的念头必须拿出宿主上的真实证据才能入库。

它**不是**定时任务、不是“让模型多写点总结”、也不宣称产生主观意识。

![觉醒四模式与三道防反刍闸门](svg/bp10-consciousness-modes-and-antirepeat.svg)

## 2. 选模式：从最便宜的开始

| 你的情况 | 推荐模式 | 成本 |
|---|---|---|
| 只想先观察，不想被打扰 | `somatic_only` | 0 |
| **绝大多数人（默认）** | `morning_epiphany` | 0 后台 LLM；点火时 brief 多 ≤280 B |
| 本机有 Ollama/MLX，想让本体自己“想一想” | `local_subconscious` | 0 云端 Token，成本≈电费 |
| 愿意给预算，让它深度反思 | `active_monologue` | 日预算 16000、单次 ≤4000，超支自动降级 |

建议路径：先用默认跑一周，看 `body awaken status` 里 F(t) 的分布，再决定是否升档。**不要一上来就开 `active_monologue`**：在没有真实失调信号的库里，再强的模型也只是在“反刍”。

配置位于 `[consciousness]`（完整字段见 [config.example.toml](../../config.example.toml)）：

```toml
[consciousness]
enabled = true
mode = "morning_epiphany"
ignition_threshold = 72.0
```

## 3. 五分钟上手（可复现）

```bash
# 0. 准备隔离目录与最小配置（避免污染真实 ~/.agent-body）
T=$(mktemp -d); mkdir -p $T/ws/work $T/ws/tmp
cat > $T/config.toml <<EOF
data_dir = "$T/data"
db_path = "$T/data/body.db"
[workspace]
base_dir = "$T/ws"
roots = ["$T/ws/work"]
[web]
enabled = false
[annotation]
enabled = false
EOF
agent-body --config $T/config.toml init --profile core
```

**① 看状态**——静息库里 F(t) 很低，本体保持沉默：

```text
$ agent-body --config $T/config.toml body awaken status
🧠 DMN 意识觉醒与自动逆熵 [mode=morning_epiphany | effective=morning_epiphany | enabled=true]
  • 自由能 F(t) = 4.4 / θ=72.0 (ignited=false) | 失调=9.2 摩擦=0.0 灵性=0.0 反刍阻尼=0.0
  • 24h 预算: 0 / 16000 tok | 结晶=0 | 反刍隔离=0 | 累计 ΔF=0.0
```

**② 脉冲演练**——不花 Token、不点火：

```text
$ agent-body --config $T/config.toml body awaken pulse --dry-run true
⚡ DMN 脉动 [dry_run=true | outcome=no_spark_resting]: F 4.4 -> 4.4 (ΔF=0.0, Tier0=0)
  • 宿主稳态均衡，无牵强火花，保持 0-Token DMN 静息潜伏
```

没有冲动时直接 `body awaken run` 会被明确拒绝（而不是悄悄烧 Token）：`Error: NO_ACTIVE_IMPULSE`。

**③ 看驱动**——三个示例驱动均经 SHA-256 验签：

```text
$ agent-body --config $T/config.toml body awaken drivers
  • claude_headless    [cloud_cli | SHA256_OK] Claude Headless Monologue (1.0.0)
  • hermes_cli         [local_cli | SHA256_OK] Hermes CLI Subconscious (1.0.0)
  • ollama_local       [local | SHA256_OK] Ollama Local Subconscious (1.0.0)
```

**④ 看门禁**——提交一条没有真实锚点的“顿悟”，被判为反刍：

```text
$ agent-body --config $T/config.toml body awaken settle --impulse-id imp-none \
    --summary "我觉得记忆需要整理一下会更好" --evidence-ref mem:not-exist --dry-run
🧭 传出副本结案 [quarantined_rumination | accepted=false | dry_run=true]: 无有效宿主实证锚点 (verified_refs=0)，判定为无锚点反刍空想，拒绝污染长期记忆并进入冷却隔离
```

**⑤ 看信任模型**——篡改驱动入口文件，哈希不符即 Fail-Closed：

```text
$ echo "# x" >> drivers/ollama_local/run.py     # 篡改
$ agent-body ... body awaken drivers
  • ollama_local       [local | SHA256_MISMATCH] Ollama Local Subconscious (1.0.0)
$ agent-body ... body awaken run --driver ollama_local --dry-run
Error: SHA256_MISMATCH: 驱动 `ollama_local` 入口哈希校验失败 (expected=2582ed214606, actual=d789a242342b)
```

> 正当修改驱动后，用 `sha256sum examples/awaken_drivers/<driver_id>/run.py` 重算，更新该目录 `awaken_driver.toml` 里的 `entrypoint_sha256`。

## 4. 如何读 F(t)：哪些信号会让它“坐不住”

F(t) = 0.48·失调 + 0.34·摩擦 + 0.18·灵感 − 反刍惩罚。

| 想让 F 下降，你该做的 | 对应分项 |
|---|---|
| 处理掉 `body_state` 里暴露的**记忆冲突**（同一 `conflict_key` 的矛盾事实） | 失调 |
| 修掉反熵审计发现的缺陷，恢复稳态评分 | 失调 |
| 解决反复失败 / 回顾里标记为 gap、miss、regressed 的问题 | 摩擦 |

几点经验：

- **单个冲突不会点火**（约 15 分），默认需要多信号叠加才到 72。如果你觉得“该响不响”，先查 `status` 里各分项，而不是直接调低阈值。
- **灵感分项宁缺毋滥**：没有真实的跨类型记忆交汇时严格为 0，不会凑数。
- 调阈值是最后手段；调之前用 `body awaken stream --limit 20` 回看近期脉冲分布。

## 5. 外部大脑怎么接：结案流程

当 brief 里出现晨间顿悟脉冲（或你手动 `pulse` 得到冲动 ID），由外部大脑（或示例驱动）产出提案，再结案：

```bash
agent-body body awaken settle --impulse-id <ID> \
  --summary "合并两条矛盾的端口约定，以 mem:… 为准" \
  --evidence-ref mem:<真实记忆ID> --evidence-ref retro:<真实事件ID> \
  --resolve-conflict <冲突ID>
```

结案的判定见规约 §3.5。落地时把握三点：

1. `--evidence-ref` 必须是**库里真实存在**的对象；编一个 ID 不会通过，只会换来 72h 冷却。
2. 想**结晶**，要么让自由能真实下降（ΔF>0.5，例如用 `--resolve-conflict` 关掉真实冲突），要么给出 ≥2 个真实锚点，且摘要 ≤600 字。长篇散文即使锚点都真也可能被判为反刍。
3. 先 `--dry-run` 看判定，再正式提交。

## 6. 观测与告警

| 观测面 | 怎么看 |
|---|---|
| 事件流 | `agent-body body awaken stream --limit 20`（脉动 / 点火 / 晨间顿悟 / 结晶 / 反刍隔离） |
| Prometheus | `agent_body_consciousness_ignitions_total`、`…_crystals_settled_total`、`…_rumination_blocked_total`、`…_tokens_spent_total`、`agent_body_awaken_driver_runs_total` |
| WebUI | 顶栏觉醒徽标；`#view-body` 的 DMN 工作台；`#view-demo` 第 8 幕 |
| 记分卡 | Scorecard #27 只认真实事件，防止“功能挂着没人用”的虚胖 |

**健康画像**的参考判断（经验值，非定律）：点火次数应明显少于脉冲次数；结晶数 ≥ 反刍隔离数；`tokens_spent` 始终低于日预算。若反刍隔离持续高于结晶，说明提案质量或锚点来源有问题，应先回到驱动与提示词，而非放宽门禁。

## 7. 常见问题

| 现象 | 可能原因 | 处置 |
|---|---|---|
| 一直不点火 | 库里确实没有足够失调信号 | 这是好事；必要时看 `status` 分项 |
| `NO_ACTIVE_IMPULSE` | 当前没有待处理冲动 | 先 `pulse`；F<θ 时本就不该运行驱动 |
| `SHA256_MISMATCH` | 驱动被改/哈希未更新 | 核实改动后重新钉扎；不要关闭 `require_sha256_pin` |
| 总被判 `quarantined_rumination` | 锚点不真实 / 冗长散文 / 命中注入 | 使用 `--dry-run` 看原因；检查驱动输出 |
| 想完全关闭 | — | `[consciousness] enabled = false` |

## 8. 反模式

- 为了“看它动起来”把阈值调到很低：结果是持续的伪觉醒，成本与噪声同涨。
- 让驱动直接写库：协议里驱动只产出提案，入库权只在 Core 验真之后。
- 把 `active_monologue` 当默认：它是带预算的高级档，不是更“聪明”的档。
- 关掉 SHA-256 钉扎图省事：等于允许任意可执行文件拿到你的记忆上下文。
