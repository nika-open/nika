// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use serde_json::{Value, json};

use super::*;

/// The model option of a claude-agent-acp 0.118.1 session, as measured on 2026-12-17 (the
/// values and display names it sent, trimmed to the rows these tests read).
fn option_0118() -> Value {
    json!({"id": "model", "category": "model", "type": "select", "currentValue": "default",
        "options": [
            {"value": "default", "name": "Default (recommended)", "description": "Opus 5.5"},
            {"value": "opus", "name": "Opus 5.5"},
            {"value": "fable", "name": "Fable 5.2"},
            {"value": "sonnet", "name": "Sonnet 5.5"},
            {"value": "claude-fable-5-1", "name": "Fable 5.1"},
            {"value": "claude-opus-4-8", "name": "Opus 4.8"}]})
}

/// Its `_providers/models` answer for `claude-fable-5-2` and `claude-fable-5-1`, as measured.
fn known_0118() -> Value {
    json!({"knownModels": [
            {"id": "claude-opus-5-5", "name": "Opus 5.5"},
            {"id": "claude-fable-5-2", "name": "Fable 5.2"},
            {"id": "claude-sonnet-5-5", "name": "Sonnet 5.5"},
            {"id": "claude-fable-5-1", "name": "Fable 5.1"}],
        "knownCandidates": [
            {"id": "claude-fable-5-2", "knownId": "claude-fable-5-2"},
            {"id": "claude-fable-5-1", "knownId": "claude-fable-5-1"}]})
}

/// 0.118.1 advertises the capability among its AIR ones; 0.81.1 did not, and a bare answer
/// does not.
#[test]
fn the_known_models_capability_is_read_from_the_air_capabilities() {
    let on = json!({"_meta": {"jetbrains": {"air": {"version": 1,
        "capabilities": ["sessionFailure", "modelList", "knownModels"]}}}});
    let off = json!({"_meta": {"jetbrains": {"air": {"version": 1,
        "capabilities": ["sessionFailure", "agentFileChangeReport"]}}}});
    assert!(advertised(&on));
    assert!(!advertised(&off));
    assert!(!advertised(&json!({"protocolVersion": 1})));
}

/// A model listed only by its alias is found through the name the adapter's known models give
/// it: `claude-fable-5-2` is the `fable` row, shown `Fable 5.2`.
#[test]
fn an_alias_row_is_found_by_the_name_the_known_models_give() {
    let option = option_0118();
    let answer = known_0118();
    assert_eq!(
        known_name(&answer, "claude-fable-5-2").as_deref(),
        Some("Fable 5.2")
    );
    assert_eq!(
        named_choice(Some(&option), "Fable 5.2"),
        Some(("model".to_owned(), json!("fable")))
    );
    // A candidate the answer does not map, or maps to no named model, finds nothing.
    assert_eq!(known_name(&answer, "claude-fable-9"), None);
    let unnamed = json!({"knownModels": [],
        "knownCandidates": [{"id": "claude-fable-5-2", "knownId": "claude-fable-5-2"}]});
    assert_eq!(known_name(&unnamed, "claude-fable-5-2"), None);
    let blank = json!({"knownModels": [{"id": "x", "name": "  "}],
        "knownCandidates": [{"id": "x", "knownId": "x"}]});
    assert_eq!(known_name(&blank, "x"), None);
}

/// Nothing is guessed: two candidates or two models of one id, two choices of one name, or
/// only the session's `default` row under that name find nothing.
#[test]
fn an_ambiguous_or_default_answer_finds_nothing() {
    let twice = json!({"knownModels": [{"id": "m", "name": "M"}],
        "knownCandidates": [{"id": "a", "knownId": "m"}, {"id": "a", "knownId": "n"}]});
    assert_eq!(known_name(&twice, "a"), None);
    let two_models = json!({"knownModels": [{"id": "m", "name": "M"}, {"id": "m", "name": "N"}],
        "knownCandidates": [{"id": "a", "knownId": "m"}]});
    assert_eq!(known_name(&two_models, "a"), None);
    let two_rows = json!({"id": "model", "options": [
        {"value": "fable", "name": "Fable 5.2"}, {"value": "fable[1m]", "name": "Fable 5.2"}]});
    assert_eq!(named_choice(Some(&two_rows), "Fable 5.2"), None);
    let only_default = json!({"id": "model", "options": [
        {"value": "default", "name": "Opus 5.5"}, {"value": "sonnet", "name": "Sonnet 5.5"}]});
    assert_eq!(named_choice(Some(&only_default), "Opus 5.5"), None);
    assert_eq!(named_choice(None, "Fable 5.2"), None);
}

/// #2476: an id the session lists under another context-size spelling selects that spelling,
/// both ways (the seat flips between `claude-fable-5-1` and `claude-fable-5-1[1m]`); a marker
/// that is no size, a near id, or two spellings find nothing.
#[test]
fn a_pinned_id_selects_the_one_context_size_spelling_offered() {
    let suffixed = json!({"id": "model", "options": [
        {"value": "default"}, {"value": "opus[1m]"}, {"value": "claude-fable-5-1[1m]"},
        {"value": "sonnet"}, {"value": "haiku"}]});
    assert_eq!(
        context_variant(Some(&suffixed), "claude-fable-5-1"),
        Some(("model".to_owned(), json!("claude-fable-5-1[1m]")))
    );
    let bare = json!({"id": "model", "options": [
        {"value": "default"}, {"value": "opus[1m]"}, {"value": "claude-fable-5-1"}]});
    assert_eq!(
        context_variant(Some(&bare), "claude-fable-5-1[1m]"),
        Some(("model".to_owned(), json!("claude-fable-5-1")))
    );
    assert_eq!(
        context_variant(Some(&suffixed), "claude-fable-5-1[200k]"),
        Some(("model".to_owned(), json!("claude-fable-5-1[1m]")))
    );
    assert_eq!(
        context_variant(Some(&suffixed), "claude-fable-5"),
        None,
        "no prefix match"
    );
    assert_eq!(context_variant(Some(&bare), "claude-fable-5-1x[1m]"), None);
    let other =
        json!({"id": "model", "options": [{"value": "gpt-5.5[high]"}, {"value": "gpt-5.5"}]});
    assert_eq!(
        context_variant(Some(&other), "gpt-5.5[low]"),
        None,
        "an effort is no size"
    );
    let effort = json!({"id": "model", "options": [{"value": "gpt-5.5[high]"}]});
    assert_eq!(context_variant(Some(&effort), "gpt-5.5"), None);
    let two = json!({"id": "model", "options": [
        {"value": "claude-fable-5-1[1m]"}, {"value": "claude-fable-5-1[200k]"}]});
    assert_eq!(context_variant(Some(&two), "claude-fable-5-1"), None);
    let grouped = json!({"id": "model", "options": [{"group": "g", "name": "G",
        "options": [{"value": "claude-fable-5-1[1M]"}]}]});
    assert_eq!(
        context_variant(Some(&grouped), "claude-fable-5-1"),
        Some(("model".to_owned(), json!("claude-fable-5-1[1M]")))
    );
    for (spelling, base) in [
        ("claude-fable-5-1", Some("claude-fable-5-1")),
        ("claude-fable-5-1[1m]", Some("claude-fable-5-1")),
        ("opus[1m]", Some("opus")),
        ("gpt-5.5[high]", None),
        ("[1m]", None),
        ("a[1m][1m]", None),
        ("a]", None),
        ("", None),
    ] {
        assert_eq!(without_context(spelling), base, "{spelling:?}");
    }
    for hint in ["1m", "200k", "1M", "64K"] {
        assert!(context_hint(hint), "{hint}");
    }
    for hint in ["", "m", "1", "1g", "high", "1.5m", "-1m"] {
        assert!(!context_hint(hint), "{hint}");
    }
}
