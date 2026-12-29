# RFC 29：`/api/v1/sessions/*` 响应信封统一（兼容双形态）

## 背景

审计（v1.4.3）发现同一前缀下两种响应形态并存：

- `GET /sessions/active`、`/sessions/tool-stats`（`/sessions/statements`）、`/sessions/dashboard`：裸 JSON（如 `{active_sessions, count, ttl_secs}`）。
- `GET|POST /sessions/:id/resources`、`POST /sessions/:id/reclaim`：标准信封 `{code, message, data, timestamp}`。

客户端需要按端点写两套解析逻辑。

## 方案（`v1.5.0` 已落地，非破坏双形态）

三个只读端点改为**双形态**输出：保留全部旧顶层字段，同时追加标准信封字段：

| 字段 | 说明 |
|---|---|
| 旧顶层字段 | 原样保留（Web UI `06_active_sessions.js` 与旧客户端零改动） |
| `code` / `message` / `timestamp` | 与 `WebResponse::success` 一致 |
| `data` | 与旧顶层字段内容相同的完整载荷（新客户端只读这里） |
| `deprecated_top_level_fields` | 恒为 `true`，提示旧顶层字段将被移除 |

代价：响应体约翻倍（仅这三个只读端点，窗口/条数已有上限）。

## 不在范围

- `/sessions/stream`（SSE）事件格式不变。
- `/sessions/:id/resources|reclaim` 已是标准信封，不变。

## 废弃窗口

- `v1.5.x`：已落地双形态并存（`data.sessions` + 旧顶层字段）。Web UI（`06_active_sessions.js`）已通过 `unwrapEnvelope()` 优先读取 `data`，旧服务端无 `data` 时回退顶层字段，前后端可独立升级。
- `v1.6.0` / `v1.7.0`：观察期后移除旧顶层字段（前提：确认外部客户端已切到读 `data`）。

## 验收

- 单测 `test_dual_envelope_keeps_legacy_fields_and_adds_standard_envelope`。
- `tests/web_full_e2e.rs` 全量通过（既有端点契约不变）。
