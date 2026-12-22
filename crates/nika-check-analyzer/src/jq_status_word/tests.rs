// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `jq-status-word` · a record's `.status` compared with a word it never
//! holds, and every program the hint must leave alone.

use super::*;
use nika_schema::parser::{ParseMode, parse};
use nika_schema::source::FileId;

/// The `jq-status-word` hints of a workflow: the task and the advice.
fn status_hints(yaml: &str) -> Vec<(String, String)> {
    let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("the workflow parses");
    wf.tasks
        .iter()
        .flat_map(|task| {
            let id = task.value.id.value.clone();
            (jq_status_word_advice(&wf, &task.value).into_iter())
                .map(move |advice| (id.clone(), advice))
        })
        .collect()
}

/// A report over the run's records, read through a `with:` binding, with
/// `expr` as its jq program: the shape the defect was measured on.
fn report(expr: &str) -> String {
    format!(
        "nika: w\npermits: {{ tools: [\"nika:jq\", \"nika:inspect\"] }}\ntasks:\n  records:\n    invoke: {{ tool: \"nika:inspect\", args: {{ view: records }} }}\n  failed:\n    with: {{ r: \"${{{{ tasks.records.output }}}}\" }}\n    invoke: {{ tool: \"nika:jq\", args: {{ input: \"${{{{ with.r }}}}\", expression: {expr:?} }} }}\n"
    )
}

/// The words the hint names on `expr` over the records: (written, status).
fn named(expr: &str) -> Vec<(String, String)> {
    let found = miscompared(expr, || {});
    // The door agrees with the judge: one hint for each word, on the task.
    let hints = status_hints(&report(expr));
    assert_eq!(hints.len(), found.len(), "{expr}: {hints:?}");
    assert!(hints.iter().all(|(task, _)| task == "failed"), "{hints:?}");
    found
        .into_iter()
        .map(|(word, status)| (word.to_owned(), status.to_owned()))
        .collect()
}

/// A program and the words the hint must name on it.
type Row<'a> = (&'a str, &'a [(&'a str, &'a str)]);

/// Every row whose words are not the wanted ones, so one run names them all.
fn wrong<'a>(rows: &[Row<'a>]) -> Vec<(&'a str, Vec<(String, String)>)> {
    rows.iter()
        .filter_map(|(expr, want)| {
            let want: Vec<(String, String)> = want
                .iter()
                .map(|(word, status)| ((*word).to_owned(), (*status).to_owned()))
                .collect();
            let got = named(expr);
            (got != want).then_some((*expr, got))
        })
        .collect()
}

/// Every row the hint speaks on, among rows that must stay silent.
fn spoken<'a>(rows: &[&'a str]) -> Vec<(&'a str, Vec<(String, String)>)> {
    rows.iter()
        .filter_map(|expr| {
            let got = named(expr);
            (!got.is_empty()).then_some((*expr, got))
        })
        .collect()
}

/// Measured on 0.125.2: a report built on the records with
/// `select(.status == "failed")` counted 0 on a run whose task had failed.
/// The record says `failure`; the storyboard says `failed`. The whole
/// advice is pinned, word for word.
#[test]
fn the_measured_report_is_told_the_record_word() {
    let expr = r#"[.tasks[] | select(.status == "failed")] | length"#;
    assert_eq!(
        status_hints(&report(expr)),
        [(
            "failed".to_owned(),
            "`nika:jq` on `failed` compares a record's `.status` with \"failed\", which is not \
             a status: `nika:inspect` (`view: records`) reports `failure` (the vocabulary is \
             success · failure · skipped · cancelled), so `==` never matches and `!=` always \
             holds. Write \"failure\""
                .to_owned()
        )]
    );
}

/// Each near miss is named with the status it stands for, in either order
/// of the comparison, with `==` or `!=`, wherever jq reads a comparison.
#[test]
fn a_near_miss_is_named_with_its_status() {
    let rows: &[Row<'_>] = &[
        (
            r#".tasks[] | select(.status == "failed")"#,
            &[("failed", "failure")],
        ),
        (
            r#".tasks[] | select(.status != "failed")"#,
            &[("failed", "failure")],
        ),
        (
            r#".tasks[] | select("failed" == .status)"#,
            &[("failed", "failure")],
        ),
        (
            r#".tasks | map(.status == "succeeded") | all"#,
            &[("succeeded", "success")],
        ),
        (r#".tasks[0].status == "ok""#, &[("ok", "success")]),
        (r#".tasks[] | .status == "skip""#, &[("skip", "skipped")]),
        (
            r#".tasks[] | select(.status == "canceled") | .id"#,
            &[("canceled", "cancelled")],
        ),
        (
            r#".tasks[] | if .status == "error" then 1 else 0 end"#,
            &[("error", "failure")],
        ),
        (
            r#".tasks[] | select(.status? == "fail")"#,
            &[("fail", "failure")],
        ),
        (
            r#".tasks[] as $t | $t.status == "done""#,
            &[("done", "success")],
        ),
        (
            r#"$tasks | map(select(.status=="completed"))"#,
            &[("completed", "success")],
        ),
        (
            r#".. | .status? == "successful""#,
            &[("successful", "success")],
        ),
        (
            r#".tasks[] | select(.status == "cancel")"#,
            &[("cancel", "cancelled")],
        ),
        // a status word in another case never matches either
        (
            r#".tasks[] | select(.status == "Failure")"#,
            &[("Failure", "failure")],
        ),
        (
            r#".tasks[] | select(.status == "FAILED")"#,
            &[("FAILED", "failure")],
        ),
        // each word once, in the order read
        (
            r#".tasks[] | select(.status == "failed" or .status == "error" or .status == "failed")"#,
            &[("failed", "failure"), ("error", "failure")],
        ),
        (
            r#"{bad: [.tasks[] | select(.status == "failed")], good: [.tasks[] | select(.status == "ok")]}"#,
            &[("failed", "failure"), ("ok", "success")],
        ),
        // code inside a string's interpolation is code
        (
            r#""bad: \(.tasks | map(select(.status == "failed")) | length)""#,
            &[("failed", "failure")],
        ),
        // `//` and `and` end a comparison as a pipe does
        (
            r#".tasks[0] | .status == "failed" // false"#,
            &[("failed", "failure")],
        ),
        (
            r#".tasks[0] | .id == "a" and .status == "failed""#,
            &[("failed", "failure")],
        ),
        // a comment between the tokens is no code
        (
            ".tasks[] | select(.status # the outcome\n == \"failed\")",
            &[("failed", "failure")],
        ),
        // the records themselves as the input, and a path through every one
        (
            r#".[] | select(.status == "failed")"#,
            &[("failed", "failure")],
        ),
        (r#".tasks[].status == "failed""#, &[("failed", "failure")]),
    ];
    assert_eq!(wrong(rows), Vec::new());
}

/// The right word, another field, another comparison: nothing to say.
#[test]
fn a_correct_comparison_is_silent() {
    let rows: &[&str] = &[
        // the vocabulary's own words
        r#".tasks[] | select(.status == "failure")"#,
        r#".tasks[] | select(.status != "success")"#,
        r#".tasks[] | select(.status == "skipped" or .status == "cancelled")"#,
        // another field, or a path that goes on past `.status`
        r#".tasks[] | select(.state == "failed")"#,
        r#".tasks[] | select(.id == "failed")"#,
        r#".tasks[] | select(.status.word == "failed")"#,
        r#".tasks[] | select(.status[0] == "failed")"#,
        r#".view == "failed""#,
        // a word that is no known near miss
        r#".tasks[] | select(.status == "running")"#,
        r#".tasks[] | select(.status == "pending")"#,
        // a misspelled status is no known near miss either
        concat!(r#".tasks[] | select(.status == "suc"#, r#"es")"#),
        r#".tasks[] | select(.status == "")"#,
        // not an equality
        r#".tasks[] | select(.status < "failed")"#,
        r#".tasks[] | select(.status | test("failed"))"#,
        // the operand is more than the path, or more than the word
        r#".tasks[] | select(.id + .status == "failed")"#,
        r#".tasks[] | select(.status == "fail" + "ed")"#,
        r#".tasks[] | select(.status + "" == "failed")"#,
        r#".tasks[] | select((.status | ascii_downcase) == "failed")"#,
        r#".tasks[] | select(.status | ascii_downcase == "failed")"#,
        ".tasks[] | select(.status == .other)",
        r#".tasks[] | select(.status == "failed" == true)"#,
    ];
    assert_eq!(spoken(rows), Vec::new());
}

/// Not judged, and silent: a status compared through a group, a bound name,
/// a piped `.`, a format or a membership test. Each of these programs is
/// wrong; the hint reads only a `.status` path set against one plain string.
#[test]
fn a_comparison_the_hint_does_not_read_is_silent() {
    let rows: &[&str] = &[
        r#".tasks[] | select((.status) == "failed")"#,
        r#".tasks[] | select(.status == ("failed"))"#,
        r#".tasks[] | .status as $s | select($s == "failed")"#,
        r#".tasks[] | select(.status | . == "failed")"#,
        r#".tasks[] | select(.status == @text "failed")"#,
        r#".tasks[] | select(.status | IN("failed", "error"))"#,
        r#".tasks[] | select(.status == "failed" as $w | $w)"#,
        r#".tasks[] | select(.["status"] == "failed")"#,
    ];
    assert_eq!(spoken(rows), Vec::new());
}

/// A string is no code, an interpolated string is no plain word, and a
/// comment is no code.
#[test]
fn a_string_or_a_comment_is_no_comparison() {
    let rows: &[&str] = &[
        r#".tasks | length | "status == failed""#,
        r#"".status == \"failed\"""#,
        r#".tasks[] | select(.status == "fail\("ed")")"#,
        r#".tasks[] | select(.status == "\(.id)")"#,
        // an escape spells the word, and the hint reads no escape
        concat!(r#".tasks[] | select(.status == "fail\u"#, r#"0065d")"#),
        ".tasks | length # select(.status == \"failed\")",
        ".tasks # .status == \"failed\" \\\n| select(.status == \"failed\")\n| length",
    ];
    assert_eq!(spoken(rows), Vec::new());
}

/// A program that writes a `status` of its own, or reads a value that is
/// no record, may compare its own words: the hint stays silent on all of it.
#[test]
fn a_program_that_may_hold_its_own_status_is_silent() {
    let rows: &[&str] = &[
        // it builds an object with a `status` key
        r#".tasks | map({id, status: (if .status == "failure" then "failed" else "ok" end)}) | map(select(.status == "failed"))"#,
        r#".tasks | map({"status": "failed"}) | map(select(.status == "failed"))"#,
        r#".tasks[] | {("status"): "failed"} | select(.status == "failed")"#,
        r#"def status: "failed"; .tasks[] | select(.status == "failed")"#,
        r#".tasks[] | . as {status: $s} | select(.status == "failed")"#,
        r#""failed" as $status | .tasks[] | {$status} | select(.status == "failed")"#,
        // it assigns or updates
        r#".tasks | map(.status = "failed") | map(select(.status == "failed"))"#,
        r#".tasks | map(.status |= "failed") | map(select(.status == "failed"))"#,
        r#"(.tasks[] | select(.id == "a") | .status) = "failed" | .tasks[] | select(.status == "failed")"#,
        r#".tasks[] | setpath(["status"]; "failed") | select(.status == "failed")"#,
        // it rewrites values or entries
        r#".tasks | map(map_values(ascii_upcase)) | map(select(.status == "FAILED"))"#,
        r#"walk(if . == "failure" then "failed" else . end) | .tasks[] | select(.status == "failed")"#,
        r#".tasks | map(with_entries(.value |= tostring)) | map(select(.status == "failed"))"#,
        r#".tasks | map(to_entries | from_entries) | map(select(.status == "failed"))"#,
        // it reads a value from outside the records
        r#"env.REPORT | fromjson | select(.status == "failed")"#,
        r#"$ENV.REPORT | select(.status == "failed")"#,
        r#"input | select(.status == "failed")"#,
        r#"[inputs] | map(select(.status == "failed"))"#,
        r#"import "jobs" as $jobs; $jobs[] | select(.status == "failed")"#,
        r#"include "jobs"; jobs | select(.status == "failed")"#,
        // it builds an object from names
        r#".tasks[] | .id | capture("(?<status>[a-z]+)") | select(.status == "failed")"#,
        r#"fromstream(.tasks[] | tostream) | select(.status == "failed")"#,
        // it reads a task's own output, were a record to carry one
        r#".tasks[] | .output | select(.status == "failed")"#,
    ];
    assert_eq!(spoken(rows), Vec::new());
}

/// The hint reads a `.status` only on a record reached from the records
/// with no reshaping stage between them. After a stage that builds an
/// object, lists entries, merges, indexes by a key or matches, and inside
/// the replacement of a regex, `.` may be no record: the read is not
/// judged. A computed key or a definition puts the whole program in doubt.
#[test]
fn a_status_read_after_a_reshaping_stage_is_silent() {
    let rows: &[&str] = &[
        // the two programs a review found the hint firing on
        r#".tasks[0] | to_entries | map({(.key): (.value|tostring|ascii_upcase)}) | add | .status == "FAILURE""#,
        r#".tasks[] | .id | sub("(?<status>[a-z]+)"; if .status == "failed" then "x" else "y" end)"#,
        r#".tasks[] | .id | gsub("(?<status>[a-z]+)"; "\(.status == "failed")")"#,
        // an object is built before the read, even from the record's own
        r#".tasks | map({id, status}) | map(select(.status == "failed"))"#,
        r#".tasks[] | {id, state: .status} | select(.status == "failed")"#,
        r#"[.tasks[] | {id}] | map(select(.status == "failed"))"#,
        // a key that is computed or interpolated can be `status`
        r#".tasks[] | select(.status == "failed") | {(.id): .duration_ms}"#,
        r#".tasks[] | select(.status == "failed") | {"\(.id)": .duration_ms}"#,
        // entries, a merge, an index by a key, a match
        r#".tasks[0] | to_entries | map(select(.status == "failed"))"#,
        r#".tasks | add | .status == "failed""#,
        r#".tasks | add | select(.status == "failed")"#,
        r#"INDEX(.tasks[]; .id) | .status == "failed""#,
        r#".tasks[] | .id | match("a") | select(.status == "failed")"#,
        // one alternative of the stage before reshapes
        r#"({a: 1}, .tasks[0]) | .status == "failed""#,
        r#"{a: 1}, .tasks[0] | .status == "failed""#,
        r#".tasks[0] | if .id == "a" then to_entries else . end | .status == "failed""#,
        // the condition of an `if` reshapes: past a `|` in a branch, the
        // read is not judged
        r#"if (.tasks | map(.duration_ms) | add) > 60000 then .tasks | map(select(.status == "failed")) else [] end"#,
        r#".tasks[0] | (to_entries // .) | .status == "failed""#,
        // a name bound to a reshaped value, read or piped
        r#"(.tasks[0] | to_entries) as $e | $e[0].status == "failed""#,
        r#"(.tasks | add) as $m | $m.status == "failed""#,
        r#"(.tasks | add) as $m | $m | .status == "failed""#,
        r#".tasks[0] | to_entries | . as $e | $e[0].status == "failed""#,
        // a definition can hide any of these
        r#"def entries: to_entries; .tasks[] | select(.status == "failed")"#,
        // a path on what a reshaping filter puts out
        r#".tasks | add.status == "failed""#,
        r#".tasks[0] | to_entries[0].status == "failed""#,
        r#".tasks | (add).status == "failed""#,
        // one part of a filter's arguments reads what the part before made
        r#"any(.tasks[] | to_entries[]; .status == "failed")"#,
        r#"reduce .tasks[] as $t ({}; if $t.status == "failed" then . else . end)"#,
        // a filter whose argument reshapes, or reads such a name, is taken
        // to reshape: the hint does not know which filters hand `.` on
        r#".tasks | map(select(.duration_ms > 5) | {id, status}) | map(select(.status == "failed"))"#,
        r#"(.tasks | map(.duration_ms) | add) as $total | .tasks | map(select(.duration_ms > $total) | select(.status == "failed"))"#,
        // an object pattern is read as an object
        r#".tasks[] | . as {id: $i} | select(.status == "failed")"#,
        // a loop: the condition reads what the update made
        r#".tasks[0] | until(.status == "failed"; to_entries)"#,
        r#".tasks[0] | [recurse(.next)] | map(select(.status == "failed"))"#,
        // the body of a `catch` reads the error
        r#"try error(.tasks[0] | to_entries) catch (.[0].status == "failed")"#,
        r#".tasks[] | try error catch (.status == "failed")"#,
    ];
    assert_eq!(spoken(rows), Vec::new());
}

/// A reshaping stage beside the read, or after it, changes nothing of what
/// the read is on: the report shapes people write are still named.
#[test]
fn a_reshaping_stage_beside_or_after_the_read_is_still_named() {
    let failed: &[(&str, &str)] = &[("failed", "failure")];
    let rows: &[Row<'_>] = &[
        // the values of one object each read the object's own input
        (
            r#"{ failed: (.tasks | map(select(.status == "failed")) | length), total_ms: (.tasks | map(.duration_ms) | add) }"#,
            failed,
        ),
        (
            r#"{ total_ms: (.tasks | map(.duration_ms) | add), failed: (.tasks | map(select(.status == "failed")) | length) }"#,
            failed,
        ),
        (
            r#"{ total_ms: .tasks | map(.duration_ms) | add, failed: .tasks | map(select(.status == "failed")) | length }"#,
            failed,
        ),
        (
            r#".tasks | map({id, failed: (.status == "failed")})"#,
            failed,
        ),
        // the stage comes after the read
        (
            r#"[.tasks[] | select(.status == "failed") | {id, status}] | length"#,
            failed,
        ),
        (
            r#".tasks | map(select(.status == "failed")) | map(.duration_ms) | add"#,
            failed,
        ),
        // a bound total does not change what `.` is after it
        (
            r#"(.tasks | map(.duration_ms) | add) as $total | .tasks | map(select(.status == "failed")) | length"#,
            failed,
        ),
        // such a name read beside the status, in one comparison
        (
            r#"(.tasks | map(.duration_ms) | add) as $total | .tasks | map(select(.duration_ms > $total / 2 and .status == "failed"))"#,
            failed,
        ),
        // an index computed from a reshaped value is still an index
        (
            r#".tasks[.tasks | to_entries | length - 1].status == "failed""#,
            failed,
        ),
        // the condition of an `if` reshapes, and the branch reads the
        // status before any `|`
        (
            r#"if (.tasks | map(.duration_ms) | add) > 60000 then .tasks[0].status == "failed" else false end"#,
            failed,
        ),
        // each argument of a filter reads the filter's own input
        (r#"any(.tasks[]; .status == "failed")"#, failed),
        (
            r#"reduce .tasks[] as $t (0; if $t.status == "failed" then . + 1 else . end)"#,
            failed,
        ),
    ];
    assert_eq!(wrong(rows), Vec::new());
}

/// The hint reads a program only where its input is proven to be the
/// records: a `nika:jq` whose `input:` is the whole output of a
/// `nika:inspect` with `view: records`, a path under it, or one `with:`
/// binding of either, and an `extract:` binding on that inspect task.
#[test]
fn only_a_program_over_the_records_is_read() {
    let expr = r#"[.tasks[] | select(.status == "failed")] | length"#;
    let jq = |input: &str, with: &str, view: &str| {
        format!(
            "nika: w\npermits: {{ tools: [\"nika:jq\", \"nika:inspect\"] }}\ntasks:\n  records:\n    invoke: {{ tool: \"nika:inspect\", args: {{ view: {view} }} }}\n  page:\n    invoke: {{ tool: \"nika:jq\", args: {{ input: [{{ status: \"failed\" }}], expression: \".\" }} }}\n  failed:\n    with: {{ {with} }}\n    invoke: {{ tool: \"nika:jq\", args: {{ input: {input}, expression: {expr:?} }} }}\n"
        )
    };
    let records = r#"r: "${{ tasks.records.output }}""#;
    let hinted = |yaml: String| !status_hints(&yaml).is_empty();
    // read: the whole output, a path under it, bound or direct
    assert!(hinted(jq(r#""${{ with.r }}""#, records, "records")));
    assert!(hinted(jq(
        r#""${{ tasks.records.output }}""#,
        records,
        "records"
    )));
    assert!(hinted(jq(
        r#""${{ tasks.records.output.tasks }}""#,
        records,
        "records"
    )));
    assert!(hinted(jq(
        r#""${{ with.r }}""#,
        r#"r: "${{ tasks.records.output.tasks }}""#,
        "records"
    )));
    // not read: another view, another task's output, a value built around
    // the records, a task's own status, an unbound name, a literal
    assert!(!hinted(jq(r#""${{ with.r }}""#, records, "dag_info")));
    assert!(!hinted(jq(
        r#""${{ with.r }}""#,
        r#"r: "${{ tasks.page.output }}""#,
        "records"
    )));
    assert!(!hinted(jq(
        r#""${{ tasks.page.output }}""#,
        records,
        "records"
    )));
    assert!(!hinted(jq(
        r#"{ records: "${{ with.r }}", page: "${{ tasks.page.output }}" }"#,
        records,
        "records"
    )));
    assert!(!hinted(jq(
        r#""records: ${{ with.r }}""#,
        records,
        "records"
    )));
    assert!(!hinted(jq(
        r#""${{ with.r }}""#,
        r#"r: "${{ tasks.records.status }}""#,
        "records"
    )));
    assert!(!hinted(jq(r#""${{ with.other }}""#, records, "records")));
    assert!(!hinted(jq(r#"[{ status: "failed" }]"#, records, "records")));
    // not read: the records of a task that can recover to another value
    let recovering = "nika: w\npermits: { tools: [\"nika:jq\", \"nika:inspect\"] }\ntasks:\n  records:\n    on_error: { recover: { tasks: [{ status: \"failed\" }] } }\n    invoke: { tool: \"nika:inspect\", args: { view: records } }\n  failed:\n    with: { r: \"${{ tasks.records.output }}\" }\n    invoke: { tool: \"nika:jq\", args: { input: \"${{ with.r }}\", expression: '[.tasks[] | select(.status == \"failed\")] | length' } }\n";
    assert_eq!(status_hints(recovering), Vec::new());
}

/// An `extract:` binding on the inspect task reads its records too, and the
/// hint names the binding.
#[test]
fn an_extract_binding_on_the_records_is_read() {
    let yaml = "nika: w\npermits: { tools: [\"nika:inspect\"] }\ntasks:\n  records:\n    invoke: { tool: \"nika:inspect\", args: { view: records } }\n    extract:\n      bad: '[.tasks[] | select(.status == \"failed\")] | length'\n      good: '[.tasks[] | select(.status == \"success\")] | length'\n";
    assert_eq!(
        status_hints(yaml),
        [(
            "records".to_owned(),
            "the `extract:` binding `bad` on `records` compares a record's `.status` with \
             \"failed\", which is not a status: `nika:inspect` (`view: records`) reports \
             `failure` (the vocabulary is success · failure · skipped · cancelled), so `==` \
             never matches and `!=` always holds. Write \"failure\""
                .to_owned()
        )]
    );
    // The same binding on another view reads no record.
    assert_eq!(
        status_hints(&yaml.replace("view: records", "view: cost")),
        Vec::new()
    );
}

/// The near misses are words the vocabulary does not hold, each standing
/// for one that it does; the vocabulary is the one `when:` is judged on.
#[test]
fn the_near_misses_name_the_vocabulary() {
    for (miss, status) in NEAR_MISSES {
        assert!(
            crate::status_gate::STATUS_VOCAB.contains(status),
            "{miss} names {status}"
        );
        assert!(
            !crate::status_gate::STATUS_VOCAB.contains(miss),
            "{miss} is a status"
        );
        assert_eq!(status_for(miss), Some(*status));
        assert_eq!(*miss, miss.to_ascii_lowercase());
        assert!(miss.len() <= LONGEST_WORD, "{miss}");
    }
    for status in crate::status_gate::STATUS_VOCAB {
        assert_eq!(status_for(status), None, "{status} is the right word");
        assert_eq!(status_for(&status.to_ascii_uppercase()), Some(status));
        assert!(status.len() <= LONGEST_WORD, "{status}");
    }
    assert_eq!(status_for("running"), None);
    assert_eq!(status_for(&"failed".repeat(10_000)), None);
    // The teaching retypes the vocabulary: it is held to the constant.
    let taught = crate::hint_catalog::hint_help("jq-status-word").unwrap_or_default();
    let vocabulary = crate::status_gate::STATUS_VOCAB.join(" · ");
    assert!(taught.contains(&vocabulary), "{taught}");
}

/// `nika explain jq-status-word` teaches the slot `check` prints. The whole
/// row is pinned, word for word: a reworded teaching fails here.
#[test]
fn the_printed_slot_has_a_teaching() {
    assert_eq!(
        crate::hint_catalog::hint_help("jq-status-word"),
        Some(
            "a jq program over the records of `nika:inspect` (`view: records`) compares a \
             `.status` with a word the record never holds (`failed` · `succeeded` · `ok` · \
             `skip` · `canceled` · …). A record's status is one of success · failure · skipped \
             · cancelled, while the storyboard and the error lines say `failed`: `==` on such a \
             word never matches and `!=` always holds, so a report built on it drops every \
             failure without a word. Write the vocabulary's word. Read: a `nika:jq` whose \
             `input:` is that inspect task's output (or a path under it, directly or through \
             one `with:` binding) and an `extract:` binding on the inspect task, where one \
             side is a `.status` path and the other one plain string. Silent on any other \
             input, on a program that holds a `${{ }}` template, on a program that may hold \
             a `status` of its own (it writes or updates one, computes a key, defines or \
             loops a filter, rewrites entries, or reads a value from outside its input), \
             and on a `.status` read after a stage that reshapes the records (an object \
             built, `to_entries`, `add`, `INDEX`, a regex match or replacement). Advisory \
             (`is_clean` ignores it)"
        )
    );
}

/// A program the run's bound refuses is not read, and neither is one that
/// holds a template: jq reads what the template made of it, and that may
/// write a `status`.
#[test]
fn a_program_the_bound_refuses_or_a_template_builds_is_not_read() {
    let bare = r#".tasks[] | select(.status == "failed")"#;
    assert_eq!(status_hints(&report(bare)).len(), 1);
    let long = format!("{bare} # {}", "x".repeat(nika_cap::MAX_JQ_PROGRAM_BYTES));
    assert!(nika_cap::jq_program_bound(&long).is_err());
    assert_eq!(status_hints(&report(&long)), Vec::new());
    assert_eq!(status_hints(&report(&format!("{bare} | (1]"))), Vec::new());
    for templated in [
        format!("{bare} | .[:${{{{ const.k }}}}]"),
        r#".tasks | map(${{ const.shape }}) | map(select(.status == "failed"))"#.to_owned(),
        r#".tasks[] | select(.status == "failed") | "${{ const.label }}""#.to_owned(),
        r#".tasks[] | select(.status == "${{ inputs.word }}")"#.to_owned(),
    ] {
        assert_eq!(status_hints(&report(&templated)), Vec::new(), "{templated}");
    }
}

/// A program of a given shape, built from `n` repeats.
type Shape = fn(usize) -> String;

/// The work is counted, not timed: the judge reads the program through the
/// shared reader, which counts each byte it reads, and does no other work
/// that grows with the program.
#[test]
fn the_judge_reads_each_byte_a_bounded_number_of_times() {
    let count = |program: &str| {
        let mut ticks = 0_usize;
        let found = miscompared(program, || ticks += 1);
        (ticks, found.len())
    };
    let shapes: [(&str, Shape, usize); 7] = [
        (
            "comparisons of one word",
            |n| ".status == \"failed\" or ".repeat(n) + "1",
            1,
        ),
        (
            "comparisons in nested groups",
            |n| "(.status == \"ok\" | ".repeat(n) + "1" + &")".repeat(n),
            1,
        ),
        (
            "comparisons in nested interpolations",
            |n| "\"\\(.status != \"fail\" | ".repeat(n) + "1" + &")\"".repeat(n),
            1,
        ),
        (
            "indexes one in the other",
            |n| ".a[".repeat(n) + "0" + &"]".repeat(n) + ".status == \"skip\"",
            1,
        ),
        (
            "words in every case",
            |n| ".status == \"Failed\" or .status == \"FAILED\" or ".repeat(n) + "1",
            1,
        ),
        (
            "right words and other fields",
            |n| ".status == \"failure\" or .id == \"failed\" or ".repeat(n) + "1",
            0,
        ),
        (
            "closers that close nothing",
            |n| ") ] } .status == \"failed\" ".repeat(n),
            1,
        ),
    ];
    for (name, shape, words) in shapes {
        let mut last = 0_usize;
        for n in [50, 100, 200, 400, 800] {
            let program = shape(n);
            let (ticks, found) = count(&program);
            assert_eq!(found, words, "{name}, n={n}");
            assert!(
                ticks <= 3 * program.len() + 3,
                "{name}, n={n}: {ticks} ticks for {} bytes",
                program.len()
            );
            assert!(
                last == 0 || ticks <= 2 * last + 8,
                "{name}, n={n}: {ticks} ticks after {last}"
            );
            last = ticks;
        }
    }
    // A program in doubt is given up where the doubt is read.
    let doubted = "{status: 1} | ".to_owned() + &".status == \"failed\" or ".repeat(5_000);
    assert!(count(&doubted).0 < 64);
    // The largest program the bound admits by its length reads the same way.
    let full =
        ".status == \"failed\" # ".to_owned() + &"x".repeat(nika_cap::MAX_JQ_PROGRAM_BYTES - 22);
    assert_eq!(full.len(), nika_cap::MAX_JQ_PROGRAM_BYTES);
    assert!(count(&full).0 <= 3 * full.len() + 3);
}
