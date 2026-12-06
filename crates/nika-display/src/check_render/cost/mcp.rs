// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The `mcp:` row of the COST rung (spec 02 §The cost of an MCP call ·
//! ADR-159): the least the priced `mcp:` calls cost, the date their prices
//! were read, and every call that figure leaves out, each named once. The
//! figure is a floor (`mcp ≥ $F`) kept outside the output range and beside the
//! audited line's `est out`, as paid media is. Only a check that read the
//! project's registry has rows; with none, or while a child workflow's calls
//! have none, the rung keeps naming `mcp` spend unpriced.

use std::fmt::Write as _;

use nika_check::{CheckReport, McpCalls, McpCost, McpCostClass};

use crate::theme::{Role, Theme};

/// Nano-USD in one USD.
const NANO_USD_PER_USD: f64 = 1_000_000_000.0;

/// The clause that names what no row prices: a composed child's calls.
const CHILD_CALLS: &str = "mcp calls of child workflows are not priced";

/// Whether the COST rung names every `mcp:` call of `report` on its own row,
/// so its unpriced list leaves `mcp` out: the check read the calls, and no
/// child workflow makes calls of its own that no row prices.
pub(super) fn mcp_named_apart(report: &CheckReport) -> bool {
    !report.cost.mcp.is_empty() && report.cost.composed.is_empty()
}

/// The `mcp:` row under the COST rung of `report`; nothing when the check
/// read no `mcp:` call. Beside a composed child, it says that child's calls
/// are not priced.
pub(super) fn cost_mcp_row(out: &mut String, report: &CheckReport, t: Theme) {
    let Some(mut line) = mcp_line(&report.cost.mcp, t) else {
        return;
    };
    if !report.cost.composed.is_empty() {
        line.push_str(" · ");
        line.push_str(CHILD_CALLS);
    }
    let _ = writeln!(out, "   {line}");
}

/// `mcp ≥ $F` while the priced calls of `rows` floor above zero: what rides
/// beside the audited line's `est out`, never inside it.
pub(super) fn mcp_floor_clause(rows: &[McpCost], t: Theme) -> Option<String> {
    let floor = (rows.iter().map(McpCost::floor_nano_usd)).fold(0, u64::saturating_add);
    (floor > 0).then(|| {
        format!(
            "mcp {} ${}",
            crate::vocab::at_least(t.ascii),
            crate::vocab::usd(usd_of(floor))
        )
    })
}

/// The line over `rows`: `mcp ≥ $F` while the priced calls the launch floor
/// counts floor above zero, how many they are and the oldest date a price
/// they read was read on; then, each named once as `<server>/<tool> (task
/// <id>)`, the declared free calls, the priced calls behind a `when:` gate,
/// made once per item or as many times as an `agent:` loop decides (they add
/// nothing to the figure), the calls to a server the registry grants no
/// network, and the unpriced calls. An unpriced call is never read as `$0`.
fn mcp_line(rows: &[McpCost], t: Theme) -> Option<String> {
    if rows.is_empty() {
        return None;
    }
    let mut parts = vec![mcp_floor_clause(rows, t).unwrap_or_else(|| "mcp".to_owned())];
    let priced = (rows.iter())
        .filter(|row| clause_of(row).is_none())
        .map(|row| row.floor_calls)
        .fold(0, u64::saturating_add);
    if priced > 0 {
        let calls = usize::try_from(priced).unwrap_or(usize::MAX);
        parts.push(crate::vocab::count(calls, "priced call"));
    }
    let as_of = (rows.iter())
        .filter(|row| has_price(row))
        .filter_map(|row| row.as_of.as_deref())
        .min();
    if let Some(as_of) = as_of {
        parts.push(format!("as of {as_of}"));
    }
    for label in CLAUSES {
        let named = names(rows.iter().filter(|row| clause_of(row) == Some(label)));
        if named.is_empty() {
            continue;
        }
        let clause = format!("{label}: {}", named.join(", "));
        parts.push(if label == UNPRICED {
            t.paint(Role::Warn, &clause)
        } else {
            clause
        });
    }
    Some(parts.join(" · "))
}

/// The calls a sourced price of zero reads free.
const DECLARED_FREE: &str = "declared free";
/// The priced calls a `when:` gate may skip: they floor at nothing.
const GATED: &str = "behind a gate";
/// The priced calls made once per item of an expression `for_each`.
const PER_ITEM: &str = "per item";
/// The priced calls an `agent:` loop makes as often as it decides.
const DECIDED_AT_RUN: &str = "decided at run";
/// The calls to a stdio server the registry grants no network: only the run
/// knows whether its host leaves it none, so they floor at nothing.
const LOCAL: &str =
    "no network grant (local where the sandbox leaves no network, else read by its price)";
/// The calls no price reads.
const UNPRICED: &str = "unpriced";

/// The clauses that name the calls the figure leaves out, in line order.
const CLAUSES: [&str; 6] = [
    DECLARED_FREE,
    GATED,
    PER_ITEM,
    DECIDED_AT_RUN,
    LOCAL,
    UNPRICED,
];

/// The clause that names `row`, or `None` for a priced call the launch floor
/// counts, which the figure carries. A priced call over a literal count the
/// launch floor does not count is a fan over an expression (per item). A class
/// a later engine adds reads unpriced, and a count it adds decided at run,
/// until this line says otherwise.
fn clause_of(row: &McpCost) -> Option<&'static str> {
    match (row.class, row.calls) {
        (McpCostClass::Priced, McpCalls::Literal(_)) if row.gated => Some(GATED),
        (McpCostClass::Priced, McpCalls::Literal(_)) if row.floor_calls > 0 => None,
        (McpCostClass::Priced, McpCalls::Literal(_) | McpCalls::PerItem) => Some(PER_ITEM),
        (McpCostClass::Priced, _) => Some(DECIDED_AT_RUN),
        (McpCostClass::DeclaredFree, _) => Some(DECLARED_FREE),
        (McpCostClass::Local, _) => Some(LOCAL),
        _ => Some(UNPRICED),
    }
}

/// Whether `row` reads a sourced and dated price: priced or declared free.
fn has_price(row: &McpCost) -> bool {
    matches!(row.class, McpCostClass::Priced | McpCostClass::DeclaredFree)
}

/// Each of `rows` as `<server>/<tool> (task <id>)`, once, in workflow order.
fn names<'r>(rows: impl Iterator<Item = &'r McpCost>) -> Vec<String> {
    let mut named: Vec<String> = Vec::new();
    for row in rows {
        let tool = row.tool.strip_prefix("mcp:").unwrap_or(&row.tool);
        let name = format!("{tool} (task {})", row.task);
        if !named.contains(&name) {
            named.push(name);
        }
    }
    named
}

/// `nano` nano-USD in USD.
#[allow(
    clippy::cast_precision_loss,
    reason = "a figure past 2⁵³ nano-USD (about $9 million) prints at four decimals alike"
)]
fn usd_of(nano: u64) -> f64 {
    nano as f64 / NANO_USD_PER_USD
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = "https://vendor.example/pricing";

    fn call(task: &str, tool: &str, class: McpCostClass, calls: McpCalls) -> McpCost {
        McpCost::new(task.to_owned(), tool.to_owned(), class, calls)
    }

    fn priced(task: &str, tool: &str, calls: McpCalls, as_of: &str) -> McpCost {
        call(task, tool, McpCostClass::Priced, calls).with_price(5_000_000, SOURCE, as_of)
    }

    fn plain() -> Theme {
        Theme::new(false, false, false)
    }

    /// The figure is the priced calls' floor, with how many they are and the
    /// date their price was read; a call granted no network and an unpriced
    /// call are each named once, never counted at `$0`.
    #[test]
    fn the_line_floors_the_priced_calls_and_names_the_rest() {
        let rows = [
            priced(
                "fetch",
                "mcp:search/query",
                McpCalls::Literal(3),
                "2026-12-03",
            ),
            call(
                "scan",
                "mcp:jailed/query",
                McpCostClass::Local,
                McpCalls::Literal(1),
            ),
            call(
                "look",
                "mcp:plain/query",
                McpCostClass::Unpriced,
                McpCalls::Literal(1),
            ),
        ];
        assert_eq!(
            mcp_line(&rows, plain()).as_deref(),
            Some(
                "mcp ≥ $0.0150 · 3 priced calls · as of 2026-12-03 · no network grant (local \
                 where the sandbox leaves no network, else read by its price): jailed/query \
                 (task scan) · unpriced: plain/query (task look)"
            )
        );
        let ascii = Theme::new(false, true, false);
        let line = mcp_line(&rows, ascii).unwrap_or_default();
        assert!(line.starts_with("mcp >= $0.0150 · "), "{line}");
    }

    /// A priced call behind a `when:` gate, made once per item or as often as
    /// an `agent:` loop decides adds nothing to the figure and is named, never
    /// counted among the priced calls; the oldest price date holds for the
    /// line; a call named twice is named once.
    #[test]
    fn calls_with_no_literal_count_are_named_and_add_nothing() {
        let rows = [
            priced("each", "mcp:search/query", McpCalls::PerItem, "2026-12-04"),
            priced(
                "scout",
                "mcp:search/query",
                McpCalls::RunDecided,
                "2026-12-04",
            ),
            priced(
                "maybe",
                "mcp:search/query",
                McpCalls::Literal(2),
                "2026-12-02",
            )
            .with_gate(true),
            call(
                "free",
                "mcp:search/status",
                McpCostClass::DeclaredFree,
                McpCalls::Literal(1),
            )
            .with_price(0, SOURCE, "2026-12-04"),
            call(
                "scout",
                "mcp:hosted/*",
                McpCostClass::Unpriced,
                McpCalls::RunDecided,
            ),
            call(
                "scout",
                "mcp:hosted/*",
                McpCostClass::Unpriced,
                McpCalls::RunDecided,
            ),
        ];
        assert_eq!(
            mcp_line(&rows, plain()).as_deref(),
            Some(
                "mcp · as of 2026-12-02 · declared free: search/status (task free) · behind a \
                 gate: search/query (task maybe) · per item: search/query (task each) · decided \
                 at run: search/query (task scout) · unpriced: hosted/* (task scout)"
            )
        );
    }

    /// Unpriced calls alone carry no figure and no price date: the line never
    /// reads `$0`.
    #[test]
    fn unpriced_calls_alone_never_read_zero() {
        let rows = [call(
            "fetch",
            "mcp:search/query",
            McpCostClass::Unpriced,
            McpCalls::Literal(4),
        )];
        let line = mcp_line(&rows, plain()).unwrap_or_default();
        assert_eq!(line, "mcp · unpriced: search/query (task fetch)");
        assert!(!line.contains('$'), "{line}");
        assert_eq!(mcp_line(&[], plain()), None);
    }

    /// A registry of a networked stdio server and one granted no network.
    const REGISTRY: &str = r#"{"mcp_servers_format": 1, "servers": {
        "search": {"command": "search-srv", "network": "allow"},
        "jailed": {"command": "scan-srv"}
    }}"#;

    /// The COST rung of `yaml` as a check that reads the project's files
    /// renders it, against [`REGISTRY`]. The shipped price table is empty, so
    /// every call reads local or unpriced.
    fn card(yaml: &str) -> Vec<String> {
        let wf = nika_schema::parse(
            yaml,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses");
        let report = nika_check::check_composed(&wf, "card.nika", &mut |path: &str| match path {
            ".nika/mcp_servers.json" => Ok(REGISTRY.to_owned()),
            other => Err(format!("absent: {other}")),
        });
        let mut text = String::new();
        let layers = crate::check_render::VerdictLayers::default();
        super::super::cost(&mut text, &report, &wf, plain(), &layers);
        text.lines().map(str::to_owned).collect()
    }

    /// With no inference task, the rung claims no `$0.00` for the `mcp:` calls
    /// it read: it names `exec` alone unpriced, and the row beneath names
    /// each call.
    #[test]
    fn a_rung_that_read_its_mcp_calls_names_them_on_their_own_row() {
        let lines = card(
            "nika: one\ntasks:\n  fetch:\n    invoke: { tool: \"mcp:search/query\" }\n  scan:\n    \
             invoke: { tool: \"mcp:jailed/scan\" }\n",
        );
        assert_eq!(
            lines,
            [
                " ✔ COST     no infer/agent tasks · exec spend unpriced",
                "   mcp · no network grant (local where the sandbox leaves no network, else read \
                 by its price): jailed/scan (task scan) · unpriced: search/query (task fetch)",
            ]
        );
    }

    /// Beside a priced ceiling, the tail leaves `mcp` out of what it calls
    /// unpriced, and the row beneath the task rows names the call.
    #[test]
    fn a_priced_rung_leaves_its_read_mcp_calls_to_their_row() {
        let lines = card(
            "nika: two\nmodel: openai/gpt-4o-mini\ntasks:\n  draft:\n    infer: { prompt: hi, \
             max_tokens: 100 }\n  fetch:\n    invoke: { tool: \"mcp:search/query\" }\n",
        );
        let head = lines.first().map_or("", String::as_str);
        assert!(
            head.contains("· prompts, exec unpriced · prices "),
            "{lines:?}"
        );
        assert!(!head.contains("mcp"), "{lines:?}");
        assert_eq!(
            lines.last().map(String::as_str),
            Some("   mcp · unpriced: search/query (task fetch)"),
            "{lines:?}"
        );
    }

    /// The priced floor rides beside the audited line's `est out`, never
    /// inside it: the output figure keeps its meaning.
    #[test]
    fn the_priced_floor_rides_beside_est_out() {
        let wf = nika_schema::parse(
            "nika: one\ntasks:\n  fetch:\n    invoke: { tool: \"mcp:search/query\" }\n",
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses");
        let mut report = nika_check::check(&wf);
        report.cost.mcp = vec![priced(
            "fetch",
            "mcp:search/query",
            McpCalls::Literal(3),
            "2026-12-03",
        )];
        let est = crate::check_render::est_clause(&report, &wf, plain());
        assert_eq!(est, "est out ≤$0.0000 + mcp ≥ $0.0150");
        report.cost.mcp[0] = report.cost.mcp[0].clone().with_gate(true);
        let est = crate::check_render::est_clause(&report, &wf, plain());
        assert_eq!(est, "est out ≤$0.0000", "a gated call floors at nothing");
    }

    /// A composed child's `mcp:` calls have no row: beside one, the tail keeps
    /// naming `mcp` unpriced and the row says the child's calls are not
    /// priced.
    #[test]
    fn a_childs_mcp_calls_are_never_silent() {
        let wf = nika_schema::parse(
            "nika: parent\nmodel: openai/gpt-4o-mini\ntasks:\n  draft:\n    infer: { prompt: \
             hi, max_tokens: 100 }\n  call:\n    invoke: { workflow: ./child.nika }\n  fetch:\n    \
             invoke: { tool: \"mcp:search/query\" }\n",
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses");
        let child = "nika: child\nmodel: openai/gpt-4o-mini\ntasks:\n  say:\n    infer: { prompt: \
                     hi, max_tokens: 10 }\n";
        let report = nika_check::check_composed(&wf, "card.nika", &mut |path: &str| {
            if path == ".nika/mcp_servers.json" {
                Ok(REGISTRY.to_owned())
            } else if path.ends_with("child.nika") {
                Ok(child.to_owned())
            } else {
                Err(format!("absent: {path}"))
            }
        });
        assert!(!report.cost.composed.is_empty(), "{:?}", report.cost);
        let mut text = String::new();
        let layers = crate::check_render::VerdictLayers::default();
        super::super::cost(&mut text, &report, &wf, plain(), &layers);
        let lines: Vec<&str> = text.lines().collect();
        let head = lines.first().copied().unwrap_or_default();
        assert!(
            head.contains("· prompts, exec + mcp unpriced · prices "),
            "{text}"
        );
        assert_eq!(
            lines.last().copied(),
            Some(
                "   mcp · unpriced: search/query (task fetch) · mcp calls of child workflows are \
                 not priced"
            ),
            "{text}"
        );
    }
}
