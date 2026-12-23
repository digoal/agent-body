# Agent Body 可复现评测归档与外测目录（`docs/eval/`）

本目录沉淀两类公开、可追溯、可复现的实证资料：

1. **已冻结版本可复现基线归档**：[`v1.2.0-ga-summary.md`](v1.2.0-ga-summary.md)（机器可读伴随 JSON：[`v1.2.0-ga-summary.json`](v1.2.0-ga-summary.json)），完整引用并脱敏汇总 [`docs/releases/v1.2.0.md`](../releases/v1.2.0.md) 中的工程测试、30 天归档模拟、Benchmark v4.1 与 Track 3 / Track 1 配对 A/B 实测数字。
2. **`R7-T5` 30 天外部真实开发者 Canary 与 GAP 剖析套件**：
   - [`CANARY-30D.md`](CANARY-30D.md)：外测接入协议、隐私边界与 30 天 Go / Pivot 退出验收标准；
   - [`CANARY-RECRUITMENT.md`](CANARY-RECRUITMENT.md)：对外公开招募公告与 5 分钟零破坏接入指南；
   - [`track3-uncached-gap-analysis.md`](track3-uncached-gap-analysis.md)：`Track 3` `uncached` 口径未破 `-30%` 的源码级预算剖析与待实测假设（`H1–H3`）；
   - [`OUTREACH-KIT.md`](OUTREACH-KIT.md)：`R9-2` 主动外推物料包（公众号实证长文、90 秒演示分镜、1v1 陪跑话术、`Show HN` 英文帖与 MCP 目录投递模板）；
   - [`scripts/canary_feedback_tally.py`](../../scripts/canary_feedback_tally.py)：外测反馈脱敏草稿生成（`draft`）与 30 天外部开发者去重门槛汇总（`tally`）；
   - [`.github/ISSUE_TEMPLATE/canary_feedback.yml`](../../.github/ISSUE_TEMPLATE/canary_feedback.yml)：结构化外部试点反馈表单（聚焦 `core` 10 工具 Profile）。

---

## 数据口径与诚实声明

- **仓库内可复现清单**：[`tests/real_tasks/tasks.json`](../../tests/real_tasks/tasks.json)（20 题多领域冷启动与混合任务）、[`tests/real_tasks/track2_long_horizon.json`](../../tests/real_tasks/track2_long_horizon.json)（4 题长程任务）与 [`tests/real_tasks/track3_cross_session.json`](../../tests/real_tasks/track3_cross_session.json)（4 题跨会话接力任务）。
- **外部 Canary 状态**：截至 `2026-12-23`（GitHub Releases 当前最新预编译版为 [`v1.2.9`](../releases/v1.2.9.md)，`main` 本地已定版 [`v1.4.0`](../releases/v1.4.0.md)，外测窗口截至 `2027-01-08`），独立外部开发者真实回执尚为 **`0 / 3`**（收集中），本目录**不预填**任何外部留存或未实测指标。
- **隐私边界**：含宿主机本地路径、会话文本与令牌信息的原始运行账本默认保留在用户本地 `~/.agent-body/eval/real_tasks/`（不纳入 Git），仅将脱敏统计汇总纳入本目录追踪。

---

## 本地复现命令

```bash
# 1. 记录单次配对运行（control 与 treatment 分开采集，如实分别传 uncached --tokens 与 --cache-read-tokens）
python3 scripts/real_task_eval.py record \
  --task-manifest tests/real_tasks/track3_cross_session.json \
  --runs-dir ~/.agent-body/eval/real_tasks \
  --arm control \
  --task-id cs-01 \
  --model your-model \
  --client your-client \
  --repeat 1 \
  --success \
  --tokens 30000 \
  --cache-read-tokens 100000 \
  --latency-ms 30000

# 2. 按双口径生成 Track 3 汇总报告（cache_inclusive 与 uncached 分开检验）
python3 scripts/real_task_eval.py report \
  --track cross_session \
  --token-metric cache_inclusive \
  --task-manifest tests/real_tasks/track3_cross_session.json \
  --runs-dir ~/.agent-body/eval/real_tasks \
  --tasks 4 --models 2 --clients 1 --repeat 3 --paired \
  --json-out /tmp/track3-cache-inclusive.json

python3 scripts/real_task_eval.py report \
  --track cross_session \
  --token-metric uncached \
  --task-manifest tests/real_tasks/track3_cross_session.json \
  --runs-dir ~/.agent-body/eval/real_tasks \
  --tasks 4 --models 2 --clients 1 --repeat 3 --paired --no-gate \
  --json-out /tmp/track3-uncached.json
```
