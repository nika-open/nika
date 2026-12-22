// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use alloc::borrow::ToOwned;
use alloc::boxed::Box;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::vec;

use serde_json::{Value, json};

use super::super::{Field, NumBounds, StrBounds, parse_type};
use super::*;

/// A type read the way a workflow declares it.
fn declared_type(expr: &Value) -> NikaType {
    parse_type(expr, &BTreeSet::new(), "inputs").expect("the type parses")
}

/// The card type of #2228.
fn card() -> NikaType {
    declared_type(&json!({"object": {
        "name": "string",
        "tags": {"array": "string"},
        "owner": {"object": {"name": "string", "age": "number"}},
    }}))
}

/// A matcher for these tests: a pattern matches the text that starts with it.
fn starts(pattern: &str, text: &str) -> bool {
    text.starts_with(pattern)
}

fn misfit(value: &Value, t: &NikaType) -> Option<(String, String)> {
    first_misfit(value, t, &BTreeMap::new(), &starts).map(|m| (m.path, m.why))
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
}

/// A closed object names a wrong declared member before it speaks of a member it does not
/// declare, and never writes that member's name: the caller chose it.
#[test]
fn a_member_the_object_does_not_declare_is_counted_never_named() {
    let t = card();
    let extra =
        json!({"name": "a", "tags": ["x"], "owner": {"name": "b", "age": 3}, "z-secret": 1});
    assert_eq!(
        misfit(&extra, &t),
        Some(at(
            "",
            "has a member it does not declare, and admits no other"
        ))
    );
    let deep = json!({"name": "a", "tags": ["x"], "owner": {"name": "b", "age": 3, "nmae": "c"}});
    assert_eq!(
        misfit(&deep, &t),
        Some(at(
            "owner",
            "has a member it does not declare, and admits no other"
        ))
    );
    let both = json!({"name": "a", "tags": ["x"], "owner": {"name": "b", "age": "x"}, "z": 1});
    assert_eq!(
        misfit(&both, &t),
        Some(at("owner.age", "is declared number, found string"))
    );
}

/// The refusal's sentence names the input, and neither the value nor a name the caller chose
/// is ever in it.
#[test]
fn the_sentence_names_the_input_and_never_the_value() {
    let t = card();
    let wrong = json!({"name": "a", "tags": ["x"], "owner": {"name": "b", "age": "hunter2"}});
    let deep = first_misfit(&wrong, &t, &BTreeMap::new(), &starts).expect("a misfit");
    let sentence = deep.for_input("card");
    assert_eq!(
        sentence,
        "input `card`: `owner.age` is declared number, found string"
    );
    assert!(!sentence.contains("hunter2"));
    let root = first_misfit(&json!(7), &t, &BTreeMap::new(), &starts).expect("a misfit");
    assert_eq!(
        root.for_input("card"),
        "input `card` is declared object, found number"
    );
    let scores = declared_type(&json!({"map": "integer"}));
    let keyed = first_misfit(
        &json!({"ada@example.org": 1, "bob@example.org": "x"}),
        &scores,
        &BTreeMap::new(),
        &starts,
    )
    .expect("a misfit");
    let sentence = keyed.for_input("scores");
    assert_eq!(
        sentence,
        "input `scores`: `[…]` is declared integer, found string"
    );
    assert!(!sentence.contains("example"));
}

/// A union is entered through its one member of the value's kind, so a nullable object leads
/// to the wrong member inside it; with no such member the union lists what it takes, and with
/// several it says none of them fits.
#[test]
fn a_union_is_entered_through_its_one_member_of_the_values_kind() {
    let nullable = declared_type(&json!({"union": [
        {"object": {"name": "string", "age": "number"}},
        "null",
    ]}));
    assert_eq!(misfit(&json!(null), &nullable), None);
    assert_eq!(
        misfit(&json!({"name": "a", "age": "x"}), &nullable),
        Some(at("age", "is declared number, found string"))
    );
    assert_eq!(
        misfit(&json!("a"), &nullable),
        Some(at("", "is declared object or null, found string"))
    );
    let count = declared_type(&json!({"union": ["integer", "null"]}));
    assert_eq!(
        misfit(&json!(3.5), &count),
        Some(at(
            "",
            "is declared integer, found a number that is not whole"
        ))
    );
    let two = declared_type(&json!({"union": [
        {"object": {"a": "string"}},
        {"object": {"b": "string"}},
    ]}));
    assert_eq!(
        misfit(&json!({"c": 1}), &two),
        Some(at(
            "",
            "is declared object, found an object that fits none of its members"
        ))
    );
}

/// A named type is followed to its definition; one that names nothing says so.
#[test]
fn a_named_type_is_followed_or_said_unresolved() {
    let mut named = BTreeMap::new();
    named.insert("Age".to_owned(), NikaType::Prim(Primitive::Number));
    let t = NikaType::Ref("Age".to_owned());
    let why = |value: Value, env: &BTreeMap<String, NikaType>| {
        first_misfit(&value, &t, env, &starts).map(|m| m.why)
    };
    assert_eq!(
        why(json!("x"), &named).as_deref(),
        Some("is declared number, found string")
    );
    assert_eq!(
        why(json!(1), &BTreeMap::new()).as_deref(),
        Some("is declared `Age`, a type that is not resolved")
    );
    let mut looped = BTreeMap::new();
    looped.insert("Loop".to_owned(), NikaType::Ref("Loop".to_owned()));
    let either = NikaType::union_of(vec![
        NikaType::Ref("Loop".to_owned()),
        NikaType::Prim(Primitive::Null),
    ]);
    assert!(!same_kind(&json!(1), &either, &looped, 0));
}

/// A bound, a length, a pattern or a list of strings that refuses a value of the right kind is told
/// apart from a value of another kind, and the declared bounds are written.
#[test]
fn a_refused_bound_is_told_apart_from_a_wrong_kind() {
    let n = BTreeMap::new();
    let why = |value: Value, t: &NikaType| first_misfit(&value, t, &n, &starts).map(|m| m.why);
    let ranged = NikaType::BoundedInt(NumBounds::new(Some(0.0), Some(10.0)));
    assert_eq!(
        why(json!(11), &ranged).as_deref(),
        Some("is declared integer from 0 to 10, found a number outside that range")
    );
    assert_eq!(
        why(json!(3.5), &ranged).as_deref(),
        Some("is declared integer from 0 to 10, found a number that is not whole")
    );
    assert_eq!(
        why(json!("5"), &ranged).as_deref(),
        Some("is declared integer from 0 to 10, found string")
    );
    assert_eq!(
        why(json!(3.5), &NikaType::Prim(Primitive::Integer)).as_deref(),
        Some("is declared integer, found a number that is not whole")
    );
    let above = NikaType::BoundedNum(NumBounds::new(Some(-1.5), None));
    assert_eq!(
        why(json!(-2), &above).as_deref(),
        Some("is declared number of at least -1.5, found a number outside that range")
    );
    let below = NikaType::BoundedNum(NumBounds::new(None, Some(2.5)));
    assert_eq!(
        why(json!(3), &below).as_deref(),
        Some("is declared number of at most 2.5, found a number outside that range")
    );
    let short = NikaType::RefinedStr(StrBounds::new(None, Some(2), Some(4)));
    assert_eq!(
        why(json!("abcde"), &short).as_deref(),
        Some("is declared string of 2 to 4 characters, found a string of another length")
    );
    let digits = NikaType::RefinedStr(StrBounds::new(Some("^[0-9]+$".to_owned()), None, None));
    assert_eq!(
        why(json!(7), &digits).as_deref(),
        Some("is declared string matching `^[0-9]+$`, found number")
    );
    let coded = NikaType::RefinedStr(StrBounds::new(Some("a\u{1b}".to_owned()), None, Some(3)));
    assert_eq!(
        why(json!("b"), &coded).as_deref(),
        Some(
            "is declared string of at most 3 characters matching `a\\u{1b}`, found a string that \
             does not match it"
        ),
        "a control character of the pattern is written, never sent"
    );
    assert_eq!(
        why(json!("a\u{1b}bc"), &coded).as_deref(),
        Some(
            "is declared string of at most 3 characters matching `a\\u{1b}`, found a string of \
             another length"
        )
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

/// A declared name that is not a plain word is quoted with its escapes (the backtick too), a
/// name of more than 64 characters is cut with the mark outside the quotes, and a path runs
/// through arrays and maps alike.
#[test]
fn a_declared_name_is_quoted_when_it_is_not_a_plain_word_and_cut_when_long() {
    let one = |name: &str| {
        let mut fields = BTreeMap::new();
        fields.insert(
            name.to_owned(),
            Field::new(NikaType::Prim(Primitive::Integer), false),
        );
        NikaType::Object {
            fields,
            additional: true,
        }
    };
    let path_of = |name: &str| {
        let mut value = serde_json::Map::new();
        value.insert(name.to_owned(), json!("x"));
        misfit(&Value::Object(value), &one(name)).map(|(path, _)| path)
    };
    assert_eq!(
        path_of("snake_case-name").as_deref(),
        Some("snake_case-name")
    );
    assert_eq!(path_of("2nd").as_deref(), Some("[\"2nd\"]"));
    assert_eq!(path_of("-x").as_deref(), Some("[\"-x\"]"));
    assert_eq!(path_of("a b").as_deref(), Some("[\"a b\"]"));
    assert_eq!(path_of("a\nb").as_deref(), Some("[\"a\\nb\"]"));
    assert_eq!(path_of("a`b").as_deref(), Some("[\"a\\u{60}b\"]"));
    let exact = "k".repeat(64);
    assert_eq!(path_of(&exact), Some(exact.clone()));
    let long = "k".repeat(65);
    assert_eq!(path_of(&long), Some([exact.as_str(), "…"].concat()));
    let long_spaced = [" ".to_owned(), "k".repeat(70)].concat();
    let shown = [" ".to_owned(), "k".repeat(63)].concat();
    assert_eq!(
        path_of(&long_spaced),
        Some(["[\"", shown.as_str(), "\"…]"].concat())
    );
    let rows = NikaType::Array(Box::new(one("a")));
    assert_eq!(
        misfit(&json!([{"a": 1}, {"a": true}]), &rows),
        Some(at("[1].a", "is declared integer, found bool"))
    );
    let nested = NikaType::Map(Box::new(rows));
    assert_eq!(
        misfit(&json!({"k": [{"a": 1}, {"a": 1}, {"a": "x"}]}), &nested),
        Some(at("[…][2].a", "is declared integer, found string"))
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

/// An optional member that is absent is never what is wrong: the walk goes on to the member
/// that is.
#[test]
fn an_absent_optional_member_is_never_the_misfit() {
    let mut fields = BTreeMap::new();
    fields.insert(
        "byline".to_owned(),
        Field::new(NikaType::Prim(Primitive::String), true),
    );
    fields.insert(
        "title".to_owned(),
        Field::new(NikaType::Prim(Primitive::String), false),
    );
    let article = NikaType::Object {
        fields,
        additional: false,
    };
    assert_eq!(
        misfit(&json!({"title": 3}), &article),
        Some(at("title", "is declared string, found number"))
    );
}

/// Only a closed object speaks of a member it does not declare, and it does when that member
/// is the only one the value holds.
#[test]
fn only_a_closed_object_refuses_an_undeclared_member() {
    let object = |additional: bool| {
        let mut fields = BTreeMap::new();
        fields.insert(
            "byline".to_owned(),
            Field::new(NikaType::Prim(Primitive::String), true),
        );
        NikaType::Object { fields, additional }
    };
    assert_eq!(
        misfit(&json!({"other": 1}), &object(false)),
        Some(at(
            "",
            "has a member it does not declare, and admits no other"
        ))
    );
    // `first_misfit` never walks an open object that fits, so the walk is asked directly.
    let mut path = String::new();
    assert_eq!(
        descend(
            &json!({"other": 1}),
            &object(true),
            &BTreeMap::new(),
            &starts,
            &mut path
        ),
        "is declared object, found object"
    );
}

/// A union enters a named member through its definition, so a nullable named object leads to
/// the wrong member inside it.
#[test]
fn a_union_enters_the_named_member_of_the_values_kind() {
    let mut named = BTreeMap::new();
    named.insert(
        "Owner".to_owned(),
        declared_type(&json!({"object": {"name": "string", "age": "number"}})),
    );
    let nullable = NikaType::Union(vec![
        NikaType::Ref("Owner".to_owned()),
        NikaType::Prim(Primitive::Null),
    ]);
    let wrong = first_misfit(
        &json!({"name": "a", "age": "x"}),
        &nullable,
        &named,
        &starts,
    );
    assert_eq!(
        wrong.map(|m| (m.path, m.why)),
        Some(at("age", "is declared number, found string"))
    );
}

/// The kind check follows [`REF_DEPTH`] steps and no more. A union is a step as a reference
/// is: a type that names itself through several members would otherwise double the work at
/// each reference without nearing the bound.
#[test]
fn the_kind_check_gives_up_after_its_bound_of_steps() {
    // `R0` names `R1`, and so on, the last one a number.
    let chain = |references: usize, through_unions: bool| {
        let mut named = BTreeMap::new();
        for i in 0..references {
            let next = if i + 1 == references {
                NikaType::Prim(Primitive::Number)
            } else {
                NikaType::Ref(format!("R{}", i + 1))
            };
            let next = if through_unions {
                NikaType::Union(vec![next])
            } else {
                next
            };
            named.insert(format!("R{i}"), next);
        }
        same_kind(&json!(1), &NikaType::Ref("R0".to_owned()), &named, 0)
    };
    let bound = usize::from(REF_DEPTH);
    assert!(chain(bound, false));
    assert!(!chain(bound + 1, false));
    assert!(chain(bound / 2, true));
    assert!(!chain(bound / 2 + 1, true));
}
