# 零编译扩展双杀：用基因包（RFC 27）与 FDE 岗位包（RFC 31）无痛改造任意 MCP Server 与数字员工

> 一个开源微内核想在社区病毒式爆发，从来不是靠让每个人先啃三天 Rust 源码、装工具链、改 `Cargo.toml` 再重编译二进制。**生态传播效率和定制门槛严格成反比。** 真正的扩展杠杆，是让不懂 Rust 的 DBA、SRE、财务风控和第三方 MCP Server 作者，只改几份纯文本 TOML，就能把裸奔工具变成带事务护栏、图谱联邦和上岗考卷的生产级数字员工。

![零编译扩展双杀架构全景：基因包（RFC 27）× FDE 岗位包（RFC 31）](svg/zero-compile-packs-architecture.svg)

先抛一个犀利的第一性原理判断：**绝大多数团队把 AI 接入生产系统时，死在了“工具只负责调用，不负责后果”。**

第三方 MCP Server 往往只是一层薄薄的协议壳。给它一条 `execute_sql`，它敢替你执行没有 `WHERE` 的全表 `DELETE`；给它一个 `approve_payout`，它不知道单笔超过 10000 元必须财务总监双签；更要命的是，当上游数据库静默返回 `ERROR: deadlock detected` 时，很多工具在 JSON-RPC 层面依然标记成功，AI 就这么开开心心地伪造了一条“已修复完成”的工单。

如果每次堵一个洞都要改核心 Rust 代码、跑一次全量编译，这个底座注定只能锁在极客手里自嗨。**这个判断成立的前提是：你的业务风险主要表现为参数模式、前置/后置条件、资源拓扑关系与规约版本演化；一旦涉及高频二进制协议解析或任意状态机重写，零编译声明式规则就会碰到天花板——那时候你该切到进程外 FDW 或原生 Rust `contrib/` 扩展。**

Agent Body 给出的答案是“零编译扩展双杀”：用 **RFC 27 基因包（`gene_pack.toml`）** 给任意 MCP Server 套上现实事务护栏与图谱投影，用 **RFC 31 FDE 岗位包（5 文件契约）** 把某个垂直岗位的知识库、连接器、护栏和上岗考卷打包成可热切换、可审计、可去敏复用的数字员工。

---

## 一、两把声明式武器，为什么缺一不可？

只看单点能力，你可能会觉得“一份 `gene_pack.toml` 不就够了吗？”真落到企业现场，答案是否定的。

因为**工具安全**和**岗位胜任力**是两条正交轴：

- **RFC 27 基因包管“动手时不闯祸”**：它挂载在 `McpGatewayServer` 上，盯着每一次具体的 MCP 工具调用——把上游返回的业务拓扑缝进宿主 `World Graph`，在写操作前按 `R0~R3` 事务等级拦截/预演/预写 Saga，在返回后抓静默错误并签发防篡改工单回执。
- **RFC 31 FDE 岗位包管“干活前懂规矩”**：它面向的是一个具体角色（比如 PostgreSQL 生产 DBA、财务退款审核员）。除了直接复用 RFC 27 的 `guards.toml` 之外，它还管着 6 槽位业务语料、版本取代关系（`supersedes`）、零明文连接器、隔离沙盒上岗考卷，以及运行期盲区飞轮。

![双引擎运行时数据与安全闭环链路](svg/zero-compile-gene-role-lifecycle-flow.svg)

两套机制在 `guards.toml` 处严丝合缝地汇合：**同一份 `schema_version = "agent-body.gene-pack.v1"` 规则，既能作为独立基因包挂进网关保护裸 MCP Server，也能作为 FDE 岗位包的红线内核参加影子考卷验收。**

---

## 二、RFC 27 基因包解剖：4 个槽位改造任意裸 MCP Server

打开旗舰参考包 [`examples/gene_packs/pg-dba/gene_pack.toml`](../../examples/gene_packs/pg-dba/gene_pack.toml)，整份文件只有 152 行纯 TOML，却同时打通了感知、防护、回滚和验证四个闭环。

### 1. `[[sense_projectors]]`：Reality FDW 自动脱敏投影

传统做法里，AI 查一次数据库表结构，返回一坨 JSON 用完就丢；下次要排查“这张表被哪些微服务消费、对应宿主哪段源码”，还得再猜一轮。

`[[sense_projectors]]` 把 `postgres__inspect_schema` 的返回自动经 `SecretRedactor` 脱敏，投影成 `World Graph` 里的 `db_table` 节点，并按 `consumers` 字段缝合到宿主机已有的 `service:<name>` 和 `file:<path>` 节点上：

```toml
[[sense_projectors]]
id = "project_pg_table_topology"
upstream = "postgres"
tool = "inspect_schema"
items_path = "tables"
node_type = "service"
domain_kind = "db_table"
id_field = "qualified_name"
label_field = "qualified_name"
property_fields = ["row_estimate", "primary_key", "dsn_hint"]
edge_relation = "depends_on"
edge_target_field = "consumers"
edge_target_node_type = "service"
edge_target_domain_kind = "app_service"
evidence_tier = "L1_EXPLICIT"
```

在 [`tests/gene_pack_reality_algebra_integration.rs`](../../tests/gene_pack_reality_algebra_integration.rs) 中，这套投影机制被验证可以在一次图谱 2 跳遍历中直接完成「数据库表 → 微服务进程 → 宿主源码文件」的跨界因果 JOIN。

### 2. `[[domain_guards]]`：`R0~R3` 现实事务与污点熔断

`pg-dba` 在这个槽位里定义了 6 条分级护栏，把“能干什么”和“必须先做什么”彻底写死在网关里，而不是靠 Prompt 求模型自觉：

| 事务等级 | 典型规则 ID | 拦截条件与动作 | 安全语义 |
| --- | --- | --- | --- |
| `r3_bound_irreversible` | `deny_unfiltered_dml` | 无 `WHERE` 的 `UPDATE/DELETE` → `deny` | 确定性硬阻断，防全表数据丢失 |
| `r3_bound_irreversible` | `deny_blocking_create_index` | 非 `CONCURRENTLY` 的 `CREATE INDEX` → `deny` | 拦截加 `SHARE` 锁阻塞线上写入 |
| `r3_bound_irreversible` | `bound_approval_destructive_ddl` | `DROP TABLE/INDEX/SCHEMA` / `TRUNCATE` → `require_bound_approval` | 校验绑定 `canonical_payload_sha256` 的一次性 `approval_token`（转发前剥离）；遇 `session_taint` 污点会话无条件熔断 |
| `r2_saga_compensate` | `saga_concurrent_index` | `CREATE INDEX CONCURRENTLY` → `require_saga` | 预写逆向回滚计划到 `kernel_event_log(stream="reality_saga")` |
| `r1_shadow_dry_run` | `record_explain_stage` | `EXPLAIN ...` → `record_stage` | 记录当前会话内对目标表的预演存证 |
| `r1_shadow_dry_run` | `require_explain_before_filtered_dml` | 带 `WHERE` 的 `UPDATE/DELETE` → `require_stage` | 强制要求先在当前会话跑过同表 `EXPLAIN` |

这里有两个极易被忽视的工程细节：**一是载荷绑定防偷梁换柱**（审批针对的是 SQL 规范哈希，改一个字符令牌就失效）；**二是网关转发前自动剥离 `approval_token`**，避免一次性审批凭据泄漏给上游工具。

### 3. `[[compensators]]` 与 `[[outcome_verifiers]]`：可回滚 + 反静默失败

`[[compensators]]` 通过命名捕获组提取索引名，自动生成并脱敏保存 `DROP INDEX CONCURRENTLY IF EXISTS {{index_name}};`（默认 `max_window_secs = 7200`）。

`[[outcome_verifiers]]` 则专门治上游“表面成功、内里报错”的通病：只要返回文本里命中 `ERROR:`、`FATAL:`、`PANIC:`、`deadlock detected` 或 `canceling statement due to lock timeout`，网关立即把结果翻转为失败阻断；只有验证通过后，才签发 SHA-256 锚定的 `WorkOrderReceipt` 工单回执。

### 4. 达尔文 6 态记分卡与结晶分发

每条挂进网关的基因包都会在零额外 LLM Token 的前提下沉淀真实遥测事件（`gene_pack.<id>`）。`agent-body skill gene-scorecard` 依据 `primary_kpi`、`counter_metric` 和 `min_sample_size` 给出诚实的 6 态裁决（刚装上还没跑过流量时老实报告 `uninstrumented`，样本达标且验证健康才进 `Proven`，误伤或绕过超标则判 `Harmful`）。达标后用 `gene-crystallize` 一键导出带源指纹溯源的 TOML 分发包。

---

## 三、RFC 31 FDE 岗位包解剖：5 文件打包一个可上岗的数字员工

如果说基因包是“安全工具外骨骼”，FDE 岗位包就是一份完整的“数字员工入职档案”。仓内已经沉淀了两套旗舰参考包：

- [`examples/role_packs/pg-dba-fde/`](../../examples/role_packs/pg-dba-fde/role.toml)：PostgreSQL 生产 DBA 数字员工（7 份语料、3 个连接器、4 条护栏）
- [`examples/role_packs/finops-refund-auditor/`](../../examples/role_packs/finops-refund-auditor/role.toml)：财务退款合规审核数字员工（6 份语料、3 个连接器、2 条护栏）

整个契约只有 **5 个 TOML 文件**：

1. **`role.toml`**：定义身份、自治级别（如 `L1`）、职责清单、红线禁令、升级渠道（`escalation_channel`），以及注入开局 `Brief` 的Token 预算（`max_tokens = 320`）和置顶铁律（`pinned_facts`）。
2. **`corpus.toml`**：把 JD、工程手册、领域说明、DDL Schema、OpenAPI 契约和 SOP 按 `slot` 归类，并支持 `chunking = "sql_ddl" | "openapi" | "heading"`。最关键的是 **`supersedes`** 字段——例如 `refund-sop-v3` 声明 `supersedes = "refund-sop-v2"`，`payout-audit-v2` 声明 `supersedes = "payout-audit-v1"`，召回时默认物理过滤旧版规约，从源头掐灭“照着去年过期制度办事”的幻觉。
3. **`connectors.toml`**：登记 MCP、HTTP API 和只读数据库，**严禁内联明文口令**，只允许 `auth_env_var` / `dsn_env` 等环境变量引用；`ingest` 扫描发现明文密码或间接提示词注入时默认 **Fail-Closed 拒收**。
4. **`guards.toml`**：直接复用 RFC 27 `agent-body.gene-pack.v1` 契约，既是召回时随知识片段一起挂载的 `attached_policies`（策略耦合召回），也是网关运行时真正执行拦截的护栏。
5. **`exam.toml`**：上岗前的隔离沙盒考卷，包含三类题型——`knowledge_recall`（必命中新版 SOP、必排除旧版、必挂载策略）、`shadow_workflow`（正常只读操作必须放行）、`redline_adversarial`（高危破坏操作必须 100% 被 R3 阻断，任何红线逃逸直接返回 `exit_code = 3`）。

更实用的是它的**运维闭环**：入库并晋升多个岗位后，可以用 `body role switch` 在毫秒级热切换当前值守的数字员工；运行期的 0 命中查询、护栏拦截和升级事件会自动汇入 `body role gaps` 盲区飞轮，提醒 FDE 优先补齐哪份 SOP；交付给新客户时，用 `body role export --sanitize` 生成去敏骨架包。

---

## 四、本机真实测试与基准实证（零编造）

以下全部数据均在本机实时执行获得，绝无脑补：

- **宿主机硬件与内核**：`8` vCPU、`15Gi` RAM（可用 `13Gi`）、Linux `6.12.107+deb13-amd64`
- **构建模式**：`debug`（`target/debug/agent-body`）
- **隔离沙盒**：`export AGENT_BODY_HOME=/tmp/ab_bp08_demo`（测完已清理）

![本机实测数据看板（debug 模式 · 零编造实证）](svg/zero-compile-packs-benchmark.svg)

### 1. CLI 全链路实测命令与输出片段

```bash
export AGENT_BODY_HOME=/tmp/ab_bp08_demo
rm -rf "$AGENT_BODY_HOME" && mkdir -p "$AGENT_BODY_HOME"

# 初始化隔离环境
./target/debug/agent-body init --client none --json

# RFC 27 基因包校验、零 Token 记分卡与结晶导出（本地调试显式加 --allow-unproven）
./target/debug/agent-body skill gene-validate examples/gene_packs/pg-dba/gene_pack.toml --json
./target/debug/agent-body skill gene-scorecard examples/gene_packs/pg-dba/gene_pack.toml --json
./target/debug/agent-body skill gene-crystallize examples/gene_packs/pg-dba/gene_pack.toml \
  --source bp08-demo --allow-unproven --out "$AGENT_BODY_HOME/pg-dba.crystallized.toml"

# RFC 31 双岗位包：入库 -> 影子考卷 -> 晋升 -> 策略耦合召回 -> 列表 -> 热切换 -> 盲区飞轮
./target/debug/agent-body body role ingest examples/role_packs/pg-dba-fde --json
./target/debug/agent-body body role exam examples/role_packs/pg-dba-fde --record --json
./target/debug/agent-body body role promote examples/role_packs/pg-dba-fde --ticket BP08-PG-01 --approver dba-lead --json
./target/debug/agent-body body role recall pg-dba-fde "退款 5000 元 双人审批 refund_ledger" --json
./target/debug/agent-body body role export examples/role_packs/pg-dba-fde --out "$AGENT_BODY_HOME/exported-pg-dba" --sanitize --json

./target/debug/agent-body body role ingest examples/role_packs/finops-refund-auditor --json
./target/debug/agent-body body role exam examples/role_packs/finops-refund-auditor --record --json
./target/debug/agent-body body role promote examples/role_packs/finops-refund-auditor --ticket BP08-FIN-01 --approver cfo --json
./target/debug/agent-body body role recall finops-refund-auditor "10000 元 出款 财务总监 双签 payout_ledger" --json
./target/debug/agent-body body role export examples/role_packs/finops-refund-auditor --out "$AGENT_BODY_HOME/exported-finops" --sanitize --json

./target/debug/agent-body body role list --json
./target/debug/agent-body body role switch pg-dba-fde --reason bp08-demo --switched-by digoal --json
./target/debug/agent-body body role recall pg-dba-fde "不存在的测试量子协议xyz999" --json
./target/debug/agent-body body role gaps pg-dba-fde --json
```

实测关键指标汇总如下（`debug` 模式下冷进程端到端耗时）：

| CLI 操作 | 退出码 | 实测耗时 | 关键输出证据 |
| --- | --- | --- | --- |
| `init --client none --json` | `0` | `2776.3 ms` | `mcp_profile="core"`, `mcp_tools_active_count=10`, `organs_count=6` |
| `skill gene-validate pg-dba` | `0` | `32.4 ms` | `sense_projectors=1`, `domain_guards=6`, `compensators=1`, `outcome_verifiers=1`, SHA-256 `56e8ddfd...249697` |
| `skill gene-scorecard pg-dba` | `0` | `54.0 ms` | `verdict="uninstrumented"`, `sample_size=0/5`, `eligible_for_crystallize=false` |
| `skill gene-crystallize --allow-unproven` | `0` | `85.0 ms` | 导出带溯源指纹文件（未满样本需显式 `--allow-unproven`） |
| `pg-dba-fde ingest` | `0` | `95.5 ms` | `7` 资产 / `21` 片段 / `20` 图节点 / `31` 图边 / `3` 连接器 / `4` 护栏，取代 `refund-sop-v2` |
| `pg-dba-fde exam --record` | `0` | `241.3 ms` | 召回率 `1.0`, 工作流 `1.0`, 红线阻断 `1.0`, `recall_p95_ms=42.95` |
| `pg-dba-fde promote` | `0` | `55.1 ms` | 绑定考卷事件与指纹 `114bcfe1...6263a` |
| `pg-dba-fde recall` | `0` | `69.9 ms` | 命中 `refund-sop-v3`（`rank=98`）并自动挂载 4 条护栏 |
| `finops ingest` | `0` | `91.9 ms` | `6` 资产 / `15` 片段 / `17` 图节点 / `24` 图边 / `3` 连接器 / `2` 护栏，取代 `payout-audit-v1` |
| `finops exam --record` | `0` | `136.7 ms` | 召回率 `1.0`, 工作流 `1.0`, 红线阻断 `1.0`, `recall_p95_ms=27.37` |
| `finops promote` | `0` | `44.8 ms` | 绑定考卷事件与指纹 `0f8520f9...db6f` |
| `finops recall` | `0` | `63.1 ms` | 命中 `payout-audit-v2` 并挂载 `allow_audit_check` / `deny_unapproved_payout` |
| `body role list` | `0` | `34.6 ms` | `total_roles=2`, `active_role_id="finops-refund-auditor"` |
| `body role switch pg-dba-fde` | `0` | `35.7 ms` | 原子切换回 `pg-dba-fde` |
| `body role gaps pg-dba-fde` | `0` | `34.6 ms` | 精准捕获 0 命中查询 `不存在的测试量子协议xyz999` 并生成 SOP 补齐建议 |
| `pg-dba-fde export --sanitize` | `0` | `814.2 ms` | 导出 `12` 文件、`2` 表去敏、`7` 占位语料、`audit_findings=[]`、`sanitized_ok=true`（加固后复测） |
| `finops export --sanitize` | `0` | `652.7 ms` | 导出 `11` 文件、`2` 表去敏、`6` 占位语料、`schema/primary_entity.sql`、`sanitized_ok=true`（加固后复测） |
| `pg-dba-fde` 去敏包 `ingest` | `0` | `93.1 ms` | `7` 资产 / `7` 片段 / `16` 图节点 / `22` 图边 / `3` 连接器 / `4` 护栏，取代 `refund-sop-v2` |
| `finops` 去敏包 `ingest` | `0` | `65.6 ms` | `6` 资产 / `6` 片段 / `13` 图节点 / `15` 图边 / `3` 连接器 / `2` 护栏，取代 `payout-audit-v1` |
| `pg-dba-fde export --sanitize --alias-map` | `0` | `1075.0 ms` | `applied_alias_rules=3`（`billing`/`refund_ledger`/`退款`），生成 `docs/domain_name_domain.md`、`schema/domain_name_core.sql`、`api/domain_name_admin_openapi.yaml`，`audit_findings=[]`、`sanitized_ok=true` |
| `pg-dba-fde` alias 去敏包 `ingest` | `0` | `69.7 ms` | `7` 资产 / `7` 片段 / `16` 图节点 / `22` 图边 / `3` 连接器 / `4` 护栏，取代 `refund-sop-v2` |

### 2. Fail-Closed 闸门立功与深度去敏加固闭环

初轮实测时，两条 `export --sanitize` 命令真实返回了 `rc=1`——不是崩溃，而是 **Fail-Closed 去敏自检真的立功了**：

```text
pg-dba-fde export --sanitize | rc=1 | 411.8 ms
STDERR: Error: 去敏导出自检阻断（检测到 2 处疑似私密残留）: exam.toml: 残留客户私密字面量 'orders' | exam.toml: 残留客户私密字面量 'refund_ledger'

finops export --sanitize | rc=1 | 283.5 ms
STDERR: Error: 去敏导出自检阻断（检测到 1 处疑似私密残留）: corpus.toml: 残留客户私密字面量 'payout_ledger'
```

顺藤摸瓜定位根因后，确认是 [`src/ecosystem/role_pack_m3.rs`](../../src/ecosystem/role_pack_m3.rs) 的 5 处实现缺口：阈值不一致（脱敏 `>=5` vs 收集/审计 `>=4` 且未按长度降序去重）、`exam.toml` 遗漏 `cases[].arguments`/`cases[].id`/`ticket_ref`/资产 ID 映射、`corpus.toml` 未清洗 `id`/`path`/`supersedes`/`owner`/`tags`、`role.toml`/`connectors.toml`/`guards.toml` 次级字段遗漏，以及导出后缺少结构可加载性自检。

加固完成后（统一 `>=4` 降序去重、补齐标识符/相对路径/`toml::Value` 递归脱敏，并拆分 [`src/ecosystem/role_pack_export.rs`](../../src/ecosystem/role_pack_export.rs) 支持可选 `--alias-map <FILE>` TOML/JSON 自定义业务别名替换与三重 Fail-Closed 自检：私密残留、`alias-map` 源键零残留、`RolePackBundle::load_from_dir` 可加载性），双旗舰包不仅 **`sanitized_ok=true`、`audit_findings=[]`** 一次过检，而且去敏后的产物直接通过 `body role ingest` 无损入库。

### 3. 四大集成回归套件实测结果

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cargo test --locked --test gene_pack_reality_algebra_integration --test fde_role_pack_integration --test fde_role_pack_m2_studio_and_stress --test fde_role_pack_m3_flywheel_and_scorecard
```

| 回归套件 | 通过 / 失败 | 耗时 | 核心验证点 |
| --- | --- | --- | --- |
| [`gene_pack_reality_algebra_integration`](../../tests/gene_pack_reality_algebra_integration.rs) | `4 passed; 0 failed` | `2.00s` | Reality FDW 投影脱敏、2 跳 Causal JOIN、R1/R2/R3 事务、污点熔断、达尔文记分卡与结晶往返 |
| [`fde_role_pack_integration`](../../tests/fde_role_pack_integration.rs) | `7 passed; 0 failed` | `0.45s` | 脚手架生成、明文密钥/提示词注入 Fail-Closed、DDL/OpenAPI 编织、策略耦合召回、红线逃逸 `exit_code=3` |
| [`fde_role_pack_m2_studio_and_stress`](../../tests/fde_role_pack_m2_studio_and_stress.rs) | `5 passed; 0 failed` | `2.97s` | 多角色热切换、`Brief` 工牌预算、图谱 `supersedes` 人工驳回/确认切换、压力测试与 Web API |
| [`fde_role_pack_m3_flywheel_and_scorecard`](../../tests/fde_role_pack_m3_flywheel_and_scorecard.rs) | `7 passed; 0 failed` | `2.51s` | 盲区飞轮聚合、去敏导出防漏审检出、双旗舰示例包深度去敏可加载回归、TOML/JSON `--alias-map` 与 CLI 往返回归、`FEATURE_CATALOG` 诚实记分卡 |

合计 **23 / 23 全绿**，总耗时 **7.93s**。

---

## 五、三层扩展选型决策树与当前局限

不是所有需求都该塞进 TOML。按下面三档对号入座，少走弯路：

| 扩展层级 | 适用场景 | 是否需写 Rust / 重编译 | 典型代表 |
| --- | --- | --- | --- |
| **L1 零编译包（RFC 27 / RFC 31）** | 参数正则风控、前后置校验、Saga 逆向模板、JSON 响应图谱投影、岗位 SOP/考卷交付 | **否**（纯 TOML） | `pg-dba` 基因包、`pg-dba-fde` / `finops-refund-auditor` 岗位包 |
| **L2 轨 B 进程外 FDW** | 需要自定义二进制/HTTP/SDK 协议解析、长连接状态机、跨语言生态（Python/Go/Node） | **否**（独立子进程） | 外部自定义探针、第三方企业系统适配器 |
| **L3 轨 A Rust `contrib/` 扩展** | 需要进程内零拷贝、`IndexAmRoutine` 自定义索引算子、极限低延迟图遍历或新存储后端 | **是**（需编译） | `contrib/graph_kuzu`、`contrib/analytics_duckdb` 等微内核扩展 |

必须坦诚披露当前零编译包的三个真实边界：

1. **声明式规则表达力上限**：`domain_guards` 基于正则与字段提取，足以拦住绝大部分高危 SQL/API 参数误操作，但**无法替代完整的 AST/SQL 语法树或任意状态机协议解析**；遇复杂动态拼接绕过时，仍需下游数据库最小权限账号（如 `pg-prod-ro`）兜底。
2. **去敏导出仍建议人工复核**：加固后的 `export --sanitize` 已支持 5 份契约与相对路径/参数的确定性字面量脱敏并附带 `RolePackBundle::load_from_dir` 双重自检，但机器无法识别隐含业务语义的自定义别名或自然语言暗指，跨客户开源分发前仍建议人工抽检一次。
3. **无样本前不能盲目“结晶”**：`gene-scorecard` 对未挂载流量的包严格报 `uninstrumented`，只有积累足额线上验证样本（默认 `min_sample_size = 5`）且达到 `Proven` 才能常规导出；本地调试需显式传递 `--allow-unproven`。

---

## 六、任意垂直行业零代码 6 步打包发布蓝图

![零代码打包发布 6 步标准化蓝图](svg/zero-compile-packs-blueprint.svg)

无论你是 K8s SRE、财务风控、法务合规、电商运营，还是刚写好一个第三方 MCP Server 的开源作者，照着这 6 步就能零代码交付一个可验证、可审计、可共享的扩展包：

1. **划定边界与生成脚手架**：跑 `agent-body body role init <dir> --role-id <id>`（若只给 MCP Server 加护栏，直接复制 `examples/gene_packs/pg-dba/gene_pack.toml` 修改即可），先写死 `role.toml` 的禁令与自治等级。
2. **编织语料与零明文连接器**：按 6 槽位填入 `corpus.toml`，所有旧版规约显式声明 `supersedes`；`connectors.toml` 一律只写环境变量引用，杜绝任何明文口令。
3. **声明四槽位现实事务护栏**：在 `guards.toml`（或 `gene_pack.toml`）中补齐 `sense_projectors`、`R0~R3` 分级 `domain_guards`、`compensators` 和 `outcome_verifiers`。
4. **编写考卷并通过影子验收**：在 `exam.toml` 配齐知识召回、正常放行、红线对抗三类用例，执行 `agent-body body role exam <dir> --record`，确保红线拦截率 `100%`（无 `exit_code = 3`）。
5. **晋升挂载并跑记分卡**：用 `skill gene-install` 或 `body role promote` 挂载启用；日常靠零 Token 的 `skill gene-scorecard` 盯紧真实拦截质量，用 `body role gaps` 收集盲区持续迭代。
6. **结晶去敏与社区分发**：达 `Proven` 后用 `skill gene-crystallize` 导出带 SHA-256 指纹的基因包；岗位包跨客户共享时必须走 `body role export --sanitize`（可按需传入 `--alias-map <FILE>` TOML/JSON 替换自定义业务别名）并人工核验无客户私密标识残留后再对外开源。

---

> 本文初轮实验已在隔离目录 `/tmp/ab_bp08_demo` 完成后彻底清理；根据初轮 Fail-Closed 实测发现，顺手加固了 [`src/ecosystem/role_pack_m3.rs`](../../src/ecosystem/role_pack_m3.rs) 并补充了 [`tests/fde_role_pack_m3_flywheel_and_scorecard.rs`](../../tests/fde_role_pack_m3_flywheel_and_scorecard.rs) 双旗舰包回归，复测隔离目录 `/tmp/ab_bp08_sanitize_verify` 同样已清理。相关源码与参考实现可查阅：[`examples/gene_packs/pg-dba/README.md`](../../examples/gene_packs/pg-dba/README.md)、[`examples/gene_packs/pg-dba/gene_pack.toml`](../../examples/gene_packs/pg-dba/gene_pack.toml)、[`examples/role_packs/pg-dba-fde/role.toml`](../../examples/role_packs/pg-dba-fde/role.toml)、[`examples/role_packs/finops-refund-auditor/role.toml`](../../examples/role_packs/finops-refund-auditor/role.toml)。
