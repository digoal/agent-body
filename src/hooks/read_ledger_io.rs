//! 会话级读账本 IO 与状态重放 (`read_ledger_io`)
//!
//! 自 `read_ledger.rs` 拆分，保持单文件生产代码卫生规约（零外部行为变化）。

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;

use serde_json::Value;

use crate::hooks::bridge_clients::BridgeClient;
use crate::hooks::outline::{extract_file_outline, format_outline_compact_for_client};
use crate::hooks::read_ledger::{
    DenyRecord, LedgerEvent, LedgerState, ReadLedgerDecision, ReadLedgerStore, ReadRecord,
    MAX_SESSION_FILES, READ_LEDGER_AUTO_SLICE_OUTLINE_CAP_BYTES, TRANSCRIPT_CURSOR_STEP_BYTES,
};
use crate::hooks::read_ledger_helpers::{prune_old_ledgers, scan_transcript_delta};
use crate::hooks::token_guard::TokenGuardPolicy;

impl ReadLedgerStore {
    pub(super) fn handle_outline_only_if_needed(
        &self,
        path_obj: &Path,
        upstream_overwrite: Option<&Value>,
        policy: &TokenGuardPolicy,
        client: BridgeClient,
    ) -> ReadLedgerDecision {
        if !policy.outline_enabled {
            return ReadLedgerDecision::Pass;
        }
        let Some(ow) = upstream_overwrite else {
            return ReadLedgerDecision::Pass;
        };
        let start = ow
            .get("StartLine")
            .and_then(|v| v.as_i64())
            .unwrap_or(1)
            .max(1) as usize;
        let end = ow
            .get("EndLine")
            .and_then(|v| v.as_i64())
            .unwrap_or(policy.auto_slice_lines as i64)
            .max(start as i64) as usize;
        let outline_cap = policy
            .outline_max_bytes
            .min(READ_LEDGER_AUTO_SLICE_OUTLINE_CAP_BYTES);
        let outline_hint = extract_file_outline(path_obj, 80)
            .ok()
            .and_then(|o| {
                format_outline_compact_for_client(&o, Some(end), outline_cap, client)
            });
        ReadLedgerDecision::AllowRecord {
            effective_overwrite: Some(ow.clone()),
            outline_hint,
            range: (start, end),
            saved_bytes: 0,
        }
    }

    pub(super) fn sync_compact_from_transcript(
        &self,
        ledger_path: &Path,
        state: &mut LedgerState,
        transcript_path: Option<&str>,
        step_idx: u64,
    ) {
        // 仅当发生大幅步号归零重置（如 >=10 退回 <=3）时才无 transcript 触发 compact，避免并行工具乱序误清空
        if state.last_step >= 10 && step_idx > 0 && step_idx <= 3 {
            state.epoch += 1;
            clear_epoch_state(state);
            self.append_event(
                ledger_path,
                &LedgerEvent::Compact {
                    epoch: state.epoch,
                    transcript_offset: state.transcript_offset,
                    step: step_idx,
                },
            );
        }

        let Some(tp_raw) = transcript_path.map(str::trim).filter(|s| !s.is_empty()) else {
            return;
        };
        let tp = Path::new(tp_raw);
        let Ok(meta) = fs::metadata(tp) else {
            return;
        };
        let len = meta.len();
        if len < state.transcript_offset {
            state.epoch += 1;
            state.transcript_offset = 0;
            clear_epoch_state(state);
            self.append_event(
                ledger_path,
                &LedgerEvent::Compact {
                    epoch: state.epoch,
                    transcript_offset: 0,
                    step: step_idx,
                },
            );
            return;
        }
        if len == state.transcript_offset {
            return;
        }

        let delta = scan_transcript_delta(tp, state.transcript_offset, len);
        if delta.found_checkpoint {
            state.epoch += 1;
            state.transcript_offset = delta.new_offset;
            clear_epoch_state(state);
            self.append_event(
                ledger_path,
                &LedgerEvent::Compact {
                    epoch: state.epoch,
                    transcript_offset: delta.new_offset,
                    step: step_idx,
                },
            );
            return;
        }
        let mut rolled_back = false;
        if !delta.failed_steps.is_empty() {
            let failed_set: HashSet<u64> = delta.failed_steps.into_iter().collect();
            let mut matched_steps = Vec::new();
            for step in failed_set {
                let has_hit = state.reads.iter().any(|r| r.epoch == state.epoch && r.step == step)
                    || state.denies.iter().any(|d| d.epoch == state.epoch && d.step == step);
                if has_hit {
                    matched_steps.push(step);
                }
            }
            matched_steps.sort_unstable();
            for step in matched_steps {
                state.reads.retain(|r| !(r.epoch == state.epoch && r.step == step));
                state.denies.retain(|d| !(d.epoch == state.epoch && d.step == step));
                self.append_event(
                    ledger_path,
                    &LedgerEvent::RollbackStep {
                        step,
                        epoch: state.epoch,
                    },
                );
                rolled_back = true;
            }
        }
        if rolled_back
            || delta.new_offset.saturating_sub(state.transcript_offset) >= TRANSCRIPT_CURSOR_STEP_BYTES
        {
            state.transcript_offset = delta.new_offset;
            self.append_event(
                ledger_path,
                &LedgerEvent::Cursor {
                    epoch: state.epoch,
                    transcript_offset: delta.new_offset,
                },
            );
        }
    }

    pub(super) fn append_event(&self, ledger_path: &Path, ev: &LedgerEvent) {
        let is_new = !ledger_path.exists();
        if let Some(parent) = ledger_path.parent() {
            if let Err(e) = fs::create_dir_all(parent) {
                eprintln!("[ReadLedger][WARN] 创建账本目录失败 ({:?}): {}", parent, e);
                return;
            }
            if is_new {
                prune_old_ledgers(parent, MAX_SESSION_FILES);
            }
        }
        let Ok(mut line) = serde_json::to_string(ev) else {
            return;
        };
        line.push('\n');
        match OpenOptions::new().create(true).append(true).open(ledger_path) {
            Ok(mut f) => {
                if let Err(e) = f.write_all(line.as_bytes()) {
                    eprintln!("[ReadLedger][WARN] 写入账本失败 ({:?}): {}", ledger_path, e);
                }
            }
            Err(e) => {
                eprintln!("[ReadLedger][WARN] 打开账本失败 ({:?}): {}", ledger_path, e);
            }
        }
    }
}

pub(super) fn clear_epoch_state(state: &mut LedgerState) {
    state.reads.clear();
    state.denies.clear();
    state.outlines_sent.clear();
    state.cross_session_reused.clear();
    state.last_step = 0;
}

pub(super) fn load_state(ledger_path: &Path) -> LedgerState {
    let mut state = LedgerState::default();
    let Ok(f) = File::open(ledger_path) else {
        return state;
    };
    let reader = BufReader::new(f);
    for line in reader.lines().map_while(Result::ok) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(ev) = serde_json::from_str::<LedgerEvent>(trimmed) else {
            continue;
        };
        match ev {
            LedgerEvent::Compact {
                epoch,
                transcript_offset,
                ..
            } => {
                state.epoch = epoch;
                state.transcript_offset = transcript_offset;
                clear_epoch_state(&mut state);
            }
            LedgerEvent::Cursor {
                epoch,
                transcript_offset,
            } => {
                if epoch == state.epoch {
                    state.transcript_offset = state.transcript_offset.max(transcript_offset);
                }
            }
            LedgerEvent::Read {
                path,
                start,
                end,
                total_lines,
                mtime_secs,
                mtime_nanos,
                size,
                step,
                epoch,
            } => {
                if epoch == state.epoch {
                    state.last_step = state.last_step.max(step);
                    state.total_reads += 1;
                    state.reads.push(ReadRecord {
                        path,
                        start,
                        end,
                        total_lines,
                        mtime_secs,
                        mtime_nanos,
                        size,
                        step,
                        epoch,
                    });
                }
            }
            LedgerEvent::Invalidate { path, epoch, .. } => {
                if epoch == state.epoch {
                    state.reads.retain(|r| r.path != path);
                    state.denies.retain(|d| d.path != path);
                    state.outlines_sent.retain(|(p, _, _, _)| p != &path);
                    state.cross_session_reused.remove(&path);
                }
            }
            LedgerEvent::RollbackStep { step, epoch } => {
                if epoch == state.epoch {
                    state.reads.retain(|r| r.step != step);
                    state.denies.retain(|d| d.step != step);
                    state.cross_session_reused.retain(|_, s| *s != step);
                }
            }
            LedgerEvent::Deny {
                path,
                start,
                end,
                mtime_secs,
                mtime_nanos,
                size,
                step,
                epoch,
            } => {
                if epoch == state.epoch {
                    state.last_step = state.last_step.max(step);
                    state.total_denies += 1;
                    state.estimated_saved_lines += end.saturating_sub(start) + 1;
                    state.denies.push(DenyRecord {
                        path,
                        start,
                        end,
                        mtime_secs,
                        mtime_nanos,
                        size,
                        step,
                        epoch,
                    });
                }
            }
            LedgerEvent::OutlineSent {
                path,
                mtime_secs,
                mtime_nanos,
                size,
                epoch,
            } => {
                if epoch == state.epoch {
                    state.outlines_sent.insert((path, mtime_secs, mtime_nanos, size));
                }
            }
            LedgerEvent::CrossSessionReuse {
                path, step, epoch, ..
            } => {
                if epoch == state.epoch {
                    state.last_step = state.last_step.max(step);
                    state.cross_session_reused.insert(path, step);
                }
            }
        }
    }
    state
}
