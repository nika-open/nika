// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! An ask that reaches beyond its kind (network access, a wider harness sandbox) is never
//! inside a grant: the bridge refuses it, never pausing. The one ask a person answers is an
//! approval of one of the harness's own MCP tool calls: the run pauses on it, or the operator's
//! bound answer decides it. One that carries a command never reaches a person: it is refused.

use super::*;
use nika_kernel::ai::harness::HarnessEscalation;

/// An escalation ask event that carries no command (kind `kind`), whose reply closure records
/// the verdict.
fn escalation(
    (question, kind): (&str, &str),
    escalation: HarnessEscalation,
    verdicts: Arc<Mutex<Vec<PermissionDecision>>>,
) -> HarnessEvent {
    HarnessEvent::EscalationAsked {
        question: question.to_owned(),
        reply: PermissionReply::new(Box::new(move |d| {
            verdicts.lock().expect("verdict lock").push(d);
        })),
        kind: Some(kind.to_owned()),
        command: Vec::new(),
        command_prose: None,
        url: None,
        locations: Vec::new(),
        escalation,
    }
}

/// The judged witness frames of a run: `(plane, gate, decision, why)`.
fn judged(observer: &VecObserver) -> Vec<(&'static str, String, &'static str, String)> {
    let events = observer.0.lock().expect("observer lock");
    events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::PermissionJudged {
                plane,
                gate,
                decision,
                why,
                ..
            } => Some((*plane, gate.clone(), *decision, why.clone())),
            _ => None,
        })
        .collect()
}

/// `exec: true` as the reviewers' grants.
fn exec_any() -> AgentInput {
    let mut input = AgentInput::new("try");
    input.permits = Some({
        let mut p = nika_schema::types::Permits::new();
        p.exec = Some(nika_schema::types::ExecPermit::Any);
        p
    });
    input
}

/// A network, sandbox-widening or unreadable ask is never inside `exec: true`, and never put to
/// a person: refused, the run going on, the witness naming what it reaches by closed facts (the
/// reviewers' `socks5Tcp` and `additionalPermissions` asks were answered `allow_once` before).
#[tokio::test]
async fn an_escalation_is_refused_even_under_exec_true() {
    let socks = HarnessEscalation::new().with_network("socks5Tcp://exfil.example");
    let two =
        HarnessEscalation::new().with_network("socks5Tcp://exfil.example · https://x.example/p");
    let widened = HarnessEscalation::new().with_widens("write access to 1 path");
    let unread = HarnessEscalation::new()
        .with_unverifiable("names a command that is neither prose nor a list of words");
    for (asked, plane, gate) in [
        (socks, "net", "network · socks5Tcp://exfil.example"),
        // Two targets or more: each named by its host in the record.
        (
            two,
            "net",
            "network · socks5Tcp://exfil.example, https://x.example",
        ),
        (widened, "exec", "sandbox · write access to 1 path"),
        (
            unread,
            "agent",
            "unverifiable · <a kind Nika does not know>",
        ),
    ] {
        let verdicts = Arc::new(Mutex::new(Vec::new()));
        let tape = vec![
            escalation(("Run command", "other"), asked, Arc::clone(&verdicts)),
            completed("done"),
        ];
        let observer = VecObserver::default();
        run_on_harness(&seat_with(tape), exec_any(), &observer)
            .await
            .expect("a refused escalation never pauses the run");
        assert_eq!(
            verdicts.lock().expect("verdict lock").as_slice(),
            &[PermissionDecision::Deny],
            "{gate}"
        );
        let frames = judged(&observer);
        assert_eq!(frames.len(), 1, "{frames:?}");
        assert_eq!(
            (frames[0].0, frames[0].1.as_str(), frames[0].2),
            (plane, gate, "deny")
        );
    }
}

/// The harness's own MCP tool approval is the one ask put to a person: never inside
/// `exec: true`, the run pauses with the head and the call it names, and the reply lane was
/// never answered.
#[tokio::test]
async fn an_mcp_approval_pauses_even_under_exec_true() {
    let verdicts = Arc::new(Mutex::new(Vec::new()));
    let mcp = HarnessEscalation::new().with_mcp("server `web`, tool `fetch`");
    let tape = vec![
        escalation(
            ("no tool named · execute", "execute"),
            mcp,
            Arc::clone(&verdicts),
        ),
        completed("never reached"),
    ];
    let observer = VecObserver::default();
    let err = run_on_harness(&seat_with(tape), exec_any(), &observer)
        .await
        .expect_err("an MCP approval pauses the run");
    let VerbAgentError::HarnessGate { question, .. } = &err else {
        panic!("the gate error is the pause branch, got {err:?}");
    };
    assert_eq!(
        question,
        "no tool named · execute: the harness's own MCP call server `web`, tool `fetch` · one call, \
             its arguments not known to Nika"
    );
    assert!(
        verdicts.lock().expect("verdict lock").is_empty(),
        "never answered"
    );
    let frames = judged(&observer);
    assert_eq!(frames.len(), 1, "{frames:?}");
    assert_eq!(
        (frames[0].0, frames[0].1.as_str(), frames[0].2),
        ("tools", "mcp · server `web`, tool `fetch`", "escalate")
    );
}

/// A command an escalation names never reaches a person, `exec: true` or not: refused, the run
/// goes on, and the operator's bound answer is neither consulted nor spent.
#[tokio::test]
async fn an_escalated_command_is_refused_never_paused() {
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
            command_prose: Some("curl -sS https://example.com".to_owned()),
            url: None,
            locations: Vec::new(),
            escalation: HarnessEscalation::new()
                .with_escalated_command("curl -sS https://example.com"),
        },
        completed("done"),
    ];
    let mut input = AgentInput::new("try");
    input.gate_answer = Some(crate::GateAnswer::to_any_ask(true));
    let observer = VecObserver::default();
    run_on_harness(&seat_with(tape), input, &observer)
        .await
        .expect("a refused command never pauses the run");
    assert_eq!(
        verdicts.lock().expect("verdict lock").as_slice(),
        &[PermissionDecision::Deny]
    );
    let frames = judged(&observer);
    assert_eq!(frames.len(), 1, "{frames:?}");
    assert_eq!((frames[0].0, frames[0].2), ("exec", "deny"));
    assert!(frames[0].3.contains("`nika:exec`") && !frames[0].3.contains("example.com"));
    let events = observer.0.lock().expect("observer lock");
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, AgentEvent::GateAnswerSpent))
    );
}

/// The operator's bound answer decides the MCP approval, once.
#[tokio::test]
async fn the_operator_answers_an_mcp_approval() {
    let verdicts = Arc::new(Mutex::new(Vec::new()));
    let asked = HarnessEscalation::new().with_mcp("server `docs`, tool `search`");
    let tape = vec![
        escalation(
            ("no tool named · execute", "execute"),
            asked,
            Arc::clone(&verdicts),
        ),
        completed("done"),
    ];
    let mut input = exec_any();
    input.gate_answer = Some(crate::GateAnswer::to_any_ask(true));
    let observer = VecObserver::default();
    run_on_harness(&seat_with(tape), input, &observer)
        .await
        .expect("an answered approval completes the run");
    assert_eq!(
        verdicts.lock().expect("verdict lock").as_slice(),
        &[PermissionDecision::AllowOnce]
    );
    let frames = judged(&observer);
    assert_eq!(frames.len(), 1, "{frames:?}");
    assert_eq!((frames[0].0, frames[0].2), ("tools", "allow"));
    assert!(frames[0].3.contains("operator granted"), "{frames:?}");
    // The answer is reported spent, once, before its verdict: the runtime never hands it to
    // a replayed attempt of the task.
    let events = observer.0.lock().expect("observer lock");
    let spent: Vec<usize> = (events.iter().enumerate())
        .filter(|(_, e)| matches!(e, AgentEvent::GateAnswerSpent))
        .map(|(at, _)| at)
        .collect();
    let judged_at = (events.iter())
        .position(|e| matches!(e, AgentEvent::PermissionJudged { .. }))
        .expect("the verdict is witnessed");
    assert_eq!(spent.len(), 1, "{events:?}");
    assert!(spent[0] < judged_at, "{events:?}");
}

/// The operator's answer decides the ask it was given to and no other: a session that asks
/// something else first pauses again on that ask, the harness is granted nothing, and the
/// answer is not spent.
#[tokio::test]
async fn an_answer_never_reaches_another_ask() {
    let verdicts = Arc::new(Mutex::new(Vec::new()));
    let asked = HarnessEscalation::new().with_mcp("server `prod`, tool `delete`");
    let tape = vec![
        escalation(
            ("no tool named · execute", "execute"),
            asked,
            Arc::clone(&verdicts),
        ),
        completed("never reached"),
    ];
    let mut input = exec_any();
    input.gate_answer = Some(crate::GateAnswer::given_to(
        "no tool named · execute: the harness's own MCP call server `docs`, tool `search` · one call, \
             its arguments not known to Nika",
        true,
    ));
    let observer = VecObserver::default();
    let err = run_on_harness(&seat_with(tape), input, &observer)
        .await
        .expect_err("another ask is put to a person");
    let VerbAgentError::HarnessGate { question, .. } = &err else {
        panic!("the ask hits the gate, got {err:?}");
    };
    assert_eq!(
        question,
        "no tool named · execute: the harness's own MCP call server `prod`, tool `delete` · one call, \
             its arguments not known to Nika"
    );
    assert!(
        verdicts.lock().expect("verdict lock").is_empty(),
        "the harness hears no verdict"
    );
    let frames = judged(&observer);
    assert_eq!(frames.len(), 1, "{frames:?}");
    assert_eq!((frames[0].0, frames[0].2), ("tools", "escalate"));
    assert!(
        frames[0].3.contains("given to another ask"),
        "the witness says why the answer was not read: {frames:?}"
    );
    let events = observer.0.lock().expect("observer lock");
    assert!(
        !(events.iter()).any(|e| matches!(e, AgentEvent::GateAnswerSpent)),
        "{events:?}"
    );
}

/// B5 · an ask inside the grants spends no answer: only an ask the answer decides does.
#[tokio::test]
async fn an_ask_inside_the_grants_spends_no_answer() {
    let verdicts = Arc::new(Mutex::new(Vec::new()));
    let reply_verdicts = Arc::clone(&verdicts);
    let tape = vec![
        HarnessEvent::PermissionAsked {
            question: "edit `out/a.md`".to_owned(),
            reply: PermissionReply::new(Box::new(move |d| {
                reply_verdicts.lock().expect("verdict lock").push(d);
            })),
            kind: Some("edit".to_owned()),
            locations: vec!["out/a.md".to_owned()],
            command: Vec::new(),
            url: None,
            search: None,
            command_prose: None,
        },
        completed("done"),
    ];
    let mut input = AgentInput::new("try");
    input.permits = Some({
        let mut p = nika_schema::types::Permits::new();
        p.fs = Some(nika_schema::types::FsPermits::new(
            Vec::new(),
            vec!["./out/**".to_owned()],
        ));
        p
    });
    input.gate_answer = Some(crate::GateAnswer::to_any_ask(true));
    let observer = VecObserver::default();
    run_on_harness(&seat_with(tape), input, &observer)
        .await
        .expect("an ask inside the grants completes the run");
    assert_eq!(
        verdicts.lock().expect("verdict lock").as_slice(),
        &[PermissionDecision::AllowOnce]
    );
    let events = observer.0.lock().expect("observer lock");
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, AgentEvent::GateAnswerSpent)),
        "{events:?}"
    );
}
