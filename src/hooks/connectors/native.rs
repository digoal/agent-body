//! 原生 Hook 连接器（`NativeHookConnector` · RFC 24 / v1.4 B1）
//!
//! 将既有 5 家原生 Hook 客户端（`Agy` / `Claude` / `Cursor` / `Codex` / `Hermes`）
//! 无损适配至 [`BrainConnector`] 契约，只负责协议翻译与声明式能力矩阵输出。

use anyhow::Result;
use serde_json::{json, Value};

use crate::body::{agent_identity, IdentityConfig};
use crate::hooks::bridge_clients::{
    normalize_incoming_payload, payload_agent_identity, BridgeClient,
};
use crate::hooks::bus::{
    BrainConnector, BusInvocation, BusPrimitive, BusVerdict, ClientCapabilityProfile,
};

use super::native_render::render_outgoing_response;

/// 面向原生 Hook 协议的通用 [`BrainConnector`] 实现
#[derive(Debug, Clone)]
pub struct NativeHookConnector {
    client: BridgeClient,
    event: String,
    identity_cfg: IdentityConfig,
    profile_override: Option<ClientCapabilityProfile>,
}

impl NativeHookConnector {
    pub fn new(client: BridgeClient, event: impl Into<String>) -> Self {
        Self {
            client,
            event: event.into(),
            identity_cfg: IdentityConfig::default(),
            profile_override: None,
        }
    }

    pub fn with_identity_config(mut self, cfg: IdentityConfig) -> Self {
        self.identity_cfg = cfg;
        self
    }

    pub fn with_capability_profile(mut self, profile: ClientCapabilityProfile) -> Self {
        self.profile_override = Some(profile);
        self
    }

    pub fn client(&self) -> BridgeClient {
        self.client
    }

    pub fn event(&self) -> &str {
        &self.event
    }
}

impl BrainConnector for NativeHookConnector {
    fn capability_profile(&self) -> ClientCapabilityProfile {
        self.profile_override
            .clone()
            .unwrap_or_else(|| ClientCapabilityProfile::for_bridge_client(self.client))
    }

    fn decode(&self, raw: &Value) -> Result<BusInvocation> {
        let normalized = normalize_incoming_payload(self.client, &self.event, raw);
        let existing_id = payload_agent_identity(&normalized);
        let identity = if existing_id.is_anonymous() {
            let cwd = normalized.get("cwd").and_then(|v| v.as_str()).unwrap_or("");
            let sid = normalized
                .get("conversationId")
                .or_else(|| normalized.get("session_id"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            agent_identity::resolve_local(&self.identity_cfg, self.client.as_str(), cwd, sid)
        } else {
            existing_id
        };

        let primitive = BusPrimitive::from_hook_event(&self.event);
        let target = normalized
            .get("toolCall")
            .and_then(|tc| tc.get("name"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&self.event)
            .to_string();
        let trace_id = normalized
            .get("conversationId")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("hook-trace")
            .to_string();
        let capability = format!("hook.{}.{}", self.client.as_str(), target);

        Ok(BusInvocation::new(
            trace_id,
            capability,
            identity,
            self.capability_profile(),
            primitive,
            target,
            normalized,
        ))
    }

    fn encode(&self, verdict: &BusVerdict) -> Result<Value> {
        let canonical = verdict.to_canonical_hook_json();
        let empty = json!({});
        Ok(render_outgoing_response(
            self.client,
            &self.event,
            &canonical,
            &empty,
            &empty,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::bus::EnforcementTier;

    #[test]
    fn test_native_connector_decode_and_encode_all_five_clients() {
        let cases = [
            (
                BridgeClient::Agy,
                json!({ "conversationId": "agy-1", "cwd": "/repo", "toolCall": { "name": "run_command", "args": { "CommandLine": "ls" } } }),
                EnforcementTier::ActiveEnforced,
            ),
            (
                BridgeClient::Claude,
                json!({ "session_id": "cl-1", "cwd": "/repo", "tool_name": "Bash", "tool_input": { "command": "ls" } }),
                EnforcementTier::ActiveEnforced,
            ),
            (
                BridgeClient::Cursor,
                json!({ "conversation_id": "cu-1", "workspace_roots": ["/repo"], "command": "ls" }),
                EnforcementTier::ActiveEnforced,
            ),
            (
                BridgeClient::Codex,
                json!({ "thread_id": "cx-1", "cwd": "/repo", "tool_name": "Bash", "arguments": "{\"command\":\"ls\"}" }),
                EnforcementTier::SoftRulesOnly,
            ),
            (
                BridgeClient::Hermes,
                json!({ "conversationId": "hm-1", "cwd": "/repo", "tool_name": "run_command", "args": { "command": "ls" } }),
                EnforcementTier::ActiveEnforced,
            ),
        ];

        for (client, raw, expected_tier) in cases {
            let conn = NativeHookConnector::new(client, "pre_tool");
            assert_eq!(conn.capability_profile().enforcement_tier(), expected_tier);

            let inv = conn.decode(&raw).unwrap();
            assert!(inv.envelope.validate().is_ok());
            assert_eq!(inv.primitive, BusPrimitive::Guard);
            assert_eq!(inv.target, "run_command");
            assert_eq!(inv.identity.client, client.as_str());

            let deny = BusVerdict::Deny {
                code: "PDP_DENY".to_string(),
                reason: "blocked by test".to_string(),
                recovery_hint: "use safe command".to_string(),
            };
            let encoded_deny = conn.encode(&deny).unwrap();
            match client {
                BridgeClient::Claude => {
                    assert_eq!(encoded_deny["hookSpecificOutput"]["permissionDecision"], "deny");
                }
                BridgeClient::Cursor => {
                    assert_eq!(encoded_deny["permission"], "deny");
                }
                BridgeClient::Agy | BridgeClient::Codex | BridgeClient::Hermes => {
                    assert_eq!(encoded_deny["decision"], "deny");
                }
            }

            let allow = BusVerdict::Allow {
                annotations: Vec::new(),
            };
            let encoded_allow = conn.encode(&allow).unwrap();
            assert!(encoded_allow.is_object());

            let annotate = BusVerdict::Annotate {
                context_patch: "hello context".to_string(),
            };
            let session_conn = NativeHookConnector::new(client, "session_start");
            let encoded_note = session_conn.encode(&annotate).unwrap();
            match client {
                BridgeClient::Claude => {
                    assert_eq!(
                        encoded_note["hookSpecificOutput"]["additionalContext"],
                        "hello context"
                    );
                }
                BridgeClient::Cursor => {
                    assert_eq!(encoded_note["agentMessage"], "hello context");
                }
                BridgeClient::Codex | BridgeClient::Hermes => {
                    assert_eq!(encoded_note["additional_context"], "hello context");
                }
                BridgeClient::Agy => {
                    assert_eq!(
                        encoded_note["injectSteps"][0]["systemMessage"]["systemMessage"],
                        "hello context"
                    );
                }
            }
        }
    }
}
