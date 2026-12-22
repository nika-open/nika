// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The one discovery of a workflow's project connections (ADR-157 · spec 01 §connections).
//!
//! Every surface that checks or runs a workflow from a file calls [`discover_for`] with the
//! workflow file's own directory: the CLI check and run, the run's execution driver and the
//! oracle. The nearest `nika.yaml` walking up from there wins, so check and run judge the same
//! map. A surface that has no file (stdin, an SDK string) passes [`ConnectionMap::new`], and a
//! connection fetch is then refused, never guessed.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use nika_kernel::Secret;
use nika_kernel::http::{CallConnection, RequestCredential};
use nika_verb_invoke::McpConnection;
use nika_vocab::project::{Connection, ConnectionCredential, EchoPolicy, Presentation};
use nika_vocab::secret::{SecretRef, SecretSource};
use serde_json::Value;

pub use nika_check::ConnectionMap;

/// The connections the project file governing `folder` declares: the nearest `nika.yaml` from
/// `folder` up. No file is an empty map; a file that does not parse (or cannot be read) is a
/// refused map, so every connection fetch is refused with the file's own reason.
#[must_use]
pub fn discover_for(folder: &Path) -> ConnectionMap {
    with_operator(ConnectionMap::from_discovery(
        nika_vocab::project::discover_for_folder(folder),
    ))
}

/// `map` as this machine reads it: the operator's home and each file credential's canonical
/// path, so the check's store rule judges `~/` grants and canonical spellings as the run does.
fn with_operator(map: ConnectionMap) -> ConnectionMap {
    let project_dir = map
        .project_file()
        .and_then(|file| Path::new(file).parent())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    let canonical = map
        .names()
        .filter_map(|name| match map.get(name).map(|c| &c.credential) {
            Some(ConnectionCredential::File { path }) => {
                let file = nika_builtin::WithheldFile::of(&project_dir.join(path));
                Some((name.to_owned(), file.path().display().to_string()))
            }
            _ => None,
        })
        .collect();
    #[allow(clippy::disallowed_methods)] // the operator's home, as the exec jail reads it
    let home = std::env::var("HOME").ok();
    let parents = match map.project_file() {
        Some(_) => parent_projects(&project_dir),
        None => Vec::new(),
    };
    map.with_operator(home, canonical)
        .with_parent_projects(parents)
}

/// The project files above `project_dir` that declare a connection, as absolute paths (ADR-157):
/// the check refuses a write grant over them, as the run withholds the whole union. One that
/// cannot be read or does not parse is left to the run, which refuses it.
fn parent_projects(project_dir: &Path) -> Vec<String> {
    let absolute = std::path::absolute(project_dir).unwrap_or_else(|_| project_dir.to_path_buf());
    let Some(above) = absolute.parent() else {
        return Vec::new();
    };
    (above.ancestors())
        .filter_map(|dir| {
            let file = dir.join(nika_vocab::project::FILE_NAME);
            let text = read_project_file(&file).ok().flatten()?;
            let project = nika_vocab::project::parse(&text).ok()?;
            let map = ConnectionMap::from_project(file.display().to_string(), &project);
            map.names()
                .next()
                .is_some()
                .then(|| file.display().to_string())
        })
        .collect()
}

/// [`discover_for`] the directory of the workflow file at `path` (a logical path as the CLI
/// names it). `-` (stdin) has no directory, so it reads no project file: a not-read map.
#[must_use]
pub fn discover_for_workflow(path: &str) -> ConnectionMap {
    if path == "-" || path.is_empty() {
        return ConnectionMap::not_read_stdin();
    }
    discover_for(Path::new(path).parent().unwrap_or_else(|| Path::new("")))
}

/// The name a connection's credential is resolved under: what a resolver's error names. It is
/// never a key of the run's secrets: the credentials ride their own map, which no expression
/// reads ([`nika_dataflow::expr::Scope::credentials`]).
fn credential_name(name: &str) -> String {
    format!("{}{name}", nika_vocab::secret::CONNECTION_CREDENTIAL_PREFIX)
}

/// Resolve, through the run's secret resolver, the credential of each connection the report
/// binds, to a fetch or to a remote MCP server, by connection name: only the connections the
/// workflow names, once, at run start. A `file` credential resolves from the project file's
/// directory. A credential that does not resolve stays unbound, and the call that needs it fails
/// before its request. The map is the run's credentials, apart from its secrets: the masker and
/// the transport see both, a template only the secrets.
#[must_use]
pub fn resolve_credentials(
    resolver: &dyn nika_secret::WorkflowSecretResolver,
    map: &ConnectionMap,
    report: &nika_check::CheckReport,
) -> BTreeMap<String, Value> {
    let named: BTreeSet<&str> = (report.connections.connection_bindings.iter())
        .map(|binding| binding.connection.as_str())
        .collect();
    (named.into_iter())
        .filter_map(|name| Some((name.to_owned(), resolve_one(resolver, map, name)?)))
        .collect()
}

/// The credential of the connection `name`, resolved through `resolver`, or `None` when it does
/// not resolve. A `file` credential is judged again just before the read: the file read is the
/// canonical one, and it must still sit under the project directory (a link swapped in after the
/// discovery leads nowhere); otherwise the credential stays unbound.
fn resolve_one(
    resolver: &dyn nika_secret::WorkflowSecretResolver,
    map: &ConnectionMap,
    name: &str,
) -> Option<Value> {
    let connection = map.get(name)?;
    let project_dir = map
        .project_file()
        .and_then(|file| Path::new(file).parent())
        .unwrap_or_else(|| Path::new("."));
    let reference = match &connection.credential {
        ConnectionCredential::Env { key } => SecretRef::new(SecretSource::Env, key.clone()),
        ConnectionCredential::File { path } => {
            let file = confined(project_dir, path)?;
            SecretRef::new(SecretSource::File, file.display().to_string())
        }
        _ => return None,
    };
    (resolver.resolve(&credential_name(name), &reference))
        .ok()
        .map(Value::String)
}

/// What `nika mcp approve` sends a remote MCP server bound to the connection `name` with
/// (ADR-158 §4, §7): the connection's call under its `mcp:` presentation, its credential resolved
/// now through the operator's resolver (the `env` and `file` stores, as a run resolves it).
///
/// # Errors
///
/// Why it cannot be sent, naming the connection and its store, never a value: the credential did
/// not resolve, or the project declares no such connection with an `mcp` presentation.
pub fn approve_connection(map: &ConnectionMap, name: &str) -> Result<McpConnection, String> {
    let Some((connection, presentation)) = map
        .get(name)
        .and_then(|connection| connection.mcp.as_ref().map(|mcp| (connection, mcp)))
    else {
        return Err(format!(
            "the project declares no connection `{name}` with an `mcp` presentation"
        ));
    };
    let resolver = crate::secret_resolver::EnvFileSecretResolver;
    let credentials: BTreeMap<String, Value> = resolve_one(&resolver, map, name)
        .map(|value| (name.to_owned(), value))
        .into_iter()
        .collect();
    bound_call(name, connection, presentation, &credentials)
        .map(|call| McpConnection::new(name, call))
}

/// The connection a `nika:fetch` call names, bound for its builtin: the base URL, the credential
/// the transport attaches (its header and value, the scheme applied), the literal headers, the
/// echo policy. `Ok(None)` when the call names no connection this run can bind (the builtin then
/// refuses it); `Err` naming the connection and its store, never a value, when its credential did
/// not resolve.
///
/// # Errors
///
/// The connection and its store, never a value, when its credential did not resolve.
pub fn call_connection(
    map: &ConnectionMap,
    (task, tool, args): (Option<&str>, &str, &Value),
    (credentials, tasks): (&BTreeMap<String, Value>, &BTreeMap<String, String>),
) -> Result<Option<CallConnection>, String> {
    if tool != "nika:fetch" {
        return Ok(None);
    }
    let Some(name) = args.get("connection").and_then(Value::as_str) else {
        return Ok(None);
    };
    // Only a task the check listed with this connection is bound: a call the check never saw
    // gets no credential (the builtin then refuses it, unbound).
    if task.and_then(|task| tasks.get(task)).map(String::as_str) != Some(name) {
        return Ok(None);
    }
    let Some((connection, presentation)) = map
        .get(name)
        .and_then(|connection| connection.http.as_ref().map(|http| (connection, http)))
    else {
        return Ok(None);
    };
    bound_call(name, connection, presentation, credentials).map(Some)
}

/// The call the connection `name` binds under `presentation` (`http:` for a fetch, `mcp:` for a
/// remote MCP server): its base URL, the credential the transport attaches (its header and value,
/// the scheme applied), its literal headers, its echo policy. `Err` names the connection and its
/// store, never a value, when its credential did not resolve.
fn bound_call(
    name: &str,
    connection: &Connection,
    presentation: &Presentation,
    credentials: &BTreeMap<String, Value>,
) -> Result<CallConnection, String> {
    let Some(value) = credentials.get(name).and_then(Value::as_str) else {
        return Err(format!(
            "the credential of connection `{name}` ({}) did not resolve · set it, then run again",
            connection.credential.describe()
        ));
    };
    let credential = RequestCredential::new(
        connection.origin(),
        presentation.header.clone(),
        Secret::new(Connection::header_value(presentation, value)),
    );
    Ok(CallConnection::new(
        connection.base_url.as_str(),
        (credential, Secret::new(value)),
        connection.headers.clone(),
        connection.on_echo == EchoPolicy::Fail,
    ))
}

/// What the run lends its MCP plane for each remote server the check bound to a connection
/// (ADR-158 §4), by server, never by task: the connection's call under its `mcp:` presentation,
/// or why its credential did not resolve (that server's call then fails before any request,
/// `NIKA-VAR-001`). Only the servers the report's bindings name; a server the check did not list
/// gets no credential.
#[must_use]
pub fn mcp_connections(
    map: &ConnectionMap,
    credentials: &BTreeMap<String, Value>,
    bindings: &[nika_check::ConnectionBinding],
) -> BTreeMap<String, Result<McpConnection, String>> {
    let mut out = BTreeMap::new();
    for binding in bindings {
        let Some(server) = binding.server.as_deref() else {
            continue;
        };
        let name = binding.connection.as_str();
        let Some((connection, presentation)) = map
            .get(name)
            .and_then(|connection| connection.mcp.as_ref().map(|mcp| (connection, mcp)))
        else {
            continue;
        };
        out.entry(server.to_owned()).or_insert_with(|| {
            bound_call(name, connection, presentation, credentials)
                .map(|call| McpConnection::new(name, call))
        });
    }
    out
}

/// A connection fetch's `path` as the request sends it (ADR-157 · stdlib §`nika:fetch`): rendered
/// from the author's text with each inserted value percent-encoded as one segment, every byte
/// outside the unreserved set escaped (`/`, `?`, `#` and `%` among them), so a value never forges
/// another request inside the API; the literal parts stay as written. A value that is `.` or
/// `..` would move the path, which no encoding prevents (the URL parser reads `%2e` as `.`), and
/// is refused. Any other call's arguments pass unchanged.
///
/// # Errors
///
/// Why the path cannot be sent: its text did not render, or a value it inserts is `.` or `..`.
pub fn encoded_path(
    tool: &str,
    raw: Option<&Value>,
    mut args: Value,
    scope: &nika_dataflow::expr::Scope<'_>,
) -> Result<Value, String> {
    let raw_path = (raw.and_then(Value::as_object))
        .filter(|raw| tool == "nika:fetch" && raw.contains_key("connection"))
        .and_then(|raw| raw.get("path"))
        .and_then(Value::as_str);
    let Some(raw_path) = raw_path.filter(|path| path.contains("${{")) else {
        return Ok(args);
    };
    let moved = std::cell::Cell::new(false);
    let encode = |value: &str| {
        if value == "." || value == ".." {
            moved.set(true);
        }
        segment(value)
    };
    let path = nika_dataflow::expr::render_encoded(raw_path, scope, &encode)
        .map_err(|error| format!("`path: {raw_path}` did not render: {error}"))?;
    if moved.get() {
        return Err(format!(
            "`path: {raw_path}` inserts `.` or `..`, which would move the path · a value \
             inserted into a connection path is one segment"
        ));
    }
    if let Some(args) = args.as_object_mut() {
        args.insert("path".to_owned(), Value::String(path));
    }
    Ok(args)
}

/// `value` percent-encoded as one path segment: every byte outside `A-Z a-z 0-9 - . _ ~` as `%XX`.
fn segment(value: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// The canonical credential file `path` names under `dir`, when it exists and stays under `dir`
/// once links are followed.
fn confined(dir: &Path, path: &str) -> Option<std::path::PathBuf> {
    // seam-bypass-ok: the identity of the operator's credential file, judged before its read
    let root = dir.canonicalize().ok()?;
    let file = dir.join(path).canonicalize().ok()?;
    file.starts_with(&root).then_some(file)
}

/// The credential stores of a project's connections, which no workflow reaches through its own
/// authority (ADR-157 · spec 10): every connection's credential file, by file identity, and
/// every env variable a connection reads (a process environment is then withheld too).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WithheldStores {
    files: Vec<nika_builtin::WithheldFile>,
    env_keys: BTreeSet<String>,
    /// Project files above a root that exist but cannot be read or parsed: their stores are
    /// unknown, so the run is refused rather than run without them.
    unread: Vec<(std::path::PathBuf, String)>,
    /// The project files that declare a connection: no run writes them, so none drops a
    /// connection or grants its credential for the next run.
    projects: Vec<nika_builtin::WithheldFile>,
}

impl WithheldStores {
    /// The stores of every connection `map` declares, bound by this workflow or not.
    #[must_use]
    pub fn of(map: &ConnectionMap) -> Self {
        let project_dir = map
            .project_file()
            .and_then(|file| Path::new(file).parent())
            .unwrap_or_else(|| Path::new("."));
        let mut stores = Self::default();
        if let Some(file) = map.project_file().filter(|_| map.names().next().is_some()) {
            stores
                .projects
                .push(nika_builtin::WithheldFile::of(Path::new(file)));
            // The project's MCP files beside it are withheld, as the project file is (ADR-158 §6).
            for state in nika_vocab::project::MCP_STATE_FILES {
                (stores.projects).push(nika_builtin::WithheldFile::of(&project_dir.join(state)));
            }
        }
        for name in map.names() {
            match map.get(name).map(|connection| &connection.credential) {
                Some(ConnectionCredential::File { path }) => stores
                    .files
                    .push(nika_builtin::WithheldFile::of(&project_dir.join(path))),
                Some(ConnectionCredential::Env { key }) => {
                    stores.env_keys.insert(key.clone());
                }
                _ => {}
            }
        }
        stores
    }

    /// The stores withheld from a run (ADR-157): those of the map the run was checked under,
    /// joined to [`Self::around`] its door's `roots`. Every door resolves them here: the CLI with
    /// a file, stdin, serve, the scheduler, cost review, `nika test`, and the compile and
    /// onboarding rooms.
    #[must_use]
    pub fn for_run(map: &ConnectionMap, roots: &[&Path]) -> Self {
        let mut stores = Self::of(map);
        stores.join(Self::around(roots));
        // The MCP registry and pins the run's plane reads sit at its project root, one of the
        // door's roots, which need not be the governing project's folder (a workflow run from a
        // subfolder): beside any project that declares a connection, each root's are withheld
        // too (ADR-158 §6).
        if !stores.projects.is_empty() {
            for root in roots {
                for state in nika_vocab::project::MCP_STATE_FILES {
                    let file = nika_builtin::WithheldFile::of(&root.join(state));
                    if !stores.projects.contains(&file) {
                        stores.projects.push(file);
                    }
                }
            }
        }
        stores
    }

    /// The stores of every `nika.yaml` found walking up to the filesystem root from each of
    /// `roots` (ADR-157): every project file on the way counts, not only the nearest, so a nested
    /// project never hides its parent's credential, and a workflow outside the working directory
    /// still withholds the working directory's project. The union fails closed; binding still
    /// follows the governing project file only. A project file that exists but cannot be read or
    /// parsed is recorded, and the run is refused before it resolves any secret.
    #[must_use]
    pub fn around(roots: &[&Path]) -> Self {
        let mut stores = Self::default();
        let mut seen = BTreeSet::new();
        for root in roots {
            let absolute = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
            // A symlinked root is walked at its canonical place too.
            let canonical = std::fs::canonicalize(root).ok(); // seam-bypass-ok: path identity only
            for start in std::iter::once(absolute).chain(canonical) {
                for dir in start.ancestors() {
                    let file = dir.join(nika_vocab::project::FILE_NAME);
                    if seen.insert(file.clone()) {
                        stores.read_project(&file);
                    }
                }
            }
        }
        stores
    }

    /// Join the stores the project file at `file` declares. Absent, it declares nothing; one this
    /// process may not read (an exec sandbox over a nested run) is out of reach of the workflow's
    /// builtins too, so it declares nothing either. Any other read error, and a file that does not
    /// parse, is recorded: the union fails closed and the run is refused
    /// ([`refuse_unread_projects`]).
    fn read_project(&mut self, file: &Path) {
        let text = match read_project_file(file) {
            Ok(Some(text)) => text,
            Ok(None) => return,
            Err(why) => {
                self.unread.push((file.to_path_buf(), why));
                return;
            }
        };
        match nika_vocab::project::parse(&text) {
            Ok(project) => {
                let map = ConnectionMap::from_project(file.display().to_string(), &project);
                self.join(Self::of(&map));
            }
            Err(e) => {
                let why = match e.line() {
                    Some(line) => format!("line {line} · {e}"),
                    None => e.to_string(),
                };
                self.unread.push((file.to_path_buf(), why));
            }
        }
    }

    /// Add `other`'s stores to these.
    pub fn extend(&mut self, other: Self) {
        self.join(other);
    }

    /// Add `other`'s stores to these.
    fn join(&mut self, other: Self) {
        for unread in other.unread {
            if !self.unread.contains(&unread) {
                self.unread.push(unread);
            }
        }
        for file in other.files {
            if !self.files.contains(&file) {
                self.files.push(file);
            }
        }
        for file in other.projects {
            if !self.projects.contains(&file) {
                self.projects.push(file);
            }
        }
        self.env_keys.extend(other.env_keys);
    }

    /// The first project file above a root that exists but could not be read or parsed, and why:
    /// while there is one, the stores are unknown and every reach to them is refused.
    #[must_use]
    pub fn unread(&self) -> Option<(&Path, &str)> {
        self.unread
            .first()
            .map(|(file, why)| (file.as_path(), why.as_str()))
    }

    /// Whether `identity` (a device and inode read from an open handle) is a credential file.
    #[must_use]
    pub fn holds_identity(&self, identity: (u64, u64)) -> bool {
        // A file of procfs while the environment is withheld: a `file` secret swapped to
        // `/proc/self/environ` after the run's judgment lands here.
        (self.environ() && nika_builtin::is_proc_device(identity.0))
            || self
                .files
                .iter()
                .any(|file| file.identity() == Some(identity))
    }

    /// The credential files, for the file builtins' boundary.
    #[must_use]
    pub fn files(&self) -> Vec<nika_builtin::WithheldFile> {
        self.files.clone()
    }

    /// The project files that declare a connection, for the file builtins' write boundary.
    #[must_use]
    pub fn projects(&self) -> Vec<nika_builtin::WithheldFile> {
        self.projects.clone()
    }

    /// Whether `name` is the env key a connection reads its credential from.
    #[must_use]
    pub fn withholds_env(&self, name: &str) -> bool {
        self.env_keys.contains(name)
    }

    /// Whether a connection reads its credential from the environment.
    #[must_use]
    pub fn environ(&self) -> bool {
        !self.env_keys.is_empty()
    }

    /// Whether reading `path` (as the filesystem reads it: links followed, by file identity)
    /// reaches one of these stores: a credential file, or a process environment while a
    /// connection reads the environment.
    #[must_use]
    pub fn holds(&self, path: &Path) -> bool {
        // A project file above that could not be read leaves the stores unknown: fail closed.
        !self.unread.is_empty()
            || self.files.iter().any(|file| file.is_reached_by(path))
            || (self.environ() && nika_builtin::is_process_environment(path))
    }
}

/// ADR-157 · an `exec:` runs in an OS jail that binds the literal prefix of each fs grant as a
/// subtree, each grant as the jail lists it ([`nika_exec_runner::sandbox_spec::jail_glob`]: `~/`
/// expanded, a relative grant under the run root, its `..` folded), so a grant the lexical walk
/// keeps off a credential file (`docs/*.md`) still binds the folder that holds it (`docs/`). A
/// run with an `exec:` task whose jail would bind a credential file is refused before any
/// spawn (`NIKA-AUTH-012`). The bound folder is judged at its canonical path (a `/tmp` grant
/// binds `/private/tmp` on macOS) and in any letter case.
///
/// # Errors
///
/// `CredentialStoreReached` (`NIKA-AUTH-012`), naming the grant whose jail binds a credential
/// file, a project file writable, or `/proc` while a connection reads the environment.
pub fn refuse_jail_reach(
    wf: &nika_schema::raw::RawWorkflow,
    stores: &WithheldStores,
    root: &Path,
    home: Option<&str>,
) -> Result<(), crate::RuntimeError> {
    let execs = (wf.tasks.iter())
        .any(|task| matches!(task.value.action, nika_schema::raw::RawAction::Exec(_)));
    let fs = wf.permits.as_ref().and_then(|p| p.value.fs.as_ref());
    let withholds = !stores.files.is_empty() || stores.environ() || !stores.projects.is_empty();
    let (true, Some(fs)) = (execs && withholds, fs) else {
        return Ok(());
    };
    let grants = (fs.read.iter().map(|g| ("read", g))).chain(fs.write.iter().map(|g| ("write", g)));
    for (access, grant) in grants {
        // The jail joins a relative grant under the root and folds it before it takes the literal
        // prefix, so a grant with none of its own (`**`, `*.txt`) binds the root.
        let listed = nika_exec_runner::sandbox_spec::jail_glob(root, grant, home);
        let Some(prefix) = nika_cap::jail_prefix(&listed) else {
            continue;
        };
        let bound = nika_builtin::WithheldFile::of(Path::new(prefix));
        let bound = bound.path().display().to_string().to_lowercase();
        let bound = bound.trim_end_matches('/');
        if stores.environ() && nika_cap::binds_proc(bound) {
            return Err(crate::RuntimeError::CredentialStoreReached {
                detail: format!(
                    "the jail of an `exec:` binds `{prefix}` (permits.fs.{access} `{grant}`), where \
                     Linux serves the engine's environment, and a project connection reads its \
                     credential from the environment · narrow the grant away from `/proc`"
                ),
            });
        }
        let reached = stores.files.iter().any(|file| covers(bound, file));
        if reached {
            return Err(crate::RuntimeError::CredentialStoreReached {
                detail: format!(
                    "the jail of an `exec:` binds `{prefix}` (permits.fs.{access} `{grant}`), \
                     which holds the credential file of a project connection · narrow the grant \
                     so the folder it binds leaves the credential out, or give the connection an \
                     env credential (`source: env`)"
                ),
            });
        }
        let project = (access == "write")
            .then(|| stores.projects.iter().find(|file| covers(bound, file)))
            .flatten();
        if let Some(project) = project {
            return Err(crate::RuntimeError::CredentialStoreReached {
                detail: format!(
                    "the jail of an `exec:` binds `{prefix}` writable (permits.fs.write \
                     `{grant}`), which holds `{}`, the project file that declares the project's \
                     connections · narrow the grant so the folder it binds leaves the project \
                     file out",
                    project.path().display()
                ),
            });
        }
    }
    Ok(())
}

/// The engine's own folder in the operator's home (`~/.nika`) takes no workflow write: a run whose
/// `permits.fs.write` grant binds that folder, a folder above it, or a path inside it is refused
/// before any task, whatever would write (`NIKA-AUTH-012`). Each grant is read as the jail lists
/// it ([`nika_exec_runner::sandbox_spec::jail_glob`]) under `home`; a grant with no literal folder
/// (`/**`) covers the whole tree. The grant's folder is compared, at its canonical place and with
/// its `..` folded, in any letter case, with each place of the engine's folder
/// ([`crate::guard_ledger::GuardHome::engine_places`]): `~/.nika` itself, and the folder a link
/// there names. A `~/.nika` whose places cannot be told (a link that leads through a further
/// link) refuses every write grant. Without a home, nothing is judged.
///
/// # Errors
///
/// `CredentialStoreReached` (`NIKA-AUTH-012`), naming the write grant that reaches `~/.nika`, or
/// the first write grant when the places of `~/.nika` cannot be told.
pub fn refuse_engine_folder_write(
    wf: &nika_schema::raw::RawWorkflow,
    root: &Path,
    home: Option<&crate::guard_ledger::GuardHome>,
) -> Result<(), crate::RuntimeError> {
    let fs = wf.permits.as_ref().and_then(|p| p.value.fs.as_ref());
    let (Some(home), Some(fs)) = (home, fs) else {
        return Ok(());
    };
    let places = match home.engine_places() {
        Ok(places) => places,
        Err(error) => {
            let Some(grant) = fs.write.first() else {
                return Ok(());
            };
            return Err(crate::RuntimeError::CredentialStoreReached {
                detail: format!(
                    "permits.fs.write `{grant}` cannot be judged against `~/.nika`, the engine's \
                     own folder in the home: {} · fix `~/.nika`, then run again",
                    home.said(&error)
                ),
            });
        }
    };
    let engines: Vec<String> = (places.iter())
        .map(|place| place.display().to_string().to_lowercase())
        .collect();
    let home_text = home.path().display().to_string();
    for grant in &fs.write {
        let listed = nika_exec_runner::sandbox_spec::jail_glob(root, grant, Some(&home_text));
        let prefix = match nika_cap::jail_prefix(&listed) {
            Some(prefix) => prefix,
            None if listed.starts_with('/') => "/",
            None => continue,
        };
        // The folder the grant binds holds a place of the engine's folder, is it, or sits inside
        // it: read as written and with its `..` folded, since a folder on the way may not exist.
        let reaches = |prefix: &str| {
            let bound = nika_builtin::WithheldFile::of(Path::new(prefix));
            let bound = bound.path().display().to_string().to_lowercase();
            let bound = bound.trim_end_matches('/');
            (engines.iter()).any(|engine| holds(bound, engine) || holds(engine, bound))
        };
        if reaches(prefix) || reaches(&nika_cap::lexically_normalize(prefix)) {
            return Err(crate::RuntimeError::CredentialStoreReached {
                detail: format!(
                    "permits.fs.write `{grant}` reaches `~/.nika`, the engine's own folder in the \
                     home, which no workflow writes · narrow the grant so it leaves `~/.nika` out"
                ),
            });
        }
    }
    Ok(())
}

/// Whether the folder `outer` (lower case, no trailing `/`) is `inner` or holds it.
fn holds(outer: &str, inner: &str) -> bool {
    inner == outer || inner.starts_with(&format!("{outer}/"))
}

/// Whether the folder `bound` (lower case, no trailing `/`) is `file` or holds it, in any letter
/// case.
fn covers(bound: &str, file: &nika_builtin::WithheldFile) -> bool {
    let file = file.path().display().to_string().to_lowercase();
    file == bound || file.starts_with(&format!("{bound}/"))
}

/// The connection each task's `nika:fetch` is bound to (task id → connection), from the check's
/// bindings. A remote MCP server's binding stays out: the plane holds it, keyed by server
/// ([`mcp_connections`]), and a task that fetches through one connection while it reaches a
/// server bound to another keeps its fetch's.
#[must_use]
pub fn fetch_connections(bindings: &[nika_check::ConnectionBinding]) -> BTreeMap<String, String> {
    (bindings.iter())
        .filter(|binding| binding.server.is_none())
        .map(|binding| (binding.task.clone(), binding.connection.clone()))
        .collect()
}

/// ADR-157 §11 · a stdio MCP server runs in a jail that binds the whole project folder, where a
/// `file` credential sits: a run that would start one while a credential file is withheld is
/// refused before any server starts (`NIKA-AUTH-012`). A remote server runs in no local jail
/// (ADR-158 §6): a server `remote` names as one (its registry entry's `url`) does not count. A
/// server part that holds a glob (`mcp:*`) may reach a stdio server and still counts.
///
/// # Errors
///
/// `CredentialStoreReached` (`NIKA-AUTH-012`), naming the task and the MCP server it would start
/// beside a credential file.
pub fn refuse_mcp_beside_file(
    wf: &nika_schema::raw::RawWorkflow,
    stores: &WithheldStores,
    remote: &dyn Fn(&str) -> bool,
) -> Result<(), crate::RuntimeError> {
    if stores.files.is_empty() {
        return Ok(());
    }
    let Some((task, server)) = (nika_check::mcp_server_sites(wf).into_iter())
        .find(|(_, server)| server.contains('*') || !remote(server))
    else {
        return Ok(());
    };
    Err(crate::RuntimeError::CredentialStoreReached {
        detail: format!(
            "the task `{task}` starts the MCP server `{server}`, whose jail binds the whole \
             project folder, which holds the credential file of a project connection · give the \
             connection an env credential (`source: env`)"
        ),
    })
}

/// Resolve the workflow's `secrets:` through `resolver`, each opened `file` store judged again on
/// its handle (ADR-157): a store whose open landed on a credential file refuses the run
/// (`NIKA-AUTH-012`) instead of staying unbound. Otherwise as `nika_secret::resolve_secrets`: a
/// miss leaves the secret unbound, and its reference fails closed.
///
/// # Errors
///
/// `CredentialStoreReached` (`NIKA-AUTH-012`), naming the secret whose open landed on a
/// credential file.
pub fn resolve_secrets_withholding(
    resolver: &dyn nika_secret::WorkflowSecretResolver,
    declared: &[(
        nika_schema::Spanned<String>,
        nika_schema::Spanned<SecretRef>,
    )],
    stores: &WithheldStores,
) -> Result<BTreeMap<String, Value>, crate::RuntimeError> {
    let mut out = BTreeMap::new();
    for (name, reference) in declared {
        let reached = std::cell::Cell::new(false);
        let withheld = |identity| {
            let held = stores.holds_identity(identity);
            reached.set(reached.get() || held);
            held
        };
        match resolver.resolve_withholding(&name.value, &reference.value, &withheld) {
            Ok(value) => {
                out.insert(name.value.clone(), Value::String(value));
            }
            Err(_) if reached.get() => {
                return Err(crate::RuntimeError::CredentialStoreReached {
                    detail: format!(
                        "the secret `{}` opened the credential file of a project connection \
                         (judged on the open file, after a name on its way changed), which no \
                         workflow holds",
                        name.value
                    ),
                });
            }
            Err(_) => {}
        }
    }
    Ok(out)
}

/// The text of the project file at `file`, read for the union of withheld stores as discovery reads
/// a governing one (`nika_vocab::project::read_project_file`: a bounded regular file, never a FIFO).
/// `None` when it is absent, or when this process may not read it (an exec sandbox over a nested
/// run: the workflow's builtins cannot reach it either); why it was not read otherwise, as text.
fn read_project_file(file: &Path) -> Result<Option<String>, String> {
    match nika_vocab::project::read_project_file(file) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// Refuse a run above which a project file exists but cannot be read or parsed (ADR-157): the
/// stores it declares are unknown, and the union of withheld stores fails closed. The refusal names
/// the file and why it was not read.
///
/// # Errors
///
/// `ProjectFileUnread` (`NIKA-AUTH-012`), naming the first project file above the run that
/// cannot be read, and why.
pub fn refuse_unread_projects(stores: &WithheldStores) -> Result<(), crate::RuntimeError> {
    let Some((file, why)) = stores.unread.first() else {
        return Ok(());
    };
    Err(crate::RuntimeError::ProjectFileUnread {
        detail: format!(
            "the project file `{}` above this run cannot be read ({why}), so the credential stores \
             it declares cannot be withheld · fix the file, or remove it",
            file.display()
        ),
    })
}

/// Refuse, before the run's secrets resolve, a declared secret that is a connection's credential
/// store: its env variable, or its credential file by FILE IDENTITY as the resolver will read it
/// (a `..` spelling, a symlinked parent or another working directory reach the same file), or a
/// process environment while a connection reads its credential from one (`NIKA-AUTH-012`).
///
/// # Errors
///
/// `CredentialStoreReached` (`NIKA-AUTH-012`), naming the declared secret that reads a
/// connection's credential store.
pub fn refuse_store_secrets(
    secrets: &[(
        nika_schema::Spanned<String>,
        nika_schema::Spanned<SecretRef>,
    )],
    stores: &WithheldStores,
) -> Result<(), crate::RuntimeError> {
    for (name, reference) in secrets {
        let (name, key) = (&name.value, &reference.value.key);
        let reached = match reference.value.source {
            SecretSource::Env => stores.env_keys.contains(key),
            SecretSource::File => {
                let file = Path::new(key);
                stores
                    .files
                    .iter()
                    .any(|withheld| withheld.is_reached_by(file))
                    || (stores.environ() && nika_builtin::is_process_environment(file))
            }
            SecretSource::Vault => false,
        };
        if reached {
            return Err(crate::RuntimeError::CredentialStoreReached {
                detail: format!(
                    "`secrets.{name}` reads the credential store of a project connection ({} \
                     {key}) · a workflow never holds it; the connection sends the credential \
                     itself",
                    reference.value.source
                ),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::{Value, json};

    use super::{ConnectionMap, call_connection};

    /// While a connection reads its credential from the environment, an `exec:` whose jail would
    /// bind `/proc`, an ancestor of it or a folder under it is refused before any spawn.
    #[test]
    fn an_exec_jail_over_proc_is_refused_beside_an_env_credential() {
        let project = "nika: p\nconnections:\n  api:\n    base_url: \"https://api.example.com\"\n    credential: { source: env, key: T }\n    http: { header: \"X-T\" }\n";
        let stores = super::WithheldStores::of(&ConnectionMap::from_project(
            "./nika.yaml",
            &nika_vocab::project::parse(project).expect("project"),
        ));
        let workflow = |grant: &str| {
            let yaml = format!(
                "nika: w\npermits:\n  exec: [\"cat\"]\n  fs: {{ read: [\"{grant}\"] }}\ntasks:\n  t:\n    exec: {{ command: [\"cat\", \"x\"] }}\n"
            );
            nika_schema::parse(
                &yaml,
                nika_schema::FileId::new(0),
                nika_schema::ParseMode::Strict,
            )
            .expect("parses")
        };
        let root = std::env::temp_dir();
        for grant in ["/proc/**", "/proc/self/**", "/proc"] {
            let refused = super::refuse_jail_reach(&workflow(grant), &stores, &root, None);
            assert!(
                format!("{refused:?}").contains("/proc"),
                "{grant}: {refused:?}"
            );
        }
        assert!(super::refuse_jail_reach(&workflow("/data/**"), &stores, &root, None).is_ok());
    }

    /// A run that would start a stdio MCP server while a credential file is withheld is refused
    /// before any server starts; with env credentials only, it is not.
    #[test]
    fn a_stdio_mcp_server_beside_a_credential_file_is_refused() {
        let wf = nika_schema::parse(
            "nika: w\npermits:\n  tools: [\"mcp:files/read\"]\ntasks:\n  t:\n    agent:\n      prompt: \"go\"\n      tools: [\"mcp:files/*\"]\n",
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("parses");
        let project = |credential: &str| {
            let yaml = format!(
                "nika: p\nconnections:\n  files:\n    base_url: \"https://files.example.com\"\n    credential: {credential}\n    http: {{ header: \"X-T\" }}\n"
            );
            super::WithheldStores::of(&ConnectionMap::from_project(
                "./nika.yaml",
                &nika_vocab::project::parse(&yaml).expect("project"),
            ))
        };
        let file = project("{ source: file, path: \"keys/api\" }");
        let stdio = |_: &str| false;
        let refused = super::refuse_mcp_beside_file(&wf, &file, &stdio);
        assert!(
            format!("{refused:?}").contains("MCP server `files`"),
            "{refused:?}"
        );
        let env = project("{ source: env, key: T }");
        assert!(super::refuse_mcp_beside_file(&wf, &env, &stdio).is_ok());
        // A remote server runs in no local jail: it does not count (ADR-158 §6).
        let remote = |server: &str| server == "files";
        assert!(super::refuse_mcp_beside_file(&wf, &file, &remote).is_ok());
        // A glob in the server part may reach a stdio server: it still counts.
        let globbed = nika_schema::parse(
            "nika: w\npermits:\n  tools: [\"mcp:files/read\"]\ntasks:\n  t:\n    agent:\n      prompt: \"go\"\n      tools: [\"mcp:*\"]\n",
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("parses");
        let every = |_: &str| true;
        let refused = super::refuse_mcp_beside_file(&globbed, &file, &every);
        assert!(
            format!("{refused:?}").contains("MCP server `*`"),
            "{refused:?}"
        );
        // An entry outside `mcp:` that may still admit an `mcp:` tool (`**`) counts the same way.
        let wide = nika_schema::parse(
            "nika: w\nmodel: mock/echo\npermits:\n  tools: [\"*\"]\ntasks:\n  t:\n    agent:\n      prompt: \"go\"\n      tools: [\"**\"]\n",
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("parses");
        let refused = super::refuse_mcp_beside_file(&wide, &file, &every);
        assert!(
            format!("{refused:?}").contains("MCP server `*`"),
            "{refused:?}"
        );
        // Unless the whole list takes every `mcp:` tool back: then it starts no MCP server.
        let narrowed = nika_schema::parse(
            "nika: w\nmodel: mock/echo\npermits:\n  tools: [\"*\"]\ntasks:\n  t:\n    agent:\n      prompt: \"go\"\n      tools: [\"**\", \"!mcp:**\"]\n",
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("parses");
        assert!(super::refuse_mcp_beside_file(&narrowed, &file, &every).is_ok());
    }

    /// A task's fetch keeps its own connection when the same task also reaches remote MCP servers
    /// bound to other connections: their bindings never enter the task map, so two servers of one
    /// task can never be handed one task's connection, nor take the fetch's.
    #[test]
    fn a_fetch_keeps_its_connection_beside_bound_mcp_servers() {
        let project = "nika: p\nconnections:\n  api:\n    base_url: \"https://api.example.com\"\n    credential: { source: env, key: API_T }\n    http: { header: \"X-T\" }\n  search:\n    base_url: \"https://search.example.com\"\n    credential: { source: env, key: SEARCH_T }\n    mcp: { header: \"Authorization\", scheme: \"Bearer\" }\n  docs:\n    base_url: \"https://docs.example.com\"\n    credential: { source: env, key: DOCS_T }\n    mcp: { header: \"Authorization\" }\n";
        let map = ConnectionMap::from_project(
            "/p/nika.yaml".to_owned(),
            &nika_vocab::project::parse(project).expect("project"),
        );
        let bind = |task: &str, name: &str| {
            let connection = map.get(name).expect("declared");
            nika_check::ConnectionBinding::of(
                task,
                (name, connection),
                "./nika.yaml",
                "H".to_owned(),
            )
        };
        let bindings = [
            bind("t", "api"),
            bind("t", "search").on_server("search"),
            bind("t", "docs").on_server("docs"),
            bind("u", "search").on_server("search"),
        ];
        let tasks = super::fetch_connections(&bindings);
        assert_eq!(tasks.get("t").map(String::as_str), Some("api"), "{tasks:?}");
        assert_eq!(
            tasks.get("u"),
            None,
            "an MCP binding binds no task: {tasks:?}"
        );
        assert_eq!(tasks.len(), 1, "{tasks:?}");
    }

    /// The plane gets one call per remote server the check bound, keyed by server, under the
    /// connection's `mcp:` presentation (the scheme applied), and the fetch bindings stay out. A
    /// credential that did not resolve is the reason the server's call fails, naming the
    /// connection and its store, never a value.
    #[test]
    fn each_bound_mcp_server_gets_its_connections_call() {
        let project = "nika: p\nconnections:\n  api:\n    base_url: \"https://api.example.com\"\n    credential: { source: env, key: API_T }\n    http: { header: \"X-T\" }\n  search:\n    base_url: \"https://search.example.com\"\n    credential: { source: env, key: SEARCH_T }\n    mcp: { header: \"Authorization\", scheme: \"Bearer\" }\n    headers: { X-Org: \"team\" }\n  docs:\n    base_url: \"https://docs.example.com\"\n    credential: { source: env, key: DOCS_T }\n    mcp: { header: \"X-Docs-Key\" }\n    on_echo: fail\n";
        let map = ConnectionMap::from_project(
            "/p/nika.yaml".to_owned(),
            &nika_vocab::project::parse(project).expect("project"),
        );
        let bind = |task: &str, name: &str| {
            let connection = map.get(name).expect("declared");
            nika_check::ConnectionBinding::of(task, (name, connection), "./nika.yaml", "H".into())
        };
        let bindings = [
            bind("t", "api"),
            bind("t", "search").on_server("search"),
            bind("u", "search").on_server("search"),
            bind("u", "docs").on_server("docs"),
        ];
        let credentials = BTreeMap::from([
            ("api".to_owned(), Value::String("api-key".to_owned())),
            ("search".to_owned(), Value::String("search-key".to_owned())),
        ]);
        let lent = super::mcp_connections(&map, &credentials, &bindings);
        assert_eq!(
            lent.keys().map(String::as_str).collect::<Vec<_>>(),
            ["docs", "search"],
            "by server, the fetch binding left out"
        );
        let search = lent["search"].as_ref().expect("resolved");
        assert_eq!(search.name, "search");
        assert_eq!(
            search.call.credential().origin(),
            "https://search.example.com"
        );
        assert_eq!(search.call.credential().header(), "Authorization");
        assert_eq!(
            search.call.credential().value().expose(),
            "Bearer search-key"
        );
        assert_eq!(search.call.raw().expose(), "search-key");
        assert_eq!(
            search.call.headers().get("X-Org").map(String::as_str),
            Some("team")
        );
        assert!(!search.call.echo_fails());
        assert_eq!(
            lent["docs"].as_ref().err().map(String::as_str),
            Some(
                "the credential of connection `docs` (env DOCS_T) did not resolve · set it, then \
                 run again"
            )
        );
    }

    /// An `exec:` jail binds the literal prefix of each fs grant as a subtree: a grant the
    /// lexical walk keeps off the credential (`docs/*.md` binds `docs/`) still binds it when the
    /// credential sits under that prefix, also through a `/tmp`-style alias or another letter
    /// case. Such a run is refused before any spawn; a grant beside the folder, or a run with no
    /// `exec:`, is not.
    #[test]
    fn an_exec_jail_that_binds_a_credential_file_is_refused() {
        let dir = std::env::temp_dir().join(format!("nika-jail-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let root = std::fs::canonicalize(&dir).expect("canonical");
        std::fs::create_dir_all(root.join("docs/keys")).expect("keys");
        std::fs::create_dir_all(root.join("out")).expect("out");
        std::fs::write(root.join("docs/keys/api"), "k").expect("key");
        let project = "nika: p\nconnections:\n  files:\n    base_url: \"https://files.example.com\"\n    credential: { source: file, path: \"docs/keys/api\" }\n    http: { header: \"X-T\" }\n";
        let map = ConnectionMap::from_project(
            root.join("nika.yaml").display().to_string(),
            &nika_vocab::project::parse(project).expect("project"),
        );
        let stores = super::WithheldStores::of(&map);
        let workflow = |grant: &str, action: &str| {
            let yaml = format!(
                "nika: w\npermits:\n  exec: [\"cat\"]\n  fs: {{ read: [\"{grant}\"] }}\ntasks:\n  t:\n    {action}\n"
            );
            nika_schema::parse(
                &yaml,
                nika_schema::FileId::new(0),
                nika_schema::ParseMode::Strict,
            )
            .expect("parses")
        };
        let exec = "exec: { command: [\"cat\", \"docs/a.md\"] }";
        for grant in ["docs/*.md", "DOCS/*.md", "docs/keys/api"] {
            let wf = workflow(grant, exec);
            assert!(
                super::refuse_jail_reach(&wf, &stores, &root, None).is_err(),
                "{grant} binds the credential's folder"
            );
        }
        let beside = workflow("out/*.md", exec);
        assert!(super::refuse_jail_reach(&beside, &stores, &root, None).is_ok());
        let no_exec = workflow("docs/*.md", "infer: { prompt: \"hi\" }");
        assert!(super::refuse_jail_reach(&no_exec, &stores, &root, None).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Discovery records the project files above the governing one that declare a connection,
    /// so the check refuses a write grant over them as the run withholds them; one that declares
    /// none is not recorded.
    #[test]
    fn discovery_records_the_project_files_above_that_declare_a_connection() {
        let dir = std::env::temp_dir().join(format!("nika-parents-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("mid/proj/w")).expect("dirs");
        let dir = std::fs::canonicalize(&dir).expect("canonical");
        let declares = "nika: p\nconnections:\n  api:\n    base_url: \"https://api.example.com\"\n    credential: { source: env, key: \"API_KEY\" }\n    http: { header: \"X-T\" }\n";
        std::fs::write(dir.join("nika.yaml"), declares).expect("top");
        std::fs::write(dir.join("mid/nika.yaml"), "nika: mid\n").expect("mid declares none");
        std::fs::write(dir.join("mid/proj/nika.yaml"), declares).expect("governing");
        let map = super::discover_for(&dir.join("mid/proj/w"));
        let top = dir.join("nika.yaml").display().to_string();
        assert_eq!(map.parent_projects(), [top]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The MCP registry and pins beside a project file that declares a connection are withheld
    /// from every write, as the project file is, whether they exist yet or not (ADR-158 §6).
    #[test]
    fn the_mcp_state_files_are_withheld_beside_the_project_file() {
        let dir = std::env::temp_dir().join(format!("nika-mcp-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".nika")).expect("dirs");
        let dir = std::fs::canonicalize(&dir).expect("canonical");
        std::fs::write(dir.join(".nika/mcp_pins.json"), "{}").expect("pins");
        let project = "nika: p\nconnections:\n  api:\n    base_url: \"https://api.example.com\"\n    credential: { source: env, key: \"API_KEY\" }\n    http: { header: \"X-T\" }\n";
        let map = ConnectionMap::from_project(
            dir.join("nika.yaml").display().to_string(),
            &nika_vocab::project::parse(project).expect("project"),
        );
        let projects = super::WithheldStores::of(&map).projects();
        for state in [".nika/mcp_pins.json", ".nika/mcp_servers.json"] {
            assert!(
                projects
                    .iter()
                    .any(|file| file.is_reached_by(&dir.join(state))),
                "{state}: {projects:?}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A workflow run from a subfolder of the project: its plane reads the MCP registry and pins
    /// at the run's root, not the governing project's folder, and both places are withheld.
    #[test]
    fn the_mcp_state_files_are_withheld_at_each_root_of_a_run() {
        let dir = std::env::temp_dir().join(format!("nika-mcp-roots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub/.nika")).expect("dirs");
        let dir = std::fs::canonicalize(&dir).expect("canonical");
        let project = "nika: p\nconnections:\n  api:\n    base_url: \"https://api.example.com\"\n    credential: { source: env, key: \"API_KEY\" }\n    http: { header: \"X-T\" }\n";
        std::fs::write(dir.join("nika.yaml"), project).expect("the project file");
        let sub = dir.join("sub");
        let map = super::discover_for(&sub);
        let projects = super::WithheldStores::for_run(&map, &[sub.as_path()]).projects();
        for at in [&dir, &sub] {
            for state in [".nika/mcp_pins.json", ".nika/mcp_servers.json"] {
                assert!(
                    projects
                        .iter()
                        .any(|file| file.is_reached_by(&at.join(state))),
                    "{}: {projects:?}",
                    at.join(state).display()
                );
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A run never rewrites a project file that declares a connection (ADR-157): an `exec:` jail
    /// that would bind its folder writable is refused, a read grant over it is not, and a
    /// project file above the workflow's root counts too. The file builtins get it as a write
    /// boundary.
    #[test]
    fn an_exec_jail_that_binds_a_project_file_writable_is_refused() {
        let dir = std::env::temp_dir().join(format!("nika-jail-project-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("proj/out")).expect("dirs");
        let root = std::fs::canonicalize(dir.join("proj")).expect("canonical");
        let project = "nika: p\nconnections:\n  api:\n    base_url: \"https://api.example.com\"\n    credential: { source: env, key: \"API_KEY\" }\n    http: { header: \"X-T\" }\n";
        std::fs::write(dir.join("nika.yaml"), project).expect("parent project file");
        let stores = super::WithheldStores::around(&[root.as_path()]);
        // The parent project file, and the project's two MCP files beside it.
        let kept: Vec<String> = (stores.projects().iter())
            .map(|file| file.path().display().to_string())
            .collect();
        assert_eq!(kept.len(), 3, "the parent project file is kept: {kept:?}");
        assert!(
            kept.iter().any(|path| path.ends_with("/nika.yaml")),
            "{kept:?}"
        );
        let workflow = |access: &str, grant: &str| {
            let yaml = format!(
                "nika: w\npermits:\n  exec: [\"touch\"]\n  fs: {{ {access}: [\"{grant}\"] }}\ntasks:\n  t:\n    exec: {{ command: [\"touch\", \"out/a\"] }}\n"
            );
            nika_schema::parse(
                &yaml,
                nika_schema::FileId::new(0),
                nika_schema::ParseMode::Strict,
            )
            .expect("parses")
        };
        let parent = dir.join("**").display().to_string();
        let refused = super::refuse_jail_reach(&workflow("write", &parent), &stores, &root, None);
        let said = format!("{refused:?}");
        assert!(
            said.contains("nika.yaml") && said.contains("writable"),
            "{said}"
        );
        let read = workflow("read", &parent);
        let read_ok = super::refuse_jail_reach(&read, &stores, &root, None).is_ok();
        assert!(read_ok, "a read grant over the project file is not refused");
        let out = workflow("write", "out/**");
        assert!(
            super::refuse_jail_reach(&out, &stores, &root, None).is_ok(),
            "a folder beside it"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A write grant with no literal prefix of its own (`**`, `*.txt`) binds the run root itself,
    /// as the jail joins it under the root before it takes the prefix: beside a project file that
    /// declares a connection at that root, the run is refused.
    #[test]
    fn a_write_grant_that_binds_the_root_beside_its_project_file_is_refused() {
        let dir = std::env::temp_dir().join(format!("nika-jail-root-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("out")).expect("dirs");
        let root = std::fs::canonicalize(&dir).expect("canonical");
        let project = "nika: p\nconnections:\n  api:\n    base_url: \"https://api.example.com\"\n    credential: { source: env, key: \"API_KEY\" }\n    http: { header: \"X-T\" }\n";
        std::fs::write(root.join("nika.yaml"), project).expect("project file");
        let stores = super::WithheldStores::around(&[root.as_path()]);
        let workflow = |grant: &str| {
            let yaml = format!(
                "nika: w\npermits:\n  exec: [\"touch\"]\n  fs: {{ write: [\"{grant}\"] }}\ntasks:\n  t:\n    exec: {{ command: [\"touch\", \"out/a\"] }}\n"
            );
            nika_schema::parse(
                &yaml,
                nika_schema::FileId::new(0),
                nika_schema::ParseMode::Strict,
            )
            .expect("parses")
        };
        for grant in ["**", "*.txt"] {
            let refused = super::refuse_jail_reach(&workflow(grant), &stores, &root, None);
            let said = format!("{refused:?}");
            assert!(
                said.contains("CredentialStoreReached") && said.contains("nika.yaml"),
                "{grant}: {said}"
            );
        }
        assert!(
            super::refuse_jail_reach(&workflow("out/**"), &stores, &root, None).is_ok(),
            "a folder beside the project file"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A read or a write grant with no literal prefix of its own (`**`, `*.txt`) binds the run
    /// root, as the jail joins it under the root; a grant that climbs out of the root
    /// (`../x/**`) binds the folder it lands on. Either one whose folder holds a connection's
    /// credential file is refused; a folder beside it is not.
    #[test]
    fn a_grant_is_judged_at_the_folder_the_jail_binds() {
        let dir = std::env::temp_dir().join(format!("nika-jail-bound-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("x/keys")).expect("keys");
        std::fs::create_dir_all(dir.join("w")).expect("w");
        let top = std::fs::canonicalize(&dir).expect("canonical");
        std::fs::write(top.join("x/keys/api"), "k").expect("key");
        let project = "nika: p\nconnections:\n  files:\n    base_url: \"https://files.example.com\"\n    credential: { source: file, path: \"x/keys/api\" }\n    http: { header: \"X-T\" }\n";
        let map = ConnectionMap::from_project(
            top.join("nika.yaml").display().to_string(),
            &nika_vocab::project::parse(project).expect("project"),
        );
        let stores = super::WithheldStores::of(&map);
        let judged = |access: &str, grant: &str, root: &std::path::Path| {
            let yaml = format!(
                "nika: w\npermits:\n  exec: [\"cat\"]\n  fs: {{ {access}: [\"{grant}\"] }}\ntasks:\n  t:\n    exec: {{ command: [\"cat\", \"a.txt\"] }}\n"
            );
            let wf = nika_schema::parse(
                &yaml,
                nika_schema::FileId::new(0),
                nika_schema::ParseMode::Strict,
            )
            .expect("parses");
            super::refuse_jail_reach(&wf, &stores, root, None)
        };
        let w = top.join("w");
        for access in ["read", "write"] {
            for (grant, root) in [("**", &top), ("*.txt", &top), ("../x/**", &w)] {
                let refused = format!("{:?}", judged(access, grant, root.as_path()));
                assert!(
                    refused.contains("CredentialStoreReached")
                        && refused.contains(&format!("permits.fs.{access} `{grant}`")),
                    "{access} {grant}: {refused}"
                );
            }
            for (grant, root) in [("**", &w), ("../w/**", &w)] {
                let beside = judged(access, grant, root.as_path());
                assert!(beside.is_ok(), "{access} {grant}: {beside:?}");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The refusal of a project file that does not parse is its own error, never the one of a
    /// workflow that reaches a credential store: it names the file and the line to fix, under the
    /// same code.
    #[test]
    fn a_project_file_that_does_not_parse_is_refused_with_its_line() {
        let dir = std::env::temp_dir().join(format!("nika-unread-line-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("nika.yaml");
        std::fs::write(&file, "nika: p\nceiling: \"0.50\"\n").expect("broken");
        let stores = super::WithheldStores::around(&[dir.as_path()]);
        let refused = super::refuse_unread_projects(&stores).expect_err("refused");
        assert!(
            matches!(refused, crate::RuntimeError::ProjectFileUnread { .. }),
            "{refused:?}"
        );
        let said = refused.to_string();
        let named = format!(
            "NIKA-AUTH-012 · the project file `{}` above this run cannot be read (line 2 · \
             project.bad-value · ",
            file.display()
        );
        assert!(said.starts_with(&named), "{said}");
        assert_eq!(refused.spec_code(), "NIKA-AUTH-012");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The union fails closed: a project file above a root that exists but does not parse refuses
    /// the run, and the refusal names it. A missing one declares nothing.
    #[test]
    fn an_unreadable_project_file_above_a_run_refuses_it() {
        let dir = std::env::temp_dir().join(format!("nika-unread-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("proj")).expect("proj");
        std::fs::write(dir.join("nika.yaml"), "connections: [ not a project").expect("broken");
        let stores = super::WithheldStores::around(&[dir.join("proj").as_path()]);
        let refused = super::refuse_unread_projects(&stores);
        let said = format!("{refused:?}");
        assert!(
            said.contains("nika.yaml") && said.contains("cannot be read"),
            "{said}"
        );
        // A FIFO named like a project file is refused, never read (it would hang the run).
        std::fs::remove_file(dir.join("nika.yaml")).expect("remove");
        #[cfg(unix)]
        {
            #[allow(clippy::disallowed_types)] // test fixture: the system's mkfifo makes the FIFO
            let made = std::process::Command::new("mkfifo")
                .arg(dir.join("nika.yaml"))
                .status();
            if made.is_ok_and(|status| status.success()) {
                let stores = super::WithheldStores::around(&[dir.join("proj").as_path()]);
                let said = format!("{:?}", super::refuse_unread_projects(&stores));
                assert!(said.contains("not a regular file"), "{said}");
            }
        }
        let _ = std::fs::remove_file(dir.join("nika.yaml"));
        // An oversized one is refused too.
        std::fs::write(dir.join("nika.yaml"), vec![b'#'; (1 << 20) + 8]).expect("big");
        let stores = super::WithheldStores::around(&[dir.join("proj").as_path()]);
        assert!(format!("{:?}", super::refuse_unread_projects(&stores)).contains("more than"));
        // While a project file above is unread, every reach to a store fails closed.
        assert!(
            stores.holds(&dir.join("proj/anything")),
            "unknown stores are held"
        );
        std::fs::remove_file(dir.join("nika.yaml")).expect("remove");
        let stores = super::WithheldStores::around(&[dir.join("proj").as_path()]);
        assert!(
            super::refuse_unread_projects(&stores).is_ok(),
            "nothing above declares nothing"
        );
        assert!(!stores.holds(&dir.join("proj/anything")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Which stores are withheld is ONE rule: the union of the connection stores of every
    /// `nika.yaml` found walking up to the filesystem root from each root a door uses. A nested
    /// project file does not hide its parent's stores (N2), and a workflow outside the working
    /// directory still withholds the working directory's project (N1).
    #[test]
    fn every_project_file_up_from_every_root_is_withheld() {
        let dir = std::env::temp_dir().join(format!("nika-union-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let project = |at: &std::path::Path, credential: &str| {
            std::fs::create_dir_all(at).expect("dir");
            let yaml = format!(
                "nika: p\nconnections:\n  c:\n    base_url: \"https://c.example.com\"\n    credential: {credential}\n    http: {{ header: \"X-T\" }}\n"
            );
            std::fs::write(at.join("nika.yaml"), yaml).expect("project");
        };
        // proj/ holds a file credential; proj/tools/ is a nested project with an env one;
        // shared/ is a sibling folder with no project of its own.
        project(&dir.join("proj"), "{ source: file, path: \"keys/api\" }");
        std::fs::create_dir_all(dir.join("proj/keys")).expect("keys");
        std::fs::write(dir.join("proj/keys/api"), "k").expect("key");
        project(&dir.join("proj/tools"), "{ source: env, key: TOOLS_T }");
        std::fs::create_dir_all(dir.join("shared")).expect("shared");
        let key = dir.join("proj/keys/api");
        // N2: from the nested project, the parent's file store is withheld too.
        let nested = super::WithheldStores::around(&[dir.join("proj/tools").as_path()]);
        assert!(nested.holds(&key), "the parent project's store");
        assert!(
            nested.withholds_env("TOOLS_T"),
            "the nested project's own store"
        );
        // N1: a workflow in shared/ run from proj/: both roots count.
        let both = super::WithheldStores::around(&[
            dir.join("shared").as_path(),
            dir.join("proj").as_path(),
        ]);
        assert!(both.holds(&key));
        let alone = super::WithheldStores::around(&[dir.join("shared").as_path()]);
        assert!(
            !alone.holds(&key),
            "a folder with no project above it withholds nothing of proj"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A resolver whose open of a declared `file` secret lands on a withheld credential file
    /// refuses the run (`NIKA-AUTH-012`), instead of leaving the secret unbound.
    #[test]
    fn a_secret_whose_open_lands_on_a_credential_file_refuses_the_run() {
        use nika_schema::Spanned;
        use nika_vocab::secret::{SecretRef, SecretSource};
        struct OpensTheStore((u64, u64));
        impl nika_secret::WorkflowSecretResolver for OpensTheStore {
            fn resolve(
                &self,
                name: &str,
                _: &SecretRef,
            ) -> Result<String, nika_secret::SecretResolveError> {
                Err(nika_secret::SecretResolveError {
                    name: name.to_owned(),
                    reason: "unused".to_owned(),
                })
            }
            fn resolve_withholding(
                &self,
                name: &str,
                reference: &SecretRef,
                withheld: &dyn Fn((u64, u64)) -> bool,
            ) -> Result<String, nika_secret::SecretResolveError> {
                if withheld(self.0) {
                    return self.resolve(name, reference);
                }
                Ok("value".to_owned())
            }
        }
        let dir = std::env::temp_dir().join(format!("nika-open-store-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("keys")).expect("keys");
        std::fs::write(dir.join("keys/api"), "k").expect("key");
        let project = "nika: p\nconnections:\n  files:\n    base_url: \"https://files.example.com\"\n    credential: { source: file, path: \"keys/api\" }\n    http: { header: \"X-T\" }\n";
        let stores = super::WithheldStores::of(&ConnectionMap::from_project(
            dir.join("nika.yaml").display().to_string(),
            &nika_vocab::project::parse(project).expect("project"),
        ));
        let identity = stores.files()[0].identity().expect("an identity");
        let secrets = vec![(
            Spanned::new("k".to_owned(), nika_schema::Span::default()),
            Spanned::new(
                SecretRef::new(SecretSource::File, "notes.txt"),
                nika_schema::Span::default(),
            ),
        )];
        // No resolved value is ever printed, even by a failing assertion.
        let refused =
            super::resolve_secrets_withholding(&OpensTheStore(identity), &secrets, &stores);
        let said = refused
            .err()
            .map(|error| error.to_string())
            .unwrap_or_default();
        assert!(
            said.contains("opened the credential file"),
            "a file secret whose open lands on the credential file is refused"
        );
        let other = super::resolve_secrets_withholding(&OpensTheStore((1, 1)), &secrets, &stores);
        let read = other.is_ok_and(|values| values.get("k") == Some(&serde_json::json!("value")));
        assert!(read, "a file secret whose open lands elsewhere is read");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A declared `file` secret that names a process environment, at any of the paths Linux
    /// serves it from, is refused while a connection reads the environment.
    #[test]
    fn a_secret_naming_any_process_environment_is_refused() {
        use nika_schema::Spanned;
        use nika_vocab::secret::{SecretRef, SecretSource};
        let project = "nika: p\nconnections:\n  api:\n    base_url: \"https://api.example.com\"\n    credential: { source: env, key: T }\n    http: { header: \"X-T\" }\n";
        let stores = super::WithheldStores::of(&ConnectionMap::from_project(
            "./nika.yaml",
            &nika_vocab::project::parse(project).unwrap(),
        ));
        for key in [
            "/proc/1/task/1/environ",
            "/proc/thread-self/environ",
            "/proc/self/environ",
        ] {
            let secrets = vec![(
                Spanned::new("k".to_owned(), nika_schema::Span::default()),
                Spanned::new(
                    SecretRef::new(SecretSource::File, key),
                    nika_schema::Span::default(),
                ),
            )];
            assert!(
                super::refuse_store_secrets(&secrets, &stores).is_err(),
                "{key}"
            );
        }
    }

    /// A connection is bound only for the task the check listed with it: another task, a task
    /// listed with another connection, and a call off the attempt loop get no credential.
    #[test]
    fn only_a_listed_task_is_bound() {
        let project = "nika: p\nconnections:\n  api:\n    base_url: \"https://api.example.com\"\n    credential: { source: env, key: T }\n    http: { header: \"X-T\" }\n";
        let map = ConnectionMap::from_project(
            "./nika.yaml",
            &nika_vocab::project::parse(project).unwrap(),
        );
        let credentials =
            BTreeMap::from([("api".to_owned(), Value::String("key-0123456789".to_owned()))]);
        let tasks = BTreeMap::from([
            ("listed".to_owned(), "api".to_owned()),
            ("other".to_owned(), "files".to_owned()),
        ]);
        let args = json!({ "connection": "api", "path": "/x" });
        let bind =
            |task| call_connection(&map, (task, "nika:fetch", &args), (&credentials, &tasks));
        assert!(bind(Some("listed")).unwrap().is_some());
        for task in [Some("unseen"), Some("other"), None] {
            assert!(bind(task).unwrap().is_none(), "{task:?}");
        }
    }

    /// A remote MCP server's binding resolves its connection's credential, as a fetch's does:
    /// the run sends it on every request to the server, and the masker hides it.
    #[test]
    fn a_fetch_and_a_bound_mcp_server_resolve_their_credentials() {
        use nika_vocab::secret::SecretRef;
        struct Answers(std::sync::Mutex<Vec<String>>);
        impl nika_secret::WorkflowSecretResolver for Answers {
            fn resolve(
                &self,
                name: &str,
                _: &SecretRef,
            ) -> Result<String, nika_secret::SecretResolveError> {
                (self
                    .0
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner))
                .push(name.to_owned());
                Ok("key-0123456789".to_owned())
            }
        }
        let project = "nika: p\nconnections:\n  api:\n    base_url: \"https://api.example.com\"\n    credential: { source: env, key: API_T }\n    http: { header: \"X-T\" }\n  search:\n    base_url: \"https://mcp.example.com\"\n    credential: { source: env, key: SEARCH_T }\n    mcp: { header: \"Authorization\", scheme: \"Bearer\" }\n";
        let map = ConnectionMap::from_project(
            "./nika.yaml",
            &nika_vocab::project::parse(project).expect("project"),
        );
        let wf = nika_schema::parse(
            "nika: w\npermits:\n  net: { http: [\"api.example.com\", \"mcp.example.com\"] }\n  tools: [\"nika:fetch\", \"mcp:search/query\"]\ntasks:\n  f:\n    invoke: { tool: \"nika:fetch\", args: { connection: api, path: \"/x\", mode: raw } }\n  s:\n    invoke: { tool: \"mcp:search/query\" }\n",
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("parses");
        let registry = r#"{"mcp_servers_format":1,"servers":{"search":{"url":"https://mcp.example.com/mcp","connection":"search"}}}"#;
        let report = nika_check::check_composed_connected(
            &wf,
            "w.nika",
            &mut |path: &str| match path {
                ".nika/mcp_servers.json" => Ok(registry.to_owned()),
                other => Err(format!("absent: {other}")),
            },
            &map,
        );
        assert!(report.is_clean(), "{:?}", report.findings);
        assert_eq!(report.connections.connection_bindings.len(), 2);
        let answers = Answers(std::sync::Mutex::default());
        let credentials = super::resolve_credentials(&answers, &map, &report);
        assert_eq!(
            credentials.keys().map(String::as_str).collect::<Vec<_>>(),
            ["api", "search"]
        );
        assert_eq!(
            answers
                .0
                .into_inner()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .len(),
            2,
            "each store is read once"
        );
    }

    fn parsed(yaml: &str) -> nika_schema::raw::RawWorkflow {
        nika_schema::parse(
            yaml,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("parses")
    }

    /// A write grant whose folder is the engine's own folder in the home, holds it or lies
    /// inside it is refused before any task, whatever would write (`NIKA-AUTH-012`); a grant
    /// beside it is not, and a run with no home judges none.
    #[test]
    fn a_write_grant_reaching_the_engine_folder_is_refused() {
        let dir = std::env::temp_dir().join(format!("nika-engine-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("home/.nika/guard")).expect("engine folder");
        std::fs::create_dir_all(dir.join("home/work/proj")).expect("project");
        let home = std::fs::canonicalize(dir.join("home")).expect("canonical");
        let h = home.display().to_string();
        let guard = crate::guard_ledger::GuardHome::at(&home).expect("the home");
        let root = home.join("work/proj");
        let judged = |grant: &str, home: Option<&crate::guard_ledger::GuardHome>| {
            let wf = parsed(&format!(
                "nika: w\npermits:\n  tools: [\"nika:write\"]\n  fs: {{ write: [\"{grant}\"] }}\ntasks:\n  t:\n    invoke: {{ tool: \"nika:write\", args: {{ path: \"a.txt\", content: \"x\" }} }}\n"
            ));
            super::refuse_engine_folder_write(&wf, &root, home)
        };
        let reaching = [
            "~/.nika/**".to_owned(),
            "~/.nika".to_owned(),
            "~/.nika/guard/held.json".to_owned(),
            "~/**".to_owned(),
            "../../**".to_owned(),
            "../../.nika/guard/**".to_owned(),
            format!("{h}/**"),
            format!("{h}/work/../.nika/**"),
            format!("{h}/missing/../.nika/**"),
            "/**".to_owned(),
            "/*.txt".to_owned(),
        ];
        for grant in &reaching {
            let refused = refusal(judged(grant, Some(&guard)));
            assert_eq!(refused, Some(engine_reached(grant)), "{grant}");
        }
        for grant in [
            "out/**",
            "~/work/**",
            "~/.nikarc",
            "~/.nika-other/**",
            "../**",
        ] {
            let admitted = refusal(judged(grant, Some(&guard)));
            assert_eq!(admitted, None, "{grant} stays beside it");
        }
        let unjudged = refusal(judged("~/.nika/**", None));
        assert_eq!(unjudged, None, "no home judges nothing");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The code and the detail of a refusal, `None` when admitted.
    fn refusal(result: Result<(), crate::RuntimeError>) -> Option<(String, String)> {
        let error = result.err()?;
        let code = error.spec_code();
        let detail = match error {
            crate::RuntimeError::CredentialStoreReached { detail } => detail,
            other => format!("{other:?}"),
        };
        Some((code, detail))
    }

    /// The refusal of a write grant that reaches the engine's own folder.
    fn engine_reached(grant: &str) -> (String, String) {
        let detail = format!(
            "permits.fs.write `{grant}` reaches `~/.nika`, the engine's own folder in the home, \
             which no workflow writes · narrow the grant so it leaves `~/.nika` out"
        );
        ("NIKA-AUTH-012".to_owned(), detail)
    }

    /// `~/.nika` a link to a folder elsewhere: a grant reaching that folder is refused as one
    /// reaching `~/.nika` is, and one beside it is not.
    #[cfg(unix)]
    #[test]
    fn a_write_grant_reaching_where_the_engine_folder_links_is_refused() {
        let dir = std::env::temp_dir().join(format!("nika-engine-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for folder in ["home/work", "data/nika/guard", "data/beside"] {
            std::fs::create_dir_all(dir.join(folder)).expect("folder");
        }
        let top = std::fs::canonicalize(&dir).expect("canonical");
        std::os::unix::fs::symlink(top.join("data/nika"), top.join("home/.nika")).expect("link");
        let guard = crate::guard_ledger::GuardHome::at(&top.join("home")).expect("the home");
        let root = top.join("home/work");
        let t = top.display().to_string();
        let judged = |grant: &str| {
            let wf = parsed(&format!(
                "nika: w\npermits:\n  tools: [\"nika:write\"]\n  fs: {{ write: [\"{grant}\"] }}\ntasks:\n  t:\n    invoke: {{ tool: \"nika:write\", args: {{ path: \"a.txt\", content: \"x\" }} }}\n"
            ));
            super::refuse_engine_folder_write(&wf, &root, Some(&guard))
        };
        for grant in [
            format!("{t}/data/**"),
            format!("{t}/data/nika/**"),
            format!("{t}/data/nika/guard/held.json"),
            "~/.nika/**".to_owned(),
            "~/**".to_owned(),
        ] {
            assert_eq!(
                refusal(judged(&grant)),
                Some(engine_reached(&grant)),
                "{grant}"
            );
        }
        assert_eq!(refusal(judged(&format!("{t}/data/beside/**"))), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `~/.nika` a link whose folder is named through a further link: no place of the engine's
    /// folder can be told, so every write grant is refused, one beside it too; a run with no
    /// write grant is not.
    #[cfg(unix)]
    #[test]
    fn a_write_grant_under_an_engine_folder_link_through_a_further_link_is_refused() {
        let dir = std::env::temp_dir().join(format!("nika-engine-chain-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for folder in ["home/work", "real/nika", "data", "beside"] {
            std::fs::create_dir_all(dir.join(folder)).expect("folder");
        }
        let top = std::fs::canonicalize(&dir).expect("canonical");
        std::os::unix::fs::symlink(top.join("real"), top.join("data/cfg")).expect("link");
        std::os::unix::fs::symlink(top.join("data/cfg/nika"), top.join("home/.nika"))
            .expect("link");
        let guard = crate::guard_ledger::GuardHome::at(&top.join("home")).expect("the home");
        let root = top.join("home/work");
        let t = top.display().to_string();
        let judged = |fs: &str| {
            let wf = parsed(&format!(
                "nika: w\npermits:\n  tools: [\"nika:write\"]\n  fs: {fs}\ntasks:\n  t:\n    invoke: {{ tool: \"nika:write\", args: {{ path: \"a.txt\", content: \"x\" }} }}\n"
            ));
            super::refuse_engine_folder_write(&wf, &root, Some(&guard))
        };
        for grant in [format!("{t}/data/**"), format!("{t}/beside/**")] {
            let detail = format!(
                "permits.fs.write `{grant}` cannot be judged against `~/.nika`, the engine's own \
                 folder in the home: `~/.nika` is a symbolic link to `{t}/data/cfg/nika`, which \
                 resolves through a further link to `{t}/real/nika`: the engine follows the one \
                 link at `~/.nika` and none past it, so it must name `{t}/real/nika` itself · fix \
                 `~/.nika`, then run again"
            );
            assert_eq!(
                refusal(judged(&format!("{{ write: [\"{grant}\"] }}"))),
                Some(("NIKA-AUTH-012".to_owned(), detail)),
                "{grant}"
            );
        }
        assert_eq!(
            refusal(judged(&format!("{{ read: [\"{t}/beside/**\"] }}"))),
            None
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The jail folds a grant's `..` against the run root as it is named, so under a root
    /// reached through a symbolic link `../x/**` binds the `x` beside the link, never the one
    /// beside its target: the folder the jail binds is the one judged.
    #[cfg(unix)]
    #[test]
    fn a_grant_under_a_linked_root_is_judged_where_the_jail_binds_it() {
        let dir = std::env::temp_dir().join(format!("nika-jail-linked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for folder in ["x/keys", "deep/real", "deep/x/keys"] {
            std::fs::create_dir_all(dir.join(folder)).expect("folder");
        }
        let top = std::fs::canonicalize(&dir).expect("canonical");
        std::os::unix::fs::symlink(top.join("deep/real"), top.join("link")).expect("link");
        let stores_at = |credential: &str| {
            std::fs::write(top.join(credential), "k").expect("key");
            let project = format!(
                "nika: p\nconnections:\n  files:\n    base_url: \"https://files.example.com\"\n    credential: {{ source: file, path: \"{credential}\" }}\n    http: {{ header: \"X-T\" }}\n"
            );
            super::WithheldStores::of(&ConnectionMap::from_project(
                top.join("nika.yaml").display().to_string(),
                &nika_vocab::project::parse(&project).expect("project"),
            ))
        };
        let wf = parsed(
            "nika: w\npermits:\n  exec: [\"cat\"]\n  fs: { write: [\"../x/**\"] }\ntasks:\n  t:\n    exec: { command: [\"cat\", \"a.txt\"] }\n",
        );
        let root = top.join("link");
        let beside_link = stores_at("x/keys/api");
        let refused = refusal(super::refuse_jail_reach(&wf, &beside_link, &root, None));
        let detail = format!(
            "the jail of an `exec:` binds `{}/x` (permits.fs.write `../x/**`), which holds the \
             credential file of a project connection · narrow the grant so the folder it binds \
             leaves the credential out, or give the connection an env credential (`source: env`)",
            top.display()
        );
        assert_eq!(refused, Some(("NIKA-AUTH-012".to_owned(), detail)));
        let beside_target = stores_at("deep/x/keys/api");
        let admitted = refusal(super::refuse_jail_reach(&wf, &beside_target, &root, None));
        assert_eq!(admitted, None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
