// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A session's blocking file reads, off the async executor and within the session's idle
//! deadline: the listing and the read of its folder (`folder.rs`), the walk that anchors the
//! locations of a permission ask (`anchor.rs`), and the walk that judges an image request's
//! references (`image_requests.rs`).
//!
//! Each read runs on a named thread of its own, never on Tokio's blocking pool, whose started
//! tasks a runtime waits for as it shuts down. Its answer is awaited within the session's idle
//! deadline. Past it nothing waits for that thread, neither the session nor the runtime as it
//! shuts down; its late answer is dropped, and the read counts as one that failed. Under a
//! paused clock (`tokio::time::pause`) the runtime moves to the deadline as soon as it is idle,
//! so there a read that takes any real time is late at once.
//!
//! Once a read of the session did not answer in time, the session starts no other: each later
//! read counts as one that failed, at once, so a mount that never answers costs a session one
//! deadline at most. The process holds at most `MAX_LIVE` read threads at once, those past
//! their deadline included: past that, a read is not started either.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// The most read threads the process holds at once, those past their deadline included.
const MAX_LIVE: usize = 64;

/// The read threads the process holds now.
static LIVE: AtomicUsize = AtomicUsize::new(0);

/// How a read run off the executor ended.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Walked<T> {
    /// It answered within the deadline.
    Done(T),
    /// It did not answer within the deadline.
    Late,
    /// Its thread could not start, or ended without answering.
    Failed,
    /// It was not started: a read of the session did not answer in time, or the process holds
    /// `MAX_LIVE` read threads already.
    Skipped,
}

impl<T> Walked<T> {
    /// The answer, when the read gave one in time.
    pub(super) fn done(self) -> Option<T> {
        match self {
            Self::Done(value) => Some(value),
            Self::Late | Self::Failed | Self::Skipped => None,
        }
    }
}

/// A session's reads: its idle deadline, and whether one of them did not answer in time.
#[derive(Debug)]
pub(super) struct Walks {
    idle: Duration,
    stalled: bool,
}

impl Walks {
    /// The reads of a session whose idle deadline is `idle`.
    pub(super) const fn new(idle: Duration) -> Self {
        Self {
            idle,
            stalled: false,
        }
    }

    /// `work` off the executor, within the session's idle deadline (see the module doc). A read
    /// that does not answer in time stops the session's later reads.
    pub(super) async fn run<T: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Walked<T> {
        if self.stalled {
            return Walked::Skipped;
        }
        let walked = off_the_executor(&LIVE, MAX_LIVE, self.idle, work).await;
        self.stalled |= matches!(walked, Walked::Late);
        walked
    }
}

/// A read thread counted in its process's count until it ends.
struct Held(&'static AtomicUsize);

impl Drop for Held {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// One more thread counted in `live`, unless it counts `max` already.
fn hold(live: &'static AtomicUsize, max: usize) -> Option<Held> {
    live.fetch_update(Ordering::AcqRel, Ordering::Acquire, |now| {
        (now < max).then_some(now + 1)
    })
    .ok()
    .map(|_| Held(live))
}

/// `work` on a thread of its own, counted in `live` until it ends, its answer awaited within
/// `idle`; not started when `live` counts `max` threads already. A thread that has not answered
/// by then is detached: nothing waits for it, and its late answer is dropped.
async fn off_the_executor<T: Send + 'static>(
    live: &'static AtomicUsize,
    max: usize,
    idle: Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> Walked<T> {
    let Some(held) = hold(live, max) else {
        return Walked::Skipped;
    };
    let (answer, answered) = tokio::sync::oneshot::channel();
    let thread = std::thread::Builder::new()
        .name("nika-session-read".to_owned())
        .spawn(move || {
            // Counted until the thread ends, an unwinding one included.
            let _held = held;
            // The receiver is gone once the deadline passed: the answer is dropped then.
            let _ = answer.send(work());
        });
    if thread.is_err() {
        return Walked::Failed;
    }
    match tokio::time::timeout(idle, answered).await {
        Ok(Ok(value)) => Walked::Done(value),
        Ok(Err(_)) => Walked::Failed,
        Err(_) => Walked::Late,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;

    use super::{Walked, Walks, off_the_executor};

    /// A read that answers in time is done, and the session reads on.
    #[tokio::test]
    async fn a_read_that_answers_in_time_is_done() {
        let mut walks = Walks::new(Duration::from_secs(30));
        assert_eq!(walks.run(|| 7).await, Walked::Done(7));
        assert_eq!(walks.run(|| 8).await, Walked::Done(8));
    }

    /// A read that does not answer in time is late, its thread not waited for; the session
    /// starts no other read then: the next is skipped, its work never run.
    #[tokio::test]
    async fn after_a_late_read_the_session_starts_no_other() {
        let mut walks = Walks::new(Duration::from_millis(20));
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let late = walks.run(move || wait.recv().is_ok()).await;
        assert_eq!(late, Walked::Late);
        let started = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&started);
        let next = walks.run(move || seen.store(true, Ordering::SeqCst)).await;
        assert_eq!(next, Walked::Skipped);
        assert!(!started.load(Ordering::SeqCst), "no read started");
        drop(release);
    }

    /// A read whose thread ends without answering has failed, without waiting for the
    /// deadline; it does not stop the session's later reads.
    #[tokio::test]
    async fn a_read_that_ends_without_answering_has_failed() {
        let mut walks = Walks::new(Duration::from_secs(30));
        let failed = walks
            .run(|| -> u8 { std::panic::resume_unwind(Box::new("no answer")) })
            .await;
        assert_eq!(failed, Walked::Failed);
        assert_eq!(walks.run(|| 9).await, Walked::Done(9));
    }

    /// A runtime dropped while a read past its deadline is still blocked does not wait for it:
    /// the read's thread is none of the runtime's (a read on its blocking pool would hold the
    /// drop until it answered).
    #[test]
    fn a_runtime_drops_without_waiting_for_a_late_read() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .expect("a runtime");
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let mut walks = Walks::new(Duration::from_millis(20));
        let late = runtime.block_on(walks.run(move || wait.recv().is_ok()));
        assert_eq!(late, Walked::Late);
        let (dropped, done) = std::sync::mpsc::channel::<()>();
        std::thread::Builder::new()
            .name("nika-test-runtime-drop".to_owned())
            .spawn(move || {
                drop(runtime);
                let _ = dropped.send(());
            })
            .expect("a thread");
        let finished = done.recv_timeout(Duration::from_secs(5));
        // Released whatever the drop did, so no thread outlives the test.
        let _ = release.send(());
        assert_eq!(finished, Ok(()), "the drop waited for the late read");
    }

    /// The process count bounds the read threads alive at once, a late one included: past it a
    /// read is not started, and a thread is counted until it ends.
    #[tokio::test]
    async fn past_the_process_bound_a_read_is_not_started() {
        static LIVE: AtomicUsize = AtomicUsize::new(0);
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let short = Duration::from_millis(20);
        let late = off_the_executor(&LIVE, 1, short, move || wait.recv().is_ok()).await;
        assert_eq!(late, Walked::Late);
        assert_eq!(LIVE.load(Ordering::Acquire), 1);
        let started = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&started);
        let idle = Duration::from_secs(30);
        let refused =
            off_the_executor(&LIVE, 1, idle, move || seen.store(true, Ordering::SeqCst)).await;
        assert_eq!(refused, Walked::Skipped);
        assert!(!started.load(Ordering::SeqCst), "no read started");
        release.send(()).expect("the late read still waits");
        for _ in 0..5_000 {
            if LIVE.load(Ordering::Acquire) == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        assert_eq!(
            LIVE.load(Ordering::Acquire),
            0,
            "the ended thread is no longer counted"
        );
        assert_eq!(
            off_the_executor(&LIVE, 1, idle, || 3).await,
            Walked::Done(3)
        );
    }
}
