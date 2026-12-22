// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The data-as-code sink (NEP-0006 · LAW-AUTH-0327) — the STATIC twin of
//! the runtime sink refusal. A `nika:fetch` whose RESOLVED URL path names
//! a code-bearing class (the CLOSED three-class list in
//! [`nika_cap::code_bearing_path_class`] · one predicate for the check
//! twin, the run twin, and the reference oracle) is refused
//! (`NIKA-SEC-008`) unless the task declares the honest door
//! (`lift: [{law: data-as-code, because}]` · the parser enforces the
//! non-empty because).
//!
//! Resolution at check covers the literal URL and every island over
//! `const.*` or an `inputs.*` entry carrying a declared string
//! default (the NEP-0004 resolution rules extended to the trusted const
//! root — the SINK law classifies the artifact; trust is not the question
//! here). Anything else DEFERS to the run twin (`NIKA-SEC-004` on the
//! resolved URL · NEP-0006 law 3) — never a static refusal. The
//! resolution itself is `crate::sink_url`.

use crate::sink_url::{resolve_static, url_path};
use nika_schema::Spanned;
use nika_schema::raw::{RawAction, RawWorkflow};

/// The wire code of a code-bearing fetch refusal (NEP-0006 law 1).
pub const SINK_CODE: &str = "NIKA-SEC-008";

/// One data-as-code sink finding — the check-time half of NEP-0006.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct SinkFinding {
    /// The offending task.
    pub task: String,
    /// The resolved URL whose path named a code-bearing class.
    pub url: String,
    /// The class name (teaching · the closed NEP-0006 list).
    pub class: &'static str,
    /// The matched extension.
    pub ext: &'static str,
    /// The witness sentence (class · extension · the sink it hides).
    pub detail: String,
    /// The two repairs (model as exec · or declare the inert door).
    pub fix: String,
}

impl SinkFinding {
    /// The canonical spec code this finding stamps.
    #[must_use]
    pub fn wire_code(&self) -> &'static str {
        SINK_CODE
    }
}

/// Scan a workflow for code-bearing fetches (NEP-0006 law 1) — the door
/// (law 2) silences a task, the unresolvable defers (law 3).
#[must_use]
pub fn scan_data_sink(wf: &RawWorkflow) -> Vec<SinkFinding> {
    wf.tasks
        .iter()
        .map(|t| &t.value)
        // the declared door · law 2 (non-empty by the parser)
        .filter(|task| task.data_as_code_because().is_none())
        .filter_map(|task| sink_finding_for(wf, task))
        .collect()
}

/// Whether law 1 WOULD fire on this task, the door notwithstanding — the
/// question `lift.rs` asks to judge an authored door (rule 6 ·
/// `NIKA-AUTH-011`). Asking the law itself is the point: a door judged
/// against a re-typed copy of the law's conditions would drift from it.
#[must_use]
pub fn would_fire(wf: &RawWorkflow, task: &nika_schema::raw::RawTask) -> bool {
    sink_finding_for(wf, task).is_some()
}

/// The per-task classification, door-blind. `scan_data_sink` filters the
/// door out BEFORE calling this; `would_fire` calls it WITHOUT filtering
/// — one body, two questions, no second table to drift.
fn sink_finding_for(wf: &RawWorkflow, task: &nika_schema::raw::RawTask) -> Option<SinkFinding> {
    let RawAction::Invoke(a) = &task.action else {
        return None;
    };
    let tool = a.tool()?;
    if tool.value.as_str() != "nika:fetch" {
        return None;
    }
    let template = url_arg(a.args.as_ref())?;
    // dynamic · the run twin owns it (law 3)
    let resolved = resolve_static(template, wf)?;
    // not a parseable URL · the fetch arg checks own it
    let path = url_path(&resolved)?;
    // the unbounded inert world
    let (class, ext) = nika_cap::code_bearing_path_class(&path)?;
    Some(SinkFinding {
        task: task.id.value.clone(),
        url: resolved.clone(),
        class,
        ext,
        detail: format!(
            "fetches a code-bearing artifact ({class} class · `{ext}`) · {resolved} is a \
             program, not data: the read hides an execution sink (NEP-0006 law 1)"
        ),
        fix: "model the acquisition as the exec it feeds (exec: + a program permit) · or \
              declare the door on the task (lift: law: data-as-code)"
            .to_owned(),
    })
}

/// The `url` argument's raw string — literal or template alike (unlike
/// the taint lane's `string_arg`, which wants templates only).
fn url_arg(args: Option<&Spanned<serde_json::Value>>) -> Option<&str> {
    args?.value.get("url")?.as_str()
}
