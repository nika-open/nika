// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Where a jq program a workflow runs is evaluated: in this process, or in a helper process.
//!
//! A process may register one [`JqIsolation`] at start ([`isolate`]). The `nika` binary
//! registers a pool of helper processes, each one the same binary in its helper mode. From then
//! on the run-time seams (an `extract:` binding, `nika:jq` and `nika:fetch` with `mode: jq`) send
//! each evaluation there as bytes ([`answer_isolated`]), and the helper answers it with the same
//! in-process evaluator ([`serve_jq_requests`]). An evaluation that gets no answer fails with a
//! [`JqNoAnswer`]. A process that registers nothing (a test binary, a library use of the SDK)
//! evaluates in process, as before. This module opens no file, pipe or process: the isolation a
//! process registers does, and the frames below are read and written on handles it owns.
//!
//! An evaluation listens to the [`JqCancel`] current on its thread. A caller that may abandon it
//! (a task's timeout or a run's cancellation drops the future that waits for it) runs it in
//! [`JqCancel::scope`] and holds [`JqCancel::on_drop`]: the helper running it is then closed, or
//! its wait for a helper released, and the next evaluation gets a new one. Outside any scope the
//! current cancellation is one nothing can cancel ([`JqCancel::is_cancellable`]): an `extract:`
//! binding, evaluated after its task's attempt outside any region a cancellation interrupts. An
//! isolation never makes it wait for a helper, and closes its helper once it ran
//! [`UNHELD_WITHIN`] ([`JqCancel::within`]): with no caller left to abandon it, a program that
//! never ends would hold its thread, and the run, for good.
//!
//! The bytes between this process and a helper are frames: a payload's length in 8 bytes,
//! big-endian, then the payload. A helper writes its ready line ([`jq_helper_ready`]), naming the
//! engine it belongs to, before it reads its first frame.

use std::cell::RefCell;
use std::io::{self, Read, Write};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use nika_cap::JqNoAnswer;

/// A place that answers jq evaluation requests in a process of its own.
pub trait JqIsolation: Send + Sync {
    /// Answer `request` in a helper process: the bytes the helper answered. A cancellation of
    /// `cancel` meanwhile closes the helper, or releases the wait for one; so does the end of
    /// the time `cancel` gives the evaluation ([`JqCancel::within`]).
    ///
    /// # Errors
    ///
    /// Why no answer came: no helper could start, the helper gave none, `cancel` was cancelled
    /// or its time passed.
    fn answer(&self, request: &[u8], cancel: &JqCancel) -> Result<Vec<u8>, JqNoAnswer>;
}

/// The isolation this process registered, if any.
static ISOLATION: OnceLock<Arc<dyn JqIsolation>> = OnceLock::new();

/// Send every later run-time jq evaluation of this process to `isolation`. A process registers
/// one at most: `false` when one was registered already, which stays.
pub fn isolate(isolation: Arc<dyn JqIsolation>) -> bool {
    ISOLATION.set(isolation).is_ok()
}

/// Whether this process registered an isolation, so its run-time evaluations leave it.
#[must_use]
pub fn is_isolated() -> bool {
    ISOLATION.get().is_some()
}

/// `request` answered by the registered isolation, listening to the cancellation current on
/// this thread; `None` when this process registered none.
#[must_use]
pub fn answer_isolated(request: &[u8]) -> Option<Result<Vec<u8>, JqNoAnswer>> {
    let isolation = ISOLATION.get()?;
    Some(isolation.answer(request, &JqCancel::current()))
}

// ─── cancellation ───────────────────────────────────────────────────────

/// How long an evaluation outside any scope may run: nothing can cancel it, so this is what ends
/// a program that never does. Far past what a binding over a task's output takes; the time a
/// task gives its own `nika:jq` program is its `timeout:`.
const UNHELD_WITHIN: Duration = Duration::from_secs(300);

/// The cancellation one evaluation listens to. Clones share it.
#[derive(Clone)]
pub struct JqCancel {
    watch: Arc<Mutex<Watch>>,
    cancellable: bool,
    within: Option<Duration>,
}

/// What a cancellation holds: whether it happened, and how to close the evaluation in flight.
#[derive(Default)]
struct Watch {
    cancelled: bool,
    stop: Option<Box<dyn FnOnce() + Send>>,
}

impl std::fmt::Debug for JqCancel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let watch = self.lock();
        f.debug_struct("JqCancel")
            .field("cancellable", &self.cancellable)
            .field("within", &self.within)
            .field("cancelled", &watch.cancelled)
            .field("watching", &watch.stop.is_some())
            .finish_non_exhaustive()
    }
}

thread_local! {
    /// The cancellation an evaluation on this thread listens to.
    static CURRENT: RefCell<Option<JqCancel>> = const { RefCell::new(None) };
}

impl Default for JqCancel {
    fn default() -> Self {
        Self::new()
    }
}

impl JqCancel {
    /// A cancellation not cancelled yet, which its holder may cancel.
    #[must_use]
    pub fn new() -> Self {
        Self {
            watch: Arc::default(),
            cancellable: true,
            within: None,
        }
    }

    /// For an evaluation its caller waits for on its own thread: nothing cancels it, and an
    /// isolation closes its helper once it ran `within`.
    #[must_use]
    pub fn bounded(within: Duration) -> Self {
        Self {
            watch: Arc::default(),
            cancellable: false,
            within: Some(within),
        }
    }

    /// The cancellation current outside any scope: nothing holds it, so nothing cancels it, and
    /// [`UNHELD_WITHIN`] ends it.
    fn unheld() -> Self {
        Self::bounded(UNHELD_WITHIN)
    }

    fn lock(&self) -> MutexGuard<'_, Watch> {
        self.watch.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether anything can cancel this: `false` for the one current outside any scope, which
    /// an isolation must never make wait.
    #[must_use]
    pub fn is_cancellable(&self) -> bool {
        self.cancellable
    }

    /// How long an isolation lets the evaluation run before it closes its helper: set for one
    /// nothing can cancel, `None` for one its holder may cancel.
    #[must_use]
    pub fn within(&self) -> Option<Duration> {
        self.within
    }

    /// Cancel: the evaluation in flight is closed now, and none starts under this cancellation
    /// afterwards. Cancelling again does nothing more.
    pub fn cancel(&self) {
        let mut watch = self.lock();
        watch.cancelled = true;
        // Run under the lock: once `release` returned, no stop runs.
        if let Some(stop) = watch.stop.take() {
            stop();
        }
    }

    /// Whether this was cancelled.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.lock().cancelled
    }

    /// Keep `stop` for the evaluation now in flight: a cancellation runs it once, until
    /// [`Self::release`]. `false`, and `stop` is dropped unrun, when this was cancelled already.
    ///
    /// One evaluation listens to a cancellation at a time. A second `watch` before the
    /// [`Self::release`] replaces the `stop` the first one kept, which no cancellation runs any
    /// more: an evaluation that shares a cancellation with another one in flight cannot be
    /// cancelled. Each `nika:jq` and `mode: jq` call makes a cancellation of its own.
    #[must_use = "`false` means the evaluation was cancelled before it started"]
    pub fn watch(&self, stop: Box<dyn FnOnce() + Send>) -> bool {
        let mut watch = self.lock();
        if watch.cancelled {
            return false;
        }
        watch.stop = Some(stop);
        true
    }

    /// Forget the stop [`Self::watch`] kept: the evaluation is over, and no cancellation reaches
    /// what it ran on any more.
    pub fn release(&self) {
        self.lock().stop = None;
    }

    /// Run `work` with this as the cancellation every evaluation on this thread listens to, then
    /// restore the one before.
    pub fn scope<R>(&self, work: impl FnOnce() -> R) -> R {
        /// Puts the cancellation before back, on return as on unwind.
        struct Restore(Option<JqCancel>);
        impl Drop for Restore {
            fn drop(&mut self) {
                let before = self.0.take();
                CURRENT.with(|current| *current.borrow_mut() = before);
            }
        }
        let before = CURRENT.with(|current| current.borrow_mut().replace(self.clone()));
        let _restore = Restore(before);
        work()
    }

    /// The cancellation current on this thread, or outside any scope one nothing can cancel.
    #[must_use]
    pub fn current() -> Self {
        CURRENT
            .with(|current| current.borrow().clone())
            .unwrap_or_else(Self::unheld)
    }

    /// A guard that cancels this when it is dropped. Held by a future that waits for an
    /// evaluation, it closes the helper when the future is dropped first; dropped after the
    /// evaluation returned, it reaches nothing.
    pub fn on_drop(&self) -> JqCancelOnDrop {
        JqCancelOnDrop(self.clone())
    }
}

/// Cancels its [`JqCancel`] when dropped.
#[derive(Debug)]
#[must_use = "dropped at once, it cancels at once"]
pub struct JqCancelOnDrop(JqCancel);

impl Drop for JqCancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

// ─── frames ─────────────────────────────────────────────────────────────

/// The words a pooled helper's ready line starts with.
pub const JQ_HELPER_READY: &str = "nika jq helper ready";

/// The version of the protocol a pooled helper and its pool speak: the frames, the request and
/// answer forms. Its ready line names it.
pub const JQ_HELPER_PROTOCOL: u32 = 1;

/// The line a pooled helper writes once before it reads its first request: [`JQ_HELPER_READY`],
/// [`JQ_HELPER_PROTOCOL`] and `identity`, the engine's version and build. A pool waits for
/// exactly this line from its helpers, and closes one that names another engine.
#[must_use]
pub fn jq_helper_ready(identity: &str) -> Vec<u8> {
    format!("{JQ_HELPER_READY} {JQ_HELPER_PROTOCOL} {identity}\n").into_bytes()
}

/// Write `payload` as one frame: its length in 8 bytes, big-endian, then its bytes.
///
/// # Errors
///
/// `output` refused the bytes.
pub fn write_jq_frame(output: &mut dyn Write, payload: &[u8]) -> io::Result<()> {
    let length = u64::try_from(payload.len()).map_err(io::Error::other)?;
    output.write_all(&length.to_be_bytes())?;
    output.write_all(payload)
}

/// Read one frame from `input`: its payload, or `None` when `input` closed before a frame began.
///
/// # Errors
///
/// `input` closed inside a frame, failed, or announced more than `max` bytes (`InvalidData`,
/// refused before anything is allocated).
pub fn read_jq_frame(input: &mut dyn Read, max: u64) -> io::Result<Option<Vec<u8>>> {
    let mut header = [0_u8; 8];
    let mut filled = 0;
    while filled < header.len() {
        match input.read(&mut header[filled..]) {
            Ok(0) if filled == 0 => return Ok(None),
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(read) => filled += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    let length = u64::from_be_bytes(header);
    if length > max {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "a frame announced more bytes than its bound",
        ));
    }
    let mut payload = Vec::new();
    input.take(length).read_to_end(&mut payload)?;
    if u64::try_from(payload.len()).ok() != Some(length) {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(Some(payload))
}

/// Serve framed requests from `input` until it closes: the ready line of the engine `identity`
/// names first ([`jq_helper_ready`]), then for each request of at most `max_request` bytes, the
/// framed bytes `answer` gives for it. The handles are the caller's.
///
/// # Errors
///
/// `input` closed inside a frame, failed or announced more than `max_request` bytes, or `output`
/// refused an answer.
pub fn serve_jq_requests(
    input: &mut dyn Read,
    output: &mut dyn Write,
    max_request: u64,
    identity: &str,
    answer: &mut dyn FnMut(&[u8]) -> Vec<u8>,
) -> io::Result<()> {
    output.write_all(&jq_helper_ready(identity))?;
    output.flush()?;
    while let Some(request) = read_jq_frame(input, max_request)? {
        write_jq_frame(output, &answer(&request))?;
        output.flush()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
