// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The **remote** MCP client (ADR-158 · spec 02 §Remote MCP servers): a
//! server the registry names by a URL, reached over the Streamable HTTP
//! transport at protocol revision 2025-11-25 only.
//!
//! - **The entry is judged before any request** ([`PinError::Refused`] ·
//!   NIKA-MCP-007): an `https` URL whose host is a domain name, or plain
//!   `http` on an exact loopback host; no other IP literal, no `.localhost`
//!   name, no userinfo, query or fragment. A named connection must be
//!   declared by the project file, declare an `mcp` presentation, set none
//!   of the headers the transport owns and sit on the URL's origin. A
//!   refusal never quotes the URL as written.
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
//! What reaches a remote server today, for a server with no connection:
//! `nika mcp approve` ([`RemoteMcpClient`], a client bounded to the entry's
//! own host), and a run (`McpRunContext`, a client per session, bounded by
//! the run's declared `permits.net.http`). A connection-bound server is refused
//! until its credential is sent.

mod session;
mod wire;

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod run_tests;
#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod test_server;
#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests;

use std::path::Path;
use std::time::Duration;

use nika_check::ConnectionMap;
use nika_http::{HttpConfig, NetBoundary, ReqwestHttp, SsrfMode};
use nika_kernel::CancelCtx;
use nika_runtime::McpRunScope;

use crate::client::{McpServerConfig, ToolsListDyn};
use crate::pin::{McpToolDef, PinError};
use crate::session::{DEFAULT_CALL_TIMEOUT, DEFAULT_TIMEOUT, McpConnectDyn, McpSessionDyn};

use session::{Bounds, RemoteSession};

/// The headers the MCP transport sets on every request, which a connection
/// bound to a server may not set in its `headers:` (spec 02 · names compared
/// in any case, `_` read as `-`).
const TRANSPORT_HEADERS: &[&str] = &[
    "mcp-session-id",
    "mcp-protocol-version",
    "accept",
    "content-type",
];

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
    let refused = |why: String| PinError::Refused {
        server: server.to_owned(),
        why,
    };
    let url =
        url::Url::parse(raw).map_err(|_| refused("its `url` is not an absolute URL".to_owned()))?;
    if !matches!(url.scheme(), "https" | "http") {
        return Err(refused(
            "its `url` is not https: a remote server is reached over https (plain http only on \
             an exact loopback host)"
                .to_owned(),
        ));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(refused(
            "its `url` carries userinfo: a credential reaches a server only through a connection"
                .to_owned(),
        ));
    }
    if url.query().is_some() {
        return Err(refused(
            "its `url` carries a query: a credential reaches a server only through a connection"
                .to_owned(),
        ));
    }
    if url.fragment().is_some() {
        return Err(refused("its `url` carries a fragment".to_owned()));
    }
    let Some(host) = host_of(&url) else {
        return Err(refused("its `url` names no host".to_owned()));
    };
    let loopback = nika_types::net::is_exact_loopback_literal(&host);
    let literal = matches!(url.host(), Some(url::Host::Ipv4(_) | url::Host::Ipv6(_)));
    if literal && !loopback {
        return Err(refused(format!(
            "its host `{host}` is an IP literal: a remote server is named by a domain name (an \
             exact loopback address excepted)"
        )));
    }
    if !loopback && host.to_ascii_lowercase().ends_with(".localhost") {
        return Err(refused(format!(
            "its host `{host}` is a `.localhost` name: only the exact loopback host `localhost` \
             is admitted"
        )));
    }
    if url.scheme() == "http" && !loopback {
        return Err(refused(format!(
            "its `url` is plain http on `{host}`: plain http is admitted only on an exact \
             loopback host"
        )));
    }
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

/// Judge a remote entry whole before any request (NIKA-MCP-007): its URL
/// ([`vet_url`]), then the connection it names, against the connections of
/// the project file that governs the call (`connections`).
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
    let url = vet_url(&config.name, raw)?;
    if let Some(name) = &config.connection {
        vet_connection(&config.name, &url, name, connections)?;
    }
    Ok(url)
}

/// The connection rules of a bound entry: declared by the project file, an
/// `mcp` presentation, none of the transport's headers, the URL's origin.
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
    if connection.mcp.is_none() {
        return Err(refused(format!(
            "connection `{name}` declares no `mcp` presentation (`mcp: {{ header: …, scheme: … }}`), \
             so it cannot authenticate an MCP server"
        )));
    }
    if let Some(header) = (connection.headers.keys()).find(|header| is_transport_header(header)) {
        return Err(refused(format!(
            "connection `{name}` sets `{header}` in its `headers:`, a header the MCP transport \
             sets itself"
        )));
    }
    let origin = url.origin().ascii_serialization();
    if origin != connection.origin() {
        return Err(refused(format!(
            "its origin {origin} is not the origin {} of connection `{name}`",
            connection.origin()
        )));
    }
    Ok(())
}

/// Whether `name` is a header the MCP transport sets itself.
fn is_transport_header(name: &str) -> bool {
    let name = name.trim().to_ascii_lowercase().replace('_', "-");
    TRANSPORT_HEADERS.contains(&name.as_str())
}

/// A remote entry bound to a connection is refused honestly
/// ([`PinError::Unsupported`] · NIKA-MCP-001) until its credential is sent:
/// it is never reached without it.
///
/// # Errors
///
/// [`PinError::Unsupported`] for an entry that names a connection.
pub(crate) fn refuse_bound(config: &McpServerConfig) -> Result<(), PinError> {
    match &config.connection {
        None => Ok(()),
        // Later step (ADR-158 §4): resolve the connection's credential through the run's
        // resolver and present it (`mcp` presentation) on every request of the session, then
        // lift this refusal.
        Some(name) => Err(PinError::Unsupported {
            server: config.name.clone(),
            why: format!(
                "it is bound to connection `{name}`, whose credential this build does not send \
                 yet: only a remote server with no connection is reached today"
            ),
        }),
    }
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
}

impl RemoteConnector {
    /// The default bounds: 15 s per `initialize` and `tools/list` reply, the
    /// whole connect within [`CONNECT_TIMEOUT`], 120 s per `tools/call`
    /// (ADR-158 §8).
    pub(crate) fn new() -> Self {
        Self {
            bounds: Bounds::new(DEFAULT_TIMEOUT, DEFAULT_CALL_TIMEOUT),
            run_net: None,
        }
    }

    /// A run's connector: each session builds its own client, judged on
    /// every request against the run's declared `permits.net.http` (`net`),
    /// as a fetch to that host is (ADR-158 §6).
    fn for_run(net: NetBoundary) -> Self {
        Self {
            run_net: Some(net),
            ..Self::new()
        }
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
        let url = vet_url(&config.name, raw)?;
        let http = match &self.run_net {
            None => {
                refuse_bound(config)?;
                client_for(&config.name, &url)?
            }
            Some(net) => {
                refuse_bound_at_run(config)?;
                client_within(&config.name, net.clone())?
            }
        };
        let session = RemoteSession::open_until(
            &config.name,
            &url,
            config.connection.clone(),
            http,
            self.bounds,
            stop,
        )?;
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

/// A connection-bound entry at run ([`PinError::RunUnsupported`]): a run
/// does not reach it until its credential is sent.
fn refuse_bound_at_run(config: &McpServerConfig) -> Result<(), PinError> {
    match &config.connection {
        None => Ok(()),
        Some(name) => Err(PinError::RunUnsupported {
            server: config.name.clone(),
            why: format!(
                "it is bound to connection `{name}`, whose credential this build does not send"
            ),
        }),
    }
}

/// What a run lends the MCP plane for its remote servers (ADR-158 §3, §6),
/// built from the [`McpRunScope`] the runtime hands the plane: one connector
/// whose sessions each build their own client, with the SSRF floor enforced,
/// the run's declared `permits.net.http` judged on every request, one attempt
/// per request, no redirect followed, at most [`MAX_RESPONSE_BYTES`] per
/// answer, and an idle guard as long as a call's deadline.
pub(crate) struct McpRunContext {
    connector: RemoteConnector,
}

impl McpRunContext {
    /// The context of a run whose declared `permits.net.http` is `scope`'s.
    pub(crate) fn of(scope: McpRunScope) -> Self {
        Self {
            connector: RemoteConnector::for_run(NetBoundary::Declared(scope.net_http)),
        }
    }

    /// A session with the remote entry `config`, judged first as every remote
    /// entry is (a connection-bound entry stays refused), watching `stop`
    /// while it connects.
    ///
    /// # Errors
    ///
    /// The refusals of [`RemoteSession::open_until`], and
    /// [`PinError::Refused`] or [`PinError::RunUnsupported`] for an entry
    /// judged before any request.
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
}

impl RemoteMcpClient {
    /// A client over `config`, judged before any request against the
    /// connections of the project file that governs `project_dir` (read only
    /// when the entry names a connection).
    ///
    /// # Errors
    ///
    /// [`PinError::Refused`] (NIKA-MCP-007) for an entry the URL or
    /// connection rules refuse · [`PinError::Unsupported`] for an entry with
    /// no `url`, or one bound to a connection (its credential is not sent
    /// yet).
    pub fn for_project(config: &McpServerConfig, project_dir: &Path) -> Result<Self, PinError> {
        let connections = if config.connection.is_some() {
            nika_runtime::connections::discover_for(project_dir)
        } else {
            ConnectionMap::new()
        };
        let endpoint = vet_entry(config, &connections)?;
        refuse_bound(config)?;
        Ok(Self {
            config: config.clone(),
            endpoint,
            connector: RemoteConnector::new(),
        })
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
        Some(format!("remote {} · no credential", self.endpoint))
    }
}
