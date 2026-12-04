// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `connections:` — the APIs a project calls with a credential its operator holds (ADR-157).
//!
//! A connection names a literal `https` base URL, the store its credential is read from, and how
//! each transport presents that credential. A workflow names the connection and a path; the
//! engine adds the credential to the request itself, so the credential is never a value of the
//! workflow. This file reads the declaration (shape laws, no I/O, nothing resolved) and resolves a
//! path against the base URL in four steps (`Connection::resolve`).

use std::collections::BTreeMap;

use marked_yaml::Node;

use super::parse::{line_of, mapping_of, scalar, unknown_key};
use super::{ProjectError, ProjectErrorKind, is_kebab_id};

/// The closed key set of one connection.
pub(crate) const CONNECTION_KEYS: &[&str] = &[
    "base_url",
    "credential",
    "http",
    "mcp",
    "headers",
    "reads_private",
    "on_echo",
];
/// The closed key set of `credential:`.
pub(crate) const CREDENTIAL_KEYS: &[&str] = &["source", "key", "path"];
/// The closed key set of a presentation (`http:` · `mcp:`).
pub(crate) const PRESENTATION_KEYS: &[&str] = &["header", "scheme"];

/// The headers a connection's literal `headers:` may not set: the transport keeps them
/// ([`nika_types::net::KEPT_CONNECTION_HEADERS`], the one list the transport judges by).
pub const KEPT_HEADERS: &[&str] = nika_types::net::KEPT_CONNECTION_HEADERS;

/// Whether the transport keeps `name` for itself on a connection request
/// ([`nika_types::net::is_kept_connection_header`]: any case, `_` read as `-`).
#[must_use]
pub fn is_kept_header(name: &str) -> bool {
    nika_types::net::is_kept_connection_header(name)
}

/// One `connections:` entry, read and shape-checked; nothing in it is resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Connection {
    /// `base_url:` — the WHATWG serialization of a literal `https` URL with a host, without
    /// userinfo, query or fragment. Its path, when present, is the prefix every request keeps.
    pub base_url: url::Url,
    /// `credential:` — where the credential is read from, never its value.
    pub credential: ConnectionCredential,
    /// `http:` — how an HTTP request presents the credential.
    pub http: Option<Presentation>,
    /// `mcp:` — how a remote MCP server request presents it.
    pub mcp: Option<Presentation>,
    /// `headers:` — literal headers the transport adds beside the credential, by name as written.
    pub headers: BTreeMap<String, String>,
    /// `reads_private:` — whether what the key unlocks is private data (default `true`): the
    /// operator's declaration, which only `nika.yaml` can make.
    pub reads_private: bool,
    /// `on_echo:` — what a response that carries the credential back does (default `mask`).
    pub on_echo: EchoPolicy,
}

/// Where a connection's credential is read from (the `secrets:` store set, `vault` excepted
/// until it resolves).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ConnectionCredential {
    /// `source: env` — the named environment variable.
    Env {
        /// `key:` — the variable's name.
        key: String,
    },
    /// `source: file` — the file's contents, its path resolved from the directory that holds
    /// the project file (never the current directory, never the workflow's).
    File {
        /// `path:` — as written.
        path: String,
    },
}

impl ConnectionCredential {
    /// The store and the name, for a report that must say where a key comes from:
    /// `env API_TOKEN` · `file ~/.keys/api`. Never a value.
    #[must_use]
    pub fn describe(&self) -> String {
        match self {
            Self::Env { key } => format!("env {key}"),
            Self::File { path } => format!("file {path}"),
        }
    }
}

/// How one transport presents the credential: the header it rides, and an optional scheme the
/// value is prefixed with (`Bearer <credential>`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Presentation {
    /// `header:` — the header name, as written.
    pub header: String,
    /// `scheme:` — the prefix of the value, when the API wants one.
    pub scheme: Option<String>,
}

/// What a response that carries the credential back does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum EchoPolicy {
    /// Mask each occurrence, record it, and go on.
    #[default]
    Mask,
    /// Fail the task.
    Fail,
}

impl EchoPolicy {
    /// The canonical spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mask => "mask",
            Self::Fail => "fail",
        }
    }
}

/// Why a path cannot be called on a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ConnectionPathError {
    /// The path does not start with `/`.
    NotAbsolute,
    /// The base URL and the path do not make a URL.
    Unparsable,
    /// The resolved URL's origin is not the base URL's.
    LeavesOrigin,
    /// The resolved path does not keep the base path, segment by segment.
    LeavesBasePath,
}

impl std::fmt::Display for ConnectionPathError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotAbsolute => "a connection path starts with `/`",
            Self::Unparsable => "the base URL and the path do not make a URL",
            Self::LeavesOrigin => "the path leaves the connection's origin",
            Self::LeavesBasePath => "the path leaves the connection's base path",
        })
    }
}

impl std::error::Error for ConnectionPathError {}

impl Connection {
    /// The connection's origin, in the ASCII serialization a request's origin is compared in
    /// (`https://api.example.com`, the default port omitted).
    #[must_use]
    pub fn origin(&self) -> String {
        self.base_url.origin().ascii_serialization()
    }

    /// The URL a request with `path` goes to, built in four steps and never by a relative join
    /// (`Url::join` drops the base path for a path that starts with `/`):
    ///
    /// 1. concatenate the base URL, without its trailing `/`, and `path`;
    /// 2. parse the result with the WHATWG parser, which resolves `.` and `..` segments, `%2e`
    ///    among them, and decodes no other percent-encoding;
    /// 3. the parsed origin must equal the base URL's;
    /// 4. the parsed path must start with the base path segment by segment (`/v1` is a prefix
    ///    of `/v1/search`, not of `/v10/search`).
    ///
    /// The base path is not a credential boundary: the credential is bound to the origin, and a
    /// same-origin redirect may leave the prefix.
    ///
    /// # Errors
    /// The step that refused, as a [`ConnectionPathError`].
    pub fn resolve(&self, path: &str) -> Result<url::Url, ConnectionPathError> {
        resolve_under(&self.base_url, path)
    }

    /// The header and the value one transport sends: the credential as is, or
    /// `<scheme> <credential>`.
    #[must_use]
    pub fn header_value(presentation: &Presentation, credential: &str) -> String {
        match &presentation.scheme {
            Some(scheme) => format!("{scheme} {credential}"),
            None => credential.to_owned(),
        }
    }
}

/// [`Connection::resolve`] for a base URL held apart from its connection (the run's call carries
/// only the URL): the same four steps, the one rule the check and the run both apply.
///
/// # Errors
/// The step that refused, as a [`ConnectionPathError`].
pub fn resolve_under(base_url: &url::Url, path: &str) -> Result<url::Url, ConnectionPathError> {
    if !path.starts_with('/') {
        return Err(ConnectionPathError::NotAbsolute);
    }
    let base = base_url.as_str().trim_end_matches('/');
    let resolved =
        url::Url::parse(&format!("{base}{path}")).map_err(|_| ConnectionPathError::Unparsable)?;
    if resolved.origin() != base_url.origin() {
        return Err(ConnectionPathError::LeavesOrigin);
    }
    let segments = |url: &url::Url| -> Vec<String> {
        url.path_segments()
            .map(|parts| {
                parts
                    .filter(|part| !part.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    };
    if !segments(&resolved).starts_with(&segments(base_url)) {
        return Err(ConnectionPathError::LeavesBasePath);
    }
    Ok(resolved)
}

/// `connections:` — a mapping of kebab-case names to connection entries.
pub(super) fn parse_connections(
    value: &Node,
) -> Result<BTreeMap<String, Connection>, ProjectError> {
    let mapping = mapping_of(value, "connections")?;
    let mut connections = BTreeMap::new();
    for (key, entry) in mapping.iter() {
        let name = key.as_str();
        if !is_kebab_id(name) {
            return Err(bad(
                format!(
                    "`connections.{name}` — a connection name is kebab-case (`^[a-z][a-z0-9-]*$`)"
                ),
                "name it as a workflow will write it: `connection: api`",
                entry,
            ));
        }
        connections.insert(name.to_owned(), parse_connection(name, entry)?);
    }
    Ok(connections)
}

fn parse_connection(name: &str, node: &Node) -> Result<Connection, ProjectError> {
    let mapping = mapping_of(node, &format!("connections.{name}"))?;
    let (mut base_url, mut credential, mut http, mut mcp) = (None, None, None, None);
    let mut headers = BTreeMap::new();
    let (mut reads_private, mut on_echo) = (true, EchoPolicy::Mask);
    for (key, value) in mapping.iter() {
        match key.as_str() {
            "base_url" => base_url = Some(parse_base_url(name, value)?),
            "credential" => credential = Some(parse_credential(name, value)?),
            "http" => http = Some(parse_presentation(name, "http", value)?),
            "mcp" => mcp = Some(parse_presentation(name, "mcp", value)?),
            "headers" => headers = parse_headers(name, value)?,
            "reads_private" => reads_private = flag(name, value)?,
            "on_echo" => on_echo = parse_on_echo(name, value)?,
            other => return Err(unknown_key(other, CONNECTION_KEYS, key.span())),
        }
    }
    let Some(base_url) = base_url else {
        return Err(bad(
            format!("`connections.{name}` has no `base_url:`"),
            "base_url: \"https://api.example.com/v1\" — the literal https URL the key is sent to",
            node,
        ));
    };
    let Some(credential) = credential else {
        return Err(bad(
            format!("`connections.{name}` has no `credential:`"),
            "credential: { source: env, key: API_TOKEN } — where the key is read from, never the key",
            node,
        ));
    };
    if http.is_none() && mcp.is_none() {
        return Err(bad(
            format!("`connections.{name}` presents its credential nowhere"),
            "http: { header: \"X-Api-Token\" } and/or mcp: { header: \"Authorization\", scheme: \"Bearer\" }",
            node,
        ));
    }
    for presentation in http.iter().chain(mcp.iter()) {
        if headers
            .keys()
            .any(|header: &String| header.eq_ignore_ascii_case(&presentation.header))
        {
            return Err(bad(
                format!(
                    "`connections.{name}.headers` sets `{}`, the header the credential rides",
                    presentation.header
                ),
                "drop it from headers: — the transport adds the credential there itself",
                node,
            ));
        }
    }
    Ok(Connection {
        base_url,
        credential,
        http,
        mcp,
        headers,
        reads_private,
        on_echo,
    })
}

fn parse_base_url(name: &str, value: &Node) -> Result<url::Url, ProjectError> {
    let raw = scalar(value, "base_url")?.as_str();
    let refuse = |why: &str| {
        bad(
            format!("`connections.{name}.base_url: {raw}` — {why}"),
            "base_url: \"https://api.example.com/v1\" — a literal https URL: no template, no \
             user or password, no query, no fragment",
            value,
        )
    };
    if raw.contains("${{") {
        return Err(refuse("a base URL is a literal, never a template"));
    }
    let url = url::Url::parse(raw).map_err(|_| refuse("not a URL"))?;
    if url.scheme() != "https" {
        return Err(refuse("a credential is only sent over https"));
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err(refuse("it names no host"));
    }
    // A connection calls a remote API: the run's network floor refuses an IP literal and a
    // loopback name, so the project's check refuses them first.
    let local = match url.host() {
        Some(url::Host::Domain(domain)) => {
            let domain = domain.trim_end_matches('.').to_ascii_lowercase();
            domain == "localhost" || domain.ends_with(".localhost")
        }
        _ => true,
    };
    if local {
        return Err(refuse(
            "its host must be a domain name: an IP literal or localhost is refused, as the run's \
             network floor refuses it",
        ));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(refuse("it carries a user or a password"));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(refuse("it carries a query or a fragment"));
    }
    Ok(url)
}

fn parse_credential(name: &str, value: &Node) -> Result<ConnectionCredential, ProjectError> {
    let what = format!("connections.{name}.credential");
    let mapping = mapping_of(value, &what)?;
    let (mut source, mut key, mut path) = (None, None, None);
    for (k, v) in mapping.iter() {
        match k.as_str() {
            "source" => source = Some(scalar(v, "source")?.as_str().to_owned()),
            "key" => key = Some(scalar(v, "key")?.as_str().to_owned()),
            "path" => path = Some(scalar(v, "path")?.as_str().to_owned()),
            other => return Err(unknown_key(other, CREDENTIAL_KEYS, k.span())),
        }
    }
    let nonempty = |v: Option<String>| v.filter(|v| !v.trim().is_empty());
    match (source.as_deref(), nonempty(key), nonempty(path)) {
        (Some("env"), Some(key), None) => Ok(ConnectionCredential::Env { key }),
        (Some("file"), None, Some(path)) if leaves_the_project(&path) => Err(bad(
            format!(
                "`{what}.path: {path}` leaves the project directory: a credential file is a \
                 relative path with no `..`"
            ),
            "path: \"keys/api\" — a file under the directory of this nika.yaml",
            value,
        )),
        (Some("file"), None, Some(path)) => Ok(ConnectionCredential::File { path }),
        (Some("vault"), ..) => Err(bad(
            format!("`{what}` reads from `vault`, which does not resolve yet"),
            "source: env with key:, or source: file with path:",
            value,
        )),
        _ => Err(bad(
            format!(
                "`{what}` — `source: env` takes `key:`, `source: file` takes `path:`, and only those"
            ),
            "credential: { source: env, key: API_TOKEN } — the store, never the value",
            value,
        )),
    }
}

fn parse_presentation(
    name: &str,
    transport: &str,
    value: &Node,
) -> Result<Presentation, ProjectError> {
    let what = format!("connections.{name}.{transport}");
    let mapping = mapping_of(value, &what)?;
    let (mut header, mut scheme) = (None, None);
    for (k, v) in mapping.iter() {
        match k.as_str() {
            "header" => header = Some(scalar(v, "header")?.as_str().to_owned()),
            "scheme" => scheme = Some(scalar(v, "scheme")?.as_str().to_owned()),
            other => return Err(unknown_key(other, PRESENTATION_KEYS, k.span())),
        }
    }
    let Some(header) = header.filter(|h| is_header_name(h)) else {
        return Err(bad(
            format!("`{what}` names no valid `header:`"),
            "header: \"X-Api-Token\" — an HTTP header name (letters, digits, `-`)",
            value,
        ));
    };
    if is_kept_header(&header) {
        return Err(bad(
            format!("`{what}.header: {header}` is a header the transport keeps"),
            "present the credential in a header of the API's own, such as `Authorization`",
            value,
        ));
    }
    if scheme
        .as_deref()
        .is_some_and(|s| s.is_empty() || s.contains(char::is_whitespace))
    {
        return Err(bad(
            format!("`{what}.scheme` must be one word"),
            "scheme: \"Bearer\" — the value becomes `Bearer <credential>`",
            value,
        ));
    }
    Ok(Presentation { header, scheme })
}

fn parse_headers(name: &str, value: &Node) -> Result<BTreeMap<String, String>, ProjectError> {
    let what = format!("connections.{name}.headers");
    let mapping = mapping_of(value, &what)?;
    let mut headers = BTreeMap::new();
    for (k, v) in mapping.iter() {
        let header = k.as_str();
        let text = scalar(v, header)?.as_str();
        if !is_header_name(header) || is_kept_header(header) {
            return Err(bad(
                format!("`{what}.{header}` is not a header a connection may set"),
                "a header name of the API's own: the transport keeps Host, Forwarded, \
                 X-Forwarded-* and the hop-by-hop headers",
                v,
            ));
        }
        if text.contains("${{") {
            return Err(bad(
                format!("`{what}.{header}` is a template"),
                "a connection's headers are literals: the credential rides its presentation, \
                 never a header here",
                v,
            ));
        }
        headers.insert(header.to_owned(), text.to_owned());
    }
    Ok(headers)
}

fn flag(name: &str, value: &Node) -> Result<bool, ProjectError> {
    scalar(value, "reads_private")?.as_bool().ok_or_else(|| {
        bad(
            format!(
                "`connections.{name}.reads_private` must be a bool (`true` · `false`, unquoted)"
            ),
            "reads_private: false — only for an API that serves public data",
            value,
        )
    })
}

fn parse_on_echo(name: &str, value: &Node) -> Result<EchoPolicy, ProjectError> {
    match scalar(value, "on_echo")?.as_str() {
        "mask" => Ok(EchoPolicy::Mask),
        "fail" => Ok(EchoPolicy::Fail),
        other => Err(bad(
            format!("`connections.{name}.on_echo: {other}` — the closed set is mask · fail"),
            "on_echo: fail — a response that carries the key back fails the task",
            value,
        )),
    }
}

/// An HTTP header name: one or more token characters (RFC 9110 §5.6.2).
fn is_header_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

/// Whether a `file` credential's path, as written, could leave the project directory: absolute,
/// home-relative, or with a `..` segment. Links are judged when the project file is found
/// ([`confine_credentials`]).
fn leaves_the_project(path: &str) -> bool {
    path.starts_with('~')
        || std::path::Path::new(path).components().any(|component| {
            !matches!(
                component,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        })
}

/// Every `file` credential of `project`, found at `project_file`, that exists now resolves under
/// the project file's directory once links are followed: one that leads out is refused
/// (NIKA-PARSE-029). This is the discovery's judgment only: a file missing now, or replaced by a
/// link afterwards, is judged again by the run just before it reads the credential, which then
/// stays unbound when the file leads out.
///
/// # Errors
/// The refusal of the first credential whose file leads out of the directory.
pub(crate) fn confine_credentials(
    project_file: &std::path::Path,
    project: &super::Project,
) -> Result<(), ProjectError> {
    let Some(dir) = project_file.parent() else {
        return Ok(());
    };
    let Ok(root) = dir.canonicalize() else {
        return Ok(());
    };
    for (name, connection) in project.connections() {
        let ConnectionCredential::File { path } = &connection.credential else {
            continue;
        };
        let Ok(real) = dir.join(path).canonicalize() else {
            continue;
        };
        if !real.starts_with(&root) {
            return Err(ProjectError::at(
                ProjectErrorKind::BadValue,
                format!(
                    "`connections.{name}.credential.path: {path}` leads out of the project \
                     directory through a link"
                ),
                "keep the credential file itself under the directory of this nika.yaml",
                None,
            )
            .in_path(project_file));
        }
    }
    Ok(())
}

fn bad(detail: impl Into<String>, remedy: impl Into<String>, node: &Node) -> ProjectError {
    ProjectError::at(
        ProjectErrorKind::BadValue,
        detail,
        remedy,
        line_of(node.span()),
    )
}
