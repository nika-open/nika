// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use super::*;

/// `project/` and `away/app/secret.txt` beside it.
struct Disk {
    _dir: tempfile::TempDir,
    base: PathBuf,
}

impl Disk {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(dir.path()).unwrap();
        for folder in ["project/box", "project/data", "away/app"] {
            std::fs::create_dir_all(base.join(folder)).unwrap();
        }
        std::fs::write(base.join("project/data/v.txt"), "inside").unwrap();
        std::fs::write(base.join("away/app/secret.txt"), "out").unwrap();
        Self { _dir: dir, base }
    }

    fn link(&self, at: &str, leads: &str) {
        std::os::unix::fs::symlink(self.base.join(leads), self.base.join(at)).unwrap();
    }

    fn text(&self, place: &str) -> String {
        self.base.join(place).display().to_string()
    }

    /// The `(task, advice)` of each hint on `root.nika`, the first of `files`.
    fn hints(&self, files: &[(&str, String)]) -> Vec<(String, String)> {
        let texts: BTreeMap<&str, &String> =
            files.iter().map(|(name, text)| (*name, text)).collect();
        let (file, mode) = (nika_schema::FileId::new(0), nika_schema::ParseMode::Strict);
        let wf = nika_schema::parse(texts["root.nika"], file, mode).unwrap();
        let mut read = |path: &str| {
            let text = texts.get(path).ok_or_else(|| format!("no file `{path}`"))?;
            Ok((*text).clone())
        };
        let root = self.base.join("project");
        let found = places_under(&wf, "root.nika", (&root, None), &mut read);
        (found.hints.into_iter())
            .map(|hint| {
                assert_eq!(hint.kind, "permits");
                (hint.task, hint.advice)
            })
            .collect()
    }
}

fn reader(globs: &[&str], path: &str) -> String {
    format!(
        "nika: one\npermits:\n  tools: [\"nika:read\"]\n  fs: {{ read: {globs:?} }}\ntasks:\n  \
         get:\n    invoke: {{ tool: \"nika:read\", args: {{ path: \"{path}\" }} }}\n"
    )
}

fn caller(globs: &[&str]) -> String {
    format!(
        "nika: root\npermits:\n  tools: [\"nika:read\"]\n  fs: {{ read: {globs:?} }}\ntasks:\n  \
         call:\n    invoke: {{ workflow: \"./child.nika\" }}\n"
    )
}

#[test]
fn a_link_on_a_granted_path_is_said_before_the_run() {
    let disk = Disk::new();
    let one = |globs: &[&str], path: &str| disk.hints(&[("root.nika", reader(globs, path))]);
    let path = "./box/app/secret.txt";
    assert_eq!(one(&["./box/**"], path), vec![], "no link yet");
    disk.link("project/box/app", "away/app");
    let secret = disk.text("away/app/secret.txt");
    assert_eq!(
        one(&["./box/**"], path),
        vec![(
            "get".to_owned(),
            format!(
                "a run started here refuses this (NIKA-SEC-004): `{path}` goes through the link \
                 `./box/app`, which leads to `{}` · `root.nika` does not grant that place in \
                 `permits.fs.read` · a link of the project chose that place, outside the \
                 project: look at it first · to allow it, add `\"{secret}\"` to \
                 `permits.fs.read` in `root.nika`",
                disk.text("away/app")
            )
        )]
    );
    assert_eq!(
        one(&["./box/**", &secret], path),
        vec![],
        "the entry it names"
    );
    // What the names alone refuse is the check's own finding.
    assert_eq!(one(&["./data/**"], path), vec![]);
}

/// A folder walk is judged file by file at run: a grant that holds a part of it says nothing here,
/// and one that holds none of the place the folder leads to is said.
#[test]
fn a_folder_walk_is_said_only_where_no_grant_holds_a_part_of_it() {
    let disk = Disk::new();
    disk.link("project/box/app", "away/app");
    let walk = |globs: &[&str], folder: &str| {
        let text = format!(
            "nika: one\npermits:\n  tools: [\"nika:glob\"]\n  fs: {{ read: {globs:?} \
             }}\ntasks:\n  list:\n    invoke: {{ tool: \"nika:glob\", args: {{ pattern: \
             \"{folder}/*.txt\" }} }}\n"
        );
        disk.hints(&[("root.nika", text)])
    };
    assert_eq!(walk(&["./data", "./data/*.txt"], "./data"), vec![]);
    let hints = walk(&["./box/**"], "./box/app");
    assert_eq!(hints.len(), 1, "{hints:?}");
    assert!(
        hints[0].1.contains("goes through the link `./box/app`"),
        "{hints:?}"
    );
    let away = disk.text("away/app/*.txt");
    assert_eq!(walk(&["./box/**", &away], "./box/app"), vec![]);
}

#[test]
fn a_child_is_judged_by_the_files_above_it_on_this_disk() {
    let disk = Disk::new();
    let folder = format!("{}/**", disk.text("project/data"));
    let elsewhere = format!("{}/**", disk.text("away"));
    let run = |parent: &str| {
        disk.hints(&[
            ("root.nika", caller(&[parent])),
            ("child.nika", reader(&["./data/v.txt"], "./data/v.txt")),
        ])
    };
    assert_eq!(run(&folder), vec![], "one folder, two spellings");
    let hints = run(&elsewhere);
    assert_eq!(hints.len(), 1, "{hints:?}");
    let (task, advice) = &hints[0];
    assert_eq!(task, "call", "the hint stands where the checked file calls");
    assert!(
        advice.contains("`root.nika` does not grant `./data/v.txt` in `permits.fs.read`"),
        "{advice}"
    );
}

#[test]
fn a_write_over_a_link_and_a_programs_jail_are_said_too() {
    let disk = Disk::new();
    disk.link("project/box/out.json", "project/data/v.txt");
    disk.link("project/cache", "away/app");
    let write = |globs: &[&str]| {
        format!(
            "nika: one\npermits:\n  tools: [\"nika:write\"]\n  fs: {{ write: {globs:?} \
             }}\ntasks:\n  put:\n    invoke:\n      tool: \"nika:write\"\n      args: {{ path: \
             \"./box/out.json\", content: x }}\n"
        )
    };
    let hints = disk.hints(&[("root.nika", write(&["./box/**", "./data/**"]))]);
    assert_eq!(hints, vec![], "the link and what it leads to are granted");
    let hints = disk.hints(&[("root.nika", write(&["./box/out.json", "./data/**"]))]);
    assert_eq!(
        hints,
        vec![],
        "the link by its own name, and what it leads to"
    );
    let exec = "nika: one\npermits:\n  exec: [\"cat\"]\n  fs: { read: [\"./cache/**\"] }\ntasks:\n  \
                show:\n    exec: { command: [\"cat\", \"./cache/secret.txt\"] }\n";
    let hints = disk.hints(&[("root.nika", exec.to_owned())]);
    assert_eq!(hints.len(), 1, "{hints:?}");
    assert_eq!(hints[0].0, "show");
    assert!(
        hints[0].1.contains("no program starts · `./cache/**`")
            && hints[0]
                .1
                .contains(&format!("\"{}/**\"", disk.text("away/app"))),
        "{hints:?}"
    );
}

/// A name with a `..` after a link is followed as the run follows it, folders not made yet
/// included.
#[test]
fn a_path_that_climbs_is_said_where_the_run_opens_it() {
    let disk = Disk::new();
    disk.link("project/box/app", "away/app");
    std::fs::write(disk.base.join("away/up.txt"), "out").unwrap();
    for (path, place) in [
        ("./box/app/../up.txt", "away/up.txt"),
        ("./missing/../box/app/secret.txt", "away/app/secret.txt"),
        ("./missing/../box/app/../up.txt", "away/up.txt"),
    ] {
        let hints = disk.hints(&[("root.nika", reader(&["./**"], path))]);
        assert_eq!(hints.len(), 1, "{path}: {hints:?}");
        let entry = format!("add `\"{}\"` to `permits.fs.read`", disk.text(place));
        assert!(
            hints[0].1.contains("the link `./box/app`") && hints[0].1.contains(&entry),
            "{hints:?}"
        );
        // The entry it gives is the one the run accepts.
        let hints = disk.hints(&[("root.nika", reader(&["./**", &disk.text(place)], path))]);
        assert_eq!(hints, vec![], "{path}");
    }
}

/// The hint on a program's write grant says what to replace and by what, and says nothing once
/// it is replaced.
#[test]
fn a_linked_write_grant_of_a_program_is_said_with_what_replaces_it() {
    let disk = Disk::new();
    disk.link("project/build", "away/app");
    let place = format!("{}/**", disk.text("away/app"));
    let runs = |write: &str| {
        let text = format!(
            "nika: one\npermits:\n  exec: [\"touch\"]\n  fs: {{ read: [\"./**\"], write: \
             [{write:?}] }}\ntasks:\n  make:\n    exec: {{ command: [\"touch\", \"x\"] }}\n"
        );
        disk.hints(&[("root.nika", text)])
    };
    let hints = runs("./build/**");
    assert_eq!(hints.len(), 1, "{hints:?}");
    let says = format!("replace `\"./build/**\"` by `\"{place}\"` in `permits.fs.write`");
    assert!(hints[0].1.contains(&says), "{hints:?}");
    assert_eq!(runs(&place), vec![]);
}

/// A run judges the image a seat is shown by the names of the grants, so a caller that names its
/// place another way is said before the run. A program or a file tool opens the same file.
#[test]
fn an_image_for_a_seat_is_said_where_a_caller_names_it_another_way() {
    let disk = Disk::new();
    let child = "nika: one\npermits:\n  tools: [\"nika:read\"]\n  fs: { read: [\"./data/v*\"] }\n\
                 tasks:\n  see:\n    agent: { prompt: look, vision: [{ source: file, path: \
                 ./data/v.txt }], max_turns: 1 }\n";
    let under = |grant: &str, child: &str| {
        disk.hints(&[
            ("root.nika", caller(&[grant])),
            ("child.nika", child.to_owned()),
        ])
    };
    let other = disk.text("project/data/*.txt");
    let hints = under(&other, child);
    assert_eq!(hints.len(), 1, "{hints:?}");
    let (task, advice) = &hints[0];
    assert_eq!(task, "call");
    assert!(
        advice.contains("`./data/v.txt`")
            && advice.contains("`root.nika`")
            && advice.contains("as the task writes the path"),
        "{advice}"
    );
    assert_eq!(
        under("./data/v.txt", child),
        vec![],
        "the grant it asks for"
    );
    let whole = disk.text("project/data/v*");
    assert_eq!(under(&whole, child), vec![], "one grant holds the other");
    let tool = reader(&["./data/v*"], "./data/v.txt");
    assert_eq!(under(&other, &tool), vec![], "a file tool");
}

/// A link that leads nowhere yet is said where it leads once a tool has made its folders, as the
/// run judges it, the folders it makes on the way included.
#[test]
fn a_write_is_said_where_a_link_will_lead_once_its_folders_are_made() {
    let disk = Disk::new();
    disk.link("project/box/app", "away/app");
    std::os::unix::fs::symlink("m/../app", disk.base.join("project/box/l")).unwrap();
    let write = |globs: &[&str], path: &str| {
        let text = format!(
            "nika: one\npermits:\n  tools: [\"nika:write\"]\n  fs: {{ write: {globs:?} \
             }}\ntasks:\n  put:\n    invoke:\n      tool: \"nika:write\"\n      args: {{ path: \
             \"{path}\", content: x }}\n"
        );
        disk.hints(&[("root.nika", text)])
    };
    let away = disk.text("away/app/new.txt");
    for path in ["./box/m/../l/new.txt", "./box/l/new.txt"] {
        let hints = write(&["./**"], path);
        assert_eq!(hints.len(), 1, "{path}: {hints:?}");
        let entry = format!("add `\"{away}\"` to `permits.fs.write`");
        assert!(hints[0].1.contains(&entry), "{hints:?}");
        assert_eq!(write(&["./**", &away], path), vec![], "{path}");
    }
    // Out and back: the file is granted, a folder made on its way is not.
    let hints = write(&["./**"], "./box/app/new/../../../project/data/new.txt");
    assert_eq!(hints.len(), 1, "{hints:?}");
    assert!(hints[0].1.contains(&disk.text("away/app/new")), "{hints:?}");
}

/// The own state folder is a real folder: where a link stands in its place, the hint says so and
/// names the folder it leads to, and gives no line, for none opens it.
#[test]
fn a_linked_state_folder_is_said_and_no_line_is_given_for_it() {
    let disk = Disk::new();
    std::fs::create_dir_all(disk.base.join("project/.nika/state")).unwrap();
    disk.link("project/.nika/state/one", "away/app");
    let away = disk.text("away/app/**");
    for grants in [
        vec!["./.nika/state/one/**"],
        vec!["./.nika/state/one/**", &away],
    ] {
        let hints = disk.hints(&[("root.nika", reader(&grants, "./.nika/state/one/secret.txt"))]);
        assert_eq!(hints.len(), 1, "{hints:?}");
        let said = &hints[0].1;
        assert!(
            said.contains("the link `./.nika/state/one`") && said.contains(&disk.text("away/app")),
            "{said}"
        );
        assert!(said.contains("real folder"), "{said}");
        assert!(!said.contains("add `"), "no line opens it: {said}");
    }
}

/// A program with several linked grants is told them in one hint.
#[test]
fn a_programs_linked_grants_are_said_together() {
    let disk = Disk::new();
    disk.link("project/build", "project/data");
    disk.link("project/cache", "away/app");
    let exec = |read: &[&str]| {
        let text = format!(
            "nika: one\npermits:\n  exec: [\"cat\"]\n  fs: {{ read: {read:?} }}\ntasks:\n  \
             show:\n    exec: {{ command: [\"cat\", \"./cache/secret.txt\"] }}\n"
        );
        disk.hints(&[("root.nika", text)])
    };
    let hints = exec(&["./build/**", "./cache/**"]);
    assert_eq!(hints.len(), 1, "{hints:?}");
    let away = disk.text("away/app/**");
    for entry in ["./data/**", &away] {
        let step = format!("add `\"{entry}\"` to `permits.fs.read`");
        assert!(hints[0].1.contains(&step), "{hints:?}");
    }
    let all = ["./build/**", "./cache/**", "./data/**", &away];
    assert_eq!(exec(&all), vec![], "one round is enough");
}

/// The line given for a walk is the one a run accepts: the folder and all it holds.
#[test]
fn a_walk_of_a_linked_folder_is_given_the_whole_folder() {
    let disk = Disk::new();
    disk.link("project/box/app", "away/app");
    let walk = |globs: &[&str]| {
        let text = format!(
            "nika: one\npermits:\n  tools: [\"nika:glob\"]\n  fs: {{ read: {globs:?} \
             }}\ntasks:\n  list:\n    invoke: {{ tool: \"nika:glob\", args: {{ pattern: \
             \"./box/app/*.txt\" }} }}\n"
        );
        disk.hints(&[("root.nika", text)])
    };
    let hints = walk(&["./box/**"]);
    let away = disk.text("away/app/**");
    assert_eq!(hints.len(), 1, "{hints:?}");
    assert!(
        hints[0].1.contains(&format!("add `\"{away}\"`")),
        "{hints:?}"
    );
    assert_eq!(walk(&["./box/**", &away]), vec![]);
}

/// No line is given for the engine's own folder, which no grant opens.
#[test]
fn no_line_is_given_for_the_engines_own_folder() {
    let disk = Disk::new();
    let home = disk.base.join("home");
    std::fs::create_dir_all(home.join(".nika")).unwrap();
    std::fs::write(home.join(".nika/keys.json"), "{}").unwrap();
    disk.link("project/box/engine", "home/.nika");
    let own = Lineage::new(
        FileGrants::new("root.nika", permits_of(&["./**"])),
        Vec::new(),
    );
    let asked = ("./box/engine/keys.json", false);
    let root = disk.base.join("project");
    let said = refused_place(&own, asked, &root, home.to_str()).unwrap();
    assert!(
        said.contains("no line opens it") && !said.contains("add `"),
        "{said}"
    );
}

fn permits_of(read: &[&str]) -> nika_schema::types::Permits {
    let mut permits = nika_schema::types::Permits::new();
    let read = read.iter().map(|glob| (*glob).to_owned()).collect();
    permits.fs = Some(nika_schema::types::FsPermits::new(read, Vec::new()));
    permits
}
