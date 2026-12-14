// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! #1968 · an answered pause is a child of the run that continued it: it
//! goes with that run, for that run's reason, and a pause nobody continued
//! is still never removed. A leg that passed a pause on is the pause's
//! child: it stays while the pause stays.

use super::*;
use crate::store::tests::{written_leg, written_run};

const PAUSED: TraceState = TraceState::Paused;
const OK: TraceState = TraceState::Succeeded;

/// A synthetic trace of `gatey` (100 bytes) carrying the run id `run`.
fn run(name: &str, state: TraceState, run: &str, age_s: u64) -> TraceMeta {
    meta(name, "gatey", state, 100, age_s).with_identity(Some(run.to_owned()), None)
}

/// A synthetic trace of `gatey` that continued the run `from`. One that
/// did not pause got past the gate (`gate`): it settled it.
fn leg(name: &str, state: TraceState, id: &str, from: &str, age_s: u64) -> TraceMeta {
    let settled = if state == PAUSED {
        &[][..]
    } else {
        &["gate"][..]
    };
    cut_leg(name, state, id, from, age_s, settled)
}

/// [`leg`], holding a terminal frame for the tasks of `settled` only.
fn cut_leg(
    name: &str,
    state: TraceState,
    id: &str,
    from: &str,
    age_s: u64,
    settled: &[&str],
) -> TraceMeta {
    run(name, state, id, age_s)
        .with_resumed_from(Some(from.to_owned()))
        .with_settled(settled.iter().map(|task| (*task).to_owned()).collect())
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
        .map(|name| ((*name).to_owned(), reason))
        .collect()
}

/// Keep the last `keep_last` runs, age out after `age_days`, no budget.
fn caps(keep_last: usize, age_days: u64) -> RetentionConfig {
    RetentionConfig::new(keep_last, Duration::from_secs(age_days * DAY), u64::MAX)
}

/// A pause 90 days old, the run that continued it, and a newest run: the
/// pause is marked with its continuation, for the continuation's reason,
/// whichever cap ends that run. Without the continuation the same pause is
/// never marked.
#[test]
fn an_answered_pause_goes_with_the_run_that_continued_it() {
    let answered = vec![
        run("pause", PAUSED, "a", 90 * DAY),
        leg("leg", OK, "b", "a", 80 * DAY),
        run("newest", OK, "c", 3_600),
    ];
    assert_eq!(
        plan_names(&answered, &caps(0, 1)),
        each(&["leg", "pause"], Reason::Rotated),
        "keep 0: the continuation rotates and takes the pause it answered"
    );
    assert_eq!(
        plan_names(&answered, &caps(10, 1)),
        each(&["leg", "pause"], Reason::Aged),
        "under the window, the age cap ends both"
    );
    assert_eq!(
        plan_names(&answered, &caps(10, 365)),
        BTreeMap::new(),
        "a kept continuation keeps its pause, past the pause's own age"
    );
    let waiting = vec![
        run("pause", PAUSED, "a", 90 * DAY),
        run("done", OK, "b", 80 * DAY),
        run("newest", OK, "c", 3_600),
    ];
    assert_eq!(
        plan_names(&waiting, &caps(0, 1)),
        each(&["done"], Reason::Rotated),
        "a pause nobody continued is never marked"
    );
}

/// A chain of pauses: once the last leg ends the run, every pause before
/// it goes with it. While the last pause still waits, it is never marked,
/// and it keeps the pauses it continued.
#[test]
fn a_chain_of_pauses_goes_with_its_last_leg() {
    let ended = vec![
        run("first", PAUSED, "a", 90 * DAY),
        leg("second", PAUSED, "b", "a", 85 * DAY),
        leg("last", OK, "c", "b", 80 * DAY),
        run("newest", OK, "d", 3_600),
    ];
    assert_eq!(
        plan_names(&ended, &caps(0, 1)),
        each(&["first", "last", "second"], Reason::Rotated)
    );
    let waiting = vec![
        run("first", PAUSED, "a", 90 * DAY),
        leg("second", PAUSED, "b", "a", 85 * DAY),
        run("newest", OK, "d", 3_600),
    ];
    assert_eq!(
        plan_names(&waiting, &caps(0, 1)),
        BTreeMap::new(),
        "the last pause waits: it stays, with the pause it continued"
    );
}

/// A link that does not hold answers nothing: a continuation recorded for
/// another workflow, and a run id two scanned traces carry. The pause is
/// never marked, and the other trace is judged on its own.
#[test]
fn a_doubtful_link_keeps_the_pause() {
    let other_workflow = vec![
        run("pause", PAUSED, "a", 90 * DAY),
        meta("leg", "other", OK, 100, 80 * DAY)
            .with_identity(Some("b".to_owned()), None)
            .with_resumed_from(Some("a".to_owned())),
        meta("other-newest", "other", OK, 100, 1_800),
        run("newest", OK, "c", 3_600),
    ];
    assert_eq!(
        plan_names(&other_workflow, &caps(0, 1)),
        each(&["leg"], Reason::Rotated),
        "another workflow's run continues nothing here"
    );
    let duplicate = vec![
        run("pause", PAUSED, "a", 90 * DAY),
        run("copy", PAUSED, "a", 89 * DAY),
        leg("leg", OK, "b", "a", 80 * DAY),
        run("newest", OK, "c", 3_600),
    ];
    assert_eq!(
        plan_names(&duplicate, &caps(0, 1)),
        each(&["leg"], Reason::Rotated),
        "two traces carry the run id: neither pause is answered"
    );
}

/// The budget removes a whole run: the continuation with the pause it
/// answered and their bytes. A pause nobody continued still counts toward
/// the total and is never removed for it.
#[test]
fn the_budget_removes_an_answered_pause_with_its_continuation() {
    let cfg = RetentionConfig::new(10, Duration::from_secs(365 * DAY), 250);
    let answered = vec![
        run("pause", PAUSED, "a", 9 * DAY),
        leg("leg", OK, "b", "a", 8 * DAY),
        run("mid", OK, "c", 2 * DAY),
        run("newest", OK, "d", DAY),
    ];
    // 400 bytes → the oldest run's 200 go at once → 200 ≤ 250: `mid` stays.
    assert_eq!(
        plan_names(&answered, &cfg),
        each(&["leg", "pause"], Reason::OverBudget)
    );
    let waiting = vec![
        run("pause", PAUSED, "a", 9 * DAY),
        run("done", OK, "b", 8 * DAY),
        run("mid", OK, "c", 2 * DAY),
        run("newest", OK, "d", DAY),
    ];
    // 400 bytes → `done` → 300 → `mid` → 200; the waiting pause stays.
    assert_eq!(
        plan_names(&waiting, &cfg),
        each(&["done", "mid"], Reason::OverBudget)
    );
}

/// A pause two runs continued goes with the last of them; one a failed run
/// continued stays as long as that failure, the workflow's newest, stays.
#[test]
fn a_pause_goes_with_the_last_run_that_continued_it() {
    let twice = vec![
        run("pause", PAUSED, "a", 90 * DAY),
        leg("first", OK, "b", "a", 80 * DAY),
        leg("second", OK, "c", "a", 3_600),
    ];
    assert_eq!(
        plan_names(&twice, &caps(0, 365)),
        each(&["first"], Reason::Rotated),
        "the newest continuation stays, so the pause stays"
    );
    let failed = vec![
        run("pause", PAUSED, "a", 20 * DAY),
        leg("leg", TraceState::Failed, "b", "a", 10 * DAY),
        run("newest", OK, "c", 3_600),
    ];
    assert_eq!(
        plan_names(&failed, &caps(0, 365)),
        BTreeMap::new(),
        "the newest failure is never rotated, and keeps the pause it continued"
    );
    assert_eq!(
        plan_names(&failed, &caps(0, 1)),
        each(&["leg", "pause"], Reason::Aged),
        "the age cap ends the failure, and the pause with it"
    );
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

fn name_of(path: &Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .expect("a journal file name")
        .to_owned()
}

/// On disk, through the real scan of journals the journal writer wrote: a
/// pause, the run resumed from it and a newer run. The collection removes
/// the continuation and the pause it answered, both for the continuation's
/// reason, and leaves the pause nobody continued beside the newest run.
#[test]
fn a_collection_removes_an_answered_pause_written_by_the_journal_writer() {
    let dir = tempfile::tempdir().expect("dir");
    let days = |d: u64| Duration::from_secs(d * DAY);
    let paused = EventKind::WorkflowPaused;
    let done = EventKind::WorkflowCompleted;
    let pause = written_run(dir.path(), "gatey", paused, None, days(90));
    let link = (store::scan(dir.path()).into_iter())
        .find(|t| t.path == pause)
        .and_then(|t| t.run_id)
        .expect("the paused journal names its run");
    let leg = written_run(dir.path(), "gatey", done, Some(&link), days(80));
    let waiting = written_run(dir.path(), "gatey", paused, None, days(70));
    let newest = written_run(dir.path(), "gatey", done, None, Duration::from_secs(60));
    let bytes = |path: &Path| std::fs::metadata(path).expect("the journal").len();
    let kept_bytes = bytes(&waiting) + bytes(&newest);

    let report = collect(dir.path(), &caps(0, 1), SystemTime::now()).expect("it collects");
    let mut gone = vec![name_of(&pause), name_of(&leg)];
    gone.sort();
    let mut removed = report.removed.clone();
    removed.sort();
    assert_eq!(removed, gone, "the removed traces are named");
    assert_eq!(
        report,
        GcReport::new(2, 0, 0, 2, kept_bytes).with_removed(report.removed.clone()),
        "the continuation and its pause rotate; the waiting pause and the newest run stay"
    );
    let mut kept = vec![name_of(&waiting), name_of(&newest)];
    kept.sort();
    assert_eq!(file_names(dir.path()), kept);
    assert!(!pause.exists() && !leg.exists());
    assert!(
        collect(dir.path(), &caps(0, 1), SystemTime::now()).is_none(),
        "the pause nobody continued survives every later pass"
    );
}

/// A pause whose only continuation failed before the gate was answered by
/// nobody: the pause is never marked, and the failed run, which passes it
/// on, stays with it. The same run failing after the gate takes the pause
/// with it.
#[test]
fn a_pause_outlives_the_run_that_failed_before_its_gate() {
    let failed = TraceState::Failed;
    let store = |settled: &[&str]| {
        vec![
            run("pause", PAUSED, "a", 90 * DAY),
            cut_leg("leg", failed, "b", "a", 80 * DAY, settled),
            run("newest", OK, "c", 3_600),
        ]
    };
    assert_eq!(
        plan_names(&store(&["step"]), &caps(10, 1)),
        each(&["leg"], Reason::Aged),
        "the run failed before the gate: it answered nothing, and ages out as a failed run"
    );
    assert_eq!(
        plan_names(&store(&["step", "gate"]), &caps(10, 1)),
        each(&["leg", "pause"], Reason::Aged),
        "the run failed after the gate: it answered the pause"
    );
}

/// A chain written by the journal writer, oldest first: a pause, the run
/// that continued it and paused again, the run that continued that one
/// and ended. Returns the three journals.
fn written_chain(dir: &Path) -> [PathBuf; 3] {
    let days = |d: u64| Duration::from_secs(d * DAY);
    let paused = EventKind::WorkflowPaused;
    let link = |path: &Path| {
        (store::scan(dir).into_iter())
            .find(|t| t.path == path)
            .and_then(|t| t.run_id)
            .expect("the journal names its run")
    };
    let first = written_run(dir, "gatey", paused, None, days(90));
    let second = written_leg(dir, "gatey", (None, paused), Some(&link(&first)), days(85));
    let last = written_run(
        dir,
        "gatey",
        EventKind::WorkflowCompleted,
        Some(&link(&second)),
        days(80),
    );
    written_run(
        dir,
        "gatey",
        EventKind::WorkflowCompleted,
        None,
        Duration::from_secs(60),
    );
    [first, second, last]
}

/// The journals a collection removes, in order, through a remover that
/// leaves the `refused` ones in place.
fn removals(dir: &Path, refused: &[&Path]) -> Vec<String> {
    let mut order = Vec::new();
    let _ = collect_by(dir, &caps(0, 1), SystemTime::now(), None, &mut |path| {
        let gone = !refused.contains(&path) && std::fs::remove_file(path).is_ok();
        if gone {
            order.push(name_of(path));
        }
        gone
    });
    order
}

/// An answered pause is removed before the run that answered it, down a
/// chain: a collection that stops midway never leaves a pause standing
/// without the run that answered it.
#[test]
fn an_answered_pause_is_removed_before_the_run_that_answered_it() {
    let dir = tempfile::tempdir().expect("dir");
    let [first, second, last] = written_chain(dir.path());
    assert_eq!(
        removals(dir.path(), &[]),
        [name_of(&first), name_of(&second), name_of(&last)]
    );
}

/// A pause whose removal fails keeps the run that answered it, and so
/// does every run further down its chain: the pause still reads answered
/// on the next scan.
#[test]
fn a_pause_whose_removal_fails_keeps_the_run_that_answered_it() {
    let dir = tempfile::tempdir().expect("dir");
    let [first, second, last] = written_chain(dir.path());
    assert_eq!(removals(dir.path(), &[&first]), Vec::<String>::new());
    assert!(first.exists() && second.exists() && last.exists());
    let traces = store::scan(dir.path());
    let waiting: Vec<&str> = (0..traces.len())
        .filter(|&i| Continuations::of(&traces).awaits_answer(i))
        .map(|i| traces[i].name.as_str())
        .collect();
    assert_eq!(waiting, [""; 0], "no pause of the chain reads as waiting");

    let dir = tempfile::tempdir().expect("dir");
    let [first, second, last] = written_chain(dir.path());
    assert_eq!(
        removals(dir.path(), &[&second]),
        [name_of(&first)],
        "the first pause goes; the second stays, with the run that answered it"
    );
    assert!(second.exists() && last.exists());
}

/// A pause passed on through a leg that failed before its gate: once a run
/// resumed through that leg answered the pause, the leg stays while the
/// pause stays, past every cap of its own, and goes with the run that
/// answered it, for that run's reason. While the pause still waits, the
/// leg carries no answer: it is a failed run, and ages out as one.
#[test]
fn a_leg_that_passed_a_pause_on_stays_while_it_carries_an_answer() {
    let cut = || cut_leg("cut", TraceState::Failed, "b", "a", 80 * DAY, &["step"]);
    let waiting = vec![
        run("pause", PAUSED, "a", 90 * DAY),
        cut(),
        run("newest", OK, "z", 3_600),
    ];
    assert_eq!(
        plan_names(&waiting, &caps(0, 1)),
        each(&["cut"], Reason::Aged),
        "the pause still waits: the leg that passed it on is a failed run"
    );
    let answered = vec![
        run("pause", PAUSED, "a", 90 * DAY),
        cut(),
        leg("leg", OK, "c", "b", 70 * DAY),
        run("newest", OK, "z", 3_600),
    ];
    assert_eq!(
        plan_names(&answered, &caps(0, 1)),
        each(&["cut", "leg", "pause"], Reason::Rotated),
        "the run that answered the pause rotates and takes the chain with it"
    );
    assert_eq!(
        plan_names(&answered, &caps(10, 365)),
        BTreeMap::new(),
        "a kept answer keeps its chain"
    );
    let asked_again = vec![
        run("pause", PAUSED, "a", 90 * DAY),
        cut(),
        leg("again", PAUSED, "c", "b", 70 * DAY),
        run("newest", OK, "z", 3_600),
    ];
    assert_eq!(
        plan_names(&asked_again, &caps(0, 1)),
        BTreeMap::new(),
        "the leg that asked again waits: the whole chain stays"
    );
}

/// A chain written by the journal writer, oldest first: a pause, the run
/// resumed from it that failed before the gate, the run resumed from that
/// one that settled the gate and ended, and a newer run. Returns the
/// first three journals.
fn written_pass_on(dir: &Path) -> [PathBuf; 3] {
    let days = |d: u64| Duration::from_secs(d * DAY);
    let done = EventKind::WorkflowCompleted;
    let link = |path: &Path| {
        (store::scan(dir).into_iter())
            .find(|t| t.path == path)
            .and_then(|t| t.run_id)
            .expect("the journal names its run")
    };
    let pause = written_run(dir, "gatey", EventKind::WorkflowPaused, None, days(90));
    let failed = (None, EventKind::WorkflowFailed);
    let cut = written_leg(dir, "gatey", failed, Some(&link(&pause)), days(85));
    let last = written_run(dir, "gatey", done, Some(&link(&cut)), days(80));
    written_run(dir, "gatey", done, None, Duration::from_secs(60));
    [pause, cut, last]
}

/// A chain passed on is removed pause first, then the leg that passed it
/// on, then the run that answered it.
#[test]
fn a_pause_passed_on_is_removed_before_the_legs_after_it() {
    let dir = tempfile::tempdir().expect("dir");
    let [pause, cut, last] = written_pass_on(dir.path());
    assert_eq!(
        removals(dir.path(), &[]),
        [name_of(&pause), name_of(&cut), name_of(&last)]
    );
}

/// A failed removal in a chain passed on keeps every later member: the
/// pause still reads answered on the next scan.
#[test]
fn a_failed_removal_in_a_chain_passed_on_keeps_the_later_members() {
    let dir = tempfile::tempdir().expect("dir");
    let [pause, cut, last] = written_pass_on(dir.path());
    assert_eq!(removals(dir.path(), &[&pause]), Vec::<String>::new());
    assert!(pause.exists() && cut.exists() && last.exists());
    let traces = store::scan(dir.path());
    let answers = Continuations::of(&traces);
    let waiting = (0..traces.len()).filter(|&i| answers.awaits_answer(i));
    assert_eq!(waiting.count(), 0, "no pause of the chain reads as waiting");

    let dir = tempfile::tempdir().expect("dir");
    let [pause, cut, last] = written_pass_on(dir.path());
    assert_eq!(
        removals(dir.path(), &[&cut]),
        [name_of(&pause)],
        "the pause goes; the leg that passed it on stays, and so does the run after it"
    );
    assert!(cut.exists() && last.exists());
}

/// A leg that passed an answered pause on is held while that pause stays,
/// even when it alone was chosen (a removal by age whose file times do not
/// follow the chain): without it the pause would read as waiting. The leg
/// of a pause that still waits answers nothing, and goes.
#[test]
fn a_leg_that_passed_an_answered_pause_on_is_held_while_the_pause_stays() {
    let cut = || cut_leg("cut", TraceState::Failed, "b", "a", 2 * DAY, &["step"]);
    let answered = vec![
        run("pause", PAUSED, "a", 3 * DAY),
        cut(),
        leg("leg", OK, "c", "b", DAY),
    ];
    let mut handed = Vec::new();
    let removed = remove_in_order(&answered, &BTreeSet::from([1]), &mut |path| {
        handed.push(path.to_path_buf());
        true
    });
    assert_eq!((removed, handed), (BTreeSet::new(), Vec::new()));
    let waiting = vec![run("pause", PAUSED, "a", 3 * DAY), cut()];
    let removed = remove_in_order(&waiting, &BTreeSet::from([1]), &mut |_| true);
    assert_eq!(removed, BTreeSet::from([1]));
}

/// A pause waits, and five resumes of it failed before its gate: none of
/// them carries an answer, so each is a failed run, which ages out,
/// rotates and leaves for the budget like any other, and only the newest
/// failure is shielded from rotation and the budget. The pause stays.
#[test]
fn failed_resumes_of_a_waiting_pause_are_failed_runs() {
    let failed = TraceState::Failed;
    let cuts: Vec<TraceMeta> = (1..=5_u64)
        .map(|n| {
            let (name, id) = (format!("cut{n}"), format!("b{n}"));
            cut_leg(&name, failed, &id, "a", (80 - n) * DAY, &["step"])
        })
        .collect();
    let store = |more: &[TraceMeta]| {
        let mut traces = vec![run("pause", PAUSED, "a", 90 * DAY)];
        traces.extend(cuts.iter().cloned());
        traces.extend(more.iter().cloned());
        traces.push(run("newest", OK, "z", 3_600));
        traces
    };
    let cut_names = ["cut1", "cut2", "cut3", "cut4", "cut5"];
    assert_eq!(
        plan_names(&store(&[]), &caps(10, 30)),
        each(&cut_names, Reason::Aged),
        "every failed resume ages out"
    );
    assert_eq!(
        plan_names(&store(&[]), &caps(2, 365)),
        each(&cut_names[..3], Reason::Rotated),
        "the failed resumes rotate past the two newest, failures first"
    );
    let older = [
        run("old1", OK, "o1", 70 * DAY),
        run("old2", OK, "o2", 60 * DAY),
    ];
    let budget = RetentionConfig::new(10, Duration::from_secs(365 * DAY), 600);
    assert_eq!(
        plan_names(&store(&older), &budget),
        each(&["old1", "old2", "cut1"], Reason::OverBudget),
        "the successes leave for the budget first, then the oldest failure"
    );
}

/// Two resumes of one pause failed before its gate, and a run resumed from
/// the second answered it: the second carries that answer and stays with
/// it; the first carries none, and ages out as a failed run.
#[test]
fn only_the_legs_on_the_way_to_the_answer_carry_it() {
    let failed = TraceState::Failed;
    let answered = vec![
        run("pause", PAUSED, "a", 90 * DAY),
        cut_leg("aside", failed, "b1", "a", 85 * DAY, &["step"]),
        cut_leg("cut", failed, "b2", "a", 80 * DAY, &["step"]),
        leg("leg", OK, "c", "b2", 2 * DAY),
        run("newest", OK, "z", 3_600),
    ];
    assert_eq!(
        plan_names(&answered, &caps(10, 30)),
        each(&["aside"], Reason::Aged)
    );
    let alone = |i: usize| remove_in_order(&answered, &BTreeSet::from([i]), &mut |_| true);
    assert_eq!(
        (alone(1), alone(2)),
        (BTreeSet::from([1]), BTreeSet::new()),
        "chosen alone, the leg aside goes and the leg that carries the answer is held"
    );
}

/// A run in flight resumed from a leg that failed before the gate: while
/// its writer holds its lease, the collection keeps that leg and the pause
/// it passes on (the run will answer through them); once the run ends,
/// the leg is a failed run again.
#[test]
fn a_run_in_flight_keeps_the_legs_it_resumed_through() {
    let failed = TraceState::Failed;
    let store = |last: TraceMeta| {
        vec![
            run("pause", PAUSED, "a", 90 * DAY),
            cut_leg("cut", failed, "b", "a", 80 * DAY, &["step"]),
            cut_leg("aside", failed, "d", "a", 70 * DAY, &["step"]),
            last,
        ]
    };
    let live = cut_leg("live", TraceState::Running, "c", "b", 60, &[])
        .with_liveness(Liveness::Alive { pid: 7 });
    assert_eq!(
        plan_names(&store(live), &caps(10, 30)),
        each(&["aside"], Reason::Aged),
        "the run in flight keeps the leg it resumed through"
    );
    let ended = cut_leg("ended", failed, "c", "b", 60, &["step"]);
    assert_eq!(
        plan_names(&store(ended), &caps(10, 30)),
        each(&["aside", "cut"], Reason::Aged),
        "the run ended before the gate: both legs are failed runs"
    );
}

/// The collection at the start of a resume keeps the trace the run resumes
/// and every trace behind it back to the pause it passes on, though each is
/// a failed run past the age cap; a leg aside still goes.
#[test]
fn a_resume_keeps_the_trace_it_resumes_and_the_chain_behind_it() {
    let failed = TraceState::Failed;
    let store = vec![
        run("pause", PAUSED, "a", 90 * DAY),
        cut_leg("cut", failed, "b", "a", 85 * DAY, &["step"]),
        cut_leg("again", failed, "c", "b", 80 * DAY, &["step"]),
        cut_leg("aside", failed, "d", "a", 70 * DAY, &["step"]),
        run("newest", OK, "z", 3_600),
    ];
    let names = |resumed: Option<usize>| -> BTreeMap<String, Reason> {
        (plan_resuming(&store, &caps(10, 30), now(), resumed).into_iter())
            .map(|(i, reason)| (store[i].name.clone(), reason))
            .collect()
    };
    assert_eq!(names(None), each(&["again", "aside", "cut"], Reason::Aged));
    assert_eq!(
        names(Some(2)),
        each(&["aside"], Reason::Aged),
        "resuming `again` keeps it and the leg behind it"
    );
    assert_eq!(names(Some(3)), each(&["again", "cut"], Reason::Aged));
}

/// [`collect_resuming`] finds the trace the run names however the path is
/// spelled, and keeps it; [`collect`] removes it.
#[test]
fn collect_resuming_keeps_the_trace_however_the_run_names_it() {
    let days = |d: u64| Duration::from_secs(d * DAY);
    let staged = || {
        let dir = tempfile::tempdir().expect("dir");
        let pause = written_run(
            dir.path(),
            "gatey",
            EventKind::WorkflowPaused,
            None,
            days(90),
        );
        let link = (store::scan(dir.path()).into_iter())
            .find(|t| t.path == pause)
            .and_then(|t| t.run_id)
            .expect("the journal names its run");
        let failed = (None, EventKind::WorkflowFailed);
        let cut = written_leg(dir.path(), "gatey", failed, Some(&link), days(85));
        written_leg(dir.path(), "gatey", failed, Some(&link), days(80));
        let done = EventKind::WorkflowCompleted;
        written_run(dir.path(), "gatey", done, None, Duration::from_secs(60));
        (dir, cut)
    };
    let (dir, cut) = staged();
    let spelled = dir.path().join(".").join(name_of(&cut));
    let report = collect_resuming(dir.path(), &caps(10, 30), SystemTime::now(), &spelled);
    assert_eq!(
        report.map(|r| r.aged),
        Some(1),
        "the other failed resume ages out"
    );
    assert!(cut.exists(), "the resumed trace stays");
    let (dir, cut) = staged();
    let report = collect(dir.path(), &caps(10, 30), SystemTime::now());
    assert_eq!(report.map(|r| r.aged), Some(2));
    assert!(!cut.exists(), "without the resume, it ages out");
}
