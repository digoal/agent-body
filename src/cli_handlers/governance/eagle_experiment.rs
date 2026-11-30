//! Phase 97: Eagle 随机化对照组 CLI 子命令（自 `governance/eagle.rs` 拆出）
//!
//! 拆分原因：`eagle.rs` 因 Phase 92~97 连续新增 Eagle 子命令逼近 1000 行生产红线，
//! 按「预防性拆分高水位模块」规约把本命令独立成模块。
//!
//! 覆盖：随机化分组的因果效应（ATE）、观察性 DiD 估计、安慰剂估计与偏差校准。

use anyhow::Result;
use agent_body::audit::eagle::experiment;
use agent_body::storage::Storage;

/// 处理 `audit eagle experiment`
pub(super) fn handle_experiment(days: u32, json: bool, storage: &Storage) -> Result<()> {
    let now_ts = chrono::Utc::now().timestamp();
    let report = experiment::build_experiment_from_storage(storage, days, now_ts);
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
    let fmt_pp = |v: Option<f64>| match v {
        Some(x) => format!("{:+.1}pp", x * 100.0),
        None => "不可估".to_string(),
    };

    println!(
        "🧪 随机化对照组（Phase 97：因果效应 + 观察性偏差校准） | 窗口 {} 天 | 全局口径 | 盐 {}",
        s.window_days,
        if s.salt.is_empty() { "-".to_string() } else { s.salt.clone() }
    );
    println!("-- 分组与样本（统计单元=会话）--");
    println!(
        "   立即臂: 会话 {} | 分配 {} | 可判定 {}（{:.1}%）",
        s.treatment.sessions,
        s.treatment.records,
        s.treatment.decidable_records,
        s.treatment.decidable_rate * 100.0
    );
    println!(
        "   延迟臂: 会话 {} | 分配 {} | 可判定 {}（{:.1}%）",
        s.control.sessions,
        s.control.records,
        s.control.decidable_records,
        s.control.decidable_rate * 100.0
    );
    println!("-- 三个数（同一估计器，同一口径）--");
    println!("   ① 随机化因果效应 ATE: {}", fmt_pp(s.ate));
    println!("   ② 观察性 DiD 估计（相关）: {}", fmt_pp(s.observational_did));
    println!(
        "   ③ 安慰剂估计（延迟臂，真实效应应为 0）: {}",
        fmt_pp(s.placebo_did)
    );
    println!("   偏差（② − ①，同子集）: {}", fmt_pp(s.bias));
    println!(
        "   次要估计（治疗落地已核实）: {}",
        fmt_pp(s.ate_onset_verified)
    );
    println!("-- 延迟臂投递状态（延迟不是剥夺：到期必投，投不出去记 expired）--");
    println!(
        "   已投递 {} / 待投递 {} / 已过期 {} / 预算挤掉 {}",
        s.control.delivered, s.control.deferred, s.control.expired, s.control.budget_rejected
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
