// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! One route resolved over a machine's rows: the ranking, the pin law, the verb law and the one
//! seat a route spawns.

#[cfg(feature = "access-harness")]
use nika_types::access::BillingClass;

use super::*;
use crate::probe::{ExecutionLocus, ProviderReadiness};

/// The route of a file that selects nothing, as a run or a flag resolves it.
fn resolve_execution_plan(
    needs: &[ModelNeed],
    probes: &[ProviderProbe],
    pin: Option<&str>,
) -> RoutePlan {
    let verbs = VerbNeeds::new(needs.iter().any(|n| n.infer), needs.iter().any(|n| n.agent));
    resolve_execution_plan_for(needs, probes, pin, verbs)
}

fn resolve_execution_plan_for(
    needs: &[ModelNeed],
    probes: &[ProviderProbe],
    pin: Option<&str>,
    verbs: VerbNeeds,
) -> RoutePlan {
    RoutePlan::resolve((needs, verbs), (needs, verbs), probes, pin, None)
}

fn api_probe(id: &str, key_present: bool) -> ProviderProbe {
    ProviderProbe::new(
        id,
        true,
        key_present,
        format!("{}_API_KEY", id.to_uppercase()),
        false,
        ProviderReadiness::new(
            true,
            key_present,
            None,
            None,
            true,
            ExecutionLocus::Cloud,
            AccessClass::Api,
        ),
        "https://api.example.com",
    )
}

#[cfg(feature = "access-harness")]
fn harness_probe(id: &str, serves: &[&str], signed_in: bool) -> ProviderProbe {
    ProviderProbe::new(
        id,
        false,
        true,
        "",
        false,
        ProviderReadiness::new(
            true,
            signed_in,
            None,
            None,
            false,
            ExecutionLocus::Loopback,
            AccessClass::Harness,
        ),
        "",
    )
    .with_serves(serves.iter().map(|s| (*s).to_owned()).collect())
}

fn infer(model: &str) -> ModelNeed {
    ModelNeed::new(model, true, false)
}

/// The S18 shape (measured on 0.118.7): the operator's key is set
/// and a SIGNED-IN codex row serves the same provider. The login
/// answered for the account, not for `gpt-5-mini` — the seat is not
/// proven for the model, so the unpinned plan keeps the key, spawns
/// no seat, and the outranked row names the seat with the flag that
/// pins it. Revert `harness_candidate`'s `from_signed_in` to
/// `SeatReadiness::Proven` and the seat wins the lane again.
#[cfg(feature = "access-harness")]
#[test]
fn a_signed_in_but_unproven_seat_yields_the_lane_to_the_key() {
    let probes = vec![
        api_probe("openai", true),
        harness_probe("codex", &["openai"], true),
    ];
    let plan = resolve_execution_plan(&[infer("openai/gpt-5-mini")], &probes, None);
    assert!(plan.is_admitted());
    let lane = plan.lane("openai/gpt-5-mini").expect("admitted");
    assert_eq!(lane.plan.access, "openai");
    assert_eq!(lane.plan.chosen, AccessClass::Api);
    assert_eq!(lane.plan.billing, BillingClass::ApiMetered);
    assert_eq!(
        lane.candidates, 2,
        "the announce counts the seat it outranked"
    );
    let seat = &lane.plan.outranked[0];
    assert_eq!(seat.access, "codex");
    assert!(
        seat.witness.contains("not proven for `gpt-5-mini`")
            && seat.witness.contains("`--access codex` pins it"),
        "{}",
        seat.witness
    );
    assert_eq!(plan.seat, None, "no seat is spawned for a key lane");
    assert_eq!(plan.seat_for("openai/gpt-5-mini"), None);
}

/// A pin is a pin: `--access codex` on a seat that is installed but
/// NOT signed in refuses the whole plan with the seat's own gesture
/// (NIKA-1800 `NoPath`) — the ready key beside it is never substituted
/// (no admitted api lane, no seat). Revert `refuse_named_runtime`'s
/// `!row.readiness.configured` arm and the pin is admitted.
#[cfg(feature = "access-harness")]
#[test]
fn a_pinned_signed_out_seat_is_refused_never_substituted() {
    let probes = vec![
        api_probe("openai", true),
        harness_probe("codex", &["openai"], false),
    ];
    let plan = resolve_execution_plan(&[infer("openai/gpt-5-mini")], &probes, Some("codex"));
    assert!(!plan.is_admitted(), "a failing pinned seat is the refusal");
    match &plan.pin_refusal {
        Some(PinRefusal::NoPath { message }) => {
            assert!(message.contains("not signed in"), "{message}");
        }
        other => panic!("expected NoPath, got {other:?}"),
    }
    assert_eq!(plan.seat, None);
    assert!(
        plan.admitted()
            .all(|(_, lane)| lane.plan.chosen != AccessClass::Api),
        "the key must never be substituted under a seat pin: {:?}",
        plan.lanes
    );
}

/// An ACP-only seat (claude-code · gemini-cli …) is a candidate for
/// an `agent:` lane but never for a one-shot `infer:` — the API path
/// wins the infer lane and the witness says why the seat stepped
/// aside. This is the lane the shipped 0.116.2 announced as
/// `→ gemini-cli (harness)` while executing over the API.
#[cfg(feature = "access-harness")]
#[test]
fn an_acp_only_seat_never_serves_an_infer_lane() {
    let probes = vec![
        api_probe("gemini", true),
        harness_probe("gemini-cli", &["gemini"], true),
    ];
    let plan = resolve_execution_plan(&[infer("gemini/gemini-2.5-flash")], &probes, None);
    let lane = plan
        .lane("gemini/gemini-2.5-flash")
        .expect("the api lane admits");
    assert_eq!(lane.plan.chosen, AccessClass::Api);
    assert_eq!(lane.candidates, 2);
    let witness = lane.plan.rejected.iter().find(|r| r.access == "gemini-cli");
    let witness = witness.expect("the seat is rejected with a witness, never silently dropped");
    assert!(
        witness.witness.contains("not infer-grade"),
        "{}",
        witness.witness
    );
    assert_eq!(plan.seat, None, "no harness lane → no seat is spawned");
    assert_eq!(plan.seat_for("gemini/gemini-2.5-flash"), None);
}

/// The same ACP-only seat DOES serve an `agent:` lane — when no
/// key-backed path outranks it. A signed-in seat is unproven for the
/// model asked, so a ready key wins the unpinned agent lane too, and
/// the seat stays available to a pin.
#[cfg(feature = "access-harness")]
#[test]
fn an_acp_seat_serves_an_agent_lane() {
    let need = ModelNeed::new("anthropic/claude-sonnet-4-6", false, true);
    let alone = vec![harness_probe("claude-code", &["anthropic"], true)];
    let plan = resolve_execution_plan(std::slice::from_ref(&need), &alone, None);
    let lane = plan.lane("anthropic/claude-sonnet-4-6").expect("admitted");
    assert_eq!(lane.plan.access, "claude-code");
    assert_eq!(plan.seat.as_deref(), Some("claude-code"));
    let with_key = vec![
        api_probe("anthropic", true),
        harness_probe("claude-code", &["anthropic"], true),
    ];
    let plan = resolve_execution_plan(&[need], &with_key, None);
    let lane = plan.lane("anthropic/claude-sonnet-4-6").expect("admitted");
    assert_eq!(
        lane.plan.access, "anthropic",
        "a ready key outranks an unproven seat on an agent lane too"
    );
    assert_eq!(plan.seat, None);
}

/// The Antigravity seat serves its own name, not `gemini`: two unproven seats of one
/// provider are ordered by id, where `antigravity` would come before `gemini-cli`. Beside
/// a signed-in Gemini CLI seat, a `gemini/…` agent lane stays that seat's with no other
/// candidate. The name `antigravity` bridges to this seat alone, and no model carries it:
/// the models rung refuses that prefix, so the seat is reached by a pin
/// (`a_pin_seats_a_gemini_model_on_antigravity`).
#[cfg(feature = "access-harness")]
#[test]
fn the_antigravity_seat_never_shadows_the_gemini_cli_seat() {
    let probes = vec![
        harness_probe("antigravity", &["antigravity"], true),
        harness_probe("gemini-cli", &["gemini"], true),
    ];
    for (model, seat) in [
        ("gemini/gemini-2.5-flash", "gemini-cli"),
        ("antigravity/a-model-it-offers", "antigravity"),
    ] {
        let need = ModelNeed::new(model, false, true);
        let plan = resolve_execution_plan(&[need], &probes, None);
        let lane = plan.lane(model).expect("admitted");
        assert_eq!(lane.plan.access, seat, "{model}");
        assert_eq!(lane.candidates, 1, "{model}: one seat serves the name");
        assert_eq!(plan.seat.as_deref(), Some(seat), "{model}");
    }
    let refusal = crate::profile::resolve_refusal("antigravity/a-model-it-offers")
        .expect("`antigravity` is a seat, not a model provider");
    assert!(
        refusal
            .why
            .contains("provider `antigravity` does not resolve"),
        "{}",
        refusal.why
    );
}

/// The way onto the Antigravity seat is a pin: the model keeps its provider's name, and
/// the pin seats it there with the signed-in Gemini CLI seat left aside.
#[cfg(feature = "access-harness")]
#[test]
fn a_pin_seats_a_gemini_model_on_antigravity() {
    let probes = vec![
        harness_probe("antigravity", &["antigravity"], true),
        harness_probe("gemini-cli", &["gemini"], true),
    ];
    let model = "gemini/gemini-2.5-flash";
    let need = ModelNeed::new(model, false, true);
    let plan = resolve_execution_plan(&[need], &probes, Some("antigravity"));
    assert!(plan.is_admitted(), "{:?}", plan.pin_refusal);
    let lane = plan.lane(model).expect("admitted");
    assert_eq!(lane.plan.access, "antigravity");
    assert_eq!(lane.plan.chosen, AccessClass::Harness);
    assert_eq!(plan.seat.as_deref(), Some("antigravity"));
}

/// No configured path at all: the lane is REFUSED with the env-var
/// witness — the plan is not admitted, the run stops before task 1
/// (the key used to « sail to the endpoint »).
#[test]
fn an_unconfigured_only_path_refuses_the_lane_before_task_one() {
    let probes = vec![api_probe("mistral", false)];
    let plan = resolve_execution_plan(&[infer("mistral/mistral-small-latest")], &probes, None);
    assert!(!plan.is_admitted());
    let (model, refusal) = plan.first_refused().expect("refused");
    assert_eq!(model, "mistral/mistral-small-latest");
    assert!(
        refusal.rejected[0]
            .witness
            .contains("MISTRAL_API_KEY unset"),
        "{}",
        refusal.rejected[0].witness
    );
}

/// The mock rehearsal always resolves — probes exclude it, the
/// bridge synthesizes its keyless candidate (one candidate: the
/// announce stays silent).
#[test]
fn mock_resolves_keyless_on_every_machine() {
    let plan = resolve_execution_plan(&[infer("mock/echo")], &[], None);
    let lane = plan.lane("mock/echo").expect("mock admits");
    assert_eq!(lane.plan.chosen, AccessClass::Mock);
    assert_eq!(lane.candidates, 1);
    assert!(plan.is_admitted());
}

/// A templated model is not a static fact — absent from the plan,
/// never guessed (the dispatch layer judges it).
#[test]
fn templated_models_never_enter_the_plan() {
    let plan = resolve_execution_plan(
        &[infer("mock/echo"), infer("${{ inputs.model }}")],
        &[],
        None,
    );
    assert_eq!(plan.lanes.len(), 1);
    assert!(plan.is_admitted());
}

/// An explicit `--access api` keeps the metered path even when a
/// ready seat outranks it — a pin is a pin (never a substitute), and
/// the plan spawns no seat.
#[cfg(feature = "access-harness")]
#[test]
fn an_api_pin_keeps_the_key_path_and_spawns_no_seat() {
    let probes = vec![
        api_probe("openai", true),
        harness_probe("codex", &["openai"], true),
    ];
    let plan = resolve_execution_plan(&[infer("openai/gpt-5-mini")], &probes, Some("api"));
    assert!(plan.is_admitted(), "{:?}", plan.pin_refusal);
    let lane = plan.lane("openai/gpt-5-mini").expect("pinned api lane");
    assert_eq!(lane.plan.chosen, AccessClass::Api);
    assert!(lane.plan.pinned);
    assert_eq!(plan.seat, None);
    assert_eq!(plan.seat_for("openai/gpt-5-mini"), None);
}

/// A seat pin serves EVERY static model (the envelope `model:` is a
/// hint under a seat pin) and the seat is the pinned product token.
#[cfg(feature = "access-harness")]
#[test]
fn a_seat_pin_serves_every_model() {
    let probes = vec![harness_probe("codex", &["openai"], true)];
    let plan = resolve_execution_plan(
        &[
            infer("openai/gpt-5-mini"),
            infer("anthropic/claude-sonnet-4-6"),
        ],
        &probes,
        Some("codex"),
    );
    assert!(plan.is_admitted(), "{:?}", plan.pin_refusal);
    assert_eq!(plan.seat.as_deref(), Some("codex"));
    assert_eq!(plan.seat_for("anthropic/claude-sonnet-4-6"), Some("codex"));
    for (_, lane) in plan.admitted() {
        assert_eq!(
            lane.plan.billing,
            BillingClass::Unknown,
            "a seat's lane is never priced"
        );
    }
}

/// An unsatisfied pin refuses the whole plan with the pin judge's
/// own teaching (NIKA-180x) — the runtime never sees it.
#[test]
fn an_unknown_pin_token_refuses_the_plan() {
    let plan = resolve_execution_plan(&[infer("mock/echo")], &[], Some("locale"));
    assert!(!plan.is_admitted());
    assert!(matches!(
        plan.pin_refusal,
        Some(PinRefusal::UnknownToken { .. })
    ));
    assert_eq!(plan.seat, None);
}

/// One seat per run: once a lane rides a seat (the sole path for its
/// provider), another ready seat that serves a second provider steps
/// aside with a witness, and the second lane falls to its next path.
#[cfg(feature = "access-harness")]
#[test]
fn one_seat_per_run_the_second_harness_row_steps_aside() {
    let probes = vec![
        api_probe("openai", true),
        api_probe("anthropic", false),
        harness_probe("codex", &["openai"], true),
        harness_probe("claude-code", &["anthropic"], true),
    ];
    let needs = [
        ModelNeed::new("anthropic/claude-sonnet-4-6", false, true),
        infer("openai/gpt-5-mini"),
    ];
    let plan = resolve_execution_plan(&needs, &probes, None);
    assert!(plan.is_admitted());
    assert_eq!(
        plan.seat.as_deref(),
        Some("claude-code"),
        "the first harness lane seats"
    );
    let second = plan.lane("openai/gpt-5-mini").expect("admitted");
    assert_eq!(
        second.plan.chosen,
        AccessClass::Api,
        "codex steps aside · api serves"
    );
    let witness = second
        .plan
        .rejected
        .iter()
        .find(|r| r.access == "codex")
        .expect("witness");
    assert!(
        witness.witness.contains("one seat per run"),
        "{}",
        witness.witness
    );
    assert_eq!(plan.seat_for("openai/gpt-5-mini"), None);
    assert_eq!(
        plan.seat_for("anthropic/claude-sonnet-4-6"),
        Some("claude-code")
    );
}

/// W3-F1 · a seat is TWO binaries: with the product gone and only the
/// ACP speaker on PATH, a pin serving an `infer:` refuses (the
/// infer-grade seat spawns the product); a pin serving an `agent:`
/// still stands (ACP is the agent's door).
#[cfg(feature = "access-harness")]
#[test]
fn a_pinned_seat_without_its_product_binary_refuses_an_infer_workflow() {
    let probes = vec![
        api_probe("openai", true),
        harness_probe("codex", &["openai"], true).with_product_present(false),
    ];
    let infer_only =
        resolve_execution_plan_for(&[], &probes, Some("codex"), VerbNeeds::new(true, false));
    assert!(
        matches!(infer_only.pin_refusal, Some(PinRefusal::Unavailable { .. })),
        "{:?}",
        infer_only.pin_refusal
    );
    assert!(infer_only.seat.is_none(), "a refused pin seats nothing");
    let agent_only =
        resolve_execution_plan_for(&[], &probes, Some("codex"), VerbNeeds::new(false, true));
    assert!(
        agent_only.pin_refusal.is_none(),
        "{:?}",
        agent_only.pin_refusal
    );
    assert_eq!(agent_only.seat.as_deref(), Some("codex"));
    // A static model does not change the verdict: the pin still refuses.
    let seated = resolve_execution_plan(&[infer("openai/gpt-5.2")], &probes, Some("codex"));
    assert!(seated.pin_refusal.is_some(), "{:?}", seated.pin_refusal);
    assert!(!seated.is_admitted());
}

/// W3-F3 · a READY path that lost the ranking rides the lane's
/// outranked rows, so the machine row says a choice happened — the
/// signed-in seat that the key outranks, with its witness.
#[cfg(feature = "access-harness")]
#[test]
fn an_outranked_ready_path_rides_the_lane_outranked_rows() {
    let probes = vec![
        api_probe("openai", true),
        harness_probe("codex", &["openai"], true),
    ];
    let plan = resolve_execution_plan(&[infer("openai/gpt-5-mini")], &probes, None);
    let lane = plan.lane("openai/gpt-5-mini").expect("admitted");
    assert_eq!(lane.plan.access, "openai");
    assert!(
        lane.plan.rejected.is_empty(),
        "available to a pin: {:?}",
        lane.plan.rejected
    );
    assert_eq!(lane.plan.outranked.len(), 1, "{:?}", lane.plan.outranked);
    let loser = &lane.plan.outranked[0];
    assert_eq!(loser.access, "codex");
    assert_eq!(
        loser.dimension,
        nika_types::access::RejectionDimension::Outranked
    );
    assert!(
        loser.witness.contains("not proven for `gpt-5-mini` → api"),
        "{}",
        loser.witness
    );
    assert_eq!(
        lane.candidates,
        lane.plan.outranked.len() + 1,
        "one winner, the rest named"
    );
}
