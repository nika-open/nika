// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The access stamps a task terminal frame carries — pure projections of
//! the admitted lane (`AccessPlan`) and a seat's typed refusal onto the
//! frame's field list. Moved verbatim from the runtime's task-emission
//! module beside the plan they project (the runtime sat at its 15k
//! prod-LOC wall); the authored requirement and the per-call selection
//! evidence ride the same projection.

use nika_types::resource::Value as FieldValue;

fn s(v: &str) -> FieldValue {
    FieldValue::String(v.to_owned())
}

/// D-2026-08-04-N1 · the access facts — structured provenance for
/// infer/agent terminals (`model` = the resolved provider/name ·
/// `provider` = its prefix · `access` = HOW it was reached · `billing`
/// = the economic lane). Additive fields; the note keeps its historical
/// `infer · <model>` form, now a render, not a carrier — readers of
/// pre-access traces still parse it.
///
/// One Door · wave 1: the admitted LANE stamps the terminal when the
/// run carried a frozen plan — `access` · `billing` · `access_id` are
/// the path that actually served (the plan the prologue recorded),
/// never a provider-prefix guess. The prefix derivation stays the bare
/// embedder's fallback; the `SubscriptionQuota` arm is the planless
/// harness receipt (P3 B7 · `access: harness` · billing `unknown`
/// until an adapter's own surface attests it · never a fake $0).
///
/// A lane resolved under an authored requirement also stamps
/// `access_requirement` (the author's words) and, when the call reported
/// it, `access_selection` (what was requested, sent, read back and
/// attested — `nika/access-selection@1`). Both are absent otherwise.
///
/// A lane a seat served stamps `access_adapter` (`nika/access-adapter@1`):
/// the adapter its session ran on, as it named itself on `initialize`, a
/// member it did not name `null`. Absent when no answer to `initialize`
/// was read, on a lane no seat served, and on a failed task.
pub fn push_access_fields(
    fields: &mut Vec<(&'static str, FieldValue)>,
    model: Option<&str>,
    access: Option<&nika_types::access::AccessPlan>,
    cost_unpriced: Option<nika_types::cost::UnpricedReason>,
) {
    if let Some(lane) = access {
        // The verb's resolved model when it reported one (the API path
        // answers with the responder's name), else the lane's own model
        // (a seat run: the requested model IS what the plan resolved).
        fields.push(("model", s(model.unwrap_or(&lane.model))));
        fields.push(("provider", s(&lane.provider)));
        fields.push(("access", s(lane.chosen.as_str())));
        fields.push(("access_id", s(&lane.access)));
        fields.push(("billing", s(lane.billing.as_str())));
        push_selection_fields(fields, lane);
    } else if let Some(m) = model {
        fields.push(("model", s(m)));
        if let Some((provider, _)) = m.split_once('/') {
            fields.push(("provider", s(provider)));
            let access = crate::profile::access_class_for(provider);
            fields.push(("access", s(access.as_str())));
            fields.push(("billing", s(access.default_billing().as_str())));
        }
    } else if cost_unpriced == Some(nika_types::cost::UnpricedReason::SubscriptionQuota) {
        fields.push(("access", s("harness")));
        fields.push((
            "billing",
            s(nika_types::access::BillingClass::Unknown.as_str()),
        ));
    }
}

/// The authored requirement, the call's selection evidence and the adapter
/// a seat ran on, each as ONE compact JSON text (the `outcome` precedent) —
/// absent when the lane carries none, so a file without
/// `run.access`/`run.reasoning` keeps its frames byte-identical.
fn push_selection_fields(
    fields: &mut Vec<(&'static str, FieldValue)>,
    lane: &nika_types::access::AccessPlan,
) {
    if let Some(requirement) = &lane.requirement {
        fields.push(("access_requirement", s(&requirement.to_json().to_string())));
    }
    if let Some(selection) = &lane.selection {
        fields.push(("access_selection", s(&selection.to_json().to_string())));
    }
    if let Some(adapter) = &lane.adapter {
        fields.push(("access_adapter", s(&adapter.to_json().to_string())));
    }
}

/// The typed refusal of a chosen seat (`access_refused` · ONE compact
/// JSON text, the `outcome` precedent): the seat that failed, its own
/// witness, the next READY path the admission recorded and the one flag
/// that pins it — so a reader of the sealed trace knows what to pin
/// without re-running — and the `class` of the failure when its typed
/// error names one. Absent when no seat refused.
pub fn push_access_refused_field(
    fields: &mut Vec<(&'static str, FieldValue)>,
    refused: Option<&nika_types::access::AccessRefused>,
) {
    if let Some(refused) = refused {
        let mut json = serde_json::json!({
            "seat": refused.seat,
            "witness": refused.witness,
            "next_ready": refused.next_ready,
            "pin": refused.pin,
        });
        if let Some(class) = &refused.class {
            json["class"] = serde_json::json!(class);
        }
        fields.push(("access_refused", s(&json.to_string())));
    }
}

/// The receipt of one route of a `fallback:` list its task left once it dispatched on it (spec 01
/// §run · « Four facts, kept apart »: with a list, kept for each route tried, apart; 17 §Routes
/// tried, whose entries hold no such fact): its place in the list, then the stamps its own
/// attempt carried, as a terminal frame carries them (`model` · `provider` · `access` ·
/// `access_id` · `billing`, the requirement, the selection evidence and the adapter, a seat's
/// typed refusal), the JSON ones as objects. A fact of one route is never read as another's.
#[must_use]
pub fn route_receipt(
    index: usize,
    access: Option<&nika_types::access::AccessPlan>,
    refused: Option<&nika_types::access::AccessRefused>,
) -> serde_json::Value {
    let mut fields = Vec::new();
    push_access_fields(&mut fields, None, access, None);
    push_access_refused_field(&mut fields, refused);
    let mut receipt = serde_json::Map::new();
    receipt.insert("index".to_owned(), serde_json::json!(index));
    for (key, value) in fields {
        let FieldValue::String(text) = value else {
            continue;
        };
        let json = key.starts_with("access_") && key != "access_id";
        let value = (json.then(|| serde_json::from_str(&text).ok()).flatten())
            .unwrap_or(serde_json::Value::String(text));
        receipt.insert(key.to_owned(), value);
    }
    serde_json::Value::Object(receipt)
}

/// The receipts of the routes each `for_each` iteration left once dispatched on them (each
/// iteration's own [`route_receipt`] array, by its index), for the task's own frame: a row of an
/// iteration carries `routes_tried` alone (spec 17 §Per-item evidence), and every receipt here
/// names the `iteration` it belongs to, in input order. One compact JSON array as text, `None`
/// when no iteration left a route.
#[must_use]
pub fn iteration_receipts<'a>(rows: impl IntoIterator<Item = (usize, &'a str)>) -> Option<String> {
    let mut all = Vec::new();
    for (iteration, text) in rows {
        let Ok(serde_json::Value::Array(receipts)) = serde_json::from_str(text) else {
            continue;
        };
        for mut receipt in receipts {
            if let Some(object) = receipt.as_object_mut() {
                object.insert("iteration".to_owned(), serde_json::json!(iteration));
            }
            all.push(receipt);
        }
    }
    (!all.is_empty()).then(|| serde_json::Value::from(all).to_string())
}

/// A `for_each` row carrying the routes of the task's `fallback:` list its iteration reached
/// (spec 17 §Per-item evidence · `routes_tried`, the array the task-level field holds as text):
/// each iteration starts at the first route not known refused, so each row names its own. The
/// receipts of the routes it left ride the task's frame ([`iteration_receipts`]).
#[must_use]
pub fn row_with_routes(mut row: serde_json::Value, routes: Option<&str>) -> serde_json::Value {
    let value = routes.and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok());
    if let (Some(value), Some(object)) = (value, row.as_object_mut()) {
        object.insert("routes_tried".to_owned(), value);
    }
    row
}

#[cfg(test)]
mod tests;
