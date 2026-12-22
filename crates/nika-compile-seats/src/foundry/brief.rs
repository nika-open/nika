// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What an author reads of a recalled pack: a few rows whole, every other one as one line.
//!
//! The knowledge door recalls widely on purpose, and a pack holds every row it reached, whole.
//! An author asked to read all of it reads the library instead of the request: measured on nine
//! requests, the rows close to the request whole and the rest by one line each gave the same
//! right workflows for a quarter of the text. So the door states, beside its references, the line
//! of each row that is not among the closest ([`ONE_LINE`]), and the author is shown that line in
//! the row's place: its id, its title and what it is for. Nothing recalled is hidden, and the
//! receipts say which form was sent and why.
//!
//! A decision seat judges relevance better than a share does: a pack it judged is read as it
//! judged it ([`judged`]), whole.

use std::collections::BTreeMap;

use nika_compile::{AuthoringKnowledge, surface::sha256};
use serde_json::{Value, json};

use super::recall::text_of;
use crate::shelf::Reference;

/// The selection key holding the line of each row an author reads as one line.
pub const ONE_LINE: &str = "one_line";
/// The kind of a reference shown as one line.
pub const LINE: &str = "line";
/// The key of the builtins' lines beside them. Whether a builtin goes as its line or as its whole
/// contract is not the pack's to say: [`crate::shelf::contracts`] decides it for each call.
pub const BUILTINS: &str = "builtins";
/// The longest line of a row that has more to read than its line, in characters.
const LONGEST: usize = 320;

/// A row as one line: its id, its title and what it is for, or the arguments a callable takes.
/// `None` for a kind no pack presents.
///
/// A pattern has no body and a builtin's line stands for its contract, so both are said whole: a
/// pattern with its rule, its notes and what it uses, bookkeeping alone left out. Another kind's
/// line only tells which row it is, and stops at `LONGEST`.
#[must_use]
pub fn line(row: &Value) -> Option<String> {
    let (id, title) = (row["id"].as_str()?, text_of(row, &["title"]));
    let kind = row["kind"].as_str()?;
    let said = match kind {
        "pattern" => {
            let uses: Vec<&str> = (["constructs", "callables"].iter())
                .flat_map(|field| row[*field].as_array().into_iter().flatten())
                .filter_map(Value::as_str)
                .collect();
            let uses = if uses.is_empty() {
                String::new()
            } else {
                format!(" Uses {}.", uses.join(", "))
            };
            let rule = text_of(row, &["purpose", "notes", "contract"]);
            format!("{title}. {rule}{uses}")
        }
        "block" => format!("{title}. {}", text_of(row, &["purpose"])),
        "example" => title,
        "skill" => format!("{title}. {}", text_of(row, &["scope"])),
        "counterexample" => format!("{title}. {}", text_of(row, &["why_wrong"])),
        "construct" => format!("{title}. {}", text_of(row, &["what"])),
        "callable" => {
            let args: Vec<&str> = (row["args"].as_array().into_iter().flatten())
                .filter_map(Value::as_str)
                .collect();
            format!(
                "{} args: {}",
                text_of(row, &["description"]),
                args.join(", ")
            )
        }
        _ => return None,
    };
    let id = id.strip_prefix("callable:").unwrap_or(id);
    let words = format!("{id} — {said}");
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    if matches!(kind, "pattern" | "callable") || words.chars().count() <= LONGEST {
        return Some(words);
    }
    let cut: String = words.chars().take(LONGEST).collect();
    let end = cut.rfind(' ').unwrap_or(cut.len());
    Some(format!("{}…", &cut[..end]))
}

/// The lines `pack` states under `key`, by row id: its `rows`, or its [`BUILTINS`].
fn held<'a>(pack: &'a AuthoringKnowledge, key: &str) -> Option<&'a serde_json::Map<String, Value>> {
    pack.selection.get(ONE_LINE)?.get(key)?.as_object()
}

/// Whether `pack` states which of its rows an author reads as one line.
#[must_use]
pub fn stated(pack: &AuthoringKnowledge) -> bool {
    held(pack, "rows").is_some()
}

/// The lines `pack` states under `key`, by row id: `rows` for the references an author reads as
/// one line, [`BUILTINS`] for the line of each builtin of the release.
#[must_use]
pub fn lines(pack: &AuthoringKnowledge, key: &str) -> BTreeMap<String, String> {
    (held(pack, key).into_iter().flatten())
        .filter_map(|(id, row)| Some((id.clone(), row["line"].as_str()?.to_owned())))
        .collect()
}

/// `pack` after a decision seat judged it: every reference the seat kept is read whole.
pub fn judged(pack: &mut AuthoringKnowledge) {
    if let Some(selection) = pack.selection.as_object_mut() {
        selection.remove(ONE_LINE);
    }
}

/// `pack` as an author with no decision seat reads it: each row that has a line becomes it.
pub fn shorten(pack: &mut AuthoringKnowledge) {
    let lines = lines(pack, "rows");
    for reference in &mut pack.references {
        if let Some(line) = lines.get(&reference.id) {
            LINE.clone_into(&mut reference.kind);
            reference.text.clone_from(line);
        }
    }
}

/// Whether the reference `id` of `pack` is a builtin an author reads with the callable contracts
/// ([`crate::shelf::contracts`]), whole or as its line, and not among the references.
#[must_use]
pub fn with_contracts(pack: &AuthoringKnowledge, id: &str) -> bool {
    held(pack, BUILTINS).is_some_and(|builtins| builtins.contains_key(id))
}

/// The references of `pack` as an author reads them, the builtins it reads with the callable
/// contracts aside ([`with_contracts`]).
#[must_use]
pub fn shown(pack: &AuthoringKnowledge) -> Vec<Reference> {
    let lines = lines(pack, "rows");
    let references = (pack.references.iter()).filter(|r| !with_contracts(pack, &r.id));
    references
        .map(|reference| {
            if let Some(line) = lines.get(&reference.id) {
                return Reference::new(reference.id.clone(), LINE, line.clone());
            }
            let kind = match reference.kind.as_str() {
                "skeleton" => "skeleton",
                "family" => "family",
                "pattern" => "pattern",
                "block" => "block",
                "example" => "example",
                "skill" => "skill",
                _ => "reference",
            };
            Reference::new(reference.id.clone(), kind, reference.text.clone())
        })
        .collect()
}

/// The receipt of one reference as it was sent. What stands for an entry of the pack also says
/// which one, by its bytes and digest when the recall reached it: a line under `one_line_of`, with
/// why the line was sent, and a builtin's whole contract under `contract_of`.
#[must_use]
pub fn receipt(reference: &Reference, pack: Option<&AuthoringKnowledge>) -> Value {
    let mut receipt = reference.receipt();
    let builtin = pack
        .and_then(|pack| held(pack, BUILTINS))
        .and_then(|builtins| builtins.get(&format!("callable:{}", reference.id)));
    let entry = |row: &Value, why: &Value| json!({"bytes": row["bytes"], "sha256": row["sha256"], "why": why});
    match (reference.kind, builtin) {
        (LINE, Some(row)) => {
            receipt["one_line_of"] = entry(row, &json!(crate::shelf::NOT_IN_USE));
        }
        (LINE, None) => {
            let row = pack
                .and_then(|pack| held(pack, "rows"))
                .and_then(|rows| rows.get(&reference.id));
            receipt["one_line_of"] = row.map_or(Value::Null, |row| entry(row, &row["why"]));
        }
        ("callable", Some(row)) if row["sha256"].is_string() => {
            receipt["contract_of"] = json!({"bytes": row["bytes"], "sha256": row["sha256"]});
        }
        _ => {}
    }
    receipt
}

/// The record a door states for a line: the line, and the bytes and digest of the whole entry when
/// the recall reached it.
#[must_use]
pub fn stand_in(line: &str, whole: Option<&str>) -> Value {
    json!({
        "line": line,
        "bytes": whole.map(str::len),
        "sha256": whole.map(sha256),
    })
}

/// The components an author may compose, each block it reads whole with its purpose and holes in
/// full, any other by its version, title, effects and the names of its holes: what composing it
/// states. Unchanged beside a pack that states no line.
#[must_use]
pub fn offered(mut components: Value, pack: Option<&AuthoringKnowledge>) -> Value {
    let Some(pack) = pack.filter(|pack| stated(pack)) else {
        return components;
    };
    let shown = shown(pack);
    let whole = |id: &str| shown.iter().any(|r| r.id == id && r.kind == "block");
    for component in components.as_array_mut().into_iter().flatten() {
        if component["component"]["id"].as_str().is_some_and(whole) {
            continue;
        }
        let holes: Vec<Value> = (component["holes"].as_array().into_iter().flatten())
            .map(|hole| hole["name"].clone())
            .collect();
        component["holes"] = Value::Array(holes);
        if let Some(component) = component.as_object_mut() {
            component.remove("purpose");
        }
    }
    components
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
