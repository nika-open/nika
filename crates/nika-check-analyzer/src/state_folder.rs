// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The state folder law at check (spec 10 §The state folder · `NIKA-AUTH-013`).
//!
//! A workflow MAY keep what it fetched for its next run in its own state folder,
//! `.nika/state/<name>/` under the project root, `<name>` being its `nika:` name. A `.nika/state`
//! folder is reserved at any depth, and this lane refuses, statically:
//!
//! - every `permits.fs` entry that reaches one other than as the literal entry naming the
//!   workflow's own folder ([`nika_cap::own_state_entry`]): another workflow's folder, a nested
//!   one, another letter case under full case folding, a `.`, `..` or empty part, an expression;
//! - a workflow that names its own folder while it is not closed, one finding per reason, in
//!   the order the spec lists the conditions.
//!
//! [`closed`] is what the trifecta lane reads: in a closed workflow, reading its own state folder
//! is no private read (`NIKA-SEC-009`), and [`proposal`] is the repair it says before a gate. [`names_own_state_folder`] is what the composition lane
//! reads: such a workflow is never called as a child workflow.
//!
//! [`infer_seat_refusal`] is the one judgement of an `infer:` on an agent application's seat: the
//! run asks it before the seat starts, and `nika check` for every seat a task may ride (#2588).
//!
//! Judged at run, never here: file identity and links, the digest record of a closed run's
//! writes, a resumed run, and a seat only the machine picks.

use std::collections::{BTreeMap, BTreeSet};

use nika_cap::{ExecPermit, Permits, lexically_normalize, names_state_folder, own_state_entry};
use nika_schema::expression::{
    Expr, NamespaceRef, OpaqueTaskRead, expr_refs, opaque_task_reads, scan_templates,
    task_error_paths,
};
use nika_schema::raw::{ForEachValue, RawAction, RawTask, RawWorkflow, VisionInput};
use nika_schema::source::{Span, Spanned};
use nika_schema::types::OnErrorAction;
use serde_json::Value;

use crate::schema_typing::{collect_value_strings, task_texts};

/// The built-in tools a closed workflow may invoke (spec 10 §The state folder). Two of them are
/// judged again by their path: `nika:edit`, and a `nika:write` whose `overwrite:` is anything
/// but a literal `true`.
const CLOSED_TOOLS: [&str; 14] = [
    "nika:fetch",
    "nika:read",
    "nika:write",
    "nika:edit",
    "nika:jq",
    "nika:json_diff",
    "nika:json_merge_patch",
    "nika:date",
    "nika:uuid",
    "nika:assert",
    "nika:wait",
    "nika:notify",
    "nika:log",
    "nika:emit",
];

/// One `NIKA-AUTH-013` refusal at check.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct StateFolderFinding {
    /// The wire code, always [`StateFolderFinding::WIRE_CODE`].
    pub code: &'static str,
    /// The task the finding names, when it names one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    /// The human row: the entry that reaches a state folder, or why a workflow that names its
    /// own folder is not closed.
    pub detail: String,
    /// Where the finding points: the `permits:` block, the `inputs:` key, the task or the
    /// workflow output it names.
    pub span: Span,
}

impl StateFolderFinding {
    /// The one wire code (spec 10 §The state folder).
    pub const WIRE_CODE: &'static str = "NIKA-AUTH-013";

    fn new(task: Option<&str>, detail: String, span: Span) -> Self {
        Self {
            code: Self::WIRE_CODE,
            task: task.map(str::to_owned),
            detail,
            span,
        }
    }
}

/// Every `NIKA-AUTH-013` refusal the check makes: each `permits.fs` entry that reaches a state
/// folder other than as the workflow's own entry, then, when the workflow names its own folder,
/// one finding per reason it is not closed. Empty without a `permits:` block, which names no
/// folder and grants none.
#[must_use]
pub fn scan(wf: &RawWorkflow) -> Vec<StateFolderFinding> {
    let Some(permits) = &wf.permits else {
        return Vec::new();
    };
    let name = workflow_name(wf);
    let own = |path: &str| own_state_entry(path, name);
    let mut out: Vec<StateFolderFinding> = fs_entries(&permits.value)
        .into_iter()
        .filter(|(_, entry)| names_state_folder(entry) && !own(entry))
        .map(|(kind, entry)| {
            StateFolderFinding::new(None, reserved_entry(kind, entry, name), permits.span)
        })
        .collect();
    if names_own_state_folder(wf) {
        out.extend(breaches(wf, permits, &own).into_iter().map(|mut breach| {
            let why = std::mem::take(&mut breach.detail);
            breach.detail = format!(
                "the workflow names its state folder `./.nika/state/{name}/` and is not \
                 closed: {why}"
            );
            breach
        }));
    }
    out
}

/// Whether the workflow names its own state folder and is closed (spec 10 §The state folder):
/// the one case where reading that folder is no private read for the lethal trifecta
/// (`NIKA-SEC-009`). A workflow that names no state folder is never closed in this sense.
#[must_use]
pub fn closed(wf: &RawWorkflow) -> bool {
    let name = workflow_name(wf);
    wf.permits.as_ref().is_some_and(|permits| {
        names_own_state_folder(wf)
            && breaches(wf, permits, &|path| own_state_entry(path, name)).is_empty()
    })
}

/// Why an `infer:` of `wf` on the agent application `seat` is refused (spec 10 §The state folder):
/// a workflow that names its state folder asks a model provider's API, or a seat the engine has
/// established loads no instructions of the operator's own, and no seat is established so. `None`
/// off such a workflow. The run and the check both answer from here.
#[must_use]
pub fn infer_seat_refusal(wf: &RawWorkflow, seat: &str) -> Option<String> {
    names_own_state_folder(wf).then(|| {
        format!(
            "the workflow names its state folder, so an infer: runs through a model provider's \
             API or on a seat established to load no instructions of the operator's own, and the \
             seat `{seat}` is not one"
        )
    })
}

/// The repair that asks nobody, which the trifecta lane (`NIKA-SEC-009`) says before the gate:
/// where every file a workflow may read is one file it also writes, that read is its own memory,
/// and a closed workflow's own state folder is no private read (spec 10 §The state folder).
/// `None` for a workflow that may read anything else: a folder or a glob (`./notes/**`) holds a
/// person's files and is never proposed.
///
/// The repair is said only when it works: the workflow is judged as it would be with those files
/// in its folder, by the code that refuses it (`breaches`). When something else would still keep
/// it from being closed, the text says what, and the gate that follows it stays the repair.
#[must_use]
pub fn proposal(wf: &RawWorkflow) -> Option<String> {
    let permits = wf.permits.as_ref()?;
    let fs = permits.value.fs.as_ref()?;
    let one_file = |path: &str| !path.ends_with('/') && !path.contains(['*', '?', '[', '{']);
    let memory = !fs.read.is_empty()
        && (fs.read.iter()).all(|read| one_file(read) && fs.write.contains(read));
    if !memory {
        return None;
    }
    let name = workflow_name(wf);
    let moved = |path: &str| {
        own_state_entry(path, name)
            || (fs.read.iter()).any(|file| lexically_normalize(file) == lexically_normalize(path))
    };
    let left = breaches(wf, permits, &moved);
    if let Some(first) = left.first() {
        let more = match left.len() - 1 {
            0 => String::new(),
            n => format!(", and {n} more"),
        };
        return Some(format!(
            "a state folder does not replace the gate here, because the workflow could not be \
             closed: {}{more} (`nika explain NIKA-AUTH-013` lists what keeps one closed). So ",
            first.detail
        ));
    }
    let folder = if name.is_empty() {
        "<its nika: name>"
    } else {
        name
    };
    let kept = (fs.read.iter())
        .map(|path| format!("`{path}`"))
        .collect::<Vec<_>>()
        .join(", ");
    Some(format!(
        "what this workflow may read ({kept}) is what it writes: keep it in its state folder \
         `./.nika/state/{folder}/`, in `permits.fs.read`, in `permits.fs.write` and in the calls. \
         The state of a closed workflow is not a private read, so no gate is needed (`nika \
         explain NIKA-AUTH-013` lists what keeps it closed). Where something else in the file \
         needs a gate: "
    ))
}

/// Whether a `permits.fs` entry of the workflow is the literal entry naming its own state
/// folder. Such a workflow must be closed, and is never called as a child workflow.
#[must_use]
pub fn names_own_state_folder(wf: &RawWorkflow) -> bool {
    let name = workflow_name(wf);
    wf.permits.as_ref().is_some_and(|permits| {
        (fs_entries(&permits.value).into_iter()).any(|(_, entry)| own_state_entry(entry, name))
    })
}

/// The workflow's `nika:` name, empty when it has none (then no entry is its own).
fn workflow_name(wf: &RawWorkflow) -> &str {
    wf.workflow.as_ref().map_or("", |name| name.value.as_str())
}

/// Every `permits.fs.read` then `permits.fs.write` entry, with its kind.
fn fs_entries(permits: &Permits) -> Vec<(&'static str, &str)> {
    let Some(fs) = &permits.fs else {
        return Vec::new();
    };
    let read = fs.read.iter().map(|entry| ("read", entry.as_str()));
    read.chain(fs.write.iter().map(|entry| ("write", entry.as_str())))
        .collect()
}

/// The row of an entry that reaches a state folder other than as the workflow's own entry.
fn reserved_entry(kind: &str, entry: &str, name: &str) -> String {
    format!(
        "`permits.fs.{kind}` entry `{entry}` reaches a `.nika/state` folder (a path whose parts \
         match `.nika/state` in any letter case, at any depth) · only the literal entry naming \
         this workflow's own folder reaches one: `./.nika/state/{name}/` or \
         `.nika/state/{name}/`, or a path or glob under it, matched byte for byte, with no other \
         empty part, no `.` or `..` part and no expression"
    )
}

/// Which paths lie in the workflow's own state folder. For a refusal, the paths that do
/// ([`own_state_entry`]); for [`proposal`], those and the files it would move there.
type InOwnFolder<'a> = &'a dyn Fn(&str) -> bool;

/// Why the workflow is not closed, one row per reason, in the order spec 10 lists the
/// conditions. Empty when it is closed.
fn breaches(
    wf: &RawWorkflow,
    permits: &Spanned<Permits>,
    own: InOwnFolder<'_>,
) -> Vec<StateFolderFinding> {
    let on_permits = |detail: String| StateFolderFinding::new(None, detail, permits.span);
    let mut out: Vec<StateFolderFinding> = (permits.value.fs.iter())
        .flat_map(|fs| &fs.read)
        .filter(|entry| !own(entry))
        .map(|entry| {
            on_permits(format!(
                "`permits.fs.read` entry `{entry}` lies outside its state folder"
            ))
        })
        .collect();
    if let Some(key) = wf.inputs_key {
        let why = "it declares `inputs:`, even an empty one (a value it watches is a `const:`)";
        out.push(StateFolderFinding::new(None, why.to_owned(), key));
    }
    if holds_exec(&permits.value) {
        out.push(on_permits("it holds an `exec:` grant".to_owned()));
    }
    for task in &wf.tasks {
        let t = &task.value;
        let id = t.id.value.as_str();
        out.extend(
            task_breaches(t, own).into_iter().map(|why| {
                StateFolderFinding::new(Some(id), format!("task `{id}` {why}"), t.id.span)
            }),
        );
    }
    out.extend(notify_leaf_breaches(wf));
    out.extend(loopback_hosts(&permits.value).into_iter().map(|host| {
        on_permits(format!(
            "`net.http` entry `{host}` names a loopback host (`localhost`, a `127.x.y.z` \
             literal, `::1` or a `*.localhost` name)"
        ))
    }));
    out.extend(error_reads(wf));
    out
}

/// Whether `permits.exec` grants a program: `true`, or a list that names one.
fn holds_exec(permits: &Permits) -> bool {
    match &permits.exec {
        Some(ExecPermit::Any) => true,
        Some(ExecPermit::Programs(programs)) => !programs.is_empty(),
        _ => false,
    }
}

/// What one task does that a closed workflow never does.
fn task_breaches(task: &RawTask, own: InOwnFolder<'_>) -> Vec<String> {
    let mut out = Vec::new();
    match &task.action {
        RawAction::Exec(_) => out.push("is an `exec:` task".to_owned()),
        RawAction::Agent(_) => out.push("is an `agent:` task".to_owned()),
        RawAction::Invoke(invoke) if invoke.workflow().is_some() => {
            out.push("calls a child workflow".to_owned());
        }
        _ => {}
    }
    let tool = invoke_tool(&task.action);
    if let Some(tool) = tool
        && !CLOSED_TOOLS.contains(&tool)
    {
        out.push(format!(
            "invokes {}, outside the closed list of built-ins",
            outside_tool(tool)
        ));
    }
    let args = invoke_args(&task.action);
    // A templated or missing path is judged outside the folder.
    let inside = || {
        (args.and_then(|a| a.get("path")))
            .and_then(Value::as_str)
            .is_some_and(own)
    };
    if tool == Some("nika:edit") && !inside() {
        out.push(
            "edits a path outside its own state folder (an edit reads the file it changes)"
                .to_owned(),
        );
    }
    // The parsed value decides, never its text: `yes` and a quoted `"true"` are strings.
    let overwrite = args.and_then(|a| a.get("overwrite"));
    if tool == Some("nika:write")
        && overwrite.is_some_and(|value| value.as_bool() != Some(true))
        && !inside()
    {
        out.push(
            "writes outside its own state folder with an `overwrite:` set to anything but a \
             literal `true` (its refusal tells whether a file exists)"
                .to_owned(),
        );
    }
    if args
        .and_then(Value::as_object)
        .is_some_and(|a| a.contains_key("connection"))
    {
        out.push("uses a project connection".to_owned());
    }
    if reads_file_into_prompt(&task.action) {
        out.push(
            "reads a file into a prompt (a `source: file` entry of `vision:`, a skill or a \
             `{ file: }` field)"
                .to_owned(),
        );
    }
    if tool != Some("nika:notify") && reads_secret(task) {
        out.push("receives a secret (only a `nika:notify` leaf may)".to_owned());
    }
    out
}

/// How a tool outside the closed list is named in its row.
fn outside_tool(tool: &str) -> String {
    if tool.starts_with("mcp:") {
        format!("the `mcp:` tool `{tool}`")
    } else if tool == "nika:prompt" {
        "`nika:prompt` (an answer is a person's value)".to_owned()
    } else {
        format!("`{tool}`")
    }
}

/// The `tool:` an `invoke:` task calls, when it calls one.
fn invoke_tool(action: &RawAction) -> Option<&str> {
    match action {
        RawAction::Invoke(invoke) => invoke.tool().map(|tool| tool.value.as_str()),
        _ => None,
    }
}

/// The `args:` of an `invoke:` task, when it has some.
fn invoke_args(action: &RawAction) -> Option<&Value> {
    match action {
        RawAction::Invoke(invoke) => invoke.args.as_ref().map(|args| &args.value),
        _ => None,
    }
}

/// Whether the verb reads a file into a prompt: a `source: file` entry of `vision:`, a
/// `{ file: }` prompt, system or schema, or a skill.
fn reads_file_into_prompt(action: &RawAction) -> bool {
    let from_vision =
        (action.vision().iter()).any(|entry| matches!(entry.value, VisionInput::File { .. }));
    from_vision
        || match action {
            RawAction::Infer(a) => {
                a.prompt_file.is_some() || a.system_file.is_some() || a.schema_file.is_some()
            }
            RawAction::Agent(a) => {
                a.prompt_file.is_some()
                    || a.system_file.is_some()
                    || a.schema_file.is_some()
                    || !a.skills.is_empty()
            }
            _ => false,
        }
}

/// Every expression-bearing text of one task this law reads: the texts the schema lane walks
/// ([`task_texts`]), the `on_error.recover` value, the items of a literal `for_each:` list, and
/// the verb fields that walk leaves out (a `model:`, a `vision:` entry, an `exec:` working
/// folder).
fn closed_texts(task: &RawTask) -> Vec<&str> {
    let mut texts = task_texts(task);
    texts.extend(recover_texts(task));
    if let Some(for_each) = &task.for_each
        && let ForEachValue::List(items) = &for_each.value
    {
        collect_value_strings(items, &mut texts);
    }
    for entry in task.action.vision() {
        match &entry.value {
            VisionInput::File { path } => texts.push(&path.value),
            VisionInput::Url { url } => texts.push(&url.value),
            _ => {}
        }
    }
    match &task.action {
        RawAction::Infer(a) => texts.extend(a.model.as_ref().map(|m| m.value.as_str())),
        RawAction::Agent(a) => texts.extend(a.model.as_ref().map(|m| m.value.as_str())),
        RawAction::Exec(a) => texts.extend(a.cwd.as_ref().map(|c| c.value.as_str())),
        _ => {}
    }
    texts
}

/// The texts of the task's `on_error.recover` value, when it recovers with one.
fn recover_texts(task: &RawTask) -> Vec<&str> {
    let mut texts = Vec::new();
    if let Some(on_error) = &task.on_error
        && let OnErrorAction::Recover(value) = &on_error.value.action
    {
        collect_value_strings(&value.value, &mut texts);
    }
    texts
}

/// Every expression the texts hold, parsed. A text whose islands do not parse yields none: the
/// reference scan refuses it on its own.
fn expressions_of(texts: &[&str]) -> Vec<Expr> {
    (texts.iter())
        .filter_map(|text| scan_templates(text).ok())
        .flatten()
        .map(|island| island.expr)
        .collect()
}

/// Whether one of the task's expressions reads `secrets.*`.
fn reads_secret(task: &RawTask) -> bool {
    expressions_of(&closed_texts(task)).iter().any(|expr| {
        (expr_refs(expr).iter()).any(|reference| matches!(reference, NamespaceRef::Secrets(_)))
    })
}

/// Whether one of the expressions reads the task `leaf`, whatever field it reads: as
/// `tasks.<leaf>`, through `group.<name>` of the group it joins (a group read folds each
/// member's record), or through a read no literal id or group name narrows, which may be any
/// task. `groups` maps each task to the group it joins.
fn reads_leaf(exprs: &[Expr], leaf: &str, groups: &BTreeMap<&str, &str>) -> bool {
    let group = groups.get(leaf).copied();
    exprs.iter().any(|expr| {
        let named = (expr_refs(expr).iter()).any(|reference| match reference {
            NamespaceRef::Tasks { id, .. } => id == leaf,
            NamespaceRef::Group(name) => Some(name.as_str()) == group,
            _ => false,
        });
        named
            || (opaque_task_reads(expr).iter()).any(|read| match read {
                OpaqueTaskRead::AnyTask => true,
                OpaqueTaskRead::Group(None) => group.is_some(),
                _ => false,
            })
    })
}

/// A `nika:notify` task that receives a secret is a leaf: no task reads its output, its status
/// or its error, waits on it or recovers from it, a read of a group it joins included. The
/// workflow's `outputs:` may read it: they go to the run's record, never to a send or a write.
fn notify_leaf_breaches(wf: &RawWorkflow) -> Vec<StateFolderFinding> {
    let leaves: BTreeSet<&str> = (wf.tasks.iter().map(|task| &task.value))
        .filter(|t| invoke_tool(&t.action) == Some("nika:notify") && reads_secret(t))
        .map(|t| t.id.value.as_str())
        .collect();
    let mut out = Vec::new();
    if leaves.is_empty() {
        return out;
    }
    let groups: BTreeMap<&str, &str> = (wf.tasks.iter().map(|task| &task.value))
        .filter_map(|t| Some((t.id.value.as_str(), t.group.as_ref()?.value.as_str())))
        .collect();
    for task in &wf.tasks {
        let t = &task.value;
        let id = t.id.value.as_str();
        let recover = expressions_of(&recover_texts(t));
        let body = expressions_of(&closed_texts(t));
        for leaf in leaves.iter().copied().filter(|leaf| *leaf != id) {
            let how = if t.after.iter().any(|(on, _)| on.value == leaf) {
                "waits on"
            } else if reads_leaf(&recover, leaf, &groups) {
                "recovers from"
            } else if reads_leaf(&body, leaf, &groups) {
                "reads"
            } else {
                continue;
            };
            out.push(StateFolderFinding::new(
                Some(id),
                format!(
                    "task `{id}` {how} the `nika:notify` leaf `{leaf}` that receives a secret \
                     (no task reads, waits on or recovers from it)"
                ),
                t.id.span,
            ));
        }
    }
    out
}

/// Every `net.http` entry a closed workflow never holds: a host the exact-loopback
/// declassification clears (`localhost`, a `127.x.y.z` literal, `::1`), or a `*.localhost`
/// name.
fn loopback_hosts(permits: &Permits) -> Vec<&str> {
    (permits.net.iter())
        .flat_map(|net| &net.http)
        .map(String::as_str)
        .filter(|entry| {
            let host = entry.trim();
            let name = host.trim_end_matches('.').to_lowercase();
            nika_types::net::is_exact_loopback_literal(host)
                || name
                    .rsplit_once('.')
                    .is_some_and(|(_, last)| last == "localhost")
        })
        .collect()
}

/// No expression, `outputs:` included, reads a task's error other than its `.error.code`: a
/// message can carry what the failed effect saw. A read whose shape does not prove it reads
/// nothing but `.error.code`, `.output…` or `.status` counts as one: a bare `tasks.<id>`, a
/// `group.*` fold, a computed index or base. One row per task or output that does.
fn error_reads(wf: &RawWorkflow) -> Vec<StateFolderFinding> {
    let mut out = Vec::new();
    for task in &wf.tasks {
        let t = &task.value;
        let id = t.id.value.as_str();
        let reads = beyond_code(&closed_texts(t));
        if !reads.is_empty() {
            out.push(StateFolderFinding::new(
                Some(id),
                format!(
                    "task `{id}` reads a task's error other than its `.error.code` ({})",
                    reads.join(", ")
                ),
                t.id.span,
            ));
        }
    }
    for (name, decl) in &wf.outputs {
        let value = decl.value();
        let reads = beyond_code(&[value.value.as_str()]);
        if !reads.is_empty() {
            out.push(StateFolderFinding::new(
                None,
                format!(
                    "`outputs.{}` reads a task's error other than its `.error.code` ({})",
                    name.value,
                    reads.join(", ")
                ),
                value.span,
            ));
        }
    }
    out
}

/// Every read the texts make that may return a task's error beyond its `.code`: each
/// `tasks.<id>.error` path beyond `.code`, spelled in backticks (a bare `.error`,
/// `.error.message`, `.error.details…`), then each read of unknown shape, worded by
/// [`opaque_row`]. Unknown means not closed.
fn beyond_code(texts: &[&str]) -> Vec<String> {
    let exprs = expressions_of(texts);
    let spelled = (exprs.iter())
        .flat_map(task_error_paths)
        .filter(|(_, path)| path.first().map(String::as_str) != Some("code"))
        .map(|(id, path)| {
            let spelled: Vec<String> = std::iter::once(format!("tasks.{id}.error"))
                .chain(path)
                .collect();
            format!("`{}`", spelled.join("."))
        });
    let opaque = (exprs.iter())
        .flat_map(opaque_task_reads)
        .map(|read| opaque_row(&read));
    let reads: BTreeSet<String> = spelled.chain(opaque).collect();
    reads.into_iter().collect()
}

/// How a read of unknown shape is named in its row.
fn opaque_row(read: &OpaqueTaskRead) -> String {
    match read {
        OpaqueTaskRead::Record(id) => format!("the whole record `tasks.{id}`"),
        OpaqueTaskRead::AnyTask => {
            "`tasks` read whole or at an index that is not a name".to_owned()
        }
        OpaqueTaskRead::ComputedField(id) => {
            format!("a field of `tasks.{id}` chosen by an index that is not a name")
        }
        OpaqueTaskRead::Group(Some(name)) => format!("the group fold `group.{name}`"),
        OpaqueTaskRead::Group(None) => "a group chosen by an index that is not a name".to_owned(),
        OpaqueTaskRead::ComputedBase => {
            "a member or index of a computed value that holds a task's record".to_owned()
        }
    }
}

#[cfg(test)]
mod tests;
