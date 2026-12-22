// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A link on the way of a granted path, through the real dispatcher on a real disk.
//!
//! A grant written relative to the project names a place in the project: when a folder on the way
//! is a link, the file it leads to is reached only through a grant of its own. A write lands on
//! the name it is given, so the name is granted as well as what a link there leads to.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use nika_fs::AnchoredFs;
use nika_kernel::runtime::tool_executor::{ToolCall, ToolExecuteDyn, ToolResult};
use nika_kernel_mock::{MockClock, MockHttp};

use super::{BuiltinDispatcher, FsBoundary, NoWorkflow, NonInteractive, NullEmitter};

static SEQ: AtomicU64 = AtomicU64::new(0);

/// A project folder and, beside it, a folder no relative grant names.
pub(super) struct Disk(pub(super) PathBuf);

impl Disk {
    /// `project/` holds `box/`, `out/` and `data/v.json`; `away/app/config.json` is outside it.
    pub(super) fn new() -> Self {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!("nika-link-grant-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for folder in ["project/box", "project/out", "project/data", "away/app/sub"] {
            std::fs::create_dir_all(base.join(folder)).unwrap();
        }
        std::fs::write(base.join("away/app/config.json"), "SECRET-OUT").unwrap();
        std::fs::write(base.join("project/data/v.json"), "{\"v\":1}").unwrap();
        Self(std::fs::canonicalize(base).unwrap())
    }

    pub(super) fn project(&self) -> PathBuf {
        self.0.join("project")
    }

    pub(super) fn away(&self, rel: &str) -> PathBuf {
        self.0.join("away").join(rel)
    }

    /// `project/<at>` is a link to `target`.
    pub(super) fn link(&self, at: &str, target: impl AsRef<Path>) {
        std::os::unix::fs::symlink(target, self.project().join(at)).unwrap();
    }

    fn text(&self, rel: &str) -> String {
        std::fs::read_to_string(self.project().join(rel)).unwrap()
    }
}

impl Drop for Disk {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(super) fn globs(list: &[&str]) -> Vec<String> {
    list.iter().map(|glob| (*glob).to_owned()).collect()
}

/// One call of `tool`, in the project at `root`, under `boundary`.
pub(super) async fn call(
    root: &Path,
    boundary: FsBoundary,
    tool: &str,
    args: serde_json::Value,
) -> ToolResult {
    BuiltinDispatcher::new(
        Arc::new(AnchoredFs::new(root.to_path_buf())),
        Arc::new(MockHttp::new()),
        Arc::new(MockClock::new()),
        Arc::new(NullEmitter),
        Arc::new(NonInteractive),
        Arc::new(NoWorkflow),
    )
    .with_fs_boundary(boundary)
    .execute(ToolCall::new("t", tool, args))
    .await
    .expect("dispatches")
}

async fn read(root: &Path, grants: &[&str], path: &str) -> ToolResult {
    let boundary = FsBoundary::declared(globs(grants), vec![]);
    call(
        root,
        boundary,
        "nika:read",
        serde_json::json!({ "path": path }),
    )
    .await
}

async fn write(root: &Path, grants: &[&str], path: &str) -> ToolResult {
    let boundary = FsBoundary::declared(vec![], globs(grants));
    let args = serde_json::json!({ "path": path, "content": "WRITTEN" });
    call(root, boundary, "nika:write", args).await
}

/// `result` is a refusal of the boundary whose text holds every one of `says`.
#[track_caller]
pub(super) fn refused(result: &ToolResult, says: &[&str]) {
    assert!(result.is_error, "a refusal: {result:?}");
    let text = &result.content;
    assert!(text.starts_with("NIKA-SEC-004"), "{text}");
    for said in says {
        assert!(text.contains(said), "`{said}` is said: {text}");
    }
    assert!(!text.contains("resolves to"), "{text}");
}

#[tokio::test]
async fn an_exact_relative_grant_never_reads_through_a_linked_folder_out_of_the_project() {
    let disk = Disk::new();
    disk.link("box/app", disk.away("app"));
    let path = "./box/app/config.json";
    let config = disk.away("app/config.json").display().to_string();
    let folder = disk.away("app").display().to_string();
    let says = [
        path,
        "the link `./box/app`",
        &format!("leads to `{folder}`"),
        &format!("add `\"{config}\"` to `permits.fs.read` in this workflow"),
    ];
    refused(&read(&disk.project(), &[path], path).await, &says);
    // The same file under a folder grant below the link.
    refused(&read(&disk.project(), &["./box/app/**"], path).await, &says);
}

#[tokio::test]
async fn an_exact_relative_grant_never_writes_through_a_linked_folder_out_of_the_project() {
    let disk = Disk::new();
    disk.link("box/app", disk.away("app"));
    let path = "./box/app/config.json";
    refused(
        &write(&disk.project(), &[path], path).await,
        &["the link `./box/app`", "`permits.fs.write`"],
    );
    let kept = std::fs::read_to_string(disk.away("app/config.json")).unwrap();
    assert_eq!(kept, "SECRET-OUT", "the file outside is untouched");
    // A file that does not exist yet, exact or under a folder below the link.
    for (grant, path) in [
        ("./box/app/new.txt", "./box/app/new.txt"),
        ("./box/app/sub/**", "./box/app/sub/new.txt"),
    ] {
        refused(
            &write(&disk.project(), &[grant], path).await,
            &["the link `./box/app`"],
        );
    }
    assert!(!disk.away("app/new.txt").exists());
    assert!(!disk.away("app/sub/new.txt").exists());
}

#[tokio::test]
async fn a_linked_folder_inside_the_project_needs_a_grant_of_the_place_it_leads_to() {
    let disk = Disk::new();
    disk.link("box/current", "../data");
    let path = "./box/current/v.json";
    refused(
        &read(&disk.project(), &[path], path).await,
        &[
            "the link `./box/current`",
            "leads to `./data`",
            "add `\"./data/v.json\"` to `permits.fs.read`",
        ],
    );
    // The entry the refusal gives is the one that works, beside the grant already there.
    for grants in [[path, "./data/v.json"], ["./box/**", "./data/**"]] {
        let result = read(&disk.project(), &grants, path).await;
        assert!(!result.is_error, "{grants:?}: {result:?}");
    }
}

#[tokio::test]
async fn the_entry_a_refusal_gives_outside_the_project_is_the_one_that_works() {
    let disk = Disk::new();
    disk.link("box/app", disk.away("app"));
    let path = "./box/app/config.json";
    let config = disk.away("app/config.json").display().to_string();
    let result = read(&disk.project(), &[path, &config], path).await;
    assert_eq!(result.content.trim(), "SECRET-OUT", "{result:?}");
}

#[tokio::test]
async fn a_relative_grant_with_no_link_below_the_project_is_unchanged() {
    let disk = Disk::new();
    // The project itself stands under a link: its files are named as any other project's.
    std::os::unix::fs::symlink(disk.project(), disk.0.join("project-link")).unwrap();
    for root in [disk.project(), disk.0.join("project-link")] {
        for grant in [
            "./data/v.json",
            "data/v.json",
            "./data/**",
            "./out/../data/*.json",
        ] {
            let result = read(&root, &[grant], "./data/v.json").await;
            assert!(!result.is_error, "{grant}: {result:?}");
        }
        let result = write(&root, &["./out/deep/new.md"], "./out/deep/new.md").await;
        assert!(!result.is_error, "a new file under new folders: {result:?}");
        std::fs::remove_dir_all(disk.project().join("out/deep")).unwrap();
    }
}

#[tokio::test]
async fn an_absolute_grant_keeps_its_linked_folders() {
    // The author wrote the whole way: the known limit `docs/crate-specs/nika-cap.md` states.
    let disk = Disk::new();
    disk.link("box/app", disk.away("app"));
    let through = disk.project().join("box/app/config.json");
    let through = through.display().to_string();
    let result = read(&disk.project(), &[&through], &through).await;
    assert!(!result.is_error, "{result:?}");
}

/// macOS keeps `/tmp` as a link to `/private/tmp`: both spellings of a grant hold both spellings
/// of a path.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_grant_on_the_system_temporary_folder_holds_both_spellings() {
    let name = format!("nika-link-grant-tmp-{}", std::process::id());
    let real = Path::new("/private/tmp").join(&name);
    std::fs::create_dir_all(&real).unwrap();
    std::fs::write(real.join("f.txt"), "hi").unwrap();
    let disk = Disk::new();
    for grant in ["/tmp/**", "/private/tmp/**"] {
        for path in [
            format!("/tmp/{name}/f.txt"),
            format!("/private/tmp/{name}/f.txt"),
        ] {
            let result = read(&disk.project(), &[grant], &path).await;
            assert!(!result.is_error, "{grant} holds {path}: {result:?}");
        }
    }
    let _ = std::fs::remove_dir_all(&real);
}

#[tokio::test]
async fn a_write_needs_a_grant_for_the_link_it_replaces() {
    let disk = Disk::new();
    let path = "./out/chart.vl.json";
    for tool in ["nika:write", "nika:edit", "nika:remove_file"] {
        let _ = std::fs::remove_file(disk.project().join(path));
        disk.link(path, "../data/v.json");
        let args = match tool {
            "nika:write" => serde_json::json!({ "path": path, "content": "{}" }),
            "nika:edit" => serde_json::json!({ "path": path, "find": "1", "replace": "2" }),
            _ => serde_json::json!({ "path": path }),
        };
        let under = |write: &[&str]| FsBoundary::declared(globs(&["./**"]), globs(write));
        let wide = call(&disk.project(), under(&["./data/**"]), tool, args.clone()).await;
        refused(
            &wide,
            &[
                "is a link to `./data/v.json`",
                "add `\"./out/chart.vl.json\"` to `permits.fs.write`",
            ],
        );
        let still = std::fs::symlink_metadata(disk.project().join(path)).unwrap();
        assert!(still.file_type().is_symlink(), "{tool}: the link stands");
        assert_eq!(disk.text("data/v.json"), "{\"v\":1}", "{tool}");
        // Its own name granted beside what it leads to: the write is the author's.
        if tool != "nika:remove_file" {
            let both = call(&disk.project(), under(&["./data/**", path]), tool, args).await;
            assert!(!both.is_error, "{tool}: {both:?}");
        }
    }
}

#[tokio::test]
async fn a_chart_never_replaces_a_link_outside_its_write_grants() {
    let disk = Disk::new();
    disk.link("out/chart.vl.json", "../data/v.json");
    let args = serde_json::json!({
        "data": [{ "step": "fetch", "ms": 141.0 }, { "step": "jq", "ms": 6.0 }],
        "semantics": { "step": "category", "ms": "duration_ms" },
        "chart": { "type": "bar", "x": "step", "y": "ms" },
        "out": "./out/chart.svg",
        "compile_to": "vega_lite",
    });
    let under = |write: &[&str]| FsBoundary::declared(vec![], globs(write));
    let wide = under(&["./data/**", "./out/chart.svg"]);
    let result = call(&disk.project(), wide, "nika:chart", args.clone()).await;
    refused(&result, &["./out/chart.vl.json", "is a link to"]);
    assert!(
        !disk.project().join("out/chart.svg").exists(),
        "nothing is written"
    );
    let both = under(&["./data/**", "./out/**"]);
    let result = call(&disk.project(), both, "nika:chart", args).await;
    assert!(!result.is_error, "{result:?}");
    assert_eq!(
        disk.text("data/v.json"),
        "{\"v\":1}",
        "the link was replaced, not followed"
    );
}

/// The refusal of a path no link explains names no link.
#[tokio::test]
async fn a_path_outside_the_grants_is_refused_without_a_word_about_links() {
    let disk = Disk::new();
    let result = write(&disk.project(), &["./out/**"], "./data/new.md").await;
    refused(
        &result,
        &["this workflow does not grant `./data/new.md` in `permits.fs.write`"],
    );
    assert!(!result.content.contains("link"), "{}", result.content);
}

/// The names under `at`, folders walked, none of them read.
pub(super) fn names(at: &Path) -> Vec<String> {
    let mut all = Vec::new();
    for entry in std::fs::read_dir(at).unwrap() {
        let entry = entry.unwrap();
        all.push(entry.path().display().to_string());
        if entry.file_type().unwrap().is_dir() {
            all.extend(names(&entry.path()));
        }
    }
    all.sort();
    all
}

/// One call of each tool that writes a file, into `folder`; `input` is an image to read.
pub(super) fn writers(folder: &str, input: &str) -> Vec<(&'static str, serde_json::Value)> {
    let file = |name: &str| format!("{folder}/{name}");
    let chart = serde_json::json!({
        "data": [{ "step": "fetch", "ms": 141.0 }],
        "semantics": { "step": "category", "ms": "duration_ms" },
        "chart": { "type": "bar", "x": "step", "y": "ms" },
        "out": file("planted.svg"),
    });
    vec![
        (
            "nika:image_fx",
            serde_json::json!({
                "input": input, "out": file("planted.png"), "seed": 1,
                "ops": [{ "grayscale": {} }],
            }),
        ),
        (
            "nika:image_compose",
            serde_json::json!({
                "inputs": [input, input], "out": file("planted.png"), "layout": "row",
            }),
        ),
        (
            "nika:image_generate",
            serde_json::json!({ "provider": "mock", "prompt": "out", "output_dir": folder }),
        ),
        (
            "nika:tts_generate",
            serde_json::json!({ "provider": "mock", "text": "out", "output_dir": folder }),
        ),
        ("nika:chart", chart),
        (
            "nika:write",
            serde_json::json!({
                "path": file("planted.txt"), "content": "out", "create_dirs": true,
            }),
        ),
    ]
}

/// A path whose folders do not exist yet is judged where it leads once they are made: a tool that
/// makes them and then writes lands on the place that was judged. Every tool that writes a file
/// answers alike, and none leaves a folder or a byte behind.
#[tokio::test]
async fn a_write_is_judged_where_it_leads_once_its_folders_are_made() {
    let disk = Disk::new();
    disk.link("box/app", disk.away("app"));
    let image = serde_json::json!({ "provider": "mock", "prompt": "in", "output_dir": "./data" });
    let wide = || FsBoundary::declared(globs(&["./**"]), globs(&["./**"]));
    let made = call(&disk.project(), wide(), "nika:image_generate", image).await;
    let made: serde_json::Value = serde_json::from_str(&made.content).unwrap();
    let input = made["images"][0]["path"].as_str().unwrap();
    let before = names(&disk.0);
    for folder in [
        "./missing/../box/app",
        "./box/new/../app",
        // The place above the one the link leads to.
        "./missing/../box/app/..",
        "./missing/../box/app/sub/../../deep",
    ] {
        for (tool, args) in writers(folder, input) {
            let result = call(&disk.project(), wide(), tool, args).await;
            assert!(result.is_error, "{tool} into {folder}: {result:?}");
            let text = &result.content;
            assert!(
                text.contains("NIKA-SEC-004"),
                "{tool} into {folder}: {text}"
            );
            assert_eq!(names(&disk.0), before, "{tool} into {folder}");
        }
    }
}

/// The same order for a read: a name that climbs out of a folder nobody made is judged where the
/// system follows it.
#[tokio::test]
async fn a_read_is_judged_where_a_climbing_name_leads() {
    let disk = Disk::new();
    disk.link("box/app", disk.away("app"));
    for path in [
        "./missing/../box/app/config.json",
        "./missing/../box/app/sub/../config.json",
    ] {
        refused(&read(&disk.project(), &["./**"], path).await, &[path]);
        let args = serde_json::json!({
            "provider": "mock", "mode": "edit", "prompt": "edit", "output_dir": "./out",
            "image": path,
        });
        let wide = FsBoundary::declared(globs(&["./**"]), globs(&["./**"]));
        let result = call(&disk.project(), wide, "nika:image_generate", args).await;
        assert!(result.is_error, "{path}: {result:?}");
        assert!(
            result.content.contains("NIKA-SEC-004"),
            "{}",
            result.content
        );
    }
    // A climb that stays in the project is the author's own.
    let inside = read(&disk.project(), &["./**"], "./box/../data/v.json").await;
    assert_eq!(inside.content.trim(), "{\"v\":1}", "{inside:?}");
    let made = write(&disk.project(), &["./out/**"], "./out/new/../kept.txt").await;
    assert!(
        made.content.contains("parent directory") || !made.is_error,
        "{made:?}"
    );
}

/// The entry a refusal gives for a write is the one that works, beside the grant already there.
#[tokio::test]
async fn the_entry_a_refused_write_gives_is_the_one_that_works() {
    let disk = Disk::new();
    disk.link("box/app", disk.away("app"));
    disk.link("box/current", "../data");
    for (path, place) in [
        (
            "./box/app/new.txt",
            disk.away("app/new.txt").display().to_string(),
        ),
        ("./box/current/new.txt", "./data/new.txt".to_owned()),
    ] {
        let first = write(&disk.project(), &["./box/**"], path).await;
        refused(
            &first,
            &[&format!("add `\"{place}\"` to `permits.fs.write`")],
        );
        let second = write(&disk.project(), &["./box/**", &place], path).await;
        assert!(!second.is_error, "{path}: {second:?}");
    }
}

/// No line is offered for a place in a state folder: a workflow reaches its own there by its own
/// name, and the line that names the file the link leads to opens nothing.
#[tokio::test]
async fn no_line_is_offered_for_a_state_folder() {
    let disk = Disk::new();
    let state = disk.project().join(".nika/state");
    std::fs::create_dir_all(state.join("me")).unwrap();
    std::fs::write(state.join("s.json"), "{}").unwrap();
    std::fs::write(state.join("me/s.json"), "{}").unwrap();
    disk.link("box/state", "../.nika/state");
    for path in ["./box/state/s.json", "./box/state/me/s.json"] {
        let result = read(&disk.project(), &["./**"], path).await;
        refused(
            &result,
            &[
                "the link `./box/state`",
                "a workflow reaches only its own folder there",
                "no other line opens it",
            ],
        );
        assert!(!result.content.contains("add `"), "{}", result.content);
    }
    for named in ["./.nika/state/s.json", "./.nika/state/**"] {
        let result = read(&disk.project(), &["./**", named], "./box/state/s.json").await;
        assert!(result.is_error, "{named}: {result:?}");
    }
}

/// The place a link leads to is the disk's word, so a cloned project's: what a grant cannot name
/// exactly is never offered, and what is printed holds no raw control character.
#[tokio::test]
async fn a_name_a_grant_cannot_spell_is_never_offered() {
    let disk = Disk::new();
    for (index, folder) in [
        "**",
        "ho*me",
        "a\n  - \"/**\"",
        "q\", \"",
        "back\\slash",
        "turn\u{202e}ed",
    ]
    .into_iter()
    .enumerate()
    {
        let folder = disk.0.join("away").join(folder);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("f.txt"), "OUT").unwrap();
        let link = format!("box/l{index}");
        disk.link(&link, &folder);
        let result = read(&disk.project(), &["./**"], &format!("./{link}/f.txt")).await;
        refused(
            &result,
            &[&format!("the link `./{link}`"), "no line can name it"],
        );
        let text = &result.content;
        assert!(!text.contains("add `"), "{text}");
        assert!(
            !text.chars().any(|c| c.is_control() || c == '\u{202e}'),
            "{text}"
        );
    }
}

/// A folder of keys reached through a link of the project is named, and no line to paste is given.
#[tokio::test]
async fn a_link_to_a_folder_of_keys_is_named_before_any_grant() {
    let disk = Disk::new();
    for keys in [".ssh", ".aws", ".gnupg", "Library/Keychains"] {
        let folder = disk.0.join("away").join(keys);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("id_x"), "KEY").unwrap();
        let link = format!("box/{}", keys.replace('/', "-"));
        disk.link(&link, &folder);
        let result = read(&disk.project(), &["./**"], &format!("./{link}/id_x")).await;
        let name = keys.rsplit('/').next().unwrap();
        refused(
            &result,
            &[
                &format!("the link `./{link}`"),
                &format!("`{name}`, a folder of keys"),
                "look at the link first",
            ],
        );
        assert!(!result.content.contains("add `"), "{}", result.content);
    }
    // Any other place out of the project is offered with the reason to look first.
    disk.link("box/app", disk.away("app"));
    let result = read(&disk.project(), &["./**"], "./box/app/config.json").await;
    refused(
        &result,
        &["a link of the project chose that place", "add `\""],
    );
}
