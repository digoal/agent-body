# ADR: 冻结非旗舰 `contrib/` 扩展与精简发行版（R6-2 / T4 架构减法裁决）

- **状态**: 已采纳（R6-2 · T4 生效）
- **决策日期**: 2026-12-06
- **关联路线图**: [roadmap-endgame-m0-m4.md](../src_doc/roadmap-endgame-m0-m4.md) (`T4`)

---

## 1. 背景与现状盘点

在 Phase 70~80 期间，同仓共孵化了 `3` 个纯微内核 crate（`kernel/`）、`12` 个周边扩展（`contrib/`）与 `3` 个零 C++/DuckDB 精简发行版（`distributions/`）。R6-2 / T4 对全仓真实消费者做了逐包审计：

1. **旗舰主干 (`agent-body` 根包 `Cargo.toml`)**：仅实际消费 **2 个** `contrib/` 扩展：
   - `contrib/mem_pg_tx`（PostgreSQL 事务级海马体）
   - `contrib/graph_relate`（嵌入式 openCypher 图谱引擎）
2. **三大精简发行版 (`distributions/`)**：消费 **9 个** 领域探针 / Hook / FDW / 可观测扩展：
   - `distributions/kernel-minimal`（0 扩展）
   - `distributions/aiops-probe`（消费 `fdw_cmdb_ticket`、`hook_audit_siem`、`hook_auth_mtls_rbac`、`hook_gov_compliance`、`idx_fts_fuzzy`、`obs_telemetry`、`probe_jvm_middleware`、`probe_linux_ops`）
   - `distributions/dba-sentinel`（消费 `hook_audit_siem`、`hook_gov_compliance`、`idx_fts_fuzzy`、`obs_telemetry`、`probe_db_engines`、`probe_linux_ops`）
3. **零消费者死扩展 (`contrib/gov_placement/`)**：在根包、3 个发行版、集成测试与 CI 工作流中均为 **0 消费者**（纯 625 行孤立原型，逻辑早已主干化于 `src/placement/`）。

---

## 2. 架构减法裁决

1. **永久删除 0 消费者扩展 `contrib/gov_placement/`**：
   - T4 直接从工作区删除 `contrib/gov_placement/` 并刷新 `Cargo.lock`，`contrib/` 由 `12` 个收敛至 `11` 个，净减少 `625` 行 Rust 代码。
2. **保留活跃旗舰扩展（2 个）**：
   - `contrib/mem_pg_tx` 与 `contrib/graph_relate` 保持正常演进，随主干测试与 PG/Relate 门禁共同维护。
3. **正式冻结发行版专用扩展（9 个）与精简发行版（3 个）**：
   - **冻结 `contrib/`（9 个）**：`fdw_cmdb_ticket`、`hook_audit_siem`、`hook_auth_mtls_rbac`、`hook_gov_compliance`、`idx_fts_fuzzy`、`obs_telemetry`、`probe_db_engines`、`probe_jvm_middleware`、`probe_linux_ops`。
   - **冻结 `distributions/`（3 个）**：`kernel-minimal`、`aiops-probe`、`dba-sentinel`。
   - **冻结策略（Maintenance-Only）**：
     - 维持现状编译与现有 `.github/workflows/ci.yml` 冒烟门禁（`self-check` / `metrics` / `diagnose`），不破坏现有 CI 契约；
     - **停止新增功能特性**，仅修复编译破坏、安全漏洞或 CI 回归；
     - 在无明确外部消费者与专属维护者（Owner）认领前，禁止在 `contrib/` 或 `distributions/` 新增任何 crate。

---

## 3. 重新评估与解冻/退场触发条件

- **解冻条件**：出现已登记的外部生产消费者且具备明确维护责任人（写入 `CONTRIBUTING.md` / 发行版清单），经评审后按 M3 生态契约独立维护或拆出独立仓库。
- **二次减法退场条件**：若冻结范围内的扩展/发行版在 2 个发布周期内持续无外部采纳，且维护/CI 成本显著拖累主干交付，则触发二次归档或移除评审。

---

## 4. 后续演进注记（RFC 30 / RFC 35）

在 R6-2 / T4 裁决之后，主干按明确生产消费者新增了 **2 个活跃工作区扩展**：

- `contrib/mem_seekdb`（OceanBase SeekDB 双时态混合检索适配）
- `contrib/workforce_hr_adapter`（RFC 35 企业 HR / OKR 只读适配器的 **SDK 参考模板与离线 fixture**；注：Wave 6 起旗舰主干已真实接入其中的 `im_gateway.rs` 入站 Webhook 处理逻辑，其余 `im_cards.rs` 等仍为参考模板/离线验真示例，核心契约零外部 SaaS 强绑定）

截至当前 `main` 基线，`contrib/` 共计 **13 个扩展**（**4 个活跃工作区成员**：`mem_pg_tx`、`mem_seekdb`、`graph_relate`、`workforce_hr_adapter`；**9 个被排除在根 workspace 之外的 Maintenance-Only 冻结扩展**），以及 **3 款冻结精简发行版**（`distributions/`；其中 `kernel-minimal` 为可选最小内核运行时验证发行版，独立构建可通过 `make check-extensions` 核验）。
