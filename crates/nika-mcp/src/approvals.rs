// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The approvals a run reaches an MCP server under, kept outside the project.
//!
//! `nika mcp approve <server>` records, in the operator's guard folder for the project
//! ([`nika_runtime::guard_ledger`], `approved.json`, whose body this module owns), the digests of
//! the server's entry in `.nika/mcp_servers.json` and in `.nika/mcp_pins.json`, the digests of
//! everything else in each file, and each file's node ([`ApprovalRecorder`]). A plane given the
//! operator's home reaches a server only while all of them still hold: an entry of the server
//! that changed refuses that server, a change outside the server entries or to a file's node
//! (another kind of node, a link pointing elsewhere, a new hard link) refuses every server. Each
//! digest is taken from the very text the plane parses.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use nika_runtime::guard_ledger::{GuardFolder, GuardHome, LedgerError, SealRecord};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::client::{SERVERS_PATH, ServerRegistry, read_state_file};
use crate::pin::{PINS_PATH, PinError};

/// What `nika mcp approve` recorded for one project: the body of its `approved.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ApprovedLedger {
    /// Each MCP state file, by its path under the project root, as the last approval left it.
    pub(crate) files: BTreeMap<String, SealRecord>,
    /// Each approved server, by name.
    pub(crate) servers: BTreeMap<String, ServerApproval>,
}

/// One server's approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ServerApproval {
    /// When it was approved (RFC 3339, UTC).
    pub(crate) approved_at: String,
    /// The digests of `.nika/mcp_servers.json` as it was approved.
    pub(crate) registry: EntryDigests,
    /// The digests of `.nika/mcp_pins.json` as it was approved.
    pub(crate) pins: EntryDigests,
}

/// The digests of one MCP state file for one server: its entry, and everything else in the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct EntryDigests {
    /// The server's entry under `servers`, `None` when the file has none.
    pub(crate) entry: Option<String>,
    /// The file without its `servers` map.
    pub(crate) rest: String,
}

/// The digest of a JSON value: BLAKE3 over its canonical bytes, written `blake3:<hex>`. The
/// canonical form is the pins' own (sorted keys, no spaces: this workspace keeps `serde_json`'s
/// `preserve_order` off), so key order and spacing do not count.
pub(crate) fn json_digest(value: &Value) -> String {
    let bytes = serde_json::to_vec(value).unwrap_or_default();
    format!("blake3:{}", blake3::hash(&bytes).to_hex())
}

/// The digests of one MCP state file, as read: each server's entry under `servers`, and the file
/// without its `servers` map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileDigests {
    entries: BTreeMap<String, String>,
    rest: String,
}

impl FileDigests {
    /// The digests of `text`, the file as read (`None`: missing). Text that is not JSON digests
    /// as `null`: the plane refuses such a file before it asks for an approval.
    pub(crate) fn of(text: Option<&str>) -> Self {
        let mut value: Value =
            (text.and_then(|text| serde_json::from_str(text).ok())).unwrap_or(Value::Null);
        let servers = value
            .as_object_mut()
            .and_then(|file| file.remove("servers"));
        let entries = match servers {
            Some(Value::Object(servers)) => (servers.iter())
                .map(|(name, entry)| (name.clone(), json_digest(entry)))
                .collect(),
            _ => BTreeMap::new(),
        };
        Self {
            entries,
            rest: json_digest(&value),
        }
    }

    /// What an approval of `server` records for this file.
    pub(crate) fn digests(&self, server: &str) -> EntryDigests {
        EntryDigests {
            entry: self.entries.get(server).cloned(),
            rest: self.rest.clone(),
        }
    }
}

/// What the operator's approvals say about each server of the project, as the plane read its
/// files.
#[derive(Debug)]
pub(crate) enum Approvals {
    /// A plane given no guard home (a library embedding): the pins alone decide.
    Pins,
    /// No server may be reached, and why.
    Closed(String),
    /// The recorded approvals, and the digests of the two files as read now.
    Recorded {
        /// What `nika mcp approve` recorded.
        ledger: ApprovedLedger,
        /// `.nika/mcp_servers.json` as read.
        registry: FileDigests,
        /// `.nika/mcp_pins.json` as read.
        pins: FileDigests,
    },
}

impl Approvals {
    /// What the approvals of the project at `project_dir` say, with `home` the operator's home
    /// (`None`: not known) and `registry` and `pins` the two files' text as the plane read them.
    pub(crate) fn load(
        project_dir: &Path,
        home: Option<&GuardHome>,
        (registry, pins): (Option<&str>, Option<&str>),
    ) -> Self {
        let Some(home) = home else {
            return Self::Closed("the operator's home folder is not known".to_owned());
        };
        let ledger = match home.existing(project_dir) {
            Ok(Some(folder)) => {
                (folder.approved::<ApprovedLedger>()).map(Option::unwrap_or_default)
            }
            Ok(None) => Ok(ApprovedLedger::default()),
            Err(error) => Err(error),
        };
        let ledger = match ledger {
            Ok(ledger) => ledger,
            Err(error) => {
                return Self::Closed(format!(
                    "its approval cannot be read: {}",
                    home.said(&error)
                ));
            }
        };
        for file in [SERVERS_PATH, PINS_PATH] {
            let now = SealRecord::of(&project_dir.join(file));
            let moved = (ledger.files.get(file)).and_then(|approved| approved.node_change(&now));
            if let Some(said) = moved {
                return Self::Closed(format!("`{file}` {said} since the last approval"));
            }
        }
        Self::Recorded {
            ledger,
            registry: FileDigests::of(registry),
            pins: FileDigests::of(pins),
        }
    }

    /// Why `server` may not be reached, or `None` when it may.
    pub(crate) fn refusal(&self, server: &str) -> Option<String> {
        let (ledger, registry, pins) = match self {
            Self::Pins => return None,
            Self::Closed(why) => return Some(why.clone()),
            Self::Recorded {
                ledger,
                registry,
                pins,
            } => (ledger, registry, pins),
        };
        let Some(approval) = ledger.servers.get(server) else {
            return Some("no approval of it is on record for this project".to_owned());
        };
        for (file, approved, now) in [
            (SERVERS_PATH, &approval.registry, registry),
            (PINS_PATH, &approval.pins, pins),
        ] {
            let now = now.digests(server);
            if approved.rest != now.rest {
                return Some(format!(
                    "`{file}` changed outside the server entries since it was approved"
                ));
            }
            if approved.entry != now.entry {
                return Some(format!(
                    "its entry in `{file}` changed since it was approved"
                ));
            }
        }
        None
    }
}

/// Why a run would not reach `server` of the project at `project_dir`, its approval read from
/// files only under `home` (`None`: not known): no folder is made, nothing is written and no
/// server is contacted. `None` while its approval is on record and both MCP state files still
/// hold what was approved; a state file that cannot be read is said so.
#[must_use]
pub fn unrecorded(project_dir: &Path, home: Option<&GuardHome>, server: &str) -> Option<String> {
    let read = |file: &str| read_state_file(&project_dir.join(file));
    let (registry, pins) = match (read(SERVERS_PATH), read(PINS_PATH)) {
        (Ok(registry), Ok(pins)) => (registry, pins),
        (Err(error), _) | (_, Err(error)) => return Some(error.to_string()),
    };
    Approvals::load(project_dir, home, (registry.as_deref(), pins.as_deref())).refusal(server)
}

/// Records `nika mcp approve`'s approval of a server for one project, in the operator's guard
/// folder ([`nika_runtime::guard_ledger`]).
///
/// Open it before the server is contacted, with the registry as it was read when the server was
/// resolved ([`ServerRegistry`]): the folder is made first, so an approval that cannot be recorded
/// pins nothing. Then [`Self::record`], once the pins are written: it takes the folder's lock, and
/// records nothing while the registry no longer holds the text it was resolved from.
#[derive(Debug)]
#[non_exhaustive]
pub struct ApprovalRecorder {
    project_dir: PathBuf,
    home: GuardHome,
    folder: GuardFolder,
    /// The registry's text as the server was resolved from it, `None` when it was missing.
    registry: Option<String>,
}

impl ApprovalRecorder {
    /// The recorder of approvals for the project at `project_dir`, under `home`, of a server
    /// resolved from `registry`.
    ///
    /// # Errors
    ///
    /// [`PinError::Io`] when the guard folder cannot be made or opened.
    pub fn open(
        project_dir: &Path,
        home: &GuardHome,
        registry: &ServerRegistry,
    ) -> Result<Self, PinError> {
        let folder = home.open(project_dir).map_err(|e| ledger_error(home, &e))?;
        Ok(Self {
            project_dir: project_dir.to_path_buf(),
            home: home.clone(),
            folder,
            registry: registry.text().map(str::to_owned),
        })
    }

    /// Record `server` as approved at `now_epoch`, with both files as they are now, under the
    /// folder's lock. Every other approval whose digests no longer match is dropped, and all of
    /// them when a file's node changed since the last approval: an approval holds only what its
    /// operator saw. A record that does not read is replaced.
    ///
    /// # Errors
    ///
    /// [`PinError::Io`] when the registry no longer holds the text `server` was resolved from, or
    /// the lock, a file or the record cannot be taken, read or written.
    pub fn record(&self, server: &str, now_epoch: u64) -> Result<(), PinError> {
        let _lock = (self.folder.lock()).map_err(|e| ledger_error(&self.home, &e))?;
        let registry = read_state_file(&self.project_dir.join(SERVERS_PATH))?;
        if registry != self.registry {
            return Err(PinError::Io {
                path: PathBuf::from(SERVERS_PATH),
                why: format!("it changed while `{server}` was approved: approve it again"),
            });
        }
        let registry = FileDigests::of(registry.as_deref());
        let pins = FileDigests::of(read_state_file(&self.project_dir.join(PINS_PATH))?.as_deref());
        let recorded = self.folder.approved::<ApprovedLedger>();
        let mut ledger = recorded.ok().flatten().unwrap_or_default();
        let files: BTreeMap<String, SealRecord> = [SERVERS_PATH, PINS_PATH]
            .map(|file| {
                (
                    file.to_owned(),
                    SealRecord::of(&self.project_dir.join(file)),
                )
            })
            .into();
        let moved = (files.iter()).any(|(file, now)| {
            (ledger.files.get(file)).is_some_and(|approved| approved.node_change(now).is_some())
        });
        if moved {
            ledger.servers.clear();
        }
        ledger.servers.retain(|name, approval| {
            approval.registry == registry.digests(name) && approval.pins == pins.digests(name)
        });
        let approval = ServerApproval {
            approved_at: crate::pin::rfc3339_utc(now_epoch),
            registry: registry.digests(server),
            pins: pins.digests(server),
        };
        ledger.servers.insert(server.to_owned(), approval);
        ledger.files = files;
        let written = self.folder.write_approved(&ledger);
        written.map_err(|e| ledger_error(&self.home, &e))
    }
}

/// A guard record that cannot be used, as the pinning layer says it: the operator's guard folder,
/// and the folder or record on the way named from `~` with what is wrong with it
/// (`` cannot use ~/.nika/guard: `~/.nika` is not a folder ``).
fn ledger_error(home: &GuardHome, error: &LedgerError) -> PinError {
    PinError::Io {
        path: PathBuf::from("~/.nika/guard"),
        why: home.said(error),
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests;
