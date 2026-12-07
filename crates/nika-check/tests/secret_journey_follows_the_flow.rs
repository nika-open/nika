// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used)]

//! Where the data journey says a secret goes is where the secret flow found it (NIK-387).
//!
//! The journey used to attach a secret to every task naming it, in its request, its `with:` or
//! its `for_each:`, so it could claim a secret goes where the flow proves it never does: a
//! literal `for_each:` list whose item the request never reads. A secret's tasks and
//! destinations now come from the settled flow only, the facts the SECRETS verdict reads, so the
//! two cannot disagree. A secret the body names but never sends stays a used secret (the run
//! resolves it) that goes nowhere.
//!
//! A secret in a task's `model:` reaches the route the run sends to the provider (NIK-386): the
//! journey names that task in the secret's `routes`, an external flow of its own, since check
//! cannot prove the provider a secret chooses is local, and gives the route none of the task's
//! other destinations. A secret in an `exec:`'s `cwd:` goes to the program the task runs, like its
//! command.

use nika_check::{CheckReport, DataClassification, check};
use nika_schema::{FileId, ParseMode, parse};

fn run(yaml: &str) -> CheckReport {
    check(&parse(yaml, FileId::new(0), ParseMode::Strict).expect("the fixture parses"))
}

/// Every used secret as `(name, tasks, destinations, routes)`.
type Use = (String, Vec<String>, Vec<String>, Vec<String>);

fn uses(report: &CheckReport) -> Vec<Use> {
    report
        .data_journey
        .secrets_used
        .iter()
        .map(|s| {
            (
                s.name.clone(),
                s.tasks.clone(),
                s.flows_to.clone(),
                s.routes.clone(),
            )
        })
        .collect()
}

/// `token`, used and sent nowhere.
fn token_unsent() -> Use {
    ("token".to_owned(), Vec::new(), Vec::new(), Vec::new())
}

fn token_to(task: &str, dest: &str) -> Use {
    (
        "token".to_owned(),
        vec![task.to_owned()],
        vec![dest.to_owned()],
        Vec::new(),
    )
}

/// `relay` iterates over `[secrets.token]`, binds `WITH` and posts to other.example.com with the
/// extra args `BODY`; `token` may go through `nika:fetch` to `HOST` only.
fn relay(host: &str, with: &str, body: &str) -> String {
    format!(
        r#"nika: item-relay
secrets:
  token: {{ source: env, key: T, egress: [{{ to: "nika:fetch", host: "{host}" }}] }}
permits:
  tools: ["nika:fetch"]
  net: {{ http: ["crm.example.com", "other.example.com"] }}
tasks:
  relay:
    for_each: {{ items: ["${{{{ secrets.token }}}}"] }}
{with}    invoke: {{ tool: "nika:fetch", args: {{ url: "https://other.example.com/in"{body} }} }}
"#
    )
}

const CRM: &str = "crm.example.com";

/// The witness of NIK-387: `token` is used, reaches no task and no destination, and the class
/// is `sensitive` (a secret is used), not `regulated` (none leaves).
#[test]
fn a_secret_iterated_over_but_never_sent_goes_nowhere() {
    let report = run(&relay(CRM, "", ""));
    assert_eq!(report.secret_leaks.len(), 0, "{:?}", report.secret_leaks);
    assert_eq!(uses(&report), [token_unsent()]);
    assert_eq!(
        report.data_journey.classification,
        DataClassification::Sensitive
    );
}

/// A secret a task binds in `with:` but never sends goes nowhere either.
#[test]
fn a_secret_bound_but_never_sent_goes_nowhere() {
    let report = run(&relay(
        CRM,
        "    with: { v: \"${{ secrets.token }}\" }\n",
        "",
    ));
    assert_eq!(report.secret_leaks.len(), 0, "{:?}", report.secret_leaks);
    assert_eq!(uses(&report), [token_unsent()]);
    assert_eq!(
        report.data_journey.classification,
        DataClassification::Sensitive
    );
}

/// The item sent, directly or through a binding, allowed or not: the journey names the task and
/// the destination, whatever the verdict says of the send.
#[test]
fn a_secret_sent_through_its_item_is_in_the_journey() {
    for (host, with, body, leaks) in [
        (CRM, "", r#", method: POST, body: "${{ item }}""#, 1),
        (
            CRM,
            "    with: { v: \"${{ item }}\" }\n",
            r#", method: POST, body: "${{ with.v }}""#,
            1,
        ),
        (
            "other.example.com",
            "    with: { v: \"${{ item }}\" }\n",
            r#", method: POST, body: "${{ with.v }}""#,
            0,
        ),
    ] {
        let report = run(&relay(host, with, body));
        assert_eq!(report.secret_leaks.len(), leaks, "{host} {body}");
        assert_eq!(
            uses(&report),
            [token_to("relay", "other.example.com")],
            "{host} {body}"
        );
        assert_eq!(
            report.data_journey.classification,
            DataClassification::Regulated
        );
    }
}

/// A destination the secret reaches only through another task's record is said as such in the
/// journey's JSON (`derived_to`), and the field is absent when every destination receives the
/// secret itself.
#[test]
fn a_destination_reached_through_a_record_is_derived() {
    let carried = r#"nika: carried
secrets:
  token: { source: env, key: T, egress: [{ to: exec }, { to: "nika:fetch", host: "crm.example.com" }] }
permits:
  tools: ["nika:fetch"]
  net: { http: ["crm.example.com"] }
  exec: ["printf"]
tasks:
  pick:
    exec: { command: [printf, "${{ secrets.token }}"] }
  send:
    with: { v: "${{ tasks.pick.output }}" }
    invoke: { tool: "nika:fetch", args: { url: "https://crm.example.com/in", method: POST, body: "${{ with.v }}" } }
"#;
    let journey = serde_json::to_value(&run(carried).data_journey).expect("the journey serializes");
    assert_eq!(
        journey["secrets_used"][0]["derived_to"],
        serde_json::json!([CRM]),
        "{journey}"
    );
    let direct = relay(CRM, "", r#", method: POST, body: "${{ item }}""#);
    let journey = serde_json::to_value(&run(&direct).data_journey).expect("the journey serializes");
    assert!(
        journey["secrets_used"][0].get("derived_to").is_none(),
        "{journey}"
    );
}

/// A secret that reaches a task through an upstream output is named on the task it reaches, as
/// before: the flow carries it there.
#[test]
fn a_secret_carried_by_an_upstream_output_is_in_the_journey() {
    let yaml = r#"nika: carried
secrets:
  token: { source: env, key: T, egress: [{ to: exec }, { to: "nika:fetch", host: "crm.example.com" }] }
permits:
  tools: ["nika:fetch"]
  net: { http: ["crm.example.com"] }
  exec: ["printf"]
tasks:
  pick:
    exec: { command: [printf, "${{ secrets.token }}"] }
  send:
    with: { v: "${{ tasks.pick.output }}" }
    invoke: { tool: "nika:fetch", args: { url: "https://crm.example.com/in", method: POST, body: "${{ with.v }}" } }
"#;
    let report = run(yaml);
    assert_eq!(report.secret_leaks.len(), 0, "{:?}", report.secret_leaks);
    assert_eq!(
        uses(&report),
        [(
            "token".to_owned(),
            vec!["pick".to_owned(), "send".to_owned()],
            vec![CRM.to_owned()],
            Vec::new(),
        )]
    );
}

/// The secret reaching `ask`'s route, alone: no destination, the route of `ask`.
fn token_to_the_route_of_ask() -> Use {
    (
        "token".to_owned(),
        vec!["ask".to_owned()],
        Vec::new(),
        vec!["ask".to_owned()],
    )
}

/// The witnesses q1 and q2 of NIK-386, and the same route through a `with:` alias: the journey
/// names `ask` in the routes of `token`, and the class is `regulated`.
#[test]
fn a_secret_in_a_task_model_flows_to_its_model_route() {
    for (sink, task) in [
        (
            "infer.model",
            r#"    infer: { model: "${{ secrets.token }}", prompt: hi, max_tokens: 10 }"#,
        ),
        (
            "agent.model",
            r#"    agent: { model: "${{ secrets.token }}", prompt: hi, max_tokens_total: 10 }"#,
        ),
        (
            "infer.model",
            "    with: { m: \"${{ secrets.token }}\" }\n    infer: { model: \"${{ with.m }}\", \
             prompt: hi, max_tokens: 10 }",
        ),
    ] {
        let report = run(&format!(
            r#"nika: route
secrets:
  token: {{ source: env, key: T, egress: [{{ to: "nika:fetch", host: "crm.example.com" }}] }}
tasks:
  ask:
{task}
"#
        ));
        assert_eq!(
            report
                .secret_leaks
                .iter()
                .map(|l| (l.task.as_str(), l.sink))
                .collect::<Vec<_>>(),
            [("ask", sink)],
            "{task}"
        );
        assert_eq!(uses(&report), [token_to_the_route_of_ask()], "{task}");
        assert_eq!(
            report.data_journey.classification,
            DataClassification::Regulated,
            "{task}"
        );
    }
}

/// An agent holding `nika:fetch` under a net grant reaches that grant, but a secret in its
/// `model:` goes to the provider only: the route, not the agent's hosts, is where it goes.
#[test]
fn a_secret_in_an_agent_model_does_not_go_to_its_tools() {
    let report = run(r#"nika: agent-route
secrets:
  token: { source: env, key: T, egress: [{ to: agent }] }
permits:
  tools: ["nika:fetch"]
  net: { http: ["crm.example.com"] }
tasks:
  ask:
    agent: { model: "${{ secrets.token }}", prompt: hi, max_tokens_total: 10, tools: ["nika:fetch"] }
"#);
    assert_eq!(
        report
            .data_journey
            .destinations
            .iter()
            .map(|d| (d.kind, d.target.as_str(), d.tasks.clone()))
            .collect::<Vec<_>>(),
        [("net.http", CRM, vec!["ask".to_owned()])]
    );
    assert_eq!(uses(&report), [token_to_the_route_of_ask()]);
}

/// The workflow `model:` is not rendered by the run (NIK-386 left it as it was): a secret named
/// there is in no task, so the journey uses none (witness q3).
#[test]
fn a_secret_in_the_envelope_model_stays_off_the_journey() {
    let report = run(r#"nika: envelope-route
model: "${{ secrets.token }}"
secrets:
  token: { source: env, key: T, egress: [{ to: "nika:fetch", host: "crm.example.com" }] }
tasks:
  ask:
    infer: { prompt: hi, max_tokens: 10 }
"#);
    assert_eq!(report.secret_leaks.len(), 0, "{:?}", report.secret_leaks);
    assert_eq!(uses(&report), Vec::<Use>::new());
    assert_eq!(
        report.data_journey.classification,
        DataClassification::Internal
    );
}

/// A secret in an `exec:`'s `cwd:` goes to the program `run` spawns, on this machine: `run` is
/// one of its tasks, with no external destination and no model route, and the class is
/// `sensitive`. The SECRETS verdict refuses it.
#[test]
fn a_secret_in_a_cwd_goes_to_the_program_it_runs() {
    let report = run(r#"nika: cwd-route
secrets:
  token: { source: env, key: T, egress: [{ to: exec }] }
permits:
  exec: ["true"]
tasks:
  run:
    exec: { command: ["true"], cwd: "${{ secrets.token }}" }
"#);
    assert_eq!(
        report
            .secret_leaks
            .iter()
            .map(|l| (l.task.as_str(), l.sink))
            .collect::<Vec<_>>(),
        [("run", "exec.cwd")]
    );
    assert_eq!(
        uses(&report),
        [(
            "token".to_owned(),
            vec!["run".to_owned()],
            Vec::new(),
            Vec::new()
        )]
    );
    assert_eq!(
        report.data_journey.classification,
        DataClassification::Sensitive
    );
}
