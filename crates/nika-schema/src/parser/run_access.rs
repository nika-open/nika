// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `access:` and `reasoning:` — the authored access selection (route ·
//! protocol · fallback · service tier · named profile · native effort), SHAPE
//! only. One parser for the two places the language writes them: under `run:`,
//! for every model task that selects none of its own, and beside `model:` in an
//! `infer:` or an `agent:`, for that task alone ([`SelectionSite`] names the
//! field in every message).
//!
//! Every key set is closed in both parse modes (a typo'd `protocl:` would
//! let the run reach its model another way), every value is a literal string
//! resolved before task 1, and an empty block selects nothing, so it is refused
//! rather than read as a declaration. One value may be an expression: `via:`
//! takes exactly one `${{ inputs.<name> }}`, whose input declares a closed
//! choice of route ids and always has a value, with its protocol fixed beside
//! it, so the file still names every route a run can take and the choice stays
//! among routes of one kind. An input the file does not declare is left to the
//! reference scan, which gives it the code every unresolved reference has.
//! Whether a route, model, tier, profile or effort is AVAILABLE is never judged
//! here: the access resolver refuses before task 1, and a live session refuses
//! an unoffered model, effort or tier before its first prompt.
//!
//! `fallback:` is `none`, or a list of 1 to 4 alternatives ([`alternatives`]): each a whole
//! route, every value a literal, of the selection's protocol, which the list fixes beside its
//! `via:`. Two routes of a list that are equal are judged once the tasks are read, since an
//! omitted model is the task's ([`alternatives::judge_lists`]).

use marked_yaml::Node;
use marked_yaml::types::MarkedMappingNode;
use nika_types::access::{AccessFallback, AccessProtocol, SelectionSite, ServiceTier};

pub(super) mod alternatives;
use nika_vocab::keys::{RUN_ACCESS_KEYS, RUN_REASONING_KEYS};

use crate::error::SchemaError;
use crate::source::Spanned;
use crate::types::{AccessVia, RunAccess, RunReasoning, VarDecl, is_route_id};

use super::Cx;
use super::envelope::require_mapping;

/// The two keys of a selection, which belong under `run:` or beside a `model:`.
pub(super) const SELECTION_KEYS: [&str; 2] = ["access", "reasoning"];

/// `access:` in the block `site` names — `None` when it is absent.
pub(super) fn parse_access(
    cx: &Cx<'_>,
    block: &MarkedMappingNode,
    site: SelectionSite,
) -> Result<Option<Spanned<RunAccess>>, SchemaError> {
    let Some(node) = block.get_node("access") else {
        return Ok(None);
    };
    let at = format!("{site}.access");
    let mapping = require_mapping(cx, node, &at)?;
    cx.check_unknown_keys_always(mapping, RUN_ACCESS_KEYS, &format!("`{at}`"))?;
    if mapping.is_empty() {
        return Err(invalid(
            cx,
            node,
            format!(
                "`{at}` selects nothing — declare `via:`, `protocol:`, `fallback:`, \
                 `service_tier:` or `profile:`, or remove the block ({})",
                match site {
                    SelectionSite::Run => "absent keeps today's access resolution",
                    _ => "absent keeps the run's route",
                }
            ),
        ));
    }
    let via = parse_via(cx, mapping, &at)?;
    let protocol = parse_protocol(cx, mapping, &at)?;
    let (fallback, list) = alternatives::parse_fallback(cx, mapping, &at)?;
    let service_tier = parse_tier(cx, mapping, &at)?;
    let profile = parse_profile(cx, mapping, protocol, &at)?;
    if let Some((AccessVia::Input(name), node)) = &via {
        judge_choice(cx, node, &at, name, protocol.is_some() || profile.is_some())?;
    }
    let block = RunAccess::new(None, protocol, fallback)
        .with_via(via.map(|(via, _)| via))
        .with_service_tier(service_tier)
        .with_profile(profile);
    let listed = match list {
        Some(list) => alternatives::judge_beside(cx, &block, list, &at)?,
        None => Vec::new(),
    };
    Ok(Some(Spanned::new(
        block.with_alternatives(listed),
        cx.span_or_zero(node.span()),
    )))
}

/// `access.service_tier` — `standard` or `fast`.
fn parse_tier(
    cx: &Cx<'_>,
    mapping: &MarkedMappingNode,
    at: &str,
) -> Result<Option<ServiceTier>, SchemaError> {
    let Some((word, node)) = literal(cx, mapping, "service_tier", at)? else {
        return Ok(None);
    };
    ServiceTier::parse(&word).map(Some).ok_or_else(|| {
        invalid(
            cx,
            node,
            format!(
                "`{at}.service_tier` must be `standard` or `fast` — got `{word}` (a \
                 route's own word for its speed control, such as `on` or `priority`, is \
                 never a value here; remove the key to keep the route's default tier)"
            ),
        )
    })
}

/// `fallback: none`, the word: any other word is refused (a list is the other form).
fn parse_fallback_word(
    cx: &Cx<'_>,
    mapping: &MarkedMappingNode,
    at: &str,
) -> Result<Option<AccessFallback>, SchemaError> {
    let Some((word, node)) = literal(cx, mapping, "fallback", at)? else {
        return Ok(None);
    };
    AccessFallback::parse(&word).map(Some).ok_or_else(|| {
        invalid(
            cx,
            node,
            format!(
                "`{at}.fallback` is `none`, or a list of 1 to 4 alternatives, each a whole \
                 route (`- {{ via: claude-code, protocol: acp }}`) — got `{word}` (a bare route \
                 name is neither)"
            ),
        )
    })
}

/// `access.via` — one route id, or exactly one `${{ inputs.<name> }}` and nothing around it.
fn parse_via<'n>(
    cx: &Cx<'_>,
    mapping: &'n MarkedMappingNode,
    at: &str,
) -> Result<Option<(AccessVia, &'n Node)>, SchemaError> {
    let Some((text, node)) = word(cx, mapping, "via", at)? else {
        return Ok(None);
    };
    if let Some(via) = AccessVia::parse(&text) {
        return Ok(Some((via, node)));
    }
    Err(invalid(
        cx,
        node,
        if text.contains("${{") {
            format!(
                "`{at}.via` takes one route id, or exactly one `${{{{ inputs.<name> }}}}` and \
                 nothing around it — got `{text}` (the selection is resolved before task 1: it \
                 reads no constant, no task, no item, and a route assembled from pieces is one \
                 the file never names)"
            )
        } else {
            format!(
                "`{at}.via` names one route id in lowercase kebab-case (an agent \
                 application such as `codex` or `claude-code`, or a provider such as \
                 `openai`) — got `{text}`"
            )
        },
    ))
}

/// The laws of a `via:` the input `name` picks (spec 01 §run · a route chosen by the caller,
/// among the ones the file names): the protocol is fixed beside it, and a declared input offers
/// a closed choice of route ids and always has a value. An undeclared input is the reference
/// scan's (`NIKA-VAR-001`).
fn judge_choice(
    cx: &Cx<'_>,
    node: &Node,
    at: &str,
    name: &str,
    protocol_fixed: bool,
) -> Result<(), SchemaError> {
    if !protocol_fixed {
        return Err(invalid(
            cx,
            node,
            format!(
                "`{at}.via` reads `inputs.{name}` and no protocol is fixed beside it — a choice \
                 stays among routes of one kind: write `protocol: acp` (agent applications) or \
                 `protocol: api` (inference APIs) in the same block, or a `profile:`, which \
                 selects `acp`"
            ),
        ));
    }
    let Some((_, declared)) = cx.inputs.iter().find(|(key, _)| key.value == name) else {
        return Ok(());
    };
    let Some(members) = closed_choice(declared) else {
        return Err(invalid(
            cx,
            node,
            format!(
                "`{at}.via` reads `inputs.{name}`, which declares no closed choice — the file \
                 names every route a run can take: declare `{name}: {{ type: {{ enum: [codex, \
                 antigravity] }}, default: codex }}` with the route ids, or write the route \
                 itself"
            ),
        ));
    };
    let stray = members
        .iter()
        .find(|member| !member.as_str().is_some_and(is_route_id));
    if members.is_empty() || stray.is_some() {
        let what = stray.map_or_else(
            || "offers no route".to_owned(),
            |member| format!("offers {member}, which is not a route id"),
        );
        return Err(invalid(
            cx,
            node,
            format!(
                "`{at}.via` reads `inputs.{name}`, which {what} — every member of the choice is \
                 one route id in lowercase kebab-case, as `via:` takes it"
            ),
        ));
    }
    if always_has_a_value(declared) {
        return Ok(());
    }
    Err(invalid(
        cx,
        node,
        format!(
            "`{at}.via` reads `inputs.{name}`, which is optional and has no `default:`, so a run \
             could have no route — add a `default:`, or `required: true`"
        ),
    ))
}

/// The members of `type: { enum: [...] }`, or `None` for any other type.
fn closed_choice(declared: &VarDecl) -> Option<&[serde_json::Value]> {
    let VarDecl::Typed { r#type, .. } = declared else {
        return None;
    };
    let shape = r#type.value.as_object().filter(|shape| shape.len() == 1)?;
    shape.get("enum")?.as_array().map(Vec::as_slice)
}

/// Whether the caller must supply the input, or the file carries its default: an absent
/// `required:` reads false (spec 01 §inputs), so it promises no value.
const fn always_has_a_value(declared: &VarDecl) -> bool {
    match declared {
        VarDecl::Untyped(_) => true,
        VarDecl::Typed {
            required, default, ..
        } => *required || default.is_some(),
    }
}

/// `access.protocol` — `api` or `acp`.
fn parse_protocol(
    cx: &Cx<'_>,
    mapping: &MarkedMappingNode,
    at: &str,
) -> Result<Option<AccessProtocol>, SchemaError> {
    let Some((word, node)) = literal(cx, mapping, "protocol", at)? else {
        return Ok(None);
    };
    AccessProtocol::parse(&word).map(Some).ok_or_else(|| {
        invalid(
            cx,
            node,
            format!(
                "`{at}.protocol` must be `api` or `acp` — got `{word}` (a direct CLI \
                 is an adapter detail, never a protocol)"
            ),
        )
    })
}

/// `access.profile` — a kebab-case literal, never beside `protocol: api` (spec 01 §run).
fn parse_profile(
    cx: &Cx<'_>,
    mapping: &MarkedMappingNode,
    protocol: Option<AccessProtocol>,
    at: &str,
) -> Result<Option<String>, SchemaError> {
    Ok(match literal(cx, mapping, "profile", at)? {
        Some((name, node)) if !super::is_kebab_id(&name) => {
            return Err(invalid(
                cx,
                node,
                format!(
                    "`{at}.profile` names one profile the agent application itself \
                     defines, in lowercase kebab-case that starts with a letter (`draw`, \
                     `image-brief`) — got `{name}`"
                ),
            ));
        }
        Some((_, node)) if protocol == Some(AccessProtocol::Api) => {
            return Err(invalid(
                cx,
                node,
                format!(
                    "`{at}.profile` runs only on an agent application reached over `acp` — \
                     `protocol: api` reaches an inference API, which runs no named profile; \
                     remove `protocol:` (a profile selects `acp`) or remove the profile"
                ),
            ));
        }
        Some((name, _)) => Some(name),
        None => None,
    })
}

/// `reasoning:` in the block `site` names — `None` when absent; `effort:` is required inside.
pub(super) fn parse_reasoning(
    cx: &Cx<'_>,
    block: &MarkedMappingNode,
    site: SelectionSite,
) -> Result<Option<RunReasoning>, SchemaError> {
    reasoning_at(cx, block, &format!("{site}.reasoning"))
}

/// The `reasoning:` of `block`, which the file names `at`.
fn reasoning_at(
    cx: &Cx<'_>,
    block: &MarkedMappingNode,
    at: &str,
) -> Result<Option<RunReasoning>, SchemaError> {
    let Some(node) = block.get_node("reasoning") else {
        return Ok(None);
    };
    let at = at.to_owned();
    let mapping = require_mapping(cx, node, &at)?;
    cx.check_unknown_keys_always(mapping, RUN_REASONING_KEYS, &format!("`{at}`"))?;
    let Some((effort, _)) = literal(cx, mapping, "effort", &at)? else {
        return Err(invalid(
            cx,
            node,
            format!(
                "`{at}` needs `effort:` — the route's own native value, verbatim, or \
                 remove the block (absent keeps each route's default)"
            ),
        ));
    };
    Ok(Some(RunReasoning::new(Some(effort))))
}

/// One [`word`] that is never a template.
fn literal<'n>(
    cx: &Cx<'_>,
    mapping: &'n MarkedMappingNode,
    key: &str,
    at: &str,
) -> Result<Option<(String, &'n Node)>, SchemaError> {
    let Some((text, node)) = word(cx, mapping, key, at)? else {
        return Ok(None);
    };
    if text.contains("${{") {
        return Err(invalid(
            cx,
            node,
            format!(
                "`{at}.{key}` is resolved before task 1 and takes a literal value, never a \
                 template — got `{text}`"
            ),
        ));
    }
    Ok(Some((text, node)))
}

/// One string value with its node: a non-null, non-empty string scalar used
/// verbatim (no surrounding whitespace), never a plain number or boolean.
fn word<'n>(
    cx: &Cx<'_>,
    mapping: &'n MarkedMappingNode,
    key: &str,
    at: &str,
) -> Result<Option<(String, &'n Node)>, SchemaError> {
    let Some(node) = mapping.get_node(key) else {
        return Ok(None);
    };
    let field = format!("{at}.{key}");
    let Some(scalar) = node.as_scalar() else {
        return Err(invalid(cx, node, format!("`{field}` must be a string")));
    };
    let text = scalar.as_str();
    if scalar.may_coerce() && matches!(text, "" | "~" | "null" | "Null" | "NULL") {
        return Err(invalid(
            cx,
            node,
            format!("`{field}` must be a non-empty string — got null"),
        ));
    }
    super::refuse_ambiguous_plain_scalar(scalar, &field, cx.span_or_zero(node.span()))?;
    if text.trim().is_empty() {
        return Err(invalid(
            cx,
            node,
            format!("`{field}` must be a non-empty string"),
        ));
    }
    if text.trim() != text {
        return Err(invalid(
            cx,
            node,
            format!("`{field}` is used verbatim — remove the surrounding whitespace from `{text}`"),
        ));
    }
    Ok(Some((text.to_owned(), node)))
}

fn invalid(cx: &Cx<'_>, node: &Node, message: String) -> SchemaError {
    SchemaError::Validation {
        message,
        span: cx.span(node.span()),
    }
}

#[cfg(test)]
mod tests;
