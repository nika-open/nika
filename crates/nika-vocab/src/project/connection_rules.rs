// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a project's connections refuse, as pure data and rules (ADR-157): a finding, a binding, an
//! offer, and the store rules that need no workflow (a secret, an env passthrough, an fs grant, an
//! exec jail over `/proc`). The check composes them with the rules that read the workflow itself.
//! The entry rules of a remote MCP server bound to a connection live here too (ADR-158 §1), and
//! the rule of its catalog binding (ADR-159): the check and the run judge the same entry.

use super::ConnectionMap;

/// The code of a reach to a connection's credential store.
pub const STORE_CODE: &str = "NIKA-AUTH-012";

/// The code of a remote MCP server's registry entry refused before any request, a connection
/// that cannot authenticate it included (ADR-158 §1).
pub const MCP_ENTRY_CODE: &str = "NIKA-MCP-007";

/// The headers the MCP transport sets on every request, lowercase: a connection bound to a
/// remote MCP server may not set them in its `headers:` (ADR-158 §1).
pub const MCP_TRANSPORT_HEADERS: &[&str] = &[
    "mcp-session-id",
    "mcp-protocol-version",
    "accept",
    "content-type",
];

/// Whether `name` is a header the MCP transport sets itself: compared without its surrounding
/// spaces and in any case, `_` read as `-`.
#[must_use]
pub fn is_mcp_transport_header(name: &str) -> bool {
    let name = name.trim().to_ascii_lowercase().replace('_', "-");
    MCP_TRANSPORT_HEADERS.contains(&name.as_str())
}

/// How one entry of `.nika/mcp_servers.json` reaches its server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum McpEntryKind {
    /// `command` (with `args` and `network`): a process the engine spawns over stdio, in its jail.
    Stdio,
    /// `url` (with `connection`): a remote server, reached over HTTP.
    Remote,
}

/// Whether `name` is a server id the MCP registry admits: `[a-z0-9][a-z0-9-]*`.
#[must_use]
pub fn is_mcp_server_id(name: &str) -> bool {
    name.bytes()
        .next()
        .is_some_and(|first| first.is_ascii_lowercase() || first.is_ascii_digit())
        && (name.bytes()).all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The fields one `.nika/mcp_servers.json` entry sets, as the transport rule
/// ([`mcp_entry_kind`]) reads them. [`McpEntryFields::new`] sets none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
#[allow(
    clippy::struct_excessive_bools,
    reason = "one flag per registry field the transport rule reads"
)]
pub struct McpEntryFields {
    /// The entry sets `command`.
    pub command: bool,
    /// The entry sets `url`.
    pub url: bool,
    /// The entry's `args` holds an argument.
    pub args: bool,
    /// The entry sets `network`.
    pub network: bool,
    /// The entry sets `connection`.
    pub connection: bool,
}

impl McpEntryFields {
    /// An entry that sets no field.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            command: false,
            url: false,
            args: false,
            network: false,
            connection: false,
        }
    }
}

/// The transport one `.nika/mcp_servers.json` entry named `name` declares, from the fields it
/// sets, or why the registry refuses it: exactly one of `command` and `url`, `args` and
/// `network` only beside `command`, `connection` only beside `url`. The run's loader refuses the
/// whole registry for one such entry (`NIKA-MCP-004`), and the check reads that registry as the
/// run does: both apply this one rule.
///
/// # Errors
///
/// Which rule the entry breaks.
pub fn mcp_entry_kind(name: &str, fields: McpEntryFields) -> Result<McpEntryKind, String> {
    match (fields.command, fields.url) {
        (true, true) => Err(format!(
            "server `{name}` declares both `command` and `url` — exactly one transport per entry"
        )),
        (false, false) => Err(format!(
            "server `{name}` declares neither `command` nor `url` — nothing to connect to"
        )),
        (false, true) if fields.args => Err(format!(
            "server `{name}` sets `args` without `command` (a url entry takes no argv)"
        )),
        (false, true) if fields.network => Err(format!(
            "server `{name}` sets `network` without `command` (the sandbox arms a spawned stdio server — a url entry has no child to confine)"
        )),
        (true, false) if fields.connection => Err(format!(
            "server `{name}` sets `connection` on a `command` entry (a connection authenticates a remote `url` server — a spawned stdio server takes no credential from the transport)"
        )),
        (true, false) => Ok(McpEntryKind::Stdio),
        (false, true) => Ok(McpEntryKind::Remote),
    }
}

/// The `url` of a remote MCP server's registry entry, judged before any request (ADR-158 §1 ·
/// `NIKA-MCP-007`): an `https` URL whose host is a domain name, or plain `http` on an exact
/// loopback host; no other IP literal, no `.localhost` name, no userinfo, query or fragment. The
/// run and the check apply this one rule.
///
/// # Errors
///
/// The broken rule, naming the host once the URL is known to carry no userinfo, never the URL as
/// written.
pub fn mcp_entry_url(raw: &str) -> Result<url::Url, String> {
    let url = url::Url::parse(raw).map_err(|_| "its `url` is not an absolute URL".to_owned())?;
    if !matches!(url.scheme(), "https" | "http") {
        return Err(
            "its `url` is not https: a remote server is reached over https (plain http \
                    only on an exact loopback host)"
                .to_owned(),
        );
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(
            "its `url` carries userinfo: a credential reaches a server only through a connection"
                .to_owned(),
        );
    }
    if url.query().is_some() {
        return Err(
            "its `url` carries a query: a credential reaches a server only through a connection"
                .to_owned(),
        );
    }
    if url.fragment().is_some() {
        return Err("its `url` carries a fragment".to_owned());
    }
    let host = match url.host() {
        Some(url::Host::Domain(domain)) => domain.trim_end_matches('.').to_owned(),
        Some(url::Host::Ipv4(address)) => address.to_string(),
        Some(url::Host::Ipv6(address)) => address.to_string(),
        None => return Err("its `url` names no host".to_owned()),
    };
    let loopback = nika_types::net::is_exact_loopback_literal(&host);
    let literal = matches!(url.host(), Some(url::Host::Ipv4(_) | url::Host::Ipv6(_)));
    if literal && !loopback {
        return Err(format!(
            "its host `{host}` is an IP literal: a remote server is named by a domain name (an \
             exact loopback address excepted)"
        ));
    }
    if !loopback && host.to_ascii_lowercase().ends_with(".localhost") {
        return Err(format!(
            "its host `{host}` is a `.localhost` name: only the exact loopback host `localhost` \
             is admitted"
        ));
    }
    if url.scheme() == "http" && !loopback {
        return Err(format!(
            "its `url` is plain http on `{host}`: plain http is admitted only on an exact \
             loopback host"
        ));
    }
    Ok(url)
}

/// Why the connection `name` cannot authenticate the remote MCP server whose `url` is `url`, or
/// `None` when it can (ADR-158 §1): it declares an `mcp` presentation, sets none of the headers
/// the MCP transport sets ([`MCP_TRANSPORT_HEADERS`]), and its origin is the URL's. The check and
/// the run apply these same rules (`NIKA-MCP-007`); finding the connection in its project file is
/// the caller's.
#[must_use]
pub fn mcp_binding_refusal(
    name: &str,
    connection: &super::Connection,
    url: &url::Url,
) -> Option<String> {
    if connection.mcp.is_none() {
        return Some(format!(
            "connection `{name}` declares no `mcp` presentation (`mcp: {{ header: …, scheme: … }}`), \
             so it cannot authenticate an MCP server"
        ));
    }
    if let Some(header) = (connection.headers.keys()).find(|header| is_mcp_transport_header(header))
    {
        return Some(format!(
            "connection `{name}` sets `{header}` in its `headers:`, a header the MCP transport \
             sets itself"
        ));
    }
    let origin = url.origin().ascii_serialization();
    (origin != connection.origin()).then(|| {
        format!(
            "its origin {origin} is not the origin {} of connection `{name}`",
            connection.origin()
        )
    })
}

/// Why the catalog entry `id`, which a remote MCP server's registry entry binds for its price,
/// cannot price that server at `url`, or `None` when it can (spec 02 §Remote MCP servers ·
/// `NIKA-MCP-007` · ADR-159): the entry's remote URLs must include `url`, each compared in its
/// normal form (the WHATWG serialization), so that a paid server never reads as a free one.
/// `remotes` are the remote URLs of the entry the engine's catalog holds under `id`, `None` when it
/// holds none. The check and the run apply this one rule; reading the catalog is the caller's. The
/// refusal names the catalog's URLs, never the server's as written.
#[must_use]
pub fn mcp_catalog_refusal(id: &str, url: &url::Url, remotes: Option<&[&str]>) -> Option<String> {
    let bound = format!(
        "it binds catalog entry `{}` for its price",
        id.escape_debug()
    );
    let Some(remotes) = remotes else {
        return Some(format!(
            "{bound}, and the engine's catalog holds no such entry"
        ));
    };
    if mcp_catalog_remote(url, remotes).is_some() {
        return None;
    }
    Some(if remotes.is_empty() {
        format!("{bound}, which names no remote URL")
    } else {
        format!(
            "{bound}, whose remote URLs ({}) do not include its `url`",
            remotes.join(", ")
        )
    })
}

/// The remote URL of `remotes` (a catalog entry's, as the entry writes them) that `url` is,
/// compared in normal form (the WHATWG serialization), or `None` when it is none of them: the one
/// comparison [`mcp_catalog_refusal`] judges a binding by and a price row's remote URL is found by.
#[must_use]
pub fn mcp_catalog_remote<'r>(url: &url::Url, remotes: &[&'r str]) -> Option<&'r str> {
    (remotes.iter().copied())
        .find(|raw| url::Url::parse(raw).is_ok_and(|normal| normal.as_str() == url.as_str()))
}

/// One refusal of a connection fetch.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct ConnectionFinding {
    /// The task, when the finding is a task's.
    pub task: Option<String>,
    /// The site the finding judged when it is not a task: a permit (`permits.fs.read`,
    /// `permits.env`), a secret (`secrets.k`), or a child workflow.
    pub site: Option<String>,
    /// The canonical code.
    pub code: &'static str,
    /// What is wrong.
    pub detail: String,
    /// The repair.
    pub fix: String,
}

/// Where one connection fetch, or one call to a remote MCP server bound to a connection, sends a
/// credential: what the human reads before the run.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct ConnectionBinding {
    /// The task.
    pub task: String,
    /// The remote MCP server the credential authenticates (ADR-158), `None` for a fetch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    /// The connection's name.
    pub connection: String,
    /// Where the credential is read from (`env API_TOKEN` · `file keys/api`), never its value.
    pub credential: String,
    /// The same store, typed: what a rule that depends on the store's kind matches on.
    #[serde(skip)]
    pub store: super::ConnectionCredential,
    /// The project file that declares the connection.
    pub project_file: String,
    /// The origin the credential is sent to.
    pub origin: String,
    /// The header it rides.
    pub header: String,
}

impl ConnectionFinding {
    /// A finding at the task `task`.
    #[must_use]
    pub fn at_task(
        task: impl Into<String>,
        code: &'static str,
        detail: impl Into<String>,
        fix: impl Into<String>,
    ) -> Self {
        Self {
            task: Some(task.into()),
            site: None,
            code,
            detail: detail.into(),
            fix: fix.into(),
        }
    }

    /// A finding at a site that is not a task (a permit, a secret, a child workflow).
    #[must_use]
    pub fn at_site(
        site: impl Into<String>,
        code: &'static str,
        detail: impl Into<String>,
        fix: impl Into<String>,
    ) -> Self {
        Self {
            task: None,
            site: Some(site.into()),
            code,
            detail: detail.into(),
            fix: fix.into(),
        }
    }

    /// Where the finding sits, as a reader reads it: ``task `t` `` or ``at `permits.fs.read` ``.
    #[must_use]
    pub fn place(&self) -> String {
        match (&self.task, &self.site) {
            (Some(task), _) => format!("task `{task}`"),
            (None, Some(site)) => format!("at `{site}`"),
            (None, None) => "the workflow".to_owned(),
        }
    }
}

impl ConnectionBinding {
    /// The binding of `task`'s fetch to the connection `name`, declared in `project_file`, its
    /// credential riding `header`. A call to a remote MCP server names it with
    /// [`Self::on_server`].
    #[must_use]
    pub fn of(
        task: &str,
        (name, connection): (&str, &super::Connection),
        project_file: &str,
        header: String,
    ) -> Self {
        Self {
            task: task.to_owned(),
            server: None,
            connection: name.to_owned(),
            credential: connection.credential.describe(),
            store: connection.credential.clone(),
            project_file: project_file.to_owned(),
            origin: connection.origin(),
            header,
        }
    }

    /// The same binding, for a call to the remote MCP server `server` (ADR-158 §9).
    #[must_use]
    pub fn on_server(mut self, server: &str) -> Self {
        self.server = Some(server.to_owned());
        self
    }

    /// The binding line: `secret api (env API_TOKEN, ./nika.yaml) → https://api.example.com
    /// (X-Api-Token)`, and for a remote MCP server, its name after it: `secret api (env
    /// API_TOKEN, ./nika.yaml) → https://mcp.example.com (Authorization) · mcp:search`.
    #[must_use]
    pub fn line(&self) -> String {
        let line = format!(
            "secret {} ({}, {}) → {} ({})",
            self.connection, self.credential, self.project_file, self.origin, self.header
        );
        match &self.server {
            Some(server) => format!("{line} · mcp:{server}"),
            None => line,
        }
    }
}

/// One fetch a project connection would serve (ADR-157 §6).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct ConnectionOffer {
    /// The fetch task.
    pub task: String,
    /// The literal host it sends the secret to.
    pub host: String,
    /// The project connection whose origin is that host, when one is declared.
    pub connection: Option<String>,
    /// Whether `permits.net.http` lacks an entry equal to the host.
    pub permit_missing: bool,
}

impl ConnectionOffer {
    /// The fetch of `task` that sends a secret to `host`, the connection whose origin is that host
    /// (when one is declared), and whether `permits.net.http` lacks an entry equal to the host.
    #[must_use]
    pub fn new(
        task: String,
        host: String,
        connection: Option<String>,
        permit_missing: bool,
    ) -> Self {
        Self {
            task,
            host,
            connection,
            permit_missing,
        }
    }

    /// The repair a secret leak carried by this fetch's response leads with.
    #[must_use]
    pub fn repair(&self) -> String {
        let permit = if self.permit_missing {
            format!(", with \"{}\" in permits.net.http", self.host)
        } else {
            String::new()
        };
        match &self.connection {
            Some(name) => format!(
                "call `{}` through the project connection `{name}` (`connection: {name}` with \
                 `path:`{permit}), so its response carries no secret",
                self.task
            ),
            None => format!(
                "declare a connection for `{}` in nika.yaml and call `{}` through it \
                 (`connection:` with `path:`{permit}), so its response carries no secret",
                self.host, self.task
            ),
        }
    }
}

/// A workflow's `secrets:` block, as parsed.
pub type Secrets = Vec<(
    nika_source::Spanned<String>,
    nika_source::Spanned<crate::secret::SecretRef>,
)>;

/// The site a store rule names: `site` for the workflow judged, ``<site> of <child>`` for the
/// child `child` when not empty.
fn child_site(site: &str, child: &str) -> String {
    if child.is_empty() {
        site.to_owned()
    } else {
        format!("{site} of {child}")
    }
}

/// The `secrets` entries (of the workflow, or of the child `child` when not empty) that name a
/// connection's credential store: one finding per secret, at `secrets.<name>`.
#[must_use]
pub fn secret_reaches(
    map: &ConnectionMap,
    secrets: &Secrets,
    child: &str,
) -> Vec<ConnectionFinding> {
    use super::ConnectionCredential as Store;
    use crate::secret::SecretSource;
    let mut out = Vec::new();
    for (secret, reference) in secrets {
        let reached = (map.connections().iter()).find(|(_, connection)| {
            match (&connection.credential, &reference.value.source) {
                (Store::Env { key }, SecretSource::Env) => *key == reference.value.key,
                (Store::File { path }, SecretSource::File) => credential_paths(map, path)
                    .contains(&nika_cap::lexically_normalize(&reference.value.key)),
                _ => false,
            }
        });
        let Some((name, connection)) = reached else {
            continue;
        };
        let site = child_site(&format!("secrets.{}", secret.value), child);
        out.push(ConnectionFinding::at_site(
            site.clone(),
            STORE_CODE,
            format!(
                "`{site}` reads the credential store of the connection `{name}` ({}), which no \
                 workflow holds",
                connection.credential.describe()
            ),
            "drop the secret · call the API through the connection, which sends its \
                  credential itself"
                .to_owned(),
        ));
    }
    out
}

/// The `permits.env` names (of the workflow, or of the child `child` when not empty) that name a
/// connection's env store: the passthrough would hand the credential to every `exec:` child the
/// workflow spawns. One finding per name, at `permits.env`.
#[must_use]
pub fn env_reaches(map: &ConnectionMap, names: &[String], child: &str) -> Vec<ConnectionFinding> {
    use super::ConnectionCredential as Store;
    let mut out = Vec::new();
    for passed in names {
        let reached = (map.connections().iter()).find(
            |(_, connection)| matches!(&connection.credential, Store::Env { key } if key == passed),
        );
        let Some((name, _)) = reached else {
            continue;
        };
        let site = child_site("permits.env", child);
        out.push(ConnectionFinding::at_site(
            site.clone(),
            STORE_CODE,
            format!(
                "`{site}` passes `{passed}`, the credential of the connection `{name}`, to the \
                 processes the workflow spawns, which no workflow holds"
            ),
            format!(
                "drop `{passed}` from {site} · a process that needs the API too reads its own \
                 token from a second variable, since one token serves one role"
            ),
        ));
    }
    out
}

/// The `permits.fs.read` and `permits.fs.write` grants (of the workflow, or of the child `child`
/// when not empty) that cover a connection's credential file, read as the operator's machine
/// reads them: a relative path from the project's directory, `~/` against the operator's home,
/// any letter case (it fails closed on a case-sensitive volume), and the credential at its
/// canonical path and its macOS `/private` alias too. One finding per grant site.
#[must_use]
pub fn grant_reaches(
    permits: &nika_cap::Permits,
    map: &ConnectionMap,
    child: &str,
) -> Vec<ConnectionFinding> {
    let mut out = Vec::new();
    let permits = &folded_grants(permits, map.home());
    for (name, connection) in map.connections() {
        let super::ConnectionCredential::File { path } = &connection.credential else {
            continue;
        };
        let mut files = credential_paths(map, path);
        if let Some(canonical) = map.canonical().get(name) {
            // macOS serves `/tmp`, `/var` and `/etc` from `/private`: a grant may name either.
            files.extend(canonical.strip_prefix("/private").map(str::to_owned));
            files.push(canonical.clone());
        }
        let files: Vec<String> = files.iter().map(|file| file.to_lowercase()).collect();
        for (write, access) in [(false, "permits.fs.read"), (true, "permits.fs.write")] {
            let covered = files.iter().any(|file| {
                permits.allows_path(file, write)
                    || if write {
                        permits.jail_admits_write(file)
                    } else {
                        permits.jail_admits_read(file)
                    }
            });
            if covered {
                let site = child_site(access, child);
                out.push(ConnectionFinding::at_site(
                    site.clone(),
                    STORE_CODE,
                    format!(
                        "{site} covers `{path}`, the credential file of the connection \
                         `{name}`, which the workflow may not {}",
                        if write { "write" } else { "read" }
                    ),
                    format!(
                        "narrow {site} to paths that leave out the folder of `{path}`, or give \
                         the connection `{name}` an env credential (`source: env`)"
                    ),
                ));
            }
        }
    }
    out
}

/// The project's MCP files, beside the governing project file: the server registry and the pins
/// (ADR-158 §6).
pub const MCP_STATE_FILES: &[&str] = &[".nika/mcp_servers.json", ".nika/mcp_pins.json"];

/// The `permits.fs.write` grants (of the workflow, or of the child `child` when not empty) that
/// cover a project file declaring connections, the governing one or one above it, as a file
/// builtin writes or as an `exec:` jail binds: each is refused (ADR-157). A write grant over the
/// MCP files ([`MCP_STATE_FILES`]) beside each such project file is refused too, as one over the
/// project file is (ADR-158 §6). Spelled as the store rule reads a credential file (relative to
/// the governing project's folder, absolute, `~/`, any letter case). One finding per file
/// covered.
#[must_use]
pub fn project_write_reaches(
    permits: &nika_cap::Permits,
    map: &ConnectionMap,
    child: &str,
) -> Vec<ConnectionFinding> {
    let Some(governing) = map.project_file() else {
        return Vec::new();
    };
    let base = std::path::Path::new(governing)
        .parent()
        .unwrap_or(std::path::Path::new(""));
    let permits = &folded_grants(permits, map.home());
    let name = |file: &str| {
        let name = std::path::Path::new(file).file_name();
        name.map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    // The governing file counts when it declares a connection itself; a project file above it
    // that declares one counts whatever the governing file declares. The MCP files beside each
    // count with it. Each entry: the file as a finding names it, its spellings, and whether it
    // is an MCP file.
    let mut files: Vec<(String, Vec<String>, bool)> = Vec::new();
    if !map.connections().is_empty() {
        files.push((
            governing.to_owned(),
            credential_paths(map, &name(governing)),
            false,
        ));
        for state in MCP_STATE_FILES {
            files.push(((*state).to_owned(), credential_paths(map, state), true));
        }
    }
    for parent in map.parent_projects() {
        let folder = std::path::Path::new(parent).parent();
        let up = folder.and_then(|folder| climb(base, folder));
        let mut spellings = vec![nika_cap::lexically_normalize(parent)];
        spellings.extend(up.as_ref().map(|up| format!("{up}{}", name(parent))));
        files.push((parent.clone(), spellings, false));
        for state in MCP_STATE_FILES {
            let beside = folder.map_or_else(
                || (*state).to_owned(),
                |folder| folder.join(state).display().to_string(),
            );
            let mut spellings = vec![nika_cap::lexically_normalize(&beside)];
            spellings.extend(up.as_ref().map(|up| format!("{up}{state}")));
            files.push((beside, spellings, true));
        }
    }
    let site = child_site("permits.fs.write", child);
    let mut out = Vec::new();
    for (file, spellings, mcp) in files {
        let covered = (spellings.iter())
            .map(|spelling| spelling.to_lowercase())
            .any(|spelling| {
                permits.allows_path(&spelling, true) || permits.jail_admits_write(&spelling)
            });
        if covered {
            out.push(ConnectionFinding::at_site(
                site.clone(),
                STORE_CODE,
                if mcp {
                    format!(
                        "{site} covers `{file}`, one of the project's MCP files, which no \
                         workflow writes, as the project file"
                    )
                } else {
                    format!(
                        "{site} covers `{file}`, a project file that declares the project's \
                         connections, which no workflow writes"
                    )
                },
                format!("narrow {site} to paths that leave out `{file}` and its folder"),
            ));
        }
    }
    out
}

/// The `permits.fs.write` grants (of the workflow, or of the child `child` when not empty) whose
/// literal folder is the engine's own folder in the operator's home (`~/.nika`), a folder above
/// it, or a path inside it: no workflow writes there, so each is refused (`NIKA-AUTH-012`). A
/// grant is read as the jail lists it: `~/` against the operator's home, a relative grant from the
/// governing project file's folder, `.` and `..` folded, any letter case; a grant with no literal
/// folder (`/**`) covers the whole tree. Without the operator's home, or a relative grant without
/// a project file, nothing is judged here: the run judges each grant at its canonical place.
#[must_use]
pub fn engine_folder_write_reaches(
    permits: &nika_cap::Permits,
    map: &ConnectionMap,
    child: &str,
) -> Vec<ConnectionFinding> {
    let (Some(home), Some(fs)) = (map.home(), permits.fs.as_ref()) else {
        return Vec::new();
    };
    let engine = nika_cap::lexically_normalize(&format!("{home}/.nika")).to_lowercase();
    let base = (map.project_file())
        .and_then(|file| std::path::Path::new(file).parent())
        .filter(|folder| folder.is_absolute());
    let site = child_site("permits.fs.write", child);
    let mut out = Vec::new();
    for grant in &fs.write {
        let expanded = nika_cap::expand_home_grant(grant, home);
        let absolute = if expanded.starts_with('/') {
            expanded
        } else if expanded.starts_with('~') || expanded.starts_with('$') {
            // `~user` and `$HOMEDIR` are not this operator's home: the launchers refuse them.
            continue;
        } else if let Some(base) = base {
            base.join(&expanded).display().to_string()
        } else {
            continue;
        };
        let folded = nika_cap::lexically_normalize(&absolute).to_lowercase();
        let prefix = nika_cap::jail_prefix(&folded).unwrap_or("");
        let prefix = prefix.trim_end_matches('/');
        let reaches = engine == prefix
            || engine.starts_with(&format!("{prefix}/"))
            || prefix.starts_with(&format!("{engine}/"));
        if reaches {
            out.push(ConnectionFinding::at_site(
                site.clone(),
                STORE_CODE,
                format!(
                    "{site} `{grant}` reaches `~/.nika`, the engine's own folder in the home, \
                     which no workflow writes"
                ),
                format!("narrow {site} to paths that leave out `~/.nika`"),
            ));
        }
    }
    out
}

/// From the absolute folder `base`, the `../` that reaches `folder` above it, once per folder, or
/// `None` when `folder` does not hold `base` once both are lexically normalized.
fn climb(base: &std::path::Path, folder: &std::path::Path) -> Option<String> {
    if !base.is_absolute() {
        return None;
    }
    let base = nika_cap::lexically_normalize(&base.display().to_string());
    let folder = nika_cap::lexically_normalize(&folder.display().to_string());
    let (base, folder) = (std::path::Path::new(&base), std::path::Path::new(&folder));
    base.starts_with(folder).then(|| {
        let depth = (base.components().count()).saturating_sub(folder.components().count());
        "../".repeat(depth)
    })
}

/// While a connection reads its credential from the environment, no `exec:` jail binds `/proc`,
/// an ancestor of it or a folder under it: one finding per grant (of the workflow, or of the
/// child `child` when not empty) whose jail would bind one (ADR-157 · AUTH-012). The caller asks
/// only when that workflow runs an `exec:`.
#[must_use]
pub fn proc_grant_reaches(
    permits: &nika_cap::Permits,
    map: &ConnectionMap,
    child: &str,
) -> Vec<ConnectionFinding> {
    use super::ConnectionCredential as Store;
    let env = (map.connections().iter())
        .find(|(_, c)| matches!(&c.credential, Store::Env { .. }))
        .map(|(name, _)| name);
    let (Some(name), Some(fs)) = (env, permits.fs.as_ref()) else {
        return Vec::new();
    };
    let grants = (fs.read.iter().map(|g| ("permits.fs.read", g)))
        .chain(fs.write.iter().map(|g| ("permits.fs.write", g)));
    let mut out = Vec::new();
    for (access, grant) in grants {
        let expanded = match map.home() {
            Some(home) => nika_cap::expand_home_grant(grant, home),
            None => grant.clone(),
        };
        let Some(prefix) = nika_cap::jail_prefix(&expanded) else {
            continue;
        };
        let prefix = nika_cap::lexically_normalize(prefix);
        if !prefix.starts_with('/') || !nika_cap::binds_proc(&prefix) {
            continue;
        }
        let site = child_site(access, child);
        out.push(ConnectionFinding::at_site(
            site.clone(),
            STORE_CODE,
            format!(
                "the jail of an `exec:` would bind `{prefix}` for `{grant}`, where Linux serves \
                 the engine's environment, and the connection `{name}` reads its credential from \
                 the environment"
            ),
            format!("narrow {site} away from `/proc`"),
        ));
    }
    out
}

/// `permits` with each fs grant as the store rule reads it: `~/` and `$HOME/` expanded against
/// the operator's `home`, then folded to lower case (the credential spellings are folded too).
#[must_use]
pub fn folded_grants(permits: &nika_cap::Permits, home: Option<&str>) -> nika_cap::Permits {
    let fold = |globs: &[String]| -> Vec<String> {
        (globs.iter())
            .map(|glob| match home {
                Some(home) => nika_cap::expand_home_grant(glob, home),
                None => glob.clone(),
            })
            .map(|glob| glob.to_lowercase())
            .collect()
    };
    let mut folded = permits.clone();
    if let Some(fs) = folded.fs.as_mut() {
        fs.read = fold(&fs.read);
        fs.write = fold(&fs.write);
    }
    folded
}

/// The spellings a connection's credential file can take in a workflow: as written in the
/// project file (relative to its directory), and joined to that directory.
#[must_use]
pub fn credential_paths(map: &ConnectionMap, path: &str) -> Vec<String> {
    let mut paths = vec![nika_cap::lexically_normalize(path)];
    if let Some(dir) = map
        .project_file()
        .and_then(|file| std::path::Path::new(file).parent())
    {
        paths.push(nika_cap::lexically_normalize(
            &dir.join(path).display().to_string(),
        ));
    }
    paths.dedup();
    paths
}
