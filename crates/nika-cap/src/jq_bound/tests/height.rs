// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The estimate against jaq's own tree: programs are parsed with jaq-core, the height of each
//! parsed term is measured, and the estimate is never below it.
//!
//! The height counts what jaq nests as it parses, compiles and evaluates: one level per node,
//! and one more per element of a list jaq compiles into a chain (`sum_or` for the entries of an
//! object and the parts of a string, the nested `Ite` of an `if`'s branches, the steps of a path,
//! the arguments of a call, the elements of a pattern). An object entry written as its key alone
//! compiles to the entry, the path `.key`, its step and the key, and is measured so. The estimate
//! is compared with no slack: the only constant is [`OPEN`], the levels a block may add along one
//! branch with no token of its own. An object measured alone shows the constant is needed: the
//! estimate of `{a}`'s block is exactly the height of `{a}`.
//!
//! An update (`=`, `|=`, `+=`, `-=`, `*=`, `/=`, `%=`, `//=`) updates its left side as a path:
//! the update of `A | B` runs the update of B inside the innermost frame of A's, so a pipe there
//! costs both sides ([`measure`]), each step of a path one level and its key on top of the base's
//! update ([`measure_path`]), and a group nothing of its own. The node then costs that, plus its
//! right side. The model follows an update only through the paths written in the program;
//! anything else costs its height here.
//!
//! A deep program is only ever parsed here, on a thread whose stack holds it; nothing evaluates.

use jaq_core::load::lex::StrPart;
use jaq_core::load::parse::{BinaryOp, Pattern, Term};
use jaq_core::load::{Lexer, Parser};
use jaq_core::path::Part;

use super::{depth, under_counted};
use crate::jq_bound::OPEN;

/// The levels of the chain jaq compiles a list into: element `i` of `n` sits under
/// `min(i + 1, n - 1)` nodes. An empty list is one leaf.
fn chain(heights: Vec<usize>) -> usize {
    let n = heights.len();
    let last = n.saturating_sub(1);
    heights
        .into_iter()
        .enumerate()
        .map(|(i, h)| (i + 1).min(last) + h)
        .max()
        .unwrap_or(1)
}

fn height(term: &Term<&str>) -> usize {
    measure(term).0
}

/// `(height, update)`: how deep jaq nests `term` as it parses, compiles and runs it, and how deep
/// it nests updating it as a path (jaq-core's `update`). There a pipe runs its right side's update
/// inside its left side's, so both add; a `,`, an `if` or a `//` updates one part at a time; a path
/// updates its base, then each step inside the one before. What updates no path (a number, an
/// object, a nested update, a `label`, a `try`) errors at once and costs its height. The model
/// follows an update only through the paths written in the program; anything else costs its
/// height here. Each node is measured once.
fn measure(term: &Term<&str>) -> (usize, usize) {
    let same = |h: usize| (h, h);
    match term {
        Term::Id | Term::Recurse | Term::Num(_) | Term::Var(_) | Term::Break(_) => same(1),
        // Each interpolation is a pipe into the format.
        Term::Str(_, parts) => same(chain(
            parts
                .iter()
                .map(|part| match part {
                    StrPart::Str(_) | StrPart::Char(_) => 1,
                    StrPart::Term(f) => 1 + height(f),
                })
                .collect(),
        )),
        Term::Arr(inner) => same(1 + inner.as_deref().map_or(1, height)),
        Term::Obj(entries) => same(chain(
            entries
                .iter()
                .map(|(key, value)| {
                    1 + match (key, value) {
                        (Term::Var(_), None) => 1,
                        // The path `.key`, its step, then the key.
                        (key, None) => 2 + height(key),
                        (key, Some(value)) => height(key).max(height(value)),
                    }
                })
                .collect(),
        )),
        Term::Neg(inner) | Term::Label(_, inner) => same(1 + height(inner)),
        Term::BinOp(left, op, right) => {
            let ((lh, lu), (rh, ru)) = (measure(left), measure(right));
            let bound = match op {
                BinaryOp::Pipe(Some(pattern)) => pattern_height(pattern),
                _ => 0,
            };
            let parsed = 1 + lh.max(rh).max(bound);
            let h = if is_update(op) {
                parsed.max(1 + lu + rh)
            } else {
                parsed
            };
            let u = match op {
                BinaryOp::Pipe(None) => 1 + lu + ru,
                BinaryOp::Pipe(Some(_)) => 1 + lh.max(bound) + ru,
                BinaryOp::Comma => 1 + lu.max(ru),
                BinaryOp::Alt => 1 + lh.max(lu).max(ru),
                _ => 0,
            };
            (h, u.max(h))
        }
        Term::Fold(_, xs, pattern, args) => same(
            1 + args
                .iter()
                .map(height)
                .fold(height(xs).max(pattern_height(pattern)), usize::max),
        ),
        Term::TryCatch(body, catch) => {
            same(1 + height(body).max(catch.as_deref().map_or(1, height)))
        }
        // Branch `i` is the `i`-th nested `Ite`; the `else` (an identity when absent) sits
        // under all of them.
        Term::IfThenElse(branches, otherwise) => measure_if(branches, otherwise.as_deref()),
        Term::Def(defs, rest) => {
            let bodies = defs
                .iter()
                .map(|def| 1 + height(&def.body))
                .max()
                .unwrap_or(0);
            let (rh, ru) = measure(rest);
            let h = 1 + bodies.max(rh);
            (h, (1 + bodies.max(ru)).max(h))
        }
        Term::Call(_, args) => same(
            1 + args
                .iter()
                .enumerate()
                .map(|(i, arg)| i + height(arg))
                .max()
                .unwrap_or(0),
        ),
        Term::Path(base, path) => measure_path(base, &path.0),
    }
}

/// An `if`: branch `i` nests `i` levels under the first, the `else` under all of them.
fn measure_if(
    branches: &[(Term<&str>, Term<&str>)],
    otherwise: Option<&Term<&str>>,
) -> (usize, usize) {
    let measured: Vec<(usize, (usize, usize))> = branches
        .iter()
        .map(|(cond, then)| (height(cond), measure(then)))
        .collect();
    let other = otherwise.map_or((1, 1), measure);
    let h = measured
        .iter()
        .enumerate()
        .map(|(i, (cond, then))| i + 1 + (*cond).max(then.0))
        .fold(branches.len() + other.0, usize::max);
    let u = measured
        .iter()
        .enumerate()
        .map(|(i, (cond, then))| i + 1 + (*cond).max(then.1))
        .fold(branches.len() + other.1, usize::max);
    (h, u.max(h))
}

/// A path: each step one level under the one before; updated, the base and then each step. jaq
/// runs the keys of an updated path (`filter.rs`, `Ast::Path`) once before the update, and again
/// inside the innermost frame of the base's update when it cannot tell that a key yields one
/// value (`collect_if_once` keeps a `Delay`, which `explode` reads there): updated, each key
/// stands on top of the base's update, at its step.
fn measure_path(
    base: &Term<&str>,
    steps: &[(Part<Term<&str>>, jaq_core::path::Opt)],
) -> (usize, usize) {
    let (bh, bu) = measure(base);
    let keys: Vec<usize> = steps
        .iter()
        .enumerate()
        .map(|(i, (part, _))| {
            i + 1
                + match part {
                    Part::Index(key) => height(key),
                    Part::Range(from, to) => {
                        1 + from
                            .as_ref()
                            .map_or(0, height)
                            .max(to.as_ref().map_or(0, height))
                    }
                }
        })
        .collect();
    let h = 1 + keys.iter().copied().fold(bh, usize::max);
    let u = 1 + bu + keys.iter().copied().fold(steps.len(), usize::max);
    (h, u.max(h))
}

fn is_update(op: &BinaryOp<&str>) -> bool {
    matches!(
        op,
        BinaryOp::Assign | BinaryOp::Update | BinaryOp::UpdateMath(_) | BinaryOp::UpdateAlt
    )
}

fn pattern_height(pattern: &Pattern<&str>) -> usize {
    match pattern {
        Pattern::Var(_) => 1,
        Pattern::Arr(elements) => {
            1 + elements
                .iter()
                .enumerate()
                .map(|(i, element)| i + pattern_height(element))
                .max()
                .unwrap_or(0)
        }
        Pattern::Obj(entries) => {
            1 + entries
                .iter()
                .enumerate()
                .map(|(i, (key, element))| i + 1 + height(key).max(pattern_height(element)))
                .max()
                .unwrap_or(0)
        }
    }
}

/// jaq's parse of `program` and the height of its tree, or what refused it.
fn parsed_height(program: &str) -> Result<usize, String> {
    let tokens = Lexer::new(program)
        .lex()
        .map_err(|errors| format!("lex: {} errors", errors.len()))?;
    let term = Parser::new(&tokens)
        .parse(Parser::term)
        .map_err(|errors| format!("parse: {} errors", errors.len()))?;
    Ok(height(&term))
}

/// A deterministic xorshift.
struct Draw(u64);

impl Draw {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % u64::try_from(n.max(1)).unwrap_or(1)).unwrap_or(0)
    }

    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        from[self.below(from.len())]
    }
}

/// Every binary operator jaq reads, `,` first.
const OPERATORS: &[&str] = &[
    ",", "|", "//", "or", "and", "+", "-", "*", "/", "%", "==", "!=", "<", "<=", ">", ">=", "=",
    "|=", "+=", "-=", "*=", "/=", "%=", "//=",
];

/// Words that are keywords elsewhere and a function, a field or a key here.
const KEYWORD_NAMES: &[&str] = &["else", "then", "end", "elif", "catch", "and", "or", "as"];

/// Every word an object or a pattern accepts as a key, keywords included.
const KEYS: &[&str] = &[
    "a", "if", "then", "elif", "else", "end", "def", "reduce", "foreach", "try", "catch", "label",
    "break", "as", "and", "or", "import", "include",
];

const LEAVES: &[&str] = &[
    "1",
    "2.5",
    "1e3",
    ".",
    ".a",
    ".else",
    ".end",
    ".if",
    "$x",
    "$__loc__",
    "\"s\"",
    "..",
    "null",
    "empty",
    "@base64",
    "f",
    "else",
    "end",
    "then",
    "elif",
    "catch",
    "and",
    "or",
    "break $out",
];

/// Programs from jaq's grammar, every construct and keywords where they are no keywords.
struct Programs(Draw);

impl Programs {
    /// A term; `comma` when a top-level `,` would be read as an operator.
    fn term(&mut self, budget: usize, comma: bool) -> String {
        if budget == 0 {
            return self.0.pick(LEAVES).to_owned();
        }
        let b = budget - 1;
        match self.0.below(14) {
            0 | 1 => {
                let operators = if comma { OPERATORS } else { &OPERATORS[1..] };
                let op = self.0.pick(operators);
                format!("{} {op} {}", self.term(b, comma), self.term(b, comma))
            }
            2 => {
                let n = 2 + self.0.below(12);
                let operators = if comma { OPERATORS } else { &OPERATORS[1..] };
                let mut out = self.term(b / 2, comma);
                for _ in 1..n {
                    let op = self.0.pick(operators);
                    out = format!("{out} {op} {}", self.term(b / 2, comma));
                }
                out
            }
            3 => {
                let pattern = self.pattern(b);
                format!("{} as {pattern} | {}", self.atom(b), self.term(b, comma))
            }
            4 => {
                let text = format!("label $out | {}", self.term(b, true));
                if comma { text } else { format!("({text})") }
            }
            5 => {
                let text = self.def(b);
                if comma { text } else { format!("({text})") }
            }
            6 => {
                let fold = self.0.pick(&["reduce", "foreach"]);
                let n = if fold == "reduce" {
                    2
                } else {
                    2 + self.0.below(2)
                };
                format!(
                    "{fold} {} as {} ({})",
                    self.atom(b),
                    self.pattern(b),
                    self.args(b, n)
                )
            }
            _ => self.atom(budget),
        }
    }

    /// `def NAME(ARGS): BODY; REST`, the body sometimes a definition again.
    fn def(&mut self, b: usize) -> String {
        let name = self
            .0
            .pick(&["f", "else", "end", "then", "elif", "if", "@fmt"]);
        let params = self
            .0
            .pick(&["", "(g)", "($v)", "(g; $v)", "(else; $then)"]);
        let body = if self.0.below(3) == 0 {
            self.def(b / 2)
        } else {
            self.term(b, true)
        };
        format!("def {name}{params}: {body}; {}", self.term(b, true))
    }

    fn args(&mut self, b: usize, n: usize) -> String {
        (0..n)
            .map(|_| self.term(b, true))
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// An atom: what `-`, `try`, `reduce` and a binding read, then its path and `?`s.
    fn atom(&mut self, budget: usize) -> String {
        if budget == 0 {
            return self.0.pick(LEAVES).to_owned();
        }
        let b = budget - 1;
        let base = match self.0.below(13) {
            0 => format!("-{}", self.atom(b)),
            1 => match self.0.below(2) {
                0 => format!("try {}", self.atom(b)),
                _ => format!("try {} catch {}", self.atom(b), self.atom(b)),
            },
            2 => format!("({})", self.term(b, true)),
            3 => match self.0.below(4) {
                0 => "[]".to_owned(),
                _ => format!("[{}]", self.term(b, true)),
            },
            4 => self.object(b),
            5 => self.string(b),
            6 => {
                let name = self.0.pick(KEYWORD_NAMES);
                let name = if self.0.below(2) == 0 { name } else { "f" };
                let n = 1 + self.0.below(4);
                format!("{name}({})", self.args(b, n))
            }
            7 => {
                let n = self.0.below(4);
                let mut text = format!("if {} then {}", self.term(b, true), self.term(b, true));
                for _ in 0..n {
                    text = format!(
                        "{text} elif {} then {}",
                        self.term(b, true),
                        self.term(b, true)
                    );
                }
                if self.0.below(2) == 0 {
                    text = format!("{text} else {}", self.term(b, true));
                }
                format!("{text} end")
            }
            8 => format!("@base64 {}", self.string(b)),
            9 => {
                let fold = self.0.pick(&["reduce", "foreach"]);
                format!(
                    "{fold} {} as {} ({})",
                    self.atom(b),
                    self.pattern(b),
                    self.args(b, 2)
                )
            }
            _ => self.0.pick(LEAVES).to_owned(),
        };
        // A space keeps a step apart from what jaq's lexer would read on into (`1 .a`, `. .a`).
        let mut text = base;
        for _ in 0..self.0.below(4) {
            text.push(' ');
            text.push_str(&self.step(b));
        }
        text
    }

    fn step(&mut self, b: usize) -> String {
        match self.0.below(11) {
            0 => ".a".to_owned(),
            1 => format!(".{}", self.0.pick(KEYS)),
            2 => "[]".to_owned(),
            3 => format!("[{}]", self.term(b, true)),
            4 => format!("[{}:{}]", self.term(b, true), self.term(b, true)),
            5 => format!("[:{}]", self.term(b, true)),
            6 => format!("[{}:]", self.term(b, true)),
            7 => "?".repeat(1 + self.0.below(3)),
            8 => ".\"k\"".to_owned(),
            9 => format!(".[{}]", self.string(b)),
            _ => format!(".{}?", self.0.pick(KEYS)),
        }
    }

    fn object(&mut self, b: usize) -> String {
        let n = self.0.below(5);
        let entries: Vec<String> = (0..n)
            .map(|_| match self.0.below(9) {
                0 => self.0.pick(KEYS).to_owned(),
                1 => "$x".to_owned(),
                2 => self.string(b),
                3 => format!("@base64 {}", self.string(b)),
                4 => format!("{}: {}", self.0.pick(KEYS), self.term(b, false)),
                5 => format!("{}: {}", self.string(b), self.term(b, false)),
                6 => format!("({}): {}", self.term(b, true), self.term(b, false)),
                7 => format!("$x: {}", self.term(b, false)),
                _ => format!("{}: {}", self.0.pick(KEYS), self.atom(b)),
            })
            .collect();
        format!("{{{}}}", entries.join(", "))
    }

    fn string(&mut self, b: usize) -> String {
        let n = self.0.below(6);
        let mut text = String::from("\"");
        for _ in 0..n {
            match self.0.below(5) {
                0 => text.push_str("ab c"),
                1 => text.push_str(
                    self.0
                        .pick(&["\\n", "\\t", "\\\\", "\\\"", "\\/", "\\u00e9"]),
                ),
                2 if b > 0 => {
                    let inner = self.term(b - 1, true);
                    text.push_str("\\(");
                    text.push_str(&inner);
                    text.push(')');
                }
                _ => text.push('x'),
            }
        }
        text.push('"');
        text
    }

    fn pattern(&mut self, b: usize) -> String {
        if b == 0 {
            return "$p".to_owned();
        }
        match self.0.below(4) {
            0 => "$p".to_owned(),
            1 => {
                let n = 1 + self.0.below(4);
                let elements: Vec<String> = (0..n).map(|_| self.pattern(b - 1)).collect();
                format!("[{}]", elements.join(", "))
            }
            _ => {
                let n = 1 + self.0.below(4);
                let entries: Vec<String> = (0..n)
                    .map(|_| match self.0.below(5) {
                        0 => "$q".to_owned(),
                        1 => format!("{}: {}", self.0.pick(KEYS), self.pattern(b - 1)),
                        2 => format!("\"k\": {}", self.pattern(b - 1)),
                        3 => format!("({}): {}", self.term(b - 1, true), self.pattern(b - 1)),
                        _ => format!("{}: {}", self.string(b - 1), self.pattern(b - 1)),
                    })
                    .collect();
                format!("{{{}}}", entries.join(", "))
            }
        }
    }
}

/// Each construct jaq nests, `n` times.
fn shapes(n: usize) -> Vec<String> {
    let nested = |open: &str, inner: &str, close: &str| open.repeat(n) + inner + &close.repeat(n);
    let row = |item: &str, sep: &str| vec![item; n].join(sep);
    [
        "-".repeat(n) + "1",
        "try ".repeat(n) + "1",
        "try ".repeat(n) + "1" + &" catch 0".repeat(n),
        "reduce ".repeat(n) + ".[]" + &" as $x (0; 1)".repeat(n),
        "foreach ".repeat(n) + ".[]" + &" as [$x] (0; 1; 2)".repeat(n),
        ". as $x | ".repeat(n) + "1",
        "label $a | ".repeat(n) + "1",
        "1 | def f: 1; ".repeat(n) + "1",
        nested("def f: ", "1", "; f"),
        nested("def f(g; $v): ", "g", "; f(1; 2)"),
        nested("if true then ", "1", " else 0 end"),
        nested("if . then 0 elif . then 1 else ", "2", " end"),
        nested("(", "1", ")"),
        nested("[", "1", "]"),
        nested("{a: ", "1", "}"),
        nested("{(", "\"k\"", "): 1}"),
        nested("f(1; ", "1", ")"),
        nested("\"\\(", "1", ")\""),
        format!(". as {} | 1", nested("[$a, ", "$b", "]")),
        format!(". as {} | 1", nested("{a: ", "$b", "}")),
        nested(".[", "0", "]"),
        nested(".a[", ".b", ":]"),
        row(".a", ""),
        row(".[0]", ""),
        row(".a?", ""),
        ".a".to_owned() + &"?".repeat(n),
        format!("{{{}}}", row("a", ", ")),
        format!("{{{}}}", row("$x", ", ")),
        format!("{{{}}}", row("\"k\"", ", ")),
        format!("{{{}}}", row("k: 1", ", ")),
        format!("f({})", row("1", "; ")),
        format!("\"{}\"", row("\\n", "")),
        format!("\"{}\"", row("a\\(1)", "")),
        format!("\"{}\"", row("\\(\"\\(1)\")", "")),
        "if . then 0 ".to_owned() + &"elif . then 0 ".repeat(n) + "else 1 end",
        "def f: 1; ".repeat(n) + "f",
        "def f: .a | [.b, .c]; def g: f; ".repeat(n) + "f | g",
        format!("def f: {}; {} | f", row(".a", " | "), row(".b", " | ")),
        format!(". as [{}] | 1", row("$a", ", ")),
        format!(". as {{{}}} | 1", row("a: $b", ", ")),
    ]
    .into_iter()
    .chain(OPERATORS.iter().map(|op| row("1", &format!(" {op} "))))
    .collect()
}

/// The programs measured: the three of [`under_counted`] at 300 stages, fixed shapes for each
/// construct, and generated ones.
fn programs() -> Vec<String> {
    let mut out: Vec<String> = under_counted(300).into_iter().map(|(_, p)| p).collect();
    out.extend(
        [
            "{a}",
            "{a: {b}}",
            "{\"\\(1)\"}",
            "{\"a\\(1)\"}",
            "{@base64 \"k\"}",
            "{$x, a}",
            ".a.b.c",
            ".[1:2]",
            ".[:.a.b]",
            "{a: .b.c}",
            "{a: {b: {c: .d.e}}}",
            ". as [$a, {b: [$c, {d: $e}]}] | 1",
            ". as {(.a): [$b], $c, \"k\": {e: $f}} | 1",
            "def f(g; $v): def h: def i: g; i; h; f(1; 2)",
            "def f: .a | .b; def g: [.c, .d]; f | g",
            "def f: def g: .a | .b; g | g; f",
            "def f(x): x | x; def g: f(.a); reduce g as $v (0; f($v))",
            "f(1; g(2; h(3; .a.b)))",
            "1 // 2 // 3 or 4 and 5 == 6 != 7 < 8 <= 9 > 10 >= 11",
            "\"a\\(\"b\\(\"c\\(1)\")\")\"",
            "if . then 1 elif . then 2 elif . then 3 else 4 end",
            "if . then 1 end",
            "-.a?.b??",
            "try .a catch .b",
            "label $out | reduce .[] as [$a, $b] (0; break $out)",
            "foreach .[] as {a: $x} (0; . + $x; [., $x])",
            "@base64 \"x\\(.a)y\"",
            "def else: .; if 1 then 1 | else | else end",
            "{if, a: 1 | else}",
            ".[if 1 then 2 end:1 | else]",
            "(.a | .b) |= 1",
            "(.a | .b | .c) = (.d | .e)",
            "((.a | .b) | (.c | .d)) += 1",
            "(.a, .b | .c) |= 1",
            "(if . then .a | .b else .c | .d end) |= 1",
            "(.a // .b | .c) //= 1",
            "(. as $x | .a | .b) |= $x",
            "(def f: .a | .b; .c | .d) |= 1",
            "(label $out | .a | .b) |= 1",
            "((.a | .b) |= ((.c | .d) |= (.e | 1)))",
            ".a | .b | .c |= 1 | .d |= 2",
            "def f: 1; (.a | .b) |= f",
            "[.[] | (.a | .b) |= 1]",
            "{a: ((.b | .c) |= 1)}",
        ]
        .map(str::to_owned),
    );
    // Updates of groups of pipes, each group doubled: the update adds every stage.
    for (pipes, doublings) in [(1, 1), (3, 2), (10, 3), (20, 4), (94, 2), (40, 5)] {
        let mut group = format!("({}.)", ".|".repeat(pipes));
        for _ in 0..doublings {
            group = format!("({group}|{group})");
        }
        out.push(format!("{group} |= 1"));
        out.push(format!("({group}) |= (({group}) |= ({group} | 1))"));
    }
    let mut generate = Programs(Draw(0x2545_F491_4F6C_DD1D));
    for k in 0..20_000 {
        out.push(generate.term(1 + k % 6, true));
    }
    // Each construct repeated, nested or in a row, from short to well past the bound.
    for n in [20, 90, 300] {
        out.extend(shapes(n));
    }
    // Long flat runs inside one block: the count grows with each element.
    for k in 0..400 {
        let n = 20 + k % 120;
        let elements: Vec<String> = (0..n).map(|_| generate.atom(1)).collect();
        let op = OPERATORS[k % OPERATORS.len()];
        out.push(elements.join(&format!(" {op} ")));
        out.push(format!("{{{}}}", vec!["a"; n].join(", ")));
        out.push(format!("\"{}\"", "\\n".repeat(n)));
    }
    out
}

/// Over every program, the estimate is never below the height of jaq's tree. Each program
/// parses: a generator that wrote something jaq refuses would measure nothing.
#[test]
fn the_estimate_is_never_below_the_height_of_jaqs_tree() {
    let worker = std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(|| {
            let mut tightest = (usize::MAX, String::new());
            let mut measured = 0_usize;
            for program in programs() {
                let tree = match parsed_height(&program) {
                    Ok(tree) => tree,
                    Err(refused) => {
                        panic!("jaq refuses a generated program ({refused}): {program}")
                    }
                };
                let estimate = depth(&program);
                assert!(
                    estimate >= tree,
                    "estimate {estimate} under the height {tree}: {program}"
                );
                if estimate - tree < tightest.0 {
                    tightest = (estimate - tree, program);
                }
                measured += 1;
            }
            (measured, tightest)
        })
        .expect("the parsing thread starts");
    let (measured, (margin, program)) = worker.join().expect("the parsing thread returns");
    assert!(
        measured > 20_000,
        "{measured} · tightest margin {margin}: {program}"
    );
}

/// jaq runs a path's key once before the update (`collect_if_once`), and again inside the
/// innermost frame of the base's update when it cannot tell that the key yields one value (it
/// keeps a `Delay`, which `explode` reads in that frame): updated, a key stands on top of the
/// base's update, and the model measures it there.
#[test]
fn a_key_of_an_updated_path_is_measured_inside_the_base_update() {
    let base = vec![".a"; 30].join(" | ");
    let key = vec![".k"; 40].join(" | ");
    let measured =
        |program: &str| parsed_height(program).unwrap_or_else(|refused| panic!("{refused}"));
    let alone = measured(&format!("({base}) |= 1"));
    let keyed = measured(&format!("({base})[{key}] |= 1"));
    let key_alone = measured(&key);
    assert!(
        keyed >= alone + key_alone,
        "the keyed update measures {keyed}, under {alone} + {key_alone}"
    );
    for program in [
        format!("({base})[{key}] |= 1"),
        format!("({base})[{key}:{key}] |= 1"),
        format!(".a[{key}][.b] |= 1"),
    ] {
        let tree = measured(&program);
        assert!(
            depth(&program) >= tree,
            "estimate under the height {tree}: {program}"
        );
    }
}

/// An object alone: its block, the whole program less the top block's [`OPEN`] and the object's
/// token, is never below the object's height, and for `{a}` it is exactly that height, so the
/// constant cannot be one less.
#[test]
fn an_object_block_alone_covers_the_object_and_the_constant_is_tight() {
    let worker = std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(|| {
            let mut generate = Programs(Draw(0x9E37_79B9_7F4A_7C15));
            let mut objects = vec!["{a}".to_owned(), "{a, b}".to_owned()];
            objects.extend((0..5_000).map(|k| generate.object(k % 5)));
            objects
                .into_iter()
                .map(|object| {
                    let tree = parsed_height(&object);
                    let block = depth(&object) - OPEN - 1;
                    (object, tree, block)
                })
                .collect::<Vec<_>>()
        })
        .expect("the parsing thread starts");
    let measured = worker.join().expect("the parsing thread returns");
    for (object, tree, block) in &measured {
        let tree = tree
            .clone()
            .unwrap_or_else(|refused| panic!("{refused}: {object}"));
        assert!(
            *block >= tree,
            "block {block} under the height {tree}: {object}"
        );
    }
    for (object, tree, block) in &measured[..2] {
        assert_eq!(tree.as_ref().ok(), Some(block), "{object}");
    }
}

/// The three programs of [`under_counted`] are deeper than the bound in jaq's own tree, and the
/// estimate refuses them.
#[test]
fn the_under_counted_programs_are_deeper_than_the_bound_in_jaqs_tree() {
    let worker = std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(|| {
            under_counted(300)
                .into_iter()
                .map(|(name, program)| (name, parsed_height(&program)))
                .collect::<Vec<_>>()
        })
        .expect("the parsing thread starts");
    for (name, tree) in worker.join().expect("the parsing thread returns") {
        let tree = tree.unwrap_or_default();
        assert!(tree > crate::MAX_JQ_PROGRAM_DEPTH, "{name}: {tree}");
    }
}
