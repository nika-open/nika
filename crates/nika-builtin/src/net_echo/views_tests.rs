// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Each decoded view finds its own partial form, and the scan of a 64 MiB body stays within a
//! memory and time bound (ADR-157 · the echo scan).

use super::Echo;

const RAW: &str = "ab+c/d=ef0123456789";

fn echo() -> Echo {
    echo_of(RAW)
}

fn echo_of(raw: &str) -> Echo {
    Echo {
        connection: "api".to_owned(),
        raw: raw.as_bytes().to_vec(),
        forms: super::forms(raw),
        found: std::sync::Mutex::default(),
        fails: false,
    }
}

/// Mask `body` with a fresh scan of `raw`, then assert that no part of the echo is left and
/// that `form` was counted.
fn assert_masked(raw: &str, body: &str, parts: &[&str], form: &str) {
    let scan = echo_of(raw);
    let masked = scan
        .mask(body.as_bytes())
        .map(|m| String::from_utf8_lossy(&m).into_owned());
    let Some(masked) = masked else {
        panic!("{form}: nothing found in {body:?}");
    };
    let left: Vec<_> = parts.iter().filter(|part| masked.contains(*part)).collect();
    assert!(left.is_empty(), "{form}: {left:?} left in {masked:?}");
    assert!(masked.contains("***"), "{form}: {masked:?}");
    assert!(
        scan.found().contains_key(form),
        "{form}: {:?}",
        scan.found()
    );
}

/// Each byte of `text` as two hex digits (in `upper` case), each after `prefix`.
fn escaped_bytes(text: &str, prefix: &str, upper: bool) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for b in text.bytes() {
        let _ = if upper {
            write!(out, "{prefix}{b:02X}")
        } else {
            write!(out, "{prefix}{b:02x}")
        };
    }
    out
}

/// The first base64 form of `raw`, its two halves.
fn base64_halves(raw: &str) -> (String, String) {
    let stable = super::forms(raw)
        .into_iter()
        .find(|(_, name)| *name == "base64")
        .map(|(form, _)| String::from_utf8(form).expect("ascii"))
        .expect("a base64 form");
    let (head, tail) = stable.split_at(stable.len() / 2);
    (head.to_owned(), tail.to_owned())
}

/// Each new view finds the credential encoded its way, and masks it. The two compositions
/// (percent of JSON, JSON of percent) may each find what the other decodes; either form counts.
#[test]
fn each_view_finds_its_own_partial_form() {
    let mut missed = Vec::new();
    for (body, forms, view) in [
        (
            "q=ab%252Bc/d%253Def0123456789&x=1",
            &["percent"][..],
            "percent twice",
        ),
        (
            "{\"t\":\"ab%2Bc\\/d=ef0123456789\",\"x\":1}",
            &["percent", "json"][..],
            "percent of JSON",
        ),
        (
            "q=ab%5Cu002bc/d=ef0123456789&x=1",
            &["json", "percent"][..],
            "JSON of percent",
        ),
        (
            "<p>ab&#43;c&#x2F;d&#61;ef0123456789</p>",
            &["html"][..],
            "numeric entities",
        ),
        (
            "<p>ab&plus;c&sol;d&equals;ef0123456789</p>",
            &["html"][..],
            "named entities",
        ),
    ] {
        let scan = echo();
        let masked = scan
            .mask(body.as_bytes())
            .map(|m| String::from_utf8_lossy(&m).into_owned());
        let named = forms.iter().any(|form| scan.found().contains_key(form));
        match masked {
            Some(masked) if !masked.contains("ef0123456789") && named => {}
            other => missed.push(format!("{view}: {other:?} {:?}", scan.found())),
        }
    }
    assert!(missed.is_empty(), "{missed:#?}");
}

/// A 64 MiB body full of escapes of every family is scanned in bounded memory (two views live at
/// most, five bytes per text byte each, as the scan measures them: the crate forbids the unsafe
/// a counting allocator needs) and bounded time.
#[test]
fn a_large_body_is_scanned_within_its_bounds() {
    const SIZE: usize = 64 << 20;
    let unit = b"x%41y\\u0042z&amp;w ";
    let mut body = Vec::with_capacity(SIZE + 64);
    while body.len() < SIZE {
        body.extend_from_slice(unit);
    }
    body.extend_from_slice(b"ab%2Bc/d%3Def0123456789");
    let mut footprint = super::views::Footprint::default();
    let started = std::time::Instant::now();
    let hits = super::views::scan(&body, RAW.as_bytes(), &mut footprint);
    let elapsed = started.elapsed();
    assert_eq!(hits.len(), 1, "the one echo is found");
    assert!(
        footprint.peak <= 10 * body.len(),
        "peak {} bytes for a {} byte body",
        footprint.peak,
        body.len()
    );
    assert!(elapsed.as_secs() < 120, "{elapsed:?}");
}

/// The unwrapped scan of a body full of line breaks and JSON `\n` escapes holds two views at most
/// (the JSON view and the view unwrapped from it, five bytes per text byte each) and finds the
/// one wrapped echo at its end.
#[test]
fn the_unwrapped_scan_holds_two_views_at_most() {
    const SIZE: usize = 4 << 20;
    let (head, tail) = base64_halves(RAW);
    let stable = format!("{head}{tail}");
    let unit = b"x\ny\\nz\\u0042w ";
    let mut body = Vec::with_capacity(SIZE + 64);
    while body.len() < SIZE {
        body.extend_from_slice(unit);
    }
    body.extend_from_slice(format!("\"{head}\\n{tail}\"").as_bytes());
    let mut footprint = super::views::Footprint::default();
    let forms = [(stable.as_bytes(), "base64")];
    let hits = super::views::unwrapped_scan(&body, &forms, &mut footprint);
    assert_eq!(hits.len(), 1, "the one wrapped echo is found");
    assert!(
        footprint.peak > 5 * body.len() && footprint.peak <= 10 * body.len(),
        "peak {} bytes for a {} byte body",
        footprint.peak,
        body.len()
    );
}

/// A text too long for the views' `u32` offsets is not scanned: it fails closed, masked whole
/// (shown at a small limit; the real one is 4 GiB, past the 64 MiB body cap).
#[test]
fn a_text_past_the_offset_limit_fails_closed() {
    let text = b"nothing to see here";
    let hits = super::views::scan_within(text, b"x", &mut super::views::Footprint::default(), 4);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits.get(&0), Some(&(text.len(), "unscanned")));
}

/// A base64 echo wrapped across lines (MIME at 76 columns, PEM at 64) is found once its line
/// breaks are dropped, and the masked span covers the breaks inside it.
#[test]
fn a_wrapped_base64_echo_is_masked() {
    let scan = echo();
    let stable = super::forms(RAW)
        .into_iter()
        .find(|(_, name)| *name == "base64")
        .map(|(form, _)| String::from_utf8(form).expect("ascii"))
        .expect("a base64 form");
    let (head, tail) = stable.split_at(stable.len() / 2);
    let body = format!("-----BEGIN-----\r\n{head}\r\n{tail}\r\n-----END-----");
    let masked = String::from_utf8(scan.mask(body.as_bytes()).expect("found")).expect("utf-8");
    assert!(!masked.contains(head) && !masked.contains(tail), "{masked}");
    assert!(scan.found().contains_key("base64"));
}

/// A raw credential hard-wrapped across lines is found once its line breaks are dropped.
#[test]
fn a_raw_echo_wrapped_across_lines_is_masked() {
    let body = "token: ab+c/d=ef0\r\n123456789 end";
    assert_masked(RAW, body, &["ab+c/d=ef0", "123456789"], "raw");
}

/// The hex form of a credential hard-wrapped across lines is found the same way.
#[test]
fn a_hex_echo_wrapped_across_lines_is_masked() {
    let hex = escaped_bytes(RAW, "", false);
    let (head, tail) = hex.split_at(hex.len() / 2);
    let body = format!("dump {head}\n{tail} end");
    assert_masked(RAW, &body, &[head, tail], "hex");
}

/// A wrapped base64 inside a JSON string is written with a `\n` escape, not a line break: it is
/// found once the JSON is decoded and the break dropped, and the mask covers the escape.
#[test]
fn a_wrapped_base64_inside_a_json_string_is_masked() {
    let (head, tail) = base64_halves(RAW);
    let body = format!("{{\"cert\":\"{head}\\n{tail}\"}}");
    assert_masked(RAW, &body, &[&head, &tail], "base64");
}

/// A credential of hex digits echoed in the other case and percent-encoded (`%41%31…`) is found
/// in the percent view, which reads it in that case.
#[test]
fn a_hex_credential_echoed_in_the_other_case_and_percent_encoded_is_masked() {
    const HEX: &str = "a1b2c3d4e5f60718";
    let encoded = escaped_bytes(&HEX.to_ascii_uppercase(), "%", true);
    let (head, tail) = encoded.split_at(encoded.len() / 2);
    let body = format!("q={encoded}&x=1");
    assert_masked(HEX, &body, &[head, tail], "percent");
}

/// A credential of hex digits is found in the other case; an object KEY carrying it is masked
/// too; a failure's message and details are scanned before the workflow reads them.
#[test]
fn hex_case_keys_and_failures_are_scanned() {
    const HEX: &str = "a1b2c3d4e5f60718";
    let scan = Echo {
        connection: "api".to_owned(),
        raw: HEX.as_bytes().to_vec(),
        forms: super::forms(HEX),
        found: std::sync::Mutex::default(),
        fails: false,
    };
    let masked = scan
        .mask(HEX.to_ascii_uppercase().as_bytes())
        .expect("found");
    assert_eq!(masked, b"***");
    let (released, warning) = scan.release(serde_json::json!({ HEX: "v" }));
    let said = format!("{released:?}");
    assert!(!said.contains(HEX) && said.contains("***"), "{said}");
    assert!(warning.is_some());
    let failure =
        crate::BuiltinFailure::new("NIKA-BUILTIN-FETCH-004", format!("status 500: {HEX}"))
            .with_details(serde_json::json!({ "body": HEX }));
    let (outcome, _) = scan.release_failure(failure);
    let said = format!("{outcome:?}");
    assert!(!said.contains(HEX), "{said}");
}

/// A base64 echo whose `/` a JSON writer escaped as `\/`, with no line break, is found in the
/// JSON-decoded view and masked.
#[test]
fn a_base64_echo_behind_json_slash_escapes_is_masked() {
    const SLASHED: &str = "????????????key-0123";
    let scan = Echo {
        connection: "api".to_owned(),
        raw: SLASHED.as_bytes().to_vec(),
        forms: super::forms(SLASHED),
        found: std::sync::Mutex::default(),
        fails: false,
    };
    let form = super::forms(SLASHED)
        .into_iter()
        .find(|(form, name)| *name == "base64" && form.contains(&b'/'))
        .map(|(form, _)| String::from_utf8(form).expect("ascii"))
        .expect("a base64 form with a slash");
    let escaped = form.replace('/', "\\/");
    let body = format!("{{\"blob\":\"{escaped}\"}}");
    let masked = String::from_utf8(scan.mask(body.as_bytes()).expect("found")).expect("utf-8");
    assert!(!masked.contains(&escaped), "{masked}");
    assert!(scan.found().contains_key("base64"));
}
