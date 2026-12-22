// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]
#![allow(clippy::disallowed_methods)]

//! A hint is read by someone who does what it says. The hints below are followed to the letter, in
//! every recipe of the plugin kit and every example of the spec, and each file is checked again:
//! the verdict, the wave of each task and what admits it are the ones the file had, and no hint
//! comes back or speaks against the first.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use nika_check::analyzer::edges::derive_edges;
use nika_check::{CheckReport, check, paid_ready};
use nika_schema::raw::{RawAction, RawCommand, RawTask, RawWorkflow};
use nika_schema::{FileId, ParseMode, parse};
use serde_json::{Value, json};

mod common;
use common::skip_in_mutants_sandbox;
use common::spec_dir;

/// The hints that name one gesture on one task.
const FOLLOWED: [&str; 4] = [
    "glob-readme",
    "silent-literal",
    "unproven-law",
    "unread-binding",
];

/// What the advice says between two marks.
fn between<'a>(advice: &'a str, from: &str, to: &str) -> &'a str {
    let rest = advice.split_once(from).map(|(_, rest)| rest);
    let Some((said, _)) = rest.and_then(|rest| rest.split_once(to)) else {
        panic!("no « {from}…{to} » in: {advice}");
    };
    said
}

fn task_mut<'a>(wf: &'a mut RawWorkflow, id: &str) -> &'a mut RawTask {
    let task = wf.tasks.iter_mut().find(|task| task.value.id.value == id);
    &mut task.expect("the hint names a task").value
}

/// Do what one hint says.
fn follow(wf: &mut RawWorkflow, kind: &str, id: &str, advice: &str) {
    match kind {
        "unread-binding" => read_it(task_mut(wf, id), between(advice, "read it as `", "`")),
        "unproven-law" => prove_it(wf, id),
        "silent-literal" => {
            let written = between(advice, "`", "`");
            let meant = between(advice, "the reference form is `", "`");
            let RawAction::Infer(infer) = &mut task_mut(wf, id).action else {
                panic!("no prompt to correct in `{id}`");
            };
            infer.prompt.value = infer.prompt.value.replace(written, meant);
        }
        _ => {
            let exclude = between(advice, "`exclude: \"", "\"`");
            args_mut(task_mut(wf, id))["exclude"] = json!(exclude);
        }
    }
}

fn args_mut(task: &mut RawTask) -> &mut Value {
    let RawAction::Invoke(invoke) = &mut task.action else {
        panic!("`{}` calls no tool", task.id.value);
    };
    &mut invoke.args.as_mut().expect("the call has arguments").value
}

/// Read a binding where the verb takes a value: at the end of a prompt or a command, beside the
/// other fields of an input, or after a text.
fn read_it(task: &mut RawTask, island: &str) {
    let append = |text: &mut String| {
        text.push(' ');
        text.push_str(island);
    };
    match &mut task.action {
        RawAction::Infer(infer) => append(&mut infer.prompt.value),
        RawAction::Agent(agent) => append(&mut agent.prompt.value),
        RawAction::Exec(exec) => match &mut exec.command {
            RawCommand::Argv(argv) => {
                let mut last = argv.last().expect("argv is not empty").clone();
                island.clone_into(&mut last.value);
                argv.push(last);
            }
            RawCommand::Shell(line) => append(&mut line.value),
            other => panic!("no place in {other:?}"),
        },
        RawAction::Invoke(_) => {
            let args = args_mut(task);
            let place = ["input", "prompt", "message", "content"]
                .into_iter()
                .find(|place| args.get(*place).is_some())
                .expect("an argument takes a value");
            match &mut args[place] {
                Value::Object(fields) => {
                    fields.insert("read_too".to_owned(), json!(island));
                }
                Value::String(text) => append(text),
                other => panic!("no place in {other}"),
            }
        }
        other => panic!("no place in {other:?}"),
    }
}

/// Copy a law into a task of its own that reads known facts, and assert its output.
fn prove_it(wf: &mut RawWorkflow, id: &str) {
    let mut proof = (wf.tasks.iter())
        .find(|task| task.value.id.value == id)
        .expect("the hint names a task")
        .clone();
    let extra = workflow(&format!(
        "nika: extra\nconst: {{ known_facts: {{}} }}\ntasks:\n  {id}_holds:\n    with: {{ got: \
         \"${{{{ tasks.{id}_proof.output }}}}\" }}\n    invoke: {{ tool: \"nika:assert\", args: \
         {{ condition: \"${{{{ with.got == 1 }}}}\", message: \"the law moved\" }} }}\n"
    ))
    .expect("the assert parses");
    proof.value.id.value = format!("{id}_proof");
    proof.value.after.clear();
    (proof.value.when, proof.value.on_error, proof.value.group) = (None, None, None);
    // The binding only the `when:` read stays behind with it.
    let args = args_mut(&mut proof.value).to_string();
    (proof.value.with).retain(|(name, _)| args.contains(&format!("with.{}", name.value)));
    for (_, value) in &mut proof.value.with {
        value.value = json!("${{ const.known_facts }}");
    }
    wf.tasks.push(proof);
    wf.tasks.extend(extra.tasks);
    if !(wf.consts.iter()).any(|(name, _)| name.value == "known_facts") {
        wf.consts.extend(extra.consts);
    }
}

fn workflow(source: &str) -> Option<RawWorkflow> {
    parse(source, FileId::new(0), ParseMode::Strict).ok()
}

/// What following a hint leaves alone: the verdict and its codes, and for each task the file had,
/// its wave, the edges that admit it and its `when:`.
#[derive(Debug, PartialEq, Eq)]
struct Behaviour {
    clean: bool,
    codes: Vec<String>,
    tasks: BTreeMap<String, (Option<usize>, Vec<String>, String)>,
}

fn behaviour(wf: &RawWorkflow, report: &CheckReport, own: &BTreeSet<String>) -> Behaviour {
    let id = |index: usize| wf.tasks[index].value.id.value.clone();
    let ids: BTreeMap<String, usize> = (0..wf.tasks.len()).map(|at| (id(at), at)).collect();
    let edges = derive_edges(&wf.tasks, &ids);
    let tasks = (ids.iter())
        .filter(|(name, _)| own.contains(*name))
        .map(|(name, at)| {
            let wave = report.waves.iter().position(|wave| wave.contains(at));
            let admits = (edges.iter())
                .filter(|edge| edge.to == *at)
                .map(|edge| format!("{} {:?} {:?}", id(edge.from), edge.kind, edge.binding))
                .collect();
            let when = wf.tasks[*at].value.when.as_ref().map(|when| &when.value);
            (name.clone(), (wave, admits, format!("{when:?}")))
        })
        .collect();
    Behaviour {
        clean: report.is_clean(),
        codes: (report.findings.iter())
            .map(|finding| format!("{} {:?}", finding.kind, finding.code))
            .collect(),
        tasks,
    }
}

/// Follow every hint of the file, and give back the kinds that were followed.
fn follow_all(name: &str, source: &str) -> BTreeSet<&'static str> {
    let Some(mut wf) = workflow(source) else {
        return BTreeSet::new();
    };
    let before = check(&wf);
    let own: BTreeSet<String> = (wf.tasks.iter())
        .map(|task| task.value.id.value.clone())
        .collect();
    let was = behaviour(&wf, &before, &own);
    let mut kinds = BTreeSet::new();
    for hint in &before.hints {
        if FOLLOWED.contains(&hint.kind) {
            follow(&mut wf, hint.kind, &hint.task, &hint.advice);
            kinds.insert(hint.kind);
        }
    }
    if kinds.is_empty() {
        return kinds;
    }
    let after = check(&wf);
    assert_eq!(behaviour(&wf, &after, &own), was, "{name}");
    assert!(
        paid_ready(&after.hints) || !paid_ready(&before.hints),
        "{name}"
    );
    let said: BTreeSet<(&str, &str)> = (before.hints.iter())
        .map(|hint| (hint.kind, hint.task.as_str()))
        .collect();
    for hint in &after.hints {
        assert!(
            !FOLLOWED.contains(&hint.kind),
            "{name}: followed, and told again: {hint:?}"
        );
        // The assert of a new proof may be told where to stand; no task of the file is told more.
        assert!(
            said.contains(&(hint.kind, hint.task.as_str())) || hint.task.ends_with("_holds"),
            "{name}: a second hint: {hint:?}"
        );
    }
    kinds
}

fn programs(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("the folder is there") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            programs(&path, out);
        } else if (path.file_name().and_then(|name| name.to_str()))
            .is_some_and(nika_source::is_canonical_program_file_name)
        {
            out.push(path);
        }
    }
}

#[test]
fn every_hint_followed_in_a_shipped_file_changes_nothing_else() {
    if skip_in_mutants_sandbox() {
        return;
    }
    let kit = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../.agents/plugins/nika/recipes"
    );
    let mut files = Vec::new();
    for dir in [PathBuf::from(kit), spec_dir().join("examples")] {
        programs(&dir, &mut files);
    }
    let mut kinds = BTreeSet::new();
    for path in &files {
        let source = std::fs::read_to_string(path).expect("the file reads");
        kinds.extend(follow_all(&path.display().to_string(), &source));
    }
    // The walk met something to follow, so a green here is not an empty one.
    assert_eq!(
        kinds,
        BTreeSet::from(["unproven-law", "unread-binding"]),
        "{} files",
        files.len()
    );
}

/// The files where the order an unread binding holds is easy to lose: beside a looser edge on the
/// same producer, on a producer that may be skipped, and on a group.
#[test]
fn an_unread_binding_followed_keeps_the_order_it_holds() {
    let log = "invoke: { tool: \"nika:log\", args: { level: info, message: \"done\" } }";
    let ask = "infer: { prompt: hi, max_tokens: 8 }";
    for (name, tasks, waited) in [
        (
            "a status read beside the unread value",
            format!(
                "  tests:\n    {ask}\n  deploy:\n    with: {{ status: \"${{{{ tasks.tests.status \
                 }}}}\", result: \"${{{{ tasks.tests.output }}}}\" }}\n    when: ${{{{ \
                 with.status == 'success' }}}}\n    {log}\n"
            ),
            "`deploy` to wait for `tests`",
        ),
        (
            "a terminal order beside the unread value",
            format!(
                "  tests:\n    {ask}\n  deploy:\n    after: {{ tests: terminal }}\n    with: {{ \
                 result: \"${{{{ tasks.tests.output }}}}\" }}\n    {log}\n"
            ),
            "`deploy` to wait for `tests`",
        ),
        (
            "the error of a task that is skipped when it fails",
            format!(
                "  primary:\n    on_error: {{ skip: true }}\n    {ask}\n  fallback:\n    with: {{ \
                 why: \"${{{{ tasks.primary.error }}}}\" }}\n    {ask}\n"
            ),
            "`fallback` to wait for `primary`",
        ),
        (
            "a producer whose condition is false",
            format!(
                "  refresh:\n    when: false\n    {ask}\n  report:\n    with: {{ cache: \"${{{{ \
                 tasks.refresh.output }}}}\" }}\n    {log}\n"
            ),
            "`report` to wait for `refresh`",
        ),
        (
            "a group",
            format!(
                "  one:\n    group: builds\n    {ask}\n  two:\n    group: builds\n    {ask}\n  \
                 publish:\n    with: {{ built: \"${{{{ group.builds }}}}\" }}\n    {log}\n"
            ),
            "`publish` to wait for the group `builds`",
        ),
    ] {
        let source = format!("nika: w\nmodel: mock/echo\ntasks:\n{tasks}");
        let wf = workflow(&source).unwrap_or_else(|| panic!("{name} parses: {source}"));
        let advice: Vec<String> = (check(&wf).hints.into_iter())
            .filter(|hint| hint.kind == "unread-binding")
            .map(|hint| hint.advice)
            .collect();
        assert_eq!(advice.len(), 1, "{name}: {advice:?}");
        assert!(advice[0].ends_with(waited), "{name}: {}", advice[0]);
        for lost in ["remove", "replace", "drop", "after:"] {
            assert!(!advice[0].contains(lost), "{name}: {}", advice[0]);
        }
        follow_all(name, &source);
    }
}

#[test]
fn a_literal_and_a_readme_hint_followed_change_nothing_else() {
    let up = "  up:\n    infer: { prompt: hi, max_tokens: 8 }\n";
    let prompt = |text: &str| {
        format!(
            "nika: w\nmodel: mock/echo\ntasks:\n{up}  t:\n    with: {{ title: \"${{{{ \
             tasks.up.output }}}}\" }}\n    infer: {{ prompt: \"Title: {text}\", max_tokens: 8 }}\n"
        )
    };
    for text in ["{{ title }}", "{{ with.title }}", "{{ $json.title }}"] {
        let kinds = follow_all(text, &prompt(text));
        assert_eq!(kinds, BTreeSet::from(["silent-literal"]), "{text}");
    }
    let glob = "nika: w\nmodel: mock/echo\npermits:\n  tools: [\"nika:glob\"]\n  fs: { read: \
                [\"./notes/**\"] }\ntasks:\n  list:\n    invoke: { tool: \"nika:glob\", args: { \
                pattern: \"./notes/*.md\" } }\n  sum:\n    with: { notes: \"${{ tasks.list.output \
                }}\" }\n    infer: { prompt: \"Sort ${{ with.notes }}\", max_tokens: 8 }\n";
    assert_eq!(follow_all("glob", glob), BTreeSet::from(["glob-readme"]));
}
