// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The `--dry-run` lane: model swap, refusal, then one honest preview.
//! The access half is a PROJECTION of the frozen plan the run would
//! execute (One Door · wave 1): the preview refuses exactly where the
//! run refuses and shows exactly the lanes the run rides — it resolves
//! nothing of its own.

use std::collections::{BTreeMap, BTreeSet};

use nika_check::CheckReport;
use nika_cli_host::oracle::ChildAccess;
use nika_providers::ExecutionAccessPlan;
use nika_providers::probe::ProviderProbe;
use nika_schema::raw::RawWorkflow;
use nika_types::access::AccessClass;
use serde_json::Value;

use super::{RunVerdict, exit};
use crate::Theme;

/// Apply `--model` and re-check the envelope the preview will describe. The
/// lane is admitted: it reads no file again, and the remote MCP servers the
/// tasks reach come from the `admitted` report.
pub(super) fn swap(
    wf: &RawWorkflow,
    model: &str,
    admitted: &CheckReport,
    access_pin: Option<&str>,
) -> Result<(RawWorkflow, CheckReport), Box<(RawWorkflow, CheckReport)>> {
    let swapped = crate::verbs::with_model_override(wf, model);
    let mut report = nika_check::check(&swapped);
    (report.connections.mcp_reaches).clone_from(&admitted.connections.mcp_reaches);
    crate::verbs::stamp_judged_semantic(&swapped, &mut report);
    // The MODELS rung as the check that would render a refusal judges it (#2371).
    let models = nika_cli_host::oracle::models_audit(&swapped, &report, access_pin);
    let thinking = crate::verbs::check::models_rung::thinking_findings(&swapped);
    if report.is_clean() && models.findings.is_empty() && thinking.is_empty() {
        Ok((swapped, report))
    } else {
        Err(Box::new((swapped, report)))
    }
}

/// What the real run's budget gate says of this workflow (#2412). The preview
/// executes nothing and exits 0 whatever it says; it names the refusal in the
/// words of the run's own machine envelope (NIKA-1709), or the admission.
pub(super) struct BudgetVerdict {
    cap: f64,
    verdict: Judged,
}

/// The three things a real run does under a cap.
enum Judged {
    /// It starts: the cost floor is within the cap.
    Admitted,
    /// It asks once for a price the admission does not know, and is refused where nothing can
    /// answer (#2549). A cap alone never admits it.
    Asked(String),
    /// It is refused, in these words.
    Refused(String),
}

impl BudgetVerdict {
    /// The unknown-price review first, as the run holds it, then the run's own floor gate
    /// (`nika_runtime::budget_floor_refusal_remaining`, the law `budget::plan_gate` applies),
    /// over the same plan, `--model` and bound inputs, for a fresh run. `None` without a cap
    /// (`--max-cost-usd` or the project `ceiling:`).
    pub(super) fn judge(
        wf: &RawWorkflow,
        report: &CheckReport,
        effective: (Option<&str>, &BTreeMap<String, Value>),
        cap: Option<f64>,
        plan: &ExecutionAccessPlan,
    ) -> Option<Self> {
        let cap = cap?;
        if let Some(verdict) = unknown_price(wf, effective, cap, plan) {
            return Some(Self { cap, verdict });
        }
        let refusal = nika_runtime::budget_floor_refusal_remaining(
            wf,
            report,
            Some(cap),
            effective,
            (
                nika_runtime::seated_on_harness(wf, effective, plan),
                Some(plan),
            ),
            &nika_service_execution::access::provider_probes_env(),
            &BTreeSet::new(),
        )
        .map(|error| super::epilogue::envelope_message(&error.to_string()).to_owned());
        let verdict = refusal.map_or(Judged::Admitted, Judged::Refused);
        Some(Self { cap, verdict })
    }

    /// The preview's `budget:` line.
    fn line(&self) -> String {
        match &self.verdict {
            Judged::Refused(why) => format!("budget: a real run would be refused — {why}"),
            Judged::Asked(why) => format!("budget: not admitted by the cap — {why}"),
            Judged::Admitted => format!(
                "budget: admitted — at its declared limits the cheapest path of this workflow is \
                 within the cap {}",
                nika_display::format::fmt_cost_usd(self.cap)
            ),
        }
    }

    /// The `budget` object of the JSON preview.
    fn json(&self) -> Value {
        match &self.verdict {
            Judged::Refused(why) | Judged::Asked(why) => serde_json::json!({
                "cap_usd": self.cap,
                "admitted": false,
                "code": nika_cli_host::run_protocol::first_nika_code(why),
                "message": why,
            }),
            Judged::Admitted => serde_json::json!({ "cap_usd": self.cap, "admitted": true }),
        }
    }
}

/// What the run's unknown-price review says before any floor is judged (#2549): the order and
/// the judges of `nika_cli_host::run_cost::prepare`, without its journal. `None` when the run
/// needs no fresh choice, a run bounded at zero requests included.
fn unknown_price(
    wf: &RawWorkflow,
    (model_override, inputs): (Option<&str>, &BTreeMap<String, Value>),
    cap: f64,
    plan: &ExecutionAccessPlan,
) -> Option<Judged> {
    use nika_service_execution::run_cost;
    let config = nika_runtime::compose::config_from_env();
    let unknown = match run_cost::unknown_routes(plan, &config) {
        Ok(unknown) => unknown,
        Err(why) => return Some(Judged::Refused(why)),
    };
    if unknown.is_empty() {
        return run_cost::observes(wf, plan, &config, model_override, Some(inputs))
            .err()
            .map(Judged::Refused);
    }
    let models: Vec<&str> = unknown.iter().map(|(model, _)| model.as_str()).collect();
    // The run's refusal opens with the same two words, then speaks of its own admission.
    let named: Vec<String> = models.iter().map(|model| format!("`{model}`")).collect();
    let why = format!(
        "price unknown: this version of nika has no exact price for {}",
        named.join(", ")
    );
    Some(
        match run_cost::dispatch_bound(wf, plan, unknown.len(), inputs) {
            Ok(bound) if bound.requests() == 0 => return None,
            Ok(_) if cap <= 0.0 => {
                Judged::Refused(format!("{why}; a cap of $0 refuses an unknown price"))
            }
            Ok(_) => Judged::Asked(format!(
                "{why}; a real run asks you once, in a terminal, and is refused where nobody \
                 can answer"
            )),
            Err(shape) => Judged::Refused(format!("{why}; {shape}")),
        },
    )
}

/// Preview the overridden pair, or emit the same refusal as `nika check`.
/// `plan` is the run's frozen access plan, already resolved over the
/// effective models (the `--model` override applied by the resolver), and
/// `probes` the access rows it was resolved on, the seats' included: a model a
/// seat serves under its own name is judged where the run judges it (#2551);
/// `inputs` the values this invocation binds, whose lists the preview counts;
/// `budget` is what the real run's budget gate says, under a cap; `children` what the seats of
/// the children say (a blocked one stopped the preview before this, as it stops the run).
#[allow(clippy::fn_params_excessive_bools, clippy::too_many_arguments)]
pub(super) fn lane(
    file: &str,
    source: &str,
    wf: &RawWorkflow,
    report: &CheckReport,
    skills: &nika_schema::ResolvedSkills,
    repair_target: nika_display::check_render::RepairTarget,
    (model_override, inputs): (Option<&str>, &BTreeMap<String, Value>),
    (plan, probes): (&ExecutionAccessPlan, &[ProviderProbe]),
    (budget, children): (Option<&BudgetVerdict>, &ChildAccess),
    json: bool,
    theme: Theme,
    output_json: bool,
) -> RunVerdict {
    let models =
        nika_execution::model_admission_findings_for_plan(wf, model_override, probes, Some(plan));
    if !models.is_empty() {
        super::epilogue::emit_diagnostic(&models.join("\n"), output_json || json);
        return RunVerdict::bare(exit::FILE);
    }
    if let Some(model) = model_override {
        match swap(wf, model, report, plan.pin.as_deref()) {
            Ok((wf, report)) => {
                if let Some(verdict) = access_refusal(plan, output_json) {
                    return verdict;
                }
                if let Some(verdict) = seat_refusal(&wf, &report, plan, output_json || json) {
                    return verdict;
                }
                let previewed = (&wf, &report, inputs);
                let shown = verdict(file, previewed, (plan, budget, children), json, theme);
                return RunVerdict::bare(shown);
            }
            Err(refused) => {
                let (wf, report) = *refused;
                let out = crate::verbs::check::run_admitted_pair(
                    source,
                    file,
                    repair_target,
                    (&wf, &report, skills),
                    plan.pin.as_deref(),
                    json,
                    theme,
                );
                // A machine reader never gets a passing check before the refusal (#2371).
                if !(out.code == exit::OK && (output_json || json)) {
                    super::epilogue::emit_diagnostic(&out.text, output_json);
                }
                return RunVerdict::bare(super::epilogue::refusal_code(
                    out.code,
                    output_json || json,
                ));
            }
        }
    }
    if let Some(verdict) = access_refusal(plan, output_json) {
        return verdict;
    }
    if let Some(verdict) = seat_refusal(wf, report, plan, output_json || json) {
        return verdict;
    }
    RunVerdict::bare(verdict(
        file,
        (wf, report, inputs),
        (plan, budget, children),
        json,
        theme,
    ))
}

/// The SAME refusal the runtime's admission belt speaks
/// ([`nika_runtime::plan_refusal`]): an unsatisfied pin, or a lane with
/// no ready access path on this machine — before any task, on every lane.
fn access_refusal(plan: &ExecutionAccessPlan, output_json: bool) -> Option<RunVerdict> {
    nika_runtime::plan_refusal(plan).map(|error| {
        RunVerdict::bare(super::epilogue::env_refusal(
            &error.to_string(),
            output_json,
        ))
    })
}

/// What the run's seat cannot honour (spec 02 §Subscription harness access: a non-executing
/// preview applies the same access admission meet as a live run): the run refuses the task
/// before anything is sent (NIKA-432 · NIKA-465), so the preview refuses with the same lines
/// `check` blocks RUN READY on. The remedy is an edit to the file, hence its exit (2).
///
/// A task with no model and no seat is refused at admission first, before any task reaches
/// its seat (NIKA-1800): that refusal is the preview's verdict, printed with the run's exit.
fn seat_refusal(
    wf: &RawWorkflow,
    report: &CheckReport,
    plan: &ExecutionAccessPlan,
    machine: bool,
) -> Option<RunVerdict> {
    if nika_runtime::modelless_refusal(wf, plan).is_some() {
        return None;
    }
    let lines = seat_lines(wf, report, plan)?;
    super::epilogue::emit_diagnostic(&lines, machine);
    Some(RunVerdict::bare(exit::FILE))
}

/// The seat blockers of `wf` under `plan`, one per line; `None` when its seats carry it.
fn seat_lines(
    wf: &RawWorkflow,
    report: &CheckReport,
    plan: &ExecutionAccessPlan,
) -> Option<String> {
    let blockers = nika_cli_host::oracle::seat_blockers(wf, report, plan);
    (!blockers.is_empty()).then(|| blockers.join("\n"))
}

fn verdict(
    file: &str,
    (wf, report, inputs): (&RawWorkflow, &CheckReport, &BTreeMap<String, Value>),
    (plan, budget, children): (&ExecutionAccessPlan, Option<&BudgetVerdict>, &ChildAccess),
    json: bool,
    theme: Theme,
) -> u8 {
    // W3-F1 · the preview reads the SAME judge the run's admission reads and exits like the run
    // would (3). W3-F13 · a model-less infer with no seat has no path, and it says so before task 1.
    let refusal =
        nika_runtime::plan_refusal(plan).or_else(|| nika_runtime::modelless_refusal(wf, plan));
    // #2227 · a `for_each` over an input counts the list this invocation gave.
    let bound = nika_check::analyzer::rendered_collections(wf, inputs);
    let counted = bound.as_ref().unwrap_or(wf);
    if json {
        // A program gets the run's own refusal and exit, never a plan that reads as admitted.
        if let Some(err) = &refusal {
            return super::epilogue::env_refusal(&err.to_string(), true);
        }
        let mut payload = project_access(nika_check::plan::payload(file, counted, report), plan);
        if let Some(budget) = budget {
            payload["budget"] = budget.json();
        }
        if !children.is_empty() {
            payload["access_children"] = children.json();
        }
        println!("{payload:#}");
        return exit::OK;
    }
    // Wave 2 (W1 gauntlet · the seated preview hid the plan): the text
    // preview ALWAYS carries the static plan, then one access line per
    // lane — the same lines the run announces.
    let rendered = crate::verbs::inspect::render_pair(counted, report, theme);
    if !rendered.text.is_empty() {
        println!("{}", rendered.text.trim_end());
    }
    // A refused pin is printed as refused, never « admission satisfied » for a seat this machine
    // lacks.
    if let Some(pin) = &plan.pin {
        if plan.pin_refusal().is_some()
            && let Some(err) = &refusal
        {
            println!("access: pinned `{pin}` · REFUSED · {err} → the run refuses before task 1");
        } else {
            println!("access: pinned `{pin}` · admitted · seat present · sign-in judged at run");
        }
    }
    if plan.pin_refusal().is_none()
        && let Some(err) = &refusal
    {
        println!("access: REFUSED · {err} → the run refuses before task 1");
    }
    // One line per lane: two tasks on one model and two routes give two lines.
    for (row, lane) in plan.admitted() {
        let model = row.label();
        let seat = if lane.plan.chosen == AccessClass::Harness {
            " · subscription seat · usage billed to the seat"
        } else {
            ""
        };
        println!(
            "access: {model} → {} ({} · {}){seat}",
            lane.plan.access,
            lane.plan.chosen.as_str(),
            lane.plan.billing.as_str()
        );
    }
    for line in super::seat_terms_lines(plan) {
        println!("{line}");
    }
    // #2424 · the fallback children the run would warn about, in the run's own words.
    for warning in &children.warnings {
        println!("access: {warning}");
    }
    // The run is refused before its budget is judged.
    if let Some(budget) = budget.filter(|_| refusal.is_none()) {
        println!("{}", budget.line());
    }
    println!("\n  dry-run · plan only · no effects executed");
    if refusal.is_some() {
        return exit::ENV;
    }
    exit::OK
}

/// The `access` block of the JSON preview — the admitted lanes of the
/// frozen plan, and the subscription-quota cost basis when a seat rides
/// the run. A plan with no pin and no lane leaves the payload untouched
/// (a file with no inference has nothing to say about access).
fn project_access(mut payload: serde_json::Value, plan: &ExecutionAccessPlan) -> serde_json::Value {
    // Wave 2 · the ONE lane-row shape (`check --json` · this preview ·
    // the boot manifest carry the same rows).
    let rows = nika_service_execution::access::lane_rows(plan);
    if plan.pin.is_none() && rows.is_empty() {
        return payload;
    }
    let seated = plan
        .admitted()
        .any(|(_, lane)| lane.plan.chosen == AccessClass::Harness);
    // One seat keeps its one key; a run whose tasks ride several lists them all.
    let seats = plan.seats();
    payload["access"] = serde_json::json!({
        "requested": plan.pin,
        "resolved": plan.is_admitted(),
        "seat": (seats.len() == 1).then(|| seats[0]),
        "plans": rows,
    });
    if seats.len() > 1 {
        payload["access"]["seats"] = serde_json::json!(seats);
    }
    if seated {
        let tasks = payload["cost"]["tasks"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|task| {
                serde_json::json!({
                    "task": task.get("task").cloned().unwrap_or(serde_json::Value::Null),
                    "requested_model": task
                        .get("model")
                        .cloned()
                        .unwrap_or(serde_json::Value::Null),
                    "budget": "subscription_quota",
                })
            })
            .collect::<Vec<_>>();
        payload["cost"] = serde_json::json!({
            "basis": "subscription_quota",
            "tasks": tasks,
        });
    }
    payload
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use nika_providers::{ExecutionAccessPlan, LaneVerdict, ResolvedLane};
    use nika_types::access::{AccessClass, AccessPlan, BillingClass};
    use serde_json::json;

    fn provider_rows() -> Vec<super::ProviderProbe> {
        nika_service_execution::access::provider_probes_env()
    }

    fn seated_plan() -> ExecutionAccessPlan {
        let lane = ResolvedLane::new(
            AccessPlan::new(
                "openai/gpt-5.2",
                "openai",
                "codex",
                AccessClass::Harness,
                BillingClass::Unknown,
                true,
                Vec::new(),
            ),
            2,
        );
        ExecutionAccessPlan::new(
            BTreeMap::from([("openai/gpt-5.2".to_owned(), LaneVerdict::Admitted(lane))]),
            Some("codex".to_owned()),
            Some("codex".to_owned()),
            None,
        )
    }

    /// The sentence a run and its dry run print before the first prompt, for a free model a
    /// dated source of the seat's terms lists; a seat whose terms no source states prints none.
    #[test]
    fn a_free_model_on_opencode_prints_its_dated_terms_before_the_first_prompt() {
        let model = "opencode/big-pickle";
        let lane = ResolvedLane::new(
            AccessPlan::new(
                model,
                "opencode",
                "opencode",
                AccessClass::Harness,
                BillingClass::Unknown,
                true,
                Vec::new(),
            ),
            1,
        );
        let plan = ExecutionAccessPlan::new(
            BTreeMap::from([(model.to_owned(), LaneVerdict::Admitted(lane))]),
            Some("opencode".to_owned()),
            Some("opencode".to_owned()),
            None,
        );
        assert_eq!(
            super::super::seat_terms_lines(&plan),
            [
                "seat opencode · opencode/big-pickle is one of its free models: what it receives \
                 may be used to improve the model (https://opencode.ai/docs/console/models, read \
                 2026-12-12)"
            ]
        );
        assert!(super::super::seat_terms_lines(&seated_plan()).is_empty());
    }

    #[test]
    fn a_wrong_seat_refuses_the_preview_on_its_selected_harness() {
        // This verdict is independent of ambient API configuration: the chosen
        // harness cannot consume those endpoints. The shared model-law fixtures
        // explicitly supply the custom endpoint, including mixed API/ACP lanes.
        let source = "nika: preview\nmodel: openai/deepseek-v4-flash-0731\ntasks:\n  answer:\n    infer: { prompt: hi, max_tokens: 512 }\n";
        let wf = nika_schema::parse(
            source,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses");
        let report = nika_check::check(&wf);
        assert!(report.is_clean());
        for model_override in [None, Some("openai/deepseek-v4-flash-0731")] {
            let verdict = super::lane(
                "preview.nika",
                source,
                &wf,
                &report,
                &nika_schema::ResolvedSkills::default(),
                nika_display::check_render::RepairTarget::Stdin,
                (model_override, &BTreeMap::new()),
                (&seated_plan(), &provider_rows()),
                (None, &super::ChildAccess::default()),
                false,
                crate::Theme::new(false, true, false),
                false,
            );
            assert_eq!(verdict.code, super::exit::FILE);
            assert!(verdict.trace.is_none());
        }
    }

    #[test]
    fn subscription_preview_names_request_and_contains_no_numeric_meter() {
        let payload = json!({
            "cost": {
                "bounded_total_usd": 0.25,
                "tasks": [{
                    "task": "answer",
                    "model": "openai/gpt-5.2",
                    "max_tokens": 400,
                    "usd": 0.25
                }]
            }
        });

        let projected = super::project_access(payload, &seated_plan());
        let wire = projected.to_string();
        assert_eq!(projected["access"]["requested"], "codex");
        assert_eq!(projected["access"]["seat"], "codex");
        assert_eq!(projected["access"]["plans"][0]["model"], "openai/gpt-5.2");
        assert_eq!(projected["access"]["plans"][0]["access"], "codex");
        assert_eq!(projected["access"]["plans"][0]["chosen"], "harness");
        assert_eq!(projected["cost"]["basis"], "subscription_quota");
        for forbidden in ["usd", "max_tokens", "responding_model"] {
            assert!(!wire.contains(forbidden), "{forbidden} leaked: {wire}");
        }
        assert!(
            projected["cost"]["tasks"][0]["budget"]
                .as_str()
                .is_some_and(|budget| budget == "subscription_quota")
        );
    }

    /// `run.access: { via: codex, protocol: acp }` cannot carry `max_tokens` (the run
    /// refuses it, NIKA-432, before anything is sent): the preview refuses it too, with the
    /// field named and the file's exit, where it used to print `dry-run · plan only`.
    #[cfg(feature = "access-harness")]
    #[test]
    fn a_field_the_seat_cannot_carry_refuses_the_preview() {
        let seated = |body: &str| {
            format!(
                "nika: preview\nmodel: openai/gpt-5.2\nrun: {{ access: {{ via: codex, protocol: \
                 acp }} }}\ntasks:\n  answer:\n    infer: {{ prompt: \"say hi\"{body} }}\n"
            )
        };
        for (body, code) in [
            (", max_tokens: 400", super::exit::FILE),
            ("", super::exit::OK),
        ] {
            let source = seated(body);
            let wf = nika_schema::parse(
                &source,
                nika_schema::FileId::new(0),
                nika_schema::ParseMode::Strict,
            )
            .expect("fixture parses");
            let report = nika_check::check(&wf);
            assert!(report.is_clean(), "{source}");
            let lines = super::seat_lines(&wf, &report, &seated_plan());
            assert_eq!(
                lines.is_some(),
                code == super::exit::FILE,
                "{source}: {lines:?}"
            );
            if let Some(lines) = lines {
                assert!(
                    lines.contains("NIKA-432") && lines.contains("`max_tokens`"),
                    "{lines}"
                );
            }
            for model_override in [None, Some("openai/gpt-5.2")] {
                let verdict = super::lane(
                    "preview.nika",
                    &source,
                    &wf,
                    &report,
                    &nika_schema::ResolvedSkills::default(),
                    nika_display::check_render::RepairTarget::Stdin,
                    (model_override, &BTreeMap::new()),
                    (&seated_plan(), &provider_rows()),
                    (None, &super::ChildAccess::default()),
                    false,
                    crate::Theme::new(false, true, false),
                    false,
                );
                assert_eq!(verdict.code, code, "{source} · {model_override:?}");
                assert!(verdict.trace.is_none());
            }
        }
    }

    /// The run refuses a model-less task at admission, before task 1 (NIKA-1800, exit 3), so
    /// it never reaches a seat blocker on the same file (an unseated agent's `images:`,
    /// NIKA-465): the preview refuses with the run's refusal and exit, never the seat's.
    #[test]
    fn a_model_less_refusal_comes_before_the_seat() {
        let source = "nika: imgs\npermits:\n  fs:\n    write: [\"./out/**\"]\ntasks:\n  draw:\n    \
                      agent:\n      prompt: draw a cat\n      images: { save: ./out/a.png }\n";
        let wf = nika_schema::parse(
            source,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses");
        let report = nika_check::check(&wf);
        let plan = ExecutionAccessPlan::default();
        assert!(
            super::seat_lines(&wf, &report, &plan).is_some_and(|lines| lines.contains("NIKA-465")),
            "the seat judge blocks this file"
        );
        assert!(nika_runtime::modelless_refusal(&wf, &plan).is_some());
        let verdict = super::lane(
            "imgs.nika",
            source,
            &wf,
            &report,
            &nika_schema::ResolvedSkills::default(),
            nika_display::check_render::RepairTarget::Stdin,
            (None, &BTreeMap::new()),
            (&plan, &provider_rows()),
            (None, &super::ChildAccess::default()),
            false,
            crate::Theme::new(false, true, false),
            false,
        );
        assert_eq!(verdict.code, super::exit::ENV);
        assert!(verdict.trace.is_none());
    }

    /// No pin, no lane (a file with no inference): the payload is left
    /// exactly as the planner wrote it — no empty `access` block.
    #[test]
    fn a_planless_payload_is_left_alone() {
        let payload = json!({ "cost": { "bounded_total_usd": 0.0, "tasks": [] } });
        let projected = super::project_access(payload.clone(), &ExecutionAccessPlan::default());
        assert_eq!(projected, payload);
    }

    /// An unpinned API lane still shows in the machine preview — the
    /// plan speaks whenever it has something to say (`requested` null).
    #[test]
    fn an_unpinned_lane_is_projected_with_a_null_request() {
        let lane = ResolvedLane::new(
            AccessPlan::new(
                "mock/echo",
                "mock",
                "mock",
                AccessClass::Mock,
                BillingClass::Local,
                false,
                Vec::new(),
            ),
            1,
        );
        let plan = ExecutionAccessPlan::new(
            BTreeMap::from([("mock/echo".to_owned(), LaneVerdict::Admitted(lane))]),
            None,
            None,
            None,
        );
        let projected = super::project_access(json!({ "cost": { "tasks": [] } }), &plan);
        assert!(projected["access"]["requested"].is_null());
        assert_eq!(projected["access"]["resolved"], true);
        assert_eq!(projected["access"]["plans"][0]["chosen"], "mock");
        assert!(
            projected["cost"].get("basis").is_none(),
            "no seat, no quota basis"
        );
    }
}
