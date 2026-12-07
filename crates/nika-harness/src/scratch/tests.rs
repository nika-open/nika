// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A seat's folder is new, empty, readable by its owner only and gone with its holder; and
//! every production file of this crate makes its folders here.

use std::path::{Path, PathBuf};

use super::private;

/// The permission bits of `path`.
#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .expect("metadata")
        .permissions()
        .mode()
        & 0o777
}

/// A folder in the temporary directory: named with its prefix, readable by its owner only,
/// empty, and removed when its holder drops.
#[cfg(unix)]
#[test]
fn a_folder_is_readable_by_its_owner_only_and_dies_with_its_holder() {
    let folder = private("nika-scratch-test-", None).expect("a folder");
    let path = folder.path().to_path_buf();
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .expect("a name");
    assert!(name.starts_with("nika-scratch-test-"), "{name}");
    assert_eq!(mode(&path), 0o700, "{}", path.display());
    assert_eq!(std::fs::read_dir(&path).expect("listed").count(), 0);
    std::fs::write(path.join("left"), "by the seat").expect("written");
    drop(folder);
    assert!(
        !path.exists(),
        "the folder and what the seat left go together"
    );
}

/// A folder asked for in a parent is made there, with the same mode.
#[cfg(unix)]
#[test]
fn a_folder_asked_in_a_parent_is_made_there() {
    let parent = tempfile::tempdir().expect("a parent");
    let folder = private("nika-scratch-test-", Some(parent.path())).expect("a folder");
    assert_eq!(folder.path().parent(), Some(parent.path()));
    assert_eq!(mode(folder.path()), 0o700);
}

/// Whether `line` gates an item compiled only under test: `#[cfg(test)]`, or an `all(...)`
/// that requires `test`. An item under `any(...)` or `not(test)` is compiled outside tests too.
fn test_gate(line: &str) -> bool {
    let gate = line.trim();
    let all_of_test = gate.starts_with("#[cfg(all(")
        && !gate.contains("any(")
        && !gate.contains("not(test")
        && ["(test,", " test,", " test)"]
            .iter()
            .any(|word| gate.contains(word));
    gate == "#[cfg(test)]" || all_of_test
}

/// The production lines of `text`, numbered from 1: every line but those of an item compiled
/// only under test, which are its gate, its other attributes, its signature and its body, down
/// to the closing line at the item's own indentation (where rustfmt puts it), `}` alone or
/// followed by `;` or `,`. A field, variant or arm whose first line ends with `,` is that line
/// alone. Production code after a test item is read too.
fn production(text: &str) -> Vec<(usize, &str)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut kept = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        if !test_gate(lines[at]) {
            kept.push((at + 1, lines[at]));
            at += 1;
            continue;
        }
        let mut item = at + 1;
        while (lines.get(item)).is_some_and(|line| line.trim_start().starts_with("#[")) {
            item += 1;
        }
        let Some(first) = lines.get(item) else {
            break;
        };
        if first.trim_end().ends_with(',') {
            at = item + 1;
            continue;
        }
        let indent = &first[..first.len() - first.trim_start().len()];
        let Some(opened) = (item..lines.len()).find(|&end| {
            let line = lines[end].trim_end();
            line.ends_with('{') || line.ends_with(';')
        }) else {
            break;
        };
        at = if lines[opened].trim_end().ends_with(';') {
            opened + 1
        } else {
            let close = format!("{indent}}}");
            (opened + 1..lines.len())
                .find(|&end| {
                    (lines[end].trim_end().strip_prefix(close.as_str()))
                        .is_some_and(|rest| ["", ";", ","].contains(&rest))
                })
                .map_or(lines.len(), |end| end + 1)
        };
    }
    kept
}

/// Whether `line` makes a folder itself, or reaches for a way to: a path through `tempfile`
/// other than its `TempDir` type, a `TempDir::` function, or the temporary directory itself,
/// called or passed as a function.
fn makes_a_folder(line: &str) -> bool {
    let code = line.split("//").next().unwrap_or("");
    if ["TempDir::", "temp_dir(", "env::temp_dir"]
        .iter()
        .any(|way| code.contains(way))
    {
        return true;
    }
    code.match_indices("tempfile::").any(|(at, path)| {
        let rest = &code[at + path.len()..];
        !rest.starts_with("TempDir") || rest.starts_with("TempDir::")
    })
}

/// The filter reads past an item compiled only under test and skips all of it, keeps a
/// `not(test)` item, and sees every way of making a folder: a function, a grouped `use`, a
/// `TempDir::` constructor, the temporary directory called or passed. The `TempDir` type
/// alone is no folder. A test-only field is one line, and a test item may close with `};`.
#[test]
fn the_filter_skips_test_items_and_sees_every_way_to_make_a_folder() {
    let text = "\
fn kept() -> tempfile::TempDir { make() }
#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    fn helper() { let _ = tempfile::tempdir(); }
}
#[cfg(all(test, unix))]
fn only_tested(
    a: u8,
) {
    let _ = tempfile::Builder::new();
}
#[cfg(not(test))]
fn shipped() { let _ = tempfile::tempdir(); }
use tempfile::{tempdir, Builder};
fn other() { let _ = tempfile::TempDir::with_prefix(\"x\"); }
fn third() { let _ = std::env::temp_dir(); }
struct Holder {
    #[cfg(test)]
    probe: u8,
}
fn after_a_field() {
    let _ = tempfile::tempdir();
}
#[cfg(test)]
const PROBE: Probe = Probe {
    a: 1,
};
fn after_a_const() { let _ = tempfile::tempdir(); }
fn passed() -> PathBuf { None.map_or_else(std::env::temp_dir, PathBuf::from) }
";
    let flagged: Vec<usize> = (production(text).into_iter())
        .filter(|(_, line)| makes_a_folder(line))
        .map(|(at, _)| at)
        .collect();
    assert_eq!(flagged, [14, 15, 16, 17, 23, 29, 30]);
}

/// Every `.rs` file under `dir`, in name order.
fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = (std::fs::read_dir(dir).expect("listed"))
        .map(|entry| entry.expect("an entry").path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
}

/// Whether the file at `relative` (from `src/`) is a test file: `tests.rs`, `*_tests.rs`, or
/// a file under a `tests` folder.
fn test_file(relative: &Path) -> bool {
    let name = (relative.file_name())
        .and_then(|name| name.to_str())
        .unwrap_or("");
    name == "tests.rs"
        || name.ends_with("_tests.rs")
        || (relative.components()).any(|part| part.as_os_str() == "tests")
}

/// No production code of this crate makes a folder with `tempfile` or the temporary directory
/// itself: each goes through [`private`], so none is created with the system's default
/// permissions. Test files and items compiled only under test are not read.
#[test]
fn every_seat_folder_of_the_crate_is_made_here() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    sources(&src, &mut files);
    let mut read = 0_usize;
    let mut stray = Vec::new();
    for path in files {
        let relative = path.strip_prefix(&src).expect("a file under src");
        if test_file(relative) || relative == Path::new("scratch.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("read");
        read += 1;
        for (at, line) in production(&text) {
            if makes_a_folder(line) {
                stray.push(format!("{}:{at}", relative.display()));
            }
        }
    }
    assert!(
        read > 20,
        "the walk read the crate's production files: {read}"
    );
    assert!(
        stray.is_empty(),
        "a folder made outside `scratch::private`: {stray:#?}"
    );
}
