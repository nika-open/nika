// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A spent Codex quota: the shape and release that mark it, and the reset its title dates. The
//! titles are Codex's own sentences (`codex-rs/protocol/src/error.rs`).

#![allow(clippy::expect_used, clippy::panic)]

use jiff::tz::{TimeZone, offset};
use nika_kernel::ai::harness::{HarnessError, SeatQuota, TurnFailureCategory};
use serde_json::{Value, json};

use super::{Clock, marked_with, reset_of, titled_reset_with};

/// Codex's sentence for a Plus plan with a reset on the day it is written.
const SAME_DAY: &str = concat!(
    "You’ve hit your usage limit. Upgrade to Pro (https://chatgpt.com/explore/pro), visit ",
    "https://chatgpt.com/settings/usage to purchase more credits or try again at 3:05 PM."
);

/// Codex's plain sentence with a reset on another day.
const OTHER_DAY: &str = "You’ve hit your usage limit. Try again at Dec 13th, 2026 3:05 PM.";

/// Codex's sentence when it gives no reset.
const LATER: &str = "You’ve hit your usage limit. Try again later.";

/// The name and release codex-acp gives on `initialize`, on the measured release.
const CODEX_ACP: &str = "@agentclientprotocol/codex-acp";
const MEASURED: &str = "1.13.1";

fn clock(zone: TimeZone, now: &str) -> Clock {
    Clock {
        now: now.parse().expect("an instant"),
        zone,
        zone_name: "Test/Zone".to_owned(),
    }
}

fn plus_four(now: &str) -> Clock {
    clock(TimeZone::fixed(offset(4)), now)
}

/// New York's rule (`America/New_York` from 2007 on), written as a POSIX zone: no tz
/// database is read.
fn new_york(now: &str) -> Clock {
    clock(
        TimeZone::posix("EST5EDT,M3.2.0,M11.1.0").expect("a POSIX zone"),
        now,
    )
}

fn reset(title: &str, clock: &Clock) -> Option<SeatQuota> {
    reset_of(title, clock)
}

fn resets_at(quota: &SeatQuota) -> Option<&str> {
    quota.resets_at.as_deref()
}

#[test]
fn a_time_alone_falls_on_the_day_it_is_read() {
    let quota = reset(SAME_DAY, &plus_four("2026-12-12T08:00:00Z")).expect("a reset");
    assert_eq!(resets_at(&quota), Some("2026-12-12T11:05:00Z"));
    assert_eq!(quota.reset_zone.as_deref(), Some("Test/Zone"));
}

#[test]
fn a_date_and_a_time_name_their_own_day() {
    let quota = reset(OTHER_DAY, &plus_four("2026-12-12T08:00:00Z")).expect("a reset");
    assert_eq!(resets_at(&quota), Some("2026-12-13T11:05:00Z"));
}

#[test]
fn each_ordinal_reads_with_its_own_suffix_only() {
    let clock = plus_four("2026-12-12T08:00:00Z");
    for (day, utc) in [
        ("Jan 1st, 2027 12:00 AM", "2026-12-31T20:00:00Z"),
        ("Jan 2nd, 2027 12:00 PM", "2027-01-02T08:00:00Z"),
        ("Jan 3rd, 2027 9:30 AM", "2027-01-03T05:30:00Z"),
        ("Jan 11th, 2027 1:00 AM", "2027-01-10T21:00:00Z"),
        ("Jan 22nd, 2027 11:59 PM", "2027-01-22T19:59:00Z"),
    ] {
        let title = format!("You’ve hit your usage limit. Try again at {day}.");
        let quota = reset(&title, &clock).expect("a reset");
        assert_eq!(resets_at(&quota), Some(utc), "{day}");
    }
    for wrong in [
        "Jan 1th, 2027 9:30 AM",
        "Jan 11st, 2027 9:30 AM",
        "Jan 2rd, 2027 9:30 AM",
    ] {
        let title = format!("You’ve hit your usage limit. Try again at {wrong}.");
        assert_eq!(reset(&title, &clock), None, "{wrong}");
    }
}

#[test]
fn a_time_a_clock_change_skips_or_repeats_reads_as_one_instant() {
    // 2:30 AM does not exist on 14 March 2027: read with the offset before the change, it is
    // 3:30 AM daylight time.
    let skipped = "You’ve hit your usage limit. Try again at Mar 14th, 2027 2:30 AM.";
    let quota = reset(skipped, &new_york("2027-03-13T12:00:00Z")).expect("a reset");
    assert_eq!(resets_at(&quota), Some("2027-03-14T07:30:00Z"));
    // 1:30 AM happens twice on 7 November 2027: the earlier one, daylight time.
    let repeated = "You’ve hit your usage limit. Try again at Nov 7th, 2027 1:30 AM.";
    let quota = reset(repeated, &new_york("2027-11-06T12:00:00Z")).expect("a reset");
    assert_eq!(resets_at(&quota), Some("2027-11-07T05:30:00Z"));
}

#[test]
fn a_time_written_before_midnight_and_read_after_falls_a_day_late() {
    // Written at 23:59:50 local, read at 00:00:02 local the next day.
    let title = "You’ve hit your usage limit. Try again at 11:59 PM.";
    let quota = reset(title, &plus_four("2026-12-12T20:00:02Z")).expect("a reset");
    assert_eq!(resets_at(&quota), Some("2026-12-13T19:59:00Z"));
}

#[test]
fn any_other_wording_dates_no_reset() {
    let clock = plus_four("2026-12-12T08:00:00Z");
    for title in [
        LATER,
        "You’ve hit your usage limit. Try again at soon.",
        "You’ve hit your usage limit. Try again at 13:05 PM.",
        "You’ve hit your usage limit. Try again at 3:5 PM.",
        "You’ve hit your usage limit. Try again at 3:05 PM",
        "You’ve hit your usage limit. Try again at Sept 13th, 2026 3:05 PM.",
        "You’ve hit your usage limit. Try again at 15:05.",
        "",
    ] {
        assert_eq!(reset(title, &clock), None, "{title:?}");
    }
}

#[test]
fn a_zone_link_names_its_iana_zone() {
    for (target, name) in [
        (
            "/var/db/timezone/zoneinfo/Europe/Paris",
            Some("Europe/Paris"),
        ),
        ("/usr/share/zoneinfo/posix/Asia/Tokyo", Some("Asia/Tokyo")),
        ("/usr/share/zoneinfo/right/UTC", Some("UTC")),
        ("/usr/share/zoneinfo/", None),
        ("/etc/zone", None),
    ] {
        assert_eq!(super::iana_name(target).as_deref(), name, "{target}");
    }
}

/// A prompt result that carries codex-acp's typed failure.
fn failed(severity: &str, category: &str, actions: &Value, title: &str) -> Value {
    json!({"stopReason": "end_turn", "_meta": {"jetbrains": {"air": {"sessionFailure": {
        "id": "t1:error", "revision": 1, "category": category, "severity": severity,
        "title": title, "actions": actions}}}}})
}

/// The failure `turn_failure` reads from such a result.
fn turn_failed(category: TurnFailureCategory, retry_offered: bool) -> HarnessError {
    HarnessError::TurnFailed {
        category,
        retry_offered,
        reason: "the harness reported a limit it reached".to_owned(),
        quota: None,
    }
}

fn limit() -> HarnessError {
    turn_failed(TurnFailureCategory::Limit, false)
}

/// What `marked_with` leaves of a failed turn: its quota and its reason.
fn marked(
    failure: HarnessError,
    result: &Value,
    agent: Option<&str>,
    release: Option<&str>,
) -> (Option<SeatQuota>, String) {
    let at = || Some(plus_four("2026-12-12T08:00:00Z"));
    match marked_with(failure, result, (agent, release, None), at) {
        HarnessError::TurnFailed { quota, reason, .. } => (quota, reason),
        other => panic!("a failed turn stays a failed turn, got {other:?}"),
    }
}

#[test]
fn a_dated_spent_quota_reads_with_its_reset() {
    let result = failed("error", "limit", &json!([]), SAME_DAY);
    let (quota, reason) = marked(limit(), &result, Some(CODEX_ACP), Some(MEASURED));
    assert_eq!(
        quota,
        Some(SeatQuota::resetting(
            "2026-12-12T11:05:00Z".to_owned(),
            "Test/Zone".to_owned()
        ))
    );
    assert_eq!(
        reason,
        format!(
            "the harness reported its usage quota is spent until 2026-12-12T11:05:00Z; its \
             report: \"{}\"",
            crate::quote::quoted(SAME_DAY)
        )
    );
}

#[test]
fn an_undated_spent_quota_reads_without_a_reset() {
    for agent in [CODEX_ACP, "codex-acp"] {
        let result = failed("error", "limit", &json!([]), LATER);
        let (quota, reason) = marked(limit(), &result, Some(agent), Some(MEASURED));
        assert_eq!(quota, Some(SeatQuota::unread()), "{agent}");
        assert_eq!(
            reason,
            format!(
                "the harness reported its usage quota is spent; its report: \"{}\"",
                crate::quote::quoted(LATER)
            ),
            "{agent}"
        );
    }
    let nameless = failed("error", "limit", &json!([]), "");
    let (_, reason) = marked(limit(), &nameless, Some(CODEX_ACP), Some(MEASURED));
    assert_eq!(
        reason,
        "the harness reported its usage quota is spent; its report: \"no message\""
    );
}

#[test]
fn an_undated_title_never_asks_the_clock() {
    let result = failed("error", "limit", &json!([]), LATER);
    let failure = marked_with(
        limit(),
        &result,
        (Some(CODEX_ACP), Some(MEASURED), None),
        || panic!("the clock is read only for a title that says when to try again"),
    );
    let HarnessError::TurnFailed { quota, .. } = failure else {
        panic!("a failed turn stays a failed turn");
    };
    assert_eq!(quota, Some(SeatQuota::unread()));
}

#[test]
fn a_clock_that_cannot_be_read_leaves_the_quota_undated() {
    let result = failed("error", "limit", &json!([]), SAME_DAY);
    let failure = marked_with(
        limit(),
        &result,
        (Some(CODEX_ACP), Some(MEASURED), None),
        || None,
    );
    let HarnessError::TurnFailed { quota, .. } = failure else {
        panic!("a failed turn stays a failed turn");
    };
    assert_eq!(quota, Some(SeatQuota::unread()));
}

#[test]
fn another_shape_stays_unattributed() {
    let cases = [
        // A full context or a spent session budget offers a new session.
        (
            limit(),
            failed("error", "limit", &json!(["new_session"]), LATER),
        ),
        // A warning offers no action whatever its kind.
        (limit(), failed("warning", "limit", &json!([]), LATER)),
        // A bad request or a policy denial offers none either.
        (
            turn_failed(TurnFailureCategory::Request, false),
            failed("error", "request", &json!([]), LATER),
        ),
        // No actions stated: no shape to read.
        (
            limit(),
            json!({"_meta": {"jetbrains": {"air": {"sessionFailure": {
                "category": "limit", "severity": "error"}}}}}),
        ),
    ];
    for (failure, result) in cases {
        let (quota, reason) = marked(failure, &result, Some(CODEX_ACP), Some(MEASURED));
        assert_eq!(quota, None, "{result}");
        assert!(!reason.contains("quota is spent"), "{reason}");
    }
}

/// Codex's own sentence for an HTTP 429 its retries did not outlast.
const RATE: &str = "exceeded retry limit, last status: 429 Too Many Requests";

/// #2458 · on a measured release, a `limit` error that offers exactly `retry` is a rate limit,
/// on 1.13.1 and on 2.16.1: never an unattributed limit, its retry still offered, its reset
/// unknown when nothing names it.
#[test]
fn a_limit_that_offers_a_retry_is_a_rate_limit() {
    for release in [MEASURED, "2.16.1"] {
        let result = failed("error", "limit", &json!(["retry"]), RATE);
        let rated = turn_failed(TurnFailureCategory::Limit, true);
        let at = || panic!("no title dates it");
        let failure = marked_with(rated, &result, (Some(CODEX_ACP), Some(release), None), at);
        let HarnessError::TurnFailed {
            category,
            retry_offered,
            reason,
            quota,
        } = failure
        else {
            panic!("a failed turn stays a failed turn");
        };
        assert_eq!(category, TurnFailureCategory::Limit, "{release}");
        assert!(retry_offered, "{release}");
        assert_eq!(quota, Some(SeatQuota::rate_limited(None)), "{release}");
        assert_eq!(
            reason,
            format!(
                "the harness reported a rate limit its own retries did not outlast, and named no \
                 time it lifts; its report: \"{RATE}\""
            )
        );
    }
    // Two actions, or a warning, are not that shape.
    for result in [
        failed("error", "limit", &json!(["retry", "new_session"]), RATE),
        failed("warning", "limit", &json!(["retry"]), RATE),
    ] {
        let rated = turn_failed(TurnFailureCategory::Limit, true);
        let (quota, _) = marked(rated, &result, Some(CODEX_ACP), Some(MEASURED));
        assert_eq!(quota, None, "{result}");
    }
}

/// What a rate limit on codex-acp 2.16.1 is marked with, given the seat's account `snapshot`
/// and the `model` the session serves.
fn rate_limit_on(snapshot: &Value, model: Option<&str>) -> (Option<SeatQuota>, String) {
    let result = failed("error", "limit", &json!(["retry"]), RATE);
    let rated = turn_failed(TurnFailureCategory::Limit, true);
    let account = Some((snapshot, model));
    let at = || panic!("no title dates it");
    match marked_with(
        rated,
        &result,
        (Some(CODEX_ACP), Some("2.16.1"), account),
        at,
    ) {
        HarnessError::TurnFailed { quota, reason, .. } => (quota, reason),
        other => panic!("a failed turn stays a failed turn, got {other:?}"),
    }
}

/// A rate limit's reset is the one the seat's account snapshot (codex-acp 2.16.1's
/// `quota/status_update`) names for the spent allowance of the session's own model, in UTC:
/// its pool is the one named after the model, else the plan's `codex` pool, and the allowance
/// comes back once each spent meter of that pool has. A snapshot that names none leaves it
/// unknown.
#[test]
fn a_rate_limit_is_dated_by_the_seats_own_snapshot() {
    let snapshot = json!({"pools": [
        {"poolId": "codex", "state": "available", "meters": [
            {"meterId": "primary", "usedPercent": 27, "window": "P7D",
             "resetsAt": "2026-12-23T20:49:57.000Z"}]},
        {"poolId": "gpt-6.3-astra", "state": "exhausted", "meters": [
            {"meterId": "primary", "usedPercent": 100, "resetsAt": "2026-12-17T16:05:00.000Z"},
            {"meterId": "secondary", "usedPercent": 64, "resetsAt": "2026-12-20T00:00:00Z"}]},
        {"poolId": "credits", "state": "exhausted", "meters": [
            {"meterId": "balance", "remaining": 0, "status": "exceeded"}]}]});
    let lifts = Some(SeatQuota::rate_limited(Some((
        "2026-12-17T16:05:00Z".to_owned(),
        "UTC".to_owned(),
    ))));
    for model in ["gpt-6.3-astra", "gpt-6.3-astra[high]"] {
        let (quota, reason) = rate_limit_on(&snapshot, Some(model));
        assert_eq!(quota, lifts, "{model}");
        assert!(
            reason.contains("which lifts at 2026-12-17T16:05:00Z; its report:"),
            "{reason}"
        );
    }
    // Both meters of a pool spent: the allowance is back once the later one is.
    let both = json!({"pools": [{"poolId": "codex", "state": "exhausted", "meters": [
        {"meterId": "primary", "usedPercent": 100, "resetsAt": "2026-12-17T16:05:00Z"},
        {"meterId": "secondary", "status": "exceeded", "resetsAt": "2026-12-18T09:00:00Z"}]}]});
    assert_eq!(
        rate_limit_on(&both, Some("gpt-6.1-sol")).0,
        Some(SeatQuota::rate_limited(Some((
            "2026-12-18T09:00:00Z".to_owned(),
            "UTC".to_owned()
        ))))
    );
    let calm = json!({"pools": [{"poolId": "codex", "state": "available", "meters": [
        {"meterId": "primary", "usedPercent": 27, "resetsAt": "2026-12-23T20:49:57Z"}]}]});
    assert_eq!(
        rate_limit_on(&calm, Some("gpt-6.3-astra")).0,
        Some(SeatQuota::rate_limited(None))
    );
}

/// One model's allowance spent for five days, and a passing 429 on another model whose own
/// pool is not spent: the 429 is not dated by the other model's reset, so the retry waits its
/// own backoff instead of giving up for five days. The same holds when the session's model,
/// or a spent meter's reset, cannot be read.
#[test]
fn a_rate_limit_is_never_dated_by_another_models_allowance() {
    let snapshot = json!({"pools": [
        {"poolId": "codex", "state": "available", "meters": [
            {"meterId": "primary", "usedPercent": 41, "resetsAt": "2026-12-17T20:00:00Z"}]},
        {"poolId": "gpt-6.3-astra", "state": "exhausted", "meters": [
            {"meterId": "secondary", "usedPercent": 100, "window": "P7D",
             "resetsAt": "2026-12-22T16:00:00Z"}]},
        {"poolId": "credits", "state": "exhausted", "meters": [
            {"meterId": "spend_cap", "status": "exceeded", "resetsAt": "2026-12-18T00:00:00Z"}]}]});
    let undated = Some(SeatQuota::rate_limited(None));
    let (quota, reason) = rate_limit_on(&snapshot, Some("gpt-6.1-sol"));
    assert_eq!(quota, undated);
    assert!(reason.contains("and named no time it lifts"), "{reason}");
    assert_eq!(
        rate_limit_on(&snapshot, None).0,
        undated,
        "the model is unknown"
    );
    let unread = json!({"pools": [{"poolId": "codex", "state": "exhausted", "meters": [
        {"meterId": "primary", "usedPercent": 100, "resetsAt": "2026-12-17T16:05:00Z"},
        {"meterId": "secondary", "status": "exceeded"}]}]});
    assert_eq!(
        rate_limit_on(&unread, Some("gpt-6.1-sol")).0,
        undated,
        "a spent meter with no reset leaves the allowance's return unknown"
    );
    let unlisted = json!({"pools": [{"poolId": "gpt-6.3-astra", "state": "exhausted",
        "meters": [{"meterId": "primary", "usedPercent": 100,
            "resetsAt": "2026-12-22T16:00:00Z"}]}]});
    assert_eq!(
        rate_limit_on(&unlisted, Some("gpt-6.1-sol")).0,
        undated,
        "no pool of the model's own"
    );
}

#[test]
fn another_adapter_or_release_stays_unattributed() {
    let result = failed("error", "limit", &json!([]), LATER);
    for (agent, release) in [
        // Not measured: an older release, a release not given.
        (Some(CODEX_ACP), Some("1.12.0")),
        (Some(CODEX_ACP), Some("2.14.0")),
        (Some(CODEX_ACP), Some("2.17.0")),
        (Some(CODEX_ACP), None),
        // Another adapter, or one that gave no name.
        (Some("Claude Code"), Some(MEASURED)),
        (Some("codex"), Some(MEASURED)),
        (Some("Codex"), Some(MEASURED)),
        (None, Some(MEASURED)),
    ] {
        let (quota, _) = marked(limit(), &result, agent, release);
        assert_eq!(quota, None, "{agent:?} {release:?}");
    }
}

/// ACP's quota error names no instant on a session that has not read the account's allowance
/// (codex-acp 2.16.1, measured 2026-12-19): Codex's own sentence dates the reset, read as a
/// typed failure's title is. A sentence that names no time asks no clock.
#[test]
fn a_quota_sentence_dates_its_reset_when_the_answer_names_none() {
    let said = "You’ve hit your usage limit. Visit https://chatgpt.com/settings/usage to purchase \
                more credits or try again at Dec 23rd, 2026 9:49 PM.";
    assert_eq!(
        titled_reset_with(said, || Some(plus_four("2026-12-19T18:49:00Z"))),
        Some(SeatQuota::resetting(
            "2026-12-23T17:49:00Z".to_owned(),
            "Test/Zone".to_owned()
        ))
    );
    for undated in [LATER, "You’ve hit your usage limit."] {
        assert_eq!(
            titled_reset_with(undated, || panic!("no sentence dates it")),
            None,
            "{undated}"
        );
    }
    assert_eq!(titled_reset_with(said, || None), None, "no clock, no date");
}
