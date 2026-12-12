// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `nika guard` — the hook's judge (P0-7 + P0-15 · audit UX 2026-07-30).
//!
//! The regex/split `guard-run.sh` failed open 21 documented ways (the
//! absolute-path miss · the `--resume` substring allow · the unquoted
//! split that judged an empty file token). The judgement now lives here,
//! in the binary: real shell tokenisation (quotes honoured · expansions
//! MARKED, never guessed), basename detection (an absolute path is still
//! nika), wrapper unwinding (`sh -c` · `env` · `cd` tracking), and the
//! in-process oracle (`nika_check` + the catalog pricing fold, the
//! welcome.rs `run_gate` pattern) on the EXACT file the run names. The
//! shim is a thin pipe. The run belongs to the human: guard JUDGES, it
//! never executes.

use std::path::{Path, PathBuf};

use crate::display::theme::{Role, Theme};
use crate::verbs::{VerbOutput, exit};

mod arm;
mod cwd;
mod lex;

use lex::{Op, Seg, Tok, lex, segments, strip_redirects};

/// The judge's four answers. `NotOurs` and `Allow` share the hook wire
/// (the no-opinion shape); they differ only in the human reading.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Verdict {
    /// No `nika run` in the command — the guard has no opinion.
    NotOurs,
    /// A run was judged and may proceed (clean · unpriced or capped).
    Allow(String),
    /// A run must not proceed — the reason teaches the repair.
    Deny(String),
    /// The guard COULD NOT judge — visible degradation, never a silent
    /// claim that the check passed (the P0-15 fail-open class).
    Unavailable(String),
}

/// The hook dialect, sniffed from the payload: a top-level
/// `hook_event_name` string is Claude Code's (Codex emits it
/// verbatim), absent from Cursor's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dialect {
    Claude,
    Generic,
}

/// One judgement's input: the command line, the directory it runs in
/// (None = unknown — a relative file then cannot resolve), the wire.
#[derive(Debug)]
struct Input {
    line: String,
    cwd: Option<PathBuf>,
    dialect: Dialect,
}

/// The deny reason's size budget (the old shim's 2000-byte protocol law).
const PROTOCOL_BUDGET: usize = 2000;

/// The hook payload's size budget (audit 2026-07-31): `guard --stdin`
/// reads at most this many bytes — a hostile or broken host cannot
/// hang or OOM the judge; over the cap the answer is a deterministic
/// `guard_unavailable`, deny-shaped in both dialects.
const MAX_PAYLOAD: u64 = 4 * 1024 * 1024;

/// Read the hook payload from `reader`, capped at [`MAX_PAYLOAD`].
/// `Err` carries the partial bytes (the dialect sniff still reads
/// them) plus the reason — the io failure and the oversize both
/// degrade to the same visible `guard_unavailable`.
fn read_payload(reader: &mut impl std::io::Read) -> Result<String, (String, String)> {
    use std::io::Read as _;
    let mut raw = String::new();
    let mut limited = reader.take(MAX_PAYLOAD + 1);
    if let Err(e) = limited.read_to_string(&mut raw) {
        return Err((raw, format!("cannot read the hook payload from stdin: {e}")));
    }
    if raw.len() as u64 > MAX_PAYLOAD {
        return Err((
            raw,
            "payload over 4 MiB — the guard refuses to judge what it cannot hold".to_owned(),
        ));
    }
    Ok(raw)
}

/// A leading `NAME=value` environment assignment (`FOO=bar nika run …`
/// runs nika all the same).
fn is_assignment(t: &str) -> bool {
    let Some((name, _)) = t.split_once('=') else {
        return false;
    };
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The executable's basename — `/usr/local/bin/nika run …` IS a nika
/// invocation (the absolute-path bypass, P0-15).
fn basename(t: &str) -> &str {
    t.rsplit('/').next().unwrap_or(t)
}

/// Judge one whole command line: every effective `nika run` it contains
/// must pass — the worst verdict wins (a deny anywhere denies; an
/// unjudgeable run is visible; a judged-clean run flows).
fn judge_line(line: &str, cwd: Option<&Path>) -> Verdict {
    judge_line_at(line, cwd, 0, Within::default())
}

/// What a line inherits from where it runs: inside `sh -c` / `dash -c`
/// (dash has no `pushd`, `builtin` or `time` keyword; the line a hook
/// sends runs in bash or zsh), and whether an enclosing line sets
/// `CDPATH`.
#[derive(Debug, Clone, Copy, Default)]
struct Within {
    posix: bool,
    cdpath: bool,
}

/// How deep a line may nest — substitutions, wrappers, `sh -c` and
/// `eval` strings, subshells — before the guard stops reading: a
/// pathological tower gets a reason, never a stack overflow.
const MAX_NESTING: usize = 64;

fn too_deep() -> Verdict {
    Verdict::Unavailable(format!(
        "the command nests more than {MAX_NESTING} levels deep — the guard stops reading there"
    ))
}

/// [`judge_line`] at a nesting `depth`, from a copy of `cwd`: what the
/// line does to its directory stays inside it (a substitution · `sh -c`).
fn judge_line_at(line: &str, cwd: Option<&Path>, depth: usize, within: Within) -> Verdict {
    let mut eff = cwd.map(Path::to_path_buf);
    judge_line_in(line, &mut eff, depth, within)
}

/// Judge a line that runs in the shell whose directory `eff` holds, and
/// leave `eff` where the line leaves that shell, or `None` (see [`cwd`]).
/// Every command substitution is judged where it sits (it runs before its
/// command: `X=$(nika run x)`).
fn judge_line_in(line: &str, eff: &mut Option<PathBuf>, depth: usize, within: Within) -> Verdict {
    if depth > MAX_NESTING {
        *eff = None;
        return too_deep();
    }
    let segs = segments(&lex(line));
    let shape = cwd::Shape::of(line, &segs, within.posix);
    let within = Within {
        cdpath: within.cdpath || shape.cdpath,
        ..within
    };
    let mut track = cwd::Track::default();
    if shape.in_shell {
        track.lose(eff);
    }
    let mut verdicts = Vec::new();
    for (i, seg) in segs.iter().enumerate() {
        if !track.enter(seg, MAX_NESTING, eff) {
            verdicts.push(too_deep());
            break;
        }
        for sub in seg.toks.iter().flat_map(|t| &t.subs) {
            verdicts.push(judge_line_at(sub, eff.as_deref(), depth + 1, within));
        }
        let mut here = eff.clone();
        if let Some(v) = analyze_segment(seg, &mut here, depth, within) {
            verdicts.push(v);
        }
        let background = cwd::list_end(&segs, i) == Some(Op::Background);
        track.leave(seg, shape, background, here, eff);
    }
    track.close(eff);
    fold(verdicts)
}

/// A subshell paren the lexer emitted — a quoted `")"` stays a word.
fn is_paren(t: &Tok, which: &str) -> bool {
    t.op == Some(Op::Paren) && t.text == which
}

/// The worst-of fold: first deny > first unavailable > first allow >
/// no opinion.
fn fold(verdicts: Vec<Verdict>) -> Verdict {
    let mut unavailable = None;
    let mut allow = None;
    for v in verdicts {
        match v {
            Verdict::Deny(_) => return v,
            Verdict::Unavailable(_) if unavailable.is_none() => unavailable = Some(v),
            Verdict::Allow(_) if allow.is_none() => allow = Some(v),
            _ => {}
        }
    }
    unavailable.or(allow).unwrap_or(Verdict::NotOurs)
}

/// What joins a segment to its neighbours — the facts the dispatch
/// needs beyond the words: a pipe ANYWHERE (the `cd` subshell law), a
/// pipe INTO the segment (the shell's stdin is another command's
/// output), and a script FEED (the shell's commands ride bytes the
/// line does not show) — and how deep the dispatch already nests.
#[derive(Debug, Clone, Copy)]
struct SegCtx {
    piped: bool,
    fed_by_pipe: bool,
    feed: Option<Feed>,
    depth: usize,
    /// The command reached the line's own shell as its bare name, with no
    /// prefix assignment, no wrapper but `builtin`, and no redirect that
    /// can fail: only then does a `cd` move the directory the guard
    /// follows ([`cwd`]).
    plain: bool,
    within: Within,
}

impl SegCtx {
    /// The command runs under a wrapper (another program, a subshell, or
    /// a word the shells read differently).
    fn wrapped(self) -> Self {
        Self {
            plain: false,
            ..self
        }
    }
}

/// The unseeable-bytes feed a segment carries, if any: a heredoc body
/// or an input redirect (`<`, fd-prefixed forms included) — the two
/// shapes whose script content never appears in the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Feed {
    Heredoc,
    Redirect,
}

/// One simple command: strip redirects and leading assignments, then
/// dispatch on the basename. Returns `None` when the segment is no
/// affair of the guard's (a non-nika command is never judged — the
/// echo/comment false-denial class, P0-15).
fn analyze_segment(
    seg: &Seg,
    cwd: &mut Option<PathBuf>,
    depth: usize,
    within: Within,
) -> Option<Verdict> {
    let is_redirect = |t: &Tok| t.op == Some(Op::Redirect);
    let ctx = SegCtx {
        piped: seg.before == Some(Op::Pipe) || seg.after == Some(Op::Pipe),
        fed_by_pipe: seg.before == Some(Op::Pipe),
        // `<<` with or without an fd prefix (`0<<EOF`).
        feed: if seg
            .toks
            .iter()
            .any(|t| is_redirect(t) && t.text.contains("<<"))
        {
            Some(Feed::Heredoc)
        } else if seg
            .toks
            .iter()
            .any(|t| is_redirect(t) && t.text.contains('<') && !t.text.contains("<<"))
        {
            Some(Feed::Redirect)
        } else {
            None
        },
        depth,
        plain: cwd::sure_redirects(&seg.toks),
        within,
    };
    let words = strip_redirects(&seg.toks);
    analyze_command(&words, ctx, cwd)
}

/// The command dispatch, wrappers unwound: `env` prefixes, `sh -c` /
/// `bash -lc` script strings (judged recursively), `cd` (tracked, never
/// judged), `nika` (the gate). The fail-closed posture (audit
/// 2026-07-31): a dynamic command word and an executor that could carry
/// a run (`find -exec nika …` · `xargs nika`) are UNJUDGEABLE — they
/// degrade to `Unavailable`, never to the silent `NotOurs`. Control flow
/// is judged inside (2026-10-15): newlines and `;` make its commands
/// segments of their own, and a body after a header on the same line —
/// `f() { …` · a `case` arm — is re-dispatched.
fn analyze_command(words: &[&Tok], ctx: SegCtx, cwd: &mut Option<PathBuf>) -> Option<Verdict> {
    if ctx.depth > MAX_NESTING {
        *cwd = None;
        return Some(too_deep());
    }
    let mut ctx = SegCtx {
        depth: ctx.depth + 1,
        ..ctx
    };
    if let Some((before, after)) = arm::split(words) {
        return arm::judge(before, after, ctx, cwd);
    }
    let mut words = words;
    let name = loop {
        while words.first().is_some_and(|w| is_assignment(&w.text)) {
            // A prefix assignment can stop the command (a readonly name).
            ctx = ctx.wrapped();
            words = &words[1..];
        }
        let first = words.first()?;
        // A dynamic command word (`$(echo nika) run x` · `$N run x`) is
        // UNKNOWABLE — the guard never guesses an expansion into an allow.
        // It stays no affair of the guard's only when nothing after it
        // could make a run: no `run` word, no other expansion, no script
        // fed by a pipe, a heredoc or a redirect (`"$EDITOR" notes.txt` ·
        // `"$N" check wf.nika` were refused, and the refusal taught agents
        // to hide their commands in script files the guard never sees).
        if first.dynamic {
            // It may be a `cd`: the directory is unknown after it.
            *cwd = None;
            let may_run = ctx.fed_by_pipe || ctx.feed.is_some() || may_carry_a_run(&words[1..]);
            return may_run.then(|| rides_an_expansion(&first.text));
        }
        // The basename compare is case-insensitive: APFS runs `NIKA` as
        // nika, so the match must see it (a literal `NIKA` binary on a
        // case-sensitive fs is a negligible false positive — it fails
        // toward judgement). zsh runs `=nika` as nika's own path.
        let word = first.text.strip_prefix('=').unwrap_or(&first.text);
        let name = basename(word).to_ascii_lowercase();
        // Group/body openers (`( nika run x )` · `then …` · `! …`), the
        // conditions (`if …` · `while …` · `until …` — a command, judged
        // the same way) and the precommand words (`coproc` · zsh's
        // `noglob` · `nocorrect` · `-`) carry no command of their own:
        // strip them and read on.
        let opener = matches!(
            name.as_str(),
            "{" | "then"
                | "do"
                | "else"
                | "elif"
                | "!"
                | "if"
                | "while"
                | "until"
                | "coproc"
                | "noglob"
                | "nocorrect"
                | "-"
        ) || (matches!(name.as_str(), "(" | ")") && first.op == Some(Op::Paren));
        if !opener {
            // Only the bare lowercase name is the shell's own builtin: a
            // path, another case or zsh's `=name` runs a program.
            if first.text != name {
                ctx = ctx.wrapped();
            }
            break name;
        }
        // `coproc` runs its command in a subshell; zsh's precommand words
        // are no command in bash; `!` may be a quoted word.
        if matches!(name.as_str(), "coproc" | "noglob" | "nocorrect" | "-" | "!") {
            ctx = ctx.wrapped();
        }
        words = &words[1..];
    };
    // A `)` closes the command (`(nika run x)`): the words after it are
    // a body, never this command's argv.
    let close = words
        .iter()
        .position(|w| is_paren(w, ")"))
        .unwrap_or(words.len());
    dispatch(&name, &words[..close], ctx, cwd).or_else(|| trailing_body(words, ctx, cwd))
}

/// Whether the words after a dynamic command word could make it a run:
/// another expansion, or a `run` word.
fn may_carry_a_run(words: &[&Tok]) -> bool {
    words
        .iter()
        .any(|w| w.dynamic || w.text.to_ascii_lowercase().contains("run"))
}

/// The answer to a command word that rides an expansion: the guard never
/// guesses one into an allow.
fn rides_an_expansion(word: &str) -> Verdict {
    Verdict::Unavailable(format!(
        "the command word rides an expansion (`{word}`) — the guard judges the command a line names, it never guesses an expansion"
    ))
}

/// The dispatch on the command's basename — `None` when the command is
/// no affair of the guard's (a loop header · a `case` header · any
/// non-nika command: their bodies are segments of their own).
fn dispatch(name: &str, words: &[&Tok], ctx: SegCtx, cwd: &mut Option<PathBuf>) -> Option<Verdict> {
    match name {
        // Tracked, never judged ([`cwd`]).
        "cd" | "pushd" | "popd" | "chdir" => {
            cwd::apply_dir(name, words, ctx, cwd);
            None
        }
        // A file the shell runs: the directory is unknown after it.
        "source" | "." => {
            *cwd = None;
            None
        }
        "builtin" => builtin_command(words, ctx, cwd),
        "sh" | "bash" | "zsh" | "dash" => shell_script(words, ctx, cwd),
        "env" => env_command(words, ctx, cwd),
        // `nika-cli` is the same binary under its cargo target name —
        // a dev-shop agent invoking the debug build rode straight past
        // the guard as `{}` no-opinion (gauntlet 08-01, Marc: P0-15's
        // uncapped-priced-run deny never fired, and nothing engine-side
        // caps an advisory-profile run). Same judge, both spellings.
        "nika" | "nika-cli" => nika_command(words, cwd),
        // The value-free wrappers — the first non-option word is the
        // real command (the `env` unwrap's sibling).
        // `time` is a keyword in one place and a program in another;
        // `command` runs a builtin in bash and the program of that name in
        // zsh; the others start another program.
        // `exec` replaces the shell or changes its descriptors: the
        // directory is unknown after it.
        "exec" => {
            let verdict = wrapper_command(words, ctx.wrapped(), cwd);
            *cwd = None;
            verdict
        }
        "time" => time_command(words, ctx.wrapped(), cwd),
        "command" | "nice" | "nohup" | "sudo" | "stdbuf" | "setsid" => {
            wrapper_command(words, ctx.wrapped(), cwd)
        }
        // `timeout DURATION cmd …` (`gtimeout`: Homebrew coreutils) and
        // zsh's `repeat N cmd …` — the command follows one value.
        "timeout" | "gtimeout" => timeout_command(words, ctx.wrapped(), cwd),
        "repeat" => analyze_command(words.get(2..).unwrap_or_default(), ctx.wrapped(), cwd),
        "eval" => eval_command(words, ctx, cwd),
        // Executors whose argv rides stdin or a find expression.
        "xargs" => xargs_command(words, ctx, cwd.as_deref()),
        "find" => find_command(words, ctx, cwd.as_deref()),
        _ => None,
    }
}

/// A body after a header on the same segment — a function (`f() { …` ·
/// `function f { …`), a `case` arm (`a) …`), a zsh short form
/// (`if [[ … ]] { …` · `for f (a b) …`): the words after the first `{`
/// or `)` are a command. That body may never run, so a `cd` in it
/// leaves the cwd UNKNOWN, never moved.
fn trailing_body(words: &[&Tok], ctx: SegCtx, cwd: &mut Option<PathBuf>) -> Option<Verdict> {
    let at = words
        .iter()
        .skip(1)
        .position(|w| is_paren(w, ")") || (w.op.is_none() && w.text == "{"))?;
    let mut scratch = cwd.clone();
    let verdict = analyze_command(&words[at + 2..], ctx, &mut scratch);
    if scratch != *cwd {
        *cwd = None;
    }
    verdict
}

/// `timeout [opts] DURATION cmd …` — the options with a value (`-s` ·
/// `-k` and their long forms) swallow the next word; the command
/// follows the duration.
/// `time [opts] cmd …` — the keyword's `-p`, and the `time` program's
/// options, of which `-f` · `-o` and their long forms take a value.
fn time_command(words: &[&Tok], ctx: SegCtx, cwd: &mut Option<PathBuf>) -> Option<Verdict> {
    let mut k = 1;
    while let Some(w) = words.get(k) {
        match w.text.as_str() {
            "--" => {
                k += 1;
                break;
            }
            "-f" | "-o" | "--format" | "--output" => k += 2,
            t if t.starts_with('-') => k += 1,
            _ => break,
        }
    }
    analyze_command(words.get(k..).unwrap_or_default(), ctx, cwd)
}

fn timeout_command(words: &[&Tok], ctx: SegCtx, cwd: &mut Option<PathBuf>) -> Option<Verdict> {
    let mut k = 1;
    while let Some(w) = words.get(k)
        && w.text.starts_with('-')
    {
        let valued = matches!(w.text.as_str(), "-s" | "-k" | "--signal" | "--kill-after");
        k += if valued { 2 } else { 1 };
    }
    analyze_command(words.get(k + 1..).unwrap_or_default(), ctx, cwd)
}

/// Whether `words`, run as a command, would be the guard's affair — the
/// dispatch itself decides (nika · a shell · a wrapper · an expansion),
/// on a scratch cwd. What an executor (`find -exec` · `xargs`) runs.
fn judged(words: &[&Tok], ctx: SegCtx, cwd: Option<&Path>) -> bool {
    let mut scratch = cwd.map(Path::to_path_buf);
    analyze_command(words, ctx, &mut scratch).is_some_and(|v| v != Verdict::NotOurs)
}

/// `find … -exec CMD … ;` — only an exec-family action runs a command.
/// One the guard would judge runs on paths only find knows: VISIBLE.
/// Any other command (`-exec grep …`) and a plain listing flow.
fn find_command(words: &[&Tok], ctx: SegCtx, cwd: Option<&Path>) -> Option<Verdict> {
    let mut k = 1;
    while k < words.len() {
        let action = matches!(
            words[k].text.as_str(),
            "-exec" | "-execdir" | "-ok" | "-okdir"
        );
        k += 1;
        if action {
            let end = words[k..]
                .iter()
                .position(|w| matches!(w.text.as_str(), ";" | "+"))
                .map_or(words.len(), |p| k + p);
            if judged(&words[k..end], ctx, cwd) {
                return Some(Verdict::Unavailable(
                    "`find -exec` runs a judged command on paths only find knows — the guard cannot see them"
                        .to_owned(),
                ));
            }
            k = end + 1;
        }
    }
    None
}

/// The xargs options that swallow the NEXT word as their value (BSD and
/// GNU — attached forms like `-I{}` or `-n1` ride one word).
const XARGS_VALUE_FLAGS: &[&str] = &[
    "-E",
    "-I",
    "-J",
    "-L",
    "-n",
    "-P",
    "-R",
    "-S",
    "-s",
    "-a",
    "-d",
    "--arg-file",
    "--delimiter",
    "--max-args",
    "--max-procs",
    "--max-chars",
    "--process-slot-var",
];

/// `xargs [opts] CMD …` — the argv's tail rides stdin, so a command the
/// guard would judge is unknowable (VISIBLE); any other command — or
/// none: xargs then runs `echo` — is no affair of the guard's.
fn xargs_command(words: &[&Tok], ctx: SegCtx, cwd: Option<&Path>) -> Option<Verdict> {
    let mut k = 1;
    while let Some(w) = words.get(k)
        && w.text.starts_with('-')
    {
        k += if XARGS_VALUE_FLAGS.contains(&w.text.as_str()) {
            2
        } else {
            1
        };
    }
    judged(words.get(k..).unwrap_or_default(), ctx, cwd).then(|| {
        Verdict::Unavailable(
            "xargs builds the argv from stdin — the run's file is unknowable".to_owned(),
        )
    })
}

/// `builtin cmd …` runs the shell's own `cmd` (bash and zsh; dash has no
/// `builtin`): the command follows the word, after an optional `--`. A
/// keyword after it (`time` · `if` …) is no builtin, and runs nothing.
fn builtin_command(words: &[&Tok], ctx: SegCtx, cwd: &mut Option<PathBuf>) -> Option<Verdict> {
    let rest = words.get(1..).unwrap_or_default();
    let rest = match rest.first() {
        Some(w) if w.text == "--" && !w.dynamic => &rest[1..],
        _ => rest,
    };
    let keyword = rest.first().is_some_and(|w| {
        matches!(
            w.text.as_str(),
            "time" | "coproc" | "if" | "while" | "until" | "for" | "case" | "select" | "!" | "{"
        )
    });
    let ctx = if ctx.within.posix || keyword {
        ctx.wrapped()
    } else {
        ctx
    };
    analyze_command(rest, ctx, cwd)
}

/// A shell wrapper: only the `-c` script string is judgeable (`bash
/// foo.sh` hides its commands in a file the guard cannot see — no
/// verdict, like any non-nika command). A heredoc, pipe- or
/// redirect-fed script is bytes the line does not show — VISIBLE
/// degradation, never the silent pass (audit 2026-07-31). A pipe or a
/// redirect into a shell that runs a NAMED script file is that script's
/// data, never its commands (2026-12-11).
fn shell_script(words: &[&Tok], ctx: SegCtx, cwd: &mut Option<PathBuf>) -> Option<Verdict> {
    let shell = words
        .first()
        .map(|w| basename(&w.text).to_ascii_lowercase());
    let within = Within {
        posix: matches!(shell.as_deref(), Some("sh" | "dash")),
        ..ctx.within
    };
    // A heredoc fed to a shell IS its script — bytes the lexer keeps as
    // the command's data, never as commands: unjudgeable, full stop.
    if matches!(ctx.feed, Some(Feed::Heredoc)) {
        return Some(Verdict::Unavailable(
            "a heredoc script feeds the shell — the guard cannot see the bytes it would run"
                .to_owned(),
        ));
    }
    let mut k = 1;
    while k < words.len() {
        let text = words[k].text.as_str();
        if text == "-c" {
            let script = words.get(k + 1)?;
            return Some(judge_line_at(
                &script.text,
                cwd.as_deref(),
                ctx.depth,
                within,
            ));
        }
        // `+c` is `-c` too: bash and dash read both signs of an option cluster.
        if text.starts_with(['-', '+']) && !text.starts_with("--") {
            let cluster = &text[1..];
            if let Some(pos) = cluster.find('c') {
                let attached = &cluster[pos + 1..];
                if !attached.is_empty() {
                    // The attached form — `-cSCRIPT` · `bash -xcSCRIPT`
                    // (real getopt semantics: the rest of the cluster
                    // after `c` IS the script).
                    return Some(judge_line_at(attached, cwd.as_deref(), ctx.depth, within));
                }
                let script = words.get(k + 1)?;
                return Some(judge_line_at(
                    &script.text,
                    cwd.as_deref(),
                    ctx.depth,
                    within,
                ));
            }
        }
        // A long option that swallows the NEXT word as its value.
        k += if LONG_OPTIONS_WITH_A_VALUE.contains(&text) {
            2
        } else {
            1
        };
    }
    // No `-c` script: a shell that reads its SCRIPT from stdin while
    // stdin rides a pipe or an input redirect (`sh < run.sh` · `curl … |
    // bash -s`) runs bytes the line does not show — unseeable, so
    // VISIBLE. A NAMED script file (`bash foo.sh < in.txt`) reads stdin
    // as data only: no verdict, the same as `bash foo.sh`.
    if !reads_script_from_stdin(words, cwd.as_deref()) {
        return None;
    }
    if ctx.fed_by_pipe {
        return Some(Verdict::Unavailable(
            "a script rides the pipe into the shell — the guard cannot see the bytes it would run"
                .to_owned(),
        ));
    }
    if matches!(ctx.feed, Some(Feed::Redirect)) {
        return Some(Verdict::Unavailable(
            "a script rides the redirect into the shell — the guard cannot see the bytes it would run"
                .to_owned(),
        ));
    }
    None
}

/// The long shell options that take the NEXT word as their value: bash's
/// `--rcfile` and `--init-file`, zsh's `--emulate`.
const LONG_OPTIONS_WITH_A_VALUE: [&str; 3] = ["--rcfile", "--init-file", "--emulate"];

/// Whether a shell reads its SCRIPT from stdin (bash/sh argument
/// parsing): no script operand after the options, an `s` in an option
/// cluster (`-s` · `-es` · `+s`), or an operand that may name stdin
/// ([`names_stdin`]). Each `o`/`O` in a cluster (`-o pipefail` · `+O
/// extglob` · `-eo pipefail`) and each [`LONG_OPTIONS_WITH_A_VALUE`] take
/// the NEXT word; any other long option takes none; a lone `--` or `-`
/// ends the options. An expansion may become any word, or none: it counts
/// as stdin, never as a file.
fn reads_script_from_stdin(words: &[&Tok], cwd: Option<&Path>) -> bool {
    let mut k = 1;
    while let Some(w) = words.get(k) {
        if w.dynamic {
            return true;
        }
        let text = w.text.as_str();
        if !text.starts_with(['-', '+']) {
            break; // the script operand
        }
        if text == "--" || text == "-" {
            k += 1;
            break;
        }
        let long = text.starts_with("--");
        let cluster = &text[1..];
        if !long && cluster.contains('s') {
            return true;
        }
        let values = if LONG_OPTIONS_WITH_A_VALUE.contains(&text) {
            1
        } else if long {
            0
        } else {
            cluster.matches(['o', 'O']).count()
        };
        if words.iter().skip(k + 1).take(values).any(|v| v.dynamic) {
            return true;
        }
        k += 1 + values;
    }
    words
        .get(k)
        .is_none_or(|w| w.dynamic || names_stdin(&w.text, cwd))
}

/// A script operand that may name the shell's own stdin: `-`, a path
/// whose last segment is `stdin` (`/dev/stdin`), or an fd path
/// (`/dev/fd/0` · `/proc/self/fd/0`) — any fd, since a line can dup stdin
/// onto another (`bash /dev/fd/3 3<&0`). The path is read after empty and
/// `.` segments fold (`//dev/stdin` · `/dev/./stdin`), a relative one
/// placed under the tracked `cd` (`cd /dev/fd && bash 0`). A path the
/// judge cannot place without the filesystem (a `..` segment, a `~` home,
/// a relative name after a `cd` it could not follow) counts as stdin, and so
/// does a relative name whose last segment is a bare number (`0` · `./0`),
/// an fd name in any directory the line may sit in. What a named file holds
/// is the file's business, as for `bash foo.sh`.
fn names_stdin(operand: &str, cwd: Option<&Path>) -> bool {
    if operand == "-" || operand.starts_with('~') {
        return true;
    }
    let relative = !operand.starts_with('/');
    let placed = match cwd {
        _ if !relative => operand.to_owned(),
        Some(dir) => format!("{}/{operand}", dir.display()),
        None => return true,
    };
    let segments: Vec<&str> = placed
        .split('/')
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .collect();
    let bare_number = |segment: &&str| segment.bytes().all(|b| b.is_ascii_digit());
    (relative && segments.last().is_some_and(bare_number))
        || segments.contains(&"..")
        || matches!(segments.as_slice(), [.., "stdin"] | [.., "fd", _])
}

/// `env [opts] [VAR=x …] cmd …` — the real command sits after the
/// environment prefix. `-S`/`--split-string` splits its argument into
/// the argv itself, so that word's content is judged recursively
/// (macOS ships BSD env — the split is real). A short-flag CLUSTER
/// (`-iS'cmd'`) hides the same split: real getopt rides the letters in
/// one word, so `S` anywhere in the cluster opens it.
fn env_command(words: &[&Tok], ctx: SegCtx, cwd: &mut Option<PathBuf>) -> Option<Verdict> {
    let mut k = 1;
    while k < words.len() {
        let t = words[k].text.as_str();
        if t == "-u" || t == "--unset" {
            k += 2;
        } else if t == "-S" || t == "--split-string" {
            // The NEXT word is the split string — judge its content.
            let script = words.get(k + 1)?;
            return Some(judge_line_at(
                &script.text,
                cwd.as_deref(),
                ctx.depth,
                ctx.within,
            ));
        } else if let Some(split) = t.strip_prefix("--split-string=") {
            return Some(judge_line_at(split, cwd.as_deref(), ctx.depth, ctx.within));
        } else if t.starts_with('-')
            && !t.starts_with("--")
            && let Some(pos) = t[1..].find('S')
        {
            // A short-flag cluster hiding `S` (real getopt semantics:
            // the letters ride one word) — the rest of the cluster
            // after `S` IS the split string (`-iS'cmd'` · the lexer
            // already merged any quotes), or the NEXT word when `S`
            // closes the cluster (`-iS 'cmd'`).
            let attached = &t[1..][pos + 1..];
            if !attached.is_empty() {
                return Some(judge_line_at(
                    attached,
                    cwd.as_deref(),
                    ctx.depth,
                    ctx.within,
                ));
            }
            let script = words.get(k + 1)?;
            return Some(judge_line_at(
                &script.text,
                cwd.as_deref(),
                ctx.depth,
                ctx.within,
            ));
        } else if t.starts_with('-') || is_assignment(t) {
            k += 1;
        } else {
            break;
        }
    }
    // `env` starts the program it names: never the shell's own builtin.
    analyze_command(&words[k..], ctx.wrapped(), cwd)
}

/// The wrapper options that swallow the NEXT word as their value
/// (`sudo -u root …` · `nice -n 10 …` · `stdbuf -o L …`). Attached and
/// `--long=value` forms need no table: the value rides the flag's own
/// word and is skipped with it.
const WRAPPER_VALUE_FLAGS: &[&str] = &[
    "-n",           // nice (adjustment)
    "--adjustment", // nice
    "-u",
    "--user", // sudo
    "-g",
    "--group", // sudo
    "-h",
    "--host", // sudo
    "-p",
    "--prompt", // sudo
    "-C",
    "-T",
    "-t",
    "-r", // sudo (close-from · timeout · SELinux)
    "-o",
    "-e",
    "-i", // stdbuf
    "-a", // exec -a NAME
    "-f", // GNU time --format (short)
    "--output",
    "--format", // GNU time
];

/// The value-free wrappers (`sudo` · `nice` · `time` · `command` …):
/// the first non-option word is the real command — re-dispatch from
/// there, mirroring the `env` unwrap.
fn wrapper_command(words: &[&Tok], ctx: SegCtx, cwd: &mut Option<PathBuf>) -> Option<Verdict> {
    let mut k = 1;
    while k < words.len() {
        let t = words[k].text.as_str();
        if WRAPPER_VALUE_FLAGS.contains(&t) {
            k += 2; // the flag swallows the next word (`sudo -u root`)
        } else if t.starts_with('-') {
            k += 1; // boolean and attached forms ride one word (`-n10` · `--user=root`)
        } else {
            break;
        }
    }
    analyze_command(&words[k..], ctx, cwd)
}

/// `eval` with static text judges the text itself — the same bytes the
/// shell would re-parse (the arguments join on spaces, as eval does). A
/// dynamic or missing string is unknowable, VISIBLE. The directory is
/// unknown after it.
fn eval_command(words: &[&Tok], ctx: SegCtx, cwd: &mut Option<PathBuf>) -> Option<Verdict> {
    let rest = &words[1..];
    if rest.is_empty() {
        return None; // a bare `eval` runs nothing
    }
    // The text may move the shell: the directory is unknown after it.
    let start = cwd.take();
    if rest.iter().any(|w| w.dynamic) {
        return Some(Verdict::Unavailable(
            "eval rides an expansion — the guard judges static text, it never guesses".to_owned(),
        ));
    }
    let joined = rest
        .iter()
        .map(|w| w.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let mut here = start;
    Some(judge_line_in(&joined, &mut here, ctx.depth, ctx.within))
}

/// A `nika …` invocation: skip the global flags (`--plain` · `--color
/// never` — the options-before-`run` bypass), then only `run` is gated —
/// every other verb flows (the guard's whole jurisdiction is the run).
fn nika_command(words: &[&Tok], cwd: &mut Option<PathBuf>) -> Option<Verdict> {
    let mut idx = 1;
    while idx < words.len() {
        let t = words[idx].text.as_str();
        if t == "--color" || t == "--hyperlink" {
            idx += 2;
        } else if t.starts_with('-') {
            idx += 1;
        } else {
            break;
        }
    }
    if words.get(idx).is_none_or(|w| w.text != "run") {
        return None;
    }
    Some(parse_run(&words[idx + 1..], cwd))
}

/// The run's own flags that swallow the NEXT word as their value
/// (every other word that is not a flag is a positional — the first is
/// the workflow file; clap owns arity beyond that).
const VALUE_FLAGS: &[&str] = &[
    "--model",
    "--var",
    "--resume",
    "--resume-compat",
    "--from",
    "--answer",
    "--task",
    "--output",
    "--max-cost-usd",
];

/// What the run parser saw: the file token (None = the bare lazy door),
/// the `--model` override (dynamic values are never applied — a
/// variable is not a model id), the `--max-cost-usd` cap's presence.
struct RunSeen<'a> {
    file: Option<&'a Tok>,
    model: Option<String>,
    model_dynamic: bool,
    capped: bool,
}

/// Parse the words after `run` — `--flag value` and `--flag=value`
/// both honoured (a value flag's target is NEVER mistaken for the
/// workflow, the second split-bug class of the regex hook).
fn parse_run(args: &[&Tok], cwd: &mut Option<PathBuf>) -> Verdict {
    match scan_run(args) {
        Ok(seen) => judge_seen(&seen, cwd),
        Err(v) => v,
    }
}

/// The word walk — pure token classification, no judgement.
fn scan_run<'a>(args: &[&'a Tok]) -> Result<RunSeen<'a>, Verdict> {
    let mut seen = RunSeen {
        file: None,
        model: None,
        model_dynamic: false,
        capped: false,
    };
    let mut k = 0;
    while k < args.len() {
        let text = args[k].text.as_str();
        // `nika run --help` (and `-h` · `--version`) prints and exits: no
        // workflow runs, so there is nothing to judge and everything to
        // allow. Three gauntlet personas (2026-09-02) hit the bare-run
        // refusal here while trying to READ the verb's flags — the guard
        // was standing between a user and the help text.
        if matches!(text, "--help" | "-h" | "--version") {
            return Err(Verdict::Allow(format!(
                "`nika run {text}` prints and exits — no workflow runs"
            )));
        }
        if let Some(long) = text.strip_prefix("--") {
            let (name, inline) = long
                .split_once('=')
                .map_or((long, None), |(n, v)| (n, Some(v)));
            if VALUE_FLAGS.contains(&format!("--{name}").as_str()) {
                let (value, dynamic) = if let Some(v) = inline {
                    (v.to_owned(), args[k].dynamic)
                } else {
                    k += 1;
                    match args.get(k) {
                        Some(v) => (v.text.clone(), v.dynamic),
                        None => {
                            return Err(Verdict::Unavailable(format!(
                                "`--{name}` names no value — the run cannot be parsed"
                            )));
                        }
                    }
                };
                match name {
                    "model" => {
                        seen.model = Some(value);
                        seen.model_dynamic = dynamic;
                    }
                    "max-cost-usd" => seen.capped = true,
                    _ => {}
                }
            }
            // Unknown long flags are treated as boolean (clap owns the
            // refusal when they are not); a `--flag=value` form never
            // leaks its value into the positionals.
            k += 1;
            continue;
        }
        if text.starts_with('-') && text.len() > 1 {
            k += 1; // short flags — none on `run` takes a value
            continue;
        }
        if seen.file.is_none() {
            seen.file = Some(args[k]);
        }
        k += 1;
    }
    Ok(seen)
}

/// From the parsed run to the verdict: dynamic file/model forms are
/// UNKNOWABLE (visible), the bare form mirrors the lazy door, and a
/// resolvable file meets the in-process oracle.
fn judge_seen(seen: &RunSeen<'_>, cwd: &mut Option<PathBuf>) -> Verdict {
    let Some(file) = seen.file else {
        return bare_run(cwd.as_deref());
    };
    if file.dynamic {
        let what = if file.text.contains(['*', '?', '[']) {
            "a glob"
        } else {
            "an unexpanded variable"
        };
        return Verdict::Unavailable(format!(
            "the workflow path rides {what} (`{}`) — the guard judges the file a run names, it never guesses an expansion",
            file.text
        ));
    }
    if seen.model_dynamic && !seen.capped {
        return Verdict::Unavailable(
            "the --model value rides an unexpanded variable — priced or not, the guard cannot know"
                .to_owned(),
        );
    }
    let model = if seen.model_dynamic {
        None // a variable is not a model id — never applied (the cap already carries the law)
    } else {
        seen.model.as_deref()
    };
    let path = match resolve_path(&file.text, cwd.as_deref()) {
        Ok(p) => p,
        Err(v) => return v,
    };
    judge_file(&path, &file.text, model, seen.capped)
}

/// Relative paths join the EFFECTIVE cwd (the payload's, as `cd`
/// segments rewrote it); an unknown cwd resolves nothing.
fn resolve_path(file: &str, cwd: Option<&Path>) -> Result<PathBuf, Verdict> {
    let p = Path::new(file);
    if p.is_absolute() {
        return Ok(p.to_path_buf());
    }
    match cwd {
        Some(base) => Ok(base.join(p)),
        None => Err(Verdict::Unavailable(
            "the cwd is unknown (a `cd` the guard cannot follow) — a relative workflow path resolves to nothing"
                .to_owned(),
        )),
    }
}

/// Bare `nika run` mirrors the lazy door: exactly one workflow in the
/// workspace is the target; zero or several is unknowable (the run
/// itself refuses those — the guard says so VISIBLY, never waves one
/// through on a guess).
fn bare_run(cwd: Option<&Path>) -> Verdict {
    let Some(dir) = cwd else {
        return Verdict::Unavailable(
            "bare `nika run` with an unknown cwd — the lazy door cannot be mirrored".to_owned(),
        );
    };
    let mut budget = 4000usize;
    let mut paths = Vec::new();
    crate::verbs::probe::collect_workflow_paths(dir, dir, 4, &mut budget, &mut paths);
    paths.sort();
    match paths.len() {
        1 => {
            // collect_workflow_paths returns ROOT-RELATIVE paths — join
            // before judging (the welcome.rs run_gate law).
            let path = dir.join(&paths[0]);
            let display = path.display().to_string();
            judge_file(&path, &display, None, false)
        }
        0 => Verdict::Unavailable(
            "bare `nika run` names no file and no workflow lives here — nothing to judge"
                .to_owned(),
        ),
        n => Verdict::Unavailable(format!(
            "bare `nika run` names no file and several workflows live here ({n}) — the guard cannot know which would run"
        )),
    }
}

/// The in-process oracle on the EXACT file (the welcome.rs `run_gate`
/// fold, one gate up): unreadable = `guard_unavailable` (infrastructure,
/// visible) · unparseable = findings (deny) · red = deny with the
/// findings · priced without the cap = deny (P0-7) · anything else
/// flows. The guard JUDGES — it never executes the run.
fn judge_file(path: &Path, display: &str, model: Option<&str>, capped: bool) -> Verdict {
    let yaml = match read_workflow(path) {
        Ok(y) => y,
        Err(why) => {
            return Verdict::Unavailable(format!(
                "cannot read {display}: {why} — the guard never claims a check on bytes it cannot see"
            ));
        }
    };
    let wf = match nika_schema::parse(
        &yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    ) {
        Ok(wf) => wf,
        Err(e) => {
            return Verdict::Deny(format!(
                "{display} does not parse — PARSE ✗ [{}] {e}\nrepair, then re-check with the SAME oracle this gate used: nika check {display}",
                e.spec_code()
            ));
        }
    };
    let wf = match model {
        Some(m) => crate::verbs::with_model_override(&wf, m),
        None => wf,
    };
    let report = nika_check::check(&wf);
    if !report.is_clean() {
        return Verdict::Deny(red_reason(display, &report));
    }
    let priced = report
        .cost
        .tasks
        .iter()
        .filter_map(|t| t.model.as_deref())
        .find(|m| nika_catalog::find_pricing_for(m).is_some());
    match priced {
        Some(m) if !capped => Verdict::Deny(format!(
            "{display} runs on {m}, a METERED model (catalog list price), and the command carries no spend cap — an uncapped priced run never leaves the hook (P0-7)\nfix: nika run {display} --max-cost-usd <usd>"
        )),
        Some(m) => Verdict::Allow(format!("{display}: clean · priced ({m}) · capped")),
        None => Verdict::Allow(format!("{display}: clean · unpriced")),
    }
}

/// The workflow's size budget: the guard reads at most this many bytes of
/// the file a run names (the hook payload's own cap).
const MAX_WORKFLOW: u64 = MAX_PAYLOAD;

/// Why a workflow over [`MAX_WORKFLOW`] is not judged.
const OVER_BUDGET: &str = "over 4 MiB, more than the guard reads";

/// Read the workflow a run names, without ever waiting on it: only a
/// regular file of at most 4 MiB. The kind and size are read before the
/// open, so a FIFO, a socket or a device is refused unopened; the open
/// never waits (`O_NONBLOCK`), so a path swapped for a FIFO in between
/// cannot hold the judge either; the opened handle must still be a regular
/// file; and the read stops one byte past the budget, so a file that grows
/// meanwhile is refused rather than read whole. `Err` is the reason, worded
/// for the refusal.
fn read_workflow(path: &Path) -> Result<String, String> {
    use std::io::Read as _;
    let regular = |meta: &std::fs::Metadata| {
        if !meta.is_file() {
            Err("not a regular file".to_owned())
        } else if meta.len() > MAX_WORKFLOW {
            Err(OVER_BUDGET.to_owned())
        } else {
            Ok(())
        }
    };
    regular(&std::fs::metadata(path).map_err(|e| e.to_string())?)?;
    let file = open_without_waiting(path).map_err(|e| e.to_string())?;
    regular(&file.metadata().map_err(|e| e.to_string())?)?;
    let mut bytes = Vec::new();
    file.take(MAX_WORKFLOW + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_WORKFLOW {
        return Err(OVER_BUDGET.to_owned());
    }
    String::from_utf8(bytes).map_err(|_| "stream did not contain valid UTF-8".to_owned())
}

/// Open `path` read-only without blocking: on a FIFO with no writer the
/// open returns at once instead of waiting for one, and a terminal device
/// swapped in never becomes the guard's controlling terminal.
fn open_without_waiting(path: &Path) -> std::io::Result<std::fs::File> {
    #[cfg(unix)]
    {
        use nix::fcntl::{OFlag, open};
        use nix::sys::stat::Mode;
        open(
            path,
            OFlag::O_RDONLY | OFlag::O_CLOEXEC | OFlag::O_NONBLOCK | OFlag::O_NOCTTY,
            Mode::empty(),
        )
        .map(std::fs::File::from)
        .map_err(std::io::Error::from)
    }
    #[cfg(not(unix))]
    {
        std::fs::File::open(path)
    }
}

/// The deny reason for a red file — the conformance codes + the
/// boundary/builtin tally, capped at the protocol budget, ending with
/// the repair loop.
fn red_reason(display: &str, report: &nika_check::CheckReport) -> String {
    use std::fmt::Write as _;
    let mut reason = format!("nika check refuses {display}:");
    for v in report.conformance.iter().take(4) {
        let first = v.message.lines().next().unwrap_or_default();
        let _ = write!(reason, "\n  {} {first}", v.code);
    }
    let extra = report.extra_conformance_codes();
    if !extra.is_empty() {
        let codes: Vec<String> = extra.iter().map(ToString::to_string).collect();
        let _ = write!(
            reason,
            "\n  + {} boundary/builtin finding(s): {}",
            codes.len(),
            codes.join(" · ")
        );
    }
    if report.conformance.len() > 4 {
        let _ = write!(reason, "\n  … and {} more", report.conformance.len() - 4);
    }
    let _ = write!(
        reason,
        "\nrepair, then re-check with the SAME oracle this gate used: nika check {display}"
    );
    let mut end = reason.len().min(PROTOCOL_BUDGET);
    while !reason.is_char_boundary(end) {
        end -= 1;
    }
    reason.truncate(end);
    reason
}

/// The dialect sniff: the PARSED JSON decides — a top-level
/// `hook_event_name` string is Claude Code's (Codex emits it
/// verbatim). It was absent from the Cursor payloads this was written
/// against; Cursor's hooks documentation, read on 2026-11-26, lists it
/// among the base fields every hook receives
/// (<https://cursor.com/docs/hooks>), so such a payload is answered in
/// the Claude Code shape. The raw substring is only the
/// fallback for a payload that is not JSON at all (a MALFORMED Claude
/// payload still degrades into the Claude shape). Sniffing the raw
/// bytes first would let the COMMAND text spoof the envelope (audit
/// 2026-07-31): a Cursor payload whose command embeds the literal
/// marker would answer in a shape the host cannot parse.
fn payload_dialect(raw: &str) -> Dialect {
    match serde_json::from_str::<serde_json::Value>(raw) {
        Ok(v) => {
            if v.get("hook_event_name").and_then(|h| h.as_str()).is_some() {
                Dialect::Claude
            } else {
                Dialect::Generic
            }
        }
        Err(_) if raw.contains("hook_event_name") => Dialect::Claude,
        Err(_) => Dialect::Generic,
    }
}

/// Parse the host hook payload: Cursor's flat `{command, cwd}` or
/// Claude Code's `{tool_input:{command}, cwd}` (Codex emits the Claude
/// dialect verbatim). A payload the guard cannot read is
/// `guard_unavailable` — VISIBLE, never a silent pass.
fn parse_payload(raw: &str) -> Result<Input, Verdict> {
    let v: serde_json::Value = serde_json::from_str(raw).map_err(|e| {
        // Scope requires decoding the command. Raw substring absence is
        // not a proof: JSON escaping and shell quoting can hide the name.
        Verdict::Unavailable(format!(
            "the hook payload is not JSON ({e}) — the host sent something the guard cannot read"
        ))
    })?;
    let command = v.get("command").and_then(|c| c.as_str()).or_else(|| {
        v.get("tool_input")
            .and_then(|t| t.get("command"))
            .and_then(|c| c.as_str())
    });
    let Some(command) = command else {
        // An unsupported host shape is an integration failure, not an
        // unrelated command. Valid parsed unrelated commands still reach
        // judge_line and return NotOurs without changing host permissions.
        return Err(Verdict::Unavailable(
            "the hook payload carries no command — nothing to judge".to_owned(),
        ));
    };
    let cwd = v
        .get("cwd")
        .and_then(|c| c.as_str())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    Ok(Input {
        line: command.to_owned(),
        cwd,
        dialect: payload_dialect(raw),
    })
}

/// The hook protocol render.
///
/// Two verdicts used to share one arm, and they are not the same claim.
/// `NotOurs` means there is no `nika run` in the command at all — this
/// guard has no opinion and never looked. `Allow` means a run was
/// judged and found clean. Lumping them emitted `{"permission":"allow"}`
/// for `ls`, for `rm -rf`, for every shell command in the session:
/// installing the nika kit changed how the host treats commands that
/// have nothing to do with nika, which is authority the kit has no
/// business taking.
///
/// So `NotOurs` is `{}` on BOTH wires — the bytes that say « behave as
/// if this hook were not installed ». It is already what the Claude
/// lane emitted, for the reason stated right here in the old comment:
/// the hook teaches, it never widens the user's own permission flow.
/// The generic lane simply did not follow its own rule.
///
/// `Allow` keeps its affirmative on the generic wire, because that one
/// is EARNED — a file the ladder just saw clean. Cursor's docs define
/// `"allow"` as « to proceed » and are silent (checked 2026-08-02 at
/// cursor.com/docs/agent/hooks) on whether it skips the user's
/// confirmation, on what a no-opinion answer looks like, and on how
/// several hooks combine. Under that silence the guard claims only what
/// it measured.
///
/// Deny AND `guard_unavailable` are both denial-SHAPED: an unjudged run
/// never gets the guard's allow, and the reason names the degradation.
fn render_hook(verdict: &Verdict, dialect: Dialect) -> String {
    match verdict {
        Verdict::NotOurs => "{}".to_owned(),
        Verdict::Allow(_) => match dialect {
            Dialect::Claude => "{}".to_owned(),
            Dialect::Generic => r#"{"permission":"allow"}"#.to_owned(),
        },
        Verdict::Deny(reason) => deny_json(reason, dialect),
        Verdict::Unavailable(reason) => deny_json(&format!("guard_unavailable: {reason}"), dialect),
    }
}

/// The two denial envelopes — built through `serde_json`, never
/// hand-interpolated (findings carry quotes and newlines).
fn deny_json(reason: &str, dialect: Dialect) -> String {
    match dialect {
        Dialect::Claude => serde_json::json!({
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "deny",
                "permissionDecisionReason": reason,
            }
        })
        .to_string(),
        Dialect::Generic => serde_json::json!({
            "permission": "deny",
            "agent_message": reason,
            "user_message": "nika run blocked by the nika guard — repair what the reason names, then rerun.",
        })
        .to_string(),
    }
}

/// The operator reading — one painted line per verdict class.
fn render_human(verdict: &Verdict, theme: Theme) -> String {
    match verdict {
        Verdict::NotOurs => format!(
            "{} — not a nika run (the guard has no opinion)\n",
            theme.paint(Role::Dim, "allow")
        ),
        Verdict::Allow(why) => format!("{} — {why}\n", theme.paint(Role::Good, "allow")),
        Verdict::Deny(why) => format!("{} — {why}\n", theme.paint(Role::Bad, "deny")),
        Verdict::Unavailable(why) => {
            format!("{} — {why}\n", theme.paint(Role::Bad, "guard_unavailable"))
        }
    }
}

/// The exit class of a verdict: allow/no-opinion `0` · deny `2` (a FILE
/// finding) · `guard_unavailable` `3` (the environment failed the judge).
fn exit_of(verdict: &Verdict) -> u8 {
    match verdict {
        Verdict::NotOurs | Verdict::Allow(_) => exit::OK,
        Verdict::Deny(_) => exit::FILE,
        Verdict::Unavailable(_) => exit::ENV,
    }
}

/// Render + grade one verdict — the single fold every input path ends in.
fn finish(verdict: &Verdict, dialect: Dialect, human: bool, theme: Theme) -> VerbOutput {
    // W8 metrics (audit UX 2026-07-30): an ALLOW hands the run back to
    // the human — the guard-side half of human_run_handoff (welcome's
    // run CTA is the other). Content-free · off unless NIKA_METRICS=1.
    if matches!(verdict, Verdict::Allow(_)) {
        crate::metrics::record_if_enabled(
            crate::metrics::EventKind::HumanRunHandoff,
            crate::metrics::Facts {
                handoff: Some(crate::metrics::Handoff::GuardAllow),
                ..crate::metrics::Facts::none()
            },
        );
    }
    let text = if human {
        render_human(verdict, theme)
    } else {
        render_hook(verdict, dialect)
    };
    VerbOutput {
        text,
        code: exit_of(verdict),
    }
}

/// Judge one already-parsed input.
fn evaluate(input: &Input, human: bool, theme: Theme) -> VerbOutput {
    let verdict = judge_line(&input.line, input.cwd.as_deref());
    finish(&verdict, input.dialect, human, theme)
}

/// The `nika guard` verb. `--stdin` reads the host hook payload (the
/// shim's wire); `--command <line>` judges one shell command line
/// directly. The default output is the hook JSON protocol; `--human` is
/// the operator reading. The run belongs to the human: guard JUDGES, it
/// never executes.
#[must_use]
pub fn run(
    stdin: bool,
    command: Option<&str>,
    cwd: Option<&str>,
    human: bool,
    theme: Theme,
) -> VerbOutput {
    if stdin {
        let raw = match read_payload(&mut std::io::stdin()) {
            Ok(raw) => raw,
            Err((raw, why)) => {
                let v = Verdict::Unavailable(why);
                return finish(&v, payload_dialect(&raw), human, theme);
            }
        };
        return match parse_payload(&raw) {
            Ok(input) => evaluate(&input, human, theme),
            Err(v) => finish(&v, payload_dialect(&raw), human, theme),
        };
    }
    let Some(line) = command else {
        return VerbOutput::env(
            "guard: pass --stdin (the hook wire) or --command <line>".to_owned(),
        );
    };
    let cwd = cwd
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok());
    let input = Input {
        line: line.to_owned(),
        cwd,
        dialect: Dialect::Generic,
    };
    evaluate(&input, human, theme)
}

#[cfg(test)]
mod case_tests;
#[cfg(test)]
mod cwd_tests;
#[cfg(test)]
mod tests;
