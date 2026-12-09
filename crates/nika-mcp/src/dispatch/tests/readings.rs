// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The readings of an `mcp:` call (spec 02 §The cost of an MCP call ·
//! ADR-159), over the test catalog and a test price table: the shipped table
//! stays empty.

use nika_catalog::McpToolPrice;
use nika_runtime::McpPrice;

use super::*;
use crate::catalog_binding::test_catalog::{self, VENDOR_REMOTE};

/// A project whose registry holds one server of each kind a reading tells
/// apart, each bound with its `catalog` field: `jailed` (stdio, no network
/// grant), `netted` (stdio, network allowed), `listed` (stdio, an egress
/// allowlist, bound by alias in another letter case), `remote` (a URL the
/// entry names, spelled apart from its normal form), `elsewhere` (a URL the
/// entry does not name), `stray` (an id the catalog does not hold), `local`
/// (an entry with no price), `vendor-search` (a registry name equal to a
/// catalog id, bound to nothing) and `searcher` (a remote bound to the
/// engine's own `exa` entry).
fn readings_project(tag: &str) -> PathBuf {
    let dir = project(tag);
    std::fs::write(
        dir.join(SERVERS_PATH),
        r#"{"mcp_servers_format": 1, "servers": {
            "jailed": {"command": "jailed-srv", "catalog": "vendor-search"},
            "netted": {"command": "netted-srv", "network": "allow", "catalog": "vendor-search"},
            "listed": {"command": "listed-srv", "network": {"allowlist": ["api.example.com"]},
                       "catalog": "VSearch"},
            "remote": {"url": "https://MCP.example.com/mcp", "catalog": "vendor-search"},
            "elsewhere": {"url": "https://other.example.com/mcp", "catalog": "vendor-search"},
            "stray": {"command": "stray-srv", "network": "allow", "catalog": "no-such-entry"},
            "local": {"command": "local-srv", "network": "allow", "catalog": "local-tools"},
            "vendor-search": {"command": "vendor-srv", "network": "allow"},
            "searcher": {"url": "https://mcp.exa.ai/mcp", "catalog": "exa"}
        }}"#,
    )
    .unwrap();
    dir
}

const SOURCE: &str = "https://example.test/pricing";
const READ_ON: &str = "2026-12-04";
/// The catalog id every row of [`PRICES`] is held on: a price names it, never
/// the alias a registry entry binds it by.
const ENTRY: &str = "vendor-search";

/// The price a reading carries: `usd` per call read at [`SOURCE`] on
/// [`READ_ON`], held on [`ENTRY`].
fn held(usd: f64) -> McpPrice {
    McpPrice::new(usd, SOURCE, READ_ON).with_catalog(ENTRY)
}

/// `query` at 4 000 000 nano-USD ($0.004), `status` declared free, `deep` at
/// 9 000 000 nano-USD ($0.009) for the entry's remote URL alone, and `broken`,
/// a row the rules refuse (zero, not declared free).
const PRICES: &[McpToolPrice] = &[
    McpToolPrice::priced("vendor-search", "query", 4_000_000, SOURCE, READ_ON),
    McpToolPrice::free("vendor-search", "status", SOURCE, READ_ON),
    McpToolPrice::priced("vendor-search", "deep", 9_000_000, SOURCE, READ_ON)
        .at_remote(VENDOR_REMOTE),
    McpToolPrice::priced("vendor-search", "broken", 0, SOURCE, READ_ON),
];

fn fixture_prices() -> McpPrices {
    McpPrices::fixture(PRICES, test_catalog::lookup)
}

/// A registry entry's transport is what its entry names, whatever its price
/// reads: a `url` is remote, a `command` is stdio, and a name the registry
/// does not hold has none. The file-credential rule (ADR-157 §11) reads this,
/// so a priced remote server still runs in no jail.
#[test]
fn a_servers_transport_comes_from_its_registry_entry() {
    use nika_runtime::McpTransport;
    let dir = readings_project("transports");
    let script = Script::serving(tools()).jailing();
    let plane = McpToolPlane::with_prices(&dir, Box::new(script), fixture_prices());
    assert_eq!(plane.transport("remote"), Some(McpTransport::Remote));
    assert_eq!(
        plane.reading("mcp:remote/query"),
        McpReading::Priced(held(0.004)),
        "the remote server is priced here, and still remote"
    );
    for server in ["jailed", "netted", "listed", "vendor-search"] {
        assert_eq!(
            plane.transport(server),
            Some(McpTransport::Stdio),
            "{server}"
        );
    }
    assert_eq!(plane.transport("ghost"), None);
    let run = run_plane(&dir, None);
    assert_eq!(run.transport("remote"), Some(McpTransport::Remote));
    assert_eq!(run.transport("jailed"), Some(McpTransport::Stdio));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Spec 02 §The cost of an MCP call, in its order: a stdio server with no
/// network grant that the connector jails reads local, even with a price;
/// any server that can reach the network, a remote one included, reads the
/// price of the catalog entry its `catalog` field binds it to (non-zero:
/// priced, declared free: declared free) or none. A price binds to that
/// entry, never to the registry name, and names it by its catalog id, an
/// entry bound by alias included; a remote server reads one only at a URL
/// the entry names, and a row for that URL prices it alone; a row the rules
/// refuse, an entry with no row and an id the catalog does not hold price
/// nothing.
#[test]
fn a_call_reads_local_then_its_bound_price_then_unpriced() {
    let dir = readings_project("readings");
    let script = Script::serving(tools()).jailing();
    let plane = McpToolPlane::with_prices(&dir, Box::new(script.clone()), fixture_prices());
    let priced = McpReading::Priced(held(0.004));
    let free = McpReading::DeclaredFree(held(0.0));
    assert_eq!(
        plane.reading("mcp:jailed/query"),
        McpReading::Local,
        "local comes first"
    );
    assert_eq!(plane.reading("mcp:jailed/absent"), McpReading::Local);
    for (server, unpriced) in [
        ("netted", McpReading::Unpriced),
        ("listed", McpReading::Unpriced),
        ("remote", McpReading::UnpricedRemote),
    ] {
        let read = |tool: &str| plane.reading(&format!("mcp:{server}/{tool}"));
        assert_eq!(read("query"), priced, "{server}");
        assert_eq!(read("status"), free, "{server}");
        assert_eq!(read("absent"), unpriced, "{server}");
        assert_eq!(read("broken"), unpriced, "{server}: a refused row");
        assert!(!read("absent").refused_under_a_cap(), "{server}");
    }
    assert_eq!(
        plane.reading("mcp:remote/deep"),
        McpReading::Priced(held(0.009)),
        "a row for the entry's remote URL prices a call to it"
    );
    assert_eq!(
        plane.reading("mcp:netted/deep"),
        McpReading::Unpriced,
        "a row for a remote URL never prices a server the engine starts"
    );
    for (name, unpriced) in [
        ("mcp:elsewhere/query", McpReading::UnpricedRemote),
        ("mcp:searcher/query", McpReading::UnpricedRemote),
        ("mcp:stray/query", McpReading::Unpriced),
        ("mcp:local/query", McpReading::Unpriced),
        ("mcp:vendor-search/query", McpReading::Unpriced),
    ] {
        assert_eq!(plane.reading(name), unpriced, "{name}");
    }
    let unknown = McpReading::Unread(McpUnread::UnknownServer);
    for odd in ["mcp:missing/query", "mcp:jailed", "nika:jq"] {
        assert_eq!(plane.reading(odd), unknown, "{odd}");
    }
    assert_eq!(script.connects(), 0, "a reading never spawns");

    // A registry that cannot be read says so, never "make it local".
    let broken = project("readings-broken");
    std::fs::write(broken.join(SERVERS_PATH), "{ not json").unwrap();
    let unreadable = McpToolPlane::with_prices(&broken, Box::new(script), fixture_prices());
    assert_eq!(
        unreadable.reading("mcp:jailed/query"),
        McpReading::Unread(McpUnread::Unreadable)
    );

    // A connector that does not jail its servers: nothing reads local.
    let unjailed =
        McpToolPlane::with_prices(&dir, Box::new(Script::serving(tools())), fixture_prices());
    assert_eq!(unjailed.reading("mcp:jailed/query"), priced);
    assert_eq!(unjailed.reading("mcp:jailed/absent"), McpReading::Unpriced);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&broken);
}

/// What ships: the engine's catalog and an empty price table, so every call
/// the engine does not jail offline reads unpriced, a server bound to one of
/// the catalog's own entries included. The production plane reads local only
/// under bubblewrap, whose deny leaves no network at all: never on macOS,
/// whose seatbelt keeps loopback, and never with no backend.
#[test]
fn the_shipped_plane_reads_local_or_unpriced() {
    let dir = readings_project("shipped");
    let plane = McpToolPlane::with_connector(&dir, Box::new(Script::serving(tools()).jailing()));
    assert_eq!(plane.reading("mcp:jailed/query"), McpReading::Local);
    for name in ["mcp:netted/query", "mcp:listed/status"] {
        assert_eq!(plane.reading(name), McpReading::Unpriced, "{name}");
    }
    // A remote server reads unpriced too, apart only so that a refusal names
    // its own remedy: one bound to the engine's `exa` entry at its own URL
    // as well, since no price is sourced yet.
    for name in ["mcp:remote/query", "mcp:searcher/search"] {
        let remote = plane.reading(name);
        assert_eq!(remote, McpReading::UnpricedRemote, "{name}");
        assert_eq!(remote.as_str(), "unpriced", "{name}");
    }
    let run = run_plane(&dir, None);
    // Under bubblewrap the reading also depends on the `NIKA_SANDBOX`
    // policy; the rule itself is judged per backend in `sandbox.rs`.
    let backend = crate::sandbox::platform_sandbox().backend();
    if cfg!(target_os = "macos") || backend != "landlock" {
        assert_eq!(
            run.reading("mcp:jailed/query"),
            McpReading::Unpriced,
            "{backend}"
        );
    }
    assert_eq!(run.reading("mcp:netted/query"), McpReading::Unpriced);
    let _ = std::fs::remove_dir_all(&dir);
}
