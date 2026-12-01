// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `nika:jq` on its guarded stack: a program whose recursion spends it is `NIKA-BUILTIN-JQ-001`
//! with the repair, from a worker of any size, and the isolated helper answers the same failure.
//! `nika:fetch`'s `jq:` extraction calls the same evaluator. The bound on a program's text
//! cannot see these programs: they are short. Each test runs in a child: a regression fails the
//! test, never the test runner.

use super::jq_bound::{CHILD, in_child, last_lines};
use super::{args, both_ways, jq};
use crate::data::{jq_frame, jq_request_bytes, jq_serve, jq_unframe};

/// Programs whose recursion never ends, or goes as deep as their input: a definition, a
/// closure, a recursion over the input and a generator. None is a call in tail position, and
/// each passes the bound on a program's text. The same four as `nika-dataflow`'s guard tests.
fn deep_shapes() -> [(&'static str, &'static str, serde_json::Value); 4] {
    [
        (
            "a definition that calls itself",
            "def f: 1 + f; f",
            serde_json::json!(null),
        ),
        (
            "a closure that calls itself",
            "def apply(f): f + 0; \
             def nest($n): if $n == 0 then 0 else apply(nest($n - 1)) end; \
             nest(1000000)",
            serde_json::json!(null),
        ),
        (
            "a recursion as deep as its input",
            "def down: if . == 0 then 0 else (. - 1 | down) + 1 end; down",
            serde_json::json!(1_000_000),
        ),
        (
            "a generator that recurses",
            "def each: ((1, 2) | each) + 1; each",
            serde_json::json!(null),
        ),
    ]
}

/// What a stopped evaluation says first, and last.
const STOPPED: &str = "jq evaluation stopped — the program recursed deeper than the 16 MiB of \
                       stack one jq evaluation is given";
const REPAIR_END: &str = "or split the step across tasks";

/// Whether this process is the child a test started for itself.
#[allow(
    clippy::disallowed_methods,
    reason = "the test binary reads the one variable it sets on its own child"
)]
fn is_child() -> bool {
    std::env::var_os(CHILD).is_some()
}

/// Run the test at `path` again in a child and hold that the child ran it and passed.
fn passes_in_a_child(path: &str) {
    let child = in_child(path);
    let said = String::from_utf8_lossy(&child.stderr);
    assert!(
        child.status.success(),
        "{path} ended its child ({}): {}",
        child.status,
        last_lines(&said, 6)
    );
    assert!(
        String::from_utf8_lossy(&child.stdout).contains("1 passed"),
        "the child ran {path}"
    );
}

/// Each deep shape, from a thread smaller than any worker, a 1 MiB one and a worker's 2 MiB:
/// `NIKA-BUILTIN-JQ-001`, the stack one evaluation is given and the repair, not transient, no
/// details. The worker lives and evaluates the next call.
#[test]
fn a_jq_program_that_recurses_too_deep_is_a_typed_failure_from_a_worker_of_any_size() {
    if !is_child() {
        passes_in_a_child(concat!(
            module_path!(),
            "::a_jq_program_that_recurses_too_deep_is_a_typed_failure_from_a_worker_of_any_size"
        ));
        return;
    }
    for stack in [256_usize << 10, 1 << 20, 2 << 20] {
        let worker = std::thread::Builder::new()
            .stack_size(stack)
            .spawn(move || {
                for (shape, program, input) in deep_shapes() {
                    assert_eq!(nika_cap::jq_program_bound(program), Ok(()), "{shape}");
                    let err = jq(&args(serde_json::json!({
                        "input": input,
                        "expression": program,
                    })))
                    .expect_err(shape);
                    assert_eq!(err.code, "NIKA-BUILTIN-JQ-001", "{shape}");
                    assert!(
                        err.message.starts_with(STOPPED) && err.message.ends_with(REPAIR_END),
                        "{shape} from a {stack}-byte thread: {}",
                        err.message
                    );
                    assert!(!err.transient, "{shape}: a retry runs the same program");
                    assert!(err.details.is_none(), "{shape}");
                }
                let next = jq(&args(serde_json::json!({
                    "input": { "a": [1, 2] },
                    "expression": ".a | map(. + 1)",
                })));
                assert_eq!(next.ok(), Some(serde_json::json!([2, 3])));
            })
            .expect("the worker starts");
        worker.join().expect("the worker returns");
    }
}

/// The isolated helper evaluates with the same function: its answer to a deep recursion is the
/// builtin's own failure, rendered exactly as the dispatcher renders the in-process one, and a
/// served frame carries it. A helper that this program ended would have answered nothing.
#[test]
fn the_isolated_helper_answers_a_deep_recursion_with_the_builtins_own_failure() {
    if !is_child() {
        passes_in_a_child(concat!(
            module_path!(),
            "::the_isolated_helper_answers_a_deep_recursion_with_the_builtins_own_failure"
        ));
        return;
    }
    for (shape, program, input) in deep_shapes() {
        let call = serde_json::json!({ "input": input, "expression": program });
        let (isolated, in_process) = both_ways(&call, 1_700_000_000_125_000_000);
        assert_eq!(isolated, in_process, "{shape}");
        assert!(
            isolated.contains("NIKA-BUILTIN-JQ-001") && isolated.contains(STOPPED),
            "{shape}: {isolated}"
        );

        let mut request = std::io::Cursor::new(jq_frame(&jq_request_bytes(&call, 0)));
        let mut served = Vec::new();
        jq_serve(&mut request, &mut served, 4 * 1024 * 1024).expect("served");
        let answer: serde_json::Value =
            serde_json::from_slice(jq_unframe(&served).expect("one frame")).expect("an answer");
        assert_eq!(answer["code"], "NIKA-BUILTIN-JQ-001", "{shape}: {answer}");
        assert_eq!(answer["transient"], false, "{shape}: {answer}");
        assert!(
            answer["message"]
                .as_str()
                .is_some_and(|message| message.starts_with(STOPPED)),
            "{shape}: {answer}"
        );
    }
}
