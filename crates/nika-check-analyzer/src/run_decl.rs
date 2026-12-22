// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The `run:` declaration's body-level law (F-P3) — `entropy: none` is a
//! STRICT determinism demand: the run refuses to consume ANY structural
//! entropy source. The declaration lives in the envelope; the sources
//! live in the body, so the judgment is the checker's (the parser is
//! shape-only).
//!
//! The structural entropy sources of the language today (`rand::` has
//! zero production hits — verified):
//!
//! - **a `retry:` jitter** — the full-jitter backoff reads the run's
//!   jitter stream (`(seed, task, attempt)`). `jitter` DEFAULTS true
//!   (spec 05 · anti-thundering-herd), so a bare `retry:` block is an
//!   entropy claim already; only a LIVE jitter is judged (attempts > 1 ·
//!   non-zero backoff — a declared-but-dead jitter consumes no entropy).
//!   Under `entropy: none` the author promised NO entropy — declare
//!   `entropy: { seeded: N }` to name the stream, or `jitter: false`
//!   (the capped backoff alone is deterministic).
//! - **the `nika:uuid` builtin** — non-hermetic BY DESIGN (its own
//!   contract: v4 is pure entropy, v7 mixes wall time + 74 random bits —
//!   a replay cannot reproduce it). An `invoke:` task calling it, or an
//!   `agent:` whitelist naming it exactly, breaks the strict demand.
//!
//! Honest scope: an agent glob whitelist that ADMITS `nika:uuid` without
//! naming it (`nika:u*` · `*`) is the undecidable-glob class (the
//! NIKA-DRIFT-001 precedent — glob ⊆ glob stays silent, never a false
//! positive), and the replay-divergence half of the contract (a seeded
//! run that still diverges) is the fixture's, not a static judgment.
//!
//! The wire code is the dedicated `NIKA-PARSE-028` mint (NEP-0010 ·
//! registered by the 87f764a pack resync — this lane's generic
//! NIKA-PARSE-019 era ended when the spec-side follow-up landed).
//!
//! The same lane judges the route a file declares for a task, its own
//! `access:` or else `run.access`, against an agent's `vision:` (spec 02
//! §Reference images): `protocol: api` is the engine's own loop, which has no
//! session to send the images to, and `acp` is a seat, which takes no
//! `source: url` entry because Nika never fetches the image. Each is `NIKA-INFER-006`, a request the declared route
//! cannot carry as written. With no protocol declared the route resolves at
//! launch: the run refuses before the first request, never this lane.
//!
//! It judges an agent's `images.draw` the same way (spec 02 §Harness images):
//! the engine serves its image tool on the `claude-code` seat alone (the
//! route registry's `serves_engine_tools`), and a seat keeps one image path,
//! so on any other seat, and first on one whose application brings an image
//! channel of its own (the registry's `image_channel`: `codex` sends image
//! bytes on the session, `antigravity` keeps a session folder), the draw is
//! `NIKA-INFER-006` when the file declares the task's route (its `access.via`),
//! each route an input can pick judged as if it were written there. A route the
//! launch resolves is the run's.

use nika_schema::raw::{RawAction, RawAgentAction, RawWorkflow, VisionInput};
use nika_schema::selection::task_routes;
use nika_schema::types::RunEntropy;
use nika_types::access::{AccessProtocol, AccessRequirement, HarnessRuntime};

/// The wire code of a body-level run-declaration contradiction — the
/// dedicated `entropy: none` × structural-source mint (NEP-0010).
pub const RUN_DECL_CODE: &str = "NIKA-PARSE-028";

/// The wire code of an agent `vision:` the declared route cannot carry as
/// written (spec 02 §Reference images), and of an `images.draw` on a declared
/// route whose application brings an image channel of its own (spec 02
/// §Harness images).
pub const VISION_ROUTE_CODE: &str = "NIKA-INFER-006";

/// One `run:` declaration the workflow body contradicts (F-P3).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct RunDeclFinding {
    /// The offending task.
    pub task: String,
    /// What the task uses that the declaration refuses: an entropy source
    /// (`retry jitter` · `nika:uuid`), `vision` for a route that cannot
    /// carry the task's reference images, or `images draw` for a route whose
    /// application brings an image channel of its own.
    pub source: &'static str,
    /// The witness sentence (the declaration × the source).
    pub detail: String,
    /// The two repairs (declare the stream · or drop the source).
    pub fix: String,
    /// The canonical spec code: `NIKA-PARSE-028` for an entropy source,
    /// `NIKA-INFER-006` for a route that cannot carry `vision:` or
    /// `images.draw`.
    pub code: &'static str,
}

impl RunDeclFinding {
    /// The canonical spec code this finding stamps.
    #[must_use]
    pub fn wire_code(&self) -> &'static str {
        self.code
    }
}

/// Every body-level contradiction of the `run:` declaration: the entropy
/// law (F-P3), the route an agent's `vision:` needs, and the route an
/// agent's `images.draw` needs.
#[must_use]
pub fn scan(wf: &RawWorkflow) -> Vec<RunDeclFinding> {
    let mut out = scan_run_decl(wf);
    out.extend(scan_vision_route(wf));
    out.extend(scan_draw_route(wf));
    out
}

/// Every `agent:` task with each route its selection can take (its own `access:`, else the run's
/// · [`nika_schema::selection`]): one for a literal, one per member of a choice an input picks,
/// then each alternative of its `fallback:` list, each judged as if it were written there (spec 01
/// §run · Declared alternatives). Nothing for a task the file selects no route for: its route
/// resolves at launch, and the run judges it.
fn agent_routes(
    wf: &RawWorkflow,
) -> impl Iterator<Item = (&str, &RawAgentAction, AccessRequirement)> {
    (wf.tasks.iter())
        .filter_map(|task| match &task.value.action {
            RawAction::Agent(agent) => Some((&task.value, agent.as_ref())),
            _ => None,
        })
        .flat_map(move |(task, agent)| {
            (task_routes(wf, task).into_iter())
                .map(move |asked| (task.id.value.as_str(), agent, asked))
        })
}

/// An agent's `images.draw` against the declared `access.via` of its route (spec 02
/// §Harness images, module docs): every declared route but `claude-code`
/// refuses it, whatever it names and whatever its protocol (a seat whose
/// application brings an image channel of its own keeps that one path; a
/// declared `protocol: api` seats no session; any other seat is served no
/// tool of the engine's). On `claude-code` a declared `protocol: api` is the
/// `images:` refusal's, not this lane's. A route only the launch resolves is
/// the run's. One finding per task and refused route.
fn scan_draw_route(wf: &RawWorkflow) -> Vec<RunDeclFinding> {
    agent_routes(wf)
        .filter(|(_, agent, _)| (agent.images.as_ref()).is_some_and(|i| i.value.draw.is_some()))
        .filter_map(|(task, _, asked)| {
            let (detail, fix) = draw_refused(&asked)?;
            Some(RunDeclFinding {
                task: task.to_owned(),
                source: "images draw",
                detail,
                fix,
                code: VISION_ROUTE_CODE,
            })
        })
        .collect()
}

/// Why the route `asked` serves no `images.draw`, with the repair; `None` when it may, or when
/// the file names no route.
fn draw_refused(asked: &AccessRequirement) -> Option<(String, String)> {
    // Any declared route but the served seat refuses the draw, one the registry does not know
    // and a declared `protocol: api` included: this judges `draw:` alone and keeps no list of
    // routes (01 fixes none).
    let via = asked.via.as_deref()?;
    let seat = HarnessRuntime::lookup(via);
    let served = seat.is_some_and(|seat| seat.serves_engine_tools);
    let api = asked.protocol == Some(AccessProtocol::Api);
    let (block, field) = (asked.access_block(), asked.access_field("via"));
    let on_claude = format!(
        "run the task on the `claude-code` seat (`{block}: {{ via: claude-code, \
         protocol: acp }}`), or drop `images.draw:`"
    );
    match seat.and_then(|seat| seat.image_channel) {
        _ if api && !served => Some((
            format!(
                "`{block}: {{ via: {via}, protocol: api }}` seats no agent session, and \
                 `images.draw` is served on the `claude-code` seat's session alone — the run \
                 refuses it before the first prompt, nothing sent"
            ),
            on_claude,
        )),
        Some(channel) => Some((
            format!(
                "`{field}: {via}` runs this `agent:` on a seat whose application brings an \
                 image channel of its own ({}), and a seat keeps one image path: \
                 `images.draw` would serve it a second one — the run refuses it before the \
                 first prompt, nothing sent",
                channel.describe()
            ),
            format!(
                "run the task on a seat that brings no image channel of its own \
                 (`{block}: {{ via: claude-code, protocol: acp }}`), or drop `images.draw:` \
                 and keep the channel the seat has"
            ),
        )),
        None if !served => Some((
            format!(
                "`{field}: {via}` runs this `agent:` on a seat the engine serves no tool \
                 of its own: `images.draw` is served on the `claude-code` seat alone — the run \
                 refuses it before the first prompt, nothing sent"
            ),
            on_claude,
        )),
        None => None,
    }
}

/// An agent's `vision:` against the declared `access.protocol` of its route (spec 02
/// §Reference images, module docs): `api` refuses the field, `acp` a
/// `source: url` entry. One finding per task: the members of a choice share
/// the one protocol fixed beside it.
fn scan_vision_route(wf: &RawWorkflow) -> Vec<RunDeclFinding> {
    let mut out: Vec<RunDeclFinding> = Vec::new();
    for (task, agent, asked) in agent_routes(wf) {
        if agent.vision.is_empty() || out.iter().any(|known| known.task == task) {
            continue;
        }
        let url = (agent.vision.iter()).any(|entry| matches!(entry.value, VisionInput::Url { .. }));
        let protocol = asked.access_field("protocol");
        let (detail, fix) = match asked.effective_protocol() {
            Some(AccessProtocol::Api) => (
                format!(
                    "`{protocol}: api` runs this `agent:` on the engine's own loop, which \
                     has no session to send `vision:` images to — the run refuses it before the \
                     first request, nothing sent"
                ),
                format!(
                    "declare a seat (`{}: {{ via: codex, protocol: acp }}`), or drop `vision:`",
                    asked.access_block()
                ),
            ),
            Some(AccessProtocol::Acp) if url => {
                // A profile declared with no protocol selects `acp` (spec 01 §run).
                let seated = if asked.protocol.is_none() && asked.profile.is_some() {
                    let profile = asked.access_field("profile");
                    format!("`{profile}` selects `acp`, which runs")
                } else {
                    format!("`{protocol}: acp` runs")
                };
                let detail = format!(
                    "{seated} this `agent:` on a seat, and a `vision:` `source: url` entry asks \
                     the application to fetch the image, which Nika never does — the run refuses \
                     it before the session opens, nothing sent"
                );
                let fix = "point the entry at a file the engine reads (`{ source: file, path: \
                           <path> }`) inside `permits.fs.read`, or drop it";
                (detail, fix.to_owned())
            }
            _ => continue,
        };
        out.push(RunDeclFinding {
            task: task.to_owned(),
            source: "vision",
            detail,
            fix,
            code: VISION_ROUTE_CODE,
        });
    }
    out
}

/// Scan a workflow for body-level contradictions of `entropy: none`
/// (F-P3). Silent on every other declaration — `ambient` is the honest
/// default, `seeded(N)` names its stream, and an absent `run:` block
/// declares nothing (the status quo can never be a violation).
#[must_use]
pub fn scan_run_decl(wf: &RawWorkflow) -> Vec<RunDeclFinding> {
    let strict = wf
        .run
        .as_ref()
        .is_some_and(|run| run.value.entropy == Some(RunEntropy::None));
    if !strict {
        return Vec::new();
    }
    let mut out = Vec::new();
    for task in &wf.tasks {
        let task = &task.value;
        let id = task.id.value.as_str();
        // A LIVE jitter only: `jitter` defaults true (spec 05 · the
        // anti-thundering-herd default), but the stream is consulted only
        // when a retry can actually fire (attempts > 1) and the backoff
        // is non-zero — a declared-but-dead jitter consumes no entropy.
        let live_jitter = task.retry.as_ref().is_some_and(|retry| {
            let cfg = &retry.value;
            cfg.jitter && cfg.max_attempts > 1 && cfg.backoff_ms > 0
        });
        if live_jitter {
            out.push(RunDeclFinding {
                task: id.to_owned(),
                source: "retry jitter",
                detail: "`entropy: none` demands strict determinism — the retry's backoff reads \
                     the run's jitter stream, a structural entropy source (F-P3)"
                    .to_owned(),
                fix: "set `jitter: false` (the capped backoff alone is deterministic) · or \
                      declare `entropy: { seeded: N }` and name the stream"
                    .to_owned(),
                code: RUN_DECL_CODE,
            });
        }
        let uuid_call = match &task.action {
            RawAction::Invoke(a) => a.tool().is_some_and(|t| t.value == "nika:uuid"),
            RawAction::Agent(a) => a.tools.iter().any(|t| t.value == "nika:uuid"),
            _ => false,
        };
        if uuid_call {
            out.push(RunDeclFinding {
                task: id.to_owned(),
                source: "nika:uuid",
                detail: "`entropy: none` demands strict determinism — `nika:uuid` is non-hermetic \
                     BY DESIGN (v4 is pure entropy · v7 mixes wall time + 74 random bits · a \
                     replay cannot reproduce it)"
                    .to_owned(),
                fix: "drop the uuid call (derive the id from run-seeded data) · or \
                      declare `entropy: { seeded: N }` and accept the seeded lane"
                    .to_owned(),
                code: RUN_DECL_CODE,
            });
        }
    }
    out
}
