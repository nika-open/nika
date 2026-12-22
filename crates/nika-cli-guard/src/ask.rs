// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What the words of a `nika run` ask: the workflow, what decides its cost
//! (the model, the seat, the inputs, the cap, a plan that sends nothing) and
//! the command itself, so a refusal repeats it whole. Words are read here,
//! nothing is judged.

use std::collections::BTreeMap;

use super::Verdict;
use super::lex::Tok;

/// The run's own flags that swallow the NEXT word as their value
/// (every other word that is not a flag is a positional — the first is
/// the workflow file; clap owns arity beyond that).
const VALUE_FLAGS: &[&str] = &[
    "--model",
    "--var",
    "--resume",
    "--resume-compat",
    "--from",
    "--answer",
    "--task",
    "--output",
    "--max-cost-usd",
    "--access",
    "--inputs-json",
    "--expect-source",
    "--expect-world",
    // Global options, read after `run` as before it.
    "--color",
    "--hyperlink",
];

/// What a run asks beside its workflow. The answer about a file turns on
/// all of it.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Ask {
    /// `--model`. A variable is not a model id: only a value the line shows.
    pub(super) model: Option<String>,
    /// `--access`, as the line writes it: a value the line does not show
    /// names no seat.
    pub(super) access: Option<String>,
    /// The inputs `--var` binds; `None` for a value the line does not show.
    pub(super) inputs: BTreeMap<String, Option<String>>,
    /// Any input may be bound to a value the line does not show
    /// (`--inputs-json -` · `--var "$PAIR"`).
    pub(super) hidden: bool,
    /// `--max-cost-usd` is there.
    pub(super) capped: bool,
    /// `--dry-run` is: the command shows its plan and sends nothing.
    pub(super) plans: bool,
    /// The command as the line writes it, up to a lone `--`, then from it.
    pub(super) line: (String, String),
}

/// What the run parser saw: the file token (None = the bare lazy door) and
/// the rest of what the run asks.
pub(super) struct RunSeen<'a> {
    pub(super) file: Option<&'a Tok>,
    pub(super) model_dynamic: bool,
    pub(super) ask: Ask,
}

impl Ask {
    /// The same command with a cap, every other word kept. A run that names
    /// no workflow gets the one it `found`.
    pub(super) fn with_a_cap(&self, found: Option<&str>) -> String {
        let (options, positionals) = &self.line;
        let found = found.map_or_else(String::new, |file| format!(" {}", quoted_for_a_shell(file)));
        format!("{options}{found} --max-cost-usd <usd>{positionals}")
    }

    /// One option and its value.
    fn takes(&mut self, name: &str, value: &str, dynamic: bool) {
        match name {
            "--access" => self.access = Some(value.to_owned()),
            "--max-cost-usd" => self.capped = true,
            "--inputs-json" => self.hidden = true,
            "--var" => match value.split_once('=') {
                Some((key, bound)) if !dynamic => {
                    self.inputs.insert(key.to_owned(), Some(bound.to_owned()));
                }
                Some((key, _)) if !key.contains(['$', '`']) => {
                    self.inputs.insert(key.to_owned(), None);
                }
                _ => self.hidden = true,
            },
            _ => {}
        }
    }
}

/// Read the words of a run: `words` is the whole command, `verb` the place
/// of its `run`. `--flag value` and `--flag=value` both honoured (a value
/// flag's target is NEVER mistaken for the workflow, the second split-bug
/// class of the regex hook).
pub(super) fn scan<'a>(words: &[&'a Tok], verb: usize) -> Result<RunSeen<'a>, Verdict> {
    let mut seen = RunSeen {
        file: None,
        model_dynamic: false,
        ask: Ask::default(),
    };
    let args = words.get(verb + 1..).unwrap_or_default();
    // A lone `--` ends the options: every word after it is a positional,
    // whatever it starts with (`nika run -- --odd/wf.nika`).
    let mut ends = args.len();
    let mut k = 0;
    while let Some(&word) = args.get(k) {
        let text = word.text.as_str();
        k += 1;
        if k > ends || !text.starts_with('-') || text.len() < 2 {
            seen.file = seen.file.or(Some(word));
            continue;
        }
        if text == "--" && !word.dynamic {
            ends = k - 1;
            continue;
        }
        // `nika run --help` (and `-h` · `--version`) prints and exits: no
        // workflow runs, so there is nothing to judge and everything to
        // allow. Three gauntlet personas (2026-09-02) hit the bare-run
        // refusal here while trying to READ the verb's flags — the guard
        // was standing between a user and the help text.
        if matches!(text, "--help" | "-h" | "--version") {
            return Err(Verdict::Allow(format!(
                "`nika run {text}` prints and exits — no workflow runs"
            )));
        }
        if text == "--dry-run" && !word.dynamic && !word.brace {
            seen.ask.plans = true;
            continue;
        }
        let (name, inline) = (text.split_once('='))
            .map_or((text, None), |(name, value)| (name, Some(value.to_owned())));
        if !VALUE_FLAGS.contains(&name) {
            // Short flags (none on `run` takes a value) and unknown long
            // ones are treated as boolean (clap owns the refusal when they
            // are not); a `--flag=value` form never leaks its value into
            // the positionals.
            continue;
        }
        let (value, dynamic) = if let Some(value) = inline {
            (value, word.dynamic)
        } else {
            let Some(next) = args.get(k) else {
                return Err(Verdict::Shown(format!(
                    "`{name}` names no value — the run cannot be parsed"
                )));
            };
            k += 1;
            (next.text.clone(), next.dynamic)
        };
        if name == "--model" {
            seen.model_dynamic = dynamic;
            seen.ask.model = (!dynamic).then_some(value);
        } else {
            seen.ask.takes(name, &value, dynamic);
        }
    }
    let (options, positionals) = words.split_at((verb + 1 + ends).min(words.len()));
    seen.ask.line = (joined(options), String::new());
    if !positionals.is_empty() {
        seen.ask.line.1 = format!(" {}", joined(positionals));
    }
    Ok(seen)
}

/// Words as one command.
fn joined(words: &[&Tok]) -> String {
    let words: Vec<String> = words.iter().map(|word| written(word)).collect();
    words.join(" ")
}

/// A word as a person would type it again: its text quoted for the shell,
/// or as the line wrote it when the shell computes it.
fn written(word: &Tok) -> String {
    if !word.dynamic && !word.brace {
        return quoted_for_a_shell(&word.text);
    }
    if word.quoted {
        format!("\"{}\"", word.text.replace('"', "\\\""))
    } else {
        word.text.clone()
    }
}

/// `text` as one word of a shell line.
fn quoted_for_a_shell(text: &str) -> String {
    let plain = |c: char| c.is_alphanumeric() || "_@%+=:,./-".contains(c);
    if !text.is_empty() && text.chars().all(plain) {
        text.to_owned()
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
    }
}
