// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The `infer:` route of the Codex seat, told under its runtime row.
//!
//! The runtime row tells the seat's ACP speaker. An `infer:` task rides
//! `codex exec`, another program at another version, admitted only on the
//! minors where its tool-free profile was measured. A machine can read
//! `detected · signed in` on the first and have every `infer:` task on the
//! seat refused on the second, so the second gets a row of its own: the
//! attestation a run makes before its prompt
//! ([`nika_harness::infer::codex_preflight_sync`]), made with no request
//! behind it. It reads open, refused in the run's own words, or not read.
//!
//! When the row is told (`Ask`): the attestation is made when `codex` is
//! on `PATH`. A seat whose ACP speaker was detected with no `codex` beside
//! it gets a row that says the route has no program to ride. A seat with
//! neither, or one the host switch keeps absent, gets none: its runtime
//! row already says it is not installed or was not looked for.
//!
//! A refused route names the seat's other one, `infer:` over ACP, when that
//! one would admit this machine (`AdapterProbeRow::way_out`). A seat with no
//! `codex` names none: the ACP route needs the application too.
//!
//! A reason is carried as every other harness reason is
//! (`public_reason`): one line, no path, bounded.

use nika_harness::offer::public_reason;
use nika_harness::{AdapterProbeRow, InferGradeError};

use super::{Finding, Level};

/// The seat whose direct route is told.
const SEAT: &str = "codex";

/// What one probe row asks of the route's row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ask {
    /// Not this seat, or nothing to add to what its runtime row says.
    Nothing,
    /// `codex` is there: make the attestation.
    Attest,
    /// The seat was detected by its ACP speaker and `codex` is not there.
    NoProgram,
}

impl Ask {
    /// `id` is the row's seat and `speaker` whether its ACP speaker was
    /// detected. The host switch comes first: with hosts off nothing was
    /// looked for.
    fn of(id: &str, product_present: bool, speaker: bool, hosts_off: bool) -> Self {
        match (id == SEAT && !hosts_off, product_present, speaker) {
            (false, _, _) | (true, false, false) => Self::Nothing,
            (true, true, _) => Self::Attest,
            (true, false, true) => Self::NoProgram,
        }
    }

    fn of_row(row: &AdapterProbeRow) -> Self {
        Self::of(
            &row.id,
            row.product_present,
            row.version.is_some(),
            row.hosts_off,
        )
    }
}

/// The runtime rows with the route's row under its seat's. `runtime` and
/// `probed` are the two halves of one probe, row for row.
pub(super) fn placed(runtime: Vec<Finding>, probed: &[AdapterProbeRow]) -> Vec<Finding> {
    let asked = probed
        .iter()
        .map(Ask::of_row)
        .enumerate()
        .find(|(_, ask)| *ask != Ask::Nothing);
    match asked {
        Some((at, Ask::Attest)) => {
            let read = nika_harness::infer::codex_preflight_sync();
            let way = probed.get(at).and_then(AdapterProbeRow::way_out);
            under(runtime, at, told(&read, way.as_deref()))
        }
        Some((at, Ask::NoProgram)) => under(runtime, at, no_program()),
        Some((_, Ask::Nothing)) | None => runtime,
    }
}

/// `row` right under the row at `at`, or last when the list is shorter.
fn under(mut runtime: Vec<Finding>, at: usize, row: Finding) -> Vec<Finding> {
    let below = at.saturating_add(1).min(runtime.len());
    runtime.insert(below, row);
    runtime
}

/// The row of one attestation, `way` the seat's other route on this machine.
fn told(read: &Result<(u32, u32), InferGradeError>, way: Option<&str>) -> Finding {
    match read {
        Ok((major, minor)) => row(
            Level::Ok,
            &format!(
                "open on codex-cli {major}.{minor}: its measured tool-free profile was read back"
            ),
            None,
        ),
        Err(InferGradeError::Refused { witness }) => row(
            Level::Warn,
            &format!("refused: {}", public_reason(witness)),
            Some(format!(
                "{}, or install a codex-cli minor the refusal names as measured",
                way.unwrap_or("give `infer:` tasks another access")
            )),
        ),
        // Not made is not refused: a binary that did not start or a probe
        // that did not answer observed nothing about the route.
        Err(unread) => row(
            Level::Unknown,
            &format!("not read: {}", public_reason(unread.witness())),
            None,
        ),
    }
}

/// The row of a seat detected by its ACP speaker alone.
fn no_program() -> Finding {
    row(
        Level::Warn,
        "no `codex` on PATH: the ACP speaker is another program, and `infer:` does not ride it",
        Some(
            "install Codex itself for `infer:` on this seat, or give those tasks another access"
                .to_owned(),
        ),
    )
}

fn row(level: Level, words: &str, fix: Option<String>) -> Finding {
    let display = nika_types::access::HarnessRuntime::lookup(SEAT).map_or(SEAT, |rt| rt.display);
    Finding {
        level,
        label: "runtime".to_owned(),
        detail: format!(
            "{SEAT} — {display} · `infer:` rides `codex exec` · {words} · `--access {SEAT}`"
        ),
        fix,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]

    use super::*;

    fn refused(witness: &str) -> Result<(u32, u32), InferGradeError> {
        Err(InferGradeError::Refused {
            witness: witness.to_owned(),
        })
    }

    fn runtime_row(detail: &str) -> Finding {
        Finding {
            level: Level::Ok,
            label: "runtime".to_owned(),
            detail: detail.to_owned(),
            fix: None,
        }
    }

    /// Every case of the four facts: the attestation is made only for this
    /// seat, with `codex` there and hosts allowed to start.
    #[test]
    fn the_route_is_asked_only_when_there_is_a_codex_to_ask() {
        for id in ["codex", "claude-code", "codex-acp", ""] {
            for product in [false, true] {
                for speaker in [false, true] {
                    for hosts_off in [false, true] {
                        let wanted = match (id, hosts_off, product, speaker) {
                            ("codex", false, true, _) => Ask::Attest,
                            ("codex", false, false, true) => Ask::NoProgram,
                            _ => Ask::Nothing,
                        };
                        assert_eq!(
                            Ask::of(id, product, speaker, hosts_off),
                            wanted,
                            "id={id} product={product} speaker={speaker} off={hosts_off}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn an_open_route_names_the_version_it_was_read_on() {
        let finding = told(&Ok((0, 174)), None);
        assert_eq!(finding.level, Level::Ok);
        assert_eq!(finding.label, "runtime");
        assert_eq!(
            finding.detail,
            "codex — Codex · `infer:` rides `codex exec` · open on codex-cli 0.174: its \
             measured tool-free profile was read back · `--access codex`"
        );
        assert_eq!(finding.fix, None);
    }

    #[test]
    fn a_refused_route_carries_the_runs_own_words_and_a_way_out() {
        let witness = "codex-cli 0.175 has no measured pre-execution empty-tools profile \
                       (measured on 0.160, 0.162, 0.174); tool disabling is not attested for \
                       this version, so no prompt is sent; no provider fallback";
        let finding = told(&refused(witness), None);
        assert_eq!(finding.level, Level::Warn);
        assert!(
            finding.detail.contains(&format!("refused: {witness}")),
            "{}",
            finding.detail
        );
        assert!(
            finding
                .detail
                .starts_with("codex — Codex · `infer:` rides `codex exec` · "),
            "{}",
            finding.detail
        );
        let fix = finding
            .fix
            .as_deref()
            .expect("a refused route has a way out");
        assert!(fix.contains("another access"), "{fix}");
    }

    /// The seat's other route, when this machine would admit it, comes before the repair of the
    /// refused one, which stays.
    #[test]
    fn a_refused_route_names_the_other_one_before_its_own_repair() {
        let refusal = refused("codex-cli 0.175 is not measured");
        let repair = "or install a codex-cli minor the refusal names as measured";
        for (way, fix) in [
            (Some("write this"), format!("write this, {repair}")),
            (
                None,
                format!("give `infer:` tasks another access, {repair}"),
            ),
        ] {
            assert_eq!(told(&refusal, way).fix, Some(fix));
        }
    }

    /// A reading that was not made is unknown: never a warning about a
    /// route nobody judged, and never a way out of a refusal nobody gave.
    #[test]
    fn a_route_that_was_not_read_is_unknown_never_refused() {
        let unanswered = Err(InferGradeError::Unanswered {
            seat: "codex",
            detail: "spawn-time attestation of `codex`: `--version` did not answer in 30s"
                .to_owned(),
        });
        let finding = told(&unanswered, None);
        assert_eq!(finding.level, Level::Unknown);
        assert!(
            finding
                .detail
                .contains("not read: spawn-time attestation of `codex`: `--version` did not"),
            "{}",
            finding.detail
        );
        assert!(!finding.detail.contains("refused"), "{}", finding.detail);
        assert_eq!(finding.fix, None);
    }

    /// The binary's place on the machine is not the row's to show, and a
    /// reason never breaks the row in two.
    #[test]
    fn a_reason_shows_no_path_and_stays_on_one_line() {
        let finding = told(
            &refused(
                "spawn-time attestation of `/Users/someone/bin/codex`: the profile\nwas refused",
            ),
            None,
        );
        assert!(!finding.detail.contains("/Users"), "{}", finding.detail);
        assert!(!finding.detail.contains('\n'), "{}", finding.detail);
        assert!(
            finding.detail.contains("the profile was refused"),
            "{}",
            finding.detail
        );
    }

    /// The ACP route refuses without the application (« Codex is not installed »), so this row
    /// never sends a person there.
    #[test]
    fn a_seat_with_its_speaker_alone_is_told_the_route_has_no_program() {
        let finding = no_program();
        assert_eq!(finding.level, Level::Warn);
        assert_eq!(
            finding.detail,
            "codex — Codex · `infer:` rides `codex exec` · no `codex` on PATH: the ACP speaker is \
             another program, and `infer:` does not ride it · `--access codex`"
        );
        assert_eq!(
            finding.fix.as_deref(),
            Some(
                "install Codex itself for `infer:` on this seat, or give those tasks another access"
            )
        );
    }

    #[test]
    fn the_route_row_sits_right_under_its_seats_row() {
        let runtime = vec![
            runtime_row("antigravity — a"),
            runtime_row("codex — b"),
            runtime_row("copilot — c"),
        ];
        let placed = under(runtime, 1, runtime_row("codex — route"));
        let details: Vec<&str> = placed.iter().map(|f| f.detail.as_str()).collect();
        assert_eq!(
            details,
            [
                "antigravity — a",
                "codex — b",
                "codex — route",
                "copilot — c"
            ]
        );
    }

    #[test]
    fn a_place_past_the_list_is_its_end() {
        let placed = under(
            vec![runtime_row("codex — b")],
            7,
            runtime_row("codex — route"),
        );
        let details: Vec<&str> = placed.iter().map(|f| f.detail.as_str()).collect();
        assert_eq!(details, ["codex — b", "codex — route"]);
    }
}
