// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The candidate's own state folder (spec 10 « The state folder »): `./.nika/state/<name>/`, the
//! name its `nika:` key declares. `nika check` proposes that folder when a workflow remembers
//! something between runs, so no compile law reads a path in it as invented, unauthorized or out
//! of scope: the person never spells it, and only the workflow's own name opens it. What the
//! folder admits stays the check's to judge (NIKA-AUTH-013); every other path under
//! `.nika/state` stays refused here, as it was.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use nika_compile_fidelity::fidelity::resolution::{
    Resolution, ResolutionKind, ResolutionRole, admitted,
};
use nika_compile_fidelity::fidelity::{Diagnostic, laws};
use nika_compile_fidelity::sketch::{Sketch, structural_laws};
use nika_compile_reader::plan::{Effect, EffectPolicy, EffectVerb, Plan};
use serde_json::{Value, json};

const REQUEST: &str = "Each time I run this, tell me which releases of tokio-rs/tokio came out since the last time, in ./out/releases.md.";
const OWN: &str = "./.nika/state/new-releases/seen.json";

/// What is not the own state folder of `new-releases`, each for one reason.
const FOREIGN: [&str; 9] = [
    // Another workflow's folder, and one whose name only starts alike.
    "./.nika/state/other-report/seen.json",
    "./.nika/state/new-releases-2/seen.json",
    // Another letter case.
    "./.nika/state/New-Releases/seen.json",
    "./.NIKA/state/new-releases/seen.json",
    // Every folder at once, and the folder of the folders.
    "./.nika/state/**",
    "./.nika/state/seen.json",
    // A path that leaves the folder, and one that is written around it.
    "./.nika/state/new-releases/../other-report/seen.json",
    "./.nika/./state/new-releases/seen.json",
    // A state folder that is not the project's.
    "./sub/.nika/state/new-releases/seen.json",
];

/// A workflow named `name` that reads its memory at `memory`, writes the report the request
/// states, then keeps its memory at `memory`.
fn remembering(name: &str, memory: &str) -> Value {
    json!({"nika": name,
        "permits": {"tools": ["nika:read", "nika:write"],
            "fs": {"read": [memory], "write": [memory, "./out/releases.md"]}},
        "tasks": {
            "recall": {"invoke": {"tool": "nika:read", "args": {"path": memory}}},
            "report": {"invoke": {"tool": "nika:write",
                "args": {"path": "./out/releases.md", "content": "x"}}},
            "remember": {"invoke": {"tool": "nika:write",
                "args": {"path": memory, "content": "x", "overwrite": true}}}}})
}

fn judged(intent: &str, plan: &Plan, doc: &Value) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    laws(intent, plan, doc, &[], &[], &[], &mut out);
    out
}

/// The path `nika check` proposes is no invention, written with or without its leading `./`, as
/// one file or as the folder's glob, in an argument or behind a constant.
#[test]
fn a_path_in_the_candidates_own_state_folder_is_no_invention() {
    let plan = Plan::default();
    for memory in [
        OWN,
        ".nika/state/new-releases/seen.json",
        "./.nika/state/new-releases/**",
        "./.nika/state/new-releases/by-repo/tokio.json",
    ] {
        let found = judged(REQUEST, &plan, &remembering("new-releases", memory));
        assert_eq!(found, [], "{memory}");
    }
    let mut bound = remembering("new-releases", "${{ const.memory }}");
    bound["const"] = json!({"memory": OWN});
    bound["permits"]["fs"] = json!({"read": [OWN], "write": [OWN, "./out/releases.md"]});
    assert_eq!(judged(REQUEST, &plan, &bound), []);
}

/// Only the own folder: every other path of `.nika/state`, and the own path under a document of
/// another name or of none, stays an invented literal, each named.
#[test]
fn every_other_state_path_is_still_invented() {
    let plan = Plan::default();
    let invented = |doc: &Value, path: &str| {
        let found = judged(REQUEST, &plan, doc);
        let named = format!("INVENTED LITERAL: `{path}` is not in the request.");
        assert!(
            !found.is_empty() && found.iter().all(|d| d.message.starts_with(&named)),
            "{path}: {found:#?}"
        );
    };
    for path in FOREIGN {
        invented(&remembering("new-releases", path), path);
    }
    invented(&remembering("other-report", OWN), OWN);
    let mut nameless = remembering("new-releases", OWN);
    nameless.as_object_mut().unwrap().remove("nika");
    invented(&nameless, OWN);
}

/// A memory is not the file a person asked for: a request that asks to write into a file it does
/// not name is still owed that file when the candidate writes its own memory alone.
#[test]
fn a_memory_never_stands_for_the_file_the_request_asks_for() {
    let intent = "Tell me which releases came out since the last time, in a file.";
    let mut plan = Plan::default();
    (plan.effects).push(Effect::new(
        EffectVerb::Write,
        "",
        "in a file",
        EffectPolicy::Automatic,
    ));
    let doc = json!({"nika": "new-releases",
        "permits": {"tools": ["nika:write"], "fs": {"write": [OWN]}},
        "tasks": {"remember": {"invoke": {"tool": "nika:write",
            "args": {"path": OWN, "content": "x", "overwrite": true}}}}});
    let found = judged(intent, &plan, &doc);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].kind, "destination", "{found:#?}");
}

fn selected(value: &str, kind: ResolutionKind, role: ResolutionRole) -> Resolution {
    Resolution::new(value, kind, role).with_excerpt("came out since the last time")
}

/// The author states the path as a selection, as the invented literal's own remedy asks: the
/// workflow's name is what opens its folder, so no role and no citation is judged. The Session
/// that keeps it states it `retained`.
#[test]
fn a_selection_of_the_own_state_folder_is_admitted_whatever_its_role() {
    let doc = remembering("new-releases", OWN);
    let refused = |doc: &Value, authored: &[Resolution], host: &[Resolution]| {
        let mut out = Vec::new();
        let covered = admitted(REQUEST, doc, (authored, host), None, &mut out);
        let messages: Vec<String> = out.into_iter().map(|d| d.message).collect();
        (covered, messages)
    };
    for role in [
        ResolutionRole::OutputPath,
        ResolutionRole::ReadSource,
        ResolutionRole::Value,
    ] {
        let row = selected(OWN, ResolutionKind::Derived, role);
        let (covered, messages) = refused(&doc, std::slice::from_ref(&row), &[]);
        assert_eq!(messages, Vec::<String>::new(), "{row:?}");
        assert_eq!(covered, [OWN]);
    }
    let kept = Resolution::new(OWN, ResolutionKind::Retained, ResolutionRole::OutputPath);
    let (covered, messages) = refused(&doc, &[], std::slice::from_ref(&kept));
    assert_eq!((covered, messages), (vec![OWN.to_owned()], Vec::new()));
    // An author never states the two kinds that are the Session's, on this path no more than on
    // any other.
    let (covered, messages) = refused(&doc, std::slice::from_ref(&kept), &[]);
    assert_eq!(covered, Vec::<String>::new());
    assert!(
        messages[0].starts_with("UNAUTHORIZED SELECTION"),
        "{messages:?}"
    );
    // Every other path of `.nika/state` stays out of scope.
    for path in FOREIGN {
        let row = selected(path, ResolutionKind::Derived, ResolutionRole::OutputPath);
        let doc = remembering("new-releases", path);
        let (covered, messages) = refused(&doc, std::slice::from_ref(&row), &[]);
        assert_eq!(covered, Vec::<String>::new(), "{path}");
        assert!(
            messages[0].starts_with("OUT OF SCOPE"),
            "{path}: {messages:?}"
        );
    }
}

/// The sketch door reads the same folder by the sketch's name: a task reads and writes there, and
/// no host is ever named by it.
#[test]
fn a_sketch_reaches_its_own_state_folder_and_no_other() {
    let sketch = |memory: &str, hosts: &Value| {
        Sketch::from_json(&json!({"name": "new-releases", "tasks": [
            {"id": "recall", "verb": "invoke", "tool": "nika:read", "reads": [memory],
             "hosts": hosts, "purpose": "what was seen last time"},
            {"id": "remember", "verb": "invoke", "tool": "nika:write", "writes": [memory],
             "with": [{"name": "seen", "from": "recall"}], "purpose": "what is seen now"}]}))
        .unwrap()
    };
    let none = json!([]);
    assert_eq!(
        structural_laws(&sketch(OWN, &none), REQUEST, &[]),
        Vec::<String>::new()
    );
    for path in FOREIGN {
        let found = structural_laws(&sketch(path, &none), REQUEST, &[]);
        assert_eq!(found.len(), 2, "{path}: {found:?}");
        let named = format!("the path `{path}`, which the request never states");
        assert!(
            found.iter().all(|m| m.contains(&named)),
            "{path}: {found:?}"
        );
    }
    let found = structural_laws(&sketch(OWN, &json!([OWN])), REQUEST, &[]);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("reaches the host"), "{found:?}");
}
