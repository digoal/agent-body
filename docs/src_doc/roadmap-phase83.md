# Phase 83 演进路线与交付验收台账（ISSUE #58：基于 `transcriptPath` 的 `token-audit` 增量归因 × 高水位动态紧凑档位）

> **定位**：在不新增顶层模块（**27 模块**）、不新增 MCP 工具（**43 工具**）、不新增 CLI 顶级命令（**31 顶级命令**）、不新增 SQLite 表（**28 表**）、**0 新增外部依赖**且 **100% 保持 LLM Append-Only Prefix Cache** 的前提下，基于宿主会话 `transcriptPath` 打通「增量 Token 遥测归因 + 高水位动态紧凑调节」闭环。

---

## 一、核心交付与架构设计

| 子项 | 代码触点 | 机制与收益说明 |
|---|---|---|
| **83.1 配置模块化防超限与水位阈值扩展** | 新增 `src/config/defaults.rs`，重构 `src/config/types.rs`（`588L`）；扩展 `src/config/mod.rs`、`config.example.toml`、`TokenGuardPolicy` | 将结构体默认值与 `Default` 实现拆出使 `types.rs` 远离 `1000L` 门禁；新增 `token_guard_watermark_enabled`（`true`）、`token_guard_context_window_tokens`（`1_000_000`）、`token_guard_watermark_compact_pct`（`50`）、`token_guard_watermark_emergency_pct`（`75`）及合法性校验 |
| **83.2 O(1) 动态上下文水位引擎 (`WatermarkStore`)** | 新增 `src/hooks/watermark.rs`、`src/hooks/mod.rs`（`apply_watermark_to_policy`） | 零 DB 状态文件落盘于 `~/.agent-body/tmp/token_audit/<conv_id>.watermark.json`（原子写入 + `100` 文件 LRU 淘汰）；`O(1) stat(transcriptPath)` + `256KB` 尾部增量游标读取 `PLANNER_RESPONSE` 精确 `input_tokens + cache_read_tokens`（`CHECKPOINT` 行大数字免疫并立即归位 `Normal`，无 `usage` 字段时回退活跃窗口字节估算 `bytes / 3.5`） |
| **83.3 自适应紧凑档位与 5% 滞回防抖** | `WatermarkStore::evaluate` + `src/hooks/bridge.rs`（`resolve_effective_policy` / `try_pre_tool_fast`） | `<50% Normal`（`100%` 预算）；`50%~74% Compact`（切片/搜索/蒸馏缩至 `65%`、骨架缩至 `70%`、防重读窗扩至 `1.5x`）；`>=75% Emergency`（缩至 `40%~45%`、防重读窗扩至 `2.0x`）；同 `epoch` 首次升档通过 `PreInvocation` 注入 1 条极简提示；普通 `run_command`/`grep_search` 的 `Overwrite` 直接走零 DB 快路径生效 |
| **83.4 增量 Token 归因引擎 & 三端可读** | 新增 `src/hooks/token_audit.rs`、`src/hooks/token_audit_helpers.rs`；新增 CLI `hooks token-audit` 与 Web `GET /api/v1/hooks/token-audit` | 自动优先读取未截断 `transcript_full.jsonl`（兼容 `transcript.jsonl` 与 Claude 通用 JSONL），按字节游标增量断点续算；严格区分 `active_epoch` 与 `all_epochs`、严格区分 `distill` 精确实测省流与 `ReadLedger` `48B/行` 估算口径，免疫文档示例误计 |

---

## 二、水位动态缩放矩阵（默认基线）

| 水位档位 | 触发阈值（含 5% 滞回） | `auto_slice_lines` | `max_full_read` | `distill_max` | `outline_max_bytes` | `read_ledger_window_steps` |
|---|---|---:|---:|---:|---:|---:|
| **`Normal`** | `< 50%`（或 `CHECKPOINT` 归位） | `250 L` | `36 KB / 600 L` | `120 L / 6144 B` | `1400 B` | `40 步` |
| **`Compact`** | `>= 50%`（回落 `<45%` 恢复） | `162 L` | `23.4 KB / 390 L` | `78 L / 3993 B` | `980 B` | `60 步` |
| **`Emergency`** | `>= 75%`（回落 `<70%` 恢复） | `100 L` | `14.4 KB / 240 L` | `48 L / 2457 B` | `630 B` | `80 步` |

---

## 三、测试、门禁与真机实测验收

- **全工作区测试与代码卫生**：
  - `python3 scripts/code_hygiene.py` 通过（0 处 `>1000L` 生产文件、0 处 `let _ =` 吞错）；
  - `RUST_TEST_THREADS=1 make test` 全工作区 **77 个测试套件/目标总计 486 passed, 0 failed**（含 `tests/hooks_integration.rs` 新增 `test_phase83_token_audit_and_watermark_integration` 与 `config::` / `hooks::` 新增单测）。
- **六重质量门禁**：`make quality-gate` 全部通过（`evolution-check` 0 漂移、`citizen-audit` 7/7 PASS 含 `CC-2`、`arch-check` PASS、`lint-panic` PASS、`lint-hygiene` PASS、`lint-strict` PASS）。
- **真机已部署 `/usr/local/bin/agent-body`（`91,797,592` bytes）实测数据**：
  - 本会话 `transcript_full.jsonl`（`2,413.8 KB`）首次全量解析 **`16.25 ms`**，二次命中 `O(1)` 缓存 **`4.57 ms`**；
  - 扫描最近 3 个真实宿主机会话（总工具输出 `2,598,299 B`）耗时 **`152.57 ms`**，`unknown_tool` 归因漏配率为 **`0.00%`**；
  - 模拟高水位 `bridge pre_tool` / `pre_invocation` 零 DB 实测：
    - `Compact` `read_file` 自动收紧为 `L1~162`：**`7.21 ms`**；
    - `Compact` `run_command` 蒸馏自动收紧为 `--max-lines 78 --max-bytes 3993`：**`5.97 ms`**；
    - `PreInvocation` 注入一次性升档提示与骨架导览：**`5.78 ms`**；
    - `Emergency` `run_command` 蒸馏收紧为 `--max-lines 48 --max-bytes 2457`：**`5.88 ms`**；
    - 追加真实 `CHECKPOINT` 后立即归位 `Normal`（`120 L / 6144 B`）：**`6.08 ms`**。

---

## 四、关联待定规划（见 `ISSUE.md` #58）

- **暂不拆分 `~/.gemini/GEMINI.md`**：保持原状待定；
- **Phase 84 候选**：多客户端 Hook 矩阵同步（Claude / Cursor / Codex / Hermes 生成器）+ 离线 Transcript 回放 A/B Benchmark。
