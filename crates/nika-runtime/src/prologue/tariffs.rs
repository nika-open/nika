// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `admission_pricing` on the opening frame: the dated prices of the models a run can call, and
//! what identifies the whole table they come from.

use nika_catalog::admission::InferenceTariff;
use nika_schema::raw::{RawAction, RawInvokeTarget, RawWorkflow};
use serde_json::{Value, json};

/// The `admission_pricing` record of a run of `wf`, as one JSON text: the rows of the models it
/// can call, in the table's order, or every row when [`callable`] cannot name them all.
///
/// `table` identifies the prices in force whatever the rows kept: how many rows this binary
/// holds, and the sha256 of the record with all of them and without `table` (the form journaled
/// up to 0.129.0).
pub(super) fn record(wf: &RawWorkflow, model_override: Option<&str>, seated: bool) -> String {
    let all: Vec<&InferenceTariff> = nika_catalog::admission::tariffs().collect();
    let whole = json!({
        "schema": SCHEMA, "projection": PROJECTION,
        "tariffs": all.iter().map(|t| row(t)).collect::<Vec<_>>(),
    });
    // Canonical bytes: the digest is one per table, whatever order a build keeps object keys in.
    let bytes =
        serde_json_canonicalizer::to_vec(&whole).unwrap_or_else(|_| whole.to_string().into_bytes());
    let models = callable(wf, model_override, seated);
    let kept = all.iter().filter(|t| {
        (models.as_ref())
            .is_none_or(|models| (models.iter()).any(|(provider, wire)| prices(t, provider, wire)))
    });
    json!({
        "schema": SCHEMA, "projection": PROJECTION,
        "tariffs": kept.map(|t| row(t)).collect::<Vec<_>>(),
        "table": { "rows": all.len(), "sha256": nika_event::source_id::sha256_hex(&bytes) },
    })
    .to_string()
}

/// Whether a call that names `wire` can be settled at `t`: the row of that name, or the row of
/// the model the provider answers a retired name with.
fn prices(t: &InferenceTariff, provider: &str, wire: &str) -> bool {
    let answers = || {
        nika_catalog::model_facts(provider, wire)?
            .lifecycle?
            .redirects_to
    };
    t.provider == provider && (t.serves(wire) || answers().is_some_and(|model| t.serves(model)))
}

const SCHEMA: &str = "nika/inference-admission@1.3";
const PROJECTION: &str = "exact-first-party-usd";

/// The provider and wire model of every model a run of `wf` can call: each `infer:` and `agent:`
/// task's own, the operator's `--model` or the file's, and the ones its `fallback:` lists name.
///
/// `None` when one of them is not known as the run opens: a `model:` that renders an expression
/// (whatever gives it its value), a task that names none, a nickname on a run a seat can serve
/// (`seated`: the application decides what it names), a name no provider of this binary
/// answers, or a child workflow, whose file this run has not read.
fn callable<'w>(
    wf: &'w RawWorkflow,
    model_override: Option<&'w str>,
    seated: bool,
) -> Option<Vec<(String, String)>> {
    let default = model_override.or(wf.model.as_ref().map(|m| m.value.as_str()));
    let mut named: Vec<String> = (nika_check::analyzer::alternative_task_models(wf).into_iter())
        .map(|(_, model)| model)
        .collect();
    for task in &wf.tasks {
        let own = match &task.value.action {
            RawAction::Infer(infer) => infer.model.as_ref(),
            RawAction::Agent(agent) => agent.model.as_ref(),
            RawAction::Exec(_) => continue,
            RawAction::Invoke(call) => match call.target {
                RawInvokeTarget::Tool(_) => continue,
                RawInvokeTarget::Workflow(_) => return None,
            },
            _ => return None,
        };
        named.push(own.map(|m| m.value.as_str()).or(default)?.to_owned());
    }
    named.iter().map(|model| wire(model, seated)).collect()
}

/// The provider id and wire model a request for `model` names ([`callable`] says when it cannot
/// be told).
fn wire(model: &str, seated: bool) -> Option<(String, String)> {
    if model.contains("${{") {
        return None;
    }
    let (provider, name) = model.split_once('/')?;
    let provider = nika_providers::canonical_provider(provider);
    // A catalogued model can be listed under its own name, which is no nickname.
    let wire = nika_catalog::nickname_wire(provider, name).unwrap_or(name);
    if !nika_providers::CANONICAL_IDS.contains(&provider) || (seated && wire != name) {
        return None;
    }
    Some((provider.to_owned(), wire.to_owned()))
}

/// One dated observation, with every fact its price rests on.
fn row(t: &InferenceTariff) -> Value {
    json!({
        "provider": t.provider, "billing_provider": t.billing_provider,
        "model": t.model, "endpoints": t.endpoints, "currency": t.currency,
        "output_token_param": t.output_token_param,
        "source": t.source, "as_of": t.as_of,
        "source_sha256": (!t.source_sha256.is_empty()).then_some(t.source_sha256),
        "limits_source": t.limits_source,
        "route_source": t.route_source,
        "limits_sha256": (!t.limits_sha256.is_empty()).then_some(t.limits_sha256),
        "input_nano_per_token": t.price_native(1, 0, 0),
        "output_nano_per_token": t.price_native(0, 1, 0),
        "cached_nano_per_token": t.price_native(1, 0, 1),
        "cache_write_nano_per_token": t.price_native_written(1, 0, 0, 1),
        "served_models": t.served_models,
    })
}

#[cfg(test)]
mod tests;
