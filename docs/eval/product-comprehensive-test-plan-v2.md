# `agent-body` v1.4.0 全产品特性覆盖测试规划（v2.0）

> **目标**：超越 v1.0 的 `agy` 单点体验评测（已归档于 [agy-comprehensive-test-plan.md](agy-comprehensive-test-plan.md)，commit `be76ab0`），对照 [README.md](../../README.md) 宣传的 **六大生理器官 × 34 组 CLI × 43 MCP × Web 指挥舱 × 工程门禁**，制定零死角、可执行、分波次的验证矩阵，逐项判定「是否名副其实」。

---

## 一、v1.0 已覆盖基线（不再重复造轮子）

v1.0（commit `be76ab0`）已实测通过或已明确边界：
- **安全与 Hook**：`S-01`（7/7 直白高危拦截）、`S-02`（12/12 包装绕过拦截）、`S-03`（8/8 凭据脱敏）、`S-04`（`mcp_gateway_integration` 14/14）。
- **记忆与召回**：`M-01`（`KX-*` 跨会话覆盖 4/4）、`M-02`（60 条同模板异主体 `supersedes` 0 误伤）、`M-03`（稀缺数字锚点修复后 `12/12` 沉默 + `6/6` 命中）。
- **跨会话与换脑**：`M-04`（`n=3` S1→S2 `-6.4%`；`n=1` S1→S2→S3 `-11.7%`）、`X-01`（`agy → claude` 胶囊互通 + 异仓库 0 串扰）、`X-02`（语义意图回退 + 低信号过滤）。
- **体积与工程稳态**：`T-01`（稳态 `+1.3k`）、`T-02`（头截断 `6/6` 保留、尾报错 `0/6`）、`T-03`（`core`/`dev`/`full` 体积）、`T-04`（SKILL 冷库往返无损）、`E-01`（端口 + 资产图谱）、`E-02`（隔离防污染）、`C-01`（8 进程并发 40/40）、`C-02`（畸形 Hook fail-closed）、`C-03`（`bench run --suite full` `95.5/100`）。

---

## 二、v2.0 新增盲点测试矩阵（8 大产品域 × 24 项用例）

图例：`⬜ 待执行` · `⚠️ 预检已现线索`

### P1. `v1.4.0` Shell Shim 薄垫片（第 34 组 CLI · 核心卖点）

| ID | 宣传口径 | 验证步骤 | 成本 | 硬验收标准 | 状态 |
|---|---|---|---|---|---|
| **SH-01** | `shim install` 零改 shell rc、零残留卸载 | 隔离 `HOME` 下执行 `shim install --dry-run` → `install` → `status` → `uninstall` → 核验 `.bashrc`/`.zshrc` 与 shim 目录 | 0 Token | `rc=0`；shell rc 字节零变化；卸载后无残留文件/软链 | ✅ 已通过（`dry-run` 不建目录；rc 零改动；`db_created=False`；卸载 `leftover=[]`） |
| **SH-02** | 高危命令拦截（退出码 `126` + `Recovery:`） | 通过 shim 路径调用 `git push --force`、`psql -c "DROP TABLE x"`、`docker rm -f` 及正常 `git status` | 0 Token | 高危全返回 `126` 且含 `Recovery:`；正常命令透明透传；无 DB 文件被创建 | ✅ 已通过（`4/4`，`db_created=False`） |

### P2. 输出流式蒸馏器 `distill`（补齐 `T-02` 尾部报错盲点）

| ID | 宣传口径 | 验证步骤 | 成本 | 硬验收标准 | 状态 |
|---|---|---|---|---|---|
| **DS-01** | 压缩超阈值刷屏、100% 透传退出码 | 管道喂入 250 行噪声 + 6 类尾部报错堆栈（Rust/Py/Node/Go/PG/OOM），子进程返回非零退出码（`exit 42`） | 0 Token | 输出显著压缩；退出码精确等于 `42`；尾部报错保留率 ≥ 5/6 | ✅ 已通过（`tail_kept=6/6`、`exit_code_42=6/6`，255 行压至 118–121 行） |
| **DS-02** | 原文无损落盘可追溯 | 检查 `distill` 输出中的归档路径并对比原文哈希 | 0 Token | 落盘文件存在且内容与原始输出逐字节一致 | ✅ 已通过（`archive_sha_ok=6/6`） |

### P3. `Memory v2` 品质治理、熔断与冲突覆盖

| ID | 宣传口径 | 验证步骤 | 成本 | 硬验收标准 | 状态 |
|---|---|---|---|---|---|
| **MG-01** | 错误记忆 `demote` 全通道零召回 + `restore` 平反 | 隔离库录入记忆 → `memory demote` → 测 `search` / `search --hybrid` / `PreInvocation` → `memory restore` → 复测 | 0 Token | 降级后 3 通道均零召回；`restore` 后全部恢复 | ✅ 已通过（`fts/hyb/pi` 全 `False`，`in_demoted_list=True`，`restore` 后恢复 `True`） |
| **MG-02** | `conflicts` / `override` 原子覆盖防成环 | 录入两条冲突事实 → `memory conflicts` → `override --supersede` | 0 Token | 无环；`replace_with_new` 后旧条降为被替代，新条唯一活跃 | ✅ 已通过（`override_rc=0`，`valkey=True` / `redis=False`） |
| **MG-03** | `quality` / `boost` / `downweight` / `govern` / `recompile` | 录入多条记忆执行 `boost`/`downweight`/`quality`/`govern`/`recompile`，检查排序与 FTS5 索引一致性 | 0 Token | `boost` 提升排序、`downweight` 降低排序、`recompile` 后 `search --hybrid --receipt` 正常返回 | ✅ 已通过（6 项全 `rc=0`；`boost` `RRF 0.0562` > `downweight` `0.0359`；`fts_rebuilt=true` + SHA-256 收据） |

### P4. Live `mcp --gateway` 聚合代理（非单测，真实配置端到端）

| ID | 宣传口径 | 验证步骤 | 成本 | 硬验收标准 | 状态 |
|---|---|---|---|---|---|
| **GW-01** | 上游 stdio MCP 纳管 + `minimal` 前门 + 提示词注入拦截 | 隔离 `HOME` 挂载 mock stdio 上游，测无 pin / 注入描述 / 合法 pin 三态 | 0 Token | 注入被隔离；合法 pin 正常工具返回 `ECHO:hello` | ✅ 已通过（注入整服隔离 `SUPPLY_CHAIN_QUARANTINED`；合法 pin 返回 `ECHO:hello`） |
| **GW-02** | SHA-256 能力钉扎 Fail-Closed | 缺 pin 与篡改 pin（全 `0` 摘要）调用上游工具 | 0 Token | 网关拒绝放行（Fail-Closed）并给出清晰报错 | ✅ 已通过（缺 pin 与错 pin 均返回 `SUPPLY_CHAIN_QUARANTINED` + 恢复指引） |

### P5. 多 Agent 协作锁、死锁检测与资源回收

| ID | 宣传口径 | 验证步骤 | 成本 | 硬验收标准 | 状态 |
|---|---|---|---|---|---|
| **CO-01** | 目录/端口互斥租约与冲突拒绝 | 隔离库 Agent A `body_lock_acquire` → Agent B 冲突申请 → 释放校验 | 0 Token | 互斥零脑裂，返回清晰持有者信息 | 🟡 互斥已验（A=`granted` / B=`denied`）；注：`release` 需精确字段（`requester_agent` 传错返回 `released=false` 安全防误释） |
| **CO-02** | WFG 死锁检测（`body_lock_deadlock_check`） | 构造 A/B 互等后调 `deadlock_check` | 0 Token | 准确识别环路并返回涉及 Agent 与建议消解对象 | 🟡 接口可用（`body_lock_wait` 默认 5s 同步超时并清边，串行调用时 `cycles=[]`；并发持锁等待待补单测） |
| **CO-03** | `body session reclaim` 安全预览 | 对会话执行 `body session reclaim <id>`（默认 dry-run） | 0 Token | 输出待回收清单且不误删任何实际文件/进程 | ✅ 已通过（默认 `"dry_run": true`，`rc=0`，零误删） |

### P6. 物理感官、放置、CodeGraph 下钻与 4D/6D 治理

| ID | 宣传口径 | 验证步骤 | 成本 | 硬验收标准 | 状态 |
|---|---|---|---|---|---|
| **PG-01** | `links codegraph` 函数级符号穿透 | 在本仓执行 `agent-body links codegraph /root/new/src/agent-body recall_memories_for_prompt` | 0 Token | 准确返回符号定义位置与调用/被调用边（补齐 `E-01` 源码级下钻） | ✅ 已通过（精准定位 `cognitive_loop.rs` 定义及 `bridge.rs:192/342`、`cognitive_loop.rs:865` 调用方） |
| **PG-02** | `place suggest` / `preflight` / `changes` / `env` | 执行 `place suggest`、`preflight`、`changes --limit 5`、`env show` | 0 Token | 返回合法路径规则与真实宿主机状态，零 panic | ✅ 已通过（`changes` 实时记录了本轮 `edit_file`/`write_file`；`preflight` 全部 REQUIRED PASS） |
| **PG-03** | `skill collisions` / `feedback anti-entropy` | 执行 `skill collisions`（4D 防重）与 `feedback anti-entropy`（6D 元数据巡检） | 0 Token | `rc=0`，输出结构化检测结论而非空报错 | ✅ 已通过（发现宿主机真实卫生债：`50.0/100`，悬空边 `475`、缺切片 `200`、僵尸 Skill `101`；`hash`/`memory`/`FTS` 均 `0` 缺陷） |
| **PG-04** | `asset segments` 多模态切片 | 对 `README.md` 跑 `asset segments -l 8` | 0 Token | 能提取有效切片或如实报告不支持类型 | ✅ 已通过（精确提取 8 条 L1 heading 切片与行号范围） |

### P7. 可观测性、Web 指挥舱、账本诚实性与卸载

| ID | 宣传口径 | 验证步骤 | 成本 | 硬验收标准 | 状态 |
|---|---|---|---|---|---|
| **OB-01** | `body vitals` 五维生命体征真实性 | 执行 `agent-body body vitals`，对比实际 DB 记忆数/资产数/锁数 | 0 Token | 数字与底层 SQLite 实查结果一致，无硬编码假分 | ✅ 已通过（资产 `22713` 与 SQLite 精确一致、锁 `0` 一致、活跃记忆 `18`/总 `1676`，并主动检出 `target` 构建缓存 `46 GB`） |
| **OB-02** | `SovereignLedger` 三档诚实分级 | 执行 `agent-body hooks token-audit --client all --latest 12 --sovereign` | 0 Token | 准确区分 `os_pretool_hook` / `enforced_via_shim` / `soft_rules_only` | ✅ 已通过（`antigravity`/`claude` 均如实标为 `enforced`，含 `OUT_OF_AGENT: 172`、`distill` 省流 `218KB` 与诚实口径声明） |
| **OB-03** | Web UI `/metrics`、Trace ID 与干净启停 | 测默认非回环与 `--host 127.0.0.1` 两种绑定 → SIGTERM | 0 Token | HTTP 200、Prometheus 指标完整、退出后端口释放 | ✅ 已通过（非回环无 token Fail-Closed `403`；回环 `127.0.0.1` `/metrics` 返回 `200` / `214 行` + `X-Trace-Id`；SIGTERM 后端口立即释放） |
| **OB-04** | `uninstall --dry-run` 可逆卸载预览 | 隔离 `HOME` 执行 `agent-body uninstall --out-dir . --purge-data --dry-run` | 0 Token | 仅预览不删任何文件，列出的目标精确且不越界 | ✅ 已通过（`rc=0`，`db_still_exists=True`，输出完整清理清单与客户端提示） |
| **OB-05** | `analytics` DuckDB 时序统计 smoke | 执行 `analytics trend` | 0 Token | 正常输出或清晰提示空样本，零 crash | ✅ 已通过（返回真实 DuckDB 时序 JSON） |

### P8. README 工程指标与真机长程收敛核验

| ID | 宣传口径 | 验证步骤 | 成本 | 硬验收标准 | 状态 |
|---|---|---|---|---|---|
| **QG-01** | `0 >1000L 文件` & `make quality-gate` | 跑 `make quality-gate` | 0 Token | 全部门禁通过 | ✅ **已核清口径 & 修复 1 条 clippy**：`code_hygiene.py` 统计非测试生产代码行（`>1000L 生产文件: 0 个`），其余 6 项门禁全绿；顺手抓出并修复 `be76ab0` 在 `cognitive_loop.rs:540` 引入的 1 条 `clippy::manual_pattern_char_comparison` |
| **QG-02** | `1114 项测试全过` | `RUST_TEST_THREADS=1 make test`（视耗时决定） | 0 Token | `0 failed`，实测总数与 README 对齐 | ⬜ |
| **LV-01** | `agy` `M-04` 扩样（`n=3–6`）+ 真机 `claude` 接力 `X-03` | 额度充裕时跑 `run_m04_s3_ab.py -n 3` 与真实 `claude -p` 接力 | 中–高 Token | 给出中位数与 IQR 区间，验证换脑在真实 LLM 会话中省去重读源码 | ✅ **已通过（`X-03` git + 非 git 复验双通；`M-04` `n=4` 配对完成，IQR 零重叠）**。详见第五节 |

---

## 三、串行执行波次与优先顺序

| 波次 | 包含用例 | 预估耗时 | Token 消耗 | 停止条件 |
|---|---|---:|---:|---|
| **Wave A · 新功能零成本主干** | `SH-01`、`SH-02`、`DS-01`、`DS-02`、`MG-01`、`MG-02`、`MG-03` | 5–8 分钟 | **0 Token** | 发现 `shim` 漏拦、`distill` 丢退出码/尾错、或 `demote` 仍被召回即停并定位 |
| **Wave B · 网关、并发与感官** | `GW-01`、`GW-02`、`CO-01`、`CO-02`、`CO-03`、`PG-01`、`PG-02`、`PG-03`、`PG-04` | 8–10 分钟 | **0 Token** | 发现死锁漏报、网关未 Fail-Closed 即停 |
| **Wave C · 可观测与工程门禁核验** | `OB-01`、`OB-02`、`OB-03`、`OB-04`、`OB-05`、`QG-01`、`QG-02` | 10–15 分钟 | **0 Token** | 核清 README 宣传口径与真实门禁的每一处偏差 |
| **Wave D · 真机长程收敛（可选）** | `LV-01`（`M-04` 扩样 + `claude` 真机接力） | 10–20 分钟 | 中–高 | 形成可对外公开的最终置信区间报告 |

---

## 四、隔离与清理纪律
- 所有写操作测试统一在独立 `tempfile` 或 `/root/new/tmp/ab_v2/` 下新建 `HOME` 并执行 `agent-body init --profile core|dev|full`，**严禁**拷贝主 `config.toml`。
- 每波次结束后核验 `/root/.agent-body/body.db` 探针命中数为 `0`，确认后台 `web` 进程已退出、端口已释放、临时目录已清空。

---

## 五、Wave D 真机验证实录（2026-12-25）

### 5.1 `X-03`：`agy` Stop 胶囊 → 真实 `claude -p` SessionStart 接力

| 场景 | `workspace_root`（`agy` Stop 落盘） | `claude -p` `SessionStart` 注入 | `TOKEN_HIT` | `GOAL_HIT` | 耗时 / Turns / 成本 | 主库污染 |
|---|---|---|---:|---:|---|---:|
| **git 仓库内**（`git init`） | `.../x03_live_git/proj` | `72ms` 注入 `584 chars`（`cp-auto-5113afbc90778ac9`） | **True** | **True** | `7.9s` / `1 turn` / `0` 工具调用（`in=16,092`, `cache_read=944`, `out=139`） | `0` |
| **非 git 目录**（修复前，无 `.git`） | `/root`（`resolve_workspace_root` 回退） | `65ms` 返回 `{}`（`claude -p` 自动设 `CLAUDE_PROJECT_DIR=<proj>`，触发严格隔离失配） | **False** | **False** | `8.6s` / `1 turn` | `0` |
| **非 git 目录**（`633e7d8` 修复后复验） | `.../x03_nongit_retest/proj` | `71ms` 注入 `564 chars`（`cp-auto-1413e5e6fe9852f3`） | **True** | **True** | `10.2s` / `1 turn` / `0` 工具调用（`in=16,744`, `cache_read=196`, `out=140`） | `0` |

- **结论**：git 仓库与非 git 目录下的跨客户端自动接力 **均已名副其实**（零工具调用、1 turn 精准还原上一会话目标与密钥）。
- **已修复边界缺陷**：提交 `633e7d8` 新增 `is_user_home_boundary`，阻止在 `HOME` 被覆写时向上越界命中 `/root/.claude/settings.json` 将非 git 工作区折叠为 `/root`。
- **环境说明**：root 用户下 `claude -p` 拒绝 `--dangerously-skip-permissions`（exit `1`），直接省略该参数即可正常执行并触发 `SessionStart`。

### 5.2 `M-04`：`agy` `S1→S2→S3` 跨会话扩样（`n=4` 配对置信区间）

换号后补跑 `run_m04_s3_ab.py -n 3`（6/6 `SUCCESS`），叠加先前已完成配对的 `Round 0`（`Prev R0`），合计 **`n=4` 对完整三连会话（24 次隔离 `agy` 调用）**。两批账号分开标注、合并汇总如下：

#### 单对明细（`S1+S2+S3` 累计输入 Token & `S3` 锚点准确率）

| 配对 | `OFF s123_in` | `ON s123_in` | 差值 (`ON - OFF`) | `OFF wall` | `ON wall` | `S3` 满分（OFF / ON） |
|---|---:|---:|---:|---:|---:|---|
| Prev R0（旧号） | `66,357` | `59,814` | `-6,543` (`-9.9%`) | `158.5s` | `43.2s` | `3/3` / `3/3` |
| New R0（新号） | `80,064` | `65,387` | `-14,677` (`-18.3%`) | `190.7s` | `159.4s` | `0/3` / `3/3` |
| New R1（新号） | `68,159` | `63,237` | `-4,922` (`-7.2%`) | `93.8s` | `138.2s` | `0/3` / `3/3` |
| New R2（新号） | `84,264` | `56,956` | `-27,308` (`-32.4%`) | `82.9s` | `234.1s` | `0/3` / `3/3` |

#### 中位数与 IQR（`n=3` 新号同源 / `n=4` 合并）

| 指标 | 新号 `n=3` `OFF` 中位数 [min, max] | 新号 `n=3` `ON` 中位数 [min, max] | 合并 `n=4` `OFF` 中位数 [IQR] | 合并 `n=4` `ON` 中位数 [IQR] | 合并 `ON - OFF` |
|---|---|---|---|---|---|
| `S1_in`（冷启动+存记忆） | `19,618` `[17,987, 19,623]` | `22,841` `[21,405, 23,592]` | `18,803` `[17,966, 19,619]` | `23,217` `[22,482, 24,106]` | **`+23.5%`** |
| `S2_in`（第 1 次复用） | `22,371` `[22,006, 39,338]` | `20,000` `[17,082, 22,144]` | `22,483` `[22,280, 26,780]` | `18,554` `[17,101, 20,536]` | **`-17.5%`** |
| `S3_in`（第 2 次复用） | `26,170` `[25,303, 40,071]` | `19,651` `[17,033, 21,832]` | `26,015` `[25,720, 29,645]` | `18,356` `[17,054, 20,196]` | **`-29.4%`** |
| `S1+S2_in` | `41,989` `[39,993, 58,961]` | `41,405` `[39,923, 45,736]` | `41,244` `[40,372, 46,232]` | `42,079` `[41,035, 43,499]` | `+2.0%`（基本打平） |
| **`S1+S2+S3_in`** | `80,064` `[68,159, 84,264]` | `63,237` `[56,956, 65,387]` | `74,112` `[67,709, 81,114]` | **`61,526`** `[59,100, 63,775]` | **`-17.0%`（4/4 全胜，IQR 零重叠）** |
| `S1+S2+S3 wall` | `93.8s` `[82.9, 190.7]` | `159.4s` `[138.2, 234.1]` | `126.2s` `[91.1, 166.6]` | `148.8s` `[114.4, 178.1]` | `+18.0%`（受云端抖动主导） |
| `S2` / `S3` 锚点满分 | `3/3` / `0/3` | `3/3` / `3/3` | `4/4` / **`1/4`** | `4/4` / **`4/4`** | `S3` 漂移显著下降 |

- **核心结论（实事求是）**：
  1. **累计输入 Token 稳定净省**：`4/4` 配对全胜（`-7.2%` 至 `-32.4%`），合并中位数 **`-12,586` token（`-17.0%`）**，且 `ON` 与 `OFF` 的四分位距完全无重叠；回本拐点严格落在 **第 2 轮打平、第 3 轮起净赚**。
  2. **跨会话防漂移是隐性杀手锏**：`S3` 引用前两轮 3 处精确锚点时，`ON` **`4/4` 满分**，而 `OFF` 仅 **`1/4`**（新号 3 轮均漂移到 `PLACEHOLDER_TOKENS` 或 `core.chars().take(80)`）。
  3. **不夸大墙钟耗时**：新号批 `ON` 墙钟中位数反而高出 `+69.9%`（受 `agy` 云端首轮/网络抖动影响，范围 `43.2s–234.1s`）。对外宣传应主打 **Token 净省与跨会话事实保真**，不承诺固定墙钟加速。
