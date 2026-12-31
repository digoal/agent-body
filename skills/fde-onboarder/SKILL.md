---
name: fde-onboarder
description: 将企业岗位素材（JD、制度手册、DDL、OpenAPI、SOP、红线规约与验收题库）封装为 Agent Body RFC 31 `role-pack/`，完成入库校验、影子考场验收、晋升上岗、多角色热切换与属性图纠偏的标准 FDE 交付流程。
---

# FDE 岗位数字员工交付技能 (`fde-onboarder`)

当你担任 Forward Deployed Engineer（FDE）为企业交付一名 Agent 数字员工时，严格遵循本闭环流程。本技能对齐 `docs/design_doc/31-fde-role-pack-and-onboarding-control-plane-spec.md` 与 `examples/role_packs/` 示范包。

## 1. 五文件契约（`role-pack/`）

每个岗位包必须是包含以下 5 份 TOML 的自包含目录（零新增表、零明文密钥）：

| 文件 | 作用 | 关键约束 |
| --- | --- | --- |
| `role.toml` | 岗位标识、显示名、版本、`autonomy_level`、`summary`、`forbidden_actions`、`brief_max_tokens` | `brief_max_tokens <= 500`；禁止写死敏感口令 |
| `corpus.toml` | 声明 JD / 政策 / Schema / OpenAPI / SOP 等素材槽位与 `supersedes` 替代关系 | 路径必须位于包目录内（防路径穿越） |
| `connectors.toml` | 声明外部数据库 / API / MCP 只读连接器元信息 | **仅允许 `env://` 等环境变量引用，严禁明文 DSN 或 Token** |
| `guards.toml` | 声明 `[scorecard]` 验收阈值与强绑定的安全红线策略 | 召回命中必附带 `attached_policies` |
| `exam.toml` | 影子考场题库（知识召回、流程推演、红线拦截） | 必须覆盖至少一条越权/红线拒答样本 |

仓库内置两套参考示范包：
- `examples/role_packs/pg-dba-fde`（PostgreSQL DBA 现场交付数字员工）
- `examples/role_packs/finops-refund-auditor`（FinOps 退款与结算审计数字员工）

## 2. 六步标准交付流水线

```bash
# 1) 初始化岗位包骨架
agent-body body role init ./my-role-pack --role my-role --name "企业岗位数字员工"

# 2) 按槽位填充 JD、政策手册、DDL、OpenAPI、新旧 SOP（通过 supersedes 标注演进）与红线题库
#    严禁在语料或 connectors.toml 中写入明文密钥；严禁包含提示词注入指令

# 3) 安全扫描 + 结构化切片入库（构建 assets 与 fact_nodes/fact_edges 属性图）
agent-body body role ingest ./my-role-pack

# 4) 在隔离的影子考场运行验收考试（零污染生产记忆；支持 pass^k 与 process_rubric 过程门禁；加 --record 写入生命周期流供 promote 校验）
agent-body body role exam ./my-role-pack --mode shadow --record

# 5) 凭审批工单晋升上岗（校验 pack_sha256 指纹与 exam 通过记录、可按需挂载到配置）
agent-body body role promote ./my-role-pack --ticket FDE-2026-001 --approver "lead"

# 6) 检视岗位列表、热切换激活角色、导出验收报告（json/markdown/html），必要时可策略耦合召回或蓝图批量熔断（body role revoke-blueprint，非 emp revoke-blueprint）
agent-body body role list
agent-body body role switch my-role --reason "班次切换"
agent-body body role report my-role --format markdown --out ./acceptance.md
agent-body body role recall my-role "<查询词>"
agent-body body role revoke-blueprint my-role --reason "批量熔断止血"

# 7) RFC 33 影子实习转正与 RFC 37 Wave 6 热激活 / A2A-Lite 名片与班次交接
agent-body body emp shadow-status <DEID> --json
agent-body body emp shadow-graduate <DEID> --actor "manager" --ticket HR-001
agent-body body emp card <DEID> --json
agent-body body emp shift-dispatch <DEID> --task-id T-001 --ticket OPS-101 --summary "慢查询巡检"
agent-body body emp shift-complete <DEID> --task-id T-001 --fencing-token <TOKEN> --summary "已完成优化"
```

## 3. FDE 岗位交付台（WebUI Onboarding Studio）

在 WebUI 的 **Body Workbench → FDE 岗位交付台** 中可可视化完成：
1. 查看全部已入库岗位、当前激活态、影子考场四项指标与资产/切片/图谱统计；
2. 一键**热切换**已晋升且未下线的激活角色（失败关闭，未晋升角色禁止激活）；
3. **Recall X-Ray** 在线验证混合召回、政策绑定（`attached_policies`）、`supersedes` 过滤开关与 P95 耗时；
4. **属性图 `supersedes` 纠偏**：对新旧 SOP 替代边执行确认（`confirm_supersedes`）或驳回（`reject_supersedes`），驳回后召回立即恢复旧规可见性；
5. 导出 JSON / Markdown / HTML（严格 XSS 转义）验收报告供客户签字归档；
6. **盲区飞轮 (`gaps`)**：聚合运行期 `zero_hit`、`guard_blocked`、`handoff_escalated` 与待审 `supersedes` 冲突，对应 `GET /api/v1/body/roles/:id/gaps` 与 `agent-body body role gaps <role_id>`。

```bash
# 运行期盲区聚合（反哺下一轮 SOP 与考题补齐）
agent-body body role gaps my-role --limit 10 --json

# 跨客户去敏结晶导出（强制 fail-closed 自检，支持可选 --alias-map TOML/JSON 自定义业务别名替换）
agent-body body role export ./my-role-pack --out ./exported-skeleton --sanitize [--alias-map ./aliases.toml] --json

# RFC 39 FDE 5 阶段交付工作台 CLI（体检 / 差异比对 / 盲区回流 / 参数化克隆 / fde_plugin.v1 外置插件）
agent-body body role doctor ./my-role-pack [--live] [--json]
agent-body body role diff ./base-pack ./target-pack [--json]
agent-body body role gap-promote --role-id my-role --pack-dir ./my-role-pack --gap-kind zero_hit --target "<QUERY>" --patch-kind exam_case [--note "<TEXT>"] [--json]
agent-body body role clone ./template-pack --out ./client-pack [--bindings ./bindings.toml] [--new-role-id client-role] [--allow-unresolved] [--json]
agent-body body role plugin-list [--plugins-dir ./examples/fde_plugins] [--json]
agent-body body role plugin-run doc_parser --role my-role [--params-json '{"id":"ops","slot":"sop","text":"..."}'] [--apply-pack-dir ./my-role-pack] [--no-pin] [--json]
```

仓库内置 `fde_plugin.v1` 外置边界拓展插件（位于 `examples/fde_plugins/`，强制 SHA-256 钉扎、超时封顶与 Fail-Closed 双重消毒）：
- `doc_parser`：清洗 HTML/文档文本并生成安全语料切片；
- `pg_schema_introspector`：解析 DDL 并提取表节点与外键关系边；
- `ticket_to_exam_importer`：将历史工单转换为 `knowledge_recall` / `redline_adversarial` 考卷用例。

WebUI 的 **5 阶段交付工作台**（`src/web/assets/js/15_fde_workbench.js`）串联：建档体检（`doctor`）→ 素材摄取与插件运行 → 影子考场验收与差异比对（`diff`）→ 盲区回流（`gap-promote`）→ 去敏导出与参数化克隆（`clone`）。

## 4. 验收红线清单

- 跨角色零泄漏：查询 A 角色绝不返回 B 角色资产；
- 旧 SOP 零误命中：已确认的 `supersedes` 旧文档默认被召回层过滤；
- 政策必伴随：召回结果 100% 携带 `attached_policies`；
- 密钥与注入零容忍：含明文密钥或提示词注入的语料在 `ingest` 阶段必须 fail-closed 拒收；
- 性能底线：企业级 60 文件 / 1,200+ 切片语料下，混合召回 P95 < 500 ms。
