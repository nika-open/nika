// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The part of a candidate a host could run when the candidate as a whole needs an effect a
//! rehearsal denies (a model, the network, a process, an MCP server, a person, a nested
//! workflow): the tasks that depend on none of the tasks needing one. It rides the report of the
//! whole candidate ([`super::RehearsalReport::partial`]) and is data for a reader: the behavioural
//! judge never reads it, a part that passed discharges nothing a whole rehearsal discharges, and
//! it declares no output as written. A failure held against the candidate is the report's own
//! [`super::Rehearsal::Failed`], with its task, code and message.

/// Every task of a candidate, in its order, in one of two lists.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Partial {
    /// The tasks the run of the part settled, the one the report names as failed included.
    pub rehearsed: Vec<String>,
    /// The others, each with why: it needs a denied effect or depends on a task that does, it was
    /// skipped or not reached, or it stopped for a reason not held against the candidate.
    pub not_rehearsed: Vec<(String, String)>,
    /// What stopped the run of the part, in one sentence for a person: the file and its line when
    /// they are known, the task and what it could not do, or the bound that ended the run.
    pub stopped: Option<String>,
}

impl Partial {
    /// The tasks `rehearsed`, and the others with why.
    #[must_use]
    pub fn new(rehearsed: Vec<String>, not_rehearsed: Vec<(String, String)>) -> Self {
        Self {
            rehearsed,
            not_rehearsed,
            stopped: None,
        }
    }

    /// The same lists with what `stopped` the run, when something did.
    #[must_use]
    pub fn with_stopped(mut self, stopped: Option<String>) -> Self {
        self.stopped = stopped;
        self
    }
}

/// What a failure with `code` says to a person: `message` without the tool and the code it opens
/// with, which the report keeps beside it, and a text jq quotes as the text itself.
#[must_use]
pub fn plain(code: &str, message: &str) -> String {
    let opening = format!("{code} · ");
    let said = message
        .rsplit_once(&opening)
        .map_or(message, |(_, said)| said);
    let said = said.strip_prefix("jq runtime error: ").unwrap_or(said);
    serde_json::from_str(said).unwrap_or_else(|_| said.to_owned())
}

#[cfg(test)]
mod tests {
    use super::plain;

    #[test]
    fn a_failure_is_read_without_its_tool_its_code_and_its_quotes() {
        let code = "NIKA-BUILTIN-JQ-001";
        let told = |said: &str| format!("tool `nika:jq` reported an error: {code} · {said}");
        for (message, read) in [
            (
                told(r#"jq runtime error: cannot parse "N/A" as JSON"#),
                r#"cannot parse "N/A" as JSON"#,
            ),
            (
                told(r#"jq runtime error: "order \"A-2\" has no amount""#),
                r#"order "A-2" has no amount"#,
            ),
            (
                told("the program emitted NO value"),
                "the program emitted NO value",
            ),
            (
                "the binding `rows` holds no field".to_owned(),
                "the binding `rows` holds no field",
            ),
        ] {
            assert_eq!(plain(code, &message), read);
        }
    }
}
