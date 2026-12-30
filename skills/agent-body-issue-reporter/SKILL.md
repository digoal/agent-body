---
name: agent-body-issue-reporter
description: 基于 RFC 36 的 0-Token 硬摩擦采集、跨机指纹 ab-fp:<12hex> 去重与 L1 白名单脱敏，协助数字员工向 digoal/agent-body 提交高质量、零泄漏、零重复的 GitHub Issue 或 +1 环境矩阵评论。
---
# Agent Body 自进化 Issue 提报助手 (`agent-body-issue-reporter`)

> **定位**：把全网数字员工在生产中遇到的确定性硬摩擦转化为可复现、已去重、零隐私泄漏的 GitHub Issue，严格隔离“0-Token 采集”与“低 Token 草案润色”。

## 核心隐私与防刷屏红线

1. **物理隐私隔离**：起草 Issue 时，模型**只能读取** `agent-body body issue-candidates --json` 或 `agent-body body issue-draft --json` 的 L1 脱敏输出；**严禁**读取原始会话日志、业务源码、SQLite 原始表或用户 `.env`/凭据文件。
2. **先查重再建单**：任何候选在提交前必须先用 `ab-fp:<12hex>` 查重；命中已有 Issue 时严禁新开重复单，改为追加 `+1` 环境矩阵评论。
3. **人类显式确认门禁**：在执行 `gh issue create` 或 `gh issue comment` 前，必须向用户展示完整标题、标签与正文，获得显式确认（`y/N`）后再提交。
4. **隐私 fail-closed**：一旦 `privacy_audit.verified_clean` 不为 `true`，立即中止外发流程。

## 标准 4 步工作流

### 1. 0-Token 拉取硬摩擦候选

```bash
agent-body body issue-candidates --window 14d --min-count 3 --tier l1 --json
```

- 仅当 `candidates` 非空且 `privacy_audit.verified_clean == true` 时进入下一步；
- 若用户只希望暴露最小信息，可改用 `--tier l0`（零证据文本，仅指纹与环境矩阵）。

### 2. 生成单题脱敏草案（可选低 Token 模型润色）

```bash
agent-body body issue-draft --fingerprint <ab-fp:12hex> --window 14d --out /tmp/ab-issue-draft.md --json
```

如需模型润色，仅把上述 JSON 交给模型整理以下字段（不得补充任何未脱敏本机信息）：
- 标题（保留 `[P0/P1/P2][category]` 前缀）；
- 概要与最小复现步骤；
- 环境矩阵（版本 / OS / Arch / 存储后端 / MCP 档位）；
- 预期行为 vs 实际行为；
- **必须原样保留**隐藏指纹标记 `<!-- ab-fp:<12hex> -->`。

### 3. `gh` 指纹查重（零重复建单）

```bash
gh issue list -R digoal/agent-body --state all --search "ab-fp:<12hex>" --json number,title,state,url
```

- **命中已有 Issue**：使用 `dedup_comment_markdown`（`+1` 环境矩阵评论），经用户确认后执行 `gh issue comment <number> -R digoal/agent-body --body-file <comment.md>`；
- **未命中**：经用户确认后执行 `gh issue create -R digoal/agent-body --title "<title>" --label "..." --body-file /tmp/ab-issue-draft.md`。

### 4. 升级修复后的闭环验收

上游修复并升级本机 `agent-body` 后：
- 若候选附带 `replay_hint`，运行 `agent-body hooks replay-bench --path <harvest_jsonl>` 验证从 `FAIL` 转 `PASS`；
- 再次运行 `agent-body body issue-candidates --window 7d` 确认该指纹不再复发。

## 验收 Checklist

- [ ] `zero_token_guarantee == true` 且 `privacy_audit.verified_clean == true`
- [ ] 全文不含任何 API Key、Token、邮箱、私有 IPv4、DSN 或原始 `$HOME` 路径
- [ ] 已执行 `gh issue list --search "ab-fp:<12hex>"` 查重
- [ ] 正文/评论末尾保留 `<!-- ab-fp:<12hex> -->`
- [ ] 已向用户展示完整全文并获得显式确认后再调用 `gh`
