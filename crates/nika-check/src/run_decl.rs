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
use nika_schema::selection::task_candidates;
use nika_schema::types::RunEntropy;
use nika_types::access::{AccessProtocol, AccessRequirement, HarnessRuntime};

/// The wire code of a body-level run-declaration contradiction — the
/// dedicated `entropy: none` × structural-source mint (NEP-0010).
pub(crate) const RUN_DECL_CODE: &str = "NIKA-PARSE-028";

/// The wire code of an agent `vision:` the declared route cannot carry as
/// written (spec 02 §Reference images), and of an `images.draw` on a declared
/// route whose application brings an image channel of its own (spec 02
/// §Harness images).
pub(crate) const VISION_ROUTE_CODE: &str = "NIKA-INFER-006";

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
pub(crate) fn scan(wf: &RawWorkflow) -> Vec<RunDeclFinding> {
    let mut out = scan_run_decl(wf);
    out.extend(scan_vision_route(wf));
    out.extend(scan_draw_route(wf));
    out
}

/// Every `agent:` task with each route its selection can take (its own `access:`, else the run's
/// · [`nika_schema::selection`]): one for a literal, one per member of a choice an input picks,
/// each judged as if it were written there. Nothing for a task the file selects no route for: its
/// route resolves at launch, and the run judges it.
fn agent_routes(
    wf: &RawWorkflow,
) -> impl Iterator<Item = (&str, &RawAgentAction, AccessRequirement)> {
    wf.tasks.iter().flat_map(move |task| {
        let agent = match &task.value.action {
            RawAction::Agent(agent) => Some(agent.as_ref()),
            _ => None,
        };
        (agent.into_iter()).flat_map(move |agent| {
            (task_candidates(wf, &task.value).into_iter())
                .map(move |asked| (task.value.id.value.as_str(), agent, asked))
        })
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
        .filter(|(_, agent, _)| {
            (agent.images.as_ref()).is_some_and(|images| images.value.draw.is_some())
        })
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
        let file = "point the entry at a file the engine reads (`{ source: file, path: <path> }`) \
                    inside `permits.fs.read`, or drop it";
        // A profile declared with no protocol selects `acp` (spec 01 §run).
        let implied = asked.protocol.is_none() && asked.profile.is_some();
        let (detail, fix) = match asked.effective_protocol() {
            Some(AccessProtocol::Api) => (
                format!(
                    "`{}: api` runs this `agent:` on the engine's own loop, which \
                     has no session to send `vision:` images to — the run refuses it before the \
                     first request, nothing sent",
                    asked.access_field("protocol")
                ),
                format!(
                    "declare a seat (`{}: {{ via: codex, protocol: acp }}`), or drop `vision:`",
                    asked.access_block()
                ),
            ),
            Some(AccessProtocol::Acp) if url && implied => (
                format!(
                    "`{}` selects `acp`, which runs this `agent:` on a seat, and a \
                     `vision:` `source: url` entry asks the application to fetch the image, which \
                     Nika never does — the run refuses it before the session opens, nothing sent",
                    asked.access_field("profile")
                ),
                file.to_owned(),
            ),
            Some(AccessProtocol::Acp) if url => (
                format!(
                    "`{}: acp` runs this `agent:` on a seat, and a `vision:` \
                     `source: url` entry asks the application to fetch the image, which Nika never \
                     does — the run refuses it before the session opens, nothing sent",
                    asked.access_field("protocol")
                ),
                file.to_owned(),
            ),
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
pub(crate) fn scan_run_decl(wf: &RawWorkflow) -> Vec<RunDeclFinding> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use nika_schema::{FileId, ParseMode, parse};

    fn findings_of(yaml: &str) -> Vec<RunDeclFinding> {
        let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
        scan_run_decl(&wf)
    }

    const HEAD: &str = "nika: w\npermits: { exec: [\"flaky\"] }\n";

    #[test]
    fn entropy_none_times_retry_jitter_is_a_finding() {
        let y = format!(
            "{HEAD}run: {{ entropy: none }}\ntasks:\n  flaky:\n    exec: {{ command: [\"flaky\"] }}\n    retry: {{ max_attempts: 2, backoff_ms: 1000, jitter: true }}\n"
        );
        let f = findings_of(&y);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].wire_code(), "NIKA-PARSE-028");
        assert_eq!(f[0].task, "flaky");
        assert_eq!(f[0].source, "retry jitter");
        assert!(
            f[0].detail.contains("strict determinism"),
            "{}",
            f[0].detail
        );
        assert!(f[0].fix.contains("seeded"), "{}", f[0].fix);
    }

    #[test]
    fn entropy_none_times_uuid_is_a_finding_both_surfaces() {
        let invoke = format!(
            "{HEAD}run: {{ entropy: none }}\ntasks:\n  mint:\n    invoke: {{ tool: \"nika:uuid\" }}\n"
        );
        let f = findings_of(&invoke);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].source, "nika:uuid");
        assert!(f[0].detail.contains("non-hermetic"), "{}", f[0].detail);

        let agent = format!(
            "{HEAD}run: {{ entropy: none }}\ntasks:\n  loop:\n    agent:\n      prompt: \"x\"\n      tools: [\"nika:uuid\"]\n"
        );
        let f = findings_of(&agent);
        assert_eq!(f.len(), 1, "the exact whitelist entry is judged: {f:?}");
    }

    /// A profile declared with no protocol selects `acp`: a `vision:` URL entry is judged as on
    /// a seat, and the finding names the key that selected it.
    #[test]
    fn a_profile_alone_judges_vision_as_on_a_seat() {
        let y = "nika: w\nrun:\n  access: { via: antigravity, profile: brief }\ntasks:\n  look:\n    \
                 agent:\n      prompt: \"x\"\n      vision:\n        - { source: url, url: \
                 \"https://example.com/a.png\" }\n";
        let wf = parse(y, FileId::new(0), ParseMode::Strict).expect("fixture parses");
        let f = scan(&wf);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].source, "vision");
        assert!(
            f[0].detail.starts_with(
                "`run.access.profile` selects `acp`, which runs this `agent:` on a seat"
            ),
            "{}",
            f[0].detail
        );
    }

    /// One agent task `banner` drawing an image under `run`, its route lines.
    fn drawn(run: &str) -> String {
        format!(
            "nika: w\n{run}permits:\n  tools: [\"nika:image_generate\"]\ntasks:\n  banner:\n    \
             agent:\n      prompt: \"x\"\n      images:\n        draw: {{ model: \
             \"openai/gpt-image-2\" }}\n"
        )
    }

    fn draw_findings(run: &str) -> Vec<RunDeclFinding> {
        let wf = parse(&drawn(run), FileId::new(0), ParseMode::Strict).expect("fixture parses");
        scan(&wf)
    }

    /// Spec 02 §Harness images `draw:` · verbs-shape 048 and 049: a declared route whose
    /// application brings an image channel of its own refuses the engine's image tool at check,
    /// `NIKA-INFER-006`, the finding naming the channel. A profile alone, or no protocol at all,
    /// still declares the route.
    #[test]
    fn a_draw_on_a_declared_seat_with_its_own_image_channel_is_refused() {
        for (run, channel) in [
            (
                "run:\n  access: { via: codex, protocol: acp }\n",
                "image bytes on the session",
            ),
            (
                "run:\n  access: { via: antigravity, protocol: acp }\n",
                "a session folder",
            ),
            (
                "run:\n  access: { via: antigravity, profile: brief }\n",
                "a session folder",
            ),
            (
                "run:\n  access: { via: codex }\n",
                "image bytes on the session",
            ),
        ] {
            let f = draw_findings(run);
            assert_eq!(f.len(), 1, "{run}: {f:?}");
            assert_eq!(f[0].wire_code(), "NIKA-INFER-006");
            assert_eq!(f[0].task, "banner");
            assert_eq!(f[0].source, "images draw");
            assert!(
                f[0].detail.contains(&format!("({channel})")),
                "{run}: {}",
                f[0].detail
            );
            assert!(f[0].fix.contains("drop `images.draw:`"), "{}", f[0].fix);
        }
    }

    /// A declared seat the engine serves no tool of its own refuses the draw at check,
    /// `NIKA-INFER-006`, the finding naming the one seat that takes it.
    #[test]
    fn a_draw_on_a_declared_seat_the_engine_does_not_serve_is_refused() {
        for via in [
            "gemini-cli",
            "qwen-code",
            "kimi-code",
            "opencode",
            "copilot",
            "grok-build",
            "acme-agent",
        ] {
            let f = draw_findings(&format!(
                "run:\n  access: {{ via: {via}, protocol: acp }}\n"
            ));
            assert_eq!(f.len(), 1, "{via}: {f:?}");
            assert_eq!(f[0].wire_code(), "NIKA-INFER-006");
            assert_eq!((f[0].task.as_str(), f[0].source), ("banner", "images draw"));
            assert!(
                f[0].detail.contains("`claude-code` seat alone"),
                "{}",
                f[0].detail
            );
            assert!(f[0].fix.contains("drop `images.draw:`"), "{}", f[0].fix);
        }
    }

    /// The `claude-code` seat takes the draw, and an undeclared route resolves at launch: neither
    /// is this lane's. A declared `protocol: api` refuses it on any other route, with a message
    /// that names no seat's image channel.
    #[test]
    fn a_draw_elsewhere_is_not_this_lanes() {
        for run in [
            "run:\n  access: { via: codex, protocol: api }\n",
            "run:\n  access: { via: openai, protocol: api }\n",
        ] {
            let api = draw_findings(run);
            assert_eq!(api.len(), 1, "{run}: {api:?}");
            assert_eq!(api[0].wire_code(), "NIKA-INFER-006");
            assert!(
                api[0].detail.contains("seats no agent session"),
                "{}",
                api[0].detail
            );
        }
        for run in [
            "run:\n  access: { via: claude-code, protocol: acp }\n",
            // `protocol: api` on the served seat is the `images:` refusal's, not this lane's.
            "run:\n  access: { via: claude-code, protocol: api }\n",
            "run:\n  entropy: ambient\n",
            "",
        ] {
            assert!(draw_findings(run).is_empty(), "{run}");
        }
    }

    /// An agent task `look` with a file image under the run's `run` lines and its own `own` block.
    fn looking(run: &str, own: &str) -> Vec<RunDeclFinding> {
        let y = format!(
            "nika: w\ninputs:\n  seat: {{ type: {{ enum: [claude-code, codex] }}, default: \
             claude-code }}\n{run}permits:\n  tools: [\"nika:image_generate\"]\ntasks:\n  look:\n    \
             agent:\n      prompt: \"x\"\n{own}"
        );
        scan(&parse(&y, FileId::new(0), ParseMode::Strict).expect("fixture parses"))
    }

    const SEES: &str = "      vision: [{ source: file, path: \"./a.png\" }]\n";
    const DRAWS: &str = "      images: { draw: { model: \"openai/gpt-image-2\" } }\n";

    /// `vision:` is judged on the task's own route, never the run's, and a key the task leaves
    /// out is absent, never read from the run's (verbs-shape 051, 052, 053).
    #[test]
    fn vision_is_judged_on_the_tasks_own_route() {
        let api = "run:\n  access: { via: openai, protocol: api }\n";
        let seat = "run:\n  access: { via: codex, protocol: acp }\n";
        let own = |access: &str| format!("      access: {access}\n{SEES}");
        assert!(looking(api, &own("{ via: codex, protocol: acp }")).is_empty());
        assert!(
            looking(api, &own("{ via: codex }")).is_empty(),
            "the run's `protocol: api` never merges in"
        );
        let f = looking(seat, &own("{ via: openai, protocol: api }"));
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!((f[0].task.as_str(), f[0].code), ("look", "NIKA-INFER-006"));
        assert!(
            f[0].detail.starts_with("`agent.access.protocol: api` runs"),
            "the field the task wrote: {}",
            f[0].detail
        );
        assert!(f[0].fix.contains("`agent.access: {"), "{}", f[0].fix);
    }

    /// `images.draw` is judged on the task's own route, and each route an input can pick as if
    /// it were written there, whatever the default is (verbs-shape 054 to 057).
    #[test]
    fn a_draw_is_judged_on_the_tasks_own_route_and_on_every_member_of_a_choice() {
        let codex = "run:\n  access: { via: codex, protocol: acp }\n";
        let claude = "run:\n  access: { via: claude-code, protocol: acp }\n";
        let own = |access: &str| format!("      access: {access}\n{DRAWS}");
        assert!(looking(codex, &own("{ via: claude-code, protocol: acp }")).is_empty());
        let picked = "{ via: \"${{ inputs.seat }}\", protocol: acp }";
        for (run, body, field) in [
            (
                claude.to_owned(),
                own("{ via: codex, protocol: acp }"),
                "agent.access.via",
            ),
            (claude.to_owned(), own(picked), "agent.access.via"),
            (
                format!("run:\n  access: {picked}\n"),
                DRAWS.to_owned(),
                "run.access.via",
            ),
        ] {
            let f = looking(&run, &body);
            assert_eq!(f.len(), 1, "codex alone is refused: {f:?}");
            assert_eq!(f[0].code, "NIKA-INFER-006");
            assert!(
                f[0].detail.starts_with(&format!("`{field}: codex` runs")),
                "{}",
                f[0].detail
            );
        }
    }

    /// The check report carries the finding into the conformance surface as `NIKA-INFER-006`
    /// (validation), the code fixtures 048 and 049 expect.
    #[test]
    fn a_draw_route_finding_is_infer_006_on_the_conformance_surface() {
        let wf = parse(
            &drawn("run:\n  access: { via: codex, protocol: acp }\n"),
            FileId::new(0),
            ParseMode::Strict,
        )
        .expect("fixture parses");
        let report = crate::check(&wf);
        let codes: Vec<String> = (report.extra_conformance_codes().iter())
            .map(ToString::to_string)
            .collect();
        assert_eq!(codes, ["NIKA-INFER-006"], "{codes:?}");
        assert!(!report.is_clean());
    }

    #[test]
    fn the_strict_lane_stays_silent_when_the_body_is_clean() {
        // `jitter: false` — the deterministic capped backoff.
        let y = format!(
            "{HEAD}run: {{ entropy: none }}\ntasks:\n  plain:\n    exec: {{ command: [\"flaky\"] }}\n    retry: {{ max_attempts: 3, backoff_ms: 1000, jitter: false }}\n"
        );
        assert!(findings_of(&y).is_empty());
        // A declared-but-DEAD jitter consumes no entropy (the stream is
        // never consulted): single-attempt · or a zero backoff.
        let one_attempt = format!(
            "{HEAD}run: {{ entropy: none }}\ntasks:\n  plain:\n    exec: {{ command: [\"flaky\"] }}\n    retry: {{ max_attempts: 1, backoff_ms: 1000, jitter: true }}\n"
        );
        assert!(
            findings_of(&one_attempt).is_empty(),
            "max_attempts: 1 never retries — the jitter is dead"
        );
        let zero_backoff = format!(
            "{HEAD}run: {{ entropy: none }}\ntasks:\n  plain:\n    exec: {{ command: [\"flaky\"] }}\n    retry: {{ max_attempts: 3, backoff_ms: 0, jitter: true }}\n"
        );
        assert!(
            findings_of(&zero_backoff).is_empty(),
            "backoff_ms: 0 delays nothing — the jitter is dead"
        );
    }

    #[test]
    fn the_jitter_default_is_judged_live() {
        // `jitter` defaults TRUE (spec 05 · anti-thundering-herd) — a bare
        // retry: block under entropy: none IS an entropy claim.
        let y = format!(
            "{HEAD}run: {{ entropy: none }}\ntasks:\n  flaky:\n    exec: {{ command: [\"flaky\"] }}\n    retry: {{ max_attempts: 2, backoff_ms: 1000 }}\n"
        );
        let f = findings_of(&y);
        assert_eq!(f.len(), 1, "the default jitter is a live source: {f:?}");
        assert_eq!(f[0].source, "retry jitter");
    }

    #[test]
    fn other_declarations_and_the_absent_block_never_fire() {
        for run_block in [
            "run: { entropy: { seeded: 42 } }",
            "run: { entropy: ambient }",
        ] {
            let y = format!(
                "{HEAD}{run_block}\ntasks:\n  flaky:\n    exec: {{ command: [\"flaky\"] }}\n    retry: {{ max_attempts: 2, backoff_ms: 1000, jitter: true }}\n"
            );
            assert!(
                findings_of(&y).is_empty(),
                "{run_block} names (or honestly keeps) its stream"
            );
        }
        // No run: block at all — the status quo declares nothing.
        let y = format!(
            "{HEAD}tasks:\n  flaky:\n    exec: {{ command: [\"flaky\"] }}\n    retry: {{ max_attempts: 2, backoff_ms: 1000, jitter: true }}\n"
        );
        assert!(findings_of(&y).is_empty());
    }

    /// The emitted⊆registered ratchet, run-declaration tier (the
    /// `composition.rs` / `permit_taint.rs` pattern): every F-P3 mint the
    /// engine stamps — the check-side 028 here, the parse-side 026/027 in
    /// nika-schema's envelope — must exist in the vendored canon registry.
    #[test]
    fn the_run_decl_codes_are_registered_in_the_canon() {
        let registered: std::collections::BTreeSet<String> = nika_pack::error_codes()
            .into_iter()
            .map(|row| row.code.to_string())
            .collect();
        for code in [
            "NIKA-PARSE-026",
            "NIKA-PARSE-027",
            RUN_DECL_CODE,
            VISION_ROUTE_CODE,
        ] {
            assert!(
                registered.contains(code),
                "`{code}` is not in the canon registry (spec/05-errors.md SSOT)"
            );
        }
    }
}
