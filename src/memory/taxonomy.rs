//! M2 MemoryRecord v2 four-layer epistemic taxonomy, read-only knowledge bank guard,
//! four-timestamp deterministic validity, and append-only tag/envelope helpers.
//!
//! Zero new DB tables / zero new SPI methods: maps deterministically onto existing
//! `MemoryRecord.tags` and `links` using canonical prefixes.

use serde::{Deserialize, Serialize};

pub const LAYER_TAG_PREFIX: &str = "layer:";
pub const BANK_TAG_PREFIX: &str = "bank:";
pub const TOPIC_TAG_PREFIX: &str = "topic:";
pub const TRACED_FROM_TAG_PREFIX: &str = "traced_from:";
pub const SUPERSEDES_TAG_PREFIX: &str = "supersedes:";
pub const VALID_FROM_TAG_PREFIX: &str = "valid_from:";
pub const VALID_TO_TAG_PREFIX: &str = "valid_to:";
pub const OBSERVED_AT_TAG_PREFIX: &str = "observed_at:";
pub const INVALIDATED_AT_TAG_PREFIX: &str = "invalidated_at:";

/// Four-layer epistemic memory taxonomy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MemoryLayer {
    RawEpisode,
    FactEdge,
    Observation,
    MentalModel,
}

impl MemoryLayer {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::RawEpisode => "raw_episode",
            Self::FactEdge => "fact_edge",
            Self::Observation => "observation",
            Self::MentalModel => "mental_model",
        }
    }

    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "raw_episode" | "rawepisode" | "episode" => Some(Self::RawEpisode),
            "fact_edge" | "factedge" | "fact" => Some(Self::FactEdge),
            "observation" | "obs" => Some(Self::Observation),
            "mental_model" | "mentalmodel" | "model" => Some(Self::MentalModel),
            _ => None,
        }
    }
}

/// Distinguishes mutable agent memory from immutable read-only knowledge banks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum MemoryBankKind {
    #[default]
    MutableMemory,
    ReadOnlyKnowledgeBank,
}

impl MemoryBankKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::MutableMemory => "mutable_memory",
            Self::ReadOnlyKnowledgeBank => "read_only_knowledge_bank",
        }
    }

    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "mutable_memory" | "mutable" => Some(Self::MutableMemory),
            "read_only_knowledge_bank" | "readonly_knowledge_bank" | "read_only" | "readonly" => {
                Some(Self::ReadOnlyKnowledgeBank)
            }
            _ => None,
        }
    }

    /// Rejects any mutation or eviction attempt against a read-only knowledge bank.
    pub fn assert_mutable(&self) -> Result<(), &'static str> {
        match self {
            Self::MutableMemory => Ok(()),
            Self::ReadOnlyKnowledgeBank => {
                Err("READ_ONLY_KNOWLEDGE_BANK: mutation and eviction are forbidden on read-only knowledge banks")
            }
        }
    }
}

/// Structured topic categories for epistemic memory classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MemoryTopic {
    UserPersonalInfo,
    UserPreferences,
    KeyConversationDetails,
    ExplicitInstructions,
}

impl MemoryTopic {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::UserPersonalInfo => "user_personal_info",
            Self::UserPreferences => "user_preferences",
            Self::KeyConversationDetails => "key_conversation_details",
            Self::ExplicitInstructions => "explicit_instructions",
        }
    }

    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "user_personal_info" | "personal_info" => Some(Self::UserPersonalInfo),
            "user_preferences" | "preferences" | "preference" => Some(Self::UserPreferences),
            "key_conversation_details" | "conversation_details" | "details" => {
                Some(Self::KeyConversationDetails)
            }
            "explicit_instructions" | "instructions" | "instruction" => {
                Some(Self::ExplicitInstructions)
            }
            _ => None,
        }
    }
}

/// Deterministic four-timestamp envelope guaranteeing `valid_from` is never empty/null.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FourTimestamps {
    pub valid_from: String,
    pub valid_to: Option<String>,
    pub observed_at: String,
    pub invalidated_at: Option<String>,
}

impl FourTimestamps {
    /// Constructs a `FourTimestamps` value where `valid_from` falls back to `observed_at`
    /// (and `observed_at` falls back to the current UTC RFC3339 host clock if empty).
    pub fn new_deterministic(
        host_now: &str,
        valid_from: Option<&str>,
        valid_to: Option<&str>,
    ) -> Self {
        let observed_at = match host_now.trim() {
            "" => chrono::Utc::now().to_rfc3339(),
            non_empty => non_empty.to_string(),
        };
        let resolved_valid_from = valid_from
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| observed_at.clone());
        let resolved_valid_to = valid_to
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        Self {
            valid_from: resolved_valid_from,
            valid_to: resolved_valid_to,
            observed_at,
            invalidated_at: None,
        }
    }

    /// Marks the record as invalidated at `at_rfc3339` (idempotent; preserves first invalidation).
    pub fn invalidate(&mut self, at_rfc3339: &str) {
        if self.invalidated_at.is_none() {
            let trimmed = at_rfc3339.trim();
            self.invalidated_at = Some(if trimmed.is_empty() {
                chrono::Utc::now().to_rfc3339()
            } else {
                trimmed.to_string()
            });
        }
    }

    /// Evaluates whether this record is valid at instant `at_rfc3339`.
    pub fn is_valid_at(&self, at_rfc3339: &str) -> bool {
        let at_trimmed = at_rfc3339.trim();
        if compare_timestamps(at_trimmed, &self.valid_from).is_lt() {
            return false;
        }
        if let Some(ref vt) = self.valid_to {
            if !compare_timestamps(at_trimmed, vt).is_lt() {
                return false;
            }
        }
        if let Some(ref inv) = self.invalidated_at {
            if !compare_timestamps(at_trimmed, inv).is_lt() {
                return false;
            }
        }
        true
    }
}

fn compare_timestamps(a: &str, b: &str) -> std::cmp::Ordering {
    match (
        chrono::DateTime::parse_from_rfc3339(a),
        chrono::DateTime::parse_from_rfc3339(b),
    ) {
        (Ok(da), Ok(db)) => da.with_timezone(&chrono::Utc).cmp(&db.with_timezone(&chrono::Utc)),
        _ => a.cmp(b),
    }
}

/// Parsed epistemic envelope metadata extracted from `MemoryRecord.tags`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MemoryEnvelopeTags {
    pub layer: Option<MemoryLayer>,
    pub bank: MemoryBankKind,
    pub topic: Option<MemoryTopic>,
    pub traced_from: Vec<String>,
    pub supersedes: Vec<String>,
    pub valid_from: Option<String>,
    pub valid_to: Option<String>,
    pub observed_at: Option<String>,
    pub invalidated_at: Option<String>,
}

pub fn layer_tag(layer: MemoryLayer) -> String {
    format!("{}{}", LAYER_TAG_PREFIX, layer.as_str())
}

pub fn bank_tag(bank: MemoryBankKind) -> String {
    format!("{}{}", BANK_TAG_PREFIX, bank.as_str())
}

pub fn topic_tag(topic: MemoryTopic) -> String {
    format!("{}{}", TOPIC_TAG_PREFIX, topic.as_str())
}

pub fn traced_from_tag(source_id: &str) -> String {
    format!("{}{}", TRACED_FROM_TAG_PREFIX, source_id.trim())
}

pub fn supersedes_tag(target_id: &str) -> String {
    format!("{}{}", SUPERSEDES_TAG_PREFIX, target_id.trim())
}

pub fn timestamp_tags(ts: &FourTimestamps) -> Vec<String> {
    let mut out = vec![
        format!("{}{}", VALID_FROM_TAG_PREFIX, ts.valid_from),
        format!("{}{}", OBSERVED_AT_TAG_PREFIX, ts.observed_at),
    ];
    if let Some(ref vt) = ts.valid_to {
        out.push(format!("{}{}", VALID_TO_TAG_PREFIX, vt));
    }
    if let Some(ref inv) = ts.invalidated_at {
        out.push(format!("{}{}", INVALIDATED_AT_TAG_PREFIX, inv));
    }
    out
}

/// Parses canonical M2 envelope tags from an existing `MemoryRecord.tags` slice.
pub fn parse_memory_envelope_tags(tags: &[String]) -> MemoryEnvelopeTags {
    let mut env = MemoryEnvelopeTags::default();
    for raw in tags {
        let t = raw.trim();
        if let Some(val) = t.strip_prefix(LAYER_TAG_PREFIX) {
            if let Some(parsed) = MemoryLayer::parse_str(val) {
                env.layer = Some(parsed);
            }
        } else if let Some(val) = t.strip_prefix(BANK_TAG_PREFIX) {
            if let Some(parsed) = MemoryBankKind::parse_str(val) {
                env.bank = parsed;
            }
        } else if let Some(val) = t.strip_prefix(TOPIC_TAG_PREFIX) {
            if let Some(parsed) = MemoryTopic::parse_str(val) {
                env.topic = Some(parsed);
            }
        } else if let Some(val) = t.strip_prefix(TRACED_FROM_TAG_PREFIX) {
            if !val.is_empty() && !env.traced_from.iter().any(|x| x == val) {
                env.traced_from.push(val.to_string());
            }
        } else if let Some(val) = t.strip_prefix(SUPERSEDES_TAG_PREFIX) {
            if !val.is_empty() && !env.supersedes.iter().any(|x| x == val) {
                env.supersedes.push(val.to_string());
            }
        } else if let Some(val) = t.strip_prefix(VALID_FROM_TAG_PREFIX) {
            if !val.is_empty() {
                env.valid_from = Some(val.to_string());
            }
        } else if let Some(val) = t.strip_prefix(VALID_TO_TAG_PREFIX) {
            if !val.is_empty() {
                env.valid_to = Some(val.to_string());
            }
        } else if let Some(val) = t.strip_prefix(OBSERVED_AT_TAG_PREFIX) {
            if !val.is_empty() {
                env.observed_at = Some(val.to_string());
            }
        } else if let Some(val) = t.strip_prefix(INVALIDATED_AT_TAG_PREFIX) {
            if !val.is_empty() {
                env.invalidated_at = Some(val.to_string());
            }
        }
    }
    env
}

/// Appends a `supersedes:<target_id>` tag without overwriting existing tags.
pub fn append_supersedes_tag(tags: &mut Vec<String>, target_id: &str) {
    let trimmed = target_id.trim();
    if trimmed.is_empty() {
        return;
    }
    let tag = supersedes_tag(trimmed);
    if !tags.iter().any(|t| t == &tag) {
        tags.push(tag);
    }
}

/// Ensures updates follow append-only semantics and never mutate read-only knowledge banks.
pub fn validate_append_only_update(
    existing_tags: &[String],
    existing_id: &str,
    new_id: &str,
    supersedes_id: Option<&str>,
) -> Result<(), &'static str> {
    let parsed = parse_memory_envelope_tags(existing_tags);
    parsed.bank.assert_mutable()?;
    if existing_id == new_id {
        return Err(
            "APPEND_ONLY_VIOLATION: silent in-place overwrite is forbidden; write a new record with supersedes",
        );
    }
    if supersedes_id.map(str::trim) != Some(existing_id.trim()) {
        return Err(
            "APPEND_ONLY_VIOLATION: replacement record must explicitly declare supersedes=<existing_id>",
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_read_only_bank_rejects_mutation() {
        assert!(MemoryBankKind::MutableMemory.assert_mutable().is_ok());
        assert!(MemoryBankKind::ReadOnlyKnowledgeBank.assert_mutable().is_err());
    }

    #[test]
    fn test_four_timestamps_never_empty_valid_from() {
        let ts = FourTimestamps::new_deterministic("2026-12-20T10:00:00Z", None, None);
        assert_eq!(ts.valid_from, "2026-12-20T10:00:00Z");
        assert_eq!(ts.observed_at, "2026-12-20T10:00:00Z");

        let ts_blank = FourTimestamps::new_deterministic("2026-12-20T10:00:00Z", Some("   "), Some(""));
        assert_eq!(ts_blank.valid_from, "2026-12-20T10:00:00Z");
        assert!(ts_blank.valid_to.is_none());

        let ts_empty_host = FourTimestamps::new_deterministic("", None, None);
        assert!(!ts_empty_host.valid_from.is_empty());
        assert!(!ts_empty_host.observed_at.is_empty());
    }

    #[test]
    fn test_envelope_tag_roundtrip_and_append_only_guard() {
        let ts = FourTimestamps::new_deterministic(
            "2026-12-20T10:00:00Z",
            Some("2026-12-01T00:00:00Z"),
            Some("2027-01-01T00:00:00Z"),
        );
        let mut tags = vec![
            layer_tag(MemoryLayer::FactEdge),
            bank_tag(MemoryBankKind::MutableMemory),
            topic_tag(MemoryTopic::ExplicitInstructions),
            traced_from_tag("ep-001"),
        ];
        append_supersedes_tag(&mut tags, "fact-000");
        tags.extend(timestamp_tags(&ts));

        let parsed = parse_memory_envelope_tags(&tags);
        assert_eq!(parsed.layer, Some(MemoryLayer::FactEdge));
        assert_eq!(parsed.bank, MemoryBankKind::MutableMemory);
        assert_eq!(parsed.topic, Some(MemoryTopic::ExplicitInstructions));
        assert_eq!(parsed.traced_from, vec!["ep-001"]);
        assert_eq!(parsed.supersedes, vec!["fact-000"]);
        assert_eq!(parsed.valid_from.as_deref(), Some("2026-12-01T00:00:00Z"));
        assert_eq!(parsed.valid_to.as_deref(), Some("2027-01-01T00:00:00Z"));

        assert!(validate_append_only_update(&tags, "fact-000", "fact-000", None).is_err());
        assert!(validate_append_only_update(&tags, "fact-000", "fact-001", None).is_err());
        assert!(validate_append_only_update(&tags, "fact-000", "fact-001", Some("fact-000")).is_ok());
    }
}
