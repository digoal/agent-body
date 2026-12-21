# Agent Body — 官方使用手册 (User Manual)

> **版本**: v1.4.0 (Rust Edition · Phase 64~100 + M0–M4 终局闭环 + RFC 24 脑体神经总线 / MCP Gateway / Opt-In Shell Shim · 旗舰版、微内核 11 `contrib/` 扩展、`M1~M3` PG 事务海马体闭环与全栈可观测)  
> **编写标准**: 遵循项目内置技能 [`skills/agent-body-doc-writer/SKILL.md`](../../skills/agent-body-doc-writer/SKILL.md)  
> **更新时间**: 2026-12-21

---

## 欢迎阅读 Agent 本体（宿主具身底座）官方手册

**Agent Body** 是脑体分离架构下常驻宿主机底层的 **Agent 本体（Agent Embodiment Substrate）**——大语言模型是可随时切换的瞬态大脑，本系统是永驻物理宿主机的数字躯干（宿主机事实感官 × 小脑反射与规约脊柱 × 可插拔海马体与跨大脑连续性接力；外置辅助工具隐喻为本体对外两大功能侧面）。本手册按由浅入深、场景化解耦的原则组织为 **10 大专题章节**。

---

## 手册章节目录

| 章节编号 | 章节标题 | 核心内容提要 | 目标受众 | 编写状态 |
|---|---|---|---|---|
| **[01-getting-started.md](01-getting-started.md)** | **快速上手与编译部署** | 运行环境准备、Cargo 编译、数据与配置文件初始化、首次冒烟验证 | 全体用户 / Agent | ✅ 已完成 |
| **[02-core-concepts.md](02-core-concepts.md)** | **核心架构与设计哲学** | 三位一体架构、白/黑/灰扫盘、微内核分离、可观测闭环及活体治理九大特色第一性原理 | 架构师 / 开发者 | ✅ 已完成 |
| **[03-cli-reference.md](03-cli-reference.md)** | **全量 CLI 命令行实战字典** | 覆盖 34 个顶级命令，含 `shim install/status/uninstall`、`memory demote/conflicts/override`、`fact manual`、`asset segments`、`skill audit/vault-*/artifacts`、`body session`、`feedback anti-entropy` | 终端用户 / 运维 | ✅ 已完成 |
| **[04-mcp-integration.md](04-mcp-integration.md)** | **Agent 接入与 MCP 协议指南** | JSON-RPC 2.0 stdio 协议、4 档 `mcp_profile`（`core`［别名 `minimal`］/`dev`/`ops`/`full`）、`mcp --gateway` 聚合代理（Gateway `minimal` = 10 核心前门 + 上游 `defer_loading`）与 **66 个 `body_state` action** 分类字典 | Agent 开发者 | ✅ 已完成 |
| **[05-daemon-and-watcher.md](05-daemon-and-watcher.md)** | **守护进程与 inotify 实时监听** | 300ms 防抖、写穿失效与删除级联、FreshnessReconciler 对账、双频后台巡检（60s 进程轮询 + 1800s 深度巡检）与 systemd/LaunchAgent 自启 | 系统运维 | ✅ 已完成 |
| **[06-advanced-features.md](06-advanced-features.md)** | **进阶特性指南** | 端口防撞、图谱、Mesh、AOPCC、SKILL 冷库、记忆降级与原子覆盖、多模态切片与手工录入、用户态三道写穿屏障、4D 资产防重、实证环境回收、6D 反熵增 | 进阶开发者 / DBA | ✅ 已完成 |
| **[07-troubleshooting.md](07-troubleshooting.md)** | **故障诊断与常见问题 (FAQ)** | SQLite 锁超时排查、FTS5 虚拟表修复、权限问题与高频报错处置 | 全体用户 | ✅ 已完成 |
| **[08-web-dashboard.md](08-web-dashboard.md)** | **Web UI 2.0 与可视化监控大屏** | 昼夜双主题、10 大顶层视图（14 大功能工作台）、事实手工录入台、记忆冲突覆盖卡片、冷库/4D防重/回收/6D 反熵增面板、离线 PPT 与全量 REST API | 全体用户 / 架构师 | ✅ 已完成 |
| **[09-hooks-integration.md](09-hooks-integration.md)** | **HOOK 驱动集成引擎** | AOPCC 悲观-乐观自适应门禁、碰壁 `<2ms` 自愈、EventBus、AutoSync 与 Pipeline 编排 | Agent 开发者 | ✅ 已完成 |
| **[10-benchmark-and-roi.md](10-benchmark-and-roi.md)** | **实证 Benchmark 与效能存证账本** | Benchmark v4.1：W1~W22 + M1~M6 + DQ1~DQ12 + COMP-C1~C4 + PR-01~16 溯源账本与 SHA-256 导出 | 全体用户 / 架构师 | ✅ 已完成 |

---

## 推荐阅读路径

- **如果你是初次使用的开发者 / Agent**：
  请直接从 [01-getting-started.md](01-getting-started.md) 开始，花费 3 分钟完成编译并在终端跑通 `agent-body brief`；
- **如果你想给 Claude Code / Codex / Cursor / Antigravity 省 Token、加安全护栏并聚合多 MCP Server**：
  请重点阅读 [04-mcp-integration.md](04-mcp-integration.md)（含 `mcp --gateway`）、[06-advanced-features.md](06-advanced-features.md)（SKILL 冷库与记忆治理）与 [09-hooks-integration.md](09-hooks-integration.md)；
- **如果你正在生产部署政务云探针、DBA 哨兵或接入 Prometheus/Loki 监控体系**：
  请结合 [05-daemon-and-watcher.md](05-daemon-and-watcher.md)、[07-troubleshooting.md](07-troubleshooting.md) 与 [08-web-dashboard.md](08-web-dashboard.md) 完成 `/metrics`、W3C `traceparent` 与 `agent-body-probe metrics/diagnose` 配置。
