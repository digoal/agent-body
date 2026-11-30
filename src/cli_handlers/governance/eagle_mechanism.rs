//! Phase 98: 机制级随机化对照组 CLI 子命令（自 `governance/eagle.rs` 拆出）
//!
//! 覆盖：本体节流机制（Token 守卫 / 输出蒸馏 / 重复读拦截）的随机化因果效应、
//! 本体反事实估算偏差与标签打乱安慰剂。
//!
//! 口径纪律（与 Phase 97 相反）：本命令的 ATE 为**正值 = 机制省下的 token**。

use anyhow::Result;
use agent_body::audit::eagle::mechanism_experiment;
use agent_body::hooks::mech_experiment::{self, Mechanism};

/// 处理 `audit eagle mechanism`
pub(super) fn handle_mechanism(days: u32, mechanism: &str, json: bool) -> Result<()> {
    let Some(mech) = Mechanism::parse(mechanism) else {
        anyhow::bail!(
            "未知机制 `{}`（可选：guard / distill / read_ledger）",
            mechanism
        );
    };
    let now_ts = chrono::Utc::now().timestamp();
    let assignments = mech_experiment::load_assignments();
    let interventions = mech_experiment::load_interventions();
    let report = mechanism_experiment::build_report(mech, days, now_ts, &assignments, &interventions);
    let s = &report.summary;

    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    let verdict_icon = match s.verdict.as_str() {
        "causal_confirmed" => "🟢",
        "contradicted" => "🔴",
        "not_attributed" => "⚪",
        _ => "⏳",
    };
    let fmt_tok = |v: Option<f64>| match v {
        Some(x) => format!("{:+.0} tok", x),
        None => "不可估".to_string(),
    };

    println!(
        "🎲 机制随机实验（Phase 98：机制级因果节省） | 机制 {} | 窗口 {} 天 | 全局口径",
        s.mechanism, s.window_days
    );
    println!("-- 分组与样本（随机化单元=统计单元=会话）--");
    println!(
        "   立即臂: 会话 {} | 可判定 {}（{:.1}%） | 平均输出 {}",
        s.treatment.sessions,
        s.treatment.decidable_sessions,
        s.treatment.decidable_rate * 100.0,
        fmt_tok(s.treatment.mean_outcome_tokens)
    );
    println!(
        "   延迟臂: 会话 {} | 可判定 {}（{:.1}%） | 平均输出 {}",
        s.control.sessions,
        s.control.decidable_sessions,
        s.control.decidable_rate * 100.0,
        fmt_tok(s.control.mean_outcome_tokens)
    );
    println!("-- 三个数（三套口径不可相加）--");
    println!("   ① 随机化因果效应 ATE（正值=机制省下的 token）: {}", fmt_tok(s.ate_saved_tokens));
    println!("   ①' 干净对比（其它机制均在立即臂）: {}", fmt_tok(s.ate_clean_saved_tokens));
    println!("   ② 本体反事实估算（立即臂已生效干预）: {}", fmt_tok(s.counterfactual_saved_tokens));
    println!("   ③ 安慰剂 |ATE| 均值 / 95 分位: {} / {}", fmt_tok(s.placebo_ate_mean), fmt_tok(s.placebo_ate_p95));
    println!("   偏差（② − ①，正值=本体自估偏高）: {}", fmt_tok(s.bias_tokens));
    println!("   真实效应是否超出安慰剂分布: {}", if s.exceeds_placebo { "是" } else { "否" });
    println!("-- 延迟臂机制状态（延迟不是剥夺：到期必生效）--");
    println!(
        "   已生效 {} / 待生效 {} / 已过期 {}",
        s.control.delivered, s.control.deferred, s.control.expired
    );
    println!("-- 治疗落地核实（机制账本）--");
    println!(
        "   立即臂: 窗内干预 {}（生效 {}）/ 窗外 {}",
        s.treatment.interventions, s.treatment.applied_interventions, s.treatment.out_of_window_interventions
    );
    println!(
        "   延迟臂: 窗内干预 {}（生效 {}）/ 窗外 {}",
        s.control.interventions, s.control.applied_interventions, s.control.out_of_window_interventions
    );
    println!("-- 判定 --");
    println!("{} {}", verdict_icon, s.verdict_note);
    println!("-- 口径 --");
    println!("{}", report.basis_note);
    println!("-- 诚实性纪律 --");
    for (i, d) in report.discipline.iter().enumerate() {
        println!("   {}. {}", i + 1, d);
    }
    Ok(())
}
