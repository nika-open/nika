// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Standing consent: the one exception to fresh consent (spec 10 §The two judges that remain).
//!
//! A person may let a gate's affirmative decision stand for later runs of the unchanged workflow.
//! The runtime names no record and no store: the door that starts a run hands it one
//! [`StandingConsent`], and a confirm gate asks it only where a person would otherwise be asked
//! (no answer supplied, no `default:`, not a resumed run). A gate passed on a record mints its own
//! ticket, takes the ticket's affirmative decision from the record with the source
//! [`SOURCE`], and attests the reuse in a `consent_reused` frame beside `approval_decided`.

use std::fmt;
use std::sync::Arc;

/// The `approval_decided` source of a decision taken from a standing consent record.
pub const SOURCE: &str = "standing";

/// Whether `wf` holds a gate a standing consent record could stand for (spec 10, standing
/// consent): a direct `nika:prompt` whose mode is `confirm` or known only at run, outside a
/// `for_each`, with no `default:` and no cleanup attached (`after: { <gate>: unwind }`). A
/// workflow with none can never be granted a record, so no door walks its world or journals it.
#[must_use]
pub fn has_standing_gate(wf: &nika_schema::raw::RawWorkflow) -> bool {
    wf.tasks.iter().any(|task| {
        let task = &task.value;
        let args = match &task.action {
            nika_schema::raw::RawAction::Invoke(invoke) => invoke.args.as_ref().map(|a| &a.value),
            _ => None,
        };
        let mode = args.and_then(|args| args.get("mode"));
        let confirm = mode.is_none_or(|mode| {
            mode.as_str()
                .is_none_or(|mode| mode == "confirm" || mode.contains("${{"))
        });
        super::is_prompt_task(task)
            && task.for_each.is_none()
            && crate::task::unwind_tasks_of(wf, &task.id.value).is_empty()
            && args.and_then(|args| args.get("default")).is_none()
            && confirm
    })
}

/// What a run or arm leg's opening frame says of its world at admission (spec 10, standing
/// consent (b)), for a later grant to recombine: the keyed digest of its static members and
/// the sha256 of its inventory sidecar, or why its world could not be established (the leg can
/// then be neither granted nor reused).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum StandingAdmission {
    /// The world was established.
    #[non_exhaustive]
    Bound {
        /// The keyed digest of the static members.
        world: String,
        /// The sha256 of the inventory sidecar's bytes.
        inventory: String,
        /// The workflow, by its path from the root the world was taken at.
        workflow: String,
        /// The names of the environment values a record that admits agents would bind.
        env: Vec<String>,
    },
    /// Why it could not be.
    Unavailable(String),
}

impl StandingAdmission {
    /// A world established: its static digest, its sidecar's sha256, and the workflow's path.
    #[must_use]
    pub fn bound(
        world: impl Into<String>,
        inventory: impl Into<String>,
        workflow: impl Into<String>,
    ) -> Self {
        Self::Bound {
            world: world.into(),
            inventory: inventory.into(),
            workflow: workflow.into(),
            env: Vec::new(),
        }
    }

    /// With the names of the environment values a record that admits agents would bind
    /// (spec 10, standing consent (b)), written `standing_env`, comma-joined.
    #[must_use]
    pub fn with_env(mut self, names: Vec<String>) -> Self {
        if let Self::Bound { env, .. } = &mut self {
            *env = names;
        }
        self
    }

    /// A world that could not be established, and why.
    #[must_use]
    pub fn unavailable(why: impl Into<String>) -> Self {
        Self::Unavailable(why.into())
    }

    /// The opening frame's fields: `standing_world`, `standing_inventory` and
    /// `standing_workflow`, or `standing_unavailable`.
    pub(crate) fn fields(&self) -> Vec<(&'static str, nika_types::resource::Value)> {
        match self {
            Self::Bound {
                world,
                inventory,
                workflow,
                env,
            } => {
                let mut fields = vec![
                    ("standing_world", crate::s(world)),
                    ("standing_inventory", crate::s(inventory)),
                    ("standing_workflow", crate::s(workflow)),
                ];
                if !env.is_empty() {
                    fields.push(("standing_env", crate::s(&env.join(","))));
                }
                fields
            }
            Self::Unavailable(why) => vec![("standing_unavailable", crate::s(why))],
        }
    }
}

/// The record that lets one gate through, as the gate attests it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct StandingHit {
    /// The record's digest.
    pub record: String,
    /// The world hash the record binds.
    pub world_hash: String,
    /// Seconds before the record expires; `None` for a record that carries no expiry.
    pub expires_in_seconds: Option<u64>,
    /// The effect level the record lets through (`reads_only` · `writes_inside` ·
    /// `writes_outside` · `sends_out` · `launches_programs`).
    pub effect_level: String,
    /// Who started the run (`operator` · `agent` · `beat`, spec 10 (k)).
    pub started_by: String,
    /// For a record that admits agents, the runs counted in the window, this one included where
    /// it counts, and the record's number of runs (spec 10 (l)).
    pub runs: Option<(u32, u32)>,
}

impl StandingHit {
    /// A record that applies to a gate.
    #[must_use]
    pub fn new(
        record: impl Into<String>,
        world_hash: impl Into<String>,
        expires_in_seconds: Option<u64>,
        effect_level: impl Into<String>,
    ) -> Self {
        Self {
            record: record.into(),
            world_hash: world_hash.into(),
            expires_in_seconds,
            effect_level: effect_level.into(),
            started_by: "operator".to_owned(),
            runs: None,
        }
    }

    /// Started by `who` (`operator` · `agent` · `beat`).
    #[must_use]
    pub fn with_started_by(mut self, who: &str) -> Self {
        who.clone_into(&mut self.started_by);
        self
    }

    /// With `used` runs counted of the record's `limit`.
    #[must_use]
    pub fn with_runs(mut self, used: u32, limit: u32) -> Self {
        self.runs = Some((used, limit));
        self
    }
}

/// What a gate asks a standing consent lookup: the step, and the hash of what it would show. The
/// field set may grow (a later member stays readable by an older lookup).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct StandingQuery {
    /// The gate's step.
    pub step: String,
    /// The hash of the canonical content the gate would show (its ticket's content hash).
    pub shown_hash: String,
}

impl StandingQuery {
    /// The query of one gate.
    #[must_use]
    pub fn new(step: impl Into<String>, shown_hash: impl Into<String>) -> Self {
        Self {
            step: step.into(),
            shown_hash: shown_hash.into(),
        }
    }
}

/// Answers the record that applies to a gate, if any.
pub type StandingLookup = Arc<dyn Fn(&StandingQuery) -> Option<StandingHit> + Send + Sync>;

/// The standing consent one run may use, handed to it by the door that starts it.
#[derive(Clone)]
#[non_exhaustive]
pub struct StandingConsent {
    lookup: StandingLookup,
}

impl StandingConsent {
    /// Standing consent answered by `lookup`.
    #[must_use]
    pub fn new(lookup: StandingLookup) -> Self {
        Self { lookup }
    }

    /// The record that applies to `step` showing `shown_hash`, if any.
    pub(crate) fn hit(&self, step: &str, shown_hash: &str) -> Option<StandingHit> {
        (self.lookup)(&StandingQuery::new(step, shown_hash))
    }
}

impl fmt::Debug for StandingConsent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StandingConsent").finish_non_exhaustive()
    }
}
