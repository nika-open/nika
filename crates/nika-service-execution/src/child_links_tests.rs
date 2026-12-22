// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A child workflow reaches a file only where every file above it grants the place the path leads
//! to, a link on the way followed; and what both grant is reached, whatever each one's spelling.

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use nika_event::Event;
use nika_fs::OwnedDir;
use nika_runtime::{EventSink, RunSeams};
use serde_json::Value;

use super::{ServiceExecutionDriver, child_run_parts};

/// `project/` with the workflows, `box/` and `data/v.txt`; `away/app/secret.txt` beside it.
struct Disk {
    _dir: tempfile::TempDir,
    base: PathBuf,
}

/// The run's events, which these tests do not read.
struct Dropped;

impl EventSink for Dropped {
    fn emit(&mut self, _event: Event) {}
}

/// What a run of `root.nika` came to: its `text` output, or its first failure.
type Came = Result<Option<Value>, (String, String)>;

impl Disk {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(dir.path()).unwrap();
        for folder in ["project/box", "project/data", "project/out", "away/app"] {
            std::fs::create_dir_all(base.join(folder)).unwrap();
        }
        std::fs::write(base.join("project/data/v.txt"), "inside").unwrap();
        std::fs::write(base.join("away/app/secret.txt"), "SECRET-OUT").unwrap();
        Self { _dir: dir, base }
    }

    fn at(&self, rel: &str) -> PathBuf {
        self.base.join(rel)
    }

    fn text(&self, rel: &str) -> String {
        self.at(rel).display().to_string()
    }

    fn link(&self, at: &str, target: impl AsRef<Path>) {
        std::os::unix::fs::symlink(target, self.at(at)).unwrap();
    }

    /// Run `root.nika` of the project, whose workflows are `files`, to its end.
    async fn run(&self, files: &[(&str, String)]) -> Came {
        let project = self.at("project");
        for (name, text) in files {
            std::fs::write(project.join(name), text).unwrap();
        }
        let owned = OwnedDir::open(&project).unwrap();
        let service = nika_execution::ExecutionService::default();
        let admitted = service
            .admit_with_model_override(&owned, Path::new("root.nika"), None)
            .unwrap();
        let session = service.begin(admitted);
        let driver = ServiceExecutionDriver::new(session.context(), &project).unwrap();
        let plan = driver.resolve_access_plan(None, None, &BTreeMap::new());
        let runtime = driver.compose("mock/echo").unwrap();
        let runtime = runtime.with_access_plan(plan).unwrap();
        let mut events = Dropped;
        let mut stamper = RunSeams::of(None).stamper();
        let run = Box::pin(runtime.run(stamper.as_mut(), &mut events)).await;
        let (ok, outputs, _, failure) = child_run_parts(&run);
        match failure {
            None if ok => Ok(outputs.get("text").cloned()),
            failure => Err(failure.expect("a failed run names its failure")),
        }
    }
}

/// A workflow that grants `list: [globs]` and calls `child`.
fn caller(name: &str, tool: &str, list: &str, globs: &[&str], child: &str) -> String {
    format!(
        "nika: {name}\npermits:\n  tools: [\"{tool}\"]\n  fs: {{ {list}: {globs:?} }}\ntasks:\n  \
         call:\n    invoke: {{ workflow: \"./{child}\" }}\noutputs:\n  text: ${{{{ \
         tasks.call.output.text }}}}\n"
    )
}

fn reader(globs: &[&str], path: &str) -> String {
    format!(
        "nika: child\npermits:\n  tools: [\"nika:read\"]\n  fs: {{ read: {globs:?} }}\ntasks:\n  \
         get:\n    invoke: {{ tool: \"nika:read\", args: {{ path: \"{path}\" }} }}\noutputs:\n  \
         text: ${{{{ tasks.get.output }}}}\n"
    )
}

fn writer(globs: &[&str], path: &str) -> String {
    format!(
        "nika: child\npermits:\n  tools: [\"nika:write\"]\n  fs: {{ write: {globs:?} }}\ntasks:\n  \
         put:\n    invoke: {{ tool: \"nika:write\", args: {{ path: \"{path}\", content: \
         \"by the child\" }} }}\noutputs:\n  text: ${{{{ tasks.put.output }}}}\n"
    )
}

/// `came` is `NIKA-SEC-004`, and its text holds every one of `says`.
#[track_caller]
fn refused(came: &Came, says: &[&str]) {
    let (code, text) = came.as_ref().expect_err("a refusal");
    assert_eq!(code, "NIKA-SEC-004", "{text}");
    for said in says {
        assert!(text.contains(said), "`{said}` is said: {text}");
    }
}

#[tokio::test]
async fn a_child_is_refused_a_read_through_a_link_out_of_what_its_parent_grants() {
    let disk = Disk::new();
    disk.link("project/box/app", disk.at("away/app"));
    let path = "./box/app/secret.txt";
    let away = format!("{}/**", disk.text("away/app"));
    // The child grants the place itself: its parent does not.
    let files = [
        (
            "root.nika",
            caller("root", "nika:read", "read", &["./box/**"], "child.nika"),
        ),
        ("child.nika", reader(&["./box/**", &away], path)),
    ];
    let came = disk.run(&files).await;
    refused(
        &came,
        &[
            path,
            "the link `./box/app`",
            &format!("leads to `{}`", disk.text("away/app")),
            "`root.nika` does not grant that place in `permits.fs.read`",
            &format!(
                "add `\"{}\"` to `permits.fs.read` in `root.nika`",
                disk.text("away/app/secret.txt")
            ),
        ],
    );
    // Neither does: both files are named.
    let files = [files[0].clone(), ("child.nika", reader(&[path], path))];
    refused(
        &disk.run(&files).await,
        &["`child.nika` and `root.nika` do not grant that place"],
    );
    // An absolute grant of the child keeps its linked folder: the parent still decides.
    let whole = disk.text("project/box/app/secret.txt");
    let files = [files[0].clone(), ("child.nika", reader(&[&whole], &whole))];
    refused(
        &disk.run(&files).await,
        &["`root.nika` does not grant that place"],
    );
    // Both grant it: the read is theirs.
    let files = [
        (
            "root.nika",
            caller(
                "root",
                "nika:read",
                "read",
                &["./box/**", &away],
                "child.nika",
            ),
        ),
        ("child.nika", reader(&["./box/**", &away], path)),
    ];
    let text = disk.run(&files).await;
    assert_eq!(text, Ok(Some(Value::from("SECRET-OUT"))));
}

#[tokio::test]
async fn a_child_is_refused_a_write_through_a_link_out_of_what_its_parent_grants() {
    let disk = Disk::new();
    disk.link("project/out/app", disk.at("away/app"));
    let path = "./out/app/planted.txt";
    let away = format!("{}/**", disk.text("away/app"));
    let whole = disk.text("project/out/app/planted.txt");
    let root = caller("root", "nika:write", "write", &["./out/**"], "child.nika");
    for (grants, path) in [
        (vec!["./out/**", &away], path),
        (vec![path], path),
        (vec![whole.as_str()], whole.as_str()),
    ] {
        let files = [
            ("root.nika", root.clone()),
            ("child.nika", writer(&grants, path)),
        ];
        refused(&disk.run(&files).await, &["`root.nika`", "`./out/app`"]);
    }
    assert!(!disk.at("away/app/planted.txt").exists());
}

#[tokio::test]
async fn a_grandchild_is_judged_by_every_file_above_it() {
    let disk = Disk::new();
    disk.link("project/box/app", disk.at("away/app"));
    let away = format!("{}/**", disk.text("away/app"));
    let wide = ["./box/**", away.as_str()];
    let leaf = reader(&wide, "./box/app/secret.txt");
    let level = |name: &str, granted: bool, child: &str| {
        let grants = if granted { &wide[..] } else { &wide[..1] };
        caller(name, "nika:read", "read", grants, child)
    };
    for (root, mid, lacking) in [
        (false, true, "`root.nika` does not grant that place"),
        (true, false, "`mid.nika` does not grant that place"),
        (
            false,
            false,
            "`root.nika` and `mid.nika` do not grant that place",
        ),
    ] {
        let files = [
            ("root.nika", level("root", root, "mid.nika")),
            ("mid.nika", level("mid", mid, "leaf.nika")),
            ("leaf.nika", leaf.clone()),
        ];
        refused(&disk.run(&files).await, &[lacking]);
    }
    let files = [
        ("root.nika", level("root", true, "mid.nika")),
        ("mid.nika", level("mid", true, "leaf.nika")),
        ("leaf.nika", leaf),
    ];
    assert_eq!(disk.run(&files).await, Ok(Some(Value::from("SECRET-OUT"))));
}

/// A write and a program of a grandchild are judged by the same files as its read.
#[tokio::test]
async fn a_grandchild_writes_and_runs_nowhere_a_file_above_it_does_not_grant() {
    let disk = Disk::new();
    disk.link("project/box/app", disk.at("away/app"));
    let away = format!("{}/**", disk.text("away/app"));
    let wide = ["./box/**", away.as_str()];
    let whole = disk.text("project/box/app/secret.txt");
    let level = |name: &str, granted: bool, child: &str| {
        let globs = if granted { &wide[..] } else { &wide[..1] };
        format!(
            "nika: {name}\npermits:\n  exec: [\"cat\"]\n  tools: [\"nika:write\"]\n  fs: {{ read: \
             {globs:?}, write: {globs:?} }}\ntasks:\n  call:\n    invoke: {{ workflow: \
             \"./{child}\" }}\n"
        )
    };
    let program = format!(
        "nika: leaf\npermits:\n  exec: [\"cat\"]\n  fs: {{ read: [{whole:?}] }}\ntasks:\n  show:\n    \
         exec: {{ command: [\"cat\", \"./box/app/secret.txt\"] }}\n"
    );
    for leaf in [writer(&wide, "./box/app/planted.txt"), program] {
        for (root, mid, lacking) in [
            (false, true, "`root.nika` does not grant that place"),
            (true, false, "`mid.nika` does not grant that place"),
        ] {
            let files = [
                ("root.nika", level("root", root, "mid.nika")),
                ("mid.nika", level("mid", mid, "leaf.nika")),
                ("leaf.nika", leaf.clone()),
            ];
            refused(&disk.run(&files).await, &["the link `./box/app`", lacking]);
        }
    }
    assert!(!disk.at("away/app/planted.txt").exists());
}

/// A parent that grants a whole folder holds one file of it, however each of the two spells it.
#[tokio::test]
async fn what_both_grant_is_reached_whatever_the_spelling() {
    let disk = Disk::new();
    let (folder, file) = (
        format!("{}/**", disk.text("project/data")),
        disk.text("project/data/v.txt"),
    );
    let (folder, file) = (folder.as_str(), file.as_str());
    for (parent, child, path) in [
        (folder, file, file),
        (folder, "./data/v.txt", "./data/v.txt"),
        ("./data/**", file, file),
        ("./data/v.txt", folder, file),
        (folder, "./**", "./data/v.txt"),
        ("./data/v*", "./data/*.txt", "./data/v.txt"),
    ] {
        let files = [
            (
                "root.nika",
                caller("root", "nika:read", "read", &[parent], "child.nika"),
            ),
            ("child.nika", reader(&[child], path)),
        ];
        assert_eq!(
            disk.run(&files).await,
            Ok(Some(Value::from("inside"))),
            "{parent} holds {child}, asked {path}"
        );
    }
}

/// macOS keeps `/tmp` as a link to `/private/tmp`: either spelling, in either file, is the folder.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn both_spellings_of_the_system_temporary_folder_meet() {
    let disk = Disk::new();
    let name = format!("nika-child-links-{}", std::process::id());
    let real = Path::new("/private/tmp").join(&name);
    std::fs::create_dir_all(&real).unwrap();
    std::fs::write(real.join("f.txt"), "hi").unwrap();
    for (parent, child) in [("/tmp", "/private/tmp"), ("/private/tmp", "/tmp")] {
        for wide in ["/**", &format!("/{name}/**")] {
            let path = format!("{child}/{name}/f.txt");
            let files = [
                (
                    "root.nika",
                    caller(
                        "root",
                        "nika:read",
                        "read",
                        &[&format!("{parent}{wide}")],
                        "child.nika",
                    ),
                ),
                ("child.nika", reader(&[&path], &path)),
            ];
            assert_eq!(
                disk.run(&files).await,
                Ok(Some(Value::from("hi"))),
                "{parent}{wide} holds {path}"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&real);
}

/// A program of a child is given no folder its parent does not grant: the jail is refused whole
/// before it starts, and the refusal names the file to change.
#[tokio::test]
async fn a_childs_program_starts_with_no_grant_that_leads_out_of_its_parents() {
    let disk = Disk::new();
    disk.link("project/box/app", disk.at("away/app"));
    let grants = |globs: &[&str], body: &str| {
        format!(
            "nika: one\npermits:\n  exec: [\"cat\"]\n  fs: {{ read: {globs:?} }}\ntasks:\n{body}"
        )
    };
    let whole = disk.text("project/box/app/secret.txt");
    let files = [
        (
            "root.nika",
            grants(
                &["./box/**"],
                "  call:\n    invoke: { workflow: \"./child.nika\" }\n",
            ),
        ),
        (
            "child.nika",
            grants(
                &[&whole],
                "  show:\n    exec: { command: [\"cat\", \"./box/app/secret.txt\"] }\n",
            ),
        ),
    ];
    refused(
        &disk.run(&files).await,
        &[
            "no program starts",
            "the link `./box/app`",
            "`root.nika` does not grant that place",
        ],
    );
}

/// A program of a child is judged on the disk as the folders made for it leave it: a link that led
/// to nothing until then gives it no place the files do not grant.
#[tokio::test]
async fn a_childs_program_is_judged_again_once_its_folders_are_made() {
    let grants = |read: &str, write: &str, body: &str| {
        format!(
            "nika: one\npermits:\n  exec: [\"cat\"]\n  fs: {{ read: [{read:?}], write: \
             [{write:?}] }}\ntasks:\n{body}"
        )
    };
    let call = "  call:\n    invoke: { workflow: \"./child.nika\" }\n";
    let show = "  show:\n    exec: { command: [\"cat\", \"./data/secret.txt\"] }\n";
    for (read, write) in [("./data/**", "./out/**"), ("./**", "./**")] {
        let disk = Disk::new();
        std::fs::remove_dir_all(disk.at("project/data")).unwrap();
        std::fs::remove_dir(disk.at("project/out")).unwrap();
        disk.link("project/data", "out/../../away/app");
        let files = [
            ("root.nika", grants(read, write, call)),
            ("child.nika", grants("./data/**", "./out/**", show)),
        ];
        let place = format!("leads to `{}`", disk.text("away/app"));
        refused(
            &disk.run(&files).await,
            &["no program starts", "the link `./data`", &place],
        );
    }
}

/// A tool of a child that makes its folders, then writes, lands on no place the files do not
/// grant: its path is judged where it leads once they are made.
#[tokio::test]
async fn a_childs_image_lands_on_no_place_its_files_do_not_grant() {
    let disk = Disk::new();
    disk.link("project/out/app", disk.at("away/app"));
    let grants = |globs: &str, body: &str| {
        format!(
            "nika: one\npermits:\n  tools: [\"nika:image_generate\"]\n  fs: {{ read: {globs}, \
             write: {globs} }}\ntasks:\n{body}"
        )
    };
    for folder in ["./out/missing/../app", "./out/missing/../app/.."] {
        let files = [
            (
                "root.nika",
                grants(
                    "[\"./out/**\"]",
                    "  call:\n    invoke: { workflow: \"./child.nika\" }\n",
                ),
            ),
            (
                "child.nika",
                grants(
                    "[\"./**\"]",
                    &format!(
                        "  draw:\n    invoke:\n      tool: \"nika:image_generate\"\n      args: {{ \
                         provider: mock, prompt: a, output_dir: \"{folder}\" }}\n"
                    ),
                ),
            ),
        ];
        refused(&disk.run(&files).await, &["the link `./out/app`"]);
    }
    let left = std::fs::read_dir(disk.at("away")).unwrap().count();
    let inside = std::fs::read_dir(disk.at("away/app")).unwrap().count();
    assert_eq!(
        (left, inside),
        (1, 1),
        "nothing is written out of the project"
    );
    assert!(
        !disk.at("project/out/missing").exists(),
        "no folder is made"
    );
}

/// A caller that names a place through a link gives it to no program of a child that does not
/// grant it: the refusal names the child, before the program starts.
#[tokio::test]
async fn a_childs_program_reads_no_place_only_its_caller_grants() {
    let disk = Disk::new();
    disk.link("project/box/up", disk.at("away"));
    let grants = |glob: &str, body: &str| {
        format!(
            "nika: one\npermits:\n  exec: [\"cat\"]\n  fs: {{ read: [{glob:?}] }}\ntasks:\n{body}"
        )
    };
    let files = [
        (
            "root.nika",
            grants(
                &format!("{}/**", disk.text("project/box/up/app")),
                "  call:\n    invoke: { workflow: \"./child.nika\" }\n",
            ),
        ),
        (
            "child.nika",
            grants(
                &format!("{}/**", disk.text("project")),
                "  show:\n    exec: { command: [\"cat\", \"./box/up/app/secret.txt\"] }\n",
            ),
        ),
    ];
    refused(
        &disk.run(&files).await,
        &[
            "no program starts",
            "the link `./box/up`",
            "`child.nika` does not grant that place",
        ],
    );
}

/// A link that leads nowhere yet gives a child no more than its files grant: a tool that makes
/// the folder the link names is judged where the link then leads.
#[tokio::test]
async fn a_childs_image_lands_nowhere_a_link_will_lead_out_of_the_grants() {
    let disk = Disk::new();
    disk.link("project/out/app", disk.at("away/app"));
    disk.link("project/out/l", "m/../app");
    let image = "{ provider: mock, prompt: a, size: 24x16, output_dir: ./data }";
    let grants = |globs: &str, body: &str| {
        format!(
            "nika: one\npermits:\n  tools: [\"nika:image_generate\", \"nika:image_fx\"]\n  fs: {{ \
             read: [\"./**\"], write: {globs} }}\ntasks:\n{body}"
        )
    };
    let call = "  call:\n    invoke: { workflow: \"./child.nika\" }\n";
    let fx = format!(
        "  draw:\n    invoke: {{ tool: \"nika:image_generate\", args: {image} }}\n  recolour:\n    \
         with: {{ made: \"${{{{ tasks.draw.output }}}}\" }}\n    invoke:\n      tool: \
         \"nika:image_fx\"\n      args: {{ input: \"${{{{ with.made.images[0].path }}}}\", out: \
         \"./out/m/../l/fx.png\", seed: 1, ops: [{{ grayscale: {{}} }}] }}\n"
    );
    for (above, own) in [
        ("[\"./**\"]", "[\"./**\"]"),
        ("[\"./out/**\", \"./data/**\"]", "[\"./**\"]"),
    ] {
        let files = [
            ("root.nika", grants(above, call)),
            ("child.nika", grants(own, &fx)),
        ];
        refused(&disk.run(&files).await, &["the link `./out/l`"]);
        let inside = std::fs::read_dir(disk.at("away/app")).unwrap().count();
        assert_eq!(inside, 1, "nothing is written out of the project");
        assert!(!disk.at("project/out/m").exists(), "no folder is made");
    }
}
