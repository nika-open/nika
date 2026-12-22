// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! **The B5 authority bridge, proven over the REAL wire** (P3 · the
//! quarantine is where the instruments live): a spawned python3 harness
//! asks `session/request_permission`, and the engine's answer crosses
//! the whole chain — declaration, seat, verb bridge, kernel seam,
//! hand-rolled client — back to the child's own ears.
//!
//! Three laws, six dialogues:
//!
//! 1. inside the workflow's `permits:` grants, the bridge answers
//!    `allow_once` ITSELF (never `allow_always` · A-5) and the child
//!    reads its own `allow_once` option id selected;
//! 2. outside every grant, the bridge answers the child's own
//!    `reject_once` ITSELF and the run goes on: no person is asked about
//!    what the grants settle;
//! 3. the one ask put to a person, an approval of one of the harness's
//!    own MCP tool calls (codex-acp's `_meta.is_mcp_tool_approval`), PAUSES
//!    the run with no operator answer (NIKA-1806 · the verb's `HarnessGate`
//!    error carries the question) and the child reads `cancelled` —
//!    fail-closed, zero action before a human speaks; the operator's bound
//!    `--answer` verdict decides it on the resumed run, both ways: `true`
//!    is witnessed as operator-granted and the child reads its
//!    `allow_once`, `false` as operator-denied and the child reads its own
//!    `reject_once`; under an absent `permits:` block (zero authority) it is
//!    refused, no person asked.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use nika_harness::seat_from_lookup;
use nika_verb_agent::{AgentEvent, AgentInput, AgentObserver, AgentVerb, AskTicket, GateAnswer};

/// The asking harness, answering `initialize` as codex-acp 1.13.1 (whose MCP approvals are
/// measured) and held in its `read-only` mode: handshake, then ONE permission ask whose answer
/// it REPORTS BACK in its final message (the proof the engine's verdict crossed the wire), then
/// the turn ends. argv[1] is `mcp` for an MCP tool approval naming the server `docs` and its tool
/// `search` as codex-acp words it, else the file an edit ask names by its location alone. The
/// options put `allow_always` FIRST so the allow_once selection is proven against the trap order.
const ASKING_AGENT: &str = r#"
import json, sys
def send(o):
    sys.stdout.write(json.dumps(o) + "\n"); sys.stdout.flush()
def recv():
    return json.loads(sys.stdin.readline())

if "--version" in sys.argv:
    print("asking-harness 1.0.0")
    sys.exit(0)

target = sys.argv[1]
def config(mode):
    return [{"id":"model","name":"Model","category":"model","type":"select",
             "currentValue":"echo","options":[{"value":"echo","name":"Echo"}]},
            {"id":"mode","name":"Mode","category":"mode","type":"select",
             "currentValue":mode,"options":[
                 {"value":"read-only","name":"Ask for approval","_meta":{"kind":"standard"}},
                 {"value":"agent","name":"Approve for me","_meta":{"kind":"auto_review"}}]}]
init = recv()
send({"jsonrpc":"2.0","id":init["id"],"result":{"protocolVersion":1,
      "agentInfo":{"name":"@agentclientprotocol/codex-acp","version":"1.13.1"}}})
new = recv()
cwd = new["params"]["cwd"]
# The verb inherits mock/echo; advertise and confirm its wire model, then the confining mode.
send({"jsonrpc":"2.0","id":new["id"],"result":{"sessionId":"s-gate","configOptions":config("agent")}})
selection = recv()
assert selection["params"] == {"sessionId":"s-gate","configId":"model","value":"echo"}, selection
send({"jsonrpc":"2.0","id":selection["id"],"result":{"configOptions":config("agent")}})
mode = recv()
assert mode["params"] == {"sessionId":"s-gate","configId":"mode","value":"read-only"}, mode
send({"jsonrpc":"2.0","id":mode["id"],"result":{"configOptions":config("read-only")}})
prompt = recv()
assert prompt["method"] == "session/prompt"
options = [{"optionId":"opt-always","name":"Always","kind":"allow_always"},
           {"optionId":"opt-once","name":"Once","kind":"allow_once"},
           {"optionId":"opt-reject","name":"No","kind":"reject_once"}]
if target == "mcp":
    asked = "Allow the docs MCP server to run tool \"search\"?"
    params = {"sessionId":"s-gate","_meta":{"is_mcp_tool_approval":True},
              "toolCall":{"toolCallId":"mcp-1","kind":"execute","status":"pending",
                          "title":"MCP tool call approval",
                          "rawInput":{"serverName":"docs","schema":None,"description":asked}},
              "options":options}
else:
    params = {"sessionId":"s-gate",
              "toolCall":{"toolCallId":"edit-1","title":"edit `" + target + "`","kind":"edit",
                          "locations":[{"path":cwd + "/" + target}]},
              "options":options}
send({"jsonrpc":"2.0","id":"ask-1","method":"session/request_permission","params":params})
answer = recv()
outcome = answer["result"]["outcome"]
verdict = outcome["outcome"]
if verdict == "selected":
    verdict = verdict + ":" + outcome["optionId"]
send({"jsonrpc":"2.0","method":"session/update","params":{
    "sessionId":"s-gate",
    "update":{"sessionUpdate":"agent_message_chunk",
              "content":{"type":"text","text":"the engine said: " + verdict}}}})
send({"jsonrpc":"2.0","id":prompt["id"],"result":{"stopReason":"end_turn"}})
"#;

struct Guard(std::path::PathBuf);
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Seat the asking harness exactly as the production composer would.
#[allow(clippy::type_complexity)] // the seated verb's full type, named once
fn seated_verb(
    target: &str,
) -> (
    AgentVerb<
        nika_kernel_mock::MockProvider,
        nika_kernel_mock::MockToolExecutor,
        nika_kernel_mock::MockToolDefinitionProvider,
    >,
    Guard,
) {
    // One folder per seated verb: the cases run on parallel threads of one process, and a
    // folder shared by target name would let one case's `Guard` delete another's script.
    static SEATED: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "nika-gate-e2e-{}-{}-{}",
        std::process::id(),
        target.replace('/', "_"),
        SEATED.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).expect("tmpdir");
    let script = dir.join("asking_harness.py");
    std::fs::write(&script, ASKING_AGENT).expect("script");
    let path = script.to_string_lossy().into_owned();
    let declared: BTreeMap<String, String> = [
        ("NIKA_HARNESS_ADAPTER", "asking-harness".to_owned()),
        ("NIKA_HARNESS_COMMAND", "python3".to_owned()),
        ("NIKA_HARNESS_ARGS", format!("{path} {target}")),
        ("NIKA_HARNESS_VERSION_ARGS", format!("{path} --version")),
        ("NIKA_HARNESS_MIN", "1.0".to_owned()),
        ("NIKA_HARNESS_MAX_MAJOR", "1".to_owned()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    let backend = seat_from_lookup(&|name| declared.get(name).cloned())
        .expect("the declaration composes")
        .expect("a declared adapter yields a backend");
    let seat = nika_verb_agent::harness_path::HarnessSeat::new(
        Arc::new(backend),
        std::env::current_dir().expect("cwd"),
    );
    let verb = AgentVerb::new(
        Arc::new(nika_kernel_mock::MockProvider::new("mock")),
        Arc::new(nika_verb_invoke::InvokeVerb::new(Arc::new(
            nika_kernel_mock::MockToolExecutor::new(),
        ))),
        Arc::new(nika_kernel_mock::MockToolDefinitionProvider::new()),
        "mock/echo",
    )
    .with_harness_seat(seat);
    (verb, Guard(dir))
}

#[derive(Default)]
struct VecObserver(Mutex<Vec<AgentEvent>>);
impl AgentObserver for VecObserver {
    fn on_event(&self, event: &AgentEvent) {
        self.0.lock().expect("lock").push(event.clone());
    }
}

fn permits_writing_out() -> nika_schema::types::Permits {
    let mut p = nika_schema::types::Permits::new();
    p.fs = Some(nika_schema::types::FsPermits::new(
        Vec::new(),
        vec!["./out/**".to_owned()],
    ));
    p
}

/// 1 · inside the grants: the bridge answers allow_once ITSELF — the
/// child reads its own `opt-once` selected (never the `allow_always`
/// sitting first), and the allow is witnessed.
#[tokio::test]
async fn an_in_grants_ask_is_auto_answered_allow_once_and_witnessed() {
    let (verb, _guard) = seated_verb("out/notes.md");
    let mut input = AgentInput::new("write the notes");
    input.permits = Some(permits_writing_out());
    let observer = VecObserver::default();
    let out = verb
        .run_observed(input, &observer)
        .await
        .expect("an in-grants ask completes the run");
    let nika_verb_agent::AgentValue::Text(text) = &out.output else {
        panic!("text output");
    };
    assert_eq!(
        text, "the engine said: selected:opt-once",
        "allow_once crossed the wire — never the allow_always first in the list"
    );
    let events = observer.0.lock().expect("lock");
    assert!(
        events.iter().any(|e| matches!(
            e,
            AgentEvent::PermissionJudged {
                plane: "fs",
                decision: "allow",
                ..
            }
        )),
        "the auto-answer is witnessed: {events:?}"
    );
}

/// 2 · outside every grant: the bridge refuses ITSELF — the child reads its own `reject_once`
/// selected, the run goes on, and the refusal is witnessed with zero allow and no pause.
#[tokio::test]
async fn an_out_of_grants_ask_is_refused_never_paused() {
    let (verb, _guard) = seated_verb("notes.md");
    let mut input = AgentInput::new("rewrite the notes");
    input.permits = Some(permits_writing_out());
    let observer = VecObserver::default();
    let out = verb
        .run_observed(input, &observer)
        .await
        .expect("a refused ask never pauses the run");
    let nika_verb_agent::AgentValue::Text(text) = &out.output else {
        panic!("text output");
    };
    assert_eq!(text, "the engine said: selected:opt-reject");
    let events = observer.0.lock().expect("lock");
    let judged: Vec<(&str, &str)> = (events.iter())
        .filter_map(|e| match e {
            AgentEvent::PermissionJudged {
                plane, decision, ..
            } => Some((*plane, *decision)),
            _ => None,
        })
        .collect();
    assert_eq!(judged, [("agent", "confine"), ("fs", "deny")], "{events:?}");
}

/// The witnesses of the MCP approval, `(plane, gate, decision, why)`, the mode's left out.
fn mcp_witnesses(observer: &VecObserver) -> Vec<(&'static str, String, &'static str, String)> {
    (observer.0.lock().expect("lock").iter())
        .filter_map(|e| match e {
            AgentEvent::PermissionJudged {
                plane,
                gate,
                decision,
                why,
                ..
            } if *plane != "agent" => Some((*plane, gate.clone(), *decision, why.clone())),
            _ => None,
        })
        .collect()
}

/// 3 · the harness's own MCP tool approval, no answer bound: the run pauses — the verb returns
/// the HarnessGate error carrying the question (the ask's tool and kind, the server and tool it
/// names), the child read `cancelled` (fail-closed), and zero allow was witnessed.
#[tokio::test]
async fn an_mcp_tool_approval_pauses_with_its_names_in_the_question() {
    let (verb, _guard) = seated_verb("mcp");
    let mut input = AgentInput::new("search the docs");
    input.permits = Some(permits_writing_out());
    let observer = VecObserver::default();
    let err = verb
        .run_observed(input, &observer)
        .await
        .expect_err("an MCP tool approval pauses the run");
    assert_eq!(
        err.to_string(),
        "harness gate: no tool named · execute: the harness's own MCP call server `docs`, tool \
         `search` · one call, \
             its arguments not known to Nika",
        "the gate question names the server and the tool, nothing the agent wrote"
    );
    let seen = mcp_witnesses(&observer);
    let [(plane, gate, decision, _)] = seen.as_slice() else {
        panic!("one witness, got {seen:?}");
    };
    assert_eq!(
        (*plane, gate.as_str(), *decision),
        ("tools", "mcp · server `docs`, tool `search`", "escalate")
    );
}

/// The ticket of the approval the asking harness puts: that question and no other.
struct DocsAsk;

impl AskTicket for DocsAsk {
    fn spend(&self, question: &str) -> Result<(), String> {
        let asked = "no tool named · execute: the harness's own MCP call server `docs`, tool \
                     `search` · one call, \
             its arguments not known to Nika";
        if question == asked {
            Ok(())
        } else {
            Err("the answer was given to another ask".to_owned())
        }
    }
}

/// `verdict`, given to the approval the asking harness puts.
fn given_to_the_docs_ask(verdict: bool) -> GateAnswer {
    GateAnswer::new(verdict.into(), Arc::new(DocsAsk))
}

/// 3 · the operator's bound verdict decides: `--answer <task>=true` grants the re-asked approval
/// ONCE (witnessed as operator-granted, and the child reads its allow_once selected).
#[tokio::test]
async fn the_operators_bound_answer_grants_the_reask_once() {
    let (verb, _guard) = seated_verb("mcp");
    let mut input = AgentInput::new("search the docs");
    input.permits = Some(permits_writing_out());
    input.gate_answer = Some(given_to_the_docs_ask(true));
    let observer = VecObserver::default();
    let out = verb
        .run_observed(input, &observer)
        .await
        .expect("an operator-answered gate completes");
    let nika_verb_agent::AgentValue::Text(text) = &out.output else {
        panic!("text output");
    };
    assert_eq!(text, "the engine said: selected:opt-once");
    let seen = mcp_witnesses(&observer);
    let [(plane, _, decision, why)] = seen.as_slice() else {
        panic!("one witness, got {seen:?}");
    };
    assert_eq!((*plane, *decision), ("tools", "allow"));
    assert!(why.starts_with("operator granted at the gate"), "{why}");
}

/// 3 · the operator's bound verdict decides both ways: `--answer <task>=false` refuses the
/// re-asked approval. The child reads its own `reject_once` option selected (a refusal the agent
/// can act on, not a dropped ask), goes on to end its turn, and the refusal is witnessed as the
/// operator's, with zero allow.
#[tokio::test]
async fn the_operators_bound_refusal_selects_the_agents_reject_once() {
    let (verb, _guard) = seated_verb("mcp");
    let mut input = AgentInput::new("search the docs");
    input.permits = Some(permits_writing_out());
    input.gate_answer = Some(given_to_the_docs_ask(false));
    let observer = VecObserver::default();
    let out = verb
        .run_observed(input, &observer)
        .await
        .expect("an operator-refused gate still completes the turn");
    let nika_verb_agent::AgentValue::Text(text) = &out.output else {
        panic!("text output");
    };
    assert_eq!(text, "the engine said: selected:opt-reject");
    let seen = mcp_witnesses(&observer);
    let [(plane, _, decision, why)] = seen.as_slice() else {
        panic!("one witness, got {seen:?}");
    };
    assert_eq!((*plane, *decision), ("tools", "deny"));
    assert!(why.starts_with("operator denied at the gate"), "{why}");
}

/// 3 · under an absent `permits:` block (zero authority), the MCP tool approval is refused by the
/// bridge itself: the child reads its own `reject_once` and the run goes on, no person asked.
#[tokio::test]
async fn an_mcp_tool_approval_under_absent_permits_is_refused() {
    let (verb, _guard) = seated_verb("mcp");
    let observer = VecObserver::default();
    let out = verb
        .run_observed(AgentInput::new("search the docs"), &observer)
        .await
        .expect("a refused approval never pauses the run");
    let nika_verb_agent::AgentValue::Text(text) = &out.output else {
        panic!("text output");
    };
    assert_eq!(text, "the engine said: selected:opt-reject");
    let seen = mcp_witnesses(&observer);
    let [(plane, _, decision, why)] = seen.as_slice() else {
        panic!("one witness, got {seen:?}");
    };
    assert_eq!((*plane, *decision), ("tools", "deny"));
    assert!(why.contains("zero authority"), "{why}");
}
