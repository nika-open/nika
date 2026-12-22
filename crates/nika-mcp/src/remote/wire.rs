// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The Streamable HTTP exchange of one remote session, MCP revision
//! 2025-11-25 (ADR-158 §2 · spec 02 §Remote MCP servers), run on the
//! session's I/O thread.
//!
//! - Each JSON-RPC message is one POST to the endpoint, with
//!   `Accept: application/json, text/event-stream` and
//!   `Content-Type: application/json`; after `initialize`, every request
//!   also carries `MCP-Protocol-Version` and, when the server gave one,
//!   `Mcp-Session-Id`. The id goes to this endpoint only, lives as long as
//!   this session, and is never written to an error.
//! - The answer to a request is one JSON object or an SSE stream. On a
//!   stream, a server's `ping` is answered, every other request it sends
//!   gets `-32601` (this client declares no capability), at most
//!   [`MAX_SERVER_REQUESTS`] per request; a notification is dropped unread
//!   (never delivered, never logged) and counts, with replies to other ids,
//!   against the bytes one reply may wait behind.
//! - No redirect is followed: a `3xx` is NIKA-MCP-001 at `initialize` and
//!   NIKA-MCP-002 on a call, never transient either way. Another revision,
//!   a `400`, `404` or `405` at `initialize` and a refused session id are
//!   never transient either: the same request gets the same answer. A `401`
//!   or `403` is NIKA-MCP-001, never transient, and no URL it names is
//!   followed. A `404` to a request that
//!   carried the session id means the server ended the session: on a call
//!   it is NIKA-MCP-002, never transient (the call may have been received),
//!   and nothing more is sent on this session; the next call opens a new one,
//!   which is a connect (its tools are verified against the pins first).
//! - A call that fails once its request left the machine is
//!   [`PinError::CallFailed`] (NIKA-MCP-002, never transient); only a
//!   request refused before it left may be transient.
//! - A request stopped or timed out in flight is cancelled at the server
//!   (`notifications/cancelled`, best effort); `initialize` never is.
//! - A session bound to a connection (ADR-158 §4, §5) sends the connection's
//!   credential on every POST and on the `DELETE`, in its own field, which
//!   `nika-http` attaches on a hop to the connection's origin only, beside
//!   the connection's literal headers. Every text the server sends (the
//!   header values of each answer, a JSON body, each SSE event, an error
//!   body) passes the connection's echo scan before anything reads it: a
//!   hit becomes `***`. In what the server says about itself (`initialize`,
//!   the tool definitions of `tools/list`) a hit refuses the session,
//!   whatever `on_echo` says (NIKA-SEC-019); in a call's answer it is the
//!   call's warning, or its refusal under `on_echo: fail`.
//! - The session id this server gave, when it holds 8 characters or more,
//!   becomes `***` too in what the server sends, as written and with `\"`,
//!   `\\` and `\/`, longest first, once the echo scan has counted the
//!   credential.

use std::collections::BTreeMap;
use std::pin::Pin;
use std::time::Duration;

use bytes::Bytes;
use futures_core::Stream;
use nika_builtin::ConnectionEcho;
use nika_kernel::ai::text::shown;
use nika_kernel::http::HttpPostDyn;
use nika_kernel::tool_executor::StopOutcome;
use nika_kernel::{CancelCtx, HttpError, HttpMethod, HttpRequest, HttpStreamResponse};
use nika_runtime::McpConnection;
use serde_json::{Value, json};

use super::CLOSE_TIMEOUT;
use crate::pin::PinError;
use crate::session::{CLIENT_PROTOCOL_VERSION, CallOutcome, STOP_POLL, bounded};
use crate::sse::SseParser;

/// The most requests a server may send during one request of this client
/// (spec 02 · ADR-158 §2); past it the request fails and is cancelled.
const MAX_SERVER_REQUESTS: usize = 8;

/// The bound of a notification, an answer to a server's request, or a
/// cancel: each is one POST whose answer carries nothing to wait for.
const NOTIFY_TIMEOUT: Duration = Duration::from_secs(5);

/// The most of an error answer's body read to name the revisions a server
/// supports.
const ERROR_BODY_BYTES: u64 = 64 * 1024;

/// The longest session id this client keeps (visible ASCII only).
const MAX_SESSION_ID: usize = 1024;

/// The shortest session id masked in what the server sends: a shorter id
/// would mask ordinary words.
const MIN_MASKED_SESSION_ID: usize = 8;

/// The most characters of a call's JSON-RPC error that a model, an event or
/// a trace reads.
const ERROR_TEXT_CHARS: usize = 1024;

/// The forms of a session id masked in what a server sends, the longest
/// first: with `"` written `\"`, `\` written `\\` and `/` written `\/`, then
/// with `"` and `\` escaped alone, then as written.
fn session_id_forms(id: &str) -> Vec<String> {
    let escaped = id.replace('\\', "\\\\").replace('"', "\\\"");
    let slashed = escaped.replace('/', "\\/");
    let mut forms = vec![slashed, escaped, id.to_owned()];
    forms.dedup();
    forms
}

/// An answer's body, as the kernel streams it.
type Body = Pin<Box<dyn Stream<Item = Result<Bytes, HttpError>> + Send>>;

/// Which request of the lifecycle an exchange serves: it decides the code a
/// failure carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// The handshake: every failure is NIKA-MCP-001.
    Initialize,
    /// A `tools/list` page of a connect: NIKA-MCP-001.
    List,
    /// A `tools/call`: a failure once sent is NIKA-MCP-002, never transient.
    Call,
}

/// Why a request went unanswered.
enum Failure {
    /// The deadline (this long) passed; the server is told to cancel.
    TimedOut(Duration),
    /// The run stopped waiting; the server is told to cancel.
    Stopped,
    /// A refusal, already coded.
    Refused(PinError),
    /// A refusal after which the server is told to cancel the request.
    Abandoned(PinError),
}

/// Why a notification, an answer to a server request or a cancel was not
/// taken.
enum Quiet {
    /// The request did not complete.
    Failed(HttpError),
    /// The server answered this status, not a `2xx`, and this challenge
    /// scheme with a `401` or `403`.
    Status(u16, Option<String>),
}

/// Why an answer's body could not be read whole.
enum Unread {
    /// The stream broke off.
    Broke(HttpError),
    /// It passed the bound.
    TooLarge,
}

/// The protocol state of one remote session, owned by its I/O thread.
pub(super) struct Wire<H> {
    server: String,
    endpoint: url::Url,
    /// The connection the entry is bound to, with the call the run bound to
    /// it; `None` for an anonymous server.
    connection: Option<McpConnection>,
    /// The client every request goes through (the kernel seam).
    http: H,
    /// The `Mcp-Session-Id` the server gave at `initialize`, sent to this
    /// endpoint only and never written to an error.
    session_id: Option<String>,
    /// Whether `initialize` settled the revision (then every request
    /// carries `MCP-Protocol-Version`).
    negotiated: bool,
    /// Whether the server ended the session (a `404` to a request that
    /// carried its id): nothing more is sent on it.
    ended: bool,
}

impl<H: HttpPostDyn> Wire<H> {
    pub(super) fn new(
        server: &str,
        endpoint: &url::Url,
        connection: Option<McpConnection>,
        http: H,
    ) -> Self {
        Self {
            server: server.to_owned(),
            endpoint: endpoint.clone(),
            connection,
            http,
            session_id: None,
            negotiated: false,
            ended: false,
        }
    }

    fn transport(&self, why: String) -> PinError {
        PinError::RemoteTransport {
            server: self.server.clone(),
            why,
        }
    }

    fn call_failed(&self, why: String) -> PinError {
        PinError::CallFailed {
            server: self.server.clone(),
            why,
        }
    }

    /// A handshake answer this client never accepts: never transient, since
    /// the same request gets the same answer.
    fn incompatible(&self, why: String) -> PinError {
        PinError::RemoteIncompatible {
            server: self.server.clone(),
            why,
        }
    }

    /// A failure of `phase`, coded as that phase's failures are.
    fn failed(&self, phase: Phase, why: String) -> PinError {
        match phase {
            Phase::Call => self.call_failed(why),
            Phase::Initialize | Phase::List => self.transport(why),
        }
    }

    /// A fixed answer of `phase` (a redirect): on a call, a failure once sent;
    /// at the handshake or a listing, an answer this client never accepts.
    fn fixed(&self, phase: Phase, why: String) -> PinError {
        match phase {
            Phase::Call => self.call_failed(why),
            Phase::Initialize | Phase::List => self.incompatible(why),
        }
    }

    fn refused(&self, phase: Phase, why: String) -> Failure {
        Failure::Refused(self.failed(phase, why))
    }

    /// A fresh echo scan of the session's connection, for one request;
    /// `None` for a server bound to no connection.
    fn echo(&self) -> Option<ConnectionEcho> {
        (self.connection.as_ref()).map(|bound| ConnectionEcho::new(&bound.name, &bound.call))
    }

    /// The connection whose credential a request carried, and its header.
    fn sent(&self) -> Option<(String, String)> {
        (self.connection.as_ref()).map(|bound| {
            (
                bound.name.clone(),
                bound.call.credential().header().to_owned(),
            )
        })
    }

    /// `text` as the engine may read it: every echo of the connection's
    /// credential (counted by `echo`), then the session id this server gave,
    /// from [`MIN_MASKED_SESSION_ID`] characters on and in each of its
    /// [`session_id_forms`], become `***`. The echo scan runs first, so an
    /// id that overlaps the credential hides no echo from its count.
    fn mask_text(&self, echo: Option<&ConnectionEcho>, text: &mut String) {
        if let Some(echo) = echo {
            echo.mask_text(text);
        }
        let id = (self.session_id.as_deref()).filter(|id| id.len() >= MIN_MASKED_SESSION_ID);
        for form in id.into_iter().flat_map(session_id_forms) {
            if text.contains(form.as_str()) {
                *text = text.replace(form.as_str(), "***");
            }
        }
    }

    /// [`Self::mask_text`] over a body read whole; a body that is not UTF-8
    /// is kept as it is: nothing reads it but the JSON parser, which refuses
    /// it without quoting it.
    fn mask_body(&self, echo: Option<&ConnectionEcho>, bytes: Vec<u8>) -> Vec<u8> {
        match String::from_utf8(bytes) {
            Ok(mut text) => {
                self.mask_text(echo, &mut text);
                text.into_bytes()
            }
            Err(raw) => raw.into_bytes(),
        }
    }

    /// What the server said about itself (`what`) carried the connection's
    /// credential (ADR-158 §5): refused whatever `on_echo` says, so nothing
    /// is pinned or called from it.
    fn refuse_echo(&self, what: &str, echo: Option<&ConnectionEcho>) -> Result<(), PinError> {
        let Some(echo) = echo.filter(|echo| echo.found()) else {
            return Ok(());
        };
        let said = echo.release().unwrap_or_else(Some).unwrap_or_default();
        // The release's own words up to its verdict: where, how often, in which forms.
        let found = said
            .split_once(" · ")
            .map_or(said.as_str(), |(found, _)| found);
        Err(PinError::Echoed {
            server: self.server.clone(),
            why: format!("in {what}, {found}: nothing is pinned or called from it"),
        })
    }

    /// A call's answer, released through the echo scan (ADR-158 §5): as it
    /// is with no hit; with one, its hits already `***`, with the warning
    /// that names the connection, the count and the forms, or refused under
    /// `on_echo: fail`.
    fn release_echo(
        &self,
        outcome: CallOutcome,
        echo: Option<&ConnectionEcho>,
    ) -> Result<CallOutcome, PinError> {
        match echo.map(ConnectionEcho::release) {
            None | Some(Ok(None)) => Ok(outcome),
            Some(Ok(Some(warning))) => Ok(outcome.with_warning(Some(warning))),
            Some(Err(refusal)) => Err(PinError::Echoed {
                server: self.server.clone(),
                why: refusal,
            }),
        }
    }

    /// An unanswered handshake or listing request, as the error it is.
    fn unanswered(&self, failure: Failure) -> PinError {
        match failure {
            Failure::TimedOut(after) => {
                self.transport(format!("no reply within {}s", after.as_secs()))
            }
            Failure::Stopped => self.transport("the run stopped waiting for a reply".to_owned()),
            Failure::Refused(err) | Failure::Abandoned(err) => err,
        }
    }

    /// `initialize` at [`CLIENT_PROTOCOL_VERSION`], declaring no client
    /// capability, within `deadline` and watching `stop`; any other revision
    /// answered is refused, naming both, and so is a JSON-RPC error answer
    /// (the same request gets the same answer). An echo of the connection's
    /// credential anywhere in the answer refuses the session; then
    /// `notifications/initialized` is sent.
    pub(super) async fn initialize(
        &mut self,
        id: u64,
        deadline: Duration,
        stop: Option<&CancelCtx>,
    ) -> Result<(), PinError> {
        let params = json!({
            "protocolVersion": CLIENT_PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": { "name": "nika", "version": env!("CARGO_PKG_VERSION") },
        });
        let echo = self.echo();
        let reply = self
            .request(
                (Phase::Initialize, id, "initialize"),
                &params,
                (deadline, stop),
                echo.as_ref(),
            )
            .await;
        let result = match reply {
            Ok(Ok(result)) => result,
            Ok(Err(error)) => {
                return Err(
                    self.incompatible(refused_initialize("with a JSON-RPC error", Some(&error)))
                );
            }
            Err(failure) => return Err(self.unanswered(failure)),
        };
        let answered = result
            .get("protocolVersion")
            .cloned()
            .unwrap_or(Value::Null);
        if answered.as_str() != Some(CLIENT_PROTOCOL_VERSION) {
            return Err(self.incompatible(format!(
                "the server answered `initialize` at protocol revision {}; this client asked for \
                 {CLIENT_PROTOCOL_VERSION} and speaks no other",
                bounded(&answered)
            )));
        }
        self.refuse_echo("its `initialize` answer", echo.as_ref())?;
        self.negotiated = true;
        let initialized = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        self.send_quiet(&initialized).await.map_err(|quiet| {
            self.quiet_failure(Phase::Initialize, "`notifications/initialized`", quiet)
        })
    }

    /// One `tools/list` page within `deadline`, watching `stop`; its tool
    /// definitions pass the echo seam.
    pub(super) async fn list_page(
        &mut self,
        id: u64,
        params: &Value,
        deadline: Duration,
        stop: Option<&CancelCtx>,
    ) -> Result<Value, PinError> {
        let echo = self.echo();
        let reply = self
            .request(
                (Phase::List, id, "tools/list"),
                params,
                (deadline, stop),
                echo.as_ref(),
            )
            .await;
        let result = match reply {
            Ok(Ok(result)) => result,
            Ok(Err(error)) => {
                return Err(self.transport(format!(
                    "the server refused `tools/list`: {}",
                    bounded(&error)
                )));
            }
            Err(failure) => return Err(self.unanswered(failure)),
        };
        // Checked before the pins are: a definition that carries the credential is never pinned.
        self.refuse_echo("its tool definitions", echo.as_ref())?;
        Ok(result)
    }

    /// One `tools/call` of `tool`. A JSON-RPC error is the tool's own failure
    /// (the model sees it); a stop is a stopped outcome, sent, its result
    /// unknown; a timeout or any failure once sent is
    /// [`PinError::CallFailed`].
    pub(super) async fn call(
        &mut self,
        id: u64,
        tool: &str,
        params: &Value,
        deadline: Duration,
        stop: Option<&CancelCtx>,
    ) -> Result<CallOutcome, PinError> {
        let echo = self.echo();
        let reply = self
            .request(
                (Phase::Call, id, "tools/call"),
                params,
                (deadline, stop),
                echo.as_ref(),
            )
            .await;
        let outcome = match reply {
            Ok(Ok(result)) => Ok(CallOutcome::from_result(&result)),
            Ok(Err(error)) => Ok(CallOutcome::new(
                format!(
                    "the server refused `tools/call` for `{tool}`: {}",
                    error_text(&error)
                ),
                None,
                true,
            )),
            Err(Failure::Stopped) => Ok(CallOutcome::stopped(
                format!("the run stopped waiting for `{tool}`: the server was told to cancel it"),
                StopOutcome::Unknown,
            )),
            Err(Failure::TimedOut(after)) => Err(self.call_failed(format!(
                "no reply within {}s: the server was told to cancel it",
                after.as_secs()
            ))),
            Err(Failure::Refused(err) | Failure::Abandoned(err)) => Err(err),
        };
        self.release_echo(outcome?, echo.as_ref())
    }

    /// One request → its `result` (`Ok`) or its JSON-RPC `error` (`Err`), or
    /// why it went unanswered, within `deadline` and watching `stop`. An
    /// answer that arrived wins over a stop. A request stopped, timed out or
    /// abandoned is cancelled at the server, `initialize` excepted.
    async fn request(
        &mut self,
        (phase, id, method): (Phase, u64, &str),
        params: &Value,
        (deadline, stop): (Duration, Option<&CancelCtx>),
        echo: Option<&ConnectionEcho>,
    ) -> Result<Result<Value, Value>, Failure> {
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let outcome = {
            let exchange = self.exchange(phase, id, &message, echo);
            tokio::select! {
                biased;
                outcome = exchange => outcome,
                () = tokio::time::sleep(deadline) => Err(Failure::TimedOut(deadline)),
                () = stopped(stop) => Err(Failure::Stopped),
            }
        };
        let reason = match &outcome {
            Err(Failure::TimedOut(after)) => Some(format!("no reply within {}s", after.as_secs())),
            Err(Failure::Stopped) => Some("the run stopped waiting for it".to_owned()),
            Err(Failure::Abandoned(_)) => {
                Some("the server sent more requests than this client answers".to_owned())
            }
            _ => None,
        };
        if let Some(reason) = reason
            && phase != Phase::Initialize
        {
            self.cancel(id, &reason).await;
        }
        outcome
    }

    /// POST `message`, admit the answer's status, adopt the session id at
    /// `initialize`, and read the reply to `id`.
    async fn exchange(
        &mut self,
        phase: Phase,
        id: u64,
        message: &Value,
        echo: Option<&ConnectionEcho>,
    ) -> Result<Result<Value, Value>, Failure> {
        if self.ended {
            return Err(Failure::Refused(self.transport(
                "the server ended this session: a new session is opened, and its tools verified \
                 against the pins, before any call"
                    .to_owned(),
            )));
        }
        let mut response = self
            .http
            .send_streaming(self.message_request(message))
            .await
            .map_err(|err| Failure::Refused(self.send_failure(phase, &err)))?;
        // Every header value is server text the engine may quote: scanned first.
        for value in response.headers.values_mut() {
            self.mask_text(echo, value);
        }
        let response = self.admit(phase, response, echo).await?;
        if phase == Phase::Initialize {
            self.adopt_session(&response.headers)?;
        }
        let reply = self.read_reply(phase, id, response, echo).await?;
        if let Some(error) = reply.get("error") {
            return Ok(Err(error.clone()));
        }
        Ok(Ok(reply.get("result").cloned().unwrap_or(Value::Null)))
    }

    /// A request the client could not send or complete: on a call, a failure
    /// once the request may have left is never transient.
    fn send_failure(&self, phase: Phase, err: &HttpError) -> PinError {
        if let Some(refusal) = net_refusal(&self.server, err) {
            return refusal;
        }
        let why = format!("the request did not complete: {err}");
        if phase == Phase::Call && left_the_machine(err) {
            self.call_failed(why)
        } else {
            self.transport(why)
        }
    }

    /// The answer's status: `200` carries the reply; every other status is
    /// refused, coded by its phase.
    async fn admit(
        &mut self,
        phase: Phase,
        mut response: HttpStreamResponse,
        echo: Option<&ConnectionEcho>,
    ) -> Result<HttpStreamResponse, Failure> {
        let status = response.status;
        match status {
            200 => Ok(response),
            401 | 403 => Err(Failure::Refused(PinError::Unauthorized {
                server: self.server.clone(),
                status,
                scheme: challenge_scheme(&response.headers),
                sent: self.sent(),
            })),
            300..=399 => Err(Failure::Refused(
                self.fixed(phase, self.redirect_text(status, &response.headers)),
            )),
            404 if self.session_id.is_some() => {
                // The id is spent: never sent again, and no DELETE ends it.
                self.ended = true;
                self.session_id = None;
                Err(self.refused(
                    phase,
                    "the server ended this session (HTTP 404): the next call opens a new one, \
                     whose tools are verified against the pins before any call"
                        .to_owned(),
                ))
            }
            400 | 404 | 405 if phase == Phase::Initialize => {
                let body = read_body(&mut response.body, ERROR_BODY_BYTES)
                    .await
                    .unwrap_or_default();
                let body = self.mask_body(echo, body);
                Err(Failure::Refused(
                    self.incompatible(initialize_refusal(status, &body)),
                ))
            }
            _ => Err(self.refused(phase, format!("the server answered HTTP {status}"))),
        }
    }

    /// A redirect is refused: a pin binds one URL. A same-origin target names
    /// its path (the path to write in `url`); another origin is not named.
    fn redirect_text(&self, status: u16, headers: &BTreeMap<String, String>) -> String {
        let target =
            (headers.get("location")).and_then(|location| self.endpoint.join(location).ok());
        let hint = match target {
            Some(next) if next.origin() == self.endpoint.origin() => format!(
                ": it points to the path {} on the same origin, which the entry's `url` may name",
                bounded(&Value::String(next.path().to_owned()))
            ),
            Some(_) => ": it points to another origin".to_owned(),
            None => String::new(),
        };
        format!(
            "the server answered HTTP {status}, a redirect, and no redirect is followed (a pin \
             binds one URL){hint}"
        )
    }

    /// Keep the session id the `initialize` answer carries: 1 to
    /// [`MAX_SESSION_ID`] visible ASCII characters, or the server is refused.
    /// The id itself is never written to an error.
    fn adopt_session(&mut self, headers: &BTreeMap<String, String>) -> Result<(), Failure> {
        let Some(id) = headers.get("mcp-session-id") else {
            return Ok(());
        };
        let visible = id.bytes().all(|byte| (0x21..=0x7E).contains(&byte));
        if id.is_empty() || id.len() > MAX_SESSION_ID || !visible {
            return Err(Failure::Refused(self.incompatible(format!(
                "the server assigned a session id this client refuses: it must hold 1 to \
                 {MAX_SESSION_ID} visible ASCII characters"
            ))));
        }
        self.session_id = Some(id.clone());
        Ok(())
    }

    /// Read the reply to `want`: one JSON object, or the SSE stream it rides.
    async fn read_reply(
        &self,
        phase: Phase,
        want: u64,
        response: HttpStreamResponse,
        echo: Option<&ConnectionEcho>,
    ) -> Result<Value, Failure> {
        let kind = media_type(&response.headers);
        let mut body = response.body;
        match kind.as_deref() {
            Some("application/json") => {
                let bytes = read_body(&mut body, crate::MAX_MSG_BYTES)
                    .await
                    .map_err(|unread| self.unread(phase, unread))?;
                let bytes = self.mask_body(echo, bytes);
                let reply: Value = serde_json::from_slice(&bytes)
                    .map_err(|err| self.refused(phase, format!("the answer is not JSON: {err}")))?;
                if is_reply_to(&reply, want) {
                    Ok(reply)
                } else {
                    Err(self.refused(
                        phase,
                        format!("the JSON answer is not the response to request {want}"),
                    ))
                }
            }
            Some("text/event-stream") => self.read_stream(phase, want, &mut body, echo).await,
            Some(other) => Err(self.refused(
                phase,
                format!(
                    "the server answered with Content-Type {} (expected application/json or \
                     text/event-stream)",
                    bounded(&Value::String(other.to_owned()))
                ),
            )),
            None => Err(self.refused(phase, "the server answered with no Content-Type".to_owned())),
        }
    }

    fn unread(&self, phase: Phase, unread: Unread) -> Failure {
        let why = match unread {
            Unread::Broke(err) => format!("the answer broke off: {err}"),
            Unread::TooLarge => {
                format!(
                    "a message exceeds the {}-byte ceiling",
                    crate::MAX_MSG_BYTES
                )
            }
        };
        self.refused(phase, why)
    }

    /// Read an SSE stream until the reply to `want`, answering what the
    /// server asks on the way.
    async fn read_stream(
        &self,
        phase: Phase,
        want: u64,
        body: &mut Body,
        echo: Option<&ConnectionEcho>,
    ) -> Result<Value, Failure> {
        let mut parser =
            SseParser::new(usize::try_from(crate::MAX_MSG_BYTES).unwrap_or(usize::MAX));
        let mut skipped: u64 = 0;
        let mut asked: usize = 0;
        loop {
            let Some(chunk) = next_chunk(body).await else {
                return Err(self.refused(phase, "the stream closed before the response".to_owned()));
            };
            let chunk =
                chunk.map_err(|err| self.refused(phase, format!("the stream broke off: {err}")))?;
            let events = (parser.feed(&chunk))
                .map_err(|err| self.refused(phase, format!("malformed SSE: {err}")))?;
            for mut data in events {
                // Each event is scanned whole before anything parses it.
                self.mask_text(echo, &mut data);
                // A priming event (an id and empty data) carries no message.
                if data.trim().is_empty() {
                    continue;
                }
                let message: Value = serde_json::from_str(&data).map_err(|err| {
                    self.refused(
                        phase,
                        format!("malformed SSE: an event is not JSON ({err})"),
                    )
                })?;
                if is_reply_to(&message, want) {
                    return Ok(message);
                }
                if let (Some(method), Some(id)) = (
                    message.get("method").and_then(Value::as_str),
                    message.get("id"),
                ) {
                    asked += 1;
                    if asked > MAX_SERVER_REQUESTS {
                        return Err(Failure::Abandoned(self.failed(
                            phase,
                            format!(
                                "the server sent more than {MAX_SERVER_REQUESTS} requests \
                                     during one request of this client"
                            ),
                        )));
                    }
                    self.answer(id, method).await.map_err(|quiet| {
                        Failure::Refused(self.quiet_failure(
                            phase,
                            "the answer to a request of the server",
                            quiet,
                        ))
                    })?;
                } else {
                    // A notification, or a reply to another id: never delivered and never
                    // logged; it counts against the bytes one reply may wait behind.
                    skipped = skipped.saturating_add(data.len() as u64);
                    if skipped > crate::MAX_MSG_BYTES {
                        return Err(self.refused(
                            phase,
                            format!(
                                "the server sent {skipped} bytes of other messages without \
                                     answering"
                            ),
                        ));
                    }
                }
            }
        }
    }

    /// Answer a request the server sent on a stream: `ping` with an empty
    /// result, anything else (sampling, elicitation, roots…) with `-32601`.
    async fn answer(&self, id: &Value, method: &str) -> Result<(), Quiet> {
        let reply = if method == "ping" {
            json!({ "jsonrpc": "2.0", "id": id, "result": {} })
        } else {
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": "Method not found" },
            })
        };
        self.send_quiet(&reply).await
    }

    /// Tell the server to cancel request `id` (best effort, bounded: a
    /// disconnection alone is no cancellation, and a cancel it does not take
    /// leaves the session as it is).
    async fn cancel(&self, id: u64, reason: &str) {
        let message = json!({
            "jsonrpc": "2.0",
            "method": "notifications/cancelled",
            "params": { "requestId": id, "reason": reason },
        });
        let _ = self.send_quiet(&message).await;
    }

    /// POST a notification or an answer, bounded by [`NOTIFY_TIMEOUT`]; any
    /// `2xx` (`202 Accepted` expected) takes it. Only the status is read: the
    /// body of such a reply carries nothing this client needs, so it is
    /// dropped unread, never read up to the response bound.
    async fn send_quiet(&self, message: &Value) -> Result<(), Quiet> {
        let mut request = self.message_request(message);
        request.timeout = Some(NOTIFY_TIMEOUT);
        let (status, mut headers) = status_only(&self.http, request)
            .await
            .map_err(Quiet::Failed)?;
        if (200..300).contains(&status) {
            return Ok(());
        }
        let echo = self.echo();
        for value in headers.values_mut() {
            self.mask_text(echo.as_ref(), value);
        }
        Err(Quiet::Status(status, challenge_scheme(&headers)))
    }

    /// A notification or an answer `what` names, not taken, as the error of
    /// `phase`: a `401` or `403` is the authorization refusal it is (never
    /// transient), a network-boundary refusal keeps the fetch's code, and
    /// any other failure is coded as its phase's are.
    fn quiet_failure(&self, phase: Phase, what: &str, quiet: Quiet) -> PinError {
        match quiet {
            Quiet::Status(status @ (401 | 403), scheme) => PinError::Unauthorized {
                server: self.server.clone(),
                status,
                scheme,
                sent: self.sent(),
            },
            Quiet::Status(status, _) => {
                self.failed(phase, format!("{what} was answered HTTP {status}"))
            }
            Quiet::Failed(err) => net_refusal(&self.server, &err)
                .unwrap_or_else(|| self.failed(phase, format!("{what} did not complete: {err}"))),
        }
    }

    /// The one POST shape of a JSON-RPC message (no redirect followed).
    fn message_request(&self, message: &Value) -> HttpRequest {
        let mut request = HttpRequest::post(self.endpoint.as_str());
        request.follow_redirects = false;
        self.connection_parts(&mut request);
        request.headers.insert(
            "Accept".to_owned(),
            "application/json, text/event-stream".to_owned(),
        );
        request
            .headers
            .insert("Content-Type".to_owned(), "application/json".to_owned());
        self.session_headers(&mut request.headers);
        request.body = Some(Bytes::from(serde_json::to_vec(message).unwrap_or_default()));
        request
    }

    /// A bound session's credential and the connection's literal headers, on
    /// every request (ADR-158 §4): the credential rides its own field, which
    /// `nika-http` attaches on a hop to the connection's origin only, never
    /// the header map.
    fn connection_parts(&self, request: &mut HttpRequest) {
        if let Some(bound) = &self.connection {
            request.credential = Some(bound.call.credential().clone());
            for (name, value) in bound.call.headers() {
                request.headers.insert(name.clone(), value.clone());
            }
        }
    }

    /// The revision and the session id, once `initialize` settled them.
    fn session_headers(&self, headers: &mut BTreeMap<String, String>) {
        if self.negotiated {
            headers.insert(
                "MCP-Protocol-Version".to_owned(),
                CLIENT_PROTOCOL_VERSION.to_owned(),
            );
        }
        if let Some(id) = &self.session_id {
            headers.insert("Mcp-Session-Id".to_owned(), id.clone());
        }
    }

    /// End the server's session: `DELETE` with its id, once, bounded by
    /// [`CLOSE_TIMEOUT`]. A `405` (the server keeps no session to end) or any
    /// failure is fine. A session the server never gave is not ended.
    pub(super) async fn close(self) {
        if self.session_id.is_none() {
            return;
        }
        let mut request = HttpRequest::post(self.endpoint.as_str());
        request.method = HttpMethod::Delete;
        request.follow_redirects = false;
        request.timeout = Some(CLOSE_TIMEOUT);
        self.connection_parts(&mut request);
        self.session_headers(&mut request.headers);
        let _ = tokio::time::timeout(CLOSE_TIMEOUT, status_only(&self.http, request)).await;
    }
}

/// Send `request` and keep only its status and its headers: the answer's
/// body is dropped unread, which closes its stream.
async fn status_only<H: HttpPostDyn>(
    http: &H,
    request: HttpRequest,
) -> Result<(u16, BTreeMap<String, String>), HttpError> {
    let response = http.send_streaming(request).await?;
    let (status, headers) = (response.status, response.headers.clone());
    drop(response);
    Ok((status, headers))
}

/// A network-boundary refusal of `nika-http`, coded as a fetch's (the same
/// errors, the same codes as `nika:fetch`): a host outside the declared
/// boundary or a redirect that would resend a secret is NIKA-SEC-004, the
/// SSRF floor NIKA-SEC-005, a connection's request off its origin
/// NIKA-SEC-017, a header the transport keeps NIKA-SEC-018. Each is refused
/// before any contact and is never transient. `None` for any other failure.
pub(super) fn net_refusal(server: &str, err: &HttpError) -> Option<PinError> {
    let (code, why) = match err {
        HttpError::HostNotAllowed { host } => (
            "NIKA-SEC-004",
            format!(
                "`{}` is outside the declared net.http boundary",
                shown(host)
            ),
        ),
        HttpError::SsrfBlocked { url } => (
            "NIKA-SEC-005",
            match err.blocked_scheme() {
                Some(scheme) => format!(
                    "`{}` has the scheme `{}`, not `http` or `https`",
                    shown(url),
                    shown(scheme)
                ),
                None => format!(
                    "`{}` resolves to a loopback, private, link-local or metadata address (the \
                     SSRF floor)",
                    shown(url)
                ),
            },
        ),
        HttpError::ConnectionLeftOrigin { .. } => (
            "NIKA-SEC-017",
            "a connection's request would leave its origin".to_owned(),
        ),
        HttpError::ConnectionKeptHeader { header } => (
            "NIKA-SEC-018",
            format!(
                "`{}` is a header the transport keeps for itself",
                shown(header)
            ),
        ),
        HttpError::RedirectWouldCarrySecret { .. } => (
            "NIKA-SEC-004",
            "a redirect would resend a secret to another origin".to_owned(),
        ),
        _ => return None,
    };
    Some(PinError::NetRefused {
        server: server.to_owned(),
        code,
        why,
    })
}

/// The authentication scheme a `401` or `403` challenge names (`Bearer`,
/// `Basic`…): the first word of `WWW-Authenticate`, kept only when it is an
/// HTTP token of at most 32 characters. Its parameters, a URL among them,
/// are never kept, so no URL the answer names is printed.
fn challenge_scheme(headers: &BTreeMap<String, String>) -> Option<String> {
    let value = headers.get("www-authenticate")?;
    let scheme = value
        .trim_start()
        .split(|c: char| c.is_whitespace() || c == ',')
        .next()?;
    let token = !scheme.is_empty()
        && scheme.len() <= 32
        && (scheme.bytes()).all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b));
    token.then(|| scheme.to_owned())
}

/// The JSON-RPC error a server answered a call with, as a model, an event and
/// a trace read it: its JSON, cut at [`ERROR_TEXT_CHARS`] characters, every
/// control and invisible character shown as U+FFFD, so the server's words
/// can neither flood the model's context nor steer a terminal.
fn error_text(error: &Value) -> String {
    let text = error.to_string();
    let mut kept: String = text.chars().take(ERROR_TEXT_CHARS).collect();
    if kept.len() < text.len() {
        kept.push('…');
    }
    shown(&kept)
}

/// Whether `message` is the response to request `want` (a message that
/// carries a `method` is the server's own request, whatever its id).
fn is_reply_to(message: &Value, want: u64) -> bool {
    message.get("method").is_none() && message.get("id").and_then(Value::as_u64) == Some(want)
}

/// The media type of `Content-Type`, lowercased, its parameters dropped.
fn media_type(headers: &BTreeMap<String, String>) -> Option<String> {
    let value = headers.get("content-type")?;
    let kind = value
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    (!kind.is_empty()).then_some(kind)
}

/// Whether a refused request may have left the machine: only the refusals
/// `nika-http` makes before any contact (the SSRF floor, the declared
/// boundary, a connection's own rules, an unsupported method) prove it did
/// not. A refused connection is counted as sent too: never sending a call
/// twice outranks a retry.
fn left_the_machine(err: &HttpError) -> bool {
    !matches!(
        err,
        HttpError::SsrfBlocked { .. }
            | HttpError::HostNotAllowed { .. }
            | HttpError::ConnectionLeftOrigin { .. }
            | HttpError::ConnectionKeptHeader { .. }
            | HttpError::RedirectWouldCarrySecret { .. }
            | HttpError::Unsupported { .. }
    )
}

/// The `initialize` refusal of a server that answers `400`, `404` or `405`:
/// the revisions it names when its error lists them, else the legacy
/// transport this client never probes for.
fn initialize_refusal(status: u16, body: &[u8]) -> String {
    let reply = serde_json::from_slice::<Value>(body).ok();
    let error = reply.as_ref().and_then(|reply| reply.get("error"));
    refused_initialize(&format!("with HTTP {status}"), error)
}

/// The words of an `initialize` refused `how` (with an HTTP status, or a
/// JSON-RPC error over a `200`): the revisions the server's `error` names
/// when it lists them, else that error, else the legacy transport this
/// client never probes for.
fn refused_initialize(how: &str, error: Option<&Value>) -> String {
    let supported: Vec<String> = (error.and_then(|error| error.pointer("/data/supported")))
        .and_then(Value::as_array)
        .map(|listed| listed.iter().take(8).map(bounded).collect())
        .unwrap_or_default();
    match error {
        _ if !supported.is_empty() => format!(
            "the server refused `initialize` {how}: it supports protocol revisions {}, and this \
             client asked for {CLIENT_PROTOCOL_VERSION} and speaks no other",
            supported.join(", ")
        ),
        Some(error) => format!("the server refused `initialize` {how}: {}", bounded(error)),
        None => format!(
            "the server refused `initialize` {how}: no MCP endpoint at protocol revision \
             {CLIENT_PROTOCOL_VERSION} answers at this URL (a server that offers only the \
             deprecated HTTP+SSE transport answers so; it is not supported)"
        ),
    }
}

/// The next chunk of an answer's body, `None` at its end.
async fn next_chunk(body: &mut Body) -> Option<Result<Bytes, HttpError>> {
    std::future::poll_fn(|cx| body.as_mut().poll_next(cx)).await
}

/// A whole body, at most `cap` bytes.
async fn read_body(body: &mut Body, cap: u64) -> Result<Vec<u8>, Unread> {
    let mut bytes = Vec::new();
    while let Some(chunk) = next_chunk(body).await {
        let chunk = chunk.map_err(Unread::Broke)?;
        if (bytes.len() as u64).saturating_add(chunk.len() as u64) > cap {
            return Err(Unread::TooLarge);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// Resolves once `stop` is cancelled, looking every [`STOP_POLL`]; never
/// without one.
async fn stopped(stop: Option<&CancelCtx>) {
    let Some(stop) = stop else {
        return std::future::pending().await;
    };
    while !stop.is_cancelled() {
        tokio::time::sleep(STOP_POLL).await;
    }
}
