// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A selection's declared alternatives — its `fallback:` list (spec 01 §run · Declared
//! alternatives) — and the record of the routes a task reached (spec 17 §Routes tried).
//!
//! An alternative is a whole route of its own: its route id, the protocol of the selection it
//! follows, its own tier, profile, model and native effort. It takes over only when the route
//! before it served nothing, and the classes of « served nothing » are closed ([`RouteLeft`]):
//! a failure the engine cannot place in one of them hands nothing over.

use alloc::string::String;
#[cfg(feature = "serde")]
use alloc::string::ToString;
use alloc::vec::Vec;
use core::fmt;

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use super::selection::{AccessProtocol, AccessRequirement, SelectionSite};
use super::tier::ServiceTier;

/// The most alternatives one `fallback:` list holds.
pub const MAX_ALTERNATIVES: usize = 4;

/// One alternative of a `fallback:` list, as the file wrote it, every value a literal. Omitted,
/// `model` is the task's effective model and `effort` asks for none: the selection's effort is
/// another route's native value.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[non_exhaustive]
pub struct AccessAlternative {
    /// The route id, literal.
    pub via: String,
    /// The protocol, which every alternative states unless a profile fixes `acp`.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub protocol: Option<AccessProtocol>,
    /// The service tier asked of this route.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub service_tier: Option<ServiceTier>,
    /// The named profile this route's application runs.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub profile: Option<String>,
    /// This route's own model, `<provider>/<name>`.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub model: Option<String>,
    /// This route's own native effort, verbatim.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub effort: Option<String>,
}

impl AccessAlternative {
    /// The alternative over the route `via`, nothing else declared (INV-019).
    #[must_use]
    pub fn new(via: impl Into<String>) -> Self {
        Self {
            via: via.into(),
            ..Self::default()
        }
    }

    /// The protocol.
    #[must_use]
    pub const fn with_protocol(mut self, protocol: Option<AccessProtocol>) -> Self {
        self.protocol = protocol;
        self
    }

    /// The service tier.
    #[must_use]
    pub const fn with_service_tier(mut self, service_tier: Option<ServiceTier>) -> Self {
        self.service_tier = service_tier;
        self
    }

    /// The named profile.
    #[must_use]
    pub fn with_profile(mut self, profile: Option<String>) -> Self {
        self.profile = profile;
        self
    }

    /// This route's own model.
    #[must_use]
    pub fn with_model(mut self, model: Option<String>) -> Self {
        self.model = model;
        self
    }

    /// This route's own effort.
    #[must_use]
    pub fn with_effort(mut self, effort: Option<String>) -> Self {
        self.effort = effort;
        self
    }

    /// The protocol the route states: its own, else `acp` when a profile fixes it.
    #[must_use]
    pub const fn effective_protocol(&self) -> Option<AccessProtocol> {
        match (self.protocol, &self.profile) {
            (Some(protocol), _) => Some(protocol),
            (None, Some(_)) => Some(AccessProtocol::Acp),
            (None, None) => None,
        }
    }

    /// The route this alternative asks, as a selection asks one: its route, protocol, tier,
    /// profile and effort, written at `index` of the list in the block `site`. It holds no list
    /// of its own; its model is the caller's to apply ([`Self::model`]).
    #[must_use]
    pub fn requirement(&self, site: SelectionSite, index: usize) -> AccessRequirement {
        let mut requirement = AccessRequirement::new()
            .with_via(Some(self.via.clone()))
            .with_protocol(self.protocol)
            .with_service_tier(self.service_tier)
            .with_profile(self.profile.clone())
            .with_effort(self.effort.clone())
            .written_in(site, site);
        requirement.alternative = Some(index);
        requirement
    }
}

/// Why a route of a list served nothing: the closed class of spec 17 §Routes tried. A failure
/// none of these names hands nothing over and records no class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
#[non_exhaustive]
pub enum RouteLeft {
    /// It does not exist here or cannot be reached (no adapter, no endpoint).
    Unreachable,
    /// It is not signed in, or its first request was refused with an answer typed as a sign-in
    /// refusal.
    SignedOut,
    /// Its first request was refused with an answer typed as a billing or payment refusal.
    Billing,
    /// Its usage quota is spent, or its first request was refused with an answer typed as one.
    Quota,
    /// Its first request was refused with an answer typed as a rate limit.
    RateLimited,
    /// Its first request was refused with an answer typed as a region it does not serve.
    Region,
    /// Its first request was refused with an answer typed as a permission the credential lacks.
    Permission,
    /// The protocol, profile, model, tier or effort asked is not offered or not held once
    /// applied, or the first request was refused as a model the route does not serve.
    NotOffered,
    /// Its first request was refused as a service unavailable that dispatched nothing.
    Unavailable,
    /// On a seat, its first turn was answered, before any update, as a turn not run.
    TurnNotRun,
    /// The infer-grade meet failed for an `infer:` task.
    NotInferGrade,
    /// An alternative equal to the selection once its `via:` was rendered from an input.
    SameRoute,
}

impl RouteLeft {
    /// Every class, in the order spec 17 lists them.
    pub const ALL: [Self; 12] = [
        Self::Unreachable,
        Self::SignedOut,
        Self::Billing,
        Self::Quota,
        Self::RateLimited,
        Self::Region,
        Self::Permission,
        Self::NotOffered,
        Self::Unavailable,
        Self::TurnNotRun,
        Self::NotInferGrade,
        Self::SameRoute,
    ];

    /// The record's word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unreachable => "unreachable",
            Self::SignedOut => "signed_out",
            Self::Billing => "billing",
            Self::Quota => "quota",
            Self::RateLimited => "rate_limited",
            Self::Region => "region",
            Self::Permission => "permission",
            Self::NotOffered => "not_offered",
            Self::Unavailable => "unavailable",
            Self::TurnNotRun => "turn_not_run",
            Self::NotInferGrade => "not_infer_grade",
            Self::SameRoute => "same_route",
        }
    }

    /// Whether the class holds for the whole run, so a later task or item MAY skip the route
    /// without asking it again (spec 01 §run · Known refusals): no sign-in, a route that does
    /// not exist here, a spent quota. A quota's reset is not tracked, so it holds for the run.
    #[must_use]
    pub const fn holds_for_the_run(self) -> bool {
        matches!(self, Self::Unreachable | Self::SignedOut | Self::Quota)
    }
}

impl fmt::Display for RouteLeft {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// When a route of a list was left (spec 17 §Routes tried, `at`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
#[non_exhaustive]
pub enum RouteLeftAt {
    /// Not admitted when the run started.
    Launch,
    /// Refused before the task's first request on it (on a seat, before its prompt was sent).
    Session,
    /// An API route's first request refused before any content, or a seat's first turn
    /// answered as a turn not run.
    FirstRequest,
    /// Never tried: refused earlier in the run for a reason that holds for the whole run, or
    /// equal to the rendered selection.
    Skipped,
}

impl RouteLeftAt {
    /// The record's word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Launch => "launch",
            Self::Session => "session",
            Self::FirstRequest => "first_request",
            Self::Skipped => "skipped",
        }
    }
}

impl fmt::Display for RouteLeftAt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One entry of `routes_tried`: a route of the list the task reached, and why it left it.
/// `left` is `None` on the route that served and on the route the task failed on for a failure
/// that never hands over.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct RouteTried {
    /// The route's place in the declared list: `0` is the selection, `1` to `4` its alternatives.
    pub index: usize,
    /// The route, as requested (an input's route as it rendered).
    pub via: Option<String>,
    /// The protocol, as requested or as the route resolved it; `None` when left before it
    /// resolved one.
    pub protocol: Option<AccessProtocol>,
    /// The model asked of the route.
    pub model: Option<String>,
    /// Why the route served nothing, and when it was left.
    pub left: Option<(RouteLeft, RouteLeftAt)>,
}

impl RouteTried {
    /// The route at `index`, as requested, not left (INV-019).
    #[must_use]
    pub const fn new(
        index: usize,
        via: Option<String>,
        protocol: Option<AccessProtocol>,
        model: Option<String>,
    ) -> Self {
        Self {
            index,
            via,
            protocol,
            model,
            left: None,
        }
    }

    /// The same route, left for `class` at `at`.
    #[must_use]
    pub const fn left(mut self, class: RouteLeft, at: RouteLeftAt) -> Self {
        self.left = Some((class, at));
        self
    }

    /// The entry's object: exactly `index`, `via`, `protocol`, `model`, `left` and `at`.
    #[cfg(feature = "serde")]
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "index": self.index,
            "via": self.via,
            "protocol": self.protocol.map(AccessProtocol::as_str),
            "model": self.model,
            "left": self.left.map(|(class, _)| class.as_str()),
            "at": self.left.map(|(_, at)| at.as_str()),
        })
    }

    /// The field a terminal frame carries: one compact JSON array, as JSON text.
    #[cfg(feature = "serde")]
    #[must_use]
    pub fn record(entries: &[Self]) -> String {
        let rows: Vec<serde_json::Value> = entries.iter().map(Self::to_json).collect();
        serde_json::Value::Array(rows).to_string()
    }
}

#[cfg(test)]
mod tests;
