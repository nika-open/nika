// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Loom models of [`HarnessStop`], the concurrent primitive of this crate (INV-029, ADR-013).
//!
//! The runtime asks the stop from its own task while the backend's driver serves it from
//! another: a request races the guard's creation and its drop, and a future waiting on the
//! stop. These models prove the two claims the clean stop rests on, under every interleaving:
//! a request answers `true` only while a guard is alive, and a future waiting on the stop is
//! always woken by the request, including when the last guard forgets the stored wakers.
//!
//! They drive the stop through its public API only, so they live here, outside `src/`: an
//! L0.5 crate's source spawns nothing, its tests included (hygiene vector 26), and a model
//! needs its threads. Under `RUSTFLAGS="--cfg loom"` the crate's stop is built on Loom's mutex
//! and shared pointer; without that cfg this file is empty:
//!
//! ```bash
//! RUSTFLAGS="--cfg loom" cargo test --locked -p nika-kernel-ai --test loom_stop
//! ```
//!
//! Only the stop's own state is instrumented. This model does not prove that a backend honours
//! the stop, its bounds, or anything a process does.

#![cfg(loom)]

use loom::thread;
use nika_kernel_ai::harness::HarnessStop;

/// A request made while a guard lives answers `true`; one made before the guard existed or
/// after it went answers `false`. The serving thread reads the stop before it serves and
/// after: a request it saw before serving was made before the guard, so it answered `false`.
#[test]
fn a_request_answers_true_only_while_a_guard_is_alive() {
    loom::model(|| {
        let stop = HarnessStop::new();
        let server = stop.clone();

        let t = thread::spawn(move || {
            let before = server.is_requested();
            let guard = server.serve();
            drop(guard);
            before
        });
        let answered = stop.request();
        let asked_before_serving = t.join().unwrap();

        if asked_before_serving {
            assert!(!answered, "a request made before the guard answered true");
        }
        assert!(!stop.request(), "no guard lives after the join");
    });
}

/// A guard held across the whole race is always seen: the request answers `true`.
#[test]
fn a_guard_held_across_the_request_is_always_seen() {
    loom::model(|| {
        let stop = HarnessStop::new();
        let guard = stop.serve();
        let asker = stop.clone();

        let t = thread::spawn(move || asker.request());
        let second = stop.serve();
        drop(second);
        assert!(t.join().unwrap(), "a live guard went unseen");
        drop(guard);
    });
}

/// A serving future waiting on the stop is woken by the request, whichever runs first.
#[test]
fn a_serving_waiter_is_always_woken() {
    loom::model(|| {
        let stop = HarnessStop::new();
        let waiter = stop.clone();

        let t = thread::spawn(move || {
            let _guard = waiter.serve();
            loom::future::block_on(waiter.requested());
        });
        let _ = stop.request();
        t.join().unwrap();
    });
}

/// A waiter that holds no guard is still woken when the last guard goes and forgets the
/// stored wakers in the middle of the race: it registers again, and the request wakes it.
#[test]
fn a_waiter_survives_the_last_guard_forgetting_the_wakers() {
    loom::model(|| {
        let stop = HarnessStop::new();
        let guard = stop.serve();
        let waiter = stop.clone();

        let waiting = thread::spawn(move || loom::future::block_on(waiter.requested()));
        let releasing = thread::spawn(move || drop(guard));
        releasing.join().unwrap();
        let _ = stop.request();
        waiting.join().unwrap();
    });
}
