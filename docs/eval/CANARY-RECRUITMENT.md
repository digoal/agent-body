# Agent Body 30 天外部真实开发者 Canary 招募公告（`R7-T5`）

> 适用发布版本：**`v1.2.7`**（或 `v1.2.4+` / `main` 源码构建版）已包含完整 `shell_guard` 护栏、FTS5 鲁棒化、镜像安装加速、`init --out-dir` 归一化、工作区胶囊隔离、可逆 `uninstall`、子代理接力防撞修复及只读记忆摘要 `memory digest`；早期 `v1.2.3` 仅含基础护栏，外部试用请直接安装最新 **`v1.2.7`** Release 或源码构建 `main`。  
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
# 1. 一行命令下载签名 Release + SHA-256 校验安装到 ~/.local/bin（无需 Rust）
curl -fsSL https://raw.githubusercontent.com/digoal/agent-body/main/scripts/install.sh | sh
# （可选：若国内下载较慢，可仅对 tarball 走镜像加速；.sha256 仍直连 GitHub 校验）
# AGENT_BODY_MIRROR=https://gh-proxy.com/ curl -fsSL https://raw.githubusercontent.com/digoal/agent-body/main/scripts/install.sh | sh
# 如需从源码编译最新版（v1.2.7 Release 已内置完整 shell_guard 护栏、工作区胶囊隔离与 memory digest），可执行 `make install`
agent-body --version
agent-body preflight

# 2. 在你的真实研发仓库执行冷启动初始化与感知
#    默认不传 `--out-dir` 时仅写入 `~/.agent-body/`，不会生成项目内文件或侵入 Git 工作区；
#    如需在当前仓库根目录生成客户端 Hook（如 CLAUDE.md / .claude/settings.json / .ripgreprc），请显式追加 `--out-dir .`
cd /path/to/your-repo
agent-body init --profile core --client claude --out-dir .
agent-body body manifest
```

> **安全、档位边界与退出保障**：
> - `--out-dir <repo-root>` 语义为**项目根目录**（不要传 `.claude` 子目录）；若仓库内已存在 `CLAUDE.md` / `AGENTS.md` / `.cursorrules` / `.claude/settings.json` / `.cursor/hooks.json` / `.ripgreprc`，`init` / `hooks generate` 会采用**标记区块（`<!-- agent-body:begin --> ... <!-- agent-body:end -->`）与 JSON `hooks` 键非破坏式合并**，保留原有团队规则、权限与自有 Hook；非托管的 `.git/hooks/post-commit` 会自动跳过并提示冲突（仅在显式追加 `--force` 时先创建 `.agent-body.bak.*` 备份再覆盖）。
> - `core` 档位（10 个工具，Schema `< 3.5 KB`，实测 `3,485 B`）已内置 `body_brief` / `body_memory_search` 的 `include_receipt`、记忆修订 `body_memory_add`（`supersedes_id`/`expected_version`）与 `body_state` 的 `handoff_save`/`handoff_resume`（注意 `body_state` 的 `retire_id`/`history_id` 修订审计动作归属 `--profile dev/full` 或 CLI `agent-body memory audit`）。
> - L2 高风险写操作默认 Fail-Closed；需要可逆卸载时，一条命令即可无损剥离托管区块并保留用户原有规则：
>   - 若仓库生成过项目级 Hook：`agent-body uninstall --out-dir . --purge-data`（可先加 `--dry-run` 预览）；
>   - 若仅全局初始化过：`agent-body uninstall --purge-data`；随后建议移除对应编辑器里的 MCP 配置项（`~/.claude.json`、`<repo>/.mcp.json`、`~/.codex/config.toml`、`~/.cursor/mcp.json` 或 `~/.gemini/antigravity/mcp_config.json`）。已清除 `~/.agent-body/` 后，即使客户端仍启动已注册的 `agent-body mcp`、旧 Hook `hooks bridge` 或其他 CLI 入口，均不会重建 `~/.agent-body/`（MCP 仅返回空工具清单、Hook 静默透传放行）。

---

## 三、需要你做什么？（轻负担、真实优先）

1. **真实日用 5+ 天**：不需要为了评测刻意编造玩具题目，只需在你日常的多天连续研发仓库里自然使用（尤其是隔夜续开发时的 CLI `agent-body body handoff` / `agent-body body resume` 或 MCP `body_state` 的 `handoff_save` / `handoff_resume` 动作——注意**每个接力胶囊设计为单大脑一次性接管**，已消费后再拉取会返回 `already_resumed_by` 提示、带证据链与 CAS 版本保护的记忆修订 `memory add --supersedes` / `memory audit --history-id`、按需脱敏召回自证 `memory search --receipt` 与协作锁/端口检查）。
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

We are looking for **3–5 external developers** to field-test **Agent Body (`v1.2.7`)** on a real, multi-day repository for **5–30 days** using the slim `--profile core` (10 MCP tools).

- **Honest scope**: Verified gains are concentrated in **cross-session / repeated-context workflows** (`Track 3`: `-47.28%` `cache_inclusive` median tokens, `-33.33%` fewer turns, `0` cross-scope leaks). **Not** for one-shot cold-start prompts (`Track 1`: `+1.11%`). Pooled `uncached` reduction (`-19.29%`) is currently under joint investigation in [`track3-uncached-gap-analysis.md`](track3-uncached-gap-analysis.md).
- **Onboarding & Feedback**: Follow [`CANARY-30D.md`](CANARY-30D.md) (`< 5 min`, zero destructive host changes) and submit redacted reports via [`.github/ISSUE_TEMPLATE/canary_feedback.yml`](../../.github/ISSUE_TEMPLATE/canary_feedback.yml).
