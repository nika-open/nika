// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The part of a candidate, before any room: which tasks it keeps, which it leaves out and why.
//! Pure: candidate source screened in memory; no room, runtime, file or provider is reached.

use nika_compile_cognition::rehearse::Refusal;
use serde_json::json;

use super::super::screen::{Refused, Screened, screen_with};
use super::place::{blank, holds_value, names_data, quoted};
use super::{Part, calls_error, jq_cannot, reached, reads_input};

/// `tasks` in a file that may read `./in/`, write `./out/` and call a model.
fn candidate(tasks: &str) -> String {
    format!(
        "nika: part\nmodel: mock/echo\npermits:\n  tools: [\"nika:read\", \"nika:write\", \"nika:log\", \"nika:validate\"]\n  fs: {{ read: [\"./in/**\", \"./out/**\"], write: [\"./out/**\"] }}\ntasks:\n{tasks}"
    )
}

fn screened(tasks: &str) -> Result<(Screened, Option<Part>), Refused> {
    screen_with(&candidate(tasks), &["./in/a.txt".to_owned()], (false, None))
}

const READ: &str =
    "  read_a:\n    invoke: { tool: \"nika:read\", args: { path: \"./in/a.txt\" } }\n";
const ASK: &str = "  ask:\n    with: { a: \"${{ tasks.read_a.output }}\" }\n    infer: { prompt: \"Sum up ${{ with.a }}.\", max_tokens: 10 }\n";
const SAVE: &str = "  save:\n    with: { text: \"${{ tasks.ask.output }}\" }\n    invoke: { tool: \"nika:write\", args: { path: \"./out/b.txt\", content: \"${{ with.text }}\" } }\n";

/// What depends on the model step leaves with it, each with why, and an output only such a task
/// writes is no output of the part. One a task of the part writes too stays.
#[test]
fn what_depends_on_a_denied_step_leaves_with_its_reason() {
    let after = "  told:\n    after: { save: terminal }\n    invoke: { tool: \"nika:log\", args: { message: saved } }\n";
    let source = [READ, ASK, SAVE, after].concat();
    let (kept, part) = screened(&source).unwrap();
    let part = part.unwrap();
    assert_eq!(kept.tasks, ["read_a"]);
    assert!(kept.outputs.is_empty(), "{:?}", kept.outputs);
    let why: Vec<(&str, &str)> = (part.steps.iter())
        .filter_map(|step| Some((step.id.as_str(), step.left.as_deref()?)))
        .collect();
    assert_eq!(
        why,
        [
            (
                "ask",
                "task ask needs a provider: a rehearsal calls no model"
            ),
            ("save", "task save depends on ask, which is not rehearsed"),
            ("told", "task told depends on ask, which is not rehearsed"),
        ]
    );
    assert_eq!(part.into_refused().refusal, Refusal::Effect);

    let both = [
        &source,
        "  first:\n    invoke: { tool: \"nika:write\", args: { path: \"./out/b.txt\", content: x } }\n",
    ]
    .concat();
    let (kept, _) = screened(&both).unwrap();
    assert_eq!(kept.tasks, ["read_a", "first"]);
    let outputs: Vec<(&str, &[(String, bool)])> = (kept.outputs.iter())
        .map(|output| (output.at.as_str(), output.writers.as_slice()))
        .collect();
    assert_eq!(
        outputs,
        [("out/b.txt", [("first".to_owned(), false)].as_slice())]
    );
}

/// A program that calls `error` is a guard, and one that only names the word is not.
#[test]
fn a_jq_program_that_calls_error_is_a_guard() {
    for program in [
        "error",
        "if . then . else error end",
        r#"if any(.[]; .id == "") then error("no id") else . end"#,
        r#".total // error("no total")"#,
        "def stop: error(.message); stop",
        r#""an error (\(error(\"x\")))""#,
    ] {
        assert!(calls_error(program), "{program}");
    }
    for program in [
        ".error",
        ".errors | length",
        r#"map(select(.level == "error"))"#,
        "{error: .message}",
        "[.[] | $error]",
        "def on_error: 1; on_error",
        "map(.amount | tonumber)",
    ] {
        assert!(!calls_error(program), "{program}");
    }
}

/// An input of the workflow is read by a field, by brackets or whole, inside a `${{ }}` only.
#[test]
fn an_input_is_read_inside_an_expression_however_it_is_spelled() {
    for text in [
        "day: \"${{ inputs.day }}\"",
        "day: \"${{ inputs['day'] }}\"",
        "day: \"${{inputs[\\\"day\\\"]}}\"",
        "all: \"${{ inputs }}\"",
        "when: \"${{ size(with.rows) > inputs.least }}\"",
        "day: \"${{ {'a': {'day': inputs.day}} }}\"",
        "say: \"${{ with.rows }} since ${{ inputs.day }}\"",
    ] {
        assert!(reads_input(text), "{text}");
    }
    for text in [
        "message: \"Reading the inputs. Please wait.\"",
        "rows: \"${{ with.inputs }}\"",
        "rows: \"${{ with['inputs'] }}\"",
        "rows: \"${{ with.inputs_read }}\"",
        "say: \"${{ with.rows }} are the inputs\"",
    ] {
        assert!(!reads_input(text), "{text}");
    }
}

#[test]
fn a_file_with_no_value_in_it_is_blank() {
    for text in [
        "",
        " \n",
        "[]",
        "{}",
        "null",
        r#"{"orders": [], "note": ""}"#,
        r#"[{"id": null}]"#,
    ] {
        assert!(blank(&json!(text)), "{text}");
    }
    assert!(blank(&json!([])) && blank(&json!([{"due": ""}])));
    for text in ["0", "false", "one", r#"[{"id": 1}]"#, "[{\"id\""] {
        assert!(!blank(&json!(text)), "{text}");
    }
}

/// The value a jq failure quotes, and the lines that hold it whole.
#[test]
fn the_value_a_failure_quotes_is_looked_for_whole() {
    for (said, value) in [
        (r#"cannot parse "N/A" as JSON: byte offset 0"#, Some("N/A")),
        (r#"cannot calculate "120.50" + 1"#, Some("120.50")),
        (r#"cannot index 80 with "customer""#, Some("80")),
        (r#"cannot parse "" as JSON: unexpected end"#, None),
        (r#"cannot index [{"id":1}] with "status""#, None),
        (r#"cannot use "cut…here" (900 characters"#, Some("cut…here")),
        (r#"cannot use "cut here"#, None),
        ("the program emitted NO value", None),
    ] {
        assert_eq!(quoted(said).as_deref(), value, "{said}");
    }
    assert!(holds_value("A-2,N/A,2020", "N/A") && holds_value("80", "80"));
    assert!(!holds_value("A-2,180,x", "80") && !holds_value("80é", "80"));
}

/// jq names a value only a file with data can hold, or one that an empty file explains.
#[test]
fn a_failure_names_data_or_what_an_empty_file_gives() {
    let long = format!(r#"cannot index [{{"id":"{}…"#, "A".repeat(180));
    let cut = |end: &str| format!("{long}{end} (900 characters in full)");
    for said in [
        r#"cannot index [{"id":"A-1"}] with "status""#.to_owned(),
        r#"cannot calculate "12" + 1"#.to_owned(),
        r#"cannot use {"a":1} as string"#.to_owned(),
        r#"cannot parse "N/A" as JSON: byte offset 0"#.to_owned(),
        cut(r#""}] with "status""#),
    ] {
        assert!(names_data(&said, &json!("[]")), "{said}");
    }
    for said in [
        "cannot calculate null / 0".to_owned(),
        "cannot calculate 0 / 0".to_owned(),
        "cannot use null as string".to_owned(),
        r#"cannot parse "" as JSON: unexpected end"#.to_owned(),
        r#"cannot index [{"id":""}] with "status""#.to_owned(),
        r#"cannot calculate [{"id":"A-1"}] - null"#.to_owned(),
        r#"cannot calculate "a b" + {}"#.to_owned(),
        "cannot parse as one number".to_owned(),
        "split input and separator must be strings".to_owned(),
        "the program emitted NO value".to_owned(),
        cut(r#""}] - null"#),
    ] {
        assert!(!names_data(&said, &json!("[]")), "{said}");
    }
    // A table's header is text, and no data.
    let header = json!("id,amount\n");
    assert!(!names_data(r#"cannot parse "amount" as JSON"#, &header));
    assert!(names_data(r#"cannot parse "N/A" as JSON"#, &header));
}

/// jq quotes the text a program gives to `error`, and never what it says itself.
#[test]
fn a_failure_of_jq_is_told_from_the_stop_a_program_wrote() {
    let told =
        |said: &str| format!("tool `nika:jq` reported an error: NIKA-BUILTIN-JQ-001 · {said}");
    for own in [
        r#"jq runtime error: cannot index [1] with "status""#,
        "`input` is a string containing a JSON array; pass the parsed value.",
    ] {
        assert!(jq_cannot(&told(own)), "{own}");
    }
    for written in [
        r#"jq runtime error: "cannot index the orders""#,
        r#"jq runtime error: {"cannot ":1}"#,
        "jq runtime error: null",
        r#"jq runtime error: "NIKA-BUILTIN-JQ-001 · jq runtime error: cannot index""#,
        "the program emitted NO value",
    ] {
        assert!(!jq_cannot(&told(written)), "{written}");
    }
    assert!(!jq_cannot("An invoice is unpaid."));
}

/// The first refusal of the candidate, in its order, is the one it always had: a part is
/// considered only when every refusal is of a denied effect.
#[test]
fn another_refusal_leaves_no_part_and_the_first_one_stands() {
    let away =
        "  away:\n    invoke: { tool: \"nika:write\", args: { path: \"/tmp/a\", content: x } }\n";
    let absent = "  b:\n    invoke: { tool: \"nika:read\", args: { path: \"./in/b.txt\" } }\n";
    for (tasks, refusal) in [
        ([READ, ASK, away], Refusal::Effect),
        ([READ, away, ASK], Refusal::Confinement),
        ([READ, ASK, absent], Refusal::Effect),
        ([READ, absent, ASK], Refusal::Effect),
    ] {
        let refused = screened(&tasks.concat()).unwrap_err();
        assert_eq!(refused.refusal, refusal, "{}", refused.reason);
    }
    let (kept, part) = screened(READ).unwrap();
    assert!(part.is_none(), "nothing is denied: no part");
    assert_eq!(kept.tasks, ["read_a"]);
}

/// Every task is met once, from the nearest task it was reached from, a cycle included.
#[test]
fn a_task_is_reached_once_from_the_nearest() {
    let links = [(0, 1), (1, 2), (3, 2), (2, 1), (2, 4)];
    assert_eq!(
        reached(&links, [0, 3].into_iter()),
        [(0, 0), (3, 3), (1, 0), (2, 3), (4, 3)]
    );
    assert_eq!(reached(&links, std::iter::once(4)), [(4, 4)]);
}
