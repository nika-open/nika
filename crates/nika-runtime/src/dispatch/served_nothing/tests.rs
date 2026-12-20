// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Each class of « served nothing » the engine tells apart, and each failure that never hands
//! over, by value.

use nika_kernel::ai::harness::{HarnessError, TurnFailureCategory};
use nika_kernel::ai::provider::{ProviderError, ProviderHttpError};
use nika_types::access::{RouteLeft, RouteLeftAt};
use nika_types::cost::SpendOnFailure;
use nika_verb_agent::{AgentEvent, AgentObserver as _, VerbAgentError};
use nika_verb_infer::VerbInferError;

use nika_providers::served_nothing::typed;

use crate::agent_events::BufferingObserver;

use super::{agent, infer};

fn http(status: u16, code: Option<&str>, kind: Option<&str>) -> ProviderError {
    ProviderError::HttpResponse {
        details: ProviderHttpError::new(status, code, kind, None),
    }
}

fn call(source: ProviderError) -> VerbInferError {
    VerbInferError::ProviderCall {
        source,
        spend: Box::default(),
    }
}

#[test]
fn every_typed_refusal_of_a_first_request_names_its_class() {
    let cases: [(u16, Option<&str>, Option<&str>, RouteLeft); 10] = [
        // `OpenAI`'s error table: an exhausted prepaid balance is a billing refusal, on 429.
        (
            429,
            Some("credit_balance_exhausted"),
            None,
            RouteLeft::Billing,
        ),
        // Its note: the broader type of a billing error can still be `insufficient_quota`; the
        // code names the class.
        (
            429,
            Some("credit_balance_exhausted"),
            Some("insufficient_quota"),
            RouteLeft::Billing,
        ),
        (429, Some("insufficient_quota"), None, RouteLeft::Quota),
        (
            429,
            Some("rate_limit_exceeded"),
            Some("requests"),
            RouteLeft::RateLimited,
        ),
        (429, None, Some("rate_limit_error"), RouteLeft::RateLimited),
        (401, Some("invalid_api_key"), None, RouteLeft::SignedOut),
        (
            401,
            None,
            Some("authentication_error"),
            RouteLeft::SignedOut,
        ),
        (403, None, Some("permission_error"), RouteLeft::Permission),
        (404, Some("model_not_found"), None, RouteLeft::NotOffered),
        (
            404,
            Some("model_not_found"),
            Some("invalid_request_error"),
            RouteLeft::NotOffered,
        ),
    ];
    for (status, code, kind, class) in cases {
        assert_eq!(
            infer(&call(http(status, code, kind))),
            Some((class, RouteLeftAt::FirstRequest)),
            "{status} {code:?} {kind:?}"
        );
    }
}

#[test]
fn a_status_alone_an_untyped_or_a_content_refusal_never_hands_over() {
    let never: [(u16, Option<&str>, Option<&str>); 16] = [
        (403, None, None),
        (429, None, None),
        (400, None, Some("invalid_request_error")),
        (400, Some("context_length_exceeded"), None),
        (404, None, Some("not_found_error")),
        (503, None, None),
        (529, None, Some("overloaded_error")),
        (500, None, Some("server_error")),
        // A typed word on a server error says nothing about what was dispatched.
        (503, Some("rate_limit_exceeded"), None),
        (402, Some("key_limit_reached"), None),
        // A billing word a status alone stamps (any 402).
        (402, Some("credit_balance_exhausted"), None),
        // A region refusal its provider documents by status and message only, and a spend
        // limit whose word the kernel's vocabulary does not carry.
        (
            403,
            Some("unsupported_country_region_territory"),
            Some("request_forbidden"),
        ),
        (429, Some("project_spend_limit_exceeded"), None),
        // An in-band stream error, filed under a status the wire chose, once content began.
        (400, None, Some("rate_limit_error")),
        (400, None, Some("permission_error")),
        (400, None, Some("authentication_error")),
    ];
    for (status, code, kind) in never {
        assert_eq!(
            infer(&call(http(status, code, kind))),
            None,
            "{status} {code:?} {kind:?}"
        );
    }
    let words = ProviderError::HttpResponse {
        details: ProviderHttpError::new(403, None, None, None)
            .with_message("Key limit exceeded (total limit)", &[]),
    };
    assert_eq!(
        infer(&call(words)),
        None,
        "the provider's words are never the class"
    );
    let connection = ProviderError::Connection {
        reason: "reset".to_owned(),
    };
    assert_eq!(infer(&call(connection)), None, "a lost connection");
}

#[test]
fn a_refusal_after_an_answered_round_trip_never_hands_over() {
    let mut spend = SpendOnFailure::default();
    spend.usage.input_tokens = 12;
    spend.usage.output_tokens = 30;
    let repaired = VerbInferError::ProviderCall {
        source: http(429, Some("rate_limit_exceeded"), None),
        spend: Box::new(spend),
    };
    assert_eq!(
        infer(&repaired),
        None,
        "a schema repair after an answer is work begun"
    );
}

/// No event of an attempt: what a route that served nothing leaves.
fn quiet() -> BufferingObserver {
    BufferingObserver::new()
}

#[test]
fn a_seat_hands_over_only_for_its_session_refused_before_the_prompt() {
    let selection = HarnessError::Selection {
        reason: "the session offers no `gpt-6`".to_owned(),
        selection: None,
    };
    assert_eq!(
        infer(&VerbInferError::Harness { source: selection }),
        Some((RouteLeft::NotOffered, RouteLeftAt::Session))
    );
    // The same selection not held once the prompt went out: the turn ran, work began.
    let moved = || HarnessError::SelectionAfterPrompt {
        reason: "the route moved model=gpt-5 during the turn".to_owned(),
    };
    assert_eq!(infer(&VerbInferError::Harness { source: moved() }), None);
    let err = VerbAgentError::Harness {
        source: moved(),
        spend: Box::default(),
    };
    assert_eq!(agent(&err, (&quiet(), 0)), None, "an agent's moved turn");
    let after_prompt = [
        HarnessError::Unavailable {
            reason: "sign-in expired".to_owned(),
        },
        HarnessError::Refused {
            reason: "refused".to_owned(),
        },
        HarnessError::Session {
            reason: "the process exited".to_owned(),
        },
        HarnessError::TurnFailed {
            category: TurnFailureCategory::Limit,
            retry_offered: false,
            reason: "usage limit reached".to_owned(),
            quota: None,
        },
    ];
    for source in after_prompt {
        let class = source.class();
        let err = VerbAgentError::Harness {
            source,
            spend: Box::default(),
        };
        assert_eq!(agent(&err, (&quiet(), 0)), None, "{class}");
    }
}

#[test]
fn an_agent_loop_hands_over_only_before_its_first_turn_answered() {
    let refused = |spend: SpendOnFailure| VerbAgentError::Inference {
        source: http(401, Some("invalid_api_key"), None),
        spend: Box::new(spend),
    };
    assert_eq!(
        agent(&refused(SpendOnFailure::default()), (&quiet(), 0)),
        Some((RouteLeft::SignedOut, RouteLeftAt::FirstRequest))
    );
    let mut answered = SpendOnFailure::default();
    answered.usage.output_tokens = 40;
    assert_eq!(
        agent(&refused(answered), (&quiet(), 0)),
        None,
        "a turn that answered is work begun"
    );
    let calls = vec![nika_types::cost::InferenceCall::new(); 2];
    let second = SpendOnFailure::default().with_inference_calls(calls);
    assert_eq!(
        agent(&refused(second), (&quiet(), 0)),
        None,
        "a second request is not the first"
    );
}

/// The attempt's own events decide where its error alone cannot: a provider that attaches no
/// observation to its spend still left a tool that ran, a turn past the first or a seat's
/// report of a prompted turn, and none of them hands over. What the attempt did before its
/// first request (the loop opened, its first turn asked, a session opened) does not count, nor
/// does an earlier attempt's event.
#[test]
fn an_attempt_whose_events_show_a_request_never_hands_over() {
    let refused = || VerbAgentError::Inference {
        source: http(429, Some("rate_limit_exceeded"), None),
        spend: Box::default(),
    };
    let seat = || VerbAgentError::Harness {
        source: HarnessError::Selection {
            reason: "the session offers no `gpt-6`".to_owned(),
            selection: None,
        },
        spend: Box::default(),
    };
    let with = |events: &[AgentEvent]| {
        let buffer = BufferingObserver::new();
        for event in events {
            buffer.on_event(event);
        }
        buffer
    };
    let tool = AgentEvent::ToolCompleted {
        turn: 1,
        name: "nika:read".to_owned(),
        is_error: false,
    };
    let opening = [
        AgentEvent::RunStarted {
            model: "openai/gpt-6".to_owned(),
            universe: 1,
            routed: false,
        },
        AgentEvent::TurnStarted { turn: 1 },
    ];
    assert_eq!(
        agent(&refused(), (&with(&opening), 0)),
        Some((RouteLeft::RateLimited, RouteLeftAt::FirstRequest)),
        "the loop's opening is no request"
    );
    let ran = [opening[0].clone(), opening[1].clone(), tool.clone()];
    assert_eq!(agent(&refused(), (&with(&ran), 0)), None, "a tool ran");
    let second = [AgentEvent::TurnStarted { turn: 2 }];
    assert_eq!(agent(&refused(), (&with(&second), 0)), None, "turn 2");
    let reported = AgentEvent::HarnessTurnFailed {
        usage: None,
        seat: Box::new(nika_verb_agent::SeatReport::new()),
        model_reported: None,
        model_reported_source: None,
    };
    assert_eq!(
        agent(&seat(), (&with(&[reported]), 0)),
        None,
        "a prompted turn"
    );
    assert_eq!(
        agent(&refused(), (&with(&[tool]), 1)),
        Some((RouteLeft::RateLimited, RouteLeftAt::FirstRequest)),
        "an earlier attempt's tool is that attempt's"
    );
}

#[test]
fn a_typed_word_counts_only_on_the_status_its_provider_documents() {
    let server = ProviderHttpError::new(500, Some("insufficient_quota"), None, None);
    assert_eq!(typed(&server), None);
    let client = ProviderHttpError::new(429, Some("insufficient_quota"), None, None);
    assert_eq!(typed(&client), Some(RouteLeft::Quota));
    let elsewhere = ProviderHttpError::new(403, Some("model_not_found"), None, None);
    assert_eq!(typed(&elsewhere), None);
}

/// A seat whose one turn ran and completed while its agent moved the model the client had
/// applied (a `config_option_update` · its read-back after the turn).
#[cfg(feature = "access-harness")]
struct MovedSeat;

#[cfg(feature = "access-harness")]
impl nika_kernel::ai::harness::DynAgentBackend for MovedSeat {
    fn run_agent_boxed(
        &self,
        request: nika_kernel::ai::harness::HarnessRequest,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<
                    Output = Result<nika_kernel::ai::harness::HarnessEventStream, HarnessError>,
                > + Send
                + '_,
        >,
    > {
        use nika_kernel::ai::harness::{HarnessEvent, HarnessEventStream, HarnessOutcome};
        let mut outcome = HarnessOutcome::new("an answer under another model");
        outcome.selection.model_option = Some("model".to_owned());
        outcome.selection.transmitted_model = request.requested_model;
        outcome.selection.changed_mid_turn = vec!["model=openai/gpt-5-mini".to_owned()];
        let completed = Ok(HarnessEvent::Completed {
            outcome: Box::new(outcome),
        });
        Box::pin(async move {
            Ok(Box::pin(futures_util::stream::iter([completed])) as HarnessEventStream)
        })
    }
}

/// The `agent:` verb's own error for a seat whose agent moved the applied model during its
/// turn never says the route served nothing, even read without the attempt's events: the turn
/// ran, so the refusal is the after-prompt one, whatever else the runtime reads (spec 01 §run ·
/// When none does: a turn that emitted anything).
#[cfg(feature = "access-harness")]
#[tokio::test]
async fn an_agent_turn_that_moved_its_selection_never_serves_nothing_by_its_error_alone() {
    use nika_types::access::{AccessProtocol, AccessRequirement};
    use std::sync::Arc;
    let seat = nika_verb_agent::harness_path::HarnessSeat::new(Arc::new(MovedSeat), "/tmp");
    let verb = nika_verb_agent::AgentVerb::new(
        Arc::new(nika_kernel_mock::MockProvider::new("mock")),
        Arc::new(nika_verb_invoke::InvokeVerb::new(Arc::new(
            nika_kernel_mock::MockToolExecutor::new(),
        ))),
        Arc::new(nika_kernel_mock::MockToolDefinitionProvider::new()),
        "openai/gpt-6-astra",
    )
    .with_harness_seat(seat);
    let codex = AccessRequirement::new()
        .with_via(Some("codex".into()))
        .with_protocol(Some(AccessProtocol::Acp));
    let input = nika_verb_agent::AgentInput::new("write the brief").with_requirement(Some(&codex));
    let Err(err) = verb.run(input).await else {
        panic!("an explicit selection the agent moved is refused");
    };
    assert!(
        matches!(
            &err,
            VerbAgentError::Harness {
                source: HarnessError::SelectionAfterPrompt { .. },
                ..
            }
        ),
        "{err:?}"
    );
    assert_eq!(agent(&err, (&quiet(), 0)), None);
}
