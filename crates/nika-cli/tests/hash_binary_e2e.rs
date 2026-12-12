// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]
// This suite executes the real `nika-cli` binary (CARGO_BIN_EXE): the digest
// of a file read as bytes is followed through the binary an author runs, so it
// spawns processes (the same sanctioned carve-out as bin_smoke.rs / run_verb.rs).
#![allow(clippy::disallowed_types)]

//! The case `content_encoding` exists for: a file whose bytes are not UTF-8,
//! read with `nika:read binary: true`, handed to `nika:hash` through a
//! substitution, digests to what `shasum -a 256` prints for the file.

use std::path::Path;
use std::process::Command;

/// sha256 of the two bytes 00 ff, as `shasum -a 256` prints it.
const SHA256_OF_00_FF: &str = "06eb7d6a69ee19e5fbdf749018d3d2abfa04bcbd1365db312eb86dc7169389b8";
/// sha256 of the binary read's JSON text, `{"bytes_base64":"AP8=","len":2}`:
/// what the same value digests to without `content_encoding`.
const SHA256_OF_THE_WRAPPER: &str =
    "dd8a5495ebc3b4468d524fbe5213f006d2628124febd0f3da7073baaf1289f2c";

/// One isolated call: no inherited environment, a home of its own, no host
/// program, no keychain.
fn nika(room: &Path, args: &[&str]) -> (bool, String) {
    let home = room.join("home");
    std::fs::create_dir_all(&home).expect("home");
    let out = Command::new(env!("CARGO_BIN_EXE_nika"))
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &home)
        .env("NIKA_KEYCHAIN", "off")
        .env("NIKA_HARNESS_HOSTS", "off")
        .env("NO_COLOR", "1")
        .current_dir(room)
        .output()
        .expect("isolated CLI");
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    (out.status.success(), text)
}

#[test]
fn a_binary_read_digests_to_the_files_own_sha256() {
    let room = tempfile::tempdir().expect("room");
    let room = room.path();
    std::fs::write(room.join("bin.dat"), [0x00_u8, 0xff]).expect("file");
    std::fs::write(
        room.join("job.nika"),
        "nika: file-digest\n\
         permits:\n  tools: [\"nika:read\", \"nika:hash\"]\n  fs: { read: [\"./bin.dat\"] }\n\
         tasks:\n\
         \x20 blob:\n\
         \x20   invoke: { tool: \"nika:read\", args: { path: \"./bin.dat\", binary: true } }\n\
         \x20 digest:\n\
         \x20   with: { bytes: \"${{ tasks.blob.output }}\" }\n\
         \x20   invoke: { tool: \"nika:hash\", args: { content: \"${{ with.bytes }}\", content_encoding: base64, algo: sha256 } }\n\
         \x20 wrapper:\n\
         \x20   with: { bytes: \"${{ tasks.blob.output }}\" }\n\
         \x20   invoke: { tool: \"nika:hash\", args: { content: \"${{ with.bytes }}\", algo: sha256 } }\n",
    )
    .expect("workflow");
    let (ok, text) = nika(room, &["check", "job.nika"]);
    assert!(ok, "check: {text}");
    let (ok, text) = nika(room, &["run", "job.nika", "--json"]);
    assert!(ok, "run: {text}");
    assert!(
        text.contains(SHA256_OF_00_FF),
        "the decoded bytes digest to the file's sha256: {text}"
    );
    assert!(
        text.contains(SHA256_OF_THE_WRAPPER),
        "without content_encoding the value is still its JSON text: {text}"
    );
}
