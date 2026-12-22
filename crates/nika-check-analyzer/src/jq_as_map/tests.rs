// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `jq-as-map` · a map that a stage pipes into maps what that stage built.

use super::*;
use nika_schema::parser::{ParseMode, parse};
use nika_schema::raw::RawAction;
use nika_schema::source::FileId;

fn fires(expr: &str) -> bool {
    let yaml = format!(
        "nika: w\npermits: {{ tools: [\"nika:jq\"] }}\ntasks:\n  score:\n    invoke: {{ tool: nika:jq, args: {{ input: [], expression: {expr:?} }} }}\n"
    );
    let wf = parse(&yaml, FileId::new(0), ParseMode::Strict).expect("parse");
    wf.tasks.iter().any(|task| match &task.value.action {
        RawAction::Invoke(invoke) => jq_as_map_advice(&task.value.id.value, invoke).is_some(),
        _ => false,
    })
}

/// Every row whose answer is not the wanted one, so one run names them all.
fn wrong<'a>(rows: &[(&'a str, bool)]) -> Vec<&'a str> {
    rows.iter()
        .filter(|(expr, want_hint)| fires(expr) != *want_hint)
        .map(|(expr, _)| *expr)
        .collect()
}

/// Measured on 0.125.2 with an import workflow: the expression below (names
/// changed) binds `.` only inside a `def` body and in an array body, and its
/// one map is piped from `.guide | split("\n")`, the array it maps.
/// `[jq-as-map]` fired, and the result was correct.
#[test]
fn jq_as_map_reads_what_a_stage_pipes_into() {
    let measured = r#".after as $n | .before as $o
        | [$n.arcs[] | . as $a | {id: $a.id}] as $arcs
        | def line: . as $l | reduce $arcs[] as $a ($l; sub($a.id; "x"));
        {home: (.home | sub("[0-9]+"; "\($n.total)")),
         guide: (.guide | split("\n") | map(line) | join("\n"))}"#;
    let rows: &[(&str, bool)] = &[
        (measured, false),
        // a longer pipeline, a bound name without brackets, a reduce
        (
            r#". as $in | {a: $in.x, b: (.y | split("\n") | map(ascii_upcase))}"#,
            false,
        ),
        (". as $c | $c | map(.n)", false),
        (". as $c | reduce .[] as $x ([]; . + [$x]) | map(.n)", false),
        // a `def` body ends at its `;`, and so does the binding inside it
        ("def f: . as $l | $l; map(f)", false),
        ("if . as $c | length > 0 then map(.n) else [] end", false),
        // still bare: the pipe of a binding or a label hands its value on,
        // a branch starts a new pipeline, and a `def` opened inside the
        // scope closes at its own `;`
        (". as $c | .x as $y | map(.n)", true),
        (". as $c | label $out | map(.n)", true),
        (". as $c | {v: map(.n)}", true),
        (
            ". as $c | if .a | length > 0 then map(.n) else [] end",
            true,
        ),
        (". as $c | def f: 1; map(f)", true),
        // a keyword inside a name closes nothing
        (". as $c | .send, map(.n)", true),
    ];
    assert_eq!(wrong(rows), Vec::<&str>::new());
}

/// A comment is no code: what it holds neither pipes, nor closes a scope,
/// nor calls a map. Before, the lines were joined first, so the comment's
/// words were read as the program's (`. as $c   # whole input` then
/// `| map(.n)` was silent: `input` read as a stage that pipes).
#[test]
fn a_comment_is_no_code() {
    let rows: &[(&str, bool)] = &[
        (". as $c   # whole input\n| map(.n)", true),
        (". as $c   # whole input\n| $c | map(.n)", false),
        // `;`, `then`, `else` and `end` in a comment end no scope
        (". as $c # then; else end\n| .x as $y | map(.n)", true),
        ("def f: . as $l # ; ends nothing here\n| $l; map(f)", false),
        // a map in a comment is no map, and a pipe there pipes nothing
        (". as $c\n# map(.n)\n| length", false),
        (". as $c # .rows |\n| map(.n)", true),
        // a `#` in a string opens no comment
        (". as $c | \"#\" as $s | map(.n)", true),
        (". as $c | \"# | \" as $s | $s | map(.n)", false),
        // jaq continues a comment past a line that ends with an odd number
        // of backslashes
        (". as $c # one \\\n| map(.n) is still the comment", false),
        (". as $c # two \\\\\n| map(.n)", true),
        (". as $c # one, then a return \\\r\n| map(.n)", false),
    ];
    assert_eq!(wrong(rows), Vec::<&str>::new());
}

/// A word of an `if` is a keyword only where jaq reads one. As the key that
/// opens an object entry it closed the scope before (`{start: .s, end: .e}`
/// ended the scan, so the bare map after it was silent).
#[test]
fn a_word_of_an_if_is_a_keyword_only_where_jaq_reads_one() {
    let rows: &[(&str, bool)] = &[
        (". as $c | {start: .s, end: .e} as $r | map(.n)", true),
        (". as $c | {start: .s, end: .e} as $r | $r | map(.n)", false),
        (". as $c | {start, end} as $r | map(.n)", true),
        (". as $c | {start, end} | map(.n)", false),
        (
            ". as $c | {then: .a, else: .b, elif: .c} as $r | map(.n)",
            true,
        ),
        // inside an `if`, a key named `end` does not close it
        (". as $c | if .a then {end: .e} else map(.n) end", true),
        (
            ". as $c | if .a then {end: .e} else .rows | map(.n) end",
            false,
        ),
        // the `end` that does close an `if` still does, and the binding in
        // its condition is out of scope after `then`
        ("if . as $c | .ok then {end: 1} else map(.n) end", false),
        (". as $c | if .a then 1 else 2 end | map(.n)", false),
        (". as $c | (if .a then 1 else 2 end) as $v | map(.n)", true),
        // a key named `if` or `def` opens nothing: the next entry starts a
        // pipeline of its own
        (". as $c | {if: .a | length, rows: map(.n)}", true),
        (". as $c | {def: .a | length, rows: (.b | map(.n))}", false),
        // a field, a variable, a definition's name and a module path
        (". as $c | .end | map(.n)", false),
        (". as $c | $c.else as $e | map(.n)", true),
        ("def end: . as $l | $l; map(end)", false),
        (". as $c | m::end as $e | map(.n)", true),
    ];
    assert_eq!(wrong(rows), Vec::<&str>::new());
}

/// A destructuring binding is a binding: its pipe hands on the value the
/// binding received. Before, the `]` or `}` of its pattern read as a stage
/// that builds, so the bare map after it was silent.
#[test]
fn a_destructuring_binding_hands_its_value_on() {
    let rows: &[(&str, bool)] = &[
        (". as $c | .pair as [$a, $b] | map(.n)", true),
        (". as $c | .pair as [$a, $b] | $a | map(.n)", false),
        (". as $c | .obj as {a: $x} | map(.n)", true),
        (". as $c | .obj as {a: $x} | $x | map(.n)", false),
        (". as $c | .p as [$a, {b: [$d], end: $e}] | map(.n)", true),
        (". as $c | .p as {$a, \"b\": [$d]} | .rows | map(.n)", false),
        // an array or an object that is no pattern builds a value
        (". as $c | [.a, .b] | map(.n)", false),
        (". as $c | {a: .x} | map(.n)", false),
        // a `reduce` with a pattern builds one too
        (
            ". as $c | reduce .[] as [$k, $v] ({}; .[$k] = $v) | map(.n)",
            false,
        ),
        // the trigger stays the name bound to the whole value: a pattern on
        // `.` binds none, and the advice (`$name | map(...)`) has no name
        (". as [$a, $b] | map(.n)", false),
    ];
    assert_eq!(wrong(rows), Vec::<&str>::new());
}

/// Decided on 1 December 2026: a stage that only hands its input on pipes
/// nothing in, as a binding does. `select(...)` and a lone `.` are read so;
/// every other stage counts as one that builds a value.
#[test]
fn a_stage_that_hands_its_input_on_pipes_nothing_in() {
    let rows: &[(&str, bool)] = &[
        (". as $c | select(.ok) | map(.n)", true),
        (". as $c | select(.ok) | $c | map(.n)", false),
        (
            ". as $c | select(.ok and (.n | length > 0)) | map(.n)",
            true,
        ),
        (". as $c | . | map(.n)", true),
        (". as $c | select(.ok) as $kept | map(.n)", true),
        // what follows the `select` in its stage builds a value
        (". as $c | select(.ok).rows | map(.n)", false),
        (". as $c | .rows | select(length > 0) | map(.n)", false),
        (". as $c | .[] | map(.n)", false),
        // not read as handing on: any other filter, in parentheses or not
        (". as $c | (.) | map(.n)", false),
        (". as $c | debug | map(.n)", false),
        (". as $c | values | map(.n)", false),
    ];
    assert_eq!(wrong(rows), Vec::<&str>::new());
}

/// A construct reads what was piped to the stage it stands in: a group, an
/// object value, an argument, an interpolation or an `if` branch that
/// follows `.items |` maps `.items`. Before, each construct opened as if
/// nothing had been piped, so `. as $in | .items | {total: (map(.price) |
/// add)}` was hinted although its map is correct. One row was pinned that
/// wrong way and is flipped here: `. as $c | .[0] | {v: map(.n)}` maps
/// `.[0]`, and is silent.
#[test]
fn a_construct_reads_what_was_piped_to_its_stage() {
    let rows: &[(&str, bool)] = &[
        // the correct programs: silent
        (". as $in | .items | {total: (map(.price) | add)}", false),
        (
            ". as $in | .items | if length > 0 then map(.price) else [] end",
            false,
        ),
        (". as $c | .[0] | {v: map(.n)}", false),
        (". as $in | .items | (map(.price) | add)", false),
        (". as $in | .items | [map(.price), length]", false),
        (". as $in | .items | select(map(.price) | add > 0)", false),
        (". as $in | .items | \"sum \\(map(.price) | add)\"", false),
        (". as $in | .items |= (map(.price))", false),
        // every entry, argument and branch starts from the same piped value
        (". as $in | .items | {n: length, p: map(.price)}", false),
        (". as $in | .items | f(length; map(.price))", false),
        (
            ". as $in | .items | if .a then 1 elif .b then map(.p) else map(.q) end",
            false,
        ),
        (
            ". as $in | .items | {totals: [{sum: (map(.price) | add)}]}",
            false,
        ),
        // the plain mistake still hints: nothing was piped to the construct
        (". as $in | {total: (map(.price) | add)}", true),
        (". as $in | if .ok then map(.price) else [] end", true),
        (". as $in | (map(.price) | add)", true),
        (". as $in | select(map(.price) | add > 0)", true),
        (". as $in | {totals: [{sum: (map(.price) | add)}]}", true),
        // a binding inside the construct starts over from what it received,
        // and once its entry ends the next one reads the piped value again
        (". as $in | .items | (. as $rows | map(.price))", true),
        (
            ". as $in | .items | {a: . as $d | $d, b: map(.price)}",
            false,
        ),
    ];
    assert_eq!(wrong(rows), Vec::<&str>::new());
}

/// A comma is an operator: both of its sides read what was piped to them.
/// Only the commas of an object separate entries, each a pipeline of its
/// own. Before, every comma started a pipeline, so `.rows | length,
/// map(.n)` hinted on a map that maps `.rows`.
#[test]
fn only_the_commas_of_an_object_start_a_pipeline() {
    let rows: &[(&str, bool)] = &[
        (". as $c | .rows | length, map(.n)", false),
        (". as $c | [.rows | length, map(.n)]", false),
        (". as $c | first(.rows | length, map(.n))", false),
        (". as $c | $c.x, map(.n)", true),
        (". as $c | [$c.x, map(.n)]", true),
        // an object entry is a pipeline of its own
        (". as $c | {a: .rows | length, b: map(.n)}", true),
        (". as $c | {a: .rows | length, b: (.rows | map(.n))}", false),
        // and a binding in one entry is out of scope in the next
        ("{a: . as $c | $c, b: map(.n)}", false),
        ("{a: . as $c | map(.n), b: 1}", true),
        // a `;` separates the arguments of a call the same way
        (". as $c | sub(.a | tostring; map(.n) | tostring)", true),
        ("sub(. as $c | $c; map(.n) | tostring)", false),
    ];
    assert_eq!(wrong(rows), Vec::<&str>::new());
}

/// A string is no code, except inside its `\( … )`, which is. A quote inside
/// an interpolation ends that inner string only.
#[test]
fn a_string_is_code_only_inside_its_interpolation() {
    let rows: &[(&str, bool)] = &[
        (". as $c | \"map(.n) | )\" as $s | map(.n)", true),
        (". as $c | \"map(.n) end ; )\" | length", false),
        (". as $c | \"\\(\"map(\")\" | length", false),
        (". as $c | \"n: \\(map(.n))\"", true),
        (". as $c | \"n: \\($c | map(.n))\"", false),
        (". as $c | \"n: \\(. as $d | \"\\($d | map(.n))\")\"", false),
        (". as $c | \"a\\\"b)\" as $s | map(.n)", true),
        ("\"\\(. as $c | $c)\" | map(.n)", false),
    ];
    assert_eq!(wrong(rows), Vec::<&str>::new());
}

/// `map` is the word, as jaq's lexer delimits it, and its `(` may stand
/// after a space. Before, `map(` was looked for as text: a function whose
/// name ends in `map` hinted, and `map (` did not.
#[test]
fn the_map_is_the_word_and_its_bracket() {
    let rows: &[(&str, bool)] = &[
        (". as $c | map (.n)", true),
        (". as $c | map\n  (.n)", true),
        (". as $c | remap(.n)", false),
        (". as $c | to_map(.n)", false),
        (". as $c | $map | length", false),
        (". as $c | {map: .n} | length", false),
        ("def map(f): [.[] | f]; . as $c | $c | map(.n)", false),
    ];
    assert_eq!(wrong(rows), Vec::<&str>::new());
    // A no-break space is a space to jaq (a YAML string cannot carry this
    // row through `{:?}`, so it is read directly).
    assert!(bare_map_after_bind(".\u{a0}as $c |\u{a0}map(.n)", || {}));
    assert!(!bare_map_after_bind(
        ".\u{a0}as $c |\u{a0}$c\u{2003}| map(.n)",
        || {}
    ));
}

/// The scan reads only a program the run's own bound admits, so never more
/// than its byte bound; a program that bound refuses is a finding of its
/// own. The one exception is a template, which the bound stops at and the
/// run replaces before jaq reads the program.
#[test]
fn a_program_the_bound_refuses_is_not_read() {
    let bare = ". as $c | map(.n)";
    let padded = |bytes: usize| format!("{bare} # {}", "x".repeat(bytes - bare.len() - 3));
    let staged = |stages: usize| format!("{bare}{}", " | .a".repeat(stages));
    let long = padded(nika_cap::MAX_JQ_PROGRAM_BYTES + 1);
    let deep = staged(nika_cap::MAX_JQ_PROGRAM_DEPTH);
    for refused in [long.as_str(), deep.as_str(), ". as $c | map(.n) | (1]"] {
        assert!(nika_cap::jq_program_bound(refused).is_err());
        assert!(!fires(refused), "{refused:.60}");
    }
    let fits = padded(nika_cap::MAX_JQ_PROGRAM_BYTES);
    let shallow = staged(8);
    for admitted in [fits.as_str(), shallow.as_str(), ". as $c | map(.n) | (1)"] {
        assert_eq!(nika_cap::jq_program_bound(admitted), Ok(()));
        assert!(fires(admitted), "{admitted:.60}");
    }
    // A template: the bound stops at its `${{`, the scan reads around it.
    let rows: &[(&str, bool)] = &[
        (". as $c | map(.n) | .[:${{ const.k }}]", true),
        (". as $c | ($c | map(.n)) | .[:${{ const.k }}]", false),
        (". as $c | .[:${{ const.k }}] | map(.n)", false),
        // refused elsewhere than at a template: not read, template or not
        (". as $c | map(.n) | (1] | ${{ const.k }}", false),
    ];
    assert!(nika_cap::jq_program_bound(rows[0].0).is_err());
    assert_eq!(wrong(rows), Vec::<&str>::new());
}

/// A program of a given shape, built from `n` repeats.
type Shape = fn(usize) -> String;

/// The work is counted, not timed: the scan calls its counter once for each
/// byte it reads and each level it closes, and reads no byte any other way.
/// Before, every `. as $` started a scan of its own to the end of its
/// scope: a chain of 400 bindings (4,006 bytes) read 804,400 characters,
/// and twice the chain four times as many.
#[test]
fn the_scan_reads_each_byte_a_bounded_number_of_times() {
    let count = |program: &str| {
        let mut ticks = 0_usize;
        assert!(
            !bare_map_after_bind(program, || ticks += 1),
            "{program:.40}"
        );
        ticks
    };
    // Each shape holds no bare map, so the scan reads it to its end.
    let shapes: [(&str, Shape); 9] = [
        ("a chain of bindings", |n| {
            ". as $v | ".repeat(n) + "\"map(\""
        }),
        ("bindings, each in a group of its own", |n| {
            "(. as $v | ".repeat(n) + "1" + &")".repeat(n)
        }),
        ("definitions and ifs left open, closed at once", |n| {
            "(".to_owned() + &"if . as $v | 1 then def f: ".repeat(n) + "1)"
        }),
        ("ifs, each with a binding in every branch", |n| {
            "if . as $a | 1 then . as $b | 2 else . as $c | 3 end | ".repeat(n) + "1"
        }),
        ("strings, each inside the other's interpolation", |n| {
            "\"\\(. as $v | ".repeat(n) + "1" + &")\"".repeat(n)
        }),
        ("comments", |n| "# . as $v | map(.n) \\\\\n".repeat(n)),
        ("closers and words of an if that close nothing", |n| {
            ") ] } end else ; , ".repeat(n)
        }),
        ("object entries, each with a binding", |n| {
            "{".to_owned() + &"k: . as $v | 1, ".repeat(n) + "z: 1}"
        }),
        ("single bytes that each look ahead", |n| "a|.|".repeat(n)),
    ];
    // The most ticks any program took, in hundredths of a tick per byte.
    let mut worst = 0_usize;
    for (name, shape) in shapes {
        let mut last = 0_usize;
        for n in [50, 100, 200, 400, 800, 1_600] {
            let program = shape(n);
            let ticks = count(&program);
            assert!(
                ticks <= 4 * program.len() + 4,
                "{name}, n={n}: {ticks} ticks for {} bytes",
                program.len()
            );
            // Twice the program, at most twice the work (and a few ticks).
            assert!(
                last == 0 || ticks <= 2 * last + 8,
                "{name}, n={n}: {ticks} ticks after {last}"
            );
            last = ticks;
            worst = worst.max(ticks * 100 / program.len());
        }
    }
    assert!((100..=400).contains(&worst), "ticks per 100 bytes: {worst}");
    // The largest program the gate admits by its length reads the same way.
    let full = "# ".to_owned() + &"x".repeat(nika_cap::MAX_JQ_PROGRAM_BYTES - 2);
    assert!(count(&full) <= 4 * full.len() + 4);
}
