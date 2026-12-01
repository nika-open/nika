// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The bound on a `nika:jq` program, held where the run hands it to jaq: what it refuses is a
//! typed refusal, and what it admits lexes, compiles and evaluates on the stack an evaluation is
//! given, whatever the worker's own; the shapes these tests build are each written inline. The
//! bound judges the program's text, not its evaluation: how deep a program goes when it runs is
//! the guard's part (`jq_stack.rs`).

use super::{args, jq};

/// The repair a refusal by length names.
const LONG_REPAIR: &str =
    "move the literal list into `const:` or an input, or split the expression across tasks";

/// The repair a refusal by depth names.
const DEEP_REPAIR: &str = "group a long section in parentheses";

/// Programs a scan would under-count if it restarted its count at a keyword that ends a branch
/// of an `if`, or at a `,` between object entries: a definition named like a keyword, a keyword
/// as a shorthand key, a keyword closing a slice's start. `n` pipe stages each.
fn under_counted(n: usize) -> [String; 3] {
    let stages = "|else".repeat(n);
    [
        format!("def else: .; if 1 then 1{stages} end"),
        format!("{{if,a:1{stages}}}"),
        format!(".[if 1 then 2 end:1{stages}]"),
    ]
}

/// Programs the bound refuses and what the refusal says: one past the length, one past the
/// depth, a string whose interpolation is cut by a byte jaq's lexer refuses (before deep
/// nesting that lexer would recurse on), a keyword inside an interpolation, a comma that the
/// body of a `label` or `def` reads on through, levels of left-nested chains, and the programs
/// a scan that restarts its count at a keyword would under-count.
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
    [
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
    .into_iter()
    .chain(under_counted(300).map(|p| (p, "nesting depth exceeds 256 levels")))
    .collect()
}

/// jaq lexes, parses and compiles by recursion with no limit of its own: the program is bounded
/// before it is lexed, so each program past the bound is a typed refusal.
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
        if says.starts_with("over the") {
            assert!(err.message.contains(LONG_REPAIR), "{}", err.message);
        } else if !says.starts_with("cannot be read") {
            assert!(err.message.contains(DEEP_REPAIR), "{}", err.message);
        }
    }
}

/// The deepest program of each construct the bound admits, and of each update shape, run from a
/// thread no larger than the runtime's 2 MiB workers, and from a 1 MiB one. The builtin compiles
/// and evaluates on a stack of its own (`nika_dataflow::jq::guarded`), so the caller's size no
/// longer decides, in a debug build either: before that stack, measured with jaq-core 3.1.1,
/// these programs needed up to 369 KiB of the worker's in a release build and about seven times
/// that in a debug one, where this test had to ask for 4 MiB. None is stopped by the guard. The
/// programs run in a child process: a program that ends the child fails this test, never the
/// test runner. The update of a group doubled eight times is refused.
#[test]
#[allow(
    clippy::disallowed_methods,
    reason = "the test binary reads the one variable it sets on its own child"
)]
fn the_deepest_program_the_bound_admits_runs_on_a_worker_and_a_wasm_stack() {
    let doubled_update = doubled(94, 8) + "|=1";
    assert_eq!(doubled_update.len(), 49_664);
    if std::env::var_os(CHILD).is_some() {
        let null = serde_json::json!({ "a": null });
        // Seventy objects nested under `a`: every path an update shape writes exists.
        let nested = (0..70).fold(
            serde_json::Value::Null,
            |inner, _| serde_json::json!({ "a": inner }),
        );
        let mut programs: Vec<_> = deepest_admitted_programs()
            .into_iter()
            .map(|(name, program)| (name, program, null.clone()))
            .collect();
        programs.extend(
            deepest_admitted(UPDATE_SHAPES)
                .into_iter()
                .map(|(name, program)| (name, program, nested.clone())),
        );
        run_on_worker_stacks(&programs);
        return;
    }
    let child = in_child(concat!(
        module_path!(),
        "::the_deepest_program_the_bound_admits_runs_on_a_worker_and_a_wasm_stack"
    ));
    let said = String::from_utf8_lossy(&child.stderr);
    assert!(
        child.status.success(),
        "a program the bound admits ended the child ({}): {}",
        child.status,
        last_lines(&said, 4)
    );
    assert!(
        String::from_utf8_lossy(&child.stdout).contains("1 passed"),
        "the child ran the test"
    );
    assert!(
        matches!(
            nika_cap::jq_program_bound(&doubled_update),
            Err(nika_cap::JqBound::TooDeep { .. })
        ),
        "the doubled program is refused before it is lexed"
    );
}

/// The last `n` lines of `text`, in their order, joined on one line.
pub(super) fn last_lines(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let skip = lines.len().saturating_sub(n);
    lines.into_iter().skip(skip).collect::<Vec<_>>().join(" · ")
}

/// What the stack test prints of a child that failed: its last lines, in the order it said them.
#[test]
fn the_tail_of_what_the_child_said_keeps_its_order() {
    assert_eq!(last_lines("a\nb\nc\nd\ne", 4), "b · c · d · e");
    assert_eq!(last_lines("a\nb", 4), "a · b");
    assert_eq!(last_lines("", 4), "");
}

/// The variable that tells this test binary it runs as a test's child.
pub(super) const CHILD: &str = "NIKA_JQ_BOUND_CHILD";

/// This test binary, run again for the one test at `path` (its module path and name) with
/// [`CHILD`] set: what it printed and how it ended.
#[allow(
    clippy::disallowed_types,
    reason = "a program that ends the child fails this test, never the test runner"
)]
pub(super) fn in_child(path: &str) -> std::process::Output {
    let name = path.split_once("::").map_or(path, |(_, name)| name);
    std::process::Command::new(std::env::current_exe().expect("the test binary"))
        .args(["--exact", name, "--nocapture", "--test-threads=1"])
        .env(CHILD, "1")
        .output()
        .expect("the child starts")
}

/// Run each program on its input from a thread of each stack size, a runtime worker's and half
/// of it, in a debug build as in a release one: a program that ends the child fails this test,
/// never the test runner.
fn run_on_worker_stacks(programs: &[(&'static str, String, serde_json::Value)]) {
    for stack in [2_usize << 20, 1 << 20] {
        let programs = programs.to_vec();
        let worker = std::thread::Builder::new()
            .stack_size(stack)
            .spawn(move || {
                programs
                    .into_iter()
                    .map(|(name, program, input)| {
                        let outcome = jq(&args(serde_json::json!({
                            "input": input,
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
    ("keyword keys", |n| {
        format!("{{{}}}", vec!["if, then: 1, else"; n].join(", "))
    }),
    ("keyword fields", |n| ".else.end.then".repeat(n)),
    ("alternative", |n| ".b // ".repeat(n) + "1"),
    ("or", |n| "false or ".repeat(n) + "true"),
    ("comparisons", |n| "1 < ".repeat(n) + "2"),
    ("nested def bodies", |n| {
        "def f: ".repeat(n) + "1" + &"; f".repeat(n)
    }),
    ("nested def bodies with arguments", |n| {
        "def f(g; $v): ".repeat(n) + "[g, $v]" + &"; f(1; 2)".repeat(n)
    }),
    // A body counts once, as deep as it is: the bound admits many deep bodies, and a deep body
    // beside a deep term.
    ("a run of deep def bodies", |n| {
        let body = ". | ".repeat(n) + ".";
        format!("def f: {body}; ").repeat(n) + "f"
    }),
    ("a deep def body beside a deep term", |n| {
        let pipe = ". | ".repeat(n) + ".";
        format!("def f: {pipe}; {pipe} | f")
    }),
    ("def named like a keyword", |n| {
        "def else: .; .".to_owned() + &" | else".repeat(n)
    }),
    ("call arguments", |n| {
        "def f(a; b): [a, b]; ".to_owned() + &"f(1; ".repeat(n) + "2" + &")".repeat(n)
    }),
    ("call arguments in a row", |n| {
        let params: Vec<String> = (0..n).map(|k| format!("a{k}")).collect();
        format!(
            "def f({}): a0; f({})",
            params.join("; "),
            vec!["1"; n].join("; ")
        )
    }),
    ("array patterns", |n| {
        "null as ".to_owned() + &"[$a, ".repeat(n) + "$b" + &"]".repeat(n) + " | $b"
    }),
    ("object patterns", |n| {
        "null as ".to_owned() + &"{a: ".repeat(n) + "$b" + &"}".repeat(n) + " | $b"
    }),
    ("patterns in a row", |n| {
        let vars: Vec<String> = (0..n).map(|k| format!("$v{k}")).collect();
        format!("null as [{}] | $v0", vars.join(", "))
    }),
    ("interpolation inside interpolation", |n| {
        "\"\\(\"x\\(".repeat(n) + "1" + &")\")\"".repeat(n)
    }),
    ("slices", |n| "[1, 2] | .".to_owned() + &"[1:]".repeat(n)),
    ("a definition named like a keyword, in an if", |n| {
        format!("def else: .; if 1 then 1{} end", "|else".repeat(n))
    }),
    ("a keyword as a shorthand key", |n| {
        format!("def else: .; {{if,a:1{}}}", "|else".repeat(n))
    }),
    ("a keyword closing a slice's start", |n| {
        format!(
            "def else: .; [1, 2, 3] | .[if 1 then 2 end:1{}]",
            "|else".repeat(n)
        )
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
    deepest_admitted(SHAPES)
}

/// For each of `shapes`, the program repeated as often as the bound admits.
fn deepest_admitted(shapes: &[Shape]) -> Vec<(&'static str, String)> {
    shapes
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

/// A group of `pipes` pipe stages of `.`, doubled `doublings` times: `G0 = (.|.|…|.)`,
/// `G(j+1) = (Gj|Gj)`. jaq updates `(A | B)` by running the update of B inside the innermost
/// frame of A's, so an update of `Gd` nests as deep as all its stages together.
fn doubled(pipes: usize, doublings: usize) -> String {
    let mut group = format!("({}.)", ".|".repeat(pipes));
    for _ in 0..doublings {
        group = format!("({group}|{group})");
    }
    group
}

/// The shapes an update nests through: groups of pipes, updates in an update's right side, a
/// long path, a long pipeline before an update and updates in a pipeline.
const UPDATE_SHAPES: &[Shape] = &[
    ("an update of a group, doubled once", |n| {
        doubled(n, 1) + " |= 1"
    }),
    ("an update of a group, doubled twice", |n| {
        doubled(n, 2) + " |= 1"
    }),
    ("an update of a group, doubled three times", |n| {
        doubled(n, 3) + " |= 1"
    }),
    ("updates nested in an update's right side", |n| {
        let g = ".a | ".repeat(n) + ".a";
        format!("({g}) |= (({g}) |= ({g} | 1))")
    }),
    ("a right-nested chain of updates", |n| {
        ". |= ".repeat(n) + "1"
    }),
    ("an update of a long path", |n| ".a".repeat(n) + " |= 1"),
    ("a long pipeline, then an update", |n| {
        ". | ".repeat(n) + ".a |= 1"
    }),
    ("updates in a pipeline", |n| ".a |= 1 | ".repeat(n) + "."),
    ("every update operator", |n| {
        let ops = ["=", "|=", "+=", "-=", "*=", "/=", "%=", "//="];
        let g = ".a | ".repeat(n) + ".a";
        ops.iter()
            .map(|op| format!("(({g}) {op} 1)"))
            .collect::<Vec<_>>()
            .join(" | ")
    }),
];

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

/// What a depth refusal says to do clears it and keeps the output: a long list or pipe, written
/// in groups, is admitted and evaluates to what the long one means.
#[test]
fn grouping_a_long_section_in_parentheses_clears_the_refusal_and_keeps_the_output() {
    let items: Vec<String> = (0..300).map(|k| k.to_string()).collect();
    let chunked = |size: usize, sep: &str| {
        items
            .chunks(size)
            .map(|chunk| format!("({})", chunk.join(sep)))
            .collect::<Vec<_>>()
    };
    let stages = [".+1"; 300];
    let groups: Vec<String> = stages
        .chunks(50)
        .map(|chunk| format!("({})", chunk.join(" | ")))
        .collect();
    for (flat, grouped, input, output) in [
        (
            format!("[{}]", items.join(", ")),
            format!("[{}]", chunked(100, ", ").join(", ")),
            serde_json::json!(null),
            serde_json::json!((0..300).collect::<Vec<u32>>()),
        ),
        (
            stages.join(" | "),
            groups.join(" | "),
            serde_json::json!(0),
            serde_json::json!(300),
        ),
    ] {
        let refused = jq(&args(
            serde_json::json!({ "input": input, "expression": flat }),
        ))
        .expect_err("the long section is refused");
        assert!(refused.message.contains(DEEP_REPAIR), "{}", refused.message);
        let admitted = jq(&args(
            serde_json::json!({ "input": input, "expression": grouped }),
        ))
        .unwrap_or_else(|err| panic!("{}", err.message));
        assert_eq!(admitted, output);
    }
}
