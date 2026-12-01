# ==============================================================================
# Agent Body — 构建、测试与部署 Makefile
# ==============================================================================

SHELL := /bin/bash
UNAME_S := $(shell uname -s)
TARGET := target/release/agent-body
ifeq ($(UNAME_S),Darwin)
  INSTALL_PATH ?= $(HOME)/.local/bin/agent-body
  # 防止宿主 shell 残留 SDK c++/v1 导致 Apple Clang 17+ 编译 libduckdb-sys 时 #include_next <stdint.h> 失效
  unexport CPLUS_INCLUDE_PATH
else
  INSTALL_PATH ?= /usr/local/bin/agent-body
endif
MIRROR_DIR ?= $(HOME)/new/shared_git/agent-body

.PHONY: all build check test preflight install restart clean docker-build lint-panic lint-hygiene lint-strict arch-check quality-gate sync-mirror codegraph evolution-check citizen-impact citizen-audit verify-decks verify-webui

all: build

# 架构防腐边界门禁检查
arch-check:
	@python3 scripts/arch_boundary_check.py --check

# 语法与警告零容忍检查
check:
	export PATH="$$HOME/.cargo/bin:$$PATH" && cargo check --workspace --all-targets

# 生产代码零 Panic 门禁检查（禁止在 #[cfg(test)] 前出现 .unwrap( / .expect(）
lint-panic:
	@python3 -c 'import glob, re, sys; files=sorted(glob.glob("src/**/*.rs", recursive=True)+glob.glob("kernel/**/src/**/*.rs", recursive=True)+glob.glob("contrib/**/src/**/*.rs", recursive=True)+glob.glob("distributions/**/src/**/*.rs", recursive=True)); hits=[(p,i,l.strip()) for p in files for i,l in enumerate(open(p).read().split("#[cfg(test)]")[0].splitlines(),1) if re.search(r"\.(unwrap|expect)\(", l)]; print("\n".join(f"{p}:{i}: {l}" for p,i,l in hits) if hits else "✅ 生产代码零 unwrap/expect 检查通过"); sys.exit(1 if hits else 0)'

# 代码卫生与位置无关性门禁（规约 #13 & #28）
lint-hygiene:
	python3 scripts/code_hygiene.py --check

# 严格零警告编译（仅对本 crate 启用 -D warnings，避免触发 libduckdb-sys 等三方依赖全量重编）
lint-strict:
	@export PATH="$$HOME/.cargo/bin:$$PATH" && cargo rustc --lib -- -D warnings && cargo rustc --bin agent-body -- -D warnings && cargo check --workspace --all-targets && if cargo clippy --version >/dev/null 2>&1; then cargo clippy --workspace --all-targets -- -D warnings; else echo "ℹ️  clippy 未安装，已通过 cargo rustc --lib/--bin -D warnings 严格编译门禁"; fi

# 六重确定性质量门禁一键联检（清单零漂移 + 16类一等公民交叉审计 + 微内核防腐 + 零Panic + 卫生 + 零告警）
quality-gate: evolution-check citizen-audit arch-check lint-panic lint-hygiene lint-strict
	@echo "✅ 全部质量门禁检查通过"

# 编译优化发布版二进制
build:
	export PATH="$$HOME/.cargo/bin:$$PATH" && cargo build --release

# 运行全量单元与集成测试套件
test:
	export PATH="$$HOME/.cargo/bin:$$PATH" && RUST_TEST_THREADS=1 cargo test --workspace

# 运行宿主环境运行依赖预检
preflight:
	export PATH="$$HOME/.cargo/bin:$$PATH" && cargo run -- preflight

# 安装到全局 PATH
install: build
	mkdir -p "$$(dirname "$(INSTALL_PATH)")"
	install -m 755 $(TARGET) $(INSTALL_PATH)
	@echo "✅ agent-body 已成功安装至 $(INSTALL_PATH)"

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
	if [ "$$(id -u)" -eq 0 ]; then \
	  UNIT_FILE="/etc/systemd/system/$(SYSTEMD_SERVICE)"; \
	  if [ ! -f "$${UNIT_FILE}" ]; then \
	    printf '%s\n' \
	      '[Unit]' \
	      'Description=Agent Body Daemon' \
	      'After=network.target' \
	      '' \
	      '[Service]' \
	      'Type=simple' \
	      'ExecStart=$(INSTALL_PATH) daemon' \
	      'Restart=always' \
	      'RestartSec=5s' \
	      'LimitNOFILE=65535' \
	      '' \
	      '[Install]' \
	      'WantedBy=multi-user.target' > "$${UNIT_FILE}"; \
	    systemctl daemon-reload; \
	    systemctl enable "$(SYSTEMD_SERVICE)"; \
	    echo "📝 已自动生成 systemd 服务: $${UNIT_FILE}"; \
	  fi; \
	  systemctl restart "$(SYSTEMD_SERVICE)"; \
	  echo "✅ $(SYSTEMD_SERVICE) 守护服务已平滑重启"; \
	elif systemctl list-unit-files "$(SYSTEMD_SERVICE)" 2>/dev/null | grep -q "$(SYSTEMD_SERVICE)"; then \
	  sudo systemctl restart "$(SYSTEMD_SERVICE)"; \
	  echo "✅ $(SYSTEMD_SERVICE) 守护服务已平滑重启"; \
	else \
	  USER_UNIT_DIR="$(HOME)/.config/systemd/user"; \
	  UNIT_FILE="$${USER_UNIT_DIR}/$(SYSTEMD_SERVICE)"; \
	  mkdir -p "$${USER_UNIT_DIR}"; \
	  if [ ! -f "$${UNIT_FILE}" ]; then \
	    printf '%s\n' \
	      '[Unit]' \
	      'Description=Agent Body Daemon (User)' \
	      'After=network.target' \
	      '' \
	      '[Service]' \
	      'Type=simple' \
	      'ExecStart=$(INSTALL_PATH) daemon' \
	      'Restart=always' \
	      'RestartSec=5s' \
	      '' \
	      '[Install]' \
	      'WantedBy=default.target' > "$${UNIT_FILE}"; \
	    systemctl --user daemon-reload; \
	    systemctl --user enable "$(SYSTEMD_SERVICE)"; \
	    echo "📝 已自动生成用户级 systemd 服务: $${UNIT_FILE}"; \
	  fi; \
	  systemctl --user restart "$(SYSTEMD_SERVICE)"; \
	  echo "✅ $(SYSTEMD_SERVICE) (user) 守护服务已平滑重启"; \
	fi
endif

# 清理构建缓存产物
clean:
	cargo clean

# 安全镜像同步至开源仓库（强制排除 target/ 避免占满根分区）
sync-mirror:
	mkdir -p $(MIRROR_DIR)
	rsync -a --delete --exclude 'target/' $(CURDIR)/ $(MIRROR_DIR)/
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

# 全仓 16 类一等公民 7 项动态交叉审计（配置/测试/Rustdoc/演说/长文/发版/边界）
citizen-audit:
	python3 scripts/citizen_sync.py --audit

# Playwright 无头演说视觉与交互全量门禁（规约 #13 & #17）
verify-decks:
	@if python3 -c "import playwright" >/dev/null 2>&1; then python3 scripts/verify_presentations.py; else uv run --with playwright python3 scripts/verify_presentations.py; fi

# Playwright 无头 WebUI 14 大工作台 + 老库迁移 E2E 回归门禁
verify-webui:
	@export PATH="$$HOME/.cargo/bin:$$PATH" && if [ ! -x target/debug/agent-body ] && [ ! -x target/release/agent-body ]; then cargo test --no-run --test cli_e2e; fi && if python3 -c "import playwright" >/dev/null 2>&1; then python3 scripts/verify_webui_e2e.py; else uv run --with playwright python3 scripts/verify_webui_e2e.py; fi
