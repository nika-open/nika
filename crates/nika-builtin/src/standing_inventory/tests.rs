// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The inventory walk, on a real folder: what it holds, what it leaves out, its digest, its
//! bounds, and that it never reads through a link.

use std::path::PathBuf;

use super::*;

/// A project under the temp dir, at its canonical place, beside an `outside` folder.
fn project(name: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!("nika-inventory-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    for folder in [
        "project/data/deep",
        "project/data/empty",
        "project/data/.hidden",
        "project/other",
        "outside/.ssh",
    ] {
        std::fs::create_dir_all(base.join(folder)).unwrap();
    }
    let root = base.join("project").canonicalize().unwrap();
    let outside = base.join("outside").canonicalize().unwrap();
    std::fs::write(root.join("data/notes.txt"), b"alpha\n").unwrap();
    std::fs::write(root.join("data/deep/more.txt"), b"beta\n").unwrap();
    std::fs::write(root.join("data/.hidden/secret.txt"), b"hidden\n").unwrap();
    std::fs::write(root.join("data/store.json"), b"{}\n").unwrap();
    std::fs::write(root.join("other/free.txt"), b"free\n").unwrap();
    std::fs::write(outside.join("target.txt"), b"target\n").unwrap();
    std::fs::write(outside.join(".ssh/id"), b"private\n").unwrap();
    std::os::unix::fs::symlink(outside.join("target.txt"), root.join("data/link.txt")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("home")).unwrap();
    root
}

fn cleanup(root: &Path) {
    let _ = std::fs::remove_dir_all(root.parent().unwrap());
}

fn walk(root: &Path, reach: &[&str], left_out: LeftOut<'_>) -> Result<Inventory, InventoryRefused> {
    let reach: Vec<String> = reach.iter().map(|&g| g.to_owned()).collect();
    Inventory::walk(root, &reach, left_out, InventoryBounds::default())
}

#[test]
fn the_walk_holds_the_reach_and_leaves_out_what_it_must() {
    let root = project("holds");
    let withheld = [WithheldFile::of(&root.join("data/store.json"))];
    let left_out = LeftOut::new(&withheld, &[]);
    let inventory = walk(&root, &["./data/**"], left_out).expect("a reach within its bounds");
    let files: Vec<(&str, u64, String)> = inventory.files().collect();
    let paths: Vec<&str> = files.iter().map(|(path, _, _)| *path).collect();
    assert_eq!(
        paths,
        ["data/deep/more.txt", "data/notes.txt"],
        "no link, no store"
    );
    assert_eq!(files[1].1, 6, "its size");
    assert_eq!(files[1].2, hex(&Sha256::digest(b"alpha\n")), "its checksum");
    let folders: Vec<&str> = inventory.folders().collect();
    assert_eq!(
        folders,
        ["data/.hidden", "data/deep", "data/empty"],
        "an empty folder is held, a hidden one held but never entered"
    );
    cleanup(&root);
}

/// A link in the middle of a glob's start is never followed: `home -> outside`, with the
/// reach naming `home/.ssh/*`, holds nothing and reads nothing there.
#[test]
fn a_linked_folder_on_the_way_is_never_followed() {
    let root = project("linked");
    let inventory = walk(&root, &["home/.ssh/*", "home/**"], LeftOut::default()).unwrap();
    assert_eq!(inventory.files().count(), 0);
    assert_eq!(inventory.folders().count(), 0);
    cleanup(&root);
}

/// The files the granting run wrote, and the folders that hold them, are left out.
#[test]
fn the_runs_own_state_is_left_out() {
    let root = project("state");
    std::fs::create_dir_all(root.join("data/out")).unwrap();
    std::fs::write(root.join("data/out/state.json"), b"{\"n\":1}\n").unwrap();
    let state = ["data/out/state.json".to_owned()];
    let left_out = LeftOut::new(&[], &state);
    let walked = walk(&root, &["data/**"], left_out).unwrap();
    assert!(
        walked
            .files()
            .all(|(path, _, _)| path != "data/out/state.json")
    );
    assert!(walked.folders().all(|folder| folder != "data/out"));
    let whole = walk(&root, &["data/**"], LeftOut::default()).unwrap();
    assert_eq!(whole.without_state(&state).digest(), walked.digest());
    std::fs::write(root.join("data/out/state.json"), b"{\"n\":2}\n").unwrap();
    let rewritten = walk(&root, &["data/**"], left_out).unwrap();
    assert_eq!(
        rewritten.digest(),
        walked.digest(),
        "a rewritten state file changes nothing"
    );
    cleanup(&root);
}

#[test]
fn the_digest_names_the_bytes_and_the_shape() {
    let root = project("digest");
    let digest = || {
        walk(&root, &["data/**"], LeftOut::default())
            .unwrap()
            .digest()
    };
    let first = digest();
    assert_eq!(first, digest(), "the same world, the same digest");
    std::fs::write(root.join("data/notes.txt"), b"alpha!\n").unwrap();
    let changed = digest();
    assert_ne!(first, changed, "other bytes");
    std::fs::create_dir_all(root.join("data/new")).unwrap();
    assert_ne!(changed, digest(), "a new folder");
    cleanup(&root);
}

#[test]
fn a_reach_over_its_bounds_is_refused_whole() {
    let root = project("bounds");
    let reach = ["data/**".to_owned()];
    let walk_with = |bounds| Inventory::walk(&root, &reach, LeftOut::default(), bounds).err();
    let over = |over| Some(InventoryRefused::TooLarge { over });
    assert_eq!(
        walk_with(InventoryBounds::new(1, 1 << 20, 1_000)),
        over("files")
    );
    assert_eq!(
        walk_with(InventoryBounds::new(100, 6, 1_000)),
        over("bytes")
    );
    assert_eq!(
        walk_with(InventoryBounds::new(100, 1 << 20, 3)),
        over("visited")
    );
    assert!(matches!(
        walk(&root, &["data/["], LeftOut::default()),
        Err(InventoryRefused::Reach(_))
    ));
    cleanup(&root);
}

/// An exact path is probed as itself, never walked to; a glob outside the root holds nothing;
/// a hidden start below a folder start is still walked.
#[test]
fn each_glob_starts_where_it_must() {
    let reach = |globs: &[&str]| -> Vec<String> { globs.iter().map(|&g| g.to_owned()).collect() };
    let start = |path: &str, exact| Start {
        path: path.to_owned(),
        exact,
    };
    assert_eq!(
        walk_starts(&reach(&["data/**", "data/deep/*.txt", "other/free.txt"])),
        [start("data", false), start("other/free.txt", true)]
    );
    assert_eq!(
        walk_starts(&reach(&["**/*.md", ".github/**", "docs/**"])),
        [start("", false), start(".github", false)]
    );
    assert_eq!(
        walk_starts(&reach(&["**", ".env"])),
        [start("", false)],
        "an exact hidden file under a covering start is not read twice"
    );
    let root = project("starts");
    let exact = walk(
        &root,
        &["other/free.txt", "/etc/**", "../outside/**"],
        LeftOut::default(),
    );
    let paths: Vec<String> = exact
        .unwrap()
        .files()
        .map(|(p, _, _)| p.to_owned())
        .collect();
    assert_eq!(paths, ["other/free.txt"]);
    cleanup(&root);
}

/// The engine's own folder at the root is neither held nor entered by a walk from the root,
/// and the judged reads agree: a root listing with `.nika` in it is no difference.
#[test]
fn the_engines_own_folder_is_no_part_of_the_world() {
    let base = std::env::temp_dir().join(format!("nika-inventory-engine-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join(".nika/standing-consents")).unwrap();
    let root = base.canonicalize().unwrap();
    std::fs::write(root.join(".nika/standing-consents/x.md"), b"{}\n").unwrap();
    std::fs::write(root.join("readme.md"), b"hi\n").unwrap();
    let reach = ["**/*.md".to_owned()];
    let inventory = Inventory::walk(
        &root,
        &reach,
        LeftOut::default(),
        InventoryBounds::default(),
    )
    .unwrap();
    let files: Vec<&str> = inventory.files().map(|(path, _, _)| path).collect();
    assert_eq!(files, ["readme.md"]);
    assert_eq!(inventory.folders().count(), 0);
    let world =
        crate::StandingWorld::enforce(root.clone(), &reach, inventory, Vec::<String>::new())
            .unwrap();
    assert!(world.try_pass());
    let reads = world.reads();
    assert!(reads.check_exists(&root.join(".nika"), true).is_ok());
    let listing = [root.join(".nika"), root.join("readme.md")];
    assert!(reads.check_listing(&root, &listing).is_ok());
    assert!(world.changed().is_none());
    let _ = std::fs::remove_dir_all(&root);
}

/// A reach that starts inside the engine's own folder holds nothing there, whatever it names.
#[test]
fn a_reach_that_starts_in_the_engines_folder_holds_nothing_there() {
    let base = std::env::temp_dir().join(format!("nika-inventory-start-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join(".nika/traces")).unwrap();
    let root = base.canonicalize().unwrap();
    std::fs::write(root.join(".nika/traces/run.ndjson"), b"{}\n").unwrap();
    std::fs::write(root.join(".nika/notes.md"), b"hi\n").unwrap();
    for reach in [&["./.nika/**"][..], &["./.nika/notes.md"], &["./.NIKA/**"]] {
        let inventory = walk(&root, reach, LeftOut::default()).unwrap();
        assert_eq!(inventory.files().count(), 0, "{reach:?}");
        assert_eq!(inventory.folders().count(), 0, "{reach:?}");
    }
    // A folder of that name deeper down, as the operator's `~/.nika` under a wide root, is never
    // walked either, in any letter case.
    std::fs::create_dir_all(root.join("home/.Nika/keys")).unwrap();
    std::fs::write(root.join("home/.Nika/keys/k"), b"k\n").unwrap();
    std::fs::write(root.join("home/readme.md"), b"hi\n").unwrap();
    let wide = walk(&root, &["./home/**"], LeftOut::default()).unwrap();
    let files: Vec<&str> = wide.files().map(|(path, _, _)| path).collect();
    assert_eq!(files, ["home/readme.md"]);
    assert!(
        !wide
            .folders()
            .any(|folder| folder.eq_ignore_ascii_case("home/.nika")),
        "the folder itself is not held"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// A folder the walk cannot open refuses the inventory, unless it is hidden: never a silent cut.
#[test]
fn an_unreadable_folder_refuses_the_walk_unless_hidden() {
    use std::os::unix::fs::PermissionsExt as _;
    let root = project("unreadable");
    let lock = |path: &Path, mode: u32| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    std::fs::create_dir_all(root.join("data/.private")).unwrap();
    lock(&root.join("data/.private"), 0o000);
    assert!(
        walk(&root, &["data/**/*.txt"], LeftOut::default()).is_ok(),
        "a hidden one is skipped"
    );
    std::fs::create_dir_all(root.join("data/locked")).unwrap();
    lock(&root.join("data/locked"), 0o000);
    assert!(matches!(
        walk(&root, &["data/**/*.txt"], LeftOut::default()),
        Err(InventoryRefused::Unreadable { .. })
    ));
    lock(&root.join("data/locked"), 0o755);
    lock(&root.join("data/.private"), 0o755);
    cleanup(&root);
}
