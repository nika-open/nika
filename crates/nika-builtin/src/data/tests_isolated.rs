// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `nika:jq` and the bindings in a process that registered an isolation: each call goes to the
//! helper as bytes and comes back as the outcome the in-process evaluator gives, and a call that
//! gets no answer fails with `NIKA-BUILTIN-JQ-001`. A pooled helper answers both seams.
//! Registering holds for the whole process, so each test that does runs in a child.

use std::io::Cursor;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use nika_cap::{JqClock, JqNoAnswer};
use nika_dataflow::jq::{
    JqCancel, JqIsolation, isolate, jq_helper_ready, read_jq_frame, write_jq_frame,
};
use serde_json::json;

use super::tests::args;
use super::{JQ_POOL_WORD, jq_over, jq_request, jq_request_bytes, jq_serve_pool, jq_with_clock};

/// The variable that tells this test binary it runs as a test's child.
const CHILD: &str = "NIKA_JQ_ISOLATED_CHILD";

fn clock() -> JqClock {
    JqClock::at(nika_types::timestamp::Timestamp::from_unix_ns(
        1_700_000_000_125_000_000,
    ))
}

/// Whether this process is the child a test started for itself.
#[allow(
    clippy::disallowed_methods,
    reason = "the test binary reads the one variable it sets on its own child"
)]
fn is_child() -> bool {
    std::env::var_os(CHILD).is_some()
}

/// Run the test at `path` (its module path and name) again in a child of this test binary with
/// [`CHILD`] set, and hold that the child ran it and passed.
#[allow(
    clippy::disallowed_types,
    reason = "the test binary runs one of its own tests again in a child"
)]
fn passes_in_a_child(path: &str) {
    let name = path.split_once("::").map_or(path, |(_, name)| name);
    let child = std::process::Command::new(std::env::current_exe().expect("the test binary"))
        .args(["--exact", name, "--nocapture", "--test-threads=1"])
        .env(CHILD, "1")
        .output()
        .expect("the child starts");
    let said = String::from_utf8_lossy(&child.stderr);
    let lines: Vec<&str> = said.lines().collect();
    let tail = &lines[lines.len().saturating_sub(6)..];
    assert!(
        child.status.success(),
        "{path} failed in its child ({}): {tail:?}",
        child.status
    );
    assert!(
        String::from_utf8_lossy(&child.stdout).contains("1 passed"),
        "the child ran {path}"
    );
}

/// Whether the scripted helper gives no answer, instead of answering.
static NO_ANSWER: AtomicBool = AtomicBool::new(false);

/// The isolation the child registers: this process plays a pooled helper, request by request.
struct Loopback;

impl JqIsolation for Loopback {
    fn answer(&self, request: &[u8], _: &JqCancel) -> Result<Vec<u8>, JqNoAnswer> {
        if NO_ANSWER.load(Ordering::SeqCst) {
            return Err(JqNoAnswer::Closed);
        }
        Ok(jq_request(request))
    }
}

/// Through a registered isolation, `nika:jq` gives the outcome the in-process evaluator gives:
/// a value, a bound variable, the clock, a hint, a stream, nothing, a syntax error, a withheld
/// name, a program past the text bound, a missing expression; and a binding reads its value
/// through the same helper.
#[test]
fn an_isolated_call_gives_the_in_process_outcome() {
    if !is_child() {
        passes_in_a_child(concat!(
            module_path!(),
            "::an_isolated_call_gives_the_in_process_outcome"
        ));
        return;
    }
    assert!(isolate(Arc::new(Loopback)));
    let rows = r#"[{"status":"paid"},{"status":"late"}]"#;
    let long = "-".repeat(70_000) + "1";
    for call in [
        json!({"input": rows, "expression": "fromjson | map(select(.status == \"paid\")) | length"}),
        json!({"input": {"rows": [1, 2]}, "expression": "$rows | add"}),
        json!({"input": null, "expression": "now"}),
        json!({"input": "text", "expression": ".x"}),
        json!({"input": "[1]", "expression": ".[]"}),
        json!({"input": [1, 2], "expression": ".[]"}),
        json!({"input": [], "expression": ".[]"}),
        json!({"input": null, "expression": "[ ."}),
        json!({"input": null, "expression": "env"}),
        json!({"input": null, "expression": long}),
        json!({"input": "a string verbatim", "expression": "."}),
        json!({"expression": 7}),
    ] {
        let call = args(call);
        let in_process = jq_over(
            &call,
            || Ok(call.get("input").cloned().unwrap_or_default()),
            clock(),
        );
        assert_eq!(
            format!("{:?}", jq_with_clock(&call, clock())),
            format!("{in_process:?}"),
            "{call:?}"
        );
    }
    assert_eq!(
        nika_dataflow::jq::eval_run_binding("total", "map(. * 2) | add", &json!([1, 2]), clock())
            .ok(),
        Some(json!(6))
    );
}

/// A call that gets no answer from its helper fails with `NIKA-BUILTIN-JQ-001`, not transient,
/// in the one message of [`JqNoAnswer`]; the next call reads its value.
#[test]
fn a_call_without_an_answer_fails_with_the_builtin_code() {
    if !is_child() {
        passes_in_a_child(concat!(
            module_path!(),
            "::a_call_without_an_answer_fails_with_the_builtin_code"
        ));
        return;
    }
    assert!(isolate(Arc::new(Loopback)));
    let call = args(json!({"input": [1, 2], "expression": "add"}));
    NO_ANSWER.store(true, Ordering::SeqCst);
    let failure = jq_with_clock(&call, clock()).expect_err("no answer");
    assert_eq!(failure.code, "NIKA-BUILTIN-JQ-001");
    assert!(!failure.transient);
    assert_eq!(failure.message, "jq helper: no answer came back");
    NO_ANSWER.store(false, Ordering::SeqCst);
    assert_eq!(jq_with_clock(&call, clock()).ok(), Some(json!(3)));
}

/// A pooled helper says it is ready, then answers a `nika:jq` call and a binding in turn, each
/// as the in-process evaluator does, until its input closes.
#[test]
fn a_pooled_helper_answers_both_seams_in_turn() {
    assert_eq!(JQ_POOL_WORD, "__nika-jq-pool");
    let call = jq_request_bytes(&json!({"input": [1, 2], "expression": "add"}), 0);
    let mut binding = serde_json::to_vec(&json!({
        "seam": "binding", "name": "b", "program": ".a", "run_start_ns": 0,
    }))
    .expect("a header");
    binding.extend_from_slice(b"\n{\"a\":7}");
    let mut requests = Vec::new();
    for request in [&call, &binding] {
        write_jq_frame(&mut requests, request).expect("written");
    }
    let mut output = Vec::new();
    jq_serve_pool("0.0.0 abc", &mut Cursor::new(requests), &mut output).expect("served to the end");
    let mut answers = Cursor::new(
        output
            .strip_prefix(jq_helper_ready("0.0.0 abc").as_slice())
            .expect("the ready line first, naming the engine")
            .to_vec(),
    );
    for (request, value) in [(&call, "3"), (&binding, "7")] {
        let answer = read_jq_frame(&mut answers, 1 << 20)
            .expect("read")
            .expect("an answer");
        assert_eq!(answer, jq_request(request), "the one answer it gives");
        assert!(answer.ends_with(format!("\n{value}").as_bytes()), "{value}");
    }
    assert_eq!(read_jq_frame(&mut answers, 1 << 20).expect("the end"), None);
}
