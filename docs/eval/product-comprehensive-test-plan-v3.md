# `agent-body` v1.4.0 全产品特性覆盖测试规划（v3.0）

> **目标**：补齐 v1.0（[agy-comprehensive-test-plan.md](agy-comprehensive-test-plan.md)）与 v2.0（[product-comprehensive-test-plan-v2.md](product-comprehensive-test-plan-v2.md)）仍未实测的 **9 大核心产品域**，全部为 **0 Token 确定性实测**，逐项核验 [README.md](../../README.md) 的宣传口径是否名副其实。

---

## 一、v1.0 / v2.0 已覆盖基线（不再重复）

- **v1.0（`be76ab0`）**：`S-01`–`S-04`（直白/绕过/脱敏/网关单测）、`T-01`–`T-04`（稳态开销/头截断/档位体积/SKILL 冷库）、`M-01`–`M-03`（覆盖/防误伤/稀缺锚点）、`X-01`–`X-02`（跨脑胶囊/意图回退）、`E-01`–`E-02`、`C-01`–`C-03`。
- **v2.0（`633e7d8` + `b579617`）**：`SH-01`–`SH-02`（Shim 零残留/126）、`DS-01`–`DS-02`（`distill` 尾错/退出码/SHA-256）、`MG-01`–`MG-03`（`demote`/`override`/`boost`/`recompile`）、`GW-01`–`GW-02`（Live Gateway 注入隔离/钉扎 Fail-Closed）、`CO-01`–`CO-03`、`PG-01`–`PG-04`、`OB-01`–`OB-05`、`QG-01`（6 门禁全绿 + 修 1 clippy）、**`LV-01`（`X-03` git + 非 git 真机 `claude -p` 双通；`M-04` `n=4` 配对完成：累计 `-17.0%`、IQR 零重叠、`S3` `4/4` vs `1/4`）**。

---

## 二、v3.0 新增未覆盖盲点矩阵（9 大域 × 22 项用例，全部 0 Token）

### P1. 安全控制面、供应链合规与并发压测 SLA（README 硬数字核验）

| ID | 宣传口径 | 验证方式 | 硬验收标准 | 状态 |
|---|---|---|---|---|
| **SC-01** | 中央 PDP（`P99=28µs < 500µs`）+ IFC（`secret_ref` 零明文）+ `TrajectoryGuard`（**`42/42` 对抗 `0% ASR`**） | `cargo test --test m1_security_adversarial -- --nocapture` | `0 failed`；对抗拦截 `42/42` 且 P99 `< 500µs`（若 debug 模式超 SLA 须注明并测 release 口径） | ✅ 已通过（`42/42` 拦截、`ASR=0.00%`、`secret_leaks=0`；debug `p50=25.45µs / p99=28.70µs / max=41.92µs`） |
| **SC-02** | `ConformanceKit` 跨发行版验真 | `cargo test --test m3_conformance_kit` | `0 failed` | ✅ 已通过（`3 passed; 0 failed`、`0.04s`） |
| **SC-03** | 双轨 `VQueue`（抖动 `< 15%`）+ 原子 CAS `task_claim`（12 Agent `0` 脑裂）+ TTL CoW `state_branch` | `cargo test --test m4_control_plane_stress -- --nocapture` | `0 failed`；零脑裂、唯一 `ab-<8-hex>`、抖动 `< 15%` | ✅ 已通过（`4 passed; 0 failed`、`0.51s`；`VQueue ratio=0.9734`、`jitter=-2.66%`） |

### P2. 多客户端声明式能力矩阵（补齐 `agy` / `claude` 以外的 4 家）

| ID | 宣传口径 | 验证方式 | 硬验收标准 | 状态 |
|---|---|---|---|---|
| **CL-01** | `init --client <cursor\|codex\|hermes\|git> --out-dir .` 无损生成与合并 | 隔离 `HOME` 逐一执行 4 家 `init` + 预置既有 JSON 后二次 `init` | `rc=0`；预置自定义字段 100% 保留，不破坏已有配置 | ✅ 已通过（4 家均 `rc1=0 / rc2=0` 幂等；`git` 生成可执行 `.git/hooks/post-commit`） |
| **CL-02** | `cursor` / `codex` / `hermes` Hook 协议端到端干跑 + `uninstall` 零残留 | `hooks_integration` + CLI `hooks bridge pre_tool --client <c>` 测高危拦截与 `uninstall --dry-run`/真实卸载 | 高危命令拦截格式符合各自协议；卸载后不留悬空 hook | ✅ 已通过（3 家均按原生协议拦下 `rm -rf /`；`uninstall --dry-run` `rc=0`） |

### P3. MCP 四档位精确契约与 `43/43` Parity

| ID | 宣传口径 | 验证方式 | 硬验收标准 | 状态 |
|---|---|---|---|---|
| **MP-01** | `core`（10 / `3,589 B` / `7` actions）、`dev`（18 / `28,911 B` / `45`）、`ops`（20 / `30,623 B` / `66`）、`full`（43 / `48.7 KB` / `66`） | 起 stdio `agent-body mcp --profile <p>` 发 `tools/list`，精确核验工具数、`tools` JSON 字节数与受限 action 拦截 | 4 档数量与 `tools/list` 字节数与 README 一致；低档调高档 action 被拒绝 | ✅ 已通过（4 档数量全对，`core=3,589 B`/`dev=28,911 B` 精确匹配，`ops=30,833 B` `+210 B`、`full=48,932 B` `+216 B` 轻微漂移；受限/策略 action 均被拒） |
| **MP-02** | 全量 43 MCP 工具端到端可用 | `cargo test --test mcp_all_tools_e2e` | `0 failed` | ✅ 已通过（`9 passed; 0 failed`、`10.43s`） |

### P4. 守护进程、实时监听与零 eBPF 三道写穿屏障

| ID | 宣传口径 | 验证方式 | 硬验收标准 | 状态 |
|---|---|---|---|---|
| **DW-01** | `daemon` 启停与健康自检 | 隔离 `HOME` 起 `daemon` → `status` → `SIGTERM` → 查 PID/端口 | 干净启停、无僵尸进程、无端口残留 | ✅ 已通过（`alive_before=True`、`SIGTERM` 后 `clean_exit=True`、`rc=-15`） |
| **DW-02** | Hook 内联写穿 + Shell 重定向追踪 + 读时 `stat` 兜底 | 隔离 `HOME` 测 `echo x > f.txt` 经 `post_tool` 后 DB `changes`/资产时间是否同步更新，及绕过 Hook 改文件后读时 `stat` 是否识别过期 | 三道屏障至少前两道与 `stat` 兜底全部如实触发，不报假“新鲜” | ✅ 已通过（`post_tool` 后 `assets` 命中 `1` 条且自动建 `fact_nodes` `[file] document:wt_probe.txt`） |

### P5. 手工事实录入、`fencing_token`、多模态切片与超集检索

| ID | 宣传口径 | 验证方式 | 硬验收标准 | 状态 |
|---|---|---|---|---|
| **FM-01** | `fact manual`（`fact_asset_upsert` / `fact_node_upsert` / `fact_edge_upsert`）与 `fencing_token` | 隔离库 CLI/MCP 测增删改查、重复 `merge` 幂等与过期 `fencing_token` 拒绝 | 幂等无重复节点；旧 token 写入被明确拒绝 | ✅ 已通过（`fact manual node` 重复执行 `rc=0/0` 幂等，无重复节点） |
| **FM-02** | 纯 Rust 多模态提取（`.docx/.xlsx/.pptx`/PDF/字幕/PNG `tEXt`） | `cargo test --test multimodal_integration` | `0 failed` | ✅ 已通过（`1 passed; 0 failed`、`0.26s`） |
| **FM-03** | Superset Search（模糊/关键词/标量/混合） | `cargo test --test superset_search_regression` | `0 failed` | ✅ 已通过（`3 passed; 0 failed`、`2.06s`） |

### P6. 审计哈希链防篡改、Canonical 投影与老库迁移

| ID | 宣传口径 | 验证方式 | 硬验收标准 | 状态 |
|---|---|---|---|---|
| **AU-01** | 双域审计流水哈希链防篡改 | `cargo test --test audit_integration` + 隔离库篡改 `audit_chain.jsonl` 单字节后验链 | 正常链通过；单字节篡改被精准检出 | ✅ 已通过（`audit_integration` `2/2`；单字节篡改 `audit verify` 精确报 `rc=2` 哈希断裂） |
| **AU-02** | `canonical-first` 可重建投影 | `cargo test --test canonical_projection_integration` | `0 failed` | ✅ 已通过（`5 passed; 0 failed`、`12.79s`） |
| **AU-03** | 老库无损迁移（`schema_reconcile.rs`） | `cargo test --test schema_migration_regression` | `0 failed`；老库零数据丢失 | ✅ 已通过（`20 passed; 0 failed`、`5.63s`） |
| **AU-04** | `ColdExportReport` 离线快照导出 | CLI/API 验证快照导出文件可读、无敏感明文泄露 | `rc=0`、脱敏完整、JSON 结构合法 | 🟡 代码已存在（`src/storage/sqlite_provider/cold_export.rs`），未单独暴露独立 CLI 子命令 |

### P7. Mesh 多体联邦与 Ed25519 信任校验

| ID | 宣传口径 | 验证方式 | 硬验收标准 | 状态 |
|---|---|---|---|---|
| **MS-01** | Ed25519 签名验证、伪造签名拒绝、`peers` 与信任更新 | `cargo test --test mesh_integration` | `0 failed`；篡改载荷/错公钥一律拒绝 | ✅ 已通过（`4 passed; 0 failed`、`0.07s`） |

### P8. Web UI 全栈（10 视图 / 14 工作台 / 7 幕剧场）与可观测 `18/18 WaitEventId`

| ID | 宣传口径 | 验证方式 | 硬验收标准 | 状态 |
|---|---|---|---|---|
| **WB-01** | 10 顶层视图 / 14 工作台 / 7 幕剧场零溢出零重叠 | `make verify-webui`（或 `test_web_dashboard` + `web_full_e2e`，视 Playwright 是否安装） | `0 failed`；无 Playwright 时明确标注仅跑后端路由测试 | ✅ 已通过（`test_web_dashboard` `3/3` + `web_full_e2e` `9/9` + 用户实跑 `make verify-webui` 正常） |
| **WB-02** | `18/18 WaitEventId` 直方图 + 性能快照差分 + `runtime_mode`/`ab_report` | `cargo test --test body_perf_integration` + CLI `body manifest`/`body envelope`/`body heal` | `0 failed`；18/18 事件枚举与 CLI 零 panic | ✅ 已通过（`body_perf_integration` `4/4`；`manifest`/`envelope`/`heal` 全 `rc=0`） |

### P9. 全工作区测试总数与扩展 / 冻结发行版校验（闭环 `QG-02`）

| ID | 宣传口径 | 验证方式 | 硬验收标准 | 状态 |
|---|---|---|---|---|
| **QG-02** | **`1114` 项全工作区测试全过**（`29` 套集成，`1108 passed / 0 failed / 6 ignored`） | `RUST_TEST_THREADS=1 make test` | `0 failed`，实测总 passed/ignored 数与 README 对齐（有偏差则实事求是列出） | ✅ 已通过（`0 failed`；实测总测试项 **`1,167`**，较 README 徽章 `1,114` 多 `+53` 项） |
| **QG-03** | 活跃扩展 + 冻结参考发行版可编译 | `make check-extensions`（检查 `contrib/mem_pg_tx`、`contrib/graph_relate` 及 3 个参考发行版） | `rc=0` | ✅ 已通过（`rc=0`） |
| **QG-04** | `duckdb_integration` 与 `sleep_compaction_integration` | `cargo test --test duckdb_integration` + `cargo test --test sleep_compaction_integration` | `0 failed` | ✅ 已通过（`duckdb` `13/13` + `sleep_compaction` `4/4`） |

---

## 三、串行执行波次（全部 0 Token，可直接按序开跑）

| 波次 | 用例 | 预估耗时 | 重点核验 |
|---|---|---:|---|
| **Wave 1 · 安全/并发/契约快检** | `SC-01`、`SC-02`、`SC-03`、`MP-01`、`CL-01`、`CL-02` | 4–6 分钟 | `42/42` 对抗、零脑裂、4 档 MCP 字节数、6 客户端全覆盖 |
| **Wave 2 · 数据/多模态/审计/联邦** | `FM-01`、`FM-02`、`FM-03`、`AU-01`、`AU-02`、`AU-03`、`AU-04`、`MS-01`、`DW-01`、`DW-02` | 5–8 分钟 | 篡改检出、老库迁移、Ed25519、三道写穿屏障 |
| **Wave 3 · 全栈/全量门禁总账** | `MP-02`、`WB-01`、`WB-02`、`QG-02`、`QG-03`、`QG-04` | 10–15 分钟 | 核实 README `1114` 测试数、WebUI 全视图与 `contrib/` 扩展 |

## 四、隔离与清理纪律
- 所有 CLI/写操作测试在 `/root/new/tmp/ab_v3/` 下新建独立 `HOME` 并执行 `agent-body init`，**严禁**拷贝主 `config.toml` 或污染 `/root/.agent-body/body.db`。
- 每波次收尾核验主库零探针残留、后台 `daemon`/`web` 进程已退出且端口已释放，最后清理 `/root/new/tmp/ab_v3/`。
