// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]
// This suite executes the real `nika` binary (CARGO_BIN_EXE): spawning it is
// its job (the resume_e2e.rs carve-out class).
#![allow(clippy::disallowed_types)]

//! NIK-131 at the binary plane: a step whose output is over 1 MiB keeps its
//! run's trace whole. The `task_completed` frame carries the value twice
//! (`output` · `outcome`); over the journal's 1 MiB line bound it used to be
//! refused, so the trace ended there and `--resume` had nothing to fold. Now
//! its largest values sit beside the journal by digest: the trace is
//! complete, `nika trace verify` passes, and a resume serves the step back
//! from the journal. A value altered beside the journal is refused by verify
//! and never served.
//!
//! Opaque bytes are the other large value, and they never reach the journal:
//! a native binary copy (`nika:read` with `binary: true` into `nika:write`)
//! journals the bytes it moved by length and digest, so no file under `.nika/`
//! holds a run of them and nothing sits beside the journal. A resume reads the
//! file again and still serves the write from the journal.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;

/// 700,000 bytes on stdout: the frame that settles it is over 1.3 MiB.
const WORKFLOW: &str = r#"nika: big-page
permits: { exec: true, tools: ["nika:jq"] }
tasks:
  page:
    exec: { shell: "printf '%0700000d' 0 | tr 0 q" }
  size:
    with: { page: "${{ tasks.page.output }}" }
    invoke: { tool: "nika:jq", args: { input: { page: "${{ with.page }}" }, expression: ".page | length" } }
outputs:
  bytes: ${{ tasks.size.output }}
"#;

fn nika(room: &Path, args: &[&str]) -> Output {
    let home = room.join(".home");
    std::fs::create_dir_all(&home).expect("isolated home");
    Command::new(env!("CARGO_BIN_EXE_nika"))
        .args(args)
        .current_dir(room)
        .stdin(Stdio::null())
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &home)
        .env("NIKA_KEYCHAIN", "off")
        .env("NIKA_HARNESS_HOSTS", "off")
        .env("NIKA_RUN_KEY_FILE", room.join("absent-key"))
        .env("NIKA_RUN_PUB_FILE", room.join("absent-pub"))
        .output()
        .expect("the binary runs")
}

fn said(output: &Output) -> String {
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout)
            .chars()
            .take(4000)
            .collect::<String>(),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// The one journal the run wrote under `.nika/traces`.
fn journal(room: &Path) -> PathBuf {
    let traces = room.join(".nika/traces");
    let mut found: Vec<PathBuf> = (std::fs::read_dir(&traces).expect("traces"))
        .map(|entry| entry.expect("entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "ndjson"))
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    found.remove(0)
}

/// The frames of a `--json` stream naming `task`, by kind.
fn kinds_for(output: &Output, task: &str) -> Vec<String> {
    (String::from_utf8_lossy(&output.stdout).lines())
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|frame| {
            (frame["fields"].as_array().into_iter().flatten())
                .any(|kv| kv["key"] == "task" && kv["value"] == task)
        })
        .filter_map(|frame| frame["kind"].as_str().map(str::to_owned))
        .collect()
}

#[test]
fn a_step_over_one_mib_keeps_its_trace_whole_verified_and_resumable() {
    let room = tempfile::tempdir().expect("isolated room");
    let room = room.path();
    std::fs::write(room.join("page.nika"), WORKFLOW).expect("workflow");
    let first = nika(room, &["run", "page.nika", "--json", "--color", "never"]);
    assert_eq!(first.status.code(), Some(0), "{}", said(&first));
    let trace = journal(room);
    let raw = std::fs::read_to_string(&trace).expect("journal");
    assert!(
        raw.lines().all(|line| line.len() <= 1_048_576),
        "the line bound holds"
    );
    assert!(
        raw.lines()
            .any(|line| line.contains("\"workflow_completed\"")),
        "the trace reaches its terminal frame"
    );
    let mut values = trace.as_os_str().to_owned();
    values.push(".values");
    let kept: Vec<PathBuf> = (std::fs::read_dir(PathBuf::from(&values)).expect("values beside"))
        .map(|entry| entry.expect("entry").path())
        .collect();
    assert!(!kept.is_empty(), "the large value sits beside the journal");

    let trace_arg = trace.to_string_lossy().into_owned();
    let verified = nika(room, &["trace", "verify", &trace_arg]);
    assert_eq!(verified.status.code(), Some(0), "{}", said(&verified));
    assert!(
        said(&verified).contains("chain intact"),
        "{}",
        said(&verified)
    );

    let resumed = nika(
        room,
        &[
            "run",
            "page.nika",
            "--resume",
            &trace_arg,
            "--json",
            "--color",
            "never",
        ],
    );
    assert_eq!(resumed.status.code(), Some(0), "{}", said(&resumed));
    let page = kinds_for(&resumed, "page");
    assert!(
        page.contains(&"task_cache_hit".to_owned()),
        "{page:?} · {}",
        said(&resumed)
    );
    assert!(
        !page.contains(&"task_started".to_owned()),
        "served, never re-run"
    );

    // An altered value is the tampered class: verify refuses it.
    let mut bytes = std::fs::read(&kept[0]).expect("kept value");
    bytes[0] ^= 1;
    std::fs::write(&kept[0], bytes).expect("alter");
    let refused = nika(room, &["trace", "verify", &trace_arg]);
    assert_eq!(refused.status.code(), Some(2), "{}", said(&refused));
    assert!(said(&refused).contains("BROKEN"), "{}", said(&refused));
}

/// A native binary copy: `nika:read` (binary) hands its bytes to `nika:write`.
const COPY: &str = r#"nika: copy-bytes
permits:
  tools: ["nika:read", "nika:write"]
  fs: { read: ["./in/**"], write: ["./out/**"] }
tasks:
  r:
    invoke: { tool: "nika:read", args: { path: "./in/page.bin", binary: true } }
  w:
    with: { b: "${{ tasks.r.output }}" }
    invoke: { tool: "nika:write", args: { path: "./out/page.bin", content: "${{ with.b }}", create_dirs: true } }
"#;

/// The length of a run of the file's bytes no journaled file may hold: short
/// enough to see the start of a value in a name cut at 80 characters.
const WINDOW: usize = 24;

/// `len` bytes from a fixed seed (splitmix64): no run of them repeats by chance.
fn seeded_bytes(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed;
    let mut bytes = Vec::with_capacity(len + 8);
    while bytes.len() < len {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        bytes.extend_from_slice(&(z ^ (z >> 31)).to_le_bytes());
    }
    bytes.truncate(len);
    bytes
}

/// Standard base64 with padding: the text a binary value carries its bytes in.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let word = chunk.iter().enumerate().fold(0u32, |word, (at, byte)| {
            word | (u32::from(*byte) << (16 - 8 * at))
        });
        for at in 0..4 {
            if at <= chunk.len() {
                text.push(char::from(
                    ALPHABET[((word >> (18 - 6 * at)) & 63) as usize],
                ));
            } else {
                text.push('=');
            }
        }
    }
    text
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest as _, Sha256};
    use std::fmt::Write as _;
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// Every file and every directory under `dir`, at any depth, never through a link.
fn walk(dir: &Path, files: &mut Vec<PathBuf>, dirs: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("a directory") {
        let entry = entry.expect("entry");
        let kind = entry.file_type().expect("its kind");
        if kind.is_dir() {
            dirs.push(entry.path());
            walk(&entry.path(), files, dirs);
        } else if kind.is_file() {
            files.push(entry.path());
        }
    }
}

/// What the run left under `.nika/`: its files, its directories, their weight.
fn dot_nika(room: &Path) -> (Vec<PathBuf>, Vec<PathBuf>, u64) {
    let (mut files, mut dirs) = (Vec::new(), Vec::new());
    walk(&room.join(".nika"), &mut files, &mut dirs);
    let weight = (files.iter())
        .map(|file| file.metadata().expect("its size").len())
        .sum();
    (files, dirs, weight)
}

/// Every [`WINDOW`]-long run of the file: of its bytes, and of their base64 text.
fn runs_of<'a>(bytes: &'a [u8], encoded: &'a str) -> HashSet<&'a [u8]> {
    (bytes.windows(WINDOW))
        .chain(encoded.as_bytes().windows(WINDOW))
        .collect()
}

fn holds(content: &[u8], runs: &HashSet<&[u8]>) -> bool {
    content.windows(WINDOW).any(|window| runs.contains(window))
}

/// The files of `files` that hold one of `runs`.
fn holding(files: &[PathBuf], runs: &HashSet<&[u8]>) -> Vec<String> {
    (files.iter())
        .filter(|file| holds(&std::fs::read(file).expect("readable"), runs))
        .map(|file| file.display().to_string())
        .collect()
}

/// The frames of `kind` naming `task` in a journal's or a stream's text.
fn frames(text: &str, kind: &str, task: &str) -> Vec<Value> {
    (text.lines())
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|frame| frame["kind"] == kind)
        .filter(|frame| {
            (frame["fields"].as_array().into_iter().flatten())
                .any(|kv| kv["key"] == "task" && kv["value"] == task)
        })
        .collect()
}

/// One field of a frame, as the text it carries.
fn text_of<'a>(frame: &'a Value, key: &str) -> &'a str {
    (frame["fields"].as_array().into_iter().flatten())
        .find(|kv| kv["key"] == key)
        .and_then(|kv| kv["value"].as_str())
        .unwrap_or_else(|| panic!("the frame carries `{key}` as a text"))
}

/// One field of a frame, read as the JSON text it carries.
fn carried(frame: &Value, key: &str) -> Value {
    serde_json::from_str(text_of(frame, key)).expect("JSON text")
}

/// A room holding the workflow and its source file.
fn copy_room(bytes: &[u8]) -> tempfile::TempDir {
    let room = tempfile::tempdir().expect("isolated room");
    std::fs::create_dir_all(room.path().join("in")).expect("in");
    std::fs::write(room.path().join("in/page.bin"), bytes).expect("source");
    std::fs::write(room.path().join("copy.nika"), COPY).expect("workflow");
    room
}

#[test]
fn a_binary_copy_leaves_no_bytes_under_dot_nika() {
    let bytes = seeded_bytes(512 * 1024, 0x6e69_6b61);
    let room = copy_room(&bytes);
    let room = room.path();
    let run = nika(room, &["run", "copy.nika", "--json", "--color", "never"]);
    assert_eq!(run.status.code(), Some(0), "{}", said(&run));
    assert!(
        std::fs::read(room.join("out/page.bin")).expect("the copy") == bytes,
        "the copy is identical"
    );

    let (files, dirs, weight) = dot_nika(room);
    let trace = journal(room);
    let raw = std::fs::read_to_string(&trace).expect("journal");
    let encoded = base64(&bytes);
    let runs = runs_of(&bytes, &encoded);
    let found = holding(&files, &runs);
    assert!(
        found.is_empty(),
        "files under .nika/ hold a run of the file's bytes: {found:?} · the journal weighs {} \
         bytes, .nika/ {weight} bytes in {} files",
        raw.len(),
        files.len()
    );
    assert!(
        !holds(&run.stdout, &runs),
        "the --json stream holds none either"
    );
    let beside: Vec<&PathBuf> = (dirs.iter())
        .filter(|dir| dir.extension().is_some_and(|ext| ext == "values"))
        .collect();
    assert!(
        beside.is_empty(),
        "nothing sits beside the journal: {beside:?}"
    );
    // The journal says that bytes moved and which, so its weight no longer
    // follows the file's: a 16-byte copy journals as much, give or take the
    // digits of a length.
    let small = copy_room(&bytes[..16]);
    let small = small.path();
    let small_run = nika(small, &["run", "copy.nika", "--json", "--color", "never"]);
    assert_eq!(small_run.status.code(), Some(0), "{}", said(&small_run));
    let small_raw = std::fs::read_to_string(journal(small)).expect("journal");
    let (_, _, small_weight) = dot_nika(small);
    assert!(
        raw.len().abs_diff(small_raw.len()) < 256 && weight.abs_diff(small_weight) < 256,
        "a 512 KiB copy journals {} bytes and leaves {weight} under .nika/, a 16-byte copy {} \
         and {small_weight}",
        raw.len(),
        small_raw.len()
    );

    let marker = serde_json::json!({
        "bytes_base64": null,
        "bytes_withheld": { "len": bytes.len(), "sha256": sha256_hex(&bytes) },
        "len": bytes.len(),
    });
    let read = frames(&raw, "task_completed", "r");
    assert_eq!(read.len(), 1, "one terminal frame for the read");
    assert_eq!(carried(&read[0], "output"), marker);
    assert_eq!(carried(&read[0], "outcome")["payload"]["value"], marker);

    let trace_arg = trace.to_string_lossy().into_owned();
    let verified = nika(room, &["trace", "verify", &trace_arg]);
    assert_eq!(verified.status.code(), Some(0), "{}", said(&verified));
    // A reader of the trace is shown what it holds: the marker, never the bytes.
    let peeked = nika(room, &["trace", "peek", &trace_arg, "r", "--raw"]);
    assert_eq!(peeked.status.code(), Some(0), "{}", said(&peeked));
    let shown: Value = serde_json::from_slice(&peeked.stdout).expect("one JSON value");
    assert_eq!(shown, marker);
}

/// A run that returns the bytes it read through `outputs:`.
const RETURN: &str = r#"nika: return-bytes
permits:
  tools: ["nika:read"]
  fs: { read: ["./in/**"] }
tasks:
  r:
    invoke: { tool: "nika:read", args: { path: "./in/page.bin", binary: true } }
outputs:
  page: ${{ tasks.r.output }}
"#;

/// The first line of `kind` in a journal's or a stream's text.
fn line_of(text: &str, kind: &str) -> Value {
    (text.lines())
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|frame| frame["kind"] == kind)
        .unwrap_or_else(|| panic!("a `{kind}` line"))
}

#[test]
fn bytes_a_run_returns_stay_in_its_result_and_leave_its_journal() {
    // Small enough that the terminal frame keeps the whole `outputs` map.
    let bytes = seeded_bytes(20 * 1024, 0x6f75_7473);
    let room = copy_room(&bytes);
    let room = room.path();
    std::fs::write(room.join("return.nika"), RETURN).expect("workflow");
    let run = nika(room, &["run", "return.nika", "--json", "--color", "never"]);
    assert_eq!(run.status.code(), Some(0), "{}", said(&run));

    let (files, _, _) = dot_nika(room);
    let encoded = base64(&bytes);
    let found = holding(&files, &runs_of(&bytes, &encoded));
    assert!(
        found.is_empty(),
        "the journal holds the returned bytes: {found:?}"
    );
    let raw = std::fs::read_to_string(journal(room)).expect("journal");
    let marker = serde_json::json!({
        "bytes_base64": null,
        "bytes_withheld": { "len": bytes.len(), "sha256": sha256_hex(&bytes) },
        "len": bytes.len(),
    });
    assert_eq!(
        carried(&line_of(&raw, "workflow_completed"), "outputs"),
        serde_json::json!({ "page": marker })
    );
    // The run's own result is not a journaled copy: it returns the bytes whole.
    let settled = line_of(&String::from_utf8_lossy(&run.stdout), "run_settled");
    assert_eq!(settled["outputs"]["page"]["bytes_base64"], encoded.as_str());
}

/// What a resume says of one record that holds bytes by length and digest.
const BYTES_NOTICE: &str = "nika run: --resume: 1 record(s) hold bytes by length and digest, not \
                            the bytes themselves — those tasks run again";

#[test]
fn a_resumed_binary_copy_reads_the_file_again_and_serves_the_write() {
    let bytes = seeded_bytes(96 * 1024 + 1, 0x7265_6164);
    let room = copy_room(&bytes);
    let room = room.path();
    let first = nika(room, &["run", "copy.nika", "--json", "--color", "never"]);
    assert_eq!(first.status.code(), Some(0), "{}", said(&first));
    let trace = journal(room).to_string_lossy().into_owned();
    let resume = [
        "run",
        "copy.nika",
        "--resume",
        trace.as_str(),
        "--json",
        "--color",
        "never",
    ];

    // Unchanged source: the read runs again, the write is served from the journal.
    let resumed = nika(room, &resume);
    assert_eq!(resumed.status.code(), Some(0), "{}", said(&resumed));
    let read = kinds_for(&resumed, "r");
    assert!(
        read.contains(&"task_started".to_owned()) && read.contains(&"task_completed".to_owned()),
        "the read runs again: {read:?} · {}",
        said(&resumed)
    );
    assert!(
        !read.contains(&"task_cache_hit".to_owned()),
        "a record that withholds bytes is never served: {read:?}"
    );
    let write = kinds_for(&resumed, "w");
    assert!(
        write.contains(&"task_cache_hit".to_owned()) && !write.contains(&"task_started".to_owned()),
        "the same bytes give the same input: the write is served: {write:?}"
    );
    assert!(
        String::from_utf8_lossy(&resumed.stderr).contains(BYTES_NOTICE),
        "{}",
        said(&resumed)
    );
    let (files, _, _) = dot_nika(room);
    let encoded = base64(&bytes);
    let found = holding(&files, &runs_of(&bytes, &encoded));
    assert!(
        found.is_empty(),
        "the resumed run journals no bytes: {found:?}"
    );

    // An edited source: the read hands other bytes over, so the write runs again.
    let edited = seeded_bytes(64 * 1024 + 2, 0x6564_6974);
    std::fs::write(room.join("in/page.bin"), &edited).expect("edit");
    let again = nika(room, &resume);
    assert_eq!(again.status.code(), Some(0), "{}", said(&again));
    let write = kinds_for(&again, "w");
    assert!(
        write.contains(&"task_started".to_owned()) && !write.contains(&"task_cache_hit".to_owned()),
        "other bytes are another input: {write:?}"
    );
    assert!(
        std::fs::read(room.join("out/page.bin")).expect("the copy") == edited,
        "the destination holds the edited bytes"
    );
}

/// A read whose write failed leaves a journal with nothing to serve: the
/// resume says why the read runs again, not that the journal has no keys.
#[test]
fn a_resume_with_nothing_to_serve_still_says_which_records_hold_bytes_by_digest() {
    let bytes = seeded_bytes(4 * 1024, 0x6e6f_7465);
    let room = copy_room(&bytes);
    let room = room.path();
    // The write has nowhere to go: its destination is a directory.
    std::fs::create_dir_all(room.join("out/page.bin")).expect("a directory in the way");
    let first = nika(room, &["run", "copy.nika", "--json", "--color", "never"]);
    assert_ne!(first.status.code(), Some(0), "{}", said(&first));
    let (read, write) = (kinds_for(&first, "r"), kinds_for(&first, "w"));
    assert!(
        read.contains(&"task_completed".to_owned()) && write.contains(&"task_failed".to_owned()),
        "the read settles, the write fails: {read:?} · {write:?} · {}",
        said(&first)
    );
    let trace = journal(room).to_string_lossy().into_owned();

    std::fs::remove_dir(room.join("out/page.bin")).expect("the way is cleared");
    let resume = ["run", "copy.nika", "--resume", trace.as_str(), "--json"];
    let resumed = nika(room, &[&resume[..], &["--color", "never"]].concat());
    assert_eq!(resumed.status.code(), Some(0), "{}", said(&resumed));
    let stderr = String::from_utf8_lossy(&resumed.stderr);
    assert!(stderr.contains(BYTES_NOTICE), "{}", said(&resumed));
    assert!(
        !stderr.contains("carries no resume keys"),
        "the journal carries keys: {}",
        said(&resumed)
    );
    assert!(
        std::fs::read(room.join("out/page.bin")).expect("the copy") == bytes,
        "the resumed run copies the file"
    );
}

/// A read per file, then a write per page read: the items of the second
/// fan-out are the pages themselves.
const COPY_EACH: &str = r#"nika: copy-each
permits:
  tools: ["nika:read", "nika:write"]
  fs: { read: ["./in/**"], write: ["./out/**"] }
tasks:
  pages:
    for_each: { items: ["a.bin", "b.bin", "c.bin"], max_parallel: 1 }
    invoke: { tool: "nika:read", args: { path: "./in/${{ item }}", binary: true } }
  copies:
    with: { pages: "${{ tasks.pages.output }}" }
    for_each: { items: "${{ with.pages }}", max_parallel: 1 }
    invoke: { tool: "nika:write", args: { path: "./out/${{ index }}.bin", content: "${{ item }}", create_dirs: true } }
"#;

/// A fan-out names each item on its rows, on its notes and in the error of
/// an item that failed. Over pages read as bytes, with one write that fails,
/// the journal names them by length and digest and holds no run of a file.
#[test]
fn a_fan_out_over_binary_pages_journals_no_run_of_a_file() {
    let pages: Vec<Vec<u8>> = (0..3u64)
        .map(|n| seeded_bytes(8 * 1024, 0x6661_6e00 + n))
        .collect();
    let room = tempfile::tempdir().expect("isolated room");
    let room = room.path();
    std::fs::create_dir_all(room.join("in")).expect("in");
    for (name, bytes) in ["a.bin", "b.bin", "c.bin"].iter().zip(&pages) {
        std::fs::write(room.join("in").join(name), bytes).expect("source");
    }
    std::fs::write(room.join("each.nika"), COPY_EACH).expect("workflow");
    // The second write has nowhere to go: its destination is a directory.
    std::fs::create_dir_all(room.join("out/1.bin")).expect("a directory in the way");
    let run = nika(room, &["run", "each.nika", "--json", "--color", "never"]);
    assert_ne!(run.status.code(), Some(0), "{}", said(&run));

    let raw = std::fs::read_to_string(journal(room)).expect("journal");
    let failed = frames(&raw, "task_failed", "copies");
    assert_eq!(failed.len(), 1, "the fan-out fails once: {}", said(&run));
    let rows = carried(&failed[0], "items");
    let told: Vec<(String, String)> = (rows.as_array().expect("rows").iter())
        .map(|row| {
            let word = |key: &str| row[key].as_str().expect("a text").to_owned();
            (word("status"), word("item"))
        })
        .collect();
    // A batch stops at its first failure: the third page is never started.
    let named: Vec<(String, String)> = (["ok", "failed", "never_started"].iter().zip(&pages))
        .map(|(status, bytes)| {
            let marker = serde_json::json!({
                "bytes_base64": null,
                "bytes_withheld": { "len": bytes.len(), "sha256": sha256_hex(bytes) },
                "len": bytes.len(),
            });
            let mut name: String = marker.to_string().chars().take(79).collect();
            name.push('…');
            ((*status).to_owned(), name)
        })
        .collect();
    assert_eq!(told, named, "each item is named by its length and digest");

    // The batch failed, so its writes are no settled successes: the one copy
    // it made stays where it was written. The journal, the stream a caller
    // reads and every file under `.nika/` hold no run of a page.
    assert!(
        std::fs::read(room.join("out/0.bin")).expect("the first copy") == pages[0],
        "the first page is copied, and stays in place"
    );
    let (files, _, _) = dot_nika(room);
    for (at, bytes) in pages.iter().enumerate() {
        let encoded = base64(bytes);
        let runs = runs_of(bytes, &encoded);
        let found = holding(&files, &runs);
        assert!(
            found.is_empty(),
            "files under .nika/ hold a run of page {at}: {found:?}"
        );
        assert!(
            !holds(&run.stdout, &runs),
            "the --json stream holds a run of page {at}"
        );
    }
}

/// A binary read whose `extract:` binding fails on the value it read.
const EXTRACT: &str = r#"nika: extract-bytes
permits:
  tools: ["nika:read"]
  fs: { read: ["./in/**"] }
tasks:
  r:
    invoke: { tool: "nika:read", args: { path: "./in/page.bin", binary: true } }
    extract: { first: "explode" }
"#;

/// jq quotes the value it failed on, whole. A binding that fails on a
/// megabyte read keeps the head and the tail of that message and states its
/// length: the failure is journaled in a few hundred characters, no file
/// under `.nika/` holds a run of the file past that excerpt, and nothing sits
/// beside the journal.
#[test]
fn a_binding_that_fails_on_a_binary_read_journals_a_bounded_excerpt() {
    let bytes = seeded_bytes(1024 * 1024, 0x6a71_6572);
    let room = copy_room(&bytes);
    let room = room.path();
    std::fs::write(room.join("extract.nika"), EXTRACT).expect("workflow");
    let run = nika(room, &["run", "extract.nika", "--json", "--color", "never"]);
    assert_ne!(run.status.code(), Some(0), "{:.2000}", said(&run));

    let (files, dirs, weight) = dot_nika(room);
    let beside: Vec<&PathBuf> = (dirs.iter())
        .filter(|dir| dir.extension().is_some_and(|ext| ext == "values"))
        .collect();
    assert!(
        beside.is_empty(),
        "nothing sits beside the journal: {beside:?} · .nika/ weighs {weight} bytes"
    );
    let raw = std::fs::read_to_string(journal(room)).expect("journal");
    let failed = frames(&raw, "task_failed", "r");
    assert_eq!(failed.len(), 1, "the read fails at its binding");
    let encoded = base64(&bytes);
    let quoted = format!(
        r#"cannot use {{"bytes_base64":"{encoded}","len":{}}} as string"#,
        bytes.len()
    );
    let expected = format!(
        "NIKA-VAR-004 · output binding `first` · jq runtime error: {}…{} ({} characters in full)",
        &quoted[..200],
        &quoted[quoted.len() - 40..],
        quoted.len()
    );
    let detail = text_of(&failed[0], "detail");
    assert!(
        detail == expected,
        "{} characters, {} expected: {detail:.160}",
        detail.chars().count(),
        expected.chars().count()
    );

    // Past the excerpt: no run of the file's text, and none of its bytes.
    let runs = runs_of(&bytes, &encoded[200..encoded.len() - 40]);
    let found = holding(&files, &runs);
    assert!(
        found.is_empty(),
        "files under .nika/ hold a run of the file past the excerpt: {found:?}"
    );
    assert!(
        !holds(&run.stdout, &runs),
        "the --json stream holds none either"
    );
}
