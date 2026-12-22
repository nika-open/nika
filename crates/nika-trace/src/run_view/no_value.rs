// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The values a run's model steps returned empty, said on the card of a run that succeeded. One
//! the workflow's declared shape wants filled is named with its step; a `null` that shape allows
//! is a fact on one line, no alarm (live test, 2026-12-21: a table of prices « succeeded » with
//! every price of one page `null`, as its workflow allows, and nothing said it). The shape is read
//! from the bytes that ran: when it cannot be, the values are stated and nothing is said of what
//! the workflow allows.

use std::collections::BTreeMap;
use std::path::Path;

use nika_schema::raw::RawAction;
use serde_json::{Map, Value};

use super::{RunFacts, TaskFact, TaskState, text};

/// The most values the line of one step names; the others are counted.
const NAMED: usize = 8;
/// The most values the one neutral line names; the others are counted.
const STATED: usize = 5;
/// The longest name said: a model may have written the key.
const NAME: usize = 60;
/// What the note of a `for_each` starts with: its verb is its workflow's to say.
const FAN: &str = "for_each · ";

/// What a workflow declares of the answer of one model step.
enum Shape {
    /// No shape: its answer is a text.
    Text,
    /// The step's own `schema:`.
    Declared(Value),
    /// Not read: a shape in a file of its own, or bytes that are not the ones that ran.
    Unknown,
}

/// How a value left empty is said.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Said {
    /// The declared shape wants it filled.
    Missing,
    /// The declared shape allows it.
    Allowed,
    /// Whether the workflow allows it is not known.
    Unknown,
}

/// One field some of a step's answers left empty.
struct Empty {
    /// The field that holds the object or the rows it is in, none when it is the answer's own.
    within: String,
    name: String,
    said: Said,
    count: usize,
    /// Whether an answer that holds something left it empty: else counting the answers with
    /// nothing in them says it.
    named: bool,
}

/// What the answers of one step left empty.
#[derive(Default)]
struct Left {
    /// How many objects were read within each field, and whether they are rows or the answers of
    /// a `for_each`.
    read: BTreeMap<String, (usize, bool)>,
    empty: Vec<Empty>,
    /// The answers with nothing in them at all.
    whole: Vec<Said>,
}

impl Left {
    /// The fields `value` leaves empty when it is an object, or its rows when it is a list of
    /// them, the shape of `value` being `schema` when it is known.
    fn read(
        &mut self,
        within: &str,
        value: &Value,
        schema: Option<&Value>,
        (listed, named): (bool, bool),
    ) {
        let (objects, schema, listed) = match value {
            Value::Object(fields) => (vec![fields], schema, listed),
            Value::Array(rows) => {
                let objects = rows.iter().map(Value::as_object).collect::<Option<_>>();
                let rows = schema.map(|schema| &schema["items"]);
                (objects.unwrap_or_default(), rows, true)
            }
            _ => return,
        };
        let read = self.read.entry(within.to_owned()).or_default();
        *read = (read.0 + objects.len(), read.1 || listed);
        for (name, value) in objects.into_iter().flat_map(Map::iter) {
            let said = match schema {
                _ if !blank(value) || !plain(name) => continue,
                None => Said::Unknown,
                Some(schema) if wants(schema, name) => Said::Missing,
                // A text left blank where the shape allows it is an answer.
                Some(_) if value.is_string() => continue,
                Some(_) => Said::Allowed,
            };
            let mut found = self.empty.iter_mut();
            let same = |e: &&mut Empty| e.within == within && e.name == *name && e.said == said;
            match found.find(same) {
                Some(empty) => {
                    empty.count += 1;
                    empty.named |= named;
                }
                None => self.empty.push(Empty {
                    within: within.to_owned(),
                    name: name.clone(),
                    said,
                    count: 1,
                    named,
                }),
            }
        }
    }

    /// What one `answer` leaves empty beside the `shape` its step declares: the whole of it, or
    /// its fields and those of the objects and of the rows they hold. In a `for_each` an answer
    /// with nothing in it is counted whole.
    fn answer(&mut self, answer: &Value, shape: &Shape, fan: bool) {
        let schema = match shape {
            Shape::Declared(schema) => Some(schema),
            Shape::Text | Shape::Unknown => None,
        };
        let (void, before) = (void(answer), self.empty.len());
        let held = (fan, !(void && fan));
        self.read("", answer, schema, held);
        for (name, value) in answer.as_object().into_iter().flatten() {
            if plain(name) {
                let schema = schema.map(|schema| &schema["properties"][name.as_str()]);
                self.read(name, value, schema, held);
            }
        }
        if void && (fan || self.empty.len() == before) {
            self.whole.push(match shape {
                Shape::Text => Said::Missing,
                Shape::Declared(schema) if refuses(schema, answer) => Said::Missing,
                Shape::Declared(_) => Said::Allowed,
                Shape::Unknown => Said::Unknown,
            });
        }
    }

    /// The names of the fields left empty that the shape wants filled when `missing`, else of the
    /// others, each with in how many of the rows or answers it is.
    fn names(&self, missing: bool, french: bool) -> Vec<(String, Said)> {
        (self.empty.iter())
            .filter(|empty| empty.named && (empty.said == Said::Missing) == missing)
            .map(|empty| {
                let name = match empty.within.as_str() {
                    "" => empty.name.clone(),
                    within => format!("{within}.{}", empty.name),
                };
                let of = if french { "sur" } else { "of" };
                let name = match self.read.get(&empty.within) {
                    Some((rows, true)) => format!("{name} ({} {of} {rows})", empty.count),
                    _ => name,
                };
                (name, empty.said)
            })
            .collect()
    }
}

/// `null`, or a text with nothing in it. An empty list, a zero and a `false` are answers.
fn blank(value: &Value) -> bool {
    value.is_null() || value.as_str().is_some_and(|text| text.trim().is_empty())
}

/// Whether nothing in `value` says anything: it is blank, or all it holds is.
fn void(value: &Value) -> bool {
    match value {
        Value::Object(fields) => !fields.is_empty() && fields.values().all(void),
        Value::Array(rows) => !rows.is_empty() && rows.iter().all(void),
        value => blank(value),
    }
}

/// Whether `name` may be printed as it is: short, and holding no control character and no
/// invisible one that would reorder the line or hide in it.
fn plain(name: &str) -> bool {
    let unseen = |c: char| c.is_control() || nika_types::text::is_format_char(c);
    name.chars().count() <= NAME && !name.chars().any(unseen)
}

/// Whether the object `schema` declares wants its field `name` filled.
fn wants(schema: &Value, name: &str) -> bool {
    let required = schema["required"].as_array();
    required.is_some_and(|names| names.iter().any(|field| field == name))
        && filled(&schema["properties"][name])
}

/// Whether `schema` declares a value that holds something: of a type without `null`, no empty
/// value among those it lists. One that declares no type does not say so.
fn filled(schema: &Value) -> bool {
    let holds = |kind: &Value| kind.as_str().is_some_and(|kind| kind != "null");
    let typed = match &schema["type"] {
        Value::Array(kinds) => !kinds.is_empty() && kinds.iter().all(holds),
        kind => holds(kind),
    };
    let listed = schema["enum"].as_array();
    typed && schema["nullable"] != true && !listed.is_some_and(|values| values.iter().any(blank))
}

/// Whether `schema` wants something filled in the empty `value`.
fn refuses(schema: &Value, value: &Value) -> bool {
    match value {
        Value::Object(fields) => (fields.iter()).any(|(name, value)| {
            if blank(value) {
                wants(schema, name)
            } else {
                refuses(&schema["properties"][name.as_str()], value)
            }
        }),
        Value::Array(rows) => rows.iter().any(|row| refuses(&schema["items"], row)),
        _ => filled(schema),
    }
}

/// What the completion `f` of a step returned, when a model may have answered it: none of the
/// value its `recover:` gave, which is the workflow's own.
pub(super) fn answer(f: &BTreeMap<String, Value>) -> Option<Value> {
    let note = text(f, "note")?;
    let outcome = text(f, "outcome").unwrap_or_default();
    let outcome: Value = serde_json::from_str(&outcome).unwrap_or_default();
    let asked = note.starts_with("infer · ") || note.starts_with("agent · ");
    let own = note.starts_with(FAN) || (asked && outcome["cause"] != "recovered");
    serde_json::from_str(&text(f, "output").filter(|_| own)?).ok()
}

impl RunFacts {
    /// What the model steps of a run of `root`/`workflow` left empty, said in French when
    /// `french`: what the shape of each wants filled, then one line for all the others.
    pub(super) fn no_value_lines(&self, root: &Path, workflow: &Path, french: bool) -> Vec<String> {
        let done = |task: &&TaskFact| task.state == TaskState::Ok && task.answer.is_some();
        if !self.tasks.iter().any(|task| done(&task)) {
            return Vec::new();
        }
        let shapes = self.shapes(root, workflow);
        let mut lines = Vec::new();
        let mut stated: Vec<(&str, String, Said)> = Vec::new();
        for task in self.tasks.iter().filter(done) {
            let (id, fan) = (task.id.as_str(), task.note.starts_with(FAN));
            let shape = match shapes.get(id) {
                Some(shape) => shape,
                None if fan => continue,
                None => &Shape::Unknown,
            };
            let answers = self.answers(task, fan);
            let mut left = Left::default();
            for answer in &answers {
                left.answer(answer, shape, fan);
            }
            let whole = |said| left.whole.contains(&said);
            if fan && !left.whole.is_empty() {
                let of = (left.whole.len(), answers.len());
                let said = [Said::Missing, Said::Unknown]
                    .into_iter()
                    .find(|s| whole(*s));
                lines.push(fan_line(id, of, said.unwrap_or(Said::Allowed), french));
            } else if whole(Said::Missing) {
                lines.push(if french {
                    format!("sans valeur · `{id}` a rendu une réponse vide")
                } else {
                    format!("no value · `{id}` returned an empty answer")
                });
            } else {
                stated.extend(left.whole.iter().map(|said| (id, String::new(), *said)));
            }
            lines.extend(missing_line(id, &left.names(true, french), french));
            let names = left.names(false, french).into_iter();
            stated.extend(names.map(|(name, said)| (id, name, said)));
        }
        lines.extend(stated_line(&stated, french));
        lines
    }

    /// The answers of `task`: its own or, in a `for_each`, the one of each item but those
    /// recovered, whose value is the workflow's.
    fn answers<'a>(&self, task: &'a TaskFact, fan: bool) -> Vec<&'a Value> {
        let recovered = |at: usize| {
            let at = u64::try_from(at).ok();
            (self.recovered_items.iter()).any(|item| item.task == task.id && item.index == at)
        };
        match &task.answer {
            Some(Value::Array(items)) if fan => (items.iter().enumerate())
                .filter(|(at, _)| !recovered(*at))
                .map(|(_, answer)| answer)
                .collect(),
            answer => answer.iter().collect(),
        }
    }

    /// What each model step of `workflow` declares of its answer, read from its bytes under
    /// `root` only when they are the ones that ran.
    fn shapes(&self, root: &Path, workflow: &Path) -> BTreeMap<String, Shape> {
        let source = std::fs::read_to_string(root.join(workflow)).unwrap_or_default();
        let ran = nika_event::source_id::sha256_hex(source.as_bytes());
        if self.workflow_sha256.as_deref() != Some(ran.as_str()) {
            return BTreeMap::new();
        }
        let mode = nika_schema::ParseMode::Strict;
        let Ok(parsed) = nika_schema::parse(&source, nika_schema::FileId::new(0), mode) else {
            return BTreeMap::new();
        };
        (parsed.tasks.iter())
            .filter_map(|task| {
                let (schema, in_a_file) = match &task.value.action {
                    RawAction::Infer(infer) => (&infer.schema, infer.schema_file.is_some()),
                    RawAction::Agent(agent) => (&agent.schema, agent.schema_file.is_some()),
                    _ => return None,
                };
                let shape = match schema {
                    _ if in_a_file => Shape::Unknown,
                    Some(schema) => Shape::Declared(schema.value.clone()),
                    None => Shape::Text,
                };
                Some((task.value.id.value.clone(), shape))
            })
            .collect()
    }
}

/// How many of the answers of the `for_each` step `id` came back with nothing in them.
fn fan_line(id: &str, (empty, all): (usize, usize), said: Said, french: bool) -> String {
    let line = match (french, empty) {
        (true, 1) => format!("1 réponse sur {all} de `{id}` est revenue vide"),
        (true, _) => format!("{empty} réponses sur {all} de `{id}` sont revenues vides"),
        (false, _) => format!("{empty} of {all} answers of `{id}` came back empty"),
    };
    match said {
        Said::Missing if french => format!("sans valeur · {line}"),
        Said::Missing => format!("no value · {line}"),
        said => format!("{line}{}.", allowed(said == Said::Allowed, french)),
    }
}

/// That the workflow allows what is said, when its shapes say so.
fn allowed(known: bool, french: bool) -> &'static str {
    match (known, french) {
        (false, _) => "",
        (true, true) => " (le workflow l'autorise)",
        (true, false) => " (the workflow allows it)",
    }
}

/// The values the step `id` had to fill and left empty, when there are any.
fn missing_line(id: &str, missing: &[(String, Said)], french: bool) -> Option<String> {
    let mut names: Vec<String> = (missing.iter().take(NAMED))
        .map(|(name, _)| name.clone())
        .collect();
    if let Some(more) = missing.len().checked_sub(NAMED).filter(|more| *more > 0) {
        names.push(format!("+{more}"));
    }
    let names = names.join(", ");
    match (missing.len(), french) {
        (0, _) => None,
        (1, true) => Some(format!("sans valeur · {names} · `{id}` l'a rendue vide")),
        (_, true) => Some(format!(
            "sans valeur · {names} · `{id}` les a rendues vides"
        )),
        (1, false) => Some(format!("no value · {names} · `{id}` returned it empty")),
        (_, false) => Some(format!("no value · {names} · `{id}` returned them empty")),
    }
}

/// The other empty values on one line, each with its step when several steps left some; a whole
/// answer is named by its step.
fn stated_line(stated: &[(&str, String, Said)], french: bool) -> Option<String> {
    let (first, ..) = stated.first()?;
    let several = stated.iter().any(|(id, ..)| id != first);
    let names: Vec<String> = (stated.iter().take(STATED))
        .map(|(id, name, _)| match name.as_str() {
            "" => (*id).to_owned(),
            name if several => format!("{id}.{name}"),
            name => name.to_owned(),
        })
        .collect();
    let names = names.join(", ");
    let more = match stated.len().saturating_sub(STATED) {
        0 => String::new(),
        more if french => format!(" et {more} de plus"),
        more => format!(" and {more} more"),
    };
    let known = stated.iter().all(|(.., said)| *said == Said::Allowed);
    let allowed = allowed(known, french);
    Some(if french {
        format!("Vide dans cette réponse : {names}{more}{allowed}.")
    } else {
        format!("Empty in this answer: {names}{more}{allowed}.")
    })
}
