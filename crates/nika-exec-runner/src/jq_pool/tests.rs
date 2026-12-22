// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The pool of jq helpers, its helpers played by this test binary (`serves_as_a_jq_helper`).
//! An evaluation that gets no answer fails typed and the next one returns; a long ordinary
//! program returns; a cancelled request closes its busy helper, which is reaped; past its cap of
//! live helpers, a cancellable request waits for a free one and one that nothing can cancel
//! starts its own, closed at the time that request was given; a helper not ready in time, or
//! naming another engine, is closed; a busy
//! helper exits once its parent changes. A test that installs the pool runs in a child of this
//! binary, since an installation holds for the whole process.

use std::io::{BufRead as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use nika_cap::{JqClock, JqNoAnswer};
use nika_dataflow::DataflowError;
use nika_dataflow::jq::{
    JQ_HELPER_PROTOCOL, JQ_HELPER_READY, JqCancel, JqIsolation, answer_binding, eval_run_binding,
    serve_jq_requests,
};
use nika_types::timestamp::Timestamp;
use serde_json::{Value, json};

use super::{JqPool, MAX_LIVE_HELPERS, READY_WITHIN, binary_on, exit_when_parent_changes};

/// The variable that tells this test binary it runs as a test's child.
const CHILD: &str = "NIKA_JQ_POOL_CHILD";

/// The variable that tells this test binary it plays a pooled helper.
const HELPER: &str = "NIKA_JQ_POOL_HELPER";

/// The variable that tells this test binary it plays an engine holding a busy helper.
const PARENT: &str = "NIKA_JQ_POOL_PARENT";

/// The engine this test binary's helpers name in their ready line.
const IDENTITY: &str = "0.0.0-pool-test 000000000";

/// A program that runs until its helper is closed.
const LONG: &str = "reduce range(1e15) as $i (0; .)";

/// Whether `name` is set in this process.
#[allow(
    clippy::disallowed_methods,
    reason = "the test binary reads the variables it sets on its own children"
)]
fn set(name: &str) -> bool {
    std::env::var_os(name).is_some()
}

/// This test binary as a pooled helper, as the `nika` binary starts one: it exits once its parent
/// changes, answers binding requests until its input closes, gives no answer to [`NO_ANSWER`] and
/// waits [`HOLD_FOR`] before it answers [`HOLD`].
#[test]
#[ignore = "the helper the pool's tests start"]
fn serves_as_a_jq_helper() {
    if !set(HELPER) {
        return;
    }
    exit_when_parent_changes().expect("the thread that looks at the parent");
    let (mut input, mut output) = (std::io::stdin().lock(), std::io::stdout().lock());
    let mut answer = |request: &[u8]| {
        match program(request).as_deref() {
            Some(NO_ANSWER) => std::process::abort(),
            Some(HOLD) => std::thread::sleep(HOLD_FOR),
            _ => {}
        }
        answer_binding(request).unwrap_or_default()
    };
    serve_jq_requests(&mut input, &mut output, u64::MAX, IDENTITY, &mut answer).expect("served");
}

/// The arguments that start this test binary as a helper.
fn pool_args() -> [&'static str; 5] {
    [
        "--exact",
        "jq_pool::tests::serves_as_a_jq_helper",
        "--ignored",
        "--nocapture",
        "--test-threads=1",
    ]
}

/// A pool whose helpers are this test binary in `serves_as_a_jq_helper`, named as the `nika`
/// binary names its own ([`JqPool::this_binary`]).
fn pool() -> JqPool {
    JqPool::new(
        JqPool::this_binary().expect("this binary"),
        pool_args(),
        IDENTITY,
    )
    .with_env(HELPER, "1")
}

/// Run the test at `path` (its module path and name) again in a child of this test binary, and
/// hold that the child ran exactly that test and that it passed.
#[allow(
    clippy::disallowed_types,
    reason = "a regression fails the child and this test, never the test runner"
)]
fn passes(path: &str) {
    let name = path.split_once("::").map_or(path, |(_, name)| name);
    let child = std::process::Command::new(std::env::current_exe().expect("the test binary"))
        .args(["--exact", name, "--nocapture", "--test-threads=1"])
        .env(CHILD, "1")
        .output()
        .expect("the child starts");
    let said = String::from_utf8_lossy(&child.stderr);
    let lines: Vec<&str> = said.lines().collect();
    let tail = lines[lines.len().saturating_sub(8)..].join(" · ");
    assert!(
        child.status.success(),
        "{name} failed in its child ({}): {tail}",
        child.status
    );
    assert!(
        String::from_utf8_lossy(&child.stdout).contains("1 passed"),
        "the child ran {name}: {tail}"
    );
}

fn clock() -> JqClock {
    JqClock::at(Timestamp::from_unix_ns(1_700_000_000_125_000_000))
}

fn eval(program: &str, input: &Value) -> Result<Value, DataflowError> {
    eval_run_binding("b", program, input, clock())
}

/// The program this test binary takes, as a pooled helper, as its cue to give no answer
/// (`std::process::abort`). Any other evaluator reads a jq string literal, which returns itself;
/// only this test binary knows the cue.
const NO_ANSWER: &str = r#""nika test helper: no answer""#;

/// The program this test binary takes, as a pooled helper, as its cue to wait [`HOLD_FOR`]
/// before it answers: a jq string literal too, answered with its value.
const HOLD: &str = r#""nika test helper: hold""#;

/// How long a helper waits before it answers [`HOLD`].
const HOLD_FOR: Duration = Duration::from_millis(600);

/// The program a binding `request` carries.
fn program(request: &[u8]) -> Option<String> {
    let header = request.split(|byte| *byte == b'\n').next()?;
    let header: Value = serde_json::from_slice(header).ok()?;
    header["program"].as_str().map(str::to_owned)
}

/// Hold that `outcome` is the `NIKA-VAR-004` of a binding that got no answer from its helper.
fn no_answer(outcome: Result<Value, DataflowError>, what: &str) {
    let err = outcome.expect_err(what);
    assert!(
        matches!(err, DataflowError::OutputBinding { .. }),
        "{what}: {err:?}"
    );
    let DataflowError::OutputBinding { code, message } = &err else {
        return;
    };
    assert_eq!(*code, "NIKA-VAR-004", "{what}");
    assert_eq!(
        message, "output binding `b` · jq helper: no answer came back",
        "{what}"
    );
}

/// An evaluation that gets no answer fails typed; the next evaluation returns, on a new helper.
#[test]
fn an_evaluation_without_an_answer_fails_typed_and_the_next_returns() {
    if !set(CHILD) {
        passes(concat!(
            module_path!(),
            "::an_evaluation_without_an_answer_fails_typed_and_the_next_returns"
        ));
        return;
    }
    let pool = pool()
        .with_keep(1)
        .install()
        .expect("the first installation");
    no_answer(eval(NO_ANSWER, &json!(null)), "the first one");
    assert_eq!(eval(".a + 1", &json!({"a": 1})).ok(), Some(json!(2)));
    assert_eq!(pool.started(), 2, "the next evaluation got a new helper");
    for round in 0..3 {
        no_answer(eval(NO_ANSWER, &json!(round)), "a later one");
        assert_eq!(
            eval(".a + 1", &json!({"a": round})).ok(),
            Some(json!(round + 1)),
            "after round {round}"
        );
    }
    assert_eq!(pool.started(), 5, "one new helper after each");
    assert_eq!((pool.busy(), pool.idle()), (0, 1));
}

/// Four threads at once on a pool that keeps two helpers, each evaluating ordinary bindings
/// around one evaluation that gets no answer, or around none: every ordinary binding returns its
/// own value, and exactly the evaluations without an answer fail.
#[test]
fn under_four_threads_exactly_the_evaluations_without_an_answer_fail() {
    if !set(CHILD) {
        passes(concat!(
            module_path!(),
            "::under_four_threads_exactly_the_evaluations_without_an_answer_fail"
        ));
        return;
    }
    let pool = pool()
        .with_keep(2)
        .install()
        .expect("the first installation");
    let plans = [true, true, false, true];
    let failed: usize = std::thread::scope(|scope| {
        let threads: Vec<_> = plans
            .iter()
            .enumerate()
            .map(|(thread, unanswered)| {
                scope.spawn(move || {
                    let mut failed = 0;
                    for step in 0..6_u64 {
                        let n = u64::try_from(thread).expect("a small index") * 100 + step;
                        if step == 2 && *unanswered {
                            no_answer(eval(NO_ANSWER, &json!(null)), "an unanswered one");
                            failed += 1;
                        }
                        assert_eq!(
                            eval(".n * 2", &json!({ "n": n })).ok(),
                            Some(json!(n * 2)),
                            "thread {thread}, step {step}"
                        );
                    }
                    failed
                })
            })
            .collect();
        threads
            .into_iter()
            .map(|thread| thread.join().expect("the thread returns"))
            .sum()
    });
    assert_eq!(failed, 3, "the evaluations without an answer, and no other");
    assert!(pool.started() > failed, "{} started", pool.started());
    assert!(pool.idle() <= 2 && pool.busy() == 0, "{}", pool.idle());
}

/// Programs of a million steps return in one helper: the pool adds no time or step bound.
#[test]
fn long_ordinary_programs_return_in_one_helper() {
    if !set(CHILD) {
        passes(concat!(
            module_path!(),
            "::long_ordinary_programs_return_in_one_helper"
        ));
        return;
    }
    let pool = pool()
        .with_keep(1)
        .install()
        .expect("the first installation");
    for (program, value) in [
        ("[range(1000000) | . + 1] | add", json!(500_000_500_000_u64)),
        ("0 | until(. >= 1000000; . + 1)", json!(1_000_000)),
        (
            "[foreach range(1000000) as $i (0; . + 1)] | length",
            json!(1_000_000),
        ),
    ] {
        assert_eq!(eval(program, &json!(null)).ok(), Some(value), "{program}");
    }
    assert_eq!(pool.started(), 1, "one helper answered them all");
}

/// A request cancelled while its helper runs it: the helper's process is closed and reaped, the
/// evaluation fails as cancelled at once, and the next one returns on a new helper.
#[test]
fn a_cancelled_request_closes_its_busy_helper_and_the_next_returns() {
    if !set(CHILD) {
        passes(concat!(
            module_path!(),
            "::a_cancelled_request_closes_its_busy_helper_and_the_next_returns"
        ));
        return;
    }
    let pool = pool()
        .with_keep(1)
        .install()
        .expect("the first installation");
    let cancel = JqCancel::new();
    let (outcome, waited) = std::thread::scope(|scope| {
        let listening = cancel.clone();
        let evaluation = scope.spawn(move || listening.scope(|| eval(LONG, &json!(null))));
        let deadline = Instant::now() + Duration::from_secs(60);
        while pool.busy() == 0 {
            assert!(
                Instant::now() < deadline,
                "the helper never ran the request"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(100));
        let cancelled = Instant::now();
        cancel.cancel();
        let outcome = evaluation.join().expect("the evaluation returns");
        (outcome, cancelled.elapsed())
    });
    let err = outcome.expect_err("cancelled");
    assert_eq!(
        err.to_string(),
        "NIKA-VAR-004 · output binding `b` · jq helper: no answer came back"
    );
    assert!(waited < Duration::from_secs(5), "{waited:?}");
    assert_eq!((pool.busy(), pool.idle()), (0, 0));
    let first = pool.shared.pids.lock().expect("the pids")[0];
    assert_eq!(
        rustix::process::test_kill_process(first),
        Err(rustix::io::Errno::SRCH),
        "the cancelled helper was reaped"
    );
    assert_eq!(eval(".a + 1", &json!({"a": 1})).ok(), Some(json!(2)));
    assert_eq!(pool.started(), 2);
}

/// A binding request as the seam writes one, for a pool asked directly.
fn request(program: &str, input: &Value) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(&json!({
        "seam": "binding", "name": "b", "program": program,
        "run_start_ns": 1_700_000_000_125_000_000_i64,
    }))
    .expect("a header");
    bytes.push(b'\n');
    bytes.extend(serde_json::to_vec(input).expect("an input"));
    bytes
}

/// The value an answer carries.
fn value(answer: &[u8]) -> Value {
    let at = answer.iter().position(|b| *b == b'\n').expect("a header");
    assert_eq!(&answer[..at], br#"{"value":true}"#);
    serde_json::from_slice(&answer[at + 1..]).expect("a value")
}

/// Asked by more callers at once than it keeps, the pool starts a helper for each and keeps
/// `keep` of them waiting; a helper that waited its idle time is closed and reaped.
#[test]
fn the_pool_keeps_its_helpers_waiting_then_closes_them_when_idle() {
    let pool = pool().with_keep(1).with_idle(Duration::from_millis(300));
    assert_eq!(
        (pool.started(), pool.idle()),
        (0, 0),
        "none before a request"
    );
    std::thread::scope(|scope| {
        for n in 0..3 {
            let pool = &pool;
            scope.spawn(move || {
                let answer = pool
                    .answer(&request(".n", &json!({ "n": n })), &JqCancel::new())
                    .expect("an answer");
                assert_eq!(value(&answer), json!(n));
            });
        }
    });
    assert!(pool.started() >= 1, "{}", pool.started());
    assert_eq!(pool.idle(), 1, "it keeps one");
    let deadline = Instant::now() + Duration::from_secs(10);
    while pool.idle() > 0 {
        assert!(
            Instant::now() < deadline,
            "the idle helper was never closed"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    // The reaper takes an idle helper out of the waiting ones first, then closes and reaps it.
    let pids = pool.shared.pids.lock().expect("the pids").clone();
    for pid in pids {
        while rustix::process::test_kill_process(pid) != Err(rustix::io::Errno::SRCH) {
            assert!(Instant::now() < deadline, "every helper was reaped");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    let answer = pool
        .answer(&request(".", &json!(5)), &JqCancel::new())
        .expect("an answer");
    assert_eq!(value(&answer), json!(5), "a new helper after the idle one");
}

/// A helper that cannot start, that exits before it says it is ready, that writes no answer,
/// or that exits before it answers: each request fails typed. A request cancelled before it
/// began fails as cancelled while waiting.
#[test]
fn a_helper_without_an_answer_is_a_typed_failure() {
    let failed = Err::<Vec<u8>, JqNoAnswer>;
    let ask = |pool: JqPool| pool.answer(&request(".", &json!(1)), &JqCancel::new());
    assert_eq!(
        ask(JqPool::new("/nonexistent/nika", ["helper"], IDENTITY)),
        failed(JqNoAnswer::NotStarted)
    );
    let shell = |script: &str| JqPool::new("/bin/sh", ["-c", script], IDENTITY);
    assert_eq!(ask(shell("exit 0")), failed(JqNoAnswer::NotStarted));
    assert_eq!(
        ask(shell(&format!(
            "printf '{JQ_HELPER_READY} {JQ_HELPER_PROTOCOL} {IDENTITY}\\nXXXXXXXXXXXX'; sleep 30"
        ))),
        failed(JqNoAnswer::Unreadable)
    );
    let ready = format!("printf '{JQ_HELPER_READY} {JQ_HELPER_PROTOCOL} {IDENTITY}\\n'");
    let closing = shell(&format!("{ready}; head -c 4 > /dev/null; exit 3"));
    assert_eq!(
        closing.answer(&request(".", &json!(1)), &JqCancel::new()),
        failed(JqNoAnswer::Closed)
    );
    assert_eq!(closing.shared.lock().live, 0, "its place is free");
    let pids = closing.shared.pids.lock().expect("the pids").clone();
    assert_eq!(pids.len(), 1);
    assert_eq!(
        rustix::process::test_kill_process(pids[0]),
        Err(rustix::io::Errno::SRCH),
        "the helper that closed its output is reaped"
    );
    let cancelled = JqCancel::new();
    cancelled.cancel();
    assert_eq!(
        pool().answer(&request(".", &json!(1)), &cancelled),
        failed(JqNoAnswer::CancelledWaiting)
    );
}

/// Hold that `answer` is the value a helper gives [`HOLD`].
fn held(answer: &[u8]) {
    assert_eq!(value(answer), json!("nika test helper: hold"));
}

/// Asked at once by one caller more than its cap of live helpers, the pool answers every
/// request, and never more than that many helpers live: the one past the cap waits for a free
/// helper. The cap a pool starts with is [`MAX_LIVE_HELPERS`].
#[test]
fn past_its_cap_a_request_waits_for_a_free_helper() {
    assert_eq!(pool().max_live, MAX_LIVE_HELPERS);
    assert_eq!(MAX_LIVE_HELPERS, 16);
    let mut pool = pool().with_keep(2);
    pool.max_live = 2;
    std::thread::scope(|scope| {
        for _ in 0..=pool.max_live {
            let pool = &pool;
            scope.spawn(move || {
                let answer = pool
                    .answer(&request(HOLD, &json!(null)), &JqCancel::new())
                    .expect("an answer");
                held(&answer);
            });
        }
    });
    assert_eq!(
        pool.shared.lock().most_live,
        2,
        "the cap was reached, never passed"
    );
    assert_eq!(
        pool.started(),
        2,
        "the request past the cap took a freed helper"
    );
    assert_eq!((pool.busy(), pool.idle()), (0, 2));
}

/// A request waiting for a free helper leaves its wait when it is cancelled, typed and at once;
/// a cancellable one not cancelled waits on, and is answered once a helper is free.
#[test]
fn a_cancelled_wait_fails_as_cancelled_and_one_not_cancelled_waits_on() {
    let mut pool = pool().with_keep(1);
    pool.max_live = 1;
    std::thread::scope(|scope| {
        let pool = &pool;
        let holding =
            scope.spawn(move || pool.answer(&request(HOLD, &json!(null)), &JqCancel::new()));
        let deadline = Instant::now() + Duration::from_secs(60);
        while pool.busy() == 0 {
            assert!(
                Instant::now() < deadline,
                "the helper never ran the request"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        let cancel = JqCancel::new();
        let listening = cancel.clone();
        let cancelled = scope.spawn(move || pool.answer(&request(".", &json!(1)), &listening));
        let patient = scope.spawn(move || pool.answer(&request(".", &json!(2)), &JqCancel::new()));
        std::thread::sleep(Duration::from_millis(50));
        let asked = Instant::now();
        cancel.cancel();
        assert_eq!(
            cancelled.join().expect("the cancelled request returns"),
            Err(JqNoAnswer::CancelledWaiting)
        );
        assert!(
            asked.elapsed() < Duration::from_millis(400),
            "{:?}",
            asked.elapsed()
        );
        held(
            &holding
                .join()
                .expect("the held request returns")
                .expect("an answer"),
        );
        let answer = patient.join().expect("the patient request returns");
        assert_eq!(value(&answer.expect("an answer")), json!(2));
    });
    assert_eq!(pool.started(), 1, "one helper answered both in turn");
}

/// Numbers at the edges of what JSON carries come back from a helper exactly as the evaluator
/// in this process returns them, written the same, on their own and inside a value: the
/// smallest and the largest double, a negative zero, the largest unsigned 64-bit integer, and
/// two doubles whose shortest decimal text a reader without exact rounding reads one step off.
#[test]
fn edge_numbers_come_back_from_a_helper_as_in_process() {
    let pool = pool().with_keep(1);
    for number in [
        json!(5e-324_f64),
        json!(f64::MAX),
        json!(-0.0_f64),
        json!(u64::MAX),
        json!(51.248_178_375_505_404_f64),
        json!(2.003_039_774_426_776_2e-253_f64),
    ] {
        let text = number.to_string();
        for program in [".", "{n: ., all: [., .]}", "[., tostring]", ".[0]"] {
            let input = if program == ".[0]" {
                json!([number])
            } else {
                number.clone()
            };
            let here = eval(program, &input).expect("in process");
            let answer = pool
                .answer(&request(program, &input), &JqCancel::new())
                .expect("an answer");
            let pooled = value(&answer);
            assert_eq!(
                serde_json::to_string(&pooled).expect("written"),
                serde_json::to_string(&here).expect("written"),
                "{program} on {text}"
            );
            assert_eq!(pooled, here, "{program} on {text}");
        }
    }
    assert_eq!(pool.started(), 1);
}

/// At its cap, a request nothing can cancel does not wait for a free helper: it starts one past
/// the cap, counted among the live ones. On a runtime of one thread, a binding asked while a
/// cancellable request holds the only helper is answered, and the timeout that cancels that
/// request then fires.
#[test]
fn a_request_nothing_can_cancel_starts_a_helper_past_the_cap() {
    let mut pool = pool().with_keep(1);
    pool.max_live = 1;
    let pool = Arc::new(pool);
    let cancel = JqCancel::new();
    let (done, delivered) = std::sync::mpsc::channel();
    let (runtime_pool, held) = (Arc::clone(&pool), cancel.clone());
    let _runtime = std::thread::Builder::new()
        .name("one-thread-runtime".to_owned())
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_time()
                .build()
                .expect("a runtime");
            let outcome = runtime.block_on(one_thread_run(&runtime_pool, held));
            let _ = done.send(outcome);
        })
        .expect("the runtime's thread");
    let outcome = delivered.recv_timeout(Duration::from_secs(30));
    if outcome.is_err() {
        // The runtime's one thread waits: cancel the held request so the test returns cleanly.
        cancel.cancel();
    }
    let (timed_out, binding) = outcome.expect("the runtime's one thread was never held");
    assert_eq!(value(&binding.expect("the binding's answer")), json!(2));
    assert!(timed_out, "the timeout fired");
    assert_eq!(
        pool.shared.lock().most_live,
        2,
        "the binding's helper, past the cap, was counted"
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while pool.busy() > 0 {
        assert!(
            Instant::now() < deadline,
            "the timed-out request never returned"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A request nothing can cancel, whose program never ends, fails once the time it was given
/// passed, and says how long that was: its helper is closed and reaped, its place freed, and the
/// next request gets a new one. One that answers within its time returns its value, and its
/// helper waits for the next.
#[test]
fn a_request_nothing_can_cancel_ends_at_its_time() {
    let pool = pool().with_keep(1);
    let asked = Instant::now();
    let outcome = pool.answer(
        &request("last(repeat(1))", &json!(null)),
        &JqCancel::bounded(Duration::from_secs(2)),
    );
    let took = asked.elapsed();
    assert_eq!(outcome, Err(JqNoAnswer::TimedOut { seconds: 2 }));
    assert!(
        took >= Duration::from_secs(2) && took < Duration::from_secs(20),
        "{took:?}"
    );
    assert_eq!(pool.busy(), 0);
    assert_eq!(pool.shared.lock().live, 0, "its place is free");
    let pids = pool.shared.pids.lock().expect("the pids").clone();
    assert_eq!(pids.len(), 1);
    assert_eq!(
        rustix::process::test_kill_process(pids[0]),
        Err(rustix::io::Errno::SRCH),
        "the helper was reaped"
    );
    for round in 1..=2 {
        let answer = pool
            .answer(
                &request(".a + 1", &json!({"a": 1})),
                &JqCancel::bounded(Duration::from_secs(30)),
            )
            .expect("an answer within its time");
        assert_eq!(value(&answer), json!(2), "round {round}");
        assert_eq!(pool.idle(), 1, "the helper waits for the next request");
    }
    assert_eq!(pool.started(), 2, "one closed, one new for both rounds");
}

/// On a runtime of one thread: a task holds `pool`'s only helper with a request `cancel` cancels
/// when the task's timeout drops it, and meanwhile a binding is asked on the runtime's thread,
/// as the seam asks it, outside any cancellation scope. Whether the timeout fired, and the
/// binding's answer.
async fn one_thread_run(
    pool: &Arc<JqPool>,
    cancel: JqCancel,
) -> (bool, Result<Vec<u8>, JqNoAnswer>) {
    let (holder, listening) = (Arc::clone(pool), cancel.clone());
    let holding = tokio::task::spawn_blocking(move || {
        listening.scope(|| holder.answer(&request(LONG, &json!(null)), &JqCancel::current()))
    });
    let task = async move {
        let _cancels = cancel.on_drop();
        holding.await
    };
    let timed = tokio::time::timeout(Duration::from_millis(500), task);
    let binding = async {
        while pool.busy() == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let current = JqCancel::current();
        assert!(!current.is_cancellable(), "outside any scope");
        pool.answer(&request(".a + 1", &json!({"a": 1})), &current)
    };
    let (timed, binding) = tokio::join!(timed, binding);
    (timed.is_err(), binding)
}

/// Whether the process `pid` no longer runs: no such process, or on Linux one that exited and
/// that its new parent has not reaped yet.
fn gone(pid: rustix::process::Pid) -> bool {
    if rustix::process::test_kill_process(pid) == Err(rustix::io::Errno::SRCH) {
        return true;
    }
    std::fs::read_to_string(format!("/proc/{}/stat", pid.as_raw_nonzero()))
        .ok()
        .and_then(|stat| {
            stat.rsplit_once(") ")
                .map(|(_, rest)| rest.starts_with('Z'))
        })
        .unwrap_or(false)
}

/// What [`a_busy_helper_exits_once_its_parent_changes`] starts as the engine: it holds a helper
/// busy with [`LONG`], says the helper's number, and waits until the test closes it.
#[test]
#[ignore = "the engine the parent-change test starts"]
fn holds_a_busy_helper_as_an_engine() {
    if !set(PARENT) {
        return;
    }
    let pool = pool().with_keep(1);
    std::thread::scope(|scope| {
        let pool = &pool;
        scope.spawn(move || pool.answer(&request(LONG, &json!(null)), &JqCancel::new()));
        while pool.busy() == 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
        let helper = pool.shared.pids.lock().expect("the pids")[0];
        let mut out = std::io::stdout().lock();
        writeln!(out, "\nbusy helper {}", helper.as_raw_nonzero()).expect("stdout");
        out.flush().expect("stdout");
        drop(out);
        loop {
            std::thread::sleep(Duration::from_secs(1));
        }
    });
}

/// A helper busy with a long program exits soon after its parent changes, whatever it was
/// evaluating.
#[test]
#[allow(
    clippy::disallowed_types,
    reason = "the engine this test starts is a child of this test binary"
)]
fn a_busy_helper_exits_once_its_parent_changes() {
    let mut engine = std::process::Command::new(std::env::current_exe().expect("the test binary"))
        .args([
            "--exact",
            "jq_pool::tests::holds_a_busy_helper_as_an_engine",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(PARENT, "1")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("the engine starts");
    let output = engine.stdout.take().expect("its output");
    let (said, heard) = std::sync::mpsc::channel();
    let _reader = std::thread::Builder::new()
        .name("engine-output".to_owned())
        .spawn(move || {
            for line in std::io::BufReader::new(output).lines() {
                let Ok(line) = line else { return };
                if let Some(number) = line.strip_prefix("busy helper ") {
                    let _ = said.send(number.trim().parse::<i32>().ok());
                    return;
                }
            }
        })
        .expect("the reader");
    let helper = heard.recv_timeout(Duration::from_secs(60));
    engine.kill().expect("the engine is told to exit");
    engine.wait().expect("the engine is reaped");
    let helper = helper
        .ok()
        .flatten()
        .and_then(rustix::process::Pid::from_raw)
        .expect("the engine named its busy helper");
    let changed = Instant::now();
    while !gone(helper) && changed.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let lived = changed.elapsed();
    if !gone(helper) {
        // Not left behind, busy, by a failed run of this test.
        let _ = rustix::process::kill_process_group(helper, rustix::process::Signal::KILL);
    }
    assert!(
        lived < Duration::from_secs(5),
        "the helper ran on {lived:?} after its parent changed"
    );
}

/// A pool whose one helper is `/bin/sh` running `script`, waiting `within` for its ready line.
fn shell_pool(script: &str, within: Duration) -> JqPool {
    let mut pool = JqPool::new("/bin/sh", ["-c", script], IDENTITY).with_keep(1);
    pool.ready_within = within;
    pool
}

/// `pool`'s outcome for one request under `cancel`, and how long it took.
fn timed_ask(pool: &JqPool, cancel: &JqCancel) -> (Result<Vec<u8>, JqNoAnswer>, Duration) {
    let asked = Instant::now();
    let outcome = pool.answer(&request(".", &json!(1)), cancel);
    (outcome, asked.elapsed())
}

/// A new helper that writes no ready line within its pool's deadline fails as not started: it
/// is closed and reaped then, and its place freed. A pool waits [`READY_WITHIN`] by default.
#[test]
fn a_helper_not_ready_in_time_is_closed() {
    assert_eq!(READY_WITHIN, Duration::from_secs(10));
    assert_eq!(pool().ready_within, READY_WITHIN);
    let silent = shell_pool("sleep 30", Duration::from_millis(300));
    let (outcome, took) = timed_ask(&silent, &JqCancel::new());
    assert_eq!(outcome, Err(JqNoAnswer::NotStarted));
    assert!(
        took >= Duration::from_millis(300) && took < Duration::from_secs(5),
        "{took:?}"
    );
    closed_and_freed(&silent, "the silent helper");
}

/// A new helper whose ready line names another engine fails as not started at once, long before
/// its deadline: it is closed and reaped, and its place freed.
#[test]
fn a_helper_naming_another_engine_is_closed() {
    let other = shell_pool(
        &format!("printf '{JQ_HELPER_READY} {JQ_HELPER_PROTOCOL} 0.0.1 another\\n'; sleep 30"),
        Duration::from_secs(30),
    );
    let (outcome, took) = timed_ask(&other, &JqCancel::new());
    assert_eq!(outcome, Err(JqNoAnswer::NotStarted));
    assert!(took < Duration::from_secs(5), "{took:?}");
    closed_and_freed(&other, "the helper of another engine");
}

/// A request cancelled while its new helper starts fails as cancelled while waiting, at once:
/// the helper is closed and reaped, and its place freed.
#[test]
fn a_request_cancelled_while_its_helper_starts_closes_that_helper() {
    let slow = shell_pool("sleep 30", Duration::from_secs(30));
    let cancel = JqCancel::new();
    let (outcome, took) = std::thread::scope(|scope| {
        let (slow, listening) = (&slow, cancel.clone());
        let asking = scope.spawn(move || timed_ask(slow, &listening));
        std::thread::sleep(Duration::from_millis(200));
        cancel.cancel();
        asking.join().expect("the request returns")
    });
    assert_eq!(outcome, Err(JqNoAnswer::CancelledWaiting));
    assert!(took < Duration::from_secs(5), "{took:?}");
    closed_and_freed(&slow, "the helper whose request was cancelled");
}

/// Hold that `pool` started no helper, frees every place, and that each helper it spawned was
/// reaped.
fn closed_and_freed(pool: &JqPool, what: &str) {
    assert_eq!(pool.started(), 0, "{what}");
    assert_eq!(pool.shared.lock().live, 0, "{what}: its place is free");
    let pids = pool.shared.pids.lock().expect("the pids").clone();
    assert_eq!(pids.len(), 1, "{what}");
    for pid in pids {
        assert_eq!(
            rustix::process::test_kill_process(pid),
            Err(rustix::io::Errno::SRCH),
            "{what}: reaped"
        );
    }
}

/// A pool's helpers are `/proc/self/exe` on Linux when it reads, so a binary replaced in place
/// keeps starting its own helpers; otherwise, and elsewhere, the path this process reads for its
/// binary; with neither, no binary at all.
#[test]
fn the_helpers_binary_is_proc_self_exe_on_linux_when_it_reads() {
    let installed = PathBuf::from("/opt/nika/bin/nika");
    let current = || Ok(installed.clone());
    let lost = || Err(std::io::Error::other("no path"));
    let reads = |_: &Path| Ok(PathBuf::from("/opt/nika/bin/nika"));
    let unread = |_: &Path| Err(std::io::Error::other("no /proc"));
    let proc_exe = Some(PathBuf::from("/proc/self/exe"));
    assert_eq!(binary_on("linux", reads, current).ok(), proc_exe);
    assert_eq!(
        binary_on("linux", unread, current).ok(),
        Some(installed.clone())
    );
    assert!(binary_on("linux", unread, lost).is_err());
    assert_eq!(
        binary_on("macos", reads, current).ok(),
        Some(installed.clone())
    );
    assert!(binary_on("macos", reads, lost).is_err());
    let here = JqPool::this_binary().expect("this binary");
    if cfg!(target_os = "linux") {
        assert_eq!(Some(here), proc_exe);
    } else {
        assert_eq!(here, std::env::current_exe().expect("the test binary"));
    }
}

/// A waiting helper that another reaper took is released untouched when the pool looks at it:
/// marked reaped, its group no longer owned, so nothing the pool sends reaches whatever its
/// number names now.
#[test]
fn a_waiting_helper_another_reaper_took_is_released_untouched() {
    let pool = shell_pool(
        &format!("printf '{JQ_HELPER_READY} {JQ_HELPER_PROTOCOL} {IDENTITY}\\n'; sleep 30"),
        READY_WITHIN,
    );
    let (mut helper, new) = pool.take(&JqCancel::new()).expect("a helper");
    assert!(new, "a new helper");
    let group = helper.group;
    rustix::process::kill_process_group(group, rustix::process::Signal::KILL).expect("sent");
    rustix::process::waitid(
        rustix::process::WaitId::Pid(group),
        rustix::process::WaitIdOptions::EXITED,
    )
    .expect("reaped here, outside the pool");
    assert!(!helper.running());
    assert!(helper.reaped, "marked reaped");
    assert_eq!(
        crate::process::groups::OWNED.signal(group, rustix::process::Signal::CONT),
        None,
        "its group is no longer owned"
    );
}

/// The median of `rounds` medians of `per` runs of `work`, in microseconds.
fn median_micros(rounds: usize, per: usize, mut work: impl FnMut()) -> f64 {
    let mut medians: Vec<u128> = (0..rounds)
        .map(|_| {
            let mut runs: Vec<u128> = (0..per)
                .map(|_| {
                    let started = Instant::now();
                    work();
                    started.elapsed().as_nanos()
                })
                .collect();
            runs.sort_unstable();
            runs[runs.len() / 2]
        })
        .collect();
    medians.sort_unstable();
    #[allow(clippy::cast_precision_loss, reason = "a printed measure")]
    let micros = medians[medians.len() / 2] as f64 / 1000.0;
    micros
}

/// What one evaluation costs through the pool against in process, printed: run in a release
/// build with `--ignored --nocapture`. The pooled one writes its request and reads its answer as
/// the seam does; rounds alternate between the two.
#[test]
#[ignore = "a measurement, printed"]
fn what_a_pooled_evaluation_costs() {
    let pool = pool().with_keep(1);
    let rows: Vec<Value> = (0..1_000_u32)
        .map(|n| json!({ "id": n, "qty": n % 7, "price": 3 + n % 11 }))
        .collect();
    let cases = [
        ("identity", ".", json!(1), 200),
        (
            "map",
            ".a | map(. + 1)",
            json!({ "a": (0..100).collect::<Vec<u32>>() }),
            200,
        ),
        (
            "rows",
            ".rows | map(select(.qty > 1) | {id, total: (.qty * .price)}) | sort_by(.total) | .[0:10]",
            json!({ "rows": rows }),
            50,
        ),
        (
            "tojson-fromjson",
            "tojson | fromjson | .rows | length",
            json!({ "rows": rows }),
            50,
        ),
        ("terms", "[range(100000) | . + 1] | add", json!(null), 10),
    ];
    let mut out = std::io::stderr().lock();
    for (name, program, input, per) in cases {
        let in_process_value = || eval(program, &input).expect(name);
        let pooled_value = || {
            let request = request(program, &input);
            value(&pool.answer(&request, &JqCancel::new()).expect("an answer"))
        };
        for _ in 0..=(per / 4) {
            assert_eq!(pooled_value(), in_process_value(), "{name}");
        }
        let here = || drop(in_process_value());
        let pooled = || drop(pooled_value());
        let (mut in_process, mut in_pool) = (Vec::new(), Vec::new());
        for _ in 0..7 {
            in_process.push(median_micros(1, per, here));
            in_pool.push(median_micros(1, per, pooled));
        }
        in_process.sort_by(f64::total_cmp);
        in_pool.sort_by(f64::total_cmp);
        writeln!(
            out,
            "jq pool cost · {name} · in process median {:.1} µs (fastest round {:.1}) · pooled \
             median {:.1} µs (fastest round {:.1}) · 7 rounds of {per}",
            in_process[3], in_process[0], in_pool[3], in_pool[0]
        )
        .expect("stderr takes a line");
    }
    assert_eq!(
        pool.started(),
        1,
        "one helper served every pooled evaluation"
    );
    // A new helper for one evaluation: started, ready, asked, then closed and reaped.
    let fresh = median_micros(7, 10, || {
        let fresh_pool = super::tests::pool();
        let answer = fresh_pool
            .answer(&request(".", &json!(1)), &JqCancel::new())
            .expect("an answer");
        value(&answer);
    });
    writeln!(
        out,
        "jq pool cost · a new helper per evaluation (this test binary) · median {fresh:.1} µs"
    )
    .expect("stderr takes a line");
}
