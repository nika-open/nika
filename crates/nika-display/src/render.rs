// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Frame rendering (spec §3.3) — a pure function `(RunView, Theme, tick) →
//! lines`. No I/O here: the replay loop owns the terminal, this module owns
//! the truth-to-text mapping. Snapshot tests pin BOTH glyph themes.

use crate::flow::{fmt_wall_ms, lane_marks};
use crate::format::fmt_cost_usd;
use crate::state::{GATE_CLOSED_NOTE, RunView, TaskRow, TaskState};
use crate::theme::{Role, Theme};

/// Widest the note column grows before the time column floats free —
/// keeps a typical frame graceful under 80 columns.
const NOTE_COL_CAP: usize = 40;

/// The columns the live frame is laid out for (its note column's cap and its meter's rule keep
/// a typical frame under them). The live frame is repainted by counting its lines, so a line of
/// received words is cut to them rather than left to wrap.
const LIVE_COLUMNS: usize = 80;

/// Render one frame of the run card.
#[must_use]
pub fn frame(view: &RunView, theme: &Theme, tick: usize) -> Vec<String> {
    frame_impl(view, theme, tick, false)
}

/// Render one frame WITH the shape tails — completed rows carry their
/// bounded output summary + tokens (`→ {…} · 312B · 90 tok`). The
/// interactive-TTY surface only: `frame` (no tails) stays the byte-exact
/// register for pipes · CI logs · `--no-outputs`.
#[must_use]
pub fn frame_with_outputs(view: &RunView, theme: &Theme, tick: usize) -> Vec<String> {
    frame_impl(view, theme, tick, true)
}

/// The header block (identity + ceiling + the audit-as-greeting permits
/// line + one blank): shared by the full frame (task count = the rows)
/// and the streamed plain narration (count from the injected plan —
/// rows don't exist yet at the header moment). `tasks = 0` omits the
/// count cell — a stream without a plan must not open on a lie.
// `&Theme` to match the frame borrows that thread it here.
#[allow(clippy::trivially_copy_pass_by_ref)]
/// The LIVING map — the whole DAG as one wave-column line right under
/// the header: every node wears its state (pending dim · running = its
/// verb's own motion frame, bright · settled Good/Bad · skipped ⊘),
/// `⇉` between waves. Repainted every tick, so the running node's
/// spinner turns INSIDE the map. Interactive surface only (accents ·
/// a plan · more than one task); wide runs drop the ids and keep the
/// chips so the map never wraps. A live `nika run` never shows this line:
/// its sink draws the wire map (`external_map`), and that map is the one
/// that draws the task the live clock names (#2010).
fn map_line(view: &RunView, theme: Theme, tick: usize) -> Option<String> {
    if !theme.accents || view.external_map || view.rows().len() < 2 {
        return None;
    }
    let plan = view.plan()?;
    let by_id: std::collections::BTreeMap<&str, &TaskRow> =
        view.rows().iter().map(|r| (r.id.as_str(), r)).collect();
    let total: usize = plan.iter().map(Vec::len).sum();
    let with_ids = total <= 8;
    let sep = format!(" {} ", theme.paint(Role::Dim, "⇉"));
    let waves: Vec<String> = plan
        .iter()
        .map(|wave| {
            let nodes: Vec<String> = wave
                .iter()
                .map(|id| map_node(by_id.get(id.as_str()).copied(), id, theme, tick, with_ids))
                .collect();
            nodes.join(if with_ids { " · " } else { "" })
        })
        .collect();
    Some(format!("     {}", waves.join(&sep)))
}

/// One map node: the state-painted glyph (+ id on small runs).
fn map_node(row: Option<&TaskRow>, id: &str, theme: Theme, tick: usize, with_id: bool) -> String {
    let (glyph, role) = match row.map(|r| &r.state) {
        Some(TaskState::Running) => {
            let spin = theme.verb_spin(row.and_then(row_verb), tick);
            return if with_id {
                format!("{spin}{}", theme.paint(Role::Strong, id))
            } else {
                spin.trim_end().to_owned()
            };
        }
        Some(TaskState::Ok) => (
            theme.verb_glyph_bare(row.and_then(row_verb)).to_owned(),
            Role::Good,
        ),
        Some(TaskState::Failed) => (
            theme.verb_glyph_bare(row.and_then(row_verb)).to_owned(),
            Role::Bad,
        ),
        Some(TaskState::Skipped | TaskState::Cancelled) => ("⊘".to_owned(), Role::Dim),
        _ => (
            theme.verb_glyph_bare(row.and_then(row_verb)).to_owned(),
            Role::Dim,
        ),
    };
    let painted = theme.paint(role, &glyph);
    if with_id {
        let id_painted = match row.map(|r| &r.state) {
            Some(TaskState::Ok) => theme.paint(Role::Good, id),
            Some(TaskState::Failed) => theme.paint(Role::Bad, id),
            _ => theme.paint(Role::Dim, id),
        };
        format!("{painted} {id_painted}")
    } else {
        painted
    }
}

fn header_lines(view: &RunView, theme: Theme, tasks: usize) -> Vec<String> {
    let mut lines = Vec::with_capacity(3);
    let count = if tasks > 0 {
        format!(" · {}", crate::vocab::count(tasks, "task"))
    } else {
        String::new()
    };
    let ceiling = view
        .ceiling_usd
        .map(|c| format!(" · ceiling ≤ {}", fmt_cost_usd(c)))
        .unwrap_or_default();
    lines.push(format!(
        "  {} nika · {}{count}{ceiling}",
        theme.logo(),
        theme.paint(Role::Strong, &view.workflow),
    ));
    // The audit-as-greeting line (the trust moment, every run).
    if let Some(permits) = &view.permits {
        let mark = if theme.ascii { "OK" } else { "✓" };
        lines.push(format!(
            "     permits {} {}",
            theme.paint(Role::Good, mark),
            theme.paint(Role::Dim, permits),
        ));
    }
    lines.push(String::new());
    lines
}

/// The one frame assembler behind both public forms.
// `&Theme` to match the public `frame` borrow that threads it here — the
// same one-calling-convention rationale as `task_line`.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn frame_impl(view: &RunView, theme: &Theme, tick: usize, outputs: bool) -> Vec<String> {
    let mut lines = Vec::with_capacity(view.rows().len() + 6);
    lines.extend(header_lines(view, *theme, view.main_task_count()));

    // Task rows — stable order, aligned ids, notes dimmed. Time and cost
    // are first-class columns: a settled row carries its REAL wall time
    // (+ per-task spend when the stream reported one), a running row its
    // live elapsed, and `∥` marks wave-siblings that actually overlapped.
    // Never-ran rows speak their REASON (`cache hit (resume)` · `when:
    // false` · `blocked · <task> failed`) through the display-note map.
    // The task the live clock draws running (#2010), read ONCE per frame:
    // its row's glyph and its timer both ask the same answer.
    let live = view.in_flight();
    let live_id = live.map(|(id, _)| id);
    let live_ran = |row: &TaskRow| live.filter(|(id, _)| *id == row.id).map(|(_, ran)| ran);
    if let Some(map) = map_line(view, *theme, tick) {
        lines.push(map);
    }
    let width = view.rows().iter().map(|r| r.id.len()).max().unwrap_or(8);
    let marks = lane_marks(view);
    let times: Vec<Option<String>> = view
        .rows()
        .iter()
        .map(|r| row_wall(r, view, live_ran(r)))
        .collect();
    let notes: Vec<String> = view.rows().iter().map(|r| display_note(r, view)).collect();
    let note_w = notes
        .iter()
        .map(|n| n.chars().count())
        .max()
        .unwrap_or(0)
        .min(NOTE_COL_CAP);
    let time_w = times
        .iter()
        .flatten()
        .map(|t| t.chars().count())
        .max()
        .unwrap_or(0);
    for (i, row) in view.rows().iter().enumerate() {
        let mark = marks.get(i).copied().unwrap_or(false);
        let tail = if outputs {
            crate::shape::output_tail(row.output_json.as_deref(), row.tokens, theme)
        } else {
            None
        };
        lines.push(task_line(
            row,
            (view, &notes[i], live_id == Some(row.id.as_str())),
            theme,
            tick,
            (width, note_w, time_w),
            times[i].as_deref(),
            mark,
            tail.as_deref(),
        ));
    }

    lines.extend(warning_lines(view, theme));
    lines.extend(notice_lines(view, theme, Some(LIVE_COLUMNS)));
    lines.extend(caution_lines(view, theme));
    lines.push(meter_line(view, theme));
    // The HUD bar under the meter — interactive surface only (the
    // sober registers keep the meter as their last line, byte-exact).
    if theme.accents {
        let done = view.done_count();
        let total = view.main_task_count();
        if total > 1 {
            lines.push(format!(
                "  {} {}",
                crate::chrome::bar(*theme, done, total, 24),
                theme.paint(Role::Dim, &format!("{done}/{total}")),
            ));
        }
    }

    // Failure card (only on a failed verdict · derives the explain hint) —
    // the SAME card the compact `--quiet` surface renders (shared helper).
    if view.cancelled {
        append_cancelled_card(&mut lines, view, theme);
    } else if view.verdict == Some(false) {
        append_failure_card(&mut lines, view, theme);
    } else if view.paused_task.is_some() {
        append_paused_card(&mut lines, view, theme);
    }
    lines
}

/// The form-sanity caution block (user gauntlet 2026-07-31 · the
/// green-run-that-lies class): the `fruit::cautions` reads — an answer
/// that asks for its inputs back · every input recovered · an empty
/// answer — painted Warn, above the meter beside the OBS-E warnings.
/// The surface renders EVERY caution the read derives (never a
/// hard-coded subset): a future lying-green class added to `fruit`
/// reaches all closing frames without touching them.
// `&Theme` to match the frame borrows that thread it here.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn caution_lines(view: &RunView, theme: &Theme) -> Vec<String> {
    crate::fruit::cautions(view, theme.ascii)
        .into_iter()
        .map(|raw| format!("  {}", theme.paint(Role::Warn, &raw)))
        .collect()
}

/// The OBS-E warning block (#410): one `⚠ <task> · <warning>` line per
/// row whose terminal frame carried the non-fatal diagnostic (a thinking
/// model that spent its budget and answered blank). Above the meter so a
/// green verdict never buries it — the exit code stays 0, the console
/// stops being silent about the "" feeding downstream.
// `&Theme` to match the frame borrows that thread it here.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn warning_lines(view: &RunView, theme: &Theme) -> Vec<String> {
    let mark = if theme.ascii { "!" } else { "⚠" };
    view.rows()
        .iter()
        .filter_map(|row| {
            let warning = row.warning.as_deref()?;
            Some(format!(
                "  {} {} · {}",
                theme.paint(Role::Warn, mark),
                row.id,
                theme.paint(Role::Warn, warning),
            ))
        })
        .collect()
}

/// The most notice lines one task prints; one more line says how many more arrived.
const NOTICES_SHOWN: usize = 3;

/// The most columns a task id takes in the lead of a live notice line, its marker included: a
/// longer id is cut, so every notice line keeps room for its words within the frame.
const LIVE_ID_COLUMNS: usize = 24;

/// The seat notice block, printed after the task rows: what a seat's harness told the person
/// apart from its answer, one `⚠ <task> · seat <severity> · <title> · <description>` line per
/// notice its terminal frame recorded, `warning` and `error` in the warn role, `info` and
/// `other` quieter (`·`), at most [`NOTICES_SHOWN`] per task, then one line saying how many
/// more arrived and that the trace lists at most [`crate::state::NOTICES_LISTED`]. With
/// `columns` (the live frame) the task id is cut past [`LIVE_ID_COLUMNS`], the line that says
/// how many more is said in fewer words (whole in 80 columns beside an id of 24), and each line
/// is cut to them with the marker; without (the plain summary) every line is whole. Beside the
/// OBS-E warnings, never in them: an empty answer's caution reads an empty `warning`.
// `&Theme` to match the frame borrows that thread it here.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn notice_lines(view: &RunView, theme: &Theme, columns: Option<usize>) -> Vec<String> {
    let mark = |loud: bool| match (loud, theme.ascii) {
        (true, true) => ("!", Role::Warn),
        (true, false) => ("\u{26a0}", Role::Warn),
        (false, true) => ("-", Role::Dim),
        (false, false) => ("\u{b7}", Role::Dim),
    };
    let line = |id: &str, loud: bool, words: &str| {
        let (mark, role) = mark(loud);
        let id = match columns {
            Some(_) => fit(id, LIVE_ID_COLUMNS),
            None => std::borrow::Cow::Borrowed(id),
        };
        // `  ` · the one-column mark · ` ` · the id · ` · `
        let lead = 7 + id.chars().map(columns_of).sum::<usize>();
        let words = match columns {
            Some(columns) => fit(words, columns.saturating_sub(lead)),
            None => std::borrow::Cow::Borrowed(words),
        };
        format!(
            "  {} {id} \u{b7} {}",
            theme.paint(role, mark),
            theme.paint(role, &words)
        )
    };
    let mut lines = Vec::new();
    for row in view.rows() {
        let Some(notices) = &row.seat_notices else {
            continue;
        };
        for notice in notices.listed.iter().take(NOTICES_SHOWN) {
            let mut words = format!("seat {} \u{b7} {}", notice.severity.word(), notice.title);
            if let Some(description) = &notice.description {
                words.push_str(" \u{b7} ");
                words.push_str(description);
            }
            lines.push(line(&row.id, notice.severity.loud(), &words));
        }
        let printed = notices.listed.len().min(NOTICES_SHOWN);
        let more = notices
            .count
            .saturating_sub(u64::try_from(printed).unwrap_or(u64::MAX));
        if more > 0 {
            let listed = crate::state::NOTICES_LISTED;
            let words = if columns.is_some() {
                format!("at least {more} more \u{b7} the trace lists at most {listed}")
            } else {
                let noun = if more == 1 { "notice" } else { "notices" };
                format!(
                    "at least {more} more seat {noun} arrived \u{b7} the trace lists at most \
                     {listed}"
                )
            };
            lines.push(line(&row.id, false, &words));
        }
    }
    lines
}

/// The columns `c` takes on a terminal, counted high since this crate holds no width table:
/// one below U+1100 and in the Latin, Greek and punctuation blocks above it, two for every
/// other character. A line counted high is cut early, never wider than its frame.
fn columns_of(c: char) -> usize {
    if c < '\u{1100}' || ('\u{1e00}'..='\u{206f}').contains(&c) {
        1
    } else {
        2
    }
}

/// `words` within `columns`: whole when they fit, else their head and the marker `…`.
fn fit(words: &str, columns: usize) -> std::borrow::Cow<'_, str> {
    if words.chars().map(columns_of).sum::<usize>() <= columns {
        return std::borrow::Cow::Borrowed(words);
    }
    let room = columns.saturating_sub(1);
    let mut used = 0;
    let mut cut = String::new();
    for c in words.chars() {
        used += columns_of(c);
        if used > room {
            break;
        }
        cut.push(c);
    }
    cut.push('\u{2026}');
    std::borrow::Cow::Owned(cut)
}

/// The footer meter: progress · live cost vs ceiling · wall clock. The
/// spend speaks the ONE cost formatter (format.rs) — the meter and the
/// verdict card can never again disagree on the same run's dollars.
/// The repair count rides beside `done` when non-zero (#319 · the
/// `(N unpriced)` honesty style): a repaired run's final summary line
/// must never read byte-identical to a clean one. Shared by the full
/// frame and the streamed plain close (#321).
// `&Theme` to match the frame borrows that thread it here.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn meter_line(view: &RunView, theme: &Theme) -> String {
    let cost = spend_meter(view);
    // Failed rides beside `done` (which counts EVERY terminal state) so a
    // failing run's meter never reads like a clean one (live 2026-07-10 · #393).
    let failed = match view.failed_count() {
        0 => String::new(),
        n => format!("{n} failed · "),
    };
    // Fallout beside the root cause: ONE failed gate cancelling 22
    // downstream rows used to read `23/23 done · 1 failed` — the wall
    // of `⊘` had no summary voice and the meter read near-clean.
    let blocked = match view.cancelled_count() {
        0 => String::new(),
        n => format!("{n} blocked · "),
    };
    let repaired = match view.recovered_count() {
        0 => String::new(),
        n => format!("{n} recovered · "),
    };
    #[allow(clippy::cast_precision_loss)] // display-only seconds
    let secs = view.shown_elapsed_ms() as f64 / 1000.0;
    let meter = format!(
        "── {}/{} done · {failed}{blocked}{repaired}{cost} · elapsed {secs:.1}s ",
        view.done_count(),
        view.main_task_count(),
    );
    format!("  {}", theme.paint(Role::Dim, &pad_rule(&meter, 64)))
}

/// The streamed header (#321 · the plain narration lane): the same
/// identity + permits lines the frame opens with, printable the moment
/// `workflow_started` folds. The task count prefers the injected wave
/// plan (the run verb injects it BEFORE driving — no row exists yet at
/// the header moment); a plan-less fold (a bare replay) falls back to
/// the rows seen so far, and a zero count is omitted, never printed.
// `&Theme` to match the sink borrow that threads it here.
#[allow(clippy::trivially_copy_pass_by_ref)]
#[must_use]
pub fn stream_header(view: &RunView, theme: &Theme) -> Vec<String> {
    let tasks = view
        .plan()
        .map(|waves| waves.iter().map(Vec::len).sum())
        .filter(|n| *n > 0)
        .unwrap_or_else(|| view.main_task_count());
    header_lines(view, *theme, tasks)
}

/// One settled row, streamed at its terminal frame (#321 · the plain
/// narration lane): the same cells the final frame renders (glyph · id ·
/// note · wall · spend · the repair fact · ∥ — all final by settle
/// time) minus the table-wide note alignment (a stream cannot pad
/// against rows that haven't spoken yet). `None` when the id names no
/// folded row (a malformed frame renders nothing, never garbage).
// `&Theme` to match the sink borrow that threads it here.
#[allow(clippy::trivially_copy_pass_by_ref)]
#[must_use]
pub fn stream_settled_line(
    view: &RunView,
    task: &str,
    theme: &Theme,
    outputs: bool,
) -> Option<String> {
    let (i, row) = view.rows().iter().enumerate().find(|(_, r)| r.id == task)?;
    let id_w = view.rows().iter().map(|r| r.id.len()).max().unwrap_or(8);
    let note = display_note(row, view);
    // A settled row is never the task the live clock draws running.
    let time = row_wall(row, view, None);
    let time_w = time.as_ref().map_or(0, |t| t.chars().count());
    let mark = lane_marks(view).get(i).copied().unwrap_or(false);
    let tail = if outputs {
        crate::shape::output_tail(row.output_json.as_deref(), row.tokens, theme)
    } else {
        None
    };
    Some(task_line(
        row,
        (view, &note, false),
        theme,
        0,
        (id_w, note.chars().count(), time_w),
        time.as_deref(),
        mark,
        tail.as_deref(),
    ))
}

/// The streamed close (#321): the OBS-E warnings (#410) + the sanity
/// cautions + the meter + the FRUIT block (A-2 · user gauntlet
/// 2026-07-31) + the failure card. The rows already spoke at their
/// settle — the plain final print never repeats them (a captured log
/// reads the run ONCE, top to bottom).
///
/// `notes` = the caller's composed fruit lines (`wrote output.md
/// (412B)` · `said "…"`) — byte sizes are the CALLER's stat (no I/O in
/// this crate); the rehearsal fact folds here so no closing surface can
/// forget it.
// `&Theme` to match the sink borrow that threads it here.
#[allow(clippy::trivially_copy_pass_by_ref)]
#[must_use]
pub fn stream_summary(view: &RunView, theme: &Theme, notes: &[String]) -> Vec<String> {
    let mut lines = warning_lines(view, theme);
    lines.extend(notice_lines(view, theme, None));
    lines.extend(caution_lines(view, theme));
    lines.push(plain_totals_line(view, theme));
    lines.push(meter_line(view, theme));
    lines.extend(
        notes
            .iter()
            .map(|n| format!("    {}", theme.paint(Role::Dim, n))),
    );
    if let Some(note) = crate::fruit::rehearsal_note(view) {
        lines.push(format!("    {}", theme.paint(Role::Dim, note)));
    }
    if view.cancelled {
        append_cancelled_card(&mut lines, view, theme);
    } else if view.verdict == Some(false) {
        append_failure_card(&mut lines, view, theme);
    } else if view.paused_task.is_some() {
        append_paused_card(&mut lines, view, theme);
    }
    lines
}

/// The pipe's totals line (#1244): the same FACTS the verdict card's
/// head + totals rows carry, in plain prose — task · wave · retry
/// tallies, the repair count when real, the token total when reported.
/// Colors and formatting may differ between faces; information may not
/// (P06: the card said `3 tasks · 3 waves · 0 retries` + `19 tok`, the
/// pipe said none of it). Wall + spend stay on the meter line below.
// `&Theme` to match the close's sibling line builders.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn plain_totals_line(view: &RunView, theme: &Theme) -> String {
    use std::fmt::Write as _;
    let mut row = format!(
        "{} · {} · {}",
        crate::vocab::count(view.main_task_count(), "task"),
        crate::vocab::count(crate::flow::wave_sizes(view).len(), "wave"),
        crate::vocab::count(view.retries as usize, "retry"),
    );
    if view.recovered_count() > 0 {
        let _ = write!(row, " · {} recovered", view.recovered_count());
    }
    let tokens: u64 = view.token_samples.iter().sum();
    if tokens > 0 {
        let _ = write!(row, " · {tokens} tok");
    }
    format!("  {}", theme.paint(Role::Dim, &row))
}

/// The wall-time cell for one row: a settled row's REAL duration (the
/// runtime-measured `duration_ms` · else the stamp span), a running or
/// retrying row's LIVE elapsed against the latest stamp the fold has
/// seen. Rows that never ran show nothing — never an invented number.
/// `live` is how long the live clock has drawn this row running (#2010):
/// its own timer, from its wave's dispatch, while the stream is still
/// mute about it.
fn row_wall(row: &TaskRow, view: &RunView, live: Option<u64>) -> Option<String> {
    if let Some(ran) = live {
        return Some(fmt_wall_ms(ran));
    }
    match row.state {
        TaskState::Ok | TaskState::Failed => row.wall_ms().map(fmt_wall_ms),
        // A paused gate reads like a running row frozen at the pause
        // stamp: the time it stood open before the run parked.
        TaskState::Running | TaskState::Retrying | TaskState::Paused => {
            let start = row.started_ms?;
            let now = view.last_ts_ms()?;
            Some(fmt_wall_ms(u64::try_from(now.saturating_sub(start)).ok()?))
        }
        TaskState::Pending | TaskState::Skipped | TaskState::Cancelled => None,
    }
}

/// The row's display note as printed: [`raw_display_note`] with its control and format
/// characters written as code points (#2058). A note is run text: an exec note names its
/// program from the rendered command. The storyboard measures its note column on this output,
/// so the columns stay aligned.
fn display_note(row: &TaskRow, view: &RunView) -> String {
    escape_controls(&raw_display_note(row, view)).into_owned()
}

/// The row's DISPLAY note — the skip-reason vocabulary over the raw
/// fold note. Three never-ran classes speak distinctly: a rehydrated
/// row says `cache hit (resume)`, a closed `when:` gate says `when:
/// false`, a dead-path cancellation says `blocked · <task> failed`
/// (naming the failed upstream when the run has exactly ONE failed
/// task — with several, ancestry is ambiguous from the stream alone,
/// so the honest generic `upstream failed` stays). Every other note
/// renders verbatim (the runtime's vocabulary is already teaching).
fn raw_display_note(row: &TaskRow, view: &RunView) -> String {
    if row.cached {
        return "cache hit (resume)".to_owned();
    }
    match (row.state, row.note.as_str()) {
        (TaskState::Skipped, "when: gate closed") => "when: false".to_owned(),
        (TaskState::Cancelled, "upstream failed") => {
            let failed: Vec<&str> = view
                .rows()
                .iter()
                .filter(|r| !view.is_cleanup(&r.id) && r.state == TaskState::Failed)
                .map(|r| r.id.as_str())
                .collect();
            match failed.as_slice() {
                [one] => format!("blocked · {one} failed"),
                _ => "blocked · upstream failed".to_owned(),
            }
        }
        // The GATE cancellation (#1198) — the runtime names the producer
        // whose settle closed the edge, and the producer's own row says
        // what it settled AS. Both were already on screen; the note
        // spoke neither, so `gate: an edge did not admit` was the whole
        // of what a reader got: no edge, no upstream, no outcome.
        //
        // The outcome is the load-bearing half. A gate closes when the
        // producer settled OUTSIDE the pass-set the binding admits, and
        // the case that reads as a contradiction is exactly the one that
        // says `ok`: a `tasks.X.error` binding admits {failure, skipped}
        // and a task that SUCCEEDED has no error to read, so the
        // consumer is a dead path. That is the gate working. Naming the
        // outcome is what turns it from a wall into a sentence.
        //
        // A producer that its OWN gate skipped is the one case that is no
        // block: the skip spreads to what waits on it. The row reads as a
        // skip (glyph, note and meter alike) and the record keeps its
        // `cancelled` status. A producer skipped over an ERROR (`on_error:
        // { skip: true }`) is not that case: its fallout stays `blocked`.
        (TaskState::Cancelled, GATE_CLOSED_NOTE) => {
            if let Some(producer) = view.skipped_upstream(&row.id) {
                return format!("skipped · {producer} was skipped");
            }
            match view.blocked_by(&row.id) {
                Some(producer) => {
                    let settled = view.rows().iter().find(|r| r.id == producer).map_or(
                        "never settled",
                        |r| match r.state {
                            TaskState::Ok => "ok",
                            TaskState::Failed => "failed",
                            TaskState::Skipped => "skipped",
                            // as the producer's own row reads
                            TaskState::Cancelled if view.skipped_upstream(producer).is_some() => {
                                "skipped"
                            }
                            TaskState::Cancelled => "blocked",
                            _ => "never settled",
                        },
                    );
                    format!("blocked · {producer} settled {settled} · no binding here admits that")
                }
                None => "blocked · an upstream settled outside what this task's bindings admit"
                    .to_owned(),
            }
        }
        // F-O1 · a task whose value is UNTRUSTED is not a clean success
        // to a reader: the storyboard names where the taint was born (an
        // ingress task · `inputs.<name>`), in the words every prose
        // surface shares (`RunView::integrity_note`). Never « recovered »:
        // that word belongs to the `task_recovered` frame, and a wave of
        // personas read it as a repair on runs that repaired nothing.
        // #1281 · a leash-stopped loop's row says how far it got — the
        // failed terminal's note is the start note (`agent · <model>`),
        // the journaled checkpoint carries the turns and the count.
        (TaskState::Failed, _) if row.agent.is_some() => match row.agent {
            Some(progress) => format!("{} · {}", row.note, progress.describe()),
            None => row.note.clone(),
        },
        _ => match view.integrity_note(row) {
            Some(born) => format!("{} · {born}", row.note),
            None => row.note.clone(),
        },
    }
}

/// The row's glyph — the render-level overrides: a cache-hit row is
/// Ok in the fold (the value is real) but reads as the skip family
/// (`↷` · it never ran HERE), so green stays reserved for work done; a
/// row cancelled only because its producer's own gate skipped it reads as
/// the skip it is ([`RunView::skipped_upstream`]), never as a block.
// `&Theme` to match the `task_line` borrow that threads it here.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn row_glyph(row: &TaskRow, (view, live): (&RunView, bool), theme: &Theme, tick: usize) -> String {
    if row.cached || view.skipped_upstream(&row.id).is_some() {
        return theme.glyph(TaskState::Skipped, tick);
    }
    // A RUNNING row animates in its verb's OWN motion (the website's
    // tile vocabulary: sampling · scanline · roundtrip · orbit), verb
    // from the started note — the same derivation as the chip column.
    // `live`: the task the live clock draws running (#2010) wears the
    // running glyph.
    if (row.state == TaskState::Running || live) && theme.animate && !theme.ascii {
        return theme.verb_spin(row_verb(row), tick);
    }
    // A row that succeeded only by recovering an error is not an unblemished tick, the stance
    // `verdict_frame` takes for the whole run: it wears the warn glyph, so a fan-out that reads
    // `0/4 ok · 4 recovered` is never painted as a green check (NIK-726).
    if row.state == TaskState::Ok && row.recovered && !live {
        return theme.paint(Role::Warn, if theme.ascii { "! " } else { "⚠ " });
    }
    theme.glyph(if live { TaskState::Running } else { row.state }, tick)
}

/// The verb word out of a row's started note (`infer · <model>` …).
fn row_verb(row: &TaskRow) -> Option<&str> {
    row.started_note
        .as_deref()
        .and_then(|n| n.split(" · ").next())
}

/// Assemble one storyboard row: glyph · id · dimmed note · then the
/// time/cost/tail/lane suffix, column-aligned on RAW (pre-paint) widths
/// so ANSI escapes never skew the layout. Rows with no suffix keep the
/// legacy shape exactly (no trailing padding).
// `&Theme` to match the `frame` borrow that threads it here — the same
// one-calling-convention rationale as `append_failure_card`. The 8th
// parameter is the optional output tail — the same clap-surface idiom
// the run verb carries; the display note rides beside the view it was
// derived from.
#[allow(clippy::trivially_copy_pass_by_ref, clippy::too_many_arguments)]
fn task_line(
    row: &TaskRow,
    (view, display_note, clocked): (&RunView, &str, bool),
    theme: &Theme,
    tick: usize,
    (id_w, note_w, time_w): (usize, usize, usize),
    time: Option<&str>,
    mark: bool,
    tail: Option<&str>,
) -> String {
    let mut note = display_note.to_owned();
    if row.state == TaskState::Running && !view.token_samples.is_empty() {
        let spark = theme.sparkline(&view.token_samples);
        if !spark.is_empty() {
            note = format!("{note} {spark}");
        }
    }
    // The verb chip (tokens-SSOT ◇▷◆✦) rides the INTERACTIVE surface
    // only (`accents` = Live TTY): every sober register keeps its exact
    // bytes. Derived from the started note's own vocabulary (`infer ·
    // <model>`); a not-yet-started row wears the dim placeholder so the
    // column never jitters.
    let chip = if theme.accents {
        row.started_note
            .as_deref()
            .and_then(|n| n.split(" \u{b7} ").next())
            .map_or_else(
                || theme.paint(Role::Dim, "\u{b7} "),
                |v| theme.verb_glyph(v),
            )
    } else {
        String::new()
    };
    let mut line = format!(
        "  {} {chip}{:<id_w$}  {}",
        if view.is_cleanup(&row.id) {
            format!(
                "{}{}",
                if theme.ascii { ">" } else { "↳" },
                row_glyph(row, (view, clocked), theme, tick)
            )
        } else {
            row_glyph(row, (view, clocked), theme, tick)
        },
        row.id,
        theme.paint(Role::Dim, &note),
    );
    let cost = row.cost_usd.map(|c| format!(" · {}", fmt_cost_usd(c)));
    if time.is_none() && cost.is_none() && !mark && tail.is_none() && !row.recovered {
        return line;
    }
    // Column pad computed on the RAW note (paint added escapes, the
    // sparkline may ride a running row — transient shift accepted).
    let pad = note_w.saturating_sub(display_note.chars().count());
    line.push_str(&" ".repeat(pad + 2));
    let slow = theme.accents && is_slow(row, view);
    let cell = duration_cell(theme, time, time_w);
    let cell_role = if slow { Role::Warn } else { Role::Dim };
    line.push_str(&theme.paint(cell_role, cell.trim_end()));
    if slow {
        line.push(' ');
        line.push_str(&theme.paint(Role::Warn, "slow"));
    }
    if let Some(cost) = cost {
        line.push_str(&theme.paint(Role::Dim, &cost));
    }
    // The repair fact (#319 · D-2026-07-08-N4): a row that settled
    // through `on_error.recover` says so — yellow, the retry family's
    // survived-incident colour (sober themes render it plain).
    if row.recovered {
        line.push_str(&theme.paint(Role::Warn, " · recovered"));
    }
    if let Some(tail) = tail {
        // Already painted by the shape module — one metadata unit.
        line.push_str("  ");
        line.push_str(tail);
    }
    if mark {
        line.push_str(&theme.paint(Role::Accent, if theme.ascii { " ||" } else { " ∥" }));
    }
    line
}

/// The SLOW threshold (nextest school · design §1.4): a settled task
/// whose wall time exceeds `max(2 × median settled duration, 30s)`
/// self-identifies. `None` until at least TWO tasks settled — a median
/// of one can only compare the task to itself. The 30s floor keeps
/// fast runs (mock demos · sub-second pipelines) accent-free: nothing
/// moves that doesn't inform.
fn slow_threshold_ms(view: &RunView) -> Option<u64> {
    let mut walls: Vec<u64> = view
        .rows()
        .iter()
        .filter(|r| matches!(r.state, TaskState::Ok | TaskState::Failed))
        .filter_map(TaskRow::wall_ms)
        .collect();
    if walls.len() < 2 {
        return None;
    }
    walls.sort_unstable();
    let median = walls[walls.len() / 2];
    Some(median.saturating_mul(2).max(30_000))
}

/// Does this row's REAL wall time cross the run's SLOW threshold?
/// Settled rows only — a running row's elapsed is still moving, its
/// verdict can wait for the terminal frame.
fn is_slow(row: &TaskRow, view: &RunView) -> bool {
    matches!(row.state, TaskState::Ok | TaskState::Failed)
        && slow_threshold_ms(view)
            .zip(row.wall_ms())
            .is_some_and(|(threshold, wall)| wall > threshold)
}

/// The duration cell: bare right-aligned (`  2.7s` · the sober
/// registers) or the nextest bracket form (`[  2.7s]`) under the
/// interactive accents. Width math happens on RAW text (paint comes
/// after) — ANSI never skews the column; a row without a duration
/// stays empty in both forms.
// `&Theme` to match the `task_line` borrow that threads it here.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn duration_cell(theme: &Theme, time: Option<&str>, time_w: usize) -> String {
    match (theme.accents, time) {
        (true, Some(t)) => format!("[{t:>time_w$}]"),
        (true, None) => String::new(),
        (false, t) => format!("{:>time_w$}", t.unwrap_or("")),
    }
}

/// Render the COMPACT final card (spec §3.5 `--quiet` · "final card only ·
/// errors always") — the one-line verdict + cost, plus the failure card when
/// the run failed. NO per-task storyboard. A run with no verdict yet (called
/// before the terminal frame) renders the header alone. The form-sanity
/// cautions ride even here: `--quiet` promised compactness, never a
/// green verdict that lies (the same stance as "errors always").
#[must_use]
pub fn verdict_frame(view: &RunView, theme: &Theme) -> Vec<String> {
    let mut lines = Vec::with_capacity(4);
    let glyph = match view.verdict {
        Some(true) if crate::fruit::recovered_ok(view) => {
            // Recovered is a success cause (exit 0) but not an unblemished
            // tick — persona 14 grepped the quiet headline and saw ✔.
            theme.paint(Role::Warn, if theme.ascii { "! " } else { "⚠ " })
        }
        Some(true) => theme.glyph(TaskState::Ok, 0),
        // #1438 · a cancelled run is a decision: the dim blocked glyph,
        // never the red cross.
        Some(false) if view.cancelled => theme.glyph(TaskState::Cancelled, 0),
        Some(false) => theme.glyph(TaskState::Failed, 0),
        None => theme.glyph(TaskState::Pending, 0),
    };
    let cost = spend_meter(view);
    #[allow(clippy::cast_precision_loss)] // display-only seconds
    let secs = view.elapsed_ms as f64 / 1000.0;
    lines.push(format!(
        "  {} {} · {} · {secs:.1}s · {cost}",
        glyph,
        theme.paint(Role::Strong, &view.workflow),
        crate::vocab::count(view.main_task_count(), "task"),
    ));
    lines.extend(caution_lines(view, theme));
    for row in view.rows().iter().filter(|row| view.is_cleanup(&row.id)) {
        lines.extend(stream_settled_line(view, &row.id, theme, false));
    }

    // Errors always (spec §3.5) — the same failure card the full frame emits,
    // appended so a quiet run still surfaces WHY it failed + the explain hint.
    if view.cancelled {
        append_cancelled_card(&mut lines, view, theme);
    } else if view.verdict == Some(false) {
        append_failure_card(&mut lines, view, theme);
    } else if view.paused_task.is_some() {
        append_paused_card(&mut lines, view, theme);
    }
    lines
}

/// The failure card (workflow-level detail + per-failed-row detail + the
/// `nika explain` hint). Shared by the full [`frame`] and the compact
/// [`verdict_frame`] so the two surfaces can never drift on a failure.
/// Presentation-only dedup: a builtin's content opens with its own spec
/// code AND the stamped headline prefixes the same code — the RENDERED
/// line says it once. The error DATA keeps both (the agent-repair oracle
/// reads the typed code from the raw string — the #392 CI lesson).
fn dedup_code_line(detail: &str) -> String {
    let Some(code) = detail.split_whitespace().find(|w| w.starts_with("NIKA-")) else {
        return detail.to_owned();
    };
    let opener = format!("{code} · ");
    match detail.find(&opener) {
        Some(first) => {
            let tail_at = first + opener.len();
            match detail[tail_at..].find(&opener) {
                Some(second) => {
                    let abs = tail_at + second;
                    format!("{}{}", &detail[..abs], &detail[abs + opener.len()..])
                }
                None => detail.to_owned(),
            }
        }
        None => detail.to_owned(),
    }
}

/// The paused card (ADR-099 rider) — the frame's own voice for a run
/// that parked at a human gate: the `◇` amber mark + the awaiting task.
/// A pause carries no wire code and earns no `fix:` hint — the lane
/// beside the frame teaches the exact resume command (epilogue seam).
// `&Theme` — the same one-calling-convention rationale as the failure card.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn append_paused_card(lines: &mut Vec<String>, view: &RunView, theme: &Theme) {
    let Some(task) = &view.paused_task else {
        return;
    };
    lines.push(String::new());
    lines.push(format!(
        "  {}{}",
        theme.glyph(TaskState::Paused, 0),
        theme.paint(
            Role::Strong,
            &format!("paused · awaiting an answer for `{task}`")
        ),
    ));
    if let Some(why) = view.paused_facts.asked_again.as_deref() {
        let pieces = escape_controls(why).chars().map(String::from).collect();
        push_wrapped(lines, theme, "asked again: ", pieces);
    }
    if let Some(question) = view.paused_message.as_deref().and_then(quoted_question) {
        push_wrapped(lines, theme, "question: ", question.pieces);
        if question.left_out > 0 {
            let missing = format!(
                "{} of the question · nika trace peek TRACE {task} prints it whole",
                crate::vocab::count(question.left_out, "character")
            );
            lines.push(format!(
                "    {}",
                crate::vocab::hint(*theme, "not shown", &missing)
            ));
        }
    }
    for (label, text) in view.paused_facts.lines() {
        let pieces = escape_controls(&text).chars().map(String::from).collect();
        push_wrapped(lines, theme, label, pieces);
    }
    let gate = if paused_on_agent(view, task) {
        PausedGate::Agent
    } else {
        PausedGate::Prompt(view.paused_mode.as_deref())
    };
    lines.push(format!(
        "    {}",
        crate::vocab::hint(*theme, "answer", &pause_answer_hint(task, gate))
    ));
}

/// What a run paused on: a `nika:prompt` (with its `mode:`), or an `agent`
/// task whose harness asked before an action outside its grants (NIKA-1806).
#[derive(Clone, Copy)]
enum PausedGate<'m> {
    Prompt(Option<&'m str>),
    Agent,
}

/// Whether the paused task is an `agent` task: its row's first started note
/// names the verb (`agent · <subject>`, the display contract's started note).
fn paused_on_agent(view: &RunView, task: &str) -> bool {
    view.rows().iter().any(|row| {
        row.id == task
            && row
                .started_note
                .as_deref()
                .is_some_and(|note| note.starts_with("agent ·"))
    })
}

/// The answer each gate binds, in the one command that gives it to the paused
/// run: `nika run --answer … FILE` would start another run, and is never
/// taught here. A confirm prompt (the stdlib default) takes a boolean, and the
/// resume binds `yes`/`no` to it as the TTY does, and so does what an agent's
/// harness asks. Input/choice take a string; teaching `=true` on those modes
/// burns the ticket (P11).
fn pause_answer_hint(task: &str, gate: PausedGate<'_>) -> String {
    let (value, takes) = match gate {
        PausedGate::Prompt(Some("input" | "choice")) => ("\"your answer\"", ""),
        PausedGate::Prompt(_) | PausedGate::Agent => ("true", "  (true or yes · false or no)"),
    };
    format!("nika run FILE --resume TRACE --answer {task}={value}{takes}")
}

/// The longest question the paused card prints, in characters of the
/// printed form (escapes included), before the closing `…`. A question a
/// workflow writes fits whole; one that carries a fetched page does not, and
/// the card then says how much it leaves out.
const QUESTION_MAX_CHARS: usize = 4_000;

/// The widest line the paused card draws, in characters.
const CARD_WIDTH: usize = 100;

/// What opens each line a wrap adds to the card: no text of a question opens
/// a line of its own.
const WRAP_MARK: &str = "| ";

/// A paused gate's question, ready to wrap.
struct QuotedQuestion {
    /// The printed form between its quotes, escape by escape and character by
    /// character: a line never breaks inside one.
    pieces: Vec<String>,
    /// How many characters of the question are not in it.
    left_out: usize,
}

/// A paused gate's question between quotes, or `None` when it holds nothing
/// printable. The text can carry content the run fetched, so nothing in it
/// may act on the terminal or pass unseen: whitespace of any kind (a newline,
/// a tab, a line separator) folds to one space; a control character (an
/// escape sequence's lead byte, a bell, DEL, a C1 code) and an invisible
/// format character (a bidirectional override, a zero-width character, a tag
/// character) print as a visible `\u{…}` escape; `"` and `\` are escaped, so
/// the text cannot close its quotes and append a line of its own. A question
/// past [`QUESTION_MAX_CHARS`] ends with `…`, never inside an escape, and what
/// it leaves out is counted.
fn quoted_question(message: &str) -> Option<QuotedQuestion> {
    let mut pieces = vec!["\"".to_owned()];
    let mut printed = 0;
    let mut left_out = 0;
    let mut blank = true;
    let message = message.trim();
    for (at, c) in message.char_indices() {
        let piece = if c.is_whitespace() {
            if blank {
                continue;
            }
            blank = true;
            " ".to_owned()
        } else {
            blank = false;
            match c {
                '"' => "\\\"".to_owned(),
                '\\' => "\\\\".to_owned(),
                c if c.is_control() || is_format_char(c) => format!("\\u{{{:x}}}", u32::from(c)),
                c => c.to_string(),
            }
        };
        let width = piece.chars().count();
        if printed + width > QUESTION_MAX_CHARS {
            left_out = message[at..].chars().count();
            break;
        }
        pieces.push(piece);
        printed += width;
    }
    if printed == 0 {
        return None;
    }
    if left_out > 0 {
        pieces.push("…".to_owned());
    }
    pieces.push("\"".to_owned());
    Some(QuotedQuestion { pieces, left_out })
}

/// Add `label` and `pieces` to the card, wrapped at [`CARD_WIDTH`]: after a
/// space where the line holds one, anywhere between two pieces otherwise.
/// Every added line opens with [`WRAP_MARK`], and the lines joined without it
/// are the text again.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn push_wrapped(lines: &mut Vec<String>, theme: &Theme, label: &str, pieces: Vec<String>) {
    const INDENT: &str = "    ";
    let mut open = label;
    let mut line: Vec<String> = Vec::new();
    let mut width = INDENT.len() + open.len();
    let mut push = |open: &str, line: &[String]| {
        let text = format!("{open}{}", line.concat());
        lines.push(format!("{INDENT}{}", theme.paint(Role::Dim, &text)));
    };
    for piece in pieces {
        let more = piece.chars().count();
        if width + more > CARD_WIDTH && !line.is_empty() {
            let after_space = line.iter().rposition(|piece| piece == " ");
            let rest = line.split_off(after_space.map_or(line.len(), |at| at + 1));
            push(open, &line);
            open = WRAP_MARK;
            width = INDENT.len() + open.len();
            width += rest
                .iter()
                .map(|piece| piece.chars().count())
                .sum::<usize>();
            line = rest;
        }
        line.push(piece);
        width += more;
    }
    push(open, &line);
}

/// The Unicode format characters (general category Cf): invisible, yet they
/// reorder what a terminal shows (the bidirectional controls), join or split
/// words unseen (the zero-width characters) or carry hidden text (the tags).
/// The run's fold of received words (`nika_kernel::ai::text::invisible`)
/// drops every one of them, so a notice line the run recorded prints here; a
/// test on each side pins the same sample list. `nika doctor --seats` and
/// `nika mcp approve` clean what they print with the kernel's `shown`, which
/// masks every control character and every character of
/// `nika_kernel::ai::text::invisible`; that set is exactly the format and
/// default-ignorable characters of Unicode 16.0.0: every character of this
/// table, and the variation selectors, Hangul fillers, Khmer inherent vowels
/// and reserved default-ignorable code points besides.
#[must_use]
pub fn is_format_char(c: char) -> bool {
    nika_types::text::is_format_char(c)
}

/// `text` as a terminal may print it: every control character (C0, DEL, C1, so an escape
/// sequence's ESC or CSI), every format character [`is_format_char`] names (a bidi override,
/// a zero-width space) and the line and paragraph separators (U+2028, U+2029) are written as
/// their code point, `\u{1b}`, and the rest is kept as it is.
/// Borrowed when there is nothing to escape. Text a run produced (a path a template rendered, a
/// file name an agent chose, a model's word) goes through this before it reaches a terminal.
///
/// A backslash is kept, so a Windows path reads as written; a name that holds the six
/// characters `\u{1b}` then prints like one holding the escape. The output can look escaped
/// where nothing was, and never hides a character. Default-ignorable characters outside the
/// control and format categories (a Hangul filler, a variation selector) are kept too.
#[must_use]
pub fn escape_controls(text: &str) -> std::borrow::Cow<'_, str> {
    nika_types::text::escape_controls(text)
}

/// The first `max` characters of text [`escape_controls`] wrote, with an escape `\u{..}` kept
/// whole or not at all: a cut after its `\`, its `\u`, its `{` or one of its digits drops what
/// was kept of it (#2058). Text of `max` characters or fewer comes back whole.
#[must_use]
pub fn clip_escaped(escaped: &str, max: usize) -> &str {
    let Some((end, _)) = escaped.char_indices().nth(max) else {
        return escaped;
    };
    let kept = &escaped[..end];
    match kept.rfind('\\') {
        Some(open)
            if "\\u{".starts_with(&kept[open..])
                || (kept[open..].starts_with("\\u{") && !kept[open..].contains('}')) =>
        {
            &kept[..open]
        }
        _ => kept,
    }
}

/// `text` escaped, in at most `cells` characters: past them its middle is cut, with a mark, so
/// that its end stays. An escape is kept whole or not at all.
#[must_use]
pub fn middle_cut(text: &str, cells: usize) -> String {
    let shown = escape_controls(text);
    if shown.chars().count() <= cells {
        return shown.into_owned();
    }
    let units: Vec<String> = (text.chars())
        .map(|c| escape_controls(c.encode_utf8(&mut [0; 4])).into_owned())
        .collect();
    let mut left = cells.saturating_sub(1);
    let (mut head, mut tail) = (0, units.len());
    while head < tail {
        // One from each end in turn, the start first.
        let at_head = head <= units.len() - tail;
        let next = if at_head { head } else { tail - 1 };
        let width = units[next].chars().count();
        if width > left {
            break;
        }
        left -= width;
        if at_head {
            head += 1;
        } else {
            tail -= 1;
        }
    }
    format!("{}…{}", units[..head].concat(), units[tail..].concat())
}

/// `text` over lines of at most `cells` characters, nothing left out: a line ends at a space,
/// else before the last `.` or `[` it holds, so that a reference breaks between two of its
/// parts, else where it is full.
#[must_use]
pub fn wrapped(text: &str, cells: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut rest = text;
    while rest.chars().count() > cells {
        let full = clip_escaped(rest, cells);
        let at = if rest[full.len()..].starts_with([' ', '.', '[']) {
            full.len()
        } else {
            (full.rfind(' '))
                .or_else(|| full.rfind(['.', '[']))
                .filter(|at| *at > 0)
                .unwrap_or(full.len())
        };
        if at == 0 {
            break;
        }
        lines.push(rest[..at].to_owned());
        rest = rest[at..].trim_start_matches(' ');
    }
    lines.push(rest.to_owned());
    lines
}

// `&Theme` (not by-value) to match the `frame`/`verdict_frame` borrow that
// threads it here — one calling convention across the render surface.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn append_failure_card(lines: &mut Vec<String>, view: &RunView, theme: &Theme) {
    if let Some(detail) = &view.workflow_detail {
        let detail = &dedup_code_line(detail);
        lines.push(String::new());
        push_card_detail(lines, theme, TaskState::Failed, detail);
        if let Some(code) = detail_code(detail) {
            lines.push(format!(
                "    {}",
                crate::vocab::hint(*theme, "fix", &format!("nika explain {code}"))
            ));
        }
    }
    for row in view.rows() {
        if row.state == TaskState::Failed && !row.detail.is_empty() {
            let detail = dedup_code_line(&row.detail);
            lines.push(String::new());
            push_card_detail(lines, theme, TaskState::Failed, &detail);
            // #1281 · « my cap worked » reads from the turns and the count,
            // not from the code alone.
            if let Some(progress) = row.agent {
                lines.push(format!(
                    "    {}",
                    theme.paint(Role::Dim, &format!("agent · {}", progress.describe()))
                ));
            }
            if let Some(code) = detail_code(&detail) {
                lines.push(format!(
                    "    {}",
                    crate::vocab::hint(*theme, "fix", &format!("nika explain {code}"))
                ));
            }
        }
    }
}

/// Push a card's detail (#2055): one line per line of the detail, each with its control and
/// format characters written as code points ([`escape_controls`]). A detail is run text: an
/// engine error can carry a tool's own words (an exec's stderr, a fetch's error body). One card
/// line per detail line also keeps the frame's line count true, so a live redraw climbs every
/// row the card took.
// `&Theme` to match the frame borrows that thread it here.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn push_card_detail(lines: &mut Vec<String>, theme: &Theme, state: TaskState, detail: &str) {
    let mut shown = detail.lines().map(escape_controls);
    let first = shown.next().unwrap_or_default();
    lines.push(format!(
        "  {}{}",
        theme.glyph(state, 0),
        theme.paint(Role::Strong, &first),
    ));
    for line in shown {
        lines.push(format!("    {}", theme.paint(Role::Strong, &line)));
    }
}

/// The spec code a detail names, for the card's `nika explain` hint: its first `NIKA-` word,
/// cut where a code's characters end, so punctuation or a control character glued to the
/// word never reaches the hint (#2055).
fn detail_code(detail: &str) -> Option<&str> {
    let word = detail.split_whitespace().find(|w| w.starts_with("NIKA-"))?;
    let end = word
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .unwrap_or(word.len());
    Some(&word[..end])
}

/// The cancelled card (#1438): the operator's cancellation is a decision,
/// never a defect · dim, no explain hint, the terminal's detail names what
/// completed and what never started.
// `&Theme` to match the frame borrows that thread it here.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn append_cancelled_card(lines: &mut Vec<String>, view: &RunView, theme: &Theme) {
    let detail = view
        .workflow_detail
        .as_deref()
        .unwrap_or("cancelled by the operator");
    lines.push(String::new());
    push_card_detail(lines, theme, TaskState::Cancelled, detail);
}

/// Extend a meter line with rule dashes to a stable width.
/// The run-level spend string — the ONE composition both the footer
/// meter and the verdict card speak: `X of ≤Y` against a static
/// ceiling when one is known, and a `≥ … (N unpriced)` marker when
/// part of the run carried no meterable price (a partial total must
/// never read as complete).
fn spend_meter(view: &RunView) -> String {
    // Nothing metered is a WORD, never a zero nobody metered (ADR-128 ·
    // unknown cost is not zero): `unmetered` for a rehearsal or a local
    // path, `unpriced` when calls ran without a meterable price.
    if !metered(view) {
        let word = unmetered_word(view);
        return match view.ceiling_usd {
            Some(c) => format!("{word} · ≤{}", fmt_cost_usd(c)),
            None => word,
        };
    }
    let base = match view.ceiling_usd {
        Some(c) => format!("{} of ≤{}", fmt_cost_usd(view.cost_usd), fmt_cost_usd(c)),
        None => fmt_cost_usd(view.cost_usd),
    };
    if view.unpriced_calls > 0 {
        format!("≥ {base} ({} unpriced)", view.unpriced_calls)
    } else {
        base
    }
}

/// Whether any spend was metered: a priced call folded live, or a total
/// the terminal frame carried (a billed attempt whose task settled failed
/// rides only there).
pub(crate) fn metered(view: &RunView) -> bool {
    view.priced_calls > 0 || view.cost_usd > 0.0
}

/// The word for a run nobody metered: `unpriced (N calls)` when calls ran
/// without a meterable price, `unmetered` otherwise.
pub(crate) fn unmetered_word(view: &RunView) -> String {
    if view.unpriced_calls > 0 {
        let s = if view.unpriced_calls == 1 { "" } else { "s" };
        format!("unpriced ({} call{s})", view.unpriced_calls)
    } else {
        "unmetered".to_owned()
    }
}

fn pad_rule(text: &str, width: usize) -> String {
    let len = text.chars().count();
    if len >= width {
        return text.to_owned();
    }
    let mut out = String::with_capacity(width * 3);
    out.push_str(text);
    out.extend(std::iter::repeat_n('─', width - len));
    out
}

#[cfg(test)]
#[path = "render_tests.rs"]
mod tests;
