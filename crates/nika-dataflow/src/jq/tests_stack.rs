// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The binding seam on its guarded stack: a binding whose program recurses too deep fails with
//! `NIKA-VAR-004` and says what to do, on a thread of any size, and the process lives; what the
//! bound on a program's text admits still evaluates. Each test runs in a child: a regression
//! fails the test, never the test runner.

use std::fmt::Write as _;

use nika_cap::JqClock;
use nika_types::timestamp::Timestamp;
use serde_json::{Value, json};

use super::child::{self, THREAD_STACKS, deep_shapes, on_thread};
use super::eval_binding;
use crate::errors::DataflowError;

fn eval(program: &str, input: &Value) -> Result<Value, DataflowError> {
    let clock = JqClock::at(Timestamp::from_unix_ns(1_700_000_000_125_000_000));
    eval_binding("deep", program, input, clock)
}

/// Each deep shape, bound to an output on a thread of each size: a `NIKA-VAR-004` that names
/// the binding, the stack one evaluation is given and the repair, and that no retry mends.
#[test]
fn a_binding_that_recurses_too_deep_is_a_typed_failure_on_a_thread_of_any_size() {
    if !child::is_child() {
        child::passes(concat!(
            module_path!(),
            "::a_binding_that_recurses_too_deep_is_a_typed_failure_on_a_thread_of_any_size"
        ));
        return;
    }
    for stack in THREAD_STACKS {
        on_thread(stack, move || {
            for (shape, program, input) in deep_shapes() {
                let err = eval(program, &input).expect_err(shape);
                let DataflowError::OutputBinding { code, message } = &err else {
                    panic!("{shape}: {err:?}");
                };
                assert_eq!(*code, "NIKA-VAR-004", "{shape}");
                assert_eq!(err.spec_code(), "NIKA-VAR-004", "{shape}");
                assert!(
                    message.starts_with(
                        "output binding `deep` · jq evaluation stopped — the program recursed \
                         deeper than the 16 MiB of stack one jq evaluation is given"
                    ) && message.ends_with("or split the step across tasks"),
                    "{shape} on a {stack}-byte thread: {message}"
                );
                assert!(
                    !nika_error::traits::NikaErrorCode::is_transient(&err),
                    "{shape}"
                );
            }
            // The thread is whole: the next binding evaluates.
            assert_eq!(eval(".a + 1", &json!({ "a": 1 })).ok(), Some(json!(2)));
        });
    }
}

/// `n` definitions, each one more than the one before: `def f0: 0; def f1: f0 + 1; … ; f(n-1)`.
fn chain(n: usize) -> String {
    let mut program = String::from("def f0: 0; ");
    for k in 1..n {
        write!(program, "def f{k}: f{} + 1; ", k - 1).expect("a string takes text");
    }
    write!(program, "f{}", n - 1).expect("a string takes text");
    program
}

/// What the bound on a program's text admits is not what the guard stops: the longest chain of
/// definitions that bound admits evaluates to its length, and a recursion a hundred levels deep
/// returns, on a thread far smaller than either needed before the evaluation had a stack of its
/// own.
#[test]
fn what_the_text_bound_admits_evaluates_on_a_thread_of_any_size() {
    if !child::is_child() {
        child::passes(concat!(
            module_path!(),
            "::what_the_text_bound_admits_evaluates_on_a_thread_of_any_size"
        ));
        return;
    }
    let longest = (2..1_000)
        .take_while(|&n| nika_cap::jq_program_bound(&chain(n)).is_ok())
        .last()
        .expect("the bound admits a chain");
    assert!(longest >= 100, "the bound admits {longest} definitions");
    assert!(nika_cap::jq_program_bound(&chain(longest + 1)).is_err());
    for stack in THREAD_STACKS {
        on_thread(stack, move || {
            assert_eq!(
                eval(&chain(longest), &json!(null)).ok(),
                Some(json!(longest - 1)),
                "a chain of {longest} definitions on a {stack}-byte thread"
            );
            let down = "def down: if . == 0 then 0 else (. - 1 | down) + 1 end; down";
            assert_eq!(
                eval(down, &json!(100)).ok(),
                Some(json!(100)),
                "a recursion 100 levels deep on a {stack}-byte thread"
            );
        });
    }
}
