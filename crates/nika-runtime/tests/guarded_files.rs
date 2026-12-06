// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

//! A run leaves the project and MCP state files it started with as they were
//! (`Runtime::with_guarded_roots` · NIKA-1713).
//!
//! The shell double performs the one effect a task asks for, in the project
//! folder, without starting a process: `put <path> <text>` writes the file
//! (its folder made first), then stops the run as its operator would when the
//! rig holds a stop; `rm <path>` removes the file; `fail` exits 1. The
//! settlement is read where every door reads it (ADR-128): the outcome's
//! `settlement`, the one terminal frame of the stream, and the settlement the
//! JSON lane publishes from that frame.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use nika_event::settlement::{RunCause, RunState, TerminalDiagnostic};
use nika_event::{Event, EventKind};
use nika_kernel::process::{ShellCommand, ShellError, ShellResult, ShellRunDyn};
use nika_kernel::tool_executor::{ToolErrorMeta, ToolResult};
use nika_kernel_mock::{MockClock, MockProvider, MockToolDefinitionProvider, MockToolExecutor};
use nika_providers::{ProviderRegistry, ProvidersConfig};
use nika_runtime::guard_ledger::GuardHome;
use nika_runtime::{
    DeterministicStamper, RunOutcome, Runtime, RuntimeConfig, RuntimeError, TaskStatus, VecSink,
};
use nika_types::cancel::CancelCtx;
use nika_types::id::ExecutionId;
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_infer::InferVerb;
use nika_verb_invoke::InvokeVerb;

/// The run's terminal frames, in stream order.
const TERMINALS: [EventKind; 4] = [
    EventKind::WorkflowCompleted,
    EventKind::WorkflowFailed,
    EventKind::WorkflowPaused,
    EventKind::WorkflowCancelled,
];

/// A project folder under the temp dir, at its canonical place, removed on drop.
struct Project(PathBuf);

impl Project {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("nika-guarded-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("project folder");
        Self(std::fs::canonicalize(&dir).expect("canonical project folder"))
    }

    /// Write `text` at `rel` in the project, its folder made first.
    fn put(&self, rel: &str, text: &str) -> PathBuf {
        let file = self.0.join(rel);
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder).expect("folder");
        }
        std::fs::write(&file, text).expect("write");
        file
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The shell double: the effect a task asks for, in the project, and no process; the
/// operator's stop, when it holds one, given once the file is written.
#[derive(Clone)]
struct Effects(PathBuf, Option<CancelCtx>);

impl ShellRunDyn for Effects {
    async fn run(&self, command: ShellCommand) -> Result<ShellResult, ShellError> {
        let status = match (command.program.as_str(), command.args.as_slice()) {
            ("put", [rel, text]) => {
                let file = self.0.join(rel);
                if let Some(folder) = file.parent() {
                    std::fs::create_dir_all(folder).expect("folder");
                }
                std::fs::write(&file, text).expect("write");
                if let Some(stop) = &self.1 {
                    stop.cancel();
                }
                0
            }
            ("rm", [rel]) => {
                std::fs::remove_file(self.0.join(rel)).expect("remove");
                0
            }
            _ => 1,
        };
        Ok(ShellResult::new(status, "", "", Duration::from_millis(1)))
    }
}

/// How the runtime is built beside its project.
struct Rig {
    guarded: bool,
    tools: MockToolExecutor,
    budget: Option<f64>,
    /// The operator's stop, given by the shell double after its write.
    stop: Option<CancelCtx>,
    /// The operator's home the guarded runtime keeps its holds under.
    home: Option<PathBuf>,
}

impl Rig {
    fn guarded() -> Self {
        Self::answering(MockToolExecutor::new())
    }

    /// A guarded runtime whose tool calls `tools` answers.
    fn answering(tools: MockToolExecutor) -> Self {
        Self {
            guarded: true,
            tools,
            budget: None,
            stop: None,
            home: None,
        }
    }

    /// A guarded runtime keeping its holds under `home`.
    fn holding(home: &Project) -> Self {
        let mut rig = Self::guarded();
        rig.home = Some(home.0.clone());
        rig
    }
}

/// The parse → check → run chain over the effect shell and mock seams, the
/// project folder as the jail root and, when guarded, the one guarded root.
async fn run_in(
    project: &Project,
    yaml: &str,
    rig: Rig,
) -> (Result<RunOutcome, RuntimeError>, Vec<Event>) {
    let wf = nika_schema::parse(
        yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "fixture passes the ladder: {report:?}");
    let registry = Arc::new(ProviderRegistry::without_http(ProvidersConfig::default()));
    let invoke = Arc::new(InvokeVerb::new(Arc::new(rig.tools)));
    let runtime = Runtime::new(
        ExecVerb::new(Arc::new(Effects(project.0.clone(), rig.stop.clone()))),
        Arc::clone(&invoke),
        InferVerb::new(registry, "mock/echo"),
        AgentVerb::new(
            Arc::new(MockProvider::new("mock")),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            "mock/echo",
        ),
        MockClock::new(),
        RuntimeConfig::default()
            .with_sandbox_root(project.0.clone())
            .with_max_cost_usd(rig.budget),
    )
    .with_prompt_pause(true);
    let runtime = if rig.guarded {
        let home = rig.home.as_deref().and_then(GuardHome::at);
        (runtime.with_guarded_roots(&[project.0.as_path()])).with_guard_home(home)
    } else {
        runtime
    };
    let runtime = match rig.stop {
        Some(stop) => runtime.with_cancel(stop),
        None => runtime,
    };
    let mut stamper = DeterministicStamper::new();
    let mut sink = VecSink::new();
    let ran = tokio::time::timeout(
        Duration::from_secs(20),
        runtime.run(&wf, &report, &mut stamper, &mut sink),
    )
    .await
    .expect("the run ends: no wait lasts forever");
    (ran, sink.into_events())
}

/// One `exec:` task that writes `file` in the project, under the write grants `grants`.
fn putting(file: &str, grants: &str) -> String {
    format!(
        "nika: guarded\npermits:\n  exec: [\"put\"]\n  fs: {{ write: [{grants}] }}\ntasks:\n  \
         edit:\n    exec: {{ command: [\"put\", \"{file}\", \"x\"] }}\n"
    )
}

/// The run's terminal frames, in stream order.
fn terminals(events: &[Event]) -> Vec<EventKind> {
    (events.iter())
        .filter(|event| TERMINALS.contains(&event.kind))
        .map(|event| event.kind)
        .collect()
}

/// The one terminal frame of the stream.
fn terminal(events: &[Event]) -> &Event {
    let mut frames = events
        .iter()
        .filter(|event| TERMINALS.contains(&event.kind));
    let frame = frames.next().expect("a terminal frame");
    assert!(frames.next().is_none(), "one terminal frame (ADR-128)");
    frame
}

/// A `nika:prompt` call that pauses the run: no answer, and no `default:`.
fn blocked_prompt() -> ToolResult {
    let mut blocked = ToolResult::error("ask", "non-interactive and no `default:`");
    blocked.error_meta = Some(ToolErrorMeta::new(
        Some("NIKA-BUILTIN-PROMPT-001".to_owned()),
        false,
    ));
    blocked
}

/// An `exec:` task that writes `file`, then a human gate after it.
fn pausing_after(file: &str) -> String {
    format!(
        "nika: guarded-pause\npermits: {{ exec: [\"put\"], tools: [\"nika:prompt\"] }}\n\
         tasks:\n  edit:\n    exec: {{ command: [\"put\", \"{file}\", \"x\"] }}\n  \
         ask:\n    after: {{ edit: success }}\n    \
         invoke: {{ tool: \"nika:prompt\", args: {{ mode: \"confirm\", message: \"go?\" }} }}\n"
    )
}

/// The settlement the JSON lane publishes from `events`, as it publishes it.
fn published(outcome: &RunOutcome, events: &[Event]) -> serde_json::Value {
    let execution = ExecutionId::nil();
    let mut diagnostic = TerminalDiagnostic::new(execution);
    for event in events {
        diagnostic.observe(&event.clone().with_execution(execution));
    }
    let settlement = diagnostic
        .project(&outcome.settlement)
        .expect("the terminal frame publishes the settlement");
    serde_json::to_value(&settlement).expect("the settlement serializes")
}

/// The settlement a changed guarded file gives a run, on the outcome, on its
/// one terminal frame and on the JSON lane, naming the file (from the project
/// folder) and how it changed.
fn assert_refused(outcome: &RunOutcome, events: &[Event], said: &str) {
    assert!(!outcome.ok, "a changed guarded file fails the run");
    let settlement = &outcome.settlement;
    assert_eq!(
        (settlement.state, settlement.cause),
        (RunState::Failed, RunCause::Refused)
    );
    let error = settlement
        .error
        .as_ref()
        .expect("the settlement names the failure");
    assert_eq!(error.code, "NIKA-1713");
    assert_eq!(error.task, None, "the run's judgment, never a task's");
    assert!(
        error.message.starts_with("NIKA-1713 · "),
        "{}",
        error.message
    );
    assert!(error.message.contains(said), "{said} in {}", error.message);
    assert_eq!(terminals(events), [EventKind::WorkflowFailed]);
    let frame = terminal(events);
    assert_eq!(frame.str_field("error_code"), Some("NIKA-1713"));
    assert_eq!(frame.str_field("cause"), Some("refused"));
    let detail = frame
        .str_field("detail")
        .expect("the frame says what changed");
    assert!(detail.contains(said), "{said} in {detail}");
    let json = published(outcome, events);
    assert_eq!(json["status"], "failed");
    assert_eq!(json["cause"], "refused");
    assert_eq!(json["error"]["code"], "NIKA-1713");
    assert_eq!(json["error"]["message"], error.message.as_str());
}

/// A pins file the run started with, rewritten by a task, fails the run at its
/// close; the task itself succeeded.
#[tokio::test]
async fn a_rewritten_mcp_pins_file_fails_the_run() {
    let project = Project::new("pins");
    project.put(".nika/mcp_pins.json", "{}");
    let yaml = putting(".nika/mcp_pins.json", "\"./out/**\"");
    let (ran, events) = run_in(&project, &yaml, Rig::guarded()).await;
    let outcome = ran.expect("the normal close settles the run");
    assert_eq!(outcome.records["edit"].status, TaskStatus::Success);
    assert_refused(&outcome, &events, "`.nika/mcp_pins.json` was rewritten");
}

/// A project file created at the root while the run ran fails it.
#[tokio::test]
async fn a_created_project_file_fails_the_run() {
    let project = Project::new("created");
    let yaml = putting("nika.yaml", "\"./out/**\"");
    let (ran, events) = run_in(&project, &yaml, Rig::guarded()).await;
    let outcome = ran.expect("the normal close settles the run");
    assert_refused(&outcome, &events, "`nika.yaml` was created");
}

/// A write that leaves every guarded file as it was settles as before.
#[tokio::test]
async fn a_write_beside_the_guarded_files_succeeds() {
    let project = Project::new("beside");
    let yaml = putting("out/a.txt", "\"./out/**\"");
    let (ran, events) = run_in(&project, &yaml, Rig::guarded()).await;
    let outcome = ran.expect("the normal close settles the run");
    assert!(outcome.ok, "{:?}", outcome.settlement);
    assert_eq!(
        (outcome.settlement.state, outcome.settlement.cause),
        (RunState::Succeeded, RunCause::Normal)
    );
    assert_eq!(outcome.settlement.error, None);
    assert_eq!(terminals(&events), [EventKind::WorkflowCompleted]);
    assert_eq!(
        std::fs::read_to_string(project.0.join("out/a.txt")).expect("written"),
        "x"
    );
}

/// The project file and the MCP state files at the top of a folder a write
/// grant binds are guarded too, though that folder is no root.
#[tokio::test]
async fn a_project_file_created_at_the_top_of_a_write_mount_fails_the_run() {
    let project = Project::new("mount");
    let yaml = putting("out/nika.yaml", "\"./out/**\"");
    let (ran, events) = run_in(&project, &yaml, Rig::guarded()).await;
    let outcome = ran.expect("the normal close settles the run");
    assert_refused(&outcome, &events, "`out/nika.yaml` was created");
}

#[tokio::test]
async fn an_mcp_state_file_created_at_the_top_of_a_write_mount_fails_the_run() {
    let project = Project::new("mount-state");
    let yaml = putting("out/.nika/mcp_pins.json", "\"./out/**\"");
    let (ran, events) = run_in(&project, &yaml, Rig::guarded()).await;
    let outcome = ran.expect("the normal close settles the run");
    assert_refused(&outcome, &events, "`out/.nika/mcp_pins.json` was created");
}

/// A guarded file changed before a human gate fails the run there: its one
/// terminal frame settles the refusal instead of the pause, and the run, refused,
/// cannot resume.
#[tokio::test]
async fn a_paused_run_with_a_changed_file_ends_refused() {
    let project = Project::new("paused");
    let yaml = pausing_after(".nika/mcp_servers.json");
    let rig = Rig::answering(MockToolExecutor::new().enqueue_ok(blocked_prompt()));
    let (ran, events) = run_in(&project, &yaml, rig).await;
    let outcome = ran.expect("the refusal settles the run");
    assert!(outcome.paused.is_none(), "a refused run holds no pause");
    // One frame, `workflow_failed`: no `workflow_paused` before or after it.
    assert_refused(&outcome, &events, "`.nika/mcp_servers.json` was created");
}

/// A guarded run whose files stayed as they were pauses at its gate as before.
#[tokio::test]
async fn a_paused_run_with_its_files_unchanged_pauses() {
    let project = Project::new("paused-clean");
    let yaml = pausing_after("out/a.txt");
    let rig = Rig::answering(MockToolExecutor::new().enqueue_ok(blocked_prompt()));
    let (ran, events) = run_in(&project, &yaml, rig).await;
    let outcome = ran.expect("the pause settles the run");
    assert!(outcome.ok, "{:?}", outcome.settlement);
    assert_eq!(outcome.settlement.state, RunState::Paused);
    assert_eq!(
        outcome.paused.as_ref().map(|p| p.task.as_str()),
        Some("ask")
    );
    assert_eq!(terminals(&events), [EventKind::WorkflowPaused]);
}

/// A guarded file changed before the budget stops the run fails it there: the
/// unstarted task is cancelled, and the one terminal frame settles the refusal,
/// not the budget's stop.
#[tokio::test]
async fn a_budget_stop_with_a_changed_file_ends_refused() {
    let project = Project::new("budget");
    let yaml = "nika: guarded-budget\npermits:\n  exec: [\"put\"]\n  \
                tools: [\"nika:image_generate\"]\n  fs: { write: [\"./out/**\"] }\ntasks:\n  \
                edit:\n    exec: { command: [\"put\", \".nika/mcp_servers.json\", \"x\"] }\n  \
                a:\n    invoke: { tool: \"nika:image_generate\", args: { provider: mock, \
                prompt: \"a star\", output_dir: \"./out\" } }\n  \
                b:\n    with: { prev: \"${{ tasks.a.output }}\" }\n    \
                invoke: { tool: \"nika:jq\", args: { input: \"${{ with.prev }}\", expression: \".\" } }\n";
    let priced = ToolResult::success("c1", "done")
        .with_structured(serde_json::json!({ "cost_usd": 0.06, "ok": true }));
    let mut rig = Rig::answering(MockToolExecutor::new().enqueue_ok(priced));
    rig.budget = Some(0.05);
    let (ran, events) = run_in(&project, yaml, rig).await;
    let outcome = ran.expect("the refusal settles the run");
    assert_eq!(outcome.records["b"].status, TaskStatus::Cancelled);
    assert_refused(&outcome, &events, "`.nika/mcp_servers.json` was created");
    let detail = terminal(&events).str_field("detail").expect("detail");
    assert!(!detail.contains("NIKA-1704"), "{detail}");
    let message = (outcome.settlement.error.as_ref()).map(|error| error.message.as_str());
    assert!(message.is_some_and(|message| !message.contains("NIKA-1704")));
}

/// A guarded file changed before the operator stops the run fails it there: the
/// unstarted task is cancelled, and the one terminal frame settles the refusal,
/// not the operator's stop.
#[tokio::test]
async fn an_operator_stop_with_a_changed_file_ends_refused() {
    let project = Project::new("operator");
    let yaml = "nika: guarded-operator\npermits:\n  exec: [\"put\"]\n  \
                fs: { write: [\"./out/**\"] }\ntasks:\n  \
                edit:\n    exec: { command: [\"put\", \".nika/mcp_servers.json\", \"x\"] }\n  \
                next:\n    after: { edit: success }\n    \
                exec: { command: [\"put\", \"out/a.txt\", \"x\"] }\n";
    let mut rig = Rig::guarded();
    rig.stop = Some(CancelCtx::new());
    let (ran, events) = run_in(&project, yaml, rig).await;
    let outcome = ran.expect("the refusal settles the run");
    assert_eq!(outcome.records["next"].status, TaskStatus::Cancelled);
    assert!(!project.0.join("out/a.txt").exists(), "the stop held");
    assert_refused(&outcome, &events, "`.nika/mcp_servers.json` was created");
}

/// A runtime given no guarded roots judges no file.
#[tokio::test]
async fn a_runtime_without_guarded_roots_judges_no_file() {
    let project = Project::new("unguarded");
    let yaml = putting("nika.yaml", "\"./out/**\"");
    let mut rig = Rig::guarded();
    rig.guarded = false;
    let (ran, events) = run_in(&project, &yaml, rig).await;
    let outcome = ran.expect("a clean run");
    assert!(outcome.ok, "{:?}", outcome.settlement);
    assert_eq!(outcome.settlement.state, RunState::Succeeded);
    assert_eq!(terminals(&events), [EventKind::WorkflowCompleted]);
}

/// A changed guarded file outranks a failed task: the run's verdict names the
/// file, and the task keeps its own record.
#[tokio::test]
async fn a_changed_file_outranks_a_failed_task() {
    let project = Project::new("outranks");
    project.put(".nika/mcp_pins.json", "{}");
    let yaml = "nika: guarded-outranks\npermits: { exec: [\"put\", \"fail\"] }\ntasks:\n  \
                edit:\n    exec: { command: [\"put\", \".nika/mcp_pins.json\", \"x\"] }\n  \
                broken:\n    exec: { command: [\"fail\"] }\n";
    let (ran, events) = run_in(&project, yaml, Rig::guarded()).await;
    let outcome = ran.expect("the normal close settles the run");
    assert_eq!(outcome.records["broken"].status, TaskStatus::Failure);
    assert_refused(&outcome, &events, "`.nika/mcp_pins.json` was rewritten");
}

/// What the guard folder of `project` under `home` holds, by file name: `None` when there is no
/// folder or no record.
fn held(home: &Project, project: &Project) -> Option<serde_json::Value> {
    let key = nika_event::source_id::sha256_hex(project.0.as_os_str().as_encoded_bytes());
    let record = home.0.join(".nika/guard").join(key).join("held.json");
    let text = std::fs::read_to_string(record).ok()?;
    let record: serde_json::Value = serde_json::from_str(&text).expect("a JSON record");
    assert_eq!(record["guard_format"], 1);
    assert_eq!(record["root"], project.0.display().to_string());
    Some(record["held"].clone())
}

/// A run refused because it created the project file holds that file under the operator's
/// home: the next run is refused before any event while the file is as held, and once the file
/// holds other content a run starts and completes, the hold lifted.
#[tokio::test]
async fn a_refused_run_holds_the_project_file_it_left() {
    let project = Project::new("held");
    let home = Project::new("held-home");
    let yaml = putting("nika.yaml", "\"./out/**\"");
    let (ran, events) = run_in(&project, &yaml, Rig::holding(&home)).await;
    let outcome = ran.expect("the normal close settles the run");
    assert_refused(&outcome, &events, "`nika.yaml` was created");
    let digest = blake3::hash(b"x").to_hex().to_string();
    assert_eq!(
        held(&home, &project),
        Some(serde_json::json!({ "nika.yaml": {
            "kind": "file", "size": 1, "names": 1, "target": null, "blake3": digest,
        }}))
    );

    let (ran, events) = run_in(&project, &yaml, Rig::holding(&home)).await;
    let Err(RuntimeError::GuardedFileChanged { detail }) = ran else {
        panic!("the run is refused before it starts");
    };
    assert_eq!(
        detail,
        "`nika.yaml` is as it was when a run was refused because it changed: no run starts \
         while it stays so · review it; once it holds other content, runs start again"
    );
    assert!(events.is_empty(), "no event, {} seen", events.len());

    project.put("nika.yaml", "nika: reviewed\n");
    let beside = putting("out/a.txt", "\"./out/**\"");
    let (ran, events) = run_in(&project, &beside, Rig::holding(&home)).await;
    let outcome = ran.expect("the run starts again");
    assert!(outcome.ok, "{:?}", outcome.settlement);
    assert_eq!(terminals(&events), [EventKind::WorkflowCompleted]);
    assert_eq!(held(&home, &project), Some(serde_json::json!({})), "lifted");
}

/// A removed project file is not held: the run is refused, and the next one starts.
#[tokio::test]
async fn a_removed_project_file_is_not_held() {
    let project = Project::new("removed");
    let home = Project::new("removed-home");
    project.put("nika.yaml", "nika: p\n");
    let yaml = "nika: guarded-rm\npermits: { exec: [\"rm\"] }\ntasks:\n  \
                gone:\n    exec: { command: [\"rm\", \"nika.yaml\"] }\n";
    let (ran, events) = run_in(&project, yaml, Rig::holding(&home)).await;
    let outcome = ran.expect("the normal close settles the run");
    assert_refused(&outcome, &events, "`nika.yaml` was removed");
    assert_eq!(held(&home, &project), None, "nothing held");
    assert!(!home.0.join(".nika").exists(), "no guard folder was made");
    let beside = putting("out/a.txt", "\"./out/**\"");
    let (ran, _) = run_in(&project, &beside, Rig::holding(&home)).await;
    assert!(ran.expect("the run starts").ok);
}

/// A guarded runtime given no home keeps and reads no hold: the same refusal, then the next run
/// starts.
#[tokio::test]
async fn a_runtime_without_a_home_keeps_no_hold() {
    let project = Project::new("homeless");
    let yaml = putting("nika.yaml", "\"./out/**\"");
    let (ran, events) = run_in(&project, &yaml, Rig::guarded()).await;
    assert_refused(&ran.expect("settled"), &events, "`nika.yaml` was created");
    let beside = putting("out/a.txt", "\"./out/**\"");
    let (ran, _) = run_in(&project, &beside, Rig::guarded()).await;
    assert!(ran.expect("the run starts").ok);
}

/// A hold that cannot be recorded is said at the end of the refusal, the file named as the
/// refusal names it and the folder on the way named from the home with what is wrong with it.
/// Its guard folder still out of reach, the next run is refused before any event while the file
/// holds content: no hold is known not to be there.
#[tokio::test]
async fn a_hold_that_cannot_be_recorded_is_said_in_the_refusal() {
    let project = Project::new("unheld");
    let home = Project::new("unheld-home");
    home.put(".nika", "not a folder");
    let yaml = putting("nika.yaml", "\"./out/**\"");
    let (ran, events) = run_in(&project, &yaml, Rig::holding(&home)).await;
    let outcome = ran.expect("the normal close settles the run");
    assert_refused(
        &outcome,
        &events,
        "`nika.yaml` was created · review the change, then run again · the hold on `nika.yaml` \
         could not be recorded: `~/.nika` is not a folder",
    );
    let (ran, events) = run_in(&project, &yaml, Rig::holding(&home)).await;
    let Err(RuntimeError::GuardedFileChanged { detail }) = ran else {
        panic!("the run is refused before it starts");
    };
    assert_eq!(
        detail,
        "the hold on `nika.yaml` cannot be checked: `~/.nika` is not a folder · no run that \
         guards this file starts until its guard folder can be read: fix it, then run again"
    );
    assert!(events.is_empty(), "no event, {} seen", events.len());
}
