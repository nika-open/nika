// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A link on the way of a grant, as the jail reads it: a grant written relative to the project
//! names a place in the project, so a linked folder on its way leads the jail nowhere the grants
//! do not name themselves.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use nika_cap::{FileGrants, Lineage};
use nika_schema::types::{FsPermits, Permits};
use proptest::prelude::*;

use super::{boundary_under, landing_of, spec_of, spec_of_called};

static SEQ: AtomicU64 = AtomicU64::new(0);

/// `project/` with `box/`, `data/` and `out/`; `away/app/` beside it.
struct Disk(PathBuf);

impl Disk {
    fn new() -> Self {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!("nika-jail-link-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for folder in ["project/box", "project/data", "project/out", "away/app/sub"] {
            std::fs::create_dir_all(base.join(folder)).unwrap();
        }
        Self(std::fs::canonicalize(base).unwrap())
    }

    fn project(&self) -> PathBuf {
        self.0.join("project")
    }

    fn away(&self) -> PathBuf {
        self.0.join("away/app")
    }

    fn link(&self, at: &str, target: impl AsRef<Path>) {
        std::os::unix::fs::symlink(target, self.project().join(at)).unwrap();
    }
}

impl Drop for Disk {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn grants(read: &[&str], write: &[&str]) -> Permits {
    let owned = |list: &[&str]| list.iter().map(|glob| (*glob).to_owned()).collect();
    let mut permits = Permits::new();
    permits.fs = Some(FsPermits::new(owned(read), owned(write)));
    permits
}

#[test]
fn a_relative_grant_never_jails_a_program_out_of_the_project_through_a_linked_folder() {
    let disk = Disk::new();
    disk.link("box/app", disk.away());
    for grant in [
        "./box/app/config.json",
        "box/app/sub/**",
        "./box/app/new/deep/**",
    ] {
        for (read, write, access) in [
            (vec![grant], vec![], "read"),
            (vec![], vec![grant], "write"),
        ] {
            let refused = spec_of(&grants(&read, &write), &disk.project());
            let mismatch = refused.expect_err("the linked folder leads out of the project");
            assert_eq!(mismatch.access, access, "{grant}");
            assert!(
                Path::new(&mismatch.resolved).starts_with(disk.away()),
                "{grant}: {}",
                mismatch.resolved
            );
        }
    }
}

#[test]
fn a_linked_folder_inside_the_project_needs_a_grant_of_the_place_it_leads_to() {
    let disk = Disk::new();
    disk.link("box/current", "../data");
    let path = "./box/current/v.json";
    spec_of(&grants(&[path], &[]), &disk.project()).expect_err("`./data` is not granted");
    // Its place granted beside it, exactly or by a wider glob, the jail opens nothing more.
    for place in ["./data/v.json", "./data/**", "./**"] {
        let spec = spec_of(&grants(&[path, place], &[]), &disk.project());
        assert_eq!(spec.expect("granted").fs_read.len(), 2, "{place}");
    }
    // A write there needs a write grant there.
    spec_of(&grants(&["./data/**"], &[path]), &disk.project()).expect_err("reads grant no write");
}

#[test]
fn a_grant_with_no_link_below_the_project_is_unchanged() {
    let disk = Disk::new();
    std::os::unix::fs::symlink(disk.project(), disk.0.join("project-link")).unwrap();
    for root in [disk.project(), disk.0.join("project-link")] {
        let read = [
            "./data/v.json",
            "data/**",
            "./new/deep/*.csv",
            "../away/app/**",
        ];
        let spec = spec_of(&grants(&read, &["./out/**"]), &root).expect("no link below the root");
        assert_eq!(spec.fs_read.len(), read.len());
    }
}

#[test]
fn an_absolute_grant_keeps_its_linked_folders() {
    let disk = Disk::new();
    disk.link("box/app", disk.away());
    let through = disk
        .project()
        .join("box/app/config.json")
        .display()
        .to_string();
    let spec = spec_of(&grants(&[&through], &[]), &disk.project()).expect("written whole");
    assert_eq!(spec.fs_read, vec![through]);
}

/// macOS keeps `/tmp` as a link to `/private/tmp`: neither spelling is a changed identity.
#[cfg(target_os = "macos")]
#[test]
fn a_grant_on_the_system_temporary_folder_is_no_changed_identity() {
    let disk = Disk::new();
    for grant in ["/tmp/**", "/private/tmp/**", "/tmp/nika-jail-link/**"] {
        let spec = spec_of(&grants(&[grant], &[]), &disk.project()).expect(grant);
        assert_eq!(spec.fs_read, vec![grant.to_owned()]);
    }
}

/// The boundary of a child granted `own` and called by a file granted `parent`, and the jail of
/// its programs: the read grants it lists, or the refusal.
fn called(disk: &Disk, parent: &str, own: &str) -> (Vec<String>, Result<Vec<String>, String>) {
    let (own, parent) = (grants(&[own], &[]), grants(&[parent], &[]));
    let callers = vec![FileGrants::new("parent.nika", parent)];
    let met = boundary_under(&own, &callers, &disk.project(), None);
    let lineage = Lineage::new(FileGrants::new("child.nika", own), callers);
    let spec = spec_of_called(&met, &disk.project(), None, Some(&lineage));
    let held = met.fs.map(|fs| fs.read).unwrap_or_default();
    (
        held,
        spec.map(|spec| spec.fs_read)
            .map_err(|refused| refused.said),
    )
}

#[test]
fn a_child_holds_the_narrower_of_two_grants_whatever_their_spelling() {
    let disk = Disk::new();
    let whole = |rel: &str| disk.project().join(rel).display().to_string();
    let (folder, file) = (whole("data/**"), whole("data/v.json"));
    let some = whole("data/*.json");
    for (parent, own, kept) in [
        // Spelled alike, as before.
        ("./data/**", "./data/v.json", "./data/v.json"),
        ("./data/v.json", "./data/**", "./data/v.json"),
        ("data/**", "./**", "data/**"),
        // One spelled whole, the other from the project.
        (folder.as_str(), file.as_str(), file.as_str()),
        (folder.as_str(), "./data/v.json", "./data/v.json"),
        ("./data/**", file.as_str(), file.as_str()),
        (some.as_str(), "./data/v.json", "./data/v.json"),
        // The parent's is the narrower: kept as the child spells its own.
        (file.as_str(), "./data/**", "./data/v.json"),
        ("./data/v.json", folder.as_str(), file.as_str()),
    ] {
        let (held, jail) = called(&disk, parent, own);
        assert_eq!(held, vec![kept.to_owned()], "{parent} over {own}");
        assert_eq!(jail.expect("both grant it").len(), 1, "{parent} over {own}");
    }
    for (parent, own) in [("./out/**", "./data/v.json"), (folder.as_str(), "./out/x")] {
        let (held, jail) = called(&disk, parent, own);
        assert_eq!(held, Vec::<String>::new(), "{parent} over {own}");
        assert_eq!(jail, Ok(Vec::new()));
    }
}

#[test]
fn a_child_program_is_given_no_place_its_parent_does_not_grant() {
    let disk = Disk::new();
    disk.link("box/app", disk.away());
    let through = disk
        .project()
        .join("box/app/config.json")
        .display()
        .to_string();
    let secret = disk.away().join("config.json");
    for own in [through.as_str(), "./box/app/config.json"] {
        let (_, jail) = called(&disk, "./box/**", own);
        let said = jail.expect_err("the parent grants the project folder alone");
        assert!(said.contains("the link `./box/app`"), "{own}: {said}");
        let lacking = if own == through {
            "`parent.nika` does not grant that place in `permits.fs.read`"
        } else {
            "`child.nika` and `parent.nika` do not grant that place in `permits.fs.read`"
        };
        assert!(said.contains(lacking), "{own}: {said}");
        let entry = format!("add `\"{}\"` to `permits.fs.read`", secret.display());
        assert!(said.contains(&entry), "{own}: {said}");
    }
}

/// `/tmp` and `/private/tmp` are one folder on macOS, in a parent and in its child.
#[cfg(target_os = "macos")]
#[test]
fn a_parent_and_its_child_spell_the_system_temporary_folder_two_ways() {
    let disk = Disk::new();
    for (parent, own) in [
        ("/tmp/**", "/private/tmp/nika-jail-link/x"),
        ("/private/tmp/**", "/tmp/nika-jail-link/x"),
    ] {
        let (held, jail) = called(&disk, parent, own);
        assert_eq!(held, vec![own.to_owned()], "{parent} over {own}");
        assert_eq!(jail, Ok(vec![own.to_owned()]));
    }
}

/// The jail of a program of `child.nika`, called by `parent.nika`, each with its `(read, write)`.
fn jail_under(
    disk: &Disk,
    parent: (&[&str], &[&str]),
    own: (&[&str], &[&str]),
) -> Result<(Vec<String>, Vec<String>), String> {
    let (own, parent) = (grants(own.0, own.1), grants(parent.0, parent.1));
    let callers = vec![FileGrants::new("parent.nika", parent)];
    let met = boundary_under(&own, &callers, &disk.project(), None);
    let lineage = Lineage::new(FileGrants::new("child.nika", own), callers);
    spec_of_called(&met, &disk.project(), None, Some(&lineage))
        .map(|spec| (spec.fs_read, spec.fs_write))
        .map_err(|refused| refused.said)
}

/// A child has what both files grant, never what one of them does: a place its caller names
/// through a link is given to its program only where the child grants that place too. The entry
/// the refusal gives is enough: a program then writes to the place itself.
#[test]
fn a_child_program_is_given_no_place_its_own_file_does_not_grant() {
    let disk = Disk::new();
    disk.link("box/app", disk.away());
    let whole = |rel: &str| disk.project().join(rel).display().to_string();
    let (parent, own) = (whole("box/app/sub/**"), whole("**"));
    let place = disk.away().join("sub/**").display().to_string();
    for own in [own.as_str(), "./**"] {
        for (read, write) in [(true, false), (false, true)] {
            fn list<'a>(on: bool, glob: &'a [&'a str]) -> &'a [&'a str] {
                if on { glob } else { &[] }
            }
            let parent = [parent.as_str()];
            let under = |own: &[&str]| {
                jail_under(
                    &disk,
                    (list(read, &parent), list(write, &parent)),
                    (list(read, own), list(write, own)),
                )
            };
            let said = under(&[own]).expect_err("the child does not grant the place");
            assert!(
                said.contains("`child.nika` does not grant that place"),
                "{said}"
            );
            assert_eq!(added(&said), place, "{said}");
            let (reads, writes) = under(&[own, &place]).expect("both grant it");
            if write {
                assert_eq!(writes, vec![place.clone()]);
            } else {
                assert!(reads.contains(&place), "{reads:?}");
            }
        }
    }
}

/// A caller's write grant whose absolute words go through a link of the project is given to the
/// child by the place it names, where the child grants that place: no program writes through the
/// link.
#[test]
fn a_write_grant_a_caller_spells_through_a_link_is_given_by_its_place() {
    let disk = Disk::new();
    disk.link("box/current", "../data");
    let whole = |rel: &str| disk.project().join(rel).display().to_string();
    let parent = whole("box/current/new/**");
    for own in ["./**", whole("**").as_str()] {
        let jail = jail_under(&disk, (&[], &[&parent]), (&[], &[own]));
        assert_eq!(
            jail.expect("both grant it").1,
            vec![whole("data/new/**")],
            "{own}"
        );
    }
}

/// The first two quoted entries of a refusal that says to replace one by the other.
fn replaced(said: &str) -> (String, String) {
    let rest = said.split_once("replace `\"").expect("a replacement").1;
    let (old, rest) = rest.split_once("\"`").expect("the entry to replace");
    let rest = rest.split_once("by `\"").expect("what replaces it").1;
    let (new, _) = rest.split_once("\"`").expect("the entry that replaces it");
    (old.to_owned(), new.to_owned())
}

/// What a refusal adds where no entry shows the program the way it was given.
const GIVEN: &str = "give the program that path";

/// The entry a refusal says to add.
fn added(said: &str) -> String {
    let rest = said.split_once("add `\"").expect("an entry to add").1;
    let (entry, _) = rest.split_once("\"`").expect("the entry");
    entry.to_owned()
}

/// A program writes to the folder a grant names, never through a link on its way, on any system:
/// the refusal says which entry to replace and by what, and the entry it gives is accepted.
#[test]
fn a_write_grant_through_a_link_is_replaced_by_the_place_it_leads_to() {
    let disk = Disk::new();
    disk.link("build", disk.away());
    disk.link("current", "data");
    disk.link("box/app", disk.away());
    let away = |rel: &str| disk.away().join(rel).display().to_string();
    for (grant, place) in [
        ("./build/**", away("**")),
        ("./build/new/**", away("new/**")),
        ("./current/**", "./data/**".to_owned()),
        ("./box/app/sub/**", away("sub/**")),
        ("./box/app/sub", away("sub")),
    ] {
        let first = spec_of(&grants(&["./**"], &[grant]), &disk.project());
        let said = first.expect_err("a link on the way").said;
        assert_eq!(replaced(&said), (grant.to_owned(), place.clone()), "{said}");
        assert!(!said.contains("add `"), "{said}");
        // `./**` still shows the program the link it goes through; another entry does not.
        assert!(!said.contains(GIVEN), "{said}");
        let hidden = spec_of(&grants(&["./data/*.json"], &[grant]), &disk.project());
        let said = hidden.expect_err("a link on the way").said;
        assert!(said.ends_with(GIVEN), "{said}");
        let second = spec_of(&grants(&["./**"], &[&place]), &disk.project());
        assert_eq!(
            second.expect("the entry given").fs_write.len(),
            1,
            "{grant}"
        );
        // Added beside it, the entry would leave a grant the jail still refuses.
        spec_of(&grants(&["./**"], &[grant, &place]), &disk.project())
            .expect_err("the linked entry stays");
    }
}

/// A read of one file through a link of that very name is refused as the macOS profile refuses
/// it: the grant names the file itself. A linked folder on the way is read once its place is
/// granted beside it.
#[test]
fn an_exact_read_grant_names_the_file_and_never_a_link_to_it() {
    let disk = Disk::new();
    std::fs::write(disk.project().join("AGENTS.md"), "x").unwrap();
    disk.link("CLAUDE.md", "AGENTS.md");
    disk.link("box/current", "../data");
    for beside in [&[][..], &["./AGENTS.md"], &["./**"]] {
        let read = [&["./CLAUDE.md"], beside].concat();
        let said = spec_of(&grants(&read, &[]), &disk.project())
            .expect_err("a link of that name")
            .said;
        let (old, new) = replaced(&said);
        assert_eq!(
            (old.as_str(), new.as_str()),
            ("./CLAUDE.md", "./AGENTS.md"),
            "{said}"
        );
        assert_eq!(said.contains(GIVEN), beside != ["./**"], "{said}");
    }
    spec_of(&grants(&["./AGENTS.md"], &[]), &disk.project()).expect("the entry given");
    for grant in ["./box/current/**", "./box/current/v.json"] {
        let said = spec_of(&grants(&[grant], &[]), &disk.project())
            .expect_err("`./data` is not granted")
            .said;
        spec_of(&grants(&[grant, &added(&said)], &[]), &disk.project()).expect("the entry given");
    }
}

/// In a called workflow the refusal names the files that hold the entry and the ones that lack
/// the place, and the repair it gives is accepted in both.
#[test]
fn a_linked_write_grant_is_replaced_in_each_file_that_holds_it() {
    let disk = Disk::new();
    disk.link("build", disk.away());
    let place = disk.away().join("**").display().to_string();
    let both = jail_under(&disk, (&[], &["./build/**"]), (&[], &["./build/**"]));
    let said = both.expect_err("a link on the way");
    assert_eq!(
        replaced(&said),
        ("./build/**".to_owned(), place.clone()),
        "{said}"
    );
    assert!(
        said.contains("in `permits.fs.write` of `child.nika` and `parent.nika`"),
        "{said}"
    );
    // Each file is told the entry it holds, as it writes it.
    let whole = disk.project().join("CLAUDE.md").display().to_string();
    std::fs::write(disk.project().join("data/v.json"), "{}").unwrap();
    disk.link("CLAUDE.md", "data/v.json");
    let two = jail_under(&disk, (&[&whole], &[]), (&["./CLAUDE.md"], &[]));
    let said = two.expect_err("a link of that name");
    for (old, file) in [("./CLAUDE.md", "child.nika"), (&whole, "parent.nika")] {
        let step =
            format!("replace `\"{old}\"` by `\"./data/v.json\"` in `permits.fs.read` of `{file}`");
        assert!(said.contains(&step), "{said}");
    }
    let repaired = jail_under(&disk, (&[], &[&place]), (&[], &[&place]));
    assert_eq!(repaired.expect("repaired").1, vec![place.clone()]);
    // The caller holds the linked entry beside the place: the child's own grant is enough.
    let beside = jail_under(&disk, (&[], &["./build/**", &place]), (&[], &[&place]));
    assert_eq!(beside.expect("the place is granted by both").1, vec![place]);
}

/// An absolute grant is judged where it leads once the folders it names are made.
#[test]
fn an_absolute_grant_that_climbs_is_judged_where_it_leads() {
    let disk = Disk::new();
    disk.link("box/app", disk.away());
    let base = disk.project().display().to_string();
    for climbing in ["missing/../box/app/sub", "missing/../box/app/new/../sub"] {
        let grant = format!("{base}/{climbing}");
        let own = grants(&[&grant], &[]);
        let callers = vec![FileGrants::new("parent.nika", grants(&["./**"], &[]))];
        let lineage = Lineage::new(FileGrants::new("child.nika", own.clone()), callers);
        let refused = spec_of_called(&own, &disk.project(), None, Some(&lineage));
        let said = refused
            .expect_err("the parent grants the project alone")
            .said;
        assert!(
            said.contains("`parent.nika` does not grant that place"),
            "{said}"
        );
    }
}

/// No line is offered for a place no line opens, or that a line cannot name.
#[test]
fn a_program_is_offered_no_line_that_opens_nothing_or_too_much() {
    let disk = Disk::new();
    let home = disk.0.join("home");
    std::fs::create_dir_all(home.join(".nika/keys")).unwrap();
    std::fs::create_dir_all(disk.project().join(".nika/state/me")).unwrap();
    std::fs::create_dir_all(disk.project().join("**")).unwrap();
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    disk.link("box/state", "../.nika/state/me");
    disk.link("box/engine", home.join(".nika/keys"));
    disk.link("box/star", "../**");
    disk.link("box/keys", home.join(".ssh"));
    let home = home.display().to_string();
    for (grant, why) in [
        ("./box/state/**", "no line opens it"),
        ("./box/engine/**", "no line opens it"),
        ("./box/star/**", "no line can name it"),
        ("./box/keys/**", "look at the link first"),
    ] {
        for (read, write) in [(vec![grant], vec![]), (vec![], vec![grant])] {
            let refused =
                super::spec_of_with_home(&grants(&read, &write), &disk.project(), Some(&home));
            let said = refused.expect_err(grant).said;
            assert!(said.contains(why), "{grant}: {said}");
            assert!(
                !said.contains("add `") && !said.contains("replace `"),
                "{grant}: {said}"
            );
        }
    }
}

/// A link that leads nowhere yet is judged where it leads once the folder it names is made, in a
/// grant as in a path. A grant of the link itself opens nothing until then, and no folder is made
/// through it.
#[test]
fn a_grant_through_a_link_that_leads_nowhere_yet_is_judged_where_it_will_lead() {
    let disk = Disk::new();
    disk.link("box/app", disk.away());
    disk.link("box/l", "m/../app");
    let base = disk.project().display().to_string();
    let own_name = grants(&[], &["./box/l/**"]);
    let spec = spec_of(&own_name, &disk.project()).expect("nothing stands there to open");
    let made = super::make_write_folders(&disk.project(), &spec);
    let refused = made.refused.expect("a link is no folder to write in");
    assert_eq!(refused.found, "a symbolic link");
    assert!(made.made.is_empty(), "{:?}", made.made);
    std::fs::create_dir(disk.project().join("box/m")).unwrap();
    let now = spec_of(&own_name, &disk.project()).expect_err("it leads out of the project");
    assert!(
        Path::new(&now.resolved).starts_with(disk.away()),
        "{}",
        now.resolved
    );
    std::fs::remove_dir(disk.project().join("box/m")).unwrap();
    for grant in [
        "./box/l/sub/**".to_owned(),
        "./box/m/../l/sub/**".to_owned(),
        format!("{base}/box/m/../l/sub/**"),
    ] {
        for (read, write) in [(vec![&*grant], vec![]), (vec![], vec![&*grant])] {
            // Neither the run's own file nor its caller grants the place out of the project.
            let own = grants(&read, &write);
            let parent = grants(&["./**"], &["./**"]);
            let lineage = Lineage::new(
                FileGrants::new("child.nika", own.clone()),
                vec![FileGrants::new("parent.nika", parent)],
            );
            let refused = spec_of_called(&own, &disk.project(), None, Some(&lineage));
            let refused = refused.expect_err("the place is out of the project");
            assert!(
                Path::new(&refused.resolved).starts_with(disk.away()),
                "{grant}: {}",
                refused.resolved
            );
        }
    }
    // Its place granted beside it, a program reads there and nowhere more.
    let place = format!("{}/**", disk.away().display());
    spec_of(&grants(&["./box/l/**", &place], &[]), &disk.project()).expect("granted");
}

/// A grant whose links turn in a circle names no place: the program is refused, it hears why, and
/// no line is offered for that grant, whatever is granted beside it.
#[test]
fn a_program_hears_that_a_grant_leads_nowhere_anyone_can_say() {
    let disk = Disk::new();
    disk.link("box/a", "b");
    disk.link("box/b", "a");
    for grant in ["./box/a", "./box/a/**", "./box/b/sub/x.txt"] {
        for (read, write, access) in [
            (vec![grant], vec![], "read"),
            (vec![grant, "./**"], vec![], "read"),
            (vec![], vec![grant, "./**"], "write"),
        ] {
            let refused = spec_of(&grants(&read, &write), &disk.project());
            let refused = refused.expect_err("nothing says where it leads");
            assert_eq!(refused.said, nika_cap::undecided_path(grant));
            assert_eq!(refused.access, access, "{grant}");
        }
    }
}

/// A program with several grants that lead elsewhere hears them all at once: every entry it is
/// offered, taken together, is what makes it start.
#[test]
fn every_grant_a_program_cannot_use_is_said_at_once() {
    let disk = Disk::new();
    for folder in ["dist", "logs"] {
        std::fs::create_dir_all(disk.project().join(folder)).unwrap();
    }
    disk.link("build", "dist");
    disk.link("current", "logs");
    let read = ["./build/**", "./current/**", "./data/**"];
    let refused = spec_of(&grants(&read, &["./build/**"]), &disk.project());
    let said = refused.expect_err("three grants lead elsewhere").said;
    for (link, place) in [("./build", "./dist"), ("./current", "./logs")] {
        assert!(said.contains(&format!("the link `{link}`")), "{said}");
        let entry = format!("add `\"{place}/**\"` to `permits.fs.read`");
        assert!(said.contains(&entry), "{said}");
    }
    assert_eq!(
        replaced(&said),
        ("./build/**".to_owned(), "./dist/**".to_owned()),
        "{said}"
    );
    assert!(!said.contains("`./data/**`"), "a grant that holds: {said}");
    let repaired = grants(
        &[
            "./build/**",
            "./current/**",
            "./data/**",
            "./dist/**",
            "./logs/**",
        ],
        &["./dist/**"],
    );
    spec_of(&repaired, &disk.project()).expect("one round is enough");
}

/// A link that stands at the root of the disk is said as any other.
#[cfg(target_os = "linux")]
#[test]
fn a_grant_through_a_link_at_the_root_of_the_disk_is_offered_its_place() {
    let leads = std::fs::canonicalize("/lib").unwrap_or_default();
    if leads.as_os_str().is_empty() || leads == Path::new("/lib") {
        return; // no link there on this system
    }
    let disk = Disk::new();
    let refused = spec_of(&grants(&["/lib/**"], &[]), &disk.project());
    let said = refused.expect_err("`/lib` is a link").said;
    let place = format!("{}/**", leads.display());
    assert!(said.contains("the link `/lib`"), "{said}");
    assert_eq!(added(&said), place, "{said}");
    spec_of(&grants(&["/lib/**", &place], &[]), &disk.project()).expect("one round is enough");
}

/// Up to three steps, then `last`: a name, a name and back, or up.
fn way(last: &'static [&'static str]) -> impl Strategy<Value = String> {
    let steps = &["a/..", "l/..", "m/..", "n/..", "a", "l", "m", "n", ".."][..];
    let steps = prop::collection::vec(prop::sample::select(steps), 0..4);
    (steps, prop::sample::select(last)).prop_map(|(mut steps, last)| {
        steps.push(last);
        steps.join("/")
    })
}

/// What stands at one place of a random tree: nothing, a folder (`None`), or a link and its words.
fn stands() -> impl Strategy<Value = Option<Option<String>>> {
    prop_oneof![
        2 => Just(None),
        2 => Just(Some(None)),
        4 => way(&["a", "l", "m", "n", ".."]).prop_map(|words| Some(Some(words))),
    ]
}

/// Every folder below `at`, no link followed.
fn folders(at: &Path) -> Vec<PathBuf> {
    let mut all = Vec::new();
    for entry in std::fs::read_dir(at).unwrap().map(Result::unwrap) {
        if entry.file_type().unwrap().is_dir() {
            all.extend(folders(&entry.path()));
            all.push(entry.path());
        }
    }
    all
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 3000, failure_persistence: None, ..ProptestConfig::default()
    })]

    /// On a random tree of links, folders and folders nobody made, a path lands where the one
    /// function says, once the system made the folders it lacks; and the system makes no folder
    /// the function does not name. A path it cannot decide is one the system does not open.
    #[test]
    fn a_path_lands_where_the_one_function_says(
        tree in (stands(), stands(), stands(), stands(), stands()),
        folder in way(&["a", "l", "m", "n"]),
    ) {
        let disk = Disk::new();
        let tree = [("a", tree.0), ("m", tree.1), ("a/l", tree.2), ("a/m", tree.3), ("l", tree.4)];
        for (at, stands) in tree {
            let whole = disk.project().join(at);
            let folder = whole.parent().unwrap();
            if std::fs::canonicalize(folder).ok().as_deref() != Some(folder) {
                continue; // its folder is a link, or nothing
            }
            match stands {
                Some(Some(words)) => disk.link(at, words),
                Some(None) => std::fs::create_dir(whole).unwrap(),
                None => {}
            }
        }
        let folder = disk.project().join(folder);
        let Some(landing) = landing_of(&folder.join("made.txt")) else {
            prop_assert!(std::fs::create_dir_all(&folder).is_err(), "{}", folder.display());
            return Ok(());
        };
        let touched = || std::iter::once(&landing.place).chain(&landing.left);
        if touched().any(|place| !place.starts_with(&disk.0)) {
            return Ok(()); // out of the folder this test owns
        }
        let before = folders(&disk.0);
        let made = std::fs::create_dir_all(&folder);
        for new in folders(&disk.0).iter().filter(|new| !before.contains(new)) {
            prop_assert!(
                touched().any(|place| place.starts_with(new)),
                "{} makes {}, not said by {landing:?}", folder.display(), new.display()
            );
        }
        if made.is_ok() {
            let real = std::fs::canonicalize(&folder).unwrap().join("made.txt");
            prop_assert_eq!(&real, &landing.place, "{}", folder.display());
        }
    }
}
