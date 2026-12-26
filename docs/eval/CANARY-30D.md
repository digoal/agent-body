# Agent Body 30 天外部 Canary 外测协议（`R7-T5`）

> 目标：在作者宿主机之外，向真实开发者开放并收集连续 5–30 天的实际工程使用反馈，重点验证 **Track 3（跨会话/重复上下文工作流）** 的开箱收益与运维摩擦，并严格执行项目止损红线。GitHub Releases 预编译版（`install.sh` 默认安装）与 `main` 已统一对齐至 **`v1.4.2`**（包含 RFC 24 MCP Gateway 与 `[[gateway.secret_bindings]]`、Opt-In Shell Shim、SQLite `fact_key` 写穿 superseded、混合检索 2-Hop 稀疏 PPR 与 `Stop` 接力胶囊口语/状态问询过滤，详见 [`v1.4.2.md`](../releases/v1.4.2.md)）；下方 A/B 基线数据严格保留自 `v1.2.0` GA 68 组可复现归档。

---

## 1. 适用范围与定位聚焦

根据 [`v1.2.0-ga-summary.md`](v1.2.0-ga-summary.md) 的诚实双口径基线：

- **成立场景**：跨会话、多轮交接、重复上下文项目（Track 3，`cache_inclusive` 中位下降 `-47.28%`，中位交互轮次 `-33.33%`）。
- **非目标场景**：单次一次性冷启动杂题（Track 1 仅测平冷启动税 `+1.11%`，不承诺立竿见影降本）。
- **推荐默认配置**：保持 MCP Profile 为 `core`（10 个工具，精简上下文占用），L2 高风险写操作默认 Fail-Closed（仅允许带外签发的一次性 `approval_token`）。

---

## 2. 快速接入（< 5 分钟）

### 步骤 A：安装与预检

```bash
# 方式 1：一行命令下载签名 Release（`v1.4.2` 预编译包）+ SHA-256 校验，并默认自动执行 `agent-body init --profile core` 创建 `~/.agent-body/`（仅装二进制请在 sh 后加 `-s -- --no-init`；无需 Rust 工具链；国内可将 AGENT_BODY_MIRROR=https://gh-proxy.com/ 传给管道右侧的 sh 仅加速 tarball，校验仍直连 GitHub，如：`curl -fsSL https://raw.githubusercontent.com/digoal/agent-body/main/scripts/install.sh | AGENT_BODY_MIRROR=https://gh-proxy.com/ sh`）
# 注意：若由已接入 agent-body 的受控 Agent 代为执行，`curl | sh` 会触发 shell_guard 拦截，请先下载再审查执行
curl -fsSL https://raw.githubusercontent.com/digoal/agent-body/main/scripts/install.sh | sh
# 可先干跑预览：
# curl -fsSL https://raw.githubusercontent.com/digoal/agent-body/main/scripts/install.sh | sh -s -- --dry-run
# 提示：步骤 A 若已自动完成全局初始化，步骤 B 的 `init --out-dir .` 主要用于补充项目级 Hook 与打印客户端 MCP 配置片段。

# 方式 2（从源码构建安装，需先克隆仓库并安装 Rust >= 1.89；`make install` 会执行 release 编译与全套基准门禁）
git clone --depth 1 https://github.com/digoal/agent-body.git && cd agent-body && make install
export PATH="$HOME/.local/bin:$PATH"   # 若提示 agent-body: command not found，请写入 ~/.bashrc / ~/.zshrc
agent-body --version
agent-body preflight
```

### 步骤 B：在个人/团队仓库初始化并对接 MCP 客户端

```bash
cd /path/to/your-project
# 1. 初始化：默认仅写 ~/.agent-body/（不侵入 Git 工作区）；附加 --out-dir . 才会在项目根目录生成 Hook 文件（Claude Code Hook 写入个人本地 .claude/settings.local.json，不改动团队共享 .claude/settings.json；--out-dir 传项目根目录而非 .claude）
agent-body init --profile core --client claude --out-dir .
# 2. 可选：冷启动建档并确认本体感知正常（跳过 scan 时 body vitals 初始会提示 sensory cold/degraded）
agent-body asset scan .
agent-body body manifest
# 3. 接入 MCP 到客户端并验证（`init` 仅打印片段，不会自动改写客户端全局 MCP 配置；其他客户端路径见 docs/manual/04-mcp-integration.md）
#    运行 `claude mcp add agent-body -- "$(which agent-body)" mcp`，或将 init 打印的含绝对路径片段写入 ~/.claude.json / <repo>/.mcp.json
#    重启客户端后运行 `/mcp` 或让模型列出工具，确认 `body_brief` 等 10 个工具已上线
# 4. 可选：生成人类可读的只读记忆摘要账本 (.agent-body/memory-digest.md，建议加入 .gitignore)
agent-body memory digest
```

> 档位与命令边界说明：
> - `core` 档位（10 个核心 MCP 工具，紧凑 `inputSchema` JSON 数组 `[t["inputSchema"]...]` 为 `2,828 B`［逐工具 `inputSchema` 字节和 `2,817 B`，差 `11 B` 为 `[]` 与 9 个逗号］/ `tools_schema` `3,589 B` / MCP `tools/list` 实测 `tools` 数组 `3,589 B`、`result` `3,599 B`、完整响应 `3,633 B`；可复现单行测量命令见 [`04-mcp-integration.md`](../manual/04-mcp-integration.md)）已包含 `body_brief` / `body_memory_search` 的 `include_receipt`、`body_memory_add` 的 `supersedes_id` / `expected_version`，以及 `body_state` 的 `handoff_save` / `handoff_resume`（对应 CLI `agent-body body handoff` / `agent-body body resume`）。全档位矩阵见 [`04-mcp-integration.md`](../manual/04-mcp-integration.md)。
> - 若需记忆显式退役与演进链追溯：CLI 使用 `agent-body memory audit --retire-id <id>` / `agent-body memory audit --history-id <id>`（任意档位可用）；MCP 侧工具为 `body_memory_audit`（需切换至 `--profile full`）。
> - 接力胶囊为**单大脑一次性接管**：首个大脑调用 `handoff_resume` 消费后，后续大脑拉取将看到 `already_resumed_by` 提示，避免双大脑并发续写冲突。
> - 团队仓库注意：`.claude/settings.local.json` 与 `.claude/hooks/` 含本机绝对路径及个人桥接脚本，建议连同 `.agent-body/` 一并加入 `.gitignore`（切勿提交到团队仓库）；若需让 `rg` 加载仓库 `.ripgreprc`，请设置 `export RIPGREP_CONFIG_PATH="<repo>/.ripgreprc"`；若仓库已跟踪 `CLAUDE.md` / `.ripgreprc`，提交前请先用 `git diff` 确认托管区块是否需要保留（或按需加入 `.gitignore`）。需要回退卸载时运行 `agent-body uninstall --out-dir . --purge-data`（可先 `--dry-run` 预览，仅剥离 `agent-body` 托管区块与桥接条目，不误删已有规则）并按提示移除客户端 MCP 配置（`claude mcp remove agent-body`、`~/.claude.json`、`<repo>/.mcp.json`、`~/.codex/config.toml`、`~/.cursor/mcp.json`、`~/.gemini/config/mcp_config.json` (AGY CLI) / `~/.gemini/antigravity/mcp_config.json` (IDE)），零宿主机破坏且即使旧 Hook、`agent-body mcp` 或其他 CLI 入口在清理后仍被触发，也不会重建 `~/.agent-body/`。

---

## 3. 真实使用与可选 A/B 采样

外部试用者无需搭建复杂 Harness，正常在常用仓库中跨 5 天以上完成日常研发任务（代码检索、Bug 修复、跨会话交接 `handoff_save` / `handoff_resume`、记忆沉淀 `body_memory_add`）即可。

若愿意提交量化配对数据（以 `Track 3` 重复上下文场景为主，**需克隆本仓库源码**），可用仓内脚本分别采集 `control`（不挂 `agent-body` MCP）与 `treatment`（挂载 `agent-body` MCP）两臂并如实同时汇报 `cache_inclusive` 与 `uncached` 口径：

1. **克隆仓库**：`git clone --depth 1 https://github.com/digoal/agent-body.git && cd agent-body`
2. **采集与记录**：同一任务、同一模型分别跑一次 `control` 与一次 `treatment`，从客户端用量面板或导出日志读取未缓存输入/输出 Token（`--tokens`）、缓存命中 Token（`--cache-read-tokens`）与耗时（`--latency-ms`），先写入配对记录（自定义任务可参照 `tests/real_tasks/track3_cross_session.json` 自建 `--task-manifest`）：
   ```bash
   python3 scripts/real_task_eval.py record \
     --task-manifest tests/real_tasks/track3_cross_session.json \
     --arm control --task-id cs-01 --model <model> --client <client> --repeat 1 \
     --success --tokens 30000 --cache-read-tokens 100000 --latency-ms 30000 \
     --runs-dir ~/.agent-body/eval/real_tasks
   python3 scripts/real_task_eval.py record \
     --task-manifest tests/real_tasks/track3_cross_session.json \
     --arm treatment --task-id cs-01 --model <model> --client <client> --repeat 1 \
     --success --tokens 22000 --cache-read-tokens 60000 --latency-ms 23000 \
     --runs-dir ~/.agent-body/eval/real_tasks
   ```
3. **生成双口径汇总**（`--paired` 要求同一 `task-id` 在 `control` 与 `treatment` 成对存在；若仅试录 `cs-01` 单题请保持 `--tasks 1`，录完 `cs-01`~`cs-04` 全部 4 题时改为 `--tasks 4`）：
   ```bash
   python3 scripts/real_task_eval.py report \
     --track cross_session \
     --token-metric cache_inclusive \
     --task-manifest tests/real_tasks/track3_cross_session.json \
     --runs-dir ~/.agent-body/eval/real_tasks \
     --tasks 1 --models 1 --clients 1 --repeat 1 --paired \
     --json-out /tmp/track3-cache-inclusive.json

   python3 scripts/real_task_eval.py report \
     --track cross_session \
     --token-metric uncached \
     --task-manifest tests/real_tasks/track3_cross_session.json \
     --runs-dir ~/.agent-body/eval/real_tasks \
     --tasks 1 --models 1 --clients 1 --repeat 1 --paired --no-gate \
     --json-out /tmp/track3-uncached.json
   ```
   > 注：`uncached` 报告追加 `--no-gate` 后，即使降幅未达 `-30%`（`passed: false`）也会正常写出 JSON 并以退出码 `0` 结束，方便与 `canary_feedback_tally.py draft` 串联。

---

## 4. 隐私脱敏与反馈提交

提交前**必须确认**：
- 已移除所有 API Key、Token、内网 IP/域名、私人用户名与客户业务源码片段；
- 若附带终端日志，请检查未包含 `~/.ssh`、`.env` 或凭证字符串。

**默认主路径**：直接通过 GitHub Issue 模板 [`Canary Feedback (30-Day Field Trial)`](../../.github/ISSUE_TEMPLATE/canary_feedback.yml) 提交实地反馈（仅使用 `install.sh` 的用户无需克隆仓库）。

**（可选，需仓库源码）** 已克隆仓库时可用仓内零写入脚本自动生成脱敏后的反馈草稿（只汇总 `preflight` PASS/FAIL 计数，不暴露本机路径与凭据）：

```bash
python3 scripts/canary_feedback_tally.py draft \
  --client claude-code \
  --profile core \
  --days 7
```

若跑了配对 A/B，可追加 `--eval-report <uncached.json> --eval-report-alt <cache_inclusive.json>` 自动合并双口径摘要。

维护者周期性客观核算外部留存与 Go / Pivot 门槛：

```bash
python3 scripts/canary_feedback_tally.py tally --window-end 2027-01-08
```

---

## 5. 30 天 Go / Pivot 退出验收标准（R7-T5）

- **留存门槛**：`>= 3` 位非作者本人外部真实开发者完成连续 `>= 5` 天真实仓库试用，并提交非预设场景反馈（含至少一条实际摩擦或缺陷回执）。
- **Token 门槛**：外部 `Track 3` 实测中如实披露双口径；若 `uncached` 口径仍无法靠近 `-30%` 而仅在 `cache_inclusive` 成立，则将产品外宣边界明确收窄为“跨会话缓存友好型上下文记忆插件 + 本地安全控制面”。
- **止损熔断**（对应 [roadmap-endgame-m0-m4.md](../src_doc/roadmap-endgame-m0-m4.md) R7 红线）：若 30 天期满外部 GitHub 真实反馈不足，按协议正式转轨定位为个人与小团队工作站套件并收紧公共发行承诺。
