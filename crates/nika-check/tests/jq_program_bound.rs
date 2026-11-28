// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used)]

//! A jq program is bounded before the recursive jq compiler reads it: past the bound, `check`
//! answers with a finding that says what to do, as the run refuses the same program.

use nika_schema::{FileId, ParseMode, parse};

/// What a refusal by length says to do.
const SHORTEN: &str =
    "move the literal list into `const:` or an input, or split the expression across tasks";

/// What a refusal by depth says to do.
const GROUP: &str = "group a long section in parentheses";

fn jq_task(expression: &str) -> String {
    format!(
        "nika: w\ntasks:\n  t:\n    invoke: {{ tool: \"nika:jq\", args: {{ input: {{ a: 1 }}, \
         expression: '{expression}' }} }}\n"
    )
}

fn extract(program: &str) -> String {
    format!(
        "nika: w\npermits: {{ exec: [\"echo\"] }}\ntasks:\n  t:\n    exec: {{ command: [\"echo\", \
         \"1\"] }}\n    extract:\n      x: '{program}'\n"
    )
}

/// `(code, message)` of every conformance finding.
fn findings(source: &str) -> Vec<(String, String)> {
    let workflow = parse(source, FileId::new(0), ParseMode::Strict).expect("valid YAML");
    nika_check::check(&workflow)
        .conformance
        .into_iter()
        .map(|finding| (finding.code, finding.message))
        .collect()
}

#[test]
fn a_jq_program_past_its_bound_is_a_finding_that_says_what_to_do() {
    for (name, source, says, what_to_do) in [
        (
            "100,000 prefix dashes",
            jq_task(&("-".repeat(100_000) + "1")),
            "the program is 100001 bytes, over the 65536-byte bound",
            SHORTEN,
        ),
        (
            "a deep try",
            jq_task(&("try ".repeat(1_000) + "1")),
            "the program's nesting depth exceeds 256 levels",
            GROUP,
        ),
        (
            "a deep extract binding",
            extract(&(". | ".repeat(300) + ".")),
            "`extract:` binding `x` in task `t` · jq program refused",
            GROUP,
        ),
    ] {
        let found = findings(&source);
        assert_eq!(
            found.len(),
            1,
            "{name}: a jq program past its bound is a finding that says what to do"
        );
        let (code, message) = &found[0];
        assert_eq!(
            code, "NIKA-VAR-005",
            "{name}: a jq program past its bound is a finding that says what to do"
        );
        assert!(
            message.contains(says) && message.contains(what_to_do),
            "{name}: a jq program past its bound is a finding that says what to do"
        );
        // The run refuses the program too, under its own code: the check names no code for it.
        assert!(
            message.contains("; the run refuses this program too, before jaq reads it")
                && !message.contains("the same way"),
            "{name}: a jq program past its bound is a finding that says what to do"
        );
    }
}

/// The scan reads strings and brackets as jaq's lexer does and stops at the first byte that
/// lexer refuses, before nesting the lexer would recurse on; a comma the body of a `label` or
/// `def` reads on through, and levels of left-nested chains, still count. Each is one finding
/// under the same code, and the check returns.
#[test]
fn what_jaqs_lexer_refuses_or_nests_past_the_bound_is_a_finding() {
    let parens = "(".repeat(60_000);
    let commas = "1,".repeat(30_000) + "1";
    let mut nest = String::from("1");
    for level in (0..60).rev() {
        nest = format!(
            "({nest}{})",
            ",1".repeat(250_usize.saturating_sub(2 * level))
        );
    }
    let deep = "the program's nesting depth exceeds 256 levels";
    for (program, says) in [
        (
            format!("\"\\(]\"{parens}"),
            "the program cannot be read at byte 3: expected a closing parenthesis, found ']'",
        ),
        (
            format!("\"\\(^\"{parens}"),
            "the program cannot be read at byte 3: expected a closing parenthesis, found '^'",
        ),
        (format!("\"\\(if)\"{parens}"), deep),
        (format!("{{a: label $x | {commas}}}"), deep),
        (format!("{{a: def f: {commas}; f}}"), deep),
        (nest, deep),
    ] {
        for source in [jq_task(&program), extract(&program)] {
            let found = findings(&source);
            assert_eq!(
                found.len(),
                1,
                "{says}: what jaqs lexer refuses or nests past the bound is a finding"
            );
            let (code, message) = &found[0];
            assert_eq!(
                code, "NIKA-VAR-005",
                "what jaqs lexer refuses or nests past the bound is a finding"
            );
            assert!(
                message.contains(says),
                "{says}: what jaqs lexer refuses or nests past the bound is a finding"
            );
        }
    }
}

/// A long program written in groups stays shallow: each group counts once, as deep as it is.
/// The check compiles it, so its tree is kept about a hundred levels deep for a debug stack.
#[test]
fn a_long_grouped_program_just_under_the_bound_checks_clean() {
    let inner = format!("({})", ["1"; 25].join(","));
    let middle = format!("({})", [inner.as_str(); 25].join(","));
    let mut program = String::from("[");
    while program.len() + middle.len() + 16 < nika_cap::MAX_JQ_PROGRAM_BYTES {
        if program.len() > 1 {
            program.push(',');
        }
        program.push_str(&middle);
    }
    program.push_str("] | length");
    assert!(program.len() <= nika_cap::MAX_JQ_PROGRAM_BYTES);
    assert!(program.len() > nika_cap::MAX_JQ_PROGRAM_BYTES - 2 * middle.len());
    assert!(
        findings(&jq_task(&program)) == Vec::new(),
        "a long grouped program just under the bound checks clean"
    );
    assert!(
        findings(&extract(".a // 1")) == Vec::new(),
        "a long grouped program just under the bound checks clean"
    );
}

/// A binding that holds a template is refused for that, and the bound does not read it again:
/// the `${{` jaq's lexer would refuse is the same defect, so it stays one finding.
#[test]
fn a_binding_that_holds_a_template_is_one_finding() {
    let source = "nika: w\nconst: { key: name }\npermits: { exec: [\"echo\"] }\ntasks:\n  t:\n    \
                  exec: { command: [\"echo\", \"1\"] }\n    extract:\n      x: '.items[0].${{ \
                  const.key }}'\n";
    let found = findings(source);
    assert_eq!(
        found.len(),
        1,
        "a binding that holds a template is one finding"
    );
    let (code, message) = &found[0];
    assert_eq!(
        code, "NIKA-VAR-005",
        "a binding that holds a template is one finding"
    );
    assert!(
        message.contains("contains a template"),
        "a binding that holds a template is one finding"
    );
}
