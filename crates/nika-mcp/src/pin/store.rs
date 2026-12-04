// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The pin lockfile (`.nika/mcp_pins.json`): its format, its load (every pin
//! re-checked against its snapshot), the verification of a fresh listing
//! against it, its atomic write, and the read the compile door makes of it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use nika_check::mcp_roles::McpToolRoles;
use nika_kernel::ai::text::shown;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::def::ListedRest;
use super::{McpToolDef, PINS_FORMAT, PINS_PATH, PinError, ServerDrift, ToolDrift};

/// One pinned tool entry — the pin AND the approved snapshot (the snapshot
/// is what makes the drift diff name the changed field).
#[derive(Debug, Clone, Serialize, Deserialize)]
struct ToolPin {
    pin: String,
    description: String,
    #[serde(rename = "inputSchema")]
    input_schema: Value,
    /// A remote tool's `title` as listed (absent for a stdio tool, and for a
    /// remote one that lists none: the stdio entries' format is unchanged).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    /// A remote tool's `outputSchema` as listed (absent as above).
    #[serde(
        default,
        rename = "outputSchema",
        skip_serializing_if = "Option::is_none"
    )]
    output_schema: Option<Value>,
    /// A remote tool's `annotations` as listed (absent as above).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    annotations: Option<Value>,
    /// What the operator declared the tool does when approving it (a
    /// private read · an external egress · an empty list for neither).
    /// Absent = never declared. Outside the pin: the pin vets what the
    /// SERVER says, the role is what the OPERATOR says about it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    roles: Option<McpToolRoles>,
}

impl ToolPin {
    /// The definition this pin snapshots, in its server's shape.
    fn def(&self, name: &str, remote: bool) -> McpToolDef {
        let mut def = McpToolDef::new(name, self.description.clone(), self.input_schema.clone());
        def.listed = remote.then(|| ListedRest {
            title: self.title.clone(),
            output_schema: self.output_schema.clone(),
            annotations: self.annotations.clone(),
        });
        def
    }

    /// Whether the pin holds a field only a remote tool's pin carries.
    fn holds_listed_rest(&self) -> bool {
        self.title.is_some() || self.output_schema.is_some() || self.annotations.is_some()
    }
}

/// The roles an operator declares at approval, by tool name.
pub type RoleDeclarations = BTreeMap<String, McpToolRoles>;

/// One server's lockfile entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct ServerPins {
    identity: ServerIdentity,
    pinned_at: String,
    tools: BTreeMap<String, ToolPin>,
}

/// How the lockfile names the server it pinned (command+args · or URL).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ServerIdentity {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

impl ServerIdentity {
    /// Whether the identity names a remote server (a URL).
    fn is_remote(&self) -> bool {
        self.url.is_some()
    }
}

/// The versioned lockfile envelope (`mcp_pins_format: 1`).
#[derive(Debug, Clone, Serialize, Deserialize)]
struct PinFile {
    mcp_pins_format: u32,
    #[serde(default)]
    servers: BTreeMap<String, ServerPins>,
}

/// The verdict of comparing a fresh `tools/list` against the lockfile.
#[derive(Debug)]
pub(crate) enum Verify {
    /// No pins recorded for this server — never approved: the run lane
    /// refuses (NIKA-MCP-006); only `approve_server` enrolls.
    Unpinned,
    /// Every pinned tool is served with an identical definition.
    Clean,
    /// At least one tool drifted — fail closed.
    Drifted(ServerDrift),
}

/// What the project's registry and approved pins say about one `mcp:<server>/<tool>`, read
/// from its files only: no server is spawned and nothing is written. The compile door judges an
/// `mcp:` step on it, with the same files the run's dispatch gates on.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum PinVerdict {
    /// Registered and approved, and the approved pins hold the tool.
    Pinned {
        /// The tool's `inputSchema`, as approved.
        input_schema: Value,
        /// When the server's pin set was approved (the lockfile's own stamp).
        approved_at: String,
    },
    /// The registry (`.nika/mcp_servers.json`) does not name the server.
    Unregistered,
    /// The server is registered, and no pin set was approved for it.
    Unapproved,
    /// The registry names the server with another command, arguments or URL than the one its
    /// pins were approved for: the approval does not carry over (the run's verification reads
    /// the same change as a full re-review).
    Repointed,
    /// The approved pins do not hold the tool; the tools they hold.
    NotPinned {
        /// The pinned tool names, in the lockfile's order, as they may be
        /// shown: each through the one fold for received names (a lockfile
        /// written before names were vetted may hold a control character).
        pinned: Vec<String>,
    },
    /// The registry or the lockfile cannot be read as written: why.
    Unreadable(String),
}

/// Resolve `mcp:<server>/<tool>` against the registry and the approved pins under
/// `project_dir`, reading files only ([`PinVerdict`]). The approval holds only for the identity
/// it was recorded under, as the run's own verification requires.
#[must_use]
pub fn pinned_tool(project_dir: &Path, server: &str, tool: &str) -> PinVerdict {
    let servers = match crate::client::load_server_configs(project_dir) {
        Ok(servers) => servers,
        Err(err) => return PinVerdict::Unreadable(err.to_string()),
    };
    let Some(config) = servers.iter().find(|config| config.name == server) else {
        return PinVerdict::Unregistered;
    };
    let store = match PinStore::load(project_dir) {
        Ok(store) => store,
        Err(err) => return PinVerdict::Unreadable(err.to_string()),
    };
    let Some(entry) = store.file.servers.get(server) else {
        return PinVerdict::Unapproved;
    };
    if entry.identity != config.identity() {
        return PinVerdict::Repointed;
    }
    match entry.tools.get(tool) {
        Some(pin) => PinVerdict::Pinned {
            input_schema: pin.input_schema.clone(),
            approved_at: entry.pinned_at.clone(),
        },
        None => PinVerdict::NotPinned {
            pinned: entry.tools.keys().map(String::as_str).map(shown).collect(),
        },
    }
}

/// The pin lockfile handle — one `.nika/mcp_pins.json` under a project root.
///
/// Construct via [`PinStore::load`]; mutate via [`PinStore::enroll`]. The
/// store is deliberately NOT a long-lived cache: every connect re-reads the
/// file so a hand-edited lockfile between runs takes effect immediately.
#[derive(Debug)]
pub(crate) struct PinStore {
    path: PathBuf,
    file: PinFile,
}

impl PinStore {
    /// Load the lockfile under `project_dir`. A MISSING file is the clean
    /// first-run state (zero servers pinned); an unreadable or malformed
    /// one is [`PinError::Corrupt`] — never silently re-anchored.
    ///
    /// Every stored pin is re-checked against its own snapshot: a hand-edit
    /// that changed a description without recomputing the blake3 pin is
    /// caught here, before any server is even contacted.
    pub(crate) fn load(project_dir: &Path) -> Result<Self, PinError> {
        let path = project_dir.join(PINS_PATH);
        let text = match std::fs::read_to_string(&path) {
            // seam-bypass-ok: L4 crate — the .nika state files are read directly (run_stdio precedent)
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self {
                    path,
                    file: PinFile {
                        mcp_pins_format: PINS_FORMAT,
                        servers: BTreeMap::new(),
                    },
                });
            }
            Err(e) => {
                return Err(PinError::Io {
                    path,
                    why: e.to_string(),
                });
            }
        };
        let file: PinFile = serde_json::from_str(&text).map_err(|e| PinError::Corrupt {
            path: path.clone(),
            why: format!("not valid JSON for mcp_pins_format {PINS_FORMAT}: {e}"),
        })?;
        if file.mcp_pins_format != PINS_FORMAT {
            return Err(PinError::Corrupt {
                path,
                why: format!(
                    "mcp_pins_format {} — this engine pins format {PINS_FORMAT}",
                    file.mcp_pins_format
                ),
            });
        }
        for (server, entry) in &file.servers {
            let remote = entry.identity.is_remote();
            for (name, tool) in &entry.tools {
                // The keys are the committed file's words: a refusal prints them
                // through the one fold for received names, never raw (the pin is
                // recomputed over the name as stored).
                let corrupt = |what: &str| PinError::Corrupt {
                    path: path.clone(),
                    why: format!(
                        "server `{}` tool `{}`: {what} (hand-edited lockfile?)",
                        shown(server),
                        shown(name)
                    ),
                };
                if !remote && tool.holds_listed_rest() {
                    return Err(corrupt(
                        "a stdio server's pin holds `title`, `outputSchema` or `annotations`, \
                         which only a remote server's pin carries",
                    ));
                }
                if tool.def(name, remote).pin_hash() != tool.pin {
                    return Err(corrupt(
                        "the stored pin does not match the stored definition",
                    ));
                }
            }
        }
        Ok(Self { path, file })
    }

    /// Compare the served definitions against the recorded pins for
    /// `server` (identity included: re-pointing the same NAME at another
    /// command/URL is itself drift — reported as a full re-review).
    pub(crate) fn verify(
        &self,
        server: &str,
        identity: &ServerIdentity,
        current: &[McpToolDef],
    ) -> Verify {
        let Some(entry) = self.file.servers.get(server) else {
            return Verify::Unpinned;
        };
        if &entry.identity != identity {
            return Verify::Drifted(identity_drift(server, entry, current));
        }
        let remote = identity.is_remote();
        let by_name: BTreeMap<&str, &McpToolDef> =
            current.iter().map(|d| (d.name.as_str(), d)).collect();
        let mut changed = Vec::new();
        let mut removed = Vec::new();
        for (name, pinned) in &entry.tools {
            let Some(live) = by_name.get(name.as_str()) else {
                removed.push(name.clone());
                continue;
            };
            let def = live.shaped(remote);
            if def.pin_hash() != pinned.pin {
                let now = def.listed.clone().unwrap_or_default();
                let then = pinned.def(name, remote).listed.unwrap_or_default();
                changed.push(ToolDrift {
                    name: name.clone(),
                    description_changed: def.description != pinned.description,
                    schema_changed: def.input_schema != pinned.input_schema,
                    others_changed: then.changed(&now),
                });
            }
        }
        let added: Vec<String> = current
            .iter()
            .filter(|d| !entry.tools.contains_key(d.name.as_str()))
            .map(|d| d.name.clone())
            .collect();
        if changed.is_empty() && added.is_empty() && removed.is_empty() {
            Verify::Clean
        } else {
            Verify::Drifted(ServerDrift {
                server: server.to_owned(),
                changed,
                added,
                removed,
            })
        }
    }

    /// Record (or REPLACE, on re-approval) the pins for `server` and write
    /// the lockfile atomically (temp + rename — a half-written lockfile
    /// never masquerades as an approved one). Returns the `pinned_at`
    /// timestamp written.
    pub(crate) fn enroll(
        &mut self,
        server: &str,
        identity: ServerIdentity,
        tools: &[McpToolDef],
        now_epoch: u64,
    ) -> Result<String, PinError> {
        self.enroll_declared(server, identity, tools, &RoleDeclarations::new(), now_epoch)
    }

    /// [`Self::enroll`] with the roles the operator declares now. A tool
    /// `declared` names takes that role. A tool it does not name KEEPS the
    /// role it was approved with only while its pin is unchanged on the same
    /// server identity: a tool whose definition changed is a different
    /// tool, and its role is declared again or left unknown.
    pub(crate) fn enroll_declared(
        &mut self,
        server: &str,
        identity: ServerIdentity,
        tools: &[McpToolDef],
        declared: &RoleDeclarations,
        now_epoch: u64,
    ) -> Result<String, PinError> {
        let pinned_at = rfc3339_utc(now_epoch);
        let remote = identity.is_remote();
        let previous = (self.file.servers.get(server)).filter(|entry| entry.identity == identity);
        let tools: BTreeMap<String, ToolPin> = tools
            .iter()
            .map(|served| {
                let d = served.shaped(remote);
                let pin = d.pin_hash();
                let kept = previous
                    .and_then(|entry| entry.tools.get(&d.name))
                    .filter(|old| old.pin == pin)
                    .and_then(|old| old.roles);
                let rest = d.listed.clone().unwrap_or_default();
                (
                    d.name.clone(),
                    ToolPin {
                        roles: declared.get(&d.name).copied().or(kept),
                        pin,
                        description: d.description.clone(),
                        input_schema: d.input_schema.clone(),
                        title: rest.title,
                        output_schema: rest.output_schema,
                        annotations: rest.annotations,
                    },
                )
            })
            .collect();
        self.file.servers.insert(
            server.to_owned(),
            ServerPins {
                identity,
                pinned_at: pinned_at.clone(),
                tools,
            },
        );
        self.write_atomic()?;
        Ok(pinned_at)
    }

    /// The APPROVED definitions recorded for `server` (name · description ·
    /// inputSchema, the pinned snapshot) — what the runtime dispatch offers
    /// and gates on without spawning anything; `None` = never approved.
    pub(crate) fn pinned_defs(&self, server: &str) -> Option<Vec<McpToolDef>> {
        self.file.servers.get(server).map(|entry| {
            let remote = entry.identity.is_remote();
            (entry.tools.iter())
                .map(|(name, tool)| tool.def(name, remote))
                .collect()
        })
    }

    /// The role recorded for each tool of `server`, by tool name: `None`
    /// for a tool nobody declared (for the approve receipt).
    pub(crate) fn roles_of(&self, server: &str) -> BTreeMap<String, Option<McpToolRoles>> {
        self.file
            .servers
            .get(server)
            .map(|entry| {
                (entry.tools.iter())
                    .map(|(name, tool)| (name.clone(), tool.roles))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The pins currently recorded for `server` (for the approve receipt).
    pub(crate) fn pins_of(&self, server: &str) -> Option<Vec<(String, String)>> {
        self.file.servers.get(server).map(|entry| {
            entry
                .tools
                .iter()
                .map(|(name, tool)| (name.clone(), tool.pin.clone()))
                .collect()
        })
    }

    /// Serialize + write via a sibling temp file renamed over the target
    /// (same-dir rename is atomic on POSIX — a crash mid-write leaves the
    /// OLD lockfile, never a truncated one). The temporary is a new file
    /// under a random name (`nika_fs::replace_file`): the project's state
    /// folder can hold no entry that catches the bytes.
    fn write_atomic(&self) -> Result<(), PinError> {
        let text = serde_json::to_string_pretty(&self.file).map_err(|e| PinError::Io {
            path: self.path.clone(),
            why: format!("cannot serialize the pin lockfile: {e}"),
        })?;
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| PinError::Io {
                // seam-bypass-ok: L4 crate — the .nika state dir is created directly (run_stdio precedent)
                path: parent.to_path_buf(),
                why: e.to_string(),
            })?;
        }
        // A new lockfile gets the mode `std::fs::write` gave it; no sync is
        // added, as before.
        nika_fs::replace_file(
            &self.path,
            format!("{text}\n").as_bytes(),
            nika_fs::ReplaceMode::KeepOr(0o666),
            nika_fs::Durability::Unsynced,
        )
        .map_err(|e| PinError::Io {
            path: self.path.clone(),
            why: format!("cannot write the pin lockfile: {e}"),
        })
    }
}

/// A re-pointed server (same name, different command/args/URL): every tool
/// is re-review — modelled as all-removed + all-added so the operator reads
/// the full new surface, not a silent re-anchor.
fn identity_drift(server: &str, entry: &ServerPins, current: &[McpToolDef]) -> ServerDrift {
    ServerDrift {
        server: server.to_owned(),
        changed: Vec::new(),
        added: current.iter().map(|d| d.name.clone()).collect(),
        removed: entry.tools.keys().cloned().collect(),
    }
}

/// Format epoch seconds as `YYYY-MM-DDTHH:MM:SSZ` (UTC) — the reviewable
/// `pinned_at`. Pure (no clock read): the caller injects the time so tests
/// are hermetic. Days→civil is the Hinnant algorithm.
#[must_use]
pub(crate) fn rfc3339_utc(epoch: u64) -> String {
    let days = i64::try_from(epoch / 86_400).unwrap_or(i64::MAX);
    let secs = epoch % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = i64::try_from(yoe).unwrap_or(i64::MAX) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        secs / 3600,
        (secs % 3600) / 60,
        secs % 60
    )
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests;
