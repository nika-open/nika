// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `nika-cel` — the `cel-subset/0.1` expression engine (L0).
//!
//! The ONE CEL parser + computer the whole engine shares — the spec's
//! "zero parser drift between engines" goal made structural. The
//! checker (nika-schema · static shape) and the runtime (nika-runtime ·
//! the `expr` seam) both consume it; neither re-implements the grammar.
//! Spec: `docs/crate-specs/nika-cel.md`.
//!
//! # Safety
//!
//! This crate computes the `cel-subset/0.1` grammar — **non-Turing-
//! complete, side-effect-free, bounded** (the CEL design · used by
//! Kubernetes/Envoy/gRPC). It is NOT a general code interpreter: no
//! I/O, no loops, no recursion, no host calls; the callable set is
//! closed (spec §3). "Compute" means "compute one bounded expression's
//! value", never "run arbitrary code".
//!
//! ```
//! use nika_cel::{parse, compute_bool, Resolver};
//! use serde_json::{json, Value};
//!
//! struct Vars;
//! impl Resolver for Vars {
//!     fn resolve_root(&self, name: &str) -> Option<Value> {
//!         (name == "vars").then(|| json!({ "publish": "yes" }))
//!     }
//! }
//!
//! let expr = parse("vars.publish == 'yes'").expect("parses");
//! assert!(compute_bool(&expr, &Vars).expect("computes"));
//! ```

#![forbid(unsafe_code)]

mod ast;
mod compute;
mod error;
mod lexer;
mod parser;

pub use ast::Expr;
pub use compute::{Resolver, compute, compute_bool};
pub use error::{CelError, CelErrorKind};
pub use parser::parse;

/// The grammar version this crate implements (spec 03-dag).
pub const GRAMMAR_VERSION: &str = "cel-subset/0.1";

/// `parse` returns on every input (spec §5.5 and the safety note above): a scan that stops
/// advancing would hold its caller forever. libtest cannot stop a hung test, so this one parses
/// a corpus on its own thread under a deadline and ends the test process when the deadline
/// passes: a hang fails here instead of holding the harness until something outside kills it.
/// The deadline is 1 s, about 800 times the slowest whole corpus measured in a debug build
/// (1.2 ms with its thread): a lexer that stops advancing keeps pushing tokens, and a shorter
/// deadline ends it with less memory taken.
/// Each source reaches one cursor advance at an offset where a step that stops or goes back
/// would repeat, and runs alone, so a panic on one never hides a hang on the next. Its name sorts
/// it before every other test, since libtest starts tests in name order and hung siblings would
/// hold the other slots.
#[cfg(test)]
#[test]
#[allow(clippy::expect_used, clippy::panic)]
fn all_lexical_forms_parse_in_bounded_time() {
    use std::io::Write;
    use std::sync::mpsc::{RecvTimeoutError, channel};
    use std::time::Duration;
    let corpus = [
        ("vars.a == 'x'", Ok(())),
        ("== 1", Err("expected an expression")),
        ("a && b || c", Ok(())),
        ("a || !b", Ok(())),
        ("c != d", Ok(())),
        ("!(a)", Ok(())),
        ("a < b ? [1, 2.5] : c[0] >= d", Ok(())),
        (r"x.startsWith('ab\ncd')", Ok(())),
        ("'é'", Ok(())),
        ("_x", Ok(())),
        ("a @ b", Err("unexpected character `@`")),
    ];
    let sources: Vec<&'static str> = corpus.iter().map(|(source, _)| *source).collect();
    let (done, finished) = channel();
    std::thread::Builder::new()
        .name("cel-totality".to_owned())
        .spawn(move || {
            let outcomes: Vec<Result<(), String>> = sources
                .iter()
                .map(|source| {
                    std::panic::catch_unwind(|| parse(source))
                        .map_err(|_| "panicked".to_owned())
                        .and_then(|parsed| parsed.map(drop).map_err(|e| e.message().to_owned()))
                })
                .collect();
            let _ = done.send(outcomes);
        })
        .expect("the corpus thread starts");
    match finished.recv_timeout(Duration::from_secs(1)) {
        Ok(outcomes) => {
            let want: Vec<Result<(), String>> = corpus
                .iter()
                .map(|(_, want)| want.map_err(str::to_owned))
                .collect();
            assert_eq!(outcomes, want);
        }
        Err(RecvTimeoutError::Disconnected) => panic!("the corpus thread ended without a result"),
        Err(RecvTimeoutError::Timeout) => {
            // libtest captures `eprintln!` and `exit` drops what it captured, so the line goes
            // to the stderr handle itself, which no capture holds.
            let _ = writeln!(
                std::io::stderr(),
                "parse did not return within 1 s: a scan stopped advancing"
            );
            std::process::exit(101);
        }
    }
}
