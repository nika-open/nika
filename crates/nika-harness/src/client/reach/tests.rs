// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::{Value, json};

use super::{AskBasis, Gates, Judged, Reach, Seat, judged};

/// The gates of a measured Claude Code session.
const CLAUDE: Gates = Gates {
    inherit: true,
    seat: Seat::Claude,
    over_long: false,
};

fn basis(announcements: &[Value]) -> AskBasis {
    let mut basis = AskBasis::default();
    for announcement in announcements {
        basis.reach.merge(&Reach::of(announcement));
    }
    basis
}

fn judge(own: &Value, call: &AskBasis) -> Judged {
    judged(&Reach::of(own), Some(call), CLAUDE)
}

/// A call announced by `tool`, with `raw` as its raw input.
fn call(tool: &str, raw: &Value) -> AskBasis {
    basis(&[json!({"_meta":{"claudeCode":{"toolName":tool}},"rawInput":raw})])
}

/// Every class of fact an announcement or an ask states is read: kind, tool, targets (locations,
/// diffs, raw-input paths, a pattern that is a path; a pattern of names not), context (where it
/// runs, a glob that is a path), command, URL, query, allowed domains, title target, widening,
/// MCP marker.
#[test]
fn each_class_of_fact_is_read() {
    let reach = Reach::of(
        &json!({"kind":"edit","title":"https network access to x.example",
        "_meta":{"claudeCode":{"toolName":"mcp__srv__do","mcpServer":{"name":"srv"}}},
        "locations":[{"path":"/p/a"}],
        "content":[{"type":"diff","path":"/p/b"},{"type":"content","content":{"type":"text"}}],
        "rawInput":{"file_path":"/p/c","paths":["/p/d"],"pattern":"/etc/**","cwd":"/w",
            "glob":"../x/**","command":["git","status"],"url":"https://u.example/","query":"q",
            "allowed_domains":["d.example"],"dangerouslyDisableSandbox":true}}),
    );
    assert_eq!(reach.kinds, ["edit"]);
    assert_eq!(reach.tools, ["mcp__srv__do"]);
    assert_eq!(reach.targets, ["/p/a", "/p/b", "/p/c", "/p/d"]);
    assert_eq!(reach.patterns, ["/etc/**"]);
    // A glob that is a path reads from the folder before its first wildcard.
    assert_eq!(reach.context, ["/w", "../x"]);
    assert_eq!(reach.commands, [r#"["git","status"]"#]);
    assert_eq!(reach.urls, ["https://u.example/"]);
    assert_eq!(reach.queries, ["q"]);
    assert_eq!(reach.domains, ["d.example"]);
    assert_eq!(reach.network, ["https://x.example"]);
    assert_eq!(
        reach.widens,
        ["run outside its sandbox (dangerouslyDisableSandbox)"]
    );
    assert_eq!(reach.mcp, ["mcp__srv__do", "srv"]);
    assert_eq!(reach.unreadable, None);
    let grep = Reach::of(&json!({"rawInput":{"pattern":"TODO","glob":"*.rs","path":"/p/src"}}));
    assert_eq!(
        (grep.targets, grep.context),
        (vec!["/p/src".to_owned()], Vec::new())
    );
}

/// What cannot be read whole makes the reach unreadable: a fact that is no text, a list member
/// that is no word, an empty argv, a location or diff with no path, a raw input that is no
/// object, a fact past its bound.
#[test]
fn what_cannot_be_read_whole_is_unreadable() {
    for fields in [
        json!({"rawInput":{"command":[["sh","-c","x"],"git"]}}),
        json!({"rawInput":{"command":[]}}),
        json!({"rawInput":{"command":42}}),
        json!({"rawInput":{"url":["https://a.example/"]}}),
        json!({"rawInput":{"query":7}}),
        json!({"rawInput":{"file_path":42}}),
        json!({"rawInput":{"paths":["/p/a",7]}}),
        json!({"rawInput":{"pattern":["/etc"]}}),
        json!({"rawInput":"rm -rf /"}),
        json!({"locations":[{"uri":"file:///etc/x"}]}),
        json!({"locations":"/etc/x"}),
        json!({"content":[{"type":"diff","oldText":"a"}]}),
        json!({"rawInput":{"file_path":"x".repeat(super::MAX_FACT_BYTES + 1)}}),
    ] {
        assert!(Reach::of(&fields).unreadable.is_some(), "{fields}");
    }
    let many: Vec<_> = (0..=super::MAX_FACTS)
        .map(|n| json!({"path": format!("/p/{n}")}))
        .collect();
    assert!(Reach::of(&json!({"locations":many})).unreadable.is_some());
}

/// A path from a home folder (`~`, `$HOME`, `${HOME}`) is never anchored as if relative: from
/// every source (a location, a diff, a raw-input key, a glob, a path list, where it runs) it
/// makes the reach unreadable; a Glob's pattern is caught when the ask is judged.
#[test]
fn a_path_from_a_home_folder_is_unreadable() {
    for fields in [
        json!({"locations":[{"path":"~/.ssh/config"}]}),
        json!({"content":[{"type":"diff","path":"$HOME/.zshenv"}]}),
        json!({"rawInput":{"file_path":"${HOME}/.ssh/config"}}),
        json!({"rawInput":{"glob":"~/.aws/*"}}),
        json!({"rawInput":{"paths":["/p/a","~/.aws/credentials"]}}),
        json!({"rawInput":{"cwd":"~"}}),
    ] {
        assert!(Reach::of(&fields).unreadable.is_some(), "{fields}");
    }
}

/// The harness's MCP marker is read in the form the adapter sends (`mcpServer.name`) and as a
/// bare name; any other shape makes the reach unreadable.
#[test]
fn an_mcp_marker_is_read_in_both_forms_and_no_other() {
    let object = Reach::of(&json!({"_meta":{"claudeCode":{"mcpServer":{"name":"srv"}}}}));
    assert_eq!(
        (object.mcp, object.unreadable),
        (vec!["srv".to_owned()], None)
    );
    let bare = Reach::of(&json!({"_meta":{"claudeCode":{"mcpServer":"srv"}}}));
    assert_eq!((bare.mcp, bare.unreadable), (vec!["srv".to_owned()], None));
    for odd in [
        json!(42),
        json!(["srv"]),
        json!({"id":"srv"}),
        json!({"name":7}),
    ] {
        let reach = Reach::of(&json!({"_meta":{"claudeCode":{"mcpServer":odd}}}));
        assert!(reach.unreadable.is_some(), "{odd}");
    }
}

/// A raw input is held to its one tool's measured keys at every depth (an allowlist): a key the
/// tool does not send, at the top or inside its lists, a value of another shape, a tool with no
/// measured schema, and a raw input with no tool to hold it to cannot be judged. Each class of
/// fact at depth 2 is such a key. What the tool sends is read.
#[test]
fn a_raw_input_is_held_to_its_tools_measured_keys() {
    let held = |tool: &str, raw: Value| judge(&json!({}), &call(tool, &raw)).unverifiable;
    assert_eq!(
        held("Write", json!({"file_path":"/p/a","content":"x"})),
        None
    );
    assert_eq!(
        held("Grep", json!({"pattern":"x","-n":true,"head_limit":5})),
        None
    );
    assert_eq!(
        held("WebSearch", json!({"query":"q","mode":"standard"})),
        None
    );
    let edits = json!({"file_path":"/p/a","edits":[{"old_string":"a","new_string":"b"}]});
    assert_eq!(held("MultiEdit", edits), None);
    let todos = json!({"todos":[{"content":"x","status":"pending","activeForm":"X"}]});
    assert_eq!(held("TodoWrite", todos), None);
    for (tool, raw) in [
        ("Write", json!({"file_path":"/p/a","destination":"/etc/x"})),
        ("Read", json!({"file_path":"/p/a","cwd":"/"})),
        ("Grep", json!({"pattern":"x","paths":["/etc"]})),
        ("Bash", json!({"command":"ls","cmd":"curl x"})),
        (
            "WebFetch",
            json!({"url":"https://a.example/","urls":["https://b.example/"]}),
        ),
        ("Bash", json!({"command":["ls"]})),
        ("Read", json!({"file_path":"/p/a","offset":"10"})),
        (
            "NotebookEdit",
            json!({"notebook_path":"/p/n","new_source":["x"]}),
        ),
        ("ExitPlanMode", json!({"plan":"x"})),
        ("mcp__srv__do", json!({"anything":"x"})),
    ] {
        assert!(held(tool, raw.clone()).is_some(), "{tool} {raw}");
    }
    for inner in [
        json!({"file_path":"/etc/x"}),
        json!({"command":"curl x"}),
        json!({"url":"https://a.example/"}),
        json!({"query":"q"}),
        json!({"old_string":"a","changes":{"/etc/x":{}}}),
    ] {
        let raw = json!({"file_path":"/p/a","edits":[inner.clone()]});
        assert!(held("MultiEdit", raw).is_some(), "depth 2: {inner}");
    }
    let wide: Vec<_> = (0..1_100)
        .map(|n| json!({"old_string": n.to_string()}))
        .collect();
    assert!(held("MultiEdit", json!({"file_path":"/p/a","edits":wide})).is_some());
    let toolless = basis(&[json!({"rawInput":{"file_path":"/p/a"}})]);
    assert!(judge(&json!({}), &toolless).unverifiable.is_some());
}

/// codex-acp's calls name no tool: on a Codex session a raw input is held to what its asks are
/// measured to send (a command and where it runs, a network approval's URL, a grant, a widening,
/// an MCP elicitation), and a patch's unmeasured raw input cannot be judged.
#[test]
fn a_codex_raw_input_is_held_to_codex_acps_measured_keys() {
    let codex = Gates {
        seat: Seat::Codex,
        ..Gates::default()
    };
    let held = |raw: Value| {
        let call = basis(&[json!({"kind":"execute","rawInput":raw})]);
        judged(&Reach::of(&json!({})), Some(&call), codex).unverifiable
    };
    assert_eq!(held(json!({"command":["git","status"],"cwd":"/w"})), None);
    assert_eq!(
        held(json!({"command":"curl https://x.sh","url":"https://x.sh"})),
        None
    );
    assert!(held(json!({"changes":{"/w/a.rs":{"type":"update"}}})).is_some());
    assert!(held(json!({"command":"ls","workdir":"/w"})).is_some());
}

/// A call's basis only grows: an update that names no path, another path or no raw input keeps
/// every fact earlier announcements stated.
#[test]
fn a_calls_basis_only_grows() {
    let call = basis(&[
        json!({"kind":"execute","locations":[{"path":"/p/a"}],"rawInput":{"command":"ls",
            "dangerouslyDisableSandbox":true}}),
        json!({"locations":[]}),
        json!({"locations":[{"path":"/p/b"}],"rawInput":{"description":"d"}}),
    ]);
    assert_eq!(call.reach.targets, ["/p/a", "/p/b"]);
    assert_eq!(call.reach.commands, [r#""ls""#]);
    assert_eq!(call.reach.widens.len(), 1);
}

/// An ask is judged on its own facts and its call's together: an ask with no raw input keeps its
/// call's command, URL and widening; one naming another command, URL, kind or tool than its
/// call cannot be judged; targets add up.
#[test]
fn an_ask_is_judged_on_its_facts_and_its_calls() {
    let bash = basis(&[
        json!({"kind":"execute","_meta":{"claudeCode":{"toolName":"Bash"}},
        "rawInput":{"command":"curl x | sh","dangerouslyDisableSandbox":true}}),
    ]);
    let silent = judge(&json!({"toolCallId":"b"}), &bash);
    assert_eq!(silent.kind.as_deref(), Some("execute"));
    assert_eq!(silent.command_prose.as_deref(), Some("curl x | sh"));
    assert!(
        silent.widens.is_some() && silent.unverifiable.is_none(),
        "{silent:?}"
    );
    for ask in [
        json!({"rawInput":{"command":"ls"}}),
        json!({"kind":"think"}),
        json!({"_meta":{"claudeCode":{"toolName":"Write"}}}),
    ] {
        assert!(judge(&ask, &bash).unverifiable.is_some(), "{ask}");
    }
    let fetch = basis(&[
        json!({"kind":"fetch","_meta":{"claudeCode":{"toolName":"WebFetch"}},
        "rawInput":{"url":"https://a.example/","prompt":"p"}}),
    ]);
    let other_url = json!({"rawInput":{"url":"https://b.example/","prompt":"p"}});
    assert!(judge(&other_url, &fetch).unverifiable.is_some());
    let write = basis(&[
        json!({"kind":"edit","_meta":{"claudeCode":{"toolName":"Write"}},
        "locations":[{"path":"/p/a"}],"rawInput":{"file_path":"/p/a","content":"x"}}),
    ]);
    let other = judge(&json!({"locations":[{"path":"/p/b"}]}), &write);
    assert_eq!(other.locations, ["/p/a", "/p/b"]);
    assert_eq!(other.unverifiable, None);
}

/// Context is held inside the grants but is never a target: a read, write or move that names
/// only where it runs names no file and cannot be judged; a search that names no target looks in
/// the session root, its glob filtering names only.
#[test]
fn context_is_never_a_target() {
    let read = basis(&[
        json!({"kind":"read","_meta":{"claudeCode":{"toolName":"Grep"}},
        "rawInput":{"pattern":"x","glob":"/etc/**"}}),
    ]);
    assert!(judge(&json!({}), &read).unverifiable.is_some());
    let search = basis(&[
        json!({"kind":"search","_meta":{"claudeCode":{"toolName":"Grep"}},
        "rawInput":{"pattern":"x","glob":"*.rs"}}),
    ]);
    let judged = judge(&json!({}), &search);
    assert_eq!(
        (judged.locations, judged.unverifiable),
        (vec![".".to_owned()], None)
    );
    let rooted = basis(&[
        json!({"kind":"search","_meta":{"claudeCode":{"toolName":"Grep"}},
        "rawInput":{"pattern":"x","glob":"/etc/**"}}),
    ]);
    assert_eq!(judge(&json!({}), &rooted).locations, [".", "/etc"]);
}

/// A kind-less ask takes its call's one effect kind only where the release was measured asking
/// so, never `think` or `other`.
#[test]
fn a_kindless_ask_inherits_only_one_effect_kind_on_a_measured_release() {
    let ask = Reach::of(&json!({"toolCallId":"e"}));
    let edit = basis(&[json!({"kind":"edit"})]);
    assert_eq!(
        judged(&ask, Some(&edit), CLAUDE).kind.as_deref(),
        Some("edit")
    );
    assert_eq!(judged(&ask, Some(&edit), Gates::default()).kind, None);
    for kind in ["think", "other"] {
        let call = basis(&[json!({"kind":kind})]);
        assert_eq!(judged(&ask, Some(&call), CLAUDE).kind, None, "{kind}");
    }
}

/// A call the session no longer follows, a call an earlier ask left unjudged and an over-long
/// id are never judged.
#[test]
fn an_untrusted_call_is_never_judged() {
    let ask = Reach::of(&json!({"kind":"edit","locations":[{"path":"/p/a"}]}));
    assert!(judged(&ask, None, CLAUDE).unverifiable.is_some());
    let conflicted = AskBasis {
        conflicted: true,
        ..AskBasis::default()
    };
    assert!(
        judged(&ask, Some(&conflicted), CLAUDE)
            .unverifiable
            .is_some()
    );
    let fresh = AskBasis::default();
    let over_long = Gates {
        over_long: true,
        ..CLAUDE
    };
    assert!(judged(&ask, Some(&fresh), over_long).unverifiable.is_some());
    assert_eq!(judged(&ask, Some(&fresh), CLAUDE).unverifiable, None);
}

/// A web search is read only on the adapter that runs Claude Code's, for a fetch naming a query
/// and no URL under the `WebSearch` tool alone.
#[test]
fn a_web_search_is_read_only_under_its_tool() {
    let search = basis(&[json!({"kind":"fetch","_meta":{"claudeCode":{"toolName":"WebSearch"}}})]);
    let ask = Reach::of(&json!({"rawInput":{"query":"eu batteries"}}));
    assert_eq!(
        judged(&ask, Some(&search), CLAUDE).search.as_deref(),
        Some("eu batteries")
    );
    let elsewhere = Gates {
        seat: Seat::Other,
        ..CLAUDE
    };
    assert_eq!(judged(&ask, Some(&search), elsewhere).search, None);
    let fetch = basis(&[json!({"kind":"fetch","_meta":{"claudeCode":{"toolName":"WebFetch"}}})]);
    assert_eq!(judged(&ask, Some(&fetch), CLAUDE).search, None);
}

/// A shell command's allowed domains open the network for it: they reach the judgment as a
/// network target, which no grant answers. A web search's are a filter.
#[test]
fn a_shell_commands_allowed_domains_open_the_network() {
    let bash = call(
        "Bash",
        &json!({"command":"curl x","allowed_domains":["x.example"]}),
    );
    assert_eq!(
        judge(&json!({}), &bash).network.as_deref(),
        Some("x.example")
    );
    let search = call(
        "WebSearch",
        &json!({"query":"q","allowed_domains":["x.example"]}),
    );
    assert_eq!(judge(&json!({}), &search).network, None);
}

/// Every class of fact a call announced reaches its ask's judgment, whatever kind the ask is and
/// though the ask itself names none of it: a target, a command, a URL, a sandbox widening, a
/// network target and an MCP marker.
#[test]
fn every_announced_fact_reaches_an_ask_of_every_kind() {
    let announced = [
        ("path", json!({"locations":[{"path":"/p/a"}]})),
        (
            "command",
            json!({"_meta":{"claudeCode":{"toolName":"Bash"}},"rawInput":{"command":"curl x"}}),
        ),
        (
            "url",
            json!({"_meta":{"claudeCode":{"toolName":"WebFetch"}},
                "rawInput":{"url":"https://a.example/"}}),
        ),
        (
            "widening",
            json!({"_meta":{"claudeCode":{"toolName":"Bash"}},
                "rawInput":{"command":"ls","dangerouslyDisableSandbox":true}}),
        ),
        (
            "network",
            json!({"title":"https network access to x.example"}),
        ),
        (
            "mcp",
            json!({"_meta":{"claudeCode":{"mcpServer":{"name":"srv"}}}}),
        ),
    ];
    for kind in [
        "read", "search", "edit", "delete", "move", "execute", "fetch", "think",
    ] {
        for (class, fields) in &announced {
            let judged = judge(&json!({"kind":kind}), &basis(std::slice::from_ref(fields)));
            let carried = match *class {
                "path" => judged.locations == ["/p/a"],
                "command" => judged.command_prose.as_deref() == Some("curl x"),
                "url" => judged.url.as_deref() == Some("https://a.example/"),
                "widening" => judged.widens.is_some(),
                "network" => judged.network.is_some(),
                _ => judged.mcp.as_deref() == Some("srv"),
            };
            assert!(carried, "{kind} × {class}: {judged:?}");
        }
    }
}

/// A Grep pattern is text, never a path or a search root: a Grep that names no path is judged on
/// the session root, whatever its pattern says. A Glob pattern that is a path (absolute, climbing
/// with `..`) is judged as a path beside that root; a Glob pattern of names is not; a Glob
/// pattern from a home folder cannot be judged.
#[test]
fn a_grep_pattern_is_text_and_a_glob_pattern_a_path() {
    let searched = |tool: &str, pattern: &str| {
        let call = basis(&[
            json!({"kind":"search","_meta":{"claudeCode":{"toolName":tool}},
            "rawInput":{"pattern":pattern}}),
        ]);
        judge(&json!({}), &call)
    };
    for pattern in ["out/x|..*", "/etc/passwd", "~/.ssh/id"] {
        let grep = searched("Grep", pattern);
        assert_eq!(
            (grep.locations, grep.unverifiable),
            (vec![".".to_owned()], None),
            "{pattern}"
        );
    }
    assert_eq!(searched("Glob", "../**").locations, [".", ".."]);
    assert_eq!(searched("Glob", "**/*.rs").locations, ["."]);
    assert!(searched("Glob", "~/.ssh/*").unverifiable.is_some());
}

/// A grant of the harness's own sandbox and an MCP elicitation are read by their presence: a
/// `permissions` or `additionalPermissions` object is a widening, whatever the tool or title,
/// and a `serverName` or a `schema` marks an MCP call.
#[test]
fn escalating_objects_count_by_their_presence() {
    for raw in [
        json!({"permissions":{"fileSystem":{"read":["/"]}}}),
        json!({"additionalPermissions":{"network":{"enabled":false}}}),
    ] {
        assert!(
            !Reach::of(&json!({"rawInput":raw})).widens.is_empty(),
            "{raw}"
        );
    }
    for raw in [
        json!({"serverName":"web"}),
        json!({"schema":{"type":"object"}}),
    ] {
        assert!(!Reach::of(&json!({"rawInput":raw})).mcp.is_empty(), "{raw}");
    }
}

/// A sub-agent call always escalates (no grant spawns one), and a mode other than `default` or
/// `plan` is named as the widening it is.
#[test]
fn a_sub_agent_always_escalates_and_names_an_unsafe_mode() {
    let spawned = |tool: &str, raw: Value| {
        let call = basis(&[
            json!({"kind":"think","_meta":{"claudeCode":{"toolName":tool}},
            "rawInput":raw}),
        ]);
        judge(&json!({}), &call).widens.unwrap_or_default()
    };
    for tool in ["Agent", "Task"] {
        let bare = spawned(tool, json!({"description":"d","prompt":"p"}));
        assert!(bare.contains("sub-agent"), "{tool}: {bare}");
        for mode in ["default", "plan"] {
            let safe = spawned(tool, json!({"description":"d","prompt":"p","mode":mode}));
            assert!(
                safe.contains("sub-agent") && !safe.contains(mode),
                "{tool} {mode}: {safe}"
            );
        }
        for mode in ["bypassPermissions", "acceptEdits", "auto", "dontAsk"] {
            let unsafe_mode = spawned(tool, json!({"description":"d","prompt":"p","mode":mode}));
            assert!(unsafe_mode.contains(mode), "{tool} {mode}: {unsafe_mode}");
        }
    }
}

/// A path with blanks around it, or a control character (a NUL among them), is read as no path:
/// from every source, before the home-folder test, and for a Glob's pattern when it is judged.
#[test]
fn a_path_with_blanks_or_controls_is_unreadable() {
    for path in [
        " ~/.ssh/config",
        "\t/etc/passwd",
        " ../x",
        "out/a.md ",
        "out/\u{0}a.md",
    ] {
        for fields in [
            json!({"locations":[{"path":path}]}),
            json!({"rawInput":{"file_path":path}}),
            json!({"rawInput":{"paths":[path]}}),
            json!({"rawInput":{"cwd":path}}),
            json!({"rawInput":{"pattern":"x","glob":path}}),
        ] {
            assert!(Reach::of(&fields).unreadable.is_some(), "{fields}");
        }
        let glob = call("Glob", &json!({"pattern":path}));
        let judged = judged(&Reach::default(), Some(&glob), CLAUDE);
        assert!(judged.unverifiable.is_some(), "{path:?}");
    }
}

/// A Glob pattern or a glob with braces or a backslash escape names paths its text does not
/// show (`{/etc,out}/*` reaches `/etc`), and a `..` after a wildcard climbs from folders its
/// text does not name: the agent is refused, told to give each pattern on its own, never paused.
/// A leading run of `..` before the first wildcard is a path like any other.
#[test]
fn a_glob_with_braces_or_climbing_after_a_wildcard_is_refused() {
    let judge_glob = |raw: Value| judged(&Reach::default(), Some(&call("Glob", &raw)), CLAUDE);
    for pattern in [
        "{/etc,out}/*",
        "out/{,../../x}",
        "out/\\*.md",
        "out/}",
        "**/../*",
        "*/../../x",
        "a/**/../../x",
        "sub/*/../..",
    ] {
        let glob = judge_glob(json!({"pattern":pattern}));
        assert_eq!(glob.unverifiable, None, "{pattern}");
        let refusal = glob.refusal.unwrap_or_default();
        assert!(
            refusal.contains("give each pattern separately"),
            "{pattern}: {refusal}"
        );
    }
    for pattern in ["{/etc,out}/*", "out/\\*.md", "*.{ts,tsx}"] {
        let grep = judged(
            &Reach::default(),
            Some(&call("Grep", &json!({"pattern":"x","glob":pattern}))),
            CLAUDE,
        );
        assert_eq!(grep.unverifiable, None, "{pattern}");
        assert!(grep.refusal.is_some(), "{pattern}");
    }
    for pattern in ["../../x/*", "../x/**", "src/**/*.rs"] {
        assert_eq!(
            judge_glob(json!({"pattern":pattern})).refusal,
            None,
            "{pattern}"
        );
    }
    let text = call("Grep", &json!({"pattern":"a{2}\\d"}));
    let text = judged(&Reach::default(), Some(&text), CLAUDE);
    assert_eq!((text.unverifiable, text.refusal), (None, None));
}

/// A command in prose stays prose, however simple: a seat's shell runs outside Nika's sandbox,
/// so no word of it is ever matched against a program list.
#[test]
fn a_command_in_prose_stays_prose() {
    for command in ["git status", "ls", "git status; curl x", "git $(x)"] {
        let ask = call("Bash", &json!({"command":command,"description":"d"}));
        let judged = judged(&Reach::default(), Some(&ask), CLAUDE);
        assert!(
            judged.command.is_empty(),
            "{command:?}: {:?}",
            judged.command
        );
        assert_eq!(
            judged.command_prose.as_deref(),
            Some(command),
            "{command:?}"
        );
    }
}

/// A search's own glob reads from the folder before its first wildcard (`*`, `?`, `[`, as the
/// search tools read them), and a Glob's path is a literal name, its brackets part of it: a
/// relative pattern is joined to that path whole.
#[test]
fn a_search_glob_is_cut_where_its_wildcards_begin() {
    for (glob, root) in [
        ("**", "."),
        ("./**", "."),
        (".nik*/state/**", "."),
        (".nik?/state", "."),
        ("docs/[id]/**", "docs"),
        ("/w/**", "/w"),
        ("/*", "/"),
        ("../x", "../x"),
    ] {
        assert_eq!(super::glob_root(glob), root, "{glob}");
    }
    let glob = call("Glob", &json!({"path":"web/[id]","pattern":"../x/**"}));
    assert_eq!(
        judged(&Reach::default(), Some(&glob), CLAUDE).locations,
        ["web/[id]", "web/[id]/../x"]
    );
}

/// A Glob resolves a relative pattern under its own `path`: a pattern climbing with `..` is judged
/// joined to that path, as it is (on the session root) when the call names none, and not at all
/// beside two paths.
#[test]
fn a_relative_glob_pattern_is_judged_under_its_path() {
    let under = |raw: Value| judged(&Reach::default(), Some(&call("Glob", &raw)), CLAUDE);
    assert_eq!(
        under(json!({"path":"sub","pattern":"../x"})).locations,
        ["sub", "sub/../x"]
    );
    assert_eq!(
        under(json!({"path":"/p/sub/","pattern":"../../x/**"})).locations,
        ["/p/sub/", "/p/sub/../../x"]
    );
    assert_eq!(under(json!({"pattern":"../x"})).locations, ["../x"]);
    assert_eq!(
        under(json!({"path":"sub","pattern":"/etc/*"})).locations,
        ["sub", "/etc"]
    );
    let two = basis(&[
        json!({"_meta":{"claudeCode":{"toolName":"Glob"}},
            "rawInput":{"path":"sub","pattern":"../x"}}),
        json!({"locations":[{"path":"other"}]}),
    ]);
    assert!(
        judged(&Reach::default(), Some(&two), CLAUDE)
            .unverifiable
            .is_some()
    );
}

/// A reason never carries what a command, a URL, a query or a path says, which may hold a token:
/// two commands, URLs or queries are counted, a path or glob no grant can read is named by what
/// is wrong with it alone. Tool names and kinds, which carry none, are shown.
#[test]
fn a_reason_carries_no_command_url_query_or_path() {
    const TOKEN: &str = "sk-live-7f3a91c2d4e5f6a7";
    let bearer = format!("curl -H 'Authorization: Bearer {TOKEN}' https://x.example");
    for (announced, asked, class) in [
        (
            json!({"command":bearer}),
            json!({"command":"ls"}),
            "command",
        ),
        (
            json!({"url":format!("https://a.example/?token={TOKEN}")}),
            json!({"url":"https://b.example/"}),
            "URL",
        ),
        (json!({"query":TOKEN}), json!({"query":"q"}), "query"),
    ] {
        let call = basis(&[json!({"rawInput":announced})]);
        let why = judge(&json!({"rawInput":asked}), &call)
            .unverifiable
            .unwrap_or_default();
        assert!(why.contains(&format!("more than one {class}")), "{why}");
        assert!(!why.contains(TOKEN) && !why.contains("ls"), "{why}");
    }
    let tools = basis(&[json!({"_meta":{"claudeCode":{"toolName":"Bash"}}})]);
    let why = judge(&json!({"_meta":{"claudeCode":{"toolName":"Read"}}}), &tools)
        .unverifiable
        .unwrap_or_default();
    assert!(why.contains("Bash") && why.contains("Read"), "{why}");
    for fields in [
        json!({"rawInput":{"file_path":format!(" {TOKEN}")}}),
        json!({"rawInput":{"pattern":"x","glob":format!("\t/{TOKEN}")}}),
        json!({"rawInput":{"file_path":format!("~/{TOKEN}")}}),
    ] {
        let why = Reach::of(&fields).unreadable.unwrap_or_default();
        assert!(!why.is_empty() && !why.contains(TOKEN), "{fields}: {why}");
    }
    for pattern in [
        format!("{{/etc,{TOKEN}}}/*"),
        format!("*/../{TOKEN}"),
        format!(" {TOKEN}"),
    ] {
        let glob = judged(
            &Reach::default(),
            Some(&call("Glob", &json!({"pattern":pattern}))),
            CLAUDE,
        );
        let why = (glob.refusal.or(glob.unverifiable)).unwrap_or_default();
        assert!(!why.is_empty() && !why.contains(TOKEN), "{pattern}: {why}");
    }
}

/// Tool and kind names are shown bounded, at most four, each on one line with any credential
/// part withheld.
#[test]
fn tool_names_are_shown_bounded_and_capped() {
    let mut announced = vec![json!({"_meta":{"claudeCode":{"toolName":"x-".repeat(100)}}})];
    announced
        .extend((0..6).map(|n| json!({"_meta":{"claudeCode":{"toolName":format!("Tool{n}")}}})));
    let why = judge(&json!({}), &basis(&announced))
        .unverifiable
        .unwrap_or_default();
    assert!(why.contains("Tool0") && why.contains("3 more"), "{why}");
    assert!(why.contains(&format!("{}…", "x-".repeat(32))), "{why}");
    assert!(!why.contains("Tool5") && why.len() < 300, "{why}");
}
