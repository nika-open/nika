// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The files a media tool reads beside the `out` it writes (`nika:image_fx` `input`,
//! `nika:chart` `data.path`, `nika:image_generate` `image`) are reads inside
//! `permits.fs.read`. The run refuses each one outside it, so the check judges a literal path
//! there before anything runs, and `--infer-permits` grants it: a file the check calls ready
//! never stops on a read the check did not see.

use super::*;
use nika_schema::parser::{ParseMode, parse};
use nika_schema::source::FileId;

/// One call of each media tool that reads `./in/a.png` (or the chart rows `./in/rows.json`)
/// and writes under `./out`, as `(tool, slot, path read, args)`.
const CALLS: [(&str, &str, &str, &str); 3] = [
    (
        "nika:image_fx",
        "input",
        "./in/a.png",
        "{ input: \"./in/a.png\", out: \"./out/b.png\", ops: [{ resize: { width: 32 } }] }",
    ),
    (
        "nika:chart",
        "data.path",
        "./in/rows.json",
        "{ data: { path: \"./in/rows.json\" }, chart: { type: bar, x: a, y: b }, \
         out: \"./out/c.svg\" }",
    ),
    (
        "nika:image_generate",
        "image",
        "./in/a.png",
        "{ provider: openai, mode: edit, image: \"./in/a.png\", prompt: \"a sunset sky\", \
         output_dir: \"./out\" }",
    ),
];

/// The call under `permits.fs.read: reads`, its writes granted under `./out`.
fn workflow(tool: &str, args: &str, reads: &[&str]) -> String {
    format!(
        "nika: media\npermits:\n  tools: [\"{tool}\"]\n  fs:\n    read: {}\n    write: \
         [\"./out/**\"]\ntasks:\n  t:\n    invoke: {{ tool: \"{tool}\", args: {args} }}\n",
        serde_json::json!(reads)
    )
}

fn parsed(yaml: &str) -> RawWorkflow {
    match parse(yaml, FileId::new(0), ParseMode::Strict) {
        Ok(wf) => wf,
        Err(e) => panic!("the fixture must parse: {e}\n{yaml}"),
    }
}

#[test]
fn a_media_read_outside_fs_read_is_refused_at_check() {
    for (tool, slot, path, args) in CALLS {
        let found = scan_escapes(&parsed(&workflow(tool, args, &["./elsewhere/**"])));
        assert_eq!(found.len(), 1, "{tool}: one refusal, the read: {found:?}");
        assert_eq!(found[0].category, "fs", "{tool}");
        let opening = format!("`{tool}` `{slot}` path `{path}` is outside permits.fs.read");
        assert!(
            found[0].detail.starts_with(&opening),
            "{tool}: the refusal names the slot and the path: {}",
            found[0].detail
        );
    }
}

#[test]
fn a_media_read_inside_fs_read_is_admitted() {
    for (tool, _, _, args) in CALLS {
        let found = scan_escapes(&parsed(&workflow(tool, args, &["./in/**"])));
        assert!(
            found.is_empty(),
            "{tool}: a read under ./in/** is admitted: {found:?}"
        );
    }
}

#[test]
fn infer_permits_grants_the_media_read() {
    for (tool, _, path, args) in CALLS {
        let fs = crate::permits_infer::infer(&parsed(&workflow(tool, args, &[])))
            .permits
            .fs
            .unwrap_or_else(|| nika_cap::FsPermits::new(vec![], vec![]));
        assert_eq!(
            fs.read,
            [path],
            "{tool}: the inferred boundary grants the read"
        );
        // The printed boundary re-checks clean: it never refuses the file it came from.
        let reads: Vec<&str> = fs.read.iter().map(String::as_str).collect();
        assert!(
            scan_escapes(&parsed(&workflow(tool, args, &reads))).is_empty(),
            "{tool}: the inferred read admits the call"
        );
    }
}
