// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Which paused traces of one scan were answered (#1968).
//!
//! A resumed run journals the run it continued on its opening frame
//! (`resumed_from` · #1462). Read over ONE scan, those links say which
//! pauses a later run took up: the one answer retention, `trace ls` and
//! `trace rm` share for "does this pause still wait".

use std::collections::BTreeMap;

use super::{TraceMeta, TraceState};

/// The continuation links of one scan: for each paused trace, the scanned
/// traces that continued it, and whether it still waits for its answer.
///
/// A trace continues a pause when it records the same workflow and names
/// the pause's run id as its `resumed_from`, and no other scanned trace
/// carries that run id. Links that close a loop are dropped (a journal is
/// untrusted input, and a genuine continuation never names a later run).
///
/// A link is what one read of one directory holds, never more: a
/// continuation that cannot be read, that was removed, or that was written
/// after the scan links nothing, so its pause reads as still waiting.
#[derive(Debug, Clone)]
pub struct Continuations {
    /// The traces that continue each pause, in scan order: empty for a
    /// pause nobody continued, and for a trace that is not paused.
    by: Vec<Vec<usize>>,
    /// Whether each trace is a pause nobody continued.
    waits: Vec<bool>,
}

impl Continuations {
    /// Read the continuation links of `traces`, one scan of one directory.
    /// Indices are positions in `traces`.
    #[must_use]
    pub fn of(traces: &[TraceMeta]) -> Self {
        let continues = without_loops(continued_pauses(traces));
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

    /// The scanned traces that continued the pause at `i`, in scan order.
    /// Empty when nobody did, and when `i` is not a paused trace.
    #[must_use]
    pub fn by(&self, i: usize) -> &[usize] {
        self.by.get(i).map_or(&[], Vec::as_slice)
    }

    /// Whether the trace at `i` is a pause that still waits for its answer:
    /// paused, and continued by no scanned trace.
    #[must_use]
    pub fn awaits_answer(&self, i: usize) -> bool {
        self.waits.get(i).copied().unwrap_or(false)
    }
}

/// The pause each trace continued, when it names one: a paused trace of
/// the same workflow whose run id is the trace's `resumed_from`, carried by
/// no other scanned trace.
fn continued_pauses(traces: &[TraceMeta]) -> Vec<Option<usize>> {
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
            continues.then_some(pause)
        })
        .collect()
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
                frame(EventKind::WorkflowCompleted, &[("workflow", "gatey")]),
            ],
        );
        let alone = journal(dir.path(), paused());

        let traces = crate::store::scan(dir.path());
        assert_eq!(traces.len(), 3, "three journals scan");
        let at = |path: &Path| {
            traces
                .iter()
                .position(|t| t.path == path)
                .expect("the journal is scanned")
        };
        let (pause, leg, alone) = (at(&pause), at(&leg), at(&alone));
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
    }
}
