// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a seat cannot honour, said by `check` before the run (spec 02 §Subscription harness
//! access: « a non-executing preview … MUST apply the same access admission meet as a live
//! run »). Judged per task from the route's DECLARED capabilities, never by dialing it:
//!
//! - an `infer:` over ACP carries the prompt, system, model, native effort, a `schema:` the
//!   verb validates and `vision:` files (as image blocks, on a route whose adapter reads
//!   images) — `temperature`, `max_tokens`, an enabled `thinking` budget and a `vision:` URL
//!   refuse at run (NIKA-432), so they block RUN READY here. A seat with no audited ACP
//!   one-shot is the access line's refusal, judged there, never here;
//! - an `infer:` on a seat's direct one-shot (no `protocol: acp`) carries the prompt, system
//!   and model on its command (and a `schema:` where the seat is schema-grade), never an image:
//!   a `vision:` input refuses at run (NIKA-432), so it blocks RUN READY here. Its remedy names
//!   the ACP one-shot only when that session would carry the whole task. A seat with no direct
//!   one-shot is again the access line's refusal;
//! - an `infer:` that can only ride the Codex seat's direct one-shot is refused at run when
//!   the installed `codex` answers a version the engine refuses (NIKA-INFER-001): `check` reads
//!   that version as the Session does (one bounded `--version`, no prompt) and blocks RUN READY
//!   with the way out, the seat's ACP one-shot (`native_refused`);
//! - an `infer:` on any seat, in a workflow that names its state folder, is refused before the
//!   seat starts (spec 10 §The state folder · NIKA-AUTH-013), so it blocks RUN READY here by the
//!   run's own judgement (`infer_seat_refusal`);
//! - an `agent:` on a seat refuses a `tools:` whitelist (NIKA-465): the harness runs its own;
//!   so do a `max_turns` on a seat that is sent no turn limit (all but `claude-code`, which
//!   is sent it) and a `temperature` on any seat, both refused at run before anything is sent;
//! - `images:` is a seat's field: an `agent:` the plan does not seat refuses it (NIKA-465);
//! - `vision:` on an `agent:` rides a seat only, in its `source: file` entries: the plan that
//!   seats no agent refuses the field, and a seat refuses a `source: url` entry, both before
//!   anything is sent (NIKA-INFER-006);
//! - `images.draw` on an `agent:` asks for the image tool the engine serves, which it serves on
//!   the `claude-code` seat alone (the registry's `serves_engine_tools`), and a seat whose
//!   application brings an image channel of its own (the registry's `image_channel`) keeps
//!   that one path: on any other seat the run refuses the draw before the first prompt
//!   (NIKA-INFER-006).
//!
//! The tasks a seat serves are also returned: their `[cost]` hints, which push
//! `max_tokens`/`max_tokens_total`, would make the run refuse or price the seat as an API.

use std::collections::BTreeSet;

use nika_check::CheckReport;
use nika_check::analyzer::state_folder::infer_seat_refusal;
use nika_providers::ExecutionAccessPlan;
use nika_runtime::TaskSeat;
use nika_schema::raw::{
    RawAction, RawAgentAction, RawInferAction, RawTask, RawWorkflow, VisionInput,
};
use nika_types::access::HarnessRuntime;

/// The seat judgement of one verdict.
#[derive(Debug, Default)]
pub(super) struct SeatFields {
    /// RUN READY blockers, one per task that sets what its seat cannot honour.
    pub(super) blockers: Vec<String>,
    /// The `infer:`/`agent:` tasks a seat serves, in file order.
    pub(super) seated: BTreeSet<String>,
}

/// What the seats of `plan` (or `run.access.via`) cannot honour in `wf`: one line per task,
/// each naming the run's refusal (NIKA-432 · NIKA-465) and its remedy. The lines that block
/// RUN READY in `check`; `nika run --dry-run` refuses its preview on them, as the run refuses
/// the task before anything is sent.
#[must_use]
pub fn seat_blockers(
    wf: &RawWorkflow,
    report: &CheckReport,
    plan: &ExecutionAccessPlan,
) -> Vec<String> {
    judge(wf, report, plan).blockers
}

/// Judge every task of `wf` against the seat its own route gives it: the plan's, else the one
/// the selection that serves the task names. A choice an input picks from is judged on every
/// member a check lists.
pub(super) fn judge(
    wf: &RawWorkflow,
    report: &CheckReport,
    plan: &ExecutionAccessPlan,
) -> SeatFields {
    let mut out = SeatFields::default();
    for task in &wf.tasks {
        let id = task.value.id.value.as_str();
        let block = block_of(wf, &task.value);
        for seat in seats_of(wf, report, plan, &task.value) {
            judge_task(&mut out, wf, (id, block), &task.value.action, seat.as_ref());
        }
    }
    out
}

/// The seat of each route `plan` gives `task` ([`nika_runtime::task_seats`]), for the model a
/// check reads for it.
fn seats_of(
    wf: &RawWorkflow,
    report: &CheckReport,
    plan: &ExecutionAccessPlan,
    task: &RawTask,
) -> Vec<Option<TaskSeat>> {
    let model = (report.requirements.models.iter())
        .find(|req| req.tasks.contains(&task.id.value))
        .map_or("", |req| req.model.as_str());
    nika_runtime::task_seats(wf, task, model, plan)
}

/// The block a remedy names: the task's own `access:`, else the run's.
fn block_of(wf: &RawWorkflow, task: &RawTask) -> &'static str {
    nika_schema::selection::Selection::of_task(wf, task)
        .filter(nika_schema::selection::Selection::is_own)
        .map_or("run.access", |_| match &task.action {
            RawAction::Infer(_) => "infer.access",
            _ => "agent.access",
        })
}

/// The seat whose direct one-shot is admitted by the version of its program.
const VERSIONED_SEAT: &str = "codex";

/// The blocker of each `infer:` of `wf` that every route of `plan` sends to the Codex seat's
/// direct one-shot, when the version `codex` answers on this machine is one the engine refuses:
/// the run would refuse the task before its prompt (#2493). A task another route can serve (a
/// `fallback:` list, a member of a choice) is not blocked. The version is read once, and only
/// when a task rides that one-shot; a version not read is unknown, never refused.
#[must_use]
pub(super) fn native_refused(
    wf: &RawWorkflow,
    report: &CheckReport,
    plan: &ExecutionAccessPlan,
) -> Vec<String> {
    let riding: Vec<(&RawTask, &RawInferAction)> = (wf.tasks.iter())
        .filter_map(|task| match &task.value.action {
            RawAction::Infer(infer) if rides_native(&seats_of(wf, report, plan, &task.value)) => {
                Some((&task.value, &**infer))
            }
            _ => None,
        })
        .collect();
    if riding.is_empty() {
        return Vec::new();
    }
    let Some(why) = native_version_refusal() else {
        return Vec::new();
    };
    (riding.into_iter())
        .map(|(task, infer)| native_blocker(&task.id.value, block_of(wf, task), infer, &why))
        .collect()
}

/// Whether every route of a task is the versioned seat's direct one-shot.
fn rides_native(seats: &[Option<TaskSeat>]) -> bool {
    let native = |seat: &TaskSeat| seat.seat == VERSIONED_SEAT && !seat.over_acp;
    !seats.is_empty() && seats.iter().all(|seat| seat.as_ref().is_some_and(native))
}

/// The line of one task: why the direct one-shot is refused here, then the declaration that
/// reaches the same seat over ACP, with what that session would refuse in this task named, so
/// following the remedy meets no second refusal.
fn native_blocker(id: &str, block: &str, infer: &RawInferAction, why: &str) -> String {
    let seat = VERSIONED_SEAT;
    let refused = acp_uncarried(infer, one_shot(seat).unwrap_or(false));
    let drop = if refused.is_empty() {
        String::new()
    } else {
        format!(
            ", without {} (that session carries none)",
            refused.join(" · ")
        )
    };
    format!(
        "seat · `{id}` is an infer: on `{seat}`'s direct one-shot, which the run refuses before \
         anything is sent (NIKA-INFER-001): {why} — declare `{block}: {{ via: {seat}, protocol: \
         acp }}`{drop}, or an API route"
    )
}

/// How long a check waits for that version before it reads it unknown.
#[cfg(feature = "access-harness")]
const NATIVE_VERSION_LIMIT: std::time::Duration = std::time::Duration::from_secs(2);

/// Why the engine refuses the installed `codex`, read as the Session reads it.
#[cfg(feature = "access-harness")]
fn native_version_refusal() -> Option<String> {
    nika_harness::infer::codex_native_refusal(NATIVE_VERSION_LIMIT)
}

/// Without the adapters there is no seat to ride: the access line refuses it.
#[cfg(not(feature = "access-harness"))]
const fn native_version_refusal() -> Option<String> {
    None
}

/// One task of `action` on one of its routes: `seat` the seat it rides, if any, and `block` the
/// selection block a remedy names.
fn judge_task(
    out: &mut SeatFields,
    wf: &RawWorkflow,
    (id, block): (&str, &str),
    action: &RawAction,
    seat: Option<&TaskSeat>,
) {
    // A profile declared with no protocol selects `acp` (spec 01 §run).
    let acp = seat.is_some_and(|seat| seat.over_acp);
    let seat = seat.map(|seat| seat.seat.as_str());
    match (action, seat) {
        (RawAction::Infer(infer), Some(seat)) => {
            out.seated.insert(id.to_owned());
            if let Some(why) = infer_seat_refusal(wf, seat) {
                out.blockers.push(format!(
                    "seat · `{id}` is an infer: on `{seat}`: {why}, so the run refuses it before \
                     the seat starts (NIKA-AUTH-013) — give the task a model provider's API \
                     (`infer.access: {{ via: <provider>, protocol: api }}`), or ask in a second \
                     workflow that names no state folder"
                ));
                return;
            }
            if !acp {
                out.blockers.extend(direct_vision(id, seat, infer));
                return;
            }
            let Some(reads_images) = one_shot(seat) else {
                return;
            };
            let named = acp_uncarried(infer, reads_images);
            if !named.is_empty() {
                out.blockers.push(format!(
                    "seat · `{id}` is an infer: on `{seat}` over ACP, which carries the \
                         prompt, system, model, effort, a `schema:` Nika validates and \
                         `vision:` files, not {} — the run refuses it before anything is sent \
                         (NIKA-432): drop it or declare an API route",
                    named.join(" · ")
                ));
            }
        }
        (RawAction::Agent(agent), Some(seat)) => {
            out.seated.insert(id.to_owned());
            out.blockers.extend(agent_unapplied(id, seat, agent));
            out.blockers.extend(vision_url_on_seat(id, seat, agent));
            out.blockers.extend(draw_refused_on(id, seat, agent));
        }
        (RawAction::Agent(agent), None) => {
            if agent.images.is_some() {
                out.blockers.push(format!(
                    "seat · `{id}` declares `images:`, which collects what an agent \
                         application delivers on its own session, and no seat serves it here \
                         (the run refuses it, NIKA-465) — declare `{block}: {{ via: codex, \
                         protocol: acp }}` or drop `images:`"
                ));
            }
            if !agent.vision.is_empty() {
                out.blockers.push(format!(
                    "seat · `{id}` declares `vision:`, whose images an agent application \
                         receives with its session's first prompt, and no seat serves it here: \
                         the engine's own loop has no session to send them to (the run refuses \
                         it before the first request, NIKA-INFER-006) — declare `{block}: \
                         {{ via: codex, protocol: acp }}` or drop `vision:`"
                ));
            }
        }
        _ => {}
    }
}

/// The blocker of an `agent:` on `seat` whose `vision:` holds a `source: url` entry: Nika never
/// fetches the image, and the application would, so the run refuses it before the session
/// opens (spec 02 §Reference images · NIKA-INFER-006).
fn vision_url_on_seat(id: &str, seat: &str, agent: &RawAgentAction) -> Option<String> {
    let url = (agent.vision.iter()).any(|entry| matches!(entry.value, VisionInput::Url { .. }));
    url.then(|| {
        format!(
            "seat · `{id}` is an agent: on `{seat}` whose `vision:` holds a `source: url` \
             entry: Nika never fetches the image, and the application would, so the run \
             refuses it before the session opens (NIKA-INFER-006) — point the entry at a file \
             inside `permits.fs.read` (`{{ source: file, path: <path> }}`), or drop it"
        )
    })
}

/// The blocker of an `agent:` on `seat` whose `images.draw` asks for the engine's image tool
/// where the run refuses it before the first prompt (spec 02 §Harness images ·
/// NIKA-INFER-006): a seat whose application brings an image channel of its own keeps that one
/// path, and the engine serves its tool on the `claude-code` seat alone.
fn draw_refused_on(id: &str, seat: &str, agent: &RawAgentAction) -> Option<String> {
    let draws = (agent.images.as_ref()).is_some_and(|images| images.value.draw.is_some());
    let row = HarnessRuntime::lookup(seat)?;
    if !draws {
        return None;
    }
    if let Some(channel) = row.image_channel {
        return Some(format!(
            "seat · `{id}` is an agent: on `{seat}` whose `images.draw` asks for Nika's image \
             tool, and `{seat}` brings an image channel of its own ({}): a seat keeps one image \
             path, so the run refuses the draw before the first prompt (NIKA-INFER-006) — run \
             the task on a seat that brings none (`claude-code`), or drop `images.draw:`",
            channel.describe()
        ));
    }
    (!row.serves_engine_tools).then(|| {
        format!(
            "seat · `{id}` is an agent: on `{seat}` whose `images.draw` asks for Nika's image \
             tool, which the engine serves on the `claude-code` seat alone: the run refuses the \
             draw before the first prompt (NIKA-INFER-006) — run the task on `claude-code`, or \
             drop `images.draw:`"
        )
    })
}

/// The blocker of an `agent:` that sets what Nika cannot send `seat`, as the run refuses it
/// before anything is sent (NIKA-465): a `tools:` whitelist (the harness runs its own tools), a
/// `max_turns` on a seat that is sent no turn limit (every seat but `claude-code`) and a
/// `temperature` (no seat is sent one). One line per task; its remedy meets no second refusal.
fn agent_unapplied(id: &str, seat: &str, agent: &RawAgentAction) -> Option<String> {
    let tools = !agent.tools.is_empty();
    let turns = agent.max_turns.is_some() && refuses_max_turns(seat);
    let temperature = agent.temperature.is_some();
    let mut why = Vec::new();
    let (mut named, mut dropped) = (Vec::new(), Vec::new());
    if tools {
        why.push("runs its own tools");
        named.push("a `tools:` whitelist");
        dropped.push("`tools:`");
    }
    why.extend(match (turns, temperature) {
        (true, true) => Some("takes no turn limit or temperature from Nika"),
        (true, false) => Some("takes no turn limit from Nika"),
        (false, true) => Some("takes no temperature from Nika"),
        (false, false) => None,
    });
    for (set, field, key) in [
        (turns, "`max_turns`", "`max_turns:`"),
        (temperature, "`temperature`", "`temperature:`"),
    ] {
        if set {
            named.push(field);
            dropped.push(key);
        }
    }
    if named.is_empty() {
        return None;
    }
    let remedy = if tools || temperature {
        "an API or local model"
    } else {
        "the `claude-code` seat or an API or local model"
    };
    Some(format!(
        "seat · `{id}` is an agent: on `{seat}`, which {}: {} cannot be enforced there and the \
         run refuses it (NIKA-465) — drop {} or run the task on {remedy}",
        why.join(" and "),
        named.join(" · "),
        dropped.join(" · ")
    ))
}

/// Whether the run refuses a task's declared `max_turns` on `seat` (the run's own predicate,
/// `nika_harness::applies_max_turns`).
#[cfg(feature = "access-harness")]
fn refuses_max_turns(seat: &str) -> bool {
    !nika_harness::applies_max_turns(seat)
}

/// Without the adapters there is no seat to judge: the access line refuses it, and no turn
/// limit line is claimed.
#[cfg(not(feature = "access-harness"))]
const fn refuses_max_turns(_seat: &str) -> bool {
    false
}

/// What an `infer:` sets that `seat`'s ACP one-shot cannot carry, as the run refuses it there
/// (NIKA-432): `temperature`, `max_tokens`, an enabled `thinking` budget, a `vision:` URL, and
/// `vision:` itself when the adapter reads no images (`reads_images`).
fn acp_uncarried(infer: &RawInferAction, reads_images: bool) -> Vec<&'static str> {
    let mut named = Vec::new();
    if infer.temperature.is_some() {
        named.push("`temperature`");
    }
    if infer.max_tokens.is_some() {
        named.push("`max_tokens`");
    }
    // The run's own predicate: an enabled budget is what reaches the session.
    if (infer.thinking.as_ref()).is_some_and(|t| t.value.enabled && t.value.budget_tokens.is_some())
    {
        named.push("`thinking`");
    }
    if infer
        .vision
        .iter()
        .any(|v| matches!(v.value, VisionInput::Url { .. }))
    {
        named.push("a `vision:` URL (Nika does not fetch it: use a local file)");
    } else if !infer.vision.is_empty() && !reads_images {
        named.push("`vision:` (its adapter advertises no image prompts)");
    }
    named
}

/// The blocker of an `infer:` that names `vision:` on `seat`'s direct one-shot, whose command
/// never carries an image: the run refuses it before anything is sent, as it would otherwise
/// answer without the images. The remedy offers the seat's ACP one-shot where it reads images
/// only when that session carries the rest of the task too; otherwise the API route leads and
/// what the ACP one-shot would refuse is named, so following the remedy meets no second refusal.
fn direct_vision(id: &str, seat: &str, infer: &RawInferAction) -> Option<String> {
    if infer.vision.is_empty() {
        return None;
    }
    let schema_grade = direct_one_shot(seat)?;
    let carried = if schema_grade {
        "the prompt, system, model and a `schema:`"
    } else {
        "the prompt, system and model"
    };
    let acp = format!("`run.access: {{ via: {seat}, protocol: acp }}`");
    let remedy = match one_shot(seat) {
        Some(true) => match acp_uncarried(infer, true).as_slice() {
            [] => format!(
                "declare {acp} (its ACP one-shot carries `vision:` files), drop `vision:` or \
                 declare an API route"
            ),
            refused => format!(
                "declare an API route or drop `vision:`; {acp} carries `vision:` files, not {}",
                refused.join(" · ")
            ),
        },
        _ => "drop `vision:` or declare an API route".to_owned(),
    };
    Some(format!(
        "seat · `{id}` is an infer: on `{seat}`'s direct one-shot, whose command carries \
         {carried}, never an image: the model would not see its `vision:`, so the run refuses \
         it before anything is sent (NIKA-432) — {remedy}"
    ))
}

/// `seat`'s infer-grade direct one-shot (`codex exec`, `claude -p` …), as whether its command
/// carries a `schema:` (the static rows its meets read, never a spawn): `None` when it has
/// none, which the access line refuses.
#[cfg(feature = "access-harness")]
fn direct_one_shot(seat: &str) -> Option<bool> {
    use nika_harness::{StructuredOutputGrade, meet_infer_grade};
    meet_infer_grade(seat, StructuredOutputGrade::Text).ok()?;
    Some(meet_infer_grade(seat, StructuredOutputGrade::JsonSchema).is_ok())
}

/// Without the adapters there is no direct one-shot either: the access line refuses it.
#[cfg(not(feature = "access-harness"))]
const fn direct_one_shot(_seat: &str) -> Option<bool> {
    None
}

/// `seat`'s audited ACP one-shot, as whether it reads images (its measured `initialize`):
/// `None` when it has none, which the access line refuses before anything is sent.
#[cfg(feature = "access-harness")]
fn one_shot(seat: &str) -> Option<bool> {
    nika_harness::meet_acp_one_shot(seat)
        .ok()
        .map(nika_harness::AcpOneShot::image_prompts)
}

/// Without the adapters there is no ACP one-shot: the access line already refuses it.
#[cfg(not(feature = "access-harness"))]
const fn one_shot(_seat: &str) -> Option<bool> {
    None
}
