//! Phase 96: Eagle 鹰眼 CLI 子命令（自 `governance/audit.rs` 拆出）
//!
//! 拆分原因：`audit.rs` 因 Phase 92~96 连续新增 Eagle 子命令逼近 1000 行生产红线，
//! 按「预防性拆分高水位模块」规约把 Eagle 命令树独立成模块。
//!
//! 覆盖：Session / Agent / Trend / Diagnose / Efficiency / Remedy / Effect /
//! Attribution（Phase 94 归因）/ Contribution（Phase 95 净贡献趋势）/ Roi（Phase 96 净值账）。

use anyhow::Result;
use agent_body::storage::Storage;

use crate::cli_args::EagleCommands;

/// 处理 `audit eagle <子命令>`
pub(super) fn handle_eagle(subcommand: EagleCommands, storage: &Storage) -> Result<()> {
        use agent_body::audit::eagle::{
            aggregate_agent, aggregate_session, collect_events, diagnose_events,
            EagleThresholds,
        };
        match subcommand {
            EagleCommands::Session { path, client, agent_id, json } => {
                let pbuf = path.as_deref().map(std::path::PathBuf::from);
                let (events, metas) = collect_events(
                    None,
                    pbuf.as_deref(),
                    client.as_deref(),
                    agent_id.as_deref(),
                    1,
                    None,
                )?;
                let th = EagleThresholds::default();
                let rep = aggregate_session(&events, th.context_window_tokens);
                if json {
                    println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "meta": metas, "session": rep }))?);
                } else {
                    println!(
                        "🦅 Eagle Session: {} | agent={} | client={} | turns={} | tools={} | peak_ctx={} | out={}B | unknown={}",
                        rep.session_id, rep.agent_id, rep.client, rep.llm_turns, rep.tool_calls, rep.peak_context_tokens, rep.total_out_bytes, rep.unknown_events
                    );
                    for t in rep.top_tools.iter().take(6) {
                        println!("  - {:<22} calls={:<4} fail={:<3} out={}B", t.name, t.calls, t.failures, t.out_bytes);
                    }
                }
            }
            EagleCommands::Agent { agent_id, client, latest, window, json } => {
                let (events, _) = collect_events(
                    Some(storage),
                    None,
                    client.as_deref(),
                    agent_id.as_deref(),
                    latest,
                    Some(&window),
                )?;
                let rep = aggregate_agent(&events, agent_id.as_deref());
                if json {
                    println!("{}", serde_json::to_string_pretty(&rep)?);
                } else {
                    println!(
                        "🦅 Eagle Agent: {} | sessions={} | events={} | fail_rate={:.1}% | est_tok={}",
                        rep.agent_id, rep.sessions, rep.total_events, rep.failure_rate_pct, rep.total_est_tokens
                    );
                    for ed in &rep.edges {
                        println!(
                            "  - edge={:<5} calls={:<5} fail={:<3} ({:.1}%) p50={}us p95={}us bytes={}",
                            ed.edge.as_str(), ed.calls, ed.failures, ed.fail_rate_pct, ed.p50_us, ed.p95_us, ed.total_bytes
                        );
                    }
                }
            }
            EagleCommands::Trend { agent_id, latest, window, json } => {
                let (events, _) = collect_events(
                    Some(storage),
                    None,
                    None,
                    agent_id.as_deref(),
                    latest,
                    Some(&window),
                )?;
                let rep = aggregate_agent(&events, agent_id.as_deref());
                if json {
                    println!("{}", serde_json::to_string_pretty(&rep.daily_trend)?);
                } else {
                    println!("📈 Eagle Trend (agent={}):", rep.agent_id);
                    for b in &rep.daily_trend {
                        println!("  {} | calls={} | fail={} | out={}B | est_tok={}", b.date, b.calls, b.failures, b.out_bytes, b.est_tokens);
                    }
                }
            }
            EagleCommands::Diagnose { path, client, agent_id, latest, window, json } => {
                let pbuf = path.as_deref().map(std::path::PathBuf::from);
                let (events, _) = collect_events(
                    if pbuf.is_some() { None } else { Some(storage) },
                    pbuf.as_deref(),
                    client.as_deref(),
                    agent_id.as_deref(),
                    latest,
                    Some(&window),
                )?;
                let th = EagleThresholds::default();
                let rep = diagnose_events(&events, &th);
                if json {
                    println!("{}", serde_json::to_string_pretty(&rep)?);
                } else {
                    println!(
                        "🩺 Eagle Diagnose ({} events) | efficiency={} | stability={} | context_quality={} | recall_used_signal={}",
                        rep.total_events,
                        rep.scores.efficiency.score,
                        rep.scores.stability.score,
                        rep.scores.context_quality.score,
                        rep.recall_used_weak_signal
                    );
                    if rep.findings.is_empty() {
                        println!("  ✅ 未命中 R1~R7 异常规则");
                    } else {
                        for f in &rep.findings {
                            println!("  [{}][{}] {} — {} | 处方: {}", f.rule_id, f.severity, f.title, f.evidence, f.prescription);
                        }
                    }
                }
            }
            EagleCommands::Efficiency {
                agent_id,
                window,
                top_n,
                json,
            } => {
                let rep = agent_body::audit::eagle::efficiency::build_efficiency_profile_from_storage(
                    storage.provider().as_ref(),
                    agent_id.as_deref(),
                    &window,
                    top_n,
                )
                .map_err(|e| anyhow::anyhow!("{}", e))?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&rep)?);
                } else {
                    println!(
                        "🦅 Eagle 效能画像: agent={} | window={} | events={} | sessions={}",
                        rep.agent_id, rep.window, rep.total_events, rep.loop_profile.sessions
                    );
                    println!(
                        "-- Token 账 -- 审计口径: {}B / {} tok | 账本口径: baseline={} body={} saved={}",
                        rep.token.audited_out_bytes,
                        rep.token.audited_est_tokens,
                        rep.token.ledger_baseline_tokens,
                        rep.token.ledger_body_tokens,
                        rep.token.ledger_saved_tokens
                    );
                    println!(
                        "-- Loop 画像 -- 动作重复率={:.1}% | 失败重试={} | 本体依赖={:.1}% | 浪费调用={} ({:.1}%)",
                        rep.loop_profile.repeat_ratio * 100.0,
                        rep.loop_profile.retry_after_failure,
                        rep.loop_profile.body_dependence * 100.0,
                        rep.loop_profile.wasted_calls,
                        rep.loop_profile.wasted_ratio * 100.0
                    );
                    println!(
                        "-- Context 质量 -- 召回={}次 零命中={}次({:.1}%) | 大输出={}次 | 已蒸馏={}次",
                        rep.context.recall_calls,
                        rep.context.zero_hit_calls,
                        rep.context.zero_hit_rate * 100.0,
                        rep.context.large_output_calls,
                        rep.context.distilled_calls
                    );
                    println!("-- 当前活跃会话 ({} 个) --", rep.active_sessions.len());
                    for s in &rep.active_sessions {
                        let icon = match s.status.as_str() {
                            "active" => "🟢",
                            "error" => "🔴",
                            _ => "⚪",
                        };
                        println!(
                            "  {} {:<14} agent={:<18} client={:<10} 事件={} 失败={} 静默={}s 当前={} p95={:.1}ms",
                            icon,
                            &s.session_id[..s.session_id.len().min(12)],
                            s.agent_id,
                            s.client,
                            s.event_count,
                            s.error_count,
                            s.idle_secs,
                            s.current_action,
                            s.p95_elapsed_ms
                        );
                    }
                    if rep.active_sessions.is_empty() {
                        println!("  (当前无活跃会话)");
                    }
                    println!("-- 动作指纹 Top-{} (pg_stat_statements 风格) --", rep.fingerprints.len());
                    for (i, f) in rep.fingerprints.iter().enumerate() {
                        println!(
                            "  #{:<2} {:<32} [{}] calls={:<5} err={:<3} p95={:.1}ms tok={} 重复={} 浪费≈{}",
                            i + 1,
                            f.fingerprint,
                            f.scope,
                            f.calls,
                            f.errors,
                            f.p95_time_ms,
                            f.total_est_tokens,
                            f.repeat_calls,
                            f.waste_tokens
                        );
                    }
                    println!("-- 浪费点 Top-{} --", rep.waste_points.len());
                    for w in &rep.waste_points {
                        let icon = match w.severity.as_str() {
                            "critical" => "🔴",
                            "warn" => "🟠",
                            _ => "🔵",
                        };
                        println!("  {} [{}] {}", icon, w.kind, w.target);
                        println!("      证据: {}", w.evidence);
                        println!("      处方: {}", w.prescription);
                    }
                    if rep.prescriptions.is_empty() {
                        println!("  (无浪费点，画像健康)");
                    }
                    println!("-- 会话级处方 Top-{} (可回灌给 Agent) --", rep.remedies.len());
                    for r in &rep.remedies {
                        let icon = match r.severity.as_str() {
                            "critical" => "🔴",
                            "warn" => "🟠",
                            _ => "🔵",
                        };
                        println!(
                            "  {} 会话 {} (agent={}, 发现 {} 条, ≈{} tok)",
                            icon,
                            &r.conv_id[..r.conv_id.len().min(12)],
                            r.agent_id,
                            r.findings.len(),
                            r.est_tokens
                        );
                        for f in &r.findings {
                            println!("      · [{}] {}", f.kind, f.evidence);
                        }
                    }
                    if rep.remedies.is_empty() {
                        println!("  (无会话级处方)");
                    }
                }
            }
            EagleCommands::Effect { conv_id, json } => {
                use agent_body::audit::eagle::effect;
                // 尽力测量待测记录（窗口走满才下结论）并写回账本
                let now_ts = chrono::Utc::now().timestamp();
                let (effects, newly_measured) =
                    effect::load_measured_effects(storage, conv_id.as_deref(), now_ts);
                effect::persist_effects(&newly_measured);
                let summary = effect::summarize(&effects);

                if json {
                    let payload = serde_json::json!({
                        "summary": summary,
                        "effects": effects,
                        "measured_now": newly_measured.len(),
                        "note": "前后对比，非严格 A/B（无对照组、无随机化）；样本不足一律判 insufficient_data",
                    });
                    println!("{}", serde_json::to_string_pretty(&payload)?);
                } else {
                    println!(
                        "🧪 处方疗效 | 记录 {} 条 | 有效 {} | 改善 {} | 无效 {} | 恶化 {} | 数据不足 {} | 待测 {} | 可判定有效率 {:.1}%",
                        summary.total,
                        summary.effective,
                        summary.improved,
                        summary.ineffective,
                        summary.worsened,
                        summary.insufficient_data,
                        summary.pending,
                        summary.effectiveness_rate
                    );
                    println!("   (前后对比，非严格 A/B；会话结束即无结论)");
                    for eff in &effects {
                        let icon = match eff.verdict.as_str() {
                            "effective" => "🟢",
                            "improved" => "🔵",
                            "ineffective" => "🟠",
                            "worsened" => "🔴",
                            "insufficient_data" => "⚪",
                            _ => "⏳",
                        };
                        println!(
                            "  {} 会话 {} | {} | {} | 判定={}",
                            icon,
                            &eff.conv_id[..eff.conv_id.len().min(12)],
                            eff.kind,
                            &eff.action_fingerprint[..eff.action_fingerprint.len().min(36)],
                            eff.verdict
                        );
                        println!("      {}", eff.note);
                    }
                    if effects.is_empty() {
                        println!("  (暂无疗效记录：需先由 Phase 91 开出处方并回灌)");
                    }
                }
            }
            EagleCommands::Attribution { conv_id, json } => {
                use agent_body::audit::eagle::{attribution, effect};
                let now_ts = chrono::Utc::now().timestamp();
                let (effects, _) =
                    effect::load_measured_effects(storage, conv_id.as_deref(), now_ts);
                let results = attribution::attribute_from_storage(storage, &effects, now_ts);
                let summary = attribution::summarize_attributions(&results);

                if json {
                    let payload = serde_json::json!({
                        "summary": summary,
                        "attributions": results,
                        "note": "观察性双重差分（DiD）：处理组=被处方形态，对照组=同期同会话未被任何处方针对的同口径形态；无随机化，设计偏向低估归因",
                    });
                    println!("{}", serde_json::to_string_pretty(&payload)?);
                } else {
                    println!(
                        "🧭 处方归因（DiD 净贡献） | 处方 {} 条 | 可归因 {} | 不可归因 {} | 反向 {} | 无对照 {} | 数据不足 {} | 待测 {} | 净贡献率 {:.1}% | 平均净差 {:+.1}pp",
                        summary.total,
                        summary.attributed,
                        summary.not_attributed,
                        summary.contradicted,
                        summary.insufficient_control,
                        summary.insufficient_data,
                        summary.pending,
                        summary.attribution_rate,
                        summary.avg_did
                    );
                    println!("   (观察性 DiD，无随机化；对照组 = 同期同会话未被处方的同口径形态；设计偏向低估归因)");
                    for r in &results {
                        let icon = match r.verdict.as_str() {
                            "attributed" => "🟢",
                            "not_attributed" => "⚪",
                            "contradicted" => "🔴",
                            "insufficient_control" => "🟠",
                            "insufficient_data" => "⚪",
                            _ => "⏳",
                        };
                        let control = if r.control_fingerprint.is_empty() {
                            "无对照".to_string()
                        } else {
                            format!(
                                "{} {} → {}",
                                &r.control_fingerprint[..r.control_fingerprint.len().min(30)],
                                attribution::fmt_rate(
                                    r.control_before_hits,
                                    r.control_before_calls
                                ),
                                attribution::fmt_rate(r.control_after_hits, r.control_after_calls)
                            )
                        };
                        println!(
                            "  {} 会话 {} | {} | 处理组 {} → {} | 对照组 {} | 净差 {:+.1}pp | 判定={}",
                            icon,
                            &r.conv_id[..r.conv_id.len().min(12)],
                            r.kind,
                            attribution::fmt_rate(
                                r.treatment_before_hits,
                                r.treatment_before_calls
                            ),
                            attribution::fmt_rate(r.treatment_after_hits, r.treatment_after_calls),
                            control,
                            r.did_estimate * 100.0,
                            r.verdict
                        );
                        println!("      {}", r.note);
                    }
                    if results.is_empty() {
                        println!("  (暂无可归因处方：需先开出处方并回灌，且会话内存在可作对照的其它动作形态)");
                    }
                }
            }
            EagleCommands::Contribution {
                agent_id,
                days,
                json,
            } => {
                use agent_body::audit::eagle::contribution;
                let now_ts = chrono::Utc::now().timestamp();
                let report =
                    contribution::build_report_from_storage(storage, agent_id.as_deref(), days, now_ts);
                let s = &report.summary;

                if json {
                    println!("{}", serde_json::to_string_pretty(&report)?);
                } else {
                    let trend_icon = match s.trend.as_str() {
                        "improving" => "🟢 增强",
                        "weakening" => "🔴 走弱",
                        "flat" => "⚪ 持平",
                        _ => "⏳ 样本不足",
                    };
                    let unmeasured_note = if s.token_unmeasured > 0 {
                        format!("（其中 {} 条无 token 计量，未计入）", s.token_unmeasured)
                    } else {
                        String::new()
                    };
                    let tokens = match s.cumulative_net_avoided_tokens {
                        Some(v) => format!("{} tok{}", v, unmeasured_note),
                        None => format!("不可估（无 token 计量）{}", unmeasured_note),
                    };
                    println!(
                        "📈 本体净贡献趋势（Phase 95） | 窗口 {} | 对象 {}",
                        report.window, report.agent_id
                    );
                    println!(
                        "   累计净贡献: 避免 {:.1} 次 · 反向超额 {:.1} 次 · 净额 {:+.1} 次 · token {}",
                        s.cumulative_avoided_calls,
                        s.cumulative_excess_calls,
                        s.cumulative_net_avoided_calls,
                        tokens
                    );
                    println!(
                        "   处方 {} | 可判定 {} | 可归因 {} | 不可归因 {} | 反向 {} | 无对照 {} | 数据不足 {} | 待观测 {} | 归因率 {:.1}%",
                        s.total,
                        s.decidable,
                        s.attributed,
                        s.not_attributed,
                        s.contradicted,
                        s.insufficient_control,
                        s.insufficient_data,
                        s.pending,
                        s.attribution_rate
                    );
                    println!("   趋势: {} | {}", trend_icon, s.trend_note);
                    if !report.daily.is_empty() {
                        println!("-- 按 UTC 日 --");
                        for d in &report.daily {
                            let tok = match d.net_avoided_tokens {
                                Some(v) => format!("{} tok", v),
                                None => "不可估".to_string(),
                            };
                            let tok = if d.token_unmeasured > 0 {
                                format!("{}（{} 条无计量）", tok, d.token_unmeasured)
                            } else {
                                tok
                            };
                            println!(
                                "  {} | 处方 {} | 可判定 {} | 可归因 {} | 净避免 {:+.1} 次 | {} | 方向 {}",
                                d.day,
                                d.prescriptions,
                                d.decidable,
                                d.attributed,
                                d.net_avoided_calls,
                                tok,
                                d.trend
                            );
                        }
                    }
                    if !report.by_agent.is_empty() {
                        println!("-- 按 Agent --");
                        for a in &report.by_agent {
                            println!(
                                "  {} | 处方 {} | 可判定 {} | 可归因 {} | 反向 {} | 净避免 {:+.1} 次 | 份额 {:.1}%",
                                a.agent_id,
                                a.prescriptions,
                                a.decidable,
                                a.attributed,
                                a.contradicted,
                                a.net_avoided_calls,
                                a.share_pct
                            );
                        }
                    }
                    if s.overlapping_count > 0 {
                        println!(
                            "⚠️ 观测窗重叠处方 {} 条（存在重复计量风险，已逐条标记）",
                            s.overlapping_count
                        );
                    }
                    if report.truncated {
                        println!(
                            "⚠️ 触发扫描上限（扫描上限截断 {} 条 / 会话无事件跳过 {} 条 / 会话上限截断 {} 个），本报告为部分聚合",
                            report.truncated_effects.saturating_sub(s.skipped_no_events),
                            s.skipped_no_events,
                            report.truncated_sessions
                        );
                    }
                    println!("-- 口径 --\n   {}", report.basis_note);
                    println!("-- 诚实性纪律 --");
                    for (i, d) in report.discipline.iter().enumerate() {
                        println!("   {}. {}", i + 1, d);
                    }
                    if s.total == 0 {
                        println!("  (暂无处方记录：需先由 Phase 91 开出处方并回灌)");
                    }
                }
            }
            EagleCommands::Roi { days, json } => {
                use agent_body::audit::eagle::roi;
                let now_ts = chrono::Utc::now().timestamp();
                let report = roi::build_roi_from_storage(storage, days, now_ts);
                let s = &report.summary;

                if json {
                    println!("{}", serde_json::to_string_pretty(&report)?);
                } else {
                    let verdict_icon = match s.verdict.as_str() {
                        "positive" => "🟢",
                        "negative" => "🔴",
                        "neutral" => "⚪",
                        _ => "⏳",
                    };
                    let fmt_opt = |v: Option<i64>| match v {
                        Some(x) => format!("{:+} tok", x),
                        None => "不可估".to_string(),
                    };
                    let fmt_roi = |v: Option<f64>| match v {
                        Some(x) => format!("{:.1}%", x),
                        None => "不可估".to_string(),
                    };
                    println!(
                        "💰 本体净值账（Phase 96：省了多少 − 自己花了多少） | 窗口 {} 天 | 全局口径",
                        s.window_days
                    );
                    println!("-- 收益（两套口径，不可相加）--");
                    println!(
                        "   A 口径（DiD 实测反推，偏保守）: 净避免 {} | 可判定处方 {}",
                        fmt_opt(s.benefit.did_net_avoided_tokens),
                        s.benefit.did_decidable
                    );
                    println!(
                        "   B 口径（规则裸奔基线，偏乐观）: 节省 {} | 记账调用 {}",
                        s.benefit.ledger_saved_tokens, s.benefit.ledger_calls
                    );
                    println!("-- 成本（与收益同口径成对）--");
                    println!(
                        "   ① 注入 Agent 上下文 {}（口径 {}｜实测 {} tok / {} 次，重建 {} tok / {} 条）",
                        s.cost.injection_tokens,
                        s.injection.adopted,
                        s.injection.measured_tokens,
                        s.injection.measured_count,
                        s.injection.reconstructed_tokens,
                        s.injection.reconstructed_count
                    );
                    println!(
                        "   ② 本体调用输出 {}（{} 次调用）",
                        s.cost.body_output_tokens, s.cost.body_output_calls
                    );
                    println!(
                        "   ③ 本体处理延迟 P95 {}us / 均值 {}us（{} 次 hook，其中 {} 次有耗时计量；单列不折算成 token）",
                        s.cost.body_hook_p95_us,
                        s.cost.body_hook_avg_us,
                        s.cost.body_hook_calls,
                        s.cost.body_hook_measured_calls
                    );
                    println!("-- 净值（严格同口径成对）--");
                    println!(
                        "   处方链自净收益 {} | ROI {}",
                        fmt_opt(s.net.prescription_chain_net_tokens),
                        fmt_roi(s.net.prescription_chain_roi)
                    );
                    println!(
                        "   全本体净收益 {} | ROI {}",
                        fmt_opt(s.net.body_net_tokens),
                        fmt_roi(s.net.body_roi)
                    );
                    println!("   {} {}", verdict_icon, s.verdict_note);
                    if s.net.negative {
                        println!("   ⚠️ 本体当前净亏，最大成本项：{}", s.net.top_cost_item);
                    }
                    if s.injection.deviation_alert {
                        println!(
                            "⚠️ 注入双口径偏差 {:+.1}%（超过阈值，重建口径与实测口径偏差较大）",
                            s.injection.deviation_pct.unwrap_or(0.0)
                        );
                    }
                    if s.audit_truncated {
                        println!("⚠️ 审计事件达到查询上限，本报告为部分聚合");
                    }
                    println!("-- 口径 --\n   {}", report.basis_note);
                    println!("-- 诚实性纪律 --");
                    for (i, d) in report.discipline.iter().enumerate() {
                        println!("   {}. {}", i + 1, d);
                    }
                }
            }
            EagleCommands::Experiment { days, json } => {
                super::eagle_experiment::handle_experiment(days, json, storage)?;
            }
            EagleCommands::Mechanism {
                days,
                mechanism,
                json,
            } => {
                super::eagle_mechanism::handle_mechanism(days, &mechanism, json)?;
            }
            EagleCommands::Baseline {
                agent_id,
                capture,
                json,
            } => {
                use agent_body::audit::eagle::snapshot;
                let now_ts = chrono::Utc::now().timestamp();
                let agent = agent_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let report = if capture {
                    snapshot::capture_from_storage(
                        storage.provider().as_ref(),
                        agent,
                        now_ts,
                    )
                } else {
                    snapshot::analyze_from_storage(
                        storage.provider().as_ref(),
                        agent,
                        now_ts,
                    )
                };
                let Some(report) = report else {
                    if json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&serde_json::json!({
                                "status": "no_data",
                                "message": "窗口内无 Agent 动作，无法构造画像快照",
                            }))?
                        );
                    } else {
                        println!("⚪ 窗口内无 Agent 动作，无法构造画像快照");
                    }
                    return Ok(());
                };
                if json {
                    println!("{}", serde_json::to_string_pretty(&report)?);
                } else {
                    let icon = match report.verdict.as_str() {
                        "degraded" => "🔴",
                        "improved" => "🟢",
                        "stable" => "🟢",
                        _ => "⚪",
                    };
                    println!(
                        "📉 Eagle 画像基线 | agent={} | 口径={} | 判定={} {}",
                        report.agent_id, report.window, icon, report.verdict
                    );
                    println!("   理由: {}", report.verdict_reason);
                    println!(
                        "   基线: {} | 候选 {} 份 | 当前快照 {}",
                        report.baseline_scope,
                        report.baseline_candidates,
                        report.current.captured_at
                    );
                    println!("-- 指标偏差 --");
                    for d in &report.deviations {
                        let dicon = match d.direction.as_str() {
                            "degraded" => "🔴",
                            "improved" => "🟢",
                            "stable" => "⚪",
                            _ => "⚪",
                        };
                        println!(
                            "  {} {:<16} 当前 {:<9} 基线 {:<9} {:>6}x  [{}]",
                            dicon,
                            d.label,
                            snapshot::format_metric_value(&d.unit, d.current),
                            snapshot::format_metric_value(&d.unit, d.baseline),
                            d.delta_ratio,
                            d.severity
                        );
                    }
                    if report.deviations.is_empty() {
                        println!("  (无基线，未计算偏差)");
                    }
                    println!("-- 劣化告警 ({} 条) --", report.alerts.len());
                    for a in &report.alerts {
                        println!("  🔴 [{}] {}", a.severity, a.title);
                        println!("      证据: {}", a.evidence);
                        println!("      处方: {}", a.prescription);
                    }
                    if report.alerts.is_empty() {
                        println!("  (无劣化告警)");
                    }
                    println!("-- 口径 --");
                    println!("   {}", report.basis_note);
                }
            }
            EagleCommands::Remedy { conv_id, apply, json } => {
                let remedy = agent_body::audit::eagle::remedy::load_session_remedy(
                    storage,
                    &conv_id,
                );

                let mut pushed = false;
                let mut memory_id: Option<String> = None;
                let mut memory_status = String::new();
                let mut baseline_verdict = String::new();
                let mut alerts = 0usize;
                // 先执行 apply：会话无浪费点时，Agent 级画像劣化告警仍需落地
                if apply {
                    if let Some(outcome) =
                        agent_body::hooks::remedy_feedback::apply_remedy(storage, &conv_id)
                    {
                        pushed = outcome.pushed;
                        memory_id = outcome.memory_id;
                        memory_status = outcome.memory_status;
                        baseline_verdict = outcome.baseline_verdict;
                        alerts = outcome.alerts;
                    }
                }

                let Some(remedy) = remedy else {
                    if json {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&serde_json::json!({
                                "conv_id": conv_id,
                                "status": if alerts > 0 { "baseline_alert" } else { "no_waste" },
                                "message": if alerts > 0 {
                                    "该会话未检出可行动的浪费点，但 Agent 级画像相对基线劣化，告警已回灌"
                                } else {
                                    "该会话未检出可行动的浪费点，不开处方"
                                },
                                "applied": apply,
                                "pushed": pushed,
                                "baseline_verdict": baseline_verdict,
                                "alerts": alerts,
                            }))?
                        );
                    } else {
                        println!(
                            "🟢 会话 {} 未检出可行动的浪费点，不开处方",
                            &conv_id[..conv_id.len().min(12)]
                        );
                        if alerts > 0 {
                            println!(
                                "📉 但 Agent 级画像相对基线劣化：判定={} | 告警 {} 条（已回灌）",
                                baseline_verdict, alerts
                            );
                        }
                    }
                    return Ok(());
                };

                if json {
                    let payload = serde_json::json!({
                        "conv_id": remedy.conv_id,
                        "agent_id": remedy.agent_id,
                        "severity": remedy.severity,
                        "findings": remedy.findings,
                        "rendered": remedy.rendered,
                        "est_tokens": remedy.est_tokens,
                        "fingerprint": remedy.fingerprint,
                        "applied": apply,
                        "pushed": pushed,
                        "memory_id": memory_id,
                        "memory_status": memory_status,
                        "baseline_verdict": baseline_verdict,
                        "alerts": alerts,
                    });
                    println!("{}", serde_json::to_string_pretty(&payload)?);
                } else {
                    println!(
                        "🦅 效能处方 | 会话 {} | agent={} | 级别={} | 发现 {} 条 | ≈{} tok",
                        &remedy.conv_id[..remedy.conv_id.len().min(12)],
                        remedy.agent_id,
                        remedy.severity,
                        remedy.findings.len(),
                        remedy.est_tokens
                    );
                    for f in &remedy.findings {
                        println!("  · [{}] {}", f.kind, f.evidence);
                        println!("      处方: {}", f.prescription);
                    }
                    println!("--- 回灌文本 ---");
                    println!("{}", remedy.rendered);
                    if apply {
                        let mem_desc = match memory_status.as_str() {
                            "persisted" => format!(
                                "本次已沉淀 ({})",
                                memory_id.clone().unwrap_or_default()
                            ),
                            "already_persisted" => format!(
                                "此前已沉淀，幂等跳过 ({})",
                                memory_id.clone().unwrap_or_default()
                            ),
                            "below_threshold" => "未达沉淀门槛".to_string(),
                            _ => "未沉淀".to_string(),
                        };
                        println!(
                            "-- 回灌 -- push_rx_hint={} | 记忆沉淀={}",
                            pushed, mem_desc
                        );
                        if !baseline_verdict.is_empty() {
                            println!(
                                "-- 画像基线 -- 判定={} | 劣化告警={} 条",
                                baseline_verdict, alerts
                            );
                        }
                    }
                }
            }
            EagleCommands::Export { output, path, client, agent_id, latest, window } => {
                let pbuf = path.as_deref().map(std::path::PathBuf::from);
                let (events, metas) = collect_events(
                    if pbuf.is_some() { None } else { Some(storage) },
                    pbuf.as_deref(),
                    client.as_deref(),
                    agent_id.as_deref(),
                    latest,
                    Some(&window),
                )?;
                let payload = serde_json::json!({
                    "generated_at": chrono::Utc::now().to_rfc3339(),
                    "count": events.len(),
                    "metas": metas,
                    "events": events,
                });
                let out_path = std::path::Path::new(&output);
                if let Some(parent) = out_path.parent() {
                    if !parent.as_os_str().is_empty() {
                        std::fs::create_dir_all(parent)?;
                    }
                }
                std::fs::write(out_path, serde_json::to_string_pretty(&payload)?)?;
                println!("📦 Eagle 事件已导出 {} ({} 条)", output, payload["count"]);
            }
        }
    Ok(())
}
