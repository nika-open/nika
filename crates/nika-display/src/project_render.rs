// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The project-file verdict `nika check` prints.
//!
//! Renders from PRIMITIVES, never from `nika-vocab`'s types: this crate
//! renders and owes no dependency on the grammar it renders. The caller
//! reads the parsed project and hands over the pieces. The rows show what the file holds with its
//! special characters escaped; the machine verdict carries it whole, as JSON strings.

use crate::render::escape_controls;

/// The green verdict, and why this document was judged as a project.
#[must_use]
pub fn verdict(path: &str, name: &str, governs: &str) -> String {
    let [path, name, governs] = [path, name, governs].map(escape_controls);
    format!(
        "nika check · {path}\n \
         ✔ PROJECT  {name} · {governs}\n   \
         the type discriminant is `tasks:` — this document declares none, \
         so it is judged as a project, never as a workflow\n"
    )
}

/// A refusal in the project grammar's own vocabulary — never the
/// workflow envelope's, which would demand a `tasks:` map this file must
/// not grow.
#[must_use]
pub fn refusal(path: &str, line: Option<usize>, slug: &str, detail: &str, remedy: &str) -> String {
    refusals_at(path, &[(line, [slug, detail, remedy])])
}

/// Several refusals in the project grammar's vocabulary, each `[slug, detail, remedy]` row with
/// its fix: the arming door names every law a project's beats break at once, so a person fixes
/// them together.
#[must_use]
pub fn refusals(path: &str, rows: &[[&str; 3]]) -> String {
    let rows: Vec<(Option<usize>, [&str; 3])> = rows.iter().map(|row| (None, *row)).collect();
    refusals_at(path, &rows)
}

/// [`refusals`], each row led by its line when its text carries one: a project file's key-level
/// faults, named at once with the place of each. One row renders as [`refusal`] does.
#[must_use]
pub fn refusals_at(path: &str, rows: &[(Option<usize>, [&str; 3])]) -> String {
    use std::fmt::Write as _;

    let path = escape_controls(path);
    let mut text = format!("nika check · {path}\n");
    for (line, row) in rows {
        let at = line.map_or_else(String::new, |l| format!(":{l}"));
        let [slug, detail, remedy] = row.map(escape_controls);
        let _ = write!(
            text,
            " ✖ PROJECT  {path}{at} · {slug} · {detail}\n   fix: {remedy}\n"
        );
    }
    text
}

/// What the file governs, named from what it actually declared.
///
/// A project that governs nothing says so, rather than rendering an
/// empty list that reads like a measurement.
///
/// `beats` counts the entries of `arm:` and `suspended` those among them the file switches off
/// (`actif: false`). The file only declares a beat: the words never say one is armed, and the
/// command that arms is named once (#2570).
#[must_use]
pub fn governs(
    ceiling: Option<f64>,
    traces: bool,
    registry: bool,
    beats: usize,
    suspended: usize,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(c) = ceiling {
        parts.push(format!("ceiling ${}", crate::vocab::stated_usd(c)));
    }
    if traces {
        parts.push("trace retention".to_owned());
    }
    if registry {
        parts.push("a registry floor".to_owned());
    }
    let counted = |n: usize, state: &str| match n {
        0 => None,
        1 => Some(format!("1 beat {state}")),
        n => Some(format!("{n} beats {state}")),
    };
    let declared = counted(beats.saturating_sub(suspended), "declared");
    let to_arm = declared.is_some().then(|| {
        format!(
            "declared is not armed: `nika arm --emit {SCHEDULER} --write`, then the load command \
             it prints"
        )
    });
    parts.extend(declared);
    parts.extend(counted(suspended, "suspended"));
    parts.extend(to_arm);
    if parts.is_empty() {
        "governs nothing (every knob falls to its built-in default)".to_owned()
    } else {
        parts.join(" · ")
    }
}

/// The scheduler of this machine, as `nika arm --emit` names it: one word, so the command
/// pastes as it stands.
const SCHEDULER: &str = if cfg!(target_os = "macos") {
    "launchd"
} else {
    "systemd"
};

/// The machine verdict · `report_version: 1`, the same envelope the
/// workflow lane's `--json` speaks, with `kind: "project"` naming which
/// grammar judged it.
#[must_use]
pub fn json(path: &str, clean: bool, name: Option<&str>, code: &str, message: &str) -> String {
    let path = serde_json::json!(path);
    let head = format!("{{\"report_version\":1,\"file\":{path},\"kind\":\"project\"");
    if clean {
        let name = serde_json::json!(name.unwrap_or("<unnamed>"));
        format!("{head},\"clean\":true,\"name\":{name},\"findings\":[]}}")
    } else {
        let code = serde_json::json!(code);
        let message = serde_json::json!(message);
        format!("{head},\"clean\":false,\"findings\":[{{\"code\":{code},\"message\":{message}}}]}}")
    }
}

/// The machine verdict of several refusals: the [`json`] envelope with one finding per
/// `[code, message]` row, in the caller's order.
#[must_use]
pub fn json_refusals(path: &str, rows: &[[&str; 2]]) -> String {
    let path = serde_json::json!(path);
    let findings: Vec<serde_json::Value> = (rows.iter())
        .map(|[code, message]| serde_json::json!({"code": code, "message": message}))
        .collect();
    let findings = serde_json::Value::Array(findings);
    format!(
        "{{\"report_version\":1,\"file\":{path},\"kind\":\"project\",\"clean\":false,\"findings\":{findings}}}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn several_refusals_name_each_law_with_its_fix_in_order() {
        let rows = [
            ["cadence.tz-missing", "a.nika · no zone", "prefix TZ="],
            ["cadence.decalage-inconnu", "b.nika · +7m", "décalage: hash"],
        ];
        let text = refusals("nika.yaml", &rows);
        assert_eq!(text.matches("✖ PROJECT").count(), 2, "{text}");
        let first = text.find("cadence.tz-missing · a.nika · no zone\n   fix: prefix TZ=");
        let second = text.find("cadence.decalage-inconnu · b.nika · +7m\n   fix: décalage: hash");
        assert!(
            first.is_some_and(|at| second.is_some_and(|then| at < then)),
            "{text}"
        );
        let wire: serde_json::Value =
            serde_json::from_str(&json_refusals("nika.yaml", &[["a", "b"], ["c", "d"]]))
                .expect("JSON");
        assert_eq!(wire["clean"], false);
        assert_eq!(wire["kind"], "project");
        assert_eq!(wire["findings"][1]["code"], "c");
        assert_eq!(wire["findings"][1]["message"], "d");
    }

    #[test]
    fn refusals_name_the_line_each_sits_on() {
        let rows = [(Some(2), ["a", "b", "c"]), (None, ["d", "e", "f"])];
        assert_eq!(
            refusals_at("nika.yaml", &rows),
            "nika check · nika.yaml\n ✖ PROJECT  nika.yaml:2 · a · b\n   fix: c\n ✖ PROJECT  \
             nika.yaml · d · e\n   fix: f\n"
        );
        assert_eq!(
            refusal("nika.yaml", Some(2), "a", "b", "c"),
            refusals_at("nika.yaml", &rows[..1])
        );
    }

    #[test]
    fn a_project_that_declares_nothing_says_so() {
        assert!(governs(None, false, false, 0, 0).contains("governs nothing"));
    }

    #[test]
    fn every_declared_knob_is_named_once() {
        let g = governs(Some(0.5), true, true, 3, 0);
        assert!(g.contains("ceiling $0.50"), "{g}");
        assert!(g.contains("trace retention"), "{g}");
        assert!(g.contains("a registry floor"), "{g}");
        assert!(g.contains("3 beats declared"), "{g}");
    }

    /// The file declares and the machine arms: no count reads as « armed », the command is named
    /// once whatever the count, and never for a file whose every beat is suspended.
    #[test]
    fn a_declared_beat_is_never_called_armed_and_the_command_is_named_once() {
        let to_arm = format!(
            " · declared is not armed: `nika arm --emit {SCHEDULER} --write`, then the load \
             command it prints"
        );
        for (beats, suspended, counts) in [
            (1, 0, "1 beat declared"),
            (3, 0, "3 beats declared"),
            (3, 1, "2 beats declared · 1 beat suspended"),
        ] {
            let said = governs(None, false, false, beats, suspended);
            assert_eq!(said, format!("{counts}{to_arm}"));
        }
        assert_eq!(governs(None, false, false, 2, 2), "2 beats suspended");
    }

    #[test]
    fn the_machine_verdict_is_parseable_json_both_ways() {
        // A `--json` surface that emits something a parser chokes on is
        // worse than no `--json`: an agent cannot tell it from a crash.
        for wire in [
            json("nika.yaml", true, Some("my-project"), "", ""),
            json(
                "nika.yaml",
                false,
                None,
                "project.unknown-key",
                "unknown field `celing`",
            ),
        ] {
            let parsed: Result<serde_json::Value, _> = serde_json::from_str(&wire);
            assert!(parsed.is_ok(), "not JSON · {wire}");
            let v = parsed.unwrap_or_default();
            assert_eq!(v["report_version"], 1, "{wire}");
            assert_eq!(v["kind"], "project", "{wire}");
            assert!(v["findings"].is_array(), "{wire}");
        }
    }

    #[test]
    fn json_strings_round_trip_control_characters() {
        let characters = (0..32)
            .filter_map(char::from_u32)
            .chain(['\u{7f}', '\u{85}', '\u{a0}', '"', '\\', 'é', '🦋']);
        for ch in characters {
            let value = format!("before{ch}after");
            for clean in [true, false] {
                let wire = json(&value, clean, Some(&value), &value, &value);
                let parsed: serde_json::Value =
                    serde_json::from_str(&wire).expect("JSON string escaping");
                assert_eq!(parsed["file"], value);
                if clean {
                    assert_eq!(parsed["name"], value);
                } else {
                    assert_eq!(parsed["findings"][0]["code"], value);
                    assert_eq!(parsed["findings"][0]["message"], value);
                }
            }
        }
    }

    #[test]
    fn ordinary_machine_verdicts_keep_their_compact_bytes() {
        assert_eq!(
            json("nika.yaml", true, Some("my-project"), "", ""),
            r#"{"report_version":1,"file":"nika.yaml","kind":"project","clean":true,"name":"my-project","findings":[]}"#,
        );
        assert_eq!(
            json(
                "nika.yaml",
                false,
                None,
                "project.unknown-key",
                "unknown field `celing`"
            ),
            r#"{"report_version":1,"file":"nika.yaml","kind":"project","clean":false,"findings":[{"code":"project.unknown-key","message":"unknown field `celing`"}]}"#,
        );
    }

    /// Every field a row prints shows an escape character and a line break escaped, and a field
    /// without any reads as it is.
    #[test]
    fn every_field_of_the_project_rows_is_shown_escaped() {
        let field = |name: &str| format!("{name}\u{1b}[2J\nx é");
        let shown = |name: &str| format!("{name}\\u{{1b}}[2J\\u{{a}}x é");
        let [path, one, two, three] = ["path", "one", "two", "three"].map(field);
        assert_eq!(
            refusals_at(&path, &[(Some(3), [&one, &two, &three])]),
            format!(
                "nika check · {0}\n ✖ PROJECT  {0}:3 · {1} · {2}\n   fix: {3}\n",
                shown("path"),
                shown("one"),
                shown("two"),
                shown("three"),
            )
        );
        let clean = verdict(&path, &one, &two);
        assert!(
            clean.starts_with(&format!(
                "nika check · {}\n ✔ PROJECT  {} · {}\n",
                shown("path"),
                shown("one"),
                shown("two"),
            )),
            "{clean}"
        );
        assert_eq!(clean.lines().count(), 3, "{clean}");
    }

    #[test]
    fn a_refusal_never_demands_tasks() {
        let r = refusal("nika.yaml", Some(2), "project.unknown-key", "d", "r");
        assert!(!r.contains("tasks"), "{r}");
        assert!(r.contains("nika.yaml:2"), "{r}");
    }
}
