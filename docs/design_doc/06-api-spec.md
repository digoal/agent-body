# 06 — 接口规范（API Spec）

> [!NOTE]
> **历史设计基线与当前演进对照**：本文档初稿沉淀自早期接口设计期。当前 **`v1.5.1`** 全部 **47 个原生 MCP 工具**（含 `core`［别名 `minimal`］10 / `dev` 21 / `ops` 23 / `full` 47 档位、`agent-body mcp --gateway [--gateway-profile <minimal|full>]` 聚合适配［上游配置于 `config.toml` `[gateway]` / `[[gateway.upstreams]]`］、`defer_loading` / `input_examples` ≤5 与 `body_state` **81 个 action**）、**34** 组 CLI 命令（含 `shim install|status|uninstall`）、Web REST API（含 `/api/v1/memories/{detail,quality,boost,downweight,govern}`、`GET /metrics` 与 `X-Trace-Id`/`traceparent`）及精简发行版 CLI/MCP 契约，请以 [04-mcp-integration.md](../manual/04-mcp-integration.md)、[08-web-dashboard.md](../manual/08-web-dashboard.md)、[21-observability-and-telemetry-spec.md](21-observability-and-telemetry-spec.md)、[24-brain-body-bus-and-connectors-spec.md](24-brain-body-bus-and-connectors-spec.md) 及源码 [src/api/mcp_tools/mod.rs](../../src/api/mcp_tools/mod.rs) 为准。

> Agent Body 产品设计 · 交付件 6/7
> 版本: v2.0 · 更新: 2026-11-15 (新增端口防撞、混合检索、爆炸半径推演、会话完工结清工具)

---

## 一、接口总览

agent-body 对外提供三套等价接口，功能完全一致：

| 通道 | 协议 | 传输 | 使用者 |
|------|------|------|--------|
| MCP | JSON-RPC 2.0 | stdio / SSE | AI Agent |
| REST | HTTP/JSON | TCP 127.0.0.1:8765 | 脚本、Web UI、外部集成 |
| CLI | 子命令 | 终端 | 人工操作、shell 脚本 |

三套接口共享同一个 Service 层，行为完全一致。

---

## 二、MCP 工具定义

### 2.1 body_brief — 上下文摘要

获取当前机器的完整上下文摘要，供 Agent 在新会话开始时快速了解环境。

**参数:**

```json
{
  "query": {
    "type": "string",
    "description": "可选：本次开工的焦点或关键词，用于优先检索相关的记忆、资产和上下文"
  },
  "session_id": {
    "type": "string",
    "description": "可选：当前会话 ID，用于关联会话级增量与上下文"
  },
  "budget_tokens": {
    "type": "integer",
    "default": 2000,
    "description": "可选：brief 输出的最大 token 预算"
  },
  "include_receipt": {
    "type": "boolean",
    "default": false,
    "description": "可选：是否附加 RecallReceipt 可观测回执"
  }
}
```

**返回:**

```json
{
  "timestamp": "2026-11-15T10:30:00+08:00",
  "memory": {
    "total": 8234,
    "recent": [
      {
        "id": "uuid",
        "type": "decision",
        "summary": "项目 agent-body 主存储选型: SQLite",
        "created_at": "2026-11-15T09:00:00+08:00",
        "tags": ["agent-body", "存储"]
      }
    ]
  },
  "env": {
    "os": "Ubuntu 22.04 LTS (x86_64)",
    "cpu": "AMD EPYC 7763 (128 cores)",
    "memory": "251.5 GB (used: 45.2 GB)",
    "disk": "/: 1.8TB (49%)",
    "services": [
      {"name": "PostgreSQL", "version": "16.4", "port": 5432, "status": "running"}
    ]
  },
  "assets": {
    "total": 12456,
    "active_projects": [
      {"path": "<workspace>/work/agent-body/", "desc": "Agent Body 产品设计", "last_modified": "10min ago"}
    ]
  },
  "changes": {
    "last_24h": 15,
    "highlights": [
      {"type": "file_modified", "target": "03-feature-spec.md", "time": "2026-11-15T10:24:00+08:00"}
    ]
  }
}
```

---

### 2.2 body_placement_suggest — 对象放置与路径建议

当 Agent 准备在宿主机新建项目、生成脚本、写入重要笔记或产生临时数据时调用此接口，获取符合宿主机规范的标准落盘路径与命名安全指引。

**参数:**

```json
{
  "object_type": {
    "type": "string",
    "enum": ["project", "script", "skill", "note", "tmp", "src", "other"],
    "required": true,
    "description": "准备生成的对象类别"
  },
  "name": {
    "type": "string",
    "required": true,
    "description": "对象名称或建议文件名 (例如 'pg_slowlog_analyzer', 'pg_tuning_notes')"
  },
  "intent": {
    "type": "string",
    "required": true,
    "description": "对象的用途与生命周期预期 (例如 '长期复用的 PG 慢查询分析工具', '临时调试运行日志')"
  },
  "tags": {
    "type": "array",
    "items": {"type": "string"},
    "description": "技术栈或业务标签 (如 ['python', 'postgres', 'dba'])"
  },
  "security_level": {
    "type": "string",
    "enum": ["public", "internal", "confidential", "secret"],
    "default": "internal",
    "description": "保密级别"
  }
}
```

**返回:**

```json
{
  "suggested_path": "<workspace>/shared_proj/pg_slowlog_analyzer/",
  "rule_matched": "shared_tools",
  "reason": "长期复用的程序与脚本库统一存放在 <workspace>/shared_proj/",
  "naming_convention": "snake_case 目录命名，子目录下配备入口脚本与 README.md",
  "recommended_permissions": "0755",
  "conflict_detected": false,
  "guidelines": [
    "需包含使用示例与依赖说明",
    "严禁将敏感凭据硬编码，应通过环境变量或脱敏配置传入"
  ]
}
```

---

### 2.3 body_placement_rules — 获取目录规范规则库

**参数:**

```json
{
  "pattern_type": {
    "type": "string",
    "description": "过滤指定类型的规则 (project/script/tmp/note 等)"
  }
}
```

**返回:**

```json
{
  "rules": [
    {"rule_name": "shared_proj", "type": "script", "target_base_dir": "<workspace>/shared_proj/", "desc": "长期沉淀的程序与脚本"},
    {"rule_name": "work_projects", "type": "project", "target_base_dir": "<workspace>/work/", "desc": "常规立项的工作工程目录"},
    {"rule_name": "tmp_files", "type": "tmp", "target_base_dir": "<workspace>/tmp/", "desc": "可随时清理的临时文件与日志"},
    {"rule_name": "skills", "type": "skill", "target_base_dir": "<workspace>/skills/", "desc": "沉淀的 AI 技能目录"},
    {"rule_name": "notes", "type": "note", "target_base_dir": "<workspace>/note/", "desc": "重要笔记与清单"}
  ]
}
```

---

### 2.4 body_memory_add — 写入记忆

```json
{
  "type": {
    "type": "string",
    "enum": ["decision", "task", "experience", "preference", "fact", "note"],
    "required": true,
    "description": "记忆类型"
  },
  "content": {
    "type": "string",
    "required": true,
    "description": "记忆正文"
  },
  "summary": {
    "type": "string",
    "description": "一句话摘要，不提供则自动从 content 截取前 100 字"
  },
  "expires_at": {
    "type": "string",
    "description": "可选 RFC3339 过期时间；到期后停止召回并由后台归档（内置存储支持，pg_tx 暂不支持）"
  },
  "supersedes_id": {
    "type": "string",
    "description": "可选前驱记忆 ID（非 core 档支持）；写入后建立 supersedes 边，自动标定 rev:v<N> 并将前驱状态置为 outdated"
  },
  "expected_version": {
    "type": "integer",
    "description": "可选前驱预期版本号 CAS 保护（非 core 档支持）；版本不匹配返回 MEMORY_VERSION_CONFLICT"
  },
  "evidence_refs": {
    "type": "array",
    "items": {"type": "string"},
    "description": "可选证据锚点列表（非 core 档支持）；打标 evidence:<ref> 并写入 references 图边"
  },
  "tags": {
    "type": "array",
    "items": {"type": "string"},
    "description": "标签列表"
  },
  "source_session": {
    "type": "string",
    "description": "来源会话 ID（Agent 自动填充）"
  },
  "source_agent": {
    "type": "string",
    "description": "来源 Agent 名称"
  },
  "pinned": {
    "type": "boolean",
    "default": false,
    "description": "是否永不衰减"
  },
  "sensitive": {
    "type": "boolean",
    "default": false,
    "description": "是否敏感信息（掩码输出）"
  },
  "context_ids": {
    "type": "array",
    "items": {"type": "string"},
    "description": "关联的资产/服务/其他记忆的 ID"
  }
}
```

**返回:**

```json
{
  "id": "550e8400-e29b-41d4-a716-446655440000",
  "created_at": "2026-11-15T10:30:00+08:00",
  "embedding_status": "done"
}
```

---

### 2.3 body_memory_search — 搜索记忆

```json
{
  "query": {
    "type": "string",
    "required": true,
    "description": "搜索关键词或自然语言描述"
  },
  "type": {
    "type": "string",
    "enum": ["decision", "task", "experience", "preference", "fact", "note"],
    "description": "按类型过滤"
  },
  "tags": {
    "type": "array",
    "items": {"type": "string"},
    "description": "按标签过滤（AND 关系）"
  },
  "time_range": {
    "type": "object",
    "properties": {
      "start": {"type": "string", "format": "date-time"},
      "end": {"type": "string", "format": "date-time"}
    },
    "description": "时间范围"
  },
  "status": {
    "type": "string",
    "enum": ["active", "archived", "outdated"],
    "default": "active"
  },
  "limit": {
    "type": "integer",
    "default": 20,
    "maximum": 100
  },
  "search_mode": {
    "type": "string",
    "enum": ["hybrid", "fts", "semantic"],
    "default": "hybrid",
    "description": "搜索模式"
  },
  "fts_weight": {
    "type": "number",
    "minimum": 0,
    "maximum": 1,
    "default": 0.5,
    "description": "FTS 在混合搜索中的权重"
  }
}
```

**返回:**

```json
{
  "results": [
    {
      "id": "uuid",
      "type": "decision",
      "content": "项目 agent-body 主存储选型: SQLite + FTS5 + sqlite-vec",
      "summary": "agent-body 存储选型: SQLite",
      "tags": ["agent-body", "存储", "决策"],
      "weight": 0.95,
      "score": 0.87,
      "created_at": "2026-11-15T09:00:00+08:00",
      "source": {
        "agent": "Antigravity",
        "session_id": "abc-123"
      }
    }
  ],
  "total": 3,
  "query_time_ms": 45
}
```

---

### 2.4 记忆生命周期治理（已收敛至 `body_memory_audit`）

> 早期设计中的独立列表、更新、删除工具已统一收敛为 **`body_memory_audit`**（支持列表/审计、状态退场 `outdated`、修订谱系追溯 `history_id`、Fast-Weight 与 Sleep Compaction），新增修订请使用 `body_memory_add`（支持 `supersedes_id` + `expected_version`）。完整参数见 [04-mcp-integration.md](../manual/04-mcp-integration.md)。

---

### 2.9 body_asset_register — 注册资产

```json
{
  "path": {
    "type": "string",
    "required": true,
    "description": "文件或目录的绝对路径"
  },
  "type": {
    "type": "string",
    "enum": ["directory", "project", "script", "document", "dataset", "config", "media", "other"],
    "required": true,
    "description": "资产类型，包含 directory 目录一等公民"
  },
  "owner": {
    "type": "string",
    "default": "user:digoal",
    "description": "归属主体 (如 'user:digoal', 'agent:session-123', 'system')"
  },
  "security_level": {
    "type": "string",
    "enum": ["public", "internal", "confidential", "secret"],
    "default": "internal",
    "description": "保密级别"
  },
  "description": {
    "type": "string",
    "description": "资产人类可读描述"
  },
  "desc_kv": {
    "type": "object",
    "description": "结构化语义元数据 KV (如 {'purpose': '美股抓取', 'ttl': '30d', 'upstream': 'SEC'})"
  },
  "tags": {
    "type": "array",
    "items": {"type": "string"}
  },
  "usage": {
    "type": "string",
    "description": "使用方法说明（特别是脚本类）"
  },
  "dependencies": {
    "type": "array",
    "items": {"type": "string"},
    "description": "依赖的其他资产路径或 ID"
  }
}
```

**返回:**

```json
{
  "id": "uuid",
  "path": "<workspace>/work/agent-body/",
  "type": "project",
  "owner": "user:digoal",
  "security_level": "internal",
  "size": "82KB (6 files)",
  "created_at": "2026-11-15T10:30:00+08:00"
}
```

---

### 2.10 body_asset_search — 搜索资产 (Phase 59~63 Omni-RRF)

```json
{
  "query": {"type": "string", "required": true, "description": "自然语言或关键词查询"},
  "limit": {"type": "integer", "default": 20},
  "detail_level": {"type": "string", "enum": ["micro", "standard", "full"], "default": "standard"},
  "asset_type": {"type": "string", "description": "按资产类型过滤 (如 directory/script/project)"},
  "modality": {"type": "string", "description": "按模态过滤 (code/doc/image/pdf/office/db/audio/video)"},
  "kv_filter": {"type": "string", "description": "desc_kv 元数据过滤 (如 schema_version=2.0 或 format=svg)"},
  "graph_hops": {"type": "integer", "default": 1, "description": "属性图拓展跳数 (0~2)"},
  "fuzzy": {"type": "boolean", "default": true, "description": "是否启用模糊 n-gram/编辑距离通道"},
  "include_links": {"type": "boolean", "default": true, "description": "是否融合 links 文档/代码互链"}
}
```

---

### 2.11 body_asset_scan — 目录扫描与分级颗粒度建档 (Phase 59~63)

依据宿主机 `scan_policies` 策略自动执行分级扫描，**杜绝一股脑全量生成**：
- 白名单目录：深入递归到最深层，提取纯 Rust 多模态 L1A (`schema_version=2.0`) + `asset_chunk` 切片 + 全文 FTS5 + 向量 Embedding + 关联 Links；
- 黑名单目录：**止于当前目录层级**，仅建档该目录实体本身标量，绝不深入递归子文件，严禁文本切块与向量；
- 受限目录：仅浅层索引主要入口与 README，跳过大文件向量化。

```json
{
  "path": {
    "type": "string",
    "required": true,
    "description": "要扫描的目录路径"
  },
  "enrich_with_ollama": {"type": "boolean", "default": false, "description": "是否调用本地 Ollama 进行 L2 语义/视觉增强标注"},
  "enrich_limit": {"type": "integer", "default": 50, "description": "单批增强最大条目数"},
  "mine_knowledge": {"type": "boolean", "default": false, "description": "是否同步从章节切片挖掘实体属性图与 PMI 术语共现"},
  "extract_knowhow": {"type": "boolean", "default": false, "description": "是否使用 L2 模型抽取带原文锚定校验的原子 Know-How"},
  "backfill_multimodal": {"type": "boolean", "default": false, "description": "是否仅回填存量缺失 schema_version=2.0 的多模态资产"}
}
```

**返回:**

```json
{
  "scanned_dirs": 156,
  "deep_scanned_files": 342,
  "shallow_blocked_dirs": [
    {
      "path": "<workspace>/work/project-x/node_modules",
      "size": "340MB",
      "items_count": 14208,
      "tier": "shallow",
      "reason": "黑名单策略命中: 止于当前目录层级，未递归下钻，未生成向量与全文"
    }
  ],
  "discovered": [
    {"path": "<workspace>/work/project-x/", "type": "project", "tier": "deep"},
    {"path": "<workspace>/shared_proj/tool.py", "type": "script", "tier": "deep"}
  ],
  "embeddings_queued": 48,
  "elapsed_ms": 860
}
```

---

### 2.12 body_env_processes — 动态任务与进程感知

查询宿主机上除 systemd 守护服务外的活跃动态对象（任务脚本、Worker、临时分析进程、GPU占用与端口）。

**参数:**

```json
{
  "owner": {
    "type": "string",
    "description": "按发起主体过滤 (如 'agent:hermes_cron')"
  },
  "min_cpu_pct": {
    "type": "number",
    "default": 1.0,
    "description": "过滤 CPU 占用底噪 (百分比)"
  }
}
```

**返回:**

```json
{
  "processes": [
    {
      "pid": 14208,
      "name": "python3",
      "command": "python <workspace>/shared_proj/pg_monitor/check_slowlog.py",
      "owner": "agent:hermes_cron",
      "associated_path": "<workspace>/shared_proj/pg_monitor/check_slowlog.py",
      "cpu_pct": 98.2,
      "mem_bytes": 440401920,
      "gpu_allocated_mb": 0,
      "started_at": "2026-11-15T08:30:00+08:00",
      "status": "running"
    }
  ]
}
```

---

### 2.10 body_env_show — 环境信息

```json
{
  "section": {
    "type": "string",
    "enum": ["all", "system", "services", "software", "network", "cron", "env_vars"],
    "default": "all"
  },
  "service_name": {
    "type": "string",
    "description": "查看特定服务详情"
  }
}
```

**返回 (section=services):**

```json
{
  "services": [
    {
      "name": "PostgreSQL",
      "version": "16.4",
      "port": 5432,
      "pid": 1234,
      "status": "running",
      "uptime": "15d 3h",
      "details": {
        "data_dir": "/data/pg16",
        "config_file": "/etc/postgresql/16/main/postgresql.conf",
        "connections": {"active": 5, "max": 200},
        "databases": ["postgres", "mydb", "analytics"],
        "total_size": "45.2 GB"
      }
    }
  ]
}
```

---

### 2.11 环境快照与跨维度检索（已收敛）

> 早期设计中的环境快照与跨维度搜索已分别收敛至 **`body_env_show`**（环境状态展示与变更对比）、**`body_changes_since`**（增量变更）、**`body_memory_search`**（记忆混合检索）与 **`body_asset_search`**（资产 Omni-RRF 检索），详见 [04-mcp-integration.md](../manual/04-mcp-integration.md)。

---

### 2.16 body_port_check — 端口防撞诊断与可用推荐

在启动任何服务或监听端口前主动校验冲突。

**参数:**
```json
{
  "port": { "type": "integer", "description": "拟占用的网络端口号", "minimum": 1, "maximum": 65535 },
  "suggest_count": { "type": "integer", "default": 3, "description": "若冲突，返回推荐可用空闲端口个数" }
}
```

**返回:**
```json
{
  "port": 8080,
  "status": "OCCUPIED",
  "conflict": {
    "pid": 29841,
    "name": "python3",
    "command": "python <workspace>/shared_proj/dashboard/app.py",
    "owner": "user:digoal"
  },
  "recommended_free_ports": [8081, 8082, 8083],
  "advice": "端口已被用户进程占用，建议使用 8081"
}
```

---

### 2.17 body_links_impact — 变更爆炸半径推演

评估重构、改动或删除特定文件/服务对上下游的影响范围。

**参数:**
```json
{
  "target": { "type": "string", "description": "被评估对象的绝对路径或服务名" },
  "max_depth": { "type": "integer", "default": 3, "description": "依赖传递推演最大跳数" }
}
```

**返回:**
```json
{
  "target": "<workspace>/shared_proj/pg_slowlog/utils.py",
  "risk_level": "HIGH",
  "direct_dependents": [
    { "type": "asset", "id": "<workspace>/work/pg_monitor_cron/run.py", "relation": "references" }
  ],
  "indirect_dependents": [
    { "type": "cron", "id": "pg-daily-scan", "depth": 2 }
  ],
  "summary": "发现 1 个直接脚本与 1 个定时任务依赖该资产，改动需确保接口向后兼容。"
}
```

---

### 2.18 body_session_close — 会话完工结算与垃圾回收

在 Agent 任务完成时调用，清理临时资产并归档会话纪要。

**参数:**
```json
{
  "session_id": { "type": "string", "description": "当前会话的唯一标识" },
  "clean_temp": { "type": "boolean", "default": true, "description": "是否自动回收 <workspace>/tmp 下本会话创建的临时文件" }
}
```

**返回:**
```json
{
  "session_id": "session-1024",
  "cleaned_files_count": 3,
  "freed_bytes": 1048576,
  "changes_summary": "本会话新增文件 2 个，修改 1 个",
  "saved_memory_id": "mem-auto-close-883"
}
```

---

## 三、REST API 路由表

所有 REST 接口前缀: `http://127.0.0.1:8765/api/v1`

认证: `Authorization: Bearer <token>`（token 在 `~/.agent-body/token`）

| 方法 | 路径 | 对应 MCP 工具 |
|------|------|---------------|
| GET | `/brief`（支持 `?include_receipt=true` 返回 `RecallReceipt`） | body_brief |
| POST | `/memory`（parity 路由 `/api/v1/memories/add` 支持 `supersedes_id`/`expected_version`/`evidence_refs`） | body_memory_add |
| GET | `/memory/search?q=...`（parity 路由 `/api/v1/memories/search` 支持 `?include_receipt=true`） | body_memory_search |
| GET/POST | `/api/v1/memories/audit`（支持 `?history_id=` 双向修订谱系查询，及 `retire_id`/`expected_version`/`retire_reason` 受控退场 `outdated`） | body_memory_audit |
| GET | `/memory?last=20` | body_memory_audit / CLI `memory list` |
| PATCH | `/memory/:id` | body_memory_audit / body_memory_add |
| DELETE | `/memory/:id` | body_memory_audit (retire) |
| POST | `/asset` | body_asset_register |
| GET | `/asset/search?q=...` | body_asset_search |
| POST | `/asset/scan` | body_asset_scan |
| GET | `/env` | body_env_show |
| GET | `/env/service/:name` | body_env_show (service_name) |
| POST | `/env/snapshot` | body_env_show / CLI `env snapshot` |
| GET | `/search?q=...` | body_memory_search + body_asset_search |
| GET | `/health` | 健康检查（无需认证） |
| GET | `/status` | 服务状态 |
| GET | `/api/v1/body/employees/exec-summary` | RFC 40 CEO 经营经济账与风险敞口摘要（`emp_exec_summary`） |
| GET | `/api/v1/body/employees/hr-funnel` | RFC 40 HR 5 阶段人才漏斗与校准摘要（`emp_hr_funnel`） |
| GET | `/api/v1/body/employees/self-retro-fleet` | RFC 40 数字员工自省覆盖率与承诺改善总览 |
| GET/POST | `/api/v1/body/employees/:id/self-retro` | RFC 40 拉取自省证据包 / 提交证据锚定自省（`emp_self_retro` / `emp_retro_commit`） |
| GET/POST | `/api/v1/body/employees/:id/pip` | RFC 40 查看 PIP 达标验真 / 发起 PIP 计划 |
| POST | `/api/v1/body/employees/:id/pip/close` | RFC 40 结案 PIP 计划 |
| GET | `/api/v1/body/issues/candidates` | RFC 41 0-Token 扫描 8 类硬摩擦候选与 `self_observability`（须 Bearer 鉴权） |
| GET | `/api/v1/body/issues/draft` | RFC 41 单题脱敏 Issue 草案与 `<= 2 KiB` 隔离润色包（`llm_bundle=true`，须 Bearer 鉴权） |
| POST | `/api/v1/body/issues/mark` | RFC 41 写入指纹冷却/静默/重置状态账本（`issue_flywheel_state`，须 Bearer 鉴权） |
| POST | `/api/v1/body/issues/submit` | RFC 41 二次隐私 fail-closed 验毒 + `gh` 去重提单器（默认 `confirm=false` dry-run，须 Bearer 鉴权） |
| GET | `/api/v1/benchmark/compare?a=<ID>&b=<ID>` | 实证基准两次运行对比（参数名为 `a` 与 `b`，非 `run_a`/`run_b`） |

> **Wave 8 兼容别名与响应头注记**：REST 层额外保留 `/api/v1/status`、`/api/v1/env`、`/api/v1/memory/search`、`POST /api/v1/memory`、`/api/v1/asset/search`、`POST /api/v1/asset/scan` 兼容别名，并对所有响应默认下发 `Content-Security-Policy`。早期草图中的 `/audit/trace/:id` 与 `/audit/olap` 已下线/合并至 `/api/v1/audit/*` 查询族。

### REST 错误格式（向后兼容超集）

```json
{
  "code": "NOT_FOUND",
  "message": "Memory with id 'uuid' not found",
  "data": null,
  "error": {
    "code": "NOT_FOUND",
    "message": "Memory with id 'uuid' not found"
  }
}
```

标准错误码:

| HTTP | code | 说明 |
|------|------|------|
| 400 | INVALID_REQUEST | 参数校验失败 |
| 401 | UNAUTHORIZED | Token 缺失或无效 |
| 404 | NOT_FOUND | 资源不存在 |
| 409 | CONFLICT | 资源冲突（如重复注册） |
| 429 | RATE_LIMITED | 请求过频 |
| 500 | INTERNAL_ERROR | 内部错误 |

---

## 四、CLI 命令清单

> **历史蓝图说明（v0.x）**：以下清单保留早期设计草图供演进回溯，部分命令名已重塑。现行 `v1.4.0` 权威 **34 组顶层 CLI** 请以 [03-cli-reference.md](../manual/03-cli-reference.md) 为准。主要映射：`start`/`stop`/`restart` -> `daemon` / `make restart`；`watch add|rm|list` -> `config.toml` `[scanner]` + `asset scan`；`export`/`import` -> `storage cold-export` / `storage migrate` / `analytics export`；`db` -> `storage` / `feedback`。

```
agent-body                          # 显示帮助
agent-body init                     # 初始化
agent-body start                    # 启动 daemon
agent-body stop                     # 停止 daemon
agent-body restart                  # 重启
agent-body status                   # 查看状态
agent-body health                   # 健康检查
agent-body logs [--follow]          # 查看日志

# Brief
agent-body brief [--section X] [--focus KEYWORD] [--verbose]

# Memory
agent-body memory add --type TYPE --content TEXT [--tags a,b] [--pinned] [--sensitive]
agent-body memory search QUERY [--type TYPE] [--limit N] [--mode hybrid|fts|semantic]
agent-body memory list [--last N] [--type TYPE] [--status STATUS]
agent-body memory show ID
agent-body memory update ID [--content TEXT] [--status STATUS] [--tags a,b]
agent-body memory delete ID [--hard]

# Assets
agent-body asset register PATH --type TYPE [--desc TEXT] [--tags a,b] [--usage TEXT]
agent-body asset search QUERY [--type TYPE] [--tags a,b]
agent-body asset scan PATH [--depth N] [--auto-register]
agent-body asset list [--type TYPE] [--last N]
agent-body asset show ID
agent-body asset remove ID [--hard]

# Environment
agent-body env show [--section SECTION]
agent-body env service NAME
agent-body env snapshot [--label LABEL]
agent-body env snapshots list
agent-body env diff SNAPSHOT_A SNAPSHOT_B    # P1

# Watch (P1)
agent-body watch add PATH
agent-body watch rm PATH
agent-body watch list

# Changes (P1)
agent-body changes list [--since DURATION] [--type TYPE]

# Search
agent-body search QUERY [--scope memory,assets,env] [--limit N]

# Database
agent-body db stats
agent-body db vacuum
agent-body db backup [--output PATH]
agent-body db repair
agent-body db reembed                       # 重新生成所有 embedding

# MCP
agent-body mcp                              # 启动 MCP stdio 通道（供 Agent 连接）

# Export / Import
agent-body export --format json|sqlite --output PATH [--type memory|assets|all]
agent-body import --from PATH [--merge]

# Config
agent-body config show
agent-body config set KEY VALUE
agent-body config edit                      # 用 $EDITOR 打开 config.toml
```

---

## 五、事件钩子接口（P2）

```json
{
  "hook": "on_memory_write",
  "event": {
    "memory_id": "uuid",
    "type": "decision",
    "content": "...",
    "tags": ["agent-body"]
  },
  "timestamp": "2026-11-15T10:30:00+08:00"
}
```

支持的钩子:

| 钩子 | 触发时机 |
|------|----------|
| `on_memory_write` | 新记忆写入 |
| `on_memory_update` | 记忆更新 |
| `on_asset_register` | 新资产注册 |
| `on_asset_change` | 资产文件变更（需 watch） |
| `on_env_diff` | 环境快照发现差异 |
| `on_service_status` | 服务状态变化（启停） |

钩子通过配置注册：

```toml
[[hooks]]
event = "on_memory_write"
action = "exec"
command = "/path/to/handler.sh"

[[hooks]]
event = "on_service_status"
action = "webhook"
url = "http://localhost:8080/notify"
```

---

## 7. 图智能与联邦协同工具 (v3.0 扩充)

### 7.1 `body_links_audit`
全局依赖断链与幽灵引用审计工具。检测目标文件是否存在、目标服务端口是否在线。

- **输入**:
  ```json
  {
    "fix_dangling": false
  }
  ```
- **输出**:
  ```json
  {
    "health_score": 92,
    "total_links": 48,
    "dangling_count": 2,
    "issues": [
      {
        "source": "<workspace>/cron/old_backup.sh",
        "target": "<workspace>/shared_proj/obsolete_util.py",
        "issue_type": "MISSING_FILE",
        "detail": "目标文件在磁盘上不存在",
        "line_number": 15
      }
    ]
  }
  ```

### 7.2 `body_codegraph_bridge`
跨层联动 CodeGraph 微观代码图。在目标工程内钻取函数/符号级调用拓扑。

- **输入**:
  ```json
  {
    "path": "<workspace>/src/my_service",
    "symbol": "fetch_data"
  }
  ```
- **输出**:
  ```json
  {
    "has_codegraph": true,
    "codegraph_db": "<workspace>/src/my_service/.codegraph/codegraph.db",
    "symbol": "fetch_data",
    "callers": [
      {
        "caller_name": "process_pipeline",
        "qualified_name": "my_service::pipeline::process_pipeline",
        "file_path": "src/pipeline.rs",
        "line": 88,
        "kind": "calls"
      }
    ]
  }
  ```

---

### 7.3 Web UI 2.0 (`8765`) & Phase 58~63 增量契约

1. **`body_state` 新增三态运行模式与 Shadow A/B Action**：
   - `runtime_status`：查看当前 `mode`（`bypass` / `shadow_ab` / `body_only`）、`AGENT_BODY_MODE` 覆盖状态、`mcp_profile`（`core`/`dev`/`ops`/`full`）与 `shadow_primary`；
   - `runtime_mode`：运行时切换 `mode` / `mcp_profile` / `shadow_primary`；
   - `ab_compare`：同机执行 Live 扫描 vs Body FTS 索引对照，记录漏召回/陈旧条目与 `H1~H5` 自动自愈计数（持久化 `audit_events` `category="ab_shadow"`）；
   - `ab_report`：按时间窗聚合 `H1~H5` 自愈率与帮倒忙率。
2. **Web REST 新增/对齐端点（默认监听 `127.0.0.1:8765`）**：
   - `GET /api/v1/body/runtime-mode` / `POST /api/v1/body/runtime-mode`
   - `POST /api/v1/body/ab-compare` / `GET /api/v1/body/ab-report?window=7d`
   - `GET /api/v1/assets/search?q=...&asset_type=...&modality=...&kv_filter=...&graph_hops=...&fuzzy=...&include_links=...`
   - `POST /api/v1/assets/scan`（支持 `enrich_with_ollama`/`mine_knowledge`/`extract_knowhow`/`backfill_multimodal`）

---

### 7.4 Phase 80 原生 PreToolUse Token 守卫契约 (`body_hook_pre` / `hooks bridge`)

1. **`PreHookResult` 扩展 `overwrite` 字段**（保持 MCP 工具数零额外膨胀）：
   - 当 `read_file` / `view_file` 未指定切片且命中文末噪音目录（`node_modules`、`__pycache__`、`dist`、`build`、Rust `target`、锁文件、`*.min.*`）或单行压缩超长文本（`>16KB` 且前 `8KB` 换行 `<5`）时，返回 `allowed: false`（`concurrency_mode: "TOKEN_GUARD"`），并放行显式 `StartLine/EndLine`（`<=200` 行）逃生口；
   - 当普通文本文件超出 `token_guard_max_full_read_bytes`（`36864`）或 `token_guard_max_full_read_lines`（`600`）时，返回 `allowed: true` + `overwrite: {"StartLine": 1, "EndLine": 250}`；
   - 当独立 `rg` / 递归 `grep` / 独立 `find` 未配置目录排除或输出上限时，返回 `overwrite: {"CommandLine": "..."}` 注入 `.ripgreprc` / `--exclude-dir=...` 与 `awk` 180 行截断；
   - 所有阻断与改写均写入 `audit_events`（`category = "hook_pre_token_guard"`）。
2. **`hooks bridge pre_tool` 与 `body_hook_generate(client="agy")`**：
   - `agent-body hooks bridge pre_tool` 在 `res.allowed && !res.has_warnings && res.overwrite.is_some()` 时向 Antigravity stdout 输出 `{"decision":"allow","overwrite": ...}`；
   - `body_hook_generate(client="agy")` 同步产出 `.gemini/config/hooks.json`（含 `"agent-body"` 与 `"token-optimizer"`）、`.gemini/config/hooks/body_bridge.py`、`.gemini/config/hooks/token_optimizer.py` 与 `.ripgreprc`。

---

### 7.5 全部 47 个原生 MCP 工具完整索引（`v1.5.1` 对齐）

以下列出当前 `src/api/mcp_schemas.rs`、`src/api/mcp_schemas_ops.rs` 与 `src/api/mcp_schemas_domains.rs` 注册的全部 **47 个原生 MCP 工具**（43 个历史工具 + RFC 28 拆分的 `body_handoff` / `body_governance` / `body_fact_write` / `body_ops_state` 4 个领域工具；完整参数 Schema 见 [04-mcp-integration.md](../manual/04-mcp-integration.md)）：

| 分组 | 工具名 | 核心职责 |
|------|--------|----------|
| 上下文与规范 | `body_brief`, `body_placement_suggest`, `body_placement_rules`, `body_placement_learn`, `body_skill_route` | 会话摘要、目录规范建议/规则/学习、技能路由 |
| 资产与环境 | `body_asset_search`, `body_asset_register`, `body_asset_scan`, `body_env_processes`, `body_env_show`, `body_env_gc`, `body_port_check`, `body_changes_since`, `body_service_contact` | 资产检索/注册/扫描、进程/环境/端口/变更感知、环境 GC、服务联系卡片 |
| 记忆与事实 | `body_memory_add`, `body_memory_search`, `body_memory_audit`, `body_fact_query` | 记忆写入/修订、混合检索、审计/退场/Fast-Weight/Sleep Compaction、结构化事实查询 |
| 图谱与关联 | `body_links_query`, `body_links_visualize`, `body_links_impact`, `body_links_audit`, `body_links_repair`, `body_codegraph_bridge` | 依赖图查询/可视化/爆炸半径/审计/修复、CodeGraph 联邦桥接 |
| 钩子与分析 | `body_hook_pre`, `body_hook_post`, `body_hook_generate`, `body_analytics_heatmap`, `body_analytics_trend`, `body_analytics_export`, `body_audit_query`, `body_feedback` | Pre/Post/Generate 钩子、热点/趋势/导出分析、审计查询、用户反馈 |
| 协作锁与网格 | `body_lock_acquire`, `body_lock_release`, `body_lock_list`, `body_lock_wait`, `body_lock_deadlock_check`, `body_mesh_query` | 协作锁申请/释放/列表/等待队列/死锁检测、跨节点 Mesh 查询 |
| 状态、目录与治理 | `body_state`, `body_session_close`, `body_mcp_catalog`, `body_demo_scenario`, `body_benchmark` | 运行态/指标/胶囊/预算统一入口、会话结算、MCP 目录、演练、基准评测 |

*下一步: 07-data-model.md — 核心数据模型*
