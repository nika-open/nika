// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A server's `catalog` binding is not pinned: the approval of its whole
//! registry entry holds it (ADR-159 · [`crate::approvals`]).

use super::*;
use crate::approvals::ApprovalRecorder;
use crate::client::{ServerRegistry, load_server_configs};

/// Write the registry of two stdio servers: `alpha`, whose entry is
/// `alpha`, and `beta`.
fn write_registry(dir: &Path, alpha: &str) {
    std::fs::write(
        dir.join(SERVERS_PATH),
        format!(
            r#"{{"mcp_servers_format": 1, "servers": {{
                "alpha": {alpha},
                "beta": {{"command": "beta-srv"}}
            }}}}"#
        ),
    )
    .unwrap();
}

/// Record the approval of `server` for the registry as it now is.
fn record(dir: &Path, home: &GuardHome, server: &str, now: u64) {
    let registry = ServerRegistry::read(dir).unwrap();
    let recorder = ApprovalRecorder::open(dir, home, &registry).unwrap();
    recorder.record(server, now).unwrap();
}

/// Binding a server to a catalog entry changes its registry entry and nothing
/// it is pinned by: the pins file keeps its bytes and the server its
/// identity, so a plane on the pins alone still runs it. A plane given the
/// operator's home refuses that server alone (`NIKA-MCP-006`, no spawn), and
/// runs the other one; once its entry is approved again, it runs. Its
/// refusal says the call never left, so its reading counts nothing.
#[test]
fn a_changed_binding_refuses_that_server_alone_until_approved_again() {
    let dir = project("binding");
    write_registry(&dir, r#"{"command": "alpha-srv"}"#);
    let script = Script::serving(tools());
    for config in load_server_configs(&dir).unwrap() {
        approve_server(&config, &script, &dir, 1_700_000_000).unwrap();
    }
    std::fs::create_dir_all(dir.join("home")).unwrap();
    let home = GuardHome::at(&dir.join("home")).expect("an absolute home");
    record(&dir, &home, "alpha", 1);
    record(&dir, &home, "beta", 1);
    let guarded = || {
        McpToolPlane::with_connector(&dir, Box::new(script.clone()))
            .with_guard_home(Some(home.clone()))
    };
    let runs = |plane: &McpToolPlane, server: &str| {
        let out = plane
            .call(&call(&format!("mcp:{server}/ping"), json!({})))
            .unwrap();
        assert!(!out.is_error, "{server}: {}", out.content);
    };
    let before = guarded();
    runs(&before, "alpha");
    runs(&before, "beta");
    assert_eq!(script.connects(), 2);
    let pins = std::fs::read(dir.join(PINS_PATH)).unwrap();

    write_registry(
        &dir,
        r#"{"command": "alpha-srv", "catalog": "vendor-search"}"#,
    );
    let alpha = McpServerConfig::stdio("alpha", "alpha-srv", Vec::new());
    let loaded = load_server_configs(&dir).unwrap();
    assert_eq!(
        loaded.first(),
        Some(&alpha.clone().with_catalog("vendor-search"))
    );
    assert_eq!(
        loaded.first().map(McpServerConfig::identity),
        Some(alpha.identity()),
        "the binding is not identity"
    );
    assert_eq!(std::fs::read(dir.join(PINS_PATH)).unwrap(), pins);

    let after = guarded();
    let out = after.call(&call("mcp:alpha/ping", json!({}))).unwrap();
    assert!(out.is_error, "{}", out.content);
    let code = out.error_meta.as_ref().and_then(|m| m.spec_code.as_deref());
    assert_eq!(code, Some("NIKA-MCP-006"));
    assert_eq!(
        out.error_meta.as_ref().map(|m| m.not_sent),
        Some(true),
        "refused before its request: the call never left"
    );
    assert_eq!(
        out.content,
        "[NIKA-MCP-006] MCP server `alpha` is not approved for this project as its files are \
         now (its entry in `.nika/mcp_servers.json` changed since it was approved), so `ping` \
         cannot run\n  review the server and approve it again: nika mcp approve alpha"
    );
    let offered: Vec<String> = after.tool_defs().into_iter().map(|d| d.name).collect();
    assert_eq!(offered, ["mcp:beta/ping"], "alpha is not offered");
    assert_eq!(script.connects(), 2, "no spawn for the refused server");
    runs(&after, "beta");
    assert_eq!(script.connects(), 3, "the other server runs");

    let pins_alone = McpToolPlane::with_connector(&dir, Box::new(script.clone()));
    runs(&pins_alone, "alpha");
    assert_eq!(script.connects(), 4, "its pins still verify");

    record(&dir, &home, "alpha", 2);
    runs(&guarded(), "alpha");
    assert_eq!(script.connects(), 5, "approved again, it runs");
    let _ = std::fs::remove_dir_all(&dir);
}
