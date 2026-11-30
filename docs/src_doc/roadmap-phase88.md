# Phase 88 — pg_stat_statements 风格慢工具 Top-N & 跨 Agent P95 趋势

**状态**：✅ 核心已落地（2026-11-30）  
**前置**：Phase 87 Active Session Live View

---

## 一、动机与终局推演

Phase 87 解决了"**谁在跑**"，Phase 88 解答"**谁跑得慢**"——对标 PostgreSQL `pg_stat_statements`，以工具（tool）为粒度，聚合 P50/P95/P99 延迟、调用次数、错误数，让 Agent 执行路径的性能瓶颈一眼可见，并通过跨 Agent 时序趋势（Sparkline + 趋势徽章）预判系统劣化方向。

---

## 二、验收标准

| # | 验收项 | 验证方式 |
|---|---|---|
| 1 | `ActiveSessionRow` 新增 `p95_elapsed_ms`, `slowest_tool`, `slowest_tool_ms` | `cargo test web::sessions` |
| 2 | `build_statements_report()` 返回 Top-N + 趋势 | `test_statements_report_*` 两个测试 |
| 3 | `GET /api/v1/sessions/statements` 路由存在 | `test_web_parity_matrix_100_percent` |
| 4 | Web UI 展示慢工具表格 + P95 Sparkline | 目视 / `test_web_embedded_assets_serving` |
| 5 | CLI `body statements` 可用 | `cargo check --bin agent-body` |
| 6 | MCP `body_state action=statements` 可用 | `body_state` schema enum 含 `statements` |
| 7 | 零新增 SQLite 表 / Cargo 依赖 / MCP 工具 | `evolution_manifest.py --check` 0 drift |
| 8 | 全量测试无回归 | 386 passed; 0 failed |

---

## 三、核心设计

### 3.1 数据结构

```rust
// 工具级统计行（Top-N）
pub struct ToolStatRow {
    pub tool_key: String,       // "category:tool_name"
    pub calls: u64,
    pub errors: u64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub total_ms: f64,
    pub stddev_ms: f64,
    pub last_seen: String,      // ISO 8601
}

// Agent 级 P95 趋势（时间分桶）
pub struct AgentP95Trend {
    pub agent_id: String,
    pub buckets: Vec<LatencyBucket>,
    pub trend_direction: String, // "improving"|"degrading"|"stable"|"insufficient_data"
}

pub struct LatencyBucket {
    pub ts_start: String,
    pub p95_ms: f64,
    pub call_count: u64,
}

// 聚合报告
pub struct SessionStatementsReport {
    pub generated_at: String,
    pub window_secs: u64,
    pub top_tools: Vec<ToolStatRow>,
    pub agent_trends: Vec<AgentP95Trend>,
}
```

### 3.2 趋势判定算法

将时间桶一分为二（前半段 / 后半段），分别计算有效桶（`call_count > 0`）的 P95 均值，差值超 ±15% 判定为 `degrading` / `improving`，否则 `stable`；有效桶 < 2 时为 `insufficient_data`。

### 3.3 排序维度

| `sort_by` | 含义 |
|---|---|
| `p95`（默认）| P95 延迟降序 |
| `total` | 总耗时降序 |
| `calls` | 调用次数降序 |
| `errors` | 错误数降序 |

---

## 四、落地清单

| 文件 | 变更说明 |
|---|---|
| `src/lib.rs` | 加入 `#![recursion_limit = "256"]` |
| `src/web/sessions.rs` | 新增结构体 7 个、`build_statements_report` + 辅助函数 6 个、3 个单元测试 |
| `src/web/server.rs` | 新增路由 `GET /api/v1/sessions/statements` |
| `src/web/assets/index.html` | 新增 Phase 88 statements 区块 |
| `src/web/assets/js/06_active_sessions.js` | 新增 `loadStatementsReport`, Sparkline, 趋势徽章 |
| `src/web/assets/style.css` | 新增 ~110 行样式 |
| `src/cli_args.rs` | 新增 `BodyCommands::Statements` |
| `src/cli_handlers/governance/body.rs` | 实现 `Statements` arm（JSON + 表格双模式） |
| `src/api/mcp_tools/body_handlers.rs` | `body_state` 增加 `"statements"` arm |
| `src/api/mcp_schemas_ops.rs` | `action` enum 加入 `"sessions"`, `"statements"`；新增 5 个属性 |

---

## 五、关键约束

- **零新增 SQLite 表**（维持 28 张）
- **零新增 Cargo 依赖**
- **MCP 工具数维持 43**（`body_state` 扩展 action，非新工具）
- 所有 Web 端点为只读 `GET`
- `evolution_manifest.py --check` 必须 0 drift

---

## 六、Phase 89 预留方向

- 水位告警：P95 超阈值触发 `body_memory_add` 写入长期告警记忆
- Perfinsight 跨 Agent 对比面板（类 Oracle AWR 的跨快照 delta）
- 工具级慢查询 EXPLAIN（`tool_key` → 对应 source code 链接）
