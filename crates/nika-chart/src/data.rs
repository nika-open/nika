// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! Row model + extraction. Vec-of-BTreeMap keeps field order canonical and
//! iteration deterministic (`HashMap` is clippy-banned crate-wide).

use std::collections::BTreeMap;

use crate::error::ChartError;
use crate::fmt;
use crate::spec::{Channel, Semantic};

/// A cell value. Numbers are f64 (validated finite at extraction).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Value {
    Num(f64),
    Str(String),
}

/// One data row · field → value.
pub type Row = BTreeMap<String, Value>;

/// Convenience row constructor for tests/demos.
#[must_use]
pub fn row(pairs: &[(&str, Value)]) -> Row {
    let mut r = Row::new();
    for (k, v) in pairs {
        r.insert((*k).to_owned(), v.clone());
    }
    r
}

/// Extract a numeric column in row order · rejects missing/typed/non-finite.
/// # Errors
/// Typed [`crate::error::ChartError`] (`NIKA-BUILTIN-CHART-*`) on invalid spec or data.
pub fn numeric_column(rows: &[Row], field: &str) -> Result<Vec<f64>, ChartError> {
    let mut out = Vec::with_capacity(rows.len());
    for (i, r) in rows.iter().enumerate() {
        match r.get(field) {
            None => {
                return Err(ChartError::UnknownField {
                    field: field.to_owned(),
                });
            }
            Some(Value::Str(_)) => {
                return Err(ChartError::TypeMismatch {
                    field: field.to_owned(),
                    row: i,
                });
            }
            Some(Value::Num(v)) => {
                if !v.is_finite() {
                    return Err(ChartError::NonFinite {
                        field: field.to_owned(),
                        row: i,
                    });
                }
                out.push(*v);
            }
        }
    }
    Ok(out)
}

/// Refuse a `timestamp` column that holds no epoch milliseconds: dates written as text, and epoch
/// seconds, which read as milliseconds put every row in January 1970 (#2436). Seconds are known
/// by their size: no column of milliseconds stands wholly between 1970-01-02 and 1973-03-03,
/// which the seconds of every date since 1973 do.
pub(crate) fn check_epoch_millis(rows: &[Row], channel: &Channel) -> Result<(), ChartError> {
    if channel.semantic != Semantic::Timestamp {
        return Ok(());
    }
    let field = channel.field.as_str();
    let refuse = |row, found| {
        Err(ChartError::NotEpochMillis {
            field: field.to_owned(),
            row,
            found,
        })
    };
    let text = (rows.iter().enumerate()).find_map(|(row, cells)| match cells.get(field) {
        Some(Value::Str(text)) => Some((row, text)),
        _ => None,
    });
    if let Some((row, text)) = text {
        // `fromdate` reads `2026-01-05T10:00:00Z`: a date alone needs a time, and `2026` or
        // `Jan` is no date.
        let dated = matches!(text.as_bytes(), [_, _, _, _, b'-', _, _, b'-', _, _, ..]);
        let give = match text.len() {
            10 if dated => format!("`(.{field} + \"T00:00:00Z\" | fromdate * 1000)` (`nika:jq`)"),
            _ if dated => format!("`(.{field} | fromdate * 1000)` (`nika:jq`)"),
            _ => "the moment it names as that number".to_owned(),
        };
        return refuse(row, format!("is the text `{text}`: give {give}"));
    }
    let values: Vec<f64> = (rows.iter())
        .filter_map(|cells| match cells.get(field) {
            Some(Value::Num(value)) => Some(*value),
            _ => None,
        })
        .collect();
    let in_seconds = !values.is_empty() && values.iter().all(|v| (1e8..1e11).contains(v));
    match values.first() {
        Some(first) if in_seconds => {
            let day = |millis: f64| {
                let (year, month, day) = fmt::civil_date(millis);
                format!("{year:04}-{month:02}-{day:02}")
            };
            refuse(
                0,
                format!(
                    "is {}: {} read as milliseconds, {} read as seconds — multiply by 1000",
                    fmt::fixed_trim(*first, 0),
                    day(*first),
                    day(*first * 1000.0)
                ),
            )
        }
        _ => Ok(()),
    }
}

/// Extract a string column in row order (numbers are refused — categorical
/// channels demand strings · keeps semantics honest).
/// # Errors
/// Typed [`crate::error::ChartError`] (`NIKA-BUILTIN-CHART-*`) on invalid spec or data.
pub fn string_column(rows: &[Row], field: &str) -> Result<Vec<String>, ChartError> {
    let mut out = Vec::with_capacity(rows.len());
    for (i, r) in rows.iter().enumerate() {
        match r.get(field) {
            None => {
                return Err(ChartError::UnknownField {
                    field: field.to_owned(),
                });
            }
            Some(Value::Num(_)) => {
                return Err(ChartError::TypeMismatch {
                    field: field.to_owned(),
                    row: i,
                });
            }
            Some(Value::Str(s)) => out.push(s.clone()),
        }
    }
    Ok(out)
}

/// Min/max of a finite column (caller guarantees non-empty via compile gate).
#[must_use]
pub fn extent(values: &[f64]) -> Option<(f64, f64)> {
    let first = *values.first()?;
    let mut lo = first;
    let mut hi = first;
    for v in values {
        if *v < lo {
            lo = *v;
        }
        if *v > hi {
            hi = *v;
        }
    }
    Some((lo, hi))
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
    fn rejects_nan() {
        let rows = vec![row(&[("v", Value::Num(f64::NAN))])];
        let e = numeric_column(&rows, "v");
        assert!(matches!(e, Err(ChartError::NonFinite { .. })));
    }

    #[test]
    fn rejects_missing_field() {
        let rows = vec![row(&[("v", Value::Num(1.0))])];
        assert!(matches!(
            numeric_column(&rows, "w"),
            Err(ChartError::UnknownField { .. })
        ));
    }

    #[test]
    fn extent_finds_bounds() {
        assert_eq!(extent(&[3.0, -1.0, 7.5]), Some((-1.0, 7.5)));
    }
}
