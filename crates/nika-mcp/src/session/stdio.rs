// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The stdio pair: [`StdioConnector`] spawns one confined MCP server process
//! and [`StdioSession`] speaks to it on one persistent bidirectional pipe
//! (spawn through the OS sandbox · scrubbed environment · handshake ·
//! bounded request/reply · SIGKILL on drop, INV-011).
//!
//! It is the deliberate second subprocess-spawn site in the engine (the
//! first is `nika-exec-runner`, the shell effect): an MCP stdio session is a
//! persistent pipe, a shape the one-shot `ShellRunDyn` seam cannot express
//! — and the async process seam is unavailable to this crate by dependency
//! law, so std threads drain the child's pipes and every reply wait carries
//! a timeout. The child's stderr is NOT discarded: a bounded tail rides
//! every transport failure (#1376).

use std::collections::{BTreeSet, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
// The `std::process` / `std::thread` exemption below is deliberate and
// scoped: see the module doc — a persistent pipe, tokio unavailable here.
#[allow(clippy::disallowed_types)]
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

use nika_exec_runner::{EgressProxy, proxy_env, stderr_journal_for};
use nika_kernel::CancelCtx;
use nika_kernel::command_sandbox::CommandSandbox;
use nika_kernel::process::{NetPolicy, ShellCommand};
use nika_kernel::tool_executor::StopOutcome;
use nika_runtime::guard_ledger::GuardHome;
use nika_runtime::sandbox_select::{SandboxPolicy, SandboxPolicyParseError};
use serde_json::{Value, json};

use super::{
    CLIENT_PROTOCOL_VERSION, CallOutcome, DEFAULT_CALL_TIMEOUT, DEFAULT_TIMEOUT, McpConnectDyn,
    McpSessionDyn, STOP_POLL, list_params, paged_tools_list,
};
use crate::client::McpServerConfig;
use crate::pin::{McpToolDef, PinError};

/// How much of the child's stderr the session keeps (the tail) for the
/// transport error — enough for a launcher's last complaint, never a log.
const STDERR_TAIL_BYTES: usize = 4096;

/// The most bytes of lines the reader thread holds ahead of a reply wait:
/// eight at the line ceiling. A server writes whenever it likes and nothing
/// reads its lines between two calls, so past this the session ends instead
/// of keeping them. A wait skips one line's worth at most, so more than this
/// is never read anyway, but for the late replies of stopped calls.
const MAX_AHEAD_BYTES: u64 = 8 * crate::MAX_MSG_BYTES;

/// What one held line costs beside its bytes, so that empty ones count too.
const LINE_COST: u64 = 64;

/// How many stopped calls a session remembers, so that their late replies
/// are dropped without counting against a later wait's byte budget.
const ABANDONED_KEPT: usize = 64;

/// The production connector: every server spawns CONFINED by the platform
/// sandbox ([`crate::sandbox::platform_sandbox`]) anchored at the project
/// dir (the `.nika/` convention's root), with the scrubbed environment —
/// or, on a host with no backend, only under the `NIKA_SANDBOX=off` waiver.
pub struct StdioConnector {
    /// The OS-confinement backend — ALWAYS present: there is no unsandboxed
    /// construction, so the unconfined fallback cannot exist as an accident
    /// (the deliberate `NoopSandbox` case is named loudly by the note).
    sandbox: Arc<dyn CommandSandbox>,
    /// The `NIKA_SANDBOX` policy, read once here (the exec composition's
    /// parser) and judged at every spawn; a mistyped value refuses them all.
    policy: Result<SandboxPolicy, SandboxPolicyParseError>,
    /// Whether `sandbox` is the engine's own selection
    /// ([`crate::sandbox::platform_sandbox`]): only then may its name claim a
    /// jail with no network at all ([`McpConnectDyn::jails_offline`]). A
    /// backend injected through [`Self::with_sandbox`] clears it, whatever it
    /// calls itself.
    engine_selected: bool,
    project_dir: PathBuf,
    /// The operator's home its project folder is judged against (NIKA-MCP-005), as the door
    /// that runs it passed it ([`Self::with_guard_home`]); `None` judges nothing there.
    home: Option<GuardHome>,
    timeout: Duration,
    call_timeout: Duration,
}

impl StdioConnector {
    /// A connector anchored at `project_dir`, under the platform sandbox and
    /// the `NIKA_SANDBOX` policy of the process environment.
    #[must_use]
    pub fn new(project_dir: impl Into<PathBuf>) -> Self {
        Self {
            sandbox: crate::sandbox::platform_sandbox(),
            policy: nika_runtime::sandbox_select::sandbox_policy_from_env(),
            engine_selected: true,
            project_dir: project_dir.into(),
            home: None,
            timeout: DEFAULT_TIMEOUT,
            call_timeout: DEFAULT_CALL_TIMEOUT,
        }
    }

    /// Judge the project folder against the operator's `home` before any server starts: a
    /// project folder that holds the engine's own folder (`~/.nika`, at each of its places:
    /// [`GuardHome::engine_places`]) or sits inside it starts none (NIKA-MCP-005). A door that
    /// runs servers for an operator passes the home it runs under; `None` judges nothing there.
    #[must_use]
    pub fn with_guard_home(mut self, home: Option<GuardHome>) -> Self {
        self.home = home;
        self
    }

    /// Anchor the filesystem boundary at `project_dir` instead, keeping every
    /// setting made before (backend, policy, home, timeouts).
    #[must_use]
    pub(crate) fn with_project_dir(mut self, project_dir: impl Into<PathBuf>) -> Self {
        self.project_dir = project_dir.into();
        self
    }

    /// Override the confinement backend (tests · a wiring layer carrying
    /// its own `CommandSandbox`). The engine did not select it, so no server
    /// this connector starts reads local (spec 02 §The cost of an MCP call),
    /// whatever the backend calls itself.
    #[must_use]
    pub fn with_sandbox(mut self, sandbox: Arc<dyn CommandSandbox>) -> Self {
        self.sandbox = sandbox;
        self.engine_selected = false;
        self
    }

    /// Stand `sandbox` in for the engine's own selection, so an in-crate test
    /// judges what a selected backend's name may claim.
    #[cfg(test)]
    pub(crate) fn with_selected_sandbox(mut self, sandbox: Arc<dyn CommandSandbox>) -> Self {
        self.sandbox = sandbox;
        self.engine_selected = true;
        self
    }

    /// Override the sandbox policy (tests · a wiring layer that already
    /// read the knob) — the environment is not read again.
    #[must_use]
    pub fn with_sandbox_policy(mut self, policy: SandboxPolicy) -> Self {
        self.policy = Ok(policy);
        self
    }

    /// Inject a raw policy read (the parser's verdict on a set value), so a
    /// hermetic test drives the mistyped-knob refusal without the env.
    #[cfg(test)]
    pub(crate) fn with_policy_read(
        mut self,
        read: Result<SandboxPolicy, SandboxPolicyParseError>,
    ) -> Self {
        self.policy = read;
        self
    }

    /// Override the handshake / `tools/list` reply ceiling.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Override the `tools/call` reply ceiling.
    #[must_use]
    pub fn with_call_timeout(mut self, timeout: Duration) -> Self {
        self.call_timeout = timeout;
        self
    }

    /// The one-line sandbox mode note — `sandboxed (seatbelt · net deny)`
    /// style — for `config`'s network arm (see [`crate::sandbox`]).
    #[must_use]
    pub fn sandbox_note(&self, config: &McpServerConfig) -> String {
        crate::sandbox::sandbox_note(self.sandbox.backend(), &config.network)
    }
}

impl McpConnectDyn for StdioConnector {
    /// Only a backend the engine selected itself and holds on its offline
    /// list (`landlock`, whose bubblewrap jail unshares every namespace)
    /// leaves a denied server no network at all: the seatbelt keeps
    /// loopback, the `noop` one starts a server only under the waiver,
    /// unconfined, and an injected backend is not trusted to, whatever it
    /// calls itself. A mistyped policy starts none.
    fn jails_offline(&self) -> bool {
        self.engine_selected
            && crate::sandbox::OFFLINE_JAIL_BACKENDS.contains(&self.sandbox.backend())
            && self.policy.is_ok()
    }

    fn connect(&self, config: &McpServerConfig) -> Result<Box<dyn McpSessionDyn>, PinError> {
        let policy = self
            .policy
            .clone()
            .map_err(|error| PinError::SandboxPolicyInvalid {
                server: config.name.clone(),
                error,
            })?;
        // A project folder that reaches `~/.nika` starts no server (NIKA-MCP-005), whatever
        // backend or waiver the policy finds.
        crate::sandbox::refuse_home_root(&config.name, &self.project_dir, self.home.as_ref())?;
        // The state folder of every root the engine keeps a record for stays out of the jail; a
        // listing that cannot be read whole starts no server.
        let denied = crate::sandbox::recorded_state_folders(&config.name, self.home.as_ref())?;
        let session = StdioSession::open_denying(
            config,
            &self.sandbox,
            (policy, &self.project_dir, &denied),
            self.timeout,
            self.call_timeout,
        )?;
        Ok(Box::new(session))
    }
}

/// What the stdout reader thread yields per line (or why it stopped).
enum Line {
    Text(String),
    Failed(String),
    Eof,
}

/// The lines the reader thread holds ahead of a reply wait, and what they
/// cost, counted by [`pump_lines`] as it reads them.
struct Ahead {
    rx: mpsc::Receiver<Line>,
    held: Arc<AtomicU64>,
}

impl Ahead {
    /// The next line, waited for at most `wait`.
    fn next(&self, wait: Duration) -> Result<Line, mpsc::RecvTimeoutError> {
        let line = self.rx.recv_timeout(wait)?;
        if let Line::Text(text) = &line {
            self.held.fetch_sub(line_cost(text), Ordering::SeqCst);
        }
        Ok(line)
    }
}

/// What holding `text` costs.
fn line_cost(text: &str) -> u64 {
    u64::try_from(text.len())
        .unwrap_or(u64::MAX)
        .saturating_add(LINE_COST)
}

/// Why a reply wait ended without its reply.
enum Unanswered {
    /// The pipe failed: unreadable, closed, or too many bytes of other
    /// messages.
    Failed(PinError),
    /// The deadline (this long) passed: the server was told to cancel.
    TimedOut(Duration),
    /// The run stopped waiting: the server was told to cancel, and the pipe
    /// is still healthy.
    Stopped,
    /// The run stopped waiting before the request was written: nothing was
    /// sent.
    NotSent,
}

/// The INV-011 guard for a std child (std's `Command` has no
/// `kill_on_drop` — that is a tokio method): dropping the session SIGKILLs
/// the server and reaps it, so a failed handshake, a drift refusal or a
/// finished run never leaks a running subprocess. The server's loopback
/// egress proxy, when its `network` is an allowlist, rides along and
/// stops only once the child is killed and reaped.
#[allow(clippy::disallowed_types)] // see the import-site exemption note
struct KillOnDrop(Child, Option<EgressProxy>);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill(); // SIGKILL · idempotent on an already-dead child
        let _ = self.0.wait(); // reap the zombie
        drop(self.1.take()); // then its egress proxy stops listening
    }
}

/// The bounded stderr tail — shared with the drain thread.
type StderrTail = Arc<Mutex<VecDeque<u8>>>;

/// One live, confined server: the pipe, the reader, the id counter.
pub struct StdioSession {
    server: String,
    child: KillOnDrop,
    ahead: Ahead,
    stderr: StderrTail,
    /// The confinement receipt (`sandboxed (seatbelt · net deny)`) — named
    /// in every transport failure so a sandbox kill is never a mystery.
    confinement: String,
    /// The receipt again, ONLY when the backend is the deliberate `noop`
    /// (the server runs unconfined) — what a run must say out loud.
    unconfined: Option<String>,
    next_id: u64,
    /// The ids of the calls the run stopped waiting for, whose late replies
    /// may still come (at most [`ABANDONED_KEPT`]).
    abandoned: BTreeSet<u64>,
    timeout: Duration,
    call_timeout: Duration,
}

impl StdioSession {
    /// Spawn `config` under `sandbox` anchored at `project_dir`, then
    /// handshake. With no backend, `policy` must be the `off` waiver, else
    /// NO process starts ([`PinError::SandboxRequired`]); a confine refusal
    /// starts none either ([`PinError::Sandbox`]); a handshake failure
    /// carries the child's stderr tail and names the confinement
    /// ([`PinError::Transport`]).
    ///
    /// # Errors
    ///
    /// [`PinError::Unsupported`] for a `url` entry ·
    /// [`PinError::SandboxRequired`] · [`PinError::Sandbox`] ·
    /// [`PinError::Transport`].
    pub fn open(
        config: &McpServerConfig,
        sandbox: &Arc<dyn CommandSandbox>,
        policy: SandboxPolicy,
        project_dir: &Path,
        timeout: Duration,
        call_timeout: Duration,
    ) -> Result<Self, PinError> {
        let jail = (policy, project_dir, &[][..]);
        Self::open_denying(config, sandbox, jail, timeout, call_timeout)
    }

    /// [`Self::open`], the jail also leaving out each of `denied` (the state folder of every
    /// project root the engine keeps a record for, spec 10 §The state folder).
    ///
    /// # Errors
    ///
    /// As [`Self::open`].
    pub fn open_denying(
        config: &McpServerConfig,
        sandbox: &Arc<dyn CommandSandbox>,
        (policy, project_dir, denied): (SandboxPolicy, &Path, &[String]),
        timeout: Duration,
        call_timeout: Duration,
    ) -> Result<Self, PinError> {
        let confinement = crate::sandbox::sandbox_note(sandbox.backend(), &config.network);
        let unconfined = (sandbox.backend() == "noop").then(|| confinement.clone());
        let (child, ahead, stderr) = spawn(config, sandbox, (policy, project_dir), denied)?;
        let mut session = Self {
            server: config.name.clone(),
            child,
            ahead,
            stderr,
            confinement,
            unconfined,
            next_id: 0,
            abandoned: BTreeSet::new(),
            timeout,
            call_timeout,
        };
        session
            .handshake()
            .map_err(|err| session.explain_death(err))?;
        Ok(session)
    }

    /// `initialize` → `notifications/initialized` (the MCP lifecycle MUST).
    fn handshake(&mut self) -> Result<(), PinError> {
        let params = json!({
            "protocolVersion": CLIENT_PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": { "name": "nika", "version": env!("CARGO_PKG_VERSION") },
        });
        self.request("initialize", &params, self.timeout, None)
            .map_err(|why| self.unanswered(why))?
            .map_err(|error| self.transport(format!("the server refused `initialize`: {error}")))?;
        self.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
    }

    /// A transport failure after a successful spawn: attach the child's
    /// stderr tail and name the confinement — the launcher-died-under-the-
    /// sandbox class (#1376) reads its own cause instead of a bare EOF.
    fn explain_death(&self, err: PinError) -> PinError {
        let PinError::Transport { server, why } = err else {
            return err;
        };
        let mut why = format!("{why}\n  the server ran {}", self.confinement);
        match self.stderr_tail() {
            Some(tail) => {
                why.push_str("\n  its stderr said: ");
                why.push_str(&tail);
            }
            None => why.push_str(" · its stderr was silent"),
        }
        why.push_str(
            "\n  a launcher that resolves or installs outside the project tree (`npx -y …` · a global \
             cache) dies confined: install the server inside the project and point `command` \
             at what the tree contains",
        );
        PinError::Transport { server, why }
    }

    /// The child's stderr tail so far ([`told`]).
    fn stderr_tail(&self) -> Option<String> {
        let mut buf = self.stderr.lock().unwrap_or_else(PoisonError::into_inner);
        told(buf.make_contiguous())
    }

    fn transport(&self, why: String) -> PinError {
        PinError::Transport {
            server: self.server.clone(),
            why,
        }
    }

    /// Write one JSON-RPC message (one compact line · flushed).
    fn send(&mut self, msg: &Value) -> Result<(), PinError> {
        let line = serde_json::to_string(msg).unwrap_or_default();
        let Some(stdin) = self.child.0.stdin.as_mut() else {
            return Err(self.transport("the child's stdin was not piped".to_owned()));
        };
        if let Err(e) = writeln!(stdin, "{line}").and_then(|()| stdin.flush()) {
            return Err(self.transport(format!("cannot write to the server: {e}")));
        }
        Ok(())
    }

    /// Wait for the reply carrying `want_id`, skipping notifications, the
    /// server's own requests and stray ids. Bounded by ONE deadline for the
    /// whole wait and by the bytes it skips (the line ceiling, the budget one
    /// reply has), never by a count of messages: a server that logs forty
    /// lines before answering is answered. The late reply to a call the run
    /// stopped waiting for is dropped without counting against that budget.
    /// A received reply wins over a stop: the stop is honoured only once the
    /// pipe stayed idle for a [`STOP_POLL`].
    fn await_reply(
        &mut self,
        want_id: u64,
        timeout: Duration,
        stop: Option<&CancelCtx>,
    ) -> Result<Value, Unanswered> {
        // An unrepresentable deadline waits without one, as `recv_timeout`
        // itself does.
        let deadline = Instant::now().checked_add(timeout);
        let mut skipped: u64 = 0;
        loop {
            let left = deadline.map_or(Duration::MAX, |at| {
                at.saturating_duration_since(Instant::now())
            });
            let wait = if stop.is_some() {
                left.min(STOP_POLL)
            } else {
                left
            };
            match self.ahead.next(wait) {
                Ok(Line::Text(text)) => {
                    let msg: Value = serde_json::from_str(&text).map_err(|e| {
                        Unanswered::Failed(self.transport(format!("a reply is not JSON: {e}")))
                    })?;
                    // A reply carries no `method`: a server's own request (a
                    // `ping`) numbers its id in its own space.
                    let reply_id = msg
                        .get("method")
                        .is_none()
                        .then(|| msg.get("id").and_then(Value::as_u64))
                        .flatten();
                    if reply_id == Some(want_id) {
                        return Ok(msg);
                    }
                    if reply_id.is_some_and(|id| self.abandoned.remove(&id)) {
                        continue;
                    }
                    skipped = skipped.saturating_add(u64::try_from(text.len()).unwrap_or(u64::MAX));
                    if skipped > crate::MAX_MSG_BYTES {
                        return Err(Unanswered::Failed(self.transport(format!(
                            "the server sent {skipped} bytes of other messages without answering \
                             the request"
                        ))));
                    }
                }
                Ok(Line::Failed(why)) => return Err(Unanswered::Failed(self.transport(why))),
                Ok(Line::Eof) => {
                    return Err(Unanswered::Failed(self.transport(
                        "the server closed the pipe before answering".to_owned(),
                    )));
                }
                // Nothing arrived for a whole slice: only now may a stop win.
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if stop.is_some_and(CancelCtx::is_cancelled) {
                        return Err(Unanswered::Stopped);
                    }
                    if wait >= left {
                        return Err(Unanswered::TimedOut(timeout));
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(Unanswered::Failed(self.transport(
                        "the server's reader stopped before an answer".to_owned(),
                    )));
                }
            }
        }
    }

    /// One request → `Ok(result)` or `Err(error)` (the JSON-RPC error
    /// object), or why it went unanswered. With a `stop`, the request is
    /// written only through [`CancelCtx::begin`]: stopped before, it is never
    /// sent. A request that times out or that the run stopped waiting for is
    /// cancelled (`notifications/cancelled` with its id, the spec's
    /// cancellation), so the server stops acting on it; a stopped request
    /// whose cancel cannot be written leaves a dead pipe, a transport
    /// failure. `initialize` is never cancelled, as the spec requires.
    fn request(
        &mut self,
        method: &str,
        params: &Value,
        timeout: Duration,
        stop: Option<&CancelCtx>,
    ) -> Result<Result<Value, Value>, Unanswered> {
        if stop.is_some_and(|stop| !stop.begin()) {
            return Err(Unanswered::NotSent);
        }
        self.next_id += 1;
        let id = self.next_id;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .map_err(Unanswered::Failed)?;
        let reply = match self.await_reply(id, timeout, stop) {
            Ok(reply) => reply,
            Err(why @ (Unanswered::Failed(_) | Unanswered::NotSent)) => return Err(why),
            Err(why) => {
                if method != "initialize" {
                    let stopped = matches!(why, Unanswered::Stopped);
                    let reason = if stopped {
                        "the run stopped waiting for it".to_owned()
                    } else {
                        format!("no reply within {}s", timeout.as_secs())
                    };
                    let cancel = self.send(&json!({
                        "jsonrpc": "2.0",
                        "method": "notifications/cancelled",
                        "params": { "requestId": id, "reason": reason },
                    }));
                    if stopped {
                        // The session outlives a stop only when the server
                        // was told; a timed-out session closes anyway.
                        cancel.map_err(Unanswered::Failed)?;
                        self.abandon(id);
                    }
                }
                return Err(why);
            }
        };
        if let Some(error) = reply.get("error") {
            return Ok(Err(error.clone()));
        }
        Ok(Ok(reply.get("result").cloned().unwrap_or(Value::Null)))
    }

    /// Remember a call the run stopped waiting for, so its late reply is
    /// dropped without counting against a later wait; the oldest is
    /// forgotten past [`ABANDONED_KEPT`].
    fn abandon(&mut self, id: u64) {
        self.abandoned.insert(id);
        if self.abandoned.len() > ABANDONED_KEPT {
            let _ = self.abandoned.pop_first();
        }
    }

    /// A request that went unanswered, as the transport failure it is.
    fn unanswered(&self, why: Unanswered) -> PinError {
        match why {
            Unanswered::Failed(err) => err,
            Unanswered::TimedOut(timeout) => {
                self.transport(format!("no reply within {}s", timeout.as_secs()))
            }
            Unanswered::Stopped => self.transport("the run stopped waiting for a reply".to_owned()),
            Unanswered::NotSent => {
                self.transport("the run stopped waiting before the request was sent".to_owned())
            }
        }
    }

    /// One `tools/call`, watching `stop` when there is one.
    fn call_tool(
        &mut self,
        tool: &str,
        arguments: &Value,
        stop: Option<&CancelCtx>,
    ) -> Result<CallOutcome, PinError> {
        let params = json!({ "name": tool, "arguments": arguments });
        match self.request("tools/call", &params, self.call_timeout, stop) {
            Ok(Ok(result)) => Ok(CallOutcome::from_result(&result)),
            // A JSON-RPC error on tools/call is the TOOL's failure voice
            // (an unknown name · invalid params) — the model sees it.
            Ok(Err(error)) => Ok(CallOutcome::new(
                format!("the server refused `tools/call` for `{tool}`: {error}"),
                None,
                true,
            )),
            // The run stopped waiting: the server was told to cancel, and the
            // healthy pipe is kept for the next call.
            Err(Unanswered::Stopped) => Ok(CallOutcome::stopped(
                format!("the run stopped waiting for `{tool}`: the server was told to cancel it"),
                StopOutcome::Unknown,
            )),
            Err(Unanswered::NotSent) => Ok(CallOutcome::stopped(
                format!("the run stopped waiting for `{tool}` before it was sent"),
                StopOutcome::NotSent,
            )),
            Err(why) => Err(self.explain_death(self.unanswered(why))),
        }
    }
}

impl McpSessionDyn for StdioSession {
    fn tools_list(&mut self) -> Result<Vec<McpToolDef>, PinError> {
        let server = self.server.clone();
        let tools = paged_tools_list(&server, |cursor| {
            let params = list_params(cursor);
            let timeout = self.timeout;
            let reply = self
                .request("tools/list", &params, timeout, None)
                .map_err(|why| self.explain_death(self.unanswered(why)))?;
            reply.map_err(|error| {
                self.transport(format!("the server refused `tools/list`: {error}"))
            })
        })?;
        McpToolDef::from_list_value(&server, &tools)
    }

    fn tools_call(&mut self, tool: &str, arguments: &Value) -> Result<CallOutcome, PinError> {
        self.call_tool(tool, arguments, None)
    }

    fn tools_call_until(
        &mut self,
        tool: &str,
        arguments: &Value,
        stop: &CancelCtx,
    ) -> Result<CallOutcome, PinError> {
        self.call_tool(tool, arguments, Some(stop))
    }

    fn unconfined_note(&self) -> Option<String> {
        self.unconfined.clone()
    }
}

/// Spawn the child + the two drain threads — through the sandbox policy and
/// the OS sandbox FIRST (fail-closed): with no backend only the `off`
/// waiver starts a server ([`PinError::SandboxRequired`] otherwise, before
/// the egress proxy or the child), and the configured command is confined
/// to the derived boundary ([`McpServerConfig::sandbox_spec`]) — a confine
/// refusal is [`PinError::Sandbox`] with NO process started (never a silent
/// unconfined fallback).
#[allow(clippy::disallowed_types, clippy::disallowed_methods)] // import-site note: persistent pipe · tokio unavailable here
fn spawn(
    config: &McpServerConfig,
    sandbox: &Arc<dyn CommandSandbox>,
    (policy, project_dir): (SandboxPolicy, &Path),
    denied: &[String],
) -> Result<(KillOnDrop, Ahead, StderrTail), PinError> {
    let transport = |why: String| PinError::Transport {
        server: config.name.clone(),
        why,
    };
    if config.url.is_some() {
        return Err(PinError::Unsupported {
            server: config.name.clone(),
            why: "it is a remote server, which the stdio connector never starts: it is reached \
                  over Streamable HTTP (`nika mcp approve`, a run's MCP plane)"
                .to_owned(),
        });
    }
    let command = config
        .command
        .as_deref()
        .ok_or_else(|| transport("no `command` configured".to_owned()))?;
    // The sandbox policy (#889 · the exec verb's knob): no backend and no
    // waiver refuses here, before the egress proxy or the child starts.
    crate::sandbox::admit_spawn(&config.name, sandbox.backend(), policy)?;
    // OS confinement (ADR-095 Layer 6): the SAME seam the exec runner
    // uses — the confine transform is pure; a refusal is terminal.
    let mut inner = ShellCommand::new(command);
    inner.args.clone_from(&config.args);
    inner.cwd = Some(project_dir.to_path_buf());
    let mut spec = config.sandbox_spec(project_dir);
    for folder in denied {
        if !spec.fs_denied.contains(folder) {
            spec.fs_denied.push(folder.clone());
        }
    }
    let egress = start_egress(config, &mut spec.net)?;
    let confined = sandbox
        .confine(&spec, inner)
        .map_err(|e| PinError::Sandbox {
            server: config.name.clone(),
            why: e.to_string(),
        })?;
    let mut cmd = Command::new(&confined.program);
    cmd.args(&confined.args);
    apply_env_scrub(&mut cmd);
    if let Some(proxy) = &egress {
        // After the scrub: the boundary's env contract outranks any
        // ambient proxy value, and the child's only egress is the proxy.
        for (name, value) in proxy_env(proxy.port()) {
            cmd.env(name, value);
        }
    }
    if let Some(cwd) = &confined.cwd {
        cmd.current_dir(cwd);
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| transport(format!("cannot spawn `{command}`: {e}")))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| transport("the child's stdout was not piped".to_owned()))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| transport("the child's stderr was not piped".to_owned()))?;
    let (tx, rx) = mpsc::channel();
    let held = Arc::new(AtomicU64::new(0));
    let ahead = Ahead {
        rx,
        held: Arc::clone(&held),
    };
    std::thread::spawn(move || pump_lines(stdout, &tx, &held));
    let tail: StderrTail = Arc::new(Mutex::new(VecDeque::with_capacity(STDERR_TAIL_BYTES)));
    let sink = Arc::clone(&tail);
    std::thread::spawn(move || drain_tail(stderr, &sink));
    Ok((KillOnDrop(child, egress), ahead, tail))
}

/// The network allowlist's enforcement half (ADR-095 Layer 6 · the exec
/// arm's contract): a loopback egress proxy serves exactly the declared
/// hosts, and its port scopes the jail's outbound fence. Without it the
/// macOS profile admits loopback only and the server cannot even resolve
/// a name. Any other `network` value starts nothing. A proxy that cannot
/// start refuses the spawn — never an allowlisted server without its
/// proxy.
fn start_egress(
    config: &McpServerConfig,
    net: &mut NetPolicy,
) -> Result<Option<EgressProxy>, PinError> {
    let NetPolicy::Allowlist(allowlist) = net else {
        return Ok(None);
    };
    // A refused host is the security event the exec arm journals too: one
    // queued stderr line that names this server's allowlist (the server
    // itself sees a refused CONNECT `403` or SOCKS reply).
    let journal = stderr_journal_for(format!(
        "the `{}` MCP server's network allowlist",
        config.name
    ));
    let proxy =
        EgressProxy::start(allowlist.hosts.clone(), journal).map_err(|e| PinError::Sandbox {
            server: config.name.clone(),
            why: format!("the loopback egress proxy for the network allowlist did not start: {e}"),
        })?;
    allowlist.proxy_port = Some(proxy.port());
    Ok(Some(proxy))
}

/// Scrub the child's environment: `env_clear` drops EVERY ambient value the
/// engine holds (provider API keys, session tokens, the whole
/// env-var-injection class), then ONLY the curated names a server
/// legitimately needs are re-admitted — the runner floor
/// ([`nika_kernel::process::RUNNER_FLOOR_ENV_VARS`]) minus the
/// [`DANGEROUS_ENV_VARS`](nika_kernel::process::DANGEROUS_ENV_VARS)
/// floor, which wins even over those. MCP config values reach the server
/// via argv, never via ambient env inheritance.
#[allow(clippy::disallowed_types, clippy::disallowed_methods)] // import-site exemption note · reading the operator's ambient env to re-admit a curated subset to the child is the spawn site's duty, not a secret lookup
fn apply_env_scrub(cmd: &mut Command) {
    // ONE composition, shared with the exec runner (`compose_child_env`) —
    // the MCP stdio child gets the STRICTEST call: no passthrough grants,
    // no authored map, so only the floor minus the dangerous names
    // survives, which is what this crate's own module doc promises.
    let env = nika_kernel::process::compose_child_env(
        |name| std::env::var(name).ok(),
        &[],
        &std::collections::BTreeMap::new(),
    );
    cmd.env_clear();
    for (name, value) in env {
        cmd.env(name, value);
    }
}

/// Drain the child's stdout into the channel, one bounded line at a time
/// (the same 8 MiB ceiling as the server pump — a runaway line is a
/// transport failure, never an unbounded allocation). The sender is owned
/// by the reader thread and borrowed here so a disconnected client simply
/// ends the loop. `held` counts what waits in the channel: past
/// [`MAX_AHEAD_BYTES`] the reading stops, the pipe closes and the next wait
/// says why.
fn pump_lines(stdout: impl Read, tx: &mpsc::Sender<Line>, held: &AtomicU64) {
    let mut reader = BufReader::new(stdout);
    let mut buf: Vec<u8> = Vec::new();
    loop {
        buf.clear();
        let n = match (&mut reader)
            .take(crate::MAX_MSG_BYTES + 1)
            .read_until(b'\n', &mut buf)
        {
            Ok(0) => {
                let _ = tx.send(Line::Eof);
                return;
            }
            Ok(n) => n,
            Err(e) => {
                let _ = tx.send(Line::Failed(format!("cannot read the server: {e}")));
                return;
            }
        };
        if buf.last() != Some(&b'\n') && n as u64 > crate::MAX_MSG_BYTES {
            let _ = tx.send(Line::Failed(format!(
                "a reply exceeds the {}-byte line ceiling",
                crate::MAX_MSG_BYTES
            )));
            return;
        }
        while matches!(buf.last(), Some(b'\n' | b'\r')) {
            buf.pop();
        }
        match String::from_utf8(buf.clone()) {
            Ok(text) => {
                let cost = line_cost(&text);
                // Only this thread adds, so the room it finds is still there when it does.
                if held.load(Ordering::SeqCst).saturating_add(cost) > MAX_AHEAD_BYTES {
                    let _ = tx.send(Line::Failed(format!(
                        "the server wrote more than {MAX_AHEAD_BYTES} bytes that no request \
                         waited for"
                    )));
                    return;
                }
                held.fetch_add(cost, Ordering::SeqCst);
                if tx.send(Line::Text(text)).is_err() {
                    return; // the client went away — stop quietly
                }
            }
            Err(e) => {
                let _ = tx.send(Line::Failed(format!("a reply is not UTF-8: {e}")));
                return;
            }
        }
    }
}

/// The words of a stderr tail (lossy UTF-8 · whitespace-trimmed · newlines
/// folded), or `None` when it holds none. A full tail has lost its beginning:
/// an ellipsis stands there, right before its first whole character.
fn told(tail: &[u8]) -> Option<String> {
    let (cut, tail) = if tail.len() < STDERR_TAIL_BYTES {
        ("", tail)
    } else {
        let goes_on = |byte: &&u8| **byte & 0xC0 == 0x80;
        let broken = tail.iter().take(3).take_while(goes_on).count();
        ("…", &tail[broken..])
    };
    let text = String::from_utf8_lossy(tail);
    let folded: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    (!folded.is_empty()).then(|| format!("{cut}{}", folded.join(" ⏎ ")))
}

/// Drain the child's stderr into the bounded tail (the last
/// [`STDERR_TAIL_BYTES`] survive · older bytes fall off the front). Ends on
/// EOF or a read failure — the child dying is exactly when the tail is read.
fn drain_tail(stderr: impl Read, tail: &StderrTail) {
    let mut reader = stderr;
    let mut chunk = [0u8; 512];
    loop {
        let n = match reader.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        let mut buf = tail.lock().unwrap_or_else(PoisonError::into_inner);
        buf.extend(&chunk[..n]);
        while buf.len() > STDERR_TAIL_BYTES {
            buf.pop_front();
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests;
