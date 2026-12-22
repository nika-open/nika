// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A check that reads the disk never asks to remove an entry it asked to add: the entry of the
//! place a link leads to is in use, although no path of the body spells it.

#![cfg(unix)]

use std::path::{Path, PathBuf};

use super::{AuditOptions, audit_source};

struct Disk {
    _dir: tempfile::TempDir,
    base: PathBuf,
}

impl Disk {
    /// `project/box/app` leads to `away/app`, which holds `secret.txt`.
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("dir");
        let base = std::fs::canonicalize(dir.path()).expect("canonical");
        for folder in ["project/box", "project/data", "away/app"] {
            std::fs::create_dir_all(base.join(folder)).expect("folders");
        }
        std::fs::write(base.join("away/app/secret.txt"), "out").expect("file");
        std::os::unix::fs::symlink(base.join("away/app"), base.join("project/box/app"))
            .expect("link");
        Self { _dir: dir, base }
    }

    fn text(&self, place: &str) -> String {
        self.base.join(place).display().to_string()
    }

    /// The advice of a check of `files[0]` on its grants: `(what a run refuses, what to remove or
    /// to narrow)`.
    fn advice(&self, files: &[(&str, String)]) -> (Vec<String>, Vec<String>) {
        let project = self.base.join("project");
        for (name, text) in files {
            std::fs::write(project.join(name), text).expect("workflow");
        }
        let mut read = |path: &str| {
            std::fs::read_to_string(project.join(path)).map_err(|error| error.to_string())
        };
        let audit = audit_source(
            &files[0].1,
            files[0].0,
            Some(&mut read),
            None,
            AuditOptions::default().with_project_root(Path::new(&project)),
        )
        .expect("parses");
        let refused = (audit.report.hints.iter())
            .filter(|hint| hint.advice.starts_with("a run started here refuses this"))
            .map(|hint| hint.advice.clone())
            .collect();
        let removed = (audit.verdict.drift.iter())
            .filter(|line| line.contains("permits.fs"))
            .chain((audit.report.hints.iter()).map(|hint| &hint.advice))
            .filter(|line| line.contains("remove the entry") || line.contains("tightest boundary"))
            .cloned()
            .collect();
        (refused, removed)
    }
}

fn reader(globs: &[&str], path: &str) -> String {
    format!(
        "nika: one\npermits:\n  tools: [\"nika:read\"]\n  fs: {{ read: {globs:?} }}\ntasks:\n  \
         get:\n    invoke: {{ tool: \"nika:read\", args: {{ path: \"{path}\" }} }}\n"
    )
}

/// The entry a hint says to add.
fn added(advice: &str) -> String {
    let rest = advice.split_once("add `\"").expect("an entry to add").1;
    rest.split_once("\"`").expect("the entry").0.to_owned()
}

#[test]
fn the_entry_a_check_asked_for_is_never_asked_away() {
    let disk = Disk::new();
    let path = "./box/app/secret.txt";
    let one = |globs: &[&str]| disk.advice(&[("root.nika", reader(globs, path))]);
    let (refused, removed) = one(&["./box/**"]);
    assert_eq!((refused.len(), removed), (1, vec![]), "{refused:?}");
    let entry = added(&refused[0]);
    assert_eq!(entry, disk.text("away/app/secret.txt"));
    assert_eq!(one(&["./box/**", &entry]), (vec![], vec![]));
    // The whole folder it leads to is in use as well.
    let folder = format!("{}/**", disk.text("away/app"));
    assert_eq!(one(&["./box/**", &folder]), (vec![], vec![]));
    // An entry nothing reaches is still said, one that spells a place already reached included.
    let unused = |entry: &str| {
        vec![format!(
            "`permits.fs.read` entry `{entry}` matches no path the body reads — remove the entry"
        )]
    };
    assert_eq!(
        one(&["./box/**", &entry, "./data/**"]),
        (vec![], unused("./data/**"))
    );
    let whole = disk.text("project/data/v.json");
    let plain = [("root.nika", reader(&["./data/**", &whole], "./data/v.json"))];
    let (refused, removed) = disk.advice(&plain);
    assert_eq!((refused, removed.len()), (vec![], 2), "{removed:?}");
    assert_eq!(removed[..1], unused(&whole));
    assert!(
        removed[1].contains("`read: [\"data/v.json\"]`"),
        "{removed:?}"
    );
}

#[test]
fn a_caller_keeps_the_entry_its_child_needs() {
    let disk = Disk::new();
    let entry = disk.text("away/app/secret.txt");
    let caller = |globs: &[&str]| {
        format!(
            "nika: root\npermits:\n  tools: [\"nika:read\"]\n  fs: {{ read: {globs:?} }}\ntasks:\n  \
             call:\n    invoke: {{ workflow: \"./child.nika\" }}\n"
        )
    };
    let child = reader(&["./box/**", &entry], "./box/app/secret.txt");
    let under = |globs: &[&str]| {
        disk.advice(&[("root.nika", caller(globs)), ("child.nika", child.clone())])
    };
    let (refused, _) = under(&["./box/**"]);
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert_eq!(added(&refused[0]), entry);
    assert_eq!(under(&["./box/**", &entry]), (vec![], vec![]));
    // One folder, spelled two ways by the two files.
    let folder = format!("{}/**", disk.text("project/data"));
    let files = [
        ("root.nika", caller(&[&folder])),
        ("child.nika", reader(&["./data/v.json"], "./data/v.json")),
    ];
    assert_eq!(disk.advice(&files), (vec![], vec![]));
}
