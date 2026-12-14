// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `&str → registry`, and the law pass. This file NEVER opens a file:
//! the L4 edge reads the bytes, this layer reads the text.
//!
//! Two-stage by design: [`parse_registry`] turns YAML into the raw
//! types (syntax) · [`validate`] applies the grammar LAWS (every
//! refusal named, every remedy taught). A registry that parses but
//! breaks a law is a findings list, never a panic and never a guess.

use crate::cron::parse_cron_fields;
use crate::error::{CadenceError, CadenceErrorKind};
use crate::next::bundled_tz;
use crate::phrase::parse_readable;
use crate::registry::{ArmRegistry, Beat, Cadence, Overlap};

/// Parse the registry text (syntax only — the laws live in
/// [`validate`]). A closed grammar: an unknown key fails here
/// (`deny_unknown_fields`), and the message names what is known.
///
/// # Errors
/// A [`CadenceErrorKind::Grammar`] refusal carrying the YAML diagnostic.
pub fn parse_registry(text: &str) -> Result<ArmRegistry, CadenceError> {
    serde_yaml_bw::from_str(text).map_err(|e| {
        CadenceError::file(
            CadenceErrorKind::Grammar,
            format!("the project file does not parse · {e}"),
            "the grammar is closed; the known keys are nika · ceiling · arm (workflow · cadence · où · plafond · manqué · chevauchement · après_saut · actif · raison · jusqu_au · tolérance · décalage · par · inputs)",
        )
    })
}

/// Apply every round-1 law. An empty walk IS the green verdict.
/// (FCI-014: an iterator, not a Vec.)
pub fn validate(registry: &ArmRegistry) -> impl Iterator<Item = CadenceError> {
    let mut faults = Vec::new();
    if ArmRegistry::is_retired_tag(&registry.nika) {
        faults.push(CadenceError::file(
            CadenceErrorKind::Identity,
            format!(
                "nika: {} · this is the retired schema tag, not a project name",
                registry.nika
            ),
            "name the project (`nika: my-project`); the version lives in the `$schema` line",
        ));
    } else if !ArmRegistry::is_kebab_id(&registry.nika) {
        faults.push(CadenceError::file(
            CadenceErrorKind::Identity,
            format!(
                "nika: {} · a project name is kebab-case (`^[a-z][a-z0-9-]*$`)",
                registry.nika
            ),
            "name the project (`nika: my-project`), the same grammar as a workflow's `nika:`",
        ));
    }
    if let Some(ceiling) = registry.ceiling
        && !(ceiling > 0.0 && ceiling.is_finite())
    {
        faults.push(CadenceError::file(
            CadenceErrorKind::CeilingNonPositive,
            format!("ceiling: {ceiling} · a ceiling is a positive number"),
            "ceiling: 0.50 (the default ceiling of every run of this project)",
        ));
    }
    // `traces:` and `registry:` are NOT judged here — they are the project
    // reader's rungs (`nika_vocab::project`), admitted opaque by the
    // grammar so the two readers of one file never disagree about a key
    // only one of them owns.
    let mut seen: Vec<&str> = Vec::new();
    for beat in registry.beats() {
        validate_beat(beat, &mut faults);
        if seen.contains(&beat.workflow.as_str()) {
            faults.push(CadenceError::beat(
                &beat.workflow,
                CadenceErrorKind::DuplicateWorkflow,
                "workflow armed twice: which entry governs it would be a guess",
                "keep one entry per workflow",
            ));
        }
        seen.push(&beat.workflow);
    }
    faults.into_iter()
}

/// One beat against the laws — the two REQUIRED fields refuse by name,
/// the conditional fields refuse their broken condition.
fn validate_beat(beat: &Beat, faults: &mut Vec<CadenceError>) {
    let w = beat.workflow.as_str();
    // The path's SHAPE is judged here — the law says « relatif au
    // registre »: no absolute prefix, no `..` segment, a real basename
    // before the `.nika` suffix. Existence is the L4 edge's.
    if !valid_workflow_path(w) {
        faults.push(CadenceError::beat(
            w,
            CadenceErrorKind::WorkflowPath,
            "workflow: · a `*.nika` path relative to the project file (not absolute, no `..`, a real file name)",
            "workflow: audits/site-audit.nika (the path starts at the folder of the project file)",
        ));
    }
    if let Err(fault) = Cadence::parse(&beat.cadence) {
        faults.push(fault.on_beat(w));
    }
    match beat.plafond {
        None => faults.push(CadenceError::beat(
            w,
            CadenceErrorKind::PlafondMissing,
            "plafond: missing · it is required and has no default: choosing it for you would choose who pays",
            "plafond: 0.35 (the ceiling of each firing: a firing over it is refused before it spends)",
        )),
        Some(p) if !(p > 0.0 && p.is_finite()) => faults.push(CadenceError::beat(
            w,
            CadenceErrorKind::PlafondNonPositive,
            format!("plafond: {p} · a ceiling is a positive number"),
            "plafond: 0.35",
        )),
        Some(_) => {}
    }
    if beat.manque.is_none() {
        faults.push(CadenceError::beat(
            w,
            CadenceErrorKind::ManqueMissing,
            "manqué: missing · it is required and has no default: a `rattraper` default would spend what nobody asked for, a `sauter` default would lose a result without a word",
            "manqué: rattraper · rattraper-une-fois · sauter (you say what a missed firing means)",
        ));
    }
    validate_beat_guards(beat, faults);
    validate_beat_inputs(beat, faults);
}

/// The input KEY law (#1370): a key is the `--var KEY` the run edge
/// re-spells as `KEY=VALUE` and splits at the first `=` after trimming —
/// an empty key, a key carrying `=`, whitespace or a control character
/// cannot round-trip through that door. The membership judgment
/// (declared by the workflow or not) is the fire edge's: this grammar
/// never opens the workflow file.
fn validate_beat_inputs(beat: &Beat, faults: &mut Vec<CadenceError>) {
    for key in beat.inputs.keys() {
        if key.is_empty()
            || key.contains('=')
            || key.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            faults.push(CadenceError::beat(
                &beat.workflow,
                CadenceErrorKind::InputName,
                format!(
                    "inputs: `{key}` · a key is the `--var KEY` — non-empty, no `=`, no whitespace"
                ),
                "inputs: { tenant: acme } — the workflow's declared input name, as `${{ inputs.tenant }}` reads it",
            ));
        }
    }
}

/// The conditional laws of one beat — each refuses its own broken
/// condition (the ratchet's 100-line cap splits them from the
/// required-fields pass above, and the split reads better anyway).
fn validate_beat_guards(beat: &Beat, faults: &mut Vec<CadenceError>) {
    let w = beat.workflow.as_str();
    if beat.apres_saut.is_some() && beat.chevauchement.is_some_and(|o| o != Overlap::Sauter) {
        faults.push(CadenceError::beat(
            w,
            CadenceErrorKind::ApresSautMisplaced,
            "après_saut: only applies under `chevauchement: sauter`",
            "remove it, or set `chevauchement: sauter`",
        ));
    }
    if beat.actif == Some(false) {
        if beat.raison.is_none() {
            faults.push(CadenceError::beat(
                w,
                CadenceErrorKind::SuspensionSansRaison,
                "actif: false without raison: · a suspended beat says why",
                "raison: \"…\" (why this beat is suspended)",
            ));
        }
        if beat.jusqu_au.is_none() {
            faults.push(CadenceError::beat(
                w,
                CadenceErrorKind::SuspensionSansEcheance,
                "actif: false without jusqu_au: · a suspension with no end date is a beat forgotten",
                "jusqu_au: 2026-09-01 (the date this beat wakes up or is removed)",
            ));
        }
    }
    if let Some(date) = &beat.jusqu_au
        && date.parse::<jiff::civil::Date>().is_err()
    {
        faults.push(CadenceError::beat(
            w,
            CadenceErrorKind::EcheanceSyntaxe,
            format!("jusqu_au: `{date}` · an ISO date (YYYY-MM-DD), nothing else"),
            "jusqu_au: 2026-09-01",
        ));
    }
    if let Some(tol) = &beat.tolerance
        && !valid_tolerance(tol)
    {
        faults.push(CadenceError::beat(
            w,
            CadenceErrorKind::ToleranceSyntaxe,
            format!("tolérance: `{tol}` · the (m,k)-firm form is `m/k` with m ≤ k"),
            "tolérance: 3/4 (beyond it, the skips are an outage)",
        ));
    }
    if let Some(dec) = &beat.decalage
        && dec != "hash"
    {
        faults.push(CadenceError::beat(
            w,
            CadenceErrorKind::DecalageInconnu,
            format!("décalage: `{dec}` · only `hash` exists (deterministic, derived from the path)"),
            "décalage: hash (a laptop that sleeps does not move it, like systemd's RandomizedOffsetSec)",
        ));
    }
    if beat.signature.is_some() {
        faults.push(CadenceError::beat(
            w,
            CadenceErrorKind::DeferredKey,
            "signature: · a beat signature is not verified yet, so it is refused rather than claimed",
            "remove it for now",
        ));
    }
    if beat.budget.is_some() {
        faults.push(CadenceError::beat(
            w,
            CadenceErrorKind::DeferredKey,
            "budget: · a quota per time window does not exist yet",
            "remove it; plafond: (per firing) is the ceiling that exists",
        ));
    }
}

pub(crate) fn valid_tolerance(text: &str) -> bool {
    match text.split_once('/') {
        Some((m, k)) => match (m.parse::<u8>(), k.parse::<u8>()) {
            (Ok(m), Ok(k)) => m >= 1 && m <= k,
            _ => false,
        },
        None => false,
    }
}

pub(crate) fn valid_workflow_path(path: &str) -> bool {
    !path.is_empty()
        && nika_source::is_canonical_program_path(path)
        && !path.starts_with('/')
        && !path.contains(':')
        && !path.contains('\\')
        && !path.split('/').any(|segment| segment == "..")
}

impl Cadence {
    /// Parse a `cadence:` expression. The zone lives IN the expression
    /// (`TZ=…` prefix) for every scheduled form — a TZ-less cadence is
    /// refused by name (scar #1 is closed by the form, not vigilance).
    ///
    /// # Errors
    /// A [`CadenceError`] naming the law and the fix — and, when the
    /// refusal was born on authored text, carrying the byte span of the
    /// faulty token (the painter's data, the `CelError` precedent).
    pub fn parse(raw: &str) -> Result<Self, CadenceError> {
        let text = raw.trim();
        let lead = raw.len() - raw.trim_start().len(); // spans rebase on RAW input
        if text.eq_ignore_ascii_case("on-webhook") {
            return Ok(Self::Webhook);
        }
        let (tz, rest) = split_tz(text, lead)?;
        let base = lead + text.len() - rest.len();
        let tokens: Vec<&str> = rest.split_whitespace().collect();
        // The anchored interval (`every 2 weeks from 2026-10-05 09:00`):
        // an attempted form (any case) earns the form's own refusals.
        if tokens
            .first()
            .is_some_and(|word| word.eq_ignore_ascii_case("every"))
        {
            let spans = token_spans(rest, base);
            let (anchor, weeks) = crate::every::parse(&tokens, &spans, (base, lead + text.len()))?;
            return Ok(Self::Every { tz, anchor, weeks });
        }
        if let Some(spec) = parse_readable(&tokens) {
            return Ok(Self::Cron { tz, spec });
        }
        // An attempted readable form earns its OWN refusal — preaching
        // the cron syntax at a French sentence is the refusal-trompeur
        // class this grammar exists to kill.
        if tokens.len() == 2 && looks_readable(tokens[0], tokens[1]) {
            let spans = token_spans(rest, base);
            let faulty = if weekday_fr_lenient(tokens[0]) {
                spans.get(1).copied()
            } else {
                spans.first().copied()
            };
            return Err(CadenceError::file(
                CadenceErrorKind::PhraseSyntax,
                format!(
                    "cadence `{text}` · the readable form is `<French weekday> <H>h<MM>` (the weekday in lowercase, the minutes in 2 digits)"
                ),
                "for example `TZ=Europe/Paris lundi 9h07`; any other form is read as cron",
            )
            .with_span(faulty.unwrap_or((base, lead + text.len()))));
        }
        // The field count is the TYPE — scar #6 belongs to the compiler,
        // not to a discipline: five tokens ride one array, and a sixth
        // field cannot call the field parser at all.
        let spans = token_spans(rest, base);
        let fields: &[&str; 5] = match tokens.as_slice().try_into() {
            Ok(f) => f,
            Err(_) => {
                return Err(CadenceError::file(
                    CadenceErrorKind::FieldCount,
                    format!(
                        "cadence `{text}` · {} fields instead of 5",
                        tokens.len()
                    ),
                    "cron = minute hour day-of-month month day-of-week, for example `TZ=Europe/Paris 0 9 * * 1`",
                )
                .with_span((base, lead + text.len())));
            }
        };
        let spec = parse_cron_fields(fields).map_err(|e| attach_field_span(e, &spans))?;
        Ok(Self::Cron { tz, spec })
    }
}

/// Does this pair of tokens look like an ATTEMPTED readable form (a
/// French weekday — case forgiven — or an `HhMM` shape) ?
fn looks_readable(jour: &str, heure: &str) -> bool {
    weekday_fr_lenient(jour) || heure.contains('h')
}

/// The French weekday, case-insensitive (an attempted form is named even
/// when the case betrays it — the refusal teaches the exact form).
fn weekday_fr_lenient(jour: &str) -> bool {
    [
        "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche",
    ]
    .iter()
    .any(|name| jour.eq_ignore_ascii_case(name))
}

/// Byte spans of the whitespace-separated tokens of `rest`, rebased on
/// the full cadence expression (`base`).
fn token_spans(rest: &str, base: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for (i, c) in rest.char_indices() {
        if c.is_whitespace() {
            if let Some(s) = start.take() {
                out.push((base + s, base + i));
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(s) = start {
        out.push((base + s, base + rest.len()));
    }
    out
}

/// Attach the faulty token's byte span to a field-born error (the label
/// rides the error from its birth in `parse_field`). A `dom`+`dow`
/// refusal paints the pair.
fn attach_field_span(err: CadenceError, spans: &[(usize, usize)]) -> CadenceError {
    const FIELDS: [&str; 5] = ["minute", "hour", "day-of-month", "month", "day-of-week"];
    if err.kind() == CadenceErrorKind::DomDowOr && spans.len() == 5 {
        return err.with_span((spans[2].0, spans[4].1));
    }
    let Some(label) = err.field() else {
        return err;
    };
    match FIELDS
        .iter()
        .position(|f| f == &label)
        .and_then(|i| spans.get(i))
    {
        Some(&(a, b)) => err.with_span((a, b)),
        None => err,
    }
}

/// Detach the `TZ=<iana>` prefix — REQUIRED for every scheduled form.
/// `lead` is the raw-input trim offset so spans paint the raw text.
fn split_tz(text: &str, lead: usize) -> Result<(String, &str), CadenceError> {
    match text.split_once(char::is_whitespace) {
        Some((head, rest)) if head.starts_with("TZ=") => {
            let name = &head[3..];
            if bundled_tz(name).is_none() {
                return Err(CadenceError::file(
                    CadenceErrorKind::TzUnknown,
                    format!("cadence `{text}` · the time zone `{name}` is not in the embedded IANA database"),
                    "an IANA name, for example `TZ=Europe/Paris …` (the database is fixed at build time; the system's is never read)",
                )
                .with_span((lead + 3, lead + head.len())));
            }
            let rest = rest.trim_start();
            if rest.is_empty() {
                return Err(CadenceError::file(
                    CadenceErrorKind::FieldCount,
                    format!("cadence `{text}` · the time zone is there; the 5 cron fields are missing"),
                    "cron = minute hour day-of-month month day-of-week, for example `TZ=Europe/Paris 0 9 * * 1`",
                )
                .with_span((lead + head.len(), lead + text.len())));
            }
            Ok((name.to_owned(), rest))
        }
        _ if text.starts_with("TZ=") => Err(CadenceError::file(
            CadenceErrorKind::FieldCount,
            format!("cadence `{text}` · the time zone is there; the 5 cron fields are missing"),
            "cron = minute hour day-of-month month day-of-week, for example `TZ=Europe/Paris 0 9 * * 1`",
        )
        .with_span((lead, lead + text.len()))),
        _ => Err(CadenceError::file(
            CadenceErrorKind::TzMissing,
            format!(
                "cadence `{text}` has no time zone; include it in the expression: `TZ=<IANA zone> {text}`"
            ),
            "Prefix the cadence with `TZ=<IANA zone>`, for example `TZ=Europe/Paris 0 9 * * 1`; only `on-webhook` omits a time zone",
        )
        .with_span((lead, lead + text.len()))),
    }
}
