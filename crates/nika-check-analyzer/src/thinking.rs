// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The `infer.thinking` judgments — the cross-field and cross-fact laws
//! the parser cannot hold.
//!
//! The parser validates each field's TYPE (`thinking.enabled` bool ·
//! `budget_tokens` u32 · `max_tokens` u32) and stops; the dispatch copies
//! `budget_tokens` verbatim into the provider call — nothing downstream
//! re-judges either law. Both were false greens: ✔ check, then the
//! refusal (or the silently dropped budget) at run.
//!
//! - **the budget lives UNDER the cap** — with `budget_tokens` and
//!   `max_tokens` both declared, the budget must be smaller: the
//!   reasoning share lives inside `max_tokens`, so a budget ≥ the cap
//!   leaves no room for the visible answer and the provider refuses the
//!   call at run.
//! - **the seat can reason** — `thinking: { enabled: true }` on a model
//!   the catalog RECORDS as unable to reason is a dead declaration (the
//!   wire 400s or drops the budget). Refused only when the catalog
//!   positively knows the exact seat — a provider row or an EXACT pricing
//!   pattern (the two lanes the run itself trusts · the `catalog_warning`
//!   precedent) — and its rule says that it does not reason. A fuzzy
//!   pricing match never counts: it exists to absorb dated variants for a
//!   cost estimate, not to license a refusal. A model whose rule records
//!   nothing keeps the defaults (`reasoning = false` = « no evidence it
//!   reasons », NOT « it cannot »): read as « cannot », they refused six
//!   Gemini 3 models that think by default (#2602). Such a model draws
//!   the hint on what its route is not sent, never this refusal.
//! - **the cap leaves room for a thinking seat** — a catalog-known
//!   reasoning model (Gemini 2.5 Flash thinks by default — no
//!   `thinking:` block required) under a tiny `max_tokens` burns the
//!   whole cap on the reasoning trace and the run dies NIKA-INFER-004.
//!   Raising the cap to [`MIN_REASONING_MAX_TOKENS`] is the repair.
//!   B21 / B30 / issue 1305. On Gemini 3 the same cap is a hint
//!   ([`floor_is_a_hint`] · #2602).
//! - **the seat fixes its sampling** — a `temperature:` other than the
//!   default (on an `infer:` or an `agent:` task) on a catalog-known seat
//!   whose provider refuses it ([`nika_catalog::refuses_sampling`]: the
//!   Claude 5 models on Anthropic's API, the o-series and GPT-5, GPT-5 mini
//!   and GPT-5 nano on the `openai` provider's) is an HTTP 400 at run.
//! - **the seat thinks adaptively** — a `thinking.budget_tokens` on a
//!   catalog-known seat whose provider refuses a budget
//!   ([`nika_catalog::refuses_thinking_budget`]) is an HTTP 400 at run; the
//!   repair is `run.reasoning.effort`. A nickname is judged as the model it
//!   names, and a value is never dropped: the check names it.
//! - **the route is sent the block** — a part of `thinking:` the route's
//!   provider takes no field for is a hint ([`thinking_not_sent`] · #2587),
//!   and no law here reads such a part as if it had an effect.
//!
//! A templated seat (`${{ }}`) is judged THROUGH its declared default —
//! the same [`crate::static_literal_of`] law the MODELS rung applies;
//! one with no literal default defers to the run, making no claim.
//!
//! The lane's home, two descents in one day (2026-08-25): written beside
//! `nika-cli`'s models rung, which the 15k crate wall pushed to
//! `nika-check` — already at the wall itself — and on to this substrate
//! (the ADR-115 direction), which also owns the [`static_literal_of`](crate::static_literal_of)
//! resolver the via-default arm reads. The judge stays pure; the CLI
//! folds the rows into its `ModelsAudit` beside the resolver's findings.

use nika_schema::Spanned;
use nika_schema::raw::{RawAction, RawInferAction, RawTask, RawWorkflow};

mod not_sent;

pub use not_sent::thinking_not_sent;

use not_sent::{cannot_reason, off_by_default, switched_off, typed_answer_budget};

/// Smallest `max_tokens` a catalog-known reasoning seat may declare.
/// Below this the thinking trace eats the cap and the visible answer is
/// blank (NIKA-INFER-004 at run). 256 is the measured repair for Gemini
/// 2.5 Flash (issue 1305 · 16 fails, 256 works). A Gemini 3 seat under it
/// is hinted, not refused.
pub const MIN_REASONING_MAX_TOKENS: u32 = 256;

/// The cap under which a catalog-known reasoning seat is HINTED, never
/// refused ([`reasoning_cap_hints`]): the seat is legal at 256, but a
/// long think under a few-thousand-token cap truncates the visible
/// answer — a `schema:` task then fails NIKA-INFER-002 (the cut JSON
/// never validates), a plain one is cut or blank (NIKA-INFER-004). 4096
/// is the cap `nika compile` emits for such a seat (the product
/// matrix, 2026-09-21: gpt-5-mini under the composer's 1200 died on
/// three intents, at 4096 answered). Above it the hint is silent.
pub const REASONING_COMFORT_MAX_TOKENS: u32 = 4096;

/// One thinking-law refusal: the task carrying the dead or
/// self-defeating declaration, the seat it names, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ThinkingFinding {
    /// The task carrying the `thinking:` block.
    pub task: String,
    /// The seat the judgment read (task `model:` or the envelope
    /// default · the declared default of a templated seat · `-` when the
    /// budget-vs-cap law fired with no seat declared).
    pub model: String,
    /// Why — the law violated and the repair.
    pub why: String,
}

impl ThinkingFinding {
    /// Construct (INV-019 · `new()` on every `#[non_exhaustive]` struct).
    #[must_use]
    pub fn new(task: String, model: String, why: String) -> Self {
        Self { task, model, why }
    }
}

/// Judge every infer task against the thinking laws the module doc
/// names. Deterministic and catalog-bound: the same workflow on the
/// same binary yields the same findings.
#[must_use]
pub fn thinking_findings(wf: &RawWorkflow) -> Vec<ThinkingFinding> {
    let alternatives = crate::alternative_task_models(wf);
    let mut findings = Vec::new();
    for task in &wf.tasks {
        let id = task.value.id.value.as_str();
        // The task's own seat, then each alternative of its `fallback:` list that names a model:
        // every route is judged as if it were the selection (spec 01 §run).
        let seats = |own: Option<&Spanned<String>>| {
            let listed = (alternatives.iter()).filter(|(task, _)| task == id);
            std::iter::once(judged_model(wf, own)).chain(listed.map(|(_, m)| Some(m.clone())))
        };
        let action = match &task.value.action {
            RawAction::Infer(action) => action,
            RawAction::Agent(agent) => {
                let temperature = agent.temperature.as_ref();
                (seats(agent.model.as_ref()))
                    .for_each(|seat| findings.extend(fixed_sampling(id, seat, temperature)));
                continue;
            }
            _ => continue,
        };
        for (at, seat) in seats(action.model.as_ref()).enumerate() {
            findings.extend(fixed_sampling(
                id,
                seat.clone(),
                action.temperature.as_ref(),
            ));
            findings.extend(adaptive_budget(id, seat.clone(), action));
            if at == 0 {
                findings.extend(budget_over_cap(wf, id, action));
            }
            findings.extend(seat_laws((wf, &task.value), seat, action));
        }
    }
    findings
}

/// The budget-vs-cap law, seat-independent: both fields are literal u32s by the time the parse
/// admits them.
fn budget_over_cap(wf: &RawWorkflow, id: &str, action: &RawInferAction) -> Option<ThinkingFinding> {
    let thinking = action.thinking.as_ref().filter(|t| t.value.enabled)?;
    let (budget, max) = (thinking.value.budget_tokens?, action.max_tokens.as_ref()?);
    (budget >= max.value).then(|| {
        ThinkingFinding::new(
            id.to_owned(),
            seat_label(wf, action),
            format!(
                "`thinking.budget_tokens` ({budget}) on `{id}` must stay UNDER \
                 `max_tokens` ({}) — the reasoning share lives inside the cap, so a \
                 budget ≥ the cap leaves no room for the answer and the provider \
                 refuses the call at run",
                max.value
            ),
        )
    })
}

/// The laws of one statically known `seat` over an `infer:` task: thinking asked of a seat the
/// catalog records as unable to reason, and a seat that reasons, by its rule or by the switch the
/// task sends it, under a cap too small for its think, unless the task turns that reasoning off by
/// a switch its route is sent.
fn seat_laws(
    (wf, task): (&RawWorkflow, &RawTask),
    seat: Option<String>,
    action: &RawInferAction,
) -> Vec<ThinkingFinding> {
    let id = task.id.value.as_str();
    let mut findings = Vec::new();
    let Some(judged) = seat else {
        return findings;
    };
    let Some((provider, name)) = judged.split_once('/') else {
        return findings;
    };
    if !catalog_knows(provider, name, &judged) {
        return findings;
    }
    let asked = action.thinking.as_ref().is_some_and(|t| t.value.enabled);
    if asked && refused_as_dead(provider, name, &judged) {
        findings.push(ThinkingFinding::new(
            id.to_owned(),
            judged.clone(),
            format!(
                "`thinking: {{ enabled: true }}` on `{id}` seats `{judged}` — the \
                 catalog knows this model cannot reason, so the declaration is dead \
                 at the wire (the budget is dropped or the call refused); remove \
                 `thinking:` or seat a reasoning-capable model"
            ),
        ));
    }
    // B21 / issue 1305: a catalog-known reasoning seat (Gemini 2.5 Flash thinks by default)
    // under a tiny cap is NIKA-INFER-004 at run — catch it here, so `nika explain
    // NIKA-INFER-004`'s « check catches this » closer is true.
    let reasons = nika_catalog::model_capabilities(provider, name).reasoning
        && !floor_is_a_hint(provider, name);
    let switched_on = asked && nika_catalog::carries_thinking_switch(provider, name, true);
    if let Some(max) = action.max_tokens.as_ref()
        && max.value < MIN_REASONING_MAX_TOKENS
        && (reasons || switched_on)
        && !switched_off(wf, task, action, (provider, name))
    {
        findings.push(ThinkingFinding::new(
            id.to_owned(),
            judged.clone(),
            format!(
                "`max_tokens` ({}) on `{id}` is too small for reasoning seat \
                 `{judged}` — the thinking trace eats the cap and the visible \
                 answer is blank (NIKA-INFER-004 at run). Raise `max_tokens` \
                 to at least {MIN_REASONING_MAX_TOKENS} (or seat a no-think variant)",
                max.value
            ),
        ));
    }
    findings
}

/// Whether `thinking: { enabled: true }` on this seat is refused as dead at the wire: a seat the
/// catalog knows and records as unable to reason. The hint on what is not sent leaves it to that
/// finding.
fn refused_as_dead(provider: &str, name: &str, judged: &str) -> bool {
    catalog_knows(provider, name, judged) && cannot_reason(provider, name)
}

/// Whether a cap under [`MIN_REASONING_MAX_TOKENS`] is hinted, never refused, on this seat:
/// Gemini 3 on Google's API. The catalog recorded its reasoning after files had been written for
/// it (#2602), and those files keep passing.
fn floor_is_a_hint(provider: &str, name: &str) -> bool {
    name.starts_with("gemini-3")
        && nika_catalog::find_provider(provider).is_some_and(|row| row.id == "gemini")
}

/// The advisory sibling of the floor: a catalog-known reasoning seat
/// (the envelope's · the task's · a templated seat through its declared
/// default · a `nika check --model` override, which is swapped into the
/// envelope before this runs) under a cap that is legal but tight
/// ([`MIN_REASONING_MAX_TOKENS`] ≤ cap < [`REASONING_COMFORT_MAX_TOKENS`],
/// and every cap under it on Gemini 3, which the floor does not refuse).
/// Never a refusal — `is_clean` ignores it; the run may well answer at
/// 1200. It names the seat, the cap and the fix (`max_tokens: 4096` or a
/// no-think variant) so the author is not told by NIKA-INFER-002 after a
/// paid call.
///
/// Silent when the author bounded the think (`thinking.budget_tokens`
/// under the cap — the budget-vs-cap law judges that pair) or switched
/// it off (`thinking: { enabled: false }`), each only where the route is
/// sent it or the model reasons only when asked (#2587 · a line that is
/// not sent quiets nothing), when the cap is already under the floor (the
/// refusal owns that), and on every seat the catalog does not positively
/// know (the mock · an unheard-of model · a templated seat with no
/// literal default).
#[must_use]
pub fn reasoning_cap_hints(wf: &RawWorkflow) -> Vec<ThinkingFinding> {
    let mut hints = Vec::new();
    for task in &wf.tasks {
        let RawAction::Infer(action) = &task.value.action else {
            continue;
        };
        let id = task.value.id.value.as_str();
        let Some(max) = action.max_tokens.as_ref() else {
            continue;
        };
        if max.value >= REASONING_COMFORT_MAX_TOKENS {
            continue;
        }
        let Some(judged) = judged_seat(wf, action) else {
            continue;
        };
        let Some((provider, name)) = judged.split_once('/') else {
            continue;
        };
        if (max.value < MIN_REASONING_MAX_TOKENS && !floor_is_a_hint(provider, name))
            || !catalog_knows(provider, name, &judged)
            || !nika_catalog::model_capabilities(provider, name).reasoning
            || think_is_addressed(wf, &task.value, action, (provider, name))
        {
            continue;
        }
        hints.push(ThinkingFinding::new(
            id.to_owned(),
            judged.clone(),
            format!(
                "`max_tokens` ({}) on `{id}` is a tight cap for reasoning seat `{judged}` — \
                 the thinking trace is billed inside the cap, so a long think truncates the \
                 visible answer (a `schema:` task then fails NIKA-INFER-002, a plain one is \
                 cut or blank, NIKA-INFER-004); set `max_tokens: {REASONING_COMFORT_MAX_TOKENS}` \
                 (the cap `nika compile` emits for this seat) or seat a no-think variant",
                max.value
            ),
        ));
    }
    hints
}

/// Whether the author addressed the think of `provider`/`name` with something its route is sent:
/// a declared budget (the pair law judges it), or an off switch, which also holds on a model that
/// reasons only when asked and on a typed answer whose route is sent a budget of 0.
fn think_is_addressed(
    wf: &RawWorkflow,
    task: &RawTask,
    action: &RawInferAction,
    seat: (&str, &str),
) -> bool {
    let Some(thinking) = action.thinking.as_ref().map(|t| &t.value) else {
        return false;
    };
    if thinking.enabled {
        return thinking.budget_tokens.is_some() && nika_catalog::carries_thinking_budget(seat.0);
    }
    switched_off(wf, task, action, seat)
        || off_by_default(seat.0, seat.1)
        || typed_answer_budget(task, action, seat) == Some(0)
}

/// The statically known seat a thinking law judges, if any.
fn judged_seat(wf: &RawWorkflow, action: &RawInferAction) -> Option<String> {
    judged_model(wf, action.model.as_ref())
}

/// The statically known seat of a task naming `model` (else the envelope default), if any.
fn judged_model(wf: &RawWorkflow, model: Option<&Spanned<String>>) -> Option<String> {
    let seat = model.or(wf.model.as_ref())?;
    if seat.value.contains("${{") {
        crate::static_literal_of(wf, &seat.value).and_then(|v| v.as_str().map(str::to_owned))
    } else {
        Some(seat.value.clone())
    }
}

/// The one temperature a model that fixes its sampling accepts: its default.
const DEFAULT_TEMPERATURE: f64 = 1.0;

/// The fixed-sampling law: a task's `temperature:` other than the default on a catalog-known
/// seat whose provider refuses it ([`nika_catalog::refuses_sampling`]: the Claude 5 models on
/// Anthropic's API and the `openai` reasoning models on their provider's answer HTTP 400). The
/// declared value is never dropped: the check names it.
fn fixed_sampling(
    id: &str,
    seat: Option<String>,
    temperature: Option<&Spanned<f64>>,
) -> Option<ThinkingFinding> {
    let temperature = temperature?.value;
    if (temperature - DEFAULT_TEMPERATURE).abs() < f64::EPSILON {
        return None;
    }
    let judged = seat?;
    let (provider, name) = judged.split_once('/')?;
    if !catalog_knows(provider, name, &judged) || !nika_catalog::refuses_sampling(provider, name) {
        return None;
    }
    Some(ThinkingFinding::new(
        id.to_owned(),
        judged.clone(),
        format!(
            "`temperature: {temperature}` on `{id}` seats `{judged}`, which fixes its sampling: \
             its provider refuses any temperature but the default (1) with HTTP 400 at run. \
             Remove `temperature:` and steer the answer in the prompt, or seat a model that \
             takes a temperature"
        ),
    ))
}

/// The adaptive-thinking law: a `thinking.budget_tokens` on a catalog-known seat whose
/// provider refuses a budget ([`nika_catalog::refuses_thinking_budget`]: the Claude 5 models on
/// Anthropic's API think adaptively and answer HTTP 400 to `thinking.type: enabled`).
fn adaptive_budget(
    id: &str,
    seat: Option<String>,
    action: &RawInferAction,
) -> Option<ThinkingFinding> {
    let thinking = action.thinking.as_ref().filter(|t| t.value.enabled)?;
    let budget = thinking.value.budget_tokens?;
    let judged = seat?;
    let (provider, name) = judged.split_once('/')?;
    if !catalog_knows(provider, name, &judged)
        || !nika_catalog::refuses_thinking_budget(provider, name)
    {
        return None;
    }
    Some(ThinkingFinding::new(
        id.to_owned(),
        judged.clone(),
        format!(
            "`thinking.budget_tokens: {budget}` on `{id}` seats `{judged}`, which thinks \
             adaptively: its provider refuses a thinking budget with HTTP 400 at run. Remove \
             the `thinking:` block, which this model is sent no other part of, and set \
             `run.reasoning.effort` to steer how much it thinks"
        ),
    ))
}

/// The catalog POSITIVELY knows this exact seat: a provider row (the
/// binary's own teaching — nicknames + wire ids) or an EXACT pricing
/// pattern. See the module doc for why fuzzy matches never count.
/// Shared by the thinking laws, the capacity laws and the hints: a
/// seat the catalog never heard of gets NO claim from any of them.
/// The mock, under any letter case as the run reads it
/// ([`nika_catalog::is_mock_model`]), is no seat here: its fixture row
/// lists `echo` and claims every capability, reasoning included.
#[must_use]
pub fn catalog_knows(provider: &str, name: &str, judged: &str) -> bool {
    if nika_catalog::is_mock_model(judged) {
        return false;
    }
    let row_knows = nika_catalog::find_provider(provider)
        .is_some_and(|row| row.models.iter().any(|m| m.id == name || m.model == name));
    row_knows
        || nika_catalog::all_pricing().iter().any(|p| {
            p.provider.eq_ignore_ascii_case(provider)
                && (p.model_pattern == name || p.model_pattern == judged)
        })
}

/// The seat label a thinking finding prints — the task's `model:` or the
/// envelope default, `-` when neither reaches the task.
fn seat_label(wf: &RawWorkflow, action: &RawInferAction) -> String {
    action
        .model
        .as_ref()
        .or(wf.model.as_ref())
        .map_or_else(|| "-".to_owned(), |s| s.value.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use nika_schema::parser::{ParseMode, parse};
    use nika_schema::source::FileId;

    fn findings_of(yaml: &str) -> Vec<ThinkingFinding> {
        let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
        thinking_findings(&wf)
    }

    fn infer_wf(model: &str, max_tokens: &str, thinking: &str) -> String {
        format!(
            "nika: w\ntasks:\n  t:\n    infer:\n      prompt: hi\n      model: {model}\n      \
             max_tokens: {max_tokens}\n      thinking: {thinking}\n"
        )
    }

    /// The budget-vs-cap law: the parse typed both fields as u32 and
    /// stopped there; the dispatch copies the budget verbatim, so a
    /// budget ≥ the cap audited green and the provider refused the call
    /// at run. The finding fires at check, before a token is spent.
    #[test]
    fn a_budget_at_or_over_the_cap_is_a_finding() {
        for (budget, max) in [("100", "100"), ("101", "100")] {
            let f = findings_of(&infer_wf(
                "mock/echo",
                max,
                &format!("{{ enabled: true, budget_tokens: {budget} }}"),
            ));
            assert_eq!(f.len(), 1, "budget {budget} vs cap {max}: {f:?}");
            assert_eq!(f[0].task, "t", "{f:?}");
            assert!(
                f[0].why.contains("budget_tokens") && f[0].why.contains("max_tokens"),
                "the finding names both fields: {}",
                f[0].why
            );
        }

        // Control pair: a budget UNDER the cap makes no finding (a
        // compare that always fires is the same defect, mirrored).
        let ok = findings_of(&infer_wf(
            "mock/echo",
            "100",
            "{ enabled: true, budget_tokens: 50 }",
        ));
        assert!(ok.is_empty(), "the legal twin stays clean: {ok:?}");
    }

    /// The compare needs BOTH literals: a budget without a declared cap
    /// (the provider default governs) and a cap without a budget (the
    /// provider's own thinking bound governs) make no claim.
    #[test]
    fn the_compare_needs_both_sides() {
        let no_cap = findings_of(
            "nika: w\ntasks:\n  t:\n    infer:\n      prompt: hi\n      model: mock/echo\n      \
             thinking: { enabled: true, budget_tokens: 5000 }\n",
        );
        assert!(no_cap.is_empty(), "no declared cap, no compare: {no_cap:?}");
        let no_budget = findings_of(&infer_wf("mock/echo", "100", "{ enabled: true }"));
        assert!(
            no_budget.is_empty(),
            "no declared budget, no compare: {no_budget:?}"
        );
        let disabled = findings_of(&infer_wf(
            "mock/echo",
            "100",
            "{ enabled: false, budget_tokens: 100 }",
        ));
        assert!(
            disabled.is_empty(),
            "enabled: false declares no thinking: {disabled:?}"
        );
    }

    /// The reasoning-seat law: `enabled: true` on a model the catalog
    /// RECORDS as unable to reason (gpt-4o-mini, by its vendor's own word) is
    /// a dead declaration — refused at check.
    #[test]
    fn thinking_on_a_known_non_reasoning_seat_is_a_finding() {
        let f = findings_of(&infer_wf(
            "\"openai/gpt-4o-mini\"",
            "500",
            "{ enabled: true, budget_tokens: 100 }",
        ));
        assert_eq!(f.len(), 1, "a dead declaration is a finding: {f:?}");
        assert_eq!(f[0].model, "openai/gpt-4o-mini", "{f:?}");
        assert!(f[0].why.contains("reason"), "{}", f[0].why);

        // Controls — every neighbor the refusal must NOT eat:
        // a reasoning seat (o3) · a seat the catalog does not carry
        // (the catalog_warning lane's advisory, never this refusal) · a
        // templated seat with no literal default (the run judges it).
        for yaml in [
            infer_wf(
                "\"openai/o3\"",
                "500",
                "{ enabled: true, budget_tokens: 100 }",
            ),
            infer_wf(
                "\"mock/echo\"",
                "500",
                "{ enabled: true, budget_tokens: 100 }",
            ),
            "nika: w\ninputs:\n  seat: { type: string, required: true }\ntasks:\n  t:\n    \
             infer:\n      prompt: hi\n      model: \"${{ inputs.seat }}\"\n      \
             max_tokens: 500\n      thinking: { enabled: true, budget_tokens: 100 }\n"
                .to_owned(),
        ] {
            let f = findings_of(&yaml);
            assert!(f.is_empty(), "no refusal here: {f:?}\n{yaml}");
        }
    }

    /// A templated seat is judged THROUGH its declared default — the
    /// via-default law applied to the reasoning fact: a
    /// `${{ const.seat }}` whose default cannot reason is the same dead
    /// declaration, named as the default that was judged.
    #[test]
    fn a_templated_seat_is_judged_through_its_declared_default() {
        let f = findings_of(
            "nika: w\nconst:\n  seat: \"openai/gpt-4o-mini\"\ntasks:\n  t:\n    infer:\n      \
             prompt: hi\n      model: \"${{ const.seat }}\"\n      max_tokens: 500\n      \
             thinking: { enabled: true, budget_tokens: 100 }\n",
        );
        assert_eq!(f.len(), 1, "the declared default is judged: {f:?}");
        assert_eq!(f[0].model, "openai/gpt-4o-mini", "{f:?}");
    }

    /// `agent:` carries no `thinking:` field and `exec`/`invoke` no seat
    /// law — the judgment is infer-scoped by construction.
    #[test]
    fn non_infer_tasks_make_no_thinking_claim() {
        let f = findings_of("nika: w\ntasks:\n  t:\n    exec: { command: [\"echo\", \"ok\"] }\n");
        assert!(f.is_empty(), "{f:?}");
    }

    /// B21 / B30 / issue 1305: Gemini 2.5 Flash thinks by default. A
    /// 16-token cap is check-green today on 5c5bd1ab5 and dies
    /// NIKA-INFER-004 at run. The finding must fire WITHOUT a
    /// `thinking:` block — Flash does not wait to be asked.
    #[test]
    fn gemini_flash_max_tokens_16_is_a_finding() {
        let f = findings_of(
            "nika: w\nmodel: gemini/gemini-2.5-flash\ntasks:\n  t:\n    infer:\n      \
             prompt: hi\n      max_tokens: 16\n",
        );
        assert_eq!(f.len(), 1, "tiny cap on a thinking seat: {f:?}");
        assert_eq!(f[0].task, "t", "{f:?}");
        assert_eq!(f[0].model, "gemini/gemini-2.5-flash", "{f:?}");
        assert!(
            f[0].why.contains("max_tokens")
                && f[0].why.contains("NIKA-INFER-004")
                && f[0].why.contains(&MIN_REASONING_MAX_TOKENS.to_string()),
            "the finding names the cap, the run code, and the floor: {}",
            f[0].why
        );
    }

    /// The measured repair: 256 on the same seat is the legal twin.
    #[test]
    fn gemini_flash_max_tokens_256_stays_clean() {
        let f = findings_of(
            "nika: w\nmodel: gemini/gemini-2.5-flash\ntasks:\n  t:\n    infer:\n      \
             prompt: hi\n      max_tokens: 256\n",
        );
        assert!(f.is_empty(), "256 is the measured repair: {f:?}");
    }

    fn cap_hints_of(yaml: &str) -> Vec<ThinkingFinding> {
        let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
        reasoning_cap_hints(&wf)
    }

    /// The product matrix's own shape (2026-09-21): the composer's
    /// language step at `max_tokens: 1200` under `model: openai/gpt-5-mini`
    /// on the ENVELOPE — `nika check` 0.120.3 said `0 hints · capacity
    /// fit ✔`, the run died NIKA-INFER-002. The hint names the seat, the
    /// cap, the run codes and both fixes.
    #[test]
    fn a_tight_cap_on_an_envelope_reasoning_seat_is_a_hint() {
        let h = cap_hints_of(
            "nika: w\nmodel: openai/gpt-5-mini\ntasks:\n  draft:\n    infer:\n      \
             prompt: hi\n      max_tokens: 1200\n",
        );
        assert_eq!(h.len(), 1, "one hint on the one task: {h:?}");
        assert_eq!(h[0].task, "draft");
        assert_eq!(h[0].model, "openai/gpt-5-mini");
        for needle in [
            "1200",
            "openai/gpt-5-mini",
            "NIKA-INFER-002",
            "NIKA-INFER-004",
            "max_tokens: 4096",
            "no-think",
        ] {
            assert!(h[0].why.contains(needle), "names `{needle}`: {}", h[0].why);
        }
        // The hint is advisory: the floor's refusal must NOT fire here.
        assert!(
            findings_of(
                "nika: w\nmodel: openai/gpt-5-mini\ntasks:\n  draft:\n    infer:\n      \
                 prompt: hi\n      max_tokens: 1200\n"
            )
            .is_empty(),
            "1200 is legal — a hint, never a finding"
        );
    }

    /// The task's own seat wins over the envelope, both ways: a
    /// reasoning task seat under a non-reasoning envelope hints; a
    /// non-reasoning task seat under a reasoning envelope stays silent.
    #[test]
    fn the_task_seat_wins_over_the_envelope() {
        let task_reasons = cap_hints_of(
            "nika: w\nmodel: openai/gpt-4o-mini\ntasks:\n  t:\n    infer:\n      prompt: hi\n      \
             model: openai/gpt-5-mini\n      max_tokens: 1200\n",
        );
        assert_eq!(task_reasons.len(), 1, "{task_reasons:?}");
        assert_eq!(task_reasons[0].model, "openai/gpt-5-mini");
        let task_does_not = cap_hints_of(
            "nika: w\nmodel: openai/gpt-5-mini\ntasks:\n  t:\n    infer:\n      prompt: hi\n      \
             model: openai/gpt-4o-mini\n      max_tokens: 1200\n",
        );
        assert!(task_does_not.is_empty(), "{task_does_not:?}");
    }

    /// A templated seat is judged through its declared default (the
    /// via-default law the floor already applies).
    #[test]
    fn a_templated_seat_is_hinted_through_its_declared_default() {
        let h = cap_hints_of(
            "nika: w\nconst:\n  seat: \"openai/gpt-5-mini\"\ntasks:\n  t:\n    infer:\n      \
             prompt: hi\n      model: \"${{ const.seat }}\"\n      max_tokens: 1200\n",
        );
        assert_eq!(h.len(), 1, "{h:?}");
        assert_eq!(h[0].model, "openai/gpt-5-mini");
    }

    /// The near-misses the hint must not eat: the compiler's own 4096
    /// (the fix) · a cap under the floor (the refusal owns it) · a
    /// bounded or switched-off think · a non-reasoning seat · the mock ·
    /// a templated seat with no default · no cap at all (the `cost`
    /// hint's domain).
    #[test]
    fn the_hint_stays_silent_on_its_near_misses() {
        for yaml in [
            "nika: w\nmodel: openai/gpt-5-mini\ntasks:\n  t:\n    infer: { prompt: hi, max_tokens: 4096 }\n"
                .to_owned(),
            "nika: w\nmodel: openai/gpt-5-mini\ntasks:\n  t:\n    infer: { prompt: hi, max_tokens: 200 }\n"
                .to_owned(),
            infer_wf(
                "\"gemini/gemini-2.5-flash\"",
                "1200",
                "{ enabled: true, budget_tokens: 800 }",
            ),
            infer_wf("\"gemini/gemini-2.5-flash\"", "1200", "{ enabled: false }"),
            infer_wf("\"deepseek/deepseek-flash\"", "1200", "{ enabled: false }"),
            infer_wf("\"openai/gpt-4o-mini\"", "1200", "{ enabled: false }"),
            "nika: w\nmodel: mock/echo\ntasks:\n  t:\n    infer: { prompt: hi, max_tokens: 1200 }\n"
                .to_owned(),
            "nika: w\nmodel: Mock/echo\ntasks:\n  t:\n    infer: { prompt: hi, max_tokens: 1200 }\n"
                .to_owned(),
            "nika: w\ninputs:\n  seat: { type: string, required: true }\ntasks:\n  t:\n    \
             infer:\n      prompt: hi\n      model: \"${{ inputs.seat }}\"\n      \
             max_tokens: 1200\n"
                .to_owned(),
            "nika: w\nmodel: openai/gpt-5-mini\ntasks:\n  t:\n    infer: { prompt: hi }\n"
                .to_owned(),
        ] {
            let h = cap_hints_of(&yaml);
            assert!(h.is_empty(), "no hint here: {h:?}\n{yaml}");
        }
    }

    /// #2587 · the hint trusted a `thinking:` line on a route that is sent none of it: the
    /// `openai` route is sent neither the switch nor a budget, so the reasoning runs inside the
    /// cap whatever the line says, and the tight cap is hinted as if the line were absent.
    #[test]
    fn a_thinking_line_the_route_is_not_sent_does_not_quiet_the_cap() {
        for block in [
            "{ enabled: false }",
            "{ enabled: true, budget_tokens: 800 }",
        ] {
            let h = cap_hints_of(&infer_wf("\"openai/gpt-6.1-terra\"", "1200", block));
            assert_eq!(h.len(), 1, "{block}: {h:?}");
            assert_eq!(h[0].model, "openai/gpt-6.1-terra");
        }
    }

    /// A Claude 4 model reasons only when a budget asks: `enabled: false` is already true there,
    /// sent or not, and quiets the hint, where `enabled: true` leaves it.
    #[test]
    fn an_off_line_on_a_model_that_reasons_only_when_asked_quiets_the_cap() {
        let seat = "anthropic/claude-sonnet-4-5-20250929";
        let off = cap_hints_of(&infer_wf(seat, "1200", "{ enabled: false }"));
        assert!(off.is_empty(), "{off:?}");
        let on = cap_hints_of(&infer_wf(seat, "1200", "{ enabled: true }"));
        assert_eq!(on.len(), 1, "{on:?}");
    }

    /// A typed answer under a cap on Gemini 2.5 Flash-Lite is sent a budget of 0: `enabled: false`
    /// quiets the hint there, and not on the same task with a plain answer, which is sent nothing.
    #[test]
    fn an_off_line_on_a_typed_answer_sent_a_zero_budget_quiets_the_cap() {
        let plain = infer_wf("gemini/gemini-2.5-flash-lite", "1200", "{ enabled: false }");
        assert_eq!(cap_hints_of(&plain).len(), 1, "{plain}");
        let typed = format!("{plain}      schema: {{ type: object }}\n");
        let hints = cap_hints_of(&typed);
        assert!(hints.is_empty(), "{hints:?}");
    }

    /// An explicit effort outranks the off switch, so the reasoning still runs inside the cap and
    /// the floor holds.
    #[test]
    fn an_effort_beside_the_off_switch_keeps_the_floor() {
        let off = infer_wf("deepseek/deepseek-flash", "64", "{ enabled: false }");
        assert!(findings_of(&off).is_empty(), "the switch alone lifts it");
        let effort = off.replacen("tasks:", "run:\n  reasoning: { effort: low }\ntasks:", 1);
        let refused = findings_of(&effort);
        assert!(
            refused.iter().any(|f| f.why.contains("NIKA-INFER-004")),
            "{refused:?}"
        );
    }

    /// `DeepSeek` is sent the on switch on every model, so asking one to think is not dead at the
    /// wire, by a nickname or an older name either. It then thinks inside the cap: the floor holds
    /// where the refusal did. A route that is not sent the switch keeps the refusal.
    #[test]
    fn asking_a_deepseek_model_to_think_is_never_refused_as_dead() {
        for name in ["deepseek-flash", "flash", "chat", "deepseek-chat"] {
            let seat = format!("deepseek/{name}");
            let f = findings_of(&infer_wf(&seat, "8000", "{ enabled: true }"));
            assert!(f.is_empty(), "{seat}: {f:?}");
            let tiny = findings_of(&infer_wf(&seat, "64", "{ enabled: true }"));
            assert_eq!(tiny.len(), 1, "{seat}: {tiny:?}");
            assert!(tiny[0].why.contains("NIKA-INFER-004"), "{}", tiny[0].why);
        }
        let dead = findings_of(&infer_wf("openai/gpt-4o-mini", "8000", "{ enabled: true }"));
        assert_eq!(dead.len(), 1, "{dead:?}");
        assert!(dead[0].why.contains("dead"), "{}", dead[0].why);
    }

    /// The Gemini 3 models that think by default on Google's API.
    const GEMINI_3: [&str; 6] = [
        "gemini-3.8-flash",
        "gemini-3.6-flash",
        "gemini-3.5-flash-lite",
        "gemini-3.1-pro-preview",
        "gemini-3.1-flash-lite",
        "gemini-3-flash-preview",
    ];

    /// Issue 2602 · `nika check` 0.129.0 refused `enabled: true` on these six models, at 50 tokens
    /// as at 2000, and passed every other line below. Nothing is refused now, whatever the block
    /// and the cap: a small cap is hinted at most, with the cap that leaves room.
    #[test]
    fn a_gemini_3_model_is_never_refused_for_its_reasoning() {
        for name in GEMINI_3 {
            let seat = format!("gemini/{name}");
            for cap in ["50", "2000"] {
                let asked = infer_wf(&seat, cap, "{ enabled: true }");
                let absent = asked.replace("      thinking: { enabled: true }\n", "");
                assert!(!absent.contains("thinking"), "{absent}");
                for yaml in [asked, infer_wf(&seat, cap, "{ enabled: false }"), absent] {
                    let f = findings_of(&yaml);
                    assert!(f.is_empty(), "a refusal: {f:?}\n{yaml}");
                    let h = cap_hints_of(&yaml);
                    assert_eq!(h.len(), 1, "{h:?}\n{yaml}");
                    assert!(h[0].why.contains("max_tokens: 4096"), "{}", h[0].why);
                }
            }
            let roomy = infer_wf(&seat, "4096", "{ enabled: true }");
            assert!(cap_hints_of(&roomy).is_empty(), "{seat}");
        }
    }

    /// The floor keeps the seats it refused before: only Gemini 3 has the hint in its place.
    #[test]
    fn the_floor_still_refuses_every_other_reasoning_seat() {
        for seat in [
            "gemini/gemini-2.5-flash",
            "gemini/gemini-2.5-pro",
            "gemini/gemini-4-carbon",
            "openai/gpt-5-mini",
            "deepseek/deepseek-flash",
        ] {
            let yaml = format!(
                "nika: w\nmodel: {seat}\ntasks:\n  t:\n    infer: {{ prompt: hi, max_tokens: 50 }}\n"
            );
            let f = findings_of(&yaml);
            assert_eq!(f.len(), 1, "{seat}: {f:?}");
            assert!(f[0].why.contains("NIKA-INFER-004"), "{}", f[0].why);
            assert!(
                cap_hints_of(&yaml).is_empty(),
                "the refusal owns it: {seat}"
            );
        }
    }

    /// Every model the catalog lists, by its wire id and its nickname, asked to think: refused only
    /// where its rule records that it cannot reason. A model with nothing recorded is told what
    /// its route is not sent and runs, at a small cap too.
    #[test]
    fn only_a_model_recorded_as_unable_to_reason_is_refused_for_it() {
        let rows = (nika_catalog::all_providers().iter())
            .flat_map(|row| row.models.iter().map(move |m| (row.id, m)))
            .flat_map(|(provider, m)| [(provider, m.id), (provider, m.model)]);
        let (mut dead, mut unrecorded) = (0, 0);
        for (provider, name) in rows {
            let seat = format!("{provider}/{name}");
            let facts = nika_catalog::model_capabilities(provider, name);
            let switched = nika_catalog::carries_thinking_switch(provider, name, true);
            let judged = |cap: &str| {
                findings_of(&infer_wf(&format!("\"{seat}\""), cap, "{ enabled: true }"))
            };
            let f = judged("8000");
            if cannot_reason(provider, name) && catalog_knows(provider, name, &seat) {
                assert_eq!(f.len(), 1, "{seat}: {f:?}");
                assert!(f[0].why.contains("cannot reason"), "{}", f[0].why);
                dead += 1;
                continue;
            }
            assert!(f.is_empty(), "{seat}: {f:?}");
            if !facts.reasoning && !switched {
                let tiny = judged("50");
                assert!(tiny.is_empty(), "{seat}: {tiny:?}");
                unrecorded += 1;
            }
        }
        assert!(dead >= 1 && unrecorded > 20, "{dead} · {unrecorded}");
    }

    /// The floor is for a think inside the cap: a seat whose reasoning the task turns off, on a
    /// route that carries the switch, answers under a small cap.
    #[test]
    fn a_seat_the_task_switches_off_may_have_a_small_cap() {
        for model in ["deepseek/deepseek-flash", "gemini/gemini-2.5-flash"] {
            let off = findings_of(&infer_wf(model, "64", "{ enabled: false }"));
            assert!(off.is_empty(), "{model}: {off:?}");
            let on = findings_of(&infer_wf(model, "64", "{ enabled: true }"));
            assert!(
                on.iter().any(|f| f.why.contains("NIKA-INFER-004")),
                "{model}: {on:?}"
            );
        }
        let unsent = findings_of(&infer_wf(
            "openai/gpt-6.1-terra",
            "64",
            "{ enabled: false }",
        ));
        assert!(
            unsent.iter().any(|f| f.why.contains("NIKA-INFER-004")),
            "no switch is sent on this route: {unsent:?}"
        );
    }

    /// Neighbours the floor must not eat: a non-reasoning catalog seat,
    /// a mock rehearsal, a templated seat with no default.
    #[test]
    fn tiny_cap_on_a_non_reasoning_seat_is_not_this_finding() {
        for yaml in [
            infer_wf("\"openai/gpt-4o-mini\"", "16", "{ enabled: false }"),
            infer_wf("mock/echo", "16", "{ enabled: false }"),
            "nika: w\nmodel: mock/echo\ntasks:\n  t:\n    infer: { prompt: hi, max_tokens: 16 }\n"
                .to_owned(),
            "nika: w\nmodel: Mock/echo\ntasks:\n  t:\n    infer: { prompt: hi, max_tokens: 16 }\n"
                .to_owned(),
            "nika: w\ninputs:\n  seat: { type: string, required: true }\ntasks:\n  t:\n    \
             infer:\n      prompt: hi\n      model: \"${{ inputs.seat }}\"\n      \
             max_tokens: 16\n"
                .to_owned(),
        ] {
            let f = findings_of(&yaml);
            assert!(
                f.iter().all(|x| !x.why.contains("NIKA-INFER-004")),
                "no tiny-cap refusal here: {f:?}\n{yaml}"
            );
        }
    }

    /// Measured on 0.123.2 · the `openai` reasoning seats fix their sampling on their
    /// provider's API: `temperature: 0` on GPT-5 mini or o3 checked clean and the provider
    /// answered HTTP 400 at run. The default temperature and a model that takes a temperature
    /// stay clean.
    #[test]
    fn an_openai_reasoning_seat_refuses_a_temperature_at_check() {
        let temp = |model: &str, value: &str| {
            findings_of(&format!(
                "nika: w\ntasks:\n  t:\n    infer:\n      prompt: hi\n      model: {model}\n      \
                 temperature: {value}\n"
            ))
        };
        for model in ["openai/gpt-5-mini", "openai/o3"] {
            let f = temp(model, "0");
            assert_eq!(f.len(), 1, "{model}: {f:?}");
            assert_eq!((f[0].task.as_str(), f[0].model.as_str()), ("t", model));
            assert!(
                f[0].why.contains("`temperature: 0`")
                    && f[0].why.contains(&format!("seats `{model}`"))
                    && f[0].why.contains("fixes its sampling")
                    && f[0].why.contains("HTTP 400"),
                "{}",
                f[0].why
            );
            assert!(
                temp(model, "1").is_empty(),
                "{model}: the default is accepted"
            );
        }
        assert!(
            temp("openai/gpt-4o", "0").is_empty(),
            "gpt-4o takes a temperature"
        );
    }

    /// The Claude 5 models fix their sampling and think adaptively on Anthropic's API: a
    /// temperature other than the default (on `infer:` or `agent:`) and a thinking budget are
    /// findings naming the rule and the repair, under the wire id, a nickname or the alias.
    /// The default temperature, a thinking block without a budget, an earlier Claude model
    /// and another dialect's model stay clean.
    #[test]
    fn a_claude_5_seat_refuses_a_temperature_and_a_thinking_budget_at_check() {
        let temp = |model: &str, value: &str| {
            findings_of(&format!(
                "nika: w\ntasks:\n  t:\n    infer:\n      prompt: hi\n      model: {model}\n      \
                 temperature: {value}\n"
            ))
        };
        for model in [
            "anthropic/claude-sonnet-5-5",
            "anthropic/sonnet",
            "claude/claude-opus-5-5",
            "anthropic/claude-haiku-5-5",
            "anthropic/claude-fable-5-2",
            "anthropic/claude-fable-5-1",
        ] {
            let f = temp(model, "0.2");
            assert_eq!(f.len(), 1, "{model}: {f:?}");
            assert_eq!((f[0].task.as_str(), f[0].model.as_str()), ("t", model));
            assert!(
                f[0].why.contains("`temperature: 0.2`")
                    && f[0].why.contains("fixes its sampling")
                    && f[0].why.contains("HTTP 400")
                    && f[0].why.contains("Remove `temperature:`"),
                "{}",
                f[0].why
            );
            assert!(
                temp(model, "1").is_empty(),
                "{model}: the default is accepted"
            );
        }
        for model in ["anthropic/claude-sonnet-4-6", "deepseek/deepseek-v4-pro"] {
            assert!(temp(model, "0.2").is_empty(), "{model}");
        }
        let agent = findings_of(
            "nika: w\nmodel: anthropic/claude-sonnet-5-5\ntasks:\n  a:\n    agent:\n      \
             prompt: hi\n      temperature: 0.3\n",
        );
        assert_eq!(agent.len(), 1, "{agent:?}");
        assert_eq!(agent[0].task, "a");
        assert!(
            agent[0].why.contains("fixes its sampling"),
            "{}",
            agent[0].why
        );
        let budget = findings_of(&infer_wf(
            "anthropic/claude-sonnet-5-5",
            "16000",
            "{ enabled: true, budget_tokens: 4000 }",
        ));
        assert_eq!(budget.len(), 1, "{budget:?}");
        assert!(
            budget[0].why.contains("`thinking.budget_tokens: 4000`")
                && budget[0].why.contains("thinks adaptively")
                && budget[0].why.contains("HTTP 400")
                && budget[0].why.contains("Remove the `thinking:` block")
                && budget[0].why.contains("run.reasoning.effort"),
            "{}",
            budget[0].why
        );
        assert!(
            !budget[0].why.contains("enabled: true"),
            "a line that is not sent is no repair: {}",
            budget[0].why
        );
        for (model, thinking) in [
            ("anthropic/claude-sonnet-5-5", "{ enabled: true }"),
            (
                "anthropic/claude-sonnet-5-5",
                "{ enabled: false, budget_tokens: 4000 }",
            ),
            (
                "anthropic/claude-sonnet-4-6",
                "{ enabled: true, budget_tokens: 4000 }",
            ),
        ] {
            let f = findings_of(&infer_wf(model, "16000", thinking));
            assert!(f.is_empty(), "{model} {thinking}: {f:?}");
        }
    }

    /// The mock is no known seat under any letter case, as the run reads it, though its fixture
    /// row lists `echo`: no thinking, capacity or hint law judges it as a model.
    #[test]
    fn the_mock_is_no_known_seat_under_any_letter_case() {
        for judged in ["mock/echo", "Mock/echo", "MOCK/Echo"] {
            let (provider, name) = judged.split_once('/').unwrap_or_default();
            assert!(!catalog_knows(provider, name, judged), "{judged}");
        }
        assert!(catalog_knows("openai", "o3", "openai/o3"));
    }

    /// An alternative of a task's `fallback:` list is judged as if it were the selection (spec
    /// 01 §run · Declared alternatives): a temperature its model refuses is a finding naming that
    /// model, on an `infer:` and an `agent:`, while the selection's model takes it.
    #[test]
    fn an_alternative_whose_model_fixes_its_sampling_is_a_finding() {
        let listed = |verb: &str| {
            findings_of(&format!(
                "nika: w\nmodel: anthropic/claude-sonnet-4-6\ntasks:\n  t:\n    {verb}:\n      \
                 prompt: hi\n      temperature: 0.2\n      access:\n        via: anthropic\n        \
                 protocol: api\n        fallback:\n          - {{ via: openrouter, protocol: api, \
                 model: anthropic/claude-sonnet-5-5 }}\n"
            ))
        };
        for verb in ["infer", "agent"] {
            let f = listed(verb);
            assert_eq!(f.len(), 1, "{verb}: {f:?}");
            assert_eq!(
                (f[0].task.as_str(), f[0].model.as_str()),
                ("t", "anthropic/claude-sonnet-5-5"),
                "{verb}"
            );
            assert!(f[0].why.contains("fixes its sampling"), "{}", f[0].why);
        }
    }
}
