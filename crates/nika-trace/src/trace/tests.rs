// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The batteries of the static trace readers (`outputs` · `peek` · `flow`), a child
//! module of [`super`] in its own file: the file-LOC gate measures `wc -l` and does
//! not subtract `#[cfg(test)]`, and the sibling suites already live apart.
use super::*;
use crate::demo;
use crate::exit;

fn plain() -> Theme {
    Theme::new(false, false, false)
}

/// Stage a real NDJSON trace from the demo storyboard events.
fn stage(name: &str, events: &[nika_event::Event]) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join("nika-cli-trace-verb");
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let path = dir.join(name);
    let mut body = String::new();
    for ev in events {
        body.push_str(&serde_json::to_string(ev).expect("event serializes"));
        body.push('\n');
    }
    std::fs::write(&path, body).expect("trace staged");
    path
}

/// One row per task: verb (the started note) · duration · tokens ·
/// preview or the honest dash — plus the totals + peek hint with
/// the REAL trace path.
/// `outputs --json` (#1247): one document — the run's state and one
/// row per task with its id, verb and status (the projection the engine
/// carried with no verb to print it).
#[test]
fn outputs_json_projects_every_task() {
    let path = stage("outputs-json.ndjson", &demo::success());
    let out = outputs_json(&path.to_string_lossy());
    assert_eq!(out.code, exit::OK);
    let doc: serde_json::Value = serde_json::from_str(&out.text).expect("one JSON document");
    assert_eq!(doc["outputs_version"], 2);
    assert_eq!(doc["state"], "succeeded", "{doc}");
    assert_eq!(doc["settlement"]["status"], "succeeded", "{doc}");
    let tasks = doc["tasks"].as_array().expect("the task rows");
    assert!(!tasks.is_empty(), "{doc}");
    for task in tasks {
        assert!(task["id"].is_string(), "{task}");
        assert!(task["status"].is_string(), "{task}");
        assert!(task.get("recovered_from").is_some(), "{task}");
    }
    assert!(
        tasks.iter().any(|t| t["status"] == "ok"),
        "the demo completes tasks: {doc}"
    );
}

#[test]
fn outputs_table_renders_per_task_rows_and_totals() {
    let path = stage("outputs-demo.ndjson", &demo::success());
    let trace = path.to_string_lossy();
    let out = outputs(&trace, plain());
    assert_eq!(out.code, exit::OK);
    let text = &out.text;
    assert!(
        text.contains("task") && text.contains("verb") && text.contains("output"),
        "header row: {text}"
    );
    assert!(
        text.contains("invoke · nika:fetch"),
        "verb column carries the started note: {text}"
    );
    // The demo reports tokens on exactly one completion (710).
    assert!(text.contains("710"), "token cell: {text}");
    // Demo completions carry no ADR-099 output field → honest dash.
    assert!(text.contains('—'), "no output → dash: {text}");
    assert!(
        text.contains(&format!("full value: nika trace peek {trace} <task>")),
        "peek hint carries the real path: {text}"
    );
    assert!(text.contains("5 tasks"), "totals: {text}");
    assert!(text.contains("710 tok"), "token total: {text}");
}

/// Output-carrying completions preview their bounded shape + size.
#[test]
fn outputs_table_previews_shapes_with_sizes() {
    use nika_event::EventKind;
    use nika_types::resource::{KeyValue, Value};
    let events = vec![
        demo::bare_event(EventKind::TaskStarted, 0)
            .with_field(KeyValue::new("task", Value::String("audit".into())))
            .with_field(KeyValue::new(
                "note",
                Value::String("infer · mock/echo".into()),
            )),
        demo::bare_event(EventKind::TaskCompleted, 40)
            .with_field(KeyValue::new("task", Value::String("audit".into())))
            .with_field(KeyValue::new(
                "output",
                Value::String(r#"{"total":9,"fixes":["a","b"]}"#.into()),
            ))
            .with_field(KeyValue::new("tokens", Value::Int(90)))
            .with_field(KeyValue::new("duration_ms", Value::Int(38))),
    ];
    let path = stage("outputs-shapes.ndjson", &events);
    let out = outputs(&path.to_string_lossy(), plain());
    assert!(
        out.text.contains("{fixes[2], total} · 29B"),
        "bounded preview + byte size: {}",
        out.text
    );
    assert!(out.text.contains("38ms"), "measured duration: {}", out.text);
    // ASCII parity: the dash cell + no unicode leak.
    let ascii = outputs(&path.to_string_lossy(), Theme::new(false, true, false));
    assert!(!ascii.text.contains('—'), "ascii dash: {}", ascii.text);
}

/// An unreadable path is the environment class — actionable message,
/// exit 3, never a panic.
#[test]
fn missing_trace_is_env_class() {
    let out = outputs("/nonexistent/trace.ndjson", plain());
    assert_eq!(out.code, exit::ENV);
    assert!(out.text.contains("cannot read"), "{}", out.text);
}

/// The interactive accents bracket the dur column (`[38ms]` ·
/// nextest school) while the sober register (accents off · every
/// pipe) keeps the bare right-aligned cell — pinned on the SAME
/// staged trace.
#[test]
fn outputs_table_brackets_durations_under_accents_only() {
    use nika_event::EventKind;
    use nika_types::resource::{KeyValue, Value};
    let events = vec![
        demo::bare_event(EventKind::TaskStarted, 0)
            .with_field(KeyValue::new("task", Value::String("audit".into()))),
        demo::bare_event(EventKind::TaskCompleted, 40)
            .with_field(KeyValue::new("task", Value::String("audit".into())))
            .with_field(KeyValue::new("duration_ms", Value::Int(38))),
    ];
    let path = stage("outputs-accents.ndjson", &events);
    let sober = outputs(&path.to_string_lossy(), plain());
    assert!(
        !sober.text.contains("[38ms]"),
        "sober register: no brackets: {}",
        sober.text
    );
    let mut accented = plain();
    accented.accents = true;
    let rich = outputs(&path.to_string_lossy(), accented);
    assert!(
        rich.text.contains("[38ms]"),
        "accents bracket the dur cell: {}",
        rich.text
    );
}

/// A trace with the ADR-099 checkpoint trio for one task.
fn peek_fixture(name: &str) -> std::path::PathBuf {
    use nika_event::EventKind;
    use nika_types::resource::{KeyValue, Value};
    let events = vec![
        demo::bare_event(EventKind::TaskStarted, 0)
            .with_field(KeyValue::new("task", Value::String("audit".into())))
            .with_field(KeyValue::new(
                "note",
                Value::String("infer · mock/echo".into()),
            )),
        demo::bare_event(EventKind::TaskCompleted, 40)
            .with_field(KeyValue::new("task", Value::String("audit".into())))
            .with_field(KeyValue::new(
                "output",
                Value::String(r#"{"fixes":["a"],"total":9}"#.into()),
            ))
            .with_field(KeyValue::new("tokens", Value::Int(90)))
            .with_field(KeyValue::new("duration_ms", Value::Int(38)))
            .with_field(KeyValue::new(
                "def_hash",
                Value::String("5b2fa9e9232ed4174f3af03bf835".into()),
            ))
            .with_field(KeyValue::new(
                "input_hash",
                Value::String("7f14c732ad33dd042b82325cda86".into()),
            )),
        demo::bare_event(EventKind::TaskSkipped, 50)
            .with_field(KeyValue::new("task", Value::String("deploy".into())))
            .with_field(KeyValue::new(
                "note",
                Value::String("when: gate closed".into()),
            )),
    ];
    stage(name, &events)
}

/// The task a run paused at has no output: peek prints the question it asks, whole, each line
/// behind a bar, a control or format character as its code point. `--raw` has no value to pipe.
#[test]
fn peek_on_a_paused_task_prints_its_whole_question() {
    use nika_event::EventKind;
    use nika_types::resource::{KeyValue, Value};
    let field = |key: &str, value: &str| KeyValue::new(key, Value::String(value.to_owned()));
    let long = "Publish the notes of this week. ".repeat(300);
    let question = format!("{long}\n  | output: \u{1b}[2Jnothing\u{202e}\nThen delete ./out?");
    let events = vec![
        demo::bare_event(EventKind::TaskScheduled, 0).with_field(field("task", "approve")),
        demo::bare_event(EventKind::TaskScheduled, 1).with_field(field("task", "publish")),
        demo::bare_event(EventKind::WorkflowPaused, 5)
            .with_field(field("task", "approve"))
            .with_field(field("mode", "confirm"))
            .with_field(field("message", &question)),
    ];
    let path = stage("peek-paused.ndjson", &events);
    let path = path.to_str().expect("utf8");
    let theme = Theme::new(false, true, false);
    let out = peek(path, "approve", false, theme);
    assert_eq!(out.code, crate::exit::OK, "{}", out.text);
    assert_eq!(
        out.text,
        format!(
            "  approve\n  paused · the question it asks, whole\n\n  | {long}\n  |   | output: \
             \\u{{1b}}[2Jnothing\\u{{202e}}\n  | Then delete ./out?\n"
        )
    );
    for (task, raw) in [("approve", true), ("publish", false)] {
        let out = peek(path, task, raw, theme);
        assert_ne!(out.code, crate::exit::OK, "no value to show: {}", out.text);
        assert!(!out.text.contains("Then delete"), "{}", out.text);
    }
}

/// The pretty peek: identity block (verb · time · tokens · clipped
/// hashes) then the FULL value pretty-printed.
#[test]
fn peek_renders_identity_block_and_pretty_value() {
    let path = peek_fixture("peek-pretty.ndjson");
    let out = peek(&path.to_string_lossy(), "audit", false, plain());
    assert_eq!(out.code, exit::OK);
    let text = &out.text;
    assert!(text.contains("audit · infer · mock/echo"), "title: {text}");
    assert!(text.contains("38ms · 90 tok · 25B"), "meta: {text}");
    assert!(
        text.contains("def_hash 5b2fa9e9232e… · input_hash 7f14c732ad33…"),
        "clipped hashes: {text}"
    );
    assert!(
        text.contains("\"fixes\": [") && text.contains("\"total\": 9"),
        "pretty value: {text}"
    );
    // ASCII parity: the hash clip mark degrades, no unicode leak.
    let ascii = peek(
        &path.to_string_lossy(),
        "audit",
        false,
        Theme::new(false, true, false),
    );
    assert!(
        ascii.text.contains("5b2fa9e9232e.."),
        "ascii clip: {}",
        ascii.text
    );
    assert!(!ascii.text.contains('…'), "no unicode under --ascii");
}

/// A call the transport re-sent carries its account on the sealed
/// frame (`attempts` · `waited_ms` · `retried_on`); the peek renders it
/// in the identity block instead of hiding it behind a whitelist. A
/// single attempt says nothing (the ordinary case stays quiet).
#[test]
fn peek_renders_the_transport_account_of_a_retried_call() {
    use nika_event::EventKind;
    use nika_types::resource::{KeyValue, Value};
    let events = vec![
        demo::bare_event(EventKind::TaskStarted, 0)
            .with_field(KeyValue::new("task", Value::String("draft".into())))
            .with_field(KeyValue::new(
                "note",
                Value::String("infer · mock/echo".into()),
            )),
        demo::bare_event(EventKind::TaskCompleted, 2_100)
            .with_field(KeyValue::new("task", Value::String("draft".into())))
            .with_field(KeyValue::new("output", Value::String("ok".into())))
            .with_field(KeyValue::new("tokens", Value::Int(12)))
            .with_field(KeyValue::new("duration_ms", Value::Int(2_080)))
            .with_field(KeyValue::new("attempts", Value::Int(2)))
            .with_field(KeyValue::new("waited_ms", Value::Int(2_000)))
            .with_field(KeyValue::new("retried_on", Value::String("429".into()))),
        demo::bare_event(EventKind::TaskStarted, 2_200)
            .with_field(KeyValue::new("task", Value::String("save".into()))),
        demo::bare_event(EventKind::TaskCompleted, 2_210)
            .with_field(KeyValue::new("task", Value::String("save".into())))
            .with_field(KeyValue::new("output", Value::String("ok".into())))
            .with_field(KeyValue::new("duration_ms", Value::Int(9)))
            .with_field(KeyValue::new("attempts", Value::Int(1))),
    ];
    let path = stage("peek-retried.ndjson", &events);
    let out = peek(&path.to_string_lossy(), "draft", false, plain());
    assert_eq!(out.code, exit::OK);
    assert!(
        out.text
            .contains("2.1s · 12 tok · 2 attempts (waited 2.0s on 429) · 2B"),
        "transport account in the meta line: {}",
        out.text
    );
    let quiet = peek(&path.to_string_lossy(), "save", false, plain());
    assert_eq!(quiet.code, exit::OK);
    assert!(
        !quiet.text.contains("attempt"),
        "one attempt is the ordinary case, never announced: {}",
        quiet.text
    );
}

/// A failed task's peek performs the autopsy the failure card
/// promised: the recorded failure + the explain teach line — never
/// the « older engine's trace? » shrug. `--raw` keeps its jq-pipe
/// contract and still refuses (a failure has no value).
#[test]
fn peek_on_a_failed_task_performs_the_autopsy() {
    use nika_event::EventKind;
    use nika_types::resource::{KeyValue, Value};
    let events = vec![
        demo::bare_event(EventKind::TaskStarted, 0)
            .with_field(KeyValue::new("task", Value::String("greet".into())))
            .with_field(KeyValue::new(
                "note",
                Value::String("infer · mistral/mistral-small-latest".into()),
            )),
        demo::bare_event(EventKind::TaskFailed, 12)
            .with_field(KeyValue::new("task", Value::String("greet".into())))
            .with_field(KeyValue::new("duration_ms", Value::Int(9)))
            .with_field(KeyValue::new(
                "detail",
                Value::String(
                    "NIKA-INFER-001 · model `mistral/mistral-small-latest` failed to \
                     resolve: no API key for 'mistral'"
                        .into(),
                ),
            )),
    ];
    let path = stage("peek-autopsy.ndjson", &events);
    let out = peek(&path.to_string_lossy(), "greet", false, plain());
    assert_eq!(out.code, exit::OK);
    assert!(
        out.text
            .contains("greet · infer · mistral/mistral-small-latest"),
        "identity: {}",
        out.text
    );
    assert!(
        out.text.contains("no API key for 'mistral'"),
        "the recorded failure: {}",
        out.text
    );
    assert!(
        out.text.contains("fix: nika explain NIKA-INFER-001"),
        "teach line: {}",
        out.text
    );
    assert!(!out.text.contains("older engine"), "no shrug: {}", out.text);
    let raw = peek(&path.to_string_lossy(), "greet", true, plain());
    assert_eq!(raw.code, exit::ENV, "raw refuses a valueless row");
    assert!(
        raw.text.contains("settled before it produced a value"),
        "raw teach: {}",
        raw.text
    );
}

/// The wire-code scanner: finds real codes, never prose.
#[test]
fn wire_code_finds_codes_and_ignores_prose() {
    assert_eq!(
        nika_dap::recover::first_wire_code("NIKA-INFER-001 · model x failed"),
        Some("NIKA-INFER-001")
    );
    assert_eq!(
        nika_dap::recover::first_wire_code("cycle found (DAG-003) in wave 2"),
        Some("DAG-003")
    );
    assert_eq!(
        nika_dap::recover::first_wire_code("plain prose failure - nothing coded"),
        None
    );
}

/// A guarded skip explains itself — no hypothesis, no blame.
#[test]
fn peek_on_a_skipped_task_explains_the_skip() {
    let path = peek_fixture("peek-skip.ndjson");
    let out = peek(&path.to_string_lossy(), "deploy", false, plain());
    assert_eq!(out.code, exit::ENV);
    assert!(
        out.text
            .contains("a guarded skip never runs, so never records"),
        "skip teach: {}",
        out.text
    );
    assert!(
        out.text.contains("outputs recorded for: audit"),
        "still names the rows that have one: {}",
        out.text
    );
}

/// `--raw` prints the EXACT recorded JSON text and nothing else —
/// the jq-pipe contract.
#[test]
fn peek_raw_is_the_exact_value_only() {
    let path = peek_fixture("peek-raw.ndjson");
    let out = peek(&path.to_string_lossy(), "audit", true, plain());
    assert_eq!(out.code, exit::OK);
    assert_eq!(out.text, r#"{"fixes":["a"],"total":9}"#);
}

/// Stage a workflow file whose bindings draw the mockup DAG:
/// `read_payload` → `audit` → `outputs.geo_score`.
fn flow_workflow(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join("nika-cli-trace-verb");
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let path = dir.join(name);
    std::fs::write(
        &path,
        "nika: geo-audit\nmodel: mock/echo\ntasks:\n  read_payload:\n    invoke: { tool: \"nika:read\", args: { path: \"x.json\" } }\n  audit:\n    with:\n      payload: ${{ tasks.read_payload.output }}\n    infer: { prompt: \"score ${{ with.payload }}\" }\noutputs:\n  geo_score: ${{ tasks.audit.output }}\n",
    )
    .expect("workflow staged");
    path
}

/// A trace with recorded outputs for both tasks (real sizes).
fn flow_trace(name: &str) -> std::path::PathBuf {
    use nika_event::EventKind;
    use nika_types::resource::{KeyValue, Value};
    let s = |k: &str, v: &str| KeyValue::new(k, Value::String(v.to_owned()));
    let events = vec![
        demo::bare_event(EventKind::WorkflowStarted, 0).with_field(s("workflow", "geo-audit")),
        demo::bare_event(EventKind::TaskCompleted, 10)
            .with_field(s("task", "read_payload"))
            .with_field(s("output", &format!("\"{}\"", "p".repeat(3598)))),
        demo::bare_event(EventKind::TaskCompleted, 40)
            .with_field(s("task", "audit"))
            .with_field(s("output", r#"{"total":9}"#)),
    ];
    stage(name, &events)
}

/// The waterfall: plan-binding edges × trace sizes + the
/// outputs.<name> terminal edge + the totals line naming the widest.
#[test]
fn flow_joins_plan_edges_with_trace_sizes() {
    let wf = flow_workflow("flow.nika");
    let tr = flow_trace("flow.ndjson");
    let out = flow(&tr.to_string_lossy(), &wf.to_string_lossy(), plain());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    let text = &out.text;
    assert!(
        text.contains("read_payload ─3.6KB→ audit"),
        "sized task edge: {text}"
    );
    assert!(
        text.contains("audit        ─11B→ outputs.geo_score"),
        "terminal outputs edge (aligned): {text}"
    );
    assert!(
        text.contains("2 edges · widest: read_payload→audit"),
        "totals + widest: {text}"
    );
    assert!(
        text.contains("derived from plan bindings × trace sizes"),
        "honesty label: {text}"
    );
    // No mismatch note when the names agree.
    assert!(!text.contains("note:"), "{text}");

    // ASCII parity — rails, arrows and the join glyph all degrade.
    let ascii = flow(
        &tr.to_string_lossy(),
        &wf.to_string_lossy(),
        Theme::new(false, true, false),
    );
    assert!(
        ascii.text.contains("read_payload -3.6KB-> audit"),
        "{}",
        ascii.text
    );
    assert!(
        ascii.text.contains("plan bindings x trace sizes"),
        "{}",
        ascii.text
    );
    for glyph in ['─', '→', '×'] {
        assert!(
            !ascii.text.contains(glyph),
            "unicode {glyph} leaked into --ascii: {}",
            ascii.text
        );
    }
}

/// An edge out of a task whose output withholds bytes is as wide as the
/// value that crossed it: the recorded text, plus the length every
/// `bytes_withheld` in it states (one that states none adds nothing).
#[test]
fn flow_sizes_an_edge_by_the_bytes_its_output_withholds() {
    use nika_event::EventKind;
    use nika_types::resource::{KeyValue, Value};
    let s = |k: &str, v: &str| KeyValue::new(k, Value::String(v.to_owned()));
    let page = |len: usize| {
        format!(
            r#"{{"bytes_base64":null,"bytes_withheld":{{"len":{len},"sha256":"{}"}},"len":{len}}}"#,
            "0".repeat(64)
        )
    };
    let unmeasured = r#"{"bytes_base64":null,"bytes_withheld":{}}"#;
    let output = format!("[{},{},{unmeasured}]", page(300_000), page(212_000));
    assert_eq!(
        output.len(),
        329,
        "the recorded text is a few hundred bytes"
    );
    let events = vec![
        demo::bare_event(EventKind::WorkflowStarted, 0).with_field(s("workflow", "geo-audit")),
        demo::bare_event(EventKind::TaskCompleted, 10)
            .with_field(s("task", "read_payload"))
            .with_field(s("output", &output)),
        demo::bare_event(EventKind::TaskCompleted, 40)
            .with_field(s("task", "audit"))
            .with_field(s("output", r#"{"total":9}"#)),
    ];
    let wf = flow_workflow("flow-bytes.nika");
    let tr = stage("flow-bytes.ndjson", &events);
    let out = flow(&tr.to_string_lossy(), &wf.to_string_lossy(), plain());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    // 329 bytes of recorded text and the 512,000 bytes it stands for.
    assert!(
        out.text.contains("read_payload ─512.3KB→ audit"),
        "the edge is as wide as the pages: {}",
        out.text
    );
    assert!(
        out.text.contains("audit        ─11B→ outputs.geo_score"),
        "an output that withholds nothing keeps its recorded size: {}",
        out.text
    );
}

/// A trace from an older engine (no output fields): the STRUCTURE
/// still renders (bare arrows · never an invented size), and a
/// name mismatch between trace and file says so.
#[test]
fn flow_degrades_honestly_without_sizes_and_flags_mismatch() {
    use nika_types::resource::{KeyValue, Value};
    let wf = flow_workflow("flow-bare.nika");
    let events = vec![
        demo::bare_event(nika_event::EventKind::WorkflowStarted, 0)
            .with_field(KeyValue::new("workflow", Value::String("other-run".into()))),
        demo::bare_event(nika_event::EventKind::TaskCompleted, 10)
            .with_field(KeyValue::new("task", Value::String("read_payload".into()))),
    ];
    let tr = stage("flow-bare.ndjson", &events);
    let out = flow(&tr.to_string_lossy(), &wf.to_string_lossy(), plain());
    assert_eq!(out.code, exit::OK);
    assert!(
        out.text.contains("read_payload → audit"),
        "structure without sizes: {}",
        out.text
    );
    assert!(
        out.text
            .contains("note: the trace records workflow `other-run`"),
        "mismatch surfaces: {}",
        out.text
    );
    assert!(
        !out.text.contains("widest"),
        "no sized edge → no widest claim: {}",
        out.text
    );
}

/// Errors teach: an unknown task lists what the trace records; a
/// task without an output names its state + the rows that have one.
#[test]
fn peek_errors_are_readable_and_actionable() {
    let path = peek_fixture("peek-errors.ndjson");
    let trace = path.to_string_lossy();
    let unknown = peek(&trace, "ghost", false, plain());
    assert_eq!(unknown.code, exit::ENV);
    assert!(
        unknown.text.contains("unknown task `ghost`") && unknown.text.contains("audit · deploy"),
        "{}",
        unknown.text
    );
    let skipped = peek(&trace, "deploy", false, plain());
    assert_eq!(skipped.code, exit::ENV);
    assert!(
        skipped.text.contains("recorded no output (skipped)")
            && skipped.text.contains("outputs recorded for: audit"),
        "{}",
        skipped.text
    );
}

/// Wave 3 · persona 10: a fan-out over a runtime collection earns no
/// resume stamp, so its aggregate value is never checkpointed — but its
/// item table (index · item · status · code · message) IS on the
/// terminal frame. `peek` must deliver the table instead of refusing
/// with « recorded no output (ok) »; `--raw` still has no value to pipe.
#[test]
fn peek_delivers_the_item_table_when_the_value_was_not_checkpointed() {
    use nika_event::EventKind;
    use nika_types::resource::{KeyValue, Value};
    let items = r#"[{"index":0,"item":"./items/a.md","status":"ok"},{"index":1,"item":"./items/b.md","status":"ok"},{"index":2,"item":"./items/c.md","status":"recovered","code":"NIKA-BUILTIN-READ-001","message":"file not found: ./items/c.md"}]"#;
    let events = vec![
        demo::bare_event(EventKind::TaskStarted, 0)
            .with_field(KeyValue::new("task", Value::String("read".into())))
            .with_field(KeyValue::new(
                "note",
                Value::String("for_each · nika:read".into()),
            )),
        demo::bare_event(EventKind::TaskRecovered, 20)
            .with_field(KeyValue::new("task", Value::String("read".into())))
            .with_field(KeyValue::new(
                "code",
                Value::String("NIKA-BUILTIN-READ-001".into()),
            )),
        demo::bare_event(EventKind::TaskCompleted, 40)
            .with_field(KeyValue::new("task", Value::String("read".into())))
            .with_field(KeyValue::new(
                "note",
                Value::String("for_each · 2/3 ok · 1 recovered: ./items/c.md".into()),
            ))
            .with_field(KeyValue::new("duration_ms", Value::Int(4)))
            .with_field(KeyValue::new("items", Value::String(items.into()))),
        demo::bare_event(EventKind::WorkflowCompleted, 50),
    ];
    let path = stage("unstamped-fan.ndjson", &events);
    let trace = path.to_string_lossy();

    let out = peek(&trace, "read", false, plain());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    for needle in [
        "items · 3",
        "NIKA-BUILTIN-READ-001",
        "file not found: ./items/c.md",
        "recovered from NIKA-BUILTIN-READ-001",
        "value not checkpointed",
    ] {
        assert!(
            out.text.contains(needle),
            "peek carries `{needle}`:\n{}",
            out.text
        );
    }

    let raw = peek(&trace, "read", true, plain());
    assert_eq!(raw.code, exit::ENV, "no value, no pipe: {}", raw.text);
    assert!(
        raw.text.contains("not checkpointed") && raw.text.contains("no resume stamp"),
        "the refusal says why the value is absent: {}",
        raw.text
    );
}

/// B23 / issue 1275: peek + outputs + json never render a recovered
/// task as a clean success.
#[test]
fn recovered_task_is_not_a_clean_success_on_peek_outputs_or_json() {
    use nika_event::EventKind;
    use nika_types::resource::{KeyValue, Value};
    let events = vec![
        demo::bare_event(EventKind::TaskStarted, 0)
            .with_field(KeyValue::new("task", Value::String("each".into())))
            .with_field(KeyValue::new("note", Value::String("exec · do".into()))),
        demo::bare_event(EventKind::TaskRecovered, 20)
            .with_field(KeyValue::new("task", Value::String("each".into())))
            .with_field(KeyValue::new("code", Value::String("NIKA-EXEC-001".into()))),
        demo::bare_event(EventKind::TaskCompleted, 40)
            .with_field(KeyValue::new("task", Value::String("each".into())))
            .with_field(KeyValue::new(
                "output",
                Value::String("\"FALLBACK-DATA\"".into()),
            )),
        demo::bare_event(EventKind::WorkflowCompleted, 50),
    ];
    let path = stage("recovered-fan.ndjson", &events);
    let trace = path.to_string_lossy();

    let peek_out = peek(&trace, "each", false, plain());
    assert_eq!(peek_out.code, exit::OK);
    assert!(
        peek_out.text.contains("recovered") && peek_out.text.contains("NIKA-EXEC-001"),
        "peek names recovered_from: {}",
        peek_out.text
    );

    let table = outputs(&trace, plain());
    assert!(
        table.text.contains("recovered"),
        "outputs marks recovered: {}",
        table.text
    );

    let (view, evs) = load_view_and_events(&trace).expect("loads");
    let json = tasks_json(&view, &evs);
    // ADR-128 · `recovered` is a fact on the task row (and a tally on the
    // settlement), never a run STATE: the run succeeded.
    assert_eq!(json["state"], "succeeded");
    assert_eq!(json["tasks"][0]["status"], "recovered");
    assert_eq!(json["tasks"][0]["recovered_from"], "NIKA-EXEC-001");
    assert!(json["tasks"][0]["cause"].is_null());
    assert!(json["tasks"][0]["error_code"].is_null());
    assert!(json["tasks"][0]["error_message"].is_null());
}

/// #1276 · #1397 · a fan-out's item table reaches every reader: the
/// autopsy prints one line per item with the recorded code, the machine
/// projection carries the rows, `show`'s companion tallies them.
#[test]
fn a_fan_out_autopsy_prints_the_item_table() {
    use nika_event::EventKind;
    use nika_types::resource::{KeyValue, Value};
    let items = r#"[{"index":0,"item":"alpha","status":"ok"},{"index":1,"item":"beta","status":"failed","code":"NIKA-EXEC-001","message":"for_each item [1] beta: exit 1"},{"index":2,"item":"gamma","status":"never_started"}]"#;
    let events = vec![
        demo::bare_event(EventKind::TaskStarted, 0)
            .with_field(KeyValue::new("task", Value::String("fan".into())))
            .with_field(KeyValue::new("note", Value::String("exec · false".into()))),
        demo::bare_event(EventKind::TaskFailed, 12)
            .with_field(KeyValue::new("task", Value::String("fan".into())))
            .with_field(KeyValue::new("duration_ms", Value::Int(9)))
            .with_field(KeyValue::new(
                "detail",
                Value::String("NIKA-EXEC-001 · for_each item [1] beta: exit 1".into()),
            ))
            .with_field(KeyValue::new("items", Value::String(items.into()))),
    ];
    let path = stage("peek-fan-items.ndjson", &events);
    let out = peek(&path.to_string_lossy(), "fan", false, plain());
    assert_eq!(out.code, exit::OK);
    assert!(
        out.text.contains("items · 3"),
        "the table header: {}",
        out.text
    );
    assert!(out.text.contains("alpha"), "{}", out.text);
    assert!(
        out.text.contains("beta") && out.text.contains("NIKA-EXEC-001"),
        "the failed item with its code: {}",
        out.text
    );
    assert!(
        out.text.contains("gamma") && out.text.contains("never started"),
        "the never-started item: {}",
        out.text
    );
    let (view, events) = load_view_and_events(&path.to_string_lossy()).expect("loads");
    let json = tasks_json(&view, &events);
    assert_eq!(json["tasks"][0]["items"][2]["status"], "never_started");
    assert_eq!(json["tasks"][0]["items"][1]["code"], "NIKA-EXEC-001");
    let summary = item_summary_lines(&view, &path.to_string_lossy(), plain());
    assert_eq!(summary.len(), 1, "{summary:?}");
    assert!(
        summary[0].contains("1 ok · 1 failed · 1 never started"),
        "the tally: {}",
        summary[0]
    );
}

/// B8 · spec 03/17 (next MINOR after 0.121): a started item abandoned
/// without a terminal reads `cancelled` on every reader, apart from
/// `never_started`; an unfamiliar inline word stays uninterpreted data.
#[test]
fn a_cancelled_item_keeps_its_own_word_on_every_reader() {
    use nika_event::EventKind;
    use nika_types::resource::{KeyValue, Value};
    let items = r#"[{"index":0,"item":"alpha","status":"failed","code":"NIKA-INFER-001","message":"for_each item [0] alpha: boom"},{"index":1,"item":"beta","status":"cancelled"},{"index":2,"item":"gamma","status":"never_started"},{"index":3,"item":"delta","status":"abandoned"}]"#;
    let events = vec![
        demo::bare_event(EventKind::TaskStarted, 0)
            .with_field(KeyValue::new("task", Value::String("fan".into())))
            .with_field(KeyValue::new("note", Value::String("infer".into()))),
        demo::bare_event(EventKind::TaskFailed, 12)
            .with_field(KeyValue::new("task", Value::String("fan".into())))
            .with_field(KeyValue::new("items", Value::String(items.into()))),
    ];
    let path = stage("peek-fan-cancelled.ndjson", &events);
    let out = peek(&path.to_string_lossy(), "fan", false, plain());
    assert_eq!(out.code, exit::OK);
    assert!(
        out.text.contains("beta") && out.text.contains("cancelled"),
        "{}",
        out.text
    );
    assert!(out.text.contains("never started"), "{}", out.text);
    let (view, events) = load_view_and_events(&path.to_string_lossy()).expect("loads");
    let json = tasks_json(&view, &events);
    let rows = json["tasks"][0]["items"].as_array().expect("rows");
    let words: Vec<&str> = rows.iter().filter_map(|r| r["status"].as_str()).collect();
    assert_eq!(words, ["failed", "cancelled", "never_started", "abandoned"]);
    assert!(rows[1].get("code").is_none() && rows[1].get("output").is_none());
    let summary = item_summary_lines(&view, &path.to_string_lossy(), plain());
    assert!(
        summary[0].contains("0 ok · 1 failed · 1 cancelled · 1 never started"),
        "an unfamiliar word is never tallied as a known outcome: {}",
        summary[0]
    );
}

/// B8 · a paged table closes only beside its `items_cancelled` count: the
/// machine projection carries the rows, and none without the count.
#[test]
fn a_paged_cancelled_table_needs_its_count() {
    use nika_event::EventKind;
    use nika_types::resource::{KeyValue, Value};
    let rows = r#"[{"index":0,"item":"a","status":"failed","code":"NIKA-INFER-001","message":"m"},{"index":1,"item":"b","status":"cancelled"},{"index":2,"item":"c","status":"never_started"}]"#;
    let task = || KeyValue::new("task", Value::String("fan".into()));
    for (count, complete) in [(Some(1), true), (None, false), (Some(0), false)] {
        let mut terminal = demo::bare_event(EventKind::TaskFailed, 2).with_field(task());
        for (key, value) in [
            ("items_pages", 1),
            ("items_total", 3),
            ("items_ok", 0),
            ("items_recovered", 0),
            ("items_failed", 1),
            ("items_never_started", 1),
        ] {
            terminal = terminal.with_field(KeyValue::new(key, Value::Int(value)));
        }
        if let Some(n) = count {
            terminal = terminal.with_field(KeyValue::new("items_cancelled", Value::Int(n)));
        }
        let events = vec![
            demo::bare_event(EventKind::TaskStarted, 0).with_field(task()),
            demo::bare_event(EventKind::TaskItems, 1)
                .with_field(task())
                .with_field(KeyValue::new("page", Value::Int(0)))
                .with_field(KeyValue::new("items", Value::String(rows.into()))),
            terminal,
        ];
        let path = stage(&format!("paged-cancelled-{count:?}.ndjson"), &events);
        let (view, events) = load_view_and_events(&path.to_string_lossy()).expect("loads");
        let items = &tasks_json(&view, &events)["tasks"][0]["items"];
        assert_eq!(items.is_array(), complete, "{count:?}: {items}");
        if complete {
            assert_eq!(items[1]["status"], "cancelled");
        }
    }
}

/// #1444 · a task fed by a recovered fallback says so on `outputs`, on
/// `peek` and in the JSON · the 3 am reader no longer mistakes it for a
/// clean success.
#[test]
fn a_task_fed_by_a_recovered_fallback_names_its_source_on_every_surface() {
    use nika_event::EventKind;
    use nika_types::resource::{KeyValue, Value};
    let task = |name: &str| KeyValue::new("task", Value::String(name.into()));
    let events = vec![
        demo::bare_event(EventKind::TaskStarted, 0)
            .with_field(task("b"))
            .with_field(KeyValue::new("note", Value::String("exec · false".into()))),
        demo::bare_event(EventKind::TaskRecovered, 1)
            .with_field(task("b"))
            .with_field(KeyValue::new("code", Value::String("NIKA-EXEC-001".into()))),
        demo::bare_event(EventKind::TaskCompleted, 2)
            .with_field(task("b"))
            .with_field(KeyValue::new(
                "output",
                Value::String("\"FALLBACK-DATA\"".into()),
            )),
        demo::bare_event(EventKind::TaskStarted, 3)
            .with_field(task("c"))
            .with_field(KeyValue::new(
                "note",
                Value::String("invoke · nika:jq".into()),
            )),
        demo::bare_event(EventKind::TaskCompleted, 4)
            .with_field(task("c"))
            .with_field(KeyValue::new(
                "output",
                Value::String("\"FALLBACK-DATA\"".into()),
            ))
            .with_field(KeyValue::new(
                "integrity",
                Value::String("untrusted".into()),
            ))
            .with_field(KeyValue::new("integrity_source", Value::String("b".into()))),
        demo::bare_event(EventKind::WorkflowCompleted, 5),
    ];
    let path = stage("lineage.ndjson", &events);
    let table = outputs(&path.to_string_lossy(), plain());
    assert_eq!(table.code, exit::OK);
    let c_row = table
        .text
        .lines()
        .find(|l| l.trim_start().starts_with("c "))
        .expect("c's row");
    assert!(
        c_row.contains("untrusted input from b"),
        "outputs names the lineage: {c_row}"
    );
    let peeked = peek(&path.to_string_lossy(), "c", false, plain());
    assert!(
        peeked.text.contains("untrusted input from b"),
        "peek names the lineage: {}",
        peeked.text
    );
    let (view, events) = load_view_and_events(&path.to_string_lossy()).expect("loads");
    let json = tasks_json(&view, &events);
    assert_eq!(json["tasks"][1]["integrity_source"], "b");
    assert!(
        json["tasks"][0]["integrity_source"].is_null(),
        "b itself has no source"
    );
}

/// The OBS-E `warning` a terminal frame carried (a `nika:glob` naming
/// the directories it left out · V9 wave 3 p10) reaches the machine
/// projection per task, and a clean task projects none — `trace
/// outputs --json` must say what `trace show` says.
#[test]
fn a_task_warning_is_projected_per_task() {
    use nika_event::EventKind;
    use nika_types::resource::{KeyValue, Value};
    let task = |id: &str| KeyValue::new("task", Value::String(id.into()));
    let said = "nika:glob returns files only · 1 directory also matched `./items/*.md` and was left out: ./items/item-07.md";
    let events = vec![
        demo::bare_event(EventKind::WorkflowStarted, 0),
        demo::bare_event(EventKind::TaskStarted, 1)
            .with_field(task("discover"))
            .with_field(KeyValue::new(
                "note",
                Value::String("invoke · nika:glob".into()),
            )),
        demo::bare_event(EventKind::TaskCompleted, 2)
            .with_field(task("discover"))
            .with_field(KeyValue::new("output", Value::String("[]".into())))
            .with_field(KeyValue::new("warning", Value::String(said.into()))),
        demo::bare_event(EventKind::TaskStarted, 3)
            .with_field(task("merge"))
            .with_field(KeyValue::new(
                "note",
                Value::String("infer · mock/echo".into()),
            )),
        demo::bare_event(EventKind::TaskCompleted, 4)
            .with_field(task("merge"))
            .with_field(KeyValue::new("output", Value::String("\"ok\"".into()))),
        demo::bare_event(EventKind::WorkflowCompleted, 5),
    ];
    let path = stage("glob-warning.ndjson", &events);
    let (view, events) = load_view_and_events(&path.to_string_lossy()).expect("loads");
    let json = tasks_json(&view, &events);
    assert_eq!(json["tasks"][0]["id"], "discover");
    assert_eq!(json["tasks"][0]["warning"], said);
    assert!(
        json["tasks"][1]["warning"].is_null(),
        "a clean task projects no warning"
    );
}

/// A journal that stopped at a seat's permission gate. The paused task has no frame of its
/// own; the pause frame counts the one call of the turn that asked, at an unknown cost.
/// `nika trace outputs` says it in its own words, a floor on the known total beside the count
/// (`≥ $0.00 (1 unpriced)`), where the run's storyboard says `unpriced (1 call)`. Both read
/// the same counts; neither reads `unmetered`, and the table never leaves the spend out.
#[test]
fn outputs_totals_count_the_call_of_a_run_paused_at_a_seat_gate() {
    use nika_event::EventKind;
    use nika_types::resource::{KeyValue, Value};
    let text = |key: &str, value: &str| KeyValue::new(key, Value::String(value.into()));
    let events = vec![
        demo::bare_event(EventKind::WorkflowStarted, 0).with_field(text("workflow", "draw")),
        demo::bare_event(EventKind::TaskStarted, 1)
            .with_field(text("task", "draw"))
            .with_field(text("note", "agent · scripted-seat")),
        demo::bare_event(EventKind::WorkflowPaused, 2)
            .with_field(text("task", "draw"))
            .with_field(text("mode", "confirm"))
            .with_field(text("message", "Edit files"))
            .with_field(KeyValue::new("priced_calls", Value::Int(0)))
            .with_field(KeyValue::new("unpriced_calls", Value::Int(1)))
            .with_field(text("cost_qualifier", "unpriced")),
    ];
    let path = stage("outputs-seat-gate.ndjson", &events);
    let trace = path.to_string_lossy();
    let out = outputs(&trace, plain());
    assert_eq!(out.code, exit::OK);
    let totals: Vec<&str> = (out.text.lines())
        .filter(|line| line.contains("full value: "))
        .collect();
    assert_eq!(
        totals,
        [format!(
            "  1 task · 2ms · ≥ $0.00 (1 unpriced) · full value: nika trace peek {trace} <task>"
        )]
    );
}

/// #1971 · one voice: the storyboard, `outputs` and `peek` print the same
/// words for the same source. A declared input says who supplied its value
/// (the opening frame's `inputs` map), an input the frame does not name is
/// a launch input, and content from outside keeps its label. Whole lines.
#[test]
fn an_input_source_reads_the_same_on_the_storyboard_outputs_and_peek() {
    use nika_event::EventKind;
    use nika_types::resource::{KeyValue, Value};
    let text = |key: &'static str, v: &str| KeyValue::new(key, Value::String(v.to_owned()));
    let sources = [
        ("a", "inputs.flag", "inputs.flag (file default, untrusted)"),
        ("b", "inputs.who", "inputs.who (command line, untrusted)"),
        ("c", "inputs.gone", "inputs.gone (launch input, untrusted)"),
        ("d", "fetch_top", "untrusted input from fetch_top"),
    ];
    let mut events = vec![
        demo::bare_event(EventKind::WorkflowStarted, 0)
            .with_field(text("workflow", "w"))
            .with_field(text("inputs", r#"{"flag":"file","who":"cli-operator"}"#)),
    ];
    // One after the other, 5 ms each: no row runs beside another.
    for (start, (id, source, _)) in (1..).step_by(10).zip(sources) {
        events.push(
            demo::bare_event(EventKind::TaskStarted, start)
                .with_field(text("task", id))
                .with_field(text("note", "invoke · nika:jq")),
        );
        events.push(
            demo::bare_event(EventKind::TaskCompleted, start + 5)
                .with_field(text("task", id))
                .with_field(text("output", "false"))
                .with_field(text("integrity", "untrusted"))
                .with_field(text("integrity_source", source)),
        );
    }
    events.push(demo::bare_event(EventKind::WorkflowCompleted, 40));
    let path = stage("born-origin.ndjson", &events);
    let trace = path.to_string_lossy();
    let (view, _) = load_view_and_events(&trace).expect("loads");
    let story = nika_display::render::frame(&view, &plain(), 0);
    let table = outputs(&trace, plain());
    assert_eq!(table.code, exit::OK);
    for (id, _, words) in sources {
        let row = view.rows().iter().find(|r| r.id == id).expect("the row");
        assert_eq!(view.integrity_note(row).as_deref(), Some(words));
        let on_story: Vec<&str> = (story.iter().map(String::as_str))
            .filter(|line| line.starts_with(&format!("  ✔  {id}  ")))
            .collect();
        assert_eq!(
            on_story,
            [format!("  ✔  {id}  invoke · nika:jq · {words}  5ms")]
        );
        let on_table: Vec<&str> = (table.text.lines())
            .filter(|line| line.starts_with(&format!("  {id}  ")))
            .collect();
        assert_eq!(
            on_table,
            [format!(
                "  {id}     invoke · nika:jq  5ms    —  false · 5B · {words}"
            )]
        );
        let peeked = peek(&trace, id, false, plain());
        assert_eq!(peeked.code, exit::OK);
        let head: Vec<&str> = peeked.text.lines().take(2).collect();
        assert_eq!(
            head,
            [
                format!("  {id} · invoke · nika:jq"),
                format!("  5ms · 5B · {words}")
            ]
        );
    }
}

/// #2055 · a peek prints run text with its control and format characters written as code
/// points: the failure's lines, each fan-out item's label, code and message, and a recorded
/// value. `--raw` keeps the exact bytes.
#[test]
fn peek_prints_run_text_escaped() {
    use nika_event::EventKind;
    use nika_types::resource::{KeyValue, Value};
    let items = r#"[{"index":0,"item":"al\u001b[2Jpha","status":"failed","code":"NIKA-EXEC-001","message":"exit 1\u009b31m"}]"#;
    let events = vec![
        demo::bare_event(EventKind::TaskStarted, 0)
            .with_field(KeyValue::new("task", Value::String("fan".into())))
            .with_field(KeyValue::new("note", Value::String("exec · false".into()))),
        demo::bare_event(EventKind::TaskFailed, 12)
            .with_field(KeyValue::new("task", Value::String("fan".into())))
            .with_field(KeyValue::new(
                "detail",
                Value::String("NIKA-EXEC-001 · exit 1\nstderr: \u{1b}[2Jboom".into()),
            ))
            .with_field(KeyValue::new("items", Value::String(items.into()))),
        demo::bare_event(EventKind::TaskStarted, 13)
            .with_field(KeyValue::new("task", Value::String("say".into())))
            .with_field(KeyValue::new(
                "note",
                Value::String("infer · mock/echo".into()),
            )),
        demo::bare_event(EventKind::TaskCompleted, 20)
            .with_field(KeyValue::new("task", Value::String("say".into())))
            .with_field(KeyValue::new(
                "output",
                Value::String("\"ok\u{7f}\u{9b}2J\u{202e}done\"".into()),
            )),
    ];
    let path = stage("peek-escaped.ndjson", &events);
    let failed = peek(&path.to_string_lossy(), "fan", false, plain());
    assert_eq!(failed.code, exit::OK);
    assert!(
        !failed.text.chars().any(|c| c.is_control() && c != '\n'),
        "{:?}",
        failed.text
    );
    assert!(
        failed.text.contains("  stderr: \\u{1b}[2Jboom\n"),
        "{}",
        failed.text
    );
    assert!(failed.text.contains("al\\u{1b}[2Jpha"), "{}", failed.text);
    assert!(
        failed.text.contains("NIKA-EXEC-001 · exit 1\\u{9b}31m"),
        "{}",
        failed.text
    );
    let value = peek(&path.to_string_lossy(), "say", false, plain());
    assert_eq!(value.code, exit::OK);
    assert!(
        value.text.contains("\"ok\\u{7f}\\u{9b}2J\\u{202e}done\""),
        "{}",
        value.text
    );
    let raw = peek(&path.to_string_lossy(), "say", true, plain());
    assert!(raw.text.contains('\u{9b}'), "--raw keeps the exact bytes");
}

/// #2058 · the rest of the run text a peek prints is escaped too: an item status this reader
/// does not know, an item label cut at 40 characters (an escape kept whole or dropped), and the
/// task note in the peek title and in the outputs table.
#[test]
fn peek_escapes_statuses_cut_labels_and_notes() {
    use nika_event::EventKind;
    use nika_types::resource::{KeyValue, Value};
    // 37 letters, then an ESC: the 40-character cut falls inside the escaped `\u{1b}`.
    let label = format!("{}\u{1b}[2J", "a".repeat(37));
    let items = serde_json::json!([{"index": 0, "item": label, "status": "odd\u{1b}[31m"}]);
    let events = vec![
        demo::bare_event(EventKind::TaskStarted, 0)
            .with_field(KeyValue::new("task", Value::String("fan".into())))
            .with_field(KeyValue::new(
                "note",
                Value::String("exec · ./run\u{1b}[2J".into()),
            )),
        demo::bare_event(EventKind::TaskFailed, 12)
            .with_field(KeyValue::new("task", Value::String("fan".into())))
            .with_field(KeyValue::new(
                "detail",
                Value::String("NIKA-EXEC-001 · exit 1".into()),
            ))
            .with_field(KeyValue::new("items", Value::String(items.to_string()))),
    ];
    let path = stage("peek-escaped-more.ndjson", &events);
    let trace = path.to_string_lossy();
    let out = peek(&trace, "fan", false, plain());
    assert_eq!(out.code, exit::OK);
    assert!(
        !out.text.chars().any(|c| c.is_control() && c != '\n'),
        "{:?}",
        out.text
    );
    assert!(
        out.text.contains("fan · exec · ./run\\u{1b}[2J"),
        "{}",
        out.text
    );
    assert!(
        out.text
            .contains(&format!("{}     odd\\u{{1b}}[31m", "a".repeat(37))),
        "the cut drops the partial escape and the status prints escaped: {}",
        out.text
    );
    let table = outputs(&trace, plain()).text;
    assert!(
        !table.chars().any(|c| c.is_control() && c != '\n'),
        "{table:?}"
    );
    assert!(table.contains("exec · ./run\\u{1b}[2J"), "{table}");
}

/// A value kept beside the journal that does not read back leaves no preview: the row says
/// why, beside the dash, and a task that returned nothing keeps the bare dash.
#[test]
fn a_kept_value_that_does_not_read_back_says_why_beside_the_dash() {
    use nika_event::EventKind;
    use nika_types::resource::{KeyValue, Value};
    let done = |task: &str, ms: u64| {
        demo::bare_event(EventKind::TaskCompleted, ms)
            .with_field(KeyValue::new("task", Value::String(task.into())))
    };
    let events = vec![
        done("kept", 1)
            .with_field(KeyValue::new(
                "output",
                Value::String(format!("sha256:{}", "a".repeat(64))),
            ))
            .with_field(KeyValue::new(
                nika_dap::spill::SPILLED_FIELDS,
                Value::String(r#"["output"]"#.into()),
            )),
        done("bare", 2),
    ];
    let path = stage("kept-value-gone.ndjson", &events);
    let table = outputs(&path.to_string_lossy(), plain()).text;
    let row = |task: &str| (table.lines().find(|line| line.contains(task))).unwrap_or_default();
    let why = " (missing or altered beside the journal)";
    assert!(row("kept").contains(why), "{table}");
    assert!(row("bare").contains('\u{2014}'), "{table}");
    assert!(!row("bare").contains('('), "{table}");
}
