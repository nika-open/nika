// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use super::{
    BoundBreach, MAX_COMPACT_BLOCK_RUN, MAX_DOCUMENT_DEPTH, MAX_INDENT_BYTES, check,
    compact_block_run, lines,
};

/// `n` block mappings nested one space deeper per line: `n` levels.
fn nested_mappings(n: usize) -> String {
    let mut text = String::new();
    for i in 0..n {
        text.push_str(&" ".repeat(i));
        text.push_str("k:\n");
    }
    text
}

/// `n` keys each over an unindented sequence, one space deeper per pair:
/// `2 n` levels, every line under both per-line bounds.
fn indentless_pairs(n: usize) -> String {
    let mut text = String::new();
    for i in 0..n {
        let pad = " ".repeat(i);
        text.push_str(&pad);
        text.push_str("a:\n");
        text.push_str(&pad);
        text.push_str("-\n");
    }
    text
}

fn breach(source: &str) -> BoundBreach {
    check(source).expect_err("a source past a bound is refused")
}

#[test]
fn the_bounds_split_lines_where_the_reader_does() {
    let split: Vec<(usize, &str)> = lines("a\r\nb\rc\nd").collect();
    assert_eq!(split, [(0, "a"), (3, "b"), (5, "c"), (7, "d")]);
    assert_eq!(lines("").collect::<Vec<_>>(), [(0, "")]);
    assert_eq!(lines("x\n").collect::<Vec<_>>(), [(0, "x"), (2, "")]);
    assert_eq!(
        lines("é\r\r\nb\r").collect::<Vec<_>>(),
        [(0, "é"), (3, ""), (5, "b"), (7, "")]
    );
}

#[test]
fn compact_block_run_counts_only_leading_indicators() {
    // A `-` inside a value (`key: a-b`) or a lone list item (`- one`)
    // is not a nesting run — the cap must not false-fire on real YAML.
    assert_eq!(compact_block_run("- one"), 1);
    assert_eq!(compact_block_run("key: a-b-c"), 0);
    assert_eq!(compact_block_run("- - - x"), 3);
    assert_eq!(compact_block_run("-"), 1); // dash at EOL is a level
    assert_eq!(compact_block_run(""), 0);
    // An explicit key, its value, and any mix with entries count too.
    assert_eq!(compact_block_run("? a"), 1);
    assert_eq!(compact_block_run(": b"), 1);
    assert_eq!(compact_block_run("- ? : - x"), 4);
    assert_eq!(compact_block_run("?"), 1);
    assert_eq!(compact_block_run("- key: value"), 1);
    // An indicator glued to text is a plain scalar, never a level.
    assert_eq!(compact_block_run("-1"), 0);
    assert_eq!(compact_block_run("?x"), 0);
    assert_eq!(compact_block_run(":x"), 0);
    assert_eq!(compact_block_run("- ?x"), 1);
    // A tab separates indicators as a space does, and leading blanks
    // (spaces or tabs) come before the run, never inside its count.
    assert_eq!(compact_block_run("-\t? - x"), 3);
    assert_eq!(compact_block_run("- \t? x"), 2);
    assert_eq!(compact_block_run("\t- - x"), 2);
    assert_eq!(compact_block_run(" \t ? x"), 1);
    assert_eq!(compact_block_run("\tkey: - x"), 0);
}

#[test]
fn each_line_bound_names_its_line() {
    let over_indent = format!("a:\n{}b: 1\n", " ".repeat(MAX_INDENT_BYTES + 1));
    let refusal = breach(&over_indent);
    assert_eq!(refusal.line(), Some(2));
    assert!(
        refusal
            .message()
            .starts_with("line 2 is indented 1025 spaces"),
        "{refusal}"
    );
    let over_run = format!("a:\n{}x\n", "- ".repeat(MAX_COMPACT_BLOCK_RUN + 1));
    let refusal = breach(&over_run);
    assert_eq!(refusal.line(), Some(2));
    assert!(
        refusal
            .message()
            .starts_with("line 2 opens 257 compact block levels"),
        "{refusal}"
    );
}

/// The document bound counts levels across lines: at exactly the bound the
/// text passes, one level more is refused on the line that opens it.
#[test]
fn the_document_bound_holds_at_exactly_its_depth() {
    check(&nested_mappings(MAX_DOCUMENT_DEPTH)).expect("a document at the bound passes");
    let refusal = breach(&nested_mappings(MAX_DOCUMENT_DEPTH + 1));
    assert_eq!(refusal.line(), Some(MAX_DOCUMENT_DEPTH + 1));
    assert!(
        refusal
            .message()
            .starts_with("line 257 nests 257 levels deep (max 256)")
            && refusal.message().contains("stack-safety bound"),
        "{refusal}"
    );
}

/// Levels that each line keeps under its own bounds still add up: a key
/// over an unindented sequence opens two levels per column, and flow
/// collections add to the block ones. The document bound counts them all.
#[test]
fn levels_under_every_line_bound_still_add_up_to_the_document_bound() {
    let pairs = indentless_pairs(200);
    let refusal = breach(&format!("{pairs}{}x\n", " ".repeat(200)));
    assert!(
        refusal.message().contains("nests 257 levels deep"),
        "{refusal}"
    );

    let block_then_flow = format!(
        "{}{}{}{}\n",
        nested_mappings(100),
        " ".repeat(100),
        "[".repeat(200),
        "]".repeat(200)
    );
    let refusal = breach(&block_then_flow);
    assert_eq!(refusal.line(), Some(101));
    assert!(
        refusal.message().contains("nests 257 levels deep"),
        "{refusal}"
    );
}

/// A text the reader itself refuses is left to the loader, which names the
/// error in its own words; a document after the first is not read, as the
/// loader reads the first one only; real YAML well under every bound
/// passes.
#[test]
fn a_scan_error_is_left_to_the_loader_and_real_yaml_passes() {
    assert_eq!(check("a: [\n"), Ok(()));
    let second = format!("a: 1\n---\n{}", nested_mappings(MAX_DOCUMENT_DEPTH + 1));
    assert_eq!(check(&second), Ok(()));
    let workflow = "nika: x\ntasks:\n  a:\n    infer:\n      prompt: |\n        - - - text\n        ? a question\n";
    assert_eq!(check(workflow), Ok(()));
}

/// The margin the bound promises, measured: the loader reads a document at
/// the bound, in the deepest form the per-line bounds allow, on a thread
/// whose stack is half the 2 MiB default.
#[test]
fn the_loader_reads_a_document_at_the_bound_on_a_one_mib_stack() {
    let pairs = indentless_pairs(MAX_DOCUMENT_DEPTH / 2);
    let source = format!("{pairs}{}x\n", " ".repeat(MAX_DOCUMENT_DEPTH / 2));
    check(&source).expect("the document sits at the bound");
    let reader = std::thread::Builder::new()
        .stack_size(1024 * 1024)
        .spawn(move || marked_yaml::parse_yaml(0, &source).is_ok())
        .expect("a test thread starts");
    assert_eq!(reader.join().ok(), Some(true));
}
