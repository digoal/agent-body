pub mod scanner;
pub mod contacts;
pub mod router;
pub mod skill_vault;
pub mod governance;
pub mod plugin_security;
pub mod gene_pack;
pub mod gene_pack_tx;
pub mod saga_lifecycle;
pub mod graph_projector;
pub mod role_pack;
pub mod role_pack_ops;
mod role_pack_chunking;
mod role_pack_recall;
pub mod role_pack_exam;
pub mod role_pack_studio;
pub mod role_pack_m3;
pub mod role_pack_doctor;
pub mod role_pack_workbench;
pub mod role_pack_plugin;
mod role_pack_export;
mod role_pack_export_helpers;
mod role_pack_sanitize;
mod governance_scan;
mod governance_collision;
mod skill_vault_fs;

pub use scanner::{McpConfigScanner, SkillCatalogScanner, EcosystemScanSummary};
pub use contacts::{ExternalContactsManager, ServiceHealthReport};
pub use router::{ContextBudgetRouter, ContextRouteRequest, ContextRoutePlan};
pub use governance::{
    check_before_create, classify_body_state_artifact_action, default_scan_sources,
    detect_collisions, detect_collisions_in_storage, jaccard_similarity, make_artifact_id,
    normalize_artifact_kind, normalize_name_key, promote_canonical, suggest_placement_warnings,
    sync_all_artifacts, sync_from_sources, tokenize_for_similarity, ArtifactScanSources,
    ArtifactSyncReport, CollisionReport, CreateCheckReport, CreateCheckRequest,
    PromoteCanonicalReport, VerifyEnvSpec, DEFAULT_SEMANTIC_OVERLAP_THRESHOLD,
};
pub use skill_vault::{
    audit_context_leak, cleanup_expired_stages, consume_wake_queue, default_native_skill_dirs,
    default_vault_root, default_wake_dir, park_skill, restore_skill, unstage_skill, wake_skill,
    AuditedSkillItem, ContextLeakAuditReport, SkillResidency, StagedEntry, StagedManifest,
    UnstageResult, VaultEntry, VaultManifest, WakeMode, WakeQueuePayload, WakeResult,
};
