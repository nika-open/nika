// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The `mcp:` call rows over registry entries the test builds, priced from a
//! test table over a test catalog (the shipped table is empty). The rows a
//! project's registry file gives are `nika-check`'s tests.

use nika_catalog::{AuthMode, Category, McpPricing, McpRemote, McpServer, Transport};
use nika_schema::{FileId, ParseMode, parse};

use super::*;

const SOURCE: &str = "https://vendor.example/pricing";
const READ_ON: &str = "2026-12-03";

/// The one remote URL of `vendor-search`, as the entry writes it.
const VENDOR_REMOTE: &str = "https://MCP.Example.com:443/mcp";

const VENDOR_REMOTES: &[McpRemote] = &[McpRemote::new(
    Transport::StreamableHttp,
    VENDOR_REMOTE,
    AuthMode::Bearer,
)];

static VENDOR: McpServer = McpServer::new(
    "vendor-search",
    &["vsearch"],
    "Vendor Search",
    "A paid search server of the tests.",
    &[],
    VENDOR_REMOTES,
    &[],
    None,
    Category::Search,
    McpPricing::Paid,
    "2026-12-04",
    &[],
    &[],
    &[],
);

/// The test catalog: `vendor-search` alone, by id or alias in any case.
fn lookup(name: &str) -> Option<&'static McpServer> {
    let entry = &VENDOR;
    (entry.id.eq_ignore_ascii_case(name)
        || (entry.aliases.iter()).any(|alias| alias.eq_ignore_ascii_case(name)))
    .then_some(entry)
}

/// `query` at $0.005 a call, `status` declared free, `deep` at $0.009 a call
/// on the vendor's remote URL alone, and `broken`, a zero rate the row rules
/// refuse (it never reads as a price).
const PRICES: &[McpToolPrice] = &[
    McpToolPrice::priced("vendor-search", "query", 5_000_000, SOURCE, READ_ON),
    McpToolPrice::free("vendor-search", "status", SOURCE, READ_ON),
    McpToolPrice::priced("vendor-search", "deep", 9_000_000, SOURCE, READ_ON)
        .at_remote(VENDOR_REMOTE),
    McpToolPrice::priced("vendor-search", "broken", 0, SOURCE, READ_ON),
];

fn workflow(yaml: &str) -> RawWorkflow {
    parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses")
}

/// A stdio entry bound to `vendor-search`, granted the network or not.
fn stdio(denies_network: bool) -> McpRegistryEntry {
    McpRegistryEntry::new(
        Some(McpEntryKind::Stdio),
        None,
        Some("vendor-search".to_owned()),
        denies_network,
    )
}

/// The rows of `yaml` against `servers`, priced from the test table.
fn rows(yaml: &str, servers: &[(&str, McpRegistryEntry)]) -> Vec<McpCost> {
    let servers: BTreeMap<String, McpRegistryEntry> = (servers.iter())
        .map(|(name, entry)| ((*name).to_owned(), entry.clone()))
        .collect();
    mcp_costs(
        &workflow(yaml),
        &servers,
        &McpPriceData::new(PRICES, lookup),
    )
}

const ONE_CALL: &str = "nika: one\ntasks:\n  fetch:\n    invoke: { tool: \"mcp:search/query\" }\n";

/// A stdio entry granted no network reads local before the price its binding
/// holds, and keeps that price (the run reads it where the sandbox leaves a
/// network) while flooring at nothing; granted the network, it reads that
/// price; a remote entry reads the row for the remote URL it reaches.
#[test]
fn an_entry_with_no_network_grant_reads_local_before_its_price() {
    let one = McpCalls::Literal(1);
    let local = McpCost::new(
        "fetch".to_owned(),
        "mcp:search/query".to_owned(),
        McpCostClass::Local,
        one,
    )
    .with_catalog("vendor-search")
    .with_price(5_000_000, SOURCE, READ_ON);
    let jailed = rows(ONE_CALL, &[("search", stdio(true))]);
    assert_eq!(jailed, [local]);
    assert_eq!(
        (jailed[0].floor_nano_usd(), jailed[0].ceiling_nano_usd()),
        (0, 0)
    );
    let priced = McpCost::new(
        "fetch".to_owned(),
        "mcp:search/query".to_owned(),
        McpCostClass::Priced,
        one,
    )
    .with_catalog("vendor-search")
    .with_price(5_000_000, SOURCE, READ_ON);
    assert_eq!(rows(ONE_CALL, &[("search", stdio(false))]), [priced]);
    let hosted = McpRegistryEntry::new(
        Some(McpEntryKind::Remote),
        Some("https://mcp.example.com/mcp".to_owned()),
        Some("VSearch".to_owned()),
        false,
    );
    let deep = "nika: deep\ntasks:\n  near:\n    invoke: { tool: \"mcp:hosted/deep\" }\n";
    let near = rows(deep, &[("hosted", hosted)]);
    let read: Vec<(McpCostClass, Option<u64>)> = (near.iter())
        .map(|row| (row.class, row.nano_usd_per_call))
        .collect();
    assert_eq!(read, [(McpCostClass::Priced, Some(9_000_000))]);
}

/// An entry the run's loader refuses refuses the whole registry: no call
/// runs, so no server gives a row. A server the registry does not name gives
/// none either.
#[test]
fn a_registry_the_run_refuses_gives_no_row() {
    let refused = McpRegistryEntry::new(None, None, None, false);
    assert_eq!(
        rows(ONE_CALL, &[("search", stdio(false)), ("odd", refused)]),
        Vec::new()
    );
    assert_eq!(rows(ONE_CALL, &[("other", stdio(false))]), Vec::new());
}

/// A gated literal fan floors at nothing and ceils at every call and attempt;
/// a priced row's floor and ceiling saturate rather than wrap; an unpriced or
/// declared free row adds nothing to either.
#[test]
fn the_bounds_follow_the_class_the_gate_and_the_attempts() {
    let priced = McpCost::new(
        "fetch".to_owned(),
        "mcp:search/query".to_owned(),
        McpCostClass::Priced,
        McpCalls::Literal(3),
    )
    .with_price(5_000_000, SOURCE, READ_ON);
    let bounds = |row: &McpCost| (row.floor_nano_usd(), row.ceiling_nano_usd());
    assert_eq!(bounds(&priced), (15_000_000, 15_000_000));
    assert_eq!(
        bounds(&priced.clone().with_attempts(0)),
        (15_000_000, 15_000_000)
    );
    let retried_gated = priced.clone().with_attempts(2).with_gate(true);
    assert_eq!(bounds(&retried_gated), (0, 30_000_000));
    assert_eq!(retried_gated.ceiling_usd(), 0.03);
    let huge = McpCost::new(
        "fan".to_owned(),
        "mcp:search/query".to_owned(),
        McpCostClass::Priced,
        McpCalls::Literal(u64::MAX),
    )
    .with_price(100_000_000_000, SOURCE, READ_ON)
    .with_attempts(2);
    assert_eq!(bounds(&huge), (u64::MAX, u64::MAX));
    for class in [
        McpCostClass::DeclaredFree,
        McpCostClass::Unpriced,
        McpCostClass::Local,
    ] {
        let row = McpCost::new(
            "t".to_owned(),
            "mcp:s/t".to_owned(),
            class,
            McpCalls::Literal(3),
        )
        .with_price(5_000_000, SOURCE, READ_ON);
        assert_eq!(bounds(&row), (0, 0), "{class:?}");
    }
    let per_item = McpCost::new(
        "each".to_owned(),
        "mcp:search/query".to_owned(),
        McpCostClass::Priced,
        McpCalls::PerItem,
    )
    .with_price(5_000_000, SOURCE, READ_ON);
    assert_eq!((per_item.floor_calls, bounds(&per_item)), (0, (0, 0)));
}

/// The lookup the run's plane reads too: a binding by id or alias in any
/// letter case; a remote server at the entry's remote URL in any spelling of
/// its normal form, never at another; a row the row rules refuse, never.
#[test]
fn the_price_lookup_follows_the_binding_and_the_remote_url() {
    let data = McpPriceData::new(PRICES, lookup);
    let rate = |catalog: Option<&str>, url: Option<&str>, tool: &str| {
        data.row(catalog, url, tool)
            .map(|row| row.nano_usd_per_call)
    };
    assert_eq!(rate(Some("vendor-search"), None, "query"), Some(5_000_000));
    assert_eq!(rate(Some("VSEARCH"), None, "query"), Some(5_000_000));
    assert_eq!(rate(None, None, "query"), None);
    assert_eq!(rate(Some("no-such-entry"), None, "query"), None);
    assert_eq!(rate(Some("vendor-search"), None, "broken"), None);
    let remote = Some("https://mcp.example.com/mcp");
    assert_eq!(rate(Some("vendor-search"), remote, "deep"), Some(9_000_000));
    assert_eq!(
        rate(
            Some("vendor-search"),
            Some("HTTPS://MCP.EXAMPLE.COM:443/mcp"),
            "deep"
        ),
        Some(9_000_000)
    );
    assert_eq!(
        rate(Some("vendor-search"), remote, "query"),
        Some(5_000_000)
    );
    assert_eq!(
        rate(
            Some("vendor-search"),
            Some("https://mcp.example.com/v2/mcp"),
            "query"
        ),
        None
    );
    assert_eq!(
        rate(
            Some("vendor-search"),
            Some("http://mcp.example.com/mcp"),
            "query"
        ),
        None
    );
    assert_eq!(rate(Some("vendor-search"), None, "deep"), None);
}

/// A fan the file writes empty makes no call and gives no row. A fan over an
/// input whose default is empty makes one call per item the caller binds: its
/// row reads per item and floors at nothing.
#[test]
fn only_a_list_the_file_writes_empty_gives_no_row() {
    let wf = "nika: fans\ninputs:\n  names: { type: { array: string }, required: false, default: \
              [] }\ntasks:\n  none:\n    for_each: { items: [] }\n    invoke: { tool: \
              \"mcp:search/query\" }\n  bound:\n    for_each: { items: \"${{ inputs.names }}\" \
              }\n    invoke: { tool: \"mcp:search/query\" }\n";
    let read: Vec<(String, McpCalls, u64)> = (rows(wf, &[("search", stdio(false))]).iter())
        .map(|row| (row.task.clone(), row.calls, row.floor_calls))
        .collect();
    assert_eq!(read, [("bound".to_owned(), McpCalls::PerItem, 0)]);
}

/// The iteration count: one plain run, a literal list's length, a const
/// list's length, none for an expression only the run resolves, each bounded
/// by a `max_items` cap (an unknown count becomes the cap).
#[test]
fn the_iteration_count_reads_a_fan_and_its_cap() {
    let wf = workflow(
        "nika: counts\nconst:\n  words: [a, b, c]\ninputs:\n  names: { type: { array: string } \
         }\ntasks:\n  once:\n    invoke: { tool: \"mcp:search/query\" }\n  three:\n    \
         for_each: { items: [a, b, c] }\n    invoke: { tool: \"mcp:search/query\" }\n  \
         consts:\n    for_each: { items: \"${{ const.words }}\" }\n    invoke: { tool: \
         \"mcp:search/query\" }\n  unknown:\n    for_each: { items: \"${{ inputs.names }}\" }\n    \
         invoke: { tool: \"mcp:search/query\" }\n  capped:\n    for_each: { items: \"${{ \
         inputs.names }}\", max_items: 4 }\n    invoke: { tool: \"mcp:search/query\" }\n",
    );
    let counts: Vec<(&str, Option<u64>)> = (wf.tasks.iter())
        .map(|task| {
            let task = &task.value;
            (task.id.value.as_str(), crate::iteration_count(&wf, task))
        })
        .collect();
    assert_eq!(
        counts,
        [
            ("once", Some(1)),
            ("three", Some(3)),
            ("consts", Some(3)),
            ("unknown", None),
            ("capped", Some(4)),
        ]
    );
}
