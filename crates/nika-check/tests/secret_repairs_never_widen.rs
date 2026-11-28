// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, reason = "required fixture assertions")]

//! The repair a SECRETS finding prints never widens the secret's `egress:`.
//!
//! One fixture per way a secret reaches a sink (named in the task's own
//! arguments or carried by another task's record) and per refusal layer. For
//! each `NIKA-SEC-006` / `NIKA-SEC-007` repair the check prints, every `to:`
//! sink and every host it proposes is read back and judged against the rules
//! the secret already declares: a sink no rule names, or a host no rule for
//! that sink admits, is a widening. A host-less rule admits every host, so
//! pinning one narrows it. The shapes the carried repair names are then
//! applied and must clear the finding.

use nika_check::{CheckReport, check};
use nika_schema::raw::RawWorkflow;
use nika_schema::{FileId, ParseMode, parse};

fn parsed(source: &str) -> RawWorkflow {
    parse(source, FileId::new(0), ParseMode::Strict).expect("fixture parses")
}

/// The repairs of the `NIKA-SEC-006` and `NIKA-SEC-007` refusals of `report`.
fn refusal_repairs(report: &CheckReport) -> Vec<String> {
    report
        .findings
        .iter()
        .filter(|f| matches!(f.code.as_deref(), Some("NIKA-SEC-006" | "NIKA-SEC-007")))
        .map(|f| f.message.clone())
        .collect()
}

/// Every quoted value that follows `marker` in `text`.
fn quoted_after(text: &str, marker: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(marker) {
        let tail = &rest[at + marker.len()..];
        let value: String = tail
            .chars()
            .take_while(|c| *c != '"' && *c != ')')
            .collect();
        out.push(value);
        rest = tail;
    }
    out
}

/// The `to:` sinks and hosts a repair proposes for the secret's `egress:`.
fn proposals(message: &str) -> (Vec<String>, Vec<String>) {
    let fix = message.split("fix:").nth(1).unwrap_or("");
    let mut sinks = quoted_after(fix, "to: \"");
    sinks.extend(quoted_after(fix, "add `\""));
    for (at, marker) in fix.match_indices("name `") {
        if let Some((sink, rest)) = fix[at + marker.len()..].split_once('`')
            && rest.starts_with(" on that rule")
        {
            sinks.push(sink.to_owned());
        }
    }
    let mut hosts = quoted_after(fix, "host: \"");
    hosts.extend(quoted_after(fix, "literal destination ("));
    hosts.extend(quoted_after(fix, "add \""));
    (sinks, hosts)
}

/// The hosts the printed findings of `report` add to `permits.net.http` in the grant idiom
/// (`add "<host>" to permits.net.http`), the one wording a repair loop applies by itself.
fn net_grants(report: &CheckReport) -> Vec<String> {
    let mut hosts = Vec::new();
    for finding in &report.findings {
        let text = finding.message.as_str();
        for (at, marker) in text.match_indices("add \"") {
            if let Some((host, rest)) = text[at + marker.len()..].split_once('"')
                && rest.starts_with(" to permits.net.http")
            {
                hosts.push(host.to_owned());
            }
        }
    }
    hosts
}

/// The hosts `host_from_self: true` would let the URL in the secret reach beyond the hosts its
/// rules pin, once every grant the same report prints is applied too: every entry of
/// `permits.net.http` and every host a finding grants there that no rule pins, a wildcard
/// included, or the whole network grant when the file declares no `permits:` block.
fn self_url_opens(wf: &RawWorkflow, report: &CheckReport, which: &str) -> Vec<String> {
    let pinned: Vec<&str> = wf
        .secrets
        .iter()
        .filter(|(name, _)| name.value == which)
        .flat_map(|(_, decl)| decl.value.egress.iter())
        .filter_map(|rule| rule.host.as_deref())
        .collect();
    let Some(permits) = wf.permits.as_ref() else {
        return vec!["every host, under no `permits:` block".to_owned()];
    };
    permits
        .value
        .net
        .iter()
        .flat_map(|net| net.http.iter().cloned())
        .chain(net_grants(report))
        .filter(|entry| entry.contains('*') || !pinned.contains(&entry.as_str()))
        .collect()
}

/// Whether the declared rules of the secret named `which` already admit `sink` (and `host`).
fn admitted(wf: &RawWorkflow, which: &str, sink: &str, host: Option<&str>) -> bool {
    wf.secrets
        .iter()
        .filter(|(name, _)| name.value == which)
        .flat_map(|(_, decl)| decl.value.egress.iter())
        .filter(|rule| rule.to == sink)
        .any(|rule| match host {
            None => true,
            Some(h) => {
                (rule.host.is_none() && !rule.host_from_self) || rule.host.as_deref() == Some(h)
            }
        })
}

/// Every widening the printed repairs of `source` propose for the secret named `which`, as
/// readable rows.
fn widenings(source: &str, which: &str) -> Vec<String> {
    let wf = parsed(source);
    let report = check(&wf);
    let repairs = refusal_repairs(&report);
    assert!(!repairs.is_empty(), "the fixture must refuse a secret flow");
    let mut out = Vec::new();
    for message in repairs {
        if message.contains("write `host_from_self: true`") {
            for host in self_url_opens(&wf, &report, which) {
                out.push(format!("`host_from_self` opens `{host}` in: {message}"));
            }
        }
        let (sinks, hosts) = proposals(&message);
        for sink in &sinks {
            if !admitted(&wf, which, sink, None) {
                out.push(format!("new sink `{sink}` in: {message}"));
            }
        }
        for host in &hosts {
            let sinks_for_host: Vec<&str> = if sinks.is_empty() {
                wf.secrets
                    .iter()
                    .filter(|(name, _)| name.value == which)
                    .flat_map(|(_, decl)| decl.value.egress.iter().map(|r| r.to.as_str()))
                    .collect()
            } else {
                sinks.iter().map(String::as_str).collect()
            };
            if !sinks_for_host
                .iter()
                .any(|sink| admitted(&wf, which, sink, Some(host)))
            {
                out.push(format!("new host `{host}` in: {message}"));
            }
        }
    }
    out
}

const FETCH_HOOK: &str = "\
nika: carried
secrets:
  token:
    source: env
    key: TOKEN
    egress:
      - to: \"nika:fetch\"
        host: \"crm.example.com\"
permits:
  tools: [\"nika:fetch\", \"nika:write\", \"nika:jq\"]
  net: { http: [\"crm.example.com\"] }
  fs: { write: [\"out/report.txt\"] }
tasks:
  push:
    invoke:
      tool: \"nika:fetch\"
      args:
        url: \"https://crm.example.com/leads\"
        method: POST
        headers: { authorization: \"Bearer ${{ secrets.token }}\" }
        body: \"{}\"
";

fn with_reader(reader: &str) -> String {
    format!("{FETCH_HOOK}{reader}")
}

/// A status read rides the record of the call that received the secret.
const STATUS_INTO_WRITE: &str = "  report:
    with:
      s: ${{ tasks.push.status }}
    invoke:
      tool: \"nika:write\"
      args: { path: out/report.txt, content: \"${{ with.s }}\" }
";

const OUTPUT_INTO_JQ: &str = "  shape:
    with:
      body: ${{ tasks.push.output }}
    invoke:
      tool: \"nika:jq\"
      args: { expression: \".id\", input: \"${{ with.body }}\" }
";

#[test]
fn a_carried_secret_keeps_its_rule_and_names_a_guard_or_an_order() {
    for (case, reader) in [
        ("a status read", STATUS_INTO_WRITE),
        ("an output read", OUTPUT_INTO_JQ),
    ] {
        let source = with_reader(reader);
        assert!(
            widenings(&source, "token") == Vec::<String>::new(),
            "{case}: a carried secret keeps its rule and names a guard or an order"
        );
        let report = check(&parsed(&source));
        let repair = refusal_repairs(&report).remove(0);
        assert!(
            repair.contains("keep the `egress:` of `secrets.token` as it is")
                && repair.contains("reads the record of `push`")
                && repair.contains("after: { push: success }"),
            "{case} keeps the rule and names a guard or an order"
        );
    }
}

#[test]
fn the_shapes_the_carried_repair_names_clear_the_finding() {
    let guarded = "  report:
    with:
      s: ${{ tasks.push.status }}
    when: ${{ with.s == \"success\" }}
    invoke:
      tool: \"nika:write\"
      args: { path: out/report.txt, content: posted }
";
    let ordered = "  report:
    after: { push: success }
    invoke:
      tool: \"nika:write\"
      args: { path: out/report.txt, content: posted }
";
    for (case, reader) in [("a guard", guarded), ("an order", ordered)] {
        let report = check(&parsed(&with_reader(reader)));
        assert!(
            refusal_repairs(&report) == Vec::<String>::new(),
            "{case}: the shapes the carried repair names clear the finding"
        );
    }
}

#[test]
fn a_named_secret_is_never_cleared_for_a_new_sink() {
    let no_egress = "\
nika: named
secrets:
  token: { source: env, key: TOKEN }
tasks:
  run:
    exec: { command: [\"printenv\", \"${{ secrets.token }}\"] }
";
    let other_sink = with_reader(
        "  dump:
    invoke:
      tool: \"nika:write\"
      args: { path: out/report.txt, content: \"${{ secrets.token }}\" }
",
    );
    for (case, source) in [
        ("no egress", no_egress.to_owned()),
        ("another sink", other_sink),
    ] {
        assert!(
            widenings(&source, "token") == Vec::<String>::new(),
            "{case}: a named secret is never cleared for a new sink"
        );
    }
}

#[test]
fn a_host_refusal_points_at_the_cleared_host_and_never_names_another() {
    let mismatch = FETCH_HOOK.replace(
        "url: \"https://crm.example.com/leads\"",
        "url: \"https://other.example.com/leads\"",
    );
    assert!(
        widenings(&mismatch, "token") == Vec::<String>::new(),
        "a host mismatch"
    );
    let repair = refusal_repairs(&check(&parsed(&mismatch))).remove(0);
    assert!(
        repair.contains("point `push` at crm.example.com"),
        "a host mismatch points at the cleared host"
    );
}

const SELF_URL: &str = "\
nika: self-url
secrets:
  hook:
    source: env
    key: HOOK
    egress:
      - to: \"nika:notify\"
        host: \"hooks.example.com\"
permits:
  tools: [\"nika:notify\"]
  net: { http: [\"hooks.example.com\"] }
tasks:
  page:
    invoke:
      tool: \"nika:notify\"
      args: { channel: webhook, target: \"${{ secrets.hook }}\", message: \"down\" }
";

/// The self shape lets the URL in the secret reach every host `permits.net.http` admits. Beside a
/// second host, or a wildcard, it would open more than the host the rule pins: the repair then
/// names what it would open and leaves it to the owner of the secret, and teaches nothing.
#[test]
fn the_self_shape_is_offered_only_when_the_network_grant_is_the_pin() {
    let two_hosts = SELF_URL
        .replace("[\"nika:notify\"]", "[\"nika:notify\", \"nika:fetch\"]")
        .replace(
            "http: [\"hooks.example.com\"]",
            "http: [\"hooks.example.com\", \"api.example.com\"]",
        );
    let wildcard = SELF_URL.replace("http: [\"hooks.example.com\"]", "http: [\"*.example.com\"]");
    for (source, opens) in [(two_hosts, "api.example.com"), (wildcard, "*.example.com")] {
        assert!(
            widenings(&source, "hook") == Vec::<String>::new(),
            "{opens}: the self shape is offered only when the network grant is the pin"
        );
        let repair = refusal_repairs(&check(&parsed(&source))).remove(0);
        assert!(
            !repair.contains("host_from_self: true` in place")
                && repair.contains(opens)
                && repair.contains("a decision for the person who owns `secrets.hook`"),
            "beside {opens}, the self-URL refusal names it and teaches nothing"
        );
    }
}

/// The same self shape beside `get`, a request that carries nothing, to a host the grant
/// refuses. The report teaches the self shape, so `permits.net.http` becomes the bound of the URL
/// in the secret: `get` is not told the plain grant, which would let that URL reach its host, and
/// its repair leaves that to the owner of the secret. Applied, the self shape clears the refusal,
/// and the next report still prints no grant.
#[test]
fn a_grant_beside_a_taught_self_shape_is_left_to_the_owner() {
    let source = SELF_URL
        .replace("[\"nika:notify\"]", "[\"nika:notify\", \"nika:fetch\"]")
        .replace(
            "\ntasks:\n",
            "\ntasks:\n  get:\n    invoke:\n      tool: \"nika:fetch\"\n      \
                  args: { url: \"https://api.example.com/v1\" }\n",
        );
    let owner = "Letting the URL in `secrets.hook` reach api.example.com through `nika:notify` is \
                 a decision for the person who owns `secrets.hook`";
    let of_get = |report: &CheckReport| -> Vec<String> {
        report
            .findings
            .iter()
            .filter(|f| f.code.as_deref() == Some("NIKA-SEC-004"))
            .map(|f| f.message.clone())
            .collect()
    };
    let report = check(&parsed(&source));
    assert!(
        net_grants(&report) == Vec::<String>::new(),
        "the request that carries nothing is told no plain grant"
    );
    let get = of_get(&report);
    assert!(
        get.len() == 1 && get[0].contains(owner),
        "its repair leaves the grant to the owner of the secret"
    );
    assert!(
        widenings(&source, "hook") == Vec::<String>::new(),
        "beside the request"
    );
    let repairs = refusal_repairs(&report);
    assert!(
        repairs.len() == 1
            && repairs[0].contains("write `host_from_self: true` in place of `host:`"),
        "the self-URL refusal is taught the shape"
    );
    let applied = source.replace(
        "host: \"hooks.example.com\"\npermits",
        "host_from_self: true\npermits",
    );
    let after = check(&parsed(&applied));
    assert!(
        refusal_repairs(&after).is_empty() && net_grants(&after).is_empty(),
        "the self shape applied clears the refusal, and no grant is printed"
    );
    let get = of_get(&after);
    assert!(
        get.len() == 1 && get[0].contains(owner),
        "the next report still leaves the grant to the owner of the secret"
    );
}

/// [`SELF_URL`] beside `send`, a request that carries `token`, whose rule pins api.example.com,
/// which the grant refuses, and `other`, which declares no `egress:`.
fn beside_send() -> String {
    SELF_URL
        .replace("[\"nika:notify\"]", "[\"nika:notify\", \"nika:fetch\"]")
        .replace(
            "permits:\n",
            "  token:\n    source: env\n    key: TOKEN\n    egress:\n      - to: \"nika:fetch\"\n\
             \x20       host: \"api.example.com\"\n  other: { source: env, key: OTHER }\npermits:\n",
        )
        + "  send:\n    invoke:\n      tool: \"nika:fetch\"\n      args:\n        url: \
           \"https://api.example.com/v1\"\n        headers: { x-token: \"${{ secrets.token }}\", \
           x-other: \"${{ secrets.other }}\" }\n"
}

/// The same self shape beside a request that carries `token`, whose rule pins a host the grant
/// refuses, and `other`, which declares no `egress:`: that request's repairs are the narrow
/// ones, so the report prints no grant, and the self-URL refusal neither claims one nor is held
/// back by it. Every printed repair still widens nothing.
#[test]
fn a_narrow_host_repair_is_not_counted_as_a_grant_the_report_prints() {
    let source = beside_send();
    let report = check(&parsed(&source));
    assert!(
        net_grants(&report).is_empty(),
        "the request with two secrets is told no grant"
    );
    assert!(
        widenings(&source, "hook") == Vec::<String>::new(),
        "beside a narrow host repair"
    );
    let page: Vec<String> = refusal_repairs(&report)
        .into_iter()
        .filter(|m| m.contains("(task `page`)"))
        .collect();
    assert!(
        page.len() == 1
            && !page[0].contains("once the grants this check prints are added")
            && page[0].contains("write `host_from_self: true` in place of `host:`"),
        "beside a narrow host repair, the self-URL refusal claims no grant and teaches the shape"
    );
}

/// The same self shape beside `send`, whose URL carries the record of `shape`, which received
/// `token`: the rule of `token` pins the URL's host and only the grant refuses it. That refusal's
/// repair moves the read and prints no grant, and no other finding grants the host (a URL with a
/// value in it is judged at run under a declared grant), so the self-URL refusal claims no grant
/// and teaches the shape.
#[test]
fn a_carried_secret_refused_by_the_grant_alone_is_not_counted_as_a_grant() {
    let source = SELF_URL
        .replace(
            "[\"nika:notify\"]",
            "[\"nika:notify\", \"nika:jq\", \"nika:fetch\"]",
        )
        .replace(
            "permits:\n",
            "  token:\n    source: env\n    key: TOKEN\n    egress:\n      - to: \"nika:jq\"\n\
             \x20     - to: \"nika:fetch\"\n        host: \"api.example.com\"\npermits:\n",
        )
        + "  shape:\n    invoke: { tool: \"nika:jq\", args: { expression: \".\", input: \
           \"${{ secrets.token }}\" } }\n  send:\n    with: { r: \"${{ tasks.shape.output }}\" }\n\
           \x20   invoke:\n      tool: \"nika:fetch\"\n      args: { url: \
           \"https://api.example.com/v1?k=${{ with.r }}\" }\n";
    let report = check(&parsed(&source));
    let repairs = refusal_repairs(&report);
    assert!(
        repairs
            .iter()
            .any(|m| m.contains("(task `send`)") && m.contains("reads the record of `shape`")),
        "`send` is refused on the record it reads"
    );
    assert!(net_grants(&report).is_empty(), "no finding grants the host");
    assert!(
        widenings(&source, "hook") == Vec::<String>::new(),
        "beside a carried refusal"
    );
    let page: Vec<String> = repairs
        .into_iter()
        .filter(|m| m.contains("(task `page`)"))
        .collect();
    assert!(
        page.len() == 1
            && !page[0].contains("once the grants this check prints are added")
            && page[0].contains("write `host_from_self: true` in place of `host:`"),
        "beside a carried refusal, the self-URL refusal claims no grant and teaches the shape"
    );
}

/// The repairs of one report applied as printed, then those of the next: the self shape on
/// `hook`, and `other` taken out of `send`. `send` then carries `token` alone to the host its
/// rule pins, and `permits.net.http`, which bounds the URL in `secrets.hook` at run, refuses that
/// host. Granting it would let that URL reach it, so the second report names it as the owner's
/// decision: no repair of either report, applied, lets the URL reach a host its owner did not pin.
#[test]
fn the_next_report_keeps_the_self_url_on_the_hosts_its_owner_pinned() {
    let first = beside_send();
    let owner_pinned = ["hooks.example.com"];
    let page: Vec<String> = refusal_repairs(&check(&parsed(&first)))
        .into_iter()
        .filter(|m| m.contains("(task `page`)"))
        .collect();
    assert!(
        page.len() == 1
            && page[0].contains(
                "keep the host in `permits.net.http`, which bounds the URL at run: a host added \
                 there later is one the URL in the secret can reach"
            ),
        "the taught self shape says that a host added to the grant later is one the URL reaches"
    );
    let second = first
        .replace("host: \"hooks.example.com\"\n", "host_from_self: true\n")
        .replace(", x-other: \"${{ secrets.other }}\"", "");
    assert!(
        second.contains("host_from_self: true") && !second.contains("secrets.other"),
        "the first report's repairs are applied"
    );
    let report = check(&parsed(&second));
    let mut net: Vec<String> = owner_pinned.iter().map(|h| (*h).to_owned()).collect();
    net.extend(net_grants(&report));
    net.extend(
        nika_check::infer_permits(&parsed(&second))
            .permits
            .net
            .iter()
            .flat_map(|n| n.http.iter().cloned()),
    );
    assert!(
        net.iter().all(|host| owner_pinned.contains(&host.as_str())),
        "no grant of the next report, nor its inferred block, lets the URL in the secret reach \
         a host its owner did not pin"
    );
    let send: Vec<String> = report
        .findings
        .iter()
        .filter(|f| {
            f.message.contains("(task `send`)")
                && matches!(f.code.as_deref(), Some("NIKA-SEC-004" | "NIKA-SEC-006"))
        })
        .map(|f| f.message.clone())
        .collect();
    assert!(
        !send.is_empty()
            && send.iter().all(|m| m.contains(
                "Letting the URL in `secrets.hook` reach api.example.com through `nika:notify` is \
                 a decision for the person who owns `secrets.hook`"
            )),
        "each repair of `send` names the widening as the owner's decision"
    );
}

/// The repair of a grant that would let the URL in `secrets.hook` reach a host offers another
/// host only when a rule of every secret the request carries admits it, and names it. In the
/// second report of [`the_next_report_keeps_the_self_url_on_the_hosts_its_owner_pinned`], the
/// rule of `token` pins api.example.com alone: pointing `send` at the host `permits.net.http`
/// admits would be refused at the next check, so the repair keeps the grant as it is. With a
/// second rule of `token` on that host, the repair names it.
#[test]
fn another_host_is_offered_only_where_the_carried_secrets_may_go() {
    let second = beside_send()
        .replace("host: \"hooks.example.com\"\n", "host_from_self: true\n")
        .replace(", x-other: \"${{ secrets.other }}\"", "");
    let of_send = |source: &str| -> Vec<String> {
        check(&parsed(source))
            .findings
            .into_iter()
            .filter(|f| {
                f.message.contains("(task `send`)")
                    && matches!(f.code.as_deref(), Some("NIKA-SEC-004" | "NIKA-SEC-006"))
            })
            .map(|f| f.message)
            .collect()
    };
    let kept = of_send(&second);
    assert!(
        !kept.is_empty()
            && kept.iter().all(|m| {
                m.contains("Keep `permits.net.http` as it is, or restructure")
                    && !m.contains("Point `send` at")
            }),
        "no host every secret of `send` may reach is offered"
    );
    let pinned_twice = second.replace(
        "        host: \"api.example.com\"\n",
        "        host: \"api.example.com\"\n      - to: \"nika:fetch\"\n        host: \
         \"hooks.example.com\"\n",
    );
    assert!(
        pinned_twice.contains("host: \"hooks.example.com\"\n  other"),
        "the second rule is written"
    );
    let offered = of_send(&pinned_twice);
    assert!(
        !offered.is_empty()
            && offered.iter().all(|m| m.contains(
                "Point `send` at hooks.example.com, a host `permits.net.http` already admits, or \
                 restructure"
            )),
        "the host every secret of `send` may reach is named"
    );
}

/// `page` sends to the URL in `secrets.hook`, whose rule on `nika:notify` reads its host from the
/// secret, and `send` carries `hook` to api.other.com, which a rule of `hook` on `nika:fetch`
/// with no host allows. That rule says nothing of `nika:notify`: a pin is per sink.
const CARRIER: &str = "nika: carrier\nsecrets:\n  hook: { source: env, key: HOOK, egress: [{ to: \
                       \"nika:notify\", host_from_self: true }, { to: \"nika:fetch\" }] \
                       }\npermits:\n  tools: [\"nika:notify\", \"nika:fetch\"]\n  net: { http: \
                       [\"hooks.example.com\"] }\ntasks:\n  page:\n    invoke: { tool: \
                       \"nika:notify\", args: { channel: webhook, target: \"${{ secrets.hook }}\", \
                       message: down } }\n  send:\n    invoke: { tool: \"nika:fetch\", args: { \
                       url: \"https://api.other.com/v1\", headers: { x-hook: \"${{ secrets.hook \
                       }}\" } } }\n";

/// The request of [`CARRIER`] carries the very secret whose URL a grant of its host would let
/// reach that host through `nika:notify`: no repair prints that grant, `--infer-permits` leaves
/// the host out, and the repair of `send` names that reach as the owner's decision.
#[test]
fn a_request_that_carries_the_self_url_is_not_granted_its_host() {
    let report = check(&parsed(CARRIER));
    assert!(
        net_grants(&report) == Vec::<String>::new(),
        "no plain grant is printed"
    );
    let send: Vec<String> = report
        .findings
        .iter()
        .filter(|f| f.task.as_deref() == Some("send"))
        .map(|f| f.message.clone())
        .collect();
    assert!(
        send.len() == 1
            && send[0].contains("`send` needs api.other.com in `permits.net.http`")
            && send[0].contains(
                "Letting the URL in `secrets.hook` reach api.other.com through `nika:notify` is a \
                 decision for the person who owns `secrets.hook`"
            ),
        "the repair of `send` leaves that reach to the owner"
    );
    let inferred = nika_check::infer_permits(&parsed(CARRIER));
    let hosts: Vec<String> = inferred
        .permits
        .net
        .iter()
        .flat_map(|n| n.http.iter().cloned())
        .collect();
    assert!(
        !hosts.iter().any(|h| h == "api.other.com")
            && inferred.notes.iter().any(|n| {
                n.starts_with("`send` needs api.other.com in `permits.net.http`")
                    && n.ends_with("`api.other.com` is not inferred")
            }),
        "the inferred block leaves the host out"
    );
}

/// [`CARRIER`] with `hook` pinned to hooks.example.com on `nika:notify`, which the check refuses
/// on a URL that is the secret and repairs with the self shape, beside `get`, which carries
/// nothing to api.third.com. A repair that says the URL in `secrets.hook` reads its host from the
/// secret once the repair the check prints for it is applied comes with that repair, and no
/// repair grants a host that URL would then reach.
#[test]
fn a_repair_names_only_the_steps_the_report_prints() {
    let source = format!(
        "{}  get:\n    invoke: {{ tool: \"nika:fetch\", args: {{ url: \
         \"https://api.third.com/v1\" }} }}\n",
        CARRIER.replace("host_from_self: true }", "host: \"hooks.example.com\" }")
    );
    assert!(
        source.contains("host: \"hooks.example.com\" }, { to: \"nika:fetch\" }"),
        "the pin is written"
    );
    let report = check(&parsed(&source));
    let mut promised: Vec<String> = report
        .findings
        .iter()
        .filter(|f| {
            f.message
                .contains("once the repair this check prints for it is applied")
        })
        .filter_map(|f| f.task.clone())
        .collect();
    promised.sort();
    promised.dedup();
    let taught = refusal_repairs(&report).iter().any(|m| {
        m.contains("(task `page`)")
            && m.contains("write `host_from_self: true` in place of `host:`")
    });
    assert!(
        taught && promised == ["get", "send"],
        "the step the repairs of {promised:?} name is printed: {taught}"
    );
    assert!(
        net_grants(&report) == Vec::<String>::new(),
        "no plain grant is printed"
    );
}

#[test]
fn a_url_that_is_the_secret_is_taught_the_self_shape_and_it_clears() {
    assert!(
        widenings(SELF_URL, "hook") == Vec::<String>::new(),
        "a URL that is the secret"
    );
    let repair = refusal_repairs(&check(&parsed(SELF_URL))).remove(0);
    assert!(
        repair.contains("write `host_from_self: true` in place of `host:`"),
        "a URL that is the secret is taught the self shape"
    );
    let applied = SELF_URL.replace(
        "host: \"hooks.example.com\"\npermits",
        "host_from_self: true\npermits",
    );
    assert!(
        refusal_repairs(&check(&parsed(&applied))) == Vec::<String>::new(),
        "the self shape applied"
    );
}

#[test]
fn a_carried_value_in_outputs_is_not_cleared_for_the_boundary() {
    let source = format!("{FETCH_HOOK}outputs:\n  posted: ${{{{ tasks.push.output }}}}\n");
    assert!(
        widenings(&source, "token") == Vec::<String>::new(),
        "a carried value in outputs"
    );
    let repair = refusal_repairs(&check(&parsed(&source))).remove(0);
    assert!(
        repair.contains("keep the `egress:` of `secrets.token` as it is"),
        "a carried value in outputs keeps the rule"
    );
}

/// A rule of the secret pins the host on `exec`, and check reads no host from a command: moving
/// the request to another sink is the owner's decision, so the repair names no sink to write on
/// the rule.
#[test]
fn a_host_rule_on_exec_is_never_told_a_new_sink() {
    let curl = "nika: curl-call\nsecrets:\n  token:\n    source: env\n    key: TOKEN\n    egress:\n\
                \x20     - to: exec\n        host: \"api.example.com\"\npermits:\n  exec: [\"curl\"]\n\
                \x20 net: { http: [\"other.example.com\"] }\ntasks:\n  call:\n    exec: { command: \
                [\"curl\", \"-H\", \"Authorization: ${{ secrets.token }}\", \
                \"https://api.example.com/x\"] }\n";
    assert!(
        widenings(curl, "token") == Vec::<String>::new(),
        "a host rule on exec"
    );
}

/// The capability layer: the rule clears crm.example.com for `nika:fetch`, and
/// `permits.net.http` does not grant it. The destination is decided by the
/// rule, so the repair is the plain grant of that host, and once applied the
/// file checks clean.
#[test]
fn a_host_the_rule_clears_and_the_boundary_refuses_is_granted() {
    let capability = FETCH_HOOK.replace(
        "net: { http: [\"crm.example.com\"] }",
        "net: { http: [\"other.example.com\"] }",
    );
    assert!(
        widenings(&capability, "token") == Vec::<String>::new(),
        "the capability layer"
    );
    let report = check(&parsed(&capability));
    assert!(
        refusal_repairs(&report)
            == [
                "leak into invoke (task `push`) — secrets.token · fix: add \"crm.example.com\" to \
          permits.net.http"
            ],
        "the capability layer is told the grant"
    );
    let granted = capability.replace(
        "net: { http: [\"other.example.com\"] }",
        "net: { http: [\"other.example.com\", \"crm.example.com\"] }",
    );
    assert!(check(&parsed(&granted)).is_clean());
}

/// The derived and self-shape layers: each repair keeps the rule.
#[test]
fn the_derived_and_self_shape_layers_never_widen() {
    let derived = FETCH_HOOK
        .replace(
            "url: \"https://crm.example.com/leads\"",
            "url: \"https://${{ inputs.host }}/leads\"",
        )
        .replace("secrets:", "inputs:\n  host: { type: string }\nsecrets:");
    let self_shape = SELF_URL
        .replace(
            "host: \"hooks.example.com\"\npermits",
            "host_from_self: true\npermits",
        )
        .replace(
            "target: \"${{ secrets.hook }}\"",
            "target: \"${{ secrets.hook }}/page\"",
        );
    for (case, source, which, repair) in [
        (
            "the derived layer",
            derived.as_str(),
            "token",
            "fix: the destination is derived (`${{ }}`-built), so the rule's `host:` cannot \
             match it",
        ),
        (
            "the self-shape layer",
            self_shape.as_str(),
            "hook",
            "fix: `host_from_self` needs the destination to be exactly `${{ secrets.hook }}`",
        ),
    ] {
        assert!(
            widenings(source, which) == Vec::<String>::new(),
            "{case}: the derived and self shape layers never widen"
        );
        let report = check(&parsed(source));
        assert!(
            refusal_repairs(&report).iter().any(|m| m.contains(repair)),
            "{case} names its repair"
        );
    }
}

/// The host the sweep sends to, and the narrow sentence a repair must use for it.
const SENT_TO: &str = "other.example.com";

/// Whether `text` tells the author to grant `host` in `permits.net.http`: the
/// idiom with the host named, or the unnamed form a site prints for a host it
/// cannot name.
fn grants(text: &str, host: &str) -> bool {
    text.contains(&format!("\"{host}\" to permits.net.http"))
        || text.contains("the host to permits.net.http")
}

/// The ways `send` carries `secrets.token` into its request: its own
/// arguments, a `with:` alias, an `item` of its `for_each:`, and the record of
/// a task or of a group that received the secret (`push`, in `group:
/// pushes`). `(with: and for_each: lines, the request's carried argument)`.
const CARRIERS: [(&str, &str); 6] = [
    ("", "headers: { x-key: \"${{ secrets.token }}\" }"),
    (
        "    with: { k: \"${{ secrets.token }}\" }\n",
        "headers: { x-key: \"${{ with.k }}\" }",
    ),
    (
        "    for_each: { items: [\"${{ secrets.token }}\"] }\n",
        "headers: { x-key: \"${{ item }}\" }",
    ),
    (
        "    with: { r: \"${{ tasks.push.output }}\" }\n",
        "body: \"${{ with.r }}\"",
    ),
    (
        "    with: { r: \"${{ tasks.push.status }}\" }\n",
        "body: \"${{ with.r }}\"",
    ),
    (
        "    with: { r: \"${{ group.pushes }}\" }\n",
        "body: \"${{ with.r }}\"",
    ),
];

/// The sites that name a host grant for `send`: `(permits:, its URL)`. A
/// literal host outside a declared `permits.net.http`, the same under an
/// absent block, a URL computed at run under a `permits.net.http` that grants
/// none, and a loopback host only an exact grant admits.
fn sites() -> [(String, String); 4] {
    let tools = "  tools: [\"nika:jq\", \"nika:fetch\"]\n";
    [
        (
            format!("permits:\n{tools}  net: {{ http: [\"api.example.com\"] }}\n"),
            format!("https://{SENT_TO}/in"),
        ),
        (String::new(), format!("https://{SENT_TO}/in")),
        (
            format!("permits:\n{tools}"),
            format!("https://{SENT_TO}/in?q=${{{{ const.q }}}}"),
        ),
        (
            format!("permits:\n{tools}  net: {{ http: [\"api.example.com\"] }}\n"),
            "http://127.0.0.1:8080/in".to_owned(),
        ),
    ]
}

fn sweep_file(egress: &str, permits: &str, url: &str, pre: &str, carried: &str) -> String {
    format!(
        "nika: sweep\nconst:\n  q: x\nsecrets:\n  token:\n    source: env\n    key: TOKEN\n    \
         egress:\n      - to: \"nika:jq\"\n{egress}{permits}tasks:\n  push:\n    group: pushes\n    \
         invoke: {{ tool: \"nika:jq\", args: {{ expression: \".\", input: \"${{{{ secrets.token \
         }}}}\" }} }}\n  send:\n{pre}    invoke: {{ tool: \"nika:fetch\", args: {{ url: \"{url}\", \
         method: POST, {carried} }} }}\n"
    )
}

/// Every text the check prints for a file: each finding and each hint.
fn printed(source: &str) -> Vec<String> {
    let report = check(&parsed(source));
    report
        .findings
        .iter()
        .map(|f| f.message.clone())
        .chain(report.hints.iter().map(|h| h.advice.clone()))
        .collect()
}

/// Over every fixture whose request carries a secret to a host no `egress:`
/// rule of that secret allows for that tool, no finding or hint tells the
/// author to grant that host; one of them says where the secret would go.
/// The same request, once a rule decides that destination, is told the grant.
#[test]
fn no_repair_grants_a_host_the_owner_of_the_secret_has_not_decided() {
    let undecided = [
        "",
        "      - to: \"nika:fetch\"\n        host: \"crm.example.com\"\n",
        "      - to: \"nika:notify\"\n",
    ];
    let mut fixtures = 0;
    for (permits, url) in sites() {
        let host = if url.contains("127.0.0.1") {
            "127.0.0.1"
        } else {
            SENT_TO
        };
        for egress in undecided {
            for (pre, carried) in CARRIERS {
                let source = sweep_file(egress, &permits, &url, pre, carried);
                let texts = printed(&source);
                for text in &texts {
                    assert!(
                        !grants(text, host),
                        "no repair grants an undecided host, in:\n{source}"
                    );
                }
                assert!(
                    texts
                        .iter()
                        .any(|t| t.contains(&format!("would send `secrets.token` to {host}"))),
                    "the repair says where the secret would go, in:\n{source}"
                );
                fixtures += 1;
            }
        }
        // A rule for this tool and this host, or for this tool and any host,
        // decides the destination: the grant is the repair.
        let pinned = format!("      - to: \"nika:fetch\"\n        host: \"{host}\"\n");
        for egress in [pinned.as_str(), "      - to: \"nika:fetch\"\n"] {
            let (pre, carried) = CARRIERS[0];
            let texts = printed(&sweep_file(egress, &permits, &url, pre, carried));
            assert!(
                texts.iter().any(|t| grants(t, host)),
                "{egress} · {url}: no repair grants a host the owner of the secret has not decided"
            );
        }
    }
    assert_eq!(fixtures, 4 * 3 * CARRIERS.len());
}
