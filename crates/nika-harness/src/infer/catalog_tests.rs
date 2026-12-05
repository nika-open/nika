// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The catalog form of the profile, against a scripted codex that answers
//! the way codex-cli 0.174.0 does: its version line, its feature listing
//! with three flags at the stage `removed`, the catalog it ships, and the
//! catalog in effect under the file it is handed.

// The scripted seats are shell scripts: unix only, declared under plain
// `cfg(test)` so the production-file filter reads this module as a test.
#![cfg(unix)]

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::tests::{scripted_codex, scripted_codex_with};
use super::*;

/// The catalog the scripted binary ships: one model in code mode with a
/// tool of its own, one with `apply_patch` alone.
const SHIPPED: &str = concat!(
    r#"{"models":[{"slug":"gpt-a","tool_mode":"code_mode_only","apply_patch_tool_type":"freeform","#,
    r#""experimental_supported_tools":["clock"],"priority":1},"#,
    r#"{"slug":"gpt-b","apply_patch_tool_type":"freeform","experimental_supported_tools":[],"priority":2}]}"#
);

/// A catalog rendering that answers with the file it was handed, the way
/// the real binary does.
pub(super) const EFFECTIVE_IS_THE_FILE: &str = "cat \"$catalog\"";

/// Every call that reaches the scripted seat's body leaves its argv, one
/// word a line, and a turn that answers `ok`.
const ANSWERING_BODY: &str = r#"
printf '%s\n' "$@" > "$(dirname "$0")/argv.txt"
if [ -n "$catalog" ]; then
  cp "$catalog" "$(dirname "$0")/catalog-seen.json"
  ls -l "$catalog" | cut -c1-10 > "$(dirname "$0")/catalog-mode.txt"
  ls -ld "$(dirname "$catalog")" | cut -c1-10 > "$(dirname "$0")/control-mode.txt"
fi
IFS= read -r _prompt
printf '%s\n' '{"type":"turn.started"}'
printf '%s\n' '{"type":"item.completed","item":{"id":"m","type":"agent_message","text":"ok"}}'
printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}'
"#;

/// A body that would keep the prompt if one ever reached it.
pub(super) const CAPTURING_BODY: &str = "cat > \"$(dirname \"$0\")/prompt-capture.txt\"\nexit 0";

/// The scripted 0.174: `--version`, `features list` (two removed flags
/// reading `true`, as measured), `debug models --bundled`, and
/// `debug models` answered by `effective`. `shell_tool` reads
/// `shell_tool_state`.
pub(super) fn catalog_minor(shell_tool_state: &str, bundled: &str, effective: &str) -> String {
    let listing: String = tool_free::DISABLED_FEATURES
        .iter()
        .map(|feature| match *feature {
            "worktrees" | "realtime_conversation" => format!(" '{feature}  removed  true'"),
            "skill_search" => format!(" '{feature}  removed  false'"),
            "shell_tool" => format!(" '{feature}  stable  {shell_tool_state}'"),
            _ => format!(" '{feature}  stable  false'"),
        })
        .collect::<Vec<_>>()
        .concat();
    format!(
        "if [ \"${{1:-}}\" = --version ]; then printf '%s\\n' 'codex-cli 0.174.0'; exit 0; fi\n\
         catalog=''\n\
         for arg in \"$@\"; do case \"$arg\" in model_catalog_json=*) \
         catalog=${{arg#model_catalog_json=}}; catalog=${{catalog#\\\"}}; catalog=${{catalog%\\\"}};; \
         esac; done\n\
         case \" $* \" in\n\
         *' features list '*) printf '%s\\n'{listing}; exit 0;;\n\
         *' debug models --bundled '*) {bundled}; exit $?;;\n\
         *' debug models '*) {effective}; exit $?;;\n\
         esac"
    )
}

pub(super) fn ships() -> String {
    format!("printf '%s\\n' '{SHIPPED}'")
}

async fn run(bin: PathBuf) -> Result<HarnessInferOutcome, InferGradeError> {
    run_as(bin, "openai/gpt-a").await
}

async fn run_as(bin: PathBuf, model: &str) -> Result<HarnessInferOutcome, InferGradeError> {
    meet_with_adapter(
        "codex",
        StructuredOutputGrade::Text,
        Adapter::Codex(CodexExec::with_command(bin)),
    )
    .expect("meet")
    .run(HarnessInferRequest::new("hi", model))
    .await
}

fn argv(dir: &Path) -> Vec<String> {
    std::fs::read_to_string(dir.join("argv.txt"))
        .expect("the seat was reached")
        .lines()
        .map(str::to_owned)
        .collect()
}

/// On a catalog minor the one-shot carries the catalog, the file it names
/// held the binary's own catalog with every tool setting neutral, it was
/// private to the seat in a directory open to its owner alone, and it sat
/// outside the seat's working directory.
#[tokio::test]
async fn a_catalog_minor_hands_the_seat_its_own_catalog_made_neutral() {
    let prelude = catalog_minor("false", &ships(), EFFECTIVE_IS_THE_FILE);
    let (dir, bin) = scripted_codex_with(&prelude, ANSWERING_BODY);
    let out = run(bin).await.expect("the measured minor answers");
    assert_eq!(out.output, "ok");
    assert_eq!(out.attested_version, (0, 174));

    let argv = argv(dir.path());
    let handed = argv
        .iter()
        .position(|word| word.starts_with("model_catalog_json="))
        .expect("the catalog is on the exec argv");
    assert_eq!(argv[handed - 1], "-c", "{argv:?}");
    let working = argv
        .iter()
        .position(|word| word == "-C")
        .expect("the working directory is on the argv");
    let last_flag = argv
        .iter()
        .rposition(|word| word == "--disable")
        .expect("the profile");
    assert!(last_flag < handed && handed < working, "{argv:?}");
    let file = argv[handed]
        .trim_start_matches("model_catalog_json=")
        .trim_matches('"');
    assert!(
        !Path::new(file).starts_with(&argv[working + 1]),
        "the catalog sits in the working directory: {argv:?}"
    );

    let seen: Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join("catalog-seen.json")).expect("the file was there"),
    )
    .expect("JSON");
    assert_eq!(
        seen,
        serde_json::json!({"models": [
            {
                "slug": "gpt-a",
                "tool_mode": null,
                "apply_patch_tool_type": null,
                "experimental_supported_tools": [],
                "priority": 1,
            },
            {
                "slug": "gpt-b",
                "tool_mode": null,
                "apply_patch_tool_type": null,
                "experimental_supported_tools": [],
                "priority": 2,
            },
        ]})
    );
    let mode = std::fs::read_to_string(dir.path().join("catalog-mode.txt")).expect("mode");
    assert_eq!(mode.trim(), "-rw-------");
    let control = std::fs::read_to_string(dir.path().join("control-mode.txt")).expect("mode");
    assert_eq!(control.trim(), "drwx------");
    assert!(
        !Path::new(file).exists(),
        "the catalog outlived the run: {file}"
    );
}

/// A model the catalog handed over does not list would run on an entry
/// nobody read back: the run refuses before the prompt and names it.
#[tokio::test]
async fn a_model_the_catalog_does_not_list_refuses_before_the_prompt() {
    let prelude = catalog_minor("false", &ships(), EFFECTIVE_IS_THE_FILE);
    let (dir, bin) = scripted_codex_with(&prelude, CAPTURING_BODY);
    let refusal = run_as(bin, "openai/gpt-unlisted")
        .await
        .expect_err("refused")
        .to_string();
    for term in [
        "codex-cli 0.174",
        "the model `gpt-unlisted` is not in the catalog handed to the seat",
        "no prompt is sent",
    ] {
        assert!(refusal.contains(term), "missing {term:?} in {refusal}");
    }
    assert!(!dir.path().join("prompt-capture.txt").exists());
}

/// A request that names no Codex model leaves the choice to the seat, as
/// on every minor: no `--model` is passed, and the catalog still is.
#[tokio::test]
async fn a_request_with_no_codex_model_still_carries_the_catalog() {
    let prelude = catalog_minor("false", &ships(), EFFECTIVE_IS_THE_FILE);
    let (dir, bin) = scripted_codex_with(&prelude, ANSWERING_BODY);
    let out = run_as(bin, "codex").await.expect("the seat's own choice");
    assert_eq!(out.output, "ok");
    let argv = argv(dir.path());
    assert!(!argv.iter().any(|word| word == "--model"), "{argv:?}");
    assert!(
        argv.iter()
            .any(|word| word.starts_with("model_catalog_json=")),
        "{argv:?}"
    );
}

/// A binary that keeps its own catalog in effect, whatever file it is
/// handed, never receives the prompt.
#[tokio::test]
async fn a_catalog_that_stays_live_refuses_before_the_prompt() {
    let prelude = catalog_minor("false", &ships(), &ships());
    let (dir, bin) = scripted_codex_with(&prelude, CAPTURING_BODY);
    let refusal = run(bin).await.expect_err("refused").to_string();
    assert!(
        refusal.contains("the catalog in effect keeps gpt-a.tool_mode"),
        "{refusal}"
    );
    assert!(refusal.contains("no prompt is sent"), "{refusal}");
    assert!(!dir.path().join("prompt-capture.txt").exists());
}

/// Nor does one whose effective catalog lists a model it was not handed.
#[tokio::test]
async fn a_catalog_with_a_model_that_was_not_handed_over_refuses_before_the_prompt() {
    let merged =
        r#"printf '%s\n' '{"models":[{"slug":"gpt-a"},{"slug":"gpt-b"},{"slug":"gpt-new"}]}'"#;
    let prelude = catalog_minor("false", &ships(), merged);
    let (dir, bin) = scripted_codex_with(&prelude, CAPTURING_BODY);
    let refusal = run(bin).await.expect_err("refused").to_string();
    assert!(
        refusal.contains("it lists gpt-new that was not handed over"),
        "{refusal}"
    );
    assert!(!dir.path().join("prompt-capture.txt").exists());
}

/// A binary that cannot render a catalog, or refuses the file, is not the
/// measured one: the refusal carries its own first words.
#[tokio::test]
async fn a_binary_that_does_not_render_its_catalog_refuses_before_the_prompt() {
    let unknown = "echo \"error: unrecognized subcommand 'models'\" >&2; (exit 2)";
    for (bundled, effective, said) in [
        (
            unknown.to_owned(),
            EFFECTIVE_IS_THE_FILE.to_owned(),
            "`debug models --bundled` was refused by the binary (\"error: unrecognized subcommand 'models'\")",
        ),
        (
            ships(),
            unknown.to_owned(),
            "`debug models` was refused by the binary (\"error: unrecognized subcommand 'models'\")",
        ),
        (
            "printf '%s\\n' 'not a catalog'".to_owned(),
            EFFECTIVE_IS_THE_FILE.to_owned(),
            "the catalog the binary ships cannot be read: it is not JSON",
        ),
    ] {
        let prelude = catalog_minor("false", &bundled, &effective);
        let (dir, bin) = scripted_codex_with(&prelude, CAPTURING_BODY);
        let refusal = run(bin).await.expect_err("refused").to_string();
        assert!(refusal.contains(said), "{said}: {refusal}");
        assert!(refusal.contains("no prompt is sent"), "{refusal}");
        assert!(!dir.path().join("prompt-capture.txt").exists(), "{said}");
    }
}

/// The removed flags are read past; a live feature that is on is not.
#[tokio::test]
async fn a_catalog_minor_with_a_live_feature_on_refuses_before_the_prompt() {
    let prelude = catalog_minor("true", &ships(), EFFECTIVE_IS_THE_FILE);
    let (dir, bin) = scripted_codex_with(&prelude, CAPTURING_BODY);
    let refusal = run(bin).await.expect_err("refused").to_string();
    assert!(refusal.contains("shell_tool=true"), "{refusal}");
    assert!(!refusal.contains("worktrees"), "{refusal}");
    assert!(!dir.path().join("prompt-capture.txt").exists());
}

/// With the catalog no model is in code mode, so the notice that earlier
/// minors print as evidence says here that the catalog did not hold: the
/// answer that comes with it is not kept.
#[tokio::test]
async fn the_code_mode_notice_is_not_an_answer_on_a_catalog_minor() {
    let body = format!(
        "IFS= read -r _prompt\n\
         printf '%s\\n' '{{\"type\":\"turn.started\"}}'\n\
         printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"e\",\"type\":\"error\",\"message\":\"{} Code mode will fail closed.\"}}}}'\n\
         printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m\",\"type\":\"agent_message\",\"text\":\"ok\"}}}}'\n\
         printf '%s\\n' '{{\"type\":\"turn.completed\",\"usage\":{{\"input_tokens\":1,\"output_tokens\":1}}}}'\n",
        tool_free::CODE_MODE_FAIL_CLOSED
    );
    let prelude = catalog_minor("false", &ships(), EFFECTIVE_IS_THE_FILE);
    let (_dir, bin) = scripted_codex_with(&prelude, &body);
    let refusal = run(bin).await.expect_err("refused").to_string();
    assert!(refusal.contains("announced code mode"), "{refusal}");
    assert!(refusal.contains("was not in effect"), "{refusal}");
}

/// A minor measured under the flags alone is handed nothing more, and is
/// asked for no catalog: its one call past the attestation is the turn.
#[tokio::test]
async fn a_flags_minor_is_handed_no_catalog() {
    let body = format!(
        "printf '%s\\n' \"$*\" >> \"$(dirname \"$0\")/calls.txt\"\ncatalog=''\n{ANSWERING_BODY}"
    );
    let (dir, bin) = scripted_codex(&body);
    let out = run(bin).await.expect("0.160 answers as before");
    assert_eq!(out.attested_version, (0, 160));
    let argv = argv(dir.path());
    assert!(
        !argv.iter().any(|word| word.contains("model_catalog_json")),
        "{argv:?}"
    );
    let calls = std::fs::read_to_string(dir.path().join("calls.txt")).expect("calls");
    assert_eq!(calls.lines().count(), 1, "{calls}");
    assert!(calls.starts_with("exec "), "{calls}");
    assert!(!dir.path().join("catalog-seen.json").exists());
}
