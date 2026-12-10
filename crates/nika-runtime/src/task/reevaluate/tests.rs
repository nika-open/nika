// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The rules a recovered task is judged by on resume: unchanged means the
//! core definition hash (or the whole one, where the journal has no core)
//! and the input hash both equal the journal's; the journaled value is
//! served only over an equal identity and a value the journal holds; and a
//! recovered value that carries a secret keeps the hashes and the mark,
//! never the value or its identity.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use serde_json::json;

use super::*;
use crate::resume::fields;
use crate::task::{RanTask, RunResult};

fn boom() -> TaskErrorRecord {
    TaskErrorRecord::new("NIKA-EXEC-001", "boom", false)
}

fn stamp(core: Option<&str>) -> ResumeStamp {
    ResumeStamp {
        def_hash: "d".repeat(64),
        input_hash: "i".repeat(64),
        approval: None,
        def_hash_core: core.map(str::to_owned),
        recover_identity: None,
        output_kept: true,
    }
}

fn prior(output: Value, mark: PriorRecovery) -> PriorSuccess {
    PriorSuccess::new("d".repeat(64), "i".repeat(64), output).with_recovery(Some(mark))
}

fn mark(identity: Option<&str>) -> PriorRecovery {
    PriorRecovery::new(boom(), 2).with_recover_identity(identity.map(str::to_owned))
}

#[test]
fn unchanged_compares_the_core_or_else_the_whole_definition() {
    let core = "c".repeat(64);
    let marked = mark(None).with_def_hash_core(Some(core.clone()));
    let journaled = prior(json!("v"), marked.clone());
    assert!(crate::resume::recovery_unchanged(
        &stamp(Some(core.as_str())),
        &journaled,
        &marked
    ));

    // `recover:` edited: the whole definition hash moved, the core did not.
    let mut edited = stamp(Some(core.as_str()));
    edited.def_hash = "e".repeat(64);
    assert!(crate::resume::recovery_unchanged(
        &edited, &journaled, &marked
    ));

    let other_core = stamp(Some("x".repeat(64).as_str()));
    assert!(!crate::resume::recovery_unchanged(
        &other_core,
        &journaled,
        &marked
    ));
    let no_core = stamp(None);
    assert!(
        !crate::resume::recovery_unchanged(&no_core, &journaled, &marked),
        "a task whose `recover:` is gone is changed"
    );
    let mut input = stamp(Some(core.as_str()));
    input.input_hash = "j".repeat(64);
    assert!(!crate::resume::recovery_unchanged(
        &input, &journaled, &marked
    ));

    // A journal with no core is judged by the whole definition hash.
    let old = mark(None);
    let journaled = prior(json!("v"), old.clone());
    assert!(crate::resume::recovery_unchanged(
        &stamp(Some(core.as_str())),
        &journaled,
        &old
    ));
    assert!(!crate::resume::recovery_unchanged(
        &edited, &journaled, &old
    ));
}

#[test]
fn the_journaled_value_is_served_only_over_an_equal_identity_it_holds() {
    let id = |c: char| Some(c.to_string().repeat(64));
    let journaled = prior(json!("journaled"), mark(id('a').as_deref()));
    let mark_of = |p: &PriorSuccess| p.recovery.clone().expect("a mark");

    let same = settled_value(
        json!("evaluated"),
        id('a'),
        &journaled,
        &mark_of(&journaled),
    );
    assert_eq!(same.settled, Ok(json!("journaled")));
    assert_eq!(same.identity, id('a'));
    assert_eq!((same.recovered_from, same.attempts), (boom(), 2));

    let other = settled_value(
        json!("evaluated"),
        id('b'),
        &journaled,
        &mark_of(&journaled),
    );
    assert_eq!(other.settled, Ok(json!("evaluated")));
    assert_eq!(other.identity, id('b'));

    let none = settled_value(json!("evaluated"), None, &journaled, &mark_of(&journaled));
    assert_eq!(
        none.settled,
        Ok(json!("evaluated")),
        "no identity is never equal"
    );

    let withheld = prior(
        json!("journaled"),
        mark(id('a').as_deref()).with_output_held(false),
    );
    let held_not = settled_value(json!("evaluated"), id('a'), &withheld, &mark_of(&withheld));
    assert_eq!(
        held_not.settled,
        Ok(json!("evaluated")),
        "a value the journal does not hold is never served"
    );
}

fn context(secret: &str) -> crate::resume::ResumeContext {
    let wf = nika_schema::parse(
        "nika: t\npermits: { exec: true }\ntasks:\n  risky:\n    exec: { command: [\"boom\"] }\n",
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let resolved = BTreeMap::from([("tok".to_owned(), json!(secret))]);
    let none = BTreeMap::new();
    crate::resume::ResumeContext::of(&wf, &resolved, None, &none, &none, None, &none)
}

/// A task that ran and settled `value`, recovered from `boom` when
/// `recovered`, as a fan-out when `fan`.
fn ran(value: Value, recovered: bool, fan: bool) -> SettleAs {
    SettleAs::Ran(Box::new(RanTask {
        note: "exec · boom".to_owned(),
        retries: Vec::new(),
        agent_events: Vec::new(),
        decisions: Vec::new(),
        cleanup_declassified: Vec::new(),
        evidence: None,
        duration_ms: 0,
        items: fan.then(|| FanItems::new("[]".to_owned(), 1)),
        usage: None,
        result: RunResult::Success {
            value,
            tokens: None,
            recovered_from: recovered.then(boom),
            recover_identity: None,
            warning: None,
            child: None,
            cost_usd: None,
            cost_unpriced: None,
            model: None,
            access: None,
        },
    }))
}

#[test]
fn a_recovered_value_that_carries_a_secret_keeps_the_hashes_and_the_mark() {
    let ctx = context("s3cr3t-value");
    let leaking = json!("token s3cr3t-value");
    let stamped = Some(stamp(Some("c".repeat(64).as_str())));

    let kept = super::super::filter_leaky_resume(
        stamped.clone(),
        &ran(leaking.clone(), true, false),
        &ctx,
    )
    .expect("the hashes stay");
    assert!(!kept.output_kept);
    assert_eq!(kept.recover_identity, None);
    let again = SettleAs::Reevaluated(Box::new(Reevaluated {
        settled: Ok(leaking.clone()),
        identity: Some("a".repeat(64)),
        recovered_from: boom(),
        attempts: 1,
        items: None,
        awaits: None,
    }));
    let kept_again = super::super::filter_leaky_resume(stamped.clone(), &again, &ctx);
    assert!(kept_again.is_some_and(|stamp| !stamp.output_kept));

    // A fan-out whose every row a recovery gave keeps it too.
    let every_row = ran(json!(["s3cr3t-value"]), true, true);
    let kept_rows = super::super::filter_leaky_resume(stamped.clone(), &every_row, &ctx);
    assert!(kept_rows.is_some_and(|stamp| !stamp.output_kept));

    for settle in [ran(leaking.clone(), false, false), ran(leaking, true, true)] {
        assert_eq!(
            super::super::filter_leaky_resume(stamped.clone(), &settle, &ctx),
            None,
            "a value an action gave never keeps a stamp over a secret"
        );
    }
    let clean =
        super::super::filter_leaky_resume(stamped.clone(), &ran(json!("v"), true, false), &ctx);
    assert_eq!(clean, stamped);

    // The frame keeps the hashes and the core, never the value or the identity.
    let mut fields_of = Vec::new();
    let identified = kept.with_recover_identity(Some("a".repeat(64)));
    assert_eq!(identified.recover_identity, None);
    crate::emit_task::push_resume_fields(&mut fields_of, &identified, "\"v\"", true);
    let keys: Vec<&str> = fields_of.iter().map(|(key, _)| *key).collect();
    assert_eq!(
        keys,
        [fields::DEF_HASH, fields::INPUT_HASH, fields::DEF_HASH_CORE]
    );
}

/// A frame that evaluates a fan-out's recoveries again carries the recorded
/// rows without the evidence of the leg that ran them; `child` stays.
#[test]
fn the_recorded_rows_lose_their_leg_evidence_and_keep_their_child() {
    let recorded = json!([
        {"index": 0, "item": "a", "status": "ok", "duration_ms": 12, "model_reported": "m", "model_reported_source": "provider"},
        {"index": 1, "item": "b", "status": "recovered", "code": "NIKA-EXEC-001", "message": "boom", "child": "t.ndjson", "duration_ms": 3},
    ])
    .to_string();
    let kept = rows::without_leg_evidence(&recorded).expect("rows");
    let kept: Value = serde_json::from_str(&kept).expect("JSON");
    assert_eq!(
        kept,
        json!([
            {"index": 0, "item": "a", "status": "ok"},
            {"index": 1, "item": "b", "status": "recovered", "code": "NIKA-EXEC-001", "message": "boom", "child": "t.ndjson"},
        ])
    );
    assert_eq!(rows::without_leg_evidence("{}"), None, "not a table");
    assert_eq!(rows::without_leg_evidence("[1]"), None, "not rows");
}
