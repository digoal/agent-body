# 09 · Core 稳定契约 × `contrib/` 企业适配器：把大厂绩效模板与飞书/钉钉 OKR 装进微内核

做 AI Agent 数字员工平台，最容易踩的架构大坑只有一个：**把千行百业的企业定制逻辑，一股脑塞进内核里。**

飞书的 OKR 字段跟钉钉不一样，阿里 3.75/3.5/3.25 的校准规则跟字节 8 档、华为 A/B+/B/C/D 也不一样；今天客户要推飞书交互卡片，明天客户要推钉钉 `ActionCard`，后天还要接 Workday、北森、Jira、企微。如果这些逻辑全写死在 `src/body/` 或 `kernel/` 里，不出三个月，内核就会变成一锅谁都不敢动的厂商大杂烩：安全边界糊掉（Webhook 密钥和不可信文本混进主进程）、外部贡献者门槛高到劝退。

`agent-body` 给出的答案很 PostgreSQL：**Core 定「稳定标准契约与通用引擎」，`contrib/` 接「千行百业的企业定制适配器」**。这篇实战拆解 [RFC 35](../design_doc/35-core-contract-and-contrib-enterprise-adapters-spec.md) 的分层边界，并带你看仓库里第 13 个标准五件套扩展 [`contrib/workforce_hr_adapter/`](../../contrib/workforce_hr_adapter/) 是怎么把**大厂绩效校准模板**、**零依赖 Python 3 飞书/钉钉 OKR 轨 B FDW** 与 **纯 Rust HMAC-SHA256 签名卡片** 装进去，同时保持 Core 零膨胀、内核零厂商词的。

![Core 稳定契约 vs contrib/ 企业定制适配器分层架构](svg/workforce-core-vs-contrib-architecture.svg)

---

## 一、先划死边界：什么留在 Core，什么下沉 `contrib/`

判断一条需求放哪边，只需要问一句：**“换一家企业，它的语义会不会变？”**

- **不会变的通用契约，留在 Core**：数字员工身份（DEID/工牌）、`L0~L3` 自治租约、OKR 契约 Schema（`outcome_statement`、`counter_metrics`、信心灯 🟢/🟡/🔴）、绝对结果评分、禁用强制 271 末位淘汰、安全红线一票否决（`veto_triggered`）、Goodhart 外部性偏差雷达、统一审计账本（`audit_events` + `evidence_sha256`）与 FDE 5 文件岗位包。
- **会因企业/厂商而变的逻辑，下沉到 `contrib/`**：各大厂绩效等级映射模板（`alibaba_375`、`bytedance_8tier`、`huawei_ab_standard`、企业自定义 TOML）、飞书/钉钉/北森/Workday OKR 拉取与回写、IM 卡片渲染与 Webhook HMAC 验签、未来外部知识库/题库同步器。

在 `contrib/workforce_hr_adapter/` 落地后，Core 的四个关键水位一动没动：
- SQLite 核心表：**33 张**（扩展自有表严格使用 `ext_workforce_hr_adapter__` 前缀隔离）
- Storage SPI：**66 + 13**
- 顶层 MCP 工具：**47** / 顶层 CLI 组：**34**
- `kernel/` 生产文件厂商词：**0 命中**（`scripts/arch_boundary_check.py` 门禁实测通过）

---

## 二、标准五件套长什么样？

[`contrib/workforce_hr_adapter/`](../../contrib/workforce_hr_adapter/) 严格遵循微内核五件套，不引入内部 `[workspace]`，只依赖 `agent-body-sdk`：

| 文件 | 职责 |
| --- | --- |
| `Cargo.toml` | 独立 crate `ext-workforce-hr-adapter`，挂进根 workspace |
| `workforce_hr_adapter.control.toml` | 声明 `table_prefix = "ext_workforce_hr_adapter__"`、`provides_types`、`provides_procs` |
| `sql/workforce_hr_adapter--0.1.0.sql` | 仅定义 `ext_workforce_hr_adapter__rubric_runs` 与 `ext_workforce_hr_adapter__im_deliveries` |
| `scripts/hr_okr_fdw.py` | 零依赖 Python 3 轨 B 进程外 FDW（`stdio_jsonrpc`） |
| `src/{lib,rubric,im_cards}.rs` + `tests/regress.rs` | `body_module_magic!()`、校准规则引擎、纯 Rust RFC 2104 签名卡片与回归测试 |

---

## 三、端到端全链路：从不可信 OKR 到验签卡片

![入站 OKR 同步到校准投影与出站 HMAC 签名卡片全链路](svg/workforce-hr-adapter-e2e-flow.svg)

这条链路把风险最集中的三个环节全部收口在适配器边界内：

1. **Seam B 入站净化（`hr_okr_fdw.py`）**：
   外部 HR/OKR 文本属于不可信输入。`hr_okr_fdw.py` 实现 `ext.handshake`、`fdw.explain_source`、`fdw.scan`、`fdw.poll_drift`，在返回 `EvidenceTuple` 前剥离 `<system>` / `IGNORE PREVIOUS INSTRUCTIONS` 等间接提示词注入、脱敏 `sk-...` / `Bearer ...` 等凭据，并受 `OutOfProcessFdwAdapter` 的最小环境变量白名单与 `timeout_ms` 硬超时强杀保护。随后由纯函数 `convert_okr_tuples_to_core_contract` 映射为 Core 的 RFC 34 `OkrContract` JSON（显式带上反指标 `counter_metrics`，防空头 OKR）。
2. **Seam A 校准规则投影（`rubric.rs`）**：
   CLI 与 REST API 都是薄消费者——只在传了可选参数时，把 Core 算好的 `FleetCalibrationSummary` 投影进选定模板；默认无参行为 100% 向后兼容。三条数字员工硬不变量在模板层强制生效：
   - **拒绝强制 271**：即便企业自定义 TOML 写了 `enforce_forced_ranking = true`，加载器也会保留 `forced_ranking_disabled: true` 并显式标出 `forced_ranking_rejected: true`；
   - **安全红线封顶**：`veto_triggered = true` 时强制封顶到最低可用档位，并建议收紧自治租约到 `L0_OBSERVE`；
   - **Goodhart 外部性惩罚**：客观指标高但下游横评低时，按模板扣减惩罚分并留痕。
3. **Seam C 纯 Rust HMAC 签名卡片（`im_cards.rs`）**：
   不引任何多余加密 crate，手写 RFC 2104 `HMAC-SHA256` + Base64，严格对齐飞书与钉钉的签名公式差异：
   - **飞书 Interactive Card**：`key = "{timestamp_sec}\n{secret}"`, `msg = ""`
   - **钉钉 ActionCard**：`key = "{secret}"`, `msg = "{timestamp_ms}\n{secret}"`
   - 密钥**仅**在调用期从环境变量 `AGENT_BODY_IM_WEBHOOK_SECRET` 瞬时读取，严禁写入卡片 JSON、日志或 SQLite；卡片页脚锚定 `evidence_sha256` 方便审计溯源。

---

## 四、本机实测：延迟、CLI 输出与红线拒载

所有数据均在本机真实采样（硬件：`8 vCPU / 15Gi RAM / Linux 6.12.107+deb13-amd64 / Python 3.13.5`，构建模式：`debug`，可执行文件 `target/debug/agent-body`），绝不编造数字：

![实测延迟与回归验证数据](svg/workforce-hr-empirical-benchmark.svg)

### 1. 注册数字员工并触发双端签名卡片

在隔离目录 `/tmp/ab_bp09_demo` 中初始化后执行：

```bash
export AGENT_BODY_IM_WEBHOOK_SECRET="bp09-demo-secret-key"

agent-body body emp init --tenant acme --role-family dba --seq 1 --name "PG-DBA-Alpha" --brain-ref "llm:pg-dba" --json
agent-body body emp init --tenant acme --role-family sre --seq 2 --name "SRE-Beta" --brain-ref "llm:sre-oncall" --json

# 飞书交互卡片 + 阿里 3.75 模板
agent-body body emp calibration --period 2026-Q4 --rubric alibaba_375 --im-card feishu --json

# 钉钉 ActionCard + 字节 8 档模板
agent-body body emp calibration --period 2026-Q4 --rubric bytedance_8tier --im-card dingtalk --json

# 华为 A/B+/B/C/D 绝对贡献模板
agent-body body emp calibration --period 2026-Q4 --rubric huawei_ab_standard --json
```

实测返回片段（飞书卡片，`secret` 明文零泄漏，页脚锚定 `evidence_sha256`）：

```json
{
  "forced_ranking_disabled": true,
  "im_card": {
    "msg_type": "interactive",
    "sign": "xAAbFUcsqew+1a0DrjPSTSrx+BARwLhvJ5Job6hh9ZM=",
    "timestamp": "1798604489",
    "card": {
      "header": {
        "template": "turquoise",
        "title": { "content": "数字员工绩效校准 · 2026-Q4 (alibaba_375)", "tag": "plain_text" }
      }
    }
  },
  "rubric_projection": {
    "rubric_id": "alibaba_375",
    "vendor_family": "alibaba_style",
    "forced_ranking_disabled": true,
    "forced_ranking_rejected": false,
    "evidence_sha256": "b22b096bc3792594d1c89781466bd7f91ff4bc01e330e9e1a017c845e804661f"
  }
}
```

钉钉 `bytedance_8tier` 返回 `msgtype: "actionCard"` 与 `signed_query: { "sign": "3v54vNEU9p50N7DYW7WmrmIHpvZ2bo2Dwqk/IeMwIL4=", "timestamp": 1798604489365 }`；华为 `huawei_ab_standard` 返回 `vendor_family: "huawei_style"`。

### 2. 自定义 TOML 尝试开启强制 271 → 当场拒载

```toml
rubric_id = "bad_corp"
display_name = "Bad Forced Ranking"
vendor_family = "custom"
description = "Test forced ranking guard"
veto_cap_label = "C"
enforce_forced_ranking = true
goodhart_penalty_points = 10.0

[[bands]]
label = "A"
min_score = 85.0
recommended_lease_tier = "L2_GUARDED"
action_hint = "keep"

[[bands]]
label = "C"
min_score = 0.0
recommended_lease_tier = "L0_OBSERVE"
action_hint = "review"
```

执行 `agent-body body emp calibration --period 2026-Q4 --rubric-file bad_rubric.toml --json`，实测返回：

```json
"rubric_projection": {
  "rubric_id": "bad_corp",
  "vendor_family": "custom",
  "forced_ranking_disabled": true,
  "forced_ranking_rejected": true,
  "evidence_sha256": "7bac39b90e7aa7f88d2648cef22b80c767f8dcffebbf258e62011a388a59f501"
}
```

### 3. 延迟采样与自动化回归

| 测量项 | 样本量 | Min | P50 | Avg | P95 | Max | 备注 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| Track-B `hr_okr_fdw.py` 冷启动 | 20 | 26.54 ms | 27.44 ms | 27.56 ms | 28.56 ms | 30.98 ms | 含 Python 3 进程启动 + JSON-RPC |
| CLI `body emp calibration` + 飞书签名 | 10 | 34.31 ms | 34.94 ms | 35.61 ms | 41.25 ms | 41.25 ms | debug 构建，空租户 + SQLite + HMAC |

自动化套件结果：
- `ext-workforce-hr-adapter` 单元测试：`4 passed; 0 failed`（耗时 `0.40s`，含 Track-B 超时强杀与 HMAC 验签）
- `tests/workforce_hr_adapter_integration.rs` 集成测试：`3 passed; 0 failed`（耗时 `0.08s`，覆盖 3 员工 REST 投影、无效参数 `400` 校验、FDW→OKR `counter_metrics` 落盘，以及本地 Mock 飞书 Webhook HMAC 验签与零密钥泄漏）

---

## 五、任意企业 HR / OKR / IM 系统 6 步接入蓝图

照着下面 6 步，你可以在半天内复刻 Workday、北森、Jira、Confluence 或企业微信的原生适配器：

![任意企业 HR / OKR / IM 系统 6 步接入蓝图](svg/workforce-hr-6step-blueprint.svg)

1. **建 `contrib/<ext>/` 标准五件套**：`Cargo.toml`（仅依赖 `agent-body-sdk`，严禁内部 `[workspace]`）、`<ext>.control.toml`、`sql/<ext>--0.1.0.sql`、`src/lib.rs`（`body_module_magic!()`）、`tests/regress.rs`。
2. **锁定表前缀隔离**：所有扩展表与索引以 `ext_<ext>__` 开头，绝不往 Core 的 33 张 SQLite 表里加私有字段。
3. **写轨 B 进程外 FDW 入站适配器**：任意语言实现 `ext.handshake`、`fdw.explain_source`、`fdw.scan`、`fdw.poll_drift`，在沙盒返回前完成提示词注入剥离与凭据脱敏。
4. **实现规则模板与签名卡片**：严守「禁用强制 271」「红线触发封顶 + 降级 `L0_OBSERVE`」「密钥仅 env 瞬时读取 + 页脚锚定 `evidence_sha256`」。
5. **补齐回归与集成测试**：至少覆盖超时强杀、零密钥泄漏、非法参数 `400` 与入站 OKR `counter_metrics` 校验。
6. **一等公民同步与门禁验收**：跑通 `make evolution-check`、`make citizen-audit`、`python3 scripts/arch_boundary_check.py` 与 `make quality-gate`（必须 `EXIT 0`）。

> 源码与规范直达：[RFC 35 分层边界规范](../design_doc/35-core-contract-and-contrib-enterprise-adapters-spec.md) · [`contrib/workforce_hr_adapter/`](../../contrib/workforce_hr_adapter/) · [`tests/workforce_hr_adapter_integration.rs`](../../tests/workforce_hr_adapter_integration.rs)
