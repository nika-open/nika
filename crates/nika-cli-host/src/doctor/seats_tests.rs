// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `nika doctor --seats` lists what each session offered through the tokens
//! and reasons `nika serve` carries: the offers below are the ones
//! Antigravity 1.5.23 and codex-acp 1.13.1 returned on 3 December 2026
//! (#2018). No session is opened here: the probe and the reader are scripted.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::sync::Mutex;

use nika_harness::offer::MAX_REASON_BYTES;

use super::*;

const PLAIN: Theme = Theme::new(false, false, false);

fn antigravity_offer() -> SessionOffer {
    SessionOffer::new(
        ModelOffer::SessionDefault {
            current: Some("gemini-4-neon".to_owned()),
        },
        EffortOffer::Offered {
            option: "thought_level".to_owned(),
            values: ["low", "medium", "high", "xhigh"]
                .map(str::to_owned)
                .to_vec(),
            omitted: 0,
            current: Some("high".to_owned()),
        },
        ServiceTierOffer::NotOffered,
    )
    .with_agent(Some("agy".to_owned()), Some("1.5.23".to_owned()))
    .with_models(
        ["gemini-4-neon", "gemini-4-carbon", "gemini-4-hydrogen"]
            .map(str::to_owned)
            .to_vec(),
    )
}

fn codex_offer() -> SessionOffer {
    SessionOffer::new(
        ModelOffer::SessionDefault {
            current: Some("gpt-6.1-sol".to_owned()),
        },
        EffortOffer::Offered {
            option: "reasoning_effort".to_owned(),
            values: ["low", "medium", "high", "xhigh", "max", "ultra"]
                .map(str::to_owned)
                .to_vec(),
            omitted: 0,
            current: Some("ultra".to_owned()),
        },
        ServiceTierOffer::Offered {
            option: "fast-mode".to_owned(),
            tiers: vec![ServiceTier::Standard, ServiceTier::Fast],
            current: Some(ServiceTier::Standard),
        },
    )
    .with_agent(
        Some("@agentclientprotocol/codex-acp".to_owned()),
        Some("1.13.1".to_owned()),
    )
    .with_models(
        ["gpt-6.1-sol", "gpt-6-astra", "gpt-6-sol", "gpt-6-luna"]
            .map(str::to_owned)
            .to_vec(),
    )
}

fn offered(seat: &str, offer: SessionOffer) -> SeatReading {
    SeatReading::of(seat.to_owned(), Ok(offer))
}

fn failed(seat: &str, error: HarnessError) -> SeatReading {
    SeatReading::of(seat.to_owned(), Err(error))
}

fn line_of<'a>(text: &'a str, seat: &str) -> &'a str {
    text.lines()
        .find(|line| line.contains(&format!("{seat} —")))
        .unwrap_or_default()
}

/// Whether `json` holds a control or a format character, raw or escaped.
fn assert_clean(json: &str) {
    for c in json.chars() {
        assert!(
            !(c.is_control() || nika_kernel::ai::text::invisible(c)),
            "U+{:04X} in {json}",
            u32::from(c)
        );
    }
    assert!(!json.contains("\\u"), "an escaped character in {json}");
}

fn probed(seat: &str, ready: bool) -> Probed {
    Probed {
        seat: seat.to_owned(),
        ready,
    }
}

/// An answer after `yields` turns of the runtime: a later answer for an
/// earlier seat proves the rows keep the seats' order, not the answers'.
async fn after(
    yields: usize,
    answer: Result<SessionOffer, HarnessError>,
) -> Result<SessionOffer, HarnessError> {
    for _ in 0..yields {
        tokio::task::yield_now().await;
    }
    answer
}

/// A reading task that ends without an answer.
async fn unanswered() -> Result<SessionOffer, HarnessError> {
    tokio::task::yield_now().await;
    panic!("the scripted reading ends without an answer")
}

/// What each scripted seat answers: antigravity offers last, codex first,
/// `unanswered` ends without an answer, any other seat's adapter is absent.
fn scripted(seat: &str) -> Reading {
    match seat {
        "antigravity" => Box::pin(after(8, Ok(antigravity_offer()))),
        "codex" => Box::pin(after(0, Ok(codex_offer()))),
        "unanswered" => Box::pin(unanswered()),
        other => {
            let reason = format!("the `{other}` adapter is not installed");
            Box::pin(after(0, Err(HarnessError::Unavailable { reason })))
        }
    }
}

/// The scripted reader, as `run_with` takes one.
fn script() -> impl Fn(String) -> Reading {
    |seat| scripted(&seat)
}

fn json_of(text: &str) -> serde_json::Value {
    match serde_json::from_str(text) {
        Ok(value) => value,
        Err(error) => panic!("not one JSON document ({error}): {text}"),
    }
}

#[test]
fn each_seat_lists_its_models_its_current_one_and_its_efforts() {
    let readings = [
        offered("antigravity", antigravity_offer()),
        offered("codex", codex_offer()),
    ];
    let text = render_text(&readings, false, PLAIN);
    let agy = line_of(&text, "antigravity");
    assert!(agy.contains("agy 1.5.23"), "{agy}");
    assert!(
        agy.contains("models gemini-4-neon (current) · gemini-4-carbon · gemini-4-hydrogen"),
        "{agy}"
    );
    assert!(
        agy.contains("efforts (thought_level) low · medium · high (current) · xhigh"),
        "{agy}"
    );
    assert!(agy.contains("no service tier"), "{agy}");
    let codex = line_of(&text, "codex");
    assert!(
        codex.contains("@agentclientprotocol/codex-acp 1.13.1"),
        "{codex}"
    );
    assert!(
        codex.contains("gpt-6.1-sol (current) · gpt-6-astra"),
        "{codex}"
    );
    assert!(
        codex.contains("tiers (fast-mode) standard (current) · fast"),
        "{codex}"
    );
    assert!(text.contains("ended before any prompt"), "{text}");
}

/// #2475 · the models a seat lists are its adapter's own: a seat whose adapter is older than
/// the newest release measured for this engine is a warning whose fix names that release and the
/// command that installs it; on that release the row is ready and teaches nothing.
#[test]
fn an_older_adapter_row_names_the_release_and_the_command_to_install() {
    let rows = findings(&[offered("codex", codex_offer())], false);
    assert_eq!(rows[0].level, Level::Warn);
    let fix = rows[0].fix.as_deref().expect("a fix");
    assert!(
        fix.starts_with(
            "this seat's adapter is @agentclientprotocol/codex-acp 1.13.1, which lists only the \
             models its own release knows"
        ) && fix.ends_with(
            "`npm i -g @agentclientprotocol/codex-acp@2.16.1`; 2.16.1 serves `agent:` and \
             `infer:`; a Session conversation is measured only on 1.13.1 and refuses on 2.16.1, \
             so it stays on 1.13.1 until a newer release is measured for it"
        ),
        "{fix}"
    );
    let mut current = codex_offer();
    current.agent_version = Some("2.16.1".to_owned());
    let rows = findings(&[offered("codex", current)], false);
    assert_eq!(rows[0].level, Level::Ok);
    assert_eq!(rows[0].fix, None);
}

#[test]
fn a_seat_that_did_not_answer_is_a_row_with_its_code_and_reason_never_a_model_list() {
    let reason = "the adapter did not answer `initialize` within 30s".to_owned();
    let reading = failed("codex", HarnessError::Unavailable { reason });
    let rows = findings(std::slice::from_ref(&reading), false);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].level, Level::Warn);
    assert_eq!(
        rows[0].detail,
        "codex — its session could not be read (NIKA-1803): harness unavailable: the adapter \
         did not answer `initialize` within 30s"
    );
    assert!(!rows[0].detail.contains("models"), "{:?}", rows[0]);
    let named = findings(&[reading], true);
    assert_eq!(named[0].level, Level::Fail, "the named seat is the command");
}

#[test]
fn no_ready_seat_says_so_and_points_at_the_doctor() {
    let rows = findings(&[], false);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].level, Level::Unknown);
    assert_eq!(rows[0].detail, "no detected, signed-in seat to read");
    assert!(
        rows[0]
            .fix
            .as_deref()
            .is_some_and(|fix| fix.contains("nika doctor"))
    );
    let empty = render_text(&[], false, PLAIN);
    assert!(!empty.contains("ended before any prompt"), "{empty}");
}

#[test]
fn a_bounded_list_names_how_many_values_were_left_out() {
    assert_eq!(
        listed(&["a".to_owned(), "b".to_owned()], Some("b"), 3),
        "a · b (current) · +3 more"
    );
    assert_eq!(listed(&[], None, 0), "none listed");
}

#[test]
fn a_current_model_the_list_does_not_hold_is_still_named() {
    let offer = |models: Vec<String>| {
        SessionOffer::new(
            ModelOffer::SessionDefault {
                current: Some("gpt-6-sol".to_owned()),
            },
            EffortOffer::NotOffered,
            ServiceTierOffer::NotOffered,
        )
        .with_models(models)
    };
    let apart = offer(vec!["gpt-6-luna".to_owned(), "gpt-6-astra".to_owned()]);
    assert_eq!(
        models_words(&apart),
        "models gpt-6-luna · gpt-6-astra · current gpt-6-sol"
    );
    assert_eq!(
        models_words(&offer(Vec::new())),
        "no model listed · current gpt-6-sol"
    );
    let held = offer(vec!["gpt-6-sol".to_owned()]);
    assert_eq!(models_words(&held), "models gpt-6-sol (current)");
}

#[test]
fn the_machine_reading_keeps_each_token_and_the_error_with_its_code() {
    let reason = "not signed in".to_owned();
    let readings = [
        offered("antigravity", antigravity_offer()),
        offered("codex", codex_offer()),
        failed("claude-code", HarnessError::Refused { reason }),
    ];
    let value = json_of(&render_json(&readings));
    assert_eq!(value["schema"], "nika/seat-offers@1");
    let seats = value["seats"].as_array().expect("seats");
    assert_eq!(seats.len(), 3);
    assert_eq!(seats[0]["seat"], "antigravity");
    assert_eq!(seats[0]["adapter"], "agy");
    assert_eq!(seats[0]["adapter_version"], "1.5.23");
    assert_eq!(seats[0]["current_model"], "gemini-4-neon");
    assert_eq!(
        seats[0]["models"],
        serde_json::json!(["gemini-4-neon", "gemini-4-carbon", "gemini-4-hydrogen"])
    );
    assert_eq!(seats[0]["models_omitted"], 0);
    assert_eq!(seats[0]["effort"]["option"], "thought_level");
    assert_eq!(seats[0]["effort"]["current"], "high");
    assert!(seats[0].get("service_tier").is_none());
    assert!(seats[0].get("error").is_none());
    assert_eq!(
        seats[1]["service_tier"]["tiers"],
        serde_json::json!(["standard", "fast"])
    );
    assert_eq!(seats[1]["service_tier"]["current"], "standard");
    assert_eq!(
        seats[2]["error"],
        serde_json::json!({ "code": "NIKA-1805", "reason": "harness refused: not signed in" })
    );
    assert!(seats[2].get("models").is_none());
}

#[test]
fn a_seat_that_lists_no_model_says_so_instead_of_an_empty_list() {
    // Copilot 1.0.100 answered `session/new` with an empty model list on 3 December 2026.
    let copilot = SessionOffer::new(
        ModelOffer::SessionDefault { current: None },
        EffortOffer::NotOffered,
        ServiceTierOffer::NotOffered,
    )
    .with_agent(Some("Copilot".to_owned()), Some("1.0.100".to_owned()));
    let text = render_text(&[offered("copilot", copilot)], false, PLAIN);
    let row = line_of(&text, "copilot");
    assert!(
        row.contains("Copilot 1.0.100 · no model listed · no effort option"),
        "{row}"
    );
    assert!(!row.contains("models  "), "{row}");
}

#[test]
fn an_adapter_cannot_move_the_cursor_or_reorder_a_row() {
    let hostile = SessionOffer::new(
        ModelOffer::SessionDefault {
            current: Some("gpt\u{202e}evil".to_owned()),
        },
        EffortOffer::Unobserved {
            reason: "line\r\x1b[2Kforged ✔ row".to_owned(),
        },
        ServiceTierOffer::NotOffered,
    )
    .with_agent(
        Some("acp\x1b]0;title\x07".to_owned()),
        Some("1\u{200b}.0".to_owned()),
    )
    .with_models(vec!["gpt\u{202e}evil".to_owned(), "ok-model".to_owned()]);
    let reason = "boom\n\x1b[31mred".to_owned();
    let readings = [
        offered("codex", hostile),
        failed("antigravity", HarnessError::Session { reason }),
    ];
    let text = render_text(&readings, false, PLAIN);
    for banned in ['\x1b', '\r', '\x07', '\u{202e}', '\u{200b}'] {
        assert!(
            !text.contains(banned),
            "{banned:?} reached the terminal: {text:?}"
        );
    }
    let row = line_of(&text, "codex");
    let expected = "adapter name withheld · models ok-model · +1 more · efforts not read: line \
                    \u{fffd}[2Kforged ✔ row";
    assert!(row.contains(expected), "{row}");
    assert!(
        text.contains("(NIKA-1804): harness session failed: boom \u{fffd}[31mred"),
        "{text}"
    );
    let json = render_json(&readings);
    assert_clean(&json);
    let value = json_of(&json);
    let codex = &value["seats"][0];
    assert!(codex.get("adapter").is_none(), "{codex}");
    assert_eq!(codex["adapter_version"], "1?.0");
    assert!(codex.get("current_model").is_none(), "{codex}");
    assert_eq!(codex["models"], serde_json::json!(["ok-model"]));
    assert_eq!(codex["models_omitted"], 1);
}

#[test]
fn no_c1_control_del_or_format_character_reaches_the_json() {
    let csi = '\u{9b}';
    let release = format!("1.0{csi}\u{202e}");
    let offer = SessionOffer::new(
        ModelOffer::SessionDefault {
            current: Some(format!("gpt{csi}2J")),
        },
        EffortOffer::Offered {
            option: format!("effort{csi}"),
            values: vec![format!("high{csi}"), "low".to_owned()],
            omitted: 0,
            current: Some(format!("high{csi}")),
        },
        ServiceTierOffer::Offered {
            option: "fast\u{7f}".to_owned(),
            tiers: vec![ServiceTier::Fast],
            current: None,
        },
    )
    .with_agent(Some(format!("acp{csi}")), Some(release))
    .with_models(vec![format!("gpt{csi}2J"), "gpt-6-luna".to_owned()]);
    let reason = format!("no{csi}[2J \u{7f}del \u{202e}rlo \u{200b}zw");
    let readings = [
        offered("codex", offer),
        failed("copilot", HarnessError::Refused { reason }),
    ];
    let json = render_json(&readings);
    assert!(!json.contains(csi), "{json}");
    assert!(!json.to_ascii_lowercase().contains("\\u009b"), "{json}");
    assert_clean(&json);
    let value = json_of(&json);
    let codex = &value["seats"][0];
    assert_eq!(codex["adapter_version"], "1.0??");
    assert_eq!(codex["models"], serde_json::json!(["gpt-6-luna"]));
    assert!(codex.get("current_model").is_none(), "{codex}");
    assert!(codex["effort"].get("option").is_none(), "{codex}");
    assert_eq!(codex["effort"]["values"], serde_json::json!(["low"]));
    assert_eq!(codex["effort"]["omitted"], 1);
    assert!(codex["effort"]["current"].is_null(), "{codex}");
    assert!(codex["service_tier"].get("option").is_none(), "{codex}");
    assert_eq!(
        value["seats"][1]["error"]["reason"],
        "harness refused: no\u{fffd}[2J \u{fffd}del \u{fffd}rlo \u{fffd}zw"
    );
}

#[test]
fn a_ten_kilobyte_adapter_text_is_bounded_in_both_readings() {
    let huge = "a".repeat(10 * 1024);
    let offer = SessionOffer::new(
        ModelOffer::SessionDefault {
            current: Some(huge.clone()),
        },
        EffortOffer::Unobserved {
            reason: format!("{huge} {huge}"),
        },
        ServiceTierOffer::NotOffered,
    )
    .with_agent(Some(huge.clone()), Some(huge.clone()))
    .with_models(vec![huge.clone(), "gpt-6-luna".to_owned()]);
    let readings = [
        offered("codex", offer),
        failed("copilot", HarnessError::Refused { reason: huge }),
    ];
    let text = render_text(&readings, false, PLAIN);
    assert!(text.len() < 2048, "{} bytes: {text}", text.len());
    let row = line_of(&text, "codex");
    assert!(
        row.contains("adapter name withheld · models gpt-6-luna · +1 more · efforts not read"),
        "{row}"
    );
    let json = render_json(&readings);
    assert!(json.len() < 2048, "{} bytes: {json}", json.len());
    let value = json_of(&json);
    let codex = &value["seats"][0];
    assert!(codex.get("adapter").is_none(), "{codex}");
    assert_eq!(codex["adapter_version"], format!("{}…", "a".repeat(40)));
    assert_eq!(codex["models"], serde_json::json!(["gpt-6-luna"]));
    assert_eq!(codex["models_omitted"], 1);
    assert!(codex.get("current_model").is_none(), "{codex}");
    let reason = value["seats"][1]["error"]["reason"]
        .as_str()
        .expect("a reason");
    assert_eq!(reason.len(), MAX_REASON_BYTES);
    assert!(reason.starts_with("harness refused: aaa"), "{reason}");
}

#[test]
fn an_unknown_seat_is_refused_with_exit_3_in_words_and_as_one_json_object() {
    let asked = Mutex::new(Vec::new());
    let reader = |seat: String| {
        asked.lock().unwrap().push(seat.clone());
        scripted(&seat)
    };
    let seats = || Ok(vec![probed("codex", true), probed("antigravity", true)]);
    let out = run_with(seats(), Some("nope"), false, PLAIN, &reader);
    assert_eq!(out.code, exit::ENV);
    assert_eq!(
        out.text,
        "no seat `nope` · the seats this binary knows: codex · antigravity"
    );
    let out = run_with(seats(), Some("nope"), true, PLAIN, &reader);
    assert_eq!(out.code, exit::ENV);
    assert!(out.text.starts_with('{'), "the CLI prints it on stdout");
    let value = json_of(&out.text);
    assert_eq!(value["schema"], "nika/seat-offers@1");
    assert_eq!(value["error"]["code"], "NIKA-1802");
    assert_eq!(
        value["error"]["reason"],
        "no seat `nope` · the seats this binary knows: codex · antigravity"
    );
    assert!(value.get("seats").is_none(), "{value}");
    assert!(asked.lock().unwrap().is_empty(), "no session was opened");
}

#[test]
fn a_named_seat_that_is_not_ready_is_refused_with_exit_3_and_opens_nothing() {
    let asked = Mutex::new(Vec::new());
    let reader = |seat: String| {
        asked.lock().unwrap().push(seat.clone());
        scripted(&seat)
    };
    let seats = || Ok(vec![probed("codex", false)]);
    let out = run_with(seats(), Some("codex"), false, PLAIN, &reader);
    assert_eq!(out.code, exit::ENV);
    let text = out.text;
    assert!(text.contains("seat `codex` is not ready"), "{text}");
    let out = run_with(seats(), Some("codex"), true, PLAIN, &reader);
    assert_eq!(out.code, exit::ENV);
    let value = json_of(&out.text);
    assert_eq!(value["error"]["code"], "NIKA-1803");
    assert!(value.get("seats").is_none(), "{value}");
    assert!(asked.lock().unwrap().is_empty(), "no session was opened");
}

#[test]
fn a_registry_that_does_not_load_is_refused_with_exit_3() {
    let broken = || {
        Err(HarnessError::Unavailable {
            reason: "adapter id `codex` is declared twice".to_owned(),
        })
    };
    let out = run_with(broken(), None, true, PLAIN, &script());
    assert_eq!(out.code, exit::ENV);
    let value = json_of(&out.text);
    assert_eq!(value["error"]["code"], "NIKA-1803");
    assert_eq!(
        value["error"]["reason"],
        "the adapter registry refused to load: harness unavailable: adapter id `codex` is \
         declared twice"
    );
    let out = run_with(broken(), Some("codex"), false, PLAIN, &script());
    assert_eq!(out.code, exit::ENV);
    assert!(out.text.starts_with("the adapter registry refused to load"));
}

#[test]
fn only_ready_seats_are_read_and_the_rows_keep_the_seats_order() {
    let asked = Mutex::new(Vec::new());
    let reader = |seat: String| {
        asked.lock().unwrap().push(seat.clone());
        scripted(&seat)
    };
    let seats = vec![
        probed("antigravity", true),
        probed("copilot", false),
        probed("codex", true),
    ];
    let out = run_with(Ok(seats), None, true, PLAIN, &reader);
    assert_eq!(out.code, exit::OK);
    assert_eq!(*asked.lock().unwrap(), vec!["antigravity", "codex"]);
    let value = json_of(&out.text);
    let order: Vec<&str> = value["seats"]
        .as_array()
        .expect("seats")
        .iter()
        .map(|row| row["seat"].as_str().expect("a seat id"))
        .collect();
    // antigravity answers after codex; its row still comes first.
    assert_eq!(order, ["antigravity", "codex"]);
    assert_eq!(value["seats"][0]["current_model"], "gemini-4-neon");
    assert_eq!(value["seats"][1]["current_model"], "gpt-6.1-sol");
}

#[test]
fn a_reading_that_ended_without_an_answer_is_a_warning_row_and_the_other_seats_still_answer() {
    let seats = vec![probed("unanswered", true), probed("codex", true)];
    let out = run_with(Ok(seats), None, false, PLAIN, &script());
    assert_eq!(out.code, exit::OK, "{}", out.text);
    let unanswered = line_of(&out.text, "unanswered");
    let expected = "its session could not be read (NIKA-1804): harness session failed: the \
                    reading task ended without an answer";
    assert!(unanswered.contains(expected), "{unanswered}");
    let codex = line_of(&out.text, "codex");
    assert!(codex.contains("gpt-6.1-sol (current)"), "{}", out.text);
}

#[test]
fn a_named_seat_whose_session_fails_exits_3_and_an_unnamed_one_does_not() {
    let seats = || Ok(vec![probed("copilot", true), probed("codex", true)]);
    let out = run_with(seats(), Some("copilot"), true, PLAIN, &script());
    assert_eq!(out.code, exit::ENV);
    let value = json_of(&out.text);
    assert_eq!(value["seats"][0]["seat"], "copilot");
    assert_eq!(value["seats"][0]["error"]["code"], "NIKA-1803");
    assert_eq!(value["seats"].as_array().map(Vec::len), Some(1));
    let out = run_with(seats(), Some("copilot"), false, PLAIN, &script());
    assert_eq!(out.code, exit::ENV);
    let text = out.text;
    assert!(text.contains("its session could not be read"), "{text}");
    let out = run_with(seats(), None, true, PLAIN, &script());
    assert_eq!(out.code, exit::OK, "an unnamed seat that fails warns");
    let value = json_of(&out.text);
    assert_eq!(value["seats"][0]["error"]["code"], "NIKA-1803");
    assert_eq!(value["seats"][1]["current_model"], "gpt-6.1-sol");
}

#[test]
fn no_ready_seat_reads_nothing_and_exits_0() {
    let asked = Mutex::new(Vec::new());
    let reader = |seat: String| {
        asked.lock().unwrap().push(seat.clone());
        scripted(&seat)
    };
    let seats = || Ok(vec![probed("codex", false), probed("antigravity", false)]);
    let out = run_with(seats(), None, false, PLAIN, &reader);
    assert_eq!(out.code, exit::OK);
    assert!(
        out.text.contains("no detected, signed-in seat to read"),
        "{}",
        out.text
    );
    let out = run_with(seats(), None, true, PLAIN, &reader);
    assert_eq!(out.code, exit::OK);
    assert_eq!(
        json_of(&out.text),
        serde_json::json!({ "schema": "nika/seat-offers@1", "seats": [] })
    );
    assert!(asked.lock().unwrap().is_empty(), "no session was opened");
}
