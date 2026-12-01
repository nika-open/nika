// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What the stack tests share. A test of a program that could end its process runs in a child:
//! this test binary, started again for that one test. A regression then fails the test, never
//! the test runner.

use serde_json::{Value, json};

/// The thread stacks an evaluation is asked from: smaller than any the engine uses, the 1 MiB
/// of a small worker and the 2 MiB of a runtime worker.
pub(super) const THREAD_STACKS: [usize; 3] = [256 * 1024, 1024 * 1024, 2 * 1024 * 1024];

/// Programs whose recursion never ends, or goes as deep as their input: a definition, a
/// closure, a recursion over the input and a generator. None is a call in tail position (jaq
/// runs those as a loop), and each passes the bound on a program's text.
pub(super) fn deep_shapes() -> [(&'static str, &'static str, Value); 4] {
    [
        (
            "a definition that calls itself",
            "def f: 1 + f; f",
            json!(null),
        ),
        (
            "a closure that calls itself",
            "def apply(f): f + 0; \
             def nest($n): if $n == 0 then 0 else apply(nest($n - 1)) end; \
             nest(1000000)",
            json!(null),
        ),
        (
            "a recursion as deep as its input",
            "def down: if . == 0 then 0 else (. - 1 | down) + 1 end; down",
            json!(1_000_000),
        ),
        (
            "a generator that recurses",
            "def each: ((1, 2) | each) + 1; each",
            json!(null),
        ),
    ]
}

/// Run `work` on a thread of `stack` bytes and return what it returns.
pub(super) fn on_thread<R: Send + 'static>(
    stack: usize,
    work: impl FnOnce() -> R + Send + 'static,
) -> R {
    std::thread::Builder::new()
        .stack_size(stack)
        .spawn(work)
        .expect("the thread starts")
        .join()
        .expect("the thread returns")
}

/// The variable that tells this test binary it runs as a test's child.
const CHILD: &str = "NIKA_JQ_STACK_CHILD";

/// Whether this process is the child a test started for itself.
#[allow(
    clippy::disallowed_methods,
    reason = "the test binary reads the one variable it sets on its own child"
)]
pub(super) fn is_child() -> bool {
    std::env::var_os(CHILD).is_some()
}

/// Run the test at `path` (its module path and name) again in a child of this test binary, and
/// hold that the child ran exactly that test and that it passed: a child that a signal ended,
/// or that failed, fails the caller with the last lines it said. Returns what the child wrote
/// to its standard error.
#[allow(
    clippy::disallowed_types,
    reason = "a program that ends the child fails this test, never the test runner"
)]
pub(super) fn passes(path: &str) -> String {
    let name = path.split_once("::").map_or(path, |(_, name)| name);
    let child = std::process::Command::new(std::env::current_exe().expect("the test binary"))
        .args(["--exact", name, "--nocapture", "--test-threads=1"])
        .env(CHILD, "1")
        .output()
        .expect("the child starts");
    let said = String::from_utf8_lossy(&child.stderr);
    let lines: Vec<&str> = said.lines().collect();
    let tail = lines[lines.len().saturating_sub(6)..].join(" · ");
    assert!(
        child.status.success(),
        "{name} ended its child ({}): {tail}",
        child.status
    );
    assert!(
        String::from_utf8_lossy(&child.stdout).contains("1 passed"),
        "the child ran {name}: {tail}"
    );
    said.into_owned()
}
