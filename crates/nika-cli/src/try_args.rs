// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The `try` clap surface + its two halves — split from `main.rs`
//! under the 1500-line file law (the `init_args` · `registry_args`
//! precedent). The showroom rendering itself lives in
//! `verbs::examples`; the rehearsal is `verbs::run::example`.

use std::path::PathBuf;

use clap::Args;

use crate::{Theme, VerbOutput, verbs};

/// The `try` clap surface — the showroom door and its rehearsal seat.
#[allow(clippy::struct_excessive_bools)] // independent command-line flags
#[derive(Args)]
pub(crate) struct TryArgs {
    /// Example slug (bare `nika try` shows the storefront).
    pub(crate) slug: Option<String>,
    /// The whole shelf — the numbered path plus every job (bare
    /// `nika try` shows the pack first-run shelf).
    #[arg(long)]
    all: bool,
    /// Print the example's file, its child workflows after it, and run
    /// nothing.
    #[arg(long, requires = "slug")]
    source: bool,
    /// Run on a REAL seat instead of the default mock rehearsal
    /// (`<provider>/<name>` — the example's own `model:` via `self`).
    #[arg(long, value_name = "PROVIDER/NAME")]
    model: Option<String>,
    /// Pin the ACCESS path for the rehearsal (a class — `local` · `api`
    /// · `harness` · `oauth` · `mock` — or an access id `nika doctor`
    /// lists). Unsatisfied refuses with a witness, never substitutes.
    #[arg(long, value_name = "PATH")]
    access: Option<String>,
    /// Set a workflow `inputs:` value (repeatable).
    #[arg(long, value_name = "KEY=VALUE")]
    var: Vec<String>,
    /// Verdict line only (suppress the storyboard).
    #[arg(long)]
    quiet: bool,
    /// One final storyboard frame (no live repaints) — pipes/CI get
    /// this automatically.
    #[arg(long)]
    no_progress: bool,
    /// Refuse to start if the static cost floor exceeds this (USD);
    /// metered spend aborts past it mid-run. Same guard, same parser
    /// as `nika run`.
    #[arg(long, value_name = "USD", value_parser = crate::parse_budget_usd)]
    max_cost_usd: Option<f64>,
    /// Resume from a prior run's NDJSON trace — same flag, same parser
    /// as `nika run --resume`. Relative paths pin to the operator cwd
    /// (the rehearsal then enters a temp room).
    #[arg(long, value_name = "TRACE")]
    pub(crate) resume: Option<PathBuf>,
    /// Answer a `nika:prompt` gate (repeatable · same parser as
    /// `nika run --answer`). Without `--resume` the answer is
    /// PRE-SEEDED on the fresh rehearsal (the CI one-pass gate).
    #[arg(long = "answer", value_name = "TASK=VALUE")]
    pub(crate) answer: Vec<String>,
}

/// The half that runs nothing — the shelf when no slug was named, the text
/// of the example under `--source` (the composition root emits it); `None`
/// when the caller must rehearse.
pub(crate) fn listing(args: &TryArgs, plain_theme: Theme) -> Option<VerbOutput> {
    match args.slug.as_deref() {
        None => Some(verbs::examples::shelf_or_front(args.all, plain_theme)),
        Some(slug) if args.source => Some(verbs::examples::source(slug)),
        Some(_) => None,
    }
}

/// The rehearsal half — the named example runs on its seat (the mock
/// model by default, whose steps keep their real effects · `--model
/// self` keeps the file's own).
pub(crate) fn rehearse(args: &TryArgs, plain_theme: Theme) -> u8 {
    let Some(slug) = args.slug.as_deref() else {
        return verbs::exit::OK;
    };
    verbs::run::example(
        slug,
        args.model.as_deref(),
        args.access.as_deref(),
        &args.var,
        (args.quiet, args.no_progress),
        args.max_cost_usd,
        (&args.answer, args.resume.as_deref()),
        plain_theme,
    )
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use clap::Parser as _;

    use super::listing;
    use crate::{Cli, Command, Theme};

    /// `--source` prints the example and rehearses nothing; a slug alone
    /// rehearses; `--source` without a slug is refused before anything runs.
    #[test]
    fn source_prints_the_example_and_rehearses_nothing() {
        let plain = Theme::new(false, false, false);
        let parsed = |words: &[&str]| match Cli::try_parse_from(words) {
            Ok(Cli {
                command: Some(Command::Try(args)),
                ..
            }) => Some(args),
            _ => None,
        };
        let source = parsed(&["nika", "try", "01-hello", "--source"]).expect("parses");
        let printed = listing(&source, plain).expect("printed, not rehearsed");
        assert_eq!(Some(printed.text.as_str()), nika_pack::example("01-hello"));
        let slug = parsed(&["nika", "try", "01-hello"]).expect("parses");
        assert!(listing(&slug, plain).is_none(), "a slug alone rehearses");
        assert!(parsed(&["nika", "try", "--source"]).is_none());
    }
}
