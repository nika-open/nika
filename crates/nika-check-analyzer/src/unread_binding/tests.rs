// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The unread-binding scan, judged through the real parser: each place a binding may be read from
//! keeps it silent, and nothing else does.

use super::*;
use nika_schema::parser::{ParseMode, parse};
use nika_schema::source::FileId;

fn rows_of(yaml: &str) -> Vec<(String, String)> {
    scan(&parse(yaml, FileId::new(0), ParseMode::Strict).expect("the workflow parses"))
}

/// A first task `up`, then the task `t` under test, whose body is `body`.
fn after_up(body: &str) -> String {
    format!(
        "nika: w\nmodel: mock/echo\ntasks:\n  up:\n    infer: {{ prompt: hi, max_tokens: 8 }}\n  \
         t:\n{body}"
    )
}

/// The reported case: the notes are bound, the prompt forgot them.
#[test]
fn a_binding_the_task_never_reads_is_named_with_the_way_to_read_it() {
    let rows = rows_of(&after_up(
        "    with:\n      notes: ${{ tasks.up.output }}\n    infer: { prompt: \"Summarize the \
         notes.\", max_tokens: 8 }\n",
    ));
    assert_eq!(
        rows,
        [(
            "t".to_owned(),
            "`with.notes` is never read by `t`; read it as `${{ with.notes }}`, or leave it if you \
             only want `t` to wait for `up`"
                .to_owned()
        )]
    );
}

/// Each place the language lets a task read a binding from, alone in its file.
#[test]
fn a_binding_read_anywhere_in_the_task_is_silent() {
    let with = "    with: { x: \"${{ tasks.up.output }}\" }\n";
    let done = "    invoke: { tool: \"nika:log\", args: { level: info, message: done } }\n";
    let agent = |field: &str| {
        format!("    agent:\n      prompt: go\n      max_tokens_total: 8\n      {field}\n")
    };
    let reads = [
        ("prompt", "    infer: { prompt: \"${{ with.x }}\", max_tokens: 8 }\n".to_owned()),
        ("system", "    infer: { prompt: go, system: \"${{ with.x }}\", max_tokens: 8 }\n".to_owned()),
        ("a deep path", "    infer: { prompt: \"${{ with.x.a[0].b }}\", max_tokens: 8 }\n".to_owned()),
        ("a quoted key", "    infer: { prompt: \"${{ with['x'] }}\", max_tokens: 8 }\n".to_owned()),
        ("infer vision", "    infer:\n      prompt: go\n      max_tokens: 8\n      vision: [ { source: url, url: \"${{ with.x }}\" } ]\n".to_owned()),
        ("a criterion", "    infer:\n      prompt: go\n      classify: { options: { a: \"${{ with.x }}\", b: other } }\n".to_owned()),
        ("exec argv", "    exec: { command: [\"echo\", \"${{ with.x }}\"] }\n".to_owned()),
        ("exec shell", "    exec: { shell: \"echo ${{ with.x }}\" }\n".to_owned()),
        ("exec stdin", "    exec: { command: [\"cat\"], stdin: \"${{ with.x }}\" }\n".to_owned()),
        ("exec env", "    exec: { command: [\"env\"], env: { A: \"${{ with.x }}\" } }\n".to_owned()),
        ("exec cwd", "    exec: { command: [\"ls\"], cwd: \"${{ with.x }}\" }\n".to_owned()),
        ("a nested argument", "    invoke: { tool: \"nika:jq\", args: { input: { a: [ { b: \"${{ with.x }}\" } ] }, expression: \".\" } }\n".to_owned()),
        ("a child's arguments", "    invoke: { workflow: \"./child.nika\", args: { a: { b: \"${{ with.x }}\" } } }\n".to_owned()),
        ("agent prompt", "    agent: { prompt: \"${{ with.x }}\", max_tokens_total: 8 }\n".to_owned()),
        ("agent system", agent("system: \"${{ with.x }}\"")),
        ("agent vision", agent("vision: [ { source: file, path: \"${{ with.x }}\" } ]")),
        ("agent images", agent("images: { save: \"./out/${{ with.x }}\" }")),
        ("when", format!("    when: ${{{{ with.x != null }}}}\n{done}")),
        ("for_each", format!("    for_each: {{ items: \"${{{{ with.x }}}}\" }}\n{done}")),
        ("a listed item", format!("    for_each: {{ items: [\"a\", \"${{{{ with.x }}}}\"] }}\n{done}")),
        ("recover", format!("    on_error: {{ recover: \"${{{{ with.x }}}}\" }}\n{done}")),
        ("recover, at its source", format!("    on_error: {{ recover: \"${{{{ tasks.up.output }}}}\" }}\n{done}")),
    ];
    for (place, body) in reads {
        let yaml = after_up(&format!("{with}{body}"));
        assert_eq!(rows_of(&yaml), [], "{place}: {yaml}");
    }
    // A fallback that reads something else of the same task is no read of the binding.
    let other = after_up(&format!(
        "{with}    on_error: {{ recover: \"${{{{ tasks.up.status }}}}\" }}\n{done}"
    ));
    assert_eq!(rows_of(&other).len(), 1, "{other}");
    // Beside a read, another binding of the same task is still named.
    let two = after_up(
        "    with: { x: \"${{ tasks.up.output }}\", y: 1 }\n    infer: { prompt: \"${{ with.x }}\", max_tokens: 8 }\n",
    );
    let rows = rows_of(&two);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].1.starts_with("`with.y` is never read"), "{rows:?}");
}

/// The advice says what the binding makes its task wait for, whatever the field it reads and
/// whatever else waits on the same producer: the binding is never offered for removal, since a
/// looser edge beside it would then admit more.
#[test]
fn the_advice_says_what_the_binding_waits_for_and_never_to_remove_it() {
    let done =
        "    invoke: { tool: \"nika:log\", args: { level: info, message: \"${{ with.ok }}\" } }\n";
    for (task, tail) in [
        (
            "with: { x: \"${{ tasks.up.output }}\" }",
            " to wait for `up`",
        ),
        (
            "with: { x: \"${{ tasks.up.status }}\" }",
            " to wait for `up`",
        ),
        (
            "with: { x: \"${{ tasks.up.error }}\" }",
            " to wait for `up`",
        ),
        (
            "with: { x: \"${{ tasks.up.output }}\", ok: \"${{ tasks.up.status }}\" }",
            " to wait for `up`",
        ),
        (
            "after: { up: terminal }\n    with: { x: \"${{ tasks.up.output }}\" }",
            " to wait for `up`",
        ),
        (
            "with: { x: \"${{ group.builds }}\" }",
            " to wait for the group `builds`",
        ),
        (
            "with: { x: { a: \"${{ tasks.up.output }} ${{ tasks.up.status }}\", b: \"${{ \
             tasks.other.output }}\" } }",
            " to wait for `up` and `other`",
        ),
        // Nothing to wait for: reading it is all there is to say.
        (
            "with: { x: \"${{ inputs.topic }}\" }",
            "read it as `${{ with.x }}`",
        ),
        ("with: { x: 3 }", "read it as `${{ with.x }}`"),
    ] {
        let rows = rows_of(&after_up(&format!("    {task}\n{done}")));
        assert_eq!(rows.len(), 1, "{task}: {rows:?}");
        let advice = &rows[0].1;
        assert!(
            advice.starts_with("`with.x` is never read by `t`; read it as `${{ with.x }}`")
                && advice.ends_with(tail),
            "{task}: {advice}"
        );
        for lost in ["remove", "replace", "drop", "after:"] {
            assert!(!advice.contains(lost), "{task}: {advice}");
        }
    }
}

/// A read one slip away that no binding has is the likely typo: it is named. A name another binding
/// has, or one that is far, is not.
#[test]
fn a_read_one_slip_away_is_named() {
    let advice = |with: &str, read: &str| {
        let rows = rows_of(&after_up(&format!(
            "    with: {{ report: \"${{{{ tasks.up.output }}}}\"{with} }}\n    infer: {{ prompt: \
             \"${{{{ with.{read} }}}}\", max_tokens: 8 }}\n"
        )));
        assert_eq!(rows.len(), 1, "{read}: {rows:?}");
        rows[0].1.clone()
    };
    assert_eq!(
        advice("", "reprot"),
        "`with.report` is never read by `t`, which reads `with.reprot`, a name no binding has; read \
         it as `${{ with.report }}`"
    );
    let plain = "`with.report` is never read by `t`; read it as `${{ with.report }}`, or leave it \
                 if you only want `t` to wait for `up`";
    assert_eq!(advice(", reports: 1", "reports"), plain, "another binding");
    assert_eq!(advice("", "total"), plain, "a far name");
}

/// Where the reads of the task cannot be listed, or another row already names the defect, the
/// scan claims nothing.
#[test]
fn a_task_whose_reads_are_unknown_is_silent() {
    let with = "    with: { x: \"${{ tasks.up.output }}\" }\n";
    for (why, body) in [
        (
            "with read whole",
            "    infer: { prompt: \"${{ with }}\", max_tokens: 8 }\n",
        ),
        (
            "with at a computed key",
            "    infer: { prompt: \"${{ with[inputs.k] }}\", max_tokens: 8 }\n",
        ),
        (
            "a text that does not parse",
            "    infer: { prompt: \"${{ with. }}\", max_tokens: 8 }\n",
        ),
        (
            "a lost brace",
            "    infer: { prompt: \"${ with.x }\", max_tokens: 8 }\n",
        ),
        (
            "a prompt in a file",
            "    infer: { prompt: { file: ./p.md }, max_tokens: 8 }\n",
        ),
        (
            "a mustache island",
            "    infer: { prompt: \"{{ x }}\", max_tokens: 8 }\n",
        ),
        (
            "a namespaced mustache island",
            "    infer: { prompt: \"{{ with.x }}\", max_tokens: 8 }\n",
        ),
        (
            "an expression of another tool",
            "    infer: { prompt: \"{{ $json.x }}\", max_tokens: 8 }\n",
        ),
    ] {
        let yaml = after_up(&format!("{with}{body}"));
        assert_eq!(rows_of(&yaml), [], "{why}");
    }
}
