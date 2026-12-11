// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `def_hash_core`: the definition hash of a task whose `on_error` holds
//! `recover:`, with the value of `recover:` alone left out. Editing that
//! value keeps it; any other edit of the definition changes it, and a task
//! with no `recover:` has none. `def_hash` keeps its own recipe, and only a
//! recovered task's `task_completed` carries the core.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use super::*;
use crate::record::{TaskErrorRecord, TaskRecord, TaskStatus, TerminalCause};
use crate::{DeterministicStamper, VecSink};

fn parse(yaml: &str) -> RawWorkflow {
    nika_schema::parse(
        yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses")
}

fn context(wf: &RawWorkflow) -> ResumeContext {
    ResumeContext::of(
        wf,
        &BTreeMap::new(),
        None,
        &BTreeMap::new(),
        &BTreeMap::new(),
        None,
        &BTreeMap::new(),
    )
}

/// The workflow of a task `risky` whose `on_error:` reads `on_error`, after
/// a task `src` it may read.
fn workflow(on_error: &str) -> String {
    format!(
        "nika: t\npermits: {{ exec: true }}\ntasks:\n  src:\n    exec: {{ command: [\"echo\", \"v\"] }}\n  risky:\n    exec: {{ command: [\"boom\"] }}\n{on_error}"
    )
}

/// The `on_error:` line of `risky`, recovering with `recover` from `codes`.
fn recovering(recover: &str, codes: &str) -> String {
    format!("    on_error: {{ recover: {recover}, on_codes: [{codes}] }}\n")
}

/// The stamp of `risky` in `yaml`, with no record settled before it.
fn stamp_of(yaml: &str) -> ResumeStamp {
    let wf = parse(yaml);
    let task = &wf.tasks[1].value;
    assert_eq!(task.id.value, "risky");
    stamp(
        task,
        &BTreeMap::new(),
        &BTreeMap::new(),
        &BTreeMap::new(),
        &context(&wf),
    )
    .expect("eligible")
}

const READ: &str = "\"${{ tasks.src.output }}\"";

#[test]
fn editing_only_recover_keeps_the_core() {
    let read = stamp_of(&workflow(&recovering(READ, "NIKA-EXEC-001")));
    let constant = stamp_of(&workflow(&recovering("\"fallback\"", "NIKA-EXEC-001")));
    let core = read
        .def_hash_core()
        .expect("a recovering task has a core")
        .to_owned();
    assert_eq!(core.len(), 64, "blake3 hex");
    assert_eq!(constant.def_hash_core(), Some(core.as_str()));
    assert_ne!(
        read.def_hash, constant.def_hash,
        "`def_hash` still covers the value of `recover:`"
    );
    assert_ne!(core, read.def_hash, "the core is its own digest");
}

#[test]
fn editing_on_codes_changes_the_core() {
    let one = stamp_of(&workflow(&recovering(READ, "NIKA-EXEC-001")));
    let other = stamp_of(&workflow(&recovering(READ, "NIKA-EXEC-002")));
    let both = stamp_of(&workflow(&recovering(READ, "NIKA-EXEC-001, NIKA-EXEC-002")));
    let core = one.def_hash_core().expect("a core");
    assert_ne!(other.def_hash_core().expect("a core"), core);
    assert_ne!(both.def_hash_core().expect("a core"), core);
}

#[test]
fn removing_on_error_or_recover_leaves_no_core() {
    let recovered = stamp_of(&workflow(&recovering(READ, "NIKA-EXEC-001")));
    let bare = stamp_of(&workflow(""));
    let skipping = stamp_of(&workflow("    on_error: { skip: true }\n"));
    assert!(recovered.def_hash_core().is_some());
    assert_eq!(bare.def_hash_core(), None, "no `on_error`: no core");
    assert_eq!(skipping.def_hash_core(), None, "a skip has no `recover:`");
    assert_ne!(bare.def_hash, recovered.def_hash);
}

#[test]
fn the_core_covers_the_rest_of_the_definition() {
    let yaml = workflow(&recovering(READ, "NIKA-EXEC-001"));
    let edited = yaml.replace("[\"boom\"]", "[\"boom\", \"louder\"]");
    assert_ne!(yaml, edited);
    assert_ne!(
        stamp_of(&yaml).def_hash_core(),
        stamp_of(&edited).def_hash_core(),
        "an edited action changes the core"
    );
}

/// `def_hash` is the recipe it always was: the definition as written, the
/// value of `recover:` inside it, hashed with the task and its verb.
#[test]
fn def_hash_keeps_its_recipe() {
    let yaml = workflow(&recovering(READ, "NIKA-EXEC-001"));
    let wf = parse(&yaml);
    let task = &wf.tasks[1].value;
    let stamped = stamp_of(&yaml);
    let definition = definition_value(task).expect("a definition");
    assert_eq!(
        definition["on_error"]["action"]["recover"],
        json!("${{ tasks.src.output }}"),
        "the definition keeps the value of `recover:`"
    );
    let recipe = ResumeKey::new(
        "risky".to_owned(),
        "exec".to_owned(),
        definition,
        Value::Null,
    )
    .definition_hash();
    assert_eq!(Some(stamped.def_hash.clone()), recipe);
    assert_eq!(
        definition_digest(task, &context(&wf)),
        Some(stamped.def_hash),
        "the approval ticket and the plan's settled set read the same hash"
    );
}

/// The one terminal frame `record` emits under `stamp`.
fn completed(record: &TaskRecord, stamp: &ResumeStamp) -> nika_event::Event {
    let mut sink = VecSink::new();
    crate::emit_task::emit_completed(
        "risky",
        "exec · boom",
        0,
        None,
        None,
        None,
        (None, None),
        None,
        None,
        Some(stamp),
        (None, None),
        None,
        record,
        &mut DeterministicStamper::new(),
        &mut sink,
    );
    let mut events = sink.into_events();
    assert_eq!(events.len(), 1, "one terminal frame");
    events.remove(0)
}

#[test]
fn only_a_recovered_completion_carries_the_core() {
    let stamp = stamp_of(&workflow(&recovering(READ, "NIKA-EXEC-001")));
    let core = stamp.def_hash_core().expect("a core").to_owned();

    let original = TaskErrorRecord::new("NIKA-EXEC-001", "boom", false);
    let mut recovered = TaskRecord::unran(TaskStatus::Success, TerminalCause::Recovered);
    recovered.attempts = Some(1);
    recovered.output = json!("v");
    recovered.error = Some(original.clone());
    recovered.recovered_from = Some(original);
    let frame = completed(&recovered, &stamp);
    assert_eq!(frame.str_field(fields::DEF_HASH_CORE), Some(core.as_str()));
    assert_eq!(
        frame.str_field(fields::DEF_HASH),
        Some(stamp.def_hash.as_str())
    );

    let mut normal = TaskRecord::unran(TaskStatus::Success, TerminalCause::Normal);
    normal.attempts = Some(1);
    normal.output = json!("v");
    let frame = completed(&normal, &stamp);
    assert_eq!(
        frame.str_field(fields::DEF_HASH_CORE),
        None,
        "a task that ran without a recovery journals no core"
    );

    let mut served = Vec::new();
    crate::emit_task::push_resume_fields(&mut served, &stamp, "\"v\"", false);
    assert!(
        served.iter().all(|(key, _)| *key != fields::DEF_HASH_CORE),
        "a cache hit journals no core"
    );
}
