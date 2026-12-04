// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A remote MCP server's host (ADR-158 §6).
//!
//! Every `mcp:` call that reaches a server the registry names by a `url`
//! sends its arguments to that host, so the call is a `permits.net.http`
//! effect on it, judged as a literal fetch to that host is: `NIKA-SEC-004`
//! outside the declared boundary (`NIKA-AUTH-006` with no `permits:` block),
//! `NIKA-SEC-005` on the SSRF floor until the exact loopback host is
//! declared. `nika check --infer-permits` grants the host, and the run judges
//! the same boundary on every request it sends the server.
//!
//! The registry is read through the injected reader (this crate reads no
//! file): an unreadable registry names no remote server, and a call to a
//! server it does not name is the unknown-tool finding's.

use std::collections::{BTreeMap, BTreeSet};

use nika_schema::raw::{RawAction, RawWorkflow};
use nika_schema::types::Permits;

use crate::destination::{Destinations, HostGrant, host_grant_repair};
use crate::permits_fit::{CapabilityEscape, url_host};
use crate::tools::{configured_servers, mcp_server_of};

/// One call of a workflow that reaches a remote MCP server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RemoteCall {
    /// The task that makes the call.
    task: String,
    /// The tool it calls: `mcp:<server>/<tool>`, or `mcp:<server>/*` for an
    /// `agent:` whose whitelist may admit any tool of the server.
    tool: String,
    /// The host the server's `url` names.
    host: String,
}

/// The remote servers the registry names, each with the host its `url`
/// names. An entry whose `url` names no host is left out: the run refuses it
/// before any request (`NIKA-MCP-007`).
pub(crate) fn remote_servers(
    read: &mut dyn FnMut(&str) -> Result<String, String>,
) -> BTreeMap<String, String> {
    configured_servers(read)
        .into_iter()
        .filter_map(|(name, url)| Some((name, url_host(&url?)?)))
        .collect()
}

/// Every call of `wf` that reaches a remote server: an `invoke:` of one of
/// its tools, and an `agent:` whose whitelist may admit one (the runtime's
/// matcher, failing closed).
pub(crate) fn calls(
    wf: &RawWorkflow,
    read: &mut dyn FnMut(&str) -> Result<String, String>,
) -> Vec<RemoteCall> {
    let servers = remote_servers(read);
    if servers.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for task in &wf.tasks {
        let id = task.value.id.value.as_str();
        let call = |tool: String, host: &String| RemoteCall {
            task: id.to_owned(),
            tool,
            host: host.clone(),
        };
        match &task.value.action {
            RawAction::Invoke(invoke) => {
                let Some(tool) = invoke.tool() else {
                    continue;
                };
                if let Some(host) = mcp_server_of(&tool.value).and_then(|s| servers.get(s)) {
                    out.push(call(tool.value.clone(), host));
                }
            }
            RawAction::Agent(agent) => {
                let list = crate::trifecta::agent_whitelist(&agent.tools);
                for (server, host) in &servers {
                    if list.may_admit_prefixed(&format!("mcp:{server}/")) {
                        out.push(call(format!("mcp:{server}/*"), host));
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// The escapes of `calls` against `wf`'s declared boundary, each judged as a
/// literal fetch to its host is: the SSRF floor first (an exact loopback host
/// declared in `permits.net.http` clears it, any other floor target cannot be
/// granted), then `permits.net.http`. With no `permits:` block the boundary
/// is the zero one, and the escape says so (`NIKA-AUTH-006`).
pub(crate) fn escapes(wf: &RawWorkflow, calls: &[RemoteCall]) -> Vec<CapabilityEscape> {
    if calls.is_empty() {
        return Vec::new();
    }
    let zero = Permits::new();
    let (permits, undeclared) = wf
        .permits
        .as_ref()
        .map_or((&zero, true), |p| (&p.value, false));
    let declared = permits
        .net
        .as_ref()
        .map_or(&[][..], |net| net.http.as_slice());
    let flow = crate::destination::facts_of(wf);
    let destinations = Destinations::of(wf, &flow);
    let grant = |task: &str, host: &str| {
        host_grant_repair(
            task,
            HostGrant::Literal(host),
            destinations.undecided(task).as_ref(),
        )
    };
    let escape =
        |call: &RemoteCall, detail: String, fix: Option<String>, floor: bool| CapabilityEscape {
            task: call.task.clone(),
            category: "net",
            detail,
            fix,
            floor,
            undeclared: undeclared && !floor,
        };
    calls
        .iter()
        .filter_map(|call| {
            let (tool, host) = (&call.tool, call.host.as_str());
            if nika_types::net::host_is_blocked(host) {
                if nika_types::net::loopback_declassified(declared, host) {
                    return None;
                }
                let loopback = nika_types::net::is_exact_loopback_literal(host);
                let detail = if loopback {
                    format!(
                        "`{tool}` reaches its remote MCP server at the loopback host `{host}`, \
                         which the SSRF floor (NIKA-SEC-005) refuses until that exact host is \
                         declared in `permits.net.http`"
                    )
                } else {
                    format!(
                        "`{tool}` reaches its remote MCP server at host `{host}`, which the \
                         always-on SSRF floor (NIKA-SEC-005) refuses whatever `permits:` says"
                    )
                };
                let fix = loopback.then(|| grant(&call.task, host));
                return Some(escape(call, detail, fix, true));
            }
            (!permits.allows_host(host)).then(|| {
                let detail = format!(
                    "`{tool}` reaches its remote MCP server at host `{host}`, outside \
                     permits.net.http"
                );
                escape(call, detail, Some(grant(&call.task, host)), false)
            })
        })
        .collect()
}

/// The hosts `calls` reach: what `nika check --infer-permits` adds to
/// `permits.net.http`.
pub(crate) fn hosts(calls: &[RemoteCall]) -> BTreeSet<String> {
    calls.iter().map(|call| call.host.clone()).collect()
}
