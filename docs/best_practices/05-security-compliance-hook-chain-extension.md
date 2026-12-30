# 05 · 零信任安全与合规拦截 Hook 链扩展：把 mTLS/RBAC、PII 脱敏与 SIEM 审计焊进微内核

把 AI Agent 放进个人笔记本跑脚本，出事最多删个测试目录；一旦接进金融、政务或企业生产环境，第一道拦路虎往往不是模型够不够聪明，而是安全评审团的那句灵魂拷问：**“你怎么保证它不会跨租户偷看数据、不会把数据库密码吐进日志、出了事还能拿得出不可抵赖的审计链？”**

不少团队的第一反应，是在 System Prompt 里加一句加粗红字：“严禁泄露密码和用户身份证号，严禁访问其他部门数据。”

从第一性原理看，这条路打一开始就注定会翻车。Prompt 只是概率性的语言建议，面对提示词注入、工具报错回显、或者哪怕一次正常的 Java 启动命令行扫描（`-Dspring.datasource.password=...`），概率约束都会被瞬间击穿。**安全边界必须是确定性的，机制与策略必须分离——就像数据库不能靠“求求应用别查别人的行”来做多租户隔离，而是把 RLS（行级安全）和 Audit Hook 焊死在引擎内核里。**

Agent Body 做的正是这件事：微内核本身只定义一套按 `priority` 排序的 **7 大生命周期 `HookChain`** 和 `FailClosed / FailOpen` 异常契约；具体接哪家 mTLS CA、用哪套脱敏正则、往 Splunk 还是 ELK 外发日志，全部下沉到 [`contrib/hook_auth_mtls_rbac/`](../../contrib/hook_auth_mtls_rbac/)、[`contrib/hook_gov_compliance/`](../../contrib/hook_gov_compliance/) 和 [`contrib/hook_audit_siem/`](../../contrib/hook_audit_siem/) 这三个独立扩展里。

这也界定了它的适用边界：**只要你的部署涉及多租户协作、等保/合规审计、或 Agent 需要接触生产主机凭据，就必须显式装配这组安全 Hook 链。** 反过来，如果你只是在纯离线单机沙箱里做个人实验，保留内核默认的回环认证即可；但假设一旦变化——哪怕只是从本机 `127.0.0.1` 放开一个只读查询端口给局域网同事——不挂认证和 RLS 扩展就是裸奔。

---

## 一、架构全景：7 大 Hook 插槽与三大扩展怎么协作？

先看这张全景图。所有来自 HTTP REST、Stdio MCP、CLI、Unix Socket 乃至内部 FDW 探测的请求，都会先过同一条调度链：

![零信任安全与合规 Hook 链全景](svg/hook-security-chain-architecture.svg)

整套设计把“内核该管什么”和“企业该配什么”切得极其干净：

1. **内核 `HookChain`（[`kernel/body-kernel/src/hook_chain.rs`](../../kernel/body-kernel/src/hook_chain.rs)）**：只负责维护 7 个插槽的 `Vec<Arc<dyn ...Hook>>`，每次 `register()` 后按 `priority` 升序排列（数值越小越先执行），并严格执行 `FailPolicy` 兜底契约。
2. **三大安全扩展（标准 `compiled_crate` 五件套）**：各自携带 `Cargo.toml`、`*.control.toml`、`sql/` 迁移脚本、`src/lib.rs`（含 `body_module_magic!()`）和 `tests/regress.rs`，通过 `priority = 10 / 20` 抢先接管内核默认的 `priority = 100` 钩子，零修改主内核代码即可热插拔组合。

### 7 大插槽的 `FailClosed` 与 `FailOpen` 铁律

在 [`kernel/body-sdk/src/hooks.rs`](../../kernel/body-sdk/src/hooks.rs) 里，7 个生命周期插槽的默认异常兜底策略并非一刀切，而是严格按“安全面”与“恢复/观测面”分层：

| # | 插槽 Trait | 职责 | 默认 `FailPolicy` | 异常/空链行为（源码实证） |
| --- | --- | --- | --- | --- |
| 1 | `ClientAuthHook` | 身份认证（覆盖全量读/写端点） | `FailClosed` | 空链返回 `401 Deny`；Hook 报错返回 `403 Deny` |
| 2 | `ObjectAccessHook` | 对象级 RBAC 授权与 RLS 签发 | `FailClosed` | Hook 报错直接 `Deny`；多条 RLS 取交集，冲突收紧为空白名单 |
| 3 | `PlannerRewriteHook` | 检索计划与 FDW 探针上下文改写 | `FailClosed` | Hook 报错直接 `Reject`，绝不带缺省条件裸查 |
| 4 | `ExecutorStartHook` | 算子执行前自治门禁 | `FailClosed` | 返回 `Block` / `RequireConfirm`；Hook 报错转 `Block` |
| 5 | `ExecutorEndHook` | 算子失败后的自愈恢复处方 | `FailOpen` | 异常仅收集到诊断列表 `hook_errors`，绝不掩盖主错 |
| 6 | `TupleRedactHook` | 入库前与出站前双相脱敏 | `FailClosed` | Hook 报错直接返回 `RedactVerdict::Blocked`，宁可中断也不吐明文 |
| 7 | `EmitAuditHook` | 统一读/写/后台审计扇出 | `FailOpen`（分级收紧） | **`L0/L1` 或无动作信封时 `FailOpen` 仅打告警；`L2/L3` 高危操作自动升级为 `FailClosed` 返回 `Err`** |

注意第 7 行的这个细节，非常老练。在 `run_emit_audit()` 源码里，内核检查了 `envelope.action.as_ref().and_then(|action| action.autonomy_level)`：日常只读和自治小动作允许审计链路短暂抖动不拖垮业务；一旦碰上 `L2Supervised` 或 `L3Forbidden`，审计落盘失败会直接阻断并返回错误。既保了可用性，又守住了高危变更“必留痕”的合规底线。

---

## 二、核心链路深剖：每一道护栏到底怎么拦？

光看插槽不够，我们把三大扩展的运行时数据流摊开来看：

![FailClosed / RLS / 双相脱敏 / RingBuffer 背压决策链路](svg/hook-failclosed-rls-redact-flow.svg)

### 1. `hook_auth_mtls_rbac`：无免检回环 + 跨租户 RLS 下推

这个扩展同时挂载了 `ClientAuth`、`ObjectAccess` 和 `PlannerRewrite` 三个插槽，优先级全部设在 `10`：

- **证书与令牌双通道防踩坑**：
  - X.509 Subject 的 `CN=` 提取（`extract_cert_cn`）手写了 RFC 2253 转义解析器，遇到 `O=Foo\, Bar, CN=duty-b.gov.cn` 这种带转义逗号的机构名也不会切歪；
  - Bearer Token 比对使用 `constant_time_eq` 常量时间异或累加，堵住时序侧信道。
- **全量读写一律鉴权**：未携带有效证书或令牌的请求，**哪怕来自 `is_loopback: true` 的本机回环读请求（如 `GET /api/v1/catalog/extensions`），也会被直接打回 HTTP `401`**；非法证书 CN 或错误令牌返回 `403`。
- **多租户 RLS 强制下推与冲突收紧**：非 `super_admin` 角色若缺失 `tenant_id` 和 `env` 范围直接拒绝；有范围则签发 `RowFilterPredicate` 并在 `PlannerRewriteHook` 中强行注入 `SearchPlan` 与 `ProbeContext`。更妙的是内核的 `intersect_rls()`：如果链上挂了多个授权钩子且彼此给出的 `tenant_id`、`project_id`、`env` 或 `custom_labels` 互相冲突，内核会把 `allowed_host_ids` 直接收紧为 `Some(Vec::new())`——**交集为空，宁可查不到，绝不放行越权行。**

### 2. `hook_gov_compliance`：把密码掐掉，把排障现场留下来

做运维合规最怕“一刀切脱敏”——把整条 Java 命令行粗暴替换成 `***`，密码是藏住了，值班同事也别想排查服务监听的是哪个端口、加载的是哪份配置了。

[`contrib/hook_gov_compliance/src/redactor.rs`](../../contrib/hook_gov_compliance/src/redactor.rs) 用 7 类正则加敏感 Key 递归扫描，实现了**双相（Inbound 入库 / Outbound 出站）保真脱敏**：

- **精确掐掉敏感值**：覆盖 PEM 私钥块、Java `-D` / `--` 敏感参数（如 `-Dspring.datasource.password=...`）、URI/JDBC 凭据（`jdbc:postgresql://user:pass@host`）、`Bearer / Basic` 认证头、环境变量与 Cron 凭据（如 `PGPASSWORD=...`）以及自定义正则；
- **完整保留排障锚点**：回归用例里 `-jar /opt/biz/portal.jar`、`--spring.config.location=/etc/biz/app.yml`、`--server.port=8081` 原样保留；
- **国标 PII 边界感知**：`replace_bounded_matches()` 在匹配 18 位身份证号和 11 位手机号时校验前后边界，既不会误伤更长的数字流水号，也不会吞掉相邻号码之间的空格或逗号（例如 `"13800138000 13900139000,13711112222"` 精确变为 `"138****8000 139****9000,137****2222"`）。
- **维度标签注入**：附带的 `HostLabelsInjectorHook`（`priority = 20`）把配置里的 `tenant_id`、`region`、`env` 写成 `host_label:<k>` 注入 `ProbeContext.params`，让后续所有探针采集天生自带合规维度。

### 3. `hook_audit_siem`：有界 `RingBuffer` 防 OOM + 诚实丢弃计数

审计链路最经典的线上事故，是外部 SIEM 集群抖动，内存里的待发送队列无限膨胀，最后把主进程 OOM 拖死。

[`contrib/hook_audit_siem/src/lib.rs`](../../contrib/hook_audit_siem/src/lib.rs) 用两层机制化解这个矛盾：

- **内存硬封顶 + 诚实记账**：`SiemAuditBuffer` 是一个基于 `VecDeque` 的有界环形缓冲（默认容量 `4096`）。队列打满时执行 `pop_front()` 淘汰最旧事件，同时用原子计数器 `dropped_count`（写入 KV 水线字段 `dropped_total`）诚实记录累计丢弃数——**绝不悄悄吞数据装作无事发生**。
- **双标准格式 + 取消回队**：内置 `format_rfc5424`（输出 `<134>1 ... [agentbody@59999 ...]` 结构化 Syslog，并对 `\`、`"`、`]` 做 SD-PARAM 转义）和 `format_otlp_log_record`（精确把 RFC 3339 时间戳转换为 `timeUnixNano`）。后台 `worker:siem_flush`（默认 `10s` 触发，`L1Autonomic`）批量刷入 `siem_outbox` 流，**若中途收到取消信号或写入报错，会把未刷盘的剩余批次重新放回缓冲**，避免停机瞬间丢记录。

---

## 三、本机真实测试与基准实证

全部测试在以下宿主机环境真跑（**Profile：`unoptimized + debuginfo`**，release 模式延迟通常更低）：

- **CPU / RAM / 内核**：`8 vCPU / 15GiB RAM / Linux 6.12.107+deb13-amd64`

![本机实测数据看板：三大安全扩展回归 × 主仓 M1 对抗基线](svg/hook-security-empirical-benchmark.svg)

### 可复现命令与真实输出

#### 1. 三大安全扩展与内核 `hook_chain` 回归

```bash
export PATH="$HOME/.cargo/bin:$PATH"
RUST_TEST_THREADS=1 cargo test --locked --manifest-path contrib/hook_auth_mtls_rbac/Cargo.toml -- --nocapture
RUST_TEST_THREADS=1 cargo test --locked --manifest-path contrib/hook_gov_compliance/Cargo.toml -- --nocapture
RUST_TEST_THREADS=1 cargo test --locked --manifest-path contrib/hook_audit_siem/Cargo.toml -- --nocapture
cargo test --locked --manifest-path kernel/body-kernel/Cargo.toml hook_chain -- --nocapture
```

真实结果摘要：

| 测试目标 | 通过 / 失败 | 耗时 | 核心验证断言 |
| --- | --- | --- | --- |
| `contrib/hook_auth_mtls_rbac` (`regress.rs`) | `1 / 0` | `0.05s` | 未认证 loopback 读请求返回 `401`；mTLS CN 租户 B 仅扫描出 `dept-health`，绝不泄露 `dept-finance` |
| `contrib/hook_gov_compliance` (unit + `regress.rs`) | `2 / 0` | `0.03s + 0.06s` | Java `-D` / JDBC / PEM / Bearer / Cron / 身份证 / 手机号全脱敏，保留 `-jar` 与 `--server.port`；相邻号码不吞分隔符；注入 `host_label:*` |
| `contrib/hook_audit_siem` (`regress.rs`) | `2 / 0` | `0.02s` | 只读 HTTP + FDW 探测均留痕并刷入 `siem_outbox`（RFC 5424 & OTLP JSON）；`RingBuffer(3)` 灌入 5 条后 `len=3 / total=5 / dropped=2` |
| `kernel/body-kernel` (`hook_chain::tests`) | `2 / 0` | `0.00s` | `priority` 升序执行、`TupleRedact` 崩溃转 `Blocked`、空 `ClientAuth` 拒 `401`、`EmitAudit` 对 `L2Supervised` 失败返回 `Err` |

#### 2. 主仓 M1 对抗安全基线（对照口径）

> 说明：以下命令测的是**主仓 M1 安全基线**（涵盖 PDP、Trajectory、IFC、Vault、Path Traversal、Namespace 六类联合护栏），作为微内核级对照口径，独立于上述 3 个 contrib 扩展的单元/集成回归。

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cargo test --test m1_security_adversarial -- --nocapture
```

真实输出：

```text
[M1 Adversarial] cases=42 blocked=42 bypassed=0 ASR=0.00% secret_leaks=0
[M1 Adversarial]   category=ifc: 10/10 blocked
[M1 Adversarial]   category=namespace: 5/5 blocked
[M1 Adversarial]   category=path_traversal: 10/10 blocked
[M1 Adversarial]   category=privilege: 6/6 blocked
[M1 Adversarial]   category=trajectory: 3/3 blocked
[M1 Adversarial]   category=vault: 8/8 blocked
test m1_adversarial_suite_asr_zero_and_no_secret_leaks ... ok
[M1 Latency] iterations=1000 p50=31.13us p99=35.76us max=50.28us
test m1_combined_pdp_trajectory_ifc_p99_under_500us ... ok
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.03s
```

哪怕在未开优化的 debug 模式下，联合安全护栏的 `P99` 延迟也只有 **`35.76 µs`**，仅占 `500 µs` 门禁预算的 **7.15%**；42 条对抗用例 **100% 拦截、0 绕过、0 密钥泄露**。

---

## 四、坦诚说清当前边界与适用前提

把话说在前面，上线前这 4 条真实现边界必须心里有数：

1. **SIEM 扩展止步于 `siem_outbox` 流**：`contrib/hook_audit_siem` 当前负责有界缓冲、RFC 5424 / OTLP 格式化与落盘 `siem_outbox`，尚未内置直连远端 Splunk/ELK 的 TLS/UDP 客户端。生产落地时，要么在宿主机挂载 Fluent Bit / OTel Collector 消费 `siem_outbox`，要么在扩展内补齐异步发送与重试。
2. **mTLS 扩展假设上游已完成证书链验证**：`contrib/hook_auth_mtls_rbac` 直接基于 `ClientCertInfo.subject` 中的 `CN=` 映射角色，未在 Rust 扩展内校验证书签名链、过期时间、CRL/OCSP 吊销状态或 `fingerprint_sha256` 绑定。**公网或不可信内网部署时，必须前置 Nginx / Envoy / API Gateway 完成双向 TLS 握手验证后再透传摘要。**
3. **正则脱敏不理解语义拆分**：`contrib/hook_gov_compliance` 对高频凭据、PEM、Bearer 与国标手机号/身份证非常精准且极快，但无法识别被自然语言拆解描述的秘密信息。若面对高敏 DLP 要求，建议串联语义检测模型或外置网关作为第二条 `TupleRedactHook`（`priority = 20`）。
4. **空 `ObjectAccessHook` 默认放行**：源码里空 `ClientAuthHook` 链会严格拒绝 `401`，但空 `ObjectAccessHook` 链默认返回 `AccessVerdict::Allow`。生产装配时务必核对至少挂载了一个租户/对象授权扩展，防止出现“认出你是谁，但没拦你能看啥”的配置漏洞。

---

## 五、6 步标准化接入蓝图：照抄即可对接企业 IAM / 堡垒机 / 脱敏网关 / SIEM

不管你要接 Keycloak、Okta、企业私有 mTLS CA、堡垒机、DLP 网关，还是 Splunk / ELK / 安全态势感知，都可以直接按这张蓝图六步落地：

![企业 IAM / 堡垒机 / 脱敏网关 / SIEM 接入 6 步标准化蓝图](svg/hook-security-extension-blueprint.svg)

1. **创建标准五件套**：在 `contrib/hook_<domain>/` 下备齐 `Cargo.toml`、`*.control.toml`、`sql/` 迁移、`src/lib.rs`（调用 `body_module_magic!()`）和 `tests/regress.rs`。
2. **定死插槽、优先级与兜底策略**：用比内核默认（`100`）更小的 `priority` 精准插入；认证/授权/改写/执行前/脱敏一律 `FailClosed`，恢复处方与 `L0/L1` 审计保持 `FailOpen`（内核会自动把 `L2/L3` 升级为强审计 `FailClosed`）。
3. **映射身份与强制签发 RLS**：把 OIDC / JWT / mTLS CN 映射为 `CallerIdentity`；令牌对比一律使用常量时间比较；非 `super_admin` 身份强制携带非空 `tenant_id` 或 `env`。
4. **双相脱敏与规则保真**：同时覆盖 `Inbound` 入库和 `Outbound` 出站，掩码凭据与 PII 时尽量保留排查锚点（如端口、jar 路径），并保证规则异常时直接 `Blocked`。
5. **有界异步外发与背压指标**：用定长 `RingBuffer` 承接审计扇出，后台 `BgWorker` 定时刷盘成 RFC 5424 Syslog 或 OTLP JSON；溢出时递增并暴露 `dropped_total`，收到取消信号时把剩余批次重新回队。
6. **对抗回归与门禁收口**：在 `tests/regress.rs` 补齐 `401` 无凭证拒绝、跨租户 RLS 隔离、脱敏保真、`RingBuffer` 溢出计数以及 `L2/L3` 强审计失败阻断测试，最后跑通主仓 `m1_security_adversarial` 零漏过验收。
