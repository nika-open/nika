// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `nika session --json`, the real binary (ADR-148): the same Session as bare `nika`, NDJSON on
//! stdio, keyless. An isolated HOME and an empty environment: no kept choice, no provider, the
//! intent reaches the deterministic compiler.
#![allow(clippy::expect_used, clippy::panic, clippy::disallowed_types)]

use std::io::{BufRead as _, BufReader, Write as _};
use std::path::Path;
use std::process::{Child, Command, Stdio};

use serde_json::{Value, json};

#[path = "support/loopback_model.rs"]
#[allow(
    dead_code,
    reason = "the machine suite keeps the plain loopback, not its scripted reading"
)]
mod loopback_model;
use loopback_model::{CHOICE, Model, SAID};

const COPY: &str = "Read ./notes/brief.md and write it to ./out/copy.md";
/// A line only an intelligence answers, in words.
const CHAT: &str = "hello there, how are you today?";

#[test]
fn the_machine_door_opens_proposes_saves_and_closes_on_stdin_end() {
    let project = tempfile::tempdir().expect("project");
    let home = tempfile::tempdir().expect("home");
    std::fs::create_dir_all(project.path().join("notes")).expect("notes");
    std::fs::write(
        project.path().join("notes/brief.md"),
        "# Brief\n\nOctobre — « vite ».\n",
    )
    .expect("brief");
    let mut child = Command::new(env!("CARGO_BIN_EXE_nika"))
        .args(["session", "--json"])
        .current_dir(project.path())
        .env_clear()
        .env("HOME", home.path())
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("nika session --json");
    let mut stdin = child.stdin.take().expect("stdin");
    let mut lines = BufReader::new(child.stdout.take().expect("stdout")).lines();
    let mut next = |kind: &str| -> Value {
        loop {
            let line = lines.next().expect("a frame").expect("utf-8");
            let frame: Value = serde_json::from_str(&line).expect("one JSON object per line");
            assert_eq!(frame["contract"], "nika/session-host@1");
            if frame["frame"] == kind {
                return frame;
            }
        }
    };
    let opened = next("opened");
    assert_eq!(opened["event"], 1);
    let submit = serde_json::json!({
        "contract": "nika/session-host@1", "op": "submit", "command": "c-1",
        "snapshot": opened["snapshot"]["snapshot"], "line": COPY,
    });
    writeln!(stdin, "{submit}").expect("submit");
    let proposed = next("result");
    assert_eq!(proposed["outcomes"][0]["kind"], "proposal", "{proposed}");
    let path = proposed["snapshot"]["work"]["candidate"]["files"][0]["path"]
        .as_str()
        .expect("path")
        .to_owned();
    assert!(
        !project.path().join(&path).exists(),
        "nothing lands before the yes"
    );
    let yes = serde_json::json!({
        "contract": "nika/session-host@1", "op": "submit", "command": "c-2",
        "snapshot": proposed["snapshot"]["snapshot"], "line": "yes",
    });
    writeln!(stdin, "{yes}").expect("yes");
    let saved = next("result");
    assert_eq!(
        saved["snapshot"]["work"]["saved"]["workflow"],
        path.as_str(),
        "{saved}"
    );
    assert!(
        project.path().join(&path).exists(),
        "the yes saved the previewed bytes"
    );
    assert!(
        !project.path().join("out/copy.md").exists(),
        "Save is never a Run"
    );
    drop(stdin);
    let closed = next("closed");
    assert!(closed["event"].as_u64() > saved["event"].as_u64());
    assert!(child.wait().expect("exit").success());
}

/// The first frame of `nika session --json` plus `extra`, in an isolated HOME and an empty
/// environment, with stdin closed; and the exit.
fn first_frame(extra: &[&str], project: &std::path::Path, home: &std::path::Path) -> (Value, bool) {
    let out = Command::new(env!("CARGO_BIN_EXE_nika"))
        .args(["session", "--json"])
        .args(extra)
        .current_dir(project)
        .env_clear()
        .env("HOME", home)
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .expect("nika session --json");
    let stdout = String::from_utf8(out.stdout).expect("utf-8");
    let line = stdout.lines().next().expect("a first frame");
    let frame: Value = serde_json::from_str(line).expect("one JSON object per line");
    assert_eq!(frame["contract"], "nika/session-host@1");
    (frame, out.status.success())
}

/// The opener names this conversation's intelligence on the command line, in the census's own
/// words: it holds for this conversation and the operator's kept choice is never written; words
/// the census does not read open nothing. The native identity advertises the word.
#[test]
fn the_machine_door_opens_with_the_conversation_s_named_choice() {
    let project = tempfile::tempdir().expect("project");
    let home = tempfile::tempdir().expect("home");
    let (opened, _) = first_frame(&["--intelligence", "4"], project.path(), home.path());
    assert_eq!(opened["frame"], "opened", "{opened}");
    let selected = &opened["snapshot"]["work"]["intelligence"]["selected"];
    assert_eq!(selected["kind"], "none", "{opened}");
    assert_eq!(selected["scope"], "conversation", "{opened}");
    let (refused, success) = first_frame(&["--intelligence=9"], project.path(), home.path());
    assert_eq!(refused["frame"], "refused", "{refused}");
    assert_eq!(refused["error"], "session_unavailable", "{refused}");
    assert!(!success, "a refused open is not a success");
    let kept = nika_session::intelligence::UserIntelligencePreference::path_under(home.path());
    assert!(!kept.exists(), "the operator's choice is never written");
    // A misplaced `--fix` is not the machine door's: the front door teaches it, as before.
    let misplaced = Command::new(env!("CARGO_BIN_EXE_nika"))
        .args(["session", "--json", "--fix"])
        .current_dir(project.path())
        .env_clear()
        .env("HOME", home.path())
        .stdin(Stdio::null())
        .output()
        .expect("nika session --json --fix");
    let taught = String::from_utf8(misplaced.stdout).expect("utf-8");
    assert!(taught.contains("nika check --fix"), "{taught}");
    assert_eq!(misplaced.status.code(), Some(2), "{taught}");
    let identity = Command::new(env!("CARGO_BIN_EXE_nika"))
        .arg("--sdk-identity")
        .current_dir(project.path())
        .env_clear()
        .env("HOME", home.path())
        .output()
        .expect("identity");
    let identity: Value = serde_json::from_slice(&identity.stdout).expect("identity JSON");
    let words = identity["supportedCapabilities"].as_array().expect("words");
    assert!(
        words.contains(&Value::from("sessionIntelligence")),
        "{identity}"
    );
    // The doors' steer and follow_up, which this door takes: a client finds them before it sends.
    assert!(
        words.contains(&Value::from("sessionSteering")),
        "{identity}"
    );
    // A reply bound to one question (`answer`, `delegate`), which this door takes too.
    assert!(
        words.contains(&Value::from("sessionQuestion")),
        "{identity}"
    );
}

/// One `submit` command of the contract: `line` typed against the snapshot `snapshot` names.
fn submit_line(command: &str, snapshot: &Value, line: &str) -> Value {
    json!({
        "contract": "nika/session-host@1", "op": "submit", "command": command,
        "snapshot": snapshot, "line": line,
    })
}

/// `nika session --json` in `project`, keyless, its HOME keeping the loopback `model` as the
/// intelligence and its environment naming the release root `release`, when there is one, as the
/// knowledge override.
fn machine_door(project: &Path, home: &Path, release: Option<&Path>, model: &Model) -> Child {
    Model::chosen_in(home);
    Command::new(env!("CARGO_BIN_EXE_nika"))
        .args(["session", "--json"])
        .current_dir(project)
        .env_clear()
        .env("HOME", home)
        .env("PATH", "/usr/bin:/bin")
        .env("NIKA_KEYCHAIN", "off")
        .envs(release.map(|release| ("NIKA_KNOWLEDGE", release)))
        .env("NIKA_VLLM_BASE_URL", model.base())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("nika session --json")
}

/// A historical knowledge override on the machine door (`NIKA_KNOWLEDGE` naming a release root
/// that carries no trusted identity): the opening snapshot types the refusal, a line that would
/// reach the model waits in `knowledge_choice` with its exact words and reaches no model, and
/// `/knowledge embedded`, submitted like any line, resumes it once under the embedded release.
#[test]
fn the_machine_door_holds_a_line_under_a_refused_override_and_resumes_it_once() {
    let project = tempfile::tempdir().expect("project");
    let home = tempfile::tempdir().expect("home");
    let release = tempfile::tempdir().expect("an old release root");
    let model = Model::start();
    let mut child = machine_door(project.path(), home.path(), Some(release.path()), &model);
    let mut stdin = child.stdin.take().expect("stdin");
    let mut lines = BufReader::new(child.stdout.take().expect("stdout")).lines();
    let mut next = |kind: &str| -> Value {
        loop {
            let line = lines.next().expect("a frame").expect("utf-8");
            let frame: Value = serde_json::from_str(&line).expect("one JSON object per line");
            if frame["frame"] == kind {
                return frame;
            }
        }
    };
    let opened = next("opened");
    let refused = &opened["snapshot"]["work"]["knowledge"];
    assert_eq!(refused["state"], "refused", "{opened}");
    assert_eq!(refused["code"], "ADMISSION_UNTRUSTED", "{opened}");
    assert_eq!(refused["by"], "environment", "{opened}");
    let release_path = release.path().display().to_string();
    assert!(
        !refused.to_string().contains(&release_path),
        "the typed state names no host path: {refused}"
    );
    let first = submit_line("c-1", &opened["snapshot"]["snapshot"], CHAT);
    writeln!(stdin, "{first}").expect("submit");
    let held = next("result");
    assert_eq!(held["outcomes"][0]["kind"], "ask", "{held}");
    let words = held["outcomes"][0]["text"].as_str().expect("words");
    assert!(
        words.contains("this message reached no model and waits"),
        "{words}"
    );
    assert!(
        words.contains("`/knowledge embedded`") && !words.contains("--no-knowledge"),
        "{words}"
    );
    assert_eq!(
        held["snapshot"]["work"]["waiting"],
        json!({"kind": "knowledge_choice", "line": CHAT})
    );
    assert!(model.bodies().is_empty(), "no model request while it waits");
    let choice = submit_line("c-2", &held["snapshot"]["snapshot"], "/knowledge embedded");
    writeln!(stdin, "{choice}").expect("the choice");
    let resumed = next("result");
    assert_eq!(resumed["outcomes"][0]["kind"], "resumed", "{resumed}");
    assert_eq!(resumed["outcomes"][1]["kind"], "reply", "{resumed}");
    assert_eq!(resumed["outcomes"][1]["text"], SAID, "{resumed}");
    let knowledge = &resumed["snapshot"]["work"]["knowledge"];
    assert_eq!(
        (&knowledge["state"], &knowledge["source"], &knowledge["by"]),
        (
            &json!("admitted"),
            &json!("embedded"),
            &json!("conversation")
        ),
        "{resumed}"
    );
    assert_eq!(
        resumed["snapshot"]["work"]["waiting"],
        json!({"kind": "free"})
    );
    let bodies = model.bodies();
    assert_eq!(bodies.len(), 1, "the held line, once: {bodies:#?}");
    assert!(
        bodies[0].to_string().contains("how are you today"),
        "{}",
        bodies[0]
    );
    drop(stdin);
    next("closed");
    assert!(child.wait().expect("exit").success());
    let kept = nika_session::intelligence::UserIntelligencePreference::path_under(home.path());
    assert_eq!(
        std::fs::read_to_string(kept).expect("the kept choice"),
        CHOICE,
        "the intelligence choice is unchanged"
    );
}

/// A run refused before it started: the reason the person reads in its result is in the request
/// the author receives with their next line, so that it never guesses another.
#[test]
fn the_author_is_told_why_a_run_was_refused_before_it_started() {
    let project = tempfile::tempdir().expect("project");
    let home = tempfile::tempdir().expect("home");
    let model = Model::start();
    let costly = "nika: costly\nmodel: deepseek/deepseek-v4-pro\ntasks:\n  draft:\n    infer: { prompt: \"Write one line.\", max_tokens: 100000 }\n";
    std::fs::write(project.path().join("costly.nika"), costly).expect("costly");
    let set = "nika: demo\nceiling: 0.05\n";
    std::fs::write(project.path().join("nika.yaml"), set).expect("the project's ceiling");
    let mut child = machine_door(project.path(), home.path(), None, &model);
    let mut stdin = child.stdin.take().expect("stdin");
    let mut lines = BufReader::new(child.stdout.take().expect("stdout")).lines();
    let mut next = |kind: &str| -> Value {
        loop {
            let line = lines.next().expect("a frame").expect("utf-8");
            let frame: Value = serde_json::from_str(&line).expect("one JSON object per line");
            if frame["frame"] == kind {
                return frame;
            }
        }
    };
    let opened = next("opened");
    let run = submit_line("c-1", &opened["snapshot"]["snapshot"], "run costly.nika");
    writeln!(stdin, "{run}").expect("run");
    let refused = next("result");
    let said = (refused["outcomes"][1]["text"].as_str()).expect("the observation");
    let reason = (said.lines().nth(1))
        .unwrap_or_else(|| panic!("the result says why: {refused}"))
        .trim();
    assert!(model.bodies().is_empty(), "no model was asked yet");
    let why = submit_line("c-2", &refused["snapshot"]["snapshot"], CHAT);
    writeln!(stdin, "{why}").expect("why");
    next("result");
    let told = json!(reason).to_string();
    let told = |body: &Value| body.to_string().contains(told.trim_matches('"'));
    let bodies = model.bodies();
    assert!(bodies.iter().any(told), "{reason}: {bodies:#?}");
    drop(stdin);
    next("closed");
    assert!(child.wait().expect("exit").success());
}

/// `nika` with `args` in an isolated HOME and an empty environment, stdin closed.
fn nika_in(args: &[&str], project: &Path, home: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_nika"))
        .args(args)
        .current_dir(project)
        .env_clear()
        .env("HOME", home)
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::null())
        .output()
        .expect("nika")
}

/// The door's one-line description, as `nika --help` and `nika session --help` both print it.
const SESSION_ABOUT: &str = "Open the Session as NDJSON on stdio, for an app that drives it";

/// `nika session --help` teaches the lines the door reads: its example is a command the contract's
/// own reader accepts, each op is named with the fields it takes, and the handle a line carries
/// is said to come from the frames the door writes.
#[test]
fn the_session_help_teaches_the_commands_the_door_reads() {
    use nika_session_host::Command as Line;
    let project = tempfile::tempdir().expect("project");
    let home = tempfile::tempdir().expect("home");
    let out = nika_in(&["session", "--help"], project.path(), home.path());
    let help = String::from_utf8(out.stdout).expect("utf-8");
    let example = (help.lines().map(str::trim))
        .find(|line| line.starts_with("{\"contract\""))
        .unwrap_or_else(|| panic!("the help shows one command: {help}"));
    let read = Line::parse(example.as_bytes()).expect("the door reads the help's own example");
    assert!(matches!(read, Line::Submit { .. }), "{read:?}");
    // Each op as the help lists it, with the fields the reader requires of it.
    for (op, fields) in [
        ("submit", "command, snapshot, line"),
        ("answer", "command, snapshot, question, line"),
        ("delegate", "command, snapshot, question"),
        ("stop", "command"),
        ("steer", "command, line"),
        ("follow_up", "command, line"),
        ("close", ""),
        ("snapshot", ""),
        ("details", ""),
    ] {
        let row = (help.lines().map(str::trim))
            .find(|line| line.split_whitespace().next() == Some(op))
            .unwrap_or_else(|| panic!("`{op}` is not taught: {help}"));
        assert!(row.contains(fields), "{op}: {row}");
        let mut line = serde_json::json!({"contract": "nika/session-host@1", "op": op});
        for field in fields.split(", ").filter(|field| !field.is_empty()) {
            line[field] = serde_json::json!("x1");
        }
        let line = line.to_string();
        assert!(Line::parse(line.as_bytes()).is_ok(), "{line}");
    }
    assert!(help.contains("snapshot.snapshot"), "{help}");
}

/// #2121 · `nika session --help` and `-h` print the door's usage, flags and exits and exit 0:
/// help opens no Session, so no frame reaches stdout. `nika --help` names the door on its own
/// row. A line that is not the door's opens nothing and exits 2: bare `nika session`, and a line
/// clap reads that the door does not take (a trailing `--`).
#[test]
fn the_session_help_names_the_door_and_opens_nothing() {
    let project = tempfile::tempdir().expect("project");
    let home = tempfile::tempdir().expect("home");
    for flag in ["--help", "-h"] {
        let out = nika_in(&["session", flag], project.path(), home.path());
        let help = String::from_utf8(out.stdout).expect("utf-8");
        assert_eq!(out.status.code(), Some(0), "nika session {flag}:\n{help}");
        assert!(help.starts_with(SESSION_ABOUT), "{help}");
        assert!(
            help.contains("\nUsage: nika session [OPTIONS] --json\n"),
            "{help}"
        );
        assert!(help.contains("--intelligence <WORDS>"), "{help}");
        assert!(
            help.contains(
                "exit codes · 0 the Session's log closed · 2 the command line is not the door's"
            ),
            "{help}"
        );
        assert!(
            !help.contains(r#""frame":"opened""#),
            "help opens no Session: {help}"
        );
    }
    let page = nika_in(&["--help"], project.path(), home.path());
    let page_text = String::from_utf8(page.stdout).expect("utf-8");
    assert_eq!(page.status.code(), Some(0), "{page_text}");
    assert!(
        page_text.contains(&format!("\nnika session      {SESSION_ABOUT}\n")),
        "{page_text}"
    );
    // Bare `nika session` is clap's: the door's one required flag is missing.
    let bare = nika_in(&["session"], project.path(), home.path());
    let said = String::from_utf8(bare.stderr).expect("utf-8");
    assert_eq!(bare.status.code(), Some(2), "{said}");
    assert!(
        said.starts_with("error: the following required arguments were not provided:\n  --json\n"),
        "{said}"
    );
    assert!(bare.stdout.is_empty(), "no frame");
    let trailing = nika_in(
        &["session", "--json", "--intelligence", "2 mistral", "--"],
        project.path(),
        home.path(),
    );
    let said = String::from_utf8(trailing.stderr).expect("utf-8");
    assert_eq!(trailing.status.code(), Some(2), "{said}");
    assert!(
        said.starts_with("nika session: this command line opens no Session\n"),
        "{said}"
    );
    assert!(
        said.contains("the door: nika session --json --intelligence '2 mistral' "),
        "{said}"
    );
    assert!(trailing.stdout.is_empty(), "no frame");
    // No Session opened on any of these lines: nothing was written under HOME.
    let written: Vec<std::path::PathBuf> = std::fs::read_dir(home.path())
        .expect("the test HOME")
        .map(|entry| entry.expect("a HOME entry").path())
        .collect();
    assert!(written.is_empty(), "no Session opened: {written:?}");
}
