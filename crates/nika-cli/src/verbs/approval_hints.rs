// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The `mcp-pins` advice the check door adds from the operator's approval record. A run reaches
//! an MCP server only while its approval is on record for the project (02 §MCP approval and
//! pins); `nika-check` reads the pins and no folder, so the door reads the record.

use std::collections::BTreeSet;
use std::path::Path;

use nika_check::Hint;
use nika_mcp::pin::PinVerdict;
use nika_runtime::guard_ledger::GuardHome;
use nika_schema::raw::{RawAction, RawWorkflow};

/// One `mcp-pins` hint per task and server whose named tool the project's pins hold (under the
/// registry's identity or a re-pointed one) but whose approval a run would not find on record,
/// the project at `root` and the operator's home `home` (`None`: not known). A tool the pins do
/// not hold is the static scan's own advice.
pub(crate) fn unrecorded_approval_hints(
    wf: &RawWorkflow,
    root: &Path,
    home: Option<&GuardHome>,
) -> Vec<Hint> {
    let mut advised = BTreeSet::new();
    let mut hints = Vec::new();
    for (task, server, tool) in named_mcp_tools(wf) {
        if !matches!(
            nika_mcp::pin::pinned_tool(root, &server, &tool),
            PinVerdict::Pinned { .. } | PinVerdict::Repointed
        ) || !advised.insert((task.clone(), server.clone()))
        {
            continue;
        }
        let Some(why) = nika_mcp::approvals::unrecorded(root, home, &server) else {
            continue;
        };
        hints.push(Hint::mcp_pins(
            &task,
            format!(
                "MCP server `{server}` is pinned in `.nika/mcp_pins.json`, but a run reaches it \
                 only while its approval is on record for this project, and {why}: `nika mcp \
                 approve {server}` records it again (a run refuses it, NIKA-MCP-006)"
            ),
        ));
    }
    hints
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

    /// A project whose registry names the stdio server `abench` and whose pins approve its tool
    /// `find`, with the operator's home beside it; removed on drop.
    struct Project(std::path::PathBuf);

    impl Project {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("nika-approval-hints-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("project/.nika")).expect("project");
            std::fs::create_dir_all(dir.join("home")).expect("home");
            let project = Self(std::fs::canonicalize(&dir).expect("canonical"));
            let identity = serde_json::json!({"command": "/bin/sh", "args": ["abench.sh"]});
            let registry = serde_json::json!({"mcp_servers_format": 1,
                "servers": {"abench": identity.clone()}});
            let schema = serde_json::json!({"type": "object"});
            let pin = nika_mcp::pin::McpToolDef::new("find", "Find", schema.clone()).pin_hash();
            let pins = serde_json::json!({"mcp_pins_format": 1, "servers": {"abench": {
                "identity": identity, "pinned_at": "2026-12-06T00:00:00Z",
                "tools": {"find": {"pin": pin, "description": "Find", "inputSchema": schema}}}}});
            let state = project.root().join(".nika");
            std::fs::write(state.join("mcp_servers.json"), registry.to_string()).expect("registry");
            std::fs::write(state.join("mcp_pins.json"), pins.to_string()).expect("pins");
            project
        }

        fn root(&self) -> std::path::PathBuf {
            self.0.join("project")
        }

        fn home(&self) -> GuardHome {
            GuardHome::at(&self.0.join("home")).expect("home")
        }

        fn hints(&self, tool: &str) -> Vec<Hint> {
            let yaml = format!("nika: w\ntasks:\n  t:\n    invoke:\n      tool: {tool}\n");
            let wf = nika_schema::parse(
                &yaml,
                nika_schema::FileId::new(0),
                nika_schema::ParseMode::Strict,
            )
            .expect("fixture parses");
            unrecorded_approval_hints(&wf, &self.root(), Some(&self.home()))
        }
    }

    impl Drop for Project {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_pinned_tool_whose_approval_is_not_on_record_is_advised_until_recorded() {
        let project = Project::new("record");
        let hints = project.hints("mcp:abench/find");
        assert_eq!(hints.len(), 1, "{hints:?}");
        assert_eq!((hints[0].kind, hints[0].task.as_str()), ("mcp-pins", "t"));
        assert!(
            hints[0]
                .advice
                .contains("no approval of it is on record for this project")
                && hints[0].advice.contains("`nika mcp approve abench`"),
            "{}",
            hints[0].advice
        );
        let registry = nika_mcp::client::ServerRegistry::read(&project.root()).expect("registry");
        nika_mcp::approvals::ApprovalRecorder::open(&project.root(), &project.home(), &registry)
            .expect("recorder")
            .record("abench", 1)
            .expect("recorded");
        assert!(project.hints("mcp:abench/find").is_empty());
    }

    /// A server re-pointed after its approval is advised with why, as the run refuses it.
    #[test]
    fn a_repointed_server_is_advised_with_why() {
        let project = Project::new("repointed");
        let registry = nika_mcp::client::ServerRegistry::read(&project.root()).expect("registry");
        nika_mcp::approvals::ApprovalRecorder::open(&project.root(), &project.home(), &registry)
            .expect("recorder")
            .record("abench", 1)
            .expect("recorded");
        let moved = serde_json::json!({"mcp_servers_format": 1,
            "servers": {"abench": {"command": "/bin/sh", "args": ["other.sh"]}}});
        std::fs::write(
            project.root().join(".nika/mcp_servers.json"),
            moved.to_string(),
        )
        .expect("re-pointed");
        let hints = project.hints("mcp:abench/find");
        assert_eq!(hints.len(), 1, "{hints:?}");
        assert!(
            hints[0]
                .advice
                .contains("its entry in `.nika/mcp_servers.json` changed since it was approved"),
            "{}",
            hints[0].advice
        );
    }

    #[test]
    fn a_tool_the_pins_do_not_approve_is_left_to_the_static_scan() {
        let project = Project::new("unpinned");
        assert!(project.hints("mcp:abench/other").is_empty());
        assert!(project.hints("mcp:elsewhere/find").is_empty());
    }
}
