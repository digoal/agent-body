use super::adapters::parse_transcript_file;
use super::aggregator::{aggregate_agent, aggregate_edges, aggregate_session, EdgeKind};
use super::rules::{diagnose_events, EagleThresholds};
use super::{EagleEvent, EagleKind, LEGACY_AGENT_ID};

fn ev(kind: EagleKind, name: &str, ok: bool, out_bytes: u64, ref_hash: &str) -> EagleEvent {
    EagleEvent {
        ts: "2026-11-29T10:00:00Z".to_string(),
        agent_id: "agt-111".to_string(),
        session_id: "s-1".to_string(),
        client: "agy".to_string(),
        kind,
        name: name.to_string(),
        ok,
        elapsed_us: 1200,
        in_bytes: 50,
        out_bytes,
        est_tokens: out_bytes / 3,
        hits: None,
        ref_hash: ref_hash.to_string(),
        context_tokens: None,
        distilled: false,
        blocked: false,
    }
}

#[test]
fn parses_agy_and_incremental_cache_matches_full() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let p = dir.path().join("transcript_full.jsonl");
    let cache_dir = dir.path().join("cache");
    std::env::set_var("AGENT_BODY_EAGLE_CACHE", &cache_dir);

    let line1 = r#"{"type":"PLANNER_RESPONSE","created_at":"2026-11-29T10:00:00Z","model":"gemini","input_tokens":1000,"cache_read_tokens":2000,"output_tokens":50,"tool_calls":[{"name":"read_file","args":{"Path":"/root/a/SKILL.md"}}]}"#;
    let line2 = r#"{"type":"GENERIC","created_at":"2026-11-29T10:00:01Z","content":"skill body content"}"#;
    std::fs::write(&p, format!("{}\n{}\n", line1, line2))?;

    let (evs1, m1) = parse_transcript_file(&p, Some("agy"), Some("agt-1"), None, true)?;
    assert!(!m1.cache_hit);
    assert_eq!(evs1.len(), 2);
    assert_eq!(evs1[0].kind, EagleKind::LlmTurn);
    assert_eq!(evs1[0].context_tokens, Some(3000));
    assert_eq!(evs1[1].kind, EagleKind::SkillRead);
    assert_eq!(evs1[1].name, "a");

    // Append another line + malformed line
    let line3 = r#"{"type":"CHECKPOINT","created_at":"2026-11-29T10:00:02Z"}"#;
    let line4 = "{not-json";
    let mut f = std::fs::OpenOptions::new().append(true).open(&p)?;
    use std::io::Write;
    writeln!(f, "{}", line3)?;
    writeln!(f, "{}", line4)?;

    let (evs_inc, m_inc) = parse_transcript_file(&p, Some("agy"), Some("agt-1"), None, true)?;
    let (evs_full, m_full) = parse_transcript_file(&p, Some("agy"), Some("agt-1"), None, false)?;
    assert_eq!(evs_inc, evs_full);
    assert_eq!(m_inc.unknown_count, m_full.unknown_count);
    assert_eq!(m_inc.unknown_count, 1);

    std::env::remove_var("AGENT_BODY_EAGLE_CACHE");
    Ok(())
}

#[test]
fn parses_claude_transcript_tools_and_errors() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let p = dir.path().join("sess-1.jsonl");
    let l1 = r#"{"type":"assistant","timestamp":"2026-11-29T10:00:00Z","message":{"model":"claude","usage":{"input_tokens":500,"cache_read_input_tokens":1000,"output_tokens":30},"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}]}}"#;
    let l2 = r#"{"type":"user","timestamp":"2026-11-29T10:00:01Z","message":{"content":[{"type":"tool_result","tool_use_id":"t1","is_error":true,"content":"Command failed"}]}}"#;
    std::fs::write(&p, format!("{}\n{}\n", l1, l2))?;

    let (evs, _) = parse_transcript_file(&p, Some("claude"), None, None, false)?;
    assert_eq!(evs.len(), 2);
    assert_eq!(evs[0].agent_id, LEGACY_AGENT_ID);
    assert_eq!(evs[1].kind, EagleKind::Tool);
    assert_eq!(evs[1].name, "Bash");
    assert!(!evs[1].ok);
    Ok(())
}

#[test]
fn aggregates_session_agent_and_edges() {
    let mut e1 = ev(EagleKind::LlmTurn, "gemini", true, 0, "");
    e1.context_tokens = Some(160_000);
    let e2 = ev(EagleKind::Mcp, "body_memory_search", true, 500, "h1");
    let mut e3 = ev(EagleKind::Hook, "pre_tool", true, 0, "h2");
    e3.blocked = true;
    e3.ok = false;
    let mut e4 = ev(EagleKind::Tool, "run_command", true, 2000, "h3");
    e4.agent_id = "".to_string(); // should normalize to legacy in agent aggregation

    let events = vec![e1, e2, e3, e4];
    let sess = aggregate_session(&events, 200_000);
    assert_eq!(sess.llm_turns, 1);
    assert_eq!(sess.peak_context_tokens, 160_000);
    assert_eq!(sess.watermark_curve.len(), 1);

    let edges = aggregate_edges(&events);
    assert!(edges.iter().any(|x| x.edge == EdgeKind::Llm && x.calls == 1));
    assert!(edges.iter().any(|x| x.edge == EdgeKind::Mcp && x.calls == 1));
    assert!(edges.iter().any(|x| x.edge == EdgeKind::Hook && x.blocked == 1));

    let leg = aggregate_agent(&events, Some(""));
    assert_eq!(leg.agent_id, LEGACY_AGENT_ID);
    assert_eq!(leg.total_events, 1);
}

#[test]
fn rules_r1_to_r7_positive_and_negative() {
    let th = EagleThresholds::default();

    // Negative: clean session -> 0 findings, all scores 100
    let clean = vec![
        ev(EagleKind::LlmTurn, "gemini", true, 0, ""),
        ev(EagleKind::Tool, "read_file", true, 512, "f1"),
        ev(EagleKind::Tool, "run_command", true, 256, "c1"),
    ];
    let rep_clean = diagnose_events(&clean, &th);
    assert!(rep_clean.findings.is_empty(), "{:?}", rep_clean.findings);
    assert_eq!(rep_clean.scores.efficiency.score, 100);
    assert_eq!(rep_clean.scores.stability.score, 100);
    assert_eq!(rep_clean.scores.context_quality.score, 100);

    // Positive: trigger R1..R7
    let mut dirty = Vec::new();
    // R1: 3 reads same hash
    for _ in 0..3 {
        dirty.push(ev(EagleKind::Tool, "read_file", true, 100, "same_file"));
    }
    // R2: 3 consecutive failures
    for _ in 0..3 {
        dirty.push(ev(EagleKind::Tool, "run_command", false, 100, "bad_cmd"));
    }
    // R3: emergency watermark
    let mut em = ev(EagleKind::LlmTurn, "gemini", true, 0, "");
    em.context_tokens = Some(170_000);
    dirty.push(em);
    // R4: 5 memory recalls with 4 zero hits (80% > 60%)
    for i in 0..5 {
        let mut r = ev(EagleKind::MemoryRecall, "body_memory_search", true, 0, "q");
        r.hits = Some(if i == 0 { 2 } else { 0 });
        dirty.push(r);
    }
    // R5: large undistilled output
    dirty.push(ev(EagleKind::Tool, "run_command", true, 32_768, "big"));
    // R6: 4 hooks with 2 blocked (50% > 25%)
    for i in 0..4 {
        let mut h = ev(EagleKind::Hook, "pre_tool", i % 2 == 0, 0, "hk");
        h.blocked = i % 2 == 1;
        dirty.push(h);
    }
    // R7: 3 skills read, none used afterward
    for s in ["skill-alpha", "skill-beta", "skill-gamma"] {
        dirty.push(ev(EagleKind::SkillRead, s, true, 100, s));
    }

    let rep = diagnose_events(&dirty, &th);
    let ids: Vec<&str> = rep.findings.iter().map(|f| f.rule_id.as_str()).collect();
    for expected in ["R1", "R2", "R3", "R4", "R5", "R6", "R7"] {
        assert!(ids.contains(&expected), "missing {}: {:?}", expected, ids);
    }
    assert!(rep.scores.efficiency.score < 100);
    assert!(rep.scores.stability.score < 100);
    assert!(rep.scores.context_quality.score < 100);
}
