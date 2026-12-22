// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The workflow a run names is judged as `nika check` judges it, under its
//! project, and a run that may pay needs a cap wherever its model is named:
//! in the file, in a workflow it calls, in an input, in a constant, on an
//! image call or in a fallback. A seat is no paid API.

use super::*;

/// One model call, the model as `model` writes it, after `head`.
fn asks(name: &str, head: &str, model: &str) -> String {
    format!(
        "nika: {name}\n{head}model: \"{model}\"\npermits: {{}}\ntasks:\n  say:\n    infer: {{ prompt: \"hello\", max_tokens: 40 }}\n"
    )
}

/// One call to the workflow `target`, with `args`, after `head`.
fn calls(name: &str, head: &str, target: &str, args: &str) -> String {
    format!(
        "nika: {name}\n{head}permits: {{}}\ntasks:\n  c:\n    invoke: {{ workflow: \"{target}\"{args} }}\n"
    )
}

const PAID: &str = "openai/gpt-4o-mini";
const FREE_INPUT: &str = "inputs:\n  m: { type: string, default: \"mock/echo\" }\n";
const PROJECT: &str = "nika: research\nconnections:\n  search:\n    base_url: \"https://api.example.com\"\n    credential: { source: env, key: API_TOKEN }\n    http: { header: \"Authorization\", scheme: \"Bearer\" }\n    reads_private: false\n";
const PROBE: &str = "nika: probe\npermits:\n  tools: [\"nika:fetch\"]\n  net: { http: [\"api.example.com\"] }\ntasks:\n  s:\n    invoke:\n      tool: \"nika:fetch\"\n      args: { connection: search, path: \"/search\", mode: raw }\n";
const DRAWS: &str = "permits:\n  tools: [\"nika:image_generate\"]\n  fs: { write: [\"./out/**\"] }\n  net: { http: [\"api.openai.com\"] }\n";
const IMAGE: &str = "tasks:\n  d:\n    invoke:\n      tool: \"nika:image_generate\"\n      args: { provider: openai, model: \"gpt-image-2\", prompt: \"a cat\", output_dir: \"./out\" }\n";
const SKILL: &str = "nika: skill\nmodel: mock/echo\npermits:\n  fs: { read: [\"skills/no/SKILL.md\"] }\ntasks:\n  t:\n    agent:\n      prompt: \"hi\"\n      skills: [\"skills/no/SKILL.md\"]\n      max_tokens_total: 1000\n";

/// A folder of small workflows: one model call each, written every way, one
/// that calls each of them, and a project.
fn room() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("fixtures dir");
    let at = |name: &str, body: &str| {
        let path = dir.path().join(name);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("folder");
        std::fs::write(path, body).expect("fixture written");
    };
    ask_models(&at);
    call_workflows(&at);
    at("project/nika.yaml", PROJECT);
    at("project/probe.nika", PROBE);
    at("project/deep/probe.nika", PROBE);
    at("elsewhere/probe.nika", PROBE);
    dir
}

/// A model in the file, in an input, in a constant, in a choice, on a seat
/// and in a fallback.
fn ask_models(at: &impl Fn(&str, &str)) {
    at("free.nika", &asks("free", "", "mock/echo"));
    at("paid.nika", &asks("paid", "", PAID));
    at("takes.nika", &asks("takes", FREE_INPUT, "${{ inputs.m }}"));
    at(
        "costs.nika",
        &asks(
            "costs",
            &FREE_INPUT.replace("mock/echo", PAID),
            "${{ inputs.m }}",
        ),
    );
    at(
        "const.nika",
        &asks(
            "const",
            &format!("const:\n  m: \"{PAID}\"\n"),
            "${{ const.m }}",
        ),
    );
    at(
        "pick.nika",
        &asks(
            "pick",
            &format!("inputs:\n  m: {{ type: {{ enum: [\"mock/echo\", \"{PAID}\"] }} }}\n"),
            "${{ inputs.m }}",
        ),
    );
    at(
        "seat.nika",
        &asks(
            "seat",
            "run: { access: { via: codex, protocol: acp, fallback: none } }\n",
            PAID,
        ),
    );
    at(
        "seats.nika",
        &asks(
            "seats",
            "run: { access: { via: codex, protocol: acp, fallback: [{ via: claude-code, protocol: acp }] } }\n",
            PAID,
        ),
    );
    at(
        "listed.nika",
        &asks(
            "listed",
            &format!(
                "run: {{ access: {{ via: ollama, protocol: api, fallback: [{{ via: openai, protocol: api, model: \"{PAID}\" }}] }} }}\n"
            ),
            "ollama/llama3.2",
        ),
    );
}

/// Workflows that call another, and what they call.
fn call_workflows(at: &impl Fn(&str, &str)) {
    at("image.nika", &format!("nika: img\n{DRAWS}{IMAGE}"));
    at("skill.nika", SKILL);
    at(
        "calls-free.nika",
        &calls("calls-free", "", "./free.nika", ""),
    );
    at(
        "calls-paid.nika",
        &calls("calls-paid", "", "./paid.nika", ""),
    );
    at(
        "calls-deep.nika",
        &calls("calls-deep", "", "./sub/../calls-paid.nika", ""),
    );
    at("calls-red.nika", &calls("calls-red", "", "./red.nika", ""));
    at(
        "calls-none.nika",
        &calls("calls-none", "", "./none.nika", ""),
    );
    at(
        "calls-image.nika",
        &calls("calls-image", "", "./image.nika", "").replace("permits: {}\n", DRAWS),
    );
    at(
        "gives.nika",
        &calls(
            "gives",
            "",
            "./takes.nika",
            &format!(", args: {{ m: \"{PAID}\" }}"),
        ),
    );
    at(
        "hands.nika",
        &calls(
            "hands",
            FREE_INPUT,
            "./takes.nika",
            ", args: { m: \"${{ inputs.m }}\" }",
        ),
    );
    at(
        "red.nika",
        "nika: red\ntasks:\n  a:\n    exec: { command: [\"echo\", \"x\"] }\n",
    );
}

fn allowed(line: &str, dir: &Path) {
    let got = judge_line(line, Some(dir));
    assert!(
        matches!(got, Verdict::Allow(_)),
        "line: {line}\ngot:  {got:?}"
    );
}

fn denied(line: &str, dir: &Path, needle: &str) {
    let got = judge_line(line, Some(dir));
    assert!(
        matches!(&got, Verdict::Deny(why) if why.contains(needle)),
        "line: {line}\nwant: {needle}\ngot:  {got:?}"
    );
}

/// A workflow that uses a connection of its project is judged under that
/// project, as `nika check` judges it: from its folder or below it, from
/// another folder, and never without the project file.
#[test]
fn a_projects_connection_is_known() {
    let dir = room();
    for line in [
        "cd project && nika run probe.nika",
        "nika run project/probe.nika",
        "nika run project/deep/probe.nika",
        "nika run ./elsewhere/../project/probe.nika",
    ] {
        allowed(line, dir.path());
    }
    denied("nika run elsewhere/probe.nika", dir.path(), "NIKA-");
    // A project file that does not parse gives no connection.
    std::fs::write(dir.path().join("project/nika.yaml"), "nika: [\n").expect("broken");
    denied("nika run project/probe.nika", dir.path(), "NIKA-");
}

/// A run pays where a workflow it calls does, however deep, whatever its
/// own model.
#[test]
fn a_called_workflow_that_pays_needs_a_cap() {
    let dir = room();
    for name in ["calls-paid.nika", "calls-deep.nika", "gives.nika"] {
        denied(&format!("nika run {name}"), dir.path(), PAID);
        denied(
            &format!("nika run {name} --model mock/echo"),
            dir.path(),
            "--max-cost-usd",
        );
        allowed(&format!("nika run {name} --max-cost-usd 1"), dir.path());
        allowed(&format!("nika run {name} --dry-run"), dir.path());
    }
    allowed("nika run calls-free.nika", dir.path());
    allowed("nika run hands.nika", dir.path());
    // The value the line gives an input reaches the workflow it calls.
    denied(
        &format!("nika run hands.nika --var m={PAID}"),
        dir.path(),
        PAID,
    );
}

/// A workflow is as red as one it calls, and one it calls that is not
/// there is refused.
#[test]
fn a_called_workflow_that_is_red_is_refused() {
    let dir = room();
    for name in ["calls-red.nika", "calls-none.nika"] {
        denied(
            &format!("nika run {name} --max-cost-usd 1"),
            dir.path(),
            "nika check refuses",
        );
    }
}

/// The model an input, a constant or a choice names is priced as one the
/// file writes.
#[test]
fn a_model_behind_an_input_or_a_constant_is_priced() {
    let dir = room();
    for line in [
        "nika run costs.nika".to_owned(),
        "nika run const.nika".to_owned(),
        "nika run pick.nika".to_owned(),
        format!("nika run takes.nika --var m={PAID}"),
        format!("nika run takes.nika --var 'm=\"{PAID}\"'"),
        format!("nika run pick.nika --var m={PAID}"),
        "nika run pick.nika --inputs-json - < in.json".to_owned(),
    ] {
        denied(&line, dir.path(), PAID);
        allowed(&format!("{line} --max-cost-usd 1"), dir.path());
    }
    for line in [
        "nika run takes.nika",
        "nika run costs.nika --var m=mock/echo",
        "nika run pick.nika --var m=mock/echo",
        "nika run costs.nika --model mock/echo",
    ] {
        allowed(line, dir.path());
    }
}

/// A model only the run decides may be a paid one: the cap is asked, and
/// the refusal says why.
#[test]
fn a_model_the_line_does_not_decide_needs_a_cap() {
    let dir = room();
    for line in [
        "nika run takes.nika --var m=\"$M\"",
        "nika run takes.nika --var \"$PAIR\"",
        "nika run takes.nika --var m=@env:MODEL",
        "nika run takes.nika --inputs-json - < in.json",
        "nika run hands.nika --var \"m=$M\"",
    ] {
        let got = judge_line(line, Some(dir.path()));
        assert!(
            matches!(&got, Verdict::Unavailable(why) if why.contains("does not decide")
                && why.contains("--max-cost-usd <usd>")),
            "line: {line}\ngot:  {got:?}"
        );
        let capped = line.replace("nika run", "nika run --max-cost-usd 1");
        allowed(&capped, dir.path());
    }
}

/// A paid image is a paid call, in the file or in a workflow it calls.
#[test]
fn a_paid_image_needs_a_cap() {
    let dir = room();
    for name in ["image.nika", "calls-image.nika"] {
        denied(&format!("nika run {name}"), dir.path(), "gpt-image-2");
        allowed(&format!("nika run {name} --max-cost-usd 1"), dir.path());
    }
}

/// A skill that is not there refuses the file, as the check does.
#[test]
fn a_skill_that_does_not_load_is_refused() {
    let dir = room();
    denied(
        "nika run skill.nika --max-cost-usd 1",
        dir.path(),
        "NIKA-AGENT-003",
    );
}

/// A run held to an agent application's seat calls no paid model: under
/// `--access`, or as the file asks. A paid image and any other access keep
/// the cap.
#[test]
fn a_run_on_a_seat_needs_no_cap() {
    let dir = room();
    for line in [
        "nika run seat.nika",
        "nika run seats.nika",
        "nika run paid.nika --access codex",
        "nika run --access=claude-code paid.nika",
        "nika run calls-paid.nika --access codex",
        "nika run paid.nika --access harness",
    ] {
        allowed(line, dir.path());
    }
    for line in [
        "nika run paid.nika --access api",
        "nika run paid.nika --access openai",
        "nika run paid.nika --access \"$SEAT\"",
        "nika run seat.nika --access \"$SEAT\"",
        "nika run image.nika --access codex",
    ] {
        denied(line, dir.path(), "--max-cost-usd");
        allowed(&format!("{line} --max-cost-usd 1"), dir.path());
    }
}

/// A paid route a file lists behind a free one may serve the run.
#[test]
fn a_paid_fallback_needs_a_cap() {
    let dir = room();
    denied("nika run listed.nika", dir.path(), PAID);
    allowed("nika run listed.nika --max-cost-usd 1", dir.path());
}

/// Where the line hides the folder the run starts in, a workflow written in
/// full is still judged, and so are the ones it calls.
#[test]
fn a_full_path_is_judged_from_an_unknown_folder() {
    let dir = room();
    let d = dir.path().display();
    allowed(&format!("cd \"$X\" && nika run {d}/free.nika"), dir.path());
    denied(
        &format!("cd \"$X\" && nika run {d}/calls-paid.nika"),
        dir.path(),
        PAID,
    );
    denied(
        &format!("cd \"$X\" && nika run {d}/red.nika"),
        dir.path(),
        "nika check refuses",
    );
}
