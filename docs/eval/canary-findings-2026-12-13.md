# Canary 找茬实证（外部用户视角，2026-12-13）

环境：沙箱 `HOME=/root/new/tmp/canary/home`，仅依据 `CANARY-RECRUITMENT.md` + 手册，按文档用 `install.sh` 装最新 Release（`v1.2.8`，API `releases/latest` 确认无更新版本，SHA-256 通过）。

## Issue 草稿

### 1. 【文档/发布错位】招募文档描述的行为与 `install.sh` 实际装到的 v1.2.8 不符（高）
- 招募文档第一步 `curl … install.sh | sh` 装的是 v1.2.8，但文档大量描述的是 main 才有的行为。
- 实证 A：文档称 Claude Hook 写入 `.claude/settings.local.json`，且“团队共享 `.claude/settings.json` 保持零改动”。实际 `agent-body init --client claude --out-dir .` 生成的是 **`.claude/settings.json`**（含 `onFailure: block` 的 fail-closed Hook 和本机绝对路径 `/…/.local/bin/agent-body`），`git status` 显示为未跟踪文件，极易被提交到团队仓库。
- 实证 B：文档称 `body resume --session-id` 已对称。实际 `agent-body body resume --session-id x` → `error: unexpected argument '--session-id' found`。
- 影响：按文档走的测试者拿不到文档承诺的修复，且 A 会把本机路径与阻断型 Hook 带入团队仓库。
- 建议：发新 Release（含 main 修复）后再招募；或文档逐项标注“仅 main”。

### 2. 【文档】`install.sh` 已隐式执行 init，文档未说明（中）
- 安装输出末尾直接打印“已完成冷启动初始化”，并创建 `~/.agent-body/`（config.toml、body.db），而招募文档称“零宿主机破坏”，且把 init 列为第 2 步。
- 建议：文档注明安装即创建 `~/.agent-body/`；卸载说明一并覆盖。

### 3. 【体验】安装无下载进度，国内直连需 4 分钟以上（中）
- 23MB tarball 直连 GitHub，约 4 分 10 秒；`install.sh` 仅输出 `Downloading …`，无进度条、无耗时预期；镜像仅在文档注释里，默认不触发。
- 建议：`curl` 去掉 `-s` 显示进度；超过阈值提示可设 `AGENT_BODY_MIRROR`。

### 4. 【文档数字】`core` 档 Schema 大小与实际不一致（低）
- 招募文档称净 `inputSchema` 2,704 B / 紧凑 tools 3,520 B；`init` 实际输出 `Schema 3485 B`，口径未说明，读者无法复现核对。
- 工具数 10、名称与文档一致（`tools/list` 已核实）。
- 建议：给出一条可复现的测量命令。

### 5. 【一致性】`resume` 入口易混（低）
- 文档/Changelog 写 `resume --session-id`，顶层 `agent-body resume` 不存在，实际为 `agent-body body resume`。
- 建议：文档中统一写全命令路径。

## 已验证无问题
- `preflight`、`body manifest`、`tools/list`（10 工具）、`memory search --receipt`、`uninstall --dry-run` 清单（含 5 项，且提示 MCP 配置需手工移除）均与文档一致。
- 卸载 dry-run 的 Antigravity 路径写 `~/.gemini/antigravity/mcp_config.json`，招募文档对 AGY CLI 写 `~/.gemini/config/mcp_config.json`，两处口径不同，需注明区分（低）。

## 未能完成
- 本机无 `gh` 与 GitHub 凭据，**未能实际提交 issue**；以上草稿可直接粘贴到 `canary_feedback.yml` 模板。
- 未测：真实 Claude Code 会话内 Hook 触发、daemon/watcher、Web dashboard（需后续轮次）。
