use std::ffi::OsString;
use std::path::{Path, PathBuf};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ResourceType {
    Port,
    Directory,
    Service,
    File,
    Custom,
}

impl ResourceType {
    pub fn as_str(&self) -> &'static str {
        match self {
            ResourceType::Port => "port",
            ResourceType::Directory => "directory",
            ResourceType::Service => "service",
            ResourceType::File => "file",
            ResourceType::Custom => "custom",
        }
    }

    pub fn from_str_loose(s: &str) -> Self {
        match s.to_lowercase().trim() {
            "port" => ResourceType::Port,
            "dir" | "directory" => ResourceType::Directory,
            "service" => ResourceType::Service,
            "file" => ResourceType::File,
            _ => ResourceType::Custom,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LockScope {
    Exclusive,
    Shared,
}

impl LockScope {
    pub fn as_str(&self) -> &'static str {
        match self {
            LockScope::Exclusive => "exclusive",
            LockScope::Shared => "shared",
        }
    }

    pub fn from_str_loose(s: &str) -> Self {
        match s.to_lowercase().trim() {
            "shared" => LockScope::Shared,
            _ => LockScope::Exclusive,
        }
    }
}

pub struct LockRegistry;

impl LockRegistry {
    /// 文件/目录路径规范化：锚定相对路径、折叠 `.` / `..` / 多余 `/`，并对最深已存在祖先解析符号链接真实路径
    fn normalize_fs_path(raw: &str, is_dir: bool) -> String {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return if is_dir { "/".to_string() } else { String::new() };
        }
        let anchored = if trimmed.starts_with('/') {
            trimmed.to_string()
        } else if let Ok(cwd) = std::env::current_dir() {
            cwd.join(trimmed).to_string_lossy().to_string()
        } else {
            trimmed.to_string()
        };
        let is_abs = anchored.starts_with('/');
        let mut resolved = if is_abs {
            PathBuf::from("/")
        } else {
            PathBuf::new()
        };
        let mut has_leading_parent = false;
        for seg in anchored.split('/') {
            if seg.is_empty() || seg == "." {
                continue;
            }
            if seg == ".." {
                if !has_leading_parent && !resolved.as_os_str().is_empty() {
                    if let Ok(canon) = std::fs::canonicalize(&resolved) {
                        resolved = canon;
                    }
                    if (!resolved.pop() || resolved.as_os_str().is_empty()) && is_abs {
                        resolved = PathBuf::from("/");
                    }
                } else if is_abs {
                    resolved = PathBuf::from("/");
                } else {
                    has_leading_parent = true;
                    resolved.push("..");
                }
            } else {
                resolved.push(seg);
                if !has_leading_parent {
                    if let Ok(canon) = std::fs::canonicalize(&resolved) {
                        resolved = canon;
                    }
                }
            }
        }
        if resolved.as_os_str().is_empty() {
            resolved = PathBuf::from(if is_abs { "/" } else { "." });
        }
        if !has_leading_parent {
            let mut cur: &Path = resolved.as_path();
            let mut tail: Vec<OsString> = Vec::new();
            while !cur.exists() {
                let Some(name) = cur.file_name() else {
                    break;
                };
                tail.push(name.to_os_string());
                let Some(parent) = cur.parent() else {
                    break;
                };
                cur = parent;
            }
            if !cur.as_os_str().is_empty() {
                if let Ok(mut canon) = std::fs::canonicalize(cur) {
                    for comp in tail.into_iter().rev() {
                        canon.push(comp);
                    }
                    resolved = canon;
                }
            }
        }

        let mut out = resolved.to_string_lossy().to_string();
        if is_dir {
            if !out.ends_with('/') {
                out.push('/');
            }
            out
        } else if out.len() > 1 {
            out.trim_end_matches('/').to_string()
        } else {
            out
        }
    }

    pub(super) fn guard_resource_write_store_for_session(
        storage: &dyn crate::storage::CoordinationStore,
        resource_type: &str,
        resource_id: &str,
        holder_agent: Option<&str>,
        session_id: Option<&str>,
        fencing_token: Option<u64>,
    ) -> anyhow::Result<()> {
        let rt_enum = ResourceType::from_str_loose(resource_type);
        let norm_id = Self::normalize_resource_id(&rt_enum, resource_id);
        let norm_rt = rt_enum.as_str();
        let now = chrono::Utc::now();
        let active_locks: Vec<crate::storage::models::CoordinationLock> = storage
            .list_coordination_locks(None)?
            .into_iter()
            .filter(|l| !super::is_lock_expired_at(&l.expires_at, now))
            .collect();

        let matching: Vec<&crate::storage::models::CoordinationLock> = active_locks
            .iter()
            .filter(|l| {
                (l.resource_type == norm_rt && l.resource_id == norm_id)
                    || crate::storage::capabilities::lock_paths_conflict(
                        norm_rt,
                        &norm_id,
                        &l.resource_type,
                        &l.resource_id,
                    )
            })
            .collect();

        let clean_holder = holder_agent.map(str::trim).filter(|s| !s.is_empty());
        let caller_meta = session_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| serde_json::json!({ "session_id": s }));
        let is_same_caller = |lock: &crate::storage::models::CoordinationLock| -> bool {
            clean_holder.is_some_and(|h| {
                crate::storage::capabilities::lock_same_owner(
                    h,
                    caller_meta.as_ref(),
                    &lock.holder_agent,
                    lock.metadata.as_ref(),
                )
            })
        };

        if let Some(tok) = fencing_token {
            let Some(matched) = matching
                .iter()
                .copied()
                .find(|l| super::CoordinationEngine::extract_fencing_token(l) == Some(tok))
            else {
                anyhow::bail!(
                    "stale or invalid fencing_token {} for {}:{}",
                    tok,
                    norm_rt,
                    norm_id
                );
            };
            if matched.scope != "exclusive" {
                anyhow::bail!(
                    "fencing_token {} refers to {} lock on {}:{} (exclusive lock required for write)",
                    tok,
                    matched.scope,
                    norm_rt,
                    norm_id
                );
            }
            if !is_same_caller(matched) {
                anyhow::bail!(
                    "fencing_token {} belongs to holder '{}' (caller/session mismatch or missing holder_agent)",
                    tok,
                    matched.holder_agent
                );
            }
            for other in &matching {
                if !crate::storage::capabilities::lock_same_owner(
                    &other.holder_agent,
                    other.metadata.as_ref(),
                    &matched.holder_agent,
                    matched.metadata.as_ref(),
                ) && (other.scope == "exclusive" || other.scope == "shared")
                {
                    anyhow::bail!(
                        "resource {}:{} has conflicting {} lock held by '{}'",
                        norm_rt,
                        norm_id,
                        other.scope,
                        other.holder_agent
                    );
                }
            }
            return Ok(());
        }

        for lock in matching {
            if (lock.scope == "exclusive" || lock.scope == "shared") && !is_same_caller(lock) {
                anyhow::bail!(
                    "resource {}:{} is {} locked by '{}' (lock_id={}); provide matching holder/fencing_token",
                    norm_rt,
                    norm_id,
                    lock.scope,
                    lock.holder_agent,
                    lock.lock_id
                );
            }
        }
        Ok(())
    }

    /// 资源标识规范化清洗
    pub fn normalize_resource_id(resource_type: &ResourceType, raw_id: &str) -> String {
        let trimmed = raw_id.trim();
        match resource_type {
            ResourceType::Port => {
                // 统一纯端口数字
                trimmed.trim_start_matches(':').to_string()
            }
            ResourceType::Directory => {
                // 折叠 .. 与多余斜杠，解析符号链接后统一结尾 `/`
                Self::normalize_fs_path(trimmed, true)
            }
            ResourceType::File => {
                // 折叠 .. 与多余斜杠，解析符号链接后统一去除结尾多余 `/`
                Self::normalize_fs_path(trimmed, false)
            }
            ResourceType::Service => {
                // 统一带 .service 后缀
                if !trimmed.ends_with(".service") {
                    format!("{}.service", trimmed)
                } else {
                    trimmed.to_string()
                }
            }
            ResourceType::Custom => trimmed.to_string(),
        }
    }

    /// 计算跨进程/跨版本稳定的 64 位 FNV-1a 哈希，用于 PostgreSQL Advisory Lock (pg_try_advisory_lock)
    pub fn hash_to_i64(resource_type: &ResourceType, resource_id: &str) -> i64 {
        const FNV_OFFSET_BASIS: u64 = 0xcbf29ce484222325;
        const FNV_PRIME: u64 = 0x100000001b3;
        let mut h = FNV_OFFSET_BASIS;
        for &b in resource_type.as_str().as_bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(FNV_PRIME);
        }
        h ^= u64::from(b':');
        h = h.wrapping_mul(FNV_PRIME);
        for &b in resource_id.as_bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(FNV_PRIME);
        }
        h as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_lock_registry_normalization() {
        assert_eq!(LockRegistry::normalize_resource_id(&ResourceType::Port, ":8080"), "8080");
        assert_eq!(
            LockRegistry::normalize_resource_id(
                &ResourceType::Directory,
                "/nonexistent_lock_root/a/b/../nginx"
            ),
            "/nonexistent_lock_root/a/nginx/"
        );
        assert_eq!(LockRegistry::normalize_resource_id(&ResourceType::Service, "redis"), "redis.service");
        assert_eq!(
            LockRegistry::normalize_resource_id(
                &ResourceType::File,
                "/nonexistent_lock_root/x/./foo//"
            ),
            "/nonexistent_lock_root/x/foo"
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_lock_registry_resolves_symlinks_and_parent_traversal() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let real_dir = tmp.path().join("real");
        let sub_dir = real_dir.join("sub");
        let link_dir = tmp.path().join("link");
        std::fs::create_dir_all(&sub_dir).expect("mkdir sub");
        let real_file = real_dir.join("target.rs");
        std::fs::write(&real_file, b"fn main() {}\n").expect("write target");
        std::os::unix::fs::symlink(&real_dir, &link_dir).expect("symlink dir");

        let norm_real = LockRegistry::normalize_resource_id(
            &ResourceType::File,
            &real_file.to_string_lossy(),
        );
        let norm_traversal = LockRegistry::normalize_resource_id(
            &ResourceType::File,
            &sub_dir.join("../target.rs").to_string_lossy(),
        );
        let norm_symlink = LockRegistry::normalize_resource_id(
            &ResourceType::File,
            &link_dir.join("target.rs").to_string_lossy(),
        );
        assert_eq!(norm_real, norm_traversal);
        assert_eq!(norm_real, norm_symlink);

        let norm_dir_real = LockRegistry::normalize_resource_id(
            &ResourceType::Directory,
            &real_dir.to_string_lossy(),
        );
        let norm_dir_link = LockRegistry::normalize_resource_id(
            &ResourceType::Directory,
            &link_dir.to_string_lossy(),
        );
        assert_eq!(norm_dir_real, norm_dir_link);
    }

    #[test]
    fn test_hash_to_i64_deterministic() {
        let h1 = LockRegistry::hash_to_i64(&ResourceType::Port, "8080");
        let h2 = LockRegistry::hash_to_i64(&ResourceType::Port, "8080");
        assert_eq!(h1, h2);

        let h3 = LockRegistry::hash_to_i64(&ResourceType::Port, "8081");
        assert_ne!(h1, h3);
    }

    #[cfg(unix)]
    #[test]
    fn test_aud035_normalize_symlink_before_parent_dir() {
        let base = std::env::temp_dir().join(format!(
            "ab_lock_norm_symlink_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let secret_dir = base.join("real_parent");
        let deep = secret_dir.join("deep");
        let wrapper = base.join("wrapper");
        std::fs::create_dir_all(&deep).expect("mkdir deep");
        std::fs::create_dir_all(&wrapper).expect("mkdir wrapper");
        let secret = secret_dir.join("secret.txt");
        std::fs::write(&secret, "x").expect("write secret");
        let link = wrapper.join("link");
        std::os::unix::fs::symlink(&deep, &link).expect("symlink");

        let norm_via_link = LockRegistry::normalize_resource_id(
            &ResourceType::File,
            &format!("{}/../secret.txt", link.display()),
        );
        let norm_secret = LockRegistry::normalize_resource_id(
            &ResourceType::File,
            &secret.to_string_lossy(),
        );
        assert_eq!(norm_via_link, norm_secret);
        let _ = std::fs::remove_dir_all(&base);
    }
}
