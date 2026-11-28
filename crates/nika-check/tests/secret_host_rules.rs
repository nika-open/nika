// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, reason = "required fixture assertions")]

//! What `check` says of a request whose host no `egress:` rule of its secret pins: it reads every
//! rule of that secret on the sink, in whatever order they are written, and it names a host the
//! author can write, the host as the request's URL reads it.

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
    assert_eq!(found.len(), 1, "the fixture refuses one secret flow");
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
            "a rule that pins the destination is found in any order"
        );
    }
    assert!(
        advice(&orders[0]) == advice(&orders[1]),
        "a rule that pins the destination is found in any order"
    );
    assert!(
        advice(&orders[2]) == advice(&orders[3]),
        "a rule that pins the destination is found in any order"
    );
}

/// No rule pins the destination: the repair names every host the rules on that sink clear, in
/// the same words whatever their order, and calls none of them the only one.
#[test]
fn a_destination_no_rule_pins_is_told_every_host_the_rules_clear() {
    let (a, b) = (rule("a.example.com"), rule("b.example.com"));
    let net = "\"a.example.com\", \"b.example.com\", \"c.example.com\"";
    let url = "https://c.example.com/x";
    let first = leak(&fetch(&(a.clone() + &b), net, url));
    assert!(
        first == leak(&fetch(&(b + &a), net, url)),
        "a destination no rule pins is told every host the rules clear"
    );
    assert!(
        first.contains("a.example.com and b.example.com") && !first.contains("only"),
        "a destination no rule pins is told every host the rules clear"
    );
}

/// A rule's `host:` is compared with the host as the request's URL reads it: lowercase, no
/// trailing dot, an international name in its ASCII form. A rule that names the destination in
/// another form is told the form to write, and written so, nothing is left to repair.
#[test]
fn a_rule_host_in_another_form_is_told_the_form_the_url_reads() {
    for (written, url, form) in [
        (
            "CRM.example.com",
            "https://crm.example.com/x",
            "crm.example.com",
        ),
        (
            "crm.example.com.",
            "https://crm.example.com/x",
            "crm.example.com",
        ),
        (
            "bücher.example.com",
            "https://bücher.example.com/x",
            "xn--bcher-kva.example.com",
        ),
    ] {
        let source = fetch(&rule(written), &format!("\"{form}\""), url);
        let told = leak(&source);
        assert!(
            told.contains(&format!("write `host: \"{form}\"`")),
            "{written}: a rule host in another form is told the form the url reads"
        );
        let applied = source.replace(
            &format!("host: \"{written}\""),
            &format!("host: \"{form}\""),
        );
        assert!(
            advice(&applied) == Vec::<String>::new(),
            "{written}: a rule host in another form is told the form the url reads"
        );
    }
}

/// `host:` names one host: a rule written with a wildcard that would cover the destination is
/// told so, and the destination's own host, written there, clears it.
#[test]
fn a_rule_host_with_a_wildcard_is_told_that_host_takes_one_literal_host() {
    let source = fetch(
        &rule("*.example.com"),
        "\"crm.example.com\"",
        "https://crm.example.com/x",
    );
    let told = leak(&source);
    assert!(
        told.contains("`host:` names one literal host and takes no wildcard")
            && told.contains("write `host: \"crm.example.com\"`")
            && told.contains("one rule for each host under `*.example.com` that `send` sends to"),
        "a rule host with a wildcard is told that host takes one literal host"
    );
    let applied = source.replace("host: \"*.example.com\"", "host: \"crm.example.com\"");
    assert!(
        advice(&applied) == Vec::<String>::new(),
        "a rule host with a wildcard is told that host takes one literal host"
    );
}

/// A rule with a wildcard that does not cover the destination is no host to point the request
/// at: beside a literal rule, the repair points at the literal host and names the wildcard rule
/// apart; alone, it names the wildcard rule and points nowhere.
#[test]
fn a_wildcard_rule_that_does_not_cover_the_destination_is_named_apart() {
    let net = "\"a.example.com\", \"c.example.com\"";
    let url = "https://c.example.com/x";
    let beside = leak(&fetch(
        &(rule("a.example.com") + &rule("*.other.com")),
        net,
        url,
    ));
    assert!(
        beside.contains(
            "the rules of `secrets.token` on `nika:fetch` clear a.example.com — point `send` at \
             a.example.com"
        ) && beside.contains(
            "`host:` names one literal host and takes no wildcard, so the rule that names \
             `*.other.com` clears no request"
        ) && !beside.contains("at *.other.com")
            && !beside.contains("one of them"),
        "a wildcard rule that does not cover the destination is named apart"
    );
    let alone = leak(&fetch(&rule("*.other.com"), net, url));
    assert!(
        alone.contains(
            "`host:` names one literal host and takes no wildcard, so the rule of \
             `secrets.token` on `nika:fetch` that names `*.other.com` clears no request"
        ) && !alone.contains("point `send`"),
        "a wildcard rule that does not cover the destination is named apart"
    );
}

/// `call` runs `curl` with the token in a header to a literal URL, under a rule that pins the
/// host on `exec`.
const CURL: &str = "nika: curl-call\nsecrets:\n  token:\n    source: env\n    key: TOKEN\n    \
                    egress:\n      - to: exec\n        host: \"api.example.com\"\npermits:\n  exec: \
                    [\"curl\"]\n  net: { http: [\"other.example.com\"] }\ntasks:\n  call:\n    \
                    exec: { command: [\"curl\", \"-H\", \"Authorization: ${{ secrets.token }}\", \
                    \"https://api.example.com/x\"] }\n";

/// Check reads no host from a command, so the repair says so, keeps the rule, and names the move
/// to a sink a rule can pin, with the tool grant it needs, as a decision for the owner.
#[test]
fn a_host_rule_on_exec_is_told_why_it_clears_nothing_and_what_does() {
    let told = leak(CURL);
    assert!(
        told.ends_with(
            "fix: check reads no host from an `exec:` command, so the `host:` of a rule of \
             `secrets.token` on `exec` clears no request `call` sends — keep the rule as it is \
             and take the secret out of `call`, or restructure. Sending the request with \
             `nika:fetch` to its URL needs `nika:fetch` in `permits.tools` and a rule of that \
             secret on `nika:fetch` in place of the one on `exec`: moving `secrets.token` to \
             that sink is a decision for the person who owns it"
        ) && !told.contains("derived"),
        "the exec refusal names the move as the owner's decision"
    );
}

/// A command that writes no URL has none to send with `nika:fetch`: the repair keeps the rule and
/// takes the secret out, and names no move to `nika:fetch`.
#[test]
fn an_exec_with_no_url_is_not_told_to_send_it_with_fetch() {
    let source = CURL.replace("\"https://api.example.com/x\"", "\"--silent\"");
    assert!(!source.contains("https://"), "the command writes no URL");
    let told = leak(&source);
    assert!(
        told.ends_with(
            "fix: check reads no host from an `exec:` command, so the `host:` of a rule of \
             `secrets.token` on `exec` clears no request `call` sends — keep the rule as it is \
             and take the secret out of `call`, or restructure"
        ) && !told.contains("nika:fetch"),
        "an exec with no URL is told no move to nika:fetch"
    );
}

/// A URL whose host the command does not write, one computed at run or one a `const:` operand
/// holds, has no host the move to `nika:fetch` would clear: the repair names no such move.
#[test]
fn an_exec_url_with_no_written_host_is_not_told_to_send_it_with_fetch() {
    let computed = CURL
        .replace(
            "\"https://api.example.com/x\"",
            "\"https://${{ inputs.h }}/x\"",
        )
        .replace("secrets:\n", "inputs:\n  h: { type: string }\nsecrets:\n");
    let from_const = CURL
        .replace("\"https://api.example.com/x\"", "\"${{ const.url }}\"")
        .replace(
            "secrets:\n",
            "const:\n  url: \"https://api.example.com/x\"\nsecrets:\n",
        );
    for (case, source) in [
        ("a `const:` operand", from_const),
        ("a computed host", computed),
    ] {
        let told = leak(&source);
        assert!(
            told.ends_with(
                "fix: check reads no host from an `exec:` command, so the `host:` of a rule of \
                 `secrets.token` on `exec` clears no request `call` sends — keep the rule as it \
                 is and take the secret out of `call`, or restructure"
            ) && !told.contains("nika:fetch"),
            "{case}: an exec url with no written host is not told to send it with fetch"
        );
    }
}

/// The move the exec repair names, applied to the file as it is written: the request sent with
/// `nika:fetch` to its URL, `nika:fetch` added to `permits.tools`, and the rule on `exec` put on
/// `nika:fetch` with its host. The repair left is the grant of the host the rule pins, and
/// granted, nothing is left.
#[test]
fn the_move_the_exec_repair_names_applied_as_written_leaves_only_the_grant() {
    let moved = CURL
        .replace("- to: exec\n", "- to: \"nika:fetch\"\n")
        .replace(
            "  exec: [\"curl\"]\n",
            "  exec: [\"curl\"]\n  tools: [\"nika:fetch\"]\n",
        )
        .replace(
            "exec: { command: [\"curl\", \"-H\", \"Authorization: ${{ secrets.token }}\", \
             \"https://api.example.com/x\"] }",
            "invoke: { tool: \"nika:fetch\", args: { url: \"https://api.example.com/x\", \
             headers: { Authorization: \"${{ secrets.token }}\" } } }",
        );
    assert!(moved.contains("tool: \"nika:fetch\"") && !moved.contains("command:"));
    assert!(
        advice(&moved)
            == [
                "NIKA-SEC-006 · leak into invoke (task `call`) — secrets.token · fix: add \
             \"api.example.com\" to permits.net.http",
                "NIKA-SEC-004 · `nika:fetch` host `api.example.com` is outside permits.net.http \
                 (task `call`) — fix: add \"api.example.com\" to permits.net.http"
            ],
        "moved to nika:fetch, the grant is the one repair left"
    );
    let granted = moved.replace(
        "http: [\"other.example.com\"]",
        "http: [\"other.example.com\", \"api.example.com\"]",
    );
    assert!(
        advice(&granted) == Vec::<String>::new(),
        "granted, nothing is left"
    );
}

/// `send`'s URL takes its host from `const:`. A rule's `host:` is compared with a host written in
/// the URL, so the repair names that case, never a derived destination, and the URL written
/// literally clears it.
#[test]
fn a_url_built_from_const_is_told_to_be_written_literally() {
    let source = fetch(
        &rule("api.example.com"),
        "\"api.example.com\"",
        "${{ const.base }}/x",
    )
    .replace(
        "tasks:\n",
        "const:\n  base: \"https://api.example.com\"\ntasks:\n",
    );
    let told = leak(&source);
    assert!(
        told.ends_with(
            "fix: the URL of `send` takes its host from `const:`, and a rule's `host:` is \
             compared only with a host written in the URL — write the URL literally in `send`, \
             or restructure"
        ),
        "a url built from const is told to be written literally"
    );
    let literal = source.replace("${{ const.base }}/x", "https://api.example.com/x");
    assert!(
        advice(&literal) == Vec::<String>::new(),
        "a url built from const is told to be written literally"
    );
}

/// `token` may reach only `nika:jq`, and `send` posts it to a host `permits.net.http` refuses.
/// The file allows it no network destination, so the repair offers none: it says to take the
/// secret out of the request, and leaves the new host to the owner. Beside a rule on the network,
/// it offers one.
#[test]
fn a_secret_the_file_lets_reach_no_host_is_offered_no_other_destination() {
    let grant = |rules: &str| -> String {
        advice(&fetch(
            rules,
            "\"other.example.com\"",
            "https://api.example.com/x",
        ))
        .into_iter()
        .find(|f| f.starts_with("NIKA-SEC-004"))
        .expect("the grant refuses the host")
    };
    let nowhere = grant("      - to: \"nika:jq\"\n");
    assert!(
        nowhere.contains(
            "which no `egress:` rule of that secret allows: take the secret out of this request. \
             Letting api.example.com receive `secrets.token` is a decision for the person who \
             owns that secret"
        ),
        "a secret the file lets reach no host is offered no other destination"
    );
    let elsewhere = grant(&rule("crm.example.com"));
    assert!(
        elsewhere.contains(
            "allows: send it to a destination the file already allows for that secret, or take \
             the secret out of this request"
        ),
        "a secret the file lets reach no host is offered no other destination"
    );
}
