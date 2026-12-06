// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The **remote** MCP client (ADR-158 · spec 02 §Remote MCP servers): a
//! server the registry names by a URL, reached over the Streamable HTTP
//! transport at protocol revision 2025-11-25 only.
//!
//! - **The entry is judged before any request** ([`PinError::Refused`] ·
//!   NIKA-MCP-007): an `https` URL whose host is a domain name, or plain
//!   `http` on an exact loopback host; no other IP literal, no `.localhost`
//!   name, no userinfo, query or fragment. A bound catalog entry must be one
//!   the engine's catalog holds, whose remote URLs include the URL (ADR-159).
//!   A named connection must be declared by the project file, declare an
//!   `mcp` presentation, set none of the headers the transport owns and sit
//!   on the URL's origin. A refusal never quotes the URL as written.
//! - **One client.** Every request goes through `nika-http`'s
//!   [`ReqwestHttp`]: the SSRF floor, the declared host boundary on every
//!   hop, no ambient proxy, one physical request per message (no protocol
//!   retry) and no redirect followed.
//! - **One session, one I/O thread** (`RemoteSession`): the thread owns
//!   the HTTP client and a current-thread executor, the caller's thread
//!   waits on a bounded channel, and dropping the session ends the server's
//!   session (`DELETE`, once, bounded) then the thread. The executor never
//!   runs or drops inside the caller's async context.
//! - **The exchange** (`wire`): `initialize` at 2025-11-25 (any other
//!   revision answered is NIKA-MCP-001, naming both), then
//!   `notifications/initialized`; each JSON-RPC message is one POST, its
//!   answer one JSON object or an SSE stream (`crate::sse`); a server's
//!   `ping` is answered, every other request it sends gets `-32601`, at most
//!   eight per request; no GET stream, no resumption.
//!
//! - **A connection's credential** (ADR-158 §4, §5): a server bound to a
//!   connection gets the call the run, or approval, bound to it. Every POST
//!   and the `DELETE` carry its credential, which `nika-http` attaches on a
//!   hop to the connection's origin only, and its literal headers. Every text
//!   the server sends passes the connection's echo scan before the engine
//!   releases any of it.
//!
//! What reaches a remote server: `nika mcp approve` ([`RemoteMcpClient`], a
//! client bounded to the entry's own host, with the credential it resolves
//! through the operator's resolver), and a run (`McpRunContext`, a client per
//! session, bounded by the run's declared `permits.net.http`, with the
//! credential of each server the check bound).

mod session;
mod wire;

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod credential_tests;
#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod run_tests;
#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod test_server;
#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests;

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use nika_check::ConnectionMap;
use nika_http::{HttpConfig, NetBoundary, ReqwestHttp, SsrfMode};
use nika_kernel::CancelCtx;
use nika_runtime::{McpConnection, McpRunScope};

use crate::client::{McpServerConfig, ToolsListDyn};
use crate::pin::{McpToolDef, PinError};
use crate::session::{DEFAULT_CALL_TIMEOUT, DEFAULT_TIMEOUT, McpConnectDyn, McpSessionDyn};

use session::{Bounds, RemoteSession};

/// The idle-read guard of a remote request is the call's deadline (ADR-158
/// §8): a tool may compute in silence as long as a call may last. Each
/// request's own deadline (15 s for a handshake or listing reply, 120 s for
/// a call, or the task's shorter `timeout:`) starts first and is the bound
/// that cancels the request at the server; the guard only reaps a stream
/// that went silent.
const IDLE_READ_TIMEOUT: Duration = DEFAULT_CALL_TIMEOUT;

/// The bound of a whole connect: the handshake and every `tools/list` page
/// together (ADR-158 §8), so a server that answers each page just inside its
/// own 15 s cannot hold a session's opening for 64 pages.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(60);

/// The bound of the `DELETE` that ends a server's session (ADR-158 §8).
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);

/// The most bytes one remote answer may carry: one 8 MiB message, and as
/// much again of other messages before it on a stream.
const MAX_RESPONSE_BYTES: u64 = 16 * 1024 * 1024;

/// Judge a remote entry's `url` before any request (NIKA-MCP-007): the URL
/// rules of spec 02 §Remote MCP servers. The refusal names the rule, and the
/// host once the URL is known to carry no userinfo, never the URL as written.
///
/// # Errors
///
/// [`PinError::Refused`] naming the broken rule.
pub(crate) fn vet_url(server: &str, raw: &str) -> Result<url::Url, PinError> {
    // The one URL rule, which the check applies too.
    nika_schema::types::project::mcp_entry_url(raw).map_err(|why| PinError::Refused {
        server: server.to_owned(),
        why,
    })
}

/// Judge a remote entry's endpoint before any request (NIKA-MCP-007): its
/// `url` at `raw` ([`vet_url`]), then its catalog binding, whose entry's
/// remote URLs must include that URL
/// ([`crate::catalog_binding::vet_catalog`]).
///
/// # Errors
///
/// [`PinError::Refused`] naming the broken rule.
pub(crate) fn vet_endpoint(config: &McpServerConfig, raw: &str) -> Result<url::Url, PinError> {
    let url = vet_url(&config.name, raw)?;
    crate::catalog_binding::vet_catalog(config, &url)?;
    Ok(url)
}

/// The connect host of a URL, written as `permits.net.http` writes it (the
/// form `nika-http` judges its boundary on): an IPv6 address without
/// brackets, a domain without its trailing dot.
fn host_of(url: &url::Url) -> Option<String> {
    match url.host()? {
        url::Host::Domain(domain) => Some(domain.trim_end_matches('.').to_owned()),
        url::Host::Ipv4(address) => Some(address.to_string()),
        url::Host::Ipv6(address) => Some(address.to_string()),
    }
}

/// Judge a remote entry whole before any request (NIKA-MCP-007): its URL and
/// its catalog binding ([`vet_endpoint`]), then the connection it names,
/// against the connections of the project file that governs the call
/// (`connections`).
///
/// # Errors
///
/// [`PinError::Refused`] naming the broken rule · [`PinError::Unsupported`]
/// for an entry with no `url` (a stdio server).
pub(crate) fn vet_entry(
    config: &McpServerConfig,
    connections: &ConnectionMap,
) -> Result<url::Url, PinError> {
    let Some(raw) = &config.url else {
        return Err(PinError::Unsupported {
            server: config.name.clone(),
            why: "it names no `url`: it is not a remote server".to_owned(),
        });
    };
    let url = vet_endpoint(config, raw)?;
    if let Some(name) = &config.connection {
        vet_connection(&config.name, &url, name, connections)?;
    }
    Ok(url)
}

/// The connection rules of a bound entry: declared by the project file, an
/// `mcp` presentation, none of the transport's headers, the URL's origin
/// (the last three shared with the check:
/// `nika_vocab::project::mcp_binding_refusal`).
fn vet_connection(
    server: &str,
    url: &url::Url,
    name: &str,
    connections: &ConnectionMap,
) -> Result<(), PinError> {
    let refused = |why: String| PinError::Refused {
        server: server.to_owned(),
        why,
    };
    if let Some(why) = connections.refusal() {
        return Err(refused(format!(
            "it names connection `{name}`, and the project file that would declare it is \
             refused: {why}"
        )));
    }
    let Some(connection) = connections.get(name) else {
        let place = connections.project_file().map_or_else(
            || "no project file (nika.yaml) governs this folder".to_owned(),
            |file| format!("{file} does not declare it"),
        );
        return Err(refused(format!(
            "it names connection `{name}`, and {place}"
        )));
    };
    // The entry rules the check applies too: an `mcp` presentation, none of the transport's
    // headers, the URL's origin.
    if let Some(why) = nika_schema::types::project::mcp_binding_refusal(name, connection, url) {
        return Err(refused(why));
    }
    Ok(())
}

/// The HTTP configuration of every remote request (ADR-158 §2-§3 · §8): the
/// SSRF floor enforced, `net` judged on every request, no redirect followed,
/// one physical request per message, the idle-read guard under a call's
/// deadline, at most [`MAX_RESPONSE_BYTES`] per answer.
pub(crate) fn http_config(net: NetBoundary) -> HttpConfig {
    let mut config = HttpConfig::new();
    config.ssrf = SsrfMode::Enforce;
    config.net = net;
    config.max_redirects = 0;
    config.retry_protocol_nacks = false;
    config.timeout = DEFAULT_CALL_TIMEOUT;
    config.idle_read_timeout = Some(IDLE_READ_TIMEOUT);
    config.max_response_bytes = MAX_RESPONSE_BYTES;
    config
}

/// A client for one session, judged on every request against `net`. Each
/// session builds its own: a client's pooled connections are driven by the
/// executor that opened them, and each session's executor runs only while
/// that session works, so a client shared between sessions would leave one
/// waiting on another's idle connection (ADR-158 §3: each I/O thread owns
/// its client).
fn client_within(server: &str, net: NetBoundary) -> Result<ReqwestHttp, PinError> {
    ReqwestHttp::with_config(http_config(net)).map_err(|err| PinError::RemoteTransport {
        server: server.to_owned(),
        why: format!("cannot build the HTTP client: {err}"),
    })
}

/// The approve path's client for a session with the entry's own server: its
/// host is the whole declared boundary (an exact loopback host is
/// declassified from the SSRF floor by being named, as `permits.net.http`
/// does it). A run's sessions are judged against the run's boundary instead
/// (`McpRunContext`).
fn client_for(server: &str, url: &url::Url) -> Result<ReqwestHttp, PinError> {
    let host = host_of(url).unwrap_or_default();
    client_within(server, NetBoundary::Declared(vec![host]))
}

/// The remote connector: a vetted entry becomes a live [`RemoteSession`]
/// (initialize · initialized), over a client of its own, bounded to the
/// entry's host (approve) or to a run's declared `permits.net.http`.
pub(crate) struct RemoteConnector {
    bounds: Bounds,
    /// The run's declared `permits.net.http`; `None` for approve's connector,
    /// whose boundary is each entry's own host.
    run_net: Option<NetBoundary>,
    /// The call of each server bound to a connection, by server, or why its
    /// credential did not resolve: what the run's check bound, or the one
    /// approval resolved.
    connections: BTreeMap<String, Result<McpConnection, String>>,
}

impl RemoteConnector {
    /// The default bounds: 15 s per `initialize` and `tools/list` reply, the
    /// whole connect within [`CONNECT_TIMEOUT`], 120 s per `tools/call`
    /// (ADR-158 §8).
    pub(crate) fn new() -> Self {
        Self {
            bounds: Bounds::new(DEFAULT_TIMEOUT, DEFAULT_CALL_TIMEOUT),
            run_net: None,
            connections: BTreeMap::new(),
        }
    }

    /// A run's connector: each session builds its own client, judged on
    /// every request against the run's declared `permits.net.http` (`net`),
    /// as a fetch to that host is (ADR-158 §6), and sends the credential of
    /// each server the check bound (`connections`).
    fn for_run(
        net: NetBoundary,
        connections: BTreeMap<String, Result<McpConnection, String>>,
    ) -> Self {
        Self {
            run_net: Some(net),
            connections,
            ..Self::new()
        }
    }

    /// The credential a request to the entry `config` at `url` carries
    /// (ADR-158 §4): none for a server bound to no connection. A bound one
    /// gets the call bound to it, judged before any request: the connection
    /// the entry names, its origin, none of the headers the transport sets.
    ///
    /// # Errors
    ///
    /// [`PinError::Unresolved`] (NIKA-VAR-001) when its credential did not
    /// resolve · [`PinError::RunUnsupported`] when nothing was bound to the
    /// server, or another connection was · [`PinError::Refused`]
    /// (NIKA-MCP-007) for another origin or a header the transport sets.
    fn credential_for(
        &self,
        config: &McpServerConfig,
        url: &url::Url,
    ) -> Result<Option<McpConnection>, PinError> {
        let Some(name) = &config.connection else {
            return Ok(None);
        };
        let server = || config.name.clone();
        let bound = match self.connections.get(&config.name) {
            Some(Ok(bound)) if bound.name == *name => bound,
            Some(Err(why)) => {
                return Err(PinError::Unresolved {
                    server: server(),
                    why: why.clone(),
                });
            }
            Some(Ok(bound)) => {
                return Err(PinError::RunUnsupported {
                    server: server(),
                    why: format!(
                        "it is bound to connection `{name}`, and the check that admitted this run \
                         bound connection `{}` to it: check the workflow again, then run it",
                        bound.name
                    ),
                });
            }
            None => {
                return Err(PinError::RunUnsupported {
                    server: server(),
                    why: format!(
                        "it is bound to connection `{name}`, and the check that admitted this run \
                         bound no credential to it: check the workflow again, then run it"
                    ),
                });
            }
        };
        let (origin, own) = (
            url.origin().ascii_serialization(),
            bound.call.credential().origin(),
        );
        if origin != own {
            return Err(PinError::Refused {
                server: server(),
                why: format!("its origin {origin} is not the origin {own} of connection `{name}`"),
            });
        }
        let kept = (bound.call.headers().keys())
            .find(|header| nika_schema::types::project::is_mcp_transport_header(header));
        if let Some(header) = kept {
            return Err(PinError::Refused {
                server: server(),
                why: format!(
                    "connection `{name}` sets `{header}` in its `headers:`, a header the MCP \
                     transport sets itself"
                ),
            });
        }
        Ok(Some(bound.clone()))
    }

    /// A session with the remote entry `config`, watching `stop` while it
    /// connects.
    fn open(
        &self,
        config: &McpServerConfig,
        stop: Option<&CancelCtx>,
    ) -> Result<Box<dyn McpSessionDyn>, PinError> {
        let Some(raw) = &config.url else {
            return Err(PinError::Unsupported {
                server: config.name.clone(),
                why: "it names no `url`: the remote connector reaches remote servers only"
                    .to_owned(),
            });
        };
        let url = vet_endpoint(config, raw)?;
        let connection = self.credential_for(config, &url)?;
        let http = match &self.run_net {
            None => client_for(&config.name, &url)?,
            Some(net) => client_within(&config.name, net.clone())?,
        };
        let session =
            RemoteSession::open_until(&config.name, &url, connection, http, self.bounds, stop)?;
        Ok(Box::new(session))
    }
}

impl McpConnectDyn for RemoteConnector {
    fn connect(&self, config: &McpServerConfig) -> Result<Box<dyn McpSessionDyn>, PinError> {
        self.open(config, None)
    }

    fn connect_until(
        &self,
        config: &McpServerConfig,
        stop: &CancelCtx,
    ) -> Result<Box<dyn McpSessionDyn>, PinError> {
        self.open(config, Some(stop))
    }
}

/// What a run lends the MCP plane for its remote servers (ADR-158 §3, §6),
/// built from the [`McpRunScope`] the runtime hands the plane: one connector
/// whose sessions each build their own client, with the SSRF floor enforced,
/// the run's declared `permits.net.http` judged on every request, one attempt
/// per request, no redirect followed, at most [`MAX_RESPONSE_BYTES`] per
/// answer, an idle guard as long as a call's deadline, and the credential of
/// each server the check bound to a connection.
pub(crate) struct McpRunContext {
    connector: RemoteConnector,
}

impl McpRunContext {
    /// The context of a run whose declared `permits.net.http` and bound
    /// credentials are `scope`'s.
    pub(crate) fn of(scope: McpRunScope) -> Self {
        Self {
            connector: RemoteConnector::for_run(
                NetBoundary::Declared(scope.net_http),
                scope.connections,
            ),
        }
    }

    /// A session with the remote entry `config`, judged first as every remote
    /// entry is, with the credential the check bound to it when it names a
    /// connection, watching `stop` while it connects.
    ///
    /// # Errors
    ///
    /// The refusals of [`RemoteSession::open_until`], and
    /// [`PinError::Refused`], [`PinError::RunUnsupported`] or
    /// [`PinError::Unresolved`] for an entry judged before any request.
    pub(crate) fn connect(
        &self,
        config: &McpServerConfig,
        stop: &CancelCtx,
    ) -> Result<Box<dyn McpSessionDyn>, PinError> {
        self.connector.connect_until(config, stop)
    }
}

/// The `tools/list` seam over one remote server for `nika mcp approve
/// <server>`: one session (initialize · every `tools/list` page), ended
/// after the answer (`DELETE` when the server gave a session). Built only
/// for an entry judged whole before any request.
pub struct RemoteMcpClient {
    config: McpServerConfig,
    endpoint: url::Url,
    connector: RemoteConnector,
    /// The project's connections, read only for an entry bound to one: its
    /// credential is resolved from them once the operator agreed.
    connections: ConnectionMap,
    /// The connection the entry is bound to, as approval names it before any
    /// request: its name, its store, its origin and its header.
    bound: Option<[String; 4]>,
}

impl RemoteMcpClient {
    /// A client over `config`, judged before any request against the
    /// connections of the project file that governs `project_dir` (read only
    /// when the entry names a connection). A bound entry's credential is not
    /// read here: [`Self::binding`] names it, and [`Self::resolve_credential`]
    /// reads it once the operator agreed to send it.
    ///
    /// # Errors
    ///
    /// [`PinError::Refused`] (NIKA-MCP-007) for an entry the URL, catalog
    /// binding or connection rules refuse · [`PinError::Unsupported`] for an
    /// entry with no `url`.
    pub fn for_project(config: &McpServerConfig, project_dir: &Path) -> Result<Self, PinError> {
        let connections = if config.connection.is_some() {
            nika_runtime::connections::discover_for(project_dir)
        } else {
            ConnectionMap::new()
        };
        let endpoint = vet_entry(config, &connections)?;
        let bound = (config.connection.as_deref()).and_then(|name| {
            let connection = connections.get(name)?;
            let header = connection.mcp.as_ref()?.header.clone();
            Some([
                name.to_owned(),
                connection.credential.describe(),
                connection.origin(),
                header,
            ])
        });
        Ok(Self {
            config: config.clone(),
            endpoint,
            connector: RemoteConnector::new(),
            connections,
            bound,
        })
    }

    /// What approval sends a server bound to a connection, named before any
    /// request, never the value: for instance, the credential of connection
    /// `api` (env `API_TOKEN`), sent to <https://mcp.example.com> in
    /// `Authorization`. `None` for a server bound to no connection.
    #[must_use]
    pub fn binding(&self) -> Option<String> {
        (self.bound.as_ref()).map(|[name, store, origin, header]| {
            format!(
                "the credential of connection `{name}` ({store}), sent to {origin} in `{header}`"
            )
        })
    }

    /// Read the bound connection's credential through the operator's
    /// resolver, as a run reads it: only once the operator agreed to send
    /// it. Nothing to read for a server bound to no connection.
    ///
    /// # Errors
    ///
    /// [`PinError::Unresolved`] (NIKA-VAR-001) when the credential does not
    /// resolve, naming the connection and its store, never a value.
    pub fn resolve_credential(&mut self) -> Result<(), PinError> {
        let Some(name) = &self.config.connection else {
            return Ok(());
        };
        let bound = nika_runtime::connections::approve_connection(&self.connections, name)
            .map_err(|why| PinError::Unresolved {
                server: self.config.name.clone(),
                why,
            })?;
        (self.connector.connections).insert(self.config.name.clone(), Ok(bound));
        Ok(())
    }

    /// The endpoint the client will contact, judged and in normal form (the
    /// WHATWG serialization: no userinfo, query or fragment), for the notice
    /// the operator reads before any request.
    #[must_use]
    pub fn endpoint(&self) -> &str {
        self.endpoint.as_str()
    }

    /// Whether the endpoint is on an exact loopback host (`localhost`,
    /// `127.x.y.z`, `::1`): a local service, which a committed registry entry
    /// may name at any port and path, so the operator confirms before any
    /// request.
    #[must_use]
    pub fn is_loopback(&self) -> bool {
        host_of(&self.endpoint)
            .is_some_and(|host| nika_types::net::is_exact_loopback_literal(&host))
    }
}

impl ToolsListDyn for RemoteMcpClient {
    fn tools_list(&self) -> Result<Vec<McpToolDef>, PinError> {
        self.connector.connect(&self.config)?.tools_list()
    }

    /// The approve receipt's first line names the endpoint and the binding,
    /// where a stdio server's names its sandbox.
    fn confinement(&self) -> Option<String> {
        let binding = (self.bound.as_ref()).map_or_else(
            || "no credential".to_owned(),
            |[name, store, _, header]| format!("connection {name} ({store}) · {header}"),
        );
        Some(format!("remote {} · {binding}", self.endpoint))
    }
}
