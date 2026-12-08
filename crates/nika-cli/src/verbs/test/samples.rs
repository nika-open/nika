// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What `nika test` says about the samples of a case file: the
//! refusal of a case file it cannot serve, the line under every verdict that
//! says what the run simulated, and the samples the run did not serve. Pure
//! renderers, counted from the run's outcome (`nika_runtime::ModelSteps`),
//! never from its frames: the verb prints them.

use std::fmt::Write as _;

use nika_runtime::{AnswerUnused, ModelSteps, SampleRefusal, UnusedSample};

/// The line under every verdict: what the run simulated — the model steps
/// samples answered, the ones the mock default answered, that no model was
/// called, and what such a run does not judge.
pub(super) fn simulated_line(steps: &ModelSteps) -> String {
    let total = steps.from_samples.saturating_add(steps.from_model);
    let mut parts = vec!["simulated".to_owned()];
    if total == 0 {
        parts.push("no model step ran".to_owned());
    } else {
        let noun = if total == 1 {
            "model step"
        } else {
            "model steps"
        };
        parts.push(format!(
            "{} of {total} {noun} answered from samples",
            steps.from_samples
        ));
        parts.push(format!("{} by the mock default", steps.from_model));
        parts.push("no model was called".to_owned());
    }
    if steps.agent_from_samples > 0 {
        parts.push("agent tools not run".to_owned());
    }
    parts.push("not judged: what a real model answers".to_owned());
    parts.join(" · ")
}

/// A case file the run cannot serve, spoken: every reason, one per line.
/// No task ran.
pub(super) fn refused_text(path: &str, refusals: &[SampleRefusal]) -> String {
    let mut out = format!("nika test: the case file {path} cannot be served, so no task ran\n");
    for refusal in refusals {
        let _ = writeln!(out, "  {refusal}");
    }
    out.push_str(
        "  a case file is data: {\"nika_case\": 1, \"samples\": {\"<task>\": {\"answer\": …, \
         \"items\": {\"<n>\": …}}}}\n",
    );
    out
}

/// One line per sample the run did not serve, as `nika run` names an unused
/// `--answer`: a note on stderr, never a verdict.
pub(super) fn unused_lines(steps: &ModelSteps) -> Vec<String> {
    steps.unused.iter().map(unused_line).collect()
}

/// What is said of one unused sample: its task (and item), and why.
fn unused_line(unused: &UnusedSample) -> String {
    let task = unused.task();
    match unused {
        UnusedSample::Item { item, .. } => format!(
            "sample {task} item {item} was not used: its task ran, and no item {item} was \
             dispatched"
        ),
        UnusedSample::Task {
            why: AnswerUnused::WhenClosed,
            ..
        } => format!("sample {task} was not used: its when: closed, so its step did not run"),
        UnusedSample::Task {
            why: AnswerUnused::Skipped,
            ..
        } => format!("sample {task} was not used: its task was skipped, so its step did not run"),
        _ => format!("sample {task} was not used: the run ended before reaching it"),
    }
}
