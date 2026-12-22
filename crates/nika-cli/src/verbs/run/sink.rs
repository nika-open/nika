// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Live TTY folding and the finalized trace epilogue. Journal writing lives in
//! `nika_dap::journal`; every lane consumes the same typed runtime stream.

use std::io::Write;

use nika_event::Event;
use nika_runtime::EventSink;
use nika_types::cancel::CancelCtx;
use nika_types::id::ExecutionId;

use nika_dap::journal::TraceFileSink;

use crate::display::render::{stream_header, stream_settled_line, stream_summary};
use crate::display::state::str_field;
use crate::{RunView, Theme, frame, frame_with_outputs, verdict_frame};

/// How the live fold reaches the terminal (spec §3.5 reduced surfaces).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum RenderMode {
    /// Rich TTY: in-place repaint per event (cursor control · the default).
    Live,
    /// Plain: silent fold, ONE final storyboard frame (no animation · no
    /// cursor escapes) — `--no-progress` and the piped/CI default.
    Plain,
    /// Interactive thread: stream task settles, then let the outer thread
    /// place the resolved answer in its conversation.
    Thread,
    /// Quiet: silent fold, the COMPACT verdict card only (errors always) —
    /// `--quiet`.
    Quiet,
}

/// Fold events into the live [`RunView`]; spinner ticks repaint only Live.
pub struct FoldSink<W: Write> {
    writer: W,
    theme: Theme,
    view: RunView,
    /// Selected render surface (spec §3.5).
    mode: RenderMode,
    /// Paint the shape tails (`→ {…} · 312B · 90 tok`) on completed rows.
    /// The interactive-TTY comprehension surface — the run verb enables it
    /// for `Live` only (pipes · CI · `--no-outputs` stay byte-unchanged).
    outputs: bool,
    /// Gates trace-only teaching when journaling is disabled.
    trace_recorded: bool,
    /// The folder of the trace written, once it is known: named by the close
    /// when it is another project's.
    trace_folder: Option<std::path::PathBuf>,
    /// The workflow path this fold is narrating — try rehearsals stage
    /// under `nika-try-<slug>/` and the fruit card must not name a
    /// discarded write (C12).
    source_path: Option<String>,
    /// The explore teaching line (#1244) — set by the run verb, printed
    /// at the PLAIN close so a piped user learns the machine surfaces.
    explore: Option<String>,
    /// The workflow's outputs previewed (#2414) — set by the run verb once
    /// the run settled, printed among the PLAIN close's notes; empty under
    /// `--no-outputs`.
    output_previews: Vec<String>,
    /// What the plain close says about its counts, first of its notes
    /// ([`super::card_notes::beside_the_counts`]).
    count_notes: Vec<String>,
    /// The files the run wrote over one that was already there
    /// ([`super::card_notes::written_over`]), for the plain close.
    stood: std::collections::BTreeSet<String>,
    /// The run's re-invocation flags (`--var` · `--model` …), for the
    /// taught line a paused `nika try` room speaks (#1633).
    resume_carry: String,
    /// Lines painted by the previous frame.
    last_lines: usize,
    /// The rows those lines took on screen ([`rows_taken`]): the redraw climbs this many, so a
    /// line the window wrapped is cleared with the rest of the frame (#2041).
    last_rows: usize,
    /// The widest of those lines, in terminal cells: a line wider than the window wraps into
    /// rows the frame does not count.
    last_width: usize,
    /// The spinner phase — advanced by the timer rider, read by every
    /// repaint (events repaint at the CURRENT phase, never reset it).
    tick: usize,
    /// The first frame's stamp and the instant it arrived: the anchor the
    /// timer rider reads the live clock from (#2010), `Instant` time added
    /// to that stamp, in the stream's unix ms.
    opened: Option<(i64, std::time::Instant)>,
    /// The live clock reading the last reduced-motion repaint showed (unix
    /// ms): without motion the timer repaints once a second, not ten times.
    clock_painted_ms: Option<i64>,
    /// Whether the timer drives the live clock (default on): off when the
    /// run's stamps keep a time base of their own (`entropy: none` or
    /// `seeded` in `run:`, 10 ms per event), which `Instant` time added to
    /// the first stamp would contradict.
    live_clock: bool,
    /// The run's cancellation, as the signal listener flips it. Once the
    /// operator asked, the timer stops repainting (the listener's notice
    /// below the frame stays on screen) and every repaint until the
    /// terminal frame ends on the [`CANCELLING`] line.
    cancel: Option<CancelCtx>,
    /// What the terminal lets a timer repaint do (`TERM` · window height).
    screen: Screen,
    /// The LIVING MAP's topology — the checked projection the run verb
    /// injects before driving. Every Live repaint redraws the wire art
    /// with each node painted by its CURRENT state (the same geometry
    /// `graph --format ascii` speaks); runs whose shape the wire law
    /// refuses fall back to the frame's own wave-column line.
    map: Option<(crate::verbs::graph::GraphDoc, Vec<Vec<usize>>)>,
    error: Option<std::io::Error>,
}

/// The line a Live frame ends on once the operator asked to cancel and
/// until the terminal frame: the signal listener's own notice sits below
/// the frame, where the next event repaint can clear it.
const CANCELLING: &str = "cancelling · Ctrl-C again to abort";

/// The terminal facts a TIMER repaint obeys, as the run verb read them
/// (#2010). Redrawing in place needs cursor motion, which a dumb or unnamed
/// terminal may not have, and a frame the window holds whole, row for row:
/// a taller one, or one whose lines wrap in a narrow pane, takes more rows
/// than it counts and leaves stale rows behind on every redraw. Event
/// repaints keep their contract, one per frame whatever the screen.
#[derive(Debug, Clone, Copy)]
pub(super) struct Screen {
    /// `TERM` is `dumb`, empty or unset.
    pub(super) dumb: bool,
    /// The window's `(columns, rows)`, asked at each timer beat (a window
    /// can change mid-run): `None` when unknown, which refuses nothing.
    pub(super) size: fn() -> Option<(u16, u16)>,
}

/// Whether `TERM` names a terminal a timer repaint cannot trust with cursor motion: `dumb`, and
/// also an empty or unset one, which names no terminal at all (ADR-139 §3 names `TERM=dumb`
/// for the renderer; a timer repaint is the narrower act and refuses both).
pub(super) fn dumb_term(term: Option<&str>) -> bool {
    term.is_none_or(|t| t.is_empty() || t == "dumb")
}

/// No window reading: the screen facts of a fold nobody described.
const fn unknown_size() -> Option<(u16, u16)> {
    None
}

/// The narrowest window a timer repaint redraws in. The frame's widest line is not the only
/// limit: a running row ends in its note and its timer, and in a pane narrower than the
/// classic 80-column terminal those wrap as soon as a task note is a few words long, so the
/// count of rows the cursor climbs would be wrong. 80 is the width the live view is drawn for;
/// below it only events repaint, and each one paints a complete frame.
const TIMER_MIN_COLUMNS: u16 = 80;

/// The cells the widest of `lines` takes on screen ([`nika_tui::terminal::painted_width`]).
fn widest(lines: &[String]) -> usize {
    lines
        .iter()
        .map(|line| nika_tui::terminal::painted_width(line))
        .max()
        .unwrap_or(0)
}

/// The terminal rows `lines` take in a window of `size` (#2041): one per line, and for a line
/// wider than the window the rows it wraps into, `ceil(width / columns)`. A line exactly as
/// wide as the window keeps one row (deferred wrap, as [`holds_frame`] assumes). An unknown
/// size counts one row per line.
///
/// The width is [`widest`]'s measure, the wider reading of an emoji sequence, so a terminal
/// that draws a sequence as one glyph can take a row less than counted. The redraw then climbs
/// one row too many and clears a line above the frame: on every redraw while the miscount
/// lasts, one more line above the frame, up to the window's top. Counting too few would leave
/// a frame line behind on every redraw. A window resized between two paints reflows the frame
/// on its own terms, which no count made at paint time can follow.
fn rows_taken(lines: &[String], size: Option<(u16, u16)>) -> usize {
    let Some(columns) = size
        .map(|(columns, _)| usize::from(columns))
        .filter(|c| *c > 0)
    else {
        return lines.len();
    };
    lines
        .iter()
        .map(|line| {
            nika_tui::terminal::painted_width(line)
                .div_ceil(columns)
                .max(1)
        })
        .sum()
}

/// Whether a window of `size` holds a frame of `lines` lines whose widest takes `width`
/// cells, row for row: more rows than lines (the cursor climbs `lines` rows from the one
/// below the frame), at least [`TIMER_MIN_COLUMNS`] columns, and none narrower than the
/// widest line. An unknown size refuses nothing.
fn holds_frame(size: Option<(u16, u16)>, lines: usize, width: usize) -> bool {
    size.is_none_or(|(columns, rows)| {
        usize::from(rows) > lines && columns >= TIMER_MIN_COLUMNS && usize::from(columns) >= width
    })
}

/// The shared handle the spinner rider and the event stream both hold —
/// the heartbeat's `Arc<Mutex<…>>` precedent applied to the fold. On the
/// run's current-thread executor the two never contend for real (the
/// rider only runs at await points); the lock is the proof, not a hot
/// path.
pub(super) type SharedFold<W> = std::sync::Arc<std::sync::Mutex<FoldSink<W>>>;

/// The [`EventSink`] face of a shared fold — lock, apply, repaint. A
/// poisoned lock (another holder panicked) goes silent: the render is
/// best-effort by contract, the verdict never rides here.
pub(super) struct FoldHandle<W: Write>(pub(super) SharedFold<W>);

/// Root-execution decorator for every projection of the runtime stream.
///
/// Event IDs remain minted by the runtime stamper. This seam only attaches
/// the already-admitted execution identity before the event fans out to the
/// human, JSON, and journal lanes.
pub(super) struct ExecutionSink<S> {
    inner: S,
    execution: ExecutionId,
    diagnostic: nika_event::settlement::TerminalDiagnostic,
}

impl<S> ExecutionSink<S> {
    pub(super) const fn new(inner: S, execution: ExecutionId) -> Self {
        Self {
            inner,
            execution,
            diagnostic: nika_event::settlement::TerminalDiagnostic::new(execution),
        }
    }

    pub(super) fn into_inner(self) -> S {
        self.inner
    }

    pub(super) fn into_publication_parts(self) -> (S, nika_event::settlement::TerminalDiagnostic) {
        (self.inner, self.diagnostic)
    }
}

impl<S: EventSink> EventSink for ExecutionSink<S> {
    fn emit(&mut self, event: Event) {
        let event = event.with_execution(self.execution);
        self.diagnostic.observe(&event);
        self.inner.emit(event);
    }
}

impl<W: Write> EventSink for FoldHandle<W> {
    fn emit(&mut self, event: Event) {
        if let Ok(mut fold) = self.0.lock() {
            fold.emit(event);
        }
    }
}

/// The timer rider — ticks the shared fold ~10×/s while the run sits
/// at an await point (exactly the provider/subprocess wait a frozen
/// frame misreads as a hang): the live clock moves and the spinner
/// turns. It stops for good once the operator asks to cancel, so the
/// listener's notice stays on screen (the fold refuses timer repaints
/// from then on too). The caller aborts it the moment the run settles;
/// the executor's drop reaps it regardless.
pub(super) fn spawn_spinner<W: Write + Send + 'static>(
    fold: SharedFold<W>,
    cancel: CancelCtx,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_millis(100));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        tick.tick().await; // the immediate first tick is not a frame
        loop {
            tick.tick().await;
            if cancel.is_cancelled() {
                return;
            }
            match fold.lock() {
                Ok(mut fold) => fold.spin(),
                Err(_) => return, // poisoned — best-effort silence
            }
        }
    })
}

impl FoldSink<std::io::Stderr> {
    /// A fold on stderr that takes the process-wide stderr lock one write at
    /// a time, never for the run: the Ctrl-C notices and the egress journal
    /// write stderr from their own threads while the run works, and a fold
    /// holding the lock kept them waiting until the run ended (a second
    /// Ctrl-C could not abort).
    pub(super) fn on_stderr(theme: Theme, mode: RenderMode) -> Self {
        Self::new(std::io::stderr(), theme, mode)
    }
}

impl<W: Write> FoldSink<W> {
    /// Wrap a writer + the resolved theme + the render mode. `Live` does the
    /// in-place repaint (TTY); `Plain`/`Quiet` fold silently for the caller's
    /// final-frame print.
    pub fn new(writer: W, theme: Theme, mode: RenderMode) -> Self {
        Self {
            writer,
            theme,
            view: RunView::new(),
            mode,
            outputs: false,
            trace_recorded: true,
            trace_folder: None,
            source_path: None,
            explore: None,
            output_previews: Vec::new(),
            count_notes: Vec::new(),
            stood: std::collections::BTreeSet::new(),
            resume_carry: String::new(),
            last_lines: 0,
            last_rows: 0,
            last_width: 0,
            tick: 0,
            opened: None,
            clock_painted_ms: None,
            live_clock: true,
            cancel: None,
            screen: Screen {
                dumb: false,
                size: unknown_size,
            },
            map: None,
            error: None,
        }
    }

    /// One timer beat: read the live clock off the first frame's anchor
    /// and hand it to [`Self::spin_at`]. Before the first frame there is
    /// nothing to time.
    pub(super) fn spin(&mut self) {
        let Some((first_ms, at)) = self.opened else {
            return;
        };
        let ran = i64::try_from(at.elapsed().as_millis()).unwrap_or(i64::MAX);
        self.spin_at(first_ms.saturating_add(ran));
    }

    /// One timer beat at `now_ms` (the stream's unix ms). A task's frames
    /// reach the fold only at its settle, so the view is mute while it
    /// runs (#2010): the beat sets the live clock, which moves the elapsed
    /// readout and draws the task the runtime dispatched first, then
    /// repaints the Live surface while the run is open. An animated theme
    /// repaints on every beat (the spinner turns); under reduced motion
    /// (`NIKA_REDUCED_MOTION`) once a second, so the readout still moves.
    /// A settled screen never churns: past its terminal frame the view
    /// ignores the clock. No beat repaints once the operator asked to
    /// cancel, nor on a screen that cannot redraw in place
    /// ([`Self::timer_redraws_in_place`]), nor when the frame the beat would
    /// paint does not fit the window ([`holds_frame`]); with the clock off (stamps of
    /// their own time base) a beat only turns a running row's spinner.
    pub(super) fn spin_at(&mut self, now_ms: i64) {
        if self.mode != RenderMode::Live
            || self.error.is_some()
            || self.cancel.as_ref().is_some_and(CancelCtx::is_cancelled)
        {
            return;
        }
        // The clock is set even when the screen refuses the redraw: the
        // next event repaint then shows the reading the beat took.
        let open = self.live_clock && self.view.set_live_now(now_ms);
        let running = self
            .view
            .rows()
            .iter()
            .any(|r| r.state == crate::TaskState::Running);
        if !open && !running {
            return;
        }
        if !self.timer_redraws_in_place() {
            return;
        }
        if self.theme.animate {
            self.tick = self.tick.wrapping_add(1);
        } else if !open
            || self
                .clock_painted_ms
                .is_some_and(|at| now_ms.saturating_sub(at) < 1_000)
        {
            return;
        }
        // The frame this beat would paint is judged too: a timer column that gains a digit
        // (`9.9s` → `10.0s`) widens it, and a frame that would wrap is never painted in place.
        let lines = self.frame_lines();
        if !holds_frame((self.screen.size)(), lines.len(), widest(&lines)) {
            return;
        }
        self.clock_painted_ms = Some(now_ms);
        if let Err(e) = self.paint(&lines) {
            self.error = Some(e);
        }
    }

    /// Whether a timer repaint can redraw the last frame in place: never on
    /// a dumb or unnamed terminal, and only while the window holds that
    /// frame row for row ([`holds_frame`]). Event repaints keep the limit
    /// of a frame wider or taller than the window.
    fn timer_redraws_in_place(&self) -> bool {
        !self.screen.dumb && holds_frame((self.screen.size)(), self.last_lines, self.last_width)
    }

    /// Whether the timer drives the live clock (#2010 · default on). The
    /// run verb turns it off when the run's stamps keep a time base of
    /// their own (`run.entropy: none | seeded`).
    pub(super) fn set_live_clock(&mut self, on: bool) {
        self.live_clock = on;
    }

    /// The run's cancellation: from the operator's ask on, the timer stops
    /// repainting and every repaint until the terminal frame ends on the
    /// [`CANCELLING`] line.
    pub(super) fn set_cancel(&mut self, cancel: CancelCtx) {
        self.cancel = Some(cancel);
    }

    /// The terminal facts timer repaints obey ([`Screen`]).
    pub(super) fn set_screen(&mut self, screen: Screen) {
        self.screen = screen;
    }

    /// The tasks that invoke `nika:prompt`: the live clock never draws one
    /// running ([`RunView::set_prompt_tasks`]).
    pub(super) fn set_prompt_tasks(&mut self, tasks: std::collections::BTreeSet<String>) {
        self.view.set_prompt_tasks(tasks);
    }

    /// The operator asked to cancel and the run has not reached its
    /// terminal frame (completed · failed · cancelled · paused).
    fn cancelling(&self) -> bool {
        self.cancel.as_ref().is_some_and(CancelCtx::is_cancelled)
            && self.view.verdict.is_none()
            && !self.view.cancelled
            && self.view.paused_task.is_none()
    }

    /// Enable the shape tails on completed rows (the interactive-TTY
    /// comprehension surface). Off by default — every existing register
    /// keeps its exact bytes until a caller opts in.
    pub fn show_outputs(&mut self, on: bool) {
        self.outputs = on;
    }

    /// The workflow's outputs previewed (#2414), for the PLAIN close.
    pub(super) fn set_output_previews(&mut self, previews: Vec<String>) {
        self.output_previews = previews;
    }

    /// Hand the plain close its words beside the counts.
    pub(super) fn set_count_notes(&mut self, notes: Vec<String>) {
        self.count_notes = notes;
    }

    /// Hand the plain close the files the run wrote over one that was already there.
    pub(super) fn set_stood(&mut self, stood: std::collections::BTreeSet<String>) {
        self.stood = stood;
    }

    /// Declare whether this run records a trace journal (default true) —
    /// the disabled-journal lanes (`examples run` · `--no-trace-file`)
    /// turn it off so the close never teaches a door to a file that was
    /// deliberately never written.
    pub fn set_trace_recorded(&mut self, on: bool) {
        self.trace_recorded = on;
    }

    /// Name the folder the run's trace was written in.
    pub fn set_trace_folder(&mut self, folder: Option<&std::path::Path>) {
        self.trace_folder = folder.map(std::path::Path::to_path_buf);
    }

    /// Where the close says the trace is: no folder known is the run's own.
    fn recorded(&self) -> super::trace_home::Recorded<'_> {
        match &self.trace_folder {
            Some(folder) if self.trace_recorded => super::trace_home::Recorded::of(Some(folder)),
            _ => self.trace_recorded.into(),
        }
    }

    /// Set the machine-surface hint printed by the plain close.
    pub fn set_explore_hint(&mut self, line: String) {
        self.explore = Some(line);
    }

    /// Pin the workflow path so the fruit card can detect a try room.
    pub fn set_source_path(&mut self, path: impl Into<String>) {
        self.source_path = Some(path.into());
    }

    /// The run's re-invocation carry, re-supplied by a paused try room's
    /// door. A try room only runs under a rehearsal binding, whose carry is
    /// the try verb's own flags (`InputBindings::Rehearsal`).
    pub(super) fn set_resume_carry(&mut self, carry: &str) {
        carry.clone_into(&mut self.resume_carry);
    }

    /// The folded view (the caller renders the FINAL frame + the failure
    /// card from it after the run · the verdict lives here).
    pub fn view(&self) -> &RunView {
        &self.view
    }

    /// Inject the static wave plan (task ids per wave · from the check
    /// report) — feeds the ∥ lane markers + the DAG-shape glyph. Side
    /// information only: the fold itself never changes.
    pub fn set_plan(&mut self, waves: Vec<Vec<String>>) {
        self.view.set_plan(waves);
    }

    /// Print the final frame once (the `Plain`/`Quiet` lanes · the caller
    /// calls this after the run · a no-op buffered error stays buffered).
    /// `Quiet` paints the compact verdict card; `Plain` CLOSES its
    /// narration (#321 — the rows spoke at settle · the meter + the
    /// failure card end the story, never a repeated storyboard).
    pub fn print_final(&mut self) {
        if self.error.is_some() {
            return;
        }
        let lines = match self.mode {
            RenderMode::Quiet => verdict_frame(&self.view, &self.theme),
            RenderMode::Thread => Vec::new(),
            // The plain close carries the FRUIT block (A-2): the files
            // the run materialized + the model's last word — composed
            // here (sizes are a stat, the display crate holds no I/O).
            RenderMode::Plain => {
                // Only a staged try room is a rehearsal to own — a workspace
                // path printed « to own the file: nika compile <path> » (#1587).
                let mut notes = self.count_notes.clone();
                notes.extend(super::epilogue::fruit_notes(
                    &self.view,
                    self.recorded(),
                    self.source_path
                        .as_deref()
                        .and_then(super::example::try_rehearsal_slug),
                    &self.stood,
                ));
                notes.extend(self.output_previews.iter().cloned());
                let mut lines = stream_summary(&self.view, &self.theme, &notes);
                // #1244 · the explore hint closes the pipe story too.
                lines.extend(self.explore.as_ref().map(|h| format!("  {h}")));
                lines
            }
            _ if self.outputs => frame_with_outputs(&self.view, &self.theme, 0),
            _ => frame(&self.view, &self.theme, 0),
        };
        for line in &self.with_try_door(lines) {
            if let Err(e) = writeln!(self.writer, "{line}") {
                self.error = Some(e);
                return;
            }
        }
        if let Err(e) = self.writer.flush() {
            self.error = Some(e);
        }
    }

    /// #1633 · a paused `nika try` rehearsal answers on the try door: the
    /// card's `nika run … FILE` names a room the verb discards.
    fn with_try_door(&self, lines: Vec<String>) -> Vec<String> {
        match (
            self.view.paused_task.as_deref(),
            self.source_path.as_deref(),
        ) {
            (Some(task), Some(path)) => {
                super::example::try_answer_door(path, task, &self.resume_carry, lines)
            }
            _ => lines,
        }
    }

    /// The buffered write error, if any.
    pub fn into_error(self) -> Option<std::io::Error> {
        self.error
    }

    /// Take the buffered write error out of a SHARED fold (the spinner
    /// arc keeps ownership behind the lock — `into_error`'s by-value
    /// twin for that seam).
    pub(super) fn take_error(&mut self) -> Option<std::io::Error> {
        self.error.take()
    }

    /// Inject the run's checked topology — the living map draws from the
    /// NEXT repaint on. Live surface only; sober modes never store it.
    pub fn set_map(&mut self, doc: crate::verbs::graph::GraphDoc, waves: Vec<Vec<usize>>) {
        if self.mode == RenderMode::Live && self.theme.accents {
            self.view.external_map = true;
            self.map = Some((doc, waves));
        }
    }

    /// The wire art with every node painted by its current state —
    /// `None` when no topology was injected or the wire law refuses the
    /// shape (the frame's own wave-column line covers that run).
    fn living_map(&self) -> Option<String> {
        use crate::display::state::TaskState;
        let (doc, waves) = self.map.as_ref()?;
        let states: std::collections::BTreeMap<&str, &crate::display::state::TaskRow> = self
            .view
            .rows()
            .iter()
            .map(|r| (r.id.as_str(), r))
            .collect();
        let theme = self.theme;
        let tick = self.tick;
        // The task the live clock draws running (#2010): its frames have
        // not arrived, so its row is still pending, and the map draws it
        // as the rows below do.
        let live = self.view.in_flight().map(|(id, _)| id);
        // Zero-alloc live probe: the rows ARE the state — a 10 Hz repaint
        // asks, it never copies.
        let rows = self.view.rows();
        let running = |id: &str| {
            let row = rows.iter().find(|r| r.id == id);
            live == Some(id) || row.is_some_and(|r| r.state == TaskState::Running)
        };
        let graph = crate::wires::wire_graph(doc, waves);
        crate::wires::render_with(
            &graph,
            theme,
            &move |id, verb| {
                let row = states.get(id).copied();
                if live == Some(id) {
                    return (
                        theme.verb_spin(Some(verb), tick),
                        theme.paint(crate::display::theme::Role::Strong, id),
                    );
                }
                match row.map(|r| &r.state) {
                    Some(TaskState::Running) => (
                        theme.verb_spin(Some(verb), tick),
                        theme.paint(crate::display::theme::Role::Strong, id),
                    ),
                    Some(TaskState::Ok) => (
                        theme.verb_glyph(verb),
                        theme.paint(crate::display::theme::Role::Good, id),
                    ),
                    Some(TaskState::Failed) => (
                        theme.verb_glyph(verb),
                        theme.paint(crate::display::theme::Role::Bad, id),
                    ),
                    Some(TaskState::Skipped | TaskState::Cancelled) => (
                        theme.paint(crate::display::theme::Role::Dim, "⊘ "),
                        theme.paint(crate::display::theme::Role::Dim, id),
                    ),
                    _ => (
                        theme.paint(crate::display::theme::Role::Dim, "· "),
                        theme.paint(crate::display::theme::Role::Dim, id),
                    ),
                }
            },
            Some((&running, tick)),
        )
    }

    fn repaint(&mut self) -> std::io::Result<()> {
        // Move the cursor up over the previous frame and clear from there
        // down (ANSI · the spinner family). TTY-only — `emit` gates this.
        // A REDRAW rides inside a DEC-2026 synchronized-output frame
        // (`CSI ?2026h … ?2026l`): kitty/WezTerm/Ghostty/Rio hold the
        // screen until the frame closes (no clear-then-paint flicker);
        // every other terminal ignores the pair (zero-cost no-op). The
        // FIRST paint appends without clearing — nothing can tear, so it
        // stays escape-free (the first-frame law the tests pin). A write
        // error mid-frame leaves the pair unclosed once, harmlessly: the
        // sink goes silent (buffered error) and DEC-2026 terminals
        // time the frame out on their own.
        let lines = self.frame_lines();
        self.paint(&lines)
    }

    /// The live frame as the next repaint draws it: the storyboard (with outputs when asked),
    /// led by the living map, the try door, and the cancelling line once asked.
    fn frame_lines(&self) -> Vec<String> {
        let mut lines = if self.outputs {
            frame_with_outputs(&self.view, &self.theme, self.tick)
        } else {
            frame(&self.view, &self.theme, self.tick)
        };
        if let Some(art) = self.living_map() {
            // The map leads the frame — blank-separated, repainted with
            // the storyboard so the running node's motion turns in place.
            let mut led: Vec<String> = art.lines().map(str::to_owned).collect();
            led.push(String::new());
            led.extend(lines);
            lines = led;
        }
        let mut lines = self.with_try_door(lines);
        if self.cancelling() {
            let role = crate::display::theme::Role::Warn;
            lines.push(format!("  {}", self.theme.paint(role, CANCELLING)));
        }
        lines
    }

    /// Paint `lines` over the previous frame (see [`Self::repaint`]), and remember the lines,
    /// the rows and the widest line it took.
    fn paint(&mut self, lines: &[String]) -> std::io::Result<()> {
        let redraw = self.last_lines > 0;
        if redraw {
            write!(self.writer, "\x1b[?2026h")?;
            write!(self.writer, "\x1b[{}A", self.last_rows)?;
            write!(self.writer, "\x1b[0J")?;
        }
        for line in lines {
            writeln!(self.writer, "{line}")?;
        }
        if redraw {
            write!(self.writer, "\x1b[?2026l")?;
        }
        self.last_lines = lines.len();
        self.last_rows = rows_taken(lines, (self.screen.size)());
        self.last_width = widest(lines);
        self.writer.flush()
    }

    /// The plain narration (#321): the header the moment the workflow
    /// starts, one storyboard line the moment each task settles — the
    /// SAME content the final frame would show, streamed (zero cursor
    /// control · a piped consumer sees progress when it happens, and a
    /// local-model run never reads as a hang). Non-narrating events
    /// write nothing (no flush churn on dispatch/checkpoint frames).
    fn narrate(&mut self, event: &Event) -> std::io::Result<()> {
        use nika_event::EventKind;
        let lines: Vec<String> = match event.kind {
            EventKind::WorkflowStarted => stream_header(&self.view, &self.theme),
            EventKind::TaskCompleted
            | EventKind::TaskFailed
            | EventKind::TaskSkipped
            | EventKind::TaskCancelled
            | EventKind::TaskCacheHit => str_field(event, "task")
                .and_then(|task| stream_settled_line(&self.view, task, &self.theme, self.outputs))
                .into_iter()
                .collect(),
            EventKind::PermitChecked => self
                .view
                .cleanup_task(event)
                .and_then(|task| stream_settled_line(&self.view, task, &self.theme, self.outputs))
                .into_iter()
                .collect(),
            _ => Vec::new(),
        };
        if lines.is_empty() {
            return Ok(());
        }
        for line in &lines {
            writeln!(self.writer, "{line}")?;
        }
        self.writer.flush()
    }
}

impl<W: Write> EventSink for FoldSink<W> {
    fn emit(&mut self, event: Event) {
        if self.error.is_some() {
            return;
        }
        if self.opened.is_none() {
            self.opened = Some((event.timestamp.unix_ms(), std::time::Instant::now()));
        }
        self.view.apply(&event);
        // `Live` repaints in place (TTY cursor control) · `Plain`
        // narrates at settle (#321 · zero escapes) · `Quiet` folds
        // silently for the compact final card.
        let painted = match self.mode {
            RenderMode::Live => self.repaint(),
            RenderMode::Plain | RenderMode::Thread => self.narrate(&event),
            _ => Ok(()),
        };
        if let Err(e) = painted {
            self.error = Some(e);
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod live_clock_tests;
#[cfg(test)]
mod trace_note_tests;

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::demo;

    #[test]
    fn anchor_advertises_the_full_64_hex_head() {
        // #333 · byte-exact parity with `trace verify`: the taught loop
        // (compare the two printed heads) must close with `==`, so the
        // anchor carries the WHOLE sha256 hex — never a truncated form.
        let head = "a".repeat(64);
        let line = anchor_line(
            std::path::Path::new(".nika/traces/x.ndjson"),
            7,
            &head,
            false,
        );
        assert_eq!(
            line,
            format!("trace: .nika/traces/x.ndjson · 7 events · chain {head}")
        );
        assert!(
            line.ends_with(&head),
            "the head is printed whole, byte-comparable against trace verify's"
        );
    }

    #[test]
    fn a_fold_on_stderr_leaves_stderr_to_other_threads() {
        // `--output json` and `nika test` fold on stderr for a whole run;
        // the Ctrl-C notices and the egress journal write it meanwhile.
        let fold = FoldSink::on_stderr(Theme::new(false, true, false), RenderMode::Plain);
        let (wrote, written) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("nika-test-stderr-writer".to_owned())
            .spawn(move || {
                let _ = std::io::stderr().write_all(b"");
                let _ = wrote.send(());
            })
            .expect("writer thread");
        assert!(
            written
                .recv_timeout(std::time::Duration::from_secs(5))
                .is_ok(),
            "another thread writes stderr while the fold lives"
        );
        drop(fold);
    }

    /// #1587 — a workspace run is not a rehearsal to own: the plain close
    /// names authoring discovery ONLY for a staged try room, never for the
    /// file the operator already owns (a billed xAI run printed it).
    #[test]
    fn plain_close_names_the_own_door_only_for_a_try_room() {
        let close = |path: &str| {
            let mut buf = Vec::new();
            let mut sink =
                FoldSink::new(&mut buf, Theme::new(false, true, false), RenderMode::Plain);
            sink.set_source_path(path);
            for ev in demo::success() {
                sink.emit(ev);
            }
            sink.print_final();
            String::from_utf8(buf).expect("utf8")
        };
        let owned = close("workflows/61-xai-hello.nika");
        assert!(!owned.contains("explore authoring skeletons"), "{owned}");
        let staged = close("/tmp/nika-try-01-hello/01-hello.nika");
        assert!(
            staged.contains("explore authoring skeletons: nika compile --list"),
            "{staged}"
        );
    }

    /// #1633 · the plain close of a PAUSED try rehearsal teaches the try
    /// door (its room is discarded when the verb returns); a workspace run
    /// keeps the run door.
    #[test]
    fn a_paused_try_room_closes_on_the_try_door() {
        let close = |path: &str, carry: &str| {
            let mut buf = Vec::new();
            let mut sink =
                FoldSink::new(&mut buf, Theme::new(false, true, false), RenderMode::Plain);
            sink.set_source_path(path);
            sink.set_resume_carry(carry);
            for ev in demo::paused() {
                sink.emit(ev);
            }
            sink.print_final();
            String::from_utf8(buf).expect("utf8")
        };
        let room = "/tmp/nika-try-release-notes/release-notes.nika";
        let staged = close(room, "");
        assert!(
            staged.contains("answer: nika try release-notes --answer summarize=true"),
            "{staged}"
        );
        assert!(!staged.contains("nika run"), "{staged}");
        // Review round 1 · the rehearsal's own flags ride the door.
        let carried = close(room, " --var announce=true --model self");
        assert!(
            carried.contains(
                "answer: nika try release-notes --var announce=true --model self \
                 --answer summarize=true"
            ),
            "{carried}"
        );
        let owned = close("gate.nika", " --var announce=true");
        assert!(
            owned.contains("answer: nika run FILE --resume TRACE --answer summarize=true"),
            "{owned}"
        );
    }

    /// #321 — the plain lane NARRATES: the header at workflow start, one
    /// storyboard line at each settle, the meter as the close — top to
    /// bottom ONCE (no repeated frame) · zero cursor escapes (the
    /// CI-capture contract) · a piped consumer sees progress live.
    #[test]
    fn fold_sink_plain_narrates_at_settle_then_closes_with_the_meter() {
        let theme = Theme::new(false, true, false);
        let mut buf = Vec::new();
        {
            let mut sink = FoldSink::new(&mut buf, theme, RenderMode::Plain);
            // The run verb injects the plan BEFORE driving — the streamed
            // header counts from it (rows don't exist at header time).
            sink.set_plan(vec![
                vec!["fetch_top".to_owned()],
                vec!["extract_ai".to_owned()],
                vec!["summarize".to_owned()],
                vec!["write_md".to_owned(), "notify_slack".to_owned()],
            ]);
            for ev in demo::success() {
                sink.emit(ev);
            }
            assert_eq!(sink.view().verdict, Some(true), "success folded");
            sink.print_final();
            assert!(sink.into_error().is_none());
        }
        let text = String::from_utf8(buf).expect("utf8");
        let lines: Vec<&str> = text.lines().collect();
        // The header opens the story, plan-counted, permits greeting next.
        assert!(
            lines[0].contains("veille-news · 5 tasks"),
            "header first, counted from the plan: {}",
            lines[0]
        );
        assert!(lines[1].contains("permits"), "the greeting: {}", lines[1]);
        // One line per settled task, in SETTLE order, exactly once each.
        assert_eq!(
            text.matches("fetch_top").count(),
            1,
            "a row speaks once — never a repeated storyboard: {text}"
        );
        let fetch = lines.iter().position(|l| l.contains("fetch_top"));
        let write = lines.iter().position(|l| l.contains("write_md"));
        let meter = lines.iter().position(|l| l.contains("done"));
        assert!(
            fetch < write && write < meter,
            "settle order, then the meter closes: {text}"
        );
        assert!(
            lines[meter.expect("meter")].contains("5/5 done"),
            "the close counts the run: {text}"
        );
        // ZERO cursor escapes — the CI-capture contract survives.
        assert!(
            !text.contains('\x1b'),
            "non-interactive lane leaks no ANSI: {text}"
        );
    }

    #[test]
    fn fold_sink_quiet_prints_only_the_verdict_card() {
        let theme = Theme::new(false, true, false);
        let mut buf = Vec::new();
        {
            let mut sink = FoldSink::new(&mut buf, theme, RenderMode::Quiet);
            for ev in demo::success() {
                sink.emit(ev);
            }
            sink.print_final();
            assert!(sink.into_error().is_none());
        }
        let text = String::from_utf8(buf).expect("utf8");
        // Quiet = the verdict line only · NO per-task storyboard · no escapes.
        assert!(text.contains("veille-news"), "verdict line: {text}");
        assert!(
            !text.contains("fetch_top"),
            "quiet hides the per-task rows: {text}"
        );
        assert!(!text.contains('\x1b'), "quiet leaks no ANSI: {text}");
    }

    #[test]
    fn fold_sink_interactive_repaints_in_place() {
        let theme = Theme::new(false, false, false);
        let mut buf = Vec::new();
        {
            let mut sink = FoldSink::new(&mut buf, theme, RenderMode::Live);
            for ev in demo::success() {
                sink.emit(ev);
            }
            assert!(sink.into_error().is_none());
        }
        let text = String::from_utf8(buf).expect("utf8");
        // The Live lane DOES use cursor control (the live redraw).
        assert!(text.contains('\x1b'), "Live repaints in place");
    }

    #[test]
    fn fold_sink_failure_keeps_the_false_verdict() {
        let theme = Theme::new(false, false, false);
        let mut buf = Vec::new();
        let mut sink = FoldSink::new(&mut buf, theme, RenderMode::Plain);
        for ev in demo::failure() {
            sink.emit(ev);
        }
        assert_eq!(sink.view().verdict, Some(false));
    }

    /// The outputs knob is OPT-IN per sink: the same output-carrying
    /// stream paints tails only after `show_outputs(true)` — the piped
    /// (`Plain`) register stays byte-free of tails unless a caller
    /// explicitly asks (the run verb only ever asks for `Live`).
    #[test]
    fn fold_sink_tails_are_opt_in() {
        use nika_event::EventKind;
        use nika_types::resource::{KeyValue, Value};
        let theme = Theme::new(false, true, false);
        let completed = demo::bare_event(EventKind::TaskCompleted, 5)
            .with_field(KeyValue::new("task", Value::String("audit".into())))
            .with_field(KeyValue::new("output", Value::String("[1,2]".into())));
        let render = |opt_in: bool| {
            let mut buf = Vec::new();
            let mut sink = FoldSink::new(&mut buf, theme, RenderMode::Plain);
            sink.show_outputs(opt_in);
            sink.emit(completed.clone());
            sink.print_final();
            String::from_utf8(buf).expect("utf8")
        };
        assert!(!render(false).contains("->"), "default: no tails");
        assert!(
            render(true).contains("-> [2] · 5B"),
            "opted in: the tail rides: {}",
            render(true)
        );
    }

    /// The repaint clears the PRIOR frame only when one exists (`last_lines >
    /// 0`). On the FIRST Live event there is nothing to clear, so no cursor-up
    /// escape is written — a mutated guard (`== 0` / `>= 0`) would emit a
    /// spurious `\x1b[0A` over an empty screen, so the first frame must be
    /// escape-free (theme has color off · the only ANSI here would be cursor
    /// control).
    #[test]
    fn fold_sink_live_first_frame_writes_no_cursor_jump() {
        let theme = Theme::new(false, false, false);
        let mut buf = Vec::new();
        let mut sink = FoldSink::new(&mut buf, theme, RenderMode::Live);
        let events = demo::success();
        sink.emit(events[0].clone()); // the FIRST event · last_lines was 0
        let text = String::from_utf8(buf).expect("utf8");
        assert!(
            !text.contains('\x1b'),
            "no prior frame to clear → no cursor-up escape: {text:?}"
        );
    }

    /// Every Live REDRAW rides inside one DEC-2026 synchronized-output
    /// frame: `?2026h` opens BEFORE the cursor-up + clear, `?2026l`
    /// closes AFTER the last repainted line — the flicker-free contract
    /// on kitty/WezTerm/Ghostty (a no-op pair everywhere else). The
    /// FIRST paint (append-only) carries no pair.
    #[test]
    fn fold_sink_live_redraws_inside_synchronized_frames() {
        let theme = Theme::new(false, false, false);
        let mut buf = Vec::new();
        {
            let mut sink = FoldSink::new(&mut buf, theme, RenderMode::Live);
            for ev in demo::success() {
                sink.emit(ev);
            }
            assert!(sink.into_error().is_none());
        }
        let text = String::from_utf8(buf).expect("utf8");
        let opens = text.matches("\x1b[?2026h").count();
        let closes = text.matches("\x1b[?2026l").count();
        let frames = demo::success().len();
        assert_eq!(opens, frames - 1, "every redraw opens a frame: {text:?}");
        assert_eq!(opens, closes, "every open closes");
        // The pair BRACKETS the redraw: the open is IMMEDIATELY followed
        // by the cursor-up escape (h before any clearing), and the very
        // last write closes the final frame (l after the repaint).
        assert!(
            text.contains("\x1b[?2026h\x1b["),
            "h opens before the cursor-up: {text:?}"
        );
        assert!(
            text.ends_with("\x1b[?2026l"),
            "the last write closes the frame"
        );
    }

    /// The spinner beat: while a task runs on the animated Live surface,
    /// `spin()` advances the braille phase and repaints; once everything
    /// settled it writes NOTHING (a finished screen never churns).
    #[test]
    fn spin_advances_the_running_glyph_and_stops_at_settle() {
        use crate::display::theme::ROUNDTRIP;
        let theme = Theme::new(false, false, true); // colour off · animated
        let mut fold = FoldSink::new(Vec::new(), theme, RenderMode::Live);
        // Feed the demo stream up to the FIRST running state — the
        // prefix length is the stream's business, not this test's.
        let events = demo::success();
        let mut fed = 0usize;
        for event in &events {
            fold.emit(event.clone());
            fed += 1;
            if fold
                .view()
                .rows()
                .iter()
                .any(|r| r.state == crate::TaskState::Running)
            {
                break;
            }
        }
        assert!(
            fold.view()
                .rows()
                .iter()
                .any(|r| r.state == crate::TaskState::Running),
            "the demo stream never ran a task?"
        );
        let before = fold.writer.len();
        fold.spin();
        fold.spin();
        let painted = String::from_utf8_lossy(&fold.writer[before..]).into_owned();
        // Two beats = two frames of the running verb's OWN motion (the
        // demo's running row is `invoke` → roundtrip, ticks 1 then 2).
        assert!(
            painted.contains(ROUNDTRIP[1]) && painted.contains(ROUNDTRIP[2]),
            "{painted:?}"
        );

        // Settle everything — the beat goes silent.
        for event in events.iter().skip(fed) {
            fold.emit(event.clone());
        }
        let settled = fold.writer.len();
        fold.spin();
        assert_eq!(fold.writer.len(), settled, "no churn after settle");
    }

    /// The live clock (#2010): mid-flight the stream is mute, so the
    /// frame sat at `elapsed 0.0s` with the running task drawn pending
    /// until it settled. Under reduced motion a timer beat repaints once a
    /// second with the readout and the task dispatched first moving; a
    /// settled screen never churns.
    #[test]
    fn the_timer_moves_the_clock_while_the_stream_is_mute() {
        use nika_event::EventKind;
        use nika_types::resource::{KeyValue, Value};
        let at = |kind, ms, task: Option<&str>| {
            let event = demo::bare_event(kind, ms);
            match task {
                Some(t) => event.with_field(KeyValue::new("task", Value::String(t.to_owned()))),
                None => event,
            }
        };
        let theme = Theme::new(false, false, false); // reduced motion
        let mut fold = FoldSink::new(Vec::new(), theme, RenderMode::Live);
        fold.set_plan(vec![vec!["slow".to_owned(), "quick".to_owned()]]);
        fold.emit(at(EventKind::WorkflowStarted, 1_000, None));
        fold.emit(at(EventKind::TaskScheduled, 1_001, Some("slow")));
        fold.emit(at(EventKind::TaskScheduled, 1_001, Some("quick")));

        let mute = fold.writer.len();
        fold.spin_at(13_000);
        let painted = String::from_utf8_lossy(&fold.writer[mute..]).into_owned();
        assert!(painted.contains("elapsed 12.0s"), "{painted:?}");
        assert!(
            painted
                .lines()
                .any(|line| line.contains("slow") && line.contains("12.0s")),
            "the task dispatched first runs with its own timer: {painted:?}"
        );

        let once = fold.writer.len();
        fold.spin_at(13_500);
        assert_eq!(
            fold.writer.len(),
            once,
            "under reduced motion the timer repaints once a second"
        );
        fold.spin_at(14_000);
        let next = String::from_utf8_lossy(&fold.writer[once..]).into_owned();
        assert!(
            next.contains("elapsed 13.0s"),
            "the next second repaints its reading: {next:?}"
        );

        fold.emit(at(EventKind::TaskCompleted, 23_000, Some("slow")));
        fold.emit(at(EventKind::TaskCompleted, 23_001, Some("quick")));
        fold.emit(at(EventKind::WorkflowCompleted, 23_002, None));
        let settled = fold.writer.len();
        fold.spin_at(30_000);
        assert_eq!(fold.writer.len(), settled, "no churn after settle");
    }

    /// The sober lanes are tick-blind: Plain never repaints on spin.
    #[test]
    fn spin_is_a_no_op_off_the_live_lane() {
        let theme = Theme::new(false, false, true);
        let mut fold = FoldSink::new(Vec::new(), theme, RenderMode::Plain);
        for event in demo::success().iter().take(3) {
            fold.emit(event.clone());
        }
        let before = fold.writer.len();
        fold.spin();
        assert_eq!(fold.writer.len(), before, "Plain stays event-driven");
    }

    struct RefusingWriter(std::io::ErrorKind);

    impl Write for RefusingWriter {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::new(self.0, "injected note refusal"))
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn trace_note_errors_keep_the_finalized_path_on_both_streams() {
        let path = std::path::PathBuf::from(".nika/traces/exact.ndjson");
        for note in [TraceNote::Stdout, TraceNote::Stderr] {
            let mut stdout = RefusingWriter(std::io::ErrorKind::PermissionDenied);
            let mut stderr = RefusingWriter(std::io::ErrorKind::PermissionDenied);
            let write = write_trace_note(
                note,
                &mut stdout,
                &mut stderr,
                &path,
                "trace: exact",
                None,
                false,
                None,
            );
            let surfaced = TraceSurface::noted(Some(path.clone()), write);
            assert_eq!(surfaced.path, Some(path.clone()));
            assert_eq!(
                surfaced.note_error.map(|error| error.kind()),
                Some(std::io::ErrorKind::PermissionDenied)
            );
        }
    }

    /// The face-independent FACT SET: counted units (tasks · waves ·
    /// retries · tok · unpriced · recovered) and the explore teaching
    /// line. Box glyphs, colors and layout are presentation; these are
    /// information.
    fn facts(text: &str) -> std::collections::BTreeSet<String> {
        fn singular(unit: &str) -> &str {
            match unit {
                "tasks" => "task",
                "waves" => "wave",
                "retries" => "retry",
                _ => unit,
            }
        }
        let words: Vec<&str> = text.split_whitespace().collect();
        let mut out = std::collections::BTreeSet::new();
        for pair in words.windows(2) {
            let unit = pair[1].trim_matches(|c: char| !c.is_ascii_alphabetic());
            let count = pair[0].trim_matches(|c: char| !c.is_ascii_digit());
            if !count.is_empty()
                && count.chars().all(|c| c.is_ascii_digit())
                && matches!(
                    unit,
                    "task"
                        | "tasks"
                        | "wave"
                        | "waves"
                        | "retry"
                        | "retries"
                        | "tok"
                        | "unpriced"
                        | "recovered"
                )
            {
                out.insert(format!("{count} {}", singular(unit)));
            }
        }
        if text.contains("explore: nika trace outputs") {
            out.insert("explore hint".to_owned());
        }
        out
    }

    /// #1244 · the two-faces law: colors and formatting may differ
    /// between faces; information may not. Same run, both faces — every
    /// fact the TTY verdict card carries (task · wave · retry tallies ·
    /// the token count · the explore hint) must reach the piped close.
    /// P06 measured the amputation verbatim: the card said `3 tasks ·
    /// 3 waves · 0 retries` + `28ms · 19 tok`, the pipe said none of it.
    #[test]
    fn the_pipe_close_carries_the_cards_facts() {
        let theme = Theme::new(false, true, false);
        let plan = vec![
            vec!["fetch_top".to_owned()],
            vec!["extract_ai".to_owned()],
            vec!["summarize".to_owned()],
            vec!["write_md".to_owned(), "notify_slack".to_owned()],
        ];
        let hint = "explore: nika trace outputs .nika/traces/veille-news.ndjson";
        // The PIPE face — the Plain close, exactly as `run` drives it.
        let mut buf = Vec::new();
        {
            let mut sink = FoldSink::new(&mut buf, theme, RenderMode::Plain);
            sink.set_plan(plan.clone());
            sink.set_trace_recorded(true);
            sink.set_explore_hint(hint.to_owned());
            for ev in demo::success() {
                sink.emit(ev);
            }
            sink.print_final();
            assert!(sink.into_error().is_none());
        }
        let pipe = String::from_utf8(buf).expect("utf8");
        // The TTY face — waterfall + verdict card + hint over the SAME fold.
        let mut view = crate::RunView::new();
        view.set_plan(plan);
        for ev in demo::success() {
            view.apply(&ev);
        }
        let mut tty = crate::display::flow::waterfall(&view, &theme);
        tty.extend(crate::display::flow::verdict_card(&view, &theme, &[]));
        tty.push(format!("  {hint}"));
        let tty = tty.join("\n");
        let (tty_facts, pipe_facts) = (facts(&tty), facts(&pipe));
        assert!(
            tty_facts.is_subset(&pipe_facts),
            "the pipe dropped facts the card carries: {:?}\n\nTTY:\n{tty}\n\nPIPE:\n{pipe}",
            tty_facts.difference(&pipe_facts).collect::<Vec<_>>()
        );
        // The exact P06 fact classes, pinned closed one by one.
        for class in ["wave", "retry", "tok", "explore"] {
            assert!(
                pipe_facts.iter().any(|f| f.contains(class)),
                "pipe lost the `{class}` fact: {pipe_facts:?}\n{pipe}"
            );
        }
    }
}

/// Where the run journal's `trace:` pointer lands (per lane).
#[derive(Clone, Copy)]
pub(super) enum TraceNote {
    /// Human storytelling surfaces (`Live` · `Plain`).
    Stdout,
    /// Machine lanes whose stdout is a byte-exact contract.
    Stderr,
    /// Quiet keeps the compact-card promise.
    Silent,
}
#[derive(Debug, Default)]
pub(super) struct TraceSurface {
    pub(super) path: Option<std::path::PathBuf>,
    pub(super) proof: Option<nika_cli_host::run_settlement::TraceProof>,
    pub(super) note_error: Option<std::io::Error>,
    /// The writer lane died after the run's effects (ADR-129 · the freeze
    /// audit): the evidence is LOST, and the settlement says so.
    pub(super) lost: bool,
}

impl TraceSurface {
    fn noted(path: Option<std::path::PathBuf>, note: std::io::Result<()>) -> Self {
        Self {
            path,
            proof: None,
            note_error: note.err(),
            lost: true,
        }
    }
}

/// Surface the finalized journal. Fs failure remains a rider; note failure is
/// typed with the exact path (`BrokenPipe` → 141, other I/O → ENV).
/// `teardown` enters the seal.
pub(super) fn surface_trace(
    mut trace: TraceFileSink,
    note: TraceNote,
    autopsy: Option<&str>,
    workflow_hash: Option<&str>,
    teardown: Option<&nika_dap::seal::SealTeardown>,
    sensitive: bool,
) -> TraceSurface {
    // Seal before fsync so the signature is part of the durable chain.
    let outcome = nika_dap::journal::seal_journal_outcome(&mut trace, workflow_hash, teardown);
    let sealed = outcome == nika_dap::journal::SealOutcome::Sealed;
    trace.finalize();
    let path = trace.path().map(std::path::Path::to_path_buf);
    let head = trace.chain_head().to_owned();
    let count = trace.chain_len();
    if let Some(e) = trace.into_error() {
        let mut stderr = std::io::stderr().lock();
        let note = match &path {
            Some(p) => writeln!(
                stderr,
                "nika run: trace file {}: {e} — the run itself is unaffected",
                p.display()
            ),
            None => writeln!(
                stderr,
                "nika run: trace file: {e} — the run itself is unaffected"
            ),
        };
        return TraceSurface::noted(None, note);
    }
    let Some(path) = path else {
        return TraceSurface::default();
    };
    // Why a kept journal stayed unsealed: the seal path's own reason, and
    // custody (attributes only, no keychain data) where no key was handed over.
    let unsealed =
        nika_cli_host::doctor::unsealed::unsealed_note(outcome, nika_dap::seal::quiet_custody);
    let anchor = anchor_line(&path, count, &head, sealed);
    let mut stdout = std::io::stdout().lock();
    let mut stderr = std::io::stderr().lock();
    let written = write_trace_note(
        note,
        &mut stdout,
        &mut stderr,
        &path,
        &anchor,
        unsealed.as_ref(),
        sensitive,
        autopsy,
    );
    TraceSurface {
        path: Some(path),
        proof: Some(nika_cli_host::run_settlement::TraceProof::new(
            head, count, sealed, unsealed,
        )),
        note_error: written.err(),
        lost: false,
    }
}

/// The trace note, then `unsealed · <why> · <fix>` when the journal stayed unsealed.
#[allow(clippy::too_many_arguments)]
fn write_trace_note(
    note: TraceNote,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
    path: &std::path::Path,
    anchor: &str,
    unsealed: Option<&nika_cli_host::doctor::unsealed::UnsealedNote>,
    sensitive: bool,
    autopsy: Option<&str>,
) -> std::io::Result<()> {
    let unsealed = unsealed.map(|why| format!("unsealed · {} · {}", why.words, why.fix));
    let lines = || std::iter::once(anchor).chain(unsealed.as_deref());
    match note {
        TraceNote::Stdout => {
            for line in lines() {
                writeln!(stdout, "    {line}")?;
            }
            if sensitive {
                writeln!(
                    stdout,
                    "    note: this trace keeps full task outputs in plaintext (sensitive data included) · retention is doctor's `traces` line · remove: nika trace rm {}",
                    path.display()
                )?;
            }
            if let Some(task) = autopsy {
                writeln!(
                    stdout,
                    "    autopsy: nika trace peek {} {task} · replay: nika trace replay {} · or F5 in VS Code",
                    path.display(),
                    path.display()
                )?;
            }
            stdout.flush()?;
        }
        TraceNote::Stderr => {
            for line in lines() {
                writeln!(stderr, "nika run: {line}")?;
            }
            stderr.flush()?;
        }
        TraceNote::Silent => {}
    }
    Ok(())
}

/// Full chain head, byte-exact with `nika trace verify` (#333).
fn anchor_line(path: &std::path::Path, count: usize, head: &str, sealed: bool) -> String {
    let proof = if sealed { " · sealed" } else { "" };
    format!(
        "trace: {} · {count} events · chain {head}{proof}",
        path.display()
    )
}

#[cfg(test)]
mod cleanup_tests {
    use super::*;
    use crate::display::demo;
    #[test]
    fn cleanup_witnesses_narrate_the_attributed_row_in_every_outcome() {
        use nika_event::{Event, EventKind as K};
        use nika_types::resource::{KeyValue, Value};
        let ev = |kind, fields: &[(&str, &str)]| -> Event {
            let mut e = demo::bare_event(kind, 10);
            for (k, v) in fields {
                e = e.with_field(KeyValue::new(*k, Value::String((*v).to_owned())));
            }
            e
        };
        for (decision, label) in [
            ("success", "success"),
            ("failure", "failed"),
            ("skipped", "skipped"),
            ("timeout", "timed out"),
            ("attempt", "no outcome recorded"),
        ] {
            let mut sink = FoldSink::new(
                Vec::new(),
                Theme::new(false, true, false),
                RenderMode::Plain,
            );
            sink.emit(ev(K::TaskScheduled, &[("task", "main")]));
            sink.emit(ev(
                K::TaskScheduled,
                &[
                    ("task", "sweep"),
                    ("cleanup_parent", "main"),
                    ("cleanup_gate", "cleanup #0"),
                ],
            ));
            sink.emit(ev(
                K::PermitChecked,
                &[
                    ("task", "main"),
                    ("plane", "on_finally"),
                    ("gate", "cleanup #0"),
                    ("decision", decision),
                ],
            ));
            let text = String::from_utf8(sink.writer).expect("utf8");
            assert!(text.contains("sweep"), "{text}");
            assert!(
                text.contains("cleanup of main ·") && text.contains(label),
                "{text}"
            );
        }
    }
}
