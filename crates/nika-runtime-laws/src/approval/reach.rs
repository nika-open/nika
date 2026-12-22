// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The part of the file's `permits:` one task can use, for a ticket to bind: a grant no gated
//! task uses, and the order of a list, are no change of what an answer lets run. Where a task's
//! reach is known only once it runs, the ticket names every grant of the kind.

use std::collections::BTreeSet;
use std::path::Path;

use nika_cap::{BuiltinEffect, ExecPermit, FsPermits, Permits, SlotPath, builtin_effect};
use nika_schema::raw::{RawAction, RawInvokeTarget, RawTask};
use serde_json::{Value, json};

/// The grants of `permits` that `task` can use in a run whose folder is `root`, each list in one
/// order with no repeat. `None` = it can use none.
#[must_use]
pub fn reach(task: &RawTask, permits: Option<&Permits>, root: &Path) -> Option<Value> {
    let permits = permits?;
    let used = match &task.action {
        // A model answers from its prompt alone, unless it is shown files.
        RawAction::Infer(infer) if infer.vision.is_empty() => return None,
        RawAction::Infer(_) => json!({ "read": all(read_grants(permits)) }),
        RawAction::Exec(exec) => json!({
            "exec": programs(permits.exec.as_ref(), exec.command.argv_program()),
            "read": all(read_grants(permits)),
            "write": all(write_grants(permits)),
            "net": hosts(permits),
            "env": all(permits.env_passthrough()),
        }),
        RawAction::Invoke(invoke) => match &invoke.target {
            RawInvokeTarget::Tool(tool) => {
                let args = invoke.args.as_ref().map(|args| &args.value);
                of_a_call(&tool.value, args, permits, root)
            }
            RawInvokeTarget::Workflow(_) => everything(permits),
        },
        // An agent chooses its calls while it runs.
        _ => everything(permits),
    };
    let used: serde_json::Map<String, Value> = (used.as_object()?.iter())
        .filter(|(_, grants)| !grants.is_null() && grants.as_array().is_none_or(|g| !g.is_empty()))
        .map(|(kind, grants)| (kind.clone(), grants.clone()))
        .collect();
    (!used.is_empty()).then_some(Value::Object(used))
}

/// Every grant of the file.
fn everything(permits: &Permits) -> Value {
    json!({
        "exec": programs(permits.exec.as_ref(), None),
        "read": all(read_grants(permits)),
        "write": all(write_grants(permits)),
        "net": hosts(permits),
        "tools": permits.tools.as_deref().map(all),
        "env": all(permits.env_passthrough()),
    })
}

/// The grants one call of `tool` with `args` can use: the entries that admit the tool, the paths
/// its arguments may name, and the hosts when it reaches the network. An external tool chooses
/// what it does.
fn of_a_call(tool: &str, args: Option<&Value>, permits: &Permits, root: &Path) -> Value {
    let admits = |entry: &&String| {
        let mut one = Permits::new();
        one.tools = Some(vec![(*entry).clone()]);
        one.allows_tool(tool)
    };
    let tools: BTreeSet<&String> = (permits.tools.iter().flatten()).filter(admits).collect();
    if !tool.starts_with("nika:") {
        let mut used = everything(permits);
        used["tools"] = json!(tools);
        used["exec"] = Value::Null;
        return used;
    }
    let read = nika_cap::read_slot_paths(tool, args);
    let write = nika_cap::write_slot_paths(tool, args);
    json!({
        "tools": tools,
        "read": towards(read_grants(permits), &read, false, root),
        "write": towards(write_grants(permits), &write, true, root),
        "net": fetches(tool).then(|| hosts(permits)),
    })
}

/// Whether the builtin `tool` may reach a host of `permits.net.http`: one whose URL is an
/// argument, and `nika:notify`, whose channel may be one the file does not fix.
fn fetches(tool: &str) -> bool {
    tool == "nika:notify" || matches!(builtin_effect(tool, None), Some(BuiltinEffect::Net { .. }))
}

/// The grants of `list` that may admit one of `paths`.
fn towards<'g>(
    list: &'g [String],
    paths: &[SlotPath],
    write: bool,
    root: &Path,
) -> BTreeSet<&'g String> {
    (list.iter())
        .filter(|grant| (paths.iter()).any(|path| may_admit(grant, path, write, root)))
        .collect()
}

/// Whether `grant` may admit `path`, each named from the run's folder `root` when it is relative:
/// as written, or where its folders lead. A template, a folder read below and a home folder may
/// meet once the task runs, and so may an absolute path and a relative one in a run with no
/// folder.
fn may_admit(grant: &str, path: &SlotPath, write: bool, root: &Path) -> bool {
    let SlotPath::Literal {
        path,
        descends: false,
    } = path
    else {
        return true;
    };
    let rooted = |text: &str| text.starts_with('/');
    let home = |text: &str| text.starts_with('~') || text.starts_with('$');
    if home(grant) || home(path) || (rooted(grant) != rooted(path) && !root.is_absolute()) {
        return true;
    }
    let whole = |text: &str| nika_cap::lexically_normalize(&root.join(text).to_string_lossy());
    let (grant, path) = (whole(grant), whole(path));
    admits(&grant, &path, write) || admits(&led(&grant), &led(&path), write)
}

/// Whether the one `grant` admits `path`.
fn admits(grant: &str, path: &str, write: bool) -> bool {
    let (read, written) = if write {
        (Vec::new(), vec![grant.to_owned()])
    } else {
        (vec![grant.to_owned()], Vec::new())
    };
    let mut one = Permits::new();
    one.fs = Some(FsPermits::new(read, written));
    one.allows_path(path, write)
}

/// The absolute path or grant `text` with its deepest folder that exists followed through its
/// links; as written where none is found.
fn led(text: &str) -> String {
    // A grant names its folders up to its first `*`.
    let fixed = (text.find('*')).map_or(text, |star| &text[..text[..star].rfind('/').unwrap_or(0)]);
    (Path::new(fixed).ancestors())
        .find_map(|folder| {
            let real = std::fs::canonicalize(folder).ok()?; // seam-bypass-ok: the identity of a folder a permit names, read to compare two paths; no effect, no clock, no entropy
            let rest = text.get(folder.as_os_str().len()..)?;
            let whole = format!("{}/{rest}", real.to_string_lossy());
            Some(nika_cap::lexically_normalize(&whole))
        })
        .unwrap_or_else(|| text.to_owned())
}

/// The programs an `exec:` may start: the entry that names `program` when the file lists
/// programs and the command names one.
fn programs(exec: Option<&ExecPermit>, program: Option<&str>) -> Value {
    match exec {
        None | Some(ExecPermit::No) => Value::Null,
        Some(ExecPermit::Programs(list)) => {
            let named = program.filter(|program| list.iter().any(|entry| entry == program));
            named.map_or_else(|| json!(all(list)), |program| json!([program]))
        }
        Some(_) => json!("any"),
    }
}

fn read_grants(permits: &Permits) -> &[String] {
    permits.fs.as_ref().map_or(&[], |fs| &fs.read)
}

fn write_grants(permits: &Permits) -> &[String] {
    permits.fs.as_ref().map_or(&[], |fs| &fs.write)
}

fn hosts(permits: &Permits) -> BTreeSet<&String> {
    permits
        .net
        .as_ref()
        .map(|net| all(&net.http))
        .unwrap_or_default()
}

fn all(list: &[String]) -> BTreeSet<&String> {
    list.iter().collect()
}

#[cfg(test)]
#[allow(clippy::expect_used)] // REASON: test fixtures
mod tests;
