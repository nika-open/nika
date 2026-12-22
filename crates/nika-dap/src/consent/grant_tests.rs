// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A grant from the journal alone: the happy chain of a paused leg and the leg its terminal
//! answer started, then every rule it applies, one break at a time.

use std::path::PathBuf;

use nika_builtin::Inventory;
use nika_event::{Event, EventKind};
use nika_types::id::EventId;
use nika_types::resource::{KeyValue, Value};
use nika_types::timestamp::Timestamp;

use super::grant::{AgentsOffer, AgentsWithheld, GrantAsk, GrantLeg, GrantRefused, prepare};
use super::{EffectLevel, Expiry, RecordRefused, keyed_checksum, sidecar, world_hash};

const KEY: [u8; 32] = [5; 32];
const NOW: u64 = 1_800_000_000_000;

fn event(kind: EventKind, ms: u64, fields: &[(&str, Value)]) -> Event {
    let mut event = Event::new(
        EventId::new(uuid::Uuid::nil()),
        Timestamp::from_unix_ms(ms),
        kind,
    );
    for (key, value) in fields {
        event = event.with_field(KeyValue::new(*key, value.clone()));
    }
    event
}

fn s(text: &str) -> Value {
    Value::String(text.to_owned())
}

/// A traces folder holding the keyed sidecar of an inventory of `data/notes.txt` and
/// `out/report.md`, and the sidecar's name.
fn traces(name: &str) -> (PathBuf, String, Inventory) {
    // A traces folder of its own: the sidecars sit beside it.
    let base = std::env::temp_dir().join(format!("nika-grant-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let dir = base.join("traces");
    std::fs::create_dir_all(&dir).unwrap();
    let mut inventory = Inventory::new();
    inventory.insert_bytes("data/notes.txt", b"alpha\n");
    inventory.insert_bytes("out/report.md", b"old\n");
    let keyed = inventory.keyed(|sum| keyed_checksum(&KEY, sum));
    let sha = sidecar::write_inventory(&dir, &keyed).unwrap();
    (dir, sha, keyed)
}

fn opening(sha: &str, budget: f64) -> Event {
    let permits = nika_cap::Permits::new();
    let permits = serde_json::to_string(&permits).unwrap();
    event(
        EventKind::WorkflowStarted,
        NOW - 10_000,
        &[
            ("workflow", s("g")),
            ("project_root_fingerprint", s("project")),
            ("workflow_sha256", s("source")),
            ("standing_workflow", s("flows/g.nika")),
            ("standing_world", s("static")),
            ("standing_inventory", s(sha)),
            ("budget", s(&format!("{{\"max_cost_usd\":{budget}}}"))),
            ("permits_json", s(&permits)),
            (
                "access_plan",
                s(r#"[{"model":"mock/echo","chosen":"mock"}]"#),
            ),
        ],
    )
}

fn end(kind: EventKind, written: &str) -> Event {
    event(
        kind,
        NOW - 1_000,
        &[
            ("reads_matched", Value::Bool(true)),
            ("written_paths", s(written)),
        ],
    )
}

fn decision(fields: &[(&str, Value)]) -> Event {
    let mut all = vec![
        ("task", s("ship")),
        ("decision", s("allow")),
        ("answered", s("terminal")),
        ("mode", s("confirm")),
        ("operator", s("alice")),
        ("shown_hash", s("shown")),
        ("question", s("ship it?")),
    ];
    for (key, value) in fields {
        all.retain(|(k, _)| k != key);
        all.push((key, value.clone()));
    }
    event(EventKind::ApprovalDecided, NOW - 5_000, &all)
}

/// The paused leg and the leg the terminal answer started, each sealed.
fn chain(sha: &str, written: &str) -> Vec<GrantLeg> {
    let seal = || event(EventKind::RunSealed, NOW - 500, &[]);
    vec![
        GrantLeg::new(
            vec![
                opening(sha, 2.0),
                end(EventKind::WorkflowPaused, "{}"),
                seal(),
            ],
            true,
        ),
        GrantLeg::new(
            vec![
                opening(sha, 1.0),
                decision(&[]),
                end(EventKind::WorkflowCompleted, written),
                seal(),
            ],
            true,
        ),
    ]
}

fn ask<'a>(legs: &'a [GrantLeg], dir: &'a std::path::Path) -> GrantAsk<'a> {
    GrantAsk {
        legs,
        tip: true,
        gate: "ship",
        traces: dir,
        key: KEY,
        project: "project",
        operator: "alice",
        now_ms: NOW,
        confined: false,
    }
}

/// The happy chain: the record binds the world minus the report the run rewrote, the lowest
/// cap, the effect level of the block, and the gate's shown hash.
#[test]
fn a_typed_yes_on_an_unchanged_world_is_granted() {
    let (dir, sha, keyed) = traces("happy");
    let legs = chain(&sha, r#"{"out/report.md":"aa"}"#);
    let (grant, card) = prepare(&ask(&legs, &dir)).expect("granted");
    assert_eq!(card.workflow, "flows/g.nika");
    assert_eq!(card.step, "ship");
    assert_eq!(card.question.as_deref(), Some("ship it?"));
    assert_eq!(card.state_paths, ["out/report.md"]);
    assert!(
        (card.ceiling_usd - 1.0).abs() < f64::EPSILON,
        "the lowest cap"
    );
    assert_eq!(card.level, EffectLevel::SendsOut, "never below sends out");
    let expected = world_hash(
        &KEY,
        "static",
        &keyed.without_state(&["out/report.md".to_owned()]).digest(),
    );
    assert_eq!(grant.world_hash, expected);
    assert_eq!(grant.shown_hash, "shown");
    assert!(
        matches!(
            grant.clone().record(NOW, Expiry::Never),
            Err(RecordRefused::Expiry(_))
        ),
        "every record expires"
    );
    assert_eq!(grant.workflow, "flows/g.nika");
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

/// The answered leg kept aside bytes its served read never saw: its journal says so between the
/// end of the run and the seal, and the run still ran to its end.
#[test]
fn a_leg_that_kept_a_changed_original_is_granted_as_completed() {
    let (dir, sha, _) = traces("kept");
    let mut legs = chain(&sha, r#"{"out/report.md":"aa"}"#);
    let seal = legs[1].events.pop().expect("the seal");
    (legs[1].events).push(event(EventKind::QuarantineRecorded, NOW - 600, &[]));
    legs[1].events.push(seal);

    let (grant, _) = prepare(&ask(&legs, &dir)).expect("granted");

    assert_eq!(grant.workflow, "flows/g.nika");
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

/// A file written back to the bytes its inventory held stays in the world.
#[test]
fn a_file_written_back_to_its_inventory_bytes_stays_bound() {
    let (dir, sha, keyed) = traces("back");
    let held = (keyed.files())
        .find(|(path, _, _)| *path == "out/report.md")
        .map(|(_, _, sum)| sum)
        .unwrap();
    let legs = chain(&sha, &format!(r#"{{"out/report.md":"{held}"}}"#));
    let (_, card) = prepare(&ask(&legs, &dir)).expect("granted");
    assert!(card.state_paths.is_empty(), "the report is bound as it was");
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

/// One rule at a time: each break refuses the grant with its own reason.
#[test]
fn every_rule_refuses_on_its_own() {
    let (dir, sha, _) = traces("rules");
    // A chain judged with the tip, project and clock given.
    let judged = |legs: Vec<GrantLeg>, (tip, project, now): (bool, &str, u64)| {
        let mut asked = ask(&legs, &dir);
        (asked.tip, asked.project, asked.now_ms) = (tip, project, now);
        prepare(&asked).err()
    };
    let refused = |legs: Vec<GrantLeg>| judged(legs, (true, "project", NOW));
    let good = || chain(&sha, "{}");
    let with_decision = |fields: &[(&str, Value)]| {
        let mut legs = good();
        legs[1].events[1] = decision(fields);
        legs
    };
    assert_eq!(
        judged(good(), (false, "project", NOW)),
        Some(GrantRefused::NotTheLastLeg)
    );
    let mut paused = good();
    paused.pop();
    assert_eq!(refused(paused), Some(GrantRefused::Unfinished));
    let mut unsealed = good();
    unsealed[0].verified = false;
    assert_eq!(refused(unsealed), Some(GrantRefused::Unverified));
    assert_eq!(
        judged(good(), (true, "elsewhere", NOW)),
        Some(GrantRefused::OtherProject)
    );
    assert_eq!(
        refused(with_decision(&[("answered", s("x"))])),
        Some(GrantRefused::NotTyped)
    );
    let mut cli = good();
    cli[1].events[1] = {
        let typed = decision(&[]);
        let mut bare = event(EventKind::ApprovalDecided, NOW - 5_000, &[]);
        bare.fields = typed
            .fields
            .into_iter()
            .filter(|kv| kv.key != "answered")
            .collect();
        bare
    };
    assert_eq!(refused(cli), Some(GrantRefused::NotTyped), "no `answered`");
    assert_eq!(
        refused(with_decision(&[("decision", s("deny"))])),
        Some(GrantRefused::NotAYes)
    );
    assert_eq!(
        refused(with_decision(&[("mode", s("input"))])),
        Some(GrantRefused::NotAConfirmGate)
    );
    assert_eq!(
        refused(with_decision(&[("operator", s("bob"))])),
        Some(GrantRefused::AnotherOperator)
    );
    let late = NOW + 2 * super::grant::DECISION_LIFE_MS;
    assert_eq!(
        judged(good(), (true, "project", late)),
        Some(GrantRefused::TooOld)
    );
    let early = NOW - 3_600_000;
    assert_eq!(
        judged(good(), (true, "project", early)),
        Some(GrantRefused::FromTheFuture)
    );
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

/// The world and the end of each leg, one break at a time.
#[test]
fn every_world_rule_refuses_on_its_own() {
    let (dir, sha, _) = traces("world-rules");
    let refused = |legs: Vec<GrantLeg>| prepare(&ask(&legs, &dir)).err();
    let good = || chain(&sha, "{}");
    let mut differed = good();
    differed[0].events[1] = event(
        EventKind::WorkflowPaused,
        NOW - 1_000,
        &[
            ("reads_matched", Value::Bool(false)),
            ("written_paths", s("{}")),
        ],
    );
    assert_eq!(refused(differed), Some(GrantRefused::ReadsDiffered));
    let mut silent = good();
    silent[0].events[1] = event(EventKind::WorkflowPaused, NOW - 1_000, &[]);
    assert_eq!(
        refused(silent),
        Some(GrantRefused::ReadsDiffered),
        "no witness"
    );
    let unjudged = chain(&sha, r#"{"../x":"unjudged"}"#);
    assert_eq!(refused(unjudged), Some(GrantRefused::WriteUnjudged));
    let mut moved = good();
    moved[1].events[0]
        .fields
        .retain(|kv| kv.key != "workflow_sha256");
    moved[1].events[0] = moved[1].events[0]
        .clone()
        .with_field(KeyValue::new("workflow_sha256", s("edited")));
    assert_eq!(refused(moved), Some(GrantRefused::WorldChanged));
    let mut uncapped = good();
    uncapped[0].events[0].fields.retain(|kv| kv.key != "budget");
    assert_eq!(refused(uncapped), Some(GrantRefused::NoCeiling));
    let mut unavailable = good();
    unavailable[0].events[0] = unavailable[0].events[0]
        .clone()
        .with_field(KeyValue::new("standing_unavailable", s("bounds")));
    assert_eq!(
        refused(unavailable),
        Some(GrantRefused::NoWorld("bounds".to_owned()))
    );
    std::fs::remove_file(sidecar::folder(&dir).join(format!("{sha}.json"))).unwrap();
    assert_eq!(refused(good()), Some(GrantRefused::InventoryGone));
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

/// A run held to a record is never the source of another: a leg where a gate passed on one,
/// or a leg that took no world, refuses the grant of every other gate.
#[test]
fn a_run_held_to_a_record_grants_no_other() {
    let (dir, sha, _) = traces("held");
    let refused = |legs: Vec<GrantLeg>| prepare(&ask(&legs, &dir)).err();
    for leg in 0..2 {
        let mut passed = chain(&sha, "{}");
        let frame = event(
            EventKind::ConsentReused,
            NOW - 6_000,
            &[("task", s("review")), ("record", s("kept"))],
        );
        passed[leg].events.insert(1, frame);
        assert_eq!(
            refused(passed),
            Some(GrantRefused::UnderARecord),
            "leg {leg}"
        );
        let mut worldless = chain(&sha, "{}");
        set(&mut worldless, (leg, 0), "standing_world", None);
        assert_eq!(
            refused(worldless),
            Some(GrantRefused::NoWorld("none".to_owned())),
            "leg {leg}"
        );
    }
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

/// A model reached anywhere but on this machine raises the level to *sends out*.
#[test]
fn a_remote_model_sends_out() {
    let (dir, sha, _) = traces("remote");
    let mut legs = chain(&sha, "{}");
    for leg in &mut legs {
        leg.events[0].fields.retain(|kv| kv.key != "access_plan");
        leg.events[0] = leg.events[0].clone().with_field(KeyValue::new(
            "access_plan",
            s(r#"[{"model":"openai/gpt-5-mini","chosen":"api"}]"#),
        ));
    }
    let (_, card) = prepare(&ask(&legs, &dir)).expect("granted");
    assert_eq!(card.level, EffectLevel::SendsOut);
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

/// Replace field `key` of the frame at `at` of leg `leg` (or drop it with `None`).
fn set(legs: &mut [GrantLeg], (leg, at): (usize, usize), key: &str, value: Option<Value>) {
    let frame = &mut legs[leg].events[at];
    frame.fields.retain(|kv| kv.key != key);
    if let Some(value) = value {
        *frame = frame.clone().with_field(KeyValue::new(key, value));
    }
}

/// The rest of the rules, one at a time.
#[test]
fn the_other_rules_refuse_on_their_own() {
    let (dir, sha, _) = traces("more");
    let refused = |legs: Vec<GrantLeg>| prepare(&ask(&legs, &dir)).err();
    let good = || chain(&sha, "{}");

    let mut unverified = good();
    set(
        &mut unverified,
        (0, 0),
        "resume_unverified",
        Some(s("waived")),
    );
    assert_eq!(refused(unverified), Some(GrantRefused::ResumedUnverified));

    let mut undecided = good();
    undecided[1].events.remove(1);
    assert_eq!(refused(undecided), Some(GrantRefused::NoDecision));

    let mut unpermitted = good();
    for leg in 0..2 {
        set(&mut unpermitted, (leg, 0), "permits_json", None);
    }
    assert_eq!(refused(unpermitted), Some(GrantRefused::NoPermits));

    for (kind, key) in [
        (EventKind::TaskItems, "items_pages"),
        (EventKind::TaskCompleted, "items_total"),
        (EventKind::TaskCompleted, "items"),
    ] {
        let mut fanned = good();
        let frame = event(kind, NOW - 4_000, &[("task", s("ship")), (key, s("1"))]);
        fanned[1].events.insert(2, frame);
        assert_eq!(
            refused(fanned),
            Some(GrantRefused::NotAConfirmGate),
            "{key}"
        );
    }

    let mut unplanned = good();
    for leg in 0..2 {
        set(
            &mut unplanned,
            (leg, 0),
            "access_plan",
            Some(s("not a plan")),
        );
    }
    assert_eq!(
        refused(unplanned),
        Some(GrantRefused::NoWorld("access_plan".to_owned()))
    );

    let mut renamed = good();
    set(
        &mut renamed,
        (1, 0),
        "standing_workflow",
        Some(s("flows/other.nika")),
    );
    assert_eq!(refused(renamed), Some(GrantRefused::WorldChanged));

    let mut unnamed = good();
    for leg in 0..2 {
        set(&mut unnamed, (leg, 0), "workflow_sha256", None);
    }
    assert_eq!(refused(unnamed), Some(GrantRefused::WorldChanged));
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

/// Two legs that took different worlds: the project changed while the run was paused.
#[test]
fn two_legs_with_different_inventories_are_a_changed_world() {
    let (dir, sha, _) = traces("moved");
    let mut changed = Inventory::new();
    changed.insert_bytes("data/notes.txt", b"beta\n");
    changed.insert_bytes("out/report.md", b"old\n");
    let other =
        sidecar::write_inventory(&dir, &changed.keyed(|sum| keyed_checksum(&KEY, sum))).unwrap();
    let mut legs = chain(&sha, "{}");
    set(&mut legs, (1, 0), "standing_inventory", Some(s(&other)));
    assert_eq!(
        prepare(&ask(&legs, &dir)).err(),
        Some(GrantRefused::WorldChanged)
    );
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

/// A local model server may sit on another machine: any route but the mock one sends out,
/// and a record that sends out keeps its expiry.
#[test]
fn a_local_route_sends_out_and_keeps_its_expiry() {
    let (dir, sha, _) = traces("local");
    let mut legs = chain(&sha, "{}");
    for leg in 0..2 {
        set(
            &mut legs,
            (leg, 0),
            "access_plan",
            Some(s(r#"[{"model":"ollama/llama3","chosen":"local"}]"#)),
        );
    }
    let (grant, card) = prepare(&ask(&legs, &dir)).expect("granted");
    assert_eq!(card.level, EffectLevel::SendsOut);
    assert!(matches!(
        grant.record(NOW, Expiry::Never),
        Err(RecordRefused::Expiry(_))
    ));
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

/// A run whose plan names no model may still call one (a templated model, a media builtin, a
/// seat): it sends out.
#[test]
fn a_run_with_no_plan_sends_out() {
    let (dir, sha, _) = traces("noplan");
    let mut legs = chain(&sha, "{}");
    for leg in 0..2 {
        set(&mut legs, (leg, 0), "access_plan", None);
    }
    let (_, card) = prepare(&ask(&legs, &dir)).expect("granted");
    assert_eq!(card.level, EffectLevel::SendsOut);
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

/// Each leg's opening frame takes `key` set to `value`.
fn opened(legs: &mut [GrantLeg], key: &str, value: &str) {
    for leg in 0..legs.len() {
        set(legs, (leg, 0), key, Some(s(value)));
    }
}

fn permits_json(f: impl FnOnce(&mut nika_cap::Permits)) -> String {
    let mut permits = nika_cap::Permits::new();
    f(&mut permits);
    serde_json::to_string(&permits).unwrap()
}

/// A run that named the environment it binds, wrote no file inside its read reach and launches
/// no program is offered to agents with those names; a run that did not name them, or whose legs
/// named different ones, is not.
#[test]
fn agents_are_offered_where_the_run_named_its_environment() {
    let (dir, sha, _) = traces("agents");
    let mut legs = chain(&sha, r#"{"out/report.md":"new"}"#);
    let offer = |legs: &[GrantLeg]| prepare(&ask(legs, &dir)).expect("granted").1.agents;
    assert_eq!(
        offer(&legs),
        AgentsOffer::NotOffered(AgentsWithheld::EnvUnknown)
    );
    opened(&mut legs, "standing_env", "HOME,REPORT_HOOK");
    let (_, card) = prepare(&ask(&legs, &dir)).expect("granted");
    assert_eq!(
        card.agents,
        AgentsOffer::Offered(vec!["HOME".to_owned(), "REPORT_HOOK".to_owned()])
    );
    assert!(!card.programs, "no program, no tool server");
    set(&mut legs, (0, 0), "standing_env", Some(s("HOME")));
    assert_eq!(
        offer(&legs),
        AgentsOffer::NotOffered(AgentsWithheld::EnvUnknown),
        "two legs, two environments"
    );
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

/// Never on a seat, never where a written file lies inside the read reach, never where a
/// workflow that launches programs wrote a file, and for programs only where this machine
/// confines them.
#[test]
fn agents_are_withheld_on_a_seat_from_state_and_from_unconfined_programs() {
    let (dir, sha, _) = traces("withheld");
    let offer = |legs: &[GrantLeg], confined: bool| {
        let (_, card) = prepare(&ask(legs, &dir).with_confined(confined)).expect("granted");
        (card.agents, card.programs)
    };
    let wrote = |permits: &str| {
        let mut legs = chain(&sha, r#"{"out/report.md":"new"}"#);
        opened(&mut legs, "standing_env", "HOME");
        opened(&mut legs, "permits_json", permits);
        legs
    };
    let seated = {
        let mut legs = wrote(&permits_json(|_| {}));
        set(&mut legs, (1, 0), "harness_seat", Some(s("claude")));
        legs
    };
    assert_eq!(
        offer(&seated, true).0,
        AgentsOffer::NotOffered(AgentsWithheld::Seat)
    );
    let reads_out = permits_json(|p| {
        p.fs = Some(nika_cap::FsPermits::new(
            vec!["./out/**".to_owned()],
            vec!["./out/**".to_owned()],
        ));
    });
    assert_eq!(
        offer(&wrote(&reads_out), true).0,
        AgentsOffer::NotOffered(AgentsWithheld::StateInReach)
    );
    let launches = permits_json(|p| p.exec = Some(nika_cap::ExecPermit::Any));
    assert_eq!(
        offer(&wrote(&launches), true),
        (
            AgentsOffer::NotOffered(AgentsWithheld::StateWithPrograms),
            true
        )
    );
    let mut clean = chain(&sha, "{}");
    opened(&mut clean, "standing_env", "HOME");
    opened(&mut clean, "permits_json", &launches);
    assert_eq!(
        offer(&clean, false).0,
        AgentsOffer::NotOffered(AgentsWithheld::Unconfined)
    );
    assert_eq!(
        offer(&clean, true),
        (AgentsOffer::Offered(vec!["HOME".to_owned()]), true)
    );
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

/// A tool grant that may reach an MCP server says that what the server does may change.
#[test]
fn a_tool_server_grant_says_what_it_does_may_change() {
    let (dir, sha, _) = traces("servers");
    let mut legs = chain(&sha, "{}");
    let servers = permits_json(|p| p.tools = Some(vec!["mcp:files/*".to_owned()]));
    opened(&mut legs, "permits_json", &servers);
    let (_, card) = prepare(&ask(&legs, &dir)).expect("granted");
    assert!(card.programs);
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}
