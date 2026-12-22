// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The data journey's endpoint records: where a model endpoint executes and what the catalog
//! sources of it. Moved verbatim out of `nika-check`'s `data_journey.rs` at its 25k wall
//! (ADR-154); `nika-check` re-exports both at their historical paths.

use serde::Serialize;

/// Where one model endpoint executes, statically — the catalog's
/// sovereignty facts (deployment tags · the sourced `zdr`), never a
/// ping. `Unknown` is a stance, not a guess: an unrecognized provider
/// is never promoted to `Cloud` (no over-claim) and never excused to
/// `Local`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum EndpointLocus {
    /// Runs on the operator's machine (local deployment tag · mock).
    #[default]
    Local,
    /// A recognized third-party cloud endpoint — data leaves the machine.
    Cloud,
    /// The provider resolved to nothing the catalog knows.
    Unknown,
}

/// One model endpoint a task resolves to — the provider's identity and
/// its SOURCED data facts (the catalog's vendored policy). An absent
/// policy stays absent (never a fabricated "safe").
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ModelEndpoint {
    /// The task resolving to this model.
    pub task: String,
    /// The resolved `<provider>/<model>` (task override ?? envelope).
    pub model: String,
    /// The provider id (`openai` · `ollama` · …).
    pub provider: String,
    /// The catalog knows this provider.
    pub recognized: bool,
    /// The catalog carries an output price for the model.
    pub priced: bool,
    /// Where the call executes.
    pub locus: EndpointLocus,
    /// The sourced API-payload retention, as the policy states it.
    pub retention: Option<String>,
    /// The sourced training class (`no` · `opt-out` · `split` · …).
    pub trains: Option<String>,
    /// The seat the call goes through, when the file declares one: never the API's terms.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seat: Option<SeatRef>,
}

/// The seat a model call goes through: the one the task's selection names (its own `access.via`,
/// else the run's), or the one a launch chooses when it is held to `acp` without naming a seat. Present only on a
/// seated call, so a reader never takes a seat it cannot name for no seat at all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct SeatRef {
    /// The seat (`opencode` · `codex` · …); null when a launch chooses it.
    pub id: Option<String>,
}

impl SeatRef {
    /// The seat named `id`, or the one a launch chooses when `id` is `None`.
    #[must_use]
    pub const fn new(id: Option<String>) -> Self {
        Self { id }
    }

    /// How a row and a secret's destination name it: `seat <id>`, or `a seat chosen at launch`.
    #[must_use]
    pub fn label(&self) -> String {
        self.id.as_ref().map_or_else(
            || "a seat chosen at launch".to_owned(),
            |id| format!("seat {id}"),
        )
    }
}

impl ModelEndpoint {
    /// The endpoint the task `task` resolves to for `model`, with the catalog's sourced facts of
    /// its provider: recognized or not, priced or not, where it executes, its retention and its
    /// training class. No seat: the journey places it on one ([`crate::journey_seat`]).
    #[must_use]
    pub fn resolved(task: String, model: String) -> Self {
        let provider = model
            .split_once('/')
            .map_or(model.as_str(), |(p, _)| p)
            .to_owned();
        let priced = nika_catalog::find_pricing_for(&model).is_some();
        Self {
            task,
            model,
            provider: String::new(),
            recognized: false,
            priced,
            locus: EndpointLocus::Unknown,
            retention: None,
            trains: None,
            seat: None,
        }
        .over_route(&provider)
    }

    /// The same call over the provider `route`, with the catalog's sourced facts of it: one of
    /// the routes a choice offers, which may not be the model's own prefix.
    #[must_use]
    pub fn over_route(mut self, route: &str) -> Self {
        let known = nika_catalog::find_provider(route);
        let policy = known.and_then(|p| p.data_policy);
        route.clone_into(&mut self.provider);
        self.recognized = known.is_some();
        self.locus = match known.map_or(EndpointLocus::Unknown, locus_of) {
            EndpointLocus::Local if names_a_cloud(&self.model) => EndpointLocus::Unknown,
            locus => locus,
        };
        self.retention = policy.map(|d| d.retention.to_owned());
        self.trains = policy.map(|d| d.trains.to_owned());
        self
    }
}

/// The catalog's sovereignty facts → the execution locus: a local
/// deployment tag, or a sourced `zdr: local` (the mock's structural
/// « never leaves the process »), is LOCAL; any other recognized
/// provider is CLOUD. Unrecognized stays UNKNOWN — never promoted,
/// never excused.
fn locus_of(p: &nika_catalog::Provider) -> EndpointLocus {
    if p.tags.contains(&nika_catalog::Tag::Local) || p.data_policy.is_some_and(|d| d.zdr == "local")
    {
        EndpointLocus::Local
    } else {
        EndpointLocus::Cloud
    }
}

/// Whether the name of a local provider's model marks one its own cloud runs: Ollama serves
/// `gemma4:cloud` and `gpt-oss:120b-cloud` through the same local port as a pulled model, and
/// passes the call on. Such a call is not local, whatever its port: where it ends is not known.
fn names_a_cloud(model: &str) -> bool {
    model
        .strip_prefix("ollama/")
        .is_some_and(|name| name.ends_with(":cloud") || name.ends_with("-cloud"))
}

#[cfg(test)]
mod tests {
    use super::{EndpointLocus, ModelEndpoint};

    /// The local port of Ollama serves pulled models and the models of its cloud: the name alone
    /// tells them apart, so only the first is said to run here.
    #[test]
    fn a_model_ollama_runs_in_its_cloud_is_never_local() {
        let locus = |model: &str| ModelEndpoint::resolved(String::new(), model.to_owned()).locus;
        for model in ["ollama/gpt-oss:120b-cloud", "ollama/gemma4:cloud"] {
            assert_eq!(locus(model), EndpointLocus::Unknown, "{model}");
        }
        for model in ["ollama/gpt-oss:120b", "ollama/cloudy:7b", "vllm/seat"] {
            assert_eq!(locus(model), EndpointLocus::Local, "{model}");
        }
        assert_eq!(locus("deepseek/x-cloud"), EndpointLocus::Cloud);
    }
}
