// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The NIKA-PARSE-001 arm (#1608): a one-line text holding `: `, which YAML reads as a second
//! key (`prompt: Note: here`). The text is quoted as it stands, at the two places where nothing
//! else can be meant: a key whose value the schema says is a text, and an open `${{ … }}`.
//! Anywhere else the line can mean a key of its own, or the text may not end where the line
//! shows: the file is left as it is and the arm says why.

use nika_display::render::escape_controls;
use nika_schema::{FileId, ParseMode, SchemaError};

use super::place::{Takes, is_bare_key, takes};
use super::{Repair, StopNotes};

/// The keys a person writes prose or a command line under. The place decides too: an input may
/// be named `prompt` ([`takes`]).
const TEXT_KEYS: [&str; 5] = ["prompt", "system", "shell", "description", "because"];

/// What one line says about the colon the loader stopped at.
#[derive(Debug, PartialEq, Eq)]
enum Judged {
    /// The byte range of the text to quote, and the key it belongs to.
    Quote { key: String, from: usize, to: usize },
    /// The shape is this one, and the repair is the author's: why.
    Stop(String),
    /// Another defect.
    Other,
}

/// Quote the text around the colon at byte `site`. `true` = applied (the round restarts) ·
/// `false` = STOP (the note says why) or another defect.
pub(super) fn apply(
    source: &mut String,
    site: usize,
    repairs: &mut Vec<Repair>,
    stop_notes: &mut StopNotes,
) -> bool {
    match judge(source, site) {
        Judged::Quote { key, from, to } => {
            let Some(repaired) = quoted(source, from, to) else {
                return false;
            };
            *source = repaired;
            repairs.push(Repair::applied(
                &format!("{key}: a text holding `: `"),
                "the same text, quoted",
                "plain-colon",
            ));
            true
        }
        Judged::Stop(note) => {
            // The note quotes the line, the file's own words.
            stop_notes.0.push(escape_controls(&note).into_owned());
            false
        }
        Judged::Other => false,
    }
}

/// Read the line that holds byte `site` as `key: text`, the colon at `site` being inside `text`.
fn judge(source: &str, site: usize) -> Judged {
    let start = source
        .get(..site)
        .and_then(|before| before.rfind(['\n', '\r']))
        .map_or(0, |at| at + 1);
    let Some(line) = source
        .get(start..)
        .and_then(|rest| rest.split(['\n', '\r']).next())
    else {
        return Judged::Other;
    };
    let entry = line.trim_start().trim_start_matches("- ").trim_start();
    let indent = line.len() - entry.len();
    let Some((key, _)) = entry.split_once(": ").filter(|(key, _)| is_bare_key(key)) else {
        return Judged::Other;
    };
    let after = indent + key.len() + 1;
    let value = line.get(after..).unwrap_or_default();
    let from = after + (value.len() - value.trim_start().len());
    let text = line.get(from..).unwrap_or_default().trim_end();
    let colon = (site - start).checked_sub(from);
    let Some(word) = colon.and_then(|at| text.get(..at)) else {
        return Judged::Other;
    };
    if !text
        .get(word.len()..)
        .is_some_and(|rest| rest.starts_with(':'))
    {
        return Judged::Other;
    }
    if text.starts_with(['{', '[']) {
        return Judged::Stop(
            "inside `{ … }` or `[ … ]` a text that holds `: ` must be quoted, and only you know \
             where it ends"
                .to_owned(),
        );
    }
    if !starts_a_plain_text(text) {
        return Judged::Other;
    }
    if !in_an_open_expression(word) {
        let place = takes(source.get(..start).unwrap_or_default(), line);
        if !a_text_here(key, word, place.as_ref()) {
            return Judged::Stop(another_meaning(key, word.trim(), place.as_ref()));
        }
    }
    if goes_on(source.get(start + line.len()..).unwrap_or_default(), indent) {
        return Judged::Stop(format!(
            "the text of `{key}:` holds `: ` and goes on after its first line: write it as a \
             block, `{key}: |`, with every line of the text indented under it"
        ));
    }
    if let Some(before) = before_a_comment(text) {
        return Judged::Stop(a_comment_or_not(key, text, before));
    }
    Judged::Quote {
        key: key.to_owned(),
        from: start + from,
        to: start + from + text.len(),
    }
}

/// Whether `word` stands inside a `${{ … }}` still open, where a `: ` is the expression's own.
fn in_an_open_expression(word: &str) -> bool {
    word.rfind("${{")
        .is_some_and(|at| !word.get(at..).unwrap_or_default().contains("}}"))
}

/// Whether `key` takes a text here and `word`, before the colon, can only be part of it: the
/// schema takes a text at this place, and no key of that name in its stead (`file` in a prompt,
/// however it is spelled).
fn a_text_here(key: &str, word: &str, place: Option<&Takes>) -> bool {
    TEXT_KEYS.contains(&key)
        && place.is_some_and(|takes| {
            takes.text && !(takes.keys.iter()).any(|one| one.eq_ignore_ascii_case(word.trim()))
        })
}

/// Why a text that holds ` #` is left as it is, and the two ways to write it: whole, or as what
/// stands `before` the comment. A line is given to copy only when it holds every character of it.
fn a_comment_or_not(key: &str, text: &str, before: &str) -> String {
    let whole = if let Some(text) = as_it_stands(text) {
        format!("quote it whole: `{key}: {}`", scalar(text))
    } else {
        // Where it begins, for the eye: one word, never a line to write.
        let first = text.split_whitespace().next().unwrap_or_default();
        let first: String = first.chars().take(40).collect();
        let all = format!("all of it, from `{first}` to the end of its line");
        format!("put {}", quotes(text, &all))
    };
    let ends = match as_it_stands(before) {
        Some(before) => format!(" `{key}: {}`", scalar(before)),
        None => format!(", and {}", quotes(before, "what stands before it")),
    };
    format!(
        "the text of `{key}:` holds ` #`, where YAML starts a comment: it may go on or end there. \
         If it goes on, {whole}. If it ends there, put the comment on its own line, above{ends}"
    )
}

/// Why `key: word: …` is left as it is, and the ways to write what is meant.
fn another_meaning(key: &str, word: &str, place: Option<&Takes>) -> String {
    let (named, value, own_line) = match as_it_stands(word) {
        Some(word) => (
            format!("`{word}`"),
            format!("`{key}: {word}: …`"),
            format!("put `{word}:` on its own line, indented under `{key}:`"),
        ),
        None => (
            "what follows".to_owned(),
            format!("what follows `{key}:`"),
            format!("put what follows `{key}:` on its own line, indented under it"),
        ),
    };
    match place.filter(|takes| takes.mapping) {
        Some(takes) if takes.keys.is_empty() || takes.keys.iter().any(|one| one == word) => {
            format!("`{key}:` takes keys here, never a text: {own_line}")
        }
        Some(_) => format!(
            "`{key}:` takes keys here, never a text, and {named} is none of them: write each key \
             on its own line, indented under `{key}:`"
        ),
        None => format!(
            "{value} can be a text or a key of its own: quote the whole value, or {own_line}"
        ),
    }
}

/// `text` as a quoted scalar that reads back as it stands. Double quotes read `\` as an escape:
/// a text that holds one, or a `"`, goes between single quotes, where only `'` is written twice.
fn scalar(text: &str) -> String {
    if text.contains(['"', '\\']) {
        format!("'{}'", text.replace('\'', "''"))
    } else {
        format!("\"{text}\"")
    }
}

/// The quotes [`scalar`] would put, said in words `around` a text the note does not show.
fn quotes(text: &str, around: &str) -> String {
    if !text.contains(['"', '\\']) {
        format!("double quotes around {around}")
    } else if text.contains('\'') {
        format!("single quotes around {around}, with each `'` inside written twice")
    } else {
        format!("single quotes around {around}")
    }
}

/// `text` when a note can show every character of it: neither long, nor holding one that is
/// printed escaped. Anything else, copied from the note, would lose or change some of it.
fn as_it_stands(text: &str) -> Option<&str> {
    (text.chars().count() <= 80 && escape_controls(text) == text).then_some(text)
}

/// `source` with the bytes `from..to` quoted, when the loader then reads past that line.
fn quoted(source: &str, from: usize, to: usize) -> Option<String> {
    let scalar = scalar(source.get(from..to)?);
    let end = from + scalar.len();
    let repaired = format!("{}{scalar}{}", source.get(..from)?, source.get(to..)?);
    let refused = nika_schema::parse(&repaired, FileId::new(0), ParseMode::Strict).err();
    let read_past = match refused {
        Some(SchemaError::YamlSyntax { span, .. }) => {
            span.is_some_and(|span| usize::try_from(span.start.0).is_ok_and(|at| at > end))
        }
        _ => true,
    };
    read_past.then_some(repaired)
}

/// What stands before the first ` #` of `text`, where YAML starts a comment; `None` without one.
fn before_a_comment(text: &str) -> Option<&str> {
    let at = [" #", "\t#"]
        .iter()
        .filter_map(|mark| text.find(mark))
        .min()?;
    text.get(..at).map(str::trim_end)
}

/// Whether the text of a key at column `indent` continues in `rest`, the lines after its own.
fn goes_on(rest: &str, indent: usize) -> bool {
    rest.lines()
        .find(|line| !line.trim().is_empty())
        .is_some_and(|line| {
            let text = line.trim_start();
            !text.starts_with('#') && line.len() - text.len() > indent
        })
}

/// Whether YAML reads `text` as a plain scalar: it opens with none of the marks that start
/// another kind of value.
fn starts_a_plain_text(text: &str) -> bool {
    !text.starts_with([
        '"', '\'', '{', '[', '|', '>', '&', '*', '!', '%', '@', '`', '#', '?', '-', ',', ']', '}',
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "nika: a\nmodel: mock/echo\ntasks:\n  t:\n";

    /// `body` under one task, repaired once at the site the loader names: the text after the
    /// round, what it applied and why it stopped.
    fn repaired(body: &str) -> (String, bool, Vec<String>) {
        let mut source = format!("{HEAD}{body}");
        let refused = nika_schema::parse(&source, FileId::new(0), ParseMode::Strict)
            .expect_err("the premise: the loader refuses the file");
        assert!(
            matches!(refused, SchemaError::YamlSyntax { .. }),
            "{refused:?}"
        );
        let mut repairs = Vec::new();
        let mut stops = StopNotes(Vec::new());
        let applied =
            super::super::apply_dead_form_arm(&refused, &mut source, &mut repairs, &mut stops)
                == Some(true);
        assert_eq!(applied, repairs.iter().any(|repair| repair.applied));
        let body = source.strip_prefix(HEAD).expect("the head is untouched");
        (body.to_owned(), applied, stops.0)
    }

    #[test]
    fn a_one_line_text_holding_a_colon_is_quoted_as_it_stands() {
        for (what, before, after) in [
            (
                "the reported case",
                "    infer:\n      prompt: Note: here   \n",
                "    infer:\n      prompt: \"Note: here\"   \n",
            ),
            (
                "several colons are one text",
                "    infer:\n      prompt: Say this: a: b\n      max_tokens: 5\n",
                "    infer:\n      prompt: \"Say this: a: b\"\n      max_tokens: 5\n",
            ),
            (
                "a text with quotes and a backslash keeps every character",
                "    infer:\n      prompt: It's \"so\": a\\b\n",
                "    infer:\n      prompt: 'It''s \"so\": a\\b'\n",
            ),
            (
                "a `#` with no space before it is a character of the text",
                "    infer:\n      prompt: Note: see issue#12\n",
                "    infer:\n      prompt: \"Note: see issue#12\"\n",
            ),
            (
                "a command line, which takes no key",
                "    exec:\n      shell: grep file: notes.txt\n",
                "    exec:\n      shell: \"grep file: notes.txt\"\n",
            ),
            (
                "an expression with a ternary",
                "    when: ${{ true ? true : false }}\n    exec: { command: [\"true\"] }\n",
                "    when: \"${{ true ? true : false }}\"\n    exec: { command: [\"true\"] }\n",
            ),
            (
                "a file saved on Windows keeps its line ends",
                "    infer:\r\n      prompt: Note: here\r\n      max_tokens: 5\r\n",
                "    infer:\r\n      prompt: \"Note: here\"\r\n      max_tokens: 5\r\n",
            ),
        ] {
            assert_eq!(
                repaired(before),
                (after.to_owned(), true, Vec::new()),
                "{what}"
            );
        }
    }

    /// Each body is left as it stands, with one note that holds each of its sentences.
    fn left_with(body: &str, says: &[&str]) {
        let (after, applied, stops) = repaired(body);
        assert_eq!((after.as_str(), applied), (body, false));
        let [note] = stops.as_slice() else {
            unreachable!("one note for {body}: {stops:?}");
        };
        for said in says {
            assert!(note.contains(said), "{said}: {note}");
        }
    }

    #[test]
    fn a_line_that_can_mean_something_else_is_left_with_the_reason() {
        for (body, why) in [
            (
                "    infer: prompt: hi\n",
                "put `prompt:` on its own line, indented under `infer:`",
            ),
            (
                "    infer:\n      prompt: file: ./p.md\n",
                "put `file:` on its own line, indented under `prompt:`",
            ),
            (
                "    infer:\n      prompt: Note: here\n        and there\n",
                "write it as a block, `prompt: |`",
            ),
            (
                "    infer: { prompt: Say: hi }\n",
                "only you know where it ends",
            ),
        ] {
            left_with(body, &[why]);
        }
    }

    /// YAML starts a comment at ` #`: in a line written before anybody quoted it, that is as
    /// often the author's own text, so the line is never cut there. The note shows both ways.
    #[test]
    fn a_text_that_holds_a_comment_mark_is_never_cut_at_it() {
        for (body, whole, ends) in [
            (
                "    infer:\n      prompt: Note: see issue #12 before you answer\n",
                "`prompt: \"Note: see issue #12 before you answer\"`",
                "`prompt: \"Note: see issue\"`",
            ),
            (
                "    infer:\n      prompt: Sujet : écris un post avec #nika et #ia\n",
                "`prompt: \"Sujet : écris un post avec #nika et #ia\"`",
                "`prompt: \"Sujet : écris un post avec\"`",
            ),
            (
                "    exec:\n      shell: git commit -m \"fix: close #12\" && git push\n",
                "`shell: 'git commit -m \"fix: close #12\" && git push'`",
                "`shell: 'git commit -m \"fix: close'`",
            ),
            // A comment for sure to a reader, and nothing in the file says so: the same question.
            (
                "    infer:\n      prompt: Note: here   # keep\n",
                "`prompt: \"Note: here   # keep\"`",
                "`prompt: \"Note: here\"`",
            ),
        ] {
            left_with(
                body,
                &[
                    "holds ` #`, where YAML starts a comment: it may go on or end there",
                    whole,
                    "put the comment on its own line, above",
                    ends,
                ],
            );
        }
    }

    /// A word that is, or may be, a key of the place is never quoted away as text.
    #[test]
    fn a_line_meant_as_a_key_is_never_turned_into_a_text() {
        for (body, why) in [
            (
                "    infer:\n      prompt: file : ./p.md\n",
                "quote the whole value, or put `file:` on its own line, indented under `prompt:`",
            ),
            (
                "    agent:\n      system: File: ./s.md\n",
                "quote the whole value, or put `File:` on its own line, indented under `system:`",
            ),
            (
                "    infer: prompt : hi\n",
                "`infer:` takes keys here, never a text: put `prompt:` on its own line",
            ),
            (
                "    infer: max tokens: 5\n",
                "never a text, and `max tokens` is none of them",
            ),
            (
                "    with: données: ${{ inputs.a }}\n",
                "put `données:` on its own line, indented under `with:`",
            ),
            (
                "    infer:\n      schema:\n        properties:\n          prompt: type: string\n",
                "`prompt: type: …` can be a text or a key of its own",
            ),
            (
                "    invoke:\n      args:\n        prompt: Note: here\n",
                "`prompt: Note: …` can be a text or a key of its own",
            ),
            (
                "    infer: { prompt: hi }\n  shell: exec: ls\n",
                "`shell:` takes keys here, never a text: put `exec:` on its own line",
            ),
            (
                "    infer: { prompt: hi }\nconst: café: noir\n",
                "put `café:` on its own line, indented under `const:`",
            ),
            (
                "    infer: { prompt: hi }\nconst:\n  prompt: fr: bonjour\n",
                "`prompt: fr: …` can be a text or a key of its own",
            ),
            (
                "    infer: { prompt: hi }\ninputs:\n  prompt: type: string\n",
                "`prompt:` takes keys here, never a text: put `type:` on its own line",
            ),
        ] {
            left_with(body, &[why]);
        }
    }

    /// The prompt the model is given by `body`, which the loader reads.
    fn prompt(body: &str) -> String {
        let read = nika_schema::parse(&format!("{HEAD}{body}"), FileId::new(0), ParseMode::Strict);
        let read = read.unwrap_or_else(|refused| unreachable!("{refused:?}: {body}"));
        match read.tasks.first().map(|task| &task.value.action) {
            Some(nika_schema::raw::RawAction::Infer(infer)) => infer.prompt.value.clone(),
            other => unreachable!("one infer: {other:?}"),
        }
    }

    /// `half` of a note followed to the letter for `text`: the line it gives, else the quotes it
    /// says to put. The prompt it gives the model, and whether there was a line to copy.
    fn followed(half: &str, text: &str) -> (String, bool) {
        let line = half.split('`').find(|part| part.starts_with("prompt: "));
        let written = line.map_or_else(
            || {
                if half.contains("double quotes around") {
                    return format!("prompt: \"{text}\"");
                }
                assert!(half.contains("single quotes around"), "{half}");
                let twice = half.contains("with each `'` inside written twice");
                let text = text.replace('\'', if twice { "''" } else { "'" });
                format!("prompt: '{text}'")
            },
            str::to_owned,
        );
        let body = format!("    infer:\n      {written}\n      max_tokens: 5\n");
        (prompt(&body), line.is_some())
    }

    /// Whatever a note says to write gives the model every character of the text, or of what
    /// stands before the comment. A line is there to copy only when it is shown whole and as it
    /// stands: a long text, or one that holds a character printed escaped, gets its quotes said.
    #[test]
    fn what_a_note_says_to_write_loses_nothing_of_the_text() {
        let long = "mot ".repeat(25);
        let long = long.trim_end();
        for (before, after, lines) in [
            ("Note: see issue".to_owned(), " #12 first", (true, true)),
            (r#"It's "so": a\b"#.to_owned(), " #12 first", (true, true)),
            (format!("Résume: {long}"), " #12 à la fin", (false, false)),
            (format!("Say \"so\": {long}"), " #12 it's", (false, false)),
            (format!("It's \"so\": {long}"), " #12", (false, false)),
            (format!("It's so: {long}"), " #12", (false, false)),
            ("Note: here".to_owned(), "\t# keep", (false, true)),
            ("Note: a\tb".to_owned(), " # keep", (false, false)),
            ("A\u{200b}b: c".to_owned(), " #12", (false, false)),
            (format!("{}: c", "x".repeat(90)), " #12", (false, false)),
            (
                "Note: here".to_owned(),
                " #12 et tout ce qui vient après, qui ne tient pas dans une note courte de cet arm",
                (false, true),
            ),
        ] {
            let text = format!("{before}{after}");
            let body = format!("    infer:\n      prompt: {text}\n      max_tokens: 5\n");
            let (left, applied, stops) = repaired(&body);
            assert_eq!((&left, applied), (&body, false));
            let [note] = stops.as_slice() else {
                unreachable!("one note for {text}: {stops:?}");
            };
            let (whole, ends) = note.split_once("If it ends there").expect("two ways");
            assert_eq!(followed(whole, &text), (text.clone(), lines.0), "{note}");
            assert_eq!(followed(ends, &before), (before.clone(), lines.1), "{note}");
            assert!(!note.contains('…'), "nothing is shortened: {note}");
            assert_eq!(escape_controls(note), note.as_str());
        }
    }

    /// The words of a note that has no line to give, and where the text begins for the eye.
    #[test]
    fn a_text_a_note_cannot_show_has_its_quotes_said_in_words() {
        let long = "word ".repeat(40);
        for (text, says) in [
            (
                format!("A\u{202e}b: {long}#12"),
                "put double quotes around all of it, from `A\\u{202e}b:` to the end of its line. If \
                 it ends there, put the comment on its own line, above, and double quotes around \
                 what stands before it",
            ),
            (
                format!("It's \"so\": {long}#12"),
                "put single quotes around all of it, from `It's` to the end of its line, with each \
                 `'` inside written twice. If",
            ),
        ] {
            left_with(&format!("    infer:\n      prompt: {text}\n"), &[says]);
        }
        // The same for a word that may be a key: the note names its place, not a part of it.
        let word = "word ".repeat(20);
        for (body, says) in [
            (
                format!("    invoke:\n      args:\n        prompt: {word}: here\n"),
                "what follows `prompt:` can be a text or a key of its own: quote the whole value, \
                 or put what follows `prompt:` on its own line, indented under it",
            ),
            (
                format!("    with: {word}: here\n"),
                "`with:` takes keys here, never a text: put what follows `with:` on its own line",
            ),
            (
                format!("    infer: {word}: 5\n"),
                "never a text, and what follows is none of them: write each key on its own line",
            ),
        ] {
            left_with(&body, &[says]);
        }
    }

    /// The loader also stops at a colon when the line above is at fault: nothing here to quote.
    #[test]
    fn another_defect_at_a_colon_is_left_alone() {
        let body = "    infer:\n      prompt: hello\n        system: be brief\n";
        assert_eq!(repaired(body), (body.to_owned(), false, Vec::new()));
    }
}
