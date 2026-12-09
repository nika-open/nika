// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a standing consent record holds (spec 10, standing consent (a)-(g)).

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::effect::EffectLevel;

/// The format every record declares.
pub const RECORD_FORMAT: u32 = 1;
/// The default life of a record, and the longest a record may last from *writes outside the
/// project* up (spec 10 (d)): 31 days.
pub const LONGEST_MS: u64 = 31 * 24 * 60 * 60 * 1000;

/// What a record never binds, always said in it (spec 10 (c)).
pub const NOT_COVERED: [&str; 5] = [
    "content fetched from the network",
    "what an MCP tool returns",
    "the programs an exec task launches",
    "environment values",
    "secret values",
];

/// How a person's yes was proved when a record names no proof (spec 10, standing consent (a)).
pub const PROOF_TERMINAL: &str = "terminal";
/// The runs a record that admits agents lets through in any 24 hours, unless the person chose
/// another number (spec 10, standing consent (l)).
pub const DEFAULT_AGENT_RUNS: u32 = 20;
/// The most runs a record that admits agents lets through in any 24 hours.
pub const MOST_AGENT_RUNS: u32 = 100;

/// How far a clock may lag behind a time already recorded and still be believed.
pub(super) const CLOCK_SKEW_MS: u64 = 60 * 1000;

/// What a record that admits agents adds (spec 10, standing consent (b) and (l)).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct Agents {
    /// The runs it lets through in any 24 hours, whoever starts them, a beat aside.
    pub runs: u32,
    /// The names of the environment values it binds, sorted.
    pub env: Vec<String>,
    /// The keyed digest of those values, taken in the granting person's own process.
    pub env_digest: String,
}

impl Agents {
    /// A record that admits agents for `runs` runs a day, binding the values `env` names.
    #[must_use]
    pub fn new(runs: u32, env: Vec<String>, env_digest: impl Into<String>) -> Self {
        Self {
            runs,
            env,
            env_digest: env_digest.into(),
        }
    }
}

/// How long a person asks a record to last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Expiry {
    /// The default life, 31 days.
    Default,
    /// This many milliseconds after the grant.
    In(u64),
    /// No expiry: only below *writes outside the project*.
    Never,
}

/// A standing consent record: the step it lets through, the world it binds, and its limits.
///
/// Its inventory never holds a link, a special file or what a hidden folder holds; they are
/// not left uncovered: a read of one after a gate passed on the record is a difference, and
/// the run stops there (spec 10 (b)).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct StandingRecord {
    /// The format this record declares.
    pub record_format: u32,
    /// The operator who granted it.
    pub operator: String,
    /// The workflow it was granted for, by its path from the project root.
    pub workflow: String,
    /// The gate it lets through.
    pub step: String,
    /// The content hash that gate's ticket binds.
    pub shown_hash: String,
    /// The keyed world hash of the granting run.
    pub world_hash: String,
    /// The files the granting run itself wrote, by path from the project root: left out of the
    /// inventory, and not covered.
    pub state_paths: Vec<String>,
    /// What the record does not cover (spec 10 (c)), the state paths included.
    pub not_covered: Vec<String>,
    /// The highest effect level it lets through.
    pub effect_level: EffectLevel,
    /// The cost cap of every run it lets through, in US dollars.
    pub ceiling_usd: f64,
    /// When it was granted (milliseconds since the epoch).
    pub granted_at_ms: u64,
    /// When it stops applying, `None` when it does not expire.
    pub expires_at_ms: Option<u64>,
    /// How the person's yes was proved; absent means at a terminal (spec 10 (a)). Absent fields
    /// are not written, so a record granted before them keeps its bytes and its digest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof: Option<String>,
    /// What it adds for the runs an agent starts; absent when it admits none (spec 10 (l)).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agents: Option<Agents>,
}

/// Why a record is not granted.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RecordRefused {
    /// The workflow has no `permits:` block (spec 10 (e)).
    NoPermits,
    /// The run had no finite cost cap to carry as a ceiling (spec 10 (f)).
    NoCeiling,
    /// An expiry the level does not allow (spec 10 (d)).
    Expiry(String),
    /// Agents asked for outside what a record may admit (spec 10 (l)).
    Agents(String),
}

impl std::fmt::Display for RecordRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoPermits => write!(
                f,
                "a workflow with no `permits:` block cannot keep a record"
            ),
            Self::NoCeiling => write!(
                f,
                "a record needs a finite cost ceiling: run with a cost cap"
            ),
            Self::Expiry(why) | Self::Agents(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for RecordRefused {}

/// The parts a grant is made of, before its limits are judged.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Grant {
    /// The operator granting it.
    pub operator: String,
    /// The workflow, by its path from the project root.
    pub workflow: String,
    /// The gate.
    pub step: String,
    /// The content hash the gate's ticket bound.
    pub shown_hash: String,
    /// The keyed world hash of the granting run.
    pub world_hash: String,
    /// The files the granting run wrote.
    pub state_paths: Vec<String>,
    /// The effect level, `None` with no `permits:` block.
    pub effect_level: Option<EffectLevel>,
    /// The granting run's cost cap, `None` when it had none.
    pub ceiling_usd: Option<f64>,
    /// What it adds for the runs an agent starts, `None` when it admits none.
    pub agents: Option<Agents>,
}

impl Grant {
    /// A grant by `operator` of the gate `step` of `workflow`, which showed `shown_hash`, in
    /// the world `world_hash`; no state path, level or ceiling yet.
    #[must_use]
    pub fn new(
        operator: impl Into<String>,
        (workflow, step): (impl Into<String>, impl Into<String>),
        shown_hash: impl Into<String>,
        world_hash: impl Into<String>,
    ) -> Self {
        Self {
            operator: operator.into(),
            workflow: workflow.into(),
            step: step.into(),
            shown_hash: shown_hash.into(),
            world_hash: world_hash.into(),
            state_paths: Vec::new(),
            effect_level: None,
            ceiling_usd: None,
            agents: None,
        }
    }

    /// Opened to the runs an agent starts, as the person chose at the offer (spec 10 (l)).
    #[must_use]
    pub fn with_agents(mut self, agents: Option<Agents>) -> Self {
        self.agents = agents;
        self
    }

    /// With the files the granting run wrote.
    #[must_use]
    pub fn with_state_paths(mut self, paths: Vec<String>) -> Self {
        self.state_paths = paths;
        self
    }

    /// With the effect level its `permits:` block reaches, `None` with no block.
    #[must_use]
    pub fn with_effect_level(mut self, level: Option<EffectLevel>) -> Self {
        self.effect_level = level;
        self
    }

    /// With the granting run's cost cap, `None` when it had none.
    #[must_use]
    pub fn with_ceiling(mut self, ceiling_usd: Option<f64>) -> Self {
        self.ceiling_usd = ceiling_usd;
        self
    }

    /// The record this grant makes at `now_ms`, for `expiry`.
    ///
    /// # Errors
    ///
    /// [`RecordRefused`] with no `permits:` block, no finite ceiling, or an expiry the level
    /// does not allow.
    pub fn record(self, now_ms: u64, expiry: Expiry) -> Result<StandingRecord, RecordRefused> {
        let level = self.effect_level.ok_or(RecordRefused::NoPermits)?;
        if let Some(agents) = &self.agents {
            agents_admitted(agents)?;
        }
        let ceiling = (self.ceiling_usd)
            .filter(|cap| cap.is_finite() && *cap > 0.0)
            .ok_or(RecordRefused::NoCeiling)?;
        let expires_at_ms = match expiry {
            Expiry::Default => Some(now_ms.saturating_add(LONGEST_MS)),
            Expiry::In(after) if after < 1_000 => {
                return Err(RecordRefused::Expiry(
                    "an expiry is at least one second".to_owned(),
                ));
            }
            Expiry::In(after) if level.keeps_its_expiry() && after > LONGEST_MS => {
                return Err(RecordRefused::Expiry(format!(
                    "a record that {} lasts at most 31 days",
                    level.said()
                )));
            }
            Expiry::In(after) => Some(now_ms.saturating_add(after)),
            Expiry::Never if level.keeps_its_expiry() => {
                return Err(RecordRefused::Expiry(format!(
                    "a record that {} keeps its expiry",
                    level.said()
                )));
            }
            Expiry::Never => None,
        };
        let mut not_covered: Vec<String> = NOT_COVERED.iter().map(|&n| n.to_owned()).collect();
        not_covered.extend(
            (self.state_paths.iter()).map(|path| format!("the file the workflow writes: {path}")),
        );
        Ok(StandingRecord {
            record_format: RECORD_FORMAT,
            operator: self.operator,
            workflow: self.workflow,
            step: self.step,
            shown_hash: self.shown_hash,
            world_hash: self.world_hash,
            state_paths: self.state_paths,
            not_covered,
            effect_level: level,
            ceiling_usd: ceiling,
            granted_at_ms: now_ms,
            expires_at_ms,
            proof: None,
            agents: self.agents,
        })
    }
}

/// Whether `agents` is what a record may admit: 1 to 100 runs, and its environment bound.
fn agents_admitted(agents: &Agents) -> Result<(), RecordRefused> {
    if !(1..=MOST_AGENT_RUNS).contains(&agents.runs) {
        return Err(RecordRefused::Agents(format!(
            "a record admits agents for 1 to {MOST_AGENT_RUNS} runs a day, not {}",
            agents.runs
        )));
    }
    if agents.env_digest.is_empty() {
        return Err(RecordRefused::Agents(
            "a record that admits agents binds the digest of its environment values".to_owned(),
        ));
    }
    Ok(())
}

impl StandingRecord {
    /// The record's digest: the sha256 (hex) of its canonical bytes. It names the record.
    #[must_use]
    pub fn id(&self) -> String {
        let bytes = serde_json::to_vec(self).unwrap_or_default();
        format!("{:x}", Sha256::digest(&bytes))
    }

    /// Whether it has expired at `now_ms`.
    #[must_use]
    pub fn expired(&self, now_ms: u64) -> bool {
        self.expires_at_ms.is_some_and(|at| now_ms >= at)
    }

    /// Whether it was granted later than `now_ms`, the allowed skew aside: the clock went back,
    /// and nothing it says of the expiry holds.
    #[must_use]
    pub fn ahead_of(&self, now_ms: u64) -> bool {
        now_ms.saturating_add(CLOCK_SKEW_MS) < self.granted_at_ms
    }

    /// Whether this engine knows how its yes was proved: no proof named, or a terminal. A record
    /// with any other proof does not apply here; the others still do (spec 10 (a)).
    #[must_use]
    pub fn proof_known(&self) -> bool {
        self.proof
            .as_deref()
            .is_none_or(|proof| proof == PROOF_TERMINAL)
    }

    /// The runs an agent starts that it lets through in any 24 hours, `None` when it admits none.
    #[must_use]
    pub fn agent_runs(&self) -> Option<u32> {
        self.agents.as_ref().map(|agents| agents.runs)
    }

    /// The seconds it has left at `now_ms`, `None` when it does not expire.
    #[must_use]
    pub fn left_seconds(&self, now_ms: u64) -> Option<u64> {
        self.expires_at_ms
            .map(|at| at.saturating_sub(now_ms) / 1000)
    }
}
