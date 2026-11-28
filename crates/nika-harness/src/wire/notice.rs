// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Session notices (ACP `session.notices`): what a prompt session advertises so that an adapter
//! sends its notices apart from its answer, and the lenient reader of a `notice` update. An
//! adapter that was not told writes its notices as message text instead (claude-agent-acp
//! 0.81.1 `**Title:** description`, codex-acp 1.13.1 `Warning: ...`), and nothing here tries
//! to recognise such a line: an answer may start with bold words. A conversation does not
//! advertise them: it shows the person its answer, where such a line then stays.

use std::borrow::Cow;

use nika_kernel::ai::harness::{HarnessNotice, NoticeSeverity};
use nika_kernel::ai::text::blank;
use serde_json::Value;

/// The `session` client capability every session that receives a prompt advertises: it reads
/// session notices.
pub(super) fn session_capabilities() -> Value {
    serde_json::json!({"notices": {}})
}

/// Whether an update is a notice to count: a `notice` whose title is text that would show
/// something. Read without copying any text, so a notice past a turn's surfaced bound costs
/// nothing to count.
#[must_use]
pub(crate) fn is_notice(update: &Value) -> bool {
    update.get("sessionUpdate").and_then(Value::as_str) == Some("notice")
        && (update.get("title").and_then(Value::as_str)).is_some_and(|title| !blank(title))
}

/// The notice an update carries, when it is one ([`is_notice`]): its severity a protocol word
/// or `other`, its title and its description as received but for the host's repeated label
/// ([`without_host_label`]), bounded in bytes (`HarnessNotice::new`). The run then folds each
/// onto one line, masks its secrets in it, and cuts it to the line it keeps; removing the label
/// is no masking step, it gives back the words the hook wrote. `None` for every other update
/// kind, and for a notice whose title is missing, not text or blank, which is passed over like
/// an unknown kind, never an error. A description that is not text, or blank, is none.
#[must_use]
pub(crate) fn notice(update: &Value) -> Option<HarnessNotice> {
    if !is_notice(update) {
        return None;
    }
    let text = |key: &str| update.get(key).and_then(Value::as_str);
    let severity = text("severity").map_or(NoticeSeverity::Other, NoticeSeverity::parse);
    let title = text("title")?;
    let notice = HarnessNotice::new(severity, title)?;
    Some(match text("description") {
        Some(description) => notice.with_description(&without_host_label(title, description)),
        None => notice,
    })
}

/// The label Claude Code puts before every line of a hook's message (`Stop says:` and a
/// blank), at the start of `line`, as claude-agent-acp matches it (`/^[^\n:]{1,80} says: /`):
/// a name of 1 to 80 UTF-16 units without a colon or a line break, then ` says: `. The name is
/// counted in UTF-16 units, as the adapter's JavaScript string counts it.
fn host_label(line: &str) -> Option<&str> {
    let colon = line.find([':', '\n'])?;
    let name = line[..colon].strip_suffix(" says")?;
    let units = name.encode_utf16().count();
    ((1..=80).contains(&units) && line[colon..].starts_with(": ")).then(|| &line[..colon + 2])
}

/// `description` without the host's label on its lines. Claude Code puts the label before
/// every line of a hook's message, its empty last line too; claude-agent-acp builds the notice
/// from the message as received, trims it and splits it, the first line the title and the rest
/// the description, trimmed again (or, when the first line is too long, the whole message the
/// description under a title of its own). A secret on two lines of the message would then have
/// the label between its parts. The label is the title's when the title starts with one, else
/// the description's first line's. A line is labelled when it starts with the label, or when,
/// its end trimmed, it is the label without its blank: the adapter's trim leaves a last line
/// that held nothing so. When every line of the description that is not blank is labelled,
/// each loses the label, or the label without its blank, and keeps what follows it and its
/// line end (`\n` or `\r\n`), but the description's own first line, which keeps its label.
/// Otherwise the description stays as received; the title always does, and nothing else is
/// rewritten. Any seat's notice of that shape loses the label, not only a hook's.
fn without_host_label<'a>(title: &str, description: &'a str) -> Cow<'a, str> {
    let (label, own) = match (host_label(title), host_label(description)) {
        (Some(label), _) => (label, false),
        (None, Some(label)) => (label, true),
        (None, None) => return Cow::Borrowed(description),
    };
    let bare = label.trim_end();
    let label_of = |line: &str| {
        (line.starts_with(label).then_some(label.len()))
            .or_else(|| (line.trim_end() == bare).then_some(bare.len()))
    };
    let labelled = |line: &str| blank(line) || label_of(line).is_some();
    let lines = description.split_inclusive('\n');
    if !lines.clone().all(labelled) {
        return Cow::Borrowed(description);
    }
    let mut unlabelled = String::with_capacity(description.len());
    for (at, line) in lines.enumerate() {
        let kept = (own && at == 0) || blank(line);
        let cut = if kept { 0 } else { label_of(line).unwrap_or(0) };
        unlabelled.push_str(&line[cut..]);
    }
    Cow::Owned(unlabelled)
}

#[cfg(test)]
mod tests;
