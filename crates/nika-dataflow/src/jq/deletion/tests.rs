// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What the shared probes cannot say of `del` and `delpaths` (#2434): the names the checker
//! compiles against, the order of a large object, and the cost beside jaq's own `del`.

use std::time::{Duration, Instant};

use nika_cap::JqClock;
use nika_types::timestamp::Timestamp;
use serde_json::{Value, json};

use super::natives;
use crate::jq::eval_binding;

fn jq(program: &str, input: &Value) -> Result<Value, String> {
    let clock = JqClock::at(Timestamp::from_unix_ns(1_700_000_000_000_000_000));
    eval_binding("deletion", program, input, clock).map_err(|error| error.to_string())
}

/// The checker, which runs no program, knows each native here by its name and its arity.
#[test]
fn the_checker_is_told_every_engine_native() {
    let installed: Vec<(&str, usize)> = natives()
        .iter()
        .map(|(name, args, _)| (*name, args.len()))
        .collect();
    assert_eq!(installed, nika_cap::JQ_ENGINE_NATIVES);
}

/// A key of the wrong kind is refused with what was met, and never with the value it was read on.
#[test]
fn a_key_of_the_wrong_kind_is_refused_without_the_value() {
    let input = json!({"users": [{"name": "ann", "password": "s3cret"}]});
    for (program, says) in [
        (
            "del(.[0].password)",
            "cannot delete by a number from an object, whose keys are names: `arrays | .[0]` reads \
             the arrays alone",
        ),
        (
            "delpaths([[\"users\", \"password\"]])",
            "cannot delete by a text from an array, whose keys are whole numbers",
        ),
        (
            "delpaths([[\"users\", 0, \"name\", \"first\"]])",
            "cannot delete an entry of a text",
        ),
        (
            "delpaths([0])",
            "a path to delete is an array of keys, not a number",
        ),
    ] {
        let refused = jq(program, &input).expect_err(program);
        assert!(refused.contains(says), "{program}: {refused}");
        assert!(!refused.contains("s3cret"), "{program}: {refused}");
    }
}

/// The value a program keeps under another name is not the one it deletes from.
#[test]
fn a_value_held_elsewhere_is_not_changed() {
    let input = json!({"rows": [{"a": 1, "b": 2}, {"a": 3}], "n": 1});
    assert_eq!(
        jq(". as $kept | del(.rows[].a, .n) | [., $kept]", &input),
        Ok(json!([{"rows": [{"b": 2}, {}]}, input]))
    );
}

/// jaq gives `.[0]?` and `.[0]` the same path on an object, where jq gives none and fails: a
/// program right with the first stays right, so the second changes nothing. An entry that has a
/// number for its key, which jaq writes and jq cannot, goes.
#[test]
fn a_last_number_on_an_object_names_only_the_entry_it_has() {
    let input = json!({"a": {"b": 1}, "x": 2});
    for (program, left) in [
        ("del(.a[0]?)", json!({"a": {"b": 1}, "x": 2})),
        ("del(.a[0])", json!({"a": {"b": 1}, "x": 2})),
        ("del(.[0]?, .x)", json!({"a": {"b": 1}})),
        (".[1] = 3 | del(.[1])", json!({"a": {"b": 1}, "x": 2})),
    ] {
        assert_eq!(jq(program, &input), Ok(left), "{program}");
    }
}

/// A list was expected and an object is there: jq refuses the whole program, and so does jaq as
/// soon as something else in it stops it. Nothing the other paths name is deleted then. Under a
/// `(…)?`, jq keeps what the program did before the error, which is less than the paths found
/// say: those are refused too.
#[test]
fn a_number_on_an_object_is_refused_when_jaq_fails() {
    let object = json!({"a": [1, 2], "b": 1, "name": "n"});
    let table = json!({"items": {"a": {"id": 1, "x": 1}, "b": {"id": 2, "x": 2}}, "total": 2});
    let rows = json!([
        {"id": 1, "tags": ["a", "b"]}, {"id": 2, "tags": {"k": "v"}}, {"id": 3, "tags": null}, {"id": 4}
    ]);
    let users = json!({"meta": {"at": 1}, "rows": {"id": 1, "name": "x"}, "secret": "s"});
    let refused: [(&Value, &[&str]); 4] = [
        (
            &object,
            &[
                "first(.[]), .[-1]",
                ".[2], first(.[])",
                "limit(2; .[]), .[-1]",
                "limit(1; .[]), .[0]",
                r#"first(.[] | select(type == "number")), .[0]"#,
                "nth(0; .[]), .[0]",
                "(.[0], .b)?",
            ],
        ),
        (
            &table,
            &[
                "first(.items[]), .items[0]",
                "first(.items[] | select(.id == 2)), .items[0]",
                "(.items[0], .total)?",
            ],
        ),
        (
            &rows,
            &[
                ".[].tags[0]",
                ".[].tags[0], .[].id",
                ".[].id, .[].tags[0]",
                ".[].tags[0, 1]",
                ".[].tags[0], first(.[] | select(.id == 3))",
                "first(.[] | select(.id == 3)), .[].tags[0]",
                ".[] | (first(.tags[]?), .tags[0])",
                ".[].tags | first, last",
                "(.[].tags[0], .[].id)?",
            ],
        ),
        (&users, &["(.rows[0], .secret)?"]),
    ];
    for (input, programs) in refused {
        for paths in programs {
            let said = jq(&format!("del({paths})"), input).expect_err(paths);
            assert!(
                said.contains("cannot delete by a number from an object"),
                "{paths}: {said}"
            );
        }
    }
    // The same rows with the error passed over where it is met, and the lists alone.
    let left = json!([
        {"id": 1, "tags": ["b"]}, {"id": 2, "tags": {"k": "v"}}, {"id": 3, "tags": null}, {"id": 4}
    ]);
    for program in [
        "del(.[].tags[0]?)",
        "del(.[] | .tags | arrays | .[0])",
        "del(.[:4][].tags[0]?)",
    ] {
        assert_eq!(jq(program, &rows), Ok(left.clone()), "{program}");
    }
}

/// jaq fails on a slice of a null, which is null in jq. A null row beside `.tags?[1:]` deletes
/// nothing, as jaq's own `del` had it. The error stays when a condition read the slice, when jaq
/// deletes something else, and when jaq fails too.
#[test]
fn a_slice_of_null_is_passed_over_when_jaq_does() {
    let input = json!([{"tags": [1, 2, 3]}, null, {"tags": [4, 5]}, {"tags": [6]}]);
    let left = json!([{"tags": [1]}, null, {"tags": [4]}, {"tags": [6]}]);
    assert_eq!(jq("del(.[].tags?[1:])", &input), Ok(left.clone()));
    assert_eq!(jq("del(.[] | .tags? | .[1:])", &input), Ok(left));
    for program in [
        "del(.[] | select(.tags[1:] == null))",
        "del(.[0, 1], .[].tags?[1:])",
        "del(.[].tags[1:])",
    ] {
        let refused = jq(program, &input).expect_err(program);
        assert!(
            refused.contains("cannot use null as rangeable"),
            "{program}: {refused}"
        );
    }
    // No other error is passed over: jaq deletes the number, then has nothing left to refuse.
    let refused = jq("del(.[0], (.[] | .x))", &json!([1, {"x": 2}])).expect_err("as jq does");
    assert!(refused.contains("cannot index 1 with"), "{refused}");
}

/// The keys left keep their order at any size, whether one goes or many, and a table ten times
/// as large costs about ten times as much.
#[test]
fn the_keys_left_keep_their_order() {
    type Goes = fn(usize) -> bool;
    let made = r#"reduce range(.) as $i ({}; .["k\($i)"] = $i)"#;
    let deletions: [(&str, Goes); 4] = [
        ("del(.[] | select(. == 3))", |at| at == 3),
        ("del(.k3)", |at| at == 3),
        ("del(.k3, .k5)", |at| at == 3 || at == 5),
        ("del(.[] | select(. % 2 == 1))", |at| at % 2 == 1),
    ];
    for (deletion, goes) in deletions {
        let program = format!("{made} | {deletion} | [.[]]");
        for size in [2_000, 20_000] {
            let left: Vec<usize> = (0..size).filter(|at| !goes(*at)).collect();
            let answer = jq(&program, &json!(size));
            assert!(answer == Ok(json!(left)), "{deletion} of {size} keys");
        }
        holds_once(&format!("{deletion}, 2,000 then 20,000 keys"), || {
            let [small, large] = [2_000, 20_000].map(|size| cost(&program, &json!(size)));
            (small, large, small * 30 + Duration::from_millis(200))
        });
    }
}

/// A path as deep as a program can build is walked, or stopped by name when it spends the stack.
#[test]
fn a_deep_deletion_ends_with_an_answer() {
    let program = "reduce range(.) as $i (1; [.]) | delpaths([[range($depth) | 0]]) | length";
    for depth in [100, 20_000] {
        let answer = jq(
            &program.replace("$depth", &depth.to_string()),
            &json!(depth),
        );
        match answer {
            Ok(length) => assert_eq!(length, json!(1)),
            Err(said) => assert!(
                depth > 100 && said.contains("jq evaluation stopped"),
                "{depth} levels: {said}"
            ),
        }
    }
}

/// The shortest of three runs of `program`.
fn cost(program: &str, input: &Value) -> Duration {
    let run = || {
        let started = Instant::now();
        jq(program, input).expect("the program runs");
        started.elapsed()
    };
    run().min(run()).min(run())
}

/// Two durations and the most the second may be, measured again up to five times: a busy machine
/// can slow one side of a comparison alone, and a cost that grows too fast fails every time.
fn holds_once(what: &str, measure: impl Fn() -> (Duration, Duration, Duration)) {
    let mut seen = Vec::new();
    for _ in 0..5 {
        let (base, spent, most) = measure();
        if spent < most {
            return;
        }
        seen.push((base, spent));
    }
    panic!("{what}: {seen:?}");
}

/// `del` costs what jaq's own `f |= empty` costs, within a small factor: one key after the other
/// from a large object, through a slice, and on every row. Each was the square of the entries
/// while the deletion was written in jq text. The keys go from the last to the first: no other
/// key moves then, and a copy of the object at each step would show.
#[test]
fn a_deletion_costs_what_it_deletes() {
    let input = json!(4_000);
    let object = r#"reduce range(.) as $i ({}; .["k\($i)"] = $i)"#;
    let rows = "[range(.) | {a: ., b: 1, c: null}]";
    for (made, program) in [
        (
            object,
            "reduce (keys_unsorted[1:] | reverse[]) as $k (.; del(.[$k])) | length",
        ),
        (rows, "del(.[1:][].b) | length"),
        ("[range(.) | [., 1]]", "del(.[1:][][0]) | length"),
        (rows, "del(.[].b) | length"),
        (rows, "del(.[] | select(.a > 9)) | length"),
    ] {
        holds_once(&format!("{program}, jaq's own del then ours"), || {
            let ours = cost(&format!("{made} | {program}"), &input);
            let jaq = cost(
                &format!("def del(f): f |= empty; {made} | {program}"),
                &input,
            );
            (jaq, ours, jaq * 6 + Duration::from_millis(200))
        });
    }
}
