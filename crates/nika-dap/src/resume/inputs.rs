// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The resume's INPUT judgment (#1959): does this resume give again every
//! input the recorded run was given by its caller?
//!
//! A journal records where each bound input came from, never its value: the
//! boot manifest's `inputs` field, one origin per name. An input the
//! recorded run was given by its caller (any origin but `file`, the
//! workflow's own `default:`) and that this resume leaves to the default, or
//! does not bind at all, would change what the run computes without a word.
//! The resume refuses and names it.
//!
//! Values are neither stored nor compared. An input given again with
//! another value proceeds, and the tasks that read it run again (ADR-099).

use std::collections::BTreeMap;

use nika_event::{Event, EventKind};
use nika_schema::raw::RawWorkflow;
use nika_types::InputOrigin;
use nika_types::resource::Value as FieldValue;

/// The boot-manifest field recording each bound input's origin.
const INPUTS_FIELD: &str = "inputs";

/// The origin of an input the workflow's own `default:` filled.
const FILE: &str = "file";

/// The origin each bound input was recorded with on the journal's boot
/// manifest, by input name. `None` when the journal records none: the run
/// bound no input, or an engine older than 0.107.0 wrote it.
///
/// # Errors
/// The field is there and is not one map of input names to origin words.
pub fn trace_input_origins(events: &[Event]) -> Result<Option<BTreeMap<String, String>>, String> {
    let Some(started) = events
        .iter()
        .find(|event| event.kind == EventKind::WorkflowStarted)
    else {
        return Ok(None);
    };
    let mut fields = started.fields.iter().filter(|kv| kv.key == INPUTS_FIELD);
    let Some(field) = fields.next() else {
        return Ok(None);
    };
    let malformed = || {
        "the trace's recorded `inputs` field is malformed: the inputs the recorded run was \
         given cannot be read"
            .to_owned()
    };
    let (FieldValue::String(text), None) = (&field.value, fields.next()) else {
        return Err(malformed());
    };
    serde_json::from_str::<BTreeMap<String, String>>(text)
        .map(Some)
        .map_err(|_| malformed())
}

/// Whether a resume gives again what the recorded run was given.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum InputsVerdict {
    /// Every input the recorded run was given by its caller is given again,
    /// or the journal records none.
    Proceed,
    /// Inputs the recorded run was given by its caller are left out.
    Missing {
        /// Their names, sorted.
        names: Vec<String>,
        /// The sentence that names each one, how the recorded run was given
        /// it, and the two ways out.
        message: String,
    },
}

/// Judge the inputs of a resume: `recorded` is what the journal says of the
/// run it holds ([`trace_input_origins`]), `given` the origin of every input
/// this resume binds. An input the workflow no longer declares is not
/// judged: no resume can give it. `paused` says whether the recorded run
/// ended on a pause, for the sentence.
#[must_use]
pub fn judge_inputs(
    recorded: Option<&BTreeMap<String, String>>,
    workflow: &RawWorkflow,
    given: &BTreeMap<String, InputOrigin>,
    paused: bool,
) -> InputsVerdict {
    let declared = |name: &str| workflow.inputs.iter().any(|(key, _)| key.value == name);
    let left_out: Vec<LeftOut<'_>> = recorded
        .into_iter()
        .flatten()
        .filter(|(name, origin)| origin.as_str() != FILE && declared(name))
        .filter_map(|(name, origin)| {
            let defaulted = match given.get(name) {
                None => false,
                Some(InputOrigin::File) => true,
                Some(_) => return None,
            };
            Some(LeftOut {
                name,
                channel: Channel::of(origin),
                defaulted,
            })
        })
        .collect();
    if left_out.is_empty() {
        return InputsVerdict::Proceed;
    }
    InputsVerdict::Missing {
        names: left_out.iter().map(|input| input.name.to_owned()).collect(),
        message: sentence(&left_out, paused),
    }
}

/// One input the recorded run was given by its caller and the resume does
/// not give.
struct LeftOut<'a> {
    /// Its name, as the workflow declares it.
    name: &'a str,
    /// How the recorded run was given it.
    channel: Channel,
    /// Whether the resume binds the workflow's default instead: an optional
    /// input with no default binds nothing.
    defaulted: bool,
}

/// How a run was given an input, as the sentence names it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Channel {
    /// `--var name=value`, typed by a person or supplied by a pipeline.
    Var,
    /// `--var name=@env:VAR`.
    Env,
    /// A literal map: `--inputs-json`.
    Json,
    /// An origin word this engine does not know: a caller, not the file.
    Caller,
}

impl Channel {
    fn of(origin: &str) -> Self {
        let is = |known: InputOrigin| origin == known.as_str();
        if is(InputOrigin::CliOperator) || is(InputOrigin::CiContext) {
            Self::Var
        } else if is(InputOrigin::Env) {
            Self::Env
        } else if is(InputOrigin::ApiCaller) {
            Self::Json
        } else {
            Self::Caller
        }
    }

    /// The words beside the input's name.
    const fn label(self) -> &'static str {
        match self {
            Self::Var => "--var",
            Self::Env => "--var @env:",
            Self::Json => "--inputs-json",
            Self::Caller => "by its caller",
        }
    }

    /// The flag that gives `name` again; a literal map is one flag for all
    /// its inputs, named once by the sentence.
    fn flag(self, name: &str) -> Option<String> {
        match self {
            Self::Var | Self::Caller => Some(format!("--var {name}=…")),
            Self::Env => Some(format!("--var {name}=@env:…")),
            Self::Json => None,
        }
    }
}

/// The refusal: what the run was given, what the resume would run on
/// instead, and the two ways out.
fn sentence(left_out: &[LeftOut<'_>], paused: bool) -> String {
    let run = if paused {
        "the paused run"
    } else {
        "the recorded run"
    };
    let given: Vec<String> = left_out
        .iter()
        .map(|input| format!("`{}` ({})", input.name, input.channel.label()))
        .collect();
    let defaulted = left_out.iter().all(|input| input.defaulted);
    let would = match (left_out.len() == 1, defaulted) {
        (true, true) => "it, so it would run on the workflow's default",
        (true, false) => "it, so it would run without it",
        (false, true) => "them, so it would run on the workflow's defaults",
        (false, false) => "them, so it would run on the workflow's defaults, or without them",
    };
    let mut flags: Vec<String> = left_out
        .iter()
        .filter_map(|input| input.channel.flag(input.name))
        .collect();
    if left_out.iter().any(|input| input.channel == Channel::Json) {
        flags.push("--inputs-json".to_owned());
    }
    format!(
        "{run} was given {}; this resume does not give {would} — pass the same {} again, or \
         start a fresh run (no --resume)",
        given.join(", "),
        flags.join(" ")
    )
}

#[cfg(test)]
mod tests {
    use nika_types::id::EventId;
    use nika_types::resource::KeyValue;
    use nika_types::timestamp::Timestamp;

    use super::*;

    const ASKED: &str = "nika: resume-inputs\nmodel: mock/echo\ninputs:\n  replace: { type: bool, default: false }\n  keep: { type: bool, default: true }\ntasks:\n  greet:\n    infer:\n      prompt: hi\n";

    fn workflow() -> RawWorkflow {
        nika_schema::parse(
            ASKED,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("a valid fixture")
    }

    fn boot(fields: &[(&str, FieldValue)]) -> Event {
        fields.iter().fold(
            Event::new(
                EventId::new(uuid::Uuid::nil()),
                Timestamp::from_unix_ms(0),
                EventKind::WorkflowStarted,
            ),
            |event, (key, value)| event.with_field(KeyValue::new(*key, value.clone())),
        )
    }

    fn text(value: &str) -> FieldValue {
        FieldValue::String(value.to_owned())
    }

    fn recorded(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(name, origin)| ((*name).to_owned(), (*origin).to_owned()))
            .collect()
    }

    /// The field is read off the opening frame as one map; a journal with
    /// no opening frame, or no field, records nothing.
    #[test]
    fn the_recorded_origins_are_one_map_on_the_opening_frame() {
        let map = r#"{"keep":"file","replace":"cli-operator"}"#;
        assert_eq!(
            trace_input_origins(&[boot(&[("inputs", text(map))])]),
            Ok(Some(recorded(&[
                ("keep", "file"),
                ("replace", "cli-operator")
            ])))
        );
        assert_eq!(trace_input_origins(&[boot(&[])]), Ok(None));
        assert_eq!(trace_input_origins(&[]), Ok(None));
    }

    /// Two `inputs` fields, or one that is not text, are not guessed at.
    #[test]
    fn a_doubled_or_untyped_field_is_malformed() {
        let map = text(r#"{"replace":"cli-operator"}"#);
        let twice = boot(&[("inputs", map.clone()), ("inputs", map)]);
        assert!(trace_input_origins(&[twice]).is_err());
        let number = boot(&[("inputs", FieldValue::Int(1))]);
        assert!(trace_input_origins(&[number]).is_err());
    }

    /// An origin word this engine does not know is a caller's, never the
    /// file's: the input is held to the resume like any other.
    #[test]
    fn an_unknown_origin_word_counts_as_given_by_the_caller() {
        let journal = recorded(&[("keep", "file"), ("replace", "webhook")]);
        let given = BTreeMap::from([
            ("keep".to_owned(), InputOrigin::File),
            ("replace".to_owned(), InputOrigin::File),
        ]);
        assert_eq!(
            judge_inputs(Some(&journal), &workflow(), &given, true),
            InputsVerdict::Missing {
                names: vec!["replace".to_owned()],
                message: "the paused run was given `replace` (by its caller); this resume does \
                          not give it, so it would run on the workflow's default — pass the same \
                          --var replace=… again, or start a fresh run (no --resume)"
                    .to_owned(),
            }
        );
    }

    /// Two inputs left to their defaults read in the plural, one flag each.
    #[test]
    fn two_inputs_left_to_their_defaults_are_both_named() {
        let journal = recorded(&[("keep", "ci-context"), ("replace", "cli-operator")]);
        let given = BTreeMap::from([
            ("keep".to_owned(), InputOrigin::File),
            ("replace".to_owned(), InputOrigin::File),
        ]);
        assert_eq!(
            judge_inputs(Some(&journal), &workflow(), &given, false),
            InputsVerdict::Missing {
                names: vec!["keep".to_owned(), "replace".to_owned()],
                message: "the recorded run was given `keep` (--var), `replace` (--var); this \
                          resume does not give them, so it would run on the workflow's defaults \
                          — pass the same --var keep=… --var replace=… again, or start a fresh \
                          run (no --resume)"
                    .to_owned(),
            }
        );
        assert_eq!(
            judge_inputs(None, &workflow(), &given, false),
            InputsVerdict::Proceed
        );
    }
}
