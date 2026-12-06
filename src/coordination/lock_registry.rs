use std::collections::hash_map::DefaultHasher;
use std::ffi::OsString;
use std::hash::{Hash, Hasher};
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
    /// 文件/目录路径规范化：折叠 `.` / `..` / 多余 `/`，并对最深已存在祖先解析符号链接真实路径
    fn normalize_fs_path(raw: &str, is_dir: bool) -> String {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return if is_dir { "/".to_string() } else { String::new() };
        }
        let is_abs = trimmed.starts_with('/');
        let mut segments: Vec<&str> = Vec::new();
        for seg in trimmed.split('/') {
            if seg.is_empty() || seg == "." {
                continue;
            }
            if seg == ".." {
                if is_abs || segments.last().is_some_and(|s| *s != "..") {
                    segments.pop();
                } else {
                    segments.push("..");
                }
            } else {
                segments.push(seg);
            }
        }
        let lexical = if is_abs {
            if segments.is_empty() {
                "/".to_string()
            } else {
                format!("/{}", segments.join("/"))
            }
        } else if segments.is_empty() {
            ".".to_string()
        } else {
            segments.join("/")
        };

        let resolved = if !is_abs && segments.first().is_some_and(|s| *s == "..") {
            PathBuf::from(&lexical)
        } else {
            let full = PathBuf::from(&lexical);
            let mut cur: &Path = full.as_path();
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
            if cur.as_os_str().is_empty() {
                full
            } else if let Ok(mut canon) = std::fs::canonicalize(cur) {
                for comp in tail.into_iter().rev() {
                    canon.push(comp);
                }
                canon
            } else {
                full
            }
        };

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

    /// 计算 64 位整数哈希，用于 PostgreSQL Advisory Lock (pg_try_advisory_lock)
    pub fn hash_to_i64(resource_type: &ResourceType, resource_id: &str) -> i64 {
        let mut hasher = DefaultHasher::new();
        resource_type.as_str().hash(&mut hasher);
        resource_id.hash(&mut hasher);
        hasher.finish() as i64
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
}
