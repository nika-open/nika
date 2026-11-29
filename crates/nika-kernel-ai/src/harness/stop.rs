// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A stop asked of a delegated run, apart from dropping its stream.
//!
//! Dropping a run's stream ends it at once: the backend's process and everything it started go
//! with the stream, and what the agent had written is lost. A caller that wants the turn back
//! asks a [`HarnessStop`] instead, carried by the request ([`super::HarnessRequest::stop`]). A
//! backend that honours it serves the stop while a turn of its session is in flight
//! ([`HarnessStop::serve`]); on the request it calls the turn off, answers every permission ask
//! still pending as cancelled, waits at most [`HarnessStop::TURN_BOUND`] for the turn to end,
//! closes the session within [`HarnessStop::CLOSE_BOUND`] when the agent can close one, and then
//! hands back the turn: its stop reason and the text it received, as the terminal beat of the
//! stream. A caller that asked waits [`HarnessStop::GRACE`] for that beat before it drops the
//! stream, which then ends whatever is left.
//!
//! [`HarnessStop::request`] says whether a backend was serving a turn under the stop. A backend
//! that does not know the field, a session not yet prompted and a session already ended serve
//! none: the request answers `false`, and the caller drops the stream as it would have.
//!
//! Executor-free like the rest of this seam: one mutex and the wakers of the futures that wait
//! on the stop, no runtime.

use core::future::Future;
use core::task::{Poll, Waker};
use core::time::Duration;
use std::sync::{Arc, Mutex, PoisonError};

/// A stop asked of a delegated run (see the module documentation). Clones share one stop: the
/// caller keeps one, the request carries another.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct HarnessStop(Arc<Mutex<StopState>>);

#[derive(Default)]
struct StopState {
    /// The stop was asked; it stays asked.
    requested: bool,
    /// How many turns a backend serves under this stop now.
    serving: u32,
    /// The futures waiting for the request.
    wakers: Vec<Waker>,
}

impl HarnessStop {
    /// How long a backend waits, once it called the turn off, for the turn to end: the agent's
    /// answer to its prompt. Past it, the backend hands back what the turn received without
    /// that answer.
    pub const TURN_BOUND: Duration = Duration::from_secs(5);

    /// How long a backend waits for the agent to close the session after its last turn, when
    /// the agent can close one. A close that fails or does not answer in time fails nothing.
    pub const CLOSE_BOUND: Duration = Duration::from_secs(2);

    /// How long a caller that asked the stop waits for the turn to come back before it drops
    /// the stream: [`Self::TURN_BOUND`], then [`Self::CLOSE_BOUND`], then one second for the
    /// backend to hand the turn back (its bounds start when it sees the request, a moment after
    /// the caller made it).
    pub const GRACE: Duration = Self::TURN_BOUND
        .saturating_add(Self::CLOSE_BOUND)
        .saturating_add(Duration::from_secs(1));

    /// A stop not asked, which no backend serves yet (INV-019).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn state(&self) -> std::sync::MutexGuard<'_, StopState> {
        // A panic while the lock was held leaves whole values: the state stays readable.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ask the run to stop, and wake whatever waits for it. `true` when a backend serves a turn
    /// under this stop: it hands the turn back within [`Self::GRACE`]. `false` when none does
    /// (a backend that does not honour a stop, a session not yet prompted or already ended):
    /// nothing will answer, and the caller ends the run its own way. A second request asks
    /// nothing more and answers the same way.
    pub fn request(&self) -> bool {
        let (serving, wakers) = {
            let mut state = self.state();
            state.requested = true;
            (state.serving > 0, std::mem::take(&mut state.wakers))
        };
        wakers.into_iter().for_each(Waker::wake);
        serving
    }

    /// Whether the stop was asked.
    #[must_use]
    pub fn is_requested(&self) -> bool {
        self.state().requested
    }

    /// Resolves once the stop is asked, at once when it already was.
    pub fn requested(&self) -> impl Future<Output = ()> + Send + '_ {
        core::future::poll_fn(move |cx| {
            let mut state = self.state();
            if state.requested {
                return Poll::Ready(());
            }
            if !state.wakers.iter().any(|waker| waker.will_wake(cx.waker())) {
                state.wakers.push(cx.waker().clone());
            }
            Poll::Pending
        })
    }

    /// A backend starts serving a turn under this stop: until the matching [`Self::release`],
    /// a request is its to answer.
    pub fn serve(&self) {
        let mut state = self.state();
        state.serving = state.serving.saturating_add(1);
    }

    /// The backend that called [`Self::serve`] serves no turn any more (its session ended,
    /// however it ended).
    pub fn release(&self) {
        let mut state = self.state();
        state.serving = state.serving.saturating_sub(1);
    }
}

impl core::fmt::Debug for HarnessStop {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let state = self.state();
        f.debug_struct("HarnessStop")
            .field("requested", &state.requested)
            .field("serving", &state.serving)
            .finish()
    }
}

/// Two handles are equal when they are the same stop (clones of one another).
impl PartialEq for HarnessStop {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A request is answered by the backend serving a turn, and only while it serves one.
    #[test]
    fn a_request_says_whether_a_backend_serves_a_turn() {
        let idle = HarnessStop::new();
        assert!(!idle.is_requested());
        assert!(!idle.request(), "no backend serves a turn yet");
        assert!(idle.is_requested(), "the stop stays asked");

        let stop = HarnessStop::new();
        let backend = stop.clone();
        backend.serve();
        assert!(stop.request(), "the serving backend answers");
        assert!(backend.is_requested(), "clones share the stop");
        backend.release();
        assert!(!stop.request(), "a released stop is nobody's to answer");

        let other = HarnessStop::new();
        other.serve();
        other.release();
        other.release();
        other.serve();
        assert!(other.request(), "a release never goes below none");
    }

    /// The waiting future resolves on the request, and at once once it was made.
    #[tokio::test]
    async fn the_request_wakes_what_waits_for_it() {
        let stop = HarnessStop::new();
        let backend = stop.clone();
        let waiting = tokio::spawn(async move { backend.requested().await });
        tokio::task::yield_now().await;
        assert!(!waiting.is_finished(), "nothing was asked yet");
        assert!(!stop.request());
        tokio::time::timeout(Duration::from_secs(5), waiting)
            .await
            .expect("the request wakes the waiting future")
            .expect("the waiting task does not panic");
        tokio::time::timeout(Duration::from_secs(5), stop.requested())
            .await
            .expect("an asked stop resolves at once");
    }

    /// Equality is identity: a clone equals its stop, another stop never does.
    #[test]
    fn a_stop_equals_only_its_clones() {
        let stop = HarnessStop::new();
        assert_eq!(stop, stop.clone());
        assert_ne!(stop, HarnessStop::new());
        assert_eq!(
            format!("{stop:?}"),
            "HarnessStop { requested: false, serving: 0 }"
        );
    }

    /// The grace covers both bounds and the hand-back.
    #[test]
    fn the_grace_is_the_two_bounds_and_the_hand_back() {
        assert_eq!(HarnessStop::TURN_BOUND, Duration::from_secs(5));
        assert_eq!(HarnessStop::CLOSE_BOUND, Duration::from_secs(2));
        assert_eq!(HarnessStop::GRACE, Duration::from_secs(8));
    }
}
