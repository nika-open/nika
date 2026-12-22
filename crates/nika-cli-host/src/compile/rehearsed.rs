// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The one line the screen gives of a rehearsal that stopped (nika-open/nika#2566): why nothing
//! is READY when the rehearsal refused the candidate, or what a READY file met there that is not
//! held against it. Every fact is the last report's, which `--json` holds whole.

use nika_display::render::escape_controls;
use nika_onboard::compile::{CompileOutcome, CompileStatus, rehearse::plain};
use serde_json::Value;

#[cfg(test)]
mod tests;

/// The line for `out`, when its last rehearsal stopped.
pub(super) fn line(out: &CompileOutcome) -> Option<String> {
    let reports = &out.provenance.decision.as_ref()?["rehearsal"]["reports"];
    let report = reports.as_array()?.last()?;
    let met = report["partial"]["stopped"].as_str().map(str::to_owned);
    if out.status == CompileStatus::Ready {
        let met = one_line(&met?);
        return Some(format!(
            "told · rehearsal · {met} · the workflow is ready: this is not held against it\n"
        ));
    }
    let refused = report["decision"]["kind"] == "repair"
        && (out.diagnostics.iter()).any(|finding| finding.target == "rehearsal");
    let cause = met.or_else(|| whole(&report["outcome"]))?;
    refused.then(|| format!("cause · rehearsal · {}\n", one_line(&cause)))
}

/// What stopped the rehearsal of a whole candidate, from its outcome.
fn whole(outcome: &Value) -> Option<String> {
    let text = |key: &str| outcome[key].as_str().unwrap_or_default();
    match text("kind") {
        "failed" => {
            let said = plain(text("code"), text("message"));
            Some(format!("task {} stops: {said}", text("task")))
        }
        "missing" => {
            let outputs = outcome["outputs"].as_array()?.iter();
            let outputs: Vec<&str> = outputs.filter_map(Value::as_str).collect();
            Some(format!("the run did not write {}", outputs.join(", ")))
        }
        "not_run" => Some(text("reason").to_owned()),
        _ => None,
    }
}

/// `text` on one line of the screen. It quotes the person's files, so what drives a terminal in
/// them (an escape sequence, a change of direction) is written out, as `nika run` writes it.
fn one_line(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    escape_controls(&line).into_owned()
}
