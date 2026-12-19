// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! I/O traits — filesystem, HTTP, shell process, blob storage, clock, command sandbox — and
//! the frame and text-region DTOs a vision model reads (`screen` · `ocr`).
//!
//! Future sub-crate: `nika-kernel-io` (when kernel exceeds 10k LOC or 50 traits).

pub mod blob;
pub mod clock;
pub mod command_sandbox;
pub mod fs;
pub mod http;
pub mod ocr;
pub mod process;
pub mod screen;
