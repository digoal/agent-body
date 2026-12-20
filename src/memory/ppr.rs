//! Pure-Rust deterministic sparse Personalized PageRank (PPR) associative recall channel.
//!
//! Zero external dependencies. Supports recognition-memory seed pruning, damped power
//! iteration with dangling-node mass redistribution, and deterministic tie-breaking.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Frozen reproducible retrieval experiment profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum RetrievalProfile {
    #[default]
    Standard7Way,
    DeepWithPpr,
}

impl RetrievalProfile {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Standard7Way => "standard_7way",
            Self::DeepWithPpr => "deep_with_ppr",
        }
    }
}

/// Directed weighted edge in the local associative memory graph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PprEdge {
    pub src: String,
    pub dst: String,
    pub weight: f32,
}

impl PprEdge {
    pub fn new(src: impl Into<String>, dst: impl Into<String>, weight: f32) -> Self {
        Self {
            src: src.into(),
            dst: dst.into(),
            weight,
        }
    }
}

/// Configuration for local sparse Personalized PageRank.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PprConfig {
    pub damping: f32,
    pub max_iters: usize,
    pub tolerance: f32,
    pub min_seed_score: f32,
    pub top_k: usize,
}

impl Default for PprConfig {
    fn default() -> Self {
        Self {
            damping: 0.85,
            max_iters: 20,
            tolerance: 1e-5,
            min_seed_score: 0.01,
            top_k: 20,
        }
    }
}

/// Expands directed edges into symmetric undirected edges with equal weights.
pub fn expand_undirected_edges(edges: &[PprEdge]) -> Vec<PprEdge> {
    let mut out = Vec::with_capacity(edges.len() * 2);
    for e in edges {
        out.push(e.clone());
        if e.src != e.dst {
            out.push(PprEdge {
                src: e.dst.clone(),
                dst: e.src.clone(),
                weight: e.weight,
            });
        }
    }
    out
}

/// Computes pure-Rust deterministic sparse Personalized PageRank scores.
///
/// Returns up to `config.top_k` `(node_id, score)` pairs sorted descending by score,
/// with deterministic ascending `node_id` tie-breaking.
pub fn compute_ppr_scores(
    seeds: &[(String, f32)],
    edges: &[PprEdge],
    config: &PprConfig,
) -> Vec<(String, f32)> {
    if config.top_k == 0 || seeds.is_empty() {
        return Vec::new();
    }

    // Recognition-memory seed pruning & aggregation.
    let mut seed_weights: BTreeMap<String, f32> = BTreeMap::new();
    for (id, score) in seeds {
        if id.is_empty() || !score.is_finite() || *score < config.min_seed_score {
            continue;
        }
        let entry = seed_weights.entry(id.clone()).or_insert(0.0);
        *entry += *score;
    }
    if seed_weights.is_empty() {
        return Vec::new();
    }

    // Assign deterministic integer IDs in sorted node_id order.
    let mut node_to_idx: BTreeMap<String, usize> = BTreeMap::new();
    for id in seed_weights.keys() {
        let next = node_to_idx.len();
        node_to_idx.entry(id.clone()).or_insert(next);
    }
    let valid_edges: Vec<&PprEdge> = edges
        .iter()
        .filter(|e| {
            !e.src.is_empty()
                && !e.dst.is_empty()
                && e.weight.is_finite()
                && e.weight > 0.0
        })
        .collect();
    for e in &valid_edges {
        if !node_to_idx.contains_key(&e.src) {
            let next = node_to_idx.len();
            node_to_idx.insert(e.src.clone(), next);
        }
        if !node_to_idx.contains_key(&e.dst) {
            let next = node_to_idx.len();
            node_to_idx.insert(e.dst.clone(), next);
        }
    }

    // Rebuild dense node_id index after inserting all keys in BTreeMap order.
    let mut idx_to_node: Vec<String> = Vec::with_capacity(node_to_idx.len());
    for (idx, (name, slot)) in node_to_idx.iter_mut().enumerate() {
        *slot = idx;
        idx_to_node.push(name.clone());
    }
    let n = idx_to_node.len();

    let seed_sum: f32 = seed_weights.values().copied().sum();
    if seed_sum <= 0.0 || !seed_sum.is_finite() {
        return Vec::new();
    }
    let mut teleport = vec![0.0f32; n];
    for (id, w) in &seed_weights {
        if let Some(&idx) = node_to_idx.get(id) {
            teleport[idx] = w / seed_sum;
        }
    }

    // Build sparse outgoing adjacency lists.
    let mut out_adj: Vec<Vec<(usize, f32)>> = vec![Vec::new(); n];
    let mut out_weight_sum = vec![0.0f32; n];
    for e in valid_edges {
        if let (Some(&u), Some(&v)) = (node_to_idx.get(&e.src), node_to_idx.get(&e.dst)) {
            out_adj[u].push((v, e.weight));
            out_weight_sum[u] += e.weight;
        }
    }

    let alpha = config.damping.clamp(0.0, 0.9999);
    let one_minus_alpha = 1.0 - alpha;
    let mut rank = teleport.clone();
    let mut next_rank = vec![0.0f32; n];

    for _ in 0..config.max_iters {
        let mut dangling_mass = 0.0f32;
        for u in 0..n {
            if out_weight_sum[u] <= 0.0 {
                dangling_mass += rank[u];
            }
        }

        let base_factor = one_minus_alpha + alpha * dangling_mass;
        for u in 0..n {
            next_rank[u] = base_factor * teleport[u];
        }

        for u in 0..n {
            let denom = out_weight_sum[u];
            if denom <= 0.0 {
                continue;
            }
            let push_base = alpha * (rank[u] / denom);
            for &(v, w) in &out_adj[u] {
                next_rank[v] += push_base * w;
            }
        }

        let mut l1_diff = 0.0f32;
        for u in 0..n {
            l1_diff += (next_rank[u] - rank[u]).abs();
        }
        std::mem::swap(&mut rank, &mut next_rank);
        if l1_diff <= config.tolerance {
            break;
        }
    }

    let mut scored: Vec<(String, f32)> = idx_to_node
        .into_iter()
        .zip(rank)
        .filter(|(_, s)| s.is_finite() && *s > 0.0)
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    scored.truncate(config.top_k);
    scored
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ppr_surfaces_multihop_connected_memory() {
        let seeds = vec![("seed-a".to_string(), 1.0)];
        let edges = vec![
            PprEdge::new("seed-a", "bridge-b", 1.0),
            PprEdge::new("bridge-b", "target-c", 1.0),
            PprEdge::new("isolated-x", "isolated-y", 1.0),
        ];
        let scores = compute_ppr_scores(&seeds, &edges, &PprConfig::default());
        let ids: Vec<&str> = scores.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, vec!["seed-a", "bridge-b", "target-c"]);
        assert!(scores[0].1 > scores[1].1);
        assert!(scores[1].1 > scores[2].1);
    }

    #[test]
    fn test_ppr_prunes_low_seeds_and_breaks_ties_deterministically() {
        let seeds = vec![
            ("tiny".to_string(), 0.001),
            ("a".to_string(), 1.0),
        ];
        let edges = vec![
            PprEdge::new("a", "n-beta", 1.0),
            PprEdge::new("a", "n-alpha", 1.0),
        ];
        let scores = compute_ppr_scores(&seeds, &edges, &PprConfig::default());
        let ids: Vec<&str> = scores.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, vec!["a", "n-alpha", "n-beta"]);
    }
}
