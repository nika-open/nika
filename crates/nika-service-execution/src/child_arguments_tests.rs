// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a child accepts from a computed argument (spec 14 law 2, spec 01 rule 5). A text is read
//! as `--var` reads it for the same file run by hand; a number or a boolean becomes text where a
//! text is declared; a list or an object never does; `null` goes through an input that may be
//! left out. The CLI, a resident's job and a resume all run a child through this driver.

use std::collections::BTreeMap;

use nika_runtime::child::{ChildCall, ChildOutcome, ChildRunRefusal, ChildRunner as _};
use nika_schema::types::Permits;
use nika_schema::{FileId, ParseMode};
use serde_json::{Value, json};

use super::tests::{TestResult, admitted_driver};
use crate::inputs::parse_var_overrides;

/// A parent whose argument only the run knows.
const ROOT: &str = "nika: root\npermits: { tools: [\"nika:jq\"] }\ntasks:\n  seed:\n    invoke: \
                    { tool: \"nika:jq\", args: { input: 1, expression: \".\" } }\n  call:\n    \
                    with: { x: \"${{ tasks.seed.output }}\" }\n    invoke: { workflow: \
                    ./child.nika, args: { x: \"${{ with.x }}\" } }\n";

/// A child that hands its one input back.
fn child_taking(ty: &str) -> String {
    format!(
        "nika: child\ninputs:\n  x: {{ type: {ty}, required: true }}\npermits: {{ tools: \
         [\"nika:jq\"] }}\ntasks:\n  tell:\n    invoke: {{ tool: \"nika:jq\", args: {{ input: \
         [\"${{{{ inputs.x }}}}\"], expression: \".[0]\" }} }}\noutputs:\n  got: \"${{{{ \
         tasks.tell.output }}}}\"\n"
    )
}

/// The child run as its parent runs it, given `args`.
async fn called(
    child: &str,
    args: BTreeMap<String, Value>,
) -> TestResult<Result<ChildOutcome, ChildRunRefusal>> {
    let runtime = admitted_driver(&[("root.nika", ROOT), ("child.nika", child)])?.compose("")?;
    let mut permits = Permits::new();
    permits.tools = Some(vec!["nika:jq".to_owned()]);
    let call = ChildCall::new("./child.nika", args, 1).with_parent_permits(Some(permits));
    Ok(runtime.child_driver.run_child(call).await)
}

fn given(value: &Value) -> BTreeMap<String, Value> {
    BTreeMap::from([("x".to_owned(), value.clone())])
}

/// What `--var x=<text>` gives the child run by hand.
fn by_hand(child: &str, value: &Value) -> TestResult<Result<Value, String>> {
    let workflow = nika_schema::parse(child, FileId::new(0), ParseMode::Strict)?;
    let text = value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned);
    Ok(parse_var_overrides(&[format!("x={text}")], &workflow)
        .map(|mut bound| bound.values.remove("x").unwrap_or_default()))
}

/// The refusal of `value` by a child whose input is declared `ty`; `None` when the child ran.
async fn refused(ty: &str, value: &Value) -> TestResult<Option<ChildRunRefusal>> {
    Ok(called(&child_taking(ty), given(value)).await?.err())
}

/// What the child's input holds, given `value`.
async fn received(child: &str, value: &Value) -> TestResult<Value> {
    let outcome = called(child, given(value)).await?;
    let outcome = outcome.map_err(|refused| format!("{value}: {}", refused.message))?;
    assert!(outcome.ok, "{value}: {:?}", outcome.failure);
    Ok(outcome.outputs["got"].clone())
}

/// One value outside each constraint an input can declare: the constraint, the declared type, the
/// value and what the refusal says it found.
fn outside_each_constraint() -> Vec<(&'static str, &'static str, Value, &'static str)> {
    let bounds = "{ integer: { min: 1, max: 10 } }";
    vec![
        ("type", "integer", json!("zedzed"), "found string"),
        ("structure", "integer", json!([77_777]), "found array"),
        ("whole", "integer", json!(7.5), "a number that is not whole"),
        (
            "max_len",
            "{ string: { max_len: 4 } }",
            json!("zedzed"),
            "a string of another length",
        ),
        (
            "min_len",
            "{ string: { min_len: 9 } }",
            json!("zedzed"),
            "a string of another length",
        ),
        (
            "max",
            bounds,
            json!(77_777),
            "from 1 to 10, found a number outside that range",
        ),
        (
            "max as text",
            bounds,
            json!("77777"),
            "from 1 to 10, found a number outside that range",
        ),
        (
            "min",
            "{ integer: { min: 99999 } }",
            json!(77_777),
            "a number outside that range",
        ),
        (
            "enum",
            "{ enum: [fast, slow] }",
            json!("zedzed\n"),
            "a string that is none of them",
        ),
        (
            "pattern",
            "{ string: { pattern: \"^[0-9]{4}$\" } }",
            json!("zedzed"),
            "matching `^[0-9]{4}$`, found a string that does not match it",
        ),
        (
            "fenced list",
            "{ array: integer }",
            json!("```json\n[77777]\n```"),
            "declared array, found string",
        ),
        (
            "list item",
            "{ array: { integer: { max: 10 } } }",
            json!([1, 77_777]),
            "`[1]` is declared integer of at most 10",
        ),
        (
            "field",
            "{ object: { n: { integer: { max: 10 } } } }",
            json!("{\"n\": 77777}"),
            "`n` is declared integer of at most 10",
        ),
    ]
}

/// A value outside a declared constraint: the child refuses it before it
/// starts, where `--var` refuses it. The refusal names the input, what it declares and the kind
/// of value it found, never the value.
#[tokio::test]
async fn a_child_refuses_what_var_refuses_for_each_declared_constraint() -> TestResult<()> {
    let mut accepted = Vec::new();
    for (constraint, ty, value, found) in outside_each_constraint() {
        assert!(
            by_hand(&child_taking(ty), &value)?.is_err(),
            "{constraint}: by hand"
        );
        let Some(refused) = refused(ty, &value).await? else {
            accepted.push(constraint);
            continue;
        };
        assert_eq!(refused.code, "NIKA-COMP-004", "{constraint}");
        let said = &refused.message;
        assert!(
            said.contains("input `x`") && said.contains(found) && said.contains("expects `"),
            "{constraint}: {said}"
        );
        assert!(
            !said.contains("zedzed") && !said.contains("77777"),
            "{constraint}: {said}"
        );
    }
    assert!(accepted.is_empty(), "the child ran: {accepted:?}");
    Ok(())
}

/// A value inside its constraint runs the child, which receives what `--var` gives it: a text
/// that reads as the declared type is that type.
#[tokio::test]
async fn a_child_receives_what_var_gives_for_a_value_that_fits() -> TestResult<()> {
    for (ty, value) in [
        ("integer", json!(7)),
        ("integer", json!("7")),
        ("bool", json!("true")),
        ("{ integer: { min: 1, max: 10 } }", json!("10")),
        ("{ string: { max_len: 4 } }", json!("fine")),
        ("{ enum: [fast, slow] }", json!("slow")),
        ("{ array: integer }", json!([1, 2])),
        ("{ array: integer }", json!("[1, 2]")),
        ("{ object: { n: number } }", json!({ "n": 0.1 })),
    ] {
        let child = child_taking(ty);
        assert_eq!(
            Ok(received(&child, &value).await?),
            by_hand(&child, &value)?,
            "{ty} {value}"
        );
    }
    Ok(())
}

/// A value that fits as it is stays as it is: what looks like JSON in a string is a string.
#[tokio::test]
async fn a_value_that_fits_is_not_read_again() -> TestResult<()> {
    for (ty, value) in [
        ("{ enum: [\"1\", \"2\"] }", json!("1")),
        ("{ union: [string, integer] }", json!("5")),
        ("{ union: [string, integer] }", json!(5)),
        ("{ string: { max_len: 9 } }", json!("\"quoted\"")),
    ] {
        assert_eq!(received(&child_taking(ty), &value).await?, value, "{ty}");
    }
    Ok(())
}

/// A list or an object is never turned into text: where a text is declared the child refuses it,
/// as `nika check` refuses the same value written in the file, and says which kind it found.
#[tokio::test]
async fn a_structure_is_never_turned_into_text() -> TestResult<()> {
    for ty in [
        "string",
        "{ string: { max_len: 99 } }",
        "{ union: [string, \"null\"] }",
        "{ enum: [\"[]\", \"{}\"] }",
        "uri",
    ] {
        for (value, found) in [
            (json!(["zedzed"]), "found array"),
            (json!([]), "found array"),
            (json!({ "zedzed": 12 }), "found object"),
            (json!({}), "found object"),
        ] {
            let Some(refused) = refused(ty, &value).await? else {
                return Err(format!("{ty} received {value} as a text").into());
            };
            assert_eq!(refused.code, "NIKA-COMP-004", "{ty} {value}");
            assert!(refused.message.contains(found), "{}", refused.message);
            assert!(!refused.message.contains("zedzed"), "{}", refused.message);
        }
    }
    Ok(())
}

/// A number or a boolean given where only a text can stand becomes its text, and the
/// constraints are judged on that text.
#[tokio::test]
async fn a_number_or_a_boolean_becomes_the_text_an_input_declares() -> TestResult<()> {
    for (ty, value, text) in [
        ("string", json!(7), "7"),
        ("string", json!(7.5), "7.5"),
        ("string", json!(true), "true"),
        ("{ enum: [\"1\", \"2\"] }", json!(1), "1"),
        ("{ enum: [\"true\", \"false\"] }", json!(false), "false"),
        ("{ union: [string, \"null\"] }", json!(7), "7"),
        (
            "{ string: { pattern: \"^[0-9]{4}$\" } }",
            json!(1234),
            "1234",
        ),
        ("{ string: { max_len: 4 } }", json!(1234), "1234"),
    ] {
        assert_eq!(
            received(&child_taking(ty), &value).await?,
            json!(text),
            "{ty}"
        );
    }
    for (ty, value, found) in [
        (
            "{ string: { max_len: 4 } }",
            json!(77_777),
            "a string of another length",
        ),
        (
            "{ enum: [\"1\", \"2\"] }",
            json!(77_777),
            "a string that is none of them",
        ),
        ("{ array: string }", json!(77_777), "found number"),
    ] {
        let Some(refused) = refused(ty, &value).await? else {
            return Err(format!("{ty} received {value}").into());
        };
        assert!(refused.message.contains(found), "{}", refused.message);
        assert!(!refused.message.contains("77777"), "{}", refused.message);
    }
    Ok(())
}

/// The output of a skipped task is `null` (spec 04): an input that has a default or is not
/// required receives it, unchanged, and its default is not put in its place.
#[tokio::test]
async fn null_goes_through_an_input_that_may_be_left_out() -> TestResult<()> {
    for (ty, default) in [
        ("string", "word"),
        ("{ integer: { max: 10 } }", "5"),
        ("{ array: string }", "[]"),
    ] {
        for declared in [
            "required: false".to_owned(),
            format!("default: {default}"),
            format!("required: true, default: {default}"),
        ] {
            let child = child_taking(ty).replace("required: true", &declared);
            assert_eq!(
                received(&child, &Value::Null).await?,
                Value::Null,
                "{ty} {declared}"
            );
        }
    }
    Ok(())
}

/// A required input with no default refuses `null` unless it declares it.
#[tokio::test]
async fn a_required_input_refuses_null_unless_it_declares_it() -> TestResult<()> {
    for ty in ["string", "{ string: { max_len: 9 } }", "integer"] {
        let Some(refused) = refused(ty, &Value::Null).await? else {
            return Err(format!("{ty} received null").into());
        };
        assert_eq!(refused.code, "NIKA-COMP-004", "{ty}");
        assert!(
            refused.message.contains("found null"),
            "{}",
            refused.message
        );
    }
    let nullable = child_taking("{ union: [string, \"null\"] }");
    assert_eq!(received(&nullable, &Value::Null).await?, Value::Null);
    Ok(())
}

/// An input the parent leaves out takes its default; a name the child does not declare is
/// refused, as `--var` refuses it.
#[tokio::test]
async fn a_child_keeps_its_default_and_knows_only_its_inputs() -> TestResult<()> {
    let child = child_taking("{ integer: { max: 10 } }").replace("required: true", "default: 5");
    let outcome = called(&child, BTreeMap::new()).await?;
    let outcome = outcome.map_err(|refused| refused.message)?;
    assert_eq!(outcome.outputs["got"], json!(5));
    let ghost = BTreeMap::from([("ghost".to_owned(), json!("zedzed"))]);
    let Err(refused) = called(&child, ghost).await? else {
        return Err("an undeclared input runs the child".into());
    };
    assert_eq!(refused.code, "NIKA-COMP-004");
    assert!(
        refused.message.contains("`ghost`") && refused.message.contains("declares: x"),
        "{}",
        refused.message
    );
    assert!(!refused.message.contains("zedzed"), "{}", refused.message);
    Ok(())
}
