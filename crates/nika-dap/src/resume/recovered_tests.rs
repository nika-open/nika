// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The recovered mark the fold reads: a `success`/`recovered` record gives
//! the error it repaired, its attempts, its two digests and, for a fan-out,
//! its recovered rows, inline or paged. A record an earlier engine wrote
//! without `outcome` is marked from the `task_recovered` frame just before
//! it, with the code alone. A recovered record stays in the plan whatever
//! its value holds, and its mark says whether the record holds that value.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use nika_runtime::TaskErrorRecord;
use nika_runtime::resume::PriorRecovery;
use nika_types::id::EventId;
use nika_types::resource::KeyValue;
use nika_types::timestamp::Timestamp;
use serde_json::{Value, json};
use uuid::Uuid;

use super::*;

fn text(key: &str, value: &str) -> KeyValue {
    KeyValue::new(key, FieldValue::String(value.to_owned()))
}

fn int(key: &str, value: i64) -> KeyValue {
    KeyValue::new(key, FieldValue::Int(value))
}

/// A frame of `kind` that names no task.
fn bare(kind: EventKind) -> Event {
    Event::new(EventId::new(Uuid::nil()), Timestamp::from_unix_ms(0), kind)
}

/// A frame of `kind` for `task`, with `extra` after its `task` field.
fn frame(kind: EventKind, task: &str, extra: Vec<KeyValue>) -> Event {
    let named = bare(kind).with_field(text("task", task));
    extra.into_iter().fold(named, Event::with_field)
}

/// A `task_completed` of `task` with its resume identity and `output`, its
/// `outcome` when there is one, and `extra`.
fn settled(task: &str, output: &Value, outcome: Option<&Value>, extra: Vec<KeyValue>) -> Event {
    let mut kept = vec![
        text(fields::DEF_HASH, &"d".repeat(64)),
        text(fields::INPUT_HASH, &"i".repeat(64)),
        text(fields::OUTPUT, &output.to_string()),
    ];
    if let Some(outcome) = outcome {
        kept.push(text("outcome", &outcome.to_string()));
    }
    kept.extend(extra);
    frame(EventKind::TaskCompleted, task, kept)
}

fn boom() -> TaskErrorRecord {
    TaskErrorRecord::new("NIKA-EXEC-001", "boom", false)
}

/// The outcome of a success with `value` that `boom` was recovered from.
fn recovered(value: &Value, attempts: u32) -> Value {
    json!({
        "class": "success",
        "cause": "recovered",
        "payload": {"attempts": attempts, "recovered_from": boom().to_value(), "value": value},
    })
}

fn normal(value: &Value) -> Value {
    json!({"class": "success", "cause": "normal", "payload": {"attempts": 1, "value": value}})
}

/// The mark the fold reads on `event`, whose recorded value is `output`.
fn mark_over(event: &Event, output: &Value) -> PriorRecovery {
    let mut kept = HeldValues::default();
    super::recovered::mark(event, &[], &[], output, &mut kept)
        .expect("held")
        .expect("a mark")
}

/// One `items` row of a fan-out.
fn row(index: usize, status: &str) -> Value {
    json!({"index": index, "item": format!("i{index}"), "status": status})
}

#[test]
fn fold_marks_a_recovered_success_and_its_rows() {
    let (core, identity) = ("c".repeat(64), "e".repeat(64));
    let items = json!([row(0, "ok"), row(1, "recovered"), row(2, "recovered")]).to_string();
    let (value, fan) = (json!("v"), json!(["i0", null, null]));
    let digests = vec![
        text(fields::DEF_HASH_CORE, &core),
        text(fields::RECOVER_IDENTITY, &identity),
    ];
    let events = [
        settled("plain", &value, Some(&normal(&value)), Vec::new()),
        settled("risky", &value, Some(&recovered(&value, 2)), digests),
        settled(
            "fan",
            &fan,
            Some(&recovered(&fan, 1)),
            vec![text("items", &items)],
        ),
    ];
    let plan = fold_plan(&events).plan;
    assert_eq!(plan["plain"].recovery, None, "a plain success has no mark");
    let risky = plan["risky"].recovery.clone().expect("a mark");
    assert_eq!(
        risky,
        PriorRecovery::new(boom(), 2)
            .with_def_hash_core(Some(core))
            .with_recover_identity(Some(identity))
    );
    assert!(risky.output_held && risky.rows.is_empty() && risky.items.is_none());
    let fan = plan["fan"].recovery.clone().expect("a mark");
    assert_eq!(fan.rows, vec![1, 2], "the rows named recovered");
    assert_eq!(fan.items.as_deref(), Some(items.as_str()));
    assert_eq!(
        (fan.def_hash_core, fan.recover_identity),
        (None, None),
        "a record that carries no digest yields none"
    );
}

#[test]
fn fold_reads_the_rows_of_paged_items() {
    let first = json!([row(0, "recovered")]).to_string();
    let second = json!([row(1, "ok"), row(2, "recovered")]).to_string();
    let fan = json!([null, "i1", null]);
    let events = [
        frame(EventKind::TaskStarted, "fan", Vec::new()),
        frame(
            EventKind::TaskRecovered,
            "fan",
            vec![text("code", "NIKA-EXEC-001")],
        ),
        frame(
            EventKind::TaskItems,
            "fan",
            vec![int("page", 1), text("items", &second)],
        ),
        frame(
            EventKind::TaskItems,
            "fan",
            vec![int("page", 0), text("items", &first)],
        ),
        settled(
            "fan",
            &fan,
            Some(&recovered(&fan, 1)),
            vec![int("items_pages", 2)],
        ),
    ];
    let mark = fold_plan(&events).plan["fan"]
        .recovery
        .clone()
        .expect("a mark");
    assert_eq!(mark.rows, vec![0, 2]);
    let rows: Value = serde_json::from_str(mark.items.as_deref().expect("rows")).expect("JSON");
    assert_eq!(
        rows,
        json!([row(0, "recovered"), row(1, "ok"), row(2, "recovered")]),
        "the pages in page order, whatever the order they were read in"
    );

    // A missing page leaves the rows unread; the task is still marked.
    let short = [
        events[0].clone(),
        events[1].clone(),
        events[3].clone(),
        events[4].clone(),
    ];
    let mark = fold_plan(&short).plan["fan"]
        .recovery
        .clone()
        .expect("a mark");
    assert_eq!((mark.rows, mark.items), (Vec::new(), None));

    // Pages an earlier leg journaled are forgotten at the next leg.
    let later = [
        events[2].clone(),
        events[3].clone(),
        bare(EventKind::WorkflowStarted),
        events[4].clone(),
    ];
    let mark = fold_plan(&later).plan["fan"]
        .recovery
        .clone()
        .expect("a mark");
    assert_eq!(mark.items, None);
}

#[test]
fn fold_marks_an_old_journal_without_outcome() {
    let value = json!("v");
    let old = |task: &str| settled(task, &value, None, Vec::new());
    let recovered_frame =
        |task: &str, code: &str| frame(EventKind::TaskRecovered, task, vec![text("code", code)]);
    let events = [
        bare(EventKind::WorkflowStarted),
        frame(EventKind::TaskStarted, "risky", Vec::new()),
        recovered_frame("risky", "NIKA-EXEC-001"),
        frame(EventKind::TaskStarted, "other", Vec::new()),
        old("risky"),
        frame(EventKind::TaskStarted, "plain", Vec::new()),
        recovered_frame("other", "NIKA-EXEC-002"),
        old("plain"),
    ];
    let plan = fold_plan(&events).plan;
    assert_eq!(
        plan["risky"].recovery,
        Some(PriorRecovery::new(
            TaskErrorRecord::new("NIKA-EXEC-001", "", false),
            1
        )),
        "the code alone, past another task's frame"
    );
    assert_eq!(
        plan["plain"].recovery, None,
        "another task's recovery marks nothing"
    );

    // A recovery of an earlier leg, or of an earlier occurrence, marks nothing.
    let later = [
        recovered_frame("risky", "NIKA-EXEC-001"),
        bare(EventKind::WorkflowStarted),
        old("risky"),
        recovered_frame("again", "NIKA-EXEC-001"),
        frame(EventKind::TaskStarted, "again", Vec::new()),
        old("again"),
    ];
    let plan = fold_plan(&later).plan;
    assert_eq!(plan["risky"].recovery, None);
    assert_eq!(plan["again"].recovery, None);
}

#[test]
fn a_withheld_recovered_value_stays_a_mark_that_holds_no_value() {
    let withheld = json!({
        "bytes_base64": null,
        "bytes_withheld": {"len": 4, "sha256": "0".repeat(64)},
        "len": 4,
    });
    let event = settled(
        "read",
        &withheld,
        Some(&recovered(&withheld, 1)),
        Vec::new(),
    );
    let fold = fold_plan(std::slice::from_ref(&event));
    let planned = fold.plan["read"].recovery.clone().expect("a mark");
    assert!(!planned.output_held, "its value is never served");
    assert_eq!(fold.withheld, 0, "its task does not run again");

    // A success that is not recovered still leaves the plan.
    let plain = settled("plain", &withheld, Some(&normal(&withheld)), Vec::new());
    let fold = fold_plan(std::slice::from_ref(&plain));
    assert!(fold.plan.is_empty());
    assert_eq!(fold.withheld, 1);

    let mark = mark_over(&event, &withheld);
    assert!(
        !mark.output_held,
        "the record keeps only a length and a digest"
    );
    let held = mark_over(&event, &json!("v"));
    assert!(held.output_held);
}

/// A recovered record whose value carried a secret journals its hashes and
/// its mark without `output`: it is planned as a mark that holds no value.
/// A success that is not recovered and journals no `output` is unreadable.
#[test]
fn a_recovered_record_without_output_is_a_mark_that_holds_no_value() {
    let value = json!("v");
    let without_output = |task: &str, outcome: &Value| {
        frame(
            EventKind::TaskCompleted,
            task,
            vec![
                text(fields::DEF_HASH, &"d".repeat(64)),
                text(fields::INPUT_HASH, &"i".repeat(64)),
                text(fields::DEF_HASH_CORE, &"c".repeat(64)),
                text("outcome", &outcome.to_string()),
            ],
        )
    };
    let events = [
        without_output("risky", &recovered(&value, 2)),
        without_output("plain", &normal(&value)),
    ];
    let fold = fold_plan(&events);
    let prior = &fold.plan["risky"];
    assert_eq!(*prior.output, Value::Null);
    let mark = prior.recovery.clone().expect("a mark");
    assert!(!mark.output_held);
    assert_eq!(mark.recovered_from, boom());
    assert_eq!(mark.attempts, 2);
    assert_eq!(mark.def_hash_core, Some("c".repeat(64)));
    assert!(!fold.plan.contains_key("plain"));
    assert_eq!((fold.unreadable, fold.withheld), (1, 0));
}

/// A fan-out row a recovery did not give is an action output: where the
/// record withholds its bytes, the task leaves the plan and runs again. A
/// recovered row that withholds its bytes keeps the mark.
#[test]
fn a_fan_out_row_an_action_gave_must_be_held() {
    let withheld = json!({
        "bytes_base64": null,
        "bytes_withheld": {"len": 4, "sha256": "0".repeat(64)},
        "len": 4,
    });
    let items = json!([row(0, "ok"), row(1, "recovered")]).to_string();
    let fan = |task: &str, output: &Value| {
        settled(
            task,
            output,
            Some(&recovered(output, 1)),
            vec![text("items", &items)],
        )
    };
    let in_action_row = json!([withheld.clone(), "r1"]);
    let in_recovered_row = json!(["v0", withheld]);
    let events = [
        fan("ran", &in_action_row),
        fan("repaired", &in_recovered_row),
    ];
    let fold = fold_plan(&events);
    assert!(
        !fold.plan.contains_key("ran"),
        "an action's bytes are not held"
    );
    assert_eq!(fold.withheld, 1);
    let mark = fold.plan["repaired"].recovery.clone().expect("a mark");
    assert_eq!(mark.rows, vec![1]);
    assert!(!mark.output_held);

    // A record that journals no value holds the rows only when every row
    // was recovered.
    let without_output = |task: &str, items: &str| {
        frame(
            EventKind::TaskCompleted,
            task,
            vec![
                text(fields::DEF_HASH, &"d".repeat(64)),
                text(fields::INPUT_HASH, &"i".repeat(64)),
                text("outcome", &recovered(&Value::Null, 1).to_string()),
                text("items", items),
            ],
        )
    };
    let every = json!([row(0, "recovered"), row(1, "recovered")]).to_string();
    let fold = fold_plan(&[
        without_output("some", &items),
        without_output("all", &every),
    ]);
    assert!(!fold.plan.contains_key("some"));
    assert!(fold.plan.contains_key("all"));
}

/// A recovery a pause left waiting is planned from its `parked` row: a mark
/// that holds no value, with the row's error, attempts and hashes. The last
/// record of a task decides, and a row without both hashes plans nothing.
#[test]
fn a_parked_row_plans_a_mark_that_holds_no_value() {
    let rows = json!([
        {
            "task": "risky",
            "code": "NIKA-EXEC-001",
            "message": "boom",
            "transient": false,
            "attempts": 2,
            "def_hash": "d".repeat(64),
            "input_hash": "i".repeat(64),
            "def_hash_core": "c".repeat(64),
            "cost_usd": 0.02,
        },
        {"task": "keyless", "code": "NIKA-EXEC-001", "message": "boom", "transient": false},
    ])
    .to_string();
    let paused = bare(EventKind::WorkflowPaused).with_field(text(fields::PARKED, &rows));
    let fold = fold_plan(std::slice::from_ref(&paused));
    let prior = &fold.plan["risky"];
    assert_eq!((prior.def_hash.len(), prior.input_hash.len()), (64, 64));
    assert_eq!(*prior.output, Value::Null);
    let mark = prior.recovery.clone().expect("a mark");
    assert_eq!(mark.recovered_from, boom());
    assert_eq!(mark.attempts, 2);
    assert_eq!(mark.def_hash_core, Some("c".repeat(64)));
    assert_eq!(mark.recover_identity, None);
    assert!(!mark.output_held);
    assert!(!fold.plan.contains_key("keyless"), "no hashes: it runs");

    // A later completion of the task decides over its parked row.
    let value = json!("v");
    let later = settled("risky", &value, Some(&recovered(&value, 2)), Vec::new());
    let fold = fold_plan(&[paused, later]);
    let mark = fold.plan["risky"].recovery.clone().expect("a mark");
    assert!(mark.output_held, "the completion holds its value");
}

/// Each mark carries the key recipe its leg's boot frame declares, `1` where
/// it declares none, a parked row's as well.
#[test]
fn a_mark_carries_the_recipe_of_its_leg() {
    let value = json!("v");
    let declaring = |recipe: i64| {
        bare(EventKind::WorkflowStarted).with_field(int(fields::RESUME_KEY_VERSION, recipe))
    };
    let rows = json!([{
        "task": "parked",
        "code": "NIKA-EXEC-001",
        "message": "boom",
        "transient": false,
        "def_hash": "d".repeat(64),
        "input_hash": "i".repeat(64),
    }])
    .to_string();
    let events = [
        bare(EventKind::WorkflowStarted),
        settled("old", &value, Some(&recovered(&value, 1)), Vec::new()),
        declaring(2),
        settled("new", &value, Some(&recovered(&value, 1)), Vec::new()),
        bare(EventKind::WorkflowPaused).with_field(text(fields::PARKED, &rows)),
    ];
    let plan = fold_plan(&events).plan;
    let recipe = |task: &str| plan[task].recovery.as_ref().map(|mark| mark.recipe);
    assert_eq!(recipe("old"), Some(1), "a leg that declares none");
    assert_eq!(recipe("new"), Some(2));
    assert_eq!(recipe("parked"), Some(2));
}

/// The `task_failed` of a recovered task a resume settled `failure`: its
/// recorded error as `recovered_from`, the hashes of `def` and `input`, the
/// attempts its outcome counts and `extra`.
fn refused(task: &str, attempts: u32, extra: Vec<KeyValue>) -> Event {
    let outcome = json!({
        "class": "failure",
        "cause": "error",
        "payload": {"attempts": attempts, "error": {"code": "NIKA-VAR-021", "message": "waits"}},
    });
    let mut kept = vec![
        text(fields::RECOVERED_FROM, &boom().to_value().to_string()),
        text(fields::DEF_HASH, &"d".repeat(64)),
        text(fields::INPUT_HASH, &"i".repeat(64)),
        text(fields::DEF_HASH_CORE, &"c".repeat(64)),
        text("outcome", &outcome.to_string()),
    ];
    kept.extend(extra);
    frame(EventKind::TaskFailed, task, kept)
}

#[test]
fn fold_plans_a_refused_recovery_as_a_mark_with_no_value() {
    let fold = fold_plan(&[refused("risky", 2, Vec::new())]);
    let prior = &fold.plan["risky"];
    assert_eq!(*prior.output, Value::Null);
    assert_eq!((prior.def_hash.len(), prior.input_hash.len()), (64, 64));
    let mark = prior.recovery.as_ref().expect("a mark");
    assert!(mark.failed && !mark.output_held);
    assert_eq!(mark.recovered_from.code, "NIKA-EXEC-001");
    assert_eq!(mark.attempts, 2);
    assert_eq!(mark.def_hash_core.as_deref(), Some("c".repeat(64).as_str()));
    assert_eq!(mark.recover_identity, None);
}

#[test]
fn fold_plans_a_refused_fan_out_only_when_every_row_was_recovered() {
    let every = json!([row(0, "recovered"), row(1, "recovered")]).to_string();
    let fold = fold_plan(&[refused("fan", 1, vec![text("items", &every)])]);
    let mark = fold.plan["fan"].recovery.as_ref().expect("a mark");
    assert_eq!(mark.rows, vec![0, 1]);
    assert!(mark.items.is_some());

    // A row an action gave has no bytes in that frame: the task leaves the plan and runs.
    let some = json!([row(0, "recovered"), row(1, "ok")]).to_string();
    let earlier = settled(
        "fan",
        &json!(["a", "b"]),
        Some(&recovered(&json!([]), 1)),
        Vec::new(),
    );
    let fold = fold_plan(&[earlier, refused("fan", 1, vec![text("items", &some)])]);
    assert!(!fold.plan.contains_key("fan"));
}

#[test]
fn fold_plans_no_other_failure() {
    let plain = frame(
        EventKind::TaskFailed,
        "risky",
        vec![
            text(fields::DEF_HASH, &"d".repeat(64)),
            text(fields::INPUT_HASH, &"i".repeat(64)),
        ],
    );
    let no_hash = frame(
        EventKind::TaskFailed,
        "other",
        vec![text(fields::RECOVERED_FROM, &boom().to_value().to_string())],
    );
    let fold = fold_plan(&[plain, no_hash]);
    assert!(fold.plan.is_empty());
}
