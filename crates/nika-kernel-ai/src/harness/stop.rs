// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A stop asked of a delegated run, apart from dropping its stream: [`HarnessStop`], whose own
//! documentation holds the contract, and [`HarnessServing`], a backend's hold on it.
//!
//! Executor-free like the rest of this seam: one mutex and the wakers of the futures that wait
//! on the stop, no runtime. Under `cfg(loom)` the mutex and the shared pointer are Loom's, so
//! the same type runs in the crate's Loom model (`tests/loom_stop.rs`).

use core::future::Future;
use core::task::{Poll, Waker};
use core::time::Duration;
use std::sync::PoisonError;

#[cfg(not(loom))]
use std::sync::{Arc, Mutex, MutexGuard};

#[cfg(loom)]
use loom::sync::{Arc, Mutex, MutexGuard};

/// A stop asked of a delegated run, apart from dropping its stream. Clones share one stop: the
/// caller keeps one, the request carries another ([`super::HarnessRequest::stop`]).
///
/// Dropping a run's stream ends it at once: the backend's process and everything it started go
/// with the stream, and what the agent had written is lost. A caller that wants the turn back
/// asks the stop instead.
///
/// - **Serving.** A backend that honours the stop holds a [`HarnessServing`] guard
///   ([`Self::serve`]) while a turn of its session is in flight, until it returns, however it
///   returns: dropping the guard releases it.
/// - **Asking.** [`Self::request`] asks the stop, once and for good, and wakes every future
///   waiting on [`Self::requested`]. It answers whether a guard is alive. `true`: a backend
///   serves a turn and hands it back within [`Self::GRACE`]. `false`: nothing serves one (a
///   backend that does not know the field, a session not yet prompted, a session already
///   ended), nothing will answer, and the caller drops the stream as it would have.
/// - **On the request,** the serving backend calls the turn off, answers every permission ask
///   still pending as cancelled, waits at most [`Self::TURN_BOUND`] for the turn to end, sends
///   no further prompt, closes the session within [`Self::CLOSE_BOUND`] when the agent can
///   close one, and hands back the turn, its stop reason and the text it received, as the
///   terminal beat of the stream. The caller waits [`Self::GRACE`] for that beat before it
///   drops the stream, which then ends whatever is left.
/// - **Once asked,** a stop opens no new session: a consumer starts none under an asked stop,
///   and fails its attempt at once instead.
#[derive(Clone)]
#[non_exhaustive]
pub struct HarnessStop(Arc<Mutex<StopState>>);

#[derive(Default)]
struct StopState {
    /// The stop was asked; it stays asked.
    requested: bool,
    /// How many [`HarnessServing`] guards are alive.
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
        Self(Arc::new(Mutex::new(StopState::default())))
    }

    fn state(&self) -> MutexGuard<'_, StopState> {
        // A panic while the lock was held leaves whole values: the state stays readable.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ask the run to stop, and wake whatever waits for it. `true` when a [`HarnessServing`]
    /// guard is alive: its backend hands the turn back within [`Self::GRACE`]. `false` when none
    /// is: nothing will answer, and the caller ends the run its own way. A second request asks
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

    /// A backend starts serving a turn under this stop: while the guard lives, a request is its
    /// to answer. Owned and `Send`, so it can be held across awaits; dropping it releases it.
    #[must_use = "a stop is served only while its guard lives"]
    pub fn serve(&self) -> HarnessServing {
        let mut state = self.state();
        state.serving = state.serving.saturating_add(1);
        HarnessServing { stop: self.clone() }
    }
}

impl Default for HarnessStop {
    fn default() -> Self {
        Self::new()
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

/// A backend's hold on a [`HarnessStop`] while it serves a turn ([`HarnessStop::serve`]).
/// Dropping it releases the hold. When the last hold goes, the futures still waiting on the
/// stop are woken and forgotten: each one polled again registers anew, so none is lost and
/// none is kept for a turn that ended.
#[derive(Debug)]
#[non_exhaustive]
#[must_use = "a stop is served only while its guard lives"]
pub struct HarnessServing {
    stop: HarnessStop,
}

impl Drop for HarnessServing {
    fn drop(&mut self) {
        let wakers = {
            let mut state = self.stop.state();
            state.serving = state.serving.saturating_sub(1);
            if state.serving == 0 {
                std::mem::take(&mut state.wakers)
            } else {
                Vec::new()
            }
        };
        wakers.into_iter().for_each(Waker::wake);
    }
}

// Not under `cfg(loom)`: Loom's mutex is only usable inside a Loom model.
#[cfg(test)]
#[cfg(not(loom))]
mod tests {
    use core::task::Context;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// A waker that counts its wakes: a test polls the stop's future by hand and sees the wake
    /// itself, with no executor and no task.
    #[derive(Default)]
    struct Wakes(AtomicUsize);

    impl std::task::Wake for Wakes {
        fn wake(self: Arc<Self>) {
            self.wake_by_ref();
        }

        fn wake_by_ref(self: &Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// A counting waker and the tally it keeps.
    fn counted() -> (Arc<Wakes>, Waker) {
        let tally = Arc::new(Wakes::default());
        let waker = Waker::from(Arc::clone(&tally));
        (tally, waker)
    }

    /// How many times the waker of `tally` was woken.
    fn woken(tally: &Wakes) -> usize {
        tally.0.load(Ordering::SeqCst)
    }

    /// A request is answered by the backend serving a turn, and only while its guard lives.
    #[test]
    fn a_request_says_whether_a_backend_serves_a_turn() {
        let idle = HarnessStop::new();
        assert!(!idle.is_requested());
        assert!(!idle.request(), "no backend serves a turn yet");
        assert!(idle.is_requested(), "the stop stays asked");

        let stop = HarnessStop::new();
        let backend = stop.clone();
        let guard = backend.serve();
        assert!(stop.request(), "the serving backend answers");
        assert!(backend.is_requested(), "clones share the stop");
        drop(guard);
        assert!(!stop.request(), "a released stop is nobody's to answer");

        let other = HarnessStop::new();
        let (first, second) = (other.serve(), other.serve());
        drop(first);
        assert!(other.request(), "one guard of two still serves");
        drop(second);
        assert!(!other.request(), "the last guard released it");
    }

    /// The guard can cross an await on a multithreaded runtime.
    #[test]
    fn the_guard_is_owned_and_send() {
        fn send<T: Send + 'static>(_: &T) {}
        let guard = HarnessStop::new().serve();
        send(&guard);
    }

    /// The waiting future is woken by the request and then resolves, and resolves at once once
    /// the request was made. The request takes the wakers it wakes, and a ready poll stores none.
    #[test]
    fn the_request_wakes_what_waits_for_it() {
        let stop = HarnessStop::new();
        let backend = stop.clone();
        let (tally, waker) = counted();
        let mut cx = Context::from_waker(&waker);
        let mut waiting = std::pin::pin!(backend.requested());
        assert!(
            waiting.as_mut().poll(&mut cx).is_pending(),
            "nothing was asked yet"
        );
        assert_eq!(stop.state().wakers.len(), 1, "the waiter registered");
        assert_eq!(woken(&tally), 0, "nothing woke it yet");
        assert!(!stop.request());
        assert_eq!(woken(&tally), 1, "the request woke the waiting future");
        assert!(
            stop.state().wakers.is_empty(),
            "the request took the wakers it woke"
        );
        assert!(
            waiting.as_mut().poll(&mut cx).is_ready(),
            "woken, it resolves"
        );
        let asked = std::pin::pin!(stop.requested()).poll(&mut cx);
        assert!(asked.is_ready(), "an asked stop resolves at once");
        assert!(
            stop.state().wakers.is_empty(),
            "a ready poll registers nothing"
        );
        assert_eq!(woken(&tally), 1, "nothing woke it again");
    }

    /// A waiter polled again while pending, as a select loop does, is stored once; another
    /// waiter is stored beside it, and the request wakes each of them once.
    #[test]
    fn a_waiter_is_stored_once_however_often_it_is_polled() {
        let stop = HarnessStop::new();
        let (tally, waker) = counted();
        let mut cx = Context::from_waker(&waker);
        let mut waiting = std::pin::pin!(stop.requested());
        assert!(waiting.as_mut().poll(&mut cx).is_pending());
        assert!(waiting.as_mut().poll(&mut cx).is_pending());
        assert_eq!(
            stop.state().wakers.len(),
            1,
            "polled twice, it is stored once"
        );

        let (other_tally, other_waker) = counted();
        let mut other_cx = Context::from_waker(&other_waker);
        let mut other = std::pin::pin!(stop.requested());
        assert!(other.as_mut().poll(&mut other_cx).is_pending());
        assert_eq!(
            stop.state().wakers.len(),
            2,
            "another waiter is stored beside it"
        );

        assert!(!stop.request());
        assert_eq!(woken(&tally), 1, "the request woke the first waiter once");
        assert_eq!(woken(&other_tally), 1, "and the other once");
    }

    /// When the last guard goes, the stored wakers are woken and dropped; a guard that is not the
    /// last leaves them stored and asleep. A waiter that is still pending registers again and is
    /// still woken by the request.
    #[test]
    fn the_last_guard_forgets_the_wakers_without_losing_a_waiter() {
        let stop = HarnessStop::new();
        let backend = stop.clone();
        let (first, last) = (stop.serve(), stop.serve());
        let (tally, waker) = counted();
        let mut cx = Context::from_waker(&waker);
        let mut waiting = std::pin::pin!(backend.requested());
        assert!(
            waiting.as_mut().poll(&mut cx).is_pending(),
            "nothing was asked yet"
        );
        assert_eq!(stop.state().wakers.len(), 1, "the waiter registered");
        drop(first);
        assert_eq!(
            stop.state().wakers.len(),
            1,
            "a guard of two leaves it stored"
        );
        assert_eq!(woken(&tally), 0, "a guard of two leaves it asleep");
        drop(last);
        assert_eq!(stop.state().wakers.len(), 0, "the last guard forgot it");
        assert_eq!(woken(&tally), 1, "the last guard woke it as it forgot it");
        assert!(
            waiting.as_mut().poll(&mut cx).is_pending(),
            "woken, it is still pending"
        );
        assert_eq!(
            stop.state().wakers.len(),
            1,
            "polled again, it registered anew"
        );
        assert!(!stop.request());
        assert_eq!(woken(&tally), 2, "the request still woke the waiter");
        assert!(
            waiting.as_mut().poll(&mut cx).is_ready(),
            "woken, it resolves"
        );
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
