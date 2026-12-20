// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The walk over a list's routes by value: where a task starts, when the next route takes over
//! and when it never does, and the record each settles with.

use nika_types::access::{AccessProtocol, AccessRequirement, RouteLeft, RouteLeftAt};
use serde_json::{Value, json};

use super::RouteWalk;

/// A walk over `routes` (`via`, model, admitted at launch, class of a launch refusal), standing
/// on its first usable route.
fn walk(routes: &[(&str, &str, bool, Option<RouteLeft>)]) -> RouteWalk {
    let mut walk = RouteWalk {
        count: routes.len(),
        ..RouteWalk::default()
    };
    for (via, model, admitted, left) in routes {
        let asked = AccessRequirement::new()
            .with_via(Some((*via).to_owned()))
            .with_protocol(Some(AccessProtocol::Acp));
        walk.asked.push((Some(asked), Some((*model).to_owned())));
        walk.admitted.push((*admitted, *left));
    }
    walk.at = walk.first_usable(0).unwrap_or(0);
    walk
}

fn record(walk: &RouteWalk) -> Value {
    serde_json::from_str(&walk.record().expect("a list records")).expect("JSON text")
}

const CODEX: (&str, &str, bool, Option<RouteLeft>) = ("codex", "openai/gpt-5.5", true, None);
const CLAUDE: (&str, &str, bool, Option<RouteLeft>) =
    ("claude-code", "anthropic/claude-sonnet-4-6", true, None);

fn entry(index: usize, via: &str, model: &str, left: Option<(&str, &str)>) -> Value {
    json!({
        "index": index, "via": via, "protocol": "acp", "model": model,
        "left": left.map(|(class, _)| class), "at": left.map(|(_, at)| at),
    })
}

#[test]
fn a_route_refused_at_launch_is_recorded_and_the_task_starts_on_the_next() {
    let mut walk = walk(&[
        (
            "codex",
            "openai/gpt-5.5",
            false,
            Some(RouteLeft::Unreachable),
        ),
        CLAUDE,
    ]);
    assert_eq!(walk.route(), 1);
    walk.served();
    assert_eq!(
        record(&walk),
        json!([
            entry(
                0,
                "codex",
                "openai/gpt-5.5",
                Some(("unreachable", "launch"))
            ),
            entry(1, "claude-code", "anthropic/claude-sonnet-4-6", None),
        ])
    );
}

#[test]
fn a_session_refused_before_its_prompt_hands_over_and_the_next_serves() {
    let mut walk = walk(&[CODEX, CLAUDE]);
    assert_eq!(walk.route(), 0);
    walk.attempt_failed(Some((RouteLeft::NotOffered, RouteLeftAt::Session)));
    assert!(walk.hand_over());
    assert_eq!(walk.route(), 1);
    walk.served();
    assert_eq!(
        record(&walk),
        json!([
            entry(
                0,
                "codex",
                "openai/gpt-5.5",
                Some(("not_offered", "session"))
            ),
            entry(1, "claude-code", "anthropic/claude-sonnet-4-6", None),
        ])
    );
}

#[test]
fn a_failure_that_served_something_or_is_unknown_never_hands_over() {
    let mut walk = walk(&[CODEX, CLAUDE]);
    walk.attempt_failed(None);
    assert!(
        !walk.hand_over(),
        "a typed failure once the prompt was sent"
    );
    walk.failed();
    assert_eq!(
        record(&walk),
        json!([entry(0, "codex", "openai/gpt-5.5", None)])
    );
}

#[test]
fn every_attempt_on_a_route_must_have_served_nothing() {
    let mut walk = walk(&[CODEX, CLAUDE]);
    walk.attempt_failed(Some((RouteLeft::RateLimited, RouteLeftAt::FirstRequest)));
    walk.attempt_failed(None);
    assert!(
        !walk.hand_over(),
        "a retry that met another failure keeps the route"
    );
    walk.failed();
    assert_eq!(walk.tried.len(), 1);
    assert_eq!(walk.tried[0].left, None);
}

#[test]
fn the_last_route_that_served_nothing_records_its_class() {
    let mut walk = walk(&[CODEX, CLAUDE]);
    walk.attempt_failed(Some((RouteLeft::Quota, RouteLeftAt::FirstRequest)));
    assert!(walk.hand_over());
    walk.attempt_failed(Some((RouteLeft::SignedOut, RouteLeftAt::Session)));
    assert!(!walk.hand_over(), "no route is left");
    walk.failed();
    assert_eq!(
        record(&walk),
        json!([
            entry(
                0,
                "codex",
                "openai/gpt-5.5",
                Some(("quota", "first_request"))
            ),
            entry(
                1,
                "claude-code",
                "anthropic/claude-sonnet-4-6",
                Some(("signed_out", "session"))
            ),
        ])
    );
}

#[test]
fn a_timeout_leaves_the_route_in_force_with_no_class() {
    let mut walk = walk(&[CODEX, CLAUDE]);
    walk.attempt_failed(Some((RouteLeft::RateLimited, RouteLeftAt::FirstRequest)));
    // The task's `timeout:` fires during the retry's wait: the outcome is unknown.
    walk.unsettled();
    assert_eq!(
        record(&walk),
        json!([entry(0, "codex", "openai/gpt-5.5", None)])
    );
}

#[test]
fn an_alternative_equal_to_the_rendered_selection_is_skipped_never_tried_twice() {
    let mut walk = walk(&[CODEX, CODEX, CLAUDE]);
    walk.attempt_failed(Some((RouteLeft::NotOffered, RouteLeftAt::Session)));
    assert!(walk.hand_over());
    assert_eq!(walk.route(), 2, "the second codex is the selection again");
    walk.served();
    assert_eq!(
        record(&walk),
        json!([
            entry(
                0,
                "codex",
                "openai/gpt-5.5",
                Some(("not_offered", "session"))
            ),
            entry(
                1,
                "codex",
                "openai/gpt-5.5",
                Some(("same_route", "skipped"))
            ),
            entry(2, "claude-code", "anthropic/claude-sonnet-4-6", None),
        ])
    );
}

#[test]
fn a_task_without_a_list_records_nothing() {
    let mut walk = RouteWalk::default();
    walk.attempt_failed(Some((RouteLeft::Quota, RouteLeftAt::FirstRequest)));
    assert!(!walk.hand_over());
    walk.failed();
    walk.served();
    assert_eq!(walk.record(), None);
    assert_eq!(walk.route(), 0);
}

#[test]
fn a_rehearsal_never_hands_its_task_to_a_real_route() {
    let mut walk = RouteWalk {
        count: 3,
        ..RouteWalk::default()
    };
    for (via, model) in [
        ("mock", "mock/echo"),
        ("mock", "mock/decision"),
        ("openrouter", "openrouter/openai/gpt-5.5"),
    ] {
        let asked = AccessRequirement::new()
            .with_via(Some(via.to_owned()))
            .with_protocol(Some(AccessProtocol::Api));
        walk.asked.push((Some(asked), Some(model.to_owned())));
        walk.admitted.push((true, None));
    }
    walk.keep_rehearsals();
    assert_eq!(walk.count, 2, "the list stops before the real route");
    walk.attempt_failed(Some((RouteLeft::Quota, RouteLeftAt::FirstRequest)));
    assert!(walk.hand_over(), "a rehearsal may hand over to a rehearsal");
    walk.attempt_failed(Some((RouteLeft::Quota, RouteLeftAt::FirstRequest)));
    assert!(!walk.hand_over(), "never to the real route behind it");
    assert_eq!(walk.route(), 1);
}

#[test]
fn a_real_selection_keeps_its_whole_list() {
    let mut walk = walk(&[CODEX, CLAUDE]);
    walk.keep_rehearsals();
    assert_eq!(walk.count, 2);
}
