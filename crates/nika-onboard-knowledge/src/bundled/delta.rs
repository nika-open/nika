// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A retained release kept as what differs from the release that replaced it: most of its bytes
//! are that one's, so holding them twice would only make the binary heavier.
//!
//! A delta (`nika-knowledge-delta/1`) names, for each file whose bytes differ, the pieces that
//! rebuild it in order: `[start, length]` copies bytes of the same path in the newer release, a
//! text is written as it is. `without` lists the paths the former release did not hold; every
//! other path is the newer release's file. Nothing here is trusted: a piece that does not fit
//! leaves its file out, and the strict door judges what was rebuilt against the former manifest,
//! which pins the inventory and every byte.

use std::collections::BTreeMap;

use serde_json::Value;

/// The former release's files, rebuilt from `delta` over the files of the release that replaced it.
pub(super) fn rebuild(
    delta: &str,
    mut over: BTreeMap<String, Vec<u8>>,
) -> BTreeMap<String, Vec<u8>> {
    let delta: Value = serde_json::from_str(delta).unwrap_or_default();
    for path in (delta["without"].as_array().into_iter().flatten()).filter_map(Value::as_str) {
        over.remove(path);
    }
    for (path, pieces) in delta["files"].as_object().into_iter().flatten() {
        let base = over.remove(path).unwrap_or_default();
        let parts = pieces.as_array().into_iter().flatten();
        if let Some(parts) = parts
            .map(|part| piece(part, &base))
            .collect::<Option<Vec<_>>>()
        {
            over.insert(path.clone(), parts.concat());
        }
    }
    over
}

/// One piece of a file: a text as it is, or the bytes `[start, length]` names in `base`.
fn piece<'a>(part: &'a Value, base: &'a [u8]) -> Option<&'a [u8]> {
    if let Some(text) = part.as_str() {
        return Some(text.as_bytes());
    }
    let [start, length] = part.as_array()?.as_slice() else {
        return None;
    };
    let start = usize::try_from(start.as_u64()?).ok()?;
    let length = usize::try_from(length.as_u64()?).ok()?;
    base.get(start..start.checked_add(length)?)
}
