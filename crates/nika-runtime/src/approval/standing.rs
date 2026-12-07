// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Standing consent: the one exception to fresh consent (spec 10 §The two judges that remain).
//!
//! A person may let a gate's affirmative decision stand for later runs of the unchanged workflow.
//! The runtime names no record and no store: the door that starts a run hands it one
//! [`StandingConsent`], and a confirm gate asks it only where a person would otherwise be asked
//! (no answer supplied, no `default:`, not a resumed run). A gate passed on a record mints its own
//! ticket, takes the ticket's affirmative decision from the record with the source
//! [`SOURCE`], and attests the reuse in a `consent_reused` frame beside `approval_decided`.

use std::fmt;
use std::sync::Arc;

/// The `approval_decided` source of a decision taken from a standing consent record.
pub const SOURCE: &str = "standing";

/// The record that lets one gate through, as the gate attests it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct StandingHit {
    /// The record's digest.
    pub record: String,
    /// The world hash the record binds.
    pub world_hash: String,
    /// Seconds before the record expires; `None` for a record that carries no expiry.
    pub expires_in_seconds: Option<u64>,
    /// The effect level the record lets through (`reads_only` · `writes_inside` ·
    /// `writes_outside` · `sends_out` · `launches_programs`).
    pub effect_level: String,
}

impl StandingHit {
    /// A record that applies to a gate.
    #[must_use]
    pub fn new(
        record: impl Into<String>,
        world_hash: impl Into<String>,
        expires_in_seconds: Option<u64>,
        effect_level: impl Into<String>,
    ) -> Self {
        Self {
            record: record.into(),
            world_hash: world_hash.into(),
            expires_in_seconds,
            effect_level: effect_level.into(),
        }
    }
}

/// What a gate asks a standing consent lookup: the step, and the hash of what it would show. The
/// field set may grow (a later member stays readable by an older lookup).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct StandingQuery {
    /// The gate's step.
    pub step: String,
    /// The hash of the canonical content the gate would show (its ticket's content hash).
    pub shown_hash: String,
}

impl StandingQuery {
    /// The query of one gate.
    #[must_use]
    pub fn new(step: impl Into<String>, shown_hash: impl Into<String>) -> Self {
        Self {
            step: step.into(),
            shown_hash: shown_hash.into(),
        }
    }
}

/// Answers the record that applies to a gate, if any.
pub type StandingLookup = Arc<dyn Fn(&StandingQuery) -> Option<StandingHit> + Send + Sync>;

/// The standing consent one run may use, handed to it by the door that starts it.
#[derive(Clone)]
#[non_exhaustive]
pub struct StandingConsent {
    lookup: StandingLookup,
}

impl StandingConsent {
    /// Standing consent answered by `lookup`.
    #[must_use]
    pub fn new(lookup: StandingLookup) -> Self {
        Self { lookup }
    }

    /// The record that applies to `step` showing `shown_hash`, if any.
    pub(crate) fn hit(&self, step: &str, shown_hash: &str) -> Option<StandingHit> {
        (self.lookup)(&StandingQuery::new(step, shown_hash))
    }
}

impl fmt::Debug for StandingConsent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StandingConsent").finish_non_exhaustive()
    }
}
