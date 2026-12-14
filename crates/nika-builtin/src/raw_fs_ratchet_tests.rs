// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The raw fs is reached by name, never by habit.
//!
//! Every read a workflow makes goes through the judged view (`judged()`), which re-judges the
//! boundary at open time, reads through the backend's pin, and checks a standing consent
//! record's inventory. The raw fs is reached only through three accessors, each with one job:
//! `ledger_fs()` (the write-origins ledger's own reads), `landing_fs()` (where an output lands,
//! its target probes, an output the call names read back) and `boundary_fs()` (the boundary's
//! own judgment). This ratchet pins how many times each is called in production code: a new
//! call is a decision a reviewer makes, never a slip.

#![allow(clippy::expect_used)]

use std::path::Path;

/// The production part of a source file: everything before its first `#[cfg(test)]` item.
fn production(source: &str) -> &str {
    source
        .find("#[cfg(test)]")
        .map_or(source, |end| &source[..end])
}

fn count(haystack: &str, needle: &str) -> usize {
    haystack.matches(needle).count()
}

#[test]
fn the_raw_fs_is_reached_only_through_its_three_accessors() {
    let lib = production(include_str!("lib.rs"));
    // `self.fs` followed by `.`: the field itself (never `self.fs_boundary`).
    assert_eq!(
        count(lib, "self.fs."),
        4,
        "the field is read only by `ledger_fs`, `landing_fs`, `boundary_fs` and `judged`"
    );
    assert_eq!(
        count(lib, "self.ledger_fs()"),
        2,
        "the ledger: a write's origin and what it wrote"
    );
    assert_eq!(
        count(lib, "self.landing_fs()"),
        6,
        "image_generate, image_fx, image_compose, tts and chart land their outputs; write probes its target"
    );
    assert_eq!(
        count(lib, "self.boundary_fs()"),
        12,
        "the boundary's own judgment, the parent a write needs, the write judged again once its \
         parents exist, a media output refused in a state folder, and a chart's vega file"
    );
}

#[test]
fn the_judged_view_is_built_only_by_judged() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut built = Vec::new();
    let mut stack = vec![src];
    while let Some(dir) = stack.pop() {
        let listing = std::fs::read_dir(&dir); // seam-bypass-ok: the crate's own sources
        for entry in listing.expect("the source folder lists") {
            let path = entry.expect("an entry").path();
            let name = path.to_string_lossy().into_owned();
            let file = path.file_name().map(|f| f.to_string_lossy().into_owned());
            let is_test = file.as_deref().is_some_and(|f| f.contains("test"));
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|e| e == "rs") && !is_test {
                let read = std::fs::read_to_string(&path); // seam-bypass-ok: the crate's own sources
                let source = read.expect("a source file reads");
                let n = count(production(&source), "JudgedFs::new(");
                if n > 0 {
                    built.push((name, n));
                }
            }
        }
    }
    assert_eq!(built.len(), 1, "{built:?}");
    assert!(
        built[0].0.ends_with("src/lib.rs") && built[0].1 == 1,
        "{built:?}"
    );
}
