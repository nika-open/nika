// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The ledger over the REAL filesystem: the copy reads through the
//! backend's pin, which `MockFs` does not have.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use nika_fs::TokioFs;

use super::*;

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

/// A unique scratch directory, removed when the test ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let n = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("nika-write-origins-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&root).expect("scratch");
        // The real path, as a project root is: a staging folder is reached through no link.
        Self(root.canonicalize().expect("real path"))
    }

    fn path(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[tokio::test]
async fn a_new_path_is_created_and_an_existing_file_keeps_its_original() {
    let scratch = Scratch::new();
    let notes = scratch.path("notes.md");
    std::fs::write(&notes, "my own notes").expect("seed");
    let report = scratch.path("report.md");
    let origins = WriteOrigins::new(scratch.0.join("staging"));

    origins.note(&TokioFs, &notes).await.expect("noted");
    origins.note(&TokioFs, &report).await.expect("noted");

    assert_eq!(
        origins.origin(&report),
        Some(WriteOrigin::Created { file: None })
    );
    let Some(WriteOrigin::Existed { original: Ok(copy) }) = origins.origin(&notes) else {
        panic!(
            "an existing file keeps its original: {:?}",
            origins.origin(&notes)
        );
    };
    assert!(copy.starts_with(origins.staging()), "{}", copy.display());
    assert_eq!(
        std::fs::read_to_string(&copy).expect("copy"),
        "my own notes"
    );
    assert_eq!(origins.origin(&scratch.path("never.md")), None);
}

#[tokio::test]
async fn the_first_sighting_decides() {
    // The run creates a file, then edits it: it stays a file the run
    // created, never mistaken for a person's own.
    let scratch = Scratch::new();
    let draft = scratch.path("draft.md");
    let origins = WriteOrigins::new(scratch.0.join("staging"));

    origins.note(&TokioFs, &draft).await.expect("noted");
    std::fs::write(&draft, "written by the run").expect("write");
    origins.note(&TokioFs, &draft).await.expect("noted");

    assert_eq!(
        origins.origin(&draft),
        Some(WriteOrigin::Created { file: None })
    );
    assert_eq!(
        staged(&scratch),
        ["1.json"],
        "no copy for a file the run created, only its one record"
    );
}

/// The file names under the scratch's staging directory, sorted.
fn staged(scratch: &Scratch) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(scratch.0.join("staging"))
        .map(|dir| {
            dir.filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// A staged record, parsed.
fn record(scratch: &Scratch, number: usize) -> serde_json::Value {
    let bytes = std::fs::read(scratch.0.join("staging").join(format!("{number}.json")))
        .expect("the record");
    serde_json::from_slice(&bytes).expect("a JSON record")
}

/// Each first sighting leaves its record before the run writes: the path,
/// what stood there, and the copy that holds a person's original bytes. A
/// run killed before its teardown leaves exactly this for a later run.
#[tokio::test]
async fn each_first_sighting_leaves_a_record_beside_its_copy() {
    let scratch = Scratch::new();
    let notes = scratch.path("notes.md");
    std::fs::write(&notes, "my own notes").expect("seed");
    let report = scratch.path("report.md");
    let origins = WriteOrigins::new(scratch.0.join("staging"));

    origins.note(&TokioFs, &notes).await.expect("noted");
    origins.note(&TokioFs, &report).await.expect("noted");

    assert_eq!(staged(&scratch), ["1-notes.md", "1.json", "2.json"]);
    assert_eq!(
        record(&scratch, 1),
        serde_json::json!({ "path": notes, "origin": "existed", "original": "1-notes.md" })
    );
    assert_eq!(
        record(&scratch, 2),
        serde_json::json!({ "path": report, "origin": "created" })
    );
}

/// A file a resume put back counts as created by the resumed run, unless
/// the run already met the path: the first sighting still decides.
#[tokio::test]
async fn an_adopted_path_counts_as_created_unless_already_seen() {
    let scratch = Scratch::new();
    let notes = scratch.path("notes.md");
    std::fs::write(&notes, "my own notes").expect("seed");
    let origins = WriteOrigins::new(scratch.0.join("staging"));

    origins.adopt("report.md", None);
    origins.note(&TokioFs, &notes).await.expect("noted");
    origins.adopt(&notes, None);

    assert_eq!(
        origins.origin("report.md"),
        Some(WriteOrigin::Created { file: None })
    );
    assert!(
        matches!(origins.origin(&notes), Some(WriteOrigin::Existed { .. })),
        "{:?}",
        origins.origin(&notes)
    );
    assert_eq!(
        staged(&scratch),
        ["2-notes.md", "2.json"],
        "an adoption stages nothing"
    );
}

/// A created file's record gains the sha256 of the bytes its last write
/// left; a person's file needs none (it is never moved).
#[tokio::test]
async fn a_created_files_record_carries_the_digest_of_its_last_write() {
    use sha2::Digest as _;
    let digest = |text: &str| crate::data::hex_encode(&sha2::Sha256::digest(text.as_bytes()));
    let scratch = Scratch::new();
    let notes = scratch.path("notes.md");
    std::fs::write(&notes, "my own notes").expect("seed");
    let report = scratch.path("report.md");
    let origins = WriteOrigins::new(scratch.0.join("staging"));

    origins.note(&TokioFs, &report).await.expect("noted");
    std::fs::write(&report, "first draft").expect("write");
    origins.wrote(&TokioFs, &report, None).await;
    assert_eq!(
        record(&scratch, 1)["sha256"],
        serde_json::json!(digest("first draft"))
    );
    {
        use std::os::unix::fs::MetadataExt as _;
        let meta = std::fs::metadata(&report).expect("meta");
        assert_eq!(record(&scratch, 1)["inode"], serde_json::json!(meta.ino()));
        assert_eq!(record(&scratch, 1)["len"], serde_json::json!(11));
        let Some(WriteOrigin::Created { file: Some(known) }) = origins.origin(&report) else {
            panic!(
                "the file the run created is known: {:?}",
                origins.origin(&report)
            );
        };
        assert_eq!(
            (known.identity.device, known.identity.inode, known.len),
            (meta.dev(), meta.ino(), 11)
        );
    }
    std::fs::write(&report, "the report").expect("write again");
    origins.wrote(&TokioFs, &report, None).await;
    assert_eq!(
        record(&scratch, 1)["sha256"],
        serde_json::json!(digest("the report"))
    );

    origins.note(&TokioFs, &notes).await.expect("noted");
    std::fs::write(&notes, "edited by the run").expect("edit");
    origins.wrote(&TokioFs, &notes, None).await;
    assert!(
        record(&scratch, 2).get("sha256").is_none(),
        "a person's file has no digest"
    );
}

#[tokio::test]
async fn an_original_that_cannot_be_copied_is_stated_never_a_gate() {
    let scratch = Scratch::new();
    let folder = scratch.path("folder");
    std::fs::create_dir_all(&folder).expect("dir");
    let origins = WriteOrigins::new(scratch.0.join("staging"));

    origins.note(&TokioFs, &folder).await.expect("noted");

    assert!(
        matches!(
            origins.origin(&folder),
            Some(WriteOrigin::Existed { original: Err(reason) }) if reason.contains("regular file")
        ),
        "{:?}",
        origins.origin(&folder)
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_symlinked_name_is_never_followed_for_the_copy() {
    // The copy reads through the pin: a name that is a symlink to a file
    // elsewhere is not copied into the project's staging directory.
    let scratch = Scratch::new();
    let elsewhere = scratch.path("elsewhere.txt");
    std::fs::write(&elsewhere, "not the run's to copy").expect("seed");
    let link = scratch.path("link.txt");
    std::os::unix::fs::symlink(&elsewhere, &link).expect("symlink");
    let origins = WriteOrigins::new(scratch.0.join("staging"));

    origins.note(&TokioFs, &link).await.expect("noted");

    assert!(
        matches!(
            origins.origin(&link),
            Some(WriteOrigin::Existed { original: Err(_) })
        ),
        "{:?}",
        origins.origin(&link)
    );
    assert_eq!(
        staged(&scratch),
        ["1.json"],
        "nothing was copied, only the record"
    );
    assert!(record(&scratch, 1).get("original").is_none());
}

/// The permission bits of `path`.
#[cfg(unix)]
fn bits(path: &std::path::Path) -> u32 {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::metadata(path).expect("stat").permissions().mode() & 0o7777
}

/// As a run stages them: a relative staging directory under a project whose path holds a link,
/// its `.nika` there or not. The copy exists, `0600` in a `0700` folder, whatever the original's
/// bits and whichever entry makes the folder.
#[cfg(unix)]
#[tokio::test]
async fn an_original_is_kept_0600_in_a_0700_folder_also_through_a_link() {
    use std::os::unix::fs::PermissionsExt as _;
    for (made, created_first, linked) in [
        (false, false, false),
        (false, false, true),
        (true, false, true),
        (true, true, true),
        (false, true, false),
    ] {
        let scratch = Scratch::new();
        let real = scratch.0.join("real");
        std::fs::create_dir_all(&real).expect("project");
        if made {
            std::fs::create_dir_all(real.join(".nika")).expect("state folder");
        }
        let root = if linked {
            let door = scratch.0.join("door");
            std::os::unix::fs::symlink(&real, &door).expect("link");
            door
        } else {
            real.clone()
        };
        let fs = nika_fs::AnchoredFs::new(root);
        let staging = std::path::Path::new(".nika/originals/run");
        let origins = WriteOrigins::new(staging.to_path_buf());
        if created_first {
            origins.note(&fs, "report.md").await.expect("noted");
        }
        for mode in [0o600, 0o644, 0o755] {
            let case = format!("{made} {created_first} {linked} {mode:o}");
            let name = format!("notes-{mode:o}.md");
            let notes = real.join(&name);
            std::fs::write(&notes, "my own notes").expect("seed");
            std::fs::set_permissions(&notes, std::fs::Permissions::from_mode(mode)).expect("mode");
            origins.note(&fs, &name).await.expect("noted");

            let Some(WriteOrigin::Existed { original: Ok(copy) }) = origins.origin(&name) else {
                panic!("{case}: {:?}", origins.origin(&name));
            };
            assert!(copy.starts_with(staging), "{case}: {}", copy.display());
            let copy = real.join(copy);
            assert_eq!(
                std::fs::read_to_string(&copy).expect("copy"),
                "my own notes",
                "{case}"
            );
            assert_eq!(bits(&copy), 0o600, "{case}");
            let kept = copy
                .file_name()
                .expect("name")
                .to_string_lossy()
                .into_owned();
            let number = kept.split('-').next().expect("number");
            let record = copy.with_file_name(format!("{number}.json"));
            assert_eq!(bits(&record), 0o600, "{case}: the record");
            assert_eq!(bits(&real.join(staging)), 0o700, "{case}");
            assert_eq!(bits(&notes), mode, "{case}: the original is as it was");
        }
    }
}

/// A write marked `keep_on_failure: true` leaves the digest of its bytes on
/// the created file; any later write of the path clears it (#2480): the file
/// is the run's report only while its last write was the marked one.
#[tokio::test]
async fn only_the_last_write_decides_whether_a_file_is_the_report() {
    let scratch = Scratch::new();
    let report = scratch.path("report.csv");
    let origins = WriteOrigins::new(scratch.0.join("staging"));
    let digest = [7_u8; 32];
    let report_of = |origins: &WriteOrigins| match origins.origin(&report) {
        Some(WriteOrigin::Created { file: Some(known) }) => known.report,
        other => panic!("the file the run created is known: {other:?}"),
    };

    origins.note(&TokioFs, &report).await.expect("noted");
    std::fs::write(&report, "the rejects").expect("write");
    origins.wrote(&TokioFs, &report, Some(digest)).await;
    assert_eq!(
        report_of(&origins),
        Some(digest),
        "the marked write is the report"
    );

    std::fs::write(&report, "the rows a refused run withholds").expect("overwrite");
    origins.wrote(&TokioFs, &report, None).await;
    assert_eq!(
        report_of(&origins),
        None,
        "a later unmarked write clears it"
    );
}

/// A folder of originals an earlier release left `0755` takes a run's own folder, `0700`, with
/// its copy and its record `0600`; the folder itself stays as it was.
#[cfg(unix)]
#[tokio::test]
async fn an_originals_folder_already_there_takes_a_private_run_folder() {
    use std::os::unix::fs::PermissionsExt as _;
    let scratch = Scratch::new();
    let originals = scratch.0.join(".nika/originals");
    std::fs::create_dir_all(&originals).expect("originals");
    std::fs::set_permissions(&originals, std::fs::Permissions::from_mode(0o755)).expect("mode");
    std::fs::write(scratch.0.join("notes.md"), "my own notes").expect("seed");
    let fs = nika_fs::AnchoredFs::new(scratch.0.clone());
    let origins = WriteOrigins::new(".nika/originals/run".into());

    origins.note(&fs, "notes.md").await.expect("noted");
    origins.note(&fs, "report.md").await.expect("noted");

    assert_eq!(bits(&originals), 0o755);
    assert_eq!(bits(&originals.join("run")), 0o700);
    for name in ["1-notes.md", "1.json", "2.json"] {
        assert_eq!(bits(&originals.join("run").join(name)), 0o600, "{name}");
    }
}

/// A link at `.nika` or at its originals folder is never followed: nothing lands where it leads,
/// and the origin says the original was not kept.
#[cfg(unix)]
#[tokio::test]
async fn a_link_in_the_staging_path_is_never_followed() {
    for at in [".nika", ".nika/originals"] {
        let scratch = Scratch::new();
        let elsewhere = scratch.0.join("elsewhere");
        let project = scratch.0.join("project");
        let link = project.join(at);
        std::fs::create_dir_all(&elsewhere).expect("elsewhere");
        std::fs::create_dir_all(link.parent().expect("parent")).expect("project");
        std::os::unix::fs::symlink(&elsewhere, &link).expect("link");
        std::fs::write(project.join("notes.md"), "my own notes").expect("seed");
        let fs = nika_fs::AnchoredFs::new(project);
        let origins = WriteOrigins::new(".nika/originals/run".into());

        origins.note(&fs, "notes.md").await.expect("noted");
        origins.note(&fs, "report.md").await.expect("noted");

        assert!(
            matches!(
                origins.origin("notes.md"),
                Some(WriteOrigin::Existed { original: Err(_) })
            ),
            "{at}: {:?}",
            origins.origin("notes.md")
        );
        assert_eq!(
            std::fs::read_dir(&elsewhere).expect("list").count(),
            0,
            "{at}"
        );
    }
}

/// The host's file system, that names each entry it was asked to wait for.
#[derive(Default)]
struct Waits(Mutex<Vec<String>>);

impl FsReadDyn for Waits {
    async fn read(&self, path: &Path) -> Result<Bytes, FsError> {
        TokioFs.read(path).await
    }

    async fn read_to_string(&self, path: &Path) -> Result<String, FsError> {
        TokioFs.read_to_string(path).await
    }

    async fn exists(&self, path: &Path) -> bool {
        TokioFs.exists(path).await
    }

    async fn canonicalize(&self, path: &Path) -> Result<PathBuf, FsError> {
        TokioFs.canonicalize(path).await
    }

    async fn read_pinned(&self, path: &Path) -> Result<Bytes, FsError> {
        TokioFs.read_pinned(path).await
    }
}

impl FsMetaDyn for Waits {
    async fn metadata(&self, path: &Path) -> Result<nika_kernel::fs::FileMetadata, FsError> {
        TokioFs.metadata(path).await
    }
}

impl FsWriteDyn for Waits {
    async fn write(&self, path: &Path, contents: &[u8]) -> Result<(), FsError> {
        TokioFs.write(path, contents).await
    }

    async fn create_dir_all(&self, path: &Path) -> Result<(), FsError> {
        TokioFs.create_dir_all(path).await
    }

    async fn remove_file(&self, path: &Path) -> Result<(), FsError> {
        TokioFs.remove_file(path).await
    }

    async fn write_in_folder(
        &self,
        folder: &Path,
        name: &str,
        contents: &[u8],
        exclusive: bool,
    ) -> Result<(), FsError> {
        self.0.lock().expect("waits").push(name.to_owned());
        TokioFs
            .write_in_folder(folder, name, contents, exclusive)
            .await
    }

    async fn write_in_folder_unsynced(
        &self,
        folder: &Path,
        name: &str,
        contents: &[u8],
    ) -> Result<(), FsError> {
        TokioFs
            .write_in_folder_unsynced(folder, name, contents)
            .await
    }
}

/// A run that creates many files does not wait for the disk at each of them: its first record
/// waits, and so do every copy of a person's file and its record, without which the copy names
/// no original; the later records do not. All are written. A resumed run that writes over what its
/// earlier leg left there replaces no person's file: its record does not wait either.
#[tokio::test]
async fn only_the_first_record_and_a_persons_file_wait_for_the_disk() {
    let scratch = Scratch::new();
    let origins = WriteOrigins::new(scratch.0.join("staging"));
    let fs = Waits::default();

    for name in ["one.md", "two.md", "three.md"] {
        let path = scratch.path(name);
        origins.note(&fs, &path).await.expect("noted");
        std::fs::write(&path, name).expect("write");
        origins.wrote(&fs, &path, None).await;
    }
    let notes = scratch.path("notes.md");
    std::fs::write(&notes, "my own notes").expect("seed");
    origins.note(&fs, &notes).await.expect("noted");

    let waited = |fs: &Waits| std::mem::take(&mut *fs.0.lock().expect("waits"));
    assert_eq!(waited(&fs), ["1.json", "4-notes.md", "4.json"]);
    assert_eq!(
        staged(&scratch),
        ["1.json", "2.json", "3.json", "4-notes.md", "4.json"]
    );
    for (number, name) in [(1, "one.md"), (2, "two.md"), (3, "three.md")] {
        let digest = crate::data::hex_encode(&sha2::Sha256::digest(name.as_bytes()));
        assert_eq!(
            record(&scratch, number)["sha256"],
            serde_json::json!(digest),
            "{name}: its last write is on its record"
        );
    }

    let resumed = WriteOrigins::new(scratch.0.join("staging-of-the-next"));
    resumed.resumes();
    for name in ["one.md", "two.md"] {
        let path = scratch.path(name);
        let args = serde_json::json!({ "path": path, "content": name });
        resumed.served("nika:write", &args, &serde_json::json!(path));
        resumed.note(&fs, &path).await.expect("noted");
    }
    resumed.note(&fs, &notes).await.expect("noted");
    assert_eq!(
        waited(&fs),
        ["1-one.md", "2-two.md", "3-notes.md", "3.json"]
    );
}
