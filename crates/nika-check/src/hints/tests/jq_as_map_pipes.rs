// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `jq-as-map` · a map that a stage pipes into maps what that stage built.

use super::*;

fn fires(expr: &str) -> bool {
    let yaml = format!(
        "nika: w\npermits: {{ tools: [\"nika:jq\"] }}\ntasks:\n  score:\n    invoke: {{ tool: nika:jq, args: {{ input: [], expression: {expr:?} }} }}\n"
    );
    hints_of(&yaml).iter().any(|x| x.kind == "jq-as-map")
}

/// Measured on 0.125.2 with a local manga-reader import workflow: the
/// expression below (names changed) binds `.` only inside a `def` body and
/// in an array body, and its one map is piped from `.guide | split("\n")`,
/// the array it maps. `[jq-as-map]` fired, and the result was correct.
#[test]
fn jq_as_map_reads_what_a_stage_pipes_into() {
    let measured = r#".after as $n | .before as $o
        | [$n.arcs[] | . as $a | {id: $a.id}] as $arcs
        | def line: . as $l | reduce $arcs[] as $a ($l; sub($a.id; "x"));
        {home: (.home | sub("[0-9]+"; "\($n.total)")),
         guide: (.guide | split("\n") | map(line) | join("\n"))}"#;
    let cases: &[(&str, bool)] = &[
        (measured, false),
        // a longer pipeline, a bound name without brackets, a reduce
        (
            r#". as $in | {a: $in.x, b: (.y | split("\n") | map(ascii_upcase))}"#,
            false,
        ),
        (". as $c | $c | map(.n)", false),
        (". as $c | reduce .[] as $x ([]; . + [$x]) | map(.n)", false),
        // a `def` body ends at its `;`, and so does the binding inside it
        ("def f: . as $l | $l; map(f)", false),
        ("if . as $c | length > 0 then map(.n) else [] end", false),
        // still bare: the pipe of a binding or a label hands its value on,
        // a construct or a branch starts a new pipeline, and a `def` opened
        // inside the scope closes at its own `;`
        (". as $c | .x as $y | map(.n)", true),
        (". as $c | label $out | map(.n)", true),
        (". as $c | .[0] | {v: map(.n)}", true),
        (
            ". as $c | if .a | length > 0 then map(.n) else [] end",
            true,
        ),
        (". as $c | def f: 1; map(f)", true),
        // a keyword inside a name closes nothing
        (". as $c | .send, map(.n)", true),
    ];
    for (expr, want_hint) in cases {
        assert_eq!(
            fires(expr),
            *want_hint,
            "shape `{expr}`: want_hint={want_hint}"
        );
    }
}
