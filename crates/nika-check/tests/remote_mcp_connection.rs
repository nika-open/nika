// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(
    clippy::expect_used,
    reason = "fixture construction and required findings are test assertions"
)]

//! A remote MCP server bound to a project connection, at check (ADR-158 §1, §6, §9). The
//! connection lane judges the server's entry as the run does (`NIKA-MCP-007`), requires an exact
//! grant of its host (`NIKA-AUTH-012`, the bare `*` does not count), records its binding, and arms
//! the private-read leg of a tool with no declared role by the connection's `reads_private`. A
//! server bound to no connection is judged as before, its `url` by the same URL rules.
//!
//! Every source comes from the injected reader of the public composed-check door and an inline
//! project file: no filesystem, no network, no MCP server.

use nika_check::{CheckReport, ConnectionMap, check_composed, check_composed_connected};
use nika_schema::{FileId, ParseMode, parse};

const PROJECT: &str = r#"
nika: remote-mcp
connections:
  api:
    base_url: "https://mcp.example.com"
    credential: { source: env, key: API_TOKEN }
    mcp: { header: "Authorization", scheme: "Bearer" }
  rest:
    base_url: "https://mcp.example.com"
    credential: { source: env, key: API_TOKEN }
    http: { header: "X-Api-Token" }
  elsewhere:
    base_url: "https://api.example.org"
    credential: { source: env, key: API_TOKEN }
    mcp: { header: "Authorization" }
  accepts:
    base_url: "https://mcp.example.com"
    credential: { source: env, key: API_TOKEN }
    mcp: { header: "Authorization" }
    headers: { Accept: "text/plain" }
  mail:
    base_url: "https://mail.example.com"
    credential: { source: env, key: MAIL_TOKEN }
    mcp: { header: "Authorization", scheme: "Bearer" }
"#;

/// Two remote servers on one host, one bound to `api` and one bound to nothing, and a stdio one.
const REGISTRY: &str = r#"{"mcp_servers_format":1,"servers":{
    "search":{"url":"https://mcp.example.com/mcp","connection":"api"},
    "docs":{"url":"https://mcp.example.com/docs"},
    "spawned":{"command":"srv"}}}"#;

fn map_of(project: &str) -> ConnectionMap {
    let project = nika_vocab::project::parse(project).expect("the project parses");
    ConnectionMap::from_project("./nika.yaml", &project)
}

/// A reader serving `registry` and `lockfile`; every other path is absent.
fn reader<'a>(
    registry: &'a str,
    lockfile: &'a str,
) -> impl FnMut(&str) -> Result<String, String> + 'a {
    move |path: &str| match path {
        ".nika/mcp_servers.json" => Ok(registry.to_owned()),
        ".nika/mcp_pins.json" => Ok(lockfile.to_owned()),
        other => Err(format!("No such file or directory: {other}")),
    }
}

fn parsed(source: &str) -> nika_schema::raw::RawWorkflow {
    parse(source, FileId::new(0), ParseMode::Strict).expect("the workflow parses")
}

fn judged(source: &str, registry: &str, map: &ConnectionMap) -> CheckReport {
    check_composed_connected(&parsed(source), "wf.nika", &mut reader(registry, "{}"), map)
}

/// One task `t` that calls `tool`, with `http` as its `permits.net.http` entries.
fn calling(tool: &str, http: &str) -> String {
    format!(
        "nika: remote\npermits:\n  tools: [\"{tool}\"]\n  net: {{ http: [{http}] }}\ntasks:\n  t:\n    invoke: {{ tool: \"{tool}\" }}\n"
    )
}

/// The connection lane's findings as `(code, task, detail)`.
fn lane_findings(report: &CheckReport) -> Vec<(&str, &str, &str)> {
    (report.connections.connection_findings.iter())
        .map(|f| (f.code, f.task.as_deref().unwrap_or("-"), f.detail.as_str()))
        .collect()
}

/// The codes of the report's findings, sorted and once each.
fn codes(report: &CheckReport) -> Vec<String> {
    let mut codes: Vec<String> = (report.findings.iter())
        .filter_map(|f| f.code.clone())
        .collect();
    codes.sort();
    codes.dedup();
    codes
}

/// A call to a server bound to a connection the project declares is clean under an exact grant
/// of its host: the lane records the binding, with the server after the line, the server it
/// reaches with its endpoint, and the task on the private-read leg (no role was declared, and the
/// connection reads private data by default).
#[test]
fn a_bound_server_names_its_binding_and_arms_the_private_read_leg() {
    let report = judged(
        &calling("mcp:search/query", "\"mcp.example.com\""),
        REGISTRY,
        &map_of(PROJECT),
    );
    assert!(report.is_clean(), "{:#?}", report.findings);
    let lane = &report.connections;
    let lines: Vec<(&str, String)> = (lane.connection_bindings.iter())
        .map(|binding| (binding.task.as_str(), binding.line()))
        .collect();
    assert_eq!(
        lines,
        [(
            "t",
            "secret api (env API_TOKEN, ./nika.yaml) → https://mcp.example.com (Authorization) \
             · mcp:search"
                .to_owned()
        )]
    );
    assert_eq!(
        lane.connection_bindings[0].server.as_deref(),
        Some("search")
    );
    let reaches: Vec<(&str, &str, &str, Option<&str>, bool)> = (lane.mcp_reaches.iter())
        .map(|r| {
            (
                r.task.as_str(),
                r.server.as_str(),
                r.endpoint.as_str(),
                r.connection.as_deref(),
                r.roles_declared,
            )
        })
        .collect();
    assert_eq!(
        reaches,
        [(
            "t",
            "search",
            "https://mcp.example.com/mcp",
            Some("api"),
            false
        )]
    );
    assert_eq!(
        lane.connection_readers.iter().collect::<Vec<_>>(),
        ["t"],
        "no declared role: the connection's default arms leg ①"
    );
}

/// With a connection, `permits.net.http` needs an entry equal to the host. The bare `*` admits
/// the request but binds no credential (`NIKA-AUTH-012`); another host is refused on both counts,
/// as any remote host outside the boundary is (`NIKA-SEC-004`); another letter case of the host
/// is the same host. With no `permits:` block, `NIKA-AUTH-006` refuses first.
#[test]
fn a_bound_server_needs_an_exact_grant_of_its_host() {
    let refusal = "the connection `api` sends its credential to `mcp.example.com` with every \
                   request to MCP server `search`, and permits.net.http does not name that host";
    let star = judged(
        &calling("mcp:search/query", "\"*\""),
        REGISTRY,
        &map_of(PROJECT),
    );
    assert_eq!(lane_findings(&star), [("NIKA-AUTH-012", "t", refusal)]);
    assert_eq!(codes(&star), ["NIKA-AUTH-012"]);
    assert!(
        star.capability_escapes.is_empty(),
        "the bare `*` admits the host itself: {:?}",
        star.capability_escapes
    );
    let other = judged(
        &calling("mcp:search/query", "\"example.com\""),
        REGISTRY,
        &map_of(PROJECT),
    );
    assert_eq!(lane_findings(&other), [("NIKA-AUTH-012", "t", refusal)]);
    assert_eq!(codes(&other), ["NIKA-AUTH-012", "NIKA-SEC-004"]);
    let cased = judged(
        &calling("mcp:search/query", "\"MCP.Example.COM\""),
        REGISTRY,
        &map_of(PROJECT),
    );
    assert!(cased.is_clean(), "{:#?}", cased.findings);
    let bare = judged(
        "nika: remote\ntasks:\n  t:\n    invoke: { tool: \"mcp:search/query\" }\n",
        REGISTRY,
        &map_of(PROJECT),
    );
    let bare_codes = codes(&bare);
    assert!(
        bare_codes.contains(&"NIKA-AUTH-006".to_owned())
            && !bare_codes.contains(&"NIKA-AUTH-012".to_owned()),
        "{bare_codes:?}"
    );
}

/// A server bound to no connection is judged as before: the bare `*` admits its host, and the
/// lane records its reach with no binding and no private-read leg.
#[test]
fn a_server_bound_to_no_connection_keeps_the_bare_star() {
    let report = judged(
        &calling("mcp:docs/read", "\"*\""),
        REGISTRY,
        &map_of(PROJECT),
    );
    assert!(report.is_clean(), "{:#?}", report.findings);
    let lane = &report.connections;
    assert!(lane.connection_bindings.is_empty());
    assert!(lane.connection_readers.is_empty());
    let reaches: Vec<(&str, &str, Option<&str>)> = (lane.mcp_reaches.iter())
        .map(|r| {
            (
                r.server.as_str(),
                r.endpoint.as_str(),
                r.connection.as_deref(),
            )
        })
        .collect();
    assert_eq!(reaches, [("docs", "https://mcp.example.com/docs", None)]);
}

/// An entry whose connection cannot authenticate the server is `NIKA-MCP-007` at check, as the
/// run refuses it before any request, each refusal in its own words: a connection the project
/// does not declare, no `mcp` presentation, another origin, a header the MCP transport sets.
/// Nothing is bound.
#[test]
fn an_entry_its_connection_cannot_authenticate_is_mcp_007() {
    for (connection, detail) in [
        (
            "ghost",
            "MCP server `s` is bound to connection `ghost`, and ./nika.yaml does not declare it",
        ),
        (
            "rest",
            "MCP server `s`: connection `rest` declares no `mcp` presentation (`mcp: { header: \
             …, scheme: … }`), so it cannot authenticate an MCP server",
        ),
        (
            "elsewhere",
            "MCP server `s`: its origin https://mcp.example.com is not the origin \
             https://api.example.org of connection `elsewhere`",
        ),
        (
            "accepts",
            "MCP server `s`: connection `accepts` sets `Accept` in its `headers:`, a header the \
             MCP transport sets itself",
        ),
    ] {
        let registry = format!(
            r#"{{"mcp_servers_format":1,"servers":{{"s":{{"url":"https://mcp.example.com/mcp","connection":"{connection}"}}}}}}"#
        );
        let report = judged(
            &calling("mcp:s/query", "\"mcp.example.com\""),
            &registry,
            &map_of(PROJECT),
        );
        assert_eq!(
            lane_findings(&report),
            [("NIKA-MCP-007", "t", detail)],
            "{connection}"
        );
        assert_eq!(codes(&report), ["NIKA-MCP-007"], "{connection}");
        assert!(
            report.connections.connection_bindings.is_empty(),
            "{connection}"
        );
    }
}

/// A bound entry is judged by the URL rules too, as the run judges it before any request: a
/// `url` with userinfo and a query is `NIKA-MCP-007` at check, and nothing the check says quotes
/// the URL as written.
#[test]
fn a_bound_entry_breaking_the_url_rules_is_mcp_007() {
    let registry = r#"{"mcp_servers_format":1,"servers":{
        "s":{"url":"https://user:hunter2@mcp.example.com/mcp?key=hunter2","connection":"api"}}}"#;
    let report = judged(
        &calling("mcp:s/query", "\"mcp.example.com\""),
        registry,
        &map_of(PROJECT),
    );
    assert_eq!(
        lane_findings(&report),
        [(
            "NIKA-MCP-007",
            "t",
            "MCP server `s`: its `url` carries userinfo: a credential reaches a server only \
             through a connection"
        )]
    );
    assert!(report.connections.connection_bindings.is_empty());
    assert!(
        !format!("{:?}", report.connections).contains("hunter2"),
        "{:?}",
        report.connections
    );
}

/// The URL rules judge every remote entry, bound to a connection or not, as the run does before
/// any request (`NIKA-MCP-007`): a bound entry whose `url` does not parse, and an unbound entry
/// whose `url` carries userinfo or a query, are refused at check, and the `url` is never echoed.
#[test]
fn every_remote_entry_breaking_the_url_rules_is_mcp_007() {
    let refused = |entry: &str| {
        let registry = format!(r#"{{"mcp_servers_format":1,"servers":{{"s":{entry}}}}}"#);
        let report = judged(
            &calling("mcp:s/query", "\"mcp.example.com\""),
            &registry,
            &map_of(PROJECT),
        );
        assert!(report.connections.connection_bindings.is_empty());
        assert!(
            !format!("{:?}", report.connections).contains("hunter2"),
            "{:?}",
            report.connections
        );
        (lane_findings(&report).into_iter())
            .map(|(code, task, detail)| (code.to_owned(), task.to_owned(), detail.to_owned()))
            .collect::<Vec<_>>()
    };
    let refusal = |why: &str| {
        vec![(
            "NIKA-MCP-007".to_owned(),
            "t".to_owned(),
            format!("MCP server `s`: its `url` {why}"),
        )]
    };
    assert_eq!(
        refused(r#"{"url":"mcp.example.com/hunter2","connection":"api"}"#),
        refusal("is not an absolute URL")
    );
    assert_eq!(
        refused(r#"{"url":"https://user:hunter2@mcp.example.com/mcp"}"#),
        refusal("carries userinfo: a credential reaches a server only through a connection")
    );
    assert_eq!(
        refused(r#"{"url":"https://mcp.example.com/mcp?key=hunter2"}"#),
        refusal("carries a query: a credential reaches a server only through a connection")
    );
}

/// A surface that reads no project file binds no connection, so a bound server is refused with
/// the surface's own reason; a refused project file refuses it as that file's code.
#[test]
fn a_bound_server_without_a_readable_project_file_is_refused() {
    let source = calling("mcp:search/query", "\"mcp.example.com\"");
    let unread = check_composed(&parsed(&source), "wf.nika", &mut reader(REGISTRY, "{}"));
    assert_eq!(
        lane_findings(&unread),
        [(
            "NIKA-MCP-007",
            "t",
            "MCP server `search` is bound to connection `api` — this surface does not read the \
             project file, so it binds no connection"
        )]
    );
    let refused = judged(
        &source,
        REGISTRY,
        &ConnectionMap::refused("./nika.yaml", "line 3: unknown key `links`"),
    );
    assert_eq!(
        lane_findings(&refused),
        [(
            "NIKA-PARSE-029",
            "t",
            "MCP server `search` is bound to connection `api`, and the project file ./nika.yaml \
             is refused: line 3: unknown key `links`"
        )]
    );
}

/// A refused `url` does not hide the refusal of the connection the entry names: the two are
/// independent, so a bound entry whose `url` and project file are both refused gets both
/// findings, and so does one bound to a connection the project does not declare. Nothing binds.
#[test]
fn a_refused_url_does_not_hide_the_connections_refusal() {
    let source = calling("mcp:s/query", "\"mcp.example.com\"");
    let registry = |connection: &str| {
        format!(
            r#"{{"mcp_servers_format":1,"servers":{{"s":{{"url":"https://mcp.example.com/mcp?key=k","connection":"{connection}"}}}}}}"#
        )
    };
    let url = (
        "NIKA-MCP-007",
        "t",
        "MCP server `s`: its `url` carries a query: a credential reaches a server only through a \
         connection",
    );
    let refused = judged(
        &source,
        &registry("api"),
        &ConnectionMap::refused("./nika.yaml", "line 3: unknown key `links`"),
    );
    assert_eq!(
        lane_findings(&refused),
        [
            url,
            (
                "NIKA-PARSE-029",
                "t",
                "MCP server `s` is bound to connection `api`, and the project file ./nika.yaml is \
                 refused: line 3: unknown key `links`"
            )
        ]
    );
    assert!(refused.connections.connection_bindings.is_empty());
    let undeclared = judged(&source, &registry("ghost"), &map_of(PROJECT));
    assert_eq!(
        lane_findings(&undeclared),
        [
            url,
            (
                "NIKA-MCP-007",
                "t",
                "MCP server `s` is bound to connection `ghost`, and ./nika.yaml does not declare it"
            )
        ]
    );
    assert!(undeclared.connections.connection_bindings.is_empty());
}

/// Leg ① of a tool on a server bound to a connection: with no declared role, the connection's
/// `reads_private` decides (default `true`), so an inbox read through it and sent out through a
/// remote relay is refused (`NIKA-SEC-009`). `reads_private: false` clears it, and so does a
/// declared role, the empty list included: the operator reviewed that tool.
#[test]
fn leg_one_follows_the_connection_until_a_role_is_declared() {
    let mail = r#"nika: mail-digest
model: mock/echo
permits:
  tools: ["mcp:mail/read_inbox", "mcp:relay/send"]
  net: { http: ["mail.example.com", "relay.example.com"] }
tasks:
  inbox:
    invoke:
      tool: "mcp:mail/read_inbox"
      args: {}
  send:
    with:
      mail: ${{ tasks.inbox.output }}
    invoke:
      tool: "mcp:relay/send"
      args:
        body: "${{ with.mail }}"
"#;
    let registry = r#"{"mcp_servers_format":1,"servers":{
        "mail":{"url":"https://mail.example.com/mcp","connection":"mail"},
        "relay":{"url":"https://relay.example.com/mcp"}}}"#;
    let lockfile = |inbox: &str| {
        format!(
            r#"{{"mcp_pins_format":1,"servers":{{
            "mail":{{"pinned_at":"t","tools":{{"read_inbox":{{"pin":"blake3:00","description":"","inputSchema":{{}}{inbox}}}}}}},
            "relay":{{"pinned_at":"t","tools":{{"send":{{"pin":"blake3:01","description":"","inputSchema":{{}},"roles":[]}}}}}}}}}}"#
        )
    };
    let refused_sinks = |project: &str, lockfile: &str| {
        let report = check_composed_connected(
            &parsed(mail),
            "mail.nika",
            &mut reader(registry, lockfile),
            &map_of(project),
        );
        let sinks: Vec<String> = (report.findings.iter())
            .filter(|f| f.code.as_deref() == Some("NIKA-SEC-009"))
            .filter_map(|f| f.task.clone())
            .collect();
        (sinks, report.connections.connection_readers)
    };
    let (sinks, readers) = refused_sinks(PROJECT, &lockfile(""));
    assert_eq!(sinks, ["send"], "the connection's default arms leg ①");
    assert_eq!(readers.into_iter().collect::<Vec<_>>(), ["inbox"]);
    let public = PROJECT.replace(
        "    credential: { source: env, key: MAIL_TOKEN }\n",
        "    credential: { source: env, key: MAIL_TOKEN }\n    reads_private: false\n",
    );
    let (sinks, readers) = refused_sinks(&public, &lockfile(""));
    assert!(
        sinks.is_empty() && readers.is_empty(),
        "{sinks:?} {readers:?}"
    );
    let (sinks, readers) = refused_sinks(PROJECT, &lockfile(r#","roles":[]"#));
    assert!(
        sinks.is_empty() && readers.is_empty(),
        "a declared empty role wins: {sinks:?} {readers:?}"
    );
    let (sinks, readers) = refused_sinks(PROJECT, &lockfile(r#","roles":["private-read"]"#));
    assert_eq!(sinks, ["send"], "a declared private read arms it itself");
    assert!(readers.is_empty(), "{readers:?}");
}

/// An `agent:` whose whitelist reaches a bound server counts on the private-read leg until every
/// approved tool it admits there declares a role.
#[test]
fn an_agent_reads_private_until_every_tool_it_admits_declares_a_role() {
    let source = "nika: agent\nmodel: mock/echo\npermits:\n  tools: [\"mcp:search/*\"]\n  net: { http: [\"mcp.example.com\"] }\ntasks:\n  a:\n    agent:\n      prompt: \"look it up\"\n      tools: [\"mcp:search/*\"]\n";
    let lockfile = |fetch: &str| {
        format!(
            r#"{{"mcp_pins_format":1,"servers":{{"search":{{"pinned_at":"t","tools":{{
            "query":{{"pin":"blake3:00","description":"","inputSchema":{{}},"roles":[]}},
            "fetch":{{"pin":"blake3:01","description":"","inputSchema":{{}}{fetch}}}}}}}}}}}"#
        )
    };
    let readers = |lockfile: &str| {
        let report = check_composed_connected(
            &parsed(source),
            "agent.nika",
            &mut reader(REGISTRY, lockfile),
            &map_of(PROJECT),
        );
        let reach: Vec<(String, bool)> = (report.connections.mcp_reaches.iter())
            .map(|r| (r.task.clone(), r.roles_declared))
            .collect();
        (reach, report.connections.connection_readers)
    };
    let (reach, undeclared) = readers(&lockfile(""));
    assert_eq!(reach, [("a".to_owned(), false)]);
    assert_eq!(undeclared.into_iter().collect::<Vec<_>>(), ["a"]);
    let (reach, declared) = readers(&lockfile(r#","roles":["egress"]"#));
    assert_eq!(reach, [("a".to_owned(), true)]);
    assert!(declared.is_empty(), "{declared:?}");
}

/// ADR-157 §11 stops counting a remote server: no local jail binds the project folder where a
/// file credential sits. A stdio server still counts, so does a glob in the server part, which
/// may reach a stdio server, and so does every server when the registry cannot be read.
#[test]
fn the_file_credential_rule_counts_only_what_may_be_a_stdio_server() {
    let project = "nika: p\nconnections:\n  files:\n    base_url: \"https://files.example.com\"\n    credential: { source: file, path: \"keys/api\" }\n    http: { header: \"X-T\" }\n";
    let beside = |source: &str, registry: &str| -> Vec<String> {
        let report = check_composed_connected(
            &parsed(source),
            "wf.nika",
            &mut reader(registry, "{}"),
            &map_of(project),
        );
        (report.connections.connection_findings.iter())
            .filter(|f| f.code == "NIKA-AUTH-012")
            .map(|f| f.detail.clone())
            .collect()
    };
    let detail = |server: &str| {
        format!(
            "the task `t` starts the MCP server `{server}`, whose jail binds the whole project \
             folder, and the connection `files` reads its credential from a file there (file \
             keys/api)"
        )
    };
    let remote = calling("mcp:docs/read", "\"mcp.example.com\"");
    assert_eq!(beside(&remote, REGISTRY), Vec::<String>::new());
    assert_eq!(
        beside(
            &calling("mcp:spawned/echo", "\"mcp.example.com\""),
            REGISTRY
        ),
        [detail("spawned")]
    );
    assert_eq!(
        beside(&remote, "not json"),
        [detail("docs")],
        "an unreadable registry names no remote server"
    );
    // The registry is read as the run's loader reads it: an entry that declares both transports
    // is no remote server, and an entry the loader refuses (here a server id it does not admit)
    // makes it refuse the whole registry, so every server counts.
    let both = r#"{"mcp_servers_format":1,"servers":{
        "docs":{"url":"https://mcp.example.com/docs","command":"srv"}}}"#;
    assert_eq!(beside(&remote, both), [detail("docs")]);
    let refused_id = r#"{"mcp_servers_format":1,"servers":{
        "docs":{"url":"https://mcp.example.com/docs"},
        "Docs":{"url":"https://mcp.example.com/docs"}}}"#;
    assert_eq!(beside(&remote, refused_id), [detail("docs")]);
    let globbed = "nika: g\nmodel: mock/echo\npermits:\n  tools: [\"mcp:docs/read\"]\n  net: { http: [\"mcp.example.com\"] }\ntasks:\n  t:\n    agent:\n      prompt: \"go\"\n      tools: [\"mcp:*\"]\n";
    assert_eq!(beside(globbed, REGISTRY), [detail("*")]);
}

/// The `mcp-roles` hint says how the TRIFECTA row reads an approved tool with no declared role
/// on a server bound to a connection: by the connection's default, and as egress.
#[test]
fn the_roles_hint_names_the_connection_default_for_a_bound_server() {
    let pins = r#"{"mcp_pins_format":1,"servers":{"search":{"pinned_at":"t","tools":{
        "query":{"pin":"blake3:00","description":"","inputSchema":{}}}}}}"#;
    let report = check_composed_connected(
        &parsed(&calling("mcp:search/query", "\"mcp.example.com\"")),
        "wf.nika",
        &mut reader(REGISTRY, pins),
        &map_of(PROJECT),
    );
    let advice: Vec<&str> = (report.hints.iter())
        .filter(|hint| hint.kind == "mcp-roles")
        .map(|hint| hint.advice.as_str())
        .collect();
    assert_eq!(advice.len(), 1, "{advice:?}");
    assert!(
        advice[0].starts_with(
            "`mcp:search/query` is approved with no declared role, so the TRIFECTA row reads it \
             as connection `api` says (a private read unless it declares `reads_private: \
             false`) and as egress (a remote tool)"
        ),
        "{}",
        advice[0]
    );
}

/// On a remote server bound to no connection, the same hint says the TRIFECTA row reads an
/// approved tool with no declared role as egress all the same, and judges no private read.
#[test]
fn the_roles_hint_names_egress_for_an_unbound_remote_server() {
    let pins = r#"{"mcp_pins_format":1,"servers":{"docs":{"pinned_at":"t","tools":{
        "read":{"pin":"blake3:00","description":"","inputSchema":{}}}}}}"#;
    let report = check_composed_connected(
        &parsed(&calling("mcp:docs/read", "\"mcp.example.com\"")),
        "wf.nika",
        &mut reader(REGISTRY, pins),
        &map_of(PROJECT),
    );
    let advice: Vec<&str> = (report.hints.iter())
        .filter(|hint| hint.kind == "mcp-roles")
        .map(|hint| hint.advice.as_str())
        .collect();
    assert_eq!(advice.len(), 1, "{advice:?}");
    assert!(
        advice[0].starts_with(
            "`mcp:docs/read` is approved with no declared role, so the TRIFECTA row reads it as \
             egress (a remote tool), and does not judge what it reads (a tool's effects are \
             server-side, outside `permits:`) · declare it once"
        ),
        "{}",
        advice[0]
    );
}

/// A server part that holds a glob counts beside a file credential, whatever servers it may
/// match: here every server it could reach is remote, and a server whose name is the glob itself
/// is no server the registry admits.
#[test]
fn a_glob_server_part_counts_beside_a_file_credential() {
    let project = "nika: p\nconnections:\n  files:\n    base_url: \"https://files.example.com\"\n    credential: { source: file, path: \"keys/api\" }\n    http: { header: \"X-T\" }\n";
    let agent = "nika: g\nmodel: mock/echo\npermits:\n  tools: [\"mcp:docs/read\"]\n  net: { http: [\"mcp.example.com\"] }\ntasks:\n  t:\n    agent:\n      prompt: \"go\"\n      tools: [\"mcp:doc*/read\"]\n";
    for registry in [
        REGISTRY,
        r#"{"mcp_servers_format":1,"servers":{"doc*":{"url":"https://mcp.example.com/docs"}}}"#,
    ] {
        let report = check_composed_connected(
            &parsed(agent),
            "wf.nika",
            &mut reader(registry, "{}"),
            &map_of(project),
        );
        let refused: Vec<&str> = (report.connections.connection_findings.iter())
            .filter(|f| f.code == "NIKA-AUTH-012")
            .map(|f| f.detail.as_str())
            .collect();
        assert_eq!(refused.len(), 1, "{registry}: {refused:?}");
        assert!(
            refused[0].starts_with("the task `t` starts the MCP server `doc*`"),
            "{registry}: {}",
            refused[0]
        );
    }
}

/// A child workflow binds no connection yet: one that reaches a remote MCP server bound to a
/// connection is refused at check (`NIKA-AUTH-012`), as a child's connection fetch is; a child
/// that reaches a server bound to none is not.
#[test]
fn a_child_reaching_a_bound_server_is_refused() {
    let parent = "nika: parent\npermits:\n  tools: [\"mcp:search/query\", \"mcp:docs/read\"]\n  net: { http: [\"mcp.example.com\"] }\ntasks:\n  call:\n    invoke: { workflow: \"./child.nika\" }\n";
    let child = |tool: &str| {
        format!(
            "nika: child\npermits:\n  tools: [\"{tool}\"]\n  net: {{ http: [\"mcp.example.com\"] }}\ntasks:\n  t:\n    invoke: {{ tool: \"{tool}\" }}\n"
        )
    };
    let judged_child = |tool: &str| {
        let text = child(tool);
        check_composed_connected(
            &parsed(parent),
            "parent.nika",
            &mut |path: &str| {
                if path.ends_with("child.nika") {
                    Ok(text.clone())
                } else if path == ".nika/mcp_servers.json" {
                    Ok(REGISTRY.to_owned())
                } else {
                    Err(format!("absent: {path}"))
                }
            },
            &map_of(PROJECT),
        )
    };
    let bound = judged_child("mcp:search/query");
    let refused: Vec<&str> = (bound.connections.connection_findings.iter())
        .filter(|f| f.code == "NIKA-AUTH-012")
        .map(|f| f.detail.as_str())
        .collect();
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert!(
        refused[0].contains(
            "reaches MCP server `search`, which is bound to connection `api`, and a child binds \
             no connection: only the root workflow does"
        ),
        "{}",
        refused[0]
    );
    let anonymous = judged_child("mcp:docs/read");
    assert!(
        !(anonymous.connections.connection_findings.iter())
            .any(|f| f.detail.contains("a child binds no connection")),
        "{:?}",
        anonymous.connections.connection_findings
    );
}

/// The MCP registry and pins decide how the check reads a remote server beside the project's
/// connections: a `permits.fs.write` grant that covers them is refused (`NIKA-AUTH-012`), as
/// one over the project file is, since a run that rewrote them could unbind a server from its
/// connection or declare its tools inert and disarm the private-read leg.
#[test]
fn a_write_grant_over_the_mcp_state_files_is_refused() {
    let source = "nika: w\npermits:\n  fs: { write: [\".nika/**\"] }\n  tools: [\"nika:write\"]\ntasks:\n  t:\n    invoke: { tool: \"nika:write\", args: { path: \".nika/notes.txt\", content: \"x\" } }\n";
    let report = judged(source, "{}", &map_of(PROJECT));
    let refused: Vec<&str> = (report.connections.connection_findings.iter())
        .filter(|f| f.code == "NIKA-AUTH-012")
        .map(|f| f.detail.as_str())
        .collect();
    for state in [".nika/mcp_servers.json", ".nika/mcp_pins.json"] {
        assert!(
            refused.iter().any(|detail| detail.starts_with(&format!(
                "permits.fs.write covers `{state}`, which decides how the check reads the \
                 project's MCP servers"
            ))),
            "{state}: {refused:?}"
        );
    }
}

/// A child judged alone, under the child map it runs with, refuses its call to a server bound to
/// a connection with the binding's own code (`NIKA-AUTH-012`), naming the server and the
/// connection, whatever its permits.
#[test]
fn a_child_judged_alone_refuses_its_bound_server_with_auth_012() {
    let report = judged(
        &calling("mcp:search/query", "\"mcp.example.com\""),
        REGISTRY,
        &ConnectionMap::for_child(),
    );
    assert_eq!(
        lane_findings(&report),
        [(
            "NIKA-AUTH-012",
            "t",
            "MCP server `search` is bound to connection `api` — a child binds no connection: only \
             the root workflow does"
        )]
    );
}
