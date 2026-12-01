// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Which gate cancellations read as a skip, on the storyboard, the streamed
//! line and the meter: the frames are the runtime's own (`task_skipped` with
//! its typed `outcome`, `task_cancelled` with `blocked_by`).

use nika_event::{Event, EventKind};
use nika_types::resource::{KeyValue, Value};

use crate::demo;
use crate::render::{frame, stream_settled_line};
use crate::state::{RunView, TaskState};
use crate::theme::Theme;

const UNICODE: Theme = Theme::new(false, false, false);
const ASCII: Theme = Theme::new(false, true, false);

/// The typed outcome of a skip the task's own gate decided (spec 13).
const GATE: &str = r#"{"cause":"gate","class":"skipped","payload":{}}"#;
/// The typed outcome of an error `on_error: { skip: true }` passed over.
const ERROR_SKIP: &str = r#"{"cause":"error_skip","class":"skipped","payload":{"error":{"code":"NIKA-EXEC-002","message":"program not found: boom"}}}"#;

fn field(key: &'static str, value: &str) -> KeyValue {
    KeyValue::new(key, Value::String(value.to_owned()))
}

/// `task` skipped by its own closed `when:`, as the runtime settles it.
fn when_skip(task: &str, ts: u64) -> Event {
    demo::bare_event(EventKind::TaskSkipped, ts)
        .with_field(field("task", task))
        .with_field(field("note", "when: closed (post-gate)"))
        .with_field(field("when", "size(with.p.items) > 0"))
        .with_field(field("outcome", GATE))
}

/// `task` failed and `on_error: { skip: true }` settled it skipped.
fn error_skip(task: &str, ts: u64) -> Event {
    demo::bare_event(EventKind::TaskSkipped, ts)
        .with_field(field("task", task))
        .with_field(field("note", "on_error · skip"))
        .with_field(field("detail", "NIKA-EXEC-002 · program not found: boom"))
        .with_field(field("outcome", ERROR_SKIP))
}

/// `task` cancelled by its gate, `by` the producer the runtime names.
fn gate(task: &str, by: &str, ts: u64) -> Event {
    demo::bare_event(EventKind::TaskCancelled, ts)
        .with_field(field("task", task))
        .with_field(field("note", "gate: an edge did not admit"))
        .with_field(field("blocked_by", by))
}

fn fold(events: &[Event]) -> RunView {
    let mut view = RunView::new();
    for event in events {
        view.apply(event);
    }
    view
}

/// The storyboard row of task `id`.
fn row(view: &RunView, theme: Theme, id: &str) -> String {
    frame(view, &theme, 0)
        .into_iter()
        .find(|line| line.split_whitespace().nth(1) == Some(id))
        .unwrap_or_default()
}

/// The meter line of the frame.
fn meter(view: &RunView) -> String {
    frame(view, &UNICODE, 0)
        .into_iter()
        .find(|line| line.contains(" done · "))
        .unwrap_or_default()
}

/// A gate that closed only because its producer's own `when:` skipped it
/// reads as a skip, never as a block. Measured on 0.125.2: a green run (exit
/// 0) whose `b` waits `after: { a: success }` on a `when:`-skipped `a`
/// printed `⊘ b blocked · a settled skipped · no binding here admits that`,
/// and the meter said `1 blocked`, on a run where nothing went wrong.
#[test]
fn a_gate_closed_by_a_producers_own_skip_reads_as_a_skip() {
    let view = fold(&[
        when_skip("a", 5),
        gate("b", "a", 10),
        // the skip spreads down a chain: `c` waits on `b`
        gate("c", "b", 15),
        // a gate a FAILURE closed stays a block, chain or not
        demo::bare_event(EventKind::TaskFailed, 20).with_field(field("task", "f")),
        gate("g", "f", 25),
        gate("h", "g", 30),
    ]);
    for (id, producer) in [("b", "a"), ("c", "b")] {
        let line = row(&view, UNICODE, id);
        assert!(
            line.starts_with(&format!("  ↷  {id}"))
                && line.contains(&format!("skipped · {producer} was skipped"))
                && !line.contains("blocked"),
            "a skip-closed gate reads as a skip: {line}"
        );
        assert_eq!(view.skipped_upstream(id), Some(producer));
        // The streamed plain line says the same as the frame.
        let streamed = stream_settled_line(&view, id, &UNICODE, false).unwrap_or_default();
        assert!(
            streamed.contains("↷") && streamed.contains(&format!("{producer} was skipped")),
            "{streamed}"
        );
    }
    let line = row(&view, UNICODE, "g");
    assert!(
        line.starts_with("  ⊘  g") && line.contains("blocked · f settled failed"),
        "a failure-closed gate stays a block: {line}"
    );
    let line = row(&view, UNICODE, "h");
    assert!(
        line.starts_with("  ⊘  h") && line.contains("g settled blocked"),
        "and so does its chain: {line}"
    );
    assert_eq!(view.skipped_upstream("g"), None);
    assert_eq!(view.skipped_upstream("h"), None);
    assert_eq!(view.skipped_upstream("a"), None, "a skipped row is no gate");
    assert_eq!(view.cancelled_count(), 2, "the meter counts g and h only");
    assert!(meter(&view).contains("· 2 blocked ·"), "{}", meter(&view));
    assert_eq!(
        view.rows()[1].state,
        TaskState::Cancelled,
        "the fold keeps the fact"
    );
    // ASCII speaks the same skip
    let ascii = row(&view, ASCII, "b");
    assert!(
        ascii.starts_with("  ~> b") && ascii.contains("skipped · a was skipped"),
        "{ascii}"
    );
    // Alone, the pull request's own run counts nothing blocked.
    let green = fold(&[when_skip("a", 5), gate("b", "a", 10)]);
    assert_eq!(green.cancelled_count(), 0);
    assert!(!meter(&green).contains("blocked"), "{}", meter(&green));
}

/// `a: { exec: { command: ["boom"] }, on_error: { skip: true } }` and `b: {
/// after: { a: success } }`: `a` errored and its policy settled it skipped,
/// on a green run. What waits on it is that error's fallout, and reads so.
#[test]
fn an_error_turned_into_a_skip_still_blocks_what_waits_on_it() {
    let view = fold(&[error_skip("a", 5), gate("b", "a", 10)]);
    for theme in [UNICODE, ASCII] {
        let line = row(&view, theme, "b");
        let mark = if theme.ascii { "  x  b" } else { "  ⊘  b" };
        assert!(
            line.starts_with(mark)
                && line.contains("blocked · a settled skipped · no binding here admits that")
                && !line.contains("was skipped"),
            "an errored producer's fallout stays a block: {line}"
        );
    }
    assert_eq!(view.skipped_upstream("b"), None);
    assert_eq!(view.cancelled_count(), 1);
    assert!(meter(&view).contains("· 1 blocked ·"), "{}", meter(&view));
    let streamed = stream_settled_line(&view, "b", &UNICODE, false).unwrap_or_default();
    assert!(
        streamed.contains("⊘") && streamed.contains("blocked · a settled skipped"),
        "{streamed}"
    );
    // Down a chain too: `c` waits on `b`.
    let chain = fold(&[error_skip("a", 5), gate("b", "a", 10), gate("c", "b", 15)]);
    assert_eq!(chain.skipped_upstream("c"), None);
    assert_eq!(chain.cancelled_count(), 2);
    assert!(
        row(&chain, UNICODE, "c").starts_with("  ⊘  c"),
        "{}",
        row(&chain, UNICODE, "c")
    );
}

/// Only the typed outcome admits a skip: a frame without one (an older
/// trace), one that does not parse, and one whose class or cause is another
/// leave what waits on the task blocked, whatever its note says.
#[test]
fn a_skip_without_a_gate_outcome_is_not_admitted() {
    let skipped = |outcome: Option<&str>| {
        let event = demo::bare_event(EventKind::TaskSkipped, 5)
            .with_field(field("task", "a"))
            .with_field(field("note", "when: closed (post-gate)"));
        match outcome {
            Some(text) => event.with_field(field("outcome", text)),
            None => event,
        }
    };
    for outcome in [
        None,
        Some(""),
        Some("gate"),
        Some(r#"{"cause":"gate"}"#),
        Some(r#"{"cause":"gate","class":"cancelled","payload":{}}"#),
        Some(r#"{"cause":"upstream","class":"skipped","payload":{}}"#),
        Some(r#"{"cause":"Gate","class":"skipped","payload":{}}"#),
    ] {
        let view = fold(&[skipped(outcome), gate("b", "a", 10)]);
        assert_eq!(view.skipped_upstream("b"), None, "{outcome:?}");
        assert_eq!(view.cancelled_count(), 1, "{outcome:?}");
        let line = row(&view, UNICODE, "b");
        assert!(
            line.starts_with("  ⊘  b") && line.contains("blocked · a settled skipped"),
            "{outcome:?}: {line}"
        );
    }
}

/// An empty `for_each` is the task's own decision too (`skipped` / `gate`),
/// and a producer that settled again after its skip is read as it settled.
#[test]
fn the_gate_cause_is_read_from_the_latest_settle() {
    let empty = demo::bare_event(EventKind::TaskSkipped, 5)
        .with_field(field("task", "a"))
        .with_field(field("note", "for_each · empty collection"))
        .with_field(field("outcome", GATE));
    let view = fold(&[empty, gate("b", "a", 10)]);
    assert_eq!(view.skipped_upstream("b"), Some("a"));
    assert_eq!(view.cancelled_count(), 0);

    // skipped by its gate, then skipped over an error: the later frame wins
    let view = fold(&[when_skip("a", 5), error_skip("a", 6), gate("b", "a", 10)]);
    assert_eq!(view.skipped_upstream("b"), None);
    // skipped by its gate, then settled ok: no skip left to spread
    let done = demo::bare_event(EventKind::TaskCompleted, 6).with_field(field("task", "a"));
    let view = fold(&[when_skip("a", 5), done, gate("b", "a", 10)]);
    assert_eq!(view.skipped_upstream("b"), None);
    assert!(
        row(&view, UNICODE, "b").contains("blocked · a settled ok"),
        "{}",
        row(&view, UNICODE, "b")
    );
}

/// A stream that names a cycle of producers reads as blocks: no task of it
/// was skipped by its own gate.
#[test]
fn a_cycle_of_blocked_rows_is_no_skip() {
    let view = fold(&[gate("b", "c", 10), gate("c", "b", 15)]);
    assert_eq!(view.skipped_upstream("b"), None);
    assert_eq!(view.skipped_upstream("c"), None);
    assert_eq!(view.cancelled_count(), 2);
}

/// `task` failed, as the runtime settles it.
fn failed(task: &str, ts: u64) -> Event {
    demo::bare_event(EventKind::TaskFailed, ts).with_field(field("task", task))
}

/// `a` skipped by its own `when:`, `f` failed, and `d: { after: { a: success, f:
/// success } }`. The runtime names the first edge that did not admit, so the
/// frame of `d` names `a` or `f` with the order `d` declares them in. A failure
/// settled before the gate of `d` closed either way: `d` reads blocked and
/// counts as blocked in both orders, and so does `e`, which waits on `d`.
#[test]
fn a_gate_a_skip_and_a_failure_closed_reads_blocked_in_both_orders() {
    for (named, sentence) in [
        (
            "a",
            "blocked · a settled skipped · no binding here admits that",
        ),
        ("f", "blocked · f settled failed"),
    ] {
        let view = fold(&[
            when_skip("a", 5),
            failed("f", 6),
            gate("d", named, 10),
            gate("e", "d", 15),
        ]);
        assert_eq!(view.skipped_upstream("d"), None, "named {named}");
        assert_eq!(view.skipped_upstream("e"), None, "named {named}");
        for theme in [UNICODE, ASCII] {
            let line = row(&view, theme, "d");
            let mark = if theme.ascii { "  x  d" } else { "  ⊘  d" };
            assert!(
                line.starts_with(mark) && line.contains(sentence) && !line.contains("was skipped"),
                "named {named}: {line}"
            );
        }
        let line = row(&view, UNICODE, "e");
        assert!(
            line.starts_with("  ⊘  e") && line.contains("blocked · d settled blocked"),
            "named {named}: {line}"
        );
        let streamed = stream_settled_line(&view, "d", &UNICODE, false).unwrap_or_default();
        assert!(
            streamed.contains("⊘") && streamed.contains(sentence),
            "named {named}: {streamed}"
        );
        assert_eq!(view.cancelled_count(), 2, "named {named}");
        assert!(meter(&view).contains("2 blocked"), "{}", meter(&view));
    }
    // The order `a` and `f` settled in changes nothing.
    let view = fold(&[failed("f", 5), when_skip("a", 6), gate("d", "a", 10)]);
    assert_eq!(view.skipped_upstream("d"), None);
    assert_eq!(view.cancelled_count(), 1);
}

/// The limit of that rule, pinned. The cancel frame names one producer and no
/// frame lists the others, so the fold cannot tell a failure upstream of `b`
/// from one elsewhere in the run: whatever settled failed, skipped over an
/// error or blocked BEFORE the gate of `b` closed keeps `b` a block, in the
/// engine's own sentence about the producer its frame names. What settles
/// after the gate closed changes nothing for `b`.
#[test]
fn trouble_settled_before_a_gate_closed_keeps_it_a_block() {
    let stopped = demo::bare_event(EventKind::TaskCancelled, 6)
        .with_field(field("task", "x"))
        .with_field(field("note", "cancelled"));
    for (what, earlier) in [
        ("a failure", vec![failed("x", 6)]),
        ("an error skip", vec![error_skip("x", 6)]),
        ("a stop", vec![stopped]),
        ("a block", vec![failed("y", 6), gate("x", "y", 7)]),
    ] {
        let mut events = vec![when_skip("a", 5)];
        events.extend(earlier);
        events.push(gate("b", "a", 10));
        let view = fold(&events);
        assert_eq!(view.skipped_upstream("b"), None, "{what}");
        let line = row(&view, UNICODE, "b");
        assert!(
            line.starts_with("  ⊘  b")
                && line.contains("blocked · a settled skipped · no binding here admits that"),
            "{what}: {line}"
        );
    }
    // A skip the task's own gate decided, and a task that ran, are no trouble.
    let done = demo::bare_event(EventKind::TaskCompleted, 7).with_field(field("task", "y"));
    let view = fold(&[
        when_skip("a", 5),
        when_skip("x", 6),
        done,
        gate("b", "a", 10),
    ]);
    assert_eq!(view.skipped_upstream("b"), Some("a"));
    // Decided as the gate closes: a later failure leaves `b` a skip, and keeps
    // `c`, whose gate closed after it, a block that names what `b` reads as.
    let view = fold(&[
        when_skip("a", 5),
        gate("b", "a", 10),
        failed("x", 11),
        gate("c", "b", 15),
    ]);
    assert_eq!(view.skipped_upstream("b"), Some("a"));
    assert_eq!(view.skipped_upstream("c"), None);
    let line = row(&view, UNICODE, "c");
    assert!(
        line.starts_with("  ⊘  c")
            && line.contains("blocked · b settled skipped · no binding here admits that"),
        "{line}"
    );
    assert_eq!(view.cancelled_count(), 1, "the meter counts `c` only");
    // A task that failed and then ran to its end is no trouble any more.
    let rerun = demo::bare_event(EventKind::TaskCompleted, 7).with_field(field("task", "x"));
    let view = fold(&[when_skip("a", 5), failed("x", 6), rerun, gate("b", "a", 10)]);
    assert_eq!(view.skipped_upstream("b"), Some("a"));
}
