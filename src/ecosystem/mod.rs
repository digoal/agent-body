pub mod scanner;
pub mod contacts;
pub mod router;
pub mod skill_vault;
mod skill_vault_fs;

pub use scanner::{McpConfigScanner, SkillCatalogScanner, EcosystemScanSummary};
pub use contacts::{ExternalContactsManager, ServiceHealthReport};
pub use router::{ContextBudgetRouter, ContextRouteRequest, ContextRoutePlan};
pub use skill_vault::{
    audit_context_leak, cleanup_expired_stages, consume_wake_queue, default_native_skill_dirs,
    default_vault_root, default_wake_dir, park_skill, restore_skill, unstage_skill, wake_skill,
    AuditedSkillItem, ContextLeakAuditReport, SkillResidency, StagedEntry, StagedManifest,
    UnstageResult, VaultEntry, VaultManifest, WakeMode, WakeQueuePayload, WakeResult,
};
