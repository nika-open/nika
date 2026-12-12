// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The seat a task's model call goes through, when the file declares one: a `run.access.via`
//! that names a seat, or a run held to `acp` (declared, or selected by a declared `profile`) that
//! names none, whose seat a launch chooses. `protocol: api` seats no session. The prompt and what
//! the seat reads then go through the seat, under the seat's own terms: the journey names the
//! seat, counts it as where a secret in a seated task's prompt goes, and never prints the API
//! provider's retention or training for that call. What the seat's terms say is known only where
//! a dated source states it for the model a task names ([`nika_types::access::SeatModelTerms`]);
//! everywhere else it stays unknown. A seat only a launch pins (`--access`) on a file that
//! declares no access is not in the file, and this static journey does not name it.

use nika_schema::raw::{RawAction, RawWorkflow};
use nika_types::access::{AccessProtocol, HarnessRuntime};
use serde::Serialize;

use crate::journey_types::{EndpointLocus, ModelEndpoint, SeatRef};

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

/// The tasks a declared seat serves, gathered in file order while the journey walks the file.
#[derive(Debug)]
pub struct Seated {
    /// The named seat's row; `None` when a launch chooses the seat.
    seat: Option<HarnessRuntime>,
    tasks: Vec<String>,
    terms_unknown_for: Vec<String>,
    terms: Vec<SeatTerms>,
    local_models: bool,
}

impl Seated {
    /// The seat the file declares for its model calls, when it declares one, with no task yet:
    /// the seat its `via` names, or, with no `via`, the seat a launch chooses for a run held to
    /// `acp`, which admits only a seat.
    #[must_use]
    pub fn declared(wf: &RawWorkflow) -> Option<Self> {
        let requirement = wf.run.as_ref()?.value.access_requirement()?;
        let protocol = requirement.effective_protocol();
        if protocol == Some(AccessProtocol::Api) {
            return None;
        }
        let seat = match requirement.via.as_deref() {
            Some(via) => Some(HarnessRuntime::lookup(via)?),
            None if protocol == Some(AccessProtocol::Acp) => None,
            None => return None,
        };
        Some(Self {
            seat,
            tasks: Vec::new(),
            terms_unknown_for: Vec::new(),
            terms: Vec::new(),
            local_models: true,
        })
    }

    /// Note the task `id`, whose action is `action` and whose model endpoint is `endpoint`, on the
    /// declared seat when there is one and the task calls a model (`infer:` or `agent:`). Returns
    /// where that task's prompt goes: the seat ([`SeatRef::label`]), whatever its model, since the
    /// seat receives the prompt whether the model runs on this machine or not.
    #[must_use]
    pub fn note_on(
        seated: Option<&mut Self>,
        id: &str,
        action: &RawAction,
        endpoint: Option<&ModelEndpoint>,
    ) -> Option<String> {
        let seated =
            seated.filter(|_| matches!(action, RawAction::Infer(_) | RawAction::Agent(_)))?;
        seated.tasks.push(id.to_owned());
        let local = endpoint.is_some_and(|ep| ep.locus == EndpointLocus::Local);
        seated.local_models &= local;
        let free_terms = seated.seat.and_then(|seat| seat.free_model_terms);
        match endpoint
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
        Some(seated.reference().label())
    }

    /// The endpoint `ep` as the journey records it: on the declared seat when there is one,
    /// named as the seat's, its API provider's retention and training left out, since the call
    /// does not go through that provider's API.
    #[must_use]
    pub fn place(seated: Option<&Self>, mut ep: ModelEndpoint) -> ModelEndpoint {
        if let Some(seated) = seated {
            ep.seat = Some(seated.reference());
            ep.retention = None;
            ep.trains = None;
        }
        ep
    }

    /// The journey's seats: this one, when it serves a task.
    #[must_use]
    pub fn finish(self) -> Vec<JourneySeat> {
        if self.tasks.is_empty() {
            return Vec::new();
        }
        vec![JourneySeat {
            seat: self.reference(),
            tasks: self.tasks,
            terms_unknown_for: self.terms_unknown_for,
            terms: self.terms,
            local_models: self.local_models,
        }]
    }

    fn reference(&self) -> SeatRef {
        SeatRef::new(self.seat.map(|seat| seat.id.to_owned()))
    }
}
