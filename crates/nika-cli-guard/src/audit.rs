// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The workflow a run names, judged as `nika check` judges it: under its
//! project (its `nika.yaml`, the MCP servers of the folder the run starts
//! in), with the workflows it calls and the skills it reads. Then what the
//! run may spend: a call that a paid API can serve needs a cap, wherever
//! the file, a workflow it calls or one of its inputs names the model.
//!
//! Two answers stay the run's own, given before it sends anything: whether
//! this machine can reach a model, and whether a seat is signed in. A seat
//! is asked by starting its application, which may take longer than a hook
//! waits. So a call the file or `--access` puts on a seat is no paid call
//! here: the run holds it to that seat, or refuses it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use nika_check::analyzer::{model_choice, resolve_model_expr};
use nika_schema::raw::{RawAction, RawInvokeTarget, RawTask, RawWorkflow};
use nika_schema::selection::Selection;
use nika_types::access::{AccessClass, AccessProtocol, AccessRequirement, HarnessRuntime};
use serde_json::Value;

use super::ask::Ask;
use super::unread::{bounded, quoted, unread};
use super::{Verdict, read_workflow, reads_on, red_reason, too_long};

/// What the guard binds an input to when the line does not show its value:
/// text no reader takes for a model.
const HIDDEN: &str = "${{ hidden }}";

/// How many workflows deep a run goes, the engine's own limit.
const MAX_DEPTH: u32 = nika_runtime::child::MAX_RUN_DEPTH;

/// The files one audit reads, each read once and counted as the line is.
struct Files<'a> {
    /// The folder the run starts in: where its project's own files are.
    cwd: Option<&'a Path>,
    texts: BTreeMap<String, Result<String, String>>,
    /// The line has had its share of reading.
    over: bool,
    /// A file of the project was asked, and the folder is unknown.
    lost: bool,
}

impl Files<'_> {
    /// The text of `asked`, read as the workflow itself is: a regular file
    /// within the budget, never one that keeps the guard waiting.
    fn text(&mut self, asked: &str) -> Result<String, String> {
        if let Some(known) = self.texts.get(asked) {
            return known.clone();
        }
        let path = Path::new(asked);
        let read = match self.cwd {
            _ if path.is_absolute() => read_workflow(path),
            Some(cwd) => read_workflow(&cwd.join(path)),
            None => {
                self.lost = true;
                Err("the folder the run starts in is unknown".to_owned())
            }
        };
        if let Ok(text) = &read
            && !reads_on(text.len())
        {
            self.over = true;
            return Err("the line asks for more reading than the guard gives it".to_owned());
        }
        self.texts.insert(asked.to_owned(), read.clone());
        read
    }

    /// The text of a workflow to be parsed once more, which costs its size
    /// again: one workflow may be called with many inputs.
    fn again(&mut self, asked: &str) -> Option<String> {
        let text = self.text(asked).ok()?;
        self.over |= !reads_on(text.len());
        (!self.over).then_some(text)
    }
}

/// The verdict on `path`, which the line calls `display`, for a run that
/// asks `ask` in the folder `cwd`. `found`: the line names no workflow, and
/// this is the one the folder holds.
pub(super) fn judge(
    path: &Path,
    display: &str,
    (cwd, found): (Option<&Path>, bool),
    ask: &Ask,
) -> Verdict {
    let yaml = match read_workflow(path) {
        Ok(y) => y,
        Err(why) => {
            let seen = format!(
                "cannot read {display}: {why} — the guard never claims a check on bytes it cannot see"
            );
            let rewrite = if display.starts_with('~') {
                "write the workflow's full path"
            } else {
                "if this line writes the file, write it in one command and run it in the next"
            };
            return Verdict::Shown(if path.exists() {
                seen
            } else {
                unread(&seen, rewrite)
            });
        }
    };
    // The file is read as the line is: its bytes count.
    if !reads_on(yaml.len()) {
        return too_long();
    }
    let wf = match nika_schema::parse(
        &yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    ) {
        Ok(wf) => wf,
        Err(e) => {
            return Verdict::Deny(bounded(format!(
                "{display} does not parse — PARSE ✗ [{}] {e}\nrepair, then re-check with the SAME oracle this gate used: nika check {display}",
                e.spec_code()
            )));
        }
    };
    let wf = match &ask.model {
        Some(m) => nika_check::with_model_override(&wf, m),
        None => wf,
    };
    let mut files = Files {
        cwd,
        texts: BTreeMap::new(),
        over: false,
        lost: false,
    };
    // The workflows it calls are named from its own folder.
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let audited = audit(&path, display, &wf, &mut files);
    let spend = audited.map(|(wf, media)| {
        let root = path.display().to_string();
        let mut spend = Spend::new(ask.access.as_deref(), media);
        spend.follow(&wf, (&root, None), &bound(&wf, ask), &mut files);
        spend
    });
    if files.over {
        return too_long();
    }
    match spend {
        Err(refusal) => refusal,
        Ok(spend) => spend.verdict(display, ask, found.then_some(display)),
    }
}

/// Check `wf` under its project: the workflow with its project files, and
/// the first call to a paid image or speech service it or a workflow it
/// calls makes. `Err` is the refusal of a red file.
fn audit(
    path: &Path,
    display: &str,
    wf: &RawWorkflow,
    files: &mut Files<'_>,
) -> Result<(RawWorkflow, Option<Call>), Verdict> {
    let base = path.parent().unwrap_or(Path::new(""));
    let connections = nika_runtime::connections::discover_for(base);
    let (composed, report) = nika_check::check_project_connected(
        wf,
        &path.display().to_string(),
        &mut |asked| files.text(asked),
        &mut nika_cli_host::oracle::project_file_reader(base),
        &connections,
    );
    if !report.is_clean() {
        // Without the folder the run starts in, the project's MCP servers
        // are unknown: the file is judged alone.
        let alone = files.lost.then(|| nika_check::check(wf));
        let red = alone.as_ref().unwrap_or(&report);
        if !red.is_clean() {
            return Err(Verdict::Deny(red_reason(display, red)));
        }
    }
    let withheld = nika_cli_host::oracle::withheld_stores(base);
    let skills = nika_schema::resolve_skills_withholding(
        &composed,
        &mut |skill| files.text(&base.join(skill).display().to_string()),
        &mut |skill| nika_cli_host::oracle::withheld_read(&withheld, &base.join(skill)),
    );
    let laws = (skills.findings.iter().map(nika_schema::SkillFinding::row))
        .chain(
            (nika_check::thinking_findings(&composed).into_iter())
                .map(|law| format!("task `{}` · {} · {}", law.task, law.model, law.why)),
        )
        .chain(
            (nika_check::capacity_findings(&composed).into_iter())
                .map(|law| format!("task `{}` · {} · {}", law.task, law.model, law.why)),
        );
    let laws: Vec<String> = laws.take(4).map(|law| format!("\n  {law}")).collect();
    if !laws.is_empty() {
        return Err(Verdict::Deny(bounded(format!(
            "nika check refuses {display}:{}\nrepair, then re-check with the SAME oracle this gate used: nika check {display}",
            laws.concat()
        ))));
    }
    // An unpriced call is not asked for a cap: under one, the run refuses it.
    let media = (report.cost.media.iter())
        .filter(|call| call.priced || call.run_decided)
        .min_by_key(|call| !call.priced)
        .map(|call| {
            let on = match &call.model {
                Some(model) => format!("{}/{model}", call.provider),
                None => call.provider.clone(),
            };
            Call {
                what: format!("calls {} on {}", call.tool, quoted(&on)),
                known: call.priced,
            }
        });
    Ok((composed, media))
}

/// The inputs a run of `wf` binds, as far as the line shows them.
fn bound(wf: &RawWorkflow, ask: &Ask) -> BTreeMap<String, Value> {
    if ask.hidden {
        return any_input(wf);
    }
    let read = |value: Option<&str>| match value {
        // `@env:NAME` is a value the environment holds.
        Some(text) if !text.starts_with("@env:") => {
            Value::String(serde_json::from_str(text).unwrap_or_else(|_| text.to_owned()))
        }
        _ => hidden(),
    };
    (ask.inputs.iter())
        .map(|(key, value)| (key.clone(), read(value.as_deref())))
        .collect()
}

/// Every input of `wf`, bound to a value nobody shows.
fn any_input(wf: &RawWorkflow) -> BTreeMap<String, Value> {
    (wf.inputs.iter())
        .map(|(key, _)| (key.value.clone(), hidden()))
        .collect()
}

fn hidden() -> Value {
    Value::String(HIDDEN.to_owned())
}

/// A call a paid API may serve.
struct Call {
    /// What the workflow does, after its name.
    what: String,
    /// The catalog prices it. Otherwise only the run decides its model.
    known: bool,
}

/// What a run may spend: the first call the catalog prices, else the first
/// one whose model only the run decides.
struct Spend<'a> {
    pin: Option<&'a str>,
    first: Option<Call>,
    /// Each workflow already followed, with the inputs it was given.
    seen: BTreeSet<(String, String)>,
}

impl<'a> Spend<'a> {
    fn new(pin: Option<&'a str>, media: Option<Call>) -> Self {
        Self {
            pin,
            first: media,
            seen: BTreeSet::new(),
        }
    }

    fn is_known(&self) -> bool {
        self.first.as_ref().is_some_and(|call| call.known)
    }

    /// Follow every model call of `wf`, the workflow at `file` given
    /// `inputs`, into the workflows it calls. `through`: the name it was
    /// called by, and how deep.
    fn follow(
        &mut self,
        wf: &RawWorkflow,
        (file, through): (&str, Option<(&str, u32)>),
        inputs: &BTreeMap<String, Value>,
        files: &mut Files<'_>,
    ) {
        let depth = through.map_or(0, |(_, depth)| depth);
        for task in &wf.tasks {
            if self.is_known() {
                return;
            }
            let task = &task.value;
            let RawAction::Invoke(call) = &task.action else {
                self.model_call(wf, task, through.map(|(target, _)| target), inputs);
                continue;
            };
            let RawInvokeTarget::Workflow(target) = &call.target else {
                continue;
            };
            let child_file = beside(file, &target.value);
            // The check read every workflow the run reaches, or refused it.
            let Some(child) = files.again(&child_file).and_then(|text| {
                nika_schema::parse(
                    &text,
                    nika_schema::FileId::new(0),
                    nika_schema::ParseMode::Strict,
                )
                .ok()
            }) else {
                continue;
            };
            let args = call.args.as_ref().map(|args| &args.value);
            let given = handed(args, &child, (wf, inputs, task));
            let key = serde_json::to_string(&given).unwrap_or_default();
            if depth < MAX_DEPTH && self.seen.insert((child_file.clone(), key)) {
                let through = Some((target.value.as_str(), depth + 1));
                self.follow(&child, (&child_file, through), &given, files);
            }
        }
    }

    /// Weigh the model one task calls, on every route it may take.
    fn model_call(
        &mut self,
        wf: &RawWorkflow,
        task: &RawTask,
        through: Option<&str>,
        inputs: &BTreeMap<String, Value>,
    ) {
        let own = match &task.action {
            RawAction::Infer(infer) => infer.model.as_ref(),
            RawAction::Agent(agent) => agent.model.as_ref(),
            _ => return,
        };
        let Some(selection) = Selection::of_task(wf, task) else {
            return;
        };
        // The file's own route, one per member an input picks from, held to
        // the pin; then each route of its `fallback:` list, which the pin
        // does not hold and which may name a model of its own.
        let mut own_routes = selection.candidates();
        if own_routes.is_empty() {
            own_routes.push(AccessRequirement::new());
        }
        let pin = self.pin;
        let routes = (own_routes.into_iter().map(|route| (route, pin, None))).chain(
            (selection.alternatives().into_iter()).map(|(route, model)| (route, None, model)),
        );
        let written = own.or(wf.model.as_ref()).map(|model| model.value.as_str());
        for (route, pin, model) in routes {
            if on_a_seat(&route, pin) {
                continue;
            }
            let Some(written) = model.or(written) else {
                continue; // no model and no seat: the run refuses the task
            };
            for model in models(written, wf, inputs, task) {
                self.weigh(model.as_deref(), written, through);
            }
        }
    }

    /// Keep a call to `model` when it is the first that may be paid.
    fn weigh(&mut self, model: Option<&str>, written: &str, through: Option<&str>) {
        let known = match model {
            Some(model) if nika_catalog::find_pricing_for(model).is_none() => return,
            Some(_) => true,
            None => false,
        };
        if self.is_known() || (self.first.is_some() && !known) {
            return;
        }
        let calls = through.map_or_else(String::new, |target| {
            format!("calls {}, which ", quoted(target))
        });
        self.first = Some(Call {
            what: match model {
                Some(model) => format!("{calls}runs on {model}"),
                None => format!("{calls}takes its model from {}", quoted(written)),
            },
            known,
        });
    }

    /// The verdict on a clean file. `found`: the workflow a bare run finds.
    fn verdict(&self, display: &str, ask: &Ask, found: Option<&str>) -> Verdict {
        let Some(call) = &self.first else {
            return Verdict::Allow(format!("{display}: clean · unpriced"));
        };
        let what = &call.what;
        if ask.plans {
            return Verdict::Allow(format!("{display}: clean · --dry-run sends nothing"));
        }
        if ask.capped {
            return Verdict::Allow(format!("{display}: clean · {what} · capped"));
        }
        let fix = ask.with_a_cap(found);
        if call.known {
            Verdict::Deny(bounded(format!(
                "{display} {what}, a METERED call (catalog list price), and the command carries no spend cap — an uncapped priced run never leaves the hook (P0-7)\nfix: {fix}"
            )))
        } else {
            Verdict::Shown(bounded(unread(
                &format!(
                    "{display} {what}, which the line does not decide — priced or not, the guard cannot know"
                ),
                &format!("cap the run: {fix}"),
            )))
        }
    }
}

/// Whether the run holds a call on this route to an agent application's
/// seat: under `--access`, or as the file asks. It is that seat or a
/// refusal, never a paid API in its place.
fn on_a_seat(route: &AccessRequirement, pin: Option<&str>) -> bool {
    match pin.or(route.via.as_deref()) {
        Some(id) => HarnessRuntime::lookup(id).is_some() || id == AccessClass::Harness.as_str(),
        None => route.effective_protocol() == Some(AccessProtocol::Acp),
    }
}

/// The models `written` may stand for in `task` of `wf`; `None` for one only
/// the run decides.
fn models(
    written: &str,
    wf: &RawWorkflow,
    inputs: &BTreeMap<String, Value>,
    task: &RawTask,
) -> Vec<Option<String>> {
    match shown(written, wf, inputs, task) {
        Some(model) => vec![Some(model)],
        None => model_choice(written, wf).map_or_else(
            || vec![None],
            |members| members.into_iter().map(Some).collect(),
        ),
    }
}

/// The text `written` stands for before the run, when the file, the line or
/// the call decides it.
fn shown(
    written: &str,
    wf: &RawWorkflow,
    inputs: &BTreeMap<String, Value>,
    task: &RawTask,
) -> Option<String> {
    resolve_model_expr(written, wf, inputs, Some(task)).filter(|text| !text.contains("${{"))
}

/// The inputs `task` of a workflow hands the one it calls. One the call
/// leaves out keeps its default there.
fn handed(
    args: Option<&Value>,
    child: &RawWorkflow,
    (wf, inputs, task): (&RawWorkflow, &BTreeMap<String, Value>, &RawTask),
) -> BTreeMap<String, Value> {
    match args {
        None => BTreeMap::new(),
        Some(Value::Object(args)) => (args.iter())
            .map(|(key, arg)| {
                let value = match arg {
                    Value::String(text) => {
                        shown(text, wf, inputs, task).map_or_else(hidden, Value::String)
                    }
                    other => other.clone(),
                };
                (key.clone(), value)
            })
            .collect(),
        // The call's arguments are one expression: any input may be bound.
        Some(_) => any_input(child),
    }
}

/// The workflow `target` names from the workflow at `file`: the check's own
/// reading of the path, so the text it read is found again.
fn beside(file: &str, target: &str) -> String {
    let mut parts: Vec<&str> = file.split('/').collect();
    parts.pop();
    if target.starts_with('/') {
        parts.clear();
    }
    let mut out: Vec<&str> = Vec::new();
    for part in parts.into_iter().chain(target.split('/')) {
        match part {
            "" | "." => {}
            ".." if out.last().is_some_and(|last| *last != "..") => {
                out.pop();
            }
            ".." if file.starts_with('/') => {}
            part => out.push(part),
        }
    }
    let joined = out.join("/");
    if file.starts_with('/') || target.starts_with('/') {
        format!("/{joined}")
    } else {
        joined
    }
}
