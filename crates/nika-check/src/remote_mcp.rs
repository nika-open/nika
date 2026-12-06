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
//! A server bound to a connection is judged the same way, and the connection
//! lane judges its connection besides ([`reaches`] hands it each server a
//! task reaches): the entry (`NIKA-MCP-007`), an exact grant of the host
//! (`NIKA-AUTH-012`), the binding and the private-read leg. The entry's
//! catalog binding is judged there too (`NIKA-MCP-007` · ADR-159): the bound
//! entry must be one the engine's catalog holds, whose remote URLs include
//! the server's URL, by the rule the run applies
//! ([`nika_vocab::project::mcp_catalog_refusal`]).
//!
//! The registry is read through the injected reader (this crate reads no
//! file): an unreadable registry names no remote server, and a call to a
//! server it does not name is the unknown-tool finding's.

use std::collections::BTreeMap;

use nika_schema::raw::{RawAction, RawWorkflow};
use nika_schema::types::Permits;

use crate::connections::McpReach;
use crate::destination::{Destinations, HostGrant, host_grant_repair};
use crate::permits_fit::{CapabilityEscape, url_host};
use crate::tools::{MCP_PINS_PATH, configured_servers, mcp_server_of};

/// One remote server the registry names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RemoteServer {
    /// The host its `url` names; `None` for a `url` that names none.
    host: Option<String>,
    /// The origin and path of its `url` (no userinfo, query or fragment).
    endpoint: String,
    /// Why the URL rules refuse its `url`, when they do.
    url_refusal: Option<String>,
    /// Why its catalog binding cannot price it at its `url`, when it cannot
    /// (judged once the URL rules admit the `url`).
    catalog_refusal: Option<String>,
    /// The project connection it is bound to, if any.
    connection: Option<String>,
}

impl RemoteServer {
    /// The project connection it is bound to, if any.
    pub(crate) fn connection(&self) -> Option<&str> {
        self.connection.as_deref()
    }
}

/// One call of a workflow that reaches a remote MCP server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RemoteCall {
    /// The task that makes the call.
    task: String,
    /// The server it reaches.
    server: String,
    /// The tool it calls: `mcp:<server>/<tool>`, or `mcp:<server>/*` for an
    /// `agent:` whose whitelist may admit any tool of the server.
    tool: String,
    /// The host the server's `url` names; `None` for a `url` that names none.
    host: Option<String>,
    /// The origin and path of the server's `url`.
    endpoint: String,
    /// Why the URL rules refuse the server's `url`, when they do.
    url_refusal: Option<String>,
    /// Why the server's catalog binding cannot price it, when it cannot.
    catalog_refusal: Option<String>,
    /// The project connection the server is bound to, if any.
    connection: Option<String>,
}

/// The remote servers the registry names, with the host each `url` names,
/// read as the run's loader reads them: an entry is remote by the one
/// transport rule ([`nika_vocab::project::mcp_entry_kind`]). The loader
/// refuses the whole registry for an entry the transport or id rule refuses,
/// so then no server is remote and each one counts as a stdio server,
/// failing closed, as the run counts it. Every remote entry is kept, its
/// `url` judged by the URL rules: one they refuse (`NIKA-MCP-007` before any
/// request) carries why, and one with no host is judged by its refusal
/// alone. A `url` they admit has its catalog binding judged next, and a
/// binding that cannot price the server carries why.
pub(crate) fn remote_servers(
    read: &mut dyn FnMut(&str) -> Result<String, String>,
) -> BTreeMap<String, RemoteServer> {
    let servers = configured_servers(read);
    if servers.values().any(|entry| entry.kind.is_none()) {
        return BTreeMap::new();
    }
    servers
        .into_iter()
        .filter(|(_, entry)| entry.kind == Some(nika_vocab::project::McpEntryKind::Remote))
        .filter_map(|(name, entry)| {
            let raw = entry.url.as_deref()?;
            let host = url_host(raw);
            // The origin and path only, never userinfo, a query or a fragment; empty when the
            // `url` does not parse.
            let endpoint = match url::Url::parse(raw) {
                Ok(url) => format!("{}{}", url.origin().ascii_serialization(), url.path()),
                Err(_) => String::new(),
            };
            let (url_refusal, catalog_refusal) = match nika_vocab::project::mcp_entry_url(raw) {
                Ok(url) => (None, catalog_refusal(entry.catalog.as_deref(), &url)),
                Err(why) => (Some(why), None),
            };
            let connection = entry.connection;
            let server = RemoteServer {
                host,
                endpoint,
                url_refusal,
                catalog_refusal,
                connection,
            };
            Some((name, server))
        })
        .collect()
}

/// Why the catalog entry `id`, which a remote entry binds for its price,
/// cannot price it at `url`, read against the engine's catalog; `None` with
/// no binding.
fn catalog_refusal(id: Option<&str>, url: &url::Url) -> Option<String> {
    let id = id?;
    let remotes: Option<Vec<&str>> = nika_catalog::find_mcp_server(id)
        .map(|entry| entry.remotes.iter().map(|remote| remote.url).collect());
    nika_vocab::project::mcp_catalog_refusal(id, url, remotes.as_deref())
}

/// Every call of `wf` that reaches a remote server: an `invoke:` of one of
/// its tools, and an `agent:` whose whitelist may admit one (the runtime's
/// matcher, failing closed).
pub(crate) fn calls(
    wf: &RawWorkflow,
    read: &mut dyn FnMut(&str) -> Result<String, String>,
) -> Vec<RemoteCall> {
    if !reaches_mcp(wf) {
        return Vec::new();
    }
    let servers = remote_servers(read);
    if servers.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for task in &wf.tasks {
        let id = task.value.id.value.as_str();
        let call = |server: &str, tool: String, remote: &RemoteServer| RemoteCall {
            task: id.to_owned(),
            server: server.to_owned(),
            tool,
            host: remote.host.clone(),
            endpoint: remote.endpoint.clone(),
            url_refusal: remote.url_refusal.clone(),
            catalog_refusal: remote.catalog_refusal.clone(),
            connection: remote.connection.clone(),
        };
        match &task.value.action {
            RawAction::Invoke(invoke) => {
                let Some(tool) = invoke.tool() else {
                    continue;
                };
                let Some(server) = mcp_server_of(&tool.value) else {
                    continue;
                };
                if let Some(remote) = servers.get(server) {
                    out.push(call(server, tool.value.clone(), remote));
                }
            }
            RawAction::Agent(agent) => {
                let list = crate::trifecta::agent_whitelist(&agent.tools);
                for (server, remote) in &servers {
                    if list.may_admit_prefixed(&format!("mcp:{server}/")) {
                        out.push(call(server, format!("mcp:{server}/*"), remote));
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// Whether a task of `wf` may call an MCP tool: an `invoke:` of one, or an
/// `agent:` whose whitelist may admit one. A workflow that calls none never
/// reads the registry.
pub(crate) fn reaches_mcp(wf: &RawWorkflow) -> bool {
    wf.tasks.iter().any(|task| match &task.value.action {
        RawAction::Invoke(invoke) => invoke
            .tool()
            .is_some_and(|tool| mcp_server_of(&tool.value).is_some()),
        RawAction::Agent(agent) => {
            crate::trifecta::agent_whitelist(&agent.tools).may_admit_prefixed("mcp:")
        }
        _ => false,
    })
}

impl RemoteCall {
    /// The `(server, connection)` this call reaches, when its server is bound to a connection.
    pub(crate) fn bound(&self) -> Option<(String, String)> {
        let connection = self.connection.clone()?;
        Some((self.server.clone(), connection))
    }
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
            let tool = &call.tool;
            // A `url` with no host is refused by the URL rules (the connection lane says so).
            let host = call.host.as_deref()?;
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

/// What the connection lane and JOURNEY read of `calls` (ADR-158 §6, §9):
/// one reach per call, with whether every tool it may call carries a role
/// the operator declared at approve, read from the pin lockfile (an
/// unreadable one declares nothing).
pub(crate) fn reaches(
    wf: &RawWorkflow,
    calls: &[RemoteCall],
    read: &mut dyn FnMut(&str) -> Result<String, String>,
) -> Vec<McpReach> {
    if calls.is_empty() {
        return Vec::new();
    }
    let pins: serde_json::Value = read(MCP_PINS_PATH)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(serde_json::Value::Null);
    (calls.iter())
        .map(|call| {
            McpReach::new(&call.task, &call.server, &call.endpoint)
                .bound_to(call.connection.clone())
                .with_roles_declared(roles_declared(wf, call, &pins))
                .with_url_refusal(call.url_refusal.clone())
                .with_catalog_refusal(call.catalog_refusal.clone())
        })
        .collect()
}

/// Whether every tool `call` may call on its server carries a declared role
/// (a `roles` key on its pin, the empty list included): its own tool for an
/// `invoke:`, and each approved tool an `agent:` whitelist admits there. A
/// tool with no pin declares nothing, nor does a whitelist that admits no
/// approved tool of the server.
fn roles_declared(wf: &RawWorkflow, call: &RemoteCall, pins: &serde_json::Value) -> bool {
    let tools = pins["servers"][call.server.as_str()]["tools"].as_object();
    let whitelist = (wf.tasks.iter())
        .find(|task| task.value.id.value == call.task)
        .and_then(|task| match &task.value.action {
            RawAction::Agent(agent) => Some(crate::trifecta::agent_whitelist(&agent.tools)),
            _ => None,
        });
    let Some(list) = whitelist else {
        let prefix = format!("mcp:{}/", call.server);
        return (call.tool.strip_prefix(&prefix)).is_some_and(|name| declared(tools, name));
    };
    let admitted: Vec<&str> = (tools.into_iter().flatten())
        .map(|(name, _)| name.as_str())
        .filter(|name| list.admits(&format!("mcp:{}/{name}", call.server)))
        .collect();
    !admitted.is_empty() && admitted.into_iter().all(|name| declared(tools, name))
}

/// Whether the pin of `name` among `tools` carries a `roles` key.
fn declared(tools: Option<&serde_json::Map<String, serde_json::Value>>, name: &str) -> bool {
    (tools.and_then(|tools| tools.get(name))).is_some_and(|pin| pin.get("roles").is_some())
}

/// The `(task, host)` of each of `calls`: what `nika check --infer-permits`
/// judges for `permits.net.http`.
pub(crate) fn task_hosts(calls: &[RemoteCall]) -> Vec<(String, String)> {
    (calls.iter())
        .filter_map(|call| Some((call.task.clone(), call.host.clone()?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const REGISTRY: &str =
        r#"{"mcp_servers_format":1,"servers":{"x":{"url":"https://mcp.example.com/mcp"}}}"#;

    fn parse(yaml: &str) -> RawWorkflow {
        nika_schema::parse(
            yaml,
            nika_schema::source::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses")
    }

    /// The files [`calls`] opens for `yaml`, its registry naming one remote
    /// server, `x`.
    fn opened(yaml: &str) -> Vec<String> {
        let mut asked = Vec::new();
        let _ = calls(&parse(yaml), &mut |path: &str| {
            asked.push(path.to_owned());
            Ok(REGISTRY.to_owned())
        });
        asked
    }

    /// A workflow that calls no MCP tool never opens the registry; one whose
    /// `agent:` may reach an MCP tool does, and finds the remote server.
    #[test]
    fn only_a_workflow_that_may_call_mcp_opens_the_registry() {
        let plain = "nika: plain\ntasks:\n  one:\n    invoke: { tool: \"nika:read\", args: { path: \"./x\" } }\n";
        assert!(opened(plain).is_empty(), "{:?}", opened(plain));
        let agent = "nika: look\nmodel: mock/echo\ntasks:\n  look:\n    agent: { prompt: \"find it\", tools: [\"mcp:x/**\"] }\n";
        assert_eq!(opened(agent), [".nika/mcp_servers.json"]);
        let mut read = |_: &str| Ok(REGISTRY.to_owned());
        let found = calls(&parse(agent), &mut read);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].tool, "mcp:x/*");
        assert_eq!(found[0].host.as_deref(), Some("mcp.example.com"));
    }
}
