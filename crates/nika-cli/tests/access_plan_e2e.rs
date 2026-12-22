// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]
// The workspace bans std::process::Command (production spawns ride the
// kernel ShellExecutor seam). This test's WHOLE JOB is to execute the
// real `nika-cli` binary (CARGO_BIN_EXE) — the same carve-out class as
// bin_smoke.rs: the contract under test IS the binary's behavior.
#![allow(clippy::disallowed_types)]
#![cfg(unix)]

//! One Door · wave 1 · the non-divergence pin.
//!
//! The access path a run ANNOUNCES is the access path the run RIDES,
//! because `check`, the announce, the boot manifest and the dispatcher
//! all read ONE frozen plan resolved once per execution attempt. Before
//! this arc the same question was answered five times on the run path
//! (census B on the shipped 0.116.2): the announce said `codex`, the
//! runtime seated only under a typed `--access`, and the task dialed
//! the API with whatever key was lying around.
//!
//! The rig: a scripted `codex` on PATH (the subscription seat · presence
//! and sign-in are admission facts, never proof for a model) beside a
//! DEAD provider key, when requested, pointed at an
//! unreachable loopback endpoint (the API path). Which path served is
//! then unambiguous: the seat answers `seated-answer`; the API refuses
//! the connection.

use std::io::Write as _;
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

const WORKFLOW: &str = "nika: one-door-lane
model: openai/gpt-5.2
tasks:
  answer:
    infer:
      prompt: classify this
      max_tokens: 256
outputs:
  answer: ${{ tasks.answer.output }}
";

/// A `codex exec --json` that answers one turn and never reads a key.
/// #1253 · spawn-time attestation asks `--version` before any stdin: the
/// shim must prove itself (product + a minor where the pre-execution
/// empty-tools profile was measured) and read every disabled feature back
/// as `false` under that profile, like the real seat.
const FAKE_CODEX: &str = r#"#!/bin/sh
set -eu
if [ "${1-}" = "--version" ]; then
    printf '%s\n' 'codex-cli 0.160.1'
    exit 0
fi
case " $* " in *" features list "*)
    cat <<'FEATURES'
shell_tool stable false
apps stable false
plugins stable false
remote_plugin stable false
browser_use stable false
browser_use_external stable false
browser_use_full_cdp_access stable false
computer_use stable false
in_app_browser stable false
in_app_local_automation stable false
image_generation stable false
view_image stable false
multi_agent stable false
multi_agent_v2 stable false
skill_search stable false
skill_mcp_dependency_install stable false
tool_suggest stable false
sleep_tool stable false
hooks stable false
goals stable false
code_mode stable false
code_mode_only stable false
code_mode_host stable false
workspace_dependencies stable false
tool_call_mcp_elicitation stable false
memories stable false
request_permissions_tool stable false
standalone_web_search stable false
worktrees stable false
realtime_conversation stable false
FEATURES
    exit 0;;
esac
if [ "${1-}" = login ] && [ "${2-}" = status ]; then
    exit 0
fi
printf '%s\n' invoked >> "$HOME/seat-invocations"
IFS= read -r _prompt || true
printf '%s\n' '{"type":"thread.started","thread_id":"t"}'
printf '%s\n' '{"type":"turn.started"}'
printf '%s\n' '{"type":"item.completed","item":{"id":"i","type":"agent_message","text":"seated-answer"}}'
printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":3,"output_tokens":2}}'
"#;

struct Rig {
    root: std::path::PathBuf,
}

impl Rig {
    /// `bin/` (the fakes) · `home/` (empty · no auth files) · `work/`
    /// (the project root with the workflow).
    fn new(name: &str, with_codex: bool) -> Self {
        let root =
            std::env::temp_dir().join(format!("nika-one-door-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for sub in ["bin", "home", "work"] {
            std::fs::create_dir_all(root.join(sub)).expect("rig dir");
        }
        if with_codex {
            for bin in ["codex", "codex-acp"] {
                let path = root.join("bin").join(bin);
                let mut f = std::fs::File::create(&path).expect("fake bin");
                f.write_all(FAKE_CODEX.as_bytes()).expect("fake body");
                let mut perm = std::fs::metadata(&path).expect("meta").permissions();
                perm.set_mode(0o755);
                std::fs::set_permissions(&path, perm).expect("chmod");
            }
        }
        std::fs::write(root.join("work").join("lane.nika"), WORKFLOW).expect("workflow");
        Self { root }
    }

    /// The binary on a fresh machine: cleared env, our PATH first, a
    /// scratch HOME, the project as cwd. `dead_key` plants a provider key
    /// that no server will ever accept, aimed at a closed loopback port.
    fn nika(&self, args: &[&str], dead_key: bool) -> std::process::Output {
        self.nika_with(args, dead_key, &[])
    }

    /// `nika` with extra environment applied last (a canary base URL
    /// replaces the closed port, so any dial would be observed).
    fn nika_with(
        &self,
        args: &[&str],
        dead_key: bool,
        extra: &[(&str, &str)],
    ) -> std::process::Output {
        let path = format!("{}:/usr/bin:/bin", self.root.join("bin").display());
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_nika"));
        cmd.args(args)
            .env_clear()
            .env("PATH", path)
            .env("HOME", self.root.join("home"))
            .env("TERM", "dumb")
            .env("NIKA_KEYCHAIN", "off")
            .current_dir(self.root.join("work"));
        if dead_key {
            cmd.env("OPENAI_API_KEY", "sk-dead-key-never-accepted")
                .env("NIKA_OPENAI_BASE_URL", "http://127.0.0.1:9/v1");
        }
        cmd.envs(extra.iter().copied());
        cmd.output().expect("binary runs")
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The `fields` of the first frame of `kind`, as (key, value) pairs.
fn frame_fields(stdout: &str, kind: &str) -> Vec<(String, serde_json::Value)> {
    frame_fields_of(stdout, kind, None)
}

/// The `fields` of the first frame of `kind` that names `task` (any
/// task when `None`), as (key, value) pairs.
fn frame_fields_of(
    stdout: &str,
    kind: &str,
    task: Option<&str>,
) -> Vec<(String, serde_json::Value)> {
    let needle = format!("\"kind\":\"{kind}\"");
    let task_needle = task.map(|t| format!("\"value\":\"{t}\""));
    let line = stdout
        .lines()
        .find(|l| l.contains(&needle) && task_needle.as_ref().is_none_or(|t| l.contains(t)))
        .unwrap_or_else(|| panic!("no {kind} frame for {task:?} in:\n{stdout}"));
    let frame: serde_json::Value = serde_json::from_str(line).expect("one JSON frame");
    frame["fields"]
        .as_array()
        .expect("fields array")
        .iter()
        .map(|f| {
            (
                f["key"].as_str().expect("field key").to_owned(),
                f["value"].clone(),
            )
        })
        .collect()
}

fn field<'a>(
    fields: &'a [(String, serde_json::Value)],
    key: &str,
) -> Option<&'a serde_json::Value> {
    fields.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

/// With no configured API key, the signed-in seat is the only ready
/// path, so the run RIDES the seat; the task
/// terminal stamps the lane that served (`access_id: codex`).
#[test]
fn the_run_rides_the_seat_the_plan_admitted() {
    let rig = Rig::new("seat", true);
    let out = rig.nika(
        &["run", "lane.nika", "--json", "--max-cost-usd", "1"],
        false,
    );
    let stdout = text(&out.stdout);
    let stderr = text(&out.stderr);
    assert_eq!(
        out.status.code(),
        Some(0),
        "the seated run completes\nstdout: {stdout}\nstderr: {stderr}"
    );
    let fields = frame_fields(&stdout, "task_completed");
    assert_eq!(
        field(&fields, "access_id").and_then(serde_json::Value::as_str),
        Some("codex"),
        "the terminal names the seat that served: {fields:?}"
    );
    assert_eq!(
        field(&fields, "access").and_then(serde_json::Value::as_str),
        Some("harness"),
        "{fields:?}"
    );
    assert_eq!(
        field(&fields, "provider").and_then(serde_json::Value::as_str),
        Some("openai"),
        "{fields:?}"
    );
    assert!(
        !stdout.contains("127.0.0.1:9") && !stderr.contains("127.0.0.1:9"),
        "the API endpoint was never dialed\nstdout: {stdout}\nstderr: {stderr}"
    );
}

/// The human announce and the executed path come from the same plan:
/// what stderr says before the first frame is what the trace records.
#[test]
fn the_announce_names_the_path_the_run_takes() {
    let rig = Rig::new("announce", true);
    let out = rig.nika(&["run", "lane.nika", "--max-cost-usd", "1"], false);
    let stderr = text(&out.stderr);
    assert_eq!(
        out.status.code(),
        Some(0),
        "the seated run completes\nstdout: {}\nstderr: {stderr}",
        text(&out.stdout)
    );
    let announce = stderr
        .lines()
        .find(|l| l.starts_with("access: openai/gpt-5.2 →"))
        .unwrap_or_else(|| panic!("the rich announce is spoken once:\n{stderr}"));
    assert!(
        announce.contains("codex") && announce.contains("harness"),
        "the announce names the seat the run rode: {announce}"
    );
}

/// `--access api` pins the API path: the seat is present and never
/// borrowed. The dry-run names the pinned, metered API plan. The dead
/// key's override is an unpriced plain-HTTP route, so run cost admission
/// refuses the real run before any dispatch: no seat, no trace.
#[test]
fn a_pinned_api_path_never_borrows_the_seat_even_when_cost_admission_refuses_it() {
    let rig = Rig::new("pin-api", true);
    let preview = rig.nika(
        &[
            "run",
            "lane.nika",
            "--dry-run",
            "--access",
            "api",
            "--max-cost-usd",
            "1",
        ],
        true,
    );
    let plan = text(&preview.stdout);
    assert_eq!(
        preview.status.code(),
        Some(0),
        "{plan}\n{}",
        text(&preview.stderr)
    );
    assert!(
        plan.contains("access: pinned `api`"),
        "the pin is announced: {plan}"
    );
    assert!(
        plan.contains("→ openai (api · api_metered)"),
        "the pinned plan is the metered API path: {plan}"
    );
    // The dead key's route becomes an owned canary: any dial is observed.
    let canary = TcpListener::bind("127.0.0.1:0").expect("owned endpoint");
    canary.set_nonblocking(true).expect("nonblocking canary");
    let endpoint = format!("http://{}/v1", canary.local_addr().expect("address"));
    let out = rig.nika_with(
        &["run", "lane.nika", "--access", "api", "--max-cost-usd", "1"],
        true,
        &[("NIKA_OPENAI_BASE_URL", endpoint.as_str())],
    );
    let stdout = text(&out.stdout);
    let stderr = text(&out.stderr);
    assert_eq!(
        out.status.code(),
        Some(3),
        "cost admission refuses the unpriced route\nstdout: {stdout}\nstderr: {stderr}"
    );
    assert_eq!(
        canary
            .accept()
            .expect_err("the refused API run dialed nothing")
            .kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert!(
        stdout.contains("unknown-cost admission"),
        "the refusal names cost admission\nstdout: {stdout}\nstderr: {stderr}"
    );
    assert!(
        !stdout.contains("seated-answer") && !stderr.contains("seated-answer"),
        "the seat never served a pinned API run\nstdout: {stdout}\nstderr: {stderr}"
    );
    assert!(
        !rig.root.join("home/seat-invocations").exists(),
        "the refused API run never substitutes the seat"
    );
    assert!(
        !rig.root.join("work/.nika/traces").exists(),
        "nothing executed before the refusal"
    );
}

/// `--model mock/echo` swaps the run's model BEFORE the plan resolves:
/// the announce speaks of the run, never of the file's model (the
/// shipped door announced `codex` for a mock run · census B).
#[test]
fn the_mock_override_leaves_the_seat_unannounced() {
    let rig = Rig::new("mock", true);
    let out = rig.nika(
        &[
            "run",
            "lane.nika",
            "--model",
            "mock/echo",
            "--max-cost-usd",
            "1",
        ],
        true,
    );
    let stderr = text(&out.stderr);
    assert_eq!(
        out.status.code(),
        Some(0),
        "the mock run completes\nstdout: {}\nstderr: {stderr}",
        text(&out.stdout)
    );
    assert!(
        !stderr.contains("access:"),
        "a one-candidate mock lane has nothing to announce: {stderr}"
    );
    // #1445 · the rehearsal explains itself before the run.
    assert!(
        stderr.contains("rehearsal: mock/echo answers by echoing the prompt"),
        "the mock lane says it echoes, up front: {stderr}"
    );
}

/// `check --json` reads the same plan: its `access_plan` row names the
/// seat the run will ride — the machine surface cannot disagree with
/// the run either.
#[test]
fn check_names_the_path_the_run_takes() {
    let rig = Rig::new("check", true);
    let out = rig.nika(&["check", "lane.nika", "--json"], false);
    let stdout = text(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "clean: {stdout}");
    let verdict: serde_json::Value = serde_json::from_str(&stdout).expect("check json");
    let row = &verdict["access_plan"][0];
    assert_eq!(row["model"], "openai/gpt-5.2", "{verdict}");
    assert_eq!(row["resolved"], true, "{verdict}");
    assert_eq!(row["access"], "codex", "{verdict}");
    assert_eq!(row["chosen"], "harness", "{verdict}");
}

/// A successful login is not a model proof. A configured API key wins
/// the unpinned lane, while an explicit seat pin remains sovereign.
#[test]
fn a_signed_in_unproven_seat_does_not_outrank_a_key() {
    let rig = Rig::new("unproven-seat", true);
    let out = rig.nika(&["check", "lane.nika", "--json"], true);
    let stdout = text(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{stdout}");
    let verdict: serde_json::Value = serde_json::from_str(&stdout).expect("check json");
    let row = &verdict["access_plan"][0];
    assert_eq!(row["access"], "openai", "{verdict}");
    assert_eq!(row["chosen"], "api", "{verdict}");
    assert_eq!(row["pinned"], false, "{verdict}");
    assert!(
        row["outranked"]
            .as_array()
            .is_some_and(|losers| losers.iter().any(|loser| {
                loser["access"] == "codex"
                    && loser["witness"].as_str().is_some_and(|witness| {
                        witness.contains("signed in")
                            && witness.contains("not proven for `gpt-5.2`")
                    })
            })),
        "the lower-ranked seat retains its evidence: {verdict}"
    );
    assert!(
        !rig.root.join("home/seat-invocations").exists(),
        "check probes sign-in without executing a model turn"
    );
    // The unpinned plan the run resolves: the key's API lane, not the seat.
    let preview = rig.nika(
        &[
            "run",
            "lane.nika",
            "--dry-run",
            "--json",
            "--max-cost-usd",
            "1",
        ],
        true,
    );
    let plan = json_object(&text(&preview.stdout));
    let lane = &plan["access"]["plans"][0];
    assert_eq!(lane["access"], "openai", "{plan}");
    assert_eq!(lane["chosen"], "api", "{plan}");
    assert_eq!(lane["pinned"], false, "{plan}");
    // Its dead key's override is an unpriced plain-HTTP route: run cost
    // admission refuses it before dispatch, and the seat is not substituted.
    let unpinned = rig.nika(&["run", "lane.nika", "--json", "--max-cost-usd", "1"], true);
    let stdout = text(&unpinned.stdout);
    assert_eq!(
        unpinned.status.code(),
        Some(3),
        "{stdout}\n{}",
        text(&unpinned.stderr)
    );
    let refusal = json_object(&stdout);
    assert!(
        refusal["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("unknown-cost admission")),
        "the refusal names cost admission: {refusal}"
    );
    assert!(
        !rig.root.join("home/seat-invocations").exists(),
        "the refused API run never substitutes the seat"
    );
    assert!(
        !rig.root.join("work/.nika/traces").exists(),
        "nothing executed before the refusal"
    );
}

/// An explicit pin can choose the signed-in seat even beside a key.
#[test]
fn a_seat_pin_overrides_a_competing_key() {
    let rig = Rig::new("pinned-unproven-seat", true);
    let pinned = rig.nika(
        &[
            "run",
            "lane.nika",
            "--access",
            "codex",
            "--json",
            "--max-cost-usd",
            "1",
        ],
        true,
    );
    let stdout = text(&pinned.stdout);
    assert_eq!(
        pinned.status.code(),
        Some(0),
        "{stdout}\n{}",
        text(&pinned.stderr)
    );
    let fields = frame_fields(&stdout, "task_completed");
    assert_eq!(
        field(&fields, "access_id").and_then(serde_json::Value::as_str),
        Some("codex")
    );
}

/// No key, no seat: the plan refuses BEFORE the first task with the
/// witnesses, on the environment exit — never a provider error after a
/// task already started.
#[test]
fn no_path_refuses_before_the_first_task() {
    let rig = Rig::new("no-path", false);
    let out = rig.nika(&["run", "lane.nika", "--max-cost-usd", "1"], false);
    let stdout = text(&out.stdout);
    let stderr = text(&out.stderr);
    assert_eq!(
        out.status.code(),
        Some(3),
        "an environment refusal, not a run failure\nstdout: {stdout}\nstderr: {stderr}"
    );
    let all = format!("{stdout}\n{stderr}");
    assert!(
        all.contains("no access path is ready for `openai/gpt-5.2`"),
        "the refusal names the model with no path: {all}"
    );
    assert!(
        !all.contains("task_started") && !all.contains("answer ·"),
        "nothing ran: {all}"
    );
}

/// A seated infer, then a human gate, then a second infer that reads
/// the gate — the shape a `--resume` needs (the pause is the fold point).
const GATED: &str = "nika: one-door-gate
model: openai/gpt-5.2
permits: { tools: [\"nika:prompt\"] }
tasks:
  answer:
    infer:
      prompt: classify this
      max_tokens: 256
  gate:
    after: { answer: success }
    invoke: { tool: \"nika:prompt\", args: { message: \"ship it?\" } }
  after_gate:
    with: { ok: \"${{ tasks.gate.output }}\" }
    infer:
      prompt: \"the gate said ${{ with.ok }}\"
      max_tokens: 256
";

impl Rig {
    fn write(&self, name: &str, body: &str) {
        std::fs::write(self.root.join("work").join(name), body).expect("workflow");
    }

    /// The machine loses its seat between the pause and the resume.
    fn drop_codex(&self) {
        for bin in ["codex", "codex-acp"] {
            std::fs::remove_file(self.root.join("bin").join(bin)).expect("fake removed");
        }
    }

    /// The newest trace the project wrote (`.nika/traces/<ts>-<id>.ndjson`).
    fn newest_trace(&self) -> String {
        let dir = self.root.join("work").join(".nika").join("traces");
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .expect("traces dir")
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".ndjson"))
            .collect();
        names.sort();
        let last = names.pop().expect("one trace");
        dir.join(last).to_string_lossy().into_owned()
    }

    /// Every trace file the project wrote, sorted.
    fn trace_names(&self) -> Vec<String> {
        let dir = self.root.join("work").join(".nika").join("traces");
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .expect("traces dir")
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".ndjson"))
            .collect();
        names.sort();
        names
    }

    /// The durable approval claim store under HOME (`.nika/approval-claims`)
    /// as sorted (relative path, bytes) pairs, or `None` when it is absent.
    fn claim_store(&self) -> Option<Vec<(String, Vec<u8>)>> {
        let root = self.root.join("home").join(".nika").join("approval-claims");
        if !root.exists() {
            return None;
        }
        let mut found = Vec::new();
        let mut pending = vec![root.clone()];
        while let Some(dir) = pending.pop() {
            for entry in std::fs::read_dir(&dir)
                .expect("claim store")
                .filter_map(Result::ok)
            {
                let path = entry.path();
                if path.is_dir() {
                    pending.push(path);
                } else {
                    let relative = path
                        .strip_prefix(&root)
                        .expect("inside the store")
                        .display()
                        .to_string();
                    found.push((relative, std::fs::read(&path).expect("claim bytes")));
                }
            }
        }
        found.sort();
        Some(found)
    }

    /// Run the gated workflow up to its pause on the seat; the trace path.
    fn pause_on_the_seat(&self) -> String {
        self.write("gate.nika", GATED);
        let out = self.nika(&["run", "gate.nika", "--max-cost-usd", "1"], false);
        assert_eq!(
            out.status.code(),
            Some(4),
            "the gate pauses the seated run\nstdout: {}\nstderr: {}",
            text(&out.stdout),
            text(&out.stderr)
        );
        self.newest_trace()
    }
}

/// « Resume cannot switch access silently » (the one-door pack): the
/// trace rode `codex`; the machine lost its seat and now resolves the
/// API path for the same model — a flag-less resume refuses, naming
/// both paths and the two explicit flags. Nothing is dialed.
#[test]
fn resume_cannot_switch_access_silently() {
    let rig = Rig::new("resume-switch", true);
    let trace = rig.pause_on_the_seat();
    rig.drop_codex();
    let out = rig.nika(
        &[
            "run",
            "gate.nika",
            "--resume",
            &trace,
            "--answer",
            "gate=yes",
            "--max-cost-usd",
            "1",
        ],
        true,
    );
    let stdout = text(&out.stdout);
    let stderr = text(&out.stderr);
    assert_eq!(
        out.status.code(),
        Some(3),
        "an environment refusal\nstdout: {stdout}\nstderr: {stderr}"
    );
    assert!(
        stderr.contains("NIKA-1807")
            && stderr.contains("ran `openai/gpt-5.2` on `codex`")
            && stderr.contains("now resolves `openai`")
            && stderr.contains("--access codex")
            && stderr.contains("--access api"),
        "the refusal carries its code and names both paths and both flags: {stderr}"
    );
    assert!(
        !stdout.contains("127.0.0.1:9") && !stderr.contains("127.0.0.1:9"),
        "nothing was dialed\nstdout: {stdout}\nstderr: {stderr}"
    );
}

/// The explicit `--access api` NAMES the change: the resume judgment
/// declares it before run cost admission, never silently. The API lane
/// it switches to is an unpriced plain-HTTP route, and a resume cannot
/// obtain a fresh cost choice, so admission then refuses before dispatch:
/// nothing is dialed (canary), the seated task's cached output is not
/// served on the other path, and no new trace starts.
#[test]
fn an_explicit_pin_declares_the_access_change_on_resume_before_cost_admission_refuses_it() {
    let rig = Rig::new("resume-declare", true);
    let trace = rig.pause_on_the_seat();
    rig.drop_codex();
    let traces_before = rig.trace_names();
    let claims_before = rig.claim_store();
    let canary = TcpListener::bind("127.0.0.1:0").expect("owned endpoint");
    canary.set_nonblocking(true).expect("nonblocking canary");
    let endpoint = format!("http://{}/v1", canary.local_addr().expect("address"));
    let out = rig.nika_with(
        &[
            "run",
            "gate.nika",
            "--resume",
            &trace,
            "--answer",
            "gate=yes",
            "--access",
            "api",
            "--max-cost-usd",
            "1",
        ],
        true,
        &[("NIKA_OPENAI_BASE_URL", endpoint.as_str())],
    );
    let stdout = text(&out.stdout);
    let stderr = text(&out.stderr);
    assert!(
        stderr.contains("access change declared")
            && stderr.contains("on `codex`")
            && stderr.contains("on `openai`"),
        "the change is noticed, never silent: {stderr}"
    );
    assert_eq!(
        out.status.code(),
        Some(3),
        "cost admission refuses the unpriced API lane\nstdout: {stdout}\nstderr: {stderr}"
    );
    assert!(
        stdout.contains("unknown-cost admission"),
        "the refusal names cost admission\nstdout: {stdout}\nstderr: {stderr}"
    );
    assert_eq!(
        canary
            .accept()
            .expect_err("the refused resume dialed nothing")
            .kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert!(
        !stdout.contains("seated-answer") && !stderr.contains("seated-answer"),
        "the seat's cached answer is not served on the API lane\nstdout: {stdout}\nstderr: {stderr}"
    );
    assert_eq!(
        rig.trace_names(),
        traces_before,
        "the refused resume starts no new trace"
    );
    assert_eq!(
        rig.claim_store(),
        claims_before,
        "the refused resume leaves the durable approval claims untouched (or absent)"
    );
}

/// The lane unchanged: the resume serves the seated task from the trace
/// (no churn in the identity) and runs the rest on the same seat.
#[test]
fn a_seated_resume_keeps_its_lane_and_its_cache() {
    let rig = Rig::new("resume-keep", true);
    let trace = rig.pause_on_the_seat();
    let out = rig.nika(
        &[
            "run",
            "gate.nika",
            "--resume",
            &trace,
            "--answer",
            "gate=yes",
            "--json",
            "--max-cost-usd",
            "1",
        ],
        false,
    );
    let stdout = text(&out.stdout);
    let stderr = text(&out.stderr);
    assert_eq!(
        out.status.code(),
        Some(0),
        "the resumed run completes on the seat\nstdout: {stdout}\nstderr: {stderr}"
    );
    assert!(
        !stderr.contains("access change"),
        "no change, no notice: {stderr}"
    );
    assert!(
        stdout.contains("\"kind\":\"task_cache_hit\""),
        "the seated task is served from the trace: {stdout}"
    );
    let fields = frame_fields_of(&stdout, "task_completed", Some("after_gate"));
    assert_eq!(
        field(&fields, "access_id").and_then(serde_json::Value::as_str),
        Some("codex"),
        "the leg after the gate rides the same seat: {fields:?}"
    );
}

const SEAT_ONLY: &str = "nika: seat-only
tasks:
  answer:
    infer:
      prompt: say hi
      max_tokens: 256
";

fn last_frame(stdout: &str) -> serde_json::Value {
    let line = stdout.lines().last().expect("a verdict frame");
    serde_json::from_str(line).unwrap_or_else(|e| panic!("the last line is JSON ({e}): {line}"))
}

fn json_object(stdout: &str) -> serde_json::Value {
    serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("one JSON object ({e}):\n{stdout}"))
}

/// W3-F1 · the seat is two binaries. With the product (`codex`) gone and
/// only the ACP speaker (`codex-acp`) on PATH, a pin serving an `infer:`
/// is refused on the three doors — `check --access`, the dry-run, the
/// run — before task 1, with the same code, never « admission satisfied ».
#[test]
fn a_pinned_seat_without_its_product_binary_refuses_on_three_doors() {
    let rig = Rig::new("no-product", true);
    std::fs::remove_file(rig.root.join("bin").join("codex")).expect("the product goes");
    std::fs::write(rig.root.join("work").join("seat.nika"), SEAT_ONLY).expect("workflow");
    let check = rig.nika(
        &["check", "seat.nika", "--json", "--access", "codex"],
        false,
    );
    let obj = json_object(&text(&check.stdout));
    assert_eq!(obj["verdicts"]["access_ready"], false, "{obj:#}");
    assert!(
        obj["verdicts"]["blockers"][0]
            .as_str()
            .is_some_and(|b| b.contains("pin `codex` refused")),
        "{obj:#}"
    );
    let dry = rig.nika(
        &["run", "seat.nika", "--dry-run", "--access", "codex"],
        false,
    );
    let dry_out = text(&dry.stdout);
    assert_eq!(
        dry.status.code(),
        Some(3),
        "the preview exits like the run\n{dry_out}"
    );
    let dry_all = format!("{dry_out}\n{}", text(&dry.stderr));
    assert!(
        dry_all.contains("NIKA-1803") && dry_all.contains("not installed"),
        "the preview refuses with the code and the fix: {dry_all}"
    );
    let run = rig.nika(
        &[
            "run",
            "seat.nika",
            "--json",
            "--access",
            "codex",
            "--max-cost-usd",
            "1",
        ],
        false,
    );
    let stdout = text(&run.stdout);
    assert_eq!(
        run.status.code(),
        Some(3),
        "{stdout}\n{}",
        text(&run.stderr)
    );
    let settled = last_frame(&stdout);
    assert_eq!(settled["kind"], "run_settled", "{settled}");
    assert_eq!(settled["error"]["code"], "NIKA-1803", "{settled}");
    assert!(
        !stdout.contains("\"kind\":\"task_started\""),
        "nothing ran: {stdout}"
    );
}

/// W3-F13 · an `infer:` that names no model rides a seat or nothing:
/// unpinned, the three doors refuse before task 1 (NIKA-1800) and the
/// operational profile is red; pinned to a present seat, `check` is
/// ready and the run rides the seat.
#[test]
fn a_model_less_infer_needs_a_model_or_a_seat() {
    let rig = Rig::new("model-less", true);
    std::fs::write(rig.root.join("work").join("seat.nika"), SEAT_ONLY).expect("workflow");
    let check = rig.nika(&["check", "seat.nika", "--json"], false);
    assert_eq!(check.status.code(), Some(0), "advisory: legal");
    let obj = json_object(&text(&check.stdout));
    assert_eq!(obj["verdicts"]["access_ready"], false, "{obj:#}");
    assert!(
        obj["verdicts"]["blockers"][0]
            .as_str()
            .is_some_and(|b| b.contains("names no model") && b.contains("--access")),
        "{obj:#}"
    );
    let operational = rig.nika(&["check", "seat.nika", "--profile", "operational"], false);
    assert_eq!(
        operational.status.code(),
        Some(2),
        "{}",
        text(&operational.stdout)
    );
    let dry = rig.nika(&["run", "seat.nika", "--dry-run"], false);
    assert_eq!(dry.status.code(), Some(3), "{}", text(&dry.stdout));
    assert!(
        text(&dry.stdout).contains("names no model"),
        "{}",
        text(&dry.stdout)
    );
    let run = rig.nika(
        &["run", "seat.nika", "--json", "--max-cost-usd", "1"],
        false,
    );
    let stdout = text(&run.stdout);
    assert_eq!(
        run.status.code(),
        Some(3),
        "{stdout}\n{}",
        text(&run.stderr)
    );
    let settled = last_frame(&stdout);
    assert_eq!(settled["error"]["code"], "NIKA-1800", "{settled}");
    // ADR-128 · a launch refusal names no task: the field is absent.
    assert!(settled["error"].get("task").is_none(), "{settled}");
    assert_eq!(settled["cause"], "refused", "{settled}");
    // Pinned to the present seat: ready, and the run rides it.
    let pinned = rig.nika(
        &["check", "seat.nika", "--json", "--access", "codex"],
        false,
    );
    let obj = json_object(&text(&pinned.stdout));
    assert_eq!(obj["verdicts"]["access_ready"], true, "{obj:#}");
    let run = rig.nika(
        &[
            "run",
            "seat.nika",
            "--json",
            "--access",
            "codex",
            "--max-cost-usd",
            "1",
        ],
        false,
    );
    let stdout = text(&run.stdout);
    assert_eq!(
        run.status.code(),
        Some(0),
        "{stdout}\n{}",
        text(&run.stderr)
    );
    assert_eq!(last_frame(&stdout)["status"], "succeeded", "{stdout}");
}

/// One `infer:` that names a local image, with no `run.access.protocol: acp`: a seat serves
/// it through its direct one-shot.
const DIRECT_VISION: &str = "nika: direct-vision
model: openai/gpt-5.2
permits:
  fs:
    read: [\"./in/**\"]
tasks:
  look:
    infer:
      prompt: describe the logo
      max_tokens: 256
      vision:
        - { source: file, path: \"./in/logo.png\" }
";

/// `codex exec` puts no image on its command: an `infer:` naming `vision:` on the direct seat
/// is not RUN READY on `check` (NIKA-432, the route that carries the image named), and the run
/// refuses it before the seat is spawned, where it answered without the image. The task also
/// sets `max_tokens`, which the ACP one-shot refuses, so both doors lead with the API route and
/// name that field instead of offering a route that would refuse it in turn.
#[test]
fn a_vision_task_on_the_direct_seat_is_refused_on_both_doors() {
    let rig = Rig::new("direct-vision", true);
    let images = rig.root.join("work").join("in");
    std::fs::create_dir_all(&images).expect("image dir");
    std::fs::write(images.join("logo.png"), b"\x89PNG\r\n\x1a\nIHDR-bytes").expect("image");
    rig.write("see.nika", DIRECT_VISION);
    let check = rig.nika(&["check", "see.nika", "--json", "--access", "codex"], false);
    let obj = json_object(&text(&check.stdout));
    assert_eq!(
        obj["verdicts"]["access_ready"], true,
        "the seat is ready: {obj:#}"
    );
    assert_eq!(obj["verdicts"]["run_ready"], false, "{obj:#}");
    let blockers = obj["verdicts"]["blockers"].as_array().expect("blockers");
    assert!(
        blockers
            .iter()
            .filter_map(serde_json::Value::as_str)
            .any(
                |b| b.contains("`look` is an infer: on `codex`'s direct one-shot")
                    && b.contains("NIKA-432")
                    && b.ends_with(
                        "— declare an API route or drop `vision:`; `run.access: { via: codex, \
                         protocol: acp }` carries `vision:` files, not `max_tokens`"
                    )
            ),
        "{obj:#}"
    );
    let run = rig.nika(
        &[
            "run",
            "see.nika",
            "--json",
            "--access",
            "codex",
            "--max-cost-usd",
            "1",
        ],
        false,
    );
    let stdout = text(&run.stdout);
    assert_eq!(
        run.status.code(),
        Some(1),
        "the task fails\n{stdout}\n{}",
        text(&run.stderr)
    );
    let settled = last_frame(&stdout);
    assert_eq!(settled["status"], "failed", "{settled}");
    assert_eq!(settled["error"]["code"], "NIKA-432", "{settled}");
    assert_eq!(settled["error"]["task"], "look", "{settled}");
    assert!(
        settled["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains(
                "run the task on an API route or drop `vision:` — `run.access: { via: codex, \
             protocol: acp }` carries `vision:` files, not `max_tokens`"
            )),
        "the run's remedy is the check's: {settled}"
    );
    assert!(
        !stdout.contains("seated-answer"),
        "the seat never answered: {stdout}"
    );
    assert!(
        !rig.root.join("home/seat-invocations").exists(),
        "no prompt reached the seat"
    );
}

/// The SDK export keeps the same explicit OpenAI-compatible endpoint as Check.
/// This is admission only: the owned canary must receive no request.
#[test]
fn sdk_snapshot_admits_the_explicit_compat_endpoint_without_dialing_it() {
    let rig = Rig::new("sdk-custom-endpoint", false);
    let source = "nika: lane\nmodel: openai/deepseek-v4-flash-0731\ntasks:\n  answer:\n    infer: { prompt: hi, max_tokens: 16 }\n";
    std::fs::write(rig.root.join("work/lane.nika"), source).expect("workflow");
    let canary = TcpListener::bind("127.0.0.1:0").expect("owned endpoint");
    canary.set_nonblocking(true).expect("nonblocking canary");
    let endpoint = format!(
        "http://{}/v1/chat/completions",
        canary.local_addr().expect("address")
    );
    let default = rig.nika(&["check", "lane.nika", "--json", "--sdk-snapshot"], false);
    assert_eq!(default.status.code(), Some(2), "{}", text(&default.stdout));
    let refused: serde_json::Value = serde_json::from_slice(&default.stdout).expect("refusal json");
    assert!(refused.get("execution_snapshot").is_none());
    let custom = rig.nika_with(
        &["check", "lane.nika", "--json", "--sdk-snapshot"],
        false,
        &[
            ("NIKA_OPENAI_BASE_URL", endpoint.as_str()),
            ("NIKA_OPENAI_API_KEY", "fake-sdk-key"),
        ],
    );
    assert_eq!(
        custom.status.code(),
        Some(0),
        "{}\n{}",
        text(&custom.stdout),
        text(&custom.stderr)
    );
    let payload: serde_json::Value = serde_json::from_slice(&custom.stdout).expect("machine json");
    let snapshot = nika_execution::ExecutionSnapshot::decode(
        payload["execution_snapshot"]
            .as_str()
            .expect("snapshot string"),
    )
    .expect("snapshot decodes");
    assert_eq!(snapshot.text(snapshot.root()), Some(source));
    assert_eq!(
        canary
            .accept()
            .expect_err("export must not call a model")
            .kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert!(!rig.root.join("home/seat-invocations").exists());
    assert!(!rig.root.join("work/.nika/traces").exists());
}

/// A signed-in Claude Code whose first typed call stops at its turn limit, as the measured one
/// does (2.1.354: exit 1, `error_max_turns`), and whose next call answers.
const FAKE_CLAUDE: &str = r#"#!/bin/sh
case "${1-}" in
--version) printf '%s\n' '2.1.354 (Claude Code)'; exit 0;;
auth) exit 0;;
esac
cat >/dev/null
printf '%s\n' invoked >> "$HOME/seat-invocations"
if [ "$(wc -l < "$HOME/seat-invocations")" -lt 2 ]; then
    printf '%s\n' '{"type":"result","subtype":"error_max_turns","is_error":true,"num_turns":8,"terminal_reason":"max_turns","errors":["Reached maximum number of turns (7)"],"permission_denials":[],"usage":{"input_tokens":2,"output_tokens":2104},"modelUsage":{}}'
    exit 1
fi
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"","structured_output":{"label":"ok"},"num_turns":2,"permission_denials":[],"usage":{"input_tokens":2,"output_tokens":53},"modelUsage":{"claude-sonnet-5-5":{}}}'
"#;

fn install_claude(rig: &Rig) {
    for bin in ["claude", "claude-agent-acp"] {
        let path = rig.root.join("bin").join(bin);
        std::fs::write(&path, FAKE_CLAUDE).expect("fake seat");
        let mut perm = std::fs::metadata(&path).expect("meta").permissions();
        perm.set_mode(0o755);
        std::fs::set_permissions(&path, perm).expect("chmod");
    }
}

/// #2576 · a typed answer that does not fit in the turns of its call is replayed by the task's
/// `retry:` (the card said « 0 retries »); without one the task fails, the message names the
/// typed answer, and no surface calls the seat refused.
#[test]
fn a_typed_answer_out_of_turns_is_retried_on_its_seat() {
    let run = |name: &str, retry: &str| {
        let rig = Rig::new(name, false);
        install_claude(&rig);
        let source = format!(
            "nika: typed\nmodel: anthropic/claude-sonnet-5-5\ntasks:\n  label:\n{retry}    infer:\n      \
             prompt: label this\n      schema: {{ type: object, required: [label], properties: {{ \
             label: {{ type: string }} }} }}\noutputs:\n  label: ${{{{ tasks.label.output.label }}}}\n"
        );
        std::fs::write(rig.root.join("work").join("typed.nika"), source).expect("workflow");
        let out = rig.nika(
            &["run", "typed.nika", "--access", "claude-code", "--json"],
            false,
        );
        let calls = std::fs::read_to_string(rig.root.join("home").join("seat-invocations"))
            .unwrap_or_default();
        (
            out.status.code(),
            calls.lines().count(),
            format!("{}\n{}", text(&out.stdout), text(&out.stderr)),
        )
    };
    let (code, calls, said) = run(
        "typed-retried",
        "    retry: { max_attempts: 3, backoff_ms: 1, jitter: false }\n",
    );
    assert_eq!((code, calls), (Some(0), 2), "{said}");
    let (code, calls, said) = run("typed-once", "");
    assert_eq!((code, calls), (Some(1), 1), "{said}");
    assert!(
        said.contains("the typed answer did not fit in the 7 turns"),
        "{said}"
    );
    assert!(!said.contains("\"key\":\"access_refused\""), "{said}");
}

/// The ACP adapter `name` at `version`: it answers `initialize` and nothing else, and leaves a
/// mark for any other call.
fn fake_acp(name: &str, version: &str) -> String {
    format!(
        r#"#!/bin/sh
IFS= read -r asked
case "$asked" in
*'"initialize"'*) ;;
*) printf '%s\n' invoked >> "$HOME/seat-invocations"; exit 1;;
esac
printf '%s\n' '{{"jsonrpc":"2.0","id":1,"result":{{"protocolVersion":1,"agentInfo":{{"name":"@agentclientprotocol/{name}","version":"{version}"}}}}}}'
IFS= read -r _next && printf '%s\n' invoked >> "$HOME/seat-invocations"
"#
    )
}

const WRITE_ACP: &str = "write `access: { via: codex, protocol: acp }`";

/// The adapters of Codex and whether an `infer:` over ACP is admitted on them: the exact releases
/// of the measured profile, never their neighbours of the same minor.
const CODEX_ACP: [(&str, bool); 6] = [
    ("2.16.1", true),
    ("1.13.1", true),
    ("2.16.0", false),
    ("2.16.2", false),
    ("2.16.2-preview.3", false),
    ("1.13.0", false),
];

/// A Codex whose release is not measured is refused before its prompt. The refusal names the same
/// seat over ACP only on a machine that route admits; anywhere else its words are the refusal's
/// own. Nothing is switched: the adapter was asked who it is, and no program was sent a prompt.
#[test]
fn an_unmeasured_codex_names_its_acp_route_only_where_it_is_admitted() {
    let run = |name: &str, adapter: Option<&str>| {
        let rig = Rig::new(&format!("way-out-{name}"), true);
        let bin = rig.root.join("bin");
        let unmeasured = FAKE_CODEX.replace("codex-cli 0.160.1", "codex-cli 0.175.0");
        std::fs::write(bin.join("codex"), unmeasured).expect("an unmeasured codex");
        match adapter {
            Some(version) => std::fs::write(bin.join("codex-acp"), fake_acp("codex-acp", version)),
            None => std::fs::remove_file(bin.join("codex-acp")),
        }
        .expect("the adapter");
        let out = rig.nika(&["run", "lane.nika", "--access", "codex", "--json"], false);
        let said = format!("{}\n{}", text(&out.stdout), text(&out.stderr));
        assert_eq!(out.status.code(), Some(1), "{name}: {said}");
        assert!(
            said.contains("codex-cli 0.175 has no measured"),
            "{name}: {said}"
        );
        assert!(
            !rig.root.join("home").join("seat-invocations").exists(),
            "{name}: the seat was asked: {said}"
        );
        said
    };
    for (version, admitted) in CODEX_ACP {
        let said = run(version, Some(version));
        assert_eq!(said.contains(WRITE_ACP), admitted, "{version}: {said}");
        assert_eq!(said.contains("over ACP"), admitted, "{version}: {said}");
    }
    let said = run("none", None);
    assert!(!said.contains("over ACP"), "{said}");
}

/// A refusal of what the application answered is not one of its release: the other route is not
/// named, whatever adapter is installed. A Claude Code older than its measured versions names it.
#[test]
fn only_a_refused_release_names_the_other_route() {
    let denied = r#"cat >/dev/null
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"","num_turns":1,"permission_denials":[{"tool_name":"Bash","tool_use_id":"t","tool_input":{}}],"usage":{"input_tokens":2,"output_tokens":1},"modelUsage":{}}'
"#;
    for (name, version, refusal, named) in [
        ("denied", "2.1.354", "asked for 1 tool permission(s)", false),
        ("old", "2.0.9", "spawn-time attestation of `claude`", true),
    ] {
        let rig = Rig::new(&format!("claude-{name}"), false);
        install_claude(&rig);
        let bin = rig.root.join("bin");
        let claude = format!(
            "#!/bin/sh\ncase \"${{1-}}\" in\n--version) echo '{version} (Claude Code)'; exit 0;;\n\
             auth) exit 0;;\nesac\n{denied}"
        );
        std::fs::write(bin.join("claude"), claude).expect("claude");
        let adapter = fake_acp("claude-agent-acp", "0.118.1");
        std::fs::write(bin.join("claude-agent-acp"), adapter).expect("the adapter");
        let source = WORKFLOW.replace("openai/gpt-5.2", "anthropic/claude-sonnet-5-5");
        std::fs::write(rig.root.join("work").join("claude.nika"), source).expect("workflow");
        let out = rig.nika(
            &["run", "claude.nika", "--access", "claude-code", "--json"],
            false,
        );
        let said = format!("{}\n{}", text(&out.stdout), text(&out.stderr));
        assert_eq!(out.status.code(), Some(1), "{name}: {said}");
        assert!(said.contains(refusal), "{name}: {said}");
        assert_eq!(
            said.contains("write `access: { via: claude-code, protocol: acp }`"),
            named,
            "{name}: {said}"
        );
    }
}

/// Doctor names the ACP route under the refused direct one by the same rule, on the seat's own
/// adapter, whatever seats are read before it; and a machine with no `codex` is told to install
/// it, never sent to a route that needs it too.
#[test]
fn doctor_names_the_acp_route_only_where_it_is_admitted() {
    let doctor = |name: &str, adapter: &str, product: bool| {
        let rig = Rig::new(&format!("doctor-{name}"), true);
        let bin = rig.root.join("bin");
        let unmeasured = FAKE_CODEX.replace("codex-cli 0.160.1", "codex-cli 0.175.0");
        std::fs::write(bin.join("codex"), unmeasured).expect("an unmeasured codex");
        std::fs::write(bin.join("codex-acp"), fake_acp("codex-acp", adapter)).expect("the adapter");
        if !product {
            std::fs::remove_file(bin.join("codex")).expect("no codex");
        }
        let out = rig.nika(&["doctor", "--json"], false);
        format!("{}\n{}", text(&out.stdout), text(&out.stderr))
    };
    for (version, admitted) in CODEX_ACP {
        let said = doctor(version, version, true);
        assert!(
            said.contains("refused: codex-cli 0.175 has no measured"),
            "{version}: {said}"
        );
        assert_eq!(said.contains(WRITE_ACP), admitted, "{version}: {said}");
        assert_eq!(
            said.contains(
                "give `infer:` tasks another access, or install a codex-cli minor the refusal \
                 names as measured"
            ),
            !admitted,
            "{version}: {said}"
        );
    }
    let said = doctor("no-product", "2.16.1", false);
    assert!(!said.contains(WRITE_ACP), "{said}");
    assert!(
        said.contains(
            "no `codex` on PATH: the ACP speaker is another program, and `infer:` does not ride it"
        ) && said.contains(
            "install Codex itself for `infer:` on this seat, or give those tasks another access"
        ),
        "{said}"
    );
}

/// #2577 · a Claude model pinned on Codex: the check read `run ready ✔`. It is not ready there,
/// and names the application that serves it when this machine has it. The way out it gives, a
/// model Codex serves, is ready and runs; the pinned run itself is not refused by the check's
/// verdict.
#[test]
fn a_model_of_another_vendor_is_not_ready_on_codex_and_the_remedy_runs() {
    let rig = Rig::new("foreign-model", true);
    let source = WORKFLOW.replace("openai/gpt-5.2", "anthropic/claude-sonnet-5-5");
    std::fs::write(rig.root.join("work").join("foreign.nika"), source).expect("workflow");
    let readiness = |seat: &str, model: &[&str]| {
        let mut args = vec!["check", "foreign.nika", "--json", "--access", seat];
        args.extend(model);
        let out = rig.nika(&args, false);
        let stdout = text(&out.stdout);
        let verdict: serde_json::Value = serde_json::from_str(&stdout)
            .unwrap_or_else(|e| panic!("{e}: {stdout}\n{}", text(&out.stderr)));
        (
            out.status.code(),
            verdict["verdicts"]["run_ready"].clone(),
            verdict["verdicts"]["blockers"].to_string(),
        )
    };
    let (code, ready, blockers) = readiness("codex", &[]);
    assert_eq!(ready, serde_json::json!(false), "{blockers}");
    assert_eq!(code, Some(0), "the file itself is clean");
    assert!(
        blockers.contains("this `model:` has no effect")
            && blockers.contains("`model: openai/<name>`")
            && !blockers.contains("claude-code"),
        "{blockers}"
    );
    let (_, ready, blockers) = readiness("codex", &["--model", "mistral/mistral-large-latest"]);
    assert_eq!(ready, serde_json::json!(false), "{blockers}");
    let (_, ready, blockers) = readiness("codex", &["--model", "openai/gpt-5.2"]);
    assert_eq!(ready, serde_json::json!(true), "{blockers}");
    for model in [&["--model", "openai/gpt-5.2"][..], &[]] {
        let mut args = vec!["run", "foreign.nika", "--access", "codex"];
        args.extend(model);
        let out = rig.nika(&args, false);
        let said = format!("{}\n{}", text(&out.stdout), text(&out.stderr));
        assert_eq!(out.status.code(), Some(0), "{model:?}: {said}");
        assert!(said.contains("seated-answer"), "{model:?}: {said}");
    }
    install_claude(&rig);
    let (_, ready, blockers) = readiness("codex", &[]);
    assert_eq!(ready, serde_json::json!(false), "{blockers}");
    assert!(
        blockers.contains("`claude-code` does (`--access claude-code`"),
        "{blockers}"
    );
    let (_, ready, blockers) = readiness("claude-code", &[]);
    assert_eq!(ready, serde_json::json!(true), "{blockers}");
}

/// A seat that needs no account (`opencode`) whose own model the task names. Its product answers
/// `--version`; its ACP speaker leaves at once, so a run that starts fails its task, recorded.
const FAKE_OPENCODE: &str = r#"#!/bin/sh
if [ "${1-}" = "--version" ]; then
    printf '%s\n' '2.4.4'
    exit 0
fi
printf '%s\n' invoked >> "$HOME/seat-invocations"
exit 1
"#;

const SEAT_MODEL: &str = "nika: seat-model
model: opencode/big-pickle
tasks:
  ask:
    agent:
      prompt: answer with one word
";

/// #2371 · a model named under a seat's own namespace (`opencode/big-pickle`) resolves on the
/// check's access rows. The run's clean gate judged it on API rows alone, refused, printed the
/// check that passed, and exited 0 with no run and no trace. The run now starts on the seat
/// (here it fails, its seat leaving at once), records a trace, and never exits 0 without one.
#[test]
fn a_seat_model_on_its_seat_runs_and_never_exits_zero_on_the_check_report() {
    let rig = Rig::new("seat-model", false);
    let fake = rig.root.join("bin").join("opencode");
    std::fs::write(&fake, FAKE_OPENCODE).expect("fake seat");
    let mut perm = std::fs::metadata(&fake).expect("meta").permissions();
    perm.set_mode(0o755);
    std::fs::set_permissions(&fake, perm).expect("chmod");
    std::fs::write(rig.root.join("work").join("seat.nika"), SEAT_MODEL).expect("workflow");
    let check = rig.nika(&["check", "seat.nika", "--access", "opencode"], false);
    assert_eq!(
        check.status.code(),
        Some(0),
        "the check passes on the seat\n{}",
        text(&check.stdout)
    );
    let run = rig.nika(
        &[
            "run",
            "seat.nika",
            "--access",
            "opencode",
            "--max-cost-usd",
            "0.01",
        ],
        false,
    );
    let stdout = text(&run.stdout);
    let stderr = text(&run.stderr);
    assert!(
        !stdout.contains("nika check ·"),
        "the run does not print a passing check as its refusal\nstdout: {stdout}\nstderr: {stderr}"
    );
    assert_eq!(
        run.status.code(),
        Some(1),
        "the run started on the seat and its task failed\nstdout: {stdout}\nstderr: {stderr}"
    );
    let traces = std::fs::read_dir(rig.root.join("work").join(".nika").join("traces"))
        .map(Iterator::count)
        .unwrap_or(0);
    assert_eq!(traces, 1, "the run is recorded\nstderr: {stderr}");
    let invoked =
        std::fs::read_to_string(rig.root.join("home").join("seat-invocations")).unwrap_or_default();
    assert!(
        invoked.lines().count() >= 1,
        "the seat was started\nstdout: {stdout}\nstderr: {stderr}"
    );
}

/// #2551 · the preview judges a seat's own model on the rows its plan was resolved on. It read the
/// API rows alone, so it refused, exit 2, a run that starts. It prints the plan, on both faces,
/// for the pinned seat and for the declared one, and still starts no seat and writes no trace.
#[test]
fn a_dry_run_judges_a_seat_model_on_the_route_the_run_would_take() {
    for (name, source, extra, model) in [
        (
            "seat-dry-pin",
            SEAT_MODEL,
            &["--access", "opencode"][..],
            "opencode/big-pickle",
        ),
        (
            "seat-dry-declared",
            DECLARED_SEAT_MODEL,
            &[][..],
            "opencode/deepseek-v4.1-flash-free",
        ),
    ] {
        let rig = Rig::new(name, false);
        let fake = rig.root.join("bin").join("opencode");
        std::fs::write(&fake, FAKE_OPENCODE).expect("fake seat");
        let mut perm = std::fs::metadata(&fake).expect("meta").permissions();
        perm.set_mode(0o755);
        std::fs::set_permissions(&fake, perm).expect("chmod");
        std::fs::write(rig.root.join("work").join("seat.nika"), source).expect("workflow");
        let mut args = vec!["run", "seat.nika", "--dry-run"];
        args.extend_from_slice(extra);
        let human = rig.nika(&args, false);
        let stdout = text(&human.stdout);
        let stderr = text(&human.stderr);
        assert_eq!(
            human.status.code(),
            Some(0),
            "{name}\nstdout: {stdout}\nstderr: {stderr}"
        );
        assert!(
            stdout.contains(&format!("access: {model} → opencode (harness")),
            "{name}: the lane the run takes\n{stdout}"
        );
        args.push("--json");
        let machine = rig.nika(&args, false);
        assert_eq!(
            machine.status.code(),
            Some(0),
            "{name}: {}",
            text(&machine.stderr)
        );
        let plan: serde_json::Value = serde_json::from_slice(&machine.stdout).expect("plan JSON");
        assert_eq!(plan["access"]["plans"][0]["model"], model, "{name}");
        assert_eq!(plan["access"]["plans"][0]["chosen"], "harness", "{name}");
        assert!(
            !rig.root.join("home").join("seat-invocations").exists(),
            "{name}: a preview starts no seat"
        );
        assert!(
            !rig.root.join("work").join(".nika").join("traces").exists(),
            "{name}: a preview records nothing"
        );
    }
}

/// #2371 · the negative half: the same seat-only model with its seat absent, or present on PATH
/// while `NIKA_HARNESS_HOSTS=off` keeps every host program absent. The run and its dry run exit
/// non-zero, start nothing and write no trace.
#[test]
fn a_seat_model_without_its_seat_starts_nothing_and_records_nothing() {
    let run: &[&str] = &[
        "run",
        "seat.nika",
        "--access",
        "opencode",
        "--max-cost-usd",
        "0.01",
    ];
    let dry: &[&str] = &["run", "seat.nika", "--access", "opencode", "--dry-run"];
    for (name, seat_on_path, hosts) in [
        ("seat-absent", false, "on"),
        ("seat-hosts-off", true, "off"),
    ] {
        let rig = Rig::new(name, false);
        if seat_on_path {
            let fake = rig.root.join("bin").join("opencode");
            std::fs::write(&fake, FAKE_OPENCODE).expect("fake seat");
            let mut perm = std::fs::metadata(&fake).expect("meta").permissions();
            perm.set_mode(0o755);
            std::fs::set_permissions(&fake, perm).expect("chmod");
        }
        std::fs::write(rig.root.join("work").join("seat.nika"), SEAT_MODEL).expect("workflow");
        for args in [run, dry] {
            let out = rig.nika_with(args, false, &[("NIKA_HARNESS_HOSTS", hosts)]);
            let stdout = text(&out.stdout);
            let stderr = text(&out.stderr);
            assert!(
                out.status.code().is_some_and(|code| code != 0),
                "{name} {args:?} refuses\nstdout: {stdout}\nstderr: {stderr}"
            );
            let traces = std::fs::read_dir(rig.root.join("work").join(".nika").join("traces"))
                .map(Iterator::count)
                .unwrap_or(0);
            assert_eq!(
                traces, 0,
                "{name} {args:?} records nothing\nstderr: {stderr}"
            );
            assert!(
                !rig.root.join("home").join("seat-invocations").exists(),
                "{name} {args:?} starts no seat"
            );
        }
    }
}

/// A rig whose `codex` answers `version` and is signed in, holding one `infer:` task on that seat
/// with `access` as its declared route.
fn versioned_rig(name: &str, version: &str, access: &str, body: &str) -> Rig {
    let rig = Rig::new(name, true);
    let codex = rig.root.join("bin").join("codex");
    let answered = FAKE_CODEX.replace("codex-cli 0.160.1", &format!("codex-cli {version}"));
    assert_ne!(answered, FAKE_CODEX, "the rig changes the version");
    std::fs::write(&codex, answered).expect("fake version");
    let source = format!(
        "nika: versioned\nmodel: openai/gpt-5.2\nrun:\n  access: {access}\npermits: {{}}\ntasks:\n  \
         answer:\n    infer: {{ prompt: say ok{body} }}\n"
    );
    std::fs::write(rig.root.join("work").join("versioned.nika"), source).expect("workflow");
    rig
}

/// #2493 · a `codex` whose version the direct one-shot refuses: check read `run ready ✔` and the
/// run refused before its prompt. Check now reads the version, is not run ready and names the
/// declaration that reaches the seat, which carries the check through; a field that session
/// refuses is named with it. A measured version stays ready, and no prompt is ever sent.
#[test]
fn check_reads_the_codex_version_the_direct_one_shot_refuses() {
    let check = |rig: &Rig| {
        let out = rig.nika_with(
            &["check", "versioned.nika", "--json"],
            false,
            &[("NIKA_HARNESS_HOSTS", "on")],
        );
        let stdout = text(&out.stdout);
        let verdict: serde_json::Value = serde_json::from_str(&stdout)
            .unwrap_or_else(|e| panic!("{e}: {stdout}\n{}", text(&out.stderr)));
        assert!(
            !rig.root.join("home").join("seat-invocations").exists(),
            "a check sends no prompt"
        );
        let layers = &verdict["verdicts"];
        let blockers = (layers["blockers"].as_array())
            .into_iter()
            .flatten()
            .filter_map(|line| line.as_str().map(str::to_owned))
            .collect::<Vec<_>>();
        (layers["run_ready"].clone(), blockers)
    };

    let native = "{ via: codex }";
    let refused = versioned_rig("codex-0999", "0.999.0", native, ", max_tokens: 400");
    let (ready, blockers) = check(&refused);
    assert_eq!(ready, serde_json::json!(false), "{blockers:?}");
    let [line] = blockers.as_slice() else {
        panic!("one blocker: {blockers:?}");
    };
    for words in [
        "`answer` is an infer: on `codex`'s direct one-shot",
        "NIKA-INFER-001",
        "codex-cli 0.999 has no measured",
        "declare `run.access: { via: codex, protocol: acp }`, without `max_tokens`",
    ] {
        assert!(line.contains(words), "{words}: {line}");
    }

    let acp = "{ via: codex, protocol: acp }";
    for (name, version, access) in [
        ("codex-0999-acp", "0.999.0", acp),
        ("codex-0162", "0.162.1", native),
    ] {
        let (ready, blockers) = check(&versioned_rig(name, version, access, ""));
        assert_eq!(ready, serde_json::json!(true), "{name}: {blockers:?}");
        assert!(blockers.is_empty(), "{name}: {blockers:?}");
    }
}

const SEATED_CHILD: &str = "nika: ask-codex\nmodel: openai/gpt-5.2\nrun:\n  access: { via: codex, protocol: acp }\ntasks:\n  answer:\n    agent: { prompt: \"say ok\", max_tokens_total: 2000 }\n";

/// A machine whose Codex is installed and signed out, holding `SEATED_CHILD` as `child.nika`.
fn signed_out_rig(name: &str) -> Rig {
    let rig = Rig::new(name, true);
    let signed_out = FAKE_CODEX.replace(
        "\"${2-}\" = status ]; then\n    exit 0",
        "\"${2-}\" = status ]; then\n    exit 1",
    );
    assert_ne!(signed_out, FAKE_CODEX, "the shim now answers signed out");
    for bin in ["codex", "codex-acp"] {
        std::fs::write(rig.root.join("bin").join(bin), &signed_out).expect("fake body");
    }
    rig.write("child.nika", SEATED_CHILD);
    rig
}

fn codex_sign_in() -> serde_json::Value {
    serde_json::json!([{ "kind": "sign_in", "seat": "codex", "command": "codex login" }])
}

/// #2424 · a child of the main path on a signed-out seat stops the run before its first task, on
/// every lane and in the preview: the exit and the code of an access refusal, the child, the
/// seat's own sign-in as a step an agent hands on, and nothing sent, recorded or spent.
#[test]
fn a_signed_out_child_of_the_main_path_stops_the_run_before_it_starts() {
    let rig = signed_out_rig("child-stops");
    rig.write(
        "main.nika",
        "nika: main\npermits: { tools: [\"nika:date\"] }\ntasks:\n  stamp:\n    invoke: { tool: \"nika:date\", args: { op: now } }\n  ask:\n    after: { stamp: success }\n    invoke: { workflow: \"./child.nika\" }\n",
    );
    let check = json_object(&text(
        &rig.nika(&["check", "--json", "main.nika"], false).stdout,
    ));
    assert_eq!(check["verdicts"]["run_ready"], false, "{check:#}");
    assert_eq!(check["verdicts"]["actions"], codex_sign_in(), "{check:#}");
    for (lane, machine) in [
        (&["run", "main.nika"][..], false),
        (&["run", "main.nika", "--json"][..], true),
        (&["run", "main.nika", "--output", "json"][..], true),
        (&["run", "main.nika", "--dry-run"][..], false),
        (&["run", "main.nika", "--dry-run", "--json"][..], true),
    ] {
        let out = rig.nika(lane, false);
        let (stdout, stderr) = (text(&out.stdout), text(&out.stderr));
        assert_eq!(out.status.code(), Some(3), "{lane:?}\n{stdout}\n{stderr}");
        for word in [
            "NIKA-1800",
            "child `child.nika`",
            "sign in: `codex login`",
            "nothing was spent",
        ] {
            assert!(stderr.contains(word), "{lane:?} says {word}: {stderr}");
        }
        assert!(
            !stdout.contains("task_started") && !stdout.contains("stamp"),
            "{stdout}"
        );
        if machine {
            let refusal = json_object(&stdout);
            assert_eq!(refusal["error"]["code"], "NIKA-1800", "{lane:?}: {refusal}");
            assert_eq!(
                refusal["error"]["actions"],
                codex_sign_in(),
                "{lane:?}: {refusal}"
            );
        }
    }
    assert!(
        !rig.root.join("work/.nika/traces").exists(),
        "no run was recorded"
    );
    assert!(
        !rig.root.join("home/seat-invocations").exists(),
        "the seat is never asked"
    );
}

/// #2424 · a fallback child warns and the run goes on, whether an edge or a `when:` on a status
/// makes it one: said by the check, the preview, the run's stderr and the stream's first frame.
#[test]
fn a_signed_out_fallback_child_warns_and_the_run_goes_on() {
    let rig = signed_out_rig("child-warns");
    for (name, rescue) in [
        ("edge.nika", "    after: { first: failure }\n"),
        (
            "status.nika",
            "    with: { s: \"${{ tasks.first.status }}\" }\n    when: ${{ with.s == 'failure' }}\n",
        ),
    ] {
        rig.write(
            name,
            &format!("nika: fallback\npermits: {{ tools: [\"nika:date\"] }}\ntasks:\n  first:\n    invoke: {{ tool: \"nika:date\", args: {{ op: now }} }}\n  rescue:\n{rescue}    invoke: {{ workflow: \"./child.nika\" }}\n"),
        );
        let check = json_object(&text(&rig.nika(&["check", "--json", name], false).stdout));
        let verdicts = &check["verdicts"];
        assert_eq!(verdicts["run_ready"], true, "{name}: {verdicts}");
        assert_eq!(verdicts["actions"], codex_sign_in(), "{name}: {verdicts}");
        assert_eq!(
            verdicts["warnings"].as_array().map(Vec::len),
            Some(1),
            "{verdicts}"
        );

        let run = rig.nika(&["run", name], false);
        assert_eq!(run.status.code(), Some(0), "{name}: {}", text(&run.stderr));
        let dry = rig.nika(&["run", name, "--dry-run"], false);
        assert_eq!(dry.status.code(), Some(0), "{name}: {}", text(&dry.stderr));
        for said in [text(&run.stderr), text(&dry.stdout)] {
            assert!(
                said.contains("access: child `child.nika`") && said.contains("`codex login`"),
                "{name}: {said}"
            );
        }
        let dry = json_object(&text(
            &rig.nika(&["run", name, "--dry-run", "--json"], false)
                .stdout,
        ));
        assert_eq!(
            dry["access_children"]["warnings"], verdicts["warnings"],
            "{dry:#}"
        );
        assert_eq!(
            dry["access_children"]["actions"],
            codex_sign_in(),
            "{dry:#}"
        );

        let stream = text(&rig.nika(&["run", name, "--json"], false).stdout);
        let first = stream.lines().next().expect("a first frame");
        assert!(first.contains("\"kind\":\"workflow_started\""), "{first}");
        let fields = frame_fields(&stream, "workflow_started");
        let told = field(&fields, "access_children").and_then(serde_json::Value::as_str);
        let told: serde_json::Value =
            serde_json::from_str(told.expect("the first frame says it")).expect("one JSON text");
        assert_eq!(told["warnings"], verdicts["warnings"], "{told}");
        assert_eq!(told["actions"], codex_sign_in(), "{told}");
    }
    assert!(
        !rig.root.join("home/seat-invocations").exists(),
        "the seat is never asked"
    );
}

/// #2424 · a child one input picks stops only the runs that pick it: the check cannot tell and
/// says it, and a run that chose the other way is never refused for a seat it does not use.
#[test]
fn a_run_whose_inputs_rule_the_child_out_is_not_stopped_by_its_seat() {
    let rig = signed_out_rig("child-picked");
    rig.write(
        "pick.nika",
        "nika: pick\ninputs:\n  seat: { type: string, required: false, default: none }\npermits: { tools: [\"nika:date\"] }\ntasks:\n  stamp:\n    invoke: { tool: \"nika:date\", args: { op: now } }\n  ask:\n    when: ${{ inputs.seat == 'codex' }}\n    invoke: { workflow: \"./child.nika\" }\n",
    );
    let check = json_object(&text(
        &rig.nika(&["check", "--json", "pick.nika"], false).stdout,
    ));
    assert_eq!(check["verdicts"]["run_ready"], false, "{check:#}");
    let other = rig.nika(&["run", "pick.nika"], false);
    assert_eq!(other.status.code(), Some(0), "{}", text(&other.stderr));
    assert!(
        !text(&other.stderr).contains("child.nika"),
        "{}",
        text(&other.stderr)
    );
    let picked = rig.nika(&["run", "pick.nika", "--var", "seat=codex"], false);
    assert_eq!(picked.status.code(), Some(3), "{}", text(&picked.stderr));
}

/// The seat's model named under the seat's own prefix, the route DECLARED in the file (#2450):
/// no `--access`, an ACP protocol and no fallback, as `nika doctor --seats` lists the model.
const DECLARED_SEAT_MODEL: &str = "nika: declared-seat
model: opencode/deepseek-v4.1-flash-free
run:
  access: { via: opencode, protocol: acp, fallback: none }
permits: {}
tasks:
  say:
    agent:
      prompt: answer with one word
      max_tokens_total: 4000
";

/// #2450 · a file `nika check` calls run ready never ends a run with the check's report and
/// exit 0. On the human face and on both machine faces the run starts on the declared seat and
/// records its trace (the fake seat leaves at once, so its task fails), or it is refused: never
/// an exit 0 with nothing run and no trace.
#[test]
fn a_declared_seat_route_never_exits_zero_without_a_run() {
    for (name, extra) in [
        ("declared-human", &[][..]),
        ("declared-json", &["--json"][..]),
        ("declared-output", &["--output", "json"][..]),
    ] {
        let rig = Rig::new(name, false);
        let fake = rig.root.join("bin").join("opencode");
        std::fs::write(&fake, FAKE_OPENCODE).expect("fake seat");
        let mut perm = std::fs::metadata(&fake).expect("meta").permissions();
        perm.set_mode(0o755);
        std::fs::set_permissions(&fake, perm).expect("chmod");
        std::fs::write(rig.root.join("work").join("seat.nika"), DECLARED_SEAT_MODEL)
            .expect("workflow");
        let mut args = vec!["run", "seat.nika"];
        args.extend_from_slice(extra);
        let run = rig.nika(&args, false);
        let stdout = text(&run.stdout);
        let stderr = text(&run.stderr);
        let traces = std::fs::read_dir(rig.root.join("work").join(".nika").join("traces"))
            .map(Iterator::count)
            .unwrap_or(0);
        assert_ne!(
            run.status.code(),
            Some(0),
            "{name}: the fake seat fails its task, so no exit 0\nstdout: {stdout}\nstderr: \
             {stderr}"
        );
        assert!(
            !stdout.starts_with("nika check ·"),
            "{name}: a run never prints the check report as its verdict\nstdout: {stdout}"
        );
        assert!(
            traces == 1 || !stderr.trim().is_empty() || stdout.contains("\"error\""),
            "{name}: either the run is recorded or its refusal is said\nstdout: {stdout}\n\
             stderr: {stderr}"
        );
    }
}
