// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The session folder's read against real files under a home of the test's own (spec 02
//! §Harness images): which entries are new, which are images, what is never opened, where the
//! read stops, and what its record says (spec 17 §Harness image folder reads).

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use nika_kernel::ai::harness::{
    DeclaredImages, FolderReadState, FolderSkip, FolderSkipReason, HarnessFolderRead, HarnessImage,
    HarnessPromptImage,
};

use super::{IMAGE_MAX_BYTES, SessionFolder, digest, plain_component};

const BRAIN: &str = ".gemini/antigravity-cli/brain";
const ID: &str = "00000000-0000-4000-8000-000000000033";

/// A whole baseline JPEG, 5×7, whose scan holds `seed` (so each seed has its own digest).
pub(crate) fn jpeg(seed: u8) -> Vec<u8> {
    let mut bytes = [0xFF_u8, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x4A, 0x46].to_vec();
    bytes.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x00, 0x07, 0x00, 0x05]);
    bytes.extend_from_slice(&[0x01, 0x01, 0x11, 0x00]);
    bytes.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00]);
    bytes.extend_from_slice(&[0x12, seed, 0xFF, 0x00, 0x34]);
    bytes.extend_from_slice(&[0xFF, 0xD9]);
    bytes
}

/// A whole 2×3 PNG.
fn png() -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    bytes.extend_from_slice(&2_u32.to_be_bytes());
    bytes.extend_from_slice(&3_u32.to_be_bytes());
    bytes.extend_from_slice(&[8, 2, 0, 0, 0, 0, 0, 0, 0]);
    bytes.extend_from_slice(b"\0\0\0\0IEND\0\0\0\0");
    bytes
}

/// A home of the test's own and the antigravity folder rule under it.
fn seat_home() -> (tempfile::TempDir, SessionFolder) {
    let home = tempfile::tempdir().expect("home");
    let folder = SessionFolder {
        seat: "antigravity".to_owned(),
        home: home.path().to_path_buf(),
        below_home: BRAIN,
    };
    (home, folder)
}

/// The session's folder under `home`, created.
fn brain(home: &Path) -> PathBuf {
    let dir = home.join(BRAIN).join(ID);
    std::fs::create_dir_all(&dir).expect("brain");
    dir
}

/// Write `bytes` at `path`, then set its time `offset` from now (negative: in the past).
fn write_at(path: &Path, bytes: &[u8], offset: i64) {
    std::fs::write(path, bytes).expect("write");
    let now = SystemTime::now();
    let at = if offset >= 0 {
        now + Duration::from_secs(offset.unsigned_abs())
    } else {
        now - Duration::from_secs(offset.unsigned_abs())
    };
    let file = std::fs::File::options()
        .write(true)
        .open(path)
        .expect("open");
    file.set_modified(at).expect("time");
}

/// Spec 17's invariants, which every record holds.
fn holds_the_invariants(read: &HarnessFolderRead) {
    assert_eq!(
        read.images + read.not_examined + read.skipped.len() + read.skipped_more,
        read.new_entries,
        "{read:?}"
    );
    assert!(read.listed >= read.new_entries + read.stale, "{read:?}");
    assert!(read.skipped.len() <= HarnessFolderRead::MAX_SKIPPED);
    if read.state != FolderReadState::Read {
        assert_eq!(
            (read.listed, read.new_entries, read.stale, read.images),
            (0, 0, 0, 0)
        );
        assert_eq!((read.not_examined, read.skipped_more), (0, 0));
        assert!(read.skipped.is_empty());
    }
    let record = read.record().to_string();
    assert!(
        !record.contains(ID) && !record.contains(BRAIN) && !record.contains("/private/"),
        "no session id, folder or home in the record: {record}"
    );
}

fn read(
    folder: &SessionFolder,
    before: &super::Before,
    declared: DeclaredImages,
) -> (HarnessFolderRead, Vec<HarnessImage>) {
    let (read, images) = folder.read(ID, before, declared, &[], &[]);
    holds_the_invariants(&read);
    (read, images)
}

/// A JPEG the turn wrote becomes an image of the task: its bytes as read, its type from the
/// bytes, its digest, and the entry it came from; the record counts one new entry and one image.
#[test]
fn a_jpeg_the_turn_wrote_becomes_an_image() {
    let (home, folder) = seat_home();
    let dir = brain(home.path());
    let before = folder.before(ID);
    let bytes = jpeg(1);
    std::fs::write(dir.join("red_paper_boat.jpg"), &bytes).expect("drawn");
    let (record, images) = read(&folder, &before, DeclaredImages::Save);
    assert_eq!(
        record.record(),
        serde_json::json!({"schema": "nika/harness-image-folder@1", "seat": "antigravity",
            "state": "read", "listed": 1, "new_entries": 1, "stale": 0, "images": 1,
            "not_examined": 0, "skipped": [], "skipped_more": 0})
    );
    let [image] = images.as_slice() else {
        panic!("one image: {images:?}");
    };
    assert_eq!(
        image.data.as_deref(),
        Some(bytes.as_slice()),
        "the bytes as read"
    );
    assert_eq!(image.mime_type.as_deref(), Some("image/jpeg"));
    assert_eq!(image.received_bytes, Some(bytes.len() as u64));
    assert_eq!(image.sha256.as_deref(), Some(digest(&bytes).as_str()));
    let provenance = image.folder.as_ref().expect("from the folder");
    assert_eq!(
        (provenance.seat.as_str(), provenance.entry.as_str()),
        ("antigravity", "red_paper_boat.jpg")
    );
    assert!(
        provenance.mtime_ms > 1_700_000_000_000,
        "{}",
        provenance.mtime_ms
    );
    assert_eq!(provenance.request_tool_call_id, None);
    let observation = image.observation();
    assert_eq!(observation["source"], "seat_session_folder");
    assert_eq!(observation["tool_call_id"], serde_json::Value::Null);
    assert_eq!(observation["file_verified"], true);
}

/// An entry listed before the prompt, a file renamed in with its old time, a symbolic link and
/// a second hard link are never read: the canaries they lead to hold whole images, and none of
/// them is an image of the task.
#[test]
fn old_renamed_and_linked_entries_are_never_read() {
    let (home, folder) = seat_home();
    let dir = brain(home.path());
    std::fs::write(dir.join("earlier.png"), png()).expect("an earlier session image");
    let before = folder.before(ID);
    let outside = tempfile::tempdir().expect("outside");
    let canary = outside.path().join("canary.jpg");
    std::fs::write(&canary, jpeg(9)).expect("canary");
    std::os::unix::fs::symlink(&canary, dir.join("linked.jpg")).expect("symlink");
    let twin = outside.path().join("twin.jpg");
    std::fs::write(&twin, jpeg(8)).expect("twin");
    std::fs::hard_link(&twin, dir.join("hard.jpg")).expect("hard link");
    let kept = outside.path().join("kept.jpg");
    write_at(&kept, &jpeg(7), -3_600);
    std::fs::rename(&kept, dir.join("renamed.jpg")).expect("renamed in, its time kept");
    let (record, images) = read(&folder, &before, DeclaredImages::Value);
    assert!(images.is_empty(), "nothing was read: {images:?}");
    assert_eq!(
        (
            record.state,
            record.listed,
            record.stale,
            record.new_entries,
            record.images
        ),
        (FolderReadState::Read, 4, 1, 2, 0)
    );
    assert_eq!(
        record.skipped,
        [
            FolderSkip::new("hard.jpg", FolderSkipReason::Linked),
            FolderSkip::new("linked.jpg", FolderSkipReason::Linked),
        ]
    );
}

/// Without `save:` the read keeps four images and counts the rest unopened; under `save:` it
/// stops at the image that makes the delivery hold five (the save then refuses it), and an
/// image the session already delivered counts toward the five.
#[test]
fn the_read_keeps_four_images_and_stops_at_the_fifth_under_save() {
    let (home, folder) = seat_home();
    let dir = brain(home.path());
    let before = folder.before(ID);
    for n in 1..=6_u8 {
        write_at(&dir.join(format!("image-{n}.jpg")), &jpeg(n), i64::from(n));
    }
    let (value, kept) = read(&folder, &before, DeclaredImages::Value);
    assert_eq!(
        (value.new_entries, value.images, value.not_examined),
        (6, 4, 2)
    );
    let entries: Vec<&str> = (kept.iter())
        .filter_map(|image| image.folder.as_ref())
        .map(|folder| folder.entry.as_str())
        .collect();
    assert_eq!(
        entries,
        ["image-1.jpg", "image-2.jpg", "image-3.jpg", "image-4.jpg"],
        "in the order of their times"
    );
    let (save, kept) = read(&folder, &before, DeclaredImages::Save);
    assert_eq!(
        (save.images, save.not_examined, kept.len()),
        (5, 1, 5),
        "the fifth image is kept for the save to refuse"
    );
    let mut delivered = HarnessImage::new("ig-1");
    delivered.data = Some(png().into());
    delivered.sha256 = Some(digest(&png()));
    let (after_one, kept) = folder.read(ID, &before, DeclaredImages::Save, &[delivered], &[]);
    holds_the_invariants(&after_one);
    assert_eq!((after_one.images, after_one.not_examined), (4, 2));
    assert_eq!(kept.len(), 4);
}

/// A JPEG with no end marker is still being written: skipped as incomplete. A file over 6 MiB
/// is too large, judged on its size before its bytes are read; text is no image.
#[test]
fn incomplete_large_and_plain_files_are_skipped() {
    let (home, folder) = seat_home();
    let dir = brain(home.path());
    let before = folder.before(ID);
    let whole = jpeg(3);
    std::fs::write(dir.join("cut.jpg"), &whole[..whole.len() - 2]).expect("cut");
    let mut large = jpeg(4);
    large.resize(7 * 1024 * 1024, 0);
    std::fs::write(dir.join("large.jpg"), &large).expect("7 MiB");
    std::fs::write(dir.join("notes.txt"), "a plan").expect("notes");
    std::fs::create_dir(dir.join("sub")).expect("subfolder");
    let (record, images) = read(&folder, &before, DeclaredImages::Save);
    assert!(images.is_empty());
    assert!(large.len() as u64 > IMAGE_MAX_BYTES);
    assert_eq!(
        record.skipped,
        [
            FolderSkip::new("cut.jpg", FolderSkipReason::Incomplete),
            FolderSkip::new("large.jpg", FolderSkipReason::TooLarge),
            FolderSkip::new("notes.txt", FolderSkipReason::NotAnImage),
            FolderSkip::new("sub", FolderSkipReason::Directory),
        ]
    );
}

/// An image whose bytes the session delivered, or that was sent with the prompt, is not
/// returned again.
#[test]
fn delivered_and_sent_bytes_are_skipped() {
    let (home, folder) = seat_home();
    let dir = brain(home.path());
    let before = folder.before(ID);
    std::fs::write(dir.join("again.jpg"), jpeg(5)).expect("again");
    std::fs::write(dir.join("reference.jpg"), jpeg(6)).expect("reference");
    let mut delivered = HarnessImage::new("ig-1");
    delivered.data = Some(jpeg(5).into());
    delivered.sha256 = Some(digest(&jpeg(5)));
    let sent = HarnessPromptImage::new(
        "image/jpeg",
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, jpeg(6)),
    );
    let (record, images) = folder.read(ID, &before, DeclaredImages::Save, &[delivered], &[sent]);
    holds_the_invariants(&record);
    assert!(images.is_empty());
    assert_eq!(
        record.skipped,
        [
            FolderSkip::new("again.jpg", FolderSkipReason::Delivered),
            FolderSkip::new("reference.jpg", FolderSkipReason::Sent),
        ]
    );
}

/// No folder before or after the turns: it lists as empty before, and reads `absent` after,
/// with every count 0.
#[test]
fn an_absent_folder_reads_absent() {
    let (_home, folder) = seat_home();
    let before = folder.before(ID);
    let (record, images) = read(&folder, &before, DeclaredImages::Save);
    assert_eq!(
        record,
        HarnessFolderRead::unread("antigravity", FolderReadState::Absent)
    );
    assert!(images.is_empty());
}

/// A `.gemini` kept as a symbolic link refuses every read (it fails closed); a session path that
/// is a file is not a directory; a folder of more than 512 entries is not read.
#[test]
fn a_linked_path_a_file_and_a_crowded_folder_refuse_the_read() {
    let (home, folder) = seat_home();
    let elsewhere = tempfile::tempdir().expect("dotfiles");
    std::fs::create_dir_all(elsewhere.path().join("antigravity-cli/brain").join(ID))
        .expect("the real folder");
    std::os::unix::fs::symlink(elsewhere.path(), home.path().join(".gemini")).expect("link");
    let before = folder.before(ID);
    let (record, _) = read(&folder, &before, DeclaredImages::Save);
    assert_eq!(record.state, FolderReadState::Linked);

    let (home, folder) = seat_home();
    std::fs::create_dir_all(home.path().join(BRAIN)).expect("brain");
    std::fs::write(home.path().join(BRAIN).join(ID), "a file").expect("file");
    let before = folder.before(ID);
    let (record, _) = read(&folder, &before, DeclaredImages::Save);
    assert_eq!(record.state, FolderReadState::NotADirectory);

    let (home, folder) = seat_home();
    let dir = brain(home.path());
    let before = folder.before(ID);
    for n in 0..=HarnessFolderRead::MAX_ENTRIES {
        std::fs::write(dir.join(format!("e{n}")), "").expect("entry");
    }
    let (record, images) = read(&folder, &before, DeclaredImages::Save);
    assert_eq!(record.state, FolderReadState::TooManyEntries);
    assert!(images.is_empty());
    std::fs::remove_file(dir.join("e0")).expect("one entry fewer");
    let (record, _) = read(&folder, &before, DeclaredImages::Save);
    assert_eq!(record.state, FolderReadState::Read, "512 entries are read");
    assert_eq!(record.listed, HarnessFolderRead::MAX_ENTRIES);
}

/// The id the application gives names one plain path component, or no folder at all.
#[test]
fn a_session_id_is_one_plain_path_component() {
    let (longest, too_long) = ("x".repeat(128), "x".repeat(129));
    for id in [ID, "s-agy", "a.b_c-D9", longest.as_str()] {
        assert!(plain_component(id), "{id}");
    }
    for id in [
        "../x",
        "..",
        ".",
        "",
        "a/b",
        "a b",
        "é",
        too_long.as_str(),
        "x\0",
    ] {
        assert!(!plain_component(id), "{id:?}");
    }
}
