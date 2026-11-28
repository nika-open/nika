// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Night-gauntlet pins that do not live in `tests/verdict_profiles.rs`.
//! Overlapping JSON / native-strict / identity tests moved with 0.116.0.

use super::*;

#[test]
fn infer_permits_on_a_red_file_is_not_exit_0() {
    // B15: a file with findings must not look paste-ready-and-green.
    let dir = std::env::temp_dir().join(format!("nika-b15-red-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let path = dir.join("red.nika");
    std::fs::write(
        &path,
        "nika: red\npermits: { exec: [\"echo\"] }\ntasks:\n  t:\n    after: { ghost: success }\n    exec: { command: [\"echo\", \"hi\"] }\n",
    )
    .expect("fixture");
    let out = run_infer_permits(path.to_str().expect("utf8"), false);
    assert_ne!(out.code, 0, "B15 red file rc≠0");
    assert!(
        out.text.contains("exec:") && !out.text.contains("exec: true"),
        "B15 exec infers the binary, not true"
    );
    assert!(out.text.contains("echo"), "B15 names the argv program");
}

#[test]
fn infer_permits_shell_form_is_comment_only_until_rewritten() {
    let dir = std::env::temp_dir().join(format!("nika-b15-sh-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let path = dir.join("shell.nika");
    std::fs::write(
        &path,
        "nika: sh\npermits: { exec: true }\ntasks:\n  t:\n    exec: { shell: \"echo hi\" }\n",
    )
    .expect("fixture");
    let out = run_infer_permits(path.to_str().expect("utf8"), false);
    assert!(
        !out.text.contains("exec: true"),
        "B15/#1279 never paste exec: true"
    );
    assert!(
        !out.text.lines().any(|line| line.starts_with("  exec:")),
        "a program allowlist cannot admit the unchanged shell body"
    );
    assert!(
        out.text.contains("rewrite shell:") && out.text.contains("command:"),
        "infer permits shell form is comment only until rewritten"
    );
    assert_inferred_boundary_parses(&out.text);
    let json = run_infer_permits(path.to_str().expect("utf8"), true);
    let payload: serde_json::Value = serde_json::from_str(&json.text).expect("JSON output");
    let yaml = payload["permits_yaml"].as_str().expect("inferred YAML");
    assert_inferred_boundary_parses(yaml);
    assert!(
        !yaml.lines().any(|line| line.starts_with("  exec:")),
        "{yaml}"
    );
}

fn assert_inferred_boundary_parses(yaml: &str) {
    let workflow =
        format!("nika: inferred\n{yaml}\ntasks:\n  t:\n    exec: {{ command: [\"echo\"] }}\n");
    nika_schema::parser::parse(
        &workflow,
        nika_schema::source::FileId::new(0),
        nika_schema::parser::ParseMode::Strict,
    )
    .expect("inferred boundary remains a schema-valid mapping");
}

#[test]
fn infer_permits_omits_unknown_exec_but_retains_other_grants() {
    let yaml = tighten_exec_yaml("permits:\n  fs:\n    read: [\"data.txt\"]\n  exec: true\n");
    assert!(yaml.contains("  fs:\n    read:"));
    assert!(!yaml.contains("exec: true"));
    assert_inferred_boundary_parses(&yaml);
}

/// Persona 03: TTY used to stamp `NIKA-BUILTIN-001` on a ghost
/// `mcp:spotify/search` while `--json` carried `NIKA-INVOKE-001`.
#[test]
fn ghost_mcp_tool_uses_the_same_code_on_tty_and_json() {
    let dir = std::env::temp_dir().join(format!("nika-mcp-ghost-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let path = dir.join("spotify.nika");
    std::fs::write(
        &path,
        "nika: spotify-search\npermits:\n  tools: [\"mcp:spotify/search\"]\ntasks:\n  s:\n    invoke:\n      tool: mcp:spotify/search\n      args: { q: x }\n",
    )
    .expect("fixture");
    let file = path.to_str().expect("utf8");
    let theme = Theme::new(false, true, false);
    let human = run(file, false, false, None, theme);
    let json = run(file, true, false, None, theme);
    assert!(
        human.text.contains("NIKA-INVOKE-001"),
        "TTY must print JSON's invoke code"
    );
    assert!(
        !human.text.contains("NIKA-BUILTIN-001"),
        "a ghost MCP server is not a builtin miss"
    );
    assert!(
        json.text.contains("NIKA-INVOKE-001"),
        "JSON must keep INVOKE-001"
    );
}

/// `--infer-permits` on a request that sends `secrets.token` to a host: granted when a rule of
/// the secret allows it, left out with one review line when none does.
#[test]
fn infer_permits_grants_only_a_host_the_secret_is_cleared_for() {
    let dir = std::env::temp_dir().join(format!("nika-infer-secret-host-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let body = |host: &str| {
        format!(
            "nika: carried\nsecrets:\n  token:\n    source: env\n    key: TOKEN\n    egress:\n      \
             - to: \"nika:fetch\"\n        host: \"crm.example.com\"\ntasks:\n  push:\n    invoke:\n      \
             tool: \"nika:fetch\"\n      args:\n        url: \"https://{host}/leads\"\n        \
             headers: {{ authorization: \"Bearer ${{{{ secrets.token }}}}\" }}\n"
        )
    };
    let decided = dir.join("decided.nika");
    std::fs::write(&decided, body("crm.example.com")).expect("fixture");
    let out = run_infer_permits(decided.to_str().expect("utf8"), false);
    assert!(
        out.text.contains("crm.example.com") && !out.text.contains("# review"),
        "infer permits grants only a host the secret is cleared for"
    );
    assert!(
        out.text
            == "permits:\n  net: { http: [\"crm.example.com\"] }\n  exec: false\n  tools: \
         [\"nika:fetch\"]\n",
        "infer permits grants only a host the secret is cleared for"
    );
    assert_inferred_boundary_parses(&out.text);

    let undecided = dir.join("undecided.nika");
    std::fs::write(&undecided, body("other.example.com")).expect("fixture");
    let out = run_infer_permits(undecided.to_str().expect("utf8"), false);
    let granted: Vec<&str> = out
        .text
        .lines()
        .filter(|l| !l.trim_start().starts_with('#') && l.contains("other.example.com"))
        .collect();
    assert!(
        granted == Vec::<&str>::new(),
        "infer permits grants only a host the secret is cleared for"
    );
    let review: Vec<&str> = out
        .text
        .lines()
        .filter(|l| l.contains("would send `secrets.token` to other.example.com"))
        .collect();
    assert_eq!(
        review.len(),
        1,
        "infer permits grants only a host the secret is cleared for"
    );
    assert!(
        review[0].starts_with("#   · `push` would send")
            && review[0].contains("take the secret out of this request")
            && review[0].ends_with("`other.example.com` is not inferred"),
        "infer permits grants only a host the secret is cleared for"
    );
    assert!(
        out.text == withheld_output("push", "other.example.com"),
        "infer permits grants only a host the secret is cleared for"
    );
    assert_inferred_boundary_parses(&out.text);
}

/// The text `--infer-permits` prints for a lone `nika:fetch` whose host it leaves out because
/// `task` would send `secrets.token` there and no rule of that secret allows it.
fn withheld_output(task: &str, host: &str) -> String {
    format!(
        "permits:\n  exec: false\n  tools: [\"nika:fetch\"]\n\n# review — effects this block leaves \
         out:\n#   · `{task}` would send `secrets.token` to {host}, which no `egress:` rule of that \
         secret allows: send it to a destination the file already allows for that secret, or \
         take the secret out of this request. Letting {host} receive `secrets.token` is a \
         decision for the person who owns that secret; `{host}` is not inferred\n"
    )
}

/// A secret in the query of a URL whose host is written literally: the printed review line
/// asks the rule about that host, as `check` does, and names it.
#[test]
fn infer_permits_names_the_literal_host_of_a_url_that_carries_a_secret() {
    let dir = std::env::temp_dir().join(format!("nika-infer-query-host-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let body = |rule: &str| {
        format!(
            "nika: query\nsecrets:\n  token:\n    source: env\n    key: TOKEN\n    egress:\n      \
             - to: \"nika:fetch\"\n        host: \"{rule}\"\npermits:\n  tools: [\"nika:fetch\"]\n\
             tasks:\n  send:\n    invoke:\n      tool: \"nika:fetch\"\n      args: {{ url: \
             \"https://api.example.com/in?key=${{{{ secrets.token }}}}\" }}\n"
        )
    };
    let allowed = dir.join("allowed.nika");
    std::fs::write(&allowed, body("api.example.com")).expect("fixture");
    let out = run_infer_permits(allowed.to_str().expect("utf8"), false);
    assert!(
        out.text
            == "permits:\n  exec: false\n  tools: [\"nika:fetch\"]\n\n# review — effects this \
                block leaves out:\n#   · task `send` reaches a dynamic URL — `net.http` cannot \
                express 'any host'; add the resolved host(s) before running\n",
        "infer permits names the literal host of a url that carries a secret"
    );
    let elsewhere = dir.join("elsewhere.nika");
    std::fs::write(&elsewhere, body("crm.example.com")).expect("fixture");
    let out = run_infer_permits(elsewhere.to_str().expect("utf8"), false);
    assert!(
        out.text == withheld_output("send", "api.example.com"),
        "infer permits names the literal host of a url that carries a secret"
    );
    assert_inferred_boundary_parses(&out.text);
}
