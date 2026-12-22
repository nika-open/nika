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
//!
//! The guard reads the lines that name nika, and those where `run` follows a
//! command the shell computes. It judges each run it finds there, and refuses
//! what it finds and cannot read. The engine's permits hold every run,
//! whatever started it.
//!
//! The guard is a member of the `nika-cli` unit (ADR-162), which re-exports
//! this crate as `nika_cli::verbs::guard`: one public function, [`run`].

#![forbid(unsafe_code)]
#![cfg_attr(
    test,
    allow(clippy::unwrap_used, clippy::expect_used, clippy::unreachable)
)]

use std::path::{Path, PathBuf};

use nika_cli_host::output::{VerbOutput, exit};
use nika_cli_host::{metrics, probe};
use nika_display::theme::{Role, Theme};

mod arm;
mod ask;
mod audit;
mod computed;
mod count;
mod cwd;
mod flow;
mod lex;
mod script;
mod span;
mod unread;
mod value;
mod wrap;
mod xargs;

use ask::{Ask, RunSeen};
use computed::{brace_command, called_with, computed_command};
use count::{ONE_READING, reads_on, too_long};
use flow::Cases;
use lex::{Op, Seg, Tok, lex, segments, strip_redirects};
use script::{eval_command, shell_script, trap_command};
use unread::{bounded, names_nika, quoted, unread};
use xargs::xargs_command;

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
    /// claim that the check passed (the P0-15 fail-open class). On a line
    /// that nowhere names nika it is no opinion (`unread`).
    Unavailable(String),
    /// The same, where the line shows a run the guard cannot judge: refused
    /// whatever the line names. Only the judgement of a line holds this
    /// one; its answer is [`Verdict::Unavailable`].
    Shown(String),
}

impl Verdict {
    /// Whether the line is refused.
    fn refuses(&self) -> bool {
        matches!(self, Self::Deny(_) | Self::Unavailable(_) | Self::Shown(_))
    }

    /// The reason of a refusal, or what an allowed run is.
    fn why(&self) -> &str {
        match self {
            Self::NotOurs => "",
            Self::Allow(why) | Self::Deny(why) | Self::Unavailable(why) | Self::Shown(why) => why,
        }
    }

    /// The same refusal for another reason: a run the first one found is
    /// shown still.
    fn told(&self, why: String) -> Self {
        match self {
            Self::Deny(_) | Self::Shown(_) => Self::Shown(why),
            _ => Self::Unavailable(why),
        }
    }

    /// The same refusal, of a run the line shows.
    fn told_shown(self) -> Self {
        match self {
            Self::Unavailable(why) => Self::Shown(why),
            other => other,
        }
    }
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
    /// The line runs on another machine, whose files are not here.
    remote: bool,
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
    assigned_name(t).is_some()
}

/// The variable a word assigns: `NAME=value`, `NAME+=value`, or an item of
/// an array (`NAME[i]=value`).
fn assigned_name(t: &str) -> Option<&str> {
    let end = t.find(|c: char| !c.is_ascii_alphanumeric() && c != '_')?;
    let (name, rest) = t.split_at(end);
    let assigns = rest.starts_with('=')
        || rest.starts_with("+=")
        || (rest.starts_with('[') && (rest.contains("]=") || rest.contains("]+=")));
    (assigns && !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit())).then_some(name)
}

/// The executable's basename — `/usr/local/bin/nika run …` IS a nika
/// invocation (the absolute-path bypass, P0-15).
fn basename(t: &str) -> &str {
    t.rsplit('/').next().unwrap_or(t)
}

/// Judge one whole command line: every effective `nika run` it contains
/// must pass — the worst verdict wins (a deny anywhere denies; an
/// unjudgeable run is visible; a judged-clean run flows). A line the guard
/// cannot read is refused when it names nika anywhere, or shows a run; on
/// any other line the guard has no opinion.
fn judge_line(line: &str, cwd: Option<&Path>) -> Verdict {
    count::start();
    value::start();
    match judge_line_at(line, cwd, 0, Within::default()) {
        Verdict::Shown(why) => Verdict::Unavailable(why),
        Verdict::Unavailable(_) if !names_nika(line) => Verdict::NotOurs,
        verdict => verdict,
    }
}

/// What a line inherits from where it runs: inside `sh -c` / `dash -c`
/// (dash has no `pushd`, `builtin` or `time` keyword; the line a hook
/// sends runs in bash or zsh), and whether an enclosing line sets `CDPATH`.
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
    Verdict::Unavailable(unread(
        &format!(
            "the command nests more than {MAX_NESTING} levels deep — the guard stops reading there"
        ),
        "run the inner command on a line of its own",
    ))
}

/// [`judge_line`] at a nesting `depth`, from a copy of `cwd`: what the
/// line does to its directory stays inside it (a substitution · `sh -c` · an
/// `eval`, after which the directory is unknown). Every command substitution
/// is judged where it sits (it runs before its command: `X=$(nika run x)`).
fn judge_line_at(line: &str, cwd: Option<&Path>, depth: usize, within: Within) -> Verdict {
    if depth > MAX_NESTING {
        return too_deep();
    }
    if !reads_on(line.len()) {
        return too_long();
    }
    let read = |cases| segments(lex(line, cases), cases);
    let segs = read(Cases::Read);
    let verdict = judge_segments(line, &segs, cwd, depth, within);
    // The bash 3.2 of macOS ends a `$( … )` at the first pattern of a
    // `case` in it, and reads the rest of the line as commands: a run it
    // would find there counts too.
    if !line.contains("case") {
        return verdict;
    }
    let counted = read(Cases::Counted);
    if counted == segs {
        return verdict;
    }
    let other = judge_segments(line, &counted, cwd, depth, within);
    if matches!(other, Verdict::Deny(_) | Verdict::Shown(_)) {
        fold(vec![verdict, other])
    } else {
        verdict
    }
}

/// [`judge_line_at`], once the line is cut into commands.
fn judge_segments(
    line: &str,
    segs: &[Seg],
    cwd: Option<&Path>,
    depth: usize,
    within: Within,
) -> Verdict {
    let _scope = value::open(segs);
    let shape = cwd::Shape::of(line, segs, within.posix);
    let within = Within {
        cdpath: within.cdpath || shape.cdpath,
        ..within
    };
    // The directory of the line's own shell, or `None` (see [`cwd`]).
    let mut eff = cwd.map(Path::to_path_buf);
    let mut track = cwd::Track::default();
    if shape.in_shell {
        track.lose(&mut eff);
    }
    let mut verdicts = Vec::new();
    if segs.iter().flat_map(|seg| &seg.toks).any(|t| t.unclosed) {
        verdicts.push(Verdict::Unavailable(unread(
            "the line opens a quote, an expansion or an array and never closes it — the guard cannot tell its commands from its text",
            "close it",
        )));
    }
    for (i, seg) in segs.iter().enumerate() {
        value::at(i);
        if !track.enter(seg, MAX_NESTING, &mut eff) {
            verdicts.push(too_deep());
            break;
        }
        for sub in seg.toks.iter().flat_map(|t| &t.subs) {
            verdicts.push(judge_line_at(sub, eff.as_deref(), depth + 1, within));
        }
        let mut here = eff.clone();
        verdicts.extend(analyze_segment(seg, &mut here, depth, within));
        let background = cwd::list_end(segs, i) == Some(Op::Background);
        track.leave(seg, shape, background, here, &mut eff);
    }
    fold(verdicts)
}

/// A subshell paren the lexer emitted — a quoted `")"` stays a word.
fn is_paren(t: &Tok, which: &str) -> bool {
    t.op == Some(Op::Paren) && t.text == which
}

/// The worst-of fold: first deny > first run shown > first unavailable >
/// first allow > no opinion.
fn fold(verdicts: Vec<Verdict>) -> Verdict {
    let mut shown = None;
    let mut unavailable = None;
    let mut allow = None;
    for v in verdicts {
        match v {
            Verdict::Deny(_) => return v,
            Verdict::Shown(_) if shown.is_none() => shown = Some(v),
            Verdict::Unavailable(_) if unavailable.is_none() => unavailable = Some(v),
            Verdict::Allow(_) if allow.is_none() => allow = Some(v),
            _ => {}
        }
    }
    shown.or(unavailable).or(allow).unwrap_or(Verdict::NotOurs)
}

/// What joins a segment to its neighbours — the facts the dispatch
/// needs beyond the words: a pipe ANYWHERE (the `cd` subshell law), a
/// pipe INTO the segment (the shell's stdin is another command's
/// output), and a script FEED (the shell's commands ride bytes the
/// line does not show) — and how deep the dispatch already nests.
#[derive(Debug, Clone, Copy)]
// Independent facts about one command, not a state machine.
#[allow(clippy::struct_excessive_bools)]
struct SegCtx {
    piped: bool,
    fed_by_pipe: bool,
    feed: Option<Feed>,
    /// What feeds the command feeds the block around it (`x | { …; }`).
    by_block: bool,
    depth: usize,
    /// The command reached the line's own shell as its bare name, with no
    /// prefix assignment, no wrapper but `builtin`, and no redirect that
    /// can fail: only then does a `cd` move the directory the guard
    /// follows ([`cwd`]).
    plain: bool,
    within: Within,
    reading: Reading,
    written: Written,
}

/// Which reading of a wrapper's words a command is met in ([`wrap`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reading {
    /// As the wrapper reads them.
    First,
    /// Once more, behind an option the guard does not know: every later
    /// word is taken as the command it may be, and a wrapper met there
    /// reads once.
    Second,
}

/// Which of a wrapper's words a reading takes ([`wrap`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Written {
    /// Every word the line writes.
    Whole,
    /// All but a word the shell may leave out, where the wrapper wants a
    /// duration or a number and the next word is one (`timeout $T 5 …`):
    /// the wrapper reads on, and the guard reads as strictly as it reads
    /// the whole line.
    Fitted,
    /// All but such a word where any word may take its place (`env -u $X
    /// FOO …`): a guess, in which only a run the line shows counts.
    Guessed,
}

impl Written {
    /// The reading that leaves one more word out: a guess, unless the next
    /// word fits the place and no guess was made on the way.
    fn less(self, fitted: bool) -> Self {
        if fitted && self != Self::Guessed {
            Self::Fitted
        } else {
            Self::Guessed
        }
    }
}

impl SegCtx {
    /// Whether bytes the line does not show reach the command as its stdin.
    fn fed(self) -> bool {
        self.fed_by_pipe || self.feed.is_some()
    }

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
    let feeds = |here: fn(&str) -> bool| {
        seg.toks.iter().enumerate().any(|(k, t)| {
            t.op == Some(Op::Redirect) && here(&t.text) && !cwd::reads_nothing(&seg.toks[k..])
        })
    };
    let fed_by_pipe = seg.before == Some(Op::Pipe);
    let feed = if feeds(|t| t.contains("<<")) {
        // `<<` with or without an fd prefix (`0<<EOF`).
        Some(Feed::Heredoc)
    } else if feeds(|t| t.contains('<')) {
        Some(Feed::Redirect)
    } else {
        None
    };
    // A command that names no input of its own reads its block's.
    let block = seg.fed.filter(|_| !fed_by_pipe && feed.is_none());
    let ctx = SegCtx {
        piped: fed_by_pipe || seg.after == Some(Op::Pipe),
        fed_by_pipe: fed_by_pipe || block == Some(Op::Pipe),
        feed: feed.or((block == Some(Op::Redirect)).then_some(Feed::Redirect)),
        by_block: block.is_some(),
        depth,
        plain: cwd::sure_redirects(&seg.toks),
        within,
        reading: Reading::First,
        written: Written::Whole,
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
    if !reads_on(words.len().saturating_add(ONE_READING)) {
        *cwd = None;
        return Some(too_long());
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
        let first = words.first()?;
        if is_assignment(&first.text) {
            // A prefix assignment can stop the command (a readonly name).
            ctx = ctx.wrapped();
            words = &words[1..];
            continue;
        }
        if first.dynamic {
            // It may be a `cd`: the directory is unknown after it.
            let start = cwd.take();
            return computed_command(words, ctx, start.as_deref());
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
        if first.brace && !opener && Known::of(&name).is_none() {
            return brace_command(first, &words[1..], ctx);
        }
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
        // `coproc NAME ( … )`: the name is no command.
        if name == "coproc" && words.get(1).is_some_and(|w| opens_a_list(w)) {
            words = &words[1..];
        }
    };
    // A `)` closes the command (`(nika run x)`): the words after it are
    // a body, never this command's argv.
    let close = words
        .iter()
        .position(|w| is_paren(w, ")"))
        .unwrap_or(words.len());
    dispatch(&name, &words[..close], ctx, cwd).or_else(|| trailing_body(words, ctx, cwd))
}

/// Whether a word opens a list of commands in place: `(`, `{`, or the
/// keyword of a loop or a test.
fn opens_a_list(word: &Tok) -> bool {
    is_paren(word, "(")
        || (word.op.is_none()
            && !word.quoted
            && matches!(word.text.as_str(), "{" | "if" | "while" | "until"))
}

/// The commands whose own words the guard reads.
#[derive(Clone, Copy)]
enum Known {
    /// Tracked, never judged ([`cwd`]).
    Dir,
    /// A file the shell runs: the directory is unknown after it.
    Sourced,
    Builtin,
    Shell,
    /// `nika-cli` is the same binary under its cargo target name —
    /// a dev-shop agent invoking the debug build rode straight past
    /// the guard as `{}` no-opinion (gauntlet 08-01, Marc: P0-15's
    /// uncapped-priced-run deny never fired, and nothing engine-side
    /// caps an advisory-profile run). Same judge, both spellings.
    Nika,
    /// The wrappers — the first word their own options and settings
    /// leave is the real command ([`wrap`]), under the program's name
    /// or the `g`-prefixed one Homebrew gives the GNU program. `op` and
    /// `mise` are wrappers through one command of theirs (`op run` · `mise
    /// exec`), and start nothing else; `dotenv` is python-dotenv's or npm's,
    /// and both readings are judged.
    /// `time` is a keyword in one place and a program in another;
    /// `command` runs a builtin in bash and the program of that name in
    /// zsh; the others start another program.
    Wrapper,
    /// `exec` replaces the shell or changes its descriptors: the
    /// directory is unknown after it.
    Exec,
    /// zsh's `repeat N cmd …` — the command follows one value.
    Repeat,
    Eval,
    /// The shell runs its text on a signal, or when it ends.
    Trap,
    /// Executors whose argv rides stdin or a find expression.
    Xargs,
    Find,
}

impl Known {
    fn of(name: &str) -> Option<Self> {
        Some(match name {
            "cd" | "pushd" | "popd" | "chdir" => Self::Dir,
            "source" | "." => Self::Sourced,
            "builtin" => Self::Builtin,
            "sh" | "bash" | "zsh" | "dash" | "ksh" | "ksh93" | "mksh" => Self::Shell,
            "nika" | "nika-cli" => Self::Nika,
            "env" | "genv" | "command" | "nice" | "gnice" | "nohup" | "gnohup" | "sudo"
            | "stdbuf" | "gstdbuf" | "setsid" | "time" | "gtime" | "timeout" | "gtimeout"
            | "caffeinate" | "doas" | "arch" | "op" | "dotenv" | "mise" => Self::Wrapper,
            "exec" => Self::Exec,
            "repeat" => Self::Repeat,
            "eval" => Self::Eval,
            "trap" => Self::Trap,
            "xargs" => Self::Xargs,
            "find" => Self::Find,
            _ => return None,
        })
    }
}

/// The dispatch on the command's basename — `None` when the command is
/// no affair of the guard's (a loop header · a `case` header · any
/// non-nika command: their bodies are segments of their own). A function
/// of the line may run the words it is called with ([`called_with`]).
fn dispatch(name: &str, words: &[&Tok], ctx: SegCtx, cwd: &mut Option<PathBuf>) -> Option<Verdict> {
    let Some(known) = Known::of(name) else {
        return called_with(name, words, ctx);
    };
    // The guard reads on from this command's own words, once for every
    // command a wrapper's words may hold: their bytes count.
    if !reads_on(count::bytes(words)) {
        *cwd = None;
        return Some(too_long());
    }
    match known {
        Known::Dir => {
            cwd::apply_dir(name, words, ctx, cwd);
            None
        }
        Known::Sourced => {
            *cwd = None;
            None
        }
        Known::Builtin => builtin_command(words, ctx, cwd),
        Known::Shell => shell_script(words, ctx, cwd),
        Known::Nika => nika_command(words, cwd),
        Known::Wrapper => wrap::command(name, words, ctx.wrapped(), cwd),
        Known::Exec => {
            let verdict = wrap::command(name, words, ctx.wrapped(), cwd);
            *cwd = None;
            verdict
        }
        Known::Repeat => analyze_command(words.get(2..).unwrap_or_default(), ctx.wrapped(), cwd),
        Known::Eval => eval_command(words, ctx, cwd),
        Known::Trap => trap_command(words, ctx),
        Known::Xargs => xargs_command(words, ctx, cwd.as_deref()),
        Known::Find => find_command(words, ctx, cwd.as_deref()),
    }
}

/// A body after a header on the same segment — a function (`f() { …` ·
/// `function f { …`), a `case` arm (`a) …`), a zsh short form
/// (`if [[ … ]] { …` · `for f (a b) …`): the words after the first `{`
/// or `)` are a command, and so are those after the `]]` or the `((…))` of
/// a test (`if [[ … ]] cmd` · `while (( … )) cmd`). That body may never
/// run, so a `cd` in it leaves the cwd UNKNOWN, never moved.
fn trailing_body(words: &[&Tok], ctx: SegCtx, cwd: &mut Option<PathBuf>) -> Option<Verdict> {
    let is = |w: &Tok, text: &str| w.op.is_none() && !w.quoted && w.text == text;
    let first = words.first()?;
    let at = if is(first, "((") {
        0
    } else if let Some(end) = words.iter().position(|w| is(w, "]]")) {
        end
    } else {
        1 + words
            .iter()
            .skip(1)
            .position(|w| is_paren(w, ")") || (w.op.is_none() && w.text == "{"))?
    };
    let mut scratch = cwd.clone();
    let verdict = analyze_command(&words[at + 1..], ctx, &mut scratch);
    if scratch != *cwd {
        *cwd = None;
    }
    verdict
}

/// What the guard makes of `words`, run as a command by an executor (`find
/// -exec` · `xargs`) on words of its own — `None` when they are no affair of
/// the guard's: the dispatch itself decides (nika · a shell · a wrapper · an
/// expansion), on a scratch cwd.
fn judged(words: &[&Tok], ctx: SegCtx, cwd: Option<&Path>) -> Option<Verdict> {
    let mut scratch = cwd.map(Path::to_path_buf);
    analyze_command(words, ctx, &mut scratch).filter(|v| *v != Verdict::NotOurs)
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
            if let Some(found) = judged(&words[k..end], ctx, cwd) {
                return Some(found.told(unread(
                    "`find -exec` runs a judged command on paths only find knows — the guard cannot see them",
                    "run nika on each file by its name",
                )));
            }
            k = end + 1;
        }
    }
    None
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

/// A `nika …` invocation: skip the global flags (`--plain` · `--color
/// never` — the options-before-`run` bypass), then only `run` is gated —
/// every other verb flows (the guard's whole jurisdiction is the run). A
/// word the shell computes where the verb stands may be `run`, or no word
/// at all with `run` behind it (`nika $V wf.nika` · `nika $X run
/// wf.nika`): the guard never guesses it.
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
    let verb = words.get(idx)?;
    if verb.dynamic || verb.brace {
        return Some(Verdict::Shown(unread(
            &format!(
                "nika's verb rides an expansion ({}) — the guard judges the run a line names, it never guesses an expansion",
                quoted(&verb.text)
            ),
            "write the verb and the workflow's path in full (`nika run FILE`)",
        )));
    }
    if verb.text != "run" {
        return None;
    }
    Some(ask::scan(words, idx).map_or_else(|v| v, |seen| judge_seen(&seen, cwd.as_deref())))
}

/// From the parsed run to the verdict: dynamic file/model forms are
/// UNKNOWABLE (visible), the bare form mirrors the lazy door, and a
/// resolvable file meets the in-process oracle.
fn judge_seen(seen: &RunSeen<'_>, cwd: Option<&Path>) -> Verdict {
    if seen.model_dynamic && !seen.ask.capped && !seen.ask.plans {
        return Verdict::Shown(unread(
            "the --model value rides an unexpanded variable — priced or not, the guard cannot know",
            "write the model's name, or cap the run with `--max-cost-usd <usd>`",
        ));
    }
    let Some(file) = seen.file else {
        return bare_run(cwd, &seen.ask);
    };
    if file.dynamic || file.brace {
        let what = if file.text.contains(['*', '?', '[']) {
            "a glob"
        } else if file.dynamic {
            "an unexpanded variable"
        } else {
            "a brace list"
        };
        return Verdict::Shown(unread(
            &format!(
                "the workflow path rides {what} ({}) — the guard judges the file a run names, it never guesses an expansion",
                quoted(&file.text)
            ),
            "write the file's own path",
        ));
    }
    match resolve_path(&file.text, cwd) {
        Ok(path) => judge_file(&path, &file.text, (cwd, false), &seen.ask),
        Err(v) => v,
    }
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
        None => Err(Verdict::Shown(unread(
            "the cwd is unknown (after a `cd` the guard cannot follow, a sourced file, a trap, a function or a command held in a variable, or under a wrapper that starts the command elsewhere) — a relative workflow path resolves to nothing",
            "write the workflow's full path, or `cd` to a folder the line spells out",
        ))),
    }
}

/// Bare `nika run` mirrors the lazy door: exactly one workflow in the
/// workspace is the target; zero or several is unknowable (the run
/// itself refuses those — the guard says so VISIBLY, never waves one
/// through on a guess). What the run `ask`s holds for the workflow found.
fn bare_run(cwd: Option<&Path>, ask: &Ask) -> Verdict {
    let Some(dir) = cwd else {
        return Verdict::Shown(unread(
            "bare `nika run` with an unknown cwd — the lazy door cannot be mirrored",
            "name the workflow by its full path",
        ));
    };
    count::folder_once(dir, ask, || lazy_door(dir, ask))
}

/// The one workflow of `dir`, judged, or why there is none to judge.
fn lazy_door(dir: &Path, ask: &Ask) -> Verdict {
    let entries = 4000usize;
    let mut budget = entries;
    let mut paths = Vec::new();
    probe::collect_workflow_paths(dir, dir, 4, &mut budget, &mut paths);
    // The folder is read as the line is: the entries walked count.
    if !reads_on(entries - budget) {
        return too_long();
    }
    paths.sort();
    match paths.len() {
        1 => {
            // collect_workflow_paths returns ROOT-RELATIVE paths — join
            // before judging (the welcome.rs run_gate law).
            let path = dir.join(&paths[0]);
            let display = path.display().to_string();
            judge_file(&path, &display, (Some(dir), true), ask)
        }
        0 => Verdict::Shown(unread(
            "bare `nika run` names no file and no workflow lives here — nothing to judge",
            "name the workflow (`nika run FILE`)",
        )),
        n => Verdict::Shown(unread(
            &format!(
                "bare `nika run` names no file and several workflows live here ({n}) — the guard cannot know which would run"
            ),
            "name the one to run (`nika run FILE`)",
        )),
    }
}

/// The in-process oracle on the EXACT file (the welcome.rs `run_gate`
/// fold, one gate up): unreadable = `guard_unavailable` (infrastructure,
/// visible) · unparseable = findings (deny) · red = deny with the
/// findings · priced without the cap = deny (P0-7) · anything else
/// flows. The guard JUDGES — it never executes the run. `found`: the line
/// names no workflow, and this is the one its folder holds.
fn judge_file(
    path: &Path,
    display: &str,
    (cwd, found): (Option<&Path>, bool),
    ask: &Ask,
) -> Verdict {
    count::file_once(path, display, (cwd, ask), || {
        audit::judge(path, display, (cwd, found), ask)
    })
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
    bounded(reason)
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
/// dialect, where `cwd` is the folder of the call itself, and marks a call
/// that runs on another machine). A payload the guard cannot read is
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
        .map(PathBuf::from)
        .filter(|folder| folder.is_absolute());
    Ok(Input {
        line: command.to_owned(),
        cwd,
        remote: v.get("tool_target_is_remote") == Some(&serde_json::Value::Bool(true)),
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
        Verdict::Unavailable(reason) | Verdict::Shown(reason) => {
            deny_json(&format!("guard_unavailable: {reason}"), dialect)
        }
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
        Verdict::Unavailable(why) | Verdict::Shown(why) => {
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
        Verdict::Unavailable(_) | Verdict::Shown(_) => exit::ENV,
    }
}

/// Render + grade one verdict — the single fold every input path ends in.
fn finish(verdict: &Verdict, dialect: Dialect, human: bool, theme: Theme) -> VerbOutput {
    // W8 metrics (audit UX 2026-07-30): an ALLOW hands the run back to
    // the human — the guard-side half of human_run_handoff (welcome's
    // run CTA is the other). Content-free · off unless NIKA_METRICS=1.
    if matches!(verdict, Verdict::Allow(_)) {
        metrics::record_if_enabled(
            metrics::EventKind::HumanRunHandoff,
            metrics::Facts {
                handoff: Some(metrics::Handoff::GuardAllow),
                ..metrics::Facts::none()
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

/// Judge one already-parsed input. A run on another machine is judged by no
/// file of this one.
fn evaluate(input: &Input, human: bool, theme: Theme) -> VerbOutput {
    let verdict = match judge_line(&input.line, input.cwd.as_deref()) {
        verdict if !input.remote || verdict == Verdict::NotOurs => verdict,
        _ => Verdict::Unavailable(unread(
            "the command runs on another machine — the guard reads the workflows of this one",
            "run it on this machine, or ask the person to start it there",
        )),
    };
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
        remote: false,
        dialect: Dialect::Generic,
    };
    evaluate(&input, human, theme)
}

#[cfg(test)]
mod ask_tests;
#[cfg(test)]
mod audit_tests;
#[cfg(test)]
mod case_tests;
#[cfg(test)]
mod cwd_tests;
#[cfg(test)]
mod forms_tests;
#[cfg(test)]
mod payload_tests;
#[cfg(test)]
mod read_tests;
#[cfg(test)]
mod scan_tests;
#[cfg(test)]
mod shell_tests;
#[cfg(test)]
mod subst_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod unread_tests;
#[cfg(test)]
mod verb_tests;
#[cfg(test)]
mod wrap_tests;
