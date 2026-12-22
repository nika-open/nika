// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(
    clippy::expect_used,
    reason = "a fixture that does not parse is a broken test"
)]

//! `permits.tools` is an ordered list: a `!` line denies, and the last line that matches a tool
//! decides (spec 02 §Tool whitelist, the reading an agent's `tools:` has). The check judges an
//! `invoke:`, an agent's list, a child under its caller's grants and the inferred block by it.

use nika_check::{CapabilityEscape, CheckReport, check, check_composed, infer_permits};
use nika_schema::raw::RawWorkflow;
use nika_schema::{ParseMode, parse, source::FileId};

fn workflow(yaml: &str) -> RawWorkflow {
    parse(yaml, FileId::new(0), ParseMode::Strict).expect("the fixture parses")
}

fn list(entries: &[&str]) -> String {
    serde_json::to_string(entries).expect("a list of strings")
}

/// One task that invokes `tool` under the grants `granted`.
fn invokes(granted: &[&str], tool: &str) -> String {
    let args = match tool {
        "nika:write" => ", args: { path: \"./out/a.txt\", content: \"x\" }",
        "nika:hash" => ", args: { content: \"abc\" }",
        "nika:decide" => ", args: { bundle: { policy: {} }, evidence: {} }",
        _ => "",
    };
    format!(
        "nika: invokes\npermits:\n  tools: {}\n  fs: {{ write: [\"./out/**\"] }}\ntasks:\n  \
         work:\n    invoke: {{ tool: \"{tool}\"{args} }}\n",
        list(granted)
    )
}

/// One agent whose list is `tools`, under the grants `granted`.
fn agent(granted: &[&str], tools: &[&str]) -> String {
    format!(
        "nika: agent\nmodel: mock/text\npermits:\n  tools: {}\n  fs: {{ read: [\"./**\"], write: \
         [\"./out/**\"] }}\ntasks:\n  work:\n    agent:\n      prompt: complete\n      tools: {}\n",
        list(granted),
        list(tools)
    )
}

fn tool_escapes(yaml: &str) -> Vec<CapabilityEscape> {
    (check(&workflow(yaml)).capability_escapes.into_iter())
        .filter(|escape| escape.category == "tools")
        .collect()
}

#[track_caller]
fn denied_by(yaml: &str, tool: &str, line: &str) -> CapabilityEscape {
    let escapes = tool_escapes(yaml);
    assert_eq!(escapes.len(), 1, "one refusal for `{tool}`: {escapes:?}");
    let detail = &escapes[0].detail;
    assert!(
        detail.contains(&format!("`{tool}`")) && detail.contains(&format!("`{line}`")),
        "the tool and the line that denies it: {detail}"
    );
    escapes[0].clone()
}

#[test]
fn a_denied_tool_is_refused_for_an_invoke() {
    for (granted, tool, line) in [
        (&["nika:*", "!nika:write"][..], "nika:write", "!nika:write"),
        (&["nika:write", "!nika:w*"], "nika:write", "!nika:w*"),
        (&["**", "!nika:**"], "nika:write", "!nika:**"),
        (&["*", "!*"], "nika:write", "!*"),
        (
            &["mcp:files/*", "!mcp:files/delete"],
            "mcp:files/delete",
            "!mcp:files/delete",
        ),
        (
            &["mcp:*/*", "!mcp:files/*"],
            "mcp:files/read",
            "!mcp:files/*",
        ),
    ] {
        let refused = denied_by(&invokes(granted, tool), tool, line);
        let fix = refused.fix.expect("a way out");
        assert!(
            !fix.contains(&format!("add \"{tool}\" to permits.tools")),
            "a grant is never the repair of a denial: {fix}"
        );
    }
}

/// The last line that matches decides, and a line that names another tool changes nothing.
#[test]
fn the_last_line_that_matches_decides() {
    for (granted, tool) in [
        (&["!nika:write", "nika:*"][..], "nika:write"),
        (&["nika:*", "!nika:*", "nika:write"], "nika:write"),
        (&["nika:*", "!nika:read"], "nika:write"),
        (&["mcp:files/*", "!mcp:files/delete"], "mcp:files/read"),
    ] {
        assert_eq!(tool_escapes(&invokes(granted, tool)), [], "{granted:?}");
    }
    denied_by(
        &invokes(&["!nika:write", "nika:*", "!nika:w*"], "nika:write"),
        "nika:write",
        "!nika:w*",
    );
}

/// A list with only `!` lines admits nothing, and a pure builtin it does not name still runs.
#[test]
fn a_list_of_denials_admits_nothing() {
    let escapes = tool_escapes(&invokes(&["!nika:read"], "nika:write"));
    assert_eq!(escapes.len(), 1, "{escapes:?}");
    assert_eq!(
        escapes[0].detail,
        "invoke tool `nika:write` is outside permits.tools"
    );
    assert_eq!(tool_escapes(&invokes(&["!nika:read"], "nika:hash")), []);
}

/// A pure builtin needs no grant, and a line that denies it denies it all the same.
#[test]
fn a_pure_builtin_the_author_denies_is_refused() {
    for (granted, tool, line) in [
        (&["nika:*", "!nika:hash"][..], "nika:hash", "!nika:hash"),
        (&["!nika:hash"], "nika:hash", "!nika:hash"),
        (&["nika:read", "!nika:*"], "nika:hash", "!nika:*"),
        (&["!**"], "nika:hash", "!**"),
        (&["!nika:decide"], "nika:decide", "!nika:decide"),
    ] {
        denied_by(&invokes(granted, tool), tool, line);
    }
    for granted in [
        &["!nika:*", "nika:hash"][..],
        &["!nika:h*", "nika:*"],
        &["!nika:jq"],
    ] {
        assert_eq!(
            tool_escapes(&invokes(granted, "nika:hash")),
            [],
            "{granted:?}"
        );
    }
}

/// An agent asks for every tool its list admits: a denied one is refused, unless its own list
/// denies it too.
#[test]
fn an_agent_list_is_read_against_the_denials() {
    let deny = &["nika:*", "!nika:write"][..];
    let refused = denied_by(&agent(deny, &["nika:*"]), "nika:*", "!nika:write");
    assert_eq!(
        refused.fix.as_deref(),
        Some("add \"!nika:write\" to the agent's `tools:`, after \"nika:*\"")
    );
    denied_by(
        &agent(deny, &["nika:read", "nika:write"]),
        "nika:write",
        "!nika:write",
    );
    denied_by(
        &agent(deny, &["!nika:write", "nika:*"]),
        "nika:*",
        "!nika:write",
    );
    denied_by(
        &agent(&["nika:*", "!nika:hash"], &["nika:hash"]),
        "nika:hash",
        "!nika:hash",
    );
    denied_by(
        &agent(&["mcp:*/*", "!mcp:files/*"], &["mcp:files/read"]),
        "mcp:files/read",
        "!mcp:files/*",
    );
    for (granted, tools) in [
        (deny, &["nika:*", "!nika:write"][..]),
        (deny, &["nika:*", "!nika:w*"]),
        (deny, &["nika:read", "nika:glob"]),
        (&["mcp:files/*", "!mcp:files/delete"], &["mcp:files/read"]),
        (&["nika:*", "!nika:*", "nika:read"], &["nika:read"]),
    ] {
        assert_eq!(
            tool_escapes(&agent(granted, tools)),
            [],
            "{granted:?} · {tools:?}"
        );
    }
}

/// `images.draw` runs `nika:image_generate`: a line that denies it refuses the draw.
#[test]
fn a_denied_image_builtin_refuses_the_draw() {
    let yaml = "nika: draw\nmodel: mock/text\npermits:\n  tools: [\"nika:*\", \
                \"!nika:image_generate\"]\ntasks:\n  work:\n    agent:\n      prompt: complete\n      \
                images: { draw: { model: openai/gpt-image-1 } }\n";
    denied_by(yaml, "nika:image_generate", "!nika:image_generate");
}

/// `--infer-permits` keeps each line that denies, and never grants what one denies.
#[test]
fn the_inferred_block_never_grants_a_denied_tool() {
    let inferred = |yaml: &str| infer_permits(&workflow(yaml));
    let deny = &["nika:*", "!nika:write"][..];
    let block = inferred(&invokes(deny, "nika:write"));
    assert!(
        !block.permits.allows_tool("nika:write"),
        "{}",
        block.to_yaml()
    );
    assert!(
        (block.notes.iter()).any(|n| n.contains("`work`") && n.contains("`!nika:write`")),
        "{:?}",
        block.notes
    );
    let wide = inferred(&agent(deny, &["nika:*", "!nika:write"]));
    assert_eq!(
        wide.permits.tools,
        Some(vec!["nika:*".to_owned(), "!nika:write".to_owned()])
    );
    let pure = inferred(&invokes(&["nika:write", "!nika:hash"], "nika:write"));
    assert_eq!(
        pure.permits.tools,
        Some(vec!["nika:write".to_owned(), "!nika:hash".to_owned()]),
        "a pure builtin needs no grant, so only the line denies it"
    );
    let ordered = inferred(&invokes(
        &["nika:*", "!nika:w*", "nika:write"],
        "nika:write",
    ));
    assert!(
        ordered.permits.allows_tool("nika:write"),
        "{}",
        ordered.to_yaml()
    );
}

const TARGET: &str = "./child.nika";

/// `parent` calls `child`, both given as (permits, …) text.
fn composed(parent: &str, child: &str) -> CheckReport {
    let parent =
        format!("nika: parent\n{parent}tasks:\n  call:\n    invoke: {{ workflow: '{TARGET}' }}\n");
    check_composed(&workflow(&parent), "main.nika", &mut |path| match path {
        "child.nika" => Ok(child.to_owned()),
        other => Err(format!("no fixture for {other}")),
    })
}

fn grants(tools: &[&str]) -> String {
    format!(
        "permits:\n  tools: {}\n  fs: {{ read: [\"./**\"], write: [\"./out/**\"] }}\n",
        list(tools)
    )
}

#[track_caller]
fn comp_002(report: &CheckReport) -> String {
    assert_eq!(report.composition.len(), 1, "{:?}", report.composition);
    assert_eq!(report.composition[0].code, "NIKA-COMP-002");
    report.composition[0].detail.clone()
}

/// A child runs inside its caller's grants: what the caller denies is refused, a pure builtin
/// included, and the refusal names the file and the line.
#[test]
fn a_child_never_calls_what_its_caller_denies() {
    for (caller, child, tool, line) in [
        (
            &["nika:*", "!nika:write"][..],
            &["nika:write"][..],
            "nika:write",
            "!nika:write",
        ),
        (
            &["nika:*", "!nika:write"],
            &["nika:*"],
            "nika:write",
            "!nika:write",
        ),
        (
            &["nika:*", "!nika:hash"],
            &["nika:*"],
            "nika:hash",
            "!nika:hash",
        ),
        (&["nika:*", "!nika:hash"], &[], "nika:hash", "!nika:hash"),
        (
            &["mcp:files/*", "!mcp:files/delete"],
            &["mcp:files/*"],
            "mcp:files/delete",
            "!mcp:files/delete",
        ),
    ] {
        let detail = comp_002(&composed(&grants(caller), &invokes(child, tool)));
        assert!(
            detail.contains(&format!("`{tool}`"))
                && detail.contains(&format!("`{line}`"))
                && detail.contains("`main.nika`"),
            "{detail}"
        );
        assert!(!detail.contains("add the intended grant"), "{detail}");
    }
}

/// What both files grant with the same denials keeps working, an agent's list included.
#[test]
fn the_same_denials_in_both_files_compose() {
    let deny = &["nika:*", "!nika:write"][..];
    for child in [
        invokes(deny, "nika:read"),
        invokes(&["nika:read"], "nika:read"),
        invokes(&["nika:*"], "nika:hash"),
        agent(deny, &["nika:*", "!nika:write"]),
        agent(deny, &["nika:read"]),
    ] {
        let report = composed(&grants(deny), &child);
        assert_eq!(report.composition, [], "{child}");
    }
    let refused = comp_002(&composed(&grants(deny), &agent(&["nika:*"], &["nika:*"])));
    assert!(refused.contains("`!nika:write`"), "{refused}");
}

/// A pure builtin needs no grant in either file (spec 01 §permits), whatever form each block has.
#[test]
fn a_child_that_only_computes_needs_no_grant() {
    let hash = |permits: &str| {
        format!(
            "nika: hash-child\n{permits}inputs:\n  text: {{ type: string, default: abc }}\ntasks:\n  \
             h:\n    invoke: {{ tool: \"nika:hash\", args: {{ content: \"${{{{ inputs.text }}}}\" }} \
             }}\n"
        )
    };
    let blocks = [
        "",
        "permits: {}\n",
        "permits: { tools: [] }\n",
        "permits: { tools: [\"nika:hash\"] }\n",
    ];
    for parent in blocks {
        for child in blocks {
            let report = composed(parent, &hash(child));
            assert_eq!(report.composition, [], "{parent:?} · {child:?}");
        }
    }
    let agent = "nika: child\nmodel: mock/text\npermits: {}\ntasks:\n  a:\n    agent: { prompt: go, \
                 tools: [\"nika:hash\", \"nika:done\"] }\n";
    assert_eq!(composed("permits: {}\n", agent).composition, []);
}

/// The exemption belongs to the call: a `nika:decide` that opens a file, or an agent that may
/// call one, still needs the grant.
#[test]
fn a_call_that_may_open_a_file_still_needs_the_grant() {
    let decide = |bundle: &str| {
        format!(
            "nika: child\npermits: {{ tools: [\"nika:decide\"], fs: {{ read: [\"./p.json\"] }} \
             }}\nconst: {{ p: ./p.json }}\ntasks:\n  d:\n    invoke: {{ tool: \"nika:decide\", args: \
             {{ bundle: {bundle}, evidence: {{}} }} }}\n"
        )
    };
    let parent = "permits: { fs: { read: [\"./p.json\"] } }\n";
    for bundle in ["./p.json", "\"${{ const.p }}\""] {
        let detail = comp_002(&composed(parent, &decide(bundle)));
        assert!(detail.contains("tool `nika:decide`"), "{detail}");
    }
    assert_eq!(composed(parent, &decide("{ policy: {} }")).composition, []);
    let agent = "nika: child\nmodel: mock/text\npermits: { tools: [\"nika:decide\"] }\ntasks:\n  \
                 a:\n    agent: { prompt: go, tools: [\"nika:decide\"] }\n";
    let detail = comp_002(&composed("permits: {}\n", agent));
    assert!(detail.contains("tool `nika:decide`"), "{detail}");
}
