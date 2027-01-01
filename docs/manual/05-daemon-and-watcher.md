# 05 — 守护进程与 inotify 实时监听（Daemon & Watcher）

> **章节目标**: 掌握Agent 本体常驻守护进程工作机制，理解 Linux inotify 异步文件监听、300ms 智能防抖流水线，以及如何配置 systemd 实现无人值守开机自启。

---

## 1. 守护进程主循环架构

Agent 本体支持常驻后台运行（`agent-body daemon`）。守护进程采用 Tokio 异步运行时，驱动三大核心协同任务（实时监听、双频巡检与可选 Web/SSE）：

```mermaid
flowchart LR
    Daemon["Agent Body Daemon 主循环"] --> Pre["启动门禁: PreflightChecker 运行预检"]
    Daemon --> TaskA["任务 A: inotify 实时监听器<br/>(notify crate / 300ms 智能防抖)"]
    Daemon --> TaskB["任务 B: 双频后台巡检<br/>(60s 进程轮询 + 1800s 深度巡检)"]
    Daemon --> WebSSE["任务 C: 内嵌 Web 大屏 + SSE 事件流<br/>(当 web.enabled = true)"]

    TaskA --> Sync["变更同步流水线<br/>(watcher/handler.rs)"]
    Sync --> DB1["NoiseFilter 去噪 + L1 元数据 + FTS5"]
    Sync --> DB2["deep 资产自动刷新 links 依赖边"]
    Sync --> DB3["记录 changes 表并推送 EventBus"]

    TaskB --> Sched1["/proc 动态进程与属性图刷新"]
    TaskB --> Sched2["过期协作锁 GC + MCP/SKILL 刷新"]
    TaskB --> Sched3["Ollama 异步批处理精炼 L2 元数据"]
```

---

## 2. inotify 文件监听与 300ms 智能防抖

### 2.1 为什么需要防抖？
当 Agent 或编辑器保存一个文件时，操作系统底层通常会密集连续触发多个底层事件（如：创建临时文件 -> 写入字节 -> 重命名替换原文件 -> 修改属性 -> 关闭句柄）。若对每个事件均触发一次数据库写入，将造成严重的 SQLite 锁竞争与 CPU 浪涌。

### 2.2 防抖策略
Agent 本体在 `src/watcher/mod.rs` 中实现了 **300 毫秒批处理防抖队列**：
1. 捕获到文件创建/修改/删除事件后，暂存入内存通道；
2. 聚合 300ms 窗口内的同路径变动；
3. 将最终稳定态分发给 `src/watcher/handler.rs`：
   - **新增/修改文件**：先经 `PolicyMatcher`（黑名单目录仅记目录本身，子文件直接跳过）与 `NoiseFilter` 去噪；再通过 `HeuristicMetadataExtractor` 生成 L1 语义元数据、更新 `assets` 与 FTS5；若内容哈希/尺寸变化，执行写穿失效（将旧向量重置为 `'[]'` 并标 `embedding_status="stale"`、旧 L2 标注标为 `"needs_re_enrich"`）；若属于 `deep` 白名单目录，同步触发 `LinksEngine::refresh_links_for_asset` 幂等刷新依赖边，并记录 `changes` 与推送 `EventBus`；
   - **删除文件**：将 `assets` 对应记录置为 `missing`（`search_assets_fts` 三后端强制仅召回 `status = 'active'` 零僵尸返回），级联清理 `fact_nodes`、`links` 入出边（`delete_auto_links_for_source` & `delete_links_for_target`）与同路径关联 `auto_sync` 记忆，记录 `file_deleted` 并推送 `EventBus`。
4. **双频后台巡检协同（`src/daemon/mod.rs` & `src/daemon/scheduler.rs`）**：每 **60 秒**轻量轮询 `/proc`（macOS 下为 `libproc/lsof`）刷新动态任务进程；每 **1800 秒（30 分钟）**在独立 OS 线程运行 `BackgroundScheduler::run_inspection_cycle`，构建多层属性图（含 `L2` 结构上卷与 `L3` 语义发现）、审计记忆冲突、推进断点扫描任务、回收过期协作锁、刷新 MCP/SKILL 生态目录、运行 `FreshnessReconciler::reconcile` 核对磁盘存在性/剪除幽灵端口节点/检验 `.codegraph` 时效，并按 `annotation.auto_enrich_batch_size` 调用本地 Ollama（`qwen3.5:0.8b`）异步精炼待标注资产的 L2 语义元数据。
5. **与实时屏障的协作定位（非 eBPF/内核拦截）**：OS 监听（Linux `inotify` / macOS `FSEvents` / Windows `ReadDirectoryChangesW`）是**用户态三道实时屏障**中的第二道，与同步有界 `PostToolUse` Write-Through（含 Shell 写命令目标路径追踪）及读时 `stat` 新鲜度校验屏障互补——即使 daemon 未启动或文件被外部进程绕过 Hook 修改/删除，也能保持检索结果与 DB 一致。

---

## 3. 手动启动与调试

在终端前台运行守护进程（按 `Ctrl+C` 触发 SIGINT 优雅退出）：

```bash
agent-body daemon
```

**启动输出示例（对齐 `src/daemon/mod.rs`，Linux/macOS/Windows 分别自动选用 `inotify`/`FSEvents`/`ReadDirectoryChangesW` 与 `/proc`/`libproc/lsof`/Windows 进程探针）**:
```text
╔═══════════════════════════════════════════════════════╗
║      Agent Body Daemon 已在后台启动运行       ║
╚═══════════════════════════════════════════════════════╝
数据目录:       "~/.agent-body"
数据库路径:     "~/.agent-body/body.db"
实时监听目录:   ["<workspace>/work", "<workspace>/shared_proj"]
✅ inotify 文件系统实时监听就绪 (300ms 防抖)
✅ 事件驱动 Hook 分发器与编排流水线就绪 (hooks: 0, pipelines: 0)
✅ 动态任务进程定时采集就绪 (每 60 秒轮询 /proc)
✅ 后台自主深度巡查与属性图增量同步就绪 (每 1800 秒自动巡查)
```

---

## 4. systemd 开机自启服务配置

对于生产开发机，推荐将 Agent 本体配置为 systemd 用户服务，禁止以 root 常驻：

### 4.1 创建 service 单元文件
创建 `~/.config/systemd/user/agent-body.service`：

```ini
[Unit]
Description=Agent Body Daemon (User)
Documentation=https://github.com/digoal/agent-body
After=network.target

[Service]
Type=simple
ExecStart=%h/.local/bin/agent-body daemon
WorkingDirectory=%h
Restart=always
RestartSec=5s
Environment="MALLOC_ARENA_MAX=2"
LimitNOFILE=65535
NoNewPrivileges=true
PrivateTmp=true
ProtectSystem=full
ProtectKernelTunables=true
ProtectControlGroups=true

[Install]
WantedBy=default.target
```

> **7×24 低内存部署实践（`v1.7.1`+）**：建议在 systemd / 容器环境变量中显式设置 `MALLOC_ARENA_MAX=2`。守护进程启动时会在 `Tokio` 运行时创建前自动调用 `mallopt(M_ARENA_MAX=2, M_MMAP_THRESHOLD=128KiB, M_TRIM_THRESHOLD=128KiB)`，并将 `Commands::Daemon` 运行时收敛为 `worker_threads(2)` / `max_blocking_threads(4)`；每次 60 秒轻量化进程同步（最小 `ProcessRefreshKind`，不扫描 `/proc/<pid>/{environ,exe,cwd,io,limits}`）后立即触发 `malloc_trim(0)`，每 5 分钟执行一次 `PRAGMA shrink_memory`，30 分钟深度巡检结束后同样收缩页缓存并归还空闲堆页。

### 4.2 启动与开机自启
```bash
# 重新加载用户级 systemd 配置
systemctl --user daemon-reload

# 启动 Agent 本体守护服务
systemctl --user start agent-body

# 检查服务运行状态
systemctl --user status agent-body

# 设置开机自动启动
systemctl --user enable agent-body
```

---

## 5. macOS LaunchAgent 常驻守护与 Web UI 2.0 (Phase 64 · `v1.1.0`)

在 macOS 上可通过用户级 `LaunchAgent` 托管 `agent-body daemon`（同时拉起内嵌 Web UI `http://127.0.0.1:8765`）：

```xml
<!-- ~/Library/LaunchAgents/com.digoal.agent-body.plist -->
<key>Label</key><string>com.digoal.agent-body</string>
<key>ProgramArguments</key>
<array>
  <string>/Users/<your_user>/.local/bin/agent-body</string>
  <string>daemon</string>
</array>
<key>RunAtLoad</key><true/>
<key>KeepAlive</key><true/>
```

```bash
launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/com.digoal.agent-body.plist
launchctl kickstart -k gui/$(id -u)/com.digoal.agent-body
```

---

## 6. 结构化日志 (`AGENT_BODY_LOG_FORMAT=json`) 与 Prometheus `/metrics` 采集 (Phase 74)

- **结构化 JSONL 日志**：默认输出面向终端阅读的文本；在 systemd / LaunchAgent / `docker-compose.yml` 中设置 `AGENT_BODY_LOG_FORMAT=json`（或 `jsonl`）后，`daemon`、`watcher`、`scheduler` 与 `web` 关键日志自动输出带 `timestamp`、`level`、`component`、`trace_id`、`elapsed_us` 的单行 JSONL，可直接接入 Loki / Filebeat / OTel Collector。
- **Prometheus 抓取配置参考 (`prometheus.yml`)**：
  ```yaml
  scrape_configs:
    - job_name: agent-body
      scrape_interval: 15s
      metrics_path: /metrics
      static_configs:
        - targets: ["127.0.0.1:8765"]
  ```
  > 所有 HTTP 响应自动携带 `X-Trace-Id` 与 W3C `traceparent`；若服务端启用 `AGENT_BODY_LOG_FORMAT=json`，可通过请求响应头的 `trace_id` 精确关联服务端耗时与审计流。
