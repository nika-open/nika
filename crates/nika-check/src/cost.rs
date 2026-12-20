// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Cost ceiling — the spend envelope, computed statically (ADR-092 #5).
//!
//! For each `infer:`/`agent:` task with a declared output bound
//! (`max_tokens` · `max_tokens_total`), the per-call ceiling is
//! `tokens × output_price_per_million / 1e6`, priced from
//! `nika-catalog`. A task with NO declared token bound is **unbounded** —
//! the most likely « why did this cost $200 » surprise — and is reported
//! as such (the foot-gun is named, not hidden).
//!
//! The envelope is a STRUCTURAL interval — two ceilings, not one ·
//!
//! - **worst path** — every `when:` gate opens · every `retry:` attempt
//!   fires · full `for_each` fan-out → `tokens × n × attempts × price`.
//! - **cheapest path** — every gate closes (`when:` tasks skip · $0) and
//!   everything succeeds first-try → the UNAVOIDABLE budget exposure.
//!
//! Both ends are ceilings at the DECLARED per-call budget: a model may
//! emit fewer tokens than `max_tokens`, so the cheapest-path figure is
//! the floor of your *exposure*, not of the actual spend.

use nika_check_analyzer::{MediaFloor, MediaQuote};
use nika_schema::raw::{RawAction, RawTask, RawWorkflow};

use crate::McpCost;

/// `Some(refusal)` when the `--max-cost-usd` floor exceeds the budget —
/// pure, so the operator-facing gate is unit-testable. A floor AT the
/// budget passes (spending exactly the budget is not over it). The
/// budget floor is a launch gate of the same family as
/// required-input admission (refuse BEFORE any spend — descended
/// from the run verb's budget preflight 2026-07-22).
#[must_use]
pub fn floor_refusal(floor: f64, budget: f64) -> Option<String> {
    (floor > budget).then(|| {
        format!(
            "refusing to start: the workflow's unavoidable cost floor \
             ${floor:.6} exceeds --max-cost-usd ${budget:.6} (cheapest \
             static path · gates closed · first-try) — raise the budget \
             or trim the workflow (`nika check` shows the envelope)\n"
        )
    })
}

/// Per-task cost envelope.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[non_exhaustive]
pub struct TaskCost {
    /// The task id.
    pub task: String,
    /// The resolved `<provider>/<model>` (task override → workflow default).
    pub model: Option<String>,
    /// The token bound used (`max_tokens` / `max_tokens_total`).
    pub max_tokens: Option<u64>,
    /// `for_each` iteration multiplier · 1 for a plain task · N for a
    /// literal `for_each: [..N..]` (the worst-case spend is N× the per-call
    /// cost) · the declared `max_items` cap when the count is not static
    /// (#1510). An expression-source `for_each` with no cap has an unknown
    /// count and makes the task unbounded
    /// ([`UnboundedReason::UnknownIterations`]).
    pub iterations: u64,
    /// `retry:` attempt multiplier — `max_attempts` (1 when no `retry:`).
    /// Every attempt can spend the full per-call budget, so the worst
    /// case multiplies (ignoring it silently UNDERCOUNTED the ceiling).
    pub attempts: u64,
    /// Whether a `when:` gate can skip this task entirely (the cheapest
    /// structural path spends $0 on it).
    pub gated: bool,
    /// Cheapest-path USD — gates closed, first-try success, at the
    /// declared budget, on the route a run starts on (the selection, or the cheapest priced
    /// route of its `fallback:` list when the selection has no price) · `None` when no route
    /// the task can take has a price, or its tokens or iterations are unbounded.
    pub min_path_usd: Option<f64>,
    /// Worst-case USD (× `iterations` × `attempts`) · `None` = unbounded
    /// tokens, unknown iterations, OR the model has no catalog price
    /// (all reported, never silently zero).
    pub usd: Option<f64>,
    /// Why `usd` is `None`, when it is.
    pub unbounded_reason: Option<UnboundedReason>,
    /// Whether the model's route reasons beyond `max_tokens` and bills that reasoning as output
    /// (the dated admission tariffs say so): `usd` then bounds the visible output only (live
    /// gauntlet r04 B7, 2026-10-17: « ≤ $0.0123 » beside runs of $0.016 to $0.021). With a
    /// `fallback:` list, any route of it that does.
    pub reasoning_beyond: bool,
    /// The model of the route of a `fallback:` list that reasons beyond `max_tokens`, when it is
    /// not [`TaskCost::model`]: what a renderer names beside `reasoning_beyond`. `None` without
    /// a list, where it is the task's own model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_model: Option<String>,
    /// The model of every route the task can take when its route declares a `fallback:` list,
    /// the selection's first (spec 01 §run · Declared alternatives): what a zero budget judges,
    /// and the route a launch's frozen plan starts on is priced from. Empty without a list.
    #[serde(skip)]
    pub routes: Vec<String>,
}

/// Why a task's cost could not be bounded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub enum UnboundedReason {
    /// No `max_tokens` / `max_tokens_total` — the token spend is unbounded.
    NoTokenLimit,
    /// The model string did not resolve to a catalog price.
    NoPrice,
    /// A `for_each:` over an EXPRESSION source — the iteration count (and
    /// thus the fan-out cost multiplier) is not statically known.
    UnknownIterations,
}

/// The whole-workflow cost envelope.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[non_exhaustive]
pub struct CostCeiling {
    /// Per-task breakdown (only `infer:`/`agent:` tasks).
    pub tasks: Vec<TaskCost>,
    /// Σ of the bounded WORST-path task costs in USD (the ceiling).
    pub bounded_total_usd: f64,
    /// Σ of the bounded CHEAPEST-path task costs — gates closed,
    /// first-try success (the unavoidable budget exposure).
    pub min_path_total_usd: f64,
    /// `true` when at least one inference task is unbounded — the total is
    /// a FLOOR, not a ceiling, and the report says so.
    pub has_unbounded: bool,
    /// Composed children's priced contribution (spec 14 · only
    /// [`crate::check_composed`] fills this — the reader-less [`crate::check`]
    /// never loads files, so the pure half stays child-blind BY DESIGN).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub composed: Vec<ComposedCost>,
    /// Paid-media builtin calls, the spend the token envelope above does not
    /// price: each one priced per call by the catalog, or unpriced. Never
    /// folded into the totals; `--max-cost-usd` refuses an unpriced one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub media: Vec<MediaCost>,
    /// The `mcp:` calls, each read in the spec's order ([`McpCost`]). They stay
    /// outside both totals, as paid media does: the launch floor adds each
    /// priced call's floor beside the cheapest-path total. Only a door that
    /// reads the project's registry fills it: the reader-less [`crate::check`]
    /// makes no claim about an `mcp:` call's price.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mcp: Vec<McpCost>,
}

/// One paid-media builtin call (`nika:image_generate` · `nika:tts_generate`
/// on a provider that may bill). Priced when the catalog carries a rate for
/// it (xAI's per-image price, or the dated media table's per-image,
/// per-character and per-token rates), unpriced otherwise: never a free call.
/// Local, mock and keyless providers are not listed. A literal provider and
/// model are judged here; a templated one is listed as decided at run
/// (`run_decided`), which the run judges before its request. A composed
/// child's paid media is listed under the calling task. An `agent:` task's
/// `images.draw` is listed as the `nika:image_generate` calls its image tool
/// may make (`draw_max`).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[non_exhaustive]
pub struct MediaCost {
    /// The calling task's id.
    pub task: String,
    /// The builtin as written (`nika:image_generate` · `nika:tts_generate`).
    pub tool: String,
    /// The provider the call bills (explicit, or inferred from `model:`), or
    /// the template that decides it when `run_decided`.
    pub provider: String,
    /// The model the call bills (explicit, or the provider's default) ·
    /// absent when its price does not depend on the model (xAI) or when only
    /// the run decides it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The catalog prices the call: it is floored at launch and metered
    /// against a cap. `false` and not `run_decided` = no catalog price: the
    /// spend is real and unknown, and a cap cannot bound it.
    pub priced: bool,
    /// The least the call costs, USD (every image of its `n:`, every
    /// character of its text) · `None` when no floor is known before the
    /// call: unpriced, decided at run, or billed from the usage it reports.
    pub usd_per_call: Option<f64>,
    /// The rate its floor or its bill reads, as the catalog states it
    /// (`$0.067 per image (1K)` · `$15 per 1M characters`) · absent when
    /// unpriced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate: Option<String>,
    /// The date that rate was read from its source · absent for xAI's
    /// per-image price and when unpriced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_of: Option<String>,
    /// Only the run resolves the provider or the model (a templated
    /// `provider:` or `model:`): the launch gates cannot judge it, and under a
    /// cap the run judges it before its request (NIKA-1704).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub run_decided: bool,
    /// Set for the image tool an `agent:` task's `images.draw` serves its
    /// seat (spec 02 §Harness images): the most images it may draw on one
    /// attempt, each one `nika:image_generate` call of one image.
    /// `usd_per_call` prices that many images at the model's per-image
    /// quote, the draw's estimate. The agent may draw none, so it is never a
    /// launch floor: under a cap the run holds each call's quote before its
    /// request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draw_max: Option<u8>,
}

impl MediaCost {
    /// Whether the cap must refuse it at launch: real spend no catalog rate
    /// prices (never a call only the run decides).
    #[must_use]
    pub fn unpriced(&self) -> bool {
        !self.priced && !self.run_decided
    }

    /// Whether it is priced but billed from what only the call reports: its
    /// floor is above zero and of unknown size.
    #[must_use]
    pub fn metered(&self) -> bool {
        self.priced && self.usd_per_call.is_none()
    }
}

/// One composed child's priced contribution — the call's task/target and
/// the child's OWN ceiling, folded into the parent's (the parent WILL make
/// the call: its unavoidable exposure and its ceiling both carry the
/// child's, and uncapped spend propagates).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[non_exhaustive]
pub struct ComposedCost {
    /// The calling task's id.
    pub task: String,
    /// The child target as written at the call site.
    pub target: String,
    /// The child's unavoidable spend (folded into the parent's floor).
    pub min_path_total_usd: f64,
    /// The child's bounded worst-path spend (folded into the parent's ceiling).
    pub bounded_total_usd: f64,
    /// The child has uncapped spend of its own — propagates to the parent.
    pub has_unbounded: bool,
}

impl CostCeiling {
    /// Fold one composed child's ceiling into this envelope (spec 14 · the
    /// 2026-07-29 composition finding: a parent whose child explained
    /// `≤$0.0011` alone printed `$0 model spend`). The calling task's OWN
    /// multipliers apply across the wall — the same law as the per-task
    /// arm of [`ceiling`]: a `for_each` fan makes N calls unconditionally
    /// (floor ×N), every retry attempt can re-run the whole child
    /// (ceiling ×N×attempts), a `when:` gate's cheapest path never calls,
    /// and an unknown-count fan-out is unbounded and priced at nothing.
    pub(crate) fn fold_composed(
        &mut self,
        task: String,
        target: String,
        child: &CostCeiling,
        iterations: Option<u64>,
        attempts: u64,
        gated: bool,
    ) {
        let (cheapest, worst) = match iterations {
            None => (0.0, 0.0),
            Some(n) => {
                #[allow(clippy::cast_precision_loss)]
                let (n, a) = (n as f64, attempts.max(1) as f64);
                (
                    if gated {
                        0.0
                    } else {
                        n * child.min_path_total_usd
                    },
                    n * a * child.bounded_total_usd,
                )
            }
        };
        self.min_path_total_usd += cheapest;
        self.bounded_total_usd += worst;
        // A child that cannot spend (bounded at exactly $0, no paid media)
        // costs nothing however many times it runs (#2259).
        let free = !child.has_unbounded && child.bounded_total_usd <= 0.0 && child.media.is_empty();
        let unbounded = child.has_unbounded || (iterations.is_none() && !free);
        self.has_unbounded |= unbounded;
        // The child's paid media is the calling task's: a call that never
        // runs (a literal empty fan) bills nothing.
        if iterations != Some(0) {
            self.media.extend(child.media.iter().map(|call| MediaCost {
                task: task.clone(),
                ..call.clone()
            }));
        }
        self.composed.push(ComposedCost {
            task,
            target,
            min_path_total_usd: cheapest,
            bounded_total_usd: worst,
            has_unbounded: unbounded,
        });
    }

    /// The refusal a zero budget owes before any request (E39 N6): the tasks that certainly call
    /// a priced model at least once with no token ceiling (ungated, a known non-empty fan). Their
    /// floor is above zero though its size is unknown, so `--max-cost-usd 0` admits none of them;
    /// mock (a proven $0) and unpriced local seats never count. `None` under a budget above zero
    /// (the documented warn-and-proceed) or when no task qualifies.
    #[must_use]
    pub fn zero_budget_refusal(&self, budget: f64) -> Option<String> {
        let priced = |model: Option<&str>| {
            model
                .and_then(output_price_per_million)
                .is_some_and(|price| price > 0.0)
        };
        let tasks: Vec<String> = self
            .tasks
            .iter()
            .filter(|t| !t.gated && t.iterations > 0 && t.max_tokens.is_none())
            // Any route of a `fallback:` list that has a price may be the one that serves.
            .filter(|t| priced(t.model.as_deref()) || t.routes.iter().any(|m| priced(Some(m))))
            .map(|t| format!("`{}`", t.task))
            .collect();
        (budget <= 0.0 && !tasks.is_empty()).then(|| {
            format!(
                "refusing to start: --max-cost-usd ${budget:.6} admits no metered request, and \
                 task(s) {} call a priced model with no token ceiling, so nothing bounds their \
                 spend. Set `max_tokens` (`max_tokens_total` for an agent), or drop the cap for a \
                 local/mock rehearsal.\n",
                tasks.join(", ")
            )
        })
    }

    /// The cheapest-path total, each task whose [`TaskCost::routes`] `start` places priced at
    /// the route of that index, per call at its token bound for each of its iterations (a gated
    /// task at nothing): a launch's frozen plan says where each walk starts. A task `start`
    /// does not place, or a route with no price, keeps the floor this check priced (the highest
    /// a priced route of its list can start at). Composed children add their own floor.
    #[must_use]
    pub fn min_path_from(&self, start: impl Fn(&TaskCost) -> Option<usize>) -> f64 {
        let composed: f64 = (self.composed.iter())
            .map(|call| call.min_path_total_usd)
            .sum();
        let tasks: f64 = (self.tasks.iter())
            .map(|task| {
                let checked = task.min_path_usd.unwrap_or(0.0);
                let model = start(task).and_then(|at| task.routes.get(at));
                match model.and_then(|m| route_call_usd(m, task.max_tokens)) {
                    Some(_) if task.gated => 0.0,
                    #[allow(clippy::cast_precision_loss)]
                    Some(per_call) => per_call * task.iterations as f64,
                    None => checked,
                }
            })
            .sum();
        tasks + composed
    }
}

/// Compute the cost envelope for a workflow.
#[must_use]
pub(super) fn ceiling(wf: &RawWorkflow) -> CostCeiling {
    let default_model = wf.model.as_ref().map(|m| m.value.clone());
    let mut tasks = Vec::new();
    let mut bounded_total_usd = 0.0;
    let mut min_path_total_usd = 0.0;
    let mut has_unbounded = false;

    for task in &wf.tasks {
        let (model_override, max_tokens) = match &task.value.action {
            RawAction::Infer(a) => (
                a.model.as_ref().map(|m| m.value.clone()),
                a.max_tokens.as_ref().map(|t| u64::from(t.value)),
            ),
            RawAction::Agent(a) => (
                a.model.as_ref().map(|m| m.value.clone()),
                a.max_tokens_total.as_ref().map(|t| t.value),
            ),
            // exec/invoke spend nothing on inference
            RawAction::Exec(_) | RawAction::Invoke(_) => continue,
            #[allow(
                clippy::unreachable,
                reason = "non_exhaustive future variant — enum and checker ship together; fail loud beats silently-wrong output"
            )]
            other => unreachable!("unknown action: {other:?}"),
        };
        // A closed model choice is priced at the member that costs the most (spec 01 §run).
        let model = nika_check_analyzer::priciest_model(
            wf,
            model_override.or_else(|| default_model.clone()),
            output_price_per_million,
        );
        // A `fallback:` list adds a route per alternative (spec 01 §run · Declared alternatives).
        let routes = route_models(wf, &task.value, model);

        let iterations = nika_check_analyzer::iteration_count(wf, &task.value);
        // every retry attempt can spend the full per-call budget
        let attempts = task
            .value
            .retry
            .as_ref()
            .map_or(1, |r| u64::from(r.value.max_attempts.max(1)));
        let gated = task.value.when.is_some();

        let priced = RoutesPriced::of(&routes, max_tokens);
        #[allow(clippy::cast_precision_loss)]
        let (n, a) = (iterations.map(|n| n as f64), attempts as f64);
        let (usd, unbounded_reason) = match (priced.worst, n) {
            (Err(UnboundedReason::NoTokenLimit), _) => (None, Some(UnboundedReason::NoTokenLimit)),
            (_, None) => (None, Some(UnboundedReason::UnknownIterations)),
            (Err(reason), Some(_)) => (None, Some(reason)),
            (Ok(per_call), Some(n)) => (Some(per_call * n * a), None),
        };
        let min_path_usd =
            (priced.floor.zip(n)).map(|(per_call, n)| if gated { 0.0 } else { per_call * n });
        bounded_total_usd += usd.unwrap_or(0.0);
        min_path_total_usd += min_path_usd.unwrap_or(0.0);
        if usd.is_none() {
            has_unbounded = true;
        }
        let model = priced.model;
        // Any route of the list may be the one that serves: each one's overrun is the task's.
        let reasoning = (routes.iter().flatten())
            .find(|m| nika_catalog::admission::reasons_beyond_bound(m))
            .cloned();
        let reasoning_beyond = reasoning.is_some();
        let reasoning_model = reasoning.filter(|m| routes.len() > 1 && Some(m) != model.as_ref());
        tasks.push(TaskCost {
            task: task.value.id.value.clone(),
            model,
            max_tokens,
            iterations: iterations.unwrap_or(0),
            attempts,
            gated,
            min_path_usd,
            usd,
            unbounded_reason,
            reasoning_beyond,
            reasoning_model,
            routes: if routes.len() > 1 {
                routes.into_iter().flatten().collect()
            } else {
                Vec::new()
            },
        });
    }

    CostCeiling {
        tasks,
        bounded_total_usd,
        min_path_total_usd,
        has_unbounded,
        composed: Vec::new(),
        media: media_costs(wf),
        mcp: Vec::new(),
    }
}

/// The model of every route `task` can take (spec 01 §run · Declared alternatives): `model` on
/// its selection, then each alternative's own, else `model` again. One route without a list.
fn route_models(wf: &RawWorkflow, task: &RawTask, model: Option<String>) -> Vec<Option<String>> {
    let alternatives = nika_schema::selection::Selection::of_task(wf, task)
        .map_or_else(Vec::new, |selection| selection.alternatives());
    let listed: Vec<Option<String>> = (alternatives.into_iter())
        .map(|(_, own)| own.map(str::to_owned).or_else(|| model.clone()))
        .collect();
    std::iter::once(model).chain(listed).collect()
}

/// One route's cost per call at the task's token bound, as the ceiling charges it (spec 07): a
/// free-output model's request limit at its input rate, else `max_tokens` at its output rate.
/// `None` when the route has no price or no bound: the floor a launch or a handover judges.
#[must_use]
pub fn route_call_usd(model: &str, max_tokens: Option<u64>) -> Option<f64> {
    call_usd(Some(model), max_tokens).ok()
}

/// [`route_call_usd`], with why the cost is unknown.
fn call_usd(model: Option<&str>, max_tokens: Option<u64>) -> Result<f64, UnboundedReason> {
    if let Some(free) = model.and_then(nika_check_analyzer::free_output_call_usd) {
        return Ok(free);
    }
    let tokens = max_tokens.ok_or(UnboundedReason::NoTokenLimit)?;
    #[allow(clippy::cast_precision_loss)]
    let at = |price: f64| (tokens as f64) * price / 1_000_000.0;
    (model.and_then(output_price_per_million).map(at)).ok_or(UnboundedReason::NoPrice)
}

/// The routes of one task priced per call, apart: the worst case at the route that costs the
/// most (an unbounded route first, then one with no price), and the floor at the priced route
/// that costs the most, since a launch may start on any route of the list; a launch that holds
/// its frozen plan prices the route it starts on instead ([`route_call_usd`]). A route that
/// served nothing spent nothing, so no two routes are paid for one call.
struct RoutesPriced {
    /// The model the worst case is priced at.
    model: Option<String>,
    /// The worst per-call cost, or why it is unknown.
    worst: Result<f64, UnboundedReason>,
    /// The per-call cost of the floor, `None` when no route has a price.
    floor: Option<f64>,
}

impl RoutesPriced {
    fn of(routes: &[Option<String>], max_tokens: Option<u64>) -> Self {
        let costs: Vec<Result<f64, UnboundedReason>> = (routes.iter())
            .map(|model| call_usd(model.as_deref(), max_tokens))
            .collect();
        let rank = |cost: &Result<f64, UnboundedReason>| match cost {
            Err(UnboundedReason::NoTokenLimit) => (2, 0.0),
            Err(_) => (1, 0.0),
            Ok(usd) => (0, *usd),
        };
        let worst = (0..costs.len()).reduce(|best, at| {
            let (now, then) = (rank(&costs[at]), rank(&costs[best]));
            if now.0 > then.0 || (now.0 == then.0 && now.1 > then.1) {
                at
            } else {
                best
            }
        });
        // A launch may start on any route of the list (the ones before it refused at launch):
        // without the frozen plan, the floor is the highest a priced route can start at.
        let floor = (costs.iter().filter_map(|cost| cost.as_ref().ok().copied())).reduce(f64::max);
        let at = worst.unwrap_or(0);
        Self {
            model: routes.get(at).cloned().flatten(),
            worst: costs
                .get(at)
                .copied()
                .unwrap_or(Err(UnboundedReason::NoPrice)),
            floor,
        }
    }
}

/// The paid-media builtin calls of `wf` ([`MediaCost`]): a literal provider
/// that bills, a templated one only the run decides, or the paid media an
/// `agent:` may call through its tools, on a task that can run (a literal
/// empty `for_each` never does: a proven zero is not an unknown).
fn media_costs(wf: &RawWorkflow) -> Vec<MediaCost> {
    wf.tasks
        .iter()
        .map(|task| &task.value)
        .filter(|task| nika_check_analyzer::iteration_count(wf, task) != Some(0))
        .flat_map(|task| match &task.action {
            RawAction::Invoke(invoke) => invoke_media(task, invoke).into_iter().collect(),
            RawAction::Agent(agent) => {
                let mut rows = agent_media(wf, task, agent);
                rows.extend(draw_media(task, agent));
                rows
            }
            _ => Vec::new(),
        })
        .collect()
}

/// One `invoke:` task's paid-media call, priced, unpriced or decided at run.
fn invoke_media(task: &RawTask, invoke: &nika_schema::raw::RawInvokeAction) -> Option<MediaCost> {
    let (tool, args) = (invoke.tool()?, invoke.args.as_ref()?);
    let quote = nika_check_analyzer::media_quote(&tool.value, &args.value);
    media_row(task, &tool.value, quote)
}

/// An `agent:` task's `images.draw` (spec 02 §Harness images): its image tool
/// runs `nika:image_generate` on the declared model, one image per call and
/// at most `max` calls per attempt, so it is priced as an `invoke:` of that
/// builtin asking `max` images of the same provider and model, each at the
/// dearest size the model is billed at, since the seat's call picks the size
/// at run. A local or mock model is not listed, as such an invoke is not; a
/// paid model the catalog does not price reads unpriced, which a cap refuses
/// at launch.
fn draw_media(task: &RawTask, agent: &nika_schema::raw::RawAgentAction) -> Option<MediaCost> {
    let draw = &agent.images.as_ref()?.value.draw.as_ref()?.value;
    let (provider, model) = draw.provider_model()?;
    let max = draw.max_images();
    let args = serde_json::json!({ "provider": provider, "model": model, "n": max });
    let tool = nika_schema::raw::RawAgentDraw::TOOL;
    let quote = nika_check_analyzer::media_quote(tool, &args);
    let mut row = media_row(task, tool, dearest_size(tool, quote, max))?;
    row.draw_max = Some(max);
    Some(row)
}

/// `quote` for `max` images at the dearest size the dated table bills the
/// model at, when it prices the model per image; any other quote as it is
/// (xAI's one price whatever the size, a model priced from usage).
fn dearest_size<'a>(tool: &str, quote: MediaQuote<'a>, max: u8) -> MediaQuote<'a> {
    let MediaQuote::Priced {
        provider,
        model,
        floor: MediaFloor::Usd { rate: Some(_), .. },
    } = quote
    else {
        return quote;
    };
    let nika_catalog::MediaPrice::Rated(rated) =
        nika_catalog::builtin_media_price(tool, provider, model)
    else {
        return quote;
    };
    match rated.image_ceiling(&nika_catalog::ImageRequest::new()) {
        Some(rate) => MediaQuote::Priced {
            provider,
            model,
            floor: MediaFloor::Usd {
                usd: rate.usd * f64::from(max),
                rate: Some(rate),
            },
        },
        None => quote,
    }
}

/// The row of one paid-media call `tool` of `task`, from its quote: `None`
/// when the call is not paid media (a local server, the mock, a keyless
/// voice, another builtin).
fn media_row(task: &RawTask, tool: &str, quote: MediaQuote<'_>) -> Option<MediaCost> {
    let (provider, model, floor, run_decided) = match quote {
        MediaQuote::Priced {
            provider,
            model,
            floor,
        } => (provider, model, Some(floor), false),
        MediaQuote::Unpriced { provider, model } => (provider, model, None, false),
        MediaQuote::RunDecided(template) => (template, None, None, true),
        _ => return None,
    };
    let rate = floor.map(|floor| match floor.rate() {
        Some(rate) => format!("${} per {}", rate.usd, rate.unit.label()),
        // xAI: one price per image whatever the model.
        None => nika_catalog::builtin_provider_floor_usd(tool, provider)
            .map_or_else(|| "per image".to_owned(), |usd| format!("${usd} per image")),
    });
    Some(MediaCost {
        task: task.id.value.clone(),
        tool: tool.to_owned(),
        provider: provider.to_owned(),
        model: model.map(str::to_owned),
        priced: floor.is_some(),
        usd_per_call: floor.and_then(MediaFloor::usd),
        rate,
        as_of: floor
            .and_then(MediaFloor::rate)
            .map(|rate| rate.as_of.to_owned()),
        run_decided,
        draw_max: None,
    })
}

/// The paid-media builtins an `agent:` may call through its tools: the model
/// picks the provider at run, so each is decided at run, judged before its
/// request under a cap (C-D3). A tool is reachable when the `tools:`
/// whitelist admits it (read with the runtime's matcher: the last matching
/// rule decides, `!` excludes) and `permits.tools` grants it.
fn agent_media(
    wf: &RawWorkflow,
    task: &RawTask,
    agent: &nika_schema::raw::RawAgentAction,
) -> Vec<MediaCost> {
    let Some(permits) = wf.permits.as_ref() else {
        return Vec::new(); // an undeclared block grants no tool
    };
    ["nika:image_generate", "nika:tts_generate"]
        .into_iter()
        .filter(|tool| {
            crate::trifecta::agent_whitelist(&agent.tools).admits(tool)
                && permits.value.allows_tool(tool)
        })
        .map(|tool| MediaCost {
            task: task.id.value.clone(),
            tool: tool.to_owned(),
            provider: "chosen by the agent".to_owned(),
            model: None,
            priced: false,
            usd_per_call: None,
            rate: None,
            as_of: None,
            run_decided: true,
            draw_max: None,
        })
        .collect()
}

/// Output price (USD per million tokens) for a `<provider>/<model>` string.
///
/// Resolves through the catalog's ONE resolved-string lookup
/// (`find_pricing_for`): a `provider/` prefix scopes the search so a bare
/// cross-provider substring match (`"my-gpt-4-finetune".contains("gpt-4")`)
/// can never misprice an unrelated model at another provider's rate; a
/// bare model id falls back to the unscoped lookup. The runtime's
/// task-completion pricing resolves through the SAME function — the floor
/// and the actual can never disagree on which row prices a model. Returns
/// `None` for local/unknown models — sovereign zero-price models are
/// « unpriced », never « free ».
pub(super) fn output_price_per_million(model: &str) -> Option<f64> {
    // The mock plane is the engine's own rehearsal: the echo never leaves
    // the process — no tokens are bought, no API is reached. A PROVEN
    // zero, priced $0.00 (A-02: the ⚠ COST UNBOUNDED on the first
    // artifact every beginner checks taught that the free rehearsal was
    // dangerous — and the run card already reports the truth, `$0.00`).
    // The sovereign locals stay unpriced, never free: their watts are
    // real; mock has no model at all, in any letter case.
    if nika_catalog::is_mock_model(model) {
        return Some(0.0);
    }
    nika_catalog::find_pricing_for(model).map(|p| p.output_per_million)
}

/// A `for_each:` count that is statically known: the expression resolves
/// through the ONE shared resolver ([`crate::static_literal_of`] — a bare
/// `${{ <authority>.<name> }}` whose declaration carries a literal) to an
/// ARRAY literal. Returns `None` for anything else — a task-output ref, a
/// computed/navigated expression, a typed input with no default, or a
/// non-array value — which stays an unknown count (`UnknownIterations`).
pub(super) fn static_vars_array_len(wf: &RawWorkflow, expr: &str) -> Option<u64> {
    crate::static_literal_of(wf, expr)?
        .as_array()
        .map(|a| a.len() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nika_schema::parser::{ParseMode, parse};
    use nika_schema::source::FileId;

    fn ceiling_of(yaml: &str) -> CostCeiling {
        ceiling(&parse(yaml, FileId::new(0), ParseMode::Strict).expect("parse"))
    }

    /// One task per paid-media shape C-D3 tells apart, and the work that is
    /// not paid media (mock, local, image processing, an empty fan).
    const MEDIA_ENVELOPE: &str = "\
nika: media
inputs:
  voice: { type: string, default: openai }
permits: { tools: [\"nika:image_generate\", \"nika:tts_generate\", \"nika:image_fx\"] }
tasks:
  speak:
    invoke: { tool: \"nika:tts_generate\", args: { provider: openai, text: hi, output_dir: ./out } }
  narrate:
    invoke: { tool: \"nika:tts_generate\", args: { model: eleven_multilingual_v2, text: hi, output_dir: ./out } }
  legacy:
    invoke: { tool: \"nika:tts_generate\", args: { model: eleven_multilingual_v1, text: hi, output_dir: ./out } }
  cover:
    invoke: { tool: \"nika:image_generate\", args: { model: gpt-image-1-mini, prompt: a star, output_dir: ./out } }
  poster:
    invoke: { tool: \"nika:image_generate\", args: { provider: openai, size: 1024x1024, quality: high, prompt: a star, output_dir: ./out } }
  flare:
    invoke: { tool: \"nika:image_generate\", args: { model: gpt-image-2.5-flare, prompt: a star, output_dir: ./out } }
  banner:
    invoke: { tool: \"nika:image_generate\", args: { provider: xai, prompt: a star, output_dir: ./out } }
  draft:
    invoke: { tool: \"nika:image_generate\", args: { provider: mock, prompt: a star, output_dir: ./out } }
  local:
    invoke: { tool: \"nika:tts_generate\", args: { provider: local, text: hi, output_dir: ./out } }
  chosen:
    invoke: { tool: \"nika:tts_generate\", args: { provider: \"${{ inputs.voice }}\", text: hi, output_dir: ./out } }
  none:
    for_each: { items: [] }
    invoke: { tool: \"nika:tts_generate\", args: { provider: openai, text: hi, output_dir: ./out } }
  halftone:
    invoke: { tool: \"nika:image_fx\", args: { input: ./out/a.png, effect: halftone, output: ./out/b.png } }
";

    /// C-D3 · the envelope names every paid media call outside the token
    /// ceiling: priced from the catalog (xAI's per-image price, or the dated
    /// media table's: `OpenAI`'s `gpt-image-2` and GPT Image 2.5, `ElevenLabs`'
    /// default), unpriced otherwise (`OpenAI`'s default voice, an older image
    /// model, an `ElevenLabs` id outside its price families). Local, mock,
    /// keyless and image-processing work is not paid media; a templated
    /// provider is the run's to judge; a literal empty fan never calls.
    #[test]
    fn paid_media_calls_ride_the_envelope_priced_or_unpriced() {
        type Row<'a> = (
            &'a str,
            &'a str,
            Option<&'a str>,
            bool,
            Option<&'a str>,
            bool,
        );
        let c = ceiling_of(MEDIA_ENVELOPE);
        let media: Vec<Row<'_>> = (c.media.iter())
            .map(|m| {
                let model = m.model.as_deref();
                let rate = m.rate.as_deref();
                (
                    m.task.as_str(),
                    m.provider.as_str(),
                    model,
                    m.priced,
                    rate,
                    m.run_decided,
                )
            })
            .collect();
        let narrate = Some("$80 per 1M characters");
        let poster = Some("$0.211 per image (1024x1024, high)");
        let flare = Some("$30 per 1M image output tokens");
        assert_eq!(
            media,
            [
                (
                    "speak",
                    "openai",
                    Some("gpt-4o-mini-tts"),
                    false,
                    None,
                    false
                ),
                (
                    "narrate",
                    "elevenlabs",
                    Some("eleven_multilingual_v2"),
                    true,
                    narrate,
                    false
                ),
                (
                    "legacy",
                    "elevenlabs",
                    Some("eleven_multilingual_v1"),
                    false,
                    None,
                    false
                ),
                (
                    "cover",
                    "openai",
                    Some("gpt-image-1-mini"),
                    false,
                    None,
                    false
                ),
                ("poster", "openai", Some("gpt-image-2"), true, poster, false),
                (
                    "flare",
                    "openai",
                    Some("gpt-image-2.5-flare"),
                    true,
                    flare,
                    false
                ),
                ("banner", "xai", None, true, Some("$0.02 per image"), false),
                // Only the run resolves it: listed, never judged at launch.
                ("chosen", "${{ inputs.voice }}", None, false, None, true),
            ]
        );
        assert!(c.tasks.is_empty(), "media never joins the token rows");
        assert_eq!(
            c.bounded_total_usd, 0.0,
            "media never folds into the totals"
        );
    }

    /// The floor of each priced call (per character × its text, per image ×
    /// its `n:`, none for a call billed from its usage), its date, and the
    /// JSON the check report carries.
    #[test]
    fn paid_media_rows_carry_their_floor_date_and_json() {
        let c = ceiling_of(MEDIA_ENVELOPE);
        let floors: Vec<Option<f64>> = c.media.iter().map(|m| m.usd_per_call).collect();
        assert_eq!(floors[0], None, "unpriced: no floor");
        assert!((floors[1].expect("two characters") - 80.0 * 2.0 / 1e6).abs() < 1e-15);
        assert_eq!(floors[4], Some(0.211));
        assert_eq!(
            floors[5], None,
            "metered from usage: no floor before the call"
        );
        assert!(c.media[5].metered() && !c.media[4].metered());
        assert_eq!(floors[6], Some(0.02));
        let unpriced: Vec<&str> = (c.media.iter())
            .filter(|m| m.unpriced())
            .map(|m| m.task.as_str())
            .collect();
        assert_eq!(unpriced, ["speak", "legacy", "cover"]);
        let date = nika_catalog::MEDIA_PRICING_AS_OF;
        assert_eq!(c.media[1].as_of.as_deref(), Some(date));
        assert_eq!(
            c.media[6].as_of, None,
            "xAI's price is not a dated table row"
        );
        let json = serde_json::to_value(&c).expect("cost json");
        assert_eq!(json["media"][0]["usd_per_call"], serde_json::Value::Null);
        assert_eq!(json["media"][0]["priced"], false);
        assert_eq!(json["media"][0].get("rate"), None, "omitted when unpriced");
        assert_eq!(json["media"][6]["usd_per_call"], 0.02);
        assert_eq!(json["media"][4]["as_of"], date);
        assert_eq!(
            json["media"][6].get("run_decided"),
            None,
            "omitted when false"
        );
        assert_eq!(json["media"][7]["run_decided"], true);
    }

    /// An `agent:` granted a paid-media builtin may bill it through its tools:
    /// the model picks the provider at run, so the call is listed as decided
    /// at run (never a launch refusal), and only where the whitelist admits
    /// it and `permits.tools` grants it.
    #[test]
    fn an_agents_paid_media_tools_are_decided_at_run() {
        let c = ceiling_of(
            "\
nika: draw
model: anthropic/claude-sonnet-4-6
permits: { tools: [\"nika:*\"] }
tasks:
  every:
    agent: { prompt: draw, tools: [\"nika:*\"] }
  images:
    agent: { prompt: draw, tools: [\"nika:*\", \"!nika:tts_generate\"] }
  reads:
    agent: { prompt: read, tools: [\"nika:read\"] }
",
        );
        let media: Vec<(&str, &str, &str, bool)> = (c.media.iter())
            .map(|m| {
                (
                    m.task.as_str(),
                    m.tool.as_str(),
                    m.provider.as_str(),
                    m.run_decided,
                )
            })
            .collect();
        let chosen = "chosen by the agent";
        assert_eq!(
            media,
            [
                ("every", "nika:image_generate", chosen, true),
                ("every", "nika:tts_generate", chosen, true),
                ("images", "nika:image_generate", chosen, true),
            ]
        );
        assert!(c.media.iter().all(|m| m.usd_per_call.is_none()));
    }

    /// Spec 02 §Harness images `draw:` · a draw is priced as an `invoke:` of
    /// `nika:image_generate` asking `max` images of the declared model: the
    /// model's per-image quote times `max`, unpriced for a paid model the
    /// catalog does not price (a cap refuses it at launch), not listed for a
    /// local or mock model. The row says it is a draw (`draw_max`).
    #[test]
    fn an_images_draw_is_priced_as_max_images_of_its_model() {
        type Row<'a> = (&'a str, &'a str, &'a str, Option<&'a str>, bool, Option<u8>);
        let c = ceiling_of(
            "\
nika: drawn
permits: { tools: [\"nika:image_generate\"] }
tasks:
  two:
    agent: { prompt: draw, images: { draw: { model: \"openai/gpt-image-2\", max: 2 } } }
  one:
    agent: { prompt: draw, images: { draw: { model: \"openai/gpt-image-2\" } } }
  grok:
    agent: { prompt: draw, images: { draw: { model: \"xai/grok-imagine-image\", max: 3 } } }
  old:
    agent: { prompt: draw, images: { draw: { model: \"openai/gpt-image-1-mini\" } } }
  sovereign:
    agent: { prompt: draw, images: { draw: { model: \"local/flux-schnell\", max: 4 } } }
  rehearsal:
    agent: { prompt: draw, images: { draw: { model: \"mock/mock-image-1\" } } }
  plain:
    agent: { prompt: draw, images: { save: ./out/a.png } }
",
        );
        let rows: Vec<Row<'_>> = (c.media.iter())
            .map(|m| {
                (
                    m.task.as_str(),
                    m.tool.as_str(),
                    m.provider.as_str(),
                    m.model.as_deref(),
                    m.priced,
                    m.draw_max,
                )
            })
            .collect();
        let tool = "nika:image_generate";
        assert_eq!(
            rows,
            [
                ("two", tool, "openai", Some("gpt-image-2"), true, Some(2)),
                ("one", tool, "openai", Some("gpt-image-2"), true, Some(1)),
                ("grok", tool, "xai", None, true, Some(3)),
                (
                    "old",
                    tool,
                    "openai",
                    Some("gpt-image-1-mini"),
                    false,
                    Some(1)
                ),
            ]
        );
        // One image of the model at its dearest size: the seat's call picks the size at run.
        let nika_catalog::MediaPrice::Rated(rated) =
            nika_catalog::builtin_media_price(tool, "openai", Some("gpt-image-2"))
        else {
            panic!("gpt-image-2 is priced per image");
        };
        let ceiling = rated.image_ceiling(&nika_catalog::ImageRequest::new());
        let per_image = ceiling.expect("a per-image row").usd;
        // An `invoke:` of the builtin at the default size costs no more.
        let one_image = serde_json::json!({ "provider": "openai", "model": "gpt-image-2" });
        let quote = nika_check_analyzer::media_quote(tool, &one_image);
        let MediaQuote::Priced { floor, .. } = quote else {
            panic!("gpt-image-2 is priced per image: {quote:?}");
        };
        assert!(floor.usd().expect("a per-image quote") <= per_image);
        let two = c.media[0].usd_per_call.expect("priced");
        let one = c.media[1].usd_per_call.expect("priced");
        assert!(
            (two - 2.0 * per_image).abs() < 1e-12,
            "{two} vs {per_image}"
        );
        assert!((one - per_image).abs() < 1e-12, "{one} vs {per_image}");
        let grok = c.media[2].usd_per_call.expect("priced per image");
        assert!((grok - 3.0 * 0.02).abs() < 1e-12, "{grok}");
        assert_eq!(c.media[2].rate.as_deref(), Some("$0.02 per image"));
        let unpriced: Vec<&str> = (c.media.iter())
            .filter(|m| m.unpriced())
            .map(|m| m.task.as_str())
            .collect();
        assert_eq!(unpriced, ["old"], "the launch cap refuses it, as an invoke");
        let json = serde_json::to_value(&c).expect("cost json");
        assert_eq!(json["media"][0]["draw_max"], 2);
        assert_eq!(json["media"][0]["tool"], tool);
    }

    /// An invoke row and an agent's whitelist row are no draw: `draw_max` stays
    /// absent from their JSON.
    #[test]
    fn only_a_draw_row_carries_draw_max() {
        let c = ceiling_of(MEDIA_ENVELOPE);
        assert!(c.media.iter().all(|m| m.draw_max.is_none()));
        let json = serde_json::to_value(&c).expect("cost json");
        assert_eq!(
            json["media"][0].get("draw_max"),
            None,
            "omitted when absent"
        );
    }

    /// A composed child's paid media rides the parent's envelope under the
    /// calling task (`nika check` on the parent no longer prints a free
    /// `$0.00` over a child the run refuses under a cap); a call that never
    /// runs (a literal empty fan) brings none.
    #[test]
    fn a_composed_childs_paid_media_is_the_calling_tasks() {
        let child = ceiling_of(
            "\
nika: child
permits: { tools: [\"nika:tts_generate\"] }
tasks:
  speak:
    invoke: { tool: \"nika:tts_generate\", args: { provider: openai, text: hi, output_dir: ./out } }
",
        );
        let mut parent =
            ceiling_of("nika: parent\ntasks:\n  noop:\n    exec: { command: [\"true\"] }\n");
        parent.fold_composed(
            "call".into(),
            "./child.nika".into(),
            &child,
            Some(1),
            1,
            false,
        );
        parent.fold_composed(
            "never".into(),
            "./child.nika".into(),
            &child,
            Some(0),
            1,
            false,
        );
        let media: Vec<(&str, &str, Option<f64>)> = (parent.media.iter())
            .map(|m| (m.task.as_str(), m.provider.as_str(), m.usd_per_call))
            .collect();
        assert_eq!(media, [("call", "openai", None)]);
    }

    #[test]
    fn bounded_infer_is_priced() {
        let c = ceiling_of(
            "\
nika: priced
model: anthropic/claude-sonnet-4-6
tasks:
  ask:
    infer: { prompt: \"hi\", max_tokens: 1000 }
",
        );
        assert_eq!(c.tasks.len(), 1);
        assert!(!c.has_unbounded, "a token-bounded priced task is bounded");
        assert!(c.bounded_total_usd > 0.0, "sonnet has a price");
        assert_eq!(c.tasks[0].max_tokens, Some(1000));
    }

    /// B20 / issue 1297: `gemini/gemini-2.5-flash` with a token bound is a
    /// priced cloud ceiling, never `NoPrice` / `est unbounded`. Check JSON
    /// serializes that honesty (`priced: true`, no `NoPrice` reason).
    #[test]
    fn gemini_flash_with_max_tokens_is_priced_not_unbounded() {
        let yaml = "\
nika: gemini-b20
model: gemini/gemini-2.5-flash
permits: {}
tasks:
  ping:
    infer: { prompt: \"PONG\", max_tokens: 256 }
";
        let c = ceiling_of(yaml);
        assert_eq!(c.tasks.len(), 1, "{c:?}");
        assert!(
            !c.has_unbounded,
            "priced flash + max_tokens is a ceiling, not unbounded: {c:?}"
        );
        assert_eq!(c.tasks[0].unbounded_reason, None);
        assert!(
            c.tasks[0].usd.is_some_and(|usd| usd > 0.0),
            "output-token ceiling is a real snapshot rate: {c:?}"
        );
        let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("parse");
        let report = crate::check(&wf);
        let ep = report
            .data_journey
            .model_endpoints
            .iter()
            .find(|e| e.task == "ping")
            .expect("flash endpoint");
        assert!(ep.priced, "check JSON priced: true, got {ep:?}");
        assert_eq!(ep.locus, crate::EndpointLocus::Cloud);
        let json = serde_json::to_string(&report).expect("report json");
        assert!(
            !json.contains("NoPrice"),
            "check JSON must not carry NoPrice for a priced cloud seat: {json}"
        );
        assert!(
            !json.contains("est unbounded"),
            "check JSON must not print est unbounded for priced flash: {json}"
        );
    }

    #[test]
    fn for_each_over_a_literal_vars_array_is_bounded() {
        // NEW-5: a static `${{ const.items }}` over a literal array has a known
        // count → bounded cost (parity with an inline list), not UnknownIterations.
        let c = ceiling_of(
            "\
nika: fe-vars
model: anthropic/claude-sonnet-4-6
const:
  items: [\"a\", \"b\", \"c\"]
tasks:
  fan:
    for_each: { items: \"${{ const.items }}\" }
    infer: { prompt: \"x\", max_tokens: 100 }
",
        );
        assert!(
            !c.has_unbounded,
            "literal const-array count is statically known"
        );
        assert_eq!(c.tasks[0].iterations, 3);
        assert!(c.tasks[0].usd.is_some(), "bounded → priced");
    }

    #[test]
    fn for_each_over_a_typed_var_without_default_stays_unknown() {
        // No literal at check time → still UnknownIterations (correct).
        let c = ceiling_of(
            "\
nika: fe-typed
model: anthropic/claude-sonnet-4-6
inputs:
  items: { type: { array: string }, required: true }
tasks:
  fan:
    for_each: { items: \"${{ inputs.items }}\" }
    infer: { prompt: \"x\", max_tokens: 100 }
",
        );
        assert!(c.has_unbounded);
        assert_eq!(
            c.tasks[0].unbounded_reason,
            Some(UnboundedReason::UnknownIterations)
        );
    }

    #[test]
    fn for_each_over_a_typed_array_with_default_is_bounded() {
        // The typed-array-with-literal-`default:` path also resolves to a count.
        let c = ceiling_of(
            "\
nika: fe-typed-default
model: anthropic/claude-sonnet-4-6
inputs:
  items: { type: { array: string }, default: [\"a\", \"b\"] }
tasks:
  fan:
    for_each: { items: \"${{ inputs.items }}\" }
    infer: { prompt: \"x\", max_tokens: 100 }
",
        );
        assert!(!c.has_unbounded, "typed-array default is a known count");
        assert_eq!(c.tasks[0].iterations, 2);
    }

    #[test]
    fn missing_max_tokens_is_unbounded() {
        let c = ceiling_of(
            "\
nika: unbounded
model: anthropic/claude-sonnet-4-6
tasks:
  ask:
    infer: { prompt: \"hi\" }
",
        );
        assert!(c.has_unbounded, "no max_tokens = unbounded — the foot-gun");
        assert_eq!(
            c.tasks[0].unbounded_reason,
            Some(UnboundedReason::NoTokenLimit)
        );
        assert_eq!(c.tasks[0].usd, None);
    }

    #[test]
    fn local_model_is_unpriced_not_free() {
        let c = ceiling_of(
            "\
nika: local
model: ollama/llama3
tasks:
  ask:
    infer: { prompt: \"hi\", max_tokens: 1000 }
",
        );
        assert!(
            c.has_unbounded,
            "local has no cloud price → reported, not $0"
        );
        assert_eq!(c.tasks[0].unbounded_reason, Some(UnboundedReason::NoPrice));
    }

    /// A-02 · the mock plane is a PROVEN zero, never an unknown: the
    /// echo never leaves the process, so a capped mock task is bounded
    /// at $0.00 — the ⚠ COST UNBOUNDED on the first artifact every
    /// beginner checks was teaching that the free rehearsal is
    /// dangerous. The sister law stays: locals are unpriced (their
    /// watts are real — `local_model_is_unpriced_not_free` above).
    #[test]
    fn mock_is_a_proven_zero_never_unpriced() {
        let c = ceiling_of(
            "\
nika: rehearsal
model: mock/echo
tasks:
  ask:
    infer: { prompt: \"hi\", max_tokens: 1000 }
",
        );
        assert!(!c.has_unbounded, "mock is $0 by construction: {c:?}");
        assert_eq!(c.tasks[0].unbounded_reason, None);
        assert_eq!(c.tasks[0].usd, Some(0.0));
        assert_eq!(c.bounded_total_usd, 0.0);
        // The cap habit still teaches: an UNCAPPED mock task keeps the
        // NoTokenLimit report (true — and the habit survives the swap
        // to a real model).
        let uncapped = ceiling_of(
            "\
nika: rehearsal-uncapped
model: mock/echo
tasks:
  ask:
    infer: { prompt: \"hi\" }
",
        );
        assert_eq!(
            uncapped.tasks[0].unbounded_reason,
            Some(UnboundedReason::NoTokenLimit)
        );
    }

    /// The mock is the mock under any letter case, as the run reads it: `Mock/Echo` is a proven
    /// $0.00, never an unpriced model.
    #[test]
    fn mock_is_a_proven_zero_under_any_letter_case() {
        let c = ceiling_of(
            "\
nika: rehearsal-case
model: Mock/Echo
tasks:
  ask:
    infer: { prompt: \"hi\", max_tokens: 1000 }
",
        );
        assert!(!c.has_unbounded, "Mock/Echo is $0 by construction: {c:?}");
        assert_eq!(c.tasks[0].unbounded_reason, None);
        assert_eq!(c.tasks[0].usd, Some(0.0));
    }

    #[test]
    fn exec_and_invoke_cost_nothing() {
        let c = ceiling_of(
            "\
nika: noinfer
tasks:
  sh:
    exec: { command: [\"true\"] }
  tool:
    invoke: { tool: \"nika:read\", args: { path: \"x\" } }
",
        );
        assert!(c.tasks.is_empty(), "no inference tasks → no cost rows");
        assert_eq!(c.bounded_total_usd, 0.0);
    }

    #[test]
    fn retry_multiplies_the_worst_path_not_the_cheapest() {
        // Ignoring retry: silently UNDERCOUNTED the ceiling — 3 attempts
        // can each spend the full budget; first-try success spends 1×.
        let plain = ceiling_of(
            "nika: w\nmodel: anthropic/claude-sonnet-4-6\ntasks:\n  t:\n    infer: { prompt: \"x\", max_tokens: 1000 }\n",
        );
        let retried = ceiling_of(
            "nika: w\nmodel: anthropic/claude-sonnet-4-6\ntasks:\n  t:\n    retry: { max_attempts: 3 }\n    infer: { prompt: \"x\", max_tokens: 1000 }\n",
        );
        assert_eq!(retried.tasks[0].attempts, 3);
        let one = plain.bounded_total_usd;
        assert!(
            (retried.bounded_total_usd - one * 3.0).abs() < 1e-9,
            "worst path is 3×: {} vs {}",
            retried.bounded_total_usd,
            one * 3.0
        );
        assert!(
            (retried.min_path_total_usd - one).abs() < 1e-9,
            "cheapest path is first-try 1×"
        );
    }

    #[test]
    fn when_gated_task_zeroes_the_cheapest_path() {
        let c = ceiling_of(
            "nika: w\nmodel: anthropic/claude-sonnet-4-6\ntasks:\n  a:\n    exec: { command: [\"true\"] }\n  t:\n    with: { a_status: \"${{ tasks.a.status }}\" }\n    when: ${{ with.a_status == 'success' }}\n    infer: { prompt: \"x\", max_tokens: 1000 }\n",
        );
        assert!(c.tasks[0].gated);
        assert_eq!(c.tasks[0].min_path_usd, Some(0.0), "gate closed → $0");
        assert!(
            c.bounded_total_usd > 0.0 && c.min_path_total_usd == 0.0,
            "interval is [0, worst]"
        );
    }

    #[test]
    fn ungated_unretried_task_has_a_degenerate_interval() {
        let c = ceiling_of(
            "nika: w\nmodel: anthropic/claude-sonnet-4-6\ntasks:\n  t:\n    infer: { prompt: \"x\", max_tokens: 1000 }\n",
        );
        assert!(
            (c.min_path_total_usd - c.bounded_total_usd).abs() < 1e-12,
            "no structure to vary → min == max"
        );
    }

    #[test]
    fn agent_uses_max_tokens_total() {
        let c = ceiling_of(
            "\
nika: agentcost
model: anthropic/claude-sonnet-4-6
tasks:
  loop:
    agent: { prompt: \"go\", max_tokens_total: 50000 }
",
        );
        assert_eq!(c.tasks[0].max_tokens, Some(50000));
        assert!(!c.has_unbounded && c.bounded_total_usd > 0.0);
    }
}

#[cfg(test)]
mod regression {
    use super::*;
    use nika_schema::parser::{ParseMode, parse};
    use nika_schema::source::FileId;

    fn ceiling_of(yaml: &str) -> CostCeiling {
        ceiling(&parse(yaml, FileId::new(0), ParseMode::Strict).expect("parse"))
    }

    #[test]
    fn cross_provider_substring_does_not_misprice() {
        // `ollama/my-gpt-4-finetune` must NOT pick up the OpenAI gpt-4 rate
        // via a bare `.contains("gpt-4")` — provider-scoped lookup fails on
        // the unknown local model → reported NoPrice, not mispriced.
        let c = ceiling_of(
            "\
nika: w
model: ollama/my-gpt-4-finetune
tasks:
  t:
    infer: { prompt: \"hi\", max_tokens: 1000 }
",
        );
        assert!(
            c.has_unbounded,
            "unknown local model is unpriced, not mispriced"
        );
        assert_eq!(c.tasks[0].unbounded_reason, Some(UnboundedReason::NoPrice));
    }
}

#[cfg(test)]
mod for_each_fanout {
    use super::*;
    use nika_schema::parser::{ParseMode, parse};
    use nika_schema::source::FileId;

    fn ceiling_of(yaml: &str) -> CostCeiling {
        ceiling(&parse(yaml, FileId::new(0), ParseMode::Strict).expect("parse"))
    }

    #[test]
    fn literal_for_each_multiplies_cost_by_count() {
        // 5-element literal list = 5× the per-call cost (was a 5× undercount).
        let single = ceiling_of(
            "nika: w\nmodel: anthropic/claude-sonnet-4-6\ntasks:\n  t:\n    infer: { prompt: \"x\", max_tokens: 1000 }\n",
        );
        let batch = ceiling_of(
            "nika: w\nmodel: anthropic/claude-sonnet-4-6\ntasks:\n  t:\n    for_each: { items: [1, 2, 3, 4, 5] }\n    infer: { prompt: \"x ${{ item }}\", max_tokens: 1000 }\n",
        );
        assert_eq!(batch.tasks[0].iterations, 5);
        let one = single.bounded_total_usd;
        assert!(
            (batch.bounded_total_usd - one * 5.0).abs() < 1e-9,
            "5 iterations cost 5× a single call: {} vs {}",
            batch.bounded_total_usd,
            one * 5.0
        );
    }

    /// #1510 — `max_items` bounds an expression fan the estimator could
    /// not size: the ceiling is `cap × per-call`, no longer UNBOUNDED. A
    /// known (const-backed) count still wins when it is smaller — the
    /// cap is a ceiling, never a multiplier past the real count.
    #[test]
    fn max_items_bounds_an_expression_fan() {
        let capped = ceiling_of(
            "nika: w\nmodel: anthropic/claude-sonnet-4-6\ninputs: { items: { type: { array: string }, required: true } }\ntasks:\n  t:\n    for_each: { items: \"${{ inputs.items }}\", max_items: 4 }\n    infer: { prompt: \"x ${{ item }}\", max_tokens: 1000 }\n",
        );
        assert!(!capped.has_unbounded, "{capped:?}");
        assert_eq!(capped.tasks[0].iterations, 4);
        assert_eq!(capped.tasks[0].unbounded_reason, None);
        assert!(capped.bounded_total_usd > 0.0, "{capped:?}");
        let known = ceiling_of(
            "nika: w\nmodel: anthropic/claude-sonnet-4-6\nconst: { items: [1, 2] }\ntasks:\n  t:\n    for_each: { items: \"${{ const.items }}\", max_items: 4 }\n    infer: { prompt: \"x ${{ item }}\", max_tokens: 1000 }\n",
        );
        assert_eq!(known.tasks[0].iterations, 2, "the smaller known count wins");
    }

    #[test]
    fn expression_for_each_is_unbounded() {
        // ${{ inputs.items }} source → unknown iteration count → unbounded.
        let c = ceiling_of(
            "nika: w\nmodel: anthropic/claude-sonnet-4-6\ninputs: { items: { type: string, required: true } }\ntasks:\n  t:\n    for_each: { items: \"${{ inputs.items }}\" }\n    infer: { prompt: \"x ${{ item }}\", max_tokens: 1000 }\n",
        );
        assert!(c.has_unbounded);
        assert_eq!(
            c.tasks[0].unbounded_reason,
            Some(UnboundedReason::UnknownIterations)
        );
    }
}

#[cfg(test)]
mod ceiling_arithmetic {
    use super::*;
    use nika_schema::parser::{ParseMode, parse};
    use nika_schema::source::FileId;

    fn ceiling_of(yaml: &str) -> CostCeiling {
        ceiling(&parse(yaml, FileId::new(0), ParseMode::Strict).expect("parse"))
    }

    fn single_task(max_tokens: u32) -> CostCeiling {
        ceiling_of(&format!(
            "nika: w\nmodel: anthropic/claude-sonnet-4-6\ntasks:\n  t:\n    infer: {{ prompt: \"x\", max_tokens: {max_tokens} }}\n",
        ))
    }

    #[test]
    fn per_call_cost_stays_a_small_fraction_of_a_token_budget() {
        // per_call = tokens × price / 1e6. For a 100-token sonnet call the
        // real figure is sub-cent. The `/`→`%` mutant (tokens×price % 1e6) and
        // the `/`→`*` mutant (tokens×price×1e6) on line 137 both blow the
        // figure past $1 — pinned by this upper bound.
        let c = single_task(100);
        assert!(c.bounded_total_usd > 0.0, "sonnet is priced");
        assert!(
            c.bounded_total_usd < 1.0,
            "100 tokens ÷ 1e6 is a fraction of a cent, got {}",
            c.bounded_total_usd
        );
    }

    #[test]
    fn cost_ordering_follows_price_ordering() {
        // per_call = tokens × price / 1e6 ∝ price. The `*`→`/` mutant on line
        // 137 (tokens ÷ price) makes per_call ∝ 1/price, INVERTING which model
        // costs more. Compare two models at the same token budget: the cost
        // order must match the price order. Prices are fetched live, so the
        // test is magnitude-agnostic — it only needs the two to differ.
        let cheap_model = "anthropic/claude-sonnet-4-6";
        let dear_model = "openai/gpt-4o-mini";
        let p_cheap = output_price_per_million(cheap_model).expect("sonnet priced");
        let p_dear = output_price_per_million(dear_model).expect("gpt-4o-mini priced");
        assert!(
            (p_cheap - p_dear).abs() > f64::EPSILON,
            "the two models must have distinct output prices to order them"
        );

        let cost_of = |model: &str| {
            let yaml = format!(
                "nika: w\nmodel: {model}\ntasks:\n  t:\n    infer: {{ prompt: \"x\", max_tokens: 1000 }}\n",
            );
            ceiling_of(&yaml).bounded_total_usd
        };
        let usd_cheap = cost_of(cheap_model);
        let usd_dear = cost_of(dear_model);
        assert_eq!(
            usd_cheap > usd_dear,
            p_cheap > p_dear,
            "cost order must follow price order ({cheap_model}={p_cheap} ${usd_cheap}, {dear_model}={p_dear} ${usd_dear})"
        );
    }

    #[test]
    fn ungated_unretried_fanout_has_equal_path_costs() {
        // For an ungated, unretried task: worst = per_call × n (line 139) and
        // cheapest = per_call × n (line 141) — equal. The `*`→`/` mutant on
        // line 141 makes cheapest = per_call / n; with n = 2 that diverges from
        // worst (the degenerate n = 1 case cannot see it, which is why it
        // survived). Both ends are still priced (sonnet), so they compare.
        let c = ceiling_of(
            "nika: w\nmodel: anthropic/claude-sonnet-4-6\ntasks:\n  t:\n    for_each: { items: [1, 2] }\n    infer: { prompt: \"x ${{ item }}\", max_tokens: 1000 }\n",
        );
        assert_eq!(c.tasks[0].iterations, 2, "two-element list = 2 iterations");
        assert!(c.bounded_total_usd > 0.0, "priced worst path");
        assert!(
            (c.min_path_total_usd - c.bounded_total_usd).abs() < 1e-12,
            "ungated unretried: cheapest == worst (both per_call × 2), got {} vs {}",
            c.min_path_total_usd,
            c.bounded_total_usd
        );
    }

    /// E39 N6 · the refusal a zero budget owes: only a task that certainly calls a priced model
    /// with no token ceiling (ungated, a known non-empty fan). Mock (a proven $0), unpriced local
    /// seats, gated work and a bounded task never count, and a budget above zero refuses nothing.
    #[test]
    fn a_zero_budget_refuses_only_certain_unbounded_priced_calls() {
        let of = |model: &str, task: &str| {
            ceiling_of(&format!("nika: z\nmodel: {model}\ntasks:\n  ask:\n{task}"))
        };
        let priced = "anthropic/claude-sonnet-4-6";
        let unbounded = "    infer: { prompt: \"hi\" }\n";
        let refusal = of(priced, unbounded)
            .zero_budget_refusal(0.0)
            .expect("refused");
        assert!(
            refusal.contains("`ask`") && refusal.contains("max_tokens"),
            "{refusal}"
        );
        let agent = "    agent: { prompt: \"hi\", max_turns: 1 }\n";
        assert!(of(priced, agent).zero_budget_refusal(0.0).is_some());
        for (model, task) in [
            ("mock/echo", unbounded),
            ("ollama/llama3", unbounded),
            (
                priced,
                "    when: \"${{ inputs.go }}\"\n    infer: { prompt: \"hi\" }\n",
            ),
            (priced, "    infer: { prompt: \"hi\", max_tokens: 100 }\n"),
        ] {
            assert_eq!(
                of(model, task).zero_budget_refusal(0.0),
                None,
                "{model}: {task}"
            );
        }
        assert_eq!(of(priced, unbounded).zero_budget_refusal(0.01), None);
    }
}

#[cfg(test)]
mod static_vars_array_len_unit {
    use super::*;
    use nika_schema::raw::RawWorkflow;
    use nika_schema::source::{Span, Spanned};
    use nika_schema::types::VarDecl;

    fn var(name: &str, value: serde_json::Value) -> (Spanned<String>, VarDecl) {
        (
            Spanned::new(name.to_owned(), Span::default()),
            VarDecl::Untyped(value),
        )
    }

    #[test]
    fn resolves_the_named_var_not_a_different_one() {
        // The `==`→`!=` mutant on the `find(|(k, _)| k.value == name)` predicate
        // would match the FIRST var whose name is NOT the target — here `other`
        // (len 1) instead of `items` (len 3). `items` is listed first so the
        // `!=` mutant skips it and resolves the wrong array → 1 not 3.
        let mut wf = RawWorkflow::new();
        wf.consts
            .push(var("items", serde_json::json!(["a", "b", "c"])));
        wf.consts.push(var("other", serde_json::json!(["x"])));
        assert_eq!(
            static_vars_array_len(&wf, "${{ const.items }}"),
            Some(3),
            "must resolve `items` (len 3), never a different entry"
        );
    }

    #[test]
    fn rejects_a_non_alphanumeric_var_name() {
        // The `||`→`&&` mutant on the guard makes the empty/bad-char test
        // require BOTH conditions; a non-empty name with a `-` then falls
        // through and (because the var exists) resolves a count instead of the
        // correct `None`. The bare-name guard must reject `bad-name` outright.
        let mut wf = RawWorkflow::new();
        wf.consts
            .push(var("bad-name", serde_json::json!(["one", "two"])));
        assert_eq!(
            static_vars_array_len(&wf, "${{ const.bad-name }}"),
            None,
            "a hyphenated name is not a bare `const.<ident>` — reject, never count"
        );
    }
}
