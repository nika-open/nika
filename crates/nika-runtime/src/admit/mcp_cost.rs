// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Spec 02 §The cost of an MCP call, as a cost cap meets it. Each `mcp:` call
//! takes the reading the MCP plane gives it ([`McpReading`]: local, priced,
//! declared free or unpriced), and a cap refuses the call whose price its
//! reading cannot hold ([`McpReading::refused_under_a_cap`]): a literal
//! `invoke:` refuses the run before any task ([`unpriced_mcp_cap_refusal`] ·
//! NIKA-1709, zero events, zero spend), and a call the run door did not judge
//! (a child run's, an embedder's) is refused before its request
//! ([`mcp_dispatch_refusal`] · NIKA-1704, nothing sent). A local call and a
//! call no price is known for are admitted and counted unpriced; a declared
//! free and a priced one are admitted and counted at their price. The `agent:`
//! loop's own refusal is `NIKA-AGENT-008` (its verb).

use std::collections::BTreeSet;

use nika_schema::raw::{RawAction, RawWorkflow};
use nika_verb_invoke::{McpReading, McpUnread};

use crate::errors::RuntimeError;

/// Why a call reads unpriced, and what an operator does about it under a cap.
/// A server the engine read and could not price is advised a catalog binding
/// that prices the tool (ADR-159), and only a stdio one is advised to run
/// local; a remote one's binding must name its URL. A run with no plane, a
/// plane with no readings, a server the registry does not name and a registry
/// or lockfile that could not be read each name their own remedy.
fn unpriced_words(reading: &McpReading) -> (&'static str, &'static str) {
    match reading {
        McpReading::Priced(_) | McpReading::DeclaredFree(_) => (
            "the price given for this call is not usable",
            "Correct the price, or run without a cost cap",
        ),
        McpReading::Unread(McpUnread::NoPlane) => (
            "this run has no MCP plane to read its server (a child workflow's run, or an \
             embedder that installed none)",
            "Call the tool from the root workflow, or run with no cap",
        ),
        McpReading::Unread(McpUnread::NoReadings) => (
            "the MCP plane reads no cost (an embedder's plane built without readings)",
            "Give the plane its readings (`McpPlane::with_readings`), or run with no cap",
        ),
        McpReading::Unread(McpUnread::UnknownServer) => (
            "`.nika/mcp_servers.json` names no such server",
            "Declare the server in `.nika/mcp_servers.json` and approve its tools \
             (`nika mcp approve <server>`), or fix the tool name",
        ),
        McpReading::Unread(McpUnread::Unreadable) => (
            "the MCP registry or its lockfile could not be read",
            "Repair `.nika/mcp_servers.json` and `.nika/mcp_pins.json`, or run with no cap",
        ),
        McpReading::UnpricedRemote => (
            "its server is a remote one, and the engine holds no price for the tool",
            "Bind the server to a catalog entry whose remotes include its URL and that prices \
             this tool, or run without a cost cap",
        ),
        _ => (
            "the engine neither runs its server local, jailed with no network at all, nor \
             holds a price for the tool",
            "Bind the server to a catalog entry that prices this tool (`\"catalog\": \"<id>\"` \
             in `.nika/mcp_servers.json`), run it local (no `network` grant, on a host whose \
             sandbox leaves no network at all: bubblewrap on Linux; the macOS seatbelt keeps \
             loopback), or run without a cost cap",
        ),
    }
}

/// Under a cost cap (`budget` · `None`: no cap), the literal `mcp:` calls of
/// `wf` the cap refuses (`reading`: the plane's reading of a tool, `None`
/// for a tool that is not an `mcp:` one) refuse the run before any task, one
/// line per call with why and its remedy. The tasks in `settled` (a resumed
/// journal's successes) run nothing and are not judged.
pub(crate) fn unpriced_mcp_cap_refusal(
    wf: &RawWorkflow,
    budget: Option<f64>,
    settled: &BTreeSet<String>,
    reading: &dyn Fn(&str) -> Option<McpReading>,
) -> Option<RuntimeError> {
    let budget = budget?;
    let calls: Vec<String> = wf
        .tasks
        .iter()
        .map(|task| &task.value)
        .filter(|task| !settled.contains(&task.id.value))
        .filter_map(|task| match &task.action {
            RawAction::Invoke(invoke) => invoke.tool().map(|tool| (&task.id.value, &tool.value)),
            _ => None,
        })
        .filter_map(|(task, tool)| {
            let read = reading(tool.as_str()).filter(McpReading::refused_under_a_cap)?;
            let (why, remedy) = unpriced_words(&read);
            Some(format!(
                "  task `{task}` (`{tool}`) reads unpriced: {why}. {remedy}.\n"
            ))
        })
        .collect();
    (!calls.is_empty()).then(|| RuntimeError::BudgetFloor {
        message: format!(
            "refusing to start: --max-cost-usd ${budget:.6} cannot bound an MCP call that reads \
             unpriced (spec 02 §The cost of an MCP call). The cap comes from --max-cost-usd, the \
             project `ceiling:` or a beat's `plafond:`.\n{}",
            calls.concat()
        ),
    })
}

/// The same law before one `mcp:` call's request (`reading`: `None` for any
/// other tool), under the cap that leaves `left` now (`None`: no cap): the
/// refusal's words when the cap refuses the call.
pub(crate) fn mcp_dispatch_refusal(
    tool: &str,
    reading: Option<&McpReading>,
    left: Option<f64>,
) -> Option<String> {
    let left = left?;
    let (why, remedy) = unpriced_words(reading.filter(|read| read.refused_under_a_cap())?);
    Some(format!(
        "refused before the MCP request: `{tool}` reads unpriced ({why}), so --max-cost-usd \
         (${left:.6} left) cannot bound its spend. {remedy}. Nothing was sent."
    ))
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn workflow(yaml: &str) -> RawWorkflow {
        nika_schema::parse(
            yaml,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses")
    }

    const TWO_SERVERS: &str = "nika: w\npermits:\n  tools: [\"mcp:remote/t\", \"mcp:jailed/t\"]\ntasks:\n  far:\n    invoke: { tool: \"mcp:remote/t\" }\n  near:\n    invoke: { tool: \"mcp:jailed/t\" }\n  data:\n    invoke: { tool: \"nika:jq\", args: { input: 1, expression: \".\" } }\n";

    /// A price its reading cannot hold: the one reading a cap refuses.
    fn unsound() -> McpReading {
        McpReading::Priced(nika_verb_invoke::McpPrice::new(
            -1.0,
            "https://example.test",
            "2026-12-04",
        ))
    }

    /// The plane of the fixtures: `jailed` runs local, every other server
    /// carries a price its reading cannot hold.
    fn plane(tool: &str) -> Option<McpReading> {
        tool.starts_with("mcp:").then(|| {
            if tool.starts_with("mcp:jailed/") {
                McpReading::Local
            } else {
                unsound()
            }
        })
    }

    /// Under a cap the run door refuses a literal `mcp:` call whose price its
    /// reading cannot hold, naming its task and tool, and only that one; with
    /// no cap, or once a resumed journal settled the task, nothing is refused.
    /// A call no price is known for is admitted, whatever the cap.
    #[test]
    fn a_literal_call_with_an_unsound_price_refuses_the_run_under_a_cap() {
        let wf = workflow(TWO_SERVERS);
        let none = BTreeSet::new();
        let refusal = unpriced_mcp_cap_refusal(&wf, Some(1.0), &none, &plane)
            .expect("an unsound price under a cap refuses");
        let RuntimeError::BudgetFloor { message } = &refusal else {
            panic!("the budget refusal (NIKA-1709), not {refusal:?}");
        };
        assert!(message.contains("task `far` (`mcp:remote/t`)"), "{message}");
        assert!(
            !message.contains("near"),
            "a local call is admitted: {message}"
        );
        assert!(message.contains("$1.000000"), "{message}");
        assert!(
            message.contains("Correct the price"),
            "the remedy: {message}"
        );
        assert!(unpriced_mcp_cap_refusal(&wf, None, &none, &plane).is_none());
        let settled = BTreeSet::from(["far".to_owned()]);
        assert!(unpriced_mcp_cap_refusal(&wf, Some(1.0), &settled, &plane).is_none());
        for known in [
            McpReading::Local,
            McpReading::Unpriced,
            McpReading::UnpricedRemote,
            McpReading::Unread(McpUnread::NoPlane),
        ] {
            let read = |tool: &str| tool.starts_with("mcp:").then(|| known.clone());
            assert!(
                unpriced_mcp_cap_refusal(&wf, Some(0.0), &none, &read).is_none(),
                "{known:?}"
            );
        }
    }

    /// At dispatch, an `mcp:` call whose price its reading cannot hold is
    /// refused under a cap with what the cap leaves; every other reading, any
    /// other tool and a run with no cap pass.
    #[test]
    fn an_unsound_price_is_refused_before_its_request_under_a_cap() {
        let why =
            mcp_dispatch_refusal("mcp:remote/t", Some(&unsound()), Some(0.25)).expect("refused");
        assert_eq!(
            why,
            "refused before the MCP request: `mcp:remote/t` reads unpriced (the price given for \
             this call is not usable), so --max-cost-usd ($0.250000 left) cannot bound its \
             spend. Correct the price, or run without a cost cap. Nothing was sent."
        );
        let price =
            |usd| nika_verb_invoke::McpPrice::new(usd, "https://example.test", "2026-12-04");
        for reading in [
            McpReading::Local,
            McpReading::DeclaredFree(price(0.0)),
            McpReading::Priced(price(0.1)),
            McpReading::Unpriced,
            McpReading::UnpricedRemote,
            McpReading::Unread(McpUnread::Unreadable),
        ] {
            assert!(
                mcp_dispatch_refusal("mcp:s/t", Some(&reading), Some(0.25)).is_none(),
                "{reading:?}"
            );
        }
        assert!(mcp_dispatch_refusal("nika:jq", None, Some(0.25)).is_none());
        assert!(mcp_dispatch_refusal("mcp:remote/t", Some(&unsound()), None).is_none());
    }

    /// A call the engine could not read has its own words and remedy, never
    /// the advice to run its server local; only a server it read and could not
    /// price gets that advice.
    #[test]
    fn an_unread_call_names_its_own_remedy() {
        let cases = [
            (McpUnread::NoPlane, "no MCP plane", "root workflow"),
            (
                McpUnread::NoReadings,
                "reads no cost",
                "McpPlane::with_readings",
            ),
            (
                McpUnread::UnknownServer,
                "names no such server",
                "nika mcp approve",
            ),
            (McpUnread::Unreadable, "could not be read", "mcp_pins.json"),
        ];
        for (unread, why, remedy) in cases {
            let words = unpriced_words(&McpReading::Unread(unread));
            assert!(words.0.contains(why), "{unread:?}: {words:?}");
            assert!(words.1.contains(remedy), "{unread:?}: {words:?}");
            assert!(!words.1.contains("run it local"), "{unread:?}: {words:?}");
            assert!(!words.1.contains("catalog entry"), "{unread:?}: {words:?}");
        }
        assert_eq!(
            unpriced_words(&McpReading::Unpriced),
            (STDIO_WHY, STDIO_REMEDY)
        );
    }

    /// Why a stdio server the engine read reads unpriced.
    const STDIO_WHY: &str = "the engine neither runs its server local, jailed with no network \
                             at all, nor holds a price for the tool";

    /// What a stdio server that reads unpriced is advised: a catalog binding
    /// that prices the tool, a local run, or no cap.
    const STDIO_REMEDY: &str = "Bind the server to a catalog entry that prices this tool \
                                (`\"catalog\": \"<id>\"` in `.nika/mcp_servers.json`), run it \
                                local (no `network` grant, on a host whose sandbox leaves no \
                                network at all: bubblewrap on Linux; the macOS seatbelt keeps \
                                loopback), or run without a cost cap";

    /// What a remote server that reads unpriced is advised: a catalog binding
    /// whose remotes include its URL, or no cap; never a local run.
    const REMOTE_REMEDY: &str = "Bind the server to a catalog entry whose remotes include its \
                                 URL and that prices this tool, or run without a cost cap";

    /// A remote server that reads unpriced is advised a catalog binding that
    /// names its URL, never a local run.
    #[test]
    fn a_remote_server_is_advised_a_binding_never_a_local_run() {
        assert_eq!(
            unpriced_words(&McpReading::UnpricedRemote),
            (
                "its server is a remote one, and the engine holds no price for the tool",
                REMOTE_REMEDY
            )
        );
    }
}
