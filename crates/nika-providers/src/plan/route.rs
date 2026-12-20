// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! One route of the frozen plan: the lanes, the seat and the requirement of the
//! tasks one selection serves. It may be asked about a model, because whoever
//! holds it has already named the task it is for
//! ([`super::ExecutionAccessPlan::task`]).

use std::collections::BTreeMap;

use nika_types::access::{
    AccessClass, AccessPlan, AccessProtocol, AccessRequirement, HarnessRuntime, RejectionDimension,
    RouteLeft,
};

use super::declared;
use crate::probe::ProviderProbe;
use crate::resolve_access::{
    AccessCandidate, AccessRefusal, PinRefusal, VerbNeeds, access_plan_map, candidates_for,
    provider_of, refuse_pin_for_verbs, resolve_access,
};

/// What ONE static model is asked to do — the verbs that read it. A
/// harness candidate is judged against these: an ACP-only seat drives
/// `agent:`, never a one-shot `infer:` (the infer-grade attestation).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ModelNeed {
    /// The requested `provider/name` (templated models never reach here).
    pub model: String,
    /// At least one `infer:` task runs on it.
    pub infer: bool,
    /// At least one `agent:` task runs on it.
    pub agent: bool,
}

impl ModelNeed {
    /// Construct (INV-019).
    #[must_use]
    pub fn new(model: impl Into<String>, infer: bool, agent: bool) -> Self {
        Self {
            model: model.into(),
            infer,
            agent,
        }
    }
}

/// One admitted lane — the plan for one static model plus how many
/// paths competed for it. The announce's « chosen over … » tail NAMES
/// the outranked paths from `plan.outranked`; this count is its
/// fallback when no outranked row was recorded — never a second
/// enumeration.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ResolvedLane {
    /// The admitted access decision.
    pub plan: AccessPlan,
    /// Every path this machine offered for the model (admitted + rejected).
    pub candidates: usize,
}

/// The verdict for one static model.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum LaneVerdict {
    /// A path was admitted.
    Admitted(ResolvedLane),
    /// No path survived — every candidate carries its witness.
    Refused(AccessRefusal),
}

/// The route of the tasks one selection serves.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RoutePlan {
    /// Every static model → its verdict (`BTreeMap` · deterministic order).
    pub(super) lanes: BTreeMap<String, LaneVerdict>,
    /// The operator's `--access` pin, verbatim.
    pub(super) pin: Option<String>,
    /// The ONE harness seat this route may spawn (a pinned seat serves
    /// every model; a resolved seat serves its own harness lanes).
    pub(super) seat: Option<String>,
    /// A refused pin (NIKA-1800..1803) — the plan is not runnable. A
    /// refused authored requirement rides here too: the file's `via` is
    /// judged exactly as the same `--access` token would be.
    pub(super) pin_refusal: Option<PinRefusal>,
    /// The authored access requirement this route was resolved under —
    /// `None` when the file selects nothing for its tasks.
    pub(super) requirement: Option<AccessRequirement>,
    /// Why the selection names no route at all: the input its `via:` reads gave none the file
    /// offers. It outlives a dropped launch judgment, so no call is ever made on another route.
    unpicked: Option<PinRefusal>,
    /// The models only a closed choice offers (a check with no caller): their lanes are listed,
    /// and a run takes the one its inputs pick, so none refuses the route.
    pub(super) offered: std::collections::BTreeSet<String>,
    /// The probe rows a pinned or declared plan was resolved over, kept so
    /// a model rendered at dispatch is judged by the same resolver on the
    /// same rows ([`Self::task_lane`]); empty for an unpinned, undeclared
    /// plan.
    pub(super) rows: Vec<ProviderProbe>,
    /// The class of « served nothing » the authored selection's own refusal is, where the law
    /// that refused it names one ([`Self::launch_left`]).
    pub(super) left: Option<RouteLeft>,
}

impl RoutePlan {
    /// Construct (INV-019) from a resolution of the caller's own.
    pub(super) fn new(
        lanes: BTreeMap<String, LaneVerdict>,
        pin: Option<String>,
        seat: Option<String>,
        pin_refusal: Option<PinRefusal>,
    ) -> Self {
        Self {
            lanes,
            pin,
            seat,
            pin_refusal,
            ..Self::default()
        }
    }

    /// Resolve one route over `probes`: the file's selection when it declares one, else the
    /// engine's own resolution under the operator's `pin`.
    ///
    /// `scope` is the needs and verbs of the tasks that ask the requirement's effort ([`declared`]).
    pub(super) fn resolve(
        (needs, verbs): (&[ModelNeed], VerbNeeds),
        scope: (&[ModelNeed], VerbNeeds),
        probes: &[ProviderProbe],
        pin: Option<&str>,
        requirement: Option<&AccessRequirement>,
    ) -> Self {
        match requirement {
            Some(asked) => declared::resolve((needs, verbs), scope, probes, pin, asked),
            None => Self::resolve_undeclared(needs, probes, pin, verbs),
        }
    }

    /// This route as a task that rides it with an effort of its own takes it (spec 01 §run:
    /// `reasoning:` alone keeps the run's route): the same seat and lanes for its models, its
    /// requirement the route's with `effort` asked in the block `site`, and that effort judged
    /// for its own models (`needs` · `verbs`). The route's own refusal stays the route's; an
    /// effort it does not offer is `not_offered`, so the next route of a `fallback:` list takes
    /// the task at launch (spec 01 §run · Declared alternatives, « At launch »).
    pub(super) fn ridden(
        &self,
        task: &str,
        (needs, verbs): (&[ModelNeed], VerbNeeds),
        (effort, site): (Option<&str>, nika_types::access::SelectionSite),
    ) -> Self {
        let mut route = self.clone();
        route
            .lanes
            .retain(|model, _| needs.iter().any(|need| need.model == *model));
        let access_site = (self.requirement.as_ref())
            .map_or(nika_types::access::SelectionSite::Run, |asked| {
                asked.access_site
            });
        let asked = (self.requirement.clone().unwrap_or_default())
            .with_effort(effort.map(str::to_owned))
            .written_in(access_site, site);
        for verdict in route.lanes.values_mut() {
            if let LaneVerdict::Admitted(lane) = verdict {
                lane.plan.requirement = Some(Box::new(asked.clone()));
            }
        }
        if route.pin_refusal.is_none()
            && let Some(message) = declared::rider_refusal(&route, &asked, (needs, verbs))
        {
            route.pin_refusal = Some(PinRefusal::NoPath { message });
            route.left = Some(RouteLeft::NotOffered);
            route.name_task(task);
        }
        route.requirement = Some(asked);
        route
    }

    /// A route nothing picked, refused with `witness` at launch and at dispatch alike.
    pub(super) fn unpicked(pin: Option<&str>, witness: &str) -> Self {
        let refusal = PinRefusal::NoPath {
            message: format!(
                "{witness} — no route was picked, and none takes its place (nothing ran)"
            ),
        };
        Self {
            pin: pin.map(str::to_owned),
            pin_refusal: Some(refusal.clone()),
            unpicked: Some(refusal),
            ..Self::default()
        }
    }

    /// The resolution of a file that selects nothing: every static model under the pin, or
    /// through the ONE resolver.
    pub(super) fn resolve_undeclared(
        needs: &[ModelNeed],
        probes: &[ProviderProbe],
        pin: Option<&str>,
        verbs: VerbNeeds,
    ) -> Self {
        let statics: Vec<&ModelNeed> = needs.iter().filter(|n| !n.model.contains("${{")).collect();
        match pin {
            // A pinned plan keeps its rows: a model rendered at dispatch is then
            // judged under the same pin on the same rows (`task_lane`).
            Some(pin) => Self {
                rows: probes.to_vec(),
                ..pinned_plan(&statics, probes, pin, verbs)
            },
            None => resolved_plan(&statics, probes),
        }
    }

    /// Name `task` in the route's own refusal: it is that task's selection that refuses.
    pub(super) fn name_task(&mut self, task: &str) {
        let name = |refusal: PinRefusal| {
            declared::reworded(refusal, |message| format!("task `{task}` · {message}"))
        };
        self.pin_refusal = self.pin_refusal.take().map(name);
        self.unpicked = self.unpicked.take().map(name);
    }

    /// The authored requirement its tasks share, when the file selects one for them: what each
    /// of their calls is asked to honor, and what its receipt and its resume identity name.
    #[must_use]
    pub const fn requirement(&self) -> Option<&AccessRequirement> {
        self.requirement.as_ref()
    }

    /// The route token the plan was resolved under: the operator's
    /// `--access`, else the file's `via`, else the class its declared
    /// protocol names (`acp` → `harness` · `api` → `api`).
    #[must_use]
    pub fn route_pin(&self) -> Option<&str> {
        self.pin
            .as_deref()
            .or_else(|| self.requirement.as_ref().and_then(declared::route_of))
    }

    /// The resume identity's pin half: the operator's flag, joined with
    /// the authored requirement's behavior-bearing identity when there is
    /// one (a task resumed under another route, protocol, service tier or
    /// effort runs again instead of reusing its output). A route
    /// without a requirement answers the flag alone, exactly as before. The
    /// identity is the rendered selection's, named by the block that wrote it
    /// (`run.access[…]`, `agent.access[…]`).
    #[must_use]
    pub fn resume_pin(&self) -> Option<String> {
        // Named by the block that wrote it: `run.access` for the run's, unchanged.
        let identity = (self.requirement.as_ref())
            .map(|asked| (asked.access_block(), asked.identity()))
            .filter(|(_, id)| !id.is_empty());
        match (self.pin.as_deref(), identity) {
            (pin, None) => pin.map(str::to_owned),
            (None, Some((block, id))) => Some(format!("{block}[{id}]")),
            (Some(pin), Some((block, id))) => Some(format!("{pin} · {block}[{id}]")),
        }
    }

    /// The admitted lane for `model`, when there is one.
    #[must_use]
    pub fn lane(&self, model: &str) -> Option<&ResolvedLane> {
        match self.lanes.get(model) {
            Some(LaneVerdict::Admitted(lane)) => Some(lane),
            _ => None,
        }
    }

    /// The verdict of `model` on this route, admitted or refused; `None` for a model the route
    /// holds no lane for (one rendered at dispatch).
    #[must_use]
    pub fn verdict(&self, model: &str) -> Option<&LaneVerdict> {
        self.lanes.get(model)
    }

    /// Every admitted lane, in model order.
    pub fn admitted(&self) -> impl Iterator<Item = (&str, &ResolvedLane)> {
        self.lanes
            .iter()
            .filter_map(|(model, verdict)| match verdict {
                LaneVerdict::Admitted(lane) => Some((model.as_str(), lane)),
                LaneVerdict::Refused(_) => None,
            })
    }

    /// The first refused lane, in model order.
    #[must_use]
    pub fn first_refused(&self) -> Option<(&str, &AccessRefusal)> {
        (self.lanes.iter())
            .filter(|(model, _)| !self.offered.contains(*model))
            .find_map(|(model, verdict)| match verdict {
                LaneVerdict::Refused(refusal) => Some((model.as_str(), refusal)),
                LaneVerdict::Admitted(_) => None,
            })
    }

    /// The refused pin or selection, when one refuses the whole route.
    #[must_use]
    pub const fn pin_refusal(&self) -> Option<&PinRefusal> {
        self.pin_refusal.as_ref()
    }

    /// Every static model has an admitted path and no pin was refused.
    #[must_use]
    pub fn is_admitted(&self) -> bool {
        self.pin_refusal.is_none() && self.first_refused().is_none()
    }

    /// Why a launch refuses this route, as a class of « served nothing » (spec 17 §Routes tried):
    /// nothing was sent on a route a launch refuses, so the next route of a `fallback:` list may
    /// take its place (spec 01 §run · Declared alternatives, « At launch »). `None` when the route
    /// is admitted, and when its refusal is one the engine cannot place in a class (a policy, an
    /// operator's `--access` that contradicts the file, a route nothing picked): such a refusal
    /// hands nothing over. A route without a list is refused whatever its class.
    ///
    /// - A seat whose application is absent, a build without adapters, a local server that
    ///   answers nothing and a route id no one knows here are `unreachable`.
    /// - A seat whose application is installed and not signed in, and a provider whose every
    ///   candidate lacks its credential, are `signed_out`.
    /// - A protocol, a profile, a model, a tier or an effort the route does not offer is
    ///   `not_offered`, whether this machine or the route's own table decides it.
    /// - An `infer:` one-shot a seat cannot give is `not_infer_grade`.
    #[must_use]
    pub fn launch_left(&self) -> Option<RouteLeft> {
        if self.is_admitted() || self.unpicked.is_some() {
            return None;
        }
        if let Some(class) = self.left {
            return Some(class);
        }
        match &self.pin_refusal {
            // An adapter or a CLI this machine lacks.
            Some(PinRefusal::Unavailable { .. }) => Some(RouteLeft::Unreachable),
            Some(PinRefusal::NoPath { .. }) => self.seat_signed_out().or_else(|| self.lanes_left()),
            Some(_) => None,
            None => self.lanes_left(),
        }
    }

    /// The class the refused lanes of this route name together, read from their typed
    /// witnesses: every candidate without its credential is `signed_out`, every local server
    /// that answers nothing is `unreachable`; any other mix names no class.
    fn lanes_left(&self) -> Option<RouteLeft> {
        let refused: Vec<&AccessRefusal> = (self.lanes.values())
            .filter_map(|verdict| match verdict {
                LaneVerdict::Refused(refusal) => Some(refusal),
                LaneVerdict::Admitted(_) => None,
            })
            .collect();
        let every = |dimension: RejectionDimension| {
            !refused.is_empty()
                && (refused.iter()).all(|refusal| {
                    !refusal.rejected.is_empty()
                        && (refusal.rejected.iter()).all(|r| r.dimension == dimension)
                })
        };
        if every(RejectionDimension::NotConfigured) {
            Some(RouteLeft::SignedOut)
        } else if every(RejectionDimension::NotLive) {
            Some(RouteLeft::Unreachable)
        } else {
            None
        }
    }

    /// `signed_out` when the route the file names is a seat this machine has, installed and not
    /// signed in, as its probe row says.
    fn seat_signed_out(&self) -> Option<RouteLeft> {
        let via = self.requirement.as_ref()?.via.as_deref()?;
        HarnessRuntime::lookup(via)?;
        let row = self.rows.iter().find(|row| row.id == via)?;
        let installed = row.key_present || row.product_present;
        (installed && !row.readiness.configured).then_some(RouteLeft::SignedOut)
    }

    /// The seat the route spawns, whichever of its tasks' models ride it: what a task that
    /// names no model needs, since it rides a seat or nothing.
    #[must_use]
    pub fn seat(&self) -> Option<&str> {
        self.seat.as_deref()
    }

    /// The harness seat that serves `model` on this route: a pinned seat serves every
    /// model (the envelope `model:` is a hint under a seat pin, never a
    /// serves-filter); a resolved seat serves only the lanes that chose
    /// it. `None` = the provider path (API · local · mock).
    #[must_use]
    pub fn seat_for(&self, model: &str) -> Option<&str> {
        let seat = self.seat.as_deref()?;
        if self.pin_is_seat() {
            return Some(seat);
        }
        self.lane(model)
            .filter(|lane| lane.plan.chosen == AccessClass::Harness && lane.plan.access == seat)
            .map(|_| seat)
    }

    /// [`Self::seat_for`], or the seat the file's own `via` names when this machine admits none:
    /// the seat a static law is judged on, whatever this machine offers.
    #[must_use]
    pub fn seat_named_for(&self, model: &str) -> Option<&str> {
        self.seat_for(model).or_else(|| {
            (self.requirement.as_ref()?.via.as_deref())
                .filter(|via| HarnessRuntime::lookup(via).is_some())
        })
    }

    /// Whether the file holds the route to an ACP session (declared, or selected by a profile).
    #[must_use]
    pub fn over_acp(&self) -> bool {
        (self.requirement.as_ref()).and_then(AccessRequirement::effective_protocol)
            == Some(AccessProtocol::Acp)
    }

    /// The refusal of a selection nothing picked a route for.
    pub(super) const fn unpicked_refusal(&self) -> Option<&PinRefusal> {
        self.unpicked.as_ref()
    }

    fn pin_is_seat(&self) -> bool {
        self.route_pin().is_some_and(|pin| {
            HarnessRuntime::lookup(pin).is_some() || pin == AccessClass::Harness.as_str()
        })
    }
}

impl ResolvedLane {
    /// Construct (INV-019).
    #[must_use]
    pub fn new(plan: AccessPlan, candidates: usize) -> Self {
        Self { plan, candidates }
    }
}

/// A pin is a pin: the pin judge (NIKA-180x · the same teaching the
/// admission gate speaks) decides first; the lanes are the pinned
/// resolution the boot manifest already stamped before this module.
fn pinned_plan(
    needs: &[&ModelNeed],
    probes: &[ProviderProbe],
    pin: &str,
    verbs: VerbNeeds,
) -> RoutePlan {
    let models: Vec<&str> = needs.iter().map(|n| n.model.as_str()).collect();
    let has_infer = verbs.infer || needs.iter().any(|n| n.infer);
    let has_agent = verbs.agent || needs.iter().any(|n| n.agent);
    let pin_refusal =
        refuse_pin_for_verbs(models.iter().copied(), probes, pin, has_infer, has_agent);
    // The admitted lanes come from the ONE pinned resolver (a ready seat
    // pin serves EVERY static model — the envelope `model:` is a hint
    // there); every static model the resolver dropped keeps its lane as
    // REFUSED with the witnesses (wave 2: a refused lane must reach
    // `check`'s ACCESS rung; the map used to drop it silently).
    let owned: Vec<String> = models.iter().map(|m| (*m).to_owned()).collect();
    let mut lanes: BTreeMap<String, LaneVerdict> = access_plan_map(&owned, probes, Some(pin))
        .into_iter()
        .map(|(model, plan)| {
            let candidates = candidates_for(probes, provider_of(&model)).len();
            (
                model,
                LaneVerdict::Admitted(ResolvedLane { plan, candidates }),
            )
        })
        .collect();
    for model in &models {
        if lanes.contains_key(*model) {
            continue;
        }
        let candidates = candidates_for(probes, provider_of(model));
        let verdict = match resolve_access(model, &candidates, None, Some(pin)) {
            Ok(plan) => LaneVerdict::Admitted(ResolvedLane {
                plan,
                candidates: candidates.len(),
            }),
            Err(refusal) => LaneVerdict::Refused(refusal),
        };
        lanes.insert((*model).to_owned(), verdict);
    }
    let seat = if pin_refusal.is_none() {
        pinned_seat(pin, probes)
    } else {
        None
    };
    RoutePlan::new(lanes, Some(pin.to_owned()), seat, pin_refusal)
}

fn pinned_seat(pin: &str, probes: &[ProviderProbe]) -> Option<String> {
    if let Some(rt) = HarnessRuntime::lookup(pin) {
        return Some(rt.id.to_owned());
    }
    (pin == AccessClass::Harness.as_str())
        .then(|| first_ready_seat(probes).map(str::to_owned))
        .flatten()
}

#[cfg(feature = "access-harness")]
fn first_ready_seat(probes: &[ProviderProbe]) -> Option<&str> {
    crate::resolve_access::first_ready_infer_harness(probes)
        .or_else(|| crate::resolve_access::first_ready_harness(probes))
}

#[cfg(not(feature = "access-harness"))]
fn first_ready_seat(probes: &[ProviderProbe]) -> Option<&str> {
    crate::resolve_access::first_ready_harness(probes)
}

/// The unpinned resolution: every model through the ONE resolver over
/// the candidates this machine offers, with the verb-eligibility law
/// applied to harness rows, and ONE seat per run.
fn resolved_plan(needs: &[&ModelNeed], probes: &[ProviderProbe]) -> RoutePlan {
    let mut lanes = BTreeMap::new();
    let mut seat: Option<String> = None;
    for need in needs {
        let candidates: Vec<AccessCandidate> = candidates_for(probes, provider_of(&need.model))
            .into_iter()
            .map(|c| eligible(c, need, seat.as_deref(), probes))
            .collect();
        let verdict = match resolve_access(&need.model, &candidates, None, None) {
            Ok(plan) => {
                if plan.chosen == AccessClass::Harness && seat.is_none() {
                    seat = Some(plan.access.clone());
                }
                LaneVerdict::Admitted(ResolvedLane {
                    plan,
                    candidates: candidates.len(),
                })
            }
            Err(refusal) => LaneVerdict::Refused(refusal),
        };
        lanes.insert(need.model.clone(), verdict);
    }
    RoutePlan::new(lanes, None, seat, None)
}

/// A harness row stays a candidate but loses its admissibility (with a
/// witness the judge prints verbatim) when it cannot honor the verbs
/// that read the model — an ACP-only seat never serves a one-shot
/// `infer:` — or when another seat already holds this run (one seat per
/// run; a second adapter would be a second execution boundary).
fn eligible(
    c: AccessCandidate,
    need: &ModelNeed,
    seat: Option<&str>,
    probes: &[ProviderProbe],
) -> AccessCandidate {
    if c.class != AccessClass::Harness || !c.configured {
        return c;
    }
    if let Some(seated) = seat
        && seated != c.access
    {
        let id = c.access.clone();
        return ineligible(
            c,
            format!(
                "one seat per run · `{seated}` already holds it (pin `--access {id}` to choose)"
            ),
        );
    }
    if need.infer && !infer_grade_ready(&c.access, probes) {
        let id = c.access.clone();
        return ineligible(
            c,
            format!("`{id}` is not infer-grade for a one-shot infer: (pin it for agent: only)"),
        );
    }
    c
}

fn ineligible(c: AccessCandidate, witness: String) -> AccessCandidate {
    AccessCandidate::new(c.access, c.class, false)
        .with_billing(c.billing)
        .with_fix_var(witness)
}

fn infer_grade_ready(id: &str, probes: &[ProviderProbe]) -> bool {
    HarnessRuntime::lookup(id)
        .is_some_and(|rt| crate::resolve_access::named_infer_grade_ready(rt, probes))
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests;
