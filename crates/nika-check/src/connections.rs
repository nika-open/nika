// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Project connections at check (ADR-157 · spec 01 §connections · 10 §connections · stdlib
//! §`nika:fetch` · Connections).
//!
//! A `nika:fetch` that names `connection` calls the project's API with a credential the workflow
//! never holds. This lane judges what only a connection fetch has (its arguments, its literal
//! path, the headers the transport keeps, the declared binding of the credential to its host) and
//! records each binding for the report. Every other lane judges the request through
//! [`lower`]: a copy of the workflow in which each usable connection fetch carries the `url` it
//! resolves to, so the host, the path and the flow are read as for any fetch.
//!
//! A remote MCP server bound to a connection is judged here too ([`mcp`]): its entry, its host's
//! grant, its binding and the private-read leg its tools arm (ADR-158).

mod mcp;

use std::collections::{BTreeMap, BTreeSet};

use nika_schema::raw::{RawAction, RawWorkflow};
use nika_vocab::project::{Connection, MCP_ENTRY_CODE, NotRead, is_kept_header};
pub use nika_vocab::project::{
    ConnectionBinding, ConnectionFinding, ConnectionMap, ConnectionOffer,
};
pub(crate) use nika_vocab::project::{Secrets, env_reaches, secret_reaches};
use nika_vocab::project::{
    engine_folder_write_reaches, grant_reaches, proc_grant_reaches, project_write_reaches,
};

pub use mcp::McpReach;

/// A connection argument `nika:fetch` cannot use (stdlib §`nika:fetch` · the arguments).
pub(crate) const ARGUMENT_CODE: &str = "NIKA-BUILTIN-FETCH-002";
/// A connection request leaves its connection (its path, here; a redirect, at run).
pub(crate) const LEAVES_CODE: &str = "NIKA-SEC-017";
/// A connection fetch sets a header the transport keeps for itself.
pub(crate) const KEPT_HEADER_CODE: &str = "NIKA-SEC-018";
/// No `permits.net.http` entry equal to the connection's base host.
pub(crate) const BINDING_CODE: &str = nika_vocab::project::STORE_CODE;
/// The project file that declares the connections is refused.
pub(crate) const PROJECT_CODE: &str = "NIKA-PARSE-029";

/// A connection fetch of a task: its task id and its `args` object.
fn connection_fetches(
    wf: &RawWorkflow,
) -> impl Iterator<Item = (&str, &serde_json::Map<String, serde_json::Value>)> {
    wf.tasks.iter().filter_map(|task| {
        let RawAction::Invoke(invoke) = &task.value.action else {
            return None;
        };
        if invoke.tool().map(|t| t.value.as_str()) != Some("nika:fetch") {
            return None;
        }
        let args = invoke.args.as_ref()?.value.as_object()?;
        args.contains_key("connection")
            .then_some((task.value.id.value.as_str(), args))
    })
}

/// The connection a fetch can use, or the refusal that says why it cannot.
fn usable<'m>(
    map: &'m ConnectionMap,
    task: &str,
    args: &serde_json::Map<String, serde_json::Value>,
) -> Result<(&'m str, &'m Connection, String), ConnectionFinding> {
    let refuse = |detail: String, fix: &str| {
        ConnectionFinding::at_task(task.to_owned(), ARGUMENT_CODE, detail, fix.to_owned())
    };
    let Some(name) = args.get("connection").and_then(serde_json::Value::as_str) else {
        return Err(refuse(
            "`connection:` must be the name of a project connection".to_owned(),
            "connection: api — a name declared under connections: in nika.yaml",
        ));
    };
    if args.contains_key("url") {
        return Err(refuse(
            format!("`connection: {name}` and `url:` are exclusive"),
            "drop url: — a connection takes a path, and its base URL is the project's",
        ));
    }
    if args.contains_key("traverse") {
        return Err(refuse(
            format!("`connection: {name}` does not crawl"),
            "drop traverse:, or crawl a public site with url:",
        ));
    }
    let Some(path) = args.get("path").and_then(serde_json::Value::as_str) else {
        return Err(refuse(
            format!("`connection: {name}` needs a `path:`"),
            "path: \"/search\" — the path to call under the connection's base URL",
        ));
    };
    if !path.starts_with('/') {
        return Err(refuse(
            format!("`path: {path}` does not start with a literal `/`"),
            "start the path with `/`, then template what follows: path: \"/items/${{ with.id }}\"",
        ));
    }
    if let Some(why) = map.refusal() {
        return Err(ConnectionFinding::at_task(
            task.to_owned(),
            PROJECT_CODE,
            format!(
                "`connection: {name}` but the project file {} is refused: {why}",
                map.project_file().unwrap_or("nika.yaml")
            ),
            "fix nika.yaml, then check again".to_owned(),
        ));
    }
    let Some((key, connection)) = map.connections().get_key_value(name) else {
        return Err(if let Some(why) = map.unread_reason() {
            // A child binds no connection: the binding's own refusal, whatever its permits.
            let code = if why == NotRead::Child {
                BINDING_CODE
            } else {
                ARGUMENT_CODE
            };
            ConnectionFinding::at_task(
                task.to_owned(),
                code,
                format!("`connection: {name}` — {}", why.detail()),
                why.fix().to_owned(),
            )
        } else if map.has_project() {
            refuse(
                format!("the project declares no connection `{name}`"),
                "declare it under connections: in nika.yaml, or name one it declares",
            )
        } else {
            refuse(
                format!(
                    "`connection: {name}` but no project file is reachable from the workflow's directory"
                ),
                "add a nika.yaml beside the workflow, or above it, that declares the connection",
            )
        });
    };
    if connection.http.is_none() {
        return Err(refuse(
            format!("the connection `{name}` presents its credential to MCP only"),
            "give it an http: { header } presentation in nika.yaml",
        ));
    }
    Ok((key.as_str(), connection, path.to_owned()))
}

/// The host of a `permits.net.http` entry, read by the WHATWG host parser the transport connects
/// with (lowercase, IDNA to punycode, no trailing dot). `None` for the bare `*` and anything that
/// is not a host.
fn permit_host(entry: &str) -> Option<String> {
    if entry.contains('*') {
        return None;
    }
    // An IPv6 literal may be written without its brackets; the URL parser needs them.
    let bracketed = match entry.parse::<std::net::Ipv6Addr>() {
        Ok(_) => format!("[{entry}]"),
        Err(_) => entry.to_owned(),
    };
    let url = url::Url::parse(&format!("https://{bracketed}/")).ok()?;
    url.host_str().map(host_key)
}

/// One form for a host on every side of a comparison: the WHATWG serialization without the
/// brackets of an IPv6 literal and without a trailing dot.
fn host_key(host: &str) -> String {
    host.trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_owned()
}

/// Whether two header names are one: compared without regard to case, `_` read as `-`.
fn same_header(a: &str, b: &str) -> bool {
    a.replace('_', "-")
        .eq_ignore_ascii_case(&b.replace('_', "-"))
}

/// The hosts `permits.net.http` names exactly, in the form [`host_key`] compares; `None` with no
/// `permits:` block. The bare `*` and a glob name none: they do not bind a credential.
fn permitted_hosts(wf: &RawWorkflow) -> Option<BTreeSet<String>> {
    wf.permits.as_ref().map(|permits| {
        permits
            .value
            .net
            .iter()
            .flat_map(|net| net.http.iter())
            .filter_map(|entry| permit_host(entry))
            .collect()
    })
}

/// Every refusal of a connection fetch, and the binding of each one that can be used.
#[must_use]
pub(crate) fn scan(
    wf: &RawWorkflow,
    map: &ConnectionMap,
) -> (Vec<ConnectionFinding>, Vec<ConnectionBinding>) {
    let mut findings = Vec::new();
    let mut bindings = Vec::new();
    let permitted = permitted_hosts(wf);
    for (task, args) in connection_fetches(wf) {
        let (name, connection, path) = match usable(map, task, args) {
            Ok(found) => found,
            Err(finding) => {
                findings.push(finding);
                continue;
            }
        };
        let presentation = connection.http.as_ref();
        let header = presentation.map(|p| p.header.clone()).unwrap_or_default();
        if !path.contains("${{")
            && let Err(why) = connection.resolve(&path)
        {
            findings.push(ConnectionFinding::at_task(
                task.to_owned(),
                LEAVES_CODE,
                format!("`path: {path}` — {why}"),
                format!(
                    "keep the path under {} · a credential is sent only to its connection's origin",
                    connection.base_url
                ),
            ));
        }
        for written in args
            .get("headers")
            .and_then(serde_json::Value::as_object)
            .into_iter()
            .flat_map(|headers| headers.keys())
        {
            let who = if is_kept_header(written) || same_header(written, &header) {
                "the transport on a connection request"
            } else if connection
                .headers
                .keys()
                .any(|operator| same_header(operator, written))
            {
                "the connection's operator · an author header never overrides it"
            } else {
                continue;
            };
            findings.push(ConnectionFinding::at_task(
                task.to_owned(),
                KEPT_HEADER_CODE,
                format!("`headers.{written}` is set by {who}"),
                "drop the header · the transport adds the credential and the \
                      connection's own headers itself"
                    .to_owned(),
            ));
        }
        let host = host_key(connection.base_url.host_str().unwrap_or_default());
        // With no `permits:` block at all, NIKA-AUTH-006 refuses first: no second refusal here.
        if let Some(permitted) = &permitted
            && !permitted.contains(&host)
        {
            findings.push(ConnectionFinding::at_task(task.to_owned(), BINDING_CODE, format!(
                    "the connection `{name}` sends its credential to `{host}`, which permits.net.http does not name"
                ), format!(
                    "add \"{host}\" to permits.net.http · the bare `*` does not bind a credential"
                )));
        }
        bindings.push(ConnectionBinding::of(
            task,
            (name, connection),
            map.project_file().unwrap_or_default(),
            header,
        ));
    }
    (findings, bindings)
}

/// The workflow every other lane judges: each usable connection fetch carries the `url` its path
/// resolves to (the base URL, without its trailing `/`, then the path, templates kept), so its
/// host, path and flow are read as for any fetch. `None` when no fetch names a usable connection.
#[must_use]
pub(crate) fn lower(wf: &RawWorkflow, map: &ConnectionMap) -> Option<RawWorkflow> {
    let lowered: BTreeMap<String, String> = connection_fetches(wf)
        .filter_map(|(task, args)| {
            let (_, connection, path) = usable(map, task, args).ok()?;
            let base = connection.base_url.as_str().trim_end_matches('/');
            Some((task.to_owned(), format!("{base}{path}")))
        })
        .collect();
    if lowered.is_empty() {
        return None;
    }
    let mut copy = wf.clone();
    for task in &mut copy.tasks {
        let Some(url) = lowered.get(&task.value.id.value) else {
            continue;
        };
        if let RawAction::Invoke(invoke) = &mut task.value.action
            && let Some(args) = invoke.args.as_mut()
            && let Some(object) = args.value.as_object_mut()
        {
            object.insert("url".to_owned(), serde_json::Value::String(url.clone()));
        }
    }
    Some(copy)
}

/// The fetches a connection would serve ([`ConnectionOffer`]): no `connection:`, a `${{ secrets }}`
/// in a header, and a literal `https` host.
fn offers(wf: &RawWorkflow, map: &ConnectionMap) -> Vec<ConnectionOffer> {
    let permitted: BTreeSet<String> = (wf.permits.iter())
        .flat_map(|permits| permits.value.net.iter().flat_map(|net| net.http.iter()))
        .filter_map(|entry| permit_host(entry))
        .collect();
    wf.tasks
        .iter()
        .filter_map(|task| {
            let RawAction::Invoke(invoke) = &task.value.action else {
                return None;
            };
            if invoke.tool().map(|t| t.value.as_str()) != Some("nika:fetch") {
                return None;
            }
            let args = invoke.args.as_ref()?.value.as_object()?;
            if args.contains_key("connection") {
                return None;
            }
            let secret_header = (args.get("headers").and_then(serde_json::Value::as_object))
                .is_some_and(|headers| {
                    headers
                        .values()
                        .any(|v| v.as_str().is_some_and(|v| v.contains("secrets.")))
                });
            let url = url::Url::parse(args.get("url")?.as_str()?).ok()?;
            if !secret_header || url.scheme() != "https" {
                return None;
            }
            let host = host_key(url.host_str()?);
            let connection = (map.connections().iter())
                .find(|(_, c)| c.base_url.host_str().map(host_key).as_deref() == Some(&*host))
                .map(|(name, _)| name.clone());
            let permit_missing = !permitted.contains(&host);
            Some(ConnectionOffer::new(
                task.value.id.value.clone(),
                host,
                connection,
                permit_missing,
            ))
        })
        .collect()
}

/// The tasks whose connection fetch reads private data: what the key unlocks is private unless
/// the project's operator declared `reads_private: false` (the trifecta's leg ①).
#[must_use]
pub(crate) fn private_readers(wf: &RawWorkflow, map: &ConnectionMap) -> BTreeSet<String> {
    connection_fetches(wf)
        .filter_map(|(task, args)| {
            let (_, connection, _) = usable(map, task, args).ok()?;
            connection.reads_private.then(|| task.to_owned())
        })
        .collect()
}

/// What the connection lane hands the report: its refusals, its bindings, the tasks whose fetch
/// or remote MCP tool reads private data (the trifecta's leg ①, which the run's admission
/// re-judges), and the remote MCP servers the tasks reach.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct ConnectionLane {
    /// Every refusal of a connection fetch.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub connection_findings: Vec<ConnectionFinding>,
    /// Where each usable connection fetch sends a credential.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub connection_bindings: Vec<ConnectionBinding>,
    /// The tasks whose connection reads private data: a connection fetch, or a call to a remote
    /// MCP server bound to a connection whose tool has no declared role.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub connection_readers: BTreeSet<String>,
    /// The fetches a connection would serve: each `nika:fetch` that sends a secret in a header to
    /// a literal host, with the project connection whose origin is that host when one is
    /// declared. A secret leak carried by such a fetch's response offers the connection first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub connection_offers: Vec<ConnectionOffer>,
    /// Each remote MCP server a task reaches, as the registry the composed check read names it
    /// (ADR-158 §9): the input the lane judged a bound one from, and what JOURNEY shows.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub mcp_reaches: Vec<McpReach>,
}

/// The workflow's own authority reaching a connection's credential store (ADR-157 · AUTH-012):
/// a `secrets:` entry that names the store of any connection the project declares, bound by
/// this workflow or not, a `permits.env` name that is a connection's env key, and a
/// `permits.fs.read` or `permits.fs.write` grant that covers a connection's credential file. A
/// grant is read as the operator's machine reads it: a relative path from the project's
/// directory, `~/` against the operator's home, any letter case (it fails closed on a
/// case-sensitive volume), and the credential at its canonical path too. The run judges by file
/// identity again. Each finding names the site it judged.
fn store_reaches(
    wf: &RawWorkflow,
    map: &ConnectionMap,
    reaches: &[McpReach],
) -> Vec<ConnectionFinding> {
    let mut out = secret_reaches(map, &wf.secrets, "");
    out.extend(mcp_beside_file(wf, map, reaches));
    let Some(permits) = wf.permits.as_ref().map(|p| &p.value) else {
        return out;
    };
    out.extend(env_reaches(map, permits.env_passthrough(), ""));
    out.extend(fs_grant_reaches(map, (permits, runs_exec(wf)), ""));
    out
}

/// Whether `wf` runs an `exec:` task: what arms the `/proc` rule of [`fs_grant_reaches`].
pub(crate) fn runs_exec(wf: &RawWorkflow) -> bool {
    wf.tasks
        .iter()
        .any(|task| matches!(task.value.action, RawAction::Exec(_)))
}

/// The `permits.fs` grants of a workflow (`child` empty) or of the child workflow `child`, judged
/// against the root project's connections by one rule set (ADR-157 · AUTH-012): a grant over a
/// connection's credential file, a write grant over a project file that declares connections or
/// over the project's MCP files, a write grant that reaches the engine's own folder in the home
/// (`~/.nika`), and, when the workflow runs an `exec:` (`runs_exec`), a grant whose jail would
/// bind `/proc` while a connection reads the environment. A child's finding
/// names it at its site (`permits.fs.write of <child>`).
pub(crate) fn fs_grant_reaches(
    map: &ConnectionMap,
    (permits, runs_exec): (&nika_cap::Permits, bool),
    child: &str,
) -> Vec<ConnectionFinding> {
    let mut out = Vec::new();
    if runs_exec {
        out.extend(proc_grant_reaches(permits, map, child));
    }
    out.extend(grant_reaches(permits, map, child));
    out.extend(project_write_reaches(permits, map, child));
    out.extend(engine_folder_write_reaches(permits, map, child));
    out
}

/// Each `(task, server)` where a task may start an MCP server: an `invoke:` of an
/// `mcp:<server>/<tool>`, an `agent:` tool entry under `mcp:` (a glob included, its server part
/// as written), and an `agent:` tool entry that may admit an `mcp:` tool without naming one
/// (`**`) in a whitelist that may still admit one, whose server part is `*`. A stdio server runs
/// in a jail that binds the whole project folder, read and write; telling a remote server apart
/// takes the registry, which the caller reads. Check and run share this one scan.
#[must_use]
pub fn mcp_server_sites(wf: &RawWorkflow) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for task in &wf.tasks {
        let id = task.value.id.value.as_str();
        let (tools, list): (Vec<&str>, Option<nika_cap::ToolWhitelist>) = match &task.value.action {
            RawAction::Invoke(a) => (
                a.tool().map(|t| t.value.as_str()).into_iter().collect(),
                None,
            ),
            RawAction::Agent(a) => (
                a.tools.iter().map(|t| t.value.as_str()).collect(),
                Some(crate::trifecta::agent_whitelist(&a.tools)),
            ),
            _ => (Vec::new(), None),
        };
        out.extend(
            (tools.into_iter())
                .filter_map(|tool| site_server(tool, list.as_ref()))
                .map(|s| (id.to_owned(), s)),
        );
    }
    out
}

/// The server part of one tool entry that may start an MCP server: the part of an
/// `mcp:<server>/<tool>` entry before its `/`, as written, or `*` for an entry outside `mcp:` of
/// an `agent:` whitelist (`list`) when the runtime's whitelist matcher says both the entry and
/// the whole list may still admit an `mcp:` tool: `["**", "!mcp:**"]` admits none.
fn site_server(tool: &str, list: Option<&nika_cap::ToolWhitelist>) -> Option<String> {
    if let Some(rest) = tool.strip_prefix("mcp:") {
        return Some(
            rest.split_once('/')
                .map_or(rest, |(server, _)| server)
                .to_owned(),
        );
    }
    let list = list?;
    (nika_cap::ToolWhitelist::new([tool]).may_admit_prefixed("mcp:")
        && list.may_admit_prefixed("mcp:"))
    .then(|| "*".to_owned())
}

/// ADR-157 §11 · a stdio MCP server runs in a jail that binds the whole project folder, read and
/// write, and a `file` credential always sits in that folder: a workflow that starts one while
/// the project declares a file credential, bound by this workflow or not, is refused. A remote
/// server runs in no local jail (ADR-158 §6): a server the registry names by a `url` (one in
/// `reaches`) does not count. A server part that holds a glob (`mcp:*`, `mcp:files-*/read`, and
/// the `*` of an agent entry such as `**`) may reach a stdio server and still counts,
/// and so does every server when the registry was not read (no reach at all).
fn mcp_beside_file(
    wf: &RawWorkflow,
    map: &ConnectionMap,
    reaches: &[McpReach],
) -> Vec<ConnectionFinding> {
    use nika_vocab::project::ConnectionCredential as Store;
    let file = (map.connections().iter())
        .find_map(|(name, c)| matches!(&c.credential, Store::File { .. }).then_some((name, c)));
    let Some((name, connection)) = file else {
        return Vec::new();
    };
    let remote: BTreeSet<&str> = reaches.iter().map(|reach| reach.server.as_str()).collect();
    (mcp_server_sites(wf).into_iter())
        .filter(|(_, server)| server.contains('*') || !remote.contains(server.as_str()))
        .map(|(task, server)| ConnectionFinding::at_task(task.clone(), BINDING_CODE, format!(
                "the task `{task}` starts the MCP server `{server}`, whose jail binds the whole \
                 project folder, and the connection `{name}` reads its credential from a file \
                 there ({})",
                connection.credential.describe()
            ), format!(
                "give the connection `{name}` an env credential (`source: env`), so no file in \
                 the project holds it"
            )))
        .collect()
}

/// The connection lane over `wf`, and over the remote MCP servers its tasks reach (`reaches`,
/// read from the registry by the composed check).
#[must_use]
pub(crate) fn lane(
    wf: &RawWorkflow,
    map: &ConnectionMap,
    reaches: Vec<McpReach>,
) -> ConnectionLane {
    let (mut refusals, mut bindings) = scan(wf, map);
    let (mcp_refusals, mcp_bindings) = mcp::scan(map, &reaches, permitted_hosts(wf).as_ref());
    refusals.extend(mcp_refusals);
    bindings.extend(mcp_bindings);
    refusals.extend(store_reaches(wf, map, &reaches));
    let mut readers = private_readers(wf, map);
    readers.extend(mcp::private_readers(map, &reaches));
    ConnectionLane {
        connection_findings: refusals,
        connection_bindings: bindings,
        connection_readers: readers,
        connection_offers: offers(wf, map),
        mcp_reaches: reaches,
    }
}

/// The legs the operator declared outside the workflow: the MCP tool roles read from the pin
/// lockfile, and the project's connection lane. Both only ADD trifecta legs.
pub(crate) struct DeclaredLegs {
    pub(crate) roles: crate::mcp_roles::McpRoleMap,
    pub(crate) connections: ConnectionLane,
}

/// The spec code a connection finding stamps.
pub(crate) fn spec_code(code: &str) -> nika_schema::error::spec_code::SpecCode {
    use nika_schema::error::spec_code::{SpecCategory, SpecCode};
    match code {
        ARGUMENT_CODE => SpecCode::new("BUILTIN-FETCH", 2, SpecCategory::ValidationError),
        KEPT_HEADER_CODE => SpecCode::new("SEC", 18, SpecCategory::SecurityError),
        BINDING_CODE => SpecCode::new("AUTH", 12, SpecCategory::SecurityError),
        PROJECT_CODE => SpecCode::new("PARSE", 29, SpecCategory::ValidationError),
        MCP_ENTRY_CODE => SpecCode::new("MCP", 7, SpecCategory::SecurityError),
        _ => SpecCode::new("SEC", 17, SpecCategory::SecurityError),
    }
}

/// The refusal of a child workflow that reaches the remote MCP server `server`, bound to the
/// connection `connection` (ADR-158): a child binds no connection, only the root workflow does,
/// so it is refused at check whatever its permits, as a child's connection fetch is
/// (`NIKA-AUTH-012`).
pub(crate) fn child_mcp_refusal(child: &str, server: &str, connection: &str) -> ConnectionFinding {
    ConnectionFinding::at_site(
        child.to_owned(),
        BINDING_CODE,
        format!(
            "the child workflow `{child}` reaches MCP server `{server}`, which is bound to \
             connection `{connection}`, and a child binds no connection: only the root workflow \
             does"
        ),
        "call the server from the parent workflow, and pass the child what it needs".to_owned(),
    )
}

/// The refusal of a child workflow whose connection fetches name `connections`: a child binds no
/// connection, only the root workflow does, so it is refused at check whatever its permits, as at
/// run (`NIKA-AUTH-012`).
pub(crate) fn child_refusal(child: &str, connections: &[String]) -> ConnectionFinding {
    let named: Vec<String> = connections.iter().map(|name| format!("`{name}`")).collect();
    ConnectionFinding::at_site(
        child.to_owned(),
        BINDING_CODE,
        format!(
            "the child workflow `{child}` calls connection {}, and a child binds no connection: \
             only the root workflow does",
            named.join(", ")
        ),
        "call the connection from the parent workflow, and pass the child what it needs".to_owned(),
    )
}

/// The project connections the connection fetches of `wf` name, each once, in order.
pub(crate) fn connection_names(wf: &RawWorkflow) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for (_, args) in connection_fetches(wf) {
        let name = args.get("connection").and_then(serde_json::Value::as_str);
        if let Some(name) = name.filter(|name| !names.iter().any(|known| known == name)) {
            names.push(name.to_owned());
        }
    }
    names
}
