// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A host's typed activity, each returned call with what it settled: the requests the
//! preparation scope active on the reporting thread returned since the last call ended, read
//! from that scope's own journal ([`PreparationCosts::active_settled`]). A call whose returned
//! requests all settled at a known estimate is priced at their sum; one with a request that
//! returned without a price is unpriced; a call that settled nothing, or one reported off the
//! driver's thread, states no cost. The sum of every priced call is the scope's known
//! subtotal: nothing is counted twice or invented. A display estimate, never billing.

use std::sync::{Arc, Mutex};

use nika_providers::authoring::preparation::{PreparationCosts, SettledCalls};
use nika_types::cost::Cost;

use nika_onboard::activity::{Activity, ActivityHook, CallCost, CallState};

/// `hook`, its finished calls priced as their scope settled them.
#[must_use]
pub fn calls(hook: ActivityHook) -> ActivityHook {
    let last: Mutex<Option<SettledCalls>> = Mutex::new(None);
    Arc::new(move |activity: &Activity| {
        let ended = (activity.call.as_ref())
            .filter(|call| call.cost.is_none())
            .is_some_and(|call| matches!(call.state, CallState::Finished | CallState::Cancelled));
        let Some(now) = ended.then(PreparationCosts::active_settled).flatten() else {
            return hook(activity);
        };
        let before = match last.lock() {
            Ok(mut last) => last.replace(now.clone()),
            Err(poisoned) => poisoned.into_inner().replace(now.clone()),
        };
        let finished =
            (activity.call.as_ref()).is_some_and(|call| call.state == CallState::Finished);
        match settled_between(before.as_ref(), &now).filter(|_| finished) {
            Some(cost) => hook(&priced(activity, cost, &now)),
            None => hook(activity),
        }
    })
}

/// The finished call `activity` reports, with what it cost and, in its words, what its scope
/// settled so far (live test, 2026-12-21: thirty-seven minutes and $1.65 of preparation, and no
/// amount said before the end).
fn priced(activity: &Activity, cost: CallCost, now: &SettledCalls) -> Activity {
    let mut priced = activity.clone();
    priced.call = priced.call.map(|mark| mark.costing(cost));
    if let Some(spent) = spent(now) {
        priced.note = format!("{} · {spent}", priced.note);
    }
    priced
}

/// What `now` says was spent, in words: the known estimates, with the calls that returned no
/// price counted beside them. `None` while no amount is known: nothing is said to be free.
fn spent(now: &SettledCalls) -> Option<String> {
    let known = Cost::new(now.known_nano_usd).to_usd_f64();
    let unpriced = match now.unpriced {
        0 => String::new(),
        1 => " + 1 call with no known price".to_owned(),
        calls => format!(" + {calls} calls with no known price"),
    };
    (now.known_nano_usd > 0).then(|| {
        let known = crate::ceilings::usd(known);
        format!("~{known} spent preparing since this Session opened{unpriced}")
    })
}

/// What settled between two readings of one scope: unpriced when a request returned without a
/// price, else priced at what the known estimates added; nothing when nothing settled. A reading
/// of another scope (or the first one) counts from that scope's start.
fn settled_between(before: Option<&SettledCalls>, now: &SettledCalls) -> Option<CallCost> {
    let (known, unpriced) = match before.filter(|before| before.scope == now.scope) {
        Some(before) => (
            now.known_nano_usd.saturating_sub(before.known_nano_usd),
            now.unpriced.saturating_sub(before.unpriced),
        ),
        None => (now.known_nano_usd, now.unpriced),
    };
    if unpriced > 0 {
        Some(CallCost::Unpriced)
    } else if known > 0 {
        Some(CallCost::Priced(known))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(scope: &str, known_nano_usd: i128, unpriced: usize) -> SettledCalls {
        let mut settled = SettledCalls::default();
        settled.scope = scope.to_owned();
        settled.known_nano_usd = known_nano_usd;
        settled.unpriced = unpriced;
        settled
    }

    /// A finished call says what the preparation cost so far, beside what it cost itself: the
    /// person reads the total grow while the author works. What returned with no price is
    /// counted, never read as free, and no amount is said while none is known.
    #[test]
    fn a_finished_call_says_what_the_preparation_cost_so_far() {
        let state = CallState::Finished;
        let call = nika_onboard::activity::call_activity(3, "conversation", "mock/echo", state);
        let said = |known: i128, unpriced: usize| {
            let now = reading("s1", known, unpriced);
            priced(&call, CallCost::Priced(1), &now).note
        };
        let own = call.note.as_str();
        assert_eq!(
            said(1_654_320_000, 0),
            format!("{own} · ~$1.65 spent preparing since this Session opened")
        );
        assert_eq!(
            said(4_200_000, 2),
            format!(
                "{own} · ~$0.0042 spent preparing since this Session opened + 2 calls with no known price"
            )
        );
        assert_eq!(said(0, 1), own, "no amount is known");
    }

    /// Between two readings of one scope a call is priced at what its known estimates added,
    /// unpriced when a request returned without one, and states nothing when nothing settled;
    /// a reading of another scope counts from that scope's start.
    #[test]
    fn a_call_is_priced_by_what_settled_since_the_last_one() {
        let first = reading("s1", 120_000_000, 0);
        assert_eq!(
            settled_between(None, &first),
            Some(CallCost::Priced(120_000_000))
        );
        let second = reading("s1", 310_000_000, 0);
        assert_eq!(
            settled_between(Some(&first), &second),
            Some(CallCost::Priced(190_000_000))
        );
        let unpriced = reading("s1", 400_000_000, 1);
        assert_eq!(
            settled_between(Some(&second), &unpriced),
            Some(CallCost::Unpriced)
        );
        assert_eq!(settled_between(Some(&unpriced), &unpriced), None);
        let other = reading("s2", 5_000_000, 0);
        assert_eq!(
            settled_between(Some(&unpriced), &other),
            Some(CallCost::Priced(5_000_000))
        );
    }
}
