// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[test]
fn doctor_teaches_access_classes_and_live_seat_pins() {
    let detail = &super::access_class_finding().detail;
    assert!(detail.contains("--access classes:"), "{detail}");
    assert!(
        detail.contains("harness seats: antigravity · claude-code · codex"),
        "{detail}"
    );
    assert!(detail.contains("ACP wrapper ids are not pins"), "{detail}");
}

#[cfg(feature = "access-harness")]
#[test]
fn doctor_lists_every_agentic_cli_runtime() {
    let findings = super::harness_probe().0;
    assert_eq!(findings.len(), 9, "{findings:?}");
    let text: String = findings
        .iter()
        .map(|f| format!("{} {}", f.label, f.detail))
        .collect::<Vec<_>>()
        .join("\n");
    for token in [
        "antigravity",
        "claude-code",
        "codex",
        "copilot",
        "gemini-cli",
        "grok-build",
        "kimi-code",
        "opencode",
        "qwen-code",
    ] {
        assert!(text.contains(token), "missing {token} in:\n{text}");
    }
    assert!(
        findings.iter().all(|f| f.label == "runtime"),
        "ACP runtimes must not reuse the MCP-wire `agent` label: {text}"
    );
    assert!(
        !text.contains("Nika MCP oracle"),
        "runtime rows must not market MCP wire: {text}"
    );
}

#[cfg(feature = "access-harness")]
#[test]
fn codex_without_acp_still_names_the_direct_infer_path() {
    let finding =
        super::harness_finding_from_parts("codex", None, None, "codex-acp package", true, None);

    assert!(
        finding
            .detail
            .contains("`infer:` rides `codex exec`, told in the next row"),
        "{}",
        finding.detail
    );
    assert!(
        !finding.detail.contains("usable for"),
        "the runtime row claims a route it did not read: {}",
        finding.detail
    );
    assert!(
        finding.detail.contains("judged at admission"),
        "{}",
        finding.detail
    );
    assert!(
        finding.detail.contains("needs the ACP speaker"),
        "{}",
        finding.detail
    );
    assert!(
        finding
            .fix
            .as_deref()
            .is_some_and(|fix| fix.contains("only required for agent:")),
        "{:?}",
        finding.fix
    );
}

/// R4 — the per-seat fix used to teach `install: @zed-industries/
/// claude-agent-acp@0.23.1` on a machine WITHOUT Claude Code: the
/// operator installed the ACP WRAPPER (never the app), tried it as
/// `--access claude-agent-acp`, and ate NIKA-1802 « retired ». Every
/// seat fix now names the LIVE pin and the gesture; the wrapper id is
/// disambiguated where the package itself must be named (the adapter
/// install), and absent where it was the whole lie (app not installed).
#[cfg(feature = "access-harness")]
#[test]
fn the_seat_fix_names_the_live_pin_never_teaches_the_wrapper_as_a_pin() {
    let package =
        "@zed-industries/claude-agent-acp@0.23.1 (npm i -g · wraps the claude CLI's own auth)";
    // Not installed: the fix teaches installing the APP, and names the
    // pin — the wrapper string does not appear at all.
    let absent = super::harness_finding_from_parts("claude-code", None, None, package, false, None);
    let fix = absent.fix.as_deref().expect("a fix");
    assert!(fix.contains("--access claude-code"), "{fix}");
    assert!(
        !fix.contains("claude-agent-acp"),
        "a machine without the app was told to install the wrapper: {fix}"
    );
    // App installed, adapter missing: the package IS the adapter, so it
    // is named — beside the explicit « never the pin » clause and the
    // live token.
    let no_adapter =
        super::harness_finding_from_parts("claude-code", None, None, package, true, None);
    let fix = no_adapter.fix.as_deref().expect("a fix");
    assert!(fix.contains("--access claude-code"), "{fix}");
    assert!(fix.contains("never the pin"), "{fix}");
    // Not signed in: the gesture, then the pin.
    let unsigned = super::harness_finding_from_parts(
        "claude-code",
        Some((0, 23)),
        Some(false),
        package,
        true,
        None,
    );
    let fix = unsigned.fix.as_deref().expect("a fix");
    assert!(fix.contains("sign in to Claude Code itself"), "{fix}");
    assert!(fix.contains("--access claude-code"), "{fix}");
    // The authenticated seat on its newest measured release teaches nothing.
    let newest = nika_types::access::HarnessBoundary::for_seat("claude-code")
        .and_then(|row| row.releases.iter().max().copied())
        .expect("a measured release");
    let ready = super::harness_finding_from_parts(
        "claude-code",
        Some((newest.major, newest.minor)),
        Some(true),
        package,
        true,
        None,
    );
    assert_eq!(ready.fix, None);
    // A login check that did not answer in time: the sign-in is unknown, never « not signed
    // in », and no sign-in gesture is taught; still a warning.
    let words = "the login check did not answer within 30 s";
    let unknown = super::harness_finding_from_parts(
        "claude-code",
        Some((0, 23)),
        None,
        package,
        true,
        Some(words),
    );
    let detail = &unknown.detail;
    assert!(
        detail.contains(&format!("sign-in unknown: {words}")),
        "{detail}"
    );
    assert!(!detail.contains("not signed in"), "{detail}");
    assert!(detail.contains("--access claude-code"), "{detail}");
    assert_eq!(unknown.fix, None);
    assert!(matches!(unknown.level, super::Level::Unknown), "{detail}");
}

/// #2224 · a login check from an environment that names no account reads unknown in the
/// harness's own words, never « not signed in », and teaches no sign-in.
#[cfg(feature = "access-harness")]
#[test]
fn a_login_check_with_no_account_name_reads_unknown() {
    let words = nika_harness::LoginCheck::Unnamed
        .unknown_words()
        .expect("unknown words");
    let finding = super::harness_finding_from_parts(
        "claude-code",
        Some((0, 23)),
        None,
        "@agentclientprotocol/claude-agent-acp",
        true,
        Some(&words),
    );
    let detail = &finding.detail;
    assert!(
        detail.contains(
            "sign-in unknown: USER is not set and the system names no account for this process"
        ),
        "{detail}"
    );
    assert!(!detail.contains("not signed in"), "{detail}");
    assert_eq!(finding.fix, None);
    assert!(matches!(finding.level, super::Level::Unknown), "{detail}");
}

/// A login check that did not answer in time is a typed unknown,
/// never a warning and never a failure. The exit code stays 0, and the
/// machine lane counts it apart in `summary.unknown`.
#[cfg(feature = "access-harness")]
#[test]
fn timed_out_login_is_unknown_not_warn() {
    let row = super::harness_finding_from_parts(
        "claude-code",
        Some((0, 23)),
        None,
        "@agentclientprotocol/claude-agent-acp",
        true,
        Some("the login check did not answer within 30 s"),
    );
    assert_eq!(row.level, super::Level::Unknown, "{}", row.detail);
    let findings = vec![row];
    assert_eq!(super::exit_code(&findings), crate::output::exit::OK);
    let json: serde_json::Value = serde_json::from_str(&super::render_json(
        &findings,
        super::AdoptionState::Installed,
        &[],
        &nika_providers::census::AccessCensus::default(),
    ))
    .expect("valid JSON");
    assert_eq!(json["summary"]["unknown"], 1);
    assert_eq!(json["summary"]["warn"], 0);
    assert_eq!(json["summary"]["fail"], 0);
    assert_eq!(json["findings"][0]["level"], "unknown");
}

/// NIK-385 review · with the host switch off (Cargo sets it for every process it starts), no
/// runtime reads « not installed »: each says it was not looked for and names the switch.
/// With the switch on, none names it. One finding for each runtime the registry lists, in its
/// order, whatever that list holds (`NIKA_HARNESS_DISABLE` shortens it).
#[cfg(feature = "access-harness")]
#[test]
fn a_runtime_the_host_switch_hides_says_it_was_not_looked_for() {
    let off = nika_harness::hosts_switched_off();
    let ids: Vec<String> = (nika_harness::registry()
        .expect("the registry loads")
        .into_iter())
    .map(|row| row.adapter.id)
    .collect();
    assert!(!ids.is_empty(), "the registry lists no runtime");
    let findings = super::harness_probe().0;
    assert_eq!(findings.len(), ids.len(), "{findings:?}");
    for (finding, id) in findings.iter().zip(&ids) {
        assert!(
            finding.detail.starts_with(&format!("{id} — ")),
            "{id}: {}",
            finding.detail
        );
    }
    for finding in findings {
        let named = finding
            .detail
            .contains("not looked for: NIKA_HARNESS_HOSTS=off keeps every host program absent");
        assert_eq!(named, off, "{}", finding.detail);
        if off {
            assert!(
                !finding.detail.contains("not installed"),
                "{}",
                finding.detail
            );
            assert!(
                matches!(finding.level, super::Level::Unknown),
                "{finding:?}"
            );
        }
    }
}

/// #2475 · a signed-in seat whose adapter is older than the newest release measured for this
/// engine is a warning whose fix names that release and the command that installs it: the
/// models the seat lists are its adapter's own. On Codex it also says what each release
/// serves: 2.16.1 runs `agent:` and `infer:`, and a Session conversation stays on 1.13.1, the
/// one release it was measured on. On the newest release, or a later one, it is ready. On
/// Claude Code, a release older than the one measured (which the seat still accepts) is told
/// the same.
#[cfg(feature = "access-harness")]
#[test]
fn an_older_seat_adapter_is_told_the_release_and_the_command_to_update_it() {
    let package = "@agentclientprotocol/codex-acp";
    let older =
        super::harness_finding_from_parts("codex", Some((1, 13)), Some(true), package, true, None);
    assert!(matches!(older.level, super::Level::Warn), "{older:?}");
    assert_eq!(
        older.fix.as_deref(),
        Some(
            "its adapter lists only the models its own release knows; update it to \
             @agentclientprotocol/codex-acp 2.16.1, the newest release measured for this \
             engine: `npm i -g @agentclientprotocol/codex-acp@2.16.1`; 2.16.1 serves `agent:` and \
             `infer:`; a Session conversation is measured only on 1.13.1 and refuses on \
             2.16.1, so it stays on 1.13.1 until a newer release is measured for it"
        )
    );
    let claude = "@agentclientprotocol/claude-agent-acp";
    let behind = super::harness_finding_from_parts(
        "claude-code",
        Some((0, 79)),
        Some(true),
        claude,
        true,
        None,
    );
    assert!(matches!(behind.level, super::Level::Warn), "{behind:?}");
    assert_eq!(
        behind.fix.as_deref(),
        Some(
            "its adapter lists only the models its own release knows; update it to \
             @agentclientprotocol/claude-agent-acp 0.118.1, the newest release measured \
             for this engine: `npm i -g @agentclientprotocol/claude-agent-acp@0.118.1`"
        )
    );
    assert!(
        older.detail.contains("detected (v1.13)"),
        "{}",
        older.detail
    );
    for current in [(2, 16), (2, 17)] {
        let ready = super::harness_finding_from_parts(
            "codex",
            Some(current),
            Some(true),
            package,
            true,
            None,
        );
        assert!(matches!(ready.level, super::Level::Ok), "{current:?}");
        assert_eq!(ready.fix, None, "{current:?}");
    }
}

/// An installed seat whose release is outside the pin is told so, with the probe's own words,
/// and never told to install the program it already has.
#[cfg(feature = "access-harness")]
#[test]
fn an_installed_seat_outside_the_pin_is_told_so_not_to_install_it() {
    let note = "adapter `codex`: handshake version 3.0 is outside the pin (>= 0.16 · major <= 2)";
    let finding = super::outside_pin_finding("codex", note, "@agentclientprotocol/codex-acp");
    assert_eq!(
        finding.detail,
        format!(
            "codex — Codex · installed, but its release is outside what this nika measured: \
             {note} · `--access codex`"
        )
    );
    assert_eq!(
        finding.fix.as_deref(),
        Some(
            "install a release inside that range: @agentclientprotocol/codex-acp · or a nika that \
             measured this one"
        )
    );
}
