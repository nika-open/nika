// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Trace retention (ADR-100) — bounded by default · never silently ·
//! never a pending gate.
//!
//! The policy (D1 · engine-enforced defaults): per workflow keep the
//! last N finished-run traces (`10`) · a 30-day age cap · a 256MB
//! project size budget. Two ABSOLUTE exemptions no cap overrides: a
//! `paused` trace that still waits (an unanswered gate is an obligation,
//! not garbage) and the newest trace of each workflow (the standing
//! resume candidate).
//!
//! A pause is answered once another scanned trace of its workflow names
//! it as the run it continued and settled its gate, or paused again
//! ([`Continuations`] · #1968). It is then a child of that run, like a
//! trace the run cites: it stays while that run stays and goes with it,
//! for its reason, removed before it. A chain of pauses goes with its
//! last leg; while that leg is itself a pause that waits, the whole chain
//! stays. A pause whose continuation ended before the gate, is gone, or
//! cannot be read, waits again. A continuation that ended before the gate
//! passes the pause on to the run resumed from it. Once a run resumed
//! through it answered the pause, that leg carries the answer: it is a
//! child of the pause, kept while the pause stays, and goes with it,
//! removed after it and before the run that answered it
//! ([`remove_in_order`]). A leg of a pause that still waits carries
//! nothing: it is a failed (or stopped) run, and goes as one.
//!
//! A batch of successful runs never rotates or budgets the evidence of a
//! failure away, and a history of failures never rotates the evidence of
//! a success away (#2285):
//!
//! - the newest `failed` trace of each workflow is never rotated and
//!   never removed for the budget; only the age cap ends it;
//! - rotation keeps a workflow's N newest failed traces and, apart, its N
//!   newest other finished traces: neither group takes the other's place;
//! - the budget removes every other eligible trace, oldest first, before
//!   it removes a failed one, oldest first;
//! - a `running` journal whose writer died (its lease is free on this
//!   host) is a failed run; one whose writer holds its lease, or that this
//!   host cannot vouch for, is a live run's journal: the budget never
//!   removes it, and a held lease never ages out.
//!
//! A run keeps the child traces it started (spec 14 law 8), so a kept
//! parent never cites a missing child:
//!
//! - a trace another scanned trace cites (a task's `child` row, a skipped
//!   or recovered task's included, an item row's `child`, a cancelled
//!   row's included) is a child; following the citations up, cycle-safe,
//!   reaches its root, a trace nothing scanned cites;
//! - the caps and the exemptions above judge roots only: a child never
//!   counts in a workflow's window;
//! - a child goes only with its root, for the root's reason, and stays
//!   while its root stays, past the age cap too; a child several roots
//!   reach goes with the last of them, and a paused child that still
//!   waits never goes;
//! - the budget removes a whole run, the root with its children and
//!   their bytes, at the root's place in its order;
//! - a child whose parent is gone from disk is an ordinary trace;
//! - a run in flight cites its children only when its fan-out ends, while
//!   every `nika run` collects at its start: a root written after a journal
//!   in the same directory began, whose writer holds its lease, may be one
//!   of its children, so it is neither rotated nor removed for the budget
//!   while that run lives, for at most a day after its start. A journal this
//!   host cannot vouch for, or with no opening frame, holds nothing.
//!
//! A run resumed from a leg that passed a pause on answers through that
//! leg, so the leg and every trace back to the pause must outlive the run:
//!
//! - a journal whose writer holds its lease keeps the legs it was resumed
//!   through and the pause they pass on, under every cap, while it lives;
//! - the collection at the start of a resume ([`collect_resuming`]) runs
//!   before the run writes its journal: it never removes the trace the run
//!   resumes, nor the legs and the pause behind it.
//!
//! Collection is FAIL-OPEN end to end: a broken GC must never block a
//! run. But a SUCCESSFUL collection speaks exactly ONE stderr line —
//! silent deletion is forbidden (the anti-hidden-magic invariant); the
//! CLI renders that line from [`GcReport`]'s counts.
//!
//! Descended from `nika-cli`'s `verbs/trace/retention` (2026-07-09 ·
//! the W0 trace descent); the CLI keeps the line render and the
//! `nika run` hook, and re-exports this seam at the old path.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::liveness::Liveness;
use crate::store::{self, Continuations, TraceMeta, TraceState};

mod removal;
pub use removal::remove_in_order;

/// The `traces.keep` rung, file-side (D-2026-08-11-N5) — discovery
/// from `start`, mapped onto the SAME age-cap semantics the env var
/// carries. Fail-open by note, never by silence: a project file that
/// will not parse is SAID (the note lane `doctor` prints) and the
/// knob stays at its default — a broken GC never blocks a run.
fn project_keep(start: &Path, notes: &mut Vec<String>) -> Option<Duration> {
    match nika_vocab::project::discover(start) {
        Ok(Some((_path, project))) => project.traces.map(|t| t.keep),
        Ok(None) => None,
        Err(e) => {
            notes.push(format!("{e} — the retention knobs ignore the project file"));
            None
        }
    }
}

/// The three knobs (D4) — engine defaults per the ADR-100 contract,
/// overridable via `NIKA_TRACE_KEEP` · `NIKA_TRACE_MAX_AGE_DAYS` ·
/// `NIKA_TRACE_BUDGET_MB` (the same env family as every other engine
/// knob · `nika doctor` reports the active values). Below the env
/// rung sits the project's `nika.yaml` `traces.keep` (D-2026-08-11-N5)
/// — `max_age` is its one knob; each env var wins its own.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RetentionConfig {
    /// Keep the last N finished-run traces per workflow (default 10).
    pub keep_last: usize,
    /// A trace older than this exits even under N (default 30d).
    pub max_age: Duration,
    /// The project-total hard stop (default 256MB · decimal).
    pub budget_bytes: u64,
}

/// Default keep-last-N (D1).
const DEFAULT_KEEP: usize = 10;
/// Default age cap in days (D1).
const DEFAULT_AGE_DAYS: u64 = 30;
/// Default project budget in MB (D1 · decimal — the same unit the
/// CLI's bytes vocabulary renders).
const DEFAULT_BUDGET_MB: u64 = 256;

impl Default for RetentionConfig {
    fn default() -> Self {
        Self::new(
            DEFAULT_KEEP,
            Duration::from_secs(DEFAULT_AGE_DAYS * 86_400),
            DEFAULT_BUDGET_MB * 1_000_000,
        )
    }
}

impl RetentionConfig {
    /// Assemble a config (invariant #19: every `#[non_exhaustive]`
    /// struct constructs through `new`, never a literal).
    #[must_use]
    pub const fn new(keep_last: usize, max_age: Duration, budget_bytes: u64) -> Self {
        Self {
            keep_last,
            max_age,
            budget_bytes,
        }
    }

    /// Resolve the three knobs from their raw env values — PURE, so the
    /// policy is testable without touching the process environment. A
    /// value that will not parse falls back to its default AND yields a
    /// note (`doctor` prints it — a typo'd knob silently doing nothing
    /// would be hidden magic).
    #[must_use]
    pub fn resolve(
        keep: Option<&str>,
        age_days: Option<&str>,
        budget_mb: Option<&str>,
    ) -> (Self, Vec<String>) {
        let mut cfg = Self::default();
        let mut notes = Vec::new();
        let mut read = |name: &str, raw: Option<&str>, apply: &mut dyn FnMut(u64)| {
            let Some(raw) = raw else { return };
            match raw.trim().parse::<u64>() {
                Ok(n) => apply(n),
                Err(_) => notes.push(format!("{name}={raw} is not a number — using the default")),
            }
        };
        read("NIKA_TRACE_KEEP", keep, &mut |n| {
            cfg.keep_last = usize::try_from(n).unwrap_or(usize::MAX);
        });
        read("NIKA_TRACE_MAX_AGE_DAYS", age_days, &mut |n| {
            cfg.max_age = Duration::from_secs(n.saturating_mul(86_400));
        });
        read("NIKA_TRACE_BUDGET_MB", budget_mb, &mut |n| {
            cfg.budget_bytes = n.saturating_mul(1_000_000);
        });
        (cfg, notes)
    }

    /// The one-line active-values summary `nika doctor` reports (D4):
    /// `keep 10 per workflow, and 10 failed · max age 30d · budget 256MB`.
    /// Units render exactly as the knobs speak them (whole days · decimal
    /// MB), so the report round-trips what the operator set.
    #[must_use]
    pub fn summary(&self) -> String {
        format!(
            "keep {0} per workflow, and {0} failed · max age {1}d · budget {2}MB",
            self.keep_last,
            self.max_age.as_secs() / 86_400,
            self.budget_bytes / 1_000_000,
        )
    }

    /// The knob ladder, assembled (D-2026-08-11-N5): each env var wins
    /// its knob · an UNSET `max_age` falls to the project's `nika.yaml`
    /// `traces.keep` · last resort the built-in defaults. A project
    /// file that will not read or parse yields a NOTE, not a refusal —
    /// the fail-open law outranks it at THIS seam (a broken GC never
    /// blocks a run); the same error closes the budget/registry gates.
    ///
    /// `start` is the discovery root (the CWD in production · a
    /// tempdir under test) — the walk-up law lives in
    /// [`nika_vocab::project::discover`].
    #[must_use]
    pub fn layered_at(
        keep: Option<&str>,
        age_days: Option<&str>,
        budget_mb: Option<&str>,
        start: &Path,
    ) -> (Self, Vec<String>) {
        let (mut cfg, mut notes) = Self::resolve(keep, age_days, budget_mb);
        if age_days.is_none()
            && let Some(keep_for) = project_keep(start, &mut notes)
        {
            cfg.max_age = keep_for;
        }
        (cfg, notes)
    }

    /// Read the knobs from the environment (the `NIKA_TRACE_*` family),
    /// falling back to the project file's `traces.keep` for any knob
    /// the env leaves unset (D-2026-08-11-N5 — the ladder per key:
    /// env var · project file · built-in default).
    ///
    /// Config knobs are presentation/behavior state, not secrets — the
    /// same scoped `std::env` exemption `NIKA_REDUCED_MOTION` and
    /// `env_flag` carry (the workspace ban routes SECRET reads through
    /// the kernel vault seam, which has no business in a GC knob).
    #[allow(clippy::disallowed_methods)]
    #[must_use]
    pub fn from_env() -> (Self, Vec<String>) {
        let get = |name: &str| std::env::var(name).ok();
        let (keep, age, budget) = (
            get("NIKA_TRACE_KEEP"),
            get("NIKA_TRACE_MAX_AGE_DAYS"),
            get("NIKA_TRACE_BUDGET_MB"),
        );
        // The CWD is the discovery root (the git-style walk-up); a
        // current_dir failure degrades to the env leg alone.
        let start = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        Self::layered_at(keep.as_deref(), age.as_deref(), budget.as_deref(), &start)
    }
}

/// Why one trace is collected — each removal carries exactly ONE reason
/// (the D2 line groups them).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Reason {
    /// Beyond the keep-last-N observability window of its workflow.
    Rotated,
    /// Older than the age cap.
    Aged,
    /// Removed oldest-first to fit the project size budget.
    OverBudget,
}

impl Reason {
    /// The word the D2 line groups removals under.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rotated => "rotated",
            Self::Aged => "aged",
            Self::OverBudget => "over-budget",
        }
    }
}

/// The pure policy (D1): which traces to collect, and why.
///
/// The policy judges runs by their roots (see the module doc): a child
/// trace is marked only with its root, for the root's reason, and a pause
/// another scanned trace answered is a child of that trace. Exemptions
/// are ABSOLUTE — a `paused` trace that still waits and the newest root of
/// each workflow are never marked, regardless of any cap. The newest
/// `failed` root of each workflow is shielded from rotation and the
/// budget, and ages out like any other root. Rotation applies to finished
/// runs only (completed · failed · cancelled) and keeps the N newest failed
/// ones and the N newest others, each group in its own window.
/// A running root whose writer died counts as failed. One whose writer
/// holds its lease, or that this host cannot vouch for (no lease, another
/// host), is a live journal: the budget never removes it, and a held lease
/// never ages out, while a torn journal nobody vouches for still does. A
/// root written after a journal whose writer holds its lease began is
/// neither rotated nor budgeted while it lives, for at most a day after
/// that start (it may be a child the run has not cited yet). The budget
/// reaches a failed root only once nothing else is left to remove. A run
/// whose writer holds its lease keeps the legs it was resumed through and
/// the pause they pass on (see the module doc).
#[must_use]
pub fn plan(traces: &[TraceMeta], cfg: &RetentionConfig, now: SystemTime) -> Vec<(usize, Reason)> {
    plan_resuming(traces, cfg, now, None)
}

/// [`plan`], at the start of a run that resumes the trace at `resumed`:
/// that trace, and the legs and the pause behind it, are never marked.
fn plan_resuming(
    traces: &[TraceMeta],
    cfg: &RetentionConfig,
    now: SystemTime,
    resumed: Option<usize>,
) -> Vec<(usize, Reason)> {
    let answers = Continuations::of(traces);
    let runs = Runs::of(traces, &answers);
    let stays: BTreeSet<usize> = (0..traces.len())
        .filter(|&i| answers.awaits_answer(i))
        .chain(standing(traces, &answers, resumed))
        .collect();
    let root = |i: usize| runs.is_root(i);
    let newest = newest_where(traces, root);
    let exempt = |i: usize| stays.contains(&i) || newest.contains(&i);
    let last_failure = newest_where(traces, |i| root(i) && failed(&traces[i]));
    let shielded = |i: usize| exempt(i) || last_failure.contains(&i);
    let held = |i: usize| matches!(traces[i].liveness, Some(Liveness::Alive { .. }));
    let live_since = live_shield(traces, now);
    let in_flight = |i: usize| live_since.is_some_and(|since| traces[i].modified > since);
    let mut marked: BTreeMap<usize, Reason> = BTreeMap::new();

    // Rotation — keep the N newest failed runs per workflow, and apart the
    // N newest other finished runs.
    for indices in finished_by_workflow(traces, root).values() {
        for &i in indices.iter().skip(cfg.keep_last) {
            if !shielded(i) && !in_flight(i) {
                marked.insert(i, Reason::Rotated);
            }
        }
    }

    // Age cap — stale runs exit even under N.
    for (i, trace) in traces.iter().enumerate() {
        if !root(i) || exempt(i) || held(i) || marked.contains_key(&i) {
            continue;
        }
        let age = now.duration_since(trace.modified).unwrap_or_default();
        if age > cfg.max_age {
            marked.insert(i, Reason::Aged);
        }
    }

    // Budget — remove whole runs oldest-first until the project total
    // fits, every other run before a failed one. Exempt runs count toward
    // usage but are never collected (the budget may stay unmet by design
    // — fixture: the newest survives even alone over budget).
    let mut gone: BTreeSet<usize> = (0..traces.len())
        .filter(|&i| runs.goes(i, &stays, &marked).is_some())
        .collect();
    let mut total: u64 = traces
        .iter()
        .enumerate()
        .filter(|(i, _)| !gone.contains(i))
        .map(|(_, t)| t.bytes)
        .sum();
    if total > cfg.budget_bytes {
        for i in budget_order(traces, root) {
            if total <= cfg.budget_bytes {
                break;
            }
            if shielded(i) || live(&traces[i]) || in_flight(i) || marked.contains_key(&i) {
                continue;
            }
            marked.insert(i, Reason::OverBudget);
            for j in std::iter::once(i).chain(runs.descendants[i].iter().copied()) {
                if runs.goes(j, &stays, &marked).is_some() && gone.insert(j) {
                    total = total.saturating_sub(traces[j].bytes);
                }
            }
        }
    }

    (0..traces.len())
        .filter_map(|i| runs.goes(i, &stays, &marked).map(|reason| (i, reason)))
        .collect()
}

/// The runs a scan holds: each root with the child traces its citations
/// reach, at any depth. A run cites the child traces it started, and the
/// pause it answered (#1968); a pause cites the legs that passed it on. A
/// trace no scanned trace cites is a root, and so is a cited one no root
/// reaches (a cycle).
struct Runs {
    /// The roots whose citations reach each trace, in index order: empty
    /// for a root.
    roots_of: Vec<Vec<usize>>,
    /// The traces each root's citations reach: empty for a child.
    descendants: Vec<Vec<usize>>,
}

impl Runs {
    fn of(traces: &[TraceMeta], answers: &Continuations) -> Self {
        let mut by_name: BTreeMap<&str, usize> = BTreeMap::new();
        for (i, trace) in traces.iter().enumerate() {
            by_name.entry(trace.name.as_str()).or_insert(i);
        }
        // A cited child that is absent from disk is simply absent.
        let mut cites: Vec<Vec<usize>> = traces
            .iter()
            .enumerate()
            .map(|(i, trace)| {
                trace
                    .children
                    .iter()
                    .filter_map(|name| by_name.get(name.as_str()).copied())
                    .filter(|&child| child != i)
                    .collect()
            })
            .collect();
        // The pause a run answered is its child too: it goes with that run.
        // A leg that carries that answer is the pause's child: it stays
        // while the pause stays, and goes with the run that answered it.
        for pause in 0..traces.len() {
            for &leg in answers.by(pause) {
                cites[leg].push(pause);
            }
        }
        for leg in 0..traces.len() {
            if let Some(pause) = answers.carries(leg) {
                cites[pause].push(leg);
            }
        }
        let mut is_child = vec![false; traces.len()];
        for &child in cites.iter().flatten() {
            is_child[child] = true;
        }
        let mut runs = Self {
            roots_of: vec![Vec::new(); traces.len()],
            descendants: vec![Vec::new(); traces.len()],
        };
        for root in (0..traces.len()).filter(|&i| !is_child[i]) {
            let mut seen = BTreeSet::from([root]);
            let mut stack = cites[root].clone();
            while let Some(i) = stack.pop() {
                if seen.insert(i) {
                    runs.roots_of[i].push(root);
                    runs.descendants[root].push(i);
                    stack.extend(&cites[i]);
                }
            }
        }
        runs
    }

    fn is_root(&self, i: usize) -> bool {
        self.roots_of[i].is_empty()
    }

    /// Why trace `i` goes once the roots in `marked` go: a root by its own
    /// mark, a child once every root that reaches it is marked, for the
    /// first one's reason. A trace that `stays` (a pause that still waits, a
    /// trace a run stands on) never goes.
    fn goes(
        &self,
        i: usize,
        stays: &BTreeSet<usize>,
        marked: &BTreeMap<usize, Reason>,
    ) -> Option<Reason> {
        if stays.contains(&i) {
            return None;
        }
        if self.is_root(i) {
            return marked.get(&i).copied();
        }
        let reasons: Option<Vec<Reason>> = self.roots_of[i]
            .iter()
            .map(|root| marked.get(root).copied())
            .collect();
        reasons?.first().copied()
    }
}

/// The traces a run stands on: the legs each journal whose writer holds
/// its lease was resumed through and the pause they pass on, and the trace
/// `resumed`, the one the run about to start resumes, with the legs and
/// the pause behind it.
fn standing(
    traces: &[TraceMeta],
    answers: &Continuations,
    resumed: Option<usize>,
) -> BTreeSet<usize> {
    let live =
        (0..traces.len()).filter(|&i| matches!(traces[i].liveness, Some(Liveness::Alive { .. })));
    let mut stands: BTreeSet<usize> = resumed.into_iter().collect();
    for leg in live.chain(resumed) {
        stands.extend(answers.back_to_pause(leg));
    }
    stands
}

/// The newest trace of each workflow (ANY state) — the standing resume
/// candidate. Tie-break by name so the pick is deterministic. Shared
/// with `trace ls` (the ★ marker paints exactly this set). The policy's
/// own exemption picks among roots only: a newest child trace goes with
/// the run that cites it (NIK-385).
#[must_use]
pub fn newest_per_workflow(traces: &[TraceMeta]) -> BTreeSet<usize> {
    newest_where(traces, |_| true)
}

/// The newest trace of each workflow among the indices `keep` admits, by
/// the same deterministic pick as [`newest_per_workflow`].
fn newest_where(traces: &[TraceMeta], keep: impl Fn(usize) -> bool) -> BTreeSet<usize> {
    let mut newest: BTreeMap<&str, usize> = BTreeMap::new();
    for (i, trace) in traces.iter().enumerate().filter(|&(i, _)| keep(i)) {
        let slot = newest.entry(trace.workflow.as_str()).or_insert(i);
        let held = &traces[*slot];
        if (trace.modified, &trace.name) > (held.modified, &held.name) {
            *slot = i;
        }
    }
    newest.into_values().collect()
}

/// How long a live run shields what was written after it began: a writer that holds its lease
/// for longer no longer holds back the collection of what it wrote (NIK-385).
const LIVE_SHIELD: Duration = Duration::from_secs(24 * 3_600);

/// How far before a live run's opening frame its shield starts: a file time a clock step back
/// put just before that frame still marks a child the run wrote.
const CLOCK_MARGIN: Duration = Duration::from_secs(60);

/// When the shield of the runs in flight starts: [`CLOCK_MARGIN`] before the earliest start of
/// a run whose writer holds its lease, begun less than [`LIVE_SHIELD`] ago (a start after `now`,
/// a clock stepped back, is a run that just began). A live run cites the children it ran only
/// once its fan-out ends, so every root written since may be one of them (NIK-385). A journal
/// this host cannot vouch for (no lease, an older engine, another host, a system without leases)
/// shields nothing.
fn live_shield(traces: &[TraceMeta], now: SystemTime) -> Option<SystemTime> {
    (traces.iter())
        .filter(|t| t.state == TraceState::Running)
        .filter(|t| matches!(t.liveness, Some(Liveness::Alive { .. })))
        .filter_map(|t| t.started)
        .filter(|&started| {
            now.duration_since(started)
                .map_or(true, |age| age < LIVE_SHIELD)
        })
        .min()
        .map(|started| started.checked_sub(CLOCK_MARGIN).unwrap_or(started))
}

/// Whether a trace is a failure, the one state the policy keeps first: a
/// failed run, or a running journal whose writer died.
fn failed(trace: &TraceMeta) -> bool {
    trace.state == TraceState::Failed
        || (trace.state == TraceState::Running
            && matches!(trace.liveness, Some(Liveness::Dead { .. })))
}

/// Whether a trace is a live run's journal: running, its writer holding
/// its lease or one this host cannot see (no lease, another host). The
/// budget never removes it.
fn live(trace: &TraceMeta) -> bool {
    trace.state == TraceState::Running && !failed(trace)
}

/// Finished traces per workflow among the indices `keep` admits, failed
/// ones first, newest first within each group (the rotation windows).
fn finished_by_workflow(
    traces: &[TraceMeta],
    keep: impl Fn(usize) -> bool,
) -> BTreeMap<(&str, bool), Vec<usize>> {
    let mut by_wf: BTreeMap<(&str, bool), Vec<usize>> = BTreeMap::new();
    for (i, trace) in traces.iter().enumerate() {
        if keep(i) && trace.state.is_finished() {
            (by_wf.entry((trace.workflow.as_str(), failed(trace))))
                .or_default()
                .push(i);
        }
    }
    for indices in by_wf.values_mut() {
        indices.sort_by(|&a, &b| {
            let (a, b) = (&traces[a], &traces[b]);
            (b.modified, &b.name).cmp(&(a.modified, &a.name))
        });
    }
    by_wf
}

/// Every index `keep` admits, oldest first, every other trace before a
/// failed one (the budget's removal order).
fn budget_order(traces: &[TraceMeta], keep: impl Fn(usize) -> bool) -> Vec<usize> {
    let mut order: Vec<usize> = (0..traces.len()).filter(|&i| keep(i)).collect();
    order.sort_by(|&a, &b| {
        let (a, b) = (&traces[a], &traces[b]);
        (failed(a), a.modified, &a.name).cmp(&(failed(b), b.modified, &b.name))
    });
    order
}

/// One collection's outcome — the D2 line's inputs (the CLI renders
/// the exactly-one stderr line from these counts; the policy never
/// speaks a display vocabulary itself).
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct GcReport {
    /// Removed beyond the keep-last-N window.
    pub rotated: usize,
    /// Removed past the age cap.
    pub aged: usize,
    /// Removed oldest-first to fit the budget.
    pub over_budget: usize,
    /// Traces left standing after the pass.
    pub kept: usize,
    /// Bytes left standing after the pass.
    pub kept_bytes: u64,
    /// The names of the traces removed, in scan order: a caller that kept
    /// a trace path learns which ones just went.
    pub removed: Vec<String>,
}

impl GcReport {
    /// Assemble a report (invariant #19).
    #[must_use]
    pub const fn new(
        rotated: usize,
        aged: usize,
        over_budget: usize,
        kept: usize,
        kept_bytes: u64,
    ) -> Self {
        Self {
            rotated,
            aged,
            over_budget,
            kept,
            kept_bytes,
            removed: Vec::new(),
        }
    }

    /// The names of the traces removed.
    #[must_use]
    pub fn with_removed(mut self, removed: Vec<String>) -> Self {
        self.removed = removed;
        self
    }
}

/// Scan → plan → remove (D1+D2). `None` when nothing was removed (a
/// quiet dir stays quiet); `Some(report)` when the collection removed
/// at least one trace — the caller MUST speak its line.
///
/// Fail-open per file: a removal that errors (a vanished file · a
/// permission wall) leaves that trace counted as kept, with the children
/// it cites, and continues — never an error, never a veto on the run. The
/// order is [`remove_in_order`]'s: an answered pause goes before the legs
/// that passed it on, and they before the run that answered it; a removal
/// that errors keeps every later member of that chain.
#[must_use = "a successful collection MUST speak its line (D2) — dropping the report is silent deletion"]
pub fn collect(dir: &Path, cfg: &RetentionConfig, now: SystemTime) -> Option<GcReport> {
    collect_by(dir, cfg, now, None, &mut remove_journal)
}

/// [`collect`] at the start of a run that resumes the trace at `resumed`.
/// The collection runs before that run writes its journal, so no scanned
/// trace names the resumed one yet: this pass never removes it, nor the
/// legs it was resumed through and the pause they pass on, which the run
/// answers through. A `resumed` outside `dir` keeps nothing more.
#[must_use = "a successful collection MUST speak its line (D2) — dropping the report is silent deletion"]
pub fn collect_resuming(
    dir: &Path,
    cfg: &RetentionConfig,
    now: SystemTime,
    resumed: &Path,
) -> Option<GcReport> {
    collect_by(dir, cfg, now, Some(resumed), &mut remove_journal)
}

/// Remove one journal and what rides beside it; true when it is gone.
fn remove_journal(path: &Path) -> bool {
    let gone = std::fs::remove_file(path).is_ok();
    if gone {
        crate::liveness::remove_lease(path);
        crate::spill::remove_values(path);
    }
    gone
}

/// [`collect`], removing each journal through `remove` (true when it is
/// gone): the order and the holds are [`remove_in_order`]'s, the removal is
/// the caller's. `resumed` is the trace the run about to start resumes.
fn collect_by(
    dir: &Path,
    cfg: &RetentionConfig,
    now: SystemTime,
    resumed: Option<&Path>,
    remove: &mut dyn FnMut(&Path) -> bool,
) -> Option<GcReport> {
    let (traces, whole) = store::scan_whole(dir);
    let resumed = resumed.and_then(|path| position_of(&traces, path));
    let planned: BTreeMap<usize, Reason> = plan_resuming(&traces, cfg, now, resumed)
        .into_iter()
        .collect();
    let chosen: BTreeSet<usize> = planned.keys().copied().collect();
    let removed = remove_in_order(&traces, &chosen, remove);
    // A sidecar is swept only when every journal was read: an unread one may name it.
    if whole {
        sweep_sidecars(dir, &traces, &removed, now);
    }
    if removed.is_empty() {
        return None;
    }
    let count = |r: Reason| {
        (removed.iter())
            .filter(|i| planned.get(i) == Some(&r))
            .count()
    };
    let kept_bytes = traces
        .iter()
        .enumerate()
        .filter(|(i, _)| !removed.contains(i))
        .map(|(_, t)| t.bytes)
        .sum();
    Some(
        GcReport::new(
            count(Reason::Rotated),
            count(Reason::Aged),
            count(Reason::OverBudget),
            traces.len() - removed.len(),
            kept_bytes,
        )
        .with_removed(removed.iter().map(|&i| traces[i].name.clone()).collect()),
    )
}

/// Remove the inventory sidecars no remaining journal names, an hour old at least (a leg
/// writes its sidecar before its journal's first frame).
fn sweep_sidecars(dir: &Path, traces: &[TraceMeta], removed: &BTreeSet<usize>, now: SystemTime) {
    let named: BTreeSet<String> = (traces.iter().enumerate())
        .filter(|(i, _)| !removed.contains(i))
        .filter_map(|(_, trace)| trace.standing_inventory.clone())
        .collect();
    let before = now
        .checked_sub(std::time::Duration::from_secs(3_600))
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let _ = crate::consent::sidecar::sweep(dir, &named, before);
}

/// The scanned trace at `path`, named as the run names it (relative or
/// absolute, through links).
fn position_of(traces: &[TraceMeta], path: &Path) -> Option<usize> {
    let wanted = std::fs::canonicalize(path).ok();
    traces.iter().position(|trace| {
        trace.path == path
            || (wanted.is_some() && std::fs::canonicalize(&trace.path).ok() == wanted)
    })
}

/// The durable approval claim store (#1466) — `$HOME/.nika/approval-claims`,
/// the path `nika_runtime::approval::PausedApproval::with_durable_claim_root`
/// creates (the owner of the layout; this reader mirrors it, never a
/// second store).
const CLAIMS_DIR: [&str; 2] = [".nika", "approval-claims"];
/// One decided gate = one `.nika-approval-<digest>.claimed` file, written
/// once (the replay guard) and, until this pruner, never removed. The answer
/// to an agent's ask is claimed under another name (`.nika-ask-…`): it has
/// no time limit, so its claim stays as long as a trace may be resumed, and
/// this pruner never matches it.
const CLAIM_PREFIX: &str = ".nika-approval-";
const CLAIM_SUFFIX: &str = ".claimed";

/// Prune the approval claims that outlived every trace (#1466): a claim
/// whose ticket expired more than the retention window ago can never be
/// replayed (the ticket re-mints past its TTL), so it is garbage; a
/// younger claim is a live replay guard and stays. The claim file carries
/// only the digest, so its mtime — the decision instant, inside the
/// ticket's TTL of the mint — bounds the ticket: a claim older than
/// `max_age + TTL` is past `minted_at + ttl` by the whole window.
///
/// Fail-open per file (the same law as [`collect`]): a missing store, an
/// unreadable entry or a removal that errors is skipped, never a veto on
/// the run. `None` when nothing was removed; `Some(n)` when the pass
/// removed `n` claims — the caller MUST speak its line (D2).
#[must_use = "a successful pruning MUST speak its line (D2) — dropping the count is silent deletion"]
pub fn prune_claims(home: &Path, cfg: &RetentionConfig, now: SystemTime) -> Option<usize> {
    let dir = CLAIMS_DIR.iter().fold(home.to_path_buf(), |p, c| p.join(c));
    let entries = std::fs::read_dir(dir).ok()?;
    let ttl = Duration::from_secs(u64::from(nika_runtime::approval::APPROVAL_TTL_SECONDS));
    let horizon = cfg.max_age.saturating_add(ttl);
    let removed = entries
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|n| n.starts_with(CLAIM_PREFIX) && n.ends_with(CLAIM_SUFFIX))
        })
        .filter(|entry| {
            entry.metadata().ok().is_some_and(|meta| {
                meta.is_file()
                    && meta.modified().is_ok_and(|modified| {
                        now.duration_since(modified).unwrap_or_default() > horizon
                    })
            })
        })
        .filter(|entry| std::fs::remove_file(entry.path()).is_ok())
        .count();
    (removed > 0).then_some(removed)
}

#[cfg(test)]
mod tests {
    mod answered;
    mod runs;

    use super::*;
    use crate::store::tests::{ndjson, run_events, stage_trace, temp_store};
    use nika_event::EventKind;
    use std::path::PathBuf;

    /// #1466 · the claim pruner: a claim past the window (plus the ticket
    /// TTL) is removed, a younger one stays, a stranger file in the store
    /// is never touched, a missing store is silence, and a second pass
    /// finds nothing (idempotent).
    #[test]
    fn expired_claims_prune_and_live_ones_survive() {
        let home = temp_store("claims-home");
        let store = home.join(".nika").join("approval-claims");
        std::fs::create_dir_all(&store).expect("store dir");
        let claim = |digest: &str| format!("{CLAIM_PREFIX}{digest}{CLAIM_SUFFIX}");
        let cfg = RetentionConfig::default();
        // Past the window + TTL → garbage.
        stage_trace(
            &store,
            &claim("aaaa"),
            "aaaa\n",
            Duration::from_secs(31 * DAY),
        );
        // Inside the window → a live replay guard.
        stage_trace(
            &store,
            &claim("bbbb"),
            "bbbb\n",
            Duration::from_secs(29 * DAY),
        );
        // Exactly at the window: the TTL margin keeps it (never a claim
        // the window could still cover).
        stage_trace(
            &store,
            &claim("cccc"),
            "cccc\n",
            Duration::from_secs(30 * DAY),
        );
        // A stranger file, however old, is not a claim.
        stage_trace(
            &store,
            "notes.txt",
            "keep\n",
            Duration::from_secs(400 * DAY),
        );

        assert_eq!(
            prune_claims(&home, &cfg, SystemTime::now()),
            Some(1),
            "exactly the expired claim is removed"
        );
        assert!(!store.join(claim("aaaa")).exists(), "expired → pruned");
        assert!(store.join(claim("bbbb")).exists(), "young → kept");
        assert!(store.join(claim("cccc")).exists(), "at the window → kept");
        assert!(store.join("notes.txt").exists(), "a stranger is untouched");
        assert_eq!(
            prune_claims(&home, &cfg, SystemTime::now()),
            None,
            "a quiet store stays quiet"
        );
        let nowhere = home.join("nobody");
        assert_eq!(
            prune_claims(&nowhere, &cfg, SystemTime::now()),
            None,
            "a missing store is silence, never an error"
        );
        let _ = std::fs::remove_dir_all(home);
    }

    /// A synthetic trace fact for the PURE policy tests (no fs).
    fn meta(name: &str, workflow: &str, state: TraceState, bytes: u64, age_s: u64) -> TraceMeta {
        TraceMeta::new(
            PathBuf::from(name),
            name.to_owned(),
            workflow.to_owned(),
            state,
            (state == TraceState::Paused).then(|| "gate".to_owned()),
            bytes,
            now() - Duration::from_secs(age_s),
        )
    }

    fn now() -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_780_000_000)
    }

    const DAY: u64 = 86_400;

    /// ADR-100 conformance fixture 1 · **paused-survives**: a paused
    /// trace older than EVERY cap survives the plan — an unanswered
    /// gate is an obligation, not garbage.
    #[test]
    fn fixture_paused_survives_every_cap() {
        let cfg = RetentionConfig::new(0, Duration::from_secs(DAY), 1);
        let traces = vec![
            meta(
                "paused.ndjson",
                "gatey",
                TraceState::Paused,
                5_000,
                90 * DAY,
            ),
            // A finished sibling proves collection DOES happen around it.
            meta(
                "done.ndjson",
                "gatey",
                TraceState::Succeeded,
                5_000,
                80 * DAY,
            ),
            meta(
                "newer.ndjson",
                "gatey",
                TraceState::Succeeded,
                5_000,
                70 * DAY,
            ),
        ];
        let marked = plan(&traces, &cfg, now());
        assert!(
            marked.iter().all(|&(i, _)| i != 0),
            "the paused trace is never marked: {marked:?}"
        );
        // `newer` (index 2) is the workflow's newest → also exempt; the
        // older finished sibling collects (keep 0 · aged · over budget).
        assert!(marked.iter().any(|&(i, _)| i == 1), "{marked:?}");
        assert!(marked.iter().all(|&(i, _)| i != 2), "{marked:?}");
    }

    /// ADR-100 conformance fixture 2 · **resume-candidate-survives**:
    /// the newest trace of a workflow survives even when it is ALONE
    /// over the whole project budget.
    #[test]
    fn fixture_resume_candidate_survives_alone_over_budget() {
        let cfg = RetentionConfig::new(0, Duration::from_secs(DAY), 100);
        let traces = vec![meta(
            "only.ndjson",
            "veille",
            TraceState::Succeeded,
            999_999,
            60 * DAY,
        )];
        assert!(
            plan(&traces, &cfg, now()).is_empty(),
            "the standing resume candidate survives every cap"
        );
    }

    /// ADR-100 conformance fixture 3 · **visible-collection**: an
    /// over-N history collects OLDEST-FIRST and the report carries the
    /// counts the D2 line speaks.
    #[test]
    fn fixture_visible_collection_rotates_oldest_first() {
        let dir = temp_store("rotate");
        let body = ndjson(&run_events("veille", Some(EventKind::WorkflowCompleted)));
        for i in 0..12u64 {
            // i=0 is the newest · i=11 the oldest.
            stage_trace(
                &dir,
                &format!("run-{i:02}.ndjson"),
                &body,
                Duration::from_secs(i * 3_600),
            );
        }
        let report = collect(&dir, &RetentionConfig::default(), SystemTime::now())
            .expect("an over-N history collects");
        assert_eq!(
            report,
            GcReport::new(2, 0, 0, 10, 10 * body.len() as u64)
                .with_removed(vec!["run-10.ndjson".to_owned(), "run-11.ndjson".to_owned()]),
            "two rotated · ten kept · the kept bytes are real · the removed named"
        );
        // Oldest-first: run-11 + run-10 collected · the other ten stay.
        assert!(!dir.join("run-11.ndjson").exists(), "oldest collected");
        assert!(
            !dir.join("run-10.ndjson").exists(),
            "second-oldest collected"
        );
        for i in 0..10u64 {
            assert!(dir.join(format!("run-{i:02}.ndjson")).exists(), "run-{i}");
        }
        // Idempotent: a second pass finds nothing → silence (None).
        assert!(
            collect(&dir, &RetentionConfig::default(), SystemTime::now()).is_none(),
            "a quiet dir stays quiet"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// NIK-131 · the values a journal keeps beside it are its bytes in the
    /// scan, and a collected journal takes them with it; a kept one keeps them.
    #[test]
    fn a_collected_trace_takes_its_kept_values_with_it() {
        let dir = temp_store("kept-values");
        let body = ndjson(&run_events("veille", Some(EventKind::WorkflowCompleted)));
        let mut journals = Vec::new();
        for i in 0..11u64 {
            let name = format!("run-{i:02}.ndjson");
            journals.push(stage_trace(
                &dir,
                &name,
                &body,
                Duration::from_secs(i * 3_600),
            ));
        }
        let (newest, oldest) = (&journals[0], &journals[10]);
        for journal in [newest, oldest] {
            let values = crate::spill::values_dir(journal);
            std::fs::create_dir_all(&values).expect("values dir");
            std::fs::write(values.join("a".repeat(64)), "x".repeat(4096)).expect("value");
        }
        let scanned = crate::store::scan(&dir);
        let bytes = |path: &Path| scanned.iter().find(|t| t.path == path).map(|t| t.bytes);
        assert_eq!(
            bytes(oldest),
            Some(body.len() as u64 + 4096),
            "its values count"
        );
        let report = collect(&dir, &RetentionConfig::default(), SystemTime::now())
            .expect("the over-N history collects");
        assert_eq!(report.rotated, 1);
        assert!(!oldest.exists(), "the oldest journal is collected");
        assert!(
            !crate::spill::values_dir(oldest).exists(),
            "with its values"
        );
        assert!(
            crate::spill::values_dir(newest)
                .join("a".repeat(64))
                .exists()
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The age cap fires under N; each removal carries ONE reason.
    #[test]
    fn age_cap_fires_under_n() {
        let cfg = RetentionConfig::default();
        let traces = vec![
            meta("new.ndjson", "w", TraceState::Succeeded, 100, 3_600),
            meta("stale.ndjson", "w", TraceState::Failed, 100, 45 * DAY),
        ];
        let marked = plan(&traces, &cfg, now());
        assert_eq!(marked, vec![(1, Reason::Aged)], "aged even under keep-10");
    }

    /// The budget removes OLDEST-first across workflows and stops as
    /// soon as the total fits.
    #[test]
    fn budget_removes_oldest_first_until_it_fits() {
        let cfg = RetentionConfig::new(10, Duration::from_secs(365 * DAY), 250);
        let traces = vec![
            meta("a-new.ndjson", "a", TraceState::Succeeded, 100, DAY),
            meta("b-new.ndjson", "b", TraceState::Succeeded, 100, 2 * DAY),
            meta("a-old.ndjson", "a", TraceState::Succeeded, 100, 9 * DAY),
            meta("b-old.ndjson", "b", TraceState::Succeeded, 100, 8 * DAY),
        ];
        let marked = plan(&traces, &cfg, now());
        // 400 total → remove oldest eligible (a-old · 9d) → 300 → then
        // b-old (8d) → 200 ≤ 250 → stop. The two newest stay.
        assert_eq!(
            marked,
            vec![(2, Reason::OverBudget), (3, Reason::OverBudget)]
        );
    }

    /// Ten successful runs after a failure keep the failure: on disk,
    /// through the real scan, the eleventh-newest journal is the failed
    /// one and it stays in its own window, and the ten successes keep
    /// theirs: only the eleventh success rotates (#2285).
    #[test]
    fn ten_successes_after_a_failure_keep_the_failure() {
        let dir = temp_store("failure-kept");
        let ok = ndjson(&run_events("veille", Some(EventKind::WorkflowCompleted)));
        let failed = ndjson(&run_events("veille", Some(EventKind::WorkflowFailed)));
        // The oldest success, then the failure, then ten successes.
        stage_trace(&dir, "run-11.ndjson", &ok, Duration::from_secs(11 * 3_600));
        stage_trace(
            &dir,
            "run-10.ndjson",
            &failed,
            Duration::from_secs(10 * 3_600),
        );
        for i in 0..10u64 {
            let name = format!("run-{i:02}.ndjson");
            stage_trace(&dir, &name, &ok, Duration::from_secs(i * 3_600));
        }
        let report = collect(&dir, &RetentionConfig::default(), SystemTime::now())
            .expect("an over-N history collects");
        let kept = 10 * ok.len() as u64 + failed.len() as u64;
        assert_eq!(
            report,
            GcReport::new(1, 0, 0, 11, kept).with_removed(vec!["run-11.ndjson".to_owned()]),
            "the failure and the ten newest successes are kept, each in its window"
        );
        assert!(dir.join("run-10.ndjson").exists(), "the failure survives");
        assert!(
            !dir.join("run-11.ndjson").exists(),
            "the oldest success rotates"
        );
        for i in 0..10u64 {
            assert!(dir.join(format!("run-{i:02}.ndjson")).exists(), "run-{i}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Rotation keeps the newest failed traces and, apart, the newest other
    /// ones, and the newest failure survives a window that holds no room.
    #[test]
    fn rotation_keeps_failures_and_successes_apart_and_the_newest_failure_always() {
        let fail = TraceState::Failed;
        let ok = TraceState::Succeeded;
        let traces = vec![
            meta("ok-new.ndjson", "w", ok, 10, 3_600),
            meta("fail-new.ndjson", "w", fail, 10, 2 * 3_600),
            meta("ok-mid.ndjson", "w", ok, 10, 3 * 3_600),
            meta("fail-old.ndjson", "w", fail, 10, 4 * 3_600),
            meta("ok-old.ndjson", "w", ok, 10, 5 * 3_600),
        ];
        let keep = |keep_last| RetentionConfig {
            keep_last,
            ..RetentionConfig::default()
        };
        assert_eq!(
            plan(&traces, &keep(2), now()),
            vec![(4, Reason::Rotated)],
            "two failures in theirs, the two newest successes in theirs"
        );
        assert_eq!(
            plan(&traces, &keep(1), now()),
            vec![
                (2, Reason::Rotated),
                (3, Reason::Rotated),
                (4, Reason::Rotated)
            ],
            "the newest failure and the newest success, one window each"
        );
        assert_eq!(
            plan(&traces, &keep(0), now()),
            vec![
                (2, Reason::Rotated),
                (3, Reason::Rotated),
                (4, Reason::Rotated)
            ],
            "the newest trace and the newest failure survive keep-0"
        );
    }

    /// #2285 · a history of failures never rotates the passes: ten failed
    /// runs, then four passes, and every pass keeps its trace; the passes
    /// never rotate the failures either.
    #[test]
    fn a_history_of_failures_never_rotates_the_passes() {
        let mut traces: Vec<TraceMeta> = (0..10u64)
            .map(|i| {
                let name = format!("fail-{i}.ndjson");
                meta(&name, "w", TraceState::Failed, 10, (20 + i) * 3_600)
            })
            .collect();
        traces.extend((0..4u64).map(|i| {
            let name = format!("pass-{i}.ndjson");
            meta(&name, "w", TraceState::Succeeded, 10, (i + 1) * 3_600)
        }));
        assert_eq!(plan(&traces, &RetentionConfig::default(), now()), vec![]);
        traces.extend((4..12u64).map(|i| {
            let name = format!("pass-{i}.ndjson");
            meta(&name, "w", TraceState::Succeeded, 10, (i + 1) * 3_600)
        }));
        assert_eq!(
            plan(&traces, &RetentionConfig::default(), now()),
            vec![(20, Reason::Rotated), (21, Reason::Rotated)],
            "twelve passes: the two oldest rotate, and no failure does"
        );
    }

    /// A budget that forces a deletion removes the successes first, even
    /// a younger one, and reaches a failed trace only after them; the
    /// newest failure is never removed for the budget.
    #[test]
    fn the_budget_removes_successes_before_failures() {
        let cfg = RetentionConfig::new(10, Duration::from_secs(365 * DAY), 250);
        let fail = TraceState::Failed;
        let ok = TraceState::Succeeded;
        let traces = vec![
            meta("ok-new.ndjson", "w", ok, 100, DAY),
            meta("fail-new.ndjson", "w", fail, 100, 2 * DAY),
            meta("ok-mid.ndjson", "w", ok, 100, 3 * DAY),
            meta("fail-old.ndjson", "w", fail, 100, 9 * DAY),
        ];
        // 400 total → the success at 3d goes before the failure at 9d →
        // 300 → the older failure → 200 ≤ 250. The newest trace and the
        // newest failure stay.
        assert_eq!(
            plan(&traces, &cfg, now()),
            vec![(2, Reason::OverBudget), (3, Reason::OverBudget)]
        );
        let tight = RetentionConfig::new(10, Duration::from_secs(365 * DAY), 50);
        assert_eq!(
            plan(&traces, &tight, now()),
            vec![(2, Reason::OverBudget), (3, Reason::OverBudget)],
            "even alone over budget, the newest failure stays beside the newest trace"
        );
        let one_room = RetentionConfig::new(10, Duration::from_secs(365 * DAY), 350);
        assert_eq!(
            plan(&traces, &one_room, now()),
            vec![(2, Reason::OverBudget)],
            "one removal is a success, never the older failure"
        );
    }

    /// Rotation windows are PER WORKFLOW — eleven runs of `a` never
    /// evict `b`'s only history.
    #[test]
    fn rotation_windows_are_per_workflow() {
        let cfg = RetentionConfig {
            keep_last: 2,
            ..RetentionConfig::default()
        };
        let mut traces: Vec<TraceMeta> = (0..4u64)
            .map(|i| {
                meta(
                    &format!("a-{i}.ndjson"),
                    "a",
                    TraceState::Succeeded,
                    10,
                    i * 3_600,
                )
            })
            .collect();
        traces.push(meta("b-0.ndjson", "b", TraceState::Succeeded, 10, 9 * DAY));
        let marked = plan(&traces, &cfg, now());
        assert_eq!(
            marked,
            vec![(2, Reason::Rotated), (3, Reason::Rotated)],
            "a keeps its newest 2 · b's only trace is untouchable (newest)"
        );
    }

    /// A running trace (no terminal event) is exempt from rotation but
    /// the age cap still bounds a torn one.
    #[test]
    fn running_traces_never_rotate_but_do_age_out() {
        let cfg = RetentionConfig {
            keep_last: 0,
            ..RetentionConfig::default()
        };
        let traces = vec![
            meta("head.ndjson", "w", TraceState::Succeeded, 10, 600),
            meta("live.ndjson", "w", TraceState::Running, 10, 1_200),
            meta("torn.ndjson", "w", TraceState::Running, 10, 90 * DAY),
        ];
        let marked = plan(&traces, &cfg, now());
        assert!(
            marked.iter().all(|&(i, _)| i != 1),
            "a fresh in-flight journal is safe: {marked:?}"
        );
        assert!(
            marked.contains(&(2, Reason::Aged)),
            "a torn trace ages out: {marked:?}"
        );
    }

    /// NIK-385 review · the budget never removes a live run's journal: a running root whose
    /// writer holds its lease, or whose writer this host cannot see, stays however tight the
    /// budget. One whose writer died is a failed run: it goes after every success, and the
    /// newest failure it is stays. A writer that holds its lease is never aged out either.
    #[test]
    fn the_budget_keeps_a_live_journal_and_counts_a_dead_one_as_failed() {
        let year = Duration::from_secs(365 * DAY);
        let running = TraceState::Running;
        let traces = vec![
            meta("ok-new.ndjson", "w", TraceState::Succeeded, 100, DAY),
            meta("alive.ndjson", "w", running, 100, 2 * DAY)
                .with_liveness(Liveness::Alive { pid: 7 }),
            meta("unknown.ndjson", "w", running, 100, 3 * DAY).with_liveness(Liveness::Unknown),
            meta("dead.ndjson", "w", running, 100, 9 * DAY)
                .with_liveness(Liveness::Dead { pid: 8 }),
            meta("ok-old.ndjson", "w", TraceState::Succeeded, 100, 8 * DAY),
            meta("fail.ndjson", "w", TraceState::Failed, 100, 10 * DAY),
        ];
        assert_eq!(
            plan(&traces, &RetentionConfig::new(10, year, 550), now()),
            vec![(4, Reason::OverBudget)],
            "the success goes first, never the dead journal before it"
        );
        assert_eq!(
            plan(&traces, &RetentionConfig::new(10, year, 1), now()),
            vec![(4, Reason::OverBudget), (5, Reason::OverBudget)],
            "the live journals stay, and the dead one is the newest failure"
        );
        let held = vec![
            meta("ok-new.ndjson", "w", TraceState::Succeeded, 100, DAY),
            meta("alive.ndjson", "w", running, 100, 400 * DAY)
                .with_liveness(Liveness::Alive { pid: 7 }),
            meta("torn.ndjson", "w", running, 100, 400 * DAY).with_liveness(Liveness::Unknown),
        ];
        assert_eq!(
            plan(&held, &RetentionConfig::new(10, year, u64::MAX), now()),
            vec![(2, Reason::Aged)],
            "a held lease never ages out; a journal nobody can vouch for does"
        );
    }

    /// Config resolution: defaults · valid overrides · a typo'd value
    /// falls back LOUDLY (a note doctor prints — never silent).
    #[test]
    fn config_resolves_defaults_overrides_and_notes() {
        let (cfg, notes) = RetentionConfig::resolve(None, None, None);
        assert_eq!(cfg, RetentionConfig::default());
        assert!(notes.is_empty());
        assert_eq!(cfg.keep_last, 10);
        assert_eq!(cfg.max_age, Duration::from_secs(30 * DAY));
        assert_eq!(cfg.budget_bytes, 256_000_000);

        let (cfg, notes) = RetentionConfig::resolve(Some("5"), Some("7"), Some("64"));
        assert_eq!(cfg.keep_last, 5);
        assert_eq!(cfg.max_age, Duration::from_secs(7 * DAY));
        assert_eq!(cfg.budget_bytes, 64_000_000);
        assert!(notes.is_empty());
        // The doctor line (D4) round-trips the knob units exactly.
        assert_eq!(
            cfg.summary(),
            "keep 5 per workflow, and 5 failed · max age 7d · budget 64MB"
        );
        assert_eq!(
            RetentionConfig::default().summary(),
            "keep 10 per workflow, and 10 failed · max age 30d · budget 256MB"
        );

        let (cfg, notes) = RetentionConfig::resolve(Some("ten"), None, None);
        assert_eq!(cfg, RetentionConfig::default(), "typo → default");
        assert_eq!(
            notes,
            vec!["NIKA_TRACE_KEEP=ten is not a number — using the default"]
        );
    }

    /// The project-file rung (D-2026-08-11-N5): an unset
    /// `NIKA_TRACE_MAX_AGE_DAYS` falls to `nika.yaml` `traces.keep`;
    /// a SET env var wins its knob, file or no file.
    #[test]
    fn the_project_file_fills_only_the_knob_the_env_leaves_unset() {
        let dir = std::env::temp_dir().join(format!("nika-retproj-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).expect("mkdir");
        std::fs::write(dir.join("nika.yaml"), "nika: proj\ntraces:\n  keep: 45d\n").expect("seed");

        // Env unset → the file rung governs the age cap.
        let (cfg, notes) = RetentionConfig::layered_at(None, None, None, &dir);
        assert_eq!(cfg.max_age, Duration::from_secs(45 * DAY), "the file fills");
        assert_eq!(cfg.keep_last, 10, "the other knobs stay built-in");
        assert!(notes.is_empty(), "a clean file is silent: {notes:?}");

        // Env set → the env var wins, the file is not even consulted.
        let (cfg, notes) = RetentionConfig::layered_at(None, Some("7"), None, &dir);
        assert_eq!(cfg.max_age, Duration::from_secs(7 * DAY), "env beats file");
        assert!(notes.is_empty(), "{notes:?}");

        // Absent file → the built-in default, zero ceremony.
        let empty = std::env::temp_dir().join(format!("nika-retnone-{}", std::process::id()));
        std::fs::remove_dir_all(&empty).ok();
        std::fs::create_dir_all(&empty).expect("mkdir");
        let (cfg, notes) = RetentionConfig::layered_at(None, None, None, &empty);
        assert_eq!(cfg, RetentionConfig::default());
        assert!(notes.is_empty(), "{notes:?}");

        // A BROKEN file → the default PLUS a loud note (fail-open,
        // never silent — the same error closes the budget gate).
        std::fs::write(dir.join("nika.yaml"), "nika: proj\ntraces:\n  keep: soon\n").expect("bad");
        let (cfg, notes) = RetentionConfig::layered_at(None, None, None, &dir);
        assert_eq!(
            cfg.max_age,
            Duration::from_secs(30 * DAY),
            "fail-open default"
        );
        assert_eq!(notes.len(), 1, "one note, said: {notes:?}");
        assert!(
            notes[0].contains("retention"),
            "the lane is named: {}",
            notes[0]
        );
        assert!(
            notes[0].contains("project.bad-value"),
            "the slug: {}",
            notes[0]
        );

        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&empty).ok();
    }

    /// Fail-open through collect: a garbage file older than every cap is
    /// INVISIBLE to the collector (skip that file + continue) — it stays
    /// on disk and never blocks the pass.
    #[test]
    fn collect_skips_unreadable_files_and_continues() {
        let dir = temp_store("failopen-collect");
        stage_trace(
            &dir,
            "junk.ndjson",
            "{not json\n",
            Duration::from_secs(365 * DAY),
        );
        let body = ndjson(&run_events("w", Some(EventKind::WorkflowCompleted)));
        stage_trace(&dir, "old.ndjson", &body, Duration::from_secs(60 * DAY));
        stage_trace(&dir, "new.ndjson", &body, Duration::from_secs(60));
        let report = collect(&dir, &RetentionConfig::default(), SystemTime::now())
            .expect("the aged readable trace collects");
        assert_eq!(report.aged, 1, "one aged removal: {report:?}");
        assert!(dir.join("junk.ndjson").exists(), "unreadable → untouched");
        assert!(!dir.join("old.ndjson").exists(), "aged → collected");
        assert!(dir.join("new.ndjson").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A collection keeps every inventory sidecar a remaining journal names and sweeps an old
    /// one none names; when a journal could not be read, it sweeps nothing.
    #[test]
    fn a_collection_keeps_the_sidecars_remaining_journals_name() {
        use std::os::unix::fs::PermissionsExt as _;
        // A traces folder of its own: the sidecars sit beside it.
        let root = temp_store("sidecars");
        let dir = root.join("traces");
        std::fs::create_dir_all(&dir).expect("traces");
        let path = |sha: &str| crate::consent::sidecar::folder(&dir).join(format!("{sha}.json"));
        let sidecar = |folder: &str| {
            let mut inventory = nika_builtin::Inventory::new();
            inventory.insert_folder(folder);
            let sha = crate::consent::sidecar::write_inventory(&dir, &inventory).expect("kept");
            let old = SystemTime::now() - Duration::from_secs(2 * 3_600);
            let file = std::fs::File::options()
                .write(true)
                .open(path(&sha))
                .expect("open");
            file.set_modified(old).expect("backdated");
            sha
        };
        let naming = |sha: &str| {
            let mut events = run_events("veille", Some(EventKind::WorkflowCompleted));
            events[0] = events[0]
                .clone()
                .with_field(nika_types::resource::KeyValue::new(
                    "standing_inventory",
                    nika_types::resource::Value::String(sha.to_owned()),
                ));
            ndjson(&events)
        };
        let (kept, gone, stray) = (sidecar("a"), sidecar("b"), sidecar("c"));
        stage_trace(&dir, "new.ndjson", &naming(&kept), Duration::from_secs(60));
        stage_trace(
            &dir,
            "old.ndjson",
            &naming(&gone),
            Duration::from_secs(60 * DAY),
        );
        let report = collect(&dir, &RetentionConfig::default(), SystemTime::now())
            .expect("the aged trace collects");
        assert_eq!(report.aged, 1);
        assert!(path(&kept).exists(), "a remaining journal names it");
        assert!(!path(&gone).exists(), "its journal was collected");
        assert!(!path(&stray).exists(), "no journal names it");
        let swept = sidecar("d");
        stage_trace(&dir, "junk.ndjson", "{not json\n", Duration::from_secs(60));
        let _ = collect(&dir, &RetentionConfig::default(), SystemTime::now());
        assert!(
            !path(&swept).exists(),
            "a journal with no opening names nothing"
        );
        let held = sidecar("e");
        let locked = stage_trace(
            &dir,
            "locked.ndjson",
            &naming(&held),
            Duration::from_secs(60),
        );
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        // Run as root, the locked journal still reads: the case proves nothing there.
        if std::fs::read(&locked).is_err() {
            stage_trace(
                &dir,
                "aged.ndjson",
                &naming(&kept),
                Duration::from_secs(60 * DAY),
            );
            let _ = collect(&dir, &RetentionConfig::default(), SystemTime::now());
            assert!(
                path(&held).exists(),
                "an unreadable journal may name it: nothing is swept"
            );
        }
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o600)).unwrap();
        let _ = std::fs::remove_dir_all(root);
    }
}
