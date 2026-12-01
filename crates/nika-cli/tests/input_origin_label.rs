// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic, clippy::disallowed_types)]

//! The label of a value born at a declared input, through the real binary and
//! offline: the run, `trace show`, `trace outputs` and `trace peek` say who
//! supplied the value, as that run's opening frame recorded it.
use std::path::Path;
use std::process::Command;

/// A task that binds a declared input: a `bool` with a default.
const WORKFLOW: &str = r#"nika: input-origin
inputs:
  flag: { type: bool, required: false, default: false }
permits:
  tools: ["nika:jq"]
tasks:
  t:
    invoke: { tool: "nika:jq", args: { input: "${{ inputs.flag }}", expression: "." } }
"#;

/// Tasks that each read a declared input and the output of an `exec:`
/// (content from outside the file): in one text, in the two orders, and
/// across two arguments of one call, the outside content written first.
const MIXED: &str = r#"nika: mixed-origin
inputs:
  audience: { type: string, required: false, default: "team" }
permits:
  exec: ["echo"]
  tools: ["nika:jq"]
tasks:
  page:
    exec: { command: ["echo", "fetched"] }
  input_first:
    with: { page: "${{ tasks.page.output }}" }
    invoke: { tool: "nika:jq", args: { input: "For ${{ inputs.audience }}: ${{ with.page }}", expression: "." } }
  page_first:
    with: { page: "${{ tasks.page.output }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.page }} for ${{ inputs.audience }}", expression: "." } }
  across_args:
    with: { page: "${{ tasks.page.output }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.page }}", expression: '. + " for ${{ inputs.audience }}"' } }
"#;

/// `nika <args>` in `room`, with a scratch home, no keychain, no colour, and
/// the `CI` mark only when `ci`. Its two streams, the run's exit checked.
fn nika(room: &Path, args: &[&str], ci: bool) -> String {
    let mut command = Command::new(env!("CARGO_BIN_EXE_nika"));
    command
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", room.join("home"))
        .env("NIKA_KEYCHAIN", "off")
        .env("NIKA_HARNESS_HOSTS", "off")
        .env("NO_COLOR", "1")
        .current_dir(room);
    if ci {
        command.env("CI", "true");
    }
    let out = command.output().expect("isolated CLI");
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "nika {args:?}: {text}");
    text
}

/// The one line of `text` that names the input, cut at the label.
fn label(text: &str) -> &str {
    let lines: Vec<&str> = (text.lines())
        .filter(|line| line.contains("inputs.flag"))
        .collect();
    let [line] = lines.as_slice() else {
        panic!("one line names the input: {text}");
    };
    let at = line.find("inputs.flag (").unwrap_or(0);
    &line[at..]
}

/// The words on the four surfaces of one launch of the workflow.
fn surfaces(launch: &[&str], ci: bool) -> [String; 4] {
    let room = tempfile::tempdir().expect("isolated room");
    std::fs::create_dir(room.path().join("home")).expect("home");
    std::fs::write(room.path().join("flow.nika"), WORKFLOW).expect("workflow");
    let run: Vec<&str> = (["run", "flow.nika", "--plain"].iter())
        .chain(launch)
        .copied()
        .collect();
    let live = nika(room.path(), &run, ci);
    let trace = std::fs::read_dir(room.path().join(".nika/traces"))
        .expect("traces")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|ext| ext == "ndjson"))
        .expect("recorded trace");
    let trace = trace.to_str().expect("path");
    let shown = nika(room.path(), &["trace", "show", trace], ci);
    let table = nika(room.path(), &["trace", "outputs", trace], ci);
    let peeked = nika(room.path(), &["trace", "peek", trace, "t"], ci);
    for text in [&live, &shown, &table, &peeked] {
        assert!(!text.contains("untrusted input from"), "{text}");
    }
    [&live, &shown, &table, &peeked].map(|text| label(text).to_owned())
}

/// A default the run did not override, a value given on the command line,
/// and the same under the `CI` mark: each launch reads the same on the four
/// surfaces, and each names its own channel.
#[test]
fn a_declared_input_says_who_supplied_it_on_every_surface() {
    let given: &[&str] = &["--var", "flag=true"];
    for (launch, ci, supplied) in [
        (&[][..], false, "file default"),
        (given, false, "command line"),
        (given, true, "command line in CI"),
    ] {
        let words = format!("inputs.flag ({supplied}, untrusted)");
        let [live, shown, table, peeked] = surfaces(launch, ci);
        // The run and its replay carry the row's time after the note.
        for row in [&live, &shown] {
            let rest = row.strip_prefix(words.as_str());
            assert!(
                rest.is_some_and(|rest| rest.is_empty() || rest.starts_with("  ")),
                "{row}"
            );
        }
        assert_eq!(
            [table, peeked],
            [words.clone(), words],
            "{launch:?} ci={ci}"
        );
    }
}

/// The label names ONE origin, the first untrusted one the row's references
/// met: a row that reads an input and then outside content names the input,
/// and says nothing of the content; the two references swapped, it names
/// the content. Pinned in both orders, on the run and on `trace outputs`.
/// "First" is the order of reading inside one text. Across the arguments of
/// a call it is the order of their NAMES, not the order they are written
/// in: the call's arguments are a map sorted by key. `across_args` writes
/// `input:` (the outside content) before `expression:` (the input), and
/// names the input, because `expression` sorts before `input`.
#[test]
fn a_row_that_met_two_origins_names_the_first() {
    let room = tempfile::tempdir().expect("isolated room");
    std::fs::create_dir(room.path().join("home")).expect("home");
    std::fs::write(room.path().join("flow.nika"), MIXED).expect("workflow");
    let told = nika(room.path(), &["run", "flow.nika", "--plain"], false);
    let trace = std::fs::read_dir(room.path().join(".nika/traces"))
        .expect("traces")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|ext| ext == "ndjson"))
        .expect("recorded trace");
    let table = nika(
        room.path(),
        &["trace", "outputs", trace.to_str().expect("path")],
        false,
    );
    // The words a task's one labelled line carries after its note.
    let labelled = |text: &str, id: &str| -> String {
        let lines: Vec<&str> = (text.lines())
            .filter(|line| line.split_whitespace().take(2).any(|word| word == id))
            .filter(|line| line.contains("untrusted"))
            .collect();
        let [line] = lines.as_slice() else {
            panic!("one labelled line for {id}: {text}");
        };
        let at = line.rfind(" · ").map_or(0, |at| at + " · ".len());
        let words = &line[at..];
        words.split("  ").next().unwrap_or(words).to_owned()
    };
    for text in [&told, &table] {
        assert_eq!(
            [
                labelled(text, "input_first"),
                labelled(text, "page_first"),
                labelled(text, "across_args"),
            ],
            [
                "inputs.audience (file default, untrusted)",
                "untrusted input from page",
                "inputs.audience (file default, untrusted)",
            ],
            "{text}"
        );
    }
}
