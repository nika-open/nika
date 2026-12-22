// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The MODELS rung of the check ladder (#320) + the pricing preflight
//! (#213) + the four layered verdicts (ADR-123) — the judges the `check`
//! verb folds, hosted HERE so every door reaches the same ones: the CLI
//! verb re-exports them, and the MCP oracle (which reaches the host,
//! never the CLI) folds the same layers (One Door parity). The
//! finding TYPES live beside their renderer (`nika_display::check_render`).

use nika_display::check_render::{ModelFinding, ModelsAudit, VerdictLayers};
use nika_providers::ExecutionAccessPlan;
use nika_providers::resolve_access::AccessRefusal;
use nika_schema::raw::RawWorkflow;
use nika_types::access::AccessPlan;

/// The admission-time access decision per statically-known model
/// (D-2026-08-04-N1 · P2.5) — the SAME frozen plan the run executes
/// (One Door · wave 1: [`crate::access::resolve_plan`] over this
/// machine's probe rows, verb-eligibility included — an ACP-only seat
/// never serves an `infer:` lane here either). Advisory: `clean` and
/// the exit codes never read it.
#[must_use]
pub fn access_decisions(
    wf: &RawWorkflow,
    report: &nika_check::CheckReport,
) -> Vec<(String, Result<AccessPlan, AccessRefusal>)> {
    crate::access::resolve_plan(wf, report, None, None).into_decisions()
}

/// The R-2 boot-manifest access stamps (P3 B5): `access_pin` verbatim
/// plus `access_plan`, the per-model admission decision as ONE compact
/// JSON text — PROJECTED from the frozen [`ExecutionAccessPlan`] the run
/// executes (One Door · wave 1), never re-derived beside it.
#[must_use]
pub fn boot_access_fields(
    plan: &ExecutionAccessPlan,
) -> Vec<(&'static str, nika_types::resource::Value)> {
    nika_service_execution::access::boot_access_fields(plan)
}

/// The CAPACITY laws in this rung's finding shape (wave 2) — the judge
/// is [`nika_check::capacity_findings`]; the fold sites pin it.
#[must_use]
pub fn capacity_findings(wf: &RawWorkflow) -> Vec<ModelFinding> {
    nika_check::capacity_findings(wf)
        .into_iter()
        .map(|f| ModelFinding::new(f.model, vec![f.task], f.why))
        .collect()
}

/// Whether ANY task in this file will dial a model — the ACCESS
/// question's PREMISE, not its answer.
///
/// False and the question is MOOT: no `infer:`/`agent:` task exists, no
/// seat will ever be asked for, and nothing a reader types can change
/// that. True with no static lane and the question is UNANSWERED: a task
/// dials, but its model arrives at run time. Both used to render
/// `access_ready: None`, and the layers line spelled both `○` (a persona wave ·
/// the operations sceptic: `run ready ○` on a builtin-only file that then ran 3/3 green,
/// with `--access mock` unable to move it).
#[must_use]
pub fn dials_a_model(wf: &RawWorkflow) -> bool {
    wf.tasks.iter().any(|task| {
        matches!(
            task.value.action,
            nika_schema::raw::RawAction::Infer(_) | nika_schema::raw::RawAction::Agent(_)
        )
    })
}

/// The four layered verdicts (wave 2) — computed ONCE beside the exit
/// code from the frozen plan and the folded audit; the render and the
/// JSON both project this value.
#[must_use]
pub fn verdict_layers(
    plan: &ExecutionAccessPlan,
    valid: bool,
    capacity: &[ModelFinding],
) -> VerdictLayers {
    verdict_layers_for(plan, valid, capacity, None)
}

/// What a seat's access line says of its sign-in: the plan does not keep which witness read it
/// (the seat's login command or a sign-in file under `$HOME`), so the words hold for both.
const SEAT_SIGNED_IN: &str = "seat signed in (by its login command or its sign-in file) · \
    the model is proven only by the run";

/// What the access line says of a seat whose application answers without an account
/// ([`nika_types::access::HarnessRuntime::needs_account`] is `false`): no sign-in was read,
/// so none is claimed.
const SEAT_NEEDS_NO_ACCOUNT: &str = "seat installed · needs no account · the model is proven only \
    by the run";

/// One line per route a refusal stops (the run's, a task's own, each member of a choice, each
/// route of a `fallback:` list): the route a run takes blocks; another member of a choice is
/// listed, never a blocker, and a route of a list a launch passes is named by its place in the
/// list, as passed at launch (spec 01 §run · Declared alternatives, « At launch »).
fn refused_route_lines(
    plan: &ExecutionAccessPlan,
    lines: &mut Vec<String>,
    blockers: &mut Vec<String>,
) {
    for refused in plan.refused_routes() {
        let why = pin_message(refused.refusal);
        let line = match (refused.listed.filter(|_| !refused.taken), &plan.pin) {
            (Some(0), _) => format!("the selection passed at launch · {why}"),
            (Some(at), _) => format!("fallback[{}] passed at launch · {why}", at - 1),
            (None, Some(pin)) => format!("pin `{pin}` refused · {why}"),
            (None, None) => format!("declared access refused · {why}"),
        };
        if refused.taken {
            blockers.push(format!("access: {line}"));
        }
        lines.push(line);
    }
}

/// The access line's words for the seat `seat`: [`SEAT_NEEDS_NO_ACCOUNT`] on a seat that needs
/// no account, [`SEAT_SIGNED_IN`] on every other.
fn seat_note(seat: &str) -> &'static str {
    if nika_types::access::HarnessRuntime::lookup(seat).is_some_and(|row| !row.needs_account) {
        SEAT_NEEDS_NO_ACCOUNT
    } else {
        SEAT_SIGNED_IN
    }
}

/// The ACCESS line of one admitted lane, named as [`nika_providers::PlanLane::label`] names it:
/// the path that serves its model, its classes, what is known of it before a run, and the paths
/// it was chosen over. `unserved` is what becomes of its model on a seat that does not get it.
fn admitted_line(
    row: &nika_providers::PlanLane<'_>,
    lane: &nika_providers::ResolvedLane,
    unserved: Option<&str>,
) -> String {
    let note = match lane.plan.chosen {
        nika_types::access::AccessClass::Harness => {
            unserved.unwrap_or_else(|| seat_note(&lane.plan.access))
        }
        nika_types::access::AccessClass::Api => "key present · not validated (check never dials)",
        nika_types::access::AccessClass::Mock => "mock · this model route never dials",
        _ => "present · liveness judged at run",
    };
    let tail =
        chosen_over_with_rejections(lane.candidates, &lane.plan.outranked, &lane.plan.rejected);
    // A catalog nickname is priced, admitted and sent as the wire model it names: the line
    // says which (#2366). A seat's model names are its own, never the catalog's.
    let runs_as = (lane.plan.chosen != nika_types::access::AccessClass::Harness)
        .then(|| nickname_of(row.model))
        .flatten()
        .map(|wire| format!(" · runs as `{wire}`"))
        .unwrap_or_default();
    format!(
        "{} → {} ({} · {} · {}){runs_as} · {note}{tail}",
        row.label(),
        lane.plan.access,
        lane.plan.chosen.as_str(),
        lane.plan.billing.as_str(),
        lane.plan.trust.as_str()
    )
}

/// One line per admitted lane: two tasks on one model and two routes give two lines. A lane a
/// run takes whose seat does not serve its model (`notes`, one per admitted lane, #2577) is a
/// blocker too. Whether there is none.
fn admitted_lines(
    plan: &ExecutionAccessPlan,
    notes: &[Option<String>],
    lines: &mut Vec<String>,
    blockers: &mut Vec<String>,
) -> bool {
    let mut served = true;
    for (at, (row, lane)) in plan.admitted().enumerate() {
        let unserved = notes.get(at).and_then(Option::as_deref);
        let line = admitted_line(&row, lane, unserved);
        if row.taken && unserved.is_some() {
            blockers.push(format!("access: {line}"));
            served = false;
        }
        lines.push(line);
    }
    served
}

/// [`verdict_layers`] with the model-less task the seat must serve
/// (W3-F13): `modelless` names the first `infer:`/`agent:` task whose
/// effective model is empty, including alongside explicit model lanes.
/// A mock lane speaks for its MODEL route only (#1605): the workflow's own
/// tools are not stubbed, and the oracle names those that can still reach
/// the network on a line of their own. The plan alone does not know which verb asks a model: a
/// verdict on a workflow reads that too, and says when a seat does not serve one (#2577).
#[must_use]
pub fn verdict_layers_for(
    plan: &ExecutionAccessPlan,
    valid: bool,
    capacity: &[ModelFinding],
    modelless: Option<&str>,
) -> VerdictLayers {
    verdict_layers_noted(plan, valid, capacity, modelless, &[])
}

/// [`verdict_layers_for`] with what [`crate::own_seat::notes`] says of each lane the plan admits.
pub(crate) fn verdict_layers_noted(
    plan: &ExecutionAccessPlan,
    valid: bool,
    capacity: &[ModelFinding],
    modelless: Option<&str>,
    notes: &[Option<String>],
) -> VerdictLayers {
    let mut lines = Vec::new();
    let mut blockers = Vec::new();
    // W3-F1 · the pin's own verdict (a seat whose binary this machine
    // lacks · an unsatisfied pin) is a blocker before any lane is read; so is
    // the file's own `run.access`/`run.reasoning` refusal with no `--access`
    // pin (an effort the model does not document), which once left ACCESS
    // READY red with no blocker named.
    refused_route_lines(plan, &mut lines, &mut blockers);
    let served = admitted_lines(plan, notes, &mut lines, &mut blockers);
    for (row, refusal) in plan.lanes().filter_map(|row| match row.verdict {
        nika_providers::LaneVerdict::Refused(r) => Some((row, r)),
        _ => None,
    }) {
        let model = row.label();
        let witnesses: Vec<String> = refusal
            .rejected
            .iter()
            .map(nika_types::access::AccessRejection::witness_line)
            .collect();
        let line = if witnesses.is_empty() {
            format!("{model} → no path on this machine")
        } else {
            format!(
                "{model} → no path on this machine · {}",
                witnesses.join(" · ")
            )
        };
        // A member of a choice no run takes by default is a destination, never a blocker.
        if row.taken {
            blockers.push(format!("access: {line}"));
        }
        lines.push(line);
    }
    let modelless_ready = if let Some(task) = modelless {
        // W3-F13 · a model-less infer rides a seat or nothing: the seat of its own route.
        if let Some(seat) = plan.task(task).seat() {
            lines.push(format!(
                "`{task}` → {seat} (harness · seat) · pinned · {}",
                seat_note(seat)
            ));
            true
        } else if plan.pin.is_some() && plan.task(task).pin_refusal().is_some() {
            // The pin named a seat and was refused: its blocker above is the one cause (#2375).
            false
        } else {
            let line = format!(
                "task `{task}` names no model and no seat is pinned · set `model: <provider/name>` or run with `--access <seat>`"
            );
            blockers.push(format!("access: {line}"));
            lines.push(line);
            false
        }
    } else {
        true
    };
    // Every static lane, the pin, and a model-less task's seat requirement
    // must hold together. None of these facts can override another refusal.
    let access_ready =
        if plan.lanes().next().is_some() || modelless.is_some() || plan.pin_refusal().is_some() {
            Some(plan.is_admitted() && served && modelless_ready)
        } else {
            None
        };
    if let Some(first) = capacity.first() {
        blockers.push(format!("capacity: {} · {}", first.model, first.why));
    }
    // A lane whose every route is a seat: the dollar figure is its API counterfactual. A choice
    // with one member on a key is billed there, so it is not unmetered.
    let mut seat_served: Vec<String> = Vec::new();
    let mut metered: Vec<String> = Vec::new();
    for row in plan.lanes() {
        let (label, seated) = (
            row.label(),
            row.admitted()
                .is_some_and(|lane| lane.plan.chosen == nika_types::access::AccessClass::Harness),
        );
        let list = if seated {
            &mut seat_served
        } else {
            &mut metered
        };
        if !list.contains(&label) {
            list.push(label);
        }
    }
    seat_served.retain(|label| !metered.contains(label));
    VerdictLayers::new(valid, access_ready, lines, capacity.is_empty(), blockers)
        .with_seat_served(seat_served)
}

/// Cross `requirements.models` against the RESOLVER (the runnable
/// provider set, [`nika_providers::CANONICAL_IDS`]) — never the vendor
/// catalog, which advertises providers this binary cannot drive (the
/// azure class: cataloged, unresolvable, green until the run died).
#[must_use]
pub fn unresolvable_models(
    report: &nika_check::CheckReport,
    wf: &nika_schema::raw::RawWorkflow,
) -> ModelsAudit {
    unresolvable_models_over(report, wf, &[])
}

/// The MODELS rung over injected effective provider endpoints. Catalog model
/// ownership does not describe an operator's compatible gateway.
#[must_use]
pub fn unresolvable_models_over(
    report: &nika_check::CheckReport,
    wf: &nika_schema::raw::RawWorkflow,
    probes: &[nika_providers::probe::ProviderProbe],
) -> ModelsAudit {
    unresolvable_models_for_plan(report, wf, probes, None)
}

/// Judge the MODELS rung on the selected transport, keeping API endpoint
/// overrides out of the catalog judgment for a selected harness path.
#[must_use]
pub fn unresolvable_models_for_plan(
    report: &nika_check::CheckReport,
    wf: &nika_schema::raw::RawWorkflow,
    probes: &[nika_providers::probe::ProviderProbe],
    plan: Option<&ExecutionAccessPlan>,
) -> ModelsAudit {
    audit_under(
        nika_providers::launch_refusals_per_task,
        (report, wf),
        (probes, plan),
    )
}

/// [`unresolvable_models_for_plan`] for a run that resumes a journal: the names alone. A task the
/// journal finished asks no model, so what a provider still serves is judged over the tasks still
/// to run, once the journal is read ([`nika_runtime::models_refusal`]).
#[must_use]
pub(crate) fn unresolvable_names_for_plan(
    report: &nika_check::CheckReport,
    wf: &nika_schema::raw::RawWorkflow,
    probes: &[nika_providers::probe::ProviderProbe],
    plan: Option<&ExecutionAccessPlan>,
) -> ModelsAudit {
    audit_under(
        nika_providers::resolve_refusals_per_task,
        (report, wf),
        (probes, plan),
    )
}

/// The refusals of a model for the tasks that name it, each on the routes the plan gives it.
type Refusals = fn(
    &str,
    &[String],
    &[nika_providers::probe::ProviderProbe],
    Option<&ExecutionAccessPlan>,
) -> Vec<(nika_providers::ResolveRefusal, Vec<String>)>;

fn audit_under(
    refusals: Refusals,
    (report, wf): (&nika_check::CheckReport, &nika_schema::raw::RawWorkflow),
    (probes, plan): (
        &[nika_providers::probe::ProviderProbe],
        Option<&ExecutionAccessPlan>,
    ),
) -> ModelsAudit {
    let mut audit = ModelsAudit::new(Vec::new(), 0, 0);
    for m in &report.requirements.models {
        // A TEMPLATED `model:` is not a static fact — its value arrives
        // at run time (`--var`) — but its DECLARED DEFAULT is: a bare
        // `${{ <authority>.<name> }}` whose declaration carries a
        // literal string is judged AS that default, through the ONE
        // shared resolver ([`nika_check::static_literal_of`] — the same
        // fn the cost lane counts `for_each` fan-outs with; a third
        // private copy is how lanes drift). This keeps the rung's teeth
        // on the parameterization pattern the spec recommends BY NAME
        // (08 §H8 · measured 2026-07-29: the fix before this one skipped
        // `${{ const.model }}` wholesale, and the fix before THAT
        // refused it as « a bare model id » on the spec's own fixture,
        // `stdlib/providers/005-valid-parameterized-model`). Anything
        // the resolver cannot answer gets NO claim — skipped, never
        // wrong — and is COUNTED, so the headline says so.
        let (judged, via_default) = if m.model.contains("${{") {
            let Some(default_model) =
                nika_check::static_literal_of(wf, &m.model).and_then(serde_json::Value::as_str)
            else {
                audit.unjudged += 1;
                continue;
            };
            (default_model, true)
        } else {
            (m.model.as_str(), false)
        };
        // The ONE law, shared with the MCP lane (#320 follow-up: the two
        // machine surfaces consult the same fn beside the resolver —
        // they cannot drift apart again).
        // Each task is judged on its own route: two tasks on one model may ride two.
        let refused = refusals(judged, &m.tasks, probes, plan);
        for (refusal, tasks) in &refused {
            // A via-default refusal names BOTH halves: the template
            // the author wrote and the default that was judged.
            let why = if via_default {
                format!("declared default `{judged}` — {}", refusal.why)
            } else {
                refusal.why.clone()
            };
            let mut finding = ModelFinding::new(m.model.clone(), tasks.clone(), why);
            if let Some(code) = refusal.code {
                finding = finding.with_code(code);
            }
            audit.findings.push(finding);
        }
        if refused.is_empty() {
            // B-5's sibling: a resolvable model on a server-backed
            // keyless engine earns the green line's liveness nuance —
            // this rung never dialed the server it names.
            if judged
                .split_once('/')
                .is_some_and(|(provider, _)| nika_providers::server_backed_local(provider))
            {
                audit.local_server += 1;
            }
            if via_default {
                audit.via_default += 1;
            }
        }
        // The sister law (audit UX 2026-07-31): a model that RESOLVES
        // but matches nothing the snapshot prices warns — advisory,
        // never a finding, spoken ONCE.
        if let Some(why) = nika_providers::catalog_warning(judged) {
            audit
                .catalog_warnings
                .push(ModelFinding::new(m.model.clone(), m.tasks.clone(), why));
        }
        // A published retirement rides the same advisory line: the model
        // still runs, or another one answers its name, and the author learns
        // which to write. A refusal above already named the replacement.
        if let Some(why) = nika_providers::lifecycle_note(judged).filter(|_| refused.is_empty()) {
            audit
                .catalog_warnings
                .push(ModelFinding::new(m.model.clone(), m.tasks.clone(), why));
        }
    }
    alternative_findings(wf, &mut audit.findings);
    alternative_notes(wf, &mut audit.catalog_warnings);
    audit
}

/// The published retirement of each model an alternative names. Advice only: the run asks an
/// alternative after a failure, and one that cannot answer then is the next route's turn.
fn alternative_notes(wf: &nika_schema::raw::RawWorkflow, notes: &mut Vec<ModelFinding>) {
    for (task, model) in nika_check::analyzer::alternative_task_models(wf) {
        if (notes.iter()).any(|n| n.model == model && n.tasks.contains(&task)) {
            continue;
        }
        if let Some(why) = nika_providers::lifecycle_note(&model) {
            notes.push(ModelFinding::new(model, vec![task], why));
        }
    }
}

/// The form law over the `model:` each alternative of a task's `fallback:` list names (spec 01
/// §run · Declared alternatives: judged as if it were the selection): a model no engine resolves,
/// a bare id or a prefix the stdlib does not list, refuses the file on every machine
/// (`NIKA-PROVIDER`). Whether the alternative's route runs it here is the plan's question, judged
/// with the task's routes above; a model a seat names as its own is that seat's to refuse.
fn alternative_findings(wf: &nika_schema::raw::RawWorkflow, findings: &mut Vec<ModelFinding>) {
    for (task, model) in nika_check::analyzer::alternative_task_models(wf) {
        if nika_providers::seat_namespace(&model)
            || (findings.iter()).any(|f| f.model == model && f.tasks.contains(&task))
        {
            continue;
        }
        let refusal = nika_providers::resolve_refusal(&model);
        if let Some((refusal, code)) = refusal.and_then(|r| r.code.map(|code| (r, code))) {
            findings.push(ModelFinding::new(model, vec![task], refusal.why).with_code(code));
        }
    }
}

/// The `infer.thinking` judgments in this rung's finding shape — the
/// judge is [`nika_check::thinking_findings`]; the fold sites pin it.
#[must_use]
pub fn thinking_findings(wf: &nika_schema::raw::RawWorkflow) -> Vec<ModelFinding> {
    nika_check::thinking_findings(wf)
        .into_iter()
        .map(|f| ModelFinding::new(f.model, vec![f.task], f.why))
        .collect()
}

/// The rates the preflight shows BEFORE the first run (#213), priced
/// from the vendored catalog — UNKNOWN is null, never 0.00 (a missing
/// price must look missing), and a model the resolver cannot run is
/// NEVER priced (the table fuzzy-matches: unpriced beats conjured).
/// `snapshot` = the catalog's provenance + counts DERIVED at read time.
#[must_use]
pub fn pricing_section(
    report: &nika_check::CheckReport,
    wf: &nika_schema::raw::RawWorkflow,
    model_findings: &[ModelFinding],
) -> serde_json::Value {
    // The models the run calls, then the model each alternative of a `fallback:` list names: a
    // route that takes a task's place is priced as the selection is.
    let mut called: Vec<String> = (report.requirements.models.iter())
        .map(|m| m.model.clone())
        .collect();
    for (_, model) in nika_check::analyzer::alternative_task_models(wf) {
        if !called.contains(&model) {
            called.push(model);
        }
    }
    let models: Vec<serde_json::Value> = called
        .iter()
        .map(|model| {
            let resolvable = !model_findings.iter().any(|f| f.model == *model);
            let priced = resolvable
                .then(|| nika_catalog::find_pricing_for(model))
                .flatten();
            serde_json::json!({
                "model": model,
                "input_per_million": priced.map(|p| p.input_per_million),
                "output_per_million": priced.map(|p| p.output_per_million),
            })
        })
        .collect();
    let snap = nika_catalog::pricing_snapshot();
    let rules = nika_catalog::all_pricing();
    let providers: std::collections::BTreeSet<&str> = rules.iter().map(|p| p.provider).collect();
    serde_json::json!({
        "snapshot": {
            "source": snap.source,
            "as_of": snap.as_of,
            "source_sha256_16": snap.source_sha256_16,
            // DERIVED at read time, never embedded (the born-stale law).
            "rules": rules.len(),
            "providers": providers.len(),
        },
        "models": models,
    })
}

/// The full id a catalog nickname resolves to (`deepseek/flash` → `deepseek/deepseek-flash`),
/// `None` for a name that is its own wire id.
fn nickname_of(model: &str) -> Option<String> {
    let (provider, name) = model.split_once('/')?;
    nika_catalog::nickname_wire(provider, name)
        .filter(|wire| *wire != name)
        .map(|wire| format!("{provider}/{wire}"))
}

/// The words a pin refusal carries (every variant is a message · the
/// enum is `#[non_exhaustive]`, so an unknown shape reads as refused).
fn pin_message(refusal: &nika_providers::resolve_access::PinRefusal) -> &str {
    use nika_providers::resolve_access::PinRefusal;
    match refusal {
        PinRefusal::UnknownToken { message }
        | PinRefusal::PinUnsatisfied { message }
        | PinRefusal::NoPath { message }
        | PinRefusal::Unavailable { message } => message,
        _ => "refused",
    }
}

/// The historical outranked-only tail, retained for embedding callers.
#[must_use]
pub fn chosen_over(candidates: usize, outranked: &[nika_types::access::AccessRejection]) -> String {
    chosen_over_with_rejections(candidates, outranked, &[])
}

/// The « chosen over … » tail: the outranked READY paths by name and
/// witness, THEN the rejected ones with theirs (« codex (installed ·
/// not signed in · sign in to `codex` itself) »), so a reader learns
/// which seat lost and why without opening the JSON (wave 3 · persona
/// 12: « chosen over 1 other path(s) » named nobody). A count alone
/// only when the plan recorded no row at all.
#[must_use]
pub fn chosen_over_with_rejections(
    candidates: usize,
    outranked: &[nika_types::access::AccessRejection],
    rejected: &[nika_types::access::AccessRejection],
) -> String {
    let others = candidates.saturating_sub(1);
    if others == 0 {
        return String::new();
    }
    let named: Vec<String> = outranked
        .iter()
        .chain(rejected)
        .map(|r| format!("{} ({})", r.access, r.witness))
        .collect();
    if named.is_empty() {
        return format!(" · chosen over {others} other path(s)");
    }
    format!(" · chosen over {}", named.join(" · "))
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic)]
mod tests {
    use std::collections::BTreeMap;

    use nika_providers::resolve_access::PinRefusal;

    use super::*;

    fn custom_openai_probe() -> nika_providers::probe::ProviderProbe {
        use nika_providers::probe::{ExecutionLocus, ProviderProbe, ProviderReadiness};
        ProviderProbe::new(
            "openai",
            true,
            true,
            "OPENAI_API_KEY",
            true,
            ProviderReadiness::new(
                true,
                true,
                None,
                None,
                false,
                ExecutionLocus::Remote,
                nika_types::access::AccessClass::Api,
            ),
            "https://api.scaleway.ai/11111111-2222-4333-8444-555555555555/v1/chat/completions",
        )
    }

    /// An alternative's own `model:` is judged as the selection's (spec 01 §run · Declared
    /// alternatives; spec `stdlib/providers/011`): a prefix the stdlib does not list refuses the
    /// file `NIKA-PROVIDER`, with or without a plan of this machine, and the preflight lists the
    /// alternative unpriced.
    #[test]
    fn an_alternative_whose_provider_is_unknown_refuses_the_file() {
        let wf = nika_schema::parse(
            "nika: listed\nmodel: openai/gpt-5.5\nrun:\n  access:\n    via: codex\n    \
             protocol: acp\n    fallback:\n      - { via: claude-code, protocol: acp, model: \
             fakecloud/agent-model }\ntasks:\n  greet:\n    agent: { prompt: hi }\n",
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture");
        let report = nika_check::check(&wf);
        let planned = crate::access::resolve_plan_over(&wf, &report, None, None, &[]);
        for audit in [
            unresolvable_models(&report, &wf),
            unresolvable_models_for_plan(&report, &wf, &[], Some(&planned)),
        ] {
            let [finding] = audit.findings.as_slice() else {
                panic!("one finding: {:?}", audit.findings);
            };
            assert_eq!(finding.model, "fakecloud/agent-model");
            assert_eq!(finding.tasks, ["greet"]);
            assert_eq!(
                finding.code.as_deref(),
                Some(nika_providers::PREFIX_REFUSAL_CODE)
            );
        }
        let findings = unresolvable_models(&report, &wf).findings;
        let pricing = pricing_section(&report, &wf, &findings);
        let rows = pricing["models"].as_array().expect("rows");
        let row = (rows.iter())
            .find(|row| row["model"] == "fakecloud/agent-model")
            .expect("the alternative is listed");
        assert!(row["input_per_million"].is_null(), "{row}");
    }

    /// A model with a published retirement floor stays green and earns one
    /// advisory line naming its successor.
    #[test]
    fn a_retirement_floor_is_one_advisory_line_never_a_finding() {
        let wf = nika_schema::parse(
            "nika: aging\nmodel: anthropic/claude-haiku-4-5-20251001\ntasks:\n  say:\n    infer: { prompt: hi, max_tokens: 512 }\n",
            nika_schema::FileId::new(0), nika_schema::ParseMode::Strict).expect("fixture");
        let report = nika_check::check(&wf);
        let audit = unresolvable_models(&report, &wf);
        assert!(audit.findings.is_empty(), "{:?}", audit.findings);
        let [note] = audit.catalog_warnings.as_slice() else {
            panic!("one advisory line: {:?}", audit.catalog_warnings);
        };
        assert!(
            note.why.contains("may retire it from 2026-10-15 on")
                && note.why.contains("claude-haiku-5-5 is available"),
            "{}",
            note.why
        );
    }

    /// #1737 · #2511: a model its provider retired is a finding that names the replacement, and
    /// no advisory repeats it. On a harness seat the seat judges its own models: an advisory says
    /// what the provider did.
    #[test]
    fn a_retired_model_is_a_finding_that_names_the_replacement() {
        let wf = nika_schema::parse(
            "nika: gone\nmodel: openai/gpt-5-mini\ntasks:\n  say:\n    infer: { prompt: hi, max_tokens: 512 }\n",
            nika_schema::FileId::new(0), nika_schema::ParseMode::Strict).expect("fixture");
        let report = nika_check::check(&wf);
        let audit = unresolvable_models(&report, &wf);
        let [finding] = audit.findings.as_slice() else {
            panic!("one finding: {:?}", audit.findings);
        };
        assert_eq!(finding.model, "openai/gpt-5-mini");
        assert_eq!(finding.tasks, ["say"]);
        assert!(
            finding.why.contains("OpenAI no longer serves it")
                && finding.why.contains("write `openai/gpt-6.1-terra`"),
            "{}",
            finding.why
        );
        assert!(
            audit.catalog_warnings.is_empty(),
            "{:?}",
            audit.catalog_warnings
        );
        let selected = plan(Some("codex"), Some("codex"), None);
        let seated = unresolvable_models_for_plan(&report, &wf, &[], Some(&selected));
        assert!(seated.findings.is_empty(), "{:?}", seated.findings);
        let [note] = seated.catalog_warnings.as_slice() else {
            panic!("one advisory line: {:?}", seated.catalog_warnings);
        };
        assert!(
            note.why
                .contains("retired from its own API, read 2026-12-21")
                && note.why.contains("gpt-6.1-terra is available"),
            "{}",
            note.why
        );
    }

    /// A retired name its provider still answers runs, so the check refuses nothing: one advisory
    /// says which model answers and which name to write.
    #[test]
    fn a_retired_name_another_model_answers_is_advice() {
        for (model, answers, write) in [
            ("xai/grok-3", "grok-4.3", "xai/grok-4.3"),
            (
                "gemini/gemini-2.5-pro",
                "gemini-3.8-flash",
                "gemini/gemini-3.8-flash",
            ),
        ] {
            let source = format!(
                "nika: moved\nmodel: {model}\ntasks:\n  say:\n    infer: {{ prompt: hi, max_tokens: 512 }}\n"
            );
            let wf = nika_schema::parse(
                &source,
                nika_schema::FileId::new(0),
                nika_schema::ParseMode::Strict,
            )
            .expect("fixture");
            let audit = unresolvable_models(&nika_check::check(&wf), &wf);
            assert!(audit.findings.is_empty(), "{:?}", audit.findings);
            let [note] = audit.catalog_warnings.as_slice() else {
                panic!("one advisory line: {:?}", audit.catalog_warnings);
            };
            assert!(
                note.why
                    .contains(&format!("answers this name with {answers}"))
                    && note.why.contains(&format!("write `{write}`")),
                "{}",
                note.why
            );
        }
    }

    /// The model of a `fallback:` alternative is asked after a failure only: the workflow runs
    /// today, so its retirement is advice on the task, whether another model answers the name
    /// (`grok-3`) or none does (`gpt-5-mini`).
    #[test]
    fn a_retired_alternative_is_advice_on_its_task() {
        for (model, write) in [
            ("xai/grok-3", "write `xai/grok-4.3`"),
            ("openai/gpt-5-mini", "gpt-6.1-terra is available"),
        ] {
            let source = format!(
                "nika: gone\nmodel: xai/grok-4.7\nrun:\n  access:\n    via: api\n    protocol: api\n    fallback:\n      - {{ via: api, protocol: api, model: {model} }}\ntasks:\n  say:\n    infer: {{ prompt: hi, max_tokens: 512 }}\n"
            );
            let wf = nika_schema::parse(
                &source,
                nika_schema::FileId::new(0),
                nika_schema::ParseMode::Strict,
            )
            .expect("fixture");
            let report = nika_check::check(&wf);
            let planned = crate::access::resolve_plan_over(&wf, &report, None, None, &[]);
            let audit = unresolvable_models_for_plan(&report, &wf, &[], Some(&planned));
            assert!(audit.findings.is_empty(), "{:?}", audit.findings);
            let [note] = audit.catalog_warnings.as_slice() else {
                panic!("one advisory line: {:?}", audit.catalog_warnings);
            };
            assert_eq!(
                (note.model.as_str(), &note.tasks),
                (model, &vec!["say".to_owned()])
            );
            assert!(note.why.contains(write), "{}", note.why);
        }
    }

    #[test]
    fn configured_compat_endpoint_changes_only_model_ownership_finding() {
        let wf = nika_schema::parse(
            "nika: custom\nmodel: openai/deepseek-v4-flash-0731\ntasks:\n  say:\n    infer: { prompt: hi, max_tokens: 512 }\n",
            nika_schema::FileId::new(0), nika_schema::ParseMode::Strict).expect("fixture");
        let report = nika_check::check(&wf);
        assert!(!unresolvable_models(&report, &wf).findings.is_empty());
        let probes = [custom_openai_probe()];
        assert!(
            unresolvable_models_over(&report, &wf, &probes)
                .findings
                .is_empty()
        );
        assert!(nika_catalog::find_pricing_for("openai/deepseek-v4-flash-0731").is_none());
        let selected = plan(Some("codex"), Some("codex"), None);
        assert_eq!(
            unresolvable_models_for_plan(&report, &wf, &probes, Some(&selected)).findings,
            unresolvable_models(&report, &wf).findings,
            "the chosen harness cannot inherit the API route's catalog exemption"
        );
    }

    fn plan(
        pin: Option<&str>,
        seat: Option<&str>,
        refusal: Option<PinRefusal>,
    ) -> ExecutionAccessPlan {
        ExecutionAccessPlan::new(
            BTreeMap::new(),
            pin.map(str::to_owned),
            seat.map(str::to_owned),
            refusal,
        )
    }

    /// NIK-157 · the file's own access refusal with no `--access` pin (a
    /// declared effort the model does not document) is a named blocker beside
    /// ACCESS READY ✖, never an empty list; a pin's refusal keeps its words.
    #[test]
    fn a_declared_access_refusal_is_a_named_blocker() {
        let message = "`run.reasoning.effort: high` is not offered by `anthropic/claude-sonnet-4-6`: \
                       its model catalog lists no effort level";
        let refused = || {
            Some(PinRefusal::NoPath {
                message: message.to_owned(),
            })
        };
        let layers = verdict_layers_for(&plan(None, None, refused()), true, &[], None);
        assert_eq!(layers.access_ready, Some(false));
        assert_eq!(
            layers.blockers,
            [format!("access: declared access refused · {message}")]
        );
        assert_eq!(layers.run_ready(), Some(false));
        let pinned = verdict_layers_for(&plan(Some("codex"), None, refused()), true, &[], None);
        assert_eq!(
            pinned.blockers,
            [format!("access: pin `codex` refused · {message}")]
        );
    }

    /// An alternative of a `fallback:` list a launch would pass is named on the access rung,
    /// never a blocker (spec 01 §run · Declared alternatives, « At launch »): here codex's
    /// adapter is absent while the claude-code selection is ready.
    #[test]
    fn a_refused_alternative_is_named_never_a_blocker() {
        use nika_providers::probe::{ExecutionLocus, ProviderProbe, ProviderReadiness};
        let wf = nika_schema::parse(
            "nika: listed\nmodel: anthropic/claude-sonnet-4-6\nrun:\n  access:\n    via: \
             claude-code\n    protocol: acp\n    fallback:\n      - { via: codex, protocol: acp, \
             model: openai/gpt-5.5 }\ntasks:\n  greet:\n    agent: { prompt: hi }\n",
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture");
        let ready = ProviderReadiness::new(
            true,
            true,
            None,
            None,
            false,
            ExecutionLocus::Loopback,
            nika_types::access::AccessClass::Harness,
        );
        let seat = ProviderProbe::new("claude-code", false, true, "", false, ready.clone(), "")
            .with_serves(vec!["anthropic".to_owned()]);
        let report = nika_check::check(&wf);
        let planned = crate::access::resolve_plan_over(&wf, &report, None, None, &[seat]);
        assert!(planned.is_admitted(), "{:?}", planned.refusal());
        let layers = verdict_layers_for(&planned, true, &[], None);
        assert!(layers.blockers.is_empty(), "{:?}", layers.blockers);
        assert!(
            (layers.access_lines.iter())
                .any(|line| line.starts_with("fallback[0] passed at launch · ")
                    && line.contains("codex")),
            "{:?}",
            layers.access_lines
        );
        // The selection itself passed: the claude-code adapter is absent, codex is ready.
        let codex = ProviderProbe::new("codex", false, true, "", false, ready, "")
            .with_serves(vec!["openai".to_owned()]);
        let rescued = crate::access::resolve_plan_over(&wf, &report, None, None, &[codex]);
        assert!(rescued.is_admitted(), "{:?}", rescued.refusal());
        let layers = verdict_layers_for(&rescued, true, &[], None);
        assert!(layers.blockers.is_empty(), "{:?}", layers.blockers);
        assert!(
            (layers.access_lines.iter()).any(|line| {
                line.starts_with("the selection passed at launch · ")
                    && line.contains("claude-code")
            }),
            "{:?}",
            layers.access_lines
        );
    }

    /// W3-F13 · an `infer:` with no model and no seat pinned has no path:
    /// ACCESS READY is false, and the blocker names the two fixes.
    #[test]
    fn a_model_less_infer_with_no_seat_is_not_ready() {
        let layers = verdict_layers_for(&plan(None, None, None), true, &[], Some("answer"));
        assert_eq!(layers.access_ready, Some(false));
        assert!(layers.run_ready() == Some(false), "{layers:?}");
        assert!(
            layers.blockers[0].contains("names no model")
                && layers.blockers[0].contains("--access"),
            "{:?}",
            layers.blockers
        );
    }

    /// W3-F13 · the same task with a seat pinned and present is ready;
    /// the line names the seat and what it serves.
    #[test]
    fn a_model_less_infer_on_a_present_seat_is_ready() {
        let layers = verdict_layers_for(
            &plan(Some("codex"), Some("codex"), None),
            true,
            &[],
            Some("answer"),
        );
        assert_eq!(layers.access_ready, Some(true));
        assert!(layers.blockers.is_empty(), "{:?}", layers.blockers);
        assert!(
            layers.access_lines[0].contains("`answer` → codex")
                && layers.access_lines[0]
                    .contains("seat signed in (by its login command or its sign-in file)"),
            "{:?}",
            layers.access_lines
        );
    }

    /// A seat whose application answers without an account claims no sign-in: its line says
    /// it needs none.
    #[test]
    fn a_seat_that_needs_no_account_claims_no_sign_in() {
        let layers = verdict_layers_for(
            &plan(Some("opencode"), Some("opencode"), None),
            true,
            &[],
            Some("answer"),
        );
        assert_eq!(layers.access_ready, Some(true));
        assert_eq!(
            layers.access_lines[0],
            "`answer` → opencode (harness · seat) · pinned · seat installed · needs no account · \
             the model is proven only by the run"
        );
    }

    /// An admitted lane on a seat states its sign-in in words true for both witnesses: the plan
    /// does not keep whether a login command or a sign-in file read it.
    #[test]
    fn an_admitted_seat_lane_states_its_sign_in_for_both_witnesses() {
        use nika_providers::probe::{ExecutionLocus, ProviderProbe, ProviderReadiness};
        let seat = ProviderProbe::new(
            "claude-code",
            false,
            true,
            "",
            false,
            ProviderReadiness::new(
                true,
                true,
                None,
                None,
                false,
                ExecutionLocus::Loopback,
                nika_types::access::AccessClass::Harness,
            ),
            "",
        )
        .with_serves(vec!["anthropic".to_owned()]);
        let plan = nika_providers::resolve_execution_plan(
            &[nika_providers::ModelNeed::new(
                "anthropic/a-model",
                false,
                true,
            )],
            &[seat],
            None,
        );
        assert!(plan.is_admitted(), "{plan:?}");
        let layers = verdict_layers_for(&plan, true, &[], None);
        let line = (layers.access_lines.iter())
            .find(|line| line.starts_with("anthropic/a-model → claude-code (harness · "))
            .expect("the seat's lane line");
        assert!(
            line.contains(
                ") · seat signed in (by its login command or its sign-in file) · the model is \
                 proven only by the run"
            ),
            "{line}"
        );
    }

    /// An admitted lane and the model-less requirement are independent
    /// inputs to the fold: the lane cannot hide the missing path.
    #[test]
    fn an_admitted_lane_does_not_hide_a_modelless_task() {
        let plan = nika_providers::resolve_execution_plan(
            &[nika_providers::ModelNeed::new("mock/echo", true, false)],
            &[],
            None,
        );
        assert!(plan.is_admitted());
        assert!(plan.lanes().next().is_some());
        let layers = verdict_layers_for(&plan, true, &[], Some("answer"));
        assert_eq!(layers.access_ready, Some(false));
        assert_eq!(layers.run_ready(), Some(false));
        assert!(
            layers
                .access_lines
                .iter()
                .any(|line| line.starts_with("mock/echo →")
                    && line.contains("· mock · this model route never dials")),
            "{:?}",
            layers.access_lines
        );
        assert!(
            !layers
                .access_lines
                .iter()
                .any(|line| line.contains("nothing to judge")),
            "the MODEL route never dials; that is not the whole workflow: {:?}",
            layers.access_lines
        );
        assert!(
            layers
                .blockers
                .iter()
                .any(|line| line.contains("task `answer` names no model"))
        );
    }

    /// Each route a refusal stops has its own ACCESS line: a task's own route refused on this
    /// machine is named beside the run's admitted lane, and blocks the run.
    #[test]
    fn a_tasks_own_refused_route_has_its_line() {
        let wf = nika_schema::parse(
            "nika: t\nmodel: mock/echo\ntasks:\n  write:\n    agent: { prompt: w }\n  paint:\n    \
             agent: { prompt: p, access: { via: antigravity, protocol: acp } }\n",
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("the fixture parses");
        let report = nika_check::check(&wf);
        let plan = nika_service_execution::access::resolve_plan_over(&wf, &report, None, None, &[]);
        let layers = verdict_layers_for(&plan, true, &[], None);
        let lines = &layers.access_lines;
        assert!(
            lines.iter().any(|line| line.starts_with("mock/echo →")),
            "{lines:?}"
        );
        assert!(
            lines.iter().any(|line| line.contains("task `paint`")),
            "the refused route has its line: {lines:?}"
        );
        assert!(
            (layers.blockers.iter()).any(|line| line.contains("task `paint`")),
            "{:?}",
            layers.blockers
        );
    }

    /// Even a supplied seat cannot turn a refused plan green. These pure
    /// projection fixtures deliberately keep the seat beside each refusal.
    #[test]
    fn a_modelless_seat_does_not_clear_pin_or_lane_refusals() {
        let pin_refused = plan(
            Some("codex"),
            Some("codex"),
            Some(PinRefusal::Unavailable {
                message: "Codex is not installed".to_owned(),
            }),
        );
        let lane_refused = ExecutionAccessPlan::new(
            BTreeMap::from([(
                "unavailable-provider/model".to_owned(),
                nika_providers::LaneVerdict::Refused(AccessRefusal::new(
                    "unavailable-provider/model",
                    "unavailable-provider",
                    Vec::new(),
                )),
            )]),
            Some("codex".to_owned()),
            Some("codex".to_owned()),
            None,
        );
        for plan in [pin_refused, lane_refused] {
            let layers = verdict_layers_for(&plan, true, &[], Some("answer"));
            assert_eq!(layers.access_ready, Some(false));
            assert_eq!(layers.run_ready(), Some(false));
            assert!(!layers.blockers.is_empty());
        }
    }

    /// #2366 · an API lane on a catalog nickname says the full id it runs as; a full id and a
    /// seat's own model name say nothing more.
    #[test]
    fn a_nickname_lane_says_what_it_runs_as() {
        use nika_providers::{LaneVerdict, ResolvedLane};
        use nika_types::access::{AccessClass, AccessPlan};
        let lane = |model: &str, provider: &str, access: &str, chosen: AccessClass| {
            let plan = AccessPlan::new(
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
                LaneVerdict::Admitted(ResolvedLane::new(plan, 1)),
            )
        };
        let lanes = [
            lane("deepseek/flash", "deepseek", "deepseek", AccessClass::Api),
            lane(
                "deepseek/deepseek-flash",
                "deepseek",
                "deepseek",
                AccessClass::Api,
            ),
            lane(
                "opencode/big-pickle",
                "opencode",
                "opencode",
                AccessClass::Harness,
            ),
        ]
        .into_iter()
        .collect();
        let plan = ExecutionAccessPlan::new(lanes, None, Some("opencode".to_owned()), None);
        let layers = verdict_layers_for(&plan, true, &[], None);
        let shown = |model: &str| {
            layers
                .access_lines
                .iter()
                .find(|text| text.starts_with(&format!("{model} →")))
                .cloned()
                .unwrap_or_else(|| panic!("a line for {model}: {:?}", layers.access_lines))
        };
        assert!(
            shown("deepseek/flash").contains(" · runs as `deepseek/deepseek-flash` · "),
            "{}",
            shown("deepseek/flash")
        );
        assert!(!shown("deepseek/deepseek-flash").contains("runs as"));
        assert!(!shown("opencode/big-pickle").contains("runs as"));
    }

    /// W3-F1 · a refused pin (a seat this machine lacks) is a blocker
    /// before any lane is read, with the refusal's own words.
    #[test]
    fn a_refused_pin_is_a_blocker() {
        let refusal = PinRefusal::Unavailable {
            message: "Codex is not installed".to_owned(),
        };
        let layers = verdict_layers_for(
            &plan(Some("codex"), None, Some(refusal)),
            true,
            &[],
            Some("answer"),
        );
        assert_eq!(layers.access_ready, Some(false));
        assert!(
            layers.blockers[0].contains("pin `codex` refused")
                && layers.blockers[0].contains("not installed"),
            "{:?}",
            layers.blockers
        );
        // #2375 · one cause: the refused pin, never also « no seat is pinned ».
        assert_eq!(layers.blockers.len(), 1, "{:?}", layers.blockers);
        assert!(
            !layers
                .access_lines
                .iter()
                .any(|line| line.contains("no seat is pinned")),
            "{:?}",
            layers.access_lines
        );
    }

    /// No infer at all and no lanes: nothing to judge, and the layer says
    /// so with `None`, never a false red.
    #[test]
    fn no_model_and_no_infer_leaves_access_unjudged() {
        let layers = verdict_layers_for(&plan(None, None, None), true, &[], None);
        assert_eq!(layers.access_ready, None);
        assert!(layers.blockers.is_empty());
    }

    /// Wave 3 · persona 12 · « chosen over 1 other path(s) » named
    /// nobody. The tail NAMES every outranked ready path with its
    /// witness, ` · `-joined; the bare count survives only where the
    /// plan recorded no outranked row (an older plan · a JSON that
    /// predates the field), and no tail at all when nothing competed.
    /// A mutant that always returns the count fails the last two cases.
    #[test]
    fn chosen_over_names_every_outranked_seat() {
        let outranked = |access: &str, witness: &str| {
            nika_types::access::AccessRejection::new(
                access,
                nika_types::access::RejectionDimension::Outranked,
                nika_types::access::RejectionLayer::Access,
                witness,
            )
        };
        assert_eq!(
            chosen_over_with_rejections(1, &[], &[]),
            "",
            "a lone path beat nobody"
        );
        assert_eq!(
            chosen_over_with_rejections(2, &[], &[]),
            " · chosen over 1 other path(s)",
            "no row recorded → the honest count, never a name"
        );
        let one = [outranked(
            "api",
            "ready · ranked below `codex` (harness outranks api)",
        )];
        assert_eq!(
            chosen_over_with_rejections(2, &one, &[]),
            " · chosen over api (ready · ranked below `codex` (harness outranks api))",
            "one loser · named with the witness the plan built"
        );
        let several = [
            outranked("api", "key present"),
            outranked("oauth", "token present"),
        ];
        assert_eq!(
            chosen_over_with_rejections(3, &several, &[]),
            " · chosen over api (key present) · oauth (token present)",
            "several losers · one separator, in plan order"
        );
        // A REJECTED path is named too (the S18 card: « codex installed ·
        // not signed in → api » must be readable without the JSON), after
        // the outranked ones. Revert the `.chain(rejected)` and this reads
        // the bare count.
        let refused = [nika_types::access::AccessRejection::new(
            "codex",
            nika_types::access::RejectionDimension::NotConfigured,
            nika_types::access::RejectionLayer::Access,
            "installed · not signed in · sign in to `codex` itself",
        )];
        assert_eq!(
            chosen_over_with_rejections(2, &[], &refused),
            " · chosen over codex (installed · not signed in · sign in to `codex` itself)",
            "a rejected seat is named with its gesture"
        );
        assert_eq!(
            chosen_over_with_rejections(3, &one, &refused),
            " · chosen over api (ready · ranked below `codex` (harness outranks api)) · codex \
             (installed · not signed in · sign in to `codex` itself)",
            "outranked first, rejected after"
        );
    }
}
