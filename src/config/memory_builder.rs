use std::sync::Arc;
use anyhow::Result;

use super::Config;

impl Config {
    /// 根据 `[memory]` 配置经由 `MemoryFactory` 构建 `MemoryProvider`（外部适配器失败时安全降级）
    pub fn build_memory_provider(
        &self,
        storage: crate::storage::Storage,
    ) -> Arc<dyn crate::memory::MemoryProvider> {
        let provider_name = self.memory.provider.trim();
        if provider_name.is_empty() || provider_name.eq_ignore_ascii_case("builtin") {
            return Arc::new(crate::memory::builtin_provider::BuiltinMemoryProvider::new(
                storage,
            ));
        }

        let mem0_api_key = self
            .memory
            .mem0_api_key_env
            .as_deref()
            .and_then(|env_name| std::env::var(env_name.trim()).ok())
            .unwrap_or_default();
        let letta_token = self
            .memory
            .letta_token_env
            .as_deref()
            .and_then(|env_name| std::env::var(env_name.trim()).ok())
            .unwrap_or_default();

        let resolved_pg_url = self
            .memory
            .pg_url
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| self.storage.pg_url.clone().filter(|s| !s.trim().is_empty()))
            .or_else(|| {
                std::env::var("AGENT_BODY_MEMORY_PG_URL")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
            })
            .unwrap_or_default();

        let resolved_seekdb_url = self
            .memory
            .seekdb_url
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                std::env::var("AGENT_BODY_MEMORY_SEEKDB_URL")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
            })
            .unwrap_or_default();

        let adapter_cfg = crate::memory::adapters::AdapterConfig {
            pg_url: resolved_pg_url,
            pg_pool_size: self.memory.pg_pool_size,
            pg_tenant_scope: self.memory.pg_tenant_scope.clone(),
            vector_backend: self.memory.vector_backend.clone(),
            fallback_to_sqlite: self.memory.fallback_to_sqlite,
            seekdb_url: resolved_seekdb_url,
            seekdb_pool_size: self.memory.seekdb_pool_size,
            seekdb_tenant_scope: self.memory.seekdb_tenant_scope.clone(),
            seekdb_vector_dim: self.memory.seekdb_vector_dim,
            seekdb_hybrid_alpha: self.memory.seekdb_hybrid_alpha,
            powercontext_url: self.memory.powercontext_url.clone().unwrap_or_default(),
            powercontext_scope_id: self.memory.powercontext_scope_id.clone().unwrap_or_default(),
            mem0_url: self.memory.mem0_url.clone().unwrap_or_default(),
            mem0_api_key,
            mem0_user_id: self.memory.mem0_user_id.clone().unwrap_or_default(),
            letta_url: self.memory.letta_url.clone().unwrap_or_default(),
            letta_agent_id: self.memory.letta_agent_id.clone().unwrap_or_default(),
            letta_token,
        };

        match crate::memory::adapters::MemoryFactory::create(
            provider_name,
            &adapter_cfg,
            storage.clone(),
        ) {
            Ok(p) => p,
            Err(e) => {
                let msg = format!(
                    "构建记忆后端 '{}' 失败，安全降级为内置 SQLite 引擎: {}",
                    provider_name, e
                );
                crate::body::obs_log::emit_obs_log("WARN", "config", None, &msg, None, None);
                Arc::new(crate::memory::builtin_provider::BuiltinMemoryProvider::new(
                    storage,
                ))
            }
        }
    }

    /// 构建支持双时态 MVCC 契约的 `TxMemoryProvider`（支持 `pg_tx` 与 `seekdb`，不可达时按配置自动降级本地 SQLite）
    pub fn build_tx_memory_provider(
        &self,
        storage: crate::storage::Storage,
    ) -> Result<Arc<dyn crate::memory::TxMemoryProvider>> {
        let provider_name = self.memory.provider.trim();
        let resolved_pg_url = if provider_name.eq_ignore_ascii_case("pg_tx")
            || std::env::var("AGENT_BODY_MEMORY_PG_URL")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .is_some()
        {
            self.memory
                .pg_url
                .clone()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| self.storage.pg_url.clone().filter(|s| !s.trim().is_empty()))
                .or_else(|| {
                    std::env::var("AGENT_BODY_MEMORY_PG_URL")
                        .ok()
                        .filter(|s| !s.trim().is_empty())
                })
                .unwrap_or_default()
        } else {
            String::new()
        };
        let resolved_seekdb_url = if provider_name.eq_ignore_ascii_case("seekdb")
            || std::env::var("AGENT_BODY_MEMORY_SEEKDB_URL")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .is_some()
        {
            self.memory
                .seekdb_url
                .clone()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| {
                    std::env::var("AGENT_BODY_MEMORY_SEEKDB_URL")
                        .ok()
                        .filter(|s| !s.trim().is_empty())
                })
                .unwrap_or_default()
        } else {
            String::new()
        };

        let adapter_cfg = crate::memory::adapters::AdapterConfig {
            pg_url: resolved_pg_url,
            pg_pool_size: self.memory.pg_pool_size,
            pg_tenant_scope: self.memory.pg_tenant_scope.clone(),
            vector_backend: self.memory.vector_backend.clone(),
            fallback_to_sqlite: self.memory.fallback_to_sqlite,
            seekdb_url: resolved_seekdb_url,
            seekdb_pool_size: self.memory.seekdb_pool_size,
            seekdb_tenant_scope: self.memory.seekdb_tenant_scope.clone(),
            seekdb_vector_dim: self.memory.seekdb_vector_dim,
            seekdb_hybrid_alpha: self.memory.seekdb_hybrid_alpha,
            ..crate::memory::adapters::AdapterConfig::default()
        };
        let target_provider = if provider_name.eq_ignore_ascii_case("seekdb") {
            "seekdb"
        } else {
            "pg_tx"
        };
        crate::memory::adapters::MemoryFactory::create_tx_for(target_provider, &adapter_cfg, storage)
    }
}
