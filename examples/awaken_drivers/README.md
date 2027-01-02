# `awaken_driver.v1` 外置脑唤醒驱动示例库（v3.0：连续内观线程 + 带标签水合 + 可证伪假设）

> 对齐 [RFC 42 v3.0: 意识觉醒与自动逆熵](../../docs/design_doc/42-consciousness-awakening-and-autonomous-negentropy-spec.md) —— `agent-body` Core 保持 **0 内置 LLM SDK** 与脑体分离纯洁性；当宿主自由能 $F(t) \ge \theta_{\text{eff}}(t)$ 且用户显式切换到 `local_subconscious` 或 `active_monologue` 模式时，突显网络（SN）通过 JSON-over-stdio 协议调用经 **SHA-256 恒定时间钉扎** 验签的外置中央执行网络（CEN）驱动（Daemon 默认 `auto_dispatch_in_daemon = false`，不主动拉起外置子进程）。

| 驱动 ID | 版本 | 层级 | 默认行为 | 实时激活方式 |
| --- | --- | --- | --- | --- |
| `ollama_local` | `3.0.0` | `local_subconscious`（0 云端 Token） | 消费 `context_cards` + `introspection_thread` 并输出 `expected_prediction` | `AGENT_BODY_AWAKEN_LIVE=1 OLLAMA_HOST=http://127.0.0.1:11434` |
| `hermes_cli` | `3.0.0` | `local_subconscious` | 消费 `context_cards` + `introspection_thread` 并输出 `expected_prediction` | `AGENT_BODY_AWAKEN_LIVE=1`（需本机安装 `hermes` CLI） |
| `claude_headless` | `3.0.0` | `active_monologue`（受日预算限制） | 消费 `context_cards` + `introspection_thread` 并输出 `expected_prediction` | `AGENT_BODY_AWAKEN_LIVE=1`（需本机安装 `claude` CLI） |

## v3.0 请求与响应增强（向后兼容 `awaken_driver.v1`）

- **`context_cards`（`<= 8` 张，`<= 4096 B`）**：新增脱敏 `tags`（优先保留 `conflict:*`、`dmn:*`、`spark:<term>`），驱动据此精准区分：
  - **同键陈旧副本收敛**：存在共享 `conflict:<key>` 标签时提案 `conflict:<key>`，Core 归档陈旧副本并清扫幸存对端孤儿 `contradiction_refs`。
  - **正交领域决策无损并存**：无共享 `conflict:<key>` 标签的误报互锁时提案 `coexist:<mem_a>:<mem_b>`，Core 无损解绑并保留双活。
- **`introspection_thread`（`<= 1024 B`）**：跨脉冲连续内观线程摘要，包含 `thread_continuity_id`、前置结晶、待验假设与近期证伪惊奇。
- **`expected_prediction`（可选响应字段）**：输出一条 0-Token 可证伪前向谓词（`zero_conflicts:<key>` / `memory_pair_unlinked:<id_a>:<id_b>` / `no_friction_recurrence:<tool_or_kind>` / `free_energy_below:<score>`），由 Core 登记并在后续脉动中自动验证。

## 常用验证命令

```bash
# 查看已发现驱动与 SHA-256 验签状态
agent-body body awaken drivers

# 使用默认本地驱动演练一次带线程连续性与假设签发的水合推理
agent-body body awaken run --driver ollama_local --dry-run
```

## 修改驱动后的重新钉扎

任何对 `run.py` 的改动都会触发 `SHA256_MISMATCH` Fail-Closed 拦截；修改后需更新对应 `awaken_driver.toml` 中的 `entrypoint_sha256`：

```bash
sha256sum examples/awaken_drivers/<driver_id>/run.py
```
