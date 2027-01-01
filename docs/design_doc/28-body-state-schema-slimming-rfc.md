# RFC 28：`body_state` 巨型多态 Schema 渐进式减税与领域拆分方案

> **状态**：Phase 1 已在 `v1.4.3` 落地；**Phase 2 已在 `v1.5.0` 落地**（47 原生 MCP 工具，`dev=21` / `ops=23` / `full=47`，`core=10` 冻结 `< 4 KiB`）  
> **关联审计**：数字员工体系化实测（2026-12-28）P1 项——拆解 `body_state` Schema 税与传参幻觉  
> **契约红线**：`v1.4.x` 保持 43 个 MCP 工具契约与 `core10 < 4 KiB` 不变，任何拆分须经 `evolution_manifest`、`citizen_sync` 与 `m3_conformance_kit` 全量放行

---

## 一、第一性原理诊断与实测基线

当前 `body_state` 作为全站多态中枢，把连续性交接、记忆治理、手工事实图谱写入、多 Agent 协作回执、技能金库、性能体检与运行态开关扁平塞进同一个 `inputSchema.properties` 中。

`v1.4.3` 拆分前实测（`agent-body init --profile <P> && agent-body mcp` `tools/list` 紧凑 JSON 字节）：

| Profile | 工具数 | `tools/list` 总字节 | `body_state` 字节 | `body_state` 占比 | `action` 数 | `properties` 数 |
|---|---:|---:|---:|---:|---:|---:|
| `core` | 10 | 3,589 B | 1,008 B | 28.1% | 7 | 23 |
| `dev` | 18 | 29,844 B | 13,588 B | **45.5%** | 60 | **143** |
| `ops` | 20 | 31,766 B | 13,913 B | **43.8%** | 81 | **143** |
| `full` | 43 | 49,865 B | 13,913 B | 27.9% | 81 | **143** |

**核心矛盾**：
1. **单工具上下文税过高**：在 `dev` 与 `ops` 档位下，单个 `body_state` 占掉了超过 43% 的工具 Schema 字节数，挤占瞬态大脑（LLM）的有效推理上下文。
2. **扁平属性引发传参幻觉**：143 个跨领域可选字段并列暴露，LLM 在调用 `handoff_save` 或 `memory_detail` 时容易误填其他领域的字段（如 `label` / `target_kind` / `shadow_primary`）。
3. **语义契约漂移风险**：例如 `memory_detail` 运行时默认 `include_revisions = true`，但扁平 Schema 中长期残留 `"default": false`，容易误导调用方。

---

## 二、分阶段治理路径

### Phase 1（`v1.4.3` 已实施）：零破坏渐进式减税

不改变工具名、不改变 43 工具契约、不改变 `core10` / `ops` / `full` 行为，仅做两项确定性收口：

1. **按 `dev` Profile 裁剪仅 `ops`/`full` 可用的 19 个无关属性**（`DEV_EXCLUDED_BODY_STATE_PROPERTIES` in `src/api/mcp_schemas.rs`）：
   - `format`、`mode`、`shadow_primary`、`mcp_profile`、`hybrid`、`use_fuzzy_index`、`fuzzy`、`auto_heal`、`hard`、`trust_level`、`contradiction_refs`、`label`、`set_baseline`、`snap_a`、`snap_b`、`report_id`、`vs_baseline`、`target_kind`、`target_id`。
   - 保留 `dev` 实际仍会使用的字段：`window`（`feature_scorecard`）、`snapshot_id`（`undo_rollback`）、`receipt_id`（`work_receipt_verify`）、`wake_mode`（`skill_wake`）、`include_revisions`（`memory_detail`）。
   - `ops` 与 `full` 保留全部 143 个属性，确保零破坏兼容。
2. **对齐 `include_revisions` 默认值**：将 `src/api/mcp_schemas_ops.rs` 中 `include_revisions` 的 `default` 从 `false` 同步为 `true`，与运行时行为一致。

### Phase 2（`v1.5.0` 已落地）：4 领域内聚拆分 + 兼容转发层

已在 `v1.5.0` 通过 `src/api/mcp_schemas_domains.rs` 将 `body_state` 的 81 个 action 按职责互斥拆分为 4 个领域工具，并在投影层对超过 24 字符的参数说明做前缀压缩（不改动 `src/api/mcp_schemas_ops.rs` 规范 Schema）。`tools/list` 紧凑 JSON 实测：

| Profile | `v1.4.3` 工具数 | `v1.4.3` 总字节 | `v1.5.0` 工具数 | `v1.5.0` 总字节 | 最大单工具（原 `body_state` → 领域工具） |
|---|---:|---:|---:|---:|---:|
| `core` | 10 | 3,589 B | 10 | **3,589 B** | `1,008 B` → **`1,008 B`**（冻结 `< 4 KiB`） |
| `dev` | 18 | 29,844 B | 21 | **28,613 B** | `13,588 B` → **`3,936 B`**（`-71.0%`） |
| `ops` | 20 | 31,766 B | 23 | **31,667 B** | `13,913 B` → **`3,966 B`**（`-71.5%`） |
| `full` | 43 | 49,865 B | 47 | **63,196 B** | 43 历史 + 4 领域（每领域 `<= 3,966 B`） |

各领域工具实测明细（`src/api/mcp_schemas_domains.rs::tests::domain_tools_stay_within_4kib_in_dev_and_ops` 实跑；所有领域工具紧凑 JSON 均 `<= 4,096 B`）：

| 新工具名 | 覆盖 `action` 范围（示例） | `dev` 字节 / action / props | `ops` & `full` 字节 / action / props |
|---|---|---:|---:|
| `body_handoff` | `handoff_save`、`handoff_resume`、`locks`、`task_claim`、`task_release`、`task_list`、`session_resources`、`session_register_resource`、`session_reclaim` | `2,474 B` / 9a / 34p | `2,474 B` / 9a / 34p |
| `body_governance` | `memory_quarantine`、`memory_demote`、`memory_restore`、`memory_demoted`、`memory_conflicts`、`memory_override`、`memory_detail`、`memory_quality`、`memory_boost`、`memory_downweight`、`memory_govern`、`memory_trust_update`、`audit_pending_intents`、`undo_list`、`undo_rollback`、`preflight_edit`、`taint_status`、`taint_clear`、`work_receipt_*`、`idempotency_list` | `3,165 B` / 18a / 31p | `3,492 B` / 22a / 34p |
| `body_fact_write` | `fact_asset_upsert`、`fact_segment_upsert`、`fact_segment_delete`、`fact_node_upsert`、`fact_node_delete`、`fact_nodes_list`、`fact_edge_upsert`、`fact_edge_delete`、`fact_edge_feedback`、`fact_edges_list`、`asset_segments` | `3,929 B` / 11a / 43p | `4,014 B` pure (`4,035 B` wire) / 11a / 45p |
| `body_ops_state` | `manifest`、`vitals`、`envelope`、`heal`、`peers`、`runtime_mode`、`runtime_status`、`ab_report`、`ab_compare`、`perf_*`、`metrics`、`sessions`、`tool_stats`、`statements`、`dashboard`、`skill_*`、`artifacts_*`、`artifact_*`、`anti_entropy_*`、`evolution_*`、`sovereign_ledger`、`feature_scorecard` | `2,687 B` / 22a / 32p | `3,858 B` / 39a / 48p |

> 诚实说明：按“零丢字段、全部 81 个 action 互斥完备覆盖”原则，`v1.5.1` 补齐 `body_fact_write` 缺失的 `label`/`name`/`description`/`fencing_token` 4 个字段后，4 个领域工具在纯 Schema 与 stdio wire（含 `defer_loading:true` `+21 B/tool`）双口径下均严格控制在 `<= 4,035 B <= 4,096 B` 以内；当前 `properties` 在零丢字段约束下为 `31p~48p`（后续如进一步细分可继续收敛至 `<= 35p`）。

**向后兼容与废弃窗口**：
- `v1.5.x` 期间保留 `body_state` 作为 **Thin Facade**（隐藏在 `tools/list` 之外或仅在 `legacy` 开关下暴露），并在 `tools/call` 入口按 `action` 零拷贝转发到上述 4 个新工具，同时在响应头/注解追加 deprecation 提示。
- `core10` 保持精简 10 工具不变（`tools/list < 4 KiB`）；若需新增，须单独走 RFC 与 `m3_conformance_kit` 评审。
- **`v1.7.0` (`removal_target = "v1.7.0"`)** 评估下线 `body_state` 转发层（前提：`hook_telemetry` 连续 30 天零外部 `body_state` 调用）。
- **Wave 8 更新注记（`v1.6.0`）**：随着 RFC 39–41 并入，当前 `ALL_BODY_STATE_ACTIONS` 为 **`101` 个 action**（`dev` `74` 个），`47/47` 工具均已附带标准 MCP `annotations`；`core` 为 **`4,024 B`**（`< 4,096 B`），4 个领域工具在 `dev`/`ops` 档均 **`<= 4,042 B <= 4,075 B`**（`body_handoff` 16a、`body_governance` 35a、`body_fact_write` 11a、`body_ops_state` 39a）。

---

## 三、门禁与验收清单（Phase 2 启动前必检）

1. **`evolution_manifest.py --check`**：同步工具总数快照、活跃文档与 `EVOLUTION_GUIDE.md`（预期 0 drift）。
2. **`citizen_sync.py --audit`**：确保 `CC-1` ~ `CC-9` 全绿，尤其 `CC-3_tests_matrix_vs_docs` 与 `CC-5_deck_generators_dynamic_ssot`。
3. **契约与并发回归**：
   - `tests/wave4_enterprise_digital_employee_integration.rs`（验证 `core` 档位冻结与 `dev`/`ops`/`full` 权限边界）。
   - `tests/m3_conformance_kit.rs` 与 `tests/ecosystem_integration.rs`。
4. **量化验收阈值**：
   - `core` 档位 `tools/list` 紧凑 JSON 严格 `< 4,096 B`。
   - 单工具紧凑 JSON 严格 `≤ 4,096 B`（`v1.5.1` 含 wire `defer_loading:true` 最大 `4,035 B`）；`properties` 以 `≤ 35p` 为目标，当前在零丢字段约束下为 `31p~48p`。
   - `dev` / `ops` 档位下 LLM 传参校验失败率（`invalid argument` / unknown field）较拆分前下降。
