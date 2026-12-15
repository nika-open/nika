// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The folder of each write grant stays where it is, at the renderer. These
//! fixtures construct profiles; they never launch sandbox-exec.

use super::*;

/// The rule one spelling of a write grant's folder renders to: no removal there,
/// which a rename or a swap of that entry is checked under too.
fn held_in_place(path: &str) -> FixtureResult<String> {
    let quoted = fixture("quote fixture path", sbpl_string(path))?;
    Ok(format!("(deny file-write-unlink (literal {quoted}))\n"))
}

/// Each write grant's folder, a pattern's folder and an exact file included, is
/// held in place by one rule after every allow rule, in the spelling its own
/// allow rule uses (its existing ancestors canonical); its write grant stays,
/// and nothing else is denied there.
#[test]
fn each_write_grant_folder_is_held_in_place_in_its_own_spelling() -> FixtureResult {
    let root = scratch("grant-folders")?;
    fixture(
        "create a granted folder",
        std::fs::create_dir_all(root.join("out")),
    )?;
    fixture(
        "write a granted file",
        std::fs::write(root.join("state.db"), b""),
    )?;
    let written = root.display().to_string();
    let canonical = canon(&root)?;
    let mut spec = SandboxSpec::new();
    spec.fs_write = vec![
        format!("{written}/out"),
        format!("{written}/logs/**"),
        format!("{written}/state.db"),
        format!("{written}/later/"),
    ];
    let p = fixture("profile must build", build_profile(&spec, None))?;
    for grant in ["out", "logs", "state.db", "later"] {
        let allow = format!("(allow file-write* file-read* (subpath \"{canonical}/{grant}\")");
        assert!(p.contains(&allow), "the write grant {grant} stays: {p}");
    }
    let after = p
        .rfind("(allow")
        .ok_or_else(|| format!("no allow rule: {p}"))?;
    let mut expected = std::collections::BTreeSet::new();
    for name in ["out", "logs", "state.db", "later"] {
        expected.insert(format!("{canonical}/{name}"));
    }
    for path in &expected {
        let rule = held_in_place(path)?;
        let at = p
            .find(&rule)
            .ok_or_else(|| format!("{path} is not held in place: {p}"))?;
        assert!(at > after, "{path}: the rule follows every allow rule: {p}");
        let quoted = fixture("quote fixture path", sbpl_string(path))?;
        assert!(
            !p.contains(&format!("(deny file-write* (literal {quoted}))")),
            "{path}: no other deny: {p}"
        );
    }
    assert_eq!(
        p.matches("(deny file-write-unlink (literal").count(),
        expected.len(),
        "one rule per grant: {p}"
    );
    if written != canonical {
        let other = format!("(literal \"{written}/");
        assert!(!p.contains(&other), "no other spelling: {p}");
    }
    fixture("remove fixture tree", std::fs::remove_dir_all(&root))?;
    Ok(())
}

/// A profile without a write grant holds no folder in place; a write grant
/// with no literal prefix adds no rule.
#[test]
fn no_write_grant_holds_no_folder() -> FixtureResult {
    let mut spec = SandboxSpec::new();
    spec.fs_read = vec!["/data/in/**".to_owned()];
    let p = fixture("profile must build", build_profile(&spec, None))?;
    assert!(!p.contains("(deny file-write-unlink (literal"), "{p}");
    spec.fs_write = vec!["**".to_owned()];
    let p = fixture("profile must build", build_profile(&spec, None))?;
    assert!(!p.contains("(deny file-write-unlink (literal"), "{p}");
    Ok(())
}

/// A write grant's folder crosses the quoting of the grant itself.
#[test]
fn a_write_grant_folder_is_quoted_like_its_grant() -> FixtureResult {
    let mut spec = SandboxSpec::new();
    spec.fs_write = vec!["/data/x\"y/out/**".to_owned()];
    let p = fixture("profile must build", build_profile(&spec, None))?;
    assert!(
        p.contains("(deny file-write-unlink (literal \"/data/x\\\"y/out\"))\n"),
        "{p}"
    );
    Ok(())
}
