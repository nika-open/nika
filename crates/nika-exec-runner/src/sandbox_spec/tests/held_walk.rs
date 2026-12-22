// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The walk that makes a write grant's folders, on a real run root: a
//! spelling the volume reads as a name no write reaches refuses the command
//! and is never entered or left made, a folder swapped for a link between two
//! steps does not move the walk, a link above a folder the grant rules accept
//! makes nothing for that folder and refuses nothing, what is not made is
//! said, an error that leaves a name unjudged refuses, and the record names
//! where each folder made stands.

use super::*;

/// What making the folders of `spec` under `root` did: each folder made, each
/// folder not made with why, and the refusal, if any.
type Outcome = (Vec<String>, Vec<(String, String)>, Option<FolderRefusal>);

fn outcome(root: &Path, spec: &SandboxSpec) -> Outcome {
    let done = make_write_folders(root, spec);
    (done.made, done.not_made, done.refused)
}

/// What runs at a point of the walk, in these tests.
type Hook = Box<dyn FnMut(WalkPoint, &Path)>;

fn hook(hook: Option<Hook>) {
    super::super::write_folders::set_walk_hook(hook);
}

use super::super::write_folders::WalkPoint;

fn spec_for(root: &Path, writes: &[&str]) -> FixtureResult<SandboxSpec> {
    fixture("derive the jail", spec_of(&permits(&[], writes, &[]), root))
}

/// The device and inode of the entry at `path`, a link not followed: `None`
/// when nothing stands there.
#[cfg(unix)]
fn identity(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt as _;
    std::fs::symlink_metadata(path)
        .ok()
        .map(|meta| (meta.dev(), meta.ino()))
}

fn nothing_at(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_err()
}

/// The Kelvin sign (U+212A) is `k` to a volume that folds case: on such a
/// volume, `.ni\u{212A}a` names the standing `.nika`, and the walk neither
/// enters it nor makes anything in it. Where the volume tells the two apart,
/// the spelling is an ordinary folder.
#[cfg(unix)]
#[test]
fn a_folded_spelling_of_the_state_folder_is_never_entered() -> FixtureResult {
    let root = security_scratch("fold-into")?;
    fixture("make .nika", std::fs::create_dir(root.join(".nika")))?;
    let folded = ".ni\u{212A}a";
    let folds = identity(&root.join(folded)) == identity(&root.join(".nika"));
    let (made, _, refused) = outcome(&root, &spec_for(&root, &[&format!("{folded}/x/")])?);
    assert!(
        nothing_at(&root.join(".nika/x")),
        "nothing in .nika: {made:?}"
    );
    if folds {
        let refused = refused.expect("a spelling of .nika is refused");
        assert_eq!(refused.path, root.join(folded).display().to_string());
        assert!(made.is_empty(), "{made:?}");
    }
    fixture("remove fixture tree", std::fs::remove_dir_all(&root))
}

/// With no `.nika` yet, a folder made under a spelling the volume folds to
/// `.nika` would stand as `.nika`: it is removed again and refused, so `.nika`
/// stays absent.
#[cfg(unix)]
#[test]
fn a_folded_spelling_of_the_state_folder_is_never_left_made() -> FixtureResult {
    let root = security_scratch("fold-make")?;
    let folded = ".ni\u{212A}a";
    let (made, _, refused) = outcome(&root, &spec_for(&root, &[&format!("{folded}/x/")])?);
    assert!(
        nothing_at(&root.join(".nika")),
        ".nika stays absent: {made:?}"
    );
    if refused.is_some() {
        assert!(made.is_empty(), "{made:?}");
        assert!(nothing_at(&root.join(folded)), "the folder made is removed");
    } else {
        assert!(
            root.join(folded).join("x").is_dir(),
            "an ordinary folder here"
        );
    }
    fixture("remove fixture tree", std::fs::remove_dir_all(&root))
}

/// A denied folder spelled with a composed `é`, granted through its
/// decomposed spelling: on a volume that reads both as one name, the walk
/// does not enter it.
#[cfg(unix)]
#[test]
fn another_spelling_of_a_denied_folder_is_never_entered() -> FixtureResult {
    let root = security_scratch("fold-nfd")?;
    let composed = "caf\u{e9}-state";
    let decomposed = "cafe\u{301}-state";
    fixture(
        "make the denied folder",
        std::fs::create_dir(root.join(composed)),
    )?;
    let folds = identity(&root.join(decomposed)) == identity(&root.join(composed));
    let mut spec = spec_for(&root, &[&format!("{decomposed}/x/")])?;
    spec.fs_denied
        .push(root.join(composed).display().to_string());
    let (made, _, refused) = outcome(&root, &spec);
    assert!(
        nothing_at(&root.join(composed).join("x")),
        "nothing in the denied folder: {made:?}"
    );
    if folds {
        assert!(refused.is_some(), "the other spelling is refused");
    }
    fixture("remove fixture tree", std::fs::remove_dir_all(&root))
}

/// The folder `a` is made and held; before the next step, `a` is moved away
/// and a link to another folder takes its name. The next folder is made in
/// the folder the walk holds, never through the link.
#[cfg(unix)]
#[test]
fn a_folder_swapped_for_a_link_between_two_steps_does_not_move_the_walk() -> FixtureResult {
    let root = security_scratch("swap-step")?;
    let elsewhere = security_scratch("swap-step-elsewhere")?;
    let (at, target) = (root.clone(), elsewhere.clone());
    hook(Some(Box::new(move |point, reached: &Path| {
        if point == WalkPoint::Held && reached == at.join("a") && !at.join("a.old").exists() {
            let _ = std::fs::rename(at.join("a"), at.join("a.old"));
            let _ = std::os::unix::fs::symlink(&target, at.join("a"));
        }
    })));
    let spec = spec_for(&root, &["a/b/"]);
    let result = spec.map(|spec| outcome(&root, &spec));
    hook(None);
    let (made, _, refused) = result?;
    assert!(
        nothing_at(&elsewhere.join("b")),
        "nothing made through the link: {made:?} {refused:?}"
    );
    assert!(
        root.join("a.old/b").is_dir(),
        "b is made in the held folder"
    );
    let at = |path: &str| root.join(path).display().to_string();
    assert_eq!(
        made,
        [at("a.old"), at("a.old/b")],
        "the record names where the folders stand"
    );
    fixture("remove fixture tree", std::fs::remove_dir_all(&root))?;
    fixture("remove fixture tree", std::fs::remove_dir_all(&elsewhere))
}

/// `build` is a link to a cache folder, a parent the grant rules accept for
/// `build/out/**` written whole: nothing is made for that grant, the folder is
/// said as not made, nothing is refused, and the other grant's folder is made.
#[cfg(unix)]
#[test]
fn a_link_above_a_folder_makes_nothing_for_it_and_refuses_nothing() -> FixtureResult {
    let root = security_scratch("linked-parent")?;
    let cache = security_scratch("linked-parent-cache")?;
    fixture(
        "link build",
        std::os::unix::fs::symlink(&cache, root.join("build")),
    )?;
    let whole = format!("{}/build/out/**", root.display());
    let spec = spec_for(&root, &[&whole, "out/"])?;
    let (made, behind, refused) = outcome(&root, &spec);
    assert!(refused.is_none(), "{refused:?}");
    assert_eq!(made, vec![root.join("out").display().to_string()]);
    assert_eq!(
        behind,
        vec![(
            root.join("build/out").display().to_string(),
            "a link on the way".to_owned()
        )]
    );
    assert!(
        nothing_at(&cache.join("out")),
        "nothing made through the link"
    );
    fixture("remove fixture tree", std::fs::remove_dir_all(&root))?;
    fixture("remove fixture tree", std::fs::remove_dir_all(&cache))
}

/// Whether the volume reads `spelled` in `root` as the standing `name`.
#[cfg(unix)]
fn folds(root: &Path, spelled: &str, name: &str) -> bool {
    identity(&root.join(spelled)).is_some()
        && identity(&root.join(spelled)) == identity(&root.join(name))
}

/// With `.nika` standing, a grant spelled `.NIKA/x/`, or `.ni\u{212A}a/x/`
/// over a standing `.nika/x`, refuses the command where the volume reads the
/// spelling as `.nika`, and makes nothing in it; where the volume tells it
/// apart, it is an ordinary folder.
#[cfg(unix)]
#[test]
fn another_spelling_of_the_state_folder_refuses_the_command() -> FixtureResult {
    for (tag, spelled, grant, standing) in [
        ("case", ".NIKA", ".NIKA/x/", ".nika"),
        ("kelvin", ".ni\u{212A}a", ".ni\u{212A}a/x/", ".nika/x"),
    ] {
        let root = security_scratch(&format!("fold-refuses-{tag}"))?;
        fixture("make .nika", std::fs::create_dir_all(root.join(standing)))?;
        let (made, not_made, refused) = outcome(&root, &spec_for(&root, &[grant])?);
        if folds(&root, spelled, ".nika") {
            let refused = refused.ok_or(format!("{grant}: not refused: {made:?} {not_made:?}"))?;
            assert_eq!(
                refused.path,
                root.join(spelled).display().to_string(),
                "{grant}"
            );
            assert!(made.is_empty(), "{grant}: {made:?}");
        } else {
            assert!(refused.is_none(), "{grant}: {refused:?}");
        }
        fixture("remove fixture tree", std::fs::remove_dir_all(&root))?;
    }
    Ok(())
}

/// A grant spelled at a project path itself makes nothing there, refuses
/// nothing, and says so.
#[test]
fn a_grant_at_a_project_path_is_said_as_not_made() -> FixtureResult {
    let root = security_scratch("project-path")?;
    let (made, not_made, refused) = outcome(&root, &spec_for(&root, &[".nika/x/", "out/"])?);
    assert!(refused.is_none(), "{refused:?}");
    assert_eq!(made, [root.join("out").display().to_string()]);
    assert_eq!(
        not_made,
        [(
            root.join(".nika/x").display().to_string(),
            "a path no write reaches".to_owned()
        )]
    );
    assert!(nothing_at(&root.join(".nika")), ".nika stays absent");
    fixture("remove fixture tree", std::fs::remove_dir_all(&root))
}

/// A run root that cannot be opened makes nothing, refuses nothing, and says
/// why.
#[cfg(unix)]
#[test]
fn an_unread_run_root_makes_nothing_and_says_so() -> FixtureResult {
    use std::os::unix::fs::PermissionsExt as _;
    let root = security_scratch("root-unread")?;
    let spec = spec_for(&root, &["out/"])?;
    let set = |mode| std::fs::set_permissions(&root, std::fs::Permissions::from_mode(mode));
    fixture("close the run root", set(0o311))?;
    let (made, not_made, refused) = outcome(&root, &spec);
    fixture("open the run root", set(0o755))?;
    assert!(refused.is_none(), "{refused:?}");
    assert!(made.is_empty(), "{made:?}");
    let [(path, why)] = not_made.as_slice() else {
        return Err(format!("one folder said: {not_made:?}"));
    };
    assert_eq!(path, &root.display().to_string());
    assert!(why.starts_with("the run root is not read: "), "{why}");
    assert!(nothing_at(&root.join("out")));
    fixture("remove fixture tree", std::fs::remove_dir_all(&root))
}

/// A state folder that cannot be read leaves unknown whether a folder is it:
/// the command is refused, and nothing is made.
#[cfg(unix)]
#[test]
fn an_unread_state_folder_refuses_the_command() -> FixtureResult {
    use std::os::unix::fs::PermissionsExt as _;
    let root = security_scratch("state-unread")?;
    let locked = root.join("locked");
    fixture("make the locked folder", std::fs::create_dir(&locked))?;
    let mut spec = spec_for(&root, &["out/"])?;
    spec.fs_denied
        .push(locked.join("state").display().to_string());
    let set = |mode| std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(mode));
    fixture("close the locked folder", set(0o600))?;
    let (made, _, refused) = outcome(&root, &spec);
    fixture("open the locked folder", set(0o755))?;
    let refused = refused.ok_or(format!("not refused: {made:?}"))?;
    assert_eq!(refused.path, locked.join("state").display().to_string());
    assert!(
        refused.found.starts_with("not judged: "),
        "{}",
        refused.found
    );
    assert!(made.is_empty(), "{made:?}");
    assert!(nothing_at(&root.join("out")));
    fixture("remove fixture tree", std::fs::remove_dir_all(&root))
}

/// `out` is made, then something else takes its name before the walk opens
/// it: the command is refused, and `out` is said as made.
#[cfg(unix)]
#[test]
fn a_folder_made_then_lost_before_it_is_opened_is_said_as_made() -> FixtureResult {
    let root = security_scratch("made-then-lost")?;
    let at = root.clone();
    hook(Some(Box::new(move |point, path: &Path| {
        if point == WalkPoint::Made && path == at.join("out") {
            let _ = std::fs::rename(at.join("out"), at.join("out.moved"));
            let _ = std::fs::write(at.join("out"), b"in the way\n");
        }
    })));
    let spec = spec_for(&root, &["out/"]);
    let result = spec.map(|spec| outcome(&root, &spec));
    hook(None);
    let (made, _, refused) = result?;
    let refused = refused.ok_or(format!("not refused: {made:?}"))?;
    assert_eq!(refused.found, "a file");
    assert_eq!(
        made,
        [root.join("out").display().to_string()],
        "said as made"
    );
    fixture("remove fixture tree", std::fs::remove_dir_all(&root))
}

/// With no `.nika`, a folder made as `.ni\u{212A}a` that cannot be removed
/// again (something was written in it) is refused, said as made, and the
/// refusal says it is not removed.
#[cfg(unix)]
#[test]
fn a_folded_folder_that_cannot_be_removed_is_said_as_made() -> FixtureResult {
    let root = security_scratch("fold-unremoved")?;
    let spelled = ".ni\u{212A}a";
    let at = root.join(spelled);
    let hooked = at.clone();
    hook(Some(Box::new(move |point, path: &Path| {
        if point == WalkPoint::Made && path == hooked {
            let _ = std::fs::write(hooked.join("kept"), b"kept\n");
        }
    })));
    let spec = spec_for(&root, &[&format!("{spelled}/")]);
    let result = spec.map(|spec| outcome(&root, &spec));
    hook(None);
    let (made, _, refused) = result?;
    if folds(&root, spelled, ".nika") {
        let refused = refused.ok_or(format!("not refused: {made:?}"))?;
        assert!(
            refused.found.contains("is not removed"),
            "{}",
            refused.found
        );
        assert_eq!(made.len(), 1, "said as made: {made:?}");
    }
    fixture("remove fixture tree", std::fs::remove_dir_all(&root))
}

/// `.nika` is a link to `nika-data`. The grant rules accept grants spelled
/// through the target, and the walk refuses them: `nika-data` is the folder
/// `.nika` resolves to, so nothing is made in it.
#[cfg(unix)]
#[test]
fn a_grant_through_the_target_of_a_linked_state_folder_is_refused() -> FixtureResult {
    let root = security_scratch("linked-nika")?;
    fixture(
        "make the state folder",
        std::fs::create_dir_all(root.join("nika-data/state")),
    )?;
    fixture(
        "link .nika",
        std::os::unix::fs::symlink("nika-data", root.join(".nika")),
    )?;
    for grant in ["nika-data/state/x/", "nika-data/mcp_servers.json/"] {
        let spec = spec_for(&root, &[grant])?;
        let (made, _, refused) = outcome(&root, &spec);
        let refused = refused.ok_or(format!("{grant}: not refused: {made:?}"))?;
        assert_eq!(
            refused.path,
            root.join("nika-data").display().to_string(),
            "{grant}"
        );
        assert!(
            refused.found.contains("`.nika`"),
            "{grant}: {}",
            refused.found
        );
        assert!(made.is_empty(), "{grant}: {made:?}");
    }
    assert!(nothing_at(&root.join("nika-data/state/x")));
    assert!(nothing_at(&root.join("nika-data/mcp_servers.json")));
    fixture("remove fixture tree", std::fs::remove_dir_all(&root))
}

/// `.nika` is a link to a folder that does not stand yet: the folder made at
/// that name is the one `.nika` then resolves to, so it is refused and
/// removed again.
#[cfg(unix)]
#[test]
fn a_folder_made_where_a_linked_state_folder_points_is_refused() -> FixtureResult {
    let root = security_scratch("linked-nika-dangling")?;
    fixture(
        "link .nika",
        std::os::unix::fs::symlink("nika-new", root.join(".nika")),
    )?;
    let (made, _, refused) = outcome(&root, &spec_for(&root, &["nika-new/x/"])?);
    let refused = refused.ok_or(format!("not refused: {made:?}"))?;
    assert_eq!(refused.path, root.join("nika-new").display().to_string());
    assert!(made.is_empty(), "{made:?}");
    assert!(
        nothing_at(&root.join("nika-new")),
        "the folder made is removed"
    );
    fixture("remove fixture tree", std::fs::remove_dir_all(&root))
}

/// A run root that is not an absolute path makes nothing, refuses nothing,
/// and says why.
#[test]
fn a_run_root_that_is_not_absolute_makes_nothing_and_says_so() {
    for root in ["", "relative/root"] {
        let mut spec = SandboxSpec::new();
        spec.fs_write = vec!["out/".to_owned()];
        let (made, not_made, refused) = outcome(Path::new(root), &spec);
        assert!(refused.is_none(), "{root:?}: {refused:?}");
        assert!(made.is_empty(), "{root:?}: {made:?}");
        assert_eq!(
            not_made,
            [(
                root.to_owned(),
                "the run root is not an absolute path".to_owned()
            )],
            "{root:?}"
        );
    }
}
