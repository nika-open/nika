// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The state folder (spec 10 §The state folder · `NIKA-AUTH-013`): the predicates a grant and a
//! path are judged by. A `.nika/state` folder is reserved at any depth of a project; only a
//! literal entry naming the workflow's own folder reaches one, and a wide glob never does.
//!
//! Case folding decides what is reserved, never the own entry: `.NIKA/State` and `.nika/ſtate`
//! are state folders, and an entry that spells one other than byte for byte is refused.

use crate::fit::lexically_normalize;

/// One path part under full Unicode case folding, as far as it decides whether the part is
/// `.nika` or `state`.
///
/// Upper then lower case equals full case folding for every character that folds into the
/// letters of `.nika` and `state` (the Kelvin sign, the long s, the `st` ligatures), with two
/// exceptions handled here: the dotless `ı` folds to itself, and the capital sharp `ẞ` folds
/// to `ss`. Measured against `str.casefold` over every code point (Unicode 16).
fn fold(part: &str) -> String {
    let mut out = String::with_capacity(part.len());
    for c in part.chars() {
        match c {
            '\u{0131}' => out.push(c),
            '\u{1E9E}' => out.push_str("ss"),
            _ => out.extend(c.to_uppercase().flat_map(char::to_lowercase)),
        }
    }
    out
}

/// Whether `.nika` then `state` follow each other among `parts`, under full case folding.
fn holds_state_root<'a>(parts: impl Iterator<Item = &'a str>) -> bool {
    let folded: Vec<String> = parts.map(fold).collect();
    folded
        .windows(2)
        .any(|w| w[0] == ".nika" && w[1] == "state")
}

/// Whether a path or a grant spells a `.nika/state` folder, as written or once its `.` and
/// `..` parts are resolved. A wildcard part spells no name.
#[must_use]
pub fn names_state_folder(entry: &str) -> bool {
    holds_state_root(entry.split('/')) || holds_state_root(lexically_normalize(entry).split('/'))
}

/// Whether `entry` is the one grant that reaches a state folder: `./.nika/state/<name>/` or
/// `.nika/state/<name>/`, or a path or glob under it, each with or without a last `/`, matched
/// byte for byte, with no other empty part, no `.` or `..` part and no expression.
#[must_use]
pub fn own_state_entry(entry: &str, name: &str) -> bool {
    if name.is_empty() || entry.contains("${{") {
        return false;
    }
    let rest = entry.strip_prefix("./").unwrap_or(entry);
    let mut parts: Vec<&str> = rest.split('/').collect();
    if parts.last() == Some(&"") {
        parts.pop(); // one last `/`, on the folder or a path under it
    }
    parts.len() >= 3
        && parts[0] == ".nika"
        && parts[1] == "state"
        && parts[2] == name
        && !parts.iter().any(|p| matches!(*p, "" | "." | ".."))
}

/// Whether `glob` may reach `path` as far as the state folder law goes: a path in a state
/// folder is reached only by a grant that spells one; any other path, by any grant.
#[must_use]
pub fn state_folder_admits(glob: &str, path: &str) -> bool {
    !names_state_folder(path) || names_state_folder(glob)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_state_folder_is_found_at_any_depth_and_in_any_letter_case() {
        for path in [
            ".nika/state/x/a.json",
            "./.nika/state/x/a.json",
            "./sub/.nika/state/x",
            ".NIKA/State/x",
            ".nika/\u{17F}tate/x",
            ".nika/\u{FB06}ate/x",
            ".ni\u{212A}a/state/x",
            "./.nika/state/x/../y/a.json",
            "./out/../.nika/state/x",
            "./.nika/state/../out/a.json",
        ] {
            assert!(names_state_folder(path), "{path}");
        }
    }

    #[test]
    fn other_paths_and_wildcards_name_no_state_folder() {
        for path in [
            "./**",
            ".nika/**",
            ".nika/*/x",
            ".nika/traces/a.ndjson",
            "./state/.nika",
            "./.nika-state/x",
            ".n\u{131}ka/state/x",
            ".nika/\u{1E9E}tate/x",
        ] {
            assert!(!names_state_folder(path), "{path}");
        }
    }

    #[test]
    fn the_fold_matches_full_case_folding_on_the_letters_it_decides() {
        assert_eq!(fold(".NIKA"), ".nika");
        assert_eq!(fold("\u{17F}tate"), "state");
        assert_eq!(fold("\u{FB05}ate"), "state");
        assert_eq!(fold("\u{FB06}ate"), "state");
        assert_eq!(fold("\u{212A}"), "k");
        assert_eq!(fold("\u{131}"), "\u{131}");
        assert_eq!(fold("\u{1E9E}"), "ss");
        assert_eq!(fold("\u{DF}"), "ss");
    }

    #[test]
    fn the_own_entry_is_matched_byte_for_byte() {
        for entry in [
            "./.nika/state/me/",
            "./.nika/state/me",
            ".nika/state/me/",
            ".nika/state/me",
            "./.nika/state/me/**",
            ".nika/state/me/cursor.json",
            "./.nika/state/me/sub/*.json",
        ] {
            assert!(own_state_entry(entry, "me"), "{entry}");
        }
        for entry in [
            "./.nika/state/other/**",
            "./.NIKA/state/me/**",
            "./.nika/\u{17F}tate/me/**",
            "./.nika/state/me/../me/**",
            "./.nika/state/me//x",
            "./.nika/state/./me",
            "./.nika/state/${{ const.me }}/**",
            "./sub/.nika/state/me/**",
            "./.nika/state",
            "./.nika/state/",
            "./.nika/state/me//",
        ] {
            assert!(!own_state_entry(entry, "me"), "{entry}");
        }
        assert!(!own_state_entry(".nika/state//", ""));
    }

    #[test]
    fn a_wide_glob_never_reaches_into_a_state_folder() {
        assert!(!state_folder_admits("./**", "./.nika/state/me/a.json"));
        assert!(!state_folder_admits(".nika/**", ".nika/state/me/a.json"));
        assert!(state_folder_admits(
            "./.nika/state/me/**",
            "./.nika/state/me/a.json"
        ));
        assert!(state_folder_admits("./**", "./out/a.json"));
        assert!(state_folder_admits("./**", "./.nika/traces/a.ndjson"));
    }

    #[test]
    fn the_boundary_fit_leaves_a_state_folder_out_of_a_wide_grant() {
        let boundary = |write: &[&str]| {
            let mut permits = crate::Permits::new();
            let write = write.iter().map(|g| (*g).to_owned()).collect();
            permits.fs = Some(crate::FsPermits::new(vec![], write));
            permits
        };
        let wide = boundary(&["./**"]);
        assert!(!wide.allows_path("./.nika/state/me/a.json", true));
        assert!(!wide.allows_path("./.NIKA/State/me/a.json", true));
        assert!(wide.allows_path("./out/a.json", true));
        let own = boundary(&["./**", "./.nika/state/me/**"]);
        assert!(own.allows_path("./.nika/state/me/a.json", true));
        // The entry that is the folder itself names that folder alone.
        let bare = boundary(&[".nika/state/me"]);
        assert!(!bare.allows_path(".nika/state/me/a.json", true));
    }
}
