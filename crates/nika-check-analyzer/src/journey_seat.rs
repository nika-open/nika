// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The seat a task's model call goes through, when the file declares one: the selection that
//! serves the task, its own `access:` or else `run.access`, whose `via` names a seat, or held to
//! `acp` (declared, or selected by a declared `profile`) and naming none, whose seat a launch
//! chooses. Where an input picks the route, the call may go through each member of the choice.
//! `protocol: api` seats no session. The prompt and what
//! the seat reads then go through the seat, under the seat's own terms: the journey names the
//! seat, counts it as where a secret in a seated task's prompt goes, and never prints the API
//! provider's retention or training for that call. What the seat's terms say is known only where
//! a dated source states it for the model a task names ([`nika_types::access::SeatModelTerms`]);
//! everywhere else it stays unknown. A seat only a launch pins (`--access`) on a file that
//! declares no access is not in the file, and this static journey does not name it. A `mock`
//! model the file names literally, or through a bare `${{ const.* }}` reference, never goes
//! through a seat: the run refuses a seat for the rehearsal backend, so its task is not the seat's
//! and its endpoint reads as it does with no seat. A model an input names may be any model at
//! launch, whatever its default: its task stays on the seat as one that names no model, its terms
//! unknown. A model the journey cannot resolve (a template it does not read) stays on the seat:
//! the journey never drops a seat on a guess. Each alternative of a selection's `fallback:` list
//! is a route the call may take, judged as if it were the selection, with the model it names.

use nika_schema::raw::{RawAction, RawTask, RawWorkflow};
use nika_schema::selection::Selection;
use nika_types::access::{AccessProtocol, AccessRequirement, HarnessRuntime};
use serde::Serialize;

use crate::journey_types::{EndpointLocus, ModelEndpoint, SeatRef};
use crate::static_ref::bare_static_ref;

/// A seat the file declares, with the infer/agent tasks whose model calls go through it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct JourneySeat {
    /// The seat: named, or chosen at launch (its `id` null).
    pub seat: SeatRef,
    /// The infer/agent tasks it serves, in file order.
    pub tasks: Vec<String>,
    /// The tasks among them whose terms no dated source states (no model named, or a model the
    /// seat's source does not list): their terms are unknown.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub terms_unknown_for: Vec<String>,
    /// What the seat's terms say of what a named model receives, for each model a dated source
    /// covers; empty when no source covers one: the terms are then unknown.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub terms: Vec<SeatTerms>,
    /// Whether every task it serves names a model that executes on this machine. The model then
    /// runs here, but the seat, a third-party application, still receives the task data, and its
    /// own tools can carry it elsewhere: Nika cannot know that the data stays.
    #[serde(skip_serializing_if = "core::ops::Not::not")]
    pub local_models: bool,
}

/// What a seat's terms say of what one model receives, in Nika's words, with its source and the
/// day it was read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct SeatTerms {
    /// The model, as the workflow names it.
    pub model: String,
    /// What may happen to what it receives.
    pub says: String,
    /// Where the seat states it.
    pub source: String,
    /// The day that source was read (ISO 8601).
    pub read_on: String,
}

/// The tasks one declared seat serves, gathered in file order while the journey walks the file.
#[derive(Debug)]
struct Seated {
    /// The named seat's row; `None` when a launch chooses the seat.
    seat: Option<HarnessRuntime>,
    tasks: Vec<String>,
    terms_unknown_for: Vec<String>,
    terms: Vec<SeatTerms>,
    local_models: bool,
}

/// Every seat the file declares for its model calls, in the order its tasks name them. A task is
/// on the seat its own selection names, or the run's when it selects none
/// ([`nika_schema::selection`]): two routes are two seats, and each member of a choice an input
/// picks is one, since a run can take any of them.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct JourneySeats {
    seats: Vec<Seated>,
}

/// Where one task's model call goes, as the journey records it.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct RoutedCall {
    /// The endpoint of each route the call can take.
    pub endpoints: Vec<ModelEndpoint>,
    /// The seats its prompt goes through ([`SeatRef::label`]) and the routes of a choice, whatever
    /// model it names: each receives the prompt whether the model runs on this machine or not.
    pub through: Vec<String>,
}

/// The seat one selection puts a call on.
#[derive(Debug)]
enum Sits {
    /// The seat its `via` names.
    On(Box<HarnessRuntime>),
    /// No `via`, and held to `acp`, which admits only a seat: a launch chooses it.
    ChosenAtLaunch,
}

impl Sits {
    /// The seat `asked` puts a call on; `None` when it seats no session.
    fn of(asked: &AccessRequirement) -> Option<Self> {
        let protocol = asked.effective_protocol();
        if protocol == Some(AccessProtocol::Api) {
            return None;
        }
        match asked.via.as_deref() {
            Some(via) => HarnessRuntime::lookup(via).map(|row| Self::On(Box::new(row))),
            None => (protocol == Some(AccessProtocol::Acp)).then_some(Self::ChosenAtLaunch),
        }
    }

    fn row(self) -> Option<HarnessRuntime> {
        match self {
            Self::On(row) => Some(*row),
            Self::ChosenAtLaunch => None,
        }
    }
}

impl JourneySeats {
    /// Place the model call of `task`, whose model endpoint is `endpoint`, on every route its
    /// selection can take, when it calls a model other than the rehearsal backend the file names
    /// literally or through a bare `const.` reference. On a seat the endpoint is named as the
    /// seat's and its API provider's retention and training are left out, since the call does not
    /// go through that provider's API. A model a launch names counts as no model named: whatever
    /// its default, its terms read unknown and it is not a local model.
    #[must_use]
    pub fn route(
        &mut self,
        wf: &RawWorkflow,
        task: &RawTask,
        endpoint: Option<ModelEndpoint>,
    ) -> RoutedCall {
        let task_model = match &task.action {
            RawAction::Infer(a) => a.model.as_ref().map(|m| m.value.as_str()),
            RawAction::Agent(a) => a.model.as_ref().map(|m| m.value.as_str()),
            _ => return RoutedCall::default(),
        };
        let envelope = wf.model.as_ref().map(|model| model.value.as_str());
        let at_launch = task_model.or(envelope).is_some_and(bound_at_launch);
        let named = endpoint.as_ref().filter(|_| !at_launch);
        let rehearsal = named.is_some_and(|ep| nika_catalog::is_mock_model(&ep.model));
        let whole = Selection::of_task(wf, task);
        let selection = whole.filter(|_| !rehearsal);
        let asked = selection.map_or_else(Vec::new, |selection| selection.candidates());
        let picked = selection.is_some_and(|selection| selection.input().is_some());
        let mut call = RoutedCall::default();
        for asked in &asked {
            if let Some(sits) = Sits::of(asked) {
                let reference = self.note(sits.row(), &task.id.value, named);
                call.through.push(reference.label());
                call.endpoints
                    .extend(endpoint.clone().map(|ep| on_seat(ep, reference)));
            } else if picked && let Some(route) = &asked.via {
                // A provider the caller may pick: its own facts, never the model prefix's.
                call.through.push(route.clone());
                call.endpoints
                    .extend(endpoint.clone().map(|ep| ep.over_route(route)));
            }
        }
        // Each alternative of the list is placed after the routes of the selection.
        let mut listed = RoutedCall::default();
        // The rehearsal filter is per route: an alternative that runs a real model is placed
        // even when the selection rehearses on the mock backend.
        let alternatives = (whole.map_or_else(Vec::new, |selection| selection.alternatives()))
            .into_iter()
            .filter(|(_, own)| !own.map_or(rehearsal, nika_catalog::is_mock_model))
            .collect();
        let reached = (endpoint.as_ref(), named.filter(|_| !rehearsal));
        self.alternatives(&task.id.value, alternatives, reached, &mut listed);
        if call.endpoints.is_empty() {
            call.endpoints.extend(endpoint);
        }
        call.endpoints.extend(listed.endpoints);
        call.through.extend(listed.through);
        call
    }

    /// Each alternative of the task's `fallback:` list is a route its call may take (spec 01 §run ·
    /// Declared alternatives), with the model it names, else the task's (`endpoint`, the model the
    /// file `named`): a seat it names receives the prompt, and an API route is a destination of
    /// its own, read with its own facts.
    fn alternatives(
        &mut self,
        id: &str,
        alternatives: Vec<(AccessRequirement, Option<&str>)>,
        (endpoint, named): (Option<&ModelEndpoint>, Option<&ModelEndpoint>),
        call: &mut RoutedCall,
    ) {
        for (route, model) in alternatives {
            let own = model.map(|model| ModelEndpoint::resolved(id.to_owned(), model.to_owned()));
            let reached = own.clone().or_else(|| endpoint.cloned());
            if let Some(sits) = Sits::of(&route) {
                let reference = self.note(sits.row(), id, own.as_ref().or(named));
                call.through.push(reference.label());
                call.endpoints
                    .extend(reached.map(|ep| on_seat(ep, reference)));
            } else if let Some(via) = &route.via {
                call.through.push(via.clone());
                call.endpoints.extend(reached.map(|ep| ep.over_route(via)));
            }
        }
    }

    /// Note the task `id`, whose model endpoint is `named` when the file names one, on `seat`.
    fn note(
        &mut self,
        seat: Option<HarnessRuntime>,
        id: &str,
        named: Option<&ModelEndpoint>,
    ) -> SeatRef {
        let known = |seated: &Seated| seated.seat.map(|s| s.id) == seat.map(|s| s.id);
        let at = self.seats.iter().position(known).unwrap_or_else(|| {
            self.seats.push(Seated {
                seat,
                tasks: Vec::new(),
                terms_unknown_for: Vec::new(),
                terms: Vec::new(),
                local_models: true,
            });
            self.seats.len() - 1
        });
        let seated = &mut self.seats[at];
        seated.tasks.push(id.to_owned());
        seated.local_models &= named.is_some_and(|ep| ep.locus == EndpointLocus::Local);
        let free_terms = seat.and_then(|seat| seat.free_model_terms);
        match named
            .zip(free_terms)
            .filter(|(ep, terms)| terms.covers(&ep.model))
        {
            Some((ep, terms)) => {
                if !seated.terms.iter().any(|known| known.model == ep.model) {
                    seated.terms.push(SeatTerms {
                        model: ep.model.clone(),
                        says: terms.says.to_owned(),
                        source: terms.source.to_owned(),
                        read_on: terms.read_on.to_owned(),
                    });
                }
            }
            None => seated.terms_unknown_for.push(id.to_owned()),
        }
        seated.reference()
    }

    /// The journey's seats, each one serving a task.
    #[must_use]
    pub fn finish(self) -> Vec<JourneySeat> {
        (self.seats.into_iter())
            .map(|seated| JourneySeat {
                seat: seated.reference(),
                tasks: seated.tasks,
                terms_unknown_for: seated.terms_unknown_for,
                terms: seated.terms,
                local_models: seated.local_models,
            })
            .collect()
    }
}

/// `ep` through the seat `reference`, its API provider's retention and training left out.
fn on_seat(mut ep: ModelEndpoint, reference: SeatRef) -> ModelEndpoint {
    ep.seat = Some(reference);
    ep.retention = None;
    ep.trains = None;
    ep
}

impl Seated {
    fn reference(&self) -> SeatRef {
        SeatRef::new(self.seat.map(|seat| seat.id.to_owned()))
    }
}

/// Whether `model` is a value a launch binds: a bare `inputs.` reference, which may name any
/// model whatever its declared default.
fn bound_at_launch(model: &str) -> bool {
    bare_static_ref(model).is_some_and(|(authority, _)| authority == "inputs.")
}
