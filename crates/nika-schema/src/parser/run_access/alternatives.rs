// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `fallback:` as a list — the alternatives that take a selection's place when the route before
//! served nothing (spec 01 §run · Declared alternatives), SHAPE only.
//!
//! - The list holds 1 to 4 alternatives. Each is a closed mapping `{ via, protocol,
//!   service_tier, profile, model, reasoning }` whose every value is a literal: `via:` is
//!   required and never reads an input, `protocol:` is required unless a `profile:` fixes `acp`,
//!   `model:` is a `<provider>/<name>`, `reasoning: { effort }` this route's own native value.
//!   An alternative holds no `fallback:` of its own.
//! - A list needs a `via:` beside it in the same block, and its protocol fixed beside it (a
//!   `protocol:`, or a `profile:`), and every alternative states that same protocol: an
//!   alternative never turns an API call into an agent application's session, nor the reverse.
//! - Two routes of a list are never equal ([`judge_lists`], once the tasks are read: an
//!   omitted model is the task's, an omitted effort none).
//!
//! Each violation is `NIKA-PARSE` · `validation_error`.

use marked_yaml::Node;
use marked_yaml::types::MarkedMappingNode;
use nika_types::access::{
    AccessAlternative, AccessFallback, AccessProtocol, MAX_ALTERNATIVES, ServiceTier,
};
use nika_vocab::keys::ACCESS_ALTERNATIVE_KEYS;

use super::super::Cx;
use super::super::envelope::require_mapping;
use super::{invalid, literal, parse_profile, parse_protocol, parse_tier, reasoning_at, word};
use crate::error::SchemaError;
use crate::raw::{RawAction, RawWorkflow};
use crate::source::Span;
use crate::types::{RunAccess, is_route_id};

/// The alternatives of a list, each with the node the file wrote it as.
pub(in crate::parser) type Listed<'n> = Vec<(AccessAlternative, &'n Node)>;

/// `fallback:` in the access block the file names `at`: the word `none`, or a list (`Some`).
pub(super) fn parse_fallback<'n>(
    cx: &Cx<'_>,
    mapping: &'n MarkedMappingNode,
    at: &str,
) -> Result<(Option<AccessFallback>, Option<Listed<'n>>), SchemaError> {
    let Some(node) = mapping.get_node("fallback") else {
        return Ok((None, None));
    };
    let Some(seq) = node.as_sequence() else {
        return Ok((super::parse_fallback_word(cx, mapping, at)?, None));
    };
    if seq.is_empty() {
        return Err(invalid(
            cx,
            node,
            format!(
                "`{at}.fallback` lists no alternative — write the routes that take this one's \
                 place (`- {{ via: claude-code, protocol: acp }}`), or `fallback: none`, or \
                 remove the key"
            ),
        ));
    }
    if seq.len() > MAX_ALTERNATIVES {
        return Err(invalid(
            cx,
            node,
            format!(
                "`{at}.fallback` lists {} alternatives, and a list holds at most \
                 {MAX_ALTERNATIVES} — keep the routes worth trying, in order",
                seq.len()
            ),
        ));
    }
    let listed = (seq.iter().enumerate())
        .map(|(index, item)| Ok((parse_alternative(cx, item, at, index)?, item)))
        .collect::<Result<Listed<'n>, SchemaError>>()?;
    Ok((None, Some(listed)))
}

/// One alternative, the item at `index` of the list in the block `at`.
fn parse_alternative(
    cx: &Cx<'_>,
    node: &Node,
    at: &str,
    index: usize,
) -> Result<AccessAlternative, SchemaError> {
    let here = format!("{at}.fallback[{index}]");
    let mapping = require_mapping(cx, node, &here)?;
    if let Some(nested) = mapping.get_node("fallback") {
        return Err(invalid(
            cx,
            nested,
            format!(
                "`{here}` holds no `fallback:` of its own — the list is one, in order, written \
                 beside the selection: move this route's alternatives into it"
            ),
        ));
    }
    cx.check_unknown_keys_always(mapping, ACCESS_ALTERNATIVE_KEYS, &format!("`{here}`"))?;
    let via = alternative_via(cx, node, mapping, &here)?;
    let protocol = parse_protocol(cx, mapping, &here)?;
    let profile = parse_profile(cx, mapping, protocol, &here)?;
    if protocol.is_none() && profile.is_none() {
        return Err(invalid(
            cx,
            node,
            format!(
                "`{here}` names `{via}` and not its protocol — every alternative states it \
                 (`protocol: acp` for an agent application, `protocol: api` for an inference \
                 API, or a `profile:`, which selects `acp`), so the kind of route is shown as \
                 written"
            ),
        ));
    }
    let model = match literal(cx, mapping, "model", &here)? {
        Some((model, node)) if !is_model_literal(&model) => {
            return Err(invalid(
                cx,
                node,
                format!(
                    "`{here}.model` is one `<provider>/<name>` string (`anthropic/claude-sonnet-4-6`) \
                     — got `{model}`"
                ),
            ));
        }
        Some((model, _)) => Some(model),
        None => None,
    };
    let effort = reasoning_at(cx, mapping, &format!("{here}.reasoning"))?.and_then(|r| r.effort);
    Ok(AccessAlternative::new(via)
        .with_protocol(protocol)
        .with_service_tier(parse_tier(cx, mapping, &here)?)
        .with_profile(profile)
        .with_model(model)
        .with_effort(effort))
}

/// An alternative's `via:` — required, one literal route id, never an input.
fn alternative_via(
    cx: &Cx<'_>,
    node: &Node,
    mapping: &MarkedMappingNode,
    here: &str,
) -> Result<String, SchemaError> {
    let Some((via, via_node)) = word(cx, mapping, "via", here)? else {
        return Err(invalid(
            cx,
            node,
            format!(
                "`{here}` names no route — `via:` is required on an alternative: the file names \
                 the route that takes the place of the one before"
            ),
        ));
    };
    if via.contains("${{") {
        return Err(invalid(
            cx,
            via_node,
            format!(
                "`{here}.via` is a literal route id, never an input — got `{via}` (only the \
                 selection's `via:` may read one; the file names every alternative itself)"
            ),
        ));
    }
    if !is_route_id(&via) {
        return Err(invalid(
            cx,
            via_node,
            format!(
                "`{here}.via` names one route id in lowercase kebab-case (`claude-code`, \
                 `openrouter`) — got `{via}`"
            ),
        ));
    }
    Ok(via)
}

/// Whether `model` reads as one literal `<provider>/<name>`.
fn is_model_literal(model: &str) -> bool {
    model
        .split_once('/')
        .is_some_and(|(provider, name)| !provider.is_empty() && !name.is_empty())
}

/// The laws of a list beside the selection `block` written `at`: a `via:` beside it, its
/// protocol fixed beside it, and every alternative of that protocol.
pub(super) fn judge_beside(
    cx: &Cx<'_>,
    block: &RunAccess,
    listed: Listed<'_>,
    at: &str,
) -> Result<Vec<AccessAlternative>, SchemaError> {
    let Some((_, first)) = listed.first() else {
        return Ok(Vec::new());
    };
    if block.via.is_none() {
        return Err(invalid(
            cx,
            first,
            format!(
                "`{at}.fallback` lists alternatives beside no `via:` — an alternative takes the \
                 place of a route the file names: write `via:` in `{at}`"
            ),
        ));
    }
    let Some(stated) = selection_protocol(block) else {
        return Err(invalid(
            cx,
            first,
            format!(
                "`{at}.fallback` lists alternatives and `{at}` fixes no protocol beside its \
                 `via:` — write `protocol: acp` or `protocol: api` there (or a `profile:`, which \
                 selects `acp`): the kind of route a list holds never depends on what the engine \
                 resolves"
            ),
        ));
    };
    for (index, (alt, node)) in listed.iter().enumerate() {
        if let Some(other) = alt.effective_protocol()
            && other != stated
        {
            return Err(invalid(
                cx,
                node,
                format!(
                    "`{at}.fallback[{index}]` is reached over `{other}` and the selection over \
                     `{stated}` — every alternative states the selection's protocol: an \
                     alternative never turns {}",
                    match stated {
                        AccessProtocol::Api => "an API call into an agent application's session",
                        _ => "an agent application's session into an API call",
                    }
                ),
            ));
        }
    }
    Ok(listed.into_iter().map(|(alt, _)| alt).collect())
}

/// The protocol a selection states: its own, else `acp` when a profile fixes it.
const fn selection_protocol(block: &RunAccess) -> Option<AccessProtocol> {
    match (block.protocol, &block.profile) {
        (Some(protocol), _) => Some(protocol),
        (None, Some(_)) => Some(AccessProtocol::Acp),
        (None, None) => None,
    }
}

/// One route of a list read as written: route, protocol, model, profile, tier and effort.
type Route<'w> = (
    String,
    Option<AccessProtocol>,
    Option<&'w str>,
    Option<&'w str>,
    Option<&'w str>,
    Option<&'w str>,
);

/// No two routes of a list are equal (spec 01 §run · Declared alternatives), judged for each
/// task the list serves: an alternative's omitted model is the task's, its omitted effort none.
/// A `run.access` list no task uses is read with the workflow's model and the run's effort, so
/// its alternatives are still compared with each other.
pub(in crate::parser) fn judge_lists(wf: &RawWorkflow) -> Result<(), SchemaError> {
    let run = wf.run.as_ref();
    let run_access = run.and_then(|run| Some((run.value.access.as_ref()?, run.span)));
    let run_effort =
        (run.and_then(|run| run.value.reasoning.as_ref())).and_then(|r| r.effort.as_deref());
    let wf_model = wf.model.as_ref().map(|m| m.value.as_str());
    let mut run_judged = false;
    for task in &wf.tasks {
        let (model, own, reasoning) = match &task.value.action {
            RawAction::Infer(a) => (a.model.as_ref(), a.access.as_ref(), a.reasoning.as_ref()),
            RawAction::Agent(a) => (a.model.as_ref(), a.access.as_ref(), a.reasoning.as_ref()),
            RawAction::Exec(_) | RawAction::Invoke(_) => continue,
        };
        let model = model.map(|m| m.value.as_str()).or(wf_model);
        let own_effort = reasoning.and_then(|r| r.effort.as_deref());
        let (access, effort) = match (own, run_access) {
            (Some(access), _) => ((&access.value, access.span), own_effort),
            (None, Some(access)) => {
                run_judged = true;
                (access, reasoning.map_or(run_effort, |_| own_effort))
            }
            (None, None) => continue,
        };
        judge_one(access, model, effort)?;
    }
    match run_access {
        Some(access) if !run_judged => judge_one(access, wf_model, run_effort),
        _ => Ok(()),
    }
}

fn judge_one(
    (block, span): (&RunAccess, Span),
    model: Option<&str>,
    effort: Option<&str>,
) -> Result<(), SchemaError> {
    let first: Route<'_> = (
        block
            .via
            .as_ref()
            .map(ToString::to_string)
            .unwrap_or_default(),
        selection_protocol(block),
        model,
        block.profile.as_deref(),
        block.service_tier.map(ServiceTier::as_str),
        effort,
    );
    let mut earlier: Vec<Route<'_>> = Vec::new();
    for (index, alt) in block.alternatives.iter().enumerate() {
        let route: Route<'_> = (
            alt.via.clone(),
            alt.effective_protocol(),
            alt.model.as_deref().or(model),
            alt.profile.as_deref(),
            alt.service_tier.map(ServiceTier::as_str),
            alt.effort.as_deref(),
        );
        let equal = if route == first {
            Some("the selection it follows".to_owned())
        } else {
            (earlier.iter().position(|seen| *seen == route)).map(|at| format!("fallback[{at}]"))
        };
        if let Some(equal) = equal {
            return Err(SchemaError::Validation {
                message: format!(
                    "`fallback[{index}]` is equal to {equal} (route, protocol, model, profile, \
                     tier and effort, an omitted model read as the task's `{}` and an omitted \
                     effort as none) — it would try the same route twice: drop it, or change \
                     what it asks",
                    model.unwrap_or("default")
                ),
                span: Some(span),
            });
        }
        earlier.push(route);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
