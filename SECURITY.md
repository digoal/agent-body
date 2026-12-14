# 安全策略 · Security Policy

感谢帮助提升 **Agent Body（Agent 本体）** 的安全性。请务必遵守本策略进行漏洞报告与验证部署。

---

## 1. 受支持版本 · Supported Versions

| 版本系列 | 状态 | 安全维护说明 |
|---|---|---|
| `v1.2.x` | 活跃维护（GA） | 接收全部安全修复、供应链审计更新与发布签名校验 |
| `v1.1.x` | 关键修复支持 | 仅接收高危/严重安全漏洞修复（推荐升级至 `v1.2.x`） |
| `< v1.1.0` | 已停止支持 (EOL) | 不再提供安全补丁 |

---

## 2. 私密漏洞上报 · Reporting a Vulnerability

**请勿**针对未修复的安全漏洞创建公开 GitHub Issue、Discussion 或 Pull Request。

请通过以下受控渠道私密提交报告：

- **首选渠道**：GitHub Private Vulnerability Reporting（[提交 Security Advisory](https://github.com/digoal/agent-body/security/advisories/new)）
- 若仓库当前未开启或无法访问 Security Advisories，可通过 GitHub 仓库维护者公开主页联系提交加密/私密沟通请求（切勿附带未脱敏漏洞细节在公开区）。

### 请在报告中包含

1. 受影响的组件、版本号、Commit SHA 与运行环境（OS / 架构 / 运行模式）；
2. 最小可复现步骤或 PoC（请勿针对非本人授权宿主机进行测试）；
3. 潜在影响评估（权限提升、路径穿越、SSRF、未授权写入、敏感信息泄露等）；
4. 已知的缓解措施或修复建议（如有）。

### 响应目标 SLA

- **确认收到**：72 小时内给出初步受理回执；
- **风险定级与复现**：7 个自然日内确认影响范围、严重程度与修复排期；
- **协同披露**：修复发布并通知升级窗口后，协同报告方发布安全公告并致谢。

---

## 3. 安全架构模型与已知边界

关于部署与运维配置细节，请同步查阅 [INSTALL.md](INSTALL.md)。

1. **最小权限非 root 执行**：
   - 运行与安装均面向普通用户（非 `root`）；Systemd 模板启用 `NoNewPrivileges`、`ProtectSystem` 等最小权限收敛。
2. **默认本地回环与 Fail-Closed 鉴权**：
   - Web 控制面默认仅监听本地回环地址（`127.0.0.1`）；若配置非回环监听且未设置 `AGENT_BODY_WEB_TOKEN`（或 `[web].auth_token`），所有 API 读/写端点、SSE 与 `/metrics` 强制 Fail-Closed 返回 `403 Forbidden`（仅静态首页壳 `/` 可访问），并强制安全头/Origin/Content-Type 校验。
3. **脱敏与不可篡改审计链**：
   - 在持久化至 SQLite / 日志前执行内建密钥与凭据特征脱敏；
   - 关键 L2/L3 动作写入双域审计与基于 Ed25519 / 哈希链的防篡改日志流。
4. **供应链安全与签名发版校验**：
   - 仅允许针对同一 Commit SHA 的全绿 CI（`.github/workflows/ci.yml`）产物晋升发版（`.github/workflows/release.yml`）；
   - 每个正式版本附带逐包 `*.tar.gz.sha256`、CycloneDX SBOM、SLSA 构建溯源（`gh attestation verify`）与 Cosign Keyless OIDC 签名（`cosign verify-blob`），也可通过 `make verify-release`（[scripts/verify_release.py](scripts/verify_release.py)）完成本地验签与完整性核验。
5. **明确非目标（Out of Scope）**：
   - 本项目定位为 **宿主机具身控制底座**，不替代操作系统级容器/微虚机强沙箱（Docker/gVisor/Firecracker）、企业 KMS/Vault 密钥托管服务、或独立企业级 SIEM 平台。任何假设 Agent 在不可信多租户宿主机直接共享特权账号的场景超出设计边界。
