// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The parse refusals a newcomer meets first teach the shape they refused
//! (#1600, #1608): a scalar verb body, an untyped input, a builtin written as
//! a task key, and a YAML syntax error that names its site and its usual cause.

use crate::error::SchemaError;
use crate::parser::tool_call::{TaughtCall, taught_call};
use crate::parser::{ParseMode, parse};
use crate::source::FileId;

fn refusal(source: &str) -> SchemaError {
    match parse(source, FileId::new(0), ParseMode::Strict) {
        Ok(_) => panic!("the fixture must be refused:\n{source}"),
        Err(err) => err,
    }
}

/// The teaching `key:` written as a task key is refused with (NIKA-PARSE-005), without the
/// field list every unknown task key ends with (checked present, then cut off).
fn task_key_teaching(key: &str) -> String {
    let err = refusal(&format!("nika: p\ntasks:\n  a:\n    {key}: {{}}\n"));
    assert_eq!(
        err.spec_code().to_string(),
        "NIKA-PARSE-005",
        "`{key}:` → {err}"
    );
    let SchemaError::UnknownField {
        teaching: Some(teaching),
        ..
    } = &err
    else {
        panic!("`{key}:` → an unknown-field refusal with a teaching: {err:?}");
    };
    let mut fields = crate::parser::tasks::TASK_KEYS.to_vec();
    fields.extend_from_slice(crate::parser::verbs::VERB_KEYS);
    let list = format!(" · the fields here: {}", fields.join(" · "));
    teaching
        .strip_suffix(list.as_str())
        .unwrap_or_else(|| panic!("`{key}:` ends with the field list: {teaching}"))
        .to_owned()
}

/// The NIKA-PARSE-019 message a scalar `invoke: <target>` body is refused with.
fn scalar_invoke_message(target: &str) -> String {
    let err = refusal(&format!("nika: p\ntasks:\n  a:\n    invoke: {target}\n"));
    assert_eq!(
        err.spec_code().to_string(),
        "NIKA-PARSE-019",
        "`invoke: {target}` → {err}"
    );
    match err {
        SchemaError::Validation { message, .. } => message,
        other => panic!("`invoke: {target}` → a validation refusal: {other:?}"),
    }
}

/// The 1-based line a refusal's span starts on.
fn span_line(source: &str, err: &SchemaError) -> usize {
    let span = err.span().unwrap_or_else(|| panic!("a span: {err:?}"));
    let start = usize::try_from(span.start.0).unwrap_or(usize::MAX);
    source[..start.min(source.len())].matches('\n').count() + 1
}

#[test]
fn a_scalar_verb_body_teaches_its_skeleton() {
    for (body, skeleton) in [
        ("infer: \"say hi\"", "infer: { prompt: \"say hi\" }"),
        ("invoke: nika:jq", "invoke: { tool: nika:jq, args: {"),
        (
            "agent: research the topic",
            "agent: { prompt: \"research the topic\" }",
        ),
    ] {
        let err = refusal(&format!(
            "nika: p\nmodel: mock/echo\ntasks:\n  a:\n    {body}\n"
        ));
        assert_eq!(err.spec_code().to_string(), "NIKA-PARSE-019", "{err}");
        let message = err.to_string();
        assert!(message.contains(skeleton), "`{body}` → {message}");
    }
    let child = refusal("nika: p\ntasks:\n  a:\n    invoke: ./child.nika\n").to_string();
    assert!(
        child.contains("invoke: { workflow: ./child.nika }"),
        "{child}"
    );
}

#[test]
fn an_untyped_input_teaches_the_typed_form_and_the_roster() {
    let err = refusal(
        "nika: p\nmodel: mock/echo\ninputs:\n  topic: {default: x}\ntasks:\n  a:\n    infer: {prompt: hi}\n",
    );
    assert_eq!(err.spec_code().to_string(), "NIKA-PARSE-019", "{err}");
    let message = err.to_string();
    for needle in [
        "topic: { type: string, default: \"x\" }",
        "integer",
        "timestamp",
    ] {
        assert!(message.contains(needle), "`{needle}` → {message}");
    }
    let count = refusal(
        "nika: p\ninputs:\n  n: {default: 3}\ntasks:\n  a:\n    exec: { command: [\"true\"] }\n",
    )
    .to_string();
    assert!(
        count.contains("n: { type: integer, default: 3 }"),
        "{count}"
    );
}

/// The roster an untyped input is taught is the type grammar's own spelling.
#[test]
fn the_taught_type_roster_round_trips_through_the_type_grammar() {
    let roster = crate::parser::envelope_values::primitive_roster();
    assert_eq!(roster.len(), 10, "{roster:?}");
    for name in roster {
        assert!(
            nika_types::types::Primitive::from_name(name).is_some_and(|p| p.as_str() == name),
            "`{name}` is taught but the type grammar refuses it"
        );
    }
}

/// A builtin written as a task key is taught the call a scalar `invoke:` naming it is taught:
/// `args:` names the keys the builtin requires unconditionally, `{ … }` when it requires none.
#[test]
fn a_builtin_written_as_a_task_key_teaches_the_invoke_call() {
    for (key, taught) in [
        (
            "fetch",
            "`nika:fetch` is a builtin tool, and a tool is called by the `invoke:` verb — \
             `invoke: { tool: nika:fetch, args: { … } }`",
        ),
        (
            "convert",
            "`nika:convert` is a builtin tool, and a tool is called by the `invoke:` verb — \
             `invoke: { tool: nika:convert, args: { input: …, from: …, to: … } }`",
        ),
        (
            "jq",
            "`nika:jq` is a builtin tool, and a tool is called by the `invoke:` verb — \
             `invoke: { tool: nika:jq, args: { expression: … } }`",
        ),
        (
            "uuid",
            "`nika:uuid` is a builtin tool, and a tool is called by the `invoke:` verb — \
             `invoke: { tool: nika:uuid, args: { … } }`",
        ),
    ] {
        assert_eq!(task_key_teaching(key), taught, "`{key}:`");
    }
    // A key that is no builtin keeps the generic refusal.
    let other = refusal("nika: p\ntasks:\n  a:\n    zzz: 1\n").to_string();
    assert!(!other.contains("invoke: { tool: nika:"), "{other}");
}

/// `nika:compose` and `nika:done` run only inside an `agent:` loop (the context law the check
/// refuses their standalone `invoke:` with), so neither refusal teaches an `invoke:` for them:
/// both say where they run and show the loop that lists them.
#[test]
fn a_loop_only_builtin_is_taught_as_a_tool_of_the_agent_loop() {
    for tool in ["nika:compose", "nika:done"] {
        let sentence = format!(
            "`{tool}` is a builtin tool that runs only inside an `agent:` loop, never in a \
             standalone `invoke:` — list it in the loop's tools: \
             `agent: {{ prompt: \"…\", tools: [{tool}] }}`"
        );
        let bare = tool.trim_start_matches("nika:");
        for key in [bare, tool] {
            assert_eq!(task_key_teaching(key), sentence, "`{key}:`");
        }
        for target in [bare, tool] {
            assert_eq!(
                scalar_invoke_message(target),
                format!("`invoke:` body must be a YAML mapping, but {sentence}"),
                "`invoke: {target}`"
            );
        }
        // Followed as written, the taught loop parses.
        parse(
            &format!(
                "nika: p\nmodel: mock/echo\ntasks:\n  a:\n    \
                 agent: {{ prompt: \"…\", tools: [{tool}] }}\n"
            ),
            FileId::new(0),
            ParseMode::Strict,
        )
        .unwrap_or_else(|err| panic!("the taught loop for `{tool}` must parse: {err}"));
    }
}

/// One helper teaches both refusals: for every builtin the catalog holds, a task key naming it
/// and a scalar `invoke:` naming it show the same call.
#[test]
fn a_builtin_task_key_and_a_scalar_invoke_teach_the_same_call() {
    for builtin in nika_catalog::all_builtins() {
        let shown = match taught_call(&format!("nika:{}", builtin.name)) {
            TaughtCall::Invoke(call) => format!("`{call}`"),
            TaughtCall::AgentLoop(sentence) => sentence,
        };
        // `prompt:` at task level is first a model call's field, taught as `infer:`'s; only
        // its scalar `invoke:` reaches the shared call.
        if builtin.name != "prompt" {
            let key = task_key_teaching(builtin.name);
            assert!(key.ends_with(&shown), "`{}:` → {key}", builtin.name);
        }
        let scalar = scalar_invoke_message(builtin.name);
        assert!(
            scalar.contains(&shown),
            "`invoke: {}` → {scalar}",
            builtin.name
        );
    }
}

#[test]
fn a_colon_in_a_plain_value_names_its_site_and_the_quote_repair() {
    let source = "nika: p\nmodel: mock/echo\ntasks:\n  a:\n    infer:\n      prompt: Note: this has a colon: here\n";
    let err = refusal(source);
    assert!(
        matches!(err, SchemaError::YamlSyntax { span: Some(_), .. }),
        "{err:?}"
    );
    assert_eq!(span_line(source, &err), 6, "{err:?}");
    let message = err.to_string();
    assert!(
        message.contains("mapping values are not allowed") && message.contains("quote"),
        "{message}"
    );
}

#[test]
fn a_bare_expression_in_a_flow_mapping_teaches_quoting_it() {
    let source = "nika: p\nmodel: mock/echo\ninputs:\n  t: {type: string, default: x}\ntasks:\n  a:\n    infer: {prompt: ${{ inputs.t }}}\n";
    let err = refusal(source);
    assert!(
        matches!(err, SchemaError::YamlSyntax { span: Some(_), .. }),
        "{err:?}"
    );
    assert_eq!(span_line(source, &err), 7, "{err:?}");
    let message = err.to_string();
    assert!(
        message.contains("quote") && message.contains("\"${{ … }}\""),
        "{message}"
    );
}

/// A taught skeleton must be one the parser accepts as written: a bare builtin
/// is reflected under its `nika:` prefix, an `mcp:` reference as written, and
/// any other bare word gets the placeholder rather than a refused `tool:`.
#[test]
fn a_scalar_invoke_teaches_a_tool_reference_the_parser_accepts() {
    for (target, skeleton) in [
        ("fetch", "invoke: { tool: nika:fetch, args: {"),
        ("nika:jq", "invoke: { tool: nika:jq, args: {"),
        (
            "mcp:docs/search",
            "invoke: { tool: mcp:docs/search, args: {",
        ),
        ("zzz", "invoke: { tool: nika:<name>, args: {"),
    ] {
        let message =
            refusal(&format!("nika: p\ntasks:\n  a:\n    invoke: {target}\n")).to_string();
        assert!(message.contains(skeleton), "`invoke: {target}` → {message}");
    }
    // Followed as written, the taught builtin call parses.
    parse(
        "nika: p\ntasks:\n  a:\n    invoke: { tool: nika:fetch, args: { url: \"https://example.com\" } }\n",
        FileId::new(0),
        ParseMode::Strict,
    )
    .unwrap_or_else(|err| panic!("the taught form must parse: {err}"));
}

/// #2126 · a scalar `invoke:` naming a known builtin is taught with the keys that builtin
/// requires unconditionally; a tool that requires none, or whose arguments this layer cannot
/// know (an `mcp:` tool, an unknown name), keeps `{ … }`.
#[test]
fn a_scalar_invoke_teaches_the_arguments_the_tool_requires() {
    let or_child = " (a tool), or `invoke: { workflow: ./child.nika }` (a child workflow)";
    for (target, call) in [
        ("nika:date", "invoke: { tool: nika:date, args: { op: … } }"),
        (
            "convert",
            "invoke: { tool: nika:convert, args: { input: …, from: …, to: … } }",
        ),
        (
            "nika:jq",
            "invoke: { tool: nika:jq, args: { expression: … } }",
        ),
        // A conditional contract requires nothing unconditionally: fetch takes `url:` or, in
        // its place, a `connection:`, and each mode its own key (`jq:` with `mode: jq`,
        // `selector:` with `mode: selector`).
        ("fetch", "invoke: { tool: nika:fetch, args: { … } }"),
        (
            "mcp:docs/search",
            "invoke: { tool: mcp:docs/search, args: { … } }",
        ),
        // A `nika:` name the catalog does not hold: its arguments are unknown here.
        ("nika:zzz", "invoke: { tool: nika:zzz, args: { … } }"),
        ("zzz", "invoke: { tool: nika:<name>, args: { … } }"),
    ] {
        assert_eq!(
            scalar_invoke_message(target),
            format!("`invoke:` body must be a YAML mapping — write `{call}`{or_child}"),
            "`invoke: {target}`"
        );
    }
    // Filled in as taught, the call parses.
    parse(
        "nika: p\ntasks:\n  a:\n    invoke: { tool: nika:date, args: { op: now } }\n",
        FileId::new(0),
        ParseMode::Strict,
    )
    .unwrap_or_else(|err| panic!("the taught form must parse: {err}"));
}

/// A list or mapping default names its container form, never a primitive it is not, and keeps
/// the default; a `null` default names no type it cannot know.
#[test]
fn an_untyped_container_input_teaches_its_container_form() {
    for (entry, skeleton) in [
        (
            "tags: {default: [a, b]}",
            "tags: { type: { array: string }, default: [\"a\",\"b\"] }",
        ),
        (
            "mixed: {default: [1, a]}",
            "mixed: { type: { array: <T> }, default: [1,\"a\"] }",
        ),
        (
            "conf: {default: {k: v}}",
            "conf: { type: { object: { field: <T> } }, default: {\"k\":\"v\"} }",
        ),
        (
            "none: {default: null}",
            "none: { type: <T>, default: null }",
        ),
    ] {
        let message = refusal(&format!(
            "nika: p\ninputs:\n  {entry}\ntasks:\n  a:\n    exec: {{ command: [\"true\"] }}\n"
        ))
        .to_string();
        assert!(message.contains(skeleton), "`{entry}` → {message}");
    }
}

/// The roster an untyped input is taught is the one the type grammar's own refusal prints, so
/// a primitive added to the grammar cannot be missing from this teaching.
#[test]
fn the_taught_roster_is_the_type_grammars_own() {
    let roster = crate::parser::envelope_values::primitive_roster().join(" · ");
    let refusal = nika_types::types::parse_type(
        &serde_json::json!("zzzzzz"),
        &std::collections::BTreeSet::new(),
        "t",
    )
    .map(|_| ())
    .err()
    .map(|err| err.detail)
    .unwrap_or_default();
    assert!(
        refusal.contains(&format!("the primitives are {roster};")),
        "taught `{roster}` but the grammar says: {refusal}"
    );
}

/// A builtin task key is recognized with its `nika:` prefix too.
#[test]
fn a_prefixed_builtin_task_key_teaches_the_invoke_call() {
    for (key, taught) in [
        (
            "nika:fetch",
            "`nika:fetch` is a builtin tool, and a tool is called by the `invoke:` verb — \
             `invoke: { tool: nika:fetch, args: { … } }`",
        ),
        (
            "nika:convert",
            "`nika:convert` is a builtin tool, and a tool is called by the `invoke:` verb — \
             `invoke: { tool: nika:convert, args: { input: …, from: …, to: … } }`",
        ),
    ] {
        assert_eq!(task_key_teaching(key), taught, "`{key}:`");
    }
}

/// The colon cause names both readings of `outer: inner: rest`: a value to quote, and a key
/// that meant to nest. A flow mapping whose expression is already quoted is not told to quote
/// it.
#[test]
fn a_yaml_cause_names_what_the_line_shows_and_nothing_else() {
    let nested =
        refusal("nika: p\nmodel: mock/echo\ntasks:\n  a:\n    infer: prompt: hi\n").to_string();
    assert!(
        nested.contains("quote the whole value")
            && nested.contains(
                "if `prompt:` is a key of its own, put it on its own line, indented under `infer:`"
            ),
        "{nested}"
    );
    let sentence = refusal(
        "nika: p\nmodel: mock/echo\ntasks:\n  a:\n    infer:\n      prompt: a long note here: with a colon\n",
    )
    .to_string();
    assert!(
        sentence.contains("quote the whole value") && !sentence.contains("is a key of its own"),
        "{sentence}"
    );
    let quoted = refusal(
        "nika: p\nmodel: mock/echo\ninputs:\n  t: {type: string, default: x}\ntasks:\n  a:\n    infer: {prompt: \"${{ inputs.t }}\", system: a: b}\n",
    )
    .to_string();
    assert!(!quoted.contains("an expression must be quoted"), "{quoted}");
    let in_text = refusal(
        "nika: p\nmodel: mock/echo\ninputs:\n  t: {type: string, default: x}\ntasks:\n  a:\n    infer: {prompt: \"say ${{ inputs.t }}\", system: a: b}\n",
    )
    .to_string();
    assert!(
        !in_text.contains("an expression must be quoted"),
        "{in_text}"
    );
    let single = refusal(
        "nika: p\nmodel: mock/echo\ninputs:\n  t: {type: string, default: x}\ntasks:\n  a:\n    infer: {prompt: 'it''s ${{ inputs.t }}', system: a: b}\n",
    )
    .to_string();
    assert!(!single.contains("an expression must be quoted"), "{single}");
    // Unquoted, the same expression is told to be quoted.
    let bare = refusal(
        "nika: p\nmodel: mock/echo\ninputs:\n  t: {type: string, default: x}\ntasks:\n  a:\n    infer: {system: 'it''s', prompt: ${{ inputs.t }}}\n",
    )
    .to_string();
    assert!(bare.contains("an expression must be quoted"), "{bare}");
}

/// An anchor written to share a value, and an alias whose anchor the file never defines, are
/// refused with the way the language shares a value: a `const:` entry. An unquoted value that
/// starts with `*` (markdown emphasis, a glob) is told to be quoted. A `&` or `*` inside a quoted
/// value is text and is kept as written.
#[test]
fn an_anchor_or_an_alias_is_refused_with_the_const_that_shares_a_value() {
    let teaching = "in a workflow, a value several tasks share is declared once under `const:` \
                    and read as `${{ const.<name> }}`";
    let quote = "a value that starts with `*` is read as an alias: quote it to keep it as text";
    let anchor = "nika: p\npermits:\n  tools: [\"nika:jq\"]\ntasks:\n  first:\n    invoke:\n      tool: \"nika:jq\"\n      args:\n        input: [3, 1, 2]\n        expression: &sorted \"sort\"\n";
    let alias = "nika: p\npermits:\n  tools: [\"nika:jq\"]\ntasks:\n  first:\n    invoke:\n      tool: \"nika:jq\"\n      args:\n        input: [3, 1, 2]\n        expression: *sorted\n";
    for (source, aliased) in [(anchor, false), (alias, true)] {
        let err = refusal(source);
        assert_eq!(span_line(source, &err), 10, "{source:?} → {err:?}");
        let message = err.to_string();
        assert!(message.contains(teaching), "{message}");
        assert!(
            message.contains("`&name`") && message.contains("`*name`"),
            "{message}"
        );
        assert_eq!(message.contains(quote), aliased, "{message}");
    }
    let emphasis =
        "nika: p\nmodel: mock/echo\ntasks:\n  a:\n    infer:\n      prompt: **Rules** be brief\n";
    let err = refusal(emphasis);
    assert_eq!(span_line(emphasis, &err), 6, "{err:?}");
    assert!(err.to_string().contains(quote), "{err}");

    let quoted =
        "nika: p\nmodel: mock/echo\ntasks:\n  a:\n    infer: {prompt: \"say &x and *y\"}\n";
    let wf = parse(quoted, FileId::new(0), ParseMode::Strict).expect("a quoted & or * is text");
    let prompt = wf.tasks.iter().find_map(|task| match &task.value.action {
        crate::raw::RawAction::Infer(infer) => Some(infer.prompt.value.clone()),
        _ => None,
    });
    assert_eq!(prompt.as_deref(), Some("say &x and *y"));
}

/// A scanner that ran out of input names the stream end; the frame names where the content
/// ended (the place the missing closer belongs), never a blank line past it, and the cause
/// says the file ended there.
#[test]
fn a_refusal_at_the_end_of_the_file_frames_the_last_content() {
    for source in [
        "nika: p\nmodel: mock/echo\ntasks:\n  a:\n    infer: {prompt: \"hi\"\n\n\n",
        "nika: p\nmodel: mock/echo\ntasks:\n  a:\n    infer: {prompt: \"hi\", max_tokens: 10",
    ] {
        let err = refusal(source);
        assert_eq!(span_line(source, &err), 5, "{source:?} → {err:?}");
        let start = err.span().map_or(usize::MAX, |span| {
            usize::try_from(span.start.0).unwrap_or(usize::MAX)
        });
        assert_eq!(start, source.trim_end().len(), "{source:?} → {err:?}");
        let message = err.to_string();
        assert!(
            message.contains("the file ends inside an open `{ … }`: close it with `}`"),
            "{message}"
        );
    }
}
