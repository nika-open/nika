// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The run's LAWS — what a run obeys before and after it executes, none of
//! which dispatches a task (ADR-127 · the nika-runtime size-cap member
//! split): the one-voice error, the typed contracts, the public record
//! mirror, the input origins, the values known before the first task, the facts
//! of a run, the task definition and the journaled priors a
//! resume compares, the engine identity, the record integrity,
//! the retry backoff arithmetic, the secret custody, the sandbox verdict, the
//! received-image room, the event stamp seams, a case file's samples and the answers a
//! run did not use. `nika-runtime` re-exports every item
//! at its historical path; this crate is the `nika-runtime` unit's second
//! member, never a new architectural unit. `stack` is the one item without a
//! historical path: the same-thread stack mechanics the runtime's child call
//! imports privately.

#![forbid(unsafe_code)]

pub mod approval;
#[cfg(test)]
#[path = "../../nika-runtime/build_support.rs"]
mod build_support;
pub mod canonical;
pub mod contract;
pub mod definition;
pub mod errors;
pub mod identity;
pub mod image_room;
pub mod integrity;
pub mod known_values;
pub mod origins;
pub mod prior;
pub mod resume_fields;
pub mod retry;
pub mod run_facts;
pub mod samples;
pub mod sandbox_select;
pub mod secret;
pub mod stack;
pub mod stamp;
pub mod unused_answers;
pub mod witness;

pub use nika_dataflow::{expr, jq, record};
pub use stamp::{DeterministicStamper, EventSink, Stamper, SystemStamper, VecSink};
