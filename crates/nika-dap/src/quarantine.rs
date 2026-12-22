// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The failed run's debt (F-P14 · NEP-0017 · « obligation de fin — la
//! dette du run », sous le mot réservé `finally`) — palier v1: the
//! QUARANTINE. `TokioFs::write` is atomic (temp + rename), so a
//! "semi-written output" is a file FULLY written by a task that settled
//! Success in a run whose terminal verdict is FAILED — the run does
//! not stop on a task failure, later waves settle Cancelled/Upstream,
//! and the writer's bytes outlive the verdict. Those bytes are the
//! debt: left in place, the next run reads them as honest inputs.
//!
//! The effect: a file a Success-settled `nika:write` / `nika:edit` task
//! CREATED in this run MOVES under `.nika/quarantine/<run-stamp>/`
//! ([`crate::store::QUARANTINE_DIR`] — beside the journals, never inside
//! them): the old path no longer exists, so a next run reading it fails
//! LOUD (`NIKA-BUILTIN-READ-001`) instead of silently consuming a
//! semi-written artifact. A file that EXISTED before the run is a
//! person's own and never moves: moving an edited `notes.md` broke every
//! later run that read or edited it. Its original bytes, copied aside
//! before the run first wrote it (the host's write-origins ledger), move
//! under `<run-stamp>/originals/` so it can be restored. A path whose
//! origin the ledger cannot name stays in place: moving nothing is the
//! data-safe default. The fold also lands as `<run-stamp>/manifest.json`,
//! which a resumed run reads to put the moved files back. The attestation
//! rides the receipt surface: the fold this module returns lands in the
//! terminal `run_sealed` line's `covers` via the F-P2 teardown (which
//! proves THAT the end happened; F-P14 says WHAT the end must do).
//!
//! Three Success settle classes are NOT debt — only paths THIS run
//! actually wrote, and not as the record of its failure, are:
//!
//! - **recovered** (`cause == Recovered`) — the task FAILED, its
//!   `on_error: recover:` chain settled it, and the record's `output`
//!   is the AUTHOR-SUPPLIED fallback value, not a path a verb wrote.
//!   Moving it would rename an arbitrary author-named file past the
//!   permits boundary (the write permits gated the failed verb's
//!   `path:`, never the recover arm's value).
//! - **cache-hit** (the id rides [`RunOutcome::cache_hits`]) — a
//!   resumed run's hit REHYDRATES a prior run's honest output; nothing
//!   was written here, so there is nothing to quarantine (the prior
//!   run's own teardown already judged that debt).
//! - **failure path** — a writer admitted by an `after:` edge on
//!   `failure`, `terminal` or `unwind` writes BECAUSE something failed
//!   (the error report, the always-written log): its output is the point
//!   of that path, never the debt.
//!
//! A `nika:write` marked `keep_on_failure: true` writes part of the run's
//! report (the rejects of a refused batch, the page that says why the run
//! stopped): whole, and written to be read whatever the verdict. Its file
//! stays in place and the fold names it among `kept`, with the reason
//! `keep_on_failure`.
//!
//! Boundaries (the ledger text): the saga/compensation palier is
//! declared P2 — no `finally:` schema block in v1, no new `EventKind`,
//! no runtime change (the runtime stays fs-free by design; this is the
//! L4 teardown's own effect — descended from `nika-cli` to here at the
//! 15k wall, the trust-plane pattern: compute descends, render stays).
//! The true check-side cross-run finding (prior quarantine lists × the
//! next workflow's read paths) is the named v2 owe. A quarantine
//! failure is a STATED MISS (`{path, error, action: "left_in_place"}`)
//! — never silent, never fatal to the teardown: the seal must still
//! attest the end it can.
//!
//! Every file operation is held by descriptors (the `held` module): a recorded path
//! is judged by name before any filesystem call (relative, normalized, no
//! `..`), every directory below the project root is opened without following
//! a symbolic link, the quarantine directory is created the same way inside
//! the project's state directory, and a file moves only while it is the very
//! file the run created (same device and inode, one name, same size). A
//! restore links a file back at its path, which never replaces what a person
//! put there since: that is a named conflict, and both files stay.

use std::collections::BTreeSet;
use std::fs::File;
use std::path::{Path, PathBuf};

use nika_event::settlement::RunState;
use nika_event::{Event, EventKind};
use nika_runtime::resume::ResumePlan;
use nika_runtime::{CreatedFile, RunOutcome, TaskStatus, TerminalCause, WriteOrigin, WriteOrigins};
use nika_schema::raw::{RawAction, RawInvokeTarget, RawTask, RawWorkflow};
use nika_schema::types::AfterPredicate;
use nika_types::id::EventId;
use nika_types::resource::{KeyValue, Value as FieldValue};
use nika_types::timestamp::Timestamp;

mod crashed;
mod designed;
mod held;

pub use crashed::settle_crashed;
pub use designed::{designed_refusal, failure_path_outputs};

/// The write-capable builtins whose settled outputs ARE the
/// semi-written debt (v1 scope) — the two that return the path they
/// wrote as their output value.
const WRITER_TOOLS: [&str; 2] = ["nika:write", "nika:edit"];

/// The quarantine effect for one settled run, folded for the seal's
/// `covers`. A FAILED run moves what its Success-settled writer/edit tasks
/// left and what its resume had put back, whatever became of the task that
/// wrote it, and names the files its child workflows wrote, which stay (a
/// cancelled run keeps its confirmed effects for resume). A run that ended
/// any other way folds only the bytes it replaced although its served read
/// never saw them, kept under `originals/`. `None` when there is nothing to
/// say. The run's staged originals are released here. `journal` is
/// the run journal's path once the `TraceFileSink` opened one: its
/// file stem IS the run-stamp (the honest run identifier the first
/// event's `UUIDv7` minted — the same stamp the journal file carries),
/// tying the debt dir to the journal whose `run_sealed` line attests
/// it. A disabled/broken journal falls back to a fresh mint in the
/// journal's own naming shape — the debt exists either way; the move
/// never waits on the receipt surface. `origins` is the host's write-origins
/// ledger: only a [`WriteOrigin::Created`] path moves, and only while the
/// very file the run created stands there.
#[must_use]
pub fn attend(
    wf: &RawWorkflow,
    outcome: &RunOutcome,
    journal: Option<&Path>,
    origins: &WriteOrigins,
) -> Option<serde_json::Value> {
    attend_at(Path::new(""), wf, outcome, journal, origins)
}

/// [`attend`] for a run whose relative paths resolve at `root`: a served
/// run writes under its display root, not the process cwd. The fold and
/// the manifest name paths relative to `root`, as the run wrote them.
#[must_use]
pub fn attend_at(
    root: &Path,
    wf: &RawWorkflow,
    outcome: &RunOutcome,
    journal: Option<&Path>,
    origins: &WriteOrigins,
) -> Option<serde_json::Value> {
    let origin_of = |path: &str| origins.origin(path);
    let ledger = Ledger::of(origins, &origin_of);
    // ADR-128: the typed settlement owns the terminal state. Operator
    // cancellation is not failure; moving its completed writes would leave
    // resume cache hits pointing at files the teardown itself removed.
    let debt = if outcome.settlement.state == RunState::Failed {
        Debt::of_failure(root, wf, outcome, &ledger)
    } else {
        Debt::unseen_only(&ledger)
    };
    settled(root, &debt, journal, origins)
}

/// [`attend_at`] for a run its host stopped before the runtime settled it: no
/// file moves, and the bytes it replaced although its served read never saw
/// them are kept as at any other end.
#[must_use]
pub fn attend_interrupted(
    root: &Path,
    journal: Option<&Path>,
    origins: &WriteOrigins,
) -> Option<serde_json::Value> {
    let origin_of = |path: &str| origins.origin(path);
    let debt = Debt::unseen_only(&Ledger::of(origins, &origin_of));
    settled(root, &debt, journal, origins)
}

/// The fold of `debt`, `None` when it is empty, and the run's staging released.
fn settled(
    root: &Path,
    debt: &Debt,
    journal: Option<&Path>,
    origins: &WriteOrigins,
) -> Option<serde_json::Value> {
    let fold = (!debt.is_empty()).then(|| {
        quarantine(root, debt, &run_stamp(journal), &|path: &str| {
            origins.origin(path)
        })
    });
    release_staging(&root.join(origins.staging()), fold.as_ref());
    fold
}

/// What the write-origins ledger answers a teardown.
struct Ledger<'l> {
    /// What each path's first write found there.
    origin_of: &'l dyn Fn(&str) -> Option<WriteOrigin>,
    /// The files a resume put back.
    adopted: Vec<String>,
    /// The files the run's child workflows wrote.
    children: Vec<String>,
    /// The bytes the run replaced or removed without knowing them.
    unseen: Vec<Unseen>,
}

/// Bytes a resumed run replaced without knowing them: the path, with their
/// staged copy or why there is none.
type Unseen = (String, Result<PathBuf, String>);

impl<'l> Ledger<'l> {
    fn of(origins: &WriteOrigins, origin_of: &'l dyn Fn(&str) -> Option<WriteOrigin>) -> Self {
        let copied = origins.unseen().into_iter();
        let uncopied = origins.uncopied().into_iter();
        Self {
            origin_of,
            adopted: origins.adopted(),
            children: origins.children(),
            unseen: (copied.map(|(path, copy)| (path, Ok(copy))))
                .chain(uncopied.map(|(path, why)| (path, Err(why))))
                .collect(),
        }
    }
}

/// What a teardown attends to.
#[derive(Debug, Default)]
struct Debt {
    /// The files a failed run wrote, or its resume put back: what it created
    /// moves, a person's own file stays with its original aside.
    paths: Vec<String>,
    /// The failed run's report (`keep_on_failure: true`): it stays.
    reports: Vec<String>,
    /// The files its child workflows wrote: they stay, and are named.
    children: Vec<String>,
    /// The child workflow calls a resumed run served from its journal: what
    /// their earlier leg wrote stays too, under names this run does not know.
    earlier_children: Vec<String>,
    /// The bytes replaced or removed although the run did not know them, each
    /// path with its staged copy, which is kept, or why there is none.
    unseen: Vec<Unseen>,
}

impl Debt {
    fn of_failure(
        root: &Path,
        wf: &RawWorkflow,
        outcome: &RunOutcome,
        ledger: &Ledger<'_>,
    ) -> Self {
        let stands = |path: &str| std::fs::symlink_metadata(root.join(path)).is_ok();
        let reports = report_paths(wf, outcome, ledger.origin_of);
        let mut paths: Vec<String> = (written_paths(wf, outcome, ledger.origin_of).into_iter())
            .filter(|path| !reports.contains(path))
            .collect();
        // A file the resume put back is this leg's debt whatever became of its
        // writer: it never ran, it was refused, or another task wrote there.
        for path in &ledger.adopted {
            if !paths.contains(path) && !reports.contains(path) && stands(path) {
                paths.push(path.clone());
            }
        }
        let children = (ledger.children.iter())
            .filter(|path| !paths.contains(path) && !reports.contains(path) && stands(path))
            .cloned()
            .collect();
        Self {
            paths,
            reports,
            children,
            earlier_children: served_children(wf, outcome),
            unseen: ledger.unseen.clone(),
        }
    }

    /// What any end of a run attends to.
    fn unseen_only(ledger: &Ledger<'_>) -> Self {
        Self {
            unseen: ledger.unseen.clone(),
            ..Self::default()
        }
    }

    /// No semi-written debt, no report, no file to name: nothing to attest. A
    /// served child call alone names nothing.
    fn is_empty(&self) -> bool {
        self.paths.is_empty()
            && self.reports.is_empty()
            && self.children.is_empty()
            && self.unseen.is_empty()
    }
}

/// The tasks whose child workflow call a resumed run served from its journal.
fn served_children(wf: &RawWorkflow, outcome: &RunOutcome) -> Vec<String> {
    (wf.tasks.iter())
        .filter(|task| {
            matches!(&task.value.action, RawAction::Invoke(invoke)
                if matches!(invoke.target, RawInvokeTarget::Workflow(_)))
        })
        .map(|task| task.value.id.value.clone())
        .filter(|id| outcome.cache_hits.iter().any(|hit| hit == id))
        .collect()
}

/// Whether `task` invokes one of the [`WRITER_TOOLS`] (a child-workflow
/// call writes no path of its own).
fn is_writer(task: &RawTask) -> bool {
    let RawAction::Invoke(invoke) = &task.action else {
        return false;
    };
    matches!(&invoke.target, RawInvokeTarget::Tool(tool) if WRITER_TOOLS.contains(&tool.value.as_str()))
}

/// A `nika:write` whose literal `keep_on_failure:` is `true` writes part of
/// the run's report: its file stays when the run fails. Check refuses any
/// other spelling than a literal boolean, so the file says it.
fn keeps_on_failure(task: &RawTask) -> bool {
    let RawAction::Invoke(invoke) = &task.action else {
        return false;
    };
    matches!(&invoke.target, RawInvokeTarget::Tool(tool) if tool.value == "nika:write")
        && invoke.args.as_ref().is_some_and(|args| {
            args.value.get("keep_on_failure") == Some(&serde_json::Value::Bool(true))
        })
}

/// A writer admitted by an `after:` edge on `failure`, `terminal` or
/// `unwind` writes the record of what failed: its output is spared.
fn on_the_failure_path(task: &RawTask) -> bool {
    task.after.iter().any(|(_, predicate)| {
        matches!(
            predicate.value,
            AfterPredicate::Failure | AfterPredicate::Terminal | AfterPredicate::Unwind
        )
    })
}

/// Enumerate the run's semi-written outputs: `wf.tasks ∩
/// outcome.records` where the task invokes a WRITER tool and settled
/// Success. The settled record's `output` carries the actual path(s) —
/// a string for a single call, an array of per-element path strings
/// for a fan-out (`for_each` folds its elements into one array).
/// Dedupe first-wins (two tasks writing the same path move it once);
/// non-string outputs are skipped (v1 scope — the writers return
/// strings by contract, anything else is not a path we can name).
///
/// Two Success classes are excluded — only a path THIS run's verb
/// actually wrote is debt: a `Recovered` record's output is the
/// author's `recover:` fallback (the failed verb wrote nothing; moving
/// the author-named value would be an arbitrary file move past the
/// permits boundary), and a cache-hit record rehydrates a PRIOR run's
/// output (nothing written here — the prior teardown judged its debt),
/// unless this run's ledger knows the path: a resume put it back from the
/// prior run's quarantine, which makes it this run's debt again. A writer
/// on the failure path is spared too ([`on_the_failure_path`]).
fn written_paths(
    wf: &RawWorkflow,
    outcome: &RunOutcome,
    origin_of: &dyn Fn(&str) -> Option<WriteOrigin>,
) -> Vec<String> {
    settled_paths(wf, outcome, origin_of, &|task| {
        is_writer(task) && !on_the_failure_path(task)
    })
}

/// The paths the run's `keep_on_failure: true` writers wrote, outside the
/// failure path (whose files are spared already): the run's report, kept
/// in place when it fails. The same settle classes as [`written_paths`].
fn report_paths(
    wf: &RawWorkflow,
    outcome: &RunOutcome,
    origin_of: &dyn Fn(&str) -> Option<WriteOrigin>,
) -> Vec<String> {
    settled_paths(wf, outcome, origin_of, &|task| {
        keeps_on_failure(task) && !on_the_failure_path(task)
    })
}

/// The paths the tasks `pick` admits wrote in this run: Success-settled,
/// not recovered, not a cache hit the resume did not put back, deduped
/// first-wins.
fn settled_paths(
    wf: &RawWorkflow,
    outcome: &RunOutcome,
    origin_of: &dyn Fn(&str) -> Option<WriteOrigin>,
    pick: &dyn Fn(&RawTask) -> bool,
) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut paths = Vec::new();
    let cache_hits: BTreeSet<&str> = outcome.cache_hits.iter().map(String::as_str).collect();
    for task in &wf.tasks {
        if !pick(&task.value) {
            continue;
        }
        let id = task.value.id.value.as_str();
        let Some(record) = outcome.records.get(id) else {
            continue;
        };
        if record.status != TaskStatus::Success {
            continue; // cancelled/upstream/failed records carry Null (spec 04)
        }
        if record.cause == TerminalCause::Recovered {
            continue; // the recover arm's fallback — this run wrote no path
        }
        let hit = cache_hits.contains(id);
        let candidates: &[serde_json::Value] = match &record.output {
            single @ serde_json::Value::String(_) => std::slice::from_ref(single),
            serde_json::Value::Array(elements) => elements,
            _ => &[],
        };
        for candidate in candidates {
            // A rehydrated prior output is not this run's debt, unless the
            // resume put the file back (the ledger adopted it).
            if let serde_json::Value::String(path) = candidate
                && (!hit || origin_of(path).is_some())
                && seen.insert(path.clone())
            {
                paths.push(path.clone());
            }
        }
    }
    paths
}

/// The run-stamp: the journal's file stem when the journal opened
/// (`<compact-ts>-<short-id>` — collision-proofed at the journal's own
/// `create_new` open), else a fresh mint in the same shape.
fn run_stamp(journal: Option<&Path>) -> String {
    journal
        .and_then(Path::file_stem)
        .map_or_else(mint_stamp, |stem| stem.to_string_lossy().into_owned())
}

/// The fallback mint for a journal-less run (`--no-trace-file` · a
/// broken rider) — the journal's naming shape (`<ISO-compact>-<tail>`,
/// the tail being the random end of a fresh `UUIDv7`), so a quarantine
/// dir reads exactly like the stamp the journal would have given.
/// Wall-clock + entropy at the L4 boundary — the same seams the
/// journal's own seal line uses.
fn mint_stamp() -> String {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0);
    let iso = nika_types::timestamp::Timestamp::from_unix_ms(millis).to_string();
    let seconds = iso.split('.').next().unwrap_or(&iso);
    let simple = nika_types::id::EventId::generate()
        .uuid
        .as_simple()
        .to_string();
    let short = &simple[simple.len().saturating_sub(4)..];
    format!("{}Z-{short}", seconds.replace(':', "-"))
}

/// The manifest a quarantine dir carries: the fold, read back by a
/// resumed run ([`restore`]). An unsigned run records its moves nowhere
/// else.
pub const MANIFEST: &str = "manifest.json";

/// The `reason` of a fold's `kept` entry that a `keep_on_failure: true`
/// write left in place: part of the run's report.
pub const KEPT_REPORT: &str = "keep_on_failure";

/// The `reason` of a fold's `kept` entry for a file a child workflow wrote:
/// a failed run leaves it in place and names it.
pub const CHILD_FILE: &str = "child_workflow";

/// The `reason` of a fold's `kept` entry whose `original` holds bytes a resumed
/// run replaced or removed without recognising them. An entry with no `original`
/// says in `original_error` why no copy of them could be made.
pub const CHANGED_SINCE_READ: &str = "changed_since_read";

/// The key under which a quarantined file is stated with the sha256 of the
/// bytes the run left in it, and stated again when a resume puts it back: other
/// bytes in the file by then are a person's correction, copied aside before a
/// task writes over them.
pub const WRITTEN_SHA256: &str = "written_sha256";

/// The `reason` of a fold's `outputs` entry for a marked file that no longer
/// held the bytes its marked write left (another write, or a change, came
/// after it): quarantined like any other created file.
pub const NOT_THE_REPORT: &str = "not_the_report";

/// Whether the file at `path` still holds the very bytes the run's marked
/// write left: its last write was the marked one and its bytes hash to that
/// write's digest. `Err` says why not.
fn still_the_report(place: &mut Place<'_>, path: &str, made: &CreatedFile) -> Result<(), String> {
    let digest = made
        .report
        .ok_or("a later write replaced the bytes its marked write left")?;
    let from = held::inside(path).map_err(str::to_owned)?;
    let found = held::digest_made(place.root()?, &from, made)?;
    if found == digest {
        Ok(())
    } else {
        Err("its bytes changed after its marked write".to_owned())
    }
}

/// The quarantine's descriptors, each opened on first need: the project
/// root, then the run's quarantine directory and its `originals` directory,
/// created without following a link inside the project's state directory.
struct Place<'r> {
    at: &'r Path,
    /// `.nika/quarantine/<stamp>`, one plain component each.
    parts: Vec<&'r str>,
    root: Option<Result<held::Root, String>>,
    quarantine: Option<Result<File, String>>,
    originals: Option<Result<File, String>>,
}

impl<'r> Place<'r> {
    fn new(at: &'r Path, stamp: &'r str) -> Self {
        Self {
            at,
            parts: stamp_parts(stamp),
            root: None,
            quarantine: None,
            originals: None,
        }
    }

    /// The project root alone.
    fn root(&mut self) -> Result<&held::Root, String> {
        let at = self.at;
        self.root
            .get_or_insert_with(|| held::Root::open(at).map_err(|e| e.to_string()))
            .as_ref()
            .map_err(Clone::clone)
    }

    /// The root and the run's quarantine directory.
    fn quarantine(&mut self) -> Result<(&held::Root, &File), String> {
        let at = self.at;
        let root = self
            .root
            .get_or_insert_with(|| held::Root::open(at).map_err(|e| e.to_string()))
            .as_ref()
            .map_err(Clone::clone)?;
        let parts = &self.parts;
        let dir = self
            .quarantine
            .get_or_insert_with(|| open_below(root, parts, None))
            .as_ref()
            .map_err(Clone::clone)?;
        Ok((root, dir))
    }

    /// The root and the run's `originals` directory.
    fn originals(&mut self) -> Result<(&held::Root, &File), String> {
        let at = self.at;
        let root = self
            .root
            .get_or_insert_with(|| held::Root::open(at).map_err(|e| e.to_string()))
            .as_ref()
            .map_err(Clone::clone)?;
        let parts = &self.parts;
        let dir = self
            .originals
            .get_or_insert_with(|| open_below(root, parts, Some("originals")))
            .as_ref()
            .map_err(Clone::clone)?;
        Ok((root, dir))
    }

    /// Whether the run's quarantine directory now exists.
    fn opened(&self) -> bool {
        matches!(self.quarantine, Some(Ok(_))) || matches!(self.originals, Some(Ok(_)))
    }
}

/// `.nika/quarantine/<stamp>` as plain components; empty when the stamp is
/// not one plain name (nothing is then created or moved).
fn stamp_parts(stamp: &str) -> Vec<&str> {
    match held::inside(stamp) {
        Ok(one) if one.parents.is_empty() && one.name == stamp => crate::store::QUARANTINE_DIR
            .split('/')
            .chain(std::iter::once(stamp))
            .collect(),
        _ => Vec::new(),
    }
}

/// Create and open `parts` (then `leaf`) below the root without following
/// a link.
fn open_below(root: &held::Root, parts: &[&str], leaf: Option<&str>) -> Result<File, String> {
    if parts.is_empty() {
        return Err("the run stamp is not one plain name".to_owned());
    }
    let mut all = parts.to_vec();
    all.extend(leaf);
    root.dir(&all, true)
        .map_err(|e| format!("the quarantine directory cannot be opened: {e}"))
}

/// The moves + the fold. Every enumeration entry is STATED. A file the
/// run created moves and rides `{path, quarantined_to, written_sha256}`; a move that
/// failed or was refused rides `{path, error, action: "left_in_place"}` —
/// the debt is named, the teardown never aborts. A file that existed stays
/// and rides `{path, action: "kept_in_place", original}` once its staged
/// original moved under `<dir>/originals/` (`original_error` when it could
/// not be kept); a path of unknown origin stays and rides
/// `{path, action: "kept_in_place", origin: "unknown"}`. The name inside a
/// dir is the source's file name, collision-suffixed (`out.txt` → `out--2.txt`)
/// when two paths share one name. A child workflow's file rides `{path,
/// action: "kept_in_place", reason: "child_workflow"}`. The `kept` and
/// `earlier_children` keys and the manifest appear only when they have
/// something to say. Every path, the fold's and the staged originals', is
/// relative to `root`, where the effects land.
fn quarantine(
    root: &Path,
    debt: &Debt,
    stamp: &str,
    origin_of: &dyn Fn(&str) -> Option<WriteOrigin>,
) -> serde_json::Value {
    let dir = Path::new(crate::store::QUARANTINE_DIR).join(stamp);
    let originals = dir.join("originals");
    let mut place = Place::new(root, stamp);
    let mut outputs = Vec::new();
    let mut kept = Vec::new();
    let mut taken = BTreeSet::new();
    let mut aside = Originals::new(&originals, &debt.unseen);
    for path in &debt.paths {
        match origin_of(path) {
            Some(WriteOrigin::Created { file }) => {
                let moved = move_aside(&mut place, path, file.as_ref(), &mut taken);
                outputs.push(output_entry(&dir, path, file.as_ref(), moved));
            }
            Some(WriteOrigin::Existed { original }) => {
                kept.push(aside.keep(&mut place, path, original));
            }
            _ => kept.push(serde_json::json!({
                "path": path,
                "action": "kept_in_place",
                "origin": "unknown",
            })),
        }
    }
    for path in &debt.reports {
        match origin_of(path) {
            // The run's report stays only while it holds the very bytes its
            // marked write left; rewritten since, it is debt like the rest.
            Some(WriteOrigin::Created { file }) => {
                let report = file.as_ref().map_or_else(
                    || Err("nothing proves the file is the one the run created".to_owned()),
                    |made| still_the_report(&mut place, path, made),
                );
                match report {
                    Ok(()) => kept.push(serde_json::json!({
                        "path": path,
                        "action": "kept_in_place",
                        "reason": KEPT_REPORT,
                    })),
                    Err(why) => {
                        let moved = move_aside(&mut place, path, file.as_ref(), &mut taken);
                        let mut entry = output_entry(&dir, path, file.as_ref(), moved);
                        if let Some(map) = entry.as_object_mut() {
                            map.insert("reason".to_owned(), serde_json::json!(NOT_THE_REPORT));
                            map.insert("why".to_owned(), serde_json::json!(why));
                        }
                        outputs.push(entry);
                    }
                }
            }
            // A person's file stays where they keep it, as after any write
            // over it, its original aside: it is theirs, not a report.
            Some(WriteOrigin::Existed { original }) => {
                kept.push(aside.keep(&mut place, path, original));
            }
            _ => kept.push(serde_json::json!({
                "path": path,
                "action": "kept_in_place",
                "origin": "unknown",
            })),
        }
    }
    kept.extend(debt.children.iter().map(
        |path| serde_json::json!({ "path": path, "action": "kept_in_place", "reason": CHILD_FILE }),
    ));
    kept.extend(aside.keep_the_rest(&mut place));
    let mut fold = serde_json::json!({
        "dir": dir.to_string_lossy(),
        "outputs": outputs,
    });
    if let Some(map) = fold.as_object_mut() {
        if !kept.is_empty() {
            map.insert("kept".to_owned(), serde_json::Value::Array(kept));
        }
        if !debt.earlier_children.is_empty() {
            map.insert(
                "earlier_children".to_owned(),
                debt.earlier_children.clone().into(),
            );
        }
    }
    if place.opened() {
        record_manifest(&mut place, &dir, &mut fold);
    }
    fold
}

/// The fold entry of one created file: where it moved, with the sha256 of the
/// bytes the run left in it when they were read back, or why it stays.
fn output_entry(
    dir: &Path,
    path: &str,
    file: Option<&CreatedFile>,
    moved: Result<String, String>,
) -> serde_json::Value {
    match moved {
        Ok(target) => {
            let mut entry = serde_json::json!({
                "path": path,
                "quarantined_to": dir.join(target).to_string_lossy(),
            });
            if let Some(written) = file.and_then(CreatedFile::left_hex) {
                entry[WRITTEN_SHA256] = written.into();
            }
            entry
        }
        Err(error) => serde_json::json!({
            "path": path,
            "error": error,
            "action": "left_in_place",
        }),
    }
}

/// The fold entry of a person's file kept in place: where its original
/// went, or why it was not kept.
fn kept_entry(originals: &Path, path: &str, moved: Result<String, String>) -> serde_json::Value {
    match moved {
        Ok(target) => serde_json::json!({
            "path": path,
            "action": "kept_in_place",
            "original": originals.join(target).to_string_lossy(),
        }),
        Err(reason) => serde_json::json!({
            "path": path,
            "action": "kept_in_place",
            "original_error": reason,
        }),
    }
}

/// The staged originals a teardown keeps under the run's `originals`.
struct Originals<'q> {
    /// That directory, as the fold names it.
    dir: &'q Path,
    /// The names already taken there.
    taken: BTreeSet<String>,
    /// The bytes a served read never saw, not stated yet.
    unseen: Vec<&'q Unseen>,
}

impl<'q> Originals<'q> {
    fn new(dir: &'q Path, unseen: &'q [Unseen]) -> Self {
        Self {
            dir,
            taken: BTreeSet::new(),
            unseen: unseen.iter().collect(),
        }
    }

    /// Keep the `original` of a person's file at `path`, and state it. One
    /// whose bytes a served read never saw says so; when it cannot move, its
    /// staged copy stays and is named with the reason, and one that was never
    /// copied has the reason alone.
    fn keep(
        &mut self,
        place: &mut Place<'_>,
        path: &str,
        original: Result<PathBuf, String>,
    ) -> serde_json::Value {
        let staged = original.as_ref().ok().cloned();
        let held = (self.unseen.iter()).position(|(at, copy)| match (copy, &original) {
            (Ok(copy), Ok(staged)) => copy == staged,
            (Err(_), Err(_)) => at == path,
            _ => false,
        });
        let moved = keep_original(place, path, original, &mut self.taken);
        let failed = moved.is_err();
        let mut entry = kept_entry(self.dir, path, moved);
        if let Some(at) = held {
            self.unseen.remove(at);
            entry["reason"] = CHANGED_SINCE_READ.into();
            if let (true, Some(copy)) = (failed, staged) {
                entry["original"] = copy.to_string_lossy().into();
            }
        }
        entry
    }

    /// The bytes no attended path stated: of a run that did not fail, or of a
    /// path another writer replaced.
    fn keep_the_rest(&mut self, place: &mut Place<'_>) -> Vec<serde_json::Value> {
        let mut entries = Vec::new();
        while let Some((path, copy)) = self.unseen.first().copied() {
            entries.push(self.keep(place, path, copy.clone()));
        }
        entries
    }
}

/// Move one file the run created into the quarantine directory: judged by
/// name first, then moved only while it is the very file the run created.
/// `Ok` names its quarantine name; `Err` says why it stays.
fn move_aside(
    place: &mut Place<'_>,
    path: &str,
    file: Option<&CreatedFile>,
    taken: &mut BTreeSet<String>,
) -> Result<String, String> {
    let from = held::inside(path).map_err(str::to_owned)?;
    let made = file.ok_or("nothing proves the file is the one the run created")?;
    let target = unique_name(from.name, taken);
    let (root, quarantine) = place.quarantine()?;
    held::move_made(root, &from, made, quarantine, &target)?;
    Ok(target)
}

/// A person's file stays where they keep it; its original, staged before
/// the run first wrote it under the project's originals directory, moves
/// under `originals` so it can be restored. `Ok` names its new name.
fn keep_original(
    place: &mut Place<'_>,
    path: &str,
    original: Result<PathBuf, String>,
    taken: &mut BTreeSet<String>,
) -> Result<String, String> {
    let copy = original?;
    let copy = copy
        .to_str()
        .ok_or("the staged original's path is not UTF-8")?;
    let staged = held::inside(copy).map_err(str::to_owned)?;
    let staging: Vec<&str> = crate::store::ORIGINALS_DIR.split('/').collect();
    if !staged.parents.starts_with(&staging) {
        return Err("the staged original is outside the project's originals directory".to_owned());
    }
    let name = Path::new(path)
        .file_name()
        .map_or_else(|| "file".to_owned(), |n| n.to_string_lossy().into_owned());
    let target = unique_name(&name, taken);
    let (root, originals) = place.originals()?;
    held::move_staged(root, &staged, originals, &target)?;
    Ok(target)
}

/// Write the fold as `<dir>/manifest.json`, a new file in the run's
/// quarantine directory, and name it in the fold with the sha256 of its
/// bytes (or state why it could not be written): the journal frame carries
/// the digest, binding the manifest to the chain.
fn record_manifest(place: &mut Place<'_>, dir: &Path, fold: &mut serde_json::Value) {
    let manifest = dir.join(MANIFEST);
    let written = serde_json::to_vec_pretty(fold)
        .map_err(|e| e.to_string())
        .and_then(|bytes| {
            let (_, quarantine) = place.quarantine()?;
            held::write_new(quarantine, MANIFEST, &bytes)
                .map(|()| crate::seal::sha256_hex(&bytes))
                .map_err(|e| e.to_string())
        });
    if let Some(map) = fold.as_object_mut() {
        match written {
            Ok(digest) => {
                map.insert(
                    "manifest".to_owned(),
                    serde_json::json!(manifest.to_string_lossy()),
                );
                map.insert("manifest_sha256".to_owned(), serde_json::json!(digest));
            }
            Err(e) => {
                map.insert("manifest_error".to_owned(), serde_json::json!(e));
            }
        }
    }
}

/// The journal frame of a quarantine fold (`quarantine_recorded`): the dir,
/// the created files moved and the moves that failed, the files kept in
/// place, and the manifest with the sha256 of its bytes, or why it was not
/// written. The fold's paths stay in the manifest, which the digest binds; two
/// kinds are named here too, as JSON lists: the files child workflows left in
/// place (`child_files`, which open no quarantine and so no manifest; the calls
/// served from an earlier leg's journal are `earlier_children`) and those whose
/// bytes a served read never saw (`changed_since_read`).
#[must_use]
pub fn recorded_event(fold: &serde_json::Value) -> Event {
    let as_int = |n: usize| FieldValue::Int(i64::try_from(n).unwrap_or(i64::MAX));
    let outputs = fold["outputs"].as_array().map_or(&[][..], Vec::as_slice);
    let moved = outputs
        .iter()
        .filter(|entry| entry.get("quarantined_to").is_some())
        .count();
    let kept = fold["kept"].as_array().map_or(0, Vec::len);
    let dir = fold["dir"].as_str().unwrap_or_default();
    let mut fields = vec![
        KeyValue::new("dir", FieldValue::String(crate::escape_tty(dir))),
        KeyValue::new("moved", as_int(moved)),
        KeyValue::new("missed", as_int(outputs.len() - moved)),
        KeyValue::new("kept", as_int(kept)),
    ];
    for key in ["manifest", "manifest_sha256", "manifest_error"] {
        if let Some(text) = fold[key].as_str() {
            fields.push(KeyValue::new(
                key,
                FieldValue::String(crate::escape_tty(text)),
            ));
        }
    }
    let because = |reason: &str| -> Vec<&str> {
        (fold["kept"].as_array().into_iter().flatten())
            .filter(|entry| entry["reason"].as_str() == Some(reason))
            .filter_map(|entry| entry["path"].as_str())
            .collect()
    };
    let earlier = (fold["earlier_children"].as_array().into_iter().flatten())
        .filter_map(serde_json::Value::as_str)
        .collect();
    for (key, names) in [
        ("child_files", because(CHILD_FILE)),
        ("earlier_children", earlier),
        ("changed_since_read", because(CHANGED_SINCE_READ)),
    ] {
        if !names.is_empty() {
            let names: Vec<String> = names.into_iter().map(crate::escape_tty).collect();
            let names = serde_json::Value::from(names).to_string();
            fields.push(KeyValue::new(key, FieldValue::String(names)));
        }
    }
    Event::new(
        EventId::generate(),
        Timestamp::from_unix_ms(crate::journal::now_millis()),
        EventKind::QuarantineRecorded,
    )
    .with_fields(fields)
}

/// Journal the teardown's quarantine, if it attended any, BEFORE the seal
/// mints (the F-P8 order [`crate::memory::journal_rejected`] keeps): an
/// unsigned run's journal still says what its teardown did with the files,
/// and a signed run's seal commits to the frame like every prior line.
pub fn journal_recorded(
    trace: &mut crate::journal::TraceFileSink,
    fold: Option<&serde_json::Value>,
) {
    use nika_runtime::EventSink as _;
    if let Some(fold) = fold {
        trace.emit(recorded_event(fold));
    }
}

/// Put back what a prior failed run moved aside, before its resumed run
/// starts: the resumed run's cache hits name those files as written, and
/// a file left in quarantine failed every task that read it. Each
/// `{path, quarantined_to}` of the prior run's manifest returns to `path`
/// when nothing stands there now and both ends stay in their places (the
/// moved file inside the quarantine dir, the path inside the project), stated
/// with the sha256 of the bytes the run had left in it ([`WRITTEN_SHA256`]).
/// `None` when the prior run moved nothing. Paths resolve at the process
/// cwd, the project root the CLI runs in, as the moves did.
#[must_use]
pub fn restore(prior_journal: &Path) -> Option<serde_json::Value> {
    restore_at(Path::new(""), prior_journal)
}

/// [`restore`] for the project at `root`. The manifest is read from the
/// run's quarantine directory without following a link.
fn restore_at(root: &Path, prior_journal: &Path) -> Option<serde_json::Value> {
    let stamp = run_stamp(Some(prior_journal));
    let parts = stamp_parts(&stamp);
    if parts.is_empty() {
        return None;
    }
    let held_root = held::Root::open(root).ok()?;
    let quarantine = held_root.dir(&parts, false).ok()?;
    let bytes = held::read_bounded(&quarantine, MANIFEST).ok()??;
    let manifest: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let stamp_dir = Path::new(crate::store::QUARANTINE_DIR).join(&stamp);
    let restored: Vec<serde_json::Value> = manifest
        .get("outputs")?
        .as_array()?
        .iter()
        .filter_map(|output| {
            let path = output.get("path")?.as_str()?;
            let moved = output.get("quarantined_to")?.as_str()?;
            let at = Quarantined {
                root: &held_root,
                dir: &quarantine,
                stamp: &parts,
                stamp_dir: &stamp_dir,
            };
            let mut entry = put_back(&at, path, moved)?;
            if entry.get("restored_from").is_some()
                && let Some(written) = output[WRITTEN_SHA256].as_str()
            {
                entry[WRITTEN_SHA256] = written.into();
            }
            Some(entry)
        })
        .collect();
    (!restored.is_empty()).then(|| {
        serde_json::json!({
            "dir": stamp_dir.to_string_lossy(),
            "restored": restored,
        })
    })
}

/// A failed run's quarantine, opened for a restore.
struct Quarantined<'a> {
    root: &'a held::Root,
    dir: &'a File,
    stamp: &'a [&'a str],
    /// The quarantine dir as the project names it.
    stamp_dir: &'a Path,
}

/// Return one moved file to its path, or state why it stays; `None` when
/// it was already put back (a second resume of the same trace). Both ends
/// are judged by name first: the moved file must sit directly in the run's
/// quarantine dir, and the path must name a place inside the project. A
/// file standing at the path now is a named conflict: the moved file stays
/// in the quarantine, and what stands there is copied into it
/// (`standing_copy`) before any task of the resumed run can write over it;
/// what cannot be copied is named (`copy_refused`), and no copy is claimed.
fn put_back(at: &Quarantined<'_>, path: &str, moved: &str) -> Option<serde_json::Value> {
    let left = |reason: &str| {
        Some(serde_json::json!({
            "path": path,
            "action": "left_quarantined",
            "reason": reason,
        }))
    };
    let (Ok(from), Ok(dest)) = (held::inside(moved), held::inside(path)) else {
        return left("outside the quarantine dir or the project");
    };
    if from.parents != at.stamp {
        return left("outside the quarantine dir or the project");
    }
    match held::put_back(at.root, at.dir, from.name, &dest) {
        held::PutBack::Restored => {
            Some(serde_json::json!({ "path": path, "restored_from": moved }))
        }
        held::PutBack::AlreadyBack => None,
        held::PutBack::Conflict => {
            let mut entry = serde_json::json!({
                "path": path,
                "action": "left_quarantined",
                "reason": CONFLICT,
                "quarantined_at": moved,
            });
            match held::copy_standing(at.root, at.dir, &dest) {
                Ok(copy) => {
                    entry["standing_copy"] = at.stamp_dir.join(copy).to_string_lossy().into();
                }
                Err(why) => entry["copy_refused"] = why.into(),
            }
            Some(entry)
        }
        held::PutBack::Refused(reason) => left(&reason),
    }
}

/// Why a restore left a moved file in its quarantine when a file stood at
/// its path.
const CONFLICT: &str = "conflict: a file stands at the path";

/// The paths where a [`restore`] found a file it could not copy aside, each
/// with why: a task of the resumed run would write there with no copy of
/// what stands there, so the resume must not start.
#[must_use]
pub fn left_uncopied(restored: &serde_json::Value) -> Vec<(String, String)> {
    (restored["restored"].as_array().into_iter())
        .flatten()
        .filter_map(|entry| {
            let why = entry["copy_refused"].as_str()?;
            Some((entry["path"].as_str()?.to_owned(), why.to_owned()))
        })
        .collect()
}

/// The paths a [`restore`] left in quarantine (`action: left_quarantined`).
#[must_use]
pub fn left_quarantined(restored: &serde_json::Value) -> BTreeSet<String> {
    restored["restored"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["action"] == "left_quarantined")
        .filter_map(|entry| entry["path"].as_str().map(str::to_owned))
        .collect()
}

/// The writer tasks of `plan` whose journaled output names one of `paths`
/// (the path a single call wrote, or one element of a fan-out's array), in
/// workflow order. A resumed run must not count such a task completed: the
/// file it wrote did not come back from quarantine, so it runs again.
#[must_use]
pub fn tasks_naming(plan: &ResumePlan, wf: &RawWorkflow, paths: &BTreeSet<String>) -> Vec<String> {
    wf.tasks
        .iter()
        .filter(|task| is_writer(&task.value))
        .map(|task| task.value.id.value.as_str())
        .filter(|id| {
            plan.get(*id)
                .is_some_and(|prior| names_any(&prior.output, paths))
        })
        .map(str::to_owned)
        .collect()
}

/// Whether a writer's output names one of `paths`.
fn names_any(output: &serde_json::Value, paths: &BTreeSet<String>) -> bool {
    match output {
        serde_json::Value::String(path) => paths.contains(path),
        serde_json::Value::Array(elements) => elements
            .iter()
            .any(|element| element.as_str().is_some_and(|path| paths.contains(path))),
        _ => false,
    }
}

/// Remove a settled run's staged originals: a failed run's were moved
/// beside its quarantine, and any other run's writes were the intent.
/// Best effort: a staging dir that cannot be removed holds only copies. One
/// that still holds bytes a served read never saw, because they could not
/// move, stays: the fold names them there.
fn release_staging(staging: &Path, fold: Option<&serde_json::Value>) {
    let held = (fold
        .and_then(|fold| fold["kept"].as_array())
        .into_iter()
        .flatten())
    .filter(|entry| entry["reason"] == CHANGED_SINCE_READ)
    .any(|entry| entry.get("original").is_some() && entry.get("original_error").is_some());
    if !held {
        let _ = std::fs::remove_dir_all(staging);
    }
}

/// A collision-free name inside the quarantine dir: the first claim
/// keeps the bare file name; later claims of the same name take
/// `<stem>--<n>[.<ext>]` for the first free `n ≥ 2` (deterministic in
/// enumeration order — the fold replays exactly).
fn unique_name(name: &str, taken: &mut BTreeSet<String>) -> String {
    if taken.insert(name.to_owned()) {
        return name.to_owned();
    }
    let path = Path::new(name);
    let stem = path
        .file_stem()
        .map_or_else(|| name.to_owned(), |s| s.to_string_lossy().into_owned());
    let ext = path.extension().map(|e| e.to_string_lossy().into_owned());
    let mut n = 2u64;
    loop {
        let candidate = match &ext {
            Some(ext) => format!("{stem}--{n}.{ext}"),
            None => format!("{stem}--{n}"),
        };
        if taken.insert(candidate.clone()) {
            return candidate;
        }
        n += 1;
    }
}

/// [`attend_at`] over a ledger that holds origins alone.
#[cfg(test)]
fn attend_origins(
    root: &Path,
    wf: &RawWorkflow,
    outcome: &RunOutcome,
    journal: Option<&Path>,
    origin_of: &dyn Fn(&str) -> Option<WriteOrigin>,
) -> Option<serde_json::Value> {
    let ledger = Ledger {
        origin_of,
        adopted: Vec::new(),
        children: Vec::new(),
        unseen: Vec::new(),
    };
    let failed = outcome.settlement.state == RunState::Failed;
    let debt = failed.then(|| Debt::of_failure(root, wf, outcome, &ledger))?;
    (!debt.is_empty()).then(|| quarantine(root, &debt, &run_stamp(journal), origin_of))
}

/// [`quarantine`] over the paths a run wrote and its reports.
#[cfg(test)]
fn quarantine_paths(
    root: &Path,
    paths: &[String],
    reports: &[String],
    stamp: &str,
    origin_of: &dyn Fn(&str) -> Option<WriteOrigin>,
) -> serde_json::Value {
    let debt = Debt {
        paths: paths.to_vec(),
        reports: reports.to_vec(),
        ..Debt::default()
    };
    quarantine(root, &debt, stamp, origin_of)
}

#[cfg(test)]
mod hardening_tests;

#[cfg(test)]
mod kept_tests;

#[cfg(test)]
mod resumed_tests;

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]

    use std::collections::BTreeMap;

    use nika_event::settlement::{RunCause, RunSettlement};
    use nika_runtime::{TaskRecord, TerminalCause};

    use super::*;

    fn parsed(yaml: &str) -> RawWorkflow {
        nika_schema::parse(
            yaml,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses")
    }

    fn settled(status: TaskStatus, output: serde_json::Value) -> TaskRecord {
        let cause = match status {
            TaskStatus::Success => TerminalCause::Normal,
            TaskStatus::Failure => TerminalCause::VerbError,
            TaskStatus::Skipped => TerminalCause::Gate,
            // the owner's enum is `#[non_exhaustive]` (ADR-130): a state this
            // fixture does not model settles as an upstream cancellation.
            TaskStatus::Cancelled | _ => TerminalCause::Upstream,
        };
        let mut record = TaskRecord::unran(status, cause);
        record.output = output;
        record
    }

    /// The fixture: two single writers (`a` write · `e` edit), a fan-out
    /// writer (`f`), a non-writer invoke (`j`), an exec (`x`), and a
    /// writer that FAILED (`z`) — one of each kind the enumeration meets.
    const WF: &str = r#"
nika: quarantine-enum
permits:
  tools: ["nika:write", "nika:edit", "nika:read"]
  fs: { write: ["**"], read: ["**"] }
tasks:
  a:
    invoke: { tool: "nika:write", args: { path: "one.txt", content: "1" } }
  e:
    invoke: { tool: "nika:edit", args: { path: "two.txt" } }
  f:
    for_each: { items: ["u", "v"] }
    invoke: { tool: "nika:write", args: { path: "${{ item }}.txt", content: "x" } }
  j:
    invoke: { tool: "nika:read", args: { path: "one.txt" } }
  x:
    exec: { command: ["false"] }
  z:
    invoke: { tool: "nika:write", args: { path: "zed.txt", content: "z" } }
"#;

    fn outcome_with(records: &[(&str, TaskRecord)]) -> RunOutcome {
        RunOutcome::new(
            false,
            records
                .iter()
                .map(|(id, r)| ((*id).to_owned(), r.clone()))
                .collect::<BTreeMap<_, _>>(),
            BTreeMap::new(),
        )
    }

    /// No write-origins ledger: every origin is unknown.
    fn no_ledger(_: &str) -> Option<WriteOrigin> {
        None
    }

    /// The stamp the tests' quarantine dirs carry.
    const STAMP: &str = "2026-10-13T08-00-00Z-ab12";

    /// What the ledger records for a file the run created at `root/path`,
    /// read from the disk now: which file it is and its size.
    fn made(root: &Path, path: &str) -> Option<WriteOrigin> {
        use std::os::unix::fs::MetadataExt as _;
        let meta = std::fs::symlink_metadata(root.join(path)).ok()?;
        let identity = nika_kernel::fs::FileIdentity::new(meta.dev(), meta.ino(), meta.nlink());
        Some(WriteOrigin::Created {
            file: Some(CreatedFile::new(identity, meta.len())),
        })
    }

    /// A ledger that saw the run create every path under `root`.
    fn all_created(root: &Path) -> impl Fn(&str) -> Option<WriteOrigin> + '_ {
        move |path: &str| made(root, path)
    }

    /// A writer admitted because something failed (or whatever happened)
    /// writes the record of it: an error report is the point of the
    /// failure path, never its debt.
    #[test]
    fn a_writer_on_the_failure_path_is_spared() {
        let wf = parsed(
            "nika: spared\npermits:\n  tools: [\"nika:write\"]\n  exec: [\"false\"]\n  \
             fs: { write: [\"**\"] }\ntasks:\n  prep:\n    invoke: { tool: \"nika:write\", \
             args: { path: \"prep.txt\", content: \"1\" } }\n  build:\n    exec: { command: \
             [\"false\"] }\n  report:\n    after: { build: failure }\n    invoke: { tool: \
             \"nika:write\", args: { path: \"error.txt\", content: \"x\" } }\n  log:\n    \
             after: { build: terminal }\n    invoke: { tool: \"nika:write\", args: { path: \
             \"log.txt\", content: \"x\" } }\n",
        );
        let outcome = outcome_with(&[
            (
                "prep",
                settled(TaskStatus::Success, serde_json::json!("prep.txt")),
            ),
            (
                "build",
                settled(TaskStatus::Failure, serde_json::Value::Null),
            ),
            (
                "report",
                settled(TaskStatus::Success, serde_json::json!("error.txt")),
            ),
            (
                "log",
                settled(TaskStatus::Success, serde_json::json!("log.txt")),
            ),
        ]);
        assert_eq!(written_paths(&wf, &outcome, &no_ledger), ["prep.txt"]);
    }

    /// The person's own file stays where they keep it, edited; its
    /// original moves beside the quarantine; the file the run created
    /// moves; the manifest records the fold.
    #[test]
    fn an_existing_file_stays_and_its_original_is_kept_beside_the_quarantine() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        let dir = root.join(crate::store::QUARANTINE_DIR).join(STAMP);
        let notes = root.join("notes.md");
        std::fs::write(&notes, "edited by the run").expect("write");
        let staged = Path::new(crate::store::ORIGINALS_DIR)
            .join("run-1")
            .join("1-notes.md");
        std::fs::create_dir_all(root.join(staged.parent().expect("parent"))).expect("mkdir");
        std::fs::write(root.join(&staged), "my own notes").expect("stage");
        let report = root.join("report.md");
        std::fs::write(&report, "created by the run").expect("write");
        let notes_path = "notes.md".to_owned();
        let report_path = "report.md".to_owned();
        let report_made = made(root, &report_path);
        let origin_of = |path: &str| {
            if path == notes_path {
                Some(WriteOrigin::Existed {
                    original: Ok(staged.clone()),
                })
            } else {
                (path == report_path).then(|| report_made.clone()).flatten()
            }
        };

        let fold = quarantine_paths(
            root,
            &[notes_path.clone(), report_path.clone()],
            &[],
            STAMP,
            &origin_of,
        );

        assert_eq!(
            std::fs::read_to_string(&notes).expect("in place"),
            "edited by the run"
        );
        assert!(!report.exists(), "the file the run created moved");
        assert_eq!(
            std::fs::read_to_string(dir.join("report.md")).expect("moved"),
            "created by the run"
        );
        let original = dir.join("originals").join("notes.md");
        assert_eq!(
            std::fs::read_to_string(&original).expect("original kept"),
            "my own notes"
        );
        assert_eq!(fold["kept"][0]["path"], serde_json::json!(notes_path));
        let relative = Path::new(crate::store::QUARANTINE_DIR).join(STAMP);
        assert_eq!(
            fold["kept"][0]["original"],
            serde_json::json!(relative.join("originals/notes.md").to_string_lossy())
        );
        let manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join(MANIFEST)).expect("manifest"))
                .expect("json");
        assert_eq!(
            manifest["outputs"][0]["path"],
            serde_json::json!(report_path)
        );
        assert_eq!(
            fold["manifest"],
            serde_json::json!(relative.join(MANIFEST).to_string_lossy())
        );
    }

    /// Without a known origin nothing moves: the data-safe default.
    #[test]
    fn a_path_of_unknown_origin_stays_in_place() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        let file = root.join("unseen.txt");
        std::fs::write(&file, "x").expect("write");
        let path = "unseen.txt".to_owned();

        let fold = quarantine_paths(root, std::slice::from_ref(&path), &[], STAMP, &no_ledger);

        assert!(file.exists(), "nothing moves without a known origin");
        assert!(!root.join(".nika").exists(), "no move, no dir, no manifest");
        assert_eq!(
            fold["kept"][0],
            serde_json::json!({ "path": path, "action": "kept_in_place", "origin": "unknown" })
        );
    }

    /// A served run writes under its display root, not the process cwd:
    /// the moves happen under that root, the fold and the manifest keep
    /// the run's relative paths, and a restore at the same root puts the
    /// file back.
    #[test]
    fn a_root_anchored_quarantine_round_trips_through_restore() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        std::fs::create_dir_all(root.join("out")).expect("mkdir");
        std::fs::write(root.join("out/report.md"), "half done").expect("write");
        let dir = Path::new(crate::store::QUARANTINE_DIR).join("2026-10-12T11-00-00Z-cd34");

        let fold = quarantine_paths(
            root,
            &["out/report.md".to_owned()],
            &[],
            "2026-10-12T11-00-00Z-cd34",
            &all_created(root),
        );

        assert!(!root.join("out/report.md").exists(), "moved under the root");
        assert_eq!(
            fold["outputs"][0]["quarantined_to"],
            serde_json::json!(dir.join("report.md").to_string_lossy()),
            "the fold keeps the run's relative path"
        );
        assert!(
            root.join(&dir).join(MANIFEST).is_file(),
            "the manifest under the root"
        );

        let journal = Path::new(".nika/traces/2026-10-12T11-00-00Z-cd34.ndjson");
        let restored = restore_at(root, journal).expect("something to restore");
        assert_eq!(
            restored["restored"][0]["path"],
            serde_json::json!("out/report.md")
        );
        assert_eq!(
            std::fs::read_to_string(root.join("out/report.md")).expect("back"),
            "half done"
        );
    }

    /// The bytes the run left in a moved file are stated by their digest in the
    /// manifest and again by the restore, whatever a person made of the file in
    /// between; a file no digest was recorded for says nothing.
    #[test]
    fn a_restore_says_what_the_run_had_left_in_the_file() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        for name in ["known.md", "unknown.md"] {
            std::fs::write(root.join(name), "half done").expect("write");
        }
        let digest = crate::seal::sha256_hex(b"half done");
        let stamp = "2026-10-12T11-00-00Z-cd34";
        let left = digest.clone();
        let created = all_created(root);
        let origin_of = |path: &str| match created(path) {
            Some(WriteOrigin::Created { file: Some(file) }) if path == "known.md" => {
                Some(WriteOrigin::Created {
                    file: Some(file.leaving(&left)),
                })
            }
            other => other,
        };

        let paths = ["known.md".to_owned(), "unknown.md".to_owned()];
        let fold = quarantine_paths(root, &paths, &[], stamp, &origin_of);

        let dir = Path::new(crate::store::QUARANTINE_DIR).join(stamp);
        assert_eq!(
            fold["outputs"][0][WRITTEN_SHA256],
            serde_json::json!(digest)
        );
        assert!(fold["outputs"][1].get(WRITTEN_SHA256).is_none(), "{fold}");
        std::fs::write(root.join(&dir).join("known.md"), "corrected").expect("a person");

        let journal = format!(".nika/traces/{stamp}.ndjson");
        let restored = restore_at(root, Path::new(&journal)).expect("something to restore");
        let moved = |name: &str| dir.join(name).to_string_lossy().into_owned();
        assert_eq!(
            restored["restored"],
            serde_json::json!([
                { "path": "known.md", "restored_from": moved("known.md"), "written_sha256": digest },
                { "path": "unknown.md", "restored_from": moved("unknown.md") },
            ])
        );
        assert_eq!(
            std::fs::read_to_string(root.join("known.md")).expect("back"),
            "corrected"
        );
    }

    /// A resumed run gets back what its failed prior run moved aside,
    /// never over something that stands at the path now, and never from
    /// or to a place outside the quarantine dir or the project.
    #[test]
    fn a_resumed_run_gets_its_moved_files_back() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        let journal = Path::new(".nika/traces/2026-10-12T10-00-00Z-ab12.ndjson");
        let stamp = Path::new(crate::store::QUARANTINE_DIR).join("2026-10-12T10-00-00Z-ab12");
        std::fs::create_dir_all(root.join(&stamp)).expect("mkdir");
        std::fs::write(root.join(&stamp).join("report.md"), "created").expect("moved");
        std::fs::write(root.join(&stamp).join("taken.md"), "moved").expect("moved");
        std::fs::write(root.join(&stamp).join("escape.md"), "x").expect("moved");
        std::fs::write(root.join("taken.md"), "recreated since").expect("recreated");
        let entry = |path: &str, moved: &str| serde_json::json!({ "path": path, "quarantined_to": stamp.join(moved).to_string_lossy() });
        let manifest = serde_json::json!({ "outputs": [
            entry("out/report.md", "report.md"),
            entry("taken.md", "taken.md"),
            entry("../outside.md", "escape.md"),
            { "path": "hosts.md", "quarantined_to": "/etc/hosts" },
        ] });
        std::fs::write(
            root.join(&stamp).join(MANIFEST),
            serde_json::to_vec(&manifest).expect("json"),
        )
        .expect("manifest");

        let restored = restore_at(root, journal).expect("something to restore");

        assert_eq!(
            std::fs::read_to_string(root.join("out/report.md")).expect("back"),
            "created"
        );
        assert_eq!(
            restored["restored"][0]["path"],
            serde_json::json!("out/report.md")
        );
        assert_eq!(
            std::fs::read_to_string(root.join("taken.md")).expect("untouched"),
            "recreated since"
        );
        for refused in 1..=3 {
            assert_eq!(
                restored["restored"][refused]["action"],
                serde_json::json!("left_quarantined"),
                "{restored}"
            );
        }
        assert!(
            root.join(&stamp).join("escape.md").exists(),
            "never moved out"
        );
        let again = restore_at(root, journal).expect("the refusals still stand");
        assert!(
            again["restored"]
                .as_array()
                .is_some_and(|entries| entries.iter().all(|e| e["path"] != "out/report.md")),
            "a file already put back is not mentioned again: {again}"
        );
        assert!(
            restore_at(root, Path::new(".nika/traces/none.ndjson")).is_none(),
            "no manifest, nothing to restore"
        );
    }

    /// The kinds and the parsed frames of a journal, in order.
    fn frames(sink: &crate::journal::TraceFileSink) -> Vec<serde_json::Value> {
        let raw = std::fs::read_to_string(sink.path().expect("opened")).expect("journal");
        raw.lines()
            .map(|line| serde_json::from_str(line).expect("one JSON frame"))
            .collect()
    }

    /// A frame's field value by key (`null` when absent).
    fn field(frame: &serde_json::Value, key: &str) -> serde_json::Value {
        frame["fields"]
            .as_array()
            .and_then(|fields| fields.iter().find(|kv| kv["key"] == key))
            .map_or(serde_json::Value::Null, |kv| kv["value"].clone())
    }

    /// Journal before seal: the teardown's quarantine lands as ONE
    /// `quarantine_recorded` frame before the seal mints, inside the chain
    /// it signs; and with no signing key the frame lands all the same, so an
    /// unsigned run's journal says what its teardown did with the files.
    #[test]
    fn the_quarantine_is_journaled_before_the_seal_signed_or_not() {
        use nika_runtime::EventSink as _;
        let tmp = tempfile::tempdir().expect("tempdir");
        let digest = "ab".repeat(32);
        let mut teardown = crate::seal::SealTeardown::new();
        teardown.quarantine = Some(serde_json::json!({
            "dir": ".nika/quarantine/2026-10-12T10-00-00Z-ab12",
            "outputs": [
                { "path": "report.md", "quarantined_to": ".nika/quarantine/2026-10-12T10-00-00Z-ab12/report.md" },
                { "path": "gone.md", "error": "No such file or directory", "action": "left_in_place" },
            ],
            "kept": [
                { "path": "notes.md", "action": "kept_in_place", "original": ".nika/quarantine/2026-10-12T10-00-00Z-ab12/originals/notes.md" },
            ],
            "manifest": ".nika/quarantine/2026-10-12T10-00-00Z-ab12/manifest.json",
            "manifest_sha256": digest,
        }));
        let opened = |name: &str| {
            let mut sink = crate::journal::TraceFileSink::new(tmp.path().join(name));
            for (kind, ms) in [
                (EventKind::WorkflowStarted, 1),
                (EventKind::WorkflowFailed, 2),
            ] {
                sink.emit(Event::new(
                    EventId::generate(),
                    Timestamp::from_unix_ms(ms),
                    kind,
                ));
            }
            sink
        };

        let mut signed = opened("signed");
        let key = minisign::KeyPair::generate_unencrypted_keypair().expect("test key");
        let public = key.pk.to_box().expect("public box").to_string();
        let secret = key.sk;
        assert!(crate::journal::seal_journal_with_key(
            &mut signed,
            Some("cafe"),
            Some(&teardown),
            move || Some((secret, public)),
        ));
        let kinds: Vec<String> = frames(&signed)
            .iter()
            .map(|frame| frame["kind"].as_str().unwrap_or_default().to_owned())
            .collect();
        assert_eq!(
            kinds,
            [
                "workflow_started",
                "workflow_failed",
                "quarantine_recorded",
                "run_sealed"
            ]
        );

        let mut unsigned = opened("unsigned");
        assert!(!crate::journal::seal_journal_with_key(
            &mut unsigned,
            Some("cafe"),
            Some(&teardown),
            || None,
        ));
        let all = frames(&unsigned);
        let last = all.last().expect("a last frame");
        assert_eq!(
            last["kind"], "quarantine_recorded",
            "no key, still journaled"
        );
        assert_eq!(
            field(last, "dir"),
            ".nika/quarantine/2026-10-12T10-00-00Z-ab12"
        );
        assert_eq!(field(last, "moved"), 1);
        assert_eq!(field(last, "missed"), 1);
        assert_eq!(field(last, "kept"), 1);
        assert_eq!(
            field(last, "manifest"),
            ".nika/quarantine/2026-10-12T10-00-00Z-ab12/manifest.json"
        );
        assert_eq!(field(last, "manifest_sha256"), serde_json::json!(digest));

        let mut clean = opened("clean");
        assert!(!crate::journal::seal_journal_with_key(
            &mut clean,
            Some("cafe"),
            Some(&crate::seal::SealTeardown::new()),
            || None,
        ));
        assert_eq!(frames(&clean).len(), 2, "no quarantine, no frame");
    }

    /// The manifest's digest is the sha256 of the bytes on disk, so the
    /// journal frame that carries it binds the manifest to the chain.
    #[test]
    fn the_manifest_digest_is_the_sha256_of_its_bytes() {
        use sha2::Digest as _;
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        std::fs::write(root.join("made.txt"), "half done").expect("write");
        let dir = Path::new(crate::store::QUARANTINE_DIR).join("2026-10-12T12-00-00Z-ef56");

        let fold = quarantine_paths(
            root,
            &["made.txt".to_owned()],
            &[],
            "2026-10-12T12-00-00Z-ef56",
            &all_created(root),
        );

        let bytes = std::fs::read(root.join(&dir).join(MANIFEST)).expect("manifest");
        let expected = format!("{:x}", sha2::Sha256::digest(&bytes));
        assert_eq!(fold["manifest_sha256"], serde_json::json!(expected));
    }

    /// A resumed run runs again exactly the writers whose file stayed in
    /// quarantine: a single path, one element of a fan-out's array; never a
    /// writer whose file came back, nor a reader whose output names the path.
    #[test]
    fn the_writers_whose_file_stayed_in_quarantine_run_again() {
        let wf = parsed(WF);
        let prior = |output: serde_json::Value| {
            nika_runtime::resume::PriorSuccess::new("def".to_owned(), "input".to_owned(), output)
        };
        let mut plan = ResumePlan::new();
        plan.insert("a".to_owned(), prior(serde_json::json!("one.txt")));
        plan.insert("e".to_owned(), prior(serde_json::json!("two.txt")));
        plan.insert("f".to_owned(), prior(serde_json::json!(["u.txt", "v.txt"])));
        plan.insert("j".to_owned(), prior(serde_json::json!("one.txt")));
        let restored = serde_json::json!({
            "dir": ".nika/quarantine/2026-10-12T10-00-00Z-ab12",
            "restored": [
                { "path": "one.txt", "action": "left_quarantined", "reason": "something stands at the path" },
                { "path": "two.txt", "restored_from": ".nika/quarantine/2026-10-12T10-00-00Z-ab12/two.txt" },
                { "path": "v.txt", "action": "left_quarantined", "reason": "outside the quarantine dir or the project" },
            ],
        });

        let stays = left_quarantined(&restored);

        assert_eq!(
            stays.iter().map(String::as_str).collect::<Vec<_>>(),
            ["one.txt", "v.txt"]
        );
        assert_eq!(tasks_naming(&plan, &wf, &stays), ["a", "f"]);
        assert!(
            left_quarantined(&serde_json::json!({ "restored": [] })).is_empty(),
            "everything came back: nothing runs again"
        );
    }

    /// The enumeration picks EXACTLY the success-settled writer/edit
    /// paths — string output AND the fan-out array — and skips the
    /// non-writer invoke, the exec task, and the failed writer.
    #[test]
    fn the_enumeration_picks_exactly_the_success_settled_writer_paths() {
        let wf = parsed(WF);
        let outcome = outcome_with(&[
            (
                "a",
                settled(TaskStatus::Success, serde_json::json!("one.txt")),
            ),
            (
                "e",
                settled(TaskStatus::Success, serde_json::json!("two.txt")),
            ),
            (
                "f",
                settled(
                    TaskStatus::Success,
                    serde_json::json!(["u.txt", "v.txt", "u.txt"]), // fan-out + an in-array dupe
                ),
            ),
            (
                "j",
                settled(TaskStatus::Success, serde_json::json!("one.txt")),
            ),
            ("x", settled(TaskStatus::Failure, serde_json::Value::Null)),
            ("z", settled(TaskStatus::Failure, serde_json::Value::Null)),
        ]);
        let paths = written_paths(&wf, &outcome, &no_ledger);
        assert_eq!(
            paths,
            ["one.txt", "two.txt", "u.txt", "v.txt"],
            "workflow order · dedupe first-wins (the reader's output never \
             counts — `j` is no writer — and the failed `z` is out): {paths:?}"
        );
    }

    /// A writer whose record is missing (never scheduled) or settled
    /// Cancelled contributes NOTHING — only Success is debt.
    #[test]
    fn only_success_is_debt() {
        let wf = parsed(WF);
        let outcome = outcome_with(&[
            (
                "a",
                settled(TaskStatus::Success, serde_json::json!("one.txt")),
            ),
            ("e", settled(TaskStatus::Cancelled, serde_json::Value::Null)),
            // `f` · `j` · `x` · `z` never settled — no record at all.
        ]);
        assert_eq!(written_paths(&wf, &outcome, &no_ledger), ["one.txt"]);
    }

    /// H7 — a RECOVERED writer is not debt: the task failed, its
    /// `on_error: recover:` arm settled it, and the record's `output` is
    /// the AUTHOR-SUPPLIED fallback value — a path no verb of this run
    /// wrote. Moving it would rename an arbitrary author-named file past
    /// the permits boundary, so the enumeration names NOTHING and the
    /// fold never happens.
    #[test]
    fn a_recovered_writers_output_is_not_debt() {
        let wf = parsed(WF);
        let mut recovered = TaskRecord::unran(TaskStatus::Success, TerminalCause::Recovered);
        recovered.output = serde_json::json!("author-named.txt");
        recovered.recovered_from = Some(nika_runtime::TaskErrorRecord::new(
            "NIKA-BUILTIN-WRITE-001",
            "the write failed",
            false,
        ));
        let outcome = outcome_with(&[("a", recovered)]);
        assert!(
            written_paths(&wf, &outcome, &no_ledger).is_empty(),
            "the recover arm's value is no path this run wrote"
        );
        assert!(
            attend_origins(Path::new(""), &wf, &outcome, None, &no_ledger).is_none(),
            "no debt, no quarantine fold"
        );
    }

    /// A cache hit whose file this resumed run put back from quarantine is
    /// this run's debt again (its ledger adopted the path): if this run
    /// fails too, the file moves back instead of passing for a whole one.
    #[test]
    fn a_cache_hit_the_resume_put_back_is_debt_again() {
        let wf = parsed(WF);
        let mut outcome = outcome_with(&[(
            "a",
            settled(TaskStatus::Success, serde_json::json!("one.txt")),
        )]);
        outcome.cache_hits.push("a".to_owned());
        let adopted = |_: &str| Some(WriteOrigin::Created { file: None });
        assert_eq!(written_paths(&wf, &outcome, &adopted), ["one.txt"]);
    }

    /// H8 — a CACHE-HIT writer is not debt: a resumed run's hit
    /// rehydrates a PRIOR run's honest output (status Success · cause
    /// Normal — the hit is visible only on `outcome.cache_hits`).
    /// Nothing was written here, so the enumeration names NOTHING.
    #[test]
    fn a_cache_hit_writers_output_is_not_debt() {
        let wf = parsed(WF);
        let mut outcome = outcome_with(&[(
            "a",
            settled(TaskStatus::Success, serde_json::json!("one.txt")),
        )]);
        outcome.cache_hits.push("a".to_owned());
        assert!(
            written_paths(&wf, &outcome, &no_ledger).is_empty(),
            "the rehydrated output is the prior run's, not this run's debt"
        );
        assert!(
            attend_origins(Path::new(""), &wf, &outcome, None, &no_ledger).is_none(),
            "no debt, no quarantine fold"
        );
    }

    /// The lane gate: a COMPLETED run attests nothing even when writers
    /// settled (absent is honest — the no-fake-zero posture); a failed
    /// run with no writer debt attests nothing either.
    #[test]
    fn attend_folds_only_for_a_failed_run_with_debt() {
        let wf = parsed(WF);
        let mut ok = outcome_with(&[(
            "a",
            settled(TaskStatus::Success, serde_json::json!("one.txt")),
        )]);
        ok = ok.with_settlement(RunSettlement::new(RunState::Succeeded, RunCause::Normal));
        assert!(
            attend_origins(Path::new(""), &wf, &ok, None, &no_ledger).is_none(),
            "a clean run: no key"
        );

        let empty = RunOutcome::new(false, BTreeMap::new(), BTreeMap::new());
        assert!(
            attend_origins(Path::new(""), &wf, &empty, None, &no_ledger).is_none(),
            "a failed run with no debt: no key"
        );
    }

    /// Cancellation preserves resume checkpoints; actual task, budget and
    /// output-contract failures retain the quarantine obligation.
    #[test]
    fn attend_uses_the_typed_run_state() {
        let wf = parsed(WF);
        for (state, cause, quarantined) in [
            (RunState::Succeeded, RunCause::Normal, false),
            (RunState::Paused, RunCause::HumanGate, false),
            (RunState::Cancelled, RunCause::Operator, false),
            (RunState::Failed, RunCause::TaskFailed, true),
            (RunState::Failed, RunCause::Budget, true),
            (RunState::Failed, RunCause::OutputContract, true),
        ] {
            // A nameless path exercises the gate without moving any file or
            // creating a quarantine directory. The real CLI test owns files.
            let outcome =
                outcome_with(&[("a", settled(TaskStatus::Success, serde_json::json!("/")))])
                    .with_settlement(RunSettlement::new(state, cause));
            assert_eq!(
                attend_origins(Path::new(""), &wf, &outcome, None, &no_ledger).is_some(),
                quarantined,
                "quarantine eligibility for {state:?}/{cause:?}"
            );
        }
    }

    /// The moves: files land under the stamp dir named by file name; a
    /// shared file name takes the deterministic `--<n>` suffix; the fold
    /// states every entry.
    #[test]
    fn the_moves_land_under_the_stamp_dir_with_collision_suffixes() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        let relative = Path::new(crate::store::QUARANTINE_DIR).join(STAMP);
        let dir = root.join(&relative);
        let first = root.join("out.txt");
        let second = root.join("nested").join("out.txt");
        std::fs::create_dir_all(second.parent().expect("parent")).expect("mkdir");
        std::fs::write(&first, "first").expect("write");
        std::fs::write(&second, "second").expect("write");

        let paths = vec!["out.txt".to_owned(), "nested/out.txt".to_owned()];
        let fold = quarantine_paths(root, &paths, &[], STAMP, &all_created(root));

        assert!(
            !first.exists() && !second.exists(),
            "the old paths are gone"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("out.txt")).expect("moved"),
            "first"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("out--2.txt")).expect("suffixed"),
            "second"
        );
        assert_eq!(fold["outputs"][0]["path"], serde_json::json!(paths[0]));
        assert_eq!(
            fold["outputs"][0]["quarantined_to"],
            serde_json::json!(relative.join("out.txt").to_string_lossy())
        );
        assert_eq!(
            fold["outputs"][1]["quarantined_to"],
            serde_json::json!(relative.join("out--2.txt").to_string_lossy())
        );
        assert_eq!(
            fold["dir"],
            serde_json::json!(relative.to_string_lossy()),
            "the fold names its dir"
        );
    }

    /// The stated miss: a move that fails (the source is gone) rides as
    /// `{path, error, action}` — never silent, never a panic, and the
    /// sibling entries still move.
    #[test]
    fn a_failed_move_is_a_stated_miss_never_fatal() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path();
        let relative = Path::new(crate::store::QUARANTINE_DIR).join(STAMP);
        let dir = root.join(&relative);
        let real = root.join("real.txt");
        std::fs::write(&real, "here").expect("write");
        // The run created `ghost.txt` too, which is gone by the teardown.
        std::fs::write(root.join("ghost.txt"), "gone").expect("write");
        let ghost_made = made(root, "ghost.txt");
        std::fs::remove_file(root.join("ghost.txt")).expect("remove");

        let paths = vec!["ghost.txt".to_owned(), "real.txt".to_owned()];
        let origin_of = |path: &str| {
            if path == "ghost.txt" {
                ghost_made.clone()
            } else {
                made(root, path)
            }
        };
        let fold = quarantine_paths(root, &paths, &[], STAMP, &origin_of);

        assert_eq!(
            fold["outputs"][0]["action"],
            serde_json::json!("left_in_place"),
            "the miss is stated: {fold}"
        );
        assert!(
            fold["outputs"][0]["error"]
                .as_str()
                .is_some_and(|e| !e.is_empty()),
            "the miss names WHY: {fold}"
        );
        assert!(
            fold["outputs"][0].get("quarantined_to").is_none(),
            "a miss never fakes a target: {fold}"
        );
        assert_eq!(
            fold["outputs"][1]["quarantined_to"],
            serde_json::json!(relative.join("real.txt").to_string_lossy()),
            "the sibling still moved"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("real.txt")).expect("moved"),
            "here"
        );
    }

    /// The stamp: the journal's file stem when one opened; the fallback
    /// mint keeps the journal's `<ISO-compact>-<tail>` shape.
    #[test]
    fn the_run_stamp_prefers_the_journal_stem() {
        let journal = Path::new(".nika/traces/2026-07-29T13-40-01Z-a3f2.ndjson");
        assert_eq!(
            run_stamp(Some(journal)),
            "2026-07-29T13-40-01Z-a3f2",
            "the debt dir ties to the journal that attests it"
        );
        let minted = mint_stamp();
        let (ts, short) = minted.rsplit_once('-').expect("the shape holds");
        assert_eq!(short.len(), 4, "the uuid tail: {minted}");
        assert!(short.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(
            ts.ends_with('Z') && !ts.contains(':'),
            "path-safe: {minted}"
        );
    }
}
