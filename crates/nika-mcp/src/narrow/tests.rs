// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The three sizes of the large answers: the list, one entry, everything.

use serde_json::{Value, json};

use super::{one_line, star};
use crate::tools::{catalog, execute};

/// Every local `#/$defs/<name>` reference under `node`, each by its name.
fn local_refs<'a>(node: &'a Value, out: &mut Vec<&'a str>) {
    match node {
        Value::Array(items) => items.iter().for_each(|item| local_refs(item, out)),
        Value::Object(fields) => {
            if let Some(name) = (fields.get("$ref").and_then(Value::as_str))
                .and_then(|target| target.strip_prefix("#/$defs/"))
            {
                out.push(name);
            }
            fields.values().for_each(|value| local_refs(value, out));
        }
        _ => {}
    }
}

fn ask(tool: &str, args: Value) -> String {
    execute(tool, &args).unwrap_or_else(|e| panic!("{tool} {args}: {e}"))
}

fn refused(tool: &str, args: Value) -> String {
    match execute(tool, &args) {
        Ok(out) => panic!("{tool} {args} answered: {out}"),
        Err(why) => why,
    }
}

fn parsed(tool: &str, args: Value) -> Value {
    serde_json::from_str(&ask(tool, args)).expect("JSON")
}

/// The four tools, with what a bare call answered before the list.
fn whole() -> [(&'static str, Value, String); 5] {
    let pretty = |v: &Value| serde_json::to_string_pretty(v).expect("JSON");
    let providers =
        nika_catalog::export::catalog_export().with_resolvable(&nika_providers::CANONICAL_IDS);
    [
        ("nika_tools", json!({}), pretty(&nika_builtin::tools_json())),
        (
            "nika_schema",
            json!({}),
            nika_pack::schema_json().to_owned(),
        ),
        ("nika_canon", json!({}), nika_pack::canon().to_owned()),
        (
            "nika_catalog",
            json!({}),
            serde_json::to_string_pretty(&providers).expect("JSON"),
        ),
        (
            "nika_catalog",
            json!({ "mcp": true }),
            serde_json::to_string(&nika_catalog::mcp_export::mcp_shelf_export()).expect("JSON"),
        ),
    ]
}

/// `full: true` is the old answer; the bare call is a list a
/// fifth of its size at most, says how to get one entry and the whole, and
/// parses as neither JSON nor the canon's YAML.
#[test]
fn a_bare_call_lists_and_full_answers_everything() {
    for (tool, args, before) in whole() {
        let mut all = args.clone();
        all["full"] = json!(true);
        assert_eq!(ask(tool, all), before, "{tool} {args}: full: true");
        let list = ask(tool, args.clone());
        assert!(
            list.len() * 5 <= before.len(),
            "{tool} {args}: {} of {} bytes",
            list.len(),
            before.len()
        );
        let head = list.lines().next().expect("a first line");
        assert!(head.contains("full: true"), "{tool} {args}: {head}");
        assert!(
            ["name: \"", "path: \"", "section: \"", "query: \""]
                .iter()
                .any(|arg| head.contains(arg)),
            "{tool} {args}: {head}"
        );
        assert!(serde_json::from_str::<Value>(&list).is_err(), "{tool}");
        assert!(
            !list
                .lines()
                .any(|line| line.split_once(": ").is_some_and(|(key, _)| {
                    key.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
                })),
            "{tool} {args}: a line reads as a YAML key"
        );
        for wrong in [json!("yes"), json!(1)] {
            let mut args = args.clone();
            args["full"] = wrong;
            assert!(refused(tool, args).contains("`full` must be a boolean"));
        }
    }
}

/// Each description says what a bare call and a narrow one return, and the
/// input schema declares the arguments.
#[test]
fn every_large_tool_teaches_its_narrow_call() {
    let served = catalog();
    for (tool, argument) in [
        ("nika_tools", "name"),
        ("nika_schema", "path"),
        ("nika_canon", "section"),
        ("nika_catalog", "query"),
    ] {
        let entry = served
            .as_array()
            .expect("tools")
            .iter()
            .find(|t| t["name"] == tool)
            .expect("served");
        let text = entry["description"].as_str().expect("described");
        for part in [
            "Call it ",
            "Without arguments: ",
            &format!("With `{argument}`: "),
        ] {
            assert!(text.contains(part), "{tool}: no « {part} » in {text}");
        }
        for name in [argument, "full"] {
            assert!(
                entry["inputSchema"]["properties"][name]["description"].is_string(),
                "{tool}.{name}"
            );
        }
    }
}

#[test]
fn tools_lists_every_builtin_and_answers_one_whole_contract() {
    let list = ask("nika_tools", json!({}));
    let all = nika_builtin::tools_json();
    let rows = all["tools"].as_array().expect("rows");
    assert_eq!(list.lines().skip(2).count(), rows.len());
    for row in rows {
        let name = row["name"].as_str().expect("name");
        assert!(
            list.lines().any(|l| l.starts_with(&format!("{name}("))),
            "{name}"
        );
    }
    let fetch = rows
        .iter()
        .find(|r| r["name"] == "nika:fetch")
        .expect("row");
    for name in ["nika:fetch", "fetch", " nika:fetch "] {
        let one = parsed("nika_tools", json!({ "name": name }));
        assert_eq!(one["tools_version"], 1);
        let [page] = one["tools"].as_array().expect("rows").as_slice() else {
            panic!("{name}: one builtin");
        };
        for (key, value) in fetch.as_object().expect("row") {
            assert_eq!(
                page[key], *value,
                "{name}: `{key}` as `full: true` gives it"
            );
        }
        assert!(page["calls"].to_string().contains("mode: links"), "{page}");
        assert!(page["example"].as_str().expect("text").contains("permits:"));
    }
    let images = parsed("nika_tools", json!({ "name": "nika:image_*" }));
    let names: Vec<&str> = images["tools"]
        .as_array()
        .expect("rows")
        .iter()
        .filter_map(|r| r["name"].as_str())
        .collect();
    let expected: Vec<&str> = rows
        .iter()
        .filter_map(|r| r["name"].as_str())
        .filter(|n| n.starts_with("nika:image_"))
        .collect();
    assert_eq!(names, expected);
    assert!(names.len() >= 3);
    let why = refused("nika_tools", json!({ "name": "nika:image" }));
    assert!(why.contains("no builtin is named `nika:image`"), "{why}");
    assert!(why.contains("image_fx"), "{why}");
    assert!(refused("nika_tools", json!({ "name": 3 })).contains("must be a string"));
}

/// A job in plain words finds its call first.
#[test]
fn a_need_in_plain_words_finds_its_call() {
    for (wanted, call) in [
        ("the links of a page", "mode: links"),
        ("new entries of an RSS feed", "mode: feed"),
        ("where does this link redirect", "redirects:"),
        ("read the headers of the response", "headers: true"),
        ("which pages of the site changed", "mode: sitemap"),
        ("convert a CSV to JSON", "nika:convert"),
        ("fingerprint to dedupe", "nika:hash"),
        ("wait 30 seconds", "nika:wait"),
        ("ask the person to choose", "nika:prompt"),
        ("group and sort rows", "nika:jq"),
        ("resize an image", "nika:image_fx"),
        ("what changed since the last run", "nika:json_diff"),
        ("draw a chart", "nika:chart"),
    ] {
        let answer = ask("nika_tools", json!({ "need": wanted }));
        let first = answer.lines().next().expect("a line");
        assert!(first.contains(call), "« {wanted} » answers {answer}");
        assert!(answer.len() < 1_200, "{} bytes", answer.len());
    }
    let none = ask("nika_tools", json!({ "need": "zzqx" }));
    assert!(none.contains("No builtin is listed"), "{none}");
}

#[test]
fn schema_answers_one_path_with_the_definitions_it_uses() {
    let root: Value = serde_json::from_str(nika_pack::schema_json()).expect("schema");
    let one = parsed("nika_schema", json!({ "path": "tasks.*.for_each" }));
    assert_eq!(one["path"], "tasks.*.for_each");
    assert_eq!(
        one["schema"],
        root["$defs"]["task"]["properties"]["for_each"]
    );
    assert!(one.get("$defs").is_none(), "it references nothing");
    // A task named by its id reads as any task.
    assert_eq!(
        parsed("nika_schema", json!({ "path": "tasks.pay.for_each" }))["schema"],
        one["schema"]
    );
    // A reference is followed, and what it uses comes with it.
    let infer = parsed("nika_schema", json!({ "path": "tasks.*.infer" }));
    assert_eq!(infer["schema"], root["$defs"]["infer"]);
    let defs = infer["$defs"].as_object().expect("defs");
    for name in ["promptText", "schemaContract"] {
        assert!(defs.contains_key(name), "{name} rides with infer: {defs:?}");
    }
    // The answer is closed (every reference it holds resolves inside it) and minimal (every
    // definition it carries is referenced), whatever the language adds to `infer` later.
    let mut refs = Vec::new();
    local_refs(&infer, &mut refs);
    for name in &refs {
        assert!(
            defs.contains_key(*name),
            "`{name}` is referenced but left out"
        );
    }
    for name in defs.keys() {
        assert!(
            refs.contains(&name.as_str()),
            "`{name}` is carried but never referenced"
        );
    }
    let classify = parsed("nika_schema", json!({ "path": "tasks.*.infer.classify" }));
    assert!(
        classify.to_string().contains("min_confidence"),
        "{classify}"
    );
    let net = parsed("nika_schema", json!({ "path": "permits.net" }));
    assert_eq!(
        net["schema"],
        root["properties"]["permits"]["properties"]["net"]
    );

    let why = refused("nika_schema", json!({ "path": "tasks.*.foreach" }));
    assert!(why.contains("no `foreach` under `tasks.*`"), "{why}");
    assert!(
        why.contains("for_each") && why.contains("on_error"),
        "{why}"
    );
    let why = refused("nika_schema", json!({ "path": "permit" }));
    assert!(
        why.contains("the top of a workflow") && why.contains("permits"),
        "{why}"
    );
}

/// Every path the list names is one the tool answers.
#[test]
fn every_listed_schema_path_answers() {
    let list = ask("nika_schema", json!({}));
    let paths: Vec<&str> = list
        .lines()
        .skip(2)
        .filter_map(|line| line.split([' ', '—']).next())
        .collect();
    assert!(paths.contains(&"tasks.*.on_error") && paths.contains(&"permits"));
    for path in paths {
        let one = parsed("nika_schema", json!({ "path": path }));
        assert!(one["schema"].is_object(), "{path}");
    }
}

#[test]
fn canon_answers_a_section_verbatim_or_a_family_of_codes() {
    let source = nika_pack::canon();
    let list = ask("nika_canon", json!({}));
    assert!(
        list.contains("\nverbs (4) — infer, exec, invoke, agent"),
        "{list}"
    );
    assert!(
        list.contains("\nextract_modes (10) — article, feed, jq,"),
        "{list}"
    );
    for line in list.lines().skip(2) {
        let name = line.split(' ').next().expect("a name");
        let body = ask("nika_canon", json!({ "section": name }));
        assert!(body.starts_with(&format!("{name}:")), "{name}: {body}");
        assert!(source.contains(&body), "{name} is verbatim");
        let end = body.lines().last().expect("a line");
        assert!(
            !end.starts_with('#'),
            "{name} ends on the next one's comment"
        );
    }
    let codes = ask("nika_canon", json!({ "section": "nika-infer" }));
    let expected = nika_pack::error_codes()
        .iter()
        .filter(|row| row.code.starts_with("NIKA-INFER-"))
        .count();
    assert!(expected >= 6);
    assert_eq!(codes.lines().count(), expected);
    assert!(
        codes.lines().all(|l| l.starts_with("NIKA-INFER-")),
        "{codes}"
    );
    let why = refused("nika_canon", json!({ "section": "extract" }));
    assert!(
        why.contains("no section `extract` (near it: extract_modes)"),
        "{why}"
    );
}

#[test]
fn catalog_lists_what_resolves_and_a_query_keeps_the_rows_it_names() {
    let list = ask("nika_catalog", json!({}));
    let (here, elsewhere) = list
        .split_once("\n\n")
        .expect("a blank line")
        .1
        .split_once("\n\n")
        .map_or((list.as_str(), ""), |(a, b)| (a, b));
    let export =
        nika_catalog::export::catalog_export().with_resolvable(&nika_providers::CANONICAL_IDS);
    for p in &export.providers {
        let row = here.lines().any(|l| l.starts_with(&format!("{} — ", p.id)));
        assert_eq!(row, p.resolves, "{}", p.id);
        assert!(p.resolves || elsewhere.contains(p.id), "{}", p.id);
    }
    assert!(
        here.lines()
            .any(|l| l.starts_with("typesafe — ") && l.contains("classify:")),
        "{here}"
    );

    let ids = |query: &str| -> Vec<String> {
        parsed("nika_catalog", json!({ "query": query }))["providers"]
            .as_array()
            .expect("providers")
            .iter()
            .filter_map(|p| p["id"].as_str().map(str::to_owned))
            .collect()
    };
    // An id or an alias names one provider, though others resell its models.
    assert_eq!(ids("anthropic"), ["anthropic"]);
    assert_eq!(ids("Claude"), ["anthropic"]);
    // A model keeps the providers that serve it, with that model alone.
    let jev = parsed("nika_catalog", json!({ "query": "jev-1.14" }));
    assert_eq!(jev["providers"][0]["id"], "typesafe");
    assert_eq!(
        jev["providers"][0]["models"]
            .as_array()
            .expect("models")
            .len(),
        1,
        "{jev}"
    );
    assert_eq!(
        jev["providers"][0]["models"][0]["interface"], "decision",
        "a decision model says how it answers"
    );
    assert_eq!(ids("no-such-thing-zz"), [""; 0]);
}

#[test]
fn a_line_is_one_sentence_cut_at_a_word() {
    assert_eq!(
        one_line("Read a file.\n  Then more.", 80),
        "Read a file. Then more"
    );
    assert_eq!(
        one_line("Read one file of text. Then more.", 80),
        "Read one file of text"
    );
    assert_eq!(one_line("alpha beta gamma delta", 12), "alpha beta…");
}

#[test]
fn a_star_stands_for_any_run_of_characters() {
    for (pattern, name, hit) in [
        ("fetch", "fetch", true),
        ("fetch", "fetched", false),
        ("image_*", "image_fx", true),
        ("*_diff", "json_diff", true),
        ("json_*_patch", "json_merge_patch", true),
        ("json_*_patch", "json_patch", false),
        ("*", "jq", true),
        ("a*a", "a", false),
    ] {
        assert_eq!(star(pattern, name), hit, "{pattern} {name}");
    }
}

const SKILL: &str = include_str!("../../../../.agents/plugins/nika/skills/nika-authoring/SKILL.md");

/// The main skill prints the need table, row for row. The builtins it has no
/// row for are named under it.
#[test]
fn the_skill_prints_the_need_table_of_the_binary() {
    let (_, rest) = SKILL.split_once("<!-- needs:").expect("the table opens");
    let (block, _) = rest.split_once("<!-- /needs -->").expect("and closes");
    let printed: Vec<&str> = block
        .lines()
        .filter(|l| l.starts_with('|'))
        .skip(2)
        .collect();
    let (_, named) = rest.split_once("Also `").expect("the other builtins");
    let named = named.split("\n\n").next().expect("one paragraph");
    let rows: Vec<String> = nika_builtin::needs_json()
        .iter()
        .filter(|row| {
            let tool = row["tool"].as_str().expect("a tool");
            let bare = tool.trim_start_matches("nika:");
            !named.contains(&format!("{bare}`"))
        })
        .map(|row| {
            let part = |key: &str| row[key].as_str().expect("text").replace('|', "\\|");
            let tool = part("tool");
            let bare = tool.trim_start_matches("nika:");
            format!(
                "| {} | `{bare}` {} | {} |",
                part("for"),
                part("with"),
                part("gives")
            )
        })
        .collect();
    assert_eq!(printed, rows, "print it again:\n{}", rows.join("\n"));
}

/// The example the skill opens on is the shape most agents copy: it checks
/// clean, and it runs tasks in parallel.
#[test]
fn the_example_the_skill_opens_on_checks_clean_and_is_parallel() {
    let example = SKILL
        .split_once("```yaml\n")
        .and_then(|(_, rest)| rest.split_once("\n```"))
        .map(|(example, _)| example)
        .expect("an example");
    let verdict = ask("nika_check", json!({ "workflow": example }));
    assert!(verdict.starts_with("✔ clean"), "{verdict}");
    let graph: Value =
        serde_json::from_str(&ask("nika_inspect", json!({ "workflow": example }))).expect("graph");
    let list = |key: &str| graph[key].as_array().cloned().unwrap_or_default();
    let edges = list("edges");
    let first = list("nodes")
        .iter()
        .filter(|node| edges.iter().all(|edge| edge["to"] != node["id"]))
        .count();
    assert!(first >= 2, "{graph}");
}
