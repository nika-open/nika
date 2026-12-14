// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The `cadence.*` codes `nika arm` and `nika check nika.yaml` refuse a
//! project file with (#2292), and the page `nika explain` gives each. The
//! codes are the grammar's own slugs (`CadenceErrorKind::spec_code`), never a
//! `NIKA-*` registry code; the cadence crate's tests hold every slug to a row.

/// Each row is the code, what it means and the fix.
const CADENCE_REFUSALS: &[(&str, &str, &str)] = &[
    (
        "cadence.grammar",
        "the project file does not parse, or carries a key the closed grammar does not know",
        "the message names the YAML fault or the known keys; fix the line it points at",
    ),
    (
        "cadence.identity",
        "`nika:` is missing, is not a kebab-case project name, or is the retired schema tag",
        "name the project (`nika: my-project`); the version lives in the `$schema` line",
    ),
    (
        "cadence.ceiling-non-positive",
        "the project's `ceiling:` is not a positive number",
        "write a positive number, for example `ceiling: 0.50`, or remove the key",
    ),
    (
        "cadence.deferred-key",
        "a beat carries `signature:` or `budget:`, which are not supported yet and are refused rather than ignored",
        "remove the key; `plafond:` is the ceiling of each firing",
    ),
    (
        "cadence.tz-missing",
        "a cadence has no time zone",
        "put the zone at the front of the expression: `TZ=<IANA zone> 0 9 * * 1`",
    ),
    (
        "cadence.tz-unknown",
        "the cadence's `TZ=` names a zone the embedded IANA database does not know",
        "use an IANA name, for example `TZ=Europe/Paris`",
    ),
    (
        "cadence.field-count",
        "a cron cadence does not have exactly five fields after its time zone",
        "write minute hour day-of-month month day-of-week, for example `TZ=Europe/Paris 0 9 * * 1`",
    ),
    (
        "cadence.field-syntax",
        "a cron field does not read (a bad token, a step under 1, `L` used with something else)",
        "the message names the field; use `*`, `*/n`, `a`, `a-b`, `a-b/n` or a comma-joined list",
    ),
    (
        "cadence.field-range",
        "a cron field value is outside its range, or a range runs backwards",
        "keep each value within its field's bounds (the message gives them), low bound first",
    ),
    (
        "cadence.dom-dow-or",
        "day-of-month and day-of-week are both restricted, so cron fires when either one matches",
        "restrict one side only: `* * * * 1` (every Monday) or `* * 1 * *` (every 1st)",
    ),
    (
        "cadence.date-impossible",
        "no day of the day-of-month field exists in the months asked for, so the beat would never fire",
        "check the day and month pair: April, June, September and November end on the 30th, February on the 29th",
    ),
    (
        "cadence.phrase-syntax",
        "a cadence written in the readable form does not read",
        "write `<French weekday> <H>h<MM>`, for example `TZ=Europe/Paris lundi 9h07`, or a cron expression",
    ),
    (
        "cadence.workflow-path",
        "a beat's `workflow:` is not a `*.nika` path relative to the project file",
        "write a relative path with no `..`, for example `workflow: audits/site-audit.nika`",
    ),
    (
        "cadence.duplicate-workflow",
        "the same workflow is armed twice, so which entry governs it would be a guess",
        "keep one entry per workflow",
    ),
    (
        "cadence.plafond-missing",
        "a beat has no `plafond:`, the ceiling of each firing, which has no default",
        "add `plafond:` with the most one firing may spend, for example `plafond: 0.35`",
    ),
    (
        "cadence.plafond-non-positive",
        "a beat's `plafond:` is not a positive number",
        "write a positive number, for example `plafond: 0.35`",
    ),
    (
        "cadence.manque-missing",
        "a beat has no `manqué:`, which says what a missed firing means and has no default",
        "add `manqué: rattraper`, `rattraper-une-fois`, `sauter` or `{ rattraper: N }`",
    ),
    (
        "cadence.apres-saut-misplaced",
        "`après_saut:` is set on a beat whose overlap policy is not `chevauchement: sauter`",
        "remove `après_saut:`, or set `chevauchement: sauter`",
    ),
    (
        "cadence.suspension-sans-raison",
        "a beat is suspended (`actif: false`) without `raison:`",
        "add `raison: \"…\"`, the reason this beat is suspended",
    ),
    (
        "cadence.suspension-sans-echeance",
        "a beat is suspended (`actif: false`) without `jusqu_au:`; a suspension needs an end date",
        "add `jusqu_au: <YYYY-MM-DD>`, the date the beat wakes up or is removed (`nika arm disarm <label>` shows the three keys of a suspension)",
    ),
    (
        "cadence.echeance-syntaxe",
        "a beat's `jusqu_au:` is not an ISO date",
        "write the date as `YYYY-MM-DD`, for example `jusqu_au: 2026-09-01`",
    ),
    (
        "cadence.tolerance-syntaxe",
        "a beat's `tolérance:` is not the (m,k)-firm form `m/k` with m ≤ k",
        "write it as `m/k`, for example `tolérance: 3/4`",
    ),
    (
        "cadence.decalage-inconnu",
        "a beat's `décalage:` is not `hash`, the one offset that exists",
        "write `décalage: hash`, or remove the key",
    ),
    (
        "cadence.input-name",
        "a key of a beat's `inputs:` cannot be passed as `--var KEY` (empty, or with `=`, whitespace or a control character)",
        "rename the input to a plain name the workflow declares",
    ),
];

/// The page `nika explain` gives a `cadence.*` code (#2292).
#[must_use]
pub fn cadence_refusal_help(code: &str) -> Option<String> {
    let (_, meaning, fix) = CADENCE_REFUSALS
        .iter()
        .find(|(known, _, _)| *known == code)?;
    Some(format!(
        "{code} · arm · a refusal of the project file's `arm:` beats (`nika arm`, `nika check nika.yaml`)\n\n  {meaning}.\n  fix: {fix}.\n"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_cadence_row_is_one_code_with_a_page_that_names_it() {
        let mut seen = std::collections::BTreeSet::new();
        for (code, meaning, fix) in CADENCE_REFUSALS {
            assert!(code.starts_with("cadence."), "{code}");
            assert!(seen.insert(*code), "{code} is listed twice");
            assert!(!meaning.is_empty() && !fix.is_empty(), "{code}");
            let page = cadence_refusal_help(code).expect("a listed code has a page");
            assert!(page.starts_with(&format!("{code} · arm · ")), "{page}");
            assert!(page.contains(&format!("fix: {fix}.")), "{page}");
        }
        assert_eq!(seen.len(), 24);
        assert_eq!(cadence_refusal_help("cadence.nope"), None);
        assert_eq!(cadence_refusal_help("NIKA-ARM-001"), None);
    }
}
