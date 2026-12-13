// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! NIK-385 · a run keeps the child traces it started: the policy judges
//! roots only, and a child goes only with its root, for the root's reason.

use super::*;
use crate::store::tests::event;
use nika_event::Event;
use nika_types::resource::{KeyValue, Value};

/// A synthetic trace (10 bytes) that cites `children` by file name.
fn citing(
    name: &str,
    workflow: &str,
    state: TraceState,
    age_s: u64,
    children: &[&str],
) -> TraceMeta {
    meta(name, workflow, state, 10, age_s)
        .with_children(children.iter().copied().map(str::to_owned).collect())
}

/// The default caps, keeping the last `keep_last` runs per workflow.
fn keeping(keep_last: usize) -> RetentionConfig {
    let base = RetentionConfig::default();
    RetentionConfig::new(keep_last, base.max_age, base.budget_bytes)
}

/// The plan, as the names it removes and why.
fn plan_names(traces: &[TraceMeta], cfg: &RetentionConfig) -> BTreeMap<String, Reason> {
    plan(traces, cfg, now())
        .into_iter()
        .map(|(i, reason)| (traces[i].name.clone(), reason))
        .collect()
}

/// The given names, each removed for `reason`.
fn each(names: &[&str], reason: Reason) -> BTreeMap<String, Reason> {
    names
        .iter()
        .copied()
        .map(|name| (name.to_owned(), reason))
        .collect()
}

/// The file names left in `dir`, sorted.
fn file_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .expect("store dir")
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

/// The item rows of a fan-out whose iterations each ran a child, indexed
/// from `from`.
fn rows(names: &[String], from: usize) -> String {
    let rows: Vec<serde_json::Value> = names
        .iter()
        .zip(from..)
        .map(|(name, index)| {
            serde_json::json!({
                "child": name, "index": index, "item": format!("term-{index}"), "status": "ok",
            })
        })
        .collect();
    serde_json::to_string(&rows).expect("rows")
}

/// A `calibration` run whose fan-outs cite `children`: the first half
/// inline on the `warmup` terminal, the rest paged into two `task_items`
/// frames before the `rounds` terminal.
fn calibration_journal(children: &[String]) -> String {
    let (inline, paged) = children.split_at(children.len() / 2);
    let (first, second) = paged.split_at(paged.len() / 2);
    let with = |frame: Event, key: &str, value: Value| frame.with_field(KeyValue::new(key, value));
    let page = |n: i64, names: &[String], from: usize| {
        let frame = event(EventKind::TaskItems, "task", "rounds", 12);
        let frame = with(frame, "page", Value::Int(n));
        with(frame, "items", Value::String(rows(names, from)))
    };
    let warmup = event(EventKind::TaskCompleted, "task", "warmup", 11);
    let rounds = event(EventKind::TaskCompleted, "task", "rounds", 13);
    let mut events = run_events("calibration", None);
    events.push(with(warmup, "items", Value::String(rows(inline, 0))));
    events.push(page(0, first, 0));
    events.push(page(1, second, first.len()));
    events.push(with(rounds, "items_pages", Value::Int(2)));
    events.push(event(
        EventKind::WorkflowCompleted,
        "workflow",
        "calibration",
        20,
    ));
    ndjson(&events)
}

/// NIK-385 point 4 · a `calibration` run's fan-outs ran 41 `round`
/// children, cited inline and through pages. Ten more `round` runs and one
/// more `calibration` run arrive: the kept parent keeps all 41 children,
/// and only the older `round` run the ten newer ones outrank rotates.
#[test]
fn a_kept_parent_keeps_every_child_it_cites() {
    let dir = temp_store("children-kept");
    let hours = |h: u64| Duration::from_secs(h * 3_600);
    let round = ndjson(&run_events("round", Some(EventKind::WorkflowCompleted)));
    let children: Vec<String> = (0..41).map(|i| format!("child-{i:02}.ndjson")).collect();
    stage_trace(&dir, "round-old.ndjson", &round, hours(200));
    for (name, i) in children.iter().zip(0u64..) {
        // The children ran inside the parent's run, the first one first.
        let age = hours(100) + Duration::from_secs(60 * (41 - i));
        stage_trace(&dir, name, &round, age);
    }
    let parent = calibration_journal(&children);
    stage_trace(&dir, "calibration-parent.ndjson", &parent, hours(99));
    for i in 0..10u64 {
        stage_trace(&dir, &format!("round-{i:02}.ndjson"), &round, hours(50 + i));
    }
    let newer = ndjson(&run_events(
        "calibration",
        Some(EventKind::WorkflowCompleted),
    ));
    stage_trace(&dir, "calibration-new.ndjson", &newer, hours(1));

    let report = collect(&dir, &RetentionConfig::default(), SystemTime::now())
        .expect("the older round run rotates");
    let kept_bytes = 51 * round.len() as u64 + (parent.len() + newer.len()) as u64;
    assert_eq!(
        report,
        GcReport::new(1, 0, 0, 53, kept_bytes).with_removed(vec!["round-old.ndjson".to_owned()]),
        "one rotated · the parent, its 41 children, ten round runs and the newer calibration kept"
    );
    let mut kept = children;
    kept.extend((0..10).map(|i| format!("round-{i:02}.ndjson")));
    kept.extend(["calibration-new.ndjson", "calibration-parent.ndjson"].map(str::to_owned));
    kept.sort();
    assert_eq!(
        file_names(&dir),
        kept,
        "exactly round-old.ndjson is removed"
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// Once the parent itself rotates out, it goes with every trace it cites,
/// a grandchild too, all for its reason; a `round` run of its own stays.
#[test]
fn a_rotated_parent_takes_its_children_with_it() {
    let ok = TraceState::Succeeded;
    let mut traces: Vec<TraceMeta> = (0..10u64)
        .map(|i| {
            meta(
                &format!("cal-{i:02}"),
                "calibration",
                ok,
                10,
                (i + 1) * 3_600,
            )
        })
        .collect();
    let children: Vec<String> = (0..41).map(|i| format!("round-{i:02}")).collect();
    let cited: Vec<&str> = children.iter().map(String::as_str).collect();
    traces.push(citing("cal-parent", "calibration", ok, 20 * 3_600, &cited));
    for (name, i) in cited.iter().zip(0u64..) {
        let below: &[&str] = if i == 0 { &["leaf-0"] } else { &[] };
        traces.push(citing(name, "round", ok, 21 * 3_600 + 60 * i, below));
    }
    traces.push(meta("leaf-0", "leaf", ok, 10, 21 * 3_600));
    traces.push(meta("round-solo", "round", ok, 10, 1_800));

    let mut gone = cited;
    gone.extend(["cal-parent", "leaf-0"]);
    assert_eq!(
        plan_names(&traces, &RetentionConfig::default()),
        each(&gone, Reason::Rotated),
        "the eleventh calibration run takes its 41 children and its grandchild"
    );
}

/// The budget removes a whole run, its children with it, at its root's
/// place in the order, and stops once the run's summed bytes fit.
#[test]
fn the_budget_removes_a_whole_run() {
    let ok = TraceState::Succeeded;
    let cfg = RetentionConfig::new(10, Duration::from_secs(365 * DAY), 350);
    let traces = vec![
        meta("c", "w", ok, 100, DAY),
        meta("b", "w", ok, 100, 2 * DAY),
        meta("a", "w", ok, 100, 9 * DAY).with_children(vec!["a-1".to_owned(), "a-2".to_owned()]),
        meta("a-1", "step", ok, 100, 9 * DAY + 3_600),
        meta("a-2", "step", ok, 100, 9 * DAY + 7_200),
    ];
    // 500 bytes → the oldest run's 300 go at once → 200 ≤ 350: `b` stays.
    assert_eq!(
        plan_names(&traces, &cfg),
        each(&["a", "a-1", "a-2"], Reason::OverBudget)
    );
}

/// A child whose parent is gone from disk is an ordinary trace of its own
/// workflow, and a cited child that is gone is simply absent.
#[test]
fn an_orphan_child_rotates_as_an_ordinary_trace() {
    let ok = TraceState::Succeeded;
    let traces = vec![
        meta("round-new", "round", ok, 10, 3_600),
        citing(
            "cal",
            "calibration",
            ok,
            5 * 3_600,
            &["round-kid", "round-gone"],
        ),
        meta("round-kid", "round", ok, 10, 6 * 3_600),
        meta("round-orphan", "round", ok, 10, 8 * 3_600),
    ];
    assert_eq!(
        plan_names(&traces, &keeping(1)),
        each(&["round-orphan"], Reason::Rotated),
        "the orphan counts in its workflow's window; the cited child rides with its parent"
    );
}

/// A failed root the rotation keeps in its window keeps its children, and
/// the budget, which never removes the newest failure, leaves them too.
#[test]
fn a_kept_failed_root_keeps_its_children() {
    let (ok, fail) = (TraceState::Succeeded, TraceState::Failed);
    let mut traces: Vec<TraceMeta> = (0..5u64)
        .map(|i| meta(&format!("ok-{i}"), "w", ok, 10, (i + 1) * 3_600))
        .collect();
    traces.push(citing(
        "fail-old",
        "w",
        fail,
        10 * 3_600,
        &["step-a", "step-b"],
    ));
    traces.push(meta("step-a", "step", ok, 10, 10 * 3_600 + 60));
    traces.push(meta("step-b", "step", ok, 10, 10 * 3_600 + 120));
    traces.extend((0..3u64).map(|i| meta(&format!("step-{i}"), "step", ok, 10, (i + 2) * 3_600)));

    assert_eq!(
        plan_names(&traces, &keeping(2)),
        each(&["ok-2", "ok-3", "ok-4", "step-2"], Reason::Rotated),
        "the failure in its window, the two newest successes in theirs; its children count in none"
    );
    let tight = RetentionConfig::new(10, Duration::from_secs(365 * DAY), 1);
    assert_eq!(
        plan_names(&traces, &tight),
        each(
            &["ok-1", "ok-2", "ok-3", "ok-4", "step-1", "step-2"],
            Reason::OverBudget
        ),
        "every removable success goes; the newest failure and its children stay"
    );
}

/// NIK-385 review · a fan-out cites its children only when it ends, while every `nika run`
/// collects at its start. Two runs: one ended a day ago, and one is in flight (its writer holds
/// its lease), its fan-out past ten finished `round` children it has not cited yet. Those
/// children are neither rotated nor budgeted while it runs, however full their workflow's
/// window; the older run's traces still are, and the collection removes exactly them. A lease is
/// a unix lock, so the test runs there.
#[cfg(unix)]
#[test]
fn a_live_fan_out_keeps_the_children_it_has_not_cited_yet() {
    let dir = temp_store("live-fan-out");
    let (hours, minutes) = (
        |h: u64| Duration::from_secs(h * 3_600),
        |m: u64| Duration::from_secs(m * 60),
    );
    let round = ndjson(&run_events("round", Some(EventKind::WorkflowCompleted)));
    stage_trace(&dir, "round-old-0.ndjson", &round, hours(30));
    stage_trace(&dir, "round-old-1.ndjson", &round, hours(29));
    // The live run opened two hours ago: no terminal frame and no citation yet.
    let opened = SystemTime::now() - hours(2);
    let opened_ms = opened
        .duration_since(SystemTime::UNIX_EPOCH)
        .expect("after 1970")
        .as_millis();
    let mut live = run_events("calibration", None);
    live[0].timestamp = nika_types::timestamp::Timestamp::from_unix_ms(
        u64::try_from(opened_ms).expect("a 64-bit millisecond clock"),
    );
    let journal = stage_trace(&dir, "calibration-live.ndjson", &ndjson(&live), minutes(1));
    let _lease = crate::liveness::hold(&journal).expect("the writer holds its lease");
    let children: Vec<String> = (0..12).map(|i| format!("child-{i:02}.ndjson")).collect();
    for (name, i) in children.iter().zip(0u64..) {
        stage_trace(&dir, name, &round, minutes(10 + 5 * (12 - i)));
    }
    let older = ["round-old-0.ndjson", "round-old-1.ndjson"];
    let scanned = store::scan(&dir);
    // The journals carry this clock's times: the plan reads it too.
    let plan_names = |traces: &[TraceMeta], cfg: &RetentionConfig| -> BTreeMap<String, Reason> {
        plan(traces, cfg, SystemTime::now())
            .into_iter()
            .map(|(i, reason)| (traces[i].name.clone(), reason))
            .collect()
    };
    assert_eq!(
        plan_names(&scanned, &keeping(10)),
        each(&older, Reason::Rotated),
        "the run that ended rotates; the live fan-out's twelve children stay"
    );
    let tight = RetentionConfig::new(100, Duration::from_secs(365 * DAY), 1);
    assert_eq!(
        plan_names(&scanned, &tight),
        each(&older, Reason::OverBudget),
        "the budget reaches only what ended before the live run began"
    );
    let report = collect(&dir, &RetentionConfig::default(), SystemTime::now()).expect("collected");
    assert_eq!((report.rotated, report.kept), (2, 13), "{report:?}");
    let mut kept = children;
    kept.extend(["calibration-live.ndjson", "calibration-live.ndjson.lock"].map(str::to_owned));
    kept.sort();
    assert_eq!(file_names(&dir), kept);
    let _ = std::fs::remove_dir_all(dir);
}

/// A `calibration` run in flight (`liveness`, opened `opened_h` hours ago) beside the twelve
/// finished `round` children it wrote since, which it has not cited yet, and two `round` runs
/// that ended before it began.
fn in_flight(liveness: Liveness, opened_h: u64) -> Vec<TraceMeta> {
    let ok = TraceState::Succeeded;
    let opened = now() - Duration::from_secs(opened_h * 3_600);
    let mut traces = vec![
        meta(
            "calibration-live",
            "calibration",
            TraceState::Running,
            10,
            60,
        )
        .with_liveness(liveness)
        .with_started(Some(opened)),
    ];
    traces.extend((0..12u64).map(|i| {
        meta(
            &format!("child-{i:02}"),
            "round",
            ok,
            10,
            600 + 300 * (12 - i),
        )
    }));
    traces.push(meta("round-old-0", "round", ok, 10, 30 * 3_600));
    traces.push(meta("round-old-1", "round", ok, 10, 29 * 3_600));
    traces
}

/// What rotation removes when nothing holds the children: the two older runs and the two
/// oldest children, past the ten newest `round` runs.
const UNHELD: [&str; 4] = ["child-00", "child-01", "round-old-0", "round-old-1"];

/// NIK-385 review · only a writer that holds its lease shields what was written after its start.
/// A journal this host cannot vouch for (no lease, an older engine, another host, a system
/// without leases) shields nothing: the children rotate and the budget reaches them, while the
/// journal itself is still never budgeted.
#[test]
fn an_unknown_journal_shields_nothing() {
    let traces = in_flight(Liveness::Unknown, 2);
    assert_eq!(
        plan_names(&traces, &keeping(10)),
        each(&UNHELD, Reason::Rotated)
    );
    let tight = RetentionConfig::new(100, Duration::from_secs(365 * DAY), 1);
    let mut gone: Vec<String> = (0..11).map(|i| format!("child-{i:02}")).collect();
    gone.extend(["round-old-0", "round-old-1"].map(str::to_owned));
    let gone: Vec<&str> = gone.iter().map(String::as_str).collect();
    assert_eq!(
        plan_names(&traces, &tight),
        each(&gone, Reason::OverBudget),
        "every success but the newest round goes; the unknown journal stays"
    );
}

/// NIK-385 review · a live shield ends a day after its run began, whatever its lease: a writer
/// that holds its lease for longer no longer holds back the collection of what it wrote.
#[test]
fn a_live_shield_ends_a_day_after_its_run_began() {
    let held = Liveness::Alive { pid: 4_242 };
    assert_eq!(
        plan_names(&in_flight(held, 2), &keeping(10)),
        each(&["round-old-0", "round-old-1"], Reason::Rotated),
        "two hours in, the children it has not cited yet stay"
    );
    assert_eq!(
        plan_names(&in_flight(held, 25), &keeping(10)),
        each(&UNHELD, Reason::Rotated),
        "past a day, the shield is gone"
    );
}

/// NIK-385 review · the shield starts a minute before the live run's opening frame: a child
/// whose file time a clock step back put just before that frame stays, and one written two
/// minutes before it rotates.
#[test]
fn a_child_written_just_before_the_live_start_stays() {
    let ok = TraceState::Succeeded;
    let opened = now() - Duration::from_secs(2 * 3_600);
    let traces = vec![
        meta(
            "calibration-live",
            "calibration",
            TraceState::Running,
            10,
            60,
        )
        .with_liveness(Liveness::Alive { pid: 4_242 })
        .with_started(Some(opened)),
        meta("late", "round", ok, 10, 600),
        meta("early", "round", ok, 10, 2 * 3_600 + 30),
        meta("before", "round", ok, 10, 2 * 3_600 + 120),
    ];
    assert_eq!(
        plan_names(&traces, &keeping(1)),
        each(&["before"], Reason::Rotated)
    );
}
