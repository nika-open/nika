// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The harness access class seam (D-2026-08-04-N1 · P3 B2) — `agent:`
//! tasks delegated to the user's OWN authenticated agent harness
//! (gemini-cli · qwen-code · codex-acp · claude-agent-acp).
//!
//! Sibling of [`crate::provider`]: [`AgentBackend`] is to an external
//! agentic loop what `ProviderStream` is to a raw model — ONE method,
//! a stream of typed events, the terminal event carrying the outcome.
//! Lane-agnostic on purpose: the trait never names a wire (the engine's
//! hand-rolled wire-v1 client implements it; a future SDK-backed impl
//! could too). The harness owns auth (A-3): nothing in this seam ever
//! carries the harness's credential. The one secret it carries is the
//! bearer of the engine's own tool server ([`HarnessToolMount`]), which
//! reaches only the session that mounts it and is never rendered.
//!
//! Authority stays the ENGINE's: a permission the harness requests
//! rides the event stream as [`HarnessEvent::PermissionAsked`] and is
//! answered through the [`PermissionReply`] channel the request
//! carries — the runtime's permits bridge (P3 B5) answers inside
//! grants and pauses outside them; `allow_always` is NEVER granted
//! (A-5 · the `GOOSE_MODE=auto` anti-pattern is the named counter-example).

use core::future::Future;
use std::pin::Pin;

use futures_core::Stream;

pub use nika_error::token_usage::TokenUsage;

mod turn;
pub use turn::{AdapterReport, HarnessContext, HarnessCostEstimate, HarnessStopReason};

mod notice;
pub use notice::{HarnessNotice, NoticeSeverity};

mod stop;
pub use stop::{HarnessServing, HarnessStop};

mod tool_call;
pub use tool_call::{HarnessToolCall, ToolCallKind, ToolCallStatus};

mod folder;
pub use folder::{
    FolderReadState, FolderSkip, FolderSkipReason, HarnessFolderImage, HarnessFolderRead,
};

mod image_request;
pub use image_request::{
    HarnessImageRequest, ImageReference, ImageReferences, ImageRequestRecognizer,
};
mod session;
pub use session::HarnessSession;

mod tool_mount;
pub use tool_mount::HarnessToolMount;

mod engine_tool;
pub use engine_tool::{
    DRAW_MAX_REFERENCES, DRAW_SERVER, DRAW_TOOL, DrawAnswer, DrawCall, DrawCallStream, DrawReply,
    DrawRequest, EngineToolServer, EngineToolSession,
};

/// One agentic run delegated to a harness — the narrow-waist request
/// (`#[non_exhaustive]` · P3/P4 dimensions join additively).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct HarnessRequest {
    /// The initial user message (required · spec §agent).
    pub prompt: String,
    /// Optional system prompt — WRAPPED by the harness's own frame
    /// (`prompt_fidelity` is `wrapped` on this class · never `exact`).
    pub system: Option<String>,
    /// The working directory the session is rooted at.
    pub cwd: std::path::PathBuf,
    /// The model the AUTHOR asked for, verbatim (`provider/name`) —
    /// the harness may report a different observed identity; recording
    /// both is the receipt's job, never a silent substitution (A-2).
    pub requested_model: Option<String>,
    /// The session mode the caller wants, in the caller's word (`read-only`): the client maps it
    /// to a mode the agent advertises (`plan` · `read-only` · …) when one exists, best effort.
    pub requested_mode: Option<String>,
    /// The reasoning effort the caller asks, as the route's NATIVE value, verbatim. The client
    /// applies it through the session's own reasoning option after the model is selected and
    /// reads it back before the prompt, or refuses; it is never dropped or translated.
    pub requested_effort: Option<String>,
    /// The service tier the caller asks, in the LANGUAGE's word (`standard` · `fast`). The
    /// client binds the word to the adapter's own measured speed option, applies it after the
    /// model and the effort and reads it back before the prompt, or refuses: an adapter with
    /// no measured binding, an option the session does not offer for the selected model, or a
    /// read-back that does not hold the value. `None` sends nothing and keeps the session's
    /// own tier, which is not `standard`.
    pub requested_service_tier: Option<String>,
    /// The named profile the caller asks the application to run (`run.access.profile`), a
    /// kebab-case name verbatim. The spawner applies it the way the seat's measured binding
    /// offers it (`nika_types::access::ProfileBinding`: Antigravity's `agy acp --agent <name>`)
    /// before the session opens, or refuses before any process starts: a seat with no binding,
    /// a one-shot completion profile, or a name that is not kebab-case. It is never dropped by
    /// Nika. Whether the application runs it is the application's own: Antigravity 1.5.23 runs
    /// its default agent for a name no definition carries, without an error. `None` launches
    /// the application's default.
    pub requested_profile: Option<String>,
    /// The confinement the session must hold (NIK-266): the workflow's `permits:` projected
    /// onto the harness's own approval mode. Unlike [`Self::requested_mode`] this is never best
    /// effort — the client applies the measured mode and reads it back before the prompt, or
    /// refuses. `None` keeps the harness's own mode (the one-shot and conversation profiles,
    /// which close their surfaces their own way).
    pub confinement: Option<HarnessConfinement>,
    /// Images sent with the prompt as ACP image content blocks (an `infer:` task's `vision:`
    /// files). The client sends them only to an agent whose `initialize` advertises image
    /// prompts (`promptCapabilities.image`), and refuses before the session otherwise.
    pub images: Vec<HarnessPromptImage>,
    /// What the task does with the images its session delivers, when it declares `images:`
    /// (spec 02 §Harness images): a route whose application writes a session's images in a
    /// folder of its own reads that folder for such a task only, and under
    /// [`DeclaredImages::Save`] refuses a session id that is not one plain path component before
    /// any prompt. `None` reads no folder.
    pub declared_images: Option<DeclaredImages>,
    /// Whether the caller records the session its attempt opens (spec 17 §Harness sessions:
    /// an `agent:` task's attempt): an agent session then sends
    /// [`HarnessEvent::SessionOpened`] once the application answers its opening with the
    /// session's id, before anything else of the session. A one-shot completion profile never
    /// sends it.
    pub announce_session: bool,
    /// Room for ONE follow-up prompt on the same session once the turn ends (an `agent:`
    /// task's schema repair, spec 02 §agent). A backend that can keep its session open then
    /// ends the turn with [`HarnessEvent::TurnEnded`] before [`HarnessEvent::Completed`]; one
    /// that cannot ignores it and completes as before, which the caller reads as a closed
    /// session.
    pub follow_up: bool,
    /// The turn limit an `agent:` task declared (`max_turns:`), sent with the session's own
    /// options. The client sends it only where the session's options carry a turn limit (a
    /// Claude Code agent session's `maxTurns`) and refuses before `session/new` otherwise; it
    /// is never dropped, and the session counts the turns, not Nika. `None` sends no limit: the
    /// session keeps its own loop.
    pub max_turns: Option<u32>,
    /// The stop the caller may ask of this run instead of dropping its stream: the turn is
    /// called off and handed back with what it received (see [`HarnessStop`]). A backend that
    /// does not honour it serves nothing, and the caller's request then says so. `None` asks
    /// for no stop: the run ends only when it ends or its stream is dropped.
    pub stop: Option<HarnessStop>,
    /// The engine's own tool server the session mounts (an `agent:` task's `images.draw:`,
    /// spec 02 §Harness images). Only an agent session on the `claude-code` seat whose
    /// `initialize` advertises HTTP MCP servers (`agentCapabilities.mcpCapabilities.http`)
    /// mounts it: `session/new` then names exactly this server, and the client answers a
    /// permission ask of the session about one of its tools `allow_once` itself, never handing
    /// it to the caller. Any other session, a one-shot completion profile included, refuses
    /// before `session/new`: it is never dropped. `None` mounts nothing.
    pub tool_mount: Option<HarnessToolMount>,
}

impl HarnessRequest {
    /// Construct (INV-019).
    #[must_use]
    pub fn new(prompt: impl Into<String>, cwd: impl Into<std::path::PathBuf>) -> Self {
        Self {
            prompt: prompt.into(),
            system: None,
            cwd: cwd.into(),
            requested_model: None,
            requested_mode: None,
            requested_effort: None,
            requested_service_tier: None,
            requested_profile: None,
            confinement: None,
            images: Vec::new(),
            declared_images: None,
            announce_session: false,
            follow_up: false,
            max_turns: None,
            stop: None,
            tool_mount: None,
        }
    }

    /// Mount the engine's own tool server on the session (see [`Self::tool_mount`]).
    #[must_use]
    pub fn with_tool_mount(mut self, mount: HarnessToolMount) -> Self {
        self.tool_mount = Some(mount);
        self
    }

    /// Let the caller ask `stop` of this run (see [`Self::stop`]).
    #[must_use]
    pub fn with_stop(mut self, stop: HarnessStop) -> Self {
        self.stop = Some(stop);
        self
    }

    /// Carry a declared turn limit to the session (see [`Self::max_turns`]).
    #[must_use]
    pub fn with_max_turns(mut self, max_turns: Option<u32>) -> Self {
        self.max_turns = max_turns;
        self
    }

    /// Keep room for one follow-up prompt on the same session (see [`Self::follow_up`]).
    #[must_use]
    pub fn with_follow_up(mut self) -> Self {
        self.follow_up = true;
        self
    }

    /// Ask for a service tier by the language's word (`None` keeps the session's own).
    #[must_use]
    pub fn with_requested_service_tier(mut self, service_tier: Option<String>) -> Self {
        self.requested_service_tier = service_tier;
        self
    }

    /// Ask the application to run its named profile `profile` (`None` keeps its default; see
    /// [`Self::requested_profile`]).
    #[must_use]
    pub fn with_requested_profile(mut self, profile: Option<String>) -> Self {
        self.requested_profile = profile;
        self
    }

    /// Send `images` with the prompt (see [`Self::images`]).
    #[must_use]
    pub fn with_images(mut self, images: Vec<HarnessPromptImage>) -> Self {
        self.images = images;
        self
    }

    /// Ask for the session the attempt opens to be announced (see [`Self::announce_session`]).
    #[must_use]
    pub fn with_announced_session(mut self) -> Self {
        self.announce_session = true;
        self
    }

    /// Say what the task does with the images its session delivers (see
    /// [`Self::declared_images`]).
    #[must_use]
    pub fn with_declared_images(mut self, declared: DeclaredImages) -> Self {
        self.declared_images = Some(declared);
        self
    }

    /// Require the session to hold `confinement` (NIK-266).
    #[must_use]
    pub fn with_confinement(mut self, confinement: HarnessConfinement) -> Self {
        self.confinement = Some(confinement);
        self
    }

    /// Ask for an exact native reasoning effort (`None` keeps the session's own).
    #[must_use]
    pub fn with_requested_effort(mut self, effort: Option<String>) -> Self {
        self.requested_effort = effort;
        self
    }

    /// Attach a system prompt.
    #[must_use]
    pub fn with_system(mut self, system: impl Into<String>) -> Self {
        self.system = Some(system.into());
        self
    }

    /// Record the author's requested model id.
    #[must_use]
    pub fn with_requested_model(mut self, model: impl Into<String>) -> Self {
        self.requested_model = Some(model.into());
        self
    }
    /// Ask for a session mode by intent (`read-only`).
    #[must_use]
    pub fn with_requested_mode(mut self, mode: impl Into<String>) -> Self {
        self.requested_mode = Some(mode.into());
        self
    }
}

/// What an `agent:` task that declares `images:` does with the images its session delivers
/// (spec 02 §Harness images).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum DeclaredImages {
    /// `images:` without `save:`: the images are a value only. A session folder's read stops
    /// once it kept four images.
    Value,
    /// `images: { save: }`: the engine writes them. A session folder's read stops at the image
    /// that makes the delivery hold five, which the save then refuses.
    Save,
}

/// One image sent with a prompt: its media type and its bytes, base64-encoded as the ACP
/// image content block carries them. Read by the caller from a declared file; never fetched.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct HarnessPromptImage {
    /// The media type (`image/png` · `image/jpeg` …), from the bytes' own signature.
    pub mime_type: String,
    /// The image bytes, standard base64.
    pub data: String,
}

impl HarnessPromptImage {
    /// Construct (INV-019).
    #[must_use]
    pub fn new(mime_type: impl Into<String>, data: impl Into<String>) -> Self {
        Self {
            mime_type: mime_type.into(),
            data: data.into(),
        }
    }
}

/// What an `agent:` session must hold to (NIK-266) — the workflow's declared `permits:`
/// projected onto the harness's own approval mode. Either way the client selects only a
/// mode MEASURED to send every approval to the engine (never one that approves on its own:
/// an auto-reviewer, accept-edits, full access, bypass) and reads it back before the prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum HarnessConfinement {
    /// The workflow grants no `fs.write`: the most restrictive mode the harness offers.
    ReadOnly,
    /// The workflow grants `fs.write`: a mode that may write inside the session root, every
    /// approval it asks still reaching the engine.
    WorkspaceWrite,
}

impl HarnessConfinement {
    /// The stable word (journal · refusal lines).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::WorkspaceWrite => "workspace-write",
        }
    }
}

/// The reply lane for ONE permission request — carried BY the event so
/// the authority decision rides beside the question it answers (a
/// confused deputy cannot arise from correlating ids across streams).
/// A boxed once-callback, NOT a channel type: the kernel trait layer
/// is executor-free (L0.5 bans tokio in prod deps) — the adapter impl
/// backs it with whatever channel its runtime uses, under the contract
/// that a responder DROPPED unanswered reads as
/// [`PermissionDecision::Deny`] (fail-closed · pinned by the adapter's
/// own tests, the only place a drop can be observed).
pub struct PermissionReply {
    respond: Box<dyn FnOnce(PermissionDecision) + Send>,
    tool_call_id: Option<String>,
}

impl PermissionReply {
    /// Wrap the adapter's answer lane (INV-019).
    #[must_use]
    pub fn new(respond: Box<dyn FnOnce(PermissionDecision) + Send>) -> Self {
        Self {
            respond,
            tool_call_id: None,
        }
    }

    /// The lane answers the ask about the tool call the harness named `tool_call_id`
    /// (`toolCall.toolCallId`), bounded like [`HarnessToolCall::tool_call_id`]: the key that
    /// joins the ask's record to the call's ([`HarnessEvent::ToolCallObserved`]).
    #[must_use]
    pub fn about(mut self, tool_call_id: &str) -> Self {
        self.tool_call_id = Some(HarnessToolCall::new(tool_call_id).tool_call_id().to_owned());
        self
    }

    /// The id of the tool call the ask is about, when the harness named one.
    #[must_use]
    pub fn tool_call_id(&self) -> Option<&str> {
        self.tool_call_id.as_deref()
    }

    /// Deliver the engine's verdict — consumes the lane (one question,
    /// one answer, never two).
    pub fn respond(self, decision: PermissionDecision) {
        (self.respond)(decision);
    }
}

impl core::fmt::Debug for PermissionReply {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("PermissionReply(..)")
    }
}

/// The lane of [`HarnessEvent::TurnEnded`]: ONE follow-up prompt sent on the session whose
/// turn just ended. Dropping the lane unused closes the session.
pub struct FollowUpReply {
    send: Box<dyn FnOnce(String) + Send>,
}

impl FollowUpReply {
    /// Wrap the backend's follow-up lane (INV-019).
    #[must_use]
    pub fn new(send: Box<dyn FnOnce(String) + Send>) -> Self {
        Self { send }
    }

    /// Send `prompt` as the session's next turn — consumes the lane (one follow-up, never
    /// two).
    pub fn prompt(self, prompt: String) {
        (self.send)(prompt);
    }
}

impl core::fmt::Debug for FollowUpReply {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("FollowUpReply(..)")
    }
}

/// The engine's verdict on a harness permission request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PermissionDecision {
    /// Inside a `permits:` grant — allowed ONCE (never `allow_always`).
    AllowOnce,
    /// Outside every grant and the human said no (or the run is
    /// non-interactive) — the harness must stop the action.
    Deny,
}

/// One observed beat of a delegated run.
#[derive(Debug)]
#[non_exhaustive]
pub enum HarnessEvent {
    /// A chunk of the agent's message text.
    MessageChunk {
        /// The text delta. In an agent turn the chunk that starts a later message begins with
        /// the line break that sets it apart, when the turn places one, so the chunks joined are
        /// the turn's text ([`HarnessOutcome::output`]); a one-shot answer's chunks are its text
        /// as received.
        text: String,
    },
    /// The peer reported image-generation activity; this does not grant permission.
    ImageActivityObserved {
        /// The peer-local operation id.
        tool_call_id: String,
    },
    /// Image evidence received from a harness; never permission or a verified file.
    ImageObserved {
        /// The peer-reported payload and path.
        image: Box<HarnessImage>,
    },
    /// What the read of the seat's session folder found (spec 17 §Harness image folder
    /// reads): sent once per session of a task that declares `images:` on a route with a
    /// session folder, before any image of the folder, or, for a session id refused, when the
    /// session opens. Never a permission decision.
    ImageFolderRead {
        /// The read's counts and state.
        read: Box<HarnessFolderRead>,
    },
    /// The harness asked to do something — the QUESTION verbatim plus
    /// the reply lane. The engine answers (permits bridge · B5); an
    /// unanswered drop reads as [`PermissionDecision::Deny`] fail-closed.
    PermissionAsked {
        /// The harness's own description of the action.
        question: String,
        /// The one-shot reply lane.
        reply: PermissionReply,
        /// The wire's toolCall `kind` (`execute` · `edit` · `fetch` …)
        /// when the agent declared one — the bridge's judge reads this
        /// (B5); absent means unverifiable, which pauses (fail-closed).
        kind: Option<String>,
        /// The paths the action touches (`toolCall.locations[].path`), as the client
        /// anchored them on the session root (NIK-266): root-relative inside it — the
        /// vocabulary `permits.fs` globs are authored in — absolute outside it, each followed
        /// by its effective identity when a symlink moves it, so every one must fit.
        locations: Vec<String>,
        /// The argv of an `execute` ask (`rawInput.command`, array
        /// form) — empty for a prose-only ask.
        command: Vec<String>,
        /// The URL of a `fetch` ask (`rawInput.url`).
        url: Option<String>,
    },
    /// An ask that reaches beyond its own kind (NIK-266): it opens network access (a fetch, or
    /// a command the harness says needs the network), asks the harness to widen its own
    /// sandbox or to run a command outside it, or approves one of the harness's own MCP tool
    /// calls. The same reply lane as [`Self::PermissionAsked`], but no grant answers it: only
    /// the operator does. A consumer that does not know this variant drops the reply, which
    /// the harness hears as `cancelled` (fail-closed).
    EscalationAsked {
        /// The harness's own description of the action.
        question: String,
        /// The one-shot reply lane.
        reply: PermissionReply,
        /// The wire's toolCall `kind` (`execute` for a command), as in
        /// [`Self::PermissionAsked`].
        kind: Option<String>,
        /// The argv of the command (`rawInput.command`, array form), empty for a shell string.
        command: Vec<String>,
        /// The paths the ask names, anchored like [`Self::PermissionAsked`]'s `locations`.
        locations: Vec<String>,
        /// What the ask reaches beyond its kind.
        escalation: HarnessEscalation,
    },
    /// The application answered the opening of the session with its id (spec 17 §Harness
    /// sessions): sent once, right then and before anything else of the session, for a request
    /// that asked it ([`HarnessRequest::announce_session`]) on an agent session; a one-shot
    /// completion profile never sends it. Neither a permission decision nor proof of what the
    /// session did.
    SessionOpened {
        /// The session, its id under the receive bound.
        session: HarnessSession,
    },
    /// The confinement the session settled before its prompt (NIK-266): the mode it runs
    /// under and what the harness still does without asking. An auditor reads WHICH authority
    /// the harness kept for itself before any permission ask.
    SessionConfined {
        /// The approval mode the session runs under, as the harness names it (`None`: it
        /// advertises no mode at all).
        mode: Option<String>,
        /// `true` when the client selected the measured mode and read it back; `false` when
        /// no measured mode exists for this harness and its own was only observed.
        selected: bool,
        /// What the harness still decides itself, without asking, in the engine's words.
        unasked: String,
    },
    /// The harness called a client method this client does not offer (`fs/*` ·
    /// `terminal/*` · any other): answered with a JSON-RPC error, never served (NIK-266).
    ClientCallRefused {
        /// The method the agent called, verbatim.
        method: String,
    },
    /// The session's last turn ended and the client now closes the session
    /// (`session/close`): whatever the harness asks from here comes after the turn, and is
    /// answered `cancelled` or refused, never granted. Sent only when the client closes the
    /// session, before the terminal beat.
    SessionClosing,
    /// The harness told the person something apart from its answer: never message text and
    /// never a verdict, whatever its severity. At most
    /// [`HarnessNotice::MAX_SURFACED_PER_TURN`] arrive in one turn; the outcome counts every
    /// one ([`HarnessOutcome::notices`]). Its texts are received text, unmasked: a consumer
    /// folds each onto one line, masks the run's secrets in it, then cuts it with
    /// [`HarnessNotice::shown`], before it shows or records them.
    Notice {
        /// The notice, its texts bounded in bytes.
        notice: HarnessNotice,
    },
    /// The turn ended and the session stays open for the ONE follow-up the request kept room
    /// for ([`HarnessRequest::follow_up`]): the turn's outcome, and the lane that sends the
    /// follow-up on the same session. Dropping the lane closes the session, and the same
    /// outcome then arrives as [`Self::Completed`]: a consumer that does not know this variant
    /// still receives its terminal beat. After a follow-up the session ends with
    /// [`Self::Completed`]. A follow-up sent once the request's stop was asked
    /// ([`HarnessRequest::stop`]) may never go out: the same outcome then arrives as
    /// [`Self::Completed`] too, and is that one turn, not a second. Once the lane is dropped,
    /// or a follow-up is not sent because of the stop, the backend ends the stream within
    /// [`HarnessStop::CLOSE_BOUND`]: the session's close is all it waits for, so a consumer
    /// that reads on to the terminal beat waits no longer than that.
    TurnEnded {
        /// The outcome of the turn that ended.
        outcome: Box<HarnessOutcome>,
        /// The one-shot follow-up lane.
        follow_up: FollowUpReply,
    },
    /// A turn whose prompt went out failed: what the turn left, sent once just before the
    /// error the stream ends with. The seat was asked and its cost is unknown (its adapter may
    /// have failed before its model answered), so this is the asked turn's record: the text
    /// received so far, the counts the prompt result carried ([`HarnessOutcome::usage`],
    /// `None` when it carried none or the turn failed without one), the session's latest
    /// context and cost estimate, the model the adapter reported, and the turn's notices. Its
    /// stop reason is `None`: the error says how the turn ended. A session that fails before
    /// its prompt goes out sends none. For a lost sign-in the rule is: a lost sign-in counts no
    /// call unless the seat reported output with it; then it keeps its counts and counts one
    /// call, so it sends this beat, and otherwise none. Only the turn path of an agent session
    /// sends it; a one-shot completion profile never does, and the one-shot readers refuse a
    /// beat they do not know.
    TurnFailed {
        /// What the failed turn left.
        outcome: Box<HarnessOutcome>,
    },
    /// A tool call the harness reported (ACP `tool_call`, then its `tool_call_update`s), sent
    /// once per call: when it reaches a final status, or when the turn ends with it still open,
    /// at the last status it reported. A report, never a permission nor a judgment; a harness
    /// may run what it never reports. Its texts are received text, unmasked: a consumer folds
    /// each, masks the run's secrets in it, and cuts the title with
    /// [`HarnessToolCall::shown_title`], before it shows or records them. Only the turn path of
    /// an agent session sends it.
    ToolCallObserved {
        /// The call, folded from its creation and its updates.
        call: Box<HarnessToolCall>,
    },
    /// A reported call that made an image, as the recognizer of the session's route reads it
    /// (spec 17 §Harness image requests), sent right after that call's
    /// [`Self::ToolCallObserved`]: the text the seat reported for it, and whether it appears as
    /// is in a prompt the client sent on the session. The seat's own report, never the prompt
    /// its image model received. Its texts are received text, unmasked: a consumer masks the
    /// run's secrets in them before it records them, and never puts the text in a task's value.
    /// Only the turn path of an agent session on a route with a recognizer sends it.
    ImageRequestObserved {
        /// The request, its text bounded by the kernel.
        request: Box<HarnessImageRequest>,
    },
    /// The client answered `allow_once`, itself, an ask about a tool of the engine's own server
    /// the session mounts ([`HarnessRequest::tool_mount`]). That ask is never handed over as
    /// [`Self::PermissionAsked`] or [`Self::EscalationAsked`]: this beat is its decision, which
    /// the consumer records like any decision of the session (spec 02 §Harness images, *The
    /// permission*). Sent when the ask is answered, so before the call's row. It names no path,
    /// no argument and no bearer. Only the turn path of an agent session sends it.
    EngineToolAllowed {
        /// The id of the call the ask named, bounded like a row's
        /// ([`HarnessToolCall::tool_call_id`]); `None` when the ask named none.
        tool_call_id: Option<String>,
        /// The served tool the ask is about, as its server names it (`draw_image`).
        tool: String,
    },
    /// The client answered `cancelled`, itself, an ask about a tool of the engine's own server
    /// that came after the run's stop was asked ([`HarnessRequest::stop`]): once the stop is
    /// asked nothing is granted, and this beat is that ask's refusal, which the consumer records
    /// as it records every ask refused after the stop. Like [`Self::EngineToolAllowed`] the ask
    /// is never handed over, the beat comes before the call's row, and it names no path, no
    /// argument and no bearer.
    EngineToolRefused {
        /// The id of the call the ask named, bounded like a row's
        /// ([`HarnessToolCall::tool_call_id`]); `None` when the ask named none.
        tool_call_id: Option<String>,
        /// The served tool the ask is about, as its server names it (`draw_image`).
        tool: String,
    },
    /// The run completed — the terminal beat. Boxed: the outcome is
    /// the fat variant and every OTHER beat is hot-path (the clippy
    /// large-variant law · one allocation at the single terminal beat).
    Completed {
        /// The final outcome.
        outcome: Box<HarnessOutcome>,
    },
}

/// What an ask reaches beyond its own kind (NIK-266), read by the wire client from every
/// structured signal the ask carries. Never covered by a grant: the bridge pauses it for the
/// operator, the target in view.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct HarnessEscalation {
    /// The network target the ask opens: a URL (`https://host`), the `<protocol>://<host>`
    /// of a Codex network approval (`socks5Tcp://host`), or how the harness named the access
    /// when it named no target.
    pub network: Option<String>,
    /// The widening of the harness's own sandbox the ask asks, summarized (Codex
    /// `additionalPermissions`: `network`, `write /`; Claude Code `dangerouslyDisableSandbox`).
    pub widens: Option<String>,
    /// The harness's own MCP tool call the ask approves (codex-acp's
    /// `_meta.is_mcp_tool_approval`): the server it names (`rawInput.serverName`), else the
    /// tool call it refers to. `permits.tools` names the workflow's MCP tools, not the
    /// harness's, so no grant covers it.
    pub mcp: Option<String>,
    /// The command an escalating ask runs, as the harness spelled it, with the reason it gave
    /// (NIK-274). Alone, the command IS the escalation: a seat whose held mode runs ordinary
    /// commands sandboxed without asking (codex-acp `read-only`) asks only to run one outside
    /// that sandbox, and an approved one runs with none. Beside [`Self::widens`], it is the
    /// command the widened or disabled sandbox is asked for. No grant covers either, `exec:
    /// true` included.
    pub escalated_command: Option<String>,
}

impl HarnessEscalation {
    /// Construct (INV-019): nothing asked beyond the command.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The network target the ask opens.
    #[must_use]
    pub fn with_network(mut self, target: impl Into<String>) -> Self {
        self.network = Some(target.into());
        self
    }

    /// The sandbox widening the ask asks.
    #[must_use]
    pub fn with_widens(mut self, widens: impl Into<String>) -> Self {
        self.widens = Some(widens.into());
        self
    }

    /// The harness's own MCP tool call the ask approves.
    #[must_use]
    pub fn with_mcp(mut self, call: impl Into<String>) -> Self {
        self.mcp = Some(call.into());
        self
    }

    /// The command an escalating ask runs, with its reason.
    #[must_use]
    pub fn with_escalated_command(mut self, command: impl Into<String>) -> Self {
        self.escalated_command = Some(command.into());
        self
    }

    /// Whether the ask reaches nothing beyond its kind.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.network.is_none()
            && self.widens.is_none()
            && self.mcp.is_none()
            && self.escalated_command.is_none()
    }
}

/// The terminal facts of a delegated run — what the receipt records.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct HarnessOutcome {
    /// Every message of the turn, in arrival order: its whole text, for the record. In an agent
    /// turn each message stands on a line of its own (a line break placed before a message that
    /// follows text not ending with one, unless the message starts with one).
    pub output: String,
    /// The turn's last message when it held more than one (narration, a tool call, then the
    /// answer); `None` when the whole text is one message. Read it through
    /// [`Self::last_message`].
    pub last_message: Option<String>,
    /// How the turn ended, as the agent said it. `None`: the backend reports no stop reason,
    /// which its caller reads as a completed turn.
    pub stop_reason: Option<HarnessStopReason>,
    /// Token usage WHEN the harness reports it — `None` stays none
    /// (`usage_evidence` `harness-reported` or absent · never estimated
    /// here · A-7).
    pub usage: Option<TokenUsage>,
    /// Which adapter report `usage` came from; `None` with `usage`.
    pub usage_source: Option<AdapterReport>,
    /// The session's context occupancy as the adapter last reported it, when it did.
    pub context: Option<HarnessContext>,
    /// The adapter's own estimate of the session's cumulative cost, when its last report
    /// carried one: never billed spend.
    pub cost_estimate: Option<HarnessCostEstimate>,
    /// The model identity the harness REPORTED, when observable —
    /// recorded beside `requested_model`, never reconciled silently.
    pub observed_model: Option<String>,
    /// How `observed_model` was learned. `None` = unspecified. Only
    /// [`ModelProvenance::AdapterUsageUpdate`] is the adapter's report of the model that
    /// answered; the others name the session's configured model.
    pub observed_model_source: Option<ModelProvenance>,
    /// Images received during this turn; paths are peer claims, never opened here.
    pub images: Vec<HarnessImage>,
    /// What the client SENT to configure the session and what the session read back for the
    /// effort — kept apart from the request (what was asked) and from `observed_model`.
    pub selection: HarnessSelection,
    /// How many notices the harness sent during this turn, those past the surfaced bound
    /// included ([`HarnessEvent::Notice`]): none of them is part of `output`.
    pub notices: u32,
}

impl HarnessOutcome {
    /// Construct (INV-019).
    #[must_use]
    pub fn new(output: impl Into<String>) -> Self {
        Self {
            output: output.into(),
            last_message: None,
            stop_reason: None,
            usage: None,
            usage_source: None,
            context: None,
            cost_estimate: None,
            observed_model: None,
            observed_model_source: None,
            images: Vec::new(),
            selection: HarnessSelection::default(),
            notices: 0,
        }
    }

    /// The turn's last message: the one a final answer is judged on.
    #[must_use]
    pub fn last_message(&self) -> &str {
        self.last_message.as_deref().unwrap_or(&self.output)
    }

    /// Attach harness-reported usage.
    #[must_use]
    pub fn with_usage(mut self, usage: TokenUsage) -> Self {
        self.usage = Some(usage);
        self
    }

    /// Attach the stop reason the agent gave.
    #[must_use]
    pub fn with_stop_reason(mut self, stop_reason: HarnessStopReason) -> Self {
        self.stop_reason = Some(stop_reason);
        self
    }

    /// Attach the harness-reported model identity.
    #[must_use]
    pub fn with_observed_model(mut self, model: impl Into<String>) -> Self {
        self.observed_model = Some(model.into());
        self
    }
}

/// How one session was configured: the exact values the client sent and what the session
/// reported back for the reasoning effort. `None` everywhere means nothing was set (the
/// session kept its own defaults) — never « the requested value applied ».
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct HarnessSelection {
    /// The session's own model option id the model was sent through, or the legacy method
    /// name (`session/set_model`) when the agent offers only its model list.
    pub model_option: Option<String>,
    /// The model value sent (`session/set_config_option` value · legacy `modelId`).
    pub transmitted_model: Option<String>,
    /// The session's model as it reported it before the prompt: the read-back of a selection,
    /// the accepted request, or the session's own configuration when nothing was sent. Kept
    /// apart from a model the adapter later reports having answered with
    /// (`HarnessOutcome::observed_model`).
    pub configured_model: Option<String>,
    /// How `configured_model` was learned.
    pub configured_model_source: Option<ModelProvenance>,
    /// The client selected the model the session itself reported, because the task named
    /// none (a hold, not a pin): `transmitted_model` is that value, and a move of the model
    /// during the turn stays a fact of the receipt, never a refusal.
    pub held_model: bool,
    /// The session's own reasoning option id the effort was sent through (`reasoning_effort` ·
    /// `effort` …), as advertised for the selected model.
    pub effort_option: Option<String>,
    /// The native effort value sent, verbatim.
    pub transmitted_effort: Option<String>,
    /// The effort the session reported current after the last selection: `confirmed_selection`
    /// when read back from the answer to the selection, `session_config` when nothing was sent.
    pub configured_effort: Option<String>,
    /// How `configured_effort` was learned.
    pub configured_effort_source: Option<ModelProvenance>,
    /// The session's own option id the service tier was sent through (codex-acp: `fast-mode`).
    /// `None` with every other tier fact when no tier was asked: nothing is sent or recorded.
    pub service_tier_option: Option<String>,
    /// The native values the session listed for that option when the tier was judged, after
    /// the model and the effort were selected, in the session's own order.
    pub offered_service_tier: Option<Vec<String>>,
    /// The native tier value sent, verbatim (codex-acp: `on` for `fast`, `off` for `standard`).
    pub transmitted_service_tier: Option<String>,
    /// The tier value the session reported current after the last selection.
    pub configured_service_tier: Option<String>,
    /// How `configured_service_tier` was learned.
    pub configured_service_tier_source: Option<ModelProvenance>,
    /// The route's own control a named profile travelled through (Antigravity: its launch
    /// option `--agent`). `None` with every other profile fact when no profile was asked:
    /// nothing is sent or recorded.
    pub profile_option: Option<String>,
    /// The profile name sent, verbatim.
    pub transmitted_profile: Option<String>,
    /// The profile the session reported it runs, where it reports one. Antigravity 1.5.23
    /// reports none, so a launched profile stays requested and sent, never confirmed.
    pub configured_profile: Option<String>,
    /// How `configured_profile` was learned.
    pub configured_profile_source: Option<ModelProvenance>,
    /// The agent itself moved the model, the effort or the service tier away from what was
    /// configured during the turn (a `config_option_update` · e.g. a rate-limit fallback): the
    /// values it announced, `dimension=value`, in arrival order. Recorded, never hidden.
    pub changed_mid_turn: Vec<String>,
}

impl HarnessSelection {
    /// The refusal an EXACT selection owes an answer during which the agent moved a model, an
    /// effort or a service tier the client had applied (`fallback: none` — the answer was not
    /// produced under it). `None` when nothing applied moved: a move of a dimension nobody
    /// set, or of a model the client only held, stays a fact of the receipt, never a refusal.
    #[must_use]
    pub fn moved_refusal(&self) -> Option<HarnessError> {
        let moved: Vec<&str> = self
            .changed_mid_turn
            .iter()
            .filter(|change| {
                (change.starts_with("model=")
                    && self.transmitted_model.is_some()
                    && !self.held_model)
                    || (change.starts_with("effort=") && self.transmitted_effort.is_some())
                    || (change.starts_with("service_tier=")
                        && self.transmitted_service_tier.is_some())
            })
            .map(String::as_str)
            .collect();
        (!moved.is_empty()).then(|| HarnessError::Selection {
            reason: format!(
                "the route moved {} during the turn; an explicit selection is exact, so no \
                 answer is accepted",
                moved.join(" · ")
            ),
        })
    }
}

/// Where a harness-reported model identity comes from. The first three name the session's
/// configured model, never the model that answered; only [`Self::AdapterUsageUpdate`] is the
/// adapter's report of that model, still its word and not the provider's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ModelProvenance {
    /// The session's current model option, as the harness stated it at creation.
    SessionConfig,
    /// The current value the harness returned after the client selected a model.
    ConfirmedSelection,
    /// A model id the harness accepted without echoing a current value.
    AcceptedRequest,
    /// The model the adapter reported for its last answer in a `usage_update`
    /// (claude-agent-acp: `_meta["_claude/model"]`, the model its provider named).
    AdapterUsageUpdate,
}

impl ModelProvenance {
    /// The stable wire spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SessionConfig => "session_config",
            Self::ConfirmedSelection => "confirmed_selection",
            Self::AcceptedRequest => "accepted_request",
            Self::AdapterUsageUpdate => "adapter_usage_update",
        }
    }
}

/// One terminal image result reported by an external harness. No file authority is implied.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct HarnessImage {
    /// Correlates only within this delegated session, never across runs.
    pub tool_call_id: String,
    /// MIME declared with received bytes; absent for a path-only observation.
    pub mime_type: Option<String>,
    /// Received decoded bytes, transient until the verb persists them to its injected store.
    pub data: Option<bytes::Bytes>,
    /// Size of the bytes actually received; absent for a path-only report.
    pub received_bytes: Option<u64>,
    /// Local CAS metadata, only after the received bytes were successfully stored.
    pub stored_blob: Option<nika_kernel_core::io::blob::BlobMetadata>,
    /// Why storing the received bytes failed, when the store answered with a refusal.
    /// With bytes, no blob and no failure, the storage outcome is unconfirmed.
    pub storage_failure: Option<String>,
    /// SHA-256 of received decoded bytes; not a digest of the reported file.
    pub sha256: Option<String>,
    /// The peer's savedPath claim. No file was opened or verified by the client.
    pub reported_saved_path: Option<String>,
    /// The path where the ENGINE wrote the received bytes, for a task that declares
    /// `images: { save: }`: the `save:` path as declared after rendering, with its `-n`. Its
    /// digest is [`Self::sha256`]: the bytes are the received ones. Never the peer's claim.
    pub saved_path: Option<String>,
    /// Where an image the client read from the seat's session folder came from; `None` for an
    /// image a call carried on the session. Its observation then names the folder as its
    /// source, no call id, no reported path, and a file the client read.
    pub folder: Option<HarnessFolderImage>,
    /// The declared `<provider>/<model>` that drew an image the engine drew for the session
    /// through its own tool (`images.draw:`); `None` for an image the seat gave. Its observation
    /// then names `engine_draw` as its source and this model, no reported path and no file read;
    /// its [`Self::tool_call_id`] is the id of the call's request record (`nika-draw-<n>`).
    pub drawn_by: Option<String>,
}
impl HarnessImage {
    /// Start an observation with no bytes, MIME or file claim.
    #[must_use]
    pub fn new(tool_call_id: impl Into<String>) -> Self {
        Self {
            tool_call_id: tool_call_id.into(),
            mime_type: None,
            data: None,
            received_bytes: None,
            stored_blob: None,
            storage_failure: None,
            sha256: None,
            reported_saved_path: None,
            saved_path: None,
            folder: None,
            drawn_by: None,
        }
    }

    /// What happened to the received bytes: `none` (path-only report), `stored`,
    /// `failed`, or `unconfirmed` (received, but no store answer was observed —
    /// pending, or the operation was cancelled; a blob may or may not exist).
    #[must_use]
    pub fn storage(&self) -> &'static str {
        match (
            self.received_bytes,
            &self.stored_blob,
            &self.storage_failure,
        ) {
            (None, _, _) => "none",
            (Some(_), Some(_), _) => "stored",
            (Some(_), None, Some(_)) => "failed",
            (Some(_), None, None) => "unconfirmed",
        }
    }
    /// Additive receipt evidence, separate from a task's text output and authority.
    #[must_use]
    pub fn observation(&self) -> serde_json::Value {
        let mut observation = serde_json::json!({"schema": "nika/harness-image-observation@1",
            "source": "harness_reported", "tool_call_id": self.tool_call_id,
            "mime_type": self.mime_type, "received_bytes": self.received_bytes,
            "blob": self.stored_blob.as_ref().map(|blob| serde_json::json!({
                "hash": blob.hash, "mime_type": blob.mime_type, "size": blob.size})),
            "storage": self.storage(), "storage_failure": self.storage_failure,
            "received_sha256": self.sha256, "reported_saved_path": self.reported_saved_path,
            "file_verified": false, "permission_evidence": "separate permit_checked frames"});
        // Additive (spec 17): an image read from a session folder says so, and names the folder's
        // entry, never the folder's path; no call carried it and no answer's path was read.
        if let (Some(folder), Some(fields)) = (&self.folder, observation.as_object_mut()) {
            for (key, value) in [
                ("source", serde_json::json!("seat_session_folder")),
                ("tool_call_id", serde_json::Value::Null),
                ("reported_saved_path", serde_json::Value::Null),
                ("file_verified", serde_json::json!(true)),
                ("seat", serde_json::json!(folder.seat)),
                ("folder_entry", serde_json::json!(folder.entry)),
                ("file_mtime_ms", serde_json::json!(folder.mtime_ms)),
                (
                    "request_tool_call_id",
                    serde_json::json!(folder.request_tool_call_id),
                ),
            ] {
                fields.insert(key.to_owned(), value);
            }
        }
        // Additive (spec 17 §An image the engine drew): its source, its model, no reported path
        // and no file read.
        if let (Some(model), Some(fields)) = (&self.drawn_by, observation.as_object_mut()) {
            for (key, value) in [
                ("source", serde_json::json!("engine_draw")),
                ("reported_saved_path", serde_json::Value::Null),
                ("file_verified", serde_json::json!(false)),
                ("model", serde_json::json!(model)),
            ] {
                fields.insert(key.to_owned(), value);
            }
        }
        // Additive (spec 17): only an image the engine wrote names where.
        if let (Some(path), Some(fields)) = (&self.saved_path, observation.as_object_mut()) {
            fields.insert("saved_path".to_owned(), serde_json::json!(path));
        }
        observation
    }
}

/// Harness backend failure — `#[non_exhaustive]` from day one (INV #25).
/// `Diagnostic` is the `NikaErrorCode` supertrait (the B5 one-voice
/// contract · the `ProviderError` precedent).
#[derive(Debug, thiserror::Error, miette::Diagnostic)]
#[non_exhaustive]
pub enum HarnessError {
    /// The adapter binary is absent or outside its version pin. The ACP client also gives it
    /// for a lost sign-in, which no retry heals before the person signs in again.
    #[error("harness unavailable: {reason}")]
    Unavailable {
        /// What the probe saw (binary absent · version outside pin), or, from the ACP client,
        /// that the app's sign-in expired or was revoked.
        reason: String,
    },
    /// The session died mid-run (process exit · wire breakdown).
    #[error("harness session failed: {reason}")]
    Session {
        /// The transport-level cause.
        reason: String,
    },
    /// The harness refused the request (auth absent on ITS side ·
    /// unsupported capability) — the harness's own words ride verbatim.
    #[error("harness refused: {reason}")]
    Refused {
        /// The harness's own refusal.
        reason: String,
    },
    /// Nika's own judgment of the route's offer against an explicit
    /// selection — a model or effort the session does not offer, or a
    /// read-back that does not confirm it — before any prompt. The words
    /// are Nika's, never the adapter's text, so any surface may show them.
    #[error("harness refused: {reason}")]
    Selection {
        /// The refusal, naming the option, the value and the offer.
        reason: String,
    },
    /// The harness served the turn and reported that it failed: the typed failure an adapter
    /// attaches to a prompt's result (a limit it reached, a request the provider rejected, a
    /// service failure). It is the adapter's report about a turn, never a refusal of the
    /// access: the route was open and the prompt was sent. A failure that asks the person to
    /// sign in again is [`Self::Unavailable`], not this.
    #[error("{reason}")]
    TurnFailed {
        /// The adapter's own classification, never read from the failure's title.
        category: TurnFailureCategory,
        /// Whether the adapter offered to retry the turn: the one fact that makes this
        /// failure transient.
        retry_offered: bool,
        /// What the harness reported, on one bounded line: Nika's words around the adapter's
        /// title.
        reason: String,
    },
}

/// How an adapter classifies a turn it reports as failed ([`HarnessError::TurnFailed`]).
/// `#[non_exhaustive]`: an adapter may come to name more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum TurnFailureCategory {
    /// A limit was reached. The adapter does not say which: a turn limit, a quota or a
    /// budget, a full context and a retry limit all arrive under this one word.
    Limit,
    /// The provider rejected the request.
    Request,
    /// The service failed (an overload, a provider error the adapter cannot name).
    Service,
    /// The account or a policy denied the turn, with no sign-in offered.
    Access,
    /// A category this client does not know, or none stated.
    Unknown,
}

impl HarnessError {
    /// Whether retrying may succeed: a session or transport death, and a failed turn the
    /// adapter offers to retry. An absent binary, a refusal and a failed turn with no retry
    /// offered never heal on retry.
    #[must_use]
    pub fn is_transient(&self) -> bool {
        match self {
            Self::Session { .. } => true,
            Self::TurnFailed { retry_offered, .. } => *retry_offered,
            Self::Unavailable { .. } | Self::Refused { .. } | Self::Selection { .. } => false,
        }
    }

    /// The failure's class, one closed word: `unavailable`, `session`, `refused`, `selection`
    /// or `turn_failed`. A task that fails on a declared access records it at
    /// `error.details.access.class`.
    #[must_use]
    pub fn class(&self) -> &'static str {
        match self {
            Self::Unavailable { .. } => "unavailable",
            Self::Session { .. } => "session",
            Self::Refused { .. } => "refused",
            Self::Selection { .. } => "selection",
            Self::TurnFailed { .. } => "turn_failed",
        }
    }
}

/// The event stream of one delegated run (the [`crate::provider`]
/// `InferEventStream` idiom — boxed for object safety, one allocation
/// per run).
pub type HarnessEventStream =
    Pin<Box<dyn Stream<Item = Result<HarnessEvent, HarnessError>> + Send>>;

/// An external agentic backend — the harness access class made a seam.
///
/// CANCEL SAFETY: dropping the returned stream MUST end the delegated
/// run (kill-on-drop at the adapter's spawn seam) — a harness never
/// outlives the task that asked for it.
#[trait_variant::make(AgentBackendDyn: Send)]
pub trait AgentBackend: Send + Sync {
    /// Run ONE delegated agentic turn; events stream until
    /// [`HarnessEvent::Completed`] (a request that keeps room for a follow-up may see
    /// [`HarnessEvent::TurnEnded`] first).
    async fn run_agent(&self, request: HarnessRequest) -> Result<HarnessEventStream, HarnessError>;
}

/// The OBJECT-SAFE erasure of [`AgentBackendDyn`] — an async-fn trait
/// cannot ride behind `dyn`, and the verb's optional 4th seam must
/// (the observer precedent: a generic would infect every embedder
/// signature). The blanket impl makes every backend an
/// `Arc<dyn DynAgentBackend>` for free; consumers never implement
/// this trait directly.
pub trait DynAgentBackend: Send + Sync {
    /// [`AgentBackend::run_agent`], boxed.
    fn run_agent_boxed(
        &self,
        request: HarnessRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>>;
}

impl<B: AgentBackendDyn + Sync> DynAgentBackend for B {
    fn run_agent_boxed(
        &self,
        request: HarnessRequest,
    ) -> Pin<Box<dyn Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>> {
        Box::pin(self.run_agent(request))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn _assert_send<T: Send>() {}

    /// Spec 17 §Harness image observations · an image read from a session folder: its source,
    /// no call id, no reported path, a file the client read, and its four keys of its own,
    /// beside the received digest and size; the saved path once written. A session image keeps
    /// the call's id and no folder key.
    #[test]
    fn a_folder_image_observation_names_its_folder_entry_and_no_call() {
        let mut image = HarnessImage::new("internal-key");
        image.mime_type = Some("image/jpeg".to_owned());
        image.received_bytes = Some(141);
        image.sha256 = Some("5fd3".to_owned());
        image.reported_saved_path = Some("/never/written".to_owned());
        image.folder = Some(HarnessFolderImage::new(
            "antigravity",
            "boat.jpg",
            1_784_808_566_588,
        ));
        image.saved_path = Some("./out/boat.jpg".to_owned());
        assert_eq!(
            image.observation(),
            serde_json::json!({"schema": "nika/harness-image-observation@1",
                "source": "seat_session_folder", "tool_call_id": null,
                "mime_type": "image/jpeg", "received_bytes": 141, "blob": null,
                "storage": "unconfirmed", "storage_failure": null, "received_sha256": "5fd3",
                "reported_saved_path": null, "file_verified": true,
                "permission_evidence": "separate permit_checked frames", "seat": "antigravity",
                "folder_entry": "boat.jpg", "file_mtime_ms": 1_784_808_566_588_u64,
                "request_tool_call_id": null, "saved_path": "./out/boat.jpg"})
        );
        let session = HarnessImage::new("ig-1").observation();
        assert_eq!(session["source"], "harness_reported");
        assert_eq!(session["tool_call_id"], "ig-1");
        assert!(session.get("folder_entry").is_none() && session.get("seat").is_none());
    }

    /// Spec 17 §An image the engine drew · its observation names `engine_draw`, the id of its
    /// request record, the declared model, no reported path and no file read, with the keys of
    /// every observation; the saved path once written (fixture 043's key set).
    #[test]
    fn an_engine_drawn_image_observation_names_its_model_and_no_reported_path() {
        let mut image = HarnessImage::new("nika-draw-1");
        image.mime_type = Some("image/png".to_owned());
        image.received_bytes = Some(67);
        image.sha256 = Some("e124".to_owned());
        image.reported_saved_path = Some("/never/written".to_owned());
        image.drawn_by = Some("mock/mock-image-1".to_owned());
        image.saved_path = Some("./out/banner.png".to_owned());
        assert_eq!(
            image.observation(),
            serde_json::json!({"schema": "nika/harness-image-observation@1",
                "source": "engine_draw", "tool_call_id": "nika-draw-1",
                "mime_type": "image/png", "received_bytes": 67, "blob": null,
                "storage": "unconfirmed", "storage_failure": null, "received_sha256": "e124",
                "reported_saved_path": null, "file_verified": false,
                "permission_evidence": "separate permit_checked frames",
                "model": "mock/mock-image-1", "saved_path": "./out/banner.png"})
        );
    }

    /// A request reads no session folder unless the task declares `images:`, and announces no
    /// session unless asked.
    #[test]
    fn a_request_declares_its_images_only_when_asked() {
        let request = HarnessRequest::new("p", "/tmp");
        assert_eq!(request.declared_images, None);
        assert!(!request.announce_session);
        let request = request
            .with_declared_images(DeclaredImages::Save)
            .with_announced_session();
        assert_eq!(request.declared_images, Some(DeclaredImages::Save));
        assert!(request.announce_session);
    }

    #[test]
    fn the_seam_is_send_and_the_bound_form_compiles() {
        // The trait_variant contract, as the house USES it: the Dyn
        // form is a Send-variant GENERIC BOUND (`P: ProviderInferDyn`
        // in verb-agent — never a `dyn` object). The generic witness
        // compiling IS the assertion.
        fn _takes_bound<B: AgentBackendDyn>(_: &B) {}
        _assert_send::<HarnessRequest>();
        _assert_send::<HarnessOutcome>();
        _assert_send::<HarnessError>();
        _assert_send::<PermissionReply>();
        _assert_send::<FollowUpReply>();
    }

    /// The follow-up lane delivers the one prompt it is given; a request keeps no room for a
    /// follow-up unless asked.
    #[test]
    fn the_follow_up_lane_sends_its_one_prompt() {
        let (tx, rx) = std::sync::mpsc::channel();
        FollowUpReply::new(Box::new(move |prompt| {
            let _ = tx.send(prompt);
        }))
        .prompt("repair".to_owned());
        assert_eq!(rx.try_recv().as_deref(), Ok("repair"));
        assert!(rx.try_recv().is_err(), "one prompt, never two");
        assert!(!HarnessRequest::new("p", "/tmp").follow_up);
        assert!(HarnessRequest::new("p", "/tmp").with_follow_up().follow_up);
    }

    /// A request asks no stop unless given one, and carries the very stop it was given.
    #[test]
    fn a_request_carries_the_stop_it_was_given() {
        assert!(HarnessRequest::new("p", "/tmp").stop.is_none());
        let stop = HarnessStop::new();
        let request = HarnessRequest::new("p", "/tmp").with_stop(stop.clone());
        assert_eq!(request.stop.as_ref(), Some(&stop));
        assert_ne!(request, HarnessRequest::new("p", "/tmp"));
    }

    /// Under an exact selection only a move of an APPLIED dimension refuses;
    /// a dimension nobody set stays a receipt fact.
    #[test]
    fn only_a_move_of_an_applied_dimension_refuses() {
        let mut selection = HarnessSelection {
            changed_mid_turn: vec!["model=sonnet".into(), "effort=low".into()],
            ..HarnessSelection::default()
        };
        assert!(selection.moved_refusal().is_none(), "nothing was applied");
        let reason = |selection: &HarnessSelection| match selection.moved_refusal() {
            Some(HarnessError::Selection { reason }) => reason,
            _ => String::new(),
        };
        selection.transmitted_effort = Some("max".into());
        let effort_only = reason(&selection);
        assert!(effort_only.contains("effort=low"), "{effort_only}");
        assert!(!effort_only.contains("model=sonnet"), "{effort_only}");
        selection.transmitted_model = Some("opus".into());
        let both = reason(&selection);
        assert!(both.contains("model=sonnet · effort=low"), "{both}");
        assert!(both.contains("an explicit selection is exact"), "{both}");
    }

    /// A model the client only held, because the task named none, is not a pin: its move
    /// stays a receipt fact, and the same move of a model that was asked for refuses.
    #[test]
    fn a_move_of_a_held_model_stays_a_fact() {
        let mut selection = HarnessSelection {
            transmitted_model: Some("haiku".into()),
            held_model: true,
            changed_mid_turn: vec!["model=sonnet".into()],
            ..HarnessSelection::default()
        };
        assert!(selection.moved_refusal().is_none(), "a hold is not a pin");
        selection.held_model = false;
        let reason = match selection.moved_refusal() {
            Some(HarnessError::Selection { reason }) => reason,
            _ => String::new(),
        };
        assert!(
            reason.contains("model=sonnet"),
            "a pinned model that moved refuses: {reason:?}"
        );
    }

    /// A service tier is an applied dimension like the others: its move refuses the answer
    /// only when a tier was sent, and it never makes another dimension's move a refusal.
    #[test]
    fn a_moved_service_tier_refuses_only_when_a_tier_was_applied() {
        let mut selection = HarnessSelection {
            changed_mid_turn: vec!["service_tier=off".into(), "effort=low".into()],
            ..HarnessSelection::default()
        };
        assert!(selection.moved_refusal().is_none(), "no tier was applied");
        let reason = |selection: &HarnessSelection| match selection.moved_refusal() {
            Some(HarnessError::Selection { reason }) => reason,
            _ => String::new(),
        };
        selection.transmitted_service_tier = Some("on".into());
        let tier_only = reason(&selection);
        assert!(tier_only.contains("service_tier=off"), "{tier_only}");
        assert!(!tier_only.contains("effort=low"), "{tier_only}");
        assert!(
            tier_only.contains("an explicit selection is exact"),
            "{tier_only}"
        );
    }

    /// No tier asked is the default: nothing to send, nothing recorded.
    #[test]
    fn a_request_asks_no_service_tier_unless_told() {
        let plain = HarnessRequest::new("do the thing", "/tmp/project");
        assert_eq!(plain.requested_service_tier, None);
        let fast = plain
            .clone()
            .with_requested_service_tier(Some("fast".to_owned()));
        assert_eq!(fast.requested_service_tier.as_deref(), Some("fast"));
        assert_eq!(fast.with_requested_service_tier(None), plain);
        let untouched = HarnessSelection::default();
        assert_eq!(untouched.service_tier_option, None);
        assert_eq!(untouched.offered_service_tier, None);
        assert_eq!(untouched.transmitted_service_tier, None);
        assert_eq!(untouched.configured_service_tier, None);
        assert_eq!(untouched.configured_service_tier_source, None);
    }

    /// NIK-266 · an escalation is empty until it names a network target or a widening, and
    /// each builder sets exactly its own field.
    #[test]
    fn an_escalation_names_what_the_command_reaches_beyond_running() {
        assert!(HarnessEscalation::new().is_empty());
        let network = HarnessEscalation::new().with_network("socks5Tcp://exfil.example");
        assert_eq!(
            network.network.as_deref(),
            Some("socks5Tcp://exfil.example")
        );
        assert!(network.widens.is_none() && !network.is_empty());
        let widens = HarnessEscalation::new().with_widens("write /");
        assert_eq!(widens.widens.as_deref(), Some("write /"));
        assert!(widens.network.is_none() && !widens.is_empty());
        let mcp = HarnessEscalation::new().with_mcp("web");
        assert_eq!(mcp.mcp.as_deref(), Some("web"));
        assert!(mcp.network.is_none() && mcp.widens.is_none() && !mcp.is_empty());
        let run = HarnessEscalation::new().with_escalated_command("curl -sS https://example.com");
        assert_eq!(
            run.escalated_command.as_deref(),
            Some("curl -sS https://example.com")
        );
        assert!(run.mcp.is_none() && run.network.is_none() && !run.is_empty());
    }

    #[test]
    fn request_constructor_carries_the_narrow_waist() {
        let r = HarnessRequest::new("do the thing", "/tmp/project")
            .with_system("you are terse")
            .with_requested_model("qwen/qwen3");
        assert_eq!(r.prompt, "do the thing");
        assert_eq!(r.system.as_deref(), Some("you are terse"));
        assert_eq!(r.cwd, std::path::PathBuf::from("/tmp/project"));
        assert_eq!(r.requested_model.as_deref(), Some("qwen/qwen3"));
    }

    #[test]
    fn outcome_honesty_defaults_are_absent_never_zero() {
        // usage None stays None (A-7: unknown is never $0/0 tokens) ·
        // observed_model None means "not observable", never "same as
        // requested".
        let o = HarnessOutcome::new("done");
        assert_eq!(o.output, "done");
        assert!(o.usage.is_none());
        assert!(o.observed_model.is_none());
        // No stop reason, no report, no estimate: unknown, never a completion or a zero.
        assert!(o.stop_reason.is_none() && o.usage_source.is_none());
        assert!(o.context.is_none() && o.cost_estimate.is_none());
        assert!(o.selection.configured_model.is_none());
    }

    /// One message is the whole text; a turn of several is judged on its last one while the
    /// whole text stays the record's.
    #[test]
    fn the_last_message_is_the_whole_text_unless_the_turn_held_several() {
        let one = HarnessOutcome::new("{\"a\":1}");
        assert_eq!(one.last_message(), "{\"a\":1}");
        let mut several = HarnessOutcome::new("I will read it.{\"a\":1}")
            .with_stop_reason(HarnessStopReason::EndTurn);
        several.last_message = Some("{\"a\":1}".to_owned());
        assert_eq!(several.last_message(), "{\"a\":1}");
        assert_eq!(several.output, "I will read it.{\"a\":1}");
        assert_eq!(several.stop_reason, Some(HarnessStopReason::EndTurn));
        assert_eq!(
            ModelProvenance::AdapterUsageUpdate.as_str(),
            "adapter_usage_update"
        );
    }

    #[test]
    fn only_the_session_death_is_transient() {
        assert!(
            HarnessError::Session {
                reason: "pipe closed".into()
            }
            .is_transient()
        );
        assert!(
            !HarnessError::Unavailable {
                reason: "binary absent".into()
            }
            .is_transient()
        );
        assert!(
            !HarnessError::Refused {
                reason: "auth absent".into()
            }
            .is_transient()
        );
    }

    /// A failed turn is its own class. The adapter's offer of a retry is its transience and
    /// picks the diagnostic number it reads under (the session row when a retry may heal it,
    /// the refusal row otherwise); the category never does. The other four classes keep their
    /// word and their number.
    #[test]
    fn a_failed_turn_is_its_own_class_and_the_offered_retry_is_its_transience() {
        use nika_error::traits::NikaErrorCode as _;
        let failed = |category, retry_offered| HarnessError::TurnFailed {
            category,
            retry_offered,
            reason: "the harness reported a failed turn".into(),
        };
        for category in [
            TurnFailureCategory::Limit,
            TurnFailureCategory::Request,
            TurnFailureCategory::Service,
            TurnFailureCategory::Access,
            TurnFailureCategory::Unknown,
        ] {
            for (retry_offered, number) in [(true, "NIKA-1804"), (false, "NIKA-1805")] {
                let failure = failed(category, retry_offered);
                assert_eq!(failure.class(), "turn_failed");
                assert_eq!(failure.is_transient(), retry_offered, "{category:?}");
                assert_eq!(failure.nika_code().to_string(), number, "{category:?}");
                assert_eq!(failure.to_string(), "the harness reported a failed turn");
            }
        }
        let reason = || "x".to_owned();
        for (error, class, number) in [
            (
                HarnessError::Unavailable { reason: reason() },
                "unavailable",
                "NIKA-1803",
            ),
            (
                HarnessError::Session { reason: reason() },
                "session",
                "NIKA-1804",
            ),
            (
                HarnessError::Refused { reason: reason() },
                "refused",
                "NIKA-1805",
            ),
            (
                HarnessError::Selection { reason: reason() },
                "selection",
                "NIKA-1805",
            ),
        ] {
            assert_eq!(error.class(), class);
            assert_eq!(error.nika_code().to_string(), number, "{class}");
        }
    }

    #[test]
    fn the_reply_lane_delivers_exactly_once() {
        // `respond` consumes the lane — one question, one answer; the
        // move semantics ARE the never-twice proof (a second call does
        // not compile). The delivered decision arrives verbatim.
        use std::sync::Arc;
        use std::sync::atomic::{AtomicU8, Ordering};
        let seen = Arc::new(AtomicU8::new(0));
        let seen_in = Arc::clone(&seen);
        let reply = PermissionReply::new(Box::new(move |decision| {
            // Same-crate match: `#[non_exhaustive]` binds downstream
            // crates only, so the arms stay exhaustive here on purpose
            // (a new variant is a COMPILE error until this learns it).
            let code = match decision {
                PermissionDecision::AllowOnce => 1,
                PermissionDecision::Deny => 2,
            };
            seen_in.store(code, Ordering::SeqCst);
        }));
        reply.respond(PermissionDecision::Deny);
        assert_eq!(
            seen.load(Ordering::SeqCst),
            2,
            "the verdict must arrive verbatim"
        );
    }
}
