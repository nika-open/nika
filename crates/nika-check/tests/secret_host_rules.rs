// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, reason = "required fixture assertions")]

//! What `check` says of a request whose host no `egress:` rule of its secret pins: it reads every
//! rule of that secret on the sink, in whatever order they are written.

use nika_check::check;
use nika_schema::{FileId, ParseMode, parse};

/// Every finding about a host or a secret's destination, `code · message`, in report order.
fn advice(source: &str) -> Vec<String> {
    let workflow = parse(source, FileId::new(0), ParseMode::Strict).expect("fixture parses");
    check(&workflow)
        .findings
        .into_iter()
        .filter_map(|f| {
            let code = f.code?;
            [
                "NIKA-SEC-004",
                "NIKA-AUTH-006",
                "NIKA-SEC-005",
                "NIKA-SEC-006",
            ]
            .contains(&code.as_str())
            .then(|| format!("{code} · {}", f.message))
        })
        .collect()
}

/// The one `NIKA-SEC-006` finding of `source`.
fn leak(source: &str) -> String {
    let found: Vec<String> = advice(source)
        .into_iter()
        .filter(|f| f.starts_with("NIKA-SEC-006"))
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    found.concat()
}

/// `send` posts `secrets.token`, in a header, to `url`, under `rules` and `permits.net.http`
/// holding `net`.
fn fetch(rules: &str, net: &str, url: &str) -> String {
    format!(
        "nika: host-rules\nsecrets:\n  token:\n    source: env\n    key: TOKEN\n    egress:\n\
         {rules}permits:\n  tools: [\"nika:fetch\"]\n  net:\n    http: [{net}]\ntasks:\n  send:\n\
         \x20   invoke:\n      tool: \"nika:fetch\"\n      args:\n        url: \"{url}\"\n\
         \x20       method: POST\n        headers: {{ x-key: \"${{{{ secrets.token }}}}\" }}\n"
    )
}

/// A rule that clears `nika:fetch` for `host`.
fn rule(host: &str) -> String {
    format!("      - to: \"nika:fetch\"\n        host: \"{host}\"\n")
}

/// A rule that clears `nika:fetch` for the URL the secret is.
const SELF_RULE: &str = "      - to: \"nika:fetch\"\n        host_from_self: true\n";

/// A rule pins the destination and `permits.net.http` refuses it: whatever rule comes first, the
/// one missing layer is the grant, as `NIKA-SEC-004` says too.
#[test]
fn a_rule_that_pins_the_destination_is_found_in_any_order() {
    let (a, b) = (rule("a.example.com"), rule("b.example.com"));
    let (net, url) = ("\"a.example.com\"", "https://b.example.com/x");
    let orders = [
        fetch(&(a.clone() + &b), net, url),
        fetch(&(b.clone() + &a), net, url),
        fetch(&(SELF_RULE.to_owned() + &b), net, url),
        fetch(&(b.clone() + SELF_RULE), net, url),
    ];
    for source in &orders {
        assert!(
            leak(source).ends_with("fix: add \"b.example.com\" to permits.net.http"),
            "{}",
            leak(source)
        );
    }
    assert_eq!(advice(&orders[0]), advice(&orders[1]));
    assert_eq!(advice(&orders[2]), advice(&orders[3]));
}

/// No rule pins the destination: the repair names every host the rules on that sink clear, in
/// the same words whatever their order, and calls none of them the only one.
#[test]
fn a_destination_no_rule_pins_is_told_every_host_the_rules_clear() {
    let (a, b) = (rule("a.example.com"), rule("b.example.com"));
    let net = "\"a.example.com\", \"b.example.com\", \"c.example.com\"";
    let url = "https://c.example.com/x";
    let first = leak(&fetch(&(a.clone() + &b), net, url));
    assert_eq!(first, leak(&fetch(&(b + &a), net, url)));
    assert!(
        first.contains("a.example.com and b.example.com") && !first.contains("only"),
        "{first}"
    );
}
