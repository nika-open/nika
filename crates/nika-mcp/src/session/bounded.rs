// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A server-chosen value quoted into a message.

use nika_kernel::ai::text::invisible;
use serde_json::Value;

/// A server-chosen value quoted into a message: JSON-encoded and bounded, so
/// it can neither pose as our own words nor flood the model's context. JSON
/// escapes the C0 controls; every other control (DEL, C1) and every invisible
/// character (a direction override, a zero-width character, a tag) is written
/// as its `\u{…}` escape too, so a quoted value cannot steer a terminal,
/// forge a row or reorder what the reader sees.
pub(crate) fn bounded(value: &Value) -> String {
    use std::fmt::Write as _;
    let mut text = String::new();
    for c in value.to_string().chars() {
        if c.is_control() || invisible(c) {
            // Writing to a String cannot fail.
            let _ = write!(text, "\\u{{{:x}}}", u32::from(c));
        } else {
            text.push(c);
        }
    }
    if text.chars().count() > 64 {
        format!("{}…", text.chars().take(64).collect::<String>())
    } else {
        text
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    /// `bounded` escapes every control and invisible character a JSON string
    /// keeps raw (DEL, C1, a direction override, a zero-width space), and C0
    /// as JSON does: a quoted value never carries one raw.
    #[test]
    fn a_bounded_value_carries_no_raw_control_or_invisible_character() {
        let quoted = bounded(&Value::String(
            "a\u{1b}]52\u{7}b\u{7f}c\u{9b}d\u{202e}e\u{200b}f".to_owned(),
        ));
        assert_eq!(
            quoted,
            "\"a\\u001b]52\\u0007b\\u{7f}c\\u{9b}d\\u{202e}e\\u{200b}f\""
        );
        assert!(
            !quoted.chars().any(|c| c.is_control() || invisible(c)),
            "{quoted}"
        );
    }
}
