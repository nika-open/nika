// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use alloc::borrow::ToOwned;
use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::vec;

use serde_json::{Value, json};

use super::super::{Field, NumBounds, parse_type};
use super::*;

/// The card type of #2228, read the way a workflow declares it.
fn card() -> NikaType {
    parse_type(
        &json!({"object": {
            "name": "string",
            "tags": {"array": "string"},
            "owner": {"object": {"name": "string", "age": "number"}},
        }}),
        &BTreeSet::new(),
        "inputs",
    )
    .expect("the card type parses")
}

fn misfit(value: &Value, t: &NikaType) -> Option<(String, String)> {
    first_misfit(value, t, &BTreeMap::new()).map(|m| (m.path, m.why))
}

fn at(path: &str, why: &str) -> (String, String) {
    (path.to_owned(), why.to_owned())
}

/// #2228 · the three rows of the issue, each wrong in another place, name that place and
/// the kind found; a card that fits has no misfit.
#[test]
fn the_first_misfit_names_its_path_and_what_was_declared_there() {
    let t = card();
    let owner =
        |age: Value| json!({"name": "a", "tags": ["x"], "owner": {"name": "b", "age": age}});
    assert_eq!(misfit(&owner(json!(3)), &t), None);
    assert_eq!(
        misfit(&owner(json!("three")), &t),
        Some(at("owner.age", "is declared number, found string"))
    );
    assert_eq!(
        misfit(
            &json!({"name": "a", "tags": ["x", 7], "owner": {"name": "b", "age": 3}}),
            &t
        ),
        Some(at("tags[1]", "is declared string, found number"))
    );
    assert_eq!(
        misfit(
            &json!({"name": "a", "tags": ["x"], "owner": {"age": 3}}),
            &t
        ),
        Some(at("owner.name", "is required and absent"))
    );
    assert_eq!(
        misfit(&json!("a card"), &t),
        Some(at("", "is declared object, found string"))
    );
    assert_eq!(
        misfit(
            &json!({"name": "a", "tags": ["x"], "owner": {"name": "b", "age": 3}, "z": 1}),
            &t
        ),
        Some(at(
            "z",
            "is not declared, and the object admits no other member"
        ))
    );
}

/// The refusal's sentence names the input, and the value is never in it.
#[test]
fn the_sentence_names_the_input_and_never_the_value() {
    let t = card();
    let wrong = json!({"name": "a", "tags": ["x"], "owner": {"name": "b", "age": "hunter2"}});
    let deep = first_misfit(&wrong, &t, &BTreeMap::new()).expect("a misfit");
    let sentence = deep.for_input("card");
    assert_eq!(
        sentence,
        "input `card`: `owner.age` is declared number, found string"
    );
    assert!(!sentence.contains("hunter2"));
    let root = first_misfit(&json!(7), &t, &BTreeMap::new()).expect("a misfit");
    assert_eq!(
        root.for_input("card"),
        "input `card` is declared object, found number"
    );
}

/// A bound, a length or a list of strings that refuses a value of the right kind is told
/// apart from a value of another kind.
#[test]
fn a_refused_bound_is_told_apart_from_a_wrong_kind() {
    let n = BTreeMap::new();
    let why = |value: Value, t: &NikaType| first_misfit(&value, t, &n).map(|m| m.why);
    let ranged = NikaType::BoundedInt(NumBounds::new(Some(0.0), Some(10.0)));
    assert_eq!(
        why(json!(11), &ranged).as_deref(),
        Some("is declared integer within its bounds, found a number outside them")
    );
    assert_eq!(
        why(json!(3.5), &ranged).as_deref(),
        Some("is declared integer within its bounds, found a number that is not whole")
    );
    assert_eq!(
        why(json!("5"), &ranged).as_deref(),
        Some("is declared integer within its bounds, found string")
    );
    assert_eq!(
        why(json!(3.5), &NikaType::Prim(Primitive::Integer)).as_deref(),
        Some("is declared integer, found a number that is not whole")
    );
    let level = NikaType::Enum(vec!["hi".to_owned(), "lo".to_owned()]);
    assert_eq!(
        why(json!("mid"), &level).as_deref(),
        Some("is declared one of its listed strings, found a string that is none of them")
    );
    assert_eq!(
        why(json!(null), &NikaType::Prim(Primitive::String)).as_deref(),
        Some("is declared string, found null")
    );
}

/// A map member whose name is not a plain word is quoted with its escapes, a long name is cut
/// at 64 characters, and a path runs through arrays and maps alike.
#[test]
fn an_unplain_or_long_member_name_is_quoted_and_cut() {
    let ints = NikaType::Map(Box::new(NikaType::Prim(Primitive::Integer)));
    assert_eq!(
        misfit(&json!({"a b": "x"}), &ints),
        Some(at("[\"a b\"]", "is declared integer, found string"))
    );
    assert_eq!(
        misfit(&json!({"line\nbreak": "x"}), &ints),
        Some(at(
            "[\"line\\nbreak\"]",
            "is declared integer, found string"
        ))
    );
    let long = "k".repeat(70);
    let mut wrong = serde_json::Map::new();
    wrong.insert(long, json!("x"));
    let (path, _) = misfit(&Value::Object(wrong), &ints).expect("a misfit");
    assert_eq!(path, ["k".repeat(64), "…".to_owned()].concat());
    let rows = NikaType::Array(Box::new(ints));
    assert_eq!(
        misfit(&json!([{"a": 1}, {"a": 1, "b": true}]), &rows),
        Some(at("[1].b", "is declared integer, found bool"))
    );
}

/// An optional member may be absent, a present null on it is refused there, and an open
/// object admits members it does not declare.
#[test]
fn an_optional_member_and_an_open_object_follow_the_fit() {
    let mut fields = BTreeMap::new();
    fields.insert(
        "byline".to_owned(),
        Field::new(NikaType::Prim(Primitive::String), true),
    );
    let closed = NikaType::Object {
        fields: fields.clone(),
        additional: false,
    };
    assert_eq!(misfit(&json!({}), &closed), None);
    assert_eq!(
        misfit(&json!({"byline": null}), &closed),
        Some(at("byline", "is declared string, found null"))
    );
    let open = NikaType::Object {
        fields,
        additional: true,
    };
    assert_eq!(misfit(&json!({"other": 1}), &open), None);
}
