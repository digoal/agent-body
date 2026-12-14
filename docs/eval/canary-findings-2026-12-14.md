# Canary 找茬实证（外部用户视角，第二轮，2026-12-14）

- 方法：不读代码，仅按 `CANARY-RECRUITMENT.md` / `CANARY-30D.md` / `INSTALL.md` / `docs/manual/*` 操作；沙箱 `HOME=/root/new/tmp/canary2/home*`。
- 被测对象：① `main@6ad04a8` 源码构建（`cargo build --release`）；② `install.sh` 实装的最新 Release（GitHub `releases/latest` = `v1.2.8`，2026-12-12 发布，**仍无更新版本**）。
- 额外自动化：脚本抽取 README/INSTALL/manual/CANARY 中 98 条 `agent-body …` 命令，逐条 `--help` 校验子命令与 flag，**0 处不存在**。

## 上一轮问题复验（main）

| 上轮 | 现状 |
|---|---|
| Hook 写 `.claude/settings.json` | main 已改为 `settings.local.json`，且已有文件为 merge，卸载可精确剥离，不删用户原有内容 ✅ |
| `body resume --session-id` 报错 | main 已支持 ✅ |
| init 未说明 | 文档已注明 ✅ |
| 无下载进度 | 已加提示（非交互终端明确说明无进度条）✅ |
| Schema 字节数口径 | main init 输出 `tools 3520 B`，与文档一致 ✅ |

## 新 Issue 草稿

### 1.【发布/文档】Release 仍是 v1.2.8，按招募文档第一步安装的人拿不到文档承诺的行为（高，仍未解）
- 实证：新沙箱执行 `install.sh`（4m07s，SHA-256 通过）后：
  - `agent-body body resume --session-id x` → `error: unexpected argument '--session-id' found`
  - `agent-body init --client claude --out-dir .` 生成 `.claude/settings.json`（含 `onFailure: block`、本机绝对路径），`git status` 为未跟踪文件，文档承诺的是 `settings.local.json`、团队 `settings.json` 零改动。
- 叠加问题：**main 源码构建与 Release 的 `--version` 均为 `1.2.8`**，文档“若显示 1.2.8 则 Release 尚不含修复”的判别方法对 main 构建者同样成立，无法区分；只能靠 `preflight` 里的 commit 号。
- 建议：尽快发 v1.2.9（或在 main 上 bump 版本号为 `1.2.9-dev`）；文档判别方式改为 `agent-body --version` 需带 commit 短哈希。

### 2.【Bug】`memory add` 接受空/纯空白正文，写入后污染召回与 digest（中）
- 复现：`agent-body memory add -c ""`、`-c "   "` 均返回 `✅ 记忆已保存`；`memory digest` 的 Top 活跃记忆里出现摘要为空的 `decision` 行（3 条中 2 条为空）。
- 期望：拒绝并报错（类似非法 `--type` 的校验）。

### 3.【文档/CLI 帮助】`memory add --type` 帮助缺 `preference`（低）
- `--help` 写 `decision/task/experience/fact/note`；传 `bogus` 的报错写 `decision, task, experience, preference, fact, note`。`preference` 可用但帮助中不可见。

### 4.【文档缺口】`init --client codex` 生成 `.codex/hooks/body_codex_bridge.py` 但无任何接线说明（中）
- 实证：输出仅有 `AGENTS.md`、`.codex/hooks/body_codex_bridge.py`、`.ripgreprc` 与 MCP TOML 片段；没有任何 Codex 侧的 hooks 配置文件，也没提示需要手工注册。`09-hooks-integration.md` 把 Codex 列入“支持 hooks bridge”，但没有 Codex 接线步骤。用户会以为 Hook 已生效。（我本机无 Codex 客户端，未能验证 Codex 是否自动加载，故按“文档缺口”提。）

### 5.【文档】shell_guard 拦截范围未列清单，边界不可预期（低-中）
- README“破坏性命令在主 Hook 稳定 deny”，但没有列表。实测（`hooks bridge pre_tool`）：
  - deny：`curl|sh`、`wget|bash`、`bash -c "curl|sh"`、`curl|sudo bash`、`rm -rf /` `~` `$HOME` `/*`、`git push -f/--force`、`chmod -R 777 /`、`mkfs`、fork 炸弹；`curl -o f && sh f`（先下后执）按设计放行。
  - 放行：`git reset --hard HEAD~5`、`git clean -fdx`、`psql -c "DROP DATABASE prod"`。
  - 非法 JSON 输入：fail-closed deny ✅。
- 建议：文档给出“拦什么/不拦什么”的明确清单，避免用户产生“已防住所有破坏性操作”的误解。

### 6.【一致性】时间与输出格式（低）
- `coordination acquire` 的 `expires_at` 为 UTC（`…+00:00`），其余 CLI 输出为 `+08:00`；`denied` 时先打印 JSON 又打印 `Error:`，信息重复。
- 同一查询 `memory search "存储"` 与 `--receipt` 两次得到不同 RRF 分（0.0472 vs 0.0485），文档未说明排名分数是否稳定。

### 7.【体验】`install.sh` 仍需 4 分钟（中-低）
- 非交互场景已有明确提示，但默认仍直连 GitHub；国内用户需自行记住 `AGENT_BODY_MIRROR`。建议超过 N 秒仍在 <100KB/s 时主动提示镜像选项。

## 已验证无问题（main）
`preflight`、`body manifest`、`init`（claude/cursor/codex/agy/git/hermes）、已有 `post-commit` 不被覆盖、`memory add --supersedes` + `--expected-version` CAS 冲突报错、`memory audit --history-id` 修订链、`--receipt`、`handoff` 脱敏（`api_key=` → `<REDACTED>`）、单次消费与 `already_resumed_by`、跨工作区隔离、目录锁父子冲突与非持有者释放拒绝、MCP `tools/list`（core=10 / dev=18 / ops=20 / full=43，与文档一致）、core 档调用 `body_memory_audit` 的拒绝提示、Web Dashboard 默认回环只读、`uninstall --dry-run/真实`（保留用户原有 `CLAUDE.md`/settings/.ripgreprc 内容）、`--purge-data` 后 MCP 返回空工具、Hook 放行且不重建 `~/.agent-body/`、`real_task_eval.py` / `canary_feedback_tally.py` 按文档命令端到端可跑。

## 未测
真实 Claude Code / Codex / Cursor 客户端内 Hook 触发、daemon 长时间运行、macOS/Windows。

## 提交状态
本机无 `gh` 与 GitHub 凭据（`GH_TOKEN` 未设置），且仓库公开 issue 列表为 0 条；**未能实际提交**，以上草稿可直接贴入 `canary_feedback.yml` 模板。

## Owner 处置（同日）
| # | 处置 |
|---|---|
| 1 | `--version` 现输出 `1.2.8 (<commit>)`，main 与 Release 可区分；招募文档同步。**新 Release 需 owner 打 tag 发布，本次未发**。 |
| 2 | 已修：CLI 与 `MemoryManager::add*` 拒绝空/纯空白正文（`EMPTY_MEMORY_CONTENT`），新增单测。 |
| 3 | 已修：`--type` 帮助补 `preference`。 |
| 4 | 文档已说明 Codex 仅生成桥接脚本、需手工注册，未端到端验证。 |
| 5 | `09-hooks-integration.md` 增加拦截/不拦截清单。是否扩大拦截（`git reset --hard` 等）待定，倾向保持不拦以免误杀。 |
| 6/7 | 暂不处理（UTC 时间显示、镜像提示），列入后续。 |
