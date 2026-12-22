// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Capability-escape detection — does the body FIT the declared `permits:`?
//!
//! Per spec `01-envelope.md` §permits · once `permits:` is present every
//! category is default-deny. F-O8 « absent = zero authority » (NEP-0003):
//! a MISSING block is judged against the EMPTY boundary — every effect
//! escapes with `undeclared: true` (wire code `NIKA-AUTH-006`), a
//! pure-compute body stays clean. This scan flags the
//! **statically-detectable** escapes (`nika check` surface · the runtime
//! `NIKA-SEC-004` catches the dynamic remainder) ·
//!
//! - an `exec:` task under a `false`/omitted permit; an argv `command[0]`
//!   outside the program allowlist; or ANY shell-string command under a
//!   program allowlist (a pipeline can launch any program — runtime parity)
//! - an `invoke:`/`agent` tool outside `permits.tools`
//! - a builtin whose **literal** effect escapes the declared `fs`/`net`
//!   boundary — a `nika:fetch` to an unlisted host (`permits.net.http`),
//!   a `nika:read`/`nika:write` to a path outside `permits.fs.{read,write}`.
//!   These are exactly the two escapes spec `01-envelope.md` §permits names
//!   first (`nika:write ./etc/x outside fs.write` · `nika:fetch` to an
//!   unlisted host). A path/host built from a `${{ }}` value is dynamic and
//!   stays the runtime `NIKA-SEC-004` check.

use nika_cap::ToolGrant;
use nika_schema::raw::{
    RawAction, RawCommand, RawExecAction, RawInvokeAction, RawTask, RawWorkflow,
};
use nika_schema::types::{ExecPermit, Permits};

use crate::destination::{Destinations, HostGrant, host_grant_repair};
use crate::flow::FlowFacts;
// The `*.`-subdomain allowlist glob lives in `nika_types::net` — the SINGLE
// canonical matcher shared with the runtime http effect (`nika-http`) so the
// check-time and run-time verdicts can't drift. The host EXTRACTION is the
// `url` crate (below) on BOTH sides — a string parser disagrees with WHATWG
// normalization (`\`/userinfo/case) and that gap is a boundary bypass.

/// A statically-detectable effect outside the declared boundary.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct CapabilityEscape {
    /// The offending task.
    pub task: String,
    /// The capability category (`exec`, `tools`).
    pub category: &'static str,
    /// Human detail (the specific tool/program that escaped).
    pub detail: String,
    /// The machine-applicable repair, ALWAYS the one idiom
    /// `add "<entry>" to permits.<category-path>` — where « add to »
    /// means: ensure the list at that path exists (creating the block,
    /// or replacing a denying `exec: false` scalar with a list) and
    /// contains the entry. One idiom = the agent repair loop
    /// pattern-matches once and converges (e2e-tested). A host grant on a
    /// request that carries a secret no `egress:` rule lets reach that host
    /// would let the secret reach it: there the repair names the narrow ways
    /// and leaves the new destination to the person who owns the secret, in
    /// words no repair loop applies.
    pub fix: Option<String>,
    /// True when the escape is the SSRF floor (`NIKA-SEC-005`), not the
    /// declared boundary (`NIKA-SEC-004`). Exact loopback literals may
    /// carry a grant `fix`, matching the runtime's explicit loopback
    /// exception. Other floor targets cannot be admitted by a grant.
    /// Additive (`#[non_exhaustive]`).
    pub floor: bool,
    /// True when the escape is judged against the ZERO boundary because
    /// no `permits:` block is declared at all (F-O8 « absent = zero
    /// authority » · the wire code is `NIKA-AUTH-006`): the repair is
    /// DECLARING the block — the `fix` idiom still names the exact entry
    /// (`nika check --infer-permits` writes the whole block in one pass).
    /// Mutually exclusive with `floor` (the floor is permits-independent).
    /// Additive (`#[non_exhaustive]`).
    pub undeclared: bool,
}

/// Scan a workflow for capability escapes. F-O8 « absent = zero
/// authority »: a MISSING `permits:` block is judged against the EMPTY
/// boundary (`Permits::new()` · every effect escapes, flagged
/// `undeclared` → `NIKA-AUTH-006`) — absent is never « nothing to
/// enforce » anymore; a pure-compute body escapes nothing and stays
/// clean (the « declare `permits: {}` » hint owns that case). The
/// SSRF-floor parity check runs UNCONDITIONALLY — the
/// floor itself is independent of `permits:` (spec 05-errors
/// `NIKA-SEC-005`), so a literal fetch to a floor-blocked target is a
/// check-time truth with or without a boundary. Walks every task's main
/// action AND its `on_finally:` cleanup actions — a cleanup runs under
/// the same boundary (and ALWAYS runs, so a blind spot there breaks
/// every run, not just the failure path).
#[must_use]
pub fn scan_escapes(wf: &RawWorkflow) -> Vec<CapabilityEscape> {
    scan_escapes_with(wf, &crate::destination::facts_of(wf))
}

/// The escapes found so far, and the destinations a host grant must ask about.
pub(super) struct Escapes<'a> {
    found: Vec<CapabilityEscape>,
    destinations: &'a Destinations<'a>,
}

impl Escapes<'_> {
    fn push(&mut self, escape: CapabilityEscape) {
        self.found.push(escape);
    }

    /// The repair for `task`'s host grant: plain when the destination is decided for every
    /// secret the request carries, the narrow wording otherwise.
    fn host_grant(&self, task: &str, grant: HostGrant<'_>) -> String {
        host_grant_repair(task, grant, self.destinations.undecided(task).as_ref())
    }
}

/// [`scan_escapes`] over the flow facts `check` already computed for `wf`.
pub(crate) fn scan_escapes_with(wf: &RawWorkflow, flow: &FlowFacts) -> Vec<CapabilityEscape> {
    let destinations = Destinations::of(wf, flow);
    let zero = Permits::new();
    let (permits, undeclared) = if let Some(p) = wf.permits.as_ref() {
        (Some(&p.value), false)
    } else {
        // F-O8 · absent = zero authority: judge the body against ∅.
        (Some(&zero), true)
    };
    let consts = ConstStrings::of(wf);
    let mut out = Escapes {
        found: Vec::new(),
        destinations: &destinations,
    };
    for task in &wf.tasks {
        check_action(&task.value, permits, undeclared, &consts, &mut out);
    }
    let mut escapes = out.found;
    // Dead grants: a literal `permits.net.http` entry the floor always
    // refuses can never take effect — the runtime blocks the target
    // before the allowlist is even consulted. Flagged at the ENTRY (its
    // own yaml site) so the author learns the grant is inert even when
    // every task URL is dynamic. Globs are skipped: `*.internal.example`
    // may match public names, and glob-vs-floor inclusion is DNS
    // knowledge the static pass does not have. An EXACT loopback literal
    // is skipped too (#395): it now TAKES effect — the author's explicit
    // declassification clears the floor for that host — so it is no
    // longer dead; the affirmative statement rides `EffectivePermits::
    // notes`. RFC1918/link-local/metadata entries stay dead-flagged.
    if let Some(net) = permits.and_then(|p| p.net.as_ref()) {
        for entry in &net.http {
            if !entry.contains('*')
                && nika_types::net::host_is_blocked(entry)
                && !nika_types::net::is_exact_loopback_literal(entry)
            {
                escapes.push(CapabilityEscape {
                    task: "permits".to_owned(),
                    category: "net",
                    detail: format!(
                        "permits.net.http entry `{entry}` can never take effect — the \
                         always-on SSRF floor (NIKA-SEC-005) refuses this target \
                         regardless of `permits:`; remove \
                         the entry"
                    ),
                    fix: None,
                    floor: true,
                    undeclared: false,
                });
            }
        }
    }
    if undeclared {
        // F-O8 · every boundary escape above was judged against the ZERO
        // boundary: stamp the class (the wire code maps to NIKA-AUTH-006).
        // Floor escapes keep their own class (NIKA-SEC-005 is
        // permits-independent).
        for e in escapes.iter_mut().filter(|e| !e.floor) {
            e.undeclared = true;
        }
    }
    escapes
}

/// The declared `permits.net.http` entries — empty when no `permits:`
/// block (or no `net:`) is declared. The slice the floor-parity pass
/// feeds [`nika_types::net::loopback_declassified`], mirroring what the
/// runtime hands `nika-http` (`NetBoundary::globs`).
fn net_http(permits: Option<&Permits>) -> &[String] {
    permits
        .and_then(|p| p.net.as_ref())
        .map_or(&[], |n| &n.http)
}

/// Check one task's action against the boundary (the task rides along for
/// its `for_each` collection). The floor half runs even with no `permits:`
/// declared; the boundary half receives the declared block OR the F-O8
/// zero boundary (absent = zero authority · never « nothing to check »).
fn check_action(
    task: &RawTask,
    permits: Option<&Permits>,
    undeclared: bool,
    consts: &ConstStrings,
    out: &mut Escapes<'_>,
) {
    let (id, action) = (task.id.value.as_str(), &task.action);
    if let RawAction::Invoke(a) = action {
        check_net_floor(id, a, permits, consts, out);
    }
    let Some(permits) = permits else { return };
    match action {
        RawAction::Exec(a) => check_exec(id, a, permits, consts, out),
        RawAction::Invoke(a) => {
            let Some(tool) = a.tool() else {
                // A `workflow:` call is not a tool grant — its authority
                // law is containment (child ⊆ parent ∩ declared), owned
                // by the composition lane (NIKA-COMP-002 · spec 14 law 3/4).
                return;
            };
            // NEP-0003: purity belongs to the call, not the tool name.
            // A decide bundle naming a path is an fs effect, like read;
            // a pure call needs no authority under any block form. The
            // nika-cap predicates define literal versus unresolved effects.
            let args = a.args.as_ref().map(|s| &s.value);
            // Declared blocks require proven purity; only absence may defer
            // an unresolved effect slot (the nika-cap predicates own this rule).
            // A `!` line of the block denies a pure call all the same.
            if let Some(line) = denied_by(permits, &tool.value) {
                denied_tool(id, "invoke", &tool.value, line, out);
                return;
            }
            if (undeclared && nika_cap::is_pure_internal_call(&tool.value, args))
                || nika_cap::is_pure_internal_call_proven(&tool.value, args)
            {
                return;
            }
            if permits.allows_tool(&tool.value) {
                // Tool is granted — but it may still reach a host/path
                // outside the fs/net boundary. Check the literal effect.
                // (A tool OUTSIDE permits.tools is already flagged below;
                // re-flagging its effect would double-count.)
                check_builtin_effect(task, a, permits, consts, out);
            } else if undeclared {
                // NEP-0003 laws 1+3 · under the absent block only a
                // STATICALLY visible resource is a check-time refusal; a
                // computed one defers to the runtime (NIKA-SEC-004).
                absent_effect_escape(task, a, &tool.value, consts, out);
            } else {
                escapes_tool(id, "invoke", &tool.value, out);
            }
        }
        RawAction::Agent(a) => {
            check_agent_tools(id, a, permits, undeclared, out);
            check_images_save(id, a, permits, consts, out);
            check_images_draw(id, a, permits, out);
            check_vision_reads(id, &a.vision, Reader::Seat, permits, consts, out);
        }
        RawAction::Infer(a) => {
            check_vision_reads(id, &a.vision, Reader::Provider, permits, consts, out);
        }
        // The message never formats the action: it carries prompts, arguments and secret
        // references.
        #[allow(
            clippy::unreachable,
            reason = "non_exhaustive future variant — enum and checker ship together; fail loud beats silently-wrong output"
        )]
        _ => unreachable!("an action kind this checker does not know"),
    }
}

/// Each entry of an agent's `tools:` against the boundary. Exclusions restrict the whitelist: only
/// a positive rule demands authority, and none for a tool a later exclusion denies.
fn check_agent_tools(
    id: &str,
    a: &nika_schema::raw::RawAgentAction,
    permits: &Permits,
    undeclared: bool,
    out: &mut Escapes<'_>,
) {
    let asked: Vec<&str> = a.tools.iter().map(|tool| tool.value.as_str()).collect();
    for (&tool, held) in asked.iter().zip(permits.tool_grants(&asked)) {
        if tool.starts_with('!') {
            continue;
        }
        if let ToolGrant::Denied(line) = held {
            denied_tool(id, "agent", tool, line, out);
            continue;
        }
        // A whitelist has no call args: declared blocks exempt only
        // names pure for every call; absence keeps runtime deferral.
        if (undeclared && nika_cap::is_pure_internal(tool))
            || nika_cap::pure_internal_for_all_calls(tool)
        {
            continue;
        }
        if held == ToolGrant::Granted {
            check_agent_fs(id, tool, permits, out);
        } else {
            escapes_tool(id, "agent", tool, out);
        }
    }
}

/// `images: { save: }` (spec 02 §Harness images): the engine writes the received bytes there,
/// so a literal path (or a bare const) is judged against `permits.fs.write` before the run —
/// every path the save can take, the first and its `-n` siblings
/// ([`nika_types::access::harness_image_paths`]): an exact-file grant holds the first image
/// and not the second, which the run would refuse after writing the first. Which file a
/// rendered path names stays the runtime's `NIKA-SEC-004`; an `fs.write` that grants no path
/// refuses every value, after a paid turn, so it is refused here. Under an absent block the
/// zero boundary refuses both (stamped `NIKA-AUTH-006` by the caller).
fn check_images_save(
    id: &str,
    a: &nika_schema::raw::RawAgentAction,
    permits: &Permits,
    consts: &ConstStrings,
    out: &mut Escapes<'_>,
) {
    let Some(save) = a.images.as_ref().and_then(|i| i.value.save.as_ref()) else {
        return;
    };
    let path = if save.value.contains("${{") {
        let Some(path) = consts.resolve(&save.value) else {
            if grants_no_path(permits, true) {
                out.push(computed_path_escape(id, "images.save", "fs.write"));
            }
            return;
        };
        path.to_owned()
    } else {
        save.value.clone()
    };
    let outside = nika_types::access::harness_image_paths(&path)
        .into_iter()
        .enumerate()
        .find(|(_, path)| !permits.allows_path(path, true));
    if let Some((index, outside)) = outside {
        let field = match index {
            0 => "images.save".to_owned(),
            n => format!("images.save · image {}", n + 1),
        };
        out.push(fs_escape(
            id,
            &field,
            &outside,
            "fs.write",
            permits,
            true,
            Opener::EngineSet,
        ));
    }
}

/// `images: { draw: }` (spec 02 §Harness images · spec 10): every call of the image tool the
/// engine serves the seat runs `nika:image_generate`, so the draw carries that builtin's `tools`
/// effect, judged against `permits.tools` by the one matcher an `invoke:` meets (a glob admits
/// it). Under an absent block the zero boundary refuses it (stamped `NIKA-AUTH-006` by the
/// caller); outside a declared one it is `NIKA-SEC-004`. The references a call names are judged
/// at run, each against `permits.fs.read` before it is opened.
fn check_images_draw(
    id: &str,
    a: &nika_schema::raw::RawAgentAction,
    permits: &Permits,
    out: &mut Escapes<'_>,
) {
    let draws = (a.images.as_ref()).is_some_and(|images| images.value.draw.is_some());
    let tool = nika_schema::raw::RawAgentDraw::TOOL;
    if !draws || permits.allows_tool(tool) {
        return;
    }
    match denied_by(permits, tool) {
        Some(line) => denied_tool(id, "agent `images.draw`", tool, line, out),
        None => escapes_tool(id, "agent `images.draw`", tool, out),
    }
}

/// The `source: file` paths of a task's `vision:` list, in order (spec 02 §Vision inputs ·
/// §Reference images): each one a file the engine reads and sends, to the provider for an
/// `infer:`, to the seat's application for an `agent:`. A `source: url` is not an fs effect,
/// and a source form this build does not know is never read (the run refuses it unwired
/// before any read), so neither is yielded.
pub(super) fn vision_files(
    vision: &[nika_schema::source::Spanned<nika_schema::raw::VisionInput>],
) -> impl Iterator<Item = &nika_schema::source::Spanned<String>> {
    vision.iter().filter_map(|item| match &item.value {
        nika_schema::raw::VisionInput::File { path } => Some(path),
        _ => None,
    })
}

/// `vision:` files (spec 02 §Vision inputs): the engine reads each `source: file` path and
/// sends its bytes to the provider, a read of the `nika:read` class, so a literal path (or a
/// whole bare const) is judged against `permits.fs.read` before the run. Which file a rendered
/// path names stays the runtime's `NIKA-SEC-004`; whether the boundary grants ANY read does
/// not (the waiver rule in `lib.rs`): an empty `fs.read` refuses every rendered value, so it is
/// refused here, once per task. Under an absent block the zero boundary refuses both (stamped
/// `NIKA-AUTH-006` by the caller).
fn check_vision_reads(
    id: &str,
    vision: &[nika_schema::source::Spanned<nika_schema::raw::VisionInput>],
    reader: Reader,
    permits: &Permits,
    consts: &ConstStrings,
    out: &mut Escapes<'_>,
) {
    let mut rendered = false;
    for path in vision_files(vision) {
        match judgeable_str(consts, &path.value) {
            Some(path) if !permits.allows_path(&path, false) => {
                let opener = Opener::Engine { descends: false };
                let escape = fs_escape(id, "vision", &path, "fs.read", permits, false, opener);
                out.push(reader.told(escape));
            }
            Some(_) => {}
            None => rendered = true,
        }
    }
    if rendered && grants_no_path(permits, false) {
        out.push(reader.told(computed_path_escape(id, "vision", "fs.read")));
    }
}

/// Who receives a `vision:` file's bytes: the provider of an `infer:`, or the application on
/// an `agent:`'s seat (spec 02 §Reference images), which its refusal names.
#[derive(Clone, Copy)]
enum Reader {
    /// An `infer:`'s provider.
    Provider,
    /// An `agent:`'s seat.
    Seat,
}

impl Reader {
    /// The escape as this reader's refusal: an agent's says where the bytes go.
    fn told(self, mut escape: CapabilityEscape) -> CapabilityEscape {
        if matches!(self, Self::Seat) {
            escape
                .detail
                .push_str(" · an agent's `vision:` image reaches the seat's application");
        }
        escape
    }
}

/// Whether the boundary's `fs` side (`fs.write` when `write`, else `fs.read`) admits no path at
/// all: an absent `fs:` category, or an empty list.
fn grants_no_path(permits: &Permits, write: bool) -> bool {
    permits.fs.as_ref().is_none_or(|fs| {
        if write {
            fs.write.is_empty()
        } else {
            fs.read.is_empty()
        }
    })
}

/// A file the engine itself reads or writes for the task (a `vision:` file, an `images.save`) at
/// a path computed at run time, under a `side` that grants no path. WHICH path is unknowable here;
/// whether ANY path is granted is a set-emptiness test, decidable without the value (the
/// `check_net_effect` precedent): the run is refused whatever the value turns out to be.
fn computed_path_escape(id: &str, field: &str, side: &'static str) -> CapabilityEscape {
    CapabilityEscape {
        task: id.to_owned(),
        category: "fs",
        detail: format!(
            "`{field}` names a file at a path computed at run time, and permits.{side} grants \
             none — every path is outside an empty grant, so the run is refused whatever the \
             value turns out to be"
        ),
        fix: Some(format!(
            "grant the paths the task may name in permits.{side} (`nika check --infer-permits` \
             names the computed path for review)"
        )),
        floor: false,
        undeclared: false,
    }
}

/// A granted tool with an empty required fs side has no possible legal target.
fn check_agent_fs(id: &str, tool: &str, permits: &Permits, out: &mut Escapes<'_>) {
    let Some((reads, writes)) = nika_cap::required_fs_directions(tool) else {
        return;
    };
    for (active, write, side) in [(reads, false, "fs.read"), (writes, true, "fs.write")] {
        if active && grants_no_path(permits, write) {
            out.push(CapabilityEscape {
                task: id.to_owned(),
                category: "fs",
                detail: format!("agent tool `{tool}` requires {side}, but that side grants no paths"),
                fix: Some(format!("grant the intended paths in permits.{side}, or remove `{tool}` from the agent tools")),
                floor: false,
                undeclared: false,
            });
        }
    }
}

/// The check≡run SSRF-floor parity pass (battery finding F3 · issue #395):
/// a literal net-egress URL whose host the always-on floor refuses can
/// NEVER succeed at run — `check` blessing it was a false green. Fires on
/// the same static knowledge the runtime's static layer has (the
/// `localhost` family · metadata names · literal-IP ranges, via the ONE
/// `nika_types::net::host_is_blocked` oracle `nika-http` enforces with);
/// a public DNS name that resolves privately stays the runtime
/// `GuardedResolver`'s half. A grant `fix` is offered only for the ONE
/// carve-out (#395 · same-PR as the runtime's): an EXACT loopback literal in the declared
/// `permits.net.http` declassifies the floor for that host — the shared
/// `loopback_declassified` predicate `nika-http` enforces with, so the
/// escape stops firing exactly where the run stops refusing.
fn check_net_floor(
    id: &str,
    a: &RawInvokeAction,
    permits: Option<&Permits>,
    consts: &ConstStrings,
    out: &mut Escapes<'_>,
) {
    let Some(BuiltinEffect::Net { url_arg }) = builtin_effect(a) else {
        return;
    };
    let Some(tool_ref) = a.tool() else {
        return; // builtin_effect is None for workflow: — unreachable belt
    };
    if let Some(host) = judgeable_arg(consts, a, url_arg)
        .as_deref()
        .and_then(url_host)
        && nika_types::net::host_is_blocked(&host)
        && !nika_types::net::loopback_declassified(net_http(permits), &host)
    {
        let tool = tool_ref.value.as_str();
        let loopback = nika_types::net::is_exact_loopback_literal(&host);
        let detail = if loopback {
            format!(
                "`{tool}` loopback host `{host}` is refused by the SSRF floor \
                 (NIKA-SEC-005) until that exact host is declared in `permits.net.http`; \
                 a wildcard or a different loopback host does not grant it"
            )
        } else {
            format!(
                "`{tool}` host `{host}` is refused by the always-on SSRF floor \
                 (NIKA-SEC-005): this target cannot be admitted by `permits:` — \
                 point the task at a public host"
            )
        };
        out.push(CapabilityEscape {
            task: id.to_owned(),
            category: "net",
            detail,
            fix: loopback.then(|| out.host_grant(id, HostGrant::Literal(&host))),
            floor: true,
            undeclared: false,
        });
    }
}

/// Record a tool-surface escape (`invoke`/`agent` tool outside the grant).
///
/// When the tool is a `nika:`-prefixed name that is NOT a canonical
/// builtin, the grant fix is withheld — the rename (the `unknown_tools`
/// finding's did-you-mean) owns the repair; recommending a grant for a
/// tool that does not exist would steer the agent loop into a phantom
/// permits entry.
fn escapes_tool(id: &str, surface: &str, tool: &str, out: &mut Escapes<'_>) {
    let is_phantom_builtin = tool
        .strip_prefix("nika:")
        .is_some_and(|name| !nika_catalog::all_builtins().iter().any(|b| b.name == name));
    out.push(CapabilityEscape {
        task: id.to_owned(),
        category: "tools",
        detail: format!("{surface} tool `{tool}` is outside permits.tools"),
        fix: (!is_phantom_builtin).then(|| format!("add \"{tool}\" to permits.tools")),
        floor: false,
        undeclared: false,
    });
}

/// The `!` line of `permits.tools` that denies the tool `tool`.
fn denied_by<'a>(permits: &'a Permits, tool: &str) -> Option<&'a str> {
    match permits.tool_grants(&[tool]).pop() {
        Some(ToolGrant::Denied(line)) => Some(line),
        _ => None,
    }
}

/// Record a tool the `!` line `line` of `permits.tools` denies, asked for by `tool`, a tool id or
/// an entry of an agent's `tools:`. The repair is never a grant: an agent's glob takes the same `!`
/// line in its own list, and a call the file denies is changed, or the line that denies it is, by
/// the file's author.
fn denied_tool(id: &str, surface: &str, tool: &str, line: &str, out: &mut Escapes<'_>) {
    let fix = if surface == "agent" && tool.contains('*') {
        format!("add \"{line}\" to the agent's `tools:`, after \"{tool}\"")
    } else {
        format!(
            "use a tool the file grants; only its author can decide to remove \"{line}\" from \
             permits.tools"
        )
    };
    out.push(CapabilityEscape {
        task: id.to_owned(),
        category: "tools",
        detail: format!("{surface} tool `{tool}` is denied by `{line}` in permits.tools"),
        fix: Some(fix),
        floor: false,
        undeclared: false,
    });
}

/// NEP-0003 law 1 (with law 3) · the escape of a non-pure tool under an
/// ABSENT block. Only a statically visible resource counts at check time:
/// a literal URL is a `net` escape, a literal path an `fs` one, and every
/// other non-pure tool (chart · image/tts · mcp:* · unknown) is a `tools`
/// escape. A computed url/path is the runtime boundary's (NIKA-SEC-004).
fn absent_effect_escape(
    task: &RawTask,
    a: &RawInvokeAction,
    tool: &str,
    consts: &ConstStrings,
    out: &mut Escapes<'_>,
) {
    let id = task.id.value.as_str();
    // THE RESOURCE defers; THE TOOL AUTHORITY does not.
    //
    // Both arms below used to `return` on an unjudgeable argument, which
    // dropped the whole finding — including a conjunct that never depended on
    // the argument. Under an ABSENT `permits:` block F-O8 makes every category
    // empty, so `permits.tools` grants nothing and the invoke cannot run
    // WHATEVER the url or path turns out to be. That is a certainty, not a
    // guess, and it was being waived along with the part that genuinely is one.
    //
    // Measured 2026-07-29, one cell of a four-cell matrix:
    //
    //   literal url            · no permits   check AUTH-006 · run AUTH-006
    //   `${{ const.x }}`       · no permits   check AUTH-006 · run AUTH-006
    //   `${{ const.x }}/tail`  · no permits   check GREEN    · run SEC-004
    //   `${{ const.x }}/tail`  · permits: {}  check SEC-004  · run SEC-004
    //
    // A shipped template sat in the green cell. Interpolating a const into a
    // LARGER string is not a bare reference, so it stays dynamic — correctly —
    // and the tool conjunct went down with it.
    //
    // Per the waiver rule in `lib.rs`: the sub-question that survives is « is
    // this tool granted at all », which is a set-emptiness test. « which host
    // or path » is the part that really does belong to the runtime, and it
    // still does.
    match builtin_effect(a) {
        Some(BuiltinEffect::Net { url_arg }) => {
            let Some(url) = judgeable_arg(consts, a, url_arg) else {
                escapes_tool(id, "invoke", tool, out);
                return;
            };
            let host = url_host(&url);
            let grant = HostGrant::WithTool {
                tool,
                host: host.as_deref(),
            };
            let fix = out.host_grant(id, grant);
            out.push(CapabilityEscape {
                task: id.to_owned(),
                category: "net",
                detail: format!(
                    "invoke `{tool}` with a literal URL under an absent `permits:` block"
                ),
                fix: Some(fix),
                floor: false,
                undeclared: false,
            });
        }
        Some(BuiltinEffect::Fs {
            path_arg,
            walk_root,
            ..
        }) => {
            let Some(paths) = judgeable_paths(consts, task, a, path_arg, walk_root) else {
                escapes_tool(id, "invoke", tool, out); // the decidable conjunct
                return;
            };
            absent_fs_escapes(id, tool, &paths, out);
        }
        _ => escapes_tool(id, "invoke", tool, out),
    }
}

/// The `fs` escapes of a task's judged paths under an ABSENT block. The
/// sentence of a path that stays in the workspace names no path, so the
/// known elements of a `for_each` share one finding; a path that leaves the
/// workspace is named, and has its own.
fn absent_fs_escapes(id: &str, tool: &str, paths: &[String], out: &mut Escapes<'_>) {
    let mut inside_said = false;
    for path in paths {
        // G-09 (declared boundary) already withholds the grant-this-path
        // shovel for a workspace escape. The ABSENT-block AUTH-006
        // companion still said « and the path to permits.fs », and
        // `--infer-permits` wrote `/etc/passwd` into the paste block
        // (persona 7 · 2026-08-22 · applying the printed repair
        // greened a host-file read). The tool conjunct stays; the
        // path never does.
        let escaping = path_escapes_workspace(path);
        if !escaping && inside_said {
            continue;
        }
        inside_said |= !escaping;
        out.push(CapabilityEscape {
            task: id.to_owned(),
            category: "fs",
            detail: if escaping {
                format!(
                    "invoke `{tool}` with a literal path under an absent `permits:` \
                     block — `{path}` escapes the workspace, so the repair is never \
                     a grant of that path"
                )
            } else {
                format!("invoke `{tool}` with a literal path under an absent `permits:` block")
            },
            fix: Some(if escaping {
                format!("add \"{tool}\" to permits.tools")
            } else {
                format!("add \"{tool}\" to permits.tools and the path to permits.fs")
            }),
            floor: false,
            undeclared: false,
        });
    }
}

/// An `exec:` task under a `permits:` boundary. A `false`/omitted permit
/// denies any exec; a program allowlist verifies `argv[0]` of the ARRAY
/// form only — the shell-string form under an allowlist is an escape by
/// FORM (runtime parity: dispatch refuses that pairing wholesale). Under
/// the ABSENT block (F-O8 · zero authority) EVERY form escapes: NEP-0003
/// law 1 puts the exec CAPABILITY in `Required` the moment an exec task
/// sits in the body, whatever the command form — law 3's runtime deferral
/// owns the dynamic VALUE cases (which program · which host), never the
/// category question, which ∅ decides.
fn check_exec(
    id: &str,
    action: &RawExecAction,
    permits: &Permits,
    consts: &ConstStrings,
    out: &mut Escapes<'_>,
) {
    let command = &action.command;
    if !permits.allows_exec() {
        // NEP-0003 law 1 · the category refusal is statically decidable
        // under the zero boundary (∅ grants nothing — the run is refused
        // before spawn whatever the command turns out to be), so EVERY
        // form escapes here: argv literal, computed argv, shell string.
        // (The 2026-08-04 probe: the shell spelling passed GREEN while
        // the argv twin was refused — the gate blocked the verifiable
        // door and opened the unverifiable one. The runtime refused
        // both; this restores check≡run.)
        out.push(CapabilityEscape {
            task: id.to_owned(),
            category: "exec",
            detail: "exec task under a boundary that forbids shells".to_owned(),
            // same `add … to …` idiom as every other fix — applied to a
            // denying `exec: false`, « add » means replace it with the list.
            // ARGV form only: a program allowlist never verifies a shell
            // string (the runtime refuses that pairing), so suggesting one
            // for a Shell command would write a self-refusing boundary.
            fix: match command {
                RawCommand::Argv(_) => {
                    judgeable_program(command, consts).map(|p| format!("add \"{p}\" to permits.exec"))
                }
                RawCommand::Shell(_) => None,
            #[allow(
                clippy::unreachable,
                reason = "non_exhaustive future variant — enum and checker ship together; fail loud beats silently-wrong output"
            )]
            _ => unreachable!("unknown exec command form"),
            },
            floor: false,
            undeclared: false,
        });
        return;
    }
    if let Some(ExecPermit::Programs(_)) = permits.exec.as_ref() {
        // Runtime parity: a program allowlist verifies argv[0] — and ONLY
        // argv[0]. The dispatch refuses the shell-string form under an
        // allowlist wholesale (a pipeline can launch any program), so the
        // pairing is an escape by FORM, before any leading-token look —
        // statically detectable, so check-time (spec 01 §permits rule 8).
        if matches!(command, RawCommand::Shell(_)) {
            out.push(CapabilityEscape {
                task: id.to_owned(),
                category: "exec",
                detail: "a shell-string command cannot be verified against a \
                         `permits.exec` program allowlist (a pipeline can \
                         launch any program) — use the array form"
                    .to_owned(),
                // No machine fix: widening the permit would not make the
                // string form verifiable; the fix is rewriting the command.
                fix: None,
                floor: false,
                undeclared: false,
            });
            return;
        }
        if let Some(program) = judgeable_program(command, consts)
            && !permits.allows_program(program)
        {
            out.push(CapabilityEscape {
                task: id.to_owned(),
                category: "exec",
                detail: format!("program `{program}` is outside permits.exec allowlist"),
                fix: Some(format!("add \"{program}\" to permits.exec")),
                floor: false,
                undeclared: false,
            });
        }
    }
    check_exec_net(id, command, permits, consts, out);
    check_exec_fs(id, action, permits, consts, out);
}

/// The fs arm of the exec fit — the twin of [`check_exec_net`], written
/// for the same sentence one boundary over.
///
/// The runtime jails every `exec:` child to the DECLARED `permits.fs` set
/// (`nika-exec-runner::sandbox_spec::spec_of` copies `fs.read` straight
/// into the sandbox spec). So an interpreter invoked on a script the jail
/// does not admit cannot OPEN its own script. Measured 2026-08-20 on
/// seatbelt, every row of this table by running it:
///
/// ```text
/// permits.fs.read   argv                       cwd:    run     check was
/// ───────────────   ────                       ────    ───     ─────────
/// []                ["bash","leg.sh"]          —       126     ✔ green
/// ["leg.sh"]        ["bash","leg.sh"]          —         0     ✔ green
/// ["data/**"]       ["bash","leg.sh"]          —       126     ✔ green
/// ["sub"]           ["bash","sub/leg.sh"]      —         0     ✔ green
/// ["sub/**"]        ["bash","inner.sh"]        sub       0     ✔ green
/// ["sub/inn*"]      ["bash","sub/leg.sh"]      —         0     ✔ green
/// ```
///
/// Three of those six audited ✔ on all fourteen lanes and then RAN as
/// `✔ leg` with rc 0 while the leg had exited **126** with empty stdout —
/// a success rendered over a script that never opened. That is the class
/// this arm closes, and the last three rows are why it is careful.
///
/// The verdict is [`Permits::jail_admits_read`], NOT `allows_path`: the
/// jail hands a bare directory grant to the launcher as a bind subpath, so
/// it opens the subtree (row 4), and an arm judging by the stricter
/// lexical walk would redden files the run executes. See that method for
/// the divergence in full.
///
/// SCOPE — the decidable sub-question, and the ones it deliberately leaves
/// (a waiver that does not name its decidable half is a defect):
///
/// - **DECIDED** · an argv of literals or bare immutable string constants
///   whose program is an INTERPRETER, on its script positional through a
///   literal `cwd:`. Reading that exact path is a property of the
///   interpreter, not a guess about the program's semantics —
///   [`nika_types::exec::interpreter_script_operand`] walks the same table
///   the exec floor walks, so the two cannot drift.
/// - **DECIDED** · the same known argv whose program is FILE PLUMBING
///   (native-first/002 · [`nika_cap::FILE_PLUMBING_PROGRAMS`]) AND whose
///   operand leaves the workspace. `permits.exec: ["cat"]` grants the
///   program, not a host-file read (B05 / B29 · issue 1295). An in-tree
///   relative (`cat README.md`) stays the runtime jail's — the door is
///   the escaping face, not every cat.
/// - **LEFT** · every other argv operand. Whether `echo hello.txt` names
///   a path, or `rm -f x` writes it, or `docker ps --format {{.Names}}`
///   names a path at all, is the PROGRAM's semantics. Those stay the
///   runtime jail's verdict, exactly as the PERMITS panel says.
/// - **LEFT** · a templated `cwd:`. The script's resolved identity is not
///   knowable, so no claim holds. An earlier draft of this arm ignored
///   `cwd:` and reddened all seven tasks of a real workflow whose every
///   `exec:` runs a script relative to a computed working directory.
/// - **DECIDED** · a literal shell line whose tokens are file-plumbing +
///   a host path (`cat /etc/passwd` under `exec: true`). Templated
///   file-plumbing is also this door when the jail would refuse a host
///   dump (`/etc/passwd`); an explicit host grant is the operator's act.
/// - **LEFT** · an unresolved program or operand on a non-plumbing
///   program — the run re-judges the resolved argv.
fn check_exec_fs(
    id: &str,
    action: &RawExecAction,
    permits: &Permits,
    consts: &ConstStrings,
    out: &mut Escapes<'_>,
) {
    let cwd = action.cwd.as_ref().map(|c| c.value.as_str());
    let admits_host = permits.jail_admits_read("/etc/passwd");
    let child = Opener::Child;
    if let RawCommand::Shell(line) = &action.command {
        if let Some(path) = nika_cap::file_plumbing_host_escape_shell(&line.value, cwd, |p| {
            permits.jail_admits_read(p)
        }) {
            out.push(fs_escape(
                id, "shell", &path, "fs.read", permits, false, child,
            ));
        } else if !admits_host && nika_cap::file_plumbing_computed_shell(&line.value) {
            out.push(computed_plumbing_escape(id, None));
        }
        return;
    }
    let Some(operands) = resolve_const_argv(&action.command, consts) else {
        return;
    };
    let operands: Vec<_> = operands.collect();
    let Some((program, args)) = operands.split_first() else {
        return;
    };
    if program.contains("${{") {
        return; // the resolved program is the RUN's verdict
    }
    if args.iter().any(|a| a.contains("${{")) {
        if !admits_host && nika_cap::file_plumbing_computed_operand(program, args) {
            out.push(computed_plumbing_escape(id, Some(program)));
        }
        return;
    }
    if let Some(script) = nika_types::exec::interpreter_script_operand(program, args) {
        let Some(resolved) = resolve_against_cwd(script, cwd) else {
            return; // a computed cwd makes the script's identity unknowable
        };
        if permits.jail_admits_read(&resolved) {
            return;
        }
        out.push(fs_escape(
            id, program, &resolved, "fs.read", permits, false, child,
        ));
        return;
    }
    // B05 / B29 · issue 1295 — native-first/002 is the door for a host
    // dump: `cat` of an escaping path is an fs escape, never a granted
    // program doing what programs do.
    if let Some(path) =
        nika_cap::file_plumbing_host_escape(program, args, cwd, |p| permits.jail_admits_read(p))
    {
        out.push(fs_escape(
            id, program, path, "fs.read", permits, false, child,
        ));
    }
}

/// The net arm of the exec fit (the 2026-07-29 audit · run 5 · D1): an
/// exec whose argv carries a literal or bare immutable constant URL (or
/// whose shell line carries a literal URL) judges the host like an invoke
/// (one boundary, one voice — measured:
/// `exec: ["curl", "https://evil.example.com"]` outside `permits.net.http`
/// passed check clean and died only at the OS sandbox — check-green,
/// run-refused on a statically decidable class). Where the form itself is
/// already refused (a shell line under a program allowlist · SEC-004) the
/// net question is moot and this arm never runs; an admissible shell line
/// is scanned for standalone URL tokens only — a conservative read that
/// can miss obfuscation but never falsely refuses (the fit lane's own
/// law); the runtime sandbox owns everything deeper.
fn check_exec_net(
    id: &str,
    command: &RawCommand,
    permits: &Permits,
    consts: &ConstStrings,
    out: &mut Escapes<'_>,
) {
    for tok in exec_url_tokens(command, consts) {
        let Some(host) = exec_url_host(tok) else {
            continue;
        };
        if nika_types::net::host_is_blocked(&host) {
            continue; // the SSRF floor names it already (one voice, never twice)
        }
        if !permits.allows_host(&host) {
            out.push(CapabilityEscape {
                task: id.to_owned(),
                category: "net",
                detail: format!("exec URL host `{host}` is outside permits.net.http"),
                fix: Some(out.host_grant(id, HostGrant::Literal(&host))),
                floor: false,
                undeclared: false,
            });
        }
    }
}

/// The URL tokens an `exec:` carries, as the net arm above reads them: an
/// argv element (a bare immutable const resolved, anything else verbatim)
/// or a standalone token of a shell line, kept when it opens with an
/// `http(s)://` scheme. ONE scan for the fit lane and the permits
/// inference (issue 1597): the block the inference writes is judged on the
/// very tokens it was derived from.
pub(super) fn exec_url_tokens<'a>(
    command: &'a RawCommand,
    consts: &'a ConstStrings,
) -> Vec<&'a str> {
    let tokens: Vec<&str> = match command {
        RawCommand::Argv(parts) => parts
            .iter()
            .map(|p| judgeable_operand(&p.value, consts).unwrap_or(&p.value))
            .collect(),
        RawCommand::Shell(line) => line.value.split_whitespace().collect(),
        #[allow(
            clippy::unreachable,
            reason = "non_exhaustive future variant — enum and checker ship together; fail loud beats silently-wrong output"
        )]
        _ => unreachable!("unknown exec command form"),
    };
    tokens
        .into_iter()
        .filter(|tok| tok.starts_with("http://") || tok.starts_with("https://"))
        .collect()
}

/// The host the net arm judges for one of those tokens, when a static read
/// pins it. WHATWG admits `$`, `{` and `}` in a domain, so
/// `https://${{inputs.host}}/` parses with the template TEXT as its host:
/// that host is computed, the run's verdict (its taint judge and the exec
/// egress proxy see the resolved value), never an entry to ask for. The
/// check asked for `"${{inputs.host}}"` in `permits.net.http` (issue 1597).
pub(super) fn exec_url_host(tok: &str) -> Option<String> {
    url_host(tok).filter(|host| !host.contains("${{"))
}

/// The fine-grained effect table lives in `nika-cap` beside the coarse
/// policy projection (W4 · one home for both tables — the same 15k
/// extraction pressure as shape.rs 2026-07-07); this seam re-exports it
/// so every consumer (escape scan · inference · declass) keeps ONE
/// import site.
pub(super) use nika_cap::BuiltinEffect;

/// Classify a builtin invoke's statically-checkable effect — the
/// `RawInvokeAction` adapter over [`nika_cap::builtin_effect`].
pub(super) fn builtin_effect(a: &RawInvokeAction) -> Option<BuiltinEffect> {
    let tool = a.tool()?;
    nika_cap::builtin_effect(&tool.value, a.args.as_ref().map(|s| &s.value))
}

/// The `nika:chart` `compile_to: vega_lite` second gated file — the
/// `RawInvokeAction` adapter over [`nika_cap::chart_vl_sibling`].
pub(super) fn chart_vl_sibling(a: &RawInvokeAction) -> Option<String> {
    let tool = a.tool()?;
    nika_cap::chart_vl_sibling(&tool.value, a.args.as_ref().map(|s| &s.value))
}

/// That second gated file for ONE judged `out`. The scan judges an `out`
/// that is a literal, a whole const or an element of a known `for_each`,
/// and only the first is a literal in the args: the one derivation
/// ([`nika_cap::chart_vl_sibling`]) is asked with the judged path in its
/// place, beside the call's own `compile_to` (the two arguments it reads).
/// `None` when the call writes no sibling.
pub(super) fn chart_vl_sibling_for(a: &RawInvokeAction, out: &str) -> Option<String> {
    let compile_to = a.args.as_ref()?.value.get("compile_to")?;
    let args = serde_json::json!({ "compile_to": compile_to, "out": out });
    nika_cap::chart_vl_sibling(&a.tool()?.value, Some(&args))
}

/// Check a builtin invoke's fs/net effect KNOWN before the run against the
/// boundary, per the [`builtin_effect`] classification. Any other
/// `${{ }}`-built arg is dynamic → the runtime `NIKA-SEC-004` check.
fn check_builtin_effect(
    task: &RawTask,
    a: &RawInvokeAction,
    permits: &Permits,
    consts: &ConstStrings,
    out: &mut Escapes<'_>,
) {
    let Some(tool_ref) = a.tool() else {
        return; // a workflow: call is the composition lane's (COMP-002)
    };
    let (id, tool) = (task.id.value.as_str(), tool_ref.value.as_str());
    check_secondary_reads(id, tool, a, permits, consts, out);
    match builtin_effect(a) {
        Some(BuiltinEffect::Net { url_arg }) => {
            check_net_effect(id, tool, a, permits, consts, url_arg, out);
        }
        Some(BuiltinEffect::Fs {
            path_arg,
            reads,
            writes,
            recursive,
            walk_root,
        }) => {
            // A glob's arg is a PATTERN · the path the runtime opens is its
            // walk root. Judging the pattern itself would ask the undecidable
            // question the table's doc rejects. A whole `${{ item }}` over a
            // collection known before the run is judged once per element.
            let Some(paths) = judgeable_paths(consts, task, a, path_arg, walk_root) else {
                return;
            };
            let opener = Opener::Engine {
                descends: recursive,
            };
            let faces = [(reads, false, "fs.read"), (writes, true, "fs.write")];
            for path in &paths {
                for (active, dir_writes, cat) in faces {
                    if active && !permits.allows_path(path, dir_writes) {
                        out.push(if path.is_empty() {
                            names_no_file(id, tool, a, path_arg, cat)
                        } else {
                            fs_escape(id, tool, path, cat, permits, dir_writes, opener)
                        });
                    }
                }
                // The chart vega sibling is a SECOND gated write — same
                // boundary test as the artifact itself, beside each one.
                if let Some(vl) = chart_vl_sibling_for(a, path)
                    && !permits.allows_path(&vl, true)
                {
                    let opener = Opener::Engine { descends: false };
                    let mut esc = fs_escape(id, tool, &vl, "fs.write", permits, true, opener);
                    esc.detail =
                        format!("`{tool}` vega sibling `{vl}` is outside permits.fs.write");
                    out.push(esc);
                }
            }
        }
        None => {}
    }
}

/// The READ slots the single `path_arg` leaves out ([`nika_cap::secondary_read_slots`] ·
/// `image_fx` `input`, `image_compose` `inputs[]`, `chart` `data.path`, `image_generate`
/// `image`, `mask` and `images[]`, `fetch` `multipart[].path`): each literal or whole
/// bare-const path is judged as a read against `permits.fs.read`, BEFORE anything runs —
/// the gauntlet's C-D1 gap (a read the check never modelled, refused only
/// at run) is not repeated. A templated element is the run's
/// `NIKA-SEC-004`; the finding names the slot, so a sheet of many inputs
/// says which one escapes.
fn check_secondary_reads(
    id: &str,
    tool: &str,
    a: &RawInvokeAction,
    permits: &Permits,
    consts: &ConstStrings,
    out: &mut Escapes<'_>,
) {
    for (slot, value) in nika_cap::secondary_read_slots(tool, a.args.as_ref().map(|s| &s.value)) {
        let Some(path) = judgeable_value(consts, value) else {
            continue;
        };
        if !permits.allows_path(&path, false) {
            let opener = Opener::Engine { descends: false };
            let mut esc = fs_escape(id, tool, &path, "fs.read", permits, false, opener);
            esc.detail =
                esc.detail
                    .replacen(&format!("`{tool}` "), &format!("`{tool}` `{slot}` "), 1);
            out.push(esc);
        }
    }
}

/// A value this scan can JUDGE, wherever it sits (a list element, not only
/// a top-level arg): a non-empty literal, or a whole bare
/// `${{ const.<name> }}` resolved through the const table — the
/// [`judgeable_arg`] law, over a value.
pub(super) fn judgeable_value(consts: &ConstStrings, value: &serde_json::Value) -> Option<String> {
    judgeable_str(consts, value.as_str()?)
}

/// [`judgeable_value`] over a bare string (a `vision:` path).
pub(super) fn judgeable_str(consts: &ConstStrings, s: &str) -> Option<String> {
    if s.is_empty() {
        return None;
    }
    if s.contains("${{") {
        return consts.resolve(s).map(str::to_owned);
    }
    Some(s.to_owned())
}

/// A computed operand of a file command: no path to judge, so check refuses
/// the task wherever the path would point, and the refusal says so with the
/// two ways that keep the `exec:`. `program` is the command of a `command:`
/// list, `None` on a `shell:` line: no constant is resolved there, so the
/// literal is the one way out on the line. The last paragraph of the
/// `NIKA-SEC-004` lesson (`nika-error`, `codes.rs`) says the same thing, and
/// the two move together.
fn computed_plumbing_escape(id: &str, program: Option<&str>) -> CapabilityEscape {
    let detail = match program {
        Some(program) => format!(
            "`{program}` is a file command, and check reads each of its operands as a path \
             the command opens: one operand is computed, so check cannot judge it and refuses \
             the task before the run, wherever the path would point. Write that operand as a \
             literal, or as one whole `${{{{ const.name }}}}`: check reads both \
             (`nika explain NIKA-SEC-004`)"
        ),
        None => "this `shell:` line runs a file command with a computed operand, and check \
                 reads each operand of a file command as a path the command opens: it cannot \
                 judge that one and refuses the task before the run, wherever the path would \
                 point. Write that operand as a literal, or move the command to a `command:` \
                 list and write it as one whole `${{ const.name }}`: check reads both \
                 (`nika explain NIKA-SEC-004`)"
            .to_owned(),
    };
    CapabilityEscape {
        task: id.to_owned(),
        category: "fs",
        detail,
        fix: None,
        floor: false,
        undeclared: false,
    }
}

/// Who opens the path a refusal is about. The two read one `permits.fs`
/// entry differently, so only one of them is told how an entry without a
/// wildcard reads.
#[derive(Clone, Copy)]
enum Opener {
    /// The engine opens this one path (a builtin file tool, a `vision:`
    /// file, a secondary read): such an entry names that one path
    /// ([`Permits::allows_path`]). `descends` says the call also opens what
    /// is under the path (a walk, an output directory), so the entry for
    /// the call ends in `/**`.
    Engine { descends: bool },
    /// The engine opens the path as one of several files of one effect: an
    /// `images.save` path stands for the image and its numbered siblings.
    /// No entry for one of them admits the effect, so none is named.
    EngineSet,
    /// An `exec:` child opens it under the OS jail, which binds the literal
    /// prefix of an entry ([`Permits::jail_admits_read`]).
    Child,
}

/// The escape of a call whose judged path is EMPTY: no file is outside the
/// boundary, none is named, so the message says where the emptiness comes
/// from (a constant left empty while a person is asked, one element of a
/// known collection, or the argument itself) and the repair is the path to
/// write, never an empty grant. A call stays admitted beside the empty entry
/// a compile writes on both sides of a question.
fn names_no_file(
    id: &str,
    tool: &str,
    a: &RawInvokeAction,
    path_arg: &str,
    cat: &'static str,
) -> CapabilityEscape {
    let raw = raw_arg(a, path_arg).unwrap_or_default().trim();
    let (why, fix) = if let Some(("const.", name)) = crate::walk::bare_static_ref(raw) {
        (
            format!("reads `const.{name}`, which is empty"),
            format!(
                "write the path in `const.{name}` and list the same path in permits.{cat}; while \
                 that path is still a question to a person, leave both empty (`\"\"`)"
            ),
        )
    } else if raw.is_empty() {
        (
            "is empty".to_owned(),
            format!("write the path there and list the same path in permits.{cat}"),
        )
    } else {
        (
            format!("is `{raw}`, and one element of the collection is empty"),
            "take the empty element out of the collection, or write its path".to_owned(),
        )
    };
    CapabilityEscape {
        task: id.to_owned(),
        category: "fs",
        detail: format!("`{tool}` names no file: its `{path_arg}` {why}"),
        fix: Some(fix),
        floor: false,
        undeclared: false,
    }
}

/// One fs boundary escape — and the shovel stays in the shed (user
/// gauntlet 2026-07-31 · G-09 · #1267): the printed repair NEVER widens
/// a declared boundary. G-09 first withheld the fix from a path that
/// ESCAPES the workspace (absolute · `..`-traversal out of the root);
/// #1267 measured the interior spelling of the same intent —
/// `./data/../outside.txt` under `read: ["./data/**"]` — printed as
/// `add "./data/../outside.txt"`, pasted verbatim, green, and reading
/// the file. So every path outside a DECLARED direction is taught the
/// containment first (the entries by name · the lexical fold shown when
/// `..` hid where the path lands), and the widening is named as the
/// deliberate second — an operator's act, `nika check --infer-permits`
/// its out-loud door. Only an EMPTY direction keeps the machine fix: the
/// first entry is a declaration, not a widening (the beginner's first
/// grant · the floor-escape precedent's honest repair).
///
/// One declared case is not a containment miss but a misread entry: the
/// path sits under an entry without a wildcard, which the author takes for
/// the folder and its contents. [`entry_reading`] then replaces « keep the
/// path inside » (a contradiction, read against `.`) with how the entry is
/// read. It names entries only inside the workspace: a path that escapes
/// it, or an entry that does, gets the reading and no entry, by the rule
/// above.
fn fs_escape(
    id: &str,
    tool: &str,
    path: &str,
    cat: &'static str,
    permits: &Permits,
    dir_writes: bool,
    opener: Opener,
) -> CapabilityEscape {
    let entries = permits
        .fs
        .as_ref()
        .map(|f| if dir_writes { &f.write } else { &f.read })
        .filter(|list| !list.is_empty());
    let declared = entries.map(|list| list.join(" · "));
    let escapes = path_escapes_workspace(path);
    let reading = entries.and_then(|list| entry_reading(list, tool, path, cat, opener, escapes));
    let (detail, fix) = match (declared, escapes) {
        (None, false) => (
            format!("`{tool}` path `{path}` is outside permits.{cat}"),
            Some(format!("add \"{path}\" to permits.{cat}")),
        ),
        (declared, _) => {
            let keep = match (reading, declared) {
                (Some(reading), _) => reading,
                (None, Some(list)) => format!("keep the path inside the declared {cat} ({list})"),
                (None, None) => format!("declare the {cat} boundary you mean"),
            };
            let detail = if escapes {
                format!(
                    "`{tool}` requested path `{path}` does not match permits.{cat} lexically — {keep}. \
                     This check does not resolve symlinks; path aliases can have different spellings \
                     (for example /tmp and /private/tmp on macOS). If both paths refer to the same \
                     intended location, use one consistent spelling before changing grants. Widening \
                     permits.{cat} to an escaping path is a deliberate operator choice, never \
                     the default repair"
                )
            } else {
                let lands = if path.split(['/', '\\']).any(|seg| seg == "..") {
                    format!(" (lands at `{}`)", nika_cap::lexically_normalize(path))
                } else {
                    String::new()
                };
                format!(
                    "`{tool}` path `{path}`{lands} is outside permits.{cat} — {keep}; widening \
                     permits.{cat} to admit it is a deliberate operator choice, never the default \
                     repair (`nika check --infer-permits` re-derives the boundary out loud)"
                )
            };
            (detail, None)
        }
    };
    CapabilityEscape {
        task: id.to_owned(),
        category: "fs",
        detail,
        fix,
        floor: false,
        undeclared: false,
    }
}

/// How a refusal reads the declared entry without a wildcard that sits
/// above `path`, when the engine is the one opening it: that entry names
/// one path. Inside the workspace entries follow: the one for this path
/// ([`narrow_entry`]), unless the path is one file of several
/// ([`Opener::EngineSet`]), and the one for everything under the entry.
/// The reading stands alone, with no entry to paste, when the path escapes
/// the workspace or when the entry itself does (`~` is a folder of that
/// name here, and `~/**` the operator's home at run). An `exec:` child gets
/// nothing: the OS jail reads the same entry another way.
fn entry_reading(
    entries: &[String],
    tool: &str,
    path: &str,
    cat: &str,
    opener: Opener,
    escapes: bool,
) -> Option<String> {
    let descends = match opener {
        Opener::Child => return None,
        Opener::Engine { descends } => Some(descends),
        Opener::EngineSet => None,
    };
    let entry = exact_entry_above(entries, path)?;
    let reading = format!(
        "for `{tool}` the declared {cat} entry `{entry}` names one path, `{entry}` itself, not \
         the paths under it"
    );
    if escapes || path_escapes_workspace(entry) {
        return Some(reading);
    }
    let folder = entry.trim_end_matches('/');
    Some(match descends {
        Some(descends) => {
            let reach = if descends {
                "admits this path and what is under it"
            } else {
                "admits this path"
            };
            format!(
                "{reading} (`{}` {reach}, `{folder}/**` everything under `{entry}`)",
                narrow_entry(path, descends),
            )
        }
        None => format!("{reading} (`{folder}/**` admits everything under `{entry}`)"),
    })
}

/// The `permits.fs` entry for the one path a builtin call opens: the path
/// as written, or its subtree when the call also opens what is under it
/// (`nika:grep` reads descendants, a glob walks below its root, a media
/// generator writes into its output directory). A refusal of that call
/// names this entry and `nika check --infer-permits` writes it
/// (`collect_fs_effect`), so the two cannot differ for a builtin call. A
/// `vision:` file and a secondary read are named by their own path, which
/// the inference writes too. An `images.save` is several files and is
/// named no such entry ([`Opener::EngineSet`]).
pub(super) fn narrow_entry(path: &str, descends: bool) -> String {
    if descends {
        format!("{path}/**")
    } else {
        path.to_owned()
    }
}

/// The declared entry without a wildcard that names a directory `path`
/// sits under (`.` above `./x`, `./data` above `./data/in.csv`), the
/// deepest one when several do. Such an entry admits that one path
/// ([`nika_cap::glob_admits`]), never what is under it, so a refusal naming
/// it must say so. An empty entry (or a bare `/`) names no folder to offer,
/// and a path that climbs past the entry (`../../x` against `..`) is not
/// under it: neither is returned.
fn exact_entry_above<'a>(entries: &'a [String], path: &str) -> Option<&'a str> {
    let path = nika_cap::lexically_normalize(path);
    let mut deepest: Option<(usize, &str)> = None;
    for entry in entries.iter().map(String::as_str) {
        if entry.contains('*') || entry.trim_end_matches('/').is_empty() {
            continue;
        }
        let dir = nika_cap::lexically_normalize(entry);
        let under = path
            .strip_prefix(dir.as_str())
            .and_then(|rest| rest.strip_prefix('/'))
            .is_some_and(|rest| rest.split('/').next() != Some(".."));
        if under && deepest.is_none_or(|(len, _)| dir.len() > len) {
            deepest = Some((dir.len(), entry));
        }
    }
    deepest.map(|(_, entry)| entry)
}

/// Lexically, does the path leave the workflow's root? Absolute paths,
/// home-relative paths (`~` · `$HOME`), and `..`-traversals that climb
/// past the anchor do; `a/../b` does not. Purely textual (the check has
/// no filesystem) — symlink escapes stay the runtime gate's, as the
/// PERMITS verdict already states.
pub(super) fn path_escapes_workspace(path: &str) -> bool {
    if path.starts_with('/')
        || path.starts_with('\\')
        || path.starts_with('~')
        || path.starts_with("$HOME")
        || path.starts_with("${HOME}")
    {
        return true;
    }
    let mut depth: i32 = 0;
    for seg in path.split(['/', '\\']) {
        match seg {
            "" | "." => {}
            ".." => {
                depth -= 1;
                if depth < 0 {
                    return true;
                }
            }
            _ => depth += 1,
        }
    }
    false
}

/// The net arm of [`check_builtin_effect`] — one boundary escape per
/// judgeable host, and the set-emptiness refusal when no host is granted.
fn check_net_effect(
    id: &str,
    tool: &str,
    a: &RawInvokeAction,
    permits: &Permits,
    consts: &ConstStrings,
    url_arg: &'static str,
    out: &mut Escapes<'_>,
) {
    // A floor-blocked host never gets a boundary escape: either it
    // is already flagged by `check_net_floor` (and the grant fix
    // would be a lie — no ordinary entry can admit it), or it is
    // DECLASSIFIED by an exact loopback literal (#395) — and that
    // same entry admits the host at the runtime boundary too
    // (`check_net_allowlist`), so there is nothing to escape.
    if let Some(host) = judgeable_arg(consts, a, url_arg)
        .as_deref()
        .and_then(url_host)
    {
        if !nika_types::net::host_is_blocked(&host) && !permits.allows_host(&host) {
            out.push(CapabilityEscape {
                task: id.to_owned(),
                category: "net",
                detail: format!("`{tool}` host `{host}` is outside permits.net.http"),
                fix: Some(out.host_grant(id, HostGrant::Literal(&host))),
                floor: false,
                undeclared: false,
            });
        }
    } else {
        // WHICH host is unknowable · whether ANY host is granted is not.
        //
        // `permits.net.http` empty (or the whole `net:` block absent)
        // grants zero hosts, so every host lies outside it and the run
        // CANNOT succeed — a set-emptiness test, decidable without ever
        // learning the value. Measured 2026-07-29 on a `nika:notify`
        // whose target is a secret, all three arms of the boundary:
        //
        //   net.http absent      check GREEN · run NIKA-SEC-004
        //   net.http []          check GREEN · run NIKA-SEC-004
        //   net.http [other]     check GREEN · run NIKA-SEC-004
        //
        // Seven shipped showcase files sat in the first two. The third
        // arm stays silent here and MUST: with a non-empty allowlist the
        // static pass genuinely does not know whether the runtime host is
        // in it, and guessing would be the false-refusal this checker
        // must not make either.
        //
        // Per the waiver rule in `lib.rs`, this is the sub-question that
        // survives « the host is inside a secret, so we cannot judge it ».
        let grants_nothing = permits.net.as_ref().is_none_or(|n| n.http.is_empty());
        if grants_nothing {
            out.push(CapabilityEscape {
                task: id.to_owned(),
                category: "net",
                detail: format!(
                    "`{tool}` reaches a host computed at run time, and \
                             permits.net.http grants none — every host is outside \
                             an empty allowlist, so the run is refused whatever \
                             the value turns out to be"
                ),
                fix: Some(out.host_grant(
                    id,
                    HostGrant::Computed {
                        host: raw_arg(a, url_arg).and_then(templated_url_host).as_deref(),
                    },
                )),
                floor: false,
                undeclared: false,
            });
        }
    }
}
/// A literal string value of `args.<key>` — `None` when the arg is absent,
/// non-string, or carries a `${{ }}` interpolation (dynamic → runtime).
pub(super) fn literal_arg(a: &RawInvokeAction, key: &str) -> Option<String> {
    let s = a.args.as_ref()?.value.get(key)?.as_str()?;
    if s.contains("${{") {
        return None; // dynamic value · runtime concern
    }
    Some(s.to_owned())
}

/// The judgeable-argument seam — carved into the analysis substrate at the
/// 15k wall; the paths below keep their spelling for every consumer.
pub(super) use nika_check_analyzer::static_args::{
    ConstStrings, judgeable_arg, judgeable_operand, judgeable_paths, judgeable_program,
    resolve_against_cwd, resolve_const_argv, static_program, templated_url_host, url_host,
};

/// The raw (un-resolved) string value of `args.<key>` — a `${{ }}` value is
/// KEPT (the journey needs to see the island, not reject it as dynamic).
pub(super) fn raw_arg<'a>(a: &'a RawInvokeAction, key: &str) -> Option<&'a str> {
    a.args.as_ref()?.value.get(key)?.as_str()
}

// `permits_fit/tests.rs`, not `permits_fit_tests.rs` behind a `#[path]`.
// The crate-size counter excludes a file whose basename is `tests.rs` — the
// convention for « 100% test code », which this file is and says it is. Under
// the flat name it was PRODUCTION to the counter: 13 lines of SPDX header,
// module doc and `use super::*` charged against the 15k budget for a file
// that is 1097 lines of battery. The sibling `hints/tests.rs` was already
// spelled this way in this same crate.
#[cfg(test)]
mod tests;
