// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The raw inputs each tool is measured to send, key by key: what a permission ask's raw input
//! is held to ([`check`]). Read from Claude Code 2.1.347's own tool input types
//! (`@anthropic-ai/claude-agent-sdk` 0.3.347 `sdk-tools.d.ts`, the release claude-agent-acp
//! 0.118.1 bundles), with what its asks were measured to add (2026-12-17: a web search names a
//! `mode`). A tool not listed, a key not listed at any depth, and a value of another shape make
//! the raw input unreadable: an allowlist, so a key no one foresaw refuses the ask.

use serde_json::Value;

/// The shape one key's value takes.
#[derive(Debug, Clone, Copy)]
pub(super) enum Field {
    /// A string.
    Text,
    /// A number.
    Number,
    /// A boolean.
    Flag,
    /// A list of strings.
    Words,
    /// A list of objects, each held to these keys.
    Items(&'static [(&'static str, Field)]),
    /// A command: prose, or a list of words.
    Command,
    /// An object held to these keys.
    Object(&'static [(&'static str, Field)]),
    /// An object whose keys are names the asker chose (an elicitation's fields), each value an
    /// object held to these keys.
    Named(&'static [(&'static str, Field)]),
}

use Field::{Command, Flag, Items, Named, Number, Object, Text, Words};

/// A widening of the harness's own sandbox, as codex-acp asks it (`permissions`,
/// `additionalPermissions`): its network switch and its file system entries, nothing else.
const WIDENING: &[(&str, Field)] = &[
    ("network", Object(&[("enabled", Flag)])),
    (
        "fileSystem",
        Object(&[
            ("read", Words),
            ("write", Words),
            (
                "entries",
                Items(&[
                    ("access", Text),
                    (
                        "path",
                        Object(&[
                            ("type", Text),
                            ("path", Text),
                            ("pattern", Text),
                            ("value", Text),
                        ]),
                    ),
                ]),
            ),
        ]),
    ),
];

/// One field of an MCP elicitation's form.
const FORM_FIELD: &[(&str, Field)] = &[
    ("type", Text),
    ("title", Text),
    ("description", Text),
    ("format", Text),
    ("enum", Words),
    ("default", Text),
];

/// The schema of an MCP elicitation, as codex-acp asks it: a flat form, nothing else.
const ELICITATION: &[(&str, Field)] = &[
    ("$schema", Text),
    ("type", Text),
    ("title", Text),
    ("description", Text),
    ("properties", Named(FORM_FIELD)),
    ("required", Words),
];

/// The most items of one list a raw input is read with; more is unreadable.
const MAX_ITEMS: usize = 1_024;

/// The keys of the agent tool's input (`Agent`, named `Task` before).
const AGENT: &[(&str, Field)] = &[
    ("description", Text),
    ("prompt", Text),
    ("subagent_type", Text),
    ("model", Text),
    ("effort", Text),
    ("run_in_background", Flag),
    ("name", Text),
    ("team_name", Text),
    ("mode", Text),
    ("isolation", Text),
];

/// The tools a raw input is read for, each with every key it is measured to send.
const TOOLS: &[(&str, &[(&str, Field)])] = &[
    (
        "Read",
        &[
            ("file_path", Text),
            ("offset", Number),
            ("limit", Number),
            ("pages", Text),
            ("allow_large", Flag),
        ],
    ),
    ("Write", &[("file_path", Text), ("content", Text)]),
    (
        "Edit",
        &[
            ("file_path", Text),
            ("old_string", Text),
            ("new_string", Text),
            ("replace_all", Flag),
        ],
    ),
    (
        "MultiEdit",
        &[
            ("file_path", Text),
            (
                "edits",
                Items(&[
                    ("old_string", Text),
                    ("new_string", Text),
                    ("replace_all", Flag),
                ]),
            ),
        ],
    ),
    (
        "NotebookEdit",
        &[
            ("notebook_path", Text),
            ("cell_id", Text),
            ("new_source", Text),
            ("cell_type", Text),
            ("edit_mode", Text),
        ],
    ),
    (
        "Bash",
        &[
            ("command", Text),
            ("timeout", Number),
            ("description", Text),
            ("run_in_background", Flag),
            ("dangerouslyDisableSandbox", Flag),
            ("allowed_domains", Words),
        ],
    ),
    ("Glob", &[("pattern", Text), ("path", Text)]),
    (
        "Grep",
        &[
            ("pattern", Text),
            ("path", Text),
            ("glob", Text),
            ("output_mode", Text),
            ("-B", Number),
            ("-A", Number),
            ("-C", Number),
            ("context", Number),
            ("-n", Flag),
            ("-i", Flag),
            ("-o", Flag),
            ("type", Text),
            ("head_limit", Number),
            ("offset", Number),
            ("multiline", Flag),
        ],
    ),
    (
        "WebFetch",
        &[("url", Text), ("prompt", Text), ("offset", Number)],
    ),
    (
        "WebSearch",
        &[
            ("query", Text),
            ("allowed_domains", Words),
            ("blocked_domains", Words),
            ("mode", Text),
        ],
    ),
    (
        "TodoWrite",
        &[(
            "todos",
            Items(&[("content", Text), ("status", Text), ("activeForm", Text)]),
        )],
    ),
    ("Agent", AGENT),
    ("Task", AGENT),
];

/// What a codex-acp ask's raw input holds (its calls name no tool on 1.13.1, and `exec_command`
/// or `request_permissions` on 2.16.1): a shell command and where it runs, the URL of a network
/// approval, a `request_permissions` grant, a sandbox widening, the server, question and schema
/// of an MCP elicitation (codex-acp 1.13.1 and 2.16.1, as measured; the question is read only
/// for the tool it names). A patch's raw input is not measured yet: it reads as unreadable, and
/// its ask is refused.
const CODEX: &[(&str, Field)] = &[
    ("command", Command),
    ("cwd", Text),
    ("url", Text),
    ("permissions", Object(WIDENING)),
    ("additionalPermissions", Object(WIDENING)),
    ("serverName", Text),
    ("description", Text),
    ("schema", Object(ELICITATION)),
];

/// The one kind each measured tool asks with (claude-agent-acp 0.81.1 and 0.118.1, the
/// adapter's own reporters: a notebook edit is `edit` to a client that declares the AIR
/// extension, as Nika's sessions do).
const KINDS: &[(&str, &str)] = &[
    ("Read", "read"),
    ("Write", "edit"),
    ("Edit", "edit"),
    ("MultiEdit", "edit"),
    ("NotebookEdit", "edit"),
    ("Bash", "execute"),
    ("Glob", "search"),
    ("Grep", "search"),
    ("WebFetch", "fetch"),
    ("WebSearch", "fetch"),
    ("TodoWrite", "think"),
    ("Agent", "think"),
    ("Task", "think"),
];

/// The kind the measured tool `tool` asks with, `None` for any other tool.
pub(super) fn kind_of(tool: &str) -> Option<&'static str> {
    KINDS
        .iter()
        .find(|(name, _)| *name == tool)
        .map(|(_, kind)| *kind)
}

/// Whether `tool` has a measured table (on codex-acp, its two named calls too): `Err` names,
/// in words, a tool with none.
pub(super) fn measured(tool: &str, codex: bool) -> Result<(), String> {
    let known = TOOLS.iter().any(|(name, _)| *name == tool)
        || (codex && matches!(tool, "exec_command" | "request_permissions"));
    if known {
        Ok(())
    } else {
        Err(format!(
            "names `{}`, a tool with no measured schema",
            named(tool)
        ))
    }
}

/// Hold the raw input `raw` to what `tool` is measured to send (on codex-acp, whose calls name no
/// tool, to [`CODEX`]): `Err` names, in words, a tool with no measured schema, a key it does not
/// send (at any depth), or a value of another shape. A `null` value is an absent key.
pub(super) fn check(tool: Option<&str>, codex: bool, raw: &Value) -> Result<(), String> {
    let keys = match tool {
        None | Some("exec_command" | "request_permissions") if codex => CODEX,
        None => return Err("names a raw input with no tool to hold it to".to_owned()),
        Some(tool) => match TOOLS.iter().find(|(name, _)| *name == tool) {
            Some((_, keys)) => keys,
            None => {
                return Err(format!(
                    "names `{}`, a tool with no measured schema",
                    named(tool)
                ));
            }
        },
    };
    object(tool.unwrap_or("codex-acp"), raw, keys)
}

/// A key, tool or kind name the agent wrote, as a question or a reason shows it: escaped (a
/// control or a text-direction character as its code point), at most [`MAX_NAME_CHARS`]
/// characters, and never one shaped like a key.
pub(super) fn named(word: &str) -> String {
    if nika_kernel::ai::text::shaped_like_a_key(word) {
        return "a name shaped like a key".to_owned();
    }
    let escaped = nika_types::text::escape_controls(word);
    let mut shown: String = escaped.chars().take(MAX_NAME_CHARS).collect();
    if shown.len() < escaped.len() {
        shown.push('…');
    }
    shown
}

/// The most characters of a name the agent wrote that a reason shows.
const MAX_NAME_CHARS: usize = 64;

/// `value` as an object held to `keys`.
fn object(tool: &str, value: &Value, keys: &[(&str, Field)]) -> Result<(), String> {
    let Some(fields) = value.as_object() else {
        return Err(format!("names a `{tool}` input that is no object"));
    };
    for (key, value) in fields {
        if value.is_null() {
            continue;
        }
        // The key's own name is the asker's text: never written into a reason.
        let Some((_, field)) = keys.iter().find(|(name, _)| name == key) else {
            return Err(format!("names a key `{tool}` does not send"));
        };
        let fits = match field {
            Text => value.is_string(),
            Number => value.is_number(),
            Flag => value.is_boolean(),
            Words => value.as_array().is_some_and(|items| {
                items.len() <= MAX_ITEMS && items.iter().all(Value::is_string)
            }),
            Command => {
                value.is_string()
                    || value.as_array().is_some_and(|items| {
                        !items.is_empty()
                            && items.len() <= MAX_ITEMS
                            && items.iter().all(Value::is_string)
                    })
            }
            Object(inner) => {
                object(tool, value, inner)?;
                true
            }
            Named(inner) => {
                let Some(named) = value.as_object().filter(|named| named.len() <= MAX_ITEMS) else {
                    return Err(format!("names a key in a shape `{tool}` does not send"));
                };
                for item in named.values() {
                    object(tool, item, inner)?;
                }
                true
            }
            Items(inner) => {
                let Some(items) = value.as_array().filter(|items| items.len() <= MAX_ITEMS) else {
                    return Err(format!("names a key in a shape `{tool}` does not send"));
                };
                for item in items {
                    object(tool, item, inner)?;
                }
                true
            }
        };
        if !fits {
            return Err(format!("names a key in a shape `{tool}` does not send"));
        }
    }
    Ok(())
}
