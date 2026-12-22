// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The errors a task settles with, in the words the journal keeps.
//!
//! Every resolved secret value in an error's message and details is masked before anything reads
//! the record. `settle::settle` does it for every task, so the record, the run's settlement, the
//! frame and a later task hold one text. A cleanup and a recovery that waits read an error before
//! its task settles: it is masked for them first. A dispatch masks its own failure the same way
//! (`dispatch::masked`).

use std::collections::BTreeMap;

use serde_json::Value;

use super::{RunResult, SettleAs};
use crate::record::TaskErrorRecord;
use crate::secret::HeldSecrets;

/// The detail that names a stopped call, in the engine's own words: the run's ledger holds the
/// same, and the settlement reads the two as one.
const STOPPED_CALL: &str = "stopped_call";

/// Mask every one of `held` in the texts of `error`: its message and its details, but
/// [`STOPPED_CALL`].
pub(crate) fn mask_error(error: &mut TaskErrorRecord, held: &HeldSecrets) {
    if let std::borrow::Cow::Owned(masked) = held.mask_message(&error.message) {
        error.message = masked;
    }
    for (name, value) in error.details.iter_mut().flatten() {
        if name != STOPPED_CALL {
            held.scrub(value);
        }
    }
}

impl RunResult {
    /// Mask the texts of every error this result carries.
    pub(crate) fn mask_errors(&mut self, held: &HeldSecrets) {
        for error in self.errors_mut() {
            mask_error(error, held);
        }
    }

    /// [`Self::mask_errors`] with the values `secrets` names, asked for only when there is an
    /// error.
    pub(crate) fn mask_errors_with(&mut self, secrets: impl FnOnce() -> BTreeMap<String, Value>) {
        mask_all(self.errors_mut(), secrets);
    }

    /// Every error this result carries.
    pub(super) fn errors_mut(&mut self) -> Vec<&mut TaskErrorRecord> {
        match self {
            Self::Failed { error, .. } | Self::SkippedWithError { error, .. } => vec![error],
            Self::Success { recovered_from, .. } => recovered_from.iter_mut().collect(),
            Self::OperatorCancelled(stopped) => vec![&mut stopped.record],
            Self::PendingRecovery(pending) => {
                vec![&mut pending.render_error, &mut pending.failed.record]
            }
        }
    }
}

impl SettleAs {
    /// Mask the texts of every error the task settles with; `secrets` is asked for only when there
    /// is one.
    pub(crate) fn mask_errors_with(&mut self, secrets: impl FnOnce() -> BTreeMap<String, Value>) {
        let errors = match self {
            Self::FailedBeforeStart { error, .. } => vec![error],
            Self::Ran(ran) => ran.result.errors_mut(),
            Self::Reevaluated(again) => {
                let mut errors = vec![&mut again.recovered_from];
                errors.extend(again.settled.as_mut().err());
                errors
            }
            Self::Cancelled { .. } | Self::SkippedGate { .. } | Self::CacheHit { .. } => Vec::new(),
        };
        mask_all(errors, secrets);
    }
}

fn mask_all(errors: Vec<&mut TaskErrorRecord>, secrets: impl FnOnce() -> BTreeMap<String, Value>) {
    if errors.is_empty() {
        return;
    }
    let held = HeldSecrets::new(&secrets());
    for error in errors {
        mask_error(error, &held);
    }
}
