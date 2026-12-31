---
name: agent-body-issue-reporter
description: 基于 RFC 41（兼容 RFC 36）的 8 类 0-Token 硬摩擦采集、分母基线统计、<=2KiB 隔离润色包、本地冷却/回归账本、二次隐私 fail-closed 验毒与 gh 跨机指纹 ab-fp:<12hex> 去重提单助手。
---
# Agent Body 自进化 Issue 提报助手 v2 (`agent-body-issue-reporter`)

> **定位**：把全网数字员工在生产中遇到的 8 类确定性硬摩擦（`self_fault`、`guard_fp`、`prescription_miss`、`waste_signal`、`dx_contract_ambiguity`、`perf_regression`、`feature_harmful_or_dead`、`retro_recurring_friction`）转化为带分母基线、已跨机去重、零隐私泄漏的 GitHub Issue，严格物理隔离“0-Token 采集”与“受控低 Token 润色”。

## 核心隐私与防刷屏红线

1. **物理隐私隔离**：起草或润色 Issue 时，模型**只能读取** `body issue-candidates --json` 或 `body issue-draft --llm-bundle --json` 中的 `llm_enrichment_bundle`（严格 `<= 2048 B`，仅含静态仓内相对模块提示与 L1 脱敏骨架）；**严禁**读取原始会话日志、业务源码、SQLite 原始表或用户 `.env`/凭据文件。
2. **默认 dry-run + 二次验毒门禁**：任何待外发（含模型润色后）的 Markdown 必须经过 `body issue-submit` 的 Rust 确定性二次 `validate_outbound_markdown` 门禁（检查密钥/路径/私有 IP/邮箱/URL、体积上限与隐藏指纹标记 `<!-- ab-fp:<12hex> -->`）。未通过直接 fail-closed 拦截。
3. **先查重再建单（含跨版本 `[Regression]`）**：提交前基于 `ab-fp:<12hex>` 查询远端与本地状态账本：
   - 远端 `OPEN` 且在本地冷却期内 -> `cooldown_skip`（防刷屏）；
   - 远端 `OPEN` 且非冷却期 -> `comment_plus_one`（追加 `+1` 环境矩阵评论）；
   - 远端 `CLOSED` -> `create_regression`（自动加 `[Regression]` 前缀并关联旧单号）；
   - 未命中 -> `create_new`。
4. **人类显式确认门禁**：`body issue-submit` 默认 `--dry-run`，仅在向用户展示完整预览并获得显式确认后才允许追加 `--confirm` 执行真实 `gh` 外发。

## 标准 5 步工作流

### 1. 0-Token 拉取 8 类硬摩擦候选与分母基线

```bash
agent-body body issue-candidates --window 14d --min-count 3 --tier l1 --json
```

- 核对 `zero_token_guarantee == true` 与 `privacy_audit.verified_clean == true`；
- 结合 `denominator_calls`、`friction_rate_bps` 与 `report_state`（`new` | `reported_cooldown` | `muted` | `regression`）过滤噪声；
- 如需查看已冷却/静默条目，追加 `--include-reported`；如仅需零证据最小集，改用 `--tier l0`。

### 2. 生成单题脱敏草案与 `<= 2 KiB` 隔离润色包

```bash
agent-body body issue-draft --fingerprint <ab-fp:12hex> --window 14d --llm-bundle --out /tmp/ab-issue-draft.md --json
```

### 3. （可选）受控隔离模型润色

仅将上一步输出的 `llm_enrichment_bundle` 与 `issue_markdown` 交给模型整理：
- 保留 `[P0/P1/P2][category]`（及 `[Regression]`）前缀；
- 仅依据 `crate_module_hints`（仓内相对路径）与 `skeleton_evidence` 补充复现步骤与根因假设；
- **必须原样保留**隐藏指纹标记 `<!-- ab-fp:<12hex> -->`，严禁写入任何 IP、邮箱、密钥、DSN 或本机绝对路径。

### 4. `body issue-submit` 默认 dry-run 二次验毒与 `gh` 去重预览

```bash
agent-body body issue-submit --fingerprint <ab-fp:12hex> --body-file /tmp/ab-issue-draft.md --json
```

- 确认 `outbound_validation.verified_clean == true` 与 `dedup_action` 符合预期；
- 若出现隐私残留，命令会以 fail-closed 退出并累加 `agent_body_issue_submissions_total{outcome="privacy_blocked"}`。

### 5. 人类确认后提交并记录本地账本（或静默）

```bash
# 仅在用户显式确认后执行真实外发（自动写入 issue_flywheel_state 14d 冷却账本）
agent-body body issue-submit --fingerprint <ab-fp:12hex> --body-file /tmp/ab-issue-draft.md --confirm --json

# 若决定暂不提报，可静默该指纹；或用 reset 解除静默
agent-body body issue-mark --fingerprint <ab-fp:12hex> --status muted --note "known local setup" --json
```

也可通过 MCP `body_governance`（`action=issue_candidates | issue_draft | issue_mark`）或 WebUI `#body-issue-flywheel-card` 审阅、Preview 与静音。

## 验收 Checklist

- [ ] `zero_token_guarantee == true` 且 `privacy_audit.verified_clean == true`
- [ ] `llm_enrichment_bundle` 序列化体积 `<= 2048 B` 且无 `$HOME`/业务数据
- [ ] 已执行 `body issue-submit`（dry-run）通过二次验毒与 `gh` 去重路由
- [ ] 正文/评论保留 `<!-- ab-fp:<12hex> -->`
- [ ] 已向用户展示完整全文并获得显式确认后才追加 `--confirm`
- [ ] 修复升级后确认 `self_observability.post_upgrade_decay_rate` 上升且指纹不再复发
