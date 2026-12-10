// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `nika consent …`: keep, list and revoke standing consent records (spec 10, standing
//! consent). A record is kept only by a person, at a terminal, after reading its card: only
//! a yes typed at the terminal ask to a confirm gate, in a run that completed in an unchanged
//! world, can be kept. An agent host in the environment, or no terminal, refuses the grant.
//! The person keeps it for the runs they start (`w`), or for those and the runs an agent
//! starts (`k`), where the record may admit agents.

use std::io::{BufRead, IsTerminal as _, Write};
use std::path::{Path, PathBuf};

use clap::Subcommand;
use nika_dap::consent::grant::{AgentsOffer, GrantAsk, GrantCard, GrantLeg, prepare};
use nika_dap::consent::{
    Agents, DEFAULT_AGENT_RUNS, Expiry, MOST_AGENT_RUNS, NOT_COVERED, Standing, StandingStores,
};
use nika_runtime::guard_ledger::GuardHome;

use super::VerbOutput;

/// What `nika consent --help` adds: the declarations who started a run is read from, what the
/// engine does with values it loads itself, and what an older engine does with a newer record.
pub const HELP: &str = "\
Who started a run is read from the declarations agent hosts make in its environment:
CLAUDECODE, CLAUDE_CODE_CHILD_SESSION, CODEX_THREAD_ID, CODEX_CI, CODEX_SANDBOX, GEMINI_CLI,
OPENCODE, AI_AGENT, COPILOT_CLI, CLINE_ACTIVE and CURSOR_AGENT name an agent; NIKA_SEAT names a
seat a run drives, and CI continuous integration unless CURSOR_AGENT is set beside it: no record
lets those runs through. Nika does not check a declaration. An env file that names one of them
is refused before anything fires, and a beat fired with --now takes no record.

After a downgrade to an engine that does not know a field of a record, every record stops
applying, and `nika consent list` and `nika consent revoke` fail until the newer engine is back.";

/// The key that keeps a record for the runs the operator starts.
const KEEP_OPERATOR: &str = "w";
/// The key that keeps a record for those and the runs an agent starts.
const KEEP_AGENTS: &str = "k";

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
        /// Where you keep it for agents too (`k`), the runs it lets through in any 24 hours
        /// without asking you, from 1 to 100.
        #[arg(
            long,
            value_name = "N",
            default_value_t = DEFAULT_AGENT_RUNS,
            value_parser = clap::value_parser!(u32).range(1..=i64::from(MOST_AGENT_RUNS))
        )]
        runs_per_day: u32,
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
            runs_per_day,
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
            let keep = (expiry, runs_per_day);
            grant(&root, &home, (&from, &gate), keep, &mut TerminalPerson)
        }
        ConsentAction::List => list(&root, &home),
        ConsentAction::Revoke { id } => revoke(&root, &home, &id),
    }
}

/// What the person chose at the card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Keep {
    /// Keep it for the runs the operator starts.
    Operator,
    /// Keep it for those and the runs an agent starts.
    Agents,
    /// Keep nothing.
    Nothing,
}

/// The question at the end of a run whose gate `gate` a person answered yes at this terminal:
/// what `nika consent grant --from <trace> --gate <gate>` asks, with its defaults (31 days, 20
/// runs a day for agents), and what came of it. `None` where no person is there to ask.
pub(crate) fn keep_after_the_run(trace: &Path, gate: &str) -> Option<String> {
    TerminalPerson.present().ok()?;
    let root = std::env::current_dir()
        .and_then(std::fs::canonicalize)
        .ok()?;
    let home = GuardHome::from_env()?;
    let asked = "keep this yes for later runs of the unchanged workflow?";
    let _ = writeln!(std::io::stderr(), "\n{asked}");
    let keep = (Expiry::Default, DEFAULT_AGENT_RUNS);
    let said = grant(&root, &home, (trace, gate), keep, &mut TerminalPerson);
    Some(said.text)
}

pub(crate) trait Person {
    /// Whether a person is there to ask: why not, when not.
    fn present(&self) -> Result<(), &'static str>;
    /// Show `card` and read the choice typed after it; `agents` says whether `k` is offered.
    fn choose(&mut self, card: &str, agents: bool) -> Keep;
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

    fn choose(&mut self, card: &str, agents: bool) -> Keep {
        let mut out = std::io::stderr().lock();
        // Attributes the run's own output left set are reset before the card.
        if write!(out, "\x1b[0m")
            .and_then(|()| writeln!(out, "{card}"))
            .is_err()
        {
            return Keep::Nothing;
        }
        // Only a key typed after the card shows counts: typeahead is discarded first.
        if nika_cli_host::lines::fresh_terminal(&mut out).is_err() {
            return Keep::Nothing;
        }
        let stdin = std::io::stdin();
        let mut input = stdin.lock();
        typed_choice(&mut input, &mut out, agents)
    }
}

/// Ask for the choice on `out`, read one line from `input`: `w` keeps the record for the runs
/// the operator starts, `k` for those and the runs an agent starts where `agents` offers it;
/// anything else keeps nothing.
pub(crate) fn typed_choice(input: &mut dyn BufRead, out: &mut dyn Write, agents: bool) -> Keep {
    let offer = if agents {
        "k keep, agents included   w keep, without agents Nika recognizes   Enter  do not keep"
    } else {
        "w keep, without agents Nika recognizes   Enter  do not keep"
    };
    if write!(out, "\n  {offer}: ")
        .and_then(|()| out.flush())
        .is_err()
    {
        return Keep::Nothing;
    }
    let mut line = String::new();
    if input.read_line(&mut line).is_err() {
        return Keep::Nothing;
    }
    match line.trim() {
        KEEP_OPERATOR => Keep::Operator,
        KEEP_AGENTS if agents => Keep::Agents,
        _ => Keep::Nothing,
    }
}

/// Keep the record `gate` of the run whose last leg is `from` with `expiry`, when `person` says
/// so, for the runs the operator starts or, where the person chooses agents, for those and at
/// most `runs` runs a day an agent starts.
pub(crate) fn grant(
    root: &Path,
    home: &GuardHome,
    (from, gate): (&Path, &str),
    (expiry, runs): (Expiry, u32),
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
    let offered = matches!(shown.agents, AgentsOffer::Offered(_));
    let choice = person.choose(&card_text(&shown, expires, runs), offered);
    if choice == Keep::Nothing {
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
    // The environment is read here, in the person's own process, after the choice.
    let grant = match (choice, &card.agents) {
        (Keep::Agents, AgentsOffer::Offered(names)) => {
            let digest = super::run::standing_env::digest(&key, names);
            grant.with_agents(Some(Agents::new(runs, names.clone(), digest)))
        }
        _ => grant,
    };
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
/// later runs do not check, what the record does not cover, the plain sentences the level calls
/// for, that only a person answers it, and last what keeping it for agents means, for at most
/// `runs` runs a day, or why it cannot be kept for them.
fn card_text(card: &GrantCard, expires_at_ms: Option<u64>, runs: u32) -> String {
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
    if card.programs {
        let _ = writeln!(
            text,
            "  it holds for the unchanged workflow; programs and fetched content may change"
        );
    }
    let _ = writeln!(text, "  keep a record only for a run you watched");
    let _ = write!(
        text,
        "  Only a person answers this. An AI agent presses Enter."
    );
    match &card.agents {
        AgentsOffer::Offered(names) => {
            let ceiling = card.ceiling_usd;
            let _ = write!(
                text,
                "\n  with k, an agent may start this workflow too, without anyone looking:\n    \
                 at most {runs} runs in any 24 hours pass without asking you, each capped at \
                 {ceiling} USD\n    past {runs}, every run you or an agent starts asks again, \
                 and Nika cannot check whether you or the agent answers\n    a run where one \
                 of these differs asks again: {}; PATH, and the TMPDIR, LANG, LC_ALL, TZ, USER \
                 and LOGNAME Nika passes to programs, are not bound",
                shown(&names.join(", "))
            );
        }
        AgentsOffer::NotOffered(why) => {
            let _ = write!(text, "\n  agents: not offered ({why})");
        }
        _ => {}
    }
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
    let now = now_ms();
    for (id, record, state) in kept {
        let agents = match record.agent_runs() {
            None => "agents: no".to_owned(),
            Some(limit) => match stores.counted(&id, now) {
                Ok(used) => format!("agents: yes, {used} of {limit} runs in the last 24 hours"),
                Err(_) => format!("agents: yes, at most {limit} runs a day"),
            },
        };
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
            "{id} · {} · gate `{}` · by {} · {} · ceiling {} USD · expires {} · {agents} · {state}",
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

    /// `w` keeps a record for the operator's runs, `k` for agents too where it is offered, and
    /// anything else keeps nothing.
    #[test]
    fn only_a_choice_the_offer_names_keeps_a_record() {
        let choose = |answer: &str, agents: bool| {
            let mut out = Vec::new();
            let keep = typed_choice(&mut answer.as_bytes(), &mut out, agents);
            (keep, String::from_utf8(out).unwrap())
        };
        let (keep, asked) = choose("k\n", true);
        assert_eq!(keep, Keep::Agents);
        assert_eq!(
            asked,
            "\n  k keep, agents included   w keep, without agents Nika recognizes   Enter  do not keep: "
        );
        let (keep, asked) = choose("w\n", false);
        assert_eq!(keep, Keep::Operator);
        assert_eq!(
            asked,
            "\n  w keep, without agents Nika recognizes   Enter  do not keep: "
        );
        assert_eq!(choose("w\n", true).0, Keep::Operator);
        assert_eq!(choose("k\n", false).0, Keep::Nothing, "k is not offered");
        for answer in ["\n", "", "y\n", "keep\n", "K\n", "W\n", "kw\n"] {
            assert_eq!(choose(answer, true).0, Keep::Nothing, "{answer:?}");
        }
    }

    fn card(agents: AgentsOffer, programs: bool) -> GrantCard {
        let level = nika_dap::consent::EffectLevel::SendsOut;
        let mut card = GrantCard::new("flows/report.nika", "send", level, 0.5);
        card.question = Some("send it?\u{1b}[8m".to_owned());
        card.programs = programs;
        card.agents = agents;
        card
    }

    /// The card escapes the workflow's text, says only a person answers it, and ends on what
    /// keeping it for agents means: the number, the ceiling, past it every run asks again, that
    /// Nika cannot check who answers, and what it binds but `PATH` and the programs' floor.
    #[test]
    fn the_card_ends_on_what_agents_may_do() {
        let names = vec!["HOME".to_owned(), "REPORT_HOOK".to_owned()];
        let text = card_text(&card(AgentsOffer::Offered(names), true), None, 20);
        assert!(text.contains("  it asked: send it?\\u{1b}[8m\n"), "{text}");
        assert!(!text.contains('\u{1b}'), "{text}");
        let tail = text
            .split_once("  it holds for the unchanged workflow")
            .unwrap()
            .1;
        assert_eq!(
            tail,
            "; programs and fetched content may change\n  \
             keep a record only for a run you watched\n  \
             Only a person answers this. An AI agent presses Enter.\n  \
             with k, an agent may start this workflow too, without anyone looking:\n    \
             at most 20 runs in any 24 hours pass without asking you, each capped at 0.5 USD\n    \
             past 20, every run you or an agent starts asks again, and Nika cannot check \
             whether you or the agent answers\n    \
             a run where one of these differs asks again: HOME, REPORT_HOOK; PATH, and the \
             TMPDIR, LANG, LC_ALL, TZ, USER and LOGNAME Nika passes to programs, are not bound"
        );
    }

    /// Where agents are not offered the card says why, last, and says nothing of programs a
    /// workflow does not launch.
    #[test]
    fn the_card_says_why_agents_are_not_offered() {
        let why = nika_dap::consent::grant::AgentsWithheld::StateInReach;
        let text = card_text(&card(AgentsOffer::NotOffered(why), false), None, 20);
        assert!(!text.contains("programs and fetched content"), "{text}");
        assert!(
            text.ends_with(
                "  Only a person answers this. An AI agent presses Enter.\n  \
                 agents: not offered (a file the run wrote lies inside what the workflow reads)"
            ),
            "{text}"
        );
    }

    /// The help names every declaration the engine reads.
    #[test]
    fn the_help_names_every_agent_host_declaration() {
        for marker in nika_cli_host::agent_host::AGENT_HOST_MARKERS {
            assert!(HELP.contains(marker), "{marker}");
        }
        assert!(HELP.contains("every record stops"));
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
            fn choose(&mut self, _: &str, _: bool) -> Keep {
                Keep::Nothing
            }
        }
        let home = std::env::temp_dir();
        let home = GuardHome::at(&home).unwrap();
        let out = grant(
            Path::new("/nonexistent"),
            &home,
            (Path::new("/nonexistent/t.ndjson"), "ship"),
            (Expiry::Default, DEFAULT_AGENT_RUNS),
            &mut Absent("a standing consent is kept only at a terminal"),
        );
        assert!(out.text.contains("only at a terminal"), "{}", out.text);
    }
}
