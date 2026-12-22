// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used)]
// This suite executes the real `nika` binary: spawning it is its job.
#![allow(clippy::disallowed_types)]

//! A task whose recorded value holds a secret is masked in the journal, so a resume has no
//! value to serve and runs the task again, and so does the task that received that value.
//! What they do happens a second time: the resume names both before it starts any task.
//! A name of the workflow that spells a secret in another letter case holds none: the journal
//! keeps it, and the resume serves what it served.

use std::path::Path;
use std::process::Output;

use serde_json::Value;

#[path = "support/hostless.rs"]
mod hostless;

/// A made-up secret, and its base64 as the workflow's first task answers it.
const SECRET: &str = "synthetic-secret-1234";
const NOTIFY: &str = r#"nika: notify
permits: { tools: ["nika:jq"] }
secrets:
  token: { source: env, key: NIKA_SYNTHETIC_TEST_SECRET }
tasks:
  plain:
    invoke: { tool: "nika:jq", args: { input: 1, expression: "." } }
  sign:
    after: { plain: success }
    invoke: { tool: "nika:jq", args: { input: 1, expression: '"Basic c3ludGhldGljLXNlY3JldC0xMjM0"' } }
  send:
    with: { said: "${{ tasks.sign.output }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.said }}", expression: "length" } }
  close:
    with: { length: "${{ tasks.send.output }}" }
    when: ${{ with.length > 0 }}
    invoke: { tool: "nika:jq", args: { input: 1, expression: 'error("stop")' } }
"#;

fn nika(room: &Path, secret: &str, args: &[&str]) -> Output {
    hostless::command(env!("CARGO_BIN_EXE_nika"))
        .current_dir(room)
        .env("HOME", room.join(".home"))
        .env("NIKA_KEYCHAIN", "off")
        .env("NIKA_SYNTHETIC_TEST_SECRET", secret)
        .args(args)
        .output()
        .expect("the binary runs")
}

/// The line that names `named`, tasks the resume of `journal` runs again.
fn runs_again(named: &str, journal: &str) -> String {
    format!(
        "nika run: --resume: already succeeded, and run again: {named}. {journal} holds no \
         result it can serve for them (a secret is masked there, bytes were withheld, or it has \
         no resume key). What they do happens again: a paid call is paid again, a question is \
         asked again\n"
    )
}

/// `workflow` run once, its secret `secret`, then resumed from its journal: the first run, the
/// resumed one, and the journal's path as the resume is given it.
fn run_then_resume(workflow: &str, secret: &str) -> (Output, Output, String) {
    let room = tempfile::tempdir().expect("a room");
    let room = room.path();
    std::fs::create_dir_all(room.join(".home")).expect("a home");
    std::fs::write(room.join("job.nika"), workflow).expect("the workflow");
    let run = nika(room, secret, &["run", "job.nika", "--json"]);
    let err = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(1), "{err}");
    let journal = std::fs::read_dir(room.join(".nika/traces"))
        .expect("traces")
        .filter_map(|entry| Some(entry.ok()?.path()))
        .find(|path| path.extension().is_some_and(|ext| ext == "ndjson"))
        .expect("the journal");
    let journal = journal.strip_prefix(room).unwrap_or(&journal);
    let journal = journal.to_string_lossy().into_owned();
    let args = ["run", "job.nika", "--json", "--resume", &journal];
    let again = nika(room, secret, &args);
    (run, again, journal)
}

/// The text of the field `key` of `event`.
fn field<'e>(event: &'e Value, key: &str) -> Option<&'e str> {
    let fields = event["fields"].as_array()?;
    let field = fields.iter().find(|field| field["key"] == key)?;
    field["value"].as_str()
}

/// The events of `kind` in a stream, in order.
fn events(stream: &[u8], kind: &str) -> Vec<Value> {
    String::from_utf8_lossy(stream)
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|event| event["kind"] == kind)
        .collect()
}

/// The tasks `kind` names in a stream of events, in order.
fn tasks(stream: &[u8], kind: &str) -> Vec<String> {
    (events(stream, kind).iter())
        .filter_map(|event| field(event, "task").map(str::to_owned))
        .collect()
}

/// The value `task` completed with in a stream of events.
fn completed(stream: &[u8], task: &str) -> Value {
    let done = events(stream, "task_completed");
    let done = (done.iter()).find(|event| field(event, "task") == Some(task));
    let outcome = done.and_then(|event| field(event, "outcome"));
    let outcome: Value = serde_json::from_str(outcome.expect("an outcome")).expect("JSON");
    outcome["payload"]["value"].clone()
}

#[test]
fn a_resume_names_the_tasks_it_runs_again_before_it_runs_them() {
    let (run, again, journal) = run_then_resume(NOTIFY, SECRET);
    assert_eq!(
        tasks(&run.stdout, "task_completed"),
        ["plain", "sign", "send"]
    );
    let err = String::from_utf8_lossy(&again.stderr);
    // The rule is unchanged: the first task is served, the two others run.
    assert_eq!(tasks(&again.stdout, "task_cache_hit"), ["plain"], "{err}");
    assert_eq!(tasks(&again.stdout, "task_completed"), ["sign", "send"]);
    let said = runs_again("sign · send", &journal);
    assert_eq!(err.matches(&said).count(), 1, "said once:\n{err}");
    assert!(!err.contains(SECRET), "{err}");
}

/// The first task answers a text that holds `said`, the secret `secret` as the journal masks it:
/// the resume makes that value again, never serving the mask to the task that reads it.
fn is_made_again(secret: &str, said: &str) {
    let answer = Value::String(format!("x {said}")).to_string();
    let workflow = NOTIFY.replace(r#""Basic c3ludGhldGljLXNlY3JldC0xMjM0""#, &answer);
    assert_ne!(workflow, NOTIFY);
    let (run, again, journal) = run_then_resume(&workflow, secret);
    assert_eq!(completed(&run.stdout, "sign"), "x ***");
    let err = String::from_utf8_lossy(&again.stderr);
    assert_eq!(tasks(&again.stdout, "task_cache_hit"), ["plain"], "{err}");
    assert_eq!(tasks(&again.stdout, "task_completed"), ["sign", "send"]);
    let named = runs_again("sign · send", &journal);
    assert_eq!(err.matches(&named).count(), 1, "said once:\n{err}");
    // The second task answers the length of what it read.
    let whole = said.chars().count() + "x ".len();
    assert_eq!(completed(&again.stdout, "send"), whole);
}

#[test]
fn a_value_that_holds_a_secret_with_a_quote_is_made_again() {
    is_made_again("pa\"ss-word-1234", "pa\"ss-word-1234");
}

#[test]
fn a_value_that_holds_a_secret_with_a_backslash_is_made_again() {
    is_made_again("pa\\ss-word-1234", "pa\\ss-word-1234");
}

#[test]
fn a_value_that_holds_a_secret_of_two_lines_is_made_again() {
    is_made_again("pass-word\n1234", "pass-word\n1234");
}

#[test]
fn a_value_that_holds_a_secret_across_a_line_feed_is_made_again() {
    is_made_again(SECRET, "synthetic-\nsecret-1234");
}

/// A run of one workflow whose secret is `secret`, resumed: it continues that workflow and
/// serves what the finished task recorded.
fn is_resumed_and_served(secret: &str) {
    let workflow = r#"nika: weekly-report
permits: { tools: ["nika:jq"] }
secrets:
  user: { source: env, key: NIKA_SYNTHETIC_TEST_SECRET }
tasks:
  send_mail_a:
    invoke: { tool: "nika:jq", args: { input: 1, expression: "." } }
  close:
    after: { send_mail_a: success }
    invoke: { tool: "nika:jq", args: { input: 1, expression: 'error("stop")' } }
"#;
    let (run, again, _) = run_then_resume(workflow, secret);
    assert_eq!(tasks(&run.stdout, "task_completed"), ["send_mail_a"]);
    let err = String::from_utf8_lossy(&again.stderr);
    // The last task fails again: the resume went to its end.
    assert_eq!(again.status.code(), Some(1), "{err}");
    let served = tasks(&again.stdout, "task_cache_hit");
    assert_eq!(served, ["send_mail_a"], "{err}");
    assert_eq!(tasks(&again.stdout, "task_completed"), [""; 0]);
    assert!(!err.contains("run again"), "{err}");
}

#[test]
fn a_task_whose_name_spells_a_secret_in_another_letter_case_is_served() {
    is_resumed_and_served("SEND_MAIL_A");
}

#[test]
fn a_workflow_whose_name_spells_a_secret_in_another_letter_case_is_resumed() {
    is_resumed_and_served("WEEKLY-REPORT");
}

/// The second task sends outside the run what it received, a text that holds a secret with a
/// quote. Its record has no result to serve and nothing left reads one: it is done, and named.
#[test]
fn a_finished_send_that_received_a_masked_value_is_never_sent_again() {
    const PUBLISH: &str = r#"nika: publish
permits:
  tools: ["nika:jq"]
  exec: ["sh"]
  fs: { read: ["./publish.sh"], write: ["./sent.log"] }
secrets:
  token: { source: env, key: NIKA_SYNTHETIC_TEST_SECRET }
tasks:
  sign:
    invoke: { tool: "nika:jq", args: { input: 1, expression: '"x pa\"ss-word-1234"' } }
  send:
    with: { said: "${{ tasks.sign.output }}" }
    exec: { command: ["sh", "publish.sh", "${{ with.said }}"] }
  close:
    after: { send: success }
    invoke: { tool: "nika:jq", args: { input: 1, expression: 'error("stop")' } }
"#;
    let room = tempfile::tempdir().expect("a room");
    let room = room.path();
    std::fs::create_dir_all(room.join(".home")).expect("a home");
    std::fs::write(room.join("job.nika"), PUBLISH).expect("the workflow");
    std::fs::write(room.join("publish.sh"), "echo sent >> sent.log\n").expect("the script");
    std::fs::write(room.join("sent.log"), "").expect("the log");
    let secret = "pa\"ss-word-1234";
    let run = nika(room, secret, &["run", "job.nika", "--json"]);
    let err = String::from_utf8_lossy(&run.stderr);
    assert_eq!(
        tasks(&run.stdout, "task_completed"),
        ["sign", "send"],
        "{err}"
    );
    let sent = || std::fs::read_to_string(room.join("sent.log")).expect("the log");
    assert_eq!(sent(), "sent\n");
    let journal = std::fs::read_dir(room.join(".nika/traces"))
        .expect("traces")
        .filter_map(|entry| Some(entry.ok()?.path()))
        .find(|path| path.extension().is_some_and(|ext| ext == "ndjson"))
        .expect("the journal");
    let journal = journal.to_string_lossy();
    let again = nika(room, secret, &["run", "job.nika", "--resume", &journal]);
    let err = String::from_utf8_lossy(&again.stderr);
    assert_eq!(
        again.status.code(),
        Some(1),
        "`close` stops the run again: {err}"
    );
    assert!(
        err.contains("`sign`, `send` are done and do not run again"),
        "{err}"
    );
    assert!(!err.contains("and run again"), "{err}");
    assert!(!err.contains("pa\"ss"), "{err}");
    assert_eq!(sent(), "sent\n", "sent exactly once");
}
