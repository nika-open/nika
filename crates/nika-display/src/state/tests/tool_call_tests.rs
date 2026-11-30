// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use super::*;

fn call_frame(view: &mut RunView, ms: u64, n: u32, asked: bool) {
    let call = serde_json::json!({
        "schema": "nika/harness-tool-call-observation@1",
        "source": "harness_reported",
        "tool_call_id": format!("call-{n}"),
        "kind": "read",
        "title": format!("Read src/{n}.rs"),
        "status": "completed",
        "asked": asked,
    })
    .to_string();
    view.apply(&ev_at(
        EventKind::AgentToolCallObserved,
        ms,
        &[
            ("task", s("seat")),
            ("harness_tool_call", s(&call)),
            ("attempt", Value::Int(1)),
        ],
    ));
}

fn calls(view: &RunView) -> serde_json::Value {
    serde_json::from_str(view.harness_tool_calls("seat").expect("calls")).expect("JSON")
}

/// The fold keeps the latest eight rows, counts every row and every asked one, takes the
/// task's last row's count of calls not recorded, and a new start forgets them.
#[test]
fn tool_call_rows_fold_to_a_bounded_sample_with_exact_counts() {
    let mut view = RunView::new();
    view.apply(&ev_at(EventKind::TaskStarted, 1, &[("task", s("seat"))]));
    assert_eq!(view.harness_tool_calls("seat"), None);
    for n in 0..10 {
        call_frame(&mut view, 2 + u64::from(n), n, n == 9);
    }
    view.apply(&ev_at(
        EventKind::AgentToolCallObserved,
        20,
        &[
            ("task", s("seat")),
            ("harness_tool_calls_not_recorded", Value::Int(5)),
            ("attempt", Value::Int(1)),
        ],
    ));
    let value = calls(&view);
    assert_eq!(value["recorded"], 10);
    assert_eq!(value["asked"], 1);
    assert_eq!(value["not_recorded"], 5);
    assert_eq!(value["malformed"], false);
    let rows = value["calls"].as_array().expect("rows");
    assert_eq!(rows.len(), 8);
    assert_eq!(
        rows[0]["call"]["tool_call_id"], "call-2",
        "the latest eight"
    );
    assert_eq!(rows[7]["call"]["title"], "Read src/9.rs");
    assert_eq!(rows[7]["attempt"], 1);
    view.apply(&ev_at(EventKind::TaskStarted, 30, &[("task", s("seat"))]));
    assert_eq!(
        view.harness_tool_calls("seat"),
        None,
        "a new start forgets them"
    );
}

/// A row that is not a JSON object is named malformed and counted nowhere else.
#[test]
fn a_malformed_tool_call_row_is_named() {
    let mut view = RunView::new();
    view.apply(&ev_at(
        EventKind::AgentToolCallObserved,
        1,
        &[("task", s("seat")), ("harness_tool_call", s("***"))],
    ));
    let value = calls(&view);
    assert_eq!(
        (value["malformed"].clone(), value["recorded"].clone()),
        (true.into(), 0.into())
    );
}
