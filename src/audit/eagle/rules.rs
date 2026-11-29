//! 鹰眼确定性诊断规则 R1~R7 与公开可复算的三项评分
//!
//! 边界：只用确定性规则与统计指标，不调用 LLM；评分仅作相关性体检，不宣称因果，不自动改配置。

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::{EagleEvent, EagleKind};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EagleThresholds {
    pub context_window_tokens: u64,
    /// R1: 同一 `ref_hash` 重复读取阈值
    pub r1_repeat_read: usize,
    /// R2: 同一失败命令连续重试阈值
    pub r2_retry_fail: usize,
    /// R3: 水位达到 Emergency 的百分比
    pub r3_emergency_pct: f64,
    /// R4: 记忆召回窗口与零命中率阈值 (%)
    pub r4_window: usize,
    pub r4_min_recalls: usize,
    pub r4_zero_hit_pct: f64,
    /// R5: 单次工具输出过大阈值（字节）
    pub r5_large_output_bytes: u64,
    /// R6: Hook 拦截率阈值 (%) 与最小调用数
    pub r6_min_hooks: usize,
    pub r6_block_pct: f64,
    /// R7: 读取 Skill 后未后续引用的比例阈值 (%) 与最小读取数
    pub r7_min_skills: usize,
    pub r7_unused_pct: f64,
}

impl Default for EagleThresholds {
    fn default() -> Self {
        Self {
            context_window_tokens: 200_000,
            r1_repeat_read: 3,
            r2_retry_fail: 3,
            r3_emergency_pct: 75.0,
            r4_window: 20,
            r4_min_recalls: 5,
            r4_zero_hit_pct: 60.0,
            r5_large_output_bytes: 16 * 1024,
            r6_min_hooks: 4,
            r6_block_pct: 25.0,
            r7_min_skills: 3,
            r7_unused_pct: 60.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Finding {
    pub rule_id: String,
    pub severity: String,
    pub title: String,
    pub evidence: String,
    pub prescription: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScoreBreakdown {
    pub score: u8,
    pub formula: String,
    pub deductions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScoresReport {
    pub efficiency: ScoreBreakdown,
    pub stability: ScoreBreakdown,
    pub context_quality: ScoreBreakdown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiagnoseReport {
    pub total_events: usize,
    pub findings: Vec<Finding>,
    pub scores: ScoresReport,
    /// 弱信号：召回后同会话内出现后续记忆写入或同名工具调用的次数（不计入评分）
    pub recall_used_weak_signal: u64,
}

pub fn diagnose_events(events: &[EagleEvent], th: &EagleThresholds) -> DiagnoseReport {
    let mut findings = Vec::new();

    // R1: 同一 ref_hash 重复读取（仅 Tool/SkillRead，非空 ref_hash）
    let mut read_counts: HashMap<(&str, &str), usize> = HashMap::new();
    for e in events {
        if matches!(e.kind, EagleKind::Tool | EagleKind::SkillRead)
            && !e.ref_hash.is_empty()
            && is_read_like(&e.name)
        {
            *read_counts
                .entry((e.ref_hash.as_str(), e.name.as_str()))
                .or_insert(0) += 1;
        }
    }
    let repeat_hits: Vec<_> = read_counts
        .into_iter()
        .filter(|(_, c)| *c >= th.r1_repeat_read)
        .collect();
    if !repeat_hits.is_empty() {
        let max_c = repeat_hits.iter().map(|(_, c)| *c).max().unwrap_or(0);
        findings.push(Finding {
            rule_id: "R1".to_string(),
            severity: "warn".to_string(),
            title: "同一目标被重复读取".to_string(),
            evidence: format!(
                "{} 个目标重复读取 >={} 次（最高 {} 次）",
                repeat_hits.len(),
                th.r1_repeat_read,
                max_c
            ),
            prescription: "检查 ReadLedger 是否启用并命中；优先按行号切片读取".to_string(),
        });
    }

    // R2: 同一失败命令连续重试
    let mut streak = 0usize;
    let mut max_streak = 0usize;
    let mut prev_fail_key = String::new();
    let mut max_fail_name = String::new();
    for e in events {
        if matches!(e.kind, EagleKind::Tool | EagleKind::Mcp) && !e.ok {
            let key = format!("{}::{}", e.name, e.ref_hash);
            if key == prev_fail_key {
                streak += 1;
            } else {
                prev_fail_key = key;
                streak = 1;
            }
            if streak > max_streak {
                max_streak = streak;
                max_fail_name = e.name.clone();
            }
        } else if matches!(e.kind, EagleKind::Tool | EagleKind::Mcp) {
            prev_fail_key.clear();
            streak = 0;
        }
    }
    if max_streak >= th.r2_retry_fail {
        findings.push(Finding {
            rule_id: "R2".to_string(),
            severity: "warn".to_string(),
            title: "同一失败操作连续重试".to_string(),
            evidence: format!("{} 连续失败 {} 次（阈值 {}）", max_fail_name, max_streak, th.r2_retry_fail),
            prescription: "暂停原参数重试，检查失败堆栈后更换方案".to_string(),
        });
    }

    // R3: 水位到达 Emergency
    let win = th.context_window_tokens.max(1) as f64;
    let emergency_turns: Vec<f64> = events
        .iter()
        .filter_map(|e| e.context_tokens)
        .map(|t| (t as f64 / win) * 100.0)
        .filter(|pct| *pct >= th.r3_emergency_pct)
        .collect();
    if !emergency_turns.is_empty() {
        let peak = emergency_turns.iter().cloned().fold(0.0_f64, f64::max);
        findings.push(Finding {
            rule_id: "R3".to_string(),
            severity: "high".to_string(),
            title: "上下文水位达到 Emergency".to_string(),
            evidence: format!("{} 轮达到 >={:.0}% 水位（峰值 {:.1}%）", emergency_turns.len(), th.r3_emergency_pct, peak),
            prescription: "提前触发 CHECKPOINT 压缩或拆分会话".to_string(),
        });
    }

    // R4: memory_recall 零命中率过高
    let recalls: Vec<&EagleEvent> = events
        .iter()
        .filter(|e| e.kind == EagleKind::MemoryRecall)
        .collect();
    let recent_recalls: Vec<&EagleEvent> = recalls
        .iter()
        .rev()
        .take(th.r4_window)
        .copied()
        .collect();
    let zero_hits = recent_recalls.iter().filter(|e| e.hits == Some(0)).count();
    let zero_pct = if recent_recalls.is_empty() {
        0.0
    } else {
        (zero_hits as f64 / recent_recalls.len() as f64) * 100.0
    };
    if recent_recalls.len() >= th.r4_min_recalls && zero_pct > th.r4_zero_hit_pct {
        findings.push(Finding {
            rule_id: "R4".to_string(),
            severity: "warn".to_string(),
            title: "记忆召回零命中率偏高".to_string(),
            evidence: format!(
                "近 {} 次召回中有 {} 次零命中（{:.1}% > {:.0}%）",
                recent_recalls.len(),
                zero_hits,
                zero_pct,
                th.r4_zero_hit_pct
            ),
            prescription: "检查查询词、fact_key 命名与记忆索引新鲜度".to_string(),
        });
    }

    // R5: 单次工具输出过大且未 distill
    let large_undistilled: Vec<&EagleEvent> = events
        .iter()
        .filter(|e| {
            matches!(e.kind, EagleKind::Tool | EagleKind::Mcp)
                && e.out_bytes > th.r5_large_output_bytes
                && !e.distilled
        })
        .collect();
    if !large_undistilled.is_empty() {
        let max_b = large_undistilled.iter().map(|e| e.out_bytes).max().unwrap_or(0);
        findings.push(Finding {
            rule_id: "R5".to_string(),
            severity: "info".to_string(),
            title: "存在未蒸馏的大体积工具输出".to_string(),
            evidence: format!(
                "{} 次输出超过 {} B 未经过 distill（最大 {} B）",
                large_undistilled.len(),
                th.r5_large_output_bytes,
                max_b
            ),
            prescription: "为长输出命令启用 agent-body distill，读大文件用 outline 切片".to_string(),
        });
    }

    // R6: Hook 拦截率过高
    let hooks: Vec<&EagleEvent> = events.iter().filter(|e| e.kind == EagleKind::Hook).collect();
    let hook_blocks = hooks.iter().filter(|e| e.blocked).count();
    let block_pct = if hooks.is_empty() {
        0.0
    } else {
        (hook_blocks as f64 / hooks.len() as f64) * 100.0
    };
    if hooks.len() >= th.r6_min_hooks && block_pct > th.r6_block_pct {
        findings.push(Finding {
            rule_id: "R6".to_string(),
            severity: "warn".to_string(),
            title: "Hook 拦截率偏高".to_string(),
            evidence: format!(
                "{}/{} 次 Hook 触发拦截（{:.1}% > {:.0}%）",
                hook_blocks,
                hooks.len(),
                block_pct,
                th.r6_block_pct
            ),
            prescription: "排查触发拦截的规则与工具入参，修正前置条件".to_string(),
        });
    }

    // R7: 大量读取 Skill 后未见相关调用（按是否随后出现与 skill 名匹配的命令/工具作近似判定）
    let mut skill_indices = Vec::new();
    for (idx, e) in events.iter().enumerate() {
        if e.kind == EagleKind::SkillRead {
            skill_indices.push((idx, e.name.to_ascii_lowercase()));
        }
    }
    let mut unused_skills = 0usize;
    for (pos, skill) in &skill_indices {
        let tail = &events[pos + 1..];
        let matched = tail.iter().any(|e| {
            let n = e.name.to_ascii_lowercase();
            !skill.is_empty() && (n.contains(skill) || e.kind == EagleKind::Mcp && skill.contains("body"))
        });
        if !matched {
            unused_skills += 1;
        }
    }
    let unused_pct = if skill_indices.is_empty() {
        0.0
    } else {
        (unused_skills as f64 / skill_indices.len() as f64) * 100.0
    };
    if skill_indices.len() >= th.r7_min_skills && unused_pct >= th.r7_unused_pct {
        findings.push(Finding {
            rule_id: "R7".to_string(),
            severity: "info".to_string(),
            title: "较多 Skill 读取后未见后续关联调用".to_string(),
            evidence: format!(
                "{}/{} 个 Skill 读取后无关联工具/MCP 调用（{:.1}%）",
                unused_skills,
                skill_indices.len(),
                unused_pct
            ),
            prescription: "精简常驻或无触发必要性的 Skill，改为按需渐进披露".to_string(),
        });
    }

    // 弱信号：同会话中 memory_recall 之后出现过非零命中且后续有 memory_add 或 MCP 调用
    let mut recall_used_weak_signal = 0u64;
    for (idx, e) in events.iter().enumerate() {
        if e.kind == EagleKind::MemoryRecall && e.hits.unwrap_or(0) > 0 {
            let used = events[idx + 1..]
                .iter()
                .take(10)
                .any(|n| n.session_id == e.session_id && matches!(n.kind, EagleKind::Mcp | EagleKind::Tool));
            if used {
                recall_used_weak_signal += 1;
            }
        }
    }

    let scores = compute_scores(
        events,
        repeat_hits.len(),
        max_streak,
        !emergency_turns.is_empty(),
        zero_pct,
        recent_recalls.len() >= th.r4_min_recalls,
        large_undistilled.len(),
        block_pct,
        hooks.len() >= th.r6_min_hooks,
    );

    DiagnoseReport {
        total_events: events.len(),
        findings,
        scores,
        recall_used_weak_signal,
    }
}

#[allow(clippy::too_many_arguments)]
fn compute_scores(
    events: &[EagleEvent],
    repeat_targets: usize,
    max_fail_streak: usize,
    hit_emergency: bool,
    zero_recall_pct: f64,
    has_enough_recalls: bool,
    large_undistilled: usize,
    hook_block_pct: f64,
    has_enough_hooks: bool,
) -> ScoresReport {
    let tool_events: Vec<&EagleEvent> = events
        .iter()
        .filter(|e| matches!(e.kind, EagleKind::Tool | EagleKind::Mcp | EagleKind::SkillRead))
        .collect();
    let total_tools = tool_events.len().max(1);
    let fail_tools = tool_events.iter().filter(|e| !e.ok).count();
    let fail_pct = (fail_tools as f64 / total_tools as f64) * 100.0;

    // 1. efficiency = 100 - min(40, large_undistilled*8) - min(30, repeat_targets*10) - min(30, fail_pct*0.5)
    let mut eff_ded = Vec::new();
    let d_large = (large_undistilled * 8).min(40);
    if d_large > 0 {
        eff_ded.push(format!("-{} (大输出未蒸馏 {} 次)", d_large, large_undistilled));
    }
    let d_rep = (repeat_targets * 10).min(30);
    if d_rep > 0 {
        eff_ded.push(format!("-{} (重复读取目标 {} 个)", d_rep, repeat_targets));
    }
    let d_eff_fail = (fail_pct * 0.5).round().min(30.0) as usize;
    if d_eff_fail > 0 {
        eff_ded.push(format!("-{} (工具失败率 {:.1}%)", d_eff_fail, fail_pct));
    }
    let eff = 100usize.saturating_sub(d_large + d_rep + d_eff_fail) as u8;

    // 2. stability = 100 - min(50, fail_pct*1.0) - min(30, max(0, max_fail_streak-1)*10) - (hook_block_pct>25 ? 20 : 0)
    let mut stab_ded = Vec::new();
    let d_stab_fail = fail_pct.round().min(50.0) as usize;
    if d_stab_fail > 0 {
        stab_ded.push(format!("-{} (失败率 {:.1}%)", d_stab_fail, fail_pct));
    }
    let d_streak = (max_fail_streak.saturating_sub(1) * 10).min(30);
    if d_streak > 0 {
        stab_ded.push(format!("-{} (最长连续失败 {} 次)", d_streak, max_fail_streak));
    }
    let d_hook = if has_enough_hooks && hook_block_pct > 25.0 {
        20
    } else {
        0
    };
    if d_hook > 0 {
        stab_ded.push(format!("-{} (Hook 拦截率 {:.1}%)", d_hook, hook_block_pct));
    }
    let stab = 100usize.saturating_sub(d_stab_fail + d_streak + d_hook) as u8;

    // 3. context_quality = 100 - (hit_emergency ? 25 : 0) - min(35, repeat_targets*12) - (has_enough_recalls && zero_recall_pct>60 ? 25 : 0)
    let mut ctx_ded = Vec::new();
    let d_em = if hit_emergency { 25 } else { 0 };
    if d_em > 0 {
        ctx_ded.push("-25 (触发 Emergency 水位)".to_string());
    }
    let d_ctx_rep = (repeat_targets * 12).min(35);
    if d_ctx_rep > 0 {
        ctx_ded.push(format!("-{} (重复读取 {} 目标)", d_ctx_rep, repeat_targets));
    }
    let d_rec = if has_enough_recalls && zero_recall_pct > 60.0 {
        25
    } else {
        0
    };
    if d_rec > 0 {
        ctx_ded.push(format!("-{} (记忆零命中率 {:.1}%)", d_rec, zero_recall_pct));
    }
    let ctx = 100usize.saturating_sub(d_em + d_ctx_rep + d_rec) as u8;

    ScoresReport {
        efficiency: ScoreBreakdown {
            score: eff,
            formula: "100 - min(40, large_undistilled*8) - min(30, repeat_targets*10) - min(30, fail_pct*0.5)".to_string(),
            deductions: eff_ded,
        },
        stability: ScoreBreakdown {
            score: stab,
            formula: "100 - min(50, fail_pct) - min(30, max(0, max_fail_streak-1)*10) - (hook_block_pct>25 ? 20 : 0)".to_string(),
            deductions: stab_ded,
        },
        context_quality: ScoreBreakdown {
            score: ctx,
            formula: "100 - (emergency ? 25 : 0) - min(35, repeat_targets*12) - (zero_recall_pct>60 ? 25 : 0)".to_string(),
            deductions: ctx_ded,
        },
    }
}

fn is_read_like(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "read_file" | "read" | "view_file" | "cat" | "skill_read"
    ) || name.contains("read")
}
