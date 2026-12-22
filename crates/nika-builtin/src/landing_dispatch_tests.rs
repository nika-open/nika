// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Where an output lands, through the real dispatcher on a real disk: every tool that writes is
//! judged on the place its bytes and its folders reach, whatever the links on the way say while
//! some folders do not exist yet. And what a refusal offers, followed until the call passes.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use nika_fs::AnchoredFs;
use nika_kernel::runtime::tool_executor::{ToolCall, ToolExecuteDyn, ToolResult};
use nika_kernel::secret::Secret;
use nika_kernel_mock::{MockClock, MockHttp};
use proptest::prelude::*;

use super::link_grant_dispatch_tests::{Disk, call, globs, names, refused, writers};
use super::{BuiltinDispatcher, FsBoundary, NoWorkflow, NonInteractive, NullEmitter};
use crate::permits::FsAccess;

/// The path of an image in `./data`, made by the mock provider.
async fn image_in(disk: &Disk) -> String {
    let wide = FsBoundary::declared(globs(&["./**"]), globs(&["./**"]));
    let args = serde_json::json!({
        "provider": "mock", "prompt": "in", "output_dir": "./data", "size": "24x16",
    });
    let made = call(&disk.project(), wide, "nika:image_generate", args).await;
    let made: serde_json::Value = serde_json::from_str(&made.content).unwrap();
    made["images"][0]["path"].as_str().unwrap().to_owned()
}

/// Every entry below `at`, with what it holds: the text of a link, the bytes of a file.
fn standing(at: &Path) -> BTreeMap<String, Vec<u8>> {
    let read = |name: &String| {
        let place = Path::new(name);
        let kind = std::fs::symlink_metadata(place).unwrap().file_type();
        if kind.is_symlink() {
            let text = std::fs::read_link(place).unwrap();
            return text.as_os_str().as_encoded_bytes().to_vec();
        }
        let bytes = if kind.is_dir() {
            Vec::new()
        } else {
            std::fs::read(place).unwrap()
        };
        [&[u8::from(kind.is_dir())], &*bytes].concat()
    };
    let all = names(at);
    (all.iter().map(|name| (name.clone(), read(name)))).collect()
}

/// A link that leads nowhere yet, because it names a folder nobody made, is judged where it leads
/// once the tool has made that folder: nothing is written and no folder is made out of the grants,
/// by any tool.
#[tokio::test]
async fn a_link_that_leads_nowhere_yet_is_judged_where_it_will_lead() {
    let disk = Disk::new();
    disk.link("box/app", disk.away("app"));
    disk.link("box/near", "../../away/app");
    disk.link("box/l", "m/../app");
    disk.link("box/relative", "m/../near");
    disk.link("box/twice", "./m/./n/../../l");
    disk.link("box/whole", disk.project().join("box/m/../app"));
    let input = image_in(&disk).await;
    let project = format!("{}/**", disk.project().display());
    let before = standing(&disk.0);
    for folder in [
        "./box/m/../l",
        "./box/m/../relative",
        "./box/m/n/../../twice",
        "./box/m/../whole",
        // One more folder: made out of the project before the write is judged again.
        "./box/m/../l/deep",
        "./box/m/../l/deep/er",
        // Out and back: the file lands in the project, one of its folders does not.
        "./box/app/new/../../../project/out",
    ] {
        for write in ["./**", &project] {
            let edit = serde_json::json!({
                "path": format!("{folder}/config.json"), "find": "SECRET", "replace": "SEEN",
            });
            let calls = (writers(folder, &input).into_iter()).chain([("nika:edit", edit)]);
            for (tool, args) in calls {
                let boundary = FsBoundary::declared(globs(&["./**"]), globs(&[write]));
                let result = call(&disk.project(), boundary, tool, args).await;
                refused(&result, &[]);
                assert_eq!(
                    standing(&disk.0),
                    before,
                    "{tool} into {folder}, {write} granted"
                );
            }
        }
    }
}

/// The same shape, wholly in what the grants hold: each tool writes, and where it was judged.
#[tokio::test]
async fn a_link_that_leads_nowhere_yet_and_stays_in_the_grants_is_followed() {
    let disk = Disk::new();
    let input = image_in(&disk).await;
    disk.link("box/l", "m/../../out");
    let wide = || FsBoundary::declared(globs(&["./**"]), globs(&["./box/**", "./out/**"]));
    for (tool, args) in writers("./box/m/../l", &input) {
        let _ = std::fs::remove_dir_all(disk.project().join("box/m"));
        let _ = std::fs::remove_dir_all(disk.project().join("out"));
        std::fs::create_dir(disk.project().join("out")).unwrap();
        let result = call(&disk.project(), wide(), tool, args).await;
        assert!(!result.is_error, "{tool}: {result:?}");
        assert_ne!(names(&disk.project().join("out")).len(), 0, "{tool}");
    }
}

/// A link that turns in a circle leads nowhere, whatever is made: no tool writes under it.
#[tokio::test]
async fn a_path_nothing_decides_is_refused() {
    let disk = Disk::new();
    let input = image_in(&disk).await;
    disk.link("box/a", "m/../b");
    disk.link("box/b", "m/../a");
    let before = standing(&disk.0);
    for folder in ["./box/a", "./box/m/../a", "./box/m/../a/../../out"] {
        for (tool, args) in writers(folder, &input) {
            let wide = FsBoundary::declared(globs(&["./**"]), globs(&["./**"]));
            let result = call(&disk.project(), wide, tool, args).await;
            refused(&result, &[]);
            assert!(!result.content.contains("add `"), "{}", result.content);
            assert_eq!(standing(&disk.0), before, "{tool} into {folder}");
        }
    }
}

/// A read through links that turn in a circle keeps the code its lesson names, with the
/// boundary's own code in its message; a file nobody grants keeps the boundary's.
#[tokio::test]
async fn a_read_through_links_in_a_circle_keeps_its_own_code() {
    let disk = Disk::new();
    disk.link("box/a", "b");
    disk.link("box/b", "a");
    for (path, code) in [
        ("./box/a", "NIKA-BUILTIN-READ-002"),
        ("./box/a/note.txt", "NIKA-BUILTIN-READ-002"),
        ("../away/note.txt", "NIKA-SEC-004"),
    ] {
        let inside = FsBoundary::declared(globs(&["./**"]), Vec::new());
        let args = serde_json::json!({ "path": path });
        let result = call(&disk.project(), inside, "nika:read", args).await;
        assert!(result.is_error, "{path}: {}", result.content);
        assert!(result.content.contains(code), "{path}: {}", result.content);
        assert!(
            result.content.contains("NIKA-SEC-004"),
            "{}",
            result.content
        );
        let kept = result.content.contains("NIKA-BUILTIN-READ-002");
        assert_eq!(kept, code == "NIKA-BUILTIN-READ-002", "{}", result.content);
    }
}

/// `entry` of `add "entry" to` in a refusal.
fn offered(result: &ToolResult) -> Option<String> {
    let (_, from) = result.content.split_once("add `\"")?;
    from.split_once("\"`").map(|(entry, _)| entry.to_owned())
}

/// Call `tool` with `read` granted, adding what each refusal offers: the entries, in order, until
/// the call passes. No refusal offers an entry that is there.
async fn followed(disk: &Disk, read: &[&str], tool: &str, args: &serde_json::Value) -> Vec<String> {
    let mut held = globs(read);
    let mut added = Vec::new();
    for _ in 0..6 {
        let boundary = FsBoundary::declared(held.clone(), globs(&["./**"]));
        let result = call(&disk.project(), boundary, tool, args.clone()).await;
        if !result.is_error {
            return added;
        }
        let entry = offered(&result).expect("an entry is offered");
        assert!(
            !held.contains(&entry),
            "`{entry}` is there: {}",
            result.content
        );
        held.push(entry.clone());
        added.push(entry);
    }
    panic!("{tool} is still refused after {added:?}");
}

/// A walk of a linked folder is offered the folder with all it holds, in one round.
#[tokio::test]
async fn a_walk_of_a_linked_folder_is_offered_the_folder() {
    let disk = Disk::new();
    std::fs::create_dir_all(disk.project().join("dist/logs")).unwrap();
    for file in ["0.txt", "1.txt", "logs/2.txt", "logs/3.txt"] {
        std::fs::write(disk.project().join("dist").join(file), "line\n").unwrap();
    }
    disk.link("build", "dist");
    disk.link("current", disk.away("app"));
    let grep = |path: &str| serde_json::json!({ "pattern": "line", "path": path });
    let glob = |pattern: &str| serde_json::json!({ "pattern": pattern });
    let away = format!("{}/**", disk.away("app").display());
    for (tool, args, entry) in [
        ("nika:grep", grep("./build"), "./dist/**"),
        ("nika:grep", grep("./build/logs"), "./dist/logs/**"),
        ("nika:grep", grep("./current"), away.as_str()),
        ("nika:glob", glob("./build/*.txt"), "./dist/**"),
        ("nika:glob", glob("./build/logs/**"), "./dist/logs/**"),
        // One file of the folder is one file.
        ("nika:grep", grep("./build/0.txt"), "./dist/0.txt"),
    ] {
        let grants = ["./build/**", "./current/**"];
        let added = followed(&disk, &grants, tool, &args).await;
        assert_eq!(added, [entry], "{tool} {args}");
    }
    // The folder granted by its name alone: its files are offered together too.
    let added = followed(&disk, &["./dist"], "nika:grep", &grep("./build")).await;
    assert_eq!(added, ["./dist/**"]);
    let added = followed(&disk, &["./dist"], "nika:grep", &grep("./dist")).await;
    assert_eq!(added, ["./dist/**"]);
}

/// A link that leads to nothing, or back to itself, holds nothing to read: a walk that meets one
/// answers for the other files, and asks no grant for it. One that leads to a file is judged.
#[tokio::test]
async fn a_walk_passes_over_a_link_that_leads_to_no_file() {
    let disk = Disk::new();
    let docs = disk.project().join("docs");
    std::fs::create_dir_all(docs.join("sub")).unwrap();
    std::fs::write(docs.join("a.md"), "one line\n").unwrap();
    std::fs::write(docs.join("sub/b.md"), "two line\n").unwrap();
    let grep = serde_json::json!({ "pattern": "line", "path": "./docs" });
    let glob = serde_json::json!({ "pattern": "./docs/**/*.md" });
    let granted = |grant: &str| FsBoundary::declared(globs(&[grant]), vec![]);
    let walk = async |grant: &str, tool: &str, args: &serde_json::Value| {
        let result = call(&disk.project(), granted(grant), tool, args.clone()).await;
        let list: Vec<serde_json::Value> = serde_json::from_str(&result.content)
            .unwrap_or_else(|_| panic!("{tool} under {grant}: {}", result.content));
        assert!(!result.is_error, "{tool} under {grant}: {}", result.content);
        list
    };
    let found = walk("./docs/**", "nika:grep", &grep).await;
    let listed = walk("./docs/**", "nika:glob", &glob).await;
    assert_eq!((found.len(), listed.len()), (2, 2));

    disk.link("docs/gone.md", "../archive/gone.md");
    disk.link("docs/left.md", disk.away("gone.md"));
    disk.link("docs/same.md", "same.md");
    disk.link("docs/x.md", "y.md");
    disk.link("docs/y.md", "x.md");
    for grant in ["./docs/**", "./**"] {
        assert_eq!(walk(grant, "nika:grep", &grep).await, found, "{grant}");
        // A listing reads no file: it names the links as they stand.
        assert_eq!(walk(grant, "nika:glob", &glob).await.len(), 7, "{grant}");
    }

    disk.link("docs/v.md", "../data/v.json");
    let result = call(&disk.project(), granted("./docs/**"), "nika:grep", grep).await;
    refused(&result, &["add `\"./data/v.json\"` to `permits.fs.read`"]);
}

/// An output is judged again once its folders are made: a link that came on its way since the
/// first judgment leads no tool out of the grants.
#[tokio::test]
async fn an_output_is_judged_again_once_its_folders_are_made() {
    let disk = Disk::new();
    let fs = AnchoredFs::new(disk.project());
    let boundary = FsBoundary::declared(vec![], globs(&["./out/**"]));
    let path = "./out/new/a.png";
    let first = boundary.enforce(&fs, path, FsAccess::Write).await;
    first.expect("nothing stands there yet");
    disk.link("out/new", disk.away("app"));
    let again = boundary.make_way(&fs, path).await;
    let refusal = again.expect_err("the link leads out of the grants");
    assert_eq!(refusal.code, "NIKA-SEC-004", "{}", refusal.message);
    let place = format!("leads to `{}`", disk.away("app").display());
    assert!(refusal.message.contains(&place), "{}", refusal.message);
    // No link on the way: the folders are made, and the write goes on.
    let made = boundary.make_way(&fs, "./out/deep/er/a.png").await;
    assert!(matches!(made, Ok(Ok(()))), "{made:?}");
    assert!(disk.project().join("out/deep/er").is_dir());
}

/// One call of a provider's tool with `write` granted: what it answers, and how many requests left.
async fn generated(root: PathBuf, write: &[&str], tool: &str) -> (ToolResult, usize) {
    let http = Arc::new(MockHttp::new());
    let key = || Secret::new("sk-fake".to_owned());
    let dispatcher = BuiltinDispatcher::new(
        Arc::new(AnchoredFs::new(root)),
        Arc::clone(&http),
        Arc::new(MockClock::new()),
        Arc::new(NullEmitter),
        Arc::new(NonInteractive),
        Arc::new(NoWorkflow),
    )
    .with_image_plane(
        Arc::clone(&http),
        super::ImageKeys::new().with_openai(key()),
    )
    .with_tts_plane(Arc::clone(&http), super::TtsKeys::new().with_openai(key()))
    .with_fs_boundary(FsBoundary::declared(vec![], globs(write)));
    let asks = if tool == "nika:image_generate" {
        "prompt"
    } else {
        "text"
    };
    let args = serde_json::json!({
        "provider": "openai", asks: "a lighthouse", "output_dir": "./build",
    });
    let result = dispatcher.execute(ToolCall::new("t", tool, args)).await;
    (result.expect("dispatches"), http.sent_requests().len())
}

/// A folder no grant reaches is refused before the provider is asked, and offered with all it
/// holds: the name of a generated file changes with its bytes.
#[tokio::test]
async fn a_generated_file_is_refused_before_the_provider_is_paid() {
    let disk = Disk::new();
    std::fs::create_dir_all(disk.project().join("dist")).unwrap();
    disk.link("build", "dist");
    for tool in ["nika:image_generate", "nika:tts_generate"] {
        for grant in ["./build/**", "./out/**", "./dist"] {
            let (result, asked) = generated(disk.project(), &[grant], tool).await;
            refused(&result, &["add `\"./dist/**\"` to `permits.fs.write`"]);
            assert_eq!(asked, 0, "{tool}, {grant} granted");
        }
        // A grant that may hold the file leaves the judgment to its name.
        for grant in ["./dist/**", "./dist/*.png", "./dist/image-openai-x.png"] {
            let (_, asked) = generated(disk.project(), &[grant], tool).await;
            assert_eq!(asked, 1, "{tool}, {grant} granted");
        }
    }
}

/// A generated file refused for its name alone is offered its folder, never the name of one run.
#[tokio::test]
async fn a_generated_name_is_never_offered() {
    let disk = Disk::new();
    for (tool, args) in [
        (
            "nika:image_generate",
            serde_json::json!({ "provider": "mock", "prompt": "a", "output_dir": "./out" }),
        ),
        (
            "nika:tts_generate",
            serde_json::json!({ "provider": "mock", "text": "a", "output_dir": "./out" }),
        ),
    ] {
        let boundary = FsBoundary::declared(vec![], globs(&["./out/*.txt"]));
        let result = call(&disk.project(), boundary, tool, args).await;
        refused(&result, &["add `\"./out/**\"` to `permits.fs.write`"]);
    }
}

/// A link that stands at the root of the disk is said as any other, and the entry offered is not
/// the one already there.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_link_at_the_root_of_the_disk_is_said() {
    let Ok(leads) = std::fs::canonicalize("/lib") else {
        return;
    };
    if leads == Path::new("/lib") {
        return; // no link there on this system
    }
    let disk = Disk::new();
    let args = serde_json::json!({ "pattern": "/lib/os-rel*" });
    let boundary = FsBoundary::declared(globs(&["/lib/**"]), vec![]);
    let result = call(&disk.project(), boundary, "nika:glob", args.clone()).await;
    let leads = leads.display().to_string();
    let says = [
        &format!("`/lib` is a link to `{leads}`") as &str,
        &format!("add `\"{leads}/**\"`"),
    ];
    refused(&result, &says);
    let added = followed(&disk, &["/lib/**"], "nika:glob", &args).await;
    assert_eq!(added, [format!("{leads}/**")]);
}

/// The names a random tree is made of, and a random path walks.
const NAMES: [&str; 3] = ["a", "l", "m"];

/// Some steps, then `last`: a name, a name and back, or up.
fn way(last: impl Strategy<Value = &'static str>) -> impl Strategy<Value = String> {
    let name = || prop::sample::select(NAMES.to_vec());
    let step = prop_oneof![
        4 => name().prop_map(|name| format!("{name}/..")),
        2 => name().prop_map(str::to_owned),
        1 => Just("..".to_owned()),
    ];
    (prop::collection::vec(step, 0..3), last).prop_map(|(mut steps, last)| {
        steps.push(last.to_owned());
        steps.join("/")
    })
}

/// What stands at one place of a random tree.
#[derive(Debug, Clone)]
enum Stands {
    Nothing,
    Folder,
    /// A link whose text is these names, from the folder it stands in, from the project or from a
    /// folder beside it.
    Link(&'static str, String),
}

fn stands() -> impl Strategy<Value = Stands> {
    let last = || {
        prop_oneof![
            3 => Just("a"),
            1 => Just("l"),
            1 => Just("m"),
            1 => Just(".."),
        ]
    };
    prop_oneof![
        3 => Just(Stands::Nothing),
        2 => Just(Stands::Folder),
        2 => Just(Stands::Link("AWAY", String::new())),
        4 => way(last()).prop_map(|text| Stands::Link("", text)),
        1 => way(last()).prop_map(|text| Stands::Link("PROJECT", text)),
    ]
}

/// Make `stands` at `place`, where its folder is a real one.
fn make(disk: &Disk, place: &str, stands: &Stands) {
    let at = disk.project().join(place);
    let real = std::fs::canonicalize(at.parent().unwrap()).ok();
    if real.as_deref() != at.parent() {
        return;
    }
    match stands {
        Stands::Nothing => {}
        Stands::Folder => std::fs::create_dir(&at).unwrap(),
        Stands::Link(from, text) => {
            let target = match *from {
                "AWAY" => disk.away("app"),
                "PROJECT" => disk.project().join(text),
                _ => PathBuf::from(text),
            };
            std::os::unix::fs::symlink(target, &at).unwrap();
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 400, failure_persistence: None, ..ProptestConfig::default()
    })]

    /// On a random tree of links, folders and folders nobody made, whatever a tool leaves on the
    /// disk stands where the grants say, or the tool is refused and leaves nothing.
    #[test]
    fn what_a_tool_leaves_on_the_disk_stands_in_the_grants(
        tree in (stands(), stands(), stands(), stands(), stands()),
        folder in way(prop_oneof![3 => Just("l"), 1 => Just("a"), 1 => Just("m")]),
        grants in prop::sample::select(vec![
            vec!["./**"], vec!["PROJECT/**"], vec!["./a/**"], vec!["./l/**", "./m/**"],
        ]),
        at in 0usize..6,
    ) {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let disk = Disk::new();
            let input = image_in(&disk).await;
            // `l` last: its text is what the tools make it lead to.
            let tree = [("a", tree.0), ("m", tree.1), ("a/l", tree.2), ("a/m", tree.3), ("l", tree.4)];
            for (place, stands) in &tree {
                make(&disk, place, stands);
            }
            let project = disk.project();
            let write: Vec<String> = (grants.iter())
                .map(|grant| grant.replace("PROJECT", &project.display().to_string()))
                .collect();
            let held: Vec<PathBuf> = (write.iter())
                .map(|grant| project.join(grant.trim_end_matches("/**").trim_start_matches("./")))
                .collect();
            let before = standing(&disk.0);
            let boundary = FsBoundary::declared(globs(&["./**"]), write);
            let (tool, args) = writers(&format!("./{folder}"), &input).swap_remove(at);
            let result = call(&project, boundary, tool, args).await;
            let after = standing(&disk.0);
            for (place, holds) in &after {
                if before.get(place) == Some(holds) {
                    continue;
                }
                let place = Path::new(place);
                prop_assert!(
                    held.iter().any(|held| place.starts_with(held)),
                    "{tool} into {folder} left {}: {}", place.display(), result.content
                );
            }
            if result.content.starts_with("NIKA-SEC-004") {
                prop_assert_eq!(&after, &before, "{} into {} is refused: {}", tool, folder,
                    result.content);
            }
            Ok(())
        })?;
    }
}
