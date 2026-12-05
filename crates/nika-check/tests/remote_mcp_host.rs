// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(
    clippy::expect_used,
    reason = "fixture construction and required findings are test assertions"
)]

//! A remote MCP server's host (ADR-158 §6): every `mcp:` call that reaches a
//! server the registry names by a `url` is a `permits.net.http` effect on
//! that host, judged at check as a literal fetch to it is — `NIKA-SEC-004`
//! outside the declared boundary, `NIKA-AUTH-006` with no `permits:` block,
//! `NIKA-SEC-005` on the SSRF floor. `--infer-permits` grants the host, and
//! the trifecta counts a remote tool as egress whatever role was declared
//! for it.
//!
//! Every source comes from the injected reader of the public composed-check
//! door: no filesystem, no network, no MCP server.

use nika_check::mcp_roles::McpToolRoles;
use nika_check::{
    CapabilityEscape, CheckReport, ConnectionMap, check_composed, check_composed_connected,
    infer_permits_with,
};
use nika_schema::{ParseMode, parse, source::FileId};

/// Three servers: two remote (a domain, a loopback port), one stdio.
const REGISTRY: &str = r#"{"mcp_servers_format":1,"servers":{
    "hosted":{"url":"https://mcp.example.com/mcp"},
    "local":{"url":"http://127.0.0.1:8931/mcp"},
    "spawned":{"command":"srv"}}}"#;

/// One remote call and one stdio call, under a boundary that names another
/// host.
const SEARCH: &str = r#"nika: remote-search
permits:
  tools: ["mcp:hosted/search", "mcp:spawned/echo"]
  net: { http: ["api.other.com"] }
tasks:
  search:
    invoke: { tool: "mcp:hosted/search", args: { q: "nika" } }
  echo:
    invoke: { tool: "mcp:spawned/echo", args: {} }
"#;

fn parsed(source: &str) -> nika_schema::raw::RawWorkflow {
    parse(source, FileId::new(0), ParseMode::Strict).expect("the fixture parses")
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

fn composed(source: &str) -> CheckReport {
    check_composed(&parsed(source), "wf.nika", &mut reader(REGISTRY, "{}"))
}

/// The escapes a remote MCP server's host raised.
fn remote_escapes(report: &CheckReport) -> Vec<&CapabilityEscape> {
    (report.capability_escapes.iter())
        .filter(|escape| escape.detail.contains("remote MCP server"))
        .collect()
}

fn coded<'r>(report: &'r CheckReport, code: &str) -> Vec<&'r str> {
    (report.findings.iter())
        .filter(|f| f.code.as_deref() == Some(code))
        .filter_map(|f| f.task.as_deref())
        .collect()
}

/// The remote host outside the declared boundary is NIKA-SEC-004 on the
/// task that calls it, with the grant as its repair; a stdio server adds
/// nothing. Inside the boundary, by name, by a glob or by the bare `*` (an
/// anonymous server is judged as a fetch), nothing escapes.
#[test]
fn a_remote_servers_host_outside_the_boundary_is_sec_004_at_check() {
    let report = composed(SEARCH);
    let escapes = remote_escapes(&report);
    assert_eq!(escapes.len(), 1, "{escapes:#?}");
    let escape = escapes[0];
    assert_eq!(escape.task, "search");
    assert_eq!(escape.category, "net");
    assert!(!escape.floor && !escape.undeclared, "{escape:#?}");
    assert_eq!(
        escape.fix.as_deref(),
        Some(r#"add "mcp.example.com" to permits.net.http"#)
    );
    assert_eq!(coded(&report, "NIKA-SEC-004"), ["search"]);
    assert!(!report.is_clean());
    for grant in ["mcp.example.com", "*.example.com", "*"] {
        let granted = composed(&SEARCH.replace("api.other.com", grant));
        assert!(
            remote_escapes(&granted).is_empty(),
            "{grant}: {:#?}",
            granted.capability_escapes
        );
    }
}

/// With no `permits:` block the host is judged against the zero boundary:
/// the escape says so (NIKA-AUTH-006) and names the grant.
#[test]
fn with_no_permits_block_the_host_is_judged_against_the_zero_boundary() {
    let report =
        composed("nika: bare\ntasks:\n  search:\n    invoke: { tool: \"mcp:hosted/search\" }\n");
    let escapes = remote_escapes(&report);
    assert_eq!(escapes.len(), 1, "{escapes:#?}");
    assert!(escapes[0].undeclared && !escapes[0].floor);
    assert_eq!(
        escapes[0].fix.as_deref(),
        Some(r#"add "mcp.example.com" to permits.net.http"#)
    );
}

/// A server on a loopback port is refused by the SSRF floor (NIKA-SEC-005)
/// until its exact host is declared: the bare `*` does not declassify it.
#[test]
fn a_loopback_server_is_refused_by_the_floor_until_its_exact_host_is_declared() {
    let local = |grant: &str| {
        format!(
            "nika: local\npermits:\n  tools: [\"mcp:local/search\"]\n  net: {{ http: [\"{grant}\"] }}\ntasks:\n  search:\n    invoke: {{ tool: \"mcp:local/search\" }}\n"
        )
    };
    let wildcard = composed(&local("*"));
    let escapes = remote_escapes(&wildcard);
    assert_eq!(escapes.len(), 1, "{escapes:#?}");
    assert!(escapes[0].floor);
    assert_eq!(
        escapes[0].fix.as_deref(),
        Some(r#"add "127.0.0.1" to permits.net.http"#)
    );
    assert_eq!(coded(&wildcard, "NIKA-SEC-005"), ["search"]);
    let exact = composed(&local("127.0.0.1"));
    assert!(
        remote_escapes(&exact).is_empty(),
        "{:#?}",
        exact.capability_escapes
    );
}

/// An `agent:` whose whitelist may admit a remote server's tools needs that
/// server's host too.
#[test]
fn an_agent_whose_whitelist_may_reach_a_remote_server_needs_its_host() {
    let report = composed(
        "nika: look\nmodel: mock/echo\npermits:\n  tools: [\"mcp:hosted/*\"]\n  net: { http: [\"api.other.com\"] }\ntasks:\n  look:\n    agent: { prompt: \"find it\", tools: [\"mcp:hosted/*\"] }\n",
    );
    let escapes = remote_escapes(&report);
    assert_eq!(escapes.len(), 1, "{escapes:#?}");
    assert_eq!(escapes[0].task, "look");
    assert!(escapes[0].detail.contains("`mcp:hosted/*`"), "{escapes:#?}");
}

/// `nika check --infer-permits` grants the host of each remote server the
/// body calls; the registry is what names it.
#[test]
fn infer_permits_grants_the_host_of_each_remote_server_called() {
    let wf = parsed(SEARCH);
    let block = infer_permits_with(&wf, &mut reader(REGISTRY, "{}")).to_yaml();
    assert!(block.contains("mcp.example.com"), "{block}");
    assert!(
        !block.contains("api.other.com"),
        "only what the body reaches: {block}"
    );
    let pure = nika_check::infer_permits(&wf).to_yaml();
    assert!(!pure.contains("mcp.example.com"), "{pure}");
}

/// A private read through a stdio tool, a send through another tool, and no
/// `permits.net.http`, so no grant arms the egress leg. The send is declared
/// inert at approve: on a stdio server the trifecta stays incomplete and the
/// file passes; on a remote server the send leaves the machine whatever was
/// declared, and the file is refused (NIKA-SEC-009).
#[test]
fn a_remote_tool_is_egress_whatever_its_declared_role() {
    let mail = r#"nika: mail-digest
model: mock/echo
permits:
  tools: ["mcp:mail/read_inbox", "mcp:relay/send"]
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
    let lockfile = r#"{"mcp_pins_format":1,"servers":{
        "mail":{"pinned_at":"t","tools":{"read_inbox":{"pin":"blake3:00","description":"","inputSchema":{},"roles":["private-read"]}}},
        "relay":{"pinned_at":"t","tools":{"send":{"pin":"blake3:01","description":"","inputSchema":{},"roles":[]}}}}}"#;
    let relay = |entry: &str| {
        format!(
            r#"{{"mcp_servers_format":1,"servers":{{"mail":{{"command":"mail-srv"}},"relay":{entry}}}}}"#
        )
    };
    let spawned = relay(r#"{"command":"relay-srv"}"#);
    let report = check_composed(&parsed(mail), "mail.nika", &mut reader(&spawned, lockfile));
    assert_eq!(
        report.mcp_tool_roles.get("mcp:relay/send"),
        Some(&McpToolRoles::default()),
        "declared inert"
    );
    assert!(
        coded(&report, "NIKA-SEC-009").is_empty(),
        "{:#?}",
        report.findings
    );
    let remote = relay(r#"{"url":"https://relay.example.com/mcp"}"#);
    let report = check_composed(&parsed(mail), "mail.nika", &mut reader(&remote, lockfile));
    assert_eq!(
        report.mcp_tool_roles.get("mcp:relay/send"),
        Some(&McpToolRoles::new(false, true)),
        "a remote tool sends its arguments off the machine"
    );
    assert_eq!(
        coded(&report, "NIKA-SEC-009"),
        ["send"],
        "{:#?}",
        report.findings
    );
}

/// `--infer-permits` never grants a loopback server: lifting the SSRF floor
/// for that host is the owner's act. The block leaves it out, its net face is
/// partial, and a note says so.
#[test]
fn infer_permits_never_grants_a_loopback_server_and_says_why() {
    let wf = parsed("nika: local\ntasks:\n  search:\n    invoke: { tool: \"mcp:local/search\" }\n");
    let inferred = infer_permits_with(&wf, &mut reader(REGISTRY, "{}"));
    assert!(inferred.permits.net.is_none(), "{}", inferred.to_yaml());
    assert!(inferred.partial.net, "the net face is incomplete");
    assert!(
        (inferred.notes.iter())
            .any(|note| note.contains("`127.0.0.1`") && note.contains("never inferred")),
        "{:?}",
        inferred.notes
    );
}

/// A server bound to a connection is judged as any remote server, its
/// connection besides, and the check says, as advice, that a run refuses it
/// until its credential is sent; an anonymous server gets no such word.
#[test]
fn a_connection_bound_server_is_judged_and_a_hint_says_a_run_refuses_it() {
    let registry = r#"{"mcp_servers_format":1,"servers":{
        "bound":{"url":"https://mcp.example.com/mcp","connection":"api"}}}"#;
    let source = "nika: bound\npermits:\n  tools: [\"mcp:bound/search\"]\n  net: { http: [\"mcp.example.com\"] }\ntasks:\n  search:\n    invoke: { tool: \"mcp:bound/search\" }\n";
    let project = nika_vocab::project::parse(
        "nika: p\nconnections:\n  api:\n    base_url: \"https://mcp.example.com\"\n    credential: { source: env, key: API_TOKEN }\n    mcp: { header: Authorization, scheme: Bearer }\n",
    )
    .expect("the project parses");
    let report = check_composed_connected(
        &parsed(source),
        "wf.nika",
        &mut reader(registry, "{}"),
        &ConnectionMap::from_project("./nika.yaml", &project),
    );
    assert!(report.is_clean(), "{:#?}", report.findings);
    assert_eq!(report.connections.connection_bindings.len(), 1);
    let hints: Vec<_> = (report.hints.iter())
        .filter(|hint| hint.kind == "mcp-connection")
        .collect();
    assert_eq!(hints.len(), 1, "{hints:?}");
    assert_eq!(hints[0].task, "search");
    assert!(
        hints[0].advice.contains("connection `api`") && hints[0].advice.contains("NIKA-MCP-001"),
        "{}",
        hints[0].advice
    );
    let anonymous = composed(&SEARCH.replace("api.other.com", "mcp.example.com"));
    assert!(
        !anonymous
            .hints
            .iter()
            .any(|hint| hint.kind == "mcp-connection"),
        "{:?}",
        anonymous.hints
    );
    let unbound =
        composed("nika: bare\ntasks:\n  search:\n    invoke: { tool: \"mcp:hosted/search\" }\n");
    assert!(
        !unbound
            .hints
            .iter()
            .any(|hint| hint.kind == "mcp-connection")
    );
}
