// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The current release: the r3.6 payload of the run contract (profile r2, `policy-additive-1`: the
//! r3.5 release, four jobs added and the corrections its notice lists), embedded whole from its
//! directory. Its inventory is not listed here: admission checks every file against
//! the manifest the trusted snapshot names, so a file added to or removed from the directory is
//! refused, never served (the build script makes cargo rescan the directory).

use std::collections::BTreeMap;

use include_dir::{Dir, DirEntry, include_dir};

static PAYLOAD: Dir<'static> =
    include_dir!("$CARGO_MANIFEST_DIR/assets/knowledge-release-0.129.0-r3.6-foundry-20261222");

pub(super) const SNAPSHOT_SHA256: &str =
    "6793e59ef58c77850e30cb848b27fb3371b8d9290d21492ccd953fdc61328c82";
pub(super) const POLICY_ID: &str = "policy-additive-1";
pub(super) const POLICY_SHA256: &str =
    "364a70c4bdb0eee978999e46332aa59eed9f5a477db6a03ff16af05c16b0995d";

/// Every embedded file, by its path relative to the payload root (`/`-separated).
pub(super) fn files() -> BTreeMap<String, Vec<u8>> {
    walk(&PAYLOAD)
}

/// Every file of an embedded directory, by its path relative to it (`/`-separated).
pub(super) fn walk(payload: &'static Dir<'static>) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut dirs = vec![payload];
    while let Some(dir) = dirs.pop() {
        for entry in dir.entries() {
            match entry {
                DirEntry::Dir(inner) => dirs.push(inner),
                DirEntry::File(file) => {
                    let path: Vec<_> = (file.path().components())
                        .map(|part| part.as_os_str().to_string_lossy())
                        .collect();
                    files.insert(path.join("/"), file.contents().to_vec());
                }
            }
        }
    }
    files
}
