// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use super::*;
use crate::access::SelectionSite;

#[test]
fn the_classes_are_the_twelve_words_of_spec_17() {
    let words: Vec<&str> = RouteLeft::ALL.iter().map(|c| c.as_str()).collect();
    assert_eq!(
        words,
        [
            "unreachable",
            "signed_out",
            "billing",
            "quota",
            "rate_limited",
            "region",
            "permission",
            "not_offered",
            "unavailable",
            "turn_not_run",
            "not_infer_grade",
            "same_route",
        ]
    );
    let at: Vec<&str> = [
        RouteLeftAt::Launch,
        RouteLeftAt::Session,
        RouteLeftAt::FirstRequest,
        RouteLeftAt::Skipped,
    ]
    .iter()
    .map(|a| a.as_str())
    .collect();
    assert_eq!(at, ["launch", "session", "first_request", "skipped"]);
}

/// A sentence that names why or when a route was left writes the record's own word.
#[test]
fn a_left_route_is_written_with_the_records_words() {
    assert_eq!(
        alloc::format!(
            "{} at {}",
            RouteLeft::RateLimited,
            RouteLeftAt::FirstRequest
        ),
        "rate_limited at first_request"
    );
    assert_eq!(
        alloc::format!("{} at {}", RouteLeft::SignedOut, RouteLeftAt::Launch),
        "signed_out at launch"
    );
}

#[test]
fn only_a_refusal_that_holds_for_the_run_lets_a_later_task_skip_the_route() {
    let held: Vec<&str> = (RouteLeft::ALL.iter())
        .filter(|c| c.holds_for_the_run())
        .map(|c| c.as_str())
        .collect();
    assert_eq!(held, ["unreachable", "signed_out", "quota"]);
}

#[test]
fn a_profile_without_a_protocol_states_acp() {
    let alt = AccessAlternative::new("antigravity").with_profile(Some("brief".into()));
    assert_eq!(alt.effective_protocol(), Some(AccessProtocol::Acp));
    let api = AccessAlternative::new("openrouter").with_protocol(Some(AccessProtocol::Api));
    assert_eq!(api.effective_protocol(), Some(AccessProtocol::Api));
    assert_eq!(AccessAlternative::new("codex").effective_protocol(), None);
}

#[test]
fn an_alternative_asks_its_own_route_and_names_its_own_fields() {
    let alt = AccessAlternative::new("claude-code")
        .with_protocol(Some(AccessProtocol::Acp))
        .with_model(Some("anthropic/claude-sonnet-4-6".into()))
        .with_effort(Some("high".into()));
    let route = alt.requirement(SelectionSite::Agent, 1);
    assert_eq!(route.via.as_deref(), Some("claude-code"));
    assert_eq!(route.protocol, Some(AccessProtocol::Acp));
    assert_eq!(route.effort.as_deref(), Some("high"));
    assert!(
        route.alternatives.is_empty(),
        "an alternative holds no list"
    );
    assert_eq!(route.access_field("via"), "agent.access.fallback[1].via");
    assert_eq!(
        route.effort_field(),
        "agent.access.fallback[1].reasoning.effort"
    );
    // The model is the caller's to apply: the route's requirement names none.
    assert_eq!(route.identity(), "via=claude-code;protocol=acp;effort=high");
}

#[test]
fn a_list_enters_the_identity_whole_and_its_absence_keeps_the_old_one() {
    let base = AccessRequirement::new()
        .with_via(Some("codex".into()))
        .with_protocol(Some(AccessProtocol::Acp))
        .with_effort(Some("low".into()));
    assert_eq!(base.identity(), "via=codex;protocol=acp;effort=low");
    let one = base.clone().with_alternatives(vec![
        AccessAlternative::new("claude-code")
            .with_protocol(Some(AccessProtocol::Acp))
            .with_model(Some("anthropic/claude-sonnet-4-6".into())),
    ]);
    assert_eq!(
        one.identity(),
        "via=codex;protocol=acp;fallback=[[\"claude-code\",\"acp\",null,null,\
         \"anthropic/claude-sonnet-4-6\",null]];effort=low"
    );
    let other = base.with_alternatives(vec![
        AccessAlternative::new("claude-code")
            .with_protocol(Some(AccessProtocol::Acp))
            .with_model(Some("anthropic/claude-haiku-4-5".into())),
    ]);
    assert_ne!(one.identity(), other.identity());
}

#[test]
fn a_quoted_word_cannot_spell_another_list() {
    let quote = AccessRequirement::new().with_alternatives(vec![
        AccessAlternative::new("a").with_effort(Some("x\"],[\"b".into())),
    ]);
    let two = AccessRequirement::new().with_alternatives(vec![
        AccessAlternative::new("a").with_effort(Some("x".into())),
        AccessAlternative::new("b"),
    ]);
    assert_ne!(quote.identity(), two.identity());
}

#[cfg(feature = "serde")]
#[test]
fn an_entry_holds_exactly_six_keys_and_null_where_nothing_was_left() {
    let served = RouteTried::new(
        1,
        Some("claude-code".into()),
        Some(AccessProtocol::Acp),
        Some("anthropic/claude-sonnet-4-6".into()),
    );
    let left = RouteTried::new(0, Some("codex".into()), None, Some("openai/gpt-5.5".into()))
        .left(RouteLeft::Unreachable, RouteLeftAt::Launch);
    let record = RouteTried::record(&[left, served]);
    let parsed: serde_json::Value = serde_json::from_str(&record).expect("JSON text");
    assert_eq!(
        parsed,
        serde_json::json!([
            {"index": 0, "via": "codex", "protocol": null, "model": "openai/gpt-5.5",
             "left": "unreachable", "at": "launch"},
            {"index": 1, "via": "claude-code", "protocol": "acp",
             "model": "anthropic/claude-sonnet-4-6", "left": null, "at": null},
        ])
    );
    assert!(!record.contains(' '), "compact: {record}");
}

#[cfg(feature = "serde")]
#[test]
fn the_receipt_carries_a_list_only_when_one_is_declared() {
    let bare = AccessRequirement::new().with_via(Some("codex".into()));
    assert_eq!(bare.to_json(), serde_json::json!({"via": "codex"}));
    let listed = bare.with_alternatives(vec![
        AccessAlternative::new("claude-code").with_protocol(Some(AccessProtocol::Acp)),
    ]);
    assert_eq!(
        listed.to_json(),
        serde_json::json!({"via": "codex",
            "alternatives": [{"via": "claude-code", "protocol": "acp"}]})
    );
}
