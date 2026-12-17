// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]

//! `permits.exec` RUNTIME enforcement (spec 01 §permits · NIKA-SEC-004).
//!
//! The static `nika check` (`permits_fit`) refuses statically-detectable
//! escapes; this battery covers what only the runtime can decide — an
//! COMPOSED `command[0]` expression that resolves OUTSIDE the declared allowlist.
//! The checker resolves bare immutable const references, but leaves expression
//! composition to the run. This trusted constant expression avoids introducing
//! a separate input-taint gate, so the exec sink remains the boundary under test.

use std::sync::Arc;

use nika_check::check;
use nika_kernel::process::ShellResult;
use nika_kernel_mock::{
    MockClock, MockProvider, MockShell, MockToolDefinitionProvider, MockToolExecutor,
};
use nika_providers::{ProviderRegistry, ProvidersConfig};
use nika_runtime::{DeterministicStamper, RunOutcome, Runtime, RuntimeConfig, TaskStatus, VecSink};
use nika_schema::{FileId, ParseMode, parse};
use nika_verb_agent::AgentVerb;
use nika_verb_exec::ExecVerb;
use nika_verb_infer::InferVerb;
use nika_verb_invoke::InvokeVerb;
use std::time::Duration;

async fn run(yaml: &str, shell: MockShell) -> RunOutcome {
    let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
    let report = check(&wf);
    assert!(
        report.is_clean(),
        "fixture passes the static ladder (the interpolated program is not statically checkable)"
    );
    let registry = Arc::new(ProviderRegistry::without_http(ProvidersConfig::default()));
    let invoke = Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new())));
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
    );
    let mut stamper = DeterministicStamper::new();
    let mut sink = VecSink::new();
    runtime
        .run(&wf, &report, &mut stamper, &mut sink)
        .await
        .expect("clean run")
}

/// A program resolved from `${{ }}` that lands OUTSIDE `permits.exec` is
/// refused at the sink with NIKA-SEC-004 — the runner is never reached.
#[tokio::test]
async fn interpolated_program_outside_allowlist_is_refused() {
    let yaml = r#"
nika: permits-deny
permits:
  exec: ["git"]
const:
  prog: "rm"
  suffix: ""
tasks:
  danger:
    exec:
      command: ["${{ const.prog }}${{ const.suffix }}", "-rf", "/tmp/x"]
      capture: structured
"#;
    // Plant a plausible structured result behind the authority boundary.
    // If capture/process output were ever allowed to outrank the permit
    // refusal this would look like a successful task despite exit 23.
    let shell = MockShell::new().enqueue_result(ShellResult::new(
        23,
        "{\"status\":\"ok\"}\n",
        "denied by sandbox\n",
        Duration::from_millis(1),
    ));
    let witness = shell.clone();
    let outcome = run(yaml, shell).await;
    assert!(!outcome.ok, "a denied capability fails the run");
    assert!(
        witness.executed_commands().is_empty(),
        "authority denial wins before plausible process/capture output"
    );
    let rec = &outcome.records["danger"];
    assert_eq!(rec.status, TaskStatus::Failure);
    assert_eq!(
        rec.error.as_ref().expect("security error record").code,
        "NIKA-SEC-004"
    );
}

/// A program resolved from `${{ }}` that IS in `permits.exec` runs normally.
#[tokio::test]
async fn interpolated_program_in_allowlist_runs() {
    let yaml = r#"
nika: permits-allow
permits:
  exec: ["git"]
const:
  prog: "git"
  suffix: ""
tasks:
  ok:
    exec:
      command: ["${{ const.prog }}${{ const.suffix }}", "status"]
"#;
    let outcome = run(yaml, MockShell::new().enqueue_ok("clean\n")).await;
    assert!(outcome.ok, "an allowed program runs to success");
    assert_eq!(outcome.records["ok"].status, TaskStatus::Success);
}

/// NEP-0009 (LAW-AUTH-0330) · the planted-pivot POC refused BEFORE spawn.
/// An `fs.read` grant whose prefix was replaced with a symlink pointing
/// outside the declared tree (the CVE-2024-42472 class · bwrap follows
/// the bind SOURCE at mount) is re-judged as its effective identity at
/// dispatch: the escape refuses the exec with NIKA-SEC-004 before the OS
/// jail is ever built. The `MockShell` is EMPTY — reaching the runner would
/// panic, so a passing test proves ZERO bytes were read and no exec frame
/// fired for the task.
#[cfg(unix)]
#[tokio::test]
async fn a_symlinked_fs_grant_escaping_the_boundary_is_refused_before_spawn() {
    let base = std::env::temp_dir().join(format!("nika-h2-exec-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let outside = base.join("outside");
    let ws = base.join("ws");
    std::fs::create_dir_all(&outside).expect("outside tree");
    std::fs::create_dir_all(&ws).expect("judged tree");
    // The upstream plant: /…/ws/data now points at /…/outside.
    std::os::unix::fs::symlink(&outside, ws.join("data")).expect("the plant");

    let grant = format!("{}/data/**", ws.display());
    let yaml = format!(
        r#"
nika: h2-pivot
permits:
  exec: ["cat"]
  fs:
    read: ["{grant}"]
tasks:
  read_secret:
    exec:
      command: ["cat", "{}/data/id_ed25519"]
"#,
        ws.display()
    );

    // EMPTY shell — the security gate must fire before any spawn.
    let outcome = run(&yaml, MockShell::new()).await;
    assert!(!outcome.ok, "the planted pivot fails the run");
    let rec = &outcome.records["read_secret"];
    assert_eq!(rec.status, TaskStatus::Failure);
    let err = rec.error.as_ref().expect("a refusal record");
    assert_eq!(err.code, "NIKA-SEC-004", "the path-identity escape code");
    assert!(
        err.message.contains("effective path identity") || err.message.contains("resolves to"),
        "the refusal names the resolved target (never rewritten): {}",
        err.message
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// Run `yaml` rooted at `root` against `shell`, keeping the event stream.
#[cfg(unix)]
async fn run_rooted(
    yaml: &str,
    shell: MockShell,
    root: &std::path::Path,
) -> (RunOutcome, Vec<nika_event::Event>) {
    let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
    let report = check(&wf);
    assert!(
        report.is_clean(),
        "fixture passes the static ladder: {:?}",
        report.findings
    );
    let registry = Arc::new(ProviderRegistry::without_http(ProvidersConfig::default()));
    let invoke = Arc::new(InvokeVerb::new(Arc::new(MockToolExecutor::new())));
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
        RuntimeConfig::default().with_sandbox_root(root.to_path_buf()),
    );
    let mut stamper = DeterministicStamper::new();
    let mut sink = VecSink::new();
    let outcome = runtime
        .run(&wf, &report, &mut stamper, &mut sink)
        .await
        .expect("clean run");
    (outcome, sink.into_events())
}

/// A fresh, canonical run root under the temp folder.
#[cfg(unix)]
fn run_root(tag: &str) -> std::path::PathBuf {
    let base = std::env::temp_dir().join(format!("nika-made-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).expect("run root");
    std::fs::canonicalize(&base).expect("canonical run root")
}

const MADE: &str = "nika: made\npermits:\n  exec: [\"echo\"]\n  fs:\n    write: [\"out/\", \"deep/a/**\", \"leaf\"]\ntasks:\n  t:\n    exec: { command: [\"echo\", \"x\"] }\n";

/// The folders the write grants name under the run root are made before the
/// command starts, and each one made is a `permit_checked` decision on the
/// `fs` plane, in the order made. A bare grant makes nothing.
#[cfg(unix)]
#[tokio::test]
async fn the_folders_a_write_grant_names_are_made_and_said_before_the_command() {
    let root = run_root("said");
    let shell = MockShell::new().enqueue_ok("x");
    let (outcome, events) = run_rooted(MADE, shell.clone(), &root).await;
    assert!(outcome.ok, "the run succeeds");
    assert_eq!(shell.executed_commands().len(), 1, "the command started");
    let at = |path: &str| root.join(path).display().to_string();
    let made: Vec<(String, String)> = events
        .iter()
        .filter(|e| {
            e.kind == nika_event::EventKind::PermitChecked && e.str_field("plane") == Some("fs")
        })
        .filter(|e| {
            e.str_field("why")
                .is_some_and(|why| why.starts_with("made "))
        })
        .map(|e| {
            (
                e.str_field("gate").unwrap_or_default().to_owned(),
                e.str_field("decision").unwrap_or_default().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        made,
        [at("out"), at("deep"), at("deep/a")]
            .map(|folder| (folder, "allow".to_owned()))
            .to_vec()
    );
    for folder in ["out", "deep", "deep/a"] {
        assert!(root.join(folder).is_dir(), "{folder} is made");
    }
    assert!(
        std::fs::symlink_metadata(root.join("leaf")).is_err(),
        "a bare grant makes nothing"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// The `fs` frames of `events` whose reason starts with `why`, as
/// `(gate, decision)`.
#[cfg(unix)]
fn fs_frames(events: &[nika_event::Event], why: &str) -> Vec<(String, String)> {
    events
        .iter()
        .filter(|e| {
            e.kind == nika_event::EventKind::PermitChecked && e.str_field("plane") == Some("fs")
        })
        .filter(|e| e.str_field("why").is_some_and(|text| text.starts_with(why)))
        .map(|e| {
            (
                e.str_field("gate").unwrap_or_default().to_owned(),
                e.str_field("decision").unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

/// `out` is made, then the folder `link` cannot be: a link stands at its
/// name. The task is refused, and the folder made before the refusal is said.
#[cfg(unix)]
#[tokio::test]
async fn a_folder_made_before_a_refusal_is_said() {
    let root = run_root("made-then-refused");
    std::os::unix::fs::symlink(root.join("nowhere"), root.join("link")).expect("the link");
    let yaml = "nika: made\npermits:\n  exec: [\"echo\"]\n  fs:\n    write: [\"out/\", \"link/\"]\ntasks:\n  t:\n    exec: { command: [\"echo\", \"x\"] }\n";
    let shell = MockShell::new();
    let (outcome, events) = run_rooted(yaml, shell.clone(), &root).await;
    assert!(!outcome.ok, "the task is refused");
    assert!(
        shell.executed_commands().is_empty(),
        "the command never started"
    );
    let err = outcome.records["t"]
        .error
        .as_ref()
        .expect("a refusal record");
    assert_eq!(err.code, "NIKA-SEC-004");
    let link = root.join("link").display().to_string();
    assert!(
        err.message
            .contains(&format!("`{link}` is a symbolic link")),
        "the refusal names the link: {}",
        err.message
    );
    assert!(
        events
            .iter()
            .any(|e| e.kind == nika_event::EventKind::PermitChecked
                && e.str_field("gate") == Some(link.as_str())
                && e.str_field("decision") == Some("deny")),
        "the refusal is a deny decision on the link"
    );
    let out = root.join("out").display().to_string();
    assert_eq!(
        fs_frames(&events, "made "),
        vec![(out, "allow".to_owned())],
        "the folder made before the refusal is said"
    );
    assert!(root.join("out").is_dir());
    let _ = std::fs::remove_dir_all(&root);
}

/// `build` is a link to a cache folder, a parent the grant rules accept:
/// nothing is made for `build/out/**`, the task runs, and the folder is said
/// as not made.
#[cfg(unix)]
#[tokio::test]
async fn a_link_above_a_write_grant_folder_makes_nothing_and_the_task_runs() {
    let root = run_root("linked-parent");
    let cache = run_root("linked-parent-cache");
    std::os::unix::fs::symlink(&cache, root.join("build")).expect("the link");
    let yaml = "nika: made\npermits:\n  exec: [\"echo\"]\n  fs:\n    write: [\"build/out/**\"]\ntasks:\n  t:\n    exec: { command: [\"echo\", \"x\"] }\n";
    let shell = MockShell::new().enqueue_ok("x");
    let (outcome, events) = run_rooted(yaml, shell.clone(), &root).await;
    assert!(outcome.ok, "the task runs");
    assert_eq!(shell.executed_commands().len(), 1);
    let folder = root.join("build/out").display().to_string();
    assert_eq!(
        fs_frames(&events, "not made: a link on the way"),
        vec![(folder, "allow".to_owned())]
    );
    assert!(
        std::fs::symlink_metadata(cache.join("out")).is_err(),
        "nothing is made through the link"
    );
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&cache);
}

/// A run root the engine cannot open makes nothing and refuses nothing: the
/// task runs as it would without the folders, and that nothing was made is
/// said, with why.
#[cfg(unix)]
#[tokio::test]
async fn an_unread_run_root_makes_nothing_says_so_and_the_task_runs() {
    use std::os::unix::fs::PermissionsExt as _;
    let root = run_root("root-unread");
    let yaml = "nika: made\npermits:\n  exec: [\"echo\"]\n  fs:\n    write: [\"out/\"]\ntasks:\n  t:\n    exec: { command: [\"echo\", \"x\"] }\n";
    let shell = MockShell::new().enqueue_ok("x");
    let set = |mode| std::fs::set_permissions(&root, std::fs::Permissions::from_mode(mode));
    set(0o311).expect("close the run root");
    let (outcome, events) = run_rooted(yaml, shell.clone(), &root).await;
    set(0o755).expect("open the run root");
    assert!(outcome.ok, "the task runs");
    assert_eq!(shell.executed_commands().len(), 1);
    let said = fs_frames(&events, "not made: the run root is not read: ");
    assert_eq!(
        said,
        vec![(root.display().to_string(), "allow".to_owned())],
        "what was not made is said"
    );
    assert!(std::fs::symlink_metadata(root.join("out")).is_err());
    let _ = std::fs::remove_dir_all(&root);
}
