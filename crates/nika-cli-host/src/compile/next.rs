// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a compile tells the person to do next, and what its authoring used (#2564, #2565).
//!
//! The screen ends on one next action, ready to paste: the very command typed, with the model
//! that reads the sentence or the answer to the model question. The model named is one this
//! machine reaches today ([`reach`]): nothing is sent off the machine to find out, and no key
//! value is read into a line. A command shown is one that can work: a seat with no ACP speaker is
//! shown with its install line, and a destination that exists leaves its place to a free name.

use super::{AuthoringAuthority, CompileArgs, remains};
use crate::output::sh_word;
use nika_check::{EndpointLocus, ModelEndpoint};
use nika_display::vocab::usd;
use nika_onboard::compile::{
    CompileDiagnostic, CompileOutcome, CompileQuestion, CompileRequest, CompileStatus,
    DiagnosticKind, QuestionType,
};
use nika_providers::probe::ProviderProbe;
use nika_types::access::HarnessRuntime;
use serde_json::{Value, json};
use std::fmt::Write as _;
use std::path::Path;

mod reach;

pub(super) use reach::Reach;
use reach::Reader;

/// The question that replaces the whole request: no answer to it is a next action a person can
/// take, so a sentence nobody read never ends on it.
const CLARIFICATION: &str = "intent.clarification";

/// The question that names the model the workflow runs on.
pub(super) const MODEL: &str = "model";

/// The command line a person typed and what their machine can reach, read only when a next
/// action needs it.
#[derive(Clone, Copy)]
pub(super) struct Door<'a> {
    pub(super) args: &'a CompileArgs,
    pub(super) authority: &'a AuthoringAuthority,
    /// The request compiled, with what the host observed of the files it names: a model named
    /// next is sent the same.
    pub(super) request: &'a CompileRequest,
    /// The provider rows of this machine: presence only.
    pub(super) probes: &'a dyn Fn() -> Vec<ProviderProbe>,
    /// What answers here, over those rows: seats signed in, model servers at an address of this
    /// machine. Bounded, and asked only when a next action needs it.
    pub(super) ask: &'a dyn Fn(Vec<ProviderProbe>) -> Reach,
}

impl<'a> Door<'a> {
    /// The door of a real compile: this machine, read as `nika doctor` reads it.
    pub(super) fn here(
        args: &'a CompileArgs,
        authority: &'a AuthoringAuthority,
        request: &'a CompileRequest,
    ) -> Self {
        Self {
            args,
            authority,
            request,
            probes: &nika_service_execution::access::provider_probes_env,
            ask: &reach::ask,
        }
    }

    /// The command typed, quoted for a shell, with `flag value` added at its end; an answer
    /// already typed to the same question leaves its place to the one added. `--json` is left
    /// out (a person reads the next round), and so is `--fresh` on an answer round, which
    /// replays the plan this round recorded. A destination that exists leaves its place to a free
    /// name ([`Self::kept`]). Every compile flag is named, so a new one cannot be forgotten here;
    /// `--private-authoring-capture` is no part of them, and is typed again by whoever wants it.
    fn again(&self, flag: &str, value: &str) -> String {
        let CompileArgs {
            intent,
            dest,
            output,
            base,
            change,
            answers,
            authoring_model,
            authoring_max_tokens,
            authoring_timeout,
            hot_policy,
            authoring_samples,
            authoring_strategy,
            authoring_repairs,
            authoring_reasoning,
            knowledge,
            knowledge_exclude,
            knowledge_pack,
            no_knowledge,
            decision_model,
            force,
            fresh,
            json: _,
            list: _,
        } = self.args;
        let AuthoringAuthority {
            authoring_max_calls,
        } = self.authority;
        let answering = flag == "--answer";
        let key = |answer: &str| answer.split_once('=').map(|(key, _)| key.to_owned());
        let path = |path: &Option<std::path::PathBuf>| {
            (path.as_ref()).map(|path| path.to_string_lossy().into_owned())
        };
        let kept = self.kept();
        let named = |typed: &Option<String>| match (typed, &kept) {
            (Some(typed), Some((taken, free))) if typed == taken => Some(free.clone()),
            _ => typed.clone(),
        };
        let mut typed: Vec<(&str, Option<String>)> = vec![
            ("--output", named(output)),
            ("--base", base.clone()),
            ("--change", change.clone()),
        ];
        typed.extend(
            (answers.iter())
                .filter(|answer| !answering || key(answer) != key(value))
                .map(|answer| ("--answer", Some(answer.clone()))),
        );
        typed.extend([
            ("--hot-policy", hot_policy.clone()),
            ("--decision-model", decision_model.clone()),
            ("--authoring-model", authoring_model.clone()),
            ("--authoring-strategy", authoring_strategy.clone()),
            ("--authoring-reasoning", authoring_reasoning.clone()),
            ("--authoring-max-tokens", number(*authoring_max_tokens)),
            ("--authoring-timeout", number(*authoring_timeout)),
            ("--authoring-max-calls", number(*authoring_max_calls)),
            ("--authoring-samples", number(*authoring_samples)),
            ("--authoring-repairs", number(*authoring_repairs)),
            ("--knowledge", path(knowledge)),
            ("--knowledge-exclude", knowledge_exclude.clone()),
            ("--knowledge-pack", path(knowledge_pack)),
            (flag, Some(value.to_owned())),
        ]);
        let mut flags: Vec<String> = Vec::new();
        for (name, value) in typed {
            match value {
                // A value that opens with a dash is read as a flag unless it is glued to its own.
                Some(value) if value.starts_with('-') => flags.push(format!("{name}={value}")),
                Some(value) => flags.extend([name.to_owned(), value]),
                None => {}
            }
        }
        let switches = [
            ("--no-knowledge", *no_knowledge),
            ("--force", *force),
            ("--fresh", *fresh && !answering),
        ];
        flags.extend(
            (switches.iter())
                .filter(|(_, on)| *on)
                .map(|(name, _)| (*name).to_owned()),
        );
        let words: Vec<String> = [intent.clone(), named(dest)]
            .into_iter()
            .flatten()
            .collect();
        let line = if words.iter().any(|word| word.starts_with('-')) {
            [flags, vec!["--".to_owned()], words].concat()
        } else {
            [words, flags].concat()
        };
        let quoted: Vec<_> = line.iter().map(|word| sh_word(word)).collect();
        format!("nika compile {}", quoted.join(" "))
    }

    /// The destination typed and a free name beside it, when something is already there and
    /// nothing said to replace it: a compile that would call a model refuses that name first.
    fn kept(&self) -> Option<(String, String)> {
        let taken = (self.args.dest.as_ref().or(self.args.output.as_ref()))
            .filter(|dest| !self.args.force && remains(dest))?;
        let path = Path::new(taken);
        let stem = nika_source::program_stem(path.file_name()?.to_str()?)?;
        let free = (2..100)
            .map(|n| path.with_file_name(format!("{stem}-{n}.nika")))
            .find_map(|free| {
                free.to_str()
                    .filter(|free| !remains(free))
                    .map(str::to_owned)
            })?;
        Some((taken.clone(), free))
    }

    /// Why the command shown writes another name than the one typed.
    fn aside(&self) -> Option<String> {
        self.kept().map(|(taken, free)| {
            format!("{taken} is already there, so the command writes {free}; --force replaces {taken} instead.")
        })
    }

    /// Whether the person wrote a sentence (or a change of a workflow), not one name: a single
    /// unknown word is a slip on a skeleton's name, and the list of names answers it. A script
    /// that puts no space between words has no word to count: text no skeleton could be named by
    /// is a sentence.
    fn sentence(&self) -> bool {
        let intent = self.args.intent.as_deref().unwrap_or_default().trim();
        let name = |word: &str| {
            let longest = nika_pack::template_names().iter().map(String::len).max();
            word.is_ascii() && Some(word.len()) <= longest
        };
        self.args.base.is_some()
            || intent.split_whitespace().nth(1).is_some()
            || !(intent.is_empty() || name(intent))
    }

    fn reach(&self) -> Reach {
        (self.ask)((self.probes)())
    }

    /// What this machine has for `calls`: its keys, and its seats too when the provider of one has
    /// no key set, since a run then goes through a seat that serves it.
    fn reach_for(&self, calls: &[&ModelEndpoint]) -> Reach {
        let probes = (self.probes)();
        let open = |call: &&ModelEndpoint| {
            call.locus == EndpointLocus::Cloud && !reach::keyed(&probes, &call.provider)
        };
        if calls.iter().any(open) {
            (self.ask)(probes)
        } else {
            Reach {
                probes,
                ..Reach::default()
            }
        }
    }
}

fn number<N: ToString>(value: Option<N>) -> Option<String> {
    value.map(|value| value.to_string())
}

/// How to get a model where none is ready.
const GET_ONE: &str = "Set a provider key (for example export DEEPSEEK_API_KEY=…), start a model server on this machine (ollama/<model>), or sign in to an agent application (claude-code/default); nika doctor lists what is ready.";

/// The most other models named beside the one proposed.
const OTHERS: usize = 3;

/// A sentence nobody read, because no authoring model was given: the one next action is to let a
/// model read it.
pub(super) struct Unread {
    /// What was not read, who can read it, what is sent to do so and what else is here.
    said: Vec<String>,
    /// The model to name and the command that names it; `None` when none is ready here.
    model: Option<(String, String)>,
}

impl Unread {
    /// The next action of `out`, when it is a sentence nobody read and no authoring model was
    /// given. A contradiction, a refusal or two triggers for one workflow are the person's, never
    /// this; nor is a change of a workflow in words, which a model reads only over a base saved
    /// with its record.
    pub(super) fn of(out: &CompileOutcome, door: &Door<'_>) -> Option<Self> {
        let theirs = |d: &CompileDiagnostic| {
            matches!(
                d.kind,
                DiagnosticKind::RequiresHuman | DiagnosticKind::Refused
            )
        };
        let unread = door.args.authoring_model.is_none()
            && door.args.base.is_none()
            && out.status == CompileStatus::Incomplete
            && out.provenance.skeleton.is_none()
            && door.sentence()
            && out.diagnostics.iter().any(|d| clause(out, d))
            && !two_triggers(out)
            && !out.diagnostics.iter().any(theirs);
        if !unread {
            return None;
        }
        let said = "I could not read this sentence without a model";
        let reach = door.reach();
        let mut readers = reach.readers().into_iter();
        let Some(Reader { model, who }) = readers.next().or_else(|| reach.unsure()) else {
            let mut said = vec![format!("{said}, and I found none ready here.")];
            said.extend(reach.unready(None));
            said.push(format!(
                "{GET_ONE} Then compile again with --authoring-model and that model."
            ));
            return Some(Self { said, model: None });
        };
        let mut said = vec![
            format!("{said}. {model} can read it, {who}."),
            sent(door.request),
        ];
        let others: Vec<String> = (readers.take(OTHERS))
            .map(|other| format!("{} ({})", other.model, other.who))
            .collect();
        if !others.is_empty() {
            said.push(format!("Also here: {}.", others.join(", ")));
        }
        said.extend(reach.unready(Some(&model)));
        said.extend(door.aside());
        let command = door.again("--authoring-model", &model);
        Some(Self {
            said,
            model: Some((model, command)),
        })
    }

    /// The machine document's `next_action`: what the screen says, as fields a client can show.
    pub(super) fn document(&self) -> Value {
        json!({
            "kind": "authoring_model",
            "message": self.said.join(" "),
            "authoring_model": self.model.as_ref().map(|(model, _)| model),
            "command": self.model.as_ref().map(|(_, command)| command),
        })
    }

    /// The last lines of the screen.
    pub(super) fn screen(&self) -> String {
        let said = self.said.join("\n");
        match &self.model {
            Some((_, command)) => format!("{said}\n  {command}\n"),
            None => format!("{said}\n"),
        }
    }
}

/// What a model is sent, said from the request itself: its words and what the host observed of the
/// files they name ([`super::observe`], `CompileRequest::knowledge`). A file found in a named
/// folder, or elsewhere than written, goes by a name the sentence does not hold: each is named. The
/// verdict on the workflow comes after a trial run on copies of those files, whose texts its judge
/// reads (`trial_shown`, `nika-compile-seats`), so that is said too.
fn sent(request: &CompileRequest) -> String {
    let world = request.knowledge.as_ref().map(|world| &world["observed"]);
    let rows = world.and_then(Value::as_array).map_or(&[][..], |rows| rows);
    let of = |state: fn(&str) -> bool| -> Vec<&Value> {
        (rows.iter())
            .filter(|row| row["state"].as_str().is_some_and(state))
            .collect()
    };
    let names = |rows: &[&Value]| {
        let paths: Vec<&str> = (rows.iter())
            .filter_map(|row| row["path"].as_str())
            .collect();
        paths.join(", ")
    };
    let read = of(|state| state == "observed");
    let listed = of(|state| !matches!(state, "observed" | "absent"));
    let mut text = "What it is sent: this sentence".to_owned();
    if !read.is_empty() {
        let table = |row: &&Value| row["kind"] == json!("csv");
        let shape = match (read.iter().any(table), read.iter().all(table)) {
            (_, true) => "the column names (a CSV's first line)",
            (true, false) => "the column names (a CSV's first line) and the key names",
            (false, false) => "the key names",
        };
        let values = if read.iter().any(|row| row.get("values").is_some()) {
            ", a few short values"
        } else {
            ""
        };
        let _ = write!(
            text,
            " and, from {}, {shape}{values}, the size and the kinds of values",
            names(&read)
        );
    }
    if !listed.is_empty() {
        let _ = write!(text, "; of {}, the name alone", names(&listed));
    }
    text.push_str(". Then, to judge the workflow it wrote, it can be sent the text of the files you name and of what a trial run here writes.");
    text
}

/// How the reader says that a request names two triggers, one more than a workflow has. A model
/// that reads the request keeps the finding (`two_triggers`, `nika-compile`): the person settles it
/// before anything is paid for.
const TWO_TRIGGERS: &str = "the request states two triggers";

fn two_triggers(out: &CompileOutcome) -> bool {
    (out.diagnostics.iter()).any(|d| d.target == "intent" && d.message.starts_with(TWO_TRIGGERS))
}

/// Whether a finding says a clause of the request was not read: it stays in `--json` when the
/// whole request goes to a model. What the reading itself holds unknown (a gate with nothing to
/// hold back) stays on the screen.
pub(super) fn clause(out: &CompileOutcome, d: &CompileDiagnostic) -> bool {
    let unknowns = (out.provenance.plan.as_ref()).and_then(|plan| plan["unknowns"].as_array());
    d.kind == DiagnosticKind::Unknown
        && d.target == "intent"
        && !(unknowns.into_iter().flatten()).any(|unknown| *unknown == json!(d.message))
}

/// The answer proposed to the model question: the authoring model of this very command, else the
/// one this machine can reach, else the shape of one and how to get it.
pub(super) struct ModelAnswer {
    /// The answer to paste and whose model it is, where the task data goes with it, what its
    /// calls cost.
    pub(super) lines: Vec<String>,
    /// The command that answers, when a model is proposed and nothing else is asked.
    command: Option<String>,
}

impl ModelAnswer {
    pub(super) fn of(out: &CompileOutcome, door: &Door<'_>) -> Option<Self> {
        let asked = out.questions.iter().find(|q| q.key == MODEL)?;
        let typed = door.args.authoring_model.as_deref();
        let reach = match typed {
            // A provider's own model is its answer: a seat is asked only where its key is not set.
            Some(author) if !harness(author) => {
                door.reach_for(&[&ModelEndpoint::resolved(String::new(), author.to_owned())])
            }
            _ => door.reach(),
        };
        let own = typed.and_then(|author| reach.runtime(author));
        let whose = if own.is_some() {
            "the model this compile authors with"
        } else {
            "a model this machine reaches"
        };
        let Some(runtime) = own.or_else(|| reach.runner()) else {
            let example = nika_catalog::find_provider("deepseek")
                .map(|row| Value::from(format!("{}/{}", row.id, row.default_model)))?;
            let mut lines = vec![format!(
                "a provider and its model, for example {}",
                answer(&asked.key, &example.to_string())
            )];
            lines.extend(reach.unready(None));
            lines.push(format!("I found no model ready here. {GET_ONE}"));
            return Some(Self {
                lines,
                command: None,
            });
        };
        let model = Value::from(runtime.model.as_str()).to_string();
        let (journey, price) = reach.terms(&runtime);
        let alone = !(out.questions.iter()).any(|q| q.mandatory && q.key != MODEL);
        Some(Self {
            lines: vec![
                format!("{} · {whose}", answer(MODEL, &model)),
                journey,
                price,
            ],
            command: alone.then(|| door.again("--answer", &format!("{MODEL}={model}"))),
        })
    }
}

/// `--answer key=value`, quoted for a shell; `value` is JSON.
fn answer(key: &str, value: &str) -> String {
    format!("--answer {}", sh_word(&format!("{key}={value}")))
}

/// The answer a question takes, by example: each choice it offers, a text in its double quotes,
/// or a value that is a number, true, false or a text.
pub(super) fn example(q: &CompileQuestion) -> Vec<String> {
    match q.answer_type {
        QuestionType::Choice if !q.options.is_empty() => (q.options.iter())
            .map(|offer| {
                let key = Value::from(offer.key.as_str()).to_string();
                format!("{} · {}", answer(&q.key, &key), offer.label)
            })
            .collect(),
        QuestionType::Literal => vec![format!(
            "for example {} (a number, true or false), or {} for a text",
            answer(&q.key, "10"),
            answer(&q.key, "\"your text\"")
        )],
        _ => vec![format!("for example {}", answer(&q.key, "\"your text\""))],
    }
}

fn harness(model: &str) -> bool {
    (model.split_once('/')).is_some_and(|(id, _)| HarnessRuntime::lookup(id).is_some())
}

/// The last line of a compile that wrote nothing: the command that answers the model question,
/// one trigger where the sentence names two, what a call that got no answer needs, the list of names
/// for a name nobody knows, the questions left, or a sentence to say again when a model read it and
/// failed. `None` when the lines above already end on what is missing.
pub(super) fn closing(
    out: &CompileOutcome,
    door: &Door<'_>,
    answer: Option<&ModelAnswer>,
) -> Option<String> {
    if let Some(command) = answer.and_then(|answer| answer.command.as_deref()) {
        let aside = door.aside().map_or_else(String::new, |line| line + "\n");
        return Some(format!("{aside}next · {command}\n"));
    }
    if out.status != CompileStatus::Ready && two_triggers(out) {
        let step = "compile again with one of the two triggers in the sentence, or once for each";
        return Some(format!("next · {step}\n"));
    }
    if out.status == CompileStatus::Ready || out.candidate.is_some() {
        return None;
    }
    if let Some(step) = unanswered(out, door) {
        return Some(format!("next · {step}\n"));
    }
    let reworded = reworded(out, door);
    let asked = (out.questions.iter()).any(|q| q.mandatory && !(reworded && asks_again(&q.key)));
    let line = if door.args.authoring_model.is_none()
        && !door.sentence()
        && out.provenance.skeleton.is_none()
    {
        "Choose an exact skeleton with nika compile --list; no substitute workflow was selected.\n"
    } else if asked {
        "next · answer each question above with its --answer and compile again\n"
    } else if reworded && matches!(Talk::of(out), Talk::Refused(_)) {
        "next · say it in other words, or name another model with --authoring-model\n"
    } else {
        return None;
    };
    Some(line.to_owned())
}

/// How the core says a provider refused the key (`authoring_provider`), before the remedy it names
/// for the Session, which a shell does not have.
const KEY_REFUSED: &str = "refused this connection's key";
const SESSION_REMEDY: &str = "; check it with «";

/// How the kernel's provider error says that the model or the address is not known there (HTTP 404),
/// and that the account or its key has no credit left (HTTP 402, or a quota spent): the same
/// command again gets the same answer.
const NO_SUCH_MODEL: &str = "provider endpoint or model not found";
const UNPAID: [&str; 2] = [
    "provider quota exhausted",
    "the key's spending limit is reached",
];

/// A finding's message as a shell shows it: a refused key without the Session's own remedy, since
/// the last line names one a shell has.
pub(super) fn message(d: &CompileDiagnostic) -> &str {
    if d.message.contains(KEY_REFUSED) {
        d.message.split(SESSION_REMEDY).next().unwrap_or(&d.message)
    } else {
        &d.message
    }
}

/// The one thing to do when the last authoring call got no answer: install or sign in to what the
/// seat lacks, set another key, name a model that is there, pay, or try again. `None` when it was
/// answered, or refused here by the call limit, whose line names its own remedy.
fn unanswered(out: &CompileOutcome, door: &Door<'_>) -> Option<String> {
    let receipt = out.provenance.authoring.as_ref()?;
    let failure = receipt.context.last()?["result"]["failure_kind"].as_str()?;
    if failure == "admission_refused" {
        return None;
    }
    let model = &receipt.model;
    let (id, _) = model.split_once('/')?;
    let said = |words: &str| out.diagnostics.iter().any(|d| d.message.contains(words));
    if let Some(runtime) = HarnessRuntime::lookup(id) {
        let reach = door.reach();
        if let Some(seat) = reach.seats.iter().find(|seat| seat.id == id) {
            if !seat.product_present && !seat.adapter_present {
                return Some(runtime.not_installed.to_owned());
            } else if !seat.adapter_present {
                return Some(runtime.acp_missing());
            } else if !seat.signed_in && !reach.unchecked.iter().any(|(id, _)| *id == seat.id) {
                return Some(runtime.not_signed_in());
            }
        }
    } else if said(NO_SUCH_MODEL) {
        return Some(format!(
            "{id} knows no {model}: name one it serves with --authoring-model (nika catalog lists the models Nika knows)"
        ));
    } else if UNPAID.iter().any(|words| said(words)) {
        return Some(format!(
            "the {id} account refuses this call for payment: add credit or raise its limit, or name another model with --authoring-model"
        ));
    } else if said(KEY_REFUSED) {
        let probes = (door.probes)();
        if let Some(probe) = probes.iter().find(|probe| probe.id == id) {
            let var = probe.key_vars.first().unwrap_or(&probe.fix_var);
            return Some(format!(
                "put a key {id} accepts in {var} and run the same command again, or name another model with --authoring-model"
            ));
        }
    }
    Some(
        "run the same command again; if it fails again, name another model with --authoring-model"
            .to_owned(),
    )
}

/// Whether a model was given the sentence and it is still not read: asking for the whole request
/// again under a question's key is then no news, nor is it when the last line says to keep one
/// trigger of two. A contradiction stays the person's to settle.
pub(super) fn reworded(out: &CompileOutcome, door: &Door<'_>) -> bool {
    two_triggers(out)
        || door.args.authoring_model.is_some()
            && door.sentence()
            && !(out.diagnostics.iter()).any(|d| d.kind == DiagnosticKind::RequiresHuman)
}

/// The lines after `wrote`: where the task data of its model steps goes unless this machine keeps
/// it, then the run, or the check first when the file says data can leave this machine, because
/// the check is where a person reads all that leaves. An endpoint the person moved and the seat a
/// run takes for a provider with no key are known here and not to the check, which reads the file
/// alone.
pub(super) fn after_write(out: &CompileOutcome, dest: &str, door: &Door<'_>) -> String {
    let path = if dest.starts_with('-') {
        format!("./{dest}")
    } else {
        dest.to_owned()
    };
    let path = sh_word(&path);
    let journey = (out.check_preview.as_ref()).map(|preview| &preview.report.data_journey);
    let mut text = String::new();
    let calls: Vec<&ModelEndpoint> = (journey.into_iter())
        .flat_map(|journey| &journey.model_endpoints)
        .filter(|call| call.seat.is_none())
        .collect();
    if !calls.is_empty() {
        let reach = door.reach_for(&calls);
        for call in calls {
            let agent = out
                .candidate
                .as_deref()
                .is_some_and(|c| agent(c, &call.task));
            let (words, here) = reach.journey(call, agent);
            if !here && !text.contains(&words) {
                let _ = writeln!(text, "{words}");
            }
        }
    }
    if journey.is_some_and(nika_display::journey_leaves) {
        if text.is_empty() {
            text.push_str(
                "this workflow can send data off this machine: the check names what and where\n",
            );
        }
        let _ = write!(text, "next · nika check {path}\nthen · nika run {path}\n");
    } else {
        let _ = writeln!(text, "next · nika run {path}");
    }
    text
}

/// Whether the task `id` of `source` is an agent's loop: a seat that answers no `infer:` step can
/// still drive one.
fn agent(source: &str, id: &str) -> bool {
    use nika_schema::{FileId, ParseMode, raw::RawAction};
    let parsed = nika_schema::parse(source, FileId::new(0), ParseMode::Strict);
    parsed.is_ok_and(|workflow| {
        (workflow.tasks.iter().map(|task| &task.value))
            .any(|task| task.id.value == id && matches!(task.action, RawAction::Agent(_)))
    })
}

/// How a seat says that its program did not start.
const NOT_STARTED: &str = "cannot spawn `";

/// What the authoring used: the calls that left, the tokens its provider reported and their list
/// price. `unpriced` where the catalogue holds no price, on a seat (its own plan) and on an endpoint
/// the person put in the provider's place; a total one call left out is said to be partial.
pub(super) fn used(out: &CompileOutcome) -> Option<String> {
    let receipt = out.provenance.authoring.as_ref()?;
    let backend = |key: &str| {
        (receipt.backend.as_ref())
            .and_then(|backend| backend.get(key))
            .unwrap_or(&Value::Null)
    };
    // The receipt counts a call the limit refused here; the authority counts what was handed to
    // the seat, and a seat whose program did not start was sent nothing.
    let started = !(out.diagnostics.iter()).any(|d| d.message.contains(NOT_STARTED));
    let calls = match backend("authority")["invocations"]["sent"]
        .as_u64()
        .unwrap_or_else(|| receipt.calls.into())
    {
        0 => return None,
        1 if !started => return None,
        1 => "1 call".to_owned(),
        n => format!("{n} calls"),
    };
    let whole = *backend("usage_complete") != json!(false);
    let tokens = receipt.input_tokens.zip(receipt.output_tokens);
    let said = match tokens {
        Some((input, output)) => format!(
            "{}{} input + {} output tokens",
            if whole { "" } else { "at least " },
            grouped(input),
            grouped(output)
        ),
        None => "tokens not reported".to_owned(),
    };
    let vendor =
        *backend("kind") == json!("direct_api") && *backend("base_url_overridden") == json!(false);
    let price = nika_catalog::find_pricing_for(&receipt.model).filter(|_| vendor && whole);
    let cost = price.zip(tokens).map_or_else(
        || "unpriced".to_owned(),
        |(price, (input, output))| {
            // Token counts stay far below 2^53: exact in an f64.
            #[allow(clippy::cast_precision_loss)]
            let (input, output) = (input as f64, output as f64);
            let paid = input * price.input_per_million + output * price.output_per_million;
            format!("about ${} at list price", usd(paid / 1_000_000.0))
        },
    );
    Some(format!(
        "authoring · {} · {calls} · {said} · {cost}\n",
        receipt.model
    ))
}

/// `41230` as `41,230`.
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// The most messages of a refused round the screen shows.
const SHOWN: usize = 5;

/// How the screen tells the authoring conversation, whose whole journal stays in `--json`.
pub(super) enum Talk {
    /// It ended on an accepted candidate: the rounds refused on the way are not news.
    Settled,
    /// It ended on none: the last refusal, each message whole.
    Refused(String),
    /// It recorded no refusal (a failed call, an unread answer): its journal line says why.
    Other,
}

impl Talk {
    pub(super) fn of(out: &CompileOutcome) -> Self {
        let native = (out.provenance.decision.as_ref()).map(|decision| &decision["native"]);
        if out.status == CompileStatus::Ready
            || native.is_some_and(|native| native["accepted"] == json!(true))
        {
            return Self::Settled;
        }
        let rounds = native.and_then(|native| native["rounds"].as_array());
        let refused = (rounds.into_iter().flatten().rev()).find_map(|round| {
            let messages: Vec<&str> = (round["diagnostics"].as_array()?.iter())
                .filter_map(|d| d["message"].as_str())
                .collect();
            (!messages.is_empty()).then_some((round["round"].as_u64(), messages))
        });
        let Some((round, messages)) = refused else {
            return Self::Other;
        };
        let round = round.map_or_else(|| "last round".to_owned(), |n| format!("round {n}"));
        let mut text = String::new();
        for message in messages.iter().take(SHOWN) {
            let _ = writeln!(text, "refused · {round} · {message}");
        }
        if messages.len() > SHOWN {
            let more = messages.len() - SHOWN;
            let _ = writeln!(text, "refused · {round} · {more} more in --json");
        }
        Self::Refused(text)
    }
}

/// Whether a finding is the journal line of the authoring conversation.
pub(super) fn journal(d: &CompileDiagnostic) -> bool {
    d.kind == DiagnosticKind::Applied && d.target == "authoring_native"
}

/// Whether a question asks for the whole request again.
pub(super) fn asks_again(key: &str) -> bool {
    key == CLARIFICATION
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests;
