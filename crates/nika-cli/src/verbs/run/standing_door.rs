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
use std::sync::Arc;

use nika_builtin::{Inventory, InventoryBounds, InventoryRefused, LeftOut, StandingWorld};
use nika_cli_host::lane::RunDoor;
use nika_dap::consent::{self, Standing, StandingRecord, StandingStores, WorldParts};
use nika_dap::journal::{JournalHealth, JournalWatch};
use nika_runtime::approval::standing::{
    StandingAdmission, StandingConsent, StandingLookup, StandingQuery, has_standing_gate,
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

/// Say, after a completed run, the command that keeps each yes typed at its gates: only where
/// the run took its world, so that a record could be granted from it. It keeps nothing.
pub(super) fn say_how_to_keep(witness: Option<&Witness>, trace: Option<&Path>, typed: &[String]) {
    let bound = witness.is_some_and(|witness| witness.world.is_some());
    let Some(trace) = trace.filter(|_| bound) else {
        return;
    };
    for gate in typed {
        eprintln!(
            "to keep this yes for later runs of the unchanged workflow: nika consent grant --from '{}' --gate {gate}",
            trace.display()
        );
    }
}

/// What holds the fresh run `leg` to standing consent records, or `None` where none applies:
/// no live record of this operator for this workflow binds this very world, or two of them
/// leave out different state files (one run is held to one world). Where the engine cannot
/// tell, none applies and the gates ask. Nothing is made, and nothing is walked unless a live
/// record names this workflow.
pub(super) fn held(leg: &Leg<'_>, operator: &str) -> Option<Held> {
    let reach = standing_reach(leg)?;
    if calls_a_child(leg.wf) {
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
    let mut live: Vec<(String, StandingRecord)> = (mine.into_iter())
        .filter(|(_, _, standing)| *standing == Standing::Live)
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
    Some(Held {
        world,
        lookup: lookup(stores, named, live, bound, Arc::clone(&journal)),
        ceiling_usd,
        gates,
        journal,
    })
}

/// What a gate of the run asks. At each gate the clock, the stores and the world are read
/// again: a revocation or an expiry holds from the next gate, a file that changed since the
/// start leaves the gate to a person, and only a record the run was admitted with answers,
/// while the journal holds.
fn lookup(
    stores: StandingStores,
    (workflow, operator): (String, String),
    admitted: Vec<(String, StandingRecord)>,
    bound: Bound,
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
        (known && unchanged).then(|| consent::hit(&id, &record, now))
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
    for (model, verdict) in &leg.plan.lanes {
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
        parts = parts.with_model(model.clone(), route, endpoint);
    }
    for (name, url) in nika_runtime::compose::media_endpoints() {
        parts = parts.with_model(name, "media", url.unwrap_or_default());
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
mod tests {
    use super::*;

    const GATED: &str = "nika: g\npermits: { fs: { read: [\"./data/**\"] }, tools: [\"nika:prompt\"] }\ntasks:\n  ask:\n    invoke:\n      tool: \"nika:prompt\"\n      args: { mode: \"confirm\", message: \"go?\" }\n";
    const UNGATED: &str = "nika: u\npermits: { fs: { read: [\"./data/**\"] }, exec: [\"echo\"] }\ntasks:\n  t:\n    exec: { command: [\"echo\", \"x\"] }\n";

    fn parsed(yaml: &str) -> RawWorkflow {
        nika_schema::parse(
            yaml,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses")
    }

    /// A home, a project with one file in its reach, and a traces folder, under the temp dir.
    fn scratch(name: &str) -> std::path::PathBuf {
        let base = std::env::temp_dir().join(format!("nika-door-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("project/data")).unwrap();
        std::fs::create_dir_all(base.join("home")).unwrap();
        let base = base.canonicalize().unwrap();
        std::fs::write(base.join("project/data/notes.txt"), b"alpha\n").unwrap();
        base
    }

    fn witness_of(
        base: &Path,
        wf: &RawWorkflow,
        door: RunDoor,
        journaled: bool,
    ) -> Option<Witness> {
        witness_at(base, wf, (door, journaled), "sub/wf.nika")
    }

    fn witness_at(
        base: &Path,
        wf: &RawWorkflow,
        (door, journaled): (RunDoor, bool),
        file: &str,
    ) -> Option<Witness> {
        let inputs = BTreeMap::new();
        let plan = nika_providers::ExecutionAccessPlan::default();
        let root = base.join("project");
        let traces = base.join("traces");
        let leg = Leg {
            door,
            journaled,
            wf,
            snapshot: "snapshot-digest",
            root: &root,
            file,
            home: GuardHome::at(&base.join("home")),
            traces: &traces,
            inputs: &inputs,
            plan: &plan,
            withheld: &[],
            projects: &[],
            env_names: &["HOME".to_owned()],
        };
        witness(&leg)
    }

    /// A `nika run` leg of a gated workflow takes its world: a static digest, a sidecar under
    /// the traces folder the opening frame names, the standing key, and witnessed reads.
    #[test]
    fn a_gated_run_leg_takes_its_world() {
        let base = scratch("gated");
        let wf = parsed(GATED);
        let witness = witness_of(&base, &wf, RunDoor::Cli, true).expect("a grantable leg");
        let StandingAdmission::Bound {
            world,
            inventory,
            workflow,
            env,
            ..
        } = &witness.admission
        else {
            panic!("a world established: {:?}", witness.admission);
        };
        assert_eq!(world.len(), 64);
        assert_eq!(env, &["HOME"], "the names a record with agents would bind");
        assert_eq!(
            workflow, "sub/wf.nika",
            "its path from the root, as the run was given it"
        );
        let held = consent::sidecar::read_inventory(&base.join("traces"), inventory).unwrap();
        let files: Vec<String> = held.files().map(|(path, _, _)| path.to_owned()).collect();
        assert_eq!(files, ["data/notes.txt"]);
        let plain = Inventory::walk(
            &base.join("project"),
            &["./data/**".to_owned()],
            LeftOut::default(),
            InventoryBounds::default(),
        )
        .unwrap();
        assert_ne!(
            held.files().next().map(|(_, _, sum)| sum),
            plain.files().next().map(|(_, _, sum)| sum),
            "the sidecar holds keyed checksums, never the plain ones"
        );
        assert!(witness.world.is_some_and(|reads| reads.reads_matched()));
        let again = witness_of(&base, &wf, RunDoor::Arm, true).expect("an armed leg too");
        assert_eq!(
            again.admission, witness.admission,
            "one world, one digest, one sidecar"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Another door, no journal, no gate a record could stand for, no `permits:` block: the
    /// leg walks nothing, makes no key and writes no sidecar.
    #[test]
    fn a_leg_no_record_could_be_granted_from_walks_nothing() {
        let base = scratch("none");
        let gated = parsed(GATED);
        assert!(witness_of(&base, &gated, RunDoor::Try, true).is_none());
        assert!(witness_of(&base, &gated, RunDoor::Session, true).is_none());
        assert!(witness_of(&base, &gated, RunDoor::Embedded, true).is_none());
        assert!(
            witness_of(&base, &gated, RunDoor::Cli, false).is_none(),
            "no journal"
        );
        assert!(
            witness_of(&base, &parsed(UNGATED), RunDoor::Cli, true).is_none(),
            "no gate"
        );
        let ungoverned = "nika: b\ntasks:\n  ask:\n    invoke:\n      tool: \"nika:prompt\"\n      args: { mode: \"confirm\", message: \"go?\" }\n";
        assert!(
            witness_of(&base, &parsed(ungoverned), RunDoor::Cli, true).is_none(),
            "no permits"
        );
        assert!(
            !base.join("standing-inventory").exists(),
            "no sidecar written"
        );
        let home: Vec<_> = std::fs::read_dir(base.join("home")).unwrap().collect();
        assert!(home.is_empty(), "no guard folder, no key");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The leg [`witness_of`] judges, handed to `judge`.
    fn held_at(base: &Path, yaml: &str, door: RunDoor) -> Option<Held> {
        let wf = parsed(yaml);
        let (inputs, plan) = (
            BTreeMap::new(),
            nika_providers::ExecutionAccessPlan::default(),
        );
        let (root, traces) = (base.join("project"), base.join("traces"));
        held(
            &Leg {
                door,
                journaled: true,
                wf: &wf,
                snapshot: "snapshot-digest",
                root: &root,
                file: "sub/wf.nika",
                home: GuardHome::at(&base.join("home")),
                traces: &traces,
                inputs: &inputs,
                plan: &plan,
                withheld: &[],
                projects: &[],
                env_names: &[],
            },
            "alice",
        )
    }

    /// Keep a record of the world the project holds now for the gate `step`, leaving out
    /// `state`, capped at `ceiling`; its digest.
    fn kept(base: &Path, step: &str, state: &[&str], ceiling: f64) -> String {
        let now = crate::verbs::consent::now_ms();
        kept_at(
            base,
            (step, state, ceiling),
            (now, consent::Expiry::Default),
        )
    }

    /// [`kept`], granted at another time with another expiry.
    fn kept_at(
        base: &Path,
        (step, state, ceiling): (&str, &[&str], f64),
        (granted, expiry): (u64, consent::Expiry),
    ) -> String {
        let witness = witness_of(base, &parsed(GATED), RunDoor::Cli, true).unwrap();
        let StandingAdmission::Bound {
            world, inventory, ..
        } = &witness.admission
        else {
            panic!("a world: {:?}", witness.admission);
        };
        let keyed = consent::sidecar::read_inventory(&base.join("traces"), inventory).unwrap();
        let state: Vec<String> = state.iter().map(|&path| path.to_owned()).collect();
        let stores = stores(base);
        let key = stores.existing_key().unwrap().unwrap();
        let bound = consent::bound_world(&key, world, &keyed, &state);
        let gate = ("sub/wf.nika".to_owned(), step.to_owned());
        let record = consent::Grant::new("alice", gate, "shown", bound)
            .with_state_paths(state)
            .with_effect_level(Some(consent::EffectLevel::SendsOut))
            .with_ceiling(Some(ceiling))
            .record(granted, expiry)
            .unwrap();
        stores.grant(record).unwrap()
    }

    fn stores(base: &Path) -> StandingStores {
        let home = GuardHome::at(&base.join("home")).unwrap();
        StandingStores::existing(&base.join("project"), &home)
            .unwrap()
            .unwrap()
    }

    /// A fresh run of the world a record binds is held to it, under the lowest ceiling, its
    /// state files left out; its gate passes on the record until the record is revoked, and
    /// only where it shows what the record's gate showed.
    #[test]
    fn a_run_of_the_bound_world_is_held_to_its_records() {
        let base = scratch("held");
        std::fs::write(base.join("project/data/state.json"), b"1").unwrap();
        assert!(held_at(&base, GATED, RunDoor::Cli).is_none(), "no record");
        let id = kept(&base, "ask", &["data/state.json"], 2.0);
        kept(&base, "later", &["data/state.json"], 0.5);
        std::fs::write(base.join("project/data/state.json"), b"2").unwrap();
        let held = held_at(&base, GATED, RunDoor::Arm).expect("held");
        assert!(held.world.holds_a_record());
        assert!((held.ceiling_usd - 0.5).abs() < f64::EPSILON);
        assert_eq!(held.gates.len(), 2);
        let ask = |shown: &str| (held.lookup)(&StandingQuery::new("ask", shown));
        assert!(ask("shown").is_none(), "its journal is not open yet");
        let watch = held.journal_watch(&CancelCtx::new());
        let mut journal =
            nika_dap::journal::TraceFileSink::new(base.join("run")).watched(Some(watch));
        nika_runtime::EventSink::emit(
            &mut journal,
            nika_event::Event::new(
                nika_types::id::EventId::new(uuid::Uuid::nil()),
                nika_types::timestamp::Timestamp::from_unix_ms(1),
                nika_event::EventKind::WorkflowStarted,
            ),
        );
        assert_eq!(ask("shown").map(|hit| hit.record), Some(id.clone()));
        assert!(ask("another question").is_none());
        let notes = base.join("project/data/notes.txt");
        std::fs::write(&notes, b"beta\n").unwrap();
        assert!(ask("shown").is_none(), "a file changed since the start");
        std::fs::write(&notes, b"alpha\n").unwrap();
        assert!(ask("shown").is_some(), "as it was");
        let replaced = kept(&base, "ask", &["data/state.json"], 1.0);
        assert_ne!(replaced, id);
        assert!(
            ask("shown").is_none(),
            "a record kept after the start never answers this run"
        );
        assert!(stores(&base).revoke(&replaced).unwrap());
        let after = held_at(&base, GATED, RunDoor::Cli).expect("the other gate's record");
        assert_eq!(after.gates.len(), 1);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A run that finds its record expired keeps the time it read: a clock set back before the
    /// expiry is not believed, so the record does not come back.
    #[test]
    fn an_expired_record_stays_expired_when_the_clock_goes_back() {
        const DAY_MS: u64 = 24 * 3_600_000;
        let base = scratch("expired");
        let granted = crate::verbs::consent::now_ms() - 40 * DAY_MS;
        let life = consent::Expiry::In(30 * DAY_MS);
        kept_at(&base, ("ask", &[], 1.0), (granted, life));
        assert!(held_at(&base, GATED, RunDoor::Cli).is_none(), "expired");
        let set_back = granted + 15 * DAY_MS;
        let stores = stores(&base);
        assert_eq!(stores.list(set_back).unwrap()[0].2, Standing::Live);
        assert!(
            !stores.clock_holds(set_back).unwrap(),
            "the run above read a later time"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A project file that changes, appears or goes away changes the world; one that is there
    /// and cannot be read binds none.
    #[test]
    fn the_project_files_are_part_of_the_world() {
        let base = scratch("projects");
        let wf = parsed(GATED);
        let (root, traces) = (base.join("project"), base.join("traces"));
        let files = [base.join("nika.yaml"), root.join(".nika/mcp_pins.json")];
        std::fs::create_dir_all(root.join(".nika")).unwrap();
        let (inputs, plan) = (
            BTreeMap::new(),
            nika_providers::ExecutionAccessPlan::default(),
        );
        let digest = || {
            let leg = Leg {
                door: RunDoor::Cli,
                journaled: true,
                wf: &wf,
                snapshot: "snapshot-digest",
                root: &root,
                file: "sub/wf.nika",
                home: None,
                traces: &traces,
                inputs: &inputs,
                plan: &plan,
                withheld: &[],
                projects: &files,
                env_names: &[],
            };
            parts_of(&leg).map(|parts| parts.static_digest(&[7; 32]))
        };
        let absent = digest().expect("absent files bind as absent");
        std::fs::write(&files[0], b"").unwrap();
        let empty = digest().unwrap();
        assert_ne!(empty, absent, "an empty file is not an absent one");
        std::fs::write(&files[0], b"nika: p\n").unwrap();
        let written = digest().unwrap();
        assert_ne!(written, empty);
        std::fs::write(&files[1], b"{}").unwrap();
        assert_ne!(digest().unwrap(), written);
        std::fs::remove_file(&files[1]).unwrap();
        assert_eq!(digest().unwrap(), written, "as it was");
        std::fs::create_dir(&files[1]).unwrap();
        assert_eq!(digest(), Err("unreadable"), "there, and not a file");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A model known only while the run runs binds no world, wherever it is written.
    #[test]
    fn a_rendered_model_binds_no_world() {
        let base = scratch("model");
        let gate = "  ask:\n    invoke:\n      tool: \"nika:prompt\"\n      args: { mode: \"confirm\", message: \"go?\" }\n";
        let head = "permits: { tools: [\"nika:prompt\", \"nika:image_generate\"] }\n";
        for (name, yaml) in [
            (
                "envelope",
                format!(
                    "nika: m\nmodel: \"${{{{ inputs.m }}}}\"\ninputs:\n  m: {{ type: string, required: true }}\n{head}tasks:\n{gate}"
                ),
            ),
            (
                "task",
                format!(
                    "nika: m\ninputs:\n  m: {{ type: string, required: true }}\n{head}tasks:\n{gate}  t:\n    infer: {{ prompt: \"x\", model: \"${{{{ inputs.m }}}}\" }}\n"
                ),
            ),
            (
                "media",
                format!(
                    "nika: m\ninputs:\n  m: {{ type: string, required: true }}\n{head}tasks:\n{gate}  t:\n    invoke:\n      tool: \"nika:image_generate\"\n      args: {{ prompt: \"x\", model: \"${{{{ inputs.m }}}}\" }}\n"
                ),
            ),
        ] {
            let witness = witness_of(&base, &parsed(&yaml), RunDoor::Cli, true).expect(name);
            assert_eq!(
                witness.admission,
                StandingAdmission::unavailable("model"),
                "{name}"
            );
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Another world, another door, or two records that leave out different state files: none
    /// applies.
    #[test]
    fn a_run_of_another_world_is_held_to_nothing() {
        let base = scratch("unheld");
        kept(&base, "ask", &[], 1.0);
        assert!(held_at(&base, GATED, RunDoor::Cli).is_some());
        for door in [RunDoor::Try, RunDoor::Session, RunDoor::Embedded] {
            assert!(held_at(&base, GATED, door).is_none(), "{door:?}");
        }
        let notes = base.join("project/data/notes.txt");
        std::fs::write(&notes, b"beta\n").unwrap();
        assert!(held_at(&base, GATED, RunDoor::Cli).is_none(), "changed");
        std::fs::write(&notes, b"alpha\n").unwrap();
        let added = base.join("project/data/added.txt");
        std::fs::write(&added, b"x").unwrap();
        assert!(held_at(&base, GATED, RunDoor::Cli).is_none(), "added");
        std::fs::remove_file(&added).unwrap();
        assert!(held_at(&base, GATED, RunDoor::Cli).is_some(), "as it was");
        kept(&base, "later", &["data/notes.txt"], 1.0);
        assert!(
            held_at(&base, GATED, RunDoor::Cli).is_none(),
            "two state sets"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A workflow given from outside the root names no path a record could bind.
    #[test]
    fn a_workflow_outside_the_root_is_said_unavailable() {
        let base = scratch("outside");
        let witness = witness_at(&base, &parsed(GATED), (RunDoor::Cli, true), "../wf.nika")
            .expect("grantable");
        assert!(witness.world.is_none());
        assert_eq!(
            witness.admission,
            StandingAdmission::unavailable("workflow_outside")
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A reach over its bounds or a child workflow: the world is said unavailable, and no
    /// witness holds the run.
    #[test]
    fn a_world_that_cannot_be_established_is_said_unavailable() {
        let base = scratch("child");
        let child = "nika: c\npermits: { fs: { read: [\"./data/**\"] }, tools: [\"nika:prompt\"] }\ntasks:\n  sub:\n    invoke: { workflow: \"./other.nika\" }\n  ask:\n    after: { sub: success }\n    invoke:\n      tool: \"nika:prompt\"\n      args: { mode: \"confirm\", message: \"go?\" }\n";
        let witness = witness_of(&base, &parsed(child), RunDoor::Cli, true).expect("grantable");
        assert!(witness.world.is_none());
        assert!(matches!(
            &witness.admission,
            StandingAdmission::Unavailable(why) if why == "child_workflow"
        ));
        let _ = std::fs::remove_dir_all(&base);
    }
}
