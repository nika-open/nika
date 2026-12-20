// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The run and arm door of standing consent (spec 10): the records a fresh run may pass its
//! gates on ([`held`]), and the witness of a leg's world a record may later be granted from.
//!
//! A fresh run whose world is the one a live record binds is held to it: its gates may pass on
//! the record, its reads are judged against the world the record bound, the record's own state
//! files alone left out, and the lowest ceiling of those records caps it from its start.
//!
//! A leg a standing consent record could later be granted from (`nika run` or an armed beat,
//! a `permits:` block, a gate a record could stand for, a journal) takes the world at its
//! admission: the keyed digest of its static members and the keyed inventory of its read
//! reach, kept in a sidecar the opening frame names. Its reads are then witnessed: a read that
//! differs from the inventory refuses nothing and clears `reads_matched`, which the leg's
//! terminal frame carries. A leg no record could be granted from walks nothing and journals
//! nothing new.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use nika_builtin::{Inventory, InventoryBounds, InventoryRefused, LeftOut, StandingWorld};
use nika_cli_host::agent_host::Starter;
use nika_cli_host::lane::RunDoor;
use nika_dap::consent::{
    self, Count, EffectLevel, Standing, StandingRecord, StandingStores, WorldParts,
};
use nika_dap::journal::{JournalHealth, JournalWatch};
use nika_runtime::approval::standing::{
    StandingAdmission, StandingConsent, StandingHit, StandingLookup, StandingQuery,
    has_standing_gate,
};
use nika_runtime::guard_ledger::GuardHome;
use nika_schema::raw::{RawAction, RawWorkflow};
use nika_types::cancel::CancelCtx;
use serde_json::Value;

/// What the door hands the runtime for one leg.
#[derive(Clone)]
pub(super) struct Witness {
    /// The witnessed reads; `None` when the world could not be established.
    pub(super) world: Option<StandingWorld>,
    /// What the opening frame says of the world.
    pub(super) admission: StandingAdmission,
}

/// The leg the door admits.
pub(super) struct Leg<'a> {
    pub(super) door: RunDoor,
    pub(super) journaled: bool,
    pub(super) wf: &'a RawWorkflow,
    /// The execution snapshot's digest: the workflow, its children, skills and pins.
    pub(super) snapshot: &'a str,
    pub(super) root: &'a Path,
    /// The workflow file as the run was given it.
    pub(super) file: &'a str,
    /// The operator's guard folders (`None`: no home, no world).
    pub(super) home: Option<GuardHome>,
    pub(super) traces: &'a Path,
    pub(super) inputs: &'a BTreeMap<String, Value>,
    pub(super) plan: &'a nika_providers::ExecutionAccessPlan,
    pub(super) withheld: &'a [nika_builtin::WithheldFile],
    /// The project files the run's connections were read from.
    pub(super) projects: &'a [PathBuf],
    /// The names of the environment values a record that admits agents binds (spec 10 (b)).
    pub(super) env_names: &'a [String],
}

/// The records a fresh run may pass its gates on, and what they hold it to.
#[derive(Clone)]
pub(super) struct Held {
    /// The run's reads, held to the world the records bind.
    pub(super) world: StandingWorld,
    /// What a gate asks.
    pub(super) lookup: StandingLookup,
    /// The lowest ceiling of the records: the run's cap from its start.
    pub(super) ceiling_usd: f64,
    /// Each gate a record may let through, with the seconds the record has left.
    pub(super) gates: Vec<(String, Option<u64>)>,
    /// Whether the run's journal is open and holds every frame: a gate passes on a record only
    /// while it does (spec 10, standing consent (i)).
    journal: Arc<JournalHealth>,
}

impl Held {
    /// What the runtime asks at a confirm gate.
    pub(super) fn consent(&self) -> StandingConsent {
        StandingConsent::new(Arc::clone(&self.lookup))
    }

    /// Whether the journal lost the frame that attests a reuse, which stopped the run.
    pub(super) fn lost_a_reuse(&self) -> bool {
        self.journal.lost_a_reuse()
    }

    /// What the run's journal reports to, and the run a reuse it loses stops.
    pub(super) fn journal_watch(&self, run: &CancelCtx) -> JournalWatch {
        JournalWatch::new(Arc::clone(&self.journal), run.clone())
    }
}

/// The world of a run held to records, hashed as the grant hashed it: taken at its start, and
/// taken again at each gate.
struct Bound {
    root: PathBuf,
    reach: Vec<String>,
    withheld: Vec<nika_builtin::WithheldFile>,
    key: [u8; 32],
    static_digest: String,
}

impl Bound {
    fn walk(&self) -> Option<Inventory> {
        let left_out = LeftOut::new(&self.withheld, &[]);
        Inventory::walk(
            &self.root,
            &self.reach,
            left_out,
            InventoryBounds::default(),
        )
        .ok()
    }

    /// The world hash of `inventory` as a record that leaves `state` out binds it.
    fn hash(&self, inventory: &Inventory, state: &[String]) -> String {
        let keyed = inventory.keyed(|checksum| consent::keyed_checksum(&self.key, checksum));
        consent::bound_world(&self.key, &self.static_digest, &keyed, state)
    }
}

/// Who started a run and what this machine confines: what lets a record through it (spec 10,
/// standing consent (k) and (l)).
#[derive(Debug, Clone, Copy)]
pub(super) struct Door {
    /// Who started the run; `Neither` is let through by no record.
    starter: Starter,
    /// Whether this machine confines every program a run launches to the declared folders.
    confined: bool,
    /// Whether the run speaks on the human surfaces: a full count says so there.
    say: bool,
}

impl Door {
    pub(super) fn new(starter: Starter, confined: bool, say: bool) -> Self {
        Self {
            starter,
            confined,
            say,
        }
    }

    /// Whether `record` may let this run through, the run binding the environment `names`
    /// whose keyed digest in this process `digest` takes: a record that admits no agents never
    /// lets an agent's run through; one that does binds the environment, and lets an agent's run
    /// that launches programs through only where this machine confines them, checked at each run.
    fn admits(
        self,
        record: &StandingRecord,
        names: &[String],
        digest: impl Fn(&[String]) -> String,
    ) -> bool {
        let agent = self.starter == Starter::Agent;
        let Some(agents) = &record.agents else {
            return !agent;
        };
        let launches = record.effect_level >= EffectLevel::LaunchesPrograms;
        agents.env == names
            && digest(&agents.env) == agents.env_digest
            && !(agent && launches && !self.confined)
    }
}

/// The count of the runs a record that admits agents lets through, as one run reads and enters it
/// (spec 10, standing consent (l)): a beat is never counted, a run counts once per record, at
/// the first gate that would pass on it, before it passes.
struct Counter {
    door: Door,
    /// The run's reads: a gate passes on a record only where they still agree with it.
    world: StandingWorld,
    /// The records this run entered the count of.
    entered: Mutex<BTreeSet<String>>,
}

impl Counter {
    /// The hit `hit` of the record `id`, as the count lets it through at `now_ms`, or `None`
    /// where the gate asks: the count is full, cannot be read or written, or the run's reads no
    /// longer agree with the record.
    fn answer(
        &self,
        stores: &StandingStores,
        (id, record): (&str, &StandingRecord),
        now_ms: u64,
        hit: StandingHit,
    ) -> Option<StandingHit> {
        let hit = hit.with_started_by(self.door.starter.as_str());
        let Some(limit) = record.agent_runs() else {
            return Some(hit);
        };
        let mut entered = self.entered.lock().ok()?;
        if self.door.starter == Starter::Beat || entered.contains(id) {
            let used = stores.counted(id, now_ms).ok()?;
            return Some(hit.with_runs(used, limit));
        }
        match stores
            .enter_count(id, limit, now_ms, || self.world.try_pass())
            .ok()?
        {
            Count::Entered(used) => {
                entered.insert(id.to_owned());
                Some(hit.with_runs(used, limit))
            }
            Count::Full(used) => {
                if self.door.say {
                    eprintln!(
                        "standing consent: gate `{}` asks you again: {used} of {limit} runs in the last 24 hours passed on the yes you kept",
                        record.step
                    );
                }
                None
            }
            _ => None,
        }
    }
}

/// Ask, after a completed run, whether to keep each yes a person typed at its gates: only where
/// the run took its world, so that a record could be granted from it. The question is the card
/// `nika consent grant` shows, with its defaults, and is asked only where that command would ask
/// it: a person at this terminal, no agent host declared.
pub(super) fn offer_to_keep(witness: Option<&Witness>, trace: Option<&Path>, typed: &[String]) {
    let bound = witness.is_some_and(|witness| witness.world.is_some());
    let Some(trace) = trace.filter(|_| bound) else {
        return;
    };
    for gate in typed {
        if let Some(said) = crate::verbs::consent::keep_after_the_run(trace, gate) {
            eprintln!("{said}");
        }
    }
}

/// What holds the fresh run `leg` to standing consent records, or `None` where none applies:
/// no live record of this operator for this workflow binds this very world, or two of them
/// leave out different state files (one run is held to one world). Where the engine cannot
/// tell, none applies and the gates ask. Nothing is made, and nothing is walked unless a live
/// record names this workflow.
pub(super) fn held(leg: &Leg<'_>, operator: &str, door: Door) -> Option<Held> {
    let reach = standing_reach(leg)?;
    if calls_a_child(leg.wf) || door.starter == Starter::Neither {
        return None;
    }
    let workflow = consent::workflow_path(leg.root, Path::new(leg.file)).ok()?;
    let stores = StandingStores::existing(leg.root, leg.home.as_ref()?).ok()??;
    let key = stores.existing_key().ok()??;
    let now = crate::verbs::consent::now_ms();
    let mut mine = stores.list(now).ok()?;
    mine.retain(|(_, record, _)| record.operator == operator && record.workflow == workflow);
    // The time read is kept even when every record is found expired: a clock set back later
    // revives none of them.
    if mine.is_empty() || !stores.clock_holds(now).ok()? {
        return None;
    }
    let digest = |names: &[String]| super::standing_env::digest(&key, names);
    let mut live: Vec<(String, StandingRecord)> = (mine.into_iter())
        .filter(|(_, record, standing)| {
            *standing == Standing::Live && door.admits(record, leg.env_names, digest)
        })
        .map(|(id, record, _)| (id, record))
        .collect();
    if live.is_empty() {
        return None;
    }
    let bound = Bound {
        root: leg.root.to_path_buf(),
        reach,
        withheld: leg.withheld.to_vec(),
        key,
        static_digest: parts_of(leg).ok()?.static_digest(&key),
    };
    let inventory = bound.walk()?;
    live.retain(|(_, record)| record.world_hash == bound.hash(&inventory, &record.state_paths));
    let state = live.first()?.1.state_paths.clone();
    if live.iter().any(|(_, record)| record.state_paths != state) {
        return None;
    }
    let ceiling_usd = (live.iter()).fold(f64::INFINITY, |low, (_, r)| low.min(r.ceiling_usd));
    let gates = (live.iter())
        .map(|(_, record)| (record.step.clone(), record.left_seconds(now)))
        .collect();
    let files = inventory.without_state(&state);
    let world = StandingWorld::enforce(bound.root.clone(), &bound.reach, files, state).ok()?;
    let journal = Arc::new(JournalHealth::default());
    let named = (workflow, operator.to_owned());
    let counter = Counter {
        door,
        world: world.clone(),
        entered: Mutex::default(),
    };
    Some(Held {
        world,
        lookup: lookup(stores, named, live, (bound, counter), Arc::clone(&journal)),
        ceiling_usd,
        gates,
        journal,
    })
}

/// What a gate of the run asks. At each gate the clock, the stores and the world are read
/// again: a revocation or an expiry holds from the next gate, a file that changed since the
/// start leaves the gate to a person, and only a record the run was admitted with answers,
/// while the journal holds and its count lets the run through.
fn lookup(
    stores: StandingStores,
    (workflow, operator): (String, String),
    admitted: Vec<(String, StandingRecord)>,
    (bound, counter): (Bound, Counter),
    journal: Arc<JournalHealth>,
) -> StandingLookup {
    Arc::new(move |gate: &StandingQuery| {
        // The walk comes first: the clock and the stores are read as late as they can be.
        let inventory = bound.walk()?;
        let now = crate::verbs::consent::now_ms();
        if !journal.holds() || !stores.clock_holds(now).ok()? {
            return None;
        }
        let shown = (
            workflow.as_str(),
            gate.step.as_str(),
            gate.shown_hash.as_str(),
        );
        let (id, record) = stores.applying(shown, &operator, now).ok()??;
        let known = (admitted.iter()).any(|(held, at)| *held == id && *at == record);
        let unchanged = record.world_hash == bound.hash(&inventory, &record.state_paths);
        if !(known && unchanged) {
            return None;
        }
        let hit = consent::hit(&id, &record, now);
        counter.answer(&stores, (&id, &record), now, hit)
    })
}

/// The read reach of a leg a record could stand for, or `None` for another one: another door,
/// no journal, no `permits:` block, or no gate a record could stand for.
fn standing_reach(leg: &Leg<'_>) -> Option<Vec<String>> {
    if !matches!(leg.door, RunDoor::Cli | RunDoor::Arm | RunDoor::ArmChosen) || !leg.journaled {
        return None;
    }
    let permits = leg.wf.permits.as_ref()?;
    let reach = (permits.value.fs.as_ref()).map_or_else(Vec::new, |fs| fs.read.clone());
    has_standing_gate(leg.wf).then_some(reach)
}

/// The witness of `leg`, or `None` for a leg no record could be granted from
/// ([`standing_reach`]).
pub(super) fn witness(leg: &Leg<'_>) -> Option<Witness> {
    let reach = standing_reach(leg)?;
    Some(match world_of(leg, &reach) {
        Ok((world, static_digest, sidecar, workflow)) => {
            let admission = StandingAdmission::bound(static_digest, sidecar, workflow);
            // Names that cannot be written comma-joined are not written: no grant reads them,
            // so no record opens to agents.
            let named = super::standing_env::writable(leg.env_names);
            Witness {
                world: Some(world),
                admission: if named {
                    admission.with_env(leg.env_names.to_vec())
                } else {
                    admission
                },
            }
        }
        Err(why) => Witness {
            world: None,
            admission: StandingAdmission::unavailable(why),
        },
    })
}

/// The witnessed reads, the static digest, the sidecar's name and the workflow's path, or why
/// the world cannot be established for this leg: one fixed reason, never an error's text (no
/// path reaches the journal this way).
fn world_of(
    leg: &Leg<'_>,
    reach: &[String],
) -> Result<(StandingWorld, String, String, String), &'static str> {
    if calls_a_child(leg.wf) {
        return Err("child_workflow");
    }
    // The path a record names, from the same root the stores, the key and the project file
    // are taken at.
    let workflow = consent::workflow_path(leg.root, Path::new(leg.file))?;
    let parts = parts_of(leg)?;
    let home = leg.home.as_ref().ok_or("no_home")?;
    let stores = StandingStores::open(leg.root, home).map_err(|_| "guard_folder")?;
    let fresh = consent::fresh_key().map_err(|_| "standing_key")?;
    let key = stores.key(|| fresh).map_err(|_| "standing_key")?;
    let static_digest = parts.static_digest(&key);
    let inventory = Inventory::walk(
        leg.root,
        reach,
        LeftOut::new(leg.withheld, &[]),
        InventoryBounds::default(),
    )
    .map_err(|refused| match refused {
        InventoryRefused::TooLarge { .. } => "bounds",
        InventoryRefused::Unreadable { .. } => "unreadable",
        _ => "reach",
    })?;
    let held = inventory.keyed(|checksum| consent::keyed_checksum(&key, checksum));
    let sidecar = consent::sidecar::write_inventory(leg.traces, &held).map_err(|_| "sidecar")?;
    // The same keyed checksum the sidecar holds, for the writes that land: a grant compares
    // the two.
    let checksum_of = move |checksum: &[u8; 32]| consent::keyed_checksum(&key, checksum);
    let world = StandingWorld::witness(leg.root.to_path_buf(), reach, inventory, checksum_of)
        .map_err(|_| "reach")?;
    Ok((world, static_digest, sidecar, workflow))
}

/// The static members of the leg's world: its snapshot, its inputs, each model's route and
/// endpoint, the local media servers' addresses, and the project files it reads its
/// connections from. A model known only while the run runs cannot be bound, and a project file
/// that cannot be read is not an absent one.
fn parts_of(leg: &Leg<'_>) -> Result<WorldParts, &'static str> {
    if renders_a_model(leg.wf) {
        return Err("model");
    }
    let mut parts = WorldParts::new(leg.snapshot);
    for (name, value) in leg.inputs {
        parts = parts.with_input(name.clone(), value.clone());
    }
    let registry =
        nika_providers::ProviderRegistry::without_http(nika_runtime::compose::config_from_env());
    for row in leg.plan.lanes() {
        let (model, verdict) = (row.label(), row.verdict);
        let (route, endpoint) = match verdict {
            nika_providers::LaneVerdict::Admitted(lane) => {
                let plan = &lane.plan;
                let route = serde_json::json!({
                    "provider": plan.provider,
                    "access": plan.access,
                    "chosen": plan.chosen.as_str(),
                    "billing": plan.billing.as_str(),
                    "trust": plan.trust.as_str(),
                    "pinned": plan.pinned,
                });
                let endpoint = registry
                    .effective_base_url(&plan.provider)
                    .unwrap_or_default();
                (route.to_string(), endpoint.to_owned())
            }
            _ => ("refused".to_owned(), String::new()),
        };
        parts = parts.with_model(model, route, endpoint);
    }
    for (name, url) in nika_runtime::compose::media_endpoints() {
        parts = parts.with_model(name, "media", url.unwrap_or_default());
    }
    // A seat the plan pins serves a task that names no model: moving onto or off it is a change.
    let seats = leg.plan.seats();
    if !seats.is_empty() {
        let seats = seats.join(",");
        parts = parts.with_model("\0seat".to_owned(), format!("seat:{seats}"), String::new());
    }
    Ok(parts.with_project_file(project_files(leg)?))
}

/// Every project file the run reads: the one at its root, the one its connections were read
/// from, those above it that declare one, and the MCP files beside it: each by its path and its
/// bytes, or as absent, length-prefixed. One that is there and cannot be read binds nothing.
fn project_files(leg: &Leg<'_>) -> Result<Vec<u8>, &'static str> {
    let at_the_root = leg.root.join(nika_source::PROJECT_FILE_NAME);
    let paths: BTreeSet<&Path> = (leg.projects.iter().map(PathBuf::as_path))
        .chain([at_the_root.as_path()])
        .collect();
    let mut listing = Vec::new();
    for path in paths {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => return Err("unreadable"),
        };
        let name = path.to_string_lossy();
        let held: &[u8] = if bytes.is_some() { b"file" } else { b"absent" };
        for field in [name.as_bytes(), held, bytes.as_deref().unwrap_or_default()] {
            listing.extend_from_slice(format!("{}:", field.len()).as_bytes());
            listing.extend_from_slice(field);
        }
    }
    Ok(listing)
}

/// Whether a model is an expression, or a built-in's `model:` or `provider:` is one: what it
/// resolves to is known only while the run runs.
fn renders_a_model(wf: &RawWorkflow) -> bool {
    let rendered = |text: &str| text.contains("${{");
    let in_args = |args: &Value| {
        (["model", "provider"].iter())
            .any(|name| (args.get(*name)).is_some_and(|value| rendered(&value.to_string())))
    };
    (wf.model.as_ref()).is_some_and(|model| rendered(&model.value))
        || wf.tasks.iter().any(|task| match &task.value.action {
            RawAction::Infer(infer) => infer.model.as_ref().is_some_and(|m| rendered(&m.value)),
            RawAction::Agent(agent) => agent.model.as_ref().is_some_and(|m| rendered(&m.value)),
            RawAction::Invoke(invoke) => invoke.args.as_ref().is_some_and(|a| in_args(&a.value)),
            _ => false,
        })
}

/// Whether a task calls a workflow (by path or by registry coordinate), whatever its depth.
fn calls_a_child(wf: &RawWorkflow) -> bool {
    wf.tasks.iter().any(|task| {
        matches!(
            &task.value.action,
            RawAction::Invoke(invoke) if invoke.tool().is_none()
        )
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
