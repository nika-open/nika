// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The harness seam's own tests: the observations, outcomes and requests it shapes.

use super::*;

fn _assert_send<T: Send>() {}

/// Spec 17 §Harness image observations · an image read from a session folder: its source,
/// no call id, no reported path, a file the client read, and its four keys of its own,
/// beside the received digest and size; the saved path once written. A session image keeps
/// the call's id and no folder key.
#[test]
fn a_folder_image_observation_names_its_folder_entry_and_no_call() {
    let mut image = HarnessImage::new("internal-key");
    image.mime_type = Some("image/jpeg".to_owned());
    image.received_bytes = Some(141);
    image.sha256 = Some("5fd3".to_owned());
    image.reported_saved_path = Some("/never/written".to_owned());
    image.folder = Some(HarnessFolderImage::new(
        "antigravity",
        "boat.jpg",
        1_784_808_566_588,
    ));
    image.saved_path = Some("./out/boat.jpg".to_owned());
    assert_eq!(
        image.observation(),
        serde_json::json!({"schema": "nika/harness-image-observation@1",
            "source": "seat_session_folder", "tool_call_id": null,
            "mime_type": "image/jpeg", "received_bytes": 141, "blob": null,
            "storage": "unconfirmed", "storage_failure": null, "received_sha256": "5fd3",
            "reported_saved_path": null, "file_verified": true,
            "permission_evidence": "separate permit_checked frames", "seat": "antigravity",
            "folder_entry": "boat.jpg", "file_mtime_ms": 1_784_808_566_588_u64,
            "request_tool_call_id": null, "saved_path": "./out/boat.jpg"})
    );
    let session = HarnessImage::new("ig-1").observation();
    assert_eq!(session["source"], "harness_reported");
    assert_eq!(session["tool_call_id"], "ig-1");
    assert!(session.get("folder_entry").is_none() && session.get("seat").is_none());
}

/// Spec 17 §An image the engine drew · its observation names `engine_draw`, the id of its
/// request record, the declared model, no reported path and no file read, with the keys of
/// every observation; the saved path once written (fixture 043's key set).
#[test]
fn an_engine_drawn_image_observation_names_its_model_and_no_reported_path() {
    let mut image = HarnessImage::new("nika-draw-1");
    image.mime_type = Some("image/png".to_owned());
    image.received_bytes = Some(67);
    image.sha256 = Some("e124".to_owned());
    image.reported_saved_path = Some("/never/written".to_owned());
    image.drawn_by = Some("mock/mock-image-1".to_owned());
    image.saved_path = Some("./out/banner.png".to_owned());
    assert_eq!(
        image.observation(),
        serde_json::json!({"schema": "nika/harness-image-observation@2",
            "source": "engine_draw", "tool_call_id": "nika-draw-1",
            "mime_type": "image/png", "received_bytes": 67, "blob": null,
            "storage": "unconfirmed", "storage_failure": null, "received_sha256": "e124",
            "reported_saved_path": null, "file_verified": false,
            "permission_evidence": "separate permit_checked frames",
            "model": "mock/mock-image-1", "saved_path": "./out/banner.png"})
    );
}

/// A request reads no session folder unless the task declares `images:`, and announces no
/// session unless asked.
#[test]
fn a_request_declares_its_images_only_when_asked() {
    let request = HarnessRequest::new("p", "/tmp");
    assert_eq!(request.declared_images, None);
    assert!(!request.announce_session);
    let request = request
        .with_declared_images(DeclaredImages::Save)
        .with_announced_session();
    assert_eq!(request.declared_images, Some(DeclaredImages::Save));
    assert!(request.announce_session);
}

#[test]
fn the_seam_is_send_and_the_bound_form_compiles() {
    // The trait_variant contract, as the house USES it: the Dyn
    // form is a Send-variant GENERIC BOUND (`P: ProviderInferDyn`
    // in verb-agent — never a `dyn` object). The generic witness
    // compiling IS the assertion.
    fn _takes_bound<B: AgentBackendDyn>(_: &B) {}
    _assert_send::<HarnessRequest>();
    _assert_send::<HarnessOutcome>();
    _assert_send::<HarnessError>();
    _assert_send::<PermissionReply>();
    _assert_send::<FollowUpReply>();
}

/// The follow-up lane delivers the one prompt it is given; a request keeps no room for a
/// follow-up unless asked.
#[test]
fn the_follow_up_lane_sends_its_one_prompt() {
    let (tx, rx) = std::sync::mpsc::channel();
    FollowUpReply::new(Box::new(move |prompt| {
        let _ = tx.send(prompt);
    }))
    .prompt("repair".to_owned());
    assert_eq!(rx.try_recv().as_deref(), Ok("repair"));
    assert!(rx.try_recv().is_err(), "one prompt, never two");
    assert!(!HarnessRequest::new("p", "/tmp").follow_up);
    assert!(HarnessRequest::new("p", "/tmp").with_follow_up().follow_up);
}

/// A request asks no stop unless given one, and carries the very stop it was given.
#[test]
fn a_request_carries_the_stop_it_was_given() {
    assert!(HarnessRequest::new("p", "/tmp").stop.is_none());
    let stop = HarnessStop::new();
    let request = HarnessRequest::new("p", "/tmp").with_stop(stop.clone());
    assert_eq!(request.stop.as_ref(), Some(&stop));
    assert_ne!(request, HarnessRequest::new("p", "/tmp"));
}

/// Under an exact selection only a move of an APPLIED dimension refuses;
/// a dimension nobody set stays a receipt fact.
#[test]
fn only_a_move_of_an_applied_dimension_refuses() {
    let mut selection = HarnessSelection {
        changed_mid_turn: vec!["model=sonnet".into(), "effort=low".into()],
        ..HarnessSelection::default()
    };
    assert!(selection.moved_refusal().is_none(), "nothing was applied");
    let reason = |selection: &HarnessSelection| match selection.moved_refusal() {
        Some(HarnessError::SelectionAfterPrompt { reason }) => reason,
        _ => String::new(),
    };
    selection.transmitted_effort = Some("max".into());
    let effort_only = reason(&selection);
    assert!(effort_only.contains("effort=low"), "{effort_only}");
    assert!(!effort_only.contains("model=sonnet"), "{effort_only}");
    selection.transmitted_model = Some("opus".into());
    let both = reason(&selection);
    assert!(both.contains("model=sonnet · effort=low"), "{both}");
    assert!(both.contains("an explicit selection is exact"), "{both}");
}

/// A model the client only held, because the task named none, is not a pin: its move
/// stays a receipt fact, and the same move of a model that was asked for refuses.
#[test]
fn a_move_of_a_held_model_stays_a_fact() {
    let mut selection = HarnessSelection {
        transmitted_model: Some("haiku".into()),
        held_model: true,
        changed_mid_turn: vec!["model=sonnet".into()],
        ..HarnessSelection::default()
    };
    assert!(selection.moved_refusal().is_none(), "a hold is not a pin");
    selection.held_model = false;
    let reason = match selection.moved_refusal() {
        Some(HarnessError::SelectionAfterPrompt { reason }) => reason,
        _ => String::new(),
    };
    assert!(
        reason.contains("model=sonnet"),
        "a pinned model that moved refuses: {reason:?}"
    );
}

/// A service tier is an applied dimension like the others: its move refuses the answer
/// only when a tier was sent, and it never makes another dimension's move a refusal.
#[test]
fn a_moved_service_tier_refuses_only_when_a_tier_was_applied() {
    let mut selection = HarnessSelection {
        changed_mid_turn: vec!["service_tier=off".into(), "effort=low".into()],
        ..HarnessSelection::default()
    };
    assert!(selection.moved_refusal().is_none(), "no tier was applied");
    let reason = |selection: &HarnessSelection| match selection.moved_refusal() {
        Some(HarnessError::SelectionAfterPrompt { reason }) => reason,
        _ => String::new(),
    };
    selection.transmitted_service_tier = Some("on".into());
    let tier_only = reason(&selection);
    assert!(tier_only.contains("service_tier=off"), "{tier_only}");
    assert!(!tier_only.contains("effort=low"), "{tier_only}");
    assert!(
        tier_only.contains("an explicit selection is exact"),
        "{tier_only}"
    );
}

/// No tier asked is the default: nothing to send, nothing recorded.
#[test]
fn a_request_asks_no_service_tier_unless_told() {
    let plain = HarnessRequest::new("do the thing", "/tmp/project");
    assert_eq!(plain.requested_service_tier, None);
    let fast = plain
        .clone()
        .with_requested_service_tier(Some("fast".to_owned()));
    assert_eq!(fast.requested_service_tier.as_deref(), Some("fast"));
    assert_eq!(fast.with_requested_service_tier(None), plain);
    let untouched = HarnessSelection::default();
    assert_eq!(untouched.service_tier_option, None);
    assert_eq!(untouched.offered_service_tier, None);
    assert_eq!(untouched.transmitted_service_tier, None);
    assert_eq!(untouched.configured_service_tier, None);
    assert_eq!(untouched.configured_service_tier_source, None);
}

/// An escalation is empty until it names a network target or a widening, and
/// each builder sets exactly its own field.
#[test]
fn an_escalation_names_what_the_command_reaches_beyond_running() {
    assert!(HarnessEscalation::new().is_empty());
    let network = HarnessEscalation::new().with_network("socks5Tcp://exfil.example");
    assert_eq!(
        network.network.as_deref(),
        Some("socks5Tcp://exfil.example")
    );
    assert!(network.widens.is_none() && !network.is_empty());
    let widens = HarnessEscalation::new().with_widens("write /");
    assert_eq!(widens.widens.as_deref(), Some("write /"));
    assert!(widens.network.is_none() && !widens.is_empty());
    let mcp = HarnessEscalation::new().with_mcp("web");
    assert_eq!(mcp.mcp.as_deref(), Some("web"));
    assert!(mcp.network.is_none() && mcp.widens.is_none() && !mcp.is_empty());
    let run = HarnessEscalation::new().with_escalated_command("curl -sS https://example.com");
    assert_eq!(
        run.escalated_command.as_deref(),
        Some("curl -sS https://example.com")
    );
    assert!(run.mcp.is_none() && run.network.is_none() && !run.is_empty());
}

#[test]
fn request_constructor_carries_the_narrow_waist() {
    let r = HarnessRequest::new("do the thing", "/tmp/project")
        .with_system("you are terse")
        .with_requested_model("qwen/qwen3");
    assert_eq!(r.prompt, "do the thing");
    assert_eq!(r.system.as_deref(), Some("you are terse"));
    assert_eq!(r.cwd, std::path::PathBuf::from("/tmp/project"));
    assert_eq!(r.requested_model.as_deref(), Some("qwen/qwen3"));
}

#[test]
fn outcome_honesty_defaults_are_absent_never_zero() {
    // usage None stays None (A-7: unknown is never $0/0 tokens) ·
    // observed_model None means "not observable", never "same as
    // requested".
    let o = HarnessOutcome::new("done");
    assert_eq!(o.output, "done");
    assert!(o.usage.is_none());
    assert!(o.observed_model.is_none());
    // No stop reason, no report, no estimate: unknown, never a completion or a zero.
    assert!(o.stop_reason.is_none() && o.usage_source.is_none());
    assert!(o.context.is_none() && o.cost_estimate.is_none());
    assert!(o.selection.configured_model.is_none());
}

/// One message is the whole text; a turn of several is judged on its last one while the
/// whole text stays the record's.
#[test]
fn the_last_message_is_the_whole_text_unless_the_turn_held_several() {
    let one = HarnessOutcome::new("{\"a\":1}");
    assert_eq!(one.last_message(), "{\"a\":1}");
    let mut several = HarnessOutcome::new("I will read it.{\"a\":1}")
        .with_stop_reason(HarnessStopReason::EndTurn);
    several.last_message = Some("{\"a\":1}".to_owned());
    assert_eq!(several.last_message(), "{\"a\":1}");
    assert_eq!(several.output, "I will read it.{\"a\":1}");
    assert_eq!(several.stop_reason, Some(HarnessStopReason::EndTurn));
    assert_eq!(
        ModelProvenance::AdapterUsageUpdate.as_str(),
        "adapter_usage_update"
    );
}

#[test]
fn only_the_session_death_is_transient() {
    assert!(
        HarnessError::Session {
            reason: "pipe closed".into()
        }
        .is_transient()
    );
    assert!(
        !HarnessError::Unavailable {
            reason: "binary absent".into()
        }
        .is_transient()
    );
    assert!(
        !HarnessError::Refused {
            reason: "auth absent".into()
        }
        .is_transient()
    );
}

/// A host sandbox that denies the agent application its local port is named, says nothing was
/// spent and what to do, and is never retried: the same sandbox denies it again (measured on
/// Antigravity CLI 1.5.29 under a Codex workspace sandbox, 16 December 2026).
#[test]
fn a_host_sandbox_that_denies_a_local_port_is_named_and_never_retried() {
    let denied = HarnessError::Session {
        reason: "Failed to start Antigravity: language server failed to start: listen tcp \
                 127.0.0.1:0: bind: operation not permitted (jsonrpc -32603)"
            .into(),
    };
    assert!(
        !denied.is_transient(),
        "a retry in the same sandbox fails the same way"
    );
    assert_eq!(
        denied.class(),
        "session",
        "the closed class word is unchanged"
    );
    let message = denied.to_string();
    assert!(
        message.starts_with("harness session failed: Failed to start Antigravity:"),
        "the application's own words come first: {message}"
    );
    assert!(
        message.contains("the sandbox this run is in denies it a local port")
            && message.contains("No prompt was sent and nothing was spent")
            && message.contains("run it outside the sandbox"),
        "{message}"
    );
    let died = HarnessError::Session {
        reason: "transport: broken pipe".into(),
    };
    assert!(died.is_transient(), "a session death stays transient");
    assert_eq!(
        died.to_string(),
        "harness session failed: transport: broken pipe"
    );
}

/// A failed turn is its own class. The adapter's offer of a retry is its transience and
/// picks the diagnostic number it reads under (the session row when a retry may heal it,
/// the refusal row otherwise); the category never does. The other four classes keep their
/// word and their number.
#[test]
fn a_failed_turn_is_its_own_class_and_the_offered_retry_is_its_transience() {
    use nika_error::traits::NikaErrorCode as _;
    let failed = |category, retry_offered| HarnessError::TurnFailed {
        category,
        retry_offered,
        reason: "the harness reported a failed turn".into(),
        quota: None,
    };
    for category in [
        TurnFailureCategory::Limit,
        TurnFailureCategory::Request,
        TurnFailureCategory::Service,
        TurnFailureCategory::Access,
        TurnFailureCategory::Unknown,
    ] {
        for (retry_offered, number) in [(true, "NIKA-1804"), (false, "NIKA-1805")] {
            let failure = failed(category, retry_offered);
            assert_eq!(failure.class(), "turn_failed");
            assert_eq!(failure.is_transient(), retry_offered, "{category:?}");
            assert_eq!(failure.nika_code().to_string(), number, "{category:?}");
            assert_eq!(failure.to_string(), "the harness reported a failed turn");
        }
    }
    let reason = || "x".to_owned();
    for (error, class, number) in [
        (
            HarnessError::Unavailable { reason: reason() },
            "unavailable",
            "NIKA-1803",
        ),
        (
            HarnessError::Session { reason: reason() },
            "session",
            "NIKA-1804",
        ),
        (
            HarnessError::Refused { reason: reason() },
            "refused",
            "NIKA-1805",
        ),
        (
            HarnessError::Selection {
                reason: reason(),
                selection: None,
            },
            "selection",
            "NIKA-1805",
        ),
        (
            HarnessError::SelectionAfterPrompt { reason: reason() },
            "selection",
            "NIKA-1805",
        ),
    ] {
        assert_eq!(error.class(), class);
        assert_eq!(error.nika_code().to_string(), number, "{class}");
    }
}

#[test]
fn the_reply_lane_delivers_exactly_once() {
    // `respond` consumes the lane — one question, one answer; the
    // move semantics ARE the never-twice proof (a second call does
    // not compile). The delivered decision arrives verbatim.
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU8, Ordering};
    let seen = Arc::new(AtomicU8::new(0));
    let seen_in = Arc::clone(&seen);
    let reply = PermissionReply::new(Box::new(move |decision| {
        // Same-crate match: `#[non_exhaustive]` binds downstream
        // crates only, so the arms stay exhaustive here on purpose
        // (a new variant is a COMPILE error until this learns it).
        let code = match decision {
            PermissionDecision::AllowOnce => 1,
            PermissionDecision::Deny => 2,
        };
        seen_in.store(code, Ordering::SeqCst);
    }));
    reply.respond(PermissionDecision::Deny);
    assert_eq!(
        seen.load(Ordering::SeqCst),
        2,
        "the verdict must arrive verbatim"
    );
}
