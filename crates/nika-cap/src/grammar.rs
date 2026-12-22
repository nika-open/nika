// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The small grammars a builtin reads its text arguments with, held once for the two that ask:
//! the builtin at run, and `nika check` on a literal (#2438).

use std::borrow::Cow;
use std::path::Path;
use std::time::Duration;

/// Whether `name` is an event name (`^[a-z][a-z0-9_.-]*$`, stdlib §emit). No regex dependency:
/// the shape is tiny and this stays a pure char check.
#[must_use]
pub fn is_event_type(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_ascii_lowercase() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '.' | '-'))
}

/// Per-segment magnitude ceiling: 2^63 ns ≈ 292 years — anything past it
/// is a typo, not a wait. The half-open range check also rejects NaN/inf
/// and negatives, and it makes the `as u64` cast exact-safe (no silent
/// saturation on a "999…9h" digit wall).
const MAX_SEGMENT_NANOS: f64 = 9_223_372_036_854_775_808.0;

/// Parse a Go-duration string (`"500ms"`/`"30s"`/`"5m"`/`"1h30m"`, stdlib §wait). Returns
/// `None` on any malformed input (the caller maps it to the spec code).
#[must_use]
pub fn parse_go_duration(input: &str) -> Option<Duration> {
    if input.is_empty() {
        return None;
    }
    let mut total = Duration::ZERO;
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
            i += 1;
        }
        if i == start {
            return None; // a unit with no number
        }
        let value: f64 = input[start..i].parse().ok()?;
        let unit_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_digit() && bytes[i] != b'.' {
            i += 1;
        }
        let nanos = match &input[unit_start..i] {
            "ns" => value,
            "us" | "µs" => value * 1_000.0,
            "ms" => value * 1_000_000.0,
            "s" => value * 1_000_000_000.0,
            "m" => value * 60.0 * 1_000_000_000.0,
            "h" => value * 3_600.0 * 1_000_000_000.0,
            _ => return None,
        };
        if !(0.0..MAX_SEGMENT_NANOS).contains(&nanos) {
            return None;
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        // guarded 0 ≤ nanos < 2^63 above
        let nanos_u64 = nanos as u64;
        total = total.checked_add(Duration::from_nanos(nanos_u64))?;
    }
    Some(total)
}

/// Split a glob `pattern` into the directory to walk FROM and the pattern
/// to match relative to it.
///
/// EVERY pattern is re-rooted at its longest literal directory prefix
/// (every leading component up to the first one containing a glob meta
/// char `*`/`?`/`[`) and the remainder becomes the relative pattern:
/// `/tmp/x/file.txt` → (`/tmp/x`, `file.txt`) · `/data/**/*.rs` →
/// (`/data`, `**/*.rs`) · `hiring/inbox/*.md` → (`./hiring/inbox`,
/// `*.md`). Without this the kernel's root-relative matcher could never
/// see an absolute pattern match (silent `[]`), and a RELATIVE pattern
/// walked — and permits-gated — the WHOLE cwd instead of the directory
/// the author named. The relative root keeps its `./` prefix so every
/// returned path keeps the exact historical byte shape (`./items/a.md` —
/// run traces and registry oracles hash these strings).
#[must_use]
pub fn split_pattern_root(pattern: &str) -> (Cow<'_, str>, &str) {
    if !Path::new(pattern).is_absolute() {
        // Strip a leading `./` — the walker matches against the root-RELATIVE
        // path of each entry (`strip_prefix(".")` → no `./` segment), so a
        // retained `./` in the pattern matches NOTHING (`./**/*.rs` → silent
        // `[]`). The spec's own example uses the `./`-prefixed form, so
        // `./**/*.rs` MUST behave exactly like `**/*.rs`.
        let p = pattern.strip_prefix("./").unwrap_or(pattern);
        let first_meta = p.find(['*', '?', '[']).unwrap_or(p.len());
        return match p[..first_meta].rfind('/') {
            // No literal directory prefix — the cwd IS the root.
            None => (Cow::Borrowed("."), p),
            Some(i) => (Cow::Owned(format!("./{}", &p[..i])), &p[i + 1..]),
        };
    }
    // Find the byte offset of the last `/` BEFORE the first glob meta char —
    // everything up to and including it is the literal directory root.
    let first_meta = pattern.find(['*', '?', '[']).unwrap_or(pattern.len());
    let split_at = pattern[..first_meta].rfind('/').unwrap_or(0);
    if split_at == 0 {
        // The meta char (or the whole pattern) sits in the root segment —
        // walk from `/` with the full path-after-root as the pattern.
        return (
            Cow::Borrowed("/"),
            pattern.strip_prefix('/').unwrap_or(pattern),
        );
    }
    let root = &pattern[..split_at];
    let rel = &pattern[split_at + 1..];
    (Cow::Borrowed(root), rel)
}
