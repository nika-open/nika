// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The paths that take a regular file and nothing else
//! (`fs_write_file_only`) at the renderer. These fixtures construct profiles;
//! they never launch sandbox-exec.

use super::*;

/// The two rules one spelling of a file-only path renders to: every write is
/// denied there to anything but a regular file, and every removal.
fn file_only_rules(path: &str) -> FixtureResult<[String; 2]> {
    let quoted = fixture("quote fixture path", sbpl_string(path))?;
    Ok([
        format!(
            "(deny file-write* (require-all (literal {quoted}) \
             (require-not (vnode-type REGULAR-FILE))))\n"
        ),
        format!("(deny file-write-unlink (literal {quoted}))\n"),
    ])
}

/// How many times the profile `p` carries each of the two rule shapes of a
/// file-only path, as `(anything but a regular file, removal)`.
fn file_only_rule_counts(p: &str) -> (usize, usize) {
    (
        p.matches("(deny file-write* (require-all (literal").count(),
        p.matches("(deny file-write-unlink (literal").count(),
    )
}

/// Each file-only path is held in its written spelling and at its canonical
/// place, present (a folder) or absent, after every allow rule, by its two
/// rules per spelling and by no plain deny; the write grants around it stay.
#[test]
fn a_file_only_path_is_held_by_its_two_rules_in_each_spelling() -> FixtureResult {
    let root = scratch("file-only-spellings")?;
    fixture(
        "create a folder at a file-only path",
        std::fs::create_dir_all(root.join("out/dir")),
    )?;
    let written = root.display().to_string();
    let canonical = canon(&root)?;
    let mut spec = SandboxSpec::new();
    spec.fs_write = vec![
        format!("{written}/out"),
        format!("{written}/out/x.png"),
        format!("{written}/out/dir"),
    ];
    spec.fs_write_file_only = vec![format!("{written}/out/x.png"), format!("{written}/out/dir")];
    let p = fixture("profile must build", build_profile(&spec, None))?;
    for grant in ["out", "out/x.png", "out/dir"] {
        let allow = format!("(allow file-write* file-read* (subpath \"{canonical}/{grant}\")");
        assert!(p.contains(&allow), "the write grant {grant} stays: {p}");
    }
    let after = p
        .rfind("(allow")
        .ok_or_else(|| format!("no allow rule: {p}"))?;
    let mut expected = std::collections::BTreeSet::new();
    for name in ["out/x.png", "out/dir"] {
        expected.insert(format!("{written}/{name}"));
        expected.insert(format!("{canonical}/{name}"));
    }
    for path in &expected {
        for rule in file_only_rules(path)? {
            let at = p
                .find(&rule)
                .ok_or_else(|| format!("{path} is not held: {p}"))?;
            assert!(at > after, "{path}: the rule follows every allow rule: {p}");
        }
        let quoted = fixture("quote fixture path", sbpl_string(path))?;
        assert!(
            !p.contains(&format!("(deny file-write* (literal {quoted}))")),
            "{path}: no plain deny: {p}"
        );
    }
    // Each of the three write grants' own folder adds one removal rule of its own.
    assert_eq!(
        file_only_rule_counts(&p),
        (expected.len(), expected.len() + 3),
        "two rules per spelling: {p}"
    );
    assert!(!p.contains("(vnode-type DIRECTORY)"), "{p}");
    assert!(
        !p.contains("(deny file-write* (literal"),
        "no plain deny: {p}"
    );
    fixture("remove fixture tree", std::fs::remove_dir_all(&root))?;
    Ok(())
}

/// Beside a denied path, a file-only path keeps its own two rules and the
/// denied one its plain deny.
#[test]
fn a_file_only_path_and_a_denied_path_keep_their_own_rules() -> FixtureResult {
    let mut spec = SandboxSpec::new();
    spec.fs_write = vec!["/data/out".to_owned(), "/data/out/x.png".to_owned()];
    spec.fs_write_denied = vec!["/data/out/nika.yaml".to_owned()];
    spec.fs_write_file_only = vec!["/data/out/x.png".to_owned()];
    let p = fixture("profile must build", build_profile(&spec, None))?;
    assert!(
        p.contains("(deny file-write* (literal \"/data/out/nika.yaml\"))\n"),
        "{p}"
    );
    for rule in file_only_rules("/data/out/x.png")? {
        assert!(p.contains(&rule), "{p}");
    }
    assert!(
        !p.contains("(deny file-write* (literal \"/data/out/x.png\"))"),
        "{p}"
    );
    // The two write grants' own folders add one removal rule each.
    assert_eq!(file_only_rule_counts(&p), (1, 3), "{p}");
    Ok(())
}

/// A file-only path the profile cannot name (not absolute, holding `..`, or
/// the root) is left out, and the profile builds.
#[test]
fn a_file_only_path_the_profile_cannot_name_is_left_out() -> FixtureResult {
    let mut spec = SandboxSpec::new();
    spec.fs_write = vec!["/data/project/**".to_owned()];
    spec.fs_write_file_only = vec![
        "out/x.png".to_owned(),
        "/data/project/../x.png".to_owned(),
        "/".to_owned(),
    ];
    let p = fixture("profile must build", build_profile(&spec, None))?;
    // The write grant's own folder adds one removal rule of its own.
    assert_eq!(file_only_rule_counts(&p), (0, 1), "{p}");
    Ok(())
}

/// A file-only path crosses the quoting of a granted one: a quote is escaped,
/// a control character refuses the profile.
#[test]
fn a_file_only_path_is_quoted_like_any_path() -> FixtureResult {
    let mut spec = SandboxSpec::new();
    spec.fs_write_file_only = vec!["/data/x\"y/out.png".to_owned()];
    let p = fixture("profile must build", build_profile(&spec, None))?;
    for rule in file_only_rules("/data/x\"y/out.png")? {
        assert!(p.contains(&rule), "{p}");
    }
    assert!(
        p.contains("(literal \"/data/x\\\"y/out.png\")"),
        "the quote is escaped: {p}"
    );
    spec.fs_write_file_only = vec!["/data/x\ny/out.png".to_owned()];
    assert!(matches!(
        build_profile(&spec, None),
        Err(CommandSandboxError::Profile { .. })
    ));
    Ok(())
}
