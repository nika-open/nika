// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Standing consent records (spec 10, standing consent): what a record holds and its limits,
//! the world it binds, where it is kept, and when it applies.
//!
//! A record is made only by a separate act of a person (the command that grants it), never
//! here: this module judges and keeps what that act decided. It applies to a gate only where
//! both of its copies agree, it is neither revoked nor expired, the gate shows what it showed,
//! and the run's world hashes as the granting run's did.

mod effect;
pub mod grant;
mod record;
pub mod sidecar;
mod store;
mod world;

pub use effect::{EffectLevel, effect_level};
pub use record::{
    Agents, DEFAULT_AGENT_RUNS, Expiry, Grant, LONGEST_MS, MOST_AGENT_RUNS, NOT_COVERED,
    PROOF_TERMINAL, RECORD_FORMAT, RecordRefused, StandingRecord,
};
pub use store::{COUNT_WINDOW_MS, Count, Standing, StandingStores, StoreError};
pub use world::{
    WorldParts, bound_world, env_digest, fresh_key, keyed, keyed_checksum, workflow_path,
    world_hash,
};

use nika_runtime::approval::standing::StandingHit;

/// The hit a gate takes from the record `id` at `now_ms`: its digest, its world hash, the time
/// it has left and the level it lets through.
#[must_use]
pub fn hit(id: &str, record: &StandingRecord, now_ms: u64) -> StandingHit {
    StandingHit::new(
        id,
        record.world_hash.clone(),
        record.left_seconds(now_ms),
        record.effect_level.as_str(),
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod grant_tests;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
