// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The guard reads the folder a command runs in, as the hook payload gives
//! it. The payload below has the shape of Codex's
//! `pre-tool-use.command.input` schema.

use super::*;

const GOOD: &str =
    "nika: flow\nmodel: mock/echo\ntasks:\n  a:\n    infer: { prompt: \"x\", max_tokens: 10 }\n";
const BAD: &str = "nika: flow\ntasks:\n  a:\n    exec: { command: [\"echo\", \"x\"] }\n  b:\n    after:\n      a: success\n    when: maybe\n    exec: { command: [\"echo\", \"y\"] }\n";

/// A folder with two others in it, each with a `flow.nika`: a clean one in
/// `session`, a red one in `call`.
fn folders() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("dir");
    for (name, body) in [("session", GOOD), ("call", BAD)] {
        std::fs::create_dir(dir.path().join(name)).expect("folder");
        std::fs::write(dir.path().join(name).join("flow.nika"), body).expect("fixture");
    }
    dir
}

/// The exit code and the answer to a Codex shell call that runs `command`
/// in `cwd`; `remote` is the mark it carries, if any.
fn codex(command: &str, cwd: &str, remote: Option<bool>) -> (u8, String) {
    let mut payload = serde_json::json!({
        "session_id": "019b5c1e-0000-7000-8000-000000000000",
        "turn_id": "019b5c1e-0000-7000-8000-000000000001",
        "transcript_path": null,
        "cwd": cwd,
        "hook_event_name": "PreToolUse",
        "model": "a-model",
        "permission_mode": "default",
        "tool_name": "Bash",
        "tool_input": { "command": command },
        "tool_use_id": "call_1",
    });
    if let Some(remote) = remote {
        payload["tool_target_is_remote"] = remote.into();
    }
    let input = parse_payload(&payload.to_string()).expect("the payload parses");
    let out = evaluate(&input, false, Theme::new(false, false, false));
    (out.code, out.text)
}

#[test]
fn a_call_is_judged_in_the_folder_it_runs_in() {
    let dir = folders();
    let at = |name: &str| dir.path().join(name).display().to_string();
    for remote in [None, Some(false)] {
        let (code, text) = codex("nika run flow.nika", &at("call"), remote);
        assert_eq!(code, 2, "{text}");
        assert!(text.contains("nika check refuses flow.nika"), "{text}");
        let (code, text) = codex("nika run flow.nika", &at("session"), remote);
        assert_eq!(code, 0, "{text}");
    }
}

#[test]
fn a_run_on_another_machine_is_judged_by_no_file_of_this_one() {
    let dir = folders();
    let session = dir.path().join("session");
    let here = session.display().to_string();
    let absolute = format!("nika run {}", session.join("flow.nika").display());
    for command in ["nika run flow.nika", absolute.as_str()] {
        let (code, text) = codex(command, &here, Some(true));
        assert_eq!(code, 3, "{command}: {text}");
        assert!(text.contains("another machine"), "{command}: {text}");
    }
    for command in ["ls", "nika check flow.nika", "echo nika run flow.nika"] {
        assert_eq!(codex(command, &here, Some(true)).0, 0, "{command}");
    }
}

/// A folder that is no full path names no folder the guard can know.
#[test]
fn a_folder_that_is_no_full_path_is_unknown() {
    for cwd in ["src", "."] {
        let (code, text) = codex("nika run flow.nika", cwd, None);
        assert_eq!(code, 3, "{cwd}: {text}");
        assert!(text.contains("the cwd is unknown"), "{cwd}: {text}");
    }
}
