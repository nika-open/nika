// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The seat a task's model call goes through, when the file declares one: a `run.access.via`
//! that names a seat, with no `protocol: api` (which seats no session). The prompt and what the
//! seat reads then leave the machine through the seat, under the seat's own terms: the journey
//! names the seat and never prints the API provider's retention or training for that call. What
//! the seat's terms say is known only where a dated source states it for the model a task names
//! ([`nika_types::access::SeatModelTerms`]); everywhere else it stays unknown. A seat only a
//! launch pins (`--access`) is not in the file, and this static journey does not name it.

use nika_schema::raw::{RawAction, RawWorkflow};
use nika_types::access::{AccessProtocol, HarnessRuntime};
use serde::Serialize;

use crate::journey_types::ModelEndpoint;

/// A seat the file declares, with the infer/agent tasks whose model calls go through it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct JourneySeat {
    /// The seat (`opencode` · `codex` · …).
    pub seat: String,
    /// The infer/agent tasks it serves, in file order.
    pub tasks: Vec<String>,
    /// What the seat's terms say of what a named model receives, for each model a dated source
    /// covers; empty when no source covers one: the terms are then unknown.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub terms: Vec<SeatTerms>,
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
    seat: HarnessRuntime,
    tasks: Vec<String>,
    terms: Vec<SeatTerms>,
}

impl Seated {
    /// The seat the file declares for its model calls, when it declares one, with no task yet.
    #[must_use]
    pub fn declared(wf: &RawWorkflow) -> Option<Self> {
        let access = (wf.run.as_ref()).and_then(|run| run.value.access.as_ref())?;
        if access.protocol == Some(AccessProtocol::Api) {
            return None;
        }
        let seat = HarnessRuntime::lookup(access.via.as_deref()?)?;
        Some(Self {
            seat,
            tasks: Vec::new(),
            terms: Vec::new(),
        })
    }

    /// Note the task `id`, whose action is `action` and whose model endpoint is `endpoint`, on the
    /// declared seat when there is one and the task calls a model (`infer:` or `agent:`).
    pub fn note_on(
        seated: Option<&mut Self>,
        id: &str,
        action: &RawAction,
        endpoint: Option<&ModelEndpoint>,
    ) {
        let Some(seated) =
            seated.filter(|_| matches!(action, RawAction::Infer(_) | RawAction::Agent(_)))
        else {
            return;
        };
        seated.tasks.push(id.to_owned());
        let Some(model) = endpoint.map(|ep| ep.model.as_str()) else {
            return;
        };
        if let Some(terms) = seated.seat.free_model_terms
            && terms.covers(model)
            && !seated.terms.iter().any(|known| known.model == model)
        {
            seated.terms.push(SeatTerms {
                model: model.to_owned(),
                says: terms.says.to_owned(),
                source: terms.source.to_owned(),
                read_on: terms.read_on.to_owned(),
            });
        }
    }

    /// The endpoint `ep` as the journey records it: on the declared seat when there is one,
    /// named as the seat's, its API provider's retention and training left out, since the call
    /// does not go through that provider's API.
    #[must_use]
    pub fn place(seated: Option<&Self>, mut ep: ModelEndpoint) -> ModelEndpoint {
        if let Some(seated) = seated {
            ep.seat = Some(seated.seat.id.to_owned());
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
            seat: self.seat.id.to_owned(),
            tasks: self.tasks,
            terms: self.terms,
        }]
    }
}
