// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The jq programs a workflow runs, evaluated in a pool of helper processes.
//!
//! [`JqPool`] answers the requests of `nika_dataflow::jq`'s isolation seam, each one in a helper
//! process: the engine's own binary in its pooled helper mode, which evaluates the request with
//! the in-process evaluator and answers it. A helper runs one request at a time. A request that
//! finds no helper waiting starts one, so a process that never evaluates jq starts none. After a
//! request its helper waits for the next one while fewer than the pool's `keep` wait, and is
//! closed otherwise; a helper that waits [`IDLE`] is closed too.
//!
//! The cap of [`MAX_LIVE_HELPERS`] bounds the helpers of cancellable requests, waiting or busy.
//! A cancellable request that finds none waiting while that many live waits until one is free,
//! and a cancellation of its [`JqCancel`] releases that wait ([`JqNoAnswer::CancelledWaiting`]). A
//! request that nothing can cancel ([`JqCancel::is_cancellable`], an `extract:` binding) never
//! waits: past the cap it starts a helper of its own, counted among the live ones. Its thread
//! is the only one that runs it, so the threads that evaluate bindings bound those helpers.
//!
//! A new helper names its engine in its ready line ([`nika_dataflow::jq::jq_helper_ready`]): a
//! helper that names another, that writes no ready line within [`READY_WITHIN`], or whose
//! request is cancelled meanwhile is closed and reaped, and its place freed. A helper exits
//! within about 200 ms of its parent changing ([`exit_when_parent_changes`]). On Linux a helper
//! started from `/proc/self/exe` shows as `exe` in `ps` and `top`.
//!
//! A request that gets no answer fails with a [`JqNoAnswer`], and its helper is reaped. A
//! request cancelled while a helper runs it closes that helper's process group at once, and the
//! helper is reaped. So does the end of the time a request nothing can cancel is given
//! ([`JqCancel::within`]), which then fails as [`JqNoAnswer::TimedOut`]: no caller is left to
//! abandon it, and a program that never ends would hold its thread for good. The pool adds no
//! heap or CPU bound, and no time bound to a request its caller may cancel.
//!
//! Each helper leads a process group of its own, owned from its spawn until it is released just
//! before its reap, so a forced end ([`crate::terminate_owned_groups`]) covers it too: the crate's
//! spawn law. A helper's stderr is discarded; its stdin and stdout carry the frames.

use std::ffi::OsString;
use std::io::{self, BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use std::sync::atomic::AtomicU8;
use std::sync::mpsc::{self, RecvTimeoutError};

use nika_cap::JqNoAnswer;
use nika_dataflow::jq::{
    JQ_HELPER_READY, JqCancel, JqIsolation, jq_helper_ready, read_jq_frame, write_jq_frame,
};
use rustix::io::Errno;
use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, getppid, waitid};

use crate::process::groups::OWNED;

/// How many helpers of one pool live at once, waiting or busy, at most.
pub const MAX_LIVE_HELPERS: usize = 16;

/// How long a helper waits for its next request before it is closed.
const IDLE: Duration = Duration::from_secs(60);

/// How often a request waiting for a free helper looks at its cancellation.
const WAIT: Duration = Duration::from_millis(20);

/// The answer bytes read from a helper: four times the 16 MiB value ceiling of an evaluation.
const MAX_ANSWER_BYTES: u64 = 64 * 1024 * 1024;

/// The bytes a helper may write before its ready line (a test binary prints its own first).
const MAX_PREAMBLE_BYTES: u64 = 64 * 1024;

/// How long a new helper may take to write its ready line before it is closed.
const READY_WITHIN: Duration = Duration::from_secs(10);

/// How often a pooled helper looks at its parent.
const PARENT_LOOK: Duration = Duration::from_millis(200);

/// The code a pooled helper exits with once its parent changes.
const PARENT_CHANGED: i32 = 75;

/// How long a helper that closed its output may take to exit before its group is closed.
const GRACE: Duration = Duration::from_secs(2);

/// How often a helper that closed its output is looked at.
const LOOK: Duration = Duration::from_millis(1);

/// A pool of jq helper processes, for [`nika_dataflow::jq::isolate`].
#[derive(Debug)]
#[non_exhaustive]
pub struct JqPool {
    program: PathBuf,
    args: Vec<OsString>,
    envs: Vec<(OsString, OsString)>,
    ready_line: Vec<u8>,
    ready_within: Duration,
    keep: usize,
    max_live: usize,
    idle_for: Duration,
    shared: Arc<Shared>,
}

/// What the pool's requests and its idle reaper share.
#[derive(Debug, Default)]
struct Shared {
    state: Mutex<State>,
    /// Told when a helper is given back to wait, or when one is reaped and its place freed.
    freed: Condvar,
    started: AtomicUsize,
    busy: AtomicUsize,
    #[cfg(test)]
    pids: Mutex<Vec<Pid>>,
}

/// The helpers waiting, how many live, and whether an idle reaper runs for them.
#[derive(Debug, Default)]
struct State {
    idle: Vec<Idle>,
    live: usize,
    reaping: bool,
    /// The most helpers that lived at once.
    #[cfg(test)]
    most_live: usize,
}

/// A helper waiting for a request, since when.
#[derive(Debug)]
struct Idle {
    helper: Helper,
    since: Instant,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One helper's place among the pool's live ones, freed once the helper is reaped. It holds the
/// pool weakly, so a waiting helper never keeps its pool alive.
#[derive(Debug)]
struct Place(Weak<Shared>);

impl Drop for Place {
    fn drop(&mut self) {
        if let Some(shared) = self.0.upgrade() {
            let mut state = shared.lock();
            state.live = state.live.saturating_sub(1);
            drop(state);
            shared.freed.notify_all();
        }
    }
}

/// How many helpers wait for requests by default: one per core, four at most, two where the
/// core count is unknown.
fn default_keep() -> usize {
    std::thread::available_parallelism().map_or(2, |cores| cores.get().min(4))
}

impl JqPool {
    /// A pool whose helpers are `program` started with `args`, in an empty environment, each
    /// naming the engine `identity` (its version and build) in its ready line.
    #[must_use]
    pub fn new<A: Into<OsString>>(
        program: impl Into<PathBuf>,
        args: impl IntoIterator<Item = A>,
        identity: &str,
    ) -> Self {
        Self {
            program: program.into(),
            args: args.into_iter().map(Into::into).collect(),
            envs: Vec::new(),
            ready_line: jq_helper_ready(identity),
            ready_within: READY_WITHIN,
            keep: default_keep(),
            max_live: MAX_LIVE_HELPERS,
            idle_for: IDLE,
            shared: Arc::default(),
        }
    }

    /// The same pool, its helpers given `name` set to `value`.
    #[must_use]
    pub fn with_env(mut self, name: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.envs.push((name.into(), value.into()));
        self
    }

    /// The same pool, keeping at most `keep` helpers waiting between requests (one at least).
    #[must_use]
    pub fn with_keep(mut self, keep: usize) -> Self {
        self.keep = keep.max(1);
        self
    }

    /// The same pool, closing a helper that waited `idle_for` for a request.
    #[must_use]
    pub fn with_idle(mut self, idle_for: Duration) -> Self {
        self.idle_for = idle_for;
        self
    }

    /// The program a process starts as its own helpers: `/proc/self/exe` on Linux when it reads,
    /// which runs this process's own binary even after an upgrade replaced the file at its path
    /// (a `nika serve` that keeps running), and otherwise the path [`std::env::current_exe`]
    /// reads.
    ///
    /// # Errors
    ///
    /// Neither names this process's binary.
    pub fn this_binary() -> io::Result<PathBuf> {
        binary_on(
            std::env::consts::OS,
            |path: &Path| std::fs::read_link(path),
            std::env::current_exe,
        )
    }

    /// Send every later run-time jq evaluation of this process to this pool
    /// ([`nika_dataflow::jq::isolate`]). The pool, shared, when this registration is the
    /// process's first; `None` when another was registered before, which stays.
    #[must_use]
    pub fn install(self) -> Option<Arc<Self>> {
        let pool = Arc::new(self);
        nika_dataflow::jq::isolate(pool.clone()).then_some(pool)
    }

    /// How many helpers this pool started.
    #[must_use]
    pub fn started(&self) -> usize {
        self.shared.started.load(Ordering::SeqCst)
    }

    /// How many helpers run a request now.
    #[must_use]
    pub fn busy(&self) -> usize {
        self.shared.busy.load(Ordering::SeqCst)
    }

    /// How many helpers wait for a request now.
    #[must_use]
    pub fn idle(&self) -> usize {
        self.shared.lock().idle.len()
    }

    /// A helper for one request: one that waits, else a new one (`true`) while fewer than
    /// `max_live` live or when nothing can cancel `cancel`, else the first freed. A cancellation
    /// of `cancel` releases the wait.
    fn take(&self, cancel: &JqCancel) -> Result<(Helper, bool), JqNoAnswer> {
        let mut state = self.shared.lock();
        loop {
            if let Some(Idle { mut helper, .. }) = state.idle.pop() {
                if helper.running() {
                    return Ok((helper, false));
                }
                // It exited while it waited: dropped outside the lock, it is reaped.
                drop(state);
                drop(helper);
                state = self.shared.lock();
                continue;
            }
            // A request nothing can cancel never waits: its thread may be the one every timer
            // that would free a helper runs on.
            if state.live < self.max_live || !cancel.is_cancellable() {
                state.live += 1;
                #[cfg(test)]
                {
                    state.most_live = state.most_live.max(state.live);
                }
                drop(state);
                let place = Place(Arc::downgrade(&self.shared));
                return self.spawn(place, cancel).map(|helper| (helper, true));
            }
            if cancel.is_cancelled() {
                return Err(JqNoAnswer::CancelledWaiting);
            }
            state = self
                .shared
                .freed
                .wait_timeout(state, WAIT)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Start one helper in `place` and wait for its ready line, within `ready_within` and until
    /// `cancel` is cancelled. A helper that fails either is closed and reaped as it is dropped,
    /// and its place freed.
    fn spawn(&self, place: Place, cancel: &JqCancel) -> Result<Helper, JqNoAnswer> {
        let mut command = command(&self.program);
        command
            .args(&self.args)
            .env_clear()
            .envs(self.envs.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0);
        let (mut child, group) = OWNED
            .spawn(|| grouped(&mut command))
            .map_err(|_| JqNoAnswer::NotStarted)?;
        let (input, output) = (child.stdin.take(), child.stdout.take());
        let mut helper = Helper {
            child,
            group,
            input,
            output: output.map(BufReader::new),
            reaped: false,
            _place: place,
        };
        #[cfg(test)]
        self.shared
            .pids
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(group);
        helper.ready_in_time(&self.ready_line, self.ready_within, cancel)?;
        self.shared.started.fetch_add(1, Ordering::SeqCst);
        Ok(helper)
    }

    /// Let `helper` wait for the next request, or close it when enough wait already.
    fn give_back(&self, helper: Helper) {
        let mut state = self.shared.lock();
        if state.idle.len() >= self.keep {
            drop(state);
            drop(helper);
            return;
        }
        state.idle.push(Idle {
            helper,
            since: Instant::now(),
        });
        self.shared.freed.notify_all();
        if !state.reaping {
            state.reaping = true;
            drop(state);
            self.reap_idle_ones();
        }
    }

    /// Start the thread that closes helpers once they waited `idle_for`; it returns when none
    /// waits.
    fn reap_idle_ones(&self) {
        let shared = Arc::downgrade(&self.shared);
        let idle_for = self.idle_for;
        let started = std::thread::Builder::new()
            .name("nika-jq-idle".to_owned())
            .spawn(move || reap_idle(&shared, idle_for));
        if started.is_err() {
            // The next helper given back tries again; until then the idle ones wait.
            self.shared.lock().reaping = false;
        }
    }
}

/// Close the helpers of `shared` that waited `idle_for`, until none waits.
fn reap_idle(shared: &Weak<Shared>, idle_for: Duration) {
    loop {
        let Some(pool) = shared.upgrade() else {
            return;
        };
        let (retired, next) = {
            let mut state = pool.lock();
            let now = Instant::now();
            let (retired, kept): (Vec<Idle>, Vec<Idle>) = std::mem::take(&mut state.idle)
                .into_iter()
                .partition(|idle| now.saturating_duration_since(idle.since) >= idle_for);
            state.idle = kept;
            let next = state
                .idle
                .iter()
                .filter_map(|idle| idle.since.checked_add(idle_for))
                .min();
            state.reaping = next.is_some();
            (retired, next)
        };
        drop(pool);
        // Closed and reaped outside the lock.
        drop(retired);
        let Some(next) = next else {
            return;
        };
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
    }
}

/// In a pooled helper: exit this process within about 200 ms of its parent changing, looked at
/// from a thread of its own. A helper waiting for a request exits anyway when its input closes;
/// this covers one busy with a long evaluation too.
///
/// # Errors
///
/// The thread that looks could not start.
pub fn exit_when_parent_changes() -> io::Result<()> {
    let parent = getppid();
    std::thread::Builder::new()
        .name("nika-jq-parent".to_owned())
        .spawn(move || {
            loop {
                std::thread::sleep(PARENT_LOOK);
                if getppid() != parent {
                    std::process::exit(PARENT_CHANGED);
                }
            }
        })
        .map(drop)
}

/// [`JqPool::this_binary`] on the platform `os` names: `/proc/self/exe` on Linux when
/// `read_link` reads it, else the path `current` reads for this binary.
fn binary_on(
    os: &str,
    read_link: impl FnOnce(&Path) -> io::Result<PathBuf>,
    current: impl FnOnce() -> io::Result<PathBuf>,
) -> io::Result<PathBuf> {
    let own = Path::new("/proc/self/exe");
    if os == "linux" && read_link(own).is_ok() {
        return Ok(own.to_path_buf());
    }
    current()
}

/// The command of one helper.
#[allow(
    clippy::disallowed_types,
    reason = "the pool's helpers are the engine's own binary, started, owned and reaped here, \
              under the crate's spawn law; no workflow command runs through it"
)]
fn command(program: &std::path::Path) -> std::process::Command {
    std::process::Command::new(program)
}

/// Spawn `command` and name its dedicated group: a child without one is closed and reaped.
#[allow(
    clippy::disallowed_types,
    reason = "the pool's helper, as `command` builds it"
)]
fn grouped(command: &mut std::process::Command) -> io::Result<(Child, Pid)> {
    let mut child = command.spawn()?;
    let Some(group) = i32::try_from(child.id())
        .ok()
        .filter(|id| *id > 1)
        .and_then(Pid::from_raw)
    else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(io::Error::other(
            "spawned helper has no usable process-group identity",
        ));
    };
    Ok((child, group))
}

impl JqIsolation for JqPool {
    fn answer(&self, request: &[u8], cancel: &JqCancel) -> Result<Vec<u8>, JqNoAnswer> {
        loop {
            if cancel.is_cancelled() {
                return Err(JqNoAnswer::CancelledWaiting);
            }
            let (mut helper, new) = self.take(cancel)?;
            let group = helper.group;
            // A cancellation closes the group while this process still owns it, unreaped.
            let stop = Box::new(move || {
                let _ = OWNED.signal(group, Signal::KILL);
            });
            if !cancel.watch(stop) {
                // Cancelled before the helper ran anything: it waits for the next request.
                self.give_back(helper);
                return Err(JqNoAnswer::CancelledWaiting);
            }
            let Ok(limit) = cancel
                .within()
                .map(|within| Deadline::start(group, within))
                .transpose()
            else {
                // Nothing would end this evaluation: it does not run.
                cancel.release();
                return Err(JqNoAnswer::NotStarted);
            };
            self.shared.busy.fetch_add(1, Ordering::SeqCst);
            let exchanged = helper.exchange(request);
            let in_time = limit.is_none_or(Deadline::met);
            cancel.release();
            self.shared.busy.fetch_sub(1, Ordering::SeqCst);
            match exchanged {
                // A helper the cancellation or the time bound reached is never used again.
                Ok(answer) if cancel.is_cancelled() || !in_time => return Ok(answer),
                Ok(answer) => {
                    self.give_back(helper);
                    return Ok(answer);
                }
                Err(_) if !in_time => {
                    let seconds = cancel.within().unwrap_or_default().as_secs();
                    return Err(JqNoAnswer::TimedOut { seconds });
                }
                // A waiting helper that exited before it read the request never ran it: a new one
                // does.
                Err(Exchange::Unsent) if !new && !cancel.is_cancelled() => {}
                Err(failure) => return Err(helper.end(&failure, cancel.is_cancelled())),
            }
        }
    }
}

/// Why an exchange with a helper failed.
#[derive(Debug)]
enum Exchange {
    /// The request could not be written: the helper had exited.
    Unsent,
    /// The helper's output closed, or failed, before a whole answer.
    Closed,
    /// The helper wrote bytes that are no frame of an answer.
    Garbled,
}

/// One helper process, owned until it is reaped.
#[derive(Debug)]
struct Helper {
    child: Child,
    group: Pid,
    input: Option<ChildStdin>,
    output: Option<BufReader<ChildStdout>>,
    reaped: bool,
    /// Dropped after [`Helper`]'s own drop reaped the process: its place is then free.
    _place: Place,
}

impl Helper {
    /// Wait for the helper's ready line, `expected`, within `within` and until `cancel` is
    /// cancelled: either one closes its group, which releases the read.
    fn ready_in_time(
        &mut self,
        expected: &[u8],
        within: Duration,
        cancel: &JqCancel,
    ) -> Result<(), JqNoAnswer> {
        let group = self.group;
        let stop = Box::new(move || {
            let _ = OWNED.signal(group, Signal::KILL);
        });
        if !cancel.watch(stop) {
            return Err(JqNoAnswer::CancelledWaiting);
        }
        let read = Deadline::start(group, within).map(|deadline| {
            let read = self.ready(expected);
            read.is_ok() && deadline.met()
        });
        cancel.release();
        match read {
            Ok(true) => Ok(()),
            _ if cancel.is_cancelled() => Err(JqNoAnswer::CancelledWaiting),
            _ => Err(JqNoAnswer::NotStarted),
        }
    }

    /// Read what the helper writes up to a line holding [`JQ_HELPER_READY`], which must end with
    /// `expected` from there: a test binary writes `test <name> ... ` before the line, with no
    /// newline between. A ready line that names another engine is an error.
    fn ready(&mut self, expected: &[u8]) -> io::Result<()> {
        let output = self
            .output
            .as_mut()
            .ok_or_else(|| io::Error::other("no output"))?;
        let mut preamble = output.take(MAX_PREAMBLE_BYTES);
        let words = JQ_HELPER_READY.as_bytes();
        let mut line = Vec::new();
        loop {
            line.clear();
            if preamble.read_until(b'\n', &mut line)? == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            if let Some(at) = line.windows(words.len()).position(|window| window == words) {
                return if line[at..] == *expected {
                    Ok(())
                } else {
                    Err(io::Error::other("the helper names another engine"))
                };
            }
        }
    }

    /// Whether the helper still runs, looked at without reaping it. One another reaper took is
    /// marked reaped and its group released with nothing sent, as [`Self::end`] does: its number
    /// may name another process now.
    fn running(&mut self) -> bool {
        match look(self.group) {
            Ok(None) => true,
            Ok(Some(())) => false,
            Err(_) => {
                self.reaped = true;
                let _ = OWNED.release(self.group, None);
                false
            }
        }
    }

    /// Write `request`, then read the helper's whole answer.
    fn exchange(&mut self, request: &[u8]) -> Result<Vec<u8>, Exchange> {
        let (Some(input), Some(output)) = (self.input.as_mut(), self.output.as_mut()) else {
            return Err(Exchange::Unsent);
        };
        write_jq_frame(input, request)
            .and_then(|()| input.flush())
            .map_err(|_| Exchange::Unsent)?;
        match read_jq_frame(output, MAX_ANSWER_BYTES) {
            Ok(Some(answer)) => Ok(answer),
            Err(error) if error.kind() == io::ErrorKind::InvalidData => Err(Exchange::Garbled),
            Ok(None) | Err(_) => Err(Exchange::Closed),
        }
    }

    /// Why no answer came after `failure`: cancelled, bytes that are no answer, or an output
    /// closed before a whole answer, the helper then reaped. A helper still running is closed
    /// when this is dropped.
    fn end(mut self, failure: &Exchange, cancelled: bool) -> JqNoAnswer {
        if cancelled {
            return JqNoAnswer::Cancelled;
        }
        if matches!(failure, Exchange::Garbled) {
            return JqNoAnswer::Unreadable;
        }
        // Its pipes closed: it is exiting. Look until it exited, within the grace.
        let deadline = Instant::now() + GRACE;
        loop {
            match look(self.group) {
                Ok(Some(())) => break,
                Ok(None) if Instant::now() < deadline => std::thread::sleep(LOOK),
                // It closed its output yet runs on: no answer comes; the drop closes it.
                Ok(None) => return JqNoAnswer::Unreadable,
                // An outside reaper took it: its number may name another process now.
                Err(_) => {
                    self.reaped = true;
                    let _ = OWNED.release(self.group, None);
                    return JqNoAnswer::Closed;
                }
            }
        }
        self.reaped = true;
        // Released before the reap, with nothing sent. A forced end that took it reaps it.
        if OWNED.release(self.group, None).is_some() {
            let _ = self.child.wait();
        }
        JqNoAnswer::Closed
    }
}

/// A helper's deadline, for its ready line or for the answer of a request nothing can cancel:
/// past it, its group is closed, unless the line or the answer came first.
struct Deadline {
    phase: Arc<AtomicU8>,
    /// Dropped once the wait is over, which lets the thread that keeps the deadline return.
    _over: mpsc::Sender<()>,
}

/// The phases of a [`Deadline`]: still waiting, what it waits for came in time, or too late.
const WAITING: u8 = 0;
const MET: u8 = 1;
const PASSED: u8 = 2;

impl Deadline {
    /// Start keeping the deadline `within` from now for the helper leading `group`.
    fn start(group: Pid, within: Duration) -> io::Result<Self> {
        let phase = Arc::new(AtomicU8::new(WAITING));
        let (over, waiting) = mpsc::channel::<()>();
        let keeper = Arc::clone(&phase);
        std::thread::Builder::new()
            .name("nika-jq-limit".to_owned())
            .spawn(move || {
                let passed = matches!(waiting.recv_timeout(within), Err(RecvTimeoutError::Timeout))
                    && keeper
                        .compare_exchange(WAITING, PASSED, Ordering::SeqCst, Ordering::SeqCst)
                        .is_ok();
                // Only while the pool still owns the group: a reaped helper's is never touched.
                if passed {
                    let _ = OWNED.signal(group, Signal::KILL);
                }
            })?;
        Ok(Self { phase, _over: over })
    }

    /// Whether what the deadline waits for came before it passed; from now on it never closes
    /// the group.
    fn met(self) -> bool {
        self.phase
            .compare_exchange(WAITING, MET, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }
}

/// Whether the process `group` leads exited (`Some`), looked at without reaping it; an error
/// when this process can no longer wait for it.
fn look(group: Pid) -> rustix::io::Result<Option<()>> {
    loop {
        match waitid(
            WaitId::Pid(group),
            WaitIdOptions::EXITED | WaitIdOptions::NOWAIT | WaitIdOptions::NOHANG,
        ) {
            Ok(exited) => return Ok(exited.map(|_| ())),
            Err(Errno::INTR) => {}
            Err(error) => return Err(error),
        }
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        if self.reaped {
            return;
        }
        // Closing its input first lets a waiting helper exit on its own; closing its group covers
        // a busy one.
        drop(self.input.take());
        // Only while this process still owns the group: a forced end that took it reaps it.
        if OWNED.release(self.group, Some(Signal::KILL)).is_some() {
            let _ = self.child.wait();
        }
    }
}

#[cfg(test)]
mod tests;
