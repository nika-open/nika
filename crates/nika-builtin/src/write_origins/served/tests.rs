// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A resumed run's ledger over the REAL filesystem, anchored at a project as
//! a run's is: which bytes its writes copy aside, and which write it refuses.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use nika_fs::AnchoredFs;
use serde_json::json;

use nika_kernel::io::fs::FileIdentity;
use sha2::Digest as _;

use super::super::{CreatedFile, WriteOrigin, WriteOrigins};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

const STAGING: &str = ".nika/originals/run";

/// A project with `file.txt`, removed when the test ends.
struct Project(PathBuf);

impl Project {
    fn holding(text: &str) -> Self {
        let n = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("nika-served-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&root).expect("project");
        let project = Self(root.canonicalize().expect("real path"));
        project.put("file.txt", text);
        project
    }

    fn put(&self, path: &str, text: &str) {
        std::fs::write(self.0.join(path), text).expect("file");
    }

    fn fs(&self) -> AnchoredFs {
        AnchoredFs::new(self.0.clone())
    }

    fn copy(&self, copy: &Path) -> String {
        std::fs::read_to_string(self.0.join(copy)).expect("copy")
    }

    /// The names in the staging directory, sorted.
    fn staged(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.0.join(STAGING))
            .expect("staging")
            .map(|entry| entry.expect("entry").file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// Make the copies impossible: a file stands where their folder goes.
    fn block_copies(&self) {
        std::fs::create_dir(self.0.join(".nika")).expect("state folder");
        self.put(".nika/originals", "not a folder");
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The ledger of a run that continues another one.
fn a_resumed_run() -> WriteOrigins {
    let origins = WriteOrigins::new(PathBuf::from(STAGING));
    origins.resumes();
    origins
}

/// The ledger of a resumed run whose journal answered a read of `path` with `text`.
fn read_as(path: &str, text: &str) -> WriteOrigins {
    let origins = a_resumed_run();
    origins.served("nika:read", &json!({ "path": path }), &json!(text));
    origins
}

/// One write of `path`, as the dispatcher makes it.
async fn write(origins: &WriteOrigins, project: &Project, path: &str, text: &str) {
    let fs = project.fs();
    origins.note(&fs, path).await.expect("the write may land");
    project.put(path, text);
    origins.tried(&fs, path, true).await;
    origins.wrote(&fs, path, None).await;
}

/// The bytes the served read never saw are copied before the write, whichever
/// way the workflow spells the file in the one and in the other, and once: a
/// later write of the run replaces its own bytes, under any spelling.
#[tokio::test]
async fn bytes_a_served_read_never_saw_are_copied_before_the_write() {
    let spellings = ["file.txt", "./file.txt", ".//file.txt", "sub/../file.txt"];
    for read in spellings {
        for path in spellings {
            let project = Project::holding("a person's");
            std::fs::create_dir(project.0.join("sub")).expect("sub");
            let origins = read_as(read, "as read");

            write(&origins, &project, path, "the run's").await;
            write(&origins, &project, "file.txt", "the run's again").await;
            write(&origins, &project, "sub/.././file.txt", "and again").await;

            let copy = Path::new(STAGING).join("1-file.txt");
            assert_eq!(origins.unseen(), [(path.to_owned(), copy.clone())]);
            assert_eq!(project.copy(&copy), "a person's", "{read} {path}");
            assert_eq!(
                origins.origin(path),
                Some(WriteOrigin::Existed { original: Ok(copy) })
            );
        }
    }
}

/// Rows of a loop look together: each finds what was recorded of its own file,
/// the first ones included, and only the corrected one is copied.
#[tokio::test]
async fn rows_that_look_together_each_find_their_own_file() {
    let project = Project::holding("as read");
    let origins = read_as("file.txt", "as read");
    let names: Vec<String> = (0..40).map(|row| format!("{row}.txt")).collect();
    for name in &names {
        project.put(
            name,
            if name == "7.txt" {
                "a person's"
            } else {
                "made"
            },
        );
        let args = json!({ "path": name, "content": "made" });
        origins.served("nika:write", &args, &json!(name));
    }

    let fs = project.fs();
    let (a, b, c, d) = tokio::join!(
        origins.note(&fs, "0.txt"),
        origins.note(&fs, "7.txt"),
        origins.note(&fs, "39.txt"),
        origins.note(&fs, "file.txt"),
    );

    assert_eq!([a, b, c, d], [const { Ok(()) }; 4]);
    let [(path, copy)] = &origins.unseen()[..] else {
        panic!("one copy: {:?}", origins.unseen());
    };
    assert_eq!(path, "7.txt");
    assert_eq!(project.copy(copy), "a person's");
}

/// A first task that changed nothing leaves the bytes to protect as they were:
/// the next one is protected by the same copy, whatever it calls the file.
#[tokio::test]
async fn a_task_that_changed_nothing_leaves_the_next_spelling_protected() {
    let project = Project::holding("a person's");
    let fs = project.fs();
    let origins = read_as("file.txt", "as read");
    origins.note(&fs, "file.txt").await.expect("may land");
    origins.tried(&fs, "file.txt", false).await;

    write(&origins, &project, "./file.txt", "the run's").await;

    let copy = Path::new(STAGING).join("1-file.txt");
    assert_eq!(origins.unseen(), [("./file.txt".to_owned(), copy.clone())]);
    assert_eq!(project.copy(&copy), "a person's");
    assert_eq!(project.staged(), ["1-file.txt", "1.json"]);
}

/// A folder reached through a link is one place too.
#[cfg(unix)]
#[tokio::test]
async fn a_file_reached_through_a_linked_folder_is_the_same_file() {
    let project = Project::holding("");
    std::fs::create_dir(project.0.join("real")).expect("folder");
    project.put("real/file.txt", "a person's");
    std::os::unix::fs::symlink("real", project.0.join("door")).expect("link");
    let origins = read_as("real/file.txt", "as read");

    write(&origins, &project, "door/file.txt", "the run's").await;

    let copy = Path::new(STAGING).join("1-file.txt");
    assert_eq!(
        origins.unseen(),
        [("door/file.txt".to_owned(), copy.clone())]
    );
    assert_eq!(project.copy(&copy), "a person's");
}

/// The file a resume put back, in which the earlier leg left `text`.
fn put_back(text: &str) -> CreatedFile {
    let digest = crate::data::hex_encode(&sha2::Sha256::digest(text.as_bytes()));
    CreatedFile::new(FileIdentity::new(1, 1, 1), 1).leaving(&digest)
}

/// A file corrected in the quarantine is the person's once put back: copied
/// before the first write, then the run's own. Untouched, it is the run's from
/// the start; and one whose digest no record holds may be either, so it is
/// copied too.
#[tokio::test]
async fn a_put_back_file_is_kept_when_a_person_corrected_it() {
    let copy = Path::new(STAGING).join("2-file.txt");
    let kept = vec![("./file.txt".to_owned(), copy.clone())];
    for (left, expected) in [
        (Some(put_back("the run's")), kept.clone()),
        (Some(put_back("corrected")), Vec::new()),
        (
            Some(CreatedFile::new(FileIdentity::new(1, 1, 1), 1)),
            kept.clone(),
        ),
        (None, kept),
    ] {
        let project = Project::holding("corrected");
        let origins = a_resumed_run();
        origins.adopt("./file.txt", left);

        write(&origins, &project, "./file.txt", "this leg's").await;
        write(&origins, &project, "./file.txt", "this leg's again").await;

        assert_eq!(origins.unseen(), expected, "{left:?}");
        if !expected.is_empty() {
            assert_eq!(project.copy(&copy), "corrected");
            // The record a crash of this leg would be settled from.
            let record = project.copy(&Path::new(STAGING).join("2.json"));
            let record: serde_json::Value = serde_json::from_str(&record).expect("a record");
            assert_eq!(
                record,
                json!({ "path": "./file.txt", "origin": "existed", "original": "2-file.txt" })
            );
        }
        let Some(WriteOrigin::Created { file: Some(file) }) = origins.origin("./file.txt") else {
            panic!("still the run's to quarantine");
        };
        assert_eq!(
            file.left_hex(),
            put_back("this leg's again").left_hex(),
            "a later leg knows this leg's bytes"
        );
    }
}

/// What the earlier leg's own edits made of the text it read is known, one
/// after the other; an edit of a text the run does not know teaches nothing.
#[tokio::test]
async fn the_runs_own_edits_are_known() {
    let edit = |find: &str, replace: &str| json!({ "path": "./file.txt", "find": find, "replace": replace, "count": 1 });
    let read = json!({ "path": "file.txt" });
    let edits = [edit("a", "b"), edit("b", "c")];
    for (standing, answered, known) in [
        ("c-a", "a-a", true),
        ("b-a", "a-a", true),
        ("a-a", "a-a", true),
        ("c-c", "a-a", false),
        ("c-a", "nothing to find", false),
    ] {
        let project = Project::holding(standing);
        let origins = a_resumed_run();
        origins.served("nika:read", &read, &json!(answered));
        for args in &edits {
            origins.served("nika:edit", args, &json!("./file.txt"));
        }

        write(&origins, &project, "file.txt", "the run's").await;

        assert_eq!(origins.unseen().is_empty(), known, "{standing} {answered}");
    }
}

/// A removal destroys what stands there as a write does: other bytes than the
/// served read's are copied first, the run's own go in silence, and a removal
/// that changed nothing is not said.
#[tokio::test]
async fn a_removed_file_is_kept_when_the_run_does_not_know_it() {
    let copy = Path::new(STAGING).join("1-file.txt");
    let kept = [("./file.txt".to_owned(), copy.clone())];
    for (standing, expected) in [("a person's", &kept[..]), ("as read", &[])] {
        let project = Project::holding(standing);
        let fs = project.fs();
        let origins = read_as("file.txt", "as read");
        origins
            .note_unseen(&fs, "./file.txt", true)
            .await
            .expect("may go");
        origins.tried(&fs, "./file.txt", false).await;
        assert_eq!(origins.unseen(), [], "{standing}: it still stands");

        origins
            .note_unseen(&fs, "./file.txt", true)
            .await
            .expect("may go");
        std::fs::remove_file(project.0.join("file.txt")).expect("removed");
        origins.tried(&fs, "./file.txt", false).await;

        assert_eq!(origins.unseen(), expected, "{standing}");
        assert_eq!(origins.origin("./file.txt"), None, "no write of the run");
        write(&origins, &project, "file.txt", "the run's").await;
        assert_eq!(origins.unseen(), expected, "{standing}: written again");
    }
    let project = Project::holding("a person's");
    project.block_copies();
    let origins = read_as("file.txt", "as read");
    assert!(
        (origins.note_unseen(&project.fs(), "file.txt", true).await).is_err(),
        "no copy, no removal"
    );
}

/// What the run knows of the file is nothing to keep: the text it was served,
/// the binary form of a read, and what a served write left there after it.
#[tokio::test]
async fn bytes_the_run_knows_are_not_kept_apart() {
    let bytes = json!({ "bytes_base64": crate::data::base64_encode(b"known"), "len": 5 });
    let read = json!({ "path": "file.txt" });
    let wrote = json!({ "path": "file.txt", "content": "known" });
    for calls in [
        vec![("nika:read", &read, json!("known"))],
        vec![("nika:read", &read, bytes)],
        vec![
            ("nika:read", &read, json!("before")),
            ("nika:write", &wrote, json!("file.txt")),
        ],
    ] {
        let project = Project::holding("known");
        let origins = a_resumed_run();
        for (tool, args, output) in &calls {
            origins.served(tool, args, output);
        }

        write(&origins, &project, "file.txt", "the run's").await;

        assert_eq!(origins.unseen(), [], "{calls:?}");
    }
}

/// A file the earlier leg wrote is watched although no read of it was served:
/// what stands there since is copied, for a person may have corrected it while
/// the run waited for them. It is the run's own while it holds what the served
/// write left, and what a served edit made of that.
#[tokio::test]
async fn a_path_the_run_wrote_is_watched_with_no_read_of_it() {
    let wrote = json!({ "path": "file.txt", "content": "as written" });
    let edited = json!({ "path": "./file.txt", "find": "written", "replace": "edited" });
    let copy = Path::new(STAGING).join("1-file.txt");
    let kept = [("file.txt".to_owned(), copy.clone())];
    for (standing, expected) in [
        ("a person's", &kept[..]),
        ("as written", &[]),
        ("as edited", &[]),
    ] {
        let project = Project::holding(standing);
        let origins = a_resumed_run();
        origins.served("nika:write", &wrote, &json!("file.txt"));
        origins.served("nika:edit", &edited, &json!("./file.txt"));

        write(&origins, &project, "file.txt", "this leg's").await;
        write(&origins, &project, "file.txt", "this leg's again").await;

        assert_eq!(origins.unseen(), expected, "{standing}");
        if !expected.is_empty() {
            assert_eq!(project.copy(&copy), standing);
        }
    }
}

/// A put-back file whose digest no record holds (it is over the copy bound, or
/// an earlier release moved it) is told by the served write that made it.
#[tokio::test]
async fn a_put_back_file_with_no_digest_is_told_by_the_write_that_made_it() {
    let wrote = json!({ "path": "file.txt", "content": "as written" });
    for (standing, kept) in [("corrected", 1), ("as written", 0)] {
        let project = Project::holding(standing);
        let origins = a_resumed_run();
        let moved = CreatedFile::new(FileIdentity::new(1, 1, 1), 1);
        origins.adopt("file.txt", Some(moved));
        origins.served("nika:write", &wrote, &json!("file.txt"));

        write(&origins, &project, "file.txt", "this leg's").await;

        let copies: Vec<String> = (origins.unseen().iter())
            .map(|(_, copy)| project.copy(copy))
            .collect();
        assert_eq!(copies, vec![standing; kept]);
    }
}

/// One rule whoever wrote the file before: a task that runs again, a row of a
/// `for_each:` that stopped half way, a task that only edited it. The journal
/// tells the run no bytes of it, so what stands there is copied before the first
/// write, once.
#[tokio::test]
async fn a_file_the_lineage_recorded_nothing_of_is_copied_before_a_write() {
    let args = json!({ "path": "file.txt", "content": "as written" });
    let edit = json!({ "path": "file.txt", "find": "x", "replace": "y" });
    let copy = Path::new(STAGING).join("1-file.txt");
    for served in [
        None,
        Some(("nika:edit", edit)),
        Some(("nika:hash", args)),
        Some(("nika:read", json!({ "path": "other.txt" }))),
    ] {
        let project = Project::holding("a person's");
        let origins = a_resumed_run();
        if let Some((tool, args)) = &served {
            origins.served(tool, args, &json!("as read"));
        }

        write(&origins, &project, "file.txt", "the run's").await;
        write(&origins, &project, "./file.txt", "the run's again").await;

        assert_eq!(
            origins.unseen(),
            [("file.txt".to_owned(), copy.clone())],
            "{served:?}"
        );
        assert_eq!(project.copy(&copy), "a person's", "{served:?}");
    }
}

/// What is no news is not copied apart: the very words the task writes again,
/// even once the run changes them later, what this run read itself, what the
/// resume copied when it started; nor anything in a run that continues none.
#[tokio::test]
async fn a_resumed_run_says_nothing_of_what_it_knows() {
    let copied = crate::data::hex_encode(&sha2::Sha256::digest("as it stands"));
    let fresh = WriteOrigins::new(PathBuf::from(STAGING));
    let has_read = a_resumed_run();
    has_read.has_read("./file.txt", &json!("as it stands"));
    let has_a_copy = a_resumed_run();
    has_a_copy.copied("file.txt", &copied);
    for (origins, first) in [
        (a_resumed_run(), "as it stands"),
        (fresh, "the run's"),
        (has_read, "the run's"),
        (has_a_copy, "the run's"),
    ] {
        let project = Project::holding("as it stands");
        write(&origins, &project, "file.txt", first).await;
        write(&origins, &project, "file.txt", "the run's again").await;
        assert_eq!(origins.unseen(), [], "{first}");
    }

    let project = Project::holding("changed after it was read");
    let origins = a_resumed_run();
    origins.has_read("file.txt", &json!("as it stands"));
    write(&origins, &project, "file.txt", "the run's").await;
    assert_eq!(origins.unseen().len(), 1, "other bytes than the ones read");
}

/// A file the lineage recorded nothing of holds no task back: it is removed as
/// the workflow asks, with no copy of it left behind, and written over where no
/// copy can be made.
#[tokio::test]
async fn a_file_the_lineage_recorded_nothing_of_refuses_nothing() {
    let project = Project::holding("a person's");
    let origins = a_resumed_run();
    let fs = project.fs();
    origins
        .note_unseen(&fs, "file.txt", true)
        .await
        .expect("may go");
    assert!(!project.0.join(STAGING).exists(), "no copy");

    project.block_copies();
    write(&origins, &project, "file.txt", "the run's").await;
    assert_eq!(origins.unseen(), []);
    let [(path, why)] = &origins.uncopied()[..] else {
        panic!("said once: {:?}", origins.uncopied());
    };
    assert_eq!(path, "file.txt");
    let original = Err(why.clone());
    let origin = Some(WriteOrigin::Existed { original });
    assert_eq!(origins.origin("file.txt"), origin, "the same cause");
}

/// Bytes that have no copy are said once a write took their place, not while
/// they still stand there: after a task that failed, or wrote them again. A file
/// nobody could read is told by whether the write landed.
#[tokio::test]
async fn bytes_with_no_copy_are_said_only_once_they_are_gone() {
    let project = Project::holding("a person's");
    project.block_copies();
    let fs = project.fs();
    let origins = a_resumed_run();
    origins.note(&fs, "file.txt").await.expect("may land");
    origins.tried(&fs, "file.txt", false).await;
    assert_eq!(origins.uncopied(), [], "the task failed");
    write(&origins, &project, "file.txt", "a person's").await;
    assert_eq!(origins.uncopied(), [], "the same bytes");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let project = Project::holding("a person's");
        let file = project.0.join("file.txt");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o000)).expect("locked");
        if std::fs::read(&file).is_ok() {
            return; // root reads it all the same
        }
        let fs = project.fs();
        let origins = a_resumed_run();
        origins.note(&fs, "file.txt").await.expect("may land");
        origins.tried(&fs, "file.txt", false).await;
        assert_eq!(origins.uncopied(), [], "unread, and the task failed");
        origins.note(&fs, "file.txt").await.expect("may land");
        origins.tried(&fs, "file.txt", true).await;
        origins.wrote(&fs, "file.txt", None).await;
        let paths: Vec<String> = (origins.uncopied().into_iter())
            .map(|(path, _)| path)
            .collect();
        assert_eq!(paths, ["file.txt"], "unread, and written over");
    }
}

/// A write that never landed replaced nothing, so nothing is said of it; one
/// cut short may have, so its copy is kept; the next one that lands counts.
#[tokio::test]
async fn only_a_write_that_landed_or_was_cut_short_counts() {
    let project = Project::holding("a person's");
    let fs = project.fs();
    let origins = read_as("file.txt", "as read");
    let copy = Path::new(STAGING).join("1-file.txt");
    let kept = [("file.txt".to_owned(), copy.clone())];

    origins.note(&fs, "file.txt").await.expect("may land");
    assert_eq!(origins.unseen(), kept, "until the write answers");
    origins.tried(&fs, "file.txt", false).await;
    assert_eq!(origins.unseen(), [], "the file still holds its bytes");

    write(&origins, &project, "file.txt", "the run's").await;
    assert_eq!(origins.unseen(), kept);
    assert_eq!(project.copy(&copy), "a person's");
}

/// Where no copy can be made, the write is refused and the file is still
/// watched: the next try is refused too.
#[tokio::test]
async fn a_write_is_refused_while_no_copy_can_be_made() {
    let project = Project::holding("a person's");
    project.block_copies();
    let fs = project.fs();
    let origins = read_as("file.txt", "as read");

    for _ in 0..2 {
        assert!(origins.note(&fs, "file.txt").await.is_err());
    }
    assert_eq!(origins.origin("file.txt"), None, "the run wrote nothing");
    assert_eq!(origins.unseen(), []);

    let known = read_as("file.txt", "a person's");
    known
        .note(&fs, "file.txt")
        .await
        .expect("the run knows these bytes: its write needs no copy");
}

/// A write replaces a link, never the file it leads to: there is nothing to
/// copy, and nothing to refuse.
#[cfg(unix)]
#[tokio::test]
async fn a_link_at_the_path_is_written_over_as_before() {
    let project = Project::holding("a person's");
    std::os::unix::fs::symlink("file.txt", project.0.join("door.txt")).expect("link");
    let origins = read_as("door.txt", "as read");

    origins
        .note(&project.fs(), "door.txt")
        .await
        .expect("may land");

    assert_eq!(origins.unseen(), []);
}

/// A child workflow's writes are the root run's to name, however deep the
/// call, and what stood there is copied like for its own, unless a child read
/// it first: the child's files are no debt of the run.
#[tokio::test]
async fn a_child_names_its_writes_to_the_run_and_keeps_what_was_never_seen() {
    let project = Project::holding("a person's");
    project.put("plain.txt", "another file");
    project.put("read.txt", "as the child read it");
    let root = Arc::new(read_as("file.txt", "as read"));
    let child = Arc::new(WriteOrigins::of_child(&root));
    let grandchild = WriteOrigins::of_child(&child);

    child.has_read("read.txt", &json!("as the child read it"));
    write(&grandchild, &project, "read.txt", "the grandchild's").await;
    write(&grandchild, &project, "file.txt", "the grandchild's").await;
    write(&child, &project, "plain.txt", "the child's").await;

    assert_eq!(root.children(), ["file.txt", "plain.txt", "read.txt"]);
    assert_eq!(child.children(), Vec::<String>::new());
    let kept = [("file.txt", "a person's"), ("plain.txt", "another file")];
    assert_eq!(root.unseen().len(), kept.len());
    for (n, ((path, copy), (name, text))) in root.unseen().iter().zip(kept).enumerate() {
        assert_eq!(path, name);
        assert_eq!(copy, &Path::new(STAGING).join(format!("{}-{name}", n + 1)));
        assert_eq!(project.copy(copy), text);
    }
    assert_eq!(root.origin("plain.txt"), None);
    assert_eq!(
        project.staged(),
        ["1-file.txt", "1.json", "2-plain.txt", "2.json"],
        "nothing of read.txt"
    );

    write(&root, &project, "own.txt", "the run's").await;
    for (record, child) in [("1.json", true), ("2.json", true), ("3.json", false)] {
        let text = project.copy(&Path::new(STAGING).join(record));
        let record_of: serde_json::Value = serde_json::from_str(&text).expect("JSON");
        assert_eq!(record_of["child"] == true, child, "{record}: {text}");
    }
}

/// What a resume put back is told apart from what the run wrote, in order.
#[test]
fn the_files_a_resume_put_back_are_listed() {
    let origins = a_resumed_run();
    for path in ["b.txt", "a.txt", "b.txt"] {
        origins.adopt(path, None);
    }
    assert_eq!(origins.adopted(), ["b.txt", "a.txt"]);
}
