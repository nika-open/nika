// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! #763 — one-obvious-way lints on `check --json` `hints[]`.
//! Sibling of `tests.rs` (that file sits on the 1500-LOC wall).

use super::*;

/// One-obvious-way lints ride `check --json` `hints[]` (warnings, never
/// errors). A skip-for-dependents file names the rule; infer-only does
/// not grow the kind.
#[test]
fn json_exposes_one_obvious_way_hints_as_warnings() {
    let theme = Theme::new(false, true, false);
    let dir = std::env::temp_dir().join(format!("nika-cli-oow-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("tmp");
    let run_json = |name: &str, yaml: &str| {
        let path = dir.join(name);
        std::fs::write(&path, yaml).expect("write");
        run(path.to_str().expect("utf8"), true, false, None, theme)
    };

    let dirty = run_json(
        "d.nika",
        "nika: skip\npermits: { exec: [\"true\"] }\ntasks:\n  a:\n    exec: { command: [\"true\"] }\n    on_error: { skip: true }\n  b:\n    with: { data: \"${{ tasks.a.output }}\" }\n    exec: { command: [\"true\", \"${{ with.data }}\"] }\n",
    );
    assert_eq!(dirty.code, 0, "{}", dirty.text);
    let payload: serde_json::Value = serde_json::from_str(&dirty.text).expect("json");
    assert_eq!(payload["clean"], true, "{payload:#}");
    let hit = payload["hints"]
        .as_array()
        .expect("hints")
        .iter()
        .find(|h| h["kind"] == "one-obvious-way")
        .expect("one-obvious-way hint");
    assert_eq!(hit["code"], "one-obvious-way/002", "{payload:#}");
    assert_eq!(hit["task"], "a", "{payload:#}");
    assert!(
        hit["advice"]
            .as_str()
            .expect("advice")
            .starts_with("one-obvious-way/002"),
        "{payload:#}"
    );

    let clean = run_json(
        "c.nika",
        "nika: ok\ntasks:\n  t:\n    infer: { prompt: hi, max_tokens: 10, model: \"mock/echo\" }\n",
    );
    assert_eq!(clean.code, 0, "{}", clean.text);
    let clean_payload: serde_json::Value = serde_json::from_str(&clean.text).expect("json");
    assert!(
        clean_payload["hints"]
            .as_array()
            .expect("hints")
            .iter()
            .all(|h| h["kind"] != "one-obvious-way"),
        "{clean_payload:#}"
    );
}

/// The report a person reads says of a `shell:` line what `--json` says, with or without a pipe,
/// and the ORDER row claims what its law proves: nothing about the text a file, an input or a
/// model puts in a shell line.
#[test]
fn the_text_report_names_a_value_the_shell_parses_and_order_claims_only_its_law() {
    let theme = Theme::new(false, true, false);
    let dir = std::env::temp_dir().join(format!("nika-cli-shell-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("tmp");
    let head = "permits: { exec: true, tools: [\"nika:read\"], fs: { read: [\"./note.txt\"] } }\n\
                tasks:\n  note:\n    invoke: { tool: \"nika:read\", args: { path: ./note.txt } }\n  \
                show:\n    with: { t: \"${{ tasks.note.output }}\" }\n    exec: ";
    let text = |name: &str, body: &str, json: bool| {
        let path = dir.join(format!("{name}.nika"));
        std::fs::write(&path, format!("nika: {name}\n{head}{body}\n")).expect("write");
        let out = run(path.to_str().expect("utf8"), json, false, None, theme);
        assert_eq!(out.code, 0, "{}", out.text);
        out.text
    };
    for (name, line) in [
        ("plain", "echo ${{ with.t }}"),
        ("piped", "echo ${{ with.t }} | cat"),
        ("redirected", "echo ${{ with.t }} > copy.txt"),
    ] {
        let body = format!("{{ shell: \"{line}\" }}");
        let shown = text(name, &body, false);
        let named: Vec<&str> = (shown.lines())
            .filter(|row| row.contains("HINT") && row.contains("[one-obvious-way/008]"))
            .collect();
        assert_eq!(named.len(), 1, "one /008 row for `{line}`: {shown}");
        assert!(named[0].contains("task `show`"), "{}", named[0]);
        let order = (shown.lines())
            .find(|row| row.contains(" ORDER "))
            .expect("the ORDER row");
        assert!(
            order.contains("no exec: sits downstream of a net-effecting task")
                && order.contains("not judged")
                && !order.contains("never reaches a shell"),
            "{order}"
        );
        // One row on the machine lane, as before.
        let payload: serde_json::Value =
            serde_json::from_str(&text(name, &body, true)).expect("json");
        let rows = (payload["hints"].as_array().expect("hints").iter())
            .filter(|h| h["code"] == "one-obvious-way/008")
            .count();
        assert_eq!(rows, 1, "{payload:#}");
    }
    let argv = text("argv", "{ command: [\"echo\", \"${{ with.t }}\"] }", false);
    assert!(!argv.contains("one-obvious-way/008"), "{argv}");
}
