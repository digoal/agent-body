//! JIT 记忆检索自适应打包器 (JIT Recall Progressive Packer)
//!
//! 在严格的 `budget_tokens` 上限内，对命中的历史记忆按重要度 (`pinned` / `trust_level=high` / `decision`)
//! 执行渐进式分级打包：高可预测/预算充裕时原样展开；预算受限时先保关键记忆不丢档，再按剩余预算渐进扩容。

use crate::brief::{estimate_tokens, strip_decorative_noise, truncate_clean, truncate_to_budget_clean};

/// 记忆召回披露粒度
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MemoryDetailLevel {
    /// 极简摘要行 + ID 指针
    Micro,
    /// JIT 预算自适应分级打包（默认）
    #[default]
    Standard,
    /// 全文输出（超预算时按行截断）
    Full,
}

impl MemoryDetailLevel {
    pub fn from_str_opt(s: Option<&str>) -> Self {
        match s.map(str::trim).unwrap_or("").to_ascii_lowercase().as_str() {
            "micro" => Self::Micro,
            "full" => Self::Full,
            _ => Self::Standard,
        }
    }
}

/// 待打包的单条记忆视图
#[derive(Debug, Clone)]
pub struct JitMemoryEntry<'a> {
    pub id: &'a str,
    pub memory_type: &'a str,
    pub content: &'a str,
    pub summary: Option<&'a str>,
    pub pinned: bool,
    pub trust_level: &'a str,
    pub provenance: Option<&'a str>,
    pub meta_suffix: String,
}

/// JIT 打包产物与可观测指标
#[derive(Debug, Clone, PartialEq)]
pub struct JitPackResult {
    pub text: String,
    pub tokens_used: usize,
    pub total_hits: usize,
    pub included_hits: usize,
    pub critical_total: usize,
    pub critical_included: usize,
    pub compressed_hits: usize,
    pub truncated: bool,
    pub delivered_items: Vec<crate::memory::receipt::RecallDeliveredItem>,
    pub omitted_items: Vec<crate::memory::receipt::RecallOmittedItem>,
}

/// 判断记忆是否属于关键记忆（优先保真，避免被长尾低优记忆挤出预算）
pub fn is_critical_memory(pinned: bool, trust_level: &str, memory_type: &str) -> bool {
    pinned
        || trust_level.eq_ignore_ascii_case("high")
        || memory_type.eq_ignore_ascii_case("decision")
}

/// 判断是否属于自动会话收尾/流水任务记忆（Standard 模式下不展开长表格正文，也不计入非 pinned 关键记忆）
pub fn is_auto_session_entry(entry: &JitMemoryEntry<'_>) -> bool {
    if entry.pinned {
        return false;
    }
    if entry
        .provenance
        .map(str::trim)
        .is_some_and(|p| p.eq_ignore_ascii_case("session:close"))
    {
        return true;
    }
    if !entry.memory_type.eq_ignore_ascii_case("task") {
        return false;
    }
    entry.content.starts_with("## 会话收尾记录")
        || entry.content.contains("Auto Session Summary")
        || entry.content.contains("完工环境总结")
        || entry.content.contains("宿主环境变更回溯")
        || entry.content.contains("| 文件路径 | 状态 |")
        || entry.content.contains("| 时间 | 类型 | 目标对象 |")
}

fn is_critical_entry(entry: &JitMemoryEntry<'_>) -> bool {
    !is_auto_session_entry(entry)
        && is_critical_memory(entry.pinned, entry.trust_level, entry.memory_type)
}

fn format_full_line(entry: &JitMemoryEntry<'_>) -> String {
    let pin = if entry.pinned { "|★" } else { "" };
    format!(
        "  - [{}{}] {}{} (ID: {})\n",
        entry.memory_type, pin, entry.content, entry.meta_suffix, entry.id
    )
}

/// 判断摘要文本是否为历史睡眠压缩遗留的零熵占位符或无信息量短串。
pub(crate) fn is_placeholder_summary(s: &str) -> bool {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("sleep compacted summary (")
        || lower.starts_with("sleep summary snapshot (")
        || lower.starts_with("[sleep_compaction")
        || trimmed.ends_with("待补实质结论")
        || trimmed == "无有效摘要条款"
}

/// 从记忆正文中剔除睡眠压缩装饰行/占位头，提取实质性可读文本。
pub(crate) fn extract_substantive_text(raw: &str) -> String {
    let mut kept = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed == "---" || is_placeholder_summary(trimmed) {
            continue;
        }
        if trimmed.starts_with("[历史摘要已无损归档至快照") {
            continue;
        }
        let cleaned = strip_decorative_noise(trimmed);
        if !cleaned.is_empty() && !is_placeholder_summary(&cleaned) {
            kept.push(cleaned);
        }
    }
    if kept.is_empty() {
        let fallback = strip_decorative_noise(raw);
        if is_placeholder_summary(&fallback) {
            String::new()
        } else {
            fallback
        }
    } else {
        kept.join("；")
    }
}

fn format_compact_line(entry: &JitMemoryEntry<'_>, max_chars: usize) -> String {
    let pin = if entry.pinned { "|★" } else { "" };
    let base = entry
        .summary
        .filter(|s| !is_placeholder_summary(s))
        .map(strip_decorative_noise)
        .filter(|s| !s.is_empty() && !is_placeholder_summary(s))
        .unwrap_or_else(|| extract_substantive_text(entry.content));
    let snippet = truncate_clean(&base, max_chars);
    format!(
        "  - [{}{}] {}{} (ID: {})\n",
        entry.memory_type, pin, snippet, entry.meta_suffix, entry.id
    )
}

fn render_candidate(header: &str, lines: &[Option<String>], trailing_notice: &str) -> String {
    let mut out = String::from(header);
    for line in lines.iter().flatten() {
        out.push_str(line);
    }
    if !trailing_notice.is_empty() {
        out.push_str(trailing_notice);
    }
    out
}

fn count_delivered(text: &str, entries: &[JitMemoryEntry<'_>]) -> (usize, usize) {
    let mut included = 0usize;
    let mut critical_included = 0usize;
    for e in entries {
        let marker = format!("(ID: {})", e.id);
        if text.contains(&marker) {
            included += 1;
            if is_critical_entry(e) {
                critical_included += 1;
            }
        }
    }
    (included, critical_included)
}

fn build_pack_trace(
    text: &str,
    entries: &[JitMemoryEntry<'_>],
    full_lines: &[String],
    detail: MemoryDetailLevel,
    chosen: Option<&[Option<String>]>,
    is_compressed: Option<&[bool]>,
) -> (
    Vec<crate::memory::receipt::RecallDeliveredItem>,
    Vec<crate::memory::receipt::RecallOmittedItem>,
) {
    let mut delivered = Vec::new();
    let mut omitted = Vec::new();
    for (idx, e) in entries.iter().enumerate() {
        let marker = format!("(ID: {})", e.id);
        let full_line = full_lines
            .get(idx)
            .cloned()
            .unwrap_or_else(|| format_full_line(e));
        if text.contains(&marker) {
            let compressed = is_compressed
                .and_then(|c| c.get(idx).copied())
                .unwrap_or(false);
            let detail_label = match detail {
                MemoryDetailLevel::Micro => "micro",
                MemoryDetailLevel::Full => "full",
                MemoryDetailLevel::Standard => {
                    if compressed {
                        "compressed"
                    } else {
                        "standard"
                    }
                }
            };
            let rendered_line = chosen
                .and_then(|slots| slots.get(idx))
                .and_then(|s| s.as_ref())
                .unwrap_or(&full_line);
            delivered.push(crate::memory::receipt::RecallDeliveredItem {
                id: e.id.to_string(),
                kind: e.memory_type.to_string(),
                detail_level: detail_label.to_string(),
                tokens_estimated: estimate_tokens(rendered_line),
                fts_rank: None,
                vec_rank: None,
                rrf_score: None,
            });
        } else {
            omitted.push(crate::memory::receipt::RecallOmittedItem {
                id: e.id.to_string(),
                reason: "budget_exceeded".to_string(),
                tokens_estimated: estimate_tokens(&full_line),
            });
        }
    }
    (delivered, omitted)
}

/// 将记忆条目按 `detail` 与 `budget_tokens` 进行自适应打包
pub fn pack_memory_entries(
    header: &str,
    entries: &[JitMemoryEntry<'_>],
    budget_tokens: usize,
    detail: MemoryDetailLevel,
) -> JitPackResult {
    let total_hits = entries.len();
    let critical_total = entries.iter().filter(|e| is_critical_entry(e)).count();

    if budget_tokens == 0 {
        let full_lines: Vec<String> = entries.iter().map(format_full_line).collect();
        let (delivered_items, omitted_items) =
            build_pack_trace("", entries, &full_lines, detail, None, None);
        return JitPackResult {
            text: String::new(),
            tokens_used: 0,
            total_hits,
            included_hits: 0,
            critical_total,
            critical_included: 0,
            compressed_hits: 0,
            truncated: !entries.is_empty(),
            delivered_items,
            omitted_items,
        };
    }

    if entries.is_empty() {
        let text = if estimate_tokens(header) > budget_tokens {
            truncate_to_budget_clean(header.to_string(), budget_tokens)
        } else {
            header.to_string()
        };
        let tokens_used = estimate_tokens(&text);
        return JitPackResult {
            text,
            tokens_used,
            total_hits: 0,
            included_hits: 0,
            critical_total: 0,
            critical_included: 0,
            compressed_hits: 0,
            truncated: false,
            delivered_items: Vec::new(),
            omitted_items: Vec::new(),
        };
    }

    let full_lines: Vec<String> = entries.iter().map(format_full_line).collect();

    if detail == MemoryDetailLevel::Full {
        let mut raw = String::from(header);
        for line in &full_lines {
            raw.push_str(line);
        }
        let truncated = estimate_tokens(&raw) > budget_tokens;
        let text = if truncated {
            truncate_to_budget_clean(raw, budget_tokens)
        } else {
            raw
        };
        let (included_hits, critical_included) = count_delivered(&text, entries);
        let (delivered_items, omitted_items) =
            build_pack_trace(&text, entries, &full_lines, detail, None, None);
        return JitPackResult {
            tokens_used: estimate_tokens(&text),
            text,
            total_hits,
            included_hits,
            critical_total,
            critical_included,
            compressed_hits: 0,
            truncated,
            delivered_items,
            omitted_items,
        };
    }

    let has_auto_session = entries.iter().any(is_auto_session_entry);
    if detail == MemoryDetailLevel::Standard && !has_auto_session {
        let mut raw_all = String::from(header);
        for line in &full_lines {
            raw_all.push_str(line);
        }
        let tokens_all = estimate_tokens(&raw_all);
        if tokens_all <= budget_tokens {
            let (delivered_items, omitted_items) =
                build_pack_trace(&raw_all, entries, &full_lines, detail, None, None);
            return JitPackResult {
                text: raw_all,
                tokens_used: tokens_all,
                total_hits,
                included_hits: total_hits,
                critical_total,
                critical_included: total_hits.min(critical_total),
                compressed_hits: 0,
                truncated: false,
                delivered_items,
                omitted_items,
            };
        }
    }

    // 关键记忆优先配额，保持组内相对排序
    let mut priority_order: Vec<usize> = Vec::with_capacity(entries.len());
    for (i, e) in entries.iter().enumerate() {
        if is_critical_entry(e) {
            priority_order.push(i);
        }
    }
    for (i, e) in entries.iter().enumerate() {
        if !is_critical_entry(e) {
            priority_order.push(i);
        }
    }

    let compact_chars = match detail {
        MemoryDetailLevel::Micro => 72,
        MemoryDetailLevel::Standard | MemoryDetailLevel::Full => 84,
    };
    let compact_lines: Vec<String> = entries
        .iter()
        .map(|e| format_compact_line(e, compact_chars))
        .collect();
    let notice = if budget_tokens <= 40 || detail == MemoryDetailLevel::Micro {
        "…（已截断）\n"
    } else {
        "…（已截断，已按 JIT 预算压缩次要记忆，可传 detail_level=full 展开）\n"
    };

    let mut chosen: Vec<Option<String>> = vec![None; entries.len()];
    let mut is_compressed = vec![false; entries.len()];

    // Pass 1: 优先放入压缩摘要行（先关键后次要），预留 notice 空间避免最终被强砍
    for &idx in &priority_order {
        let prev = chosen[idx].take();
        chosen[idx] = Some(compact_lines[idx].clone());
        let reserve_notice = if detail == MemoryDetailLevel::Micro
            && chosen.iter().filter(|x| x.is_some()).count() == entries.len()
        {
            ""
        } else {
            notice
        };
        let cand = render_candidate(header, &chosen, reserve_notice);
        if estimate_tokens(&cand) <= budget_tokens {
            is_compressed[idx] = compact_lines[idx].len() < full_lines[idx].len();
        } else {
            chosen[idx] = prev;
        }
    }

    // 若极窄预算下连 header + 第一条紧凑行 + notice 都无法容纳，走清洁行截断回退
    if chosen.iter().all(|x| x.is_none()) {
        let first_idx = priority_order[0];
        let raw = format!("{}{}", header, compact_lines[first_idx]);
        let text = truncate_to_budget_clean(raw, budget_tokens);
        let (included_hits, critical_included) = count_delivered(&text, entries);
        let fallback_slots: Vec<Option<String>> = entries
            .iter()
            .enumerate()
            .map(|(i, _)| (i == first_idx).then(|| compact_lines[first_idx].clone()))
            .collect();
        let fallback_compressed: Vec<bool> = vec![true; entries.len()];
        let (delivered_items, omitted_items) = build_pack_trace(
            &text,
            entries,
            &full_lines,
            detail,
            Some(&fallback_slots),
            Some(&fallback_compressed),
        );
        return JitPackResult {
            tokens_used: estimate_tokens(&text),
            text,
            total_hits,
            included_hits,
            critical_total,
            critical_included,
            compressed_hits: included_hits,
            truncated: true,
            delivered_items,
            omitted_items,
        };
    }

    // Pass 2 (仅 Standard): 用剩余预算优先把关键记忆升级回中摘要/全文
    if detail == MemoryDetailLevel::Standard {
        let all_included = chosen.iter().all(|x| x.is_some());
        for &idx in &priority_order {
            if chosen[idx].is_none() || !is_compressed[idx] {
                continue;
            }
            let prev = chosen[idx].clone();
            let would_need_notice = !all_included || is_compressed.iter().enumerate().any(|(i, &c)| i != idx && c);
            let trail = if would_need_notice { notice } else { "" };

            chosen[idx] = Some(full_lines[idx].clone());
            if !is_auto_session_entry(&entries[idx])
                && estimate_tokens(&render_candidate(header, &chosen, trail)) <= budget_tokens
            {
                is_compressed[idx] = false;
                continue;
            }

            let expanded = format_compact_line(&entries[idx], 220);
            if expanded.len() > compact_lines[idx].len() {
                chosen[idx] = Some(expanded);
                if estimate_tokens(&render_candidate(header, &chosen, notice)) <= budget_tokens {
                    is_compressed[idx] = true;
                    continue;
                }
            }
            chosen[idx] = prev;
        }
    }

    let included_count = chosen.iter().filter(|x| x.is_some()).count();
    let compressed_hits = chosen
        .iter()
        .enumerate()
        .filter(|(i, slot)| slot.is_some() && is_compressed[*i])
        .count();
    let truncated = included_count < total_hits || compressed_hits > 0;
    let trail = if truncated { notice } else { "" };

    let mut text = render_candidate(header, &chosen, trail);
    if estimate_tokens(&text) > budget_tokens {
        text = truncate_to_budget_clean(text, budget_tokens);
    }

    let (included_hits, critical_included) = count_delivered(&text, entries);
    let (delivered_items, omitted_items) = build_pack_trace(
        &text,
        entries,
        &full_lines,
        detail,
        Some(&chosen),
        Some(&is_compressed),
    );
    JitPackResult {
        tokens_used: estimate_tokens(&text),
        text,
        total_hits,
        included_hits,
        critical_total,
        critical_included,
        compressed_hits,
        truncated,
        delivered_items,
        omitted_items,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_standard_mode_caps_auto_session_table_while_preserving_decision() {
        let long_table = format!(
            "## 会话收尾记录\n| 文件路径 | 状态 |\n{}",
            "| /root/new/src/agent-body/src/mod.rs | modified |\n".repeat(40)
        );
        let entries = vec![
            JitMemoryEntry {
                id: "sess-close-1",
                memory_type: "task",
                trust_level: "high",
                pinned: false,
                provenance: None,
                content: &long_table,
                summary: None,
                meta_suffix: String::new(),
            },
            JitMemoryEntry {
                id: "dec-1",
                memory_type: "decision",
                trust_level: "high",
                pinned: false,
                provenance: None,
                content: "核心架构决策：始终优先保留决策原意",
                summary: None,
                meta_suffix: String::new(),
            },
        ];

        let packed = pack_memory_entries(
            "召回:\n",
            &entries,
            1200,
            MemoryDetailLevel::Standard,
        );
        assert!(packed.text.contains("核心架构决策：始终优先保留决策原意"));
        assert!(packed.text.len() < long_table.len(), "Standard 模式应压缩 session:close 大表格");
        assert!(packed.compressed_hits >= 1);
    }

    #[test]
    fn test_standard_mode_folds_prod_session_close_template_and_respects_pinned() {
        let prod_table = format!(
            "会话 [abc] 完工环境总结 (dry_run: false):\n### 宿主环境变更回溯 (Changes Summary)\n| 时间 | 类型 | 目标对象 | 来源 | 简要说明 |\n{}",
            "| 2026-12-10 | file | /root/new/src/agent-body/src/lib.rs | edit | 更新核心逻辑与校验 |\n".repeat(12)
        );
        // 1) provenance = Some("session:close") 确定性折叠
        let with_prov = vec![
            JitMemoryEntry {
                id: "sess-prod-1",
                memory_type: "note",
                trust_level: "high",
                pinned: false,
                provenance: Some("session:close"),
                content: &prod_table,
                summary: None,
                meta_suffix: String::new(),
            },
            JitMemoryEntry {
                id: "dec-keep-1",
                memory_type: "decision",
                trust_level: "high",
                pinned: false,
                provenance: Some("manual"),
                content: "核心架构决策：保留关键技术选型说明",
                summary: None,
                meta_suffix: String::new(),
            },
        ];
        let packed_prov = pack_memory_entries(
            "召回:\n",
            &with_prov,
            1200,
            MemoryDetailLevel::Standard,
        );
        assert!(packed_prov.text.contains("核心架构决策：保留关键技术选型说明"));
        assert!(packed_prov.text.len() < prod_table.len());
        assert_eq!(packed_prov.compressed_hits, 1);

        // 2) provenance = None 但 memory_type = "task" 且命中真实模板文案兜底
        let with_template = vec![JitMemoryEntry {
            id: "sess-prod-2",
            memory_type: "task",
            trust_level: "high",
            pinned: false,
            provenance: None,
            content: &prod_table,
            summary: None,
            meta_suffix: String::new(),
        }];
        let packed_tpl = pack_memory_entries(
            "召回:\n",
            &with_template,
            1200,
            MemoryDetailLevel::Standard,
        );
        assert!(packed_tpl.text.len() < prod_table.len());
        assert_eq!(packed_tpl.compressed_hits, 1);

        // 3) pinned = true 即使 provenance = Some("session:close") 也不折叠
        let pinned_entry = vec![JitMemoryEntry {
            id: "sess-pinned-1",
            memory_type: "task",
            trust_level: "high",
            pinned: true,
            provenance: Some("session:close"),
            content: &prod_table,
            summary: None,
            meta_suffix: String::new(),
        }];
        let packed_pinned = pack_memory_entries(
            "召回:\n",
            &pinned_entry,
            2000,
            MemoryDetailLevel::Standard,
        );
        assert_eq!(packed_pinned.compressed_hits, 0);
        assert!(packed_pinned.text.contains("| 时间 | 类型 | 目标对象 | 来源 | 简要说明 |"));
    }

    #[test]
    fn test_jit_pack_preserves_95pct_critical_recall_and_cuts_tokens_30pct() {
        let mut owned_contents: Vec<String> = Vec::new();
        let mut owned_ids: Vec<String> = Vec::new();
        for i in 0..20 {
            owned_ids.push(format!("mem-{i:02}"));
            let kind = if i < 10 { "关键架构决策" } else { "长尾调试过程日志" };
            owned_contents.push(format!(
                "{kind} #{i:02}：{} 保持多租户事务一致性、防死锁退避、增量索引对齐与可观测定价模型。",
                "补充上下文背景说明与历史排障细节记录，".repeat(8)
            ));
        }

        let entries: Vec<JitMemoryEntry<'_>> = (0..20)
            .map(|i| JitMemoryEntry {
                id: &owned_ids[i],
                memory_type: if i < 10 { "decision" } else { "note" },
                content: &owned_contents[i],
                summary: if i < 10 {
                    Some("核心事务与索引不变式决策摘要")
                } else {
                    None
                },
                pinned: i < 5,
                trust_level: if i < 10 { "high" } else { "low" },
                provenance: None,
                meta_suffix: " [RRF: 0.0310]".to_string(),
            })
            .collect();

        let header = "记忆检索结果 (混合模式 RRF, gate=bypass, 共 20 条):\n";
        let naive = pack_memory_entries(header, &entries, 100_000, MemoryDetailLevel::Full);
        let jit = pack_memory_entries(header, &entries, 1200, MemoryDetailLevel::Standard);

        assert!(jit.tokens_used <= 1200, "JIT 必须严格守住 1200 预算: {}", jit.tokens_used);
        let ratio = jit.tokens_used as f64 / naive.tokens_used as f64;
        assert!(
            ratio <= 0.70,
            "JIT Token 应至少压缩 30%: naive={}, jit={}, ratio={:.3}",
            naive.tokens_used,
            jit.tokens_used,
            ratio
        );
        let critical_recall = jit.critical_included as f64 / jit.critical_total as f64;
        assert!(
            critical_recall >= 0.95,
            "关键记忆召回率必须 >=95%: {}/{} ({:.1}%)",
            jit.critical_included,
            jit.critical_total,
            critical_recall * 100.0
        );
        assert!(jit.truncated);
    }

    #[test]
    fn test_jit_pack_micro_and_tiny_budget_hard_cap() {
        let body = format!("token-budget decision {}", "long memory content ".repeat(120));
        let entries = vec![JitMemoryEntry {
            id: "mem-tiny-1",
            memory_type: "decision",
            content: &body,
            summary: None,
            pinned: false,
            trust_level: "high",
            provenance: None,
            meta_suffix: String::new(),
        }];
        let micro = pack_memory_entries(
            "记忆检索结果 (FTS 纯文本, 共 1 条):\n",
            &entries,
            500,
            MemoryDetailLevel::Micro,
        );
        assert!(micro.tokens_used < 100);
        assert!(micro.text.contains("(ID: mem-tiny-1)"));

        let tiny = pack_memory_entries(
            "记忆检索结果 (FTS 纯文本, 共 1 条):\n",
            &entries,
            20,
            MemoryDetailLevel::Standard,
        );
        assert!(tiny.tokens_used <= 20, "tiny budget violated: {}", tiny.tokens_used);
        assert!(tiny.text.contains("已截断"));
    }

    #[test]
    fn test_jit_pack_trace_completeness() {
        let entries: Vec<JitMemoryEntry<'_>> = (0..6)
            .map(|i| JitMemoryEntry {
                id: match i {
                    0 => "mem-trace-0",
                    1 => "mem-trace-1",
                    2 => "mem-trace-2",
                    3 => "mem-trace-3",
                    4 => "mem-trace-4",
                    _ => "mem-trace-5",
                },
                memory_type: if i < 2 { "decision" } else { "episodic" },
                content: "long decision memory content for jit pack trace completeness validation across budget boundary",
                summary: None,
                pinned: i == 0,
                trust_level: if i < 2 { "high" } else { "low" },
                provenance: None,
                meta_suffix: String::new(),
            })
            .collect();
        let res = pack_memory_entries(
            "记忆检索:\n",
            &entries,
            85,
            MemoryDetailLevel::Standard,
        );
        assert_eq!(res.delivered_items.len() + res.omitted_items.len(), entries.len());
        assert!(!res.omitted_items.is_empty());
        assert!(res
            .omitted_items
            .iter()
            .all(|o| o.reason == "budget_exceeded"));
    }

    #[test]
    fn test_placeholder_summary_falls_back_to_substantive_content() {
        assert!(is_placeholder_summary("Sleep compacted summary (session)"));
        assert!(is_placeholder_summary("Sleep summary snapshot (eagle_remedy)"));
        assert!(!is_placeholder_summary("[pg] wal_level=replica reduces tail latency"));

        let entry = JitMemoryEntry {
            id: "sleep-sum-session",
            memory_type: "experience",
            content: "Sleep compacted summary (session)\n---\n本机 SQLite 启用 WAL 模式避免锁等待",
            summary: Some("Sleep compacted summary (session)"),
            pinned: false,
            trust_level: "medium",
            provenance: Some("sleep_compaction"),
            meta_suffix: String::new(),
        };
        let line = format_compact_line(&entry, 120);
        assert!(
            !line.contains("Sleep compacted summary (session)"),
            "placeholder summary leaked into compact line: {line}"
        );
        assert!(line.contains("SQLite 启用 WAL 模式"), "expected substantive fallback: {line}");
    }
}
