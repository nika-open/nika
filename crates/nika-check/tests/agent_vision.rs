// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(
    clippy::expect_used,
    reason = "fixture construction and required findings are test assertions"
)]

//! Spec 02 §Reference images at check: an agent's `vision:` entries are reads inside
//! `permits.fs.read` (`NIKA-AUTH-006`, `NIKA-SEC-004`), part of what the task sends
//! (`NIKA-SEC-006`), the agent's own private read for `NIKA-SEC-009`, and ride a seat only
//! (`NIKA-INFER-006` when the file declares a route that cannot carry them). Every verdict is
//! read through the public report: its codes and its serialized words.

use nika_check::{CheckReport, check};
use nika_schema::{ParseMode, parse, source::FileId};

const SEAT: &str = "run:\n  access:\n    via: codex\n    protocol: acp\n";
const ENGINE_LOOP: &str =
    "model: openai/gpt-5.5\nrun:\n  access:\n    via: openai\n    protocol: api\n";

fn report(yaml: &str) -> CheckReport {
    let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("the fixture parses");
    check(&wf)
}

/// The codes of the analyzer and of the check-only surfaces, sorted (a secret leak is read
/// from its own rows, below).
fn codes(report: &CheckReport) -> Vec<String> {
    let mut codes: Vec<String> = (report.conformance.iter())
        .map(|v| v.code.clone())
        .collect();
    codes.extend((report.extra_conformance_codes().iter()).map(ToString::to_string));
    codes.sort();
    codes.dedup();
    codes
}

fn words(report: &CheckReport) -> String {
    serde_json::to_string(report).expect("the report serializes")
}

/// One agent task `look`: `head` holds the envelope lines (route, permits), `tools` the
/// agent's whitelist line (or nothing), `entries` its `vision:` list.
fn look(head: &str, tools: &str, entries: &str) -> String {
    format!(
        "nika: agent-vision\n{head}tasks:\n  look:\n    agent:\n      prompt: \"Describe the \
         attached image.\"\n{tools}      vision:\n{entries}"
    )
}

fn file(path: &str) -> String {
    format!("        - source: file\n          path: \"{path}\"\n")
}

fn url(url: &str) -> String {
    format!("        - source: url\n          url: \"{url}\"\n")
}

/// A file entry on a declared seat, inside the read grant: nothing to refuse.
#[test]
fn a_file_on_a_declared_seat_inside_the_read_grant_is_clean() {
    let head = format!("{SEAT}permits:\n  fs: {{ read: [\"./refs/**\"] }}\n");
    let r = report(&look(&head, "", &file("./refs/style.png")));
    assert!(r.is_clean(), "{:?}", codes(&r));
}

/// The declared engine loop has no session to send images to: `NIKA-INFER-006` at check, its
/// words naming the loop and both repairs; never the entropy law's code.
#[test]
fn the_declared_engine_loop_refuses_vision_infer_006() {
    let head = format!("{ENGINE_LOOP}permits:\n  fs: {{ read: [\"./refs/**\"] }}\n");
    let r = report(&look(&head, "", &file("./refs/style.png")));
    assert_eq!(codes(&r), ["NIKA-INFER-006"]);
    let words = words(&r);
    assert!(words.contains("engine's own loop"), "{words}");
    assert!(
        words.contains("protocol: acp"),
        "the repair names a seat: {words}"
    );
}

/// On a declared seat, a `source: url` entry asks the application to fetch: `NIKA-INFER-006`,
/// even beside a valid file entry.
#[test]
fn a_url_entry_on_a_declared_seat_is_infer_006() {
    let head = format!("{SEAT}permits:\n  fs: {{ read: [\"./refs/**\"] }}\n");
    let entries = file("./refs/style.png") + &url("https://example.com/boat.png");
    let r = report(&look(&head, "", &entries));
    assert_eq!(codes(&r), ["NIKA-INFER-006"]);
    assert!(
        words(&r).contains("never"),
        "the finding says Nika never fetches"
    );
}

/// No route declared: the route resolves at launch, so check stamps no route code here.
#[test]
fn with_no_declared_route_check_leaves_the_route_to_launch() {
    let head = "permits:\n  fs: { read: [\"./refs/**\"] }\n";
    let r = report(&look(head, "", &file("./refs/style.png")));
    assert!(r.is_clean(), "{:?}", codes(&r));
}

/// Under an absent `permits:` block the read is zero authority: `NIKA-AUTH-006`.
#[test]
fn a_file_under_an_absent_permits_block_is_auth_006() {
    let r = report(&look(SEAT, "", &file("./refs/style.png")));
    assert!(
        codes(&r).contains(&"NIKA-AUTH-006".to_owned()),
        "{:?}",
        codes(&r)
    );
}

/// Outside a declared `fs.read`: `NIKA-SEC-004`, whose words say where the image goes; an
/// `fs.write` grant on the same path never admits it.
#[test]
fn a_file_outside_the_read_grant_is_sec_004_naming_the_seat() {
    let head =
        format!("{SEAT}permits:\n  fs: {{ read: [\"./docs/**\"], write: [\"./refs/**\"] }}\n");
    let r = report(&look(&head, "", &file("./refs/style.png")));
    assert_eq!(codes(&r), ["NIKA-SEC-004"]);
    let words = words(&r);
    assert!(words.contains("reaches the seat's application"), "{words}");
}

/// A secret in an entry is the `agent` sink's leak (`NIKA-SEC-006`) unless `egress:`
/// sanctions `{ to: "agent" }`.
#[test]
fn a_secret_in_an_entry_is_sec_006_unless_egress_sanctions_the_agent() {
    let grant = "permits:\n  fs: { read: [\"./refs/**\"] }\n";
    let secret =
        |egress: &str| format!("secrets:\n  dir: {{ source: env, key: REF_DIR{egress} }}\n");
    // The leak rows are the `NIKA-SEC-006` findings (`nika check --json` stamps each).
    let agent_leaks = |r: &CheckReport| {
        (r.secret_leaks.iter())
            .filter(|leak| leak.sink == "agent" && leak.secret == "dir")
            .count()
    };
    let entry = file("./refs/${{ secrets.dir }}.png");
    let r = report(&look(&format!("{SEAT}{}{grant}", secret("")), "", &entry));
    assert_eq!(
        agent_leaks(&r),
        1,
        "the entry's secret reaches the agent sink"
    );
    assert!(!r.is_clean());
    let sanctioned = secret(", egress: [{ to: \"agent\" }]");
    let r = report(&look(&format!("{SEAT}{sanctioned}{grant}"), "", &entry));
    assert_eq!(
        agent_leaks(&r),
        0,
        "`to: agent` sanctions the entry as it does the prompt"
    );
}

/// A `source: file` entry is the agent's own private read: with tools that admit ingress and
/// egress, the agent holds the three legs of `NIKA-SEC-009` by itself, and the finding names
/// that leg (never a "project file"). A literal path counts as well as a rendered one.
#[test]
fn a_file_entry_beside_ingress_and_egress_tools_is_sec_009_by_its_vision_leg() {
    let head = format!(
        "{SEAT}permits:\n  tools: [\"nika:fetch\"]\n  net: {{ http: [\"example.com\"] }}\n  \
         fs: {{ read: [\"./refs/**\"] }}\n"
    );
    let tools = "      tools: [\"nika:fetch\"]\n";
    let r = report(&look(&head, tools, &file("./refs/plan.png")));
    assert_eq!(codes(&r), ["NIKA-SEC-009"]);
    let words = words(&r);
    assert!(words.contains("`source: file` entry"), "{words}");
    assert!(words.contains("whatever its path form"), "{words}");
    assert!(!words.contains("project file"), "{words}");
}

/// The same agent without a vision file holds no private read: its tools alone are ingress
/// and egress, not the three legs.
#[test]
fn the_same_tools_without_a_file_entry_hold_no_private_read() {
    let head = format!(
        "{SEAT}permits:\n  tools: [\"nika:fetch\"]\n  net: {{ http: [\"example.com\"] }}\n"
    );
    let yaml = format!(
        "nika: agent-vision\n{head}tasks:\n  look:\n    agent:\n      prompt: \"Check the \
         supplier page.\"\n      tools: [\"nika:fetch\"]\n"
    );
    let r = report(&yaml);
    assert!(
        !codes(&r).contains(&"NIKA-SEC-009".to_owned()),
        "{:?}",
        codes(&r)
    );
}
