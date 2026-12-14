// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! A creation's complete replacement request (`intent.clarification`): which answer replaces the
//! request, and the request it then is. In this crate the deterministic door ([`crate::compile`]),
//! its money reading and record (`admitted`), the source-basis judge and a native record's
//! answered paths read it here. Outside it, the seats' door (`nika-compile-cognition`, before it
//! picks a door) and the hosts' `reading::clarified` (`nika-onboard`, by which the CLI and the
//! Session key a round) apply the same predicate through the public [`crate::literal_answer`].
//! A semantic record's answer round (`doors::semantic_round` here, `semantic_replayed` in the
//! seats' door) and the rehearsal's stated paths keep a looser reading of their own; each runs
//! only with an answer this law admitted: a semantic round after the caller check binds the
//! answer to the one its record was read with, the rehearsal over a candidate the door produced
//! under this law. A revision's change is never replaced.

use serde_json::Value;

use crate::types::Input;
use crate::{CompileOutcome, CompileRequest, QuestionType};

/// The question a creation's complete replacement request answers.
const KEY: &str = "intent.clarification";

/// An answer to the replacement question that is no nonempty JSON string: it replaces nothing.
pub(crate) struct Malformed;

/// The words a creation's replacement answer states, as written: a JSON string that is not
/// blank, under the answer law of every literal ([`crate::literal_answer`], which refuses an
/// expression island). `Ok(None)` when the request states no replacement or is a revision. A
/// literal the answer law refuses is stated on `out`.
///
/// # Errors
/// [`Malformed`] when the answer is not a nonempty JSON string.
pub(crate) fn stated(
    request: &CompileRequest,
    out: &mut CompileOutcome,
) -> Result<Option<String>, Malformed> {
    let (Input::Create(_), Some(raw)) = (&request.input, request.answers.get(KEY)) else {
        return Ok(None);
    };
    match crate::literal_answer(Some(raw), KEY, out) {
        Some(Value::String(text)) if !text.trim().is_empty() => Ok(Some(text)),
        _ => Err(Malformed),
    }
}

/// The request a creation's replacement answer makes: the answer's words ([`stated`]) as its
/// whole input, folded as every intent is, the answer consumed, and a monetary span the caller
/// admitted kept only on those very bytes ([`CompileRequest::with_replaced_input`]). `Ok(None)`
/// when the request states no replacement or is a revision.
///
/// # Errors
/// [`Malformed`] when the answer is not a nonempty JSON string.
pub(crate) fn replacement(
    request: &CompileRequest,
    out: &mut CompileOutcome,
) -> Result<Option<CompileRequest>, Malformed> {
    let Some(text) = stated(request, out)? else {
        return Ok(None);
    };
    let mut replaced = request.clone();
    replaced.answers.remove(KEY);
    let folded = crate::lexicon::fold_apostrophes(&text);
    Ok(Some(replaced.with_replaced_input(folded)))
}

/// Ask for the replacement again, in the words of the seats' door: the answer replaced nothing.
pub(crate) fn ask(out: &mut CompileOutcome) {
    crate::question(
        out,
        KEY,
        "Supply a complete replacement request as a nonempty JSON string, including every operation still requested. This explicitly replaces the earlier intent.",
        QuestionType::Text,
    );
}
