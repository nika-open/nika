// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `nika explain nika:<builtin>`: one builtin on one page, from the card
//! the MCP `nika_tools` tool answers for a `name:` (`nika_builtin::card`).

use std::fmt::Write as _;

use serde_json::Value;

use crate::display::theme::{Role, Theme};
use crate::output::VerbOutput;

/// The longest description a line of the page carries, in characters.
const SAID: usize = 150;

/// Whether `wire` names a builtin: anything under `nika:`, or the bare name
/// of one that exists.
#[must_use]
pub fn is_builtin(wire: &str) -> bool {
    wire.starts_with(nika_builtin::NAMESPACE) || nika_builtin::card(wire).is_some()
}

/// The page of a builtin, for a person or (`json`) as data. An unknown name
/// is a finding that names the nearest one.
#[must_use]
pub fn run(wire: &str, json: bool, theme: Theme) -> VerbOutput {
    let Some(card) = nika_builtin::card(wire) else {
        return VerbOutput::file(unknown(wire));
    };
    if json {
        return match serde_json::to_string_pretty(&card) {
            Ok(text) => VerbOutput::ok(text),
            Err(e) => VerbOutput::env(format!("the page of `{wire}` does not serialize: {e}")),
        };
    }
    VerbOutput::ok(page(&card, theme))
}

fn unknown(wire: &str) -> String {
    let bare = wire.strip_prefix(nika_builtin::NAMESPACE).unwrap_or(wire);
    let defs = nika_builtin::tool_defs();
    let names = defs
        .iter()
        .filter_map(|def| def.name.strip_prefix(nika_builtin::NAMESPACE));
    let near = nika_types::suggest::did_you_mean(bare, names).map_or_else(String::new, |name| {
        format!("\n\n  did you mean `nika:{name}`?")
    });
    format!("no builtin is named `{wire}` · `nika catalog --tools` lists them{near}")
}

fn page(card: &Value, theme: Theme) -> String {
    let text = |key: &str| card[key].as_str().unwrap_or_default();
    let mut out = format!(
        "{} · {}\n\n  {}\n",
        theme.paint(Role::Strong, text("name")),
        text("category"),
        text("description")
    );
    let head = |out: &mut String, title: &str| {
        let _ = write!(out, "\n{}\n", theme.paint(Role::Dim, title));
    };
    head(&mut out, "what it does, how, and the value at `.output`");
    for call in card["calls"].as_array().into_iter().flatten() {
        let part = |key: &str| call[key].as_str().unwrap_or_default();
        let _ = writeln!(out, "  {}", theme.paint(Role::Strong, part("with")));
        let _ = writeln!(out, "      {} → {}", part("for"), part("gives"));
    }
    head(&mut out, "arguments (* required)");
    let required: Vec<&str> = card["required"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    for (name, argument) in card["parameters"]["properties"]
        .as_object()
        .into_iter()
        .flatten()
    {
        let star = if required.contains(&name.as_str()) {
            "*"
        } else {
            " "
        };
        let _ = writeln!(out, " {star}{name:<18} {}", says(argument));
    }
    head(&mut out, "a workflow that checks clean");
    for line in text("example").lines() {
        let _ = writeln!(out, "  {line}");
    }
    let _ = write!(
        out,
        "\nits own failures: {} · nika explain <code>\nthe output's shape, as data: nika explain {} --json\n",
        text("codes"),
        text("name")
    );
    out
}

/// What an argument takes, in one line: its closed values when its schema
/// holds them, its type, its description cut at a word.
fn says(argument: &Value) -> String {
    let words = argument["description"].as_str().unwrap_or_default();
    let mut said = match (argument["enum"].as_array(), argument["type"].as_str()) {
        (Some(values), _) => values
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" | "),
        (None, Some(kind)) if words.is_empty() || kind != "string" => kind.to_owned(),
        _ => String::new(),
    };
    if !words.is_empty() {
        if !said.is_empty() {
            said.push_str(" · ");
        }
        said.push_str(words);
    }
    if said.chars().count() <= SAID {
        return said;
    }
    let cut: String = said.chars().take(SAID).collect();
    let kept = cut.rsplit_once(' ').map_or(cut.as_str(), |(head, _)| head);
    format!("{}…", kept.trim_end_matches([' ', '·', ',']))
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic)]
mod tests {
    use super::{is_builtin, run};
    use crate::display::theme::Theme;

    const PLAIN: Theme = Theme::new(false, false, false);

    /// Every page holds its arguments, and its example passes the checker
    /// the CLI runs, with nothing granted that the file does not use.
    #[test]
    fn every_page_is_whole_and_its_example_checks_clean() {
        for def in nika_builtin::tool_defs() {
            let out = run(&def.name, false, PLAIN);
            assert_eq!(out.code, 0, "{}", def.name);
            for name in def.parameters["properties"]
                .as_object()
                .expect("arguments")
                .keys()
            {
                assert!(out.text.contains(name.as_str()), "{}: {name}", def.name);
            }
            let card = nika_builtin::card(&def.name).expect("a card");
            let example = card["example"].as_str().expect("an example");
            let audit = crate::oracle::audit_source(
                example,
                "-",
                None,
                None,
                crate::oracle::AuditOptions::default(),
            )
            .unwrap_or_else(|e| panic!("{}: {}\n{example}", def.name, e.diagnostic()));
            assert!(
                audit.verdict.clean,
                "{}\n{example}\n{:#?}",
                def.name, audit.report
            );
        }
    }

    #[test]
    fn fetch_shows_each_mode_with_what_it_returns() {
        let text = run("nika:fetch", false, PLAIN).text;
        for mode in nika_types::ExtractMode::ALL {
            assert!(text.contains(&format!("mode: {}", mode.as_str())), "{mode}");
        }
        assert!(
            text.contains("items: [{id, title, link, published"),
            "{text}"
        );
        assert!(text.contains("NIKA-BUILTIN-FETCH-*"), "{text}");
        assert!(text.lines().count() <= 90, "{} lines", text.lines().count());
    }

    #[test]
    fn json_is_the_card_the_oracle_answers() {
        let out = run("nika:hash", true, PLAIN);
        let value: serde_json::Value = serde_json::from_str(&out.text).expect("JSON");
        assert_eq!(Some(value), nika_builtin::card("nika:hash"));
    }

    #[test]
    fn an_unknown_name_is_a_finding_that_names_the_nearest() {
        assert!(is_builtin("nika:ftch") && is_builtin("fetch") && !is_builtin("440"));
        let out = run("nika:ftch", false, PLAIN);
        assert_eq!(out.code, 2);
        assert!(
            out.text.contains("did you mean `nika:fetch`"),
            "{}",
            out.text
        );
        let far = run("nika:zzzzzzzz", false, PLAIN);
        assert!(!far.text.contains("did you mean"), "{}", far.text);
    }
}
