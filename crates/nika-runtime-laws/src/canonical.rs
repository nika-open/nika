// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The one canonical digest of the run's records: RFC 8785 bytes under
//! blake3, numbers folded first. The resume identity, the approval ticket and
//! the declassify receipt all hash through it.

use serde_json::Value;

/// Private-use sentinel bracketing the marker vocabulary below — a real
/// workflow string colliding with a marker requires deliberately crafted
/// `U+F8FF` data (documented, adversarial-self-harm class).
pub const MARK: char = '\u{f8ff}';

/// JCS-canonicalize (numbers pre-folded to tagged literals) then blake3.
#[must_use]
pub fn jcs_blake3(payload: &Value) -> Option<String> {
    let folded = fold_numbers(payload);
    let bytes = serde_json_canonicalizer::to_vec(&folded).ok()?;
    Some(blake3::hash(&bytes).to_hex().to_string())
}

/// Replace every JSON number with a tagged string of its `serde_json`
/// literal — full int64/float fidelity under JCS (RFC 8785 alone
/// serializes numbers as ES6 doubles: two int64s beyond 2^53 would
/// canonicalize identically and could WRONG-SKIP · the one unforgivable
/// failure mode).
#[must_use]
pub fn fold_numbers(value: &Value) -> Value {
    match value {
        Value::Number(n) => Value::String(format!("{MARK}num:{n}{MARK}")),
        Value::Array(items) => Value::Array(items.iter().map(fold_numbers).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), fold_numbers(v)))
                .collect(),
        ),
        scalar => scalar.clone(),
    }
}
