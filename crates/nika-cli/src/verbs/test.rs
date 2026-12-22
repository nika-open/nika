// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `nika test <file>` — the golden test (F7 · workflows you can CI).
//!
//! check the workflow (the ADR-092 ladder · audit BEFORE run) · run it
//! under the SIMULATED plane — the MODEL is `mock/echo` (offline · zero
//! key · deterministic + schema-conformant since F3) AND real effects
//! are refused (P0-16 · no network, no subprocess, no writes: a task
//! that needs one fails with « effects disabled under `nika test` » —
//! it never silently performs it) · capture the typed `outputs:` as ONE
//! canonical JSON document · compare against the sibling golden
//! `<file>.golden.json`. `--update` (re)writes the golden instead.
//!
//! ```text
//! check dirty  → the findings render · exit 2
//! mock run ✗   → the failure card · exit 1
//! no golden    → how to create one · exit 3
//! mismatch     → a readable per-path diff · exit 1
//! match        → exit 0
//! ```
//!
//! A CASE (#1400 · the rule author's table): `--case <name>` pins the
//! golden as `<file>.<name>.golden.json` and `--var KEY=VALUE` binds the
//! case's inputs through the same door `run --var` uses — one workflow,
//! N cases, N goldens. `--var` without `--case` is refused: a case is a
//! file, and a golden needs its name.
//!
//! A CASE FILE: `<file>.case.json`, or `<file>.<name>.case.json`
//! under `--case`, named by the same stem as the golden, gives a model step
//! a SAMPLE answer in place of the mock's, so a branch the mock default
//! never takes is rehearsed offline. It is data, never a program
//! (`nika_runtime::SampleBook`): every sample is judged against its task
//! before any task runs, and a refusal exits 2, as a dirty check does. No
//! case file: the run is unchanged. The second line of every verdict says
//! what was simulated, counted from the run's outcome: the model steps
//! samples answered and the ones the mock default answered.
//!
//! A case file also keeps the case's INPUTS and what must hold of its
//! outputs, its EXPECTATIONS (#2274 · #2303 · the `case_file` module):
//! `nika test <file> --case <name>` is then the whole command, `--update`
//! with `--var` writes the inputs, and an expectation the run breaks fails
//! the case and refuses `--update`, naming it. With no `--case`, every case
//! the folder holds for the file runs, one verdict each.

// Like `run`, the verb owns its streams (verdict/diff on stdout ·
// diagnostics on stderr) — the same sanctioned exemption.
#![allow(clippy::disallowed_macros, clippy::print_stdout, clippy::print_stderr)]

mod case_file;
mod samples;
#[cfg(test)]
mod samples_tests;

use std::collections::BTreeSet;
use std::fmt::Write as _;

use serde_json::Value;

use super::run::MockRun;
use crate::Theme;
use crate::display::theme::Role;
use crate::verbs::exit;

/// Readable-diff budget — enough to see the shape of a drift without
/// flooding a CI log when a whole subtree changed.
const DIFF_LINE_CAP: usize = 20;

/// stdin (`-`) is `load_checked`'s seam, but this verb needs the FILE
/// twice over: the golden lives beside it (`<file>.golden.json`) and a
/// dirty doc re-renders through `check::run` — which would re-read an
/// already-consumed stdin and report a lying parse error. Refused with
/// guidance (spec §4: environment · exit 3).
fn refuse_stdin() -> u8 {
    eprintln!(
        "nika test: stdin (`-`) is not supported — the golden lives beside the file (<file>.golden.json)"
    );
    3
}

/// The `nika test <file> [--update]` verb (spec §4 exit contract).
#[must_use]
pub fn run(file: &str, update: bool, theme: Theme) -> u8 {
    run_with_answers(file, update, &[], theme)
}

fn capture_answered_outputs(
    wf: &nika_schema::raw::RawWorkflow,
    report: &nika_check::CheckReport,
    skills: std::collections::BTreeMap<String, String>,
    (answer, samples): (&[String], nika_runtime::SampleBook),
    (inputs, facts): (super::run::inputs::ValidatedInputs, nika_runtime::RunFacts),
    theme: Theme,
    withheld: &nika_runtime::connections::WithheldStores,
) -> Result<MockRun, u8> {
    let answers = nika_dap::resume::parse_answers(answer, wf).map_err(|message| {
        eprintln!("nika test: environment: {message}");
        exit::ENV
    })?;
    for task_id in answers.keys() {
        let is_prompt = wf.tasks.iter().any(|task| {
            task.value.id.value == *task_id
                && matches!(
                    &task.value.action,
                    nika_schema::raw::RawAction::Invoke(invoke)
                        if invoke.tool().map(|tool| tool.value.as_str()) == Some("nika:prompt")
                )
        });
        if !is_prompt {
            eprintln!(
                "nika test: environment: --answer {task_id}: only a direct `nika:prompt` task is answerable under the mock plane"
            );
            return Err(exit::ENV);
        }
    }
    super::run::capture_mock_outputs_with_answers(
        wf,
        report,
        skills,
        (answers, samples),
        inputs,
        facts,
        theme,
        withheld,
    )
    .map_err(|message| {
        eprintln!("nika test: environment: {message}");
        exit::ENV
    })
}

/// The golden test with explicit answers for blocking `nika:prompt` tasks.
///
/// An answer is an operator decision for this invocation. It never edits the
/// workflow and therefore never turns a security gate into a headless default.
#[must_use]
pub fn run_with_answers(file: &str, update: bool, answer: &[String], theme: Theme) -> u8 {
    run_case(file, update, answer, (&[], None), theme)
}

/// `--at <INSTANT>` as the run is told it: an RFC 3339 instant, bare UTC or
/// zoned (the `arm fire --now` reading).
fn parse_at(text: &str) -> Result<nika_types::timestamp::Timestamp, String> {
    let instant = text
        .parse::<jiff::Timestamp>()
        .or_else(|_| text.parse::<jiff::Zoned>().map(|zoned| zoned.timestamp()))
        .map_err(|_| format!("--at `{text}` is not an RFC 3339 instant — 2026-10-16T09:00:00Z"))?;
    i64::try_from(instant.as_nanosecond())
        .map(nika_types::timestamp::Timestamp::from_unix_ns)
        .map_err(|_| format!("--at `{text}` is outside the run clock's range"))
}

/// A case name is a file-name fragment: letters, digits, `_` and `-`.
fn valid_case_name(case: &str) -> bool {
    !case.is_empty()
        && case
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
}

/// The stem every file of a case is named by: the workflow file itself, or
/// `<file>.<case>` under `--case` (#1400). The golden and the case file each
/// add their own suffix to it (no extension surgery), so one rule names both.
fn case_stem(file: &str, case: Option<&str>) -> String {
    case.map_or_else(|| file.to_owned(), |c| format!("{file}.{c}"))
}

/// The golden beside the file — `<file>.golden.json`, or the case's own
/// `<file>.<case>.golden.json` (#1400).
fn case_golden_path_of(file: &str, case: Option<&str>) -> String {
    format!("{}.golden.json", case_stem(file, case))
}

/// The case file beside the file — `<file>.case.json`, or the
/// case's own `<file>.<case>.case.json`: the samples that answer its model
/// steps.
fn case_file_path_of(file: &str, case: Option<&str>) -> String {
    format!("{}.case.json", case_stem(file, case))
}

/// The flags a re-run must repeat, echoed into the teaching lines.
fn case_suffix(vars: &[String], case: Option<&str>) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    if let Some(case) = case {
        let _ = write!(out, " --case {case}");
    }
    for var in vars {
        let _ = write!(out, " --var {var}");
    }
    out
}

/// The two refusals a case can earn before anything runs: `--var` with
/// no `--case` to pin under, and a case name that is not a file-name
/// fragment. `None` when the case is well-formed.
fn refuse_malformed_case(file: &str, vars: &[String], case: Option<&str>) -> Option<u8> {
    if !vars.is_empty() && case.is_none() {
        eprintln!(
            "nika test: a case is a FILE — `--var` needs `--case <name>`: the golden then \
             pins beside the workflow as `{file}.<name>.golden.json` (one workflow · N \
             cases · N goldens); without a case the single golden is `{file}.golden.json` \
             and a bound value has nowhere to live"
        );
        return Some(exit::ENV);
    }
    if let Some(case) = case
        && !valid_case_name(case)
    {
        eprintln!(
            "nika test: --case `{case}` is not a file-name fragment — letters, digits, `_` \
             and `-` only (it names `{file}.<case>.golden.json`)"
        );
        return Some(exit::ENV);
    }
    None
}

/// Every case the folder holds for `file`, one verdict each, then one line
/// that counts them (#2274): the default case when its golden or case file
/// exists, then each `<file>.<name>.golden.json` or `<file>.<name>.case.json`
/// by name. With no named case, the default case alone, as before. The exit
/// status is the first case's that did not hold, in that order.
#[must_use]
pub fn run_every_case_at(file: &str, answer: &[String], at: Option<&str>, theme: Theme) -> u8 {
    let named = case_names(file);
    if named.is_empty() {
        return run_case_at(file, false, answer, (&[], None), at, theme);
    }
    let default = std::path::Path::new(&case_golden_path_of(file, None)).exists()
        || std::path::Path::new(&case_file_path_of(file, None)).exists();
    let cases: Vec<Option<&str>> = (default.then_some(None).into_iter())
        .chain(named.iter().map(|name| Some(name.as_str())))
        .collect();
    let mut failed: Vec<&str> = Vec::new();
    let mut first = exit::OK;
    for case in &cases {
        println!(
            "{}",
            theme.paint(Role::Dim, &format!("case {}", case.unwrap_or("(default)")))
        );
        // #2336 · a named golden no case file holds the inputs of is refused before it runs:
        // the run would read the workflow's defaults, or fail on its required inputs.
        let code = match case {
            Some(name) if orphan_golden(file, name) => {
                println!("{}", orphan_line(file, name, theme));
                exit::FILE
            }
            _ => run_case_at(file, false, answer, (&[], *case), at, theme),
        };
        if code != exit::OK {
            failed.push(case.unwrap_or("(default)"));
            if first == exit::OK {
                first = code;
            }
        }
    }
    let held = cases.len() - failed.len();
    let tail = if failed.is_empty() {
        String::new()
    } else {
        format!(" · failed: {}", failed.join(", "))
    };
    println!(
        "{} · {held} held{tail}",
        crate::text::count(cases.len(), "case")
    );
    first
}

/// Whether the case `name` of `file` is a pinned golden with no case file beside it (#2336).
fn orphan_golden(file: &str, name: &str) -> bool {
    std::path::Path::new(&case_golden_path_of(file, Some(name))).exists()
        && !std::path::Path::new(&case_file_path_of(file, Some(name))).exists()
}

/// What a pinned golden with no case file is told (#2336): which file is missing, and the two
/// ways out.
fn orphan_line(file: &str, name: &str, theme: Theme) -> String {
    format!(
        "{} {} is pinned and no case file holds its inputs: write {} \
         (`nika test {file} --case {name} --update --var <key>=<value>` writes it), \
         or remove the pinned file",
        theme.paint(Role::Bad, if theme.ascii { "X" } else { "✖" }),
        case_golden_path_of(file, Some(name)),
        case_file_path_of(file, Some(name)),
    )
}

/// The names of the cases the folder holds for `file`: the `<name>` of each
/// `<file>.<name>.golden.json` and `<file>.<name>.case.json`, sorted.
fn case_names(file: &str) -> Vec<String> {
    let path = std::path::Path::new(file);
    let Some(base) = path.file_name().and_then(|name| name.to_str()) else {
        return Vec::new();
    };
    let dir = path.parent().filter(|dir| !dir.as_os_str().is_empty());
    let Ok(entries) = std::fs::read_dir(dir.unwrap_or_else(|| std::path::Path::new("."))) else {
        return Vec::new();
    };
    let prefix = format!("{base}.");
    let mut names: Vec<String> = (entries.filter_map(Result::ok))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter_map(|name| {
            let rest = name.strip_prefix(&prefix)?;
            let case =
                (rest.strip_suffix(".golden.json")).or_else(|| rest.strip_suffix(".case.json"))?;
            valid_case_name(case).then(|| case.to_owned())
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

/// The golden test of one CASE: `vars` bind the inputs (the `run --var`
/// door), `case` names the golden. See the module doc.
#[must_use]
pub fn run_case(
    file: &str,
    update: bool,
    answer: &[String],
    (vars, case): (&[String], Option<&str>),
    theme: Theme,
) -> u8 {
    run_case_at(file, update, answer, (vars, case), None, theme)
}

/// [`run_case`] with the run placed at an instant (`--at`, RFC 3339):
/// `${{ run.scheduled_for }}` reads it (spec 04 §`run`), as in a run fired for
/// that slot. Without it the run reads its own start.
#[must_use]
pub fn run_case_at(
    file: &str,
    update: bool,
    answer: &[String],
    (vars, case): (&[String], Option<&str>),
    at: Option<&str>,
    theme: Theme,
) -> u8 {
    if file == "-" {
        return refuse_stdin();
    }
    if let Some(code) = refuse_malformed_case(file, vars, case) {
        return code;
    }
    let facts = match at.map(parse_at).transpose() {
        Ok(at) => at.map_or_else(nika_runtime::RunFacts::default, nika_runtime::RunFacts::at),
        Err(why) => {
            eprintln!("nika test: {why}");
            return exit::ENV;
        }
    };
    // ── Audit BEFORE run — the same gate `nika run` holds ───────────
    let (wf, report) = match crate::verbs::load_checked(file) {
        Ok(pair) => pair,
        Err(out) => {
            eprintln!("nika test: {}", out.text.trim_end());
            return out.code;
        }
    };
    // #473 · a golden pins the run WITH its skills composed, never without.
    let resolved = crate::verbs::resolve_workflow_skills(&wf, crate::verbs::workflow_base(file));
    if !report.is_clean() || !resolved.findings.is_empty() {
        // The SAME findings `nika check` renders — a dirty file never
        // pins (or judges) a golden.
        let out = crate::verbs::check::run(file, false, false, None, theme);
        print!("{}", out.text);
        return out.code;
    }

    // Spec 02 §Project files: no run carries project files yet, the mock run included.
    if let Some(code) = refuse_project_files(file, &wf) {
        return code;
    }
    // The case file: its inputs, its expectations, and its samples, each
    // sample judged against its task before any task runs.
    let case_path = case_file_path_of(file, case);
    let (mut case_file, samples) = match read_case(&case_path, &wf) {
        Ok(read) => read,
        Err(code) => return code,
    };

    // ── The mock run (simulated plane · offline · deterministic) ──────
    let pairs = match case_pairs(&wf, &case_file, (vars, case), (file, update)) {
        Ok(pairs) => pairs,
        Err(code) => return code,
    };
    let inputs = match bind_inputs(&wf, &pairs) {
        Ok(inputs) => inputs,
        Err(code) => return code,
    };
    // ADR-157 · the stores a run withholds, from the workflow's folder and the working directory.
    let withheld = nika_cli_host::oracle::withheld_stores(crate::verbs::workflow_base(file));
    let captured = capture_answered_outputs(
        &wf,
        &report,
        resolved.texts,
        (answer, samples),
        (inputs, facts),
        theme,
        &withheld,
    );
    let MockRun {
        code,
        outputs,
        steps,
    } = match captured {
        Ok(run) => run,
        Err(code) => return code,
    };
    let voice = Voice {
        theme,
        steps: &steps,
    };
    let verdict = judge_run(
        file,
        (code, &outputs),
        (update, (vars, case)),
        (&case_file, &voice),
    );
    // An `--update` that pinned the golden pins the inputs `--var` bound too.
    if update && verdict == exit::OK && !vars.is_empty() {
        return pin_case_inputs(&wf, (&mut case_file, &case_path), (file, vars, case), theme);
    }
    verdict
}

/// The case file at `path` and its samples, each judged against its task
/// before any task runs: an unreadable file is the environment's, a
/// malformed one or a refused sample the file's.
fn read_case(
    path: &str,
    wf: &nika_schema::raw::RawWorkflow,
) -> Result<(case_file::CaseFile, nika_runtime::SampleBook), u8> {
    let case_file = match case_file::CaseFile::read(path) {
        Ok(case_file) => case_file,
        Err(case_file::Unread::Environment(why)) => {
            eprintln!("nika test: environment: {why}");
            return Err(exit::ENV);
        }
        Err(case_file::Unread::File(why)) => {
            eprintln!("nika test: {why}");
            return Err(exit::FILE);
        }
    };
    let samples = admitted_samples(path, case_file.samples_text().as_deref(), wf)?;
    Ok((case_file, samples))
}

/// Write the inputs `--var` bound into the case file, after an `--update`
/// pinned its golden, and say that the case's name is now the whole command.
fn pin_case_inputs(
    wf: &nika_schema::raw::RawWorkflow,
    (case_file, case_path): (&mut case_file::CaseFile, &str),
    (file, vars, case): (&str, &[String], Option<&str>),
    theme: Theme,
) -> u8 {
    case_file.pin_inputs(pinned_inputs(wf, vars));
    if let Err(e) = std::fs::write(case_path, case_file.text()) {
        eprintln!("nika test: environment: cannot write {case_path}: {e}");
        return exit::ENV;
    }
    println!(
        "  inputs pinned · {} — `nika test {file}{}` is the whole command",
        crate::verbs::linked_path(theme, case_path),
        case_suffix(&[], case)
    );
    exit::OK
}

/// The `--var` pairs a case runs with: its case file's inputs, then the
/// command line's. Without `--update`, a `--var` may not change a value the
/// case pins: two callers typing two values would test two things under one
/// name (#2274).
fn case_pairs(
    wf: &nika_schema::raw::RawWorkflow,
    case_file: &case_file::CaseFile,
    (vars, case): (&[String], Option<&str>),
    (file, update): (&str, bool),
) -> Result<Vec<String>, u8> {
    let pinned = case_file.input_pairs();
    if !update && !vars.is_empty() && !pinned.is_empty() {
        let typed = |pairs: &[String]| super::run::inputs::parse_var_overrides(pairs, wf);
        if let (Ok(given), Ok(held)) = (typed(vars), typed(&pinned))
            && let Some(name) = (given.values.iter())
                .find(|(name, value)| held.values.get(*name).is_some_and(|h| h != *value))
                .map(|(name, _)| name)
        {
            eprintln!(
                "nika test: the case pins `{name}` — run it as it is \
                 (`nika test {file}{}`), or re-pin it: `nika test {file}{} --update`",
                case_suffix(&[], case),
                case_suffix(vars, case)
            );
            return Err(exit::ENV);
        }
    }
    Ok(pinned.into_iter().chain(vars.iter().cloned()).collect())
}

/// The values `--var` bound, as the case file keeps them: typed by the
/// workflow's declarations, and an `@env:` read kept as the read, never its
/// value.
fn pinned_inputs(
    wf: &nika_schema::raw::RawWorkflow,
    vars: &[String],
) -> std::collections::BTreeMap<String, Value> {
    let typed = super::run::inputs::parse_var_overrides(vars, wf)
        .map(|inputs| inputs.values)
        .unwrap_or_default();
    (vars.iter())
        .filter_map(|pair| pair.split_once('='))
        .filter_map(|(name, raw)| {
            let kept = if raw.starts_with("@env:") {
                Value::String(raw.to_owned())
            } else {
                typed.get(name)?.clone()
            };
            Some((name.to_owned(), kept))
        })
        .collect()
}

/// The verdict of a run that finished: a failed mock run, then the golden
/// written (`--update`) or judged. Each sample the run did not serve is
/// named on stderr first, as `nika run` names an unused `--answer`.
fn judge_run(
    file: &str,
    (code, outputs): (u8, &std::collections::BTreeMap<String, Value>),
    (update, (vars, case)): (bool, (&[String], Option<&str>)),
    (case_file, voice): (&case_file::CaseFile, &Voice<'_>),
) -> u8 {
    for line in samples::unused_lines(voice.steps) {
        eprintln!("nika test: {line}");
    }
    let golden_path = case_golden_path_of(file, case);
    if code != exit::OK {
        eprintln!(
            "nika test: the mock run failed (exit {code}) — a golden pins a \
             GREEN run · fix the workflow first. If a blocking `nika:prompt` \
             needs a decision, rerun with `--answer TASK=VALUE`; never add a \
             headless default to a security gate"
        );
        eprintln!("{}", voice.simulated());
        return code;
    }

    let actual = match serde_json::to_value(outputs) {
        Ok(value) => value,
        Err(e) => {
            eprintln!("nika test: environment: cannot serialize outputs: {e}");
            return exit::ENV;
        }
    };

    // ── The case's own expectations hold first, `--update` included ──
    let broken = case_file.broken(&actual);
    if !broken.is_empty() {
        print!(
            "{}",
            render_broken(&case_file_path_of(file, case), &broken, update, voice)
        );
        return exit::WORKFLOW;
    }

    // ── `--update` — (re)write the golden and stop ───────────────────
    if update {
        return write_golden(&golden_path, &actual, voice);
    }

    // ── Compare against the golden ───────────────────────────────────
    judge_against_golden(file, &golden_path, &actual, (vars, case), voice)
}

/// How a verdict is spoken: its theme, and what the run simulated, said on
/// the second line of every verdict.
struct Voice<'a> {
    theme: Theme,
    steps: &'a nika_runtime::ModelSteps,
}

impl Voice<'_> {
    /// A verdict's second line: what the run simulated.
    fn simulated(&self) -> String {
        let line = samples::simulated_line(self.steps);
        format!("  {}", self.theme.paint(Role::Dim, &line))
    }
}

/// The samples of the case file at `path`, admitted against `wf` before
/// any task runs: an empty book when there is no case file. A
/// refusal speaks every reason and exits 2, as a dirty check does; a file
/// that cannot be read is the environment's.
fn admitted_samples(
    path: &str,
    text: Option<&str>,
    wf: &nika_schema::raw::RawWorkflow,
) -> Result<nika_runtime::SampleBook, u8> {
    let Some(text) = text else {
        return Ok(nika_runtime::SampleBook::default());
    };
    nika_runtime::SampleBook::admit(text, wf).map_err(|refusals| {
        print!("{}", samples::refused_text(path, &refusals));
        exit::FILE
    })
}

/// A run does not carry project files yet (spec 02 §Project files): the mock run of a workflow
/// that names one is refused before any task, as `nika run` refuses it.
fn refuse_project_files(file: &str, wf: &nika_schema::raw::RawWorkflow) -> Option<u8> {
    let files = nika_schema::project_file_refs(wf);
    let (task, field, first) = files.first()?;
    eprintln!(
        "nika test: `{file}` task `{task}` names the project file {field} `{}`: a run does not carry project files yet, so the mock run is refused before any task",
        first.path.value
    );
    Some(exit::FILE)
}

/// Bind the case's inputs through the `run --var` door: the parse, then
/// the required-inputs refusal — both spoken in this verb's voice.
fn bind_inputs(
    wf: &nika_schema::raw::RawWorkflow,
    vars: &[String],
) -> Result<super::run::inputs::ValidatedInputs, u8> {
    let inputs = match super::run::inputs::parse_var_overrides(vars, wf) {
        Ok(inputs) => inputs,
        Err(message) => {
            eprintln!("nika test: environment: {message}");
            return Err(exit::ENV);
        }
    };
    if let Some(err) = nika_runtime::required_inputs_refusal(wf, &inputs.values) {
        eprintln!("nika test: environment: {err}");
        return Err(exit::ENV);
    }
    Ok(inputs)
}

/// Read the golden, compare, and speak the verdict (match · mismatch ·
/// the no-golden teaching · an unreadable pin).
fn judge_against_golden(
    file: &str,
    golden_path: &str,
    actual: &Value,
    (vars, case): (&[String], Option<&str>),
    voice: &Voice<'_>,
) -> u8 {
    let raw = match std::fs::read_to_string(golden_path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let suffix = case_suffix(vars, case);
            print!(
                "{}",
                missing_golden_hint(file, golden_path, &suffix, &voice.simulated())
            );
            return exit::ENV;
        }
        Err(e) => {
            eprintln!("nika test: environment: cannot read {golden_path}: {e}");
            return exit::ENV;
        }
    };
    let expected: Value = match serde_json::from_str(&raw) {
        Ok(value) => value,
        Err(e) => {
            eprintln!(
                "nika test: environment: {golden_path} is not valid JSON ({e}) \
                 — re-pin it with `nika test {file} --update{}`",
                case_suffix(vars, case)
            );
            return exit::ENV;
        }
    };

    if &expected == actual {
        // The match verdict says WHAT was pinned, not just that it holds:
        // top-level output keys + the canonical document's byte size.
        let theme = voice.theme;
        let keys = actual.as_object().map_or(0, serde_json::Map::len);
        let bytes = crate::display::shape::fmt_bytes(canonical_json(actual).len());
        let key_word = if keys == 1 { "key" } else { "keys" };
        println!(
            "{} golden match · {keys} {key_word} · {bytes} {}",
            theme.paint(Role::Good, if theme.ascii { "ok" } else { "✔" }),
            theme.paint(
                Role::Dim,
                &format!("· {}", crate::verbs::linked_path(theme, golden_path)),
            )
        );
        println!("{}", voice.simulated());
        return exit::OK;
    }
    print!(
        "{}",
        render_mismatch(
            (file, &case_suffix(vars, case)),
            golden_path,
            &expected,
            actual,
            voice
        )
    );
    exit::WORKFLOW
}

/// The verdict of a run that breaks its case's own expectations: each one,
/// what it states and what the run gave, then why no golden was written on
/// an `--update`.
fn render_broken(
    case_path: &str,
    broken: &[case_file::Broken],
    update: bool,
    voice: &Voice<'_>,
) -> String {
    let theme = voice.theme;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{} the case's expectations do not hold {}",
        theme.paint(Role::Bad, if theme.ascii { "X" } else { "✖" }),
        theme.paint(
            Role::Dim,
            &format!("· {}", crate::verbs::linked_path(theme, case_path)),
        )
    );
    let _ = writeln!(out, "{}", voice.simulated());
    for miss in broken {
        let gave = miss
            .actual
            .as_ref()
            .map_or_else(|| "nothing".to_owned(), brief);
        let _ = writeln!(
            out,
            "  ! {} · expected {} → run {gave}",
            miss.path,
            brief(&miss.expected)
        );
    }
    if update {
        let _ = writeln!(
            out,
            "\n  no golden written: the case states what must hold, and this run breaks it · \
             fix the workflow, or change the expectation in the case file if the rule changed"
        );
    }
    out
}

/// Serialize the canonical golden document: pretty 2-space JSON, key-sorted
/// (`serde_json` maps are `BTreeMap`-backed · deterministic bytes), trailing
/// newline (a POSIX text file · clean diffs in the user's own VCS).
fn canonical_json(value: &Value) -> String {
    let mut text = serde_json::to_string_pretty(value).unwrap_or_else(|_| "{}".to_owned());
    text.push('\n');
    text
}

/// Write the golden (the `--update` arm) and report where it landed, then
/// what the run simulated.
fn write_golden(golden_path: &str, actual: &Value, voice: &Voice<'_>) -> u8 {
    if let Err(e) = std::fs::write(golden_path, canonical_json(actual)) {
        eprintln!("nika test: environment: cannot write {golden_path}: {e}");
        return exit::ENV;
    }
    let theme = voice.theme;
    println!(
        "{} golden written {}",
        theme.paint(Role::Good, if theme.ascii { "ok" } else { "✔" }),
        theme.paint(
            Role::Dim,
            &format!("· {}", crate::verbs::linked_path(theme, golden_path)),
        )
    );
    println!("{}", voice.simulated());
    println!("  review it once, commit it — `nika test` now guards this workflow");
    exit::OK
}

/// The no-golden-yet teaching text (exit 3 · the operator asked to compare
/// against a pin that does not exist — say exactly how to create it), what
/// the run simulated on its second line.
fn missing_golden_hint(file: &str, golden_path: &str, suffix: &str, simulated: &str) -> String {
    format!(
        "nika test · no golden yet for {file}\n{simulated}\n\
         \n  the golden pins this workflow's typed `outputs:` under the simulated\n\
         \x20 plane (mock model · effects refused · offline · deterministic) —\n\
         \x20 future runs must match it.\n\
         \n  create it:   nika test {file} --update{suffix}\n\
         \x20 then commit: {golden_path}\n\
         \x20 a rule table: one case per `--case <name>` (its own golden) · bind\n\
         \x20 its inputs with `--var KEY=VALUE`\n"
    )
}

/// Render the mismatch verdict + what the run simulated + the readable
/// per-path diff.
fn render_mismatch(
    (file, suffix): (&str, &str),
    golden_path: &str,
    expected: &Value,
    actual: &Value,
    voice: &Voice<'_>,
) -> String {
    let theme = voice.theme;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{} outputs drifted from the golden {}",
        theme.paint(Role::Bad, if theme.ascii { "X" } else { "✖" }),
        theme.paint(
            Role::Dim,
            &format!("· {}", crate::verbs::linked_path(theme, golden_path)),
        )
    );
    let _ = writeln!(out, "{}", voice.simulated());
    for line in diff_lines(expected, actual) {
        let _ = writeln!(out, "  {line}");
    }
    // The ONE hint vocabulary (`label: command`) — same form as the
    // failure card's fix hint and the run epilogue's explore hint.
    let _ = writeln!(
        out,
        "\n  intended? {}",
        crate::display::vocab::hint(
            theme,
            "re-baseline",
            &format!("nika test {file}{suffix} --update")
        )
    );
    out
}

/// The readable diff: one line per divergent JSON path, capped.
fn diff_lines(expected: &Value, actual: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    diff_at("outputs", expected, actual, &mut lines);
    if lines.len() > DIFF_LINE_CAP {
        let more = lines.len() - DIFF_LINE_CAP;
        lines.truncate(DIFF_LINE_CAP);
        lines.push(format!(
            "… and {}",
            crate::text::count(more, "more difference")
        ));
    }
    lines
}

/// Walk both trees, reporting the FIRST divergence per path (`golden →
/// run` orientation: the golden is the contract, the run is the accused).
fn diff_at(path: &str, expected: &Value, actual: &Value, out: &mut Vec<String>) {
    match (expected, actual) {
        (Value::Object(e), Value::Object(a)) => {
            let keys: BTreeSet<&String> = e.keys().chain(a.keys()).collect();
            for key in keys {
                let child = format!("{path}.{key}");
                match (e.get(key.as_str()), a.get(key.as_str())) {
                    (Some(ev), Some(av)) => diff_at(&child, ev, av, out),
                    (Some(ev), None) => {
                        out.push(format!("- {child} · missing (golden has {})", brief(ev)));
                    }
                    (None, Some(av)) => {
                        out.push(format!("+ {child} · not in the golden ({})", brief(av)));
                    }
                    (None, None) => {}
                }
            }
        }
        (Value::Array(e), Value::Array(a)) => {
            if e.len() != a.len() {
                out.push(format!("~ {path} · length {} → {}", e.len(), a.len()));
            }
            for (i, (ev, av)) in e.iter().zip(a.iter()).enumerate() {
                diff_at(&format!("{path}[{i}]"), ev, av, out);
            }
        }
        (e, a) if e != a => {
            out.push(format!("~ {path} · golden {} → run {}", brief(e), brief(a)));
        }
        _ => {}
    }
}

/// One-line value preview for diff rows (long strings elided mid-value —
/// the diff names WHERE, the golden file holds the full WHAT).
fn brief(value: &Value) -> String {
    const CAP: usize = 80;
    let mut text = value.to_string();
    if text.chars().count() > CAP {
        text = format!("{}…", text.chars().take(CAP).collect::<String>());
    }
    text
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A noiseless theme — the tests exercise verdicts, not paint.
    fn plain_theme() -> Theme {
        Theme::new(false, true, false)
    }

    /// The sibling golden of a run with no `--case`.
    fn golden_path_of(file: &str) -> String {
        case_golden_path_of(file, None)
    }

    /// A deterministic mock workflow with a typed `outputs:` block.
    const GOLDEN_WF: &str = "nika: golden-fixture\nmodel: mock/echo\ntasks:\n  gen:\n    infer: { prompt: \"say hi\" }\noutputs:\n  reply: ${{ tasks.gen.output }}\n";

    fn stage(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join("nika-cli-test-verb");
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let path = dir.join(name);
        std::fs::write(&path, GOLDEN_WF).expect("fixture written");
        // A stale golden from a previous run must not leak across tests.
        std::fs::remove_file(golden_path_of(&path.to_string_lossy())).ok();
        path
    }

    /// `--update` writes the golden · the immediate re-run matches (the
    /// pin → guard loop that makes a workflow CI-able).
    #[test]
    fn update_writes_the_golden_and_the_rerun_matches() {
        let wf = stage("update-then-match.nika");
        let file = wf.to_string_lossy();

        assert_eq!(run(&file, true, plain_theme()), exit::OK, "--update pins");
        let golden = golden_path_of(&file);
        let raw = std::fs::read_to_string(&golden).expect("golden written");
        let value: Value = serde_json::from_str(&raw).expect("golden is JSON");
        assert!(
            value.get("reply").is_some(),
            "the golden pins the typed outputs: {raw}"
        );
        assert!(raw.ends_with('\n'), "a POSIX text file");

        assert_eq!(
            run(&file, false, plain_theme()),
            exit::OK,
            "the mock run is deterministic — the fresh pin matches"
        );
    }

    /// A drifted golden fails the test (exit 1 · the CI gate).
    #[test]
    fn drifted_golden_is_a_mismatch() {
        let wf = stage("drift.nika");
        let file = wf.to_string_lossy();
        std::fs::write(
            golden_path_of(&file),
            "{\n  \"reply\": \"something else entirely\"\n}\n",
        )
        .expect("drifted golden staged");
        assert_eq!(run(&file, false, plain_theme()), exit::WORKFLOW);
    }

    /// No golden + no `--update` = teach, don't guess (exit 3).
    #[test]
    fn missing_golden_exits_env_with_the_hint() {
        let wf = stage("no-golden.nika");
        let file = wf.to_string_lossy();
        assert_eq!(run(&file, false, plain_theme()), exit::ENV);
        // The hint itself is pure — assert the teaching content directly.
        let hint = missing_golden_hint(&file, &golden_path_of(&file), "", "  simulated · …");
        assert!(hint.contains("--update"), "says HOW: {hint}");
        assert!(hint.contains(".golden.json"), "names the pin: {hint}");
        assert_eq!(
            hint.lines().nth(1),
            Some("  simulated · …"),
            "what the run simulated is the second line: {hint}"
        );
    }

    /// #1400 — `--var` without `--case` has nowhere to pin: the refusal
    /// says a case is a file and names the flag.
    #[test]
    fn a_var_without_a_case_teaches_that_a_case_is_a_file() {
        let wf = stage("var-no-case.nika");
        let file = wf.to_string_lossy();
        assert_eq!(
            run_case(
                &file,
                true,
                &[],
                (&["n=two".to_owned()], None),
                plain_theme()
            ),
            exit::ENV
        );
        assert_eq!(
            run_case(&file, true, &[], (&[], Some("bad/name")), plain_theme()),
            exit::ENV,
            "a case is a file-name fragment"
        );
    }

    /// `--at` places the golden run at an instant: `${{ run.scheduled_for }}`
    /// reads it (spec 04 §`run`), so a golden that pins the instant stays
    /// stable, and a text that is no instant is refused before any run.
    #[test]
    fn at_places_the_golden_run_at_its_instant() {
        let dir = std::env::temp_dir().join("nika-cli-test-verb-at");
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let path = dir.join("scheduled.nika");
        std::fs::write(
            &path,
            "nika: scheduled\nmodel: mock/echo\ntasks:\n  gen:\n    infer: { prompt: \"say hi\" }\noutputs:\n  day: ${{ run.scheduled_for }}\n",
        )
        .expect("fixture written");
        let file = path.to_string_lossy().to_string();
        std::fs::remove_file(golden_path_of(&file)).ok();
        let at = Some("2026-10-16T09:00:00Z");
        assert_eq!(
            run_case_at(&file, true, &[], (&[], None), at, plain_theme()),
            exit::OK
        );
        let golden: Value = serde_json::from_str(
            &std::fs::read_to_string(golden_path_of(&file)).expect("golden written"),
        )
        .expect("golden json");
        assert_eq!(golden["day"], "2026-10-16T09:00:00.000Z");
        assert_eq!(
            run_case_at(&file, false, &[], (&[], None), at, plain_theme()),
            exit::OK,
            "the same instant matches its golden"
        );
        assert_eq!(
            run_case_at(
                &file,
                false,
                &[],
                (&[], None),
                Some("tomorrow"),
                plain_theme()
            ),
            exit::ENV,
            "a text that is no instant is refused"
        );
    }

    /// #1400 — one workflow, two cases, two goldens: each `--case` pins
    /// its own file under its own inputs, and a case re-run under other
    /// inputs is refused, never a silent pass (#2274: the case keeps them).
    #[test]
    fn a_case_pins_its_own_golden_under_its_own_inputs() {
        let dir = std::env::temp_dir().join("nika-cli-test-verb");
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let path = dir.join("rule-table.nika");
        std::fs::write(
            &path,
            "nika: rule-table\nmodel: mock/echo\ninputs:\n  n: { type: string, default: \"one\" }\ntasks:\n  gen:\n    infer: { prompt: \"say ${{ inputs.n }}\" }\noutputs:\n  reply: ${{ tasks.gen.output }}\n",
        )
        .expect("fixture written");
        let file = path.to_string_lossy().to_string();
        for case in ["two", "three"] {
            std::fs::remove_file(case_golden_path_of(&file, Some(case))).ok();
            std::fs::remove_file(case_file_path_of(&file, Some(case))).ok();
        }
        let two = ["n=two".to_owned()];
        let three = ["n=three".to_owned()];
        assert_eq!(
            run_case(&file, true, &[], (&two, Some("two")), plain_theme()),
            exit::OK,
            "the case pins"
        );
        assert!(
            std::path::Path::new(&case_golden_path_of(&file, Some("two"))).exists(),
            "the golden carries the case name"
        );
        assert_eq!(
            run_case(&file, false, &[], (&two, Some("two")), plain_theme()),
            exit::OK,
            "the same inputs match"
        );
        assert_eq!(
            run_case(&file, false, &[], (&[], Some("two")), plain_theme()),
            exit::OK,
            "the case keeps its inputs: its name is the whole command"
        );
        assert_eq!(
            run_case(&file, false, &[], (&three, Some("two")), plain_theme()),
            exit::ENV,
            "another value for an input the case pins is refused, never tested under its name"
        );
        assert_eq!(
            run_case(&file, false, &[], (&three, Some("three")), plain_theme()),
            exit::ENV,
            "an unpinned case teaches the pin, never guesses"
        );
    }

    /// #2336 — with no `--case`, a named golden that no case file holds the inputs of is
    /// refused before it runs (exit 2), whether or not the workflow could run without inputs;
    /// a case with its case file still runs.
    #[test]
    fn an_orphan_golden_is_refused_before_it_runs() {
        let dir = std::env::temp_dir().join("nika-cli-test-orphan");
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let path = dir.join("free.nika");
        std::fs::write(
            &path,
            "nika: free
permits: { tools: [\"nika:jq\"] }
tasks:
  one:
    invoke: { tool: \"nika:jq\", args: { input: 1, expression: \".\" } }
outputs:
  one: ${{ tasks.one.output }}
",
        )
        .expect("fixture written");
        let file = path.to_string_lossy().to_string();
        for case in ["kept", "orphan"] {
            std::fs::remove_file(case_golden_path_of(&file, Some(case))).ok();
            std::fs::remove_file(case_file_path_of(&file, Some(case))).ok();
        }
        std::fs::remove_file(case_golden_path_of(&file, None)).ok();
        std::fs::write(case_golden_path_of(&file, Some("orphan")), "{\"one\": 1}\n")
            .expect("orphan golden written");
        assert!(orphan_golden(&file, "orphan"));
        assert_eq!(
            run_every_case_at(&file, &[], None, plain_theme()),
            exit::FILE,
            "refused as an orphan, not run (its golden would have matched)"
        );
        std::fs::write(
            case_file_path_of(&file, Some("orphan")),
            "{\"nika_case\": 1}\n",
        )
        .expect("case file written");
        assert!(!orphan_golden(&file, "orphan"));
        assert_eq!(
            run_every_case_at(&file, &[], None, plain_theme()),
            exit::OK,
            "with its case file the same golden runs and holds"
        );
    }

    /// #2303 — a case states what must hold of its outputs: a run that
    /// breaks it fails, and `--update` refuses to pin it, so a case cannot be
    /// re-pinned against its own purpose. #2274 — with no `--case`, every
    /// case runs, and the drift hint repeats the case it compared.
    #[test]
    fn a_case_expectation_holds_on_every_run_update_included() {
        let dir = std::env::temp_dir().join("nika-cli-test-expect");
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let path = dir.join("gate.nika");
        let gate = |limit: u32| {
            format!(
                "nika: gate\ninputs:\n  amount: {{ type: integer, required: true }}\npermits: {{ tools: [\"nika:jq\"] }}\ntasks:\n  decided:\n    invoke:\n      tool: \"nika:jq\"\n      args:\n        input: \"${{{{ inputs.amount }}}}\"\n        expression: \"{{allowed: (. <= {limit})}}\"\noutputs:\n  decision:\n    value: ${{{{ tasks.decided.output }}}}\n"
            )
        };
        std::fs::write(&path, gate(100)).expect("fixture written");
        let file = path.to_string_lossy().to_string();
        let case = Some("under-the-limit");
        std::fs::remove_file(case_golden_path_of(&file, case)).ok();
        std::fs::write(
            case_file_path_of(&file, case),
            "{\"nika_case\": 1, \"expect\": {\"decision.allowed\": true}}\n",
        )
        .expect("case file written");
        let fifty = ["amount=50".to_owned()];
        assert_eq!(
            run_case(&file, true, &[], (&fifty, case), plain_theme()),
            exit::OK,
            "the expectation holds: the golden and the inputs pin"
        );
        let kept: Value = serde_json::from_str(
            &std::fs::read_to_string(case_file_path_of(&file, case)).expect("case file"),
        )
        .expect("JSON");
        assert_eq!(kept["inputs"], json!({"amount": 50}));
        assert_eq!(kept["expect"], json!({"decision.allowed": true}));

        // A mistaken edit: the limit becomes 10.
        std::fs::write(&path, gate(10)).expect("fixture rewritten");
        assert_eq!(
            run_case(&file, false, &[], (&[], case), plain_theme()),
            exit::WORKFLOW,
            "the case's expectation breaks"
        );
        assert_eq!(
            run_case(&file, true, &[], (&[], case), plain_theme()),
            exit::WORKFLOW,
            "--update refuses to pin a run that breaks the case"
        );
        let golden: Value = serde_json::from_str(
            &std::fs::read_to_string(case_golden_path_of(&file, case)).expect("golden"),
        )
        .expect("JSON");
        assert_eq!(
            golden,
            json!({"decision": {"allowed": true}}),
            "the golden kept"
        );

        // Every case the folder holds runs when none is named.
        std::fs::write(&path, gate(100)).expect("fixture restored");
        assert_eq!(run_every_case_at(&file, &[], None, plain_theme()), exit::OK);
        assert_eq!(case_names(&file), ["under-the-limit"]);
        std::fs::write(&path, gate(10)).expect("fixture rewritten");
        assert_eq!(
            run_every_case_at(&file, &[], None, plain_theme()),
            exit::WORKFLOW
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_drift_hint_repeats_the_case_it_compared() {
        let voice_steps = nika_runtime::ModelSteps::default();
        let voice = Voice {
            theme: plain_theme(),
            steps: &voice_steps,
        };
        let text = render_mismatch(
            ("sum.nika", &case_suffix(&["n=3".to_owned()], Some("three"))),
            "sum.nika.three.golden.json",
            &json!({"made": {"twice": 6}}),
            &json!({"made": {"twice": 9}}),
            &voice,
        );
        assert!(
            text.contains("nika test sum.nika --case three --var n=3 --update"),
            "{text}"
        );
    }

    #[test]
    fn explicit_answer_runs_a_blocking_prompt_without_a_default() {
        let dir = std::env::temp_dir().join("nika-cli-test-verb");
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let path = dir.join("answered-gate.nika");
        std::fs::write(
            &path,
            "nika: answered-gate\nmodel: mock/echo\npermits: { tools: [\"nika:prompt\"] }\ntasks:\n  approve:\n    invoke:\n      tool: \"nika:prompt\"\n      args: { message: \"continue?\" }\noutputs:\n  answer: ${{ tasks.approve.output }}\n",
        )
        .expect("fixture written");
        let file = path.to_string_lossy();
        std::fs::remove_file(golden_path_of(&file)).ok();

        assert_ne!(
            run(&file, true, plain_theme()),
            exit::OK,
            "the default-free gate stays blocking without an operator answer"
        );
        assert_eq!(
            run_with_answers(&file, true, &["approve=false".to_owned()], plain_theme(),),
            exit::OK,
            "the invocation-bound decline executes safely"
        );
        let golden = std::fs::read_to_string(golden_path_of(&file)).expect("golden written");
        assert!(
            golden.contains("false"),
            "the explicit decision is pinned: {golden}"
        );
        assert!(
            !std::fs::read_to_string(&path)
                .expect("workflow kept")
                .contains("default:"),
            "nika test never edits the security gate"
        );
    }

    #[test]
    fn answer_for_a_non_prompt_task_refuses_instead_of_disappearing() {
        let wf = stage("non-prompt-answer.nika");
        let file = wf.to_string_lossy();
        assert_eq!(
            run_with_answers(&file, true, &["gen=yes".to_owned()], plain_theme()),
            exit::ENV
        );
    }

    #[test]
    fn answer_for_an_agent_task_refuses_under_the_mock_plane() {
        let dir = std::env::temp_dir().join("nika-cli-test-verb");
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let path = dir.join("agent-answer.nika");
        std::fs::write(
            &path,
            "nika: agent-answer\nmodel: mock/echo\ntasks:\n  decide:\n    agent: { prompt: \"continue?\", tools: [] }\n",
        )
        .expect("fixture written");
        assert_eq!(
            run_with_answers(
                &path.to_string_lossy(),
                true,
                &["decide=false".to_owned()],
                plain_theme(),
            ),
            exit::ENV,
            "the harness answer namespace is not imported into nika test"
        );
    }

    #[test]
    fn answered_branch_with_a_cloud_pin_still_uses_mock_echo() {
        let dir = std::env::temp_dir().join("nika-cli-test-verb");
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let path = dir.join("answered-cloud-pin.nika");
        std::fs::write(
            &path,
            "nika: answered-cloud-pin\nmodel: mock/echo\npermits: { tools: [\"nika:prompt\"] }\ntasks:\n  approve:\n    invoke:\n      tool: \"nika:prompt\"\n      args: { message: \"continue?\" }\n  paid:\n    with: { go: \"${{ tasks.approve.output }}\" }\n    when: \"${{ with.go == true }}\"\n    infer:\n      model: openai/gpt-4o\n      prompt: hello\noutputs: { reply: \"${{ tasks.paid.output }}\" }\n",
        )
        .expect("fixture written");
        let file = path.to_string_lossy();
        std::fs::remove_file(golden_path_of(&file)).ok();

        assert_eq!(
            run_with_answers(&file, true, &["approve=true".to_owned()], plain_theme(),),
            exit::OK,
            "the answered branch stays offline even with a task-local cloud pin"
        );
        let golden = std::fs::read_to_string(golden_path_of(&file)).expect("golden written");
        assert!(
            golden.contains("mock(echo) · hello"),
            "the task-local provider was replaced by the mock plane: {golden}"
        );
    }

    /// A dirty file never judges a golden — the check findings render
    /// (exit 2), exactly like `nika run` refuses to execute.
    #[test]
    fn dirty_workflow_renders_findings_not_a_verdict() {
        let dir = std::env::temp_dir().join("nika-cli-test-verb");
        std::fs::create_dir_all(&dir).expect("tmp dir");
        let path = dir.join("dirty.nika");
        // An unknown builtin tool is a CHECK finding (parses clean).
        std::fs::write(
            &path,
            "nika: dirty\ntasks:\n  t:\n    invoke: { tool: \"nika:no_such_tool\" }\n",
        )
        .expect("fixture written");
        assert_eq!(
            run(&path.to_string_lossy(), false, plain_theme()),
            exit::FILE
        );
    }

    /// The diff walks paths, reports drift/missing/extra rows, and caps.
    #[test]
    fn diff_lines_name_paths_missing_extra_and_cap() {
        let expected = json!({
            "verdict": "P0",
            "gone": true,
            "items": [1, 2, 3],
            "nested": { "score": 4 }
        });
        let actual = json!({
            "verdict": "P1",
            "extra": "new",
            "items": [1, 9],
            "nested": { "score": 5 }
        });
        let lines = diff_lines(&expected, &actual);
        let joined = lines.join("\n");
        assert!(
            joined.contains("~ outputs.verdict · golden \"P0\" → run \"P1\""),
            "{joined}"
        );
        assert!(joined.contains("- outputs.gone"), "{joined}");
        assert!(joined.contains("+ outputs.extra"), "{joined}");
        assert!(
            joined.contains("~ outputs.items · length 3 → 2"),
            "{joined}"
        );
        assert!(
            joined.contains("~ outputs.items[1] · golden 2 → run 9"),
            "{joined}"
        );
        assert!(joined.contains("~ outputs.nested.score"), "{joined}");

        // The cap: a 100-key drift renders 20 rows + one "and N more".
        let big_e: Value = (0..100)
            .map(|i| (format!("k{i:03}"), json!(1)))
            .collect::<serde_json::Map<_, _>>()
            .into();
        let big_a: Value = (0..100)
            .map(|i| (format!("k{i:03}"), json!(2)))
            .collect::<serde_json::Map<_, _>>()
            .into();
        let capped = diff_lines(&big_e, &big_a);
        assert_eq!(capped.len(), DIFF_LINE_CAP + 1);
        assert!(
            capped.last().expect("cap row").contains("80 more"),
            "{capped:?}"
        );
    }

    /// Long values are elided in diff rows — the row names WHERE.
    #[test]
    fn diff_previews_elide_long_values() {
        let long = "x".repeat(500);
        let mut out = Vec::new();
        diff_at("outputs.blob", &json!(long), &json!("short"), &mut out);
        assert_eq!(out.len(), 1);
        assert!(out[0].len() < 200, "elided: {}", out[0]);
        assert!(out[0].contains('…'));
    }

    /// The golden path mapping is append-only (no extension surgery).
    #[test]
    fn golden_path_appends_the_suffix() {
        assert_eq!(
            golden_path_of("workflows/brief.nika"),
            "workflows/brief.nika.golden.json"
        );
    }

    /// Canonical bytes: pretty · key-sorted · newline-terminated.
    #[test]
    fn canonical_json_is_sorted_pretty_and_newline_terminated() {
        let value = json!({ "zeta": 1, "alpha": 2 });
        let text = canonical_json(&value);
        let a = text.find("alpha").expect("alpha present");
        let z = text.find("zeta").expect("zeta present");
        assert!(a < z, "key-sorted: {text}");
        assert!(text.ends_with("}\n"), "newline-terminated: {text:?}");
    }
}
