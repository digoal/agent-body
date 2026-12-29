use serde::{Deserialize, Serialize};
use super::defaults::*;

/// MCP Gateway 单个上游第三方 MCP 服务配置 (`[[gateway.upstreams]]`, RFC 24 / v1.4 B2)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayUpstreamConfig {
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub trusted_sha256: String,
    #[serde(default)]
    pub env: std::collections::BTreeMap<String, String>,
}

/// MCP Gateway 边界秘密绑定配置 (`[[gateway.secret_bindings]]`，零明文：仅绑定环境变量名与允许域名/请求头)
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GatewaySecretBindingConfig {
    pub key: String,
    pub env_var: String,
    #[serde(default)]
    pub allowed_domains: Vec<String>,
    #[serde(default)]
    pub allowed_headers: Vec<String>,
}

/// MCP Gateway 聚合代理配置 (`[gateway]`, RFC 24 / v1.4 B2)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatewayConfig {
    #[serde(default)]
    pub enabled: bool,

    #[serde(default = "default_gateway_profile")]
    pub profile: String,

    #[serde(default = "default_gateway_pin_policy")]
    pub pin_policy: String,

    #[serde(default = "default_gateway_timeout_ms")]
    pub timeout_ms: u64,

    #[serde(default = "default_gateway_distill_max_lines")]
    pub distill_max_lines: usize,

    #[serde(default = "default_gateway_distill_max_bytes")]
    pub distill_max_bytes: usize,

    #[serde(default)]
    pub upstreams: Vec<GatewayUpstreamConfig>,

    #[serde(default)]
    pub secret_bindings: Vec<GatewaySecretBindingConfig>,

    /// 挂载的零编译四槽位领域基因包路径列表 (`gene_pack.toml` · RFC 27)
    #[serde(default)]
    pub gene_pack_paths: Vec<String>,
}

impl Default for GatewayConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            profile: default_gateway_profile(),
            pin_policy: default_gateway_pin_policy(),
            timeout_ms: default_gateway_timeout_ms(),
            distill_max_lines: default_gateway_distill_max_lines(),
            distill_max_bytes: default_gateway_distill_max_bytes(),
            upstreams: Vec::new(),
            secret_bindings: Vec::new(),
            gene_pack_paths: Vec::new(),
        }
    }
}

impl GatewayConfig {
    /// 校验 MCP Gateway 档位、钉扎策略、超时与上游命名空间配置
    pub fn validate(&self) -> anyhow::Result<()> {
        match self.profile.trim().to_ascii_lowercase().as_str() {
            "minimal" | "core" | "full" | "all" => {}
            other => anyhow::bail!(
                "未知 gateway.profile: '{}'，仅支持 'minimal' / 'core' / 'full' / 'all'",
                other
            ),
        }
        match self.pin_policy.trim().to_ascii_lowercase().as_str() {
            "fail_closed" | "warn" => {}
            other => anyhow::bail!(
                "未知 gateway.pin_policy: '{}'，仅支持 'fail_closed' / 'warn'",
                other
            ),
        }
        if self.timeout_ms < 100 || self.timeout_ms > 120_000 {
            anyhow::bail!(
                "gateway.timeout_ms ({}) 必须位于 100..=120000 之间",
                self.timeout_ms
            );
        }
        if self.distill_max_lines < 12 || self.distill_max_lines > 5000 {
            anyhow::bail!(
                "gateway.distill_max_lines ({}) 必须位于 12..=5000 之间",
                self.distill_max_lines
            );
        }
        if self.distill_max_bytes < 512 || self.distill_max_bytes > 1_048_576 {
            anyhow::bail!(
                "gateway.distill_max_bytes ({}) 必须位于 512..=1048576 之间",
                self.distill_max_bytes
            );
        }
        let mut seen_names = std::collections::BTreeSet::new();
        for upstream in &self.upstreams {
            let name = upstream.name.trim();
            if name.is_empty() {
                anyhow::bail!("gateway.upstreams[].name 不能为空");
            }
            if name.contains("__") {
                anyhow::bail!(
                    "gateway.upstreams[].name '{}' 不能包含命名空间分隔符 '__'",
                    name
                );
            }
            if !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            {
                anyhow::bail!(
                    "gateway.upstreams[].name '{}' 仅允许 ASCII 字母、数字、'_' 与 '-'",
                    name
                );
            }
            if !seen_names.insert(name.to_string()) {
                anyhow::bail!("gateway.upstreams[].name '{}' 存在重复定义", name);
            }
            if upstream.command.trim().is_empty() {
                anyhow::bail!(
                    "gateway.upstreams['{}'].command 不能为空",
                    name
                );
            }
            let pin = upstream.trusted_sha256.trim();
            if !pin.is_empty() && (pin.len() != 64 || !pin.bytes().all(|b| b.is_ascii_hexdigit())) {
                anyhow::bail!(
                    "gateway.upstreams['{}'].trusted_sha256 必须为空或 64 位十六进制 SHA-256 摘要",
                    name
                );
            }
        }
        let mut seen_secret_keys = std::collections::BTreeSet::new();
        let mut check_vault = crate::body::ifc_vault::BoundarySecretVault::new();
        for binding in &self.secret_bindings {
            let key = binding.key.trim();
            if !seen_secret_keys.insert(key.to_string()) {
                anyhow::bail!("gateway.secret_bindings[].key '{}' 存在重复定义", key);
            }
            let env_var = binding.env_var.trim();
            let valid_env_name = !env_var.is_empty()
                && env_var
                    .bytes()
                    .next()
                    .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
                && env_var
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_');
            if !valid_env_name {
                anyhow::bail!(
                    "gateway.secret_bindings['{}'].env_var '{}' 必须是合法的环境变量名（禁止填入明文密钥）",
                    key,
                    env_var
                );
            }
            check_vault
                .register(crate::body::ifc_vault::SecretBinding::from_env(
                    key,
                    binding.allowed_domains.clone(),
                    binding.allowed_headers.clone(),
                    env_var,
                ))
                .map_err(|e| anyhow::anyhow!("gateway.secret_bindings['{}'] 校验失败: {}", key, e))?;
        }
        let mut seen_pack_paths = std::collections::BTreeSet::new();
        for raw_path in &self.gene_pack_paths {
            let trimmed = raw_path.trim();
            if trimmed.is_empty() {
                anyhow::bail!("gateway.gene_pack_paths[] 不能为空字符串");
            }
            if !seen_pack_paths.insert(trimmed.to_string()) {
                anyhow::bail!("gateway.gene_pack_paths[] '{}' 存在重复配置", trimmed);
            }
        }
        Ok(())
    }
}
