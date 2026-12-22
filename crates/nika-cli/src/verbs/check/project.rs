// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The project-file lane of `nika check`.
//!
//! `check` used to apply the nine-key WORKFLOW envelope to every document,
//! so a project file came back `NIKA-PARSE-002 missing … tasks` — on a file
//! `nika init` had just written — and obeying that finding
//! converts a correct project file into a broken workflow.
//!
//! The discriminant lives in [`nika_vocab::project`], beside the grammar it
//! describes; this module is only the verdict a human reads. The beats a
//! project declares also meet the arming door's own laws, the ones
//! `nika arm` and `nika serve` apply, so a cadence they would refuse is
//! refused here, before anyone arms it.

use nika_cadence::error::CadenceError;
use nika_cli_host::output::VerbOutput;
use nika_vocab::project;

use crate::verbs::arm::{self, Refusal};

/// Judge a project document with the grammar that governs it.
///
/// Exit codes match the workflow lane (0 clean · 2 findings); the text
/// is [`nika_display::project_render`]'s.
#[must_use]
pub(super) fn judge(path: &str, yaml: &str, json: bool) -> VerbOutput {
    match project::parse(yaml) {
        Ok(parsed) => {
            let beats = parsed.arm().len();
            if beats > 0
                && let Err(refused) = arm::judged(yaml, beats)
            {
                return VerbOutput::file(laws_refusal(path, &refused, json));
            }
            let name = parsed.name.as_deref().unwrap_or("<unnamed>");
            if json {
                let text = nika_display::project_render::json(path, true, Some(name), "", "");
                return VerbOutput::ok(text);
            }
            let governs = nika_display::project_render::governs(
                parsed.ceiling,
                parsed.traces.is_some(),
                parsed.registry.is_some(),
                parsed.arm().len(),
                (parsed.arm().iter().filter(|beat| beat.actif == Some(false))).count(),
            );
            VerbOutput::ok(nika_display::project_render::verdict(path, name, &governs))
        }
        Err(_) => VerbOutput::file(key_refusals(path, &project::refusals(yaml), json)),
    }
}

/// Every key-level fault of the project file at once, each with its line and its fix (#2443).
fn key_refusals(path: &str, faults: &[project::ProjectError], json: bool) -> String {
    if json {
        let findings: Vec<[&str; 2]> = (faults.iter())
            .map(|fault| [fault.kind().spec_code(), fault.detail()])
            .collect();
        return nika_display::project_render::json_refusals(path, &findings);
    }
    let rows: Vec<(Option<usize>, [&str; 3])> = (faults.iter())
        .map(|fault| {
            let slug = fault.kind().spec_code();
            (fault.line(), [slug, fault.detail(), fault.remedy()])
        })
        .collect();
    nika_display::project_render::refusals_at(path, &rows)
}

/// A workflow cannot be judged under an invalid ambient project.
#[must_use]
pub(super) fn ambient_refusal(err: &project::ProjectError, json: bool) -> VerbOutput {
    let path = err
        .path()
        .unwrap_or_else(|| std::path::Path::new(project::FILE_NAME))
        .display()
        .to_string();
    VerbOutput::env(refusal(&path, err, json, &err.to_string()))
}

fn refusal(path: &str, err: &project::ProjectError, json: bool, message: &str) -> String {
    let slug = err.kind().spec_code();
    if json {
        return nika_display::project_render::json(path, false, None, slug, message);
    }
    nika_display::project_render::refusal(path, err.line(), slug, err.detail(), err.remedy())
}

/// The arming door's refusal as project findings: one per law broken, each with its code, the
/// beat it rides on and its fix, in the file's order.
fn laws_refusal(path: &str, refused: &Refusal, json: bool) -> String {
    let rows: Vec<[String; 3]> = match refused {
        Refusal::Unread(error) => vec![row(error)],
        Refusal::Laws(errors) => errors.iter().map(row).collect(),
        Refusal::Disagree { shape, grammar } => vec![[
            "cadence.grammar".to_owned(),
            format!("the project shape counts {shape} beats, the cadence grammar {grammar}"),
            "this is an engine fault, not a file fault: report it with the file".to_owned(),
        ]],
    };
    if json {
        let findings: Vec<[&str; 2]> = (rows.iter())
            .map(|[code, message, _]| [code.as_str(), message.as_str()])
            .collect();
        return nika_display::project_render::json_refusals(path, &findings);
    }
    let shown: Vec<[&str; 3]> = (rows.iter())
        .map(|[code, detail, fix]| [code.as_str(), detail.as_str(), fix.as_str()])
        .collect();
    nika_display::project_render::refusals(path, &shown)
}

/// One law broken: its code, what it refuses (on which beat) and its fix.
fn row(error: &CadenceError) -> [String; 3] {
    let detail = match error.on() {
        Some(beat) => format!("{beat} · {}", error.detail()),
        None => error.detail().to_owned(),
    };
    let code = error.kind().spec_code().to_owned();
    [code, detail, error.remedy().to_owned()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_valid_project_is_green_and_says_what_it_governs() {
        let out = judge("nika.yaml", "nika: my-project\nceiling: 0.50\n", false);
        assert_eq!(out.code, nika_cli_host::output::exit::OK, "{}", out.text);
        assert!(out.text.contains("my-project"), "{}", out.text);
        assert!(out.text.contains("ceiling $0.50"), "{}", out.text);
    }

    #[test]
    fn a_bare_project_says_it_governs_nothing() {
        let out = judge("nika.yaml", "nika: my-project\n", false);
        assert_eq!(out.code, nika_cli_host::output::exit::OK, "{}", out.text);
        assert!(out.text.contains("governs nothing"), "{}", out.text);
    }

    /// A beat whose cadence the arming door refuses is refused by `check` in the door's own
    /// words, with its fix, instead of passing here and failing when it is armed.
    #[test]
    fn a_cadence_the_arming_door_refuses_is_refused_here() {
        let yaml = concat!(
            "nika: my-project\n",
            "arm:\n",
            "  - workflow: nightly.nika\n",
            "    cadence: \"0 9 * * 1\"\n",
            "    plafond: 0.50\n",
            "    manqué: sauter\n",
        );
        let out = judge("nika.yaml", yaml, false);
        assert_eq!(out.code, nika_cli_host::output::exit::FILE, "{}", out.text);
        assert!(
            out.text.contains("cadence.tz-missing · nightly.nika · "),
            "{}",
            out.text
        );
        assert!(
            out.text.contains("fix: Prefix the cadence with `TZ="),
            "{}",
            out.text
        );
        let wire: serde_json::Value = serde_json::from_str(&judge("nika.yaml", yaml, true).text)
            .expect("the machine verdict is JSON");
        assert_eq!(wire["clean"], false, "{wire}");
        assert_eq!(wire["findings"][0]["code"], "cadence.tz-missing", "{wire}");
    }

    /// Every law the beats break is named at once, in the file's order, as `nika arm` names them.
    #[test]
    fn every_law_the_beats_break_is_named() {
        let yaml = concat!(
            "nika: my-project\n",
            "arm:\n",
            "  - workflow: a.nika\n",
            "    cadence: \"TZ=Mars/Olympus 0 9 * * 1\"\n",
            "    plafond: 0.50\n",
            "    manqué: sauter\n",
            "  - workflow: b.nika\n",
            "    cadence: \"TZ=Europe/Paris lundi 9h07\"\n",
            "    plafond: 0.50\n",
            "    manqué: sauter\n",
            "    décalage: \"+7m\"\n",
        );
        let wire: serde_json::Value = serde_json::from_str(&judge("nika.yaml", yaml, true).text)
            .expect("the machine verdict is JSON");
        let codes: Vec<&str> = (wire["findings"].as_array().into_iter().flatten())
            .filter_map(|finding| finding["code"].as_str())
            .collect();
        assert_eq!(
            codes,
            ["cadence.tz-unknown", "cadence.decalage-inconnu"],
            "{wire}"
        );
    }

    /// A project the arming door admits stays green and says what the file declares: a beat it
    /// lists, one it suspends, and never that this machine fires them (#2570).
    #[test]
    fn a_project_the_arming_door_admits_stays_green() {
        let yaml = concat!(
            "nika: my-project\n",
            "arm:\n",
            "  - workflow: nightly.nika\n",
            "    cadence: \"TZ=Europe/Paris lundi 9h07\"\n",
            "    plafond: 0.50\n",
            "    manqué: sauter\n",
            "  - workflow: weekly.nika\n",
            "    cadence: \"TZ=Europe/Paris mardi 9h07\"\n",
            "    plafond: 0.50\n",
            "    manqué: sauter\n",
            "    actif: false\n",
            "    raison: \"holiday\"\n",
            "    jusqu_au: \"2099-12-31\"\n",
        );
        let out = judge("nika.yaml", yaml, false);
        assert_eq!(out.code, nika_cli_host::output::exit::OK, "{}", out.text);
        let line = "1 beat declared · 1 beat suspended · declared is not armed: `nika arm --emit ";
        assert!(out.text.contains(line), "{}", out.text);
        assert_eq!(out.text.matches("nika arm").count(), 1, "{}", out.text);
    }

    /// The shape reader teaches only cadences the arming door reads: every cadence its remedies
    /// show for a missing or an empty `cadence:` parses under the cadence grammar.
    #[test]
    fn the_shape_readers_cadence_remedies_read_under_the_grammar() {
        let missing = "nika: p\narm:\n  - workflow: a.nika\n    plafond: 0.5\n    manqué: sauter\n";
        let empty = "nika: p\narm:\n  - workflow: a.nika\n    cadence: \"\"\n    plafond: 0.5\n    manqué: sauter\n";
        for yaml in [missing, empty] {
            let err = project::parse(yaml).expect_err("a beat without its cadence is refused");
            let remedy = err.remedy();
            let shown: Vec<&str> = remedy.split('"').skip(1).step_by(2).collect();
            assert!(!shown.is_empty(), "the remedy shows a cadence: {remedy}");
            for cadence in shown {
                let read = nika_cadence::registry::Cadence::parse(cadence);
                assert!(read.is_ok(), "{cadence} does not read: {read:?} · {remedy}");
            }
        }
    }

    /// One check names every key the file gets wrong, with its line and its fix, on both faces: a
    /// beat is repaired in one round (#2443).
    #[test]
    fn every_missing_and_unknown_key_is_named_at_once() {
        let yaml = concat!(
            "nika: beat-probe\n",
            "celing: 0.50\n",
            "arm:\n",
            "  - workflow: w.nika\n",
            "    cadence: \"TZ=UTC 0 8 * * *\"\n",
            "    cadance: x\n",
        );
        let human = judge("nika.yaml", yaml, false);
        assert_eq!(
            human.code,
            nika_cli_host::output::exit::FILE,
            "{}",
            human.text
        );
        for (said, fix) in [
            (
                "nika.yaml:2 · project.unknown-key · unknown key `celing`",
                "the closed set is",
            ),
            (
                "nika.yaml:4 · project.bad-value · `plafond:` absent",
                "plafond: 2.00",
            ),
            (
                "nika.yaml:4 · project.bad-value · `manqué:` absent",
                "manqué: rattraper",
            ),
            (
                "nika.yaml:6 · project.unknown-key · unknown key `cadance`",
                "the closed set is",
            ),
        ] {
            let mut lines = human.text.lines().skip_while(|line| !line.contains(said));
            assert!(lines.next().is_some(), "{said}: {}", human.text);
            let next = lines.next().unwrap_or_default();
            assert!(next.contains(&format!("fix: {fix}")), "{said}: {next}");
        }
        let wire: serde_json::Value = serde_json::from_str(&judge("nika.yaml", yaml, true).text)
            .expect("the machine verdict is JSON");
        assert_eq!(wire["clean"], false, "{wire}");
        assert_eq!(wire["findings"].as_array().map(Vec::len), Some(4), "{wire}");
    }

    #[test]
    fn a_broken_project_refuses_in_its_own_vocabulary() {
        let out = judge("nika.yaml", "nika: my-project\nceling: 0.50\n", false);
        assert_eq!(out.code, nika_cli_host::output::exit::FILE, "{}", out.text);
        assert!(out.text.contains("project."), "{}", out.text);
        assert!(
            !out.text.contains("tasks"),
            "a project refusal must never demand `tasks:`: {}",
            out.text
        );
    }
}
