// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A wrapper runs the command that follows its own words (`env` · `sudo`
//! · `nice` · `command` · `nohup` · `stdbuf` · `setsid` · `time` ·
//! `timeout` · `exec`, and the `g`-prefixed GNU names Homebrew installs;
//! `caffeinate` · `doas` · `arch`; `op run` · `dotenv` · `mise exec`).
//! Each has its own grammar: the options that take a value and those that
//! take none, those that start the command in another directory or under
//! another root, the words that set a variable, for `env` the string it
//! splits into words of its own, and for `mise` the line a shell runs.
//! The guard reads those words as the wrapper does, then judges the
//! command they leave. Two programs answer to `dotenv`, python-dotenv's
//! `dotenv run` and npm's dotenv-cli: the line is read as each reads it.
//!
//! The list is closed. A program off it runs its own words, and a `nika
//! run` among them is that program's affair (`echo nika run x` · `ssh
//! host nika run x`): the guard reads the commands a line starts, never
//! every word that looks like one.
//!
//! No table of options is ever complete. An option the grammar does not
//! know, or a long name cut short, may take the next word as its value or
//! start the command elsewhere, so a reading that met one is unsure: it
//! no longer claims to know the directory, and when it finds nothing to
//! judge, every later word is read as the command it may be ([`second`]).
//! A reading that knew every word stays what it is: `timeout 600 ssh host
//! nika run x` runs no nika here, with the wrapper as without it.
//!
//! A word of the wrapper's own that the shell computes may be no word at
//! all (`timeout $T 5 nika run x` · `env -u $X FOO nika run x`): the
//! wrapper then reads the words after it in its place, and so does the
//! guard, once more for each such word ([`Gone`]). A quoted word is a
//! word still when it is empty (`timeout "$T" …`), and is never left out;
//! a quoted list is as many words as it holds, none when it is empty
//! (`timeout "$@" …`). Where the wrapper wants a duration or a number it
//! stops unless the next word is one, so the guard reads on only where it
//! may be, as strictly as it reads the line itself. Anywhere else the
//! reading is a guess ([`super::Written`]).

use std::path::PathBuf;

use super::computed::{may_carry_a_run, shows_a_run};
use super::count::bytes;
use super::lex::{Tok, lex};
use super::{
    MAX_NESTING, ONE_READING, Reading, SegCtx, Verdict, analyze_command, fold, is_assignment,
    judge_line_at, reads_on, too_deep, too_long,
};

type Names = &'static [&'static str];

/// Which words before the command set a variable.
#[derive(Clone, Copy)]
enum Sets {
    /// None: the first word that is no option is the command.
    Nothing,
    /// `env`: every word with an `=`, whatever stands before it.
    Env,
    /// `sudo`: the same, unless the word opens with `/` or `=`.
    Sudo,
}

/// What a word that is no option is to its wrapper.
enum Word {
    Setting,
    /// A setting as the line writes it, a command once the shell has
    /// written the word its own way.
    Either,
    Command,
}

impl Sets {
    fn reads(self, word: &Tok) -> Word {
        let t = word.text.as_str();
        if matches!(self, Self::Nothing) {
            return Word::Command;
        }
        // A name the shell itself would take opens a setting (`FOO=bar` ·
        // `FOO=$BAR`), whatever the shell writes after the `=`.
        if is_assignment(t) {
            return Word::Setting;
        }
        // Any other word the shell expands may become anything
        // (`${N:=nika}`), and a word with no `=` sets nothing: the
        // dispatch answers both.
        if word.dynamic || !t.contains('=') {
            return Word::Command;
        }
        match self {
            Self::Sudo if t.starts_with(['/', '=']) => Word::Command,
            // The wrapper takes the word as a setting when it gets it as
            // the line writes it. The shell may write it first: braces and
            // a leading `~` are plain text here and a program's path once
            // the shell has read them (`{a=b,/usr/local/bin}/nika` ·
            // `~/a=b/nika`), and zsh puts a program's path where `=name`
            // stands. Both readings are judged.
            _ => Word::Either,
        }
    }
}

/// What the guard reads of one wrapper's own words.
struct Grammar {
    /// The short options that take a value: the rest of their word
    /// (`-uroot`), or the next word when they close it (`-u root` ·
    /// `-nu root`), as getopt reads a cluster.
    valued: &'static str,
    /// The short options that take none.
    flags: &'static str,
    /// The long options that take a value: after an `=`, or the next word.
    long_valued: Names,
    /// The long options that take none, or one only after an `=`.
    long_flags: Names,
    /// The options, short or long, that start the command in another
    /// directory.
    moves: Names,
    /// Those that start it under another root.
    roots: Names,
    /// Those whose value the wrapper splits into words of its own.
    splits: Names,
    /// Those whose value is a duration or a number: the wrapper stops on
    /// any other word.
    amounts: Names,
    sets: Sets,
    /// The words between the options and the command, each a duration
    /// (`timeout`'s).
    before: usize,
    /// A number is an option of its own (`nice -5` · `nice --5` ·
    /// `nice -+5`, the adjustment's old spelling).
    numbers: bool,
    /// Each option is a whole word, under one dash or two (`arch -arch
    /// arm64` · `arch -x86_64`).
    whole: bool,
    /// The word that makes the program a wrapper (`op run` · `mise exec`).
    /// The words before it are the program's own options; any other word
    /// there is a command of the program's own, which starts nothing.
    sub: Names,
    /// The command follows a lone `--`, and a word before it that is no
    /// option is the wrapper's own (`mise exec node@24 -- …`).
    dashes: bool,
    /// The options whose value a shell runs as a line (`mise exec -c …`).
    lines: Names,
}

/// A wrapper with no option of its own (`nohup`): every one of them
/// prints its help or its version when asked.
const PLAIN: Grammar = Grammar {
    valued: "",
    flags: "",
    long_valued: &[],
    long_flags: &["help", "version"],
    moves: &[],
    roots: &[],
    splits: &[],
    amounts: &[],
    sets: Sets::Nothing,
    before: 0,
    numbers: false,
    whole: false,
    sub: &[],
    dashes: false,
    lines: &[],
};

/// BSD and GNU `env` together (macOS ships the first).
const ENV: Grammar = Grammar {
    valued: "uCPLUaS",
    flags: "i0v",
    long_valued: &["unset", "chdir", "argv0", "split-string"],
    long_flags: &[
        "ignore-environment",
        "null",
        "debug",
        "block-signal",
        "default-signal",
        "ignore-signal",
        "list-signal-handling",
        "help",
        "version",
    ],
    moves: &["C", "chdir"],
    splits: &["S", "split-string"],
    sets: Sets::Env,
    ..PLAIN
};

const SUDO: Grammar = Grammar {
    valued: "aCcDghpRrTtUu",
    flags: "ABbEeHiKklNnPSsVv",
    long_valued: &[
        "auth-type",
        "close-from",
        "login-class",
        "chdir",
        "group",
        "host",
        "prompt",
        "chroot",
        "role",
        "command-timeout",
        "type",
        "other-user",
        "user",
    ],
    long_flags: &[
        "askpass",
        "background",
        "bell",
        "preserve-env",
        "edit",
        "set-home",
        "help",
        "login",
        "remove-timestamp",
        "reset-timestamp",
        "list",
        "no-update",
        "non-interactive",
        "preserve-groups",
        "stdin",
        "shell",
        "validate",
        "version",
    ],
    // `-i` starts a login shell in the target user's home.
    moves: &["D", "chdir", "i", "login"],
    roots: &["R", "chroot"],
    sets: Sets::Sudo,
    ..PLAIN
};

const NICE: Grammar = Grammar {
    valued: "n",
    long_valued: &["adjustment"],
    amounts: &["n", "adjustment"],
    numbers: true,
    ..PLAIN
};

const STDBUF: Grammar = Grammar {
    valued: "ioe",
    long_valued: &["input", "output", "error"],
    ..PLAIN
};

const EXEC: Grammar = Grammar {
    valued: "a",
    flags: "cl",
    ..PLAIN
};

const COMMAND: Grammar = Grammar {
    flags: "pVv",
    ..PLAIN
};

const SETSID: Grammar = Grammar {
    flags: "cfwVh",
    long_flags: &["ctty", "fork", "wait", "help", "version"],
    ..PLAIN
};

/// The keyword's `-p`, and the `time` programs' own options.
const TIME: Grammar = Grammar {
    valued: "fo",
    flags: "alhpvqV",
    long_valued: &["format", "output"],
    long_flags: &[
        "append",
        "portability",
        "verbose",
        "quiet",
        "help",
        "version",
    ],
    ..PLAIN
};

/// `timeout [options] DURATION command …`.
const TIMEOUT: Grammar = Grammar {
    valued: "sk",
    flags: "fpv",
    long_valued: &["signal", "kill-after"],
    long_flags: &[
        "foreground",
        "preserve-status",
        "verbose",
        "help",
        "version",
    ],
    amounts: &["k", "kill-after"],
    before: 1,
    ..PLAIN
};

/// caffeinate(8) of macOS.
const CAFFEINATE: Grammar = Grammar {
    valued: "tw",
    flags: "dimsu",
    ..PLAIN
};

/// doas(1) of OpenBSD, and its port to other systems.
const DOAS: Grammar = Grammar {
    valued: "aCu",
    flags: "Lns",
    ..PLAIN
};

/// arch(1) of macOS: any other option names an architecture.
const ARCH: Grammar = Grammar {
    long_valued: &["arch", "d", "e"],
    whole: true,
    ..PLAIN
};

/// `op run` of the 1Password CLI, with the options of every `op` command.
const OP: Grammar = Grammar {
    flags: "h",
    long_valued: &[
        "env-file",
        "environment",
        "account",
        "config",
        "encoding",
        "format",
        "session",
    ],
    long_flags: &[
        "no-masking",
        "cache",
        "debug",
        "iso-timestamps",
        "no-color",
        "help",
        "version",
    ],
    sub: &["run"],
    ..PLAIN
};

/// `dotenv run` of python-dotenv, with the options of the `dotenv` group.
/// The options of npm's dotenv-cli are known too: that program has a
/// reading of its own ([`dotenv_cli`]), and python-dotenv runs nothing on
/// an option it does not have.
const DOTENV: Grammar = Grammar {
    valued: "fqecvp",
    flags: "o",
    long_valued: &["file", "quote", "export"],
    long_flags: &[
        "override",
        "no-override",
        "no-expand",
        "debug",
        "quiet",
        "help",
        "version",
    ],
    sub: &["run"],
    ..PLAIN
};

/// `mise exec` (`mise x`), with mise's own options, `-C` among them, which
/// starts it elsewhere.
const MISE: Grammar = Grammar {
    valued: "cjCE",
    flags: "hqyv",
    long_valued: &[
        "command",
        "jobs",
        "cd",
        "env",
        "log-level",
        "allow-env",
        "allow-net",
        "allow-connect-port",
        "allow-read",
        "allow-write",
        "allow-unix",
        "secrets",
    ],
    long_flags: &[
        "deny-all",
        "deny-env",
        "deny-net",
        "deny-read",
        "deny-write",
        "deny-unix",
        "fresh-env",
        "no-deps",
        "raw",
        "secrets-all",
        "quiet",
        "verbose",
        "yes",
        "silent",
        "locked",
        "debug",
        "trace",
        "help",
        "version",
    ],
    moves: &["C", "cd"],
    sub: &["exec", "x"],
    dashes: true,
    lines: &["c", "command"],
    ..PLAIN
};

/// What the options of one word do to where the command starts, and to
/// the value one of them takes.
#[derive(Clone, Copy, Default)]
struct Marks {
    moves: bool,
    roots: bool,
    held: Held,
}

/// What a wrapper does with the value of an option.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Held {
    /// Reads it as a word of its own.
    #[default]
    Word,
    /// Splits it into words of its own (`env -S`).
    Split,
    /// Hands it to a shell as a line (`mise exec -c`).
    Line,
}

/// Where the value of an option stands.
#[derive(Clone, Copy)]
enum Value<'a> {
    /// The option takes none.
    Absent,
    /// The next word.
    Next,
    /// The rest of the option's own word.
    Here(&'a str),
}

/// What one option word says to its wrapper.
struct Opt<'a> {
    /// Whether the grammar knows every option the word holds, each under
    /// its full name.
    known: bool,
    marks: Marks,
    value: Value<'a>,
    /// Whether that value is a duration or a number.
    amount: bool,
}

impl Grammar {
    /// The grammar of a wrapper, under its own name or the `g`-prefixed
    /// one Homebrew gives the GNU program.
    fn of(name: &str) -> Self {
        match name {
            "env" | "genv" => ENV,
            "sudo" => SUDO,
            "nice" | "gnice" => NICE,
            "stdbuf" | "gstdbuf" => STDBUF,
            "exec" => EXEC,
            "command" => COMMAND,
            "setsid" => SETSID,
            "time" | "gtime" => TIME,
            "timeout" | "gtimeout" => TIMEOUT,
            "caffeinate" => CAFFEINATE,
            "doas" => DOAS,
            "arch" => ARCH,
            "op" => OP,
            "mise" => MISE,
            _ => PLAIN,
        }
    }

    fn mark(&self, name: &str, marks: &mut Marks) {
        marks.moves |= self.moves.contains(&name);
        marks.roots |= self.roots.contains(&name);
        if self.splits.contains(&name) {
            marks.held = Held::Split;
        } else if self.lines.contains(&name) {
            marks.held = Held::Line;
        }
    }

    /// Read one option of a grammar whose options are whole words: one of
    /// `long_valued` takes the next word, and any other takes none (a
    /// value after an `=` rides the option's own word).
    fn whole<'a>(&self, word: &'a str, mut opt: Opt<'a>) -> Opt<'a> {
        let bare = word.strip_prefix('-').unwrap_or(word);
        let bare = bare.strip_prefix('-').unwrap_or(bare);
        if self.long_valued.contains(&bare) {
            opt.value = Value::Next;
        }
        opt
    }

    /// Read one option word.
    fn option<'a>(&self, word: &'a str) -> Opt<'a> {
        let mut opt = Opt {
            known: true,
            marks: Marks::default(),
            value: Value::Absent,
            amount: false,
        };
        let number = word
            .strip_prefix('-')
            .map(|sign| sign.strip_prefix(['-', '+']).unwrap_or(sign));
        if self.numbers
            && number.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        {
            return opt;
        }
        if self.whole {
            return self.whole(word, opt);
        }
        if let Some(long) = word.strip_prefix("--") {
            if long.is_empty() {
                return opt; // `--` ends the options
            }
            let (cut, inline) = long
                .split_once('=')
                .map_or((long, None), |(name, value)| (name, Some(value)));
            let all = || self.long_valued.iter().chain(self.long_flags).copied();
            // getopt takes a long name cut short when one option alone
            // starts with it. Which one that is depends on every name the
            // installed wrapper has, and the guard holds one list for all
            // of them: it reads the cut name as its own list gives it, and
            // the reading is unsure.
            let name = if let Some(name) = all().find(|name| *name == cut) {
                name
            } else {
                opt.known = false;
                let mut starts = all().filter(|name| name.starts_with(cut));
                let Some(name) = starts.next().filter(|_| starts.next().is_none()) else {
                    return opt;
                };
                name
            };
            self.mark(name, &mut opt.marks);
            if self.long_valued.contains(&name) {
                opt.value = inline.map_or(Value::Next, Value::Here);
                opt.amount = self.amounts.contains(&name);
            }
            return opt;
        }
        let Some(cluster) = word.strip_prefix('-') else {
            return opt;
        };
        // A lone `-` holds no letter: it is `env -i`, and a switch here.
        for (at, letter) in cluster.char_indices() {
            let end = at + letter.len_utf8();
            let name = &cluster[at..end];
            if self.valued.contains(letter) {
                self.mark(name, &mut opt.marks);
                opt.amount = self.amounts.contains(&name);
                let rest = &cluster[end..];
                opt.value = if rest.is_empty() {
                    Value::Next
                } else {
                    Value::Here(rest)
                };
                break;
            }
            if self.flags.contains(letter) {
                self.mark(name, &mut opt.marks);
            } else {
                // A letter the guard does not know may take the rest of
                // the word as its value, or none: the reading is unsure,
                // and the letters behind it are read as the options they
                // may be (`-xS'nika run wf.nika'`).
                opt.known = false;
            }
        }
        opt
    }
}

/// What a reading learned from the wrapper's own words.
#[derive(Clone, Copy, Default)]
struct Seen {
    /// The command starts in a directory the guard does not know.
    moved: bool,
    /// The command starts under another root.
    rooted: bool,
    /// An option the grammar does not know, or a long name cut short,
    /// stood before the command.
    unsure: bool,
}

/// A word of the wrapper's own that the shell computes. It may be no word
/// at all, and the wrapper then reads the words after it in its place.
#[derive(Clone, Copy)]
struct Gone {
    /// Where the word stands.
    at: usize,
    /// `None` when the whole word goes: the value an option takes from the
    /// next word (`-u $X`), a word between the options and the command
    /// (`timeout $T`). Otherwise the bytes the word keeps once the value
    /// it holds is gone (`-u$X`): the option then takes the next word.
    keep: Option<usize>,
    /// The wrapper wants a duration or a number there (`timeout $T` ·
    /// `nice -n $N`): the word that takes the place has to be one.
    amount: bool,
}

impl Gone {
    /// The value of the option at `k`, when the shell may write none and
    /// the option then takes the next word in its place: after `-u $X`,
    /// and after `-u$X` and `-u"$X"`, each of them `-u` alone once the
    /// shell has read an empty value. Never after `-u "$X"`, a word still,
    /// nor after `--unset=$X`, which keeps its `=`.
    fn value(opt: &Opt<'_>, words: &[&Tok], k: usize) -> Option<Self> {
        let word = words.get(k)?;
        let (at, keep) = match opt.value {
            Value::Next if words.get(k + 1).is_some_and(|next| next.may_be_gone()) => (k + 1, None),
            Value::Here(inline) if word.dynamic => (k, Some(word.text.len() - inline.len())),
            _ => return None,
        };
        Some(Self {
            at,
            keep,
            amount: opt.amount,
        })
    }
}

/// Whether a word may stand where a wrapper wants a duration or a number
/// (`5` · `.5s` · `+10` · `0x1p3` · `inf`). A word the shell writes its
/// own way may (an expansion, a brace list), and an option of the wrapper
/// leaves the place to a later word.
fn fits_an_amount(word: &Tok) -> bool {
    let text = word.text.trim_start();
    if word.dynamic || text.contains('{') || text.starts_with('-') {
        return true;
    }
    let number = text.strip_prefix('+').unwrap_or(text);
    let lower = number.to_ascii_lowercase();
    lower.starts_with("inf")
        || lower.starts_with("nan")
        || number
            .strip_prefix('.')
            .unwrap_or(number)
            .starts_with(|c: char| c.is_ascii_digit())
}

/// What a walk found beside the place where the command starts.
#[derive(Default)]
struct Aside {
    /// The other reading of each word that is a setting as written and a
    /// command once the shell has written it.
    either: Option<Verdict>,
    /// The words that may be no word at all.
    gone: Vec<Gone>,
    /// The lines a shell runs for the wrapper, judged once its every word
    /// is read: an option after one may still start it elsewhere.
    lines: Vec<String>,
}

/// Where the wrapper's own words end.
enum Walk {
    /// The command starts at this word.
    Command(usize),
    /// The wrapper split a string: its words were read in their turn.
    Split(Option<Verdict>),
}

/// `wrapper [options] [NAME=value …] command …`: the command the
/// wrapper's own words leave, judged where the wrapper starts it.
pub(super) fn command(
    name: &str,
    words: &[&Tok],
    ctx: SegCtx,
    cwd: &mut Option<PathBuf>,
) -> Option<Verdict> {
    if name != "dotenv" {
        return read(&Grammar::of(name), words, ctx, cwd, Seen::default(), 0);
    }
    // npm's dotenv-cli answers to the same name. Its reading comes first:
    // the run it finds is judged before the line's share can run out.
    let mut here = cwd.clone();
    let npm = dotenv_cli(words, ctx, &mut here, 1);
    let python = read(&DOTENV, words, ctx, cwd, Seen::default(), 0);
    if here != *cwd {
        *cwd = None;
    }
    worse(npm, python)
}

/// npm's dotenv-cli reads its words as minimist does: every word after the
/// first lone `--` joins the command; before it, an option takes the next
/// word as its value unless that word looks like an option (a short one
/// takes no empty word either), and every other word joins the command
/// wherever it stands. A value the shell computes may be no word at all:
/// the line is read without each such word too, each set of them once
/// (`from`), as a wrapper's own words are ([`read`]).
fn dotenv_cli(
    words: &[&Tok],
    ctx: SegCtx,
    cwd: &mut Option<PathBuf>,
    from: usize,
) -> Option<Verdict> {
    if ctx.depth > MAX_NESTING {
        *cwd = None;
        return Some(too_deep());
    }
    let before = cwd.clone();
    let mut command: Vec<&Tok> = Vec::with_capacity(words.len());
    let mut gone = Vec::new();
    let mut k = 1;
    while let Some(&word) = words.get(k) {
        k += 1;
        let t = word.text.as_str();
        if t == "--" {
            command.extend_from_slice(words.get(k..).unwrap_or_default());
            break;
        }
        if !minimist_option(t) {
            command.push(word);
            continue;
        }
        if takes_the_next(t)
            && let Some(next) = words.get(k)
            && next.text != "--"
            && (t.starts_with("--") || !next.text.is_empty())
            && !looks_like_an_option(&next.text)
        {
            if next.may_be_gone() {
                gone.push(k);
            }
            k += 1;
        }
    }
    let mut found = analyze_command(&command, ctx, cwd);
    let again = bytes(words)
        .saturating_add(words.len())
        .saturating_add(ONE_READING);
    for at in gone.into_iter().filter(|at| *at >= from) {
        if !reads_on(again) {
            *cwd = None;
            return worse(found, Some(too_long()));
        }
        let mut without = words.to_vec();
        without.remove(at);
        let deeper = SegCtx {
            depth: ctx.depth + 1,
            written: ctx.written.less(false),
            ..ctx
        };
        let mut here = before.clone();
        found = worse(found, dotenv_cli(&without, deeper, &mut here, at));
    }
    found
}

/// Whether minimist reads a word as an option: `--NAME`, or `-` and a
/// letter that is no `-`. `--`, `-` and any other word are no option.
fn minimist_option(t: &str) -> bool {
    match t.as_bytes() {
        [b'-', b'-', _, ..] => true,
        [b'-', second, ..] => *second != b'-',
        _ => false,
    }
}

/// Whether minimist keeps a word from being an option's value: `-` or
/// `--`, then a letter that is no `-`.
fn looks_like_an_option(t: &str) -> bool {
    matches!(t.as_bytes(), [b'-', c, ..] if *c != b'-')
        || matches!(t.as_bytes(), [b'-', b'-', c, ..] if *c != b'-')
}

/// Whether a minimist option takes the next word as its value: not after
/// `--no-NAME`, nor when its own word holds the value (`--NAME=value`;
/// `-e=x` · `-e5` · `-e.env`, where a letter meets an `=`, a number at the
/// end of the word or a sign; `-e-`).
fn takes_the_next(t: &str) -> bool {
    if let Some(long) = t.strip_prefix("--") {
        let inline = long.char_indices().skip(1).any(|(_, c)| c == '=');
        let negated = long
            .strip_prefix("no-")
            .is_some_and(|name| !name.is_empty());
        return !inline && !negated;
    }
    let chars: Vec<char> = t.chars().collect();
    let Some((&last, letters)) = chars.split_last() else {
        return false;
    };
    let letters = letters.get(1..).unwrap_or_default();
    for (j, letter) in letters.iter().enumerate() {
        let rest: String = chars[j + 2..].iter().collect();
        let alpha = letter.is_ascii_alphabetic();
        if alpha && (rest.starts_with('=') || ends_in_a_number(&rest)) {
            return false;
        }
        if letters
            .get(j + 1)
            .is_some_and(|c| !c.is_ascii_alphanumeric() && *c != '_')
        {
            return false;
        }
    }
    last != '-'
}

/// Whether a text ends as minimist's number does: a digit, or a digit and
/// a point.
fn ends_in_a_number(text: &str) -> bool {
    let text = text.strip_suffix('.').unwrap_or(text);
    text.ends_with(|c: char| c.is_ascii_digit())
}

/// Read the wrapper's words as the line writes them, then once more
/// without each word that may be no word at all. Those readings start
/// where this one started and leave the line's own directory alone: a
/// wrapper's value never moves the shell. The words before `from` stay:
/// the reading that leaves one of them out is another's to make, so each
/// set of words is left out once, whatever the order.
fn read(
    grammar: &Grammar,
    words: &[&Tok],
    ctx: SegCtx,
    cwd: &mut Option<PathBuf>,
    start: Seen,
    from: usize,
) -> Option<Verdict> {
    if ctx.depth > MAX_NESTING {
        *cwd = None;
        return Some(too_deep());
    }
    let before = cwd.clone();
    let mut seen = start;
    let mut aside = Aside::default();
    let found = match walk(grammar, words, ctx, cwd, &mut seen, &mut aside) {
        Walk::Command(at) => settle(words, at, ctx, cwd, seen),
        Walk::Split(found) => found,
    };
    let mut found = worse(aside.either, found);
    // A line the shell runs for the wrapper is read as `sh -c` reads its
    // script, where the wrapper starts it.
    for line in &aside.lines {
        let start = if seen.moved { None } else { before.as_deref() };
        let verdict = judge_line_at(line, start, ctx.depth, ctx.within);
        found = worse(found, Some(verdict));
    }
    // Each of these readings walks the wrapper's words again.
    let again = bytes(words)
        .saturating_add(words.len())
        .saturating_add(ONE_READING);
    for gone in aside.gone.into_iter().filter(|gone| gone.at >= from) {
        // Without its duration or its number the wrapper takes the next
        // word for one, and stops on any other.
        let fits = words
            .get(gone.at + 1)
            .is_some_and(|next| fits_an_amount(next));
        if gone.amount && !fits {
            continue;
        }
        if !reads_on(again) {
            *cwd = None;
            return worse(found, Some(too_long()));
        }
        let cut;
        let mut without = words.to_vec();
        if let Some(keep) = gone.keep {
            cut = Tok {
                text: words[gone.at].text[..keep].to_owned(),
                dynamic: false,
                quoted: false,
                op: None,
                subs: Vec::new(),
            };
            without[gone.at] = &cut;
        } else {
            without.remove(gone.at);
        }
        let deeper = SegCtx {
            depth: ctx.depth + 1,
            written: ctx.written.less(gone.amount),
            ..ctx
        };
        let mut here = before.clone();
        let other = read(grammar, &without, deeper, &mut here, start, gone.at);
        found = worse(found, other);
    }
    found
}

/// The worse of two readings, the first one when they weigh the same.
fn worse(first: Option<Verdict>, next: Option<Verdict>) -> Option<Verdict> {
    match (first, next) {
        (Some(first), Some(next)) => Some(fold(vec![first, next])),
        (first, next) => first.or(next),
    }
}

/// Under another root a path names another file, a full path included:
/// a run the wrapper starts there is read, and its file is not.
fn under(seen: Seen, found: Option<Verdict>) -> Option<Verdict> {
    match found {
        Some(verdict) if seen.rooted && verdict != Verdict::NotOurs => {
            Some(Verdict::Unavailable(
                "the command starts under another root (`chroot`) — the guard cannot read the files it names there"
                    .to_owned(),
            ))
        }
        other => other,
    }
}

fn walk(
    grammar: &Grammar,
    words: &[&Tok],
    ctx: SegCtx,
    cwd: &mut Option<PathBuf>,
    seen: &mut Seen,
    aside: &mut Aside,
) -> Walk {
    let Some(&wrapper) = words.first() else {
        return Walk::Command(0);
    };
    let mut entered = grammar.sub.is_empty();
    let mut k = 1;
    while let Some(word) = words.get(k) {
        let t = word.text.as_str();
        if grammar.dashes && t == "--" {
            k += 1;
            break;
        }
        if !t.starts_with('-') {
            if !entered {
                // A word the shell computes may be the one that makes the
                // program a wrapper; any other is a command of its own.
                if !word.dynamic && !grammar.sub.contains(&t) {
                    return Walk::Command(words.len());
                }
                seen.unsure |= word.dynamic;
                entered = true;
                k += 1;
                continue;
            }
            if grammar.dashes {
                // An argument of the wrapper's own (a tool it sets up). One
                // the shell computes may be the `--` itself.
                seen.unsure |= word.dynamic;
                k += 1;
                continue;
            }
            match grammar.sets.reads(word) {
                Word::Setting => {}
                Word::Either => {
                    let mut here = if seen.moved { None } else { cwd.clone() };
                    let found = analyze_command(&words[k..], ctx, &mut here);
                    aside.either = worse(aside.either.take(), under(*seen, found));
                }
                Word::Command => break,
            }
            k += 1;
            continue;
        }
        let opt = grammar.option(t);
        let after = words.get(k + 1..).unwrap_or_default();
        if let Some(refused) = computed_split(grammar, word, &opt, after, ctx) {
            return Walk::Split(Some(refused));
        }
        seen.unsure |= !opt.known;
        // An option the guard does not know may be the one that starts
        // the command elsewhere.
        seen.moved |= opt.marks.moves || !opt.known;
        seen.rooted |= opt.marks.roots;
        let (value, step) = match opt.value {
            Value::Absent => (None, 1),
            Value::Here(inline) => (Some((inline, word.dynamic)), 1),
            Value::Next => (
                words
                    .get(k + 1)
                    .map(|next| (next.text.as_str(), next.dynamic)),
                2,
            ),
        };
        if opt.marks.held == Held::Split {
            let Some(value) = value else {
                return Walk::Split(None);
            };
            let rest = words.get(k + step..).unwrap_or_default();
            return Walk::Split(split(grammar, wrapper, value, rest, ctx, cwd, *seen));
        }
        if opt.marks.held == Held::Line
            && let Some((text, _)) = value
        {
            aside.lines.push(text.to_owned());
        }
        // A value the shell computes may be no word at all.
        aside.gone.extend(Gone::value(&opt, words, k));
        k += step;
    }
    // So may a word between the options and the command.
    let between = k..k + grammar.before;
    aside.gone.extend(
        between
            .filter(|at| words.get(*at).is_some_and(|word| word.may_be_gone()))
            .map(|at| Gone {
                at,
                keep: None,
                amount: true,
            }),
    );
    Walk::Command(k + grammar.before)
}

/// An option the shell computes may be the one that splits a string
/// (`-$O 'nika run wf.nika'`): the guard never guesses it, where a word
/// after it or a script fed to it could make a run.
fn computed_split(
    grammar: &Grammar,
    word: &Tok,
    opt: &Opt<'_>,
    after: &[&Tok],
    ctx: SegCtx,
) -> Option<Verdict> {
    let splits = word.dynamic && !opt.known && !grammar.splits.is_empty();
    let may_run =
        splits && (ctx.fed_by_pipe || ctx.feed.is_some() || may_carry_a_run(after, ctx.written));
    may_run.then(|| {
        Verdict::Unavailable(
            "an option of the wrapper rides an expansion, and it may be the one that splits a string into a command — the guard judges static text, it never guesses"
                .to_owned(),
        )
    })
}

/// Judge the command the wrapper's words leave, where the wrapper starts
/// it, then read the words once more when the first reading was unsure
/// and found nothing.
fn settle(
    words: &[&Tok],
    at: usize,
    ctx: SegCtx,
    cwd: &mut Option<PathBuf>,
    seen: Seen,
) -> Option<Verdict> {
    let rest = words.get(at..).unwrap_or_default();
    let first = if seen.moved {
        // The wrapper starts the command elsewhere, and the line's own
        // shell stays where it was.
        analyze_command(rest, ctx, &mut None)
    } else {
        analyze_command(rest, ctx, cwd)
    };
    if !seen.unsure {
        return under(seen, first);
    }
    // What an unsure reading wraps may be a `cd` in the line's own shell.
    *cwd = None;
    let found = if ctx.reading == Reading::Second
        || first.as_ref().is_some_and(|v| *v != Verdict::NotOurs)
    {
        first
    } else {
        second(words, ctx).or(first)
    };
    under(seen, found)
}

/// The second reading of a wrapper's words, when an option the guard
/// does not know left the first with nothing to judge: the value of that
/// option may stand where the command should, so every later word is
/// read as the command it may be, from a directory the guard does not
/// claim to know. A wrapper met on the way reads once: this reading
/// already takes each of its words in turn.
fn second(words: &[&Tok], ctx: SegCtx) -> Option<Verdict> {
    let ctx = SegCtx {
        reading: Reading::Second,
        ..ctx
    };
    (1..words.len())
        .filter_map(|k| analyze_command(&words[k..], ctx, &mut None))
        .filter(|verdict| *verdict != Verdict::NotOurs)
        .reduce(|worst, next| fold(vec![worst, next]))
}

/// `env -S STRING rest…`: env splits STRING into words of its own, puts
/// them where the option stood and reads on. An option among them is
/// env's, the first other word is the command, and `rest` follows it.
fn split(
    grammar: &Grammar,
    wrapper: &Tok,
    (text, dynamic): (&str, bool),
    rest: &[&Tok],
    ctx: SegCtx,
    cwd: &mut Option<PathBuf>,
    seen: Seen,
) -> Option<Verdict> {
    // The shell wrote the string: as with `eval`, the guard never guesses.
    if dynamic {
        return Some(Verdict::Unavailable(
            "`env -S` splits a string that rides an expansion — the guard judges static text, it never guesses"
                .to_owned(),
        ));
    }
    if !reads_on(text.len()) {
        *cwd = None;
        return Some(too_long());
    }
    let toks = lex(text);
    // env's escapes (`\_` · `\c`), its `${NAME}` and its comments are no
    // shell's, a shell operator is a plain word to it and a paren opens
    // nothing, and it splits on the three blanks a shell keeps inside a
    // word.
    let unread = text.contains(['\\', '$', '#', '`', '(', '\r', '\x0b', '\x0c'])
        || toks
            .iter()
            .any(|tok| tok.op.is_some() || tok.dynamic || !tok.subs.is_empty());
    if unread {
        // No escape of env's writes a letter: a run it cannot read still
        // shows its `run`, or rides an expansion. The string may also name
        // a shell the guard does not see: the words after it, and what a
        // pipe, a heredoc or a redirect feeds it, are then its script.
        let may_run =
            shows_a_run(text) || !rest.is_empty() || ctx.fed_by_pipe || ctx.feed.is_some();
        return may_run.then(|| {
            Verdict::Unavailable(
                "`env -S` splits a string the guard does not read as env does (an escape, a variable, a comment or an operator) — name the command in plain words"
                    .to_owned(),
            )
        });
    }
    let mut again: Vec<&Tok> = Vec::with_capacity(1 + toks.len() + rest.len());
    again.push(wrapper);
    again.extend(toks.iter());
    again.extend_from_slice(rest);
    // The string's words are new to whichever reading met it: an unsure
    // one takes each of them in turn, as it would at the head of a line.
    let deeper = SegCtx {
        depth: ctx.depth + 1,
        reading: Reading::First,
        ..ctx
    };
    read(grammar, &again, deeper, cwd, seen, 0)
}
