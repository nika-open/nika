// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::*;

/// A body of `approved.json` as its owner might define one.
#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Body {
    files: BTreeMap<String, SealRecord>,
    servers: BTreeMap<String, String>,
}

/// A home and a project root under the temp dir, at their canonical places, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("nika-ledger-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("home")).unwrap();
        std::fs::create_dir_all(dir.join("project")).unwrap();
        Self(std::fs::canonicalize(&dir).unwrap())
    }

    fn home(&self) -> GuardHome {
        GuardHome::at(&self.0.join("home")).expect("an absolute home that exists")
    }

    fn root(&self) -> PathBuf {
        self.0.join("project")
    }

    /// The project file, written with `text`.
    fn project_file(&self, text: &str) -> PathBuf {
        let file = self.root().join(nika_vocab::project::FILE_NAME);
        std::fs::write(&file, text).unwrap();
        file
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// The folder of a project is named by the SHA-256 of its canonical root, created owner-only
/// below the home, and belongs to that root.
#[test]
fn a_projects_folder_is_named_by_its_canonical_root() {
    let scratch = Scratch::new("named");
    let home = scratch.home();
    // A path with a `.` in it names the same root.
    let folder = home.open(&scratch.root().join(".")).unwrap();
    let key = nika_event::source_id::sha256_hex(scratch.root().as_os_str().as_encoded_bytes());
    assert_eq!(key.len(), 64);
    assert_eq!(folder.path(), scratch.0.join("home/.nika/guard").join(&key));
    assert_eq!(folder.root(), scratch.root());
    assert_eq!(home.engine_folder(), scratch.0.join("home/.nika"));
    #[cfg(unix)]
    {
        assert_eq!(mode(&scratch.0.join("home/.nika/guard")), 0o700);
        assert_eq!(mode(folder.path()), 0o700);
    }
}

/// Reading never creates a folder: a project with none, or a root that does not exist, has none,
/// a project file with no guard folder is held by nothing, and the home is left as it was.
#[test]
fn looking_for_a_folder_creates_none() {
    let scratch = Scratch::new("existing");
    let home = scratch.home();
    assert!(home.existing(&scratch.root()).unwrap().is_none());
    assert!(home.existing(&scratch.0.join("gone")).unwrap().is_none());
    let file = scratch.project_file("nika: p\n");
    assert_eq!(
        held_now(&home, &file, &SealRecord::of(&file)),
        Ok(Standing::Free)
    );
    let names = |dir: &Path| std::fs::read_dir(dir).unwrap().count();
    assert_eq!(names(home.path()), 0, "nothing was created in the home");
    let opened = home.open(&scratch.root()).unwrap();
    let found = home.existing(&scratch.root()).unwrap().expect("the folder");
    assert_eq!(found.path(), opened.path());
    assert_eq!(names(found.path()), 0, "reading made no record");
}

/// A relative home is no home.
#[test]
fn a_relative_home_is_none() {
    assert_eq!(GuardHome::at(Path::new("relative/home")), None);
}

/// What `nika mcp approve` records is written owner-only, in the record envelope, and read back
/// as written; nothing recorded reads as `None`.
#[test]
fn approvals_are_read_back_as_written() {
    let scratch = Scratch::new("approvals");
    let folder = scratch.home().open(&scratch.root()).unwrap();
    assert_eq!(folder.approved::<Body>().unwrap(), None);
    let record = SealRecord::of(&scratch.project_file("nika: p\n"));
    let mut body = Body::default();
    body.files.insert(".nika/mcp_pins.json".to_owned(), record);
    body.servers
        .insert("abench".to_owned(), "blake3:e".to_owned());
    let _lock = folder.lock().unwrap();
    folder.write_approved(&body).unwrap();
    assert_eq!(folder.approved::<Body>().unwrap(), Some(body));
    let text = std::fs::read_to_string(folder.path().join("approved.json")).unwrap();
    let head = format!(
        "{{\n  \"guard_format\": 1,\n  \"root\": \"{}\",\n  \"files\": {{",
        scratch.root().display()
    );
    assert!(text.starts_with(&head), "{text}");
    assert!(text.ends_with("}\n"), "{text}");
    #[cfg(unix)]
    assert_eq!(mode(&folder.path().join("approved.json")), 0o600);
}

/// A record of another project, or in another format, is refused, never read as empty.
#[test]
fn a_foreign_or_unknown_record_is_corrupt() {
    let scratch = Scratch::new("corrupt");
    let folder = scratch.home().open(&scratch.root()).unwrap();
    let path = folder.path().join("approved.json");
    let write = |format: u32, root: &str| {
        let text = format!(
            "{{\"guard_format\": {format}, \"root\": \"{root}\", \"files\": {{}}, \"servers\": {{}}}}"
        );
        std::fs::write(&path, text).unwrap();
    };
    write(1, "/elsewhere");
    assert_eq!(
        folder.approved::<Body>(),
        Err(LedgerError::Corrupt {
            path: path.clone(),
            why: format!(
                "it records the project `/elsewhere`, not `{}`",
                scratch.root().display()
            ),
        })
    );
    write(2, &scratch.root().display().to_string());
    assert_eq!(
        folder.approved::<Body>(),
        Err(LedgerError::Corrupt {
            path: path.clone(),
            why: "guard_format 2 · this engine reads format 1".to_owned(),
        })
    );
    std::fs::write(&path, "{ not json").unwrap();
    assert!(matches!(
        folder.approved::<Body>(),
        Err(LedgerError::Corrupt { path: at, .. }) if at == path
    ));
}

/// A symbolic link at `~/.nika` itself is followed, once: the guard folder is made, found and
/// read where it points, named below `~/.nika`, and both places are the engine's own. A link to
/// nothing is no folder, and reading creates nothing where it points.
#[cfg(unix)]
#[test]
fn a_link_at_the_engine_folder_is_followed() {
    let scratch = Scratch::new("linked-engine");
    let elsewhere = scratch.0.join("elsewhere");
    std::os::unix::fs::symlink(&elsewhere, scratch.0.join("home/.nika")).unwrap();
    let home = scratch.home();
    assert_eq!(
        home.existing(&scratch.root()).map(|found| found.is_none()),
        Ok(true)
    );
    assert!(
        !elsewhere.exists(),
        "reading created nothing where the link points"
    );
    assert_eq!(
        home.engine_places(),
        Ok(vec![scratch.0.join("home/.nika"), elsewhere.clone()])
    );
    std::fs::create_dir_all(&elsewhere).unwrap();
    let file = scratch.project_file("nika: held\n");
    record_hold(&home, &file, SealRecord::of(&file)).unwrap();
    let key = nika_event::source_id::sha256_hex(scratch.root().as_os_str().as_encoded_bytes());
    assert!(
        elsewhere
            .join("guard")
            .join(&key)
            .join("held.json")
            .is_file()
    );
    let found = home.existing(&scratch.root()).unwrap().expect("the folder");
    assert_eq!(found.path(), scratch.0.join("home/.nika/guard").join(&key));
    assert_eq!(
        held_now(&home, &file, &SealRecord::of(&file)),
        Ok(Standing::AsHeld)
    );
    assert_eq!(
        home.engine_places(),
        Ok(vec![scratch.0.join("home/.nika"), elsewhere])
    );
}

/// A link at `~/.nika` that names a further link whose target does not exist is refused: a folder
/// made at that target later would be reached through a second link and never reserved.
#[cfg(unix)]
#[test]
fn a_link_at_the_engine_folder_naming_a_dangling_link_is_refused() {
    let scratch = Scratch::new("dangling-hop");
    let hop = scratch.0.join("hop");
    std::os::unix::fs::symlink(scratch.0.join("gone"), &hop).unwrap();
    std::os::unix::fs::symlink(&hop, scratch.0.join("home/.nika")).unwrap();
    let home = scratch.home();
    let refused = home.engine_places().expect_err("a dangling second link");
    assert!(
        home.said(&refused)
            .contains("itself a link whose target does not exist"),
        "{}",
        home.said(&refused)
    );
    assert!(!scratch.0.join("gone").exists(), "nothing was created");
}

/// A link at `~/.nika` that names its folder through a further link is refused, whether the
/// folder exists or not: its places, its guard folder and its records are not used, and nothing
/// is created. One written with `..` names its folder as written once folded, and is followed.
#[cfg(unix)]
#[test]
fn a_link_at_the_engine_folder_leading_through_a_further_link_is_refused() {
    let scratch = Scratch::new("chained-engine");
    let real = scratch.0.join("real/nika");
    std::fs::create_dir_all(&real).unwrap();
    std::fs::create_dir_all(scratch.0.join("data")).unwrap();
    std::os::unix::fs::symlink(scratch.0.join("real"), scratch.0.join("data/cfg")).unwrap();
    let named = scratch.0.join("data/cfg/nika");
    std::os::unix::fs::symlink(&named, scratch.0.join("home/.nika")).unwrap();
    let home = scratch.home();
    let chained = LedgerError::Io {
        path: scratch.0.join("home/.nika"),
        why: format!(
            "is a symbolic link to `{}`, which resolves through a further link to `{}`: the \
             engine follows the one link at `~/.nika` and none past it, so it must name `{}` \
             itself",
            named.display(),
            real.display(),
            real.display()
        ),
    };
    for _ in ["the folder exists", "it does not"] {
        assert_eq!(home.engine_places(), Err(chained.clone()));
        assert_eq!(home.open(&scratch.root()).map(|_| ()), Err(chained.clone()));
        assert_eq!(
            home.existing(&scratch.root()).map(|_| ()),
            Err(chained.clone())
        );
        let _ = std::fs::remove_dir_all(&real);
    }
    assert!(
        !real.exists(),
        "nothing was created where the link resolves"
    );
    assert_eq!(
        home.said(&chained),
        format!(
            "`~/.nika` is a symbolic link to `{}`, which resolves through a further link to \
             `{}`: the engine follows the one link at `~/.nika` and none past it, so it must \
             name `{}` itself",
            named.display(),
            real.display(),
            real.display()
        )
    );
    std::fs::remove_file(scratch.0.join("home/.nika")).unwrap();
    std::fs::create_dir_all(&real).unwrap();
    let dotted = scratch.0.join("home/../real/./nika");
    std::os::unix::fs::symlink(&dotted, scratch.0.join("home/.nika")).unwrap();
    assert_eq!(
        home.engine_places(),
        Ok(vec![scratch.0.join("home/.nika"), real.clone()])
    );
}

/// No symbolic link below `~/.nika` is followed: the folder is refused, named with what is wrong
/// with it, and nothing is created where the link points.
#[cfg(unix)]
#[test]
fn a_link_below_the_engine_folder_is_refused() {
    let scratch = Scratch::new("linked-guard");
    let elsewhere = scratch.0.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::create_dir_all(scratch.0.join("home/.nika")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, scratch.0.join("home/.nika/guard")).unwrap();
    let home = scratch.home();
    let linked = LedgerError::Io {
        path: scratch.0.join("home/.nika/guard"),
        why: "is a symbolic link, and the engine follows none below `~/.nika`".to_owned(),
    };
    assert_eq!(home.open(&scratch.root()).map(|_| ()), Err(linked.clone()));
    assert_eq!(
        home.existing(&scratch.root()).map(|_| ()),
        Err(linked.clone())
    );
    assert_eq!(
        home.said(&linked),
        "`~/.nika/guard` is a symbolic link, and the engine follows none below `~/.nika`"
    );
    assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
    assert_eq!(home.engine_places(), Ok(vec![scratch.0.join("home/.nika")]));
}

/// A folder on the way that is not one is named from the home, the deepest first reached: the
/// engine's folder, then its guard folder.
#[test]
fn a_folder_on_the_way_that_is_not_one_is_named() {
    let scratch = Scratch::new("not-a-folder");
    let home = scratch.home();
    std::fs::write(scratch.0.join("home/.nika"), "a file").unwrap();
    let refused = home.open(&scratch.root()).map(|_| ());
    let Err(error) = refused else {
        panic!("refused");
    };
    assert_eq!(home.said(&error), "`~/.nika` is not a folder");
    assert_eq!(
        error.to_string(),
        format!(
            "`{}` is not a folder",
            scratch.0.join("home/.nika").display()
        )
    );
    std::fs::remove_file(scratch.0.join("home/.nika")).unwrap();
    std::fs::create_dir_all(scratch.0.join("home/.nika")).unwrap();
    std::fs::write(scratch.0.join("home/.nika/guard"), "a file").unwrap();
    let Err(error) = home.existing(&scratch.root()).map(|_| ()) else {
        panic!("refused");
    };
    assert_eq!(home.said(&error), "`~/.nika/guard` is not a folder");
}

/// A held project file refuses while it is as held; other content lifts the hold and removes
/// it from the record.
#[test]
fn a_hold_refuses_until_the_file_holds_other_content() {
    let scratch = Scratch::new("hold");
    let home = scratch.home();
    let file = scratch.project_file("nika: held\n");
    let held = SealRecord::of(&file);
    record_hold(&home, &file, held.clone()).unwrap();
    let standing = || held_now(&home, &file, &SealRecord::of(&file));
    assert_eq!(standing(), Ok(Standing::AsHeld));
    // The same bytes saved again are still held.
    scratch.project_file("nika: held\n");
    assert_eq!(standing(), Ok(Standing::AsHeld));
    // A file that is gone is held by nothing, and keeps its hold for the same bytes.
    let folder = home.existing(&scratch.root()).unwrap().expect("the folder");
    std::fs::remove_file(&file).unwrap();
    assert_eq!(standing(), Ok(Standing::Free));
    let kept = BTreeMap::from([(nika_vocab::project::FILE_NAME.to_owned(), held)]);
    assert_eq!(folder.held().unwrap(), kept);
    scratch.project_file("nika: held\n");
    assert_eq!(standing(), Ok(Standing::AsHeld));
    scratch.project_file("nika: reviewed\n");
    assert_eq!(standing(), Ok(Standing::Free));
    assert_eq!(folder.held().unwrap(), BTreeMap::new(), "lifted");
}

/// The hold is the reduced seal, number of names included, and only a plain file of its own
/// lifts it: content written through another name of the file leaves it, and so does removing
/// that name while the content stays; one name holding other content lifts it.
#[cfg(unix)]
#[test]
fn a_hold_counts_the_names_of_the_file() {
    let scratch = Scratch::new("names");
    let home = scratch.home();
    let file = scratch.project_file("nika: linked\n");
    let other = scratch.0.join("other-name");
    std::fs::hard_link(&file, &other).unwrap();
    let held = SealRecord::of(&file);
    assert_eq!((held.kind, held.names), (SealKind::File, 2));
    record_hold(&home, &file, held).unwrap();
    let standing = || held_now(&home, &file, &SealRecord::of(&file));
    assert_eq!(standing(), Ok(Standing::AsHeld));
    std::fs::write(&other, "nika: through another name\n").unwrap();
    assert_eq!(standing(), Ok(Standing::NotPlain));
    std::fs::write(&other, "nika: linked\n").unwrap();
    std::fs::remove_file(&other).unwrap();
    assert_eq!(
        standing(),
        Ok(Standing::AsHeld),
        "one name, the held content"
    );
    scratch.project_file("nika: reviewed\n");
    assert_eq!(standing(), Ok(Standing::Free));
    let folder = home.existing(&scratch.root()).unwrap().expect("the folder");
    assert_eq!(folder.held().unwrap(), BTreeMap::new(), "lifted");
}

/// A held project file that is a symbolic link stays held while it is one, whatever the file it
/// names now holds; a plain file of its own with other content lifts the hold.
#[cfg(unix)]
#[test]
fn a_held_link_stays_held_until_it_is_a_plain_file() {
    let scratch = Scratch::new("held-link");
    let home = scratch.home();
    let data = scratch.0.join("data.yaml");
    std::fs::write(&data, "nika: data\n").unwrap();
    let file = scratch.root().join(nika_vocab::project::FILE_NAME);
    std::os::unix::fs::symlink(&data, &file).unwrap();
    let held = SealRecord::of(&file);
    assert_eq!(held.kind, SealKind::Link);
    record_hold(&home, &file, held.clone()).unwrap();
    let standing = || held_now(&home, &file, &SealRecord::of(&file));
    assert_eq!(standing(), Ok(Standing::AsHeld));
    std::fs::write(&data, "nika: changed elsewhere\n").unwrap();
    assert_eq!(standing(), Ok(Standing::NotPlain));
    let folder = home.existing(&scratch.root()).unwrap().expect("the folder");
    let kept = BTreeMap::from([(nika_vocab::project::FILE_NAME.to_owned(), held)]);
    assert_eq!(folder.held().unwrap(), kept, "the hold stays");
    std::fs::remove_file(&file).unwrap();
    scratch.project_file("nika: data\n");
    assert_eq!(
        standing(),
        Ok(Standing::AsHeld),
        "a plain copy of the held content"
    );
    scratch.project_file("nika: reviewed\n");
    assert_eq!(standing(), Ok(Standing::Free));
    assert_eq!(folder.held().unwrap(), BTreeMap::new(), "lifted");
}

/// The run's refusal names the held file from its root and says what lifts the hold: other
/// content, or, while the file is a symbolic link, a plain file of its own first.
#[cfg(unix)]
#[test]
fn a_held_file_refuses_the_run_saying_what_lifts_the_hold() {
    let scratch = Scratch::new("refusal");
    let home = scratch.home();
    let root = scratch.root();
    let data = scratch.0.join("data.yaml");
    std::fs::write(&data, "nika: data\n").unwrap();
    let file = root.join(nika_vocab::project::FILE_NAME);
    std::os::unix::fs::symlink(&data, &file).unwrap();
    record_hold(&home, &file, SealRecord::of(&file)).unwrap();
    let detail = || {
        let sealed = crate::guard::GuardedFiles::around(&[root.as_path()]).seal(&root);
        match held_refusal(&home, &sealed) {
            Some(crate::RuntimeError::GuardedFileChanged { detail }) => Some(detail),
            other => other.map(|error| format!("{error:?}")),
        }
    };
    let as_held = "`nika.yaml` is as it was when a run was refused because it changed: no run \
                   starts while it stays so · review it; once it holds other content, runs start \
                   again";
    assert_eq!(detail().as_deref(), Some(as_held));
    std::fs::write(&data, "nika: changed elsewhere\n").unwrap();
    let not_plain = "`nika.yaml` is held since a run was refused because it changed, and it is \
                     not a plain file of its own (one name, no symbolic link): no run starts \
                     until it is one · make it a plain file, review it, then run again";
    assert_eq!(detail().as_deref(), Some(not_plain));
    std::fs::remove_file(&file).unwrap();
    std::fs::write(&file, "nika: reviewed\n").unwrap();
    assert_eq!(detail(), None);
}

/// A hold record that does not read is replaced by the next hold.
#[test]
fn an_unreadable_hold_record_is_replaced() {
    let scratch = Scratch::new("replaced");
    let home = scratch.home();
    let file = scratch.project_file("nika: p\n");
    let folder = home.open(&scratch.root()).unwrap();
    std::fs::write(folder.path().join("held.json"), "{ not json").unwrap();
    assert!(matches!(
        held_now(&home, &file, &SealRecord::of(&file)),
        Err(LedgerError::Corrupt { .. })
    ));
    record_hold(&home, &file, SealRecord::of(&file)).unwrap();
    assert_eq!(
        held_now(&home, &file, &SealRecord::of(&file)),
        Ok(Standing::AsHeld)
    );
}

/// How a node moved, in the words a refusal says it with; the content is judged apart.
#[test]
fn a_node_change_is_named() {
    let at = |kind, names, target: Option<&str>| SealRecord {
        kind,
        size: 4,
        names,
        target: target.map(str::to_owned),
        blake3: None,
    };
    let file = at(SealKind::File, 1, None);
    let absent = SealRecord::bare(SealKind::Absent);
    let cases = [
        (&absent, &absent, None),
        (&absent, &file, Some("was created")),
        (&file, &absent, Some("was removed")),
        (
            &file,
            &at(SealKind::Link, 1, Some("a")),
            Some("was replaced"),
        ),
        (
            &at(SealKind::Link, 1, Some("a")),
            &at(SealKind::Link, 1, Some("b")),
            Some("was replaced"),
        ),
        (
            &file,
            &at(SealKind::File, 2, None),
            Some("gained a hard link"),
        ),
        (&at(SealKind::File, 2, None), &file, None),
    ];
    for (start, end, said) in cases {
        assert_eq!(start.node_change(end), said, "{start:?} → {end:?}");
    }
    let mut rewritten = file.clone();
    rewritten.size = 9;
    rewritten.blake3 = Some("other".to_owned());
    assert_eq!(
        file.node_change(&rewritten),
        None,
        "content is judged apart"
    );
}

/// The standing consent key is made once, owner-only, and read back unchanged by every later
/// call: a second `fresh` is never asked. A file that is not 64 hex digits is refused.
#[test]
fn the_standing_key_is_made_once_and_kept() {
    let scratch = Scratch::new("standing-key");
    let folder = scratch.home().open(&scratch.root()).unwrap();
    let first = folder.standing_key(|| [7_u8; 32]).unwrap();
    assert_eq!(first, [7_u8; 32]);
    let again = folder
        .standing_key(|| panic!("a key that exists is never made again"))
        .unwrap();
    assert_eq!(again, first);
    #[cfg(unix)]
    {
        assert_eq!(mode(&folder.path().join("standing.key")), 0o600);
        assert_eq!(mode(folder.path()), 0o700);
    }
    std::fs::write(folder.path().join("standing.key"), "not a key\n").unwrap();
    assert!(matches!(
        folder.standing_key(|| [1_u8; 32]),
        Err(LedgerError::Corrupt { .. })
    ));
}

/// The operator's copy of the standing consent records reads back as written, owner-only.
#[test]
fn the_standing_records_are_read_back_as_written() {
    let scratch = Scratch::new("standing-records");
    let folder = scratch.home().open(&scratch.root()).unwrap();
    assert_eq!(folder.standing::<Body>().unwrap(), None);
    let mut body = Body::default();
    body.servers.insert("record".to_owned(), "id".to_owned());
    let _lock = folder.lock().unwrap();
    folder.write_standing(&body).unwrap();
    assert_eq!(folder.standing::<Body>().unwrap(), Some(body));
    #[cfg(unix)]
    assert_eq!(mode(&folder.path().join("standing.json")), 0o600);
}

/// A guard folder or a key another user may read or write is refused: a key someone else could
/// know binds nothing.
#[cfg(unix)]
#[test]
fn a_shared_folder_or_key_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("standing-shared");
    let folder = scratch.home().open(&scratch.root()).unwrap();
    let chmod = |path: &Path, mode: u32| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    chmod(folder.path(), 0o755);
    let refused = folder.standing_key(|| [1_u8; 32]).unwrap_err();
    assert!(refused.to_string().contains("alone"), "{refused}");
    assert!(
        !folder.path().join("standing.key").exists(),
        "no key is made in it"
    );
    chmod(folder.path(), 0o700);
    assert_eq!(folder.standing_key(|| [2_u8; 32]).unwrap(), [2_u8; 32]);
    chmod(&folder.path().join("standing.key"), 0o644);
    assert!(matches!(
        folder.standing_key(|| [3_u8; 32]),
        Err(LedgerError::Io { .. })
    ));
    let mut names: Vec<String> = std::fs::read_dir(folder.path())
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(
        names,
        ["standing.key"],
        "the key alone, no spare left behind"
    );
}
