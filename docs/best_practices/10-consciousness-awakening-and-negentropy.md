# 最佳实践 10：意识觉醒与自动逆熵（RFC 42 v3.0）——从 0 Token 起步，让本体学会“连续内观与可证伪对账”

> **适用对象**：希望 Agent 本体在无人催促时自己识别“记忆冲突 / 重复踩坑 / 正交误报隔离”，且绝不因后台空转烧钱或污染记忆库的开发者与平台工程师。
> **前置阅读**：[思想篇](../idea_doc/06-consciousness-awakening-and-negentropy-philosophy.md) · [设计规约](../design_doc/42-consciousness-awakening-and-autonomous-negentropy-spec.md)
> **实证口径**：下文命令与返回结构对齐本机真实二进制（建议使用独立临时目录演练，不触碰日常 `~/.agent-body/`）。

---

## 1. 一眼看懂：它替你解决什么，不替你吹什么

它是**预测误差驱动的三网耦合对账机制**：
1. **DMN 静息传感**免费计算自由能 $F(t)$；
2. **SN 突显网络**对比变构稳态阈值 $\theta_{\text{eff}}(t)$ 并锁定主导通道（冲突对账 / 摩擦复盘 / 跨域涌现 / 躯体自愈），抽取 $\le 4\,\text{KiB}$ 脱敏证据卡片；
3. **双闭环消解**：要么你在日常工作中顺手修掉了失调（内感受检测到 $\Delta F \ge 4.0$ 自动 **0 Token** 结案），要么由外置驱动提交实证提案经**传出副本三道闸门**核验后结晶入库。

它**不是**定时写鸡汤日记的 Cron，更不宣称产生主观意识体验。

![觉醒四级能效档位与三道防反刍闸门](svg/bp10-consciousness-modes-and-antirepeat.svg)

---

## 2. 选档位：90% 场景直接用默认档

| 你的场景 | 推荐 `mode` | 额外 Token 成本 |
|---|---|---|
| 纯监控躯体自由能与 Tier-0 反射自愈，不想在简报里看到任何提醒 | `somatic_only` | **0** |
| **绝大多数日常研发与生产环境（默认）** | `morning_epiphany` | **0 后台 LLM**；仅在越阈时于下次 `body_brief` 搭载 $\le 280\,\text{B}$ 脉冲，解决后 0-tok 自动闭环 |
| 本机装了 Ollama / Hermes CLI，希望本地小模型先读水合证据卡给出对账草案 | `local_subconscious` | **0 云端 Token**（仅本机算力） |
| 关键知识库允许少量预算做单轮深度对账 | `active_monologue` | 日限 `16000` tok、单次 $\le 4000$ tok，超支或连发 2 次反刍**自动降级**回 `morning_epiphany` |

---

## 3. 五分钟隔离沙盒复现实验

```bash
# 0. 创建隔离沙盒配置（零污染真实环境）
T=$(mktemp -d); mkdir -p "$T/ws/work" "$T/ws/tmp"
cat > "$T/config.toml" <<EOF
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
agent-body --config "$T/config.toml" init --profile core
```

**① 查看三网状态与变构阈值**——新库无失调，$\Delta\theta = +0.0$，处于 `dmn_resting / homeostatic_calm`：

```text
$ agent-body --config "$T/config.toml" body awaken status
🧠 意识觉醒与自动逆熵 [mode=morning_epiphany | effective=morning_epiphany | net=dmn_resting | channel=homeostatic_calm]
  • 自由能 F(t) = 4.4 / θ_eff=72.0 (base=72.0, Δθ=+0.0, ignited=false) | 失调=9.2 摩擦=0.0 灵性=0.0 反刍阻尼=0.0
  • 24h 预算: 0 / 16000 tok | 结晶=0 (内感受0-tok自动闭环=0) | 开环脉冲=0 | 反刍隔离=0 | 累计 ΔF=0.0
```

**② 跑一次 0-Token 脉动**——未越过 $\theta_{\text{eff}}$，绝不虚构火花：

```text
$ agent-body --config "$T/config.toml" body awaken pulse --dry-run
⚡ 三网脉动 [dry_run=true | outcome=no_spark_resting | net=dmn_resting | ch=homeostatic_calm]: F 4.4 -> 4.4 (ΔF=0.0, Tier0=0, 内感受自动闭环=0)
  • 宿主稳态均衡，无牵强火花，保持 0-Token DMN 静息潜伏
```

**③ 核验外置驱动清单（v3.0 连续内观与假设签发驱动）**——全部通过恒定时间 SHA-256 钉扎验签：

```text
$ agent-body --config "$T/config.toml" body awaken drivers
  • claude_headless    [cloud_cli | SHA256_OK] Claude Headless Monologue (3.0.0)
  • hermes_cli         [local_cli | SHA256_OK] Hermes CLI Subconscious (3.0.0)
  • ollama_local       [local | SHA256_OK] Ollama Local Subconscious (3.0.0)
```

**④ 验证反反刍门禁**——拿不出宿主真锚点的空想直接被判 `quarantined_rumination`：

```text
$ agent-body --config "$T/config.toml" body awaken settle --impulse-id imp-none \
    --summary "我觉得系统最近应该多做一些跨模块反思总结" --evidence-ref mem:not-exist --dry-run
🧭 传出副本结案 [quarantined_rumination | accepted=false | dry_run=true]: 无有效宿主实证锚点 (verified_refs=0)，判定为无锚点反刍空想，拒绝污染长期记忆并进入冷却隔离
```

**⑤ 一键体验完整双闭环沙盒剧场（含正交决策无损解绑）**：

```bash
agent-body demo run scene-8
# 测试完毕随手清理临时目录
rm -rf "$T"
```

---

## 4. 实战高频场景：两种截然不同的“记忆冲突”怎么收口？

在长期运行后，`body awaken status` 的 `水合实证卡片预览` 通常会暴露两类记忆冲突，切忌一刀切：

### 场景 A：同键陈旧副本冲突（一真一旧，归档旧副本并签发可证伪假设）
例如旧记录写着 `deploy.port=9901`，现网实证已是 `deploy.port=8756`（两者共享 `conflict:deploy.port` 标签）：

```bash
agent-body body awaken settle --impulse-id <IMP_ID> \
  --summary "核验现网监听配置，保留 8756 真相并归档 9901 临时副本" \
  --evidence-ref mem:<保留记忆ID> \
  --resolve-conflict <待归档旧记忆ID或conflict:deploy.port> \
  --prediction "zero_conflicts:deploy.port" \
  --dry-run false
```
> v3.0 会在归档旧副本、清扫孤儿 `contradiction_refs` 的同时，登记 `zero_conflicts:deploy.port` 前向假设；日后若同键再次写出两条活跃副本，下一次脉动立即判 `falsified` 并抬高摩擦/惊奇张力 `+18.0`。

### 场景 B：跨领域正交决策误报隔离（两条都对，无损双活并存）
例如一条是“记忆写入证据分级（RFC 27）”，另一条是“意识觉醒反反刍门禁（RFC 42）”，因共享高频治理词汇被互相标了 `contradiction_refs`，但两条都是现行有效规约：

```bash
agent-body body awaken settle --impulse-id <IMP_ID> \
  --summary "核验两条架构决策分属记忆写入边界与意识门禁，正交并存无冲突" \
  --evidence-ref mem:<MEM_A_ID> --evidence-ref mem:<MEM_B_ID> \
  --resolve-conflict coexist:<MEM_A_ID>:<MEM_B_ID> \
  --prediction "memory_pair_unlinked:<MEM_A_ID>:<MEM_B_ID>" \
  --dry-run false
```
> `coexist:A:B` 会核验双方确有隔离指针后无损剥离误报关联，**两条活跃记忆均不会被归档**，且全量留痕于 `audit_logs`。

### 场景 C：摩擦报错复盘预防结晶（`retro:*` 闭环）
当近 72h 某类工具或验证门禁报错拉高了摩擦张力时，可引用 `retro:<event_id>` 结晶防复发准则：

```bash
agent-body body awaken settle --impulse-id <IMP_ID> \
  --summary "定位 cargo_test 门禁报错根因并沉淀防复发步骤" \
  --evidence-ref retro:<RETRO_EVENT_ID> \
  --note "先跑锁定单测再执行全量门禁" \
  --prediction "no_friction_recurrence:cargo_test" \
  --dry-run false
```
> 结晶记忆自动打上 `dmn:prevention` 标签，且已结案的 `retro:<event_id>` 不再虚占活跃摩擦张力；也可以直接在 WebUI `#view-body` 的 **交互式结算工作台（`#dmn-settle-box`）** 中一键填入 `coexist:` / 归档键并提交。

---

## 5. 什么时候甚至不用手动 `settle`？（内感受 0-Token 自动闭环）

在默认的 `morning_epiphany` 模式下，当你在开工简报里看到那条 $\le 280\,\text{B}$ 的晨间顿悟后，直接按正常流程修掉代码缺陷或更新记忆即可。只要宿主自由能回落到 $\theta_{\text{eff}}$ 以下且相比点火时下降 $\Delta F \ge 4.0$，Daemon 或下一次 `body awaken pulse --dry-run false` 会自动将该开环脉冲结案为 `interoceptive_auto` 结晶（`0 Token`），账本与记分卡 `#27` 自动闭环。

---

## 6. 运维红线与反模式清单

- **别误以为开了 `local_subconscious` 就会在 Daemon 悄悄外调**：`auto_dispatch_in_daemon` 默认 `false`，需要显式开启后后台周期才会拉起已钉扎驱动。
- **别把 `ignition_threshold` 调到 15 以下**：低阈值只会制造高频噪声；即便有变构阈值 `+12.0` 自动脱敏兜底，也不如保持 `72.0` 默认高信噪比。
- **别关 `require_sha256_pin`**：水合上下文虽然经过了 `SecretRedactor` 脱敏，但依然承载核心架构摘要；修改 `run.py` 后老老实实跑 `sha256sum` 更新 `awaken_driver.toml`。
- **别让外部脚本直连 `body.db` 写表**：一切逆熵动作走 `body awaken settle` 或 `awaken_driver.v1` 回流，把最后一道防幻觉闸门留在 Rust Core 里。
