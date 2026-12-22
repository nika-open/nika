// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What the language takes at the place a line of a workflow writes its value: the keys above the
//! line, read from the indentation of a text the loader refuses, then followed through the
//! embedded schema. A place read with any doubt answers nothing.

use std::collections::BTreeSet;

use serde_json::Value;

/// What the schema takes at one place.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Takes {
    /// Only a text, or a `true`, or a mapping of the one key [`Self::keys`] names (the `file:`
    /// of a prompt).
    pub(super) text: bool,
    /// Only a mapping.
    pub(super) mapping: bool,
    /// The keys the schema names for a mapping written there.
    pub(super) keys: BTreeSet<String>,
}

/// One step down to a place.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    Key(String),
    Item,
}

/// One node a line opens: its column, its step, and whether what is under it can only be on the
/// lines below (`key:` with nothing after it).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mark {
    column: usize,
    step: Step,
    open: bool,
}

/// What the schema takes as the value of the key `line` writes, `above` being the lines before
/// it; `None` when the place cannot be told, or is not one the schema describes.
pub(super) fn takes(above: &str, line: &str) -> Option<Takes> {
    let schema: Value = serde_json::from_str(nika_pack::schema_json()).ok()?;
    let mut here = Vec::new();
    opened(&schema, &schema, &mut here);
    for step in path(above, line)? {
        let mut next = Vec::new();
        for node in here {
            let below = match &step {
                Step::Item => node.get("items"),
                Step::Key(key) => (node.get("properties"))
                    .and_then(|known| known.get(key))
                    .or_else(|| node.get("additionalProperties")),
            };
            if let Some(below) = below.filter(|below| below.is_object()) {
                opened(&schema, below, &mut next);
            }
        }
        here = next;
    }
    judged(&here)
}

/// [`Takes`] of a place, from every schema node its value is judged by.
fn judged(nodes: &[&Value]) -> Option<Takes> {
    let (mut text, mut mapping, mut other) = (false, false, false);
    let mut keys = BTreeSet::new();
    for node in nodes {
        match node.get("type").and_then(Value::as_str) {
            Some("string") => text = true,
            Some("boolean") => {}
            Some("object") => {
                mapping = true;
                let known = node.get("properties").and_then(Value::as_object);
                keys.extend(known.into_iter().flat_map(|known| known.keys().cloned()));
                let one_key = known.is_some_and(|known| known.len() == 1)
                    && node.get("additionalProperties") == Some(&Value::Bool(false));
                other |= !one_key;
            }
            // A node that only points at its alternatives says nothing of its own.
            None if ALTERNATIVES.iter().any(|word| node.get(word).is_some())
                || node.get("$ref").is_some() => {}
            _ => other = true,
        }
    }
    (!nodes.is_empty()).then(|| Takes {
        text: text && !other,
        mapping: mapping && (nodes.iter()).all(|node| takes_a_mapping(node)),
        keys,
    })
}

/// Whether `node` rules out every value but a mapping, or says nothing of the kind of value.
fn takes_a_mapping(node: &Value) -> bool {
    node.get("type")
        .is_none_or(|kind| kind.as_str() == Some("object"))
}

/// The schema words that list the alternatives of a node.
const ALTERNATIVES: [&str; 3] = ["anyOf", "oneOf", "allOf"];

/// `node` and every node it points at or lists as an alternative, each once, in `out`.
fn opened<'s>(schema: &'s Value, node: &'s Value, out: &mut Vec<&'s Value>) {
    if out.iter().any(|seen| std::ptr::eq(*seen, node)) {
        return;
    }
    out.push(node);
    let target = (node.get("$ref").and_then(Value::as_str))
        .and_then(|target| target.strip_prefix('#'))
        .and_then(|pointer| schema.pointer(pointer));
    let alternatives = (ALTERNATIVES.iter())
        .filter_map(|word| node.get(word)?.as_array())
        .flatten();
    for next in target.into_iter().chain(alternatives) {
        opened(schema, next, out);
    }
}

/// The steps from the top of the file to the key `line` writes. A parent is the nearest line
/// above that starts further left, and must be `key:` alone: anything else there (a text that
/// goes on, a block, a flow, a quoted key) leaves the place unknown.
fn path(above: &str, line: &str) -> Option<Vec<Step>> {
    let mut own = marks(line)?;
    let Mark { column, step, .. } = own.pop()?;
    let mut at = (column, step == Step::Item);
    let mut steps = vec![step];
    let mut climb = |mark: Mark, at: &mut (usize, bool)| {
        *at = (mark.column, mark.step == Step::Item);
        steps.push(mark.step);
    };
    while let Some(mark) = own.pop() {
        climb(mark, &mut at);
    }
    for line in above.rsplit(['\n', '\r']) {
        if at == (0, false) {
            break;
        }
        let text = line.trim_start();
        if text.is_empty() || text.starts_with('#') || line.len() - text.len() > at.0 {
            continue;
        }
        for mark in marks(line)?.into_iter().rev() {
            let (column, item) = at;
            // The items of a list may start at the column of the key that holds them.
            let holds =
                mark.column < column || (mark.column == column && item && mark.step != Step::Item);
            if !holds {
                continue;
            }
            if !mark.open {
                return None;
            }
            climb(mark, &mut at);
        }
    }
    steps.reverse();
    Some(steps)
}

/// The nodes `line` opens, from the left: each `- `, then its key; `None` for a line that is not
/// written so, or indented with a tab.
fn marks(line: &str) -> Option<Vec<Mark>> {
    let mut marks = Vec::new();
    let mut rest = line.trim_start();
    let column = |rest: &str| line.len() - rest.len();
    if line
        .get(..column(rest))
        .is_none_or(|lead| lead.contains('\t'))
    {
        return None;
    }
    while let Some(after) = rest
        .strip_prefix('-')
        .filter(|after| after.is_empty() || after.starts_with(' '))
    {
        marks.push(Mark {
            column: column(rest),
            step: Step::Item,
            open: true,
        });
        rest = after.trim_start();
    }
    if rest.is_empty() {
        return Some(marks);
    }
    let (key, value) = key_and_value(rest)?;
    marks.push(Mark {
        column: column(rest),
        step: Step::Key(key.to_owned()),
        open: value.is_empty() || value.starts_with('#'),
    });
    Some(marks)
}

/// `text` read as `key: value`, the value possibly absent.
fn key_and_value(text: &str) -> Option<(&str, &str)> {
    let (at, _) = text.match_indices(':').find(|(at, _)| {
        (text.get(at + 1..))
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
    })?;
    let key = text.get(..at)?.trim_end();
    is_bare_key(key).then_some((key, text.get(at + 1..)?.trim()))
}

/// A word that could be a key: letters, digits, `_` and `-`.
pub(super) fn is_bare_key(word: &str) -> bool {
    !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the place of the last line of `text` takes.
    fn at_the_end(text: &str) -> Option<Takes> {
        let (above, line) = text.rsplit_once('\n').unwrap_or(("", text));
        takes(above, line)
    }

    #[test]
    fn every_text_the_schema_holds_is_told_with_the_key_that_can_replace_it() {
        for (text, replaced_by) in [
            ("tasks:\n  t:\n    infer:\n      prompt: x", Some("file")),
            ("tasks:\n  t:\n    infer:\n      system: x", Some("file")),
            ("tasks:\n  t:\n    agent:\n      prompt: x", Some("file")),
            ("tasks:\n  t:\n    agent:\n      system: x", Some("file")),
            ("tasks:\n  t:\n    exec:\n      shell: x", None),
            ("tasks:\n  t:\n    when: x", None),
            ("inputs:\n  a:\n    description: x", None),
            ("outputs:\n  a:\n    description: x", None),
            (
                "tasks:\n  t:\n    lift:\n      - law: x\n        because: x",
                None,
            ),
            // Siblings, a block above, a comment, a blank line and Windows line ends change
            // nothing.
            (
                "nika: a\r\ntasks: # all\r\n  other:\r\n    exec: { command: [\"true\"] }\r\n\r\n\
                 \x20 t:\r\n    infer:\r\n      system: |\r\n        be: brief\r\n# note\r\n      \
                 prompt: x",
                Some("file"),
            ),
        ] {
            let takes = at_the_end(text).unwrap_or_else(|| unreachable!("told: {text}"));
            assert!(takes.text, "{text}: {takes:?}");
            let keys: Vec<&str> = takes.keys.iter().map(String::as_str).collect();
            assert_eq!(keys, replaced_by.into_iter().collect::<Vec<_>>(), "{text}");
        }
    }

    /// The items of a list are read at the column of their key or further in.
    #[test]
    fn an_item_of_a_list_is_followed_to_the_key_that_holds_it() {
        let named = |keys: &[&str]| -> Vec<Step> {
            (keys.iter())
                .map(|key| match *key {
                    "-" => Step::Item,
                    key => Step::Key(key.to_owned()),
                })
                .collect()
        };
        for (above, line) in [
            ("t:\n  lift:\n  - law: x", "    because: y"),
            ("t:\n  lift:\n    - law: x", "      because: y"),
            ("t:\n  lift:\n    - law: x", "    - because: y"),
            ("t:\n  lift:\n    -", "      because: y"),
        ] {
            assert_eq!(
                path(above, line),
                Some(named(&["t", "lift", "-", "because"])),
                "{above}\n{line}"
            );
        }
    }

    /// The same word is a name in one place and a key with keys of its own in another: neither
    /// is a text, and a place the schema does not describe answers nothing.
    #[test]
    fn a_name_spelled_like_a_text_key_takes_no_text() {
        for text in [
            "inputs:\n  prompt: x",
            "inputs:\n  description: x",
            "tasks:\n  shell: x",
            "tasks:\n  t:\n    infer: x",
            "const:\n  prompt: x",
        ] {
            let takes = at_the_end(text).unwrap_or_else(|| unreachable!("told: {text}"));
            assert!(!takes.text, "{text}: {takes:?}");
            assert_eq!(takes.mapping, !text.starts_with("const"), "{text}");
        }
        for text in [
            "description: x",
            "tasks:\n  t:\n    description: x",
            "tasks:\n  t:\n    with:\n      prompt: x",
            "tasks:\n  t:\n    invoke:\n      args:\n        prompt: x",
            "tasks:\n  t:\n    infer:\n      schema:\n        properties:\n          prompt: x",
        ] {
            assert_eq!(at_the_end(text), None, "{text}");
        }
    }

    /// A parent that is not `key:` alone, and a line nobody can place, leave the place unknown.
    #[test]
    fn a_place_read_with_a_doubt_is_unknown() {
        for (above, line) in [
            ("tasks:\n  t:\n    infer: {", "      prompt: x"),
            ("tasks:\n  t:\n    infer: hello", "      prompt: x"),
            ("tasks:\n  \"t\":\n    infer:", "      prompt: x"),
            ("tasks:\n  t:\n\tinfer:", "      prompt: x"),
            ("tasks:\n  t:\n    infer:\n      {", "      prompt: x"),
            ("tasks:\n  t:\n    infer:", "\t  prompt: x"),
        ] {
            assert_eq!(path(above, line), None, "{above}\n{line}");
        }
    }
}
