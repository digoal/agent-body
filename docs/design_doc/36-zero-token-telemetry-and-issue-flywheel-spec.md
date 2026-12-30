# RFC 36：零 Token 硬摩擦采集与 GitHub Issue 自进化飞轮规范

- **状态**：已采纳并落地（方案 B · Phase 1 + Phase 2）
- **日期**：2026-12-30
- **关联规范**：
  - [16-dual-domain-audit-and-self-evolution-spec.md](16-dual-domain-audit-and-self-evolution-spec.md)（双域审计与演进引擎）
  - [20-plugin-microkernel-architecture-spec.md](20-plugin-microkernel-architecture-spec.md)（微内核红线：零冗余表/SPI/MCP 工具）
  - [35-core-contract-and-contrib-enterprise-adapters-spec.md](35-core-contract-and-contrib-enterprise-adapters-spec.md)（Core 契约边界）

---

## 1. 背景、第一性原理与 5 大 GAP

所有安装了 `agent-body` 的数字员工都在真实生产中持续触发 CLI、MCP、Hook、蒸馏与检索路径。若让数字员工在干业务活时顺手“写反馈”，会产生三个反噬：
1. 额外消耗业务 Token 并污染主会话上下文；
2. 模型临场吐槽多为主观幻觉，维护者无法复现与修复；
3. 多机遇到同一缺陷时各自开单，会迅速制造重复 Issue 垃圾。

因此，**第一性原理**是：把日常运行摩擦做成 **0 Token、0 感知、确定性的副产品**，仅在低频“生成单题 Issue 草案”阶段引入模型，并辅以**跨机稳定指纹去重 + 白名单脱敏 + 人类确认门禁**。

相对既有 [evolution_collector.rs](../../src/feedback/evolution_collector.rs) 与 [failure_harvest.rs](../../src/hooks/failure_harvest.rs)，本规范填平 5 个 GAP：

| 编号 | 既有能力 | 缺失 GAP | RFC 36 解法 |
| --- | --- | --- | --- |
| G1 | 主要收割业务命令报错 | 缺少本体自故障、蒸馏回读、召回失效重试、参数摩擦探针 | 补齐 6 类硬摩擦信号采集与 `record_friction_signal_best_effort` |
| G2 | 导出全局体检 `evolution_digest.md` | 不是面向 GitHub 的“一题一单”可复现 Issue | 新增 `body issue-candidates` 与 `body issue-draft` |
| G3 | 仅支持单机样本 SHA-256 去重 | 多机重复遇到同一缺陷仍会重复建单 | 跨机稳定指纹 `ab-fp:<12hex>` + `gh` 查重转 `+1` 评论 |
| G4 | `SecretRedactor` + 路径掩码 | 不拦私有 IPv4、邮箱、DSN/URL、裸绝对路径 | L0/L1/L2 三级隐私外发分级 + 骨架化 + fail-closed 复检 |
| G5 | 无标准提单工作流 | 缺模型隔离起草与人工确认闭环 | 沉淀 `skills/agent-body-issue-reporter/SKILL.md` |

**微内核红线**：
- **0 新 SQLite 表**（维持 33 张，复用 `audit_events`、`kernel_event_log` / `hook_telemetry`、`feedback_items`）；
- **0 新 Storage SPI**（维持 `66 + 13`）；
- **0 新顶层 MCP 工具**（维持 47）；
- **0 新顶层 CLI 组**（维持 34，在 `body` 下新增子命令 `issue-candidates` / `issue-draft`）；
- **0 日常 LLM Token**（采集、骨架化、指纹归并、草案模板生成均 100% 确定性无模型调用）。

---

## 2. 六类 0-Token 硬摩擦信号矩阵与采集红线

| 类别 (`category`) | 0-Token 确定性采集源 | 严重度 | 对应优化方向 |
| --- | --- | --- | --- |
| `self_fault` | `audit_events` 中 `mcp_call`/`web_api`/`daemon`/`storage`/`config_warn` 失败；`hook_telemetry` `self_fault`；`G1`/`G2` 护栏触发 | `P0` | 修复稳定性/崩溃 Bug |
| `guard_fp` | `hook_pre_guard (blocked)` 后 60s 内同 `target_id` 出现 `hook_post_exec (success)`；`hook_telemetry` `guard_fp` | `P1` | 校准 `shell_guard` / `shell_shim` |
| `waste_signal` | `hook_telemetry` `distill_reread`/`recall_waste`；`body_brief`/`body_memory_search`/`body_asset_search` 后 60s 内原生 `rg`/`grep`/`read_file` 同目标重试；`hook_post_recovery (failed)` | `P1`/`P2` | 优化召回、蒸馏与自愈处方 |
| `dx_friction` | `hook_telemetry` `dx_friction`；`audit_events` 含 `CLI_USAGE_ERROR` / `-32602` / `invalid_params` | `P2` | 对齐 `--help`、MCP Schema 与文档 |
| `perf_regression` | `elapsed_us >= 100_000`；Shadow A/B `body_regressions`/`stale_hits`；`slow_drift_alerts`；`FeatureVerdict::Harmful` | `P0`/`P1` | 修复性能回归与缓存陈旧 |
| `capability_gap` | `missing_capability_clusters` 与未关闭 `feedback_items` | `P2` | 指导 Roadmap 与新能力立项 |

**绝对禁采红线**：
- 业务对话正文、用户源码片段、真实文件名/目录名；
- SQL 条件、URL query、内网 IP/域名、表名、客户名；
- 任何环境变量值、Token、API Key、邮箱、人员姓名。

**参数骨架化（Skeletonization）**：入库与外发前强制将动态值归一化为占位符（`<HOME>` / `<WORKSPACE>` / `<PATH>` / `<IP>` / `<EMAIL>` / `<URL>` / `<UUID>` / `<NUM>` / `<STR>`），既保留排障骨架又从源头消灭泄漏。

---

## 3. 跨机去重指纹规范

```text
minor_ver = "<major>.<minor>"           # 例：1.5.1 -> 1.5（跨补丁版本聚合）
normalized_key = skeletonize_error_code(raw)  # 归一化路径/IP/数字/UUID/引号字面量，截取 <=64 字符
ab-fp:<12hex> = sha256("v1|<category>|<component>|<normalized_key>|<minor_ver>")[0..12]
```

- 同一缺陷在 `1.5.1` 与 `1.5.2` 上、在不同宿主机路径与内网 IP 下，生成**完全一致**的 `ab-fp:<12hex>`；
- Issue Markdown 末尾固定嵌入隐藏指纹标记 `<!-- ab-fp:<12hex> -->`，便于 `gh issue list --state all --search "ab-fp:<12hex>"` 精确查重。

---

## 4. 三级隐私分级与 Fail-Closed 复检

| 等级 | 输出内容 | 默认 |
| --- | --- | --- |
| `L0` | 仅指纹、分类、严重度、组件、计数、环境矩阵（**零证据文本**） | 否 |
| `L1` | `L0` + 最多 3 条骨架化且 `<=180B` 的脱敏证据行 | **是** |
| `L2` | 供本地排障审阅，仍强制执行 `SecretRedactor` + 路径/IP/邮箱/URL 掩码 | 否 |

外发前（`collect_candidates` 与 `build_draft`）强制执行 `verify_clean_for_outbound` **fail-closed 复检**：
- 零残留 `SecretRedactor` 命中密钥；
- 零原始 `$HOME` 路径；
- 零私有/回环 IPv4（`10.x` / `172.16-31.x` / `192.168.x` / `127.x`）；
- 零邮箱地址。
任意一项未通过即返回 `Err` 并阻断落盘/输出。

---

## 5. 四层漏斗架构

```text
[Layer 0 · 热路径 0 Token]  MCP / Hook / CLI 异常点调用 record_friction_signal_best_effort（先骨架化再沉降到 hook_telemetry）
          │
          ▼
[Layer 1 · 离线聚合 0 Token] body issue-candidates：6 类信号采集 -> ab-fp 归并 -> P0>=1 / 其余>=min_count 晋级 -> L0/L1 复检
          │
          ▼
[Layer 2 · 低 Token 起草]    body issue-draft 输出脱敏单题模板 -> 可选交给模型仅基于该 JSON 润色（物理隔离原始库与源码）
          │
          ▼
[Layer 3 · 去重与闭环门禁]   gh 指纹查重：命中 -> 追加 +1 环境矩阵评论；未命中 -> 人类确认 (y/N) 后创建 Issue -> 升级后 ReplayBench 验闭环
```

---

## 6. CLI 与 Skill 契约

- **CLI 子命令**（挂在 `agent-body body` 下）：
  - `agent-body body issue-candidates [--window 14d] [--min-count 3] [--tier l1] [--category <cat>] [--repo digoal/agent-body] [--json]`
  - `agent-body body issue-draft [--fingerprint ab-fp:xxx] [--window 14d] [--min-count 1] [--repo digoal/agent-body] [--out <path>] [--json]`
- **配套 Skill**：[skills/agent-body-issue-reporter/SKILL.md](../../skills/agent-body-issue-reporter/SKILL.md)
  - 固化「0-Token 候选拉取 → 物理隐私隔离 → `gh` 指纹查重（命中转 `+1` 评论） → 人类确认建单 → ReplayBench 闭环」4 步标准工作流。

---

## 7. 验收标准

1. **零新增内核资产**：33 表、66+13 SPI、47 MCP 工具、34 顶层 CLI 组均保持不变；
2. **跨机与跨补丁指纹一致**：单元测验证 `1.5.1 == 1.5.2 != 1.6.0`、路径/IP 归一化后指纹一致；
3. **零泄漏 fail-closed**：伪造 `sk-...`、`Bearer ...`、Postgres DSN、私有 IPv4、邮箱、真实 `$HOME` 在 `issue-candidates` 与 `issue-draft` 输出和落盘 Markdown 中出现次数严格为 `0`；
4. **全量门禁通过**：`issue_flywheel` 单元测试、`rfc36_zero_token_issue_flywheel` 隔离空 `HOME` 集成测试、`api::mcp`、`hooks::bridge` 与 `make quality-gate` 全部通过。
