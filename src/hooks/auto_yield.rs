//! Hooks A 层自动让位协议 (`AGENT_BODY_YIELD_A_LAYER`)
//!
//! 当宿主客户端或新模型原生具备强上下文管理能力时，允许按客户端/模型/功能粒度
//! 优雅让出 A 层（Token 守卫、ReadLedger 去重、输出蒸馏），同时**绝对 fail-closed
//! 保留 B/C 层安全红线**（`shell_guard`、敏感路径 `~/.ssh/` / `.env` / 凭证拦截、
//! 写入/审计防护、交接胶囊与跨会话状态防护）。
//!
//! 支持逗号分隔语法（忽略大小写与空白）：
//! - `all`：让出全部 3 个 A 层开关（`token_guard`、`read_ledger`、`distill`）；
//! - 单项功能：`token_guard`、`read_ledger`、`distill`；
//! - 客户端粒度：`claude`、`agy`、`codex`、`cursor`、`hermes`（匹配时让出全部 3 个 A 层开关）；
//! - `客户端:功能`：如 `claude:read_ledger`、`claude:distill`、`agy:token_guard`；
//! - `客户端:模型`：如 `agy:gemini-2.5-pro`（匹配时让出全部 3 个 A 层开关）；
//! - `客户端:模型:功能`：如 `agy:gemini-2.5-pro:distill`。
//!
//! 任何未知 token 或不匹配的客户端/模型均按 fail-closed 忽略，绝不影响安全红线。

/// 环境变量名：A 层自动让位配置
pub const ENV_YIELD_A_LAYER: &str = "AGENT_BODY_YIELD_A_LAYER";

/// A 层自动让位决策结果（仅覆盖三个 A 层优化开关，绝不包含 B/C 层安全红线）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutoYieldDecision {
    pub yield_token_guard: bool,
    pub yield_read_ledger: bool,
    pub yield_distill: bool,
    pub reason: Option<String>,
}

impl AutoYieldDecision {
    /// 是否至少让出了一个 A 层功能开关
    pub fn yields_any(&self) -> bool {
        self.yield_token_guard || self.yield_read_ledger || self.yield_distill
    }

    fn apply_feature(&mut self, feature: &str) -> bool {
        match feature {
            "token_guard" | "tokenguard" => {
                self.yield_token_guard = true;
                true
            }
            "read_ledger" | "readledger" => {
                self.yield_read_ledger = true;
                true
            }
            "distill" => {
                self.yield_distill = true;
                true
            }
            "all" | "*" => {
                self.yield_token_guard = true;
                self.yield_read_ledger = true;
                self.yield_distill = true;
                true
            }
            _ => false,
        }
    }

    fn apply_all_a_layer(&mut self) {
        self.yield_token_guard = true;
        self.yield_read_ledger = true;
        self.yield_distill = true;
    }
}

fn normalize_client(raw: &str) -> &str {
    match raw {
        "claude-code" | "claudecode" => "claude",
        "antigravity" => "agy",
        "openai-codex" => "codex",
        "hermes-agent" => "hermes",
        other => other,
    }
}

fn is_known_client(name: &str) -> bool {
    matches!(
        normalize_client(name),
        "claude" | "agy" | "codex" | "cursor" | "hermes"
    )
}

fn is_known_feature(name: &str) -> bool {
    matches!(
        name,
        "token_guard" | "tokenguard" | "read_ledger" | "readledger" | "distill" | "all" | "*"
    )
}

/// 纯函数解析 `AGENT_BODY_YIELD_A_LAYER` 规则（无环境变量竞态，便于隔离单测）。
pub fn evaluate_auto_yield(
    raw_spec: Option<&str>,
    client: &str,
    model: Option<&str>,
) -> AutoYieldDecision {
    let mut decision = AutoYieldDecision::default();
    let Some(spec) = raw_spec else {
        return decision;
    };
    let client_owned = client.trim().to_ascii_lowercase();
    let client_key = normalize_client(&client_owned);
    let model_key = model
        .map(|m| m.trim().to_ascii_lowercase())
        .filter(|m| !m.is_empty());

    let mut matched_tokens: Vec<String> = Vec::new();
    for raw_tok in spec.split(',') {
        let tok = raw_tok.trim().to_ascii_lowercase();
        if tok.is_empty() {
            continue;
        }
        let parts: Vec<&str> = tok.split(':').map(str::trim).collect();
        let matched = match parts.as_slice() {
            [single] => {
                if *single == "all" {
                    decision.apply_all_a_layer();
                    true
                } else if decision.apply_feature(single) {
                    true
                } else if is_known_client(single) && normalize_client(single) == client_key {
                    decision.apply_all_a_layer();
                    true
                } else {
                    false
                }
            }
            [c, second] => {
                if !is_known_client(c) || normalize_client(c) != client_key || second.is_empty() {
                    false
                } else if is_known_feature(second) {
                    decision.apply_feature(second)
                } else if model_key.as_deref() == Some(*second) {
                    decision.apply_all_a_layer();
                    true
                } else {
                    false
                }
            }
            [c, m, feat]
                if is_known_client(c)
                    && normalize_client(c) == client_key
                    && !m.is_empty()
                    && model_key.as_deref() == Some(*m)
                    && is_known_feature(feat) =>
            {
                decision.apply_feature(feat)
            }
            _ => false,
        };
        if matched && !matched_tokens.contains(&tok) {
            matched_tokens.push(tok);
        }
    }

    if !matched_tokens.is_empty() {
        decision.reason = Some(format!("yield={}", matched_tokens.join(",")));
    }
    decision
}

/// 读取当前进程环境变量 `AGENT_BODY_YIELD_A_LAYER` 并返回 A 层让位决策。
pub fn current_auto_yield(client: &str, model: Option<&str>) -> AutoYieldDecision {
    let raw = std::env::var(ENV_YIELD_A_LAYER).ok();
    evaluate_auto_yield(raw.as_deref(), client, model)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_empty_or_none_does_not_yield() {
        assert_eq!(
            evaluate_auto_yield(None, "claude", None),
            AutoYieldDecision::default()
        );
        assert_eq!(
            evaluate_auto_yield(Some(""), "agy", Some("gemini-2.5-pro")),
            AutoYieldDecision::default()
        );
        assert_eq!(
            evaluate_auto_yield(Some("  ,  "), "codex", None),
            AutoYieldDecision::default()
        );
    }

    #[test]
    fn wildcard_all_yields_only_a_layer_flags() {
        let d = evaluate_auto_yield(Some("all"), "claude", None);
        assert!(d.yield_token_guard);
        assert!(d.yield_read_ledger);
        assert!(d.yield_distill);
        assert_eq!(d.reason.as_deref(), Some("yield=all"));
    }

    #[test]
    fn single_feature_tokens_work() {
        let tg = evaluate_auto_yield(Some("token_guard"), "agy", None);
        assert!(tg.yield_token_guard && !tg.yield_read_ledger && !tg.yield_distill);
        assert_eq!(tg.reason.as_deref(), Some("yield=token_guard"));

        let rl = evaluate_auto_yield(Some("read_ledger"), "agy", None);
        assert!(!rl.yield_token_guard && rl.yield_read_ledger && !rl.yield_distill);
        assert_eq!(rl.reason.as_deref(), Some("yield=read_ledger"));

        let ds = evaluate_auto_yield(Some("distill"), "agy", None);
        assert!(!ds.yield_token_guard && !ds.yield_read_ledger && ds.yield_distill);
        assert_eq!(ds.reason.as_deref(), Some("yield=distill"));
    }

    #[test]
    fn client_level_yield_matches_exact_client_and_aliases() {
        let matched = evaluate_auto_yield(Some("claude"), "claude", None);
        assert!(matched.yield_token_guard && matched.yield_read_ledger && matched.yield_distill);
        assert_eq!(matched.reason.as_deref(), Some("yield=claude"));

        let alias = evaluate_auto_yield(Some("claude-code"), "claude", None);
        assert!(alias.yields_any());

        let other = evaluate_auto_yield(Some("claude"), "agy", None);
        assert!(!other.yields_any());
        assert_eq!(other.reason, None);
    }

    #[test]
    fn client_feature_combinations_work() {
        let d = evaluate_auto_yield(Some("claude:read_ledger, claude:distill"), "claude", None);
        assert!(!d.yield_token_guard);
        assert!(d.yield_read_ledger);
        assert!(d.yield_distill);
        assert_eq!(
            d.reason.as_deref(),
            Some("yield=claude:read_ledger,claude:distill")
        );

        let agy = evaluate_auto_yield(Some("agy:token_guard"), "agy", None);
        assert!(agy.yield_token_guard && !agy.yield_read_ledger && !agy.yield_distill);

        let miss = evaluate_auto_yield(Some("claude:read_ledger"), "cursor", None);
        assert!(!miss.yields_any());
    }

    #[test]
    fn client_model_and_client_model_feature_work_case_insensitively() {
        let d = evaluate_auto_yield(
            Some("  AGY:Gemini-2.5-Pro  "),
            "agy",
            Some("gemini-2.5-pro"),
        );
        assert!(d.yield_token_guard && d.yield_read_ledger && d.yield_distill);
        assert_eq!(d.reason.as_deref(), Some("yield=agy:gemini-2.5-pro"));

        let no_model = evaluate_auto_yield(Some("agy:gemini-2.5-pro"), "agy", None);
        assert!(!no_model.yields_any());

        let wrong_model = evaluate_auto_yield(
            Some("agy:gemini-2.5-pro"),
            "agy",
            Some("gemini-2.5-flash"),
        );
        assert!(!wrong_model.yields_any());

        let triple = evaluate_auto_yield(
            Some("agy:gemini-2.5-pro:distill"),
            "agy",
            Some("GEMINI-2.5-PRO"),
        );
        assert!(!triple.yield_token_guard && !triple.yield_read_ledger && triple.yield_distill);
        assert_eq!(
            triple.reason.as_deref(),
            Some("yield=agy:gemini-2.5-pro:distill")
        );
    }

    #[test]
    fn unknown_and_safety_redline_tokens_are_ignored() {
        let d = evaluate_auto_yield(
            Some("shell_guard, sensitive_path, unknown_client:read_ledger, a:b:c:d"),
            "claude",
            Some("claude-sonnet-4-5"),
        );
        assert!(!d.yields_any());
        assert_eq!(d.reason, None);
    }
}
