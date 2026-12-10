# Agent Body 30 天外部真实开发者 Canary 招募公告（`R7-T5`）

> 适用发布版本：建议使用最新签名版 **`v1.2.3`**（包含一键安装器、`agent-body init` 零猜测冷启动，以及基于 `v1.2.2` `R7-2` 净减 `12,248` 行遗留代码、M1 Fail-Closed 策略与 DNS 校验基底）或源码编译版。  
> 核心协议与验收门槛详见：[`CANARY-30D.md`](CANARY-30D.md)

---

## 一、诚实开场：我们正在招募谁？解决什么真实痛点？

Agent Body 是一个跑在你自己电脑/工作站上的**单二进制“宿主机具身底座”**（脑体分离：LLM/IDE 是大脑，`agent-body` 是永驻本机的记忆、锁与审计控制面）。

经过 `v1.2.0` 与 `v1.2.1` 内部 68 组配对评测与 R7 复盘，我们**先说清楚适合与不适合的场景，绝不画饼**：

- **已验证成立的场景（你最可能受益）**：
  - **跨天、多轮交接、重复上下文的工程仓库（`Track 3`）**：当你在 Claude Code / Antigravity / Cursor / Codex 之间切换或隔天续做同一个复杂项目时，实测 `cache_inclusive` 总 Token 中位下降 **`-47.28%`**、交互轮次下降 **`-33.33%`**（`6 -> 4` 轮）、延迟下降 **`-22.44%`**、跨作用域隔离 **0 串库泄漏**。
  - **多 Agent 并发写冲突与高风险动作护栏**：需要持久化目录互斥锁（`fencing_token`）、端口防撞及 L2 写前带外审批（`approval_token`）与审计轨迹的本地研发环境。
- **明确不承诺立竿见影省 Token 的场景**：
  - **单次一次性冷启动杂题（`Track 1`）**：实测 `uncached` 中位 `+1.11%`（仅持平冷启动税），**不要**指望安装后跑一次性问答就能自动降本。
  - **仅按“未缓存新增 Token（`uncached`）”单口径考核的纯新会话**：当前内部基线 `uncached` 分模型降幅为 `-26.36%~-27.36%`（pooled `-19.29%`），尚未稳定击穿 `-30%` 红线——这也是本次 30 天外部 Canary 重点联合实证与排查的问题（见 [`track3-uncached-gap-analysis.md`](track3-uncached-gap-analysis.md)）。

**招募画像**：希望找 **3–5 位非作者本人的真实开发者**，在自己正在维护的真实代码库上**连续使用 5 天以上**（最多 30 天），给出不加修饰的真实反馈——无论好坏、摩擦、Bug 或中途弃用原因，我们同等欢迎。

---

## 二、5 分钟极速上手（零宿主机破坏，随时可卸）

详细步骤见 [`CANARY-30D.md`](CANARY-30D.md)，核心只需三步：

```bash
# 1. 一行命令下载签名 Release + SHA-256 校验安装到 ~/.local/bin（无需 Rust；也可 `make install` 从源码编译）
curl -fsSL https://raw.githubusercontent.com/digoal/agent-body/main/scripts/install.sh | sh
agent-body --version
agent-body preflight

# 2. 在你的真实研发仓库执行冷启动初始化与感知（默认 `--profile core`，仅暴露 10 个轻量 MCP 工具；传 `--client <claude|codex|cursor|agy|hermes>` 会顺带打印即插即用的 MCP 配置片段与生成 Hook）
cd /path/to/your-repo
agent-body init --profile core --client claude
agent-body body manifest
```

> **安全、档位边界与退出保障**：`core` 档位（Schema `< 3.5 KB`）已内置 `include_receipt` 与 `body_memory_add` 的 `supersedes_id`/`expected_version`；若需在 MCP 侧调用 `body_state` 的 `memory_retire`/`memory_history` 修订动作，请用 `agent-body init --profile dev`（CLI 侧随时可用 `agent-body memory retire` / `agent-body memory audit --history-id`）。所有状态默认落盘在用户目录 `~/.agent-body/`（不侵入你的 Git 工作区），L2 高风险写操作默认 Fail-Closed；若体验不适，可直接停用 MCP 配置并删除本地数据目录，零残留回退。

---

## 三、需要你做什么？（轻负担、真实优先）

1. **真实日用 5+ 天**：不需要为了评测刻意编造玩具题目，只需在你日常的多天连续研发仓库里自然使用（尤其是隔夜续开发时的 `handoff_save` / `handoff_resume`、带证据链与 CAS 版本保护的记忆修订 `memory add --supersedes` / `memory audit --history-id`、按需脱敏召回自证 `memory search --receipt` 与协作锁/端口检查）。
   - 如果想核验本体每次给你注入了什么、淘汰了什么，可以直接跑 `--receipt` 或 `memory audit --history-id <id>` 查看脱敏因果回执与修订演进链。
2. **（可选）贡献一组配对 A/B 账本**：如果你有兴趣对照 [`track3_cross_session.json`](../../tests/real_tasks/track3_cross_session.json) 跑量化对比，请同时上报 **`cache_inclusive` 与 `uncached`** 双口径（参考 [`docs/eval/README.md`](README.md) 中的 `real_task_eval.py` 命令）。
3. **提交真实回执（必须脱敏）**：
   - 可运行只读辅助命令一键生成脱敏 Issue 草稿（自动汇总平台、版本号、只读 `preflight` 计数与可选双口径评测摘要）：
     `python3 scripts/canary_feedback_tally.py draft --client claude-code --profile core --days 7`
   - 提交前确认已抹除 API Key、Token、内网 IP/域名与公司私有源码片段；
   - 通过 GitHub Issue 模板 **[`Canary Feedback (30-Day Field Trial)`](../../.github/ISSUE_TEMPLATE/canary_feedback.yml)** 提交你的 5–30 天真实感受（哪怕是“第 2 天因为某功能太难用放弃了”，对我们同样是最高价值的信号）。

---

## 四、30 天 Go / Pivot 公开承诺

本次外测严格受路线图 [`roadmap-endgame-m0-m4.md`](../src_doc/roadmap-endgame-m0-m4.md) 止损红线约束：

- **达标继续（Go）**：30 天内获得 `>= 3` 位外部真实开发者完成 `>= 5` 天真实使用与有效回执，再结合外部反馈决定是否推进 M3 生态扩展与 `Track 3` 预算优化合入；
- **不达标诚实收窄（Pivot）**：若 30 天内外部真实留存不足或反馈证实仅特定桌面流水线可用，项目将停止铺大摊子，正式转轨定位于**个人与小团队工作站轻量套件**并收紧对外发行承诺。

---

## English TL;DR (Call for 30-Day External Canary Testers)

We are looking for **3–5 external developers** to field-test **Agent Body (`v1.2.3`)** on a real, multi-day repository for **5–30 days** using the slim `--profile core` (10 MCP tools).

- **Honest scope**: Verified gains are concentrated in **cross-session / repeated-context workflows** (`Track 3`: `-47.28%` `cache_inclusive` median tokens, `-33.33%` fewer turns, `0` cross-scope leaks). **Not** for one-shot cold-start prompts (`Track 1`: `+1.11%`). Pooled `uncached` reduction (`-19.29%`) is currently under joint investigation in [`track3-uncached-gap-analysis.md`](track3-uncached-gap-analysis.md).
- **Onboarding & Feedback**: Follow [`CANARY-30D.md`](CANARY-30D.md) (`< 5 min`, zero destructive host changes) and submit redacted reports via [`.github/ISSUE_TEMPLATE/canary_feedback.yml`](../../.github/ISSUE_TEMPLATE/canary_feedback.yml).
