// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The resident with the pool of jq helper processes the `nika` binary registers, its helpers
//! played by this test binary. A `nika:jq` task or an `extract:` binding that gets no answer
//! fails its job with its own code; the helper of a task whose timeout passes is closed; the
//! other jobs settle as they would, and the next ones run on new helpers. Real runtime, pure jq
//! tasks; no provider or signing keys.

use super::*;
use crate::server::production::{JournalSeal, ResidentExecutionBackend};

/// The program this test binary takes, as a pooled helper, as its cue to give no answer
/// (`std::process::abort`). Any other evaluator reads a jq string literal, which returns itself;
/// only this test binary knows the cue.
const NO_ANSWER: &str = r#""nika test helper: no answer""#;

/// A `nika:jq` task that gets no answer.
const UNANSWERED_TASK: &str = r#"nika: unanswered-task
permits: {tools: ['nika:jq']}
tasks:
  unanswered:
    invoke:
      tool: nika:jq
      args:
        input: null
        expression: '"nika test helper: no answer"'
"#;

/// A task that succeeds, and an `extract:` binding that gets no answer.
const UNANSWERED_BINDING: &str = r#"nika: unanswered-binding
permits: {tools: ['nika:jq']}
tasks:
  count:
    invoke:
      tool: nika:jq
      args: {input: 1, expression: '.'}
    extract:
      total: '"nika test helper: no answer"'
"#;

const ORDINARY: &str = r"nika: ordinary
permits: {tools: ['nika:jq']}
tasks:
  sum:
    invoke:
      tool: nika:jq
      args: {input: [1, 2, 3], expression: 'add'}
outputs:
  value: '${{ tasks.sum.output }}'
";

/// A `nika:jq` task that runs longer than its one-second timeout.
const TIMED_OUT: &str = r"nika: timed-out
permits: {tools: ['nika:jq']}
tasks:
  long:
    timeout: 1s
    invoke:
      tool: nika:jq
      args:
        input: null
        expression: 'reduce range(1e15) as $i (0; .)'
";

/// What an evaluation that got no answer says, after the door's own prefix.
const NO_ANSWER_SAYS: &str = "jq helper: no answer came back";

/// The variable that tells this test binary it runs as a test's child.
const CHILD: &str = "NIKA_SERVE_JQ_POOL_CHILD";

/// The variable that tells this test binary it plays a pooled jq helper.
const HELPER: &str = "NIKA_SERVE_JQ_POOL_HELPER";

/// Whether `name` is set in this process.
#[allow(
    clippy::disallowed_methods,
    reason = "the test binary reads the variables it sets on its own children"
)]
fn set(name: &str) -> bool {
    std::env::var_os(name).is_some()
}

/// Whether `request`, a `nika:jq` call's or a binding's, carries [`NO_ANSWER`] as its program.
fn unanswered(request: &[u8]) -> bool {
    let header = request
        .split(|byte| *byte == b'\n')
        .next()
        .unwrap_or_default();
    serde_json::from_slice::<Value>(header).is_ok_and(|header| {
        header["program"] == NO_ANSWER || header["args"]["expression"] == NO_ANSWER
    })
}

/// The engine this test binary's helpers name in their ready line.
const IDENTITY: &str = "0.0.0-serve-test 000000000";

/// This test binary as a pooled jq helper, as the `nika` binary is one: it answers `nika:jq`
/// calls and bindings until its input closes, and gives no answer to [`NO_ANSWER`].
#[test]
#[ignore = "the helper the pooled resident's test starts"]
fn serves_as_a_pooled_jq_helper() {
    if !set(HELPER) {
        return;
    }
    let mut output = std::io::BufWriter::new(std::io::stdout().lock());
    let mut answer = |request: &[u8]| {
        if unanswered(request) {
            std::process::abort();
        }
        nika_builtin::data::jq_request(request)
    };
    nika_dataflow::jq::serve_jq_requests(
        &mut std::io::stdin().lock(),
        &mut output,
        u64::MAX,
        IDENTITY,
        &mut answer,
    )
    .expect("served");
}

/// Run the test `name` of this module again in a child of this test binary, and hold that the
/// child ran exactly that test and that it passed.
#[allow(
    clippy::disallowed_types,
    reason = "the test binary runs one of its own tests again in a child"
)]
fn passes_in_a_child(name: &str) {
    let path = format!("server::tests::resident_jq_pool::{name}");
    let child = std::process::Command::new(std::env::current_exe().expect("the test binary"))
        .args(["--exact", &path, "--nocapture", "--test-threads=1"])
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

struct NoCustody;
impl JournalSeal for NoCustody {
    fn seal(
        &self,
        _: &mut nika_dap::journal::TraceFileSink,
        _: Option<&str>,
        _: Option<&nika_dap::seal::SealTeardown>,
    ) -> bool {
        false
    }
}

/// Four jobs at a time: the four of this test run together.
fn limits() -> ServerLimits {
    ServerLimits::new(
        4096,
        Duration::from_secs(5),
        Duration::from_secs(30),
        Duration::from_secs(2),
        4,
        16,
        64,
        32,
    )
}

async fn submit(server: &TestServer, workflow: &str, key: &str) -> String {
    let body = json!({ "workflow": workflow }).to_string();
    let response = server
        .request(&post_request(&body, key, &auth_header()))
        .await;
    assert_eq!(response.status, 202, "{}", response.body);
    response.json()["id"].as_str().expect("an id").to_owned()
}

/// The job once it is neither queued nor running.
async fn settled(server: &TestServer, id: &str) -> Value {
    let window = limits().execution_timeout() + limits().request_timeout();
    let mut last = Value::Null;
    let observed = tokio::time::timeout(window, async {
        loop {
            last = server
                .request(&get_request(&format!("/v1/jobs/{id}")))
                .await
                .json();
            if !matches!(last["status"].as_str(), Some("queued" | "running")) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(observed.is_ok(), "job {id} did not settle: {last}");
    last
}

/// On a resident whose jq programs run in a pool of helpers, four jobs at once: a `nika:jq` task
/// and an `extract:` binding that get no answer, an ordinary job, and a task whose timeout
/// passes while its helper evaluates. The first two fail with their own codes, in the one
/// message of `nika_cap::JqNoAnswer`; the ordinary one succeeds; the timed-out one fails and
/// its helper is closed. Each ran once, and the next jobs run.
#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn a_pooled_resident_settles_four_jobs_at_once() {
    if !set(CHILD) {
        passes_in_a_child("a_pooled_resident_settles_four_jobs_at_once");
        return;
    }
    let pool = nika_exec_runner::JqPool::new(
        nika_exec_runner::JqPool::this_binary().expect("this binary"),
        [
            "--exact",
            "server::tests::resident_jq_pool::serves_as_a_pooled_jq_helper",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ],
        IDENTITY,
    )
    .with_env(HELPER, "1")
    .with_keep(2)
    .install()
    .expect("the first installation");
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("a runtime")
        .block_on(pooled_resident(&pool));
}

/// Hold that `job` failed with `code`, saying after `prefix` that no answer came back.
fn no_answer(job: &Value, code: &str, prefix: &str) {
    assert_eq!(job["status"], "failed", "{job}");
    assert_eq!(job["error"]["code"], code, "{job}");
    let message = job["error"]["message"].as_str().unwrap_or_default();
    assert!(
        message.contains(&format!("{prefix}{NO_ANSWER_SAYS}")),
        "{job}"
    );
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
async fn pooled_resident(pool: &nika_exec_runner::JqPool) {
    let world = TestWorld::new();
    for (name, source) in [
        ("unanswered-task.nika", UNANSWERED_TASK),
        ("unanswered-binding.nika", UNANSWERED_BINDING),
        ("ordinary.nika", ORDINARY),
        ("timed-out.nika", TIMED_OUT),
    ] {
        std::fs::write(world.workflows.join(name), source).expect("workflow");
    }
    let backend: Arc<dyn ExecutionBackend> = Arc::new(
        ResidentExecutionBackend::new(&world.workflows).with_journal_seal(Arc::new(NoCustody)),
    );
    let server = world.start(backend, limits()).await;

    let jobs = [
        (
            submit(&server, "unanswered-task.nika", "unanswered-task").await,
            "failed",
        ),
        (
            submit(&server, "unanswered-binding.nika", "unanswered-binding").await,
            "failed",
        ),
        (
            submit(&server, "ordinary.nika", "ordinary").await,
            "succeeded",
        ),
        (
            submit(&server, "timed-out.nika", "timed-out").await,
            "failed",
        ),
    ];
    no_answer(
        &settled(&server, &jobs[0].0).await,
        "NIKA-BUILTIN-JQ-001",
        "",
    );
    no_answer(
        &settled(&server, &jobs[1].0).await,
        "NIKA-VAR-004",
        "output binding `total` · ",
    );
    let plain = settled(&server, &jobs[2].0).await;
    assert_eq!(plain["status"], "succeeded", "{plain}");
    assert_eq!(plain["outputs"]["value"], 6, "{plain}");
    let timed_out = settled(&server, &jobs[3].0).await;
    assert_eq!(timed_out["status"], "failed", "{timed_out}");
    assert_eq!(
        timed_out["error"]["code"], "NIKA-TIMEOUT-001",
        "{timed_out}"
    );
    // Its helper was closed: none runs a request any more, where its program runs for days.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while pool.busy() > 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "a helper still evaluates"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    for (id, status) in &jobs {
        let read = server
            .request(&get_request(&format!("/v1/jobs/{id}/attempts")))
            .await
            .json();
        let attempts = read["attempts"].as_array().expect("attempts");
        assert_eq!(attempts.len(), 1, "{read}");
        assert_eq!(
            attempts[0]["status"], *status,
            "never `interrupted`: {read}"
        );
    }
    let started = pool.started();
    let next = submit(&server, "unanswered-task.nika", "unanswered-again").await;
    no_answer(&settled(&server, &next).await, "NIKA-BUILTIN-JQ-001", "");
    let next = submit(&server, "ordinary.nika", "ordinary-again").await;
    let next = settled(&server, &next).await;
    assert_eq!(next["status"], "succeeded", "{next}");
    assert!(
        pool.started() > started,
        "a new helper after each one without an answer"
    );
    server.stop().await.expect("a clean stop");
}
