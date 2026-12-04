// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! One remote session, in two halves (ADR-158 §3).
//!
//! The **I/O thread** owns the HTTP client, the session's protocol state
//! ([`Wire`]) and a current-thread executor, and runs one job at a time: one
//! request in flight per session, in the order the caller asked. The
//! **caller's half** ([`RemoteSession`], the [`McpSessionDyn`] the pin flow
//! and the plane hold) hands each job over a channel and waits for its
//! answer under the job's own deadline plus a slack: the I/O thread bounds
//! every exchange itself, so the slack only catches a thread that stopped.
//!
//! The client is any [`HttpPostDyn`] the caller injects (approve builds the
//! entry's own, bounded to its host; a run's composition passes its own,
//! bounded by the workflow's `permits.net.http`): the session only calls the
//! kernel seam's methods.
//!
//! Dropping the session closes the channel: the I/O thread ends the
//! server's session (`DELETE`, once, bounded), drops its executor on its own
//! thread, and ends. The drop waits for that end in short sleeps, at most
//! about 3 s; a thread still stuck past that is left to end on its own, so a
//! session is dropped from a plain thread, never inside an async executor.

use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use nika_kernel::CancelCtx;
use nika_kernel::http::HttpPostDyn;
use nika_kernel::tool_executor::StopOutcome;
use serde_json::{Value, json};
use tokio::runtime::Runtime;

use super::CLOSE_TIMEOUT;
use super::wire::Wire;
use crate::pin::{McpToolDef, PinError};
use crate::session::{CallOutcome, McpSessionDyn, list_params, paged_tools_list};

/// How long past a job's own deadline the caller waits for the I/O thread:
/// room for the cancel notification a stopped or timed-out request sends.
const IO_SLACK: Duration = Duration::from_secs(10);

/// How long past [`CLOSE_TIMEOUT`] a drop waits for the I/O thread to end.
const JOIN_SLACK: Duration = Duration::from_secs(1);

/// How often a drop looks whether the I/O thread ended.
const JOIN_POLL: Duration = Duration::from_millis(10);

/// One job for the I/O thread: it runs with the executor and the session's
/// protocol state, and answers through the channel it captured.
type Job<H> = Box<dyn FnOnce(&Runtime, &mut Wire<H>) + Send>;

/// The caller's half of one remote session over the HTTP client `H`.
pub(crate) struct RemoteSession<H: 'static> {
    server: String,
    /// The I/O thread's inbox; `None` once the session is dropped.
    jobs: Option<mpsc::Sender<Job<H>>>,
    worker: Option<JoinHandle<()>>,
    next_id: u64,
    timeout: Duration,
    call_timeout: Duration,
}

impl<H: HttpPostDyn + 'static> RemoteSession<H> {
    /// Start the I/O thread for `url` (already vetted) over `http`, then
    /// handshake (`initialize` at 2025-11-25 · `notifications/initialized`).
    /// `timeout` bounds the handshake and each `tools/list` page,
    /// `call_timeout` each `tools/call`.
    ///
    /// # Errors
    ///
    /// [`PinError::Unsupported`], before any thread starts or request is
    /// sent, when `http` does not guarantee one attempt per request (a
    /// protocol retry, a followed redirect): a request that has left is never
    /// sent again (ADR-158 §2) · [`PinError::RemoteTransport`] when the
    /// executor or the thread cannot start, or the handshake fails (an
    /// unreachable server, another revision, a redirect, a refused session
    /// id) · [`PinError::Unauthorized`] for a `401` or `403` ·
    /// [`PinError::NetRefused`] when the network boundary refuses the
    /// request.
    pub(crate) fn open(
        server: &str,
        url: &url::Url,
        connection: Option<String>,
        http: H,
        timeout: Duration,
        call_timeout: Duration,
    ) -> Result<Self, PinError> {
        if !http.supports_single_attempt() {
            return Err(PinError::Unsupported {
                server: server.to_owned(),
                why: "its HTTP client may send a request more than once (a protocol retry) or \
                      follow a redirect, and a remote MCP request is sent once, to one URL: build \
                      the client with retries off and no redirect followed"
                    .to_owned(),
            });
        }
        let transport = |why: String| PinError::RemoteTransport {
            server: server.to_owned(),
            why,
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|err| transport(format!("cannot start the session's executor: {err}")))?;
        let wire = Wire::new(server, url, connection, http);
        let (jobs, inbox) = mpsc::channel::<Job<H>>();
        let worker = std::thread::Builder::new()
            .name(format!("nika-mcp-remote-{server}"))
            .spawn(move || serve(runtime, wire, inbox))
            .map_err(|err| transport(format!("cannot start the session's I/O thread: {err}")))?;
        let mut session = Self {
            server: server.to_owned(),
            jobs: Some(jobs),
            worker: Some(worker),
            next_id: 0,
            timeout,
            call_timeout,
        };
        session.handshake()?;
        Ok(session)
    }

    fn transport(&self, why: String) -> PinError {
        PinError::RemoteTransport {
            server: self.server.clone(),
            why,
        }
    }

    /// The next request id (the session's own counter).
    fn take_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// Hand `work` to the I/O thread. `Err` when the thread never took it (the
    /// session is closed, or its thread is no longer running): nothing of
    /// `work` ran.
    fn hand<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Runtime, &mut Wire<H>) -> T + Send + 'static,
    ) -> Result<mpsc::Receiver<T>, PinError> {
        let stopped = || self.transport("the session's I/O thread is no longer running".to_owned());
        let Some(jobs) = &self.jobs else {
            return Err(stopped());
        };
        let (sender, receiver) = mpsc::channel();
        let job: Job<H> = Box::new(move |runtime: &Runtime, wire: &mut Wire<H>| {
            let _ = sender.send(work(runtime, wire));
        });
        jobs.send(job).map_err(|_| stopped())?;
        Ok(receiver)
    }

    /// Wait for the answer of a job the I/O thread took, at most `bound` plus
    /// [`IO_SLACK`]. A thread that stopped while it ran the job takes nothing
    /// more: the inbox is closed, so a later job is refused before it is
    /// handed over.
    fn answer<T>(&mut self, receiver: &mpsc::Receiver<T>, bound: Duration) -> Result<T, PinError> {
        let waited = bound.saturating_add(IO_SLACK);
        match receiver.recv_timeout(waited) {
            Ok(value) => Ok(value),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                drop(self.jobs.take());
                Err(self
                    .transport("the session's I/O thread stopped before it answered".to_owned()))
            }
            Err(mpsc::RecvTimeoutError::Timeout) => Err(self.transport(format!(
                "the session's I/O thread did not answer within {}s",
                waited.as_secs()
            ))),
        }
    }

    /// Run `work` on the I/O thread and wait for its answer, at most `bound`
    /// plus [`IO_SLACK`].
    fn on_io<T: Send + 'static>(
        &mut self,
        bound: Duration,
        work: impl FnOnce(&Runtime, &mut Wire<H>) -> T + Send + 'static,
    ) -> Result<T, PinError> {
        let receiver = self.hand(work)?;
        self.answer(&receiver, bound)
    }

    /// `initialize` → `notifications/initialized`, on the I/O thread.
    fn handshake(&mut self) -> Result<(), PinError> {
        let id = self.take_id();
        let timeout = self.timeout;
        self.on_io(timeout, move |runtime, wire| {
            runtime.block_on(wire.initialize(id, timeout))
        })?
    }

    /// Every `tools/list` page, vetted as one listing in the remote shape
    /// (each tool's full definition, as its pin covers it).
    fn list_tools(&mut self) -> Result<Vec<McpToolDef>, PinError> {
        let server = self.server.clone();
        let tools = paged_tools_list(&server, |cursor| {
            let id = self.take_id();
            let params = list_params(cursor);
            let timeout = self.timeout;
            self.on_io(timeout, move |runtime, wire| {
                runtime.block_on(wire.list_page(id, &params, timeout))
            })?
        })?;
        McpToolDef::from_remote_list_value(&server, &tools)
    }

    /// One `tools/call`, watching `stop` when there is one. A call stopped
    /// before it began is never sent. A call the I/O thread never took was
    /// not sent either: it fails as [`PinError::RemoteTransport`], which a
    /// `retry:` may send. Once handed to the I/O thread, a call whose answer
    /// never came back is a call that may have been sent: it fails as
    /// [`PinError::CallFailed`], never transient.
    fn call_tool(
        &mut self,
        tool: &str,
        arguments: &Value,
        stop: Option<&CancelCtx>,
    ) -> Result<CallOutcome, PinError> {
        if stop.is_some_and(|stop| !stop.begin()) {
            return Ok(CallOutcome::stopped(
                format!("the run stopped waiting for `{tool}` before it was sent"),
                StopOutcome::NotSent,
            ));
        }
        let id = self.take_id();
        let params = json!({ "name": tool, "arguments": arguments });
        let timeout = self.call_timeout;
        let stop = stop.cloned();
        let name = tool.to_owned();
        let handed = self.hand(move |runtime, wire| {
            runtime.block_on(wire.call(id, &name, &params, timeout, stop.as_ref()))
        });
        let receiver = match handed {
            Ok(receiver) => receiver,
            Err(err) => return Err(not_sent(tool, err)),
        };
        match self.answer(&receiver, timeout) {
            Ok(outcome) => outcome,
            Err(PinError::RemoteTransport { server, why }) => {
                Err(PinError::CallFailed { server, why })
            }
            Err(other) => Err(other),
        }
    }
}

impl<H: HttpPostDyn + 'static> McpSessionDyn for RemoteSession<H> {
    fn tools_list(&mut self) -> Result<Vec<McpToolDef>, PinError> {
        self.list_tools()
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
}

impl<H: 'static> Drop for RemoteSession<H> {
    /// Close the inbox (the I/O thread then ends the server's session and
    /// itself), then wait for the thread, bounded: one still stuck past the
    /// bound is left to end on its own.
    fn drop(&mut self) {
        drop(self.jobs.take());
        let Some(worker) = self.worker.take() else {
            return;
        };
        let until = Instant::now().checked_add(CLOSE_TIMEOUT.saturating_add(JOIN_SLACK));
        while !worker.is_finished() && until.is_some_and(|until| Instant::now() < until) {
            std::thread::sleep(JOIN_POLL);
        }
        if worker.is_finished() {
            let _ = worker.join();
        }
    }
}

/// The I/O thread: one job at a time until the caller's half is dropped,
/// then the server's session ends, then the executor, on this thread.
fn serve<H: HttpPostDyn + 'static>(
    runtime: Runtime,
    mut wire: Wire<H>,
    inbox: mpsc::Receiver<Job<H>>,
) {
    while let Ok(job) = inbox.recv() {
        job(&runtime, &mut wire);
    }
    drop(inbox);
    runtime.block_on(wire.close());
    drop(runtime);
}

/// A call to `tool` the I/O thread never took, recorded as not sent: no
/// request left, so a `retry:` may send it ([`PinError::RemoteTransport`]).
fn not_sent(tool: &str, err: PinError) -> PinError {
    match err {
        PinError::RemoteTransport { server, why } => PinError::RemoteTransport {
            server,
            why: format!("the call to `{tool}` was not sent: {why}"),
        },
        other => other,
    }
}
