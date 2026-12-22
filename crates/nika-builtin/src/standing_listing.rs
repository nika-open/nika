// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The inventory as a journal may hold it (spec 10, standing consent (b)): each file's checksum
//! keyed, so that no copy holds a guessable digest of a short file, and its one JSON form.

use serde_json::{Value, json};

use crate::standing_reads::Entry;
use crate::standing_world::Inventory;

/// The format of [`Inventory::to_json`]'s form.
pub const LISTING_FORMAT: u64 = 1;

impl Inventory {
    /// The same inventory, each file's checksum replaced by `key` of it: the form a journal, a
    /// sidecar or a record may hold. Sizes, paths and folders are kept as they are, so
    /// [`Self::digest`] and [`Self::without_state`] work on it unchanged.
    #[must_use]
    pub fn keyed(&self, key: impl Fn(&[u8; 32]) -> [u8; 32]) -> Self {
        let files = (self.files.iter())
            .map(|(path, entry)| {
                let keyed = Entry {
                    len: entry.len,
                    sha256: key(&entry.sha256),
                };
                (path.clone(), keyed)
            })
            .collect();
        Self {
            files,
            folders: self.folders.clone(),
        }
    }

    /// Its one JSON form: the format, each file as `[path, size, checksum]` in path order, each
    /// folder in path order.
    #[must_use]
    pub fn to_json(&self) -> Value {
        let files: Vec<Value> = (self.files())
            .map(|(path, len, checksum)| json!([path, len, checksum]))
            .collect();
        let folders: Vec<&str> = self.folders().collect();
        json!({ "format": LISTING_FORMAT, "files": files, "folders": folders })
    }

    /// The inventory [`Self::to_json`] wrote; `None` for any other form (another format, a
    /// field missing or of another kind, a checksum that is not 64 hex digits).
    #[must_use]
    pub fn from_json(value: &Value) -> Option<Self> {
        if value.get("format")?.as_u64()? != LISTING_FORMAT {
            return None;
        }
        let mut inventory = Self::new();
        for file in value.get("files")?.as_array()? {
            let [path, len, checksum] = file.as_array()?.as_slice() else {
                return None;
            };
            inventory.insert(path.as_str()?, len.as_u64()?, unhex(checksum.as_str()?)?);
        }
        for folder in value.get("folders")?.as_array()? {
            inventory.insert_folder(folder.as_str()?);
        }
        Some(inventory)
    }
}

/// The 32 bytes of 64 lowercase hex digits.
pub(crate) fn unhex(text: &str) -> Option<[u8; 32]> {
    let digits = text.as_bytes();
    if digits.len() != 64 {
        return None;
    }
    let mut bytes = [0_u8; 32];
    for (byte, pair) in bytes.iter_mut().zip(digits.chunks_exact(2)) {
        let high = char::from(pair[0]).to_digit(16)?;
        let low = char::from(pair[1]).to_digit(16)?;
        if pair.iter().any(u8::is_ascii_uppercase) {
            return None;
        }
        *byte = u8::try_from(high * 16 + low).ok()?;
    }
    Some(bytes)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn sample() -> Inventory {
        let mut inventory = Inventory::new();
        inventory.insert_bytes("data/notes.txt", b"alpha\n");
        inventory.insert_bytes("readme.md", b"hi\n");
        inventory.insert_folder("data");
        inventory.insert_folder("data/empty");
        inventory
    }

    /// The JSON form reads back to the same inventory, and nothing else reads as one.
    #[test]
    fn the_listing_reads_back_as_written() {
        let inventory = sample();
        let value = inventory.to_json();
        let back = Inventory::from_json(&value).expect("its own form");
        assert_eq!(back.digest(), inventory.digest());
        assert_eq!(back.to_json(), value);
        let mut other = value.clone();
        other["format"] = json!(2);
        assert!(Inventory::from_json(&other).is_none(), "another format");
        let mut short = value.clone();
        short["files"][0][2] = json!("abc");
        assert!(Inventory::from_json(&short).is_none(), "a short checksum");
        let mut upper = value;
        let checksum = upper["files"][0][2].as_str().unwrap().to_ascii_uppercase();
        upper["files"][0][2] = json!(checksum);
        assert!(Inventory::from_json(&upper).is_none(), "upper-case hex");
    }

    /// Keying replaces every checksum and nothing else: the plain sha256 of no file is left,
    /// and keying commutes with leaving the state out.
    #[test]
    fn a_keyed_inventory_holds_no_plain_checksum() {
        let inventory = sample();
        let key = |sha: &[u8; 32]| {
            let mut out = *sha;
            for byte in &mut out {
                *byte ^= 0x5a;
            }
            out
        };
        let keyed = inventory.keyed(key);
        let plain: Vec<String> = inventory.files().map(|(_, _, sha)| sha).collect();
        let text = keyed.to_json().to_string();
        assert!(plain.iter().all(|sha| !text.contains(sha.as_str())));
        assert_eq!(
            keyed.files().map(|(p, l, _)| (p, l)).collect::<Vec<_>>(),
            inventory
                .files()
                .map(|(p, l, _)| (p, l))
                .collect::<Vec<_>>()
        );
        assert_ne!(keyed.digest(), inventory.digest());
        let state = ["data/notes.txt".to_owned()];
        assert_eq!(
            keyed.without_state(&state).digest(),
            inventory.without_state(&state).keyed(key).digest()
        );
    }
}
