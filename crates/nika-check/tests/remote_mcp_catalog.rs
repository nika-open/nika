// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(
    clippy::expect_used,
    reason = "fixture construction and required findings are test assertions"
)]

//! The catalog binding of an MCP server, at check (ADR-159 · spec 02 §Remote MCP servers). A
//! remote entry's `catalog` must name an entry of the engine's catalog whose remote URLs include
//! its `url`, compared in normal form, or the connection lane refuses it as the run does before
//! any request (`NIKA-MCP-007`): a paid server never reads as a free one. A stdio entry bound to
//! an entry the catalog does not hold is advised (`mcp-catalog`), never refused.
//!
//! Every source comes from the injected reader of the public composed-check door: no filesystem,
//! no network, no MCP server. The bound entries are the engine's own (`exa`, reached at
//! `https://mcp.exa.ai/mcp`, and `apify`, at `https://mcp.apify.com`).

use nika_check::{CheckReport, ConnectionMap, check_composed_connected};
use nika_schema::{FileId, ParseMode, parse};

/// The repair a refused binding names.
const CATALOG_FIX: &str = "bind the entry's `catalog` in .nika/mcp_servers.json to a catalog \
                           entry whose remote URLs include its `url`, or remove the field: the \
                           server then reads unpriced";

fn judged(source: &str, registry: &str) -> CheckReport {
    let wf = parse(source, FileId::new(0), ParseMode::Strict).expect("the workflow parses");
    let mut read = |path: &str| match path {
        ".nika/mcp_servers.json" => Ok(registry.to_owned()),
        ".nika/mcp_pins.json" => Ok("{}".to_owned()),
        other => Err(format!("No such file or directory: {other}")),
    };
    check_composed_connected(&wf, "wf.nika", &mut read, &ConnectionMap::new())
}

/// One task `t` that calls `mcp:s/query`, with `host` granted in `permits.net.http`.
fn calling(host: &str) -> String {
    format!(
        "nika: remote\npermits:\n  tools: [\"mcp:s/query\"]\n  net: {{ http: [\"{host}\"] }}\ntasks:\n  t:\n    invoke: {{ tool: \"mcp:s/query\" }}\n"
    )
}

/// The registry naming the one server `s` by `entry`.
fn registry(entry: &str) -> String {
    format!(r#"{{"mcp_servers_format":1,"servers":{{"s":{entry}}}}}"#)
}

/// The connection lane's findings as `(code, task, detail, fix)`.
fn lane_findings(report: &CheckReport) -> Vec<(String, String, String, String)> {
    (report.connections.connection_findings.iter())
        .map(|f| {
            (
                f.code.to_owned(),
                f.task.clone().unwrap_or_default(),
                f.detail.clone(),
                f.fix.clone(),
            )
        })
        .collect()
}

/// A remote entry bound to the catalog entry whose remote URL it is checks clean, in any spelling
/// of that URL, by id or alias in any letter case: the lane records its reach with no refusal.
#[test]
fn a_remote_bound_to_the_entry_that_names_its_url_is_clean() {
    for (entry, host) in [
        (
            r#"{"url":"https://mcp.exa.ai/mcp","catalog":"exa"}"#,
            "mcp.exa.ai",
        ),
        (
            r#"{"url":"HTTPS://MCP.Exa.AI:443/mcp","catalog":"EXA"}"#,
            "mcp.exa.ai",
        ),
        (
            r#"{"url":"https://mcp.apify.com/","catalog":"apify"}"#,
            "mcp.apify.com",
        ),
        (
            r#"{"url":"https://mcp.atlassian.com/v2/mcp","catalog":"Confluence"}"#,
            "mcp.atlassian.com",
        ),
    ] {
        let report = judged(&calling(host), &registry(entry));
        assert!(report.is_clean(), "{entry}: {:#?}", report.findings);
        let refusals: Vec<(Option<&str>, Option<&str>)> = (report.connections.mcp_reaches.iter())
            .map(|reach| {
                (
                    reach.url_refusal.as_deref(),
                    reach.catalog_refusal.as_deref(),
                )
            })
            .collect();
        assert_eq!(refusals, [(None, None)], "{entry}");
    }
}

/// A remote entry bound to a catalog entry whose remote URLs do not include its `url`, to one
/// that names no remote URL, or to an id the catalog does not hold, is refused by the lane
/// (`NIKA-MCP-007`) with the binding's repair; the reach carries why and the check is not clean.
#[test]
fn a_remote_bound_to_an_entry_without_its_url_is_mcp_007() {
    let cases = [
        (
            r#"{"url":"https://mcp.example.com/mcp","catalog":"exa"}"#,
            "it binds catalog entry `exa` for its price, whose remote URLs \
             (https://mcp.exa.ai/mcp) do not include its `url`",
        ),
        (
            r#"{"url":"https://mcp.example.com/mcp","catalog":"filesystem"}"#,
            "it binds catalog entry `filesystem` for its price, which names no remote URL",
        ),
        (
            r#"{"url":"https://mcp.example.com/mcp","catalog":"no-such-entry"}"#,
            "it binds catalog entry `no-such-entry` for its price, and the engine's catalog holds \
             no such entry",
        ),
    ];
    for (entry, why) in cases {
        let report = judged(&calling("mcp.example.com"), &registry(entry));
        assert!(!report.is_clean(), "{entry}");
        assert_eq!(
            lane_findings(&report),
            [(
                "NIKA-MCP-007".to_owned(),
                "t".to_owned(),
                format!("MCP server `s`: {why}"),
                CATALOG_FIX.to_owned(),
            )],
            "{entry}"
        );
        let carried: Vec<Option<&str>> = (report.connections.mcp_reaches.iter())
            .map(|reach| reach.catalog_refusal.as_deref())
            .collect();
        assert_eq!(carried, [Some(why)], "{entry}");
    }
}

/// A `url` the URL rules refuse is judged by them alone: its binding is not read, and the one
/// finding is the URL's.
#[test]
fn a_refused_url_hides_no_rule_and_its_binding_is_not_judged() {
    let report = judged(
        &calling("mcp.example.com"),
        &registry(r#"{"url":"http://mcp.example.com/mcp","catalog":"no-such-entry"}"#),
    );
    let reaches: Vec<(bool, Option<&str>)> = (report.connections.mcp_reaches.iter())
        .map(|reach| {
            (
                reach.url_refusal.is_some(),
                reach.catalog_refusal.as_deref(),
            )
        })
        .collect();
    assert_eq!(reaches, [(true, None)]);
    let codes: Vec<String> = (lane_findings(&report).into_iter())
        .map(|(code, ..)| code)
        .collect();
    assert_eq!(codes, ["NIKA-MCP-007"]);
}

/// A stdio entry bound to an id the catalog does not hold is advised, never refused: the check
/// stays clean and names the binding and its remedy. A stdio entry bound to an entry the catalog
/// holds, even one reached only remotely, is not advised. A `catalog` that is not a string makes
/// the run refuse the registry whole, so no entry is read as remote and nothing is advised.
#[test]
fn a_stdio_binding_is_advised_never_refused() {
    let advised = |entry: &str| {
        let report = judged(
            "nika: local\npermits:\n  tools: [\"mcp:s/query\"]\ntasks:\n  t:\n    invoke: { tool: \"mcp:s/query\" }\n",
            &registry(entry),
        );
        assert!(report.is_clean(), "{entry}: {:#?}", report.findings);
        (report.hints.iter())
            .filter(|hint| hint.kind == "mcp-catalog")
            .map(|hint| (hint.task.clone(), hint.advice.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        advised(r#"{"command":"srv","catalog":"no-such-entry"}"#),
        [(
            "t".to_owned(),
            "MCP server `s` binds catalog entry `no-such-entry` for its price, and the engine's \
             catalog holds no such entry: a call to it reads unpriced unless the engine runs it \
             local, and a cost cap refuses such a call (NIKA-1709). Bind it to an entry `nika \
             catalog --mcp` lists, or remove its `catalog`"
                .to_owned()
        )]
    );
    let none: Vec<(String, String)> = Vec::new();
    assert_eq!(advised(r#"{"command":"srv","catalog":"filesystem"}"#), none);
    assert_eq!(advised(r#"{"command":"srv","catalog":"jira"}"#), none);
    assert_eq!(advised(r#"{"command":"srv"}"#), none);

    let report = judged(
        &calling("mcp.exa.ai"),
        &registry(r#"{"url":"https://mcp.exa.ai/mcp","catalog":7}"#),
    );
    assert!(report.connections.mcp_reaches.is_empty());
    assert!(
        report.hints.iter().all(|hint| hint.kind != "mcp-catalog"),
        "{:#?}",
        report.hints
    );
}
