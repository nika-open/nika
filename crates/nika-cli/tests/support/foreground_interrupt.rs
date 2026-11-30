// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A PTY child starts with `SIGINT` at its default action, as a shell with job
//! control starts a program in the foreground of a terminal.
//!
//! A launcher without job control (`cmd &` in a script, a lane run in the
//! background) starts the test process with `SIGINT` ignored. `exec` keeps an
//! ignored signal, so the child inherited it and the line discipline's
//! `Ctrl+C` never ended it: the proof waited out its expect window (30 s,
//! 120 s) and failed, then passed when run again from a terminal. `exec`
//! resets a caught signal to its default, so the driver catches `SIGINT` once,
//! before its first spawn, with a handler that takes the default action. A
//! driver started with `SIGINT` ignored therefore gains that default action
//! itself: an explicit `kill -INT` now ends it.

use std::sync::Arc;
use std::sync::Once;
use std::sync::atomic::AtomicBool;

/// Every child spawned from now on starts with `SIGINT` at its default action.
pub(crate) fn for_children() {
    static CAUGHT: Once = Once::new();
    CAUGHT.call_once(|| {
        signal_hook::flag::register_conditional_default(
            signal_hook::consts::SIGINT,
            Arc::new(AtomicBool::new(true)),
        )
        .expect("SIGINT caught with its default action");
    });
}
