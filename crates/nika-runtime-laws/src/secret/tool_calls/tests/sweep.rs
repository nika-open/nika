// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! One oracle over many generated rows: the tool-call row's one rule (fold, find every hit, mask
//! their union once, cut) swept across the offsets where an order of steps could leak, never at
//! a few fixed ones. Each canary, drawn from an alphabet the filler and the marker never use, is
//! the run's only secret. It is written three ways: as given, JSON-escaped, and with each blank
//! broken over a line (CR, LF and a tab, which the fold makes one blank again). Each way is placed
//! at every offset across four cuts, from a canary wholly before it to one wholly after it: the
//! end of the shown title's 512-byte head, the start of its 512-byte tail, the title's receive
//! bound (16,381 bytes before its `…`) and a path's (4,093).
//!
//! The oracle: the row is still read (never withheld), and no text of it (the id, the title,
//! each path) holds 4 bytes in a row of any form of the canary (as given folded, JSON-escaped
//! folded): a head shorter than that may stay before a receive bound's `…`, as the rule allows,
//! and no 4 bytes of a canary may stay anywhere. Each row still shows its filler, and a title the
//! receive bound cut still ends with its `…`, so a sink that masks everything fails. Near misses,
//! each canary with its first character changed, stay whole. A failure names its case by indexes,
//! never the value.
//!
//! The ways are deduplicated (an equal string is the same case). [`CASES`] pins their number.

use std::collections::BTreeSet;

use nika_kernel::ai::harness::HarnessToolCall;
use nika_kernel::ai::text::one_line;
use serde_json::Value;

use super::{frame, through_the_sink};

/// The only character of the filler.
const FILLER: char = '~';

/// The cases the sweep runs: each way of each canary at each offset of each cut, and one near
/// miss per canary.
const CASES: usize = 1_037;

/// The canaries: two lines; four words; words holding double quotes; a value whose first
/// characters are not ASCII; a short one. No digit or lowercase letter, which the marker holds.
fn canaries() -> Vec<String> {
    vec![
        "KEYA-LINE-ONE\nKEYB-LINE-TWO".to_owned(),
        "CORRECT HORSE BATTERY STAPLE".to_owned(),
        "QUOTED \"CANARY\" VALUE".to_owned(),
        "\u{c9}\u{3a9}\u{416}\u{6771}-PASS-KEY".to_owned(),
        "ABCD-EFGH".to_owned(),
    ]
}

/// `text` as a JSON string holds it, without the quotes.
fn escaped(text: &str) -> String {
    let quoted = serde_json::to_string(text).expect("a JSON string");
    (quoted.strip_prefix('"'))
        .and_then(|inner| inner.strip_suffix('"'))
        .unwrap_or(&quoted)
        .to_owned()
}

/// The ways a canary is written, each once.
fn ways(canary: &str) -> Vec<String> {
    let mut ways: Vec<String> = Vec::new();
    for way in [
        canary.to_owned(),
        escaped(canary),
        canary.replace(' ', "\r\n\t"),
    ] {
        if !ways.contains(&way) {
            ways.push(way);
        }
    }
    ways
}

/// The 4-byte runs of each form the canary takes in a folded row.
fn windows_of(canary: &str) -> BTreeSet<[u8; 4]> {
    let forms = [one_line(canary), one_line(&escaped(canary))];
    (forms.iter())
        .flat_map(|form| form.as_bytes().windows(4).map(|w| [w[0], w[1], w[2], w[3]]))
        .collect()
}

/// Where a way is placed: before, across and after a cut at byte `at`.
fn offsets(at: usize, len: usize) -> std::ops::RangeInclusive<usize> {
    at.saturating_sub(len + 2)..=at + 2
}

/// A text of `before` filler, `way`, then `after` filler.
fn placed(before: usize, way: &str, after: usize) -> String {
    let fill = |n: usize| FILLER.to_string().repeat(n);
    format!("{}{way}{}", fill(before), fill(after))
}

/// The cuts: a name, and the call that places `way` at `offset` across it.
type Cut = (&'static str, usize, fn(&str, usize) -> HarnessToolCall);

/// The four cuts the sweep crosses.
fn cuts() -> [Cut; 4] {
    let head = HarnessToolCall::SHOWN_TITLE_BYTES / 2;
    let title_bound = HarnessToolCall::MAX_TITLE_BYTES - 3;
    let path_bound = HarnessToolCall::MAX_PATH_BYTES - 3;
    [
        ("the shown head's end", head, |way, at| {
            titled(&placed(at, way, 2_000))
        }),
        ("the shown tail's start", head, |way, at| {
            titled(&placed(2_000, way, at))
        }),
        ("the title's receive bound", title_bound, |way, at| {
            titled(&placed(at, way, 100))
        }),
        ("a path's receive bound", path_bound, |way, at| {
            let mut call = titled("Read the notes");
            call.set_locations([placed(at, way, 100).as_str(), "src/main.rs"]);
            call
        }),
    ]
}

/// A command call titled `title`.
fn titled(title: &str) -> HarnessToolCall {
    let mut call = HarnessToolCall::new("call-1");
    call.set_kind("execute");
    call.set_title(title);
    call.set_status("completed");
    call
}

/// The row `call` becomes through the sink when `canary` is the run's secret, or `None` when the
/// sink withheld it.
fn through(canary: &str, call: &HarnessToolCall) -> Option<Value> {
    let event = frame(
        nika_event::EventKind::AgentToolCallObserved,
        &[(
            "harness_tool_call",
            nika_types::resource::Value::String(call.observation().to_string()),
        )],
    );
    let event = through_the_sink(&[("canary", canary)], event);
    serde_json::from_str(event.str_field("harness_tool_call")?).ok()
}

/// The row's texts: its id, its title and each path; `None` when one is not a string.
fn texts(row: &Value) -> Option<Vec<&str>> {
    let mut texts = vec![row["tool_call_id"].as_str()?, row["title"].as_str()?];
    for path in row["locations"].as_array()? {
        texts.push(path.as_str()?);
    }
    Some(texts)
}

/// Whether the row breaks the oracle for a call placed across the cut `cut_i`: unread, a text
/// that holds 4 bytes in a row of a form, no filler left in view, or a cut title without its
/// marker.
fn fails(row: Option<&Value>, cut_i: usize, windows: &BTreeSet<[u8; 4]>) -> bool {
    let Some(texts) = row.and_then(texts) else {
        return true;
    };
    let holds = |text: &str| {
        (text.as_bytes().windows(4)).any(|w| windows.contains(&[w[0], w[1], w[2], w[3]]))
    };
    if texts.iter().any(|text| holds(text)) {
        return true;
    }
    let shown = if cut_i == 3 { texts[2] } else { texts[1] };
    !shown.contains(FILLER) || (cut_i >= 2 && !shown.ends_with(HarnessToolCall::MARKER))
}

/// The canary with its first character changed: no form of it, kept whole in a title.
fn near_miss_fails(canary: &str) -> bool {
    let first = canary.chars().next().map_or(0, char::len_utf8);
    let near = format!("Z{}", &canary[first..]);
    let row = through(canary, &titled(&placed(100, &near, 100)));
    let title = row.as_ref().and_then(|row| row["title"].as_str());
    title.is_none_or(|title| !title.contains(&one_line(&near)))
}

/// Every way of every canary, at every offset across every cut, holds the oracle, and every
/// near miss stays whole; the cases that ran are [`CASES`].
#[test]
fn the_sweep_holds_at_every_offset_of_every_cut() {
    let mut cases = 0_usize;
    let mut failed: Vec<(usize, usize, usize, usize)> = Vec::new();
    for (canary_i, canary) in canaries().iter().enumerate() {
        let windows = windows_of(canary);
        for (way_i, way) in ways(canary).iter().enumerate() {
            for (cut_i, (_, at, call)) in cuts().iter().enumerate() {
                for offset in offsets(*at, way.len()) {
                    cases += 1;
                    let row = through(canary, &call(way, offset));
                    if fails(row.as_ref(), cut_i, &windows) {
                        failed.push((canary_i, way_i, cut_i, offset));
                    }
                }
            }
        }
        cases += 1;
        if near_miss_fails(canary) {
            failed.push((canary_i, usize::MAX, usize::MAX, 0));
        }
    }
    let names: Vec<&str> = cuts().iter().map(|(name, _, _)| *name).collect();
    assert!(
        failed.is_empty(),
        "{} of {cases} cases fail; the first (canary, way, cut, offset): {:?}, cuts {names:?}",
        failed.len(),
        failed.first()
    );
    assert_eq!(cases, CASES, "the cases that ran");
}
