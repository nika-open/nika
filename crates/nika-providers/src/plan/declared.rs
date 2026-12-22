// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! One route under its AUTHORED access requirement — an `access:` and a
//! `reasoning:`, the run's or a task's own — through the same resolver and the
//! same pin judge, never a parallel router. Every refusal names the field in the
//! block the file wrote it in ([`AccessRequirement::access_field`]).
//!
//! - The file's `via` is judged exactly as `--access <via>` would be
//!   (NIKA-1800..1803); its refusal names the file field.
//! - A declared `protocol` constrains every lane and every role: `acp`
//!   admits only an agent application's seat, `api` only a key, local or
//!   mock provider path; an `infer:` task needs a route whose ACP one-shot
//!   is attested, because a direct CLI never satisfies `acp`.
//! - `fallback: none` (or its omission) keeps the pin law: refusal, never
//!   a substitute route, protocol, model or effort.
//! - An explicit `--access` that contradicts the file refuses before task
//!   1 (NIKA-1801) instead of silently replacing the declaration.
//! - A declared effort is judged where the route is static: a provider
//!   lane must list it in the model catalog, and a direct CLI one-shot
//!   cannot carry one. A live ACP session judges its own offer before the
//!   first prompt.
//! - A declared service tier rides only a seat whose adapter has a measured
//!   speed control, over an ACP session: a provider lane, a seat with no
//!   measured binding and a direct CLI one-shot each refuse before task 1.
//!   Whether the session offers the tier for the selected model is the live
//!   session's judgment, before its first prompt.
//! - A declared profile selects `acp` when no protocol is declared, and rides
//!   only a seat with a measured way to run a named profile
//!   ([`ProfileBinding`]): any other route refuses before task 1, judged on
//!   the file alone where it names the route, and on the resolved plan
//!   otherwise. An `infer:` task beside a profile refuses too: its one-shot
//!   runs no named profile. Whether the application defines the name is the
//!   seat's own fact at launch.

use nika_types::access::{
    AccessClass, AccessPlan, AccessProtocol, AccessRequirement, HarnessRuntime, ProfileBinding,
    RouteLeft, SelectionSite, ServiceTier, ServiceTierBinding,
};

use super::route::{LaneVerdict, ModelNeed, RoutePlan};
use crate::probe::ProviderProbe;
use crate::resolve_access::{PinRefusal, VerbNeeds, provider_of};

/// The class words a pin accepts and a route id is not: `via` names one
/// route, and the class choice belongs to `protocol`. `mock` stays a
/// route (the in-crate mock provider's id).
const CLASS_WORDS: [&str; 4] = ["api", "local", "harness", "oauth"];

/// [`RoutePlan::resolve_undeclared`] under the authored requirement `req`;
/// `pin` is the operator's `--access` alone.
///
/// `scope` holds the needs and verbs of the tasks that ask `req`'s effort: every task of the route
/// but those that ride it with an effort of their own ([`rider_refusal`] judges theirs).
pub(super) fn resolve(
    (needs, verbs): (&[ModelNeed], VerbNeeds),
    scope: (&[ModelNeed], VerbNeeds),
    probes: &[ProviderProbe],
    pin: Option<&str>,
    req: &AccessRequirement,
) -> RoutePlan {
    let route = profile_beside_infer(req, needs, verbs).map_or_else(
        || route_for(req, pin, probes),
        // The route's `infer:` one-shot runs no named profile: it does not offer one.
        |message| Err((PinRefusal::NoPath { message }, Some(RouteLeft::NotOffered))),
    );
    let route = match route {
        Ok(route) => route,
        Err((refusal, left)) => {
            let lanes = std::collections::BTreeMap::default();
            let mut plan = RoutePlan::new(lanes, pin.map(str::to_owned), None, Some(refusal));
            plan.requirement = Some(req.clone());
            plan.left = left;
            return plan;
        }
    };
    let mut plan = RoutePlan::resolve_undeclared(needs, probes, route.as_deref(), verbs);
    plan.pin = pin.map(str::to_owned);
    plan.requirement = Some(req.clone());
    if let Some(refusal) = plan.pin_refusal.take() {
        plan.left = pin_left(&refusal);
        plan.pin_refusal = Some(match (pin, route.as_deref()) {
            (None, Some(route)) if a_mock_on_a_seat(needs, route) => mock_beside_a_seat(req),
            _ => attribute(req, pin, refusal),
        });
    } else if let Some((message, left)) =
        role_refusal(&plan, req, route.as_deref(), (needs, verbs), scope)
    {
        plan.pin_refusal = Some(PinRefusal::NoPath { message });
        plan.left = left;
        plan.seat = None;
    }
    for verdict in plan.lanes.values_mut() {
        if let LaneVerdict::Admitted(lane) = verdict {
            lane.plan.requirement = Some(Box::new(req.clone()));
        }
    }
    plan.rows = probes.to_vec();
    plan
}

impl RoutePlan {
    /// The lane a task's EFFECTIVE model rides — its static lane, else
    /// (a model rendered at dispatch) one resolved NOW by the same
    /// resolver over the rows and the route this plan froze: the file's
    /// `via`/`protocol`, or an operator `--access` pin, binds a rendered
    /// model exactly as a static one. `Err` is the refusal before any
    /// request (never another route); the lane carries the call's receipt
    /// to the terminal. Under an effort-only declaration a rendered model
    /// keeps today's provider path (its own provider, never refused here),
    /// with the lane naming it; a service tier declared without a route
    /// refuses there, since that path binds no speed control. No pin and no
    /// requirement: `Ok(None)` — today's dispatch-time resolution, unchanged.
    /// A route nothing picked refuses every model.
    ///
    /// # Errors
    /// The [`PinRefusal`] the plan-time judge returns for the same model.
    pub fn task_lane(
        &self,
        model: &str,
        verbs: VerbNeeds,
    ) -> Result<Option<AccessPlan>, PinRefusal> {
        self.task_lane_left(model, verbs)
            .map_err(|(refusal, _)| refusal)
    }

    /// [`Self::task_lane`], with the class of « served nothing » its refusal is when the law
    /// that refused it names one ([`Self::launch_left`]): nothing was sent, so the next route of
    /// a `fallback:` list may take its place. `None` hands nothing over.
    ///
    /// # Errors
    /// The [`PinRefusal`] the plan-time judge returns for the same model, with its class.
    pub fn task_lane_left(
        &self,
        model: &str,
        verbs: VerbNeeds,
    ) -> Result<Option<AccessPlan>, (PinRefusal, Option<RouteLeft>)> {
        if let Some(refusal) = self.unpicked_refusal() {
            return Err((refusal.clone(), None));
        }
        if let Some(lane) = self.lane(model) {
            return Ok(Some(lane.plan.clone()));
        }
        let need = [ModelNeed::new(model, verbs.infer, verbs.agent)];
        let Some(req) = self.requirement.as_ref() else {
            let Some(pin) = self.pin.as_deref() else {
                return Ok(None);
            };
            return lane_or_refusal(
                Self::resolve_undeclared(&need, &self.rows, Some(pin), verbs),
                model,
            );
        };
        if !req.selects_path() && self.pin.is_none() {
            // A rendered model keeps its own provider path here, and that path binds no
            // speed control: a tier declared alone refuses as it does for a static model,
            // whatever rows this plan froze (it may hold none), never served at another tier.
            if let Some(tier) = req.service_tier {
                let refusal = PinRefusal::NoPath {
                    message: format!(
                        "`{model}` keeps its own provider path (`{}`) and no speed control is \
                         bound for that route, so `{}: {tier}` cannot be \
                         honored — declare an agent seat that offers one (`{}: \
                         codex` with `protocol: acp`), or remove the key to keep the route's \
                         own tier (nothing ran)",
                        provider_of(model),
                        req.access_field("service_tier"),
                        req.access_field("via")
                    ),
                };
                return Err((refusal, None));
            }
            let plan = Self::resolve_undeclared(&need, &self.rows, Some(provider_of(model)), verbs);
            return Ok(plan.lane(model).map(|lane| {
                let mut lane = lane.plan.clone().with_requirement(Some(req.clone()));
                lane.pinned = false;
                lane
            }));
        }
        let asked = (&need[..], verbs);
        let plan = resolve(asked, asked, &self.rows, self.pin.as_deref(), req);
        lane_or_refusal(plan, model)
    }
}

/// One model's verdict in a plan resolved for it alone: its lane, or the
/// plan's own refusal (a pin judge's, else the lane's witnesses), with its class.
fn lane_or_refusal(
    plan: RoutePlan,
    model: &str,
) -> Result<Option<AccessPlan>, (PinRefusal, Option<RouteLeft>)> {
    let left = plan.launch_left();
    if let Some(refusal) = plan.pin_refusal {
        return Err((refusal, left));
    }
    match plan.lanes.get(model) {
        Some(LaneVerdict::Admitted(lane)) => Ok(Some(lane.plan.clone())),
        Some(LaneVerdict::Refused(refused)) => Err((
            PinRefusal::NoPath {
                message: refused
                    .rejected
                    .iter()
                    .map(nika_types::access::AccessRejection::witness_line)
                    .fold(
                        format!("`{model}` → no path under the selected route"),
                        |line, w| format!("{line} · {w}"),
                    ),
            },
            left,
        )),
        None => Ok(None),
    }
}

/// The route token a requirement names on its own: its `via`, else the
/// class its declared protocol admits.
pub(super) fn route_of(req: &AccessRequirement) -> Option<&str> {
    req.via.as_deref().or(match req.effective_protocol() {
        Some(AccessProtocol::Acp) => Some(AccessClass::Harness.as_str()),
        Some(AccessProtocol::Api) => Some(AccessClass::Api.as_str()),
        // `#[non_exhaustive]` · an unknown protocol selects no route.
        _ => None,
    })
}

/// The class of « served nothing » the pin judge's refusal of the file's own route is, where it
/// is not a fact [`RoutePlan::launch_left`] reads itself: a route id no one knows here
/// (`unreachable`), a route that serves no candidate of the model asked (`not_offered`).
fn pin_left(refusal: &PinRefusal) -> Option<RouteLeft> {
    match refusal {
        PinRefusal::UnknownToken { .. } => Some(RouteLeft::Unreachable),
        PinRefusal::PinUnsatisfied { .. } => Some(RouteLeft::NotOffered),
        _ => None,
    }
}

/// The token the resolver pins: the file's route, an operator flag the
/// file allows, or today's flag when the file selects no path. A flag
/// that contradicts the file refuses here, before any resolution, and is
/// the one refusal that names no class: the operator's, never the route's.
fn route_for(
    req: &AccessRequirement,
    pin: Option<&str>,
    probes: &[ProviderProbe],
) -> Result<Option<String>, (PinRefusal, Option<RouteLeft>)> {
    if let Some(via) = req.via.as_deref() {
        // A route the file names that runs no named profile refuses on the file alone,
        // whatever this machine offers: its default never runs in the profile's place.
        if let Some(profile) = req.profile.as_deref()
            && !CLASS_WORDS.contains(&via)
            && ProfileBinding::for_seat(via).is_none()
        {
            return Err((
                PinRefusal::NoPath {
                    message: unbound_profile(req, via, profile),
                },
                Some(RouteLeft::NotOffered),
            ));
        }
        if CLASS_WORDS.contains(&via) {
            let message = format!(
                "the workflow declares `{}: {via}`, an access class — `via` \
                 names one route (an agent application such as `codex` or `claude-code`, \
                 or a provider such as `openai`); the class choice is `{}`",
                req.access_field("via"),
                req.access_field("protocol")
            );
            return Err((
                PinRefusal::UnknownToken { message },
                Some(RouteLeft::Unreachable),
            ));
        }
        // A route the declared protocol can never reach is the file's own
        // contradiction, judged before (and whatever) this machine offers.
        if let (Some(protocol), Some(class)) = (req.effective_protocol(), static_class(via))
            && !protocol.admits(class)
        {
            let message = format!(
                "the workflow declares `{}: {via}`, reached as {}, and {} does \
                 not admit it — {} (nothing ran)",
                req.access_field("via"),
                class.as_str(),
                protocol_words(req, protocol),
                protocol_teaching(protocol)
            );
            return Err((PinRefusal::NoPath { message }, Some(RouteLeft::NotOffered)));
        }
        return match pin {
            Some(flag) if flag != via => Err((
                PinRefusal::PinUnsatisfied {
                    message: format!(
                        "`--access {flag}` contradicts the workflow's `{}: {via}` — an \
                         explicit selection is never silently replaced; drop the flag or \
                         change the file (nothing ran)",
                        req.access_field("via")
                    ),
                },
                None,
            )),
            _ => Ok(Some(via.to_owned())),
        };
    }
    let Some(protocol) = req.effective_protocol() else {
        return Ok(pin.map(str::to_owned));
    };
    match pin {
        Some(flag) => match token_class(flag, probes) {
            Some(class) if protocol.admits(class) => Ok(Some(flag.to_owned())),
            class => Err((
                PinRefusal::PinUnsatisfied {
                    message: format!(
                        "`--access {flag}` reaches {} and the workflow's {} does not admit it — \
                         an explicit selection is never silently replaced; drop the flag or \
                         change the file (nothing ran)",
                        class.map_or("an unknown path", AccessClass::as_str),
                        protocol_words(req, protocol)
                    ),
                },
                None,
            )),
        },
        None => Ok(route_of(req).map(str::to_owned)),
    }
}

/// The class a pin token reaches: an agent application or the harness
/// word is a seat; a class word is itself; a provider id is its probe
/// row's class (or the profile's, for a row this machine did not list).
fn token_class(token: &str, probes: &[ProviderProbe]) -> Option<AccessClass> {
    if HarnessRuntime::lookup(token).is_some() {
        return Some(AccessClass::Harness);
    }
    if let Some(class) = AccessClass::ALL.into_iter().find(|c| c.as_str() == token) {
        return Some(class);
    }
    if HarnessRuntime::retired_alias(token).is_some() {
        return None;
    }
    Some(probes.iter().find(|p| p.id == token).map_or_else(
        || crate::profile::access_class_for(token),
        |p| p.readiness.access,
    ))
}

/// The pin judge's own refusal, re-attributed to the file field that
/// declared the route (the judge speaks of `--access <token>`; the author
/// wrote `access.via`). An operator flag keeps its message as is.
fn attribute(req: &AccessRequirement, pin: Option<&str>, refusal: PinRefusal) -> PinRefusal {
    if pin.is_some() {
        return refusal;
    }
    let origin = match (&req.via, req.effective_protocol()) {
        (Some(via), _) => {
            format!("the workflow declares `{}: {via}`", req.access_field("via"))
        }
        (None, Some(protocol)) => {
            format!("the workflow declares {}", protocol_words(req, protocol))
        }
        (None, None) => return refusal,
    };
    reworded(refusal, |message| {
        format!("{origin} (judged as its `--access` token) · {message}")
    })
}

/// Whether the route the file declared is an agent application's and a model asked is the mock's:
/// the first law [`crate::resolve_access::refuse_pin_for_verbs`] judges, so the refusal is that one.
fn a_mock_on_a_seat(needs: &[ModelNeed], route: &str) -> bool {
    (HarnessRuntime::lookup(route).is_some() || route == AccessClass::Harness.as_str())
        && (needs.iter()).any(|need| provider_of(&need.model) == "mock")
}

/// The pin judge answers an operator's `--access <seat>` beside the mock with `--access mock`.
/// Where the file itself declares the seat, that flag is refused too ([`route_for`]), so the
/// teaching is the rehearsal that runs (#2282).
fn mock_beside_a_seat(req: &AccessRequirement) -> PinRefusal {
    let declared = match (&req.via, req.effective_protocol()) {
        (None, Some(protocol)) => protocol_words(req, protocol),
        (via, _) => format!(
            "`{}: {}`",
            req.access_field("via"),
            via.as_deref().unwrap_or_default()
        ),
    };
    PinRefusal::PinUnsatisfied {
        message: format!(
            "the workflow declares {declared} · model `mock/echo` is the isolated rehearsal \
             backend and cannot run through a harness seat, and no flag replaces the seat a file \
             declares — to rehearse, run a copy of the file without that declaration on \
             `--model mock/echo` (nothing ran)"
        ),
    }
}

/// `refusal` in the words `say` gives its message, its class and so its code kept.
pub(super) fn reworded(refusal: PinRefusal, say: impl Fn(String) -> String) -> PinRefusal {
    match refusal {
        PinRefusal::UnknownToken { message } => PinRefusal::UnknownToken {
            message: say(message),
        },
        PinRefusal::PinUnsatisfied { message } => PinRefusal::PinUnsatisfied {
            message: say(message),
        },
        PinRefusal::NoPath { message } => PinRefusal::NoPath {
            message: say(message),
        },
        PinRefusal::Unavailable { message } => PinRefusal::Unavailable {
            message: say(message),
        },
        // The enum is the access member's and `#[non_exhaustive]`: a future class
        // stays a refusal, in its own words, until it is attributed explicitly.
        other => other,
    }
}

/// The protocol and effort laws over the resolved plan — `Some` is the
/// refusal witness (NIKA-1800, before task 1).
fn role_refusal(
    plan: &RoutePlan,
    req: &AccessRequirement,
    route: Option<&str>,
    (needs, verbs): (&[ModelNeed], VerbNeeds),
    scope: (&[ModelNeed], VerbNeeds),
) -> Option<(String, Option<RouteLeft>)> {
    // What the route does not offer of what the file asks (a protocol, a profile, an effort, a
    // tier): within a list, a route that served nothing (spec 01 §run · Declared alternatives).
    let offered = |witness: String| (witness, Some(RouteLeft::NotOffered));
    if let Some(protocol) = req.effective_protocol() {
        for (model, lane) in plan.admitted() {
            if !protocol.admits(lane.plan.chosen) {
                return Some(offered(format!(
                    "`{model}` resolves to `{}` ({}) and the workflow's {} does not admit it — \
                     {} (nothing ran)",
                    lane.plan.access,
                    lane.plan.chosen.as_str(),
                    protocol_words(req, protocol),
                    protocol_teaching(protocol)
                )));
            }
        }
        if let Some(route) = route
            && let Some(class) = static_class(route)
            && !protocol.admits(class)
        {
            return Some(offered(format!(
                "the route `{route}` is reached as {} and the workflow's {} does not admit it \
                 — {} (nothing ran)",
                class.as_str(),
                protocol_words(req, protocol),
                protocol_teaching(protocol)
            )));
        }
    }
    if let Some(profile) = req.profile.as_deref()
        && let Some(witness) = profile_refusal(plan, req, profile)
    {
        return Some(offered(witness));
    }
    let infer = verbs.infer || needs.iter().any(|n| n.infer);
    if infer
        && let Some(seat) = plan.seat.as_deref()
        && req.effective_protocol() == Some(AccessProtocol::Acp)
        && let Err(witness) = acp_one_shot(seat)
    {
        let witness = format!(
            "`infer:` tasks cannot ride `{seat}` under {}: {witness} — a direct CLI \
             never satisfies `acp`; run these tasks as `agent:` on this route, or \
             declare an API route (nothing ran)",
            protocol_words(req, AccessProtocol::Acp)
        );
        return Some((witness, Some(RouteLeft::NotInferGrade)));
    }
    if let Some(witness) = direct_effort_refusal(plan, req, scope) {
        return Some(offered(witness));
    }
    if let Some(tier) = req.service_tier {
        let direct_infer = infer && req.effective_protocol() != Some(AccessProtocol::Acp);
        if let Some(witness) = tier_refusal(plan, req, tier, direct_infer) {
            return Some(offered(witness));
        }
    }
    catalog_refusal(plan, req, scope.0).map(offered)
}

/// The effort laws of `req` over `plan`, for the tasks that ask it (`needs` · `verbs`): what a
/// task riding a route with an effort of its own is judged by, the route's own laws being the
/// run's.
pub(super) fn rider_refusal(
    plan: &RoutePlan,
    req: &AccessRequirement,
    scope: (&[ModelNeed], VerbNeeds),
) -> Option<String> {
    direct_effort_refusal(plan, req, scope).or_else(|| catalog_refusal(plan, req, scope.0))
}

/// What a direct CLI one-shot refuses of an `infer:` effort: every effort where its command
/// carries no flag, and a level outside the closed list its CLI documents (#2372: the one-shots of
/// codex, claude-code and copilot carry one).
fn direct_effort_refusal(
    plan: &RoutePlan,
    req: &AccessRequirement,
    (needs, verbs): (&[ModelNeed], VerbNeeds),
) -> Option<String> {
    let infer = verbs.infer || needs.iter().any(|n| n.infer);
    let seat = plan.seat.as_deref().filter(|_| infer)?;
    if req.effective_protocol() == Some(AccessProtocol::Acp) {
        return None;
    }
    let effort = req.effort.as_deref()?;
    let flag = HarnessRuntime::lookup(seat).and_then(|row| row.one_shot_effort);
    match flag {
        None => Some(format!(
            "`{}: {effort}` cannot ride the direct `{seat}` one-shot an `infer:` task uses here \
             (its command carries no effort flag) — declare `{}: acp` and run the task as \
             `agent:`, or drop the effort (nothing ran)",
            req.effort_field(),
            req.access_field("protocol")
        )),
        Some(flag) if !flag.takes(effort) => Some(format!(
            "`{}: {effort}` is not a level the direct `{seat}` one-shot an `infer:` task uses \
             here takes ({}, as {} documents it) — name one of them, or drop the effort (nothing \
             ran)",
            req.effort_field(),
            flag.levels_line(),
            flag.measured
        )),
        Some(_) => None,
    }
}

/// The catalog's effort law over the provider lanes of the models `needs` reads.
fn catalog_refusal(
    plan: &RoutePlan,
    req: &AccessRequirement,
    needs: &[ModelNeed],
) -> Option<String> {
    let effort = req.effort.as_deref()?;
    plan.admitted()
        .filter(|(_, lane)| !matches!(lane.plan.chosen, AccessClass::Harness))
        .filter(|(model, _)| needs.iter().any(|need| need.model == *model))
        .find_map(|(model, _)| catalog_effort_refusal(req, model, effort))
}

/// The service-tier law over the resolved plan: the two words bind only to a
/// seat whose adapter has a measured speed control ([`ServiceTierBinding`]).
/// A provider lane binds none, a seat without a measured row binds none, and
/// the direct one-shot an `infer:` task rides outside `acp` carries no
/// selection at all. Each refuses here, never served at the route's own tier.
fn tier_refusal(
    plan: &RoutePlan,
    req: &AccessRequirement,
    tier: ServiceTier,
    direct_infer: bool,
) -> Option<String> {
    let field = format!("`{}: {tier}`", req.access_field("service_tier"));
    let via = req.access_field("via");
    for (model, lane) in plan.admitted() {
        let route = lane.plan.access.as_str();
        if !matches!(lane.plan.chosen, AccessClass::Harness) {
            return Some(format!(
                "`{model}` resolves to `{route}` ({}) and no speed control is bound for that \
                 route, so {field} cannot be honored — declare an agent seat that offers one \
                 (`{via}: codex` with `protocol: acp`), or remove the key to keep the \
                 route's own tier (nothing ran)",
                lane.plan.chosen.as_str()
            ));
        }
        if ServiceTierBinding::for_seat(route).is_none() {
            return Some(format!(
                "`{model}` is served by the seat `{route}`, which has no measured speed \
                 control, so {field} cannot be honored — remove the key to keep the seat's own \
                 tier (nothing ran)"
            ));
        }
    }
    if direct_infer && let Some(seat) = plan.seat.as_deref() {
        return Some(format!(
            "{field} cannot ride the direct `{seat}` one-shot an `infer:` task uses here (it \
             carries no speed selection) — declare `{}: acp`, or remove the \
             key (nothing ran)",
            req.access_field("protocol")
        ));
    }
    None
}

/// A profile beside an `infer:` task, refused on the file alone, before any route is resolved:
/// an `infer:` one-shot runs no named profile (the spawner refuses one too), and the refusal
/// stays at the run level whatever seat a route resolves to, never moving to dispatch.
fn profile_beside_infer(
    req: &AccessRequirement,
    needs: &[ModelNeed],
    verbs: VerbNeeds,
) -> Option<String> {
    let profile = req.profile.as_deref()?;
    (verbs.infer || needs.iter().any(|n| n.infer)).then(|| {
        format!(
            "`{}: {profile}` runs for an agent session, and an `infer:` task's \
             one-shot runs no named profile — make those tasks `agent:`, or {} (nothing ran)",
            req.access_field("profile"),
            match req.access_site {
                SelectionSite::Run => {
                    "move them to a child workflow that declares no profile"
                }
                _ => "drop the profile",
            }
        )
    })
}

/// The named-profile law over the resolved plan: a profile rides only a seat with a measured
/// way to run one ([`ProfileBinding`]). A provider lane runs no application, and a seat with
/// no binding would run its default in the profile's place; each refuses here.
fn profile_refusal(plan: &RoutePlan, req: &AccessRequirement, profile: &str) -> Option<String> {
    plan.admitted().find_map(|(model, lane)| {
        let route = lane.plan.access.as_str();
        if !matches!(lane.plan.chosen, AccessClass::Harness) {
            return Some(format!(
                "`{model}` resolves to `{route}` ({}), which runs no agent application, so \
                 `{}: {profile}` cannot be honored — a named profile runs on {} \
                 over `acp` (nothing ran)",
                lane.plan.chosen.as_str(),
                req.access_field("profile"),
                ProfileBinding::seats().join(" · ")
            ));
        }
        ProfileBinding::for_seat(route)
            .is_none()
            .then(|| unbound_profile(req, route, profile))
    })
}

/// The refusal of a named profile on a route with no measured way to run one, naming the
/// field, the name and the routes that run one.
fn unbound_profile(req: &AccessRequirement, route: &str, profile: &str) -> String {
    format!(
        "the route `{route}` runs no named profile, so `{}: {profile}` cannot be \
         honored — a named profile runs on {} over `acp`; remove the key to run the route's \
         default (nothing ran)",
        req.access_field("profile"),
        ProfileBinding::seats().join(" · ")
    )
}

/// How the file holds the run to `protocol`, in its own words: the declared key, or the
/// profile that selects `acp` when no protocol is declared.
fn protocol_words(req: &AccessRequirement, protocol: AccessProtocol) -> String {
    match (req.protocol, req.profile.as_deref()) {
        (None, Some(profile)) => {
            format!(
                "`{}: {profile}` (which selects `{protocol}`)",
                req.access_field("profile")
            )
        }
        _ => format!("`{}: {protocol}`", req.access_field("protocol")),
    }
}

fn protocol_teaching(protocol: AccessProtocol) -> &'static str {
    match protocol {
        AccessProtocol::Acp => {
            "`acp` needs an agent application's ACP seat (`via: codex` · `via: claude-code` …)"
        }
        _ => "`api` needs a provider key or a configured local server (`via: openai` …)",
    }
}

/// The class a route token is reached as WITHOUT any probe: an agent
/// application is a seat; a known provider id is its profile class.
fn static_class(route: &str) -> Option<AccessClass> {
    if HarnessRuntime::lookup(route).is_some() || route == AccessClass::Harness.as_str() {
        return Some(AccessClass::Harness);
    }
    AccessClass::ALL
        .into_iter()
        .find(|c| c.as_str() == route)
        .or_else(|| {
            nika_catalog::find_provider(route)
                .map(|_| crate::profile::access_class_for(provider_of(route)))
        })
}

/// A provider lane carries an explicit effort only when the exact model's
/// catalog lists that level (the wire then also requires its direct
/// endpoint before a byte leaves). A catalog nickname is judged as the model
/// it names (`anthropic/sonnet`); effort words are the route's own: no alias
/// of a level is ever applied.
fn catalog_effort_refusal(req: &AccessRequirement, model: &str, effort: &str) -> Option<String> {
    let (provider, name) = model.split_once('/').unwrap_or((model, ""));
    let wire = nika_catalog::nickname_wire(provider, name).unwrap_or(name);
    let listed = nika_catalog::model_capabilities(provider, wire).reasoning_efforts;
    if listed.iter().any(|level| level.word() == effort) {
        return None;
    }
    let levels = if listed.is_empty() {
        "no effort level".to_owned()
    } else {
        listed
            .iter()
            .map(|level| level.word())
            .collect::<Vec<_>>()
            .join(" · ")
    };
    Some(format!(
        "`{}: {effort}` is not offered by `{model}`: its model catalog lists \
         {levels} — name one of these exact values, or drop the effort (nothing ran)",
        req.effort_field()
    ))
}

#[cfg(feature = "access-harness")]
fn acp_one_shot(seat: &str) -> Result<(), String> {
    nika_harness::meet_acp_one_shot(seat)
        .map(drop)
        .map_err(|e| e.to_string())
}

#[cfg(not(feature = "access-harness"))]
fn acp_one_shot(seat: &str) -> Result<(), String> {
    Err(format!(
        "this nika was built without agentic CLI adapters, so `{seat}` has no ACP one-shot"
    ))
}

#[cfg(test)]
mod tests;
