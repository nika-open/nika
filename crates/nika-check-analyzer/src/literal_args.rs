// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The literal builtin arguments a run always refuses (#2428 · #2433 · #2438).
//!
//! A value the file writes in full is judged with the parser the builtin reads it with (`regex` ·
//! `globset` · `jiff` · `url` · the grammars of `nika_cap`), under the code the
//! run answers, so what is refused here would have failed at its task, after every paid step
//! before it. `nika-builtin`'s `literal_parity_tests` holds the two sides together.
//!
//! **Not judged.** A value a template builds is the run's, and so is what a literal meets there:
//! the file it names, the clock (`until:` in the past), the text it applies to. A CSS `selector:`
//! is the run's too: its parser is an HTML engine this crate does not carry. So is a `schema:`
//! that is no JSON Schema: the language's conformance suite places that refusal at run.

use nika_types::suggest::did_you_mean;
use serde_json::{Map, Value};

/// The arguments of one call.
type Args = Map<String, Value>;

/// Where a refusal goes: the argument · its value · the run's code · what to write.
type Refuse<'a> = dyn FnMut(&str, &Value, &'static str, String) + 'a;

/// What a reader says of a text: `None` when the run takes it, else the run's code and why.
type Verdict = Option<(&'static str, String)>;

const ASSERT: &str = "NIKA-BUILTIN-ASSERT-001";
const CONVERT: &str = "NIKA-BUILTIN-CONVERT-001";
const CONVERT_INPUT: &str = "NIKA-BUILTIN-CONVERT-002";
const DATE: &str = "NIKA-BUILTIN-DATE-001";
const EMIT: &str = "NIKA-BUILTIN-EMIT-001";
const FETCH: &str = "NIKA-BUILTIN-FETCH-001";
const GLOB: &str = "NIKA-BUILTIN-GLOB-001";
const GREP: &str = "NIKA-BUILTIN-GREP-001";
const SCHEME: &str = "NIKA-SEC-005";
const UUID: &str = "NIKA-BUILTIN-UUID-001";
const VALIDATE: &str = "NIKA-BUILTIN-VALIDATE-001";
const WAIT: &str = "NIKA-BUILTIN-WAIT-001";
const WRITE: &str = "NIKA-BUILTIN-WRITE-001";

/// The formats `nika:convert` reads and writes.
const FORMATS: &[&str] = &["json", "yaml", "toml", "csv"];

/// Hand `refuse` every literal of one builtin call the run always refuses.
pub fn refused_literals(
    tool: &str,
    args: &Args,
    refuse: &mut dyn FnMut(&str, &Value, &'static str, String),
) {
    match tool {
        "nika:assert" => flags(args, &["condition"], ASSERT, refuse),
        "nika:convert" => convert(args, refuse),
        "nika:date" => date(args, refuse),
        "nika:emit" => text(args, "event_type", EMIT, refuse, |name| {
            (!nika_cap::is_event_type(name)).then(|| {
                let why = "an event name matches `^[a-z][a-z0-9_.-]*$`";
                (EMIT, why.to_owned())
            })
        }),
        "nika:fetch" => fetch(args, refuse),
        "nika:glob" => text(args, "pattern", GLOB, refuse, |pattern| {
            globset::GlobBuilder::new(nika_cap::split_pattern_root(pattern).1)
                .literal_separator(true)
                .build()
                .err()
                .map(|e| (GLOB, format!("it is no file pattern: {}", e.kind())))
        }),
        "nika:grep" => {
            text(args, "pattern", GREP, refuse, |pattern| {
                regex::Regex::new(pattern).err().map(|e| {
                    let why = last_line(&e.to_string()).to_owned();
                    (GREP, format!("it is no regular expression: {why}"))
                })
            });
            flags(args, &["case_insensitive"], GREP, refuse);
        }
        "nika:uuid" => text(args, "version", UUID, refuse, one_of(&["v7", "v4"], UUID)),
        "nika:validate" => text(
            args,
            "format",
            VALIDATE,
            refuse,
            one_of(&["json", "yaml"], VALIDATE),
        ),
        "nika:wait" => wait(args, refuse),
        "nika:write" => flags(
            args,
            &["overwrite", "create_dirs", "keep_on_failure"],
            WRITE,
            refuse,
        ),
        _ => {}
    }
}

/// Judge a text argument the file writes in full: `read` has the last word on a text, and a
/// value of another type is refused under `code`. A null is an argument left out.
fn text(
    args: &Args,
    arg: &str,
    code: &'static str,
    refuse: &mut Refuse<'_>,
    read: impl Fn(&str) -> Verdict,
) {
    let Some(value) = (args.get(arg)).filter(|value| !value.is_null() && !holds_template(value))
    else {
        return;
    };
    let verdict = match value.as_str() {
        Some(text) => read(text),
        None => Some((code, "it takes a text".to_owned())),
    };
    if let Some((code, why)) = verdict {
        refuse(arg, value, code, why);
    }
}

/// A reader of the words of a closed set.
fn one_of(set: &'static [&'static str], code: &'static str) -> impl Fn(&str) -> Verdict {
    move |text| {
        if set.contains(&text) {
            return None;
        }
        let near = did_you_mean(text, set.iter().copied())
            .map_or(String::new(), |near| format!(" (did you mean `{near}`?)"));
        Some((code, format!("write one of {}{near}", set.join(" · "))))
    }
}

/// The arguments that take `true` or `false`. A text is never one, whatever its template
/// resolves to, unless the whole value is one template.
fn flags(args: &Args, names: &[&str], code: &'static str, refuse: &mut Refuse<'_>) {
    for name in names {
        let Some(value) = (args.get(*name)).filter(|value| !value.is_boolean() && !value.is_null())
        else {
            continue;
        };
        if let Some(why) = not_a_flag(name, value) {
            refuse(name, value, code, why);
        }
    }
}

/// What to write where a boolean goes, `None` when one template is the whole value. The words
/// that read as an expression were written for `${{ }}` (#2428).
fn not_a_flag(name: &str, value: &Value) -> Option<String> {
    let Some(text) = value.as_str().map(str::trim) else {
        return Some("it takes `true` or `false`".to_owned());
    };
    let templates = nika_schema::expression::scan_templates(text);
    Some(match templates.as_deref() {
        // The analyzer reports a malformed template, and a whole one is the run's.
        Err(_) => return None,
        Ok([island]) if island.start == 0 && island.end == text.len() => return None,
        Ok([_, ..]) => "a template inside a longer text is text, never a boolean: put the whole \
                        expression inside one `${{ … }}`"
            .to_owned(),
        Ok([]) if matches!(text, "true" | "false") => {
            format!("it is text, never a boolean: write `{name}: {text}`, without quotes")
        }
        Ok([]) if text.is_empty() => "it takes `true` or `false`".to_owned(),
        Ok([]) => format!("it is text, never a boolean: write `{name}: ${{{{ {text} }}}}`"),
    })
}

fn convert(args: &Args, refuse: &mut Refuse<'_>) {
    text(
        args,
        "from",
        CONVERT,
        refuse,
        one_of(FORMATS, CONVERT_INPUT),
    );
    text(args, "to", CONVERT, refuse, |to| {
        if args.get("from").and_then(Value::as_str) == Some(to) {
            let why = format!("`from:` is `{to}` too, so nothing is converted");
            return Some((CONVERT, why));
        }
        one_of(FORMATS, CONVERT)(to)
    });
    flags(args, &["has_header", "formula_guard"], CONVERT, refuse);
}

/// `nika:date`: the op, the arguments a literal op cannot run without, and each one's grammar.
fn date(args: &Args, refuse: &mut Refuse<'_>) {
    const OPS: &[&str] = &["now", "add", "subtract", "format", "parse", "diff"];
    const UNITS: &[&str] = &[
        "seconds",
        "milliseconds",
        "minutes",
        "hours",
        "days",
        "weeks",
    ];
    text(args, "op", DATE, refuse, one_of(OPS, DATE));
    let Some(op) = args.get("op").and_then(Value::as_str) else {
        return;
    };
    let needs: &[&str] = match op {
        "add" | "subtract" => &["base", "duration"],
        "format" | "parse" => &["input", "format"],
        "diff" => &["start", "end"],
        _ => &[],
    };
    for need in needs.iter().filter(|need| !args.contains_key(**need)) {
        let op = Value::from(op);
        refuse("op", &op, DATE, format!("it needs `{need}:`"));
    }
    match op {
        "add" | "subtract" => {
            text(args, "base", DATE, refuse, instant);
            text(args, "duration", DATE, refuse, |span| {
                let read = span.parse::<jiff::Span>();
                read.err().map(|_| {
                    let why =
                        "it is no span of time: write `P1D` or `PT2H30M`, `1 day` or `2h 30m`";
                    (DATE, why.to_owned())
                })
            });
        }
        "format" => {
            text(args, "input", DATE, refuse, instant);
            text(args, "format", DATE, refuse, |format| {
                let at = jiff::Timestamp::UNIX_EPOCH.to_zoned(jiff::tz::TimeZone::UTC);
                let written = jiff::fmt::strtime::format(format, &at);
                (written.err()).map(|e| (DATE, format!("it is no strftime format: {e}")))
            });
        }
        "diff" => {
            text(args, "start", DATE, refuse, instant);
            text(args, "end", DATE, refuse, instant);
            text(args, "unit", DATE, refuse, one_of(UNITS, DATE));
        }
        _ => {}
    }
}

/// A text the run reads as an instant. One that is a date and a time in the calendar is the
/// run's: `nika:date` reads the last hours of year 9999, which no `Timestamp` holds (#2425).
fn instant(text: &str) -> Verdict {
    let read = text.parse::<jiff::Timestamp>().is_ok()
        || jiff::fmt::temporal::Pieces::parse(text)
            .is_ok_and(|at| at.time().is_some() && at.to_numeric_offset().is_some());
    (!read).then(|| {
        let why = "it is no instant: write `2026-01-31T09:00:00Z`, or an offset in place of `Z`";
        (DATE, why.to_owned())
    })
}

fn wait(args: &Args, refuse: &mut Refuse<'_>) {
    let duration = |text: &str| {
        nika_cap::parse_go_duration(text).is_none().then(|| {
            let why = "it is no duration: write a number and a unit, as `500ms`, `30s` or `1h30m`";
            (WAIT, why.to_owned())
        })
    };
    text(args, "duration", WAIT, refuse, duration);
    text(args, "until", WAIT, refuse, |until| {
        let read = until.parse::<jiff::Timestamp>();
        read.err().map(|_| {
            let why = "it is no instant: write `2026-01-31T09:00:00Z`";
            (WAIT, why.to_owned())
        })
    });
    if args.contains_key("until") {
        text(args, "timeout", WAIT, refuse, duration);
    }
}

fn fetch(args: &Args, refuse: &mut Refuse<'_>) {
    const METHODS: &[&str] = &["GET", "HEAD", "POST", "PUT", "DELETE", "PATCH"];
    text(args, "url", FETCH, refuse, |url| {
        match url::Url::parse(url) {
            Ok(read) if matches!(read.scheme(), "http" | "https") => None,
            Ok(read) => {
                // The crawl refuses the scheme itself, before the transport's guard.
                let code = if args.contains_key("traverse") {
                    FETCH
                } else {
                    SCHEME
                };
                let why = format!(
                    "it fetches `http` and `https` only, not `{}`",
                    read.scheme()
                );
                Some((code, why))
            }
            Err(url::ParseError::RelativeUrlWithoutBase) => {
                let why = "it names no scheme: write the whole address, `https://` first";
                Some((FETCH, why.to_owned()))
            }
            // The transport's guard answers for an address in brackets, under its own code.
            Err(_) if url.contains('[') => None,
            Err(e) => Some((FETCH, format!("it is no address: {e}"))),
        }
    });
    text(args, "method", FETCH, refuse, |method| {
        one_of(METHODS, FETCH)(&method.to_uppercase())
    });
    for (name, value) in (args.get("headers").and_then(Value::as_object))
        .into_iter()
        .flatten()
    {
        if !value.is_string() {
            let why = format!("a header takes a text: write `{name}: \"…\"`");
            refuse(&format!("headers.{name}"), value, FETCH, why);
        }
    }
    for (name, value) in (args.get("form").and_then(Value::as_object))
        .into_iter()
        .flatten()
    {
        if value.is_object() || value.is_array() || value.is_null() {
            let why = "a form field takes a text, a number or a boolean: reshape nested data with \
                       `nika:jq`, or send `body:`";
            refuse(&format!("form.{name}"), value, FETCH, why.to_owned());
        }
    }
}

/// Whether a template builds any part of a value.
fn holds_template(value: &Value) -> bool {
    match value {
        Value::String(text) => text.contains("${{"),
        Value::Array(items) => items.iter().any(holds_template),
        Value::Object(map) => map.values().any(holds_template),
        _ => false,
    }
}

/// The last line of a parser's message: the cause, under the pattern it draws.
fn last_line(message: &str) -> &str {
    message.lines().last().unwrap_or(message).trim()
}
