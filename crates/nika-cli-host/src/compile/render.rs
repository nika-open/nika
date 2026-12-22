// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use super::next::{self, Door, ModelAnswer, Talk, Unread};
use crate::output::{VerbOutput, exit};
use nika_onboard::compile::{
    COMPILE_WIRE_VERSION, CompileOutcome, CompileStatus, outcome_document,
};
use serde_json::json;
use std::fmt::Write as _;

pub(super) fn listing(json_output: bool) -> VerbOutput {
    let mut names = nika_pack::template_names();
    names.push("hello".to_owned());
    names.sort();
    names.dedup();
    VerbOutput::ok(if json_output {
        json!({"compile_version":COMPILE_WIRE_VERSION,"skeletons":names}).to_string()
    } else {
        format!(
            "exact skeletons · {}\nPreview: nika compile <slug> · write: nika compile <slug> <file>.nika",
            names.join(" · ")
        )
    })
}

pub(super) fn failure(code: &str, message: &str, exit: u8, json_output: bool) -> VerbOutput {
    VerbOutput {
        code: exit,
        text: if json_output {
            json!({"compile_version":COMPILE_WIRE_VERSION,"error":{"code":code,"message":message}})
                .to_string()
        } else {
            message.to_owned()
        },
    }
}

/// Where the authoring authority stopped the compile, when it refused a request: the stop is
/// stated, never a silent reduction (the receipt holds the whole account).
fn authority_stop(out: &CompileOutcome) -> Option<String> {
    let account = &out.provenance.authoring.as_ref()?.backend.as_ref()?["authority"];
    let invocations = account["invocations"]["refused"].as_u64().unwrap_or(0);
    let requests = account["http_requests"]["refused"].as_u64();
    // Two units, never summed: an invocation refused sent nothing, a request refused was one of
    // an admitted invocation's own; a harness's requests are unknown, never zero.
    (invocations > 0 || requests.is_some_and(|n| n > 0)).then(|| {
        let requests = requests.map_or_else(
            || "HTTP requests unknown".to_owned(),
            |n| format!("{n} HTTP request(s)"),
        );
        format!(
            "authority · {} authoring request(s) authorized · refused before sending: {invocations} invocation(s), {requests} · authorize more with --authoring-max-calls\n",
            account["max_calls"]
        )
    })
}

/// What this invocation did with the intent's records beside the working directory: its plan
/// record, and the verdicts kept that rejected its bytes in earlier rounds.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Notes<'a> {
    pub(super) plan: Option<&'a super::sidecar::Note>,
    pub(super) declined: Option<&'a super::sidecar::Declined>,
    /// What the write did to the `.gitignore` beside the workflow (#2286).
    pub(super) ignore: Option<&'a nika_onboard::project_file::TraceIgnore>,
}

pub(super) fn outcome(
    out: &CompileOutcome,
    written: Option<&str>,
    existing: Option<&str>,
    notes: Notes<'_>,
    door: &Door<'_>,
) -> VerbOutput {
    use super::sidecar::{Declined, Note};
    // FILE is the existing authoring/validation finding class (2); trace's
    // INCOMPLETE (5) judges an unfinished journal, not authoring questions.
    let code = if out.status == CompileStatus::Ready {
        exit::OK
    } else {
        exit::FILE
    };
    let unread = Unread::of(out, door);
    let text = if door.args.json {
        // The core owns the machine document every transport prints. Only this
        // adapter materializes files, so `written` is the one fact it adds.
        let mut document = outcome_document(out);
        if let Some(object) = document.as_object_mut() {
            object.insert("written".to_owned(), json!(written));
            // #2286 · every other file this compile wrote or changed, always present: an
            // empty list says nothing else was touched.
            object.insert("also_written".to_owned(), also_written(notes.ignore));
            // The caller-named destination this compile left as it was (R4 A6): never this
            // round's output, never judged a workflow.
            if let Some(path) = existing {
                object.insert("existing_destination".to_owned(), json!(path));
            }
            // #2564 · the next action of a sentence nobody read, the one the screen ends on.
            if let Some(unread) = &unread {
                object.insert("next_action".to_owned(), unread.document());
            }
            // A recorded, replayed or removed plan is already the core's fact (`provenance.plan`,
            // `decision.route`, the `verify_held` finding); only a failure to record or to
            // remove the record is this adapter's own.
            if let Some(Note::Failed { path, error } | Note::Unremoved { path, error }) = notes.plan
            {
                object.insert(
                    "plan_record_error".to_owned(),
                    json!({"path": path.display().to_string(), "message": error}),
                );
            }
            // A verdict carried from an earlier round is the core's fact (`carried` on its
            // attempt); only a failure to keep this round's rejections is this adapter's own.
            if let Some(Declined::Failed { path, error }) = notes.declined {
                object.insert(
                    "declined_record_error".to_owned(),
                    json!({"path": path.display().to_string(), "message": error}),
                );
            }
        }
        document.to_string()
    } else {
        human(out, (written, existing), notes, (door, unread.as_ref()))
    };
    VerbOutput { text, code }
}

/// The `.gitignore` a write created or completed, as `also_written` names it: its path, the
/// change (`created` · `appended`) and the entries it now holds.
fn also_written(ignore: Option<&nika_onboard::project_file::TraceIgnore>) -> serde_json::Value {
    use nika_onboard::project_file::{TRACE_IGNORE_ENTRIES, TraceIgnore};
    let entry = |path: &str, change: &str| json!({"path": path, "change": change, "entries": TRACE_IGNORE_ENTRIES});
    match ignore {
        Some(TraceIgnore::Created(path)) => json!([entry(path, "created")]),
        Some(TraceIgnore::Appended(path)) => json!([entry(path, "appended")]),
        _ => json!([]),
    }
}

/// The one human line for a `.gitignore` the write created or completed; none when it already
/// held the entries.
fn ignore_line(ignore: Option<&nika_onboard::project_file::TraceIgnore>) -> Option<String> {
    use nika_onboard::project_file::{TRACE_IGNORE_ENTRIES, TraceIgnore};
    let entries = TRACE_IGNORE_ENTRIES.join(", ");
    match ignore? {
        TraceIgnore::Created(path) => Some(format!("created {path} · it ignores {entries}")),
        TraceIgnore::Appended(path) => Some(format!("added {entries} to {path}")),
        _ => None,
    }
}

/// The human reading of an outcome: its status, what is asked and found, the plan record, then
/// the file written or the candidate, what the authoring used, and one next action.
fn human(
    out: &CompileOutcome,
    (written, existing): (Option<&str>, Option<&str>),
    notes: Notes<'_>,
    (door, unread): (&Door<'_>, Option<&Unread>),
) -> String {
    let status = out.status.word();
    let answer = ModelAnswer::of(out, door).filter(|_| unread.is_none());
    let mut text = if out.check_preview.is_some() {
        format!("Compile {status} · source-only Check preview; Run checks its environment again.\n")
    } else {
        format!("Compile {status} · no workflow was written\n")
    };
    let reworded = unread.is_some() || next::reworded(out, door);
    question_lines(&mut text, out, reworded, answer.as_ref());
    finding_lines(&mut text, out, unread.is_some());
    let stop = authority_stop(out);
    text.push_str(stop.as_deref().unwrap_or_default());
    note_lines(&mut text, notes);
    if let Some(path) = existing {
        let _ = writeln!(
            text,
            "existing destination remains at {path}; this compile did not write or remove it"
        );
    }
    if let Some(line) = super::rehearsed::line(out) {
        text.push_str(&line);
    }
    let used = next::used(out).unwrap_or_default();
    if let Some(dest) = written {
        let _ = writeln!(text, "wrote {dest}");
        if let Some(line) = ignore_line(notes.ignore) {
            let _ = writeln!(text, "{line}");
        }
        let _ = write!(text, "{used}{}", next::after_write(out, dest, door));
    } else if let Some(unread) = unread {
        let _ = write!(text, "{used}{}", unread.screen());
    } else {
        if let Some(candidate) = &out.candidate {
            let _ = writeln!(text, "\n{candidate}");
        }
        // An authority stop already names the flag that lets the compile go on.
        let last = next::closing(out, door, answer.as_ref()).filter(|_| stop.is_none());
        let _ = write!(text, "{used}{}", last.unwrap_or_default());
    }
    text
}

/// Every question with the answer it takes, by example. The model question proposes one, says
/// where the task data goes with it and what it costs. Asking for the whole request again is no
/// question when the last line says what to do instead (`reworded`).
fn question_lines(
    text: &mut String,
    out: &CompileOutcome,
    reworded: bool,
    answer: Option<&ModelAnswer>,
) {
    for q in &out.questions {
        if reworded && next::asks_again(&q.key) {
            continue;
        }
        let _ = writeln!(text, "? {} · {}", q.key, q.label);
        let lines = if let Some(answer) = answer.filter(|_| q.key == next::MODEL) {
            &answer.lines
        } else {
            let _ = writeln!(text, "  {}", q.why);
            &next::example(q)
        };
        for line in lines {
            let _ = writeln!(text, "  {line}");
        }
    }
}

/// Every finding a person acts on. The clauses of a sentence that goes whole to a model, and the
/// rounds of an authoring conversation that ended well, stay in `--json`; a conversation that
/// failed shows its last refusal, whole.
fn finding_lines(text: &mut String, out: &CompileOutcome, unread: bool) {
    let talk = Talk::of(out);
    for d in &out.diagnostics {
        if unread && next::clause(out, d) {
            continue;
        }
        match &talk {
            Talk::Settled if next::journal(d) => {}
            Talk::Refused(last) if next::journal(d) => text.push_str(last),
            _ => {
                let _ = writeln!(
                    text,
                    "{} · {} · {}",
                    d.kind.word(),
                    d.target,
                    next::message(d)
                );
            }
        }
    }
}

/// What this invocation did with the intent's records, one line each: its plan record, then the
/// verdicts kept that rejected its bytes in earlier rounds.
fn note_lines(text: &mut String, notes: Notes<'_>) {
    use super::sidecar::{Declined, Note};
    match notes.plan {
        Some(Note::Recorded(path)) => {
            let _ = writeln!(
                text,
                "recorded plan · {} · an --answer round replays it with no authoring call; a judge it asks makes its own calls (--fresh re-reads)",
                path.display()
            );
        }
        Some(Note::Replayed(path)) => {
            let _ = writeln!(
                text,
                "replayed plan · {} · no authoring call; a judge this round asks makes its own calls (--fresh re-reads)",
                path.display()
            );
        }
        Some(Note::Failed { path, error }) => {
            let _ = writeln!(text, "plan not recorded · {} · {error}", path.display());
        }
        Some(Note::Removed(path)) => {
            let _ = writeln!(
                text,
                "plan record removed · {} · its judge did not accept the candidate: no later round replays it, the next compile authors again",
                path.display()
            );
        }
        Some(Note::Unremoved { path, error }) => {
            let _ = writeln!(
                text,
                "plan record not removed · {} · {error} · a later --answer round would replay the candidate its judge did not accept: remove the file, or compile with --fresh",
                path.display()
            );
        }
        None => {}
    }
    match notes.declined {
        Some(Declined::Carried(path)) => {
            let _ = writeln!(
                text,
                "declined verdicts · {} · its judge rejected these bytes in an earlier round: it was not asked again (--fresh keeps them)",
                path.display()
            );
        }
        Some(Declined::Failed { path, error }) => {
            let _ = writeln!(
                text,
                "declined verdicts not kept · {} · {error} · a later round could ask a judge again on bytes it rejected",
                path.display()
            );
        }
        None => {}
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::super::sidecar::Note;
    use super::super::{CompileCommand, next::Door};
    use crate::output::VerbOutput;
    use clap::Parser as _;
    use nika_onboard::compile::{CompileOutcome, CompileRequest, compile};
    use serde_json::Value;
    use std::path::PathBuf;

    /// What `outcome` renders for `out` on a machine that reaches no model.
    fn rendered(
        out: &CompileOutcome,
        written: Option<&str>,
        notes: super::Notes<'_>,
        json: bool,
    ) -> VerbOutput {
        let mut typed = vec!["compile", INTENT];
        typed.extend(json.then_some("--json"));
        let command = Typed::parse_from(typed).command;
        let door = Door {
            args: &command.args,
            authority: &command.authority,
            request: &CompileRequest::create(INTENT),
            probes: &Vec::new,
            ask: &|_| super::next::Reach::default(),
        };
        super::outcome(out, written, None, notes, &door)
    }

    const INTENT: &str = "Read ./a.md and do something clever with it, then write ./b.md";

    #[derive(clap::Parser)]
    struct Typed {
        #[command(flatten)]
        command: CompileCommand,
    }

    /// The lines of `text` that name the plan record.
    fn record_lines(text: &str) -> Vec<&str> {
        text.lines()
            .filter(|line| line.starts_with("plan "))
            .collect()
    }

    /// A record removed after its candidate was held is named in words, and the machine document
    /// adds nothing (the `verify_held` finding is the core's); a record that could not be removed
    /// is named in both, the error with it.
    #[test]
    fn a_removed_or_unremovable_record_is_named() {
        let out = compile(&CompileRequest::create(INTENT)).expect("compiles");
        let path = PathBuf::from(".nika/compile/abc.plan.json");
        let removed = Note::Removed(path.clone());
        let plan = |note| super::Notes {
            plan: Some(note),
            declined: None,
            ignore: None,
        };
        let human = rendered(&out, None, plan(&removed), false);
        assert_eq!(
            record_lines(&human.text),
            [
                "plan record removed · .nika/compile/abc.plan.json · its judge did not accept the candidate: no later round replays it, the next compile authors again"
            ]
        );
        let machine = rendered(&out, None, plan(&removed), true);
        let doc: Value = serde_json::from_str(&machine.text).expect("a document");
        assert_eq!(doc.get("plan_record_error"), None);
        let error = "Operation not permitted (os error 1)".to_owned();
        let unremoved = Note::Unremoved { path, error };
        let human = rendered(&out, None, plan(&unremoved), false);
        assert_eq!(
            record_lines(&human.text),
            [
                "plan record not removed · .nika/compile/abc.plan.json · Operation not permitted (os error 1) · a later --answer round would replay the candidate its judge did not accept: remove the file, or compile with --fresh"
            ]
        );
        let machine = rendered(&out, None, plan(&unremoved), true);
        let doc: Value = serde_json::from_str(&machine.text).expect("a document");
        assert_eq!(
            doc["plan_record_error"],
            serde_json::json!({"path": ".nika/compile/abc.plan.json",
                "message": "Operation not permitted (os error 1)"})
        );
        assert_eq!((human.code, machine.code), (2, 2));
    }

    /// #2286 · a write that created or completed the `.gitignore` beside the workflow says so
    /// between `wrote` and `next`; one that found it covering adds no line.
    #[test]
    fn the_gitignore_a_write_touched_is_named_in_words() {
        use nika_onboard::project_file::TraceIgnore;
        let out = compile(&CompileRequest::create(INTENT)).expect("compiles");
        let with = |ignore| super::Notes {
            plan: None,
            declined: None,
            ignore: Some(ignore),
        };
        let lines = |ignore| {
            let text = rendered(&out, Some("x.nika"), with(ignore), false).text;
            text.lines()
                .skip_while(|line| !line.starts_with("wrote "))
                .take(3)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        let appended = TraceIgnore::Appended("./.gitignore".to_owned());
        let covered = TraceIgnore::Covered;
        assert_eq!(
            lines(&appended),
            [
                "wrote x.nika",
                "added .nika/traces/, .nika/quarantine/, .nika/originals/, .nika/serve.token, .nika/serve/ to ./.gitignore",
                "next · nika run x.nika",
            ]
        );
        assert_eq!(lines(&covered), ["wrote x.nika", "next · nika run x.nika"]);
    }

    /// The lines of `text` that name the kept rejections.
    fn declined_lines(text: &str) -> Vec<&str> {
        text.lines()
            .filter(|line| line.starts_with("declined verdicts"))
            .collect()
    }

    /// A verdict kept from an earlier round that decided this round's bytes is named in words,
    /// and the machine document adds nothing (the attempt's `carried` is the core's); rejections
    /// that could not be kept are named in both, the error with them.
    #[test]
    fn a_carried_rejection_or_one_that_could_not_be_kept_is_named() {
        use super::super::sidecar::Declined;
        let out = compile(&CompileRequest::create(INTENT)).expect("compiles");
        let path = PathBuf::from(".nika/compile/abc.declined.json");
        let notes = |declined| super::Notes {
            plan: None,
            declined: Some(declined),
            ignore: None,
        };
        let carried = Declined::Carried(path.clone());
        let human = rendered(&out, None, notes(&carried), false);
        assert_eq!(
            declined_lines(&human.text),
            [
                "declined verdicts · .nika/compile/abc.declined.json · its judge rejected these bytes in an earlier round: it was not asked again (--fresh keeps them)"
            ]
        );
        let machine = rendered(&out, None, notes(&carried), true);
        let doc: Value = serde_json::from_str(&machine.text).expect("a document");
        assert_eq!(doc.get("declined_record_error"), None);
        let error = "Permission denied (os error 13)".to_owned();
        let failed = Declined::Failed { path, error };
        let human = rendered(&out, None, notes(&failed), false);
        assert_eq!(
            declined_lines(&human.text),
            [
                "declined verdicts not kept · .nika/compile/abc.declined.json · Permission denied (os error 13) · a later round could ask a judge again on bytes it rejected"
            ]
        );
        let machine = rendered(&out, None, notes(&failed), true);
        let doc: Value = serde_json::from_str(&machine.text).expect("a document");
        assert_eq!(
            doc["declined_record_error"],
            serde_json::json!({"path": ".nika/compile/abc.declined.json",
                "message": "Permission denied (os error 13)"})
        );
        // Neither note: no line, no field.
        let quiet = rendered(&out, None, super::Notes::default(), false);
        assert_eq!(declined_lines(&quiet.text), Vec::<&str>::new());
        assert_eq!((human.code, machine.code, quiet.code), (2, 2, 2));
    }
}
