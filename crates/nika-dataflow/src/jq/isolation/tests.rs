// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The isolation seam: a cancellation reaches the evaluation in flight and nothing after it, a
//! frame carries exactly its payload, and a binding evaluated through a registered isolation
//! reads what the in-process one reads, or fails with its own code. A test that registers an
//! isolation does so in a child, since a registration holds for the whole process.

use std::io::Cursor;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::time::Duration;

use nika_cap::{JqClock, JqNoAnswer};
use nika_types::timestamp::Timestamp;
use serde_json::{Value, json};

use super::super::child;
use super::super::{answer_binding, eval_binding, eval_run_binding};
use super::{
    JQ_HELPER_READY, JqCancel, JqIsolation, is_isolated, isolate, jq_helper_ready, read_jq_frame,
    serve_jq_requests, write_jq_frame,
};
use crate::errors::DataflowError;

fn clock() -> JqClock {
    JqClock::at(Timestamp::from_unix_ns(1_700_000_000_125_000_000))
}

/// A stop that counts how often it ran.
fn counting(runs: &Arc<AtomicUsize>) -> Box<dyn FnOnce() + Send> {
    let runs = Arc::clone(runs);
    Box::new(move || {
        runs.fetch_add(1, Ordering::SeqCst);
    })
}

#[test]
fn a_cancel_runs_the_stop_in_flight_once_and_none_after_its_release() {
    let runs = Arc::new(AtomicUsize::new(0));
    let cancel = JqCancel::new();
    assert!(cancel.watch(counting(&runs)));
    cancel.release();
    cancel.cancel();
    assert_eq!(runs.load(Ordering::SeqCst), 0, "a released stop never runs");

    let cancel = JqCancel::new();
    assert!(cancel.watch(counting(&runs)));
    let clone = cancel.clone();
    clone.cancel();
    cancel.cancel();
    assert_eq!(
        runs.load(Ordering::SeqCst),
        1,
        "the stop in flight runs once"
    );
    assert!(cancel.is_cancelled() && clone.is_cancelled());
    assert!(
        !cancel.watch(counting(&runs)),
        "nothing starts under a cancellation that happened"
    );
    assert_eq!(runs.load(Ordering::SeqCst), 1, "a refused stop never runs");
}

#[test]
fn a_guard_cancels_when_it_is_dropped() {
    let runs = Arc::new(AtomicUsize::new(0));
    let cancel = JqCancel::new();
    let guard = cancel.on_drop();
    assert!(cancel.watch(counting(&runs)));
    drop(guard);
    assert!(cancel.is_cancelled());
    assert_eq!(runs.load(Ordering::SeqCst), 1);
}

#[test]
fn the_cancellation_in_scope_is_current_and_the_one_before_comes_back() {
    assert!(!JqCancel::current().is_cancelled());
    let outer = JqCancel::new();
    let inner = JqCancel::new();
    inner.cancel();
    outer.scope(|| {
        assert!(!JqCancel::current().is_cancelled());
        inner.scope(|| assert!(JqCancel::current().is_cancelled()));
        assert!(!JqCancel::current().is_cancelled(), "the outer one is back");
        outer.cancel();
        assert!(JqCancel::current().is_cancelled(), "it is the same one");
    });
    assert!(!JqCancel::current().is_cancelled(), "none outside a scope");
    let unwound = std::panic::catch_unwind(|| inner.scope(|| panic!("unwinds")));
    assert!(unwound.is_err());
    assert!(
        !JqCancel::current().is_cancelled(),
        "an unwind restores the one before"
    );
}

/// Outside any scope the current cancellation is one nothing can cancel, so an isolation never
/// makes its evaluation wait; a new one, and the one a scope makes current, can be cancelled.
#[test]
fn only_a_cancellation_outside_any_scope_cannot_be_cancelled() {
    assert!(!JqCancel::current().is_cancellable());
    assert!(!JqCancel::current().clone().is_cancellable());
    let held = JqCancel::new();
    assert!(held.is_cancellable());
    assert!(JqCancel::default().is_cancellable());
    held.scope(|| assert!(JqCancel::current().is_cancellable()));
    assert!(
        !JqCancel::current().is_cancellable(),
        "none outside a scope"
    );
}

/// An evaluation nothing can cancel carries the time it may run: five minutes for the one
/// current outside any scope, what its caller gives for a bounded one. One its holder may cancel
/// carries none, as its task's own timeout bounds it.
#[test]
fn only_an_evaluation_nothing_can_cancel_carries_the_time_it_may_run() {
    assert_eq!(
        JqCancel::current().within(),
        Some(Duration::from_secs(300)),
        "outside any scope"
    );
    let bounded = JqCancel::bounded(Duration::from_secs(2));
    assert_eq!(bounded.within(), Some(Duration::from_secs(2)));
    assert!(!bounded.is_cancellable());
    bounded.scope(|| {
        assert_eq!(JqCancel::current().within(), Some(Duration::from_secs(2)));
    });
    let held = JqCancel::new();
    assert_eq!(held.within(), None);
    held.scope(|| assert_eq!(JqCancel::current().within(), None));
}

#[test]
fn a_frame_carries_exactly_its_payload_and_an_end_between_frames_is_clean() {
    let mut bytes = Vec::new();
    write_jq_frame(&mut bytes, b"first").expect("written");
    write_jq_frame(&mut bytes, b"").expect("written");
    let mut input = Cursor::new(bytes.clone());
    assert_eq!(
        read_jq_frame(&mut input, 64).expect("read").as_deref(),
        Some(&b"first"[..])
    );
    assert_eq!(
        read_jq_frame(&mut input, 64).expect("read").as_deref(),
        Some(&b""[..])
    );
    assert_eq!(read_jq_frame(&mut input, 64).expect("a clean end"), None);
    for cut in [3, 10] {
        let error = read_jq_frame(&mut Cursor::new(bytes[..cut].to_vec()), 64)
            .expect_err("an end inside a frame");
        assert_eq!(error.kind(), std::io::ErrorKind::UnexpectedEof, "{cut}");
    }
    let error =
        read_jq_frame(&mut Cursor::new(bytes), 4).expect_err("a frame longer than its bound");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
}

/// A binding request, as the seam writes one.
fn request(name: &str, program: &str, input: &Value) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(&json!({
        "seam": "binding", "name": name, "program": program,
        "run_start_ns": 1_700_000_000_125_000_000_i64,
    }))
    .expect("a header");
    bytes.push(b'\n');
    bytes.extend(serde_json::to_vec(input).expect("an input"));
    bytes
}

#[test]
fn a_helper_says_it_is_ready_then_answers_each_request_in_order() {
    let mut requests = Vec::new();
    for (program, input) in [(".a + 1", json!({"a": 1})), ("[.[] * 2]", json!([1, 2]))] {
        write_jq_frame(&mut requests, &request("b", program, &input)).expect("written");
    }
    let mut output = Vec::new();
    let mut answer = |request: &[u8]| answer_binding(request).expect("a binding request");
    serve_jq_requests(
        &mut Cursor::new(requests),
        &mut output,
        1 << 20,
        "0.0.0 abc",
        &mut answer,
    )
    .expect("served to the end");
    assert_eq!(
        jq_helper_ready("0.0.0 abc"),
        b"nika jq helper ready 1 0.0.0 abc\n"
    );
    assert!(jq_helper_ready("0.0.0 abc").starts_with(JQ_HELPER_READY.as_bytes()));
    let rest = output
        .strip_prefix(jq_helper_ready("0.0.0 abc").as_slice())
        .expect("the ready line first, naming the engine");
    let mut rest = Cursor::new(rest.to_vec());
    for value in [json!(2), json!([2, 4])] {
        let answer = read_jq_frame(&mut rest, 1 << 20)
            .expect("read")
            .expect("an answer");
        let (header, text) = answer.split_at(
            answer
                .iter()
                .position(|b| *b == b'\n')
                .expect("a header line"),
        );
        assert_eq!(header, br#"{"value":true}"#);
        assert_eq!(
            serde_json::from_slice::<Value>(&text[1..]).expect("a value"),
            value
        );
    }
    assert_eq!(read_jq_frame(&mut rest, 1 << 20).expect("the end"), None);
    assert_eq!(answer_binding(br#"{"args":{}}"#), None, "another seam's");
}

/// Numbers at the edges of what JSON carries: the smallest and the largest double, a negative
/// zero, the largest unsigned 64-bit integer, and two doubles whose shortest decimal text a
/// reader without exact rounding reads one step off.
fn edge_numbers() -> [Value; 6] {
    [
        json!(5e-324_f64),
        json!(f64::MAX),
        json!(-0.0_f64),
        json!(u64::MAX),
        json!(51.248_178_375_505_404_f64),
        json!(2.003_039_774_426_776_2e-253_f64),
    ]
}

/// How the scripted isolation answers: evaluate the request in this process, or give no answer
/// as a helper that closed its output, that never started, or that wrote bytes that are no
/// answer.
static MODE: AtomicU8 = AtomicU8::new(0);

/// The isolation the child registers: this process plays the helper.
struct Scripted;

impl JqIsolation for Scripted {
    fn answer(&self, request: &[u8], _: &JqCancel) -> Result<Vec<u8>, JqNoAnswer> {
        match MODE.load(Ordering::SeqCst) {
            0 => Ok(answer_binding(request).expect("a binding request")),
            1 => Err(JqNoAnswer::Closed),
            2 => Err(JqNoAnswer::NotStarted),
            _ => Ok(b"\x00 no answer".to_vec()),
        }
    }
}

/// Through a registered isolation, a binding reads the value the in-process one reads, and
/// fails with the same code and words: a stream, nothing, a runtime error, a withheld name, a
/// program jaq refuses and a program past the text bound. Numbers at the edges of what JSON
/// carries come back exactly.
#[test]
fn an_isolated_binding_reads_what_the_in_process_one_reads() {
    if !child::is_child() {
        child::passes(concat!(
            module_path!(),
            "::an_isolated_binding_reads_what_the_in_process_one_reads"
        ));
        return;
    }
    assert!(isolate(Arc::new(Scripted)));
    assert!(is_isolated() && !isolate(Arc::new(Scripted)), "one at most");
    let long = "-".repeat(100_000) + "1";
    let cases = [
        (".users[0]", json!({"users": [{"email": "a@x"}]})),
        ("now", json!(null)),
        (".[]", json!([1, 2])),
        ("empty", json!(null)),
        (".n.missing", json!({"n": 5})),
        ("env.PATH", json!({})),
        ("this is not jq", json!({})),
        (long.as_str(), json!(null)),
        ("fromjson", json!("{\"a\": [1, 2]}")),
    ];
    for (program, input) in cases {
        let isolated = eval_run_binding("b", program, &input, clock());
        assert_eq!(
            format!("{isolated:?}"),
            format!("{:?}", eval_binding("b", program, &input, clock())),
            "{program:.40}"
        );
    }
    // Numbers at the edges of what JSON carries come back written as the in-process value is.
    for number in edge_numbers() {
        let text = number.to_string();
        let text = text.as_str();
        for (program, input) in [
            (".", number.clone()),
            ("{n: ., all: [., .]}", number.clone()),
            ("[., tostring]", number.clone()),
            (".[0]", json!([number])),
        ] {
            let isolated = eval_run_binding("b", program, &input, clock()).expect(text);
            let here = eval_binding("b", program, &input, clock()).expect(text);
            assert_eq!(
                serde_json::to_string(&isolated).expect("written"),
                serde_json::to_string(&here).expect("written"),
                "{program} on {text}"
            );
        }
    }
    let refused = eval_run_binding("b", &long, &json!(null), clock()).expect_err("too long");
    assert!(
        refused.to_string().contains("jq program refused"),
        "{refused}"
    );
}

/// A binding that gets no answer from its helper, whichever way, fails as `NIKA-VAR-004` in the
/// one message of [`JqNoAnswer`]; the next binding reads its value.
#[test]
fn a_binding_without_an_answer_fails_with_its_own_code() {
    if !child::is_child() {
        child::passes(concat!(
            module_path!(),
            "::a_binding_without_an_answer_fails_with_its_own_code"
        ));
        return;
    }
    assert!(isolate(Arc::new(Scripted)));
    for mode in 1..=3 {
        MODE.store(mode, Ordering::SeqCst);
        let err =
            eval_run_binding("total", ".a", &json!({"a": 1}), clock()).expect_err("no answer");
        let DataflowError::OutputBinding { code, message } = &err else {
            panic!("{err:?}");
        };
        assert_eq!(*code, "NIKA-VAR-004");
        assert_eq!(
            message, "output binding `total` · jq helper: no answer came back",
            "mode {mode}"
        );
        assert!(!nika_error::traits::NikaErrorCode::is_transient(&err));
        MODE.store(0, Ordering::SeqCst);
        assert_eq!(
            eval_run_binding("next", ".a", &json!({"a": 1}), clock()).ok(),
            Some(json!(1))
        );
    }
}

/// A process that registered no isolation, as a test binary or a library use of the SDK,
/// evaluates its bindings in process, exactly as [`eval_binding`].
#[test]
fn without_a_registered_isolation_a_binding_runs_in_process() {
    if !child::is_child() {
        child::passes(concat!(
            module_path!(),
            "::without_a_registered_isolation_a_binding_runs_in_process"
        ));
        return;
    }
    assert!(!is_isolated());
    assert!(super::answer_isolated(b"").is_none(), "no isolation to ask");
    for (program, input) in [(".a + 1", json!({"a": 1})), (".[]", json!([1, 2]))] {
        assert_eq!(
            format!("{:?}", eval_run_binding("b", program, &input, clock())),
            format!("{:?}", eval_binding("b", program, &input, clock())),
            "{program}"
        );
    }
}
