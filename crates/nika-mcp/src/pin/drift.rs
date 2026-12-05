// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The drift report: which pinned tools changed, appeared or vanished.

use nika_kernel::ai::text::shown;

use super::PINS_PATH;

/// One drifted tool: which of the pinned fields changed.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ToolDrift {
    /// The tool name.
    pub name: String,
    /// The `description` the server serves now differs from the approved one.
    pub description_changed: bool,
    /// The `inputSchema` the server serves now differs from the approved one.
    pub schema_changed: bool,
    /// The other listed fields of a remote tool that changed, by wire name
    /// (`title` · `outputSchema` · `annotations`); empty for a stdio tool.
    pub others_changed: Vec<&'static str>,
}

/// The full drift report for one server — the rug-pull diff an operator
/// reads before deciding to re-approve.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ServerDrift {
    /// The configured server name.
    pub server: String,
    /// Tools present at approval and now CHANGED (per-field detail).
    pub changed: Vec<ToolDrift>,
    /// Tools the server offers now that were never approved.
    pub added: Vec<String>,
    /// Tools approved then withdrawn (a call would now route elsewhere).
    pub removed: Vec<String>,
}

impl std::fmt::Display for ServerDrift {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(
            f,
            "MCP server `{}` drifted from its approved pins ({PINS_PATH})",
            self.server
        )?;
        for d in &self.changed {
            let mut fields: Vec<String> = Vec::new();
            if d.description_changed {
                fields.push("description changed".to_owned());
            }
            if d.schema_changed {
                fields.push("inputSchema changed".to_owned());
            }
            fields.extend((d.others_changed.iter()).map(|field| format!("{field} changed")));
            writeln!(f, "  ~ {} — {}", shown(&d.name), fields.join(" · "))?;
        }
        // A name may come from a lockfile written before names were vetted:
        // each is printed through the one fold, never raw.
        for name in &self.added {
            writeln!(f, "  + {} — new tool (unreviewed)", shown(name))?;
        }
        for name in &self.removed {
            writeln!(f, "  - {} — removed since approval", shown(name))?;
        }
        write!(
            f,
            "REFUSED: no tool from `{}` reaches the runtime until a human re-approves.\n  \
             if this change is expected: nika mcp approve {}\n  \
             if not: the server (or its supply chain) changed under you — investigate first",
            self.server, self.server
        )
    }
}
