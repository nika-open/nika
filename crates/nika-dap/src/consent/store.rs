// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Where records are kept (spec 10, standing consent (g), (j)): one copy with the project
//! (`.nika/standing-consents/<id>.json`) and one by the operator (`standing.json` in the
//! project's guard folder). A record applies only where both copies agree in every field;
//! a revocation is written in the operator's copy, which a copy of the project never carries.

use std::path::{Path, PathBuf};

use nika_fs::OwnedDir;
use nika_runtime::guard_ledger::{GuardFolder, GuardHome, LedgerError};
use serde::{Deserialize, Serialize};

use super::record::{CLOCK_SKEW_MS, RECORD_FORMAT, StandingRecord};

/// The project folder that holds the project's copies.
const PROJECT_FOLDER: [&str; 2] = [".nika", "standing-consents"];
/// The largest copy read: a copy over it is refused.
const COPY_CAP: u64 = 256 * 1024;

/// The operator's copy: the records granted for this project, and every record revoked (a
/// revoked or expired record's body is pruned at the next write; its digest stays revoked).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct OperatorCopy {
    records: Vec<StandingRecord>,
    revoked: Vec<String>,
    /// The latest time a grant or a run held to a record read on the clock.
    #[serde(default)]
    seen_ms: u64,
}

/// Why the stores cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum StoreError {
    /// The operator's guard folder.
    Guard(String),
    /// A record that was revoked or has expired is granted again: a new grant is a new record.
    Revoked(String),
    /// A project copy.
    Project {
        /// The copy or its folder.
        path: PathBuf,
        /// What is wrong with it.
        why: String,
    },
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Guard(why) => write!(f, "{why}"),
            Self::Revoked(id) => write!(
                f,
                "the record {id} was revoked or has expired: grant a new one"
            ),
            Self::Project { path, why } => write!(f, "{}: {why}", path.display()),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<LedgerError> for StoreError {
    fn from(error: LedgerError) -> Self {
        Self::Guard(error.to_string())
    }
}

/// Where a record stands, as `nika consent list` says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Standing {
    /// Both copies agree, it is not revoked and has not expired.
    Live,
    /// Revoked in the operator's copy.
    Revoked,
    /// Its expiry has passed.
    Expired,
    /// It was granted later than the clock says it is.
    AheadOfClock,
    /// The project's copy is missing or differs from the operator's.
    CopiesDiffer,
    /// A format this engine does not read: it never applies.
    UnknownFormat,
}

/// The two stores of one project, for one operator.
pub struct StandingStores {
    root: PathBuf,
    project: OwnedDir,
    guard: GuardFolder,
}

impl StandingStores {
    /// The stores of the project at `root` (canonical), the operator's kept under `home`. The
    /// operator's guard folder is made when it does not exist.
    ///
    /// # Errors
    ///
    /// [`StoreError`] when the project root or the guard folder cannot be opened.
    pub fn open(root: &Path, home: &GuardHome) -> Result<Self, StoreError> {
        let project =
            OwnedDir::open(root).map_err(|e| project_error(root, "cannot be opened", &e))?;
        let guard = home.open(root)?;
        // A folder another user may write in keeps nothing a record could rest on.
        guard.private()?;
        Ok(Self {
            root: root.to_path_buf(),
            project,
            guard,
        })
    }

    /// The stores of the project at `root`, read only: `None` when the operator has no guard
    /// folder for it yet. Nothing is made.
    ///
    /// # Errors
    ///
    /// [`StoreError`] when the project root or an existing guard folder cannot be opened.
    pub fn existing(root: &Path, home: &GuardHome) -> Result<Option<Self>, StoreError> {
        let Some(guard) = home.existing(root)? else {
            return Ok(None);
        };
        let project =
            OwnedDir::open(root).map_err(|e| project_error(root, "cannot be opened", &e))?;
        guard.private()?;
        Ok(Some(Self {
            root: root.to_path_buf(),
            project,
            guard,
        }))
    }

    /// The key the project's records hash their values with, read only: `None` when no run
    /// of this project made one.
    ///
    /// # Errors
    ///
    /// [`StoreError::Guard`] when it cannot be read or is not a key.
    pub fn existing_key(&self) -> Result<Option<[u8; 32]>, StoreError> {
        Ok(self.guard.existing_standing_key()?)
    }

    /// The key the project's records hash their values with, made once from `fresh`.
    ///
    /// # Errors
    ///
    /// [`StoreError::Guard`] when it cannot be read or made.
    pub fn key(&self, fresh: impl FnOnce() -> [u8; 32]) -> Result<[u8; 32], StoreError> {
        Ok(self.guard.standing_key(fresh)?)
    }

    /// Keep `record` in both copies, and return its digest. A live record for the same
    /// workflow and step is revoked first, and its project copy removed: one live record per
    /// gate.
    ///
    /// # Errors
    ///
    /// [`StoreError`] when a copy cannot be read or written.
    pub fn grant(&self, record: StandingRecord) -> Result<String, StoreError> {
        let _lock = self.guard.lock()?;
        let mut copy = self.operator_copy()?;
        let id = record.id();
        if copy.revoked.contains(&id) {
            return Err(StoreError::Revoked(id));
        }
        // The same record granted again stands as it is.
        if copy.records.iter().any(|kept| kept.id() == id) {
            return Ok(id);
        }
        let replaced: Vec<String> = (copy.records.iter())
            .filter(|kept| {
                kept.operator == record.operator
                    && kept.workflow == record.workflow
                    && kept.step == record.step
            })
            .map(StandingRecord::id)
            .filter(|kept| !copy.revoked.contains(kept))
            .collect();
        for old in &replaced {
            copy.revoked.push(old.clone());
            self.remove_project_copy(old)?;
        }
        self.write_project_copy(&id, &record)?;
        let granted_at = record.granted_at_ms;
        // What had expired at the latest time read stays expired, even when the clock went back;
        // the person granting reads the new card's dates, so the clock is believed from here.
        let latest = copy.seen_ms.max(granted_at);
        let expired = prune(&mut copy, latest);
        copy.seen_ms = granted_at;
        copy.records.push(record);
        self.guard.write_standing(&copy)?;
        // A leftover copy carries no authority: its removal is best-effort.
        for id in expired {
            let _ = self.remove_project_copy(&id);
        }
        Ok(id)
    }

    /// Revoke the record `id` in the operator's copy: `false` when no live record has it.
    ///
    /// # Errors
    ///
    /// [`StoreError`] when the operator's copy cannot be read or written.
    pub fn revoke(&self, id: &str) -> Result<bool, StoreError> {
        let _lock = self.guard.lock()?;
        let mut copy = self.operator_copy()?;
        let known = copy.records.iter().any(|record| record.id() == id);
        if !known || copy.revoked.iter().any(|gone| gone == id) {
            return Ok(false);
        }
        copy.revoked.push(id.to_owned());
        self.guard.write_standing(&copy)?;
        Ok(true)
    }

    /// Whether the clock may be believed at `now_ms`: it never went back past a time a grant or
    /// a run already read. The latest time read is kept, so a clock set back revives nothing.
    ///
    /// # Errors
    ///
    /// [`StoreError`] when the operator's copy cannot be read or written.
    pub fn clock_holds(&self, now_ms: u64) -> Result<bool, StoreError> {
        let _lock = self.guard.lock()?;
        let mut copy = self.operator_copy()?;
        if now_ms.saturating_add(CLOCK_SKEW_MS) < copy.seen_ms {
            return Ok(false);
        }
        if now_ms > copy.seen_ms {
            copy.seen_ms = now_ms;
            self.guard.write_standing(&copy)?;
        }
        Ok(true)
    }

    /// Every record the operator's copy holds, with its digest and where it stands at `now_ms`.
    ///
    /// # Errors
    ///
    /// [`StoreError`] when a copy cannot be read.
    pub fn list(&self, now_ms: u64) -> Result<Vec<(String, StandingRecord, Standing)>, StoreError> {
        let copy = self.operator_copy()?;
        let mut listed = Vec::new();
        for record in copy.records {
            let id = record.id();
            let standing = if record.record_format != RECORD_FORMAT {
                Standing::UnknownFormat
            } else if copy.revoked.contains(&id) {
                Standing::Revoked
            } else if record.expired(now_ms) {
                Standing::Expired
            } else if record.ahead_of(now_ms) {
                Standing::AheadOfClock
            } else if self.project_copy(&id)?.as_ref() != Some(&record) {
                Standing::CopiesDiffer
            } else {
                Standing::Live
            };
            listed.push((id, record, standing));
        }
        Ok(listed)
    }

    /// The live record `operator` granted for the gate `step` of `workflow` showing
    /// `shown_hash` at `now_ms`, with its digest: both copies agree in every field, it is not
    /// revoked and has not expired. Its world hash is judged by the caller, against the run's
    /// own world.
    ///
    /// # Errors
    ///
    /// [`StoreError`] when a copy cannot be read.
    pub fn applying(
        &self,
        (workflow, step, shown_hash): (&str, &str, &str),
        operator: &str,
        now_ms: u64,
    ) -> Result<Option<(String, StandingRecord)>, StoreError> {
        let live = self
            .list(now_ms)?
            .into_iter()
            .find(|(_, record, standing)| {
                *standing == Standing::Live
                    && record.operator == operator
                    && record.workflow == workflow
                    && record.step == step
                    && record.shown_hash == shown_hash
            });
        Ok(live.map(|(id, record, _)| (id, record)))
    }

    /// The operator's copy, read whole: a copy with a field this engine does not read is
    /// refused, never read without it (its next write would drop the field).
    fn operator_copy(&self) -> Result<OperatorCopy, StoreError> {
        let Some(value) = self.guard.standing::<serde_json::Value>()? else {
            return Ok(OperatorCopy::default());
        };
        serde_json::from_value(value).map_err(|error| {
            StoreError::Guard(format!(
                "the operator's standing consent copy is not one this engine reads: {error}"
            ))
        })
    }

    fn project_copy(&self, id: &str) -> Result<Option<StandingRecord>, StoreError> {
        let folder = match self.project.open_below(&PROJECT_FOLDER) {
            Ok(folder) => folder,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => {
                return Err(project_error(
                    &self.folder_path(),
                    "cannot be opened",
                    &error,
                ));
            }
        };
        let name = format!("{id}.json");
        let read = folder.read_capped_below(&[], &name, COPY_CAP, "a copy over 256 KiB");
        let text =
            read.map_err(|e| project_error(&self.folder_path().join(&name), "cannot be read", &e))?;
        // A copy that does not read back as a record is no copy: the two do not agree.
        Ok(text.and_then(|text| serde_json::from_str(&text).ok()))
    }

    fn write_project_copy(&self, id: &str, record: &StandingRecord) -> Result<(), StoreError> {
        let folder = (self.project.create_below(&PROJECT_FOLDER))
            .map_err(|e| project_error(&self.folder_path(), "cannot be made", &e))?;
        let name = format!("{id}.json");
        let mut text = serde_json::to_string_pretty(record).map_err(|e| StoreError::Project {
            path: self.folder_path().join(&name),
            why: format!("cannot be written: {e}"),
        })?;
        text.push('\n');
        (folder.write_atomic(&name, &text))
            .map_err(|e| project_error(&self.folder_path().join(&name), "cannot be written", &e))
    }

    fn remove_project_copy(&self, id: &str) -> Result<(), StoreError> {
        let Ok(folder) = self.project.open_below(&PROJECT_FOLDER) else {
            return Ok(());
        };
        let name = format!("{id}.json");
        match folder.remove(&name) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(project_error(
                &self.folder_path().join(&name),
                "cannot be removed",
                &error,
            )),
        }
    }

    fn folder_path(&self) -> PathBuf {
        self.root.join(PROJECT_FOLDER.join("/"))
    }
}

/// Drop the bodies of revoked records and of records expired at `now_ms`; every digest the copy
/// revoked stays revoked, and an expired record's digest joins them. The digests of the expired
/// ones come back, so their project copies go too.
fn prune(copy: &mut OperatorCopy, now_ms: u64) -> Vec<String> {
    let mut kept = Vec::new();
    let mut expired = Vec::new();
    for record in std::mem::take(&mut copy.records) {
        let id = record.id();
        if copy.revoked.contains(&id) {
            continue;
        }
        if record.expired(now_ms) {
            copy.revoked.push(id.clone());
            expired.push(id);
            continue;
        }
        kept.push(record);
    }
    copy.records = kept;
    expired
}

fn project_error(path: &Path, doing: &str, error: &std::io::Error) -> StoreError {
    StoreError::Project {
        path: path.to_path_buf(),
        why: format!("{doing}: {error}"),
    }
}
