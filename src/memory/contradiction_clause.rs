//! 子句级极性冲突回退检测（从 `contradiction.rs` 拆分以控制单文件生产代码行上限）。

use super::contradiction::{
    extract_cjk_content_bigrams, extract_explicit_ports, extract_polarity, extract_strong_anchors,
    ContradictionKind, ContradictionMatch, PolarityHit, PolaritySign,
};

/// 判断是否为“道义情态 + 否定”复合结构（如 `必须禁止` / `必须关闭` / `must forbid`）。
pub(super) fn is_deontic_modal(term: &str) -> bool {
    matches!(
        term.trim().to_ascii_lowercase().as_str(),
        "必须" | "应该" | "需要" | "务必" | "must" | "should" | "require"
    )
}

/// 判断两侧是否指向互斥的拓扑角色（如只读副本 vs 主库节点，防 `FP_RW` 误报）。
pub(super) fn has_disjoint_role_scope(a: &str, b: &str) -> bool {
    let role = |text: &str| {
        let lower = text.to_ascii_lowercase();
        let is_replica = text.contains("只读副本")
            || text.contains("读副本")
            || text.contains("只读节点")
            || text.contains("备库")
            || text.contains("从库")
            || text.contains("只读库")
            || lower.contains("replica")
            || lower.contains("standby")
            || lower.contains("read-only")
            || lower.contains("readonly");
        let is_primary = text.contains("主库")
            || text.contains("主节点")
            || text.contains("写主")
            || lower.contains("primary")
            || lower.contains("leader")
            || lower.contains("master");
        match (is_replica, is_primary) {
            (true, false) => Some(true),
            (false, true) => Some(false),
            _ => None,
        }
    };
    matches!((role(a), role(b)), (Some(ra), Some(rb)) if ra != rb)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EnvScope {
    Prod,
    DevTest,
}

pub(super) fn has_disjoint_env_scope(a: &str, b: &str) -> bool {
    match (detect_env_scope(a), detect_env_scope(b)) {
        (Some(sa), Some(sb)) => sa != sb,
        _ => false,
    }
}

fn detect_env_scope(text: &str) -> Option<EnvScope> {
    let lower = text.to_lowercase();
    let is_prod = text.contains("生产环境")
        || text.contains("线上环境")
        || text.contains("生产库")
        || super::contradiction::find_ascii_word(&lower, "production").is_some()
        || super::contradiction::find_ascii_word(&lower, "prod").is_some();
    let is_dev = text.contains("开发环境")
        || text.contains("本地开发")
        || text.contains("测试环境")
        || text.contains("测试服务")
        || text.contains("本地调试")
        || super::contradiction::find_ascii_word(&lower, "development").is_some()
        || super::contradiction::find_ascii_word(&lower, "dev").is_some()
        || super::contradiction::find_ascii_word(&lower, "staging").is_some()
        || super::contradiction::find_ascii_word(&lower, "localhost").is_some();

    match (is_prod, is_dev) {
        (true, false) => Some(EnvScope::Prod),
        (false, true) => Some(EnvScope::DevTest),
        _ => None,
    }
}

/// 纯环境作用域 bigram，不得单独作为主题重合依据（防 `FP_CL` 误报）。
pub(super) fn is_env_scope_bigram(bg: &str) -> bool {
    matches!(
        bg,
        "开发" | "发环" | "环境" | "测试" | "试环" | "生产" | "产环" | "线上" | "上环" | "本地"
    )
}

pub(super) fn split_clauses(text: &str) -> Vec<&str> {
    text.split(['，', ',', '；', ';', '。', '！', '!', '？', '?', '\n'])
        .map(str::trim)
        .filter(|s| s.chars().count() >= 4)
        .collect()
}

/// 当整句极性因跨子句混合（如“禁止使用 SQLite ...，必须使用 DuckDB”）返回 `None` 时，
/// 逐对比较子句并施加“强非环境锚点重合 或 去环境词后 >=2 共享 CJK bigram”硬守卫。
pub(super) fn detect_clause_pair_conflict(
    a: &str,
    b: &str,
    shared_strong: &[String],
    shared_bigrams: &[String],
) -> Option<ContradictionMatch> {
    let clauses_a = split_clauses(a);
    let clauses_b = split_clauses(b);
    for ca in &clauses_a {
        let Some(pa): Option<PolarityHit> = extract_polarity(ca) else {
            continue;
        };
        for cb in &clauses_b {
            let Some(pb): Option<PolarityHit> = extract_polarity(cb) else {
                continue;
            };
            if pa.sign == pb.sign || has_disjoint_env_scope(ca, cb) || has_disjoint_role_scope(ca, cb) {
                continue;
            }
            let ca_ports = extract_explicit_ports(ca);
            let cb_ports = extract_explicit_ports(cb);
            if !ca_ports.is_empty() && !cb_ports.is_empty() && ca_ports.is_disjoint(&cb_ports) {
                continue;
            }
            let ca_strong = extract_strong_anchors(ca);
            let cb_strong = extract_strong_anchors(cb);
            if (ca_ports.is_empty() != cb_ports.is_empty()) && ca_strong.is_disjoint(&cb_strong) {
                continue;
            }
            let strong_overlap = ca_strong.intersection(&cb_strong).next().is_some();
            let non_env_bg_overlap = extract_cjk_content_bigrams(ca)
                .into_iter()
                .filter(|bg| !is_env_scope_bigram(bg))
                .filter(|bg| extract_cjk_content_bigrams(cb).contains(bg))
                .count();
            if !strong_overlap && non_env_bg_overlap < 2 {
                continue;
            }

            let mut anchors: Vec<String> = Vec::new();
            for item in shared_strong.iter().chain(shared_bigrams.iter()) {
                if !anchors.contains(item) {
                    anchors.push(item.clone());
                }
                if anchors.len() >= 5 {
                    break;
                }
            }
            let (neg_term, pos_term) = if pa.sign == PolaritySign::Negative {
                (&pa.term, &pb.term)
            } else {
                (&pb.term, &pa.term)
            };
            return Some(ContradictionMatch {
                reason: format!(
                    "语义对立冲突 ({} vs {}; 共同锚点: {})",
                    neg_term,
                    pos_term,
                    anchors.join(", ")
                ),
                shared_anchors: anchors,
                kind: ContradictionKind::PolarityConflict,
            });
        }
    }
    None
}
