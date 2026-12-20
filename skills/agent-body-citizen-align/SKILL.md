---
name: agent-body-citizen-align
description: >
  agent-body 项目的一等公民对齐 Skill。以代码（`make evolution-check` / `make citizen-audit`）为
  唯一真相源，系统核查 README.md 所声明的全部 16 类一等公民（C01~C16，含 C06b 扩展节，共 17 个检查节）是否与代码实现完全吻合；
  对已实现但文档错误的项做原地修正；对代码未实现但 README/EVOLUTION_GUIDE 已规划的项，
  依照 agent-body-developer Skill 的断点续传状态机在当前活跃 roadmap 末尾追加标准 Roadmap 条目。
  触发场景：用户说"对齐 README 一等公民"、"citizen align"、"文档与代码对齐"、"README 对齐"、
  "一等公民审计"、"citizen audit"、"readme sync" 或 cron 自动触发。
---

# Agent Body — README 一等公民对齐 Skill (`agent-body-citizen-align`)

> **定位**：本 Skill 驻留在 `skills/agent-body-citizen-align/SKILL.md`，
> 是对 agent-body 项目中「以代码为基准、对齐 README 所有一等公民」任务的完整操作准则。
> 对齐方法：先跑确定性工具取得代码事实，再逐圈层审视文档声明，最后按差异分类处理。

---

## 零、前置：零重扫开工协议（2 轮锁定改点）

严禁全仓 `grep` 或通读所有历史 roadmap 文档，按以下 3 步开工：

```bash
# Step 0a — 获取代码事实快照（< 100 ms）
export PATH="$HOME/.cargo/bin:$PATH"
make evolution-check           # 输出架构计数与漂移告警
make citizen-audit             # 8 项 CC-1~CC-8 动态交叉审计
make citizen-impact            # 若已有改动，列出受影响毛细血管

# Step 0b — 读 Tier-0 入口（仅 2 份文档）
# 1. EVOLUTION_GUIDE.md — 一等公民 16 维图谱 + 10 大场景变更触点矩阵
# 2. 最新 docs/src_doc/roadmap-endgame-m0-m4.md — 活跃任务状态

# Step 0c — 查符号用 CodeGraph（非 grep）
codegraph explore "<SymbolName>"
```

> ⚠️ `make evolution-check` 若报漂移，**不要忽略，先修漂移再做对齐**。

---

## 一、一等公民 16 维全景对齐清单

EVOLUTION_GUIDE.md 定义了 16 类一等公民（C01~C16，四圈层，含 C06b 扩展节，共 17 个检查节），本 Skill 对每类给出：
① 核查命令或方法、② 常见文档-代码差异模式、③ 对应的修复或 Roadmap 追加规则。

### Ring 1 · 内核与契约源头

#### **C01 — 源码内联注释、Rustdoc 与错误消息**

| 核查方法 | 常见差异 | 处理规则 |
|---|---|---|
| `make citizen-audit`（CC-4：Rustdoc/注释鲜活性） | README 写了某模块存在某功能描述，但源码 `//!` 或 `///` 完全缺失或与文档措辞出入 ≥ 30% | **文档错误**→ 更新 README 措辞贴近代码注释；**代码注释缺失**→ 属于 `L1 微改`，直接在源码补充 `///` 并记录在 roadmap |

```bash
# 快速检查关键模块顶级 //! 注释与 README 描述
rg "^//!" src/lib.rs src/body/mod.rs src/brief/mod.rs src/storage/mod.rs | head -20
```

#### **C02 — 四类多层次测试套件**

| 核查方法 | 常见差异 | 处理规则 |
|---|---|---|
| `RUST_TEST_THREADS=1 make test` → 看 passed 数 | README badge `452 Passed` 与真实测试数不符 | **数字更新**→ 修 README badge 数字与 `docs/releases/` 发版说明；若差值 > 10 说明有未测功能 → 追加 roadmap 条目 |

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cargo test --workspace --no-fail-fast 2>&1 | grep -E "^test result|passed|failed" | tail -6
```

#### **C03 — CLI 命令树与 `--help` 文本**

| 核查方法 | 常见差异 | 处理规则 |
|---|---|---|
| `agent-body --help` + `docs/manual/03-cli-reference.md` | README 写了 "30 CLI"，但 `--help` 实际只有 N 个；或某子命令已存在但 README Quick Start 示例用了错误命令名 | **数字/命令名纠错**→ 修 README；**命令存在但文档未登记**→ 修 `docs/manual/03`；**文档规划未实现**→ 追加 roadmap |

```bash
agent-body --help 2>&1 | grep -E "^\s{2}[a-z]" | grep -vE "^\s+help\b" | wc -l   # 统计顶级子命令数
agent-body --help 2>&1 | grep -E "^\s{2}[a-z]" | grep -vE "^\s+help\b"           # 列出所有子命令
```

#### **C04 — MCP Schema、Web API、Parity 与 UI**

| 核查方法 | 常见差异 | 处理规则 |
|---|---|---|
| `python3 scripts/evolution_manifest.py --json` 或 `body_demo_scenario(action="parity")` | README/badge 写了 "43 MCP"，但实际工具数不同；或声称 MCP/CLI/Web `1:1:1` 但 parity 矩阵有缺口 | **计数纠错**→ 修 README badge + `EVOLUTION_GUIDE.md MANIFEST` 注释；**parity 缺口**→ 核实是否是已规划 roadmap 条目，若无 → 追加 |

```bash
# 获取 MCP 工具实际数量
python3 scripts/evolution_manifest.py --json | python3 -c "import sys,json; print(json.load(sys.stdin)['mcp_tools'])"
```

#### **C05 — 配置模板、环境变量与部署清单**

| 核查方法 | 常见差异 | 处理规则 |
|---|---|---|
| `make citizen-audit`（CC-2：`config.example.toml` 字段零缺失） | README Quick Start 中展示的 `config.toml` 字段已废弃或拼写有误 | **字段纠错**→ 修 README 示例，确保与 `config.example.toml` 一致 |

#### **C06 — 三后端存储 Schema 与无损迁移**

| 核查方法 | 常见差异 | 处理规则 |
|---|---|---|
| `make evolution-check` → `tables` 计数；`make citizen-audit` CC-1 | README 写了 "37 表（31 实表 + 6 FTS5 虚表）"，实际 schema.sql 表数不符 | **计数纠错**→ 修 README + `EVOLUTION_GUIDE.md MANIFEST` |

#### **C06b — 活体治理 9 大核心特性与 HTTP PDP 边界对齐**

| 核查方法 | 常见差异 | 处理规则 |
|---|---|---|
| 对照 `src/web/policy_guard.rs`、`src/web/assets/js/*.js`、`docs/manual/08-web-dashboard.md` 与 `docs/releases/v1.2.9.md` | 误将 REST-only 治理能力（`feedback/anti-entropy*`、`skills/*`、`ecosystem/{artifacts,collisions,check-create,promote}`、`sessions/:id/{resources,reclaim}`）宣传为已有前端页面入口；或新增写路由 / `GET /api/v1/ecosystem/artifacts?sync=true\|1\|yes` 漏过 PDP `L1/L2` 与 Bearer 鉴权；或发版说明漏记 9 大活体治理特性 | 明确区分 WebUI+REST（`07_fact_manual.js` 事实层手工录入与认识论反馈、`08_memory_override.js` 冲突记忆原子覆盖）与 REST-only；确认 `asset_segments` / `asset_segments_fts` 已纳入 `37` 表统计；核对 `fact_edge_feedback`/`L1_INTERVENTIONAL`/`07_fact_manual.js` 反馈 UI 与 `quarantined` 徽标、`is_edge_quarantined` 5 条图消费链路过滤、`ab-report` 同质 `asset_search` Simpson 分层、`ab-compare` 默认只读，且 `verify_webui_e2e.py --mode both`（`12/12`）通过 |

```bash
rg "^CREATE (VIRTUAL )?TABLE" src/storage/schema.sql | wc -l
```

---

### Ring 2 · 自动化验证与门禁

#### **C07 — 三轨实证 Benchmark 与 PR 账本**

| 核查方法 | 常见差异 | 处理规则 |
|---|---|---|
| `make evolution-check` → `W/M/DQ/COMP/PR` 计数 | README 写了 "Benchmark v4.1 (W:22, M:6, DQ:12, COMP:4, PR:16)"，实际工作负载数不符 | **计数纠错**→ 修 README + MANIFEST 注释；**有规划但未实现的负载**→ 追加 roadmap |

#### **C08 — 7 项确定性质量门禁与 CI/CD**

| 核查方法 | 常见差异 | 处理规则 |
|---|---|---|
| `make quality-gate` 实际执行内容 vs README 描述 | README 说"7 项"但实际 Makefile 只有 N 项；或某门禁 README 有描述但脚本不存在 | **文档超前代码**→ 追加 roadmap 实现缺失门禁；**代码门禁多于文档**→ 修 README 补充说明 |

```bash
grep -E "^quality-gate|evolution-check|citizen-audit|arch-check|lint-" Makefile | head -20
```

#### **C09 — 自进化活地图与 CodeGraph 索引**

| 核查方法 | 常见差异 | 处理规则 |
|---|---|---|
| `EVOLUTION_GUIDE.md` 中 `<!-- MANIFEST: -->` 注释数字 vs `make evolution-check` 输出 | MANIFEST 注释中某计数字段未随代码演进更新 | **纠错**→ 更新 `EVOLUTION_GUIDE.md MANIFEST` 注释；若 `evolution_manifest.py` 漏检某字段→ 追加 roadmap 修脚本 |

---

### Ring 3 · 工程知识与操作手册

#### **C10 — 架构规格书与产品边界准则**

| 核查方法 | 常见差异 | 处理规则 |
|---|---|---|
| README 中引用的 `design_doc/XX` 链接是否全部存在 | README 提到 `docs/design_doc/23-*.md`，但文件不存在 | **文件存在但内容薄**→ 属文档范畴，记 roadmap 低优先级；**链接 404**→ 修 README 移除或替换 |

```bash
grep -oE 'docs/design_doc/[^)]+' README.md | sort -u | while read f; do [ -f "./$f" ] && echo "✅ $f" || echo "❌ MISSING: $f"; done
```

#### **C11 — 需求账、体验总账与活跃路线图**

| 核查方法 | 常见差异 | 处理规则 |
|---|---|---|
| README / EVOLUTION_GUIDE 引用 vs 唯一活跃路线图 | 仍按 `roadmap-phase*.md` 排序找最新，或指向旧 Phase 台账 | **纠错**→ 以 `docs/src_doc/roadmap-endgame-m0-m4.md` 为唯一活跃入口；Phase 文件仅作实现台账 |

```bash
test -f docs/src_doc/roadmap-endgame-m0-m4.md
grep -n "roadmap-endgame-m0-m4.md" README.md EVOLUTION_GUIDE.md docs/README.md
```

#### **C12 — 开发指南、安装手册与三视角指南**

| 核查方法 | 常见差异 | 处理规则 |
|---|---|---|
| `make citizen-audit` CC-7（注册路径全有效） | INSTALL.md 中 `cargo build` 命令已过期；README 中引用的 `docs/arch/01~03` 不存在 | **命令过期**→ 修 INSTALL.md；**文件缺失**→ 若属于已规划则追加 roadmap，否则移除 README 引用 |

#### **C13 — 10 卷官方使用手册与总索引**

| 核查方法 | 常见差异 | 处理规则 |
|---|---|---|
| `docs/manual/` 下实际文件数 vs README 声称 "10 卷" | 只有 8 卷，README 写 10 卷 | **数字纠错**→ 修 README；若缺少的卷有对应功能已实现但无文档→ 追加 roadmap 写文档 |

```bash
ls docs/manual/*.md | wc -l
ls docs/manual/*.md
```

---

### Ring 4 · 对外阵地与智能体认知

#### **C14 — 项目总门面与版本发版说明**

| 核查方法 | 常见差异 | 处理规则 |
|---|---|---|
| README badge 版本 vs `Cargo.toml version` | badge 版本滞后代码 | **纠错**→ 修 README badge + `docs/releases/` 发版说明 |

```bash
grep '^version' Cargo.toml | head -1
grep 'Version.*v' README.md | head -3
```

#### **C15 — Agent 内置技能包 (`SKILL.md`)**

| 核查方法 | 常见差异 | 处理规则 |
|---|---|---|
| `ls skills/*/SKILL.md` | README/EVOLUTION_GUIDE 提到 "3 个内置 Skill"，但 `skills/` 目录下实际有更多或更少 | **纠错**→ 修对应文档的 Skill 数量描述；**新 Skill 已落地但未登记**→ 修文档 |

```bash
ls skills/*/SKILL.md 2>/dev/null
```

#### **C16 — Decks-as-Code 演说、长文与 SVG**

| 核查方法 | 常见差异 | 处理规则 |
|---|---|---|
| `ls presentation/*.html \| wc -l` vs README 提到 "7 幕路演"；`make citizen-audit` CC-6 | README 提到 "9 份演说 HTML"，实际只有 N 份；或 `architecture.svg` 与代码模块数不对应 | **数字纠错**→ 修 README；**演说缺失**→ 追加 roadmap 生成任务 |

```bash
ls presentation/*.html 2>/dev/null | wc -l
ls docs/markdown/svg/*.svg 2>/dev/null | head -10
```

---

## 二、差异分类与处理决策树

```
对齐发现差异
    │
    ├─► 【A. 文档错误/落后于代码】─► 直接修正 README/文档，记录在 Commit 说明
    │      示例：badge 数字、命令名拼写、版本号、链接404
    │
    ├─► 【B. 代码超前/文档未登记】─► 补充 README 说明或对应手册章节
    │      示例：新 CLI 子命令已存在但 Quick Start 未提及
    │
    └─► 【C. 文档规划但代码未实现】─► 按 agent-body-developer Skill 在当前活跃 roadmap 末尾追加条目
           ├─ 评估优先级：P1（阻塞/安全）/ P2（核心功能）/ P3（增强/文档）
           ├─ 拆解为 ≤ 30 分钟原子任务
           ├─ 标记初始状态 ⬜ 待办
           └─ 追加至 docs/src_doc/roadmap-endgame-m0-m4.md 末尾的"未来规划"节
```

---

## 三、标准对齐工作流（五步法）

### Step 1 — 获取代码基准事实

```bash
export PATH="$HOME/.cargo/bin:$PATH"
# 1a. 架构计数快照
make evolution-check 2>&1 | tee /tmp/citizen-align-evolution.txt

# 1b. 8 项交叉审计
make citizen-audit 2>&1 | tee /tmp/citizen-align-audit.txt

# 1c. 测试数
cargo test --workspace --no-fail-fast 2>&1 | grep "^test result" | tee /tmp/citizen-align-tests.txt
```

### Step 2 — 逐圈层比对 README 声明

按 C01→C16 顺序，对照 Step 1 输出：
- 记录每个一等公民的 **代码事实值** vs **README/文档声明值**
- 分类标注：`A(文档错误)` / `B(代码超前)` / `C(未实现)` / `OK`

建议输出为对齐扫描表（见下方模板）。

### Step 3 — 执行 A/B 类修正

**A/B 类必须原地修正，不得追加 roadmap：**
- 修正 README.md 中的数字、链接、命令名
- 修正 EVOLUTION_GUIDE.md 中的 `<!-- MANIFEST: -->` 注释
- 修正 `docs/manual/`、`docs/releases/` 中与代码不符的说明
- 完成后执行 `make citizen-audit` 确认修正没有引入新漂移

### Step 4 — C 类追加 Roadmap 条目

**格式标准（追加至最新 `docs/src_doc/roadmap-endgame-m0-m4.md` 末尾）：**

```markdown
## 附录：一等公民对齐 Roadmap 追加（来源：citizen-align，<YYYY-MM-DD>）

> 以下条目来自 `skills/agent-body-citizen-align` 对齐扫描，代码未实现但 README/设计文档已规划。

### CA-01 — <简明功能名> [P<优先级>] ⬜ 待办

**来源一等公民**：C<NN> — <类别名>  
**README/文档声明**：<原文引用，≤ 50 字>  
**代码现状**：<如实描述缺口，不虚构>  
**实施触点**：
1. `src/<module>/...` — <改动描述>
2. `docs/manual/<卷>.md` — <文档更新描述>
**验收标准**：`make quality-gate` 通过 + <具体可验证标准>
**估时**：<≤ 30 min 或拆分>
```

### Step 5 — 验收与交付

```bash
# 再次确认无漂移
make evolution-check && make citizen-audit

# 三段式小结（文件路径 / 做了什么 / 下一步）
```

---

## 四、对齐扫描表模板

> 执行 Step 1 后，填写此表，作为本次对齐的交付台账。

| 编号 | 一等公民类别 | README/文档声明值 | 代码实际值（命令来源） | 差异类型 | 处理结果 |
|:---:|---|---|---|:---:|---|
| C01 | Rustdoc/注释 | — | `make citizen-audit CC-4` | — | — |
| C02 | 测试套件数 | `929 Passed` | `cargo test --workspace` | — | — |
| C03 | CLI 子命令数 | `33 CLI` | `agent-body --help` | — | — |
| C04 | MCP 工具数 | `43 MCP` | `make evolution-check` | — | — |
| C05 | 配置模板 | `config.example.toml` | `make citizen-audit CC-2` | — | — |
| C06 | 存储表数 | `37 表（31 实表 + 6 FTS5 虚表）` | `grep -E "^CREATE (VIRTUAL )?TABLE" src/storage/schema.sql` | — | — |
| C07 | Benchmark 负载 | `W:22,M:6,DQ:12,COMP:4,PR:16` | `make evolution-check` | — | — |
| C08 | 质量门禁数 | `7 项` | `grep quality-gate Makefile` | — | — |
| C09 | EVOLUTION_GUIDE MANIFEST | 见 `<!-- MANIFEST: -->` | `make evolution-check` | — | — |
| C10 | 架构规格书链接 | `design_doc/05~23` | `ls docs/design_doc/` | — | — |
| C11 | 活跃路线图引用 | README 中 roadmap 链接 | `ls docs/src_doc/roadmap-endgame-m0-m4.md` | — | — |
| C12 | 安装手册/开发指南 | INSTALL.md / docs/arch/ | 文件存在性核查 | — | — |
| C13 | 官方手册卷数 | `10 卷` | `ls docs/manual/*.md` | — | — |
| C14 | 版本 badge | README badge 版本 | `Cargo.toml version` | — | — |
| C15 | 内置 Skill 数 | `5 个 Skill` | `ls skills/*/SKILL.md` | — | — |
| C16 | 演说 HTML / SVG | `16 份演说（另含 index.html 索引页，共 17 个 HTML）` / `architecture.svg` | `ls presentation/*.html` | — | — |

---

## 五、自检 Checklist（收尾前必查）

- [ ] `make evolution-check` 无漂移报错
- [ ] `make citizen-audit` 8 项全 PASS（CC-1~CC-8）
- [ ] A/B 类修正已直接落入对应文档，**未改动任何源码**（纯文档对齐）
- [ ] C 类条目已按标准格式追加至当前最新 roadmap，并标注来源 `citizen-align`
- [ ] 追加的 roadmap 条目**只基于 README/设计文档的显式规划**，不虚构
- [ ] 交付三段式小结：**文件路径 / 做了什么 / 下一步建议**

---

## 六、边界与约束

| 约束 | 说明 |
|---|---|
| **代码为唯一真相源** | 数字、功能描述、链接有效性均以代码/工具输出为准，文档永远跟随代码 |
| **不虚构** | C 类 roadmap 条目必须来自 README/设计文档的**显式文字规划**，不得凭推断或"感觉应该有"追加 |
| **不改源码** | 本 Skill 聚焦文档对齐，不实施代码变更；代码变更须使用 `agent-body-developer` Skill 单独执行 |
| **不大步跨越** | C 类条目每个估时 ≤ 30 分钟；超过则先拆分，再写进 roadmap |
| **不兼容全量通读** | 严禁通读全部历史 `roadmap-phase52..75.md`；只读 Tier-0（本 EVOLUTION_GUIDE + 最新 roadmap） |
| **不串行锁仓** | 对齐任务以"一次发现 → 一次修正 → 一次 citizen-audit 验证"为最小单元，支持断点续传 |

---

## 七、常用命令速查

```bash
export PATH="$HOME/.cargo/bin:$PATH"

# 核心门禁（一等公民基准数据来源）
make evolution-check                          # 架构计数快照（< 100 ms）
make citizen-audit                            # 8 项动态交叉审计
make citizen-impact                           # 改动后受影响毛细血管路由

# 一等公民逐项核查
cargo test --workspace --no-fail-fast 2>&1 | grep "^test result"   # C02 测试数
agent-body --help 2>&1 | grep -E "^\s{2}[a-z]" | grep -vE "^\s+help\b" | wc -l  # C03 CLI 子命令数
grep -cE "^CREATE (VIRTUAL )?TABLE" src/storage/schema.sql                       # C06 表数
ls docs/manual/[0-9]*.md | wc -l                                                 # C13 手册卷数
ls presentation/*.html | wc -l                                       # C16 演说 HTML 数
ls skills/*/SKILL.md                                                 # C15 Skill 清单
grep '^version' Cargo.toml | head -1                                 # C14 版本

# 文档链接有效性（C10）
grep -oE 'docs/design_doc/[^)]+' README.md | sort -u | while read f; do
  [ -f "./$f" ] && echo "✅ $f" || echo "❌ $f"
done

# 活跃 roadmap（追加 C 类条目用）
ls docs/src_doc/roadmap-endgame-m0-m4.md
```
