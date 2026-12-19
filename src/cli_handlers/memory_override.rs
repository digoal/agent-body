use anyhow::Result;

use agent_body::memory::{
    MemoryOverrideEngine, MemoryOverrideMode, MemoryOverrideRequest,
};
use agent_body::storage::Storage;

use crate::cli_memory_args::{MemoryConflictsArgs, MemoryOverrideArgs};

pub(crate) fn handle_memory_conflicts(
    args: MemoryConflictsArgs,
    storage: &Storage,
) -> Result<()> {
    let t0 = std::time::Instant::now();
    let report = MemoryOverrideEngine::list_conflicts(
        storage,
        args.limit,
        args.query.as_deref(),
    )?;
    let out = if args.json {
        serde_json::to_string_pretty(&report)?
    } else {
        let mut s = format!(
            "记忆冲突与隔离区巡检 (活跃矛盾对: {}, 隔离记忆: {}):\n",
            report.conflict_count, report.quarantined_count
        );
        if report.conflicts.is_empty() && report.quarantined.is_empty() {
            s.push_str("  ✅ 当前无语义矛盾或隔离区记忆。\n");
        }
        if !report.conflicts.is_empty() {
            s.push_str("\n⚠️ 矛盾对明细:\n");
            for (idx, pair) in report.conflicts.iter().enumerate() {
                s.push_str(&format!(
                    "\n  [{}] 原因: {}\n  A: {} (v{}, {}, trust={}) {}\n  B: {} (v{}, {}, trust={}) {}\n  建议: {}\n",
                    idx + 1,
                    pair.conflict_reason,
                    pair.side_a.id,
                    pair.side_a.version,
                    pair.side_a.status,
                    pair.side_a.trust_level,
                    pair.side_a.content,
                    pair.side_b.id,
                    pair.side_b.version,
                    pair.side_b.status,
                    pair.side_b.trust_level,
                    pair.side_b.content,
                    pair.suggested_resolution,
                ));
            }
        }
        if !report.quarantined.is_empty() {
            s.push_str("\n🔒 隔离区记忆摘要:\n");
            for q in &report.quarantined {
                s.push_str(&format!(
                    "  - {} (v{}, {}, trust={}, refs=[{}]) {}\n",
                    q.id,
                    q.version,
                    q.status,
                    q.trust_level,
                    q.contradiction_refs.join(", "),
                    q.content_preview
                ));
            }
        }
        s.push_str("\n💡 覆盖指引:\n");
        s.push_str("  - 选定已有记忆胜出: agent-body memory override --keep <WINNER_ID> [--retire <LOSER_ID>]\n");
        s.push_str("  - 写入新权威记忆覆盖: agent-body memory override --supersede <ID_A> --supersede <ID_B> --content \"正确结论\"\n");
        s
    };
    print!("{out}");
    if !out.ends_with('\n') {
        println!();
    }
    agent_body::benchmark::ledger::EffectivenessLedger::record_channel_call(
        storage.provider().as_ref(),
        "cli",
        "body_state:memory_conflicts",
        &out,
        t0.elapsed().as_micros() as i64,
    );
    Ok(())
}

pub(crate) fn handle_memory_override(
    args: MemoryOverrideArgs,
    storage: &Storage,
) -> Result<()> {
    let t0 = std::time::Instant::now();
    let mode = if args.content.as_deref().is_some_and(|s| !s.trim().is_empty()) {
        Some(MemoryOverrideMode::ReplaceWithNew)
    } else if args.keep.as_deref().is_some_and(|s| !s.trim().is_empty()) {
        Some(MemoryOverrideMode::KeepExisting)
    } else {
        None
    };

    let mut retire_ids = args.retire;
    retire_ids.extend(args.supersede);

    let res = MemoryOverrideEngine::execute_override(
        storage,
        MemoryOverrideRequest {
            mode,
            winner_id: args.keep,
            retire_ids,
            content: args.content,
            memory_type: args.r#type,
            summary: args.summary,
            tags: args.tag,
            evidence_refs: args.evidence,
            expected_version: args.expected_version,
            trust_level: args.trust_level,
            reason: args.reason,
            expires_at: args.expires_at,
        },
        "cli",
    )?;

    let out = if args.json {
        serde_json::to_string_pretty(&res)?
    } else {
        let mut s = format!(
            "✅ 记忆权威覆盖完成 (mode={}, action={}):\n  - 权威记忆: {} (v{}, trust={})\n  - 内容预览: {}\n  - 已淘汰ID: [{}]\n",
            res.mode,
            res.action_taken,
            res.canonical_memory_id,
            res.canonical_version,
            res.canonical_trust_level,
            res.canonical_content_preview,
            res.retired_ids.join(", "),
        );
        if !res.unblocked_ids.is_empty() {
            s.push_str(&format!(
                "  - 同步解除隔离: [{}]\n",
                res.unblocked_ids.join(", ")
            ));
        }
        if !res.remaining_contradictions.is_empty() {
            s.push_str(&format!(
                "  - ⚠️ 仍与其它活跃记忆存在冲突: [{}]\n",
                res.remaining_contradictions.join(", ")
            ));
        }
        s
    };
    print!("{out}");
    if !out.ends_with('\n') {
        println!();
    }
    agent_body::benchmark::ledger::EffectivenessLedger::record_channel_call(
        storage.provider().as_ref(),
        "cli",
        "body_state:memory_override",
        &out,
        t0.elapsed().as_micros() as i64,
    );
    Ok(())
}
