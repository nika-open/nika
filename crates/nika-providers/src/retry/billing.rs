// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! Project existing tariff ownership into immutable per-dispatch observations.
use super::BillingRoute;
use crate::admission::DeclaredTariff;
use nika_catalog::types::ModelPricing;
use nika_kernel::ai::provider::{InferResponse, TokenUsage, UsageCompleteness};
use nika_types::cost::{Cost, InferenceCall, InferenceRoute};

pub(crate) fn record(
    slot: &mut Option<InferenceCall>,
    route: Option<&BillingRoute>,
    response: Option<&InferResponse>,
    declared: Option<&DeclaredTariff>,
) {
    let requested = slot.as_ref().and_then(|c| c.requested_endpoint.clone());
    let mut call = observe(route, response, declared);
    call.requested_endpoint = requested;
    *slot = Some(call);
}

pub(crate) fn observe(
    route: Option<&BillingRoute>,
    response: Option<&InferResponse>,
    declared: Option<&DeclaredTariff>,
) -> InferenceCall {
    let mut call = InferenceCall::new();
    if let Some(r) = response {
        call.usage = r.usage_reported.then(|| r.usage.clone());
        call.usage_complete =
            r.usage_reported && r.usage_completeness == UsageCompleteness::Complete;
        call.response_model.clone_from(&r.gen_ai.response_model);
        call.request_id.clone_from(&r.request_id);
    }
    let reported = response.and_then(|r| r.cost);
    let Some(route) = route else {
        return call;
    };
    let answered = response.and_then(|r| r.gen_ai.response_model.as_deref());
    // A retired name its provider answers with another model: that model prices the call (#1737).
    let redirected = (route.replacement())
        .filter(|other| answered.is_some_and(|name| spells(name, &other.model)));
    let observed = identity(route, answered, redirected.is_some());
    // The route answered when the reply names its model or one that answers for it.
    let answers = answered.is_some_and(|name| observed.answered_by(name));
    call.route = Some(observed);
    // A declared tariff is the written name's: it prices no other model.
    let declared = declared.filter(|d| {
        redirected.is_none() && d.matches_route(&route.provider, &route.model, &route.endpoint)
    });
    let named = redirected.as_ref().unwrap_or(route);
    call.pricing = Some(
        declared
            .map_or_else(|| named.observation(), DeclaredTariff::observation)
            .to_string(),
    );
    let Some(meters) = call.usage.as_ref().and_then(meters) else {
        return call;
    };
    if !call.usage_complete || !answers {
        return call;
    }
    if let Some(charge) =
        reported.filter(|_| official(&named.provider, &named.model, &named.endpoint))
    {
        // The provider's own account charge for complete usage settles the call:
        // it outranks every catalog or declared estimate, cache writes included.
        call.estimated_usd = Some(charge);
        call.pricing = Some(crate::wire::admission::reported_charge_observation(named).to_string());
        return call;
    }
    if let Some(d) = declared {
        // A declared tariff states no cache-write rate: a call that wrote stays unknown.
        let (input, output, cached, written) = meters;
        if written == 0 {
            call.estimated_usd = d
                .price_native(input, output, cached)
                .filter(|_| d.currency() == "USD")
                .map(Cost::new);
        }
        return call;
    }
    // A route's own name may be billed at another row too: the dearer one counts.
    let dearer = (redirected.is_none())
        .then(|| route.dearer(answered, meters))
        .flatten();
    let billed = dearer.as_ref().unwrap_or(named);
    call.estimated_usd = estimate(billed, meters);
    call.pricing = Some(provenance(billed, call.estimated_usd.is_some()).to_string());
    call
}

/// The route as the call records it, with the names that answer it beside its own: those its
/// tariff serves, its own in another spelling and, for a retired name, the model that answers it.
fn identity(route: &BillingRoute, answered: Option<&str>, redirected: bool) -> InferenceRoute {
    let (provider, model) = (route.provider.clone(), route.model.clone());
    let served = route.tariff().map_or(&[][..], |t| t.served_models);
    let other = answered.filter(|name| {
        (redirected || spells(name, &route.model)) && *name != route.model && !served.contains(name)
    });
    let served = (served.iter().copied()).chain(other).map(str::to_owned);
    InferenceRoute::new(provider, model, route.endpoint.clone())
        .with_served_models(served.collect())
}

/// Whether `name`, as a reply writes it, is `model`: behind a `models/` prefix, in another letter
/// case, or followed by its release (`-001`, `-0731`, `-20251001`, `-2024-08-06`). Any other
/// suffix names another model.
fn spells(name: &str, model: &str) -> bool {
    let Some((head, release)) = bare(name).split_at_checked(model.len()) else {
        return false;
    };
    head.eq_ignore_ascii_case(model)
        && (release.is_empty() || release.strip_prefix('-').is_some_and(is_release))
}

/// `name` without the `models/` prefix of a Gemini resource name.
fn bare(name: &str) -> &str {
    match name.split_once('/') {
        Some((prefix, rest)) if prefix.eq_ignore_ascii_case("models") => rest,
        _ => name,
    }
}

/// A release number or date, as providers write one after a model's name.
fn is_release(suffix: &str) -> bool {
    let dashed = suffix.len() == 10;
    (dashed || matches!(suffix.len(), 3 | 4 | 8))
        && (suffix.bytes().enumerate()).all(|(at, byte)| match at {
            4 | 7 if dashed => byte == b'-',
            _ => byte.is_ascii_digit(),
        })
}

/// The input, output, cache-read and cache-written tokens of one usage.
type Meters = (u64, u64, u64, u64);

/// The meters of `usage`; `None` when they contradict each other.
fn meters(usage: &TokenUsage) -> Option<Meters> {
    let (cached, written) = (usage.cache_read_tokens.unwrap_or(0), cache_writes(usage)?);
    (cached.checked_add(written)? <= usage.input_tokens).then_some((
        usage.input_tokens,
        usage.output_tokens,
        cached,
        written,
    ))
}

/// What the catalogue prices `meters` at on `route`. An admission tariff prices a write only at
/// the write rate it states, and only an input within the context it admits: a longer prompt may
/// bill at another tier (Claude Haiku 5.5 above 100,000 tokens), so its charge stays unknown.
/// The vendored snapshot remains the owner of other exact first-party rows, within the prompt
/// their one rate covers ([`longest_prompt`]); a cache write prices at the row's own write rate,
/// the 5-minute one (the only TTL Nika asks for).
fn estimate(route: &BillingRoute, meters: Meters) -> Option<Cost> {
    let (input, output, cached, written) = meters;
    let Some(tariff) = route.tariff() else {
        return snapshot_estimate(route, meters);
    };
    (tariff.price_written(input, output, cached, written))
        .filter(|_| input <= tariff.context_tokens)
}

/// The provenance of a catalogue price: the tariff, or the snapshot pin it read.
fn provenance(route: &BillingRoute, priced: bool) -> serde_json::Value {
    if !priced || route.tariff().is_some() {
        return route.observation();
    }
    let pin = nika_catalog::pricing_snapshot();
    serde_json::json!({
        "route": route, "kind": "catalog_estimate_not_invoice",
        "currency": "USD", "source": pin.source, "as_of": pin.as_of,
        "source_sha256_16": pin.source_sha256_16,
        "table_schema": nika_catalog::PRICING_SCHEMA
    })
}

/// The tokens a call wrote to the provider's cache, in whichever meter its wire reports them
/// (Anthropic's creation, another wire's write); `None` when both are reported and disagree.
pub(crate) fn cache_writes(usage: &TokenUsage) -> Option<u64> {
    match (usage.cache_creation_tokens, usage.cache_write_tokens) {
        (Some(created), Some(written)) if created != written => None,
        (created, written) => Some(created.or(written).unwrap_or(0)),
    }
}

/// Whether `endpoint` is `provider`'s own seeded endpoint for `model`, never a
/// configured override or gateway.
pub(crate) fn official(provider: &str, model: &str, endpoint: &str) -> bool {
    crate::profile::seed()
        .iter()
        .any(|p| p.id == provider && called(p, model) == endpoint)
}

/// The URL a profile's wire calls for `model` at its seeded endpoint. Two wires seed a stem and
/// append the path they call.
fn called(p: &crate::profile::Profile, model: &str) -> String {
    use crate::profile::WireFormat;
    let stem = p.base_url.trim_end_matches('/');
    match p.wire {
        WireFormat::Gemini => format!("{stem}/models/{model}:generateContent"),
        WireFormat::SystemOne => format!("{stem}{}", crate::system_one::PATH),
        _ => p.base_url.to_owned(),
    }
}

impl BillingRoute {
    /// This route for another `model` of its provider, on the provider's own endpoint only
    /// (seeded, or as its wire calls it): a gateway serves models of its own.
    fn sibling(&self, model: &str) -> Option<Self> {
        let own = (crate::profile::seed().into_iter()).find(|p| p.id == self.provider)?;
        let endpoint = if self.endpoint == own.base_url {
            self.endpoint.clone()
        } else if self.endpoint == called(&own, &self.model) {
            called(&own, model)
        } else {
            return None;
        };
        Self::new(self.provider.clone(), model.to_owned(), endpoint)
    }

    /// The route of the model that answers this route's retired name, as its provider's page
    /// says (#1737).
    fn replacement(&self) -> Option<Self> {
        self.sibling(crate::profile::redirect(&self.provider, &self.model)?)
    }

    /// The route that prices a reply naming `answered`, when this route's model is retired and
    /// its provider's page says that `answered` answers its name (#1737). `None` for any other
    /// name, which the route's own model and tariff judge as before.
    pub(crate) fn redirected(&self, answered: Option<&str>) -> Option<Self> {
        self.replacement()
            .filter(|other| answered == Some(other.model.as_str()))
    }

    /// The route whose row prices `meters` above this one's, for a reply that names this route's
    /// own model as `named`. The model that answers a retired name may have answered under the
    /// old one (its page says so, the reply does not), and a dated name may have a row of its
    /// own: a cap counts the dearer price, never the cheaper. `None` when this route's own price
    /// is the dearest, or unknown.
    fn dearer(&self, named: Option<&str>, meters: Meters) -> Option<Self> {
        let own = estimate(self, meters)?;
        // A release is digits: with it, the route's own spelling finds the row in any letter case.
        let release = named.and_then(|name| bare(name).get(self.model.len()..));
        let dated = release.and_then(|release| self.sibling(&format!("{}{release}", self.model)));
        ([self.replacement(), dated].into_iter().flatten())
            .filter_map(|other| Some((estimate(&other, meters)?, other)))
            .filter(|(cost, _)| *cost > own)
            .max_by_key(|(cost, _)| *cost)
            .map(|(_, other)| other)
    }

    /// The route of the model that answers this retired name, when it prices `usage` above this
    /// one: what a reply that keeps the old name counts at ([`Self::dearer`]).
    pub(crate) fn dearer_replacement(&self, usage: &TokenUsage) -> Option<Self> {
        self.dearer(None, meters(usage)?)
    }
}

/// The longest prompt a snapshot row prices: past it the vendor bills the whole request at a
/// higher rate than the one the row carries. As the vendors' pages say on 2026-12-22, that is
/// 272,000 input tokens on `OpenAI`'s models with a window of 1,050,000
/// (<https://developers.openai.com/api/docs/pricing>), and 200,000 on Google's Pro models
/// (<https://ai.google.dev/gemini-api/docs/pricing>); models.dev, the snapshot's source, gives its
/// Deep Research models the same two rates.
fn longest_prompt(row: &ModelPricing) -> u64 {
    let name = row.model_pattern;
    match row.provider {
        "openai" if row.context_window_tokens == Some(1_050_000) => 272_000,
        "google" if name.contains("-pro") || name.starts_with("deep-research-") => 200_000,
        _ => u64::MAX,
    }
}

fn snapshot_estimate(
    route: &BillingRoute,
    (input, output, cached, written): Meters,
) -> Option<Cost> {
    let row = nika_catalog::find_pricing_scoped(&route.provider, &route.model)?;
    if !official(&route.provider, &route.model, &route.endpoint)
        || row.model_pattern != route.model
        || input > longest_prompt(row)
        || (cached > 0 && row.cache_read_per_million.is_none())
        || (written > 0 && row.cache_write_per_million.is_none())
    {
        return None;
    }
    let model = format!("{}/{}", route.provider, route.model);
    let nano = (nika_catalog::estimate_cost_usage_for(&model, input, output, cached, written)?.usd
        * 1_000_000_000.0)
        .round();
    if !nano.is_finite() || !(0.0..1e38).contains(&nano) {
        return None;
    }
    #[allow(
        clippy::cast_possible_truncation,
        reason = "finite nonnegative rounded nano-USD range checked above"
    )]
    Some(Cost::new(nano as i128))
}
