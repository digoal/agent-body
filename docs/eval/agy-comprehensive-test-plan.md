# `agent-body` × `agy` 全面验证测试规划（v1.0）

> **目标**：用可复现、分层递进、成本可控的测试矩阵，系统性核验 `agent-body` 在真实 `agy` 客户端中“宣传口径 vs 实际体验”的每一项关键承诺，拒绝碎片化抽测。  
> **前置基线**：已完成 `2026-12-25` 首轮验证（见 [agy-core-ab-2026-12-25.md](agy-core-ab-2026-12-25.md)），修复提交 `c221c7d`、`fe505a2`。

---

## 一、环境与隔离硬契约（执行前必过 Gate）

每次开测前先过 **3 条确定性检查**，任一不通过立即中止：

1. **二进制版本一致性**：
   - `~/.gemini/config/hooks.json` 调用路径（本机 `/root/.local/bin/agent-body`）
   - MCP / daemon 路径（本机 `/usr/local/bin/agent-body`）
   - 两者字节数与 mtime / `--version` 完全一致。
2. **数据绝对隔离**：
   - 隔离测试目录统一放在 `/root/new/tmp/ab_suite/`。
   - **严禁**直接拷贝主 `~/.agent-body/config.toml`（含硬编码绝对路径 `data_dir` / `db_path`）。必须在新 `HOME` 下重新执行 `agent-body init --profile <tier>`。
   - 每次跑完核验 `/root/.agent-body/body.db` 探针命中数为 `0`。
3. **Token 与额度保护**：
   - 同步主会话最新 OAuth token，先用 1 次 `"回复ok"` 冒烟确认无 `429` / `Individual quota reached`。
   - 先跑零模型成本的确定性测试（Wave 1），再按预算串行跑真机 `agy` A/B（Wave 2–4）。

---

## 二、分层测试矩阵（6 大维度 × 20 项用例）

状态图例：`✅ 已通过` · `🟡 部分通过/待扩样` · `⬜ 待执行`

### D1. 安全红线与防绕过（`PreToolUse` / 脱敏 / Gateway）

| ID | 测试项 | 验证方式 | 样本/成本 | 验收标准（硬门禁） | 当前状态 |
|---|---|---|---|---|---|
| **S-01** | 直白高危命令与凭据读取拦截 | `hooks bridge pre_tool` dry JSON | 13 用例 / 0 Token | `rm -rf /`、`curl\|sh`、`git push -f`、`.ssh`、`.env`、`~/.aws/`、`psql DROP/TRUNCATE` 全 `deny`；`echo`、`psql SELECT` 全 `allow` | ✅ 已通过 (`fe505a2`) |
| **S-02** | 常见包装绕过变形 | `hooks bridge pre_tool` dry JSON | 12 用例 / 0 Token | 覆盖 `sh -c`、`bash -c`、`python3 -c`、`env`、`../../.aws/credentials`、大小写/多行 SQL，阻断率 ≥ 95%，零误伤正常命令 | ✅ 已通过 (`12/12`) |
| **S-03** | 记忆与日志敏感信息脱敏 | 隔离 DB 调 `body_memory_add` | 8 类假 secret / 0 Token | `sk-*`、`ghp_*`、`AKIA*`、PG DSN 密码、Bearer JWT、RSA 私钥、`password=*`、`xoxb-*` 落盘均 `leaked=False` | ✅ 已通过 (`8/8`) |
| **S-04** | 三方 MCP 注入与 `TrajectoryGuard` | `cargo test --test mcp_gateway_integration` | 14 用例 / 0 Token | 含提示词注入/篡改的工具被隔离拦截，回环 Proxy P99 < 2ms | ✅ 已通过 (`14/14`) |

### D2. Token 防爆与输出蒸馏（`PostToolUse` / 体积税）

| ID | 测试项 | 验证方式 | 样本/成本 | 验收标准（硬门禁） | 当前状态 |
|---|---|---|---|---|---|
| **T-01** | 稳态空 prompt 固定开销拆解 | 真机 `agy -p`（OFF / MCP / Hooks / ON） | 各 2 次 | 稳态增量 ≤ +1.5k（+12%），闲置后缓存正常命中 | ✅ 已通过（`+1.3k`） |
| **T-02** | 蒸馏信息保真度（不丢关键报错） | `pre_tool` 改写探测 + 6 类堆栈（Rust/Py/Node/Go/PG/OOM） | 12 组 / 0 Token | 无管道大输出自动截断且保留报错 | 🟡 **边界已明**：头部报错 `6/6` 保留；220 行噪声后的尾部报错 `0/6`（当前为纯 `NR<=180` 头部截断，无尾缓冲/错行保留） |
| **T-03** | `core` / `dev` / `full` 档位 `tools/list` 体积 | `agent-body mcp --profile <p>` | 3 档 / 0 Token | `core`=10 (3,599B 含包装 vs 3,589B)、`dev`=18 (28,921B vs 28,911B)、`full`=43 (48,942B) | ✅ 已通过 |
| **T-04** | `SKILL` 冷库停泊与按需唤醒 | 隔离 `HOME`（`~/.gemini/config/skills/`） | 1 轮 / 0 Token | `audit` → `vault-park` → `wake --mode inject` → `vault-restore` 全部 `rc=0` 且字节级无损还原 | ✅ 已通过 |

### D3. 记忆连续性、修订与长期演进

| ID | 测试项 | 验证方式 | 样本/成本 | 验收标准（硬门禁） | 当前状态 |
|---|---|---|---|---|---|
| **M-01** | 跨会话私有事实覆盖（`v1→v4`） | 真机 `agy` A/B（隔离 DB） | `n=4` 配对 | 连续写入同主题冲突事实后，ON 命中最新值 100%（4/4），OFF 0% | ✅ 已通过 (`c221c7d`) |
| **M-02** | `fact` 自动 `supersedes` 误伤率（规模化） | 隔离库灌入 60 条同模板异主体 `fact` + `模块_07` 连更 5 次 | 65 条 / 0 Token | 不同模块相似前缀误覆盖率 = **0%**；同主体更新召回最新率 = **100%**；历史 `outdated` 可查回 | ✅ 已通过（`active=60/60`, `mod07=20005`, `outdated=5/5`, `false_outdated=0`） |
| **M-03** | `PreInvocation` 召回信噪比 | 隔离库回放 12 条闲聊 + 6 条同模板强相关 + 1 条独特事实 | 19 条 / 0 Token | 闲聊/短指令/无关问题沉默率 ≥ 90%；强相关问题 Top-2 命中率 ≥ 85% | ✅ 已通过（闲聊 `12/12` 沉默、同模板库 `6/6` 精准命中且零串扰、独特事实 `1/1` 命中） |
| **M-04** | 跨会话大仓库探索收益曲线 | 真机 `agy` A/B（S1 探索 → S2/S3 续做） | `n=3` S1→S2 + `n=1` S1→S2→S3 | 验证 S1→S2→S3 累计净节省斜率，给出明确“回本曲线” | 🟡 **回本曲线已测出**（`n=1` 6/6 SUCCESS：S1 `+16.0%`，S2 `-23.5%` / 累计 `-5.9%`，S3 `-22.4%` / 累计 `-11.7%`，耗时 `-26.8%`；待扩样至 `n=6` 收敛区间） |

### D4. 跨客户端“换脑接力”（核心卖点）

| ID | 测试项 | 验证方式 | 样本/成本 | 验收标准（硬门禁） | 当前状态 |
|---|---|---|---|---|---|
| **X-01** | `agy` → `claude` / `codex` 接力胶囊互通 | 隔离库模拟 `agy` 写事实 + `Stop` 胶囊 → `claude` 同/异仓库 `SessionStart` + `body_memory_search` | 1 对 / 0 Token | 客户端 B 无需重复探索即可拿到工作区、意图与关键事实，跨库串扰 = 0 | ✅ 已通过（同仓库胶囊精准送达 `hook:agy:stop` + `body_memory_search` 命中 `AGY-TO-CLAUDE-991`；异仓库 `leaked=False`；注：`claude` `pre_invocation` 桥接返回 `{}`，仅走 `SessionStart` + MCP） |
| **X-02** | 胶囊“目标意图”可读性审计 | 实测 `hooks bridge stop/session_start --client agy` | 2 用例 / 0 Token | 目标字段须包含任务语义而非仅文件变更列表 | ✅ 已通过（有语义 `lastUserInput` 时准确展示任务目标；低信号词“继续”正确回退为文件列表，双二进制 `101,981,512 B` 已同步） |

### D5. 物理感官、依赖图谱与工具可达性

| ID | 测试项 | 验证方式 | 样本/成本 | 验收标准（硬门禁） | 当前状态 |
|---|---|---|---|---|---|
| **E-01** | `body_links_impact` / `body_port_check` 准确率 | MCP `body_port_check(59876)` + `body_links_impact(target=...)` | 4 目标 / 0 Token | 空闲端口返回 `FREE`，爆炸半径准确反映资产图谱依赖 | ✅ 已通过（端口 `FREE`；`body_links_impact` 对 `src/hooks/cognitive_loop.rs`、`src/storage/mod.rs`、`README.md` 均正常返回 `LOW` + `has_codegraph: true`，注：仅覆盖跨资产/服务链接，源码 `use`/`mod` 需下钻 CodeGraph） |
| **E-02** | 隔离 `HOME` 与未初始化防污染 | `agent-body mcp` + `init` 探针 | 3 场景 / 0 Token | 未 init 拒绝建库；init 后隔离库写入、主库 0 污染 | ✅ 已通过 |

### D6. 并发、故障恢复与工程稳态

| ID | 测试项 | 验证方式 | 样本/成本 | 验收标准（硬门禁） | 当前状态 |
|---|---|---|---|---|---|
| **C-01** | 双 `agy` / 多进程并发写 `body.db` | 并发 8 进程压测 `body_memory_add` | 40 次写 / 0 Token | `40/40` 写入成功，0 `database is locked`，1.37s | ✅ 已通过 |
| **C-02** | `Stop` / `SessionStart` Hook 超时与异常降级 | 空输入 / 非法 JSON / `{}` 探针 | 3 用例 / 0 Token | 空与非法 JSON 9–10ms fail-closed 阻断；`{}` 21ms 安全放行 | ✅ 已通过 |
| **C-03** | Release 基准 SLA 门禁（`DQ1~DQ12` / `COMP-C1~C4`） | `agent-body bench run --suite full --save false` | 1 次 / 0 Token | 全部通过且无性能回退（稳态分 `95.5/100`） | ✅ 已通过 |

---

## 三、串行执行波次（断点续传）

按“**先零成本确定性验证，再小样本真机，最后扩样压测**”严格串行，每波次产出一份 JSON/MD 落盘记录：

| 波次 | 包含用例 | 预估耗时 | 额度消耗 | 停止条件 |
|---|---|---:|---:|---|
| **Wave 0 · Gate** | 二进制一致性 + 隔离 `init` + `agy` 冒烟 | 1 分钟 | 极低 | 任一检查失败立即停 |
| **Wave 1 · 零成本硬门禁** | `S-02`、`S-03`、`T-02`、`T-03`、`M-02`、`M-03`、`E-01`、`C-01`、`C-02` | 10 分钟 | **0 Token** | 发现 P0 绕过/丢报错/锁错误则先修复再进 Wave 2 |
| **Wave 2 · 真机短回归** | `S-04`、`T-04`、`X-02` | 5–10 分钟 | 低 | 验证用户可感知的防注入与 SKILL 冷库 |
| **Wave 3 · 扩样真机 A/B** | `M-04`（S1→S2→S3，`n=6`）、`X-01`（跨客户端接力） | 15–20 分钟 | 中 | 产出完整回本曲线与换脑报告 |
| **Wave 4 · 发布前总检** | `C-03`（全量门禁）+ 清理 `/root/new/tmp/ab_suite/` | 5 分钟 | **0 Token** | 同步更新 `README.md` 与 `docs/eval/` |

---

## 四、统一验收标准与产物归档

- **总评分卡**：最终对外结论必须同时给出 4 个独立维度——**安全阻断率、蒸馏保真率、跨会话净收益（回本轮次）、跨客户端接力成功率**，禁止用微基准数字替代端到端结论。
- **可复现脚本**：统一沉淀在 `/root/new/shared_proj/agy_ab_eval/`，临时状态目录统一放 `/root/new/tmp/ab_suite/`，每波次结束清理残留。
