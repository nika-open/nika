// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! The host of an address the person answers is granted to the `nika:fetch` that starts with it,
//! and nothing else is. A seat that asks for a base address (`const.github_endpoint`, « for
//! example `https://api.github.com` ») composes the page after it
//! (`${{ const.github_endpoint }}/repos/…`): the answer reached the const alone and the check
//! refused the candidate for the host the person had just given. The grant is the answer's exact
//! host, public and http(s), of the person's own `--answer`; every other shape grants nothing and
//! leaves the check to refuse the candidate, as before. These keyless rounds permit no judge, so
//! an admitted finish is held on the whole request alone, and a refused one never is.
#![allow(clippy::unwrap_used, clippy::expect_used)]
use nika_compile::surface::literal_projection;
use nika_compile::{
    CompileOutcome, CompileRequest, CompileStatus, DiagnosticKind, compile, intent_sha256,
};
use serde_json::{Value, json};

mod common;
use common::held_for_its_judge;

const INTENT: &str = "List the releases of tokio-rs/tokio on GitHub in ./out/releases.json.";
const COMPOSED: &str = "${{ const.github_endpoint }}/repos/tokio-rs/tokio/releases";

/// The seat's candidate: `tool` reads `address` at `arg`, `permits` completes the boundary, and
/// `endpoint` is what the const holds before any answer.
fn candidate((tool, arg, address): (&str, &str, &str), net: &str, endpoint: &str) -> String {
    let extra = if tool == "nika:notify" {
        ", message: hi, channel: webhook"
    } else {
        ""
    };
    format!(
        "nika: list-releases\nconst:\n  github_endpoint: \"{endpoint}\"\npermits:\n  tools: [\"{tool}\", \"nika:write\"]\n{net}  fs:\n    write: [\"./out/releases.json\"]\ntasks:\n  read_releases:\n    invoke:\n      tool: \"{tool}\"\n      args: {{ {arg}: \"{address}\"{extra} }}\n  save:\n    with: {{ text: \"${{{{ tasks.read_releases.output }}}}\" }}\n    invoke:\n      tool: \"nika:write\"\n      args: {{ path: \"./out/releases.json\", content: \"${{{{ with.text }}}}\" }}\n"
    )
}

/// The answer round: the recorded candidate replayed with `answer` to `const.github_endpoint`.
fn replayed(source: &str, answer: Option<&str>) -> CompileOutcome {
    let asked = json!([{"key": "const.github_endpoint", "label": "Which address serves the releases?",
        "answer_type": "text", "why": "The request names no address."}]);
    let record = json!({"strategy": "native", "intent_sha256": intent_sha256(INTENT),
        "source": source, "gaps": [], "trigger": null,
        "questions": if answer.is_some() { asked } else { json!([]) }});
    let mut request = CompileRequest::create(INTENT).with_plan(record);
    if let Some(answer) = answer {
        request = request.answer("const.github_endpoint", json!(answer).to_string());
    }
    compile(&request).unwrap()
}

/// The hosts the emitted candidate grants (null without a list).
fn hosts(out: &CompileOutcome) -> Value {
    literal_projection(out.candidate.as_deref().unwrap_or_default()).unwrap_or_default()["permits"]
        ["net"]["http"]
        .clone()
}

/// What the outcome says it granted.
fn said(out: &CompileOutcome) -> Vec<&str> {
    (out.diagnostics.iter())
        .filter(|d| d.kind == DiagnosticKind::Applied && d.target == "permits.net.http")
        .map(|d| d.message.as_str())
        .collect()
}

/// The person's answer opens its own host for the address composed after it, whether the seat
/// left the list absent, empty, or holding another host, and one line says so.
#[test]
fn an_answered_base_address_grants_its_host_to_the_fetch_that_starts_with_it() {
    for (net, granted) in [
        ("", json!(["api.github.com"])),
        ("  net: { http: [] }\n", json!(["api.github.com"])),
        (
            "  net: { http: [\"github.com\"] }\n",
            json!(["github.com", "api.github.com"]),
        ),
    ] {
        let source = candidate(("nika:fetch", "url", COMPOSED), net, "");
        let out = replayed(&source, Some("https://api.github.com"));
        assert!(held_for_its_judge(&out, INTENT), "{net}: {out:#?}");
        assert_eq!(hosts(&out), granted, "{net}");
        let said = said(&out);
        assert_eq!(said.len(), 1, "one line: {said:?}");
        for named in ["`api.github.com`", "your answer", "`const.github_endpoint`"] {
            assert!(said[0].contains(named), "{}", said[0]);
        }
    }
    // The address the person answers may carry a port, a path or another letter case: the grant
    // is its host, as the engine compares it.
    for answer in [
        "https://api.github.com:443",
        "https://API.GitHub.com/",
        "http://api.github.com/v3?per_page=5",
    ] {
        let source = candidate(("nika:fetch", "url", COMPOSED), "", "");
        let out = replayed(&source, Some(answer));
        assert_eq!(hosts(&out), json!(["api.github.com"]), "{answer}");
    }
}

/// An answer that is no public http(s) address grants nothing, and the candidate stays refused.
#[test]
fn an_answer_that_names_no_public_http_host_grants_nothing() {
    for answer in [
        // No address, or another scheme.
        "api.github.com",
        "//api.github.com",
        "ftp://api.github.com",
        "file:///etc/hosts",
        "https://",
        // A wildcard.
        "https://*.github.com",
        "https://*",
        // This machine, a private network, a link-local or metadata address.
        "http://localhost:8080",
        "http://127.0.0.1:8080",
        "http://[::1]:8080",
        "http://0.0.0.0",
        "http://10.0.0.5",
        "http://192.168.1.10",
        "http://172.16.0.1",
        "http://169.254.169.254",
        "http://metadata.google.internal",
        "http://[fe80::1]",
        "http://[::ffff:127.0.0.1]",
        "http://printer.local",
        "http://intranet",
        // The same machine in a spelling a resolver may read.
        "http://127.1",
        "http://2130706433",
        "http://0x7f.0.0.1",
        // Credentials, and an authority another parser reads otherwise.
        "https://user:secret@api.github.com",
        "https://api.github.com@evil.test.dev",
        "https://evil.test.dev\\@api.github.com",
        "https://api.github.com\\.evil.test.dev",
        "https://api.github\t.com",
        "https://api.github.com evil.test.dev",
        "https://ápi.github.com",
    ] {
        for net in ["", "  net: { http: [] }\n"] {
            let source = candidate(("nika:fetch", "url", COMPOSED), net, "");
            let out = replayed(&source, Some(answer));
            assert_eq!(said(&out), Vec::<&str>::new(), "{answer}");
            assert!(!held_for_its_judge(&out, INTENT), "{answer}: {out:#?}");
            assert_ne!(out.status, CompileStatus::Ready, "{answer}");
            let granted = hosts(&out);
            assert!(
                granted.is_null() || granted == json!([]),
                "{answer}: {granted}"
            );
        }
    }
}

/// The text after the const may never move the host, and only a `nika:fetch` url composes one.
#[test]
fn an_address_the_answer_does_not_settle_grants_nothing() {
    let answer = "https://api.github.com";
    for call in [
        // What follows continues the host, its port or its credentials, or is known at run time.
        (
            "nika:fetch",
            "url",
            "${{ const.github_endpoint }}.evil.dev/x",
        ),
        (
            "nika:fetch",
            "url",
            "${{ const.github_endpoint }}@evil.dev/x",
        ),
        ("nika:fetch", "url", "${{ const.github_endpoint }}:8443/x"),
        (
            "nika:fetch",
            "url",
            "${{ const.github_endpoint }}\\\\@evil.dev/x",
        ),
        (
            "nika:fetch",
            "url",
            "${{ const.github_endpoint }}${{ inputs.rest }}",
        ),
        // The const is not what the address starts with.
        (
            "nika:fetch",
            "url",
            "https://evil.dev/?next=${{ const.github_endpoint }}/x",
        ),
        ("nika:fetch", "url", " ${{ const.github_endpoint }}/x"),
        ("nika:fetch", "url", "${{ const.github_endpoint_2 }}/x"),
        // A send composes no address: its target is the whole answer, or nothing.
        ("nika:notify", "target", "${{ const.github_endpoint }}/x"),
    ] {
        let source = candidate(call, "", "")
            .replace(
                "const:\n",
                "inputs:\n  rest: { type: string, required: true }\nconst:\n  github_endpoint_2: \"https://evil.dev\"\n",
            );
        let out = replayed(&source, Some(answer));
        assert_eq!(said(&out), Vec::<&str>::new(), "{call:?}: {out:#?}");
        assert!(hosts(&out).is_null(), "{call:?}");
        assert!(!held_for_its_judge(&out, INTENT), "{call:?}: {out:#?}");
    }
    // An answer whose own path closed the host settles it whatever follows.
    let source = candidate(
        ("nika:fetch", "url", "${{ const.github_endpoint }}releases"),
        "",
        "",
    );
    let out = replayed(
        &source,
        Some("https://api.github.com/repos/tokio-rs/tokio/"),
    );
    assert_eq!(hosts(&out), json!(["api.github.com"]));
}

/// The grant is the person's answer and nothing else: an address the seat wrote itself into the
/// const opens no host, answered round or not.
#[test]
fn an_address_the_seat_wrote_itself_grants_nothing() {
    let source = candidate(
        ("nika:fetch", "url", COMPOSED),
        "",
        "https://api.github.com",
    );
    let out = replayed(&source, None);
    assert_eq!(said(&out), Vec::<&str>::new(), "{out:#?}");
    assert!(hosts(&out).is_null(), "{out:#?}");
    assert!(!held_for_its_judge(&out, INTENT), "{out:#?}");
    let refused = (out.diagnostics.iter()).any(|d| d.message.contains("NIKA-SEC-004"));
    assert!(refused, "the check refuses the host: {out:#?}");
}
