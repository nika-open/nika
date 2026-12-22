// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::expect_used, clippy::panic)]
// This suite executes the real binary: what a help line promises is judged beside what the
// command prints.
#![allow(clippy::disallowed_types)]

//! Sentences of the binary, held to what the binary does: the help of `nika run --quiet` and of
//! `nika trace show`, the transport a refused `nika mcp` names, and the refusal of a pinned
//! golden whose case file is missing.

use std::process::{Command, Output, Stdio};

#[path = "support/hostless.rs"]
mod hostless;

fn nika(dir: &std::path::Path, args: &[&str]) -> Output {
    let mut command: Command = hostless::command(env!("CARGO_BIN_EXE_nika"));
    command
        .args(args)
        .current_dir(dir)
        .env("HOME", dir)
        .env("COLUMNS", "200")
        .env_remove("NIKA_MCP_TOKEN")
        .stdin(Stdio::null())
        .output()
        .expect("binary runs")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).expect("utf8")
}

/// `text` on one line: a help paragraph wraps where the terminal ends.
fn unwrapped(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn scratch(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("nika-said-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch folder");
    dir
}

const PASSES: &str = "nika: root\npermits: { tools: [\"nika:assert\"] }\ntasks:\n  check:\n    invoke: { tool: \"nika:assert\", args: { condition: true } }\n";

/// `--quiet` prints one line for a run that succeeded, and its help says so.
#[test]
fn quiet_prints_the_one_verdict_line_its_help_promises() {
    let dir = scratch("quiet");
    std::fs::write(dir.join("a.nika"), PASSES).expect("workflow");
    let run = nika(&dir, &["run", "a.nika", "--quiet", "--color", "never"]);
    let out = text(&run.stdout);
    assert_eq!(run.status.code(), Some(0), "{out}{}", text(&run.stderr));
    let lines: Vec<&str> = out.lines().filter(|line| !line.trim().is_empty()).collect();
    assert_eq!(lines.len(), 1, "one line: {out}");
    assert!(lines[0].contains("root · 1 task"), "{out}");
    let help = unwrapped(&text(&nika(&dir, &["run", "--help"]).stdout));
    assert!(help.contains("Quiet: print one verdict line"), "{help}");
    assert!(!help.contains("final verdict card"), "{help}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `trace show` prints the tasks, the waterfall and the card, and its help names the three.
#[test]
fn trace_show_prints_the_tasks_the_waterfall_and_the_card_its_help_names() {
    let dir = scratch("show");
    let shown = text(&nika(&dir, &["trace", "show", "--demo", "--plain"]).stdout);
    let task = shown.find("fetch_top     http 200").expect("a task's row");
    let bar = shown
        .find("fetch_top   [")
        .expect("its bar in the waterfall");
    let card = shown.find("+- nika").expect("the card");
    assert!(task < bar && bar < card, "{shown}");
    let help = unwrapped(&text(&nika(&dir, &["trace", "show", "--help"]).stdout));
    assert!(
        help.contains("its tasks, the time waterfall and the final card"),
        "{help}"
    );
    assert!(!help.contains("final card only"), "{help}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A refused HTTP oracle names the HTTP transport: a public address with no token, and an
/// address the system cannot bind.
#[test]
fn a_refused_http_oracle_names_its_own_transport() {
    let dir = scratch("mcp");
    let http = ["mcp", "--transport", "http", "--port", "0", "--bind"];
    // 192.0.2.1 is reserved for documentation: no machine holds it.
    for (address, why) in [
        ("0.0.0.0", "refusing to serve 0.0.0.0:"),
        ("192.0.2.1", "MCP HTTP transport failed: "),
    ] {
        let refused = nika(&dir, &[&http[..], &[address]].concat());
        let said = text(&refused.stderr);
        assert_eq!(refused.status.code(), Some(1), "{said}");
        assert!(
            said.starts_with("nika mcp: MCP HTTP transport failed: "),
            "{said}"
        );
        assert!(said.contains(why) && !said.contains("stdio"), "{said}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// #2336 · a pinned golden whose case file is missing is refused in one sentence, spaced as one.
#[test]
fn the_refusal_of_a_missing_case_file_reads_as_one_sentence() {
    let dir = scratch("orphan");
    std::fs::write(dir.join("a.nika"), PASSES).expect("workflow");
    std::fs::write(dir.join("a.nika.x.golden.json"), "{}\n").expect("golden");
    let refused = nika(&dir, &["test", "a.nika", "--color", "never"]);
    let said = text(&refused.stdout);
    assert_eq!(refused.status.code(), Some(2), "{said}");
    assert!(
        said.contains(
            "a.nika.x.golden.json is pinned and no case file holds its inputs: write \
             a.nika.x.case.json (`nika test a.nika --case x --update --var <key>=<value>` \
             writes it), or remove the pinned file"
        ),
        "{said}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
