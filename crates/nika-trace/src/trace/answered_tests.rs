// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! #1968 · an answered pause on the explicit surface: `trace ls` says
//! `answered` and counts only the pauses that still wait, `trace ls --json`
//! keeps `state: "paused"` and adds `awaits_answer`, and `trace rm` removes
//! an answered pause without `--force`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use nika_event::EventKind;
use nika_types::id::{ExecutionId, TraceId};
use nika_types::resource::{KeyValue, Value};
use uuid::Uuid;

use crate::display::theme::Theme;
use crate::exit;
use crate::trace::manage::{RmTarget, ls_in, ls_json_in, rm_bulk_by, rm_in};
use crate::trace::store::tests::{event, ndjson, run_events, stage_trace, temp_store};

fn plain() -> Theme {
    Theme::new(false, false, false)
}

/// One run's journal body: every frame carries the execution `run`, as the
/// journal writer stamps it, and the opening frame names the run it
/// continued, when it continued one. A continuation settles the task the
/// pause names (`gate`) before its terminal.
fn run_of(workflow: &str, terminal: EventKind, run: u128, continued: Option<u128>) -> String {
    let gate = continued.map(|_| EventKind::TaskCompleted);
    leg_of(workflow, (gate, terminal), run, continued)
}

/// [`run_of`], saying what the run did at the task the pause names:
/// `Some(kind)` writes that frame for `gate`, `None` writes none (the run
/// ended before the gate).
fn leg_of(
    workflow: &str,
    (gate, terminal): (Option<EventKind>, EventKind),
    run: u128,
    continued: Option<u128>,
) -> String {
    let execution = |n: u128| ExecutionId::new(Uuid::from_u128(n));
    let mut events = run_events(workflow, Some(terminal));
    if let Some(kind) = gate {
        events.insert(events.len() - 1, event(kind, "task", "gate", 15));
    }
    if let Some(from) = continued {
        let link = TraceId::from(execution(from)).to_string();
        events[0] = events[0]
            .clone()
            .with_field(KeyValue::new("resumed_from", Value::String(link)));
    }
    let stamped: Vec<_> = events
        .into_iter()
        .map(|event| event.with_execution(execution(run)))
        .collect();
    ndjson(&stamped)
}

const HOUR: u64 = 3_600;

/// A store with an answered pause (`asked.ndjson`, continued by
/// `leg.ndjson`) and a pause nobody continued (`waiting.ndjson`).
fn store_with_an_answered_pause(name: &str) -> PathBuf {
    let dir = temp_store(name);
    let stage = |file: &str, body: &str, hours: u64| {
        stage_trace(&dir, file, body, Duration::from_secs(hours * HOUR));
    };
    let paused = EventKind::WorkflowPaused;
    stage("asked.ndjson", &run_of("gatey", paused, 1, None), 3);
    let leg = run_of("gatey", EventKind::WorkflowCompleted, 2, Some(1));
    stage("leg.ndjson", &leg, 2);
    stage("waiting.ndjson", &run_of("gatey", paused, 3, None), 1);
    dir
}

/// The state cell of the row naming `file`: the last word before the
/// newest marker.
fn state_of(text: &str, file: &str) -> String {
    let row = text
        .lines()
        .find(|line| line.contains(file))
        .expect("a row names the file");
    row.split_whitespace()
        .rfind(|word| *word != "★")
        .unwrap_or_default()
        .to_owned()
}

/// `trace ls` says `answered` for the pause a later run continued and
/// `paused` for the one that still waits; the totals count the waiting one
/// only.
#[test]
fn ls_says_answered_and_counts_only_the_pauses_that_wait() {
    let dir = store_with_an_answered_pause("ls-answered");
    let out = ls_in(&dir, plain());
    assert_eq!(out.code, exit::OK);
    let text = &out.text;
    assert_eq!(state_of(text, "asked.ndjson"), "answered", "{text}");
    assert_eq!(state_of(text, "waiting.ndjson"), "paused", "{text}");
    assert_eq!(state_of(text, "leg.ndjson"), "succeeded", "{text}");
    let totals = text.lines().last().expect("the totals line");
    let bytes: u64 = ["asked.ndjson", "leg.ndjson", "waiting.ndjson"]
        .iter()
        .map(|file| std::fs::metadata(dir.join(file)).expect("staged").len())
        .sum();
    assert_eq!(
        totals,
        format!(
            "  3 trace(s) · {} · 1 paused · {}",
            crate::trace::retention::fmt_bytes(bytes),
            dir.display()
        )
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// With every pause answered, the totals line names no pause at all.
#[test]
fn ls_totals_name_no_pause_once_every_pause_is_answered() {
    let dir = store_with_an_answered_pause("ls-all-answered");
    std::fs::remove_file(dir.join("waiting.ndjson")).expect("the waiting pause goes");
    let text = ls_in(&dir, plain()).text;
    let totals = text.lines().last().expect("the totals line");
    assert!(
        totals.starts_with("  2 trace(s) · ") && !totals.contains("paused"),
        "{totals}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// `trace ls --json` keeps `state: "paused"` for both pauses and says which
/// one still waits: `awaits_answer` is true for it alone.
#[test]
fn ls_json_keeps_paused_and_adds_awaits_answer() {
    let dir = store_with_an_answered_pause("ls-json-answered");
    let doc: serde_json::Value = serde_json::from_str(&ls_json_in(&dir).text).expect("json");
    let rows = doc["traces"].as_array().expect("the rows");
    let facts: Vec<(&str, &str, Option<bool>)> = rows
        .iter()
        .map(|row| {
            (
                row["name"].as_str().unwrap_or_default(),
                row["state"].as_str().unwrap_or_default(),
                row["awaits_answer"].as_bool(),
            )
        })
        .collect();
    assert_eq!(
        facts,
        [
            ("waiting.ndjson", "paused", Some(true)),
            ("leg.ndjson", "succeeded", Some(false)),
            ("asked.ndjson", "paused", Some(false)),
        ],
        "{doc}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// `trace rm` removes an answered pause without `--force`, by name and by
/// path; the pause that still waits refuses, as before.
#[test]
fn rm_removes_an_answered_pause_without_force() {
    let dir = store_with_an_answered_pause("rm-answered");
    let rm = |handle: &str| rm_in(&dir, &RmTarget::One(handle.to_owned()), false, plain());
    let waiting = rm("waiting.ndjson");
    assert_eq!(waiting.code, exit::ENV, "{}", waiting.text);
    assert_eq!(
        waiting.text,
        "waiting.ndjson: this trace carries an unanswered prompt for task `gate` — --force removes it anyway"
    );
    let asked = rm("asked.ndjson");
    assert_eq!(asked.code, exit::OK, "{}", asked.text);
    assert!(
        !dir.join("asked.ndjson").exists(),
        "the answered pause goes"
    );
    assert!(dir.join("waiting.ndjson").exists(), "the waiting one stays");
    let _ = std::fs::remove_dir_all(dir);

    // By path, from another store: the trace's own folder says who continued it.
    let dir = store_with_an_answered_pause("rm-answered-path");
    let path = dir.join("asked.ndjson");
    let elsewhere = Path::new("/somewhere/else");
    let target = RmTarget::One(path.to_string_lossy().into_owned());
    let asked = rm_in(elsewhere, &target, false, plain());
    assert_eq!(asked.code, exit::OK, "{}", asked.text);
    assert!(!path.exists());
    let _ = std::fs::remove_dir_all(dir);
}

/// `trace rm --all` takes the answered pause with the finished runs and
/// keeps, out loud, only the pause that still waits.
#[test]
fn rm_all_takes_the_answered_pause_and_keeps_the_waiting_one() {
    let dir = store_with_an_answered_pause("rm-all-answered");
    let out = rm_in(&dir, &RmTarget::All, false, plain());
    assert_eq!(out.code, exit::OK);
    let lines: Vec<&str> = out.text.lines().collect();
    assert_eq!(lines.len(), 2, "{}", out.text);
    assert!(
        lines[0].starts_with("removed 2 trace(s) · "),
        "{}",
        lines[0]
    );
    assert_eq!(
        lines[1],
        "waiting.ndjson: this trace carries an unanswered prompt for task `gate` — --force removes it anyway"
    );
    let mut left: Vec<String> = std::fs::read_dir(&dir)
        .expect("store")
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    left.sort();
    assert_eq!(left, ["waiting.ndjson"]);
    let _ = std::fs::remove_dir_all(dir);
}

/// Once its continuation is removed by hand, a pause waits again: the
/// links are what the store holds now.
#[test]
fn a_pause_waits_again_once_its_continuation_is_removed() {
    let dir = store_with_an_answered_pause("rm-leg-first");
    let rm = |handle: &str| rm_in(&dir, &RmTarget::One(handle.to_owned()), false, plain());
    assert_eq!(rm("leg.ndjson").code, exit::OK);
    assert_eq!(
        state_of(&ls_in(&dir, plain()).text, "asked.ndjson"),
        "paused"
    );
    assert_eq!(rm("asked.ndjson").code, exit::ENV);
    assert!(dir.join("asked.ndjson").exists());
    let _ = std::fs::remove_dir_all(dir);
}

/// A pause whose only continuation failed before the gate was answered by
/// nobody: `trace ls` still says `paused` and counts it, `trace ls --json`
/// says it awaits its answer, and `trace rm` refuses it without `--force`.
/// The same continuation failing after the gate answers it.
#[test]
fn a_pause_waits_again_when_its_continuation_failed_before_the_gate() {
    let staged = |name: &str, gate: Option<EventKind>| {
        let dir = temp_store(name);
        let stage = |file: &str, body: &str, hours: u64| {
            stage_trace(&dir, file, body, Duration::from_secs(hours * HOUR));
        };
        let paused = run_of("gatey", EventKind::WorkflowPaused, 1, None);
        stage("asked.ndjson", &paused, 3);
        let cut = leg_of("gatey", (gate, EventKind::WorkflowFailed), 2, Some(1));
        stage("cut.ndjson", &cut, 2);
        dir
    };
    let awaits = |dir: &Path| {
        let doc: serde_json::Value = serde_json::from_str(&ls_json_in(dir).text).expect("json");
        let rows = doc["traces"].as_array().expect("the rows").clone();
        let asked = rows.iter().find(|row| row["name"] == "asked.ndjson");
        asked.and_then(|row| row["awaits_answer"].as_bool())
    };

    let dir = staged("cut-before-the-gate", None);
    let text = ls_in(&dir, plain()).text;
    assert_eq!(state_of(&text, "asked.ndjson"), "paused", "{text}");
    assert!(text.contains(" · 1 paused · "), "{text}");
    assert_eq!(awaits(&dir), Some(true));
    let rm = rm_in(
        &dir,
        &RmTarget::One("asked.ndjson".to_owned()),
        false,
        plain(),
    );
    assert_eq!(
        (rm.code, rm.text.as_str()),
        (
            exit::ENV,
            "asked.ndjson: this trace carries an unanswered prompt for task `gate` — --force removes it anyway"
        )
    );
    assert!(dir.join("asked.ndjson").exists());
    let _ = std::fs::remove_dir_all(dir);

    let dir = staged("cut-after-the-gate", Some(EventKind::TaskFailed));
    let text = ls_in(&dir, plain()).text;
    assert_eq!(state_of(&text, "asked.ndjson"), "answered", "{text}");
    assert_eq!(awaits(&dir), Some(false));
    let _ = std::fs::remove_dir_all(dir);
}

/// A store whose pause (`asked.ndjson`) was passed on: resumed once into a
/// run that failed before the gate (`cut.ndjson`), then that run resumed
/// into one that settled the gate and ended (`leg.ndjson`).
fn store_with_a_pause_passed_on(name: &str) -> PathBuf {
    let dir = temp_store(name);
    let stage = |file: &str, body: &str, hours: u64| {
        stage_trace(&dir, file, body, Duration::from_secs(hours * HOUR));
    };
    stage(
        "asked.ndjson",
        &run_of("gatey", EventKind::WorkflowPaused, 1, None),
        4,
    );
    let cut = leg_of("gatey", (None, EventKind::WorkflowFailed), 2, Some(1));
    stage("cut.ndjson", &cut, 3);
    let leg = run_of("gatey", EventKind::WorkflowCompleted, 3, Some(2));
    stage("leg.ndjson", &leg, 2);
    dir
}

/// A pause passed on through a run that failed before the gate is answered
/// by the run resumed from that one: `trace ls` says `answered`, and
/// `trace rm` removes it without `--force`.
#[test]
fn a_pause_passed_on_through_a_failed_run_reads_answered() {
    let dir = store_with_a_pause_passed_on("passed-on");
    let text = ls_in(&dir, plain()).text;
    assert_eq!(state_of(&text, "asked.ndjson"), "answered", "{text}");
    assert_eq!(state_of(&text, "cut.ndjson"), "failed", "{text}");
    assert!(!text.contains("paused"), "{text}");
    let rm = rm_in(
        &dir,
        &RmTarget::One("asked.ndjson".to_owned()),
        false,
        plain(),
    );
    assert_eq!(rm.code, exit::OK, "{}", rm.text);
    let _ = std::fs::remove_dir_all(dir);
}

/// The journals `trace rm --all` hands its remover, in order, through a
/// remover that removes only the first `take` of them.
fn rm_all_order(dir: &Path, take: usize) -> Vec<String> {
    let mut order = Vec::new();
    let out = rm_bulk_by(dir, (None, false), plain(), &mut |path| {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("?");
        order.push(name.to_owned());
        order.len() <= take && std::fs::remove_file(path).is_ok()
    });
    assert_eq!(out.code, exit::OK, "{}", out.text);
    order
}

/// `trace rm --all` removes a pause before the runs that answered it, and
/// a leg that passed a pause on before the run after it, so a removal that
/// stops after its first journal never leaves a pause reading as waiting.
#[test]
fn rm_all_removes_a_pause_before_the_runs_that_answered_it() {
    let dir = store_with_an_answered_pause("rm-all-order");
    std::fs::remove_file(dir.join("waiting.ndjson")).expect("the waiting pause goes");
    assert_eq!(
        rm_all_order(&dir, usize::MAX),
        ["asked.ndjson", "leg.ndjson"]
    );
    let _ = std::fs::remove_dir_all(dir);

    let dir = store_with_a_pause_passed_on("rm-all-order-passed-on");
    assert_eq!(
        rm_all_order(&dir, usize::MAX),
        ["asked.ndjson", "cut.ndjson", "leg.ndjson"]
    );
    let _ = std::fs::remove_dir_all(dir);

    for store in [store_with_an_answered_pause, store_with_a_pause_passed_on] {
        let dir = store("rm-all-stops");
        let _ = rm_all_order(&dir, 1);
        let doc: serde_json::Value = serde_json::from_str(&ls_json_in(&dir).text).expect("json");
        let waiting: Vec<&str> = (doc["traces"].as_array().expect("the rows").iter())
            .filter(|row| row["awaits_answer"] == true)
            .filter_map(|row| row["name"].as_str())
            .collect();
        assert!(
            waiting.iter().all(|name| *name == "waiting.ndjson"),
            "{waiting:?}"
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// `trace rm <leg>` of a run that passed a pause on to the run that
/// answered it refuses without `--force`, naming the pause it links: without
/// that run the pause waits again, and answering it again would run the
/// gated tasks twice. `--force` removes it, and the pause waits again.
#[test]
fn rm_one_refuses_a_run_that_carries_an_answered_pause() {
    let dir = store_with_a_pause_passed_on("rm-one-carries");
    let one = |force: bool| {
        rm_in(
            &dir,
            &RmTarget::One("cut.ndjson".to_owned()),
            force,
            plain(),
        )
    };
    let refused = one(false);
    assert_eq!(
        (refused.code, refused.text.as_str()),
        (
            exit::ENV,
            "cut.ndjson: this trace links the pause asked.ndjson to the run that answered its \
             prompt for task `gate`; without it that pause waits again — --force removes it anyway"
        )
    );
    assert!(dir.join("cut.ndjson").exists());
    let forced = one(true);
    assert_eq!(forced.code, exit::OK, "{}", forced.text);
    assert!(!dir.join("cut.ndjson").exists());
    let doc: serde_json::Value = serde_json::from_str(&ls_json_in(&dir).text).expect("json");
    let asked = (doc["traces"].as_array().expect("the rows").iter())
        .find(|row| row["name"] == "asked.ndjson")
        .map(|row| row["awaits_answer"].clone());
    assert_eq!(
        asked,
        Some(serde_json::Value::Bool(true)),
        "the pause waits again"
    );
    let _ = std::fs::remove_dir_all(dir);
}
