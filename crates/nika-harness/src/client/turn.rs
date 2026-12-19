// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What an agent turn's frames say beyond its text on the agent path (a one-shot completion
//! profile keeps its own stricter judgment and reads none of this): where each message of the
//! turn starts, the adapter's usage reports, and the model it reports having answered with,
//! judged against an exact selection. Each turn of a conversation kept across turns
//! (`conversation.rs`) places its messages by the same rule and publishes its answer chunks the
//! same way (`Messages`); it holds no text, so `MAX_TURN_TEXT` is not its bound, and it reads
//! none of the rest.
//!
//! - A message starts at the turn's first chunk, at the first chunk after a `tool_call`, and at
//!   a chunk whose `messageId` the current message does not carry: another id, or an id after
//!   chunks that carried none. A chunk without an id stays in the current message, so a notice
//!   an adapter sends without one after the answer never replaces it as the last message. With
//!   no signal the whole text is one message. The outcome keeps the whole text and names the
//!   last message that is not blank.
//! - In the whole text a message stands on a line of its own: a line break (`\n`) is placed
//!   before a message that follows text, unless that text already ends with one (`\n`, which
//!   ends `\r\n` too) or the message starts with one (`\n` or `\r\n`). The chunks of one message
//!   are joined with nothing between them. The line break is text the turn holds, so it counts
//!   toward `MAX_TURN_TEXT`; it is published with the chunk it sets apart, so the published
//!   chunks join into the whole text, and the last message starts after it: Nika's line break
//!   is never part of the last message, while one the agent sent at its start is.
//! - The latest `usage_update` holds: its context and its cost replace the earlier ones, so an
//!   update without a cost clears it and no old value is shown as current.
//! - The model a `usage_update` names is the turn's attested model. Under a selection the
//!   client applied, a reported model that is demonstrably another model than the confirmed one
//!   is recorded as the route moving the model during the turn, which an exact selection refuses
//!   (`HarnessSelection::moved_refusal`) and a model the client only held does not; a spelling
//!   the rule cannot place is only recorded.
//! - A turn whose prompt went out and failed asked the seat, at a cost no one reported (the
//!   adapter may have failed before its model answered): before its error, the stream carries
//!   `HarnessEvent::TurnFailed` with what the turn left, closed by the same rule as a completed
//!   turn but with no stop reason. Its counts are those the prompt result reported beside the
//!   failure (claude-agent-acp sends `usage` with a session failure) or carried when it was
//!   refused on its stop reason or its shape, and none when the turn failed otherwise: an error
//!   answer, a refusal on the way, a transport that died. A failure before the prompt went
//!   out sends no such beat. For a lost sign-in (`client::signed_out`) the rule is: a lost
//!   sign-in counts no call unless the seat reported output with it
//!   (`TokenUsage::shows_output`); then it keeps its counts and counts one call, so the beat is
//!   sent with them, and otherwise no such beat is sent.

use nika_kernel::ai::harness::{
    AdapterReport, HarnessContext, HarnessCostEstimate, HarnessError, HarnessEvent, HarnessOutcome,
    ModelProvenance, TokenUsage,
};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};

use super::Driver;
use crate::wire;

/// The most text one agent turn may carry: past it the turn is refused before more is held,
/// as the one-shot profile refuses past its own bound (`authoring::acp::MAX_ANSWER`).
pub(super) const MAX_TURN_TEXT: usize = 4 * 1024 * 1024;

/// What the whole text of an agent turn holds between two of its messages: one line break.
const BREAK: char = '\n';

/// One session's turn facts beyond its text: the message boundaries and the attested model of
/// the turn in flight, and the session's latest context and cost.
#[derive(Debug, Default)]
pub(super) struct TurnLedger {
    /// Where each message of the turn starts in its text, in order, each with where the text
    /// before it ends: before the line break that sets it apart, when one does.
    starts: Vec<(usize, usize)>,
    /// The `messageId` of the current message, when its first chunk carried one.
    current_id: Option<String>,
    /// A `tool_call` arrived since the turn's previous chunk.
    tool_since: bool,
    /// The model the adapter reported for its last answer during this turn.
    attested: Option<String>,
    /// The session's context occupancy, as the latest `usage_update` gave it.
    context: Option<HarnessContext>,
    /// The session's cumulative cost estimate, as the latest `usage_update` gave it.
    cost: Option<HarnessCostEstimate>,
    /// The notices the adapter sent since the previous turn closed (`notice.rs`).
    notices: u32,
    /// The session `session/new` opened, once it answered: the one a notice must name.
    session: Option<String>,
    /// The counts a prompt result reported beside a failure of its turn, kept for the failed
    /// turn's beat.
    failed_counts: Option<TokenUsage>,
}

/// What the rule that sets the messages of an agent turn apart reads of the turn before its next
/// chunk. The agent path's [`TurnLedger`] and a conversation's [`Messages`] both judge by it, so
/// a turn's messages start, and its line breaks stand, at the same places on both.
#[derive(Debug, Clone, Copy)]
struct Before<'a> {
    /// A message of the turn started: it took a chunk that is not empty.
    started: bool,
    /// A `tool_call` arrived since the turn's previous chunk.
    tool_since: bool,
    /// The `messageId` of the current message, when its first chunk carried one.
    current_id: Option<&'a str>,
}

impl Before<'_> {
    /// Whether a chunk of `text` carrying `id` starts a message: at the turn's first chunk,
    /// after a tool call, and when it carries a `messageId` the current message does not
    /// (another id, or an id after chunks that carried none). A chunk without an id stays in
    /// the current message, and an empty chunk starts nothing.
    fn opens(self, text: &str, id: Option<&str>) -> bool {
        !text.is_empty()
            && (!self.started
                || self.tool_since
                || id.is_some_and(|now| self.current_id != Some(now)))
    }

    /// Whether a chunk of `text` carrying `id` is set apart by a line break when the turn's text
    /// before it leaves its last line `open` ([`open_line`]): it starts a message, and it does
    /// not start with a line break itself (`\n` or `\r\n`).
    fn apart(self, open: bool, text: &str, id: Option<&str>) -> bool {
        open && !text.starts_with(BREAK) && !text.starts_with("\r\n") && self.opens(text, id)
    }
}

/// Whether a turn's `text` so far leaves its last line open: it is not empty and does not end
/// with a line break (`\n`, which ends `\r\n` too).
fn open_line(text: &str) -> bool {
    !text.is_empty() && !text.ends_with(BREAK)
}

impl TurnLedger {
    /// What the rule reads of the turn in flight before its next chunk.
    fn before(&self) -> Before<'_> {
        Before {
            started: !self.starts.is_empty(),
            tool_since: self.tool_since,
            current_id: self.current_id.as_deref(),
        }
    }

    /// Whether a chunk of `text` carrying `id` starts a message ([`Before::opens`]).
    fn opens(&self, text: &str, id: Option<&str>) -> bool {
        self.before().opens(text, id)
    }

    /// Whether a chunk of `text` carrying `id`, after the turn's `held` text, is set apart by a
    /// line break ([`Before::apart`]).
    fn apart(&self, held: &str, text: &str, id: Option<&str>) -> bool {
        self.before().apart(open_line(held), text, id)
    }

    /// A chunk of `text` is appended to the turn's `held` bytes of text, after the `gap` bytes
    /// of the line break that sets it apart when it has one ([`Self::apart`]): a message it
    /// starts ([`Self::opens`]) starts after that line break. An empty chunk changes nothing.
    fn chunk(&mut self, held: usize, gap: usize, text: &str, id: Option<String>) {
        if text.is_empty() {
            return;
        }
        if self.opens(text, id.as_deref()) {
            self.starts.push((held.saturating_add(gap), held));
            self.current_id = id;
        }
        self.tool_since = false;
    }

    /// The turn's last message that is not blank, when it is not the whole `text`: no line
    /// break Nika placed around it is part of it, while a line break of the agent's own at its
    /// start is.
    fn last_message(&self, text: &str) -> Option<String> {
        let mut end = text.len();
        for &(start, before) in self.starts.iter().rev() {
            let message = text.get(start..end)?;
            if !message.trim().is_empty() {
                return (message.len() < text.len()).then(|| message.to_owned());
            }
            end = before;
        }
        None
    }

    /// Take in one `usage_update`; the model it names, if any.
    fn report(&mut self, report: wire::UsageReport) -> Option<String> {
        self.context = report.context;
        self.cost = report.cost;
        if report.model.is_some() {
            self.attested.clone_from(&report.model);
        }
        report.model
    }

    /// One more notice for the turn in flight: how many it has received, this one included.
    /// A notice is no chunk: it starts, ends and splits no message.
    pub(super) fn notice(&mut self) -> u32 {
        self.notices = self.notices.saturating_add(1);
        self.notices
    }

    /// The counts the prompt result of a turn that fails reported, kept for its beat.
    pub(super) fn counted(&mut self, usage: Option<TokenUsage>) {
        self.failed_counts = usage;
    }

    /// The session `session/new` opened: from now on a notice naming another is not ours.
    pub(super) fn opened(&mut self, session: &str) {
        self.session = Some(session.to_owned());
    }

    /// Whether a notice that names `session` is this session's: it names the opened session,
    /// or it arrives before `session/new` answered, when no id can be known yet and the adapter
    /// spawned for this session holds no other.
    pub(super) fn ours(&self, session: Option<&str>) -> bool {
        (self.session.as_deref()).is_none_or(|opened| session == Some(opened))
    }

    /// Close the turn into `outcome`: its last message, the token counts its prompt result
    /// reported, the session's latest context and cost, the model the adapter reported for
    /// the turn, which replaces the configured one as the observed model with its own
    /// provenance (the configured one stays in the selection), and its count of notices.
    fn close_into(&mut self, outcome: &mut HarnessOutcome, usage: Option<TokenUsage>) {
        outcome.last_message = self.last_message(&outcome.output);
        outcome.notices = std::mem::take(&mut self.notices);
        outcome.usage_source = usage.as_ref().map(|_| AdapterReport::PromptResult);
        outcome.usage = usage;
        outcome.context = self.context;
        outcome.cost_estimate.clone_from(&self.cost);
        if let Some(model) = self.attested.take() {
            outcome.observed_model = Some(model);
            outcome.observed_model_source = Some(ModelProvenance::AdapterUsageUpdate);
        }
        self.starts.clear();
        self.current_id = None;
        self.tool_since = false;
    }
}

/// Where the messages of one turn of a conversation start (`conversation.rs`). A conversation
/// keeps none of its turns' text, so this keeps what the rule reads of it instead ([`Before`]):
/// whether the turn holds text and leaves its last line open, the current `messageId` and a tool
/// call since the previous chunk. Each turn starts with its own, empty.
#[derive(Debug, Default)]
pub(super) struct Messages {
    /// The turn took a chunk that is not empty: a message started, and the turn holds text.
    started: bool,
    /// The turn's text so far leaves its last line open ([`open_line`]).
    open: bool,
    /// The `messageId` of the current message, when its first chunk carried one.
    current_id: Option<String>,
    /// A `tool_call` arrived since the turn's previous chunk.
    tool_since: bool,
}

impl Messages {
    /// A `tool_call` arrived: the next chunk that is not empty starts a message.
    pub(super) fn tool_call(&mut self) {
        self.tool_since = true;
    }

    /// An answer chunk of `text` carrying `id`, as the turn publishes it: as sent, after the line
    /// break that sets it apart when it starts a message after text that leaves its last line
    /// open ([`Before::apart`]), so the published chunks join into the turn's whole text as the
    /// agent path holds it. An empty chunk changes nothing and is published as sent.
    pub(super) fn chunk(&mut self, mut text: String, id: Option<String>) -> String {
        if text.is_empty() {
            return text;
        }
        let before = Before {
            started: self.started,
            tool_since: self.tool_since,
            current_id: self.current_id.as_deref(),
        };
        let opens = before.opens(&text, id.as_deref());
        if before.apart(self.open, &text, id.as_deref()) {
            text.insert(0, BREAK);
        }
        if opens {
            self.current_id = id;
        }
        self.started = true;
        self.open = open_line(&text);
        self.tool_since = false;
        text
    }
}

/// The words of a model id, lowercase: its name after any `provider/` prefix, a bracketed
/// context hint (`[1m]`) set aside, split on every character that is not a letter or a digit.
fn words(id: &str) -> Vec<String> {
    let name = id.rsplit('/').next().unwrap_or(id);
    let name = name.split('[').next().unwrap_or(name);
    name.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect()
}

/// The model lines of the ids a reporting adapter names (claude-agent-acp's `_claude/model`).
const LINES: [&str; 3] = ["opus", "sonnet", "haiku"];

/// What a reported model id says about the confirmed selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Verdict {
    /// The reported id is the confirmed model, or the confirmed alias names it.
    Same,
    /// The reported id is demonstrably another model: an exact selection refuses it.
    Different,
    /// The rule cannot place one of the two spellings: the report is recorded, never refused.
    Unplaced,
}

/// A model id read as its parts: its name words and its version numbers, in order, and its
/// release date. A provider revision after the date (Bedrock's `-v1:0`) is set aside.
#[derive(Debug, Default)]
struct Spelling {
    names: Vec<String>,
    version: Vec<u32>,
    date: Option<String>,
}

impl Spelling {
    /// `id` read as its parts, or `None` when it names nothing or holds a number that is
    /// neither a version part (one to three digits) nor a date (eight).
    fn of(id: &str) -> Option<Self> {
        let mut spelled = Self::default();
        for word in words(id) {
            let revision = word.len() > 1
                && word.starts_with('v')
                && word.bytes().skip(1).all(|b| b.is_ascii_digit());
            if spelled.date.is_some() && revision {
                break;
            }
            if word.bytes().all(|b| b.is_ascii_digit()) {
                match word.len() {
                    1..=3 => spelled.version.push(word.parse().ok()?),
                    8 => spelled.date = Some(word),
                    _ => return None,
                }
            } else {
                spelled.names.push(word);
            }
        }
        (!spelled.names.is_empty()).then_some(spelled)
    }

    /// The one model line among the names, when there is exactly one.
    fn line(&self) -> Option<&str> {
        let mut lines = (self.names.iter()).filter(|word| LINES.contains(&word.as_str()));
        let line = lines.next()?;
        lines.next().is_none().then_some(line.as_str())
    }
}

/// What the model the adapter reports having answered with says about the `confirmed`
/// selection. A refusal must be certain, because a false one throws away a finished turn, so
/// only a demonstrated difference is `Different`:
///
/// - both ids name one model line (`opus`, `sonnet`, `haiku`) and the lines differ;
/// - or the reported id names the confirmed one (the confirmed name words end the reported
///   ones, which may add leading vendor words: `opus` is named by
///   `anthropic.claude-opus-4-5-20251101-v1:0`), and both carry a release date that differs, or
///   both carry a version that differs (`claude-opus-4` is not `claude-opus-4-5-20251101`).
///
/// A confirmed spelling without a version is named by any version of its line, and a date only
/// one side carries is no difference (`claude-opus-4` is `claude-opus-4-20250514`). Versions
/// compare without their trailing zero parts, so the `-0` alias names its release
/// (`claude-opus-4-0` is `claude-opus-4-20250514`, not `claude-opus-4-1-20250805`). Any other
/// pair is `Unplaced`: an alias the rule cannot read (`opusplan`), an added name word
/// (`gpt-5.5-codex` against `gpt-5.5`), a reported id without the version the confirmed one
/// states, or `unrecognized`.
pub(super) fn verdict(confirmed: &str, reported: &str) -> Verdict {
    let (Some(asked), Some(said)) = (Spelling::of(confirmed), Spelling::of(reported)) else {
        return Verdict::Unplaced;
    };
    if let (Some(wanted), Some(answered)) = (asked.line(), said.line())
        && wanted != answered
    {
        return Verdict::Different;
    }
    if !said.names.ends_with(&asked.names) {
        return Verdict::Unplaced;
    }
    if let (Some(wanted), Some(answered)) = (&asked.date, &said.date)
        && wanted != answered
    {
        return Verdict::Different;
    }
    match (asked.version.is_empty(), said.version.is_empty()) {
        (true, _) => Verdict::Same,
        (false, true) => Verdict::Unplaced,
        (false, false) if significant(&asked.version) == significant(&said.version) => {
            Verdict::Same
        }
        (false, false) => Verdict::Different,
    }
}

/// `version` without its trailing zero parts: `4.0` is `4`, `4.1` stays `4.1`.
fn significant(mut version: &[u32]) -> &[u32] {
    while let Some((&0, rest)) = version.split_last() {
        version = rest;
    }
    version
}

/// The prefix of a model move in `HarnessSelection::changed_mid_turn`.
const MODEL_MOVE: &str = "model=";

/// Whether a turn holding `held` bytes of text may take `more`: up to [`MAX_TURN_TEXT`] in all,
/// exactly that much included.
fn admits(held: usize, more: usize) -> bool {
    held.checked_add(more)
        .is_some_and(|total| total <= MAX_TURN_TEXT)
}

impl<R, W> Driver<R, W> {
    /// An agent message chunk on the agent path, before it is held: refused past the turn's
    /// bound, the line break that sets it apart from the text before it counted, else placed
    /// among the turn's messages. What the turn's text grows by: the chunk, after that line
    /// break when it has one.
    pub(super) fn agent_text(
        &mut self,
        update: &Value,
        mut text: String,
    ) -> Result<String, HarnessError> {
        let id = wire::chunk_message_id(update);
        let gap = if self.turn.apart(&self.output, &text, id.as_deref()) {
            BREAK.len_utf8()
        } else {
            0
        };
        if !admits(self.output.len(), text.len().saturating_add(gap)) {
            return Err(HarnessError::Refused {
                reason: format!(
                    "the harness's answer exceeded the {} MiB one turn may hold; no answer \
                     accepted",
                    MAX_TURN_TEXT / (1024 * 1024)
                ),
            });
        }
        self.turn.chunk(self.output.len(), gap, &text, id);
        if gap > 0 {
            text.insert(0, BREAK);
        }
        Ok(text)
    }

    /// What an update reports on the agent path: a tool call ends a message without an id,
    /// and a usage report gives the context, the cost and the model of the last answer.
    pub(super) fn agent_report(&mut self, update: &Value) {
        if wire::is_tool_call(update) {
            self.turn.tool_since = true;
        }
        if let Some(model) = wire::usage_report(update).and_then(|r| self.turn.report(r)) {
            self.judge_reported_model(&model);
        }
    }

    /// Under a model the client sent, a reported model that is demonstrably another one
    /// ([`verdict`]) is the route moving the model during the turn, recorded for the exact
    /// selection to refuse. Only the first move is kept: one is enough to refuse, and a stream
    /// of new ids grows neither the list nor the refusal. A model the client only held was
    /// sent too: its move is recorded here and refuses nothing
    /// (`HarnessSelection::held_model`). Without a sent model the report is only the
    /// outcome's observed model.
    fn judge_reported_model(&mut self, reported: &str) {
        let Some(sent) = self.selection.transmitted_model.as_deref() else {
            return;
        };
        let confirmed = self.observed_model.as_deref().unwrap_or(sent);
        if verdict(confirmed, reported) != Verdict::Different {
            return;
        }
        let moves = &mut self.selection.changed_mid_turn;
        if !moves.iter().any(|change| change.starts_with(MODEL_MOVE)) {
            moves.push(format!("{MODEL_MOVE}{reported}"));
        }
    }

    /// The turn's outcome from the agent path's ledger (see [`TurnLedger::close_into`]).
    pub(super) fn close_agent_turn(
        &mut self,
        outcome: &mut HarnessOutcome,
        usage: Option<TokenUsage>,
    ) {
        self.turn.close_into(outcome, usage);
    }

    /// The failure of the turn the prompt's answer `result` closes, when it failed: the one
    /// the adapter reports ([`wire::turn_failure`], a spent Codex quota marked), else
    /// the one its dialect ends as a finished turn ([`wire::unreported_failure`], Antigravity's).
    pub(super) fn failed_turn(&self, result: &Value) -> Option<HarnessError> {
        wire::turn_failure(result)
            .map(|failure| {
                wire::with_codex_quota(
                    failure,
                    result,
                    (self.agent_name.as_deref(), self.agent_version.as_deref()),
                    (self.quota_snapshot.as_ref()).map(|at| (at, self.observed_model.as_deref())),
                )
            })
            .or_else(|| {
                wire::unreported_failure(&wire::EndedTurn {
                    seat: self.seat.as_deref(),
                    agent: self.agent_name.as_deref(),
                    release: self.agent_version.as_deref(),
                    result,
                    text: &self.output,
                })
            })
    }
}

impl<R, W> Driver<R, W>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    /// A turn whose prompt went out, as it ended: on the agent path, every tool call still open
    /// is sent first, at its last status (`tool_calls.rs`); a completed turn then passes, and a
    /// failed one on the agent path sends what it left as `TurnFailed` (the module's rule), then
    /// fails with its error; a lost sign-in whose counts show no output
    /// ([`TokenUsage::shows_output`]) sends no `TurnFailed`. The beats are best effort, as every
    /// beat: a stream no one reads drops them.
    pub(super) async fn or_failed_turn(
        &mut self,
        turn: Result<HarnessOutcome, HarnessError>,
    ) -> Result<HarnessOutcome, HarnessError> {
        self.end_tool_calls().await;
        self.end_mounted_calls();
        if turn.is_ok() || self.completion.is_some() {
            return turn;
        }
        let counts = self.turn.failed_counts.take();
        let answered = counts.as_ref().is_some_and(TokenUsage::shows_output);
        if !answered && matches!(&turn, Err(error) if super::is_signed_out(error)) {
            return turn;
        }
        let outcome = Box::new(self.turn_outcome(None, counts));
        let _ = self
            .event_tx
            .send(Ok(HarnessEvent::TurnFailed { outcome }))
            .await;
        turn
    }
}

#[cfg(test)]
mod failed_tests;
#[cfg(test)]
mod tests;
