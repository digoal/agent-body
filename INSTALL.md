# Agent Body — 生产安装与可移植部署指南 (INSTALL.md)

> **适用版本**: v1.7.2（最新稳定版）  
> **更新时间**: 2027-01-02  
> **文档目标**: 本文档全面说明 Agent Body 在不同操作系统与容器环境下的**编译依赖**、**运行时依赖**、**可选增强服务**与**一键部署流程**，防止因环境差异导致部署或运行失败。

---

## 一、系统与运行依赖全景矩阵

Agent 本体采用 Rust 开发，核心设计理念是**“除旗舰版系统 C++ 运行库（`libstdc++.so.6`）外零外部强依赖、单二进制开箱即用、渐进式功能增强”**。

| 组件 / 依赖项 | 依赖类型 | 最低版本要求 | 核心用途 | 缺失后果与降级表现 |
|:---|:---:|:---:|:---|:---|
| **操作系统内核 / 监听** | **REQUIRED** | >= 4.18 (Linux) | Linux 原生使用 `inotify` + `/proc`；macOS 自动切换 `FSEvents` + `libproc/lsof`（支持 LaunchAgent）；Windows 仅支持跨平台探针层（暂无官方预编译安装包） | 受限容器无 `/proc` 时进程与端口探针自动降级 |
| **Linux procfs** | **REQUIRED** | — | `/proc/net/tcp` 端口占用、`/proc/[pid]/` 动态进程识别 | 无法进行端口防撞预警与动态任务识别 |
| **C++ 运行时库** | **仅旗舰版必选** | GCC >= 9 (libstdc++.so.6) | 旗舰版 DuckDB 列存引擎动态调用（**精简发行版 `agent-body-probe` / `agent-body-dba` / `agent-body-kernel-minimal` 零 DuckDB、零 C++ 运行时依赖**） | 旗舰版极简 Alpine 容器若无 `libstdc++6` 将报找不到动态库；精简发行版可直接运行 |
| **Rust 工具链** | *编译期* | >= 1.89.0 | 从源码编译 Rust 二进制 | 若使用预编译发布二进制包，则**无需安装** |
| **C/C++ 编译器** | *编译期* | gcc / g++ >= 9 或 clang | 编译 `rusqlite` 与 `duckdb` 内置 C/C++ 引擎 | 源码编译失败 |
| **CMake & Make** | *编译期* | CMake >= 3.15, GNU Make | DuckDB Bundled 静态构建支持 | 源码编译构建阶段报错退出 |
| **Agent Body 软件包版本** | **INFO** | — | 以 `agent-body --version` 实测为准（`v1.7.2` 内置 Brain-Body Bus、MCP Gateway 聚合代理［上游与 Pinning 配置于 `config.toml` 的 `[gateway]` / `[[gateway.upstreams]]`］、4 档 `mcp_profile`［`core`（别名 `minimal`）/`dev` 21/`ops` 23/`full` 47］、RFC 28 四领域 MCP 工具拆分、opt-in Shell Shim、M0–M4 终局护栏/控制面、记忆谱系钻取与质量治理、`AGENT_BODY_CONFIG` / `AGENT_BODY_HOME` 数据目录回退、可逆 `uninstall` 与 `memory digest`） | 仅信息提示 |
| **多模态外部探针 (`poppler`/`ffmpeg`)** | OPTIONAL | `pdfinfo`, `pdftotext`, `ffprobe` | PDF 页数/正文深层提取与音视频精确流探测（`<= 500ms` 有界超时） | **自动降级**为纯 Rust L1A 内置头/Thrift Footer 解析，0 阻断 |
| **Ollama 向量服务** | OPTIONAL | >= 0.1.20 (`nomic-embed-text` / `bge-m3`) | 长期记忆双路向量混合检索 (RRF) | **自动降级**为内置 SQLite FTS5 纯全文检索（或 `[embedding].fallback_fts_only=false` 显式报错） |
| **Ollama 元数据标注模型** | OPTIONAL | >= 0.1.20 (`qwen3.5:0.8b`) | 资产 L2 本地异步脱敏语义标注精炼 | **自动降级**为纯 L1 Rust 确定性语法提取，零云端 Token |
| **PostgreSQL** | OPTIONAL | >= 14 (`18` 实测推荐，`pgvector`/`btree_gist` 可选) | 跨机多 Agent 高并发共享存储后端，以及 Phase 76~78 `[memory].provider = "pg_tx"` 双时态事务海马体；向量余弦默认应用层计算，无须强装扩展 | 默认采用内置嵌入式 SQLite；`pg_tx` 在 PG 不可达时自动透明降级 SQLite（`fallback_to_sqlite = true`） |
| **旁路 Model Runtime (M3 可选)** | OPTIONAL | HTTP JSON-RPC 2.0 | `[memory].fast_weight_enabled = true` 时对接外部 In-Place TTT / Atlas / SCoL 快权重与定向遗忘服务 | 默认关闭 (`fast_weight_enabled = false`)；故障或门禁不通过时 100% 回退纯方案 A 非参数检索 |
| **Systemd** | OPTIONAL | >= 245 | 系统自动化拓扑扫描、常驻后台守护服务托管 | 容器或 OpenRC 环境下跳过拓扑，可使用 Docker/nohup 运行 |
| **CodeGraph CLI** | OPTIONAL | >= 0.1.0 | 宏微双层联邦微观代码函数符号穿透 | **自动降级**为文件与目录级宏观拓扑分析 |

---

## 二、多 Linux 发行版环境准备命令

### 1. Debian / Ubuntu 系统 (推荐)
```bash
# 1. 基础编译与运行时依赖安装
sudo apt-get update && sudo apt-get install -y \
    build-essential \
    gcc \
    g++ \
    cmake \
    make \
    pkg-config \
    libstdc++6 \
    curl \
    git

# 2. 安装 Rust 工具链 (若已有 rustc 则跳过)
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
source "$HOME/.cargo/env"
```

### 2. RHEL / CentOS Stream / Rocky Linux / Fedora
```bash
# 1. 基础编译与运行时依赖安装
sudo dnf groupinstall -y "Development Tools"
sudo dnf install -y gcc gcc-c++ cmake make libstdc++ curl git

# 2. 安装 Rust 工具链
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
source "$HOME/.cargo/env"
```

### 3. Alpine Linux (轻量容器环境注意)
> ⚠️ **关键注意**: Alpine 默认采用 musl libc，而官方预编译 Release 二进制基于 glibc 动态链接，必须显式安装 `libstdc++` 和 `gcompat`，且确保 `/proc` 已挂载。
```bash
apk update && apk add --no-cache \
    build-base \
    gcc \
    g++ \
    cmake \
    make \
    libstdc++ \
    gcompat \
    curl \
    git \
    bash
```

### 4. macOS (Apple Silicon ARM64 & Intel x86_64)
```bash
# 1. 安装 Xcode Command Line Tools 与 CMake
xcode-select --install
brew install cmake

# 2. 安装 Rust 工具链 (若已有 rustc 则跳过)
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
source "$HOME/.cargo/env"
```
> ⚠️ **macOS 编译器提示**: Apple Clang 17+ 已自动搜索内置 `c++/v1`，**不要**手动设置 `CPLUS_INCLUDE_PATH=<SDK>/usr/include/c++/v1`（否则会造成双 `c++/v1` 遮蔽 `#include_next <stdint.h>`，触发 `libduckdb-sys` 编译报 `unknown type name 'int32_t'`）；反之，若在旧版 CommandLineTools 下直接调用 `cargo` 编译 `libduckdb-sys` 报 `'type_traits' file not found`，可优先改用 `make build` / `make test`，或临时指定 `CPLUS_INCLUDE_PATH="$(xcrun --show-sdk-path)/usr/include/c++/v1"`。使用 `make build` / `make restart` 时 Makefile 已按本机 Clang 版本自动适配。

---

## 三、一键安装与编译部署

### 方案 0：预编译签名二进制一键安装（最快 `< 1` 分钟，无需 Rust 工具链）

支持 Linux / macOS 的 `x86_64` 与 `arm64`，自动下载 GitHub Release 压缩包（最新源码基线为 **`v1.7.2`**；若 GitHub Release 尚未同步该 tag，如需体验最新修复请改用方案 A/B 从 `main` 源码构建）并强制校验 `.sha256`。脚本默认会在安装完成后隐式执行 `agent-body init --profile core` 并创建 `~/.agent-body/`（仅装二进制可追加 `-s -- --no-init`）。Linux 旗舰版运行时需系统已安装 `libstdc++6` [Debian/Ubuntu] / `libstdc++` [RHEL/Fedora] / `libstdc++` + `gcompat` [Alpine]：

```bash
curl -fsSL https://raw.githubusercontent.com/digoal/agent-body/main/scripts/install.sh | sh
export PATH="$HOME/.local/bin:$PATH"   # 若提示 agent-body: command not found，请先执行并写入 ~/.bashrc / ~/.zshrc
# 国内下载较慢时，可将 AGENT_BODY_MIRROR 传给管道右侧的 sh（或传 --mirror <prefix>）仅加速 tarball；.sha256 仍直连 GitHub 校验：
# curl -fsSL https://raw.githubusercontent.com/digoal/agent-body/main/scripts/install.sh | AGENT_BODY_MIRROR=https://gh-proxy.com/ sh
# 如需指定版本、目标客户端（claude/cursor/codex/agy/hermes）、仅装二进制或先干跑预览：
curl -fsSL https://raw.githubusercontent.com/digoal/agent-body/main/scripts/install.sh | sh -s -- --profile core --client claude
curl -fsSL https://raw.githubusercontent.com/digoal/agent-body/main/scripts/install.sh | sh -s -- --no-init
curl -fsSL https://raw.githubusercontent.com/digoal/agent-body/main/scripts/install.sh | sh -s -- --dry-run
# 如需可逆卸载并清理托管 Hook 与状态目录：
agent-body uninstall --out-dir . --purge-data
```

#### 可选：验证 Cosign 签名与 SLSA 构建溯源
> 说明：`.sha256` 仅校验下载完整性，不防同源篡改；如对供应链安全有强校验需求，可使用 Cosign Keyless OIDC 或 GitHub Attestation 对下载的 Release 压缩包验签：
```bash
VERSION="v1.7.2"   # 替换为 GitHub Releases 已发布的版本标签
ASSET="agent-body-linux-x86_64.tar.gz"
BASE="https://github.com/digoal/agent-body/releases/download/${VERSION}"
curl -fsSLO "${BASE}/${ASSET}" -fsSLO "${BASE}/${ASSET}.sig" -fsSLO "${BASE}/${ASSET}.pem"

# 方式 1：Cosign Keyless 验签
cosign verify-blob "${ASSET}" \
  --signature "${ASSET}.sig" \
  --certificate "${ASSET}.pem" \
  --certificate-identity "https://github.com/digoal/agent-body/.github/workflows/release.yml@refs/tags/${VERSION}" \
  --certificate-oidc-issuer "https://token.actions.githubusercontent.com"

# 方式 2：GitHub SLSA 构建溯源校验
gh attestation verify "${ASSET}" --repo digoal/agent-body
```

### 方案 A：从源码直接编译安装 (推荐用于开发与最新特性)

```bash
# 1. 克隆代码仓库
git clone https://github.com/digoal/agent-body.git
cd agent-body

# 2. 执行全量编译 (生成工业级优化 release 二进制)
export PATH="$HOME/.cargo/bin:$PATH"
cargo build --locked --release

# 3. 安装到当前用户目录（无需 root）
mkdir -p "$HOME/.local/bin"
install -m 755 target/release/agent-body "$HOME/.local/bin/agent-body"
export PATH="$HOME/.local/bin:$PATH"

# 4. 执行一键运行环境依赖预检 (Preflight)
agent-body preflight
```

### 方案 B：使用 Makefile 自动化构建
```bash
make build       # 编译 release
make test        # 运行工作区全量测试 (推荐 RUST_TEST_THREADS=1)
make install     # 安装到 ~/.local/bin（无需 root）
export PATH="$HOME/.local/bin:$PATH"
make preflight   # 预检依赖
```

### 方案 C：按需编译零 C++ 依赖精简发行版（Maintenance-Only 冻结参考发行版）
无需 CMake 与 `libstdc++6` / DuckDB 运行时，单二进制仅 `3.9~6.7 MB`（各精简发行版目前为 **Maintenance-Only 冻结参考构建**，独立于根 workspace，需传 `--manifest-path`；日常使用推荐旗舰版 `agent-body`）：
```bash
cargo build --locked --release --manifest-path distributions/kernel-minimal/Cargo.toml
cargo build --locked --release --manifest-path distributions/aiops-probe/Cargo.toml
cargo build --locked --release --manifest-path distributions/dba-sentinel/Cargo.toml
./distributions/kernel-minimal/target/release/agent-body-kernel-minimal self-check
./distributions/aiops-probe/target/release/agent-body-probe self-check
./distributions/aiops-probe/target/release/agent-body-probe metrics | head -n 20
./distributions/aiops-probe/target/release/agent-body-probe diagnose
./distributions/dba-sentinel/target/release/agent-body-dba self-check
```

### 方案 D：Docker 容器镜像（旗舰版 & `--target probe` 零 C++ 镜像）
```bash
# 旗舰版容器（含 DuckDB 与 Web UI）
docker build -t agent-body:latest .
# 极简政务云探针镜像（零 libstdc++6）
docker build --target probe -t agent-body-probe:latest .
# 开启结构化 JSONL 日志与 /metrics 验证
AGENT_BODY_LOG_FORMAT=json docker compose up -d
curl -sS -i http://127.0.0.1:8765/metrics | head -n 25
```

---

## 四、运行依赖一键预检 (Preflight Check)

Agent 本体内置了环境诊断引擎，在上线前可通过以下命令全面验证环境状态：

```bash
agent-body preflight
```

**预期输出示例**：
```
╔══════════════════════════════════════════════════════════════════════════════════════════╗
║                   Agent Body — 运行环境与依赖预检报告 (Preflight)                ║
╚══════════════════════════════════════════════════════════════════════════════════════════╝
系统架构: linux-unix (x86_64)  |  检查时间: 2026-11-19T16:16:25.242977676+08:00
--------------------------------------------------------------------------------------------
状态     类型           检查项                      详情 / 修复指引
--------------------------------------------------------------------------------------------
✅ PASS   REQUIRED     Linux /proc 进程与网络接口      /proc/net/tcp 及进程空间可正常读取
✅ PASS   REQUIRED     inotify 实时文件系统监听         内核 inotify 事件机制就绪
✅ PASS   REQUIRED     数据存储目录写入权限               数据目录 "/home/dev/.agent-body" 可读写
✅ PASS   REQUIRED     SQLite3 + FTS5 存储引擎      嵌入式 SQLite 及 FTS5 全文检索模块运行正常
✅ PASS   OPTIONAL     DuckDB 列存分析引擎            嵌入式 DuckDB 内存引擎就绪
✅ PASS   OPTIONAL     Systemd 守护环境             系统由 Systemd 纳管，支持自动化拓扑采集与 service 后台运行
✅ PASS   OPTIONAL     CodeGraph 宏微联邦引擎         已安装 codegraph CLI: /home/dev/.nvm/versions/node/v24.20.0/bin/codegraph
✅ PASS   OPTIONAL     宿主机 SKILL 生态目录           已发现 2 个 SKILL 根目录: /home/dev/workspace/skills, /home/dev/.gemini/antigravity-cli/skills
✅ PASS   OPTIONAL     Ollama 向量服务与模型           服务正常且已拉取嵌入模型 `nomic-embed-text`
✅ PASS   OPTIONAL     Ollama 元数据标注模型           服务正常且已拉取小模型 `qwen3.5:0.8b` (L2 自动语义标注就绪)
✅ PASS   INFO         系统内核 inotify watch 限制    max_user_watches = 123055 (建议大项目 >= 65536)
✅ PASS   INFO         Agent Body 软件包版本      v1.7.2 (example, x86_64/arm64, release profile)
--------------------------------------------------------------------------------------------
🚀 结论: 所有 REQUIRED 基础环境依赖全部满足，Agent 本体可稳定上线运行。
```

> **自动化集成提示**: CI/CD 或 Agent 脚本可执行 `agent-body preflight --json`，退出码为 `0` 代表满足，非 `0` 代表缺少关键基础依赖。

---

## 五、Systemd 常驻守护进程配置

在生产 Linux 宿主机上，推荐将Agent 本体配置为 Systemd 托管的开机自启常驻服务。

### 1. 创建用户级 Unit 配置文件
Agent Body 以普通用户运行，禁止使用 root 守护服务。先执行 `make install` 安装到 `~/.local/bin`，再以普通用户执行 `make restart`，或在 `~/.config/systemd/user/agent-body.service` 写入：

```ini
[Unit]
Description=Agent Body Daemon (User)
After=network.target

[Service]
Type=simple
ExecStart=%h/.local/bin/agent-body daemon
WorkingDirectory=%h
Restart=always
RestartSec=5s
LimitNOFILE=65535
NoNewPrivileges=true
PrivateTmp=true
ProtectSystem=full
ProtectKernelTunables=true
ProtectControlGroups=true

[Install]
WantedBy=default.target
```

### 2. 启用与管理命令
```bash
systemctl --user daemon-reload
systemctl --user enable agent-body.service
systemctl --user start agent-body.service

# 查看服务状态
systemctl --user status agent-body.service

# 查看实时日志
journalctl --user -u agent-body.service -f
```

### 3. macOS 常驻 LaunchAgent 托管 (macOS 原生平台)
在 macOS 宿主机可通过 `~/Library/LaunchAgents/com.digoal.agent-body.plist` 托管常驻 `daemon` 与内置 Web UI (`http://127.0.0.1:8765`)：

```bash
mkdir -p ~/.agent-body/logs && chmod 700 ~/.agent-body/logs
plutil -lint ~/Library/LaunchAgents/com.digoal.agent-body.plist
launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/com.digoal.agent-body.plist

# 日常查看状态 / 重启 / 卸载
launchctl print gui/$(id -u)/com.digoal.agent-body
launchctl kickstart -k gui/$(id -u)/com.digoal.agent-body
launchctl bootout gui/$(id -u)/com.digoal.agent-body
```

---

## 六、Docker 容器化部署

若在容器隔离环境中使用Agent 本体，请务必保证 **`/proc`** 具有透传访问权限。

### 1. 标准 Docker 启动命令
```bash
docker run -d \
  --name agent-body \
  --restart unless-stopped \
  --pid host \
  -v /proc:/proc:ro \
  -v $HOME/.agent-body:/home/agent-body/.agent-body \
  -v $HOME/workspace:/workspace \
  agent-body:latest daemon
```

> 💡 **参数关键点**:
> - `--pid host`: 允许Agent 本体感知宿主机所有非系统活跃进程；
> - `-v /proc:/proc:ro`: 赋予 `/proc/net/tcp` 监听端口采集权限；
> - `-v $HOME/.agent-body:/home/agent-body/.agent-body`: 持久化元数据库；容器内以非 root 用户 `agent-body` 运行。

### 2. 使用 Docker Compose 一键启动 (含可选 Ollama)
直接运行 `docker compose up -d` 即可。详见仓库附带的 [docker-compose.yml](docker-compose.yml)。

---

## 七、可选增强依赖配置指南

### 1. 配置 Ollama 向量混合检索 (RRF) 与资产 L2 自动标注
1. 安装 Ollama：
   ```bash
   curl -fsSL https://ollama.com/install.sh | sh
   ```
2. 拉取嵌入模型与轻量元数据标注模型（`qwen3.5:0.8b` 为可选增强，缺失时自动降级为纯 L1 确定性语法提取）：
   ```bash
   ollama pull nomic-embed-text
   ollama pull qwen3.5:0.8b
   ```
3. 在 `~/.agent-body/config.toml` 中配置：
   ```toml
   [embedding]
   ollama_url = "http://localhost:11434"
   model = "nomic-embed-text"
   dimensions = 768
   fallback_fts_only = true

   [annotation]
   enabled = true
   ollama_url = "http://localhost:11434"
   model = "qwen3.5:0.8b"
   timeout_ms = 15000
   max_snippet_chars = 1200
   auto_enrich_batch_size = 10
   ```

### 2. 配置 PostgreSQL 高并发共享后端
1. 在 PostgreSQL 中创建数据库（`vector` 扩展可选，向量检索可在应用层原生完成）：
   ```sql
   CREATE DATABASE agent_body;
   ```
2. 执行跨引擎全量 20 实体幂等热迁移：
   ```bash
   agent-body storage migrate --to postgres --to-url "host=127.0.0.1 dbname=agent_body user=postgres password=secret"
   ```

### 3. 配置原生 Token 守卫与 MCP 减税（Phase 80）
1. **一键生成 Antigravity Hook 与全局 `.ripgreprc`**：
   ```bash
   agent-body hooks generate --client agy --out-dir ~
   # 将同步写入 ~/.gemini/config/hooks.json（经 Rust 单二进制 `agent-body hooks bridge` 统一驱动）与 ~/.ripgreprc
   ```
2. **导出 `RIPGREP_CONFIG_PATH` 与按需开启 MCP 减税档位**：
   - 在 `~/.bashrc` / `~/.profile` 持久化 `export RIPGREP_CONFIG_PATH="$HOME/.ripgreprc"`；
   - 默认 `mcp_profile = "core"`（别名 `"minimal"`，10 个核心工具 / `4,024 B` 含 `annotations`［无 `annotations` `3,589 B`］，已内置 `include_receipt` 与 `body_memory_add` 的 `supersedes_id`/`expected_version`，可直接通过 `agent-body init --profile core` 一键冷启动初始化）；如需聚合外部 MCP Server，可在 `config.toml` 配置 `[gateway]` / `[[gateway.upstreams]]` 并运行 `agent-body mcp --gateway --gateway-profile minimal|full`；记忆退役/历史追溯可在任意档位使用 CLI `agent-body memory audit --retire-id <ID>` / `--history-id <ID>`，或在需要 MCP `body_memory_audit` 等全量能力时显式设 `"full"`（47 个工具 / `71,028 B`，全档位矩阵见 `docs/manual/04-mcp-integration.md`）；
   - 如需临时旁路 Token 守卫，可设置环境变量 `AGENT_BODY_TOKEN_GUARD=0` 或 `AGY_TOKEN_OPTIMIZER=0`。

---

## 八、常见故障与排障速查表 (FAQ)

| 现象 / 报错信息 | 根因分析 | 解决办法 |
|:---|:---|:---|
| `cmake: command not found` | 编译期缺少 CMake 工具链 | 执行 `apt-get install -y cmake`、`dnf install cmake` 或 `brew install cmake` |
| `unknown type name 'int32_t'` (`libduckdb-sys` macOS 编译失败) | 宿主 shell 导出了 `CPLUS_INCLUDE_PATH` 指向 SDK `c++/v1`，与 Apple Clang 内置头文件路径冲突 | 执行 `unset CPLUS_INCLUDE_PATH` 后重试，或直接运行 `make build` / `make restart` |
| `Could not find service ... Error 113` / `Unit agent-body.service not found` | 首次运行尚未注册 LaunchAgent 或 systemd 服务单元 | 直接运行 `make restart` 自动生成并注册服务，或按第五节手动 `bootstrap` / `systemctl enable` |
| `cannot open regular file ... Text file busy` | 二进制正在被 running 状态的 Systemd 服务占用 | 使用 `install -m 755` 替换旧二进制，或先 `systemctl stop agent-body.service` |
| `/proc/net/tcp 不存在` | 运行在非 Linux 环境或极端受限容器内 | 在 Linux 物理机/虚拟机运行（非 Linux 自动使用跨平台 `sysinfo`/本地探测回退） |
| `max_user_watches 耗尽` | 监控目录下的文件树极大，超出了内核 inotify 上限 | 执行 `sudo sysctl -w fs.inotify.max_user_watches=524288` |
| `Ollama 连接失败警告` | 本地未安装 Ollama 或服务未启动 | 系统默认 `fallback_fts_only=true` 自动安全降级为纯 FTS5；若需严格校验请设 `false` |
| `web.port 不能小于 1024` | 非 root 用户无权监听特权端口或非回环绑定缺少 `auth_token` | 修改 `~/.agent-body/config.toml` 中的 `[web].port` 为 `1024~65535`（默认 `8765`），非 `127.0.0.1` 绑定须配置 `auth_token` |
