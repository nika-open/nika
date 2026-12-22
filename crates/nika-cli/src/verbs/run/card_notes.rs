// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The card's short notes that need more than the folded view: what its
//! counts leave out ([`beside_the_counts`]) and the answer a run without
//! `outputs:` still gives, the model's last word ([`answer`]) or the end of
//! what a program printed ([`end_of_print`]). Each note is there only when
//! it has something to say; a plain run keeps its card.

use std::collections::BTreeSet;

use nika_runtime::{RunOutcome, TaskRecord, TaskStatus, TerminalCause, WriteOrigin, WriteOrigins};
use nika_schema::raw::{RawAction, RawInvokeTarget, RawTask, RawWorkflow};

use super::trace_home::Recorded;
use crate::RunView;
use crate::display::render::{clip_escaped, escape_controls, middle_cut};
use crate::display::{fruit, shape};

/// Most tasks named for a retry that was not made; the others are counted.
const RETRY_ROWS: usize = 3;

/// The spec's code for a task that reached its own `timeout:`.
const OWN_TIMEOUT: &str = "NIKA-TIMEOUT-001";

/// Most lines shown of what an `exec` task printed: its last ones.
const PRINTED_LINES: usize = 3;

/// Widest a printed line grows (characters), inside the card's inner width.
const PRINTED_CELLS: usize = 48;

/// What stands before each line a program printed, so that it reads as the program's.
const PRINTED_MARK: &str = "│";

/// Widest one note grows before it takes a second row (characters).
const NOTE_CELLS: usize = 52;

/// Widest a task's name grows in a note before its middle is cut.
pub(super) const NAME_CELLS: usize = 20;

/// Widest the `said` quote grows (display cells) — fits the verdict
/// card's inner width beside its `said ` label.
const SAID_CELLS: usize = 46;

/// What the card's counts leave out: why a declared retry was not made (#1603), and that the
/// token count is the run's own when it ran child workflows (#2413).
pub(super) fn beside_the_counts(
    wf: &RawWorkflow,
    outcome: &RunOutcome,
    view: &RunView,
) -> Vec<String> {
    let ran = |task: &RawTask| outcome.records.get(&task.id.value);
    let mut unretried: Vec<Vec<String>> = (wf.tasks.iter())
        .filter_map(|task| not_retried(&task.value, ran(&task.value)?, view.retries == 0))
        .collect();
    let more = unretried.len().saturating_sub(RETRY_ROWS);
    unretried.truncate(RETRY_ROWS);
    let mut notes = unretried.concat();
    if more > 0 {
        notes.push(format!("… +{more} more not tried again"));
    }
    let child = |task: &RawTask| {
        matches!(&task.action, RawAction::Invoke(call)
            if matches!(call.target, RawInvokeTarget::Workflow(_)))
            && ran(task).is_some_and(|record| {
                matches!(record.status, TaskStatus::Success | TaskStatus::Failure)
            })
    };
    if view.token_samples.iter().any(|tokens| *tokens > 0)
        && wf.tasks.iter().any(|task| child(&task.value))
    {
        notes.push("tokens of this run only, child runs not counted".to_owned());
    }
    notes
}

/// Why `task`'s declared `retry:` did not fire, when the failure is not one it retries: an error
/// that is not temporary, a code `on_codes:` does not list, or the task's own `timeout:`, which
/// bounds every try. `None` when a retry was made, when the task did not fail, and when the
/// failure card already says that its time ran out.
/// `unretried`: the run made no retry at all, so a record that keeps no attempt count had one.
fn not_retried(task: &RawTask, record: &TaskRecord, unretried: bool) -> Option<Vec<String>> {
    let retry = &task.retry.as_ref()?.value;
    let error = record.error.as_ref().or(record.recovered_from.as_ref())?;
    let attempts = record.attempts.or(unretried.then_some(1))?;
    if attempts > 1 || retry.max_attempts < 2 || record.cause == TerminalCause::Timeout {
        return None;
    }
    let why = if error.code == OWN_TIMEOUT {
        // A recovered or skipped task keeps the code of its timeout, never its cause.
        let limit = (task.timeout.as_ref()).map_or("time".to_owned(), |t| format!("{:?}", t.value));
        format!("stopped at its own {limit} limit")
    } else if retry.on_codes.is_empty() {
        (!error.transient).then(|| "the error is not temporary".to_owned())?
    } else {
        (!retry.on_codes.contains(&error.code)).then(|| {
            let code = middle_cut(&error.code, NAME_CELLS + 2);
            format!("`on_codes:` does not list {code}")
        })?
    };
    let name = middle_cut(&task.id.value, NAME_CELLS);
    let whole = format!("{name} not tried again: {why}");
    Some(if whole.chars().count() <= NOTE_CELLS {
        vec![whole]
    } else {
        vec![format!("{name} not tried again:"), format!("  {why}")]
    })
}

/// The files this run wrote over one that already stood there (#2573), by the ledger its write
/// builtins keep of what the first write of each path found. An image builtin keeps none.
pub(super) fn written_over(view: &RunView, origins: &WriteOrigins) -> BTreeSet<String> {
    (fruit::written_files(view).into_iter())
        .map(|file| file.path)
        .filter(|path| matches!(origins.origin(path), Some(WriteOrigin::Existed { .. })))
        .collect()
}

/// The answer SEEN, not narrated, bounded by the shape law (head only, never a data dump;
/// ADR-099 §1 already guarantees no secret can reach the stream this reads): the model's last
/// word.
///
/// A CUT answer teaches the zero-arg door to the whole of it (gauntlet wave 2 · Marta: the card
/// truncated the said and pointed at a raw .ndjson path). Zero-arg on purpose: it auto-selects
/// the workspace's latest trace. ONLY where the run recorded one: `examples run` stages to a
/// temp file with its journal deliberately off, and the taught door failed exit 3 in the exact
/// context where it was taught (Elliot · wave 3).
pub(super) fn answer(view: &RunView, recorded: Recorded<'_>) -> Vec<String> {
    let Some((_task, text)) = fruit::last_said(view) else {
        return Vec::new();
    };
    let Some(quote) = shape::summarize(text, SAID_CELLS) else {
        return Vec::new();
    };
    let cut =
        shape::summarize(text, usize::MAX).is_some_and(|full| full.chars().count() > SAID_CELLS);
    let mut notes = vec![format!("said {quote}")];
    notes.extend(whole_door(cut, recorded));
    notes
}

/// The door to the whole of an answer the card cut, where the run recorded one.
fn whole_door(cut: bool, recorded: Recorded<'_>) -> Option<String> {
    match recorded {
        Recorded::Here if cut => Some("see it whole: nika trace outputs".to_owned()),
        Recorded::In(_) if cut => {
            Some("from that project, see it whole: nika trace outputs".to_owned())
        }
        _ => None,
    }
}

/// The answer of a run whose file declares no `outputs:` and that asked no model: the end of
/// what its last `exec` task printed (#1249), under the task's name. Nothing on a run that
/// failed: those lines are another task's, and would read as the words of the one that failed.
pub(super) fn end_of_print(view: &RunView, recorded: Recorded<'_>) -> Vec<String> {
    if (view.verdict == Some(false) && !view.cancelled) || fruit::last_said(view).is_some() {
        return Vec::new();
    }
    let Some((task, text)) = fruit::last_printed(view) else {
        return Vec::new();
    };
    let (mut notes, cut) = printed(task, &text);
    notes.extend(whole_door(cut, recorded));
    notes
}

/// The last [`PRINTED_LINES`] lines with content of the `text` that `task` printed, each escaped,
/// cut and marked as printed, under a line that counts them; and whether something was left out.
fn printed(task: &str, text: &str) -> (Vec<String>, bool) {
    let lines: Vec<&str> = (text.lines().map(str::trim_end))
        .filter(|line| !line.is_empty())
        .collect();
    let shown = &lines[lines.len().saturating_sub(PRINTED_LINES)..];
    let mut cut = shown.len() < lines.len();
    let task = middle_cut(task, NAME_CELLS);
    let head = if cut {
        let (last, all) = (shown.len(), lines.len());
        format!("{task} printed, last {last} of {all} lines:")
    } else {
        format!("{task} printed:")
    };
    let mut notes = vec![head];
    for line in shown {
        let line = escape_controls(line);
        let kept = clip_escaped(&line, PRINTED_CELLS);
        let mark = if kept.len() < line.len() { "…" } else { "" };
        cut |= !mark.is_empty();
        notes.push(format!("  {PRINTED_MARK} {kept}{mark}"));
    }
    (notes, cut)
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic)]
mod tests {
    use nika_runtime::TaskErrorRecord;

    use super::*;

    fn task(yaml: &str) -> RawTask {
        let source =
            format!("nika: notes\ntasks:\n  fetch:\n{yaml}    exec: {{ command: [\"true\"] }}\n");
        let wf = nika_schema::parse(
            &source,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses");
        wf.tasks[0].value.clone()
    }

    fn failed(transient: bool, attempts: Option<u32>) -> TaskRecord {
        let mut record = TaskRecord::unran(TaskStatus::Failure, TerminalCause::VerbError);
        record.error = Some(TaskErrorRecord::new(
            "NIKA-BUILTIN-FETCH-001",
            "HTTP 403",
            transient,
        ));
        record.attempts = attempts;
        record
    }

    /// #1603 · a declared retry that was not made says why, in one short sentence; a retry that
    /// was made, a timeout and a task that declares none say nothing.
    #[test]
    fn a_retry_that_was_not_made_says_why() {
        let plain = task("    retry: { max_attempts: 3 }\n");
        let listed = task("    retry: { max_attempts: 3, on_codes: [NIKA-EXEC-001] }\n");
        let once = |task: &RawTask, record: &TaskRecord| not_retried(task, record, false);
        assert_eq!(
            once(&plain, &failed(false, Some(1))),
            Some(vec![
                "fetch not tried again: the error is not temporary".to_owned()
            ])
        );
        // A sentence too long for one row takes two, and keeps every word.
        assert_eq!(
            once(&listed, &failed(true, Some(1))),
            Some(vec![
                "fetch not tried again:".to_owned(),
                "  `on_codes:` does not list NIKA-BUILTIN-FETCH-001".to_owned(),
            ])
        );
        // A retry fired, or the failure is one it retries (a destructive tool, a seat's limit).
        assert_eq!(once(&plain, &failed(false, Some(2))), None);
        assert_eq!(once(&plain, &failed(true, Some(1))), None);
        assert_eq!(once(&task(""), &failed(false, Some(1))), None);
        let mut timed_out = failed(false, Some(1));
        timed_out.cause = TerminalCause::Timeout;
        assert_eq!(once(&plain, &timed_out), None);
        // A skip keeps no attempt count: said only when the run retried nothing.
        assert_eq!(once(&plain, &failed(false, None)), None);
        assert!(not_retried(&plain, &failed(false, None), true).is_some());
        // A recovered task keeps the failure it repaired.
        let mut recovered = TaskRecord::unran(TaskStatus::Success, TerminalCause::Recovered);
        recovered.recovered_from = failed(false, Some(1)).error;
        recovered.attempts = Some(1);
        assert!(once(&plain, &recovered).is_some());
        // A name is whole, or its cut is seen.
        let named = |name: &str| {
            let mut task = plain.clone();
            task.id.value = name.to_owned();
            once(&task, &failed(false, Some(1))).expect("said")
        };
        assert_eq!(
            named("fetch_invoice_lines"),
            [
                "fetch_invoice_lines not tried again:",
                "  the error is not temporary"
            ]
        );
        assert_eq!(
            named("a_very_long_task_name_indeed")[0],
            "a_very_lon…me_indeed not tried again:"
        );
    }

    /// #1603 · a task that reached its own `timeout:` and was recovered or skipped keeps the code
    /// of it: the row names the limit, and never calls it an error of the task.
    #[test]
    fn a_task_stopped_at_its_own_limit_says_so() {
        let over = |yaml: &str, status: TaskStatus, cause: TerminalCause| {
            let mut record = TaskRecord::unran(status, cause);
            let error = Some(TaskErrorRecord::new("NIKA-TIMEOUT-001", "over", false));
            if cause == TerminalCause::Recovered {
                record.recovered_from = error;
            } else {
                record.error = error;
            }
            not_retried(&task(yaml), &record, true)
        };
        let plain = "    retry: { max_attempts: 3 }\n    timeout: 30s\n";
        let listed =
            "    retry: { max_attempts: 3, on_codes: [NIKA-EXEC-001] }\n    timeout: 30s\n";
        for (status, cause) in [
            (TaskStatus::Success, TerminalCause::Recovered),
            (TaskStatus::Skipped, TerminalCause::ErrorSkip),
        ] {
            for yaml in [plain, listed] {
                assert_eq!(
                    over(yaml, status, cause),
                    Some(vec![
                        "fetch not tried again: stopped at its own 30s limit".to_owned()
                    ])
                );
            }
        }
        // The failure card of a task that ended there already says it.
        assert_eq!(
            over(plain, TaskStatus::Failure, TerminalCause::Timeout),
            None
        );
    }

    /// #1249 · the end of what a program printed: a few lines, escaped, each cut to the card.
    #[test]
    fn the_end_of_a_printed_text_is_bounded_and_escaped() {
        assert_eq!(
            printed("greet", "hello\n"),
            (
                vec!["greet printed:".to_owned(), "  │ hello".to_owned()],
                false
            )
        );
        let (rows, cut) = printed("greet", "one\n\ntwo\nthree \u{1b}[31m\nfour\n\n");
        assert_eq!(
            rows,
            [
                "greet printed, last 3 of 4 lines:",
                "  │ two",
                "  │ three \\u{1b}[31m",
                "  │ four",
            ]
        );
        assert!(cut);
        let (rows, cut) = printed("greet", &"x".repeat(400));
        assert_eq!(rows.len(), 2);
        assert!(
            rows[1].ends_with('…') && rows[1].chars().count() <= 54,
            "{rows:?}"
        );
        assert!(cut);
    }
}
