# Phase 91 — Eagle 处方回灌闭环（Remedy Feedback Loop）

> 状态：**已交付**
> 承接：Phase 90（效能画像与浪费点归因）→ 本 Phase 补上「结论回到 Agent」的最后一段路

---

## 一、动机（终局推演）

Phase 90 把「Agent 在烧什么 token」测出来了：重复调用 1305 次、本体依赖度 0.4%、召回 3/3 零命中。
但结论停在报表里——**Agent 自己看不见**。

第一性原理：本体给 Agent 的价值不是「给人看报表」，而是**让 Agent 自己少花 token、少绕路、不爆上下文**。
观测只是手段，**行为改变才是目的**。没有回灌通道，Eagle 只是一块昂贵的屏幕。

对照数据库世界：`pg_stat_statements` 的统计也不会自己修复慢查询——但 Oracle 有 **ADDM**，
它把「发现」翻译成**可执行建议**，再由 DBA 落到执行计划里。agent-body 缺的正是这一层翻译与落地。

于是补齐四层观测面的最后一层：

| 层 | 对标 | 状态 |
|---|---|---|
| L1 会话态 | `v$session` | Phase 87~89 ✅ |
| L2 动作态 | `pg_stat_statements` | Phase 90 ✅ |
| L3 快照态 | AWR / perfinsight | Phase 92 预留 |
| **L4 处方态** | **ADDM（建议 + 落地）** | **Phase 91 ✅** |

---

## 二、核心设计

### 2.1 闭环数据流

```text
观测(Eagle 效能画像)
      ↓
会话级归因(repeat_call / retry_after_failure / zero_hit_recall / large_output)
      ↓
处方(可执行指令 + 证据 + 字节预算)
      ↓
回灌(rx_cache → PreInvocation 注入)  ──→  Agent 下一轮上下文
      ↓
沉淀(memories type=experience)      ──→  下次开工简报召回
```

**回灌通道不是新建的，是打通既有的**：`hooks/bridge.rs::append_rx_cache` 早已就绪，
`PreInvocation` 早已会消费 `agy_rx_<conv>.txt`——**缺的是「谁把 Eagle 的结论写进去」**。
本 Phase 补的就是这个写入者。

### 2.2 关键设计决策（都是踩坑后定下来的）

| 决策 | 理由 |
|---|---|
| 回灌写 `rx_cache`，不新增通道 | 复用既有注入链路，零协议改动，客户端无感 |
| 触发点选 `post_tool` 而非 `pre_tool` | 动作完成后浪费形态才可见；`pre_tool` 看到的还是半截轨迹 |
| **Hook 进程保持零 DB**，扫描派生子进程 | Hook 既有测试明确断言「常规 post_tool 不开 SQLite」；派生 `agent-body audit eagle remedy --apply` 子进程做扫描，Hook 侧只读一个状态文件判断是否到期 |
| 节流 60s/会话 | 工具调用可达每秒数次，不能每次查库；节流状态落 `~/.agent-body/tmp/remedy/` |
| 指纹去重 | 同一浪费形态反复回灌 = 新的上下文浪费（本体不能自己成为浪费源） |
| 只对**真实会话**开处方 | `mcp-live` / `hook-live` / `default` 是本体占位，无对应 rx_cache 通道 |
| 写类动作阈值更高（5 vs 3） | 反复读同一文件是浪费；反复改同一文件更像失控循环（合法重构会改多次） |
| 无计量通道不谎报 token | 宁可写「该通道无输出计量」，不写「浪费约 0 tok」 |
| 处方有 900 字节预算 | 处方本身不能挤占上下文 |
| 沉淀门槛：critical 或 waste≥1000 tok | 避免把噪音写进长期记忆 |

### 2.3 浪费规则（会话级）

| 类型 | 触发条件 | severity | 处方方向 |
|---|---|---|---|
| `repeat_call` | 同会话同动作同目标，300s 窗口内重复 ≥3 次（写类 ≥5 次） | 读类 ≥8 critical / 写类 ≥5 critical | 读类→索引检索+切片；写类→先读回确认再改 |
| `retry_after_failure` | 同动作同目标失败后被原样重试 | critical | 先定位根因；依赖乐观直通与 AOPCC 自愈 |
| `zero_hit_recall` | `memory_recall` 命中数为 0，且 ≥2 次 | warn | 换检索通道；或先写记忆再召回 |
| `large_output` | 单次输出 ≥16KB | warn | 启用 distill 或按行切片 |

---

## 三、落地清单

### 后端（Rust）
| 文件 | 变更 |
|---|---|
| **新建** `src/audit/eagle/remedy.rs` | `RemedyFinding` / `SessionRemedy`；`build_session_remedy`（+ 借用版）；`build_session_remedies`；`load_session_remedy`；`persist_experience`；`render_remedy`（900B 预算）；`is_placeholder_session`；13 个单测 |
| **新建** `src/audit/eagle/active_sessions.rs` | 从 `efficiency.rs` 拆出 `ActiveSessionBrief` 与 `build_active_session_briefs`（拆 God File） |
| `src/audit/eagle/mod.rs` | 新增 `pub mod remedy;` `pub mod active_sessions;` 与 re-export |
| `src/audit/eagle/efficiency.rs` | `EfficiencyProfile` 新增 `remedies` 字段；处方聚合下沉到 `remedy::build_session_remedies` |
| **新建** `src/hooks/prescription.rs` | 处方注入通道的唯一读写方：`rx_cache_path_for_conv` / `push_rx_hint` / `pop_rx_cache` / `truncate_utf8_bytes`（从 `bridge.rs` 拆出） |
| **新建** `src/hooks/remedy_feedback.rs` | `RemedyOutcome` / `RemedyState`；`should_scan`（零 DB 轻量判定）；`maybe_push_remedy`（节流）；`apply_remedy`（回灌 + 沉淀 + 落状态）；6 个单测 |
| `src/hooks/bridge.rs` | `post_tool` 两条分发路径接入回灌触发（零 DB 路径派生子进程）；`spawn_async_remedy_scan`；`FnOnce` → `Fn` |
| `src/hooks/mod.rs` | 新增 `pub mod prescription;` `pub mod remedy_feedback;` |
| `src/config/types.rs` + `defaults.rs` + `config.example.toml` | 新增 `token_guard_eagle_remedy_enabled`（默认 true） |

### 三端一等公民
| 面 | 变更 |
|---|---|
| CLI | `audit eagle efficiency` 增加「会话级处方」段；**新增** `audit eagle remedy --conv-id <id> [--apply]` |
| MCP | `body_audit_query(view="efficiency")` 返回体自动携带 `remedies`（零工具增量，维持 43 工具） |
| Web | Eagle 效能画像面板新增「🔁 会话级处方」卡片区 + KPI「会话处方」计数 |

### 文档
| 文件 | 变更 |
|---|---|
| `docs/src_doc/roadmap-phase91.md` | 本文件 |
| `ISSUE.md` / `EVOLUTION_GUIDE.md` / `docs/README.md` | Phase 91 小节与活跃路线图指向 |
| `docs/manual/03-cli-reference.md` | `audit eagle remedy` |
| `docs/manual/04-mcp-integration.md` | `body_audit_query` 的 `remedies` 字段 |
| `docs/manual/08-web-dashboard.md` | 会话级处方面板 |
| `user_feedback.md` | REQ-27 |

---

## 四、验收标准

| # | 验收项 | 验证方式 |
|---|---|---|
| 1 | `SessionRemedy` 含 findings + rendered 处方 + 指纹 | 单测 |
| 2 | 四类浪费点各自可触发 | 单测 |
| 3 | 无浪费时不开处方（不制造噪音） | 单测 |
| 4 | rendered ≤ 900 字节 | 单测 |
| 5 | 占位会话（`mcp-live` 等）不开处方 | 单测 |
| 6 | 写类重复阈值高于读类 | 单测 |
| 7 | 无计量通道不谎报 token | 单测 |
| 8 | 回灌写入 `agy_rx_<conv>.txt`，PreInvocation 可弹出 | 实机 |
| 9 | 节流生效（60s 内不重复扫描，Hook 进程不开 SQLite） | 实机 + 既有零 DB 断言 |
| 10 | 指纹去重（同一处方不重复沉淀记忆） | 实机 + 状态文件 |
| 11 | 沉淀为 `memories(type=experience)`，带 source_agent / source_session | 实机 |
| 12 | 三端均可见 `remedies` | CLI / MCP / Web 实机 |
| 13 | 零新增 SQLite 表（维持 28）/ Cargo 依赖 / MCP 工具（维持 43） | `evolution_manifest.py --check` |
| 14 | 全量测试无回归；生产文件 ≤1000 行；零 panic | `cargo test --workspace` + `make quality-gate` |

---

## 五、实机验证结论（真实库 `~/.agent-body/body.db`）

- 检出真实会话 `68ce4931-4202-422f-a12a-09e221dfc625` 的浪费形态：
  `hook_pre_guard:edit_file` 在 300s 内对同一文件重复 5 次（占该动作 50%）→ **critical**
- 回灌文本写入 `~/.agent-body/tmp/agy_rx_68ce4931-….txt`，
  经 `hooks bridge pre_invocation` 实测被注入为 `systemMessage`，且缓存被消费删除 ✅
- Claude 客户端路径实测：处方出现在 PreToolUse 的 `additionalContext` ✅
- 沉淀记忆 `mem-eagle-b4359d79086b0f5f`（type=experience，source_agent=agt-550c3f2f501ad150，
  source_session=68ce4931-…，tags=[eagle_remedy, eagle_repeat_call]）✅
- 节流状态文件 `~/.agent-body/tmp/remedy/<conv>.json` 正确记录扫描时间与指纹 ✅

---

## 六、Phase 92 预留

1. **L3 快照态（perfinsight 化）**：周期性画像快照 + 基线偏差（回归/劣化告警）
2. **per-agent 粒度守卫开关**：当前 `token_guard` / `read_ledger` / `distill` / `outline` 仍是全局粒度
3. **处方效果度量**：回灌后浪费点是否真的下降（A/B 归因），否则闭环只是"看起来成立"
