// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! The verifier's one jq language: the runtime mirror of `nika:jq` (jaq core, the
//! capability-filtered std, jaq-json, the runtime's std shadows `nika_cap::JQ_STD_SHADOWS`, the
//! fixed run-start clock and the input-bound variables), assembled once. [`run`] judges a seat's
//! program; [`run_with`] runs the same language with natives only a private probe copy may call.
//! Both evaluate on the guarded stack every jq evaluation of the engine runs on
//! (`nika_dataflow::jq::guarded`): a seat's program whose terms recurse past it is a refusal the
//! seat repairs from, where it used to end the process that asked.

use super::Refusal;
use jaq_core::load::{Arena, Error as LoadError, File, Loader};
use jaq_core::{Compiler, Vars};
use jaq_json::{Val, read};
use nika_dataflow::jq::{Guarded, Segment, check_input, guarded, natives, render, render_error};
use serde_json::Value;

/// The engine's data: JSON values, and a lookup table whose every read checks the stack left.
pub(super) type Data = Guarded;

/// The most output bytes a verification run may produce (the runtime's own ceiling is
/// larger; an example is small by construction).
const MAX_OUTPUT_BYTES: usize = 65_536;

/// Run `program` over `input` exactly as the runtime builtin would, with the run-start
/// clock bound to a fixed instant: the one value it emits, or the reason it cannot.
pub(super) fn run(program: &str, input: &Value) -> Result<Value, Refusal> {
    run_with(program, input, [])
}

/// The same language with `extra` natives chained after the capability filter: only a
/// private probe copy calls them, and a program naming one does not compile in [`run`].
pub(super) fn run_with(
    program: &str,
    input: &Value,
    extra: impl IntoIterator<Item = jaq_core::native::Fun<Data>>,
) -> Result<Value, Refusal> {
    // A seat writes this program: bounded before jaq lexes it, as the runtime builtin bounds it.
    // A program jaq's lexer refuses is still one that does not parse.
    nika_cap::jq_program_bound(program).map_err(|bound| {
        Refusal(if matches!(bound, nika_cap::JqBound::Malformed { .. }) {
            format!("the program does not parse: {bound}")
        } else {
            format!("jq program refused — {bound}")
        })
    })?;
    // It evaluates by recursion too: compile, run and render on a guarded stack of their own.
    guarded(|segment| run_on(segment, program, input, extra)).unwrap_or_else(|bound| {
        Err(Refusal(format!(
            "the program fails on the example: jq evaluation stopped — {bound}"
        )))
    })
}

/// Compile `program` with `extra` natives, run it over `input` and render its single value, on
/// `segment`: every value, iterator and table jaq builds here is dropped before this returns.
fn run_on(
    segment: &Segment,
    program: &str,
    input: &Value,
    extra: impl IntoIterator<Item = jaq_core::native::Fun<Data>>,
) -> Result<Value, Refusal> {
    let val = to_val(input)?;
    let (names, vals) = variables(input)?;
    let corrections = jaq_core::load::parse(nika_cap::JQ_STD_SHADOWS, |p| p.defs())
        .ok_or_else(|| Refusal("internal: the jq std corrections do not parse".to_owned()))?;
    let clock = jaq_core::load::parse(nika_cap::JQ_CLOCK_DEFS, |p| p.defs())
        .ok_or_else(|| Refusal("internal: the jq clock definitions do not parse".to_owned()))?;
    let defs = jaq_core::defs()
        .chain(jaq_std::defs().filter(|d| nika_cap::install_jq_definition(d.name)))
        .chain(jaq_json::defs())
        .chain(corrections)
        .chain(clock);
    let funs = natives().chain(extra);
    let arena = Arena::default();
    let modules = Loader::new(defs)
        .load(
            &arena,
            File {
                code: program,
                path: (),
            },
        )
        .map_err(|errs| {
            Refusal(format!(
                "the program does not parse: {}",
                render_load(&errs)
            ))
        })?;
    let filter = Compiler::default()
        .with_funs(funs)
        .with_global_vars(
            std::iter::once(nika_cap::JQ_RUN_START_VAR).chain(names.iter().map(String::as_str)),
        )
        .compile(modules)
        .map_err(|errs| {
            Refusal(format!(
                "the program does not compile: {}",
                render_compile(&errs)
            ))
        })?;
    let ctx = segment.ctx(
        &filter.lut,
        Vars::new(std::iter::once(Val::from(1_700_000_000_isize)).chain(vals)),
    );
    let mut single: Option<Value> = None;
    for result in filter.id.run((ctx, val)) {
        let value = match result {
            Ok(value) => value,
            Err(exception) => {
                return Err(Refusal(match exception.get_err() {
                    Ok(error) => match render_error(&error) {
                        Ok(error) => format!("the program fails on the example: {error}"),
                        Err(bound) => format!("the program fails on the example: {bound}"),
                    },
                    Err(_) => "the program uses process control the engine withholds".to_owned(),
                }));
            }
        };
        if single.is_some() {
            return Err(Refusal(
                "the program emits more than one value; a binding needs exactly one".to_owned(),
            ));
        }
        let text = render(&value)
            .map_err(|bound| Refusal(format!("the program fails on the example: {bound}")))?;
        if text.len() > MAX_OUTPUT_BYTES {
            return Err(Refusal(
                "the example output is larger than the verifier reads".to_owned(),
            ));
        }
        single = Some(
            serde_json::from_str(&text)
                .map_err(|e| Refusal(format!("the program's output is not JSON: {e}")))?,
        );
    }
    single.ok_or_else(|| {
        Refusal("the program emits no value; a binding needs exactly one".to_owned())
    })
}

pub(super) fn to_val(value: &Value) -> Result<Val, Refusal> {
    let bytes = serde_json::to_vec(value).map_err(|e| Refusal(e.to_string()))?;
    check_input(&bytes).map_err(|bound| Refusal(format!("the example is refused: {bound}")))?;
    read::parse_single(&bytes).map_err(|e| Refusal(format!("the input is not valid JSON: {e}")))
}

/// The variables an object input binds (`$records`, `$slots`), as the runtime binds them.
fn variables(input: &Value) -> Result<(Vec<String>, Vec<Val>), Refusal> {
    let mut names = Vec::new();
    let mut vals = Vec::new();
    for (key, value) in input.as_object().into_iter().flatten() {
        let identifier = key
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        let name = format!("${key}");
        if name == nika_cap::JQ_RUN_START_VAR || !identifier {
            continue;
        }
        names.push(name);
        vals.push(to_val(value)?);
    }
    Ok((names, vals))
}

fn render_load(errs: &[(File<&str, ()>, LoadError<&str>)]) -> String {
    let Some((_, first)) = errs.first() else {
        return "does not parse".to_owned();
    };
    let near = |expected: &str, at: &str| {
        let at = at.trim();
        if at.is_empty() {
            format!("expected {expected} (unexpected end of input)")
        } else {
            format!(
                "expected {expected} near `{}`",
                at.chars().take(24).collect::<String>()
            )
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

#[allow(clippy::type_complexity)] // the shape is jaq's `compile::Errors`, not ours
fn render_compile<U>(errs: &[(File<&str, ()>, Vec<(&str, U)>)]) -> String {
    errs.first().and_then(|(_, v)| v.first()).map_or_else(
        || "compile error".to_owned(),
        |(name, _)| {
            nika_cap::withheld_jq_policy_reason(name)
                .unwrap_or_else(|| format!("undefined filter or variable `{name}`"))
        },
    )
}

#[cfg(test)]
mod tests {
    use super::{Refusal, run, run_with};
    use serde_json::json;

    /// The variable that tells this test binary it runs as a test's child.
    const CHILD: &str = "NIKA_JQ_STACK_CHILD";

    /// A seat's program whose recursion never ends, or goes as deep as its example, is a refusal
    /// the seat repairs from: what stopped it, the stack one evaluation is given and what to do.
    /// The four shapes are those of `nika-dataflow`'s guard tests: a definition, a closure, a
    /// recursion over the input and a generator, none in tail position, each within the bound on
    /// a program's text. They run from a thread smaller than any worker, a 1 MiB one and a
    /// worker's 2 MiB, in a child: a program that ends the child fails this test, never the test
    /// runner.
    #[test]
    #[allow(
        clippy::disallowed_methods,
        clippy::disallowed_types,
        reason = "the test binary starts itself as a child and reads the one variable it set"
    )]
    fn a_program_that_recurses_too_deep_is_a_refusal_the_seat_repairs_from() {
        if std::env::var_os(CHILD).is_none() {
            let path = concat!(
                module_path!(),
                "::a_program_that_recurses_too_deep_is_a_refusal_the_seat_repairs_from"
            );
            let name = path.split_once("::").map_or(path, |(_, name)| name);
            let child = std::process::Command::new(std::env::current_exe().expect("the binary"))
                .args(["--exact", name, "--nocapture", "--test-threads=1"])
                .env(CHILD, "1")
                .output()
                .expect("the child starts");
            let said = String::from_utf8_lossy(&child.stderr);
            assert!(
                child.status.success(),
                "a seat's program ended the child ({}): {said:.2000}",
                child.status
            );
            assert!(
                String::from_utf8_lossy(&child.stdout).contains("1 passed"),
                "the child ran the test"
            );
            return;
        }
        let shapes = [
            ("def f: 1 + f; f", json!(null)),
            (
                "def apply(f): f + 0; \
                 def nest($n): if $n == 0 then 0 else apply(nest($n - 1)) end; \
                 nest(1000000)",
                json!(null),
            ),
            (
                "def down: if . == 0 then 0 else (. - 1 | down) + 1 end; down",
                json!(1_000_000),
            ),
            ("def each: ((1, 2) | each) + 1; each", json!(null)),
        ];
        for stack in [256_usize << 10, 1 << 20, 2 << 20] {
            let shapes = shapes.clone();
            let worker = std::thread::Builder::new()
                .stack_size(stack)
                .spawn(move || {
                    for (program, input) in shapes {
                        assert_eq!(nika_cap::jq_program_bound(program), Ok(()), "{program}");
                        let Err(Refusal(reason)) = run(program, &input) else {
                            panic!("{program} was not refused");
                        };
                        assert!(
                            reason.starts_with(
                                "the program fails on the example: jq evaluation stopped — the \
                                 program recursed deeper than the 16 MiB of stack one jq \
                                 evaluation is given"
                            ) && reason.ends_with("or split the step across tasks"),
                            "{program} from a {stack}-byte thread: {reason}"
                        );
                        assert_eq!(
                            run_with(program, &input, []),
                            Err(Refusal(reason)),
                            "{program}"
                        );
                    }
                    assert_eq!(run(".a + 1", &json!({"a": 1})), Ok(json!(2)));
                })
                .expect("the worker starts");
            worker.join().expect("the worker returns");
        }
    }

    /// A seat's example or program far deeper than the depth `serde_json` reads is a refusal the
    /// seat repairs from, before jaq's reader or writer recurses on it: a text `fromjson` reads
    /// (a value when `try` catches it), an output and the value an error carries. The 127 levels
    /// serde reads still evaluate, and 128 are refused. In a child: a value that ended it fails
    /// this test, never the test runner.
    #[test]
    #[allow(
        clippy::disallowed_methods,
        clippy::disallowed_types,
        reason = "the test binary starts itself as a child and reads the one variable it set"
    )]
    fn a_value_deeper_than_serde_reads_is_a_refusal_the_seat_repairs_from() {
        if std::env::var_os(CHILD).is_none() {
            let path = concat!(
                module_path!(),
                "::a_value_deeper_than_serde_reads_is_a_refusal_the_seat_repairs_from"
            );
            let name = path.split_once("::").map_or(path, |(_, name)| name);
            let child = std::process::Command::new(std::env::current_exe().expect("the binary"))
                .args(["--exact", name, "--nocapture", "--test-threads=1"])
                .env(CHILD, "1")
                .output()
                .expect("the child starts");
            let said = String::from_utf8_lossy(&child.stderr);
            assert!(
                child.status.success()
                    && String::from_utf8_lossy(&child.stdout).contains("1 passed"),
                "a deep value ended the child ({}): {said:.2000}",
                child.status
            );
            return;
        }
        let refused = |program: &str, input: serde_json::Value| match run(program, &input) {
            Err(Refusal(reason)) => reason,
            Ok(value) => panic!("{program:.80} was not refused: {value:.80}"),
        };
        let text = json!("[".repeat(100_000));
        assert_eq!(
            run("try (fromjson | length) catch \"refused\"", &text),
            Ok(json!("refused"))
        );
        for (program, input, says) in [
            (
                "fromjson | length",
                text,
                "cannot parse JSON nested deeper than 127 levels",
            ),
            (
                "fromjson",
                json!(format!("{}1{}", "[".repeat(128), "]".repeat(128))),
                "cannot parse JSON nested deeper than 127 levels",
            ),
            (
                "reduce range(10000) as $_ (null; [.])",
                json!(null),
                "the output nests arrays and objects deeper than 127 levels",
            ),
            (
                "reduce range(128) as $_ (1; [.])",
                json!(null),
                "the output nests arrays and objects deeper than 127 levels",
            ),
            (
                "reduce range(10000) as $_ (null; [.]) | .a",
                json!(null),
                "the error carries a value nested deeper than 127 levels",
            ),
            (
                "length",
                (0..128).fold(json!(1), |inner, _| json!([inner])),
                "the input nests arrays and objects deeper than 127 levels",
            ),
        ] {
            let reason = refused(program, input);
            assert!(reason.contains(says), "{program:.60}: {reason:.300}");
        }
        let deepest = (0..127).fold(json!(1), |inner, _| json!([inner]));
        assert_eq!(run(".", &deepest), Ok(deepest.clone()));
        assert_eq!(run("tojson | fromjson", &deepest), Ok(deepest));
    }

    /// One language: the verifier's runner and the extensible builder with no natives answer
    /// alike, strict `tonumber`, the `scan` shadow, the fixed clock and withheld effects included.
    #[test]
    fn run_and_run_with_nothing_are_one_language() {
        let cases = [
            ("[.[] | tonumber] | add", json!(["1", "2"])),
            ("[.[] | tonumber] | add", json!(["", "2"])),
            ("[.[] | tonumber] | add", json!(["1 2", "3"])),
            ("[.[] | tonumber] | add", json!([" 12 ", "-2.5"])),
            ("[.[] | scan(\"an\")]", json!(["banana"])),
            (
                ".records | map(.qty | tonumber) | add",
                json!({"records": [{"qty": "40"}, {"qty": "2"}]}),
            ),
            ("$records | length", json!({"records": [1, 2, 3]})),
            ("$nika_run_start", json!(null)),
            ("env", json!(null)),
            ("empty", json!(null)),
            (".[]", json!([1, 2])),
        ];
        for (program, input) in cases {
            assert_eq!(
                run(program, &input),
                run_with(program, &input, []),
                "{program}"
            );
        }
    }

    /// A seat's program is bounded before jaq reads it: one that jaq's lexer refuses does not
    /// parse, one past the depth is refused, and the verifier returns.
    #[test]
    fn a_program_past_the_jq_bound_is_refused_before_it_is_read() {
        let parens = "(".repeat(60_000);
        for (program, opens, says) in [
            (
                format!("\"\\(]\"{parens}"),
                "the program does not parse: ",
                "cannot be read at byte 3: expected a closing parenthesis, found ']'",
            ),
            (
                "try ".repeat(1_000) + "1",
                "jq program refused — ",
                "nesting depth exceeds 256 levels",
            ),
        ] {
            let refused = run(&program, &json!(null));
            assert!(
                refused.is_err_and(|r| r.0.starts_with(opens) && r.0.contains(says)),
                "{says}"
            );
        }
    }
}
