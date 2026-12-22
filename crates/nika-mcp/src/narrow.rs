// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The four large answers of the oracle (`nika_tools` · `nika_schema` ·
//! `nika_canon` · `nika_catalog`), in three sizes: a list with one line per
//! entry when nothing is asked, the entry an argument names, and the whole
//! document under `full: true`, what a bare call answered before the list.
//!
//! The list is plain text on purpose. A program that still parses a bare
//! answer as JSON or YAML stops on it; a list in the same envelope would
//! have read as a complete catalog with fewer fields.

use std::fmt::Write as _;

use serde_json::{Map, Value, json};

/// The longest description a list line carries, in characters.
const LINE: usize = 110;

/// `full: true` asks for the whole document.
fn full(args: &Value) -> Result<bool, String> {
    match args.get("full") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(full)) => Ok(*full),
        Some(other) => Err(format!("`full` must be a boolean, got {other}")),
    }
}

/// A string argument, trimmed; an empty one counts as absent.
fn text<'a>(args: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.trim()).filter(|v| !v.is_empty())),
        Some(other) => Err(format!("`{key}` must be a string, got {other}")),
    }
}

/// The first sentence of `text` on one line, cut at a word past `max`
/// characters.
fn one_line(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let sentence = flat
        .match_indices(". ")
        .map(|(at, _)| &flat[..at])
        .find(|head| head.chars().count() >= 16 && !head.ends_with("e.g") && !head.ends_with("i.e"))
        .unwrap_or_else(|| flat.trim_end_matches('.'));
    if sentence.chars().count() <= max {
        return sentence.to_owned();
    }
    let cut: String = sentence.chars().take(max).collect();
    let kept = cut.rsplit_once(' ').map_or(cut.as_str(), |(head, _)| head);
    format!("{}…", kept.trim_end_matches([' ', '·', ',', '(']))
}

fn strings(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

/// The closest known names to a missed one: those that share the most with
/// its words, and none when nothing is shared.
fn near<'a>(missed: &str, known: impl Iterator<Item = &'a str>) -> String {
    let words = |text: &str| -> Vec<String> {
        text.to_ascii_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|w| {
                w.len() > 2 && *w != "nika" && w.contains(|c: char| c.is_ascii_alphabetic())
            })
            .map(str::to_owned)
            .collect()
    };
    let asked = words(missed);
    let mut best = 0;
    let mut close: Vec<&str> = Vec::new();
    for name in known {
        let own = words(name);
        let common: usize = (asked.iter())
            .map(|word| own.iter().map(|other| shared(word, other)).max())
            .map(Option::unwrap_or_default)
            .sum();
        if common > best {
            best = common;
            close.clear();
        }
        if common > 0 && common == best {
            close.push(name);
        }
    }
    close.truncate(6);
    if close.is_empty() {
        String::new()
    } else {
        format!(" (near it: {})", close.join(" · "))
    }
}

/// How much two words share. The same word, a version aside (`llama3`,
/// `gpt4o`) or a slip of the keyboard away, counts twice its letters; a word
/// that begins with the other counts the shorter one.
fn shared(asked: &str, known: &str) -> usize {
    let slip = || asked.len() > 4 && nika_types::suggest::did_you_mean(asked, [known]).is_some();
    let shorter = asked.len().min(known.len());
    if stem(asked) == stem(known) || slip() {
        2 * asked.len()
    } else if shorter > 3 && (asked.starts_with(known) || known.starts_with(asked)) {
        shorter
    } else {
        0
    }
}

/// The letters a word opens with, or the word when it opens with none.
fn stem(word: &str) -> &str {
    match word.find(|c: char| !c.is_ascii_alphabetic()) {
        Some(0) | None => word,
        Some(end) => &word[..end],
    }
}

// ── nika_tools ───────────────────────────────────────────────────────

/// `nika_tools`: the builtins one line each, the calls that answer a `need`,
/// the contracts `name` selects, or every contract (the payload
/// `nika catalog --tools --json` emits).
pub(crate) fn tools(args: &Value) -> Result<String, String> {
    if let Some(wanted) = text(args, "need")? {
        return Ok(for_need(wanted));
    }
    let all = nika_builtin::tools_json();
    let rows: Vec<&Value> = all["tools"].as_array().into_iter().flatten().collect();
    if let Some(wanted) = text(args, "name")? {
        let bare = wanted
            .strip_prefix(nika_builtin::NAMESPACE)
            .unwrap_or(wanted);
        let found: Vec<Value> = rows
            .iter()
            .map(|row| bare_name(row))
            .filter(|name| star(bare, name))
            .filter_map(nika_builtin::card)
            .collect();
        if found.is_empty() {
            return Err(format!(
                "no builtin is named `{wanted}`{} · nika_tools without arguments lists them all",
                near(bare, rows.iter().map(|row| bare_name(row)))
            ));
        }
        return Ok(json!({ "tools_version": all["tools_version"], "tools": found }).to_string());
    }
    if full(args)? {
        return serde_json::to_string_pretty(&all)
            .map_err(|e| format!("tools projection failed: {e}"));
    }
    let mut out = format!(
        "{} builtins, one line each. The arguments, output and rules of one: name: \"nika:fetch\" \
         (or \"nika:image_*\"). The call for a job: need: \"the links of a page\". Every contract \
         at once: full: true.\n",
        rows.len()
    );
    for row in rows {
        let _ = write!(
            out,
            "\nnika:{}({}) — {}",
            bare_name(row),
            strings(&row["required"]).join(", "),
            one_line(row["description"].as_str().unwrap_or_default(), LINE)
        );
    }
    Ok(out)
}

/// How many calls a `need` answers.
const CALLS: usize = 5;

/// The words a need and a row are compared on: lower case, without the
/// words every sentence has, a plural read as its singular.
fn terms(text: &str) -> String {
    const EMPTY: &[&str] = &[
        "a", "an", "and", "at", "by", "can", "do", "does", "for", "from", "have", "how", "i", "in",
        "into", "is", "it", "its", "me", "my", "need", "of", "on", "one", "or", "some", "that",
        "the", "them", "this", "to", "want", "with",
    ];
    text.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty() && !EMPTY.contains(word))
        .map(|word| match word.strip_suffix("ies") {
            Some(stem) if stem.len() > 2 => format!("{stem}y"),
            _ if word.len() > 3 && !word.ends_with("ss") => word.trim_end_matches('s').to_owned(),
            _ => word.to_owned(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The calls that fit a need said in plain words, the closest first. The
/// job a row answers counts twice, beside the arguments and the value.
fn for_need(wanted: &str) -> String {
    let rows = nika_builtin::needs_json();
    let part = |row: &Value, key: &str| row[key].as_str().unwrap_or_default().to_owned();
    let mut index = nika_bm25::BmIndex::new(nika_bm25::BmParams::plus());
    for (id, row) in (0_u32..).zip(&rows) {
        let job = part(row, "for");
        let rest = ["also", "tool", "with", "gives"].map(|key| part(row, key));
        index.add_document(id, &terms(&format!("{job} {job} {}", rest.join(" "))));
    }
    index.finalize();
    let found: Vec<String> = index
        .top_k(&terms(wanted), CALLS)
        .into_iter()
        .filter(|(_, score)| *score > 0.0)
        .filter_map(|(id, _)| rows.get(usize::try_from(id).ok()?))
        .map(|row| {
            format!(
                "{} — {} · {} · gives {}",
                part(row, "tool"),
                part(row, "for"),
                part(row, "with"),
                part(row, "gives")
            )
        })
        .collect();
    if found.is_empty() {
        return format!(
            "No builtin is listed for « {wanted} ». nika_tools without arguments lists them all; \
             an MCP server may reach the service: nika_catalog with mcp: true and a query."
        );
    }
    format!(
        "{}\n\nThe whole page of one: name: \"nika:…\".",
        found.join("\n")
    )
}

fn bare_name(row: &Value) -> &str {
    let name = row["name"].as_str().unwrap_or_default();
    name.strip_prefix(nika_builtin::NAMESPACE).unwrap_or(name)
}

/// Whether `text` is `pattern`, where `*` stands for any run of characters.
fn star(pattern: &str, text: &str) -> bool {
    let Some((head, mut rest)) = pattern.split_once('*') else {
        return pattern == text;
    };
    let Some(mut text) = text.strip_prefix(head) else {
        return false;
    };
    while let Some((part, after)) = rest.split_once('*') {
        let Some(at) = text.find(part) else {
            return false;
        };
        text = &text[at + part.len()..];
        rest = after;
    }
    text.ends_with(rest)
}

// ── nika_schema ──────────────────────────────────────────────────────

/// `nika_schema`: the fields one line each, the subtree `path` names with
/// the definitions it uses, or the whole JSON Schema.
pub(crate) fn schema(args: &Value) -> Result<String, String> {
    let source = nika_pack::schema_json();
    let path = text(args, "path")?;
    if path.is_none() && full(args)? {
        return Ok(source.to_owned());
    }
    let root: Value = serde_json::from_str(source)
        .map_err(|e| format!("the embedded schema does not parse: {e}"))?;
    match path {
        Some(path) => subtree(&root, path),
        None => Ok(schema_list(&root)),
    }
}

fn schema_list(root: &Value) -> String {
    let mut out = "The workflow's fields, one line each. One field with the definitions it uses: \
                   path: \"tasks.*.for_each\" (`*` is any task). The whole JSON Schema: \
                   full: true.\n"
        .to_owned();
    let line = |out: &mut String, path: &str, node: &Value| {
        let node = resolve(root, node);
        let says = node["description"].as_str().unwrap_or_default();
        let fields: Vec<&str> = node["properties"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(key, _)| key.as_str())
            .collect();
        let _ = write!(out, "\n{path}");
        if !says.is_empty() {
            let _ = write!(out, " — {}", one_line(says, LINE));
        }
        if !fields.is_empty() {
            let _ = write!(out, " [{}]", fields.join(" · "));
        }
    };
    for (key, node) in root["properties"].as_object().into_iter().flatten() {
        line(&mut out, key, node);
    }
    for (key, node) in root["$defs"]["task"]["properties"]
        .as_object()
        .into_iter()
        .flatten()
    {
        line(&mut out, &format!("tasks.*.{key}"), node);
    }
    out
}

/// The subtree at a dotted `path`. A name steps into a property, or into
/// the entry of a map (`tasks.fetch`); `*` is any entry, or an item of a
/// list. Every alternative of a `oneOf` is searched.
fn subtree(root: &Value, path: &str) -> Result<String, String> {
    let mut nodes = vec![root];
    let mut walked: Vec<&str> = Vec::new();
    for step in path.split('.').map(str::trim).filter(|s| !s.is_empty()) {
        let next = children(root, &nodes, step);
        if next.is_empty() {
            let here = if walked.is_empty() {
                "the top of a workflow".to_owned()
            } else {
                format!("`{}`", walked.join("."))
            };
            let fields = field_names(root, &nodes);
            let known = if fields.is_empty() {
                "it has no named field".to_owned()
            } else {
                format!("its fields: {}", fields.join(" · "))
            };
            return Err(format!(
                "no `{step}` under {here} — {known} · nika_schema without arguments lists the paths"
            ));
        }
        walked.push(step);
        nodes = next;
    }
    let shown: Vec<&Value> = nodes.iter().map(|node| resolve(root, node)).collect();
    let mut answer = Map::new();
    answer.insert("path".to_owned(), json!(walked.join(".")));
    match shown.as_slice() {
        [one] => answer.insert("schema".to_owned(), (*one).clone()),
        many => answer.insert("any_of".to_owned(), json!(many)),
    };
    let used = definitions(root, &shown);
    if !used.is_empty() {
        answer.insert("$defs".to_owned(), Value::Object(used));
    }
    Ok(Value::Object(answer).to_string())
}

/// What a lone local `$ref` points at; any other node is itself.
fn resolve<'a>(root: &'a Value, node: &'a Value) -> &'a Value {
    node["$ref"]
        .as_str()
        .and_then(|target| target.strip_prefix('#'))
        .and_then(|pointer| root.pointer(pointer))
        .unwrap_or(node)
}

/// A node and every alternative it offers, references followed.
fn alternatives<'a>(root: &'a Value, node: &'a Value, out: &mut Vec<&'a Value>) {
    let node = resolve(root, node);
    if out.iter().any(|seen| std::ptr::eq(*seen, node)) {
        return;
    }
    out.push(node);
    for key in ["oneOf", "anyOf", "allOf"] {
        for branch in node[key].as_array().into_iter().flatten() {
            alternatives(root, branch, out);
        }
    }
    for key in ["then", "else"] {
        if node[key].is_object() {
            alternatives(root, &node[key], out);
        }
    }
}

fn expand<'a>(root: &'a Value, nodes: &[&'a Value]) -> Vec<&'a Value> {
    let mut out = Vec::new();
    for node in nodes {
        alternatives(root, node, &mut out);
    }
    out
}

fn children<'a>(root: &'a Value, nodes: &[&'a Value], step: &str) -> Vec<&'a Value> {
    let open = expand(root, nodes);
    let mut found: Vec<&Value> = open
        .iter()
        .filter_map(|node| {
            node["properties"].get(step).or_else(|| {
                (step == "$defs" || std::ptr::eq(*node, &raw const root["$defs"]))
                    .then(|| node.get(step))
                    .flatten()
            })
        })
        .collect();
    if found.is_empty() {
        let entries = |node: &&'a Value| {
            let patterns = node["patternProperties"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(_, value)| value);
            let rest = [node.get("additionalProperties"), node.get("items")];
            patterns
                .chain(rest.into_iter().flatten().filter(|v| v.is_object()))
                .collect::<Vec<_>>()
        };
        found = open.iter().flat_map(entries).collect();
    }
    let mut unique: Vec<&Value> = Vec::new();
    for node in found {
        if !unique.contains(&node) {
            unique.push(node);
        }
    }
    unique
}

fn field_names<'a>(root: &'a Value, nodes: &[&'a Value]) -> Vec<&'a str> {
    let mut names: Vec<&str> = Vec::new();
    for node in expand(root, nodes) {
        for (key, _) in node["properties"].as_object().into_iter().flatten() {
            if !names.contains(&key.as_str()) {
                names.push(key);
            }
        }
    }
    names
}

/// The definitions `nodes` reach, references of references included.
fn definitions(root: &Value, nodes: &[&Value]) -> Map<String, Value> {
    let mut used = Map::new();
    let mut open: Vec<&Value> = nodes.to_vec();
    while let Some(node) = open.pop() {
        match node {
            Value::Array(items) => open.extend(items),
            Value::Object(fields) => {
                open.extend(fields.values());
                let name = fields
                    .get("$ref")
                    .and_then(Value::as_str)
                    .and_then(|target| target.strip_prefix("#/$defs/"));
                if let Some(name) = name
                    && !used.contains_key(name)
                    && let Some(definition) = root["$defs"].get(name)
                {
                    used.insert(name.to_owned(), definition.clone());
                    open.push(definition);
                }
            }
            _ => {}
        }
    }
    used
}

// ── nika_canon ───────────────────────────────────────────────────────

/// `nika_canon`: the sections one line each, the section named (or the
/// error codes of one family), or the whole `canon.yaml`.
pub(crate) fn canon(args: &Value) -> Result<String, String> {
    let source = nika_pack::canon();
    let sections = canon_sections(source);
    if let Some(wanted) = text(args, "section")? {
        if let Some((_, body)) = sections.iter().find(|(name, _)| *name == wanted) {
            return Ok((*body).to_owned());
        }
        let family = wanted.to_ascii_uppercase();
        let rows: Vec<String> = nika_pack::error_codes()
            .iter()
            .filter(|row| {
                row.code
                    .strip_prefix(family.as_str())
                    .is_some_and(|rest| rest.starts_with('-') || rest.is_empty())
            })
            .map(|row| format!("{} · {} · {}", row.code, row.category, row.failure))
            .collect();
        if !rows.is_empty() {
            return Ok(rows.join("\n"));
        }
        return Err(format!(
            "no section `{wanted}`{} · nika_canon without arguments lists them",
            near(wanted, sections.iter().map(|(name, _)| *name))
        ));
    }
    if full(args)? {
        return Ok(source.to_owned());
    }
    let mut out = "The spec canon, one line per section. One section verbatim: section: \
                   \"extract_modes\". The codes of one family: section: \"NIKA-VAR\" (one code: \
                   nika_explain). The whole canon.yaml: full: true.\n"
        .to_owned();
    for (name, body) in sections {
        let entries = canon_entries(body);
        let shown = one_line(&entries.join(", "), 330);
        let _ = write!(out, "\n{name} ({}) — {shown}", entries.len());
    }
    Ok(out)
}

/// The top-level sections of the canon: name and verbatim text, without the
/// comments that introduce the next one.
fn canon_sections(source: &str) -> Vec<(&str, &str)> {
    let mut starts: Vec<(usize, &str)> = Vec::new();
    let mut at = 0;
    for line in source.split_inclusive('\n') {
        let key = line.split_once(':').map(|(key, _)| key).filter(|key| {
            !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        });
        starts.extend(key.map(|key| (at, key)));
        at += line.len();
    }
    let ends = starts
        .iter()
        .skip(1)
        .map(|(at, _)| *at)
        .chain([source.len()]);
    starts
        .iter()
        .zip(ends)
        .map(|((start, key), end)| {
            let mut body = &source[*start..end];
            while let Some((head, last)) = body.trim_end().rsplit_once('\n')
                && last.starts_with('#')
            {
                body = head;
            }
            (*key, body.trim_end())
        })
        .collect()
}

/// What a section holds, by name: its items, or its own keys.
fn canon_entries(body: &str) -> Vec<&str> {
    let mut items: Vec<&str> = Vec::new();
    for line in body.lines().map(str::trim) {
        if let Some(item) = line.strip_prefix("- ") {
            let named = ["{ name:", "{ code:", "{ order:"]
                .iter()
                .find_map(|key| item.strip_prefix(key));
            let name = match named {
                Some(rest) if item.starts_with("{ order:") => rest
                    .split_once("name:")
                    .map_or(rest, |(_, name)| name)
                    .split(',')
                    .next(),
                Some(rest) => rest.split(',').next(),
                None => Some(item),
            };
            items.extend(name.map(|n| n.trim_matches([' ', '"'])));
        } else if let Some(list) = line.strip_prefix("items: [") {
            items.extend(
                list.trim_end_matches(']')
                    .split(',')
                    .map(|n| n.trim_matches([' ', '"'])),
            );
        }
    }
    if items.is_empty() {
        items = body
            .lines()
            .filter(|line| line.starts_with("  ") && !line.starts_with("   "))
            .filter_map(|line| line.trim().split_once(':').map(|(key, _)| key))
            .filter(|key| !key.starts_with('#'))
            .collect();
    }
    if items.is_empty() {
        items.extend(body.split_once(':').map(|(_, value)| value.trim()));
    }
    items.retain(|item| !item.is_empty());
    items
}

// ── nika_catalog ─────────────────────────────────────────────────────

/// `nika_catalog`: the providers one line each, the rows `query` keeps, or
/// the whole catalog (the payload `nika catalog --json` emits, with the
/// resolvability fact ON every row, #1184). With `mcp: true`, the same three
/// sizes of the MCP server shelf (`nika catalog --mcp --json`).
///
/// This tool's whole purpose is to stop an agent guessing model ids, so
/// it is the surface where an unmarked unreachable vendor costs the
/// most: the reader is a machine that acts, not a human who shrugs. The
/// chain over `CANONICAL_IDS` is what makes `resolves` true anywhere:
/// drop it and every row reads `false`.
pub(crate) fn catalog(args: &Value) -> Result<String, String> {
    let query = text(args, "query")?;
    let full = full(args)?;
    match args.get("mcp") {
        None | Some(Value::Bool(false) | Value::Null) => providers(query, full),
        Some(Value::Bool(true)) => shelf(query, full),
        Some(other) => Err(format!("`mcp` must be a boolean, got {other}")),
    }
}

fn providers(query: Option<&str>, full: bool) -> Result<String, String> {
    let failed = |e: serde_json::Error| format!("catalog projection failed: {e}");
    let mut export =
        nika_catalog::export::catalog_export().with_resolvable(&nika_providers::CANONICAL_IDS);
    if let Some(asked) = query {
        let query = asked.to_ascii_lowercase();
        let query = query.as_str();
        let is_named =
            |p: &nika_catalog::export::ProviderExport| p.id == query || p.aliases.contains(&query);
        if export.providers.iter().any(is_named) {
            export.providers.retain(is_named);
        } else {
            export.providers.retain_mut(|p| keeps_provider(p, query));
        }
        if export.providers.is_empty() {
            return Err(no_provider(asked));
        }
        return serde_json::to_string(&export).map_err(failed);
    }
    if full {
        return serde_json::to_string_pretty(&export).map_err(failed);
    }
    let (here, elsewhere): (Vec<_>, Vec<_>) = export.providers.iter().partition(|p| p.resolves);
    let mut out = format!(
        "{} providers this binary can call, one line each: the key variable, the default and the \
         cheap model, how many models. The models of one, with context windows and capabilities: \
         query: \"anthropic\" (a model, a tag or any text works too: query: \"vision\"). The MCP \
         server shelf: mcp: true. Every row: full: true.\n",
        here.len()
    );
    for p in here {
        let key = if p.requires_key {
            p.env_var
        } else if p.local {
            "local, no key"
        } else {
            "no key"
        };
        let cheap = if p.cheap_model == p.default_model {
            String::new()
        } else {
            format!(" · cheap {}/{}", p.id, p.cheap_model)
        };
        let decides = p.models.iter().any(|m| {
            nika_catalog::model_interface(&m.paste_id)
                != nika_catalog::types::ModelInterface::Generative
        });
        let _ = write!(
            out,
            "\n{} — {key} · default {}/{}{cheap} · {} model(s){}",
            p.id,
            p.id,
            p.default_model,
            p.models.len(),
            if decides {
                " · a decision model (infer: with classify:)"
            } else {
                ""
            }
        );
    }
    let names: Vec<&str> = elsewhere.iter().map(|p| p.id).collect();
    let _ = write!(
        out,
        "\n\nKnown, with no adapter here (resolves: false, `nika check` refuses their models): {}",
        names.join(" · ")
    );
    Ok(out)
}

/// A query no row holds, answered as the sibling tools answer a miss: the
/// query, the closest ids this binary can call, and how to list them. An empty
/// list read as "this binary has no such model" (#2523). A service (`notion`)
/// is no provider: the answer points to the MCP servers, and says so when
/// their shelf holds it.
fn no_provider(asked: &str) -> String {
    const LISTED: &str = "nika_catalog without arguments lists the providers";
    let service = asked.to_ascii_lowercase();
    let shelf = nika_catalog::mcp_export::mcp_shelf_export();
    if shelf.mcp_servers.iter().any(|s| shelf_match(s, &service)) {
        return format!(
            "no provider, model or tag matches `{asked}` · an MCP server does: the same query \
             with mcp: true · {LISTED}"
        );
    }
    let export =
        nika_catalog::export::catalog_export().with_resolvable(&nika_providers::CANONICAL_IDS);
    let here = || export.providers.iter().filter(|p| p.resolves);
    let models = here().flat_map(|p| p.models.iter().map(|m| m.paste_id.as_str()));
    format!(
        "no provider, model or tag matches `{asked}`{} · {LISTED}, with mcp: true the MCP servers",
        near(asked, here().map(|p| p.id).chain(models))
    )
}

/// Keep a provider whose own text holds `query`, with every model; or one
/// with models that hold it, with those alone.
fn keeps_provider(p: &mut nika_catalog::export::ProviderExport, query: &str) -> bool {
    let holds = |text: &str| text.to_ascii_lowercase().contains(query);
    if [p.id, p.name, p.description].into_iter().any(holds)
        || p.aliases.iter().chain(&p.tags).any(|text| holds(text))
    {
        return true;
    }
    p.models.retain(|m| holds(m.id) || holds(&m.paste_id));
    !p.models.is_empty()
}

fn shelf(query: Option<&str>, full: bool) -> Result<String, String> {
    let mut shelf = nika_catalog::mcp_export::mcp_shelf_export();
    if let Some(asked) = query {
        let ids: Vec<&str> = shelf.mcp_servers.iter().map(|s| s.id).collect();
        let query = asked.to_ascii_lowercase();
        shelf.mcp_servers.retain(|s| shelf_match(s, &query));
        if shelf.mcp_servers.is_empty() {
            return Err(format!(
                "no MCP server matches `{asked}`{} · nika_catalog with mcp: true and no query \
                 lists them",
                near(asked, ids.into_iter())
            ));
        }
    }
    if full || query.is_some() {
        return serde_json::to_string(&shelf)
            .map_err(|e| format!("MCP shelf projection failed: {e}"));
    }
    let mut out = format!(
        "{} MCP servers, one line each, the tool hubs marked. The packages, remotes, key \
         variables and status of some: query: \"github\" (an id, a category or a tag). Every \
         row: full: true.\n",
        shelf.mcp_servers.len()
    );
    for s in &shelf.mcp_servers {
        let hub = if s.tags.contains(&"tool-hub") {
            " · tool-hub"
        } else {
            ""
        };
        let status = if s.status == "current" {
            String::new()
        } else {
            format!(" · {}", s.status)
        };
        let _ = write!(
            out,
            "\n{} — {} · {}{hub}{status}",
            s.id, s.title, s.category
        );
    }
    Ok(out)
}

/// Whether one shelf server answers a lowercase `query`: a substring of its
/// id, an alias, its title, its category or a tag, ignoring ASCII case.
fn shelf_match(s: &nika_catalog::mcp_export::McpServerExport, query: &str) -> bool {
    std::iter::once(s.id)
        .chain(s.aliases.iter().copied())
        .chain([s.title, s.category])
        .chain(s.tags.iter().copied())
        .any(|text| text.to_ascii_lowercase().contains(query))
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic, clippy::needless_pass_by_value)]
mod tests;
