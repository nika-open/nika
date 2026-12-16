// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! An explicit reasoning effort is forwarded exactly or refused — never
//! dropped. A direct one-shot whose CLI takes an effort flag carries it
//! (`codex exec -c model_reasoning_effort=<level>`, #2372) and records the
//! flag and value it sent; one whose CLI takes none refuses BEFORE the seat
//! is spawned (the authoring loss the access audit named:
//! `InferRequest.reasoning_effort` used to vanish here).

// The scripted seats are shell scripts: unix only, declared under plain
// `cfg(test)` so the production-file filter reads this module as a test.
#![cfg(unix)]

use nika_kernel::ai::provider::{InferRequest, Message, ProviderInferDyn, ReasoningEffort, Role};

use super::tests::{scripted_codex, scripted_codex_with};
use super::*;

/// A scripted `codex` that leaves a marker for every prompt it receives,
/// then answers one plain turn — the witness that a prompt reached it.
fn marking_codex(marker: &Path) -> (tempfile::TempDir, PathBuf) {
    let item = serde_json::json!({"type":"item.completed", "item":{
        "id":"m", "type":"agent_message", "text":"the answer"}})
    .to_string();
    scripted_codex(&format!(
        "printf x >> '{}'\ncat >/dev/null\nprintf '%s\n' '{{\"type\":\"turn.started\"}}'\n\
         printf '%s\n' '{item}'\nprintf '%s\n' '{{\"type\":\"turn.completed\",\"usage\":\
         {{\"input_tokens\":1,\"output_tokens\":1}}}}'\n",
        marker.display()
    ))
}

fn seat(bin: PathBuf) -> InferGradeSeat {
    meet_with_adapter(
        "codex",
        StructuredOutputGrade::JsonSchema,
        Adapter::Codex(CodexExec::with_command(bin)),
    )
    .expect("scripted seat")
}

/// A scripted `codex` that records the arguments of every prompt call, one per line, then
/// answers one plain turn.
fn recording_codex(args: &Path) -> (tempfile::TempDir, PathBuf) {
    let item = serde_json::json!({"type":"item.completed", "item":{
        "id":"m", "type":"agent_message", "text":"the answer"}})
    .to_string();
    let started = r#"{"type":"turn.started"}"#;
    let completed = r#"{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}"#;
    // The measured catalog minor (0.174), the first codex-cli measured to take the effort key.
    let prelude = super::catalog_tests::catalog_minor(
        "false",
        &super::catalog_tests::ships(),
        super::catalog_tests::EFFECTIVE_IS_THE_FILE,
    );
    scripted_codex_with(
        &prelude,
        &format!(
            "for arg in \"$@\"; do printf '%s\\n' \"$arg\" >> '{}'; done\ncat >/dev/null\n\
             printf '%s\\n' '{started}'\nprintf '%s\\n' '{item}'\nprintf '%s\\n' '{completed}'\n",
            args.display()
        ),
    )
}

/// The `-c` override a recorded call carried for the effort, if any.
fn effort_override(args: &Path) -> Option<String> {
    let recorded = std::fs::read_to_string(args).expect("the seat was called");
    let lines: Vec<&str> = recorded.lines().collect();
    lines
        .windows(2)
        .find(|pair| pair[0] == "-c" && pair[1].starts_with("model_reasoning_effort="))
        .map(|pair| pair[1].to_owned())
}

#[tokio::test]
async fn an_explicit_authoring_effort_rides_the_native_seat() {
    let room = tempfile::tempdir().expect("tempdir");
    let args = room.path().join("args");
    let (_dir, bin) = recording_codex(&args);
    let backend = crate::authoring::HarnessAuthoring::with_test_seat("codex", seat(bin));
    let mut request = InferRequest::new(
        "codex/default",
        vec![Message::text(Role::User, "MECHANICS ONLY")],
    );
    request.reasoning_effort = Some(ReasoningEffort::High);
    let response = backend
        .infer(request)
        .await
        .expect("the native seat carries the effort");
    assert!(format!("{:?}", response.content).contains("the answer"));
    assert_eq!(
        effort_override(&args).as_deref(),
        Some("model_reasoning_effort=\"high\"")
    );
}

#[tokio::test]
async fn without_an_effort_the_native_seat_still_answers() {
    let room = tempfile::tempdir().expect("tempdir");
    let marker = room.path().join("prompts");
    let (_dir, bin) = marking_codex(&marker);
    let backend = crate::authoring::HarnessAuthoring::with_test_seat("codex", seat(bin));
    let response = backend
        .infer(InferRequest::new(
            "codex/default",
            vec![Message::text(Role::User, "MECHANICS ONLY")],
        ))
        .await
        .expect("an effort-free request keeps the native contract");
    assert!(format!("{:?}", response.content).contains("the answer"));
    assert_eq!(
        std::fs::read_to_string(&marker).expect("one prompt"),
        "x",
        "exactly one prompt reached the seat"
    );
}

/// #2372 · the run path carries the effort and records what it sent: the config key and the
/// level, exactly as asked.
#[tokio::test]
async fn a_direct_codex_seat_carries_and_records_the_effort() {
    let room = tempfile::tempdir().expect("tempdir");
    let args = room.path().join("args");
    let (_dir, bin) = recording_codex(&args);
    let outcome = seat(bin)
        .run(HarnessInferRequest::new("hi", "openai/gpt-a").with_effort(Some("xhigh".into())))
        .await
        .expect("the effort rides the one-shot");
    // A TOML string: the value `-c` reads can only be the level.
    assert_eq!(
        effort_override(&args).as_deref(),
        Some("model_reasoning_effort=\"xhigh\"")
    );
    assert_eq!(
        (
            outcome.effort_option.as_deref(),
            outcome.transmitted_effort.as_deref()
        ),
        (Some("model_reasoning_effort"), Some("xhigh"))
    );
}

/// A value that is not one level word never reaches the command line, and a one-shot whose
/// CLI takes no effort flag (`grok -p`) refuses an effort: neither spawns the seat.
#[tokio::test]
async fn an_effort_no_flag_can_carry_is_refused_before_the_seat_runs() {
    let room = tempfile::tempdir().expect("tempdir");
    let marker = room.path().join("prompts");
    let (_dir, bin) = marking_codex(&marker);
    for effort in [
        "high; rm -rf",
        "HIGH",
        "High",
        "true",
        "inf",
        "nan",
        "ultra",
        "",
    ] {
        let err = seat(bin.clone())
            .run(HarnessInferRequest::new("hi", "openai/gpt-5.5").with_effort(Some(effort.into())))
            .await
            .expect_err("not a level word");
        assert!(err.to_string().contains("nothing was sent"), "{err}");
    }
    assert!(!marker.exists(), "zero prompts");
    let grok = meet_with_adapter(
        "grok-build",
        StructuredOutputGrade::Text,
        Adapter::OneShot(crate::oneshot::OneShotExec::with_command(
            crate::oneshot::Cli::Grok,
            room.path().join("grok-never-spawned"),
        )),
    )
    .expect("scripted seat");
    let err = grok
        .run(HarnessInferRequest::new("hi", "xai/grok-4.7").with_effort(Some("low".into())))
        .await
        .expect_err("grok -p carries no effort flag");
    assert!(
        err.to_string().contains("`low`") && err.to_string().contains("no effort flag"),
        "{err}"
    );
}

/// #2372 · a codex-cli older than the first version measured to take the effort key refuses the
/// effort at its spawn-time attestation: no prompt reaches it.
#[tokio::test]
async fn an_effort_on_a_codex_older_than_measured_is_refused_before_the_prompt() {
    let room = tempfile::tempdir().expect("tempdir");
    let marker = room.path().join("prompts");
    let (_dir, bin) = marking_codex(&marker);
    let err = seat(bin)
        .run(HarnessInferRequest::new("hi", "openai/gpt-5.5").with_effort(Some("high".into())))
        .await
        .expect_err("0.160 was not measured to take the effort key");
    let text = err.to_string();
    assert!(
        text.contains("answered 0.160.0, older than 0.174.0")
            && text.contains("`model_reasoning_effort`")
            && text.contains("nothing was sent"),
        "{text}"
    );
    assert!(!marker.exists(), "zero prompts");
}
