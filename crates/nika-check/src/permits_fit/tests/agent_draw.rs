// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Spec 02 §Harness images `draw:` · spec 10: every call of the image tool the engine serves a
//! seat runs `nika:image_generate`, so an `images.draw` carries that builtin's `tools` effect.
//! `permits.tools` admits it by that id (a glob admits it), or the task is refused at check:
//! `NIKA-AUTH-006` under an absent block, `NIKA-SEC-004` outside a declared one.

use super::*;
use nika_schema::parser::{ParseMode, parse};
use nika_schema::source::FileId;

/// One seated `agent:` task `banner` whose `images:` holds a draw, under the `permits` lines
/// (`""` = no block).
fn drawn(permits: &str) -> RawWorkflow {
    let yaml = format!(
        "nika: drawn\nrun:\n  access: {{ via: claude-code, protocol: acp }}\n{permits}tasks:\n  \
         banner:\n    agent:\n      prompt: \"Draw a release banner\"\n      images:\n        \
         draw: {{ model: \"openai/gpt-image-2\" }}\n"
    );
    match parse(&yaml, FileId::new(0), ParseMode::Strict) {
        Ok(wf) => wf,
        Err(e) => panic!("the fixture must parse: {e}\n{yaml}"),
    }
}

fn codes(wf: &RawWorkflow) -> Vec<String> {
    (crate::check(wf).extra_conformance_codes().iter())
        .map(ToString::to_string)
        .collect()
}

/// Authority 069: no `permits:` block is zero authority, and the draw's tool escapes it.
#[test]
fn a_draw_under_an_absent_block_escapes_the_zero_boundary() {
    let wf = drawn("");
    let found = scan_escapes(&wf);
    assert_eq!(found.len(), 1, "{found:?}");
    let escape = &found[0];
    assert_eq!((escape.task.as_str(), escape.category), ("banner", "tools"));
    assert!(escape.undeclared, "absent block = zero authority");
    assert!(!escape.floor);
    assert_eq!(
        escape.detail,
        "agent `images.draw` tool `nika:image_generate` is outside permits.tools"
    );
    assert_eq!(
        escape.fix.as_deref(),
        Some("add \"nika:image_generate\" to permits.tools")
    );
    assert_eq!(codes(&wf), ["NIKA-AUTH-006"]);
}

/// Authority 070: a declared `permits.tools` that does not admit `nika:image_generate`
/// refuses the draw, and so does a declared block with no `tools:` at all.
#[test]
fn a_declared_tools_list_that_misses_the_builtin_refuses_the_draw() {
    for permits in [
        "permits:\n  tools: [\"nika:image_fx\"]\n",
        "permits: {}\n",
        "permits:\n  tools: [\"nika:image_fx\", \"nika:image_compose\"]\n",
    ] {
        let wf = drawn(permits);
        let found = scan_escapes(&wf);
        assert_eq!(found.len(), 1, "{permits}: {found:?}");
        assert!(!found[0].undeclared, "{permits}: a declared block");
        assert_eq!(found[0].category, "tools");
        assert_eq!(codes(&wf), ["NIKA-SEC-004"], "{permits}");
    }
}

/// Authority 071 and verbs-shape 042: the exact id and a glob that admits it both admit the
/// draw; no fs grant is needed without a `save:`.
#[test]
fn a_tools_entry_that_admits_the_builtin_admits_the_draw() {
    for permits in [
        "permits:\n  tools: [\"nika:image_generate\"]\n",
        "permits:\n  tools: [\"nika:**\"]\n",
        "permits:\n  tools: [\"nika:*\"]\n",
    ] {
        let wf = drawn(permits);
        assert!(scan_escapes(&wf).is_empty(), "{permits}");
        assert!(codes(&wf).is_empty(), "{permits}: {:?}", codes(&wf));
    }
}

/// The draw's escape is its own: the same seated agent without `draw:` asks for no tool.
#[test]
fn an_agent_without_a_draw_asks_for_no_tool() {
    let yaml = "nika: plain\nrun:\n  access: { via: claude-code, protocol: acp }\npermits: {}\n\
                tasks:\n  banner:\n    agent:\n      prompt: \"Describe a banner\"\n      images: \
                {}\n";
    let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("the fixture parses");
    assert!(scan_escapes(&wf).is_empty());
}
