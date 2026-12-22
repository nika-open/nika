// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a grant reads (spec 10, standing consent (a) to (f)): the chain of legs a run left,
//! judged from the journal alone, down to the record a person may then keep.
//!
//! Every leg must verify and belong to this project; the run must have finished; the gate's
//! last decision must be a yes typed at the terminal ask to a confirm gate; the world every leg
//! took at its admission must be the same once the run's own writes are left out, and every
//! read must have agreed with it. Anything the journal cannot establish refuses the grant.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use nika_builtin::Inventory;
use nika_event::{Event, EventKind};
use nika_types::resource::Value as FieldValue;

use super::record::CLOCK_SKEW_MS;
use super::{EffectLevel, Grant, bound_world, effect_level, sidecar};

/// The longest a decision may wait for its grant: a day.
pub const DECISION_LIFE_MS: u64 = 24 * 60 * 60 * 1000;

/// One leg of the chain, as the command read it.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct GrantLeg {
    /// Its frames, in order.
    pub events: Vec<Event>,
    /// Its seal verifies at the sealed tier, and its chain walks intact.
    pub verified: bool,
}

impl GrantLeg {
    /// A leg of `events`, `verified` or not.
    #[must_use]
    pub fn new(events: Vec<Event>, verified: bool) -> Self {
        Self { events, verified }
    }
}

/// What a grant is asked from.
#[non_exhaustive]
pub struct GrantAsk<'a> {
    /// The legs, oldest first; the last is the one the person named.
    pub legs: &'a [GrantLeg],
    /// No trace of this project continues the last leg.
    pub tip: bool,
    /// The gate.
    pub gate: &'a str,
    /// The traces folder the sidecars live under.
    pub traces: &'a Path,
    /// The project's standing key.
    pub key: [u8; 32],
    /// This project's root fingerprint.
    pub project: &'a str,
    /// The operator asking.
    pub operator: &'a str,
    /// Now, in Unix milliseconds.
    pub now_ms: u64,
    /// Whether this machine confines every program a run launches to the folders its workflow
    /// declares: a workflow that launches programs is opened to agents only then.
    pub confined: bool,
}

impl<'a> GrantAsk<'a> {
    /// A grant of `gate` asked from `legs` (oldest first), the last one the `tip` of its chain
    /// or not, read with the project's `key` under `traces`, by `operator` in `project`, at
    /// `now_ms`.
    #[must_use]
    pub fn new(
        (legs, tip): (&'a [GrantLeg], bool),
        gate: &'a str,
        (traces, key): (&'a Path, [u8; 32]),
        (project, operator): (&'a str, &'a str),
        now_ms: u64,
    ) -> Self {
        Self {
            legs,
            tip,
            gate,
            traces,
            key,
            project,
            operator,
            now_ms,
            confined: false,
        }
    }

    /// Asked where this machine does (`true`) or does not confine every program a run launches.
    #[must_use]
    pub fn with_confined(mut self, confined: bool) -> Self {
        self.confined = confined;
        self
    }
}

/// The key never shows.
impl fmt::Debug for GrantAsk<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GrantAsk")
            .field("legs", &self.legs.len())
            .field("tip", &self.tip)
            .field("gate", &self.gate)
            .field("now_ms", &self.now_ms)
            .field("confined", &self.confined)
            .finish_non_exhaustive()
    }
}

/// What the card shows before the person keeps the record.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct GrantCard {
    /// The workflow, by its path from the project root.
    pub workflow: String,
    /// The gate.
    pub step: String,
    /// What the gate asked, when it said.
    pub question: Option<String>,
    /// The highest effect level later runs act at.
    pub level: EffectLevel,
    /// The cost cap of every later run, in US dollars.
    pub ceiling_usd: f64,
    /// The files the run wrote, left out of the world.
    pub state_paths: Vec<String>,
    /// Whether the run launches programs or may call an MCP server: what those do, like what the
    /// run fetches, may change between runs.
    pub programs: bool,
    /// Whether the record may be opened to the runs an agent starts.
    pub agents: AgentsOffer,
}

impl GrantCard {
    /// The card of `workflow`'s gate `step` at `level`, capped at `ceiling_usd`: no question, no
    /// state file, no program, and not offered to agents until set otherwise.
    #[must_use]
    pub fn new(
        workflow: impl Into<String>,
        step: impl Into<String>,
        level: EffectLevel,
        ceiling_usd: f64,
    ) -> Self {
        Self {
            workflow: workflow.into(),
            step: step.into(),
            question: None,
            level,
            ceiling_usd,
            state_paths: Vec::new(),
            programs: false,
            agents: AgentsOffer::NotOffered(AgentsWithheld::EnvUnknown),
        }
    }
}

/// Whether a record may admit agents (spec 10, standing consent (l)).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum AgentsOffer {
    /// It may: the names of the environment values it would bind, sorted.
    Offered(Vec<String>),
    /// It may not, and why.
    NotOffered(AgentsWithheld),
}

/// Why a record is not opened to agents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum AgentsWithheld {
    /// A task runs on a seat: an application that brings tools of its own.
    Seat,
    /// The run did not name the environment values a record would bind.
    EnvUnknown,
    /// The workflow launches programs and the run wrote a file.
    StateWithPrograms,
    /// The workflow launches programs, and this machine does not confine them.
    Unconfined,
    /// A file the run wrote lies inside the read reach.
    StateInReach,
}

impl fmt::Display for AgentsWithheld {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Seat => "a task runs on a seat, an application with tools of its own",
            Self::EnvUnknown => {
                "the run did not name every environment value a record binds (a secret or a credential that does not come from the environment, or a task on a seat, is never bound)"
            }
            Self::StateWithPrograms => "the workflow launches programs and the run wrote files",
            Self::Unconfined => "the workflow launches programs this machine does not confine",
            Self::StateInReach => "a file the run wrote lies inside what the workflow reads",
        })
    }
}

/// Why a grant is refused: each the rule it applies, said once.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum GrantRefused {
    /// The chain holds no leg.
    NoLeg,
    /// A later leg continues the one named.
    NotTheLastLeg,
    /// The run did not complete.
    Unfinished,
    /// A leg is not sealed, or its chain does not walk intact.
    Unverified,
    /// A leg was recorded for another project.
    OtherProject,
    /// A leg resumed a trace whose chain was not verified.
    ResumedUnverified,
    /// A frame lies ahead of the clock.
    FromTheFuture,
    /// The decision is more than a day old.
    TooOld,
    /// The gate decided nothing in this run.
    NoDecision,
    /// The gate's last decision was not a yes.
    NotAYes,
    /// A gate of the run passed on a standing consent record.
    UnderARecord,
    /// The answer was not typed at the terminal ask.
    NotTyped,
    /// The gate is not a confirm gate, or runs once per item.
    NotAConfirmGate,
    /// The decision was taken by another operator.
    AnotherOperator,
    /// A leg ran with no cost cap.
    NoCeiling,
    /// A leg's world could not be established (its reason).
    NoWorld(String),
    /// A leg's inventory sidecar is gone or altered.
    InventoryGone,
    /// A leg's reads did not all agree with its world.
    ReadsDiffered,
    /// A write of the run cannot be judged.
    WriteUnjudged,
    /// The legs did not run the same workflow in the same world.
    WorldChanged,
    /// The workflow has no `permits:` block.
    NoPermits,
}

impl fmt::Display for GrantRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::NoLeg => "the trace holds no run",
            Self::NotTheLastLeg => "a later run continues this one: grant from the last",
            Self::Unfinished => "the run did not complete",
            Self::Unverified => "every run of the chain must be sealed and verify",
            Self::OtherProject => "the run was recorded for another project",
            Self::ResumedUnverified => "a run of the chain resumed a trace that did not verify",
            Self::FromTheFuture => "the trace holds a frame later than now",
            Self::TooOld => "the decision is more than a day old",
            Self::NoDecision => "the gate decided nothing in this run",
            Self::NotAYes => "the gate's last decision was not a yes",
            Self::UnderARecord => {
                "a gate of this run passed on a standing consent: revoke it, run again, answer \
                 every gate yourself, then keep each yes from that run"
            }
            Self::NotTyped => {
                "only an answer typed at the terminal ask can be kept as a standing consent"
            }
            Self::NotAConfirmGate => "only a confirm gate, asked once, can be kept",
            Self::AnotherOperator => "another operator decided the gate",
            Self::NoCeiling => "every run of the chain must have a cost cap",
            Self::NoWorld(why) if why == "none" => {
                "the run took no world: it was held to a standing consent, or it could never be \
                 granted one"
            }
            Self::NoWorld(why) => return write!(f, "the run's world was not established ({why})"),
            Self::InventoryGone => "the inventory a run took is gone or altered",
            Self::ReadsDiffered => "a read of the run did not agree with its world",
            Self::WriteUnjudged => "a write of the run cannot be judged",
            Self::WorldChanged => "the project changed while the run was paused at the gate",
            Self::NoPermits => "a workflow with no permits: block keeps no record",
        };
        f.write_str(text)
    }
}

impl std::error::Error for GrantRefused {}

/// The grant a person may keep from `ask`, and the card to show first.
///
/// # Errors
///
/// Every rule the chain breaks refuses it ([`GrantRefused`]).
pub fn prepare(ask: &GrantAsk<'_>) -> Result<(Grant, GrantCard), GrantRefused> {
    let (first, last) = match ask.legs {
        [] => return Err(GrantRefused::NoLeg),
        [only] => (only, only),
        [first, .., last] => (first, last),
    };
    if !ask.tip {
        return Err(GrantRefused::NotTheLastLeg);
    }
    if end_of(last).map(|event| event.kind) != Some(EventKind::WorkflowCompleted) {
        return Err(GrantRefused::Unfinished);
    }
    let mut workflow = None;
    for leg in ask.legs {
        judge_leg(ask, leg)?;
        let started = opening_of(leg).ok_or(GrantRefused::Unfinished)?;
        let identity = (
            field(started, "standing_workflow"),
            field(started, "workflow_sha256").ok_or(GrantRefused::WorldChanged)?,
        );
        if workflow.get_or_insert(identity) != &identity {
            return Err(GrantRefused::WorldChanged);
        }
    }
    let decision = last_decision(ask)?;
    let started = opening_of(first).ok_or(GrantRefused::Unfinished)?;
    let path = field(started, "standing_workflow")
        .ok_or_else(|| GrantRefused::NoWorld("workflow".to_owned()))?;
    let state = state_paths(ask)?;
    let world = one_world(ask, &state)?;
    let ceiling = ceiling(ask.legs)?;
    let level = level_of(started)?;
    let permits = permits_of(started);
    let grant = Grant::new(
        ask.operator,
        (path.to_owned(), ask.gate.to_owned()),
        decision.shown_hash.clone(),
        world,
    )
    .with_state_paths(state.clone())
    .with_effect_level(Some(level))
    .with_ceiling(Some(ceiling));
    let launches = level >= EffectLevel::LaunchesPrograms;
    let servers = (permits
        .as_ref()
        .and_then(|p| p.tools.as_deref())
        .unwrap_or_default())
    .iter()
    .any(|tool| nika_cap::tool_grant_may_reach_mcp(tool));
    let agents = agents_offer(ask, (launches, permits.as_ref()), &state);
    let card = GrantCard {
        workflow: path.to_owned(),
        step: ask.gate.to_owned(),
        question: decision.question,
        level,
        ceiling_usd: ceiling,
        state_paths: state,
        programs: launches || servers,
        agents,
    };
    Ok((grant, card))
}

/// Whether the record may admit agents: never on a seat, nor where the run wrote a file and the
/// workflow launches programs, nor where a file it wrote lies inside the read reach, nor for
/// programs this machine does not confine, nor where the legs did not all name the same
/// environment values (spec 10, standing consent (l)).
fn agents_offer(
    ask: &GrantAsk<'_>,
    (launches, permits): (bool, Option<&nika_cap::Permits>),
    state: &[String],
) -> AgentsOffer {
    let openings = || ask.legs.iter().filter_map(opening_of);
    let reach = (permits.and_then(|p| p.fs.as_ref())).map_or(&[][..], |fs| fs.read.as_slice());
    let withheld = if openings().any(|started| field(started, "harness_seat").is_some()) {
        Some(AgentsWithheld::Seat)
    } else if launches && !state.is_empty() {
        Some(AgentsWithheld::StateWithPrograms)
    } else if (state.iter()).any(|path| nika_builtin::reach_holds(reach, path) != Some(false)) {
        Some(AgentsWithheld::StateInReach)
    } else if launches && !ask.confined {
        Some(AgentsWithheld::Unconfined)
    } else {
        None
    };
    if let Some(why) = withheld {
        return AgentsOffer::NotOffered(why);
    }
    let mut named = openings().map(|started| field(started, "standing_env"));
    let first = named.next().flatten();
    match first.filter(|env| named.all(|other| other == Some(*env))) {
        Some(env) => AgentsOffer::Offered(env.split(',').map(str::to_owned).collect()),
        None => AgentsOffer::NotOffered(AgentsWithheld::EnvUnknown),
    }
}

/// One leg's own rules: verified, this project's, not resumed unverified, nothing ahead of
/// the clock, a terminal frame, every read agreed.
fn judge_leg(ask: &GrantAsk<'_>, leg: &GrantLeg) -> Result<(), GrantRefused> {
    if !leg.verified {
        return Err(GrantRefused::Unverified);
    }
    let started = (leg.events.first())
        .filter(|e| e.kind == EventKind::WorkflowStarted)
        .ok_or(GrantRefused::Unfinished)?;
    if field(started, "project_root_fingerprint") != Some(ask.project) {
        return Err(GrantRefused::OtherProject);
    }
    if field(started, "resume_unverified").is_some() {
        return Err(GrantRefused::ResumedUnverified);
    }
    if (leg.events.iter()).any(|event| event.kind == EventKind::ConsentReused) {
        return Err(GrantRefused::UnderARecord);
    }
    if let Some(why) = field(started, "standing_unavailable") {
        return Err(GrantRefused::NoWorld(why.to_owned()));
    }
    if field(started, "standing_world").is_none() {
        return Err(GrantRefused::NoWorld("none".to_owned()));
    }
    let latest = ask.now_ms.saturating_add(CLOCK_SKEW_MS);
    if leg.events.iter().any(|event| millis(event) > latest) {
        return Err(GrantRefused::FromTheFuture);
    }
    let end = end_of(leg)
        .filter(|event| event.is_terminal())
        .ok_or(GrantRefused::Unfinished)?;
    match end
        .fields
        .iter()
        .find(|kv| kv.key == "reads_matched")
        .map(|kv| &kv.value)
    {
        Some(FieldValue::Bool(true)) => Ok(()),
        _ => Err(GrantRefused::ReadsDiffered),
    }
}

/// The gate's last decision across the chain, judged.
struct Decision {
    shown_hash: String,
    question: Option<String>,
}

fn last_decision(ask: &GrantAsk<'_>) -> Result<Decision, GrantRefused> {
    let event = (ask.legs.iter().rev())
        .flat_map(|leg| leg.events.iter().rev())
        .find(|e| e.kind == EventKind::ApprovalDecided && field(e, "task") == Some(ask.gate))
        .ok_or(GrantRefused::NoDecision)?;
    if field(event, "decision") != Some("allow") {
        return Err(GrantRefused::NotAYes);
    }
    if field(event, "answered") != Some("terminal") {
        return Err(GrantRefused::NotTyped);
    }
    let fan_out = ["items", "items_pages", "items_total"];
    let for_each = (ask.legs.iter().flat_map(|leg| leg.events.iter())).any(|e| {
        field(e, "task") == Some(ask.gate)
            && (e.kind == EventKind::TaskItems
                || (e.fields.iter()).any(|kv| fan_out.contains(&kv.key.as_str())))
    });
    if field(event, "mode") != Some("confirm") || for_each {
        return Err(GrantRefused::NotAConfirmGate);
    }
    if field(event, "operator") != Some(ask.operator) {
        return Err(GrantRefused::AnotherOperator);
    }
    if millis(event).saturating_add(DECISION_LIFE_MS) < ask.now_ms {
        return Err(GrantRefused::TooOld);
    }
    let shown_hash = field(event, "shown_hash").ok_or(GrantRefused::NoDecision)?;
    Ok(Decision {
        shown_hash: shown_hash.to_owned(),
        question: field(event, "question").map(str::to_owned),
    })
}

/// The files the run wrote and left otherwise than the first leg's inventory held them: each
/// path's last landing across the chain against that inventory. A path written back to its
/// inventory bytes stays in the world; one that cannot be judged refuses the grant.
fn state_paths(ask: &GrantAsk<'_>) -> Result<Vec<String>, GrantRefused> {
    let mut last: BTreeMap<String, String> = BTreeMap::new();
    for leg in ask.legs {
        let end = end_of(leg).ok_or(GrantRefused::Unfinished)?;
        let written = field(end, "written_paths").ok_or(GrantRefused::WriteUnjudged)?;
        let written: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(written).map_err(|_| GrantRefused::WriteUnjudged)?;
        for (path, sum) in written {
            let sum = sum.as_str().filter(|sum| *sum != "unjudged");
            let sum = sum.ok_or(GrantRefused::WriteUnjudged)?;
            last.insert(path, sum.to_owned());
        }
    }
    let admitted = inventory_of(ask, &ask.legs[0])?.1;
    let held: BTreeMap<&str, String> = admitted.files().map(|(path, _, sum)| (path, sum)).collect();
    Ok((last.into_iter())
        .filter(|(path, sum)| held.get(path.as_str()) != Some(sum))
        .map(|(path, _)| path)
        .collect())
}

/// The world every leg took, the run's own writes left out: one hash, or the project changed.
fn one_world(ask: &GrantAsk<'_>, state: &[String]) -> Result<String, GrantRefused> {
    let mut world: Option<String> = None;
    for leg in ask.legs {
        let (static_digest, inventory) = inventory_of(ask, leg)?;
        let hash = bound_world(&ask.key, &static_digest, &inventory, state);
        if world.get_or_insert_with(|| hash.clone()) != &hash {
            return Err(GrantRefused::WorldChanged);
        }
    }
    world.ok_or(GrantRefused::NoLeg)
}

/// A leg's static digest and keyed inventory, from its opening frame and its sidecar.
fn inventory_of(ask: &GrantAsk<'_>, leg: &GrantLeg) -> Result<(String, Inventory), GrantRefused> {
    let started = leg.events.first().ok_or(GrantRefused::Unfinished)?;
    let digest =
        field(started, "standing_world").ok_or_else(|| GrantRefused::NoWorld("none".to_owned()))?;
    let sha = field(started, "standing_inventory")
        .ok_or_else(|| GrantRefused::NoWorld("none".to_owned()))?;
    let inventory =
        sidecar::read_inventory(ask.traces, sha).map_err(|_| GrantRefused::InventoryGone)?;
    Ok((digest.to_owned(), inventory))
}

/// The smallest cost cap over the legs: every later run is held to it.
fn ceiling(legs: &[GrantLeg]) -> Result<f64, GrantRefused> {
    let mut lowest: Option<f64> = None;
    for leg in legs {
        let started = leg.events.first().ok_or(GrantRefused::Unfinished)?;
        let cap = field(started, "budget")
            .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok())
            .and_then(|budget| {
                budget
                    .get("max_cost_usd")
                    .and_then(serde_json::Value::as_f64)
            })
            .filter(|cap| cap.is_finite() && *cap > 0.0)
            .ok_or(GrantRefused::NoCeiling)?;
        lowest = Some(lowest.map_or(cap, |low| low.min(cap)));
    }
    lowest.ok_or(GrantRefused::NoCeiling)
}

/// The effect level of the run: its `permits:` block and its seat, and never below *sends out*:
/// the journal cannot name every model a run may call (one rendered at run, a media builtin's,
/// a seat's), so it cannot show that none sends out. A plan that does not read refuses the
/// grant: the journal was altered.
fn level_of(started: &Event) -> Result<EffectLevel, GrantRefused> {
    let permits = permits_of(started);
    let seat = field(started, "harness_seat").is_some();
    let level = effect_level(permits.as_ref(), seat).ok_or(GrantRefused::NoPermits)?;
    if let Some(text) = field(started, "access_plan") {
        serde_json::from_str::<Vec<serde_json::Value>>(text)
            .map_err(|_| GrantRefused::NoWorld("access_plan".to_owned()))?;
    }
    Ok(level.max(EffectLevel::SendsOut))
}

/// The `permits:` block a leg's opening frame carries, `None` when it carries none that reads.
fn permits_of(started: &Event) -> Option<nika_cap::Permits> {
    field(started, "permits_json").and_then(|json| serde_json::from_str(json).ok())
}

/// A leg's opening frame.
fn opening_of(leg: &GrantLeg) -> Option<&Event> {
    (leg.events.first()).filter(|event| event.kind == EventKind::WorkflowStarted)
}

/// A leg's last frame before its teardown's own, the seal and the record of what it kept aside:
/// the terminal frame it ended on, when it ended.
fn end_of(leg: &GrantLeg) -> Option<&Event> {
    let teardown = [EventKind::QuarantineRecorded, EventKind::RunSealed];
    (leg.events.iter().rev()).find(|event| !teardown.contains(&event.kind))
}

fn field<'a>(event: &'a Event, key: &str) -> Option<&'a str> {
    event
        .fields
        .iter()
        .find(|kv| kv.key == key)
        .and_then(|kv| match &kv.value {
            FieldValue::String(text) => Some(text.as_str()),
            _ => None,
        })
}

fn millis(event: &Event) -> u64 {
    u64::try_from(event.timestamp.unix_ns / 1_000_000).unwrap_or(0)
}
