// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The run and arm door's witness of a leg's world (spec 10, standing consent (b)).
//!
//! A leg a standing consent record could later be granted from (`nika run` or an armed beat,
//! a `permits:` block, a gate a record could stand for, a journal) takes the world at its
//! admission: the keyed digest of its static members and the keyed inventory of its read
//! reach, kept in a sidecar the opening frame names. Its reads are then witnessed: a read that
//! differs from the inventory refuses nothing and clears `reads_matched`, which the leg's
//! terminal frame carries. A leg no record could be granted from walks nothing and journals
//! nothing new.

use std::collections::BTreeMap;
use std::path::Path;

use nika_builtin::{Inventory, InventoryBounds, InventoryRefused, LeftOut, StandingWorld};
use nika_cli_host::lane::RunDoor;
use nika_dap::consent::{self, StandingStores, WorldParts};
use nika_runtime::approval::standing::{StandingAdmission, has_standing_gate};
use nika_runtime::guard_ledger::GuardHome;
use nika_schema::raw::RawWorkflow;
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
}

/// The witness of `leg`, or `None` for a leg no record could be granted from: another door,
/// no journal, no `permits:` block, or no gate a record could stand for.
pub(super) fn witness(leg: &Leg<'_>) -> Option<Witness> {
    if !matches!(leg.door, RunDoor::Cli | RunDoor::Arm) || !leg.journaled {
        return None;
    }
    let reach =
        leg.wf.permits.as_ref().map(|permits| {
            (permits.value.fs.as_ref()).map_or_else(Vec::new, |fs| fs.read.clone())
        })?;
    if !has_standing_gate(leg.wf) {
        return None;
    }
    Some(match world_of(leg, &reach) {
        Ok((world, static_digest, sidecar, workflow)) => Witness {
            world: Some(world),
            admission: StandingAdmission::bound(static_digest, sidecar, workflow),
        },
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
    let home = leg.home.as_ref().ok_or("no_home")?;
    let stores = StandingStores::open(leg.root, home).map_err(|_| "guard_folder")?;
    let fresh = consent::fresh_key().map_err(|_| "standing_key")?;
    let key = stores.key(|| fresh).map_err(|_| "standing_key")?;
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
    Ok((world, parts_of(leg).static_digest(&key), sidecar, workflow))
}

/// The static members of the leg's world: its snapshot, its inputs, each model's route and
/// endpoint, and the project file.
fn parts_of(leg: &Leg<'_>) -> WorldParts {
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
    match std::fs::read(leg.root.join(nika_source::PROJECT_FILE_NAME)) {
        Ok(bytes) => parts.with_project_file(bytes),
        Err(_) => parts,
    }
}

/// Whether a task calls a workflow (by path or by registry coordinate), whatever its depth.
fn calls_a_child(wf: &RawWorkflow) -> bool {
    wf.tasks.iter().any(|task| {
        matches!(
            &task.value.action,
            nika_schema::raw::RawAction::Invoke(invoke) if invoke.tool().is_none()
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
            ..
        } = &witness.admission
        else {
            panic!("a world established: {:?}", witness.admission);
        };
        assert_eq!(world.len(), 64);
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
