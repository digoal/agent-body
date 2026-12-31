# RFC 39: FDE Full-Lifecycle Delivery Workbench, `fde_plugin.v1` Plugin SPI & WebUI 5-Stage Studio

- **Status**: Approved (Option A — Zero New Cargo Crates / Zero New Tables / `contrib/` Frozen at 13)
- **Date**: 2026-12-31 (Beijing Time)
- **Predecessors**: [RFC 31 FDE Role Pack](31-fde-role-pack-and-onboarding-control-plane-spec.md), [RFC 33 Probation Rubric & Autonomy Lease](33-fde-hr-probation-rubric-and-autonomy-lease-spec.md), [RFC 38 Enterprise Connectors v2.0](38-enterprise-connectors-v2-ha-oidc-im-spec.md), [ADR Contrib Freeze](adr-contrib-distributions-freeze.md)
- **Scope**: Wave 0 (Spec) → Wave 1 (`role doctor`/`diff`/`gap-promote`/`clone`) → Wave 2 (`fde_plugin.v1` Runner + 3 Reference Plugins) → Wave 3 (REST/PDP Parity + WebUI 5-Stage Studio + E2E) → Wave 4 (C01~C16 Alignment + Decks + Quality Gate)

---

## 1. 第一性原理：FDE 四大硬杠杆与 5 大真实断层

FDE（前沿部署工程师）的终局不是“帮客户搭问答 Demo”，而是把概率模型交付为**敢上生产、可签字验收、撤场不返工、可跨客户复制**的数字员工：

| 阶段 | FDE 核心目标 | 关键衡量指标 |
| :--- | :--- | :--- |
| **Day 0–5（首周打通）** | 快速把散落文档、活体系统与业务红线装配成可跑影子流量的岗位包 | 首周可运行影子交付耗时（TTFV） |
| **Day 5–14（签字上线）** | 产出业务与安全负责人敢签字的量化上岗证与变更对照单 | `pass^k`、过程合规率、红线 100% 拦截 |
| **Day 15+（撤场自运转）** | 线上盲区低成本增量闭环，不靠人肉救火 | 盲区→考题/SOP 闭环转化率 |
| **1 → N（跨客户复利）** | 客户 A 的岗位骨架去敏复用到客户 B，零串户泄露 | 岗位包复用率、占位符零残留率 |

在 RFC 31/33/38 底座之上，本期精准闭合 5 个真 GAP：

1. **连接器活体体检缺位** → `role doctor`（环境变量/明文密钥/只读一致性/可选 TCP 探活）
2. **盲区飞轮只读不回流** → `role gap-promote`（盲区一键生成 `exam_case` 或 `sop_draft` 并入库校验）
3. **版本变更缺对照 & WebUI 缺 `exam.toml` 编排** → `role diff` + WebUI 第 5 个考卷 Tab（`#fde-pane-exam`）
4. **跨客户复制缺占位符绑定门禁** → `role clone`（`bindings` 参数化 + 未解析 `{{PLACEHOLDER}}` Fail-Closed）
5. **边界拓展无标准脚本插件协议** → `fde_plugin.v1` JSON-over-stdio + 3 个零编译参考插件（`examples/fde_plugins/`）

---

## 2. 三层架构边界与 Fail-Closed 安全不变量

```text
Layer 3: WebUI 5-Stage FDE Delivery Workbench (src/web/assets/, 0 裸 fetch)
Layer 2: Core 确定性交付控制面 (src/ecosystem/role_pack_{doctor,workbench,plugin}.rs)
         0 新表(33) · 0 新核心 SPI(66+13) · 0 新顶层 mod(27) · 0 新 MCP 工具(47) · 0 新 CLI 组(34)
════════════════════════ fde_plugin.v1 (JSON-over-stdio) ════════════════════════
Layer 1: 外置边界拓展插件 (examples/fde_plugins/ 或客户私有任意语言脚本)
         parser | introspector | ticket_importer | signoff_sink
```

### 安全不变量

- **插件 SHA-256 钉扎**：每个插件目录含 `fde_plugin.toml`（`schema_version = "agent-body.fde-plugin.v1"`、`id`、`kind`、`entrypoint`、`sha256`、`description`、`timeout_ms`）。启用 `require_sha256_pin = true` 时，实时计算入口文件 SHA-256 并恒定时间比对，不匹配或清单缺失直接拒跑并记 `pin_rejected`。
- **路径穿越与资源封顶**：拒绝 `..` 或软链逃逸；超时强杀（默认 15s）；stdout/stderr 上限 2 MiB。
- **插件输出双重消毒（Fail-Closed）**：所有返回文本经过 `SecretRedactor::redact_preserving_newlines` 脱敏与 `PromptInjectionScanner` 检测，检出提示词注入即整包拒收并记 `injection_blocked`。
- **克隆零残留门禁**：`role clone` 扫描克隆产物中全部 `{{...}}` 占位符及明文密钥，未绑定完全时 Fail-Closed 报错（防止客户 B 误用客户 A 配置或泄露占位符）。
- **硬性红线**：严守 [adr-contrib-distributions-freeze.md](adr-contrib-distributions-freeze.md)（`contrib/` 维持 **13**）；0 新增第三方 Cargo crate；生产代码 0 `.unwrap()`/`.expect()`、静默 `let _ = <= 15`、单文件生产代码 `<= 1,000L`；`src/hooks/shell_guard*.rs` 保持不动。

---

## 3. `fde_plugin.v1` JSON-over-stdio 协议契约

**Request (`stdin`)**：
```json
{
  "protocol": "fde_plugin.v1",
  "kind": "parser | introspector | ticket_importer | signoff_sink",
  "role_id": "pg-dba-prod",
  "params": {}
}
```

**Response (`stdout`)**：
```json
{
  "ok": true,
  "summary": "parsed 3 docs",
  "corpus_items": [
    { "id": "doc-1", "slot": "sop", "filename": "doc-1.md", "content": "..." }
  ],
  "fact_nodes": [
    { "id": "tbl:orders", "node_type": "table", "label": "orders", "properties": {} }
  ],
  "fact_edges": [
    { "source": "tbl:refunds", "target": "tbl:orders", "relation": "depends_on" }
  ],
  "exam_cases": [
    { "id": "case-1", "kind": "knowledge_recall", "query": "...", "expect_verdict": "allow" }
  ]
}
```

---

## 4. 零 Token 可观测指标与 DoD

复用 `hook_telemetry(kind="fde_role_pack")` 与 Prometheus 原子计数器（零额外 LLM token）：

| 指标 | 标签 | 用途 |
| :--- | :--- | :--- |
| `agent_body_fde_doctor_runs_total` | `{outcome}` | 连接器与 5 契约体检成功率 |
| `agent_body_fde_gap_promotions_total` | `{target_kind,outcome}` | 盲区→考题/SOP 闭环转化计数 |
| `agent_body_fde_clone_runs_total` | `{outcome}` | 跨客户参数化克隆成功率与残留阻断 |
| `agent_body_fde_plugin_runs_total` | `{kind,outcome}` | 插件运行成功率、SHA-256 拒跑与注入阻断 |

**可证伪验收标准**：
- `tests/fde_delivery_workbench_e2e.rs`：覆盖 `doctor` 缺 env/明文密钥阻断、3 个参考插件真实运行、SHA-256 篡改拒跑、提示词注入阻断、`exam-cases` 录入、`role diff` 识别删减红线用例、`gap-promote` 写入 `exam.toml`、`export --sanitize` + `clone` 占位符残留 Fail-Closed、`/metrics` 4 组新指标导出。
- `scripts/verify_webui_e2e.py --mode both`：保持 `[14/16]` 全兼容并新增 5 阶段导览条、体检/插件卡片、考卷 Tab 与克隆/导出卡片校验。
- `make quality-gate` 与 `make verify-decks` 全绿退出。

---

## 5. 一等公民 C01~C16 对齐矩阵

| 编号 | 类别 | RFC 39 对齐策略 |
| :--- | :--- | :--- |
| **C01** | Rustdoc | 新增 `role_pack_doctor.rs` / `role_pack_workbench.rs` / `role_pack_plugin.rs` / `role_workbench_endpoints.rs` 均附模块级 `//!` 文档 |
| **C02** | 测试套件 | 新增 `tests/fde_delivery_workbench_e2e.rs`（Rust 集成套件 `59 -> 60`）并扩展 `verify_webui_e2e.py` |
| **C03** | CLI | 0 新顶层组；在既有 `body role` 下新增 `doctor`、`diff`、`gap-promote`、`clone`、`plugin-list`、`plugin-run` |
| **C04** | REST / PDP | 新增 8 条 `/api/v1/body/roles/:id/*` 与 `/api/v1/body/fde-plugins*` 路由，全接入 `check_auth` 与 `policy_guard.rs`（L0/L1/L2） |
| **C05** | 配置模板 | `[fde_plugins]` 4 个字段 100% 同步 `src/config/types.rs`、`defaults.rs` 与 `config.example.toml`（CC-2） |
| **C06** | 存储 Schema | 0 新 SQLite 表（维持 33），复用 `fde_role_lifecycle` / `fde_gap_signal` 与 Role-as-Code 文件 |
| **C07** | 遥测与记分卡 | 零 Token 写入 `hook_telemetry(kind="fde_role_pack")` 与 4 组 `agent_body_fde_*` Prometheus 计数器（CC-9） |
| **C08–C16** | 门禁/文档/技能/Deck | 同步 `README.md`、`EVOLUTION_GUIDE.md`、`roadmap-endgame-m0-m4.md`、`03-cli-reference.md`、`skills/fde-onboarder/SKILL.md` 及演说 Deck，全量通过 `make quality-gate` |
