---
name: agent-body-citizen-align
description: 以代码与门禁输出为唯一真相源，核查 README 与文档中 16 类一等公民（C01~C16）是否与实现一致；原地修复 A/B 类文档漂移，按规范向活跃 roadmap 追加 C 类待办。触发词：对齐 README 一等公民、citizen align、文档与代码对齐、一等公民审计、citizen audit、readme sync。
---

# Agent Body — README 一等公民对齐 Skill (`agent-body-citizen-align`)

> **定位**：驻留于 `skills/agent-body-citizen-align/SKILL.md`。确定性计数与链接校验一律交由 `make evolution-check` 与 `make citizen-audit` 执行；本技能聚焦**差异分类决策、人工语义核对与 Roadmap 追加规范**。

---

## 一、零重扫开工协议（2 轮锁定差异）

严禁全仓 `grep` 或通读历史 `docs/src_doc/roadmap-phase*.md` 与 `docs/src_doc/archive/`，先执行：

```bash
export PATH="$HOME/.cargo/bin:$PATH"
make evolution-check           # 动态架构计数与漂移告警
make citizen-audit             # CC-1~CC-9 动态交叉审计
make citizen-impact            # 若已有改动，列出受影响毛细血管
```

只读 Tier-0 入口：`EVOLUTION_GUIDE.md`（16 类一等公民图谱）与唯一活跃路线图 `docs/src_doc/roadmap-endgame-m0-m4.md`。查符号优先使用 `codegraph explore "<SymbolName>"`。

> 若 `make evolution-check` 报漂移，先修漂移再做对齐。

---

## 二、差异分类决策树

```text
对齐发现差异
  ├─► 【A. 文档错误 / 落后于代码】─► 原地修正 README / 文档（计数、命令名、版本号、断链）
  ├─► 【B. 代码超前 / 文档未登记】─► 补充 README 说明或对应 docs/manual/ 章节
  └─► 【C. 文档规划但代码未实现】─► 向 docs/src_doc/roadmap-endgame-m0-m4.md 末尾追加标准条目
         ├─ 标优先级：P1（阻塞/安全）/ P2（核心）/ P3（增强/文档）
         ├─ 拆为 ≤ 30 分钟原子任务
         └─ 初始状态：⬜ 待办
```

---

## 三、一等公民 C01~C16 对齐矩阵（含 CC-9 特性记分卡）

> 下表所有**具体数字**均以当次 `make evolution-check` / `python3 scripts/evolution_manifest.py --json` 输出为唯一真相源，不在本技能中硬编码。

| 编号 | 类别（圈层） | 自动化核查命令 / 真相源 | 人工语义核对点 | 处理规则 |
|:---:|---|---|---|---|
| **C01** | Rustdoc / 注释（R1） | `make citizen-audit`（CC-4）+ `grep -E "^//!" src/lib.rs src/body/mod.rs src/brief/mod.rs src/storage/mod.rs` | 模块级 `//!` 与 README 描述语义是否一致 | 文档错误→改文档；注释缺失→记 L1 微改或追加 roadmap |
| **C02** | 测试套件（R1） | `RUST_TEST_THREADS=1 make test`（主工作区）+ `make check-extensions`（解耦包） | README / 发版说明测试总数与 `verified_tests` 是否一致 | 数字漂移→改文档与 `EVOLUTION_GUIDE.md`；缺测→追加 roadmap |
| **C03** | CLI 命令树（R1） | `agent-body --help \| grep -E "^\s{2}[a-z]" \| grep -vE "^\s+help\b"` | Quick Start 示例命令名与子命令参数是否真实可用 | 幽灵/错名→改 README / `docs/manual/03-cli-reference.md` |
| **C04** | MCP / Web / Parity（R1） | `python3 scripts/evolution_manifest.py --json \| python3 -c "import sys,json; print(json.load(sys.stdin)['counts']['mcp_tools'])"` + `cargo test --locked --lib -- domain_tools_stay_within_4kib_in_dev_and_ops` | `body_demo_scenario(action="parity")` 矩阵是否无缺口；RFC 28 四领域工具 `dev`/`ops` 各自 `<= 4075 B`；RFC 29/30 新增端点 1:1:1 对等且高危动作归类 `L2_SUPERVISED` | 计数漂移→改 badge 与 MANIFEST；缺口→追加 roadmap |
| **C05** | 配置模板（R1） | `make citizen-audit`（CC-2） | README 配置示例字段名、顶层归属、默认值是否与 `config.example.toml` 一致 | 字段过期→修正文档示例 |
| **C06** | 存储 Schema（R1） | `grep -cE "^CREATE (VIRTUAL )?TABLE" src/storage/schema.sql` + `make citizen-audit`（CC-1） | 实表与 FTS5 虚表分项统计是否匹配（当前 33 = 27 + 6） | 计数漂移→改 README 与 MANIFEST |
| **C07** | Benchmark、PDP 与特性记分卡（R2） | `make evolution-check`（`W/M/DQ/COMP/PR`）+ `make citizen-audit`（CC-9 `FEATURE_CATALOG` 覆盖率 + 发射点检查） | Benchmark 版本与负载范围一致；诚实区分 WebUI+REST（`07_fact_manual.js`、`08_memory_override.js`、`09_memory_governance.js`、`18_consciousness.js`）与 REST-only；`body_state` action 计数与源码对齐（`core=7` / `dev=78` / `ops=105` / `full=105`）；`FEATURE_CATALOG` 覆盖 **27 项**核心特性（Wave 3 14 + Wave 4 4 + Wave 5 4 + RFC 31/32 2 + Wave 6 2：`reflex_activation_bus` / `shift_handover_chain` + RFC 42 1：`consciousness_negentropy`）、`EvolutionAction` 4 态演进动作与激活率、`primary_kpi`/`counter_metric`/`min_sample_size > 0` 齐全且非测试 `src/` 存在遥测发射字面量 | 计数/口径漂移→改文档与 MANIFEST；缺口→追加 roadmap |
| **C08** | 质量门禁与 CI（R2） | `grep -E "^(quality-gate\|evolution-check\|citizen-audit\|arch-check\|lint-\|verify-tooling)" Makefile` | README 声称门禁项数与 `Makefile` 依赖是否一致；含 `CC-9_feature_scorecard_coverage` 校验说明 | 文档超前→追加 roadmap；文档缺失→补说明 |
| **C09** | MANIFEST 活地图（R2） | `EVOLUTION_GUIDE.md` `<!-- MANIFEST: -->` vs `make evolution-check` | 全字段与源码零漂移 | 漂移→修 MANIFEST；脚本漏检→追加 roadmap |
| **C10** | 架构规格书（R3） | `ls docs/design_doc/`（覆盖 `01~37`）+ `grep -oE 'docs/design_doc/[^)]+' README.md \| sort -u` | README 引用链接是否 100% 存在且编号连续 | 断链→修 README；内容缺口→低优 roadmap |
| **C11** | 活跃路线图（R3） | `test -f docs/src_doc/roadmap-endgame-m0-m4.md && grep -n "roadmap-endgame-m0-m4.md" README.md EVOLUTION_GUIDE.md docs/README.md` | 避免指向旧 `roadmap-phase*.md` | 指针过时→统一指向唯一活跃路线图 |
| **C12** | 安装 / 开发指南（R3） | `make citizen-audit`（CC-7） | `INSTALL.md`、`docs/arch/`、`docs/src_doc/development.md` 命令与路径有效性 | 命令过期→修文档；缺失→按需追加 roadmap |
| **C13** | 官方使用手册（R3） | `ls docs/manual/[0-9]*.md \| wc -l` | 卷数与 README 声明是否一致 | 计数漂移→改 README；缺卷→追加 roadmap |
| **C14** | 门面与版本（R4） | `grep '^version' Cargo.toml \| head -1` vs `grep 'Version.*v' README.md \| head -3` | badge 版本与 `docs/releases/` 最新说明一致 | 滞后→修 README 与发版说明 |
| **C15** | 内置 Skill（R4） | `ls skills/*/SKILL.md` + `make citizen-audit`（CC-8） | `skills/` 下所有 Skill 是否已登记至 `citizen_sync.py` C15 且无过期计数 | 未登记或漂移→更新文档 / C15 |
| **C16** | 演说 HTML / SVG（R4） | `ls presentation/*.html \| wc -l` + `ls docs/markdown/svg/*.svg` + `make citizen-audit`（CC-6） | 演说数量（含 `index.html` 统计口径）与 `architecture.svg` 是否匹配 | 口径/数字漂移→改 README；勿擅改 `presentation/*.html` |

---

## 四、标准五步工作流

1. **采集基准事实**：运行 `make evolution-check` 与 `make citizen-audit`（如需留档请保存至 `~/new/tmp/`，禁止散落写入其他临时目录）。按需运行 `RUST_TEST_THREADS=1 make test` 获取实测测试数。
2. **逐项比对**：按 C01→C16（含 `CC-9_feature_scorecard_coverage`）填写下方对齐扫描表，标明 `A` / `B` / `C` / `OK`。
3. **执行 A/B 类修正**：原地修复 README、`EVOLUTION_GUIDE.md` MANIFEST、`docs/manual/`、`docs/releases/` 中的事实偏差，改完立即重跑 `make citizen-audit` 确认未引入新漂移。
4. **C 类追加 Roadmap 条目**：严格按下方模板追加至 `docs/src_doc/roadmap-endgame-m0-m4.md` 末尾（严禁虚构 README / 设计文档未明确规划的功能）：

   ```markdown
   ### CA-01 — <简明功能名> [P<优先级>] ⬜ 待办

   **来源一等公民**：C<NN> — <类别名>
   **README/文档声明**：<原文引用，≤ 50 字>
   **代码现状**：<如实描述缺口>
   **实施触点**：1. `src/<module>/...` — <改动描述>；2. `docs/manual/<卷>.md` — <文档描述>
   **验收标准**：`make quality-gate` 通过 + <可验证标准>
   **估时**：<≤ 30 min 或拆分>
   ```

5. **收尾验收**：重跑 `make evolution-check && make citizen-audit`，按三段式格式（文件路径 / 做了什么 / 下一步建议）交付。

---

## 五、对齐扫描表模板

| 编号 | 一等公民类别 | 文档声明值 | 代码实测值（命令来源） | 差异类型 | 处理结果 |
|:---:|---|---|---|:---:|---|
| C01~C16 | <填写具体项> | <原文声明> | <命令实际输出> | A/B/C/OK | <修正位置或 CA 编号> |

---

## 六、边界与收尾 Checklist

- **红线约束**：① 代码与门禁输出是唯一真相源；② 本技能**不修改源码**（代码实现须转交 `agent-body-developer`）；③ C 类条目估时 ≤ 30 min，只基于显式文字规划；④ 严禁通读历史 `roadmap-phase*.md` 与 `docs/src_doc/archive/`。
- [ ] `make evolution-check` 无漂移报错
- [ ] `make citizen-audit` 9 项（CC-1~CC-9）全 PASS（含 `CC-9_feature_scorecard_coverage` 校验 `FEATURE_CATALOG` 全量覆盖）
- [ ] A/B 类修正仅改动文档，未触碰任何源码
- [ ] C 类条目已按标准格式追加至 `docs/src_doc/roadmap-endgame-m0-m4.md`
- [ ] 已输出三段式交付小结（文件路径 / 做了什么 / 下一步建议）
