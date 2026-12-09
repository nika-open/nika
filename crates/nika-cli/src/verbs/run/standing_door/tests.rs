// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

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

fn witness_of(base: &Path, wf: &RawWorkflow, door: RunDoor, journaled: bool) -> Option<Witness> {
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
    let mut journal = nika_dap::journal::TraceFileSink::new(base.join("run")).watched(Some(watch));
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
    let witness =
        witness_at(&base, &parsed(GATED), (RunDoor::Cli, true), "../wf.nika").expect("grantable");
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
