// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The session driver — ONE delegated run over any byte transport.
//!
//! [`drive`] takes a reader/writer pair (the spawned adapter's stdio in
//! production · a duplex pipe in tests), performs the Client-role
//! narrow waist (`initialize` → `session/new` → `session/prompt`),
//! routes incoming beats into the kernel's [`HarnessEvent`] stream, and
//! bridges `session/request_permission` through the seam's
//! [`PermissionReply`] under the fail-closed law: a refusal selects the
//! agent's first `reject_once` option when offered (the harness then lets
//! the agent go on without the tool or ends the turn, as that option
//! does), and a reply DROPPED unanswered answers the agent `cancelled` —
//! never a hang, never a silent allow (A-5).
//!
//! Cancel safety: dropping the returned stream ends the run — every
//! event send fails once the receiver is gone and the driver task
//! returns, dropping the transport (B3.2's confined spawn adds
//! kill-on-drop on the child underneath).

use crate::authoring::acp::{Milestone, activity};
use std::pin::Pin;
use std::task::{Context, Poll};

use futures_core::Stream;
use nika_kernel::ai::harness::{
    AgentInfo, FollowUpReply, HarnessError, HarnessEscalation, HarnessEvent, HarnessEventStream,
    HarnessOutcome, HarnessRequest, HarnessSelection, HarnessStopReason, HarnessToolCall,
    ModelProvenance, PermissionDecision, PermissionReply, TokenUsage,
};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot};

use crate::wire::{
    self, Incoming, PermissionRequestIn, PermissionResult, PromptResult, SessionUpdateParams,
};

/// One incoming line may not exceed this (bounded reads · spec §4): a
/// hostile or broken peer overflows into a refusal, never an OOM.
///
/// This TRANSPORT bound is separate from the unchanged 1 MiB forensics grain.
/// Codex ACP repeats a native image's base64 in content and rawOutput. Eighteen
/// MiB allows two copies of the 8 MiB image budget plus protocol metadata. The
/// verb stores decoded bytes in `BlobStore`; journal/trace lines keep only metadata.
/// Never alias this bound to a forensic decoder's limit.
pub const MAX_LINE_BYTES: usize = 18 * 1024 * 1024;

/// How long the driver waits for the NEXT complete frame (one
/// newline-terminated line), and for one write to drain, before calling
/// the session dead. A size bound alone leaves the wedge the refuter
/// found (2026-08-06): a peer that writes half a line and goes silent
/// without closing its pipe hangs the driver forever — no EOF, no
/// overflow, no newline. Agent turns are long (a harness may think for
/// minutes), so the bound is per frame, never on the turn: each frame
/// that arrives resets it, while the bytes of an unfinished frame do not
/// (the bound wraps the whole read of the line). An authoring completion
/// is bounded by its own call deadline instead (`authoring::acp`).
pub const IDLE_TIMEOUT_SECS: u64 = 300;

const ID_INITIALIZE: u64 = 1;
const ID_SESSION_NEW: u64 = 2;
const ID_PROMPT: u64 = 3;
const ID_SESSION_SEAT: u64 = 4;
/// The one follow-up prompt a request may keep room for (`HarnessRequest::follow_up`).
const ID_FOLLOW_UP: u64 = 9;

/// Drive ONE delegated run over `reader`/`writer` — the stream is live
/// immediately; the handshake and session run inside the driver task.
pub fn drive<R, W>(reader: R, writer: W, request: HarnessRequest) -> HarnessEventStream
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    drive_with_idle(
        reader,
        writer,
        request,
        std::time::Duration::from_secs(IDLE_TIMEOUT_SECS),
    )
}

/// [`drive`] with an explicit idle deadline: each frame read and each
/// write may take at most `idle`. The wedge tests drive it at millisecond
/// scale; the driver task also runs under paused virtual time, where the
/// five-minute default is proven without waiting for it.
pub fn drive_with_idle<R, W>(
    reader: R,
    writer: W,
    request: HarnessRequest,
    idle: std::time::Duration,
) -> HarnessEventStream
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    drive_profile(reader, writer, request, idle, None, None, None, None)
}

/// [`drive_with_idle`] under a one-shot `completion` profile, telling `progress`, sending
/// `meta` with `session/new` (`OneShot::session_meta`, or an agent session's own options), and
/// judging the `initialize` answer with `start` when the spawner lent its judgment. An agent
/// session given no `meta` opens with the options of the adapter that answered `initialize`
/// (`start::follow_the_reported_agent`): [`drive`] sends them to that adapter too.
pub(crate) fn drive_profile<R, W>(
    reader: R,
    writer: W,
    request: HarnessRequest,
    idle: std::time::Duration,
    completion: Option<crate::authoring::acp::OneShot>,
    progress: Option<crate::authoring::acp::Progress>,
    meta: Option<Value>,
    start: Option<StartJudge>,
) -> HarnessEventStream
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (event_tx, event_rx) = mpsc::channel::<Result<HarnessEvent, HarnessError>>(64);
    let mut start = start;
    let session_folder = start.as_mut().and_then(StartJudge::take_session_folder);
    // A named profile travels as the launch of the session's own process, before any frame:
    // the selection records the option and the name sent, and nothing reads one back.
    let mut selection = HarnessSelection::default();
    if let Some((option, name)) = start.as_mut().and_then(StartJudge::take_named_profile) {
        selection.profile_option = Some(option.to_owned());
        selection.transmitted_profile = Some(name);
    }
    tokio::spawn(async move {
        // A one-shot completion reads no tool call, so it keeps no prompt either.
        let seat = start.as_ref().map(StartJudge::adapter);
        let image_requests =
            image_requests::ImageRequests::new(seat.filter(|_| completion.is_none()));
        let mut driver = Driver {
            reader: BufReader::new(reader),
            writer,
            event_tx,
            output: String::new(),
            idle,
            pending: Vec::new(),
            observed_model: None,
            observed_source: None,
            selection,
            media: crate::media::MediaState::default(),
            completion,
            progress,
            meta,
            seat: start.as_ref().map(|start| start.adapter().to_owned()),
            start,
            agent_name: None,
            agent_version: None,
            agent_info: None,
            confined: None,
            turn: turn::TurnLedger::default(),
            title_offered: false,
            known_models_offered: false,
            title_call: None,
            close_offered: false,
            quota_snapshot: None,
            tool_calls: tool_calls::ToolCalls::default(),
            image_requests,
            session_folder,
            folder: None,
            walks: walk::Walks::new(idle),
            mount: None,
        };
        if let Err(e) = driver.run(request).await {
            activity::failed(driver.progress.as_ref());
            let e = driver.media.no_replay(e);
            // The stream may already be dropped — best-effort final word.
            let _ = driver.event_tx.send(Err(e)).await;
        }
    });
    Box::pin(EventStream(event_rx))
}

struct EventStream(mpsc::Receiver<Result<HarnessEvent, HarnessError>>);

impl Stream for EventStream {
    type Item = Result<HarnessEvent, HarnessError>;
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(cx)
    }
}

struct Driver<R, W> {
    reader: BufReader<R>,
    writer: W,
    event_tx: mpsc::Sender<Result<HarnessEvent, HarnessError>>,
    output: String,
    /// How long one frame read or one write may take before the session is abandoned.
    idle: std::time::Duration,
    /// The partial-line accumulator (see [`read_bounded_line`]'s
    /// cancel-safety note): it MUST outlive any single read future,
    /// because a `select!` may drop that future mid-line.
    pending: Vec<u8>,
    /// The model the session serves, as the agent itself stated it (the current value of its
    /// model option, or the one it accepted): the outcome's observed model.
    observed_model: Option<String>,
    /// How `observed_model` was learned: a selection or a configuration, never a
    /// response attestation (ACP prompt results name no model).
    observed_source: Option<ModelProvenance>,
    /// What was sent to configure the session and what it read back (`effort.rs`).
    selection: HarnessSelection,
    media: crate::media::MediaState,
    /// The audited one-shot completion profile this session runs under, if any.
    completion: Option<crate::authoring::acp::OneShot>,
    /// The authoring call this session's closed protocol milestones, and what it receives after
    /// the prompt (`activity`), are told to, if any.
    progress: Option<crate::authoring::acp::Progress>,
    /// The options sent once with `session/new` (`_meta`), if any.
    meta: Option<Value>,
    /// The spawner's judgment of the `initialize` answer, taken when it is met (`start.rs`).
    start: Option<StartJudge>,
    /// The id of the row the spawner launched, when a spawner opened this session: the key of
    /// a reading that has to hold whatever the adapter says of itself
    /// (`wire::unreported_failure`).
    seat: Option<String>,
    /// The adapter's own name (`initialize` → `agentInfo.name`): the key its measured
    /// confinement is looked up by, never a guess from the command that spawned it.
    agent_name: Option<String>,
    /// The adapter's own release (`agentInfo.version`): what a measured speed control holds for,
    /// and whether the measured confinement row was made on it (measured or carried).
    agent_version: Option<String>,
    /// How the application named itself in its `initialize` answer, once one was read: each
    /// outcome carries it ([`HarnessOutcome::agent_info`]).
    agent_info: Option<AgentInfo>,
    /// The mode the session was confined to before the prompt (NIK-266): held for the whole
    /// turn, a reported change away from it ends the session.
    confined: Option<String>,
    /// The agent path's turn facts beyond its text: message boundaries, usage reports and the
    /// model the adapter reports having answered with (`turn.rs`).
    turn: turn::TurnLedger,
    /// Whether the adapter's `initialize` answer lets a client set the session's title
    /// (`title.rs`).
    title_offered: bool,
    /// Whether the adapter's `initialize` answer advertises the models it knows behind its
    /// rows (`known.rs`).
    known_models_offered: bool,
    /// What the adapter answered to the session's title call, when one was sent (`title.rs`):
    /// the witness of what the harness does unasked says it on codex-acp.
    title_call: Option<title::TitleCall>,
    /// Whether the adapter's `initialize` answer lets a client close the session (`close.rs`).
    close_offered: bool,
    /// The seat's latest account snapshot (`quota/status_update` params: its pools and their
    /// meters), kept only to date a rate limit's reset (#2458); never recorded.
    quota_snapshot: Option<Value>,
    /// The tool calls the harness reports on the agent path (`tool_calls.rs`).
    tool_calls: tool_calls::ToolCalls,
    /// Those of the calls the route's recognizer reads as image requests, and the prompts
    /// sent on the session (`image_requests.rs`).
    image_requests: image_requests::ImageRequests,
    /// Where the row's application keeps a session's images, when the spawner named such a
    /// folder (`folder.rs`).
    session_folder: Option<crate::session_folder::SessionFolder>,
    /// The session whose folder is read after its turns, once its id was judged (`folder.rs`).
    folder: Option<folder::FolderWatch>,
    /// The session's blocking file reads, each within its idle deadline (`walk.rs`).
    walks: walk::Walks,
    /// The engine's own tool server this agent session mounts, when the request carried one and
    /// the session admitted it (`mount.rs`).
    mount: Option<mount::Mount>,
}

impl<R, W> Driver<R, W>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    async fn run(&mut self, request: HarnessRequest) -> Result<(), HarnessError> {
        let session = self.open_session(&request).await?;
        self.turn.opened(&session.session_id);
        self.announce(&request, &session.session_id).await;
        if let Err(refused) = self.watch_folder(&request, &session.session_id).await {
            self.close_session(&session.session_id).await;
            return Err(refused);
        }
        let ran = self.session_turns(&session, &request).await;
        if ran.is_err() {
            // A session that ends with an error read no folder: its turn did not run.
            self.folder_not_run().await;
        }
        ran
    }

    /// The session the application just opened, sent before anything else of it (spec 17
    /// §Harness sessions) when the request asks it of an agent session. A one-shot completion
    /// profile never sends it: its readers refuse every beat they do not expect.
    async fn announce(&mut self, request: &HarnessRequest, session_id: &str) {
        if !request.announce_session || self.completion.is_some() {
            return;
        }
        let session = nika_kernel::ai::harness::HarnessSession::new(session_id)
            .with_agent_info(self.agent_info.clone());
        // Best effort, as every beat: a stream no one reads drops it.
        let _ = self
            .event_tx
            .send(Ok(HarnessEvent::SessionOpened { session }))
            .await;
    }

    /// The opened session's turns, to its terminal beat: its title and selection, its prompt
    /// and the follow-up the request kept room for, then the read of its session folder, its
    /// close and its outcome.
    async fn session_turns(
        &mut self,
        session: &wire::NewSessionResult,
        request: &HarnessRequest,
    ) -> Result<(), HarnessError> {
        self.title_call = self.give_title(&session.session_id).await?;
        self.seat_session(session, request).await?;
        Milestone::SelectionChecked.reached(self.progress.as_ref());

        // The system prompt has no v1 seat outside session modes — B3.1
        // folds it ahead of the user text (the wrapped-fidelity class:
        // this access class never claims `exact` · seam doc).
        let text = match &request.system {
            Some(system) => format!("{system}\n\n{}", request.prompt),
            None => request.prompt.clone(),
        };
        // A turn starts: the consumer's stop is this driver's to serve until it returns. A stop
        // asked before the prompt is written sends none, and the session ends with no turn.
        let _serving = stop::serving(request);
        if stop::is_asked(request) {
            self.close_session(&session.session_id).await;
            return Err(stop::before_the_prompt());
        }
        self.list_folder().await;
        self.image_requests.sent(&text);
        self.send_request(
            ID_PROMPT,
            wire::METHOD_SESSION_PROMPT,
            &prompt::params(&session.session_id, &text, &request.images),
        )
        .await?;
        Milestone::PromptWritten.reached(self.progress.as_ref());

        let ended = self.pump(&session.session_id, request, ID_PROMPT).await;
        let ended = self.or_failed_turn(ended).await?;
        let first_ran = folder::turn_ran(&ended);
        // A stopped turn is the session's last: no follow-up after it (`stop.rs`).
        let outcome = if stop::is_asked(request) {
            ended
        } else {
            self.follow_up(&session.session_id, request, ended).await?
        };
        // Every turn ran (a repair turn included) and none was stopped: only then is the
        // folder read, before the session is closed (spec 02 §Harness images).
        let ran = first_ran && folder::turn_ran(&outcome) && !stop::is_asked(request);
        self.read_folder(request, ran).await;
        self.close_session(&session.session_id).await;
        let _ = self
            .event_tx
            .send(Ok(HarnessEvent::Completed {
                outcome: Box::new(outcome),
            }))
            .await;
        Ok(())
    }

    /// The ONE follow-up the request kept room for (spec 02 §agent · a schema repair): the
    /// ended turn is handed over with its lane, and a prompt sent on it runs as the session's
    /// next turn, whose outcome replaces the first. A dropped lane, or a stream no one reads,
    /// closes the session on the first. The session's configured model and selection were read
    /// before the first prompt and stay every turn's, with what the route moved during either
    /// turn; its images are every image of the session.
    async fn follow_up(
        &mut self,
        session_id: &str,
        request: &HarnessRequest,
        ended: HarnessOutcome,
    ) -> Result<HarnessOutcome, HarnessError> {
        if !request.follow_up {
            return Ok(ended);
        }
        let (tx, rx) = oneshot::channel();
        let follow_up = FollowUpReply::new(Box::new(move |prompt| {
            let _ = tx.send(prompt);
        }));
        let beat = HarnessEvent::TurnEnded {
            outcome: Box::new(ended.clone()),
            follow_up,
        };
        if self.event_tx.send(Ok(beat)).await.is_err() {
            return Ok(ended);
        }
        let Some(prompt) = stop::follow_up_or_stop(rx, request.stop.as_ref()).await else {
            return Ok(ended);
        };
        // The stop can be asked from another thread after the lane won the race: read it again
        // at the last moment before the write, so no repair prompt goes out after a stop.
        if stop::is_asked(request) {
            return Ok(ended);
        }
        self.image_requests.sent(&prompt);
        let params = prompt::params(session_id, &prompt, &[]);
        self.send_request(ID_FOLLOW_UP, wire::METHOD_SESSION_PROMPT, &params)
            .await?;
        let ended = self.pump(session_id, request, ID_FOLLOW_UP).await;
        self.or_failed_turn(ended).await
    }

    /// The main pump: route beats until the response to the prompt `prompt_id` closes the
    /// turn, whose outcome it returns.
    async fn pump(
        &mut self,
        session_id: &str,
        request: &HarnessRequest,
        prompt_id: u64,
    ) -> Result<HarnessOutcome, HarnessError> {
        let (ptx, prx) =
            mpsc::unbounded_channel::<(Value, PermissionDecision, Vec<wire::PermissionOptionIn>)>();
        let mut reply_rx = prx;
        let mut asks = stop::Pending::default();
        loop {
            let wait = self.frame_wait(); // held off while a call of the engine's tool is open
            // Replies first: an answer the engine gave before a stop is written as given. Then
            // the stop, which answers what is still pending `cancelled` (`stop.rs`).
            tokio::select! {
                biased;
                Some((id, decision, options)) = reply_rx.recv() => {
                    asks.answered(&id);
                    let result = permission_outcome(decision, &options);
                    let line = wire::response_line(&id, &result).map_err(session_err)?;
                    self.write_line(&line).await?;
                }
                () = stop::asked(request.stop.as_ref()) => {
                    return Ok(self.stop_turn(session_id, request, prompt_id, asks).await);
                }
                line = read_bounded_line(&mut self.reader, &mut self.pending, wait) => {
                    let read = line.map(|line| wire::parse_line(&line));
                    activity::received(self.progress.as_ref(), &read, session_id, prompt_id);
                    match read?.map_err(|e| HarnessError::Session {
                        reason: e.to_string(),
                    })? {
                        Incoming::Response { id, result } if id == prompt_id => {
                            let usage = wire::prompt_usage(&result);
                            // NIK-275: a failed turn the adapter reports is never an answer,
                            // nor is one it ends as finished without running it (`turn.rs`).
                            // The counts it sent beside the failure stay the turn's.
                            if let Some(failure) = self.failed_turn(&result) {
                                self.turn.counted(usage);
                                return Err(failure);
                            }
                            let done: PromptResult = parse_payload(result, "session/prompt")
                                .inspect_err(|_| self.turn.counted(usage.clone()))?;
                            self.media
                                .check_stop(&done.stop_reason)
                                .inspect_err(|_| self.turn.counted(usage.clone()))?;
                            if let Some(completion) = self.completion
                                && done.stop_reason != crate::authoring::acp::ACCEPTED_STOP
                            {
                                return Err(crate::authoring::acp::refusal(&format!(
                                    "{} did not complete a turn",
                                    completion.label()
                                )));
                            }
                            let outcome = self.close_turn(&done, usage);
                            activity::completed(self.progress.as_ref());
                            return Ok(outcome);
                        }
                        // A late error answer to the title call, whose wait ended: never the
                        // turn's answer (`title.rs`).
                        Incoming::ErrorResponse { id, .. } if id == title::ID_SESSION_TITLE => {}
                        Incoming::ErrorResponse {
                            code,
                            message,
                            kind,
                            resets_at,
                            ..
                        } => {
                            return Err(self.answered(code, message, kind.as_deref(), resets_at));
                        }
                        Incoming::Notification { method, params } => {
                            self.on_notification(session_id, &method, params).await?;
                        }
                        // A late/unknown correlation: observed, never fatal (reader leniency).
                        Incoming::Response { .. } => {}
                        Incoming::Request { id, method, params } if method == wire::METHOD_REQUEST_PERMISSION => {
                            if let Some(completion) = self.completion {
                                let line = wire::response_line(&id, &serde_json::json!({"outcome":{"outcome":"cancelled"}})).map_err(session_err)?;
                                self.write_line(&line).await?;
                                return Err(crate::authoring::acp::refusal(&format!(
                                    "{} requested a tool; no answer accepted",
                                    completion.label()
                                )));
                            }
                            self.on_ask(session_id, (id, params), request, &ptx, &mut asks).await?;
                        }
                        Incoming::Request { id, method, .. } => {
                            if let Some(completion) = self.completion {
                                return Err(crate::authoring::acp::refusal(&format!(
                                    "{} requested an unsupported client action",
                                    completion.label()
                                )));
                            }
                            self.refuse_client_call(&id, method).await?;
                        }
                    }
                }
            }
        }
    }

    /// A notification mid-pump: a session update is the turn's ([`Self::on_update`]); the seat's
    /// account snapshot is kept to date a rate limit (#2458); any other is foreign, observed and
    /// never fatal (the narrow waist has no other request in flight · reader leniency).
    async fn on_notification(
        &mut self,
        session_id: &str,
        method: &str,
        params: Value,
    ) -> Result<(), HarnessError> {
        if method == wire::METHOD_SESSION_UPDATE {
            return self.on_update(session_id, params).await;
        }
        if method == wire::METHOD_QUOTA_STATUS_UPDATE {
            self.quota_snapshot = Some(params);
        }
        Ok(())
    }

    async fn on_update(&mut self, session_id: &str, params: Value) -> Result<(), HarnessError> {
        let update: SessionUpdateParams = parse_payload(params, "session/update")?;
        if update.session_id != session_id {
            return Ok(()); // another session's beat — observed, never ours
        }
        if let Some(completion) = self.completion {
            crate::authoring::acp::judge_update(&update.update, completion)?;
        }
        if let Some(held) = &self.confined {
            confine::judge_drift(&update.update, held)?;
        }
        if update.update.get("sessionUpdate").and_then(Value::as_str)
            == Some("config_option_update")
        {
            self.observe_config_update(&update.update);
        }
        if let Some(tool_call_id) = self.media.starting(&update.update) {
            let _ = self
                .event_tx
                .send(Ok(HarnessEvent::ImageActivityObserved { tool_call_id }))
                .await;
        }
        if let Some(image) = self.media.observe(&update.update)? {
            let _ = self
                .event_tx
                .send(Ok(HarnessEvent::ImageObserved {
                    image: Box::new(image),
                }))
                .await;
        }
        if self.completion.is_none() {
            self.agent_report(&update.update);
            self.agent_notice(&update.update).await;
            self.track_mounted(&update.update);
            let ended = self.tool_calls.observe(&update.update);
            self.note_image_update(&update.update, &ended);
            self.send_tool_calls(ended).await;
        }
        if let Some(text) = wire::agent_chunk_text(&update.update) {
            if let Some(completion) = self.completion
                && self.output.len().saturating_add(text.len()) > crate::authoring::acp::MAX_ANSWER
            {
                return Err(crate::authoring::acp::refusal(&format!(
                    "{} answer exceeded its byte limit",
                    completion.label()
                )));
            }
            // On the agent path the text grows by the line break that sets a new message apart
            // too (`turn.rs`); a one-shot answer is its text as received.
            let text = if self.completion.is_none() {
                self.agent_text(&update.update, text)?
            } else {
                text
            };
            self.output.push_str(&text);
            let _ = self
                .event_tx
                .send(Ok(HarnessEvent::MessageChunk { text }))
                .await;
        }
        Ok(())
    }

    async fn on_permission_ask(
        &mut self,
        id: Value,
        params: Value,
        root: &std::path::Path,
        ptx: &mpsc::UnboundedSender<(Value, PermissionDecision, Vec<wire::PermissionOptionIn>)>,
    ) -> Result<(), HarnessError> {
        // The request-level `_meta` (codex-acp's `Allow network access?`) is read before the
        // typed payload drops it (NIK-266).
        let meta = params.get("_meta").cloned();
        let ask: PermissionRequestIn = parse_payload(params, "session/request_permission")?;
        // B5: the judgeable facts ride beside the question, read on the union of the ask's own
        // facts and every fact its call announced (`reach`), never on one side alone.
        let judged = self.judged(&ask.tool_call);
        let about = tool_calls::id_of(&ask.tool_call).map(str::to_owned);
        // The call the ask is about is marked asked; the reply lane carries its id.
        let pushed_out = self.tool_calls.asked(&ask.tool_call);
        self.note_image_request(&ask.tool_call, &pushed_out);
        self.send_tool_calls(pushed_out).await;
        let mut escalation = self.ask_escalation(&ask.tool_call, meta.as_ref(), &judged);
        // The question's head: the ask's tool and kind, each named. The facts the gate judges
        // ride beside it, and the bridge shows them; the agent's own words (its title, its
        // command, its URL) are never shown or kept.
        let question = judged.head();
        let reach::Judged {
            kind,
            locations,
            command,
            command_prose,
            url,
            search,
            ..
        } = judged;
        let locations = self
            .located(locations, kind.as_deref(), root, &mut escalation)
            .await;
        // The drop-reads-as-Deny guard: if the engine never answers,
        // the closure is DROPPED, the guard fires with no options, the
        // agent hears `cancelled` — fail-closed, never a hang (A-5 twin).
        let reply = {
            let mut guard = ReplyGuard {
                tx: Some(ptx.clone()),
                id,
                options: ask.options,
            };
            let reply = PermissionReply::new(Box::new(move |decision| guard.answer(decision)));
            match &about {
                Some(id) => reply.about(id),
                None => reply,
            }
        };
        let event = if escalation.is_empty() {
            HarnessEvent::PermissionAsked {
                question,
                reply,
                kind,
                locations,
                command,
                url,
                search,
                command_prose,
            }
        } else {
            HarnessEvent::EscalationAsked {
                question,
                reply,
                kind,
                command,
                command_prose,
                url,
                locations,
                escalation,
            }
        };
        let _ = self.event_tx.send(Ok(event)).await;
        Ok(())
    }

    /// Where an ask reaches, in the workflow's vocabulary (NIK-266): root-relative inside the
    /// session `root`, absolute outside, plus each path's physical identity when a link or `..`
    /// moves it. A search reads every folder under its roots: each state folder found there is
    /// judged beside them, and a subtree that cannot be looked through refuses the ask.
    async fn located(
        &mut self,
        locations: Vec<String>,
        kind: Option<&str>,
        root: &std::path::Path,
        escalation: &mut HarnessEscalation,
    ) -> Vec<String> {
        let mut locations = anchor::anchor(locations, root, &mut self.walks).await;
        if kind == Some("search") {
            match state_walk::found(&locations, root, &mut self.walks).await {
                Ok(found) => locations.extend(found),
                Err(why) if escalation.refusal.is_none() => {
                    *escalation = std::mem::take(escalation).with_refusal(why);
                }
                Err(_) => {}
            }
        }
        locations
    }

    /// What the ask `tool_call` is judged with ([`reach::judged`]): its own facts and every fact
    /// its call announced, read before the ask is followed. A kind-less ask takes its call's one
    /// effect kind only on a release measured asking so ([`Self::asks_as_measured_air`]); a web
    /// search is read only on the Claude Code adapter.
    fn judged(&self, tool_call: &Value) -> reach::Judged {
        let own = reach::Reach::of(tool_call);
        let about = tool_calls::id_of(tool_call);
        // `None`: a call the session no longer follows; an ask that names no call is read as
        // one about a call never announced.
        let basis = match about {
            Some(id) => self.tool_calls.announced(id),
            None => Some(reach::AskBasis::default()),
        };
        let seat = (self.agent_name.as_deref())
            .and_then(nika_types::access::HarnessBoundary::for_agent)
            .map(|row| row.seat);
        let gates = reach::Gates {
            inherit: self.asks_as_measured_air(),
            seat: match seat {
                Some("claude-code") => reach::Seat::Claude,
                Some("codex") => reach::Seat::Codex,
                _ => reach::Seat::Other,
            },
            over_long: about.is_some_and(|id| id.len() > HarnessToolCall::MAX_ID_BYTES),
        };
        reach::judged(&own, basis.as_ref(), gates)
    }

    /// What an ask reaches beyond its kind, read on the union it is judged with (`judged`):
    /// what its own words reach (NIK-266: network access, a wider harness sandbox, one of the
    /// harness's own MCP tool calls), then every sandbox widening, network title target and MCP
    /// marker its call or it stated; then, on a command (NIK-274: under a mode that runs ordinary
    /// commands sandboxed unasked, any command ask asks to leave that sandbox; beside a widening,
    /// the witness names the command it is for), the command judged; last, why no grant can
    /// judge the ask, whose call then stands for none of its later asks.
    fn ask_escalation(
        &mut self,
        tool_call: &Value,
        meta: Option<&Value>,
        judged: &reach::Judged,
    ) -> HarnessEscalation {
        let of = (judged.kind.as_deref(), judged.url.as_deref());
        let mut escalation = wire::escalation_beyond_kind(tool_call, meta, of);
        // The union holds every widening the ask and its call stated, the ask's own among them.
        if let Some(widens) = &judged.widens {
            escalation = escalation.with_widens(widens.clone());
        }
        // Every target the ask and its call name shows: the ask's own first, then its call's.
        if let Some(network) = merged(escalation.network.as_deref(), judged.network.as_deref()) {
            escalation = escalation.with_network(network);
        }
        if let Some(mcp) = merged(escalation.mcp.as_deref(), judged.mcp.as_deref()) {
            escalation = escalation.with_mcp(mcp);
        }
        if let Some(why) = &judged.refusal {
            escalation = escalation.with_refusal(why.clone());
        }
        if of.0 == Some("execute") {
            let leaves = escalation.is_empty() && self.commands_escalate();
            if leaves || escalation.widens.is_some() {
                // The command itself, held for the bridge, which shows only its program and
                // the hosts it reaches.
                let named = (judged.command_text())
                    .or_else(|| leaves.then(|| "an unnamed command".to_owned()));
                if let Some(command) = named {
                    escalation = escalation.with_escalated_command(command);
                }
            }
        }
        if let Some(what) = &judged.unverifiable {
            escalation = escalation.with_unverifiable(what.clone());
            if let Some(id) = tool_calls::id_of(tool_call) {
                self.tool_calls.conflict(id);
            }
        }
        escalation
    }

    /// Refuse a client method this client does not offer (it advertises no fs and no terminal
    /// capability): a JSON-RPC error, never an empty success the agent would read as served,
    /// and the refusal rides the stream so the engine witnesses it (NIK-266).
    async fn refuse_client_call(&mut self, id: &Value, method: String) -> Result<(), HarnessError> {
        let message = format!("`{method}` is not offered by this client");
        let line = wire::error_line(id, wire::METHOD_NOT_FOUND, &message).map_err(session_err)?;
        self.write_line(&line).await?;
        let _ = self
            .event_tx
            .send(Ok(HarnessEvent::ClientCallRefused { method }))
            .await;
        Ok(())
    }

    /// The turn's outcome: its whole text, how it ended, the session's images, its selection
    /// and its configured model, which stay the session's for a follow-up turn. The requested
    /// model is recorded by the CALLER's receipt, never copied from the request (A-7). On the
    /// agent path the ledger adds the last message, the reported counts, context, cost and
    /// model (`turn.rs`); a one-shot profile reads none of them.
    fn close_turn(&mut self, done: &PromptResult, usage: Option<TokenUsage>) -> HarnessOutcome {
        let stop = HarnessStopReason::parse(&done.stop_reason);
        self.turn_outcome(Some(stop), usage)
    }

    /// [`Self::close_turn`]'s outcome, with the stop reason the turn ended with, if it named
    /// one: a failed turn names none (`turn.rs`).
    fn turn_outcome(
        &mut self,
        stop: Option<HarnessStopReason>,
        usage: Option<TokenUsage>,
    ) -> HarnessOutcome {
        let mut outcome = HarnessOutcome::new(std::mem::take(&mut self.output));
        if let Some(stop) = stop {
            outcome = outcome.with_stop_reason(stop);
        }
        outcome.observed_model.clone_from(&self.observed_model);
        outcome.observed_model_source = self.observed_source;
        outcome.images = self.media.images();
        outcome.agent_info.clone_from(&self.agent_info);
        outcome.selection = self.selection.clone();
        outcome
            .selection
            .configured_model
            .clone_from(&self.observed_model);
        outcome.selection.configured_model_source = self.observed_source;
        if self.completion.is_none() {
            self.close_agent_turn(&mut outcome, usage);
        } else if let Some(usage) = usage {
            // A one-shot's own counts, as its prompt result reported them (#2474): the turn
            // spent them whatever its answer becomes. Absent, they stay unknown, never zero.
            outcome.usage = Some(usage);
            outcome.usage_source = Some(nika_kernel::ai::harness::AdapterReport::PromptResult);
        }
        outcome
    }

    /// Record the session model and how it was learned (never a response attestation).
    fn observe(&mut self, model: Option<String>, source: ModelProvenance) {
        self.observed_source = model.as_ref().map(|_| source);
        self.observed_model = model;
    }

    /// Between `session/new` and the prompt: the model the workflow names must be one the agent
    /// offers (a pin is a pin: an unoffered model refuses before any prompt), set through the
    /// v1 config option when the agent advertises one, through the legacy `session/set_model`
    /// when it advertises a `models` list (never on an adapter whose measured row selects
    /// models through the option only); the current model is observed either way. A task
    /// that names no model keeps the session's own, which the client selects and reads back
    /// itself on an adapter that reports it apart from its program (`hold.rs`).
    /// Model ids and display names must match a live offer, or a spelling the live adapter
    /// states for the same model (`known.rs`: the context-size variant it appends, the alias
    /// its known models name the model by); a family match must not discard an explicit
    /// variant. A requested mode (`read-only`) picks an advertised plan / read-only mode, best
    /// effort.
    async fn seat_session(
        &mut self,
        session: &wire::NewSessionResult,
        request: &HarnessRequest,
    ) -> Result<(), HarnessError> {
        let sid = session.session_id.clone();
        let model_option = seats::model_option(session.config_options.as_ref());
        let current = seats::current_model(model_option, session.models.as_ref());
        self.observe(current, ModelProvenance::SessionConfig);
        // The complete configuration the session last reported: a model change may change
        // the offered efforts, so the effort is judged on the answer to the selection.
        let mut config = session.config_options.clone();
        let requested = request.requested_model.as_deref();
        // No legacy fallback on an adapter whose row selects models through the option only.
        let legacy = seats::legacy_list(self.option_only_models(), session.models.as_ref());
        if let Some(wanted) = seats::wanted(requested) {
            let option = |name: &str| seats::offered_option(model_option, name);
            let offered = match seats::exact_first(requested, &wanted, option) {
                Some(offered) => Some(offered),
                None => self.spelled_otherwise(model_option, &wanted).await?,
            };
            if let Some((config_id, value)) = offered {
                self.selection.model_option = Some(config_id.clone());
                self.selection.transmitted_model = value.as_str().map(str::to_owned);
                self.send_request(
                    ID_SESSION_SEAT,
                    wire::METHOD_SET_CONFIG_OPTION,
                    &wire::SetConfigOptionParams {
                        session_id: sid.clone(),
                        config_id,
                        value: value.clone(),
                    },
                )
                .await?;
                let answered: Value = self
                    .await_response(ID_SESSION_SEAT, "session/set_config_option")
                    .await?;
                // ACP returns an object containing the complete configuration, not the
                // array itself. Never recycle session/new's stale currentValue or promote
                // the requested value into an observation when the peer did not confirm it.
                let confirmed =
                    seats::current_model(seats::model_option(answered.get("configOptions")), None);
                self.observe(confirmed, ModelProvenance::ConfirmedSelection);
                if self.observed_model.as_deref() != value.as_str() || self.observed_model.is_none()
                {
                    return Err(HarnessError::Selection {
                        reason: format!(
                            "the harness did not confirm requested model `{wanted}` after \
                             selection (it reports {}; name that exact id to accept it, no \
                             prompt was sent)",
                            self.observed_model
                                .as_deref()
                                .map_or_else(|| "none".to_owned(), |m| format!("`{m}`"))
                        ),
                    });
                }
                config = answered.get("configOptions").cloned();
            } else if let Some(model_id) = seats::exact_first(requested, &wanted, |name| {
                seats::offered_model(legacy, name)
            }) {
                // A legacy selection answers no configuration: its efforts cannot be re-read.
                if let Some(effort) = &request.requested_effort {
                    return Err(HarnessError::Selection {
                        reason: format!(
                            "the harness selects `{wanted}` only through the legacy model list, \
                             which reports no refreshed options — reasoning effort `{effort}` \
                             cannot be judged for it (no prompt was sent)"
                        ),
                    });
                }
                self.selection.model_option = Some(wire::METHOD_SET_MODEL.to_owned());
                self.selection.transmitted_model = Some(model_id.clone());
                self.send_request(
                    ID_SESSION_SEAT,
                    wire::METHOD_SET_MODEL,
                    &wire::SetModelParams {
                        session_id: sid.clone(),
                        model_id: model_id.clone(),
                    },
                )
                .await?;
                let _: Value = self
                    .await_response(ID_SESSION_SEAT, "session/set_model")
                    .await?;
                self.observe(Some(model_id), ModelProvenance::AcceptedRequest);
            } else {
                let listed = session.models.is_some();
                let adapter = (self.agent_name.as_deref(), self.agent_version.as_deref());
                return Err(seats::no_such_model(
                    &wanted,
                    (model_option, legacy),
                    listed,
                    adapter,
                ));
            }
        } else if let Some(held) = self.hold_reported_model(&sid, model_option).await? {
            config = Some(held);
        }
        self.seat_after_model(sid, session, config, request).await
    }

    /// Whether this session selects a named model only through its model option
    /// ([`seats::option_only`]): by the adapter's reported name, or by the audited profile a
    /// conversation was admitted under.
    fn option_only_models(&self) -> bool {
        let profile = self.completion.map(|one_shot| one_shot.profile);
        seats::option_only(self.agent_name.as_deref(), profile)
    }

    /// The session's mode, last before the prompt: a one-shot profile's required mode, an
    /// agent task's confinement (NIK-266 · never best effort), else a requested mode, best
    /// effort. `config` is the configuration the session last reported.
    async fn settle_mode(
        &mut self,
        sid: String,
        session: &wire::NewSessionResult,
        config: Option<&Value>,
        request: &HarnessRequest,
    ) -> Result<(), HarnessError> {
        match (self.completion, request.confinement) {
            (Some(one_shot), _) if one_shot.required_mode().is_some() => {
                self.require_mode(&sid, config, one_shot).await
            }
            (None, Some(confinement)) => self.confine(&sid, session, config, confinement).await,
            _ => self.select_mode(sid, session, request).await,
        }
    }

    /// A requested mode (`read-only`) picks an advertised plan / read-only mode, best effort;
    /// a config-option answer is the complete state, so what was set must still hold.
    async fn select_mode(
        &mut self,
        sid: String,
        session: &wire::NewSessionResult,
        request: &HarnessRequest,
    ) -> Result<(), HarnessError> {
        if let Some(intent) = request.requested_mode.as_deref()
            && let Some(door) = seats::mode_door(session, intent)
        {
            match door {
                seats::ModeDoor::Config { config_id, value } => {
                    self.send_request(
                        ID_SESSION_SEAT,
                        wire::METHOD_SET_CONFIG_OPTION,
                        &wire::SetConfigOptionParams {
                            session_id: sid,
                            config_id,
                            value,
                        },
                    )
                    .await?;
                    let answered: Value = self
                        .await_response(ID_SESSION_SEAT, "session/set_config_option")
                        .await?;
                    // The mode answer is the complete state too: what was set still holds.
                    self.confirm_holds(answered.get("configOptions"))?;
                }
                seats::ModeDoor::Mode { mode_id } => {
                    self.send_request(
                        ID_SESSION_SEAT,
                        wire::METHOD_SET_MODE,
                        &wire::SetModeParams {
                            session_id: sid,
                            mode_id,
                        },
                    )
                    .await?;
                    let _: Value = self
                        .await_response(ID_SESSION_SEAT, "session/set_mode")
                        .await?;
                }
            }
        }
        Ok(())
    }

    async fn send_request(
        &mut self,
        id: u64,
        method: &str,
        params: &impl serde::Serialize,
    ) -> Result<(), HarnessError> {
        let line = wire::request_line(id, method, params).map_err(session_err)?;
        self.write_line(&line).await
    }

    /// Write one line; a write that fails after the prompt ends the call's activity on the
    /// transport, whatever frame it was answering.
    async fn write_line(&mut self, line: &str) -> Result<(), HarnessError> {
        let written = self.write_frame(line).await;
        written.inspect_err(|_| activity::write_failed(self.progress.as_ref()))
    }

    /// Write one line's bytes — deadlined like the read half: a peer that
    /// stops READING its stdin fills the pipe and blocks us here, and
    /// a driver blocked in `write_all` is not reading either (the
    /// mutual wedge · review 2026-08-06).
    async fn write_frame(&mut self, line: &str) -> Result<(), HarnessError> {
        let idle = self.idle;
        let stalled = || HarnessError::Session {
            reason: format!(
                "transport: the agent stopped reading its input for {}s \
                 (write deadline) — the session is abandoned",
                idle.as_secs_f32()
            ),
        };
        tokio::time::timeout(idle, self.writer.write_all(line.as_bytes()))
            .await
            .map_err(|_| stalled())?
            .map_err(|e| io_err(&e))?;
        tokio::time::timeout(idle, self.writer.write_all(b"\n"))
            .await
            .map_err(|_| stalled())?
            .map_err(|e| io_err(&e))?;
        tokio::time::timeout(idle, self.writer.flush())
            .await
            .map_err(|_| stalled())?
            .map_err(|e| io_err(&e))
    }

    /// Await the response to `id`, routing any interleaved beat that
    /// arrives first (updates may precede a handshake response).
    async fn await_response<T: serde::de::DeserializeOwned>(
        &mut self,
        id: u64,
        what: &str,
    ) -> Result<T, HarnessError> {
        match self.await_answer(id).await? {
            Ok(result) => parse_payload(result, what),
            Err(answered) => Err(request_error(
                answered.code,
                answered.message,
                answered.kind.as_deref(),
            )),
        }
    }

    /// [`Self::await_response`] before its judgment: the result `id` was answered with, or the
    /// error answer itself, kept apart from a transport that failed or a beat refused on the
    /// way (the outer error).
    async fn await_answer(&mut self, id: u64) -> Result<Result<Value, ErrorAnswer>, HarnessError> {
        loop {
            let line = read_bounded_line(&mut self.reader, &mut self.pending, self.idle).await?;
            match wire::parse_line(&line).map_err(session_err)? {
                Incoming::Response { id: got, result } if got == id => {
                    return Ok(Ok(result));
                }
                Incoming::ErrorResponse {
                    id: got,
                    code,
                    message,
                    kind,
                    ..
                } if got == id => {
                    return Ok(Err(ErrorAnswer {
                        code,
                        message,
                        kind,
                    }));
                }
                Incoming::Notification { method, params }
                    if method == wire::METHOD_SESSION_UPDATE =>
                {
                    if let Some(completion) = self.completion {
                        crate::authoring::acp::judge_update(&params["update"], completion)?;
                    } else if self.turn.ours(params["sessionId"].as_str()) {
                        self.agent_notice(&params["update"]).await;
                    }
                }
                // The seat's account snapshot, sent after `initialize`: kept to date a rate
                // limit (#2458).
                Incoming::Notification { method, params }
                    if method == wire::METHOD_QUOTA_STATUS_UPDATE =>
                {
                    self.quota_snapshot = Some(params);
                }
                Incoming::Request { id, method, .. } => {
                    if let Some(completion) = self.completion {
                        return Err(crate::authoring::acp::refusal(&format!(
                            "{} requested a client action before the prompt",
                            completion.label()
                        )));
                    }
                    // Nothing is granted outside a turn: a permission ask before the prompt
                    // precedes the confinement, one during the close comes after the turn
                    // (`close.rs`); either hears `cancelled`, any other call is refused, and
                    // both are witnessed.
                    if method == wire::METHOD_REQUEST_PERMISSION {
                        let cancelled = PermissionResult::cancelled();
                        let line = wire::response_line(&id, &cancelled).map_err(session_err)?;
                        self.write_line(&line).await?;
                        let _ = self
                            .event_tx
                            .send(Ok(HarnessEvent::ClientCallRefused { method }))
                            .await;
                    } else {
                        self.refuse_client_call(&id, method).await?;
                    }
                }
                _ => {} // interleaved beats before the handshake settles
            }
        }
    }
}

/// An error answer to one of the client's requests, as the adapter gave it: its code, its
/// words and its typed kind, if any.
struct ErrorAnswer {
    code: i64,
    message: String,
    kind: Option<String>,
}

/// What a session advertises, read purely: the model option, the current model, the offered
/// values, a mode door for an intent. Every agent measured on 2026-09-22 spells these the same
/// way (`configOptions[{id, category, currentValue, options[{value, name}]}]`,
/// `models{currentModelId, availableModels[{modelId, name}]}`, `modes{currentModeId,
/// availableModes[{id, name}]}`).
mod seats;

/// The model a session offers under another spelling, from what the adapter states.
mod known;

/// The native reasoning effort: discovered on the refreshed configuration, applied through
/// the session's own option id, read back before the prompt.
mod effort;

/// The service tier: the language's word bound to the adapter's measured speed option,
/// applied after the effort and read back before the prompt.
mod speed;

/// A session's offer, read without a prompt: the same handshake, `session/new` and model
/// selection as a run, then the models, the reasoning values and the service tiers the
/// session lists, and nothing after.
mod offer;
pub(crate) use offer::read_offer;

/// The session's own `initialize`, judged by the spawner when it lent its judgment.
mod start;
pub(crate) use start::StartJudge;

/// The consumer's stop of a turn: `session/cancel` once, the pending asks `cancelled`, the turn
/// read to its end within a bound.
mod stop;

/// The close of an agent session after its last turn, when the adapter advertised one.
mod close;

/// The session's title, given before any selection and any prompt on a codex-acp that lets a
/// client set it.
mod title;

/// The model of a task that names none, selected and read back on an adapter that reports it
/// apart from the program it drives.
mod hold;

/// A completion profile's required session mode, applied and read back before the prompt.
mod mode;

/// An agent task's confinement: the measured mode its permits allow, applied and read back
/// before the prompt, then held for the turn (NIK-266).
mod confine;

/// The paths a permission ask names, projected onto the session root (NIK-266).
mod anchor;

/// The state folders a search reaches, found on disk.
mod state_walk;

/// One ACP session kept open across turns (`crate::conversation`).
pub(crate) mod conversation;

/// The prompt's content blocks: its text, then the images an agent that advertises image
/// prompts receives.
mod prompt;

/// An agent turn's facts beyond its text on the agent path: where its last message starts, what
/// the adapter reports about its tokens, context, cost and model. Where each message of a turn
/// starts is one rule, which each turn of a conversation follows too (`turn::Messages`).
mod turn;

/// The seat's session folder, read after the turns of a task that declares `images:`
/// (`crate::session_folder`).
mod folder;
/// The calls among them that made an image, as the route's recognizer reads them, each sent
/// right after its call (`HarnessImageRequest`).
pub(crate) mod image_requests;
/// The engine's own tool server on an agent session: admitted on `initialize`, named in
/// `session/new`, the asks about its tools answered here, the idle deadline held off while a
/// call of one of them is open.
mod mount;
/// An adapter's session notices on the agent path: counted, surfaced up to a bound, never text.
mod notice;
/// The tool calls an agent session's harness reports, each sent once (`HarnessToolCall`).
mod tool_calls;

/// What a permission ask is judged with: its own facts and its call's, together.
mod reach;
/// The session's blocking file reads, each off the async executor within its idle deadline.
/// The session reads off the executor, also run by the engine's image tool server.
pub(crate) mod walk;

/// The engine's verdict → the wire outcome, by the rule the conversation
/// path answers with (`crate::conversation::answer`): `AllowOnce` selects
/// the agent's `allow_once` option, and every other verdict (`Deny`, or a
/// FUTURE variant, refused conservatively) its first `reject_once` option
/// in the harness's order. What follows is the harness's: an option may
/// let the agent go on without the tool, or end the turn (codex-acp
/// 1.13.1's `cancel`, as read in its source). `allow_always` and
/// `reject_always` are NEVER selected (A-5): a verdict whose one-time
/// option is not offered answers `cancelled`, fail-closed. A dropped ask
/// reaches here with no options ([`ReplyGuard`]), so it always answers
/// `cancelled`.
fn permission_outcome(
    decision: PermissionDecision,
    options: &[wire::PermissionOptionIn],
) -> PermissionResult {
    let allowed = matches!(decision, PermissionDecision::AllowOnce);
    crate::conversation::answer(allowed, options)
}

struct ReplyGuard {
    tx: Option<mpsc::UnboundedSender<(Value, PermissionDecision, Vec<wire::PermissionOptionIn>)>>,
    id: Value,
    options: Vec<wire::PermissionOptionIn>,
}

impl ReplyGuard {
    fn answer(&mut self, decision: PermissionDecision) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send((self.id.clone(), decision, std::mem::take(&mut self.options)));
        }
    }
}

impl Drop for ReplyGuard {
    fn drop(&mut self) {
        // Unanswered = Deny (fail-closed), and the engine is gone: the
        // options are cleared first, so no option can be selected and
        // the agent hears `cancelled`, never a refusal it may go on after.
        self.options.clear();
        self.answer(PermissionDecision::Deny);
    }
}

fn session_err(e: impl std::fmt::Display) -> HarnessError {
    HarnessError::Session {
        reason: e.to_string(),
    }
}

fn io_err(e: &std::io::Error) -> HarnessError {
    HarnessError::Session {
        reason: format!("transport: {e}"),
    }
}

fn parse_payload<T: serde::de::DeserializeOwned>(v: Value, what: &str) -> Result<T, HarnessError> {
    serde_json::from_value(v).map_err(|e| HarnessError::Session {
        reason: format!("{what}: malformed payload: {e}"),
    })
}

/// Read one newline-terminated line, bounded at [`MAX_LINE_BYTES`] —
/// overflow and EOF are both session deaths with their own words.
///
/// CANCEL SAFETY, the load-bearing detail: `read_until` is only
/// conditionally cancel-safe — tokio's own contract says partial bytes
/// are appended to `buf` and the call may be resumed, which holds ONLY
/// if the CALLER owns `buf` across the cancellation. This future is a
/// `select!` branch (the reply lane can win the race), so the
/// accumulator lives on the DRIVER, not here: a future-local buffer
/// dropped mid-line silently ate bytes already consumed out of the
/// `BufReader`, and the next read started mid-frame — truncation
/// reported as the peer's invalid JSON (found by review 2026-08-06,
/// verified against `tokio::io::AsyncBufReadExt::read_until` docs).
async fn read_bounded_line<R: AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
    buf: &mut Vec<u8>,
    idle: std::time::Duration,
) -> Result<String, HarnessError> {
    loop {
        let budget = (MAX_LINE_BYTES + 1).saturating_sub(buf.len());
        let mut limited = reader.take(budget as u64);
        // The idle deadline (the anti-wedge · refuted 2026-08-06): the
        // size bound alone let a peer write half a line and go silent
        // WITHOUT closing its pipe — no EOF, no overflow, no newline,
        // a driver hung forever. Each frame read waits at most `idle`
        // for its newline: a frame that arrives resets it, the bytes of
        // an unfinished frame do not (the timeout wraps the whole
        // `read_until`), so a frame trickling in longer than `idle` ends
        // the session too.
        let n = tokio::time::timeout(idle, limited.read_until(b'\n', buf))
            .await
            .map_err(|_| HarnessError::Session {
                reason: format!(
                    "transport: the agent sent nothing for {}s (idle deadline) \
                     — the session is abandoned",
                    idle.as_secs_f32()
                ),
            })?
            .map_err(|e| io_err(&e))?;
        if buf.last() == Some(&b'\n') {
            buf.pop();
            let line =
                String::from_utf8(std::mem::take(buf)).map_err(|_| HarnessError::Session {
                    reason: "transport: line is not UTF-8".to_owned(),
                })?;
            return Ok(line);
        }
        if n == 0 {
            return Err(HarnessError::Session {
                reason: PIPE_CLOSED.to_owned(),
            });
        }
        if buf.len() > MAX_LINE_BYTES {
            return Err(HarnessError::Session {
                reason: format!(
                    "transport: line exceeds the {MAX_LINE_BYTES}-byte bound (update overflow)"
                ),
            });
        }
    }
}

/// The session death an agent that closes its pipe leaves.
const PIPE_CLOSED: &str = "transport: the agent closed the pipe mid-run";

/// The adapter's typed kind of an error that a lost sign-in raises.
const SIGN_IN_KIND: &str = "authentication_failed";

// codex-acp's kind of an exhausted usage quota, on the `-32603` it fails the prompt with when
// the client did not advertise `sessionFailure`: final, as its typed failure offers no retry.
// Its error line carries the adapter's own words for it (`wire::parse_line`).
use wire::QUOTA_KIND;

/// The reason a harness whose app refuses the account is unavailable, in our own words. ACP's
/// `auth_required` (`-32000`) carries more than a lost sign-in: adapters also answer it for a
/// plan that does not include the app, for a client the service no longer serves and for a
/// provider key the app's configured model needs, and signing in again heals none of those, so
/// the words name the three causes the app's account decides, and [`signed_out`] quotes the
/// app's own refusal beside them (#2375).
pub(crate) const SIGN_IN_EXPIRED: &str = "the app refused this account: its sign-in has expired or was revoked, or its plan or client \
     is not served";

/// The unavailable harness a refused account leaves: no retry heals it before the human signs
/// in again, changes the account's plan or gives the app what it asks for. The app's own
/// refusal rides after our sentence, so an expired sign-in, a plan without the product and a
/// missing provider key read apart: quoted as every seat's words are ([`crate::quote`]: one
/// line, no path, no control character, no run that could be a key or a token, at most
/// [`crate::offer::MAX_REASON_BYTES`] bytes), with no word that names an address (an account's
/// e-mail), between quotation marks.
pub(crate) fn signed_out(said: &str) -> HarnessError {
    let shown: Vec<&str> = said
        .split_whitespace()
        .map(|word| if word.contains('@') { "…" } else { word })
        .collect();
    let quoted = crate::quote::quoted(&shown.join(" "));
    let reason = if quoted.is_empty() {
        SIGN_IN_EXPIRED.to_owned()
    } else {
        format!("{SIGN_IN_EXPIRED}; the app said: \"{quoted}\"")
    };
    HarnessError::Unavailable { reason }
}

/// Whether `error` is the lost sign-in [`signed_out`] gives, by the sentence it opens with. The
/// rule for a turn that fails with it (`turn.rs`): a lost sign-in counts no call unless the seat
/// reported output with it; then it keeps its counts and counts one call.
pub(crate) fn is_signed_out(error: &HarnessError) -> bool {
    matches!(error, HarnessError::Unavailable { reason } if reason.starts_with(SIGN_IN_EXPIRED))
}

/// The failure an error answer to the prompt is. The adapter's typed kind it knows keeps its
/// classification: `authentication_failed` is a lost sign-in, whatever the code, and codex-acp's
/// `usageLimitExceeded` is a final refusal, never the retried `-32603` it rides. ACP's quota
/// error (`-32003`), from a release that answers a spent quota with it (`air`: codex-acp 2.x,
/// `HarnessBoundary::answers_air`), is a failed turn on a spent quota, no retry offered, with
/// the instant the quota comes back when the answer named one (`resets_at`, in UTC), else when
/// Codex's own sentence dates it (`wire::titled_reset`): the record
/// a spent quota leaves on 1.13.1 too (`wire::with_codex_quota`). From any other adapter or
/// release, `-32003` is a code like any other. Without one (no kind, or a
/// kind this client does not know), the code decides, by the same table as an answer to a
/// request before the prompt ([`request_error`]): `-32000` (authentication required) is a lost
/// sign-in, final; `-32603` (internal error) is a session that ended before a complete answer,
/// which a retry may heal; every other code, an undefined one or none included, is the final
/// refusal it is. An unknown code fails closed: it is never retried.
fn answered_error(
    code: i64,
    message: String,
    kind: Option<&str>,
    (resets_at, air): (Option<String>, bool),
) -> HarnessError {
    answered_error_dated(code, message, kind, (resets_at, air), wire::titled_reset)
}

/// [`answered_error`], a spent quota whose answer names no instant dated by `dated` from
/// Codex's own sentence, the words before Nika's code.
fn answered_error_dated(
    code: i64,
    message: String,
    kind: Option<&str>,
    (resets_at, air): (Option<String>, bool),
    dated: impl FnOnce(&str) -> Option<nika_kernel::ai::harness::SeatQuota>,
) -> HarnessError {
    if air && code == wire::QUOTA_EXCEEDED && kind != Some(SIGN_IN_KIND) {
        let quota = match resets_at {
            Some(at) => nika_kernel::ai::harness::SeatQuota::resetting(at, "UTC".to_owned()),
            None => (message.strip_suffix(&format!(" (jsonrpc {code})")))
                .and_then(dated)
                .unwrap_or_else(nika_kernel::ai::harness::SeatQuota::unread),
        };
        return spent_quota(&message, quota);
    }
    request_error(code, message, kind)
}

impl<R, W> Driver<R, W>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    /// The failure an error answer to the prompt is ([`answered_error`]): its `-32003` is a spent
    /// quota only from a release that answers one so ([`Self::answers_air`]).
    fn answered(
        &self,
        code: i64,
        message: String,
        kind: Option<&str>,
        resets_at: Option<String>,
    ) -> HarnessError {
        answered_error(code, message, kind, (resets_at, self.answers_air()))
    }
}

/// The failed turn a spent quota is, in Nika's words around the adapter's: until when, when the
/// answer or its sentence said so.
fn spent_quota(message: &str, quota: nika_kernel::ai::harness::SeatQuota) -> HarnessError {
    let until = quota
        .resets_at
        .as_deref()
        .map(|at| format!(" until {at}"))
        .unwrap_or_default();
    HarnessError::TurnFailed {
        category: nika_kernel::ai::harness::TurnFailureCategory::Limit,
        retry_offered: false,
        reason: format!(
            "the harness reported its usage quota is spent{until}; its report: \"{message}\""
        ),
        quota: Some(quota),
    }
}

/// ACP's `auth_required` error code: authentication is required before the operation (ACP v1
/// schema, `ErrorCode`, <https://agentclientprotocol.com/protocol/v1/schema>).
const AUTH_REQUIRED: i64 = -32000;

/// JSON-RPC 2.0's internal error (§5.1), which the ACP v1 schema keeps as `-32603`.
const INTERNAL_ERROR: i64 = -32603;

/// The failure an error answer to a request before the prompt is (`initialize`, `session/new`,
/// a model, effort, tier or mode selection), by the code the ACP v1 schema defines for it
/// (`ErrorCode`, <https://agentclientprotocol.com/protocol/v1/schema>):
///
/// - the adapter's typed `authentication_failed` kind, or `-32000` (authentication required):
///   a refused account (a lost sign-in, or a plan or client the app does not serve), final
///   until the human signs in again or changes the plan;
/// - `-32603` (internal error): a session that did not open, which a retry may open (codex-acp
///   answered `session/new` on a loaded machine with it, « workspace routing discovery timed
///   out »), unless it carries codex-acp's `usageLimitExceeded` kind, an exhausted quota no
///   retry heals;
/// - every other code, the request refusals `-32700`, `-32600`, `-32601` and `-32602`,
///   `-32002` (resource not found) and any code the schema leaves undefined: the final refusal
///   it is. An unknown code fails closed: it is never retried.
fn request_error(code: i64, message: String, kind: Option<&str>) -> HarnessError {
    if kind == Some(SIGN_IN_KIND) || code == AUTH_REQUIRED {
        return signed_out(&message);
    }
    match code {
        INTERNAL_ERROR if kind != Some(QUOTA_KIND) => HarnessError::Session { reason: message },
        _ => HarnessError::Refused { reason: message },
    }
}

/// The targets `own` and `union` name (each joined with ` · `), `own`'s first, each once: held
/// for the bridge, which shows only the hosts they reach.
fn merged(own: Option<&str>, union: Option<&str>) -> Option<String> {
    let mut targets: Vec<&str> = Vec::new();
    for target in own
        .into_iter()
        .chain(union)
        .flat_map(|joined| joined.split(" · "))
    {
        if !targets.contains(&target) {
            targets.push(target);
        }
    }
    (!targets.is_empty()).then(|| targets.join(" · "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::BufReader as TestReader;

    /// ACP's quota error, as codex-acp 2.16.1 answers a prompt on a spent quota (read in its
    /// source, `QuotaExceededError`): a failed turn on a limit that offers no retry, a spent
    /// quota with the instant it comes back when the answer named one, unread when it did not.
    /// A lost sign-in's kind still reads as a lost sign-in. From a release that does not answer
    /// a spent quota so, the code is a refusal like any other.
    #[test]
    fn a_quota_error_is_a_spent_quota_with_its_reset() {
        use nika_kernel::ai::harness::{SeatQuota, TurnFailureCategory};
        let said = "You've hit your usage limit. (jsonrpc -32003)";
        let at = "2026-12-23T20:49:57Z";
        let failure = answered_error(
            wire::QUOTA_EXCEEDED,
            said.into(),
            None,
            (Some(at.into()), true),
        );
        assert!(!failure.is_transient());
        let HarnessError::TurnFailed {
            category,
            retry_offered,
            reason,
            quota,
        } = failure
        else {
            panic!("a failed turn");
        };
        assert_eq!(category, TurnFailureCategory::Limit);
        assert!(!retry_offered);
        assert_eq!(
            quota,
            Some(SeatQuota::resetting(at.to_owned(), "UTC".to_owned()))
        );
        assert_eq!(
            reason,
            format!(
                "the harness reported its usage quota is spent until {at}; its report: \"{said}\""
            )
        );
        // codex-acp 2.16.1's answer on a session that has not read the account's allowance
        // names no instant (measured 2026-12-19): its sentence dates the reset, read as a title.
        let live = "You’ve hit your usage limit. Visit https://chatgpt.com/settings/usage to \
                    purchase more credits or try again at Dec 23rd, 2026 9:49 PM.";
        let dated = answered_error_dated(
            wire::QUOTA_EXCEEDED,
            format!("{live} (jsonrpc -32003)"),
            None,
            (None, true),
            // Paris in December, read on the day the run failed.
            |said| wire::titled_reset_on(said, "2026-12-19T18:49:00Z", 1),
        );
        let HarnessError::TurnFailed { quota, reason, .. } = dated else {
            panic!("a failed turn");
        };
        assert_eq!(
            quota,
            Some(SeatQuota::resetting(
                "2026-12-23T20:49:00Z".to_owned(),
                "Test/Zone".to_owned()
            ))
        );
        assert!(
            reason.starts_with(
                "the harness reported its usage quota is spent until 2026-12-23T20:49:00Z; "
            ),
            "{reason}"
        );
        let unread = answered_error(wire::QUOTA_EXCEEDED, said.into(), None, (None, true));
        let HarnessError::TurnFailed { quota, reason, .. } = unread else {
            panic!("a failed turn");
        };
        assert_eq!(quota, Some(SeatQuota::unread()));
        assert!(reason.starts_with("the harness reported its usage quota is spent; "));
        let expired = answered_error(
            wire::QUOTA_EXCEEDED,
            "m".into(),
            Some(SIGN_IN_KIND),
            (None, true),
        );
        assert!(is_signed_out(&expired), "{expired:?}");
        // Any other code keeps its table.
        assert!(matches!(
            answered_error(-32602, "m".into(), None, (Some(at.into()), true)),
            HarnessError::Refused { .. }
        ));
        // Another adapter's or release's -32003 is no spent quota: the final refusal it is.
        let elsewhere = answered_error(
            wire::QUOTA_EXCEEDED,
            said.into(),
            None,
            (Some(at.into()), false),
        );
        let HarnessError::Refused { reason } = &elsewhere else {
            panic!("a refusal: {elsewhere:?}");
        };
        assert!(reason.contains(said), "{reason}");
    }

    /// Read one line from the scripted agent's side of the pipe.
    async fn agent_read(
        reader: &mut TestReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>,
    ) -> Value {
        let mut line = String::new();
        reader
            .read_line(&mut line)
            .await
            .expect("agent reads a line");
        serde_json::from_str(line.trim_end()).expect("client lines are valid JSON")
    }

    async fn agent_write(writer: &mut tokio::io::WriteHalf<tokio::io::DuplexStream>, v: &Value) {
        let mut line = serde_json::to_string(v).expect("test JSON");
        line.push('\n');
        writer
            .write_all(line.as_bytes())
            .await
            .expect("agent writes");
    }

    /// The scripted handshake every dialogue opens with: assert the
    /// client's initialize + session/new, answer both, and return the
    /// prompt request it then sends.
    async fn script_handshake(
        reader: &mut TestReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>,
        writer: &mut tokio::io::WriteHalf<tokio::io::DuplexStream>,
    ) -> Value {
        let init = agent_read(reader).await;
        assert_eq!(init["method"], "initialize");
        assert_eq!(init["params"]["protocolVersion"], 1);
        agent_write(
            writer,
            &serde_json::json!({"jsonrpc":"2.0","id":init["id"],
                "result":{"protocolVersion":1,"agentCapabilities":{}}}),
        )
        .await;

        let new = agent_read(reader).await;
        assert_eq!(new["method"], "session/new");
        assert!(new["params"]["cwd"].is_string());
        agent_write(
            writer,
            &serde_json::json!({"jsonrpc":"2.0","id":new["id"],
                "result":{"sessionId":"s-test"}}),
        )
        .await;

        let prompt = agent_read(reader).await;
        assert_eq!(prompt["method"], "session/prompt");
        assert_eq!(prompt["params"]["sessionId"], "s-test");
        prompt
    }

    fn chunk(text: &str) -> Value {
        serde_json::json!({"jsonrpc":"2.0","method":"session/update","params":{
            "sessionId":"s-test",
            "update":{"sessionUpdate":"agent_message_chunk",
                      "content":{"type":"text","text":text}}}})
    }

    async fn collect(mut stream: HarnessEventStream) -> (Vec<String>, Option<HarnessOutcome>) {
        use futures_core::Stream as _;
        let mut chunks = Vec::new();
        let mut outcome = None;
        // Poll the stream to completion via a tiny hand pump (no
        // StreamExt dep): poll_next in a poll_fn loop.
        loop {
            let next = std::future::poll_fn(|cx| Pin::new(&mut stream).poll_next(cx)).await;
            match next {
                Some(Ok(HarnessEvent::MessageChunk { text })) => chunks.push(text),
                Some(Ok(HarnessEvent::Completed { outcome: o })) => {
                    outcome = Some(*o);
                }
                Some(Ok(_)) => {}
                Some(Err(e)) => panic!("stream error: {e}"),
                None => break,
            }
        }
        (chunks, outcome)
    }

    #[tokio::test]
    async fn a_happy_turn_streams_chunks_and_completes() {
        let (ours, theirs) = tokio::io::duplex(64 * 1024);
        let (client_read, client_write) = tokio::io::split(ours);
        let (agent_read_half, agent_write_half) = tokio::io::split(theirs);

        let agent = tokio::spawn(async move {
            let mut r = TestReader::new(agent_read_half);
            let mut w = agent_write_half;
            let prompt = script_handshake(&mut r, &mut w).await;
            assert_eq!(prompt["params"]["prompt"][0]["type"], "text");
            assert_eq!(prompt["params"]["prompt"][0]["text"], "hello harness");
            agent_write(&mut w, &chunk("the mock ")).await;
            agent_write(&mut w, &chunk("heard you")).await;
            agent_write(
                &mut w,
                &serde_json::json!({"jsonrpc":"2.0","id":prompt["id"],
                    "result":{"stopReason":"end_turn"}}),
            )
            .await;
        });

        let stream = drive(
            client_read,
            client_write,
            HarnessRequest::new("hello harness", "/tmp"),
        );
        let (chunks, outcome) = collect(stream).await;
        agent.await.expect("scripted agent completes");
        assert_eq!(chunks, vec!["the mock ", "heard you"]);
        let outcome = outcome.expect("a completed turn carries its outcome");
        assert_eq!(outcome.output, "the mock heard you");
        assert!(
            outcome.usage.is_none(),
            "no usage seat on wire v1 — absent stays absent"
        );
    }

    /// A scripted session/new answer carrying what the agent advertises, then whatever the
    /// client sends next (a seat request, or the prompt).
    async fn script_handshake_with(
        reader: &mut TestReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>,
        writer: &mut tokio::io::WriteHalf<tokio::io::DuplexStream>,
        advertised: Value,
    ) -> Value {
        let init = agent_read(reader).await;
        assert_eq!(init["method"], "initialize");
        agent_write(
            writer,
            &serde_json::json!({"jsonrpc":"2.0","id":init["id"],
                "result":{"protocolVersion":1,"agentCapabilities":{}}}),
        )
        .await;
        let new = agent_read(reader).await;
        assert_eq!(new["method"], "session/new");
        let mut result = advertised;
        result["sessionId"] = Value::String("s-test".to_owned());
        agent_write(
            writer,
            &serde_json::json!({"jsonrpc":"2.0","id":new["id"],"result":result}),
        )
        .await;
        agent_read(reader).await
    }

    fn model_options(current: &str, offered: &[&str]) -> Value {
        serde_json::json!({"configOptions":[{"id":"model","name":"Model","category":"model","type":"select",
            "currentValue":current,
            "options":offered.iter().map(|v| serde_json::json!({"value":v,"name":v})).collect::<Vec<_>>()}]})
    }

    async fn end_turn(writer: &mut tokio::io::WriteHalf<tokio::io::DuplexStream>, prompt: &Value) {
        agent_write(writer, &chunk("ok")).await;
        agent_write(
            writer,
            &serde_json::json!({"jsonrpc":"2.0","id":prompt["id"],"result":{"stopReason":"end_turn"}}),
        )
        .await;
    }

    #[tokio::test]
    async fn a_requested_model_is_set_through_the_config_option_before_the_prompt() {
        let (ours, theirs) = tokio::io::duplex(64 * 1024);
        let (client_read, client_write) = tokio::io::split(ours);
        let (agent_read_half, agent_write_half) = tokio::io::split(theirs);
        let agent = tokio::spawn(async move {
            let mut r = TestReader::new(agent_read_half);
            let mut w = agent_write_half;
            let seat =
                script_handshake_with(&mut r, &mut w, model_options("k3", &["k3", "k3-256k"]))
                    .await;
            assert_eq!(seat["method"], "session/set_config_option");
            assert_eq!(seat["params"]["sessionId"], "s-test");
            assert_eq!(seat["params"]["configId"], "model");
            assert_eq!(seat["params"]["value"], "k3-256k");
            let answered = model_options("k3-256k", &["k3", "k3-256k"]);
            agent_write(
                &mut w,
                &serde_json::json!({"jsonrpc":"2.0","id":seat["id"],"result":answered}),
            )
            .await;
            let prompt = agent_read(&mut r).await;
            assert_eq!(prompt["method"], "session/prompt");
            end_turn(&mut w, &prompt).await;
        });
        let stream = drive(
            client_read,
            client_write,
            HarnessRequest::new("hello", "/tmp").with_requested_model("kimi-code/k3-256k"),
        );
        let (_, outcome) = collect(stream).await;
        agent.await.expect("scripted agent completes");
        let o = outcome.expect("completed");
        let seen = (o.observed_model.as_deref(), o.observed_model_source);
        assert_eq!(
            seen,
            (Some("k3-256k"), Some(ModelProvenance::ConfirmedSelection))
        );
    }

    #[tokio::test]
    async fn a_model_the_harness_does_not_offer_refuses_before_any_prompt() {
        let (ours, theirs) = tokio::io::duplex(64 * 1024);
        let (client_read, client_write) = tokio::io::split(ours);
        let (agent_read_half, agent_write_half) = tokio::io::split(theirs);
        let agent = tokio::spawn(async move {
            let mut r = TestReader::new(agent_read_half);
            let mut w = agent_write_half;
            let init = agent_read(&mut r).await;
            agent_write(
                &mut w,
                &serde_json::json!({"jsonrpc":"2.0","id":init["id"],
                    "result":{"protocolVersion":1,"agentCapabilities":{}}}),
            )
            .await;
            let new = agent_read(&mut r).await;
            let mut result = model_options("k3", &["k3"]);
            result["sessionId"] = Value::String("s-test".to_owned());
            agent_write(
                &mut w,
                &serde_json::json!({"jsonrpc":"2.0","id":new["id"],"result":result}),
            )
            .await;
            // Nothing else: the client must refuse without a prompt.
        });
        let mut stream = drive(
            client_read,
            client_write,
            HarnessRequest::new("hello", "/tmp").with_requested_model("kimi-code/gpt-9"),
        );
        let first = std::future::poll_fn(|cx| Pin::new(&mut stream).poll_next(cx)).await;
        agent.await.expect("scripted agent completes");
        match first {
            Some(Err(HarnessError::Selection { reason })) => {
                assert!(
                    reason.contains("gpt-9") && reason.contains("k3"),
                    "{reason}"
                );
            }
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn without_a_requested_model_the_current_one_is_observed_and_nothing_is_set() {
        let (ours, theirs) = tokio::io::duplex(64 * 1024);
        let (client_read, client_write) = tokio::io::split(ours);
        let (agent_read_half, agent_write_half) = tokio::io::split(theirs);
        let agent = tokio::spawn(async move {
            let mut r = TestReader::new(agent_read_half);
            let mut w = agent_write_half;
            let prompt =
                script_handshake_with(&mut r, &mut w, model_options("k3", &["k3", "k3-256k"]))
                    .await;
            assert_eq!(
                prompt["method"], "session/prompt",
                "no seat request without a model"
            );
            end_turn(&mut w, &prompt).await;
        });
        let stream = drive(
            client_read,
            client_write,
            HarnessRequest::new("hello", "/tmp").with_requested_model("kimi-code/default"),
        );
        let (_, outcome) = collect(stream).await;
        agent.await.expect("scripted agent completes");
        let o = outcome.expect("completed");
        let seen = (o.observed_model.as_deref(), o.observed_model_source);
        assert_eq!(seen, (Some("k3"), Some(ModelProvenance::SessionConfig)));
    }

    #[tokio::test]
    async fn a_legacy_models_list_is_set_through_session_set_model_and_a_read_only_intent_picks_plan()
     {
        let (ours, theirs) = tokio::io::duplex(64 * 1024);
        let (client_read, client_write) = tokio::io::split(ours);
        let (agent_read_half, agent_write_half) = tokio::io::split(theirs);
        let agent = tokio::spawn(async move {
            let mut r = TestReader::new(agent_read_half);
            let mut w = agent_write_half;
            let advertised = serde_json::json!({
                "models":{"currentModelId":"sonnet","availableModels":[{"modelId":"sonnet","name":"Sonnet"},{"modelId":"opus","name":"Opus"}]},
                "modes":{"currentModeId":"default","availableModes":[{"id":"default","name":"Default"},{"id":"plan","name":"Plan Mode"}]}
            });
            let seat = script_handshake_with(&mut r, &mut w, advertised).await;
            assert_eq!(seat["method"], "session/set_model");
            assert_eq!(seat["params"]["modelId"], "opus");
            agent_write(
                &mut w,
                &serde_json::json!({"jsonrpc":"2.0","id":seat["id"],"result":{}}),
            )
            .await;
            let mode = agent_read(&mut r).await;
            assert_eq!(mode["method"], "session/set_mode");
            assert_eq!(mode["params"]["modeId"], "plan");
            agent_write(
                &mut w,
                &serde_json::json!({"jsonrpc":"2.0","id":mode["id"],"result":{}}),
            )
            .await;
            let prompt = agent_read(&mut r).await;
            assert_eq!(prompt["method"], "session/prompt");
            end_turn(&mut w, &prompt).await;
        });
        let stream = drive(
            client_read,
            client_write,
            HarnessRequest::new("hello", "/tmp")
                .with_requested_model("claude-code/Opus")
                .with_requested_mode("read-only"),
        );
        let (_, outcome) = collect(stream).await;
        agent.await.expect("scripted agent completes");
        let o = outcome.expect("completed"); // set_model echoes nothing: accepted, not attested
        let seen = (o.observed_model.as_deref(), o.observed_model_source);
        assert_eq!(seen, (Some("opus"), Some(ModelProvenance::AcceptedRequest)));
    }

    #[test]
    fn a_requested_model_must_name_an_offered_id_or_display_name() {
        let models = serde_json::json!({"currentModelId":"fable","availableModels":[
            {"modelId":"default","name":"Default (recommended)"},{"modelId":"sonnet","name":"Sonnet"},
            {"modelId":"haiku","name":"Haiku"},{"modelId":"fable","name":"fable"}]});
        assert_eq!(
            seats::offered_model(Some(&models), "claude-sonnet-4-5"),
            None,
            "an unoffered provider model must not silently become a family alias"
        );
        assert_eq!(
            seats::offered_model(Some(&models), "Sonnet").as_deref(),
            Some("sonnet")
        );
        assert_eq!(seats::offered_model(Some(&models), "claude-opus-4-6"), None);
        assert_eq!(seats::offered_model(Some(&models), "sonnetish"), None);
        let option = serde_json::json!({"id":"model","category":"model","currentValue":"grok-4.7",
            "options":[{"value":"grok-4.7","name":"Grok 4.7"},{"value":"grok-4.7-build-fast","name":"Grok 4.7 Fast"}]});
        assert_eq!(
            seats::offered_option(Some(&option), "grok-4.7"),
            Some(("model".to_owned(), Value::String("grok-4.7".to_owned())))
        );
        assert_eq!(
            seats::offered_option(Some(&option), "xai-grok-4.7").map(|(_, v)| v),
            None,
            "a model's extra prefix is not an advertised choice"
        );
    }

    #[tokio::test]
    async fn the_system_prompt_folds_ahead_of_the_user_text() {
        let (ours, theirs) = tokio::io::duplex(64 * 1024);
        let (client_read, client_write) = tokio::io::split(ours);
        let (agent_read_half, agent_write_half) = tokio::io::split(theirs);

        let agent = tokio::spawn(async move {
            let mut r = TestReader::new(agent_read_half);
            let mut w = agent_write_half;
            let prompt = script_handshake(&mut r, &mut w).await;
            let text = prompt["params"]["prompt"][0]["text"]
                .as_str()
                .expect("text");
            assert!(text.starts_with("be terse\n\n"), "{text}");
            assert!(text.ends_with("do it"), "{text}");
            agent_write(
                &mut w,
                &serde_json::json!({"jsonrpc":"2.0","id":prompt["id"],
                    "result":{"stopReason":"end_turn"}}),
            )
            .await;
        });

        let stream = drive(
            client_read,
            client_write,
            HarnessRequest::new("do it", "/tmp").with_system("be terse"),
        );
        let (_, outcome) = collect(stream).await;
        agent.await.expect("scripted agent completes");
        assert!(outcome.is_some());
    }

    #[tokio::test]
    async fn a_permission_ask_bridges_allow_once_and_never_allow_always() {
        let (ours, theirs) = tokio::io::duplex(64 * 1024);
        let (client_read, client_write) = tokio::io::split(ours);
        let (agent_read_half, agent_write_half) = tokio::io::split(theirs);

        let agent = tokio::spawn(async move {
            let mut r = TestReader::new(agent_read_half);
            let mut w = agent_write_half;
            let prompt = script_handshake(&mut r, &mut w).await;
            agent_write(
                &mut w,
                &serde_json::json!({"jsonrpc":"2.0","id":"ask-1",
                "method":"session/request_permission","params":{
                    "sessionId":"s-test",
                    "toolCall":{"title":"run `ls`","kind":"execute",
                                "_meta":{"claudeCode":{"toolName":"Bash"}},
                                "rawInput":{"command":"ls"}},
                    "options":[
                        {"optionId":"opt-always","name":"Always","kind":"allow_always"},
                        {"optionId":"opt-once","name":"Once","kind":"allow_once"}
                    ]}}),
            )
            .await;
            // The bridge must select the allow_once option — NEVER the
            // allow_always sitting first in the list (A-5).
            let answer = agent_read(&mut r).await;
            assert_eq!(answer["id"], "ask-1");
            assert_eq!(answer["result"]["outcome"]["outcome"], "selected");
            assert_eq!(answer["result"]["outcome"]["optionId"], "opt-once");
            agent_write(
                &mut w,
                &serde_json::json!({"jsonrpc":"2.0","id":prompt["id"],
                    "result":{"stopReason":"end_turn"}}),
            )
            .await;
        });

        let mut stream = drive(
            client_read,
            client_write,
            HarnessRequest::new("touch things", "/tmp"),
        );
        let mut outcome = None;
        loop {
            let next = std::future::poll_fn(|cx| Pin::new(&mut stream).poll_next(cx)).await;
            match next {
                Some(Ok(HarnessEvent::PermissionAsked {
                    question,
                    reply,
                    kind,
                    locations,
                    command,
                    command_prose,
                    ..
                })) => {
                    // The question's head: the ask's tool and kind, never its title.
                    assert_eq!(question, "Bash · execute");
                    assert_eq!(kind.as_deref(), Some("execute"));
                    assert_eq!(
                        (command, command_prose),
                        (Vec::<String>::new(), Some("ls".to_owned()))
                    );
                    assert!(locations.is_empty());
                    reply.respond(PermissionDecision::AllowOnce);
                }
                Some(Ok(HarnessEvent::Completed { outcome: o })) => outcome = Some(*o),
                Some(Ok(_)) => {}
                Some(Err(e)) => panic!("stream error: {e}"),
                None => break,
            }
        }
        agent.await.expect("scripted agent completes");
        assert!(outcome.is_some());
    }

    /// A reply dropped unanswered, with only an allow option offered,
    /// answers `cancelled` and never that allow (fail-closed). With no
    /// `reject_once` offered, a dropped ask and a refusal answer alike;
    /// `refusal_tests` pins each apart, and the dropped ask with a refusal
    /// offered.
    #[tokio::test]
    async fn an_unanswered_permission_reads_cancelled_fail_closed() {
        let (ours, theirs) = tokio::io::duplex(64 * 1024);
        let (client_read, client_write) = tokio::io::split(ours);
        let (agent_read_half, agent_write_half) = tokio::io::split(theirs);

        let agent = tokio::spawn(async move {
            let mut r = TestReader::new(agent_read_half);
            let mut w = agent_write_half;
            let prompt = script_handshake(&mut r, &mut w).await;
            agent_write(
                &mut w,
                &serde_json::json!({"jsonrpc":"2.0","id":"ask-2",
                    "method":"session/request_permission","params":{
                        "sessionId":"s-test",
                        "options":[{"optionId":"o","name":"Allow","kind":"allow_once"}]}}),
            )
            .await;
            let answer = agent_read(&mut r).await;
            assert_eq!(answer["id"], "ask-2");
            assert_eq!(answer["result"]["outcome"]["outcome"], "cancelled");
            agent_write(
                &mut w,
                &serde_json::json!({"jsonrpc":"2.0","id":prompt["id"],
                    "result":{"stopReason":"cancelled"}}),
            )
            .await;
        });

        let mut stream = drive(
            client_read,
            client_write,
            HarnessRequest::new("try things", "/tmp"),
        );
        loop {
            let next = std::future::poll_fn(|cx| Pin::new(&mut stream).poll_next(cx)).await;
            match next {
                Some(Ok(HarnessEvent::PermissionAsked { reply, .. })) => {
                    // The engine never answers — DROPPING the reply must
                    // surface `cancelled` to the agent (fail-closed).
                    drop(reply);
                }
                Some(Ok(_)) => {}
                Some(Err(e)) => panic!("stream error: {e}"),
                None => break,
            }
        }
        agent.await.expect("scripted agent observed the cancel");
    }

    #[tokio::test]
    async fn a_v2_agent_refuses_with_the_version_witness() {
        let (ours, theirs) = tokio::io::duplex(64 * 1024);
        let (client_read, client_write) = tokio::io::split(ours);
        let (agent_read_half, agent_write_half) = tokio::io::split(theirs);

        tokio::spawn(async move {
            let mut r = TestReader::new(agent_read_half);
            let mut w = agent_write_half;
            let init = agent_read(&mut r).await;
            agent_write(
                &mut w,
                &serde_json::json!({"jsonrpc":"2.0","id":init["id"],
                    "result":{"protocolVersion":2}}),
            )
            .await;
        });

        let mut stream = drive(client_read, client_write, HarnessRequest::new("hi", "/tmp"));
        let next = std::future::poll_fn(|cx| Pin::new(&mut stream).poll_next(cx)).await;
        let Some(Err(HarnessError::Refused { reason })) = next else {
            panic!("a v2 settlement must refuse, got {next:?}");
        };
        assert!(reason.contains("v2"), "{reason}");
        assert!(reason.contains("v1"), "{reason}");
    }

    #[tokio::test]
    async fn a_closed_pipe_is_a_session_death() {
        let (ours, theirs) = tokio::io::duplex(4096);
        let (client_read, client_write) = tokio::io::split(ours);
        drop(theirs);
        let mut stream = drive(client_read, client_write, HarnessRequest::new("hi", "/tmp"));
        let next = std::future::poll_fn(|cx| Pin::new(&mut stream).poll_next(cx)).await;
        assert!(
            matches!(next, Some(Err(HarnessError::Session { .. }))),
            "EOF mid-handshake is a session death, got {next:?}"
        );
    }

    /// The prompt's answer alone: the turn's text is exactly the chunks sent before it.
    async fn stop(writer: &mut tokio::io::WriteHalf<tokio::io::DuplexStream>, prompt: &Value) {
        agent_write(
            writer,
            &serde_json::json!({"jsonrpc":"2.0","id":prompt["id"],"result":{"stopReason":"end_turn"}}),
        )
        .await;
    }

    /// The next beat of `stream`.
    async fn next_beat(
        stream: &mut HarnessEventStream,
    ) -> Option<Result<HarnessEvent, HarnessError>> {
        std::future::poll_fn(|cx| Pin::new(&mut *stream).poll_next(cx)).await
    }

    /// NIK-402 · a request that keeps room for a follow-up ends its turn with the lane: the
    /// follow-up is the SAME session's next `session/prompt` (one session, no replay), and its
    /// outcome is the terminal one.
    #[tokio::test]
    async fn a_follow_up_is_the_same_sessions_next_turn() {
        let (ours, theirs) = tokio::io::duplex(64 * 1024);
        let (client_read, client_write) = tokio::io::split(ours);
        let (agent_read_half, mut w) = tokio::io::split(theirs);
        let agent = tokio::spawn(async move {
            let mut r = TestReader::new(agent_read_half);
            let prompt = script_handshake(&mut r, &mut w).await;
            agent_write(&mut w, &chunk(r#"{"a":1}"#)).await;
            stop(&mut w, &prompt).await;
            let again = agent_read(&mut r).await;
            assert_eq!(again["method"], "session/prompt");
            assert_eq!(again["params"]["sessionId"], "s-test", "the same session");
            assert_eq!(again["params"]["prompt"][0]["text"], "repair it");
            assert_ne!(again["id"], prompt["id"]);
            agent_write(&mut w, &chunk(r#"{"a":1,"b":2}"#)).await;
            stop(&mut w, &again).await;
        });
        let request = HarnessRequest::new("hi", "/tmp").with_follow_up();
        let mut stream = drive(client_read, client_write, request);
        let (ended, lane) = loop {
            match next_beat(&mut stream).await {
                Some(Ok(HarnessEvent::TurnEnded { outcome, follow_up })) => {
                    break (outcome, follow_up);
                }
                Some(Ok(HarnessEvent::Completed { .. })) => panic!("the lane comes first"),
                Some(Ok(_)) => {}
                other => panic!("the turn ends with its lane, got {other:?}"),
            }
        };
        assert_eq!(ended.output, r#"{"a":1}"#);
        lane.prompt("repair it".to_owned());
        let completed = loop {
            match next_beat(&mut stream).await {
                Some(Ok(HarnessEvent::Completed { outcome })) => break outcome,
                Some(Ok(HarnessEvent::TurnEnded { .. })) => panic!("one follow-up, never two"),
                Some(Ok(_)) => {}
                other => panic!("the follow-up completes, got {other:?}"),
            }
        };
        assert_eq!(
            completed.output, r#"{"a":1,"b":2}"#,
            "the follow-up's own text"
        );
        assert!(
            next_beat(&mut stream).await.is_none(),
            "nothing after the terminal beat"
        );
        agent.await.expect("scripted agent");
    }

    /// A dropped lane closes the session on the ended turn: the same outcome completes and no
    /// second prompt is written. A request without room for a follow-up never sees the lane.
    #[tokio::test]
    async fn a_dropped_lane_completes_the_ended_turn_and_prompts_nothing() {
        for keeps_room in [true, false] {
            let (ours, theirs) = tokio::io::duplex(64 * 1024);
            let (client_read, client_write) = tokio::io::split(ours);
            let (agent_read, mut w) = tokio::io::split(theirs);
            let agent = tokio::spawn(async move {
                let mut r = TestReader::new(agent_read);
                let prompt = script_handshake(&mut r, &mut w).await;
                agent_write(&mut w, &chunk("only")).await;
                stop(&mut w, &prompt).await;
                let mut rest = String::new();
                let read = r.read_line(&mut rest).await.expect("read");
                assert_eq!(
                    (read, rest.as_str()),
                    (0, ""),
                    "no second prompt is written"
                );
            });
            let mut request = HarnessRequest::new("hi", "/tmp");
            if keeps_room {
                request = request.with_follow_up();
            }
            let mut stream = drive(client_read, client_write, request);
            let mut lanes = 0;
            let completed = loop {
                match next_beat(&mut stream).await {
                    Some(Ok(HarnessEvent::TurnEnded { follow_up, .. })) => {
                        lanes += 1;
                        drop(follow_up);
                    }
                    Some(Ok(HarnessEvent::Completed { outcome })) => break outcome,
                    Some(Ok(_)) => {}
                    other => panic!("the turn completes, got {other:?}"),
                }
            };
            assert_eq!(completed.output, "only");
            assert_eq!(lanes, usize::from(keeps_room));
            drop(stream);
            agent.await.expect("scripted agent");
        }
    }
}

#[cfg(test)]
mod wedge_tests;

#[cfg(test)]
mod frame_tests;

#[cfg(test)]
mod media_bound_tests;

#[cfg(test)]
mod model_selection_tests;

#[cfg(test)]
mod session_tests;

#[cfg(test)]
pub(crate) mod refusal_tests;

/// #2375 · a refused account keeps our sentence and quotes the app's own refusal beside it.
#[cfg(test)]
mod sign_in_tests {
    use super::*;

    fn reason(error: &HarnessError) -> &str {
        match error {
            HarnessError::Unavailable { reason } => reason,
            other => panic!("a refused account is unavailable, got {other:?}"),
        }
    }

    /// A plan without the product and a missing provider key read apart, after the same words.
    #[test]
    fn the_apps_refusal_rides_after_our_sentence() {
        let plan = signed_out(
            "Your current subscription does not include this coding product (jsonrpc -32000)",
        );
        assert_eq!(
            reason(&plan),
            format!(
                "{SIGN_IN_EXPIRED}; the app said: \"Your current subscription does not include \
                 this coding product (jsonrpc -32000)\""
            )
        );
        let key = signed_out("provider authentication required (jsonrpc -32000)");
        assert_eq!(
            reason(&key),
            format!(
                "{SIGN_IN_EXPIRED}; the app said: \"provider authentication required (jsonrpc \
                 -32000)\""
            )
        );
        assert!(is_signed_out(&plan) && is_signed_out(&key));
        assert!(!plan.is_transient());
        assert_eq!(reason(&signed_out("  ")), SIGN_IN_EXPIRED);
    }

    /// No address, no token-shaped run, no control character and no more than the bound.
    #[test]
    fn the_quote_carries_no_secret_and_stays_bounded() {
        let said = signed_out(
            "account person@example.com refused\u{1b}[31m key sk-live-abcdefghijklmnopqrstuvwxyz0123",
        );
        let shown = reason(&said);
        assert!(!shown.contains("person@example.com"), "{shown}");
        assert!(!shown.contains("abcdefghijklmnopqrstuvwxyz"), "{shown}");
        assert!(!shown.contains('\u{1b}'), "{shown}");
        let long = signed_out(&"refused ".repeat(200));
        let quoted = reason(&long)
            .strip_prefix(&format!("{SIGN_IN_EXPIRED}; the app said: \""))
            .and_then(|rest| rest.strip_suffix('"'))
            .expect("the sentence opens the reason and the quote closes it");
        assert!(
            quoted.len() <= crate::offer::MAX_REASON_BYTES,
            "{} bytes: {quoted}",
            quoted.len()
        );
    }
}
