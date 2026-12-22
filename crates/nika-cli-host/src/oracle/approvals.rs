// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The approval record a run reads, for the check doors. A run reaches an MCP server only while
//! its approval is on record for the project (02 §MCP approval and pins). This crate cannot read
//! the record (the crate that owns it depends on this one), so the binary that names both
//! installs a read-only lookup here, once, and every door that reads the project's files asks it.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use nika_check::Hint;
use nika_display::render::escape_controls;
use nika_schema::raw::{RawAction, RawWorkflow};

/// The code a run refuses an MCP call with when the project's pins cannot be trusted, whatever
/// its approval. The run's refusal opens with it, in brackets.
pub(super) const UNTRUSTED_PINS: &str = "NIKA-MCP-004";

/// Why a run would refuse `tool` of `server` for the project at `root` although the project's
/// pins hold it, its approval not being on record, or, when the pins cannot be trusted, the run's
/// own refusal, which opens with its code (`[NIKA-MCP-004] …`); `None` for a tool the pins do
/// not hold, an unregistered server, or an approval on record. It reads files only: it makes no
/// folder, writes nothing and contacts no server.
pub type ApprovalLookup = Arc<dyn Fn(&Path, &str, &str) -> Option<String> + Send + Sync>;

static LOOKUP: OnceLock<ApprovalLookup> = OnceLock::new();

/// Install the process's approval lookup. The first install holds; a later one is ignored and
/// returns `false`.
pub fn install_approval_lookup(lookup: ApprovalLookup) -> bool {
    LOOKUP.set(lookup).is_ok()
}

/// One `mcp-pins` hint per task and server whose named tool the project at `root` pins, but
/// whose approval a run would not find on record, and one per task and server whose pins cannot
/// be trusted, which carries that refusal's code, through the installed lookup. With no lookup
/// installed (a library, a test, an embedder) it adds nothing.
#[must_use]
pub fn approval_hints(wf: &RawWorkflow, root: &Path) -> Vec<Hint> {
    LOOKUP
        .get()
        .map_or_else(Vec::new, |lookup| hints_with(wf, root, lookup.as_ref()))
}

/// [`approval_hints`] through `lookup`.
pub(crate) fn hints_with(
    wf: &RawWorkflow,
    root: &Path,
    lookup: &(dyn Fn(&Path, &str, &str) -> Option<String> + Send + Sync),
) -> Vec<Hint> {
    let mut advised = BTreeSet::new();
    let mut hints = Vec::new();
    for (task, server, tool) in named_mcp_tools(wf) {
        if advised.contains(&(task.clone(), server.clone())) {
            continue;
        }
        let Some(why) = lookup(root, &server, &tool) else {
            continue;
        };
        hints.push(untrusted_pins(&task, &server, &why).unwrap_or_else(|| {
            Hint::mcp_pins(
                &task,
                format!(
                    "MCP server `{server}` is pinned in `.nika/mcp_pins.json`, but a run reaches \
                     it only while its approval is on record for this project, and {why}: `nika \
                     mcp approve {server}` records it again (a run refuses it, NIKA-MCP-006)"
                ),
            )
        }));
        advised.insert((task, server));
    }
    hints
}

/// The hint of pins that cannot be trusted, when `why` is the run's refusal of them: the cause in
/// its first line, and what repairs it, which `nika mcp approve` does not.
fn untrusted_pins(task: &str, server: &str, why: &str) -> Option<Hint> {
    let refusal = why
        .strip_prefix('[')?
        .strip_prefix(UNTRUSTED_PINS)?
        .strip_prefix(']')?;
    let cause = refusal.lines().next().unwrap_or_default().trim();
    let mut hint = Hint::mcp_pins(
        task,
        // The cause quotes the file.
        escape_controls(&format!(
            "a run refuses the tools of `{server}`, and `nika mcp approve` refuses too: {cause}. \
             Restore `.nika/mcp_pins.json` from version control, or delete it and approve every \
             server again"
        ))
        .into_owned(),
    );
    hint.code = Some(UNTRUSTED_PINS);
    Some(hint)
}

/// `(task, server, tool)` for each MCP tool a task names exactly: an `invoke:` target or an
/// `agent:` whitelist entry that is neither a glob nor an exclusion.
fn named_mcp_tools(wf: &RawWorkflow) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for task in &wf.tasks {
        let names: Vec<&str> = match &task.value.action {
            RawAction::Invoke(invoke) => invoke
                .tool()
                .map(|t| t.value.as_str())
                .into_iter()
                .collect(),
            RawAction::Agent(agent) => agent.tools.iter().map(|t| t.value.as_str()).collect(),
            _ => Vec::new(),
        };
        for name in names {
            let Some((server, tool)) = name.strip_prefix("mcp:").and_then(|n| n.split_once('/'))
            else {
                continue;
            };
            if !tool.contains('*') && !server.contains('*') {
                out.push((
                    task.value.id.value.clone(),
                    server.to_owned(),
                    tool.to_owned(),
                ));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workflow(body: &str) -> RawWorkflow {
        let yaml = format!("nika: w\ntasks:\n{body}");
        nika_schema::parse(
            &yaml,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses")
    }

    #[test]
    fn a_pinned_tool_off_the_record_is_advised_once_per_task_and_server() {
        let wf = workflow(
            "  find:\n    invoke:\n      tool: mcp:abench/find\n  look:\n    agent:\n      \
             prompt: go\n      tools: [\"mcp:abench/find\", \"mcp:abench/list\", \
             \"mcp:abench/*\"]\n",
        );
        let root = Path::new("/project");
        let seen = std::sync::Mutex::new(Vec::new());
        let lookup = |at: &Path, server: &str, tool: &str| {
            seen.lock()
                .expect("seen")
                .push((at.to_path_buf(), server.to_owned(), tool.to_owned()));
            (server == "abench")
                .then(|| "no approval of it is on record for this project".to_owned())
        };
        let hints = hints_with(&wf, root, &lookup);
        let rows: Vec<(&str, &str)> = hints.iter().map(|h| (h.kind, h.task.as_str())).collect();
        assert_eq!(rows, [("mcp-pins", "find"), ("mcp-pins", "look")]);
        assert!(
            hints[0]
                .advice
                .starts_with("MCP server `abench` is pinned in `.nika/mcp_pins.json`")
        );
        assert!(
            hints[0].advice.contains("`nika mcp approve abench`"),
            "{}",
            hints[0].advice
        );
        assert!(
            seen.lock()
                .expect("seen")
                .iter()
                .all(|(at, _, tool)| at == root && tool != "*"),
            "the root is the door's, and a glob is never asked"
        );
    }

    /// Pins that cannot be trusted are refused with another code, and no approval repairs them:
    /// the hint carries the code, the cause in one line and the two repairs that work.
    #[test]
    fn pins_that_cannot_be_trusted_are_said_with_their_own_code_and_repair() {
        let wf = workflow("  find:\n    invoke:\n      tool: mcp:abench/find\n");
        let hints = hints_with(&wf, Path::new("/p"), &|_: &Path, _: &str, _: &str| {
            Some(
                "[NIKA-MCP-004] the MCP pin lockfile cannot be trusted: not valid \u{1b}[2J \
                 JSON\n  file: /p/.nika/mcp_pins.json\n  then re-approve"
                    .to_owned(),
            )
        });
        let [hint] = hints.as_slice() else {
            unreachable!("one hint: {hints:?}");
        };
        assert_eq!(
            (hint.kind, hint.task.as_str(), hint.code),
            ("mcp-pins", "find", Some("NIKA-MCP-004"))
        );
        assert_eq!(
            hint.advice,
            "a run refuses the tools of `abench`, and `nika mcp approve` refuses too: the MCP pin \
             lockfile cannot be trusted: not valid \\u{1b}[2J JSON. Restore \
             `.nika/mcp_pins.json` from version control, or delete it and approve every server \
             again"
        );
    }

    #[test]
    fn a_lookup_with_nothing_to_say_adds_nothing() {
        let wf = workflow("  find:\n    invoke:\n      tool: mcp:abench/find\n");
        assert!(
            hints_with(&wf, Path::new("/project"), &|_: &Path, _: &str, _: &str| {
                None
            })
            .is_empty()
        );
    }
}
