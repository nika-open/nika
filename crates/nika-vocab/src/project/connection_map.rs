// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The project's connections as a surface reads them (ADR-157): the project file they come from,
//! each declaration by name, and why a surface read none. Pure data, no I/O: the check judges a
//! workflow against it, and the run binds and withholds from it.

use std::collections::BTreeMap;

use super::{Connection, Project};

/// The project's connections as the check reads them: the project file they come from, and each
/// declaration by name. Empty when no project file governs the workflow; a connection fetch is
/// then refused, never guessed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConnectionMap {
    project_file: Option<String>,
    connections: BTreeMap<String, Connection>,
    refused: Option<String>,
    /// Why the surface that built this map read no project file, said in its refusal.
    not_read: Option<NotRead>,
    /// The operator's home, so the store rule reads a `~/` or `$HOME/` grant as the run does.
    home: Option<String>,
    /// Each file credential's canonical path, by connection name (a `/tmp` project is
    /// `/private/tmp` on macOS): the store rule judges a grant against it too.
    canonical: BTreeMap<String, String>,
    /// The project files above the governing one that declare a connection: no workflow writes
    /// them either (the run withholds the whole union).
    parent_projects: Vec<String>,
}

impl ConnectionMap {
    /// No project file: every connection fetch is refused.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A workflow read from stdin: it has no directory, so no project file governs it.
    #[must_use]
    pub fn not_read_stdin() -> Self {
        Self::reading_none(NotRead::Stdin)
    }

    /// A child workflow's map: a child binds no connection, only the root workflow does (it is
    /// checked and run with this map, so both say so, with `NIKA-AUTH-012`).
    #[must_use]
    pub fn for_child() -> Self {
        Self::reading_none(NotRead::Child)
    }

    /// A surface that does not read the project file (an editor's live check, a repair pass):
    /// every connection fetch is refused, saying the surface did not read it.
    #[must_use]
    pub fn not_read() -> Self {
        Self::reading_none(NotRead::Surface)
    }

    fn reading_none(why: NotRead) -> Self {
        Self {
            not_read: Some(why),
            ..Self::default()
        }
    }

    /// The connections `project` declares, read from the file at `project_file`.
    #[must_use]
    pub fn from_project(project_file: impl Into<String>, project: &Project) -> Self {
        Self {
            project_file: Some(project_file.into()),
            connections: project.connections().clone(),
            ..Self::default()
        }
    }

    /// This map as the operator's machine reads it: the operator's `home`, and the canonical
    /// path of each file credential by connection name. Discovery fills both; the store rule
    /// then judges `~/` grants and canonical spellings the way the run does.
    #[must_use]
    pub fn with_operator(
        mut self,
        home: Option<String>,
        canonical: BTreeMap<String, String>,
    ) -> Self {
        self.home = home.filter(|home| home.starts_with('/'));
        self.canonical = canonical;
        self
    }

    /// This map with `files`, the project files above the governing one that declare a
    /// connection. Discovery fills them; the check refuses a write grant over any of them.
    #[must_use]
    pub fn with_parent_projects(mut self, files: Vec<String>) -> Self {
        self.parent_projects = files;
        self
    }

    /// The project files above the governing one that declare a connection.
    #[must_use]
    pub fn parent_projects(&self) -> &[String] {
        &self.parent_projects
    }

    /// The connections a discovery found (`nika_vocab::project::discover_for_folder`): the file it
    /// found and what that file declares, no file as an empty map, and a refusal (a file that
    /// does not parse or cannot be read) as a refused map. Pure: it reads nothing.
    #[must_use]
    pub fn from_discovery(found: Result<super::Discovery, super::ProjectError>) -> Self {
        match found {
            Ok(discovery) => match discovery.found {
                Some((path, project)) => Self::from_project(path.display().to_string(), &project),
                None => Self::new(),
            },
            Err(error) => Self::refused(
                error
                    .path()
                    .map_or_else(|| "nika.yaml".to_owned(), |p| p.display().to_string()),
                error.to_string(),
            ),
        }
    }

    /// The project file at `project_file` governs the workflow but is refused (`why`): every
    /// connection fetch is refused with it (`NIKA-PARSE-029`).
    #[must_use]
    pub fn refused(project_file: impl Into<String>, why: impl Into<String>) -> Self {
        Self {
            project_file: Some(project_file.into()),
            refused: Some(why.into()),
            ..Self::default()
        }
    }

    /// Whether a project file was found.
    #[must_use]
    pub const fn has_project(&self) -> bool {
        self.project_file.is_some()
    }

    /// The project file the connections come from.
    #[must_use]
    pub fn project_file(&self) -> Option<&str> {
        self.project_file.as_deref()
    }

    /// The connection of that name.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Connection> {
        self.connections.get(name)
    }

    /// The names of the connections the project declares, in order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.connections.keys().map(String::as_str)
    }

    /// Every connection the project declares, by name.
    #[must_use]
    pub const fn connections(&self) -> &BTreeMap<String, Connection> {
        &self.connections
    }

    /// Why the governing project file is refused, when it is.
    #[must_use]
    pub fn refusal(&self) -> Option<&str> {
        self.refused.as_deref()
    }

    /// Why the surface that built this map read no project file, when it read none.
    #[must_use]
    pub const fn unread_reason(&self) -> Option<NotRead> {
        self.not_read
    }

    /// The operator's home, when discovery read it.
    #[must_use]
    pub fn home(&self) -> Option<&str> {
        self.home.as_deref()
    }

    /// Each file credential's canonical path, by connection name.
    #[must_use]
    pub const fn canonical(&self) -> &BTreeMap<String, String> {
        &self.canonical
    }
}

/// Why a map holds no project file although one may govern the workflow: each surface says it in
/// its own words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum NotRead {
    /// A surface that never reads `nika.yaml` (an editor's live check, a repair pass, a
    /// map-less library entry).
    Surface,
    /// A workflow read from stdin, which has no directory.
    Stdin,
    /// A child workflow, which binds no connection yet.
    Child,
}

impl NotRead {
    /// What the refusal says happened.
    #[must_use]
    pub fn detail(self) -> &'static str {
        match self {
            Self::Surface => {
                "this surface does not read the project file, so it binds no connection"
            }
            Self::Stdin => {
                "a workflow read from stdin has no directory, so no project file governs it"
            }
            Self::Child => "a child binds no connection: only the root workflow does",
        }
    }

    /// The repair the refusal offers.
    #[must_use]
    pub fn fix(self) -> &'static str {
        match self {
            Self::Surface => {
                "judge the workflow with nika check, or run it with nika run: both read the \
                 nika.yaml that governs it"
            }
            Self::Stdin => {
                "pass the workflow as a file, beside or under the nika.yaml that declares the \
                 connection"
            }
            Self::Child => {
                "call the connection from the parent workflow, and pass the child what it needs"
            }
        }
    }
}
