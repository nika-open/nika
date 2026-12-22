// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]
// This suite's whole job is the real binary: `Command` is the instrument.
#![allow(clippy::disallowed_types, clippy::disallowed_methods)]

//! The real binary evaluates a run's jq programs in separate helper processes, each the binary
//! itself started in its helper mode (`nika __nika-jq-pool`). A helper first names the engine it
//! belongs to, then answers `nika:jq` calls and `extract:` bindings in turn. A run's programs
//! return their values through a helper, its errors keep their code and their words, and the
//! helper of a task whose timeout passes is closed while the run goes on.

use std::io::{Read, Write as _};
use std::path::Path;
use std::process::{Child, Output, Stdio};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

#[path = "support/hostless.rs"]
mod hostless;

/// The word that starts the binary as a pooled jq helper.
const POOL_WORD: &str = "__nika-jq-pool";

/// How the line a helper writes before it reads its first request starts: the protocol's
/// words and version (`nika_dataflow::jq::JQ_HELPER_PROTOCOL`), then the engine's version (its
/// build follows). Written out, as the bytes a helper of another build must also write.
const READY: &str = concat!("nika jq helper ready 1 ", env!("CARGO_PKG_VERSION"), " ");

/// The binary in `dir`, with a home of its own under it and the keychain off: the run reads
/// and writes nothing of the person who runs the suite.
fn nika(dir: &Path) -> std::process::Command {
    let home = dir.join("home");
    std::fs::create_dir_all(&home).expect("a home");
    let mut command = hostless::command(env!("CARGO_BIN_EXE_nika"));
    command
        .env("HOME", home)
        .env("NIKA_KEYCHAIN", "off")
        .current_dir(dir);
    command
}

/// Every frame `nika run --json` wrote, in order.
fn frames(stdout: &[u8]) -> Vec<Value> {
    String::from_utf8_lossy(stdout)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).unwrap_or_else(|e| panic!("{e}: {line}")))
        .collect()
}

/// The `run_settled` frame `nika run --json` ends with.
fn settled(stdout: &[u8]) -> Value {
    let frames = frames(stdout);
    let settled = frames.last().expect("a verdict frame").clone();
    assert_eq!(settled["kind"], "run_settled", "{frames:#?}");
    settled
}

/// One frame: its payload's length in 8 bytes, big-endian, then the payload.
fn frame(payload: &[u8]) -> Vec<u8> {
    let mut bytes = u64::try_from(payload.len())
        .expect("a length")
        .to_be_bytes()
        .to_vec();
    bytes.extend_from_slice(payload);
    bytes
}

/// A compact JSON `header`, then a newline and `text`.
fn request(header: &Value, text: &str) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(header).expect("a header");
    bytes.push(b'\n');
    bytes.extend_from_slice(text.as_bytes());
    bytes
}

/// Whether the process `pid` no longer runs: no such process, or on Linux one that exited and
/// that its new parent has not reaped yet.
fn gone(pid: u32) -> bool {
    if cfg!(target_os = "linux") {
        return match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Err(_) => true,
            Ok(stat) => stat
                .rsplit_once(") ")
                .is_some_and(|(_, rest)| rest.starts_with('Z')),
        };
    }
    let alive = hostless::command("/bin/kill")
        .args(["-0", &pid.to_string()])
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    !alive
}

/// The binary in its helper mode, busy with a long program, exits within seconds of its parent
/// changing.
#[test]
fn the_binary_in_its_helper_mode_exits_once_its_parent_changes() {
    let dir = tempfile::tempdir().expect("a directory");
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).expect("a home");
    let call = request(
        &json!({"args": {"expression": "reduce range(1e15) as $i (0; .)"}, "run_start_ns": 0}),
        "null",
    );
    std::fs::write(dir.path().join("request"), frame(&call)).expect("the request");
    let mut shell = hostless::command("/bin/sh");
    let mut parent = shell
        .args([
            "-c",
            r#""$0" __nika-jq-pool < request > /dev/null 2>&1 & echo "$!"; wait"#,
            env!("CARGO_BIN_EXE_nika"),
        ])
        .env("HOME", home)
        .env("NIKA_KEYCHAIN", "off")
        .current_dir(dir.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the shell starts");
    let mut said = String::new();
    let mut output = parent.stdout.take().expect("its output");
    let mut byte = [0_u8; 1];
    while output.read(&mut byte).expect("its output") == 1 && byte[0] != b'\n' {
        said.push(char::from(byte[0]));
    }
    let helper: u32 = said.trim().parse().expect("the helper's number");
    // The helper reads its request and evaluates it.
    std::thread::sleep(Duration::from_secs(1));
    assert!(!gone(helper), "the helper is busy");
    parent.kill().expect("the shell is told to exit");
    parent.wait().expect("the shell is reaped");
    let changed = Instant::now();
    while !gone(helper) && changed.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let lived = changed.elapsed();
    if !gone(helper) {
        // Not left behind, busy, by a failed run of this test.
        let _ = hostless::command("/bin/kill")
            .args(["-9", &helper.to_string()])
            .status();
    }
    assert!(
        lived < Duration::from_secs(5),
        "the helper ran on {lived:?} after its parent changed"
    );
}

/// The binary in its helper mode says it is ready, naming its version and build, then answers a
/// `nika:jq` call and an `extract:` binding in turn, and exits cleanly once its input closes.
#[test]
fn the_binary_in_its_helper_mode_answers_both_seams_in_turn() {
    let dir = tempfile::tempdir().expect("a directory");
    let mut helper = nika(dir.path())
        .arg(POOL_WORD)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the helper starts");
    let call = request(
        &json!({"args": {"expression": "map(. + 1)"}, "run_start_ns": 0}),
        "[1,2]",
    );
    let binding = request(
        &json!({"seam": "binding", "name": "b", "program": ".a", "run_start_ns": 0}),
        "{\"a\":7}",
    );
    let mut input = helper.stdin.take().expect("its input");
    input
        .write_all(&[frame(&call), frame(&binding)].concat())
        .expect("the requests");
    drop(input);
    let mut said = Vec::new();
    helper
        .stdout
        .take()
        .expect("its output")
        .read_to_end(&mut said)
        .expect("its answers");
    assert!(helper.wait().expect("it exits").success());
    let at = said
        .iter()
        .position(|byte| *byte == b'\n')
        .expect("a ready line");
    let ready = String::from_utf8_lossy(&said[..at]);
    let build = ready.strip_prefix(READY).expect("the ready line first");
    assert!(
        !build.is_empty() && !build.contains(' '),
        "its build: {ready}"
    );
    let mut rest = &said[at + 1..];
    for value in [json!([2, 3]), json!(7)] {
        let (length, after) = rest.split_at(8);
        let length = usize::try_from(u64::from_be_bytes(length.try_into().expect("8 bytes")))
            .expect("a length");
        let (answer, after) = after.split_at(length);
        let (header, text) = answer.split_at(
            answer
                .iter()
                .position(|byte| *byte == b'\n')
                .expect("a header line"),
        );
        assert_eq!(header, br#"{"value":true}"#);
        assert_eq!(
            serde_json::from_slice::<Value>(&text[1..]).expect("a value"),
            value
        );
        rest = after;
    }
    assert!(rest.is_empty(), "two answers and nothing more");
}

/// Whether a process with `pid` exists.
fn exists(pid: u32) -> bool {
    std::process::Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "pid="])
        .output()
        .is_ok_and(|listed| !String::from_utf8_lossy(&listed.stdout).trim().is_empty())
}

/// The children of `parent` that run the `nika` binary, by pid: named by its path, or `exe`
/// where Linux names a process started from `/proc/self/exe`.
fn nika_children(parent: u32) -> Vec<u32> {
    let listed = std::process::Command::new("ps")
        .args(["-A", "-o", "pid=,ppid=,comm="])
        .output()
        .expect("ps runs");
    String::from_utf8_lossy(&listed.stdout)
        .lines()
        .filter_map(|line| {
            // Two numbers, then the binary's path whole: a path may hold a space.
            let (child, rest) = line.trim_start().split_once(char::is_whitespace)?;
            let (its_parent, binary) = rest.trim_start().split_once(char::is_whitespace)?;
            let binary = binary.trim();
            let named = binary.ends_with("nika") || binary == "exe";
            (its_parent.parse::<u32>().ok()? == parent && named).then(|| child.parse().ok())?
        })
        .collect()
}

/// The permits of a workflow that runs `nika:jq` and holds its run with a shell command.
const PERMITS: &str = "permits:\n  tools: [\"nika:jq\"]\n  exec: true\n";

/// The task that keeps a run going for two seconds once `after` settled, whatever happened: a
/// helper the run started meanwhile waits in its pool, a child of the run's process.
fn hold_after(after: &str) -> String {
    format!("  hold:\n    after: {{ {after}: terminal }}\n    exec: {{ shell: \"sleep 2\" }}\n")
}

/// `nika run <name> --json` going on in `dir`, with its stdout and its stderr, read while it
/// writes them: a run's journal can be larger than a pipe holds, and a run nobody reads waits.
fn start_run(dir: &Path, name: &str) -> (Child, [JoinHandle<Vec<u8>>; 2]) {
    fn read(mut pipe: impl Read + Send + 'static) -> JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut said = Vec::new();
            pipe.read_to_end(&mut said).expect("its output");
            said
        })
    }
    let mut run = nika(dir)
        .args(["run", name, "--json"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the run starts");
    let stdout = read(run.stdout.take().expect("its stdout"));
    let stderr = read(run.stderr.take().expect("its stderr"));
    (run, [stdout, stderr])
}

/// What a run [`start_run`] started wrote, and how it ended.
fn ended(mut run: Child, outputs: [JoinHandle<Vec<u8>>; 2]) -> Output {
    let status = run.wait().expect("the run ends");
    let [stdout, stderr] = outputs.map(|output| output.join().expect("its output is read"));
    Output {
        status,
        stdout,
        stderr,
    }
}

/// `source` written to `dir` as `name`, checked, then run with `--json`, and the helpers the
/// run's process started: every child running the `nika` binary seen while it ran.
fn run_seeing_helpers(dir: &Path, name: &str, source: &str) -> (Output, Vec<u32>) {
    std::fs::write(dir.join(name), source).expect("the workflow");
    let checked = nika(dir)
        .args(["check", name])
        .output()
        .expect("check runs");
    assert!(
        checked.status.success(),
        "check passes it\n{}{}",
        String::from_utf8_lossy(&checked.stdout),
        String::from_utf8_lossy(&checked.stderr)
    );
    let (mut run, outputs) = start_run(dir, name);
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut helpers = Vec::new();
    while run.try_wait().expect("the run is looked at").is_none() && Instant::now() < deadline {
        for helper in nika_children(run.id()) {
            if !helpers.contains(&helper) {
                helpers.push(helper);
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if run.try_wait().expect("the run is looked at").is_none() {
        // Not left behind by a failed run of this test.
        let _ = run.kill();
    }
    (ended(run, outputs), helpers)
}

/// A run's programs return their values through a helper the run started: a `nika:jq` task's,
/// and an `extract:` binding's over the output of a task that evaluates no jq. Each is the
/// only jq evaluation of its run.
#[test]
fn a_runs_programs_return_their_values_through_a_helper() {
    for (task, body, outputs, expected) in [
        (
            "plain",
            "invoke:\n      \
               tool: \"nika:jq\"\n      \
               args: { input: [1, 2], expression: 'map(. + 1)' }\n",
            "  value: '${{ tasks.plain.output }}'\n",
            json!({"value": [2, 3]}),
        ),
        (
            "counted",
            "exec: { shell: \"echo 7\", decode: json }\n    \
             extract:\n      \
               double: '. * 2'\n",
            "  double: '${{ tasks.counted.double }}'\n",
            json!({"double": 14}),
        ),
    ] {
        let dir = tempfile::tempdir().expect("a directory");
        let source = format!(
            "nika: {task}\n{PERMITS}tasks:\n  {task}:\n    {body}{}outputs:\n{outputs}",
            hold_after(task)
        );
        let (ran, helpers) = run_seeing_helpers(dir.path(), "values.nika", &source);
        assert_eq!(ran.status.code(), Some(0), "{task}: {ran:?}");
        let settled = settled(&ran.stdout);
        assert_eq!(settled["status"], "succeeded", "{settled}");
        assert_eq!(settled["outputs"], expected, "{settled}");
        assert_eq!(helpers.len(), 1, "{task}: one helper evaluated it");
    }
}

/// An error raised in a helper the run started keeps its code and its words: a `nika:jq` task's
/// (`NIKA-BUILTIN-JQ-001`) and an `extract:` binding's (`NIKA-VAR-004`, named), each the only jq
/// evaluation of its run.
#[test]
fn an_error_raised_in_a_helper_keeps_its_code_and_its_words() {
    for (task, code, words, body) in [
        (
            "raised",
            "NIKA-BUILTIN-JQ-001",
            ["", "the words of this jq error"],
            "invoke:\n      \
               tool: \"nika:jq\"\n      \
               args: { input: null, expression: 'error(\"the words of this jq error\")' }\n",
        ),
        (
            "bound",
            "NIKA-VAR-004",
            [
                "output binding `total` · ",
                "the words of this binding error",
            ],
            "exec: { shell: \"echo 1\", decode: json }\n    \
             extract:\n      \
               total: 'error(\"the words of this binding error\")'\n",
        ),
    ] {
        let dir = tempfile::tempdir().expect("a directory");
        let source = format!(
            "nika: {task}\n{PERMITS}tasks:\n  {task}:\n    {body}{}",
            hold_after(task)
        );
        let (ran, helpers) = run_seeing_helpers(dir.path(), "raised.nika", &source);
        assert_eq!(ran.status.code(), Some(1), "a failed run: {ran:?}");
        let settled = settled(&ran.stdout);
        assert_eq!(settled["status"], "failed", "{settled}");
        assert_eq!(settled["error"]["task"], task, "{settled}");
        let failed = frames(&ran.stdout)
            .into_iter()
            .find(|frame| frame["kind"] == "task_failed")
            .expect("a task_failed frame")
            .to_string();
        assert!(
            failed.contains(code) && words.iter().all(|said| failed.contains(said)),
            "{task}: {failed}"
        );
        assert_eq!(helpers.len(), 1, "{task}: one helper evaluated it");
    }
}

/// While a run's `nika:jq` task evaluates, a child of the run's process, the same binary,
/// evaluates it. When the task's timeout passes, that helper is closed while the run still
/// goes on, and the run fails with the timeout's code.
#[test]
fn a_run_evaluates_its_jq_in_a_helper_that_its_timeout_closes() {
    let dir = tempfile::tempdir().expect("a directory");
    let source = format!(
        "nika: long\n{PERMITS}tasks:\n  \
           long:\n    \
             timeout: 3s\n    \
             invoke:\n      \
               tool: \"nika:jq\"\n      \
               args: {{ input: null, expression: 'reduce range(1e15) as $i (0; .)' }}\n{}",
        hold_after("long").replace("sleep 2", "sleep 6")
    );
    std::fs::write(dir.path().join("long.nika"), source).expect("the workflow");
    let (mut run, outputs) = start_run(dir.path(), "long.nika");
    let deadline = Instant::now() + Duration::from_secs(60);
    let helpers = loop {
        let helpers = nika_children(run.id());
        let over = run.try_wait().expect("the run is looked at").is_some();
        if !helpers.is_empty() || over || Instant::now() > deadline {
            break helpers;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    if helpers.len() != 1 {
        // Not left behind, busy, by a failed run of this test.
        let _ = run.kill();
        let _ = run.wait();
    }
    assert_eq!(helpers.len(), 1, "one helper evaluated the task");
    let deadline = Instant::now() + Duration::from_secs(30);
    while exists(helpers[0]) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    let closed = !exists(helpers[0]);
    let running = run.try_wait().expect("the run is looked at").is_none();
    if !closed {
        // Not left behind, busy, by a failed run of this test.
        let _ = run.kill();
    }
    let ran = ended(run, outputs);
    assert!(closed, "the helper is closed");
    assert!(running, "the run still went on once its helper was closed");
    assert_eq!(ran.status.code(), Some(1), "a failed run: {ran:?}");
    let settled = settled(&ran.stdout);
    assert_eq!(settled["error"]["task"], "long", "{settled}");
    assert!(
        settled.to_string().contains("NIKA-TIMEOUT-001"),
        "{settled}"
    );
}
