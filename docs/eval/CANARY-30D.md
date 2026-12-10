# Agent Body 30 天外部 Canary 外测协议（`R7-T5`）

> 目标：在作者宿主机之外，向真实开发者开放并收集连续 5–30 天的实际工程使用反馈，重点验证 **Track 3（跨会话/重复上下文工作流）** 的开箱收益与运维摩擦，并严格执行项目止损红线。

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
# 方式 1（推荐）：一行命令下载签名 Release + SHA-256 校验（无需 Rust 工具链；可用 `--dry-run` 先预览）
curl -fsSL https://raw.githubusercontent.com/digoal/agent-body/main/scripts/install.sh | sh -s -- --profile core

# 方式 2：从源码构建安装（需 Rust 工具链，含最新 `init` 命令与全部边界修复）
make install
agent-body --version
agent-body preflight
```

### 步骤 B：在个人/团队仓库初始化或对接 MCP 客户端

```bash
cd /path/to/your-project
agent-body body manifest
```

按默认轻量配置初始化（默认 `--profile core`，持久化 `mcp_profile = "core"`、建库并运行环境预检；附加 `--client <agy|claude|codex|cursor|hermes>` 可同步生成客户端 Hook 并打印即插即用 MCP 配置片段，需要指定 Hook 目录时可加 `--out-dir <path>`）：

```bash
agent-body init --profile core --client claude
```

> 档位边界说明：`core`（10 个核心 MCP 工具，Schema `< 3.5 KB`）已包含 `body_brief` / `body_memory_search` 的 `include_receipt` 以及 `body_memory_add` 的 `supersedes_id` / `expected_version`；若需在 MCP 侧使用 `body_state` 修订与历史动作（`memory_retire` / `memory_history`），请改用 `agent-body init --profile dev` 或通过 CLI `agent-body memory retire` / `agent-body memory audit --history-id` 操作。

> 如需排查或临时退回，可直接卸载服务并删除项目本地索引，零宿主机破坏。

---

## 3. 真实使用与可选 A/B 采样

外部试用者无需搭建复杂 Harness，正常在常用仓库中跨 5 天以上完成日常研发任务（代码检索、Bug 修复、跨会话交接 `handoff_save` / `handoff_resume`、记忆沉淀 `body_memory_add`）即可。

若愿意提交量化配对数据（以 `Track 3` 重复上下文场景为主），可用仓内脚本分别采集 `control` 与 `treatment` 并如实同时汇报 `cache_inclusive` 与 `uncached` 口径：

```bash
python3 scripts/real_task_eval.py report \
  --track cross_session \
  --token-metric cache_inclusive \
  --task-manifest tests/real_tasks/track3_cross_session.json \
  --runs-dir ~/.agent-body/eval/real_tasks \
  --tasks 4 --models 1 --clients 1 --repeat 1 --paired
```

---

## 4. 隐私脱敏与反馈提交

提交前**必须确认**：
- 已移除所有 API Key、Token、内网 IP/域名、私人用户名与客户业务源码片段；
- 若附带终端日志，请检查未包含 `~/.ssh`、`.env` 或凭证字符串。

可用仓内零写入脚本自动生成脱敏后的反馈草稿（只汇总 `preflight` PASS/FAIL 计数，不暴露本机路径与凭据）：

```bash
python3 scripts/canary_feedback_tally.py draft \
  --client claude-code \
  --profile core \
  --days 7
```

若跑了配对 A/B，可追加 `--eval-report <uncached.json> --eval-report-alt <cache_inclusive.json>` 自动合并双口径摘要。

通过 GitHub Issue 模板 [`Canary Feedback (30-Day Field Trial)`](../../.github/ISSUE_TEMPLATE/canary_feedback.yml) 提交实地反馈。

维护者周期性客观核算外部留存与 Go / Pivot 门槛：

```bash
python3 scripts/canary_feedback_tally.py tally --window-end 2027-01-08
```

---

## 5. 30 天 Go / Pivot 退出验收标准（R7-T5）

- **留存门槛**：`>= 3` 位非作者本人外部真实开发者完成连续 `>= 5` 天真实仓库试用，并提交非预设场景反馈（含至少一条实际摩擦或缺陷回执）。
- **Token 门槛**：外部 `Track 3` 实测中如实披露双口径；若 `uncached` 口径仍无法靠近 `-30%` 而仅在 `cache_inclusive` 成立，则将产品外宣边界明确收窄为“跨会话缓存友好型上下文记忆插件 + 本地安全控制面”。
- **止损熔断**（对应 [roadmap-endgame-m0-m4.md](../src_doc/roadmap-endgame-m0-m4.md) R7 红线）：若 30 天期满外部 GitHub 真实反馈不足，按协议正式转轨定位为个人与小团队工作站套件并收紧公共发行承诺。
