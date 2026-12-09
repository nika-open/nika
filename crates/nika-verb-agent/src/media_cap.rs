// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The run's cost cap as an `agent:` loop's paid media tool calls meet it
//! (C-D3). The loop starts from what the cap left when its task dispatched
//! (a snapshot of the run's ledger) and charges, as it goes, everything it
//! spends that the ledger only debits once the task returns: its model turns
//! at their known estimate, its returned tool calls at their reported spend,
//! and the floors of the paid media calls still in flight. One turn's calls
//! run concurrently, so each one judged holds its floor until it returns: a
//! model batching image calls cannot spend the same remainder twice. A paid
//! call that billed without a figure stays charged at its floor, and from
//! then on a call billed only from the usage it reports is refused.
//!
//! The snapshot is per task: concurrent tasks of the run (fan-out items,
//! wave siblings) each judge their own loop against it, as text siblings in
//! flight do.
//!
//! An `mcp:` call meets the cap by its reading (spec 02 §The cost of an MCP
//! call): one whose price is not usable fails the loop before any call of its turn
//! is sent ([`MediaAllowance::unpriced_mcp_call`] · `NIKA-AGENT-008`), never
//! fed back; a priced one is charged its price when it returns. Each call of
//! a turn is read once, and its dispatch counts that reading
//! ([`MediaAllowance::reading_of`]).

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use nika_types::cost::InferenceCall;
use nika_verb_invoke::McpReading;

/// What the run's cost cap leaves this loop's paid media calls.
pub(crate) struct MediaAllowance {
    /// The run's USD left under its cap when the task dispatched · `None`:
    /// the run has no cap, and nothing is judged.
    cap: Option<f64>,
    charged: Mutex<Charged>,
    /// The readings of the current turn's `mcp:` calls, by tool name.
    readings: Mutex<BTreeMap<String, McpReading>>,
}

#[derive(Default)]
struct Charged {
    /// The loop's model turns so far, at their known estimates.
    turns: f64,
    /// The loop's paid calls that returned: their reported spend, or the
    /// floor of one that billed without a figure.
    tools: f64,
    /// The floors held by the paid calls in flight.
    held: f64,
    /// A paid call billed without a figure.
    unread: bool,
}

/// One admitted paid media call's hold on the allowance: its floor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Held(f64);

impl MediaAllowance {
    /// The allowance of a loop whose task dispatched with `cap` left.
    pub(crate) fn new(cap: Option<f64>) -> Self {
        Self {
            cap,
            charged: Mutex::new(Charged::default()),
            readings: Mutex::new(BTreeMap::new()),
        }
    }

    fn charged(&self) -> std::sync::MutexGuard<'_, Charged> {
        self.charged.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Charge the loop's model turns so far (`calls`, every provider
    /// round-trip of the loop) before its next tools meet the cap: their
    /// known estimates, an unpriced one adding nothing it could claim.
    pub(crate) fn after_turns(&self, calls: &[InferenceCall]) -> &Self {
        let turns = calls
            .iter()
            .filter_map(InferenceCall::known_estimate)
            .map(nika_types::cost::Cost::to_usd_f64)
            .sum();
        self.charged().turns = turns;
        self
    }

    /// Judge tool call `name` with `args` before its request: `Ok(Some)`
    /// admits a paid media call, holding its floor until [`Self::settle`];
    /// `Ok(None)` is no cap or no paid media call; `Err` is the refusal fed
    /// back to the model (NIKA-1704), nothing sent, nothing billed.
    pub(crate) fn admit(
        &self,
        name: &str,
        args: &serde_json::Value,
    ) -> Result<Option<Held>, String> {
        let Some(cap) = self.cap else {
            return Ok(None);
        };
        let mut charged = self.charged();
        let left = (cap - charged.turns - charged.tools - charged.held).max(0.0);
        match nika_check::analyzer::media_cap_hold(name, args, left, charged.unread) {
            Ok(Some(floor)) => {
                charged.held += floor;
                Ok(Some(Held(floor)))
            }
            Ok(None) => Ok(None),
            Err(refusal) => Err(feedback(name, &refusal, left)),
        }
    }

    /// Read each of one turn's tool calls (`names`) once (`reading`: `None`
    /// for a tool that is not an `mcp:` one), keeping the readings for their
    /// dispatches, and name the first the cap refuses before any of them is
    /// sent: an `mcp:` call whose price its reading cannot hold. `None` with
    /// no cap, or when the turn holds no such call.
    pub(crate) fn unpriced_mcp_call<'n>(
        &self,
        names: impl IntoIterator<Item = &'n str>,
        reading: impl Fn(&str) -> Option<McpReading>,
    ) -> Option<&'n str> {
        let mut readings = self.readings.lock().unwrap_or_else(PoisonError::into_inner);
        readings.clear();
        let mut refused = None;
        for name in names {
            let Some(read) = reading(name) else { continue };
            if self.cap.is_some() && refused.is_none() && read.refused_under_a_cap() {
                refused = Some(name);
            }
            readings.insert(name.to_owned(), read);
        }
        refused
    }

    /// The reading this turn took of `mcp:` call `name` before any of its
    /// calls was sent (`None` for any other tool): the loop dispatches only
    /// the calls of the turn [`Self::unpriced_mcp_call`] read.
    pub(crate) fn reading_of(&self, name: &str) -> Option<McpReading> {
        let readings = self.readings.lock().unwrap_or_else(PoisonError::into_inner);
        readings.get(name).cloned()
    }

    /// A tool call returned: `cost` its spend as the loop reads it (a billed
    /// media builtin's own figure or a failed call's billed part, never
    /// another tool's own figure), and an admitted paid media call (`held`)
    /// releases its floor, which stays charged when it billed without a
    /// figure (`unread`).
    pub(crate) fn settle(&self, held: Option<Held>, cost: Option<f64>, unread: bool) {
        let mut charged = self.charged();
        charged.tools += cost.unwrap_or(0.0);
        if let Some(Held(floor)) = held {
            charged.held = (charged.held - floor).max(0.0);
            if unread {
                charged.tools += floor;
                charged.unread = true;
            }
        }
    }
}

/// The refusal a capped loop feeds back, so the model can pick another
/// provider or model: an unpriced call names what the catalog prices.
fn feedback(name: &str, refusal: &nika_check::analyzer::MediaCapRefusal<'_>, left: f64) -> String {
    let refused = "NIKA-1704 · refused before the media request, nothing was sent";
    let why = refusal.reason(name, left);
    match refusal {
        nika_check::analyzer::MediaCapRefusal::Unpriced { .. } => format!(
            "{refused}: {why}. {}.",
            nika_check::analyzer::media_cap_remedy()
        ),
        _ => format!("{refused}: {why}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const IMAGE: &str = "nika:image_generate";

    fn low() -> serde_json::Value {
        json!({ "provider": "openai", "size": "1024x1024", "quality": "low", "prompt": "a star" })
    }

    #[test]
    fn concurrent_calls_cannot_spend_the_same_remainder() {
        let allowance = MediaAllowance::new(Some(0.01));
        let first = allowance.admit(IMAGE, &low()).expect("fits").expect("held");
        let second = allowance
            .admit(IMAGE, &low())
            .expect_err("the first holds $0.006");
        assert!(second.contains("$0.004000 left"), "{second}");
        allowance.settle(Some(first), Some(0.00821), false);
        let third = allowance.admit(IMAGE, &low()).expect_err("$0.00179 left");
        assert!(third.contains("costs at least $0.006000"), "{third}");
    }

    #[test]
    fn a_call_billed_without_a_figure_stays_charged_and_blinds_usage_billing() {
        let allowance = MediaAllowance::new(Some(1.0));
        let held = allowance.admit(IMAGE, &low()).expect("fits").expect("held");
        allowance.settle(Some(held), None, true);
        let flare = json!({ "model": "gpt-image-2.5-flare", "prompt": "a star" });
        let refused = allowance
            .admit(IMAGE, &flare)
            .expect_err("no floor, unread");
        assert!(refused.contains("billed without a figure"), "{refused}");
        assert!(allowance.admit(IMAGE, &low()).expect("fits").is_some());
    }

    /// Under a cap, the first `mcp:` call of a turn whose price cannot hold is
    /// the refused one, whatever its place; every other call, one no price is
    /// known for included, and a loop with no cap are never refused.
    #[test]
    fn an_unsound_mcp_price_is_refused_under_a_cap_only() {
        let price =
            |usd| nika_verb_invoke::McpPrice::new(usd, "https://example.test", "2026-12-04");
        let plane = |name: &str| {
            let server = name.strip_prefix("mcp:")?.split('/').next()?;
            Some(match server {
                "jailed" => McpReading::Local,
                "priced" => McpReading::Priced(price(0.01)),
                "free" => McpReading::DeclaredFree(price(0.0)),
                "unsound" | "other" => McpReading::Priced(price(-1.0)),
                _ => McpReading::Unpriced,
            })
        };
        let turn = [
            "nika:read",
            "mcp:jailed/t",
            "mcp:priced/t",
            "mcp:free/t",
            "mcp:remote/t",
            "mcp:unsound/t",
            "mcp:other/t",
        ];
        let capped = MediaAllowance::new(Some(1.0));
        assert_eq!(capped.unpriced_mcp_call(turn, plane), Some("mcp:unsound/t"));
        assert_eq!(
            capped.unpriced_mcp_call(turn[..5].iter().copied(), plane),
            None
        );
        let uncapped = MediaAllowance::new(None);
        assert_eq!(uncapped.unpriced_mcp_call(turn, plane), None);
        // Each call of the turn is read once, cap or not, for its dispatch.
        assert_eq!(uncapped.reading_of("mcp:jailed/t"), Some(McpReading::Local));
        assert_eq!(
            uncapped.reading_of("mcp:remote/t"),
            Some(McpReading::Unpriced)
        );
        assert_eq!(uncapped.reading_of("nika:read"), None);
        uncapped.unpriced_mcp_call(["mcp:free/t"], plane);
        assert_eq!(uncapped.reading_of("mcp:jailed/t"), None, "a new turn");
    }

    #[test]
    fn no_cap_and_unmetered_media_are_never_judged() {
        let free = MediaAllowance::new(None);
        assert_eq!(free.admit(IMAGE, &low()), Ok(None));
        let capped = MediaAllowance::new(Some(0.0));
        let mock = json!({ "provider": "mock", "prompt": "a star" });
        assert_eq!(capped.admit(IMAGE, &mock), Ok(None));
        assert_eq!(capped.admit("nika:read", &json!({ "path": "x" })), Ok(None));
    }
}
