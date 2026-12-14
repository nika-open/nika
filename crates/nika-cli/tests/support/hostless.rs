// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A `nika` a test starts with the host switch and the OS keychain off, whatever launched the
//! suite.
//!
//! Cargo gives every test `NIKA_HARNESS_HOSTS=off` through `.cargo/config.toml`, but a test
//! binary started outside Cargo inherits its launcher's environment instead. With the switch off
//! the product starts no host program (`crates/nika-harness/src/hosts.rs`), so the command built
//! here sets it on the child itself; a test about a host starts its own stub and does not use it.
//! The keychain is off the same way: a run that seals nothing reads the keychain item's
//! attributes to say why, and a suite never asks the login keychain of the machine it runs on. A
//! test about the keychain sets `NIKA_KEYCHAIN` itself, after this.

use std::ffi::OsStr;

/// `program` (a `nika`, or a shell that `exec`s one) with the host switch and the keychain off.
/// Built first, so the test's own environment still comes on top.
#[allow(clippy::disallowed_types)] // the suite's own child process, as every caller's
pub(crate) fn command(program: impl AsRef<OsStr>) -> std::process::Command {
    let mut command = std::process::Command::new(program);
    command
        .env("NIKA_HARNESS_HOSTS", "off")
        .env("NIKA_KEYCHAIN", "off");
    command
}
