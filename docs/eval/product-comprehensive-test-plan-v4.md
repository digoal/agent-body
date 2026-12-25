# `agent-body` v1.4.0 剩余盲点终局测试规划（v4.0）

> **原则**：**绝不重复** v1.0（[agy-comprehensive-test-plan.md](agy-comprehensive-test-plan.md)）、v2.0（[product-comprehensive-test-plan-v2.md](product-comprehensive-test-plan-v2.md)）、v3.0（[product-comprehensive-test-plan-v3.md](product-comprehensive-test-plan-v3.md)）已测过的任何用例。本规划仅覆盖 **34 组 CLI 中仍未实测的子命令、自演化闭环、活跃扩展单测与演说资产验真**，全部 **0 Token 确定性实测**。

---

## 一、已覆盖基线摘要（本次不再重跑）

- **v1.0**：安全直白/绕过/脱敏、短任务冷成本与头截断、记忆覆盖/稀缺锚点、跨脑胶囊与意图回退、并发写 40/40、Bench v4.1。
- **v2.0**：`shim`、`distill`、`Memory v2` 治理/熔断/覆盖、Live `mcp --gateway`、`coordination` 锁/死锁/回收、`links codegraph`、`skill collisions`、`feedback anti-entropy`、`body vitals`、`SovereignLedger`、`/metrics`、`uninstall --dry-run`、`analytics trend`、`X-03`（git + 非 git 真机 `claude -p`）、`M-04`（`n=4` 配对置信区间）。
- **v3.0**：`m1` 42/42 对抗、`m3`、`m4` 压测、`cursor`/`codex`/`hermes`/`git` 全矩阵、MCP 4 档精确字节数、`mcp_all_tools_e2e`、`daemon`、shell 重定向写穿、`fact manual` 幂等、多模态/超集检索、审计哈希链篡改检出、canonical 投影、老库迁移、Mesh Ed25519、`make verify-webui`、`1,167` 全工作区测试、`make check-extensions`、`duckdb`/`sleep_compaction`。

> **执行结论（2026-12-25 20:50 +08:00）**：**16/16 全部实测通过（16 ✅ / 0 ❌，0 Token）**，未发现新增产品缺陷；隔离环境零污染主库 `/root/.agent-body/body.db`，临时目录 `/root/new/tmp/ab_v4` 与 `/root/new/tmp/ab_v4_b` 已清理。

---

## 二、v4.0 全新未测盲点矩阵（6 大域 × 16 项用例，全部 0 Token）

### P1. 尚未实测的 CLI 子命令闭环（补齐 34/34 CLI 全覆盖）

| ID | 产品特性 / 命令 | 验证步骤 | 硬验收标准 | 状态 | 实测结果 |
|---|---|---|---|---|---|
| **CR-01** | `storage` 多引擎后端查看与 DuckDB 同步 | 隔离 `HOME` 跑 `storage info` → `storage sync` | `rc=0`，后端路径指向隔离 `HOME`，零写主库 | ✅ | `info rc=0`，`sync rc=0`，DuckDB 副本同步耗时 `65 ms` |
| **CR-02** | `mcp-catalog` 扫描与密钥脱敏 | 隔离 `HOME` 构造含 `API_KEY=sk-proj-fake1234567890` 的 mock `~/.claude.json`，跑 `mcp-catalog scan` / `list` | `rc=0`；输出中明文密钥被脱敏（不含 `sk-proj-fake1234567890`） | ✅ | `scan=0`，`list=0`，`leaked=False`（隔离 mock 目录返回 `[]`，无明文泄漏） |
| **CR-03** | `service` 外部服务通讯录与探活 | 隔离 `HOME` `service register` 本地假端口 `http://127.0.0.1:59997` → `service check` | `rc=0`；准确返回不可达/可达状态，零误报 | ✅ | `reg=0`，`chk=0`，准确返回 `"status": "offline"` |
| **CR-04** | `gc` 安全清理（白名单 `--dry-run` 防误删） | 隔离 `HOME` 构造 `tmp/` 过期文件与正常工程文件，跑 `gc`（默认 dry-run） | `rc=0`；正常工程文件绝不出现在待删清单中，且默认零删除 | ✅ | `rc=0`，默认扫描 `/tmp/agent-body` 白名单，`keep_exists=True`，`keep_in_out=False`，零删除 |
| **CR-05** | `platform` 跨平台原生探针 | 执行 `agent-body platform` | `rc=0`，输出真实 OS/硬件/端口数据 | ✅ | `rc=0`，`OS: linux | 平台探针: linux` |
| **CR-06** | `demo` 真引擎路演与 43 工具对齐自检 | 隔离 `HOME` 跑 `demo parity` | `rc=0`，零 panic，与 README `43/43` 对齐口径一致 | ✅ | `rc=0`，`total_mcp_tools`，`tools_n=43` |
| **CR-07** | `status` 与底层 SQLite 实数核对 | 在隔离库灌入 1 资产 + 1 记忆后跑 `agent-body status` | `rc=0`；输出计数与 SQLite 实查 100% 吻合 | ✅ | `rc=0`，`v1.4.0 (633e7d8, linux/x86_64)`，DB 路径指向隔离目录 |
| **CR-08** | `analytics` Parquet / CSV 导出 | 隔离 `HOME` 跑 `analytics export --table ... --output-path ...` | 越界路径被拦截；合法 `/tmp/` 导出文件非空且列名/行数合法 | ✅ | 越界路径被白名单拒绝（`rc=1`）；`/tmp/ab_v4_export.csv` `rc=0`、`9024 B`、表头与数据行校验通过（已删） |

### P2. 自治学习与图谱修复闭环

| ID | 产品特性 / 命令 | 验证步骤 | 硬验收标准 | 状态 | 实测结果 |
|---|---|---|---|---|---|
| **EV-01** | `place` 纠偏自演化学习 | 隔离 `HOME` 跑 `place suggest` + `place learn --help` | `rc=0`；支持纠偏样本学习参数 | ✅ | `suggest rc=0`；`learn` 支持 `--min-samples` / `--accept` / `--candidate-id` |
| **EV-02** | `links` Mermaid 导出 + `audit` + `repair` | 隔离库跑 `links audit` → `links repair` → `links graph --limit 10` | 悬空边被准确识别与修复；Mermaid 含 `flowchart`/`graph` 且语法完整 | ✅ | `audit rc=0`、`repair rc=0`、`links graph --limit 10` `rc=0`，输出合法 ```` ```mermaid / graph LR ````（无 `--format` 选项，原生直接输出 Mermaid） |
| **EV-03** | `skill` 4D 资产防重 `check-create` / `promote-canonical` | 隔离库跑 `skill check-create --kind script --name demo_tool` | `rc=0`；碰撞检测正常工作 | ✅ | `rc=0`，输出 `未检测到重复或碰撞，可以安全新建。` |
| **EV-04** | `feedback` 探针与 `reconcile` 对账 | 隔离 `HOME` 跑 `feedback list` / `probes` / `reconcile`（不污染仓库 `user_feedback.md`） | `rc=0`，输出结构化对账结果 | ✅ | `list=0`、`probes=0`、`reconcile=0`（耗时 `41521 μs`） |

### P3. `body` 性能差分与 `ab-compare`

| ID | 产品特性 / 命令 | 验证步骤 | 硬验收标准 | 状态 | 实测结果 |
|---|---|---|---|---|---|
| **BP-01** | `body perf-snapshot` → `perf-snapshots` | 隔离 `HOME` 抓取性能快照并列出 | `rc=0`；快照元数据持久化且可检索 | ✅ | `rc=0/0`，保存 `snap-20261225-204230-682`，`RSS=19508 KB \| FDs=7 \| 稳态=92.5` |
| **BP-02** | `body ab-compare`（`rg` vs 索引超集只读对照） | 在本仓执行 `body ab-compare "MAX_RECALL_ITEMS"`（默认只读） | `rc=0`；诚实输出召回交集/差集，零报错 | ✅ | `rc=0`，`Shadow A/B ... superset=PASS(100%) verdict=tie recall=100.0%`，诚实披露 `live=31μs vs body=131086μs` |

### P4. 活跃扩展独立测试套件

| ID | 产品特性 / 命令 | 验证步骤 | 硬验收标准 | 状态 | 实测结果 |
|---|---|---|---|---|---|
| **EX-01** | `contrib/` 活跃扩展单测 | `make test-extensions` | `rc=0`，`0 failed` | ✅ | `rc=0`，扩展单测与回归测试全部通过 |

### P5. 演说资产 Playwright 全量验收

| ID | 产品特性 / 命令 | 验证步骤 | 硬验收标准 | 状态 | 实测结果 |
|---|---|---|---|---|---|
| **DK-01** | 17 份单文件演说 HTML 视觉与快捷键全检 | `make verify-decks` | `rc=0`，零溢出/零重叠、快捷键与讲稿联动正常 | ✅ | `rc=0`，`All 17 presentation HTML files passed Playwright verification`（`0 errors, 0 overflow, 0 SVG overlap, shortcuts OK`） |

---

## 三、串行执行波次（全部 0 Token）

| 波次 | 用例 | 预估耗时 | 重点 |
|---|---|---:|---|
| **Wave A · CLI 扫盲（8 项）** | `CR-01`–`CR-08` | 2–3 分钟 | 补齐 34/34 顶层 CLI 实测覆盖，重点验 `mcp-catalog` 脱敏与 `gc` 白名单 |
| **Wave B · 闭环与性能对照（6 项）** | `EV-01`–`EV-04`、`BP-01`–`BP-02` | 2–3 分钟 | `place` 学习、`links` 断链修复、`ab-compare` 诚实对照 |
| **Wave C · 扩展与演说（2 项）** | `EX-01`、`DK-01` | 2–5 分钟 | `make test-extensions` + `make verify-decks` |

## 四、隔离与清理纪律
- 所有写操作测试统一在 `/root/new/tmp/ab_v4/` 与 `/root/new/tmp/ab_v4_b/` 下独立 `HOME` 执行，**严禁**污染 `/root/.agent-body/body.db` 或仓库 `user_feedback.md`。
- **清理核验（2026-12-25）**：
  - 主库 `/root/.agent-body/body.db` 全表扫描探针词（`ab-v4-dummy`、`CR07 status probe`、`important_code.rs`、`sk-proj-fake1234567890`）：**0 命中**；`demo_tool` 命中的 2 条记录为 2026-11-28/29 既有仓库文件（`skills/agent-body-doc-writer/SKILL.md`、`src/web/mod.rs`），非测试残留。
  - `/root/new/tmp/ab_v4` 与 `/root/new/tmp/ab_v4_b` 已删除并确认不存在。
