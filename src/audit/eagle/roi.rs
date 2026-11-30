//! Phase 96: 本体净值账（本体自身开销 vs 本体收益 · 同账对比）
//!
//! Phase 95 交付了「本体累计替 Agent 省了多少」（DiD 净贡献）。但对外讲价值时，
//! 必然被追问一句：**本体自己烧了多少？省下的够不够覆盖它自己？**
//!
//! 现状是三套「省了多少」并存，而**成本侧从未被计量**：
//!
//! | 数字 | 口径 | 性质 |
//! |---|---|---|
//! | `ledger_saved_tokens`（Phase 90） | 有效性账本「裸奔基线 − 本体实际」 | 规则假设基线，**偏乐观** |
//! | `audited_est_tokens`（Phase 90） | 审计事件真实输出 token | 实测 |
//! | `cumulative_net_avoided_tokens`（Phase 95） | DiD 反推「相对同期对照形态的净避免」 | 实测反推，**偏保守** |
//!
//! 本 Phase 补上**成本侧**，并在**严格同口径成对**的前提下给出净值。
//!
//! ## 配对规则（代码层物理隔离，禁止跨口径混算）
//!
//! ```text
//! 【口径 A · 保守·实测反推】DiD 净避免 token
//!   ├─ 成本 ① 注入成本（回灌进 Agent 上下文的处方/告警文本 token）
//!   └─ ⇒ 处方链自净收益 = A − ①              ← 同为「处方链」口径
//!
//! 【口径 B · 乐观·规则基线】有效性账本 total_tokens_saved
//!   ├─ 成本 ① 注入成本
//!   ├─ 成本 ② 本体自身 MCP 调用输出 token（审计事件口径）
//!   └─ ⇒ 全本体净收益 = B − ① − ②            ← 同为「全本体」口径
//!
//! 【成本 ③ 本体处理延迟】hook 事件 elapsed_us → P95/均值
//!   └─ 单列展示，**不折算成 token**（无可信换算率），不进入任何净值
//! ```
//!
//! ## 诚实性纪律（严守，否则就是在自欺）
//!
//! 1. 收益与成本必须**同口径成对**比较；A / B / 注入账本三套口径不可相加、
//!    不可互相替代、不可取平均。
//! 2. 注入成本优先用实测（pop 记账）；历史用「按推送时刻截断事件重建」的估计——
//!    模板变更 / 缓存裁剪 / 未消费都会造成偏差，方向偏保守（高估成本）。
//! 3. 本体自身延迟单列，**不折算成 token**，也不进入任何净值。
//! 4. 规则基线口径的「裸奔基线」是规则假设值，天然偏乐观；DiD 口径是实测反推，
//!    天然偏保守——两者不是同一件事。
//! 5. 本体调用输出 token 只是「进入 Agent 上下文的体积」，不等于成本（无价格/时间换算）。
//! 6. 净值为负即**如实报负**，并指出最大成本项作为主因，不粉饰、不只报有利项。
//! 7. 注入按**消费时刻**归属、处方按**推送时刻**归属，两者口径不同，报告显式说明。
//! 8. 有效性账本与注入账本均无 Agent 维度 → 净值账为**全局口径**，不做 Agent 拆分
//!    （拆一半的口径比不拆更危险）。
//! 9. 本 Phase 为只读观测，数字随新增数据滚动变化，不是不可变审计结论。
//!
//! 边界：只读聚合，不改配置、不阻断 Agent 动作、不写告警记忆；
//! 不新增 SQLite 表、不新增 Cargo 依赖、不新增 MCP 顶层工具。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::storage::models::{AuditEventRecord, AuditQueryFilter};
use crate::storage::Storage;

/// 最大回溯天数
pub const MAX_WINDOW_DAYS: u32 = 90;
/// 审计事件查询上限（超限显式披露截断）
pub const AUDIT_EVENT_LIMIT: usize = 20_000;
/// 注入双口径偏差告警阈值（%）
pub const INJECTION_DEVIATION_ALERT_PCT: f64 = 30.0;

/// 注入成本（双口径并列披露）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct InjectionCost {
    /// 实测口径：真正进入 Agent 上下文的注入 token 合计
    pub measured_tokens: u64,
    /// 实测口径的注入次数
    pub measured_count: u64,
    /// 重建口径：按处方推送时刻截断事件重建的注入 token 合计
    pub reconstructed_tokens: u64,
    /// 重建口径覆盖的处方条数
    pub reconstructed_count: u64,
    /// 实际采用的口径：`measured` / `reconstructed` / `none`
    pub adopted: String,
    /// 采用口径下的注入 token 合计
    pub adopted_tokens: u64,
    /// 双口径偏差（相对实测，%）；无实测时为 `None`
    pub deviation_pct: Option<f64>,
    /// 偏差是否超过阈值
    pub deviation_alert: bool,
}

/// 成本项
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CostBreakdown {
    /// 成本 ① 注入 token（采用口径下的合计）
    pub injection_tokens: u64,
    /// 成本 ② 本体自身 MCP 调用输出 token（审计事件口径）
    pub body_output_tokens: u64,
    /// 成本 ② 对应的本体调用次数
    pub body_output_calls: u64,
    /// 成本 ③ 本体处理延迟 P95（微秒，单列不换算；仅统计**有耗时计量**的事件）
    pub body_hook_p95_us: u64,
    /// 成本 ③ 本体处理延迟均值（微秒，单列不换算；仅统计有耗时计量的事件）
    pub body_hook_avg_us: u64,
    /// 成本 ③ 参与统计的 hook 事件总数
    pub body_hook_calls: u64,
    /// 成本 ③ 实际记录了耗时的 hook 事件数（覆盖率分子）
    pub body_hook_measured_calls: u64,
}

/// 收益项（两套口径并列，禁止相加）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BenefitBreakdown {
    /// 口径 A：DiD 净避免 token（保守·实测反推）
    pub did_net_avoided_tokens: Option<i64>,
    /// 口径 A 对应的可判定处方数
    pub did_decidable: u64,
    /// 口径 B：有效性账本规则基线节省 token（乐观）
    pub ledger_saved_tokens: i64,
    /// 口径 B 的记账调用次数
    pub ledger_calls: u64,
}

/// 净值结论
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NetValue {
    /// 处方链自净收益 token = A − ①
    pub prescription_chain_net_tokens: Option<i64>,
    /// 处方链 ROI = A ÷ ①
    pub prescription_chain_roi: Option<f64>,
    /// 全本体净收益 token = B − ① − ②
    pub body_net_tokens: Option<i64>,
    /// 全本体 ROI = B ÷ (① + ②)
    pub body_roi: Option<f64>,
    /// 净值是否转负
    pub negative: bool,
    /// 净亏时的最大成本项
    pub top_cost_item: String,
}

/// 净值汇总
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RoiSummary {
    /// 统计窗口天数
    pub window_days: u32,
    /// 生成时间（ISO 8601）
    pub generated_at: String,
    /// 收益项
    pub benefit: BenefitBreakdown,
    /// 成本项
    pub cost: CostBreakdown,
    /// 注入成本双口径
    pub injection: InjectionCost,
    /// 净值结论
    pub net: NetValue,
    /// 总判定：`positive` / `negative` / `neutral` / `insufficient_data`
    pub verdict: String,
    /// 判定说明
    pub verdict_note: String,
    /// 审计事件是否被查询上限截断
    pub audit_truncated: bool,
}

/// 完整报告（CLI / MCP / Web 三端共用同一份 JSON）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RoiReport {
    /// 统计口径：`global`（全局，见纪律第 8 条）
    pub scope: String,
    /// 汇总
    pub summary: RoiSummary,
    /// 诚实性纪律清单（三端直接复用）
    pub discipline: Vec<String>,
    /// 口径声明
    pub basis_note: String,
}

/// 把天数映射为底层支持的窗口串（查询下推用；精确窗口在 Rust 侧二次过滤）
fn window_str(days: u32) -> &'static str {
    if days <= 1 {
        "24h"
    } else if days <= 7 {
        "7d"
    } else if days <= 30 {
        "30d"
    } else {
        "all"
    }
}

/// 取事件 token 估算（与 Phase 90 口径一致：`est_tokens` 优先，缺失回退 `out_bytes / 4`）
fn event_tokens(ev: &AuditEventRecord) -> u64 {
    crate::audit::eagle::attribution::event_est_tokens(ev)
}

/// P95（微秒）
fn percentile_p95(values: &[u64]) -> u64 {
    if values.is_empty() {
        return 0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let idx = ((sorted.len() as f64 * 0.95).ceil() as usize).saturating_sub(1);
    sorted[idx.min(sorted.len() - 1)]
}

/// ROI 比值（成本为 0 时不可估）
pub fn roi_ratio(benefit: i64, cost: u64) -> Option<f64> {
    if cost == 0 {
        return None;
    }
    Some((benefit as f64 / cost as f64 * 100.0 * 100.0).round() / 100.0)
}

/// 处方链净值与 ROI（口径 A × 成本 ①，物理隔离，不接受其它口径输入）
pub fn net_prescription_chain(
    did_net_avoided_tokens: Option<i64>,
    injection_tokens: u64,
) -> (Option<i64>, Option<f64>) {
    let Some(benefit) = did_net_avoided_tokens else {
        return (None, None);
    };
    let net = benefit - injection_tokens as i64;
    (Some(net), roi_ratio(benefit, injection_tokens))
}

/// 全本体净值与 ROI（口径 B × 成本 ①+②，物理隔离，不接受其它口径输入）
pub fn net_body(
    ledger_saved_tokens: i64,
    injection_tokens: u64,
    body_output_tokens: u64,
) -> (Option<i64>, Option<f64>) {
    let cost = injection_tokens + body_output_tokens;
    let net = ledger_saved_tokens - cost as i64;
    (Some(net), roi_ratio(ledger_saved_tokens, cost))
}

/// 注入双口径偏差（相对实测，%）
pub fn injection_deviation(measured: u64, reconstructed: u64) -> (Option<f64>, bool) {
    if measured == 0 {
        return (None, false);
    }
    let dev = ((reconstructed as f64 - measured as f64) / measured as f64 * 100.0 * 100.0).round() / 100.0;
    (Some(dev), dev.abs() >= INJECTION_DEVIATION_ALERT_PCT)
}

/// 指出最大成本项（净亏时作为主因）
pub fn top_cost_item(injection_tokens: u64, body_output_tokens: u64) -> String {
    if injection_tokens == 0 && body_output_tokens == 0 {
        return "无 token 成本项".to_string();
    }
    if injection_tokens >= body_output_tokens {
        format!("注入成本 {} tok（回灌进 Agent 上下文的处方/告警文本）", injection_tokens)
    } else {
        format!(
            "本体调用输出 {} tok（本体自身 MCP 工具输出体积）",
            body_output_tokens
        )
    }
}

/// 诚实性纪律清单（9 条，三端复用同一份字符串）
pub fn discipline_notes() -> Vec<String> {
    vec![
        "收益与成本必须同口径成对比较：A（DiD 实测反推，偏保守）、B（规则裸奔基线，偏乐观）、注入账本三套口径不可相加、不可互相替代、不可取平均。".to_string(),
        "注入成本优先用实测（pop 记账）；历史用「按推送时刻截断事件重建」的估计——模板变更 / 缓存裁剪 / 未消费都会造成偏差，方向偏保守（高估成本）。".to_string(),
        "本体自身延迟单列，不折算成 token（无可信换算率），也不进入任何净值；未记录耗时（elapsed_us=0）的事件不计入延迟统计，覆盖率在口径声明中披露。".to_string(),
        "规则基线口径的「裸奔基线」是规则假设值，天然偏乐观；DiD 口径是实测反推，天然偏保守——两者不是同一件事。".to_string(),
        "本体调用输出 token 只是「进入 Agent 上下文的体积」，不等于成本（无价格 / 时间换算，不做业务外推）。".to_string(),
        "净值为负即如实报负，并指出最大成本项作为主因，不粉饰、不截断、不只报有利项。".to_string(),
        "注入按消费时刻归属、处方按推送时刻归属，两者口径不同；报告显式说明采用的注入口径来源。".to_string(),
        "有效性账本与注入账本均无 Agent 维度 → 净值账为全局口径，不做 Agent 拆分（拆一半的口径比不拆更危险）。".to_string(),
        "本 Phase 为只读观测，数字随新增数据滚动变化，不是不可变审计结论。".to_string(),
    ]
}

/// 重建口径：**按每条处方**回溯其推送时刻的回灌文本体积
///
/// 返回 `(token 合计, 覆盖的处方条数)`——两个数**同单位**（每条处方一次回灌），
/// 便于「平均每条处方注入多少 token」自洽复算。
///
/// 重建是**估计**：模板变更 / rx_cache 裁剪 / hint 未被消费都会造成偏差
/// （方向偏大 = 高估成本，保守）。
fn reconstructed_injection_tokens(
    storage: &Storage,
    effects: &[crate::audit::eagle::effect::RemedyEffect],
    from_ts: i64,
    to_ts: i64,
) -> (u64, u64) {
    use crate::audit::eagle::effect::event_ts;
    use crate::audit::eagle::remedy;

    // 会话事件按会话缓存（同一会话多条处方只查一次）
    let mut events_by_conv: BTreeMap<String, Vec<AuditEventRecord>> = BTreeMap::new();
    let mut total = 0u64;
    let mut count = 0u64;
    for eff in effects {
        if eff.pushed_ts < from_ts || eff.pushed_ts > to_ts {
            continue;
        }
        count += 1;
        let events = events_by_conv
            .entry(eff.conv_id.clone())
            .or_insert_with(|| remedy::load_session_events(storage, &eff.conv_id));
        // 只看推送时刻之前的事件——重建「当时」被回灌的那份文本
        let cut: Vec<AuditEventRecord> = events
            .iter()
            .filter(|ev| event_ts(&ev.created_at).unwrap_or(0) <= eff.pushed_ts)
            .cloned()
            .collect();
        if cut.is_empty() {
            continue;
        }
        if let Some(remedy) = remedy::build_session_remedy(&cut, &eff.conv_id) {
            // 用仓库自带的处方 token 估算口径（与 Phase 91 回灌文本一致）
            total += remedy.est_tokens;
        }
    }
    (total, count)
}

/// 从存储构建净值报告（CLI / MCP / Web 的统一入口）
pub fn build_roi_from_storage(
    storage: &Storage,
    window_days: u32,
    now_ts: i64,
) -> RoiReport {
    let days = window_days.clamp(1, MAX_WINDOW_DAYS);
    let from_ts = now_ts - days as i64 * 86_400;

    // ── 收益 A：Phase 95 的 DiD 净避免 token（全局口径）──
    let contribution =
        crate::audit::eagle::contribution::build_report_from_storage(storage, None, days, now_ts);
    let did_net_avoided_tokens = contribution.summary.cumulative_net_avoided_tokens;
    let did_decidable = contribution.summary.decidable;

    // ── 收益 B：有效性账本规则基线节省 token ──
    let ledger = storage.query_effectiveness_ledger(window_str(days), None, 500).ok();
    let ledger_saved_tokens = ledger.as_ref().map(|l| l.total_tokens_saved).unwrap_or(0);
    let ledger_calls = ledger.as_ref().map(|l| l.total_events as u64).unwrap_or(0);

    // ── 成本 ①：注入 token（实测 + 重建双口径）──
    let injections = crate::hooks::prescription::load_injections();
    let mut measured_tokens = 0u64;
    let mut measured_count = 0u64;
    for rec in injections {
        if rec.injected_ts < from_ts || rec.injected_ts > now_ts {
            continue;
        }
        measured_tokens += rec.est_tokens;
        measured_count += 1;
    }
    let effects = crate::audit::eagle::effect::load_effects();
    let (reconstructed_tokens, reconstructed_count) =
        reconstructed_injection_tokens(storage, &effects, from_ts, now_ts);
    // 偏差只在**两边都有对象**时可比：窗口内无处方记录时，重建口径「无适用对象」而非「与实测分歧」
    let comparable = reconstructed_count > 0 && measured_tokens > 0;
    let (deviation_pct, deviation_alert) = if comparable {
        injection_deviation(measured_tokens, reconstructed_tokens)
    } else {
        (None, false)
    };
    let (adopted, adopted_tokens) = if measured_tokens > 0 {
        ("measured".to_string(), measured_tokens)
    } else if reconstructed_tokens > 0 {
        ("reconstructed".to_string(), reconstructed_tokens)
    } else {
        ("none".to_string(), 0)
    };

    // ── 成本 ②③：审计事件口径 ──
    let mut body_output_tokens = 0u64;
    let mut body_output_calls = 0u64;
    let mut hook_elapsed: Vec<u64> = Vec::new();
    let mut hook_calls = 0u64;
    let events = storage
        .query_audit_events(&AuditQueryFilter {
            domain: Some("IN_AGENT".to_string()),
            window: Some(window_str(days).to_string()),
            limit: AUDIT_EVENT_LIMIT,
            ..Default::default()
        })
        .unwrap_or_default();
    let audit_truncated = events.len() >= AUDIT_EVENT_LIMIT;
    for ev in &events {
        let ts = crate::audit::eagle::effect::event_ts(&ev.created_at).unwrap_or(0);
        if ts < from_ts || ts > now_ts {
            continue;
        }
        if ev.category == "tool_call" && ev.action.starts_with("body_") {
            body_output_tokens += event_tokens(ev);
            body_output_calls += 1;
        }
        if ev.category.starts_with("hook") {
            hook_calls += 1;
            // elapsed_us == 0 表示**未记录耗时**，不是「零耗时」——统计时必须区分
            if ev.elapsed_us > 0 {
                hook_elapsed.push(ev.elapsed_us as u64);
            }
        }
    }

    // ── 净值（按口径成对，代码层物理隔离）──
    let (chain_net, chain_roi) = net_prescription_chain(did_net_avoided_tokens, adopted_tokens);
    // 无有效性账本数据时，全本体净值**不可估**（不拿 0 充数）
    let has_ledger = ledger_calls > 0;
    let (body_net, body_roi) = if has_ledger {
        net_body(ledger_saved_tokens, adopted_tokens, body_output_tokens)
    } else {
        (None, None)
    };
    let negative = body_net.map(|n| n < 0).unwrap_or(false);
    let cost_item = top_cost_item(adopted_tokens, body_output_tokens);

    let verdict = match (body_net, did_net_avoided_tokens) {
        (None, None) => "insufficient_data",
        (Some(n), _) if n < 0 => "negative",
        (Some(_), _) => "positive",
        (None, Some(_)) => "neutral",
    };
    let verdict_note = match verdict {
        "insufficient_data" => "窗口内既无 DiD 归因结论，也无有效性账本记录，不下结论".to_string(),
        "negative" => format!(
            "全本体净收益为负（{:+} tok）：本体当前净亏，收益不足以覆盖自身开销；最大成本项：{}",
            body_net.unwrap_or(0),
            cost_item
        ),
        "positive" => format!(
            "全本体净收益为正（{:+} tok）：收益可覆盖自身开销；最大成本项：{}",
            body_net.unwrap_or(0),
            cost_item
        ),
        _ => "仅有 DiD 口径结论，无有效性账本记录，全本体净值不可估".to_string(),
    };

    let summary = RoiSummary {
        window_days: days,
        generated_at: chrono::DateTime::from_timestamp(now_ts, 0)
            .map(|d| d.to_rfc3339())
            .unwrap_or_default(),
        benefit: BenefitBreakdown {
            did_net_avoided_tokens,
            did_decidable,
            ledger_saved_tokens,
            ledger_calls,
        },
        cost: CostBreakdown {
            injection_tokens: adopted_tokens,
            body_output_tokens,
            body_output_calls,
            body_hook_p95_us: percentile_p95(&hook_elapsed),
            body_hook_avg_us: if hook_elapsed.is_empty() {
                0
            } else {
                hook_elapsed.iter().sum::<u64>() / hook_elapsed.len() as u64
            },
            body_hook_calls: hook_calls,
            body_hook_measured_calls: hook_elapsed.len() as u64,
        },
        injection: InjectionCost {
            measured_tokens,
            measured_count,
            reconstructed_tokens,
            reconstructed_count,
            adopted,
            adopted_tokens,
            deviation_pct,
            deviation_alert,
        },
        net: NetValue {
            prescription_chain_net_tokens: chain_net,
            prescription_chain_roi: chain_roi,
            body_net_tokens: body_net,
            body_roi,
            negative,
            top_cost_item: cost_item,
        },
        verdict: verdict.to_string(),
        verdict_note,
        audit_truncated,
    };

    let mut basis = format!(
        "口径：收益 A = DiD 实测反推净避免 token（保守），成本 ① = 注入 Agent 上下文的 token（{}）；收益 B = 有效性账本规则基线节省 token（乐观），成本 ② = 本体自身 MCP 调用输出 token；延迟单列不折算；窗口 {} 天；全局口径",
        summary.injection.adopted, days
    );
    if deviation_alert {
        basis.push_str(&format!(
            "；注入双口径偏差 {:+.1}%（超过 ±{:.0}% 阈值，重建口径与实测口径偏差较大）",
            deviation_pct.unwrap_or(0.0),
            INJECTION_DEVIATION_ALERT_PCT
        ));
    }
    if summary.injection.reconstructed_count == 0 && summary.injection.measured_tokens > 0 {
        basis.push_str("；窗口内无处方记录，重建口径无适用对象（注入多来自非处方通道，故不与实测比偏差）");
    } else if summary.injection.reconstructed_count > 0
        && summary.injection.reconstructed_tokens == 0
    {
        basis.push_str("；重建口径未能回溯到回灌文本（会话事件缺失或已裁剪），偏差告警可能源于此");
    }
    if summary.cost.body_hook_calls > 0
        && summary.cost.body_hook_measured_calls * 2 < summary.cost.body_hook_calls
    {
        basis.push_str(&format!(
            "；延迟口径仅覆盖 {}/{} 个 hook 事件（未记录耗时的事件不计入，P95 只反映有计量的样本）",
            summary.cost.body_hook_measured_calls, summary.cost.body_hook_calls
        ));
    }
    if audit_truncated {
        basis.push_str(&format!(
            "；审计事件达到查询上限 {} 条，结果为部分聚合",
            AUDIT_EVENT_LIMIT
        ));
    }
    // Phase 97: 随机化对照组开启期间，收益 A 只含「立即臂」样本——延迟臂不进疗效账本。
    // 跨期数字不可直接比较，必须显式披露，否则净值账会被误读为「整体都省了这么多」。
    let ab_records = crate::audit::eagle::experiment::load_assignments();
    if !ab_records.is_empty() {
        let control_pending = ab_records
            .iter()
            .filter(|a| a.arm == crate::audit::eagle::experiment::ARM_CONTROL)
            .count();
        basis.push_str(&format!(
            "；随机化对照组存在历史分配（AB 账本 {} 条，其中延迟臂 {} 条不进疗效账本）→ 收益 A 只含立即臂样本、注入成本含延迟臂投递，跨期数字不可直接比较",
            ab_records.len(),
            control_pending
        ));
    }

    RoiReport {
        scope: "global".to_string(),
        summary,
        discipline: discipline_notes(),
        basis_note: basis,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn net_prescription_chain_pairs_same_caliber() {
        let (net, roi) = net_prescription_chain(Some(1000), 200);
        assert_eq!(net, Some(800));
        assert_eq!(roi, Some(500.0), "1000 ÷ 200 = 5 → 500%");
    }

    #[test]
    fn net_prescription_chain_none_without_benefit() {
        let (net, roi) = net_prescription_chain(None, 200);
        assert_eq!(net, None);
        assert_eq!(roi, None);
    }

    #[test]
    fn net_body_pairs_b_with_costs() {
        let (net, roi) = net_body(5000, 200, 300);
        assert_eq!(net, Some(4500));
        assert_eq!(roi, Some(1000.0), "5000 ÷ 500 = 10 → 1000%");
    }

    #[test]
    fn net_body_negative_is_reported_as_is() {
        let (net, _roi) = net_body(100, 200, 300);
        assert_eq!(net, Some(-400), "净亏必须如实报负");
    }

    #[test]
    fn roi_ratio_none_when_cost_zero() {
        assert_eq!(roi_ratio(1000, 0), None);
    }

    #[test]
    fn injection_deviation_alert_over_threshold() {
        let (dev, alert) = injection_deviation(100, 200);
        assert_eq!(dev, Some(100.0));
        assert!(alert);
        let (dev, alert) = injection_deviation(100, 105);
        assert_eq!(dev, Some(5.0));
        assert!(!alert);
    }

    #[test]
    fn injection_deviation_none_without_measurement() {
        let (dev, alert) = injection_deviation(0, 500);
        assert_eq!(dev, None);
        assert!(!alert);
    }

    #[test]
    fn top_cost_item_picks_larger() {
        assert!(top_cost_item(500, 100).contains("注入成本"));
        assert!(top_cost_item(100, 1000).contains("本体调用输出"));
        assert_eq!(top_cost_item(0, 0), "无 token 成本项");
    }

    #[test]
    fn discipline_notes_have_nine_items() {
        let notes = discipline_notes();
        assert_eq!(notes.len(), 9);
        assert!(notes.iter().all(|n| !n.trim().is_empty()));
        assert!(notes[0].contains("同口径"));
    }

    #[test]
    fn window_str_mapping() {
        assert_eq!(window_str(1), "24h");
        assert_eq!(window_str(7), "7d");
        assert_eq!(window_str(30), "30d");
        assert_eq!(window_str(90), "all");
    }

    #[test]
    fn percentile_p95_edge_cases() {
        assert_eq!(percentile_p95(&[]), 0);
        let values: Vec<u64> = (1..=100).collect();
        assert_eq!(percentile_p95(&values), 95);
    }

    #[test]
    fn empty_report_has_stable_keys() {
        let storage = Storage::open_in_memory().expect("open storage");
        let now = chrono::Utc::now().timestamp();
        let rep = build_roi_from_storage(&storage, 7, now);
        assert_eq!(rep.scope, "global");
        assert_eq!(rep.discipline.len(), 9);
        assert_eq!(rep.summary.verdict, "insufficient_data");
        let v = serde_json::to_value(&rep).unwrap_or(serde_json::Value::Null);
        for k in ["scope", "summary", "discipline", "basis_note"] {
            assert!(v.get(k).is_some(), "报告缺少字段 {}", k);
        }
        let s = v.get("summary").cloned().unwrap_or(serde_json::Value::Null);
        for k in ["benefit", "cost", "injection", "net", "verdict", "verdict_note"] {
            assert!(s.get(k).is_some(), "汇总缺少字段 {}", k);
        }
    }
}
