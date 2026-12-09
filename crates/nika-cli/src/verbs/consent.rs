// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `nika consent …`: keep, list and revoke standing consent records (spec 10, standing
//! consent). A record is kept only by a person, at a terminal, after reading its card: only
//! a yes typed at the terminal ask to a confirm gate, in a run that completed in an unchanged
//! world, can be kept. An agent host in the environment, or no terminal, refuses the grant.

use std::io::{BufRead, IsTerminal as _, Write};
use std::path::{Path, PathBuf};

use clap::Subcommand;
use nika_dap::consent::grant::{GrantAsk, GrantCard, GrantLeg, prepare};
use nika_dap::consent::{Expiry, NOT_COVERED, Standing, StandingStores};
use nika_runtime::guard_ledger::GuardHome;

use super::VerbOutput;

/// The word a person types to keep a record.
const KEEP: &str = "keep";

#[derive(Clone, Subcommand)]
pub enum ConsentAction {
    /// Keep the yes typed at a confirm gate as a standing consent record, after its card.
    /// Only a person at a terminal can keep one.
    Grant {
        /// The trace of the run's last leg, under this project's `.nika/traces`.
        #[arg(long, value_name = "TRACE")]
        from: PathBuf,
        /// The gate to keep the decision of.
        #[arg(long, value_name = "TASK")]
        gate: String,
        /// How long the record lasts (`45s`, `30m`, `12h`, `7d`); 31 days by default.
        #[arg(long, value_name = "DURATION", conflicts_with = "no_expiry")]
        expires_in: Option<String>,
        /// A record that never expires (refused from writes outside the project up).
        #[arg(long)]
        no_expiry: bool,
    },
    /// List this project's records and their state.
    List,
    /// Revoke a record by its id.
    Revoke {
        /// The record's id, as `nika consent list` shows it.
        id: String,
    },
}

/// Dispatch one consent action: the verb body behind `nika consent <action>`.
#[must_use]
pub fn run(action: ConsentAction) -> VerbOutput {
    // A grant asks for a person before it reads anything.
    if matches!(action, ConsentAction::Grant { .. })
        && let Err(why) = TerminalPerson.present()
    {
        return VerbOutput::file(format!("nika consent grant: {why}"));
    }
    let Ok(root) = std::env::current_dir().and_then(std::fs::canonicalize) else {
        return VerbOutput::env("nika consent: the current directory cannot be read".to_owned());
    };
    let Some(home) = GuardHome::from_env() else {
        return VerbOutput::env("nika consent: no home folder".to_owned());
    };
    match action {
        ConsentAction::Grant {
            from,
            gate,
            expires_in,
            no_expiry,
        } => {
            let expiry = match (expires_in, no_expiry) {
                (_, true) => Expiry::Never,
                (Some(text), false) => match duration_ms(&text) {
                    Some(ms) => Expiry::In(ms),
                    None => {
                        return VerbOutput::file(format!(
                            "nika consent grant: `{text}` is not a duration (45s, 30m, 12h, 7d)"
                        ));
                    }
                },
                (None, false) => Expiry::Default,
            };
            grant(&root, &home, (&from, &gate), expiry, &mut TerminalPerson)
        }
        ConsentAction::List => list(&root, &home),
        ConsentAction::Revoke { id } => revoke(&root, &home, &id),
    }
}

pub(crate) trait Person {
    /// Whether a person is there to ask: why not, when not.
    fn present(&self) -> Result<(), &'static str>;
    /// Show `card` and read the answer; `true` only for the word typed after it.
    fn keeps(&mut self, card: &str) -> bool;
}

/// The person at this process's terminal.
struct TerminalPerson;

impl Person for TerminalPerson {
    fn present(&self) -> Result<(), &'static str> {
        if !(std::io::stdin().is_terminal() && std::io::stderr().is_terminal()) {
            return Err("a standing consent is kept only at a terminal");
        }
        if nika_cli_host::agent_host::agent_host_marker().is_some() {
            return Err("an agent host runs this command: a standing consent is kept by a person");
        }
        Ok(())
    }

    fn keeps(&mut self, card: &str) -> bool {
        let mut out = std::io::stderr().lock();
        if writeln!(out, "{card}").is_err() {
            return false;
        }
        // Only a word typed after the card shows counts: typeahead is discarded first.
        if nika_cli_host::lines::fresh_terminal(&mut out).is_err() {
            return false;
        }
        let stdin = std::io::stdin();
        let mut input = stdin.lock();
        typed_keep(&mut input, &mut out)
    }
}

/// Ask for the word on `out`, read one line from `input`: `true` only for `keep`.
pub(crate) fn typed_keep(input: &mut dyn BufRead, out: &mut dyn Write) -> bool {
    let asked = write!(
        out,
        "\n  type `{KEEP}` to keep this record, anything else to leave: "
    )
    .and_then(|()| out.flush());
    if asked.is_err() {
        return false;
    }
    let mut line = String::new();
    input.read_line(&mut line).is_ok() && line.trim() == KEEP
}

/// Keep the record `gate` of the run whose last leg is `from`, when `person` says so.
pub(crate) fn grant(
    root: &Path,
    home: &GuardHome,
    (from, gate): (&Path, &str),
    expiry: Expiry,
    person: &mut dyn Person,
) -> VerbOutput {
    let refused =
        |why: &dyn std::fmt::Display| VerbOutput::file(format!("nika consent grant: {why}"));
    if let Err(why) = person.present() {
        return refused(&why);
    }
    let traces = root.join(nika_dap::store::TRACE_DIR);
    let (legs, tip) = match chain(&traces, from) {
        Ok(chain) => chain,
        Err(why) => return refused(&why),
    };
    // A grant reads the key a run made; it never makes one.
    let stores = match StandingStores::existing(root, home) {
        Ok(Some(stores)) => stores,
        Ok(None) => return refused(&"no run of this project took its world"),
        Err(error) => return VerbOutput::env(format!("nika consent grant: {error}")),
    };
    let key = match stores.existing_key() {
        Ok(Some(key)) => key,
        Ok(None) => return refused(&"no run of this project took its world"),
        Err(error) => return VerbOutput::env(format!("nika consent grant: {error}")),
    };
    let project = nika_runtime::config::project_root_fingerprint(root).unwrap_or_default();
    let operator = nika_runtime::compose::operator_identity();
    // A workflow that launches programs is opened to agents only where this machine confines
    // them (spec 10, standing consent (l)); every run checks it again.
    let confined = nika_runtime::sandbox_select::select_command_sandbox().is_confined();
    let asked = |now_ms| {
        let ask = GrantAsk::new(
            (&legs, tip),
            gate,
            (&traces, key),
            (&project, &operator),
            now_ms,
        )
        .with_confined(confined);
        prepare(&ask)
    };
    // The card shows the record that would be kept: a record refused is refused before it.
    let shown_at = now_ms();
    let (grant, shown) = match asked(shown_at) {
        Ok(prepared) => prepared,
        Err(why) => return refused(&why),
    };
    let expires = match grant.record(shown_at, expiry) {
        Ok(record) => record.expires_at_ms,
        Err(why) => return refused(&why),
    };
    if !person.keeps(&card_text(&shown, expires)) {
        return VerbOutput::ok("nothing kept".to_owned());
    }
    // The time the person took counts: the decision's day and the expiry run from now.
    let now = now_ms();
    let (grant, card) = match asked(now) {
        Ok(prepared) => prepared,
        Err(why) => return refused(&why),
    };
    if card != shown {
        return refused(&"the run's journal changed while its card was shown");
    }
    let record = match grant.record(now, expiry) {
        Ok(record) => record,
        Err(why) => return refused(&why),
    };
    match stores.grant(record) {
        Ok(id) => VerbOutput::ok(format!(
            "kept · record {id} · with the project in .nika/standing-consents and in your guard folder"
        )),
        Err(error) => refused(&error),
    }
}

/// Run text as a question or a card prints it: control and format characters written as code
/// points, and each line after the first behind a bar, so that it reads as the text's own.
pub(crate) fn shown(text: &str) -> String {
    let lines: Vec<_> = (text.trim_end().lines())
        .map(nika_display::render::escape_controls)
        .collect();
    lines.join("\n    | ")
}

/// The most state paths the card names one by one.
const STATE_SHOWN: usize = 20;

/// The card: the step and what it asked, the effect level, the expiry, the ceiling, the files
/// later runs do not check, what the record does not cover, and the plain sentences the level
/// calls for.
fn card_text(card: &GrantCard, expires_at_ms: Option<u64>) -> String {
    use std::fmt::Write as _;
    let mut text = String::new();
    let _ = writeln!(
        text,
        "standing consent · {} · gate `{}`",
        shown(&card.workflow),
        card.step
    );
    if let Some(question) = &card.question {
        let _ = writeln!(text, "  it asked: {}", shown(question));
    }
    let _ = writeln!(text, "  effect level: {}", card.level.said());
    let _ = writeln!(
        text,
        "  cost ceiling of every later run: {} USD",
        card.ceiling_usd
    );
    let _ = writeln!(text, "  expires: {}", when(expires_at_ms));
    if !card.state_paths.is_empty() {
        let _ = writeln!(
            text,
            "  later runs do not check these files (the run wrote them):"
        );
        for path in card.state_paths.iter().take(STATE_SHOWN) {
            let _ = writeln!(text, "    {}", shown(path));
        }
        let more = card.state_paths.len().saturating_sub(STATE_SHOWN);
        if more > 0 {
            let _ = writeln!(text, "    and {more} more");
        }
    }
    let _ = writeln!(text, "  not covered: {}", NOT_COVERED.join(" · "));
    if card.level >= nika_dap::consent::EffectLevel::SendsOut {
        let _ = writeln!(
            text,
            "  later runs will act at this gate without anyone looking"
        );
        let _ = writeln!(
            text,
            "  if the run reads private data, takes in outside content and can send it out, later runs do all three without anyone looking"
        );
    }
    let _ = write!(text, "  keep a record only for a run you watched");
    text
}

/// The legs of the run whose last leg is `from`, oldest first, each read and verified, and
/// whether no trace of this project continues `from`.
fn chain(traces: &Path, from: &Path) -> Result<(Vec<GrantLeg>, bool), &'static str> {
    let named = std::fs::canonicalize(from).map_err(|_| "the trace cannot be read")?;
    let folder = std::fs::canonicalize(traces).map_err(|_| "this project has no traces")?;
    if named.parent() != Some(folder.as_path()) {
        return Err("the trace is not one of this project's");
    }
    // A trace that cannot be read might continue the one named: nothing is granted then.
    let survey = nika_dap::store::survey(traces);
    let unreadable = (survey.skipped.iter())
        .any(|skip| matches!(skip.why, nika_dap::store::SkipWhy::Unreadable(_)));
    if !survey.dir_errors.is_empty() || unreadable {
        return Err("a trace of this project cannot be read");
    }
    let metas = survey.traces;
    let at = |path: &Path| {
        (metas.iter()).find(|meta| std::fs::canonicalize(&meta.path).ok().as_deref() == Some(path))
    };
    let last = at(&named).ok_or("the trace cannot be read")?;
    let tip =
        !(metas.iter()).any(|meta| meta.resumed_from.is_some() && meta.resumed_from == last.run_id);
    let mut chain = vec![last];
    while let Some(previous) = chain.last().and_then(|leg| leg.resumed_from.clone()) {
        let earlier = (metas.iter())
            .find(|meta| meta.run_id.as_deref() == Some(previous.as_str()))
            .ok_or("an earlier leg of the run is gone")?;
        if chain.len() > metas.len() {
            return Err("the run's legs form a loop");
        }
        chain.push(earlier);
    }
    chain.reverse();
    let candidates = nika_dap::seal::candidate_pubkeys(None).unwrap_or_default();
    let legs = (chain.iter())
        .map(|meta| leg_of(&meta.path, &candidates))
        .collect::<Result<Vec<_>, _>>()?;
    Ok((legs, tip))
}

/// One leg: its frames, and whether its chain walks intact under a seal a custody key verifies.
fn leg_of(path: &Path, candidates: &[(String, String)]) -> Result<GrantLeg, &'static str> {
    let raw = std::fs::read_to_string(path).map_err(|_| "a leg of the run cannot be read")?;
    let label = path.to_string_lossy();
    let events = nika_dap::recover::recover_events(&raw, &label)
        .map_err(|_| "a leg of the run cannot be read")?
        .events;
    let verified = match nika_dap::chain::walk(&raw) {
        nika_dap::chain::Verdict::Intact {
            events: count,
            head,
            ..
        } => {
            let report = nika_dap::anchor::tier::evaluate(
                &label, &raw, count, &head, false, true, None, candidates,
            );
            matches!(report.seal, nika_dap::anchor::tier::SealTier::Sealed(_))
        }
        _ => false,
    };
    Ok(GrantLeg::new(events, verified))
}

/// This project's records, each with its state.
fn list(root: &Path, home: &GuardHome) -> VerbOutput {
    use std::fmt::Write as _;
    let stores = match StandingStores::existing(root, home) {
        Ok(Some(stores)) => stores,
        Ok(None) => return VerbOutput::ok("no standing consent record".to_owned()),
        Err(error) => return VerbOutput::env(format!("nika consent list: {error}")),
    };
    let listed = match stores.list(now_ms()) {
        Ok(listed) => listed,
        Err(error) => return VerbOutput::env(format!("nika consent list: {error}")),
    };
    if listed.is_empty() {
        return VerbOutput::ok("no standing consent record".to_owned());
    }
    // A revoked record applies nowhere and was taken back on purpose: it is not listed.
    let kept: Vec<_> = (listed.into_iter())
        .filter(|(_, _, state)| *state != Standing::Revoked)
        .collect();
    if kept.is_empty() {
        return VerbOutput::ok("no standing consent record".to_owned());
    }
    let mut text = String::new();
    for (id, record, state) in kept {
        let state = match state {
            Standing::Live if ends_soon(&record) => {
                "live, ends within three days: revoke it, run again and keep the new yes to renew it"
            }
            Standing::Live => "live",
            Standing::AheadOfClock => "granted later than the clock says (applies nowhere)",
            Standing::Expired => "expired",
            Standing::CopiesDiffer => "copies differ (applies nowhere)",
            Standing::UnknownProof => "proved in a way this engine does not know (applies nowhere)",
            _ => "unknown format (applies nowhere)",
        };
        let _ = writeln!(
            text,
            "{id} · {} · gate `{}` · by {} · {} · ceiling {} USD · expires {} · {state}",
            shown(&record.workflow),
            record.step,
            record.operator,
            record.effect_level.said(),
            record.ceiling_usd,
            when(record.expires_at_ms),
        );
    }
    text.push_str("keep a record only for a run you watched");
    VerbOutput::ok(text)
}

/// Revoke the record `id`.
fn revoke(root: &Path, home: &GuardHome, id: &str) -> VerbOutput {
    let stores = match StandingStores::existing(root, home) {
        Ok(Some(stores)) => stores,
        Ok(None) => return VerbOutput::file(format!("nika consent revoke: no record {id}")),
        Err(error) => return VerbOutput::env(format!("nika consent revoke: {error}")),
    };
    match stores.revoke(id) {
        Ok(true) => VerbOutput::ok(format!("revoked · record {id}")),
        Ok(false) => VerbOutput::file(format!("nika consent revoke: no live record {id}")),
        Err(error) => VerbOutput::file(format!("nika consent revoke: {error}")),
    }
}

/// An expiry as a person reads it: its UTC instant, or `never`.
fn when(at_ms: Option<u64>) -> String {
    at_ms
        .and_then(|ms| i64::try_from(ms).ok())
        .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
        .map_or_else(|| "never".to_owned(), |at| at.to_string())
}

/// `45s`, `30m`, `12h` or `7d`, in milliseconds.
fn duration_ms(text: &str) -> Option<u64> {
    let units: [(&str, u64); 4] = [
        ("s", 1_000),
        ("m", 60_000),
        ("h", 3_600_000),
        ("d", 86_400_000),
    ];
    let (number, unit_ms) = (units.iter())
        .find_map(|(unit, ms)| text.strip_suffix(unit).map(|number| (number, *ms)))?;
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    number.parse::<u64>().ok()?.checked_mul(unit_ms)
}

/// Whether `record` expires within three days.
fn ends_soon(record: &nika_dap::consent::StandingRecord) -> bool {
    const SOON_SECONDS: u64 = 3 * 24 * 3600;
    (record.left_seconds(now_ms())).is_some_and(|left| left < SOON_SECONDS)
}

pub(crate) fn now_ms() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |since| {
        u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn only_the_word_typed_after_the_card_keeps_a_record() {
        let mut out = Vec::new();
        assert!(typed_keep(&mut "keep\n".as_bytes(), &mut out));
        assert!(String::from_utf8(out).unwrap().contains("type `keep`"));
        for answer in ["y\n", "yes\n", "KEEP\n", "\n", ""] {
            assert!(
                !typed_keep(&mut answer.as_bytes(), &mut Vec::new()),
                "{answer:?}"
            );
        }
    }

    #[test]
    fn run_text_prints_escaped_and_each_later_line_behind_a_bar() {
        assert_eq!(shown("ship été?\n"), "ship été?");
        assert_eq!(
            shown("go?\u{1b}[8m\n  effect level: reads only\rx"),
            "go?\\u{1b}[8m\n    |   effect level: reads only\\u{d}x"
        );
    }

    #[test]
    fn a_duration_reads_its_unit() {
        assert_eq!(duration_ms("45s"), Some(45_000));
        assert_eq!(duration_ms("30m"), Some(1_800_000));
        assert_eq!(duration_ms("12h"), Some(43_200_000));
        assert_eq!(duration_ms("7d"), Some(604_800_000));
        for bad in ["", "d", "7", "7w", "-1d", "1.5h", "7é", "é", "+7d"] {
            assert_eq!(duration_ms(bad), None, "{bad}");
        }
    }

    /// No terminal, or an agent host: refused before anything is read.
    #[test]
    fn a_grant_with_no_person_present_is_refused_first() {
        struct Absent(&'static str);
        impl Person for Absent {
            fn present(&self) -> Result<(), &'static str> {
                Err(self.0)
            }
            fn keeps(&mut self, _: &str) -> bool {
                false
            }
        }
        let home = std::env::temp_dir();
        let home = GuardHome::at(&home).unwrap();
        let out = grant(
            Path::new("/nonexistent"),
            &home,
            (Path::new("/nonexistent/t.ndjson"), "ship"),
            Expiry::Default,
            &mut Absent("a standing consent is kept only at a terminal"),
        );
        assert!(out.text.contains("only at a terminal"), "{}", out.text);
    }
}
