// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A run that succeeded names the values its model steps had to fill and left empty, and states
//! without alarm the ones the declared shape let them leave `null`: « succeeded » alone reads as a
//! full answer.

use super::*;
use nika_event::source_id::sha256_hex;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

const MODEL: &str = "infer · deepseek/deepseek-flash";
/// How many projects these tests wrote, each in its own folder.
static PROJECTS: AtomicUsize = AtomicUsize::new(0);

/// A workflow whose steps each declare the shape beside their name (none when it is null).
fn workflow(shapes: &[(&str, Value)]) -> String {
    let steps: Vec<String> = (shapes.iter())
        .map(|(id, shape)| {
            let schema = if shape.is_null() {
                String::new()
            } else {
                format!("\n      schema: {shape}")
            };
            format!("  {id}:\n    infer:\n      prompt: Read the page.{schema}\n")
        })
        .collect();
    let steps = steps.concat();
    format!("nika: prices\nmodel: deepseek/deepseek-flash\ntasks:\n{steps}")
}

/// One frame of a journal.
fn frame(kind: &str, fields: &Value) -> String {
    let fields: Vec<Value> = (fields.as_object().into_iter().flatten())
        .map(|(key, value)| json!({ "key": key, "value": value }))
        .collect();
    json!({ "fields": fields, "kind": kind }).to_string()
}

/// The frame a step completes on, its outcome's `cause` and the rows of its items beside it.
fn completed((id, note, output): (&str, &str, &Value), cause: &str, items: &Value) -> String {
    let outcome = json!({ "cause": cause, "class": "success" }).to_string();
    let output = output.to_string();
    let fields = json!({"task": id, "note": note, "output": output, "outcome": outcome,
        "items": items.to_string()});
    frame("task_completed", &fields)
}

/// The card of a succeeded run of `source` whose steps `(id, note, output)` completed, read
/// beside the bytes `on_disk`.
fn card_beside(
    (source, on_disk): (&str, &str),
    steps: &[(&str, &str, Value)],
    french: bool,
) -> String {
    let steps = (steps.iter())
        .map(|(id, note, output)| completed((id, note, output), "normal", &json!([])))
        .collect();
    card_of((source, on_disk), steps, french)
}

/// The card of a succeeded run of `source` whose steps left the frames `steps`, read beside the
/// bytes `on_disk`.
fn card_of((source, on_disk): (&str, &str), steps: Vec<String>, french: bool) -> String {
    let sha = sha256_hex(source.as_bytes());
    let mut frames = vec![frame(
        "workflow_started",
        &json!({"workflow": "prices", "workflow_sha256": sha}),
    )];
    frames.extend(steps);
    frames.push(frame("workflow_completed", &json!({"status": "succeeded"})));
    let (pid, n) = (std::process::id(), PROJECTS.fetch_add(1, Ordering::Relaxed));
    let root = std::env::temp_dir().join(format!("nika-no-value-{pid}-{n}"));
    std::fs::create_dir_all(&root).expect("a project");
    std::fs::write(root.join("prices.nika"), on_disk).expect("the workflow");
    let said = RunFacts::of(Path::new("t.ndjson"), &(frames.join("\n") + "\n"))
        .expect("frames")
        .result_in(&root, Path::new("prices.nika"), french);
    std::fs::remove_dir_all(&root).expect("the project removed");
    said
}

/// The card of a run whose workflow declares `shape` for its one step, which returned `output`.
fn card(shape: &Value, output: Value, french: bool) -> String {
    let source = workflow(&[("read", shape.clone())]);
    card_beside((&source, &source), &[("read", MODEL, output)], french)
}

/// A page's facts: its plan is required, its note is not, its yearly price may be null.
fn page() -> Value {
    json!({
        "type": "object",
        "required": ["plan", "sites", "yearly"],
        "properties": {
            "plan": {"type": "string"},
            "sites": {"type": "string"},
            "yearly": {"type": ["number", "null"]},
            "note": {"type": "string"},
        },
    })
}

/// Each required value a model step left empty is named with its step, in the person's language;
/// a step that filled what it had to is not.
#[test]
fn a_succeeded_run_names_the_required_values_its_model_steps_left_empty() {
    let source = workflow(&[
        ("fathom", page()),
        ("plausible", page()),
        ("simple", page()),
    ]);
    let steps = [
        (
            "fathom",
            MODEL,
            json!({"plan": "", "sites": " ", "yearly": 150}),
        ),
        (
            "plausible",
            MODEL,
            json!({"plan": "Growth", "sites": "", "yearly": 90}),
        ),
        (
            "simple",
            MODEL,
            json!({"plan": "Solo", "sites": "10", "yearly": 90}),
        ),
    ];
    let said = card_beside((&source, &source), &steps, false);
    assert!(
        said.contains("\n  no value · plan, sites · `fathom` returned them empty"),
        "{said}"
    );
    assert!(
        said.contains("\n  no value · sites · `plausible` returned it empty"),
        "{said}"
    );
    assert!(!said.contains("simple"), "{said}");
    assert!(!said.contains("Empty in this answer"), "{said}");
    let said = card_beside((&source, &source), &steps, true);
    assert!(
        said.contains("\n  sans valeur · plan, sites · `fathom` les a rendues vides"),
        "{said}"
    );
    assert!(
        said.contains("\n  sans valeur · sites · `plausible` l'a rendue vide"),
        "{said}"
    );
}

/// The prices of one page, each of which may be `null` (live test, 2026-12-21: every price of
/// one page came back so, and the run said only that it succeeded).
fn prices() -> Value {
    json!({
        "type": "object",
        "required": ["monthly", "yearly", "sites"],
        "properties": {
            "monthly": {"type": ["number", "null"]},
            "yearly": {"type": ["number", "null"]},
            "sites": {"type": "string"},
        },
    })
}

/// A `null` the declared shape allows is stated on one line, a fact and no alarm, in the
/// person's language.
#[test]
fn a_null_the_workflow_allows_is_stated_without_alarm() {
    let output = json!({"monthly": null, "yearly": null, "sites": "not stated"});
    let said = card(&prices(), output.clone(), false);
    assert!(
        said.contains("\n  Empty in this answer: monthly, yearly (the workflow allows it)."),
        "{said}"
    );
    assert!(!said.contains("no value"), "{said}");
    let said = card(&prices(), output, true);
    assert!(
        said.contains("\n  Vide dans cette réponse : monthly, yearly (le workflow l'autorise)."),
        "{said}"
    );
    assert!(!said.contains("sans valeur"), "{said}");
}

/// Several steps share the one line, each value with its step; it names five values at most and
/// counts the others.
#[test]
fn the_neutral_line_names_the_step_when_there_are_several_and_counts_past_five() {
    let ids = ["fathom", "plausible", "simple", "umami"];
    let source = workflow(&ids.map(|id| (id, prices())));
    let empty = json!({"monthly": null, "yearly": null, "sites": "1"});
    let steps = |n: usize| -> Vec<(&str, &str, Value)> {
        (ids.iter().take(n))
            .map(|id| (*id, MODEL, empty.clone()))
            .collect()
    };
    let said = card_beside((&source, &source), &steps(2), false);
    assert!(
        said.contains(
            "\n  Empty in this answer: fathom.monthly, fathom.yearly, plausible.monthly, plausible.yearly (the workflow allows it)."
        ),
        "{said}"
    );
    let named =
        "fathom.monthly, fathom.yearly, plausible.monthly, plausible.yearly, simple.monthly";
    let said = card_beside((&source, &source), &steps(4), false);
    assert!(
        said.contains(&format!(
            "\n  Empty in this answer: {named} and 3 more (the workflow allows it)."
        )),
        "{said}"
    );
    assert_eq!(said.matches("Empty in this answer").count(), 1, "{said}");
    let said = card_beside((&source, &source), &steps(4), true);
    assert!(
        said.contains(&format!(
            "\n  Vide dans cette réponse : {named} et 3 de plus (le workflow l'autorise)."
        )),
        "{said}"
    );
}

/// A field the workflow declares optional, nullable, or empty among its values never takes the
/// strong line.
#[test]
fn a_value_declared_optional_or_nullable_is_never_an_alarm() {
    let last_page = json!({
        "type": "object",
        "required": ["error", "next_page", "code", "either", "any"],
        "properties": {
            "error": {"type": ["string", "null"]},
            "next_page": {"type": "string", "nullable": true},
            "code": {"type": "string", "enum": ["", "late"]},
            "either": {"anyOf": [{"type": "string"}, {"type": "null"}]},
            "any": {"description": "whatever the page says"},
            "note": {"type": "string"},
        },
    });
    let output = json!({"any": null, "code": "", "either": null, "error": null,
        "next_page": null, "note": ""});
    let said = card(&last_page, output, false);
    assert!(!said.contains("no value"), "{said}");
    assert!(
        said.contains(
            "\n  Empty in this answer: any, either, error, next_page (the workflow allows it)."
        ),
        "{said}"
    );
}

/// A model step that returned nothing at all is named, whether it declares a shape or not; one
/// whose shape allows no value is not.
#[test]
fn a_model_step_that_returned_nothing_at_all_is_named() {
    for output in [json!(null), json!(""), json!(" \n")] {
        let said = card(&Value::Null, output.clone(), false);
        assert!(
            said.contains("\n  no value · `read` returned an empty answer"),
            "{output}: {said}"
        );
    }
    let said = card(&json!({"type": "string"}), json!(""), true);
    assert!(
        said.contains("\n  sans valeur · `read` a rendu une réponse vide"),
        "{said}"
    );
    let nullable = json!({"type": ["object", "null"]});
    let said = card(&nullable, json!(null), false);
    assert!(!said.contains("no value"), "{said}");
    assert!(
        said.contains("\n  Empty in this answer: read (the workflow allows it)."),
        "{said}"
    );
}

/// An answer that holds nothing speaks however deep its nulls are: by their names one level down,
/// else as a whole.
#[test]
fn an_answer_made_only_of_nulls_speaks() {
    let price = json!({"type": ["number", "null"]});
    let plans = json!({"type": "object", "properties": {"plans": {"type": "object",
        "properties": {"monthly": price, "yearly": price}}}});
    let said = card(
        &plans,
        json!({"plans": {"monthly": null, "yearly": null}}),
        false,
    );
    assert!(
        said.contains(
            "\n  Empty in this answer: plans.monthly, plans.yearly (the workflow allows it)."
        ),
        "{said}"
    );
    let rows = |kind: Value| json!({"type": "array", "items": {"type": kind}});
    let whole = "\n  Empty in this answer: read (the workflow allows it).";
    for (shape, output, line) in [
        (rows(json!(["string", "null"])), json!([null, null]), whole),
        (
            rows(json!("string")),
            json!(["", " "]),
            "\n  no value · `read` returned an empty answer",
        ),
        (
            json!({"type": "object"}),
            json!({"eu": {"team": {"monthly": null}}}),
            whole,
        ),
    ] {
        let said = card(&shape, output.clone(), false);
        assert!(said.contains(line), "{output}: {said}");
    }
}

/// The card of a run whose step `read` ran once per item: `verb` is what each item ran, and the
/// items at `recovered` failed and took the workflow's own value.
fn fan(verb: &str, output: &Value, recovered: &[usize], french: bool) -> String {
    let source = format!(
        "nika: prices\nmodel: deepseek/deepseek-flash\ntasks:\n  read:\n    for_each: {{ items: [1, 2, 3] }}\n    {verb}\n"
    );
    let all = output.as_array().map_or(0, Vec::len);
    let items: Vec<Value> = (0..all)
        .map(|at| {
            let status = if recovered.contains(&at) {
                "recovered"
            } else {
                "ok"
            };
            json!({"index": at, "item": at, "status": status})
        })
        .collect();
    let note = format!("for_each · {all} items");
    let cause = if recovered.is_empty() {
        "normal"
    } else {
        "recovered"
    };
    let step = completed(("read", &note, output), cause, &json!(items));
    card_of((&source, &source), vec![step], french)
}

/// One step per page (live test, 2026-12-21): the answers of a `for_each` that came back with
/// nothing in them are counted, and what the others left empty is named with in how many.
#[test]
fn the_answers_of_a_for_each_that_came_back_empty_are_counted() {
    let asked = |shape: &Value| format!("infer: {{ prompt: Read the page., schema: {shape} }}");
    let price = json!({"type": ["number", "null"]});
    let priced = json!({"type": "object", "required": ["monthly", "yearly"],
        "properties": {"monthly": price, "yearly": price}});
    let none = json!({"monthly": null, "yearly": null});
    let both = json!([none, none]);
    let said = fan(&asked(&priced), &both, &[], false);
    assert!(
        said.contains("\n  2 of 2 answers of `read` came back empty (the workflow allows it)."),
        "{said}"
    );
    assert!(
        !said.contains("no value") && !said.contains("monthly"),
        "{said}"
    );
    let said = fan(
        &asked(&priced),
        &json!([none, {"monthly": 9, "yearly": 90}]),
        &[],
        true,
    );
    assert!(
        said.contains("\n  1 réponse sur 2 de `read` est revenue vide (le workflow l'autorise)."),
        "{said}"
    );
    let pages = json!([
        {"monthly": null, "yearly": null, "sites": "not stated"},
        {"monthly": 9, "yearly": null, "sites": ""},
        {"monthly": null, "yearly": null, "sites": ""},
    ]);
    let said = fan(&asked(&prices()), &pages, &[], false);
    for line in [
        "\n  no value · 1 of 3 answers of `read` came back empty",
        "\n  no value · sites (2 of 3) · `read` returned it empty",
        "\n  Empty in this answer: monthly (2 of 3), yearly (3 of 3) (the workflow allows it).",
    ] {
        assert!(said.contains(line), "{said}");
    }
    let words = "infer: { prompt: Read the page. }";
    let said = fan(words, &json!(["a", "", "b"]), &[], true);
    assert!(
        said.contains("\n  sans valeur · 1 réponse sur 3 de `read` est revenue vide"),
        "{said}"
    );
}

/// The value a `recover:` gave is the workflow's own, and an item of a `for_each` no model
/// answered is not a model's: neither says anything.
#[test]
fn a_value_no_model_answered_says_nothing() {
    let words = "infer: { prompt: Read the page. }";
    let tool = "invoke: { tool: \"nika:jq\", args: { input: 1, expression: \"null\" } }";
    let source = workflow(&[("read", Value::Null)]);
    let one = completed(("read", MODEL, &Value::Null), "recovered", &json!([]));
    for said in [
        fan(words, &json!(["a", null, "b"]), &[1], false),
        fan(tool, &json!([null, null]), &[], false),
        card_of((&source, &source), vec![one], false),
    ] {
        assert!(
            !said.contains("no value") && !said.contains("mpty"),
            "{said}"
        );
    }
    let said = fan(words, &json!(["", null, "b"]), &[1], false);
    assert!(
        said.contains("\n  no value · 1 of 2 answers of `read` came back empty"),
        "{said}"
    );
}

/// An item `on_error: skip` passed over is not an answer, neither empty nor counted: its row says
/// `recovered` with the error it had, and its place in the output is `null`. A `for_each` whose
/// every item was passed over, or over an empty collection, says nothing.
#[test]
fn an_item_passed_over_and_an_empty_collection_are_not_answers() {
    let source = "nika: prices\nmodel: deepseek/deepseek-flash\ntasks:\n  read:\n    for_each: { items: [a, b, c] }\n    infer: { prompt: Read the page. }\n    on_error: { skip: true }\n";
    let over = |at: usize| json!({"index": at, "item": "b", "status": "recovered", "code": "NIKA-PROVIDER-001", "message": "the call failed"});
    let done = |at: usize| json!({"index": at, "item": "a", "status": "ok"});
    let read = |note: &str, output: Value, items: Value| {
        let step = completed(("read", note, &output), "recovered", &items);
        card_of((source, source), vec![step], false)
    };
    let one = read(
        "for_each · 2/3 ok · 1 recovered · NIKA-PROVIDER-001: the call failed (b)",
        json!(["", null, "b"]),
        json!([done(0), over(1), done(2)]),
    );
    assert!(
        one.contains("\n  no value · 1 of 2 answers of `read` came back empty"),
        "{one}"
    );
    let all = read(
        "for_each · 0/2 ok · 2 recovered · NIKA-PROVIDER-001 ×2: the call failed (a, b)",
        json!([null, null]),
        json!([over(0), over(1)]),
    );
    let outcome = json!({"cause": "gate", "class": "skipped", "payload": {}}).to_string();
    let none = frame(
        "task_skipped",
        &json!({"task": "read", "note": "for_each · empty collection", "outcome": outcome}),
    );
    for said in [all, card_of((source, source), vec![none], false)] {
        assert!(
            !said.contains("no value") && !said.contains("came back"),
            "{said}"
        );
    }
}

/// A model may have written the name of a field its shape does not declare: one holding a
/// character that reorders the line or that nobody sees is not printed, at either level.
#[test]
fn a_name_holding_an_invisible_character_is_not_printed() {
    let output = json!({
        "plan": "Growth", "sites": "10", "yearly": null,
        "pri\u{202e}ce": null,
        "no\u{200b}te": null,
        "ex\u{202e}tra": {"monthly": null, "sites": 3},
        "rows": [{"tea\u{200d}m": null, "sites": 3}],
    });
    let said = card(&page(), output, false);
    assert!(
        said.contains("\n  Empty in this answer: yearly (the workflow allows it)."),
        "{said}"
    );
    assert!(
        !said.chars().any(nika_types::text::is_format_char),
        "{said:?}"
    );
}

/// One level into the shape: the fields of an object a field holds, and those of the rows of a
/// list, with in how many of them.
#[test]
fn an_empty_value_is_found_one_level_into_objects_and_lists() {
    let nested = json!({
        "type": "object",
        "required": ["plan"],
        "properties": {
            "plan": page(),
            "plans": {"type": "array", "items": page()},
        },
    });
    let output = json!({
        "plan": {"plan": "", "sites": "1", "yearly": null},
        "plans": [
            {"plan": "a", "sites": "", "yearly": 3},
            {"plan": "b", "sites": "2", "yearly": null},
            {"plan": "c", "sites": "", "yearly": null},
        ],
    });
    let said = card(&nested, output, false);
    assert!(
        said.contains(
            "\n  no value · plan.plan, plans.sites (2 of 3) · `read` returned them empty"
        ),
        "{said}"
    );
    assert!(
        said.contains(
            "\n  Empty in this answer: plan.yearly, plans.yearly (2 of 3) (the workflow allows it)."
        ),
        "{said}"
    );
    let rows = json!({"type": "array", "items": page()});
    let output = json!([{"plan": "", "sites": "1", "yearly": null}, {"plan": "b", "sites": "2", "yearly": 4}]);
    let said = card(&rows, output, false);
    assert!(
        said.contains("\n  no value · plan (1 of 2) · `read` returned it empty"),
        "{said}"
    );
}

/// The shape is read from the bytes that ran: of a workflow changed since, or a step that
/// declares none, the values are stated and nothing is said of what the workflow allows, never
/// the strong line. A step no model answered says nothing.
#[test]
fn an_empty_value_of_a_shape_that_is_not_known_is_only_stated() {
    let source = workflow(&[("read", page())]);
    let output = json!({"plan": "", "sites": "1", "yearly": null});
    let changed = format!("{source}# changed since\n");
    let model = [("read", MODEL, output.clone())];
    let gone = [("read", MODEL, json!(""))];
    for (said, line) in [
        (
            card_beside((&source, &changed), &model, false),
            "\n  Empty in this answer: plan, yearly.",
        ),
        (
            card(&Value::Null, output.clone(), false),
            "\n  Empty in this answer: plan, yearly.",
        ),
        (
            card_beside((&source, &changed), &gone, false),
            "\n  Empty in this answer: read.",
        ),
    ] {
        assert!(said.contains(line), "{said}");
        assert!(
            !said.contains("no value") && !said.contains("allows it"),
            "{said}"
        );
    }
    let tool = [("read", "invoke · nika:jq", output)];
    let said = card_beside((&source, &source), &tool, false);
    assert!(
        !said.contains("no value") && !said.contains("Empty in this answer"),
        "{said}"
    );
}

/// An answer in words, an empty list, a zero and a `false` are answers.
#[test]
fn a_complete_answer_adds_no_line() {
    let facts = json!({
        "type": "object",
        "required": ["items", "count", "done"],
        "properties": {"items": {"type": "array", "items": page()},
            "count": {"type": "number"}, "done": {"type": "boolean"}},
    });
    for (shape, output) in [
        (Value::Null, json!("a paragraph")),
        (json!({"type": "array", "items": page()}), json!([])),
        (facts, json!({"items": [], "count": 0, "done": false})),
    ] {
        let said = card(&shape, output.clone(), false);
        assert!(
            !said.contains("no value") && !said.contains("Empty in this answer"),
            "{output}: {said}"
        );
    }
}
