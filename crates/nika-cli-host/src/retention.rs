// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The trace-retention seam (ADR-100) — the policy (the three knobs ·
//! the pure plan · the fail-open collection) lives in the forensics
//! crate (`nika_dap::retention` · the 2026-07-09 W0 trace descent),
//! re-exported here so every `trace::retention::` consumer reads
//! unchanged (the `trace_verify` pattern). This file keeps the RENDER
//! half: the bytes vocabulary (the display fold's formatter), the
//! exactly-one stderr line a successful collection speaks (D2 — silent
//! deletion is forbidden), and the `nika run` hook.

use std::fmt::Write as _;
use std::path::Path;

pub use nika_dap::retention::{
    GcReport, Reason, RetentionConfig, collect, collect_resuming, newest_per_workflow,
};

/// How many removed trace names the line spells out before it counts the rest.
const NAMED: usize = 3;

/// The EXACTLY-ONE stderr line (D2):
/// `trace gc · removed 3 (2 aged · 1 over-budget) · kept 12 · 41MB ·
/// gone a.ndjson, b.ndjson, c.ndjson` — the counts come from the policy;
/// the bytes vocabulary is the display fold's. The traces removed are
/// named (#2285), the first three, then how many more: a caller that kept
/// a trace path learns which ones just went.
#[must_use]
pub fn gc_line(report: &GcReport) -> String {
    let removed = report.rotated + report.aged + report.over_budget;
    let mut groups = Vec::new();
    for (n, reason) in [
        (report.rotated, Reason::Rotated),
        (report.aged, Reason::Aged),
        (report.over_budget, Reason::OverBudget),
    ] {
        if n > 0 {
            groups.push(format!("{n} {}", reason.as_str()));
        }
    }
    let mut line = format!(
        "trace gc · removed {removed} ({}) · kept {} · {}",
        groups.join(" · "),
        report.kept,
        fmt_bytes(report.kept_bytes),
    );
    if !report.removed.is_empty() {
        let named = report.removed.iter().take(NAMED).map(String::as_str);
        line.push_str(" · gone ");
        line.push_str(&named.collect::<Vec<_>>().join(", "));
        let more = report.removed.len().saturating_sub(NAMED);
        if more > 0 {
            let _ = write!(line, " and {more} more");
        }
    }
    line
}

/// The `nika run` hook (D2): opportunistic collection before the run.
/// `--no-gc` skips it; `--dry-run` never collects (plan only · ZERO
/// effects); a missing dir is a no-op. `resumed` is the trace the run
/// resumes: the collection never removes it, nor the legs and the pause
/// behind it ([`collect_resuming`]). Returns the ONE line to print on
/// stderr when anything was removed.
#[must_use]
pub fn gc_at_run_start(
    dir: &Path,
    (no_gc, dry_run): (bool, bool),
    resumed: Option<&Path>,
) -> Option<String> {
    if no_gc || dry_run || !dir.is_dir() {
        return None;
    }
    let (cfg, _notes) = RetentionConfig::from_env();
    let now = std::time::SystemTime::now();
    let report = match resumed {
        Some(trace) => collect_resuming(dir, &cfg, now, trace),
        None => collect(dir, &cfg, now),
    };
    report.map(|report| gc_line(&report))
}

/// Bytes for the line + summaries (`41MB`) — the display fold's own
/// formatter, u64-widened at this one seam.
#[must_use]
pub fn fmt_bytes(bytes: u64) -> String {
    crate::display::shape::fmt_bytes(usize::try_from(bytes).unwrap_or(usize::MAX))
}
