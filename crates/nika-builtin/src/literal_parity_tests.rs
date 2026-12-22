// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `nika check` and the run judge a literal argument alike (#2428 · #2433 · #2438): what the check
//! refuses, the builtin refuses under the same code, and what the builtin runs, the check admits.

use nika_check_analyzer::literal_args::refused_literals;
use nika_fs::TokioFs;
use nika_kernel_mock::{MockClock, MockFs, MockHttp};
use serde_json::{Value, json};

use crate::permits::FsBoundary;
use crate::{Args, BuiltinFailure, NullEmitter};

fn parsed(args: &str) -> Value {
    serde_json::from_str(args).expect("a call in JSON")
}

fn object(args: &Value) -> Args {
    args.as_object().cloned().expect("an object")
}

/// The builtin itself. A pattern is read by the real file system, a request by a transport that
/// answers a page.
async fn run(tool: &str, args: &Value) -> Result<Value, BuiltinFailure> {
    let args = object(args);
    let clock = MockClock::new();
    let files = MockFs::new().with_file("a.txt", "one\n");
    let open = FsBoundary::unbounded();
    match tool {
        "nika:assert" => crate::core_tools::assert(&args),
        "nika:convert" => crate::data::convert(&args),
        "nika:date" => crate::date::date(&clock, &args),
        "nika:emit" => crate::core_tools::emit(&NullEmitter, &args),
        "nika:fetch" => {
            let http = MockHttp::new().enqueue_ok(200, b"ok".to_vec());
            crate::net::fetch(&http, &files, &open, &args).await
        }
        "nika:glob" => {
            (crate::file::glob_reported(&TokioFs, &open, &args).await).map(|globbed| globbed.paths)
        }
        "nika:grep" => {
            (crate::file::grep_reported(&files, &open, &args).await).map(|grepped| grepped.hits)
        }
        "nika:uuid" => crate::date::uuid(&args),
        "nika:validate" => crate::data::validate(&args),
        "nika:wait" => crate::core_tools::wait(&clock, &args).await,
        "nika:write" => crate::file::write(&files, &args).await,
        other => panic!("`{other}` is judged by the check: run it here"),
    }
}

/// The tool, the argument the check names, and the call.
const REFUSED: &[(&str, &str, &str)] = &[
    ("nika:assert", "condition", r#"{"condition": "1 == 1"}"#),
    ("nika:assert", "condition", r#"{"condition": "true"}"#),
    ("nika:assert", "condition", r#"{"condition": 1}"#),
    (
        "nika:convert",
        "to",
        r#"{"input": "{}", "from": "json", "to": "json"}"#,
    ),
    (
        "nika:convert",
        "to",
        r#"{"input": "{}", "from": "json", "to": "xls"}"#,
    ),
    (
        "nika:convert",
        "from",
        r#"{"input": "a", "from": "xml", "to": "json"}"#,
    ),
    (
        "nika:convert",
        "from",
        r#"{"input": "a", "from": 5, "to": "json"}"#,
    ),
    (
        "nika:convert",
        "has_header",
        r#"{"input": "a", "from": "csv", "to": "json", "has_header": "no"}"#,
    ),
    ("nika:date", "op", r#"{"op": "nowish"}"#),
    ("nika:date", "op", r#"{"op": "add", "duration": "P1D"}"#),
    (
        "nika:date",
        "op",
        r#"{"op": "format", "input": "2026-01-31T09:00:00Z"}"#,
    ),
    ("nika:date", "op", r#"{"op": "parse", "input": "2026"}"#),
    (
        "nika:date",
        "op",
        r#"{"op": "diff", "start": "2026-01-31T09:00:00Z"}"#,
    ),
    (
        "nika:date",
        "duration",
        r#"{"op": "add", "base": "2026-01-31T09:00:00Z", "duration": "3 dayz"}"#,
    ),
    (
        "nika:date",
        "duration",
        r#"{"op": "subtract", "base": "2026-01-31T09:00:00Z", "duration": ""}"#,
    ),
    (
        "nika:date",
        "base",
        r#"{"op": "add", "base": "2026-02-30T00:00:00Z", "duration": "P1D"}"#,
    ),
    (
        "nika:date",
        "input",
        r#"{"op": "format", "input": "tomorrow", "format": "%Y"}"#,
    ),
    (
        "nika:date",
        "input",
        r#"{"op": "format", "input": 5, "format": "%Y"}"#,
    ),
    (
        "nika:date",
        "format",
        r#"{"op": "format", "input": "2026-01-31T09:00:00Z", "format": "%Y %"}"#,
    ),
    (
        "nika:date",
        "unit",
        r#"{"op": "diff", "start": "2026-01-31T09:00:00Z", "end": "2026-01-31T09:00:00Z", "unit": "fortnights"}"#,
    ),
    (
        "nika:emit",
        "event_type",
        r#"{"event_type": "Order Created"}"#,
    ),
    ("nika:emit", "event_type", r#"{"event_type": 3}"#),
    (
        "nika:fetch",
        "method",
        r#"{"url": "https://x.test/", "method": "OPTIONS"}"#,
    ),
    (
        "nika:fetch",
        "headers.X-A",
        r#"{"url": "https://x.test/", "headers": {"X-A": 3}}"#,
    ),
    (
        "nika:fetch",
        "form.a",
        r#"{"url": "https://x.test/", "method": "POST", "form": {"a": {"b": 1}}}"#,
    ),
    (
        "nika:fetch",
        "url",
        r#"{"url": "x.test/page", "traverse": {"max_pages": 1}}"#,
    ),
    (
        "nika:fetch",
        "url",
        r#"{"url": "ftp://x.test/", "traverse": {"max_pages": 1}}"#,
    ),
    ("nika:glob", "pattern", r#"{"pattern": "a[*.md"}"#),
    ("nika:glob", "pattern", r#"{"pattern": "./{a,b"}"#),
    (
        "nika:grep",
        "pattern",
        r#"{"pattern": "(unclosed", "path": "a.txt"}"#,
    ),
    (
        "nika:grep",
        "pattern",
        r#"{"pattern": "(?=a)", "path": "a.txt"}"#,
    ),
    (
        "nika:grep",
        "case_insensitive",
        r#"{"pattern": "a", "path": "a.txt", "case_insensitive": "yes"}"#,
    ),
    ("nika:uuid", "version", r#"{"version": "v9"}"#),
    ("nika:uuid", "version", r#"{"version": 4}"#),
    (
        "nika:validate",
        "format",
        r#"{"data": "{}", "schema": {}, "format": "xml"}"#,
    ),
    ("nika:wait", "duration", r#"{"duration": "5 parsecs"}"#),
    ("nika:wait", "duration", r#"{"duration": "PT5S"}"#),
    ("nika:wait", "until", r#"{"until": "2099-01-01"}"#),
    (
        "nika:wait",
        "timeout",
        r#"{"until": "2099-01-01T00:00:00Z", "timeout": "1 hour"}"#,
    ),
    (
        "nika:write",
        "overwrite",
        r#"{"path": "b.txt", "content": "b", "overwrite": "false"}"#,
    ),
];

/// Calls the run takes.
const TAKEN: &[(&str, &str)] = &[
    ("nika:assert", r#"{"condition": true}"#),
    (
        "nika:convert",
        r#"{"input": "a\n1\n", "from": "csv", "to": "yaml", "has_header": true}"#,
    ),
    ("nika:date", r#"{"op": "now"}"#),
    (
        "nika:date",
        r#"{"op": "add", "base": "2026-01-31T09:00:00Z", "duration": "3 days"}"#,
    ),
    (
        "nika:date",
        r#"{"op": "add", "base": "2026-01-31T09:00:00Z", "duration": "PT2H30M"}"#,
    ),
    (
        "nika:date",
        r#"{"op": "subtract", "base": "2026-01-31T09:00:00Z", "duration": "2h 30m"}"#,
    ),
    (
        "nika:date",
        r#"{"op": "format", "input": "2026-01-31T09:00:00+01:00", "format": "%A %d"}"#,
    ),
    (
        "nika:date",
        r#"{"op": "format", "input": "9999-12-31T23:59:59Z", "format": "%Y"}"#,
    ),
    (
        "nika:date",
        r#"{"op": "parse", "input": "31/01/2026", "format": "%d/%m/%Y"}"#,
    ),
    (
        "nika:date",
        r#"{"op": "diff", "start": "2026-01-31T09:00:00Z", "end": "9999-12-31T23:59:59Z"}"#,
    ),
    (
        "nika:date",
        r#"{"op": "diff", "start": "2026-01-31T09:00:00Z", "end": "2026-01-31T09:00:00Z", "unit": "weeks"}"#,
    ),
    ("nika:emit", r#"{"event_type": "order.created-1"}"#),
    (
        "nika:fetch",
        r#"{"url": "https://x.test/", "method": "post", "form": {"a": 1, "b": true}}"#,
    ),
    (
        "nika:fetch",
        r#"{"url": "https://x.test/", "headers": {"X-A": "3"}}"#,
    ),
    ("nika:glob", r#"{"pattern": "[a]/{b,c}/*.md"}"#),
    ("nika:glob", r#"{"pattern": "./none{a,b}/*.none"}"#),
    (
        "nika:grep",
        r#"{"pattern": "^o(n)e$", "path": "a.txt", "case_insensitive": true}"#,
    ),
    ("nika:uuid", r#"{"version": "v4"}"#),
    (
        "nika:validate",
        r#"{"data": "a: 1", "schema": {"type": "object"}, "format": "yaml"}"#,
    ),
    ("nika:validate", r#"{"data": {}, "schema": true}"#),
    ("nika:wait", r#"{"duration": "1h30m"}"#),
    (
        "nika:write",
        r#"{"path": "b.txt", "content": "b", "overwrite": false}"#,
    ),
];

/// What the check refuses in one call: each argument with the code it answers.
fn checked(tool: &str, args: &Value) -> Vec<(String, &'static str)> {
    let mut rows = Vec::new();
    refused_literals(tool, &object(args), &mut |arg, _, code, why| {
        assert!(
            !why.is_empty(),
            "{tool} {args}: a refusal says what to write"
        );
        rows.push((arg.to_owned(), code));
    });
    rows
}

#[tokio::test]
async fn what_the_check_refuses_the_run_refuses_under_the_same_code() {
    for (tool, arg, args) in REFUSED {
        let args = &parsed(args);
        let rows = checked(tool, args);
        let [(named, code)] = rows.as_slice() else {
            panic!("{tool} {args}: one refusal, not {rows:?}");
        };
        assert_eq!(named, arg, "{tool} {args}");
        let failure = run(tool, args).await.expect_err("the run refuses it");
        assert_eq!(failure.code, *code, "{tool} {args}: {}", failure.message);
    }
}

#[tokio::test]
async fn what_the_run_takes_the_check_admits() {
    for (tool, args) in TAKEN {
        let args = &parsed(args);
        assert_eq!(checked(tool, args), [], "{tool} {args}");
        let ran = run(tool, args).await;
        assert!(ran.is_ok(), "{tool} {args}: {:?}", ran.err());
    }
}

/// A value a template builds is the run's to judge, whatever is written around it. Only a
/// boolean is known before: a template inside a longer text makes text.
#[test]
fn a_templated_value_is_left_to_the_run() {
    let t = "${{ inputs.x }}";
    for (tool, args) in [
        ("nika:assert", json!({"condition": t})),
        (
            "nika:assert",
            json!({"condition": "${{ size(with.rows) == 3 }}"}),
        ),
        (
            "nika:convert",
            json!({"input": t, "from": t, "to": t, "has_header": t}),
        ),
        ("nika:date", json!({"op": t, "base": "x"})),
        (
            "nika:date",
            json!({"op": "add", "base": t, "duration": "${{ inputs.x }} parsecs"}),
        ),
        ("nika:emit", json!({"event_type": "Order ${{ inputs.x }}"})),
        (
            "nika:fetch",
            json!({"url": t, "method": t, "headers": {"a": t}, "form": {"a": t}}),
        ),
        (
            "nika:fetch",
            json!({"url": "${{ inputs.x }}/page", "headers": t, "form": t}),
        ),
        ("nika:glob", json!({"pattern": "[${{ inputs.x }}"})),
        (
            "nika:grep",
            json!({"pattern": "(${{ inputs.x }}", "path": "."}),
        ),
        ("nika:uuid", json!({"version": t})),
        (
            "nika:validate",
            json!({"data": t, "schema": {"type": t}, "format": t}),
        ),
        ("nika:wait", json!({"duration": t})),
        (
            "nika:write",
            json!({"path": "a", "content": "b", "overwrite": t}),
        ),
    ] {
        assert_eq!(checked(tool, &args), [], "{tool} {args}");
    }
    let around = json!({"condition": "${{ inputs.x }} == 1"});
    let code = "NIKA-BUILTIN-ASSERT-001";
    assert_eq!(
        checked("nika:assert", &around),
        [("condition".to_owned(), code)]
    );
}
