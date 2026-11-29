// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, reason = "required fixture assertions")]

//! Whether a request's destination is decided, at each site that asks: the grant `NIKA-SEC-004`
//! prints, and the hosts `--infer-permits` leaves out. Each test holds one reading: the self
//! shape of a rule, every secret one request carries, a URL an `exec:` command names, and a
//! loopback host.

use nika_check::{check, infer_permits};
use nika_schema::{FileId, ParseMode, parse};

/// The `NIKA-SEC-004` messages of `source`.
fn grants(source: &str) -> Vec<String> {
    let workflow = parse(source, FileId::new(0), ParseMode::Strict).expect("fixture parses");
    check(&workflow)
        .findings
        .into_iter()
        .filter(|f| f.code.as_deref() == Some("NIKA-SEC-004"))
        .map(|f| f.message)
        .collect()
}

/// The notes `--infer-permits` prints for `source`.
fn notes(source: &str) -> Vec<String> {
    let workflow = parse(source, FileId::new(0), ParseMode::Strict).expect("fixture parses");
    infer_permits(&workflow).notes
}

/// A webhook whose URL is the secret, under a rule that reads its host from the secret: the
/// destination is decided, so the grant for the host computed at run is plain.
#[test]
fn a_self_url_under_its_self_rule_is_given_the_plain_grant() {
    let source = "nika: self-hook\nsecrets:\n  hook: { source: env, key: HOOK, egress: [{ to: \
                  \"nika:notify\", host_from_self: true }] }\npermits:\n  tools: \
                  [\"nika:notify\"]\ntasks:\n  page:\n    invoke: { tool: \"nika:notify\", args: \
                  { channel: webhook, target: \"${{ secrets.hook }}\", message: down } }\n";
    let found = grants(source);
    assert_eq!(
        found.len(),
        1,
        "a self url under its self rule is given the plain grant"
    );
    assert!(
        found[0].ends_with(
            "fix: add the host to permits.net.http (a secret-borne webhook still needs its host \
             named: `egress:` sanctions the FLOW, permits.net.http grants the CAPABILITY · spec \
             01-envelope §③)"
        ),
        "a self url under its self rule is given the plain grant"
    );
}

/// The same self rule, on a webhook whose target is a literal URL outside the grant and whose
/// message carries the secret: the destination is not the secret, so the self rule decides
/// nothing, the repair is the narrow one, and `--infer-permits` leaves the host out.
#[test]
fn a_self_rule_decides_no_literal_target_the_secret_rides_to() {
    let source = "nika: self-hook\nsecrets:\n  hook: { source: env, key: HOOK, egress: [{ to: \
                  \"nika:notify\", host_from_self: true }] }\npermits:\n  tools: \
                  [\"nika:notify\"]\n  net: { http: [\"hooks.example.com\"] }\ntasks:\n  page:\n    \
                  invoke: { tool: \"nika:notify\", args: { channel: webhook, target: \
                  \"https://other.example.com/in\", message: \"${{ secrets.hook }}\" } }\n";
    let found = grants(source);
    assert!(
        found.len() == 1
            && found[0].contains(
                "fix: `page` would send `secrets.hook` to other.example.com, which no `egress:` \
                 rule of that secret allows"
            )
            && !found[0].contains("\"other.example.com\" to permits.net.http"),
        "a self rule decides no literal target the secret rides to"
    );
    assert!(
        notes(source).iter().any(|n| n
            .starts_with("`page` would send `secrets.hook` to other.example.com")
            && n.ends_with("`other.example.com` is not inferred")),
        "a self rule decides no literal target the secret rides to"
    );
}

/// A rule's `host:` is compared only with a host written in the request's URL: a `host:` rule on
/// `exec`, whose command check reads no host from, and one on `nika:fetch` beside a URL that takes
/// its host from `const:`, decide no destination. Where `permits.net.http` refuses that host, the
/// grant is the narrow repair and `--infer-permits` leaves the host out with its note.
#[test]
fn a_host_rule_decides_no_host_the_url_does_not_write() {
    let exec = "nika: curl-call\nsecrets:\n  token: { source: env, key: TOKEN, egress: [{ to: \
                exec, host: \"api.example.com\" }] }\npermits:\n  exec: [\"curl\"]\n  net: { http: \
                [\"other.example.com\"] }\ntasks:\n  call:\n    exec: { command: [\"curl\", \"-H\", \
                \"x-key: ${{ secrets.token }}\", \"https://api.example.com/x\"] }\n";
    let from_const = "nika: const-url\nconst:\n  base: \"https://api.example.com\"\nsecrets:\n  \
                      token: { source: env, key: TOKEN, egress: [{ to: \"nika:fetch\", host: \
                      \"api.example.com\" }] }\npermits:\n  tools: [\"nika:fetch\"]\n  net: { http: \
                      [\"other.example.com\"] }\ntasks:\n  call:\n    invoke: { tool: \
                      \"nika:fetch\", args: { url: \"${{ const.base }}\", headers: { x-key: \
                      \"${{ secrets.token }}\" } } }\n";
    // The rule on `exec` names the host: the repair says so, and why it decides nothing.
    let named = "`call` would send `secrets.token` to api.example.com, which a rule of that secret \
                 on `exec` names, but check reads no host from an `exec:` command, so the `host:` \
                 of a rule of `secrets.token` on `exec` clears no request `call` sends: take the \
                 secret out of this request";
    let none = "`call` would send `secrets.token` to api.example.com, which no `egress:` rule of \
                that secret allows";
    for (case, source, told) in [
        ("a host rule on exec", exec, named),
        ("a URL from const:", from_const, none),
    ] {
        let found = grants(source);
        assert!(
            found.len() == 1
                && found[0].contains(&format!("fix: {told}"))
                && !found[0].contains("\"api.example.com\" to permits.net.http"),
            "{case}: a host rule decides no host the url does not write"
        );
        assert!(
            notes(source)
                .iter()
                .any(|n| n.starts_with(told) && n.ends_with("`api.example.com` is not inferred")),
            "{case}: a host rule decides no host the url does not write"
        );
    }
}

/// `send` carries `alpha`, which a rule lets reach crm.example.com, and `beta`, which no rule
/// lets reach it: the grant would send `beta` there, so the repair is the narrow one, and it
/// names `beta`.
#[test]
fn every_secret_a_request_carries_decides_its_destination() {
    let source = "nika: two-secrets\nsecrets:\n  alpha: { source: env, key: A, egress: [{ to: \
                  \"nika:fetch\", host: \"crm.example.com\" }] }\n  beta: { source: env, key: B, \
                  egress: [{ to: \"nika:fetch\", host: \"other.example.com\" }] }\npermits:\n  \
                  tools: [\"nika:fetch\"]\n  net: { http: [\"other.example.com\"] }\ntasks:\n  \
                  send:\n    invoke: { tool: \"nika:fetch\", args: { url: \
                  \"https://crm.example.com/x\", headers: { x-a: \"${{ secrets.alpha }}\", x-b: \
                  \"${{ secrets.beta }}\" } } }\n";
    let found = grants(source);
    assert_eq!(
        found.len(),
        1,
        "every secret a request carries decides its destination"
    );
    assert!(
        found[0].contains(
            "fix: `send` would send `secrets.beta` to crm.example.com, which no `egress:` rule \
             of that secret allows"
        ),
        "every secret a request carries decides its destination"
    );
}

/// `call` runs `curl` with the token to api.example.com, outside `permits.net.http`. A rule with
/// no host on `exec` decides that destination: the grant is plain, and `--infer-permits` writes
/// the host. A rule on `nika:jq` alone decides none: the repair is the narrow one, and the host
/// is left out with its note.
#[test]
fn an_exec_url_is_judged_on_the_secret_it_carries() {
    let curl = |rules: &str| {
        format!(
            "nika: curl-call\nsecrets:\n  token: {{ source: env, key: TOKEN, egress: [{rules}] \
             }}\npermits:\n  exec: [\"curl\"]\n  net: {{ http: [\"other.example.com\"] }}\n\
             tasks:\n  call:\n    exec: {{ command: [\"curl\", \"-H\", \"x-key: ${{{{ \
             secrets.token }}}}\", \"https://api.example.com/x\"] }}\n"
        )
    };
    let decided = curl("{ to: exec }");
    assert!(
        grants(&decided)
            == [
                "exec URL host `api.example.com` is outside permits.net.http (task `call`) — fix: \
                 add \"api.example.com\" to permits.net.http"
            ],
        "an exec url is judged on the secret it carries"
    );
    assert!(
        !notes(&decided)
            .iter()
            .any(|n| n.contains("is not inferred")),
        "an exec url is judged on the secret it carries"
    );
    let undecided = curl("{ to: \"nika:jq\" }");
    let found = grants(&undecided);
    assert!(
        found.len() == 1
            && found[0].contains(
                "fix: `call` would send `secrets.token` to api.example.com, which no `egress:` \
                 rule of that secret allows"
            ),
        "an exec url is judged on the secret it carries"
    );
    assert!(
        notes(&undecided).iter().any(|n| n
            .starts_with("`call` would send `secrets.token` to api.example.com")
            && n.ends_with("`api.example.com` is not inferred")),
        "an exec url is judged on the secret it carries"
    );
}

/// A loopback host is never inferred, and its note teaches the opt-in. When the request carries a
/// secret no rule lets reach it, the note says so in place of the opt-in.
#[test]
fn a_loopback_host_a_secret_would_reach_is_left_to_the_owner() {
    let source = "nika: loopback\nsecrets:\n  token: { source: env, key: TOKEN, egress: [{ to: \
                  \"nika:fetch\", host: \"crm.example.com\" }] }\npermits:\n  tools: \
                  [\"nika:fetch\"]\ntasks:\n  local:\n    invoke: { tool: \"nika:fetch\", args: { \
                  url: \"http://127.0.0.1:8080/x\", headers: { x-key: \"${{ secrets.token }}\" } \
                  } }\n";
    let found = notes(source);
    assert!(
        found.iter().any(|n| n.starts_with(
            "`local` would send `secrets.token` to 127.0.0.1, which no `egress:` rule"
        ) && n.ends_with("`127.0.0.1` is not inferred")),
        "a loopback host a secret would reach is left to the owner"
    );
}

/// `page` sends to the URL in `secrets.hook`, whose rule reads its host from the secret, beside
/// `get`, which carries nothing, under `permits` (`None`: no block) and with `url`.
fn beside_hook(permits: Option<&str>, url: &str) -> String {
    let permits = permits.map_or(String::new(), |net| {
        format!(
            "permits:\n  tools: [\"nika:notify\", \"nika:fetch\"]\n  net: {{ http: [{net}] }}\n"
        )
    });
    format!(
        "nika: self-hook\ninputs:\n  h: {{ type: string }}\nsecrets:\n  hook: {{ source: env, \
         key: HOOK, egress: [{{ to: \"nika:notify\", host_from_self: true }}] }}\n{permits}\
         tasks:\n  page:\n    invoke: {{ tool: \"nika:notify\", args: {{ channel: webhook, \
         target: \"${{{{ secrets.hook }}}}\", message: down }} }}\n  get:\n    invoke: {{ tool: \
         \"nika:fetch\", args: {{ url: \"{url}\" }} }}\n"
    )
}

/// While the URL in `secrets.hook` reads its host from the secret, `permits.net.http` bounds it
/// at run, so a grant for `get`, which carries nothing, would let that URL reach `get`'s host.
/// The sites the sweep of the display does not reach say so and leave it to the owner of the
/// secret: the tool grant under no `permits:` block, the grant of a host computed at run under a
/// grant that names none, and the note `--infer-permits` prints for a host computed at run.
#[test]
fn a_grant_beside_a_self_url_is_left_to_its_owner_at_every_site() {
    let owner = "is a decision for the person who owns `secrets.hook`";
    let of_get = |source: &str| -> Vec<String> {
        let workflow = parse(source, FileId::new(0), ParseMode::Strict).expect("fixture parses");
        check(&workflow)
            .findings
            .into_iter()
            .filter(|f| {
                f.task.as_deref() == Some("get")
                    && matches!(f.code.as_deref(), Some("NIKA-SEC-004" | "NIKA-AUTH-006"))
            })
            .map(|f| f.message)
            .collect()
    };
    let no_block = beside_hook(None, "https://api.example.com/v1");
    let found = of_get(&no_block);
    assert!(
        found.len() == 1
            && found[0].contains("fix: add \"nika:fetch\" to permits.tools; `get` needs")
            && found[0].contains(owner)
            && !found[0].contains("the host to permits.net.http"),
        "under no `permits:` block"
    );
    let computed = beside_hook(Some(""), "https://${{ inputs.h }}/v1");
    let found = of_get(&computed);
    assert!(
        found.len() == 1
            && found[0].contains("`get` needs the host it computes at run in `permits.net.http`")
            && found[0].contains(owner)
            && !found[0].contains("add the host to permits.net.http"),
        "a host computed at run"
    );
    let declared = beside_hook(Some("\"hooks.example.com\""), "https://${{ inputs.h }}/v1");
    let found = notes(&declared);
    assert!(
        found
            .iter()
            .any(|n| n.starts_with("`get` needs the host it computes at run")
                && n.contains(owner)
                && n.ends_with("no host is inferred for it"))
            && !found.iter().any(|n| n.starts_with("task `get`")),
        "the note of `--infer-permits`"
    );
}

/// The note for `task`, which sends to the URL in `secrets.hook` itself under a rule that reads its
/// host from the secret, while `permits.net.http` names a host.
fn bounded(task: &str) -> String {
    format!(
        "`{task}` sends to the URL in `secrets.hook` itself, whose rule reads its host from the \
         secret (`host_from_self`): at run that URL reaches only the hosts `permits.net.http` \
         names. Adding another host there is a decision for the person who owns `secrets.hook`; \
         no host is inferred for it"
    )
}

/// `page` notifies to the URL in `secrets.hook`, whose rule on `nika:notify` reads its host from
/// the secret, and `ping` fetches that URL, under the rule of `hook` on `nika:fetch` ending in
/// `fetch` and under `permits` (`None`: no block).
fn to_the_url_itself(permits: Option<&str>, fetch: &str) -> String {
    let permits = permits.map_or(String::new(), |net| {
        format!(
            "permits:\n  tools: [\"nika:notify\", \"nika:fetch\"]\n  net: {{ http: [{net}] }}\n"
        )
    });
    format!(
        "nika: self-hook\nsecrets:\n  hook: {{ source: env, key: HOOK, egress: [{{ to: \
         \"nika:notify\", host_from_self: true }}, {{ to: \"nika:fetch\"{fetch} }}] \
         }}\n{permits}tasks:\n  page:\n    invoke: {{ tool: \"nika:notify\", args: {{ channel: \
         webhook, target: \"${{{{ secrets.hook }}}}\", message: down }} }}\n  ping:\n    invoke: \
         {{ tool: \"nika:fetch\", args: {{ url: \"${{{{ secrets.hook }}}}\" }} }}\n"
    )
}

/// A request whose URL is the secret itself needs the host of that URL, through whichever sink
/// it sends: with a rule of `hook` that reads its host from the secret on `nika:notify` and on
/// `nika:fetch`, or an open rule on `nika:fetch`, neither `page` nor `ping` is told to leave the
/// grant to the owner for the other's sink: each is told the plain grant of its host under a
/// grant that names no host, the plain grant of its tool under no `permits:` block (the host of a
/// URL that is the secret is the run's to judge), and, under a grant that names a host, the note
/// of `--infer-permits` that the URL reaches only the hosts named there.
#[test]
fn a_request_to_the_url_itself_needs_its_own_host_on_every_sink() {
    let owner = "is a decision for the person who owns `secrets.hook`";
    for fetch in [", host_from_self: true", ""] {
        let of_requests = |source: &str| -> Vec<String> {
            let workflow =
                parse(source, FileId::new(0), ParseMode::Strict).expect("fixture parses");
            check(&workflow)
                .findings
                .into_iter()
                .filter(|f| matches!(f.task.as_deref(), Some("page" | "ping")))
                .map(|f| f.message)
                .collect()
        };
        let found = of_requests(&to_the_url_itself(Some(""), fetch));
        assert!(
            found.len() == 2
                && found.iter().all(|m| {
                    m.contains("fix: add the host to permits.net.http") && !m.contains(owner)
                }),
            "{fetch:?} under a grant that names no host"
        );
        let found = of_requests(&to_the_url_itself(None, fetch));
        assert!(
            found.len() == 2
                && ["nika:notify", "nika:fetch"].iter().all(|tool| {
                    found
                        .iter()
                        .any(|m| m.ends_with(&format!("fix: add \"{tool}\" to permits.tools")))
                })
                && !found.iter().any(|m| m.contains(owner)),
            "{fetch:?} under no `permits:` block"
        );
        let found = notes(&to_the_url_itself(Some("\"hooks.example.com\""), fetch));
        assert!(
            found == [bounded("page"), bounded("ping")],
            "{fetch:?} in the notes of `--infer-permits`"
        );
    }
}

/// [`to_the_url_itself`] with the rule of `hook` on `nika:notify` pinned to hooks.example.com,
/// which check refuses on a URL that is the secret and repairs with the self shape, and an open
/// rule on `nika:fetch`. That shape stands for the owner's pin, which hands no host to
/// `permits.net.http`: a host added there for `ping` would let the URL in the secret reach it
/// through `nika:notify`, so the note of `--infer-permits` for `ping` leaves that grant to the
/// owner, and check prints no repair for `ping`: under a grant that names a host, whether the
/// URL's host is in it is the run's to judge.
#[test]
fn a_request_to_the_url_itself_is_held_to_a_pin_the_report_teaches() {
    let owner = "is a decision for the person who owns `secrets.hook`";
    let source = to_the_url_itself(Some("\"hooks.example.com\""), "").replace(
        "{ to: \"nika:notify\", host_from_self: true }",
        "{ to: \"nika:notify\", host: \"hooks.example.com\" }",
    );
    assert!(
        source.contains("host: \"hooks.example.com\" }, { to: \"nika:fetch\" }"),
        "the pin is written"
    );
    let workflow = parse(&source, FileId::new(0), ParseMode::Strict).expect("fixture parses");
    let report = check(&workflow);
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.task.as_deref() == Some("page")
                && f.message
                    .contains("write `host_from_self: true` in place of `host:`")),
        "the refusal on `page` teaches the self shape"
    );
    let ping: Vec<&str> = report
        .findings
        .iter()
        .filter(|f| f.task.as_deref() == Some("ping"))
        .map(|f| f.message.as_str())
        .collect();
    assert!(
        ping == Vec::<&str>::new(),
        "under a grant that names a host, whether the URL's host is in it is the run's to judge"
    );
    let found = notes(&source);
    assert!(
        found.iter().any(|n| {
            n.starts_with("`ping` needs the host it computes at run")
                && n.contains(owner)
                && n.ends_with("no host is inferred for it")
        }) && !found.iter().any(|n| n.starts_with("task `ping`")),
        "a request to the url itself is held to a pin the report teaches"
    );
}

/// The notes of a report, as `check --json` and the MCP server's `nika_check` print them, are the
/// ones `--infer-permits` prints: beside the URL in `secrets.hook`, whose rule reads its host from
/// the secret, the note for `get`, whose host is computed at run, leaves that host to the owner.
#[test]
fn the_report_carries_the_notes_infer_permits_prints() {
    let owner = "is a decision for the person who owns `secrets.hook`";
    let source = beside_hook(Some("\"hooks.example.com\""), "https://${{ inputs.h }}/v1");
    let workflow = parse(&source, FileId::new(0), ParseMode::Strict).expect("fixture parses");
    let json = serde_json::to_value(&check(&workflow).permits).expect("the permits serialize");
    let carried: Vec<&str> = json["notes"]
        .as_array()
        .expect("the notes are a list")
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();
    assert!(
        carried.iter().any(|n| {
            n.starts_with("`get` needs the host it computes at run")
                && n.contains(owner)
                && n.ends_with("no host is inferred for it")
        }) && !carried.iter().any(|n| n.starts_with("task `get`")),
        "the report carries the notes infer permits prints"
    );
    assert!(
        carried == notes(&source),
        "the report and `--infer-permits` carry the same notes"
    );
}

/// The basic webhook under the owner's pin, over two rounds: `page` notifies to the URL in
/// `secrets.hook`, whose rule on `nika:notify` pins hooks.example.com, under the grant
/// `["hooks.example.com"]`. Check refuses it and teaches the self shape, which keeps that pin
/// because the grant names only the pinned host. Once that shape is applied, `permits.net.http`
/// bounds the URL at run, so the next report prints no plain grant or note for `page`: it says
/// the URL reaches only the hosts `permits.net.http` names, and leaves another to the owner.
#[test]
fn a_taught_self_shape_once_applied_keeps_the_url_to_the_grant() {
    let pinned = "nika: hook\nsecrets:\n  hook: { source: env, key: HOOK, egress: [{ to: \
                  \"nika:notify\", host: \"hooks.example.com\" }] }\npermits:\n  tools: \
                  [\"nika:notify\"]\n  net: { http: [\"hooks.example.com\"] }\ntasks:\n  \
                  page:\n    invoke: { tool: \"nika:notify\", args: { channel: webhook, target: \
                  \"${{ secrets.hook }}\", message: down } }\n";
    let of_page = |source: &str| -> (Vec<String>, Vec<String>) {
        let workflow = parse(source, FileId::new(0), ParseMode::Strict).expect("fixture parses");
        let report = check(&workflow);
        let found = report
            .findings
            .into_iter()
            .filter(|f| f.task.as_deref() == Some("page"))
            .map(|f| f.message)
            .collect();
        assert!(
            report.permits.notes == infer_permits(&workflow).notes,
            "the report and `--infer-permits` carry the same notes"
        );
        (found, report.permits.notes)
    };
    let (found, _) = of_page(pinned);
    assert!(
        found.len() == 1 && found[0].contains("write `host_from_self: true` in place of `host:`"),
        "round 1 teaches the self shape"
    );
    let applied = pinned.replace("host: \"hooks.example.com\" }]", "host_from_self: true }]");
    assert!(
        applied.contains("host_from_self: true }]") && applied.contains("[\"hooks.example.com\"]"),
        "the self shape is applied and the grant kept"
    );
    let (found, notes) = of_page(&applied);
    assert!(
        found == Vec::<String>::new(),
        "round 2 prints no repair for `page`"
    );
    assert!(
        notes == [bounded("page")],
        "round 2 notes the bound, never the host"
    );
    let workflow = parse(&applied, FileId::new(0), ParseMode::Strict).expect("fixture parses");
    assert_eq!(
        infer_permits(&workflow).permits.net,
        None,
        "the block of round 2 names no host"
    );
}
