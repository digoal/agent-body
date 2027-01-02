# `awaken_driver.v1` 外置脑唤醒驱动示例库

> 对齐 [RFC 42: 意识觉醒与自动逆熵](../../docs/design_doc/42-consciousness-awakening-and-autonomous-negentropy-spec.md) —— `agent-body` Core 保持 **0 内置 LLM SDK**、脑体分离纯洁性；当宿主自由能 $F(t) \ge \theta_{\text{ignite}}$ 且用户显式切换到 `local_subconscious` 或 `active_monologue` 模式时，通过 JSON-over-stdio 协议调用下列经 **SHA-256 恒定时间钉扎** 验签的外置驱动。

| 驱动 ID | 层级 | 默认行为 | 实时激活方式 |
| --- | --- | --- | --- |
| `ollama_local` | `local_subconscious`（0 云端 Token） | 确定性离线证据综合 | `AGENT_BODY_AWAKEN_LIVE=1 OLLAMA_HOST=http://127.0.0.1:11434` |
| `hermes_cli` | `local_subconscious` | 确定性离线证据综合 | `AGENT_BODY_AWAKEN_LIVE=1`（需本机安装 `hermes` CLI） |
| `claude_headless` | `active_monologue`（受日预算限制） | 确定性离线证据综合 | `AGENT_BODY_AWAKEN_LIVE=1`（需本机安装 `claude` CLI） |

## 常用验证命令

```bash
# 查看已发现驱动与 SHA-256 验签状态
agent-body body awaken drivers

# 使用默认本地驱动演练一次觉醒与伴随放电验真
agent-body body awaken run --driver ollama_local --dry-run
```

## 修改驱动后的重新钉扎

任何对 `run.py` 的改动都会触发 `SHA256_MISMATCH` Fail-Closed 拦截；修改后需更新对应 `awaken_driver.toml` 中的 `entrypoint_sha256`：

```bash
sha256sum examples/awaken_drivers/<driver_id>/run.py
```
