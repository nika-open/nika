// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The paths no write grant opens (`fs_write_denied`) at the renderer.
//! These fixtures construct profiles; they never launch sandbox-exec.

use super::*;

/// The exact rule one spelling of a denied path renders to.
fn deny_rule(path: &str) -> FixtureResult<String> {
    let quoted = fixture("quote fixture path", sbpl_string(path))?;
    Ok(format!("(deny file-write* (literal {quoted}))\n"))
}

/// Each denied path is denied in its written spelling and at its canonical
/// place, present (the project file) or absent (the folder), after every
/// allow rule, one rule per spelling; the write grant around it stays.
#[test]
fn a_denied_path_is_denied_after_every_allow_rule_in_each_spelling() -> FixtureResult {
    let root = scratch("deny-spellings")?;
    fixture(
        "write project file",
        std::fs::write(root.join("nika.yaml"), b"nika: p\n"),
    )?;
    let written = root.display().to_string();
    let canonical = canon(&root)?;
    let mut spec = SandboxSpec::new();
    spec.fs_write = vec![format!("{written}/**")];
    spec.fs_write_denied = vec![format!("{written}/nika.yaml"), format!("{written}/.nika")];
    let p = fixture("profile must build", build_profile(&spec, None))?;
    assert!(
        p.contains(&format!(
            "(allow file-write* file-read* (subpath \"{canonical}\"))\n"
        )),
        "the write grant stays: {p}"
    );
    let after = p
        .rfind("(allow")
        .ok_or_else(|| format!("no allow rule: {p}"))?;
    let mut expected = std::collections::BTreeSet::new();
    for name in ["nika.yaml", ".nika"] {
        expected.insert(format!("{written}/{name}"));
        expected.insert(format!("{canonical}/{name}"));
    }
    for path in &expected {
        let rule = deny_rule(path)?;
        let at = p
            .find(&rule)
            .ok_or_else(|| format!("{path} is not denied: {p}"))?;
        assert!(at > after, "{path}: the deny follows every allow rule: {p}");
    }
    assert_eq!(
        p.matches("(deny file-write* (literal").count(),
        expected.len(),
        "one rule per spelling: {p}"
    );
    fixture("remove fixture tree", std::fs::remove_dir_all(&root))?;
    Ok(())
}

/// A denied entry that is a link is denied at its own name and where it
/// points.
#[test]
fn a_denied_link_is_denied_where_it_points_too() -> FixtureResult {
    let root = PathBuf::from(canon(&scratch("deny-link")?)?);
    fixture(
        "write link target",
        std::fs::write(root.join("real.yaml"), b"nika: p\n"),
    )?;
    fixture(
        "create fixture link",
        std::os::unix::fs::symlink(root.join("real.yaml"), root.join("nika.yaml")),
    )?;
    let mut spec = SandboxSpec::new();
    spec.fs_write = vec![format!("{}/**", root.display())];
    spec.fs_write_denied = vec![root.join("nika.yaml").display().to_string()];
    let p = fixture("profile must build", build_profile(&spec, None))?;
    for name in ["nika.yaml", "real.yaml"] {
        let rule = deny_rule(&root.join(name).display().to_string())?;
        assert!(p.contains(&rule), "{name} is denied: {p}");
    }
    assert_eq!(p.matches("(deny file-write* (literal").count(), 2, "{p}");
    fixture("remove fixture tree", std::fs::remove_dir_all(&root))?;
    Ok(())
}

/// No denied path, no deny rule. A denied path the profile cannot name (not
/// absolute, holding `..`, or the root) is left out, and the profile builds.
#[test]
fn a_denied_path_the_profile_cannot_name_is_left_out() -> FixtureResult {
    let p = fixture(
        "profile must build",
        build_profile(&SandboxSpec::new(), None),
    )?;
    assert!(!p.contains("(deny file-write* (literal"), "{p}");
    let mut spec = SandboxSpec::new();
    spec.fs_write = vec!["/data/project/**".to_owned()];
    spec.fs_write_denied = vec![
        "nika.yaml".to_owned(),
        "/data/project/../nika.yaml".to_owned(),
        "/".to_owned(),
    ];
    let p = fixture("profile must build", build_profile(&spec, None))?;
    assert!(!p.contains("(deny file-write* (literal"), "{p}");
    Ok(())
}

/// A denied path crosses the quoting of a granted one: a quote is escaped,
/// a control character refuses the profile.
#[test]
fn a_denied_path_is_quoted_like_any_path() -> FixtureResult {
    let mut spec = SandboxSpec::new();
    spec.fs_write_denied = vec!["/data/x\"y/nika.yaml".to_owned()];
    let p = fixture("profile must build", build_profile(&spec, None))?;
    assert!(
        p.contains("(deny file-write* (literal \"/data/x\\\"y/nika.yaml\"))\n"),
        "{p}"
    );
    spec.fs_write_denied = vec!["/data/x\ny/nika.yaml".to_owned()];
    assert!(matches!(
        build_profile(&spec, None),
        Err(CommandSandboxError::Profile { .. })
    ));
    Ok(())
}
