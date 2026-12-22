// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Every field an event is written with is known to the evidence pack: it holds
//! content of the run (`fields::content`, redacted) or it is structure
//! (`fields::is_structure`, kept as it is). The names are read from the source of
//! the crates that write events and from the recorded journals of the repository,
//! so a field added to an event fails here until one of the two lists names it. The
//! pack itself waits for no list: it redacts a name neither knows.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use nika_runtime::resume::fields;
use serde_json::Value;

/// The crates whose code builds the fields of an event.
const WRITERS: [&str; 7] = [
    "nika-cli-host",
    "nika-dap",
    "nika-event",
    "nika-providers",
    "nika-runtime",
    "nika-runtime-laws",
    "nika-service-execution",
];

/// The files under `dir` whose name ends with `suffix`.
fn files_under(dir: &Path, suffix: &str, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            files_under(&path, suffix, found);
        } else if path.to_string_lossy().ends_with(suffix) {
            found.push(path);
        }
    }
}

/// The shipped code of `source`: no line comment, and nothing from its first test module on.
fn shipped(source: &str) -> String {
    let lines: Vec<&str> = source
        .lines()
        .map(|line| line.split_once("//").map_or(line, |(code, _)| code))
        .collect();
    let tests = (0..lines.len()).find(|&at| {
        let module = (lines[at + 1..].iter())
            .find(|line| !line.trim().is_empty() && !line.trim_start().starts_with("#["));
        lines[at].starts_with("#[cfg(test)]")
            && module.is_some_and(|line| line.contains("mod ") && line.contains('{'))
    });
    lines[..tests.unwrap_or(lines.len())].join("\n")
}

/// The word quoted at the start of `text`, when it is spelled like a field's name.
fn quoted(text: &str) -> Option<&str> {
    let (word, _) = text.trim_start().strip_prefix('"')?.split_once('"')?;
    let spelled = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
    (word.starts_with(|c: char| c.is_ascii_lowercase()) && word.chars().all(spelled))
        .then_some(word)
}

/// The field names `code` builds an event with: the head of a tuple or of a
/// `KeyValue::new(..)` call, quoted or a constant of `consts`; the field a tuple names after
/// its `EventKind`; the names a `for` walks.
fn written(code: &str, consts: &BTreeMap<String, String>) -> BTreeSet<String> {
    let field_of = |text: &str| -> Option<String> {
        if let Some(word) = quoted(text) {
            return Some(word.to_owned());
        }
        let head = text.split_once(',')?.0.trim();
        consts.get(head.rsplit("::").next()?).cloned()
    };
    let mut names = BTreeSet::new();
    for (at, _) in code.match_indices('(') {
        let (before, after) = (&code[..at], &code[at + 1..]);
        let called = before.ends_with(|c: char| c.is_alphanumeric() || "_!>".contains(c));
        let builds = before.ends_with("KeyValue::new") || before.ends_with("kv");
        if called && !builds {
            continue;
        }
        let kind = after.trim_start().starts_with("EventKind::");
        let head = match after.split_once(',') {
            Some((_, rest)) if kind => rest,
            _ => after,
        };
        // A quoted head is a field's only where a value follows it.
        let follows = quoted(head).is_none_or(|word| {
            let rest = head.trim_start()[word.len() + 2..].trim_start();
            rest.starts_with(',')
        });
        if follows && let Some(name) = field_of(head) {
            names.insert(name);
        }
    }
    for (at, _) in code.match_indices(" in [") {
        let walked = code[at + 5..].split(']').next().unwrap_or_default();
        names.extend(walked.split(',').filter_map(quoted).map(str::to_owned));
    }
    names
}

/// The `const NAME: &str = "value"` of `code`.
fn constants(code: &str, consts: &mut BTreeMap<String, String>) {
    for (at, _) in code.match_indices("const ") {
        let Some((name, rest)) = code[at + 6..].split_once(':') else {
            continue;
        };
        if let Some((kind, value)) = rest.split_once('=')
            && matches!(kind.trim(), "&str" | "&'static str")
            && let Some(word) = quoted(value)
        {
            consts.insert(name.trim().to_owned(), word.to_owned());
        }
    }
}

/// Every field name written by the crates of [`WRITERS`], with one file that writes it.
fn fields_of_the_source(crates: &Path) -> BTreeMap<String, String> {
    let mut code = Vec::new();
    let mut consts = BTreeMap::new();
    for writer in WRITERS {
        let mut files = Vec::new();
        files_under(&crates.join(writer).join("src"), ".rs", &mut files);
        for file in files {
            let name = file.to_string_lossy().into_owned();
            // A span's attributes (`otel.rs`) are no event's fields.
            let skipped = ["/tests/", "tests.rs", "/otel.rs"];
            if skipped.iter().any(|part| name.contains(part)) {
                continue;
            }
            let text = shipped(&std::fs::read_to_string(&file).unwrap_or_default());
            constants(&text, &mut consts);
            code.push((name, text));
        }
    }
    let builds = ["FieldValue", "KeyValue", "resource::Value", "EventKind::"];
    let mut found = BTreeMap::new();
    for (name, text) in code {
        if builds.iter().any(|word| text.contains(word)) {
            for field in written(&text, &consts) {
                found.entry(field).or_insert_with(|| name.clone());
            }
        }
    }
    found
}

/// Every field name of the journals recorded in the repository, with one that holds it.
fn fields_of_the_journals(crates: &Path) -> BTreeMap<String, String> {
    let mut journals = Vec::new();
    files_under(crates, ".ndjson", &mut journals);
    let mut found = BTreeMap::new();
    for journal in journals {
        let name = journal.to_string_lossy().into_owned();
        let text = std::fs::read_to_string(&journal).unwrap_or_default();
        for line in text.lines() {
            let line: Value = serde_json::from_str(line).unwrap_or_default();
            for field in line["fields"].as_array().into_iter().flatten() {
                if let Some(key) = field["key"].as_str() {
                    found.entry(key.to_owned()).or_insert_with(|| name.clone());
                }
            }
        }
    }
    found
}

#[test]
fn every_event_field_is_redacted_or_known_as_structure() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let source = fields_of_the_source(&crates);
    // The scan reads what it says it reads: a head, a constant, a kind's field, a walk.
    for seen in ["task", "tasks_total", "harness_image", "values", "manifest"] {
        assert!(source.contains_key(seen), "the scan lost `{seen}`");
    }
    let journals = fields_of_the_journals(&crates);
    assert!(
        journals.contains_key("answer"),
        "a recorded journal is read"
    );

    let content = fields::content();
    let both: Vec<&str> = (content.iter().copied())
        .filter(|name| fields::is_structure(name))
        .collect();
    assert!(both.is_empty(), "content and structure at once: {both:?}");
    let unlisted: Vec<String> = (source.iter().chain(&journals))
        .filter(|(name, _)| !content.contains(name.as_str()) && !fields::is_structure(name))
        .map(|(name, file)| format!("{name} ({file})"))
        .collect();
    assert!(
        unlisted.is_empty(),
        "fields neither redacted nor known as structure; name each in one of the two lists of \
         `nika_runtime_laws::resume_fields::fields`:\n{}",
        unlisted.join("\n")
    );
}
