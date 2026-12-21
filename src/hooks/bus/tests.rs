use serde_json::json;

use super::*;
use crate::body::AgentIdentity;
use crate::hooks::bridge_clients::BridgeClient;

struct StubMiddleware {
    name: &'static str,
    phase: MiddlewarePhase,
    outcome: MiddlewareOutcome,
}

impl ReflexMiddleware for StubMiddleware {
    fn name(&self) -> &'static str {
        self.name
    }

    fn phase(&self) -> MiddlewarePhase {
        self.phase
    }

    fn handle(&self, _ctx: &mut BusContext, _inv: &BusInvocation) -> MiddlewareOutcome {
        self.outcome.clone()
    }
}

fn sample_invocation(client: BridgeClient) -> BusInvocation {
    BusInvocation::new(
        "trace-001",
        format!("hook.{}.run_command", client.as_str()),
        AgentIdentity {
            agent_id: "agt-0123456789abcdef".to_string(),
            principal: "user:tester".to_string(),
            client: client.as_str().to_string(),
            session_id: "sess-1".to_string(),
        },
        ClientCapabilityProfile::for_bridge_client(client),
        BusPrimitive::Guard,
        "run_command",
        json!({ "cwd": "/tmp/ws", "toolCall": { "name": "run_command", "args": { "command": "ls" } } }),
    )
}

#[test]
fn test_capability_profiles_and_enforcement_tier_transitions() {
    for c in [
        BridgeClient::Agy,
        BridgeClient::Claude,
        BridgeClient::Cursor,
        BridgeClient::Hermes,
    ] {
        let p = ClientCapabilityProfile::for_bridge_client(c);
        assert!(p.native_hook);
        assert!(!p.soft_rules_only);
        assert_eq!(p.enforcement_tier(), EnforcementTier::ActiveEnforced);
        assert_eq!(p.enforcement_tier().as_ledger_str(), "os_pretool_hook");
    }

    let codex = ClientCapabilityProfile::for_bridge_client(BridgeClient::Codex);
    assert!(!codex.native_hook);
    assert!(codex.soft_rules_only);
    assert_eq!(codex.enforcement_tier(), EnforcementTier::SoftRulesOnly);
    assert_eq!(codex.enforcement_tier().as_ledger_str(), "soft_rules_only");

    let codex_shim = codex.clone().with_shell_shim(true);
    assert!(!codex_shim.soft_rules_only);
    assert_eq!(codex_shim.enforcement_tier(), EnforcementTier::EnforcedViaShim);
    assert_eq!(codex_shim.enforcement_tier().as_ledger_str(), "enforced_via_shim");

    let codex_gw = codex_shim.with_mcp_gateway(true);
    assert!(!codex_gw.soft_rules_only);
    assert_eq!(codex_gw.enforcement_tier(), EnforcementTier::ActiveEnforced);

    let git = ClientCapabilityProfile::for_client_id("git");
    assert!(git.git_hook);
    assert!(!git.soft_rules_only);
    assert_eq!(git.enforcement_tier(), EnforcementTier::EnforcedViaShim);

    let unknown = ClientCapabilityProfile::for_client_id("custom-client");
    assert!(unknown.soft_rules_only);
    assert_eq!(unknown.enforcement_tier(), EnforcementTier::SoftRulesOnly);
    assert_eq!(unknown.client_id, "custom-client");
}

#[test]
fn test_capability_negotiator_recommendations() {
    let codex = ClientCapabilityProfile::for_client_id("openai-codex");
    let neg_codex = CapabilityNegotiator::negotiate(&codex);
    assert_eq!(neg_codex.enforcement_tier, EnforcementTier::SoftRulesOnly);
    assert!(neg_codex.active_layers.is_empty());
    assert_eq!(
        neg_codex.recommended_upgrades,
        vec!["mcp_gateway", "shell_shim"]
    );

    let claude = ClientCapabilityProfile::for_client_id("claude-code");
    let neg_claude = CapabilityNegotiator::negotiate(&claude);
    assert_eq!(neg_claude.enforcement_tier, EnforcementTier::ActiveEnforced);
    assert_eq!(neg_claude.active_layers, vec!["native_hook"]);
    assert_eq!(neg_claude.recommended_upgrades, vec!["mcp_gateway"]);

    let hardened = codex.with_shell_shim(true).with_mcp_gateway(true);
    let neg_hardened = CapabilityNegotiator::negotiate(&hardened);
    assert_eq!(neg_hardened.enforcement_tier, EnforcementTier::ActiveEnforced);
    assert_eq!(neg_hardened.active_layers, vec!["mcp_gateway", "shell_shim"]);
    assert!(neg_hardened.recommended_upgrades.is_empty());
}

#[test]
fn test_bus_invocation_envelope_validation_and_verdict_round_trip() {
    let inv = sample_invocation(BridgeClient::Claude);
    assert!(inv.envelope.validate().is_ok());
    assert_eq!(inv.envelope.caller.caller_id, "agt-0123456789abcdef");
    assert_eq!(inv.envelope.caller.project_id.as_deref(), Some("/tmp/ws"));
    assert_eq!(inv.envelope.caller.roles, vec!["active_enforced"]);

    let allow = BusVerdict::Allow {
        annotations: Vec::new(),
    };
    assert_eq!(
        BusVerdict::from_canonical_hook_json(&allow.to_canonical_hook_json()),
        allow
    );

    let rewrite = BusVerdict::Rewrite {
        updated_payload: json!({ "StartLine": 1, "EndLine": 120 }),
        reason: "slice large read".to_string(),
    };
    assert_eq!(
        BusVerdict::from_canonical_hook_json(&rewrite.to_canonical_hook_json()),
        rewrite
    );

    let deny = BusVerdict::Deny {
        code: "PDP_DENY".to_string(),
        reason: "destructive command".to_string(),
        recovery_hint: "use dry-run first".to_string(),
    };
    assert!(deny.is_deny());
    assert_eq!(
        BusVerdict::from_canonical_hook_json(&deny.to_canonical_hook_json()),
        deny
    );

    let annotate = BusVerdict::Annotate {
        context_patch: "remember lock rules".to_string(),
    };
    assert_eq!(
        BusVerdict::from_canonical_hook_json(&annotate.to_canonical_hook_json()),
        annotate
    );
}

#[test]
fn test_reflex_pipeline_phase_ordering_and_short_circuit() {
    let mut pipeline = ReflexPipeline::new();
    // 故意乱序注册：Observe -> Post -> Pre
    pipeline
        .register(StubMiddleware {
            name: "obs_1",
            phase: MiddlewarePhase::Observe,
            outcome: MiddlewareOutcome::Continue,
        })
        .register(StubMiddleware {
            name: "post_1",
            phase: MiddlewarePhase::Post,
            outcome: MiddlewareOutcome::Annotate("post-note".to_string()),
        })
        .register(StubMiddleware {
            name: "pre_1",
            phase: MiddlewarePhase::Pre,
            outcome: MiddlewareOutcome::Annotate("pre-note".to_string()),
        });

    let mut ctx = BusContext::new("pre_tool");
    let res = pipeline.execute(&mut ctx, &sample_invocation(BridgeClient::Agy));
    assert_eq!(res.executed_middlewares, vec!["pre_1", "post_1", "obs_1"]);
    assert_eq!(res.short_circuited_by, None);
    assert_eq!(
        res.verdict,
        BusVerdict::Allow {
            annotations: vec!["pre-note".to_string(), "post-note".to_string()]
        }
    );

    // Pre 截断应跳过后续 Pre 与全部 Post，但仍执行 Observe，且 Observe 无法覆盖 Deny
    let mut sc_pipeline = ReflexPipeline::new();
    sc_pipeline
        .register(StubMiddleware {
            name: "pre_deny",
            phase: MiddlewarePhase::Pre,
            outcome: MiddlewareOutcome::ShortCircuit(BusVerdict::Deny {
                code: "E_DENY".to_string(),
                reason: "blocked".to_string(),
                recovery_hint: "retry safely".to_string(),
            }),
        })
        .register(StubMiddleware {
            name: "pre_after",
            phase: MiddlewarePhase::Pre,
            outcome: MiddlewareOutcome::Continue,
        })
        .register(StubMiddleware {
            name: "post_skip",
            phase: MiddlewarePhase::Post,
            outcome: MiddlewareOutcome::Continue,
        })
        .register(StubMiddleware {
            name: "obs_try_override",
            phase: MiddlewarePhase::Observe,
            outcome: MiddlewareOutcome::ShortCircuit(BusVerdict::Allow {
                annotations: Vec::new(),
            }),
        });

    let mut ctx2 = BusContext::new("pre_tool");
    let res2 = sc_pipeline.execute(&mut ctx2, &sample_invocation(BridgeClient::Cursor));
    assert_eq!(
        res2.executed_middlewares,
        vec!["pre_deny", "obs_try_override"]
    );
    assert_eq!(res2.short_circuited_by, Some("pre_deny"));
    assert!(res2.verdict.is_deny());
    assert!(ctx2
        .trace
        .iter()
        .any(|t| t == "observe_short_circuit_ignored:obs_try_override"));
}
