// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a project's connections refuse, as pure data and rules (ADR-157): a finding, a binding, an
//! offer, and the store rules that need no workflow (a secret, an env passthrough, an fs grant, an
//! exec jail over `/proc`). The check composes them with the rules that read the workflow itself.

use super::ConnectionMap;

/// The code of a reach to a connection's credential store.
pub const STORE_CODE: &str = "NIKA-AUTH-012";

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

/// Where one connection fetch sends a credential: what the human reads before the run.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct ConnectionBinding {
    /// The task.
    pub task: String,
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
    /// credential riding `header`.
    #[must_use]
    pub fn of(
        task: &str,
        (name, connection): (&str, &super::Connection),
        project_file: &str,
        header: String,
    ) -> Self {
        Self {
            task: task.to_owned(),
            connection: name.to_owned(),
            credential: connection.credential.describe(),
            store: connection.credential.clone(),
            project_file: project_file.to_owned(),
            origin: connection.origin(),
            header,
        }
    }

    /// The binding line: `secret api (env API_TOKEN, ./nika.yaml) → https://api.example.com
    /// (X-Api-Token)`.
    #[must_use]
    pub fn line(&self) -> String {
        format!(
            "secret {} ({}, {}) → {} ({})",
            self.connection, self.credential, self.project_file, self.origin, self.header
        )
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
        let site = if child.is_empty() {
            format!("secrets.{}", secret.value)
        } else {
            format!("secrets.{} of {child}", secret.value)
        };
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
        let site = if child.is_empty() {
            "permits.env".to_owned()
        } else {
            format!("permits.env of {child}")
        };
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

/// The `permits.fs.read` and `permits.fs.write` grants that cover a connection's credential file
/// (a write would swap the operator's credential for the author's), read as the operator's
/// machine reads them: a relative path from the project's directory, `~/` against the operator's
/// home, any letter case (it fails closed on a case-sensitive volume), and the credential at its
/// canonical path and its macOS `/private` alias too. One finding per grant site.
#[must_use]
pub fn grant_reaches(permits: &nika_cap::Permits, map: &ConnectionMap) -> Vec<ConnectionFinding> {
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
        for (write, site) in [(false, "permits.fs.read"), (true, "permits.fs.write")] {
            let covered = files.iter().any(|file| {
                permits.allows_path(file, write)
                    || if write {
                        permits.jail_admits_write(file)
                    } else {
                        permits.jail_admits_read(file)
                    }
            });
            if covered {
                out.push(ConnectionFinding::at_site(
                    site.to_owned(),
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

/// The `permits.fs.write` grants that cover a project file declaring connections, the governing
/// one or one above it, as a file builtin writes or as an `exec:` jail binds (ADR-157): a run
/// that rewrote it could drop a connection, or grant a workflow its credential, for every later
/// run. Spelled as the store rule reads a credential file (relative to the governing project's
/// folder, absolute, `~/`, any letter case). One finding per file covered.
#[must_use]
pub fn project_write_reaches(
    permits: &nika_cap::Permits,
    map: &ConnectionMap,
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
    // that declares one counts whatever the governing file declares.
    let mut files = Vec::new();
    if !map.connections().is_empty() {
        files.push((governing, credential_paths(map, &name(governing))));
    }
    for parent in map.parent_projects() {
        let mut spellings = vec![nika_cap::lexically_normalize(parent)];
        // From the governing project's folder, `../nika.yaml` and so on up.
        let folder = std::path::Path::new(parent).parent();
        if let (true, Some(folder)) = (base.is_absolute(), folder) {
            let depth = base
                .components()
                .count()
                .saturating_sub(folder.components().count());
            spellings.push(format!("{}{}", "../".repeat(depth), name(parent)));
        }
        files.push((parent.as_str(), spellings));
    }
    let mut out = Vec::new();
    for (file, spellings) in files {
        let covered = (spellings.iter())
            .map(|spelling| spelling.to_lowercase())
            .any(|spelling| {
                permits.allows_path(&spelling, true) || permits.jail_admits_write(&spelling)
            });
        if covered {
            out.push(ConnectionFinding::at_site(
                "permits.fs.write".to_owned(),
                STORE_CODE,
                format!(
                    "permits.fs.write covers `{file}`, a project file that declares the \
                     project's connections, which no workflow writes"
                ),
                format!("narrow permits.fs.write to paths that leave out `{file}` and its folder"),
            ));
        }
    }
    out
}

/// While a connection reads its credential from the environment, an `exec:` whose jail would bind
/// `/proc`, an ancestor of it or a folder under it could read the engine's environment through
/// `/proc/<ppid>/environ`: one finding per such grant (ADR-157 · AUTH-012). The caller asks only
/// when the workflow runs an `exec:`.
#[must_use]
pub fn proc_grant_reaches(
    permits: &nika_cap::Permits,
    map: &ConnectionMap,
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
    for (site, grant) in grants {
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
        out.push(ConnectionFinding::at_site(
            site.to_owned(),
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
