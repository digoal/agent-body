---
name: agent-body-retrospective
description: Agent Body 持续治理与多轮复盘技能（v3）：覆盖 Post-GA 发布后治理、确定性事实快照采集（含半接线假闭环、分目录 LOC 与路线图分裂探针）、承诺兑现审计、四角色对抗推演与以终为始 GAP 校准，杜绝“单元测试级假闭环”、净减法失血与离线不可复现评测。
---

# Agent Body 复盘技能（v3）

> 复盘不是复述聊天，也不是工程成果自我表扬，而是**用冷冰冰的证据校准方向**：上一轮承诺到底在**真实生产调用链**（而非仅 `#[cfg(test)]`）闭环了多少？发布后的外部牵引、供应链健康度与净代码量是在改善还是在恶化？下一阶段先止什么血、再砍什么债？

## Overview

本技能把单次复盘升级为**覆盖发版前与 Post-GA（发版后）全生命周期的连续治理闭环**：

1. **确定性事实先于主观阅读**：优先调用 [`skills/agent-body-retrospective/scripts/retro_snapshot.py`](scripts/retro_snapshot.py)（v3）一次性采集 Git 增量、历史复盘变更检测、分目录 Rust LOC、`body_state` core/full 双口径、半接线门禁探针（`issue_approval_token` 生产者 / `flush_audit_outbox` 消费者 / `fencing_token` 跨进程与校验者）、路线图账本分裂告警、仓库内评测留档状态与实时 GitHub Release/Tag/Post-GA CI 状态。
2. **承诺兑现审计（Delta Audit）**：第 2 轮起必须逐条核查上一轮路线图承诺是否真正在**默认生产运行路径**闭环，严打“只写库和单测却没有生产入口”的半接线假闭环。
3. **四视角联合对抗审视**：强制以 **CEO / 产品经理 / 架构师 / 开发者** 四个独立视角交叉质证（并覆盖发版后的外部真实信号与净减法兑现），再用**灵性原则（模板不显形）**自然融合成逻辑连绵的结论与概率性判断。
4. **路线图反向校准**：复盘若发现半接线闭环、账本分裂、落日 ADR 逾期或发版后 CI 转红，必须同步重校准唯一活跃路线图，绝不留下一份“队列全 `✅`、里程碑全 `[ ]`、线上带病运行”的幻觉文档。

## Trigger

在以下场景触发：

- 用户要求对 Agent Body 做阶段复盘、多轮回顾、发布前/Post-GA 评审、架构审计或制定下一阶段 Roadmap。
- 用户要求以终为始重新审视定位、产品边界、生态协作、外部市场牵引或是否该收敛/止损。
- 距离上次复盘出现大型提交、里程碑切换、正式发版（RC/GA）、Post-GA CI/供应链回归、净行数膨胀或重大安全/架构争议。

## Non-negotiable Rules

1. **证据先于叙事**：所有事实性结论必须落到源码 `file:line`、测试、CI 日志、Git 历史、真实活体数据库聚合统计或权威外部来源。
2. **区分事实、推断、判断**：正文清晰区分“已验证事实”“机制推断”和“概率性判断（含前提假设、适用边界与反证条件）”，绝不把未完成的 CI/测试或单测想象成生产闭环。
3. **不被 HTML 干扰**：严禁把 `presentation/*.html` 作为架构或功能已闭环的证据。
4. **复盘不夹带实现**：复盘任务只修改复盘脚本/技能、复盘档案、文档索引与路线图基线；**严禁在复盘中顺手修改 `src/`、`kernel/`、`contrib/`、`distributions/` 或 `Cargo.toml`/`Cargo.lock` 产品代码**。
5. **历史复盘不可篡改（含断链处理边界）**：每轮复盘必须写新文件 `docs/retrospective/YYYY-MM-DD-<slug>.md`（同日加 `-02`），显式引用上一轮复盘文件，绝不覆盖或修改历史复盘正文——即使历史复盘曾引用的代码路径后来被物理删除，也**禁止回头删改旧复盘**（应由链接校验器豁免历史归档，或在新一轮复盘中统一标注历史引用已失效）。
6. **灵性原则（模板不显形）**：下方结构与四视角是分析骨架，写成文章时必须逻辑衔接自然、口语化且惜字如金，不要机械照搬空洞模板词或生硬问答框。
7. **安全与隐私**：禁止泄露任何 Token/密钥/真实敏感路径；安全缺陷只说明攻击面、受影响路径与收敛方向，不构造可直接利用载荷。

## Workflow

### Step 0: 划定基线与验收口径

- 确认本轮复盘对象（全盘 / Post-GA 体检 / 某阶段开关）、对比起点（上一轮复盘基线 commit）和核心决策问题（发补丁热修 / 执行落日减法 / 止损收敛）。
- 若用户未给验收标准，先自建验收口径：至少回答“上轮哪些承诺真闭环、哪些属半接线或失真、发版后外部与供应链真相如何、当前主要矛盾是什么、下阶段严格门控排期是什么”。

### Step 1: 先跑确定性事实快照（禁止盲扫）

在逐个文件读源码之前，先执行仓库内置确定性快照脚本（v3）：

```bash
python3 skills/agent-body-retrospective/scripts/retro_snapshot.py --markdown --github
```

重点检查 v3 新增的 4 类高信号字段：
- `git.historical_retro_mutations`：是否存在近期提交违规篡改历史复盘正文；
- `manifest_and_loc.rust_code.by_dir`：分目录 Rust 行数是在真减法还是暗中膨胀（尤其 `src/audit/eagle`、`kernel`、`contrib`、`distributions`）；
- `runtime_parity` 半接线探针：`approval_token_prod_callers`、`audit_outbox_prod_flush_callers`、`fencing_token_uses_process_local_atomic`、`fencing_token_downstream_enforcers`、`mcp_l2_uses_body_kernel`；
- `eval_and_governance.roadmap_consistency` 与 `github.head_ci_failed_after_release`：路线图账本是否自相矛盾、评测是否仅有单机黑盒数据、发版后 `HEAD` CI 是否转红。

### Step 2: 承诺兑现与生产闭环审计（第 2 轮起必做）

拿着 Step 1 的基线与增量统计，对比**上一轮复盘文档**与**唯一活跃路线图**（`docs/src_doc/roadmap-endgame-m0-m4.md`），把上一轮每一项承诺和“明确不做”分类定性为五档之一：

- **真闭环（Production End-to-End Verified）**：默认构建、默认配置与真实生产入口均已闭环且有负测保护。
- **半接线/假闭环（Half-Wired / Test-Only Loop）**：功能或防御逻辑与 `#[cfg(test)]` 齐全，但生产链路缺失生产者、消费者或下游校验者（例如有签发函数却无任何 CLI/Web 调用者，或有写前 Outbox 却无后台自动 flush）。
- **仅原型/单轨（Prototype / Feature-Gated Only）**：代码在 `kernel/` 或 opt-in feature 中存在，旗舰却另写平行实现或仍走旧路径。
- **未闭环/受阻（Blocked / Open）**：有硬退出门未过（例如 Post-GA RustSec 红灯、A/B 核心口径未达 `-30%`、外部试用为零）。
- **违反非目标/纪律漂移（Scope or Discipline Drift）**：冻结目录继续加码、逾期不执行落日 ADR、或反向修改历史复盘文件。

### Step 3: 四视角联合对抗审视与 10 大反模式排查

围绕命中怀疑点的高信号源码、CI 日志、真实活体库与 GitHub API 状态，以四个独立视角做严格质证：

| 视角 | 必审核心问题 | Post-GA 增量必看点 |
|---|---|---|
| **CEO** | 外部价值到底有没有人用起来？是不是在用“工程与重构勤奋”掩盖“市场零牵引”？何时必须止损转向？ | Release/Tag 后的真实 Stars/Issues/PR/外部 Canary 反馈、30 天冷启动验证阈值、平台野心 vs 轻量核心收敛 |
| **产品经理** | 安全与降本开关上线后，真实操作者与外部开发者能不能顺畅落地并复现？ | L2 审批令牌有无实际签发入口、`body_state` core vs dev 暴露面、仓库内是否存在可第三方复核的 `docs/eval/` 产物 |
| **架构师** | 净行数是在真减法还是继续膨胀？双轨是在收敛还是借新特性再次平行生长？落日条款执行了吗？ | 分目录 Rust LOC 趋势、`kernel/` vs `canonical.rs` 平行实现、`adr-eagle-adjudication.md` 等落日触发检查 |
| **开发者** | Post-GA 供应链响应多快？安全控制是否存在“无生产者/无消费者/无跨进程校验”的死锁或假防线？ | `Cargo.lock` 与 `rustsec/advisory-db`、`issue_approval_token`/`flush_audit_outbox` 生产调用、`NEXT_FENCING_TOKEN` 跨进程行为 |

同时逐项对照 **10 大反模式红旗清单**：

1. **勾选漂移**：Roadmap 标 `[x]` / `✅`，但默认旗舰运行路径仍绕过设计目标或停在旧适配器。
2. **跳级扩张**：前序退出门未过即在同批提交里混写后续里程碑特性。
3. **God-Tool 膨胀**：`core10` 外壳不变，但 `body_state` 等复合工具在 `full`/`dev` 仍堆满数十个动作与参数。
4. **SPI 与代码双膨胀**：宣称减法收口，实测 `src/`/`kernel/`/`contrib/` 总 Rust 行数却净增且冻结目录继续加码。
5. **自证式审批**：PDP 直接采信调用方传入的 `confirm: true` 作为人类确认凭证。
6. **无生产者的防御层**：增加了 `trust_level` / `contradiction_refs` 等隔离字段与召回过滤，但生产写入路径只填默认值。
7. **自嗨评测**：真实任务评测集主要考察仓库自身文档，或缺少成对对照记录。
8. **假绿门禁**：本地缺工具而门禁回退通过，但远程 GitHub CI 红灯阻断制品产出。
9. **无生产者 / 无消费者 / 无校验者假闭环（Half-Wired Controls）**：废弃旧机制并写完新安全/Outbox/锁模块与满屏单测，但生产代码没有任何入口签发审批令牌、没有任何后台任务消费 Outbox、或锁递增序列仅存于进程内 `AtomicU64` 且下游零校验——结果上线后要么能力砖死，要么形同虚设。
10. **路线图账本分裂、单机黑盒评测与历史篡改**：活跃队列全 `✅` 但里程碑节仍保留 `[ ]` 旧叙事、发版说明与真实 commit 矛盾、A/B 评测台账只留在创始人单机目录导致仓库外无法复核，或为了消除断链而直接改写历史复盘文件。

### Step 4: 实证核查与实时状态确认

- 针对高风险发现精读精确的 `file:line`，并用 `rg` 验证全仓生产非测试调用者数。
- 运行低成本确定性校验（`make quality-gate`、`make citizen-audit`、`make evolution-check`、`make verify-tooling`）；若本地缺少 `cargo-audit`/`clippy` 等工具必须如实披露工具链差异。
- 条件允许时检查本机活体数据库只读聚合健康度（库体积、归档清理比例、`contradiction_refs` 实绩、事件对账），但必须屏蔽敏感内容。
- 联网检查时务必标注精确到分钟的北京时间（UTC+8），严禁猜想尚未结束的 CI Job 结果。

### Step 5: 撰写复盘文档与重校准路线图

1. 在 `docs/retrospective/YYYY-MM-DD-<slug>.md` 产出复盘文档（英文 kebab-case 文件名，正文中文）。
2. 同步重校准 **唯一活跃路线图** `docs/src_doc/roadmap-endgame-m0-m4.md`：
   - 彻底清理“队列 `✅` vs 里程碑 `[ ]`”的账本分裂，实事求是更新 M1/M2 已落地部分与新暴露的半接线/供应链阻塞；
   - 启用严格门控的下一阶段执行队列与可停损红线（不过门不解锁后继阶段）；
   - 追加本轮真实验证台账与快照摘录。
3. 更新索引文件：[`docs/retrospective/README.md`](../../docs/retrospective/README.md) 与 [`docs/README.md`](../../docs/README.md)。

### Step 6: 门禁校验与三段式交付

执行并确认全部通过（本技能 `SKILL.md` 受 `scripts/citizen_sync.py` C15 监管，改动后必须运行演化与一等公民门禁）：

```bash
python3 skills/agent-body-retrospective/scripts/retro_snapshot.py --markdown --github
python3 skills/agent-body-retrospective/scripts/retro_snapshot.py --json >/dev/null
make evolution-check
make citizen-audit
make verify-tooling
make quality-gate
git status --short
git diff --stat
```

确认 `roadmap_split_brain_warnings` 归零、无任何产品 Rust 代码与历史复盘/HTML 被误改，最终向用户输出精炼中文三段式总结（文件路径 / 做了什么 / 验证结果、核心决策与下一步建议），全部文件引用使用可点击 `file://` 链接。

## Deliverable Outline (灵性组织，禁止机械套壳)

每份第 2 轮及后续复盘文档应自然涵括以下逻辑要素（标题与组织可根据每轮核心矛盾微调，但要素不可缺失）：

1. **基线与核心判断（含概率性判断）**：当前版本/Commit/Post-GA CI 真相、本轮最核心的犀利定性与 90 天胜率/败局推演（写明前提假设与边界）。
2. **上轮承诺兑现审计（Delta Audit）**：逐项对照并区分真闭环 / 半接线假闭环 / 原型或双轨漂移 / 受阻。
3. **以终为始：终局假设校验与产品边界再校准**：结合外部市场反馈校准终局、明确真减法与战略收敛边界。
4. **四视角深剖与问题总账（P0 / P1 / P2）**：融合 CEO/PM/架构师/开发者洞见与 10 大反模式排查，逐条附 `file:line` 证据与影响半径。
5. **终局 GAP 矩阵与主要矛盾**：现状 -> 终局 -> 主要矛盾 -> 填平杠杆 -> 量化门控指标。
6. **严格门控的下一阶段 Roadmap 与止损线**：阶段时间窗、硬性 Exit Gate（不过门不进入下一阶段）、明确不做的止损红线。
7. **实操验证账本、待拍板事项（多方案+推荐）与下轮复盘触发条件**。
8. **精确信源与代码索引**。
