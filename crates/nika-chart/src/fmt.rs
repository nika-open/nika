// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! Deterministic formatting.
//!
//! Coordinates NEVER go through float `Display` (no cross-version guarantee ·
//! CHT §3bis law 1): fixed-decimal via integer math, trailing zeros trimmed.
//! Tick labels are semantic-typed (the Flint lever · run-domain).

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap
)] // fixed-decimal integer math: f64→i64 rounding is the design
use std::fmt::Write as _;

use crate::spec::Semantic;
use crate::ticks::pow10;

/// Fixed decimals via integer math (dp ≤ 9) · trailing zeros trimmed.
pub(crate) fn fixed_trim(v: f64, dp: u32) -> String {
    let scale = pow10(dp as i32);
    let scaled = (v * scale).round() as i64;
    let neg = scaled < 0;
    let abs = scaled.unsigned_abs();
    let base = pow10(dp as i32) as u64;
    let int = if dp == 0 { abs } else { abs / base };
    let mut frac = if dp == 0 { 0 } else { abs % base };
    let mut fdigits = dp;
    while fdigits > 0 && frac % 10 == 0 {
        frac /= 10;
        fdigits -= 1;
    }
    let mut s = String::with_capacity(12);
    if neg && (int > 0 || frac > 0) {
        s.push('-');
    }
    s.push_str(&int.to_string());
    if fdigits > 0 {
        s.push('.');
        let fs = frac.to_string();
        for _ in 0..(fdigits as usize - fs.len()) {
            s.push('0');
        }
        s.push_str(&fs);
    }
    s
}

/// USD ladder (cost-intelligence grain honesty · micro-USD visible), `more` decimals added.
fn usd(v: f64, more: u32) -> String {
    let a = v.abs();
    let dp = if a >= 100.0 {
        0
    } else if a >= 1.0 {
        2
    } else if a >= 0.01 {
        4
    } else {
        6
    };
    if v == 0.0 {
        return "0".to_owned();
    }
    let body = fixed_trim(v.abs(), (dp + more).min(MOST_DECIMALS));
    let sign = if v < 0.0 { "-" } else { "" };
    format!("{sign}${body}")
}

/// Milliseconds humanized: 8ms · 1.2s · 2m05s. `more` adds decimals to the first two.
fn duration_ms(v: f64, more: u32) -> String {
    let a = v.abs().round() as i64;
    let sign = if v < 0.0 && a != 0 { "-" } else { "" };
    if a < 1000 && more > 0 && v != 0.0 {
        format!("{}ms", fixed_trim(v, more))
    } else if a == 0 {
        "0".to_owned()
    } else if a < 1000 {
        format!("{sign}{a}ms")
    } else if a < 60_000 {
        format!("{sign}{}s", fixed_trim(v.abs() / 1000.0, 1 + more))
    } else {
        let total_s = a / 1000;
        let m = total_s / 60;
        let s = total_s % 60;
        format!("{sign}{m}m{s:02}s")
    }
}

/// Token counts: 850 · 1.2k · 3.4M, `more` decimals added.
fn tokens(v: f64, more: u32) -> String {
    let a = v.abs();
    if a < 1000.0 {
        fixed_trim(v, more)
    } else if a < 1e6 {
        format!("{}k", fixed_trim(v / 1000.0, 1 + more))
    } else {
        format!("{}M", fixed_trim(v / 1e6, 1 + more))
    }
}

/// Epoch-ms → `(year, month, day)` in UTC (civil-from-days · Hinnant integer algorithm).
pub(crate) fn civil_date(epoch_ms: f64) -> (i64, i64, i64) {
    let days = (epoch_ms / 86_400_000.0).floor() as i64;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// Epoch-ms → "MM-DD"; `more` names the year, then the minute, then the second.
fn date_label(epoch_ms: f64, more: u32) -> String {
    let (year, month, day) = civil_date(epoch_ms);
    let second = (epoch_ms / 1000.0).floor() as i64;
    let second = second.rem_euclid(86_400);
    let (hour, minute, second) = (second / 3600, second / 60 % 60, second % 60);
    match more {
        0 => format!("{month:02}-{day:02}"),
        1 => format!("{year:04}-{month:02}-{day:02}"),
        2 => format!("{month:02}-{day:02} {hour:02}:{minute:02}"),
        _ => format!("{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}"),
    }
}

/// JSON string escape (manifest + Vega-Lite emitters · zero-dep).
pub(crate) fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

/// Semantic tick label.
#[must_use]
pub fn label(v: f64, sem: Semantic) -> String {
    label_with(v, sem, 0)
}

/// The most decimals a label carries ([`fixed_trim`]'s own range).
const MOST_DECIMALS: u32 = 9;

/// [`label`] with `more` detail than usual: decimals on a quantity, the year or the time of day
/// on a date.
pub(crate) fn label_with(v: f64, sem: Semantic, more: u32) -> String {
    let decimals = |usual: u32| (usual + more).min(MOST_DECIMALS);
    let fraction = |v: f64| {
        if v.fract() == 0.0 { 0 } else { decimals(1) }
    };
    match sem {
        Semantic::Usd => usd(v, more),
        Semantic::DurationMs => duration_ms(v, more.min(MOST_DECIMALS - 1)),
        Semantic::Tokens => tokens(v, more.min(MOST_DECIMALS - 1)),
        Semantic::Count => fixed_trim(v, fraction(v)),
        Semantic::Delta => {
            let body = fixed_trim(v.abs(), fraction(v));
            if v > 0.0 {
                format!("+{body}")
            } else if v < 0.0 {
                format!("-{body}")
            } else {
                body
            }
        }
        Semantic::Percent => format!("{}%", fixed_trim(v * 100.0, decimals(1))),
        Semantic::Timestamp => date_label(v, more),
        Semantic::Category => fixed_trim(v, 0),
    }
}

const YEAR_MS: f64 = 366.0 * 86_400_000.0;

/// What a label rounds to: the unit it counts in and the decimals it keeps. `None` for a label
/// that is no rounded number (a date, minutes and seconds).
fn rounding(v: f64, sem: Semantic, more: u32) -> Option<(f64, u32)> {
    let a = v.abs();
    Some(match sem {
        Semantic::Usd => {
            let usual = match a {
                a if a >= 100.0 => 0,
                a if a >= 1.0 => 2,
                a if a >= 0.01 => 4,
                _ => 6,
            };
            (1.0, usual + more)
        }
        Semantic::DurationMs if a.round() < 1000.0 => (1.0, more),
        Semantic::DurationMs if a.round() < 60_000.0 => (1000.0, 1 + more),
        Semantic::Tokens if a < 1000.0 => (1.0, more),
        Semantic::Tokens if a < 1e6 => (1000.0, 1 + more),
        Semantic::Tokens => (1e6, 1 + more),
        Semantic::Count | Semantic::Delta => (1.0, 1 + more),
        Semantic::Percent => (0.01, 1 + more),
        Semantic::DurationMs | Semantic::Timestamp | Semantic::Category => return None,
    })
}

/// How far `v` stands from what its label says.
fn rounded_off(v: f64, sem: Semantic, more: u32) -> f64 {
    let Some((unit, decimals)) = rounding(v, sem, more) else {
        return 0.0;
    };
    let scale = pow10(decimals.min(MOST_DECIMALS) as i32);
    (v - (v / unit * scale).round() / scale * unit).abs()
}

/// How much more detail than usual the labels of `values` need to tell apart two values that
/// stand more than `apart` from each other, and to show no such value as zero. `exact` also
/// holds each label to its value, for the ticks a reader measures against. 0, the usual labels,
/// when they do already and when no label of this semantic can.
pub(crate) fn detail(values: &[f64], sem: Semantic, apart: f64, exact: bool) -> u32 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted.dedup();
    let (Some(low), Some(high)) = (sorted.first(), sorted.last()) else {
        return 0;
    };
    // A day of another year is another day: past one year the label names it.
    let usual = u32::from(sem == Semantic::Timestamp && high - low >= YEAR_MS);
    let largest = low.abs().max(high.abs());
    let reads_zero = |label: &str| !label.bytes().any(|b| b.is_ascii_digit() && b != b'0');
    for more in usual..MOST_DECIMALS {
        // Past f64's own digits a decimal says nothing.
        if more > 0 && sem != Semantic::Timestamp && largest * pow10(more as i32) > 1e15 {
            break;
        }
        let labels: Vec<String> = sorted.iter().map(|v| label_with(*v, sem, more)).collect();
        let told_apart = sorted.windows(2).zip(labels.windows(2)).all(|(v, l)| {
            let [before, after] = v else { return true };
            after - before <= apart || l.first() != l.last()
        });
        let shown = sorted
            .iter()
            .zip(&labels)
            .all(|(v, l)| v.abs() <= apart || !reads_zero(l));
        let held = !exact || sorted.iter().all(|v| rounded_off(*v, sem, more) <= apart);
        if told_apart && shown && held {
            return more;
        }
    }
    usual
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
    fn usd_ladder() {
        assert_eq!(label(1.25, Semantic::Usd), "$1.25");
        assert_eq!(label(0.000062, Semantic::Usd), "$0.000062");
        assert_eq!(label(120.0, Semantic::Usd), "$120");
        assert_eq!(label(0.0234, Semantic::Usd), "$0.0234");
        assert_eq!(label(-0.5, Semantic::Usd), "-$0.5");
    }

    #[test]
    fn duration_ladder() {
        assert_eq!(label(8.0, Semantic::DurationMs), "8ms");
        assert_eq!(label(0.0, Semantic::DurationMs), "0");
        assert_eq!(label(0.0, Semantic::Usd), "0");
        assert_eq!(label(1200.0, Semantic::DurationMs), "1.2s");
        assert_eq!(label(2000.0, Semantic::DurationMs), "2s");
        assert_eq!(label(125_000.0, Semantic::DurationMs), "2m05s");
        assert_eq!(label(-500.0, Semantic::DurationMs), "-500ms");
        assert_eq!(label(-1200.0, Semantic::DurationMs), "-1.2s");
    }

    #[test]
    fn tokens_ladder() {
        assert_eq!(label(850.0, Semantic::Tokens), "850");
        assert_eq!(label(1200.0, Semantic::Tokens), "1.2k");
        assert_eq!(label(3_400_000.0, Semantic::Tokens), "3.4M");
    }

    #[test]
    fn delta_signs() {
        assert_eq!(label(3.0, Semantic::Delta), "+3");
        assert_eq!(label(-2.5, Semantic::Delta), "-2.5");
        assert_eq!(label(0.0, Semantic::Delta), "0");
    }

    #[test]
    fn date_from_epoch() {
        // 2026-07-09 00:00:00 UTC = 20643 days × 86400000 = 1783555200000 ms.
        assert_eq!(label(1_783_555_200_000.0, Semantic::Timestamp), "07-09");
        // Epoch day zero.
        assert_eq!(label(0.0, Semantic::Timestamp), "01-01");
    }

    #[test]
    fn detail_tells_small_values_apart_and_leaves_the_usual_labels() {
        let labels = |values: &[f64], sem, apart| -> Vec<String> {
            let more = detail(values, sem, apart, false);
            values.iter().map(|v| label_with(*v, sem, more)).collect()
        };
        assert_eq!(
            labels(&[0.004, 0.012], Semantic::Count, 0.0001),
            ["0.004", "0.012"]
        );
        assert_eq!(
            labels(&[0.0004, 0.5], Semantic::Percent, 0.0001),
            ["0.04%", "50%"]
        );
        assert_eq!(
            labels(&[0.2, 0.31], Semantic::DurationMs, 0.003),
            ["0.2ms", "0.3ms"]
        );
        assert_eq!(
            labels(&[1.5, 2.0, 3.25], Semantic::Count, 0.03),
            ["1.5", "2", "3.3"]
        );
        assert_eq!(
            labels(&[141.0, 6.0, 2412.0], Semantic::DurationMs, 24.0),
            ["141ms", "6ms", "2.4s"]
        );
        // Closer than a reader can see: the usual labels stay.
        assert_eq!(
            labels(&[10.01, 10.02, 500.0], Semantic::Count, 5.0),
            ["10", "10", "500"]
        );
        // No label of this semantic can tell them apart: the usual ones.
        assert_eq!(
            detail(&[60_500.0, 60_900.0], Semantic::DurationMs, 4.0, false),
            0
        );
        assert_eq!(detail(&[], Semantic::Count, 0.0, true), 0);
    }

    #[test]
    fn a_tick_label_is_held_to_its_value() {
        let ticks = [0.0, 0.25, 0.5, 0.75, 1.0];
        let more = detail(&ticks, Semantic::Count, 0.0025, true);
        let labels: Vec<String> = ticks
            .iter()
            .map(|v| label_with(*v, Semantic::Count, more))
            .collect();
        assert_eq!(labels, ["0", "0.25", "0.5", "0.75", "1"]);
        assert_eq!(
            detail(
                &[0.0, 500.0, 1000.0, 2500.0],
                Semantic::DurationMs,
                5.0,
                true
            ),
            0
        );
    }

    #[test]
    fn dates_name_the_hour_or_the_year_when_the_day_is_not_enough() {
        const DAY: f64 = 86_400_000.0;
        const START: f64 = 1_783_555_200_000.0; // 2026-07-09
        let labels = |values: &[f64]| -> Vec<String> {
            let more = detail(values, Semantic::Timestamp, 0.0, true);
            values
                .iter()
                .map(|v| label_with(*v, Semantic::Timestamp, more))
                .collect()
        };
        assert_eq!(labels(&[START, START + DAY]), ["07-09", "07-10"]);
        assert_eq!(
            labels(&[START, START + DAY / 4.0]),
            ["07-09 00:00", "07-09 06:00"]
        );
        assert_eq!(
            labels(&[START, START + 500.0 * DAY]),
            ["2026-07-09", "2027-11-21"]
        );
        assert_eq!(
            labels(&[START, START + 1500.0]),
            ["07-09 00:00:00", "07-09 00:00:01"]
        );
        assert_eq!(civil_date(951_782_400_000.0), (2000, 2, 29));
        assert_eq!(civil_date(-1.0), (1969, 12, 31));
    }
}
