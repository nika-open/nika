// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The bound on a `nika:jq` program, held where the run hands it to jaq: what it refuses is a
//! typed refusal, what it admits lexes, compiles and evaluates within a worker's stack.

use super::{args, jq};

/// The repair a refusal by length or depth names.
const REPAIR: &str =
    "move the literal list into `const:` or an input, or split the expression across tasks";

/// Programs the bound refuses and what the refusal says: one past the length, one past the
/// depth, a string whose interpolation is cut by a byte jaq's lexer refuses (before deep
/// nesting that lexer would recurse on), an `if` closed by its interpolation, a comma that the
/// body of a `label` or `def` reads on through, and levels of left-nested chains.
fn refused_programs() -> Vec<(String, &'static str)> {
    let parens = "(".repeat(60_000);
    let commas = "1,".repeat(30_000) + "1";
    let mut nest = String::from("1");
    for level in (0..60).rev() {
        nest = format!(
            "({nest}{})",
            ",1".repeat(250_usize.saturating_sub(2 * level))
        );
    }
    vec![
        ("-".repeat(100_000) + "1", "over the 65536-byte bound"),
        (
            "try ".repeat(1_000) + "1",
            "nesting depth exceeds 256 levels",
        ),
        (
            format!("\"\\(]\"{parens}"),
            "cannot be read at byte 3: expected a closing parenthesis, found ']'",
        ),
        (
            format!("\"\\(^\"{parens}"),
            "cannot be read at byte 3: expected a closing parenthesis, found '^'",
        ),
        (
            format!("\"\\(if)\"{parens}"),
            "nesting depth exceeds 256 levels",
        ),
        (
            format!("{{a: label $x | {commas}}}"),
            "nesting depth exceeds 256 levels",
        ),
        (
            format!("{{a: def f: {commas}; f}}"),
            "nesting depth exceeds 256 levels",
        ),
        (nest, "nesting depth exceeds 256 levels"),
    ]
}

/// jaq lexes, parses, compiles and evaluates by recursion with no limit of its own: the program
/// is bounded before it is lexed, so each refused program is a typed refusal, never an abort.
#[test]
fn a_jq_program_past_its_bound_is_refused_before_it_is_parsed() {
    for (expression, says) in refused_programs() {
        let err = jq(&args(
            serde_json::json!({ "input": [1], "expression": expression }),
        ))
        .expect_err("bounded");
        assert_eq!(err.code, "NIKA-BUILTIN-JQ-001");
        assert!(
            err.message.starts_with("jq program refused — ") && err.message.contains(says),
            "{says} · {}",
            err.message
        );
        if !says.starts_with("cannot be read") {
            assert!(err.message.contains(REPAIR), "{}", err.message);
        }
    }
}

/// The deepest program of each construct the bound admits, run on `{"a": null}` on a thread no
/// larger than the runtime's 2 MiB workers and the 1 MiB wasm32 stack. Measured with jaq-core
/// 3.1.1 (24 November 2026) in a release build; a debug build needs about seven times the
/// stack, so a debug test gets 4 MiB. Should the bound ever admit a program jaq cannot take
/// there, this test does not fail, it aborts, which is the point.
#[test]
fn the_deepest_program_the_bound_admits_runs_on_a_worker_and_a_wasm_stack() {
    let stacks: &[usize] = if cfg!(debug_assertions) {
        &[4 << 20]
    } else {
        &[2 << 20, 1 << 20]
    };
    for &stack in stacks {
        let worker = std::thread::Builder::new()
            .stack_size(stack)
            .spawn(|| {
                deepest_admitted_programs()
                    .into_iter()
                    .map(|(name, program)| {
                        let outcome = jq(&args(serde_json::json!({
                            "input": { "a": null },
                            "expression": program,
                        })));
                        (name, outcome.map(|_| ()).map_err(|err| err.message))
                    })
                    .collect::<Vec<_>>()
            })
            .expect("the worker starts");
        for (name, outcome) in worker.join().expect("the worker returns") {
            assert_eq!(outcome, Ok(()), "{name} on {stack} bytes");
        }
    }
}

type Shape = (&'static str, fn(usize) -> String);

/// Each construct jaq nests, one shape per line.
const SHAPES: &[Shape] = &[
    ("prefix minus", |n| "-".repeat(n) + "1"),
    ("try", |n| "try ".repeat(n) + "1"),
    ("try catch", |n| {
        "try ".repeat(n) + "1" + &" catch 0".repeat(n)
    }),
    ("reduce", |n| {
        "reduce ".repeat(n) + ".[]" + &" as $x (0; 1)".repeat(n)
    }),
    ("foreach", |n| {
        "foreach ".repeat(n) + ".[]" + &" as $x (0; 1)".repeat(n)
    }),
    ("pipe", |n| ". | ".repeat(n) + "."),
    ("binding", |n| ". as $x | ".repeat(n) + "1"),
    ("addition", |n| "1 + ".repeat(n) + "1"),
    ("comma", |n| {
        "[".to_owned() + &"1, ".repeat(n) + "1] | length"
    }),
    ("and", |n| "true and ".repeat(n) + "true"),
    ("update", |n| ". |= ".repeat(n) + "1"),
    ("label", |n| "label $a | ".repeat(n) + "1"),
    ("def after a term", |n| "1 | def f: 1; ".repeat(n) + "1"),
    ("def run", |n| "def f: 1; ".repeat(n * 8) + "f"),
    ("if", |n| {
        "if true then ".repeat(n) + "1" + &" else 0 end".repeat(n)
    }),
    ("paren", |n| "(".repeat(n) + "1" + &")".repeat(n)),
    ("array", |n| {
        "[".repeat(n) + "1" + &"]".repeat(n) + " | flatten"
    }),
    ("object", |n| {
        "{a: ".repeat(n) + "1" + &"}".repeat(n) + " | [paths] | length"
    }),
    ("interpolation", |n| {
        "\"\\(".repeat(n) + "1" + &")\"".repeat(n)
    }),
    ("prefix before brackets", |n| {
        "-".repeat(n) + &"(".repeat(n / 2) + "1" + &")".repeat(n / 2)
    }),
    ("path steps", |n| ".a".repeat(n)),
    ("index steps", |n| ".".to_owned() + &"[\"a\"]".repeat(n)),
    ("optional steps", |n| ".a?".repeat(n)),
    ("object shorthand", |n| {
        format!("{{{}}}", vec!["a"; n].join(", "))
    }),
    ("object entries", |n| {
        let entries: Vec<String> = (0..n).map(|k| format!("k{k}: .a")).collect();
        format!("{{{}}}", entries.join(", "))
    }),
    ("elif", |n| {
        "if .b then 0 ".to_owned() + &"elif .b then 0 ".repeat(n) + "else 1 end"
    }),
    ("string escapes", |n| format!("\"{}\"", "\\n".repeat(n))),
    ("string parts", |n| format!("\"{}\"", "\\(.a)x".repeat(n))),
    ("left-nested chains", |n| {
        let mut nest = String::from("1");
        for _ in 0..n {
            nest = format!("({nest}{})", ",1".repeat(8));
        }
        format!("[{nest}] | length")
    }),
    ("a deep operand, then a chain", |n| {
        "[".to_owned() + &"(".repeat(n) + "1" + &")".repeat(n) + &", 1".repeat(n) + "] | length"
    }),
    ("paths in an object in a chain", |n| {
        let entry = format!("a: {}", ".a".repeat(n));
        format!("{{{entry}, {entry}}} | .a") + &" | .".repeat(n)
    }),
];

/// For each shape, the program repeated as often as the bound admits.
fn deepest_admitted_programs() -> Vec<(&'static str, String)> {
    SHAPES
        .iter()
        .map(|&(name, shape)| {
            let (mut lo, mut hi) = (1_usize, 4_096);
            while lo < hi {
                let mid = (lo + hi).div_ceil(2);
                if nika_cap::jq_program_bound(&shape(mid)).is_ok() {
                    lo = mid;
                } else {
                    hi = mid - 1;
                }
            }
            (name, shape(lo))
        })
        .collect()
}

/// Every token start, escape, bracket and whitespace jaq's lexer knows, and bytes it refuses.
const FRAGMENTS: &[&str] = &[
    "1",
    "1.5",
    "1e3",
    "1E-2",
    ".",
    "..",
    ".a",
    ".a_1",
    "$x",
    "@csv",
    "a",
    "b2",
    "_c",
    "a::b",
    "a::$b",
    "if",
    "then",
    "elif",
    "else",
    "end",
    "def",
    "label",
    "reduce",
    "as",
    "try",
    "catch",
    "and",
    ";",
    ",",
    ":",
    "?",
    "|",
    "|=",
    "//",
    "!",
    "=",
    "<",
    "-",
    "+",
    " ",
    "\t",
    "\n",
    "\r\n",
    "\u{a0}",
    "\u{3000}",
    "\u{b}",
    "()",
    "[]",
    "{}",
    "(",
    "[",
    "{",
    ")",
    "]",
    "}",
    "\"\"",
    "\"a b\"",
    "\"\\n\\t\\\\\\/\\\"\"",
    "\"\\u00e9\"",
    "\"\\(1)\"",
    "\"\\(",
    "#c\n",
    "#c\\\n",
    "\"",
    "\\",
    "\\u",
    "\\ud800",
    "d83d",
    "zz",
    "\\x",
    "^",
    "&",
    "`",
    "'",
    "é",
    "\u{feff}",
    "1.",
    "1e",
    "1e+",
    "$",
    "@",
    "::",
    "a::",
    "1else",
    "\\(",
    "\\n",
    "#",
];

/// Whenever the bound reads a program as well-formed, jaq's own lexer reads it without error,
/// and whenever it refuses one as malformed, jaq's lexer reports an error too: over a
/// deterministic corpus of programs built from [`FRAGMENTS`].
#[test]
fn the_bound_reads_a_program_as_jaqs_lexer_does() {
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut next = move |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        usize::try_from(state % u64::try_from(below).unwrap_or(1)).unwrap_or(0)
    };
    let (mut clean, mut refused) = (0_usize, 0_usize);
    for _ in 0..200_000 {
        let len = next(12) + 1;
        let program: String = (0..len).map(|_| FRAGMENTS[next(FRAGMENTS.len())]).collect();
        let lexed = jaq_core::load::Lexer::new(program.as_str()).lex().is_ok();
        let verdict = nika_cap::jq_program_bound(&program);
        assert!(
            !matches!(
                verdict,
                Err(nika_cap::JqBound::TooDeep { .. } | nika_cap::JqBound::TooLong { .. })
            ),
            "{program:?}"
        );
        assert_eq!(verdict.is_ok(), lexed, "{program:?} · {verdict:?}");
        if lexed {
            clean += 1;
        } else {
            refused += 1;
        }
    }
    assert!(
        clean > 20_000 && refused > 20_000,
        "{clean} clean, {refused} refused"
    );
}
