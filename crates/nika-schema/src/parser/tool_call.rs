// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The call a tool is taught with, shared by the two refusals that teach one: a builtin's name
//! written as a task key (`fetch:` · NIKA-PARSE-005) and a scalar `invoke:` body
//! (`invoke: fetch` · NIKA-PARSE-019). One helper, so the same tool is never taught two calls.

/// How a refusal teaches a tool to be called.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum TaughtCall {
    /// A standalone call, `invoke: { tool: …, args: { … } }`, written without backticks: the
    /// `args:` mapping names the keys the tool requires unconditionally.
    Invoke(String),
    /// A builtin only the agent loop serves, which a standalone `invoke:` is refused for: the
    /// whole sentence that says so and shows the loop that lists it.
    AgentLoop(String),
}

/// The call `tool` is taught with, `tool` spelled as `tool:` accepts it (`nika:<name>` ·
/// `mcp:<server>/<tool>`). A builtin the context law of `nika_cap::builtin_invoke_refusal`
/// holds to the agent loop (the law the check refuses its standalone `invoke:` with) is taught
/// as a tool of that loop, never as an `invoke:`.
pub(super) fn taught_call(tool: &str) -> TaughtCall {
    if nika_cap::builtin_invoke_refusal(tool).is_some() {
        return TaughtCall::AgentLoop(format!(
            "`{tool}` is a builtin tool that runs only inside an `agent:` loop, never in a \
             standalone `invoke:` — list it in the loop's tools: \
             `agent: {{ prompt: \"…\", tools: [{tool}] }}`"
        ));
    }
    TaughtCall::Invoke(format!(
        "invoke: {{ tool: {tool}, args: {} }}",
        args_skeleton(tool)
    ))
}

/// The `args:` mapping taught for a `tool:` (#2126): the keys its catalog entry requires
/// unconditionally, as `{ key: …, … }`. A key another argument makes necessary (an `op`'s own
/// keys) is not named. `{ … }` when the tool requires none unconditionally, or when this layer
/// cannot know them (an `mcp:` tool, a `nika:` name the catalog does not hold).
fn args_skeleton(tool: &str) -> String {
    let builtin = tool
        .strip_prefix("nika:")
        .and_then(nika_catalog::find_builtin);
    let required = match builtin {
        Some(builtin) if !builtin.required.is_empty() => builtin.required,
        _ => return "{ … }".to_owned(),
    };
    let keys: Vec<String> = required.iter().map(|key| format!("{key}: …")).collect();
    format!("{{ {} }}", keys.join(", "))
}
