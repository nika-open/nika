// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The inventory sidecar of a run or arm leg (spec 10, standing consent (b)): the keyed
//! inventory of its read reach, kept beside the traces folder by its own sha256, which the
//! leg's opening frame carries. Written whole before it bears its name and never written over: the
//! frame names the file, and the file proves it is the one named.

use std::collections::BTreeSet;
use std::fmt;
use std::io::{Read as _, Write as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use nika_builtin::Inventory;
use sha2::{Digest, Sha256};

/// The folder, beside a traces folder, that holds the inventory sidecars: a traces folder
/// holds journals alone.
pub const INVENTORY_DIR: &str = "standing-inventory";

/// The sidecars' folder for the journals under `traces`: beside it (`.nika/standing-inventory`
/// for `.nika/traces`).
#[must_use]
pub fn folder(traces: &Path) -> PathBuf {
    traces.parent().map_or_else(
        || traces.join(INVENTORY_DIR),
        |nika| nika.join(INVENTORY_DIR),
    )
}

/// The most bytes a sidecar is read up to: an inventory within its bounds is far smaller.
const READ_CAP: u64 = 64 * 1024 * 1024;

/// Why a sidecar could not be kept or read back.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SidecarError {
    /// The name a journal gave is not a sha256 (64 lowercase hex digits).
    NotAName,
    /// The sidecar is gone.
    Gone(String),
    /// The file under that name does not hold the bytes the name says.
    Altered(String),
    /// The bytes are not an inventory this engine reads.
    NotAnInventory(String),
    /// The folder or the file could not be written or read.
    Io {
        /// The path.
        path: PathBuf,
        /// What failed.
        why: String,
    },
}

impl fmt::Display for SidecarError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAName => f.write_str("the journal names no inventory sidecar"),
            Self::Gone(sha) => write!(f, "the inventory sidecar {sha} is gone"),
            Self::Altered(sha) => write!(f, "the inventory sidecar {sha} was altered"),
            Self::NotAnInventory(sha) => {
                write!(
                    f,
                    "the inventory sidecar {sha} holds no inventory this engine reads"
                )
            }
            Self::Io { path, why } => write!(f, "{}: {why}", path.display()),
        }
    }
}

impl std::error::Error for SidecarError {}

/// Keep `inventory` (already keyed) under `traces`, owner-only like the journals, and return
/// its sha256: the name the leg's opening frame carries. A sidecar already under that name is
/// read back and checked, never written over, and its date is renewed so that no collection
/// takes it for one no journal names.
///
/// # Errors
///
/// The folder or the file cannot be written, or a file already under that name does not hold
/// the same bytes.
pub fn write_inventory(traces: &Path, inventory: &Inventory) -> Result<String, SidecarError> {
    let bytes = inventory.to_json().to_string().into_bytes();
    let sha = format!("{:x}", Sha256::digest(&bytes));
    let dir = folder(traces);
    std::fs::create_dir_all(&dir).map_err(|error| io(&dir, &error))?;
    let path = dir.join(format!("{sha}.json"));
    let spare = dir.join(format!(".{sha}.{}.part", std::process::id()));
    let written = write_new(&spare, &bytes);
    let linked = written.and_then(|()| std::fs::hard_link(&spare, &path));
    let _ = std::fs::remove_file(&spare);
    match linked {
        Ok(()) => Ok(sha),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            read_bytes(&path, &sha)?;
            renew(&path).map_err(|error| io(&path, &error))?;
            Ok(sha)
        }
        Err(error) => Err(io(&path, &error)),
    }
}

/// The inventory a journal names by `sha`, under `traces`, checked against its name.
///
/// # Errors
///
/// `sha` is not a name, the sidecar is gone, altered, unreadable or not an inventory.
pub fn read_inventory(traces: &Path, sha: &str) -> Result<Inventory, SidecarError> {
    if !is_name(sha) {
        return Err(SidecarError::NotAName);
    }
    let path = folder(traces).join(format!("{sha}.json"));
    let bytes = read_bytes(&path, sha)?;
    let value: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| SidecarError::NotAnInventory(sha.to_owned()))?;
    Inventory::from_json(&value).ok_or_else(|| SidecarError::NotAnInventory(sha.to_owned()))
}

/// Remove, under `traces`, every sidecar no journal in `named` names, and every spare a write
/// left, last written before `before` (a leg writes its sidecar before its journal's first
/// frame: a younger one may be a running leg's). Returns how many were removed; a removal that
/// fails is left for later. The caller sweeps only after reading every journal.
pub fn sweep(traces: &Path, named: &BTreeSet<String>, before: SystemTime) -> usize {
    let Ok(entries) = std::fs::read_dir(folder(traces)) else {
        return 0;
    };
    let unnamed = entries.filter_map(Result::ok).filter(|entry| {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            return false;
        };
        let old = (entry.metadata().and_then(|meta| meta.modified())).is_ok_and(|at| at < before);
        let unnamed = name
            .strip_suffix(".json")
            .is_some_and(|sha| is_name(sha) && !named.contains(sha));
        let spare =
            name.starts_with('.') && Path::new(name).extension().is_some_and(|ext| ext == "part");
        old && (unnamed || spare)
    });
    unnamed
        .filter(|entry| std::fs::remove_file(entry.path()).is_ok())
        .count()
}

/// Whether `text` is a sidecar's name: 64 lowercase hex digits.
fn is_name(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn write_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Renew the date of the sidecar at `path`, never through a link, without opening it for
/// writing (a sidecar its owner made read-only stays usable).
fn renew(path: &Path) -> std::io::Result<()> {
    use nix::sys::stat::{UtimensatFlags, utimensat};
    use nix::sys::time::TimeSpec;
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(std::io::ErrorKind::InvalidInput.into());
    };
    let dir = std::fs::File::open(dir)?;
    let now = TimeSpec::UTIME_NOW;
    utimensat(&dir, name, &now, &now, UtimensatFlags::NoFollowSymlink).map_err(std::io::Error::from)
}

/// The bytes of the regular file under `path`, which must hash to `sha`: read up to
/// [`READ_CAP`], never through a link.
fn read_bytes(path: &Path, sha: &str) -> Result<Vec<u8>, SidecarError> {
    // Never through a link, never blocked on a pipe planted under the name.
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(path)
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                SidecarError::Gone(sha.to_owned())
            } else {
                io(path, &error)
            }
        })?;
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return Err(SidecarError::Altered(sha.to_owned()));
    }
    let mut bytes = Vec::new();
    file.take(READ_CAP + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| io(path, &error))?;
    if format!("{:x}", Sha256::digest(&bytes)) == sha {
        Ok(bytes)
    } else {
        Err(SidecarError::Altered(sha.to_owned()))
    }
}

fn io(path: &Path, error: &std::io::Error) -> SidecarError {
    SidecarError::Io {
        path: path.to_path_buf(),
        why: error.to_string(),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;
    use std::time::Duration;

    use super::*;

    /// A traces folder of its own, inside a scratch folder the sidecars sit beside.
    fn traces(name: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!("nika-sidecar-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let dir = base.join("traces");
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn inventory() -> Inventory {
        let mut inventory = Inventory::new();
        inventory.insert("a.txt", 3, [7; 32]);
        inventory.insert_folder("docs");
        inventory
    }

    /// A sidecar is named by its bytes, reads back as written, and a second write of the same
    /// inventory keeps the first file.
    #[test]
    fn a_sidecar_is_named_by_its_bytes_and_kept() {
        let dir = traces("kept");
        let sha = write_inventory(&dir, &inventory()).unwrap();
        assert!(is_name(&sha));
        let path = folder(&dir).join(format!("{sha}.json"));
        assert_eq!(
            format!("{:x}", Sha256::digest(std::fs::read(&path).unwrap())),
            sha
        );
        let back = read_inventory(&dir, &sha).unwrap();
        assert_eq!(back.digest(), inventory().digest());
        assert_eq!(
            write_inventory(&dir, &inventory()).unwrap(),
            sha,
            "the same name"
        );
        let names: Vec<String> = std::fs::read_dir(folder(&dir))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names, [format!("{sha}.json")], "no spare left behind");
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "owner-only, like the journals");
        let old = SystemTime::now() - Duration::from_secs(7_200);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(old)
            .unwrap();
        assert_eq!(write_inventory(&dir, &inventory()).unwrap(), sha);
        let renewed = std::fs::metadata(&path).unwrap().modified().unwrap();
        assert!(
            renewed > old + Duration::from_secs(3_600),
            "a reused sidecar is renewed"
        );
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    /// A name that is not a sha256, a sidecar that is gone, altered or not an inventory: each
    /// refused by its own error, and a write never covers an altered file.
    #[test]
    fn a_sidecar_that_is_not_the_one_named_is_refused() {
        let dir = traces("refused");
        assert_eq!(
            read_inventory(&dir, "../x").err(),
            Some(SidecarError::NotAName)
        );
        let sha = write_inventory(&dir, &inventory()).unwrap();
        let path = folder(&dir).join(format!("{sha}.json"));
        std::fs::write(&path, b"{}").unwrap();
        assert_eq!(
            read_inventory(&dir, &sha).err(),
            Some(SidecarError::Altered(sha.clone()))
        );
        assert_eq!(
            write_inventory(&dir, &inventory()).err(),
            Some(SidecarError::Altered(sha.clone())),
            "never written over"
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"{}");
        std::fs::remove_file(&path).unwrap();
        assert_eq!(
            read_inventory(&dir, &sha).err(),
            Some(SidecarError::Gone(sha.clone()))
        );
        let other = b"[1]";
        let other_sha = format!("{:x}", Sha256::digest(other));
        std::fs::write(folder(&dir).join(format!("{other_sha}.json")), other).unwrap();
        assert_eq!(
            read_inventory(&dir, &other_sha).err(),
            Some(SidecarError::NotAnInventory(other_sha))
        );
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    /// A sweep removes only an old sidecar no journal names.
    #[test]
    fn a_sweep_removes_only_old_unnamed_sidecars() {
        let dir = traces("sweep");
        let kept = write_inventory(&dir, &inventory()).unwrap();
        let mut other = inventory();
        other.insert_folder("more");
        let unnamed = write_inventory(&dir, &other).unwrap();
        let named = BTreeSet::from([kept.clone()]);
        let past = SystemTime::now() - Duration::from_secs(3_600);
        assert_eq!(
            sweep(&dir, &named, past),
            0,
            "both are younger than the bound"
        );
        let future = SystemTime::now() + Duration::from_secs(60);
        assert_eq!(sweep(&dir, &named, future), 1);
        assert!(read_inventory(&dir, &kept).is_ok());
        assert_eq!(
            read_inventory(&dir, &unnamed).err(),
            Some(SidecarError::Gone(unnamed))
        );
        let spare = folder(&dir).join(".abc.12.part");
        std::fs::write(&spare, b"half").unwrap();
        assert_eq!(sweep(&dir, &named, future), 1, "a spare a write left");
        assert!(!spare.exists());
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }
}
