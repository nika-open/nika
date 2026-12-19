// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `nika doctor --seats` (#2018): what each signed-in agent seat offers now.
//!
//! A seat names the models it serves, and the efforts and the service tiers
//! of the model it holds, in its `session/new` answer, before any prompt.
//! This reading opens one session per detected, signed-in seat through
//! [`nika_harness::session_offer`] (the door `nika serve` answers
//! `/v1/access-offers` with), ends it before any prompt, and lists what the
//! session offered. It costs no turn; the application may keep the empty
//! session in its own history.
//!
//! What an adapter wrote is carried as `nika serve` carries it, in the rows
//! and in the JSON alike: a listed value only as a short printable-ASCII
//! [`token`](nika_harness::offer::token) (any other is counted in
//! `+N more`), the adapter's release through
//! [`shown_release`](nika_types::access::shown_release), a reason through
//! [`public_reason`](nika_harness::offer::public_reason). Every control or
//! format character a reason still holds then reads U+FFFD.
//!
//! A refusal before any reading (no such seat, a named seat that is not
//! ready, a registry that does not load) exits 3, and so does a named seat
//! whose session gives no offer. Without a name, such a seat is a warning
//! row and the command exits 0. With `--json`, a refusal is the one object
//! `{"schema":"nika/seat-offers@1","error":{"code":…,"reason":…}}`.
//!
//! An offer authorizes nothing: a run still selects, reads back and refuses
//! on its own session.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use nika_error::NikaErrorCode as _;
use nika_error::{NikaCode, codes};
use nika_harness::offer::{public_reason, token, tokens};
use nika_harness::{
    AdapterProbeRow, EffortOffer, ModelOffer, OfferProfile, ServiceTierOffer, SessionOffer,
    session_offer,
};
use nika_kernel::ai::harness::HarnessError;
use nika_kernel::ai::text as received;
use nika_types::access::{HarnessBoundary, ServiceTier, shown_release};
use serde::Serialize;

use super::seat_refusal::{Refusal, SCHEMA, refuse};
use super::{Finding, Level};
use crate::display::theme::Theme;
use crate::output::{VerbOutput, exit};

/// How long one seat's reading may take, its adapter's start included.
const READING: Duration = Duration::from_secs(30);

/// Why a seat has no reading when the runtime that reads them did not start.
const NO_RUNTIME: &str = "could not start the reading runtime";

/// Why a seat has no reading when its reading task ended without an answer.
const NO_ANSWER: &str = "the reading task ended without an answer";

/// One session's reading, as the harness answers it.
type Reading = Pin<Box<dyn Future<Output = Result<SessionOffer, HarnessError>> + Send>>;

/// One seat's reading: what its session offered, or why it gave none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SeatReading {
    /// The registry id (`antigravity`, `codex`).
    pub(crate) seat: String,
    /// The session's answer, or the engine's code and the reason it gave none.
    pub(crate) offer: Result<SessionOffer, Refusal>,
}

impl SeatReading {
    /// A seat's reading from the harness's answer: a failure keeps its
    /// engine code and its reason as a reader may see it.
    fn of(seat: String, answer: Result<SessionOffer, HarnessError>) -> Self {
        Self {
            seat,
            offer: answer.map_err(|error| refusal_of(&error, "")),
        }
    }
}

/// A seat as the probe saw it: its registry id, and whether a session may
/// open on it (detected in its pin and signed in).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Probed {
    seat: String,
    ready: bool,
}

impl Probed {
    fn of(row: &AdapterProbeRow) -> Self {
        Self {
            seat: row.id.clone(),
            ready: row.version.is_some() && row.authenticated == Some(true),
        }
    }
}

/// The `--seats` verb: read every detected, signed-in seat (or only `only`),
/// then render the readings. A refusal exits 3, and so does a named seat
/// whose session gave no offer.
#[must_use]
pub fn run(only: Option<&str>, json: bool, theme: Theme) -> VerbOutput {
    run_with(probe(), only, json, theme, &harness_reader)
}

/// Every seat of the registry, probed. No session is opened here.
fn probe() -> Result<Vec<Probed>, HarnessError> {
    let rows = nika_harness::registry()?;
    let probed = nika_harness::probe_adapters_sync(rows);
    Ok(probed.iter().map(Probed::of).collect())
}

/// The production reader: the seat's agent session, no model named, bounded
/// by [`READING`].
fn harness_reader(seat: String) -> Reading {
    Box::pin(async move {
        let profile = OfferProfile::Agent;
        session_offer(&seat, profile, None, READING).await
    })
}

/// [`run`] over a probe's result and a reader: the seam a test scripts.
fn run_with(
    probed: Result<Vec<Probed>, HarnessError>,
    only: Option<&str>,
    json: bool,
    theme: Theme,
    reader: &dyn Fn(String) -> Reading,
) -> VerbOutput {
    let seats = match ready_seats(probed, only) {
        Ok(seats) => seats,
        Err(refused) => return refuse(&refused, json),
    };
    let readings = read_all(seats, reader);
    let named = only.is_some();
    let code = if named && readings.iter().any(|reading| reading.offer.is_err()) {
        exit::ENV
    } else {
        exit::OK
    };
    let text = if json {
        render_json(&readings)
    } else {
        nika_display::vocab::sober(theme, &render_text(&readings, named, theme))
    };
    VerbOutput { text, code }
}

/// The seats a reading may open: detected, in their pin, and signed in. A
/// named seat that is unknown or not ready is refused with the doctor's own
/// words, and so is a registry that does not load.
fn ready_seats(
    probed: Result<Vec<Probed>, HarnessError>,
    only: Option<&str>,
) -> Result<Vec<String>, Refusal> {
    let registry = "the adapter registry refused to load: ";
    let probed = probed.map_err(|error| refusal_of(&error, registry))?;
    let Some(seat) = only else {
        return Ok(probed
            .into_iter()
            .filter(|row| row.ready)
            .map(|row| row.seat)
            .collect());
    };
    let Some(row) = probed.iter().find(|row| row.seat == seat) else {
        let known: Vec<&str> = probed.iter().map(|row| row.seat.as_str()).collect();
        let sentence = format!(
            "no seat `{seat}` · the seats this binary knows: {}",
            known.join(" · ")
        );
        return Err(refusal(codes::NIKA_1802, &sentence));
    };
    if !row.ready {
        let sentence = format!(
            "seat `{seat}` is not ready to open a session (detected and signed in): \
             `nika doctor` says why"
        );
        return Err(refusal(codes::NIKA_1803, &sentence));
    }
    Ok(vec![row.seat.clone()])
}

/// Read every seat at once, each bounded by its reader, in the given order.
/// A reading that ended without an answer, or a runtime that did not start, is a failed
/// reading of its seat, never a missing row.
fn read_all(seats: Vec<String>, reader: &dyn Fn(String) -> Reading) -> Vec<SeatReading> {
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return seats
            .into_iter()
            .map(|seat| SeatReading::of(seat, Err(ended(NO_RUNTIME))))
            .collect();
    };
    runtime.block_on(async move {
        let mut set = tokio::task::JoinSet::new();
        for (index, seat) in seats.iter().enumerate() {
            let reading = reader(seat.clone());
            set.spawn(async move { (index, reading.await) });
        }
        let mut answers: Vec<Option<_>> = seats.iter().map(|_| None).collect();
        while let Some(joined) = set.join_next().await {
            if let Ok((index, answer)) = joined
                && let Some(slot) = answers.get_mut(index)
            {
                *slot = Some(answer);
            }
        }
        seats
            .into_iter()
            .zip(answers)
            .map(|(seat, answer)| {
                let answer = answer.unwrap_or_else(|| Err(ended(NO_ANSWER)));
                SeatReading::of(seat, answer)
            })
            .collect()
    })
}

/// A reading that ended without the harness's answer: its session failed.
fn ended(reason: &str) -> HarnessError {
    HarnessError::Session {
        reason: reason.to_owned(),
    }
}

/// A refusal from the harness: its engine code, and `context` then its own
/// sentence, as a reader may see them.
fn refusal_of(error: &HarnessError, context: &str) -> Refusal {
    Refusal {
        code: error.nika_code().to_string(),
        reason: reason(&format!("{context}{error}")),
    }
}

/// A refusal in this command's own words, under the engine's `code`.
fn refusal(code: NikaCode, sentence: &str) -> Refusal {
    Refusal {
        code: code.to_string(),
        reason: reason(sentence),
    }
}

/// A reason as both readings carry it: `nika serve`'s public reason (no
/// path, one line, at most 240 bytes), then [`shown`].
fn reason(raw: &str) -> String {
    shown(&public_reason(raw))
}

/// Text as it reaches the terminal or the JSON: the kernel's one fold for
/// received names ([`received::shown`]). Each control character (C0, DEL and C1:
/// an escape sequence, a carriage return, a CSI) and each invisible character
/// (the bidirectional overrides, the zero-width characters, the tags, a set
/// that holds every one `nika-display` escapes) becomes U+FFFD, so an adapter
/// can neither move the cursor, forge a row nor reorder what the reader sees.
/// serde escapes only C0 in a JSON string, so the JSON carries no adapter
/// text but tokens and reasons cleaned here. `nika mcp approve` prints a
/// server's tool names through the same fold.
fn shown(text: &str) -> String {
    received::shown(text)
}

/// The model the session holds when nothing is selected, when it states one
/// that is a token.
fn current_model(offer: &SessionOffer) -> Option<String> {
    match &offer.model {
        ModelOffer::SessionDefault { current } => current.as_deref().and_then(token),
        _ => None,
    }
}

/// `agy 1.5.23`: the adapter's name when it is a token, then its release.
fn adapter_words(offer: &SessionOffer) -> String {
    let Some(name) = offer.agent_name.as_deref() else {
        return "adapter unnamed".to_owned();
    };
    let Some(name) = token(name) else {
        return "adapter name withheld".to_owned();
    };
    match shown_release(offer.agent_version.as_deref()) {
        Some(release) => format!("{name} {release}"),
        None => name,
    }
}

/// `models a (current) · b · +2 more`, or that the session listed none. A
/// current model the (bounded) list does not hold is named after it.
fn models_words(offer: &SessionOffer) -> String {
    let (models, omitted) = tokens(&offer.models, offer.models_omitted);
    let current = current_model(offer);
    let words = if models.is_empty() && omitted == 0 {
        "no model listed".to_owned()
    } else {
        format!("models {}", listed(&models, current.as_deref(), omitted))
    };
    match current.filter(|id| !models.contains(id)) {
        Some(id) => format!("{words} · current {id}"),
        None => words,
    }
}

/// `a (current) · b · c · +2 more`, or `none listed`.
fn listed(values: &[String], current: Option<&str>, omitted: usize) -> String {
    let mut words: Vec<String> = values
        .iter()
        .map(|value| {
            if Some(value.as_str()) == current {
                format!("{value} (current)")
            } else {
                value.clone()
            }
        })
        .collect();
    if omitted > 0 {
        words.push(format!("+{omitted} more"));
    }
    if words.is_empty() {
        return "none listed".to_owned();
    }
    words.join(" · ")
}

/// ` (<option>)` when the option's id is a token, nothing otherwise.
fn option_words(option: &str) -> String {
    match token(option) {
        Some(id) => format!(" ({id})"),
        None => String::new(),
    }
}

fn effort_words(effort: &EffortOffer) -> String {
    match effort {
        EffortOffer::Offered {
            option,
            values,
            omitted,
            current,
        } => {
            let (values, omitted) = tokens(values, *omitted);
            let current = current.as_deref().and_then(token);
            let values = listed(&values, current.as_deref(), omitted);
            format!("efforts{} {values}", option_words(option))
        }
        EffortOffer::NotOffered => "no effort option".to_owned(),
        EffortOffer::Unobserved { reason } => {
            format!("efforts not read: {}", public_reason(reason))
        }
        _ => "efforts not read".to_owned(),
    }
}

fn tier_words(tier: &ServiceTierOffer) -> String {
    match tier {
        ServiceTierOffer::Offered {
            option,
            tiers,
            current,
        } => {
            let words: Vec<String> = tiers.iter().map(|t| t.as_str().to_owned()).collect();
            let now = current.map(ServiceTier::as_str);
            format!("tiers{} {}", option_words(option), listed(&words, now, 0))
        }
        ServiceTierOffer::NotOffered => "no service tier".to_owned(),
        ServiceTierOffer::Unobserved { reason } => {
            format!("tiers not read: {}", public_reason(reason))
        }
        _ => "tiers not read".to_owned(),
    }
}

/// `codex — <adapter> · <models> · <efforts> · <tiers>`, as the terminal
/// shows it.
fn offer_words(seat: &str, offer: &SessionOffer) -> String {
    let adapter = adapter_words(offer);
    let models = models_words(offer);
    let efforts = effort_words(&offer.effort);
    let tiers = tier_words(&offer.service_tier);
    let line = format!("{seat} — {adapter} · {models} · {efforts} · {tiers}");
    shown(&line)
}

/// `codex — its session could not be read (NIKA-1803): <reason>`.
fn refused_words(seat: &str, refused: &Refusal) -> String {
    let Refusal { code, reason } = refused;
    let line = format!("{seat} — its session could not be read ({code}): {reason}");
    shown(&line)
}

/// One finding per seat, in the doctor's own row shape. A seat whose session
/// gave no offer is a warning, or a failure when it was the one named.
fn findings(readings: &[SeatReading], named: bool) -> Vec<Finding> {
    if readings.is_empty() {
        return vec![Finding {
            level: Level::Unknown,
            label: "seats".to_owned(),
            detail: "no detected, signed-in seat to read".to_owned(),
            fix: Some("`nika doctor` lists each seat and what it lacks".to_owned()),
        }];
    }
    readings
        .iter()
        .map(|reading| match &reading.offer {
            // The models are the adapter's own list: an adapter older than the newest release
            // its seat was measured on can hide newer ones, so the row says which to install.
            Ok(offer) => {
                let newer = (offer.agent_name.as_deref())
                    .and_then(|agent| {
                        HarnessBoundary::newer_release_hint(agent, offer.agent_version.as_deref())
                    })
                    .map(|hint| super::with_conversation_note(&reading.seat, hint));
                Finding {
                    level: if newer.is_some() {
                        Level::Warn
                    } else {
                        Level::Ok
                    },
                    label: "seat".to_owned(),
                    detail: offer_words(&reading.seat, offer),
                    fix: newer,
                }
            }
            Err(refused) => Finding {
                level: if named { Level::Fail } else { Level::Warn },
                label: "seat".to_owned(),
                detail: refused_words(&reading.seat, refused),
                fix: Some(format!(
                    "`nika doctor` says whether {} is ready",
                    reading.seat
                )),
            },
        })
        .collect()
}

/// The human reading: the doctor's rows, then how to use them.
pub(crate) fn render_text(readings: &[SeatReading], named: bool, theme: Theme) -> String {
    let mut text = super::render(&findings(readings, named), true, theme);
    if readings.iter().any(|reading| reading.offer.is_ok()) {
        text.push_str(
            "\n  one session per seat, ended before any prompt · ids are the seat's own · \
             efforts and tiers are those of the current model\n  \
             a workflow names the model as `model: <provider>/<id>` and the effort as \
             `run.reasoning.effort`",
        );
    }
    text
}

#[derive(Serialize)]
struct EffortJson {
    #[serde(skip_serializing_if = "Option::is_none")]
    option: Option<String>,
    values: Vec<String>,
    omitted: usize,
    current: Option<String>,
}

#[derive(Serialize)]
struct TierJson {
    #[serde(skip_serializing_if = "Option::is_none")]
    option: Option<String>,
    tiers: Vec<&'static str>,
    current: Option<&'static str>,
}

#[derive(Serialize)]
struct SeatJson<'a> {
    seat: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    adapter: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    adapter_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    models: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    models_omitted: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    current_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    effort: Option<EffortJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    service_tier: Option<TierJson>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'a Refusal>,
}

fn effort_json(effort: &EffortOffer) -> Option<EffortJson> {
    match effort {
        EffortOffer::Offered {
            option,
            values,
            omitted,
            current,
        } => {
            let (values, omitted) = tokens(values, *omitted);
            Some(EffortJson {
                option: token(option),
                values,
                omitted,
                current: current.as_deref().and_then(token),
            })
        }
        _ => None,
    }
}

fn tier_json(tier: &ServiceTierOffer) -> Option<TierJson> {
    match tier {
        ServiceTierOffer::Offered {
            option,
            tiers,
            current,
        } => Some(TierJson {
            option: token(option),
            tiers: tiers.iter().map(|t| t.as_str()).collect(),
            current: current.map(ServiceTier::as_str),
        }),
        _ => None,
    }
}

fn seat_json(reading: &SeatReading) -> SeatJson<'_> {
    let mut row = SeatJson {
        seat: &reading.seat,
        adapter: None,
        adapter_version: None,
        models: None,
        models_omitted: None,
        current_model: None,
        effort: None,
        service_tier: None,
        error: None,
    };
    match &reading.offer {
        Err(refused) => row.error = Some(refused),
        Ok(offer) => {
            let (models, omitted) = tokens(&offer.models, offer.models_omitted);
            row.adapter = offer.agent_name.as_deref().and_then(token);
            row.adapter_version = shown_release(offer.agent_version.as_deref());
            row.models = Some(models);
            row.models_omitted = Some(omitted);
            row.current_model = current_model(offer);
            row.effort = effort_json(&offer.effort);
            row.service_tier = tier_json(&offer.service_tier);
        }
    }
    row
}

/// The machine reading: `{ schema, seats: [...] }`, one object per seat.
pub(crate) fn render_json(readings: &[SeatReading]) -> String {
    let seats: Vec<SeatJson<'_>> = readings.iter().map(seat_json).collect();
    serde_json::json!({ "schema": SCHEMA, "seats": seats }).to_string()
}

#[cfg(test)]
#[path = "seats_tests.rs"]
mod tests;
