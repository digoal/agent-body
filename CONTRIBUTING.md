# 贡献指南 · Contributing to Agent Body

欢迎为 **Agent Body（Agent 本体 / 宿主机具身底座）** 贡献代码、测试、文档与真实外部评测用例！在提交 Pull Request 之前，请先阅读本指南并确认改动满足工程质量红线。

> 项目总览见 [README.md](README.md)，开发环境与架构边界详见 [docs/src_doc/development.md](docs/src_doc/development.md) 与 [EVOLUTION_GUIDE.md](EVOLUTION_GUIDE.md)。

---

## 1. 架构哲学与硬性红线

Agent Body 遵循**脑体分离**与**纯机制微内核 + 周边扩展**原则：

1. **脑体边界（递弱代偿防膨胀）**：
   - 大语言模型/客户端是瞬态大脑；本项目专注宿主机具身稳态的原子/分子能力，**不内置**主战 LLM ReAct 规划循环，不替代容器沙箱、密钥 Vault、通用 OLTP 或 SIEM。
   - 保持 `kernel/`（`body-sdk` / `body-protocol` / `body-kernel`）零业务词汇污染与零重依赖；新周边扩展优先落入 `contrib/` 且保持单向依赖边界。
2. **代码结构与安全性硬规约**：
   - 单个 `.rs` 源码文件严格控制在 **1000 行以内**。
   - 生产路径（非 `#[cfg(test)]`）禁止使用 `.unwrap()` / `.expect()`，禁止静默吞错 `let _ = ...`（需显式处理或按 `#[allow(...)]` 规范登记审计）。
   - 不在日志、SQLite 数据库或交付文档中落盘明文密钥、Token、私钥或隐私路径。
3. **HTML 演示文稿解耦原则**：
   - 功能、缺陷修复与文档 PR **禁止**顺手批量修改 `presentation/*.html`；演说文稿维护单独提 PR 并独立执行 `make verify-decks`。

---

## 2. 本地开发环境准备

- **Rust 工具链**：`Rust >= 1.89`（参见 [Cargo.toml](Cargo.toml)，`clippy` 与 `rustfmt` 同版本锁定；构建依赖统一使用 `--locked`）。
- **基础脚本与存储**：`python3`（>= 3.10）、`sqlite3`。
- **可选扩展依赖**（仅运行全量 E2E 或特定集成测试时需要）：
  - `cargo-audit`（RustSec 漏洞扫描）
  - PostgreSQL 18（运行 PG 事务型海马体集成测试：`AGENT_BODY_REQUIRE_PG=1`）
  - Node.js + Playwright（运行 `make verify-webui` / `make verify-decks` 无头浏览器验真）
  - macOS 构建提示：`libduckdb-sys` 需要 Xcode Command Line Tools 的 C++ 标准库头文件（`Makefile` 会自动探测 SDK C++ 路径）。

---

## 3. 开发与 PR 提交流程

1. **Fork 仓库并创建主题分支**：
   ```bash
   git checkout -b feat/your-scoped-change
   ```
2. **保持单次 PR 聚焦单一主题**：
   - 先阅读 [EVOLUTION_GUIDE.md](EVOLUTION_GUIDE.md) 与 [docs/src_doc/roadmap-endgame-m0-m4.md](docs/src_doc/roadmap-endgame-m0-m4.md)，确认改动不与活跃止损规则冲突。
   - 涉及 CLI / MCP / Web / Hook / 架构计数变更时，提前运行受影响面分析：
     ```bash
     make citizen-impact
     ```
3. **提交前本地必过门禁**（与 GitHub Actions CI 保持同口径）：
   ```bash
   # 7 项核心质量门禁（evolution-check / citizen-audit / arch-check / lint-panic / lint-hygiene / lint-strict 等）
   make quality-gate

   # 工具链与评测脚本自检（含 real_task_eval 单测与 MCP 契约检查）
   make verify-tooling

   # 全工作区 Rust 测试（必须 0 静默 skip）
   make test
   ```
4. **涉及外部真实任务评测的改动**：
   - 使用 [scripts/real_task_eval.py](scripts/real_task_eval.py) 记录真实 `control` vs `treatment` 配对结果，严禁编造或篡改评测指标。

---

## 4. Commit 与 Pull Request 规范

### Commit Message 格式（Conventional Commits）

```text
<type>(<scope>): <concise summary>
```

常用 `<type>`：`feat`、`fix`、`docs`、`refactor`、`test`、`perf`、`ci`、`chore`。例如：

- `fix(locks): reject non-canonical path traversal in shared lock acquire`
- `docs(community): add CONTRIBUTING, SECURITY, and CODE_OF_CONDUCT baseline`

### PR 检查清单

- [ ] 改动范围清晰，无无关文件或临时产物残留；
- [ ] `make quality-gate`、`make verify-tooling` 与 `make test` 全部通过（并在 PR 描述附上真实命令与结果摘要）；
- [ ] 新增根级文件或核心文档已同步登记到 [README.md](README.md)「项目结构」且无相对路径断链；
- [ ] 若改动涉及 WebUI / HTML 演说文件，已额外通过 `make verify-webui` / `make verify-decks`；
- [ ] 所有贡献代码与文档遵循本项目开源许可协议（[LICENSE](LICENSE) · Apache License 2.0）。

---

## 5. 社区协作礼仪

所有参与议题讨论、代码评审与社区交流的成员均须遵守 [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md)。若发现安全漏洞，请勿公开提交 Issue，请严格按照 [SECURITY.md](SECURITY.md) 私密上报。
