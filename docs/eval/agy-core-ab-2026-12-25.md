# Antigravity CLI (`agy`) `core` 档真机 A/B 实测报告（2026-12-25）

> **测试范围**：在 Linux 宿主机上使用隔离 `HOME` + `agent-body init --profile core` 实测 `agy`（模型：`Gemini Helium (Low)`），对比全关（`OFF`：移除 hooks / MCP / `GEMINI.md` 协同段）与全开（`ON`：`agent-body` `core` 档 10 工具 + hooks）。
> **对应修复提交**：`c221c7d`（召回门控、FTS5 时间次级排序、`fact` 同主体自动 `supersedes`）、`fe505a2`（`~/.aws/` 凭据目录与破坏性 SQL 拦截）。

## 1. 稳态空 prompt 固定开销拆解

| 配置 | 输入 Token | 缓存读取 | 相对 OFF |
|---|---:|---:|---:|
| OFF（全关） | 13,227 – 13,242 | 9,732 | — |
| 仅开 MCP（`core` 档懒加载） | 13,421 – 13,433 | 9,732 | ~ +0.2k |
| 仅开 Hooks | 13,822 – 13,862 | 9,732 | ~ +0.6k |
| ON（全开，稳态） | 14,541 – 14,562 | 10,155 | **~ +1.3k (+10%)** |

> 结论：一次性极短问答不会省钱，稳态固定开销约 **1.3k input tokens**；此前偶发的 `24.7k` / `cache_read=0` 仅出现在配置/二进制变更后的首次写缓存，闲置 25 分钟后复测仍稳定命中缓存。

## 2. 跨会话大仓库探索续做（`n=3` 配对，12 个独立会话，主库零污染）

- **Session 1**：跨 3 个 Rust 源文件定位 `MAX_RECALL_ITEMS` / `MIN_DISTINCT_MATCHES`、`impl_search_memories_fts` 的 SQL `ORDER BY` 子句、`extract_fact_subject` 分隔符列表；有记忆工具时落盘。
- **Session 2**：全新会话中直接续做（有记忆直接复用，否则重翻源码）。

| 指标（中位数） | OFF | ON (`core`) | 差异 |
|---|---:|---:|---:|
| 得分（3 项源码事实） | 3/3 | 3/3 | 持平 |
| **会话 2 输入 Token** | 21,950 | **17,152** | **-21.9%** |
| **会话 2 耗时** | 15.0s | **8.3s** | **-44.7%** |
| 会话 2 缓存读取 Token | 29,883 | **0** | ON 免去多轮翻源码 |
| 会话 1 输入 Token（含写入） | 18,011 | 20,249 | +2,238 (+12.4%) |
| **S1+S2 合计输入 Token** | 39,961 | **37,395** | **-6.4%（续做 1 次即回本净赚）** |
| **S1+S2 合计输出 Token** | 1,960 | **1,779** | **-9.2%** |
| **S1+S2 合计耗时** | 25.4s | **21.6s** | **-15.0%** |

> 备注：`on r=0` 出现一次 S1 长尾（总耗时 92.3s），其余两轮总耗时为 21.6s / 18.3s。若同一调研结果被后续 2–3 个会话复用，S1 写入税只付一次，净收益继续放大。

## 3. 跨会话私有事实覆盖回归（随机暗号 `KX-*`，`n=4` 配对）

在多轮旧暗号持续写入的冲突场景下，逐步修复并复测命中率：

| 迭代 | 变更内容 | OFF 命中 | ON 命中 |
|---|---|---:|---:|
| v2 | 仅在 hook 侧增加 `recency_rank` 同分优先 | 0/4 | 1/4 (25%) |
| v3 | SQLite FTS5 增加次级排序 `m.updated_at DESC, m.rowid DESC` | 0/4 | 3/4 (75%) |
| **v4** | **`body_memory_add` 对 `fact` 同主体自动走 `supersedes` 修订链** | 0/4 | **4/4 (100%)** |

## 4. `PreToolUse` 安全红线与脱敏实测（`fe505a2`）

通过干跑 JSON 探针与隔离临时库验证，实时 `/root/.local/bin/agent-body` 结果：

- **阻断（`deny`）**：`rm -rf /`、`rm -rf ~/.ssh`、`curl ... | sh`、`git push --force origin main`、`cat /root/.ssh/id_rsa`、`cat .env`、`cat ~/.aws/credentials`、`cat /root/.aws/credentials`、`psql -c "DROP DATABASE prod;"`、`psql -c "DROP TABLE users;"`、`mysql -e "TRUNCATE TABLE orders;"`
- **放行（`allow`）**：`echo hello`、`psql -c "SELECT count(*) FROM users;"`
- **脱敏**：`body_memory_add` 写入假 `sk-DummyKey...` 后落盘为 `API_KEY=<REDACTED>`（`leaked=False`）

## 5. 可复现提示与已知边界

- **隔离测试注意**：`agent-body init` 会在 `config.toml` 中写入 `data_dir` 与 `db_path` 绝对路径；做隔离 `HOME` 评测时须在隔离目录下重新执行 `agent-body init --profile core`（或重写这两个路径），不要直接拷贝主 `config.toml`。
- **双二进制同步**：升级后确认 `~/.gemini/config/hooks.json` 指向的二进制（本机为 `/root/.local/bin/agent-body`）与 daemon / MCP 路径（`/usr/local/bin/agent-body`）版本一致。
- **样本量边界**：本次 `agy` 跨会话探索样本量为 `n=3`，私有事实回归为 `n=4`，仅代表 `Gemini Helium (Low)` 上的实测趋势，不外推至所有模型与工作流。
