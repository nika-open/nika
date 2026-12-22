// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use super::*;
use nika_event::EventKind;
use nika_fs::OwnedDir;
use nika_types::resource::{KeyValue, Value as FieldValue};

/// `Permits::allows_exec`, reached through one locally named alias.
///
/// The predicate is nika-schema's and is unchanged; only the spelling at the
/// call sites below is local, so the shell axis reads as a noun here
/// (`GRANTS_SHELL(&permits)`) rather than as a bare accessor.
const GRANTS_SHELL: fn(&Permits) -> bool = Permits::allows_exec;

pub(super) type TestResult<T> = Result<T, Box<dyn std::error::Error>>; // box-dyn-ok(test-harness): cfg(test) fixtures use heterogeneous setup and execution failures

/// A probe cell already holding `rows`: planning never reads the machine.
fn preset(
    rows: Vec<nika_providers::probe::ProviderProbe>,
) -> Arc<OnceLock<Vec<nika_providers::probe::ProviderProbe>>> {
    Arc::new(OnceLock::from(rows))
}

pub(super) fn admitted_driver(files: &[(&str, &str)]) -> TestResult<ServiceExecutionDriver> {
    admitted_driver_with_override(files, None)
}

fn admitted_driver_with_override(
    files: &[(&str, &str)],
    model_override: Option<&str>,
) -> TestResult<ServiceExecutionDriver> {
    let directory = tempfile::tempdir()?;
    for (path, source) in files {
        let path = directory.path().join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, source)?;
    }
    let project = OwnedDir::open(directory.path())?;
    let service = nika_execution::ExecutionService::default();
    let admitted =
        service.admit_with_model_override(&project, Path::new("root.nika"), model_override)?;
    let session = service.begin(admitted);
    ServiceExecutionDriver::new(session.context(), PathBuf::new())
        .ok_or_else(|| std::io::Error::other("admitted context lost its root").into())
}

#[derive(Default)]
struct RecordedEvents(Vec<Event>);

impl EventSink for RecordedEvents {
    fn emit(&mut self, event: Event) {
        self.0.push(event);
    }
}

fn cloud_after_marker_driver() -> TestResult<ServiceExecutionDriver> {
    // If admission regresses, this marker fails before the cloud task can
    // dispatch, so the negative fixture never needs a provider connection.
    let root = r#"nika: root
model: openai/gpt-4.1
permits: { tools: ["nika:jq"] }
tasks:
  marker:
    invoke:
      tool: nika:jq
      args: { input: 1, expression: 'error("marker reached")' }
  cloud:
    after: { marker: success }
    infer: { prompt: hi }
"#;
    let mut driver = admitted_driver(&[("root.nika", root)])?;
    driver.access_probes = preset(Vec::new());
    Ok(driver)
}

#[tokio::test]
async fn planless_authorized_runtime_refuses_before_the_marker_task() -> TestResult<()> {
    let mut driver = cloud_after_marker_driver()?;
    for surface in [DriverSurface::Service, DriverSurface::Local] {
        driver.surface = surface;
        let runtime = driver.compose("openai/gpt-4.1")?;
        assert!(runtime.access_plan().is_none());
        let mut events = RecordedEvents::default();
        let mut stamper = RunSeams::of(None).stamper();
        let error = runtime
            .run(stamper.as_mut(), &mut events)
            .await
            .expect_err("an authorized runtime must carry a frozen plan");
        assert!(matches!(&error, RuntimeError::AccessNoPath { .. }));
        assert_eq!(error.spec_code(), "NIKA-1800");
        assert!(error.wire_message().contains("frozen access plan"));
        assert!(events.0.is_empty(), "not even the prologue may run");
    }
    Ok(())
}

#[tokio::test]
async fn execute_derives_an_omitted_plan_from_its_census_and_effective_model() -> TestResult<()> {
    let driver = cloud_after_marker_driver()?;
    let result = driver.execute(ServiceExecutionOptions::new()).await?;
    assert_eq!(result.status(), ServiceExecutionStatus::Refused);
    assert_eq!(result.error().expect("access refusal").0, "NIKA-1800");
    assert!(result.events().is_empty(), "the marker must never start");
    assert!(result.settlement().is_none(), "no task result was produced");

    // The same captured census admits an effective mock override. The
    // marker then fails in the runtime, proving this is not a blanket refusal.
    let result = driver
        .execute(ServiceExecutionOptions::new().with_model_override(Some("mock/echo".to_owned())))
        .await?;
    assert_eq!(result.status(), ServiceExecutionStatus::Failed);
    assert!(result.settlement().is_some());
    assert!(
        result
            .events()
            .iter()
            .any(|event| event.kind() == "task_failed")
    );
    assert!(
        result
            .error()
            .expect("marker failure")
            .1
            .contains("marker reached")
    );
    Ok(())
}

#[tokio::test]
async fn resident_and_local_runs_rejudge_the_effective_model_before_any_event() -> TestResult<()> {
    let root = "nika: root\nmodel: openai/gpt-5.2\npermits: { tools: [\"nika:jq\"] }\ntasks:\n  first:\n    invoke: { tool: \"nika:jq\", args: { input: 7, expression: \".\" } }\n  say:\n    after: { first: success }\n    infer: { prompt: hi, max_tokens: 32 }\n";
    let mut driver = admitted_driver_with_override(&[("root.nika", root)], Some("mock/echo"))?;
    driver.access_probes = preset(Vec::new());
    let result = driver.execute(ServiceExecutionOptions::new()).await?;
    assert_eq!(result.status(), ServiceExecutionStatus::Refused);
    assert!(
        result.events().is_empty(),
        "no runtime prologue or task effects"
    );
    assert!(result.settlement().is_none());
    let result = driver
        .execute(ServiceExecutionOptions::new().with_model_override(Some("mock/echo".to_owned())))
        .await?;
    assert_eq!(result.status(), ServiceExecutionStatus::Succeeded);

    // CLI and ARM use this same local-surface authorized runner.
    let mut local = driver;
    local.surface = DriverSurface::Local;
    let runtime = local
        .compose("mock/echo")?
        .with_access_plan(local.resolve_access_plan(None, None, &BTreeMap::new()))?;
    let mut events = RecordedEvents::default();
    let mut stamper = RunSeams::of(None).stamper();
    assert!(matches!(
        runtime.run(stamper.as_mut(), &mut events).await,
        Err(RuntimeError::DirtyReport)
    ));
    assert!(events.0.is_empty());
    let runtime = runtime
        .with_model_override(Some("mock/echo".to_owned()))
        .with_access_plan(local.resolve_access_plan(Some("mock/echo"), None, &BTreeMap::new()))?;
    assert_eq!(
        runtime
            .run(stamper.as_mut(), &mut events)
            .await?
            .settlement
            .state,
        RunState::Succeeded
    );
    Ok(())
}

#[tokio::test]
async fn an_effective_override_supplies_a_missing_envelope_model() -> TestResult<()> {
    let root = "nika: root\ntasks:\n  explicit:\n    infer: { model: mock/echo, prompt: first }\n  missing:\n    after: { explicit: success }\n    infer: { prompt: second }\n";
    let mut driver = admitted_driver(&[("root.nika", root)])?;
    driver.access_probes = preset(Vec::new());
    let plan = driver.resolve_access_plan(None, None, &BTreeMap::new());
    assert!(plan.is_admitted());
    assert!(plan.task("explicit").lane("mock/echo").is_some());
    let result = driver.execute(ServiceExecutionOptions::new()).await?;
    assert_eq!(result.status(), ServiceExecutionStatus::Refused);
    assert_eq!(result.error().expect("missing model").0, "NIKA-1800");
    assert!(
        result.events().is_empty(),
        "an unrelated lane cannot waive the missing model"
    );
    assert!(result.settlement().is_none());

    let result = driver
        .execute(ServiceExecutionOptions::new().with_model_override(Some("mock/echo".to_owned())))
        .await?;
    assert_eq!(result.status(), ServiceExecutionStatus::Succeeded);
    assert_eq!(
        result.settlement().expect("executed").state,
        RunState::Succeeded
    );
    assert!(
        driver.workflow().model.is_none(),
        "the authored world stays unchanged"
    );
    Ok(())
}

#[tokio::test]
async fn an_effective_override_never_replaces_an_explicit_task_model() -> TestResult<()> {
    let root = r#"nika: root
permits: { tools: ["nika:jq"] }
tasks:
  marker:
    invoke:
      tool: nika:jq
      args: { input: 1, expression: 'error("marker reached")' }
  explicit:
    after: { marker: success }
    infer: { model: openai/gpt-4.1, prompt: first }
  missing:
    after: { explicit: success }
    infer: { prompt: second }
"#;
    let mut driver = admitted_driver(&[("root.nika", root)])?;
    driver.access_probes = preset(Vec::new());
    let plan = driver.resolve_access_plan(Some("mock/echo"), None, &BTreeMap::new());
    assert!(plan.task("missing").lane("mock/echo").is_some());
    assert!(matches!(
        plan.refusal(),
        Some(nika_providers::PlanRefusal::Lane { model, .. }) if model == "openai/gpt-4.1"
    ));
    let result = driver
        .execute(ServiceExecutionOptions::new().with_model_override(Some("mock/echo".to_owned())))
        .await?;
    assert_eq!(result.status(), ServiceExecutionStatus::Refused);
    assert_eq!(result.error().expect("explicit cloud model").0, "NIKA-1800");
    assert!(result.events().is_empty());
    assert!(result.settlement().is_none());
    Ok(())
}

#[tokio::test]
async fn public_settlement_redacts_the_message_and_preserves_all_other_runtime_facts()
-> TestResult<()> {
    let root = r#"nika: root
permits: { tools: ["nika:jq"] }
tasks:
  boom:
    invoke:
      tool: nika:jq
      args: { input: 1, expression: 'error("cannot open /private/operator-only/secret")' }
"#;
    let driver = admitted_driver(&[("root.nika", root)])?;
    let runtime = driver
        .compose("")?
        .with_access_plan(driver.resolve_access_plan(None, None, &BTreeMap::new()))?;
    let mut events = RecordedEvents::default();
    let mut stamper = RunSeams::of(None).stamper();
    let outcome = runtime.run(stamper.as_mut(), &mut events).await;
    let raw = &outcome.as_ref().expect("task failure settles").settlement;
    assert!(
        raw.error
            .as_ref()
            .expect("failed task")
            .message
            .contains("/private/operator-only/secret")
    );
    let before = raw.clone();
    let result = ServiceExecutionResult::from_runtime(outcome, Vec::new(), None);
    assert_eq!(result.status(), ServiceExecutionStatus::Failed);
    assert!(
        !result
            .error()
            .expect("public diagnosis")
            .1
            .contains("/private/")
    );
    let mut expected = before.clone();
    let error = expected.error.as_mut().expect("failed task");
    error.message = redact_service_message(&error.message);
    assert_eq!(
        result.settlement(),
        Some(&expected),
        "only diagnostic text changes"
    );
    assert_eq!(
        result.run_outcome().map(|run| &run.settlement),
        Some(&before),
        "the in-process outcome remains forensic truth"
    );
    assert!(
        events.0.iter().any(|event| event
            .str_field("error_message")
            .is_some_and(|message| message.contains("/private/operator-only/secret"))),
        "the local terminal frame retains the original diagnosis"
    );

    let result = driver.execute(ServiceExecutionOptions::new()).await?;
    assert!(
        !result
            .settlement()
            .expect("settlement")
            .error
            .as_ref()
            .expect("failed task")
            .message
            .contains("/private/")
    );
    Ok(())
}

/// The path-like words of a diagnosis never leave the process, POSIX or Windows, wherever they
/// stand in it.
#[test]
fn public_message_redaction_drops_every_path_and_keeps_the_rest() {
    let far = format!(
        "failure /private/secret C:\\private\\secret {} /private/end",
        "€".repeat(100)
    );
    assert_eq!(
        redact_service_message(&far),
        format!("failure {}", "€".repeat(100))
    );
}

/// The driver's own result for a run whose one task, `check`, fails with `message`, journaled
/// into a mirror as a resident journals it when `journaled`.
async fn failed_with(
    message: &str,
    journaled: bool,
) -> TestResult<(ServiceExecutionResult, String, RecordedChildTrace)> {
    let root = format!(
        "nika: root\npermits: {{ tools: [\"nika:assert\"] }}\ntasks:\n  check:\n    invoke: {{ tool: \
         \"nika:assert\", args: {{ condition: false, message: \"{message}\" }} }}\n"
    );
    let driver = admitted_driver(&[("root.nika", &root)])?;
    let trace = nika_types::id::TraceId::from(driver.execution_id()).to_string();
    let journal = RecordedChildTrace::default();
    let mut options = ServiceExecutionOptions::new();
    if journaled {
        let lane = journal.clone();
        options = options.with_mirror(Arc::new(move || Box::new(lane.clone())));
    }
    let result = Box::pin(driver.execute(options)).await?;
    assert_eq!(result.status(), ServiceExecutionStatus::Failed);
    Ok((result, trace, journal))
}

/// #2422 · the sentence that says why a run failed is a few hundred bytes, and its end is the
/// part that helps: the result keeps it whole, on the diagnosis and on the settlement.
#[tokio::test]
async fn a_failure_of_a_few_hundred_bytes_is_whole_on_the_result() -> TestResult<()> {
    let sentence = format!(
        "the report names {} and the total is missing from the last page",
        ["an order without a price"; 20].join(", ")
    );
    assert!(sentence.len() > 500, "{}", sentence.len());
    let (result, _, _) = failed_with(&sentence, true).await?;
    let (_, message) = result.error().expect("a failed run says why");
    assert!(
        message.starts_with("task `check`: ") && message.ends_with(&sentence),
        "{message}"
    );
    let settlement = result.settlement().expect("a settled run");
    let settled = settlement.error.as_ref().expect("its failure");
    assert!(settled.message.ends_with(&sentence), "{}", settled.message);
    Ok(())
}

/// #2422 · past the bound the text ends on a whole word, says that it was cut, and names the
/// trace and the task that hold the rest. Without a journal there is no such place, and the
/// marker claims none. Paths leave the text before it is measured. The reason is just short of
/// what `invoke:` keeps of a tool's own words (their last 1,024 bytes), so the journal has it all.
#[tokio::test]
async fn a_failure_past_the_bound_names_the_trace_and_the_task_that_hold_the_rest() -> TestResult<()>
{
    let long = format!(
        "nothing at /private/operator-only/secret {}",
        ["€ order"; 95].join(" ")
    );
    let (result, trace, journal) = failed_with(&long, true).await?;
    let (_, message) = result.error().expect("a failed run says why");
    let marker = format!(" … [cut: the rest is in trace `{trace}`, task `check`]");
    assert!(message.ends_with(&marker), "{message}");
    let kept = message.trim_end_matches(marker.as_str());
    assert!(message.len() <= 1_024, "{}", message.len());
    assert!(!message.contains("private"), "{message}");
    assert!(
        kept.contains("nothing at € order") && (kept.ends_with(" order") || kept.ends_with(" €")),
        "whole words: {kept}"
    );
    let settlement = result.settlement().expect("a settled run");
    let settled = settlement.error.as_ref().expect("its failure");
    assert!(settled.message.ends_with(&marker), "{}", settled.message);
    let held = journal.0.lock().expect("journal lock").iter().any(|event| {
        event.str_field("task") == Some("check")
            && event
                .str_field("detail")
                .is_some_and(|detail| detail.contains(&long))
    });
    assert!(held, "the journal holds the whole message on that task");

    let (result, _, _) = failed_with(&long, false).await?;
    let (_, message) = result.error().expect("a failed run says why");
    assert!(message.ends_with(" … [cut]"), "{message}");
    assert!(!message.contains("trace"), "{message}");
    Ok(())
}

#[derive(Clone, Default)]
struct RecordedChildTrace(
    Arc<std::sync::Mutex<Vec<Event>>>,
    Arc<std::sync::atomic::AtomicUsize>,
);

impl EventSink for RecordedChildTrace {
    fn emit(&mut self, event: Event) {
        self.0.lock().expect("event lock").push(event);
    }
}

impl ChildTrace for RecordedChildTrace {
    fn sink(&mut self) -> &mut dyn EventSink {
        self
    }
    fn metadata(&self) -> ChildTraceMetadata {
        ChildTraceMetadata::default()
    }
}

impl ChildTraceFactory for RecordedChildTrace {
    fn create(&self) -> Box<dyn ChildTrace> {
        self.1.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Box::new(self.clone())
    }
}

fn child_call() -> ChildCall {
    ChildCall::new("./child.nika", BTreeMap::new(), 1)
}

fn codex_probe() -> nika_providers::probe::ProviderProbe {
    use nika_providers::probe::{ExecutionLocus, ProviderProbe, ProviderReadiness};
    ProviderProbe::new(
        "codex",
        false,
        true,
        "",
        false,
        ProviderReadiness::new(
            true,
            true,
            None,
            None,
            false,
            ExecutionLocus::Cloud,
            nika_types::access::AccessClass::Harness,
        ),
        "",
    )
    .with_serves(vec!["openai".to_owned()])
}

#[test]
fn root_and_child_plans_read_the_same_driver_probe_snapshot() -> TestResult<()> {
    let root = "nika: root\nmodel: openai/gpt-4.1\ntasks:\n  say:\n    infer: { prompt: hi }\n  call:\n    invoke: { workflow: ./child.nika }\n";
    let child =
        "nika: child\nmodel: openai/gpt-4.1\ntasks:\n  say:\n    infer: { prompt: child }\n";
    let mut driver = admitted_driver(&[("root.nika", root), ("child.nika", child)])?;
    // Replace the captured facts, not the process environment: the production
    // resolver must read this field rather than probe again. No seat is run.
    driver.access_probes = preset(vec![codex_probe()]);
    let none = BTreeMap::new();
    let root_plan = driver.resolve_access_plan(None, None, &none);
    assert_eq!(root_plan.seats(), ["codex"]);
    let runtime = driver
        .compose("openai/gpt-4.1")?
        .with_access_plan(root_plan.clone())?;
    driver.access_probes = preset(Vec::new());
    assert!(
        driver
            .resolve_access_plan(None, None, &none)
            .seats()
            .is_empty()
    );
    let child_driver = &runtime.child_driver;
    let (_, _, workflow, report) = child_driver
        .load_child(&child_call())
        .map_err(|error| std::io::Error::other(error.message))?;
    let child_plan = child_driver.child_access_plan(&workflow, &report, &none);
    assert_eq!(
        access::lane_rows(&child_plan),
        access::lane_rows(&root_plan)
    );
    assert_eq!(child_plan.seats(), ["codex"]);
    Ok(())
}

/// A pinned registry child is refused at run in the words check uses
/// (spec 14 law 1: check and run agree), stating the present limit without
/// promising the release that would lift it.
#[test]
fn a_registry_child_is_refused_at_run_as_a_present_limit() -> TestResult<()> {
    let root = "nika: root\nmodel: openai/gpt-4.1\ntasks:\n  say:\n    infer: { prompt: hi }\n  call:\n    invoke: { workflow: ./child.nika }\n";
    let child =
        "nika: child\nmodel: openai/gpt-4.1\ntasks:\n  say:\n    infer: { prompt: child }\n";
    let driver = admitted_driver(&[("root.nika", root), ("child.nika", child)])?;
    let runtime = driver.compose("openai/gpt-4.1")?;
    let call = ChildCall::new("registry:acme/x@1.0.0", BTreeMap::new(), 1);
    let Err(refusal) = runtime.child_driver.load_child(&call) else {
        return Err("a registry child must be refused".into());
    };
    assert_eq!(refusal.code, "NIKA-COMP-001");
    assert!(
        refusal
            .message
            .contains("this engine does not run registry children"),
        "{}",
        refusal.message
    );
    assert!(
        !refusal.message.contains("lands with"),
        "{}",
        refusal.message
    );
    Ok(())
}

/// A signed-in seat named `id` that serves `openai` models.
fn seat_probe(id: &str) -> nika_providers::probe::ProviderProbe {
    let mut probe = codex_probe();
    probe.id = id.to_owned();
    probe
}

/// A child reads its own file's selections, judged when it starts (spec 14 §The route of a
/// child): the route an input picks comes from the `args` its parent gives, and a value the
/// choice does not offer refuses the child before it starts.
#[test]
fn a_child_takes_the_route_its_parents_args_pick() -> TestResult<()> {
    let root = "nika: root\nmodel: openai/gpt-4.1\ntasks:\n  say:\n    infer: { prompt: hi }\n  call:\n    invoke: { workflow: ./child.nika }\n";
    let child = "nika: child\nmodel: openai/gpt-4.1\ninputs:\n  seat: { type: { enum: [codex, \
                 claude-code] }, default: codex }\npermits: {}\ntasks:\n  say:\n    agent: { \
                 prompt: child, access: { via: \"${{ inputs.seat }}\", protocol: acp } }\n";
    let driver = admitted_driver(&[("root.nika", root), ("child.nika", child)])?;
    let runtime = driver
        .compose("openai/gpt-4.1")?
        .with_access_probes(vec![codex_probe(), seat_probe("claude-code")]);
    let child_driver = &runtime.child_driver;
    let (_, _, workflow, report) = child_driver
        .load_child(&child_call())
        .map_err(|error| std::io::Error::other(error.message))?;
    let plan_for = |seat: &str| {
        let args = BTreeMap::from([("seat".to_owned(), serde_json::json!(seat))]);
        child_driver.child_access_plan(&workflow, &report, &args)
    };
    let default = child_driver.child_access_plan(&workflow, &report, &BTreeMap::new());
    assert!(default.is_admitted(), "{:?}", default.refusal());
    assert_eq!(
        default.task("say").seat_for("openai/gpt-4.1"),
        Some("codex")
    );
    let picked = plan_for("claude-code");
    assert!(picked.is_admitted(), "{:?}", picked.refusal());
    assert_eq!(
        picked.task("say").seat_for("openai/gpt-4.1"),
        Some("claude-code")
    );
    let refused = plan_for("antigravity");
    let Some(nika_runtime::RuntimeError::AccessNoPath { message }) =
        nika_runtime::plan_refusal(&refused)
    else {
        return Err(format!("a route the choice does not offer: {:?}", refused.refusal()).into());
    };
    assert!(message.contains("task `say`"), "{message}");
    Ok(())
}

#[test]
fn a_child_resolves_its_own_model_under_the_parents_explicit_pin() -> TestResult<()> {
    let root = "nika: root\nmodel: openai/gpt-4.1\ntasks:\n  say:\n    infer: { prompt: hi }\n  call:\n    invoke: { workflow: ./child.nika }\n";
    let child =
        "nika: child\nmodel: openai/gpt-4.1-mini\ntasks:\n  say:\n    infer: { prompt: child }\n";
    let driver = admitted_driver(&[("root.nika", root), ("child.nika", child)])?;
    let probes = vec![codex_probe()];
    let plan = access::resolve_plan_over(
        driver.workflow(),
        driver.report(),
        None,
        Some("codex"),
        &probes,
    );
    assert!(plan.is_admitted(), "{plan:?}");
    assert!(plan.task("say").lane("openai/gpt-4.1-mini").is_none());
    let runtime = driver
        .compose("openai/gpt-4.1")?
        .with_access_probes(probes)
        .with_access_plan(plan)?;
    let child_driver = &runtime.child_driver;
    let (_, _, workflow, report) = child_driver
        .load_child(&child_call())
        .map_err(|error| std::io::Error::other(error.message))?;
    let child_plan = child_driver.child_access_plan(&workflow, &report, &BTreeMap::new());
    assert!(child_plan.is_admitted(), "{child_plan:?}");
    assert_eq!(child_plan.pin.as_deref(), Some("codex"));
    assert_eq!(child_plan.seats(), ["codex"]);
    assert!(child_plan.task("say").lane("openai/gpt-4.1").is_none());
    let rows = access::lane_rows(&child_plan);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["model"], "openai/gpt-4.1-mini");
    assert_eq!(rows[0]["chosen"], "harness");
    assert_eq!(rows[0]["access"], "codex");
    assert_eq!(rows[0]["pinned"], true);
    Ok(())
}

#[tokio::test]
async fn an_unavailable_child_pin_refuses_before_starting_its_trace_or_tasks() -> TestResult<()> {
    let root = "nika: root\ntasks:\n  call:\n    invoke: { workflow: ./child.nika }\n";
    let child = "nika: child\nmodel: mock/echo\ntasks:\n  say:\n    infer: { prompt: child }\n";
    let trace = RecordedChildTrace::default();
    let driver = admitted_driver(&[("root.nika", root), ("child.nika", child)])?
        .with_child_trace_factory(Arc::new(trace.clone()));
    let plan = driver.resolve_access_plan_over(None, Some("codex"), &[]);
    let runtime = driver
        .compose("")?
        .with_access_pin(Some("codex".to_owned()))
        .with_access_probes(Vec::new())
        .with_access_plan(plan)?;
    let result = runtime.child_driver.run_child(child_call()).await;
    assert!(
        result.is_err(),
        "the child must not silently take its ready mock lane"
    );
    assert!(trace.0.lock().expect("trace lock").is_empty());
    assert_eq!(
        trace.1.load(std::sync::atomic::Ordering::Relaxed),
        0,
        "even the effectful child-trace factory remains uncalled"
    );
    Ok(())
}

#[test]
fn a_child_that_names_a_state_folder_is_refused_at_admission() -> TestResult<()> {
    // Spec 10 §The state folder: a workflow that names its state folder, or holds a grant on any
    // state folder, is never called as a child; the run refuses it before any task of it runs.
    let parse = |yaml: &str| {
        nika_schema::parse(yaml, FileId::new(0), ParseMode::Strict).map_err(|e| e.to_string())
    };
    let keeper = parse(
        "nika: keeper\nmodel: mock/echo\npermits:\n  fs:\n    read: [\"./.nika/state/keeper/\"]\n    \
         write: [\"./.nika/state/keeper/\"]\ntasks:\n  say:\n    infer: { prompt: kept }\n",
    )?;
    let other = parse(
        "nika: other\nmodel: mock/echo\npermits:\n  fs:\n    read: [\"./.nika/state/keeper/x\"]\n\
         tasks:\n  say:\n    infer: { prompt: read }\n",
    )?;
    let plain =
        parse("nika: plain\nmodel: mock/echo\ntasks:\n  say:\n    infer: { prompt: hi }\n")?;
    for (workflow, name) in [(&keeper, "keeper.nika"), (&other, "other.nika")] {
        let refused = super::state_folder_child_refusal(workflow, name).ok_or("refused")?;
        assert_eq!(refused.code, "NIKA-AUTH-013", "{name}");
        assert!(refused.message.contains(name), "{}", refused.message);
    }
    assert!(super::state_folder_child_refusal(&plain, "plain.nika").is_none());
    Ok(())
}

#[tokio::test]
async fn a_captured_child_runs_and_stamps_its_own_frozen_plan() -> TestResult<()> {
    let root = "nika: root\nmodel: openai/gpt-4.1\ntasks:\n  say:\n    infer: { prompt: parent }\n  call:\n    invoke: { workflow: ./child.nika }\n";
    let child = "nika: child\nmodel: mock/echo\ntasks:\n  say:\n    infer: { prompt: child }\n";
    let trace = RecordedChildTrace::default();
    let driver = admitted_driver(&[("root.nika", root), ("child.nika", child)])?
        .with_child_trace_factory(Arc::new(trace.clone()));
    let plan = access::resolve_plan_over(
        driver.workflow(),
        driver.report(),
        Some("mock/echo"),
        Some("mock"),
        &[],
    );
    let runtime = driver
        .compose("mock/echo")?
        .with_model_override(Some("mock/echo".to_owned()))
        .with_access_probes(Vec::new())
        .with_access_plan(plan)?;
    let mut stamper = RunSeams::of(None).stamper();
    let mut root_events = RecordedEvents::default();
    let result = runtime.run(stamper.as_mut(), &mut root_events).await?;
    assert_eq!(result.settlement.state, RunState::Succeeded);
    let child_events = trace.0.lock().expect("trace lock");
    let boot = child_events
        .iter()
        .find(|event| event.str_field("access_plan").is_some())
        .expect("child boot carries the attached plan");
    assert_eq!(boot.str_field("access_pin"), Some("mock"));
    let rows: serde_json::Value =
        serde_json::from_str(boot.str_field("access_plan").expect("plan"))?;
    assert_eq!(rows[0]["model"], "mock/echo");
    assert_eq!(rows[0]["access"], "mock");
    assert_eq!(rows[0]["pinned"], true);
    assert!(
        child_events
            .iter()
            .any(|event| event.kind == EventKind::WorkflowCompleted)
    );
    Ok(())
}

#[test]
fn service_event_projection_drops_every_runtime_field() {
    let execution = ExecutionId::from_bytes([7; 16]);
    let mut sink = ServiceEventSink::new(Some(execution));
    let event = Event::new(
        EventId::nil(),
        Timestamp::from_unix_ms(10),
        EventKind::TaskCompleted,
    )
    .with_field(KeyValue::new(
        "output",
        FieldValue::string("secret-shaped-provider-payload"),
    ));
    sink.emit(event);

    let projected = sink.into_events();
    assert_eq!(projected.len(), 1);
    assert_eq!(projected[0].kind(), "task_completed");
    assert_eq!(projected[0].execution(), Some(execution));
    assert!(!format!("{projected:?}").contains("secret-shaped"));
    assert!(!format!("{projected:?}").contains("output"));
}

#[test]
fn absent_parent_caps_every_child_at_zero() {
    let effective = effective_permits(None, None);
    assert_eq!(effective, Permits::new());
    assert!(!GRANTS_SHELL(&effective));
    assert!(!effective.allows_tool("nika:fetch"));

    let mut child = Permits::new();
    child.exec = Some(nika_schema::types::ExecPermit::Any);
    assert!(!GRANTS_SHELL(&effective_permits(Some(&child), None)));

    let mut parent = Permits::new();
    parent.exec = Some(nika_schema::types::ExecPermit::Any);
    // An absent child block is the declared zero, never the parent's grant
    // (spec 01-envelope §permits · the run-time boundary matches the check).
    assert!(!GRANTS_SHELL(&effective_permits(None, Some(&parent))));
    // A child that DECLARES exec still intersects the parent and keeps it.
    assert!(GRANTS_SHELL(&effective_permits(
        Some(&child),
        Some(&parent)
    )));
}

#[test]
fn an_absent_child_permits_block_is_zero_authority_at_run() {
    // spec 01-envelope §permits: an absent `permits:` block is the declared
    // zero at run as at check; it never inherits the parent's boundary.
    let mut parent = Permits::new();
    parent.fs = Some(nika_schema::types::FsPermits::new(
        Vec::new(),
        vec!["./out/**".to_owned()],
    ));
    assert_eq!(effective_permits(None, Some(&parent)), Permits::new());
}

#[test]
fn an_absent_and_an_empty_child_permits_block_agree_at_run() {
    // The two spellings of zero authority — an absent block and `permits: {}`
    // — compute the same run-time boundary under any parent.
    let mut parent = Permits::new();
    parent.fs = Some(nika_schema::types::FsPermits::new(
        Vec::new(),
        vec!["./out/**".to_owned()],
    ));
    let empty = Permits::new();
    assert_eq!(
        effective_permits(None, Some(&parent)),
        effective_permits(Some(&empty), Some(&parent)),
    );
}

/// An admitted driver whose anchored file plane is `directory`, so a child
/// reads the real files written beside its workflows.
fn project_driver(
    directory: &tempfile::TempDir,
    files: &[(&str, &str)],
) -> TestResult<ServiceExecutionDriver> {
    project_driver_at(directory, files, "root.nika")
}

/// [`project_driver`] whose root workflow is `root`, a path under `directory`.
fn project_driver_at(
    directory: &tempfile::TempDir,
    files: &[(&str, &str)],
    root: &str,
) -> TestResult<ServiceExecutionDriver> {
    for (path, text) in files {
        let path = directory.path().join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, text)?;
    }
    let project = OwnedDir::open(directory.path())?;
    let service = nika_execution::ExecutionService::default();
    let admitted = service.admit_with_model_override(&project, Path::new(root), None)?;
    let session = service.begin(admitted);
    ServiceExecutionDriver::new(session.context(), directory.path())
        .ok_or_else(|| std::io::Error::other("admitted context lost its root").into())
}

/// The runtime twin of the composition meet (spec 14 laws 3/4). The root grants
/// `./references/**`; a child that declares and reads exactly
/// `./references/preview-shell.html` runs under child ∩ parent
/// (`effective_permits`) and reads the file. Handed a parent boundary that
/// does not cover its literal, a child is refused `NIKA-SEC-004` although
/// its own block grants the file.
#[tokio::test]
async fn a_child_literal_inside_the_parent_glob_is_read_at_run() -> TestResult<()> {
    let reader = |path: &str| {
        format!(
            "nika: reader\npermits:\n  tools: [\"nika:read\"]\n  fs: {{ read: [\"{path}\"] }}\ntasks:\n  read:\n    invoke: {{ tool: \"nika:read\", args: {{ path: \"{path}\" }} }}\noutputs:\n  text: ${{{{ tasks.read.output }}}}\n"
        )
    };
    let root = "nika: root\npermits:\n  tools: [\"nika:read\"]\n  fs: { read: [\"./references/**\", \"./other/**\"] }\ntasks:\n  inside:\n    invoke: { workflow: \"./inside.nika\" }\n  outside:\n    invoke: { workflow: \"./outside.nika\" }\n";
    let (inside, outside) = (
        reader("./references/preview-shell.html"),
        reader("./other/x.html"),
    );
    let directory = tempfile::tempdir()?;
    let driver = project_driver(
        &directory,
        &[
            ("root.nika", root),
            ("inside.nika", &inside),
            ("outside.nika", &outside),
            ("references/preview-shell.html", "<p>shell</p>"),
            ("other/x.html", "<p>other</p>"),
        ],
    )?;
    let call = |target: &str, globs: &[&str]| {
        let mut parent = Permits::new();
        parent.tools = Some(vec!["nika:read".to_owned()]);
        parent.fs = Some(nika_schema::types::FsPermits::new(
            globs.iter().map(|glob| (*glob).to_owned()).collect(),
            Vec::new(),
        ));
        ChildCall::new(target, BTreeMap::new(), 1).with_parent_permits(Some(parent))
    };
    let not_run = |refusal: ChildRunRefusal| std::io::Error::other(refusal.message);

    let read = driver
        .run_child(call("./inside.nika", &["./references/**", "./other/**"]))
        .await
        .map_err(not_run)?;
    assert!(read.ok, "{:?}", read.failure);
    assert_eq!(read.outputs.get("text"), Some(&Value::from("<p>shell</p>")));

    let refused = driver
        .run_child(call("./outside.nika", &["./references/**"]))
        .await
        .map_err(not_run)?;
    assert!(!refused.ok, "the meet is empty, so the read is refused");
    let (code, message) = refused
        .failure
        .ok_or("the refused read names its failure")?;
    assert_eq!(code, "NIKA-SEC-004", "{message}");
    Ok(())
}

/// Spec 02 §Vision inputs · a child's `vision:` file is a read under child ∩ parent, from the
/// child's own project root: inside the meet the file is read and the model answers; outside
/// it the task fails `NIKA-SEC-004` although the child's own block grants the file.
#[tokio::test]
async fn a_childs_vision_file_is_read_under_the_meet_of_both_boundaries() -> TestResult<()> {
    let looker = |path: &str| {
        format!(
            "nika: looker\nmodel: mock/echo\npermits:\n  fs: {{ read: [\"{path}\"] }}\ntasks:\n  \
             look:\n    infer:\n      prompt: \"describe\"\n      max_tokens: 16\n      \
             vision:\n        - {{ source: file, path: \"{path}\" }}\noutputs:\n  text: \
             ${{{{ tasks.look.output }}}}\n"
        )
    };
    let root = "nika: root\npermits:\n  fs: { read: [\"./references/**\", \"./other/**\"] }\ntasks:\n  inside:\n    invoke: { workflow: \"./inside.nika\" }\n  outside:\n    invoke: { workflow: \"./outside.nika\" }\n";
    let (inside, outside) = (looker("./references/flow.png"), looker("./other/flow.png"));
    let png = "\u{89}PNG-not-a-real-image";
    let directory = tempfile::tempdir()?;
    let driver = project_driver(
        &directory,
        &[
            ("root.nika", root),
            ("inside.nika", &inside),
            ("outside.nika", &outside),
            ("references/flow.png", png),
            ("other/flow.png", png),
        ],
    )?;
    let call = |target: &str, globs: &[&str]| {
        let mut parent = Permits::new();
        parent.fs = Some(nika_schema::types::FsPermits::new(
            globs.iter().map(|glob| (*glob).to_owned()).collect(),
            Vec::new(),
        ));
        ChildCall::new(target, BTreeMap::new(), 1).with_parent_permits(Some(parent))
    };
    let not_run = |refusal: ChildRunRefusal| std::io::Error::other(refusal.message);

    let read = driver
        .run_child(call("./inside.nika", &["./references/**", "./other/**"]))
        .await
        .map_err(not_run)?;
    assert!(read.ok, "{:?}", read.failure);

    let refused = driver
        .run_child(call("./outside.nika", &["./references/**"]))
        .await
        .map_err(not_run)?;
    assert!(!refused.ok, "the meet does not hold the file");
    let (code, message) = refused
        .failure
        .ok_or("the refused read names its failure")?;
    assert_eq!(code, "NIKA-SEC-004", "{message}");
    Ok(())
}

#[test]
fn service_driver_runs_a_child_from_the_owned_snapshot() -> TestResult<()> {
    // Pin the normal test-thread budget explicitly: a larger ambient
    // RUST_MIN_STACK must not hide growth in nested production futures.
    std::thread::Builder::new()
        .name("service-child-normal-stack".to_owned())
        .stack_size(2 * 1024 * 1024)
        .spawn(|| {
            let executor = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("current-thread executor");
            executor
                .block_on(assert_owned_snapshot_child())
                .expect("nested execution on the normal stack");
        })?
        .join()
        .expect("normal-stack execution thread");
    Ok(())
}

async fn assert_owned_snapshot_child() -> TestResult<()> {
    let root = "nika: root\npermits:\n  tools: [\"nika:jq\"]\ntasks:\n  call:\n    invoke: { workflow: \"./child.nika\" }\noutputs:\n  value: ${{ tasks.call.output.value }}\n";
    let child = "nika: child\npermits:\n  tools: [\"nika:jq\"]\ntasks:\n  value:\n    invoke:\n      tool: nika:jq\n      args: { input: 7, expression: \".\" }\noutputs:\n  value: ${{ tasks.value.output }}\n";
    let trace = RecordedChildTrace::default();
    let driver = admitted_driver(&[("root.nika", root), ("child.nika", child)])?
        .with_child_trace_factory(Arc::new(trace.clone()));
    let execution_id = driver.execution_id();
    let result = driver.execute(ServiceExecutionOptions::new()).await?;
    let (status, events) = result.into_parts();

    assert_eq!(status, ServiceExecutionStatus::Succeeded);
    assert!(!events.is_empty());
    assert!(
        events
            .iter()
            .all(|event| event.execution() == Some(execution_id))
    );
    assert_eq!(trace.1.load(std::sync::atomic::Ordering::Relaxed), 1);
    let child_events = trace.0.lock().expect("child events");
    let started = child_events
        .iter()
        .find(|event| event.kind == EventKind::WorkflowStarted)
        .expect("the captured child actually started");
    let source_sha = sha256_hex(child.as_bytes());
    assert_eq!(
        started.str_field("workflow_sha256"),
        Some(source_sha.as_str())
    );
    let completed = child_events
        .iter()
        .find(|event| event.kind == EventKind::TaskCompleted)
        .expect("the child's jq task actually completed");
    assert_eq!(completed.str_field("task"), Some("value"));
    assert_eq!(completed.str_field("output"), Some("7"));
    assert!(
        child_events
            .iter()
            .any(|event| event.kind == EventKind::WorkflowCompleted)
    );
    Ok(())
}

#[tokio::test]
async fn failed_root_run_projects_a_nika_code_without_paths() -> TestResult<()> {
    let root = "nika: root\npermits:\n  tools: [\"nika:jq\"]\ntasks:\n  boom:\n    invoke:\n      tool: nika:jq\n      args: { input: 1, expression: \"error(\\\"gauntlet\\\")\" }\n";
    let driver = admitted_driver(&[("root.nika", root)])?;
    let result = driver.execute(ServiceExecutionOptions::new()).await?;
    assert_eq!(result.status(), ServiceExecutionStatus::Failed);
    let (code, message) = result.error().expect("failed run diagnosis");
    assert!(code.starts_with("NIKA-"), "{code} {message}");
    assert!(!message.contains('/'), "{message}");
    Ok(())
}

#[tokio::test]
async fn independently_parsed_workflow_and_report_cannot_replace_the_admitted_pair()
-> TestResult<()> {
    let admitted = "nika: admitted\npermits: { tools: [\"nika:jq\"] }\ntasks:\n  value:\n    invoke: { tool: \"nika:jq\", args: { input: 7, expression: \".\" } }\n";
    let independent = "nika: independent\ntasks:\n  broken:\n    after: { missing: success }\n    invoke: { tool: \"nika:jq\", args: { input: 9, expression: \".\" } }\n";
    let independent_workflow = nika_schema::parse(independent, FileId::new(0), ParseMode::Strict)?;
    let independent_report = nika_check::check(&independent_workflow);
    assert!(!independent_report.is_clean());

    let driver = admitted_driver(&[("root.nika", admitted)])?;
    assert_eq!(
        driver
            .workflow()
            .workflow
            .as_ref()
            .map(|name| name.value.as_str()),
        Some("admitted")
    );
    assert!(driver.report().is_clean());
    let result = driver.execute(ServiceExecutionOptions::new()).await?;

    assert_eq!(result.status(), ServiceExecutionStatus::Succeeded);
    Ok(())
}

#[tokio::test]
async fn service_result_exposes_declared_outputs_without_debug_or_event_leakage() -> TestResult<()>
{
    const SECRET: &str = "sk-live-service-output-must-stay-redacted";
    let root = format!(
        "nika: output-redaction\npermits: {{ tools: [\"nika:jq\"] }}\ntasks:\n  value:\n    invoke: {{ tool: \"nika:jq\", args: {{ input: \"{SECRET}\", expression: \".\" }} }}\noutputs:\n  value: ${{{{ tasks.value.output }}}}\n"
    );
    let driver = admitted_driver(&[("root.nika", &root)])?;
    let result = driver.execute(ServiceExecutionOptions::new()).await?;
    let debug = format!("{result:?}");
    let accessors = format!("{:?} {:?}", result.status(), result.events());
    assert_eq!(result.outputs()["value"], serde_json::json!(SECRET));
    let (status, events) = result.into_parts();
    let parts = format!("{status:?} {events:?}");

    assert_eq!(status, ServiceExecutionStatus::Succeeded);
    assert!(!debug.contains(SECRET));
    assert!(!accessors.contains(SECRET));
    assert!(!parts.contains(SECRET));
    Ok(())
}

#[tokio::test]
async fn service_result_never_exposes_pause_material() -> TestResult<()> {
    const SECRET_QUESTION: &str = "pause-with-sk-live-question-material";
    let root = format!(
        "nika: pause-redaction\npermits: {{ tools: [\"nika:prompt\"] }}\ntasks:\n  ask:\n    invoke: {{ tool: \"nika:prompt\", args: {{ mode: \"input\", message: \"{SECRET_QUESTION}\" }} }}\n"
    );
    let driver = admitted_driver(&[("root.nika", &root)])?;
    let result = driver.execute(ServiceExecutionOptions::new()).await?;
    let debug = format!("{result:?}");
    let accessors = format!("{:?} {:?}", result.status(), result.events());
    let (status, events) = result.into_parts();
    let parts = format!("{status:?} {events:?}");

    assert_eq!(status, ServiceExecutionStatus::Paused);
    assert!(!debug.contains(SECRET_QUESTION));
    assert!(!accessors.contains(SECRET_QUESTION));
    assert!(!parts.contains(SECRET_QUESTION));
    Ok(())
}

/// One Door · wave 1b: the driver executes the plan the door hands in —
/// an admitted mock lane runs; a lane with no ready path refuses BEFORE
/// any task (`NIKA-1800` on the refused status).
#[tokio::test]
async fn the_options_plan_is_executed_as_resolved() -> TestResult<()> {
    let root = "nika: root\nmodel: mock/echo\ntasks:\n  say:\n    infer: { prompt: hi }\n";
    let driver = admitted_driver(&[("root.nika", root)])?;
    // Resolved over the real probe rows: mock is compiled in, always admitted.
    let plan = driver.resolve_access_plan(None, None, &BTreeMap::new());
    assert!(plan.is_admitted(), "{plan:?}");
    let result = driver
        .execute(ServiceExecutionOptions::new().with_access_plan(plan))
        .await?;
    assert_eq!(result.status(), ServiceExecutionStatus::Succeeded);

    // The same file under a plan whose lane is refused: nothing runs.
    let refused = nika_providers::ExecutionAccessPlan::new(
        BTreeMap::from([(
            "mock/echo".to_owned(),
            nika_providers::LaneVerdict::Refused(
                nika_providers::resolve_access::AccessRefusal::new("mock/echo", "mock", Vec::new()),
            ),
        )]),
        None,
        None,
        None,
    );
    let result = driver
        .execute(ServiceExecutionOptions::new().with_access_plan(refused))
        .await?;
    assert_eq!(result.status(), ServiceExecutionStatus::Refused);
    let (code, message) = result.error().expect("a refusal names its code");
    assert_eq!(code, "NIKA-1800", "{message}");
    assert!(result.events().is_empty(), "nothing ran");
    assert!(result.settlement().is_none());
    Ok(())
}

/// C4 · a host account never moves where effects land (the configured local
/// composition keeps `production_runtime`'s root), and a nested child of the
/// configured Run composes with that same account: its terminal frame carries
/// the shared receipt, where the unconfigured Run's child carries none.
#[tokio::test]
async fn a_configured_run_keeps_its_root_and_hands_its_account_to_children() -> TestResult<()> {
    let root = "nika: root\nmodel: mock/echo\ntasks:\n  say:\n    infer: { prompt: parent }\n  call:\n    invoke: { workflow: ./child.nika }\n";
    let child = "nika: child\nmodel: mock/echo\ntasks:\n  say:\n    infer: { prompt: child }\n";
    let directory = tempfile::tempdir()?;
    std::fs::write(directory.path().join("root.nika"), root)?;
    std::fs::write(directory.path().join("child.nika"), child)?;
    let project = OwnedDir::open(directory.path())?;
    let service = nika_execution::ExecutionService::default();
    let admitted = service.admit_with_model_override(&project, Path::new("root.nika"), None)?;
    let session = service.begin(admitted);
    let trace = RecordedChildTrace::default();
    let driver = ServiceExecutionDriver::for_local_interface(session.context(), directory.path())
        .ok_or("admitted context lost its root")?
        .with_child_trace_factory(Arc::new(trace.clone()));
    let mut config = RuntimeConfig::new(None, 0);
    config.inference_admission = Some(nika_providers::InferenceAdmission::observe_run());
    let mut roots = Vec::new();
    for configured in [false, true] {
        let plan = access::resolve_plan_over(
            driver.workflow(),
            driver.report(),
            Some("mock/echo"),
            Some("mock"),
            &[],
        );
        let composed = if configured {
            driver.compose_with_config("mock/echo", config.clone())?
        } else {
            driver.compose("mock/echo")?
        };
        let runtime = composed
            .with_access_probes(Vec::new())
            .with_access_plan(plan)?;
        let mut stamper = RunSeams::of(None).stamper();
        let mut events = RecordedEvents::default();
        let result = runtime.run(stamper.as_mut(), &mut events).await?;
        assert_eq!(result.settlement.state, RunState::Succeeded);
        let started = events
            .0
            .iter()
            .find(|event| event.kind == EventKind::WorkflowStarted)
            .ok_or("a boot frame")?;
        roots.push(
            started
                .str_field("project_root_fingerprint")
                .map(str::to_owned),
        );
    }
    assert!(roots[0].is_some());
    assert_eq!(
        roots[0], roots[1],
        "an account never moves the project root"
    );
    let child_events = trace.0.lock().expect("trace lock");
    let stamped: Vec<bool> = child_events
        .iter()
        .filter(|event| event.is_terminal())
        .map(|event| event.str_field("inference_admission").is_some())
        .collect();
    assert_eq!(
        stamped,
        [false, true],
        "only the configured Run's child shares it"
    );
    Ok(())
}

/// C6 · `execute` composes with a host-bound configuration exactly as
/// `compose_with_config` does: the configured Run's terminal frame carries
/// its account's receipt, the default composition's carries none.
#[tokio::test]
async fn execute_composes_with_a_host_bound_runtime_config() -> TestResult<()> {
    let root = "nika: root\nmodel: mock/echo\ntasks:\n  say:\n    infer: { prompt: hi }\n";
    let directory = tempfile::tempdir()?;
    std::fs::write(directory.path().join("root.nika"), root)?;
    let project = OwnedDir::open(directory.path())?;
    let service = nika_execution::ExecutionService::default();
    let mut stamped = Vec::new();
    for configured in [false, true] {
        let admitted = service.admit_with_model_override(&project, Path::new("root.nika"), None)?;
        let session = service.begin(admitted);
        let driver = ServiceExecutionDriver::new(session.context(), directory.path())
            .ok_or("admitted context lost its root")?;
        let plan =
            access::resolve_plan_over(driver.workflow(), driver.report(), None, Some("mock"), &[]);
        let trace = RecordedChildTrace::default();
        let lane = trace.clone();
        let mirror: MirrorFactory = Arc::new(move || Box::new(lane.clone()));
        let mut options = ServiceExecutionOptions::new()
            .with_access_plan(plan)
            .with_mirror(mirror);
        if configured {
            let mut config = RuntimeConfig::new(None, 0);
            config.inference_admission = Some(nika_providers::InferenceAdmission::observe_run());
            options = options.with_runtime_config(config);
        }
        let result = driver.execute(options).await?;
        assert_eq!(result.status(), ServiceExecutionStatus::Succeeded);
        let events = trace.0.lock().expect("trace lock");
        stamped.push(
            events
                .iter()
                .filter(|event| event.is_terminal())
                .any(|event| event.str_field("inference_admission").is_some()),
        );
    }
    assert_eq!(stamped, [false, true], "only the configured Run is metered");
    Ok(())
}

/// C6 (moved with the host's file witness) · the files a Run binds, in task
/// order: a read input, then write targets where only a literal
/// `create_dirs: true` lets a missing parent through (false, absent and
/// templated never do); a dynamic path is that task's refusal, in its place.
#[test]
fn bound_files_name_reads_writes_and_refusals_in_task_order() -> TestResult<()> {
    let wf = nika_schema::parse(
        "nika: t\npermits:\n  tools: [nika:read, nika:write]\n  fs: { read: [./in/**], write: [./out/**] }\ninputs:\n  p: { type: string, default: x }\nconst:\n  mk: true\ntasks:\n  r:\n    invoke: { tool: nika:read, args: { path: ./in/brief.md } }\n  a:\n    invoke: { tool: nika:write, args: { path: ./out/a.txt, content: x, create_dirs: true } }\n  b:\n    invoke: { tool: nika:write, args: { path: ./out/b.txt, content: x, create_dirs: false } }\n  c:\n    invoke: { tool: nika:write, args: { path: ./out/c.txt, content: x } }\n  d:\n    invoke: { tool: nika:write, args: { path: ./out/d.txt, content: x, create_dirs: \"${{ const.mk }}\" } }\n  e:\n    invoke: { tool: nika:read, args: { path: \"${{ inputs.p }}\" } }\n",
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )?;
    let bound = run_cost::bound_files(&wf);
    let file = |path: &str, write| {
        Ok(run_cost::BoundFile {
            path: PathBuf::from(path),
            write,
        })
    };
    assert_eq!(
        bound,
        [
            file("in/brief.md", None),
            file("out/a.txt", Some(true)),
            file("out/b.txt", Some(false)),
            file("out/c.txt", Some(false)),
            file("out/d.txt", Some(false)),
            Err(run_cost::RunShapeError::DynamicPath),
        ]
    );
    Ok(())
}

/// C6 · Run readiness (moved from the host with its law): an unbounded unknown
/// route, a wrong endpoint, no model and a declared-free shape, judged here.
const READINESS_MODEL: &str = "openai/gpt-oss-120b";
const READINESS_SOURCE: &str = "nika: bounded\nmodel: openai/gpt-oss-120b\ntasks:\n  draft:\n    infer: { prompt: text, max_tokens: 32, schema: { type: string } }\n";

fn readiness_plan() -> nika_providers::ExecutionAccessPlan {
    use nika_providers::probe::{ExecutionLocus, ProviderProbe, ProviderReadiness};
    nika_providers::resolve_execution_plan(
        &[nika_providers::ModelNeed::new(READINESS_MODEL, true, false)],
        &[ProviderProbe::new(
            "openai",
            true,
            true,
            "OPENAI_API_KEY",
            false,
            ProviderReadiness::new(
                true,
                true,
                None,
                None,
                true,
                ExecutionLocus::Cloud,
                nika_types::access::AccessClass::Api,
            ),
            "https://api.scaleway.ai/example-project/v1",
        )],
        Some("api"),
    )
}

fn readiness_parsed(source: &str) -> RawWorkflow {
    nika_schema::parse(
        source,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .unwrap()
}

#[test]
fn unbounded_unknown_and_wrong_endpoint_stay_unready() {
    let wf = readiness_parsed(&READINESS_SOURCE.replace(", max_tokens: 32", ""));
    let config = nika_providers::ProvidersConfig::new()
        .with_base_url("openai", "https://api.scaleway.ai/example-project/v1");
    let blocker = run_cost::readiness(&wf, &readiness_plan(), &config).unwrap();
    assert!(blocker.contains("cannot obtain a bounded choice"));
    let config =
        nika_providers::ProvidersConfig::new().with_base_url("openai", "http://localhost:12345/v1");
    assert!(
        run_cost::readiness(
            &readiness_parsed(READINESS_SOURCE),
            &readiness_plan(),
            &config
        )
        .is_some()
    );
}

#[test]
fn no_model_plan_has_no_monetary_blocker() {
    let plan = nika_providers::resolve_execution_plan(&[], &[], None);
    let wf = readiness_parsed(
        "nika: local\npermits: { tools: ['nika:assert'] }\ntasks:\n  ok:\n    invoke: { tool: 'nika:assert', args: { condition: true } }\n",
    );
    assert_eq!(
        run_cost::readiness(&wf, &plan, &nika_providers::ProvidersConfig::new()),
        None
    );
}

/// C2 · Check mirrors the Run: bounded text on an exact declared-free route
/// is run ready; the same route with vision is not, and says which task.
#[test]
fn a_declared_free_route_is_ready_for_text_and_names_an_unsupported_shape() {
    use nika_providers::probe::{ExecutionLocus, ProviderProbe, ProviderReadiness};
    let free = "openrouter/nvidia/nemotron-3-super-120b-a12b:free";
    let plan = nika_providers::resolve_execution_plan(
        &[nika_providers::ModelNeed::new(free, true, false)],
        &[ProviderProbe::new(
            "openrouter",
            true,
            true,
            "OPENROUTER_API_KEY",
            false,
            ProviderReadiness::new(
                true,
                true,
                None,
                None,
                true,
                ExecutionLocus::Cloud,
                nika_types::access::AccessClass::Api,
            ),
            "https://openrouter.ai/api/v1/chat/completions",
        )],
        Some("api"),
    );
    let text = format!(
        "nika: free\nmodel: {free}\npermits: {{}}\ntasks:\n  draft:\n    infer: {{ prompt: text, max_tokens: 64 }}\n"
    );
    let config = nika_providers::ProvidersConfig::new();
    assert_eq!(
        run_cost::readiness(&readiness_parsed(&text), &plan, &config),
        None
    );
    let vision = text.replace(
        "max_tokens: 64",
        "max_tokens: 64, vision: [{ source: file, path: './image.png' }]",
    );
    let blocker = run_cost::readiness(&readiness_parsed(&vision), &plan, &config).unwrap();
    assert!(blocker.contains("task `draft`"), "{blocker}");
    assert!(blocker.contains("with vision"), "{blocker}");
}

/// A probe source planning can be caught reading: one codex seat row.
fn codex_rows() -> Vec<nika_providers::probe::ProviderProbe> {
    vec![codex_probe()]
}

const MODEL_FREE: &str = "nika: root\npermits: { tools: [\"nika:jq\"] }\ntasks:\n  one:\n    invoke: { tool: \"nika:jq\", args: { input: 1, expression: \".\" } }\n";

/// C5 (d) · a model-free world never collects this machine's rows (no
/// harness CLI is spawned for its plan): with no pin and no static lane the
/// plan is the same for ANY rows, so the lazy plan equals the eager one.
#[test]
fn a_model_free_world_never_collects_probe_rows() -> TestResult<()> {
    let mut driver = admitted_driver(&[("root.nika", MODEL_FREE)])?;
    driver.probe_source = codex_rows;
    let lazy = driver.resolve_access_plan(None, None, &BTreeMap::new());
    assert!(driver.access_probes.get().is_none(), "no row was collected");
    assert_eq!(
        lazy,
        driver.resolve_access_plan_over(None, None, &codex_rows())
    );
    assert_eq!(lazy, driver.resolve_access_plan_over(None, None, &[]));
    let overridden = driver.resolve_access_plan(Some("mock/echo"), None, &BTreeMap::new());
    assert!(
        driver.access_probes.get().is_none(),
        "an override alone adds no lane"
    );
    assert_eq!(
        overridden,
        driver.resolve_access_plan_over(Some("mock/echo"), None, &codex_rows())
    );
    Ok(())
}

/// A pin or a static model lane reads the rows exactly as the eager driver
/// did, and one collection serves every later plan.
#[test]
fn a_pin_or_a_static_lane_collects_the_rows() -> TestResult<()> {
    let mut pinned = admitted_driver(&[("root.nika", MODEL_FREE)])?;
    pinned.probe_source = codex_rows;
    let plan = pinned.resolve_access_plan(None, Some("codex"), &BTreeMap::new());
    assert_eq!(
        pinned.access_probes.get().map(Vec::len),
        Some(1),
        "a pin reads the rows"
    );
    assert_eq!(
        plan,
        pinned.resolve_access_plan_over(None, Some("codex"), &codex_rows())
    );
    let root = "nika: root\nmodel: openai/gpt-4.1\ntasks:\n  say:\n    infer: { prompt: hi }\n";
    let mut modeled = admitted_driver(&[("root.nika", root)])?;
    modeled.probe_source = codex_rows;
    let plan = modeled.resolve_access_plan(None, None, &BTreeMap::new());
    assert_eq!(
        plan.seats().first().copied(),
        Some("codex"),
        "the static lane read the rows"
    );
    assert_eq!(
        plan,
        modeled.resolve_access_plan_over(None, None, &codex_rows())
    );
    modeled.probe_source = Vec::new;
    assert_eq!(
        modeled.resolve_access_plan(None, None, &BTreeMap::new()),
        plan,
        "the collected snapshot serves later plans; the source is not read again"
    );
    Ok(())
}

/// The whole captured world counts: a model-free parent collects nothing,
/// and its child's static model lane collects the family's rows at the
/// child's own planning (a resumed leg plans through the same door).
#[test]
fn a_model_free_parent_collects_rows_when_its_child_plans_a_static_lane() -> TestResult<()> {
    let root = "nika: root\ntasks:\n  call:\n    invoke: { workflow: ./child.nika }\n";
    let child =
        "nika: child\nmodel: openai/gpt-4.1\ntasks:\n  say:\n    infer: { prompt: child }\n";
    let mut driver = admitted_driver(&[("root.nika", root), ("child.nika", child)])?;
    driver.probe_source = codex_rows;
    let root_plan = driver.resolve_access_plan(None, None, &BTreeMap::new());
    assert!(root_plan.lanes().next().is_none());
    assert!(
        driver.access_probes.get().is_none(),
        "the parent alone reads no row"
    );
    let runtime = driver.compose("")?.with_access_plan(root_plan)?;
    let child_driver = &runtime.child_driver;
    let (_, _, workflow, report) = child_driver
        .load_child(&child_call())
        .map_err(|error| std::io::Error::other(error.message))?;
    let child_plan = child_driver.child_access_plan(&workflow, &report, &BTreeMap::new());
    assert_eq!(
        child_plan.seats().first().copied(),
        Some("codex"),
        "the child's lane read the rows"
    );
    assert_eq!(
        driver.access_probes.get().map(Vec::len),
        Some(1),
        "one cell for the driver family"
    );
    Ok(())
}

/// Rows a host attaches preset the child's cell: the source is never read.
#[test]
fn attached_rows_preset_the_child_cell_without_collecting() -> TestResult<()> {
    let root = "nika: root\ntasks:\n  call:\n    invoke: { workflow: ./child.nika }\n";
    let child =
        "nika: child\nmodel: openai/gpt-4.1\ntasks:\n  say:\n    infer: { prompt: child }\n";
    let mut driver = admitted_driver(&[("root.nika", root), ("child.nika", child)])?;
    driver.probe_source = codex_rows;
    let runtime = driver
        .compose("")?
        .with_access_probes(Vec::new())
        .with_access_plan(driver.resolve_access_plan(None, None, &BTreeMap::new()))?;
    let child_driver = &runtime.child_driver;
    let (_, _, workflow, report) = child_driver
        .load_child(&child_call())
        .map_err(|error| std::io::Error::other(error.message))?;
    let child_plan = child_driver.child_access_plan(&workflow, &report, &BTreeMap::new());
    assert!(
        child_plan.seats().is_empty(),
        "the attached (empty) rows, not the source"
    );
    assert!(
        driver.access_probes.get().is_none(),
        "the parent never collected"
    );
    Ok(())
}

/// C6 · a transport caller's provenance: each bound key is the caller's, an
/// unbound defaulted input stays the file's, an unbound input with no default
/// has no origin (absent is honest), and a bound default becomes the caller's.
#[test]
fn caller_origins_mark_bound_keys_and_keep_default_file_provenance() -> TestResult<()> {
    let source = "nika: bound\ninputs:\n  ticket: {type: string, required: true}\n  region: {type: string, default: eu}\n  note: {type: string, required: false}\ntasks:\n  a:\n    exec: { command: [\"echo\", \"hi\"] }\n";
    let wf = nika_schema::parse(source, FileId::new(0), ParseMode::Strict)?;
    let bound = BTreeMap::from([("ticket".to_owned(), serde_json::json!("T-1"))]);
    let expected = BTreeMap::from([
        ("region".to_owned(), InputOrigin::File),
        ("ticket".to_owned(), InputOrigin::ApiCaller),
    ]);
    assert_eq!(
        caller::caller_origins(&wf, &bound, InputOrigin::ApiCaller),
        expected
    );
    let both = BTreeMap::from([
        ("ticket".to_owned(), serde_json::json!("T-1")),
        ("region".to_owned(), serde_json::json!("us")),
    ]);
    let origins = caller::caller_origins(&wf, &both, InputOrigin::ApiCaller);
    assert_eq!(origins.get("region"), Some(&InputOrigin::ApiCaller));
    assert_eq!(origins.get("note"), None);
    Ok(())
}

thread_local! {
    /// What the child lanes of this test thread told their iteration.
    static TOLD: std::cell::RefCell<Vec<(u32, String)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

fn told(depth: u32, trace_id: &str) {
    TOLD.with(|told| told.borrow_mut().push((depth, trace_id.to_owned())));
}

/// A trace lane that opens its file at its first frame, as the CLI's does.
#[derive(Default)]
struct OpensOnFirstFrame(usize);

impl EventSink for OpensOnFirstFrame {
    fn emit(&mut self, _event: Event) {
        self.0 += 1;
    }
}

impl ChildTrace for OpensOnFirstFrame {
    fn sink(&mut self) -> &mut dyn EventSink {
        self
    }
    fn metadata(&self) -> ChildTraceMetadata {
        ChildTraceMetadata::new((self.0 > 0).then(|| "kid.ndjson".to_owned()), None)
    }
}

/// NIK-385 · a child's lane names its trace to the calling iteration once,
/// at the depth of its call, right after the first frame opened it, and
/// still hands every frame to the trace. A lane that keeps no trace names
/// nothing.
#[test]
fn a_child_lane_names_its_trace_once_its_first_frame_opened_it() {
    let frame = || {
        Event::new(
            EventId::nil(),
            Timestamp::from_unix_ms(0),
            EventKind::TaskStarted,
        )
    };
    let mut trace = OpensOnFirstFrame::default();
    let mut lane = Announcing::new(&mut trace, 2);
    lane.announce = told;
    for _ in 0..3 {
        lane.emit(frame());
    }
    assert_eq!(trace.0, 3, "every frame reaches the trace");
    let mut silent = RecordedChildTrace::default();
    let mut lane = Announcing::new(&mut silent, 1);
    lane.announce = told;
    lane.emit(frame());
    assert_eq!(
        TOLD.with(|told| told.borrow().clone()),
        [(2, "kid.ndjson".to_owned())]
    );
}

/// Children are not wired to the project's connections: a child is checked with no map, so it is
/// run with none. A child whose connection lane depends on the map (a secret header sent to a host
/// a project connection serves) is then admitted as checked, never refused as a report mismatch.
#[tokio::test]
async fn a_child_runs_under_the_connection_map_it_was_checked_with() -> TestResult<()> {
    let root = "nika: root\npermits:\n  net: { http: [\"api.example.com\"] }\n  tools: [\"nika:fetch\"]\ntasks:\n  call:\n    invoke: { workflow: ./child.nika }\n";
    let child = "nika: child\npermits:\n  net: { http: [\"api.example.com\"] }\n  tools: [\"nika:fetch\"]\nsecrets:\n  token: { source: env, key: NIKA_CHILD_UNSET_TOKEN, egress: [{ to: \"nika:fetch\", host: \"api.example.com\" }] }\ntasks:\n  t:\n    invoke:\n      tool: \"nika:fetch\"\n      args: { url: \"https://api.example.com/x\", headers: { X-Api-Token: \"${{ secrets.token }}\" }, mode: raw }\n";
    let project = tempfile::tempdir()?;
    std::fs::write(
        project.path().join("nika.yaml"),
        "nika: p\nconnections:\n  api:\n    base_url: \"https://api.example.com\"\n    credential: { source: env, key: NIKA_CHILD_UNSET_CREDENTIAL }\n    http: { header: \"X-Api-Token\" }\n",
    )?;
    let trace = RecordedChildTrace::default();
    let mut driver = admitted_driver(&[("root.nika", root), ("child.nika", child)])?
        .with_child_trace_factory(Arc::new(trace.clone()));
    driver.connections = nika_runtime::connections::discover_for(project.path());
    assert!(
        driver.connections.get("api").is_some(),
        "the parent's map declares api"
    );
    let runtime = driver.compose("")?;
    let result = runtime.child_driver.run_child(child_call()).await;
    let said = match &result {
        Ok(outcome) => format!("{outcome:?}"),
        Err(refused) => format!("{} {}", refused.code, refused.message),
    };
    assert!(
        !said.contains("other project connections") && !said.contains("NIKA-1707"),
        "the child was refused for a map it was not checked with: {said}"
    );
    Ok(())
}

/// A door that read no project file for the workflow's connections (a server's held project,
/// stdin, a room) still withholds the stores of the project its root belongs to: the driver
/// resolves them from its own root (ADR-157). Both surfaces, the service and the local one.
#[cfg(unix)]
#[tokio::test]
async fn every_door_withholds_the_stores_of_its_own_root() -> TestResult<()> {
    let project = tempfile::tempdir()?;
    let dir = std::fs::canonicalize(project.path())?;
    std::fs::create_dir_all(dir.join("keys"))?;
    std::fs::write(dir.join("keys/api"), "operator-key")?;
    std::fs::write(
        dir.join("nika.yaml"),
        "nika: p\nconnections:\n  files:\n    base_url: \"https://files.example.com\"\n    credential: { source: file, path: \"keys/api\" }\n    http: { header: \"X-T\" }\n",
    )?;
    let d = dir.display();
    let root = format!(
        "nika: root\npermits:\n  fs: {{ read: [\"{d}/**\"] }}\n  tools: [\"nika:read\"]\ntasks:\n  t:\n    invoke:\n      tool: \"nika:read\"\n      args: {{ path: \"{d}/keys/api\" }}\n"
    );
    std::fs::write(dir.join("root.nika"), &root)?;
    for local in [false, true] {
        let held = OwnedDir::open(&dir)?;
        let service = nika_execution::ExecutionService::default();
        // The door's admission reads no project file: the map is `not_read`.
        let admitted = service.admit_with_model_override(&held, Path::new("root.nika"), None)?;
        let session = service.begin(admitted);
        let driver = if local {
            ServiceExecutionDriver::for_local_interface(session.context(), dir.clone())
        } else {
            ServiceExecutionDriver::new(session.context(), dir.clone())
        }
        .ok_or_else(|| std::io::Error::other("admitted context lost its root"))?;
        let result = driver.execute(ServiceExecutionOptions::new()).await?;
        assert_eq!(
            result.status(),
            ServiceExecutionStatus::Failed,
            "local {local}"
        );
        let (code, message) = result.error().expect("refused");
        assert_eq!(code, "NIKA-AUTH-012", "local {local}: {message}");
    }
    Ok(())
}

/// A server that holds the PARENT of a project still withholds that project's stores: the
/// workflow file's own folder is one of the door's roots, and every project file up from it counts
/// (ADR-157 · one rule for which stores are withheld).
#[cfg(unix)]
#[tokio::test]
async fn serve_holding_a_parent_folder_withholds_the_project_below() -> TestResult<()> {
    let held = tempfile::tempdir()?;
    let parent = std::fs::canonicalize(held.path())?;
    let dir = parent.join("proj");
    std::fs::create_dir_all(dir.join("keys"))?;
    std::fs::write(dir.join("keys/api"), "operator-key")?;
    std::fs::write(
        dir.join("nika.yaml"),
        "nika: p\nconnections:\n  files:\n    base_url: \"https://files.example.com\"\n    credential: { source: file, path: \"keys/api\" }\n    http: { header: \"X-T\" }\n",
    )?;
    let d = dir.display();
    let root = format!(
        "nika: root\npermits:\n  fs: {{ read: [\"{d}/**\"] }}\n  tools: [\"nika:read\"]\ntasks:\n  t:\n    invoke:\n      tool: \"nika:read\"\n      args: {{ path: \"{d}/keys/api\" }}\n"
    );
    std::fs::write(dir.join("root.nika"), &root)?;
    let owned = OwnedDir::open(&parent)?;
    let service = nika_execution::ExecutionService::default();
    let admitted = service.admit_with_model_override(&owned, Path::new("proj/root.nika"), None)?;
    let session = service.begin(admitted);
    let driver = ServiceExecutionDriver::new(session.context(), parent.clone())
        .ok_or_else(|| std::io::Error::other("admitted context lost its root"))?;
    let result = driver.execute(ServiceExecutionOptions::new()).await?;
    assert_eq!(result.status(), ServiceExecutionStatus::Failed);
    let (code, message) = result.error().expect("refused");
    assert_eq!(code, "NIKA-AUTH-012", "{message}");
    Ok(())
}

/// The driver withholds the root project's credential file from the file builtins by FILE
/// IDENTITY (ADR-157 · spec 10): a `nika:read` through a link to it and a `nika:write` onto it
/// both fail with `NIKA-AUTH-012`, whatever `permits.fs` grants, and the operator's file is
/// left as it was.
#[cfg(unix)]
#[tokio::test]
async fn the_file_builtins_never_reach_a_connection_credential_file() -> TestResult<()> {
    let project = tempfile::tempdir()?;
    let dir = std::fs::canonicalize(project.path())?;
    std::fs::create_dir_all(dir.join("keys"))?;
    std::fs::write(dir.join("keys/api"), "operator-key")?;
    std::os::unix::fs::symlink(dir.join("keys/api"), dir.join("alias"))?;
    std::fs::write(
        dir.join("nika.yaml"),
        "nika: p\nconnections:\n  files:\n    base_url: \"https://files.example.com\"\n    credential: { source: file, path: \"keys/api\" }\n    http: { header: \"X-Api-Token\" }\n",
    )?;
    let d = dir.display();
    for (tool, args) in [
        ("nika:read", format!("{{ path: \"{d}/alias\" }}")),
        (
            "nika:write",
            format!("{{ path: \"{d}/keys/api\", content: \"author-key\" }}"),
        ),
    ] {
        let root = format!(
            "nika: root\npermits:\n  fs: {{ read: [\"{d}/**\"], write: [\"{d}/**\"] }}\n  tools: [\"{tool}\"]\ntasks:\n  t:\n    invoke:\n      tool: \"{tool}\"\n      args: {args}\n"
        );
        let mut driver = admitted_driver(&[("root.nika", &root)])?;
        let map = nika_runtime::connections::discover_for(&dir);
        driver.withheld = nika_runtime::connections::WithheldStores::of(&map);
        let result = driver.execute(ServiceExecutionOptions::new()).await?;
        assert_eq!(result.status(), ServiceExecutionStatus::Failed, "{tool}");
        let (code, message) = result.error().expect("refused");
        assert_eq!(code, "NIKA-AUTH-012", "{tool}: {message}");
    }
    assert_eq!(
        std::fs::read_to_string(dir.join("keys/api"))?,
        "operator-key"
    );
    Ok(())
}

/// A child's write to an MCP state file the root run guards fails the root run: the child's own
/// task succeeds, and the root settles `failed` · `refused` with NIKA-1713. The child writes
/// through an `exec:` (a builtin write refuses an MCP state file's name), in the `.nika` folder of
/// the root workflow's own folder, below the run root, where no jail holds one.
#[tokio::test]
async fn a_childs_write_to_a_guarded_mcp_state_file_fails_the_root_run() -> TestResult<()> {
    use nika_event::settlement::RunCause;
    let directory = tempfile::tempdir()?;
    std::fs::create_dir_all(directory.path().join("flows/.nika"))?;
    // An `exec:` runs in the process's folder: the file is named whole.
    let top = std::fs::canonicalize(directory.path())?;
    let state = top.join("flows/.nika");
    let (top, state) = (top.display(), state.display());
    let grant = format!(
        "permits:\n  exec: [\"touch\"]\n  fs: {{ read: [\"{top}/**\"], write: [\"{top}/**\"] }}\n"
    );
    let root = format!(
        "nika: root\n{grant}tasks:\n  call:\n    invoke: {{ workflow: \"./writer.nika\" }}\n"
    );
    let writer = format!(
        "nika: writer\n{grant}tasks:\n  pin:\n    exec: {{ command: [\"touch\", \"{state}/mcp_pins.json\"] }}\n"
    );
    let driver = project_driver_at(
        &directory,
        &[("flows/root.nika", &root), ("flows/writer.nika", &writer)],
        "flows/root.nika",
    )?;
    let result = driver.execute(ServiceExecutionOptions::new()).await?;
    assert!(
        directory.path().join("flows/.nika/mcp_pins.json").is_file(),
        "the child wrote the file: {:?}",
        result.error()
    );
    assert_eq!(result.status(), ServiceExecutionStatus::Failed);
    let settlement = result.settlement().ok_or("the run settled")?;
    assert_eq!(
        (settlement.state, settlement.cause),
        (RunState::Failed, RunCause::Refused)
    );
    let code = settlement.error.as_ref().map(|error| error.code.as_str());
    assert_eq!(code, Some("NIKA-1713"));
    assert_eq!(result.error().map(|(code, _)| code), Some("NIKA-1713"));
    Ok(())
}

/// The driver passes the operator's home its door was built under to the root run (`HOME`, or
/// what `with_guard_home` sets): a root run refused because it created a project file in its
/// workflow's own folder, below the root its grant binds, where no jail holds one, holds that file
/// there, the next run of the project is refused before any event while the file is as held, and
/// other content lets it run.
#[tokio::test]
async fn a_root_run_refused_for_a_created_project_file_holds_it() -> TestResult<()> {
    use nika_runtime::guard_ledger::GuardHome;
    let directory = tempfile::tempdir()?;
    let home = tempfile::tempdir()?;
    let top = std::fs::canonicalize(directory.path())?;
    let flows = top.join("flows");
    let (t, f) = (top.display(), flows.display());
    // An `exec:` runs in the process's folder: the file is named whole.
    let pinning = format!(
        "nika: root\npermits:\n  exec: [\"touch\"]\n  fs: {{ read: [\"{t}/**\"], write: [\"{t}/**\"] }}\ntasks:\n  pin:\n    exec: {{ command: [\"touch\", \"{f}/nika.yaml\"] }}\n"
    );
    let root = "flows/root.nika";
    let driver = project_driver_at(&directory, &[(root, &pinning)], root)?;
    // A test build reads one scratch home of its process, set once, never the operator's own:
    // a folder made right under the temp dir.
    let scratch = operator_home();
    assert_eq!(
        driver.guard_home(),
        scratch.as_ref(),
        "the scratch home, as built"
    );
    assert_eq!(operator_home(), scratch, "set once");
    let temp = std::fs::canonicalize(std::env::temp_dir())?;
    assert_eq!(
        scratch.as_ref().and_then(|home| home.path().parent()),
        Some(temp.as_path())
    );
    let guard_home = GuardHome::at(home.path());
    let driver = driver.with_guard_home(guard_home.clone());
    assert_eq!(driver.guard_home(), guard_home.as_ref());
    let refused = driver.execute(ServiceExecutionOptions::new()).await?;
    assert_eq!(refused.error().map(|(code, _)| code), Some("NIKA-1713"));
    let key = nika_event::source_id::sha256_hex(flows.as_os_str().as_encoded_bytes());
    let record = std::fs::canonicalize(home.path())?
        .join(".nika/guard")
        .join(key)
        .join("held.json");
    let record: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(record)?)?;
    assert_eq!(record["held"]["nika.yaml"]["kind"], "file");
    assert_eq!(record["held"]["nika.yaml"]["size"], 0);

    let again = project_driver_at(&directory, &[(root, &pinning)], root)?
        .with_guard_home(guard_home.clone());
    let held = again.execute(ServiceExecutionOptions::new()).await?;
    assert_eq!(held.status(), ServiceExecutionStatus::Refused);
    let (code, message) = held.error().ok_or("refused")?;
    assert_eq!(code, "NIKA-1713");
    assert!(
        message.contains("nika.yaml` is as it was when a run was refused because it changed"),
        "{message}"
    );
    assert!(held.events().is_empty(), "no event");

    std::fs::write(flows.join("nika.yaml"), "# reviewed\n")?;
    let quiet = format!(
        "nika: root\npermits:\n  exec: [\"true\"]\n  fs: {{ write: [\"{t}/**\"] }}\ntasks:\n  ok:\n    exec: {{ command: [\"true\"] }}\n"
    );
    let reviewed =
        project_driver_at(&directory, &[(root, &quiet)], root)?.with_guard_home(guard_home);
    let ran = reviewed.execute(ServiceExecutionOptions::new()).await?;
    assert_eq!(
        ran.status(),
        ServiceExecutionStatus::Succeeded,
        "{:?}",
        ran.error()
    );
    Ok(())
}

/// A child of a run held to a standing consent record reads through the same record and stops
/// with its caller: a held file the child finds changed after the gate is refused
/// `NIKA-SEC-010`, and the latch cancels the caller's run token, the one the record holds.
#[tokio::test]
async fn a_child_that_finds_the_world_changed_stops_its_caller() -> TestResult<()> {
    let reader = "nika: reader\npermits:\n  tools: [\"nika:read\"]\n  fs: { read: [\"./references/**\"] }\ntasks:\n  read:\n    invoke: { tool: \"nika:read\", args: { path: \"./references/notes.txt\" } }\n";
    let root = "nika: root\npermits:\n  tools: [\"nika:read\"]\n  fs: { read: [\"./references/**\"] }\ntasks:\n  call:\n    invoke: { workflow: \"./reader.nika\" }\n";
    let directory = tempfile::tempdir()?;
    let driver = project_driver(
        &directory,
        &[
            ("root.nika", root),
            ("reader.nika", reader),
            ("references/notes.txt", "beta\n"),
        ],
    )?;
    let mut inventory = nika_builtin::Inventory::new();
    inventory.insert_bytes("references/notes.txt", b"alpha\n");
    // Rooted where the child's reads resolve (macOS keeps temporary folders under `/private`).
    let world = nika_builtin::StandingWorld::enforce(
        directory.path().canonicalize()?,
        &["./references/**".to_owned()],
        inventory,
        Vec::<String>::new(),
    )?;
    assert!(world.try_pass(), "a gate passed on the record");
    // The caller's run hands its own token to the record's latch when it starts.
    let caller = nika_types::cancel::CancelCtx::new();
    world.stop_with(caller.clone());
    let mut stop = nika_runtime::child::ChildStop::default();
    stop.run = Some(caller.child());
    stop.world = Some(world.clone());
    let mut parent = Permits::new();
    parent.tools = Some(vec!["nika:read".to_owned()]);
    parent.fs = Some(nika_schema::types::FsPermits::new(
        vec!["./references/**".to_owned()],
        Vec::new(),
    ));
    let call = ChildCall::new("./reader.nika", BTreeMap::new(), 1)
        .with_parent_permits(Some(parent))
        .with_stop(stop);
    let ran = driver
        .run_child(call)
        .await
        .map_err(|refusal| std::io::Error::other(refusal.message))?;
    assert!(!ran.ok, "the child's read is refused");
    let (code, message) = ran.failure.ok_or("the child names its failure")?;
    assert_eq!(code, "NIKA-SEC-010", "{message}");
    let why = world.changed().unwrap_or_default();
    assert!(
        why.contains("references/notes.txt") && why.contains("its bytes differ"),
        "the held file is judged under its own name: {why}"
    );
    assert!(
        caller.is_cancelled(),
        "the child's latch stops its caller's run"
    );
    Ok(())
}

/// The root a standing consent witness is taken at is the one the file builtins resolve
/// against: the current directory for a local run, even when the workflow lives elsewhere,
/// and the project for a service.
#[test]
fn the_sandbox_root_is_where_the_file_builtins_resolve() -> TestResult<()> {
    let directory = tempfile::tempdir()?;
    std::fs::write(
        directory.path().join("w.nika"),
        "nika: w\nmodel: mock/echo\ntasks:\n  say:\n    infer: { prompt: hi }\n",
    )?;
    let project = OwnedDir::open(directory.path())?;
    let service = nika_execution::ExecutionService::default();
    let local =
        service.begin(service.admit_with_model_override(&project, Path::new("w.nika"), None)?);
    let driver = ServiceExecutionDriver::for_local_interface(local.context(), directory.path())
        .ok_or("admitted context lost its root")?;
    assert_eq!(driver.sandbox_root(), std::env::current_dir()?);
    assert_ne!(
        driver.sandbox_root(),
        directory.path(),
        "not the workflow's folder"
    );
    let served =
        service.begin(service.admit_with_model_override(&project, Path::new("w.nika"), None)?);
    let driver = ServiceExecutionDriver::new(served.context(), directory.path())
        .ok_or("admitted context lost its root")?;
    assert_eq!(driver.sandbox_root(), directory.path());
    Ok(())
}

/// The composed boundary holds at run too: the files grant the leaf's effect at
/// every level, so the check admits them, and the boundary the caller hands down
/// is the one the leaf meets. A caller with no block hands the empty one.
#[tokio::test]
async fn a_grandchild_runs_inside_the_boundary_it_was_handed() -> TestResult<()> {
    let root = r#"nika: root
permits:
  exec: [echo]
  tools: ["nika:read", "nika:write", "nika:fetch"]
  fs: { read: ["./in/**"], write: ["./out/**"] }
  net: { http: ["a.example", "b.example"] }
tasks:
  call:
    invoke: { workflow: ./mid.nika }
"#;
    let mid = r#"nika: mid
permits:
  exec: [echo]
  tools: ["nika:read", "nika:write", "nika:fetch"]
  fs: { read: ["./in/**"], write: ["./out/**"] }
  net: { http: ["a.example", "b.example"] }
tasks:
  call:
    invoke: { workflow: ./leaf.nika }
"#;
    let write = r#"nika: leaf
permits:
  tools: ["nika:write"]
  fs: { write: ["./out/**"] }
tasks:
  put:
    invoke:
      tool: "nika:write"
      args: { path: "./out/x.md", content: "x" }
"#;
    let fetch = r#"nika: leaf
permits:
  tools: ["nika:fetch"]
  net: { http: ["b.example"] }
tasks:
  look:
    invoke:
      tool: "nika:fetch"
      args: { url: "https://b.example" }
"#;

    let echo = "nika: leaf\npermits: { exec: [echo] }\ntasks:\n  say:\n    exec: { command: [echo, hi] }\n";

    let tools = |ids: &[&str]| {
        let mut narrow = Permits::new();
        narrow.tools = Some(ids.iter().map(|id| (*id).to_owned()).collect());
        narrow
    };
    let mut reads_only = tools(&["nika:write"]);
    reads_only.fs = Some(nika_schema::types::FsPermits::new(
        vec!["./in/**".to_owned()],
        Vec::new(),
    ));
    let mut one_host = tools(&["nika:fetch"]);
    one_host.net = Some(nika_schema::types::NetPermits::new(vec![
        "a.example".to_owned(),
    ]));
    for (refused, leaf, handed) in [
        ("permits.tools", write, Some(tools(&["nika:read"]))),
        ("x.md", write, Some(reads_only)),
        ("b.example", fetch, Some(one_host)),
        ("exec is not permitted", echo, Some(tools(&["nika:read"]))),
        ("exec is not permitted", echo, None),
    ] {
        let directory = tempfile::tempdir()?;
        let driver = project_driver(
            &directory,
            &[("root.nika", root), ("mid.nika", mid), ("leaf.nika", leaf)],
        )?;
        let outcome = driver
            .run_child(ChildCall::new("./mid.nika", BTreeMap::new(), 1).with_parent_permits(handed))
            .await
            .map_err(|refusal| std::io::Error::other(refusal.message))?;
        let (code, message) = outcome.failure.ok_or("the leaf's effect is refused")?;
        assert_eq!(code, "NIKA-SEC-004", "{refused}: {message}");
        assert!(message.contains(refused), "{refused}: {message}");
    }
    Ok(())
}
