// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `output:` named-binding evaluation — jq over a task's raw output.
//!
//! Spec 04 §Output binding · « Output binding uses a jq expression — the
//! SAME jq as the `nika:jq` builtin. » This module runs ONE jq program
//! over a `serde_json::Value` and returns the binding's single value (the
//! 04 §binding rules single-value law). It is the runtime-settle twin of
//! `nika-builtin`'s `nika:jq` (same `jaq` engine · same exactly-one law ·
//! same 16 MiB rendered ceiling) — the runtime owns this seam rather than
//! depending on the L1.5 builtin crate, exactly as it owns the CEL seam
//! (`nika-cel`) for `${{ }}` resolution.
//!
//! Errors map to the spec-plane binding codes (resolvable via
//! `nika_pack::error_codes()`) ·
//! - `NIKA-VAR-002` · zero or MORE than one output (cardinality).
//! - `NIKA-VAR-004` · the jq program errored at runtime (incl. a program
//!   that does not compile · authoring error · single class at v0), or
//!   recursed deeper than the stack one evaluation is given.
//!
//! Every jq evaluation of the engine runs under [`guarded`], this one and the
//! ones other crates own (the `nika:jq` builtin, the compiler's verifier): one
//! stack segment per evaluation, and a typed stop instead of a dead process
//! when a program's recursion spends it. Each installs [`natives`] and holds
//! the JSON it reads and writes to 127 levels, the depth
//! `serde_json` reads: [`check_input`], [`render`] and [`render_error`].

use jaq_core::load::{Arena, Error as LoadError, File, Loader};
use jaq_core::{Compiler, Vars};
use jaq_json::{Val, read};
use nika_cap::JqClock;
use serde_json::Value;

use crate::errors::DataflowError;

mod deletion;
mod depth;
mod guard;
mod isolation;
mod unicode_regex;
mod wire;

pub use depth::{TooNested, check_input, natives, render, render_error};
pub use guard::{Guarded, Segment, Steps, guarded};
pub use isolation::{
    JQ_HELPER_PROTOCOL, JQ_HELPER_READY, JqCancel, JqCancelOnDrop, JqIsolation, answer_isolated,
    is_isolated, isolate, jq_helper_ready, read_jq_frame, serve_jq_requests, write_jq_frame,
};
pub use wire::{answer_binding, eval_run_binding};

/// The spec-plane binding cardinality code (zero / multiple outputs).
const VAR_CARDINALITY: &str = "NIKA-VAR-002";
/// The spec-plane binding runtime-error code (jq program failed).
const VAR_RUNTIME: &str = "NIKA-VAR-004";

/// The rendered-output ceiling for one binding value (16 MiB · the same
/// bound the `nika:jq` builtin applies · a model-controlled `output:` jq
/// must not balloon the settle pass). Of jaq's INTERNAL evaluation cost,
/// the stack its terms recurse on is checked by [`guarded`]. A program can
/// still end the process by building a structure nested deeper than the stack
/// can release; evaluation time and memory are not bounded here either. A run's
/// bindings are evaluated in a helper process, which contains the first and is
/// closed at the time [`JqCancel::within`] gives them.
const MAX_BINDING_OUTPUT_BYTES: usize = 16 * 1024 * 1024;

fn exceeds_binding_output_limit(len: usize) -> bool {
    len > MAX_BINDING_OUTPUT_BYTES
}

/// Evaluate one `output:` binding — run `program` over `input` (the
/// task's raw output) and return the binding's SINGLE value.
///
/// `name` is the binding name (for the error message only).
/// `clock` is a pure run-start value captured by the effect-owning runtime.
///
/// # Errors
///
/// [`DataflowError::OutputBinding`] · `NIKA-VAR-004` when the program does
/// not compile, errors at runtime or recurses deeper than the stack one
/// evaluation is given, or when its input, its output or the value its error
/// carries nests deeper than 127 levels · `NIKA-VAR-002` when
/// it emits zero or more than one value (the single-value law · spec 04
/// §binding rules).
pub fn eval_binding(
    name: &str,
    program: &str,
    input: &Value,
    clock: JqClock,
) -> Result<Value, DataflowError> {
    // jaq recurses once per nesting level with no limit of its own: bound the program first.
    nika_cap::jq_program_bound(program)
        .map_err(|bound| runtime_err(name, &format!("jq program refused — {bound}")))?;
    // It evaluates by recursion too: compile, run and render on a guarded stack of their own.
    guarded(|segment| eval_on(segment, name, program, input, clock)).unwrap_or_else(|bound| {
        Err(runtime_err(
            name,
            &format!("jq evaluation stopped — {bound}"),
        ))
    })
}

/// Compile `program`, run it over `input` and render its single value, on `segment`: every
/// value, iterator and table jaq builds here is dropped before this returns.
fn eval_on(
    segment: &Segment,
    name: &str,
    program: &str,
    input: &Value,
    clock: JqClock,
) -> Result<Value, DataflowError> {
    let bytes = serde_json::to_vec(input).map_err(|e| runtime_err(name, &e.to_string()))?;
    check_input(&bytes).map_err(|bound| runtime_err(name, &bound.to_string()))?;
    let val = read::parse_single(&bytes)
        .map_err(|e| runtime_err(name, &format!("input not JSON: {e:?}")))?;

    // The runtime builtin's own std shadows (the global `scan`, one finite number
    // from `tonumber`): one text in nika-cap, so a binding reads what `nika:jq` reads.
    let shadows = jaq_core::load::parse(nika_cap::JQ_STD_SHADOWS, |parser| parser.defs())
        .ok_or_else(|| runtime_err(name, "internal: the jq std shadows do not parse"))?;
    let defs = jaq_core::defs()
        .chain(
            jaq_std::defs().filter(|definition| nika_cap::install_jq_definition(definition.name)),
        )
        .chain(jaq_json::defs())
        .chain(shadows)
        .chain(clock_defs(name)?);
    // The typed nika-cap policy removes every host-reaching native. Clock
    // spellings return through pure definitions over the caller's value.
    let funs = natives();
    let arena = Arena::default();
    let modules = Loader::new(defs)
        .load(
            &arena,
            File {
                code: program,
                path: (),
            },
        )
        .map_err(|errs| runtime_err(name, &format!("jq program error: {}", render_load(&errs))))?;
    let filter = Compiler::default()
        .with_funs(funs)
        .with_global_vars([nika_cap::JQ_RUN_START_VAR])
        .compile(modules)
        .map_err(|errs| runtime_err(name, &render_compile(&errs)))?;

    let ctx = segment.ctx(&filter.lut, Vars::new([Val::from(clock.unix_seconds())]));
    let mut single: Option<Value> = None;
    for result in filter.id.run((ctx, val)) {
        let value = unwrap_without_exit(name, result)?;
        // The cardinality law fires BEFORE serializing a second value — a
        // long stream never pays per-element render cost past the law.
        if single.is_some() {
            return Err(cardinality_err(
                name,
                "emitted MORE than one value — wrap it in `[ … ]` to collect a stream into an array",
            ));
        }
        let text = render(&value).map_err(|bound| runtime_err(name, &bound.to_string()))?;
        if exceeds_binding_output_limit(text.len()) {
            return Err(runtime_err(
                name,
                &format!(
                    "output is {} bytes — the per-binding ceiling is {MAX_BINDING_OUTPUT_BYTES} (narrow the expression)",
                    text.len()
                ),
            ));
        }
        single = Some(
            serde_json::from_str(&text)
                .map_err(|e| runtime_err(name, &format!("output not JSON: {e}")))?,
        );
    }
    single.ok_or_else(|| {
        cardinality_err(
            name,
            "emitted NO value — a binding needs exactly one (use `// default` or `first(…)`)",
        )
    })
}

fn clock_defs(name: &str) -> Result<Vec<jaq_core::load::parse::Def<&'static str>>, DataflowError> {
    jaq_core::load::parse(nika_cap::JQ_CLOCK_DEFS, |parser| parser.defs()).ok_or_else(|| {
        runtime_err(
            name,
            "internal: the canonical jq clock definitions failed to parse",
        )
    })
}

/// Convert jaq's value-or-exception without calling `jaq_core::unwrap_valr`.
///
/// The upstream helper implements jq's CLI semantics by calling
/// `std::process::exit` for `halt`. A library evaluator must turn every such
/// exception into its typed error channel even if a future dependency change
/// accidentally makes a halt primitive reachable again.
fn unwrap_without_exit(name: &str, result: jaq_core::ValX<'_, Val>) -> Result<Val, DataflowError> {
    match result {
        Ok(value) => Ok(value),
        Err(exception) => match exception.get_err() {
            Ok(error) => {
                // jq quotes the value it failed on whole: the same bound `nika:jq` keeps.
                let message = match render_error(&error) {
                    Ok(message) => message,
                    Err(bound) => bound.to_string(),
                };
                let message = nika_cap::jq_error_within_bound(&message);
                Err(runtime_err(name, &format!("jq runtime error: {message}")))
            }
            Err(exception) => match exception.get_halt() {
                Ok(exit_code) => Err(runtime_err(
                    name,
                    &format!("jq process control is withheld (halt code {exit_code})"),
                )),
                Err(exception) => {
                    let shape = format!("{exception:?}");
                    let shape = nika_cap::jq_error_within_bound(&shape);
                    Err(runtime_err(
                        name,
                        &format!("jq internal control-flow exception: {shape}"),
                    ))
                }
            },
        },
    }
}

/// What jaq expected where it stopped reading the program, and the text there (at most 24
/// characters): never the program itself, which jaq's error carries whole.
fn render_load(errs: &[(File<&str, ()>, LoadError<&str>)]) -> String {
    let Some((_, first)) = errs.first() else {
        return "does not parse".to_owned();
    };
    let near = |expected: &str, at: &str| {
        let at = at.trim();
        if at.is_empty() {
            format!("expected {expected} (unexpected end of input)")
        } else {
            let snippet: String = at.chars().take(24).collect();
            format!("expected {expected} near `{snippet}`")
        }
    };
    match first {
        LoadError::Io(v) => v
            .first()
            .map_or_else(|| "io error".to_owned(), |(_, m)| format!("io: {m}")),
        LoadError::Lex(v) => v.first().map_or_else(
            || "lexing error".to_owned(),
            |(exp, at)| near(exp.as_str(), at),
        ),
        LoadError::Parse(v) => v.first().map_or_else(
            || "parse error".to_owned(),
            |(exp, at)| near(exp.as_str(), at),
        ),
    }
}

/// Render a jaq COMPILE error set (undefined filters/variables) as ONE clean
/// line — and, when the undefined name is one this engine WITHHELDS, say so
/// and name the class it would have read (D-2026-08-11-N26) instead of letting
/// the author read « undefined filter » about a filter jq really does define.
///
/// The same three-line shape is mirrored at the other two jq seams; the shared
/// half (the list, the sentence) lives in `nika_cap::expr`.
#[allow(clippy::type_complexity)] // the shape is jaq's `compile::Errors`, not ours
fn render_compile<U>(errs: &[(File<&str, ()>, Vec<(&str, U)>)]) -> String {
    errs.first().and_then(|(_, v)| v.first()).map_or_else(
        || "jq compile error".to_owned(),
        |(name, _)| {
            withheld_reason(name)
                .unwrap_or_else(|| format!("undefined filter or variable `{name}`"))
        },
    )
}

fn withheld_reason(name: &str) -> Option<String> {
    nika_cap::withheld_jq_policy_reason(name)
}

/// A `NIKA-VAR-004` binding runtime error (named for the failing binding).
fn runtime_err(name: &str, detail: &str) -> DataflowError {
    DataflowError::OutputBinding {
        code: VAR_RUNTIME,
        message: format!("output binding `{name}` · {detail}"),
    }
}

/// A `NIKA-VAR-002` binding cardinality error (named for the binding).
fn cardinality_err(name: &str, detail: &str) -> DataflowError {
    DataflowError::OutputBinding {
        code: VAR_CARDINALITY,
        message: format!("output binding `{name}` · {detail}"),
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;
    use nika_types::timestamp::Timestamp;

    fn eval(name: &str, program: &str, input: &Value) -> Result<Value, DataflowError> {
        eval_binding(
            name,
            program,
            input,
            JqClock::at(Timestamp::from_unix_ns(1_700_000_000_125_000_000)),
        )
    }

    #[test]
    fn binding_output_ceiling_is_exactly_sixteen_mib_and_inclusive() {
        assert_eq!(MAX_BINDING_OUTPUT_BYTES, 16_777_216);
        assert!(!exceeds_binding_output_limit(16_777_215));
        assert!(!exceeds_binding_output_limit(16_777_216));
        assert!(exceeds_binding_output_limit(16_777_217));

        let oversized = Value::String("x".repeat(MAX_BINDING_OUTPUT_BYTES));
        let err = eval("oversized", ".", &oversized)
            .expect_err("the public evaluator must enforce the rendered ceiling");
        assert!(matches!(
            &err,
            DataflowError::OutputBinding { code, message }
                if *code == "NIKA-VAR-004"
                    && message.contains("16777218 bytes")
                    && message.contains("ceiling is 16777216")
        ));
    }

    /// A program jaq does not parse is told what jaq expected where it stopped; the program itself
    /// is never echoed back, however long it is.
    #[test]
    fn a_program_that_does_not_parse_is_told_where_it_stops_and_never_echoed() {
        let long = format!(".{} | .a +", "marker".repeat(500));
        let err = eval("broken", &long, &serde_json::json!({})).expect_err("does not parse");
        let DataflowError::OutputBinding { code, message } = &err else {
            panic!("a binding error: {err:?}");
        };
        assert_eq!(*code, "NIKA-VAR-004");
        assert!(
            message.starts_with("output binding `broken` · jq program error: expected ")
                && !message.contains("markermarker")
                && !message.contains("File"),
            "{message:.300}"
        );
        let near = eval("near", ".a | | .b", &serde_json::json!({})).expect_err("a missing term");
        assert!(
            near.to_string()
                .ends_with("jq program error: expected term near `|`"),
            "{near}"
        );
    }

    #[test]
    fn extracts_a_single_path_value() {
        let input = serde_json::json!({ "count": 7, "users": [{ "email": "a@x" }] });
        assert_eq!(
            eval("c", ".count", &input).expect("path"),
            serde_json::json!(7)
        );
        assert_eq!(
            eval("first", ".users[0]", &input).expect("index"),
            serde_json::json!({ "email": "a@x" })
        );
    }

    #[test]
    fn collects_a_stream_into_an_array() {
        // The spec idiom: `[ … ]` collects a stream into ONE value.
        let input = serde_json::json!({ "users": [{ "email": "a" }, { "email": "b" }] });
        assert_eq!(
            eval("emails", "[.users[].email]", &input).expect("collect"),
            serde_json::json!(["a", "b"])
        );
    }

    #[test]
    fn a_pipeline_reshapes() {
        let input = serde_json::json!({ "items": [{ "price": 2 }, { "price": 3 }] });
        assert_eq!(
            eval("total", ".items | map(.price) | add", &input).expect("pipeline"),
            serde_json::json!(5)
        );
    }

    #[test]
    fn zero_output_is_var_002() {
        let input = serde_json::json!({ "a": 1 });
        let err = eval("nothing", "empty", &input).expect_err("zero");
        assert!(matches!(
            &err,
            DataflowError::OutputBinding { code, .. } if *code == "NIKA-VAR-002"
        ));
        assert_eq!(err.spec_code(), "NIKA-VAR-002");
    }

    #[test]
    fn multiple_outputs_is_var_002() {
        // A trailing iterator with no collecting wrapper emits a stream.
        let input = serde_json::json!({ "users": [1, 2, 3] });
        let err = eval("each", ".users[]", &input).expect_err("multi");
        assert!(matches!(
            &err,
            DataflowError::OutputBinding { code, message } if *code == "NIKA-VAR-002" && message.contains("each")
        ));
    }

    #[test]
    fn jq_runtime_error_is_var_004() {
        // Indexing a number is a jq runtime error (not a cardinality one).
        let input = serde_json::json!({ "n": 5 });
        let err = eval("bad", ".n.deep", &input).expect_err("runtime");
        assert!(matches!(
            &err,
            DataflowError::OutputBinding { code, .. } if *code == "NIKA-VAR-004"
        ));
    }

    #[test]
    fn a_binding_cannot_read_the_ambient_environment() {
        // D-2026-08-11-N26 · an expression sees only its INPUT. `env` is not
        // in the function set this seam compiles with, so the program never
        // becomes runnable — the refusal is the compiler's, not a scan's.
        let input = serde_json::json!({});
        let err = eval("leak", "env.PATH", &input).expect_err("withheld");
        assert_eq!(err.spec_code(), "NIKA-VAR-004");
        let msg = err.to_string();
        assert!(
            msg.contains("ambient process environment"),
            "the refusal must NAME the class it withheld · got: {msg}"
        );
        // Bare `env` (the whole map) is the same refusal.
        let bare = eval("leak", "env", &input).expect_err("withheld");
        assert!(bare.to_string().contains("ambient process environment"));
    }

    #[test]
    fn clock_forms_are_rebound_and_other_host_effects_are_withheld() {
        let input = serde_json::json!({});
        assert_eq!(
            eval("clock", "now", &input).expect("rebound"),
            serde_json::json!(1_700_000_000.125)
        );
        assert_eq!(
            eval("timezone", "0 | localtime | .[0]", &input).expect("UTC"),
            serde_json::json!(1970)
        );
        assert_eq!(
            eval("timezone-format", "0 | strflocaltime(\"%Z\")", &input).expect("UTC"),
            serde_json::json!("UTC")
        );
        for (name, program) in [
            ("debug", "debug"),
            ("stderr", "stderr"),
            ("halt-zero", "halt"),
            ("halt-code", "halt(7)"),
            ("halt-error", "halt_error"),
            ("halt-error-code", "halt_error(9)"),
        ] {
            let err = eval(name, program, &input).expect_err("host effect withheld");
            assert_eq!(err.spec_code(), "NIKA-VAR-004", "{program}");
            assert!(err.to_string().contains("withheld"), "{program}: {err}");
        }
    }

    #[test]
    fn a_halt_exception_becomes_a_typed_error_instead_of_exiting() {
        let result: jaq_core::ValX<'_, Val> = Err(jaq_core::Exn::halt(7));
        let err = unwrap_without_exit("stop", result).expect_err("halt is an error");
        assert_eq!(err.spec_code(), "NIKA-VAR-004");
        assert!(err.to_string().contains("halt code 7"), "{err}");
    }

    #[test]
    fn the_pure_date_family_still_works() {
        // The subtraction is SCOPED: a function of its own argument stays.
        let input = serde_json::json!({ "t": 0 });
        assert_eq!(
            eval("y", ".t | gmtime | .[0]", &input).expect("gmtime is pure"),
            serde_json::json!(1970)
        );
        assert_eq!(
            eval("y", ".t | strftime(\"%Y\")", &input).expect("strftime is pure"),
            serde_json::json!("1970")
        );
    }

    #[test]
    fn an_undefined_name_keeps_jaqs_own_wording() {
        // A typo is NOT dressed up as a boundary refusal.
        let input = serde_json::json!({});
        let err = eval("typo", "envv", &input).expect_err("undefined");
        let msg = err.to_string();
        assert!(msg.contains("undefined filter or variable"), "{msg}");
        assert!(!msg.contains("withheld"), "{msg}");
    }

    /// The program is bounded before jaq lexes it, as `nika:jq` bounds its own: a long, deep
    /// or malformed binding is a `NIKA-VAR-004` refusal that says what to do.
    /// The malformed ones cut an interpolation with a byte jaq's lexer refuses, before nesting
    /// that lexer would recurse on; the deep ones nest through a comma a `label` or `def` body
    /// reads on, or through levels of left-nested chains.
    #[test]
    fn a_binding_past_the_jq_bound_is_refused_before_it_is_parsed() {
        let input = serde_json::json!([1]);
        let parens = "(".repeat(60_000);
        let commas = "1,".repeat(30_000) + "1";
        let mut nest = String::from("1");
        for level in (0..60).rev() {
            nest = format!(
                "({nest}{})",
                ",1".repeat(250_usize.saturating_sub(2 * level))
            );
        }
        let deep = "nesting depth exceeds 256 levels";
        for (program, says) in [
            ("-".repeat(100_000) + "1", "over the 65536-byte bound"),
            ("try ".repeat(1_000) + "1", deep),
            (format!("\"\\(]\"{parens}"), "cannot be read at byte 3"),
            (format!("\"\\(^\"{parens}"), "cannot be read at byte 3"),
            (format!("\"\\(if)\"{parens}"), deep),
            (format!("{{a: label $x | {commas}}}"), deep),
            (format!("{{a: def f: {commas}; f}}"), deep),
            (nest, deep),
        ] {
            let err = eval("deep", &program, &input).expect_err("bounded");
            let DataflowError::OutputBinding { code, message } = &err else {
                panic!("{err:?}");
            };
            assert_eq!(*code, "NIKA-VAR-004");
            assert!(
                message.contains("jq program refused — ") && message.contains(says),
                "{says} · {message}"
            );
            if says.starts_with("over the") {
                assert!(
                    message.contains(
                        "move the literal list into `const:` or an input, or split the \
                         expression across tasks"
                    ),
                    "{message}"
                );
            } else if !says.starts_with("cannot be read") {
                assert!(
                    message.contains("group a long section in parentheses"),
                    "{message}"
                );
            }
        }
    }

    #[test]
    fn uncompilable_program_is_var_004() {
        let input = serde_json::json!({});
        let err = eval("nope", "this is not jq", &input).expect_err("compile");
        assert!(matches!(
            &err,
            DataflowError::OutputBinding { code, .. } if *code == "NIKA-VAR-004"
        ));
    }
}

#[cfg(test)]
mod child;
#[cfg(test)]
mod tests_cost;
#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic)]
mod tests_depth;
#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic)]
mod tests_error;
#[cfg(test)]
mod tests_number;
#[cfg(test)]
mod tests_stack;
