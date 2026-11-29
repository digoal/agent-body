//! 审计哈希链证据账本 (`audit_chain.jsonl` · Phase 85 / ISSUE #59)
//!
//! Append-Only JSONL，与存储后端无关（SQLite / PG / DuckDB 通用），仅记录 `IN_AGENT` 域事件。
//! 每行：`hash = sha256(prev | seq | event_id | agent_id | session_id | principal | action | target | outcome | evidence_sha256)`，
//! 首行 `prev = "GENESIS"`。任何一行被改动、删除或重排，`verify` 都会指出首个断点。
//!
//! 跨进程（Hook 每次调用都是独立进程）用 `create_new` 锁文件串行化追加，锁超时 2s 视为陈旧并抢占。

use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, SystemTime};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::benchmark::provenance::sha256_hex;
use crate::storage::models::AuditEventRecord;

pub const GENESIS: &str = "GENESIS";
const LOCK_STALE: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ChainEntry {
    pub seq: u64,
    pub ts: String,
    pub event_id: String,
    pub agent_id: String,
    pub session_id: String,
    pub principal: String,
    pub action: String,
    pub target: String,
    pub outcome: String,
    pub evidence_sha256: String,
    pub prev: String,
    pub hash: String,
}

impl ChainEntry {
    fn compute_hash(&self) -> String {
        sha256_hex(&format!(
            "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            self.prev,
            self.seq,
            self.event_id,
            self.agent_id,
            self.session_id,
            self.principal,
            self.action,
            self.target,
            self.outcome,
            self.evidence_sha256
        ))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VerifyReport {
    pub path: String,
    pub total: u64,
    pub ok: bool,
    /// 首个断点的 `seq`（行号从 1 起）；链完整则为 `None`
    pub broken_at: Option<u64>,
    pub reason: String,
}

/// 默认账本路径：`AGENT_BODY_AUDIT_CHAIN` > `~/.agent-body/audit_chain.jsonl`；
/// 单元测试（`cfg!(test)`）下未显式指定环境变量则禁用，避免污染宿主账本。
pub fn default_path() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("AGENT_BODY_AUDIT_CHAIN") {
        let p = p.trim();
        if p.eq_ignore_ascii_case("off") || p.is_empty() {
            return None;
        }
        return Some(PathBuf::from(p));
    }
    if cfg!(test) {
        return None;
    }
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| "/tmp".to_string());
    Some(PathBuf::from(home).join(".agent-body").join("audit_chain.jsonl"))
}

struct LockGuard(PathBuf);

impl Drop for LockGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn acquire_lock(path: &Path) -> Result<LockGuard> {
    let lock = path.with_extension("lock");
    for _ in 0..200 {
        match OpenOptions::new().write(true).create_new(true).open(&lock) {
            Ok(_) => return Ok(LockGuard(lock)),
            Err(_) => {
                let stale = fs::metadata(&lock)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| SystemTime::now().duration_since(t).ok())
                    .map(|d| d > LOCK_STALE)
                    .unwrap_or(false);
                if stale {
                    let _ = fs::remove_file(&lock);
                } else {
                    thread::sleep(Duration::from_millis(10));
                }
            }
        }
    }
    anyhow::bail!("审计链锁获取超时: {}", lock.display())
}

fn last_entry(path: &Path) -> Option<ChainEntry> {
    let f = fs::File::open(path).ok()?;
    let mut last = None;
    for line in BufReader::new(f).lines().map_while(|l| l.ok()) {
        if let Ok(e) = serde_json::from_str::<ChainEntry>(line.trim()) {
            last = Some(e);
        }
    }
    last
}

/// 追加一条 `IN_AGENT` 审计事件到账本；非 `IN_AGENT` 域直接忽略
pub fn append_record(path: &Path, rec: &AuditEventRecord) -> Result<Option<ChainEntry>> {
    if rec.domain != "IN_AGENT" {
        return Ok(None);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let _guard = acquire_lock(path)?;
    let (seq, prev) = match last_entry(path) {
        Some(e) => (e.seq + 1, e.hash),
        None => (1, GENESIS.to_string()),
    };
    let mut entry = ChainEntry {
        seq,
        ts: rec.created_at.clone(),
        event_id: rec.event_id.clone(),
        agent_id: rec.actor_id.clone(),
        session_id: rec.session_id.clone(),
        principal: rec
            .before_after_delta
            .get("agent_principal")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        action: format!("{}:{}", rec.category, rec.action),
        target: rec.target_id.clone(),
        outcome: rec.outcome.clone(),
        evidence_sha256: rec.evidence_sha256.clone(),
        prev,
        hash: String::new(),
    };
    entry.hash = entry.compute_hash();
    let mut f = OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(f, "{}", serde_json::to_string(&entry)?)?;
    Ok(Some(entry))
}

/// 尽力追加到默认账本，失败只记 stderr，绝不中断主流程
pub fn append_best_effort(rec: &AuditEventRecord) {
    if let Some(p) = default_path() {
        if let Err(e) = append_record(&p, rec) {
            eprintln!("[AuditChain] 追加失败(已降级忽略): {}", e);
        }
    }
}

/// 校验整条链：逐行重算哈希、核对 `prev` 衔接与 `seq` 连续性
pub fn verify(path: &Path) -> Result<VerifyReport> {
    let display = path.display().to_string();
    if !path.exists() {
        return Ok(VerifyReport {
            path: display,
            total: 0,
            ok: true,
            broken_at: None,
            reason: "账本不存在（尚无记录）".to_string(),
        });
    }
    let f = fs::File::open(path)?;
    let mut prev = GENESIS.to_string();
    let mut expect_seq = 1u64;
    let mut total = 0u64;
    for (idx, line) in BufReader::new(f).lines().enumerate() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        total += 1;
        let broken = |reason: &str| VerifyReport {
            path: display.clone(),
            total,
            ok: false,
            broken_at: Some((idx + 1) as u64),
            reason: reason.to_string(),
        };
        let e: ChainEntry = match serde_json::from_str(line.trim()) {
            Ok(e) => e,
            Err(_) => return Ok(broken("行无法解析为链条目")),
        };
        if e.seq != expect_seq {
            return Ok(broken("seq 不连续（疑似删除或重排）"));
        }
        if e.prev != prev {
            return Ok(broken("prev 与上一条 hash 不衔接"));
        }
        if e.hash != e.compute_hash() {
            return Ok(broken("hash 与内容不符（疑似篡改）"));
        }
        prev = e.hash;
        expect_seq += 1;
    }
    Ok(VerifyReport {
        path: display,
        total,
        ok: true,
        broken_at: None,
        reason: "链完整".to_string(),
    })
}

impl ChainEntry {
    /// 单条条目自校验（不依赖前后文），供独立验证者逐条核对
    pub fn hash_ok(&self) -> bool {
        self.hash == self.compute_hash()
    }
}

/// 证据包：指定 Agent 的条目 + 整链校验结论 + 链头哈希，供外部合规/策略产品消费
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvidencePack {
    pub generated_at: String,
    pub agent_id: Option<String>,
    pub entries: Vec<ChainEntry>,
    pub entries_hash_ok: bool,
    pub chain_verify: VerifyReport,
    pub chain_head_hash: String,
}

/// 构建证据包并写入 `out`（JSON）
pub fn export_pack(path: &Path, agent_id: Option<&str>, out: &Path) -> Result<EvidencePack> {
    let entries = read_entries(path, agent_id)?;
    let head = read_entries(path, None)?
        .last()
        .map(|e| e.hash.clone())
        .unwrap_or_else(|| GENESIS.to_string());
    let pack = EvidencePack {
        generated_at: chrono::Utc::now().to_rfc3339(),
        agent_id: agent_id.map(|s| s.to_string()),
        entries_hash_ok: entries.iter().all(|e| e.hash_ok()),
        entries,
        chain_verify: verify(path)?,
        chain_head_hash: head,
    };
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(out, serde_json::to_string_pretty(&pack)?)?;
    Ok(pack)
}

/// 读取某 Agent 的全部链条目（`agent_id` 为空则返回全部），供追溯与证据包导出
pub fn read_entries(path: &Path, agent_id: Option<&str>) -> Result<Vec<ChainEntry>> {
    if !path.exists() {
        return Ok(vec![]);
    }
    let f = fs::File::open(path)?;
    let mut out = Vec::new();
    for line in BufReader::new(f).lines().map_while(|l| l.ok()) {
        if let Ok(e) = serde_json::from_str::<ChainEntry>(line.trim()) {
            if agent_id.map(|a| a == e.agent_id).unwrap_or(true) {
                out.push(e);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::{AuditEventInput, AuditLogger};

    fn rec(action: &str, domain_in: bool) -> AuditEventRecord {
        let input = if domain_in {
            AuditEventInput::in_agent("hook", "cat", action).with_actor("agt-1")
        } else {
            AuditEventInput::out_of_agent("daemon_scheduler", "daemon", "cat", action)
        };
        AuditLogger::build_sanitized_record(input)
    }

    #[test]
    fn append_verify_and_tamper_detection() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("audit_chain.jsonl");
        assert!(verify(&p).unwrap().ok);
        for i in 0..5 {
            assert!(append_record(&p, &rec(&format!("a{}", i), true)).unwrap().is_some());
        }
        // OUT_OF_AGENT 不入链
        assert!(append_record(&p, &rec("sys", false)).unwrap().is_none());
        let r = verify(&p).unwrap();
        assert!(r.ok && r.total == 5, "{:?}", r);

        // 篡改第 3 行 outcome
        let text = fs::read_to_string(&p).unwrap();
        let mut lines: Vec<String> = text.lines().map(|s| s.to_string()).collect();
        lines[2] = lines[2].replace("\"outcome\":\"success\"", "\"outcome\":\"failed\"");
        fs::write(&p, lines.join("\n") + "\n").unwrap();
        let r = verify(&p).unwrap();
        assert!(!r.ok);
        assert_eq!(r.broken_at, Some(3));

        // 删除第 2 行 -> seq 断裂
        let mut lines2: Vec<String> = text.lines().map(|s| s.to_string()).collect();
        lines2.remove(1);
        fs::write(&p, lines2.join("\n") + "\n").unwrap();
        let r = verify(&p).unwrap();
        assert!(!r.ok);
        assert_eq!(r.broken_at, Some(2));
    }

    #[test]
    fn read_entries_filters_by_agent() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("c.jsonl");
        let mut r = rec("x", true);
        append_record(&p, &r).unwrap();
        r.actor_id = "agt-2".into();
        append_record(&p, &r).unwrap();
        assert_eq!(read_entries(&p, Some("agt-2")).unwrap().len(), 1);
        assert_eq!(read_entries(&p, None).unwrap().len(), 2);
    }

    #[test]
    fn export_pack_contains_agent_entries_and_verifies() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("c.jsonl");
        let mut r = rec("x", true);
        append_record(&p, &r).unwrap();
        r.actor_id = "agt-2".into();
        append_record(&p, &r).unwrap();
        let out = dir.path().join("pack/agt-2.json");
        let pack = export_pack(&p, Some("agt-2"), &out).unwrap();
        assert_eq!(pack.entries.len(), 1);
        assert!(pack.entries_hash_ok && pack.chain_verify.ok);
        assert!(out.exists());
        assert_eq!(pack.chain_head_hash, read_entries(&p, None).unwrap()[1].hash);
    }

    #[test]
    fn concurrent_appends_keep_chain_valid() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("c.jsonl");
        let handles: Vec<_> = (0..6)
            .map(|t| {
                let p = p.clone();
                thread::spawn(move || {
                    for i in 0..5 {
                        append_record(&p, &rec(&format!("t{}-{}", t, i), true)).unwrap();
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        let r = verify(&p).unwrap();
        assert!(r.ok && r.total == 30, "{:?}", r);
    }
}
