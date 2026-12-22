// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! Embedded text metrics (CHT §3bis law 6) — em-relative per-ASCII advance
//! widths, Helvetica/Arial-biased, ×1.12 slack. No font I/O ever (the
//! vl-convert system-font trap). Estimates feed LAYOUT only; viewers may
//! substitute fonts — slack + anchors keep drift cosmetic.

/// Em-relative width for one char (Helvetica-class approximation).
fn char_w(c: char) -> f64 {
    match c {
        'i' | 'l' | 'j' | 'I' | '.' | ',' | ':' | ';' | '\'' | '|' | '!' | '`' => 0.30,
        'f' | 't' | 'r' | '(' | ')' | '[' | ']' | '{' | '}' | ' ' | '/' | '\\' => 0.36,
        'm' | 'w' | 'M' | 'W' | '@' | '%' => 0.89,
        'A'..='Z' => 0.68,
        '+' | '-' | '=' | '<' | '>' | '~' | '^' | '*' => 0.58,
        '$' | '#' | '&' | '?' => 0.60,
        _ => 0.56, // lowercase body + digits (near-tabular in Helvetica-class)
    }
}

const SLACK: f64 = 1.12;

/// Estimated pixel width of `text` at `px` font size (slack included).
pub fn measure(text: &str, px: f64) -> f64 {
    let em: f64 = text.chars().map(char_w).sum();
    em * px * SLACK
}

/// Deterministic ellipsis truncation to fit `max_px` (never overlapping).
#[must_use]
pub fn truncate(text: &str, px: f64, max_px: f64) -> String {
    if measure(text, px) <= max_px {
        return text.to_owned();
    }
    let ell = '…';
    let ell_w = 0.9 * px * SLACK;
    let mut out = String::new();
    let mut w = 0.0;
    for c in text.chars() {
        let cw = char_w(c) * px * SLACK;
        if w + cw + ell_w > max_px {
            break;
        }
        w += cw;
        out.push(c);
    }
    out.push(ell);
    out
}

/// [`truncate`] that keeps the end of the text as well as its start: names that differ by their
/// last word (`collector-eu`, `collector-us`) stay apart.
pub(crate) fn truncate_middle(text: &str, px: f64, max_px: f64) -> String {
    if measure(text, px) <= max_px {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let width = |kept: usize| {
        let (head, tail) = (kept.div_ceil(2), kept / 2);
        let kept = chars.iter().take(head).chain(chars.iter().rev().take(tail));
        (kept.copied().map(char_w).sum::<f64>() + 0.9) * px * SLACK
    };
    let mut kept = 0;
    while kept < chars.len() && width(kept + 1) <= max_px {
        kept += 1;
    }
    let mut out: String = chars.iter().take(kept.div_ceil(2)).collect();
    out.push('\u{2026}');
    out.extend(chars.iter().skip(chars.len() - kept / 2));
    out
}

#[cfg(test)]
#[allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::float_cmp,
    clippy::unreadable_literal
)]
mod tests {
    use super::*;

    #[test]
    fn wide_beats_narrow() {
        assert!(measure("mmm", 12.0) > measure("iii", 12.0));
    }

    #[test]
    fn truncate_fits() {
        let t = truncate("aggregate-metrics-collector", 11.0, 80.0);
        assert!(t.ends_with('…'));
        assert!(measure(&t, 11.0) <= 80.0 + 0.9 * 11.0 * SLACK);
    }

    #[test]
    fn short_text_untouched() {
        assert_eq!(truncate("jq", 11.0, 80.0), "jq");
    }

    #[test]
    fn truncate_middle_keeps_both_ends() {
        let long = "aggregate-metrics-collector-eu";
        let t = truncate_middle(long, 11.0, 90.0);
        assert!(t.starts_with("agg") && t.ends_with("-eu"), "{t}");
        assert!(measure(&t, 11.0) <= 90.0 + 11.0 * SLACK, "{t}");
        assert_eq!(truncate_middle("jq", 11.0, 80.0), "jq");
        assert_eq!(truncate_middle(long, 11.0, 1.0), "\u{2026}");
    }
}
