# Phase 84 演进路线与交付验收台账（ISSUE #58：多客户端 Hook 矩阵同步 + 离线 Transcript 回放 A/B Benchmark）

> **定位**：在不新增顶层模块（**27 模块**）、不新增 MCP 工具（**43 工具**）、不新增 CLI 顶级命令（**31 顶级命令**）、不新增 SQLite 表（**28 表**）、**0 新增外部依赖**且 **100% 保持 LLM Append-Only Prefix Cache** 的前提下，将 Phase 81~83 的 `distill` / `ReadLedger` / `outline` / 动态水位 / `AOPCC` 原生能力完整拓展至 **Claude Code / Cursor / Codex / Hermes** 四大外部客户端，并构建零 SQLite、零宿主写盘副作用的离线 `transcriptPath` 三组消融回放基准（`Baseline / Static Normal / Dynamic Watermark`）。

---

## 一、核心交付与架构矩阵

| 子项 | 代码触点 | 机制与收益说明 |
|---|---|---|
| **84.1 原生多客户端 Hook 双向协议适配** | 新增 `src/hooks/bridge_clients.rs`（`BridgeClient`），升级 `src/hooks/bridge.rs` 与 `hooks bridge --client` | 统一将 Claude (`session_id`/`transcript_path`/`tool_name`/`tool_input`/`tool_response`/`stop_hook_active`)、Cursor (`beforeShellExecution`/`beforeReadFile`/`afterFileEdit`/`stop`)、Codex/Hermes (`thread_id`/`arguments`/`tool_response`) 归一化后直通零 DB 快路径，并将切片、蒸馏、骨架、水位切换与 AOPCC 处方精确渲染回目标客户端协议（Claude `updatedInput` `offset`/`limit` & `command`、`additionalContext`；Cursor `permission`/`agentMessage`；Codex/Hermes `additional_context`） |
| **84.2 客户端生成器矩阵全面齐平** | 拆分 `src/hooks/client_templates_ext.rs`，精简 `src/hooks/client_templates.rs`，升级 `src/hooks/client_gen.rs` | `CLAUDE_SETTINGS_JSON_TEMPLATE` 直接调用原生零 DB `agent-body hooks bridge <event> --client claude`（附薄兜底脚本与 `.ripgreprc`）；新增 Cursor `.cursor/hooks.json`（`version: 1`）+ `.ripgreprc`；新增 Codex `.codex/hooks/body_codex_bridge.py` + `.ripgreprc`；升级 Hermes `.hermes/hooks/body_bridge.py` + `.ripgreprc`，五大客户端一致覆盖 Phase 81~84 能力 |
| **84.3 离线 Transcript 回放 A/B Benchmark** | 新增 `src/hooks/replay_bench.rs` 与 `src/hooks/replay_bench_helpers.rs` | 支持 AGY（`transcript_full.jsonl`/`transcript.jsonl`）与 Claude JSONL 双格式重放，纯内存运行 `InMemoryReadLedger` + 动态水位步进；**严格防重复计账**（已 `distill`/已拦截样本分开实测）；诚实扣减 `Outline` 与水位提示开销；校验失败堆栈（`FAILED`/`panicked at`/`error[`）100% 保真度 |
| **84.4 CLI 零 DB 快路径与 Web 只读端点** | `src/cli_subcommands.rs`、`src/main.rs`、`src/cli_handlers/ops.rs`、`src/web/server.rs` | `hooks bridge <event> --client <c>` + `hooks replay-bench [--path|--session|--latest|--compact-only|--context-window|--json]` 零 SQLite 直线执行；新增 Web 只读端点 `GET /api/v1/hooks/replay-bench` |

---

## 二、客户端 Hook 生成矩阵（Phase 84）

| 客户端 (`--client`) | 主规则/配置 | 配套配置 / 桥接脚本 / 全局过滤 | 原生 zero-DB `hooks bridge` |
|---|---|---|---|
| `agy` | `.gemini/config/hooks.json` | `.gemini/config/hooks/{body_bridge,token_optimizer}.py`, `.ripgreprc` | `agent-body hooks bridge <event>` (`--client agy`) |
| `claude` | `CLAUDE.md` | `.claude/settings.json`, `.claude/hooks/body_claude_bridge.py`, `.ripgreprc` | `agent-body hooks bridge <event> --client claude` |
| `cursor` | `.cursorrules` | `.cursor/hooks.json`, `.ripgreprc` | `agent-body hooks bridge <event> --client cursor` |
| `codex` | `AGENTS.md` | `.codex/hooks/body_codex_bridge.py`, `.ripgreprc` | `agent-body hooks bridge <event> --client codex` |
| `hermes` | `.hermes/agent-body-rules.md` | `.hermes/hooks/body_bridge.py`, `.ripgreprc` | `agent-body hooks bridge <event> --client hermes` |

---

## 三、测试、门禁与宿主机真机实测验收

### 3.1 测试与门禁（实测）

- `RUST_TEST_THREADS=1 make test`：77 suites，**492 passed / 0 failed / 1 ignored**。
- `make quality-gate`：6/6 PASS（evolution-check、citizen-audit、arch-check、lint-panic、lint-hygiene、严格编译 0 warning）。
- 卫生：0 `let _ =`、0 个 >1000L 生产文件。
- 安装二进制：`/usr/local/bin/agent-body` 92,199,688 B。

### 3.2 多客户端 Bridge 真机延迟（Compact 档 56%）

| 用例 | 延迟 | 输出 |
|---|---|---|
| claude-read | 5.57 ms | `updatedInput` offset/limit + outline/水位提示 |
| claude-bash | 4.77 ms | `updatedInput.command` 改写为 distill |
| cursor-shell | 4.79 ms | `permission` allow + `agentMessage` |
| codex-read | 5.09 ms | `additional_context` |
| hermes-bash | 4.70 ms | `additional_context` |

### 3.3 离线回放 A/B（`hooks replay-bench --latest 5`，真机最近 5 个会话）

| 窗口 | Baseline | Static Normal | Dynamic Watermark |
|---|---|---|---|
| 1M | 3,916,457 B | 3,785,494 B（省 3.3%） | 同 Static（峰值 <50%，水位未触发） |
| 200k | 3,938,327 B | 3,807,364 B（省 3.3%） | 3,756,719 B（省 4.6%，较 Static 额外省 50,645 B） |

- 失败堆栈保真度 **100%**（口径：`exit≠0` 且命中失败锚点；`assertion failed` / ``assertion ` `` / 行首 `Error:`）。修正前口径过宽（文档/curl 输出里的 "assertion" 字样误判），曾出现 81.8% 的假阴性。
- 诚实说明：回放只对已记录输出模拟守卫决策，不重跑命令；历史会话本就运行在 live hook 之下，已有的 deny/distill 按实测值计入不重复统计，因此增益偏保守（3.3%~4.6%）。
