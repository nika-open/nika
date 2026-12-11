// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The state folder deny at the renderer (spec 10 §The state folder): one rule, the profile's
//! last, so no allow before it reopens a state folder. These fixtures construct profiles; they
//! never launch sandbox-exec.

use super::*;

/// Whatever the grants open, wide reads and writes and a denied path included, the profile ends
/// with the state folder deny, after every other rule.
#[test]
fn the_state_folder_deny_is_the_last_rule_of_every_profile() -> FixtureResult {
    let root = scratch("state-folder-deny")?;
    let at = root.display().to_string();
    let mut wide = SandboxSpec::new();
    wide.fs_read = vec![format!("{at}/**")];
    wide.fs_write = vec![format!("{at}/**")];
    wide.fs_write_denied = vec![format!("{at}/nika.yaml")];
    for spec in [SandboxSpec::new(), wide] {
        let p = fixture("profile must build", build_profile(&spec, None))?;
        assert!(p.ends_with(STATE_FOLDER_DENY), "{p}");
        assert_eq!(p.matches(STATE_FOLDER_DENY).count(), 1);
    }
    Ok(())
}

/// The rule denies reads and writes, creation included, and folds the letter case of every part
/// of `.nika/state`, the Kelvin sign and the long s included.
#[test]
fn the_state_folder_deny_reads_and_writes_in_every_letter_case() {
    assert!(STATE_FOLDER_DENY.starts_with("(deny file-read* file-write* (regex #\""));
    // The `.nika` entry itself is never removed or renamed, so no move takes a state folder out
    // of the rule; it is still made where it is absent.
    assert!(
        STATE_FOLDER_DENY
            .contains("(deny file-write-unlink (regex #\"/\\.[nN][iI](k|K|\u{212A})[aA]$\"))")
    );
    for part in [
        "[nN]", "[iI]", "\u{212A}", "[aA]", "\u{17F}", "\u{FB05}", "\u{FB06}", "[tT]", "[eE]",
        "(/|$)",
    ] {
        assert!(STATE_FOLDER_DENY.contains(part), "{part}");
    }
}

/// Each folder no jail reaches is denied for reading and writing as a subpath, after every allow
/// rule and before the state folder rules that end the profile.
#[test]
fn a_denied_folder_is_denied_after_every_allow_rule() -> FixtureResult {
    let root = scratch("denied-folders")?;
    let at = root.display().to_string();
    let mut spec = SandboxSpec::new();
    spec.fs_read = vec![format!("{at}/**")];
    spec.fs_write = vec![format!("{at}/**")];
    spec.fs_denied = vec![format!("{at}/.nika/state"), format!("{at}/home/.nika")];
    let p = fixture("profile must build", build_profile(&spec, None))?;
    let first = p
        .find("(deny file-read* file-write* (subpath")
        .ok_or("a subpath deny")?;
    assert!(
        !p[first..].contains("(allow"),
        "no allow after the first denied folder: {p}"
    );
    for folder in [".nika/state", "home/.nika"] {
        let rule = format!("{folder}\"))");
        assert!(p.contains(&rule), "{folder}: {p}");
    }
    assert!(p.ends_with(STATE_FOLDER_DENY));
    Ok(())
}
