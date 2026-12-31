# ==============================================================================
# Agent Body — 构建、测试与部署 Makefile
# ==============================================================================

SHELL := /bin/bash
UNAME_S := $(shell uname -s)
TARGET := target/release/agent-body
ifeq ($(UNAME_S),Darwin)
  INSTALL_PATH ?= $(HOME)/.local/bin/agent-body
  # 防止宿主 shell 残留 CPLUS_INCLUDE_PATH 导致 Apple Clang 17+ 编译 libduckdb-sys 时 #include_next <stdint.h> 失效
  unexport CPLUS_INCLUDE_PATH
  # 部分 macOS 宿主机存在残留 CommandLineTools stub c++/v1 目录，导致默认 clang++ 找不到 <memory>；
  # 仅在探测失败时自动向 CXXFLAGS 追加当前 SDK 的 -isystem <sdk>/usr/include/c++/v1
  MACOS_CXX_NEEDS_SDK := $(shell printf '%b' '\043include <memory>\n' | env -u CPLUS_INCLUDE_PATH clang++ -x c++ -fsyntax-only - >/dev/null 2>&1 || echo 1)
  ifeq ($(MACOS_CXX_NEEDS_SDK),1)
    MACOS_SDK_PATH := $(shell xcrun --show-sdk-path 2>/dev/null)
    MACOS_SDK_CXX := $(MACOS_SDK_PATH)/usr/include/c++/v1
    ifneq ($(wildcard $(MACOS_SDK_CXX)/memory),)
      ifeq ($(findstring $(MACOS_SDK_CXX),$(CXXFLAGS)),)
        CXXFLAGS := $(strip $(CXXFLAGS) -isystem $(MACOS_SDK_CXX))
      endif
      export CXXFLAGS
    else
      $(warning macOS C++ <memory> header check failed and SDK headers not found ($(MACOS_SDK_CXX)); run xcode-select --install or download a prebuilt binary)
    endif
  endif
else
  ifeq ($(DEPLOY_ENV),sandbox)
    INSTALL_PATH ?= /usr/local/bin/agent-body
  else
    INSTALL_PATH ?= $(HOME)/.local/bin/agent-body
  endif
endif
MIRROR_DIR ?= $(HOME)/new/shared_git/agent-body
# 部署环境：prod（默认，禁止 root 运行守护、用户级 systemd 加固）| sandbox（沙箱/容器/个人开发机：允许 root 编译与运行，系统级 systemd 单元，不加沙箱加固指令）
# 用法：make DEPLOY_ENV=sandbox restart
DEPLOY_ENV ?= prod
# Web 看板监听地址/端口（经 AGENT_BODY_WEB_HOST / AGENT_BODY_WEB_PORT 注入守护进程，优先于 config.toml）：
# sandbox 默认 0.0.0.0；prod 默认留空 = 沿用 config.toml（缺省 127.0.0.1）。非回环监听请务必配置 [web].auth_token
ifeq ($(DEPLOY_ENV),sandbox)
  WEB_HOST ?= 0.0.0.0
else
  WEB_HOST ?=
endif
WEB_PORT ?=
ifeq ($(filter $(DEPLOY_ENV),prod sandbox),)
  $(error DEPLOY_ENV 只能为 prod 或 sandbox，当前为 '$(DEPLOY_ENV)')
endif
DIST ?= .

.PHONY: all build check check-distributions check-extensions test-extensions test test-pg test-seekdb preflight install restart clean docker-build lint-panic lint-hygiene lint-strict arch-check quality-gate sync-mirror codegraph evolution-check citizen-impact citizen-audit verify-decks verify-doc-flags verify-webui verify-release verify-tooling verify-bench

all: build

# 架构防腐边界门禁检查
arch-check:
	@python3 scripts/arch_boundary_check.py --check

# 语法与警告零容忍检查
check:
	export PATH="$$HOME/.cargo/bin:$$PATH" && cargo check --locked --workspace --all-targets

# 生产代码零 Panic 门禁检查（精确剥离 #[cfg(test)] 项后禁止出现 .unwrap( / .expect(）
lint-panic:
	@python3 scripts/code_hygiene.py --lint-panic

# 代码卫生与位置无关性门禁（规约 #13 & #28）
lint-hygiene:
	python3 scripts/code_hygiene.py --check

# 严格零警告编译（仅对本 crate 启用 -D warnings，避免触发 libduckdb-sys 等三方依赖全量重编）
lint-strict:
	@export PATH="$$HOME/.cargo/bin:$$PATH" && cargo rustc --locked --lib -- -D warnings && cargo rustc --locked --bin agent-body -- -D warnings && cargo check --locked --workspace --all-targets && if cargo clippy --version >/dev/null 2>&1; then cargo clippy --locked --workspace --all-targets -- -D warnings; elif [ -n "$$CI" ]; then echo "❌ CI 环境下缺少 clippy，禁止跳过严格 lint 门禁"; exit 1; else echo "⚠️  clippy 未安装，仅通过 cargo rustc --lib/--bin -D warnings 严格编译门禁（本地请安装 rustup component add clippy）"; fi

# 精简发行版离线编译检查（kernel-minimal / aiops-probe / dba-sentinel，已从默认 workspace 解耦）
check-distributions:
	export PATH="$$HOME/.cargo/bin:$$PATH" && \
	cargo check --locked --manifest-path distributions/kernel-minimal/Cargo.toml && \
	cargo check --locked --manifest-path distributions/aiops-probe/Cargo.toml && \
	cargo check --locked --manifest-path distributions/dba-sentinel/Cargo.toml

# 确定性质量门禁一键联检（清单零漂移 + 16类一等公民交叉审计 + 微内核防腐 + 零Panic + 卫生 + 零告警 + 工具契约 + 精简发行版）
quality-gate: evolution-check citizen-audit arch-check lint-panic lint-hygiene lint-strict verify-doc-flags verify-tooling check-distributions
	@echo "✅ 全部质量门禁检查通过"

verify-doc-flags:
	python3 scripts/verify_cli_doc_flags.py

verify-tooling:
	python3 -m unittest discover -s tests/real_tasks -p 'test_*.py' -v

# 校验发布资产包、SBOM、签名文件、冒烟结果与 SHA-256
verify-release:
	python3 scripts/verify_release.py --dist "$(DIST)"

# 编译优化发布版二进制
build:
	export PATH="$$HOME/.cargo/bin:$$PATH" && cargo build --locked --release

# 运行全量单元与集成测试套件
test:
	export PATH="$$HOME/.cargo/bin:$$PATH" && RUST_TEST_THREADS=1 cargo test --locked --workspace

# 运行真实 PostgreSQL 18 环境下的 ext-mem-pg-tx 与全链路多租户隔离回归
test-pg:
	export PATH="$$HOME/.cargo/bin:$$PATH" && \
	AGENT_BODY_REQUIRE_PG=1 RUST_TEST_THREADS=1 cargo test --locked -p ext-mem-pg-tx --test regress -- --nocapture && \
	AGENT_BODY_REQUIRE_PG=1 RUST_TEST_THREADS=1 cargo test --locked --test pg_tx_memory_integration -- --nocapture

# 运行真实 OceanBase SeekDB 环境下的 ext-mem-seekdb 与全链路多租户 + 混合检索回归
test-seekdb:
	export PATH="$$HOME/.cargo/bin:$$PATH" && \
	AGENT_BODY_REQUIRE_SEEKDB=1 RUST_TEST_THREADS=1 cargo test --locked -p ext-mem-seekdb --test regress -- --nocapture && \
	AGENT_BODY_REQUIRE_SEEKDB=1 RUST_TEST_THREADS=1 cargo test --locked --test seekdb_memory_integration -- --nocapture

# 运行宿主环境运行依赖预检
preflight:
	export PATH="$$HOME/.cargo/bin:$$PATH" && cargo run --locked -- preflight

# 真机 Release A/B 基准 SLA 门禁（~4.5s，零写库）
verify-bench: build
	@tmp=$$(mktemp); \
	if ./$(TARGET) bench run --suite full --save false >"$$tmp" 2>&1; then \
	  echo "✅ 真机 Release A/B 基准 SLA 门禁通过 (W1~W22 / M1~M6 / DQ1~DQ12 / COMP-C1~C4)"; \
	  rm -f "$$tmp"; \
	else \
	  cat "$$tmp"; \
	  rm -f "$$tmp"; \
	  exit 1; \
	fi

# 安装到用户 PATH（默认 ~/.local/bin，无需 root；默认触发真机基准 SLA 门禁，可通过 SKIP_BENCH=1 跳过）
install: build
ifneq ($(SKIP_BENCH),1)
	@$(MAKE) verify-bench
endif
	mkdir -p "$$(dirname "$(INSTALL_PATH)")"
	install -m 755 $(TARGET) $(INSTALL_PATH)
	@echo "✅ agent-body 已成功安装至 $(INSTALL_PATH)"
	@if [ -d presentation ]; then \
	  share_deck_dir="$$(dirname "$(INSTALL_PATH)")/../share/agent-body/presentation"; \
	  mkdir -p "$${share_deck_dir}" "$(HOME)/.agent-body/presentation"; \
	  install -m 644 presentation/*.html "$${share_deck_dir}/"; \
	  install -m 644 presentation/*.html "$(HOME)/.agent-body/presentation/"; \
	  echo "✅ 已同步演说 HTML 至 $${share_deck_dir} 与 $(HOME)/.agent-body/presentation"; \
	fi
	@if [ "$(DEPLOY_ENV)" = "sandbox" ] && [ "$(INSTALL_PATH)" != "$(HOME)/.local/bin/agent-body" ] && [ -f "$(HOME)/.local/bin/agent-body" ]; then \
	  install -m 755 $(TARGET) "$(HOME)/.local/bin/agent-body"; \
	  echo "✅ 已同步更新 $(HOME)/.local/bin/agent-body (sandbox 双路径防漂移)"; \
	fi
	@daemon_bin=$$(ps -eo args= 2>/dev/null | awk '/agent-body[[:space:]]+daemon/ {print $$1; exit}'); \
	if [ -n "$$daemon_bin" ] && [ "$$daemon_bin" != "$(INSTALL_PATH)" ]; then \
	  if [ -f "$$daemon_bin" ] && cmp -s "$$daemon_bin" "$(INSTALL_PATH)"; then \
	    if [ "$(filter restart,$(MAKECMDGOALS))" != "restart" ]; then \
	      echo "ℹ️  检测到运行中的 daemon ($$daemon_bin) 与 $(INSTALL_PATH) 二进制内容已一致"; \
	    fi; \
	  else \
	    echo "⚠️  检测到运行中的 daemon 二进制为 $$daemon_bin（与 $(INSTALL_PATH) 版本不一致），WebUI 实测前请同步并重启："; \
	    if command -v systemctl >/dev/null 2>&1 && systemctl is-active --quiet "$(SYSTEMD_SERVICE)" 2>/dev/null; then \
	      echo "   make DEPLOY_ENV=sandbox restart"; \
	    elif command -v systemctl >/dev/null 2>&1 && systemctl --user is-active --quiet "$(SYSTEMD_SERVICE)" 2>/dev/null; then \
	      echo "   make restart"; \
	    else \
	      echo "   install -m 755 $(INSTALL_PATH) \"$$daemon_bin\" && pkill -f 'agent-body daemon' || true"; \
	    fi; \
	  fi; \
	elif [ -n "$$daemon_bin" ] && [ "$(filter restart,$(MAKECMDGOALS))" != "restart" ]; then \
	  echo "ℹ️  检测到运行中的 daemon ($$daemon_bin)，如需在 WebUI 立即生效请执行 make restart 或重启 daemon"; \
	fi

# 重启本地后台守护服务 (macOS LaunchAgent / Linux systemd，首次运行自动生成并注册服务单元)
LAUNCHD_LABEL ?= com.digoal.agent-body
LAUNCHD_PLIST ?= $(HOME)/Library/LaunchAgents/$(LAUNCHD_LABEL).plist
SYSTEMD_SERVICE ?= agent-body.service
restart: install
ifeq ($(UNAME_S),Darwin)
	@UID_NUM=$$(id -u); \
	if ! launchctl print "gui/$${UID_NUM}/$(LAUNCHD_LABEL)" >/dev/null 2>&1; then \
	  mkdir -p "$$(dirname "$(LAUNCHD_PLIST)")" "$(HOME)/.agent-body/logs"; \
	  chmod 700 "$(HOME)/.agent-body/logs"; \
	  if [ ! -f "$(LAUNCHD_PLIST)" ]; then \
	    printf '%s\n' \
	      '<?xml version="1.0" encoding="UTF-8"?>' \
	      '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">' \
	      '<plist version="1.0">' \
	      '<dict>' \
	      '  <key>Label</key>' \
	      '  <string>$(LAUNCHD_LABEL)</string>' \
	      '  <key>ProgramArguments</key>' \
	      '  <array>' \
	      '    <string>$(INSTALL_PATH)</string>' \
	      '    <string>daemon</string>' \
	      '  </array>' \
	      '  <key>EnvironmentVariables</key>' \
	      '  <dict>' \
	      '    <key>PATH</key>' \
	      '    <string>$(HOME)/.local/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin</string>' \
	      '  </dict>' \
	      '  <key>RunAtLoad</key>' \
	      '  <true/>' \
	      '  <key>KeepAlive</key>' \
	      '  <true/>' \
	      '  <key>StandardOutPath</key>' \
	      '  <string>$(HOME)/.agent-body/logs/daemon.log</string>' \
	      '  <key>StandardErrorPath</key>' \
	      '  <string>$(HOME)/.agent-body/logs/daemon.err.log</string>' \
	      '</dict>' \
	      '</plist>' > "$(LAUNCHD_PLIST)"; \
	    plutil -lint "$(LAUNCHD_PLIST)"; \
	    echo "📝 已自动生成 LaunchAgent 配置: $(LAUNCHD_PLIST)"; \
	  fi; \
	  launchctl enable "gui/$${UID_NUM}/$(LAUNCHD_LABEL)" >/dev/null 2>&1 || true; \
	  launchctl bootstrap "gui/$${UID_NUM}" "$(LAUNCHD_PLIST)"; \
	fi; \
	launchctl kickstart -k "gui/$${UID_NUM}/$(LAUNCHD_LABEL)"
	@echo "✅ $(LAUNCHD_LABEL) LaunchAgent 已平滑重启"
else
	@if ! command -v systemctl >/dev/null 2>&1; then \
	  echo "ℹ️ 未检测到 systemd，请直接运行: $(INSTALL_PATH) daemon"; \
	  exit 0; \
	fi; \
	if [ "$(DEPLOY_ENV)" = "sandbox" ]; then \
	  set -e; \
	  UNIT_FILE="/etc/systemd/system/$(SYSTEMD_SERVICE)"; \
	  if [ ! -f "$${UNIT_FILE}" ]; then \
	    printf '%s\n' \
	      '# Managed by agent-body (DEPLOY_ENV=sandbox)' \
	      '[Unit]' \
	      'Description=Agent Body Daemon (sandbox)' \
	      'After=network.target' \
	      '' \
	      '[Service]' \
	      'Type=simple' \
	      'ExecStart=$(INSTALL_PATH) daemon' \
	      'WorkingDirectory=%h' \
	      'Restart=always' \
	      'RestartSec=5s' \
	      'LimitNOFILE=65535' \
	      '' \
	      '[Install]' \
	      'WantedBy=multi-user.target' > "$${UNIT_FILE}"; \
	    echo "📝 已自动生成系统级 systemd 服务 (sandbox): $${UNIT_FILE}"; \
	    systemctl daemon-reload; \
	    systemctl enable "$(SYSTEMD_SERVICE)"; \
	  fi; \
	  DROPIN_DIR="/etc/systemd/system/$(SYSTEMD_SERVICE).d"; \
	  mkdir -p "$${DROPIN_DIR}"; \
	  { echo '# Managed by agent-body (DEPLOY_ENV=sandbox)'; echo '[Service]'; \
	    [ -n "$(WEB_HOST)" ] && echo 'Environment="AGENT_BODY_WEB_HOST=$(WEB_HOST)"'; \
	    [ -n "$(WEB_PORT)" ] && echo 'Environment="AGENT_BODY_WEB_PORT=$(WEB_PORT)"'; \
	    true; } > "$${DROPIN_DIR}/10-web-bind.conf"; \
	  systemctl daemon-reload; \
	  systemctl restart "$(SYSTEMD_SERVICE)"; \
	  sleep 2; \
	  systemctl is-active --quiet "$(SYSTEMD_SERVICE)" || { echo "❌ $(SYSTEMD_SERVICE) 重启后未处于 active"; exit 1; }; \
	  echo "✅ $(SYSTEMD_SERVICE) (system, sandbox) 守护服务已重启"; \
	  exit 0; \
	fi; \
	if [ "$$(id -u)" -eq 0 ]; then \
	  echo "❌ 禁止以 root 运行 Agent Body 守护服务（生产环境）；请以普通用户执行 make install && make restart，沙箱环境请用 make DEPLOY_ENV=sandbox restart"; \
	  exit 1; \
	fi; \
	set -e; \
	USER_UNIT_DIR="$(HOME)/.config/systemd/user"; \
	UNIT_FILE="$${USER_UNIT_DIR}/$(SYSTEMD_SERVICE)"; \
	mkdir -p "$${USER_UNIT_DIR}"; \
	if [ -f "$${UNIT_FILE}" ] && ! grep -q "Managed by agent-body" "$${UNIT_FILE}"; then \
	  echo "❌ 已存在非受管 unit: $${UNIT_FILE}；请人工合并后再执行"; \
	  exit 1; \
	fi; \
	printf '%s\n' \
	  '# Managed by agent-body' \
	  '[Unit]' \
	  'Description=Agent Body Daemon (User)' \
	  'After=network.target' \
	  '' \
	  '[Service]' \
	  'Type=simple' \
	  'ExecStart=$(INSTALL_PATH) daemon' \
	  'WorkingDirectory=%h' \
	  'Restart=always' \
	  'RestartSec=5s' \
	  'LimitNOFILE=65535' \
	  $(if $(WEB_HOST),'Environment="AGENT_BODY_WEB_HOST=$(WEB_HOST)"') \
	  $(if $(WEB_PORT),'Environment="AGENT_BODY_WEB_PORT=$(WEB_PORT)"') \
	  'NoNewPrivileges=true' \
	  'PrivateTmp=true' \
	  'ProtectSystem=full' \
	  'ProtectKernelTunables=true' \
	  'ProtectControlGroups=true' \
	  '' \
	  '[Install]' \
	  'WantedBy=default.target' > "$${UNIT_FILE}"; \
	systemctl --user daemon-reload; \
	systemctl --user enable "$(SYSTEMD_SERVICE)"; \
	echo "📝 已自动生成用户级 systemd 服务: $${UNIT_FILE}"; \
	systemctl --user restart "$(SYSTEMD_SERVICE)"; \
	echo "✅ $(SYSTEMD_SERVICE) (user) 守护服务已平滑重启"
endif

# 清理构建缓存产物
clean:
	cargo clean

# 安全镜像同步至开源仓库（强制排除 target/ 避免占满根分区）
sync-mirror:
	mkdir -p $(MIRROR_DIR)
	rsync -a --delete --exclude '.git/' --exclude 'target/' $(CURDIR)/ $(MIRROR_DIR)/
	@echo "✅ 已安全镜像同步至 $(MIRROR_DIR)/"

# 构建生产 Docker 容器镜像
docker-build:
	docker build -t agent-body:latest .

# 初始化/刷新本项目 CodeGraph 符号地图（供 Agent 零重扫定位代码）
codegraph:
	codegraph init

# 确定性架构清单生成与文档数字防漂移门禁
evolution-check:
	python3 scripts/evolution_manifest.py --check

# O(1) 一等公民增量变更传导路由（告别高成本全仓扫描）
citizen-impact:
	python3 scripts/citizen_sync.py --impact

# 全仓 16 类一等公民 9 项动态交叉审计（配置/测试/Rustdoc/演说/长文/发版/边界/工具对齐/记分卡）
citizen-audit:
	python3 scripts/citizen_sync.py --audit

# Playwright 无头演说视觉与交互全量门禁（规约 #13 & #17）
verify-decks:
	@if python3 -c "import playwright" >/dev/null 2>&1; then python3 scripts/verify_presentations.py; else uv run --with playwright python3 scripts/verify_presentations.py; fi

# Playwright 无头 WebUI 12 大顶层视图 / 16 大功能工作台 + 老库迁移 E2E 回归门禁
verify-webui:
	@export PATH="$$HOME/.cargo/bin:$$PATH" && if [ ! -x target/debug/agent-body ] && [ ! -x target/release/agent-body ]; then cargo test --no-run --test cli_e2e; fi && if python3 -c "import playwright" >/dev/null 2>&1; then python3 scripts/verify_webui_e2e.py; else uv run --with playwright python3 scripts/verify_webui_e2e.py; fi

# 按需验证全部 13 个 contrib 周边扩展（4 个活跃 + 9 个冻结）与 3 套精简发行版
check-extensions:
	@export PATH="$$HOME/.cargo/bin:$$PATH" && \
	cargo check --locked --manifest-path distributions/kernel-minimal/Cargo.toml && \
	cargo check --locked --manifest-path distributions/aiops-probe/Cargo.toml && \
	cargo check --locked --manifest-path distributions/dba-sentinel/Cargo.toml && \
	cargo check --locked --manifest-path contrib/workforce_hr_adapter/Cargo.toml && \
	cargo check --locked --manifest-path contrib/mem_pg_tx/Cargo.toml && \
	cargo check --locked --manifest-path contrib/mem_seekdb/Cargo.toml && \
	cargo check --locked --manifest-path contrib/graph_relate/Cargo.toml && \
	cargo check --locked --manifest-path contrib/probe_linux_ops/Cargo.toml && \
	cargo check --locked --manifest-path contrib/idx_fts_fuzzy/Cargo.toml && \
	cargo check --locked --manifest-path contrib/obs_telemetry/Cargo.toml && \
	cargo check --locked --manifest-path contrib/probe_db_engines/Cargo.toml && \
	cargo check --locked --manifest-path contrib/probe_jvm_middleware/Cargo.toml && \
	cargo check --locked --manifest-path contrib/hook_audit_siem/Cargo.toml && \
	cargo check --locked --manifest-path contrib/fdw_cmdb_ticket/Cargo.toml && \
	cargo check --locked --manifest-path contrib/hook_auth_mtls_rbac/Cargo.toml && \
	cargo check --locked --manifest-path contrib/hook_gov_compliance/Cargo.toml

# 按需运行全部 13 个 contrib 周边扩展（4 个活跃 + 9 个冻结）与 3 套精简发行版测试套件（均支持 --locked 离线通过）
test-extensions:
	@export PATH="$$HOME/.cargo/bin:$$PATH" && \
	RUST_TEST_THREADS=1 cargo test --locked --manifest-path distributions/kernel-minimal/Cargo.toml && \
	RUST_TEST_THREADS=1 cargo test --locked --manifest-path distributions/aiops-probe/Cargo.toml && \
	RUST_TEST_THREADS=1 cargo test --locked --manifest-path distributions/dba-sentinel/Cargo.toml && \
	RUST_TEST_THREADS=1 cargo test --locked --manifest-path contrib/workforce_hr_adapter/Cargo.toml && \
	RUST_TEST_THREADS=1 cargo test --locked --manifest-path contrib/mem_pg_tx/Cargo.toml && \
	RUST_TEST_THREADS=1 cargo test --locked --manifest-path contrib/mem_seekdb/Cargo.toml && \
	RUST_TEST_THREADS=1 cargo test --locked --manifest-path contrib/graph_relate/Cargo.toml && \
	RUST_TEST_THREADS=1 cargo test --locked --manifest-path contrib/probe_linux_ops/Cargo.toml && \
	RUST_TEST_THREADS=1 cargo test --locked --manifest-path contrib/idx_fts_fuzzy/Cargo.toml && \
	RUST_TEST_THREADS=1 cargo test --locked --manifest-path contrib/obs_telemetry/Cargo.toml && \
	RUST_TEST_THREADS=1 cargo test --locked --manifest-path contrib/probe_db_engines/Cargo.toml && \
	RUST_TEST_THREADS=1 cargo test --locked --manifest-path contrib/probe_jvm_middleware/Cargo.toml && \
	RUST_TEST_THREADS=1 cargo test --locked --manifest-path contrib/hook_audit_siem/Cargo.toml && \
	RUST_TEST_THREADS=1 cargo test --locked --manifest-path contrib/fdw_cmdb_ticket/Cargo.toml && \
	RUST_TEST_THREADS=1 cargo test --locked --manifest-path contrib/hook_auth_mtls_rbac/Cargo.toml && \
	RUST_TEST_THREADS=1 cargo test --locked --manifest-path contrib/hook_gov_compliance/Cargo.toml
