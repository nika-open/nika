// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! #1968 · an answered pause is a child of the run that continued it: it
//! goes with that run, for that run's reason, and a pause nobody continued
//! is still never removed.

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
    assert_eq!(
        report,
        GcReport::new(2, 0, 0, 2, kept_bytes),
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
/// nobody: the failed run ages out on its own and the pause is never
/// marked. The same run failing after the gate takes the pause with it.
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
        "the run failed before the gate: nobody answered the pause"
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
    let _ = collect_by(dir, &caps(0, 1), SystemTime::now(), &mut |path| {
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
