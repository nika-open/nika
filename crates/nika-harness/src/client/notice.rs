// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! An adapter's session notices on the agent path. Each notice of this session is counted for
//! its turn and, up to `HarnessNotice::MAX_SURFACED_PER_TURN`, surfaced as its own event with its
//! texts as `wire::notice` reads them (as received but for a host's label repeated on the
//! description's lines); past the bound it is counted without its texts being read. None is
//! ever part of the turn's text, and none starts, ends or splits one of its messages. A
//! one-shot profile accepts a notice and surfaces none (`authoring::acp`).

use nika_kernel::ai::harness::{HarnessEvent, HarnessNotice};
use serde_json::Value;

use super::Driver;
use crate::wire;

impl<R, W> Driver<R, W> {
    /// A `notice` update of this session on the agent path, before the prompt or during a
    /// turn: counted, and surfaced while the turn has received no more than the bound. Any other
    /// update, and a notice without a title, does nothing here.
    pub(super) async fn agent_notice(&mut self, update: &Value) {
        if !wire::is_notice(update) {
            return;
        }
        if self.turn.notice() <= HarnessNotice::MAX_SURFACED_PER_TURN
            && let Some(notice) = wire::notice(update)
        {
            let _ = self
                .event_tx
                .send(Ok(HarnessEvent::Notice { notice }))
                .await;
        }
    }
}

#[cfg(test)]
mod tests;
