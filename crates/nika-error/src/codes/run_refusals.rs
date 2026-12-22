// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The codes `nika run --output json` puts in `error.code` when it refuses
//! before any task starts (#2287), and the page `nika explain` gives each.

/// The codes `nika run` puts in `error.code` when it refuses before any task
/// starts (#2287): the input admission, the signature gate, `--answer` and
/// `--resume`. Each row is the code, what it means and the fix.
const RUN_REFUSALS: &[(&str, &str, &str)] = &[
    (
        "unknown_input",
        "an input this workflow does not declare was given (`--var` or `--inputs-json`)",
        "the workflow's `inputs:` block names the inputs it takes; rename the key, or declare the input there",
    ),
    (
        "input_type_mismatch",
        "a value does not fit its input's declared type; the message names the input and the misfit",
        "pass a value of the declared type (a JSON value through `--inputs-json` keeps numbers and booleans typed)",
    ),
    (
        "invalid_input_type",
        "an input's declared type does not resolve",
        "fix the `type:` of that input; `nika check <file>` names it",
    ),
    (
        "malformed",
        "a `--var` is not a `name=value` pair",
        "write `--var name=value`",
    ),
    (
        "env_unset",
        "a `--var name=@env:VAR` reads a variable that is unset or empty",
        "export the variable, or pass the value itself",
    ),
    (
        "env_undeclared_in_ci",
        "under CI, `@env:VAR` names a variable absent from `permits.env:`",
        "add the variable to `permits.env:`, or pass the value itself",
    ),
    (
        "env_name_missing",
        "`@env:` names no variable",
        "write `--var name=@env:VAR`",
    ),
    (
        "invalid_inputs_channel",
        "`--inputs-json` was given something other than `-`",
        "pipe one JSON object to stdin and pass `--inputs-json -`",
    ),
    (
        "input_channel_conflict",
        "`--inputs-json` was given beside `--var`, or with the workflow itself read from stdin",
        "give every input through one channel",
    ),
    (
        "input_read_failed",
        "the JSON inputs could not be read from stdin",
        "check the pipe that feeds `--inputs-json -`",
    ),
    (
        "inputs_too_large",
        "the JSON inputs exceed 1 MiB",
        "pass large data as a file path the workflow reads",
    ),
    (
        "invalid_inputs_utf8",
        "the JSON inputs are not UTF-8",
        "send UTF-8 JSON",
    ),
    (
        "invalid_inputs_json",
        "the JSON inputs do not parse, or repeat a key",
        "send one valid JSON object with each key once",
    ),
    (
        "invalid_inputs_root",
        "the JSON inputs are not an object",
        "send an object: `{\"name\": value}`",
    ),
    (
        "workflow_unreadable",
        "the workflow file could not be read (absent, a folder, no permission)",
        "check the path; `nika list` names the workflows of this project",
    ),
    (
        "signature_missing",
        "`--require-signature` found no signature beside the file",
        "sign it with `nika sign <file>`, on the machine that holds the key",
    ),
    (
        "signature_key_unknown",
        "`--require-signature` found no key enrolled on this machine",
        "enroll the signer's public key, which `nika key trust` prints on the machine that signed; or run `nika key init` and sign here",
    ),
    (
        "signature_invalid",
        "the signature does not verify these bytes: the file changed after it was signed, or another key signed it",
        "review the change, then sign the file again with `nika sign <file>`",
    ),
    (
        "answer_refused",
        "an `--answer` could not be bound: not `task=value`, or it names no gate of this workflow",
        "write `--answer <task>=<value>` for a `nika:prompt` task of the workflow",
    ),
    (
        "answer_settled_gate",
        "an `--answer` names a gate the journal already settled",
        "leave that `--answer` out: the decision stands, what is done stays done, and the run goes on with what is left",
    ),
    (
        "approval_store_unavailable",
        "the durable store of approval claims could not be opened (no HOME, no project folder, or the store refused)",
        "run from the project folder with HOME set; the message names what failed",
    ),
    (
        "resume_unreadable",
        "the `--resume` journal could not be read",
        "check the path; `nika trace ls` lists the journals of this project",
    ),
    (
        "resume_in_flight",
        "the run that writes this journal is still alive",
        "wait for it to end, or cancel it, then resume",
    ),
    (
        "resume_chain_broken",
        "the journal's tamper-evidence chain does not hold: a line was changed or is not an event, so its recorded successes cannot be trusted",
        "`nika trace verify <journal>` names the line; run the workflow afresh, or resume under `--resume-unverified`, which the run's boot manifest records",
    ),
    (
        "resume_not_a_journal",
        "the `--resume` file holds no event a resume can fold (empty, or its first line is not an event)",
        "pass a journal from `.nika/traces/`",
    ),
    (
        "resume_unchained",
        "the journal has no tamper-evidence chain where one is required",
        "run the workflow afresh, or resume a chained journal",
    ),
    (
        "resume_foreign_project",
        "another project wrote this journal; a trace is not a bearer artifact",
        "resume it from the project that wrote it, or run the workflow afresh here",
    ),
    (
        "resume_foreign_workflow",
        "another workflow wrote this journal",
        "resume it with the workflow that wrote it",
    ),
    (
        "resume_engine_changed",
        "an engine version this one does not continue wrote this journal",
        "resume it with that version, or declare the compatibility the message names, or run afresh",
    ),
    (
        "resume_model_changed",
        "the model seat changed in a way a resume does not ride",
        "resume with the recorded seat, or run afresh",
    ),
    (
        "resume_refused_run",
        "the recorded run was refused because a guarded file changed",
        "review the change, then start a new run",
    ),
    (
        "resume_world_changed",
        "a changed world stopped the recorded run; its gates passed on a record that no longer vouches for it",
        "start a new run",
    ),
    (
        "resume_from_unknown",
        "`--from` names no task of this workflow",
        "pass a task id the workflow declares",
    ),
    (
        "resume_record_unreadable",
        "the journal's recorded facts or inputs do not read",
        "run the workflow afresh; `nika trace verify <journal>` says what the journal holds",
    ),
    (
        "resume_value_too_large",
        "a value a finished task returned is larger than a resume holds and a task left to run reads it, so the finished one would run a second time; nothing ran",
        "pass the `--from <task>` the message names to run it again with every task after it, or run afresh without `--resume`; a task that returns a path in place of a very large value resumes",
    ),
    (
        "resume_effect_not_served",
        "a finished task acts on the world, a task left to run reads its result and the journal holds none to serve (a secret is masked in it, a value kept beside the journal is missing or altered, or it returned bytes); or, once the resume goes, what the finished task receives holds a secret the run knows only now, or has changed since a task before it ran again (a `nika:write` that replaces its file runs again then), so a resume would repeat what it did; the resume stops before that task",
        "check what the named task did, then pass the `--from <task>` the message names to run it again with every task after it, or run afresh without `--resume`; the message names the finished tasks each of them repeats",
    ),
    (
        "resume_access_moved",
        "the recorded access lanes moved and no `--access` pin declared it",
        "pin the access the message names, or run afresh",
    ),
    (
        "resume_input_missing",
        "the recorded run was given an input this resume does not give again",
        "pass the same `--var` or `--inputs-json` the first run had",
    ),
    (
        "resume_refused",
        "a resume judgment this engine has no narrower code for refused the journal",
        "read the message, or run the workflow afresh",
    ),
];

/// The page `nika explain` gives a code `nika run` refuses with (#2287): the
/// same voice as the engine's codes, for the codes `nika run --output json`
/// puts in `error.code` before any task starts.
#[must_use]
pub fn run_refusal_help(code: &str) -> Option<String> {
    let (_, meaning, fix) = RUN_REFUSALS.iter().find(|(known, _, _)| *known == code)?;
    Some(format!(
        "{code} · run · a `nika run` refusal before any task starts\n\n  {meaning}.\n  fix: {fix}.\n"
    ))
}
