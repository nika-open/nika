// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A spent Codex usage quota, as codex-acp reports it.
//!
//! codex-acp 1.13.1, the release the Codex seat is measured on, ends a turn Codex failed on its
//! usage limit with a typed session failure of severity `error` and category `limit` that
//! offers no action. In that release's own table the shape is a spent usage quota and nothing
//! else: a rate limit offers `retry`, a full context or a spent session budget offers
//! `new_session`, and a warning is never an `error`. The shape decides that the limit is a
//! quota, on that release only; the title only dates its reset.
//!
//! Codex writes the reset after « try again at », to the minute and in the system's time zone:
//! `3:05 PM` when it falls on the day it is written, `Dec 12th, 2026 3:05 PM` otherwise. The
//! reset itself can fall up to a minute after the minute written. The seat's environment
//! carries no `TZ`, so the zone is read the same way here: the system's own
//! (`/etc/localtime`), never a `TZ` Nika itself runs with. Codex formats a real instant, so a
//! wall-clock time a daylight-saving change skips can only come from zone data that differs
//! from the system's: it is read with the offset in force before the change (2:30 AM on the
//! day clocks go forward reads as 3:30 AM daylight time), and a time the change repeats reads
//! as the earlier of the two. A time alone takes the date of the day the failure is read:
//! Codex writes it a moment before, so a failure written just before local midnight and read
//! just after dates its reset a day late. Any other wording leaves the quota without a reset.
//!
//! A rate limit (#2458) has its own shape in the same table, on both measured releases: a
//! `limit` of severity `error` that offers exactly `retry` (codex-acp's `rate_limited`, which an
//! HTTP 429 the seat's own retries did not outlast becomes: `exceeded retry limit, last status:
//! 429 Too Many Requests`). It is marked a rate limit; its reset is the one its title dates as a
//! spent quota's is, else the reset the seat's own account snapshot (codex-acp 2.16.1's
//! `quota/status_update`) names for the spent allowance of the session's own model, else
//! unknown: a reset another model's allowance names never dates it.

use std::time::SystemTime;

use jiff::Timestamp;
use jiff::civil::{Date, DateTime, Time};
use jiff::tz::TimeZone;
use nika_kernel::ai::harness::{HarnessError, SeatQuota, TurnFailureCategory};
use nika_types::access::HarnessBoundary;
use serde_json::Value;

use crate::authoring::acp::codex::reports_as_codex_acp;

/// The words before Codex's reset, in either of its sentences (`Try again at` · `or try again at`).
const AGAIN_AT: &str = "try again at ";

/// The month abbreviations Codex writes (`%b`).
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// What a reset is read against: the instant the failure is read, and the zone Codex wrote the
/// time in, with the name it is recorded under.
struct Clock {
    now: Timestamp,
    zone: TimeZone,
    zone_name: String,
}

/// What the session knows of the seat's account, when it holds a snapshot: its latest
/// `quota/status_update` and the model the session serves, when it named one.
type Account<'a> = Option<(&'a Value, Option<&'a str>)>;

/// Mark the failed turn `failure` as a spent quota or a rate limit, with its reset when its title
/// dates one (a rate limit's also from `account`: the seat's latest `quota/status_update` and the
/// model the session serves, when it named one), when codex-acp reported it on a release the
/// seat is measured on: `agent` and `release` are the name and release the adapter gave on
/// `initialize`. Any other failure, and any other adapter's or release's, is returned as it
/// came. The reset is read against the system's clock and zone.
pub(crate) fn marked(
    failure: HarnessError,
    result: &Value,
    (agent, release): (Option<&str>, Option<&str>),
    account: Account<'_>,
) -> HarnessError {
    marked_with(failure, result, (agent, release, account), system_clock)
}

/// [`marked`], with the reset read against what `clock` gives, asked only for a failure whose
/// title says when to try again.
fn marked_with(
    failure: HarnessError,
    result: &Value,
    (agent, release, account): (Option<&str>, Option<&str>, Account<'_>),
    clock: impl FnOnce() -> Option<Clock>,
) -> HarnessError {
    let measured = agent.is_some_and(|name| {
        reports_as_codex_acp(name)
            && HarnessBoundary::for_release(name, release).is_some_and(|row| row.is_measured())
    });
    let Some(report) = result
        .pointer("/_meta/jetbrains/air/sessionFailure")
        .filter(|_| measured)
    else {
        return failure;
    };
    match failure {
        HarnessError::TurnFailed {
            category: TurnFailureCategory::Limit,
            retry_offered: false,
            quota: None,
            ..
        } if spent(report) => {
            let title = report.get("title").and_then(Value::as_str).unwrap_or("");
            let dated = title.to_ascii_lowercase().contains(AGAIN_AT);
            let quota = (dated.then(clock).flatten())
                .and_then(|clock| reset_of(title, &clock))
                .unwrap_or_else(SeatQuota::unread);
            HarnessError::TurnFailed {
                category: TurnFailureCategory::Limit,
                retry_offered: false,
                reason: reason_of(title, &quota),
                quota: Some(quota),
            }
        }
        HarnessError::TurnFailed {
            category: TurnFailureCategory::Limit,
            retry_offered: true,
            quota: None,
            ..
        } if rate_limited(report) => {
            let title = report.get("title").and_then(Value::as_str).unwrap_or("");
            let dated = title.to_ascii_lowercase().contains(AGAIN_AT);
            let titled = (dated.then(clock).flatten()).and_then(|clock| reset_of(title, &clock));
            let resets =
                (titled.and_then(|quota| quota.resets_at.zip(quota.reset_zone))).or_else(|| {
                    let (snapshot, model) = account?;
                    snapshot_reset(snapshot, model?).map(|at| (at, "UTC".to_owned()))
                });
            let quota = SeatQuota::rate_limited(resets);
            HarnessError::TurnFailed {
                category: TurnFailureCategory::Limit,
                retry_offered: true,
                reason: rate_reason_of(title, &quota),
                quota: Some(quota),
            }
        }
        other => other,
    }
}

/// Whether the report has the shape of a rate limit: an `error` that offers exactly `retry`.
fn rate_limited(report: &Value) -> bool {
    report.get("severity").and_then(Value::as_str) == Some("error")
        && report.get("actions") == Some(&serde_json::json!(["retry"]))
}

/// When the allowance the session's `model` draws on comes back, as the seat's account snapshot
/// (`quota/status_update`: `pools[].meters[]`) names it. The pool is the one codex-acp 2.16.1
/// binds the model to (read in its source, `AccountQuota.exceededData`): the pool named after
/// the model, its effort suffix (`[high]`) left out, else the plan's own `codex` pool. Its spent
/// meters are those whose `status` is `exceeded` or whose `usedPercent` is 100 or more; the
/// allowance comes back once each has, so the reset is the latest of theirs. Written back in
/// UTC. `None`, so the retry waits its own backoff, when the pool is not in the snapshot, has
/// no spent meter, or one of its spent meters names no reset that reads as an instant: never a
/// reset another model's pool, or the shared credits, name.
fn snapshot_reset(snapshot: &Value, model: &str) -> Option<String> {
    let model = model.split_once('[').map_or(model, |(name, _)| name);
    let pools = snapshot.get("pools")?.as_array()?;
    let named = |id: &str| {
        (pools.iter()).find(|pool| pool.get("poolId").and_then(Value::as_str) == Some(id))
    };
    let pool = named(model).or_else(|| named("codex"))?;
    let spent = |meter: &&Value| {
        meter.get("status").and_then(Value::as_str) == Some("exceeded")
            || meter
                .get("usedPercent")
                .and_then(Value::as_f64)
                .is_some_and(|percent| percent >= 100.0)
    };
    let meters = pool.get("meters").and_then(Value::as_array)?;
    let resets: Option<Vec<Timestamp>> = (meters.iter().filter(spent))
        .map(|meter| meter.get("resetsAt")?.as_str()?.parse::<Timestamp>().ok())
        .collect();
    resets?.into_iter().max().map(|at| at.to_string())
}

/// Nika's words around a rate limit's title: it may lift, and when, if that was read.
fn rate_reason_of(title: &str, quota: &SeatQuota) -> String {
    let title = crate::quote::quoted(title);
    let title = if title.is_empty() {
        "no message".to_owned()
    } else {
        title
    };
    match &quota.resets_at {
        Some(at) => format!(
            "the harness reported a rate limit its own retries did not outlast, which lifts at \
             {at}; its report: \"{title}\""
        ),
        None => format!(
            "the harness reported a rate limit its own retries did not outlast, and named no \
             time it lifts; its report: \"{title}\""
        ),
    }
}

/// Whether the report has the shape of a spent quota: an `error` that offers no action at all.
fn spent(report: &Value) -> bool {
    report.get("severity").and_then(Value::as_str) == Some("error")
        && report
            .get("actions")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
}

/// Nika's words around the seat's title: the quota is spent, and until when if that was read.
fn reason_of(title: &str, quota: &SeatQuota) -> String {
    let title = crate::quote::quoted(title);
    let title = if title.is_empty() {
        "no message".to_owned()
    } else {
        title
    };
    match &quota.resets_at {
        Some(at) => format!(
            "the harness reported its usage quota is spent until {at}; its report: \"{title}\""
        ),
        None => format!("the harness reported its usage quota is spent; its report: \"{title}\""),
    }
}

/// The system's clock and time zone. `None` when either cannot be read.
fn system_clock() -> Option<Clock> {
    let now = Timestamp::try_from(SystemTime::now()).ok()?;
    let (zone_name, zone) = system_zone()?;
    Some(Clock {
        now,
        zone,
        zone_name,
    })
}

/// The system's time zone and its name, read from `/etc/localtime`, never from `TZ`: the zone
/// the seat writes its times in. Its name is the IANA name the link points to, or `localtime`
/// when it points to none. `None` when the file cannot be read as a zone.
fn system_zone() -> Option<(String, TimeZone)> {
    let path = std::path::Path::new("/etc/localtime");
    let name = std::fs::read_link(path)
        .ok()
        .and_then(|target| iana_name(&target.to_string_lossy()))
        .unwrap_or_else(|| "localtime".to_owned());
    let bytes = std::fs::read(path).ok()?;
    let zone = TimeZone::tzif(&name, &bytes).ok()?;
    Some((name, zone))
}

/// The IANA name of the zone file at `target`: what follows `zoneinfo/`, without the `posix/`
/// or `right/` folder some systems link through.
fn iana_name(target: &str) -> Option<String> {
    let (_, name) = target.split_once("zoneinfo/")?;
    let name = name
        .strip_prefix("posix/")
        .or_else(|| name.strip_prefix("right/"))
        .unwrap_or(name);
    (!name.is_empty()).then(|| name.to_owned())
}

/// The reset Codex's own sentence dates (`try again at {time}.`), read as a typed failure's
/// title is ([`reset_of`]), against the system's clock and zone: the reset of ACP's quota error
/// (`-32003`) when its answer names no instant. codex-acp 2.16.1 names one only once it has read
/// the account's allowance; on a session that has not, the sentence alone dates it (measured
/// 2026-12-19). `None` when the sentence dates none or the clock cannot be read.
pub(crate) fn titled_reset(title: &str) -> Option<SeatQuota> {
    titled_reset_with(title, system_clock)
}

/// [`titled_reset`] read at `now` (RFC 3339) in a fixed zone `hours` east of UTC, named
/// `Test/Zone`: a sentence dated on a fixed clock, for the client's own tests.
#[cfg(test)]
pub(crate) fn titled_reset_on(title: &str, now: &str, hours: i8) -> Option<SeatQuota> {
    let clock = Clock {
        now: now.parse().ok()?,
        zone: TimeZone::fixed(jiff::tz::offset(hours)),
        zone_name: "Test/Zone".to_owned(),
    };
    titled_reset_with(title, || Some(clock))
}

/// [`titled_reset`], read against what `clock` gives, asked only for a sentence that says when
/// to try again.
fn titled_reset_with(title: &str, clock: impl FnOnce() -> Option<Clock>) -> Option<SeatQuota> {
    if !title.to_ascii_lowercase().contains(AGAIN_AT) {
        return None;
    }
    reset_of(title, &clock()?)
}

/// The quota's reset the title dates, read in the clock's zone on the day its instant falls on
/// there: Codex's `try again at {time}.` with `{time}` one of its two forms. `None` for any
/// other wording.
fn reset_of(title: &str, clock: &Clock) -> Option<SeatQuota> {
    let lower = title.to_ascii_lowercase();
    let at = lower.rfind(AGAIN_AT)? + AGAIN_AT.len();
    let when = title.get(at..)?.trim_end().strip_suffix('.')?;
    let local = match when.rsplit_once(", ") {
        // `Dec 12th, 2026 3:05 PM`
        Some((month_day, year_time)) => {
            let (year, time) = year_time.split_once(' ')?;
            DateTime::from_parts(date_of(month_day, year)?, time_of(time)?)
        }
        // `3:05 PM`: the day the failure is read.
        None => DateTime::from_parts(
            clock.now.to_zoned(clock.zone.clone()).date(),
            time_of(when)?,
        ),
    };
    let instant = clock
        .zone
        .to_ambiguous_zoned(local)
        .compatible()
        .ok()?
        .timestamp();
    Some(SeatQuota::resetting(
        instant.to_string(),
        clock.zone_name.clone(),
    ))
}

/// `Dec 12th` and `2026`, as Codex writes them (`%b %-d{st|nd|rd|th}`, `%Y`).
fn date_of(month_day: &str, year: &str) -> Option<Date> {
    let (month, day) = month_day.split_once(' ')?;
    let month = MONTHS.iter().position(|m| *m == month)? + 1;
    let digits = day.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let suffix = day.strip_prefix(digits)?;
    let day: i8 = digits.parse().ok()?;
    if suffix != ordinal(day) {
        return None;
    }
    Date::new(year.parse().ok()?, i8::try_from(month).ok()?, day).ok()
}

/// The ordinal suffix Codex writes after a day of the month.
fn ordinal(day: i8) -> &'static str {
    match day {
        11..=13 => "th",
        _ => match day % 10 {
            1 => "st",
            2 => "nd",
            3 => "rd",
            _ => "th",
        },
    }
}

/// `3:05 PM`, as Codex writes it (`%-I:%M %p`).
fn time_of(text: &str) -> Option<Time> {
    let (clock, half) = text.split_once(' ')?;
    let (hour, minute) = clock.split_once(':')?;
    if !(1..=2).contains(&hour.len()) || minute.len() != 2 {
        return None;
    }
    let hour: i8 = hour.parse().ok()?;
    let minute: i8 = minute.parse().ok()?;
    if !(1..=12).contains(&hour) {
        return None;
    }
    let hour = match half {
        "AM" => hour % 12,
        "PM" => hour % 12 + 12,
        _ => return None,
    };
    Time::new(hour, minute, 0, 0).ok()
}

#[cfg(test)]
mod tests;
