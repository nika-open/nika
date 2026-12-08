// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! An agent's whitelist glob fits `permits.tools` only inside one grant.

use nika_schema::parser::{ParseMode, parse};
use nika_schema::source::FileId;

fn tool_escapes(grant: &str, entry: &str) -> usize {
    let yaml = format!(
        "nika: agent-globs\nmodel: mock/text\npermits:\n  tools: [\"{grant}\"]\n  fs: {{ read: [data/**], write: [out/**] }}\ntasks:\n  work:\n    agent:\n      prompt: complete\n      tools: [\"{entry}\"]\n"
    );
    let wf = parse(&yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
    crate::check(&wf)
        .capability_escapes
        .iter()
        .filter(|escape| escape.category != "fs")
        .count()
}

#[test]
fn an_agent_glob_fits_only_inside_a_grant() {
    for (grant, entry) in [
        ("nika:*", "nika:read"),
        ("nika:*", "nika:*"),
        ("nika:**", "nika:connectome/*"),
        ("nika:**", "nika:**"),
        ("mcp:*/*", "mcp:files/*"),
        ("mcp:*/*", "mcp:*/read"),
        ("mcp:*/read", "mcp:files/read"),
    ] {
        assert_eq!(tool_escapes(grant, entry), 0, "{entry} within {grant}");
    }
    for (grant, entry) in [
        ("nika:*", "nika:**"),
        ("nika:*", "nika:connectome/*"),
        ("nika:connectome/*", "nika:**"),
        ("mcp:*/read", "mcp:*/*"),
        ("mcp:*/*", "mcp:files/**"),
    ] {
        assert_eq!(tool_escapes(grant, entry), 1, "{entry} beyond {grant}");
    }
}
