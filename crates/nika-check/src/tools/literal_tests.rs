// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A literal argument the run always refuses is refused by the check, under the run's code
//! (#2428 · #2433 · #2438). The judge's own tables are held to the builtins in `nika-builtin`'s
//! `literal_parity_tests`; here is what a person reads.

use nika_schema::parser::{ParseMode, parse};
use nika_schema::source::FileId;

/// The `ARGS` findings of a one-task file, as `(code, message)`.
fn findings(tool: &str, args: &str) -> Vec<(String, String)> {
    let yaml = format!(
        "nika: w\ninputs:\n  x: {{ type: string }}\npermits: {{ tools: [\"{tool}\"], net: {{ http: [\"x.test\"] }}, fs: {{ read: [\"./**\"] }} }}\ntasks:\n  t:\n    invoke: {{ tool: \"{tool}\", args: {args} }}\n"
    );
    let wf = parse(&yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
    let report = crate::check(&wf);
    let rows: Vec<_> = (report.findings.iter())
        .filter(|f| f.gate == "ARGS")
        .map(|f| (f.code.clone().unwrap_or_default(), f.message.clone()))
        .collect();
    assert_eq!(
        rows.is_empty(),
        report.is_clean(),
        "{args}: {:?}",
        report.findings
    );
    assert!(
        crate::typed_renames(&report).is_empty(),
        "a value is never a key rename"
    );
    rows
}

#[test]
fn a_condition_written_without_its_template_says_how_to_write_it() {
    assert_eq!(
        findings("nika:assert", r#"{ condition: "1 == 1", message: "no" }"#),
        [(
            "NIKA-BUILTIN-ASSERT-001".to_owned(),
            "`nika:assert` `condition: 1 == 1` — the run refuses it: it is text, never a boolean: \
             write `condition: ${{ 1 == 1 }}` (task `t`)"
                .to_owned()
        )]
    );
    assert_eq!(findings("nika:assert", "{ condition: true }"), []);
    assert_eq!(
        findings("nika:assert", r#"{ condition: "${{ inputs.x == 'a' }}" }"#),
        []
    );
}

#[test]
fn each_literal_is_refused_once_under_the_code_of_the_run() {
    for (tool, args, code, says) in [
        (
            "nika:convert",
            "{ input: a, from: xml, to: json }",
            "NIKA-BUILTIN-CONVERT-002",
            "json · yaml · toml · csv",
        ),
        (
            "nika:date",
            "{ op: ad, base: x }",
            "NIKA-BUILTIN-DATE-001",
            "did you mean `add`?",
        ),
        (
            "nika:date",
            "{ op: format, input: \"2026-01-31T09:00:00Z\" }",
            "NIKA-BUILTIN-DATE-001",
            "it needs `format:`",
        ),
        // A date with no time has its own finding, which writes the instant.
        (
            "nika:date",
            "{ op: format, input: \"2026-02-30\", format: \"%Y\" }",
            "NIKA-BUILTIN-DATE-001",
            "`2026-02-30T00:00:00Z`",
        ),
        (
            "nika:fetch",
            "{ url: \"x.test/page\" }",
            "NIKA-BUILTIN-FETCH-001",
            "names no scheme",
        ),
        (
            "nika:fetch",
            "{ url: \"ftp://x.test/page\" }",
            "NIKA-SEC-005",
            "not `ftp`",
        ),
        (
            "nika:grep",
            "{ pattern: \"(a\", path: \".\" }",
            "NIKA-BUILTIN-GREP-001",
            "unclosed group",
        ),
        (
            "nika:glob",
            "{ pattern: \"a[*.md\" }",
            "NIKA-BUILTIN-GLOB-001",
            "unclosed character class",
        ),
        (
            "nika:wait",
            "{ duration: \"5 parsecs\" }",
            "NIKA-BUILTIN-WAIT-001",
            "`30s`",
        ),
    ] {
        let rows = findings(tool, args);
        let [(found, message)] = rows.as_slice() else {
            panic!("{tool} {args}: one finding, not {rows:?}");
        };
        assert_eq!(found, code, "{message}");
        assert!(message.contains(says), "{message}");
    }
}

/// A long value is quoted by its start: the cause stays readable after it.
#[test]
fn a_long_value_is_quoted_by_its_start() {
    let long = "a".repeat(400);
    let args = format!(r#"{{ pattern: "[{long}" }}"#);
    let rows = findings("nika:glob", &args);
    let [(code, message)] = rows.as_slice() else {
        panic!("one finding, not {rows:?}");
    };
    assert_eq!(code, "NIKA-BUILTIN-GLOB-001");
    assert!(message.contains("aaa…` — the run refuses it"), "{message}");
    assert!(message.contains("unclosed character class"), "{message}");
    assert!(message.len() < 400, "{message}");
}

/// The language's conformance suite places this refusal at run
/// (`verbs/builtin-validate-bad-schema`): the check stays silent on it.
#[test]
fn a_schema_that_is_none_is_left_to_the_run() {
    let args = "{ data: { a: 1 }, schema: { type: not_a_type } }";
    assert_eq!(findings("nika:validate", args), []);
}
