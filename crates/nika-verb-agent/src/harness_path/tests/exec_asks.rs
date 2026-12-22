// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A command the grants can judge and do not cover is refused, with what the agent may do
//! instead, and the run goes on: no pause, no operator answer spent. The agent is told its
//! boundary before its first prompt, and the run's witness carries that text word for word.

use super::*;

/// A command ask whose reply records the verdict: argv when `command` is not empty, prose
/// otherwise.
fn command(
    question: &str,
    argv: &[&str],
    verdicts: Arc<Mutex<Vec<PermissionDecision>>>,
) -> HarnessEvent {
    HarnessEvent::PermissionAsked {
        question: question.to_owned(),
        reply: PermissionReply::new(Box::new(move |d| {
            verdicts.lock().expect("verdict lock").push(d);
        })),
        kind: Some("execute".to_owned()),
        locations: Vec::new(),
        command: argv.iter().map(|word| (*word).to_owned()).collect(),
        url: None,
        search: None,
        command_prose: None,
    }
}

fn research_permits() -> nika_schema::types::Permits {
    let mut p = nika_schema::types::Permits::new();
    p.fs = Some(nika_schema::types::FsPermits::new(
        Vec::new(),
        vec!["./out/**".to_owned()],
    ));
    p.net = Some(nika_schema::types::NetPermits::new(vec![
        "*".to_owned(),
        "eur-lex.europa.eu".to_owned(),
    ]));
    p
}

/// The research brief's two curls, as Fable 5.2 asked them on 2026-12-19 (a command in prose)
/// and as an argv: each is refused with the alternatives, the run completes, and an operator's
/// bound answer is neither consulted nor spent.
#[tokio::test]
async fn a_command_outside_the_grants_is_refused_with_its_alternatives_and_the_run_goes_on() {
    let verdicts = Arc::new(Mutex::new(Vec::new()));
    let tape = vec![
        command(
            "mkdir -p /tmp/batt_research/dl && curl -sS -L https://eur-lex.europa.eu/",
            &[],
            Arc::clone(&verdicts),
        ),
        command(
            "curl",
            &["curl", "-sL", "https://eur-lex.europa.eu/"],
            Arc::clone(&verdicts),
        ),
        completed("brief"),
    ];
    let mut input = AgentInput::new("brief");
    input.permits = Some(research_permits());
    input.gate_answer = Some(crate::GateAnswer::to_any_ask(true));
    let observer = VecObserver::default();
    run_on_harness(&seat_with(tape), input, &observer)
        .await
        .expect("a refused command never pauses the run");
    assert_eq!(
        verdicts.lock().expect("verdict lock").as_slice(),
        &[PermissionDecision::Deny, PermissionDecision::Deny]
    );
    let events = observer.0.lock().expect("observer lock");
    let refused: Vec<(&str, &str, &str)> = (events.iter())
        .filter_map(|e| match e {
            AgentEvent::PermissionJudged {
                plane,
                decision,
                why,
                ..
            } if *plane == "exec" => Some((*plane, *decision, why.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(refused.len(), 2, "{refused:?}");
    for (_, decision, why) in &refused {
        assert_eq!(*decision, "deny");
        assert!(
            why.contains("a workflow task (`nika:exec`) runs it under the permits")
                && why.contains(
                    "it may write `./out/**`; reach on the web a web search, and pages from \
                     these hosts only: `eur-lex.europa.eu`"
                ),
            "{why}"
        );
    }
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, AgentEvent::GateAnswerSpent)),
        "no operator answer is spent on a refused command"
    );
}

/// A write that names no path is refused, never paused: no grant can judge it.
#[tokio::test]
async fn a_write_naming_no_path_is_refused() {
    let verdicts = Arc::new(Mutex::new(Vec::new()));
    let unplaced = HarnessEvent::PermissionAsked {
        question: "Write a file".to_owned(),
        reply: PermissionReply::new(Box::new({
            let verdicts = Arc::clone(&verdicts);
            move |d| verdicts.lock().expect("verdict lock").push(d)
        })),
        kind: Some("edit".to_owned()),
        locations: Vec::new(),
        command: Vec::new(),
        url: None,
        search: None,
        command_prose: None,
    };
    let mut input = AgentInput::new("brief");
    input.permits = Some(research_permits());
    let observer = VecObserver::default();
    run_on_harness(
        &seat_with(vec![unplaced, completed("done")]),
        input,
        &observer,
    )
    .await
    .expect("a refused ask never pauses the run");
    assert_eq!(
        verdicts.lock().expect("verdict lock").as_slice(),
        &[PermissionDecision::Deny]
    );
}

/// The agent is told its boundary before its first prompt, from the permits alone, and the
/// session's confinement witness carries that text word for word; a workflow with no `permits:`
/// sends the prompt as written.
#[tokio::test]
async fn the_agent_is_told_its_boundary_and_the_witness_says_so() {
    let backend = Arc::new(RecordingBackend(Mutex::new(Vec::new())));
    let seat = HarnessSeat::new(backend.clone(), "/work/project");
    let mut input = AgentInput::new("Write the brief.");
    input.permits = Some(research_permits());
    run_on_harness(&seat, input, &crate::NoopObserver)
        .await
        .expect("completes");
    run_on_harness(&seat, AgentInput::new("go"), &crate::NoopObserver)
        .await
        .expect("completes");
    let requests = backend.0.lock().expect("requests");
    let told = nika_cap::seat_preamble(&research_permits());
    assert_eq!(requests[0].prompt, format!("{told}\n\nWrite the brief."));
    assert_eq!(
        requests[1].prompt, "go",
        "no permits: the prompt as written"
    );
    let witness =
        confinement_witness_told(Some("default"), true, "unasked".to_owned(), Some(&told));
    let AgentEvent::PermissionJudged { why, .. } = witness else {
        panic!("a witness");
    };
    assert_eq!(
        why,
        format!("unasked Told to the agent before its first prompt: «{told}»")
    );
}

/// A program shaped like a key is refused at once, before anything else, even beside a fact no
/// grant can judge: the harness is told no, the run goes on, and no frame shows the program.
#[tokio::test]
async fn a_program_shaped_like_a_key_is_refused_at_once() {
    const KEY: &str = "sk-live-7f3a91c2d4e5f6a7";
    let verdicts = Arc::new(Mutex::new(Vec::new()));
    let reply_verdicts = Arc::clone(&verdicts);
    let tape = vec![
        HarnessEvent::EscalationAsked {
            question: "Bash · execute".to_owned(),
            reply: PermissionReply::new(Box::new(move |d| {
                reply_verdicts.lock().expect("verdict lock").push(d);
            })),
            kind: Some("execute".to_owned()),
            command: Vec::new(),
            command_prose: Some(format!("{KEY} --run")),
            url: None,
            locations: Vec::new(),
            escalation: nika_kernel::ai::harness::HarnessEscalation::new()
                .with_unverifiable("names more than one tool (Bash · Read)"),
        },
        completed("done"),
    ];
    let mut input = AgentInput::new("try");
    input.permits = Some(research_permits());
    let observer = VecObserver::default();
    run_on_harness(&seat_with(tape), input, &observer)
        .await
        .expect("a refused ask never pauses the run");
    assert_eq!(
        verdicts.lock().expect("verdict lock").as_slice(),
        &[PermissionDecision::Deny]
    );
    let events = observer.0.lock().expect("observer lock");
    let judged: Vec<String> = (events.iter())
        .filter_map(|e| match e {
            AgentEvent::PermissionJudged {
                gate,
                decision,
                why,
                ..
            } => Some(format!("{gate} | {decision} | {why}")),
            _ => None,
        })
        .collect();
    assert_eq!(judged.len(), 1, "{judged:?}");
    assert!(
        judged[0].contains("| deny |") && !judged[0].contains(KEY),
        "{judged:?}"
    );
}

/// One of the harness's own MCP calls pauses, its question naming the server and tool; asked as
/// another kind than an `execute`, it is refused; an ask naming more files than can be shown
/// whole is refused, never shown in part.
#[tokio::test]
async fn an_mcp_approval_pauses_and_too_many_targets_are_refused() {
    let verdicts = Arc::new(Mutex::new(Vec::new()));
    let reply_verdicts = Arc::clone(&verdicts);
    let tape = vec![
        HarnessEvent::EscalationAsked {
            question: "no tool named · execute".to_owned(),
            reply: PermissionReply::new(Box::new(move |d| {
                reply_verdicts.lock().expect("verdict lock").push(d);
            })),
            kind: Some("execute".to_owned()),
            command: Vec::new(),
            command_prose: None,
            url: None,
            locations: Vec::new(),
            escalation: nika_kernel::ai::harness::HarnessEscalation::new()
                .with_mcp("server `web`, tool `fetch`"),
        },
        completed("never reached"),
    ];
    let err = run_on_harness(
        &seat_with(tape),
        {
            let mut input = AgentInput::new("try");
            input.permits = Some(research_permits());
            input
        },
        &VecObserver::default(),
    )
    .await
    .expect_err("an MCP approval pauses the run");
    let VerbAgentError::HarnessGate { question, .. } = &err else {
        panic!("{err:?}");
    };
    assert_eq!(
        question,
        "no tool named · execute: the harness's own MCP call server `web`, tool `fetch` · one call, \
             its arguments not known to Nika"
    );
    let other = Arc::new(Mutex::new(Vec::new()));
    let reply_other = Arc::clone(&other);
    let tape = vec![
        HarnessEvent::EscalationAsked {
            question: "mcp__web__fetch · a kind Nika does not know".to_owned(),
            reply: PermissionReply::new(Box::new(move |d| {
                reply_other.lock().expect("verdict lock").push(d);
            })),
            kind: Some("other".to_owned()),
            command: Vec::new(),
            command_prose: None,
            url: None,
            locations: Vec::new(),
            escalation: nika_kernel::ai::harness::HarnessEscalation::new()
                .with_mcp("tool `mcp__web__fetch`"),
        },
        completed("done"),
    ];
    run_on_harness(
        &seat_with(tape),
        AgentInput::new("try"),
        &VecObserver::default(),
    )
    .await
    .expect("an MCP call asked as another kind is refused, and the run goes on");
    assert_eq!(
        other.lock().expect("verdict lock").as_slice(),
        &[PermissionDecision::Deny]
    );
    let crowd: Vec<String> = (0..9).map(|n| format!("/elsewhere/{n}.md")).collect();
    let verdicts = Arc::new(Mutex::new(Vec::new()));
    let reply_verdicts = Arc::clone(&verdicts);
    let tape = vec![
        HarnessEvent::PermissionAsked {
            question: "Edit · edit".to_owned(),
            reply: PermissionReply::new(Box::new(move |d| {
                reply_verdicts.lock().expect("verdict lock").push(d);
            })),
            kind: Some("edit".to_owned()),
            locations: crowd,
            command: Vec::new(),
            url: None,
            search: None,
            command_prose: None,
        },
        completed("done"),
    ];
    run_on_harness(
        &seat_with(tape),
        AgentInput::new("try"),
        &VecObserver::default(),
    )
    .await
    .expect("too many targets refuse the ask, and the run goes on");
    assert_eq!(
        verdicts.lock().expect("verdict lock").as_slice(),
        &[PermissionDecision::Deny]
    );
}
