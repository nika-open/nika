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

fn secret_repairs(report: &CheckReport) -> Vec<String> {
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
    let mut hosts = quoted_after(fix, "host: \"");
    hosts.extend(quoted_after(fix, "literal destination ("));
    hosts.extend(quoted_after(fix, "add \""));
    (sinks, hosts)
}

/// Whether the secret's declared rules already admit `sink` (and `host`).
fn admitted(wf: &RawWorkflow, secret: &str, sink: &str, host: Option<&str>) -> bool {
    wf.secrets
        .iter()
        .filter(|(name, _)| name.value == secret)
        .flat_map(|(_, decl)| decl.value.egress.iter())
        .filter(|rule| rule.to == sink)
        .any(|rule| match host {
            None => true,
            Some(h) => {
                (rule.host.is_none() && !rule.host_from_self) || rule.host.as_deref() == Some(h)
            }
        })
}

/// Every widening the printed repairs of `source` propose, as readable rows.
fn widenings(source: &str, secret: &str) -> Vec<String> {
    let wf = parsed(source);
    let report = check(&wf);
    let repairs = secret_repairs(&report);
    assert!(!repairs.is_empty(), "the fixture must refuse a secret flow");
    let mut out = Vec::new();
    for message in repairs {
        let (sinks, hosts) = proposals(&message);
        for sink in &sinks {
            if !admitted(&wf, secret, sink, None) {
                out.push(format!("new sink `{sink}` in: {message}"));
            }
        }
        for host in &hosts {
            let sinks_for_host: Vec<&str> = if sinks.is_empty() {
                wf.secrets
                    .iter()
                    .filter(|(name, _)| name.value == secret)
                    .flat_map(|(_, decl)| decl.value.egress.iter().map(|r| r.to.as_str()))
                    .collect()
            } else {
                sinks.iter().map(String::as_str).collect()
            };
            if !sinks_for_host
                .iter()
                .any(|sink| admitted(&wf, secret, sink, Some(host)))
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
    for reader in [STATUS_INTO_WRITE, OUTPUT_INTO_JQ] {
        let source = with_reader(reader);
        assert_eq!(widenings(&source, "token"), Vec::<String>::new());
        let report = check(&parsed(&source));
        let repair = secret_repairs(&report).remove(0);
        assert!(
            repair.contains("keep the `egress:` of `secrets.token` as it is")
                && repair.contains("reads the record of `push`")
                && repair.contains("after: { push: success }"),
            "{repair}"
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
    for reader in [guarded, ordered] {
        let report = check(&parsed(&with_reader(reader)));
        assert_eq!(secret_repairs(&report), Vec::<String>::new());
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
    for source in [no_egress.to_owned(), other_sink] {
        assert_eq!(widenings(&source, "token"), Vec::<String>::new());
    }
}

#[test]
fn a_host_refusal_points_at_the_cleared_host_and_never_names_another() {
    let mismatch = FETCH_HOOK.replace(
        "url: \"https://crm.example.com/leads\"",
        "url: \"https://other.example.com/leads\"",
    );
    assert_eq!(widenings(&mismatch, "token"), Vec::<String>::new());
    let repair = secret_repairs(&check(&parsed(&mismatch))).remove(0);
    assert!(
        repair.contains("point `push` at crm.example.com"),
        "{repair}"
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

#[test]
fn a_url_that_is_the_secret_is_taught_the_self_shape_and_it_clears() {
    assert_eq!(widenings(SELF_URL, "hook"), Vec::<String>::new());
    let repair = secret_repairs(&check(&parsed(SELF_URL))).remove(0);
    assert!(
        repair.contains("write `host_from_self: true` in place of `host:`"),
        "{repair}"
    );
    let applied = SELF_URL.replace(
        "host: \"hooks.example.com\"\npermits",
        "host_from_self: true\npermits",
    );
    assert_eq!(
        secret_repairs(&check(&parsed(&applied))),
        Vec::<String>::new()
    );
}

#[test]
fn a_carried_value_in_outputs_is_not_cleared_for_the_boundary() {
    let source = format!("{FETCH_HOOK}outputs:\n  posted: ${{{{ tasks.push.output }}}}\n");
    assert_eq!(widenings(&source, "token"), Vec::<String>::new());
    let repair = secret_repairs(&check(&parsed(&source))).remove(0);
    assert!(
        repair.contains("keep the `egress:` of `secrets.token` as it is"),
        "{repair}"
    );
}

/// The three refusal layers the fixtures above do not reach: the host is cleared but not
/// granted, the destination is built from a value, the self-URL shape is broken. Each repair
/// keeps the rule, and no finding of the file, SECRETS or boundary, tells the author to grant
/// the host the secret would reach.
#[test]
fn the_capability_derived_and_self_shape_layers_never_widen() {
    let capability = FETCH_HOOK.replace(
        "net: { http: [\"crm.example.com\"] }",
        "net: { http: [\"other.example.com\"] }",
    );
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
    for (source, secret, repair) in [
        (
            capability.as_str(),
            "token",
            "fix: `push` would send `secrets.token` to crm.example.com, which `permits.net.http` \
             does not allow: send it to a destination the file already allows for that secret, \
             or take the secret out of this request. Letting crm.example.com receive \
             `secrets.token` through `permits.net.http` is a decision for the person who owns \
             that secret",
        ),
        (
            derived.as_str(),
            "token",
            "fix: the destination is derived (`${{ }}`-built), so the rule's `host:` cannot \
             match it",
        ),
        (
            self_shape.as_str(),
            "hook",
            "fix: `host_from_self` needs the destination to be exactly `${{ secrets.hook }}`",
        ),
    ] {
        assert_eq!(widenings(source, secret), Vec::<String>::new());
        let report = check(&parsed(source));
        assert!(
            secret_repairs(&report).iter().any(|m| m.contains(repair)),
            "{repair} · {:#?}",
            secret_repairs(&report)
        );
        for finding in &report.findings {
            assert!(
                !finding.message.contains("add \"crm.example.com\""),
                "{}",
                finding.message
            );
        }
    }
}
