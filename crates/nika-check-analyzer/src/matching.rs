// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Maximum bipartite matching and its König witness: the graph arithmetic
//! under the exact-parallelism read of `nika-check`'s `analysis` module.
//!
//! Descended from `nika-check`'s `analysis.rs` at the 25k prod-LOC wall. The
//! two functions read index adjacency lists and nothing of a workflow, so
//! they sit with the substrate. The caller bounds `n` (`nika-check` holds it
//! under its `ANALYSIS_TASK_CAP`): the matching is O(E√V) over an adjacency
//! the caller materialized, and the augmenting DFS recurses up to `n` frames.
//! Every index in `adj` is below `n`.

/// Hopcroft-Karp maximum bipartite matching (1973 · O(E√V)) over the
/// comparability graph: left `u` → right `v` for every `u ≺ v` in the
/// closure. Dilworth: width = n − |maximum matching|.
///
/// The √V phase bound needs BOTH textbook details: the BFS truncates at
/// the first layer reaching a free right vertex (`free_layer`), and the
/// DFS accepts a free right vertex only at exactly that layer — without
/// them phases may augment along non-shortest paths and the bound
/// degrades to O(V·E) (review finding · the matching stays maximum
/// either way by Berge, only the complexity claim breaks).
#[must_use]
pub fn hopcroft_karp(
    n: usize,
    adj: &[Vec<usize>],
) -> (Vec<Option<usize>>, Vec<Option<usize>>, usize) {
    let mut match_left: Vec<Option<usize>> = vec![None; n];
    let mut match_right: Vec<Option<usize>> = vec![None; n];
    let mut matched = 0usize;

    while let Some((mut dist, free_layer)) = hk_bfs(n, adj, &match_left, &match_right) {
        let mut progressed = false;
        for u in 0..n {
            if match_left[u].is_none()
                && hk_dfs(
                    u,
                    adj,
                    &mut dist,
                    free_layer,
                    &mut match_left,
                    &mut match_right,
                )
            {
                matched += 1;
                progressed = true;
            }
        }
        if !progressed {
            break;
        }
    }
    (match_left, match_right, matched)
}

/// BFS layering from unmatched left vertices. Returns the per-vertex
/// layers AND the layer of the nearest free right vertex; `None` = no
/// augmenting path exists (the matching is maximum). Exploration stops
/// at `free_layer` — deeper layers cannot start a SHORTEST augmenting
/// path and visiting them is what forfeits the √V bound.
fn hk_bfs(
    n: usize,
    adj: &[Vec<usize>],
    match_left: &[Option<usize>],
    match_right: &[Option<usize>],
) -> Option<(Vec<usize>, usize)> {
    const INF: usize = usize::MAX;
    let mut dist = vec![INF; n];
    let mut queue = std::collections::VecDeque::new();
    for u in 0..n {
        if match_left[u].is_none() {
            dist[u] = 0;
            queue.push_back(u);
        }
    }
    let mut free_layer = INF;
    while let Some(u) = queue.pop_front() {
        if dist[u] >= free_layer {
            continue;
        }
        for &v in &adj[u] {
            match match_right[v] {
                None => free_layer = free_layer.min(dist[u].saturating_add(1)),
                Some(next) => {
                    if dist[next] == INF {
                        dist[next] = dist[u].saturating_add(1);
                        queue.push_back(next);
                    }
                }
            }
        }
    }
    (free_layer != INF).then_some((dist, free_layer))
}

/// Layered augmenting DFS (the Hopcroft-Karp phase step). Recursion
/// depth ≤ augmenting-path length ≤ `nika-check`'s `ANALYSIS_TASK_CAP` frames —
/// its `read_dag` size gate is what makes the recursion safe everywhere
/// (including a 2 MiB worker stack).
fn hk_dfs(
    u: usize,
    adj: &[Vec<usize>],
    dist: &mut [usize],
    free_layer: usize,
    match_left: &mut [Option<usize>],
    match_right: &mut [Option<usize>],
) -> bool {
    // Indexed loop on purpose: the recursive call needs `dist`/matches
    // mutably while `adj[u]` would be held by a `for &v in` borrow.
    for i in 0..adj[u].len() {
        let v = adj[u][i];
        let advance = match match_right[v] {
            // Free right vertex: accept only at the shortest-path layer.
            None => dist[u].saturating_add(1) == free_layer,
            Some(next) => {
                dist[next] == dist[u].saturating_add(1)
                    && hk_dfs(next, adj, dist, free_layer, match_left, match_right)
            }
        };
        if advance {
            match_left[u] = Some(v);
            match_right[v] = Some(u);
            return true;
        }
    }
    dist[u] = usize::MAX;
    false
}

/// König construction: `Z` = vertices reachable from unmatched LEFT
/// vertices by alternating paths (left→right via non-matching edges ·
/// right→left via matching edges). The maximum antichain is
/// `{ v : v_left ∈ Z ∧ v_right ∉ Z }` — size n − |matching|, pairwise
/// incomparable by the alternating-path argument.
#[must_use]
pub fn koenig_witness(
    n: usize,
    adj: &[Vec<usize>],
    match_left: &[Option<usize>],
    match_right: &[Option<usize>],
) -> Vec<usize> {
    let mut z_left = vec![false; n];
    let mut z_right = vec![false; n];
    let mut queue = std::collections::VecDeque::new();
    for u in 0..n {
        if match_left[u].is_none() {
            z_left[u] = true;
            queue.push_back(u);
        }
    }
    while let Some(u) = queue.pop_front() {
        for &v in &adj[u] {
            if match_left[u] == Some(v) || z_right[v] {
                continue;
            }
            z_right[v] = true;
            if let Some(back) = match_right[v]
                && !z_left[back]
            {
                z_left[back] = true;
                queue.push_back(back);
            }
        }
    }
    (0..n).filter(|&i| z_left[i] && !z_right[i]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hk_matches_a_perfect_bipartite() {
        // u0→{v0,v1} · u1→{v0}: the augmenting path frees v0 for u1.
        let adj = vec![vec![0, 1], vec![0]];
        let (ml, _, size) = hopcroft_karp(2, &adj);
        assert_eq!(size, 2);
        assert_eq!(ml[1], Some(0));
        assert_eq!(ml[0], Some(1));
    }

    #[test]
    fn hk_staircase_needs_long_augmenting_paths() {
        // The staircase u_i → {v_i, v_{i+1}}-shape forces alternating
        // augmenting paths — the layered (free_layer-gated) phases must
        // still reach the maximum matching, not stall on greedy picks.
        let k = 40usize;
        let mut adj = vec![Vec::new(); k];
        for (u, row) in adj.iter_mut().enumerate() {
            row.push(u);
            if u + 1 < k {
                row.push(u + 1);
            }
        }
        let (_, _, size) = hopcroft_karp(k, &adj);
        assert_eq!(size, k); // perfect on this gadget
    }
}
