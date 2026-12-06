// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The refusals that quote what `codex` printed, against a scripted binary
//! that prints a key and a path: the error of a failed turn, a feature
//! listing the profile was refused by, a version line that does not name
//! the product, and one that names no version at all.

// The scripted seats are shell scripts: unix only, declared under plain
// `cfg(test)` so the production-file filter reads this module as a test.
#![cfg(unix)]

use std::path::{Path, PathBuf};

use super::tests::{scripted_codex, scripted_codex_with};
use super::*;

/// A body that would keep the prompt if one ever reached it.
const CAPTURING_BODY: &str = "cat > \"$(dirname \"$0\")/prompt-capture.txt\"\nexit 0";

async fn run(bin: PathBuf) -> Result<HarnessInferOutcome, InferGradeError> {
    meet_with_adapter(
        "codex",
        StructuredOutputGrade::Text,
        Adapter::Codex(CodexExec::with_command(bin)),
    )
    .expect("meet")
    .run(HarnessInferRequest::new("hi", "openai/gpt-a"))
    .await
}

/// The error of a failed turn is quoted on one line, its key masked and
/// its path dropped.
#[tokio::test]
async fn a_failed_turn_quotes_its_error_without_a_key_or_a_path() {
    let body = "IFS= read -r _p\n\
                printf '%s\\n' 'error: invalid key sk-proj-abcdefghijklmnopqrstuvwxyz0123' \
                '  read from /Users/someone/.codex/auth.json' >&2\n\
                exit 2";
    let (_dir, bin) = scripted_codex(body);
    let refusal = run(bin).await.expect_err("exit 2 refuses");
    assert_eq!(
        refusal.witness(),
        "codex exec exited exit status: 2 · error: invalid key … read from"
    );
}

/// A feature listing the profile was refused by is quoted with its token
/// masked, and no prompt reaches the seat.
#[tokio::test]
async fn a_refused_feature_listing_is_quoted_without_a_token() {
    let prelude = "if [ \"${1:-}\" = --version ]; then printf '%s\\n' 'codex-cli 0.160.1'; exit 0; fi\n\
                   case \" $* \" in *' features list '*) \
                   printf '%s\\n' 'error: bad token ghp_abcdefghijklmnopqrstuvwxyz0123456789' >&2; \
                   exit 2;; esac";
    let (dir, bin) = scripted_codex_with(prelude, CAPTURING_BODY);
    let refusal = run(bin.clone()).await.expect_err("refused");
    assert_eq!(
        refusal.witness(),
        format!(
            "spawn-time attestation of `{}`: the empty-tools profile was refused by \
             `features list` (\"error: bad token …\"); no prompt is sent",
            bin.display()
        )
    );
    assert!(!dir.path().join("prompt-capture.txt").exists());
}

/// A version line that does not name the product is quoted with its key
/// masked.
#[test]
fn a_version_line_without_the_product_is_quoted_without_a_key() {
    let refusal = judge_identity(
        Path::new("codex"),
        "codex 0.160.1 (key abcdefghijklmnopqrstuvwxyz0123)\n",
    )
    .expect_err("no product name");
    assert_eq!(
        refusal.witness(),
        format!(
            "spawn-time attestation of `codex`: `--version` answered 0.160 without naming \
             `{CODEX_PRODUCT}` (\"codex 0.160.1 (key …)\") — this binary is not the seat it \
             claims to be"
        )
    );
}

/// The shared version judge of every adapter quotes a line that printed no
/// version the same way.
#[test]
fn a_version_probe_that_printed_no_version_is_quoted_without_a_key() {
    let refusal = judge_identity(
        Path::new("codex"),
        "token=abcdefghijklmnopqrstuvwxyz0123 is all\n",
    )
    .expect_err("no version");
    assert_eq!(
        refusal.witness(),
        "spawn-time attestation of `codex`: harness unavailable: adapter `codex`: `--version` \
         printed no version (\"… is all\") — this binary is not the adapter it claims to be"
    );
}
