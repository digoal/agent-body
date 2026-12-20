//! Surprise-gated memory promotion and byte-budgeted consolidation guards.
//!
//! Deterministic, zero-LLM hot-path scoring using Unicode/ASCII token-set Jaccard
//! novelty plus conflict boost, paired with a strict per-window byte budget.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

pub const DEFAULT_CONFLICT_BOOST: f32 = 0.35;
pub const DEFAULT_SLEEP_WINDOW_BYTES: usize = 256 * 1024;
pub const DEFAULT_SLEEP_SURPRISE_THRESHOLD: f32 = 0.25;

/// Result of deterministic surprise-gated promotion evaluation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SurpriseAssessment {
    pub score: f32,
    pub novelty: f32,
    pub conflict_boost: f32,
    pub promote: bool,
    pub reason: String,
}

/// Per-window byte budget preventing noisy logs from exhausting memory or consolidation quota.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct IngestByteBudget {
    pub max_bytes_per_window: usize,
    pub used_bytes: usize,
}

impl Default for IngestByteBudget {
    fn default() -> Self {
        Self::new(DEFAULT_SLEEP_WINDOW_BYTES)
    }
}

impl IngestByteBudget {
    pub fn new(max_bytes_per_window: usize) -> Self {
        Self {
            max_bytes_per_window,
            used_bytes: 0,
        }
    }

    /// Bytes remaining in the current consolidation/ingest window.
    pub fn remaining(&self) -> usize {
        self.max_bytes_per_window.saturating_sub(self.used_bytes)
    }

    /// Attempts to consume `bytes` from the current window budget without mutating on failure.
    pub fn try_consume(&mut self, bytes: usize) -> Result<usize, &'static str> {
        let Some(next) = self.used_bytes.checked_add(bytes) else {
            return Err("INGEST_BYTE_BUDGET_OVERFLOW: byte count overflowed window budget");
        };
        if next > self.max_bytes_per_window {
            return Err("INGEST_BYTE_BUDGET_EXCEEDED: window byte quota exhausted");
        }
        self.used_bytes = next;
        Ok(self.remaining())
    }

    /// Resets the consumed byte counter for a new window.
    pub fn reset(&mut self) {
        self.used_bytes = 0;
    }
}

fn is_cjk(c: char) -> bool {
    matches!(
        c,
        '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{3040}'..='\u{30FF}'
            | '\u{AC00}'..='\u{D7AF}'
    )
}

/// Extracts deterministic lowercase ASCII word tokens and CJK character bigrams.
fn tokenize_for_novelty(text: &str) -> BTreeSet<String> {
    let mut tokens = BTreeSet::new();
    let mut ascii_buf = String::new();
    let mut cjk_buf: Vec<char> = Vec::new();

    let flush_ascii = |buf: &mut String, out: &mut BTreeSet<String>| {
        if !buf.is_empty() {
            out.insert(std::mem::take(buf));
        }
    };
    let flush_cjk = |buf: &mut Vec<char>, out: &mut BTreeSet<String>| {
        if buf.len() == 1 {
            out.insert(buf[0].to_string());
        } else {
            for win in buf.windows(2) {
                let mut s = String::with_capacity(8);
                s.push(win[0]);
                s.push(win[1]);
                out.insert(s);
            }
        }
        buf.clear();
    };

    for c in text.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            flush_cjk(&mut cjk_buf, &mut tokens);
            ascii_buf.push(c.to_ascii_lowercase());
        } else if is_cjk(c) {
            flush_ascii(&mut ascii_buf, &mut tokens);
            cjk_buf.push(c);
        } else {
            flush_ascii(&mut ascii_buf, &mut tokens);
            flush_cjk(&mut cjk_buf, &mut tokens);
        }
    }
    flush_ascii(&mut ascii_buf, &mut tokens);
    flush_cjk(&mut cjk_buf, &mut tokens);
    tokens
}

fn jaccard_overlap(a: &BTreeSet<String>, b: &BTreeSet<String>) -> f32 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    let inter = a.intersection(b).count();
    let union = a.len() + b.len() - inter;
    if union == 0 {
        0.0
    } else {
        (inter as f32 / union as f32).clamp(0.0, 1.0)
    }
}

/// Computes deterministic token-set novelty (`1 - max Jaccard`) plus conflict boost.
pub fn compute_surprise_score(
    candidate_text: &str,
    existing_texts: &[&str],
    has_conflict: bool,
    threshold: f32,
) -> SurpriseAssessment {
    let trimmed = candidate_text.trim();
    if trimmed.is_empty() {
        return SurpriseAssessment {
            score: 0.0,
            novelty: 0.0,
            conflict_boost: 0.0,
            promote: false,
            reason: "empty candidate text rejected".to_string(),
        };
    }

    let cand_tokens = tokenize_for_novelty(trimmed);
    if cand_tokens.is_empty() {
        return SurpriseAssessment {
            score: 0.0,
            novelty: 0.0,
            conflict_boost: 0.0,
            promote: false,
            reason: "no meaningful tokens in candidate text".to_string(),
        };
    }

    let max_jaccard = existing_texts
        .iter()
        .map(|existing| {
            let ex_tokens = tokenize_for_novelty(existing);
            jaccard_overlap(&cand_tokens, &ex_tokens)
        })
        .fold(0.0f32, f32::max);

    let novelty = (1.0 - max_jaccard).clamp(0.0, 1.0);
    let conflict_boost = if has_conflict {
        DEFAULT_CONFLICT_BOOST
    } else {
        0.0
    };
    let score = (novelty + conflict_boost).clamp(0.0, 1.0);
    let effective_threshold = threshold.clamp(0.0, 1.0);
    let promote = score >= effective_threshold;
    let reason = if promote {
        format!(
            "promoted: score={score:.3} (novelty={novelty:.3}, conflict_boost={conflict_boost:.2}) >= threshold={effective_threshold:.3}"
        )
    } else {
        format!(
            "suppressed: score={score:.3} (novelty={novelty:.3}, max_jaccard={max_jaccard:.3}) < threshold={effective_threshold:.3}"
        )
    };

    SurpriseAssessment {
        score,
        novelty,
        conflict_boost,
        promote,
        reason,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_surprise_rejects_duplicate_and_promotes_novel_or_conflict() {
        let existing = ["PostgreSQL wal_level is set to replica on prod-db-01"];
        let dup = compute_surprise_score(
            "PostgreSQL wal_level is set to replica on prod-db-01",
            &existing,
            false,
            0.3,
        );
        assert!(!dup.promote);
        assert!(dup.novelty < 0.01);

        let novel = compute_surprise_score(
            "DuckDB analytical snapshot exported to parquet every Sunday",
            &existing,
            false,
            0.3,
        );
        assert!(novel.promote);
        assert!(novel.novelty > 0.8);

        let conflict = compute_surprise_score(
            "PostgreSQL wal_level is set to replica on prod-db-01",
            &existing,
            true,
            0.3,
        );
        assert!(conflict.promote);
        assert!(conflict.conflict_boost > 0.0);
    }

    #[test]
    fn test_surprise_handles_cjk_duplicates() {
        let existing = ["生产数据库主节点端口改为5433并且开启流复制"];
        let dup = compute_surprise_score("生产数据库主节点端口改为5433并且开启流复制", &existing, false, 0.3);
        assert!(!dup.promote);
        let novel = compute_surprise_score("前端部署切到静态CDN并启用HTTP3", &existing, false, 0.3);
        assert!(novel.promote);
    }

    #[test]
    fn test_ingest_byte_budget() {
        let mut budget = IngestByteBudget::new(100);
        assert_eq!(budget.remaining(), 100);
        assert_eq!(budget.try_consume(60), Ok(40));
        assert!(budget.try_consume(50).is_err());
        assert_eq!(budget.remaining(), 40);
        assert_eq!(budget.try_consume(40), Ok(0));
        budget.reset();
        assert_eq!(budget.remaining(), 100);
    }
}
