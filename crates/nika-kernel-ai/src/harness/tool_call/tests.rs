// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use super::*;

/// The protocol's words read as themselves; any other kind is `other`, which never echoes the
/// word, and any other status changes nothing.
#[test]
fn kinds_and_statuses_read_as_the_protocol_words() {
    for word in [
        "read",
        "edit",
        "delete",
        "move",
        "search",
        "execute",
        "think",
        "fetch",
        "switch_mode",
        "other",
    ] {
        assert_eq!(ToolCallKind::parse(word).as_str(), word);
    }
    for other in ["Read", "_custom", "", "exec"] {
        assert_eq!(ToolCallKind::parse(other), ToolCallKind::Other, "{other:?}");
    }
    for word in ["pending", "in_progress", "completed", "failed"] {
        assert_eq!(
            ToolCallStatus::parse(word).map(ToolCallStatus::as_str),
            Some(word)
        );
    }
    assert_eq!(ToolCallStatus::parse("done"), None);
    assert!(ToolCallStatus::Completed.is_final() && ToolCallStatus::Failed.is_final());
    assert!(!ToolCallStatus::Pending.is_final() && !ToolCallStatus::InProgress.is_final());
    let mut call = HarnessToolCall::new("call_1");
    call.set_status("in_progress");
    call.set_status("done");
    assert_eq!(call.status(), ToolCallStatus::InProgress);
}

/// A title at its bound is kept whole; past it, its head on a character boundary and the
/// marker, never more than the bound, and the size sent is kept.
#[test]
fn a_title_is_bounded_in_bytes_and_keeps_its_size_as_sent() {
    let mut call = HarnessToolCall::new("call_1");
    let exact = "t".repeat(HarnessToolCall::MAX_TITLE_BYTES);
    call.set_title(&exact);
    assert_eq!(call.title(), exact);
    assert_eq!(call.observation()["title_cut"], false);
    let over = "\u{e9}".repeat(HarnessToolCall::MAX_TITLE_BYTES / 2 + 1);
    call.set_title(&over);
    assert_eq!(call.title_bytes(), 16_386);
    // 16 381 bytes before the marker back off to 16 380: 8 190 characters and the marker.
    assert_eq!(call.title(), format!("{}\u{2026}", "\u{e9}".repeat(8_190)));
    assert_eq!(call.title().len(), 16_383);
    assert_eq!(call.observation()["title_cut"], true);
}

/// The first eight paths are kept, each bounded, and the others counted; a later list
/// replaces the earlier one.
#[test]
fn paths_are_kept_up_to_their_bound_and_the_rest_counted() {
    let mut call = HarnessToolCall::new("call_1");
    let paths: Vec<String> = (0..11).map(|n| format!("src/{n}.rs")).collect();
    call.set_locations(paths.iter().map(String::as_str));
    assert_eq!(call.locations().len(), HarnessToolCall::MAX_LOCATIONS);
    assert_eq!(call.locations()[7], "src/7.rs");
    assert_eq!(call.locations_more(), 3);
    let long = "p".repeat(HarnessToolCall::MAX_PATH_BYTES + 10);
    call.set_locations([long.as_str()]);
    assert_eq!(call.locations_more(), 0);
    assert_eq!(call.locations()[0].len(), HarnessToolCall::MAX_PATH_BYTES);
    assert!(call.locations()[0].ends_with(HarnessToolCall::MARKER));
}

/// A title within the shown bound shows whole; past it, its head and its tail around the
/// number of bytes left out, on character boundaries, and no digest.
#[test]
fn a_long_title_shows_its_head_and_tail_around_the_bytes_left_out() {
    let exact = "c".repeat(HarnessToolCall::SHOWN_TITLE_BYTES);
    assert_eq!(HarnessToolCall::shown_title(&exact), exact);
    let long = format!(
        "{}{}{}",
        "h".repeat(600),
        "m".repeat(2_000),
        "t".repeat(600)
    );
    let shown = HarnessToolCall::shown_title(&long);
    assert_eq!(
        shown,
        format!(
            "{} … [2176 bytes not shown] … {}",
            "h".repeat(512),
            "t".repeat(512)
        )
    );
    assert!(!shown.contains("sha256"));
    let wide = "\u{e9}".repeat(1_000);
    let shown = HarnessToolCall::shown_title(&wide);
    assert!(shown.starts_with(&"\u{e9}".repeat(256)));
    assert!(shown.contains("[976 bytes not shown]"));
}

/// The row names its schema and source, every field the call keeps, and only sizes for the
/// raw input and output.
#[test]
fn the_row_holds_the_fields_and_only_sizes_for_the_raw_values() {
    let mut call = HarnessToolCall::new("call_7");
    call.set_kind("edit");
    call.set_title("Edit two files");
    call.set_locations(["src/a.rs", "src/b.rs"]);
    call.set_raw_input_bytes(42);
    call.count_update();
    call.count_update();
    call.set_status("completed");
    call.mark_asked();
    let row = call.observation();
    assert_eq!(
        row,
        serde_json::json!({
            "schema": "nika/harness-tool-call-observation@1",
            "source": "harness_reported",
            "tool_call_id": "call_7",
            "kind": "edit",
            "title": "Edit two files",
            "title_bytes": 14,
            "title_cut": false,
            "status": "completed",
            "locations": ["src/a.rs", "src/b.rs"],
            "locations_more": 0,
            "raw_input_bytes": 42,
            "raw_output_bytes": null,
            "updates": 2,
            "asked": true,
        })
    );
}

/// A `think` call keeps its row (kind, status, sizes, updates) and the size of its title, never
/// the title: the agent's thought is not recorded, even cut. A `switch_mode` call keeps its
/// title, and a call whose kind turns `think` in a later update loses it from the row.
#[test]
fn a_thought_keeps_its_row_and_its_size_but_not_its_title() {
    let thought = "x".repeat(HarnessToolCall::MAX_TITLE_BYTES + 10);
    let mut call = HarnessToolCall::new("think-1");
    call.set_kind("think");
    call.set_title(&thought);
    call.set_raw_output_bytes(9);
    call.count_update();
    call.set_status("completed");
    let row = call.observation();
    assert_eq!(row["kind"], "think");
    assert_eq!(row["title"], "", "a thought's text is never on its row");
    assert_eq!(row["title_bytes"], thought.len());
    assert_eq!(row["title_cut"], false, "an empty title is not a cut one");
    assert_eq!(
        (&row["status"], &row["raw_output_bytes"], &row["updates"]),
        (
            &serde_json::json!("completed"),
            &serde_json::json!(9),
            &serde_json::json!(1)
        )
    );
    let mut mode = HarnessToolCall::new("mode-1");
    mode.set_kind("switch_mode");
    mode.set_title("Switch to plan mode");
    assert_eq!(mode.observation()["title"], "Switch to plan mode");
    let mut turned = HarnessToolCall::new("turned-1");
    turned.set_kind("read");
    turned.set_title("weighing the next step");
    turned.set_kind("think");
    assert_eq!(
        turned.observation()["title"],
        "",
        "the last reported kind decides"
    );
}
