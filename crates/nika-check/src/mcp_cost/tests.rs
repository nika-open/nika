// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The `mcp:` calls of the cost envelope, priced from a test table over a test
//! catalog (the shipped table is empty).

use nika_catalog::{AuthMode, Category, McpPricing, McpRemote, McpServer, McpToolPrice, Transport};
use nika_schema::ParseMode;
use nika_schema::source::FileId;

use super::*;
use crate::{McpCalls, McpCostClass};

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

/// `search`, a networked stdio server bound to the vendor; `jailed`, the same
/// server with no network grant; `hosted`, a remote at the vendor's URL bound
/// by alias; `elsewhere`, a remote at another URL bound to the vendor; and
/// `plain`, a networked stdio server bound to nothing.
const REGISTRY: &str = r#"{"mcp_servers_format": 1, "servers": {
    "search": {"command": "search-srv", "network": "allow", "catalog": "vendor-search"},
    "jailed": {"command": "search-srv", "catalog": "vendor-search"},
    "hosted": {"url": "https://mcp.example.com/mcp", "catalog": "VSearch"},
    "elsewhere": {"url": "https://mcp.example.com/v2/mcp", "catalog": "vendor-search"},
    "plain": {"command": "plain-srv", "network": "allow"}
}}"#;

fn parse(yaml: &str) -> RawWorkflow {
    nika_schema::parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses")
}

/// The envelope of `yaml` with its `mcp:` calls folded in against `registry`.
fn judged_under(yaml: &str, registry: &str) -> CostCeiling {
    judged_wf(&parse(yaml), registry)
}

/// The envelope of `wf` with its `mcp:` calls folded in against `registry`.
fn judged_wf(wf: &RawWorkflow, registry: &str) -> CostCeiling {
    let mut cost = crate::check(wf).cost;
    let mut read = |path: &str| match path {
        ".nika/mcp_servers.json" => Ok(registry.to_owned()),
        other => Err(format!("absent: {other}")),
    };
    fold_mcp_costs(&mut cost, wf, &mut read, &McpPriceData::new(PRICES, lookup));
    cost
}

fn judged(yaml: &str) -> CostCeiling {
    judged_under(yaml, REGISTRY)
}

/// A call of `task` to `tool`, read as `class`, made `calls` times.
fn call(task: &str, tool: &str, class: McpCostClass, calls: McpCalls) -> McpCost {
    McpCost::new(task.to_owned(), tool.to_owned(), class, calls)
}

/// The rows stay outside the token totals, as paid media does: with no
/// `infer:` or `agent:` priced, both stay at zero whatever the calls cost.
fn assert_outside_totals(cost: &CostCeiling) {
    assert_eq!(cost.min_path_total_usd, 0.0, "{cost:?}");
    assert_eq!(cost.bounded_total_usd, 0.0, "{cost:?}");
}

/// The floor and the ceiling of each row, in nano-USD.
fn bounds(cost: &CostCeiling) -> Vec<(u64, u64)> {
    (cost.mcp.iter())
        .map(|row| (row.floor_nano_usd(), row.ceiling_nano_usd()))
        .collect()
}

/// One `invoke:` of a priced tool is one call: its floor and its ceiling are
/// its price, outside the token totals.
#[test]
fn one_priced_call_floors_and_ceils_at_its_price() {
    let cost = judged("nika: one\ntasks:\n  fetch:\n    invoke: { tool: \"mcp:search/query\" }\n");
    assert_eq!(
        cost.mcp,
        [call(
            "fetch",
            "mcp:search/query",
            McpCostClass::Priced,
            McpCalls::Literal(1)
        )
        .with_catalog("vendor-search")
        .with_price(5_000_000, SOURCE, READ_ON)]
    );
    assert_eq!(bounds(&cost), [(5_000_000, 5_000_000)]);
    assert_eq!(cost.mcp[0].floor_usd(), 0.005);
    assert_outside_totals(&cost);
}

/// A literal `for_each` of three makes three calls: floor and ceiling are three
/// prices. Every `retry:` attempt sends a request, so it multiplies the ceiling
/// alone; a `when:` gate may close, so the floor counts none of its calls.
#[test]
fn a_literal_fan_out_of_n_floors_at_n_prices() {
    let fan = "    for_each: { items: [a, b, c] }\n    invoke: { tool: \"mcp:search/query\" }\n";
    let cost = judged(&format!("nika: fan\ntasks:\n  fetch:\n{fan}"));
    let row = call(
        "fetch",
        "mcp:search/query",
        McpCostClass::Priced,
        McpCalls::Literal(3),
    )
    .with_catalog("vendor-search")
    .with_price(5_000_000, SOURCE, READ_ON);
    assert_eq!(cost.mcp, std::slice::from_ref(&row));
    assert_eq!(bounds(&cost), [(15_000_000, 15_000_000)]);
    assert_outside_totals(&cost);

    let cost = judged(&format!(
        "nika: retried\ntasks:\n  fetch:\n    retry: {{ max_attempts: 2 }}\n{fan}"
    ));
    assert_eq!(cost.mcp, [row.clone().with_attempts(2)]);
    assert_eq!(bounds(&cost), [(15_000_000, 30_000_000)]);

    let cost = judged(&format!(
        "nika: gated\ninputs:\n  go: {{ type: bool, default: false }}\ntasks:\n  fetch:\n    \
         when: \"${{{{ inputs.go == true }}}}\"\n{fan}"
    ));
    assert_eq!(cost.mcp, [row.with_gate(true).with_floor_calls(0)]);
    assert_eq!(bounds(&cost), [(0, 15_000_000)]);
}

/// A fan over a const list has a count the token envelope knows, so the call's
/// ceiling counts every item; the launch floor counts no call of a fan over an
/// expression, so the call floors at nothing.
#[test]
fn a_fan_over_a_const_list_ceils_at_its_count_and_floors_at_nothing() {
    let cost = judged(
        "nika: consts\nconst:\n  words: [a, b, c]\ntasks:\n  fetch:\n    for_each: { items: \
         \"${{ const.words }}\" }\n    invoke: { tool: \"mcp:search/query\" }\n",
    );
    let row = call(
        "fetch",
        "mcp:search/query",
        McpCostClass::Priced,
        McpCalls::Literal(3),
    )
    .with_catalog("vendor-search")
    .with_price(5_000_000, SOURCE, READ_ON)
    .with_floor_calls(0);
    assert_eq!(cost.mcp, [row]);
    assert_eq!(bounds(&cost), [(0, 15_000_000)]);
}

/// A literal fan longer than its `max_items` cap is refused whole before its
/// first item: it spends nothing, so the floor counts none of its calls, and
/// the ceiling stays at the cap. The parser refuses a list longer than its
/// cap, so the cap is lowered on the parsed workflow.
#[test]
fn a_literal_fan_past_its_cap_floors_at_nothing() {
    let mut wf = parse(
        "nika: capped\ntasks:\n  fetch:\n    for_each: { items: [a, b, c], max_items: 3 }\n    \
         invoke: { tool: \"mcp:search/query\" }\n",
    );
    let cap = wf
        .tasks
        .first_mut()
        .and_then(|task| task.value.max_items.as_mut());
    cap.expect("the fixture caps its fan").value = 2;
    let cost = judged_wf(&wf, REGISTRY);
    let row = call(
        "fetch",
        "mcp:search/query",
        McpCostClass::Priced,
        McpCalls::Literal(2),
    )
    .with_catalog("vendor-search")
    .with_price(5_000_000, SOURCE, READ_ON)
    .with_floor_calls(0);
    assert_eq!(cost.mcp, [row]);
    assert_eq!(bounds(&cost), [(0, 10_000_000)]);
}

/// A literal empty `for_each` never runs: it gives no row and spends nothing.
#[test]
fn an_empty_literal_fan_out_gives_no_row() {
    let cost = judged(
        "nika: none\ntasks:\n  fetch:\n    for_each: { items: [] }\n    invoke: { tool: \
         \"mcp:search/query\" }\n",
    );
    assert_eq!(cost.mcp, Vec::new());
    assert_outside_totals(&cost);
}

/// A `for_each` over an expression makes one call per item, a count only the
/// run knows; an `agent:` makes as many as its loop decides. Each is named with
/// its price and adds nothing to either total. A tool an `agent:` pattern may
/// admit is the loop's to pick, so no row prices it.
#[test]
fn per_item_and_agent_calls_are_named_and_add_nothing() {
    let cost = judged(
        "nika: dynamic\nmodel: mock/echo\ninputs:\n  words: { type: { array: string }, required: \
         true }\ntasks:\n  each:\n    for_each: { items: \"${{ inputs.words }}\" }\n    invoke: \
         { tool: \"mcp:search/query\" }\n  scout:\n    agent: { prompt: \"find it\", tools: \
         [\"mcp:search/query\", \"mcp:hosted/*\"] }\n",
    );
    let priced = |row: McpCost| {
        row.with_catalog("vendor-search")
            .with_price(5_000_000, SOURCE, READ_ON)
    };
    assert_eq!(
        cost.mcp,
        [
            priced(call(
                "each",
                "mcp:search/query",
                McpCostClass::Priced,
                McpCalls::PerItem
            )),
            call(
                "scout",
                "mcp:hosted/*",
                McpCostClass::Unpriced,
                McpCalls::RunDecided
            )
            .with_catalog("VSearch"),
            priced(call(
                "scout",
                "mcp:search/query",
                McpCostClass::Priced,
                McpCalls::RunDecided
            )),
        ]
    );
    assert!(
        cost.mcp
            .iter()
            .all(|row| row.floor_nano_usd() == 0 && row.ceiling_nano_usd() == 0)
    );
    assert_outside_totals(&cost);
}

/// An unpriced call is named and never reads `$0`: it carries no rate, unlike
/// a declared free call, whose zero is sourced and dated. A tool with no row,
/// a server bound to nothing, a row the row rules refuse and a remote server
/// reached at a URL the bound entry does not name each read unpriced. A row
/// that holds for the vendor's remote URL prices a call reaching it there.
#[test]
fn an_unpriced_call_is_named_never_a_free_zero() {
    let cost = judged(
        "nika: mixed\ntasks:\n  free:\n    invoke: { tool: \"mcp:search/status\" }\n  \
         missing:\n    invoke: { tool: \"mcp:search/absent\" }\n  unbound:\n    invoke: { \
         tool: \"mcp:plain/query\" }\n  broken:\n    invoke: { tool: \"mcp:search/broken\" \
         }\n  far:\n    invoke: { tool: \"mcp:elsewhere/deep\" }\n  near:\n    invoke: { \
         tool: \"mcp:hosted/deep\" }\n",
    );
    let one = McpCalls::Literal(1);
    assert_eq!(
        cost.mcp,
        [
            call("free", "mcp:search/status", McpCostClass::DeclaredFree, one)
                .with_catalog("vendor-search")
                .with_price(0, SOURCE, READ_ON),
            call("missing", "mcp:search/absent", McpCostClass::Unpriced, one)
                .with_catalog("vendor-search"),
            call("unbound", "mcp:plain/query", McpCostClass::Unpriced, one),
            call("broken", "mcp:search/broken", McpCostClass::Unpriced, one)
                .with_catalog("vendor-search"),
            call("far", "mcp:elsewhere/deep", McpCostClass::Unpriced, one)
                .with_catalog("vendor-search"),
            call("near", "mcp:hosted/deep", McpCostClass::Priced, one)
                .with_catalog("VSearch")
                .with_price(9_000_000, SOURCE, READ_ON),
        ]
    );
    let unpriced: Vec<Option<u64>> = (cost.mcp.iter())
        .filter(|row| row.class == McpCostClass::Unpriced)
        .map(|row| row.nano_usd_per_call)
        .collect();
    assert_eq!(unpriced, [None, None, None, None]);
    assert_eq!(
        bounds(&cost),
        [
            (0, 0),
            (0, 0),
            (0, 0),
            (0, 0),
            (0, 0),
            (9_000_000, 9_000_000)
        ]
    );
    assert_outside_totals(&cost);
}

/// A stdio server the registry grants no network reads local first: the run
/// reads it local only where its host's sandbox leaves no network, else by
/// its binding's price, so the row keeps that price and adds nothing to the
/// floor or the ceiling.
#[test]
fn a_server_with_no_network_grant_reads_local_before_its_price() {
    let cost = judged("nika: local\ntasks:\n  scan:\n    invoke: { tool: \"mcp:jailed/query\" }\n");
    assert_eq!(
        cost.mcp,
        [call(
            "scan",
            "mcp:jailed/query",
            McpCostClass::Local,
            McpCalls::Literal(1)
        )
        .with_catalog("vendor-search")
        .with_price(5_000_000, SOURCE, READ_ON)]
    );
    assert_eq!(bounds(&cost), [(0, 0)]);
    assert_outside_totals(&cost);
}

/// A call to a server the registry does not name is the unknown-tool
/// finding's, and a registry the run refuses whole runs no call: neither gives
/// a row. A workflow that calls no MCP tool gives none either.
#[test]
fn no_row_without_a_server_the_run_would_call() {
    let unnamed = "nika: ghost\ntasks:\n  fetch:\n    invoke: { tool: \"mcp:nobody/query\" }\n";
    assert_eq!(judged(unnamed).mcp, Vec::new());
    let refused = r#"{"mcp_servers_format": 1, "servers": {
        "search": {"command": "search-srv", "network": "allow", "catalog": 7}
    }}"#;
    let named = "nika: one\ntasks:\n  fetch:\n    invoke: { tool: \"mcp:search/query\" }\n";
    assert_eq!(judged_under(named, refused).mcp, Vec::new());
    for network in [
        r#""Deny""#,
        r#"{"allowlist": []}"#,
        r#"{"allowlist": ["*"]}"#,
        "true",
    ] {
        let refused = format!(
            r#"{{"mcp_servers_format": 1, "servers": {{
                "search": {{"command": "search-srv", "network": {network}}}
            }}}}"#
        );
        assert_eq!(judged_under(named, &refused).mcp, Vec::new(), "{network}");
    }
    // Shapes the run's loader reads keep the registry: an allowlist grants a network, and the
    // deny arm as a one-key map grants none.
    for (network, class) in [
        (
            r#"{"allowlist": ["api.example.com"]}"#,
            McpCostClass::Priced,
        ),
        (r#"{"deny": null}"#, McpCostClass::Local),
    ] {
        let loaded = format!(
            r#"{{"mcp_servers_format": 1, "servers": {{
                "search": {{"command": "search-srv", "network": {network},
                            "catalog": "vendor-search"}}
            }}}}"#
        );
        let classes: Vec<McpCostClass> = (judged_under(named, &loaded).mcp.iter())
            .map(|row| row.class)
            .collect();
        assert_eq!(classes, [class], "{network}");
    }
    let none =
        "nika: none\nmodel: mock/echo\ntasks:\n  t:\n    infer: { prompt: hi, max_tokens: 5 }\n";
    assert_eq!(judged(none).mcp, Vec::new());
}

/// Only a door that reads the project's registry reads an `mcp:` call's price:
/// the reader-less check carries no row. The composed door does, priced from
/// the shipped table, which is empty: the call reads unpriced and both totals
/// stay as they were.
#[test]
fn only_the_door_that_reads_the_registry_prices_a_call() {
    let yaml = "nika: one\ntasks:\n  fetch:\n    invoke: { tool: \"mcp:search/query\" }\n";
    let wf = parse(yaml);
    let plain = crate::check(&wf);
    assert_eq!(plain.cost.mcp, Vec::new());
    let composed = crate::check_composed(&wf, "one.nika", &mut |path: &str| match path {
        ".nika/mcp_servers.json" => Ok(REGISTRY.to_owned()),
        other => Err(format!("absent: {other}")),
    });
    assert_eq!(
        composed.cost.mcp,
        [call(
            "fetch",
            "mcp:search/query",
            McpCostClass::Unpriced,
            McpCalls::Literal(1)
        )
        .with_catalog("vendor-search")]
    );
    assert_eq!(
        composed.cost.min_path_total_usd,
        plain.cost.min_path_total_usd
    );
    assert_eq!(
        composed.cost.bounded_total_usd,
        plain.cost.bounded_total_usd
    );
}

/// The rows ride the plan's cost section as JSON, each with its reading; an
/// unpriced call carries no rate, and a plan with no row has no key.
#[test]
fn the_rows_ride_the_cost_section() {
    let yaml = "nika: two\ntasks:\n  fetch:\n    for_each: { items: [a, b] }\n    invoke: { tool: \
                \"mcp:search/query\" }\n  look:\n    invoke: { tool: \"mcp:plain/query\" }\n";
    let wf = parse(yaml);
    let mut report = crate::check(&wf);
    report.cost = judged(yaml);
    let file = std::env::temp_dir()
        .join(format!("nika-mcp-cost-plan-{}", std::process::id()))
        .join("two.nika");
    let plan = |report: &crate::CheckReport| {
        crate::plan::payload(file.to_str().expect("utf8"), &wf, report)
    };
    assert_eq!(
        plan(&report)["cost"]["mcp"],
        serde_json::json!([
            {
                "task": "fetch",
                "tool": "mcp:search/query",
                "catalog": "vendor-search",
                "class": "priced",
                "calls": { "literal": 2 },
                "floor_calls": 2,
                "nano_usd_per_call": 5_000_000,
                "source": SOURCE,
                "as_of": READ_ON,
                "attempts": 1
            },
            {
                "task": "look",
                "tool": "mcp:plain/query",
                "class": "unpriced",
                "calls": { "literal": 1 },
                "floor_calls": 1,
                "attempts": 1
            }
        ])
    );
    report.cost.mcp.clear();
    assert_eq!(plan(&report)["cost"].get("mcp"), None, "no row, no key");
}
