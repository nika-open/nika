// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The EXTERNAL execution path (D-2026-08-04-N1 · P3 B4 · feature
//! `access-harness`, default OFF) — the `agent:` task delegated to the
//! user's own authenticated harness through the kernel's
//! [`DynAgentBackend`] seam.
//!
//! The native loop is untouched: without the feature this module does
//! not compile; with it but no seat configured, `run` still takes the
//! native loop. What this path never does (B4 honesty · refusals with
//! witnesses, not silent degradation):
//!
//! - a task `schema:` is the ENGINE's to enforce: the prompt carries it and
//!   the final message is validated here (`NIKA-464` · wire
//!   `NIKA-INFER-002` on a miss). A miss gets ONE repair prompt on the
//!   same session, which still holds the agent's work (`harness_repair`);
//!   a new session would replay that work, so a retry never
//!   carries the repair;
//! - a `tools:` whitelist refuses — the harness runs its OWN tools;
//!   the enforceable boundary is the permission bridge (B5), and a
//!   declared whitelist the engine cannot enforce would be a lie;
//! - so does a `max_turns:` on a seat that is sent no turn limit (every
//!   seat but Claude Code's, which is sent it as its session's `maxTurns`),
//!   and a `temperature:` on any seat: a declared limit is sent to the seat
//!   or refused before anything is sent, never run as if it were not written;
//! - a permission ask is judged by the B5 AUTHORITY BRIDGE: inside the
//!   workflow's `permits:` grants it is answered `AllowOnce` (never
//!   `allow_always` — A-5) and witnessed; outside every grant the run
//!   PAUSES for the operator (NIKA-1806 · the ADR-099 durable gate's
//!   harness twin) unless a `--answer` verdict is already bound. No
//!   harness action escapes the engine's authority by default.

use std::sync::Arc;

use nika_cap::{HarnessAskFacts, HarnessGate, judge_harness_ask};
use nika_kernel::ai::harness::{
    DeclaredImages, DynAgentBackend, FolderReadState, HarnessConfinement, HarnessError,
    HarnessEvent, HarnessFolderRead, HarnessRequest, PermissionDecision, PermissionReply,
};
use nika_kernel::runtime::agent::AgentStopReason;

use crate::harness_images::HarnessRun;
use crate::{
    AgentEvent, AgentInput, AgentObserver, AgentOutput, AgentValue, GateAnswer, VerbAgentError,
};

/// A task settled at its turn's end, read on to the session's terminal beat.
mod settle;

/// The engine's own image tool on the session (`images.draw:`).
mod draw;

/// The host a seat's fetch names, read by the shared WHATWG parser.
mod web;

/// What a person and the run's record are shown of an ask: its judged facts, never its words.
mod shown;
pub(crate) use draw::DrawTools;

/// The configured harness seat — the backend plus the session facts
/// the VERB cannot know (the composer owns cwd · the runtime owns the
/// permits bridge at B5).
#[derive(Clone)]
pub struct HarnessSeat {
    /// The erased backend (a [`SpawnedHarness`] in production ·
    /// scripted mocks in tests).
    ///
    /// [`SpawnedHarness`]: https://docs.rs/nika-harness
    pub backend: Arc<dyn DynAgentBackend>,
    /// The session's working directory (absolute · the composer's
    /// sandbox root in production).
    pub cwd: std::path::PathBuf,
    /// Whether the seat is sent a task's declared `max_turns:` ([`Self::applying_max_turns`]).
    applies_max_turns: bool,
    /// The engine's image tool server, opened once per attempt of a task that declares
    /// `images.draw:` ([`Self::serving_draw`]).
    draw_server: Option<Arc<dyn nika_kernel::ai::harness::EngineToolServer>>,
    /// The image channel the seat's application brings of its own, as the route registry
    /// names it: on such a seat `images.draw:` is refused before the first prompt.
    image_channel: Option<nika_types::access::SeatImageChannel>,
    /// How a served draw reads a reference under a witness of its own
    /// ([`Self::witnessing_reads`]).
    read_witness: Option<ReadWitness>,
}

/// One builtin call a served draw makes, as a future.
pub type BuiltinCall<'a> = std::pin::Pin<
    Box<
        dyn std::future::Future<
                Output = Result<nika_verb_invoke::InvokeOutput, nika_verb_invoke::VerbInvokeError>,
            > + Send
            + 'a,
    >,
>;

/// Runs one builtin call of a served draw with `witness` as the collector of the decisions its
/// boundaries take, in place of the attempt's, so the draw journals each reference read's
/// decision when it judges the reference, before the call's record (spec 02 §Harness images,
/// `draw:`). The runtime gives the scoping of its own attempt witness.
pub type ReadWitness = Arc<
    dyn for<'a> Fn(Arc<nika_cap::PermitWitness>, BuiltinCall<'a>) -> BuiltinCall<'a> + Send + Sync,
>;

impl std::fmt::Debug for HarnessSeat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HarnessSeat")
            .field("cwd", &self.cwd)
            .field("applies_max_turns", &self.applies_max_turns)
            .field("serves_draw", &self.draw_server.is_some())
            .field("image_channel", &self.image_channel)
            .field("witnesses_reads", &self.read_witness.is_some())
            .finish_non_exhaustive()
    }
}

impl HarnessSeat {
    /// Construct from a backend, reading the session cwd — the
    /// composer's one-liner (P3 B4.5).
    ///
    /// # Errors
    ///
    /// The process cwd is unreadable.
    pub fn from_backend(backend: Arc<dyn DynAgentBackend>) -> Result<Self, String> {
        let cwd = std::env::current_dir().map_err(|e| format!("harness seat: no cwd: {e}"))?;
        Ok(Self::new(backend, cwd))
    }

    /// Construct (INV-019).
    #[must_use]
    pub fn new(backend: Arc<dyn DynAgentBackend>, cwd: impl Into<std::path::PathBuf>) -> Self {
        Self {
            backend,
            cwd: cwd.into(),
            applies_max_turns: false,
            draw_server: None,
            image_channel: None,
            read_witness: None,
        }
    }

    /// Say how this seat takes `images.draw:`, as its composer knows it from the seat's id: the
    /// engine's image tool server it opens for each attempt of such a task, and the image
    /// channel the seat's application brings of its own, when the route registry names one
    /// (`codex` · `antigravity`), on which such a task is refused before the first prompt. A
    /// seat built without saying so refuses such a task before anything is sent.
    #[must_use]
    pub fn serving_draw(
        mut self,
        server: Arc<dyn nika_kernel::ai::harness::EngineToolServer>,
        image_channel: Option<nika_types::access::SeatImageChannel>,
    ) -> Self {
        self.draw_server = Some(server);
        self.image_channel = image_channel;
        self
    }

    /// The image channel the seat's application brings of its own, on a seat the engine serves
    /// no tool of its own: such a seat refuses `images.draw:` before the first prompt, naming
    /// the channel when it has one.
    #[must_use]
    pub fn with_image_channel(
        mut self,
        image_channel: Option<nika_types::access::SeatImageChannel>,
    ) -> Self {
        self.image_channel = image_channel;
        self
    }

    /// Say how a served draw reads a reference under a witness of its own ([`ReadWitness`]),
    /// so each read's decision is journaled when the reference is judged. A seat built without
    /// saying so leaves the decision to the attempt's witness, journaled when the task settles.
    #[must_use]
    pub fn witnessing_reads(mut self, read_witness: ReadWitness) -> Self {
        self.read_witness = Some(read_witness);
        self
    }

    /// Say whether this seat is sent a task's declared `max_turns:`, as its composer knows it
    /// from the seat's id (the `claude-code` seat is sent it as the agent session's
    /// `maxTurns`). A seat built without saying so is sent none: such a task is refused before
    /// anything is sent, never run as if the limit were not written.
    #[must_use]
    pub fn applying_max_turns(mut self, applies: bool) -> Self {
        self.applies_max_turns = applies;
        self
    }
}

/// What a harness access cannot honour, refused before its session starts, so the task never
/// runs as if it were not written: a tool whitelist it cannot enforce, a turn limit on a seat
/// that is sent none (every seat but Claude Code's), and a sampling temperature, which no seat
/// is sent. A turn limit sent to the seat must sit in the range the native loop accepts.
fn refuse_unenforceable(seat: &HarnessSeat, input: &AgentInput) -> Result<(), VerbAgentError> {
    if !input.tools.is_empty() {
        return Err(VerbAgentError::InvalidParam {
            param: "tools",
            detail: "a whitelist is not enforceable on a harness access — the \
                     harness runs its OWN tools under the permission bridge; \
                     drop `tools:` or drop the harness pin"
                .to_owned(),
        });
    }
    if input.max_turns.is_some() && !seat.applies_max_turns {
        return Err(VerbAgentError::InvalidParam {
            param: "max_turns",
            detail: "a turn limit is not enforceable on this harness access — the harness runs \
                     its OWN loop and Nika sends this seat no turn limit; drop `max_turns:` or \
                     run the task on the `claude-code` seat or an API or local model"
                .to_owned(),
        });
    }
    crate::check_max_turns(input.max_turns)?;
    if input.temperature.is_some() {
        return Err(VerbAgentError::InvalidParam {
            param: "temperature",
            detail: "a sampling temperature is not enforceable on a harness access — the \
                     harness samples its OWN model and Nika sends no seat a temperature; drop \
                     `temperature:` or run the task on an API or local model"
                .to_owned(),
        });
    }
    Ok(())
}

/// Run the task on the harness seat — the external half of
/// `run_observed`. A failure after a prompt went out leaves what the adapter reported of the
/// task's prompts on the observer ([`crate::harness_turn::SessionSpent`]). The tests' door: the
/// verb runs [`run_on_harness_drawing`].
#[cfg(test)]
pub(crate) async fn run_on_harness(
    seat: &HarnessSeat,
    input: AgentInput,
    observer: &dyn AgentObserver,
    images: Option<&Arc<dyn crate::spill::SpillStoreDyn>>,
) -> Result<HarnessRun, VerbAgentError> {
    run_on_harness_drawing(seat, input, observer, images, None).await
}

/// Run the task on the harness seat — the external half of `run_observed`. A failure after a
/// prompt went out leaves what the adapter reported of the task's prompts on the observer
/// ([`crate::harness_turn::SessionSpent`]). `tools` are the builtin calls a task that declares
/// `images.draw:` makes: the engine's image tool server is opened for this attempt before its
/// session, and stops when the attempt returns (spec 02 §Harness images, `draw:`).
pub(crate) async fn run_on_harness_drawing(
    seat: &HarnessSeat,
    input: AgentInput,
    observer: &dyn AgentObserver,
    images: Option<&Arc<dyn crate::spill::SpillStoreDyn>>,
    tools: Option<&dyn DrawTools>,
) -> Result<HarnessRun, VerbAgentError> {
    refuse_unenforceable(seat, &input)?;
    // Before any session: a draw the route cannot carry, or that no server serves, is refused.
    let opened = draw::open(seat, &input, tools)?;
    let validator = input
        .schema
        .as_ref()
        .map(crate::shape::compile)
        .transpose()?;
    let typed = input.requirement.is_some();
    let repair = crate::harness_repair::SchemaRepair::new(&input, validator.as_ref());
    let request = repair.request(session_request(seat, &input));
    let (request, draw) = match opened {
        Some((mount, desk)) => (request.with_tool_mount(mount), Some(desk)),
        None => (request, None),
    };
    let mut session = Session {
        input: &input,
        roots: session_roots(&seat.cwd),
        typed,
        repair,
        // B5 · the operator's bound verdict is CONSUMED by the first
        // out-of-grants ask it decides: the human answered ONE question, so
        // a second ask (or a different one on a nondeterministic replay)
        // pauses again instead of riding a stale grant. `GateAnswerSpent`
        // carries the consumption past this attempt: a `retry:` replay of
        // the task never receives the answer again.
        gate_answer: input.gate_answer.clone(),
        received: Vec::new(),
        reported_only: 0,
        folder: None,
        store: images,
        spent: crate::harness_turn::SessionSpent::default(),
        closing: false,
        draw,
        said: String::new(),
    };
    // Once the stop is asked no session opens: the attempt fails at once (`harness_stop`).
    if crate::harness_stop::asked(&input) {
        return Err(crate::harness_stop::before_the_turn());
    }
    let stream = seat
        .backend
        .run_agent_boxed(request)
        .await
        .map_err(|e| harness_err(e, typed))?;
    let ran = session.read(stream, observer).await;
    if ran.is_err() {
        session.spent.failed(&input, observer);
    }
    // What the attempt's draws spent rides its output, or its failure (C-D3).
    match session.draw.take() {
        Some(desk) => desk.charged(ran),
        None => ran,
    }
}

/// The boundary a seat agent is told before its first prompt, on a workflow that declares
/// `permits:` (`nika_cap::seat_preamble`): read from the permits alone, and carried word for word
/// by the session's confinement witness.
fn told(input: &AgentInput) -> Option<String> {
    input.permits.as_ref().map(nika_cap::seat_preamble)
}

/// The task's text as its first prompt carries it: after the boundary the agent is told
/// ([`told`]), and with a `schema:`, the instruction to answer with a JSON value that satisfies
/// it.
fn prompt_text(input: &AgentInput) -> String {
    let asked = asked_text(input);
    match told(input) {
        Some(told) => format!("{told}\n\n{asked}"),
        None => asked,
    }
}

/// The task's own text: with a `schema:`, the instruction to answer with a JSON value that
/// satisfies it.
fn asked_text(input: &AgentInput) -> String {
    match &input.schema {
        Some(schema) => format!(
            "{}\n\nWhen you finish, your final message must be ONLY a JSON value that satisfies \
             this JSON Schema, no prose, no code fences:\n{}",
            input.prompt,
            crate::shape::render_schema(schema)
        ),
        None => input.prompt.clone(),
    }
}

/// One seat session as its beats are read: the task, the schema repair it may spend, the
/// operator's bound answer, the images received, and what its prompts reported.
struct Session<'a> {
    input: &'a AgentInput,
    /// The seat's root, as named and with its links resolved: where a search's root is placed.
    roots: Vec<String>,
    typed: bool,
    repair: crate::harness_repair::SchemaRepair<'a>,
    gate_answer: Option<GateAnswer>,
    received: Vec<crate::harness_images::ReceivedImage>,
    reported_only: usize,
    /// What the read of the seat's session folder found, once the session said.
    folder: Option<HarnessFolderRead>,
    /// Where received image bytes are stored.
    store: Option<&'a Arc<dyn crate::spill::SpillStoreDyn>>,
    spent: crate::harness_turn::SessionSpent,
    /// The session's last turn ended and the backend closes the session.
    closing: bool,
    /// The engine's image tool, served for this attempt when the task declares `images.draw:`;
    /// dropping it stops the server.
    draw: Option<draw::DrawDesk<'a>>,
    /// The text the seat sent in its current turn, whole (the turn bounds it, and a cut could
    /// leave part of a secret the masker no longer knows): the last assistant message, the
    /// `partial_output` of a failure a draw call ends the task with. A turn's end clears it.
    said: String,
}

impl Session<'_> {
    /// Keep `text`, the seat's next chunk, after what it sent before in this turn.
    fn note_said(&mut self, text: &str) {
        self.said.push_str(text);
    }

    /// Read the session's beats to the task's output or its failure.
    async fn read(
        &mut self,
        mut stream: nika_kernel::ai::harness::HarnessEventStream,
        observer: &dyn AgentObserver,
    ) -> Result<HarnessRun, VerbAgentError> {
        let (input, typed) = (self.input, self.typed);
        loop {
            match self.next_event(&mut stream, observer).await? {
                Some(Ok(
                    ask @ (HarnessEvent::PermissionAsked { .. }
                    | HarnessEvent::EscalationAsked { .. }),
                )) => self.ask(ask, observer)?,
                Some(Ok(HarnessEvent::SessionConfined {
                    mode,
                    selected,
                    unasked,
                })) => confined(input, (mode.as_deref(), selected, unasked), observer),
                Some(Ok(HarnessEvent::SessionOpened { session })) => {
                    observer.on_event(&AgentEvent::HarnessSessionOpened { session });
                }
                Some(Ok(HarnessEvent::ClientCallRefused { method })) => {
                    observer.on_event(&refused_call_witness(method, self.closing));
                }
                Some(Ok(HarnessEvent::SessionClosing)) => self.closing = true,
                Some(Ok(HarnessEvent::ImageActivityObserved { tool_call_id })) => {
                    self.spent.prompted();
                    observer.on_event(&AgentEvent::HarnessImageActivity { tool_call_id });
                }
                Some(Ok(HarnessEvent::Notice { notice })) => observer.on_event(&noticed(notice)),
                Some(Ok(HarnessEvent::ToolCallObserved { call })) => {
                    observer.on_event(&AgentEvent::HarnessToolCallObserved { call });
                }
                Some(Ok(HarnessEvent::ImageRequestObserved { request })) => {
                    observer.on_event(&AgentEvent::HarnessImageRequestObserved { request });
                }
                Some(Ok(HarnessEvent::ImageObserved { image })) => {
                    self.spent.prompted();
                    self.image(*image, observer).await?;
                }
                Some(Ok(HarnessEvent::ImageFolderRead { read })) => {
                    self.folder_read(*read, observer)?;
                }
                Some(Ok(HarnessEvent::MessageChunk { text })) => {
                    self.spent.prompted();
                    self.note_said(&text);
                }
                Some(Ok(HarnessEvent::TurnFailed { outcome })) => {
                    // A turn's end: the next turn's text is the last assistant message.
                    self.said.clear();
                    self.spent.turn(&outcome, input);
                }
                Some(Ok(HarnessEvent::TurnEnded { outcome, follow_up })) => {
                    self.said.clear();
                    self.spent.turn(&outcome, input);
                    if crate::harness_stop::asked(input) {
                        // No repair after a stop: the lane drops, and the session closes before
                        // its terminal beat, which carries this turn.
                        drop(follow_up);
                        continue;
                    }
                    // What a stop during the close fails with, once the answer is settled.
                    let on_stop = settle::on_stop(&outcome);
                    let Some(settled) = self.settled(*outcome, follow_up, observer) else {
                        continue;
                    };
                    // Boxed: the read's future, inside every dispatch's, need not carry it.
                    return Box::pin(self.settle(&mut stream, settled, on_stop, observer)).await;
                }
                Some(Ok(HarnessEvent::Completed { outcome })) => {
                    self.spent.turn(&outcome, input);
                    let output = turn_output(*outcome, input, typed, &self.repair)?;
                    let output = self.repair.completed(output)?;
                    return Ok(self.run(output));
                }
                Some(Ok(_)) => {
                    // Any future event kind: observed, never fatal (the outcome carries the
                    // accumulated text).
                }
                Some(Err(e)) => {
                    // After its prompt, the ACP client gives `Unavailable` only for a lost
                    // sign-in (`signed_out`), so this reads any `Unavailable` as one.
                    if matches!(e, HarnessError::Unavailable { .. }) {
                        self.spent.unavailable();
                    }
                    return Err(self.failure(e));
                }
                None => {
                    let e = HarnessError::Session {
                        reason: "the harness stream ended without a Completed beat".to_owned(),
                    };
                    return Err(self.failure(e));
                }
            }
        }
    }

    /// One ask beat. Once the session closes, after its last turn, it is never judged against
    /// the grants nor granted: its lane drops and it is journaled as asked after the turn
    /// (`settle`). During a turn it is a sign the turn was prompted, answered by [`answer_ask`].
    fn ask(
        &mut self,
        ask: HarnessEvent,
        observer: &dyn AgentObserver,
    ) -> Result<(), VerbAgentError> {
        if self.closing {
            settle::refuse_after_the_turn(ask, self.input, observer);
            return Ok(());
        }
        self.spent.prompted();
        answer_ask(
            ask,
            (self.input, &self.roots),
            &mut self.gate_answer,
            observer,
        )
    }

    /// The task's failure for the stream's error `e`, or for its end without a terminal beat.
    /// Under a stop asked before any prompt of the session showed itself, it is the attempt
    /// stopped before its turn, whatever the backend said (the ACP client's own refusal to write
    /// its first prompt once the stop is asked included): no turn ran, so the failure is never
    /// read as the seat's. A failure after the repair prompt keeps the first turn's work
    /// (NIKA-INFER-002).
    fn failure(&self, e: HarnessError) -> VerbAgentError {
        if crate::harness_stop::asked(self.input) && self.spent.unprompted() {
            return crate::harness_stop::before_the_turn();
        }
        (self.repair.repair_failed(&e)).unwrap_or_else(|| harness_err(e, self.typed))
    }

    /// The task's run: its output, the images the session received, and what the read of its
    /// session folder found.
    fn run(&mut self, output: AgentOutput) -> HarnessRun {
        let received = std::mem::take(&mut self.received);
        HarnessRun::new(output, received, self.reported_only).with_folder(self.folder.take())
    }

    /// One image the session delivered or its folder gave: its receipt, then its bytes stored
    /// and kept for the task's `images:`, or a path-only report counted.
    async fn image(
        &mut self,
        image: nika_kernel::ai::harness::HarnessImage,
        observer: &dyn AgentObserver,
    ) -> Result<(), VerbAgentError> {
        match store_image(image, self.store, observer).await? {
            Some(image) => self.received.push(image),
            None => self.reported_only += 1,
        }
        Ok(())
    }

    /// What the read of the seat's session folder found, journaled (spec 17 §Harness image
    /// folder reads). Under `save:`, a session id that names no folder fails the task here,
    /// before any prompt (spec 02 §Harness images · `NIKA-AGENT-007`).
    fn folder_read(
        &mut self,
        read: HarnessFolderRead,
        observer: &dyn AgentObserver,
    ) -> Result<(), VerbAgentError> {
        observer.on_event(&AgentEvent::HarnessImageFolderRead {
            read: Box::new(read.clone()),
        });
        let saving = (self.input.images.as_ref()).is_some_and(|images| images.save.is_some());
        if saving && read.state == FolderReadState::SessionIdRefused {
            return Err(VerbAgentError::ImageDelivery {
                reason: format!(
                    "{}; no prompt was sent",
                    FolderReadState::SessionIdRefused.why()
                ),
                partial_output: String::new(),
                spend: Box::default(),
            });
        }
        self.folder = Some(read);
        Ok(())
    }
}

/// One ask beat, through the B5 AUTHORITY BRIDGE (extracted under the fn-length law): judged
/// against the workflow's declared `permits:` — answered ONCE and witnessed inside, the
/// operator's bound verdict outside, and absent one the run PAUSES (the reply lane drops
/// unanswered: the harness hears `cancelled`). A web search and a fetch whose host was read are
/// settled by the grants alone: inside, or refused with the harness told no, never a pause.
/// Once the runtime asked the turn to stop, nothing is judged or granted: the ask is witnessed
/// refused and its lane dropped (`harness_stop`).
fn answer_ask(
    ask: HarnessEvent,
    (input, roots): (&AgentInput, &[String]),
    gate_answer: &mut Option<GateAnswer>,
    observer: &dyn AgentObserver,
) -> Result<(), VerbAgentError> {
    let Some((facts, head, reply)) = asked(ask) else {
        return Ok(());
    };
    let facts = facts.with_session_roots(roots.to_vec());
    let permits = input.permits.as_ref();
    // Refused at once, before anything else, whatever else the ask carries: a program or a
    // host shaped like a key (never shown, nor masked into a question), or more targets than a
    // question can list (never put to a person in part).
    let refused = if shown::suspect(&facts) {
        Some(
            "the ask names a program or a host shaped like a key, which Nika never shows: the \
             harness is told no and goes on; run it as a workflow task (`nika:exec`, \
             `nika:fetch`)",
        )
    } else if shown::too_many(&facts) {
        Some(
            "the ask names more files or targets than a question can show whole: the harness is \
             told no and goes on; ask about fewer at once",
        )
    } else {
        None
    };
    if let Some(why) = refused {
        observer.on_event(&AgentEvent::PermissionJudged {
            plane: if facts.kind.as_deref() == Some("execute") {
                "exec"
            } else {
                "fs"
            },
            gate: gate_label(&facts),
            decision: "deny",
            why: why.to_owned(),
            tool_call_id: reply.tool_call_id().map(str::to_owned),
        });
        reply.respond(PermissionDecision::Deny);
        return Ok(());
    }
    let question = shown::question(&head, &facts);
    // The label reads the facts as the client read them (each network target apart), before
    // the reason's text is made of them.
    let gate = gate_label(&facts);
    let facts = shown::described(facts);
    if crate::harness_stop::asked(input) {
        let judged = judge_harness_ask(&facts, permits);
        observer.on_event(&crate::harness_stop::refused_ask(
            gate,
            &judged,
            reply.tool_call_id(),
        ));
        drop(reply);
        return Ok(());
    }
    let judged = judge_harness_ask(&facts, permits);
    bridge_ask((gate, judged), question, reply, gate_answer, observer)
}

/// A notice the seat's harness sent, as its observer reads it: never the value (the outcome's
/// text holds none) and never a verdict, whatever its severity.
fn noticed(notice: nika_kernel::ai::harness::HarnessNotice) -> AgentEvent {
    AgentEvent::HarnessNotice { notice }
}

/// The delegated session's request: the prompt, the system, the model the lane resolved,
/// the authored effort — which the session applies through its own option and reads
/// back before the prompt, or refuses (typed, under the declaration) — the
/// confinement the workflow's `permits:` require of the session's own mode, and
/// the task's declared turn limit, which only a seat that is sent it reaches
/// ([`refuse_unenforceable`]). An undeclared limit sends none: the native loop's default of
/// 10 turns is the native loop's, never a seat's. The stop the runtime may ask of the turn
/// rides it too (`harness_stop`), and the session it opens is announced for the journal (spec
/// 17 §Harness sessions).
fn session_request(seat: &HarnessSeat, input: &AgentInput) -> HarnessRequest {
    let mut request = HarnessRequest::new(prompt_text(input), seat.cwd.clone())
        .with_requested_effort(input.requirement.as_ref().and_then(|r| r.effort.clone()))
        .with_requested_service_tier(crate::selection::requested_tier(input.requirement.as_ref()))
        .with_requested_profile(input.requirement.as_ref().and_then(|r| r.profile.clone()))
        .with_confinement(confinement_for(input.permits.as_ref()))
        .with_max_turns(input.max_turns)
        .with_announced_session();
    if let Some(system) = &input.system {
        request = request.with_system(system.clone());
    }
    if let Some(model) = &input.model {
        request = request.with_requested_model(model.clone());
    }
    if let Some(stop) = &input.seat_stop {
        request = request.with_stop(stop.clone());
    }
    if let Some(images) = &input.images {
        request = request.with_declared_images(if images.save.is_some() {
            DeclaredImages::Save
        } else {
            DeclaredImages::Value
        });
    }
    // `vision:` (spec 02 §Reference images): the bytes read, after the prompt's text, in list
    // order. The client sends them with the first prompt only, never with a repair prompt,
    // and refuses a seat whose `initialize` does not advertise image prompts.
    if !input.vision.is_empty() {
        request = request.with_images(input.vision.iter().map(|v| v.image.clone()).collect());
    }
    request
}

/// The most restrictive confinement the declared boundary allows: no
/// `permits.fs.write` grant (an absent block is zero authority, F-O8) holds the
/// session read-only; a write grant admits a workspace-write mode. Neither ever
/// admits a mode that approves on its own — the client selects only measured
/// modes whose every approval reaches the bridge.
pub(crate) fn confinement_for(permits: Option<&nika_schema::types::Permits>) -> HarnessConfinement {
    let writes = permits
        .and_then(|p| p.fs.as_ref())
        .is_some_and(|fs| !fs.write.is_empty());
    if writes {
        HarnessConfinement::WorkspaceWrite
    } else {
        HarnessConfinement::ReadOnly
    }
}

/// The session's confinement, witnessed with what the agent is told before its first prompt,
/// then the images sent with that prompt.
fn confined(
    input: &AgentInput,
    (mode, selected, unasked): (Option<&str>, bool, String),
    observer: &dyn AgentObserver,
) {
    let told = told(input);
    observer.on_event(&confinement_witness_told(
        mode,
        selected,
        unasked,
        told.as_deref(),
    ));
    vision_sent(input, observer);
}

/// The session opened on a seat whose `initialize` advertised image prompts (the client refuses
/// any other before `session/new`), and its first prompt is next: each `vision:` image it carries
/// is said sent, before any beat of the turn (spec 17 §Agent vision records).
fn vision_sent(input: &AgentInput, observer: &dyn AgentObserver) {
    for image in &input.vision {
        observer.on_event(&AgentEvent::VisionSent {
            vision_image: image.record.clone(),
        });
    }
}

/// The session's confinement as the NEP-0007 witness frame (`permit_checked`,
/// plane `agent`), journaled before any ask: WHICH mode the harness runs under
/// and what it still does without asking. `confine` when the client selected a
/// measured mode and read it back; `unmeasured` when only the harness's own
/// mode could be observed — the residual then names that nothing is selected.
/// Followed by the boundary the agent was told before its first prompt, word for
/// word, when it was told one ([`told`]).
fn confinement_witness_told(
    mode: Option<&str>,
    selected: bool,
    unasked: String,
    told: Option<&str>,
) -> AgentEvent {
    let why = match told {
        Some(told) => format!("{unasked} Told to the agent before its first prompt: «{told}»"),
        None => unasked,
    };
    AgentEvent::PermissionJudged {
        plane: "agent",
        gate: format!("session mode · {}", mode.unwrap_or("<none advertised>")),
        decision: if selected { "confine" } else { "unmeasured" },
        why,
        tool_call_id: None,
    }
}

/// A client call the harness made that this client refused: a method it does not
/// offer (no fs and no terminal capability is ever advertised), or a permission
/// asked before the session was confined or, `after_the_turn`, while the session
/// closes. Witnessed as a deny on the plane it would have exercised.
fn refused_call_witness(method: String, after_the_turn: bool) -> AgentEvent {
    if method == "session/request_permission" && after_the_turn {
        return AgentEvent::PermissionJudged {
            plane: "agent",
            gate: method,
            decision: "deny",
            why: settle::REFUSED_AFTER_THE_TURN.to_owned(),
            tool_call_id: None,
        };
    }
    if method == "session/request_permission" {
        return AgentEvent::PermissionJudged {
            plane: "agent",
            gate: method,
            decision: "deny",
            why: "a permission asked before the prompt is answered `cancelled`: nothing is \
                  granted before the session holds its confinement"
                .to_owned(),
            tool_call_id: None,
        };
    }
    let plane = if method.starts_with("fs/") {
        "fs"
    } else if method.starts_with("terminal/") {
        "exec"
    } else {
        "agent"
    };
    AgentEvent::PermissionJudged {
        plane,
        gate: method,
        decision: "deny",
        why: "Nika offers the harness no client fs or terminal method: the call is refused \
              on the wire (JSON-RPC method not found), never served"
            .to_owned(),
        tool_call_id: None,
    }
}

/// Persist only bytes received on the wire. The receipt is published BEFORE the
/// store is awaited, so a cancelled put still leaves `storage: unconfirmed`; the
/// store's answer follows as `HarnessImageStored`. A failed store is a permanent
/// failure, never a second generation. Returns the received image (its bytes kept for
/// a declared `images:`), or `None` for a path-only report, which is never opened.
async fn store_image(
    mut image: nika_kernel::ai::harness::HarnessImage,
    store: Option<&Arc<dyn crate::spill::SpillStoreDyn>>,
    observer: &dyn AgentObserver,
) -> Result<Option<crate::harness_images::ReceivedImage>, VerbAgentError> {
    let Some(data) = image.data.take() else {
        observer.on_event(&AgentEvent::HarnessImageObserved { image });
        return Ok(None);
    };
    let received = crate::harness_images::ReceivedImage::of(&image, data.clone());
    let tool_call_id = image.tool_call_id.clone();
    // An image a call carried is image activity; one read from the session folder came with
    // no call, and its key is never a call's id.
    if image.folder.is_none() {
        observer.on_event(&AgentEvent::HarnessImageActivity {
            tool_call_id: tool_call_id.clone(),
        });
    }
    observer.on_event(&AgentEvent::HarnessImageObserved { image });
    // The blob's type is the one read from the bytes, never the one declared with them.
    let mime_type = received.mime_type.unwrap_or("application/octet-stream");
    let stored = match store {
        Some(store) => store
            .put(data, mime_type)
            .await
            .map_err(|error| format!("image bytes were received but could not be stored: {error}")),
        None => Err("image bytes were received but no image blob store is configured".into()),
    };
    observer.on_event(&AgentEvent::HarnessImageStored {
        tool_call_id,
        stored: stored.clone(),
    });
    stored
        .map(|_| Some(received))
        .map_err(|reason| harness_err(HarnessError::Refused { reason }, false))
}

/// The seat's root `cwd`, as named and, when it differs, with its links resolved: the spellings
/// an ask's absolute paths may name it by.
fn session_roots(cwd: &std::path::Path) -> Vec<String> {
    let mut roots = vec![cwd.to_string_lossy().into_owned()];
    // The seat's own process resolves its root through the OS, not through Nika's fs seam: its
    // spelling with links resolved is read the same way, path identity only.
    let real = std::fs::canonicalize(cwd); // seam-bypass-ok: the seat's root as the OS resolves it
    if let Ok(real) = real {
        let real = real.to_string_lossy().into_owned();
        if !roots.contains(&real) {
            roots.push(real);
        }
    }
    roots
}

/// The judged facts of one ask beat, with its question and reply lane (B5): a plain ask's
/// kind, paths, command and URL; an escalation's beside the network target and
/// the sandbox widening it asks, which no grant covers. `None` for every other beat.
fn asked(event: HarnessEvent) -> Option<(HarnessAskFacts, String, PermissionReply)> {
    match event {
        HarnessEvent::PermissionAsked {
            question,
            reply,
            kind,
            locations,
            command,
            url,
            search,
            command_prose,
        } => {
            let host = url.as_deref().and_then(web::host_of);
            let facts = HarnessAskFacts::new()
                .with_kind(kind)
                .with_locations(locations)
                .with_command(command)
                .with_url(url)
                .with_host(host)
                .with_search(search)
                .with_command_prose(command_prose);
            Some((facts, question, reply))
        }
        HarnessEvent::EscalationAsked {
            question,
            reply,
            kind,
            command,
            command_prose,
            url,
            locations,
            escalation,
        } => {
            let facts = HarnessAskFacts::new()
                .with_kind(kind)
                .with_locations(locations)
                .with_command(command)
                .with_command_prose(command_prose)
                .with_url(url)
                .with_network(escalation.network)
                .with_widens(escalation.widens)
                .with_mcp(escalation.mcp)
                .with_escalated_command(escalation.escalated_command)
                .with_unverifiable(escalation.unverifiable)
                .with_refusal(escalation.refusal)
                .with_source(escalation.source)
                .with_destination(escalation.destination);
            Some((facts, question, reply))
        }
        _ => None,
    }
}

/// The witness `gate` label for one ask — what the bridge judged, in
/// one string (the MCP tool call · the network target · the widening ·
/// a command run outside the sandbox · the program · the paths · the
/// kind): an auditor reads WHICH authority was exercised without
/// re-parsing wire facts.
fn gate_label(facts: &HarnessAskFacts) -> String {
    let kind = shown::kind(facts.kind.as_deref());
    // Nothing of an ask whose program or host is shaped like a key is ever written.
    if shown::suspect(facts) {
        return format!("{kind} · shaped like a key");
    }
    if let Some(call) = &facts.mcp {
        return format!("mcp · {}", shown::escaped(call));
    }
    if let Some(target) = &facts.network {
        return format!("network · {}", shown::network(target));
    }
    if let Some(widens) = &facts.widens {
        return format!("sandbox · {}", shown::escaped(widens));
    }
    if facts.escalated_command.is_some() {
        return "sandbox · command".to_owned();
    }
    if facts.unverifiable.is_some() {
        return format!("unverifiable · {kind}");
    }
    match facts.kind.as_deref() {
        // The program and the hosts its URLs reach, never the command's words.
        Some("execute") => match shown::command(facts) {
            Some(command) => format!("execute · {command}"),
            None => "execute · <no command>".to_owned(),
        },
        Some("read" | "search" | "edit" | "delete" | "move") => {
            format!("{kind} · {}", shown::paths(facts).unwrap_or_default())
        }
        // A fetch's host as the WHATWG parser reads it, a web search's length: never the URL
        // or the query.
        Some("fetch") => match (&facts.host, &facts.url, &facts.search) {
            (Some(host), _, _) => format!("fetch · {}", shown::escaped(host)),
            (None, Some(_), _) => "fetch · <a URL with no http(s) host>".to_owned(),
            (None, None, Some(query)) => {
                format!("web search · {} characters", query.chars().count())
            }
            (None, None, None) => "fetch · <no url>".to_owned(),
        },
        _ => kind.to_owned(),
    }
}

/// A turn's outcome → its output. Under a declaration the selection is exact: a model or an
/// effort the agent moved after it was applied refuses; on a repair turn that refusal keeps the
/// first turn's message ([`crate::harness_repair::SchemaRepair::refused`]).
fn turn_output(
    outcome: nika_kernel::ai::harness::HarnessOutcome,
    input: &AgentInput,
    typed: bool,
    repair: &crate::harness_repair::SchemaRepair<'_>,
) -> Result<AgentOutput, VerbAgentError> {
    // A turn stopped at the runtime's request is never a value, whatever else it holds: its
    // failure keeps its text (or, during a repair, the first turn's message).
    if crate::harness_stop::asked(input) {
        return Err(repair.refused(crate::harness_stop::stopped(&outcome)));
    }
    if typed && let Some(refusal) = outcome.selection.moved_refusal() {
        return Err(repair.refused(harness_err(refusal, typed)));
    }
    if let Some(stopped) = crate::harness_turn::stopped(&outcome) {
        return Err(repair.refused(stopped));
    }
    Ok(completed_output(outcome, input))
}

/// The terminal beat → the pre-shaped honest `AgentOutput` (extracted
/// under the fn-length law): the tokens are the counts the adapter reported, weighed like a
/// native turn's, and unknown when it reported none or their weight overflows a count
/// (`seat.usage_source`) · `model_resolved`
/// stays None (it is the requested name and a pricing key) · the model the harness REPORTED
/// rides as `model_reported` with its provenance, and the selection keeps the configured
/// model apart from the one the adapter reported for its answer: nothing here is "served"
/// (A-2/A-7).
fn completed_output(
    mut outcome: nika_kernel::ai::harness::HarnessOutcome,
    input: &AgentInput,
) -> AgentOutput {
    use nika_kernel::ai::harness::ModelProvenance;
    let selection = input.requirement.as_ref().map(|requirement| {
        let (configured, source) = crate::harness_turn::configured(&outcome);
        crate::selection::harness_evidence(
            requirement,
            input.model.clone(),
            configured,
            source.map(ModelProvenance::as_str),
            &outcome.selection,
        )
        .with_responder(
            crate::harness_turn::attested(&outcome),
            ModelProvenance::AdapterUsageUpdate.as_str(),
        )
    });
    let weight = crate::harness_turn::weight_of(outcome.usage.as_ref());
    if weight.is_none() {
        // Counts that cannot be weighed are no counts: unknown, never a saturated number.
        outcome.usage = None;
        outcome.usage_source = None;
    }
    let mut seat = crate::harness_turn::report(&outcome, input);
    let text = crate::harness_turn::value_of(outcome.output, &mut seat, input.schema.is_some());
    let mut out = AgentOutput::new(
        AgentValue::Text(text),
        AgentStopReason::Completed,
        1,
        weight.unwrap_or(0),
    );
    if let Some(usage) = outcome.usage {
        out.usage = usage;
    }
    out.model_reported = outcome.observed_model;
    out.model_reported_source = outcome.observed_model_source;
    out.selection = selection;
    out.seat = Some(seat);
    out
}

/// Judge ONE ask and answer it (the B5 bridge's heart): inside the
/// grants → `AllowOnce` + the witness; outside → the operator's verdict on
/// THIS ask (its ticket spent) or the gate error that pauses the run.
/// Every decision rides the observer as `PermissionJudged` (NEP-0007's
/// harness row).
fn bridge_ask(
    (gate, judged): (String, HarnessGate),
    question: String,
    reply: PermissionReply,
    gate_answer: &mut Option<GateAnswer>,
    observer: &dyn AgentObserver,
) -> Result<(), VerbAgentError> {
    let tool_call_id = reply.tool_call_id().map(str::to_owned);
    match judged {
        // Settled by the grants: the harness is told no and goes on; no operator answer
        // reopens it, and none is spent on it.
        HarnessGate::Refused { plane, why } => {
            observer.on_event(&AgentEvent::PermissionJudged {
                plane,
                gate,
                decision: "deny",
                why,
                tool_call_id: tool_call_id.clone(),
            });
            reply.respond(PermissionDecision::Deny);
        }
        HarnessGate::Inside { plane, why } => {
            observer.on_event(&AgentEvent::PermissionJudged {
                plane,
                gate,
                decision: "allow",
                why,
                tool_call_id: tool_call_id.clone(),
            });
            reply.respond(PermissionDecision::AllowOnce);
        }
        HarnessGate::Outside { plane, why } => {
            // The person's answer is read only for the ask it was given to: another ask
            // escalates, and the answer stays unspent.
            let verdict = (gate_answer.as_ref()).map(|answer| answer.verdict_on(&question));
            let (granted, why) = match verdict {
                Some(Ok(granted)) => (granted, why),
                unanswered => {
                    observer.on_event(&AgentEvent::PermissionJudged {
                        plane,
                        gate,
                        decision: "escalate",
                        why: match unanswered {
                            Some(Err(unspent)) => format!("{why} · {unspent}"),
                            _ => why.clone(),
                        },
                        tool_call_id: tool_call_id.clone(),
                    });
                    drop(reply);
                    return Err(VerbAgentError::HarnessGate {
                        question,
                        detail: why,
                        spend: Box::default(),
                    });
                }
            };
            // One answer, one ask. Spent for the whole task: the runtime never re-arms it for
            // a replay.
            *gate_answer = None;
            observer.on_event(&AgentEvent::GateAnswerSpent);
            let (decision, word, told) = if granted {
                ("allow", "granted", PermissionDecision::AllowOnce)
            } else {
                ("deny", "denied", PermissionDecision::Deny)
            };
            observer.on_event(&AgentEvent::PermissionJudged {
                plane,
                gate,
                decision,
                why: format!("operator {word} at the gate (--answer) · {why}"),
                tool_call_id: tool_call_id.clone(),
            });
            reply.respond(told);
        }
        // A verdict this bridge does not know: told no, fail-closed.
        other => {
            observer.on_event(&crate::harness_stop::refused(
                gate,
                &other,
                "a verdict this bridge does not know: the harness is told no and goes on",
                tool_call_id.as_deref(),
            ));
            reply.respond(PermissionDecision::Deny);
        }
    }
    Ok(())
}

/// Harness failures speak the verb's inference-family error — the
/// provider seam's own class (a harness IS this task's provider). The
/// spend box stays empty, as no meter priced the seat: what its adapter
/// reported of a failed task's prompts rides the observer instead
/// (`AgentEvent::HarnessTurnFailed`, [`crate::harness_turn::SessionSpent`]).
///
/// TRANSIENCE SURVIVES THE WRAP (review 2026-08-06): collapsing every
/// variant into `ProviderError::Other` lost it — `Other` is never
/// transient, so a retryable session death (a transport hiccup the
/// harness itself calls transient) arrived at the retry layer as
/// permanent, and the workflow's automatic retry silently stopped
/// working. A transient harness failure now rides the ONE provider
/// variant that carries the same verdict (a 5xx-class `Api`), so
/// `is_transient()` reads the same on both sides of the seam.
///
/// Under an AUTHORED access requirement (`typed`) the harness keeps its own
/// typed class instead ([`VerbAgentError::Harness`]): the record details the
/// class and its diagnostic number (NIKA-1803/1804/1805); the task's code and
/// the transience are the same as without one.
fn harness_err(e: HarnessError, typed: bool) -> VerbAgentError {
    if typed {
        return VerbAgentError::Harness {
            source: e,
            spend: Box::default(),
        };
    }
    let source = if e.is_transient() {
        nika_kernel::ProviderError::Api {
            status: 503,
            message: e.to_string(),
        }
    } else {
        nika_kernel::ProviderError::Other {
            reason: e.to_string(),
        }
    };
    VerbAgentError::Inference {
        source,
        spend: Box::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::pin::Pin;
    use std::sync::Mutex;
    use std::task::{Context, Poll};

    use nika_error::traits::NikaErrorCode as _;
    use nika_kernel::ai::harness::{HarnessEventStream, HarnessOutcome, PermissionReply};

    /// The bridge's escalation asks (network · sandbox widening).
    mod escalation;

    /// The web asks the grants settle (a web search · a fetch whose host was read).
    mod web_asks;

    /// The commands the grants settle, and the boundary the agent is told first.
    mod exec_asks;

    async fn run_on_harness(
        seat: &HarnessSeat,
        input: AgentInput,
        observer: &dyn AgentObserver,
    ) -> Result<AgentOutput, VerbAgentError> {
        super::run_on_harness(seat, input, observer, None)
            .await
            .map(|run| run.output)
    }

    #[tokio::test]
    async fn received_image_bytes_are_stored_beside_text_and_never_inlined() {
        let blob = Arc::new(ReceivingImageStore::default());
        let store: Arc<dyn crate::spill::SpillStoreDyn> = blob.clone();
        let bytes = bytes::Bytes::from(vec![7; 1024 * 1024]);
        let mut image = nika_kernel::ai::harness::HarnessImage::new("image-1");
        image.data = Some(bytes.clone());
        image.received_bytes = Some(bytes.len() as u64);
        image.mime_type = Some("image/png".into());
        image.sha256 = Some("wire-received-digest".into());
        image.reported_saved_path = Some("/outside/not-to-be-opened.png".into());
        let seat = seat_with(vec![
            HarnessEvent::ImageObserved {
                image: Box::new(image),
            },
            completed("unchanged text"),
        ]);
        let observer = VecObserver::default();
        let run = super::run_on_harness(&seat, AgentInput::new("draw"), &observer, Some(&store))
            .await
            .unwrap();
        assert_eq!(run.output.output, AgentValue::Text("unchanged text".into()));
        assert_eq!(
            run.received.len(),
            1,
            "the received bytes ride beside the output"
        );
        assert_eq!(run.received[0].bytes, bytes, "the very bytes received");
        let events = observer.0.lock().unwrap().clone();
        let at = |pred: fn(&AgentEvent) -> bool| events.iter().position(pred).unwrap();
        let receipt_at = at(|e| matches!(e, AgentEvent::HarnessImageObserved { .. }));
        let stored = at(|e| matches!(e, AgentEvent::HarnessImageStored { .. }));
        assert!(
            receipt_at < stored,
            "the receipt precedes the store's answer"
        );
        let mut receipt = events[receipt_at].clone();
        let image = receipt.harness_image().unwrap().clone();
        assert!(image.data.is_none(), "no bytes enter the observer/journal");
        assert_eq!(image.observation()["storage"], "unconfirmed");
        assert_eq!(image.observation()["file_verified"], false);
        assert!(image.observation().to_string().len() < 1024);
        assert!(
            receipt.settle_image(&events[stored]),
            "the answer settles its receipt"
        );
        let settled = receipt.harness_image().unwrap();
        assert_eq!(settled.observation()["storage"], "stored");
        let metadata = settled.stored_blob.clone().unwrap();
        assert_eq!(metadata.size, bytes.len() as u64);
        assert_eq!(metadata.hash, "fixture-blob");
        assert_eq!(blob.0.lock().unwrap().as_ref(), Some(&bytes));
        assert!(
            !observer
                .0
                .lock()
                .unwrap()
                .iter()
                .any(|event| matches!(event, AgentEvent::PermissionJudged { .. }))
        );
    }

    /// A store whose put never answers: the controlled stand-in for a put a
    /// task timeout cancels. It records that the put was entered.
    #[derive(Default)]
    struct PendingImageStore(std::sync::atomic::AtomicBool);
    impl crate::spill::SpillStoreDyn for PendingImageStore {
        fn put(
            &self,
            _: bytes::Bytes,
            _: &'static str,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<nika_kernel::BlobMetadata, nika_kernel::BlobError>>
                    + Send
                    + '_,
            >,
        > {
            self.0.store(true, std::sync::atomic::Ordering::SeqCst);
            Box::pin(std::future::pending())
        }
    }

    #[tokio::test]
    async fn a_cancelled_put_keeps_the_received_receipt_with_unconfirmed_storage() {
        let pending = Arc::new(PendingImageStore::default());
        let store: Arc<dyn crate::spill::SpillStoreDyn> = pending.clone();
        let mut image = nika_kernel::ai::harness::HarnessImage::new("image-1");
        image.data = Some(bytes::Bytes::from_static(b"received"));
        image.received_bytes = Some(8);
        image.sha256 = Some("wire-received-digest".into());
        let seat = seat_with(vec![
            HarnessEvent::ImageObserved {
                image: Box::new(image),
            },
            completed("never reached"),
        ]);
        let observer = VecObserver::default();
        let mut cx = Context::from_waker(std::task::Waker::noop());
        let mut run = Box::pin(super::run_on_harness(
            &seat,
            AgentInput::new("draw"),
            &observer,
            Some(&store),
        ));
        assert!(
            run.as_mut().poll(&mut cx).is_pending(),
            "the put never answers"
        );
        assert!(
            pending.0.load(std::sync::atomic::Ordering::SeqCst),
            "the put was entered"
        );
        drop(run); // the task timeout's cancellation
        let events = observer.0.lock().unwrap();
        let receipt = events
            .iter()
            .find_map(AgentEvent::harness_image)
            .expect("the received bytes kept their receipt");
        assert_eq!(receipt.received_bytes, Some(8));
        assert_eq!(receipt.observation()["storage"], "unconfirmed");
        assert_eq!(
            receipt.observation()["received_sha256"],
            "wire-received-digest"
        );
        assert!(receipt.data.is_none() && receipt.stored_blob.is_none());
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, AgentEvent::HarnessImageStored { .. })),
            "no store answer is invented"
        );
        assert!(
            events.iter().any(AgentEvent::is_harness_image),
            "replay stays vetoed"
        );
    }

    #[derive(Default)]
    struct ReceivingImageStore(Mutex<Option<bytes::Bytes>>);
    impl crate::spill::SpillStoreDyn for ReceivingImageStore {
        fn put(
            &self,
            data: bytes::Bytes,
            mime: &'static str,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<nika_kernel::BlobMetadata, nika_kernel::BlobError>>
                    + Send
                    + '_,
            >,
        > {
            let size = data.len() as u64;
            *self.0.lock().unwrap() = Some(data);
            Box::pin(async move { Ok(nika_kernel::BlobMetadata::new("fixture-blob", mime, size)) })
        }
    }

    struct RefusingImageStore;
    impl crate::spill::SpillStoreDyn for RefusingImageStore {
        fn put(
            &self,
            _: bytes::Bytes,
            _: &'static str,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<nika_kernel::BlobMetadata, nika_kernel::BlobError>>
                    + Send
                    + '_,
            >,
        > {
            Box::pin(async {
                Err(nika_kernel::BlobError::Io {
                    reason: "fixture refused".into(),
                })
            })
        }
    }

    #[tokio::test]
    async fn missing_or_failed_store_never_turns_received_image_into_success() {
        let refused: Arc<dyn crate::spill::SpillStoreDyn> = Arc::new(RefusingImageStore);
        for store in [None, Some(&refused)] {
            let mut image = nika_kernel::ai::harness::HarnessImage::new("image-1");
            image.data = Some(bytes::Bytes::from_static(b"fixture"));
            image.received_bytes = Some(7);
            let seat = seat_with(vec![
                HarnessEvent::ImageObserved {
                    image: Box::new(image),
                },
                completed("must not succeed"),
            ]);
            let observer = VecObserver::default();
            let error = super::run_on_harness(&seat, AgentInput::new("draw"), &observer, store)
                .await
                .unwrap_err();
            assert!(!error.is_transient());
            let events = observer.0.lock().unwrap();
            assert!(
                events
                    .iter()
                    .any(|event| matches!(event, AgentEvent::HarnessImageActivity { .. }))
            );
            assert!(events.iter().any(|event| matches!(event, AgentEvent::HarnessImageObserved { image } if image.received_bytes == Some(7) && image.stored_blob.is_none() && image.data.is_none())));
            assert!(events.iter().any(|event| matches!(event, AgentEvent::HarnessImageStored { stored: Err(reason), .. } if reason.contains("received"))));
        }
    }

    /// A scripted backend: plays a fixed event tape (permission
    /// verdicts are recorded by the reply closures the tape carries).
    struct TapeBackend {
        tape: Mutex<Vec<HarnessEvent>>,
    }

    struct TapeStream {
        tape: Vec<HarnessEvent>,
    }

    impl futures_core::Stream for TapeStream {
        type Item = Result<HarnessEvent, HarnessError>;
        fn poll_next(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
            if self.tape.is_empty() {
                Poll::Ready(None)
            } else {
                Poll::Ready(Some(Ok(self.tape.remove(0))))
            }
        }
    }

    impl DynAgentBackend for TapeBackend {
        fn run_agent_boxed(
            &self,
            _request: HarnessRequest,
        ) -> Pin<Box<dyn Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>>
        {
            let tape = std::mem::take(&mut *self.tape.lock().expect("tape lock"));
            Box::pin(async move { Ok(Box::pin(TapeStream { tape }) as HarnessEventStream) })
        }
    }

    use core::future::Future;

    #[tokio::test]
    async fn harness_image_is_observed_beside_unchanged_text_without_permission_fabrication() {
        let mut image = nika_kernel::ai::harness::HarnessImage::new("image-1");
        image.reported_saved_path = Some("/unverified.png".into());
        let observer = VecObserver::default();
        let seat = seat_with(vec![
            HarnessEvent::ImageActivityObserved {
                tool_call_id: "image-1".into(),
            },
            HarnessEvent::ImageObserved {
                image: Box::new(image.clone()),
            },
            HarnessEvent::Completed {
                outcome: Box::new(HarnessOutcome::new("unchanged text")),
            },
        ]);
        let out = run_on_harness(&seat, AgentInput::new("draw"), &observer)
            .await
            .unwrap();
        assert_eq!(out.output, AgentValue::Text("unchanged text".into()));
        let events = observer.0.lock().unwrap();
        assert!(matches!(
            &events[0],
            AgentEvent::HarnessImageActivity { .. }
        ));
        assert!(
            matches!(&events[1], AgentEvent::HarnessImageObserved { image: seen } if seen == &image)
        );
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, AgentEvent::PermissionJudged { .. })),
            "a result is never an invented permission witness"
        );
    }

    /// A seat's notice is its word to the person, never the value: it reaches the observer
    /// with its exact fields, the value is the text alone, and the seat's report counts every
    /// notice of the turn, those the backend did not surface included.
    #[tokio::test]
    async fn a_seat_notice_reaches_the_observer_and_the_report_counts_every_one() {
        use nika_kernel::ai::harness::{HarnessNotice, NoticeSeverity};
        let notice = HarnessNotice::new(NoticeSeverity::Warning, "Auto mode unavailable")
            .unwrap()
            .with_description(
                "The selected model does not support Auto mode; using Accept edits instead.",
            );
        let mut outcome = HarnessOutcome::new("{\"title\": \"Anchoring\"}");
        outcome.notices = 17;
        let observer = VecObserver::default();
        let seat = seat_with(vec![
            HarnessEvent::Notice {
                notice: notice.clone(),
            },
            HarnessEvent::Completed {
                outcome: Box::new(outcome),
            },
        ]);
        let out = run_on_harness(&seat, AgentInput::new("go"), &observer)
            .await
            .unwrap();
        assert_eq!(
            out.output,
            AgentValue::Text("{\"title\": \"Anchoring\"}".into())
        );
        assert_eq!(out.seat.map(|seat| seat.notices), Some(17));
        assert_eq!(
            *observer.0.lock().unwrap(),
            [AgentEvent::HarnessNotice { notice }]
        );
    }

    /// A recording observer — the bridge's witness decisions under test.
    #[derive(Default)]
    struct VecObserver(Mutex<Vec<AgentEvent>>);

    impl AgentObserver for VecObserver {
        fn on_event(&self, event: &AgentEvent) {
            self.0.lock().expect("observer lock").push(event.clone());
        }
    }

    fn seat_with(tape: Vec<HarnessEvent>) -> HarnessSeat {
        let backend = TapeBackend {
            tape: Mutex::new(tape),
        };
        HarnessSeat::new(Arc::new(backend), "/tmp")
    }

    /// The declared write grants decide the confinement: no
    /// `fs.write` (or no permits at all, zero authority) holds the session
    /// read-only; any write grant admits workspace-write — never more.
    #[test]
    fn the_confinement_follows_the_declared_write_grants() {
        use nika_schema::types::{ExecPermit, FsPermits, Permits};
        let mut exec_only = Permits::new();
        exec_only.exec = Some(ExecPermit::Any);
        let mut reads = Permits::new();
        reads.fs = Some(FsPermits::new(vec!["src/**".to_owned()], Vec::new()));
        let mut writes = Permits::new();
        writes.fs = Some(FsPermits::new(Vec::new(), vec!["out/**".to_owned()]));
        for (permits, expected) in [
            (None, HarnessConfinement::ReadOnly),
            (Some(Permits::new()), HarnessConfinement::ReadOnly),
            (Some(exec_only), HarnessConfinement::ReadOnly),
            (Some(reads), HarnessConfinement::ReadOnly),
            (Some(writes), HarnessConfinement::WorkspaceWrite),
        ] {
            assert_eq!(confinement_for(permits.as_ref()), expected, "{permits:?}");
        }
    }

    /// A backend recording every request it receives, then completing.
    struct RecordingBackend(Mutex<Vec<HarnessRequest>>);

    impl DynAgentBackend for RecordingBackend {
        fn run_agent_boxed(
            &self,
            request: HarnessRequest,
        ) -> Pin<Box<dyn Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>>
        {
            self.0.lock().expect("requests").push(request);
            let tape = vec![completed("done")];
            Box::pin(async move { Ok(Box::pin(TapeStream { tape }) as HarnessEventStream) })
        }
    }

    /// The session the verb opens is rooted at the seat (the
    /// admitted project) and REQUIRES the confinement its permits project —
    /// the old request carried no confinement at all, so the harness kept
    /// whatever self-approving mode it started in.
    #[tokio::test]
    async fn the_session_request_carries_the_seat_root_and_the_confinement() {
        let backend = Arc::new(RecordingBackend(Mutex::new(Vec::new())));
        let seat = HarnessSeat::new(backend.clone(), "/work/project");
        let mut input = AgentInput::new("go");
        input.permits = Some({
            let mut p = nika_schema::types::Permits::new();
            p.fs = Some(nika_schema::types::FsPermits::new(
                Vec::new(),
                vec!["./out/report.md".to_owned()],
            ));
            p
        });
        run_on_harness(&seat, input, &crate::NoopObserver)
            .await
            .expect("completes");
        run_on_harness(&seat, AgentInput::new("go"), &crate::NoopObserver)
            .await
            .expect("completes");
        let requests = backend.0.lock().expect("requests");
        let seen: Vec<_> = requests
            .iter()
            .map(|r| (r.cwd.clone(), r.confinement))
            .collect();
        assert_eq!(
            seen,
            [
                (
                    std::path::PathBuf::from("/work/project"),
                    Some(HarnessConfinement::WorkspaceWrite)
                ),
                (
                    std::path::PathBuf::from("/work/project"),
                    Some(HarnessConfinement::ReadOnly)
                ),
            ]
        );
    }

    /// Spec 17 §Harness sessions · every session the verb opens asks to be announced, and the
    /// session a seat announces reaches the observer as it came.
    #[tokio::test]
    async fn the_session_a_seat_opened_reaches_the_observer() {
        let backend = Arc::new(RecordingBackend(Mutex::new(Vec::new())));
        let seat = HarnessSeat::new(backend.clone(), "/work/project");
        run_on_harness(&seat, AgentInput::new("go"), &crate::NoopObserver)
            .await
            .expect("completes");
        assert!(backend.0.lock().expect("requests")[0].announce_session);

        let session = nika_kernel::ai::harness::HarnessSession::new("s-42");
        let seat = seat_with(vec![
            HarnessEvent::SessionOpened {
                session: session.clone(),
            },
            completed("done"),
        ]);
        let observer = VecObserver::default();
        run_on_harness(&seat, AgentInput::new("go"), &observer)
            .await
            .expect("completes");
        let events = observer.0.lock().expect("observer");
        let opened: Vec<_> = (events.iter())
            .filter_map(|event| match event {
                AgentEvent::HarnessSessionOpened { session } => Some(session),
                _ => None,
            })
            .collect();
        assert_eq!(opened, [&session]);
    }

    /// The confinement the session settled and a client method it
    /// was refused both ride the `permit_checked` witness, BEFORE the outcome.
    #[tokio::test]
    async fn the_session_confinement_and_a_refused_client_call_are_witnessed() {
        let seat = seat_with(vec![
            HarnessEvent::SessionConfined {
                mode: Some("read-only".to_owned()),
                selected: true,
                unasked: "reads any file without asking".to_owned(),
            },
            HarnessEvent::ClientCallRefused {
                method: "fs/write_text_file".to_owned(),
            },
            HarnessEvent::ClientCallRefused {
                method: "terminal/create".to_owned(),
            },
            HarnessEvent::ClientCallRefused {
                method: "session/request_permission".to_owned(),
            },
            HarnessEvent::SessionConfined {
                mode: None,
                selected: false,
                unasked: "no mode to select".to_owned(),
            },
            completed("done"),
        ]);
        let observer = VecObserver::default();
        run_on_harness(&seat, AgentInput::new("go"), &observer)
            .await
            .expect("completes");
        let judged: Vec<(&str, String, &str, String)> = observer
            .0
            .lock()
            .expect("observer")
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
            .collect();
        assert_eq!(judged.len(), 5, "{judged:?}");
        assert_eq!(
            (judged[0].0, judged[0].1.as_str(), judged[0].2),
            ("agent", "session mode · read-only", "confine")
        );
        assert_eq!(judged[0].3, "reads any file without asking");
        assert_eq!(
            (judged[1].0, judged[1].1.as_str(), judged[1].2),
            ("fs", "fs/write_text_file", "deny")
        );
        assert!(judged[1].3.contains("never served"), "{}", judged[1].3);
        assert_eq!(
            (judged[2].0, judged[2].1.as_str(), judged[2].2),
            ("exec", "terminal/create", "deny")
        );
        assert_eq!(
            (judged[3].0, judged[3].1.as_str(), judged[3].2),
            ("agent", "session/request_permission", "deny")
        );
        assert!(judged[3].3.contains("before the prompt"), "{}", judged[3].3);
        assert_eq!(
            (judged[4].0, judged[4].1.as_str(), judged[4].2),
            ("agent", "session mode · <none advertised>", "unmeasured")
        );
    }

    /// The witness label names WHAT was judged (mutation-killers for
    /// `gate_label` — an empty or constant label is a blind auditor).
    #[test]
    fn the_gate_label_names_the_fact() {
        let exec = HarnessAskFacts::new()
            .with_kind(Some("execute".to_owned()))
            .with_command(vec!["git".to_owned(), "status".to_owned()]);
        assert_eq!(gate_label(&exec), "execute · `git`");
        let prose = HarnessAskFacts::new()
            .with_kind(Some("execute".to_owned()))
            .with_command_prose(Some(
                "git status && curl https://x.example/a?k=v".to_owned(),
            ));
        assert_eq!(gate_label(&prose), "execute · a command in prose");
        let none = HarnessAskFacts::new().with_kind(Some("execute".to_owned()));
        assert_eq!(gate_label(&none), "execute · <no command>");
        let edit = HarnessAskFacts::new()
            .with_kind(Some("edit".to_owned()))
            .with_locations(vec!["a.rs".to_owned(), "b.rs".to_owned()]);
        assert_eq!(gate_label(&edit), "edit · a.rs, b.rs");
        let fetch = HarnessAskFacts::new()
            .with_kind(Some("fetch".to_owned()))
            .with_url(Some("https://u:p@x.sh/a?token=t".to_owned()))
            .with_host(Some("x.sh".to_owned()));
        assert_eq!(gate_label(&fetch), "fetch · x.sh");
        let no_url = HarnessAskFacts::new().with_kind(Some("fetch".to_owned()));
        assert_eq!(gate_label(&no_url), "fetch · <no url>");
        let think = HarnessAskFacts::new().with_kind(Some("think".to_owned()));
        assert_eq!(gate_label(&think), "think");
        let bare = HarnessAskFacts::new();
        assert_eq!(gate_label(&bare), "<undeclared>");
        // What an ask reaches beyond its kind names the gate first.
        let net = HarnessAskFacts::new()
            .with_kind(Some("execute".to_owned()))
            .with_command(vec!["curl".to_owned()])
            .with_network(Some("socks5Tcp://exfil.example".to_owned()))
            .with_widens(Some("write /".to_owned()));
        assert_eq!(gate_label(&net), "network · socks5Tcp://exfil.example");
        let widened = HarnessAskFacts::new()
            .with_kind(Some("execute".to_owned()))
            .with_widens(Some("write /".to_owned()));
        assert_eq!(gate_label(&widened), "sandbox · write /");
        let mcp = HarnessAskFacts::new()
            .with_kind(Some("execute".to_owned()))
            .with_mcp(Some("server web".to_owned()));
        assert_eq!(gate_label(&mcp), "mcp · server web");
        let unsandboxed = HarnessAskFacts::new()
            .with_kind(Some("execute".to_owned()))
            .with_escalated_command(Some("curl -sS https://example.com".to_owned()));
        assert_eq!(gate_label(&unsandboxed), "sandbox · command");
        // Every network target is named by its host, two or more alike.
        let two = HarnessAskFacts::new()
            .with_kind(Some("other".to_owned()))
            .with_network(Some(
                "https://user:pw@a.example/x · socks5Tcp://b.example · c.example".to_owned(),
            ));
        assert_eq!(
            gate_label(&two),
            "network · https://a.example, socks5Tcp://b.example, c.example"
        );
    }

    /// The seat's Debug shows the cwd and never the backend (the
    /// `finish_non_exhaustive` shape — mutation-pinned).
    #[test]
    fn the_seat_debug_is_cwd_only_and_non_exhaustive() {
        let seat = seat_with(vec![]);
        let dbg = format!("{seat:?}");
        assert!(dbg.contains("/tmp"), "{dbg}");
        assert!(dbg.contains("HarnessSeat"), "{dbg}");
        assert!(dbg.contains(".."), "{dbg}");
    }

    fn completed(text: &str) -> HarnessEvent {
        HarnessEvent::Completed {
            outcome: Box::new(HarnessOutcome::new(text)),
        }
    }

    #[tokio::test]
    async fn the_one_door_native_choice_keeps_typed_repairs_on_the_provider() {
        use crate::tests::{rig, text_response};
        use nika_kernel_mock::{MockProvider, MockToolExecutor};

        let r = rig(
            MockProvider::new("mock")
                .enqueue_response(text_response("unfinished"))
                .enqueue_response(text_response(r#"{"score":7}"#)),
            MockToolExecutor::new(),
            Vec::new(),
        );
        let backend = Arc::new(TapeBackend {
            tape: Mutex::new(vec![completed("harness answer")]),
        });
        let verb = r
            .verb
            .with_harness_seat(HarnessSeat::new(backend.clone(), "/tmp"));
        let mut input = AgentInput::new("return a score");
        input.native_only = true;
        input.max_tokens_total = Some(15);
        input.schema = Some(serde_json::json!({"type":"object"}));
        let err = verb.run(input).await.expect_err("native token budget");
        assert!(matches!(
            err,
            VerbAgentError::MaxTokens {
                total_tokens: 15,
                ..
            }
        ));
        assert_eq!(r.provider.captured_requests().len(), 1);
        assert_eq!(backend.tape.lock().unwrap().len(), 1, "seat unused");

        // Negative control: an unpinned untyped task uses that same seat.
        let out = verb
            .run(AgentInput::new("finish"))
            .await
            .expect("seat runs");
        assert_eq!(out.output, AgentValue::Text("harness answer".to_owned()));
        assert!(backend.tape.lock().unwrap().is_empty());
        assert_eq!(r.provider.captured_requests().len(), 1);
    }

    /// `input` under a `permits:` block that grants nothing: an MCP approval pauses only where a
    /// block is declared (an absent one is zero authority).
    fn permitted(mut input: AgentInput) -> AgentInput {
        input.permits = Some(nika_schema::types::Permits::new());
        input
    }

    /// The harness's own MCP tool approval naming `server`, the one ask a person answers, whose
    /// reply closure records the verdict.
    fn mcp_ask(server: &str, verdicts: Arc<Mutex<Vec<PermissionDecision>>>) -> HarnessEvent {
        HarnessEvent::EscalationAsked {
            question: "no tool named · execute".to_owned(),
            reply: PermissionReply::new(Box::new(move |d| {
                verdicts.lock().expect("verdict lock").push(d);
            })),
            kind: Some("execute".to_owned()),
            command: Vec::new(),
            command_prose: None,
            url: None,
            locations: Vec::new(),
            escalation: nika_kernel::ai::harness::HarnessEscalation::new()
                .with_mcp(format!("server `{server}`, tool `run`")),
        }
    }

    /// A permission ask event whose reply closure records the verdict.
    fn ask(
        question: &str,
        kind: Option<&str>,
        command: Vec<String>,
        verdicts: Arc<Mutex<Vec<PermissionDecision>>>,
    ) -> HarnessEvent {
        HarnessEvent::PermissionAsked {
            question: question.to_owned(),
            reply: PermissionReply::new(Box::new(move |d| {
                verdicts.lock().expect("verdict lock").push(d);
            })),
            kind: kind.map(str::to_owned),
            locations: Vec::new(),
            command,
            url: None,
            search: None,
            command_prose: None,
        }
    }

    #[tokio::test]
    async fn a_completed_tape_yields_the_pre_shaped_honest_output() {
        let seat = seat_with(vec![
            HarnessEvent::MessageChunk {
                text: "partial".to_owned(),
            },
            completed("the harness answered"),
        ]);
        let out = run_on_harness(&seat, AgentInput::new("do it"), &crate::NoopObserver)
            .await
            .expect("a completed tape succeeds");
        let AgentValue::Text(text) = &out.output else {
            panic!("harness output is text in P3");
        };
        assert_eq!(text, "the harness answered");
        assert_eq!(out.turns, 1);
        assert_eq!(
            out.total_tokens, 0,
            "no usage reported → honest zero, never invented"
        );
        assert!(
            out.model_resolved.is_none(),
            "the pre-shaped None (pricing key absent)"
        );
        assert!(out.tools_cost_usd.is_none());
        assert!(out.model_reported.is_none(), "no identity invented");
        assert!(out.model_reported_source.is_none());
    }

    /// The identity the harness reported rides as observed, distinct from the
    /// requested model, and is never written into the requested/pricing slot.
    #[tokio::test]
    async fn an_observed_identity_is_kept_apart_from_the_requested_model() {
        for (observed, expected) in [(Some("gpt-observed"), Some("gpt-observed")), (None, None)] {
            let mut outcome = HarnessOutcome::new("answer");
            if let Some(model) = observed {
                outcome = outcome.with_observed_model(model);
                outcome.observed_model_source =
                    Some(nika_kernel::ai::harness::ModelProvenance::ConfirmedSelection);
            }
            let seat = seat_with(vec![HarnessEvent::Completed {
                outcome: Box::new(outcome),
            }]);
            let mut input = AgentInput::new("do it");
            input.model = Some("openai/requested".to_owned());
            let out = run_on_harness(&seat, input, &crate::NoopObserver)
                .await
                .expect("a completed tape succeeds");
            assert_eq!(out.model_reported.as_deref(), expected);
            assert_eq!(out.model_reported_source.is_some(), expected.is_some());
            assert!(
                out.model_resolved.is_none(),
                "requested name is not a served claim"
            );
        }
    }

    /// B5 · inside the grants, the bridge answers `AllowOnce` itself and
    /// witnesses the decision (the `permit_checked` channel's verb half).
    #[tokio::test]
    async fn an_ask_inside_the_grants_is_allowed_once_and_witnessed() {
        let verdicts = Arc::new(Mutex::new(Vec::new()));
        // An edit inside the write grant (a seat's shell command never is inside: refused).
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
        let observer = VecObserver::default();
        let out = run_on_harness(&seat_with(tape), input, &observer)
            .await
            .expect("an in-grants ask completes the run");
        let AgentValue::Text(text) = &out.output else {
            panic!("text output");
        };
        assert_eq!(text, "done");
        assert_eq!(
            verdicts.lock().expect("verdict lock").as_slice(),
            &[PermissionDecision::AllowOnce],
            "inside grants → AllowOnce (never allow_always · A-5)"
        );
        let events = observer.0.lock().expect("observer lock");
        assert!(
            events.iter().any(|e| matches!(
                e,
                AgentEvent::PermissionJudged {
                    plane: "fs",
                    decision: "allow",
                    ..
                }
            )),
            "the allow decision is witnessed: {events:?}"
        );
    }

    /// B5 · the one ask the grants cannot settle (one of the harness's own MCP tool calls), with
    /// NO operator answer: the run pauses (`HarnessGate` error), the question names the head and
    /// the call, and the reply lane was never answered — zero harness action before a human. An
    /// ask of a kind with no grant mapping is refused instead, never paused.
    #[tokio::test]
    async fn an_mcp_approval_pauses_with_its_question_and_any_other_ask_is_refused() {
        let verdicts = Arc::new(Mutex::new(Vec::new()));
        let tape = vec![
            ask(
                "run `rm -rf /`",
                Some("other"),
                Vec::new(),
                Arc::clone(&verdicts),
            ),
            mcp_ask("deploy", Arc::clone(&verdicts)),
            completed("never reached"),
        ];
        let observer = VecObserver::default();
        let err = run_on_harness(
            &seat_with(tape),
            permitted(AgentInput::new("try")),
            &observer,
        )
        .await
        .expect_err("an MCP approval pauses the run");
        let VerbAgentError::HarnessGate { question, .. } = &err else {
            panic!("the gate error is the pause branch, got {err:?}");
        };
        assert_eq!(
            question,
            "no tool named · execute: the harness's own MCP call server `deploy`, tool `run` · one call, \
             its arguments not known to Nika"
        );
        assert_eq!(
            err.nika_code(),
            nika_error::codes::NIKA_1806,
            "the gate speaks the access family's code"
        );
        assert_eq!(
            verdicts.lock().expect("verdict lock").as_slice(),
            &[PermissionDecision::Deny],
            "the `other` ask was refused, the approval NEVER answered"
        );
        let events = observer.0.lock().expect("observer lock");
        let decisions: Vec<(&str, &str)> = (events.iter())
            .filter_map(|e| match e {
                AgentEvent::PermissionJudged {
                    plane, decision, ..
                } => Some((*plane, *decision)),
                _ => None,
            })
            .collect();
        assert_eq!(decisions, [("agent", "deny"), ("tools", "escalate")]);
    }

    /// B5 · under an absent `permits:` block (zero authority), the MCP approval is refused,
    /// never put to a person, and no bound answer is spent on it.
    #[tokio::test]
    async fn an_mcp_approval_under_absent_permits_is_refused() {
        let verdicts = Arc::new(Mutex::new(Vec::new()));
        let tape = vec![mcp_ask("deploy", Arc::clone(&verdicts)), completed("done")];
        let mut input = AgentInput::new("try");
        input.gate_answer = Some(crate::GateAnswer::to_any_ask(true));
        let observer = VecObserver::default();
        run_on_harness(&seat_with(tape), input, &observer)
            .await
            .expect("a refused approval never pauses the run");
        assert_eq!(
            verdicts.lock().expect("verdict lock").as_slice(),
            &[PermissionDecision::Deny]
        );
        let events = observer.0.lock().expect("observer lock");
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, AgentEvent::GateAnswerSpent)),
            "{events:?}"
        );
    }

    /// B5 · the operator's bound `--answer` decides the MCP approval: `true` grants ONCE
    /// (witnessed as operator-granted), `false` denies.
    #[tokio::test]
    async fn the_operators_bound_answer_decides_the_ask() {
        for (answer, expected, word) in [
            (true, PermissionDecision::AllowOnce, "operator granted"),
            (false, PermissionDecision::Deny, "operator denied"),
        ] {
            let verdicts = Arc::new(Mutex::new(Vec::new()));
            let tape = vec![mcp_ask("deploy", Arc::clone(&verdicts)), completed("done")];
            let mut input = permitted(AgentInput::new("try"));
            input.gate_answer = Some(crate::GateAnswer::given_to(
                "no tool named · execute: the harness's own MCP call server `deploy`, tool `run` · one call, \
             its arguments not known to Nika",
                answer,
            ));
            let observer = VecObserver::default();
            run_on_harness(&seat_with(tape), input, &observer)
                .await
                .expect("an answered gate completes the run");
            assert_eq!(
                verdicts.lock().expect("verdict lock").as_slice(),
                &[expected],
                "answer={answer}"
            );
            let events = observer.0.lock().expect("observer lock");
            assert!(
                events.iter().any(|e| {
                    matches!(e, AgentEvent::PermissionJudged { why, .. } if why.contains(word))
                }),
                "the operator's verdict is witnessed as such ({word}): {events:?}"
            );
        }
    }

    /// B5 · the bound answer is CONSUMED by the first MCP approval: a second one pauses again
    /// rather than ride a stale grant (the human answered ONE question).
    #[tokio::test]
    async fn the_bound_answer_is_consumed_by_the_first_ask_only() {
        let verdicts = Arc::new(Mutex::new(Vec::new()));
        let tape = vec![
            mcp_ask("deploy", Arc::clone(&verdicts)),
            mcp_ask("clean", Arc::clone(&verdicts)),
            completed("never reached"),
        ];
        let mut input = permitted(AgentInput::new("try"));
        input.gate_answer = Some(crate::GateAnswer::to_any_ask(true));
        let observer = VecObserver::default();
        let err = run_on_harness(&seat_with(tape), input, &observer)
            .await
            .expect_err("the SECOND approval pauses again");
        let VerbAgentError::HarnessGate { question, .. } = &err else {
            panic!("the second ask hits the gate, got {err:?}");
        };
        assert_eq!(
            question,
            "no tool named · execute: the harness's own MCP call server `clean`, tool `run` · one call, \
             its arguments not known to Nika"
        );
        assert_eq!(
            verdicts.lock().expect("verdict lock").as_slice(),
            &[PermissionDecision::AllowOnce],
            "exactly ONE ask rode the operator's grant"
        );
    }

    #[tokio::test]
    async fn tools_refuse_with_a_witness() {
        let seat2 = seat_with(vec![completed("never reached")]);
        let tools_err = run_on_harness(
            &seat2,
            {
                let mut i = AgentInput::new("x");
                i.tools = vec!["nika:*".to_owned()];
                i
            },
            &crate::NoopObserver,
        )
        .await
        .expect_err("tools refuse on a harness");
        assert!(
            tools_err.to_string().contains("permission bridge"),
            "{tools_err}"
        );
    }

    #[tokio::test]
    async fn a_tape_without_completed_is_a_session_death() {
        let seat = seat_with(vec![HarnessEvent::MessageChunk {
            text: "then silence".to_owned(),
        }]);
        let err = run_on_harness(&seat, AgentInput::new("x"), &crate::NoopObserver)
            .await
            .expect_err("no Completed beat is an error");
        assert!(err.to_string().contains("without a Completed"), "{err}");
    }

    #[tokio::test]
    async fn harness_reported_usage_rides_the_output() {
        use nika_kernel::ai::harness::TokenUsage;
        let mut usage = TokenUsage::default();
        usage.input_tokens = 100;
        usage.output_tokens = 40;
        let outcome = HarnessOutcome::new("counted").with_usage(usage);
        let seat = seat_with(vec![HarnessEvent::Completed {
            outcome: Box::new(outcome),
        }]);
        let out = run_on_harness(&seat, AgentInput::new("x"), &crate::NoopObserver)
            .await
            .expect("completes");
        assert_eq!(out.total_tokens, 140);
        assert_eq!(out.usage.input_tokens, 100);
    }
}

#[cfg(test)]
mod transience_tests {
    use super::*;
    use nika_error::traits::NikaErrorCode as _;

    /// The review's finding (2026-08-06), pinned: a transient harness
    /// failure must STILL read transient after the wrap, or the retry
    /// layer silently stops retrying a recoverable disconnect.
    #[test]
    fn a_transient_harness_failure_stays_transient_through_the_wrap() {
        for typed in [false, true] {
            let session = HarnessError::Session {
                reason: "pipe closed".to_owned(),
            };
            assert!(session.is_transient(), "the harness calls this transient");
            let wrapped = harness_err(session, typed);
            assert!(
                wrapped.is_transient(),
                "and so must the verb error the retry layer reads (typed={typed})"
            );
        }
    }

    #[test]
    fn a_permanent_harness_failure_stays_permanent() {
        for typed in [false, true] {
            for e in [
                HarnessError::Unavailable {
                    reason: "binary absent".to_owned(),
                },
                HarnessError::Refused {
                    reason: "auth absent".to_owned(),
                },
            ] {
                assert!(!e.is_transient());
                assert!(
                    !harness_err(e, typed).is_transient(),
                    "a structural failure must never earn a retry (typed={typed})"
                );
            }
        }
    }

    /// Under an authored requirement the harness failure speaks the same code as without one,
    /// the spec's `NIKA-INFER-001`; what the declaration adds is the typed class, which the
    /// record details beside its diagnostic number. Without one the failure is a provider
    /// error and details nothing.
    #[test]
    fn a_declared_selection_speaks_the_inference_code_and_details_its_class() {
        let refused = || HarnessError::Refused {
            reason: "the harness offers no reasoning effort `xhigh`".to_owned(),
        };
        let typed = harness_err(refused(), true);
        assert_eq!(typed.spec_code(), "NIKA-INFER-001");
        assert_eq!(typed.nika_code().to_string(), "NIKA-1805");
        assert!(typed.to_string().contains("`xhigh`"), "{typed}");
        assert_eq!(
            VerbAgentError::details_of(&typed),
            Some(serde_json::json!({"access": {"class": "refused", "diagnostic": "NIKA-1805"}}))
        );
        let session = harness_err(
            HarnessError::Session {
                reason: "pipe closed".to_owned(),
            },
            true,
        );
        assert_eq!(session.spec_code(), "NIKA-INFER-001");
        assert_eq!(session.nika_code().to_string(), "NIKA-1804");
        assert_eq!(
            VerbAgentError::details_of(&session),
            Some(serde_json::json!({"access": {"class": "session", "diagnostic": "NIKA-1804"}}))
        );
        let legacy = harness_err(refused(), false);
        assert_eq!(legacy.spec_code(), "NIKA-INFER-001");
        assert_eq!(VerbAgentError::details_of(&legacy), None);
    }

    /// A failed turn keeps the adapter's offer through the wrap, declared or not: a retry
    /// offered is transient, none is permanent. Declared, the record details the category and,
    /// for a limit, that it is not attributed; neither wording says the access was refused.
    #[test]
    fn a_failed_turn_keeps_the_adapters_offer_and_details_its_category() {
        use nika_kernel::ai::harness::TurnFailureCategory;
        let failed = |category, retry_offered| HarnessError::TurnFailed {
            category,
            retry_offered,
            reason: "the harness reported a limit it reached and does not say which".to_owned(),
            quota: None,
        };
        for typed in [false, true] {
            for retry_offered in [false, true] {
                let wrapped = harness_err(failed(TurnFailureCategory::Limit, retry_offered), typed);
                assert_eq!(wrapped.is_transient(), retry_offered, "typed={typed}");
                assert_eq!(wrapped.spec_code(), "NIKA-INFER-001", "typed={typed}");
                assert!(!wrapped.to_string().contains("refused"), "{wrapped}");
            }
        }
        let limit = harness_err(failed(TurnFailureCategory::Limit, false), true);
        assert_eq!(
            limit.to_string(),
            "agent harness: the harness reported a limit it reached and does not say which"
        );
        assert_eq!(
            VerbAgentError::details_of(&limit),
            Some(
                serde_json::json!({"access": {"class": "turn_failed", "category": "limit",
                "limit": "unattributed", "retry_offered": false, "diagnostic": "NIKA-1805"}})
            )
        );
        let service = harness_err(failed(TurnFailureCategory::Service, true), true);
        assert_eq!(
            VerbAgentError::details_of(&service),
            Some(
                serde_json::json!({"access": {"class": "turn_failed", "category": "service",
                "retry_offered": true, "diagnostic": "NIKA-1804"}})
            )
        );
    }

    /// A spent quota the seat's report marks is detailed as a quota, with its reset when the
    /// seat dated it; the task's code and its permanence do not change.
    #[test]
    fn a_spent_quota_is_detailed_with_its_reset() {
        use nika_kernel::ai::harness::{SeatQuota, TurnFailureCategory};
        let spent = |quota| HarnessError::TurnFailed {
            category: TurnFailureCategory::Limit,
            retry_offered: false,
            reason: "the harness reported its usage quota is spent".to_owned(),
            quota: Some(quota),
        };
        let dated = harness_err(
            spent(SeatQuota::resetting(
                "2026-12-13T11:05:00Z".to_owned(),
                "Europe/Paris".to_owned(),
            )),
            true,
        );
        assert_eq!(dated.spec_code(), "NIKA-INFER-001");
        assert!(!dated.is_transient());
        assert_eq!(
            VerbAgentError::details_of(&dated),
            Some(
                serde_json::json!({"access": {"class": "turn_failed", "category": "limit",
                "limit": "quota", "resets_at": "2026-12-13T11:05:00Z",
                "reset_zone": "Europe/Paris", "retry_offered": false,
                "diagnostic": "NIKA-1805"}})
            )
        );
        let undated = harness_err(spent(SeatQuota::unread()), true);
        assert_eq!(
            VerbAgentError::details_of(&undated),
            Some(
                serde_json::json!({"access": {"class": "turn_failed", "category": "limit",
                "limit": "quota", "retry_offered": false, "diagnostic": "NIKA-1805"}})
            )
        );
    }
}
