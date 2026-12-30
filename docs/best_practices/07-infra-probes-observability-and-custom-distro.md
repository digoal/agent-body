# 07 · 基础设施探针、可观测诊断与精简发行版裁剪组装：打造零 C++ 依赖的信创与 AIOps 探针

很多团队做 AIOps 或信创主机巡检，一开始都很容易犯同一个工程大忌——**把 Linux `/proc` 解析、JVM 参数抓取、达梦/人大金仓配置扫描、Prometheus 指标导出和 OTel 链路追踪，一股脑全塞进主二进制里。**

头三个月看着省事，真到政企客户生产机上部署时，三座大山立刻砸下来：

1. **二进制膨胀与动态库翻车**：主二进制为了支持可选分析引擎和重型生态栈，往往会顺带拖进 `libstdc++.so.6`、`libz.so.1` 乃至上百兆的体积。到了最小化安装、离线内网、或者 glibc/libstdc++ 版本偏老的麒麟/openEuler 节点，程序连启动都报错。
2. **微内核防腐失守**：一旦 `kernel/` 代码里混进了 `dameng`、`kingbase`、`tongweb`、`prometheus`、`otlp` 这些具体业务词或协议词，今天你要加个东方通，明天客户要换宝兰德、GaussDB 或 VictoriaMetrics，整个内核都要跟着改、跟着重编。
3. **排障黑盒与越权泄露**：探针本身如果挂死、鉴权拒绝飙升、或者 SIEM 审计缓冲开始丢事件，没有统一的可观测出口和租户隔离，现场运维只能盲猜。

说到底，第一性原理很简单：**微内核只负责调度、安全边界、隔离存储与只读遥测快照；具体的探针采集、协议渲染、诊断规则，全部通过 `FdwRoutine`、`TypeRoutine`、`BgWorkerRoutine` 和 `ProcRoutine` 下沉成独立 `contrib/` 扩展包；最后像搭乐高一样，在 `distributions/` 下用独立 Cargo Workspace 裁剪出零 `duckdb`、零 `libstdc++.so.6` 的瘦身发行版。**

这套设计也有清晰的适用边界：**如果你要往政企信创主机、内网跳板机或边缘节点分发轻量只读探针，追求 5~8.5 MiB 体积、纯 Rust 动态库依赖（仅 `libc`/`libm`/`libgcc_s`）和零侵入部署，下面的三套精简发行版就是甜点区**；如果假设变了——比如你需要在单机本地跑列存 OLAP 大规模离线分析、嵌入式向量/图引擎混合检索或完整 WebUI 控制台，那就应该直接选用全量 `agent-body` 主发行版，而不是强行往探针发行版里塞重型 C++ 依赖。

---

## 一、架构全景：三层单向隔离 + 按场景拼装乐高

先看全景图，整个体系只靠三条铁律维持纯净：

![基础设施探针、可观测扩展与精简发行版全景架构](svg/infra-probe-obs-distro-architecture.svg)

1. **单向依赖红线**：[`kernel/body-sdk`](../../kernel/body-sdk)、[`kernel/body-protocol`](../../kernel/body-protocol)、[`kernel/body-kernel`](../../kernel/body-kernel) 严禁引用任何 `contrib/`、`distributions/` 或根包依赖。
2. **零业务词防腐门禁**：[`scripts/arch_boundary_check.py`](../../scripts/arch_boundary_check.py) 会扫描全部 `kernel/` 生产代码，一旦出现 `systemd`、`crontab`、`jvm`、`tomcat`、`nginx`、`cmdb`、`siem`、`kingbase`、`dameng`、`prometheus`、`otlp`、`grafana`、`loki`、`jaeger`、`duckdb` 等禁用词，CI 直接红灯拦截。
3. **标准五件套与私有表前缀隔离**：每个 `contrib/<name>/` 必须齐备 `Cargo.toml`、`<name>.control.toml`、`sql/`、`src/lib.rs`（调用 `body_module_magic!()`）以及 `tests/regress.rs`，且 SQL 中所有表名必须以 `ext_<name>__` 开头。

在这个前提下，4 个基础设施与可观测扩展和 3 套精简发行版才能彻底解耦、任意组合。

---

## 二、四大核心扩展源码拆解

### 1. [`contrib/probe_linux_ops`](../../contrib/probe_linux_ops/src/lib.rs)：主机现场事实与 30 秒端口漂移协程

它注册了 `fdw:linux_ops`、`worker:proc_port_drift`（`AutonomyLevel::L0Observe`，周期 30 秒）以及 4 个开放实体类型：`entity:linux_process`、`entity:linux_socket`、`entity:linux_unit`、`entity:linux_cron`。

工程上最值得抄的四个细节：
- **可注入根目录 `root_path`**：默认读取 `/`，但单测与离线分析可直接传入 `TempDir` 夹具，无需 root 权限即可 100% 复现生产采集逻辑。
- **进程 `started_at` 与超长命令行结构化解析**（[`proc_parser.rs`](../../contrib/probe_linux_ops/src/proc_parser.rs)）：从 `/proc/stat` 提取 `btime`，结合 `/proc/[pid]/stat` 的 `ppid` 与 `starttime` 计算带 `+08:00` 偏移的 RFC3339 启动时间；对超过 `DEFAULT_CMDLINE_MAX_LEN`（4096）的超长命令行安全截断标记 `truncated`，同时提取 `-jar`、`--spring.config.location`、`--spring.profiles.active`、`--server.port`、`--config` 等关键字段。
- **多监听与已建立连接拓扑**：结合 `/proc/net/tcp` 和 `/proc/[pid]/fd` 的 `socket:[inode]`，区分 `LISTEN`（含 `SO_REUSEPORT` 多 worker 同端口监听）与 `ESTABLISHED` 对端端口。
- **Systemd Drop-in 与 RHEL/麒麟/openEuler Cron 兼容**（[`automation_parser.rs`](../../contrib/probe_linux_ops/src/automation_parser.rs)）：自动合并 `*.service.d/*.conf` 覆盖与可选实时运行态文件；扫描 `/var/spool/cron/root` 时保留 `--config=/etc/gov/check.yml` 这类含 `=` 的参数，不会误当环境变量过滤掉。
- **端口漂移事件留痕**：`ProcPortDriftWorker` 每次 tick 对比当前监听集合与 KV 中持久化的 `last_port_bindings`，有增删就向 `host_drift` 流追加 `proc_port_drift` 事件。
- **能力降级自检**：`explain_source()` 会读取 `/proc/self/status` 的 `CapEff`，在非 root 缺少 `CAP_DAC_READ_SEARCH` 等权限时返回明确的 `degraded_reason`，而不是静默吞错。

### 2. [`contrib/probe_db_engines`](../../contrib/probe_db_engines/src/lib.rs)：PG / 达梦 / 人大金仓配置探针 + SHA-256 证据指纹

它注册了 `fdw:db_engines` 和 `entity:db_instance`，纯函数解析器 [`parser.rs`](../../contrib/probe_db_engines/src/parser.rs) 同时覆盖三类数据库引擎：
- **PostgreSQL**：`postgresql.conf`，递归解析 `include` / `include_if_exists` / `include_dir` 及 `pg_hba.conf`；
- **达梦（Dameng）**：`dm.ini`（提取 `PORT_NUM`、`MEMORY_POOL`、`BUFFER`、`CTL_PATH`、`ARCHIVE_MODE` 等参数）；
- **人大金仓（KingbaseES）**：`kingbase.conf` 与 `sys_hba.conf`。

安全与防伪细节做得非常克制：
- **目录逃逸防护**：解析递归引用配置时用 `is_within_conf_root()` 对根目录与目标路径双双执行 `fs::canonicalize()`，严禁通过软链或 `../` 越界读取任意系统文件；同时限制扫描深度（`depth > 8` 返回）并去重已访问目录防环。
- **证据指纹固化**：每条 `EvidenceTuple` 在生成时强制调用 `.with_computed_sha256()` 计算 `evidence_sha256`，支持在 `poll_drift()` 中用指纹串做增量变化判定。
- **RLS 租户过滤**：扫描阶段直接透传 `ctx.rls_filter`，在采集出口即完成行级标签过滤。

### 3. [`contrib/probe_jvm_middleware`](../../contrib/probe_jvm_middleware/src/lib.rs)：双 JVM 实例与 Nginx `include` 上游拓扑

它声明 `requires: vec!["probe_linux_ops"]`（内核自动按拓扑序安装依赖），注册 `fdw:jvm_middleware` 及 `entity:jvm_app`、`entity:nginx_upstream`、`edge:proxies_to`。

解析器 [`parsers.rs`](../../contrib/probe_jvm_middleware/src/parsers.rs) 干两件事：
1. **JVM / Tomcat / 东方通（TongWeb）识别**：按命令行特征区分 `tongweb`、`tomcat`、`spring_boot`、`jvm`，抽取出 `-Xms`/`-Xmx`、`-jar`、`catalina.base`/`tongweb.home`、`spring.config.location` 与监听端口，轻松区分同机多版本双 JVM 实例（如 8080 老版 Spring Boot 与 8081 新版东方通）。
2. **Nginx 递归拓扑解析**：从 `etc/nginx/nginx.conf` 或 `usr/local/nginx/conf/nginx.conf` 出发，递归遍历 `include` 子配置文件，抽取 `upstream` 后端池与 `server/location/proxy_pass` 路由，并把 `proxy_pass http://gov_backend` 直接展开为真实后端地址（如 `127.0.0.1:8080`）。

### 4. [`contrib/obs_telemetry`](../../contrib/obs_telemetry/src/lib.rs)：只读遥测导出、W3C 链路归一化与 5 条异常自诊断规则

看这条运行时安全与诊断数据链路：

![obs_telemetry 只读遥测、RBAC 隔离与 5 条异常自诊断链路](svg/infra-probe-telemetry-diagnose-flow.svg)

`obs_telemetry` 暴露两个 `L0Observe` 只读算子，严格单向依赖 `agent-body-sdk`，通过 `ctx.observability_snapshot()` 读取微内核遥测快照：
- **`body_obs_metrics`（`GET /api/v1/obs/metrics` / `obs metrics`）**：在 [`prometheus.rs`](../../contrib/obs_telemetry/src/prometheus.rs) 中输出严格符合 OpenMetrics / Prometheus `0.0.4` 的指标（运行时间、在途请求、慢调用环形缓冲、等待事件累计直方图桶、`ok/error/denied/timeout` 计数、零外部依赖读取 `/proc/self` 的 RSS 与开放 FD、以及只读联动 KV `ext_hook_audit_siem/last_flush` 的 `siem_dropped`）。同时提供 `format_w3c_traceparent()` 把内核 `trace_id` 确定性归一化为 `00-<32hex>-<16hex>-01`，并用 `format_jsonl_obs_event()` 兼容 Loki / Filebeat / OTel Collector。
- **`body_obs_diagnose`（`POST /api/v1/obs/diagnose` / `obs diagnose`）**：在 [`diagnose.rs`](../../contrib/obs_telemetry/src/diagnose.rs) 中评估 5 条内置异常规则，输出 `healthy` / `degraded` / `critical` 健康评级与修复建议：
  - `OBS-01`（`warn`）：鉴权/访问拒绝次数 `>= 1`；
  - `OBS-02`（`critical`）：外部探针或沙盒超时次数 `>= 1`；
  - `OBS-03`（`critical`）：整体错误率 `>= 10.0%`（且有错误发生）；
  - `OBS-04`（`warn`）：任意等待事件 `est_p95_us >= 250,000`；
  - `OBS-05`（`warn`）：SIEM 环形审计缓冲累计丢弃 `>= 1`。
- **RBAC 租户视角裁剪**：两个算子都会检查调用方角色——只要不是 `super_admin`，就会执行 `snap.in_flight.retain(...)` 与 `snap.slow_ops.retain(...)`，确保普通调用方只能看到自己的在途请求与慢调用记录，不会偷看到其他租户的调用明细。

---

## 三、三套精简发行版精准拼装清单

三个发行版都位于 `distributions/` 下，各自拥有独立的 `[workspace]` 与 `Cargo.lock`，编译期彻底隔绝 `duckdb`、`kuzu`、C++ `cxx` 绑定和 WebUI：

| 发行版 | 入口 `Cargo.toml` | 装配的 `contrib/` 扩展 | 典型场景 |
| --- | --- | --- | --- |
| `kernel-minimal` | [`distributions/kernel-minimal/Cargo.toml`](../../distributions/kernel-minimal/Cargo.toml) | **0 个**（仅 `sdk` / `protocol` / `kernel`） | 微内核纯净度验证、嵌入式最小底座 |
| `aiops-probe` | [`distributions/aiops-probe/Cargo.toml`](../../distributions/aiops-probe/Cargo.toml) | **8 个**：`probe_linux_ops`、`probe_jvm_middleware`、`fdw_cmdb_ticket`、`idx_fts_fuzzy`、`hook_auth_mtls_rbac`、`hook_gov_compliance`、`hook_audit_siem`、`obs_telemetry` | 政务云与极简 AIOps 主机探针 |
| `dba-sentinel` | [`distributions/dba-sentinel/Cargo.toml`](../../distributions/dba-sentinel/Cargo.toml) | **6 个**：`probe_db_engines`、`probe_linux_ops`、`idx_fts_fuzzy`、`hook_gov_compliance`、`hook_audit_siem`、`obs_telemetry` | PostgreSQL / 达梦 / 人大金仓专项诊断哨兵 |

> 坦诚说明：目前这三份发行版 `Cargo.toml` 顶部均标注为 `# FROZEN (maintenance-only): see docs/design_doc/adr-contrib-distributions-freeze.md`，定位是维护态的参考装配样板，后续新能力扩展会先在 `contrib/` 演进并按需引入。

---

## 四、本机实测与基准实证

测试宿主机环境：**8 vCPU · 15 GiB RAM · Linux `6.12.107+deb13-amd64`**（x86_64 Debian 13）。

![本机实测看板：精简发行版体积瘦身、动态库与回归门禁](svg/infra-probe-distro-benchmark.svg)

### 1. 架构防腐边界门禁实测

```bash
python3 scripts/arch_boundary_check.py --check
```

真实输出：

```text
🔍 [ArchBoundary] kernel crates 检查: 3 个 (单向依赖隔离)
🔍 [ArchBoundary] kernel 生产文件业务词扫描: 32 个
🔍 [ArchBoundary] contrib/ 扩展包检查: 12 个
🔍 [ArchBoundary] distributions/ 发行版检查: 3 个
✅ 架构防腐边界门禁全部通过 (kernel 纯净 / 0 跨层依赖 / 0 业务词污染)
```

### 2. 7 个扩展与发行版回归测试实测（debug 热缓存，`RUST_TEST_THREADS=1`）

```bash
export PATH="$HOME/.cargo/bin:$PATH"
for p in contrib/probe_linux_ops contrib/probe_db_engines contrib/probe_jvm_middleware contrib/obs_telemetry distributions/kernel-minimal distributions/aiops-probe distributions/dba-sentinel; do
  echo "=== $p ==="
  RUST_TEST_THREADS=1 cargo test --locked --manifest-path "$p/Cargo.toml"
done
```

| Package | 测试结果 | 实测墙钟耗时 |
| --- | --- | --- |
| `contrib/probe_linux_ops` | `1 passed; 0 failed` (测试本体 `0.08s`) | `569 ms` |
| `contrib/probe_db_engines` | `1 passed; 0 failed` (测试本体 `0.05s`) | `329 ms` |
| `contrib/probe_jvm_middleware` | `1 passed; 0 failed` (测试本体 `0.03s`) | `360 ms` |
| `contrib/obs_telemetry` | `1 passed; 0 failed` (测试本体 `0.06s`) | `397 ms` |
| `distributions/kernel-minimal` | `2 passed; 0 failed` (测试本体 `0.24s`) | `485 ms` |
| `distributions/aiops-probe` | `1 passed; 0 failed` (测试本体 `0.41s`) | `883 ms` |
| `distributions/dba-sentinel` | `5 passed; 0 failed` (单测 4 + 集成 1 `0.17s`) | `639 ms` |

### 3. Release 二进制真实体积与 `ldd` 动态库审计

> 说明：以下为本机已有的 `release` 产物直接测量；3 套精简发行版二进制构建时间为 `2026-12-14`，全量主二进制 `target/release/agent-body` 构建时间为 `2026-12-29`。

| 二进制路径 | 精确字节数 | MiB | 相对全量瘦身 | `libstdc++.so.6` | `libz.so.1` | `Cargo.lock` 含 `duckdb/cxx/kuzu` |
| --- | --- | --- | --- | --- | --- | --- |
| `target/release/agent-body` | `112,557,816 B` | `107.3 MiB` (`108M`) | 基准 (`1.00×`) | **依赖** | **依赖** | 含可选栈 |
| `distributions/aiops-probe/target/release/agent-body-probe` | `8,813,840 B` | `8.41 MiB` (`8.5M`) | **瘦身 92.17% (`12.77×`)** | **无** | **无** | `0` 个 |
| `distributions/dba-sentinel/target/release/agent-body-dba` | `8,365,296 B` | `7.98 MiB` (`8.0M`) | **瘦身 92.57% (`13.46×`)** | **无** | **无** | `0` 个 |
| `distributions/kernel-minimal/target/release/agent-body-kernel-minimal` | `5,233,384 B` | `4.99 MiB` (`5.0M`) | **瘦身 95.35% (`21.51×`)** | **无** | **无** | `0` 个 |

3 套精简发行版的 `ldd` 完整输出均只依赖最基础的 3 个系统库：`libc.so.6`、`libm.so.6`、`libgcc_s.so.1`（外加 `linux-vdso.so.1` 与动态链接器 `/lib64/ld-linux-x86-64.so.2`）。

### 4. CLI 端到端自检与 Prometheus / 诊断真实输出

```bash
./distributions/aiops-probe/target/release/agent-body-probe status
./distributions/aiops-probe/target/release/agent-body-probe self-check
./distributions/dba-sentinel/target/release/agent-body-dba status
./distributions/dba-sentinel/target/release/agent-body-dba self-check
./distributions/aiops-probe/target/release/agent-body-probe metrics --format prometheus | head -n 15
```

真实输出片段：

```text
{
  "cpp_runtime_deps": false,
  "distribution": "aiops-probe",
  "duckdb_enabled": false,
  "extensions": 8,
  "parity_procs": 3
}
✅ aiops-probe self-check passed (ext=8, tuples=5, audit=7, trace=5a47f26f-be11-49a3-871a-e97c425d41ca)
{
  "distribution": "dba-sentinel",
  "extensions": 6,
  "parity_procs": 2
}
✅ dba-sentinel self-check passed (ext=6, db_instances=3, audit=3)
# HELP agent_body_kernel_uptime_seconds Microkernel process uptime in seconds.
# TYPE agent_body_kernel_uptime_seconds gauge
agent_body_kernel_uptime_seconds{service="agent-body-probe",host="gov-node-01"} 0.009000
# HELP agent_body_kernel_in_flight_ops Currently executing kernel operations.
# TYPE agent_body_kernel_in_flight_ops gauge
agent_body_kernel_in_flight_ops{service="agent-body-probe",host="gov-node-01"} 1
```

同时执行 `agent-body-probe diagnose --limit 5` 可看到实时返回的 `health_grade: "healthy"`、合法 W3C `traceparent: "00-6bd24ee8f2af4a55ad6254239c0eb7e8-640e32a8001a78b5-01"`，以及 `wait_hotspots`（如 `Kernel::CatalogWrite` 调用 17 次、平均 `246.47 us`、`est_p95_us: 1098`）。

---

## 五、坦诚说清楚当前的局限与边界

好架构从来不是靠吹出来的，这几个边界目前就在代码里：

1. **只读探针不直接连活库 SQL**：`probe_db_engines` 当前解析的是磁盘配置文件（`postgresql.conf`、`dm.ini`、`kingbase.conf` 与 `pg_hba.conf`/`sys_hba.conf`），不会主动建连执行 `SHOW ALL` 或查询系统视图。优点是零数据库账号风险，局限是动态 `ALTER SYSTEM` 内存生效态与实时连接池水位仍需搭配 SQL 探针扩展补齐。
2. **部分国产中间件与 `poll_drift` 尚未全覆盖**：`probe_jvm_middleware` 目前识别 `tongweb`、`tomcat`、`spring_boot`、`jvm` 与 `nginx`，宝兰德（BES）等中间件仍需按特征词扩展；另外它的 `poll_drift()` 当前直接返回全量 tuples 与 `None` 游标，不像 `probe_linux_ops` 和 `probe_db_engines` 那样做了集合/SHA-256 指纹去重。
3. **非 root 权限降级边界**：在未授予 `CAP_DAC_READ_SEARCH` / `CAP_SYS_PTRACE` 的容器或普通账号下，`/proc/[pid]/fd` 或部分 `environ`/`cwd` 会不可读，`probe_linux_ops` 会诚实地标出 `degraded_reason`，不会编造缺失字段。
4. **发行版冻结与同步节奏**：三套 `distributions/*` 当前处于维护态（冻结），且本机已有 release 二进制的构建时间早于全量主二进制两周，生产发版前应在统一 CI 节点重新 `cargo build --release --locked` 并再次核对 `ldd` 与体积。

---

## 六、信创数据库 / 中间件 / 可观测栈接入与自制精简发行版 6 步蓝图

如果你要把达梦 / 人大金仓 / GaussDB、东方通 / 宝兰德 / Nginx 或 Prometheus + Grafana + OTel 接进自己的定制探针，直接照着这 6 步抄：

![信创数据库 / 中间件 / 可观测栈接入与自制精简发行版 6 步蓝图](svg/infra-probe-distro-blueprint.svg)

1. **创建探针标准五件套**：在 `contrib/probe_<domain>/` 下准备 `Cargo.toml`、`<domain>.control.toml`、`sql/`、`src/lib.rs`（调用 `body_module_magic!()`）和 `tests/regress.rs`，所有表名强制以 `ext_<name>__` 开头。
2. **纯函数解析与可注入根目录**：把配置/命令行/`/proc` 解析抽成无副作用纯函数，接受 `root_path` 或 `scan_roots` 参数，避免强依赖外部 CLI，方便 CI 用 `TempDir` 夹具稳定复现。
3. **封装 `EvidenceTuple` 与防逃逸校验**：实现 `FdwRoutine` 与 `TypeRoutine`，对每条采集事实调用 `.with_computed_sha256()` 固化证据指纹；递归处理 `include` 时务必用 `canonicalize()` 限制在扫描根目录之内。
4. **挂载 `obs_telemetry` 统一遥测**：复用只读 `ObservabilityProvider` 快照，让 Prometheus 抓取 `GET /api/v1/obs/metrics`、Grafana 展示直方图桶、OTel/Loki 通过 W3C `traceparent` 与 JSONL 串联慢调用与审计事件。
5. **建立独立发行版 Workspace**：新建 `distributions/<custom>/Cargo.toml` 并显式声明 `[workspace]`，只引入 `kernel/*` 与本业务必需的 `contrib/*` 扩展，严禁拖入 `duckdb` 或 C++ 绑定链。
6. **门禁验收与 `ldd` 零 C++ 核验**：依次跑通 `python3 scripts/arch_boundary_check.py --check`、`cargo test --locked`、发行版 `self-check` 以及 `ldd` 依赖审计，确认无 `libstdc++.so.6` 后即可打包交付信创主机。
