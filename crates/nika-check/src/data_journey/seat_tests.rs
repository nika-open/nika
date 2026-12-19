// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A declared seat in the journey: named, or chosen at launch, counted, its tasks listed, the
//! destination of a secret in a seated prompt, never its API provider's terms, its own only where
//! a dated source states them; a journey without one keeps its wire byte for byte.

#![allow(clippy::expect_used, clippy::panic)]

use nika_schema::parser::{ParseMode, parse};
use nika_schema::source::FileId;
use serde_json::json;

use crate::{DataClassification, DataJourney};

fn journey_of(yaml: &str) -> DataJourney {
    let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
    crate::check(&wf).data_journey
}

/// One `agent:` task under the `run.access` lines given, the model line written as given.
fn seated_by(access: &str, model_line: &str) -> String {
    format!(
        "nika: seat\n{model_line}permits: {{}}\nrun:\n  access:\n{access}tasks:\n  ask:\n    \
         agent:\n      prompt: \"audit the parser\"\n"
    )
}

/// One `agent:` task on the seat `via`, over `acp`.
fn seated(via: &str, model_line: &str) -> String {
    seated_by(&format!("    via: {via}\n    protocol: acp\n"), model_line)
}

fn wire<T: serde::Serialize>(value: &T) -> serde_json::Value {
    serde_json::to_value(value).expect("serializes")
}

/// The dated terms `OpenCode`'s model page states for `opencode/big-pickle`.
fn big_pickle_terms() -> serde_json::Value {
    json!({
        "model": "opencode/big-pickle",
        "says": "what it receives may be used to improve the model",
        "source": "https://opencode.ai/docs/console/models",
        "read_on": "2026-12-12"})
}

#[test]
fn a_seat_with_no_model_is_named_and_counted() {
    let j = journey_of(&seated("opencode", ""));
    assert!(j.model_endpoints.is_empty(), "{:?}", j.model_endpoints);
    assert_eq!(
        wire(&j.seats),
        json!([{"seat": {"id": "opencode"}, "tasks": ["ask"], "terms_unknown_for": ["ask"]}])
    );
}

#[test]
fn a_seat_with_an_api_model_never_carries_the_api_terms() {
    let j = journey_of(&seated("codex", "model: openai/gpt-5.5\n"));
    let [ep] = j.model_endpoints.as_slice() else {
        panic!("one endpoint: {:?}", j.model_endpoints);
    };
    assert_eq!(wire(ep)["seat"], json!({"id": "codex"}));
    assert_eq!(ep.retention, None, "never the API's retention");
    assert_eq!(ep.trains, None, "never the API's training class");
    assert!(j.trace_retention.is_empty(), "{:?}", j.trace_retention);
    assert_eq!(
        wire(&j.seats),
        json!([{"seat": {"id": "codex"}, "tasks": ["ask"], "terms_unknown_for": ["ask"]}])
    );
}

/// A run held to `acp` that names no seat, by its protocol or by a profile, which selects `acp`,
/// runs on a seat a launch chooses: seated, its id null, never the API's terms.
#[test]
fn a_seat_the_file_does_not_name_is_chosen_at_launch() {
    for access in ["    protocol: acp\n", "    profile: reviewer\n"] {
        let j = journey_of(&seated_by(access, "model: openai/gpt-5.5\n"));
        let [ep] = j.model_endpoints.as_slice() else {
            panic!("{access}: one endpoint: {:?}", j.model_endpoints);
        };
        assert_eq!(wire(ep)["seat"], json!({"id": null}), "{access}");
        assert_eq!((&ep.retention, &ep.trains), (&None, &None), "{access}");
        assert!(
            j.trace_retention.is_empty(),
            "{access}: {:?}",
            j.trace_retention
        );
        assert_eq!(
            wire(&j.seats),
            json!([{"seat": {"id": null}, "tasks": ["ask"], "terms_unknown_for": ["ask"]}]),
            "{access}"
        );
    }
}

#[test]
fn a_free_model_on_opencode_carries_its_dated_terms() {
    let j = journey_of(&seated("opencode", "model: opencode/big-pickle\n"));
    assert_eq!(
        wire(&j.seats),
        json!([{"seat": {"id": "opencode"}, "tasks": ["ask"], "terms": [big_pickle_terms()]}])
    );
    // Another model on the same seat: its terms stay unknown.
    let other = journey_of(&seated("opencode", "model: opencode/some-paid-model\n"));
    assert_eq!(
        wire(&other.seats),
        json!([{"seat": {"id": "opencode"}, "tasks": ["ask"], "terms_unknown_for": ["ask"]}])
    );
    // A default an input gives is not the model a launch binds: its terms stay unknown.
    let launched = journey_of(concat!(
        "nika: seat\nmodel: \"${{ inputs.m }}\"\n",
        "inputs:\n  m: { type: string, default: \"opencode/big-pickle\" }\npermits: {}\n",
        "run:\n  access:\n    via: opencode\n    protocol: acp\n",
        "tasks:\n  ask:\n    agent:\n      prompt: \"audit the parser\"\n",
    ));
    assert_eq!(
        wire(&launched.seats),
        json!([{"seat": {"id": "opencode"}, "tasks": ["ask"], "terms_unknown_for": ["ask"]}])
    );
}

/// Terms a source states for one task's model never cover the seat's other tasks.
#[test]
fn a_seat_states_terms_only_for_the_tasks_its_source_covers() {
    let j = journey_of(
        "nika: mixed\npermits: {}\nrun:\n  access:\n    via: opencode\n    protocol: acp\ntasks:\n  \
         a:\n    agent:\n      model: opencode/big-pickle\n      prompt: \"audit\"\n  b:\n    \
         agent:\n      prompt: \"fix\"\n",
    );
    assert_eq!(
        wire(&j.seats),
        json!([{
            "seat": {"id": "opencode"},
            "tasks": ["a", "b"],
            "terms_unknown_for": ["b"],
            "terms": [big_pickle_terms()]}])
    );
}

/// A secret in a seated prompt goes through the seat: it flows there, and the journey is
/// regulated, even with no model named.
#[test]
fn a_secret_in_a_seated_prompt_flows_to_the_seat() {
    let j = journey_of(concat!(
        "nika: secret\npermits: {}\n",
        "secrets:\n  tok: { source: env, key: TOK, egress: [{ to: agent }] }\n",
        "run:\n  access:\n    via: opencode\n    protocol: acp\n",
        "tasks:\n  ask:\n    agent:\n      prompt: \"use ${{ secrets.tok }}\"\n",
    ));
    let [used] = j.secrets_used.as_slice() else {
        panic!("expected exactly one used secret");
    };
    assert!(
        used.flows_to == ["seat opencode"],
        "the used secret flows to the seat opencode"
    );
    assert_eq!(j.classification, DataClassification::Regulated);
}

/// A seat whose every task names a model that executes on this machine says so; one cloud model
/// is enough to lose that.
#[test]
fn a_local_model_through_a_seat_is_named_local() {
    let local = journey_of(&seated("opencode", "model: ollama/llama3.2\n"));
    assert_eq!(
        wire(&local.seats),
        json!([{
            "seat": {"id": "opencode"},
            "tasks": ["ask"],
            "terms_unknown_for": ["ask"],
            "local_models": true}])
    );
    let mixed = journey_of(
        "nika: mixed\npermits: {}\nrun:\n  access:\n    via: opencode\n    protocol: acp\ntasks:\n  \
         a:\n    agent:\n      model: ollama/llama3.2\n      prompt: \"audit\"\n  b:\n    \
         agent:\n      model: openai/gpt-5.5\n      prompt: \"fix\"\n",
    );
    assert_eq!(
        wire(&mixed.seats)[0].get("local_models"),
        None,
        "{:?}",
        mixed.seats
    );
}

/// A local model never keeps a seated prompt on this machine: the seat, a third-party
/// application, receives it and its own tools can carry it, so a secret in it flows to the seat.
#[test]
fn a_secret_reaches_the_seat_whatever_its_model_runs_on() {
    let j = journey_of(concat!(
        "nika: local\nmodel: ollama/llama3.2\npermits: {}\n",
        "secrets:\n  tok: { source: env, key: TOK, egress: [{ to: agent }] }\n",
        "run:\n  access:\n    via: codex\n    protocol: acp\n",
        "tasks:\n  ask:\n    agent:\n      prompt: \"use ${{ secrets.tok }}\"\n",
    ));
    let [used] = j.secrets_used.as_slice() else {
        panic!("expected exactly one used secret");
    };
    assert!(
        used.flows_to == ["seat codex"],
        "the used secret flows to the seat codex"
    );
    assert_eq!(j.classification, DataClassification::Regulated);
    assert_eq!(wire(&j.seats)[0]["local_models"], json!(true));
}

/// The run refuses a seat for the rehearsal backend, so a `mock` model never goes through one,
/// named or chosen at launch: its endpoint reads as it does with no seat, and its task is not the
/// seat's.
#[test]
fn a_mock_model_never_goes_through_a_seat() {
    // Named literally, in any letter case, or through a bare `const.` reference.
    for model_line in [
        "model: mock/echo\n",
        "model: MOCK/Echo\n",
        "const:\n  m: mock/echo\nmodel: \"${{ const.m }}\"\n",
        "const:\n  m: mock/echo\nmodel: \"${{ const['m'] }}\"\n",
    ] {
        let unseated = journey_of(&format!(
            "nika: seat\n{model_line}permits: {{}}\ntasks:\n  ask:\n    agent:\n      \
             prompt: \"audit the parser\"\n"
        ));
        assert_eq!(unseated.model_endpoints.len(), 1, "{model_line}");
        for access in ["    via: codex\n    protocol: acp\n", "    protocol: acp\n"] {
            let j = journey_of(&seated_by(access, model_line));
            assert_eq!(
                j.model_endpoints, unseated.model_endpoints,
                "{model_line}{access}"
            );
            assert_eq!(
                wire(&j.model_endpoints[0]).get("seat"),
                None,
                "{model_line}{access}"
            );
            assert!(j.seats.is_empty(), "{model_line}{access}: {:?}", j.seats);
        }
    }
    let j = journey_of(concat!(
        "nika: secret\nmodel: mock/echo\npermits: {}\n",
        "secrets:\n  tok: { source: env, key: TOK, egress: [{ to: agent }] }\n",
        "run:\n  access:\n    via: codex\n    protocol: acp\n",
        "tasks:\n  ask:\n    agent:\n      prompt: \"use ${{ secrets.tok }}\"\n",
    ));
    let [used] = j.secrets_used.as_slice() else {
        panic!("expected exactly one used secret");
    };
    assert!(
        used.flows_to.is_empty(),
        "a secret in a mock prompt flows to no seat"
    );
    assert_eq!(j.classification, DataClassification::Sensitive);
}

/// A task's own `model:` that names the mock through a bare `const.` reference never goes through
/// the seat either.
#[test]
fn a_task_level_const_mock_never_goes_through_a_seat() {
    let j = journey_of(concat!(
        "nika: seat\nconst:\n  m: mock/echo\npermits: {}\n",
        "run:\n  access:\n    via: codex\n    protocol: acp\n",
        "tasks:\n  ask:\n    agent:\n      model: \"${{ const.m }}\"\n      prompt: \"audit\"\n",
    ));
    let [ep] = j.model_endpoints.as_slice() else {
        panic!("one endpoint: {:?}", j.model_endpoints);
    };
    assert_eq!(ep.model, "mock/echo");
    assert_eq!(wire(ep).get("seat"), None);
    assert!(j.seats.is_empty(), "{:?}", j.seats);
}

/// A model the journey cannot resolve, such as a template it does not read, stays on the seat as
/// one that names no model: the journey never drops a seat on a guess, even where the run would
/// render a mock and refuse it.
#[test]
fn a_model_the_check_cannot_resolve_stays_on_the_seat() {
    let j = journey_of(&seated(
        "codex",
        "const:\n  n: echo\nmodel: \"mock/${{ const.n }}\"\n",
    ));
    assert!(j.model_endpoints.is_empty(), "{:?}", j.model_endpoints);
    assert_eq!(
        wire(&j.seats),
        json!([{"seat": {"id": "codex"}, "tasks": ["ask"], "terms_unknown_for": ["ask"]}])
    );
}

/// A model an input names may be any model at launch, whatever its default: a `mock/echo`
/// default leaves the task on the seat as one that names no model (its terms unknown, never a
/// local model), its secret flowing there, whether the task or the workflow names the input.
#[test]
fn a_mock_default_of_an_input_stays_on_the_seat() {
    let task_level = concat!(
        "nika: seat\ninputs:\n  model: { type: string, default: \"mock/echo\" }\npermits: {}\n",
        "secrets:\n  tok: { source: env, key: TOK, egress: [{ to: agent }] }\n",
        "run:\n  access:\n    via: codex\n    protocol: acp\n",
        "tasks:\n  ask:\n    agent:\n      model: \"${{ inputs.model }}\"\n      ",
        "prompt: \"use ${{ secrets.tok }}\"\n",
    );
    let workflow_level = concat!(
        "nika: seat\nmodel: \"${{ inputs.model }}\"\n",
        "inputs:\n  model: { type: string, default: \"mock/echo\" }\npermits: {}\n",
        "secrets:\n  tok: { source: env, key: TOK, egress: [{ to: agent }] }\n",
        "run:\n  access:\n    via: codex\n    protocol: acp\n",
        "tasks:\n  ask:\n    agent:\n      prompt: \"use ${{ secrets.tok }}\"\n",
    );
    let index_form = concat!(
        "nika: seat\nmodel: \"${{ inputs['model'] }}\"\n",
        "inputs:\n  model: { type: string, default: \"mock/echo\" }\npermits: {}\n",
        "secrets:\n  tok: { source: env, key: TOK, egress: [{ to: agent }] }\n",
        "run:\n  access:\n    via: codex\n    protocol: acp\n",
        "tasks:\n  ask:\n    agent:\n      prompt: \"use ${{ secrets.tok }}\"\n",
    );
    for (label, yaml) in [
        ("task", task_level),
        ("workflow", workflow_level),
        ("index form", index_form),
    ] {
        let j = journey_of(yaml);
        let [ep] = j.model_endpoints.as_slice() else {
            panic!("{label}: one endpoint: {:?}", j.model_endpoints);
        };
        assert_eq!(ep.model, "mock/echo", "{label}: the default is read");
        assert_eq!(wire(ep)["seat"], json!({"id": "codex"}), "{label}");
        assert_eq!(
            wire(&j.seats),
            json!([{"seat": {"id": "codex"}, "tasks": ["ask"], "terms_unknown_for": ["ask"]}]),
            "{label}"
        );
        let [used] = j.secrets_used.as_slice() else {
            panic!("{label}: expected exactly one used secret");
        };
        assert!(
            used.flows_to == ["seat codex"],
            "the used secret flows to the seat codex"
        );
        assert_eq!(j.classification, DataClassification::Regulated, "{label}");
    }
}

/// Beside a mock task, the journey keeps a task with another model on the seat it is declared to
/// use; the run refuses the route while a mock model is in the file, which the access check says.
#[test]
fn a_mock_task_leaves_the_other_tasks_on_the_seat() {
    let j = journey_of(
        "nika: mixed\npermits: {}\nrun:\n  access:\n    via: codex\n    protocol: acp\ntasks:\n  \
         a:\n    agent:\n      model: mock/echo\n      prompt: \"audit\"\n  b:\n    \
         agent:\n      model: openai/gpt-5.5\n      prompt: \"fix\"\n",
    );
    let seats: Vec<_> = j
        .model_endpoints
        .iter()
        .map(|ep| (ep.task.as_str(), wire(ep).get("seat").cloned()))
        .collect();
    assert_eq!(
        seats,
        [("a", None), ("b", Some(json!({"id": "codex"})))],
        "only the non-mock endpoint is seated"
    );
    assert_eq!(
        wire(&j.seats),
        json!([{"seat": {"id": "codex"}, "tasks": ["b"], "terms_unknown_for": ["b"]}])
    );
}

#[test]
fn a_declared_api_protocol_seats_no_session() {
    let yaml = "nika: api\nmodel: openai/gpt-5.5\npermits: {}\nrun:\n  access:\n    via: codex\n    \
                protocol: api\ntasks:\n  ask:\n    infer:\n      prompt: \"hi\"\n";
    let j = journey_of(yaml);
    assert!(j.seats.is_empty(), "{:?}", j.seats);
    assert_eq!(wire(&j.model_endpoints[0]).get("seat"), None);
}

/// A journey without a seat keeps its wire byte for byte: the bytes `nika check --json` 0.126.1
/// and 0.127.0 write for it, its keys sorted as the report writes them.
#[test]
fn a_journey_without_a_seat_keeps_its_wire() {
    let j = journey_of(
        "nika: wire\nmodel: openai/gpt-4o-mini\npermits: {}\ntasks:\n  t:\n    infer: { prompt: \"x\", max_tokens: 5 }\n",
    );
    assert_eq!(
        serde_json::to_string(&wire(&j)).expect("serializes"),
        concat!(
            r#"{"classification":"internal","consents":[],"destinations":[],"#,
            r#""model_endpoints":[{"locus":"cloud","model":"openai/gpt-4o-mini","priced":true,"#,
            r#""provider":"openai","recognized":true,"retention":"30","task":"t","trains":"no"}],"#,
            r#""secrets_used":[],"sources":[],"#,
            r#""trace_retention":[{"provider":"openai","retention":"30","trains":"no"}],"#,
            r#""writes":[]}"#,
        )
    );
}

/// Two tasks on two routes are two seats, each with its own tasks and its own destination for a
/// secret; a task on an API route of its own is on no seat and keeps its provider's facts.
#[test]
fn each_task_is_on_the_seat_its_own_selection_names() {
    let j = journey_of(concat!(
        "nika: routes\nmodel: openai/gpt-5.5\npermits: {}\n",
        "secrets:\n  tok: { source: env, key: TOK, egress: [{ to: agent }] }\n",
        "run:\n  access: { via: codex, protocol: acp }\n",
        "tasks:\n  write:\n    agent: { prompt: \"write\" }\n",
        "  paint:\n    agent:\n      prompt: \"use ${{ secrets.tok }}\"\n",
        "      access: { via: antigravity, protocol: acp }\n",
        "  ask:\n    infer:\n      prompt: \"ask\"\n      max_tokens: 9\n",
        "      access: { via: openai, protocol: api }\n",
    ));
    assert_eq!(
        wire(&j.seats),
        json!([
            {"seat": {"id": "codex"}, "tasks": ["write"], "terms_unknown_for": ["write"]},
            {"seat": {"id": "antigravity"}, "tasks": ["paint"], "terms_unknown_for": ["paint"]},
        ])
    );
    let seats: Vec<_> = (j.model_endpoints.iter())
        .map(|ep| (ep.task.as_str(), ep.seat.clone().and_then(|seat| seat.id)))
        .collect();
    assert_eq!(
        seats,
        [
            ("write", Some("codex".to_owned())),
            ("paint", Some("antigravity".to_owned())),
            ("ask", None),
        ],
        "one model, three routes"
    );
    let [used] = j.secrets_used.as_slice() else {
        panic!("expected exactly one used secret");
    };
    assert!(
        used.flows_to.contains(&"seat antigravity".to_owned())
            && !used.flows_to.contains(&"seat codex".to_owned()),
        "a secret in `paint` goes through its own seat alone"
    );
}

/// Every member of a choice is a destination, whatever the default is: the seats an input can
/// pick, and the providers of a choice of API routes.
#[test]
fn every_member_of_a_choice_is_a_destination() {
    let picked = |members: &str, protocol: &str| {
        journey_of(&format!(
            "nika: pick\nmodel: openai/gpt-5.5\npermits: {{}}\ninputs:\n  seat: {{ type: {{ enum: \
             [{members}] }}, required: true }}\ntasks:\n  ask:\n    agent:\n      prompt: \
             \"hi\"\n      access: {{ via: \"${{{{ inputs.seat }}}}\", protocol: {protocol} }}\n"
        ))
    };
    let seats = picked("codex, antigravity", "acp");
    assert_eq!(
        wire(&seats.seats),
        json!([
            {"seat": {"id": "codex"}, "tasks": ["ask"], "terms_unknown_for": ["ask"]},
            {"seat": {"id": "antigravity"}, "tasks": ["ask"], "terms_unknown_for": ["ask"]},
        ])
    );
    assert_eq!(seats.model_endpoints.len(), 2);
    let providers = picked("openai, deepseek", "api");
    assert!(providers.seats.is_empty());
    let named: Vec<_> = (providers.model_endpoints.iter())
        .map(|ep| (ep.provider.as_str(), ep.retention.is_some()))
        .collect();
    assert_eq!(named, [("openai", true), ("deepseek", true)]);
}
