// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Standing consent records on values: the effect level table, the limits of a grant, the
//! keyed world hash, and the two copies.

use std::path::PathBuf;

use nika_cap::{ExecPermit, FsPermits, NetPermits, Permits};
use nika_runtime::guard_ledger::GuardHome;
use serde_json::json;

use super::*;

const DAY_MS: u64 = 24 * 60 * 60 * 1000;
const KEY: [u8; 32] = [9; 32];

fn permits(f: impl FnOnce(&mut Permits)) -> Permits {
    let mut permits = Permits::new();
    f(&mut permits);
    permits
}

fn writes(globs: &[&str]) -> Permits {
    permits(|p| {
        p.fs = Some(FsPermits::new(
            vec!["./data/**".to_owned()],
            globs.iter().map(|&g| g.to_owned()).collect(),
        ));
    })
}

#[test]
fn the_effect_level_is_the_highest_the_permits_reach() {
    use EffectLevel::*;
    assert_eq!(
        effect_level(None, false),
        None,
        "no `permits:` block, no record"
    );
    assert_eq!(effect_level(Some(&writes(&[])), false), Some(ReadsOnly));
    assert_eq!(
        effect_level(Some(&writes(&["./out/**"])), false),
        Some(WritesInside)
    );
    for outside in [
        "/tmp/**",
        "~/notes/*",
        "$HOME/notes/**",
        "${HOME}/x",
        "../sibling/**",
        "out/../../up",
    ] {
        assert_eq!(
            effect_level(Some(&writes(&[outside])), false),
            Some(WritesOutside),
            "{outside}"
        );
    }
    assert_eq!(
        effect_level(Some(&writes(&["out/../in/**"])), false),
        Some(WritesInside)
    );
    let net = permits(|p| p.net = Some(NetPermits::new(vec!["api.example.com".to_owned()])));
    assert_eq!(effect_level(Some(&net), false), Some(SendsOut));
    for tools in [
        vec!["mcp:s/t"],
        vec!["*:*/*"],
        vec!["m*:*/*"],
        vec!["*:mail/send"],
        vec!["**/*"],
        vec!["*"],
        vec!["nika:fetch"],
        vec!["nika:*"],
    ] {
        let tools = permits(|p| p.tools = Some(tools.iter().map(|&t| t.to_owned()).collect()));
        assert_eq!(
            effect_level(Some(&tools), false),
            Some(SendsOut),
            "{tools:?}"
        );
    }
    let local = permits(|p| p.tools = Some(vec!["nika:read".to_owned(), "nika:jq".to_owned()]));
    assert_eq!(effect_level(Some(&local), false), Some(ReadsOnly));
    // A `*` stops at the namespace colon: `mcp*` admits no tool id, so it sends nothing.
    let no_tool = permits(|p| p.tools = Some(vec!["mcp*".to_owned(), "!mcp:s/t".to_owned()]));
    assert_eq!(effect_level(Some(&no_tool), false), Some(ReadsOnly));
    for exec in [
        ExecPermit::Any,
        ExecPermit::Programs(vec!["git".to_owned()]),
    ] {
        let exec = permits(|p| p.exec = Some(exec));
        assert_eq!(effect_level(Some(&exec), false), Some(LaunchesPrograms));
    }
    let no_exec = permits(|p| p.exec = Some(ExecPermit::No));
    assert_eq!(effect_level(Some(&no_exec), false), Some(ReadsOnly));
    assert_eq!(
        effect_level(Some(&no_exec), true),
        Some(LaunchesPrograms),
        "an agent seat"
    );
}

fn grant(level: Option<EffectLevel>, ceiling: Option<f64>) -> Grant {
    Grant::new("op", ("flows/report.nika", "approve"), "shown", "world")
        .with_state_paths(vec!["out/state.json".to_owned()])
        .with_effect_level(level)
        .with_ceiling(ceiling)
}

#[test]
fn a_grant_keeps_its_limits() {
    let now = 1_000;
    let level = Some(EffectLevel::WritesInside);
    let record = grant(level, Some(0.5))
        .record(now, Expiry::Default)
        .unwrap();
    assert_eq!(record.expires_at_ms, Some(now + 31 * DAY_MS));
    assert_eq!(record.left_seconds(now), Some(31 * 24 * 60 * 60));
    assert!(
        record
            .not_covered
            .iter()
            .any(|n| n.ends_with("out/state.json"))
    );
    assert!(record.not_covered.iter().any(|n| n == "secret values"));
    let kept = grant(level, Some(0.5)).record(now, Expiry::Never).unwrap();
    assert_eq!(
        kept.expires_at_ms, None,
        "below writes outside, a person may remove it"
    );
    assert_eq!(
        grant(None, Some(0.5)).record(now, Expiry::Default),
        Err(RecordRefused::NoPermits)
    );
    for ceiling in [None, Some(0.0), Some(f64::INFINITY), Some(f64::NAN)] {
        assert_eq!(
            grant(level, ceiling).record(now, Expiry::Default),
            Err(RecordRefused::NoCeiling),
            "{ceiling:?}"
        );
    }
    for high in [
        EffectLevel::WritesOutside,
        EffectLevel::SendsOut,
        EffectLevel::LaunchesPrograms,
    ] {
        let refused = |expiry| grant(Some(high), Some(1.0)).record(now, expiry);
        assert!(
            matches!(refused(Expiry::Never), Err(RecordRefused::Expiry(_))),
            "{high:?}"
        );
        assert!(matches!(
            refused(Expiry::In(32 * DAY_MS)),
            Err(RecordRefused::Expiry(_))
        ));
        let longest = refused(Expiry::In(31 * DAY_MS)).unwrap();
        assert_eq!(longest.expires_at_ms, Some(now + 31 * DAY_MS));
    }
    assert!(matches!(
        grant(level, Some(1.0)).record(now, Expiry::In(0)),
        Err(RecordRefused::Expiry(_))
    ));
    let record = grant(level, Some(1.0))
        .record(now, Expiry::In(5_000))
        .unwrap();
    assert!(!record.expired(now + 4_999) && record.expired(now + 5_000));
}

#[test]
fn the_world_hash_binds_every_part_and_keys_every_value() {
    let base = WorldParts::new("snapshot")
        .with_input("subject", json!("alpha"))
        .with_model("draft", "openai/gpt-5-mini", "https://api.openai.com/v1")
        .with_project_file(b"name: p\n".to_vec());
    let digest = base.static_digest(&KEY);
    assert_eq!(
        digest,
        base.clone().static_digest(&KEY),
        "one world, one digest"
    );
    let changed = [
        WorldParts::new("snapshot2"),
        base.clone().with_input("subject", json!("beta")),
        base.clone()
            .with_model("draft", "openai/gpt-5-mini", "https://proxy.example/v1"),
        base.clone().with_project_file(b"name: q\n".to_vec()),
    ];
    for other in &changed {
        assert_ne!(other.static_digest(&KEY), digest, "{other:?}");
    }
    assert_ne!(
        base.static_digest(&[8; 32]),
        digest,
        "another key, another digest"
    );
    let hash = world_hash(&KEY, &digest, "inventory");
    assert_eq!(hash, world_hash(&KEY, &digest, "inventory"));
    assert_ne!(
        world_hash(&KEY, &digest, "inventory2"),
        hash,
        "another inventory"
    );
    assert_ne!(
        world_hash(&KEY, "other", "inventory"),
        hash,
        "other static members"
    );
    assert_ne!(
        world_hash(&[8; 32], &digest, "inventory"),
        hash,
        "another key"
    );
    // A value never shows: neither the input's text nor the project file's.
    assert!(!digest.contains("alpha") && !hash.contains("alpha"));
    // One value, one spelling: key order never changes the digest.
    let one = WorldParts::new("s").with_input("o", json!({"a": 1, "b": [1, {"c": 2, "d": 3}]}));
    let two = WorldParts::new("s").with_input("o", json!({"b": [1, {"d": 3, "c": 2}], "a": 1}));
    assert_eq!(one.static_digest(&KEY), two.static_digest(&KEY));
    // A keyed checksum depends on the key and the checksum.
    assert_ne!(
        keyed_checksum(&KEY, &[1; 32]),
        keyed_checksum(&KEY, &[2; 32])
    );
    assert_ne!(
        keyed_checksum(&KEY, &[1; 32]),
        keyed_checksum(&[8; 32], &[1; 32])
    );
}

/// The environment digest names each value and keys it: a changed, emptied or removed value, a
/// renamed one or another key gives another digest, and no value shows in it.
#[test]
fn the_environment_digest_binds_each_named_value_and_keys_it() {
    let env = |pairs: &[(&str, Option<&str>)]| -> Vec<(String, Option<Vec<u8>>)> {
        (pairs.iter())
            .map(|(name, value)| ((*name).to_owned(), value.map(|v| v.as_bytes().to_vec())))
            .collect()
    };
    let base = env(&[("HOME", Some("/home/a")), ("NIKA_HOOK", Some("secret-a"))]);
    let digest = env_digest(&KEY, &base);
    assert_eq!(digest.len(), 64);
    assert_eq!(
        digest,
        env_digest(&KEY, &base),
        "one environment, one digest"
    );
    for other in [
        env(&[("HOME", Some("/home/a")), ("NIKA_HOOK", Some("secret-b"))]),
        env(&[("HOME", Some("/home/a")), ("NIKA_HOOK", Some(""))]),
        env(&[("HOME", Some("/home/a")), ("NIKA_HOOK", None)]),
        env(&[("HOME", Some("/home/a")), ("NIKA_HOOX", Some("secret-a"))]),
        env(&[("HOME", Some("/home/a"))]),
    ] {
        assert_ne!(env_digest(&KEY, &other), digest, "{other:?}");
    }
    assert_ne!(env_digest(&[8; 32], &base), digest, "another key");
    let empty = env(&[("NIKA_HOOK", Some(""))]);
    let absent = env(&[("NIKA_HOOK", None)]);
    assert_ne!(env_digest(&KEY, &empty), env_digest(&KEY, &absent));
    assert!(!digest.contains("secret") && !digest.contains("home"));
}

/// A home and a project under the temp dir, at their canonical places.
fn scratch(name: &str) -> (PathBuf, PathBuf) {
    let base = std::env::temp_dir().join(format!("nika-consent-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("home")).unwrap();
    std::fs::create_dir_all(base.join("project")).unwrap();
    let base = base.canonicalize().unwrap();
    (base.join("home"), base.join("project"))
}

fn record(step: &str, now: u64) -> StandingRecord {
    let mut grant = grant(Some(EffectLevel::WritesInside), Some(1.0));
    grant.step = step.to_owned();
    grant.record(now, Expiry::Default).unwrap()
}

#[test]
fn a_record_applies_only_where_both_copies_agree() {
    let (home, project) = scratch("agree");
    let stores = StandingStores::open(&project, &GuardHome::at(&home).unwrap()).unwrap();
    let now = 1_000;
    let id = stores.grant(record("approve", now)).unwrap();
    let gate = ("flows/report.nika", "approve", "shown");
    let (found, applied) = stores
        .applying(gate, "op", now)
        .unwrap()
        .expect("both copies agree");
    assert_eq!(found, id);
    assert_eq!(applied.step, "approve");
    assert_eq!(
        stores
            .applying(("flows/report.nika", "approve", "other"), "op", now)
            .unwrap(),
        None
    );
    assert_eq!(
        stores
            .applying(("flows/other.nika", "approve", "shown"), "op", now)
            .unwrap(),
        None
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let copy = project.join(format!(".nika/standing-consents/{id}.json"));
        let mode = std::fs::metadata(&copy).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    // A copy that differs in any field: the record does not apply.
    let copy = project.join(format!(".nika/standing-consents/{id}.json"));
    let text = std::fs::read_to_string(&copy).unwrap();
    std::fs::write(
        &copy,
        text.replace("\"ceiling_usd\": 1.0", "\"ceiling_usd\": 9.0"),
    )
    .unwrap();
    assert_eq!(stores.applying(gate, "op", now).unwrap(), None);
    assert_eq!(stores.list(now).unwrap()[0].2, Standing::CopiesDiffer);
    std::fs::remove_file(&copy).unwrap();
    assert_eq!(
        stores.list(now).unwrap()[0].2,
        Standing::CopiesDiffer,
        "a copy missing"
    );
    let _ = std::fs::remove_dir_all(home.parent().unwrap());
}

#[test]
fn a_revoked_or_expired_record_never_applies_and_a_new_grant_replaces() {
    let (home, project) = scratch("revoke");
    let stores = StandingStores::open(&project, &GuardHome::at(&home).unwrap()).unwrap();
    let now = 1_000;
    let gate = ("flows/report.nika", "approve", "shown");
    let first = stores.grant(record("approve", now)).unwrap();
    assert!(
        stores
            .applying(gate, "op", now + 31 * DAY_MS)
            .unwrap()
            .is_none(),
        "expired"
    );
    assert_eq!(
        stores.list(now + 31 * DAY_MS).unwrap()[0].2,
        Standing::Expired
    );
    let second = stores.grant(record("approve", now + 1)).unwrap();
    assert_ne!(first, second);
    let listed = stores.list(now + 2).unwrap();
    assert_eq!(
        listed.len(),
        1,
        "the replaced record's body is pruned, its digest revoked"
    );
    assert_eq!(
        (listed[0].0.as_str(), listed[0].2),
        (second.as_str(), Standing::Live)
    );
    assert!(
        !stores.revoke(&first).unwrap(),
        "already revoked by the replacement"
    );
    assert!(
        !project
            .join(format!(".nika/standing-consents/{first}.json"))
            .exists()
    );
    assert!(stores.revoke(&second).unwrap());
    assert!(!stores.revoke(&second).unwrap(), "already revoked");
    assert!(!stores.revoke("unknown").unwrap());
    assert_eq!(stores.applying(gate, "op", now + 2).unwrap(), None);
    // Another step keeps its own record.
    let other = stores.grant(record("ship", now)).unwrap();
    let found = stores
        .applying(("flows/report.nika", "ship", "shown"), "op", now)
        .unwrap();
    assert_eq!(found.map(|(id, _)| id), Some(other));
    let _ = std::fs::remove_dir_all(home.parent().unwrap());
}

#[test]
fn the_hit_names_the_record_and_its_time_left() {
    let now = 1_000;
    let record = record("approve", now);
    let id = record.id();
    let hit = hit(&id, &record, now + 1_000);
    assert_eq!(hit.record, id);
    assert_eq!(hit.world_hash, "world");
    assert_eq!(hit.expires_in_seconds, Some(31 * 24 * 60 * 60 - 1));
    assert_eq!(hit.effect_level, "writes_inside");
}

/// A clock set back revives nothing: a record granted later than it says never applies, and
/// once a run read a later time, an earlier one is not believed until a person grants again.
#[test]
fn a_clock_set_back_revives_no_record() {
    let (home, project) = scratch("clock");
    let stores = StandingStores::open(&project, &GuardHome::at(&home).unwrap()).unwrap();
    let granted = 40 * DAY_MS;
    let kept = record("approve", granted);
    let expired = kept.expires_at_ms.unwrap() + 1;
    stores.grant(kept).unwrap();
    let state = |now| stores.list(now).unwrap()[0].2;
    assert_eq!(state(granted), Standing::Live);
    assert_eq!(state(granted - DAY_MS), Standing::AheadOfClock);
    assert_eq!(state(0), Standing::AheadOfClock);
    assert!(stores.clock_holds(granted + 1).unwrap());
    assert!(stores.clock_holds(granted).unwrap(), "within the skew");
    assert!(stores.clock_holds(expired).unwrap());
    assert!(!stores.clock_holds(granted + DAY_MS).unwrap(), "set back");
    stores.grant(record("later", granted + DAY_MS)).unwrap();
    assert!(
        stores.clock_holds(granted + DAY_MS).unwrap(),
        "a person granted at that time"
    );
    let left: Vec<String> = (stores.list(granted + DAY_MS).unwrap().into_iter())
        .map(|(_, record, _)| record.step)
        .collect();
    assert_eq!(left, ["later"], "what had expired stays expired");
    let _ = std::fs::remove_dir_all(home.parent().unwrap());
}

#[test]
fn a_record_binds_its_operator() {
    let (home, project) = scratch("operator");
    let stores = StandingStores::open(&project, &GuardHome::at(&home).unwrap()).unwrap();
    let now = 1_000;
    let gate = ("flows/report.nika", "approve", "shown");
    let mine = stores.grant(record("approve", now)).unwrap();
    assert!(
        stores
            .applying(gate, "someone-else", now)
            .unwrap()
            .is_none()
    );
    let mut theirs = grant(Some(EffectLevel::WritesInside), Some(1.0));
    theirs.operator = "someone-else".to_owned();
    let theirs = stores
        .grant(theirs.record(now, Expiry::Default).unwrap())
        .unwrap();
    let found = |operator| {
        stores
            .applying(gate, operator, now)
            .unwrap()
            .map(|(id, _)| id)
    };
    assert_eq!(
        found("op"),
        Some(mine),
        "another operator's grant replaces nothing of mine"
    );
    assert_eq!(found("someone-else"), Some(theirs));
    let _ = std::fs::remove_dir_all(home.parent().unwrap());
}

#[test]
fn a_copy_with_a_field_this_engine_does_not_read_is_no_copy() {
    let record = record("approve", 1_000);
    let mut value = serde_json::to_value(&record).unwrap();
    value["limit"] = json!("a field a later engine adds");
    let refused = serde_json::from_value::<StandingRecord>(value).unwrap_err();
    assert!(refused.to_string().contains("limit"), "{refused}");
    let mut later = record.clone();
    later.record_format = RECORD_FORMAT + 1;
    let (home, project) = scratch("format");
    let stores = StandingStores::open(&project, &GuardHome::at(&home).unwrap()).unwrap();
    stores.grant(later).unwrap();
    assert_eq!(stores.list(1_000).unwrap()[0].2, Standing::UnknownFormat);
    let gate = ("flows/report.nika", "approve", "shown");
    assert!(stores.applying(gate, "op", 1_000).unwrap().is_none());
    let _ = std::fs::remove_dir_all(home.parent().unwrap());
}

#[test]
fn the_same_record_granted_again_stands_and_a_revoked_one_is_refused() {
    let (home, project) = scratch("again");
    let stores = StandingStores::open(&project, &GuardHome::at(&home).unwrap()).unwrap();
    let now = 1_000;
    let gate = ("flows/report.nika", "approve", "shown");
    let id = stores.grant(record("approve", now)).unwrap();
    assert_eq!(
        stores.grant(record("approve", now)).unwrap(),
        id,
        "the same bytes stand"
    );
    let found = stores
        .applying(gate, "op", now)
        .unwrap()
        .map(|(found, _)| found);
    assert_eq!(found, Some(id.clone()));
    assert!(stores.revoke(&id).unwrap());
    assert_eq!(
        stores.grant(record("approve", now)),
        Err(StoreError::Revoked(id)),
        "a revoked record never comes back"
    );
    let _ = std::fs::remove_dir_all(home.parent().unwrap());
}

/// A guard folder another user may write in is refused before any record is read from it.
#[cfg(unix)]
#[test]
fn a_shared_guard_folder_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let (home, project) = scratch("shared");
    let guard = GuardHome::at(&home).unwrap();
    let folder = guard.open(&project).unwrap();
    std::fs::set_permissions(folder.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(
        StandingStores::open(&project, &guard),
        Err(StoreError::Guard(_))
    ));
    let _ = std::fs::remove_dir_all(home.parent().unwrap());
}

/// A grant prunes the records that have expired, and their project copies go with them.
#[test]
fn a_grant_prunes_an_expired_record_and_its_copy() {
    let (home, project) = scratch("prune");
    let stores = StandingStores::open(&project, &GuardHome::at(&home).unwrap()).unwrap();
    let old = stores.grant(record("approve", 1_000)).unwrap();
    let copy = project.join(format!(".nika/standing-consents/{old}.json"));
    assert!(copy.exists());
    let later = 1_000 + 32 * DAY_MS;
    stores.grant(record("ship", later)).unwrap();
    assert!(!copy.exists(), "the expired record's copy is removed");
    let listed: Vec<String> = stores
        .list(later)
        .unwrap()
        .into_iter()
        .map(|(id, _, _)| id)
        .collect();
    assert!(!listed.contains(&old), "its body is pruned");
    let _ = std::fs::remove_dir_all(home.parent().unwrap());
}

/// An operator copy with a key this engine does not read is refused, and left as it was: no
/// grant or revocation writes over what it could not read.
#[test]
fn an_operator_copy_with_an_unknown_key_is_refused_and_kept() {
    let (home, project) = scratch("unknown-key");
    let guard = GuardHome::at(&home).unwrap();
    let stores = StandingStores::open(&project, &guard).unwrap();
    stores.grant(record("approve", 1_000)).unwrap();
    let path = guard.open(&project).unwrap().path().join("standing.json");
    let text = std::fs::read_to_string(&path).unwrap();
    let edited = text.replacen("\"records\"", "\"revocations_v2\": [],\n  \"records\"", 1);
    std::fs::write(&path, &edited).unwrap();
    assert!(matches!(stores.list(1_000), Err(StoreError::Guard(_))));
    assert!(matches!(
        stores.grant(record("ship", 1_000)),
        Err(StoreError::Guard(_))
    ));
    assert!(matches!(stores.revoke("any"), Err(StoreError::Guard(_))));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        edited,
        "left as it was"
    );
    let _ = std::fs::remove_dir_all(home.parent().unwrap());
}

/// The workflow path a record names: lexical, `/`-joined, under the root only.
#[test]
fn a_workflow_is_named_by_its_path_from_the_root() {
    use std::os::unix::ffi::OsStrExt as _;
    let root = std::path::Path::new("/project");
    let named = |file: &str| workflow_path(root, std::path::Path::new(file));
    for spelled in [
        "sub/wf.nika",
        "./sub/./wf.nika",
        "/project/sub/wf.nika",
        "sub//wf.nika",
        "sub/wf.nika/",
    ] {
        assert_eq!(named(spelled).as_deref(), Ok("sub/wf.nika"), "{spelled:?}");
    }
    for outside in [
        "../wf.nika",
        "sub/../wf.nika",
        "/elsewhere/wf.nika",
        "/private/project/sub/wf.nika",
        ".",
        "",
    ] {
        assert_eq!(named(outside), Err("workflow_outside"), "{outside:?}");
    }
    let odd = std::ffi::OsStr::from_bytes(b"sub/\xffwf.nika");
    assert_eq!(
        workflow_path(root, std::path::Path::new(odd)),
        Err("workflow_name")
    );
}

#[test]
fn a_record_with_no_proof_and_no_agents_keeps_the_bytes_and_digest_it_had() {
    let record = record("approve", 1_000);
    let bytes = serde_json::to_vec(&record).unwrap();
    let text = String::from_utf8(bytes.clone()).unwrap();
    assert!(
        !text.contains("\"proof\"") && !text.contains("\"agents\""),
        "{text}"
    );
    assert!(text.ends_with(r#""expires_at_ms":2678401000}"#), "{text}");
    let read: StandingRecord = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(serde_json::to_vec(&read).unwrap(), bytes);
    assert_eq!(
        read.id(),
        format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(&bytes))
    );
    assert!(read.proof_known());
    assert_eq!(read.agent_runs(), None);
}

#[test]
fn a_record_that_admits_agents_carries_its_runs_and_environment() {
    let agents = Agents::new(20, vec!["HOME".to_owned(), "HOOK_URL".to_owned()], "abc");
    let record = grant(Some(EffectLevel::SendsOut), Some(0.5))
        .with_agents(Some(agents.clone()))
        .record(1_000, Expiry::Default)
        .unwrap();
    assert_eq!(record.agents, Some(agents));
    assert_eq!(record.agent_runs(), Some(20));
    let text = serde_json::to_string(&record).unwrap();
    assert!(
        text.ends_with(r#""agents":{"runs":20,"env":["HOME","HOOK_URL"],"env_digest":"abc"}}"#),
        "{text}"
    );
}

#[test]
fn a_record_admits_agents_for_one_to_a_hundred_runs_and_a_bound_environment() {
    let with = |runs: u32, digest: &str| {
        grant(Some(EffectLevel::SendsOut), Some(0.5))
            .with_agents(Some(Agents::new(runs, vec!["HOME".to_owned()], digest)))
            .record(1_000, Expiry::Default)
    };
    for runs in [1, MOST_AGENT_RUNS] {
        assert!(with(runs, "abc").is_ok(), "{runs}");
    }
    for runs in [0, MOST_AGENT_RUNS + 1] {
        assert!(
            matches!(with(runs, "abc"), Err(RecordRefused::Agents(_))),
            "{runs}"
        );
    }
    assert!(matches!(with(20, ""), Err(RecordRefused::Agents(_))));
}

#[test]
fn a_record_with_an_unknown_proof_applies_nowhere_and_the_others_still_do() {
    let (home, project) = scratch("proof");
    let stores = StandingStores::open(&project, &GuardHome::at(&home).unwrap()).unwrap();
    let mut clicked = record("approve", 1_000);
    clicked.proof = Some("click".to_owned());
    let mut terminal = record("publish", 1_000);
    terminal.proof = Some(PROOF_TERMINAL.to_owned());
    stores.grant(clicked).unwrap();
    stores.grant(terminal).unwrap();
    let states: Vec<Standing> = (stores.list(1_000).unwrap().into_iter())
        .map(|(_, _, standing)| standing)
        .collect();
    assert_eq!(states, vec![Standing::UnknownProof, Standing::Live]);
    let approve = ("flows/report.nika", "approve", "shown");
    let publish = ("flows/report.nika", "publish", "shown");
    assert!(stores.applying(approve, "op", 1_000).unwrap().is_none());
    assert!(stores.applying(publish, "op", 1_000).unwrap().is_some());
    let _ = std::fs::remove_dir_all(home.parent().unwrap());
}

#[test]
fn a_count_holds_its_limit_in_any_twenty_four_hours() {
    let (home, project) = scratch("count");
    let stores = StandingStores::open(&project, &GuardHome::at(&home).unwrap()).unwrap();
    let t = 10_000;
    let id = stores.grant(record("approve", t)).unwrap();
    let enter = |at: u64| stores.enter_count(&id, 2, at, || true).unwrap();
    assert_eq!(enter(t), Count::Entered(1));
    assert_eq!(enter(t + 1_000), Count::Entered(2));
    assert_eq!(enter(t + 2_000), Count::Full(2));
    assert_eq!(enter(t + DAY_MS - 1), Count::Full(2));
    assert_eq!(stores.counted(&id, t + DAY_MS - 1).unwrap(), 2);
    // The first run leaves the count twenty-four hours after it entered it.
    assert_eq!(enter(t + DAY_MS), Count::Entered(2));
    assert_eq!(stores.counted(&id, t + DAY_MS).unwrap(), 2);
    let _ = std::fs::remove_dir_all(home.parent().unwrap());
}

#[test]
fn a_gate_that_does_not_pass_is_not_counted_and_a_revoked_record_counts_nothing() {
    let (home, project) = scratch("count-pass");
    let stores = StandingStores::open(&project, &GuardHome::at(&home).unwrap()).unwrap();
    let id = stores.grant(record("approve", 1_000)).unwrap();
    assert_eq!(
        stores.enter_count(&id, 2, 1_000, || false).unwrap(),
        Count::NotPassed
    );
    assert_eq!(stores.counted(&id, 1_000).unwrap(), 0);
    assert!(stores.revoke(&id).unwrap());
    let mut passed = false;
    let gone = stores.enter_count(&id, 2, 1_000, || {
        passed = true;
        true
    });
    assert_eq!(gone.unwrap(), Count::Gone);
    assert!(!passed, "a revoked record never lets its gate pass");
    let _ = std::fs::remove_dir_all(home.parent().unwrap());
}

#[test]
fn the_count_lives_only_in_the_operators_copy() {
    let (home, project) = scratch("count-copy");
    let stores = StandingStores::open(&project, &GuardHome::at(&home).unwrap()).unwrap();
    let id = stores.grant(record("approve", 1_000)).unwrap();
    let copies = project.join(".nika").join("standing-consents");
    let before: Vec<Vec<u8>> = (std::fs::read_dir(&copies).unwrap())
        .map(|entry| std::fs::read(entry.unwrap().path()).unwrap())
        .collect();
    assert_eq!(
        stores.enter_count(&id, 3, 1_000, || true).unwrap(),
        Count::Entered(1)
    );
    let after: Vec<Vec<u8>> = (std::fs::read_dir(&copies).unwrap())
        .map(|entry| std::fs::read(entry.unwrap().path()).unwrap())
        .collect();
    assert_eq!(before, after, "the project's copy never carries the count");
    assert_eq!(stores.list(1_000).unwrap()[0].2, Standing::Live);
    let gate = ("flows/report.nika", "approve", "shown");
    assert!(stores.applying(gate, "op", 1_000).unwrap().is_some());
    let _ = std::fs::remove_dir_all(home.parent().unwrap());
}

#[test]
fn two_runs_judged_at_once_never_both_take_the_last_place() {
    let (home, project) = scratch("count-race");
    let opened = || StandingStores::open(&project, &GuardHome::at(&home).unwrap()).unwrap();
    let id = opened().grant(record("approve", 1_000)).unwrap();
    let counts: Vec<Count> = std::thread::scope(|scope| {
        let runs: Vec<_> = (0..2)
            .map(|_| {
                let (stores, id) = (opened(), id.clone());
                scope.spawn(move || stores.enter_count(&id, 1, 1_000, || true).unwrap())
            })
            .collect();
        runs.into_iter().map(|run| run.join().unwrap()).collect()
    });
    assert!(counts.contains(&Count::Entered(1)), "{counts:?}");
    assert!(counts.contains(&Count::Full(1)), "{counts:?}");
    let _ = std::fs::remove_dir_all(home.parent().unwrap());
}
