// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]

//! Workflow `secrets:` resolution at run time (MINOR-B · spec 01 §secrets).
//!
//! The composer injects a [`WorkflowSecretResolver`] (env/file · the
//! sanctioned store boundary). This battery proves the end-to-end runtime
//! contract over mock seams ·
//!
//! - a resolved `secrets.X` reaches a SANCTIONED sink (the IFC cleared it),
//! - the value is NEVER written to the event stream (the masking contract),
//! - an UNRESOLVED secret (store miss) fails the task cleanly with
//!   NIKA-1702 — never a panic, never a silent "null".

use std::collections::BTreeMap;
use std::sync::Arc;

use nika_check::check;
use nika_kernel_mock::{
    MockClock, MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor,
};
use nika_providers::{ProviderRegistry, ProvidersConfig};
use nika_runtime::{
    DeterministicStamper, RunOutcome, Runtime, RuntimeConfig, SecretResolveError, TaskStatus,
    VecSink, WorkflowSecretResolver,
};
use nika_schema::types::SecretRef;
use nika_schema::{FileId, ParseMode, parse};
use nika_types::resource::Value as FieldValue;
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_infer::InferVerb;
use nika_verb_invoke::InvokeVerb;

/// A scripted secret resolver (the composer's role · maps `name → value`
/// without touching env/files). A miss returns the typed error the runtime
/// treats as « leave this secret unbound » (fail-closed).
struct MapSecrets(BTreeMap<String, String>);

impl WorkflowSecretResolver for MapSecrets {
    fn resolve(&self, name: &str, _reference: &SecretRef) -> Result<String, SecretResolveError> {
        self.0.get(name).cloned().ok_or_else(|| SecretResolveError {
            name: name.to_owned(),
            reason: "absent".to_owned(),
        })
    }
}

/// Run `yaml` over the mock seams with `resolver` injected — asserts the
/// fixture is statically clean (the sanction is the egress, not a hole).
async fn run_with_secrets(
    yaml: &str,
    shell: MockShell,
    resolver: Arc<dyn WorkflowSecretResolver>,
) -> (RunOutcome, Vec<nika_event::Event>) {
    run_with_tools(yaml, shell, MockToolExecutor::new(), resolver).await
}

/// [`run_with_secrets`], over `tools`.
async fn run_with_tools(
    yaml: &str,
    shell: MockShell,
    tools: MockToolExecutor,
    resolver: Arc<dyn WorkflowSecretResolver>,
) -> (RunOutcome, Vec<nika_event::Event>) {
    let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
    let report = check(&wf);
    assert!(
        report.is_clean(),
        "fixture passes the static ladder: {report:?}"
    );
    let registry = Arc::new(ProviderRegistry::without_http(ProvidersConfig::default()));
    let invoke = Arc::new(InvokeVerb::new(Arc::new(tools)));
    let runtime = Runtime::new(
        ExecVerb::new(Arc::new(shell)),
        Arc::clone(&invoke),
        InferVerb::new(registry, "mock/echo"),
        AgentVerb::new(
            Arc::new(MockProvider::new("mock")),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            "mock/echo",
        ),
        MockClock::new(),
        RuntimeConfig::default(),
    )
    .with_secret_resolver(resolver);
    let mut stamper = DeterministicStamper::new();
    let mut sink = VecSink::new();
    let outcome = runtime
        .run(&wf, &report, &mut stamper, &mut sink)
        .await
        .expect("the run completes (a broken secret fails the TASK, not the run)");
    (outcome, sink.into_events())
}

/// `secrets.X` resolves at run time when the composer injected a resolver —
/// the value reaches a SANCTIONED sink but is NEVER written to the event
/// stream (the masking contract · spec 04 §secrets).
#[tokio::test]
async fn workflow_secret_resolves_into_a_sanctioned_sink_only() {
    // The secret is sanctioned to `exec` (egress · so check passes) and used
    // in the exec command. The resolver provides its value at run start.
    let yaml = r#"
nika: secret-run
permits: { exec: true }
secrets:
  token:
    source: env
    key: MY_TOKEN
    egress:
      - to: "exec"
tasks:
  use_it:
    exec: { command: ["deploy", "--auth", "${{ secrets.token }}"] }
"#;
    let shell = MockShell::new().enqueue_ok("deployed\n");
    let resolver = Arc::new(MapSecrets(BTreeMap::from([(
        "token".to_owned(),
        "sk-SECRET-VALUE".to_owned(),
    )])));
    let (outcome, events) = run_with_secrets(yaml, shell.clone(), resolver).await;

    // 1 · the resolved value REACHED the exec command (the sanctioned sink).
    assert!(outcome.ok);
    assert_eq!(outcome.records["use_it"].status, TaskStatus::Success);
    let commands = shell.executed_commands();
    assert_eq!(commands.len(), 1, "the exec ran once");
    // argv form (0.103): the secret rides its own argument, never the
    // program — assert over the whole argv line.
    let argv_line = std::iter::once(commands[0].program.as_str())
        .chain(commands[0].args.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        argv_line.contains("sk-SECRET-VALUE"),
        "the resolved secret reached the sanctioned exec sink: {argv_line}"
    );

    // 2 · the secret value NEVER appears in the event stream (every field of
    //     every emitted event) — the masking contract.
    for event in &events {
        for f in &event.fields {
            if let FieldValue::String(s) = &f.value {
                assert!(
                    !s.contains("sk-SECRET-VALUE"),
                    "secret leaked into event {:?} field `{}`: {s}",
                    event.kind,
                    f.key
                );
            }
        }
    }
}

/// An absent env-var secret stays UNRESOLVED → the referencing task fails
/// cleanly with NIKA-1702 (a typed error · never a panic · never a silent
/// "null" substituted into the command).
#[tokio::test]
async fn absent_workflow_secret_is_a_clean_typed_error() {
    let yaml = r#"
nika: secret-missing
permits: { exec: true }
secrets:
  token:
    source: env
    key: ABSENT
    egress:
      - to: "exec"
tasks:
  use_it:
    exec: { command: ["deploy", "--auth", "${{ secrets.token }}"] }
"#;
    // The resolver returns nothing (the env var is absent) → the secret is
    // unbound → the reference is the loud unresolved class. Its WIRE code is
    // the spec-plane NIKA-VAR-001, never the engine-internal NIKA-1702
    // (spec 05 §142 · internal codes never reach tasks.X.error).
    let resolver = Arc::new(MapSecrets(BTreeMap::new()));
    let (outcome, _events) = run_with_secrets(yaml, MockShell::new(), resolver).await;
    assert!(!outcome.ok);
    let err = outcome.records["use_it"]
        .error
        .as_ref()
        .expect("the task failed cleanly");
    assert_eq!(
        err.code, "NIKA-VAR-001",
        "an unresolved secret is the loud unresolved class (NIKA-VAR-001), not a silent null"
    );
    assert!(
        !err.code.contains("1702"),
        "no engine-internal code leaks: {}",
        err.code
    );
}

/// The resolved value the two tests below plant in a rendered field.
const PLANTED: &str = "sk-live-9f2c7e4a1b6d";

/// Every string field of every event, in order: the value must ride none.
fn assert_no_event_carries(events: &[nika_event::Event], value: &str) {
    for event in events {
        for f in &event.fields {
            if let FieldValue::String(s) = &f.value {
                assert!(
                    !s.contains(value),
                    "the value rides event {:?} field `{}`: {s}",
                    event.kind,
                    f.key
                );
            }
        }
    }
}

/// A spawn that fails over an argv rendered from a secret its `egress:` rule
/// sends to `exec`: the failure text the shell returns names the argument, and
/// the task's error record (what a later task reads as `tasks.use_it.error`,
/// and what the embedder receives) carries the marker, never the value. The
/// shell still received the rendered argument: what the run sends is unchanged.
#[tokio::test]
async fn a_failed_spawn_never_names_a_resolved_secret_in_its_record() {
    let yaml = r#"
nika: secret-argv
permits: { exec: true }
secrets:
  token:
    source: env
    key: MY_TOKEN
    egress:
      - to: "exec"
tasks:
  use_it:
    exec: { command: ["deploy", "${{ secrets.token }}"] }
"#;
    let shell = MockShell::new().enqueue_err(nika_kernel::process::ShellError::Other {
        reason: format!("deploy refused the key `{PLANTED}`"),
    });
    let resolver = Arc::new(MapSecrets(BTreeMap::from([(
        "token".to_owned(),
        PLANTED.to_owned(),
    )])));
    let (outcome, events) = run_with_secrets(yaml, shell.clone(), resolver).await;

    assert!(!outcome.ok);
    let commands = shell.executed_commands();
    assert_eq!(commands.len(), 1, "the spawn was attempted once");
    assert_eq!(
        (commands[0].program.as_str(), commands[0].args.as_slice()),
        ("deploy", [PLANTED.to_owned()].as_slice()),
        "the shell received the rendered argument"
    );
    let err = outcome.records["use_it"]
        .error
        .as_ref()
        .expect("the spawn failure is on record");
    assert_eq!(err.code, "NIKA-EXEC-002");
    assert_eq!(
        err.message,
        "shell execution failed: shell error: deploy refused the key `***`"
    );
    assert_no_event_carries(&events, PLANTED);
}

/// A `model:` rendered from a secret: `nika check` now refuses the file, and
/// the run refuses a dirty report, so the run below holds the report a check
/// older than that refusal gave for the same bytes (0.125.1 passed it clean).
/// The run refuses the task for its route before it renders the model, so
/// before the cap's own refusal of an unpriced seat (`NIKA-1704`), which used
/// to name the rendered seat: the record names the task and the field.
#[tokio::test]
async fn a_refused_route_never_names_a_resolved_secret_in_its_record() {
    let yaml = r#"
nika: secret-route
permits: {}
secrets:
  token: { source: env, key: MY_TOKEN }
tasks:
  ask:
    infer: { prompt: hello, model: "${{ secrets.token }}", max_tokens: 64 }
"#;
    let seat = format!("gemini/{PLANTED}");
    let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
    let mut report = check(&wf);
    assert_eq!(
        report
            .secret_leaks
            .iter()
            .map(|l| (l.task.as_str(), l.sink))
            .collect::<Vec<_>>(),
        [("ask", "infer.model")],
        "check refuses the file: {report:?}"
    );
    // The report an older check gave: the route was not judged.
    report.secret_leaks.clear();
    assert!(report.is_clean(), "{report:?}");
    let registry = Arc::new(ProviderRegistry::without_http(ProvidersConfig::default()));
    let invoke = Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new())));
    let runtime = Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        InferVerb::new(registry, "mock/echo"),
        AgentVerb::new(
            Arc::new(MockProvider::new("mock")),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            "mock/echo",
        ),
        MockClock::new(),
        RuntimeConfig::default(),
    )
    .with_secret_resolver(Arc::new(MapSecrets(BTreeMap::from([(
        "token".to_owned(),
        seat.clone(),
    )]))))
    .with_max_cost_usd(Some(1.0));
    let mut stamper = DeterministicStamper::new();
    let mut sink = VecSink::new();
    let outcome = runtime
        .run(&wf, &report, &mut stamper, &mut sink)
        .await
        .expect("the launch cannot judge a seat only the run renders");
    let events = sink.into_events();

    assert!(!outcome.ok);
    let err = outcome.records["ask"]
        .error
        .as_ref()
        .expect("the refusal is on record");
    assert_eq!(err.code, "NIKA-SEC-006");
    assert_eq!(
        err.message,
        "refused before the task ran: a secret reaches the `model:` of task `ask` \
         (secrets.token → model @ ask), and the run renders no secret there · name the model \
         there, or read it from `inputs:` or `const:`"
    );
    assert_no_event_carries(&events, PLANTED);
}

/// With NO resolver injected (the default `NoSecrets`), a `secrets.X`
/// reference is unbound — fail-closed exactly as before MINOR-B.
#[tokio::test]
async fn no_resolver_keeps_secrets_unbound_fail_closed() {
    let yaml = r#"
nika: secret-none
permits: { exec: true }
secrets:
  token:
    source: env
    key: MY_TOKEN
    egress:
      - to: "exec"
tasks:
  use_it:
    exec: { command: ["deploy", "--auth", "${{ secrets.token }}"] }
"#;
    let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("parses");
    let report = check(&wf);
    let registry = Arc::new(ProviderRegistry::without_http(ProvidersConfig::default()));
    let invoke = Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new())));
    // Runtime::new defaults to NoSecrets — no with_secret_resolver call.
    let runtime = Runtime::new(
        ExecVerb::new(Arc::new(MockShell::new())),
        Arc::clone(&invoke),
        InferVerb::new(registry, "mock/echo"),
        AgentVerb::new(
            Arc::new(MockProvider::new("mock")),
            invoke,
            Arc::new(MockToolDefinitionProvider::new()),
            "mock/echo",
        ),
        MockClock::new(),
        RuntimeConfig::default(),
    );
    let mut stamper = DeterministicStamper::new();
    let mut sink = VecSink::new();
    let outcome = runtime
        .run(&wf, &report, &mut stamper, &mut sink)
        .await
        .expect("run completes");
    assert!(
        !outcome.ok,
        "no resolver → the secret is unbound → the task fails"
    );
    assert_eq!(
        outcome.records["use_it"]
            .error
            .as_ref()
            .expect("typed error")
            .code,
        "NIKA-VAR-001",
        "an unbound secret is the unresolved-reference class · wire code \
         NIKA-VAR-001, never the engine-internal NIKA-1702 (spec 05 §142)"
    );
}

/// The value of the secret in the outcomes below, in characters no other text of them has.
const HELD: &str = "Zq7%Xw9@Jk3\"Vb5\\Yh8";

/// The outcome of `tasks` over `shell`, in a run that holds the secret `value`.
async fn outcome_of(
    tasks: &str,
    shell: MockShell,
    value: &str,
) -> (RunOutcome, Vec<nika_event::Event>) {
    let yaml = format!(
        "nika: words\npermits: {{ exec: true }}\nsecrets:\n  token: {{ source: env, key: MY_TOKEN \
         }}\ntasks:\n{tasks}"
    );
    let resolver = MapSecrets(BTreeMap::from([("token".to_owned(), value.to_owned())]));
    run_with_secrets(&yaml, shell, Arc::new(resolver)).await
}

/// The tasks of a file whose task `show` prints a text the program `extract` cannot read.
fn shown(extract: &str) -> String {
    format!("  show:\n    exec: {{ command: [\"show\"] }}\n    extract: {{ n: \"{extract}\" }}\n")
}

/// The words the failed task `show` leaves: one text on the settlement, the record and the
/// terminal frame.
fn same_words(outcome: &RunOutcome, events: &[nika_event::Event]) -> String {
    assert!(!outcome.ok);
    let settled = outcome.settlement.error.as_ref();
    let settled = settled.expect("the settlement names the failure");
    let record = outcome.records["show"].error.as_ref().expect("on record");
    assert_eq!(settled.task.as_deref(), Some("show"));
    assert_eq!(settled.message, record.message, "the settlement's words");
    let closed = events.last().expect("a terminal frame");
    assert_eq!(
        closed.str_field("error_message"),
        Some(settled.message.as_str()),
        "the frame's words"
    );
    settled.message.clone()
}

/// [`same_words`], with no three characters of `value` in a row, as written or in a JSON text.
fn words_of(outcome: &RunOutcome, events: &[nika_event::Event], value: &str) -> String {
    let words = same_words(outcome, events);
    let told = serde_json::to_string(&words).expect("JSON");
    let near: Vec<char> = value.chars().collect();
    for part in near.windows(3).map(|part| part.iter().collect::<String>()) {
        assert!(!words.contains(&part), "{part}: {told}");
        assert!(!told.contains(&part), "{part}: {told}");
    }
    assert!(words.contains("***"), "{told}");
    words
}

/// The outcome of a task that prints `printed`, which its `extract:` cannot read.
async fn outcome_printing(extract: &str, printed: &str) -> (RunOutcome, Vec<nika_event::Event>) {
    let shell = MockShell::new().enqueue_ok(printed);
    outcome_of(&shown(extract), shell, HELD).await
}

/// The outcome of a task that prints [`HELD`] between `before` and `after` other characters, too
/// many of them for the failure's message to keep whole.
async fn outcome_within(before: usize, after: usize) -> (RunOutcome, Vec<nika_event::Event>) {
    let printed = [&"~".repeat(before), HELD, &"~".repeat(after)].concat();
    let (outcome, events) = outcome_printing(".total", &printed).await;
    let record = outcome.records["show"].error.as_ref().expect("on record");
    assert!(
        record.message.contains(" characters in full)"),
        "{record:?}"
    );
    (outcome, events)
}

/// The failure of an `extract:` is one text everywhere.
#[tokio::test]
async fn an_extract_that_fails_leaves_the_journals_words_on_the_outcome() {
    let (outcome, events) = outcome_printing(".total", HELD).await;
    assert_eq!(
        words_of(&outcome, &events, HELD),
        "output binding `n` \u{b7} jq runtime error: cannot index \"***\" with \"total\""
    );
}

/// `tonumber` quotes the text in a JSON text of its own.
#[tokio::test]
async fn a_number_that_does_not_parse_leaves_the_journals_words_on_the_outcome() {
    let (outcome, events) = outcome_printing("tonumber", HELD).await;
    let words = words_of(&outcome, &events, HELD);
    assert!(
        words.contains("cannot parse \\\"***\\\" as JSON"),
        "{words}"
    );
}

/// A long message keeps its first 200 characters: `cannot index "` and 186 of the text.
#[tokio::test]
async fn the_beginning_kept_of_a_long_failure_is_in_the_journals_words() {
    for before in 186 - HELD.len()..=186 - 3 {
        let (outcome, events) = outcome_within(before, 300).await;
        let words = words_of(&outcome, &events, HELD);
        assert!(words.contains("~***\u{2026}~"), "{before}: {words}");
    }
}

/// And its last 40: 26 of the text and `" with "total"`.
#[tokio::test]
async fn the_end_kept_of_a_long_failure_is_in_the_journals_words() {
    for after in 26 - HELD.len()..=26 - 3 {
        let (outcome, events) = outcome_within(300, after).await;
        let words = words_of(&outcome, &events, HELD);
        assert!(words.contains("~\u{2026}***~"), "{after}: {words}");
    }
}

/// A failure's words, and what they are for a text of 1100 characters, [`HELD`] and `after`
/// others, whose last 1024 bytes a failed task keeps after `before`: three characters of the value
/// are masked there, and two stay.
fn of_the_end(before: &str, after: usize) -> String {
    let there = HELD.len().min(1024_usize.saturating_sub(after));
    let value = if there < 3 {
        &HELD[HELD.len() - there..]
    } else {
        "***"
    };
    let others = "~".repeat(1024_usize.saturating_sub(after + there));
    format!(
        "{before}\u{2026}{others}{value}{}",
        "~".repeat(after.min(1024))
    )
}

/// [`HELD`] between 1100 characters and `after` others.
fn long_text(after: usize) -> String {
    [&"~".repeat(1100), HELD, &"~".repeat(after)].concat()
}

/// A command that fails keeps the end of what it wrote, wherever the value stands in it.
#[tokio::test]
async fn the_end_kept_of_a_failed_command_is_in_the_journals_words() {
    for after in 1022 - HELD.len()..=1026 {
        let shell = MockShell::new().enqueue_fail(3, long_text(after));
        let tasks = "  show:\n    exec: { command: [\"show\"] }\n";
        let (outcome, events) = outcome_of(tasks, shell, HELD).await;
        let words = of_the_end("command exited with status 3: ", after);
        assert_eq!(same_words(&outcome, &events), words, "{after}");
        assert_no_event_carries(&events, &HELD[HELD.len() - 3..]);
    }
}

/// So does a tool that reports an error.
#[tokio::test]
async fn the_end_kept_of_a_failed_tool_is_in_the_journals_words() {
    let yaml = "nika: words\npermits: { tools: [\"nika:log\"] }\nsecrets:\n  token: { source: env, \
                key: MY_TOKEN }\ntasks:\n  show:\n    invoke: { tool: \"nika:log\", args: { \
                message: hello } }\n";
    for after in 1022 - HELD.len()..=1026 {
        let failed = nika_kernel::tool_executor::ToolResult::error("log", long_text(after));
        let tools = MockToolExecutor::new().enqueue_ok(failed);
        let resolver = MapSecrets(BTreeMap::from([("token".to_owned(), HELD.to_owned())]));
        let (outcome, events) =
            run_with_tools(yaml, MockShell::new(), tools, Arc::new(resolver)).await;
        let words = of_the_end("tool `nika:log` reported an error: ", after);
        assert_eq!(same_words(&outcome, &events), words, "{after}");
        assert_no_event_carries(&events, &HELD[HELD.len() - 3..]);
    }
}

/// A task that runs a command for the one item `item`.
fn over(item: &serde_json::Value) -> String {
    format!("  show:\n    for_each: {{ items: [{item}] }}\n    exec: {{ command: [\"show\"] }}\n")
}

/// The words of a failed iteration over the one item `item`, in a run that holds `value`.
async fn item_words(item: &serde_json::Value, value: &str) -> String {
    let shell = MockShell::new().enqueue_fail(3, "no such place");
    let (outcome, events) = outcome_of(&over(item), shell, value).await;
    words_of(&outcome, &events, value)
}

/// An item names its iteration's failure in the journal's words.
#[tokio::test]
async fn an_item_that_fails_leaves_the_journals_words_on_the_outcome() {
    let words = item_words(&serde_json::json!(HELD), HELD).await;
    assert!(words.starts_with("for_each item [0] ***: "), "{words}");
    let words = item_words(&serde_json::json!({ "k": HELD }), HELD).await;
    let named = "for_each item [0] {\"k\":\"***\"}: ";
    assert!(words.starts_with(named), "{words}");
}

/// The name of an item keeps 80 characters of it.
#[tokio::test]
async fn a_long_item_that_fails_leaves_the_journals_words_on_the_outcome() {
    let long = "Zq7%Xw9@Jk3".repeat(9);
    let words = item_words(&serde_json::json!(long), &long).await;
    assert!(words.starts_with("for_each item [0] ***: "), "{words}");
}

/// What `tell` reads of the failure of `show`, whose `after:` it joins by `joined`.
async fn told(show: &str, shell: MockShell, joined: &str) -> (String, String) {
    let tasks = format!(
        "{show}  tell:\n    after: {{ show: {joined} }}\n    with: {{ why: \"${{{{ \
         tasks.show.error.message }}}}\" }}\n    exec: {{ command: [\"tell\"], stdin: \"${{{{ \
         with.why }}}}\" }}\n"
    );
    let shell = shell.enqueue_ok("told");
    let (outcome, events) = outcome_of(&tasks, shell.clone(), HELD).await;
    let ran = shell.executed_commands();
    assert_eq!(ran.len(), 2, "{joined}: the reader ran");
    let read = ran[1].stdin.clone().expect("a text");
    (read, words_of(&outcome, &events, HELD))
}

/// What a later task reads of the failure is what its record says.
#[tokio::test]
async fn a_later_task_reads_a_failure_in_its_records_words() {
    let shell = MockShell::new().enqueue_ok(HELD);
    let (read, words) = told(&shown(".total"), shell, "failure").await;
    assert_eq!(read, words);
}

/// What a cleanup reads of the failure is what its record says.
#[tokio::test]
async fn a_cleanup_reads_a_failure_in_its_records_words() {
    let shell = MockShell::new().enqueue_fail(3, "no such place");
    let (read, words) = told(&over(&serde_json::json!(HELD)), shell, "unwind").await;
    assert_eq!(read, words);
}
