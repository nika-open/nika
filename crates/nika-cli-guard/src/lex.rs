// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The guard's shell lexer — quotes honoured, expansions MARKED never
//! performed. A newline ends a command as `;` does, a comment ends with
//! its line, a heredoc body is its command's data, and every command
//! substitution (`$( … )` · backticks · `<( … )`) rides its word as the
//! text the shell would run, so the judge sees each command a multi-line
//! call carries. Split out of `guard.rs` when the lexer stopped reading
//! only a first line that the rest rode unjudged (2026-10-15). Where an
//! expansion ends is [`super::span`]'s to say, and what a `)` closes
//! [`super::flow`]'s.

use super::count::reads_on;
use super::flow::{Cases, Flow, Item, Role};
use super::span::{self, Span};

/// The shell operators the lexer emits. `Redirect` and `Paren` stay
/// inside a segment (a redirect's target is never the workflow; a
/// subshell paren is a word-like marker); the rest separate the simple
/// commands of a `;`/newline/`&`/`&&`/`||`/`|` line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    And,
    Or,
    Seq,
    /// A lone `&`: the and-or list before it runs in the background, in a
    /// subshell of its own, and the next command starts at once.
    Background,
    Pipe,
    Redirect,
    /// `(` or `)` — the metacharacters: `(nika run x)` is a subshell.
    Paren,
    /// A word, a `|` or a paren of a `case` pattern: no command, no pipe
    /// and no subshell. It stays in its segment for the substitutions it
    /// holds, which run when the pattern is tried.
    Pattern,
    /// The `)` that ends a `case` pattern: the arm's commands follow.
    Arm,
}

/// One lexed token. `dynamic` marks an UNEXPANDED dynamic form (a
/// variable · a command substitution · a glob outside quotes) — the
/// guard judges what a run names, it never guesses an expansion. The
/// text holds each of them as the line writes it, a substitution between
/// its marks (`$(-u)` · `` `-h` ``): what it would run is no word the
/// shell writes, and no reader of a word takes it for one.
#[derive(Debug, Clone, PartialEq, Eq)]
// Independent facts about one word, not a state machine.
#[allow(clippy::struct_excessive_bools)]
pub(super) struct Tok {
    pub(super) text: String,
    pub(super) dynamic: bool,
    /// The word holds a quoted span or an escaped character: the shell
    /// writes a word for it whatever its expansions give, an empty one at
    /// least (`"$X"`).
    pub(super) quoted: bool,
    pub(super) op: Option<Op>,
    /// The command substitutions the word carries, as the text the shell
    /// would run — each is judged like a line of its own
    /// (`X=$(nika run wf.nika)` runs nika before `X` is set).
    pub(super) subs: Vec<String>,
    /// The plain variables the word reads, where they stand in `text`.
    pub(super) reads: Vec<Read>,
    /// `text` does not say all of the word: an expansion `reads` does not
    /// describe, or an escape that keeps its backslash.
    pub(super) opaque: bool,
    /// An unquoted brace list (`{a,b}` · `{1..3}`): the shell makes several
    /// words of it.
    pub(super) brace: bool,
    /// The items of an array end the word (`name=(a b)`).
    pub(super) items: bool,
    /// A quote, an expansion or an array opens in the word and never closes:
    /// the rest of the line may be its text or commands.
    pub(super) unclosed: bool,
}

/// One plain variable a word reads: the span of its text it fills.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Read {
    pub(super) start: usize,
    pub(super) end: usize,
    /// `n` for `$n` and `${n}`, `n[@]` for a whole array; `None` for `$?`,
    /// `$#` and `$$`, which are digits.
    pub(super) name: Option<String>,
    /// Outside double quotes: the shell splits the value into words.
    pub(super) bare: bool,
}

impl Tok {
    /// A word that is `text` and nothing else.
    pub(super) fn plain(text: String) -> Self {
        Self {
            text,
            dynamic: false,
            quoted: false,
            op: None,
            subs: Vec::new(),
            reads: Vec::new(),
            opaque: false,
            brace: false,
            items: false,
            unclosed: false,
        }
    }

    /// A word the line does not show.
    pub(super) fn computed(text: &str) -> Self {
        Self {
            dynamic: true,
            opaque: true,
            ..Self::plain(text.to_owned())
        }
    }

    fn op(text: String, op: Op) -> Self {
        Self {
            op: Some(op),
            ..Self::plain(text)
        }
    }

    /// Whether the shell may write no word at all where this one stands:
    /// a word of unquoted expansions alone (`$X`), or a quoted list, which
    /// is as many words as it holds and none when it is empty (`"$@"` ·
    /// `"${a[@]}"`). Never `"$X"`.
    pub(super) fn may_be_gone(&self) -> bool {
        self.dynamic && (!self.quoted || self.text.contains('@'))
    }
}

/// One simple command between operators, with the operators that open
/// and close it (a `cd` inside a pipeline never reaches the parent
/// shell's cwd).
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Seg {
    pub(super) toks: Vec<Tok>,
    pub(super) before: Option<Op>,
    pub(super) after: Option<Op>,
    /// What feeds the block the segment sits in, and with it every command
    /// there that names no input of its own: a pipe into the block (`x | {
    /// …; }`), or an input redirect after its end (`done < f`).
    pub(super) fed: Option<Op>,
}

/// A heredoc whose body starts after the current line: its delimiter,
/// the `<<-` tab strip, whether the body expands (an unquoted
/// delimiter), and the delimiter token that carries the body's
/// substitutions.
struct Pending {
    delimiter: String,
    strip_tabs: bool,
    expands: bool,
    tok: usize,
}

/// The shell tokenizer — quotes honoured, expansions MARKED never
/// performed (the exact class the regex hook's whitespace split got
/// wrong: a quoted path with spaces is ONE token; `$WF` is unknown,
/// not empty).
pub(super) fn lex(line: &str, cases: Cases) -> Vec<Tok> {
    let chars: Vec<char> = line.chars().collect();
    let mut toks: Vec<Tok> = Vec::new();
    let mut pending: Vec<Pending> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c == '\\' && next == Some('\n') {
            i += 2; // a continued line is one line
        } else if c == '\n' {
            // A newline ends a command exactly as `;` does, unless the
            // line ends on `&&`, `||` or `|`, which carry the command on
            // to the next line; the bodies of the heredocs its line opened
            // follow it.
            let carried = toks
                .last()
                .is_some_and(|t| matches!(t.op, Some(Op::And | Op::Or | Op::Pipe)));
            if !carried {
                toks.push(Tok::op("\n".to_owned(), Op::Seq));
            }
            i = skip_bodies(&chars, i + 1, &pending, &mut toks, cases);
            pending.clear();
        } else if is_blank(c) {
            i += 1;
        } else if c == '#' {
            // A word-start `#` comments out the rest of its LINE — a
            // commented `nika run` is text, the next line a command.
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '('
            && next == Some('(')
            && let Some((tok, after)) = arithmetic(&chars, i, cases)
        {
            toks.push(tok);
            i = after;
        } else if c == '(' || c == ')' {
            toks.push(Tok::op(c.to_string(), Op::Paren));
            i += 1;
        } else if !(matches!(c, '<' | '>') && next == Some('('))
            && let Some((op, len)) = operator_at(&chars, i)
        {
            let text: String = chars[i..i + len].iter().collect();
            let heredoc = opens_heredoc(&text);
            toks.push(Tok::op(text, op));
            i += len;
            if heredoc {
                i = push_heredoc(&chars, i, &mut toks, &mut pending);
            }
        } else {
            let (tok, after) = lex_word(&chars, i, cases);
            let heredoc = tok.op.is_some() && opens_heredoc(&tok.text);
            toks.push(tok);
            i = after;
            if heredoc {
                i = push_heredoc(&chars, i, &mut toks, &mut pending);
            }
        }
    }
    toks
}

/// `<<` (fd-prefixed forms included) opens a heredoc; `<<<` is a
/// here-string whose word is on the line itself.
fn opens_heredoc(text: &str) -> bool {
    text.ends_with("<<") && !text.ends_with("<<<")
}

/// The delimiter after a `<<` that ends at `i`, pushed as the redirect's
/// target word (it carries the body's substitutions) and queued until
/// its line ends. No delimiter, no body: nothing is ever hidden on a
/// guess. A quoted empty one (`<<""`) ends its body at the first empty line.
fn push_heredoc(
    chars: &[char],
    i: usize,
    toks: &mut Vec<Tok>,
    pending: &mut Vec<Pending>,
) -> usize {
    let (delimiter, strip_tabs, quoted, after) = heredoc_delimiter(chars, i);
    if quoted || !delimiter.is_empty() {
        pending.push(Pending {
            delimiter: delimiter.clone(),
            strip_tabs,
            expands: !quoted,
            tok: toks.len(),
        });
    }
    toks.push(Tok {
        unclosed: after > chars.len(),
        ..Tok::plain(delimiter)
    });
    after.min(chars.len())
}

/// The delimiter word after a `<<` that ends at `i`: a touching `-` is
/// `<<-` (leading tabs strip), quotes and backslashes fall away and mark
/// the body literal. Returns the delimiter, the tab strip, whether it
/// was quoted, and where the word ends: past the line when a quote in it
/// never closes.
pub(super) fn heredoc_delimiter(chars: &[char], mut i: usize) -> (String, bool, bool, usize) {
    let strip_tabs = chars.get(i) == Some(&'-');
    if strip_tabs {
        i += 1;
    }
    while chars.get(i).is_some_and(|&ch| ch == ' ' || ch == '\t') {
        i += 1;
    }
    let mut delimiter = String::new();
    let mut quoted = false;
    while let Some(&ch) = chars.get(i) {
        match ch {
            '\'' | '"' => {
                quoted = true;
                let close = chars[i + 1..]
                    .iter()
                    .position(|&q| q == ch)
                    .map_or(chars.len(), |n| i + 1 + n);
                delimiter.extend(&chars[i + 1..close]);
                i = close + 1;
            }
            '\\' => {
                quoted = true;
                delimiter.extend(chars.get(i + 1));
                i += 2;
            }
            _ if is_blank(ch) || matches!(ch, ';' | '&' | '|' | '(' | ')' | '<' | '>') => {
                break;
            }
            _ => {
                delimiter.push(ch);
                i += 1;
            }
        }
    }
    (delimiter, strip_tabs, quoted, i)
}

/// Where a heredoc body starting at `i` ends: the start of the line that
/// is exactly its delimiter (leading tabs stripped for `<<-`) and the
/// index past that line — `None` when no such line comes, or when the line
/// had its share of readings: the bytes looked through count.
pub(super) fn heredoc_end(
    chars: &[char],
    i: usize,
    delimiter: &str,
    strip_tabs: bool,
) -> Option<(usize, usize)> {
    let mut line_start = i;
    while line_start < chars.len() && reads_on(0) {
        let eol = chars[line_start..]
            .iter()
            .position(|&ch| ch == '\n')
            .map_or(chars.len(), |n| line_start + n);
        reads_on(eol - line_start);
        let line: String = chars[line_start..eol].iter().collect();
        let line: &str = if strip_tabs {
            line.trim_start_matches('\t')
        } else {
            &line
        };
        if line == delimiter {
            return Some((line_start, (eol + 1).min(chars.len())));
        }
        line_start = eol + 1;
    }
    None
}

/// Skip the bodies of the heredocs a line opened, from `i` (just past
/// its newline). A body is DATA, but an unquoted delimiter lets
/// `$( … )` and backticks in it run — those ride the delimiter's token.
/// An unterminated body is never hidden: its lines stay commands (a
/// stray `<<` must not blind the judge).
fn skip_bodies(
    chars: &[char],
    mut i: usize,
    pending: &[Pending],
    toks: &mut [Tok],
    cases: Cases,
) -> usize {
    for p in pending {
        let Some((body_end, after)) = heredoc_end(chars, i, &p.delimiter, p.strip_tabs) else {
            return i;
        };
        if p.expands
            && let Some(tok) = toks.get_mut(p.tok)
        {
            tok.subs.extend(body_subs(&chars[i..body_end], cases));
        }
        i = after;
    }
    i
}

/// The command substitutions in text the shell expands but never runs
/// as commands — an unquoted heredoc body, an arithmetic, a parameter:
/// `$( … )` and backticks there still run. An arithmetic is read through,
/// as the text around it is.
fn body_subs(chars: &[char], cases: Cases) -> Vec<String> {
    let mut found = Tok::plain(String::new());
    let mut i = 0;
    while i < chars.len() {
        i = match chars[i] {
            '\\' => i + 2,
            '$' if span::arithmetic(chars, i + 1, cases).is_some() => i + 2,
            '$' if chars.get(i + 1) == Some(&'(') || span::opens_in_shell(chars, i + 1) => {
                push_substitution(chars, i + 1, &mut found, cases)
            }
            '`' => lex_backtick(chars, i, &mut found),
            _ => i + 1,
        };
    }
    found.subs
}

/// The same among words: the items of an array, or a group of a glob. A
/// quote or a comment is read by itself, so what it seems to open ends with
/// it. Its substitutions count too: an array's `['$( … )']=` runs them.
fn word_subs(chars: &[char], items: bool, word: &mut Tok, cases: Cases) {
    let mut found = Tok::plain(String::new());
    let inside = |from: usize, to: usize| {
        let text = chars.get(from..to).unwrap_or_default();
        body_subs(text, cases)
    };
    // `fresh`: a word of the array itself starts here, as `span` tells it.
    let (mut i, mut depth, mut fresh) = (0, 1_usize, true);
    while let Some(&c) = chars.get(i) {
        let next = chars.get(i + 1);
        let joined = fresh && c == '\\' && next == Some(&'\n');
        let blank = depth == 1 && is_blank(c);
        let start = std::mem::replace(&mut fresh, blank || joined) && items;
        i = match c {
            '\\' => i + 2,
            '\'' => {
                let after = lex_single_quote(chars, i, &mut found);
                found.subs.extend(inside(i + 1, after - 1));
                after
            }
            '"' => {
                let span =
                    span::quote(chars, i, cases).unwrap_or_else(|| to_the_end(chars, &mut found));
                found.subs.extend(inside(i + 1, span.end));
                span.after
            }
            '$' => {
                let after = lex_dollar(chars, i, &mut found, false, cases);
                if next == Some(&'\'') {
                    found.subs.extend(inside(i + 2, after - 1));
                }
                after
            }
            '`' => lex_backtick(chars, i, &mut found),
            '=' if start && next == Some(&'(') => {
                push_substitution(chars, i + 1, &mut found, cases)
            }
            '<' | '>' if next == Some(&'(') => push_substitution(chars, i + 1, &mut found, cases),
            '#' if start => {
                let line = chars[i..].iter().position(|&c| c == '\n');
                let end = line.map_or(chars.len(), |n| i + n);
                found.subs.extend(inside(i, end));
                end
            }
            '(' => {
                depth += 1;
                i + 1
            }
            ')' => {
                depth = depth.saturating_sub(1);
                i + 1
            }
            _ => i + 1,
        };
    }
    word.subs.append(&mut found.subs);
    word.unclosed |= found.unclosed;
}

/// `((…))` is arithmetic when the inner pair closes right before the
/// outer one (bash's own test) — one word whose `$( … )` still runs.
/// Anything else is two subshells, paren by paren. Its `<<` is a shift:
/// read as a heredoc it would hide the lines below.
fn arithmetic(chars: &[char], i: usize, cases: Cases) -> Option<(Tok, usize)> {
    let span = span::arithmetic(chars, i, cases)?;
    let tok = Tok {
        subs: body_subs(&chars[i + 2..span.end], cases),
        ..Tok::plain("((".to_owned())
    };
    Some((tok, span.after))
}

/// An operator starting at `i`, with its length — `>&2`/`2>>`-style
/// redirect clusters included.
fn operator_at(chars: &[char], i: usize) -> Option<(Op, usize)> {
    let c = chars[i];
    let two = chars.get(i + 1);
    match c {
        '&' if two == Some(&'&') => Some((Op::And, 2)),
        // `&>` · `&>>` send both streams to a file: a redirect, never a
        // background job.
        '&' if two == Some(&'>') => Some((Op::Redirect, redirect_len(chars, i))),
        '&' => Some((Op::Background, 1)),
        // What ends a `case` arm (`;;` · `;&` · `;;&` · zsh's `;|`).
        ';' if two == Some(&';') => {
            let falls = chars.get(i + 2) == Some(&'&');
            Some((Op::Seq, if falls { 3 } else { 2 }))
        }
        ';' if matches!(two, Some('&' | '|')) => Some((Op::Seq, 2)),
        ';' => Some((Op::Seq, 1)),
        '|' if two == Some(&'|') => Some((Op::Or, 2)),
        // `|&` pipes stderr with stdout: a pipe all the same.
        '|' if two == Some(&'&') => Some((Op::Pipe, 2)),
        '|' => Some((Op::Pipe, 1)),
        '>' | '<' => Some((Op::Redirect, redirect_len(chars, i))),
        _ => None,
    }
}

/// The length of the redirect cluster starting at `i` (`>` · `2>>` ·
/// `>&2` · `&>` · `>|`, which overwrites a file even under `noclobber`).
fn redirect_len(chars: &[char], i: usize) -> usize {
    let mut j = i;
    while j < chars.len()
        && (matches!(chars[j], '>' | '<' | '&' | '0'..='9')
            || (chars[j] == '|' && j > i && chars[j - 1] == '>'))
    {
        j += 1;
    }
    j - i
}

/// The index past the closer at `i`, or the end of a line that never wrote
/// it.
fn close(chars: &[char], i: usize, word: &mut Tok) -> usize {
    word.unclosed |= i >= chars.len();
    (i + 1).min(chars.len())
}

/// A single-quoted span from the quote at `i` — literal, never dynamic.
fn lex_single_quote(chars: &[char], mut i: usize, word: &mut Tok) -> usize {
    i += 1;
    while i < chars.len() && chars[i] != '\'' {
        word.text.push(chars[i]);
        i += 1;
    }
    close(chars, i, word)
}

/// A double-quoted span — `\` honoured, `$`/backtick still expand in a
/// real shell so the word is marked dynamic, and a substitution there
/// still runs (`echo "$(nika run x)"`).
fn lex_double_quote(chars: &[char], mut i: usize, word: &mut Tok, cases: Cases) -> usize {
    i += 1;
    while i < chars.len() && chars[i] != '"' {
        match chars[i] {
            '\\' if chars.get(i + 1) == Some(&'\n') => i += 2,
            '\\' if i + 1 < chars.len() => {
                // Before any other character the shell keeps the backslash.
                word.opaque |= !matches!(chars[i + 1], '$' | '"' | '\\' | '`');
                word.text.push(chars[i + 1]);
                i += 2;
            }
            '$' => i = lex_dollar(chars, i, word, true, cases),
            '`' => i = lex_backtick(chars, i, word),
            ch => {
                word.text.push(ch);
                i += 1;
            }
        }
    }
    close(chars, i, word)
}

/// A `$` — a substitution (`$( … )` · `${ …; }`), an arithmetic (`$(( … ))`
/// · `$[ … ]`: one word, spaces and `#` included, whose own substitutions
/// still run), a parameter (`${ … }`, the same), an ANSI-C string (`$'…'`),
/// or a variable. Inside double quotes a `$[`, a `$'` and a `${` are text
/// to this reader: the quote closes where the line writes it.
fn lex_dollar(chars: &[char], i: usize, word: &mut Tok, quoted: bool, cases: Cases) -> usize {
    word.dynamic = true;
    if let Some((len, name)) = variable_at(chars, i, quoted) {
        let start = word.text.len();
        word.text.extend(&chars[i..i + len]);
        word.reads.push(Read {
            start,
            end: word.text.len(),
            name,
            bare: !quoted,
        });
        return i + len;
    }
    word.opaque = true;
    let open = i + 1;
    let text = |word: &mut Tok, to: usize| word.text.extend(&chars[i..to.min(chars.len())]);
    match chars.get(open) {
        Some('(') => {
            if let Some(span) = span::arithmetic(chars, open, cases) {
                text(word, span.after);
                word.subs
                    .extend(body_subs(&chars[open + 2..span.end], cases));
                return span.after;
            }
            word.text.push('$');
            push_substitution(chars, open, word, cases)
        }
        Some('{') if span::opens_in_shell(chars, open) => {
            word.text.push('$');
            push_substitution(chars, open, word, cases)
        }
        Some(&bracket @ ('{' | '[')) if !quoted => {
            let span = if bracket == '{' {
                span::parameter(chars, open, cases)
            } else {
                span::arithmetic(chars, open, cases)
            }
            .unwrap_or_else(|| to_the_end(chars, word));
            text(word, span.after);
            word.subs
                .extend(body_subs(&chars[(open + 1).min(span.end)..span.end], cases));
            span.after
        }
        Some('\'') if !quoted => lex_ansi_c(chars, open, word),
        _ => {
            word.text.push('$');
            open
        }
    }
}

/// An expansion the line never closes runs to its end, and is said to.
fn to_the_end(chars: &[char], word: &mut Tok) -> Span {
    word.unclosed = true;
    Span {
        end: chars.len(),
        after: chars.len(),
    }
}

/// The plain variable read at the `$` of `i`, with its length: `$n` ·
/// `${n}` · `${n[@]}` · zsh's `${=n}`, or `$?` · `$#` · `$$`. Any other form
/// gives none, as does a `$n:` and a `$n[` (zsh reads a modifier and a
/// subscript) and a `$$(` (its second `$` is judged as a substitution's).
fn variable_at(chars: &[char], i: usize, quoted: bool) -> Option<(usize, Option<String>)> {
    let is_name = |c: &char| c.is_ascii_alphanumeric() || *c == '_';
    let braced = match chars.get(i + 1)? {
        '$' if chars.get(i + 2) == Some(&'(') => return None,
        '?' | '#' | '$' => return Some((2, None)),
        '{' => true,
        _ => false,
    };
    let mut from = i + 1 + usize::from(braced);
    // zsh's mark for « split the value as the other shells do ».
    if !quoted && chars.get(from) == Some(&'=') {
        from += 1;
    }
    let mut name: String = chars
        .get(from..)?
        .iter()
        .take_while(|c| is_name(c))
        .collect();
    if !name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        return None;
    }
    let mut end = from + name.len();
    if !braced {
        return (!matches!(chars.get(end), Some(':' | '['))).then_some((end - i, Some(name)));
    }
    if matches!(chars.get(end..end + 3), Some(['[', '@' | '*', ']'])) {
        name.push_str("[@]");
        end += 3;
    }
    (chars.get(end) == Some(&'}')).then_some((end + 1 - i, Some(name)))
}

/// A `$'…'` string from its quote at `i` — literal like `'…'`, except
/// that `\'` escapes a quote instead of closing the string.
fn lex_ansi_c(chars: &[char], mut i: usize, word: &mut Tok) -> usize {
    i += 1;
    while i < chars.len() && chars[i] != '\'' {
        if chars[i] == '\\' && i + 1 < chars.len() {
            word.text.push(chars[i + 1]);
            i += 2;
            continue;
        }
        word.text.push(chars[i]);
        i += 1;
    }
    close(chars, i, word)
}

/// The substitution whose `(` or `{` is at `open`: one dynamic span of the
/// word's text, kept between its brackets, and a line of its own in `subs`.
/// The caller writes what stands before the bracket (`$` · `<`).
fn push_substitution(chars: &[char], open: usize, word: &mut Tok, cases: Cases) -> usize {
    let list = chars[open] == '(';
    let span = if list {
        span::commands(chars, open, cases)
    } else {
        span::in_shell(chars, open, cases)
    }
    .unwrap_or_else(|| to_the_end(chars, word));
    let from = open + if list { 1 } else { 2 };
    let body: String = chars[from.min(span.end)..span.end].iter().collect();
    word.dynamic = true;
    word.opaque = true;
    word.text.push(chars[open]);
    if !list {
        word.text.extend(chars.get(open + 1));
    }
    word.text.push_str(&body);
    word.text.push(if list { ')' } else { '}' });
    word.subs.push(body);
    span.after
}

/// The characters that separate words, as the shells read them: space,
/// tab and newline. Any other character, `\r` and Unicode spaces
/// included, belongs to the word it sits in.
pub(super) fn is_blank(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n')
}

/// A backtick command substitution — one dynamic span, kept between
/// its backticks; its body joins `subs` for judging, less one backslash
/// before a backtick, a `$` or another backslash, as the shell reads it.
fn lex_backtick(chars: &[char], mut i: usize, word: &mut Tok) -> usize {
    i += 1;
    let mut body = String::new();
    while i < chars.len() && chars[i] != '`' {
        if chars[i] == '\\'
            && let Some(&escaped @ ('`' | '$' | '\\')) = chars.get(i + 1)
        {
            body.push(escaped);
            i += 2;
            continue;
        }
        body.push(chars[i]);
        i += 1;
    }
    word.dynamic = true;
    word.opaque = true;
    word.text.push('`');
    word.text.push_str(&body);
    word.text.push('`');
    word.subs.push(body);
    close(chars, i, word)
}

/// One word from `start` — quotes delegated to the span helpers, unquoted
/// `$`/`*?[`/backticks marked dynamic. A trailing digit-run before
/// `>`/`<` folds into the redirect token (`2>/dev/null`). A `#` inside
/// a word is a letter (`a#b` · a URL fragment), never a comment.
fn lex_word(chars: &[char], start: usize, cases: Cases) -> (Tok, usize) {
    let mut word = Tok::plain(String::new());
    // Where the last unquoted `{` stands, and whether a list opened there.
    let mut braces: Option<bool> = None;
    let mut i = start;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        // A process substitution (`<( … )` · `>( … )` · zsh's `=( … )`)
        // runs its body like `$( … )` and stands for a path.
        if next == Some('(') && (matches!(c, '<' | '>') || (c == '=' && i == start)) {
            word.text.push(c);
            i = push_substitution(chars, i + 1, &mut word, cases);
            continue;
        }
        if c == '('
            && let Some(after) = lex_group(chars, i, &mut word, cases)
        {
            i = after;
            continue;
        }
        if is_blank(c) || matches!(c, '&' | '|' | ';' | '(' | ')') {
            break;
        }
        if c == '>' || c == '<' {
            if !word.text.is_empty() && word.text.chars().all(|d| d.is_ascii_digit()) {
                // `2>` — the fd prefix belongs to the redirect token.
                let (op, len) = operator_at(chars, i).unwrap_or((Op::Redirect, 1));
                word.text
                    .push_str(&chars[i..i + len].iter().collect::<String>());
                return (Tok::op(word.text, op), i + len);
            }
            break;
        }
        match c {
            '\'' => {
                word.quoted = true;
                i = lex_single_quote(chars, i, &mut word);
            }
            '"' => {
                word.quoted = true;
                i = lex_double_quote(chars, i, &mut word, cases);
            }
            // A backslash-newline inside a word joins the two lines.
            '\\' if next == Some('\n') => i += 2,
            '\\' if next.is_some() => {
                word.quoted = true;
                word.text.push(chars[i + 1]);
                i += 2;
            }
            '$' => i = lex_dollar(chars, i, &mut word, false, cases),
            '`' => i = lex_backtick(chars, i, &mut word),
            '*' | '?' | '[' => {
                word.dynamic = true;
                word.opaque = true;
                word.text.push(c);
                i += 1;
            }
            _ => {
                match (c, &mut braces) {
                    ('{', _) => braces = Some(false),
                    (',', Some(list)) => *list = true,
                    ('.', Some(list)) => *list |= next == Some('.'),
                    ('}', Some(true)) => word.brace = true,
                    _ => {}
                }
                word.text.push(c);
                i += 1;
            }
        }
    }
    // `[` and `[[` alone are the test command, not a glob bracket.
    if matches!(word.text.as_str(), "[" | "[[") {
        word.dynamic = false;
        word.opaque = false;
    }
    (word, i)
}

/// The words a `(` right after them opens a list of commands: a keyword,
/// or none at all.
const BEFORE_A_LIST: &[&str] = &[
    "", "!", "{", "coproc", "do", "elif", "else", "for", "if", "in", "then", "time", "until",
    "while",
];

/// A `(` that touches the word before it and belongs to it: the items of an
/// array (`name=( … )`), whose substitutions run, or a group of a zsh glob
/// or a bash extended one (`a(b|c)d`), which the shell computes. `None` for
/// a function's `()`, a `(` after a keyword, and one the line never closes.
fn lex_group(chars: &[char], i: usize, word: &mut Tok, cases: Cases) -> Option<usize> {
    let items = word.text.ends_with('=');
    let inside = chars.get(i + 1..).unwrap_or_default();
    let empty = inside.iter().find(|&&c| !is_blank(c)) == Some(&')');
    if !items && (empty || BEFORE_A_LIST.contains(&word.text.as_str())) {
        return None;
    }
    let span = match span::words(chars, i, cases, items) {
        Some(span) => span,
        None if items => to_the_end(chars, word),
        None => return None,
    };
    let body = &chars[(i + 1).min(span.end)..span.end];
    word_subs(body, items, word, cases);
    word.text.push('(');
    word.text.extend(body);
    word.text.push(')');
    word.opaque = true;
    word.items = items;
    word.dynamic |= !items;
    Some(span.after)
}

/// What a token is to the reader of a command list.
fn item(tok: &Tok) -> Item<'_> {
    match tok.op {
        None => Item::Word((!tok.quoted && !tok.dynamic).then_some(tok.text.as_str())),
        Some(Op::Seq) if tok.text == "\n" => Item::Newline,
        Some(Op::Seq) if tok.text.len() > 1 => Item::NextArm,
        Some(Op::And | Op::Seq | Op::Background) => Item::Next,
        Some(Op::Or | Op::Pipe) => Item::Bar,
        Some(Op::Redirect) => Item::Redirect {
            target: !carries_its_target(&tok.text),
        },
        Some(Op::Paren | Op::Pattern | Op::Arm) if tok.text == "(" => Item::Open,
        Some(Op::Paren | Op::Pattern | Op::Arm) => Item::Close,
    }
}

/// A block of a line: the token that opens it, and the block around it.
struct Block {
    opened: usize,
    around: Option<usize>,
}

/// The blocks of a line, and for each token the one it sits in.
#[derive(Default)]
struct Blocks {
    all: Vec<Block>,
    open: Vec<usize>,
    /// Each block that closes, after the token that closes it.
    closed: Vec<(usize, usize)>,
    /// For each token, the block it sits in and how deep.
    of: Vec<Option<(usize, usize)>>,
}

impl Blocks {
    /// The token `at` left `depth` blocks open.
    fn read(&mut self, at: usize, depth: usize) {
        while self.open.len() > depth {
            self.closed.extend(self.open.pop().map(|id| (at, id)));
        }
        if self.open.len() < depth {
            let around = self.open.last().copied();
            self.open.push(self.all.len());
            self.all.push(Block { opened: at, around });
        }
        self.of
            .push(self.open.last().map(|id| (self.open.len(), *id)));
    }
}

/// Mark the `case` patterns of a line, and read its blocks.
fn read_blocks(toks: &mut [Tok], cases: Cases) -> Blocks {
    let mut flow = Flow::new(cases);
    let mut blocks = Blocks::default();
    // The tokens of the pattern being read, with what they were.
    let mut pattern: Vec<(usize, Option<Op>)> = Vec::new();
    for (at, tok) in toks.iter_mut().enumerate() {
        match flow.read(item(tok)) {
            Role::Pattern => pattern.push((at, tok.op.replace(Op::Pattern))),
            Role::Arm => {
                pattern.clear();
                tok.op = Some(Op::Arm);
            }
            Role::Plain | Role::Unopened => {}
        }
        blocks.read(at, flow.depth());
    }
    for (k, op) in pattern {
        toks[k].op = op;
    }
    blocks
}

/// Split the token stream into simple commands, remembering the joining
/// operators (a `cd` only reaches segments the pipeline law allows) and
/// what feeds the block each one sits in.
pub(super) fn segments(mut toks: Vec<Tok>, cases: Cases) -> Vec<Seg> {
    let blocks = read_blocks(&mut toks, cases);
    let mut out: Vec<Seg> = Vec::new();
    let mut of_segment: Vec<Option<(usize, usize)>> = Vec::new();
    let mut segment_of: Vec<usize> = Vec::with_capacity(toks.len());
    let mut feeds: Vec<Option<Op>> = vec![None; blocks.all.len()];
    // The blocks the segment being read closed so far.
    let mut closings = blocks.closed.iter().peekable();
    let mut closed: Vec<usize> = Vec::new();
    let mut cur: Vec<Tok> = Vec::new();
    let mut inside: Option<(usize, usize)> = None;
    let mut before: Option<Op> = None;
    for (at, tok) in toks.into_iter().enumerate() {
        segment_of.push(out.len());
        // The deepest block a word of the segment sits in: `(cmd)` runs
        // its command there, whatever the segment closes after it.
        inside = inside.max(blocks.of[at]);
        if tok.op == Some(Op::Redirect) && tok.text.contains('<') {
            for id in &closed {
                feeds[*id] = Some(Op::Redirect);
            }
        }
        while let Some((_, id)) = closings.next_if(|(closer, _)| *closer == at) {
            closed.push(*id);
        }
        match tok.op {
            Some(op) if !matches!(op, Op::Redirect | Op::Paren | Op::Pattern) => {
                closed.clear();
                of_segment.push(inside.take());
                out.push(Seg {
                    toks: std::mem::take(&mut cur),
                    before,
                    after: Some(op),
                    fed: None,
                });
                before = Some(op);
            }
            _ => cur.push(tok),
        }
    }
    of_segment.push(inside);
    out.push(Seg {
        toks: cur,
        before,
        after: None,
        fed: None,
    });
    for (id, block) in blocks.all.iter().enumerate() {
        if out[segment_of[block.opened]].before == Some(Op::Pipe) {
            feeds[id] = Some(Op::Pipe);
        }
        // A block opens after the one around it, whose feed is known.
        feeds[id] = feeds[id].or(block.around.and_then(|around| feeds[around]));
    }
    for (seg, inside) in out.iter_mut().zip(of_segment) {
        seg.fed = inside.and_then(|(_, id)| feeds[id]);
    }
    out
}

/// Redirects (`> log` · `2>/dev/null`) carry no command word — drop the
/// operator and its target (a duplication like `2>&1` carries its own:
/// the next word is a word again).
pub(super) fn strip_redirects(toks: &[Tok]) -> Vec<&Tok> {
    let mut out = Vec::new();
    let mut k = 0;
    while k < toks.len() {
        if toks[k].op == Some(Op::Redirect) {
            let attached = carries_its_target(&toks[k].text);
            k += 1;
            if !attached && k < toks.len() && toks[k].op.is_none() {
                k += 1; // the target word
            }
            continue;
        }
        // A `case` pattern is no word of a command.
        if toks[k].op != Some(Op::Pattern) {
            out.push(&toks[k]);
        }
        k += 1;
    }
    out
}

/// Whether a redirect is a duplication (`2>&1`), its target in its own text.
fn carries_its_target(text: &str) -> bool {
    text.contains('&') && text.ends_with(|c: char| c.is_ascii_digit())
}
