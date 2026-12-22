// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Spec 10 §The state folder, on the check door (#2588): in a workflow that names its state
//! folder the run refuses an `infer:` on an agent application's seat before the seat starts
//! (`NIKA-AUTH-013`), and `check` said `run ready ✔`. Both now ask one function, so what check
//! says of a seat is what the run does with it, on every seat of the registry.
//!
//! No seat is dialed here: the judge reads the file, the plan and the registry's rows.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use nika_types::access::HarnessRuntime;

use super::*;

fn audit(source: &str) -> Audit {
    audit_source(source, "w.nika", None, None, AuditOptions::default()).expect("the fixture parses")
}

const OWN_FOLDER: &str = "permits:\n  fs:\n    read: [\"./.nika/state/keeper/**\"]\n    write: \
                          [\"./.nika/state/keeper/**\"]\n";
const NO_FOLDER: &str = "permits:\n  fs:\n    write: [\"./out/**\"]\n";

/// A workflow `keeper` holding `permits`, whose run selects `run_access` and whose one `infer:`
/// `say` carries `own`.
fn keeper(permits: &str, run_access: &str, own: &str) -> String {
    let run = if run_access.is_empty() {
        String::new()
    } else {
        format!("run:\n  access: {run_access}\n")
    };
    format!(
        "nika: keeper\nmodel: openai/gpt-6-luna\n{run}{permits}tasks:\n  say:\n    infer:\n      \
         prompt: \"hi\"\n{own}"
    )
}

fn state_blockers(audit: &Audit) -> Vec<&str> {
    (audit.verdict.layers.blockers.iter())
        .filter(|b| b.contains("NIKA-AUTH-013"))
        .map(String::as_str)
        .collect()
}

/// Every seat of the registry, in both places a file writes a route and over both protocols: a
/// valid file, not ready, one line naming the task, the seat, the reason and the way out.
#[test]
fn a_seat_written_in_a_workflow_with_a_state_folder_is_not_run_ready() {
    for seat in HarnessRuntime::ALL {
        for protocol in ["", ", protocol: acp"] {
            let access = format!("{{ via: {}{protocol} }}", seat.id);
            for source in [
                keeper(OWN_FOLDER, &access, ""),
                keeper(OWN_FOLDER, "", &format!("      access: {access}\n")),
            ] {
                let judged = audit(&source);
                assert!(judged.report.is_clean(), "{:?}", judged.report.findings);
                let blockers = state_blockers(&judged);
                assert_eq!(blockers.len(), 1, "{source}: {blockers:?}");
                assert!(
                    blockers[0].contains("`say` is an infer: on `")
                        && blockers[0].contains(&format!("the seat `{}` is not one", seat.id))
                        && blockers[0].contains("the workflow names its state folder")
                        && blockers[0].contains("protocol: api")
                        && blockers[0].contains("a second workflow"),
                    "{}",
                    blockers[0]
                );
                assert_eq!(
                    judged.verdict.layers.run_ready(),
                    Some(false),
                    "{source}: never run-ready"
                );
            }
        }
    }
}

/// The other direction: the same task off a seat, and the same seat in a workflow that names no
/// state folder, hold no such line. The rule is about the seat and the folder together.
#[test]
fn a_provider_api_or_a_workflow_with_no_state_folder_holds_no_such_line() {
    let api = "      access: { via: openai, protocol: api }\n";
    let on_api = audit(&keeper(OWN_FOLDER, "{ via: codex, protocol: acp }", api));
    assert!(on_api.report.is_clean(), "{:?}", on_api.report.findings);
    assert_eq!(state_blockers(&on_api), Vec::<&str>::new());
    for seat in HarnessRuntime::ALL {
        let judged = audit(&keeper(NO_FOLDER, &format!("{{ via: {} }}", seat.id), ""));
        assert_eq!(state_blockers(&judged), Vec::<&str>::new(), "{}", seat.id);
    }
}

/// A task whose list of routes names two applications is judged on each: a run takes one at a
/// time, and refuses the task on either.
#[test]
fn every_route_a_task_may_take_is_judged() {
    let judged = audit(&keeper(
        OWN_FOLDER,
        "",
        "      access:\n        via: codex\n        protocol: acp\n        fallback:\n          - { \
         via: claude-code, protocol: acp, model: anthropic/claude-opus-5-5 }\n",
    ));
    assert!(judged.report.is_clean(), "{:?}", judged.report.findings);
    let blockers = state_blockers(&judged);
    assert_eq!(blockers.len(), 2, "{blockers:?}");
    assert!(blockers[0].contains("the seat `codex` is not one"));
    assert!(blockers[1].contains("the seat `claude-code` is not one"));
}

/// A route an input picks is judged on every member of the closed choice. A workflow with an
/// input is not closed, so the file is refused for that first; the seats are named all the same.
#[test]
fn every_member_of_a_closed_choice_is_judged() {
    let source = keeper(
        OWN_FOLDER,
        "{ via: \"${{ inputs.seat }}\", protocol: acp }",
        "",
    )
    .replace(
        "nika: keeper\n",
        "nika: keeper\ninputs:\n  seat: { type: { enum: [codex, claude-code] }, default: codex }\n",
    );
    let judged = audit(&source);
    let blockers = state_blockers(&judged);
    assert_eq!(blockers.len(), 2, "{blockers:?}");
    assert!(blockers[0].contains("the seat `codex` is not one"));
    assert!(blockers[1].contains("the seat `claude-code` is not one"));
}
