//! CLI `agent-body body awaken <status|pulse|run|settle|stream|drivers>` 处理器（RFC 42）。

use anyhow::Result;

use agent_body::body::awaken_driver::{
    list_awaken_drivers, resolve_awaken_drivers_dir, run_awaken_driver,
};
use agent_body::body::consciousness::{
    consciousness_status_report, list_consciousness_stream, pulse_consciousness,
};
use agent_body::body::consciousness_verify::{settle_awakening, SettleAwakeningInput};
use agent_body::config::Config;
use agent_body::storage::Storage;

use crate::cli_awaken_args::BodyAwakenCommands;

pub(super) fn handle_body_awaken(
    sub: BodyAwakenCommands,
    cfg: &Config,
    storage: &Storage,
) -> Result<()> {
    match sub {
        BodyAwakenCommands::Status { limit, json } => {
            let report = consciousness_status_report(storage, &cfg.consciousness, limit);
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                println!(
                    "🧠 意识觉醒与自动逆熵 [mode={} | effective={} | net={} | channel={}]",
                    report.configured_mode,
                    report.effective_mode,
                    report.network_state,
                    report.dominant_channel
                );
                println!(
                    "  • 自由能 F(t) = {:.1} / θ_eff={:.1} (base={:.1}, Δθ={:+.1}, ignited={}) | 失调={:.1} 摩擦={:.1} 灵性={:.1} 反刍阻尼={:.1}",
                    report.free_energy.free_energy_score,
                    report.effective_ignition_threshold,
                    report.ignition_threshold,
                    report.allostasis_offset,
                    report.free_energy.ignited,
                    report.free_energy.breakdown.dissonance_tension,
                    report.free_energy.breakdown.retro_friction_tension,
                    report.free_energy.breakdown.serendipity_tension,
                    report.free_energy.breakdown.rumination_penalty
                );
                println!(
                    "  • 24h 预算: {} / {} tok | 结晶={} (内感受0-tok自动闭环={}) | 开环脉冲={} | 反刍隔离={} | 累计 ΔF={:.1} (Tier0={:.1} / 结晶={:.1})",
                    report.thermodynamics.tokens_used_24h,
                    report.thermodynamics.daily_token_budget,
                    report.thermodynamics.settled_crystals_total,
                    report.thermodynamics.auto_settled_crystals_total,
                    report.thermodynamics.open_impulses_count,
                    report.thermodynamics.rumination_quarantined_total,
                    report.thermodynamics.cumulative_negentropy_delta,
                    report.thermodynamics.tier0_negentropy_delta,
                    report.thermodynamics.crystal_negentropy_delta
                );
                println!(
                    "  • 主动推断假设: pending={} confirmed={} falsified={} (兑现率={:.1}%) | 内观线程={} (历史结晶={} / 近期证伪={})",
                    report.thermodynamics.hypotheses_pending,
                    report.thermodynamics.hypotheses_confirmed,
                    report.thermodynamics.hypotheses_falsified,
                    report.thermodynamics.prediction_accuracy_pct,
                    report.introspection_thread.thread_continuity_id,
                    report.introspection_thread.prior_crystals.len(),
                    report.introspection_thread.recent_falsifications.len()
                );
                if !report.context_preview.is_empty() {
                    println!("  • 水合实证卡片预览 ({} 项):", report.context_preview.len());
                    for card in report.context_preview.iter().take(3) {
                        let tag_suffix = if card.tags.is_empty() {
                            String::new()
                        } else {
                            format!(" [tags:{}]", card.tags.join(","))
                        };
                        println!(
                            "    - [{}] {} · {}{} | {}",
                            card.kind, card.ref_id, card.title, tag_suffix, card.excerpt
                        );
                    }
                }
                if let Some(imp) = &report.staged_epiphany {
                    println!(
                        "  • 待投递脉冲: {} ({}) — {}",
                        imp.impulse_id, imp.impulse_fp, imp.epiphany_brief_line
                    );
                }
            }
        }
        BodyAwakenCommands::Pulse { dry_run, json } => {
            let out = pulse_consciousness(storage, &cfg.consciousness, dry_run)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&out)?);
            } else {
                println!(
                    "⚡ 三网脉动 [dry_run={} | outcome={} | net={} | ch={}]: F {:.1} -> {:.1} (ΔF={:.1}, Tier0={}, 内感受自动闭环={}, 假设兑现={}, 证伪={})",
                    out.dry_run,
                    out.outcome,
                    out.after.network_state,
                    out.after.dominant_channel,
                    out.before.free_energy_score,
                    out.after.free_energy_score,
                    out.delta_f,
                    out.tier0_repairs_applied,
                    out.auto_settled_impulses,
                    out.hypotheses_confirmed,
                    out.hypotheses_falsified
                );
                println!("  • {}", out.message);
                if let Some(imp) = &out.impulse {
                    println!(
                        "  • 晨间顿悟 ({} B): {}",
                        imp.epiphany_brief_line.len(),
                        imp.epiphany_brief_line
                    );
                }
            }
        }
        BodyAwakenCommands::Run {
            driver,
            impulse_id,
            max_tokens,
            dry_run,
            json,
        } => {
            let out = run_awaken_driver(
                storage,
                &cfg.consciousness,
                driver.as_deref(),
                impulse_id.as_deref(),
                None,
                max_tokens,
                dry_run,
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&out)?);
            } else {
                println!(
                    "🔌 外置觉醒驱动 [{} | model={} | outcome={}]: {}",
                    out.driver_id, out.driver_model, out.settlement.status, out.settlement.reason
                );
                println!(
                    "  • hydrated_cards={} | verified_refs={} | ΔF={:.1} | tokens={}",
                    out.context_cards_hydrated,
                    out.settlement.verified_refs.len(),
                    out.settlement.delta_f,
                    out.settlement.tokens_spent
                );
            }
        }
        BodyAwakenCommands::Settle {
            impulse_id,
            summary,
            evidence_refs,
            resolved_conflicts,
            note,
            prediction,
            tokens_spent,
            driver_id,
            dry_run,
            json,
        } => {
            let out = settle_awakening(
                storage,
                &cfg.consciousness,
                SettleAwakeningInput {
                    impulse_id,
                    monologue_summary: summary,
                    evidence_refs,
                    resolved_conflicts,
                    proposed_memory_note: note,
                    expected_prediction: prediction,
                    tokens_spent,
                    driver_id,
                    dry_run,
                },
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&out)?);
            } else {
                println!(
                    "🧭 传出副本结案 [{} | accepted={} | dry_run={}]: {}",
                    out.status, out.accepted, out.dry_run, out.reason
                );
                if let Some(mid) = &out.crystal_memory_id {
                    println!("  • 结晶记忆 ID: {mid}");
                }
                if let (Some(hid), Some(hpred)) = (&out.hypothesis_id, &out.hypothesis_predicate) {
                    println!("  • 前向假设已登记: {hid} -> {hpred}");
                } else if let Some(hpred) = &out.hypothesis_predicate {
                    println!("  • 前向假设预览: {hpred}");
                }
            }
        }
        BodyAwakenCommands::Stream { limit, json } => {
            let events = list_consciousness_stream(storage, limit, None);
            if json {
                println!("{}", serde_json::to_string_pretty(&events)?);
            } else if events.is_empty() {
                println!("（body_consciousness 事件流暂无记录）");
            } else {
                for ev in &events {
                    println!("[{}] {} — {}", ev.occurred_at, ev.event_type, ev.summary);
                }
            }
        }
        BodyAwakenCommands::Drivers { json } => {
            let dir = resolve_awaken_drivers_dir(&cfg.consciousness.drivers_dir);
            let drivers = list_awaken_drivers(&dir)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&drivers)?);
            } else if drivers.is_empty() {
                println!("（未发现可用 awaken_driver.v1 驱动: {}）", dir.display());
            } else {
                for d in &drivers {
                    let pin = if d.sha256_verified {
                        "SHA256_OK"
                    } else {
                        "SHA256_MISMATCH"
                    };
                    println!(
                        "  • {:18} [{} | {}] {} ({})",
                        d.driver_id, d.tier, pin, d.display_name, d.version
                    );
                }
            }
        }
    }
    Ok(())
}
