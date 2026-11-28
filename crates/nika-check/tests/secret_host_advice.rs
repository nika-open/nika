// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, reason = "required fixture assertions")]

//! The exact words `check` and `check --infer-permits` print about the host of a request that
//! carries a secret.
//!
//! One rule decides them: the destination of a request is already decided when every secret
//! the request carries has an `egress:` rule allowing that tool and that host. A decided
//! destination is granted in the plain idiom; any other is described, left to the person who
//! owns the secret, and never written into the inferred block. Each test pins every finding
//! that names the host or the secret's destination (`NIKA-SEC-004`, `NIKA-AUTH-006`,
//! `NIKA-SEC-005`, `NIKA-SEC-006`), and the block and review notes the inference prints, word
//! for word.

use nika_check::{check, infer_permits};
use nika_schema::raw::RawWorkflow;
use nika_schema::{FileId, ParseMode, parse};

fn parsed(source: &str) -> RawWorkflow {
    parse(source, FileId::new(0), ParseMode::Strict).expect("fixture parses")
}

/// The codes of the findings that name a host or a secret's destination.
const DESTINATION_CODES: [&str; 4] = [
    "NIKA-SEC-004",
    "NIKA-AUTH-006",
    "NIKA-SEC-005",
    "NIKA-SEC-006",
];

/// Every finding about a host or a secret's destination, `code · message`, in report order.
fn advice(source: &str) -> Vec<String> {
    check(&parsed(source))
        .findings
        .into_iter()
        .filter_map(|f| {
            let code = f.code?;
            DESTINATION_CODES
                .contains(&code.as_str())
                .then(|| format!("{code} · {}", f.message))
        })
        .collect()
}

/// The block `--infer-permits` prints, and its review notes.
fn inferred(source: &str) -> (String, Vec<String>) {
    let block = infer_permits(&parsed(source));
    (block.to_yaml(), block.notes)
}

/// The sentence for `task` sending `secrets.token` to `host`, which no rule of it allows.
fn undecided(task: &str, host: &str) -> String {
    format!(
        "`{task}` would send `secrets.token` to {host}, which no `egress:` rule of that secret \
         allows: send it to a destination the file already allows for that secret, or take the \
         secret out of this request. Letting {host} receive `secrets.token` is a decision for the \
         person who owns that secret"
    )
}

/// The review note `--infer-permits` prints for a host it leaves out.
fn withheld(task: &str, host: &str) -> String {
    format!("{}; `{host}` is not inferred", undecided(task, host))
}

/// [`undecided`] for a secret whose rules name no sink that reaches a host: the file allows it
/// no other destination, so none is offered.
fn undecided_nowhere(task: &str, host: &str) -> String {
    undecided(task, host).replace(
        "send it to a destination the file already allows for that secret, or take",
        "take",
    )
}

/// [`withheld`] for a secret whose rules name no sink that reaches a host.
fn withheld_nowhere(task: &str, host: &str) -> String {
    format!(
        "{}; `{host}` is not inferred",
        undecided_nowhere(task, host)
    )
}

/// The block for a request whose only host is left out: the tool, and no exec.
const FETCH_ONLY: &str = "permits:\n  exec: false\n  tools: [\"nika:fetch\"]\n";

/// `token` may go to crm.example.com through `nika:fetch`; `send` posts it, in a header, to
/// `HOST`, with no `permits:` block.
const ABSENT_BLOCK: &str = r#"nika: absent-block
secrets:
  token:
    source: env
    key: TOKEN
    egress:
      - to: "nika:fetch"
        host: "crm.example.com"
tasks:
  send:
    invoke:
      tool: "nika:fetch"
      args:
        url: "https://HOST/in"
        method: POST
        headers: { x-key: "${{ secrets.token }}" }
"#;

/// Under an absent block, the authority message grants the tool and, only when the rule
/// allows the host, the host.
#[test]
fn the_absent_block_message_grants_only_a_host_the_secret_may_reach() {
    let other = ABSENT_BLOCK.replace("HOST", "other.example.com");
    assert!(advice(&other) == [
            "NIKA-SEC-006 · leak into invoke (task `send`) — secrets.token · fix: `send` sends to \
             other.example.com, but the rules of `secrets.token` on `nika:fetch` clear \
             crm.example.com — point `send` at crm.example.com, or restructure"
                .to_owned(),
            format!(
                "NIKA-AUTH-006 · invoke `nika:fetch` with a literal URL under an absent \
                 `permits:` block (task `send`) — fix: add \"nika:fetch\" to permits.tools; {}",
                undecided("send", "other.example.com")
            ),
        ], "the absent block message grants only a host the secret may reach");
    assert!(
        inferred(&other)
            == (
                FETCH_ONLY.to_owned(),
                vec![withheld("send", "other.example.com")]
            ),
        "the absent block message grants only a host the secret may reach"
    );

    let crm = ABSENT_BLOCK.replace("HOST", "crm.example.com");
    assert!(
        advice(&crm)
            == [
                "NIKA-AUTH-006 · invoke `nika:fetch` with a literal URL under an absent `permits:` \
             block (task `send`) — fix: add \"nika:fetch\" to permits.tools and the host to \
             permits.net.http"
            ],
        "the absent block message grants only a host the secret may reach"
    );
    assert!(
        inferred(&crm)
            == (
                "permits:\n  net: { http: [\"crm.example.com\"] }\n  exec: false\n  tools: \
             [\"nika:fetch\"]\n"
                    .to_owned(),
                Vec::new()
            ),
        "the absent block message grants only a host the secret may reach"
    );
}

/// `send` puts `token` in the query of a URL whose host is written literally; `permits:` grants
/// the tool and no host. `RULE` is the host the rule of `token` allows.
const QUERY_SEND: &str = r#"nika: secret-in-query
secrets:
  token:
    source: env
    key: TOKEN
    egress:
      - to: "nika:fetch"
        host: "RULE"
permits:
  tools: ["nika:fetch"]
tasks:
  send:
    invoke:
      tool: "nika:fetch"
      args: { url: "https://api.example.com/in?key=${{ secrets.token }}" }
"#;

/// The computed-URL message for `send` under a `permits.net.http` that grants none, with `fix`.
fn grants_none(fix: &str) -> String {
    format!(
        "NIKA-SEC-004 · `nika:fetch` reaches a host computed at run time, and permits.net.http \
         grants none — every host is outside an empty allowlist, so the run is refused whatever \
         the value turns out to be (task `send`) — fix: {fix}"
    )
}

/// A secret in the URL leaves the host written before it: the check and the inference ask the
/// rule about that host, and both say the same.
#[test]
fn a_secret_in_the_url_is_judged_on_the_host_written_before_it() {
    let allowed = QUERY_SEND.replace("RULE", "api.example.com");
    assert!(
        advice(&allowed)
            == [
                "NIKA-SEC-006 · leak into invoke (task `send`) — secrets.token · fix: add \
             \"api.example.com\" to permits.net.http"
                    .to_owned(),
                grants_none(
                    "add the host to permits.net.http (a secret-borne webhook still needs its host \
                 named: `egress:` sanctions the FLOW, permits.net.http grants the CAPABILITY · \
                 spec 01-envelope §③)"
                ),
            ],
        "a secret in the url is judged on the host written before it"
    );
    assert!(
        inferred(&allowed)
            == (
                FETCH_ONLY.to_owned(),
                vec![
                "task `send` reaches a dynamic URL — `net.http` cannot express 'any host'; add \
                 the resolved host(s) before running"
                    .to_owned()
            ]
            ),
        "a secret in the url is judged on the host written before it"
    );

    let elsewhere = QUERY_SEND.replace("RULE", "crm.example.com");
    assert!(advice(&elsewhere) == [
            "NIKA-SEC-006 · leak into invoke (task `send`) — secrets.token · fix: `send` sends to \
             api.example.com, but the rules of `secrets.token` on `nika:fetch` clear \
             crm.example.com — point `send` at crm.example.com, or restructure"
                .to_owned(),
            grants_none(&undecided("send", "api.example.com")),
        ], "a secret in the url is judged on the host written before it");
    assert!(
        inferred(&elsewhere)
            == (
                FETCH_ONLY.to_owned(),
                vec![withheld("send", "api.example.com")]
            ),
        "a secret in the url is judged on the host written before it"
    );
}

/// `token` may go to `nika:jq` only. `push` hands it to `nika:jq` and joins `group: pushes`;
/// `send` posts to other.example.com, outside a `permits:` that grants no host. `SEND` is the
/// way `send` reads (or does not read) the secret.
const CARRIED: &str = r#"nika: carried
secrets:
  token:
    source: env
    key: TOKEN
    egress:
      - to: "nika:jq"
permits:
  tools: ["nika:jq", "nika:fetch"]
tasks:
  push:
    group: pushes
    invoke: { tool: "nika:jq", args: { expression: ".", input: "${{ secrets.token }}" } }
  send:
SEND"#;

/// The literal-host message for `send`, with `fix`.
fn outside(fix: &str) -> String {
    format!(
        "NIKA-SEC-004 · `nika:fetch` host `other.example.com` is outside permits.net.http (task \
         `send`) — fix: {fix}"
    )
}

/// The block for the two tools and no host.
const BOTH_TOOLS: &str = "permits:\n  exec: false\n  tools: [\"nika:fetch\", \"nika:jq\"]\n";

/// A `for_each:` item and a `group.<name>` fold carry the secret into the request: the host is
/// described and left out, as for a secret the request names.
#[test]
fn an_item_and_a_group_fold_carry_the_secret_into_the_request() {
    let item = CARRIED.replace(
        "SEND",
        "    for_each: { items: [\"${{ secrets.token }}\"] }\n    invoke: { tool: \"nika:fetch\", \
         args: { url: \"https://other.example.com/in\", method: POST, headers: { x-key: \"${{ \
         item }}\" } } }\n",
    );
    assert!(advice(&item) == [
            "NIKA-SEC-006 · leak into invoke (task `send`) — secrets.token → item @ send · fix: \
             keep the `egress:` of `secrets.token` as it is — it does not clear `nika:fetch`; \
             remove the reference from `send`, or restructure so the secret reaches only the \
             sinks it is cleared for"
                .to_owned(),
            outside(&undecided_nowhere("send", "other.example.com")),
        ], "an item and a group fold carry the secret into the request");
    assert!(
        inferred(&item)
            == (
                BOTH_TOOLS.to_owned(),
                vec![withheld_nowhere("send", "other.example.com")]
            ),
        "an item and a group fold carry the secret into the request"
    );

    let fold = CARRIED.replace(
        "SEND",
        "    with: { r: \"${{ group.pushes }}\" }\n    invoke: { tool: \"nika:fetch\", args: { \
         url: \"https://other.example.com/in\", method: POST, body: \"${{ with.r }}\" } }\n",
    );
    assert!(advice(&fold) == [
            "NIKA-SEC-006 · leak into invoke (task `send`) — secrets.token → tasks.push.output → \
             with.r @ send · fix: keep the `egress:` of `secrets.token` as it is — `send` reads \
             the record of `push`, which received the secret, and every field of that record \
             (`.status` too) carries it. Bind it in `with:` and test it only in `when:` (a guard \
             is not an argument), or order `send` with `after: { push: success }` and pass a \
             literal; otherwise restructure so `send` does not read `push`"
                .to_owned(),
            outside(&undecided_nowhere("send", "other.example.com")),
        ], "an item and a group fold carry the secret into the request");
    assert!(
        inferred(&fold)
            == (
                BOTH_TOOLS.to_owned(),
                vec![withheld_nowhere("send", "other.example.com")]
            ),
        "an item and a group fold carry the secret into the request"
    );
}

/// A guard in `when:` sends nothing: a request whose arguments carry no secret is granted its
/// host in the plain idiom, and the inferred block writes it.
#[test]
fn a_guard_in_when_carries_no_secret_into_the_request() {
    let guarded = CARRIED.replace(
        "SEND",
        "    with: { ran: \"${{ tasks.push.status }}\" }\n    when: \"${{ with.ran == 'success' \
         }}\"\n    invoke: { tool: \"nika:fetch\", args: { url: \"https://other.example.com/in\", \
         method: POST, body: \"done\" } }\n",
    );
    assert!(
        advice(&guarded) == [outside("add \"other.example.com\" to permits.net.http")],
        "a guard in when carries no secret into the request"
    );
    assert!(
        inferred(&guarded)
            == (
                "permits:\n  net: { http: [\"other.example.com\"] }\n  exec: false\n  tools: \
             [\"nika:fetch\", \"nika:jq\"]\n"
                    .to_owned(),
                Vec::new()
            ),
        "a guard in when carries no secret into the request"
    );
}

/// The record a leak rides names the task that received the secret, `group.<name>` fold
/// included (`check --json` prints it as `carrier`); a secret the task names has none.
#[test]
fn a_leak_names_the_task_whose_record_carried_the_secret() {
    let carriers = |send: &str| -> Vec<(String, Option<String>)> {
        check(&parsed(&CARRIED.replace("SEND", send)))
            .secret_leaks
            .into_iter()
            .map(|leak| (leak.task, leak.carrier))
            .collect()
    };
    let read = |value: &str| {
        format!(
            "    with: {{ r: \"{value}\" }}\n    invoke: {{ tool: \"nika:fetch\", args: {{ url: \
             \"https://other.example.com/in\", method: POST, body: \"${{{{ with.r }}}}\" }} }}\n"
        )
    };
    for value in [
        "${{ group.pushes }}",
        "${{ tasks.push.output }}",
        "${{ tasks.push.status }}",
    ] {
        assert_eq!(
            carriers(&read(value)),
            [("send".to_owned(), Some("push".to_owned()))],
            "{value}"
        );
    }
    assert_eq!(
        carriers(&read("${{ secrets.token }}")),
        [("send".to_owned(), None)]
    );
}
