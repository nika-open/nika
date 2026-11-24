// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use super::*;

/// The estimate itself: the least cap the program stays within. The program must read clean.
fn depth(program: &str) -> usize {
    assert_eq!(read(program, usize::MAX), Ok(()), "{program:.80}");
    let (mut lo, mut hi) = (0_usize, 1 << 20);
    while lo < hi {
        let mid = usize::midpoint(lo, hi);
        if read(program, mid).is_err() {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo
}

fn too_deep(program: &str) -> bool {
    matches!(jq_program_bound(program), Err(JqBound::TooDeep { .. }))
}

fn entries(n: usize, entry: impl Fn(usize) -> String) -> String {
    format!("{{{}}}", (0..n).map(entry).collect::<Vec<_>>().join(", "))
}

#[test]
fn a_program_past_the_length_bound_is_refused_by_its_length() {
    let dashes = "-".repeat(100_000) + "1";
    assert_eq!(
        jq_program_bound(&dashes),
        Err(JqBound::TooLong { bytes: 100_001 })
    );
    let one_over = ".".repeat(MAX_JQ_PROGRAM_BYTES + 1);
    assert_eq!(
        jq_program_bound(&one_over),
        Err(JqBound::TooLong {
            bytes: MAX_JQ_PROGRAM_BYTES + 1
        })
    );
}

/// Each construct jaq nests, repeated 300 times: the estimate grows by its cost each time, and
/// past the bound the program is refused.
#[test]
fn every_construct_jaq_nests_is_counted() {
    let n = 300;
    let nested = |open: &str, close: &str| open.repeat(n) + "1" + &close.repeat(n);
    for (name, program, cost) in [
        ("prefix minus", "-".repeat(n) + "1", 1),
        ("try", "try ".repeat(n) + "1", 1),
        (
            "try catch",
            "try ".repeat(n) + "1" + &" catch 0".repeat(n),
            1,
        ),
        (
            "reduce",
            "reduce ".repeat(n) + ".[]" + &" as $x (0; 1)".repeat(n),
            1,
        ),
        (
            "foreach",
            "foreach ".repeat(n) + ".[]" + &" as $x (0; 1)".repeat(n),
            1,
        ),
        ("pipe", ".a | ".repeat(n) + ".", 1),
        ("binding", ". as $x | ".repeat(n) + "1", 2),
        ("addition", "1 + ".repeat(n) + "1", 1),
        ("comma", "1, ".repeat(n) + "1", 1),
        ("and", "true and ".repeat(n) + "true", 1),
        ("update", ".a |= ".repeat(n) + "1", 1),
        ("label", "label $a | ".repeat(n) + "1", 3),
        ("def after a term", "1 | def f: 1; ".repeat(n) + "1", 3),
        ("if", nested("if true then ", " else 0 end"), 2),
        ("paren", nested("(", ")"), 2),
        ("array", nested("[", "]"), 2),
        ("object", nested("{a: ", "}"), 2),
        ("interpolation", nested("\"\\(", ")\""), 2),
        ("path steps", ".a".repeat(n), 1),
        ("index steps", ".".to_owned() + &"[0]".repeat(n), 2),
        ("optional steps", ".a?".repeat(n), 2),
        ("object shorthand", entries(n, |_| "a".to_owned()), 1),
        ("object entries", entries(n, |k| format!("k{k}: 1")), 1),
        (
            "elif",
            "if . then 0 ".to_owned() + &"elif . then 0 ".repeat(n) + "else 1 end",
            1,
        ),
        ("string escapes", format!("\"{}\"", "\\n".repeat(n)), 1),
        (
            "string interpolations",
            format!("\"{}\"", "\\(1)".repeat(n)),
            1,
        ),
    ] {
        assert!(depth(&program) >= n * cost, "{name}: {}", depth(&program));
        assert!(too_deep(&program), "{name}");
    }
}

/// A left-associative chain puts its first operand at the bottom of the tree jaq compiles, so a
/// deep operand stays counted while the operators after it follow.
#[test]
fn a_term_keeps_its_deepest_operand_counted_while_its_operators_follow() {
    let deep = "(".repeat(100) + "1" + &")".repeat(100);
    for (name, program) in [
        ("comma", deep.clone() + &", 1".repeat(100)),
        ("addition", deep.clone() + &" + 1".repeat(100)),
        (
            "string",
            format!("\"{}\"", "\\n".repeat(200)) + &" + 1".repeat(100),
        ),
        ("path", ".a".repeat(200) + &" , 1".repeat(100)),
    ] {
        assert!(depth(&program) >= 300, "{name}: {}", depth(&program));
    }
    // Levels of left-nested chains, each well within the bound on its own.
    let mut nest = String::from("1");
    for level in (0..60).rev() {
        nest = format!(
            "({nest}{})",
            ",1".repeat(250_usize.saturating_sub(2 * level))
        );
    }
    assert!(too_deep(&nest));
}

/// What jaq reads and evaluates in a loop stays flat: a run of `def`s, a run of `?`, text inside
/// strings and comments.
#[test]
fn what_jaq_reads_in_a_loop_stays_flat() {
    for (name, program, most) in [
        ("def run", "def f: 1; ".repeat(1_000) + "f", 3),
        ("postfix try", ".a".to_owned() + &"?".repeat(2_000), 2),
        ("string", format!("\"{}\"", "(([[{{".repeat(2_000)), 1),
        ("comment", format!("# {}\n.", "(((".repeat(2_000)), 1),
        (
            "continued comment",
            format!("# a \\\n {}\n.", "(((".repeat(2_000)),
            1,
        ),
        ("subtraction", "1 - -1".to_owned(), 2),
        ("exponent", "1.5e-3 + 1E+2".to_owned(), 1),
        (
            "keyword keys",
            "{if: 1, then: 2, end: 3, def: 4}".to_owned(),
            5,
        ),
        ("module path", "a::b::c(.)".to_owned(), 3),
        (
            "arguments",
            format!("f({})", vec!["1"; 2_000].join("; ")),
            2,
        ),
    ] {
        assert!(depth(&program) <= most, "{name}: {}", depth(&program));
        assert_eq!(jq_program_bound(&program), Ok(()), "{name}");
    }
}

/// What holds the parse inside it while more follows is still counted when the rest comes:
/// prefixes before a `def` or a bracketed postfix, a `try` while its `catch` parses, and a
/// `reduce` while its arguments parse.
#[test]
fn what_stays_open_while_the_rest_parses_is_still_counted() {
    let n = 100;
    let deep = "(".repeat(n) + "1" + &")".repeat(n);
    for (name, program) in [
        ("prefix before def", "-".repeat(n) + "def f: 1; " + &deep),
        (
            "prefix before a postfix",
            "-".repeat(n) + ".a[" + &deep + "]",
        ),
        (
            "try while catch",
            "try ".repeat(n) + "1" + &format!(" catch {deep}").repeat(n),
        ),
        (
            "reduce while its arguments",
            "reduce ".repeat(n) + ".[]" + &format!(" as $x (0; {deep})").repeat(n),
        ),
        ("pipe before def", ".a | ".repeat(n) + "def f: 1; " + &deep),
    ] {
        assert!(depth(&program) >= n + 2 * n, "{name}: {}", depth(&program));
    }
}

/// The scan reads strings, escapes and brackets as jaq's lexer does: at the first byte that
/// lexer refuses, it stops and names the byte and what was expected there, so nothing past it
/// reaches jaq.
#[test]
fn a_byte_jaqs_lexer_refuses_stops_the_scan_there() {
    let parens = "(".repeat(50_000);
    for (program, offset, expected, found) in [
        (
            format!("\"\\(]\"{parens}"),
            3,
            "a closing parenthesis",
            Some(']'),
        ),
        (
            format!("\"\\(^\"{parens}"),
            3,
            "a closing parenthesis",
            Some('^'),
        ),
        (".a ^ 1".to_owned(), 3, "a token", Some('^')),
        ("(1]".to_owned(), 2, "a closing parenthesis", Some(']')),
        ("[1)".to_owned(), 2, "a closing bracket", Some(')')),
        ("{a: 1".to_owned(), 5, "a closing brace", None),
        ("1)".to_owned(), 1, "a token", Some(')')),
        ("\"abc".to_owned(), 4, "a closing quote", None),
        ("\"\\(1".to_owned(), 4, "a closing parenthesis", None),
        ("\"\\x\"".to_owned(), 2, "a string escape", Some('x')),
        (
            "\"\\u12g4\"".to_owned(),
            5,
            "four hexadecimal digits",
            Some('g'),
        ),
        (
            "\"\\ud800\"".to_owned(),
            3,
            "the code of a Unicode scalar value",
            Some('d'),
        ),
        ("$ x".to_owned(), 1, "an identifier", Some(' ')),
        ("@1".to_owned(), 1, "an identifier", Some('1')),
        ("a::1".to_owned(), 3, "an identifier", Some('1')),
        ("1.".to_owned(), 2, "a digit", None),
        ("1e+".to_owned(), 3, "a digit", None),
        ("if . then 1else 2 end".to_owned(), 12, "a digit", Some('l')),
        (".a | é".to_owned(), 5, "a token", Some('é')),
        ("\u{feff}.".to_owned(), 0, "a token", Some('\u{feff}')),
    ] {
        assert_eq!(
            jq_program_bound(&program),
            Err(JqBound::Malformed {
                offset,
                expected,
                found
            }),
            "{program:.40}"
        );
    }
    // An `if` left open inside an interpolation closes with it: what follows nests for real.
    assert!(too_deep(&format!("\"\\(if)\"{parens}")));
    for program in [
        ".a\u{a0}|\u{3000}.b",
        "\u{b}.",
        "a::$b",
        "1E5",
        "..",
        ".a?//1",
        "\"\\u00e9\\(1)\\/\"",
        "{(\"a\"): 1}",
        "\"a\" as $x | $x",
        "",
    ] {
        assert_eq!(jq_program_bound(program), Ok(()), "{program}");
    }
}

/// In an object, a `,` separates two entries only while nothing holds the term: the body of a
/// `label` or `def` reads on through commas. A keyword outside its construct resets nothing.
#[test]
fn a_comma_or_a_keyword_that_does_not_end_the_term_counts() {
    let commas = "1,".repeat(30_000) + "1";
    let mut programs = vec![
        format!("{{a: label $x | {commas}}}"),
        format!("{{a: def f: {commas}; f}}"),
    ];
    for keyword in ["then", "elif", "else", "end"] {
        programs.push(format!("1, {keyword}, ").repeat(1_000) + "1");
    }
    for program in programs {
        assert!(program.len() <= MAX_JQ_PROGRAM_BYTES, "{program:.40}");
        assert!(too_deep(&program), "{program:.40}");
    }
    assert!(depth("{a: 1, b: (label $x | 1), c: 2}") <= 8);
}

#[test]
fn a_long_flat_program_just_under_the_length_bound_passes() {
    let mut program = String::new();
    let mut k = 0;
    while program.len() < MAX_JQ_PROGRAM_BYTES - 64 {
        program.push_str("def f");
        program.push_str(&k.to_string());
        program.push_str(": .a | tostring; ");
        k += 1;
    }
    program.push_str("f0");
    assert!(program.len() <= MAX_JQ_PROGRAM_BYTES, "{}", program.len());
    assert_eq!(jq_program_bound(&program), Ok(()));
}

#[test]
fn each_refusal_says_what_to_do() {
    let deep = jq_program_bound(&("try ".repeat(1_000) + "1")).err();
    let long = jq_program_bound(&".".repeat(MAX_JQ_PROGRAM_BYTES + 1)).err();
    assert_eq!(deep, Some(JqBound::TooDeep { depth: 257 }));
    for text in [deep, long].iter().flatten().map(ToString::to_string) {
        assert!(
            text.contains(
                "move the literal list into `const:` or an input, or split the expression \
                 across tasks"
            ),
            "{text}"
        );
    }
    let malformed = jq_program_bound("(1]").err().map(|bound| bound.to_string());
    assert_eq!(
        malformed.as_deref(),
        Some("the program cannot be read at byte 2: expected a closing parenthesis, found ']'")
    );
}
