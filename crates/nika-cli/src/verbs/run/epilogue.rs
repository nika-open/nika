// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The run's LAST WORDS — the human final frame (flow epilogue · resume
//! summary) + the machine envelopes (`{"error":…}` · `{"paused":…}` ·
//! the `outputs:` line) — one seam, so display features land here,
//! never in the driver (`mod.rs` composes and drives; this module
//! speaks the ending).

// The epilogue IS a printing surface (the same sanctioned exemption the
// parent module carries): the render is the run's final frame, it
// cannot be deferred to a `VerbOutput`.
#![allow(clippy::disallowed_macros, clippy::print_stdout, clippy::print_stderr)]

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

pub(super) use nika_cli_host::run_protocol::{
    emit_diagnostic, envelope_message, error_envelope_line, outputs_json_line, outputs_note,
    paused_envelope_line, resume_carry, resume_hint_line,
};
use nika_runtime::{AnswerUnused, RunOutcome, TaskErrorRecord, TaskStatus, TerminalCause};

use super::card_notes;
use super::trace_home::Recorded;
use crate::Theme;
use crate::display::render;
use crate::verbs::exit;
use nika_dap::resume;

/// The run's closing notes. The `--resume` summary (`resumed · N skipped ·
/// M ran live`) is printed ONLY when a resume was requested (a fresh run's
/// surfaces stay byte-identical): machine modes route it to stderr (stdout
/// is the contract surface), human modes print it under the final frame.
/// Then every `--answer` the run did not use is named, on stderr.
pub(super) fn print_resume_summary(outcome: &RunOutcome, resumed: bool, to_stderr: bool) {
    if resumed {
        let ran_live = outcome
            .records
            .values()
            .filter(|r| r.started_at.is_some())
            .count();
        let line = resume::summary_line(outcome.cache_hits.len(), ran_live);
        if to_stderr {
            eprintln!("{line}");
        } else {
            println!("\n  {line}");
        }
    }
    say_unused_answers(outcome);
}

/// One stderr line per `--answer` the run was given and did not use (#1959):
/// its gate did not ask. A note at the end of the run, never a verdict: the
/// exit code is the run's own.
fn say_unused_answers(outcome: &RunOutcome) {
    for (task, why) in &outcome.unused_answers {
        let line = unused_answer_line(task, *why, outcome.paused.is_some());
        eprintln!("nika run: {line}");
    }
}

/// What is said of one unused `--answer`: its task, and why its gate did
/// not ask. `paused` tells a run that paused before the task from one that
/// ended before it.
fn unused_answer_line(task: &str, why: AnswerUnused, paused: bool) -> String {
    let because = match why {
        AnswerUnused::WhenClosed => "its when: closed, so the gate did not ask",
        AnswerUnused::Skipped => "its task was skipped, so the gate did not ask",
        _ if paused => "the run paused before reaching it",
        _ => "the run ended before reaching it",
    };
    format!("--answer {task} was not used: {because}")
}

/// The TTY final-frame epilogue: the post-run waterfall (real durations ·
/// real overlap · pure fold of the run's own event stream) then the
/// shareable verdict card with the caller's `notes`, closed by the explore
/// line when the run has one.
pub(super) fn print_flow_epilogue(
    view: &crate::RunView,
    theme: Theme,
    notes: &[String],
    explore: Option<&str>,
) {
    for line in crate::display::flow::waterfall(view, &theme) {
        println!("{line}");
    }
    for line in crate::display::flow::verdict_card(view, &theme, notes) {
        println!("{line}");
    }
    if let Some(hint) = explore {
        println!("  {hint}");
    }
}

/// The explore teaching line BOTH faces close with (#1244 · the pipe
/// withheld the one line that teaches the machine surfaces): the command
/// that opens the `trace` this run just wrote (#2548), so the reader never
/// runs the workflow again to look at it. A run that kept no trace keeps
/// the two-step that records one. The path is CLICKABLE on link-capable
/// terminals (OSC-8 · file://). `None` in a `nika try` rehearsal (C12 ·
/// UX-3): its room is discarded when the verb returns, so a command naming
/// the staged file could never run; the try verb closes with its own line.
pub(super) fn explore_hint_line(
    theme: Theme,
    file: &str,
    trace: Option<&std::path::Path>,
) -> Option<String> {
    if super::example::try_rehearsal_slug(file).is_some() {
        return None;
    }
    let command = if let Some(trace) = trace {
        let trace = path_word(theme, &trace.to_string_lossy());
        format!("nika trace outputs {trace}")
    } else {
        let file = path_word(theme, file);
        format!("nika run {file} --json > run.ndjson · nika trace outputs run.ndjson")
    };
    Some(crate::display::vocab::hint(theme, "explore", &command))
}

/// `path` as one word a shell reads back: a link where the terminal has them, quoted (and then
/// plain) where a bare word would split.
fn path_word(theme: Theme, path: &str) -> String {
    match nika_cli_host::output::sh_word(path) {
        std::borrow::Cow::Borrowed(word) => crate::verbs::linked_path(theme, word),
        std::borrow::Cow::Owned(quoted) => quoted,
    }
}

/// The FRUIT block (A-2 · user gauntlet 2026-07-31 · "the run wrote
/// `output.md` — and never said so"): `wrote <path> (<size>)` per file
/// the view's write rows materialized + the model's last word, bounded.
/// Byte sizes are stat'd HERE — the one I/O the display crate refuses —
/// and a path that stat fails (deleted since · sandbox) simply drops
/// its size cell, never the line: the fruit is the run's claim, the
/// size is today's disk.
///
/// `stood`: the paths the run wrote over a file that was already there
/// ([`card_notes::written_over`]); a rehearsal names those as replaced.
///
/// A trace kept in another project is named by its folder, and the zero-arg
/// trace verbs are taught from there: from here they read this folder's.
pub(super) fn fruit_notes<'a>(
    view: &crate::RunView,
    recorded: impl Into<Recorded<'a>>,
    try_slug: Option<&str>,
    stood: &BTreeSet<String>,
) -> Vec<String> {
    use crate::display::fruit;
    let recorded = recorded.into();
    let mut notes = Vec::new();
    if let Some(slug) = try_slug {
        // C12 · UX-3: the try sandbox discards the room. Naming a path
        // that will not exist after the verb returns is the lie.
        if !fruit::written_files(view).is_empty() {
            notes.push("rehearsal · file not kept".to_owned());
        }
        // The room's stem folds a nested slug's `/` (`snippets-weekly-radar`);
        // the card names the slug `nika try` takes back.
        let slug = super::example::try_command_slug(slug).unwrap_or_else(|| slug.to_owned());
        notes.push(super::example::try_own_file_line(&slug));
    } else {
        let size = |path: &str| {
            let size = std::fs::metadata(path).ok()?.len();
            usize::try_from(size).ok()
        };
        notes.extend(fruit::file_notes(view, size, stood));
        if recorded != Recorded::No {
            // The trace is the one engine file this run is known to have
            // written when the frame prints. Nothing else under `.nika/`
            // is named here: a folder that exists says nothing about this
            // run (`.nika/quarantine` stays from an earlier failed run),
            // and the teardown that quarantines runs after the frame and
            // says on stderr what it moved (`teardown::say_quarantine`).
            // #1651 · the card taught `trace outputs` and never the proof.
            // Zero-arg, the verb judges the workspace's latest trace (this
            // run's) and prints the head the `trace:` line names.
            if let Recorded::In(folder) = recorded {
                let folder = folder.to_string_lossy();
                let folder = crate::display::render::escape_controls(&folder);
                notes.push(format!("wrote {folder}"));
                notes.push(format!("from that project, {VERIFY_NOTE}"));
            } else {
                notes.push("wrote .nika/traces".to_owned());
                notes.push(VERIFY_NOTE.to_owned());
            }
        }
    }
    notes.extend(card_notes::answer(view, recorded));
    notes
}

/// Most `outputs:` keys the human close previews (#2414); the others are
/// counted.
const OUTPUT_ROWS: usize = 5;

/// Widest a preview row grows (characters): inside the verdict card's inner
/// width, so the card never cuts the size a cut value keeps.
const OUTPUT_ROW_CELLS: usize = 52;

/// Widest a key grows in its column before its middle is cut.
const OUTPUT_KEY_CELLS: usize = 16;

/// Widest a line grows under the row of the output it explains, inside [`OUTPUT_ROW_CELLS`].
const OUTPUT_WHY_CELLS: usize = 48;

/// Longest reference a missing output names whole; past it, its two ends.
const REFERENCE_CELLS: usize = 5 * OUTPUT_WHY_CELLS;

/// Most rows given to what a value does have.
const HAS_ROWS: usize = 3;

/// The workflow's answer on the human close (#2414): `outputs:`, then one row
/// per key, sorted, its value previewed by [`output_preview`]. Past
/// [`OUTPUT_ROWS`] keys the rest are counted, with the door to them all when
/// the run recorded a trace. An output with no value of its own says why
/// (`gaps`). Empty when the run resolved no output and none is missing. No
/// secret reaches these rows: a tainted value reaching `outputs:` is refused
/// (NIKA-SEC-007).
pub(super) fn output_previews(
    outputs: &BTreeMap<String, Value>,
    gaps: &OutputGaps,
    trace_recorded: bool,
) -> Vec<String> {
    // An output its skipped task left out of the result has its row beside the null ones.
    let keys: BTreeSet<&String> = outputs.keys().chain(gaps.unmade.keys()).collect();
    if keys.is_empty() && gaps.unresolved.is_empty() {
        return Vec::new();
    }
    let missing = gaps.unresolved.keys().take(OUTPUT_ROWS);
    let width = (keys.iter().copied().take(OUTPUT_ROWS).chain(missing))
        .map(|key| output_label(key).chars().count())
        .max()
        .unwrap_or(0);
    let cells = OUTPUT_ROW_CELLS.saturating_sub(width + 4);
    let mut notes = vec!["outputs:".to_owned()];
    for key in keys.iter().copied().take(OUTPUT_ROWS) {
        match (gaps.unmade.get(key), outputs.get(key)) {
            (Some((task, why)), _) => {
                let task = render::middle_cut(task, card_notes::NAME_CELLS);
                let why = [format!("task {task} {why}")];
                notes.extend(gap_rows((key, width), "none", &why));
            }
            (None, Some(value)) => notes.push(format!(
                "  {:<width$}  {}",
                output_label(key),
                output_preview(value, cells)
            )),
            (None, None) => {}
        }
    }
    let more = keys.len().saturating_sub(OUTPUT_ROWS);
    if more > 0 {
        let door = if trace_recorded {
            " · nika trace outputs"
        } else {
            ""
        };
        notes.push(format!("  … +{more} more{door}"));
    }
    notes.extend(gaps.unresolved_rows(width));
    notes
}

/// The rows of an output that has no value: its name with what it is (`state`), then why, line by
/// line. Beside the name when every line fits there; else under it, each line whole, so that a
/// long name hides neither the state nor the reference to correct.
fn gap_rows((key, width): (&str, usize), state: &str, why: &[String]) -> Vec<String> {
    let label = output_label(key);
    let cells = OUTPUT_ROW_CELLS.saturating_sub(width + 4);
    let mut beside: Vec<String> = why.to_vec();
    if let Some(first) = beside.first_mut() {
        *first = format!("{state} · {first}");
    }
    if beside.iter().all(|line| line.chars().count() <= cells) {
        return (beside.iter().enumerate())
            .map(|(at, line)| {
                let label = if at == 0 { label.as_str() } else { "" };
                format!("  {label:<width$}  {line}")
            })
            .collect();
    }
    let under = (why.iter())
        .flat_map(|line| render::wrapped(line, OUTPUT_WHY_CELLS))
        .map(|line| format!("    {line}"));
    std::iter::once(format!("  {label:<width$}  {state}"))
        .chain(under)
        .collect()
}

/// The declared outputs a run left with no value of its own, and why.
#[derive(Debug, Default)]
pub(super) struct OutputGaps {
    /// A task the output reads was skipped or cancelled (#2256): that task, and what became of it.
    unmade: BTreeMap<String, (String, &'static str)>,
    /// Every task settled well and the reference names what is not there (#2557).
    unresolved: BTreeMap<String, TaskErrorRecord>,
}

impl OutputGaps {
    /// The gaps of `outcome`: a null output whose task was skipped, which a reader cannot tell
    /// from a task that answered null, and on a run that succeeded an output left out of the
    /// result. `scoped`: under `--task` the outputs are the tasks' own results, keyed by task.
    pub(super) fn of(
        wf: &nika_schema::raw::RawWorkflow,
        outcome: &RunOutcome,
        scoped: bool,
    ) -> Self {
        let unmade = |task: &str| {
            let record = outcome.records.get(task)?;
            // The card reads a skip that spread to this task as a skip, and its record says
            // cancelled: it never started, whichever word names it.
            let why = match (record.status, record.cause) {
                (TaskStatus::Skipped, _) => "was skipped",
                (TaskStatus::Cancelled, TerminalCause::Upstream) => "did not run",
                (TaskStatus::Cancelled, _) => "was cancelled",
                _ => return None,
            };
            Some((task.to_owned(), why))
        };
        if scoped {
            let unmade = (outcome.outputs.iter())
                .filter(|(_, value)| value.is_null())
                .filter_map(|(task, _)| Some((task.clone(), unmade(task)?)))
                .collect();
            return Self {
                unmade,
                ..Self::default()
            };
        }
        let mut gaps = Self::default();
        for (name, decl) in &wf.outputs {
            let (key, unresolved) = (&name.value, outcome.unresolved_outputs.get(&name.value));
            let null = outcome.outputs.get(key).is_some_and(Value::is_null);
            if !null && unresolved.is_none() {
                continue;
            }
            // A reference that does not resolve is that of a task it reads. A null may be the
            // answer of any of them, so a skipped one is named only when none of them answered.
            let reference = (unresolved.and_then(reference_of)).filter(|r| !r.contains("${{"));
            let reads = reference.map_or_else(
                || reads_of(&decl.value().value),
                |reference| reads_of(&format!("${{{{ {reference} }}}}")),
            );
            let whys: Vec<_> = reads.iter().map(|task| unmade(task)).collect();
            let named = unresolved.is_some() || whys.iter().all(Option::is_some);
            if let Some(why) = whys.into_iter().flatten().next().filter(|_| named) {
                gaps.unmade.insert(key.clone(), why);
            } else if let Some(why) = unresolved {
                gaps.unresolved.insert(key.clone(), why.clone());
            }
        }
        gaps
    }

    /// `--output json` · one stderr line per output whose task was skipped or cancelled. The
    /// object on stdout keeps its shape.
    pub(super) fn say_unmade(&self) {
        use crate::display::render::escape_controls;
        for (key, (task, why)) in &self.unmade {
            let (key, task) = (escape_controls(key), escape_controls(task));
            eprintln!("nika run: output `{key}` has no value: its task `{task}` {why}");
        }
    }

    /// One stderr line per output that did not resolve, for a close whose card lists none.
    pub(super) fn say_unresolved(&self) {
        use crate::display::render::escape_controls;
        for (key, why) in &self.unresolved {
            let (key, message) = (escape_controls(key), escape_controls(&why.message));
            eprintln!("nika run: output `{key}` is missing: {message}");
        }
    }

    /// The card's rows for the outputs that did not resolve, at most [`OUTPUT_ROWS`]: the
    /// reference, then what the value it stops in does have.
    fn unresolved_rows(&self, width: usize) -> Vec<String> {
        use crate::display::render::{clip_escaped, escape_controls};
        let mut rows = Vec::new();
        for (key, why) in self.unresolved.iter().take(OUTPUT_ROWS) {
            // The message is one sentence in two halves; the card gives each its row.
            let has = (why.message.split_once(": ")).map_or(why.message.as_str(), |(_, has)| has);
            let whole = escape_controls(has);
            let mut has = clip_escaped(&whole, HAS_ROWS * OUTPUT_WHY_CELLS - 1).to_owned();
            if has.len() < whole.len() {
                has.push('…');
            }
            let mut said: Vec<String> = (reference_of(why).iter())
                .map(|reference| render::middle_cut(reference, REFERENCE_CELLS))
                .collect();
            said.push(has);
            rows.extend(gap_rows((key, width), "missing", &said));
        }
        let more = self.unresolved.len().saturating_sub(OUTPUT_ROWS);
        if more > 0 {
            rows.push(format!("  … +{more} more missing"));
        }
        rows
    }
}

/// The reference that did not resolve, as the run names it.
fn reference_of(why: &TaskErrorRecord) -> Option<&str> {
    why.details.as_ref()?.get("reference")?.as_str()
}

/// The tasks `template` reads.
fn reads_of(template: &str) -> Vec<String> {
    let mut reads = Vec::new();
    let template = Value::String(template.to_owned());
    nika_check::analyzer::edges::task_refs_in_value(&template, &mut reads);
    reads.into_iter().map(|(task, _)| task).collect()
}

/// An output's name in its column, escaped, a long one cut in its middle.
fn output_label(key: &str) -> String {
    render::middle_cut(key, OUTPUT_KEY_CELLS)
}

/// One output value in at most `cells` characters: a string quoted, its line
/// breaks folded, a number, a boolean or null as written, a list or an object
/// as compact JSON. A longer value is cut and keeps its size in bytes, so the
/// reader knows how much the cut left out. Every character a terminal would
/// act on is written as its code point (#2050), and a cut keeps an escape
/// whole or drops it (#2058).
fn output_preview(value: &Value, cells: usize) -> String {
    use crate::display::shape;
    let (text, bytes, quoted) = match value {
        Value::String(s) => (
            format!(
                "\"{}\"",
                render::escape_controls(&s.replace(['\n', '\r'], " "))
            ),
            s.len(),
            true,
        ),
        other => {
            let json = other.to_string();
            (
                render::escape_controls(&json).into_owned(),
                json.len(),
                false,
            )
        }
    };
    if text.chars().count() <= cells {
        return text;
    }
    let size = format!(" ({})", shape::fmt_bytes(bytes));
    let keep = cells.saturating_sub(size.chars().count() + 1 + usize::from(quoted));
    let mut cut = render::clip_escaped(&text, keep).to_owned();
    cut.push('…');
    if quoted {
        cut.push('"');
    }
    cut.push_str(&size);
    cut
}

/// The verify door on a recorded run's card (#1651) — short enough that
/// the card never widens for it.
const VERIFY_NOTE: &str = "verify it: nika trace verify";

/// `--task` (#1588): the scoped tasks' own results, keyed by id — the
/// export the cut left empty (declared `outputs:` may read unscoped tasks).
pub(super) fn scoped_outputs(outcome: &RunOutcome) -> BTreeMap<String, Value> {
    outcome
        .records
        .iter()
        .map(|(id, record)| (id.clone(), record.output.clone()))
        .collect()
}

/// Frame an existing Check verdict for `run --json` without changing its
/// findings or re-checking the workflow. `check --json` remains a document;
/// each object on the run stream must occupy exactly one line (#1650).
pub(super) fn emit_check_refusal(text: &str) {
    match serde_json::from_str::<Value>(text) {
        Ok(value @ Value::Object(_)) => println!("{value}"),
        // Rendering may itself return an environment diagnostic. Keep that
        // refusal machine-readable too; never emit a teaching-line dialect.
        _ => println!("{}", error_envelope_line(envelope_message(text))),
    }
}

/// Said when a run's gate refused a file whose rendered check passed: the run cannot start,
/// and an exit 0 would read as a run that happened (#2371).
pub(super) const GATE_WITHOUT_FINDING: &str = "refused: the run's gate found a finding the check \
     above does not show, so nothing ran; please report it with `nika check <file> --json`";

/// Said when a run would exit 0 though the runtime never drove it, and nothing before said
/// why (#2450): exit 0 belongs to a run that settled.
pub(super) const UNSETTLED: &str = "system: this run ended before it started and no refusal \
     said why, so it exits 3, never 0; nothing ran; please report it with `nika check <file> \
     --json`";

/// The exit code of a refusal the clean gate rendered as a check report. A refusal never exits
/// 0: when the rendered check passed, the run says once why it did not start and exits with the
/// file-findings class.
pub(super) fn refusal_code(rendered: u8, machine: bool) -> u8 {
    if rendered != exit::OK {
        return rendered;
    }
    say_typed_refusal("run_gate_divergence", GATE_WITHOUT_FINDING, machine);
    exit::FILE
}

/// Print the machine failure envelope when in `--output json` mode (the
/// ENV-class exits inside `run` share this one seam).
pub(super) fn emit_error_envelope(message: &str, output_json: bool) {
    if output_json {
        println!("{}", error_envelope_line(message));
    }
}

/// The ENV-class refusal surface — the message rides stderr + the machine
/// error envelope (one voice for every pre-run refusal).
pub(super) fn env_refusal(message: &str, output_json: bool) -> u8 {
    eprintln!("nika run: {message}");
    emit_error_envelope(message, output_json);
    exit::ENV
}

/// Say a refusal on stderr and, on the machine face, envelope it with its
/// typed code (#2287): the code is never read back from the sentence. The
/// caller returns the refusal's exit class.
pub(super) fn say_typed_refusal(code: &str, message: &str, machine: bool) {
    eprintln!("nika run: {message}");
    if machine {
        println!("{}", typed_envelope_line(code, message));
    }
}

/// The one JSON line of a refusal with its typed code.
pub(super) fn typed_envelope_line(code: &str, message: &str) -> String {
    serde_json::json!({"error": {"code": code, "message": message}}).to_string()
}

/// [`say_typed_refusal`] with the steps that clear it beside the code (#2424), in the shape
/// `check --json` gives them, so an agent hands one on without reading the sentence.
pub(super) fn typed_refusal_with_actions(
    code: &str,
    message: &str,
    actions: Vec<Value>,
    machine: bool,
) -> u8 {
    eprintln!("nika run: {message}");
    if machine {
        let mut error = serde_json::json!({"code": code, "message": message});
        if !actions.is_empty() {
            error["actions"] = Value::Array(actions);
        }
        println!("{}", serde_json::json!({ "error": error }));
    }
    exit::ENV
}

/// An input-admission refusal with its typed code, never extracted from prose.
pub(super) fn typed_env_refusal(code: &str, message: &str, machine: bool) -> u8 {
    say_typed_refusal(code, message, machine);
    exit::ENV
}

/// A rendered diagnostic on the lanes [`emit_diagnostic`] uses, with its
/// typed code on the machine envelope (#2287: a workflow file that cannot be
/// read carried `"code": null`).
pub(super) fn typed_diagnostic(code: &str, text: &str, output_json: bool) {
    let text = text.strip_suffix('\n').unwrap_or(text);
    if output_json {
        eprintln!("{text}");
        println!(
            "{}",
            serde_json::json!({"error": {"code": code, "message": envelope_message(text)}})
        );
    } else {
        println!("{text}");
    }
}

/// The shell metacharacters that make a taught command unsafe to paste
/// (`|` pipes · `&` backgrounds · `;` chains · `<`/`>` redirect ·
/// backtick/`$()` substitute). The taught-line tests assert their
/// absence in the COMMAND part — a teaching surface that can be pasted
/// wrong is a teaching surface that will be.
#[cfg(test)]
pub(super) fn unsafe_to_paste(command: &str) -> Option<char> {
    // Everything after a ` · ` is prose beside the command, not part of it.
    let command = command.split(" · ").next().unwrap_or(command);
    let mut in_quotes = false;
    for c in command.chars() {
        if c == '"' || c == '\'' {
            in_quotes = !in_quotes;
        }
        if !in_quotes && matches!(c, '|' | '&' | ';' | '<' | '>' | '`' | '(' | ')') {
            return Some(c);
        }
    }
    None
}

/// R4 — the witness texts a failure card speaks (workflow detail +
/// row details), the input of the census-derived seat-escape gate
/// (`nika_cli_host::probe::print_seat_escape` — printed only when THIS
/// machine has a signed-in seat).
///
/// A seat failure reads `NIKA-INFER-001` like a missing credential, yet
/// the escape (a seat to pin) cannot change two of them, so their rows
/// are no witness:
/// - a turn a seat served and reported as failed (its record's class
///   `turn_failed`): a seat already ran the task;
/// - any seat failure when the file names its seat (`run.access.via`):
///   another seat is refused by that declaration, the same one changes
///   nothing.
///
/// Every other seat failure keeps its witness: a seat that was absent or
/// signed out (`unavailable`) served nothing, and another seat may. So
/// does a failure whose record names no class (an `agent:` seat pinned at
/// launch without a declaration): nothing typed says a seat served it.
pub(super) fn failure_witnesses<'v>(
    view: &'v crate::RunView,
    wf: &nika_schema::raw::RawWorkflow,
) -> Vec<&'v str> {
    // The selection that serves the row's task names its seat: its own `access.via`, else the
    // run's. Another seat is refused by that declaration, the same one changes nothing.
    let names_its_seat = |id: &str| {
        (wf.tasks.iter().map(|task| &task.value))
            .find(|task| task.id.value == id)
            .is_some_and(|task| {
                (nika_schema::selection::task_candidates(wf, task).iter())
                    .any(|asked| asked.via.is_some())
            })
    };
    let pin_cannot_change = |row: &crate::TaskRow| {
        row.seat_failure.as_deref() == Some("turn_failed")
            || (names_its_seat(&row.id) && row.access.as_deref() == Some("harness"))
    };
    view.workflow_detail
        .iter()
        .map(String::as_str)
        .chain(
            (view.rows().iter())
                .filter(|row| !pin_cannot_change(row))
                .map(|row| row.detail.as_str()),
        )
        .collect()
}

#[cfg(test)]
use nika_cli_host::run_protocol::first_nika_code;

/// The failure envelope for a run that EXECUTED and failed: the first
/// failed task row's detail (it carries the wire code), else the
/// workflow-level detail (run-end typed-output breaches), else a stable
/// fallback — stdout never goes silent on a machine consumer.
///
/// The `outputs:` the run settled ride beside the error (#2276), the same
/// map `--json` carries on its `workflow_failed` frame: a run that builds a
/// report and then fails on it gives both from one flag, and the exit
/// status tells the two endings apart. An output whose task did not finish
/// is absent; a run that settled none prints no `outputs` key.
pub(super) fn run_failure_envelope(
    view: &crate::RunView,
    outputs: &BTreeMap<String, Value>,
) -> String {
    let failed = view
        .rows()
        .iter()
        .find(|r| r.state == crate::TaskState::Failed);
    let message = match failed {
        Some(row) if row.detail.is_empty() => format!("task `{}` failed", row.id),
        Some(row) => format!("task `{}` failed — {}", row.id, row.detail),
        None => view
            .workflow_detail
            .clone()
            .unwrap_or_else(|| "workflow failed".to_owned()),
    };
    let line = error_envelope_line(&message);
    if outputs.is_empty() {
        return escape_hidden_json(line);
    }
    match serde_json::from_str::<Value>(&line) {
        Ok(Value::Object(mut envelope)) => {
            envelope.insert("outputs".to_owned(), serde_json::json!(outputs));
            escape_hidden_json(Value::Object(envelope).to_string())
        }
        // The envelope line is always one object; were it not, it is printed as it is.
        _ => escape_hidden_json(line),
    }
}

/// Write DEL, the C1 controls and the format characters (a bidi override) in a JSON line as
/// `\uXXXX` (#2058). `serde_json` escapes only the C0 controls, and a failed task's detail is
/// run text: an exec's stderr reached the line with those raw. Serialized JSON holds none of
/// them outside a string, and the escape parses back to the same character, so the line stays
/// valid JSON with the same value.
fn escape_hidden_json(line: String) -> String {
    use std::fmt::Write as _;
    let hidden = |c: char| c.is_control() || nika_display::render::is_format_char(c);
    if !line.chars().any(hidden) {
        return line;
    }
    let mut out = String::with_capacity(line.len() + 16);
    for c in line.chars() {
        if hidden(c) {
            let mut units = [0u16; 2];
            for unit in c.encode_utf16(&mut units) {
                let _ = write!(out, "\\u{unit:04x}");
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::outputs_json_line;
    use serde_json::{Value, json};
    use std::collections::{BTreeMap, BTreeSet};

    /// The words for an `--answer` the run did not use, by reason (#1959).
    #[test]
    fn an_unused_answer_is_said_with_why_its_gate_did_not_ask() {
        use nika_runtime::AnswerUnused;
        let said = |why, paused| super::unused_answer_line("confirmer", why, paused);
        assert_eq!(
            said(AnswerUnused::WhenClosed, false),
            "--answer confirmer was not used: its when: closed, so the gate did not ask"
        );
        assert_eq!(
            said(AnswerUnused::Skipped, false),
            "--answer confirmer was not used: its task was skipped, so the gate did not ask"
        );
        assert_eq!(
            said(AnswerUnused::NotReached, false),
            "--answer confirmer was not used: the run ended before reaching it"
        );
        assert_eq!(
            said(AnswerUnused::NotReached, true),
            "--answer confirmer was not used: the run paused before reaching it"
        );
    }

    /// #2036 · 1,030 images saved by one agent task. The run card names three and its
    /// `+N` takes in the six saves past the view's bound of 1,024.
    #[test]
    fn the_run_card_counts_saved_images_past_the_bound() {
        use nika_types::resource::{KeyValue, Value as RValue};
        let field = |k: &str, v: &str| KeyValue::new(k, RValue::String(v.to_owned()));
        let mut view = crate::RunView::new();
        view.apply(
            &nika_cli_display_demo_bare(nika_event::EventKind::TaskStarted, 0)
                .with_field(field("task", "draw")),
        );
        for n in 0..1_030_u64 {
            let image = json!({"storage": "stored", "saved_path": format!("./out/i-{n}.jpg")});
            view.apply(
                &nika_cli_display_demo_bare(nika_event::EventKind::AgentImageObserved, 1 + n)
                    .with_field(field("task", "draw"))
                    .with_field(field("harness_image", &image.to_string())),
            );
        }
        view.apply(
            &nika_cli_display_demo_bare(nika_event::EventKind::TaskCompleted, 2_000)
                .with_field(field("task", "draw")),
        );
        let notes = super::fruit_notes(&view, false, None, &BTreeSet::new());
        assert_eq!(
            notes,
            [
                "wrote ./out/i-0.jpg",
                "wrote ./out/i-1.jpg",
                "wrote ./out/i-2.jpg",
                "… +1027 more files"
            ],
            "no file is on disk here, so no size cell"
        );
    }

    fn said_view(answer_json: &str) -> crate::RunView {
        use nika_types::resource::{KeyValue, Value as RValue};
        let mut view = crate::RunView::new();
        let mut started = nika_cli_display_demo_bare(nika_event::EventKind::TaskStarted, 0);
        started = started
            .with_field(KeyValue::new("task", RValue::String("think".to_owned())))
            .with_field(KeyValue::new(
                "note",
                RValue::String("infer · mock/echo".to_owned()),
            ));
        view.apply(&started);
        let mut done = nika_cli_display_demo_bare(nika_event::EventKind::TaskCompleted, 1);
        done = done
            .with_field(KeyValue::new("task", RValue::String("think".to_owned())))
            .with_field(KeyValue::new(
                "output",
                RValue::String(answer_json.to_owned()),
            ));
        view.apply(&done);
        view
    }

    fn nika_cli_display_demo_bare(kind: nika_event::EventKind, ms: u64) -> nika_event::Event {
        crate::display::demo::bare_event(kind, ms)
    }

    /// C12 · UX-3 on the explore line: a `nika try` room is discarded when
    /// the verb returns, so no line may name its staged file (0.123.0
    /// printed `nika run …/nika-try-01-hello/01-hello.nika`, gone by the
    /// time anyone could type it). A workspace run keeps its two-step.
    #[test]
    fn the_explore_line_never_names_a_discarded_try_room() {
        let plain = crate::Theme::new(false, false, false);
        assert_eq!(
            super::explore_hint_line(
                plain,
                "/tmp/nika-rehearsal-x/nika-try-01-hello/01-hello.nika",
                None
            ),
            None
        );
        let hint =
            super::explore_hint_line(plain, "hello.nika", None).expect("a workspace run explores");
        assert_eq!(
            hint,
            "explore: nika run hello.nika --json > run.ndjson · nika trace outputs run.ndjson"
        );
    }

    /// #2548 · a run that wrote its trace is explored by that trace, in one command that works
    /// when pasted: the two-step ran the workflow a second time to read what was already there.
    #[test]
    fn the_explore_line_opens_the_trace_the_run_wrote() {
        let plain = crate::Theme::new(false, false, false);
        let line = |trace: &str| {
            super::explore_hint_line(plain, "hello.nika", Some(std::path::Path::new(trace)))
                .expect("a workspace run explores")
        };
        assert_eq!(
            line(".nika/traces/2026-12-21-a1.ndjson"),
            "explore: nika trace outputs .nika/traces/2026-12-21-a1.ndjson"
        );
        assert_eq!(
            line("/work/my project/.nika/traces/a.ndjson"),
            "explore: nika trace outputs '/work/my project/.nika/traces/a.ndjson'"
        );
    }

    /// Wave 2 · Marta: a CUT `said` quote teaches the zero-arg door to
    /// the whole answer — a short word stays a quiet card (the teach
    /// line would be noise on a five-char answer).
    #[test]
    fn a_cut_said_teaches_the_trace_outputs_door() {
        let long = format!("\"{}\"", "a long answer ".repeat(12));
        let notes = super::fruit_notes(&said_view(&long), true, None, &BTreeSet::new());
        assert!(
            notes
                .iter()
                .any(|n| n == "see it whole: nika trace outputs"),
            "{notes:?}"
        );
        let notes = super::fruit_notes(&said_view("\"short.\""), true, None, &BTreeSet::new());
        assert!(
            notes.iter().all(|n| !n.contains("see it whole")),
            "a short answer keeps the card quiet: {notes:?}"
        );
        // Elliot (wave 3): the door is taught ONLY where a trace was
        // recorded — `examples run` stages to a temp file with its
        // journal deliberately off, and the taught zero-arg door failed
        // exit 3 in the exact context where it was taught.
        let long = format!("\"{}\"", "a long answer ".repeat(12));
        let notes = super::fruit_notes(&said_view(&long), false, None, &BTreeSet::new());
        assert!(
            notes.iter().all(|n| !n.contains("see it whole")),
            "no recorded trace = no taught door: {notes:?}"
        );
    }

    /// #2050 · a file name carrying an escape sequence is named on the run card with the
    /// escape written as a code point: the card line holds no raw control character.
    #[test]
    fn a_written_path_reaches_the_run_card_escaped() {
        use nika_types::resource::{KeyValue, Value as RValue};
        let field = |k: &str, v: &str| KeyValue::new(k, RValue::String(v.to_owned()));
        let mut view = crate::RunView::new();
        view.apply(
            &nika_cli_display_demo_bare(nika_event::EventKind::TaskStarted, 0)
                .with_field(field("task", "persist"))
                .with_field(field("note", "invoke · nika:write")),
        );
        view.apply(
            &nika_cli_display_demo_bare(nika_event::EventKind::TaskCompleted, 1)
                .with_field(field("task", "persist"))
                .with_field(field("output", "\"out/\\u001b[2Jx.md\"")),
        );
        let notes = super::fruit_notes(&view, false, None, &BTreeSet::new());
        assert!(
            notes.iter().any(|n| n == "wrote out/\\u{1b}[2Jx.md"),
            "{notes:?}"
        );
        assert!(
            notes.iter().all(|n| !n.chars().any(char::is_control)),
            "{notes:?}"
        );
    }

    #[test]
    fn a_recorded_run_lists_engine_traces_on_the_writes_card() {
        let notes = super::fruit_notes(&said_view("\"ok.\""), true, None, &BTreeSet::new());
        assert!(
            notes.iter().any(|n| n == "wrote .nika/traces"),
            "B12: {notes:?}"
        );
        let notes = super::fruit_notes(&said_view("\"ok.\""), false, None, &BTreeSet::new());
        assert!(
            notes.iter().all(|n| n != "wrote .nika/traces"),
            "a try/no-journal run does not claim a trace: {notes:?}"
        );
    }

    /// #1651 · the run card named `nika trace outputs` and never `nika trace
    /// verify`, the proof the slogan sells. A recorded run lists the verify
    /// door beside its trace; a run with no trace (or a discarded try room)
    /// does not. The note never widens the card past its rows.
    #[test]
    fn a_recorded_run_names_the_verify_door_without_widening_the_card() {
        let mut view = crate::RunView::new();
        for event in crate::demo::success() {
            view.apply(&event);
        }
        let notes = super::fruit_notes(&view, true, None, &BTreeSet::new());
        let at = |note: &str| notes.iter().position(|n| n == note);
        let (wrote, verify) = (at("wrote .nika/traces"), at("verify it: nika trace verify"));
        assert!(
            wrote.is_some() && verify.is_some() && wrote < verify,
            "a recorded run lists its trace, then the door that judges it: {notes:?}"
        );
        assert!(
            super::fruit_notes(&view, false, None, &BTreeSet::new())
                .iter()
                .all(|n| !n.contains("trace verify")),
            "no recorded trace = no taught door"
        );
        assert!(
            super::fruit_notes(&view, false, Some("competitor-radar"), &BTreeSet::new())
                .iter()
                .all(|n| !n.contains("trace verify")),
            "a try room keeps no trace to verify"
        );
        let plain = crate::Theme::new(false, false, false);
        let card = |notes: &[String]| crate::display::flow::verdict_card(&view, &plain, notes);
        let without: Vec<String> = notes
            .iter()
            .filter(|n| !n.contains("trace verify"))
            .cloned()
            .collect();
        let (with_door, bare) = (card(&notes), card(&without));
        assert!(
            with_door
                .iter()
                .any(|line| line.contains("verify it: nika trace verify")),
            "the card carries the door: {with_door:?}"
        );
        let widths = |lines: &[String]| -> Vec<usize> {
            lines.iter().map(|line| line.chars().count()).collect()
        };
        assert_eq!(
            widths(&with_door)[0],
            widths(&bare)[0],
            "the card keeps its width: {with_door:?}"
        );
    }

    /// Review round 1 · a nested slug's card named the room's folded stem
    /// (`rehearsal · snippets-weekly-radar`), a slug `nika try` refuses.
    #[test]
    fn a_nested_try_card_names_the_slug_try_takes() {
        let notes = super::fruit_notes(
            &said_view("\"ok.\""),
            false,
            Some("snippets-weekly-radar"),
            &BTreeSet::new(),
        );
        assert!(
            notes.iter().any(|n| n
                == "rehearsal · snippets/weekly-radar. read its source: nika try snippets/weekly-radar --source · explore authoring skeletons: nika compile --list"),
            "{notes:?}"
        );
    }

    #[test]
    fn a_try_rehearsal_card_does_not_name_a_discarded_path() {
        let notes = super::fruit_notes(
            &said_view("\"ok.\""),
            false,
            Some("competitor-radar"),
            &BTreeSet::new(),
        );
        assert!(
            notes
                .iter()
                .any(|n| n == "rehearsal · competitor-radar. read its source: nika try competitor-radar --source · explore authoring skeletons: nika compile --list"),
            "UX-3: {notes:?}"
        );
        assert!(
            notes.iter().all(|n| !n.starts_with("wrote ")),
            "C12: try must not name a discarded write: {notes:?}"
        );
    }

    /// #2414 · the human close previews each output: a string quoted, a number
    /// as written, an object as compact JSON, keys in one column, every row
    /// inside the card's width.
    #[test]
    fn the_close_previews_each_output_in_one_column() {
        let outputs: BTreeMap<String, Value> = [
            ("title".to_owned(), json!("Sunset\nover the bay")),
            ("n".to_owned(), json!(3)),
            (
                "best".to_owned(),
                json!({"path": "out/3.png", "score": 0.92}),
            ),
            ("ok".to_owned(), json!(true)),
        ]
        .into_iter()
        .collect();
        assert_eq!(
            super::output_previews(&outputs, &super::OutputGaps::default(), true),
            [
                "outputs:",
                "  best   {\"path\":\"out/3.png\",\"score\":0.92}",
                "  n      3",
                "  ok     true",
                "  title  \"Sunset over the bay\"",
            ]
        );
        assert!(
            super::output_previews(&BTreeMap::new(), &super::OutputGaps::default(), true)
                .is_empty()
        );
    }

    /// #2414 · a long value is cut and keeps its size; a character a terminal
    /// would act on is written as its code point; past five keys the rest are
    /// counted, with the door to them all only when a trace was recorded.
    #[test]
    fn a_long_output_is_cut_with_its_size_and_the_rest_are_counted() {
        let mut outputs: BTreeMap<String, Value> =
            (0..7).map(|i| (format!("k{i}"), json!(i))).collect();
        outputs.insert("k0".to_owned(), json!("x".repeat(600)));
        outputs.insert("k1".to_owned(), json!({ "rows": vec![1; 400] }));
        outputs.insert("k2".to_owned(), json!("bell\u{7} \u{202e}rtl"));
        let rows = super::output_previews(&outputs, &super::OutputGaps::default(), true);
        assert_eq!(rows.len(), 7, "{rows:?}");
        assert!(rows[1].starts_with("  k0  \"xxx") && rows[1].ends_with("…\" (600B)"));
        assert!(rows[2].starts_with("  k1  {\"rows\":[1,1") && rows[2].ends_with("… (810B)"));
        assert_eq!(rows[3], "  k2  \"bell\\u{7} \\u{202e}rtl\"");
        assert_eq!(rows[6], "  … +2 more · nika trace outputs");
        assert!(rows.iter().all(|row| row.chars().count() <= 52), "{rows:?}");
        assert!(!rows.concat().chars().any(char::is_control), "{rows:?}");
        let unrecorded = super::output_previews(&outputs, &super::OutputGaps::default(), false);
        assert_eq!(unrecorded[6], "  … +2 more");
    }

    /// #1588 · under `--task` the export is the cone's own results, keyed
    /// by task id — never the `{}` the cut left behind.
    #[test]
    fn scoped_outputs_are_the_records_keyed_by_task_id() {
        use nika_runtime::{RunOutcome, TaskRecord, TaskStatus, TerminalCause};
        let mut records = BTreeMap::new();
        for (id, out) in [("call", json!("sum")), ("wrap", json!({"chars": 3}))] {
            let mut record = TaskRecord::unran(TaskStatus::Success, TerminalCause::Normal);
            record.output = out;
            records.insert(id.to_owned(), record);
        }
        let outcome = RunOutcome::new(true, records, BTreeMap::new());
        assert_eq!(
            outputs_json_line(&super::scoped_outputs(&outcome)),
            r#"{"call":"sum","wrap":{"chars":3}}"#
        );
    }

    #[test]
    fn outputs_json_line_is_one_sorted_object() {
        let mut m: BTreeMap<String, Value> = BTreeMap::new();
        m.insert("total".to_owned(), json!(60));
        m.insert("count".to_owned(), json!(3));
        // BTreeMap key order → `count` before `total`: a single line,
        // deterministic across runs (the machine consumer can jq it).
        assert_eq!(outputs_json_line(&m), r#"{"count":3,"total":60}"#);
        assert!(!outputs_json_line(&m).contains('\n'));
    }

    #[test]
    fn outputs_json_line_empty_is_braces() {
        // No `outputs:` declared → still a JSON object on stdout.
        assert_eq!(outputs_json_line(&BTreeMap::new()), "{}");
    }

    // ── R4 · the auth-class tail gate ──

    /// A workflow whose `run:` block is `run_block` (empty: none), for the gate's one
    /// declaration fact: whether the file names its seat.
    fn declaring(run_block: &str) -> nika_schema::raw::RawWorkflow {
        let source = format!(
            "nika: seat-escape\npermits: {{}}\n{run_block}tasks:\n  reply:\n    agent: {{ \
             prompt: hi, model: openai/gpt-5.5 }}\n"
        );
        nika_schema::parse(
            &source,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses")
    }

    /// Whether the census's seat-escape line is earned by `view` under `wf`.
    fn earns_the_escape(view: &crate::RunView, wf: &nika_schema::raw::RawWorkflow) -> bool {
        super::failure_witnesses(view, wf)
            .into_iter()
            .any(nika_cli_host::probe::auth_class_witness)
    }

    /// One failed task: its detail, its lane's access class and, when its record names one,
    /// the class of its seat failure (inside the frame's `outcome`).
    fn failed_row(detail: &str, access: &str, class: Option<&str>) -> crate::RunView {
        use nika_types::resource::{KeyValue, Value as RValue};

        let mut failed = nika_cli_display_demo_bare(nika_event::EventKind::TaskFailed, 1)
            .with_field(KeyValue::new("task", RValue::String("reply".to_owned())))
            .with_field(KeyValue::new("detail", RValue::String(detail.to_owned())))
            .with_field(KeyValue::new("access", RValue::String(access.to_owned())));
        if let Some(class) = class {
            let outcome = json!({"class": "failure", "cause": "error", "payload": {"error": {
                "code": "NIKA-INFER-001", "message": detail, "transient": false,
                "details": {"access": {"class": class, "diagnostic": "NIKA-1805"}}},
                "attempts": 1}});
            failed = failed.with_field(KeyValue::new(
                "outcome",
                RValue::String(outcome.to_string()),
            ));
        }
        let mut view = crate::RunView::new();
        view.apply(&failed);
        view
    }

    /// Mutation pins for the witness gate: the tail is earned by an
    /// auth-class witness (NIKA-INFER-001 · NIKA-1800) on a failed row
    /// or the workflow detail — never by another class, never on a
    /// healthy view. The view→witnesses fold feeds the host predicate
    /// (`nika_cli_host::probe::auth_class_witness`); inverting either
    /// reddens this.
    #[test]
    fn the_seat_escape_gate_reads_the_auth_class_witness() {
        let wf = declaring("");
        assert!(
            !earns_the_escape(&crate::RunView::new(), &wf),
            "an empty view earns none"
        );
        let view = failed_row(
            "NIKA-INFER-001 · no API key for 'anthropic' · set one of […]",
            "api",
            None,
        );
        assert!(
            earns_the_escape(&view, &wf),
            "the missing-credential witness earns the tail"
        );
        // The admission refusal class rides the same gate.
        let mut view1800 = crate::RunView::new();
        view1800.workflow_detail = Some("NIKA-1800 · no access path survives admission".to_owned());
        assert!(earns_the_escape(&view1800, &wf));
        // Another class earns nothing.
        let mut other = crate::RunView::new();
        other.workflow_detail = Some("NIKA-VAR-001 · unresolved reference".to_owned());
        assert!(!earns_the_escape(&other, &wf));
    }

    /// A turn a seat served and reported as failed is no witness for the seat escape: the
    /// line names a seat to pin, and a seat already ran the task. That holds wherever the record
    /// names the class `turn_failed`, with or without a declared route. Under a launch pin with no
    /// declaration the record names no class, so the line stays, as it did. The same words on a task an API path served keep their
    /// witness, and so does the workflow's own detail.
    #[test]
    fn a_turn_a_seat_served_is_no_witness_for_the_seat_escape() {
        let detail = "NIKA-INFER-001 · agent harness: the harness reported a failed turn \
                      (error · service): the service is overloaded";
        for wf in [
            declaring(""),
            declaring("run:\n  access: { protocol: acp }\n"),
        ] {
            let served = failed_row(detail, "harness", Some("turn_failed"));
            assert!(
                !earns_the_escape(&served, &wf),
                "a seat served this task: naming a seat to pin is a dead end"
            );
            assert!(
                earns_the_escape(&failed_row(detail, "api", None), &wf),
                "an API path keeps its witness"
            );
            let mut view = failed_row(detail, "harness", Some("turn_failed"));
            view.workflow_detail = Some("NIKA-1800 · no access path survives admission".to_owned());
            assert!(
                earns_the_escape(&view, &wf),
                "the workflow's detail is no task row"
            );
        }
    }

    /// A seat absent or signed out at the call served nothing: its frame says `access:
    /// harness` and its failure reads `NIKA-INFER-001`, and the census's line naming another
    /// seat to pin is the way out. Under `--access codex` its record names no class; under a
    /// declared `protocol: acp` it names `unavailable`, and an operator's `--access` may pick
    /// another seat that protocol admits. A dead session, a refusal and a selection keep it
    /// too: none of them is a turn a seat served.
    #[test]
    fn a_seat_that_served_nothing_keeps_its_witness() {
        let pinned = "NIKA-INFER-001 · agent inference failed: provider error: harness \
                      unavailable: the app's sign-in expired";
        assert!(
            earns_the_escape(&failed_row(pinned, "harness", None), &declaring("")),
            "no seat served this task: the pin line is its way out"
        );
        let declared = "NIKA-INFER-001 · agent harness: harness unavailable: the app's sign-in \
                        expired";
        let protocol = declaring("run:\n  access: { protocol: acp }\n");
        for class in ["unavailable", "session", "refused", "selection"] {
            assert!(
                earns_the_escape(&failed_row(declared, "harness", Some(class)), &protocol),
                "{class}: no seat served this task"
            );
        }
    }

    /// When the file names its seat (`run.access.via`), no seat failure earns the escape:
    /// another seat is refused by that declaration and the same one changes nothing. A task
    /// an API path served keeps its witness there.
    #[test]
    fn a_seat_the_file_names_earns_no_escape() {
        let wf = declaring("run:\n  access: { via: codex, protocol: acp, fallback: none }\n");
        let detail = "NIKA-INFER-001 · agent harness: harness unavailable: the app's sign-in \
                      expired";
        for class in [Some("unavailable"), Some("session"), None] {
            assert!(
                !earns_the_escape(&failed_row(detail, "harness", class), &wf),
                "{class:?}: a pin cannot replace the declared seat"
            );
        }
        assert!(earns_the_escape(&failed_row(detail, "api", None), &wf));
    }

    // ── F6 · the `--output json` machine failure envelope ────────────

    /// The envelope is ONE JSON object with the `{"error":{code,message}}`
    /// shape · the code is extracted, never invented.
    #[test]
    fn error_envelope_is_one_object_with_extracted_code() {
        let line = super::error_envelope_line("task failed — NIKA-VAR-001 · unresolved reference");
        let v: Value = serde_json::from_str(&line).expect("envelope is JSON");
        assert_eq!(v["error"]["code"], json!("NIKA-VAR-001"));
        assert!(
            v["error"]["message"]
                .as_str()
                .expect("message is a string")
                .contains("unresolved"),
        );
        assert!(!line.contains('\n'), "one line — the machine contract");

        // No wire code in the failure class (unreadable file) → null, not
        // a hallucinated code.
        let env_line = super::error_envelope_line("cannot read wf.yaml: No such file");
        let v: Value = serde_json::from_str(&env_line).expect("envelope is JSON");
        assert!(v["error"]["code"].is_null());
    }

    /// Wire-code extraction: bracketed findings, leading run details,
    /// per-builtin long codes — and NO false positive on bare prose.
    #[test]
    fn first_nika_code_finds_real_codes_only() {
        assert_eq!(
            super::first_nika_code("PARSE ✗  [NIKA-PARSE-009] two verbs"),
            Some("NIKA-PARSE-009")
        );
        assert_eq!(
            super::first_nika_code("NIKA-431 · provider API error"),
            Some("NIKA-431")
        );
        assert_eq!(
            super::first_nika_code("x NIKA-BUILTIN-JQ-001 y"),
            Some("NIKA-BUILTIN-JQ-001")
        );
        assert_eq!(super::first_nika_code("the NIKA- prefix alone"), None);
        assert_eq!(super::first_nika_code("no code here"), None);
    }

    /// Exercise the emitted constants, including every underscore-named
    /// builtin family, without claiming to execute media/provider calls.
    #[test]
    fn error_envelope_preserves_canonical_builtin_codes() -> Result<(), serde_json::Error> {
        let sources = [
            include_str!("../../../../nika-builtin/src/data.rs"),
            include_str!("../../../../nika-builtin/src/image_fx.rs"),
            include_str!("../../../../nika-builtin/src/image_compose.rs"),
            include_str!("../../../../nika-builtin/src/image/types.rs"),
            include_str!("../../../../nika-builtin/src/tts/types.rs"),
        ];
        let codes: std::collections::BTreeSet<_> = sources
            .iter()
            .flat_map(|source| source.lines())
            .filter(|line| line.contains("const ") && line.contains(": &str = "))
            .filter_map(|line| line.split('"').nth(1))
            .filter(|code| code.starts_with("NIKA-BUILTIN-") && code.contains('_'))
            .collect();
        assert!(
            codes.len() >= 22,
            "the emitted-code inventory must not be empty or truncated"
        );
        for code in codes {
            for message in [
                format!("{code} · invalid arguments"),
                format!("task `patch` failed — [{code}]: invalid arguments"),
                format!("diagnostic:\n\"{code}\"\nnext line"),
            ] {
                assert_eq!(super::first_nika_code(&message), Some(code), "{message}");
                let envelope: Value = serde_json::from_str(&super::error_envelope_line(&message))?;
                assert_eq!(
                    envelope,
                    json!({"error": {"code": code, "message": message}})
                );
            }
        }
        Ok(())
    }

    #[test]
    fn first_nika_code_keeps_lexical_boundaries() {
        for text in [
            "NIKA-",
            "NIKA-BUILTIN-JSON_MERGE_PATCH-",
            "NIKA-BUILTIN-JSON_MERGE_PATCH-no-number",
            "NIKA-BUILTIN-JSON/MERGE_PATCH-001",
            "nika-BUILTIN-JSON_MERGE_PATCH-001",
        ] {
            assert_eq!(super::first_nika_code(text), None, "{text}");
        }
        for text in [
            "échec 🦋 [NIKA-BUILTIN-JSON_MERGE_PATCH-001] détail",
            "\u{1b}[31mNIKA-BUILTIN-JSON_MERGE_PATCH-001\u{1b}[0m",
            "NIKA-BUILTIN-JSON_MERGE_PATCH-001 · then NIKA-431",
        ] {
            assert_eq!(
                super::first_nika_code(text),
                Some("NIKA-BUILTIN-JSON_MERGE_PATCH-001"),
                "{text}"
            );
        }
        assert_eq!(
            super::first_nika_code("[NIKA-431] NIKA-VAR-001"),
            Some("NIKA-431")
        );
        assert_eq!(
            super::first_nika_code("NIKA-PARSE-009--- · detail"),
            Some("NIKA-PARSE-009")
        );
    }

    /// A findings render condenses to the line that carries the code.
    #[test]
    fn envelope_message_prefers_the_code_line() {
        let text =
            "nika check · wf.yaml\n X CONFORM  [NIKA-CEL-001] bad when\n  verdict: 1 finding\n";
        assert_eq!(
            super::envelope_message(text),
            "X CONFORM  [NIKA-CEL-001] bad when"
        );
        // No code anywhere → the first non-empty line.
        assert_eq!(
            super::envelope_message("\ncannot read x: gone\ndetail\n"),
            "cannot read x: gone"
        );
    }

    /// The run-failure envelope reads the folded view: the failed row's
    /// detail (which carries the wire code) becomes the machine message.
    #[test]
    fn run_failure_envelope_carries_the_failed_task_detail() {
        let mut view = crate::RunView::new();
        for ev in crate::demo::failure() {
            view.apply(&ev);
        }
        let line = super::run_failure_envelope(&view, &BTreeMap::new());
        let v: Value = serde_json::from_str(&line).expect("envelope is JSON");
        assert_eq!(v["error"]["code"], json!("NIKA-431"), "{line}");
        assert!(
            v.get("outputs").is_none(),
            "no settled output, no key: {line}"
        );
        assert!(
            v["error"]["message"]
                .as_str()
                .expect("message present")
                .contains("task `"),
            "{line}"
        );

        // An empty view (nothing folded) still yields a stable envelope.
        let empty = super::run_failure_envelope(&crate::RunView::new(), &BTreeMap::new());
        let v: Value = serde_json::from_str(&empty).expect("fallback is JSON");
        assert_eq!(v["error"]["message"], json!("workflow failed"));
    }

    /// #2058 · the JSON failure line writes DEL, C1 controls and format characters as
    /// `\uXXXX` (an astral one as its surrogate pair): the line holds none of them raw and
    /// parses back to the same detail.
    #[test]
    fn run_failure_envelope_writes_hidden_characters_as_json_escapes() {
        use nika_event::EventKind;
        use nika_types::resource::{KeyValue, Value as Field};
        let detail = "NIKA-EXEC-001 · exit 1 \u{7f}\u{9b}2J\u{202e}txt\u{e0041}";
        let task = KeyValue::new("task", Field::String("build".to_owned()));
        let mut view = crate::RunView::new();
        view.apply(&crate::demo::bare_event(EventKind::TaskStarted, 1).with_field(task.clone()));
        view.apply(
            &crate::demo::bare_event(EventKind::TaskFailed, 2)
                .with_field(task)
                .with_field(KeyValue::new("detail", Field::String(detail.to_owned()))),
        );
        let line = super::run_failure_envelope(&view, &BTreeMap::new());
        assert!(
            !line
                .chars()
                .any(|c| c.is_control() || nika_display::render::is_format_char(c)),
            "{line:?}"
        );
        assert!(
            line.contains("\\u007f\\u009b2J\\u202etxt\\udb40\\udc41"),
            "{line}"
        );
        let v: Value = serde_json::from_str(&line).expect("envelope is JSON");
        assert_eq!(
            v["error"]["message"],
            json!(format!("task `build` failed — {detail}"))
        );
        assert_eq!(v["error"]["code"], json!("NIKA-EXEC-001"));
    }

    /// #2276 · a failed run's envelope keeps the outputs it settled beside the
    /// error: one flag serves both endings, the exit status tells them apart.
    #[test]
    fn run_failure_envelope_keeps_the_settled_outputs() {
        let mut view = crate::RunView::new();
        for ev in crate::demo::failure() {
            view.apply(&ev);
        }
        let outputs = BTreeMap::from([(
            "report".to_owned(),
            json!({"rows": 3, "problems": ["row 2 has no name\u{202e}"]}),
        )]);
        let line = super::run_failure_envelope(&view, &outputs);
        assert!(!line.contains('\n'), "one line: {line}");
        assert!(
            line.contains("\\u202e"),
            "hidden characters escaped: {line}"
        );
        let v: Value = serde_json::from_str(&line).expect("envelope is JSON");
        assert_eq!(v["error"]["code"], json!("NIKA-431"));
        assert_eq!(
            v["outputs"],
            json!({"report": {"rows": 3, "problems": ["row 2 has no name\u{202e}"]}})
        );
    }

    #[test]
    fn resume_hint_speaks_each_modes_answer_shape() {
        // The pause sibling of `autopsy:` (stateful gauntlet 2026-07-11):
        // the taught command must be paste-able — file · trace · task ·
        // ONE concrete answer, alternatives named BESIDE the command.
        use nika_runtime::WorkflowPause;
        let trace = std::path::Path::new(".nika/traces/t.ndjson");
        let confirm = WorkflowPause::new("approve".into(), "confirm".into(), None, vec![]);
        assert_eq!(
            super::resume_hint_line("gate.nika", trace, &confirm, ""),
            "resume: nika run gate.nika --resume .nika/traces/t.ndjson \
             --answer approve=true · or false"
        );
        let choice = WorkflowPause::new(
            "pick".into(),
            "choice".into(),
            None,
            vec!["alpha".into(), "beta".into(), "gamma".into()],
        );
        assert_eq!(
            super::resume_hint_line("w.yaml", trace, &choice, ""),
            "resume: nika run w.yaml --resume .nika/traces/t.ndjson \
             --answer pick=alpha · or beta · gamma"
        );
        let single = WorkflowPause::new("pick".into(), "choice".into(), None, vec!["only".into()]);
        assert!(
            super::resume_hint_line("w.yaml", trace, &single, "").ends_with("--answer pick=only"),
            "a lone choice names no alternatives"
        );
        let input = WorkflowPause::new("name".into(), "input".into(), None, vec![]);
        assert!(
            super::resume_hint_line("w.yaml", trace, &input, "")
                .ends_with("--answer name=\"your answer\"")
        );
    }

    /// THE paste-safety law (2026-07-31 · found by a first-run audit):
    /// the taught `--answer ask=true|false` pasted as a shell PIPE — it
    /// silently bound `true` (a human gate answered by the shell, zero
    /// humans involved) and the piped-to `false` closed stdout, leaking
    /// a broken-pipe panic. Every taught command must be free of shell
    /// metacharacters outside quotes, in EVERY mode.
    #[test]
    fn every_taught_resume_command_is_paste_safe() {
        use nika_runtime::WorkflowPause;
        let trace = std::path::Path::new(".nika/traces/t.ndjson");
        let carry = super::resume_carry(&["page=wifi".to_owned()], Some("openai/gpt-5.2"));
        let modes = [
            WorkflowPause::new("approve".into(), "confirm".into(), None, vec![]),
            WorkflowPause::new(
                "pick".into(),
                "choice".into(),
                None,
                vec!["alpha".into(), "beta".into()],
            ),
            WorkflowPause::new("name".into(), "input".into(), None, vec![]),
            // An unknown/future mode falls to the input shape — still safe.
            WorkflowPause::new("mystery".into(), "someday".into(), None, vec![]),
        ];
        for pause in modes {
            for c in ["", carry.as_str()] {
                let line = super::resume_hint_line("w.yaml", trace, &pause, c);
                assert_eq!(
                    super::unsafe_to_paste(&line),
                    None,
                    "shell metacharacter in a taught command: {line}"
                );
            }
        }
        // The detector itself must catch the exact regression it exists for.
        assert_eq!(
            super::unsafe_to_paste("resume: nika run w.yaml --answer approve=true|false"),
            Some('|')
        );
    }

    /// The taught line carries the run's own `--var`/`--model` — a
    /// workflow with REQUIRED inputs refuses a var-less resume, so the
    /// copy-paste must re-supply them (seo-live-review · 2026-07-31).
    #[test]
    fn resume_hint_carries_the_runs_vars_and_model() {
        use nika_runtime::WorkflowPause;
        let carry = super::resume_carry(
            &[
                "page_type=wifi".to_owned(),
                r#"locales=["fr-FR","ar-SA"]"#.to_owned(),
            ],
            Some("openai/gpt-5.2"),
        );
        assert_eq!(
            carry,
            r#" --var page_type=wifi --var 'locales=["fr-FR","ar-SA"]' --model openai/gpt-5.2"#
        );
        let trace = std::path::Path::new(".nika/traces/t.ndjson");
        let confirm = WorkflowPause::new("access_gate".into(), "confirm".into(), None, vec![]);
        let line = super::resume_hint_line("seo-live-review.nika", trace, &confirm, &carry);
        assert_eq!(
            line,
            "resume: nika run seo-live-review.nika --var page_type=wifi \
             --var 'locales=[\"fr-FR\",\"ar-SA\"]' --model openai/gpt-5.2 \
             --resume .nika/traces/t.ndjson --answer access_gate=true · or false"
        );
        // No vars, no override → no carry, byte-identical to before.
        assert_eq!(super::resume_carry(&[], None), "");
        // An embedded single quote splices through the POSIX idiom.
        let quoted = super::resume_carry(&["msg=it's".to_owned()], None);
        assert_eq!(quoted, r" --var 'msg=it'\''s'");
    }

    /// Issue 772 — the machine pause contract carries the run's own
    /// carry verbatim: a JSON consumer reconstructing the resume
    /// command must not drop the `--var`/`--model` tail (the flag-less
    /// refusal at resume stays the backstop, this is the teaching lane).
    #[test]
    fn paused_envelope_carries_the_resume_carry() {
        use nika_runtime::WorkflowPause;
        let pause = WorkflowPause::new("gate".into(), "confirm".into(), None, vec![]);
        let carry = super::resume_carry(&["k=v".to_owned()], Some("mock/override"));
        let line = super::paused_envelope_line(&pause, &carry);
        let json: serde_json::Value =
            serde_json::from_str(&line).expect("the envelope is one JSON document");
        assert_eq!(
            json["paused"]["resume_carry"],
            serde_json::json!(" --var k=v --model mock/override")
        );
        // A carry-less run rides an EMPTY carry — present and honest,
        // never a missing key a consumer must special-case.
        let bare = super::paused_envelope_line(&pause, "");
        let json: serde_json::Value = serde_json::from_str(&bare).expect("one JSON document");
        assert_eq!(json["paused"]["resume_carry"], serde_json::json!(""));
    }

    /// A question put again, over a file that changed, says both; a first ask over the same file
    /// carries neither key.
    #[test]
    fn paused_envelope_says_why_it_asks_again_and_that_the_file_changed() {
        let mut pause =
            nika_runtime::WorkflowPause::new("gate".into(), "confirm".into(), None, vec![]);
        let read = |pause: &nika_runtime::WorkflowPause| -> serde_json::Value {
            let line = super::paused_envelope_line(pause, "");
            serde_json::from_str(&line).expect("one JSON document")
        };
        let first = read(&pause);
        assert!(first["paused"].get("asked_again").is_none(), "{first}");
        assert!(first["paused"].get("workflow_changed").is_none(), "{first}");
        pause.asked_again = Some("the answer was not used".to_owned());
        pause.workflow_changed = true;
        let again = read(&pause);
        assert_eq!(again["paused"]["asked_again"], "the answer was not used");
        assert_eq!(again["paused"]["workflow_changed"], true);
    }
}
