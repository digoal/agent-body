//! Agent 唯一标识 (`AgentIdentity` · Phase 85 / ISSUE #59)
//!
//! 三层身份：`principal`（责任主体，外部给定，仅存引用）→ `agent_id`（数字员工，稳定派生）→ `session_id`（一次运行，临时）。
//!
//! 默认派生：`agt-<16hex> = sha256("agent-body::agent::{body_id}::{client}::{profile}::{workspace}")`。
//! 配置 `[identity].agent_id` 显式覆盖优先。纯函数、零 DB、零 LLM。

use std::cell::RefCell;

use serde::{Deserialize, Serialize};

use crate::benchmark::provenance::sha256_hex;

/// 历史记录与未识别调用方的占位标识
pub const ANONYMOUS_AGENT_ID: &str = "anonymous";

/// 身份配置 `[identity]`
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct IdentityConfig {
    /// 显式 Agent ID 覆盖（空则派生）
    #[serde(default)]
    pub agent_id: String,
    /// 责任主体外部引用（如 OIDC `sub`），只存引用，不做认证
    #[serde(default)]
    pub principal: String,
    /// 档案名（同一客户端多个角色时区分）
    #[serde(default)]
    pub profile: String,
    /// 审计事件 ed25519 签名开关（默认 false 兼容历史无签名链；`agent-body init` 全新初始化默认开启为 true）
    #[serde(default)]
    pub sign: bool,
}

/// 解析后的身份上下文，随入口向下传递
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AgentIdentity {
    pub agent_id: String,
    pub principal: String,
    pub client: String,
    pub session_id: String,
}

impl AgentIdentity {
    /// 匿名身份（兼容旧调用方）
    pub fn anonymous() -> Self {
        Self {
            agent_id: ANONYMOUS_AGENT_ID.to_string(),
            principal: String::new(),
            client: "unknown".to_string(),
            session_id: String::new(),
        }
    }

    pub fn is_anonymous(&self) -> bool {
        self.agent_id == ANONYMOUS_AGENT_ID
    }

    /// 解析身份：配置覆盖 > 派生。`client` 为空视为 `unknown`。
    pub fn resolve(
        cfg: &IdentityConfig,
        body_id: &str,
        client: &str,
        workspace: &str,
        session_id: &str,
    ) -> Self {
        let client = normalize(client, "unknown");
        let agent_id = if !cfg.agent_id.trim().is_empty() {
            cfg.agent_id.trim().to_string()
        } else {
            derive_agent_id(body_id, &client, &cfg.profile, workspace)
        };
        Self {
            agent_id,
            principal: cfg.principal.trim().to_string(),
            client,
            session_id: session_id.trim().to_string(),
        }
    }
}

fn normalize(s: &str, default: &str) -> String {
    let t = s.trim().to_lowercase();
    if t.is_empty() {
        default.to_string()
    } else {
        t
    }
}

/// 确定性派生 `agt-<16hex>`
pub fn derive_agent_id(body_id: &str, client: &str, profile: &str, workspace: &str) -> String {
    let raw = format!(
        "agent-body::agent::{}::{}::{}::{}",
        body_id.trim(),
        normalize(client, "unknown"),
        profile.trim(),
        workspace.trim().trim_end_matches('/')
    );
    let digest = sha256_hex(&raw);
    let short: String = digest.chars().take(16).collect();
    format!("agt-{}", short)
}

thread_local! {
    static CURRENT: RefCell<Option<AgentIdentity>> = const { RefCell::new(None) };
}

/// 线程级身份作用域守卫：Drop 时恢复进入前的身份（可嵌套）
pub struct IdentityScope {
    prev: Option<AgentIdentity>,
}

impl Drop for IdentityScope {
    fn drop(&mut self) {
        let prev = self.prev.take();
        CURRENT.with(|c| *c.borrow_mut() = prev);
    }
}

/// 进入身份作用域；期间该线程内所有 `AuditEventInput::in_agent` 自动带上此身份
pub fn enter(id: AgentIdentity) -> IdentityScope {
    let prev = CURRENT.with(|c| c.borrow_mut().replace(id));
    IdentityScope { prev }
}

/// 当前线程的非匿名身份
pub fn current() -> Option<AgentIdentity> {
    CURRENT.with(|c| c.borrow().clone()).filter(|i| !i.is_anonymous())
}

/// 便捷入口：用本机 `body_id` 解析
pub fn resolve_local(
    cfg: &IdentityConfig,
    client: &str,
    workspace: &str,
    session_id: &str,
) -> AgentIdentity {
    AgentIdentity::resolve(
        cfg,
        &super::manifest::compute_body_id(),
        client,
        workspace,
        session_id,
    )
}

/// 以当前工作目录与指定 client 解析本机身份（用于 CLI/Web 入口进入作用域）
pub fn resolve_for_client(cfg: &IdentityConfig, client: &str) -> AgentIdentity {
    let cwd = std::env::current_dir()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    resolve_local(cfg, client, &cwd, "")
}

/// Web 入口使用的进程级缓存身份配置（避免每请求读配置）
pub fn web_identity() -> AgentIdentity {
    static CFG: std::sync::OnceLock<IdentityConfig> = std::sync::OnceLock::new();
    let cfg = CFG.get_or_init(|| crate::config::Config::load_effective_or_default().identity);
    resolve_for_client(cfg, "web")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derive_is_stable_and_well_formed() {
        let a = derive_agent_id("body-x", "claude", "", "/w/p");
        let b = derive_agent_id("body-x", "Claude ", "", "/w/p/");
        assert_eq!(a, b);
        assert!(a.starts_with("agt-") && a.len() == 4 + 16);
    }

    #[test]
    fn differs_by_client_profile_workspace_body() {
        let base = derive_agent_id("b", "agy", "", "/w");
        assert_ne!(base, derive_agent_id("b", "claude", "", "/w"));
        assert_ne!(base, derive_agent_id("b", "agy", "ops", "/w"));
        assert_ne!(base, derive_agent_id("b", "agy", "", "/w2"));
        assert_ne!(base, derive_agent_id("b2", "agy", "", "/w"));
    }

    #[test]
    fn config_override_wins_and_principal_kept() {
        let cfg = IdentityConfig {
            agent_id: "agt-custom".into(),
            principal: " oidc|u1 ".into(),
            ..Default::default()
        };
        let id = AgentIdentity::resolve(&cfg, "b", "cursor", "/w", "s1");
        assert_eq!(id.agent_id, "agt-custom");
        assert_eq!(id.principal, "oidc|u1");
        assert_eq!(id.client, "cursor");
        assert_eq!(id.session_id, "s1");
    }

    #[test]
    fn scope_nests_and_restores() {
        assert!(current().is_none());
        let a = AgentIdentity::resolve(&IdentityConfig::default(), "b", "agy", "/w", "s1");
        let b = AgentIdentity::resolve(&IdentityConfig::default(), "b", "claude", "/w", "s2");
        {
            let _g1 = enter(a.clone());
            assert_eq!(current().unwrap(), a);
            {
                let _g2 = enter(b.clone());
                assert_eq!(current().unwrap(), b);
            }
            assert_eq!(current().unwrap(), a);
        }
        assert!(current().is_none());
        let _g = enter(AgentIdentity::anonymous());
        assert!(current().is_none());
    }

    #[test]
    fn anonymous_and_empty_client() {
        assert!(AgentIdentity::anonymous().is_anonymous());
        let id = AgentIdentity::resolve(&IdentityConfig::default(), "b", " ", "/w", "");
        assert_eq!(id.client, "unknown");
        assert!(!id.is_anonymous());
    }
}
