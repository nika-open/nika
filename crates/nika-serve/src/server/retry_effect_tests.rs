// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A resumed job repeats no finished effect for a value its journal does not hold.
//!
//! Seven tasks print one page too large for a journal line, then `publish` appends a line to a
//! file. A resume serves them all. Where a value kept beside the journal is larger than a
//! resume holds and a task left to run reads it, the resident runs nothing and says which task,
//! how large and what to do, whether the request asks, the lost run is judged or the queued
//! attempt starts. Where none does, the task is done and the job goes on.

#![allow(clippy::expect_used)]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::production::ResidentExecutionBackend;
use super::retry_tests::{dropping, journal_lines, journal_of, names_task, stored_jobs};
use super::tests::{TestServer, TestWorld, auth_header, get_request, post_request};
use crate::job::OnInterrupted;

/// One page: its `task_completed` frame is over twice the journal's 1 MiB line bound.
const PAGE_BYTES: usize = 1_500_000;

/// More than a resume holds, as the length of a sparse file.
const TOO_LARGE: u64 = 5 * 1024 * 1024 * 1024;

/// What a resume that cannot hold `page` says, whoever asks for it.
const WORDS: [&str; 6] = [
    "task `page`",
    "`output`",
    "5120.0 MiB",
    "4096.0 MiB",
    "nothing ran",
    "restart",
];

/// The seven readers and `publish`, then `last` as the lines of the tasks after them. Every
/// file is named from the served project, `at`: a program runs in the resident's own folder.
fn pages_then(at: &str, last: &str) -> String {
    let mut text = format!(
        "nika: pages\npermits:\n  exec: [\"cat\", \"sh\"]\n  tools: [\"nika:prompt\", \"nika:wait\", \"nika:jq\"]\n  fs:\n    read: [\"{at}/page.txt\", \"{at}/publish.sh\", \"{at}/finish.sh\", \"{at}/ok\"]\n    write: [\"{at}/sent.log\", \"{at}/done.log\"]\ntasks:\n  page:\n    exec: {{ command: [\"cat\", \"{at}/page.txt\"] }}\n",
    );
    for (before, task) in [
        ("page", "s1"),
        ("s1", "s2"),
        ("s2", "s3"),
        ("s3", "s4"),
        ("s4", "s5"),
        ("s5", "s6"),
    ] {
        writeln!(
            text,
            "  {task}:\n    after: {{ {before}: success }}\n    exec: {{ command: [\"cat\", \"{at}/page.txt\"] }}"
        )
        .expect("a text grows");
    }
    writeln!(
        text,
        "  publish:\n    after: {{ s6: success }}\n    exec: {{ command: [\"sh\", \"{at}/publish.sh\"] }}"
    )
    .expect("a text grows");
    text.push_str(&last.replace("AT", at));
    text
}

/// `finish` fails until `ok` exists, and `count` reads what `page` printed.
const FAILS: &str = "  finish:\n    after: { publish: success }\n    exec: { command: [\"sh\", \"AT/finish.sh\"] }\n  count:\n    after: { finish: success }\n    with: { page: \"${{ tasks.page.output }}\" }\n    invoke: { tool: \"nika:jq\", args: { input: \"${{ with.page }}\", expression: \"length\" } }\n";
/// [`FAILS`], with nothing that reads `page`.
const FAILS_ALONE: &str = "  finish:\n    after: { publish: success }\n    exec: { command: [\"sh\", \"AT/finish.sh\"] }\n";
const ASKS: &str = "  gate:\n    after: { publish: success }\n    invoke:\n      tool: \"nika:prompt\"\n      args: { mode: confirm, message: \"go on?\" }\n";
const WAITS: &str = "  finish:\n    after: { publish: success }\n    invoke:\n      tool: nika:wait\n      args: { duration: \"6s\" }\n  count:\n    after: { finish: success }\n    with: { page: \"${{ tasks.page.output }}\" }\n    invoke: { tool: \"nika:jq\", args: { input: \"${{ with.page }}\", expression: \"length\" } }\n";
/// `publish` receives the first line of a page that the journal keeps beside it.
const FOLLOWS: &str = r#"nika: pages
permits:
  exec: ["sh"]
  tools: ["nika:read", "nika:jq"]
  fs:
    read: ["AT/page.txt", "AT/publish.sh", "AT/finish.sh", "AT/ok"]
    write: ["AT/sent.log", "AT/done.log"]
tasks:
  page:
    invoke: { tool: "nika:read", args: { path: "AT/page.txt" } }
  short:
    with: { page: "${{ tasks.page.output }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.page }}", expression: "split(\"\\n\")[0]" } }
  publish:
    with: { short: "${{ tasks.short.output }}" }
    exec: { command: ["sh", "AT/publish.sh", "${{ with.short }}"] }
"#;
/// `login` prints its secret, `publish` sends, `finish` fails until `ok` exists.
const LOGIN: &str = "nika: pages\npermits:\n  exec: [\"sh\"]\n  tools: [\"nika:jq\"]\n  fs:\n    read: [\"AT/login.sh\", \"AT/publish.sh\", \"AT/finish.sh\", \"AT/ok\", \"AT/page.txt\"]\n    write: [\"AT/login.log\", \"AT/sent.log\", \"AT/done.log\"]\nsecrets:\n  token:\n    source: file\n    path: \"AT/token.txt\"\n    egress:\n      - to: \"exec\"\ntasks:\n  login:\n    exec: { command: [\"sh\", \"AT/login.sh\"], env: { TOKEN: \"${{ secrets.token }}\" } }\n  publish:\n    after: { login: success }\n    exec: { command: [\"sh\", \"AT/publish.sh\"] }\n  finish:\n    after: { publish: success }\n    exec: { command: [\"sh\", \"AT/finish.sh\"] }\n";
/// A task that reads what `login` printed.
const USES: &str = "  use:\n    after: { finish: success }\n    with: { session: \"${{ tasks.login.output }}\" }\n    when: ${{ with.session != \"\" }}\n    invoke: { tool: \"nika:jq\", args: { input: [1], expression: \"length\" } }\n";

/// The project the resident serves, its workflow ending with `last`.
fn project(last: &str) -> (TestWorld, PathBuf) {
    let world = TestWorld::new();
    let write = |name: &str, text: &str| {
        std::fs::write(world.workflows.join(name), text).expect(name);
    };
    let line = "0123456789abcde\n";
    write("page.txt", &line.repeat(PAGE_BYTES / line.len()));
    let at = std::fs::canonicalize(&world.workflows).expect("the project's own path");
    let at = at.to_str().expect("a path in UTF-8");
    write(
        "publish.sh",
        &format!("echo sent >> {at}/sent.log\ncat {at}/page.txt\n"),
    );
    write(
        "finish.sh",
        &format!("test -f {at}/ok || exit 7\necho done >> {at}/done.log\n"),
    );
    write("sent.log", "");
    write("done.log", "");
    write("pages.nika", &pages_then(at, last));
    let journals = world.workflows.join(nika_dap::store::TRACE_DIR);
    (world, journals)
}

fn sent(world: &TestWorld) -> usize {
    lines_of(world, "sent.log")
}

fn lines_of(world: &TestWorld, log: &str) -> usize {
    std::fs::read_to_string(world.workflows.join(log))
        .expect(log)
        .lines()
        .count()
}

async fn resident(world: &TestWorld, policy: OnInterrupted) -> TestServer {
    let backend = Arc::new(ResidentExecutionBackend::new(&world.workflows));
    world.start(backend, dropping(policy)).await
}

async fn submitted(server: &TestServer, body: &Value) -> String {
    let created = server
        .request(&post_request(&body.to_string(), "pages-1", &auth_header()))
        .await;
    assert_eq!(created.status, 202, "{}", created.body);
    created.json()["id"].as_str().expect("job id").to_owned()
}

/// The job once `done` says so of it; the bound only names a job that never got there.
async fn job_once(server: &TestServer, id: &str, done: impl Fn(&Value) -> bool) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(120);
    loop {
        let job = server
            .request(&get_request(&format!("/v1/jobs/{id}")))
            .await
            .json();
        if done(&job) || tokio::time::Instant::now() > deadline {
            return job;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn settled(job: &Value) -> bool {
    job["status"] != "queued" && job["status"] != "running"
}

/// Ask for a second attempt that resumes the first.
async fn retried(server: &TestServer, id: &str) -> super::tests::WireResponse {
    retried_by(server, id, "resume").await
}

async fn retried_by(server: &TestServer, id: &str, mode: &str) -> super::tests::WireResponse {
    let body = json!({"attempt": 1, "mode": mode, "max_cost_usd": 1}).to_string();
    server
        .request(&format!(
            "POST /v1/jobs/{id}/retry HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{}\r\n{body}",
            body.len(),
            auth_header()
        ))
        .await
}

/// Make every value kept beside the journal of `job` longer than a resume holds.
fn outgrow(journals: &Path, job: &Value) {
    let mut values = (journal_of(journals, job).expect("the journal")).into_os_string();
    values.push(".values");
    let kept: Vec<PathBuf> = (std::fs::read_dir(PathBuf::from(values)).expect("values beside"))
        .map(|entry| entry.expect("entry").path())
        .collect();
    assert_eq!(kept.len(), 2, "one `output` and one `outcome`: {kept:?}");
    for value in kept {
        (std::fs::OpenOptions::new().write(true).open(&value))
            .and_then(|file| file.set_len(TOO_LARGE))
            .expect("a longer value");
    }
}

fn says(message: &Value) {
    let text = message.as_str().unwrap_or_default();
    for part in WORDS {
        assert!(text.contains(part), "the refusal says {part}: {message}");
    }
}

/// Run the workflow until `publish` is journaled and the run waits after it, do `then` to the
/// job, and stop the resident past its grace: the job is lost while it ran, and the resident
/// decides whether it is resumed.
async fn lost_after_publishing(
    world: &TestWorld,
    journals: &Path,
    then: impl FnOnce(&Value),
) -> (String, Value) {
    let server = resident(world, OnInterrupted::Resume).await;
    let body = json!({"workflow": "pages.nika", "retry": {}});
    let id = submitted(&server, &body).await;
    let mut lines = Vec::new();
    let mut job = Value::Null;
    for _ in 0..6_000 {
        job = job_once(&server, &id, |job| job["execution_id"].is_string()).await;
        lines = journal_of(journals, &job).map_or_else(Vec::new, |path| journal_lines(&path));
        if names_task(&lines, "task_completed", "publish") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(names_task(&lines, "task_completed", "publish"), "{job}");
    then(&job);
    let _stopped = server.stop().await;
    (id, job)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_retry_that_resumes_does_not_publish_again() {
    let (world, journals) = project(FAILS);
    let server = resident(&world, OnInterrupted::Off).await;
    let id = submitted(&server, &json!({"workflow": "pages.nika", "retry": {}})).await;
    let failed = job_once(&server, &id, settled).await;
    assert_eq!(failed["status"], "failed", "{failed}");
    assert_eq!(sent(&world), 1);
    std::fs::write(world.workflows.join("ok"), "").expect("ok");
    let answer = retried(&server, &id).await;
    assert_eq!(answer.status, 202, "{}", answer.body);
    let job = job_once(&server, &id, settled).await;
    assert_eq!(job["status"], "succeeded", "{job}");
    let lines = journal_of(&journals, &job).map_or_else(Vec::new, |path| journal_lines(&path));
    assert!(names_task(&lines, "task_cache_hit", "publish"), "{job}");
    assert_eq!(sent(&world), 1, "published exactly once");
    server.stop().await.expect("a clean stop");
}

/// A paused job is not one a request retries: nothing runs, and nothing is published again.
#[tokio::test(flavor = "multi_thread")]
async fn a_job_that_waits_at_a_gate_does_not_publish_again() {
    let (world, _journals) = project(ASKS);
    let server = resident(&world, OnInterrupted::Off).await;
    let id = submitted(&server, &json!({"workflow": "pages.nika", "retry": {}})).await;
    let paused = job_once(&server, &id, settled).await;
    assert_eq!(paused["status"], "paused", "{paused}");
    let refused = retried(&server, &id).await;
    assert_eq!(refused.status, 409, "{}", refused.body);
    assert_eq!(refused.json()["error"]["code"], "job_not_retryable");
    assert_eq!(sent(&world), 1, "published exactly once");
    server.stop().await.expect("a clean stop");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_retry_over_a_value_no_resume_holds_is_refused_and_runs_nothing() {
    let (world, journals) = project(FAILS);
    let server = resident(&world, OnInterrupted::Off).await;
    let id = submitted(&server, &json!({"workflow": "pages.nika", "retry": {}})).await;
    let failed = job_once(&server, &id, settled).await;
    assert_eq!(failed["status"], "failed", "{failed}");
    std::fs::write(world.workflows.join("ok"), "").expect("ok");
    outgrow(&journals, &failed);
    let refused = retried(&server, &id).await;
    assert_eq!(refused.status, 409, "{}", refused.body);
    let error = &refused.json()["error"];
    assert_eq!(error["code"], "resume_refused", "{error}");
    says(&error["message"]);
    let job = job_once(&server, &id, settled).await;
    assert_eq!(
        job["execution_id"], failed["execution_id"],
        "no new attempt"
    );
    assert_eq!(sent(&world), 1, "published exactly once");
    server.stop().await.expect("a clean stop");
}

/// Run the workflow until `finish` fails, then retry it by `mode` once `ok` is there.
async fn failed_then_retried(world: &TestWorld, spoil: impl Fn(&Value), mode: &str) -> Value {
    let server = resident(world, OnInterrupted::Off).await;
    let id = submitted(&server, &json!({"workflow": "pages.nika", "retry": {}})).await;
    let failed = job_once(&server, &id, settled).await;
    assert_eq!(failed["status"], "failed", "{failed}");
    std::fs::write(world.workflows.join("ok"), "").expect("ok");
    spoil(&failed);
    let answer = retried_by(&server, &id, mode).await;
    assert_eq!(answer.status, 202, "{}", answer.body);
    let job = job_once(&server, &id, settled).await;
    server.stop().await.expect("a clean stop");
    job
}

/// Nothing left to run reads the value no resume holds: `page` is done, the job goes on.
#[tokio::test(flavor = "multi_thread")]
async fn a_retry_over_a_value_nothing_reads_goes_on_and_does_not_publish_again() {
    let (world, journals) = project(FAILS_ALONE);
    let job = failed_then_retried(&world, |job| outgrow(&journals, job), "resume").await;
    assert_eq!(job["status"], "succeeded", "{job}");
    let lines = journal_of(&journals, &job).map_or_else(Vec::new, |path| journal_lines(&path));
    assert!(names_task(&lines, "task_cache_hit", "page"), "{job}");
    assert_eq!(sent(&world), 1, "published exactly once");
    assert_eq!(lines_of(&world, "done.log"), 1);
}

/// `login` printed its secret, which no journal keeps. A retry by `resume` sends nothing again,
/// and runs `login` a second time only for a task that reads what it printed; one by `restart`
/// runs every task.
#[tokio::test(flavor = "multi_thread")]
async fn a_retry_after_a_program_that_printed_its_secret_publishes_once() {
    for (mode, uses, ran) in [
        ("resume", "", [1, 1, 1]),
        ("resume", USES, [2, 1, 1]),
        ("restart", "", [2, 2, 1]),
    ] {
        let (world, _journals) = project("");
        let at = std::fs::canonicalize(&world.workflows).expect("the project's own path");
        let at = at.to_str().expect("a path in UTF-8");
        let write = |name: &str, text: &str| {
            std::fs::write(world.workflows.join(name), text).expect(name);
        };
        write("token.txt", "s3cr3t-value-0123456789");
        write("login.log", "");
        write(
            "login.sh",
            &format!("echo in >> {at}/login.log\necho \"session for $TOKEN\"\n"),
        );
        write(
            "pages.nika",
            &format!("{LOGIN}{uses}").replace("AT/", &format!("{at}/")),
        );
        let job = failed_then_retried(&world, |_| {}, mode).await;
        assert_eq!(job["status"], "succeeded", "{mode}: {job}");
        let logs = ["login.log", "sent.log", "done.log"].map(|log| lines_of(&world, log));
        assert_eq!(logs, ran, "{mode} {uses}");
    }
}

/// The refusal names the finished tasks a `restart` does again.
#[test]
fn a_refusal_names_what_a_restart_does_again() {
    let words = super::retry::unserved_words(
        "nothing ran: task `a`",
        " · nor can those of `b`",
        "`a`, `b`",
    );
    assert_eq!(
        words,
        "nothing ran: task `a` · a retry with mode `restart` runs every task again, the \
         finished `a`, `b` included · nor can those of `b`"
    );
}

/// The value outgrows a resume after the decision: the queued attempt fails and runs nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_queued_resume_over_a_value_it_cannot_hold_fails_and_runs_nothing() {
    let (world, journals) = project(WAITS);
    let (id, lost) = lost_after_publishing(&world, &journals, |_| {}).await;
    let record = &stored_jobs(&world)[0]["record"];
    assert_eq!(record["status"], "queued", "{record}");
    outgrow(&journals, &lost);
    let server = resident(&world, OnInterrupted::Resume).await;
    let job = job_once(&server, &id, settled).await;
    assert_eq!(job["status"], "failed", "{job}");
    assert_eq!(job["error"]["code"], "resume_refused", "{job}");
    says(&job["error"]["message"]);
    assert_eq!(sent(&world), 1, "published exactly once");
    server.stop().await.expect("a clean stop");
}

/// The value is too large when the resident decides for a lost run: the job stays
/// `interrupted`, and its event says why in the same words.
#[tokio::test(flavor = "multi_thread")]
async fn a_lost_run_over_a_value_no_resume_holds_stays_interrupted_and_says_why() {
    let (world, journals) = project(WAITS);
    let _lost = lost_after_publishing(&world, &journals, |job| outgrow(&journals, job)).await;
    let stored = &stored_jobs(&world)[0];
    assert_eq!(stored["record"]["status"], "interrupted", "{stored}");
    let last = (stored["events"].as_array().and_then(|events| events.last())).expect("an event");
    let payload = last.to_string();
    assert!(payload.contains("resume_refused"), "{payload}");
    says(&Value::String(payload));
    assert_eq!(sent(&world), 1, "published exactly once");
}

/// The journal lost the page, `count` reads it and the page changed: the retry reads it again,
/// `publish` would send another line, and the attempt stops before it. The job names the task and
/// the way out it has.
#[tokio::test(flavor = "multi_thread")]
async fn a_retry_whose_read_gives_something_else_does_not_publish_again() {
    let (world, journals) = project(FAILS);
    let at = std::fs::canonicalize(&world.workflows).expect("the project's own path");
    let at = at.to_str().expect("a path in UTF-8");
    let write = |name: &str, text: &str| {
        std::fs::write(world.workflows.join(name), text).expect(name);
    };
    let workflow = format!("{FOLLOWS}{FAILS}").replace("AT", at);
    write("pages.nika", &workflow);
    write("publish.sh", &format!("echo sent >> {at}/sent.log\n"));
    let server = resident(&world, OnInterrupted::Off).await;
    let id = submitted(&server, &json!({"workflow": "pages.nika", "retry": {}})).await;
    let failed = job_once(&server, &id, settled).await;
    assert_eq!(failed["status"], "failed", "{failed}");
    assert_eq!(sent(&world), 1, "{failed}");

    write("ok", "");
    write("page.txt", "another line\n");
    let mut values = (journal_of(&journals, &failed).expect("the journal")).into_os_string();
    values.push(".values");
    std::fs::remove_dir_all(PathBuf::from(values)).expect("the page was kept beside the journal");
    let answer = retried(&server, &id).await;
    assert_eq!(answer.status, 202, "{}", answer.body);
    let job = job_once(&server, &id, settled).await;
    assert_eq!(job["status"], "failed", "{job}");
    assert_eq!(job["error"]["code"], "resume_effect_not_served", "{job}");
    let said = "task `publish` finished and its result cannot be served: what it receives has \
                changed, since this resume ran task `short` instead of serving it · a retry with \
                mode `restart` runs every task again";
    assert_eq!(job["error"]["message"], said, "{job}");
    assert_eq!(sent(&world), 1, "published exactly once");
    server.stop().await.expect("a clean stop");
}

/// An attempt that stops before a finished effect gives the runtime's reason, then the way out a
/// job has: no `--from`, which this API does not take.
#[test]
fn a_finished_effect_refused_at_its_turn_says_what_a_job_can_do() {
    let reason = "task `publish` finished and its result cannot be served: this run cannot match \
                  it with its record, as when what it receives holds a secret the run knows only now";
    let runtime = format!(
        "{reason} · the resume does not do finished work again for that · to do it again all the \
         same: --from publish (it runs again, with every task after it) · or a new run, without \
         --resume"
    );
    let said = super::retry::unserved_at_its_turn("resume_effect_not_served", &runtime);
    let expected = format!("{reason} · a retry with mode `restart` runs every task again");
    assert_eq!(said, Some(expected));
    let other = super::retry::unserved_at_its_turn("NIKA-1704", &runtime);
    assert_eq!(other, None, "any other failure keeps its own words");
}
