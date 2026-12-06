// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Spec 02 §The cost of an MCP call, as a cost cap meets it. Each `mcp:` call
//! takes the reading the MCP plane gives it ([`McpReading`]: local, priced,
//! declared free or unpriced), and a cap refuses every call but a local one
//! and one whose price its reading holds, since it cannot bound it: a literal
//! `invoke:` refuses the run before any task ([`unpriced_mcp_cap_refusal`] ·
//! NIKA-1709, zero events, zero spend), and a call the run door did not judge
//! (a child run's, an embedder's) is refused before its request
//! ([`mcp_dispatch_refusal`] · NIKA-1704, nothing sent). A local and a
//! declared free call are admitted, a local one counted unpriced; a priced one
//! is admitted and counted at its price. The `agent:` loop's own refusal is
//! `NIKA-AGENT-008` (its verb).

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
/// `wf` that read unpriced (`reading`: the plane's reading of a tool, `None`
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
/// refusal's words when the call reads unpriced.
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

    /// The plane of the fixtures: `jailed` runs local, every other server
    /// reads unpriced.
    fn plane(tool: &str) -> Option<McpReading> {
        tool.starts_with("mcp:").then(|| {
            if tool.starts_with("mcp:jailed/") {
                McpReading::Local
            } else {
                McpReading::Unpriced
            }
        })
    }

    /// Under a cap the run door refuses a literal `mcp:` call that reads
    /// unpriced, naming its task and tool, and only that one; with no cap, or
    /// once a resumed journal settled the task, nothing is refused.
    #[test]
    fn a_literal_unpriced_mcp_call_refuses_the_run_under_a_cap() {
        let wf = workflow(TWO_SERVERS);
        let none = BTreeSet::new();
        let refusal = unpriced_mcp_cap_refusal(&wf, Some(1.0), &none, &plane)
            .expect("an unpriced call under a cap refuses");
        let RuntimeError::BudgetFloor { message } = &refusal else {
            panic!("the budget refusal (NIKA-1709), not {refusal:?}");
        };
        assert!(message.contains("task `far` (`mcp:remote/t`)"), "{message}");
        assert!(
            !message.contains("near"),
            "a local call is admitted: {message}"
        );
        assert!(message.contains("$1.000000"), "{message}");
        assert!(message.contains("`network` grant"), "the remedy: {message}");
        assert!(unpriced_mcp_cap_refusal(&wf, None, &none, &plane).is_none());
        let settled = BTreeSet::from(["far".to_owned()]);
        assert!(unpriced_mcp_cap_refusal(&wf, Some(1.0), &settled, &plane).is_none());
        // A plane that reads every server local or priced admits the run.
        let local = |tool: &str| tool.starts_with("mcp:").then_some(McpReading::Local);
        assert!(unpriced_mcp_cap_refusal(&wf, Some(0.0), &none, &local).is_none());
    }

    /// At dispatch, an unpriced `mcp:` call under a cap is refused with what
    /// the cap leaves; a local, priced or declared free call, any other tool
    /// and a run with no cap pass.
    #[test]
    fn an_unpriced_mcp_call_is_refused_before_its_request_under_a_cap() {
        let why = mcp_dispatch_refusal("mcp:remote/t", Some(&McpReading::Unpriced), Some(0.25))
            .expect("refused");
        assert!(why.contains("`mcp:remote/t` reads unpriced"), "{why}");
        assert!(why.contains("$0.250000 left"), "{why}");
        assert!(why.contains("Nothing was sent"), "{why}");
        let price =
            |usd| nika_verb_invoke::McpPrice::new(usd, "https://example.test", "2026-12-04");
        for reading in [
            McpReading::Local,
            McpReading::DeclaredFree(price(0.0)),
            McpReading::Priced(price(0.1)),
        ] {
            assert!(mcp_dispatch_refusal("mcp:s/t", Some(&reading), Some(0.25)).is_none());
        }
        assert!(mcp_dispatch_refusal("nika:jq", None, Some(0.25)).is_none());
        assert!(mcp_dispatch_refusal("mcp:remote/t", Some(&McpReading::Unpriced), None).is_none());
        // A price its reading cannot hold is refused as unpriced.
        assert!(
            mcp_dispatch_refusal(
                "mcp:s/t",
                Some(&McpReading::Priced(price(-1.0))),
                Some(0.25)
            )
            .is_some()
        );
    }

    /// A call the engine could not read is refused with why and its own
    /// remedy, never the advice to run its server local; only a server it
    /// read and could not price gets that advice.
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
            let words =
                mcp_dispatch_refusal("mcp:s/t", Some(&McpReading::Unread(unread)), Some(1.0))
                    .expect("an unread call is refused under a cap");
            assert!(words.contains(why), "{unread:?}: {words}");
            assert!(words.contains(remedy), "{unread:?}: {words}");
            assert!(!words.contains("run it local"), "{unread:?}: {words}");
            assert!(!words.contains("catalog entry"), "{unread:?}: {words}");
        }
        let stdio = mcp_dispatch_refusal("mcp:s/t", Some(&McpReading::Unpriced), Some(1.0))
            .expect("refused");
        assert_eq!(
            stdio,
            format!(
                "refused before the MCP request: `mcp:s/t` reads unpriced ({STDIO_WHY}), so \
                 --max-cost-usd ($1.000000 left) cannot bound its spend. {STDIO_REMEDY}. \
                 Nothing was sent."
            )
        );
        let wf = workflow(TWO_SERVERS);
        let unread = |tool: &str| {
            tool.starts_with("mcp:")
                .then_some(McpReading::Unread(McpUnread::NoPlane))
        };
        let refusal =
            unpriced_mcp_cap_refusal(&wf, Some(1.0), &BTreeSet::new(), &unread).expect("refused");
        let RuntimeError::BudgetFloor { message } = &refusal else {
            panic!("the budget refusal (NIKA-1709), not {refusal:?}");
        };
        assert!(
            message
                .contains("task `far` (`mcp:remote/t`) reads unpriced: this run has no MCP plane"),
            "{message}"
        );
        assert!(
            message.contains("task `near` (`mcp:jailed/t`)"),
            "{message}"
        );
        assert!(!message.contains("run it local"), "{message}");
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
    /// names its URL, never a local run, before its request and at the run
    /// door alike; a stdio server keeps its own advice.
    #[test]
    fn a_remote_server_is_advised_a_binding_never_a_local_run() {
        let at_dispatch =
            mcp_dispatch_refusal("mcp:hosted/t", Some(&McpReading::UnpricedRemote), Some(1.0))
                .expect("an unpriced remote call is refused under a cap");
        assert_eq!(
            at_dispatch,
            format!(
                "refused before the MCP request: `mcp:hosted/t` reads unpriced (its server is a \
                 remote one, and the engine holds no price for the tool), so --max-cost-usd \
                 ($1.000000 left) cannot bound its spend. {REMOTE_REMEDY}. Nothing was sent."
            )
        );
        let wf = workflow(TWO_SERVERS);
        let remote = |tool: &str| {
            tool.starts_with("mcp:").then(|| {
                if tool.starts_with("mcp:remote/") {
                    McpReading::UnpricedRemote
                } else {
                    McpReading::Unpriced
                }
            })
        };
        let refusal =
            unpriced_mcp_cap_refusal(&wf, Some(1.0), &BTreeSet::new(), &remote).expect("refused");
        let RuntimeError::BudgetFloor { message } = &refusal else {
            panic!("the budget refusal (NIKA-1709), not {refusal:?}");
        };
        let far = (message.lines())
            .find(|line| line.contains("task `far`"))
            .expect("the remote task's line");
        assert_eq!(
            far,
            format!(
                "  task `far` (`mcp:remote/t`) reads unpriced: its server is a remote one, and \
                 the engine holds no price for the tool. {REMOTE_REMEDY}."
            )
        );
        let near = (message.lines())
            .find(|line| line.contains("task `near`"))
            .expect("the stdio task's line");
        assert_eq!(
            near,
            format!("  task `near` (`mcp:jailed/t`) reads unpriced: {STDIO_WHY}. {STDIO_REMEDY}.")
        );
    }
}
