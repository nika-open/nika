// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! An answer holds every field the language gives a task. The fields come from the language's own
//! schema: a field added to it fails here until it has its line in [`FILES`] or its reason in
//! [`LEFT_OUT`]. Nothing runs: what the answer to a gate releases is taken over a file, then over
//! the same file with one field edited.

use std::path::Path;

use nika_runtime_laws::approval::{Released, changed};
use serde_json::json;

use super::*;
use crate::approval::released::Leg;

/// The fields an answer does not hold as written: the path of a text kept in a file of the
/// project. The run reads that file before its first task, so the answer holds the text itself,
/// as `prompt:`, `system:` or `schema:`.
const LEFT_OUT: [&str; 6] = [
    "agent.prompt.file",
    "agent.schema.file",
    "agent.system.file",
    "infer.prompt.file",
    "infer.schema.file",
    "infer.system.file",
];

/// The gate, and the task `t` behind it.
const GATED: &str = r#"nika: every-field
model: mock/echo
const: { next: "b" }
tasks:
  approve:
    invoke: { tool: "nika:prompt", args: { mode: "confirm", message: "Go?" } }
  t:
    after: { approve: success }
"#;

const EXEC: &str = r#"    group: left
    when: true
    for_each:
      items: ["a"]
      max_parallel: 2
      max_items: 4
      min_interval: "1s"
      deadline: "1m"
      fail_fast: true
    retry:
      max_attempts: 2
      backoff_ms: 10
      backoff_strategy: fixed
      backoff_max_ms: 100
      jitter: true
      on_codes: ["NIKA-EXEC-001"]
    on_error: { recover: "a", on_codes: ["NIKA-EXEC-002"] }
    timeout: "30s"
    with: { word: "a" }
    extract: { first: ".a" }
    lift: [{ law: taint, from: "with.word", because: "checked" }]
    returns: string
    exec:
      command: ["echo", "one"]
      cwd: "./a"
      env: { WORD: "a" }
      stdin: "text"
      capture: stdout
      ok_exit: [0]
      decode: json
"#;

const INFER: &str = r#"    infer:
      prompt: "a"
      system: "a"
      model: "mock/echo"
      access:
        via: codex
        protocol: acp
        service_tier: standard
        profile: work
        fallback:
          - via: claude-code
            protocol: acp
            service_tier: fast
            profile: home
            model: "anthropic/one"
            reasoning: { effort: low }
      reasoning: { effort: high }
      temperature: 0.1
      max_tokens: 10
      schema: { type: object }
      thinking: { enabled: true, budget_tokens: 2048 }
      vision: [{ source: file, path: "./a.png" }]
"#;

const CLASSIFY: &str = r#"    infer:
      prompt: "a"
      classify: { options: { left: "a", right: "b" }, none: true, min_confidence: 0.5 }
"#;

const AGENT: &str = r#"    agent:
      prompt: "a"
      system: "a"
      model: "mock/echo"
      access:
        via: codex
        protocol: acp
        service_tier: standard
        profile: work
        fallback:
          - via: claude-code
            protocol: acp
            service_tier: fast
            profile: home
            model: "anthropic/one"
            reasoning: { effort: low }
      reasoning: { effort: high }
      tools: ["nika:read"]
      skills: ["./a.md"]
      max_turns: 3
      max_tokens_total: 100
      temperature: 0.1
      schema: { type: object }
      images: { save: "./a.png", draw: { model: "openai/one", max: 1 } }
      vision: [{ source: file, path: "./ref.png" }]
"#;

const INVOKE: &str = r#"    invoke: { tool: "nika:write", args: { path: "./a.txt", content: "a" } }
"#;

const CHILD: &str = r#"    invoke: { workflow: "./a.nika", args: { word: "a" } }
"#;

/// A field, its text in the file, and the text it becomes. One that becomes `${{ const.next }}`
/// is a field the engine renders: the answer then holds that constant's value too.
type Edit = (&'static str, &'static str, &'static str);

/// Each task, its verb's name before its fields, and one edit of each field.
const FILES: [(&str, &str, &[Edit]); 9] = [
    ("", EXEC, TASK_FIELDS),
    ("exec.", EXEC, EXEC_FIELDS),
    ("infer.", INFER, MODEL_FIELDS),
    ("infer.", INFER, INFER_FIELDS),
    ("infer.", CLASSIFY, CLASSIFY_FIELDS),
    ("agent.", AGENT, MODEL_FIELDS),
    ("agent.", AGENT, AGENT_FIELDS),
    ("invoke.", INVOKE, INVOKE_FIELDS),
    ("invoke.", CHILD, CHILD_FIELDS),
];

const TASK_FIELDS: &[Edit] = &[
    ("after", "approve: success", "approve: terminal"),
    ("group", "group: left", "group: right"),
    ("when", "when: true", "when: \"${{ const.next == true }}\""),
    (
        "for_each.items",
        "items: [\"a\"]",
        "items: \"${{ const.next }}\"",
    ),
    (
        "for_each.max_parallel",
        "max_parallel: 2",
        "max_parallel: 3",
    ),
    ("for_each.max_items", "max_items: 4", "max_items: 5"),
    (
        "for_each.min_interval",
        "min_interval: \"1s\"",
        "min_interval: \"2s\"",
    ),
    ("for_each.deadline", "deadline: \"1m\"", "deadline: \"2m\""),
    ("for_each.fail_fast", "fail_fast: true", "fail_fast: false"),
    ("retry.max_attempts", "max_attempts: 2", "max_attempts: 3"),
    ("retry.backoff_ms", "backoff_ms: 10", "backoff_ms: 20"),
    (
        "retry.backoff_strategy",
        "backoff_strategy: fixed",
        "backoff_strategy: linear",
    ),
    (
        "retry.backoff_max_ms",
        "backoff_max_ms: 100",
        "backoff_max_ms: 200",
    ),
    ("retry.jitter", "jitter: true", "jitter: false"),
    ("retry.on_codes", "NIKA-EXEC-001", "NIKA-EXEC-003"),
    (
        "on_error.recover",
        "recover: \"a\"",
        "recover: \"${{ const.next }}\"",
    ),
    ("on_error.skip", "recover: \"a\"", "skip: true"),
    ("on_error.on_codes", "NIKA-EXEC-002", "NIKA-EXEC-003"),
    ("timeout", "timeout: \"30s\"", "timeout: \"40s\""),
    ("with", "word: \"a\"", "word: \"${{ const.next }}\""),
    ("extract", "first: \".a\"", "first: \".b\""),
    (
        "lift.law",
        "law: taint, from: \"with.word\"",
        "law: data-as-code",
    ),
    ("lift.from", "\"with.word\"", "\"with.other\""),
    ("lift.because", "checked", "read again"),
    ("returns", "returns: string", "returns: number"),
];

const EXEC_FIELDS: &[Edit] = &[
    ("command", "\"one\"", "\"${{ const.next }}\""),
    (
        "shell",
        "command: [\"echo\", \"one\"]",
        "shell: \"echo ${{ const.next }}\"",
    ),
    ("cwd", "cwd: \"./a\"", "cwd: \"${{ const.next }}\""),
    ("env", "WORD: \"a\"", "WORD: \"${{ const.next }}\""),
    ("stdin", "stdin: \"text\"", "stdin: \"${{ const.next }}\""),
    ("capture", "capture: stdout", "capture: combined"),
    ("ok_exit", "ok_exit: [0]", "ok_exit: [0, 1]"),
    ("decode", "decode: json", "decode: jsonl"),
];

/// The fields `infer:` and `agent:` share.
const MODEL_FIELDS: &[Edit] = &[
    ("prompt", "prompt: \"a\"", "prompt: \"${{ const.next }}\""),
    ("system", "system: \"a\"", "system: \"${{ const.next }}\""),
    ("model", "\"mock/echo\"", "\"${{ const.next }}\""),
    ("access.via", "via: codex", "via: gemini"),
    (
        "access.protocol",
        "        protocol: acp\n        service_tier: standard",
        "        service_tier: standard",
    ),
    (
        "access.service_tier",
        "service_tier: standard",
        "service_tier: fast",
    ),
    ("access.profile", "profile: work", "profile: other"),
    ("access.fallback.via", "via: claude-code", "via: gemini"),
    (
        "access.fallback.protocol",
        "            protocol: acp\n            service_tier: fast",
        "            service_tier: fast",
    ),
    (
        "access.fallback.service_tier",
        "service_tier: fast",
        "service_tier: standard",
    ),
    ("access.fallback.profile", "profile: home", "profile: other"),
    ("access.fallback.model", "anthropic/one", "anthropic/two"),
    (
        "access.fallback.reasoning.effort",
        "effort: low",
        "effort: medium",
    ),
    ("reasoning.effort", "effort: high", "effort: medium"),
    ("temperature", "temperature: 0.1", "temperature: 0.2"),
    (
        "schema",
        "{ type: object }",
        "{ type: object, title: \"${{ const.next }}\" }",
    ),
];

const INFER_FIELDS: &[Edit] = &[
    ("max_tokens", "max_tokens: 10", "max_tokens: 20"),
    ("thinking.enabled", "enabled: true", "enabled: false"),
    (
        "thinking.budget_tokens",
        "budget_tokens: 2048",
        "budget_tokens: 4096",
    ),
    ("vision.path", "\"./a.png\"", "\"${{ const.next }}\""),
    (
        "vision.source",
        "source: file, path: \"./a.png\"",
        "source: url, url: \"./a.png\"",
    ),
    (
        "vision.url",
        "source: file, path: \"./a.png\"",
        "source: url, url: \"${{ const.next }}\"",
    ),
];

const CLASSIFY_FIELDS: &[Edit] = &[
    (
        "classify.options",
        "right: \"b\"",
        "right: \"${{ const.next }}\"",
    ),
    ("classify.none", "none: true", "none: false"),
    (
        "classify.min_confidence",
        "min_confidence: 0.5",
        "min_confidence: 0.6",
    ),
];

const AGENT_FIELDS: &[Edit] = &[
    ("tools", "nika:read", "nika:glob"),
    ("skills", "./a.md", "./b.md"),
    ("max_turns", "max_turns: 3", "max_turns: 4"),
    (
        "max_tokens_total",
        "max_tokens_total: 100",
        "max_tokens_total: 200",
    ),
    (
        "images.save",
        "save: \"./a.png\"",
        "save: \"${{ const.next }}\"",
    ),
    ("images.draw.model", "openai/one", "openai/two"),
    ("images.draw.max", "max: 1", "max: 4"),
    ("vision.path", "\"./ref.png\"", "\"${{ const.next }}\""),
    (
        "vision.source",
        "source: file, path: \"./ref.png\"",
        "source: url, url: \"./ref.png\"",
    ),
    (
        "vision.url",
        "source: file, path: \"./ref.png\"",
        "source: url, url: \"${{ const.next }}\"",
    ),
];

const INVOKE_FIELDS: &[Edit] = &[
    ("tool", "nika:write", "nika:edit"),
    ("args", "content: \"a\"", "content: \"${{ const.next }}\""),
];

const CHILD_FIELDS: &[Edit] = &[("workflow", "./a.nika", "./b.nika")];

/// The name of every field under `shape`, a field in a field after a dot, an entry of a list as
/// its list. What a type says inside itself (`returns:`) is one field: it is held whole.
fn fields_of(schema: &Value, shape: &Value, at: &str, fields: &mut BTreeSet<String>) {
    if let Some(name) = shape["$ref"].as_str() {
        let name = name.rsplit('/').next().expect("a definition");
        if name != "typeExpr" {
            fields_of(schema, &schema["$defs"][name], at, fields);
        }
        return;
    }
    for (name, field) in shape["properties"].as_object().into_iter().flatten() {
        let field_at = if at.is_empty() {
            name.clone()
        } else {
            format!("{at}.{name}")
        };
        fields_of(schema, field, &field_at, fields);
        fields.insert(field_at);
    }
    let branches = ["oneOf", "anyOf", "allOf"].map(|key| shape[key].as_array());
    let nested = ["items", "then", "else"].map(|key| shape.get(key));
    for inner in (branches.into_iter().flatten().flatten()).chain(nested.into_iter().flatten()) {
        fields_of(schema, inner, at, fields);
    }
}

/// What the answer to the gate of `yaml` releases.
fn asked_over(yaml: &str) -> Released {
    let (wf, none) = (parsed(yaml), BTreeMap::new());
    let held = |paths: [&str; 2]| paths.map(|path| (path.to_owned(), path.repeat(8)));
    let skills = BTreeMap::from(held(["./a.md", "./b.md"]));
    let children = BTreeMap::from(held(["./a.nika", "./b.nika"]));
    let ctx = ResumeContext::of(&wf, &BTreeMap::new(), None, &skills, &children, None, &none);
    let book = ApprovalBook::new();
    book.begin_run(&wf, "nonce".to_owned(), &ctx);
    let (records, values) = (BTreeMap::new(), BTreeMap::new());
    let leg = Leg {
        wf: &wf,
        frozen: &records,
        known: &records,
        done: &BTreeSet::new(),
        inputs: &values,
        consts: &values,
        ctx: &ctx,
        root: Path::new("."),
    };
    let closure = book.closure_for("approve");
    let behind: Vec<_> = closure.gated.iter().map(|gated| &gated.task).collect();
    assert_eq!(behind, ["t"], "the task waits behind the gate");
    let released = leg.released("approve", &closure, &json!("Go?"));
    released.expect("each name has its digest")
}

#[test]
fn an_answer_holds_every_field_the_language_gives_a_task() {
    let schema: Value = serde_json::from_str(nika_pack::schema_json()).expect("the schema");
    let mut unheld = BTreeSet::new();
    fields_of(&schema, &schema["$defs"]["task"], "", &mut unheld);
    for field in LEFT_OUT {
        assert!(unheld.remove(field), "`{field}` is not in the schema");
    }

    let (mut standing, mut unread) = (Vec::new(), Vec::new());
    for (verb, task, edits) in FILES {
        let file = format!("{GATED}{task}");
        let then = asked_over(&file);
        for (field, from, to) in edits {
            let field = format!("{verb}{field}");
            assert_eq!(file.matches(from).count(), 1, "{field}: `{from}`");
            let now = asked_over(&file.replace(from, to));
            let said = changed(&then, &now).unwrap_or_default();
            if !said.contains("task `t` was edited") {
                standing.push(field.clone());
            }
            if to.contains("const.next") && !now.to_json().contains("\"const.next\"") {
                unread.push(field.clone());
            }
            // The field, and each field it is written in.
            let mut held = field.as_str();
            unheld.remove(held);
            while let Some((outer, _)) = held.rsplit_once('.') {
                unheld.remove(outer);
                held = outer;
            }
        }
    }
    assert_eq!(standing, [""; 0], "an edit of these keeps the answer");
    assert_eq!(unread, [""; 0], "a constant these read is not named");
    assert_eq!(
        Vec::from_iter(unheld),
        [""; 0],
        "a field of the language with no line here"
    );
}
