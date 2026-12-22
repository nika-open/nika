// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A crashed run's leftovers, settled by the next run. A run killed before
//! its teardown (SIGKILL, a machine that went down) leaves its staging
//! directory under `.nika/originals/<execution>/`: the copies of the
//! person's files it changed, and one record per path it first wrote
//! (`<n>.json`, written by the write-origins ledger before each write).
//!
//! When the journal's lease proves that run dead, the next run settles its
//! leftovers the way its own teardown would have. A file it created moves
//! under `.nika/quarantine/<its stamp>/` only when its bytes are still
//! exactly the ones it last wrote (the record's digest): a file the person
//! changed since, or one whose last write left no digest, stays in place
//! and the fold says why. A person's file it changed stays where they keep
//! it, and its original moves under `originals/`. The fold lands as that
//! dir's manifest, so `--resume` of the crashed journal puts the moved
//! files back. A staging directory whose run is alive, or whose liveness
//! this host cannot judge, is never touched; one a run had begun to put
//! away is left as it is and said, with the folder that holds what had been
//! moved. A record may be missing or torn (a power
//! failure may take one the ledger did not wait for): a file the journal
//! says the run wrote and no record names is never moved, and is said. The
//! journal names nothing of a task that did not end, so a run that stopped
//! inside one that writes files, such as a long `for_each:`, says that much.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use nika_event::{Event, EventKind};

use crate::liveness::Liveness;
use crate::resume::str_field;

/// A created file past this size has no digest: the ledger reads back only
/// what it would copy (its 64 MiB original bound), so a larger file cannot
/// be proven unchanged.
const DIGEST_MAX: u64 = 64 * 1024 * 1024;

/// The fold's key for the files the journal says the run wrote and no record names, each
/// `{path, task, stands}`.
const UNRECORDED: &str = "unrecorded";

/// The fold's key for the count of the records that do not read back.
const TORN_RECORDS: &str = "torn_records";

/// The fold's key, `true` for a run that stopped inside a task that had written files: the
/// journal names none of them.
const UNFINISHED: &str = "unfinished";

/// How a file starts that an atomic write had not put in its place yet. In a staging directory it
/// holds nothing of worth: the run changes a person's file only once its copy is in place.
const SPARE: &str = ".nika-tmp.";

/// How a journal spells the decision to let a task write a file, before the file's path.
const WRITE_GATE: &str = "permits.fs.write ";

/// Why a created file that no longer holds the run's bytes stays where it is.
const DIFFERS: &str = "it differs from what the last run wrote";

/// Settle every crashed run's leftovers under the project at `root`: one
/// fold per run settled (or left as a run had begun to put them away), in
/// staging order, for the caller to say. Each fold names the crashed run's
/// stamp under `crashed`, and under `dir` the folder of what was moved.
#[must_use]
pub fn settle_crashed(root: &Path) -> Vec<serde_json::Value> {
    let Ok(entries) = std::fs::read_dir(root.join(crate::store::ORIGINALS_DIR)) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
        .iter()
        .filter_map(|name| settle_one(root, name))
        .collect()
}

/// The journal of the run whose staging directory is `name` (its execution
/// id), when the store holds one: the project's own store, else the trace
/// folder the run's records name, when it kept its trace in another project
/// (#2383).
fn journal_of(root: &Path, name: &str) -> Option<PathBuf> {
    let nika = nika_fs::OwnedDir::open(&root.join(".nika")).ok()?;
    if let Some(file) = crate::cost_journal::trace_of(&nika, name) {
        return Some(root.join(crate::store::TRACE_DIR).join(file));
    }
    let staging = root.join(crate::store::ORIGINALS_DIR).join(name);
    let traces = (read_records(&staging).read.iter())
        .find_map(|record| record["traces"].as_str().map(PathBuf::from))?;
    let held = nika_fs::OwnedDir::open(&traces).ok()?;
    Some(traces.join(crate::cost_journal::trace_in(&held, name)?))
}

/// Settle one staging directory when its run is provably dead.
fn settle_one(root: &Path, name: &str) -> Option<serde_json::Value> {
    let journal = journal_of(root, name)?;
    if !matches!(crate::liveness::probe(&journal), Liveness::Dead { .. }) {
        return None;
    }
    let stamp = journal.file_stem()?.to_string_lossy().into_owned();
    let dir = PathBuf::from(crate::store::QUARANTINE_DIR).join(&stamp);
    let staging = PathBuf::from(crate::store::ORIGINALS_DIR).join(name);
    if root.join(&dir).exists() {
        // An earlier run settled it, or one was stopped while it put the files away: its own
        // teardown, or a later run that settled it, which nothing here tells apart. What moved
        // is in its own dir, and the staging stays rather than being half merged.
        let manifest = std::fs::read(root.join(&dir).join(super::MANIFEST)).unwrap_or_default();
        let settled = serde_json::from_slice::<serde_json::Value>(&manifest)
            .is_ok_and(|fold| fold["crashed"].is_string());
        return Some(serde_json::json!({
            "crashed": stamp,
            "dir": dir.to_string_lossy(),
            "staging_left": staging.to_string_lossy(),
            "reason": if settled {
                "an earlier run settled it, and the copies there are originals of files it changed"
            } else {
                "a run stopped while it put those files away"
            },
        }));
    }
    let mut place = super::Place::new(root, &stamp);
    let records = read_records(&root.join(&staging));
    let mut fold = settle_records(&mut place, root, &staging, &dir, &records.read);
    if let Some(map) = fold.as_object_mut() {
        map.insert("crashed".to_owned(), stamp.clone().into());
        let events = crate::recover::load_events(&journal.to_string_lossy()).unwrap_or_default();
        let allowed = allowed(&events);
        let unrecorded = unrecorded(root, (&events, &allowed), &records.read);
        if !unrecorded.is_empty() {
            map.insert(UNRECORDED.to_owned(), unrecorded.into());
        }
        if unfinished(&allowed, &records.read) {
            map.insert(UNFINISHED.to_owned(), true.into());
        }
        if records.torn > 0 {
            map.insert(TORN_RECORDS.to_owned(), records.torn.into());
        }
    }
    if place.opened() {
        super::record_manifest(&mut place, &dir, &mut fold);
    }
    release_staging(root, &staging, &mut fold);
    Some(fold)
}

/// The moves of one crashed run, as a quarantine fold. A created file moves
/// only while it is the very file the crashed run's last write left (its
/// record names it), held as the live quarantine holds it.
fn settle_records(
    place: &mut super::Place<'_>,
    root: &Path,
    staging: &Path,
    dir: &Path,
    records: &[serde_json::Value],
) -> serde_json::Value {
    let originals = dir.join("originals");
    let mut outputs = Vec::new();
    let mut kept = Vec::new();
    let mut taken = BTreeSet::new();
    let mut taken_originals = BTreeSet::new();
    for record in records {
        let Some(path) = record["path"].as_str() else {
            continue;
        };
        if !inside(Path::new(path)) {
            kept.push(serde_json::json!({
                "path": path,
                "action": "kept_in_place",
                "reason": "outside the project",
            }));
            continue;
        }
        match record["origin"].as_str() {
            Some("created") => match unchanged(root, path, record["sha256"].as_str()) {
                Ok(true) => {
                    let made = recorded_file(record);
                    let moved = super::move_aside(place, path, made.as_ref(), &mut taken);
                    outputs.push(super::output_entry(dir, path, made.as_ref(), moved));
                }
                Ok(false) => {}
                Err(reason) => kept.push(serde_json::json!({
                    "path": path,
                    "action": "kept_in_place",
                    "reason": reason,
                })),
            },
            Some("existed") => {
                let original = match record["original"].as_str() {
                    Some(copy) if is_name(copy) => Ok(staging.join(copy)),
                    Some(_) => Err("its original was recorded under an unusable name".to_owned()),
                    None => Err(record["original_error"]
                        .as_str()
                        .unwrap_or("no original was recorded")
                        .to_owned()),
                };
                let moved = super::keep_original(place, path, original, &mut taken_originals);
                kept.push(super::kept_entry(&originals, path, moved));
            }
            _ => {}
        }
    }
    let mut fold = serde_json::json!({
        "dir": dir.to_string_lossy(),
        "outputs": outputs,
    });
    if let Some(map) = fold.as_object_mut()
        && !kept.is_empty()
    {
        map.insert("kept".to_owned(), serde_json::Value::Array(kept));
    }
    fold
}

/// The records of a staging directory.
#[derive(Default)]
struct Records {
    /// Those that read back, in sighting order.
    read: Vec<serde_json::Value>,
    /// How many do not (torn by a power failure): their files stay as they are.
    torn: usize,
}

/// The staging records (`<n>.json`): those that name a path, and the count of the others.
fn read_records(staging: &Path) -> Records {
    let mut records = Records::default();
    let Ok(entries) = std::fs::read_dir(staging) else {
        return records;
    };
    let mut numbered: Vec<(u64, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let number = name.strip_suffix(".json")?.parse::<u64>().ok()?;
            Some((number, entry.path()))
        })
        .collect();
    numbered.sort();
    for (_, path) in numbered {
        let bytes = std::fs::read(path).unwrap_or_default();
        match serde_json::from_slice::<serde_json::Value>(&bytes) {
            Ok(record) if record["path"].is_string() => records.read.push(record),
            _ => records.torn += 1,
        }
    }
    records
}

/// What the journal says the run's own tasks were allowed, each task beside the tool
/// (`nika:write`) or the file (`permits.fs.write out/a.md`): a frame lands per call, those of a
/// `for_each:` included, once its task ended.
fn allowed(events: &[Event]) -> BTreeSet<(&str, &str)> {
    (events.iter())
        .filter(|event| event.kind == EventKind::PermitChecked)
        .filter(|event| str_field(event, "decision") == Some("allow"))
        .filter_map(|event| Some((str_field(event, "task")?, str_field(event, "gate")?)))
        .collect()
}

/// The files the run's journal says a `nika:write` or `nika:edit` of its own wrote and none of
/// its `records` names, each with its task and whether a file stands there. Nothing proves what
/// the run left at such a path, so nothing there moves. A task served from an earlier journal, and
/// a value a recovery gave in place of a write's, name no file this run wrote. The note of a
/// `for_each:` names no tool, so what its calls were `allowed` tells its files.
fn unrecorded(
    root: &Path,
    (events, allowed): (&[Event], &BTreeSet<(&str, &str)>),
    records: &[serde_json::Value],
) -> Vec<serde_json::Value> {
    let plan = crate::resume::fold_plan(events).plan;
    let mut named: BTreeSet<&str> = (records.iter())
        .filter_map(|record| record["path"].as_str())
        .collect();
    let mut unrecorded = Vec::new();
    for event in events {
        let Some((task, prior)) = str_field(event, "task")
            .filter(|_| event.kind == EventKind::TaskCompleted)
            .filter(|task| {
                (super::WRITER_TOOLS.iter()).any(|tool| allowed.contains(&(*task, *tool)))
            })
            .and_then(|task| plan.get(task).map(|prior| (task, prior)))
        else {
            continue;
        };
        for path in written(prior) {
            let gate = format!("{WRITE_GATE}{path}");
            if allowed.contains(&(task, gate.as_str())) && named.insert(path) {
                unrecorded.push(serde_json::json!({
                    "path": path,
                    "task": task,
                    "stands": std::fs::symlink_metadata(root.join(path)).is_ok(),
                }));
            }
        }
    }
    unrecorded
}

/// Whether the run stopped inside a task that had written files: a record names a path that no
/// task which ended was `allowed` to write. What a child workflow was allowed is in its own
/// journal, so the file it changed says nothing here.
fn unfinished(allowed: &BTreeSet<(&str, &str)>, records: &[serde_json::Value]) -> bool {
    let ended: BTreeSet<&str> = (allowed.iter())
        .filter_map(|(_, gate)| gate.strip_prefix(WRITE_GATE))
        .collect();
    (records.iter())
        .filter(|record| record["child"] != true)
        .filter_map(|record| record["path"].as_str())
        .any(|path| !ended.contains(path))
}

/// The paths a writer's journaled success names: its output, or each row of a fan-out that no
/// recovery gave.
fn written(prior: &nika_runtime::resume::PriorSuccess) -> Vec<&str> {
    match (&*prior.output, &prior.recovery) {
        (serde_json::Value::String(path), None) => vec![path.as_str()],
        (serde_json::Value::Array(rows), recovery) => (rows.iter().enumerate())
            .filter(|(row, _)| !(recovery.as_ref()).is_some_and(|mark| mark.rows.contains(row)))
            .filter_map(|(_, path)| path.as_str())
            .collect(),
        _ => Vec::new(),
    }
}

/// Whether a created file is still exactly what the crashed run last wrote:
/// `Ok(true)` moves it, `Ok(false)` means it is gone (nothing to settle),
/// and `Err` says why it stays.
fn unchanged(root: &Path, path: &str, digest: Option<&str>) -> Result<bool, String> {
    let target = root.join(path);
    let Ok(meta) = std::fs::symlink_metadata(&target) else {
        return Ok(false);
    };
    if !meta.is_file() {
        return Err("it is no longer a regular file".to_owned());
    }
    let Some(digest) = digest else {
        return Err("its last write left no digest to prove it unchanged".to_owned());
    };
    if meta.len() > DIGEST_MAX {
        return Err(DIFFERS.to_owned());
    }
    let bytes = std::fs::read(&target).map_err(|e| format!("it could not be read: {e}"))?;
    if crate::seal::sha256_hex(&bytes) == digest {
        Ok(true)
    } else {
        Err(DIFFERS.to_owned())
    }
}

/// Which file the crashed run's last write left at a created path, as its
/// record names it (`device`, `inode`, `len`, `sha256`); `None` when the record
/// names none (an older engine wrote it): then nothing moves.
fn recorded_file(record: &serde_json::Value) -> Option<nika_runtime::CreatedFile> {
    let number = |key: &str| record[key].as_u64();
    let identity = nika_kernel::fs::FileIdentity::new(number("device")?, number("inode")?, 1);
    let file = nika_runtime::CreatedFile::new(identity, number("len")?);
    Some(match record["sha256"].as_str() {
        Some(digest) => file.leaving(digest),
        None => file,
    })
}

/// A relative path that stays inside the project (no root, no `..`).
fn inside(path: &Path) -> bool {
    path.is_relative()
        && path.components().all(|component| {
            matches!(
                component,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        })
}

/// A single plain file name, as the ledger names its copies.
fn is_name(name: &str) -> bool {
    let path = Path::new(name);
    path.file_name()
        .is_some_and(|file| file == path.as_os_str())
}

/// Remove the staging directory once only records remain in it, or a write of
/// one that the crash cut short ([`SPARE`]); a copy left there (a move that
/// failed, an unrecorded copy) keeps the directory, and the fold names it.
fn release_staging(root: &Path, staging: &Path, fold: &mut serde_json::Value) {
    let at = root.join(staging);
    let leftover = std::fs::read_dir(&at).is_ok_and(|entries| {
        entries.filter_map(Result::ok).any(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            !name.starts_with(SPARE)
                && (name.strip_suffix(".json")).is_none_or(|number| number.parse::<u64>().is_err())
        })
    });
    if leftover {
        if let Some(map) = fold.as_object_mut() {
            map.insert("staging_left".to_owned(), staging.to_string_lossy().into());
        }
    } else {
        let _ = std::fs::remove_dir_all(&at);
    }
}

#[cfg(test)]
mod tests;
