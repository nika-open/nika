// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The three refusals that quote what `codex` printed, against a scripted
//! binary that prints a key and a path: the error of a failed turn, a
//! feature listing the profile was refused by, and a version line that
//! does not name the product.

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
    let refusal = run(bin).await.expect_err("exit 2 refuses").to_string();
    assert!(
        refusal.contains("codex exec exited exit status: 2 · error: invalid key … read from"),
        "{refusal}"
    );
    assert!(!refusal.contains("sk-proj"), "{refusal}");
    assert!(!refusal.contains("/Users"), "{refusal}");
    assert!(!refusal.contains('\n'), "{refusal}");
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
    let refusal = run(bin).await.expect_err("refused").to_string();
    assert!(
        refusal.contains("refused by `features list` (\"error: bad token …\")"),
        "{refusal}"
    );
    assert!(!refusal.contains("ghp_"), "{refusal}");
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
    .expect_err("no product name")
    .to_string();
    assert!(refusal.contains("(\"codex 0.160.1 (key …)\")"), "{refusal}");
    assert!(!refusal.contains("abcdefghijklmnopqrstuvwxyz"), "{refusal}");
}
