// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A jq program that recurses too deep, on the resident. Its job fails with the program's own
//! code and every other job of the process settles: before an evaluation had a guarded stack of
//! its own, the first such program ended the resident, and each job it was running came back
//! `interrupted`. Real runtime, pure jq tasks; no provider or signing keys.
use super::*;
use crate::server::production::{JournalSeal, ResidentExecutionBackend};

/// A `nika:jq` task whose definition calls itself without end.
const DEEP_TASK: &str = r"nika: deep-task
permits: {tools: ['nika:jq']}
tasks:
  deep:
    invoke:
      tool: nika:jq
      args:
        input: null
        expression: 'def f: 1 + f; f'
";

/// A task that succeeds, and an `extract:` binding that recurses as deep as its value.
const DEEP_BINDING: &str = r"nika: deep-binding
permits: {tools: ['nika:jq']}
tasks:
  count:
    invoke:
      tool: nika:jq
      args: {input: 1000000, expression: '.'}
    extract:
      total: 'def down: if . == 0 then 0 else (. - 1 | down) + 1 end; down'
";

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

/// What a stopped evaluation says, after the door's own prefix.
const STOPPED: &str = "jq evaluation stopped — the program recursed deeper than the 16 MiB of \
                       stack one jq evaluation is given";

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

/// Four jobs at a time: the three of this test run together.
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_jq_program_that_recurses_too_deep_fails_its_job_and_no_other() {
    let world = TestWorld::new();
    for (name, source) in [
        ("deep-task.nika", DEEP_TASK),
        ("deep-binding.nika", DEEP_BINDING),
        ("ordinary.nika", ORDINARY),
    ] {
        std::fs::write(world.workflows.join(name), source).expect("workflow");
    }
    let backend: Arc<dyn ExecutionBackend> = Arc::new(
        ResidentExecutionBackend::new(&world.workflows).with_journal_seal(Arc::new(NoCustody)),
    );
    let server = world.start(backend, limits()).await;

    // The three are accepted before any is read back: they run in the same process together.
    let deep_task = submit(&server, "deep-task.nika", "deep-task").await;
    let deep_binding = submit(&server, "deep-binding.nika", "deep-binding").await;
    let ordinary = submit(&server, "ordinary.nika", "ordinary").await;

    let task = settled(&server, &deep_task).await;
    assert_eq!(task["status"], "failed", "{task}");
    assert_eq!(task["error"]["code"], "NIKA-BUILTIN-JQ-001", "{task}");
    let message = task["error"]["message"].as_str().unwrap_or_default();
    assert!(message.contains(STOPPED), "{task}");

    let binding = settled(&server, &deep_binding).await;
    assert_eq!(binding["status"], "failed", "{binding}");
    assert_eq!(binding["error"]["code"], "NIKA-VAR-004", "{binding}");
    let message = binding["error"]["message"].as_str().unwrap_or_default();
    assert!(
        message.contains(&format!("output binding `total` · {STOPPED}")),
        "{binding}"
    );

    let plain = settled(&server, &ordinary).await;
    assert_eq!(plain["status"], "succeeded", "{plain}");
    assert_eq!(plain["outputs"]["value"], 6, "{plain}");

    // The resident is the same process: it lists the three, each ran once and none was lost.
    let listed = server.request(&get_request("/v1/jobs")).await.json();
    let jobs = listed["jobs"].as_array().expect("jobs");
    assert_eq!(jobs.len(), 3, "{listed}");
    assert!(jobs.iter().all(|job| job["attempts"] == 1), "{listed}");
    for (id, status) in [
        (&deep_task, "failed"),
        (&deep_binding, "failed"),
        (&ordinary, "succeeded"),
    ] {
        let read = server
            .request(&get_request(&format!("/v1/jobs/{id}/attempts")))
            .await
            .json();
        let attempts = read["attempts"].as_array().expect("attempts");
        assert_eq!(attempts.len(), 1, "{read}");
        assert_eq!(attempts[0]["status"], status, "never `interrupted`: {read}");
    }

    // And it runs the next job.
    let next = submit(&server, "ordinary.nika", "ordinary-again").await;
    let next = settled(&server, &next).await;
    assert_eq!(next["status"], "succeeded", "{next}");
    server.stop().await.expect("a clean stop");
}
