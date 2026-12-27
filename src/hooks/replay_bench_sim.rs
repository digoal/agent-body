//! 离线回放 `ReplayBenchEngine` 的内存态 ReadLedger 仿真账本。

use std::collections::{BTreeMap, HashSet};

use crate::hooks::read_ledger_helpers::{compute_overlap_trim, is_fully_covered, merge_intervals};

const REPEAT_CONFIRM_STEP_WINDOW: u64 = 3;

#[derive(Debug, Default)]
struct InMemoryFileLedger {
    intervals: Vec<(usize, usize)>,
    last_step: u64,
    last_deny: Option<(usize, usize, u64)>,
}

#[derive(Debug, Default)]
pub(crate) struct InMemoryReadLedger {
    pub(crate) epoch: u64,
    files: BTreeMap<String, InMemoryFileLedger>,
    outlines_sent: HashSet<String>,
    pub(crate) cross_reused: HashSet<String>,
}

pub(crate) enum LedgerSimOutcome {
    DenyDuplicate,
    TrimOverlap {
        trim_start: usize,
        trim_end: usize,
    },
    AllowNew {
        need_outline_hint: bool,
    },
}

impl InMemoryReadLedger {
    pub(crate) fn reset_epoch(&mut self) {
        self.epoch = self.epoch.saturating_add(1);
        self.files.clear();
        self.outlines_sent.clear();
        self.cross_reused.clear();
    }

    pub(crate) fn invalidate(&mut self, path: &str) {
        self.files.remove(path);
        self.outlines_sent.remove(path);
        self.cross_reused.remove(path);
    }

    pub(crate) fn has_active_reads(&self, path: &str, step_idx: u64, window_steps: usize) -> bool {
        self.files.get(path).is_some_and(|e| {
            !e.intervals.is_empty() && step_idx.saturating_sub(e.last_step) <= window_steps as u64
        })
    }

    pub(crate) fn record_cross_reuse(&mut self, path: &str, head_end: usize, step_idx: u64) {
        let entry = self.files.entry(path.to_string()).or_default();
        entry.intervals.push((1, head_end));
        entry.last_step = step_idx;
        entry.last_deny = None;
        self.outlines_sent.insert(path.to_string());
        self.cross_reused.insert(path.to_string());
    }

    pub(crate) fn evaluate_and_record(
        &mut self,
        path: &str,
        req_start: usize,
        req_end: usize,
        step_idx: u64,
        sliced_big_file: bool,
        window_steps: usize,
    ) -> LedgerSimOutcome {
        let entry = self.files.entry(path.to_string()).or_default();
        let active_covered = if step_idx.saturating_sub(entry.last_step) <= window_steps as u64 {
            merge_intervals(&entry.intervals)
        } else {
            Vec::new()
        };

        let repeat_confirmed = entry
            .last_deny
            .map(|(ds, de, dstep)| {
                ds == req_start
                    && de == req_end
                    && step_idx.saturating_sub(dstep) <= REPEAT_CONFIRM_STEP_WINDOW
            })
            .unwrap_or(false);

        if !repeat_confirmed && is_fully_covered(&active_covered, req_start, req_end) {
            entry.last_deny = Some((req_start, req_end, step_idx));
            return LedgerSimOutcome::DenyDuplicate;
        }

        if !repeat_confirmed {
            if let Some((ts, te, _saved)) = compute_overlap_trim(&active_covered, req_start, req_end)
            {
                entry.intervals.push((ts, te));
                entry.last_step = step_idx;
                entry.last_deny = None;
                return LedgerSimOutcome::TrimOverlap {
                    trim_start: ts,
                    trim_end: te,
                };
            }
        }

        entry.intervals.push((req_start, req_end));
        entry.last_step = step_idx;
        entry.last_deny = None;
        let need_outline = sliced_big_file && self.outlines_sent.insert(path.to_string());
        LedgerSimOutcome::AllowNew {
            need_outline_hint: need_outline,
        }
    }
}
