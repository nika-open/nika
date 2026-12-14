// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A case file's own keys (#2274 · #2303): the inputs a case runs with, and
//! what must hold of its outputs, beside the samples the runtime reads
//! ([`nika_runtime::SampleBook`]).
//!
//! ```text
//! {"nika_case": 1,
//!  "inputs":  {"<input>": <value>},
//!  "expect":  {"<output path>": <value>},
//!  "samples": {"<task id>": {"answer": <value>, "items": {"<n>": <value>}}}}
//! ```
//!
//! `inputs` binds the case's inputs as `--var` does, so `nika test <file>
//! --case <name>` is the whole command; `--update` with `--var` writes them.
//! `expect` names an output by its path (`decision.allowed`, `rows[0].name`,
//! with or without a leading `outputs.`) and the value it must hold: it is
//! judged on every run of the case, `--update` included, so a case cannot be
//! re-pinned against its own purpose. The golden keeps guarding the rest.
//! A case file is data, never a program; any other key is refused.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

/// The case file format this engine reads (`nika_case`).
const CASE_FORMAT: u64 = 1;

/// The keys a case file holds.
const KEYS: [&str; 4] = ["nika_case", "inputs", "expect", "samples"];

/// A case file as read: its inputs and expectations, and the rest kept whole
/// for the sample book and for a rewrite.
#[derive(Debug, Default)]
pub(super) struct CaseFile {
    /// Whether a file was read (a case can have none).
    pub(super) exists: bool,
    /// The inputs the case binds, by name.
    pub(super) inputs: BTreeMap<String, Value>,
    /// What must hold of the outputs, by output path.
    pub(super) expect: BTreeMap<String, Value>,
    /// `samples`, as written.
    samples: Option<Value>,
}

/// Why a case file was not read: the environment's, or the file's own.
#[derive(Debug)]
pub(super) enum Unread {
    /// The file exists but cannot be read.
    Environment(String),
    /// The file is not a case file this engine reads.
    File(String),
}

/// An expectation the run's outputs do not meet.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Broken {
    /// The output path, as the case file names it.
    pub(super) path: String,
    /// The value the case states.
    pub(super) expected: Value,
    /// What the run gave there: `None` when the path names no value.
    pub(super) actual: Option<Value>,
}

impl CaseFile {
    /// The case file at `path`: an empty one when there is none.
    ///
    /// # Errors
    /// [`Unread::Environment`] when the file cannot be read, [`Unread::File`]
    /// when it is not a case file this engine reads.
    pub(super) fn read(path: &str) -> Result<Self, Unread> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).map_err(|why| Unread::File(format!("{path}: {why}"))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(Unread::Environment(format!("cannot read {path}: {e}"))),
        }
    }

    fn parse(text: &str) -> Result<Self, String> {
        let doc: Value = serde_json::from_str(text).map_err(|e| format!("it is not JSON ({e})"))?;
        let Value::Object(top) = doc else {
            return Err("a case file is one JSON object".to_owned());
        };
        if let Some(key) = top.keys().find(|key| !KEYS.contains(&key.as_str())) {
            return Err(format!(
                "`{key}` is not a case file key: a case file holds `nika_case`, `inputs`, \
                 `expect` and `samples`"
            ));
        }
        let declared = top.get("nika_case");
        if declared.and_then(Value::as_u64) != Some(CASE_FORMAT) {
            let found = declared.map_or_else(|| "none".to_owned(), ToString::to_string);
            return Err(format!(
                "this engine reads `\"nika_case\": {CASE_FORMAT}`, and the file declares {found}"
            ));
        }
        let inputs = object_of(&top, "inputs", "from an input name to its value")?;
        let expect = object_of(&top, "expect", "from an output path to the value it holds")?;
        if let Some(path) = expect.keys().find(|path| segments(path).is_none()) {
            return Err(format!(
                "`expect` names `{path}`, which is not an output path: names joined by `.`, \
                 each with optional `[<n>]` indexes (`decision.allowed`, `rows[0].name`)"
            ));
        }
        Ok(Self {
            exists: true,
            inputs,
            expect,
            samples: top.get("samples").cloned(),
        })
    }

    /// The text the sample book admits (`nika_case` and `samples`), when the
    /// case file exists.
    pub(super) fn samples_text(&self) -> Option<String> {
        self.exists.then(|| {
            let mut doc = Map::new();
            doc.insert("nika_case".to_owned(), CASE_FORMAT.into());
            if let Some(samples) = &self.samples {
                doc.insert("samples".to_owned(), samples.clone());
            }
            Value::Object(doc).to_string()
        })
    }

    /// The `--var` pairs the case's inputs bind, in the door's own spelling:
    /// a string as its text, any other value as its JSON.
    pub(super) fn input_pairs(&self) -> Vec<String> {
        (self.inputs.iter())
            .map(|(name, value)| match value {
                Value::String(text) => format!("{name}={text}"),
                other => format!("{name}={other}"),
            })
            .collect()
    }

    /// The inputs `--var` pinned on an `--update`, laid over the case's own.
    pub(super) fn pin_inputs(&mut self, pinned: BTreeMap<String, Value>) {
        self.inputs.extend(pinned);
    }

    /// The case file as written: canonical, key-sorted JSON with a last
    /// newline, holding only the keys it has.
    pub(super) fn text(&self) -> String {
        let mut doc = Map::new();
        doc.insert("nika_case".to_owned(), CASE_FORMAT.into());
        if !self.inputs.is_empty() {
            doc.insert("inputs".to_owned(), map_value(&self.inputs));
        }
        if !self.expect.is_empty() {
            doc.insert("expect".to_owned(), map_value(&self.expect));
        }
        if let Some(samples) = &self.samples {
            doc.insert("samples".to_owned(), samples.clone());
        }
        let mut text =
            serde_json::to_string_pretty(&Value::Object(doc)).unwrap_or_else(|_| "{}".to_owned());
        text.push('\n');
        text
    }

    /// The expectations `outputs` does not meet, by path.
    pub(super) fn broken(&self, outputs: &Value) -> Vec<Broken> {
        (self.expect.iter())
            .filter_map(|(path, expected)| {
                let actual = segments(path).and_then(|steps| resolve(outputs, &steps));
                (actual != Some(expected)).then(|| Broken {
                    path: path.clone(),
                    expected: expected.clone(),
                    actual: actual.cloned(),
                })
            })
            .collect()
    }
}

/// The object under `key`, empty when absent.
fn object_of(
    top: &Map<String, Value>,
    key: &str,
    what: &str,
) -> Result<BTreeMap<String, Value>, String> {
    match top.get(key) {
        None => Ok(BTreeMap::new()),
        Some(Value::Object(map)) => Ok(map.iter().map(|(k, v)| (k.clone(), v.clone())).collect()),
        Some(_) => Err(format!("`{key}` is an object, {what}")),
    }
}

fn map_value(map: &BTreeMap<String, Value>) -> Value {
    Value::Object(map.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
}

/// One step of an output path: a key, or an index.
#[derive(Debug, PartialEq, Eq)]
enum Step<'a> {
    Key(&'a str),
    Index(usize),
}

/// The steps of an output path (`decision.allowed`, `rows[0].name`, a
/// leading `outputs.` allowed): `None` when it is not one.
fn segments(path: &str) -> Option<Vec<Step<'_>>> {
    let path = path.strip_prefix("outputs.").unwrap_or(path);
    let mut steps = Vec::new();
    for part in path.split('.') {
        let (name, mut rest) = part.split_once('[').map_or((part, ""), |(n, r)| (n, r));
        if name.is_empty() {
            return None;
        }
        steps.push(Step::Key(name));
        if !rest.is_empty() {
            rest = rest.strip_suffix(']')?;
            for index in rest.split("][") {
                steps.push(Step::Index(index.parse().ok()?));
            }
        }
    }
    Some(steps)
}

/// The value `steps` lead to in `value`. A numeric key on a list is its index (#2337):
/// `rules.2.found` reads as `rules[2].found`; on an object it stays the key `"2"`.
fn resolve<'v>(value: &'v Value, steps: &[Step<'_>]) -> Option<&'v Value> {
    steps.iter().try_fold(value, |at, step| match (step, at) {
        (Step::Key(key), Value::Array(items)) => {
            key.parse::<usize>().ok().and_then(|index| items.get(index))
        }
        (Step::Key(key), _) => at.get(*key),
        (Step::Index(index), _) => at.get(*index),
    })
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_case_file_reads_its_inputs_expectations_and_samples() {
        let case = CaseFile::parse(
            r#"{"nika_case": 1, "inputs": {"amount": 50, "who": "ana"},
                "expect": {"decision.allowed": true},
                "samples": {"draft": {"answer": "hi"}}}"#,
        )
        .expect("a case file");
        assert!(case.exists);
        assert_eq!(case.input_pairs(), ["amount=50", "who=ana"]);
        assert_eq!(case.expect.get("decision.allowed"), Some(&json!(true)));
        let samples: Value =
            serde_json::from_str(&case.samples_text().expect("text")).expect("JSON");
        assert_eq!(
            samples,
            json!({"nika_case": 1, "samples": {"draft": {"answer": "hi"}}})
        );
    }

    #[test]
    fn a_malformed_case_file_is_refused_with_its_reason() {
        for (text, words) in [
            (
                r#"{"nika_case": 1, "golden": {}}"#,
                "`golden` is not a case file key",
            ),
            (r#"{"nika_case": 2}"#, "declares 2"),
            (
                r#"{"nika_case": 1, "inputs": [1]}"#,
                "`inputs` is an object",
            ),
            (
                r#"{"nika_case": 1, "expect": {"a..b": 1}}"#,
                "not an output path",
            ),
            (
                r#"{"nika_case": 1, "expect": {"rows[x]": 1}}"#,
                "not an output path",
            ),
            ("[]", "one JSON object"),
        ] {
            let why = CaseFile::parse(text).expect_err(text);
            assert!(why.contains(words), "{text}: {why}");
        }
    }

    #[test]
    fn an_expectation_is_judged_by_its_path() {
        let case = CaseFile::parse(
            r#"{"nika_case": 1, "expect": {
                "outputs.decision.allowed": true,
                "rows[1].name": "b",
                "grid[0][1]": 2,
                "missing.key": 0}}"#,
        )
        .expect("a case file");
        let outputs = json!({
            "decision": {"allowed": false},
            "rows": [{"name": "a"}, {"name": "b"}],
            "grid": [[1, 2]],
        });
        assert_eq!(
            case.broken(&outputs),
            vec![
                Broken {
                    path: "missing.key".to_owned(),
                    expected: json!(0),
                    actual: None,
                },
                Broken {
                    path: "outputs.decision.allowed".to_owned(),
                    expected: json!(true),
                    actual: Some(json!(false)),
                },
            ]
        );
    }

    /// #2337 · a numeric segment on a list reads the element at that index, as `[n]` does; on
    /// an object it is the key of that name.
    #[test]
    fn a_numeric_segment_reads_a_list_element_and_an_object_key() {
        let case = CaseFile::parse(
            r#"{"nika_case": 1, "expect": {
                "rules.2.found": false,
                "rules[2].found": false,
                "by_code.2": "two",
                "rules.7.found": false}}"#,
        )
        .expect("a case file");
        let outputs = json!({
            "rules": [{"found": true}, {"found": true}, {"found": false}],
            "by_code": {"2": "two"},
        });
        assert_eq!(
            case.broken(&outputs),
            vec![Broken {
                path: "rules.7.found".to_owned(),
                expected: json!(false),
                actual: None,
            }]
        );
    }

    #[test]
    fn pinned_inputs_lay_over_the_case_and_write_canonically() {
        let mut case = CaseFile::parse(r#"{"nika_case": 1, "inputs": {"a": 1, "b": 2}}"#)
            .expect("a case file");
        case.pin_inputs(BTreeMap::from([("b".to_owned(), json!([3]))]));
        assert_eq!(
            case.text(),
            "{\n  \"inputs\": {\n    \"a\": 1,\n    \"b\": [\n      3\n    ]\n  },\n  \"nika_case\": 1\n}\n"
        );
        let fresh = CaseFile::default();
        assert_eq!(fresh.samples_text(), None, "no file, no samples to admit");
    }
}
