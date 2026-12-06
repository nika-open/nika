// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A remote MCP server bound to a project connection, at check (ADR-158 §1, §6, §9).
//!
//! The registry names a remote server by its `url` and, optionally, the project connection whose
//! credential authenticates it. The composed check reads the registry and hands this lane one
//! [`McpReach`] per task and server it reaches. Each one's `url` is judged by the URL rules
//! first, bound to a connection or not (`NIKA-MCP-007`), then the catalog entry it binds for its
//! price, whose remote URLs must include it (`NIKA-MCP-007` · ADR-159); a refused entry does not
//! hide the refusal of the connection the entry names, and binds nothing. For each one bound to
//! a connection, the lane:
//!
//! - judges the entry as the run judges it before any request (`NIKA-MCP-007`): the connection
//!   is declared, has an `mcp` presentation, sets none of the headers the MCP transport sets, and
//!   shares the server URL's origin;
//! - requires a `permits.net.http` entry equal to the connection's host, where the bare `*` does
//!   not count (`NIKA-AUTH-012`);
//! - records the binding the human reads before the run;
//! - names the tasks whose tool reads private data by the connection's default (the trifecta's
//!   leg ①).
//!
//! The reaches ride the report, so a gate that reads no file (the run's trust gate) re-derives
//! the same lane from them, as it does with the declared MCP tool roles.

use std::collections::BTreeSet;

use nika_vocab::project::{Connection, MCP_ENTRY_CODE, NotRead, mcp_binding_refusal};

use super::{
    BINDING_CODE, ConnectionBinding, ConnectionFinding, ConnectionMap, PROJECT_CODE, host_key,
};

/// One remote MCP server a task reaches, as the registry the composed check read names it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct McpReach {
    /// The task.
    pub task: String,
    /// The server's name in the registry.
    pub server: String,
    /// Where the server's requests go: the origin and path of its `url`, never its userinfo,
    /// query or fragment.
    pub endpoint: String,
    /// Why the URL rules refuse the server's `url` (`NIKA-MCP-007` before any request), when they
    /// do: the rule, never the URL as written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url_refusal: Option<String>,
    /// Why the catalog entry the server's entry binds for its price cannot price it at its `url`
    /// (`NIKA-MCP-007` before any request · ADR-159), when it cannot: an entry the engine's
    /// catalog does not hold, or one whose remote URLs do not include the `url`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalog_refusal: Option<String>,
    /// The project connection the server's entry names, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connection: Option<String>,
    /// Whether every tool the task may call on the server carries a role the operator declared
    /// at approve, the empty list included. A declared role decides the private-read leg; the
    /// connection's `reads_private` decides it otherwise.
    pub roles_declared: bool,
}

impl McpReach {
    /// A reach of `task` to the remote server `server` at `endpoint`, bound to no connection, its
    /// tools' roles undeclared, its `url` and its catalog binding admitted (INV-019 · `new()` on
    /// every `#[non_exhaustive]` struct).
    #[must_use]
    pub fn new(
        task: impl Into<String>,
        server: impl Into<String>,
        endpoint: impl Into<String>,
    ) -> Self {
        Self {
            task: task.into(),
            server: server.into(),
            endpoint: endpoint.into(),
            url_refusal: None,
            catalog_refusal: None,
            connection: None,
            roles_declared: false,
        }
    }

    /// The same reach, its server bound to the project connection `connection` (`None`: to no
    /// connection).
    #[must_use]
    pub fn bound_to(mut self, connection: Option<String>) -> Self {
        self.connection = connection;
        self
    }

    /// The same reach, `declared` saying whether every tool the task may call on the server
    /// carries a role the operator declared at approve.
    #[must_use]
    pub fn with_roles_declared(mut self, declared: bool) -> Self {
        self.roles_declared = declared;
        self
    }

    /// The same reach, `refusal` saying why the URL rules refuse the server's `url` (`None`:
    /// they admit it).
    #[must_use]
    pub fn with_url_refusal(mut self, refusal: Option<String>) -> Self {
        self.url_refusal = refusal;
        self
    }

    /// The same reach, `refusal` saying why the catalog entry the server's entry binds cannot
    /// price it at its `url` (`None`: it binds none, or one that can).
    #[must_use]
    pub fn with_catalog_refusal(mut self, refusal: Option<String>) -> Self {
        self.catalog_refusal = refusal;
        self
    }
}

/// The fix of an entry whose `url` the URL rules refuse.
const URL_FIX: &str = "fix the entry's `url` in .nika/mcp_servers.json: an https URL on a domain \
                       name (plain http only on an exact loopback host), with no userinfo, query \
                       or fragment";

/// The fix of an entry whose catalog binding cannot price it.
const CATALOG_FIX: &str = "bind the entry's `catalog` in .nika/mcp_servers.json to a catalog entry \
                           whose remote URLs include its `url`, or remove the field: the server \
                           then reads unpriced";

/// The fix of an entry the connection cannot authenticate.
const ENTRY_FIX: &str = "bind the server to a connection that shares its origin, declares \
                         `mcp: { header, scheme }`, and sets none of Accept, Content-Type, \
                         MCP-Protocol-Version or Mcp-Session-Id in its headers:";

/// Every refusal of a reach, and the binding of each one the connection can authenticate: its
/// `url` by the URL rules, bound to a connection or not, then its catalog binding; the connection
/// it is bound to, whose own refusal (a refused or unread project file, a connection it does not
/// declare) a refused entry does not hide, both being reported; then what the binding would send
/// (its origin, presentation and host grant), judged only beside an entry the rules admit, since
/// the run sends nothing to one they refuse. `permitted` holds the hosts `permits.net.http` names
/// exactly; it is `None` with no `permits:` block, where `NIKA-AUTH-006` refuses first.
pub(super) fn scan(
    map: &ConnectionMap,
    reaches: &[McpReach],
    permitted: Option<&BTreeSet<String>>,
) -> (Vec<ConnectionFinding>, Vec<ConnectionBinding>) {
    let mut findings = Vec::new();
    let mut bindings = Vec::new();
    for reach in reaches {
        // The URL rules, then the catalog binding, judge every remote entry, bound to a
        // connection or not; the connection's own refusal does not depend on either, so it is
        // reported beside.
        let refused = (reach.url_refusal.as_ref().map(|why| (why, URL_FIX)))
            .or_else(|| (reach.catalog_refusal.as_ref()).map(|why| (why, CATALOG_FIX)));
        if let Some((why, fix)) = refused {
            findings.push(ConnectionFinding::at_task(
                reach.task.clone(),
                MCP_ENTRY_CODE,
                format!("MCP server `{}`: {why}", reach.server),
                fix.to_owned(),
            ));
            if let Some(name) = reach.connection.as_deref()
                && let Err(finding) = declared(map, reach, name)
            {
                findings.push(finding);
            }
            continue;
        }
        let Some(name) = reach.connection.as_deref() else {
            continue;
        };
        let (name, connection) = match bound(map, reach, name) {
            Ok(found) => found,
            Err(finding) => {
                findings.push(finding);
                continue;
            }
        };
        let host = host_key(connection.base_url.host_str().unwrap_or_default());
        if let Some(permitted) = permitted
            && !permitted.contains(&host)
        {
            findings.push(ConnectionFinding::at_task(
                reach.task.clone(),
                BINDING_CODE,
                format!(
                    "the connection `{name}` sends its credential to `{host}` with every request \
                     to MCP server `{}`, and permits.net.http does not name that host",
                    reach.server
                ),
                format!(
                    "add \"{host}\" to permits.net.http · the bare `*` does not bind a credential"
                ),
            ));
        }
        let header = (connection.mcp.as_ref())
            .map(|presentation| presentation.header.clone())
            .unwrap_or_default();
        let project_file = map.project_file().unwrap_or_default();
        bindings.push(
            ConnectionBinding::of(&reach.task, (name, connection), project_file, header)
                .on_server(&reach.server),
        );
    }
    (findings, bindings)
}

/// The connection `name` a reach is bound to, judged as the run judges the server's entry before
/// any request, or the finding that says why it cannot authenticate the server.
fn bound<'m>(
    map: &'m ConnectionMap,
    reach: &McpReach,
    name: &str,
) -> Result<(&'m str, &'m Connection), ConnectionFinding> {
    let (key, connection) = declared(map, reach, name)?;
    let refusal = url::Url::parse(&reach.endpoint).map_or_else(
        |err| Some(format!("its `url` does not parse: {err}")),
        |url| mcp_binding_refusal(key, connection, &url),
    );
    if let Some(why) = refusal {
        return Err(ConnectionFinding::at_task(
            reach.task.clone(),
            MCP_ENTRY_CODE,
            format!("MCP server `{}`: {why}", reach.server),
            ENTRY_FIX.to_owned(),
        ));
    }
    Ok((key, connection))
}

/// The connection `name` a reach is bound to, as the project gives it, or the finding that says
/// why it cannot: its project file is refused or not read, or it does not declare the
/// connection. This does not depend on the server's `url`.
fn declared<'m>(
    map: &'m ConnectionMap,
    reach: &McpReach,
    name: &str,
) -> Result<(&'m str, &'m Connection), ConnectionFinding> {
    let what = format!(
        "MCP server `{}` is bound to connection `{name}`",
        reach.server
    );
    let refuse = |code: &'static str, detail: String, fix: &str| {
        ConnectionFinding::at_task(reach.task.clone(), code, detail, fix.to_owned())
    };
    if let Some(why) = map.refusal() {
        return Err(refuse(
            PROJECT_CODE,
            format!(
                "{what}, and the project file {} is refused: {why}",
                map.project_file().unwrap_or("nika.yaml")
            ),
            "fix nika.yaml, then check again",
        ));
    }
    let Some((key, connection)) = map.connections().get_key_value(name) else {
        return Err(match map.unread_reason() {
            // A child binds no connection: the binding's own refusal, whatever its permits.
            Some(why @ NotRead::Child) => refuse(
                BINDING_CODE,
                format!("{what} — {}", why.detail()),
                "call the server from the parent workflow, and pass the child what it needs",
            ),
            Some(why) => refuse(
                MCP_ENTRY_CODE,
                format!("{what} — {}", why.detail()),
                why.fix(),
            ),
            None if map.has_project() => refuse(
                MCP_ENTRY_CODE,
                format!(
                    "{what}, and {} does not declare it",
                    map.project_file().unwrap_or("nika.yaml")
                ),
                "declare it under connections: in nika.yaml, or bind the server to a connection \
                 the project declares",
            ),
            None => refuse(
                MCP_ENTRY_CODE,
                format!("{what}, and no project file is reachable from the workflow's directory"),
                "add a nika.yaml beside the workflow, or above it, that declares the connection",
            ),
        });
    };
    Ok((key.as_str(), connection))
}

/// The tasks a reach bound to a connection arms on the private-read leg (ADR-158 §6): a tool
/// with no role the operator declared reads what the connection's key unlocks, which is private
/// unless the connection says `reads_private: false`. A declared role, the empty list included,
/// decides instead, through the role map.
pub(super) fn private_readers(map: &ConnectionMap, reaches: &[McpReach]) -> BTreeSet<String> {
    (reaches.iter())
        .filter(|reach| !reach.roles_declared)
        .filter(|reach| {
            (reach.connection.as_deref())
                .and_then(|name| map.get(name))
                .is_some_and(|connection| connection.reads_private)
        })
        .map(|reach| reach.task.clone())
        .collect()
}
