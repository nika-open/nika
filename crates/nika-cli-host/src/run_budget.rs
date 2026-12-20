// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The `--max-cost-usd` pre-run preflight — refuse BEFORE any spend
//! when the STATIC floor (cheapest path · gates closed · first-try:
//! the unavoidable exposure `nika check` computes) already exceeds the
//! budget · warn loud when the ceiling cannot bound everything (the
//! budget gates METERED spend only — local/mock work never trips it).
//!
//! The gate's pure mechanics — the floor refusal + the unbounded-reason
//! tally — descended to [`nika_runtime`] 2026-07-22 (the launch-gate
//! family beside `required_inputs_refusal`); this module is the
//! operator-facing surface (texts · streams · exit codes).

// Host interaction/protocol projection is this module's effect boundary.
#![allow(clippy::disallowed_macros, clippy::print_stdout, clippy::print_stderr)]

use std::collections::{BTreeMap, BTreeSet};

use nika_check::{CheckReport, CostCeiling};
use nika_schema::raw::RawWorkflow;
use serde_json::Value;

use crate::output::exit;

/// Gate the run on the operator budget. `Err(exit_code)` = refuse
/// (exit 2 · nothing was spent) · `Ok(())` = proceed (possibly after
/// the loud unbounded warning on stderr).
///
/// `model_override` — the floor must price the EFFECTIVE model (#342):
/// `--model m` replaces the envelope default at runtime, and the
/// override form IS the delegation idiom agent surfaces teach — a gate
/// that prices the file's model while the run uses another never fires
/// for exactly that population. This form binds no inputs; a host that
/// holds the invocation's validated bindings uses [`preflight_bound`].
///
/// # Errors
/// The unchanged FILE exit code when the static monetary floor refuses.
pub fn preflight(
    wf: &RawWorkflow,
    report: &CheckReport,
    model_override: Option<&str>,
    max_cost_usd: Option<f64>,
    output_json: bool,
    seated_on_harness: bool,
) -> Result<(), u8> {
    let unbound = BTreeMap::new();
    preflight_bound(
        wf,
        report,
        (model_override, &unbound),
        max_cost_usd,
        output_json,
        seated_on_harness,
    )
}

/// The cost gate over a run's frozen plan and its validated bindings (B11 ·
/// descended from the CLI's run adapter): a run every model of which rides a
/// harness seat (`--access codex` and its kin) has its model spend bounded by
/// the seat's subscription, so an unpriced cloud model does not refuse under
/// the cap (`nika_runtime::seated_on_harness`, the answer the run's launch
/// gate reads too). An id this binary cannot resolve, an unpriced paid media
/// call and a priced floor above the cap still refuse. `settled` names the
/// tasks a resumed journal completed: cache hits that spend nothing, so the
/// floor prices the work still to run (NIK-245 · empty on a fresh run).
///
/// # Errors
/// As [`preflight_bound`].
pub fn plan_gate(
    wf: &RawWorkflow,
    report: &CheckReport,
    effective: (Option<&str>, &BTreeMap<String, Value>),
    max_cost_usd: Option<f64>,
    output_json: bool,
    plan: &nika_providers::ExecutionAccessPlan,
    settled: &BTreeSet<String>,
) -> Result<(), u8> {
    // The run's own launch gate asks the same question of the same plan.
    let seated_on_harness = nika_runtime::seated_on_harness(wf, effective, plan);
    preflight_remaining(
        wf,
        report,
        effective,
        (max_cost_usd, settled),
        output_json,
        seated_on_harness,
    )
}

/// [`preflight`] over the workflow as the run binds it (B11): the
/// `(model_override, bindings)` pair is `--model` and the invocation's
/// validated input values, which the runtime's ONE floor law seats before it
/// prices (`nika_runtime::budget_floor_refusal_bound`), so a fan over a bound
/// input is priced at the items given, never at its declared default. The
/// unbounded warning describes that same effective workflow.
///
/// # Errors
/// The unchanged FILE exit code when the static monetary floor refuses.
pub fn preflight_bound(
    wf: &RawWorkflow,
    report: &CheckReport,
    (model_override, bindings): (Option<&str>, &BTreeMap<String, Value>),
    max_cost_usd: Option<f64>,
    output_json: bool,
    seated_on_harness: bool,
) -> Result<(), u8> {
    let fresh = BTreeSet::new();
    preflight_remaining(
        wf,
        report,
        (model_override, bindings),
        (max_cost_usd, &fresh),
        output_json,
        seated_on_harness,
    )
}

/// [`preflight_bound`] over the work still to run: the tasks in `settled`
/// (a resumed journal's successes) leave the floor and the unbounded
/// warning, through the runtime's ONE remaining-work law
/// (`nika_runtime::budget_floor_refusal_remaining`).
fn preflight_remaining(
    wf: &RawWorkflow,
    report: &CheckReport,
    (model_override, bindings): (Option<&str>, &BTreeMap<String, Value>),
    (max_cost_usd, settled): (Option<f64>, &BTreeSet<String>),
    output_json: bool,
    seated_on_harness: bool,
) -> Result<(), u8> {
    let Some(budget) = max_cost_usd else {
        return Ok(());
    };
    let effective = effective_cost(wf, model_override, bindings);
    let cost = nika_runtime::remaining_cost(effective.as_ref().unwrap_or(&report.cost), settled);
    if let Some(err) = nika_runtime::budget_floor_refusal_remaining(
        wf,
        report,
        Some(budget),
        (model_override, bindings),
        (seated_on_harness, None),
        &nika_service_execution::access::provider_probes_env(),
        settled,
    ) {
        crate::run_protocol::emit_diagnostic(&err.to_string(), output_json);
        return Err(exit::FILE);
    }
    if seated_on_harness && !output_json {
        eprintln!(
            "⚠ --max-cost-usd {budget}: the run is seated on a harness — its subscription \
             bounds the seat's own spend; the cap meters the priced builtins only"
        );
    }
    if cost.has_unbounded {
        eprintln!(
            "⚠ --max-cost-usd {budget}: {} — the budget bounds METERED spend \
             only; local/mock work never trips it",
            nika_runtime::unbounded_breakdown(&cost)
        );
    }
    let uncounted = uncounted_mcp_calls(&report.cost.mcp, settled);
    if !uncounted.is_empty() {
        eprintln!(
            "⚠ --max-cost-usd {budget}: the cap does not count {}: no price is known for these \
             MCP calls, and what the service bills comes on top",
            uncounted.join(", ")
        );
    }
    Ok(())
}

/// The `mcp:` calls a cap does not count, each named once as `<tool> (task
/// <id>)`: those no price is known for, of the tasks still to run. A server
/// the registry grants no network is not named.
fn uncounted_mcp_calls(rows: &[nika_check::McpCost], settled: &BTreeSet<String>) -> Vec<String> {
    let mut named: Vec<String> = Vec::new();
    for row in rows {
        let call = format!("{} (task {})", row.tool, row.task);
        let unpriced = row.class == nika_check::McpCostClass::Unpriced;
        if unpriced && !settled.contains(&row.task) && !named.contains(&call) {
            named.push(call);
        }
    }
    named
}

/// The cost envelope of the workflow as the run seats it: the CLI `--model`
/// in the envelope (per-task `model:` keeps winning) and the invocation's
/// bindings, through the runtime's ONE resolver. `None` when that is the file.
fn effective_cost(
    wf: &RawWorkflow,
    model_override: Option<&str>,
    bindings: &BTreeMap<String, Value>,
) -> Option<CostCeiling> {
    nika_runtime::effective_workflow(wf, model_override, bindings)
        .map(|seated| nika_check::check(&seated).cost)
}

/// The operator-facing budget preflight — pure-fn pinned (F4.2: the
/// gate the operator actually touches must not ride untested).
#[cfg(test)]
#[allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::float_cmp
)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use nika_schema::{FileId, ParseMode, parse};
    use serde_json::{Value, json};

    use super::{effective_cost, plan_gate, preflight, preflight_bound, uncounted_mcp_calls};

    /// Under a cap the run names each MCP call no price is known for, once,
    /// and only those of the tasks still to run; a priced call is counted, and
    /// a server granted no network is not named.
    #[test]
    fn the_mcp_calls_a_cap_does_not_count_are_named_once() {
        use nika_check::{McpCalls, McpCost, McpCostClass};
        let row = |task: &str, tool: &str, class| {
            McpCost::new(
                task.to_owned(),
                tool.to_owned(),
                class,
                McpCalls::Literal(1),
            )
        };
        let mut priced = row("pay", "mcp:paid/t", McpCostClass::Priced);
        priced.nano_usd_per_call = Some(2_000_000);
        let rows = [
            row("far", "mcp:remote/t", McpCostClass::Unpriced),
            row("far", "mcp:remote/t", McpCostClass::Unpriced),
            row("near", "mcp:files/read", McpCostClass::Local),
            row("done", "mcp:remote/t", McpCostClass::Unpriced),
            priced,
        ];
        let settled = BTreeSet::from(["done".to_owned()]);
        assert_eq!(
            uncounted_mcp_calls(&rows, &settled),
            ["mcp:remote/t (task far)"]
        );
    }

    #[test]
    fn a_run_seated_on_a_harness_passes_the_cap_with_an_unpriced_cloud_model() {
        // `--access codex` with a model the catalog cannot price: refused unseated, admitted
        // seated (the subscription bounds the seat; the cap meters priced builtins only).
        // Use the runtime's deliberately unpriced canary: a real model may gain a price.
        let yaml = "nika: m\nmodel: \"gemini/nika-b20-unpriced-canary\"\ntasks:\n  \
             a:\n    infer: { prompt: hi, max_tokens: 20 }\n";
        let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
        let report = nika_check::check(&wf);
        assert_eq!(
            preflight(&wf, &report, None, Some(0.05), false, false),
            Err(crate::output::exit::FILE),
            "unseated, an unpriced cloud model under a cap refuses"
        );
        assert_eq!(
            preflight(&wf, &report, None, Some(0.05), false, true),
            Ok(()),
            "seated on a harness, the same run proceeds"
        );
    }

    /// The plan gate seats the cap with the router's answer, as the run's launch gate does:
    /// only a run every model of which rides a harness seat passes the cap with an unpriced
    /// cloud model. A lane the run does not use changes nothing; a model on a key, a plan with
    /// no lane and a second model on a key all refuse.
    #[test]
    fn the_plan_gate_passes_the_cap_only_when_a_seat_serves_every_model() {
        use nika_providers::plan::{ExecutionAccessPlan, LaneVerdict, ResolvedLane};
        use nika_types::access::{AccessClass, AccessPlan};

        const CANARY: &str = "gemini/nika-b20-unpriced-canary";
        const PRICED: &str = "openai/gpt-4.1-mini";
        let parsed =
            |yaml: &str| parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
        let one = parsed(&format!(
            "nika: m\nmodel: \"{CANARY}\"\ntasks:\n  a:\n    infer: {{ prompt: hi, max_tokens: 20 }}\n"
        ));
        let two = parsed(&format!(
            "nika: m\ntasks:\n  a:\n    infer: {{ model: \"{CANARY}\", prompt: hi, max_tokens: 20 }}\n  b:\n    infer: {{ model: \"{PRICED}\", prompt: hi, max_tokens: 20 }}\n"
        ));
        // A plan as the resolver leaves it with no pin: its seat is the first harness lane's
        // access and serves the lanes that chose it.
        let plan_of = |lanes: &[(&str, &str, &str, AccessClass)]| {
            let seat = lanes
                .iter()
                .find(|lane| lane.3 == AccessClass::Harness)
                .map(|lane| lane.2.to_owned());
            let lanes = lanes
                .iter()
                .map(|&(model, provider, access, chosen)| {
                    let lane = AccessPlan::new(
                        model,
                        provider,
                        access,
                        chosen,
                        chosen.default_billing(),
                        false,
                        Vec::new(),
                    );
                    (
                        model.to_owned(),
                        LaneVerdict::Admitted(ResolvedLane::new(lane, 1)),
                    )
                })
                .collect();
            ExecutionAccessPlan::new(lanes, None, seat, None)
        };
        let seated = (CANARY, "gemini", "gemini-cli", AccessClass::Harness);
        let keyed = (CANARY, "gemini", "gemini", AccessClass::Api);
        let other_key = (PRICED, "openai", "openai", AccessClass::Api);
        let bindings = BTreeMap::new();
        for (wf, lanes, passes) in [
            (&one, vec![seated], true),
            (&one, vec![seated, other_key], true),
            (&one, vec![keyed], false),
            (&one, Vec::new(), false),
            (&two, vec![seated, other_key], false),
        ] {
            let report = nika_check::check(wf);
            let plan = plan_of(&lanes);
            assert_eq!(
                nika_runtime::seated_on_harness(wf, (None, &bindings), &plan),
                passes,
                "{lanes:?}"
            );
            let verdict = plan_gate(
                wf,
                &report,
                (None, &bindings),
                Some(0.05),
                false,
                &plan,
                &BTreeSet::new(),
            );
            let expected = if passes {
                Ok(())
            } else {
                Err(crate::output::exit::FILE)
            };
            assert_eq!(verdict, expected, "{lanes:?}");
        }
    }

    /// Two tasks on one unpriced model and two routes: the cap's gate asks the route of each
    /// task. Both on the seat, the subscription bounds them and the gate passes; one task on its
    /// own API route unseats the run, and the cap refuses the unpriced call before any spend.
    #[test]
    fn the_cap_gate_asks_the_route_of_each_task() {
        use nika_providers::probe::{ExecutionLocus, ProviderProbe, ProviderReadiness};
        const CANARY: &str = "gemini/nika-b20-unpriced-canary";
        let seat = nika_providers::probe::harness_access_probe(
            "gemini-cli",
            vec!["gemini".to_owned()],
            true,
            true,
            true,
        );
        let key = ProviderProbe::new(
            "gemini",
            true,
            true,
            "GEMINI_API_KEY",
            false,
            ProviderReadiness::new(
                true,
                true,
                None,
                None,
                true,
                ExecutionLocus::Cloud,
                nika_types::access::AccessClass::Api,
            ),
            "https://fixture.invalid",
        );
        let bindings = BTreeMap::new();
        for (own, passes) in [
            ("", true),
            (", access: { via: gemini, protocol: api }", false),
        ] {
            let yaml = format!(
                "nika: two\nmodel: {CANARY}\nrun:\n  access: {{ via: gemini-cli, protocol: acp }}\n\
                 permits: {{}}\ntasks:\n  write:\n    agent: {{ prompt: w }}\n  paint:\n    agent: \
                 {{ prompt: p{own} }}\n"
            );
            let wf = parse(&yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
            let report = nika_check::check(&wf);
            let rows = [seat.clone(), key.clone()];
            let plan =
                nika_service_execution::access::resolve_plan_over(&wf, &report, None, None, &rows);
            assert!(plan.is_admitted(), "{own}: {:?}", plan.refusal());
            let verdict = plan_gate(
                &wf,
                &report,
                (None, &bindings),
                Some(0.05),
                false,
                &plan,
                &BTreeSet::new(),
            );
            let expected = if passes {
                Ok(())
            } else {
                Err(crate::output::exit::FILE)
            };
            assert_eq!(verdict, expected, "{own}");
        }
    }

    /// #342 — the delegation idiom (`--model <p/m> --max-cost-usd <usd>`):
    /// the file says mock (floor $0, would pass); the OVERRIDE is a priced
    /// model whose bounded floor exceeds the budget — the gate must refuse
    /// BEFORE any spend, exactly like the in-file form.
    #[test]
    fn override_prices_the_effective_model_and_refuses_at_the_gate() {
        let yaml = "nika: m\ntasks:\n  \
             a:\n    infer: { prompt: hi, max_tokens: 1000000, model: \"mock/echo\" }\n";
        let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
        let report = nika_check::check(&wf);
        assert_eq!(
            report.cost.min_path_total_usd, 0.0,
            "the FILE's floor is zero — the un-overridden gate would pass"
        );
        // Task-level model wins over the envelope — the override swaps the
        // ENVELOPE default, so the fixture's model must live there instead.
        let yaml = "nika: m\nmodel: \"mock/echo\"\ntasks:\n  \
             a:\n    infer: { prompt: hi, max_tokens: 1000000 }\n";
        let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
        let report = nika_check::check(&wf);
        let refused = preflight(
            &wf,
            &report,
            Some("anthropic/claude-sonnet-5"),
            Some(0.000_001),
            false,
            false,
        );
        assert_eq!(
            refused,
            Err(crate::output::exit::FILE),
            "the effective (overridden) model's floor must trip the gate"
        );
        // The exact same call WITHOUT the override passes — the file's
        // mock floor is zero (the pre-#342 behavior, still correct there).
        assert_eq!(
            preflight(&wf, &report, None, Some(0.000_001), false, false),
            Ok(())
        );
    }

    /// The mirror: an expensive in-file model overridden to mock must NOT
    /// refuse — the effective floor is zero (offline preview idiom).
    #[test]
    fn override_to_mock_drops_the_floor_and_passes() {
        let yaml = "nika: m\nmodel: \"anthropic/claude-sonnet-5\"\ntasks:\n  \
             a:\n    infer: { prompt: hi, max_tokens: 1000000 }\n";
        let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
        let report = nika_check::check(&wf);
        assert!(
            report.cost.min_path_total_usd > 0.000_001,
            "the FILE's floor alone would refuse"
        );
        assert_eq!(
            preflight(
                &wf,
                &report,
                Some("mock/echo"),
                Some(0.000_001),
                false,
                false
            ),
            Ok(()),
            "the effective (mock) floor is zero — no refusal"
        );
    }

    /// Task-level `model:` keeps winning over the CLI override (the
    /// runtime's precedence, mirrored in the effective envelope).
    #[test]
    fn task_level_model_still_beats_the_override_in_the_effective_floor() {
        let yaml = "nika: m\nmodel: \"mock/echo\"\ntasks:\n  \
             a:\n    infer: { prompt: hi, max_tokens: 1000000, model: \"mock/echo\" }\n";
        let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
        let cost = effective_cost(&wf, Some("anthropic/claude-sonnet-5"), &BTreeMap::new())
            .expect("the override seats a copy");
        assert_eq!(
            cost.min_path_total_usd, 0.0,
            "the task pinned mock explicitly — the override must not reprice it"
        );
    }

    fn image_generate_yaml(provider: &str) -> String {
        format!(
            "nika: b24\npermits: {{ tools: [\"nika:image_generate\"], fs: {{ write: [\"./out/**\"] }} }}\ntasks:\n  og:\n    invoke: {{ tool: \"nika:image_generate\", args: {{ provider: {provider}, prompt: \"a monarch butterfly\", output_dir: \"./out\" }} }}\n"
        )
    }

    /// B24 / issue 1296: a priced builtin whose catalog floor already
    /// exceeds `--max-cost-usd` must refuse at the CLI preflight — the
    /// same constructor the runtime admission gate speaks.
    #[test]
    fn priced_image_builtin_refuses_a_tiny_cap_and_passes_a_generous_one() {
        let wf = parse(
            &image_generate_yaml("xai"),
            FileId::new(0),
            ParseMode::Strict,
        )
        .expect("fixture parses");
        let report = nika_check::check(&wf);
        assert!(report.is_clean(), "fixture checks clean: {report:?}");
        assert_eq!(
            preflight(&wf, &report, None, Some(0.001), false, false),
            Err(crate::output::exit::FILE),
            "xAI image floor $0.02 refuses cap $0.001 before any HTTP"
        );
        assert_eq!(
            preflight(&wf, &report, None, Some(1.00), false, false),
            Ok(()),
            "cap 1.00 admits the $0.02 floor"
        );
    }

    /// A fan over `inputs.xs` declaring `default`, each item one paid call.
    fn input_fan(default: &str) -> nika_schema::raw::RawWorkflow {
        let yaml = format!(
            "nika: fan\ninputs:\n  xs: {{ type: {{ array: string }}, required: false, default: {default} }}\ntasks:\n  ask:\n    for_each: {{ items: \"${{{{ inputs.xs }}}}\" }}\n    infer: {{ prompt: hi, max_tokens: 512, model: \"deepseek/deepseek-v4-pro\" }}\n"
        );
        parse(&yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses")
    }

    /// `preflight_bound` under `cap` with `xs` bound to `value` (unbound when `None`).
    fn gate(wf: &nika_schema::raw::RawWorkflow, value: Option<Value>, cap: f64) -> Result<(), u8> {
        let bindings: BTreeMap<String, Value> =
            value.map(|v| ("xs".to_owned(), v)).into_iter().collect();
        let report = nika_check::check(wf);
        preflight_bound(wf, &report, (None, &bindings), Some(cap), false, false)
    }

    /// B11 · B1: the Host preflight prices the items the invocation gives, not the declared
    /// default: one given over five fits where five alone refuse, five given over one refuse
    /// where one alone fits, and the unbound form keeps pricing the default.
    #[test]
    fn a_bound_fan_is_priced_at_the_items_given() {
        let (one, five) = (
            input_fan("[\"a\"]"),
            input_fan("[\"a\", \"b\", \"c\", \"d\", \"e\"]"),
        );
        let per_call = nika_check::check(&one).cost.min_path_total_usd;
        let cap = 3.0 * per_call;
        let refused = Err(crate::output::exit::FILE);
        assert_eq!(
            gate(&five, None, cap),
            refused,
            "the five-item default refuses"
        );
        assert_eq!(
            gate(&five, Some(json!(["a"])), cap),
            Ok(()),
            "one given fits"
        );
        assert_eq!(gate(&one, None, cap), Ok(()), "the one-item default fits");
        let given = json!(["a", "b", "c", "d", "e"]);
        assert_eq!(gate(&one, Some(given), cap), refused, "five given refuse");
        let report = nika_check::check(&five);
        assert_eq!(
            preflight(&five, &report, None, Some(cap), false, false),
            refused,
            "the unbound form still prices the default"
        );
    }

    /// A bound value that is not a list never falls back to the declared default, and an
    /// explicit empty list is zero calls, even under an explicit zero cap.
    #[test]
    fn a_bound_non_list_or_empty_list_never_prices_the_default() {
        let five = input_fan("[\"a\", \"b\", \"c\", \"d\", \"e\"]");
        let per_call = nika_check::check(&five).cost.min_path_total_usd / 5.0;
        assert_eq!(gate(&five, Some(json!("a")), 3.0 * per_call), Ok(()));
        assert_eq!(
            gate(&five, Some(json!([])), 0.0),
            Ok(()),
            "zero items, zero floor"
        );
        assert_eq!(
            gate(&five, None, 0.0),
            Err(crate::output::exit::FILE),
            "the default under a zero cap refuses"
        );
    }

    /// The bound path keeps the harness exemption and the priced-builtin floor.
    #[test]
    fn the_bound_path_keeps_the_harness_and_builtin_controls() {
        let yaml = "nika: m\nmodel: \"gemini/nika-b20-unpriced-canary\"\ntasks:\n  \
             a:\n    infer: { prompt: hi, max_tokens: 20 }\n";
        let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
        let report = nika_check::check(&wf);
        let bindings = BTreeMap::new();
        let bound =
            |seated| preflight_bound(&wf, &report, (None, &bindings), Some(0.05), false, seated);
        assert_eq!(bound(false), Err(crate::output::exit::FILE));
        assert_eq!(bound(true), Ok(()), "seated on a harness, the run proceeds");
        let wf = parse(
            &image_generate_yaml("xai"),
            FileId::new(0),
            ParseMode::Strict,
        )
        .expect("fixture parses");
        let report = nika_check::check(&wf);
        assert_eq!(
            preflight_bound(&wf, &report, (None, &bindings), Some(0.001), false, false),
            Err(crate::output::exit::FILE),
            "the xAI image floor still refuses a tiny cap"
        );
    }

    /// NIK-245 · a resume's preflight prices the work still to run. The image
    /// the paused leg made is served from its journal (a cache hit), so the
    /// cap that leg left, below the whole floor, admits the answer at the gate;
    /// a fresh run under the same cap still refuses the $0.02 image.
    #[test]
    fn a_resumed_preflight_prices_only_the_work_still_to_run() {
        let yaml = image_generate_yaml("xai").replace(
            "\"nika:image_generate\"]",
            "\"nika:image_generate\", \"nika:prompt\"]",
        ) + "  keep:\n    after: { og: success }\n    invoke: { tool: \"nika:prompt\", args: { mode: confirm, message: \"Keep it?\" } }\n";
        let wf = parse(&yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
        let report = nika_check::check(&wf);
        assert!(report.is_clean(), "fixture checks clean: {report:?}");
        let plan = nika_providers::resolve_execution_plan(&[], &[], None);
        let bindings = BTreeMap::new();
        let gate = |settled: &BTreeSet<String>| {
            super::plan_gate(
                &wf,
                &report,
                (None, &bindings),
                Some(0.01),
                false,
                &plan,
                settled,
            )
        };
        assert_eq!(
            gate(&BTreeSet::new()),
            Err(crate::output::exit::FILE),
            "a fresh run: the $0.02 image floor refuses $0.01"
        );
        assert_eq!(
            gate(&BTreeSet::from(["og".to_owned()])),
            Ok(()),
            "resumed: the image is a cache hit, the gate costs nothing"
        );
    }

    #[test]
    fn mock_image_builtin_passes_a_tiny_cap() {
        let wf = parse(
            &image_generate_yaml("mock"),
            FileId::new(0),
            ParseMode::Strict,
        )
        .expect("fixture parses");
        let report = nika_check::check(&wf);
        assert_eq!(
            preflight(&wf, &report, None, Some(0.001), false, false),
            Ok(()),
            "mock image is unpriced — rehearsal under a tight cap stays legal"
        );
    }

    /// C-D3 · a paid media call the catalog cannot price refuses at the CLI
    /// preflight under any cap, through the runtime's ONE floor law, even on
    /// a harness seat (the call bills its own provider key, which no seat
    /// bounds); uncapped, the preflight lets it run and the settlement
    /// counts it unpriced. Mock media stays legal under a zero cap.
    #[test]
    fn unpriced_media_refuses_every_cap_and_mock_media_does_not() {
        let fixture = |tool: &str, args: &str| {
            let yaml = format!(
                "nika: c-d3\npermits: {{ tools: [\"{tool}\"], fs: {{ write: [\"./out/**\"] }} }}\ntasks:\n  media:\n    invoke: {{ tool: \"{tool}\", args: {{ {args}, output_dir: \"./out\" }} }}\n"
            );
            parse(&yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses")
        };
        // Still unpriced: OpenAI's default voice, an ElevenLabs id outside the
        // price page's families, the image models OpenAI shuts down on
        // 2026-12-01, a Gemini id the dated table does not list.
        for (tool, args) in [
            ("nika:tts_generate", "provider: openai, text: hi"),
            (
                "nika:tts_generate",
                "model: eleven_multilingual_v1, text: hi",
            ),
            (
                "nika:image_generate",
                "model: gpt-image-1.5, prompt: a star",
            ),
            (
                "nika:image_generate",
                "model: gemini-2.0-flash-preview-image-generation, prompt: a star",
            ),
        ] {
            let wf = fixture(tool, args);
            let report = nika_check::check(&wf);
            assert!(report.is_clean(), "fixture checks clean: {report:?}");
            for seated in [false, true] {
                assert_eq!(
                    preflight(&wf, &report, None, Some(5.0), false, seated),
                    Err(crate::output::exit::FILE),
                    "{tool} {{ {args} }} seated={seated}"
                );
            }
            assert_eq!(
                preflight(&wf, &report, None, None, false, false),
                Ok(()),
                "no cap, no refusal: {tool} {{ {args} }}"
            );
        }
        // C-D3 · the models the dated media table prices pass a cap their
        // floor fits, and refuse one it does not (gpt-image-2 high is
        // $0.211 an image at 1024x1024).
        for (tool, args) in [
            ("nika:tts_generate", "provider: elevenlabs, text: hi"),
            ("nika:tts_generate", "model: tts-1, text: hi"),
            ("nika:image_generate", "provider: openai, prompt: a star"),
            ("nika:image_generate", "provider: gemini, prompt: a star"),
        ] {
            let wf = fixture(tool, args);
            let report = nika_check::check(&wf);
            assert!(report.is_clean(), "fixture checks clean: {report:?}");
            assert_eq!(
                preflight(&wf, &report, None, Some(5.0), false, false),
                Ok(()),
                "{tool} {{ {args} }}"
            );
        }
        let wf = fixture(
            "nika:image_generate",
            "provider: openai, size: 1024x1024, quality: high, prompt: a star",
        );
        let report = nika_check::check(&wf);
        assert_eq!(
            preflight(&wf, &report, None, Some(0.2), false, false),
            Err(crate::output::exit::FILE),
            "the floor exceeds the cap"
        );
        // The keyless `system` voice bills no provider: a beat keeps speech
        // under its cap this way (the run counts it unpriced local work).
        for args in ["provider: mock, text: hi", "provider: system, text: hi"] {
            let wf = fixture("nika:tts_generate", args);
            let report = nika_check::check(&wf);
            assert!(report.is_clean(), "fixture checks clean: {report:?}");
            assert_eq!(
                preflight(&wf, &report, None, Some(0.0), false, false),
                Ok(()),
                "{args}"
            );
        }
    }
}
