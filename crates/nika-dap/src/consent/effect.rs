// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The effect level a record lets through (spec 10, standing consent (e)).

use nika_cap::{ExecPermit, Permits};
use serde::{Deserialize, Serialize};

/// The built-in tools that send something off the machine: a fetch, a notification, a model or
/// media call.
const SENDING_BUILTINS: [&str; 4] = [
    "nika:fetch",
    "nika:notify",
    "nika:image_generate",
    "nika:tts_generate",
];

/// The five effect levels, in ascending order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum EffectLevel {
    /// Reads only.
    ReadsOnly,
    /// Writes inside the project.
    WritesInside,
    /// Writes outside the project.
    WritesOutside,
    /// Sends out.
    SendsOut,
    /// Launches programs.
    LaunchesPrograms,
}

impl EffectLevel {
    /// The level's wire word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadsOnly => "reads_only",
            Self::WritesInside => "writes_inside",
            Self::WritesOutside => "writes_outside",
            Self::SendsOut => "sends_out",
            Self::LaunchesPrograms => "launches_programs",
        }
    }

    /// The level as a person reads it on the card.
    #[must_use]
    pub const fn said(self) -> &'static str {
        match self {
            Self::ReadsOnly => "reads only",
            Self::WritesInside => "writes inside the project",
            Self::WritesOutside => "writes outside the project",
            Self::SendsOut => "sends out",
            Self::LaunchesPrograms => "launches programs",
        }
    }

    /// Whether a record at this level keeps an expiry no person may remove (spec 10 (d)).
    #[must_use]
    pub fn keeps_its_expiry(self) -> bool {
        self >= Self::WritesOutside
    }
}

/// The highest level `permits` and the tasks it governs reach (spec 10 (e)); `None` when the
/// workflow has no `permits:` block, which no record may be granted for. `agent_on_a_seat`
/// says whether an `agent:` task runs on a seat (an application that brings tools of its own).
#[must_use]
pub fn effect_level(permits: Option<&Permits>, agent_on_a_seat: bool) -> Option<EffectLevel> {
    let permits = permits?;
    let launches = agent_on_a_seat || !matches!(permits.exec, None | Some(ExecPermit::No));
    if launches {
        return Some(EffectLevel::LaunchesPrograms);
    }
    if sends_out(permits) {
        return Some(EffectLevel::SendsOut);
    }
    let writes = permits
        .fs
        .as_ref()
        .map_or(&[][..], |fs| fs.write.as_slice());
    // The path laws' own reading: absolute, home-relative (`~`, `$HOME`, `${HOME}`) or a `..`
    // climb past the root.
    Some(
        if writes
            .iter()
            .any(|glob| nika_cap::path_leaves_workspace(glob))
        {
            EffectLevel::WritesOutside
        } else if writes.is_empty() {
            EffectLevel::ReadsOnly
        } else {
            EffectLevel::WritesInside
        },
    )
}

/// Any network grant, any `tools:` entry that may admit an `mcp:` tool (a glob included,
/// wherever its stars sit, and the entry `*`), or a built-in that sends.
fn sends_out(permits: &Permits) -> bool {
    let net = (permits.net.as_ref()).is_some_and(|net| !net.http.is_empty());
    let tools = permits.tools.as_deref().unwrap_or_default();
    let mcp = tools
        .iter()
        .any(|tool| nika_cap::tool_grant_may_reach_mcp(tool));
    let builtin = SENDING_BUILTINS
        .iter()
        .any(|name| permits.allows_tool(name));
    net || mcp || builtin
}
