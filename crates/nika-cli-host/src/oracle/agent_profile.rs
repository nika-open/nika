// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The `agent-profile` hint (#2031): `run.access.profile` on the Antigravity seat names no agent
//! definition in the project's `.agents/agents/`.
//!
//! Antigravity does not refuse a name it does not define. The session opens and runs its
//! default agent, with no error anywhere (`ProfileBinding::ANTIGRAVITY`), so a run cannot see
//! the substitution. The check says it before the run. The hint is advisory, never a refusal:
//! Antigravity can read definitions from places a static check does not, its home folder
//! first, and the run is unchanged (its record keeps the profile as requested).
//!
//! The check reads the project only, never the operator's home (nika-spec#448 owns that
//! question). It lists the regular files `.agents/agents/<file>.md` and
//! `.agents/agents/<folder>/agent.md` in name order, at most `DEFINITION_FILES` of them, reads
//! each up to `HEADER_BYTES`, and takes only the `name:` line of its header. It follows no
//! symbolic link below `.agents/agents/`. A name that is not a profile name is counted, never
//! printed, so nothing a definition holds besides a profile name reaches the hint. A folder the
//! check cannot read is said to be unread, never to define nothing.
//!
//! Only a door that names the file and may read its project composes the hint: `nika check`.
//! A door that renders bytes already admitted never reopens the filesystem, and leaves it out.

use std::collections::BTreeSet;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use nika_schema::raw::RawWorkflow;
use nika_types::access::{ProfileBinding, is_profile_name};

/// Where Antigravity reads a project's agent definitions, relative to the project.
const DEFINITIONS: &str = ".agents/agents";

/// The most definitions read. Past it the rest are not read, and the hint says so.
const DEFINITION_FILES: usize = 256;

/// The most bytes of a definition read for its header.
const HEADER_BYTES: u64 = 8 * 1024;

/// The `agent-profile` hint for `wf`, checked in the project folder `project` under the
/// operator's access pin `access_pin` (`--access`): `Some` when a selection that serves a task
/// declares a `profile:` (`run.access.profile`, or a task's own), the route is Antigravity
/// (pinned, named, or left to the plan: no other route runs a profile), and no definition in the
/// project carries that name.
#[must_use]
pub fn agent_profile_hint(
    wf: &RawWorkflow,
    project: &Path,
    access_pin: Option<&str>,
) -> Option<nika_check::Hint> {
    let requirement = nika_service_execution::access::declared_profile(wf)?;
    let name = requirement.profile.as_deref()?;
    let binding = ProfileBinding::ANTIGRAVITY;
    // Another route refuses a declared profile before inference, and a name that is not a
    // profile name is refused by the parser: those refusals speak, not this hint. The pin
    // outranks the file's `via:`, as it does in the plan.
    let route = access_pin.or(requirement.via.as_deref());
    if route.is_some_and(|route| route != binding.seat) || !is_profile_name(name) {
        return None;
    }
    let defined = defined_names(&project.join(DEFINITIONS));
    if defined.names.contains(name) {
        return None;
    }
    let field = requirement.access_field("profile");
    Some(nika_check::Hint::agent_profile(advice(
        (&field, name),
        &defined,
        binding.measured_on,
    )))
}

/// What the check found of the project's definitions folder.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Folder {
    /// It was listed.
    #[default]
    Listed,
    /// It does not exist.
    Missing,
    /// It exists, or may, and could not be listed (a permission, a file in its place).
    Unread,
}

/// The profile names the project's definitions declare.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Defined {
    /// What the check found of the folder.
    pub(super) folder: Folder,
    /// The profile names found, in order.
    pub(super) names: BTreeSet<String>,
    /// Header names that are not profile names, counted and never printed.
    pub(super) foreign: usize,
    /// Whether definitions past `DEFINITION_FILES` were left unread.
    pub(super) capped: bool,
}

/// The names the definitions under `dir` declare: `<file>.md` and `<folder>/agent.md`, the two
/// places Antigravity reads (measured on 1.5.23).
#[must_use]
pub(super) fn defined_names(dir: &Path) -> Defined {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Defined {
                folder: Folder::Missing,
                ..Defined::default()
            };
        }
        Err(_) => {
            return Defined {
                folder: Folder::Unread,
                ..Defined::default()
            };
        }
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            // The entry's own type: a symbolic link is neither a file nor a folder here.
            let kind = entry.file_type().ok()?;
            let path = entry.path();
            if kind.is_dir() {
                Some(path.join("agent.md"))
            } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "md") {
                Some(path)
            } else {
                None
            }
        })
        .collect();
    files.sort();
    let mut defined = Defined {
        folder: Folder::Listed,
        capped: files.len() > DEFINITION_FILES,
        ..Defined::default()
    };
    for name in (files.iter().take(DEFINITION_FILES)).filter_map(|file| header_name(file)) {
        if is_profile_name(&name) {
            defined.names.insert(name);
        } else {
            defined.foreign += 1;
        }
    }
    defined
}

/// The `name:` of the header `file` opens with, read from its first `HEADER_BYTES`. A link is
/// not followed.
fn header_name(file: &Path) -> Option<String> {
    if !std::fs::symlink_metadata(file).ok()?.is_file() {
        return None;
    }
    let mut head = Vec::new();
    (std::fs::File::open(file).ok()?.take(HEADER_BYTES))
        .read_to_end(&mut head)
        .ok()?;
    parse_header_name(&String::from_utf8_lossy(&head))
}

/// The `name:` value of the header `text` opens with: the lines between a first line `---` and
/// the next `---`. A comment (a `#` after a space or a tab) is cut, then a value in quotes loses
/// them. `None` without a header or a `name:` in it.
#[must_use]
pub(super) fn parse_header_name(text: &str) -> Option<String> {
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    (lines.take_while(|line| line.trim_end() != "---")).find_map(|line| {
        let value = line.strip_prefix("name:")?;
        // A comment starts at a `#` after a space or a tab.
        let value = (value.char_indices())
            .find(|&(at, c)| c == '#' && value[..at].ends_with([' ', '\t']))
            .map_or(value, |(at, _)| &value[..at])
            .trim();
        let unquoted = ['"', '\''].into_iter().find_map(|quote| {
            value
                .strip_prefix(quote)
                .and_then(|inner| inner.strip_suffix(quote))
        });
        Some(unquoted.unwrap_or(value).to_owned())
    })
}

/// What the hint says: the name, what was looked at and what was not, and the two repairs.
fn advice((field, name): (&str, &str), defined: &Defined, measured_on: &str) -> String {
    let seen = match defined.folder {
        Folder::Missing => "names no agent definition in this project: it has no \
                            `.agents/agents/` folder, where Antigravity reads `<file>.md` and \
                            `<folder>/agent.md` definitions"
            .to_owned(),
        Folder::Unread => format!(
            "could not be judged: this project's `.agents/agents/` folder could not be read, so \
             whether a definition there has `name: {name}` in its header is unknown"
        ),
        Folder::Listed => {
            let mut notes = Vec::new();
            if !defined.names.is_empty() {
                let names: Vec<String> = (defined.names.iter())
                    .map(|name| format!("`{name}`"))
                    .collect();
                notes.push(format!("it defines {}", names.join(", ")));
            }
            match defined.foreign {
                0 => {}
                1 => notes.push("1 header name there is not a profile name".to_owned()),
                n => notes.push(format!("{n} header names there are not profile names")),
            }
            let found = if notes.is_empty() {
                String::new()
            } else {
                format!(" ({})", notes.join("; "))
            };
            format!(
                "names no agent definition in this project: no `.agents/agents/<file>.md` or \
                 `.agents/agents/<folder>/agent.md` has `name: {name}` in its header{found}"
            )
        }
    };
    let capped = if defined.capped {
        format!(", nor a definition past the first {DEFINITION_FILES} there")
    } else {
        String::new()
    };
    format!(
        "`{field}: {name}` {seen}. Antigravity does not refuse a name it does not \
         define: the session runs its default agent with no error, and only the input-token \
         count shows it (about 23,000 a turn against about 600 under a lean custom agent, \
         measured on {measured_on}). A definition in the Antigravity home folder was not looked \
         for{capped}. Add `.agents/agents/{name}.md` whose header says `name: {name}`, or name a \
         profile the project defines. Advisory: the run is unchanged"
    )
}
