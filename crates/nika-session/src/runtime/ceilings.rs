// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a run's recommended ceiling is read from in this project: the workflow's last succeeded
//! run, or what its check prices. The amounts offered and the launch's own law on them live in
//! [`nika_session_intelligence::ceilings`].

use std::path::Path;

pub(super) use nika_session_intelligence::ceilings::{
    Evidence, floor, offered, over_at_launch, recommended,
};

/// What the newest succeeded run of `workflow` cost, priced, as the terminal frame of its trace
/// under `root` states it. `None` when no such run was observed, or its total is unknown.
fn last_cost(root: &Path, workflow: &Path) -> Option<f64> {
    let source = std::fs::read_to_string(root.join(workflow)).ok()?;
    let mode = nika_schema::ParseMode::Strict;
    let parsed = nika_schema::parse(&source, nika_schema::FileId::new(0), mode).ok()?;
    let name = parsed.workflow?.value;
    let traces = root.join(".nika").join("traces");
    let runs = nika_trace::forecast::gather::gather(&traces, &name).samples;
    // A succeeded run that recorded no priced cost (no model call, or only unpriced ones) is
    // still a run observed: it cost nothing priced (live gauntlet, 2026-10-16: three personas read
    // « no run of this workflow observed yet » after several green runs).
    (runs.into_iter())
        .find(|run| run.state == nika_dap::store::TraceState::Succeeded)
        .map(|run| run.total_cost_usd.unwrap_or(0.0))
        .filter(|cost| cost.is_finite() && *cost >= 0.0)
}

/// What a run's ceiling is recommended from: the workflow's last run or its static floor,
/// whichever exists, and the larger when both do, so that the recommendation admits both; then
/// that floor, under which no amount is offered.
pub(super) fn evidence(root: &Path, workflow: &Path) -> (Option<Evidence>, Option<f64>) {
    let last = last_cost(root, workflow).map(Evidence::LastRun);
    let admitted = floor(root, workflow);
    let evidence = match (last, admitted.map(Evidence::Floor)) {
        (Some(last), Some(floor)) if floor.cost() > last.cost() => Some(floor),
        (last, floor) => last.or(floor),
    };
    (evidence, admitted)
}
