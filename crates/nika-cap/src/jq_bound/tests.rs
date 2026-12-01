// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use super::*;

mod height;

/// The estimate itself. The program must read clean.
fn depth(program: &str) -> usize {
    match estimate(program, usize::MAX) {
        Ok(depth) => depth,
        Err(refused) => panic!("{program:.80} · {refused:?}"),
    }
}

fn too_deep(program: &str) -> bool {
    matches!(jq_program_bound(program), Err(JqBound::TooDeep { .. }))
}

fn entries(n: usize, entry: impl Fn(usize) -> String) -> String {
    format!("{{{}}}", (0..n).map(entry).collect::<Vec<_>>().join(", "))
}

/// Programs a scan would under-count if it restarted its count at a keyword that ends a branch
/// of an `if`, or at a `,` between object entries: these keywords are here a function's name, an
/// object key and the end of a slice's first term. `n` pipe stages each.
pub(super) fn under_counted(n: usize) -> [(&'static str, String); 3] {
    let stages = "|else".repeat(n);
    [
        (
            "a definition named like a keyword",
            format!("def else: .; if 1 then 1{stages} end"),
        ),
        (
            "a keyword as a shorthand key",
            format!("{{if,a:1{stages}}}"),
        ),
        (
            "a keyword closing a slice's start",
            format!(".[if 1 then 2 end:1{stages}]"),
        ),
    ]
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

/// Each construct jaq nests, repeated 300 times: the estimate grows by at least its weight each
/// time, and past the bound the program is refused.
#[test]
fn every_construct_jaq_nests_is_counted() {
    let n = 300;
    let nested = |open: &str, close: &str| open.repeat(n) + "1" + &close.repeat(n);
    for (name, program, weight) in [
        ("prefix minus", "-".repeat(n) + "1", 1),
        ("try", "try ".repeat(n) + "1", 1),
        (
            "try catch",
            "try ".repeat(n) + "1" + &" catch 0".repeat(n),
            2,
        ),
        (
            "reduce",
            "reduce ".repeat(n) + ".[]" + &" as $x (0; 1)".repeat(n),
            3,
        ),
        (
            "foreach",
            "foreach ".repeat(n) + ".[]" + &" as $x (0; 1)".repeat(n),
            3,
        ),
        ("pipe", ".a | ".repeat(n) + ".", 2),
        ("binding", ". as $x | ".repeat(n) + "1", 3),
        ("addition", "1 + ".repeat(n) + "1", 1),
        ("comma", "1, ".repeat(n) + "1", 1),
        ("alternative", "1 // ".repeat(n) + "1", 1),
        ("or", "true or ".repeat(n) + "true", 1),
        ("and", "true and ".repeat(n) + "true", 1),
        ("comparisons", "1 < ".repeat(n) + "1", 1),
        ("update", ".a |= ".repeat(n) + "1", 2),
        ("label", "label $a | ".repeat(n) + "1", 2),
        ("def after a term", "1 | def f: 1; ".repeat(n) + "1", 3),
        ("nested def bodies", nested("def f: ", "; f"), 2),
        ("if", nested("if true then ", " else 0 end"), 4),
        ("paren", nested("(", ")"), 5),
        ("array", nested("[", "]"), 5),
        ("object", nested("{a: ", "}"), 5),
        ("call arguments", nested("f(1; ", ")"), 6),
        ("interpolation", nested("\"\\(", ")\""), 5),
        ("path steps", ".a".repeat(n), 1),
        ("index steps", ".".to_owned() + &"[0]".repeat(n), 1),
        ("optional steps", ".a?".repeat(n), 2),
        ("object shorthand", entries(n, |_| "a".to_owned()), 1),
        ("object entries", entries(n, |k| format!("k{k}: 1")), 1),
        (
            "elif",
            "if . then 0 ".to_owned() + &"elif . then 0 ".repeat(n) + "else 1 end",
            3,
        ),
        ("string escapes", format!("\"{}\"", "\\n".repeat(n)), 1),
        (
            "string interpolations",
            format!("\"{}\"", "\\(1)".repeat(n)),
            2,
        ),
        (
            "array patterns",
            format!(". as {} | 1", nested("[$a, ", "]")),
            6,
        ),
        (
            "object patterns",
            format!(". as {} | 1", nested("{a: ", "}")),
            5,
        ),
        ("a run of def", "def f: 1; ".repeat(n) + "f", 2),
        (
            "call arguments in a row",
            format!("f({}1)", "1; ".repeat(n - 1)),
            1,
        ),
        ("a run of ?", ".a".to_owned() + &"?".repeat(n), 1),
    ] {
        let estimate = depth(&program);
        assert!(estimate >= n * weight, "{name}: {estimate}");
        assert!(too_deep(&program), "{name}");
    }
}

/// The programs a scan that restarts its count at a keyword would under-count are refused at
/// 300 stages.
#[test]
fn a_keyword_in_any_position_counts_and_restarts_nothing() {
    for (name, program) in under_counted(300) {
        assert!(depth(&program) >= 600, "{name}: {}", depth(&program));
        assert!(too_deep(&program), "{name}");
    }
    // A keyword between two operands restarts no count.
    for keyword in ["then", "elif", "else", "end"] {
        let program = format!("1, {keyword}, ").repeat(1_000) + "1";
        assert!(program.len() <= MAX_JQ_PROGRAM_BYTES, "{program:.40}");
        assert!(too_deep(&program), "{keyword}");
    }
    // Nor does a comma between object entries, or a `;`.
    let commas = "1,".repeat(30_000) + "1";
    for program in [
        format!("{{a: label $x | {commas}}}"),
        format!("{{a: def f: {commas}; f}}"),
        format!("{{a: 1, {}}}", "b: 1, ".repeat(1_000) + "c: 1"),
        format!("f({})", ["1"; 1_000].join("; ")),
    ] {
        assert!(too_deep(&program), "{program:.40}");
    }
}

/// A block counts its own tokens, then only its deepest child block: a group nested inside the
/// chain adds to the chain once, as deep as it is.
#[test]
fn a_block_counts_its_tokens_and_its_deepest_child_once() {
    assert_eq!(depth("1"), OPEN);
    assert_eq!(depth(".a"), OPEN + 1);
    assert_eq!(depth("(1)"), OPEN + 1 + OPEN);
    assert_eq!(depth("(1), (1)"), OPEN + 3 + OPEN);
    assert_eq!(depth("(1), ((1))"), OPEN + 3 + OPEN + 1 + OPEN);
    assert_eq!(depth("\"a\\nb\\(1)\""), OPEN + 4 + OPEN);
    assert_eq!(depth("{a, b: 1, $c}"), OPEN + 1 + OPEN + 2);
    assert_eq!(depth("{if: 1, then}"), OPEN + 1 + OPEN + 3);
    // What jaq's lexer keeps inside a string or a comment is no token.
    for (name, program) in [
        ("string", format!("\"{}\"", "(([[{{".repeat(2_000))),
        ("comment", format!("# {}\n.", "(((".repeat(2_000))),
        (
            "continued comment",
            format!("# a \\\n {}\n.", "(((".repeat(2_000)),
        ),
    ] {
        assert_eq!(
            depth(&program),
            OPEN + usize::from(name != "string"),
            "{name}"
        );
    }
    for (program, weight) in [
        ("1 - -1", 2),
        ("1.5e-3 + 1E+2", 1),
        ("a::b::c", 0),
        ("$__loc__ | @base64", 1),
        (".. | .a?", 4),
    ] {
        assert_eq!(depth(program), OPEN + weight, "{program}");
    }
}

/// A definition's body is a block of its own: it counts once, as deep as it is, and the
/// definition costs its `def` and its body's token; the `;` that ends the body closes it, as a
/// bracket does. A library of definitions is as deep as its deepest body, never the sum of them.
#[test]
fn a_definition_body_counts_once_as_deep_as_it_is() {
    // `def` and the body's token in the whole program, the body's own tokens in its block.
    assert_eq!(depth("def f: 1; f"), OPEN + 2 + OPEN);
    assert_eq!(depth("def f: .a | .b; f"), OPEN + 2 + OPEN + 3);
    assert_eq!(depth("def f(g; $v): g; f(1; 2)"), OPEN + 4 + OPEN + 1);
    assert_eq!(
        depth("def f: .a | .b; def g: .c; f | g"),
        OPEN + 5 + OPEN + 3
    );
    // A `;` inside a group of the body counts there, and ends nothing.
    assert_eq!(depth("def f: g(1; 2); f"), OPEN + 2 + OPEN + 1 + OPEN + 1);
    // A body inside a body, and a body a bracket or the end of the program leaves open.
    assert_eq!(
        depth("def f: def g: .a; g; f"),
        OPEN + 2 + OPEN + 2 + OPEN + 1
    );
    assert_eq!(depth("[def f: .a]"), OPEN + 1 + OPEN + 2 + OPEN + 1);
    assert_eq!(depth("def f: .a | .b"), OPEN + 2 + OPEN + 3);
    // A keyword as an object key or a field opens no body.
    assert_eq!(depth("{def: .a}"), OPEN + 1 + OPEN + 2);
    assert_eq!(depth(".def | .a"), OPEN + 3);
    // Forty definitions of fifty-one tokens each: two for each, and one body.
    let body = vec![".a"; 26].join(" | ");
    let program = format!("def f: {body}; ").repeat(40) + "f";
    assert_eq!(depth(&program), OPEN + 2 * 40 + OPEN + 51);
    assert_eq!(jq_program_bound(&program), Ok(()));
    // Each body is still bounded on its own, and a run of definitions by its length.
    assert!(too_deep(&format!(
        "def f: {}; f",
        vec![".a"; 200].join(" | ")
    )));
    assert!(too_deep(&("def f: 1; ".repeat(125) + "f")));
    assert_eq!(jq_program_bound(&("def f: 1; ".repeat(124) + "f")), Ok(()));
}

/// A group of `pipes` pipe stages of `.`, doubled `doublings` times (`G(j+1) = (Gj|Gj)`).
fn doubled(pipes: usize, doublings: usize) -> String {
    let mut group = format!("({}.)", ".|".repeat(pipes));
    for _ in 0..doublings {
        group = format!("({group}|{group})");
    }
    group
}

/// jaq updates `A | B` by running the update of B inside the innermost frame of A's: the left
/// side of an update costs every part of it, a group included. The update of a group doubled
/// eight times, under the length bound, is refused. Doubling the left side of
/// an update doubles what the update adds; outside an update a doubled group adds one block.
#[test]
fn an_update_counts_every_part_of_its_left_side() {
    let doubled_update = doubled(94, 8) + "|=1";
    assert_eq!(doubled_update.len(), 49_664);
    assert!(too_deep(&doubled_update));
    for d in 0..2 {
        let (single, twice) = (doubled(10, d), doubled(10, d + 1));
        let updated = (
            depth(&format!("{single} |= 1")),
            depth(&format!("{twice} |= 1")),
        );
        let piped = (
            depth(&format!("{single} | 1")),
            depth(&format!("{twice} | 1")),
        );
        // What the update adds over the same group in a pipe doubles with the group.
        assert!(
            updated.1 - piped.1 >= 2 * (updated.0 - piped.0),
            "{d}: {updated:?} {piped:?}"
        );
        assert!(piped.1 - piped.0 <= OPEN + 3, "{d}: {piped:?}");
    }
    // An update in an update's right side runs inside the outer update: both left sides add.
    let g = vec![".a"; 20].join(" | ");
    let alone = depth(&format!("({g}) |= ({g} | 1)"));
    let nested = depth(&format!("({g}) |= (({g}) |= ({g} | 1))"));
    assert!(
        nested - alone >= alone - depth(&format!("{g} | 1")),
        "{alone} {nested}"
    );
}

/// The left side of an update starts at the last `|`, `,` or `;` of its block, or at the `if`,
/// `then`, `elif` or `else` of the branch it stands in: a long pipeline before an update, many
/// updates in a pipeline, or a long branch before an update in it, is not one left side. After
/// `end` the whole `if` is part of the left side. Once a definition is named like a word of
/// `if … end`, such a word may be a call: a block that reads an `if` then charges from its start.
#[test]
fn a_pipe_before_an_update_starts_a_new_left_side() {
    for program in [
        ".a | ".repeat(100) + ".a |= 1",
        ".a |= 1 | ".repeat(60) + ".",
        "f(".to_owned() + &".a | ".repeat(60) + ".a; .b |= 1)",
        "[".to_owned() + &".a | ".repeat(60) + ".a, .b |= 1]",
    ] {
        assert_eq!(jq_program_bound(&program), Ok(()), "{program:.40}");
    }
    let branch = ".a | ".repeat(60) + ".a";
    for program in [
        format!("if . then {branch} |= 1 else . end"),
        {
            let short = ".a | ".repeat(20) + ".a";
            format!("if {short} |= 1 then . elif . then {short} |= 1 else {short} |= 1 end")
        },
        format!("if . then . end | {branch} |= 1"),
    ] {
        assert_eq!(jq_program_bound(&program), Ok(()), "{program:.40}");
    }
    for program in [
        format!("if . then {branch} else . end |= 1"),
        format!("if . then {branch} end | .a, if . then {branch} else . end |= 1"),
        format!("def else: .; if . then {branch} |= 1 else . end"),
        format!("if . then def end: .; {branch} |= 1 else . end"),
    ] {
        assert!(too_deep(&program), "{program:.40}");
    }
    assert!(depth(&format!("{branch} |= 1")) < depth(&format!("({branch}) |= 1")));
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
    // A keyword inside an interpolation closes nothing: what follows nests for real.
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

/// A long program can stay shallow: lists grouped in groups, each counted once as its deepest.
#[test]
fn a_long_program_grouped_in_groups_passes_just_under_the_length_bound() {
    let inner = format!("({})", ["1"; 100].join(","));
    let middle = format!("({})", [inner.as_str(); 10].join(","));
    let mut program = String::from("[");
    while program.len() + middle.len() + 2 < MAX_JQ_PROGRAM_BYTES {
        if program.len() > 1 {
            program.push(',');
        }
        program.push_str(&middle);
    }
    program.push(']');
    assert!(
        program.len() > MAX_JQ_PROGRAM_BYTES - 2 * middle.len(),
        "{}",
        program.len()
    );
    assert_eq!(jq_program_bound(&program), Ok(()));
}

/// What the refusal says to do clears it: a long list or pipe, written in groups.
#[test]
fn grouping_a_long_section_in_parentheses_clears_the_refusal() {
    let items: Vec<String> = (0..300).map(|k| k.to_string()).collect();
    let flat = format!("[{}]", items.join(", "));
    let grouped = format!(
        "[{}]",
        items
            .chunks(100)
            .map(|chunk| format!("({})", chunk.join(", ")))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let pipe = [".a"; 300].join(" | ");
    let group = format!("({})", [".a"; 100].join(" | "));
    let piped = [group.as_str(); 3].join(" | ");
    for (refused, admitted) in [(flat, grouped), (pipe, piped)] {
        assert!(too_deep(&refused), "{refused:.40}");
        assert_eq!(jq_program_bound(&admitted), Ok(()), "{admitted:.40}");
    }
}

#[test]
fn each_refusal_says_what_to_do() {
    let deep = jq_program_bound(&("try ".repeat(1_000) + "1")).err();
    let long = jq_program_bound(&".".repeat(MAX_JQ_PROGRAM_BYTES + 1)).err();
    assert_eq!(deep, Some(JqBound::TooDeep { depth: 257 }));
    let deep = deep.as_ref().map(ToString::to_string).unwrap_or_default();
    assert!(
        deep.starts_with("the program's nesting depth exceeds 256 levels (estimated ≥257")
            && deep.contains("group a long section in parentheses")
            && deep.contains("or split the step across tasks"),
        "{deep}"
    );
    let long = long.as_ref().map(ToString::to_string).unwrap_or_default();
    assert!(
        long.contains(
            "move the literal list into `const:` or an input, or split the expression across \
             tasks"
        ),
        "{long}"
    );
    let malformed = jq_program_bound("(1]")
        .err()
        .as_ref()
        .map(ToString::to_string);
    assert_eq!(
        malformed.as_deref(),
        Some("the program cannot be read at byte 2: expected a closing parenthesis, found ']'")
    );
}

/// A refusal is a standard error: a caller carries it as `dyn Error`, its text is its display,
/// and it wraps no other error.
#[test]
fn a_refusal_is_a_standard_error() {
    let refusal = JqBound::TooLong { bytes: 70_000 };
    let carried: &dyn std::error::Error = &refusal;
    assert_eq!(carried.to_string(), refusal.to_string());
    assert!(carried.source().is_none());
}

/// What a stopped evaluation says, word for word: the stack it was given, the shapes that spend
/// it and what to do. An author, or the model that wrote the program, repairs from this text.
#[test]
fn a_stopped_evaluation_names_its_stack_and_what_to_do() {
    let too_deep = JqEvalBound::TooDeep {
        stack_bytes: 16 * 1024 * 1024,
    };
    assert_eq!(
        too_deep.to_string(),
        "the program recursed deeper than the 16 MiB of stack one jq evaluation is given (a \
         definition or a closure that calls itself without end, or as deep as its input): give \
         the recursion a base case its input reaches, or bound its depth (count down a `$depth` \
         argument, or take `limit(n; …)` of a generator), or fold the input with `reduce` or \
         `foreach` instead of recursing, or split the step across tasks"
    );
    assert_eq!(
        JqEvalBound::Unmeasured.to_string(),
        "the stack a jq evaluation has left cannot be measured on this platform, and an \
         evaluation that cannot be stopped is not started"
    );
    let carried: &dyn std::error::Error = &too_deep;
    assert_eq!(carried.to_string(), too_deep.to_string());
    assert!(carried.source().is_none());
}

/// A stack size reads in whole mebibytes when it is that many, in bytes otherwise.
#[test]
fn a_stack_size_reads_in_whole_mebibytes_or_in_bytes() {
    assert_eq!(stack_size(1024 * 1024), "1 MiB");
    assert_eq!(stack_size(16 * 1024 * 1024), "16 MiB");
    assert_eq!(stack_size(1024 * 1024 + 1), "1048577 bytes");
    assert_eq!(stack_size(512 * 1024), "524288 bytes");
    assert_eq!(stack_size(0), "0 bytes");
}

/// Only the group right after a definition's name holds its parameters: a `:` after any other
/// group, an object key in parentheses or a slice's start, opens no definition body, and what
/// follows counts in the block it stands in.
#[test]
fn a_colon_after_a_group_that_holds_no_parameters_opens_no_body() {
    // The top block: the object's token; the object: the key's group and five tokens; the key's
    // group: nothing but [`OPEN`].
    assert_eq!(
        depth("{(\"a\"): .b | .c | .d}"),
        OPEN + 1 + (OPEN + 6 + OPEN)
    );
    // The bracket: its own token, the group of the start, `:` (no weight) and three tokens.
    assert_eq!(depth(".[(0): .a | .b]"), OPEN + 2 + (OPEN + 4 + OPEN));
}

/// jaq continues a comment past a line that ends with an odd number of backslashes, read after
/// the line's carriage return is dropped: what follows is still the comment.
#[test]
fn a_comment_continues_past_a_backslash_before_a_carriage_return() {
    assert_eq!(jq_program_bound("# continued \\\r\n)"), Ok(()));
    assert!(matches!(
        jq_program_bound("# ended \\\\\r\n)"),
        Err(JqBound::Malformed { offset: 12, .. })
    ));
}
