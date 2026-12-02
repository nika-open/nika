// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Which paused traces of one scan were answered (#1968).
//!
//! A resumed run journals the run it continued on its opening frame
//! (`resumed_from` · #1462). Read over ONE scan, those links and what each
//! continuation did at the gate say which pauses were answered: the one
//! answer retention, `trace ls` and `trace rm` share for "does this pause
//! still wait".
//!
//! Continuing a pause is not answering it. A continuation answers the
//! pause when it settled the pause's gate task (it holds a terminal frame
//! for it: completed, failed, recovered or skipped), or when it is itself
//! paused, at that gate or a later one, and so carries the question
//! forward. A continuation that ended, or stopped, before the gate settled
//! answered nothing: the question was put to nobody, and the pause waits.

use std::collections::BTreeMap;

use super::{TraceMeta, TraceState};

/// The answers of one scan: for each paused trace, the scanned traces that
/// answered it, and whether it still waits for its answer.
///
/// A trace continues a pause when it records the same workflow and names
/// the pause's run id as its `resumed_from`, and no other scanned trace
/// carries that run id. It answers the pause when it also settled the
/// pause's gate task, or is itself paused (see the module doc). Links that
/// close a loop are dropped (a journal is untrusted input, and a genuine
/// continuation never names a later run).
///
/// An answer is what one read of one directory holds, never more: a
/// continuation that cannot be read, that was removed, or that was written
/// after the scan answers nothing, so its pause reads as still waiting.
#[derive(Debug, Clone)]
pub struct Continuations {
    /// The traces that answered each pause, in scan order: empty for a
    /// pause nobody answered, and for a trace that is not paused.
    by: Vec<Vec<usize>>,
    /// Whether each trace is a pause nobody answered.
    waits: Vec<bool>,
}

impl Continuations {
    /// Read which pauses of `traces`, one scan of one directory, were
    /// answered, and by which traces. Indices are positions in `traces`.
    #[must_use]
    pub fn of(traces: &[TraceMeta]) -> Self {
        let continues = without_loops(answered_pauses(traces));
        let mut by = vec![Vec::new(); traces.len()];
        for (leg, pause) in continues.iter().enumerate() {
            if let Some(pause) = *pause {
                by[pause].push(leg);
            }
        }
        let waits = (traces.iter().zip(&by))
            .map(|(trace, by)| trace.state == TraceState::Paused && by.is_empty())
            .collect();
        Self { by, waits }
    }

    /// The scanned traces that answered the pause at `i`, in scan order.
    /// Empty when nobody did, and when `i` is not a paused trace.
    #[must_use]
    pub fn by(&self, i: usize) -> &[usize] {
        self.by.get(i).map_or(&[], Vec::as_slice)
    }

    /// Whether the trace at `i` is a pause that still waits for its answer:
    /// paused, and answered by no scanned trace.
    #[must_use]
    pub fn awaits_answer(&self, i: usize) -> bool {
        self.waits.get(i).copied().unwrap_or(false)
    }
}

/// The pause each trace answered, when it did: a paused trace of the same
/// workflow whose run id is the trace's `resumed_from`, carried by no other
/// scanned trace, and whose gate the trace settled or carries forward.
fn answered_pauses(traces: &[TraceMeta]) -> Vec<Option<usize>> {
    // Each run id's one carrier; `None` once a second trace carries it.
    let mut carrier: BTreeMap<&str, Option<usize>> = BTreeMap::new();
    for (i, trace) in traces.iter().enumerate() {
        if let Some(id) = trace.run_id.as_deref() {
            carrier
                .entry(id)
                .and_modify(|one| *one = None)
                .or_insert(Some(i));
        }
    }
    (traces.iter().enumerate())
        .map(|(leg, trace)| {
            let pause = (*carrier.get(trace.resumed_from.as_deref()?)?)?;
            let paused = &traces[pause];
            let continues = pause != leg
                && paused.state == TraceState::Paused
                && paused.workflow == trace.workflow;
            (continues && answers(trace, paused)).then_some(pause)
        })
        .collect()
}

/// Whether `leg`, a continuation of the pause `paused`, answered it: it is
/// itself paused, or it holds a terminal frame for the pause's gate task.
fn answers(leg: &TraceMeta, paused: &TraceMeta) -> bool {
    leg.state == TraceState::Paused
        || (paused.paused_task.as_deref()).is_some_and(|gate| leg.settled.contains(gate))
}

/// Drop the links that close a loop. Each trace names at most one pause, so
/// taking away, again and again, a trace nobody left names leaves exactly
/// the traces of a loop: their links go, and what they named waits again.
fn without_loops(mut continues: Vec<Option<usize>>) -> Vec<Option<usize>> {
    let mut named = vec![0usize; continues.len()];
    for &pause in continues.iter().flatten() {
        named[pause] += 1;
    }
    let mut looped = vec![true; continues.len()];
    let mut free: Vec<usize> = (0..continues.len()).filter(|&i| named[i] == 0).collect();
    while let Some(leg) = free.pop() {
        looped[leg] = false;
        if let Some(pause) = continues[leg] {
            named[pause] -= 1;
            if named[pause] == 0 {
                free.push(pause);
            }
        }
    }
    for (leg, link) in continues.iter_mut().enumerate() {
        if looped[leg] {
            *link = None;
        }
    }
    continues
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::time::{Duration, SystemTime};

    use nika_event::{Event, EventKind};
    use nika_runtime::EventSink as _;
    use nika_types::id::{EventId, ExecutionId, TraceId};
    use nika_types::resource::{KeyValue, Value};
    use nika_types::timestamp::Timestamp;

    use super::*;
    use crate::continuation::{ResumeAsk, continue_from};

    /// A synthetic trace of `workflow`: its own run id, and the run id it
    /// names as the one it continued.
    fn trace(
        name: &str,
        workflow: &str,
        state: TraceState,
        run_id: Option<&str>,
        resumed_from: Option<&str>,
    ) -> TraceMeta {
        TraceMeta::new(
            PathBuf::from(name),
            name.to_owned(),
            workflow.to_owned(),
            state,
            (state == TraceState::Paused).then(|| "gate".to_owned()),
            10,
            SystemTime::UNIX_EPOCH + Duration::from_secs(1_780_000_000),
        )
        .with_identity(run_id.map(str::to_owned), None)
        .with_resumed_from(resumed_from.map(str::to_owned))
        // A run that did not pause got past the gate: it settled it.
        .with_settled(settled(if state == TraceState::Paused {
            &[]
        } else {
            &["gate"]
        }))
    }

    fn settled(tasks: &[&str]) -> std::collections::BTreeSet<String> {
        tasks.iter().map(|task| (*task).to_owned()).collect()
    }

    /// A pause of `gatey` at `gate` (run `a`) and the one trace that
    /// continued it: in `state`, paused at `paused_at` when it paused, and
    /// holding a terminal frame for each task of `settles`. Says whether
    /// the pause still waits.
    fn waits_after(state: TraceState, paused_at: Option<&str>, settles: &[&str]) -> bool {
        let mut leg =
            trace("leg", "gatey", state, Some("b"), Some("a")).with_settled(settled(settles));
        leg.paused_task = paused_at.map(str::to_owned);
        let traces = [trace("pause", "gatey", PAUSED, Some("a"), None), leg];
        let links = Continuations::of(&traces);
        assert_eq!(
            links.by(0).is_empty(),
            links.awaits_answer(0),
            "a pause waits exactly when no trace answered it"
        );
        links.awaits_answer(0)
    }

    /// A continuation answers a pause when it settled the pause's gate, or
    /// when it is itself paused and carries the question forward. One that
    /// ended, or stopped, before the gate settled answers nothing: the
    /// pause waits again.
    #[test]
    fn a_leg_answers_only_when_it_settled_the_gate_or_paused_again() {
        let failed = TraceState::Failed;
        let rows = [
            ("completed the gate", OK, None, &["step", "gate"][..], false),
            (
                "failed after the gate",
                failed,
                None,
                &["step", "gate", "after"][..],
                false,
            ),
            (
                "paused again at the same gate",
                PAUSED,
                Some("gate"),
                &["step"][..],
                false,
            ),
            (
                "paused at a later gate",
                PAUSED,
                Some("later"),
                &["step", "gate"][..],
                false,
            ),
            ("failed before the gate", failed, None, &["step"][..], true),
            (
                "no terminal frame, no gate frame",
                TraceState::Running,
                None,
                &[][..],
                true,
            ),
            (
                "cancelled before the gate",
                TraceState::Cancelled,
                None,
                &["step"][..],
                true,
            ),
        ];
        let read: Vec<(&str, bool)> = rows
            .iter()
            .map(|(row, state, paused_at, settles, _)| {
                (*row, waits_after(*state, *paused_at, settles))
            })
            .collect();
        let wanted: Vec<(&str, bool)> = rows.iter().map(|row| (row.0, row.4)).collect();
        assert_eq!(read, wanted);
    }

    /// What the links say of every trace: who continued it, and whether it
    /// still waits.
    fn read(traces: &[TraceMeta]) -> Vec<(Vec<usize>, bool)> {
        let links = Continuations::of(traces);
        (0..traces.len())
            .map(|i| (links.by(i).to_vec(), links.awaits_answer(i)))
            .collect()
    }

    const PAUSED: TraceState = TraceState::Paused;
    const OK: TraceState = TraceState::Succeeded;

    /// A pause another trace of its workflow continued no longer waits, and
    /// names that trace; a pause nobody continued waits; a trace that is
    /// not paused never waits.
    #[test]
    fn a_continued_pause_no_longer_waits() {
        let traces = [
            trace("pause", "gatey", PAUSED, Some("a"), None),
            trace("leg", "gatey", OK, Some("b"), Some("a")),
            trace("alone", "gatey", PAUSED, Some("c"), None),
            trace("done", "gatey", OK, Some("d"), None),
        ];
        assert_eq!(
            read(&traces),
            [
                (vec![1], false),
                (vec![], false),
                (vec![], true),
                (vec![], false),
            ]
        );
    }

    /// A chain of pauses: each pause a later leg continued is answered, and
    /// only the last one, which nobody continued, waits.
    #[test]
    fn only_the_last_pause_of_a_chain_waits() {
        let chain = [
            trace("first", "gatey", PAUSED, Some("a"), None),
            trace("second", "gatey", PAUSED, Some("b"), Some("a")),
            trace("third", "gatey", PAUSED, Some("c"), Some("b")),
        ];
        assert_eq!(
            read(&chain),
            [(vec![1], false), (vec![2], false), (vec![], true)]
        );
    }

    /// Two resumes of one pause both continue it.
    #[test]
    fn two_resumes_of_one_pause_both_continue_it() {
        let traces = [
            trace("pause", "gatey", PAUSED, Some("a"), None),
            trace("refused", "gatey", OK, Some("b"), Some("a")),
            trace("accepted", "gatey", OK, Some("c"), Some("a")),
        ];
        assert_eq!(read(&traces)[0], (vec![1, 2], false));
    }

    /// What links nothing, so the pause keeps waiting: a continuation that
    /// records another workflow, a run id two scanned traces carry, a pause
    /// that names no run, and a trace that names itself.
    #[test]
    fn a_doubtful_link_leaves_the_pause_waiting() {
        let other_workflow = [
            trace("pause", "gatey", PAUSED, Some("a"), None),
            trace("leg", "other", OK, Some("b"), Some("a")),
        ];
        assert_eq!(read(&other_workflow)[0], (vec![], true));
        let duplicate = [
            trace("pause", "gatey", PAUSED, Some("a"), None),
            trace("copy", "gatey", PAUSED, Some("a"), None),
            trace("leg", "gatey", OK, Some("b"), Some("a")),
        ];
        assert_eq!(
            read(&duplicate),
            [(vec![], true), (vec![], true), (vec![], false)]
        );
        let unnamed = [
            trace("pause", "gatey", PAUSED, None, None),
            trace("leg", "gatey", OK, Some("b"), Some("a")),
        ];
        assert_eq!(read(&unnamed)[0], (vec![], true));
        let itself = [trace("pause", "gatey", PAUSED, Some("a"), Some("a"))];
        assert_eq!(read(&itself), [(vec![], true)]);
    }

    /// Links that close a loop are dropped: two pauses that name each other
    /// both wait, and a leg outside the loop still answers the one it names.
    #[test]
    fn a_loop_of_links_answers_nothing() {
        let looped = [
            trace("one", "gatey", PAUSED, Some("a"), Some("b")),
            trace("two", "gatey", PAUSED, Some("b"), Some("a")),
        ];
        assert_eq!(read(&looped), [(vec![], true), (vec![], true)]);
        let with_a_leg = [
            trace("one", "gatey", PAUSED, Some("a"), Some("b")),
            trace("two", "gatey", PAUSED, Some("b"), Some("a")),
            trace("leg", "gatey", OK, Some("c"), Some("a")),
        ];
        assert_eq!(
            read(&with_a_leg),
            [(vec![2], false), (vec![], true), (vec![], false)]
        );
    }

    /// A continuation of a run that did not pause links nothing: the links
    /// answer pauses only.
    #[test]
    fn a_resumed_failed_run_is_not_a_pause() {
        let traces = [
            trace("failed", "gatey", TraceState::Failed, Some("a"), None),
            trace("leg", "gatey", OK, Some("b"), Some("a")),
        ];
        assert_eq!(read(&traces), [(vec![], false), (vec![], false)]);
    }

    /// An index outside the scan names no trace: nothing continues it and
    /// it does not wait.
    #[test]
    fn an_index_outside_the_scan_reads_empty() {
        let links = Continuations::of(&[trace("pause", "gatey", PAUSED, Some("a"), None)]);
        assert_eq!(links.by(7), [0usize; 0]);
        assert!(!links.awaits_answer(7));
    }

    const GATE: &str = "nika: gatey\npermits:\n  tools: [\"nika:prompt\"]\ntasks:\n  confirmer:\n    invoke:\n      tool: \"nika:prompt\"\n      args:\n        message: \"Go?\"\n";
    const ENGINE: &str = "9.9.9";

    fn text(value: &str) -> Value {
        Value::String(value.to_owned())
    }

    fn frame(kind: EventKind, fields: &[(&str, &str)]) -> Event {
        let event = Event::new(
            EventId::new(uuid::Uuid::nil()),
            Timestamp::from_unix_ms(0),
            kind,
        );
        fields.iter().fold(event, |event, (key, value)| {
            event.with_field(KeyValue::new(*key, text(value)))
        })
    }

    /// The boot manifest of a run of [`GATE`], continuing `resumed_from`.
    fn boot(resumed_from: Option<&str>) -> Event {
        let sha = nika_event::source_id::sha256_hex(GATE.as_bytes());
        let opening = frame(
            EventKind::WorkflowStarted,
            &[
                ("workflow", "gatey"),
                ("workflow_sha256", &sha),
                ("engine_version", ENGINE),
            ],
        );
        match resumed_from {
            Some(link) => opening.with_field(KeyValue::new("resumed_from", text(link))),
            None => opening,
        }
    }

    /// One journal written the way a run's sink writes it: every frame
    /// stamped with the run's execution, the file named from its trace id.
    fn journal(dir: &Path, events: Vec<Event>) -> PathBuf {
        let execution = ExecutionId::generate();
        let trace = TraceId::from(execution);
        let mut sink = crate::journal::TraceFileSink::new(dir).for_execution(execution, trace);
        for event in events {
            sink.emit(event);
        }
        assert!(sink.error().is_none(), "the journal was written");
        crate::store::locate_trace(dir, &execution.to_string(), &trace.to_string())
            .expect("the journal is where a run leaves it")
    }

    /// The link a resume of the journal at `paused` records: what the one
    /// resume judgment hands the resumed run to journal as `resumed_from`.
    fn link_of(paused: &Path) -> String {
        let workflow = nika_schema::parse(
            GATE,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("a valid fixture");
        let label = paused.display().to_string();
        let raw = std::fs::read_to_string(paused).expect("the journal reads");
        let ask = ResumeAsk::new(paused, &label, &workflow, GATE, ENGINE);
        continue_from(&ask, &raw, &mut |_| {})
            .expect("the paused journal resumes")
            .resumed_from
            .expect("the paused journal names its run")
    }

    /// Two journals written by the journal writer, the second resumed from
    /// the first through the resume judgment: the scan links them, the
    /// pause no longer waits, and a pause written beside them still does.
    #[test]
    fn a_scan_of_real_journals_links_a_pause_to_its_continuation() {
        let dir = tempfile::tempdir().expect("dir");
        let paused = || {
            vec![
                boot(None),
                frame(EventKind::WorkflowPaused, &[("task", "confirmer")]),
            ]
        };
        let pause = journal(dir.path(), paused());
        let link = link_of(&pause);
        let leg = journal(
            dir.path(),
            vec![
                boot(Some(&link)),
                frame(EventKind::TaskCompleted, &[("task", "confirmer")]),
                frame(EventKind::WorkflowCompleted, &[("workflow", "gatey")]),
            ],
        );
        let alone = journal(dir.path(), paused());
        // A second pause, continued by a run that failed at an earlier
        // task: nobody answered its gate.
        let unanswered = journal(dir.path(), paused());
        let cut = journal(
            dir.path(),
            vec![
                boot(Some(&link_of(&unanswered))),
                frame(EventKind::TaskFailed, &[("task", "earlier")]),
                frame(EventKind::WorkflowFailed, &[("workflow", "gatey")]),
            ],
        );

        let traces = crate::store::scan(dir.path());
        assert_eq!(traces.len(), 5, "five journals scan");
        let at = |path: &Path| {
            traces
                .iter()
                .position(|t| t.path == path)
                .expect("the journal is scanned")
        };
        let (pause, leg, alone) = (at(&pause), at(&leg), at(&alone));
        let (unanswered, cut) = (at(&unanswered), at(&cut));
        assert_eq!(traces[cut].resumed_from, traces[unanswered].run_id);
        assert_eq!(traces[pause].state, TraceState::Paused);
        assert_eq!(
            traces[leg].resumed_from, traces[pause].run_id,
            "the leg names the paused run's own id"
        );
        assert_eq!(traces[pause].run_id.as_deref(), Some(link.as_str()));
        let links = Continuations::of(&traces);
        assert_eq!(links.by(pause), [leg]);
        assert!(!links.awaits_answer(pause), "the answered pause");
        assert!(links.awaits_answer(alone), "the pause nobody continued");
        assert!(!links.awaits_answer(leg), "the continuation is not paused");
        assert_eq!(
            (links.by(unanswered), links.awaits_answer(unanswered)),
            (&[][..], true),
            "a run that failed before the gate answered nothing"
        );
    }
}
