// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Declared-vs-used drift — the `NIKA-DRIFT-001` advisory family.
//!
//! A workflow's envelope DECLARES its contract (`inputs:` · `const:` ·
//! `secrets:` · `permits:`); the body USES it. When the two drift apart
//! the file lies about itself: a declared input nothing reads is smell
//! (the author pruned the body but not the contract). This pass names
//! the dead declaration and suggests the removal. Advisory — a dead
//! declaration breaks nothing (`is_clean` ignores hints; a green exit
//! stays green).
//!
//! ## Why the pass lives HERE (the second move)
//!
//! The natural home was `nika_check::check`, but that crate sits AT
//! the 15,000-LOC cap (vector 24 · zero headroom), so #661 rendered
//! from the check verb — and the SAME wall then pushed the COMPUTE
//! out of `nika-cli` (2026-07-21 · the trust-plane descent: compute
//! descends, render stays). The check verb now renders this scan like
//! the `[inputs]` hint families, unchanged: the terminal HINT block
//! prints `[NIKA-DRIFT-001 · drift]` rows (the PERMITS bracket
//! pattern) and `--json` appends `{kind, task, advice, code}` rows to
//! `hints[]`.
//!
//! ## The boundary vs the HARD diagnostics (one voice, no double report)
//!
//! The reverse direction — USED but UNDECLARED — is already a hard
//! failure everywhere the check surface can see it:
//!
//! - `${{ inputs./const./secrets./with.X }}` with no `X` declared →
//!   `NIKA-VAR-001` (the analyzer's template scan, EVERY island surface) ·
//!   the dead `vars`/`env` reads refuse `NIKA-VALUES-001`/`NIKA-VALUES-002`
//!   and a foreign root `NIKA-VALUES-003` (the C2 family is closed);
//! - `tasks.X` with no task `X` → `NIKA-DAG-002`;
//! - an effect outside the declared `permits:` → `NIKA-SEC-004`
//!   (fires on the CATEGORY regardless of arg dynamism);
//! - a literal URL the always-on SSRF floor refuses → `NIKA-SEC-005`.
//!
//! Nothing is left for a used-but-undeclared hint, so the family mints
//! exactly ONE wire code — `NIKA-DRIFT-001`, declared-but-unused — and
//! no `NIKA-DRIFT-002` (an unemittable code would be dead weight). The
//! no-duplication law is STRUCTURAL: the hard codes name REFERENCES,
//! this pass names DECLARATIONS — the two never fire on the same yaml
//! site. The honest adjacency is the typo pair: `inputs.topik` declared +
//! `${{ inputs.topic }}` used fires VAR-001 on the reference AND DRIFT-001
//! on the declaration — both true; the hint clears when the typo is
//! fixed.
//!
//! ## What counts as a use
//!
//! The SAME surface set the analyzer scans — the drift voice can never
//! contradict the conformance voice. Permits usage is judged only where
//! PROVABLE: per-entry flags need a COMPLETE static used set; a dynamic
//! consumer poisons the set to `None` (no claim, never wrong — a
//! shell-form exec hides its programs · a dynamic URL/path hides the
//! host/path set · an `agent:` whitelist dispatches dynamically, glob
//! ⊆ glob being undecidable). A templated tool name needs no
//! suppression case: the parser refuses it (the closed `nika:`/`mcp:`
//! grammar).
//!
//! The fs models, named so the hint never orders a load-bearing removal:
//! an `exec:` child poisons BOTH path sets (its fs reach is opaque to
//! statics — the sandbox owns it at run · the 2026-07-29 qr-lanes
//! finding: the hint told authors to delete the grants the run needed);
//! `nika:glob`'s walk root IS an fs read (the runtime gate fences that
//! directory — `builtin_effect` deliberately declines the glob ⊆ glob
//! question, but the ROOT is decidable); a `nika:fetch` `multipart:`
//! file part's `path` is an fs read (the defs contract gates it).
//!
//! The net model (the D1 parity, 2026-07-29 run 5): an argv-form exec's
//! LITERAL `http(s)://` tokens ARE net uses — the checker's exec net-fit
//! refuses the same tokens when undeclared, so this pass must never name
//! the corresponding grant dead (the F15 two-lanes contradiction class);
//! a shell-form exec — or a dynamic/unparseable token — poisons the host
//! set (no provable completeness · no claim, never wrong). A redirect is
//! judged by the same permits, and where it leads is known only at run
//! (#2379): while a `nika:fetch` declares `redirects:` and follows them, no
//! net entry is named, and while a call follows them by default an entry no
//! URL names is said unused unless a redirect leads there, never removable.
//!
//! The harness bridge (NIK-266): an `agent:` task on a harness seat runs the
//! harness's OWN tools, and every permission the harness asks is judged
//! against `permits.exec`, `permits.fs` and `permits.net` (a fetch by its
//! URL's host, a web search by the bare `*`, `nika_cap::judge_harness_ask`).
//! Those grants are load-bearing for such a task even when no `exec:` task
//! or builtin uses them, so none of the three is drift while a task the
//! bridge can serve exists (an agent with no `tools:` whitelist) on a run
//! that may seat it ([`scan_bridged`]). `permits.tools` stays judged: the
//! bridge has no tools plane.
//!
//! The composition bridge (NIK-273): a child workflow runs inside its
//! caller's boundary (spec 14 law 3), so a caller grant its child uses is
//! load-bearing although no task of the caller uses it — removing the
//! child's program was `NIKA-COMP-002`, removing the read its subprocess
//! makes a refused run. A composed check lists, per call, the caller's
//! entries the child closure uses or may use
//! ([`nika_check::ComposedCall::grants`]); [`scan_composed`] never names
//! those dead. A child call no composed check resolved may use any grant:
//! the permits drift stays silent (no claim, never wrong).

use std::collections::BTreeSet;

use nika_cap::BuiltinEffect;
use nika_schema::expression::{
    NamespaceRef, expr_refs, parse_expression, scan_templates, single_brace_reference_heads,
};
use nika_schema::raw::{
    ForEachValue, RawAction, RawAgentAction, RawCommand, RawInvokeAction, RawWorkflow, VisionInput,
};
use nika_schema::source::Spanned;
use nika_schema::types::{ExecPermit, FsPermits, OnErrorAction, Permits, WhenGate};

/// The family's wire code — registered in the canon (`nika explain` teaches it).
pub const DRIFT_CODE: &str = "NIKA-DRIFT-001";

/// The declared-but-unused advice rows for a workflow, sorted. Every row is
/// the same class (`drift` · [`DRIFT_CODE`] · workflow-level), so both
/// projections shape the constant fields around the advice texts.
/// A run that DECLARES an ACP access (`run.access.protocol: acp`, or a
/// `via:` naming a harness seat) is bridged; `nika check` widens that to the
/// plan this machine resolves ([`scan_bridged`]).
#[must_use]
pub fn scan(wf: &RawWorkflow) -> Vec<String> {
    scan_bridged(wf, declares_harness_access(wf))
}

/// [`scan`] when the caller knows whether an `agent:` task may run on a
/// harness seat (`bridged`): the declaration, or the access plan that seats
/// one. A bridged run keeps the `permits.exec` and `permits.fs` grants a
/// bridge-servable agent task may need (module doc · NIK-266).
#[must_use]
pub fn scan_bridged(wf: &RawWorkflow, bridged: bool) -> Vec<String> {
    scan_composed(wf, bridged, &[])
}

/// [`scan_bridged`] over the child calls a composed check resolved
/// (`CheckReport::composed_calls`): an entry a call holds is never dead. A
/// child call `calls` does not list holds every grant (module doc).
#[must_use]
pub fn scan_composed(
    wf: &RawWorkflow,
    bridged: bool,
    calls: &[nika_check::ComposedCall],
) -> Vec<String> {
    scan_reaching(wf, bridged, calls, None)
}

/// [`scan_composed`] that also reads the remote MCP servers the tasks reach.
/// With `Some(reaches)` (`ConnectionLane::mcp_reaches` of a check that read
/// the project's MCP registry) the host of each one is a host the body
/// reaches, so the `permits.net.http` entry a remote MCP call needs (02
/// §Remote MCP servers) is never drift. With `None` (a door that read no
/// registry) a body with an `mcp:` call makes no `permits.net.http` claim.
#[must_use]
pub fn scan_reaching(
    wf: &RawWorkflow,
    bridged: bool,
    calls: &[nika_check::ComposedCall],
    reaches: Option<&[nika_check::McpReach]>,
) -> Vec<String> {
    let in_use = FsPermits::new(Vec::new(), Vec::new());
    scan_beside_disk(wf, bridged, calls, reaches, &in_use)
}

/// [`scan_reaching`] on a disk a check has read: `in_use` holds the file grants a path of the
/// body or a called workflow needs there although nothing spells them
/// (`CheckReport::file_grants_in_use`), so they are never drift. A check asks for such an entry
/// where a link leads out of the grants.
#[must_use]
pub fn scan_beside_disk(
    wf: &RawWorkflow,
    bridged: bool,
    calls: &[nika_check::ComposedCall],
    reaches: Option<&[nika_check::McpReach]>,
    in_use: &FsPermits,
) -> Vec<String> {
    let mut on_disk = Permits::new();
    on_disk.fs = Some(in_use.clone());
    let held = held_by_calls(wf, calls).union(&on_disk);
    let mut out = Vec::new();
    push_unused_declarations(wf, &UsedNames::collect(wf), &mut out);
    push_unused_permits(wf, bridged, &held, reaches, &mut out);
    out.sort();
    out
}

/// The caller grants its child calls hold: each resolved call's
/// `grants`, and the whole declared block for a call no composed check
/// resolved.
fn held_by_calls(wf: &RawWorkflow, calls: &[nika_check::ComposedCall]) -> Permits {
    let declared = wf.permits.as_ref().map(|p| &p.value);
    let mut held = Permits::new();
    for task in &wf.tasks {
        let RawAction::Invoke(invoke) = &task.value.action else {
            continue;
        };
        if invoke.tool().is_some() {
            continue;
        }
        let id = task.value.id.value.as_str();
        held = match calls.iter().find(|c| c.task == id) {
            Some(call) => held.union(&call.grants),
            None => declared.map_or(held.clone(), |d| held.union(d)),
        };
    }
    held
}

/// Whether the file declares an ACP access, under `run:` or in a task's own
/// `access:`: `protocol: acp`, a `profile:` (which selects `acp`), or a
/// `via:` that names a shipped harness seat (`codex` · `claude-code` · …).
#[must_use]
pub fn declares_harness_access(wf: &RawWorkflow) -> bool {
    let acp = |access: &nika_schema::types::RunAccess| {
        access.protocol == Some(nika_types::access::AccessProtocol::Acp)
            || (access.protocol.is_none() && access.profile.is_some())
            || (access.via.as_ref())
                .and_then(nika_schema::types::AccessVia::route)
                .is_some_and(|via| nika_types::access::HarnessRuntime::lookup(via).is_some())
    };
    let run = (wf.run.as_ref()).and_then(|run| run.value.access.as_ref());
    run.is_some_and(acp)
        || (wf.tasks.iter())
            .filter_map(|task| task.value.action.own_access())
            .any(|access| acp(&access.value))
}

/// Every `inputs./const./secrets.` name the body references (module-doc parity set).
#[derive(Default)]
struct UsedNames {
    inputs: BTreeSet<String>,
    consts: BTreeSet<String>,
    secrets: BTreeSet<String>,
}

impl UsedNames {
    fn collect(wf: &RawWorkflow) -> Self {
        let mut used = Self::default();
        for task in &wf.tasks {
            let t = &task.value;
            used.eat_gate(t.when.as_ref());
            if let Some(for_each) = &t.for_each {
                match &for_each.value {
                    ForEachValue::Expression(expr) => used.eat(expr),
                    ForEachValue::List(list) => used.eat_json(list),
                    _ => {} // a future for_each form joins deliberately (#[non_exhaustive])
                }
            }
            for (_, v) in &t.with {
                used.eat_json(&v.value);
            }
            used.eat_action(&t.action);
            if let Some(on_error) = &t.on_error
                && let OnErrorAction::Recover(value) = &on_error.value.action
            {
                used.eat_json(&value.value);
            }
        }
        for (_, decl) in &wf.outputs {
            used.eat(&decl.value().value);
        }
        if let Some(model) = &wf.model {
            used.eat(&model.value); // the one templated envelope field
        }
        // The one expression a selection admits: the input its `via:` reads picks the route
        // (spec 01 §run), under `run:` and beside a task's `model:` alike.
        let via = (wf.run.as_ref()).and_then(|run| run.value.access.as_ref());
        used.eat_via(via);
        used
    }

    /// The input an `access.via` reads, when it reads one.
    fn eat_via(&mut self, access: Option<&nika_schema::types::RunAccess>) {
        if let Some(name) = access.and_then(|access| access.via.as_ref()?.input()) {
            self.inputs.insert(name.to_owned());
        }
    }

    fn eat_gate(&mut self, gate: Option<&nika_schema::source::Spanned<WhenGate>>) {
        if let Some(when) = gate
            && let WhenGate::Expr(expr) = &when.value
        {
            self.eat(expr);
        }
    }

    /// Real references and typo heads both withhold contradictory deletion advice.
    /// Typo heads never enter the scheduling or evaluation graph.
    fn eat(&mut self, text: &str) {
        let expressions = scan_templates(text)
            .unwrap_or_default()
            .into_iter()
            .map(|island| island.expr)
            .chain(
                single_brace_reference_heads(text)
                    .into_iter()
                    .filter_map(|head| {
                        // The typo law admits Unicode White_Space; CEL's lexer
                        // admits ASCII whitespace. Normalize only this lexical
                        // head for deletion advice, never for evaluation.
                        let head: String = head
                            .chars()
                            .map(|ch| if ch.is_whitespace() { ' ' } else { ch })
                            .collect();
                        parse_expression(&head).ok()
                    }),
            );
        for expression in expressions {
            for r in expr_refs(&expression) {
                match r {
                    NamespaceRef::Inputs(name) => {
                        self.inputs.insert(name);
                    }
                    NamespaceRef::Const(name) => {
                        self.consts.insert(name);
                    }
                    NamespaceRef::Secrets(name) => {
                        self.secrets.insert(name);
                    }
                    _ => {}
                }
            }
        }
    }

    fn eat_json(&mut self, value: &serde_json::Value) {
        match value {
            serde_json::Value::String(s) => self.eat(s),
            serde_json::Value::Array(items) => items.iter().for_each(|i| self.eat_json(i)),
            serde_json::Value::Object(map) => map.values().for_each(|v| self.eat_json(v)),
            _ => {}
        }
    }

    /// The verb-body surfaces, mirroring the analyzer's action scan. The
    /// wildcards are the forward-compat law (render.rs's `verb_of`
    /// precedent): a future verb with templated fields must extend this
    /// walker deliberately — a silent under-read would flag USED names.
    fn eat_action(&mut self, action: &RawAction) {
        match action {
            RawAction::Infer(a) => {
                self.eat(&a.prompt.value);
                for s in [&a.system, &a.model].into_iter().flatten() {
                    self.eat(&s.value);
                }
                self.eat_via(a.access.as_ref().map(|access| &access.value));
                for vision in &a.vision {
                    match &vision.value {
                        VisionInput::File { path } => self.eat(&path.value),
                        VisionInput::Url { url } => self.eat(&url.value),
                        _ => {}
                    }
                }
            }
            RawAction::Exec(a) => {
                match &a.command {
                    RawCommand::Shell(c) => self.eat(&c.value),
                    RawCommand::Argv(parts) => parts.iter().for_each(|p| self.eat(&p.value)),
                    _ => {}
                }
                for s in [&a.cwd, &a.stdin].into_iter().flatten() {
                    self.eat(&s.value);
                }
                for (_, v) in &a.env {
                    self.eat(&v.value);
                }
            }
            RawAction::Invoke(a) => {
                if let Some(tool) = a.tool() {
                    self.eat(&tool.value);
                }
                if let Some(args) = &a.args {
                    self.eat_json(&args.value);
                }
            }
            RawAction::Agent(a) => {
                self.eat(&a.prompt.value);
                for s in [&a.system, &a.model].into_iter().flatten() {
                    self.eat(&s.value);
                }
                self.eat_via(a.access.as_ref().map(|access| &access.value));
                // The run renders `images.save` with the same scope as the prompt, so a
                // name read only there is used.
                if let Some(save) = a.images.as_ref().and_then(|i| i.value.save.as_ref()) {
                    self.eat(&save.value);
                }
                // So it renders each `vision:` entry: the path of the image it reads.
                for vision in &a.vision {
                    match &vision.value {
                        VisionInput::File { path } => self.eat(&path.value),
                        VisionInput::Url { url } => self.eat(&url.value),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

/// Declared `inputs:`/`const:`/`secrets:` names nothing references.
fn push_unused_declarations(wf: &RawWorkflow, used: &UsedNames, out: &mut Vec<String>) {
    let declared: [(&str, Vec<&str>, &BTreeSet<String>, &str); 3] = [
        (
            "inputs",
            wf.inputs.iter().map(|(n, _)| n.value.as_str()).collect(),
            &used.inputs,
            "a dead input drifts from the body it describes",
        ),
        (
            "const",
            wf.consts.iter().map(|(n, _)| n.value.as_str()).collect(),
            &used.consts,
            "a dead constant drifts from the body it describes",
        ),
        (
            "secrets",
            wf.secrets.iter().map(|(n, _)| n.value.as_str()).collect(),
            &used.secrets,
            "an unread store entry is attack surface without a purpose",
        ),
    ];
    for (ns, names, seen, why) in &declared {
        for name in names {
            if !seen.contains(*name) {
                out.push(format!(
                    "`{ns}.{name}` is declared but never referenced — remove the \
                     declaration (or reference it); {why}"
                ));
            }
        }
    }
}

/// The body's statically-known effect usage. A set is `None` when a
/// dynamic consumer makes it INCOMPLETE: the category stays silent (no
/// claim, never wrong).
#[derive(Default)]
struct BodyUsage {
    /// An exec task exists (main verb or `on_finally`).
    has_exec: bool,
    /// An `agent:` whitelist exists (dynamic dispatch — suppresses tools/net/fs).
    has_agent_whitelist: bool,
    /// An `agent:` task a harness can serve exists (no `tools:` whitelist, which a
    /// harness refuses · its `schema:` is validated on the seat's final message): on a
    /// bridged run its permission bridge judges asks against `permits.exec` and `permits.fs`.
    has_bridge_agent: bool,
    /// Static `argv[0]`s of argv-form execs.
    programs: Option<BTreeSet<String>>,
    /// Static invoke tool names — complete by construction (the parser
    /// refuses templated tool references), hence no `Option`.
    tools: BTreeSet<String>,
    /// Literal hosts from net-effect invokes.
    hosts: Option<BTreeSet<String>>,
    /// Whether a net call of the body can be led elsewhere by a redirect.
    redirects: Redirects,
    /// Literal fs read paths (`nika:glob`'s walk root · fetch `multipart:`
    /// file parts included) · `None` when a dynamic consumer — ANY `exec:`
    /// task included — hides the set.
    reads: Option<BTreeSet<String>>,
    /// Literal fs write paths (incl. `nika:chart`'s `vega_lite` sibling) ·
    /// poisoned alongside `reads`.
    writes: Option<BTreeSet<String>>,
}

/// Whether a net call can reach a host no URL of the body names, led there by a redirect (every
/// hop is judged by `permits.net.http`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Redirects {
    /// No call follows one.
    #[default]
    None,
    /// A call follows them, as the engine does by default.
    Followed,
    /// A `nika:fetch` declares `redirects:` and follows them: its author expects a chain.
    Asked,
}

impl Redirects {
    /// Of one net call. A connection's request never leaves its origin. A `redirects:` only the
    /// run can read follows.
    fn of(a: &RawInvokeAction) -> Self {
        let arg = |name: &str| a.args.as_ref().and_then(|args| args.value.get(name));
        if arg("connection").is_some() {
            return Self::None;
        }
        let Some(declared) = arg("redirects") else {
            return Self::Followed;
        };
        match nika_cap::fetch_redirects(declared) {
            Ok(policy) if !policy.follow || policy.max == Some(0) => Self::None,
            _ => Self::Asked,
        }
    }
}

impl BodyUsage {
    fn collect(wf: &RawWorkflow) -> Self {
        let mut u = Self {
            programs: Some(BTreeSet::new()),
            hosts: Some(BTreeSet::new()),
            reads: Some(BTreeSet::new()),
            writes: Some(BTreeSet::new()),
            ..Self::default()
        };
        for task in &wf.tasks {
            u.eat_action(&task.value.action);
        }
        // A `prompt` / `system` / `schema` `{ file: }` is read under `permits.fs.read`
        // (spec 02 §Project files): the grant covering it is a USE.
        for (_, _, reference) in nika_schema::project_file_refs(wf) {
            offer(&mut u.reads, Some(reference.path.value.clone()));
        }
        u
    }

    fn eat_action(&mut self, action: &RawAction) {
        match action {
            RawAction::Exec(a) => {
                self.has_exec = true;
                offer(
                    &mut self.programs,
                    static_program(&a.command).map(str::to_owned),
                );
                // An argv's LITERAL URL tokens reach hosts exactly like an
                // invoke's — the checker's exec net-fit judges them (D1 ·
                // run 5, 2026-07-29): this pass must count the same hosts
                // or it orders the removal of the grant the fit lane just
                // required (the F15 two-lanes contradiction class). A
                // SHELL line stays opaque here (no provable completeness —
                // the same law as `programs` above): it poisons the set.
                self.eat_exec_urls(&a.command);
                // An exec child's fs reach is OPAQUE to statics (argv
                // literals carry no path semantics — `qrsmart --db X` is
                // undecidable; the OS sandbox owns the reach at run). The
                // drift pass claims nothing rather than ordering the
                // removal of grants the run requires (the qr-lanes class).
                self.reads = None;
                self.writes = None;
            }
            RawAction::Invoke(a) => {
                if let Some(tool) = a.tool() {
                    self.tools.insert(tool.value.clone());
                }
                match builtin_effect_of(a) {
                    Some(BuiltinEffect::Net { url_arg }) => {
                        offer(
                            &mut self.hosts,
                            literal_arg(a, url_arg).as_deref().and_then(url_host),
                        );
                        self.redirects = self.redirects.max(Redirects::of(a));
                    }
                    Some(BuiltinEffect::Fs {
                        path_arg,
                        reads,
                        writes,
                        walk_root,
                        ..
                    }) => {
                        // A glob offers its WALK ROOT · the ONE definition
                        // lives in nika-cap beside the effect table, so this
                        // scan, the checker, the inference and the runtime
                        // cannot disagree (the hand-synced second copy that
                        // used to live here is gone · 2026-08-19).
                        let path = literal_arg(a, path_arg).map(|raw| {
                            if walk_root {
                                nika_cap::glob_walk_root(&raw)
                            } else {
                                raw
                            }
                        });
                        if reads {
                            offer(&mut self.reads, path.clone());
                        }
                        if writes {
                            offer(&mut self.writes, path.clone());
                        }
                        // chart's `compile_to: vega_lite` writes a second
                        // literal file beside `out:` — `None` there is NOT
                        // a dynamic path (no poisoning).
                        if let Some(sibling) = chart_vl_sibling_of(a)
                            && let Some(set) = &mut self.writes
                        {
                            set.insert(sibling);
                        }
                    }
                    None => {}
                }
                self.eat_secondary_reads(a);
            }
            RawAction::Agent(a) => {
                if a.tools.is_empty() {
                    self.has_bridge_agent = true;
                } else {
                    self.has_agent_whitelist = true;
                }
                // `images.draw` (spec 02 §Harness images): the engine's image tool runs
                // `nika:image_generate` on every call, so the grant that admits it is a USE,
                // never `declared-but-unused` advice that would order the removal of a tool the
                // check requires.
                if (a.images.as_ref()).is_some_and(|images| images.value.draw.is_some()) {
                    self.tools
                        .insert(nika_schema::raw::RawAgentDraw::TOOL.to_owned());
                }
                self.eat_image_writes(a);
                self.eat_vision_reads(&a.vision);
            }
            RawAction::Infer(a) => self.eat_vision_reads(&a.vision),
            // A future verb joins deliberately (the forward-compat
            // wildcard, same law as the name walker).
            _ => {}
        }
    }

    /// The exec arm of the net usage (the D1 parity): an argv's literal
    /// `http(s)://` tokens contribute their hosts, so a `net.http` grant
    /// the fit lane required is never named dead here. A token whose host
    /// is dynamic or unparseable poisons the set (`offer(None)` — no
    /// claim, never wrong), as does a leading `${{ }}` that can expand to
    /// a whole URL; a shell line poisons outright (no provable
    /// completeness — the runtime sandbox owns it, the fit lane's own
    /// conservative-read law in the other direction).
    fn eat_exec_urls(&mut self, command: &RawCommand) {
        let RawCommand::Argv(parts) = command else {
            self.hosts = None;
            return;
        };
        for tok in parts.iter().map(|p| p.value.as_str()) {
            if tok.starts_with("http://") || tok.starts_with("https://") {
                offer(&mut self.hosts, url_host(tok));
            } else if tok.starts_with("${{") {
                offer(&mut self.hosts, None);
            }
        }
    }

    /// `agent.images.save` (spec 02 §Harness images): the engine writes the first image there
    /// and each later one at its `-n` sibling, every path judged against `permits.fs.write`,
    /// so a grant covering any of them is a USE, never `declared-but-unused` advice that would
    /// order the removal of a write the run requires (the check fits all of them,
    /// [`nika_types::access::harness_image_paths`]). A templated path poisons the set (no
    /// claim).
    fn eat_image_writes(&mut self, a: &RawAgentAction) {
        let Some(save) = a.images.as_ref().and_then(|i| i.value.save.as_ref()) else {
            return;
        };
        if save.value.contains("${{") {
            offer(&mut self.writes, None);
            return;
        }
        for path in nika_types::access::harness_image_paths(&save.value) {
            offer(&mut self.writes, Some(path));
        }
    }

    /// `vision:` files of an `infer:` or an `agent:` (spec 02 §Vision inputs ·
    /// §Reference images): each literal path is a read the run needs, so the grant covering it is a USE — never
    /// `declared-but-unused` advice that would order the removal of a read the
    /// run requires. A templated path poisons the set (no claim); a URL is not
    /// an fs effect (the provider fetches it).
    fn eat_vision_reads(&mut self, vision: &[Spanned<VisionInput>]) {
        for item in vision {
            if let VisionInput::File { path } = &item.value {
                let literal = (!path.value.contains("${{")).then(|| path.value.clone());
                offer(&mut self.reads, literal);
            }
        }
    }

    /// The read slots the single `path_arg` leaves out
    /// ([`nika_cap::secondary_read_slots`] · an `image_fx` input, each
    /// `image_compose` input, a `chart` `data.path`, an `image_generate` source
    /// image or mask, each `fetch` `multipart:` file part): each literal input
    /// is a read the run needs, so the grant
    /// covering it is a USE — never `declared-but-unused` advice that would
    /// order the removal of a read the run requires (the gauntlet's C-D1
    /// class). A templated list or element poisons the set: no claim.
    fn eat_secondary_reads(&mut self, a: &RawInvokeAction) {
        let Some(tool) = a.tool() else { return };
        let args = a.args.as_ref().map(|s| &s.value);
        for (_, value) in nika_cap::secondary_read_slots(&tool.value, args) {
            match value.as_str() {
                Some(p) if !p.is_empty() && !p.contains("${{") => {
                    offer(&mut self.reads, Some(p.to_owned()));
                }
                _ => offer(&mut self.reads, None),
            }
        }
    }
}

/// Declared `permits:` entries no task effect can use — per category,
/// per entry where the used set is fully static. An entry a child call
/// holds (`held`) is used.
fn push_unused_permits(
    wf: &RawWorkflow,
    bridged: bool,
    held: &Permits,
    reaches: Option<&[nika_check::McpReach]>,
    out: &mut Vec<String>,
) {
    let Some(permits) = wf.permits.as_ref().map(|p| &p.value) else {
        return;
    };
    let mut usage = BodyUsage::collect(wf);
    match reaches {
        // A remote MCP server's host is reached by the task that calls it.
        Some(reaches) => {
            for reach in reaches {
                offer(&mut usage.hosts, url_host(&reach.endpoint));
            }
        }
        // Unread registry: an `mcp:` call may reach a host this pass cannot name.
        None => {
            if usage
                .tools
                .iter()
                .any(|tool| nika_cap::tool_grant_may_reach_mcp(tool))
            {
                usage.hosts = None;
            }
        }
    }
    // A harness bridge may judge asks against exec and fs: no claim there.
    let bridge = bridged && usage.has_bridge_agent;
    if !bridge {
        push_exec_drift(permits, &usage, held, out);
    }
    push_tools_drift(permits, &usage, held, out);
    if !bridge {
        push_net_drift(permits, &usage, held, out);
        push_fs_drift(permits, &usage, held, out);
    }
}

/// `exec:` — `true` is used by ANY exec task; a program allowlist is
/// judged per entry. `exec: false` is a posture, not a grant — never drift.
fn push_exec_drift(permits: &Permits, usage: &BodyUsage, held: &Permits, out: &mut Vec<String>) {
    match permits.exec.as_ref() {
        Some(ExecPermit::Any) => {
            if !usage.has_exec && !held.allows_exec() {
                out.push(
                    "`permits.exec: true` grants shell reach no task uses — remove it \
                     (no `exec:` task exists)"
                        .to_owned(),
                );
            }
        }
        Some(ExecPermit::Programs(list)) => {
            // `None` = a shell-form/dynamic exec hides its programs —
            // per-entry is undecidable then. (No exec task at all keeps
            // the set complete-and-empty: every entry is provably dead.)
            let Some(used) = &usage.programs else {
                return;
            };
            for program in list {
                if !used.contains(program) && !held.allows_program(program) {
                    out.push(format!(
                        "`permits.exec` entry `{program}` admits a program no task runs \
                         — remove the entry"
                    ));
                }
            }
        }
        _ => {}
    }
}

/// `tools:` — per entry, through the ONE glob matcher (`nika_cap`).
/// Silent when an agent whitelist dispatches dynamically. A `!` line denies:
/// it admits no tool and is there for that, so it is named only where it
/// denies nothing ([`dead_denial`]).
fn push_tools_drift(permits: &Permits, usage: &BodyUsage, held: &Permits, out: &mut Vec<String>) {
    let Some(globs) = permits.tools.as_ref() else {
        return;
    };
    if usage.has_agent_whitelist {
        return;
    }
    let held_tools = held.tools.as_deref().unwrap_or_default();
    for (at, glob) in globs.iter().enumerate() {
        if let Some(denied) = glob.strip_prefix('!') {
            out.extend(dead_denial(denied, &globs[at + 1..]));
            continue;
        }
        if !usage.tools.iter().any(|t| nika_cap::glob_matches(glob, t))
            && !held_tools.contains(glob)
        {
            out.push(format!(
                "`permits.tools` entry `{glob}` admits no tool the body invokes \
                 — remove the entry"
            ));
        }
    }
}

/// What to do with the `!` line of `permits.tools` that names `denied`, when
/// it denies nothing: the lines `after` it grant the same tools again, or no
/// builtin has that name.
fn dead_denial(denied: &str, after: &[String]) -> Option<String> {
    let again = (after.iter().rev()).find(|line| {
        let mut one = Permits::new();
        one.tools = Some(vec![(*line).clone()]);
        one.covers_tool_pattern(denied)
    });
    if let Some(again) = again {
        return Some(format!(
            "`permits.tools` line `!{denied}` denies nothing: `{again}` comes after it and grants \
             the same tools again, and the last line that matches decides — move the `!` line \
             after it, or remove the line"
        ));
    }
    let unknown = denied.starts_with("nika:")
        && !denied.contains('*')
        && !(nika_builtin::tool_defs().iter()).any(|builtin| builtin.name == denied);
    unknown.then(|| {
        format!(
            "`permits.tools` line `!{denied}` denies nothing: no builtin has that name — correct \
             the name, or remove the line"
        )
    })
}

/// `net.http:` — per entry through the ONE host matcher (the boundary's
/// own). Floor-dead entries are skipped: the `NIKA-SEC-005` escape
/// already names them (one voice, never twice).
fn push_net_drift(permits: &Permits, usage: &BodyUsage, held: &Permits, out: &mut Vec<String>) {
    let Some(net) = permits.net.as_ref() else {
        return;
    };
    if usage.has_agent_whitelist {
        return;
    }
    let Some(hosts) = &usage.hosts else {
        return; // a dynamic URL hides the host set — no claim
    };
    let advice = match usage.redirects {
        Redirects::None => "matches no host the body reaches — remove the entry",
        Redirects::Followed => {
            "matches no host a URL of the body names — it is unused unless a redirect leads \
             there (a call follows redirects by default, and the run judges every hop)"
        }
        // The author asked to follow a chain: where it leads is the run's to say.
        Redirects::Asked => return,
    };
    for entry in &net.http {
        let floor_dead = !entry.contains('*')
            && nika_types::net::host_is_blocked(entry)
            && !nika_types::net::is_exact_loopback_literal(entry);
        if floor_dead || held.net.iter().any(|n| n.http.contains(entry)) {
            continue;
        }
        if !hosts
            .iter()
            .any(|h| nika_types::net::host_glob_matches(entry, h))
        {
            out.push(format!("`permits.net.http` entry `{entry}` {advice}"));
        }
    }
}

/// `fs.read`/`fs.write` — per entry per direction (`Permits::allows_path` over a single-entry boundary).
fn push_fs_drift(permits: &Permits, usage: &BodyUsage, held: &Permits, out: &mut Vec<String>) {
    let Some(fs) = permits.fs.as_ref() else {
        return;
    };
    if usage.has_agent_whitelist {
        return;
    }
    let (Some(reads), Some(writes)) = (&usage.reads, &usage.writes) else {
        return; // a dynamic path hides the path sets — no claim
    };
    let (held_read, held_write) = held
        .fs
        .as_ref()
        .map_or((&[][..], &[][..]), |h| (&h.read[..], &h.write[..]));
    for entry in &fs.read {
        if !reads.iter().any(|p| single_entry_admits(entry, p, false)) && !held_read.contains(entry)
        {
            out.push(format!(
                "`permits.fs.read` entry `{entry}` matches no path the body reads \
                 — remove the entry"
            ));
        }
    }
    for entry in &fs.write {
        if !writes.iter().any(|p| single_entry_admits(entry, p, true))
            && !held_write.contains(entry)
        {
            out.push(format!(
                "`permits.fs.write` entry `{entry}` matches no path the body writes \
                 — remove the entry"
            ));
        }
    }
}

/// Does ONE declared fs entry admit this literal path? (`Permits::allows_path` on a synthetic boundary.)
fn single_entry_admits(entry: &str, path: &str, write: bool) -> bool {
    let mut boundary = Permits::new();
    boundary.fs = Some(if write {
        FsPermits::new(Vec::new(), vec![entry.to_owned()])
    } else {
        FsPermits::new(vec![entry.to_owned()], Vec::new())
    });
    boundary.allows_path(path, write)
}

/// Feed one literal into a used set · `None` (dynamic) poisons it.
fn offer(set: &mut Option<BTreeSet<String>>, value: Option<String>) {
    match value {
        Some(v) => {
            if let Some(s) = set {
                s.insert(v);
            }
        }
        None => *set = None,
    }
}

/// The invoke's builtin effect classification — the `nika_cap` oracle.
fn builtin_effect_of(a: &RawInvokeAction) -> Option<BuiltinEffect> {
    let tool = a.tool()?;
    nika_cap::builtin_effect(&tool.value, a.args.as_ref().map(|s| &s.value))
}

/// The invoke's `compile_to: vega_lite` sibling file (the checker fit
/// pass's own law) — `None` for other tools/targets, never a dynamic read.
fn chart_vl_sibling_of(a: &RawInvokeAction) -> Option<String> {
    let tool = a.tool()?;
    nika_cap::chart_vl_sibling(&tool.value, a.args.as_ref().map(|s| &s.value))
}

/// An arg as a STATIC string — `None` when absent, non-string, or
/// `${{ }}`-built (dynamic → the runtime's concern, never a guess).
fn literal_arg(a: &RawInvokeAction, key: &str) -> Option<String> {
    let s = a.args.as_ref()?.value.get(key)?.as_str()?;
    if s.contains("${{") {
        return None;
    }
    Some(s.to_owned())
}

/// The statically-known program of an ARRAY-form command (`argv[0]`
/// when literal) · `None` for the shell-string form.
fn static_program(command: &RawCommand) -> Option<&str> {
    match command {
        RawCommand::Argv(_) => command.argv_program().filter(|p| !p.contains("${{")),
        _ => None,
    }
}

/// The host of a literal URL, via the `url` crate — the SAME WHATWG
/// normalization the checker's `url_host` enforces with (a hand-rolled
/// parser is a boundary bypass); duplicated only because the checker's
/// copy sits behind the capped crate's private module (module doc).
fn url_host(raw: &str) -> Option<String> {
    match url::Url::parse(raw).ok()?.host()? {
        url::Host::Domain(d) => Some(d.trim_end_matches('.').to_owned()),
        url::Host::Ipv4(a) => Some(a.to_string()),
        url::Host::Ipv6(a) => Some(a.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nika_schema::{FileId, ParseMode, parse};

    fn drifted(yaml: &str) -> Vec<String> {
        let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
        scan(&wf)
    }

    /// A `*` anywhere in a `permits.tools` entry is a glob (spec 02): an entry that admits the
    /// tool the body invokes raises no row, wherever its stars sit.
    #[test]
    fn a_star_anywhere_in_a_tools_entry_is_a_glob() {
        let invoke = "    invoke:\n      tool: mcp:files/read\n";
        for entry in ["mcp:*/*", "mcp:*/read", "mcp:f*s/read", "mcp:files/***"] {
            let rows = drifted(&format!(
                "nika: star\npermits:\n  tools: [\"{entry}\"]\ntasks:\n  t:\n{invoke}"
            ));
            assert!(
                rows.iter().all(|r| !r.contains(&format!("`{entry}`"))),
                "{entry}: {rows:?}"
            );
        }
    }

    /// A `!` line that denies something is never advised away. One that denies nothing is: a
    /// later line grants the same tools again, or no builtin has the name it denies.
    #[test]
    fn a_line_that_denies_is_never_advised_away() {
        let rows = |lines: &str, tool: &str| {
            drifted(&format!(
                "nika: deny\npermits:\n  tools: {lines}\ntasks:\n  t:\n    invoke: {{ tool: \
                 \"{tool}\" }}\n"
            ))
        };
        for lines in [
            "[\"nika:*\", \"!nika:write\"]",
            "[\"nika:*\", \"!nika:w*\", \"nika:write\"]",
            "[\"nika:log\", \"!mcp:**\"]",
        ] {
            let rows = rows(lines, "nika:log");
            assert!(
                rows.iter().all(|row| !row.contains("`!")),
                "{lines}: {rows:?}"
            );
        }
        assert_eq!(
            rows("[\"!nika:write\", \"nika:*\"]", "nika:log"),
            [
                "`permits.tools` line `!nika:write` denies nothing: `nika:*` comes after it and \
              grants the same tools again, and the last line that matches decides — move the `!` \
              line after it, or remove the line"
            ]
        );
        assert_eq!(
            rows("[\"nika:*\", \"!nika:wirte\"]", "nika:log"),
            [
                "`permits.tools` line `!nika:wirte` denies nothing: no builtin has that name — \
              correct the name, or remove the line"
            ]
        );
    }

    /// A line whose only tools a later `!` line denies grants none of them.
    #[test]
    fn a_grant_a_later_line_denies_is_said() {
        let rows = drifted(
            "nika: deny\npermits:\n  tools: [\"nika:write\", \"nika:log\", \"!nika:write\"]\ntasks:\n  \
             t:\n    invoke: { tool: \"nika:log\" }\n",
        );
        assert_eq!(
            rows,
            [
                "`permits.tools` entry `nika:write` admits no tool the body invokes — remove the entry"
            ]
        );
    }

    /// The `permits.net.http` entry a remote MCP server needs is a use: the
    /// host of the server a task reaches counts, and an entry for another
    /// host is still drift.
    #[test]
    fn a_remote_mcp_server_host_is_a_host_the_body_reaches() {
        let yaml = "nika: remote-mcp\npermits:\n  tools: [\"mcp:deepwiki/read_wiki_structure\"]\n  net:\n    http: [\"mcp.deepwiki.com\", \"api.example.com\"]\ntasks:\n  structure:\n    invoke:\n      tool: mcp:deepwiki/read_wiki_structure\n      args:\n        repoName: facebook/react\n";
        let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
        let reach =
            nika_check::McpReach::new("structure", "deepwiki", "https://mcp.deepwiki.com/mcp");
        let unused = |host: &str| {
            format!(
                "`permits.net.http` entry `{host}` matches no host the body reaches \
                 — remove the entry"
            )
        };
        assert_eq!(
            scan_reaching(&wf, false, &[], Some(&[reach])),
            vec![unused("api.example.com")]
        );
        assert_eq!(
            scan_reaching(&wf, false, &[], Some(&[])),
            vec![unused("api.example.com"), unused("mcp.deepwiki.com")],
            "a read registry with no remote reach leaves the body's own hosts"
        );
        assert_eq!(
            scan(&wf),
            Vec::<String>::new(),
            "an unread registry makes no net.http claim beside an `mcp:` call"
        );
    }

    // ─── namespace declarations (vars · env · secrets) ───────────────

    #[test]
    fn typo_repair_precedes_deleting_the_referenced_declaration() {
        let advice = drifted(
            "nika: typo\nconst: { seed: hello, unused: spare }\ntasks:\n  t:\n    infer: { prompt: '${ const.seed }' }\n",
        );
        assert!(
            !advice.iter().any(|row| row.contains("`const.seed`")),
            "typo repair precedes deleting the referenced declaration"
        );
        assert!(
            advice.iter().any(|row| row.contains("`const.unused`")),
            "typo repair precedes deleting the referenced declaration"
        );
    }

    #[test]
    fn quoted_lookalike_is_not_a_declaration_use() {
        let advice = drifted(
            "nika: literal\nconst: { seed: hello }\ntasks:\n  t:\n    infer: { prompt: \"${{ '${ const.seed }' }}\" }\n",
        );
        assert!(
            advice.iter().any(|row| row.contains("`const.seed`")),
            "quoted lookalike is not a declaration use"
        );
    }

    #[test]
    fn unicode_whitespace_typo_still_withholds_deletion_advice() {
        let advice = drifted(
            "nika: typo\nconst: { seed: hello }\ntasks:\n  t:\n    infer: { prompt: '${ const\u{00a0}.seed }' }\n",
        );
        assert!(
            !advice.iter().any(|row| row.contains("`const.seed`")),
            "unicode whitespace typo still withholds deletion advice"
        );
    }

    #[test]
    fn unused_var_env_and_secret_are_hinted() {
        let advice = drifted(
            "nika: w\nconst:\n  topic: \"x\"\ninputs:\n  REGION: { type: string, required: false, default: \"eu\" }\nsecrets:\n  k: { source: env, key: K }\ntasks:\n  a:\n    exec: { command: [\"echo\", \"hi\"] }\n",
        );
        assert_eq!(advice.len(), 3, "unused var env and secret are hinted");
        assert!(
            advice.iter().any(|a| a.contains("`const.topic`")),
            "unused var env and secret are hinted"
        );
        assert!(
            advice.iter().any(|a| a.contains("`inputs.REGION`")),
            "unused var env and secret are hinted"
        );
        assert!(
            advice.iter().any(|a| a.contains("`secrets.k`")),
            "unused var env and secret are hinted"
        );
    }

    #[test]
    fn used_everything_stays_silent() {
        // every declaration referenced — across DIFFERENT surfaces so
        // each walker arm is pinned: prompt · exec env · with · outputs ·
        // the envelope model: · on_error.recover · when:.
        let advice = drifted(
            "nika: w\nmodel: \"${{ inputs.backend }}\"\ninputs:\n  backend: { type: string, required: true }\n  gate: { type: string, required: true }\n  recovered: { type: string, required: true }\n  REGION: { type: string, required: false, default: \"eu\" }\nconst:\n  topic: \"x\"\nsecrets:\n  k: { source: env, key: K }\ntasks:\n  a:\n    when: ${{ inputs.gate == \"yes\" }}\n    with: { token: \"${{ secrets.k }}\" }\n    on_error: { recover: \"${{ inputs.recovered }}\" }\n    exec:\n      command: [\"echo\", \"${{ const.topic }}\"]\n      env: { R: \"${{ inputs.REGION }}\" }\noutputs:\n  out: \"${{ const.topic }}\"\n",
        );
        assert!(advice.is_empty(), "used everything stays silent");
    }

    /// An input a `via:` reads picks the route: it is used, under `run:` and in a task, and an
    /// input nothing reads beside it is still named.
    #[test]
    fn an_input_a_via_reads_is_used() {
        let seat = "seat: { type: { enum: [codex, antigravity] }, default: codex }";
        for (run, own) in [
            (
                "run:\n  access: { via: \"${{ inputs.seat }}\", protocol: acp }\n",
                "",
            ),
            (
                "",
                ", access: { via: \"${{ inputs.seat }}\", protocol: acp }",
            ),
        ] {
            for verb in ["infer", "agent"] {
                let advice = drifted(&format!(
                    "nika: w\ninputs:\n  {seat}\n  spare: {{ type: string, default: x }}\n{run}\
                     tasks:\n  a:\n    {verb}: {{ prompt: hi{own} }}\n"
                ));
                assert_eq!(advice.len(), 1, "{verb} {run}{own}: {advice:?}");
                assert!(advice[0].contains("`inputs.spare`"), "{advice:?}");
            }
        }
    }

    /// An input read only in the path of an agent's `vision:` entry is used: without it the
    /// path has nothing to resolve.
    #[test]
    fn an_input_read_in_an_agents_vision_path_is_used() {
        let advice = drifted(
            "nika: look\nmodel: openai/gpt-6-sol\nrun:\n  access: { via: codex, protocol: acp }\n\
             inputs:\n  name: { type: string, required: true }\n  spare: { type: string, \
             default: x }\npermits:\n  fs:\n    read: [\"pictures/*.png\"]\ntasks:\n  look:\n    \
             agent:\n      vision:\n        - { source: file, path: \"pictures/${{ inputs.name \
             }}\" }\n      prompt: say what it shows\n",
        );
        assert!(
            !advice.iter().any(|row| row.contains("`inputs.name`")),
            "{advice:?}"
        );
        assert!(
            advice.iter().any(|row| row.contains("`inputs.spare`")),
            "the scan still names an input nothing reads: {advice:?}"
        );
    }

    /// The pictures an agent's `vision:` sends are read under `permits.fs.read`, as an
    /// `infer:`'s are: advice to remove their grant would order the removal of a read the run
    /// requires. A templated path hides which file is read, so nothing is claimed. The file
    /// declares no harness route: under one, a bridge judges the grants and none is claimed dead.
    #[test]
    fn a_read_grant_an_agents_vision_needs_is_used() {
        let look = |path: &str| {
            drifted(&format!(
                "nika: look\nmodel: openai/gpt-6-sol\n\
                 inputs:\n  name: {{ type: string, required: true }}\npermits:\n  fs:\n    read: \
                 [\"pictures/cover.png\", \"notes/**\"]\ntasks:\n  look:\n    agent:\n      \
                 vision:\n        - {{ source: file, path: \"{path}\" }}\n      prompt: say what it \
                 shows ${{{{ inputs.name }}}}\n"
            ))
        };
        let read = |advice: &[String]| {
            (advice.iter())
                .filter(|row| row.contains("`permits.fs.read` entry"))
                .cloned()
                .collect::<Vec<_>>()
        };
        let literal = read(&look("pictures/cover.png"));
        assert_eq!(literal.len(), 1, "{literal:?}");
        assert!(literal[0].contains("`notes/**`"), "{literal:?}");
        let templated = read(&look("pictures/${{ inputs.name }}.png"));
        assert!(templated.is_empty(), "{templated:?}");
    }

    #[test]
    fn hints_are_sorted_and_deterministic() {
        let first = drifted(
            "nika: w\nconst:\n  zeta: \"x\"\n  alpha: \"y\"\nsecrets:\n  k2: { source: env, key: K2 }\n  k1: { source: env, key: K1 }\ntasks:\n  a:\n    exec: { command: [\"echo\", \"hi\"] }\n",
        );
        let second = drifted(
            "nika: w\nconst:\n  zeta: \"x\"\n  alpha: \"y\"\nsecrets:\n  k2: { source: env, key: K2 }\n  k1: { source: env, key: K1 }\ntasks:\n  a:\n    exec: { command: [\"echo\", \"hi\"] }\n",
        );
        assert!(first == second, "same input → same order");
        let mut sorted = first.clone();
        sorted.sort();
        assert!(first == sorted, "emitted sorted");
    }

    // ─── the boundary vs the hard diagnostics ────────────────────────

    #[test]
    fn used_but_undeclared_never_produces_a_drift_hint() {
        // `${{ inputs.ghost }}` with NOTHING declared: the conformance
        // ladder owns it (NIKA-VAR-001) — the drift pass stays silent
        // (the two codes must never fire on the same reference).
        let wf = parse(
            "nika: w\ntasks:\n  a:\n    exec: { command: [\"echo\", \"${{ inputs.ghost }}\"] }\n",
            FileId::new(0),
            ParseMode::Strict,
        )
        .expect("fixture parses");
        let report = nika_check::check(&wf);
        assert!(
            report.conformance.iter().any(|c| c.code == "NIKA-VAR-001"),
            "the hard diagnostic fires"
        );
        assert!(scan(&wf).is_empty(), "no drift hint duplicates it");
    }

    #[test]
    fn the_typo_pair_names_two_different_sites() {
        // `topik` DECLARED · `topic` USED — the hard code names the
        // reference (VAR-001), the drift hint names the declaration
        // (topik): both true, never the same site, and the hint clears
        // when the typo is fixed.
        let wf = parse(
            "nika: w\ninputs:\n  topik: { type: string, required: true }\ntasks:\n  a:\n    exec: { command: [\"echo\", \"${{ inputs.topic }}\"] }\n",
            FileId::new(0),
            ParseMode::Strict,
        )
        .expect("fixture parses");
        let report = nika_check::check(&wf);
        assert!(
            report
                .conformance
                .iter()
                .any(|c| c.code == "NIKA-VAR-001" && c.message.contains("inputs.topic")),
            "the typo pair names two different sites"
        );
        let drift = scan(&wf);
        assert_eq!(drift.len(), 1, "the typo pair names two different sites");
        assert!(
            drift[0].contains("`inputs.topik`"),
            "the typo pair names two different sites"
        );
    }

    // ─── permits: exec ───────────────────────────────────────────────

    #[test]
    fn exec_true_without_any_exec_task_is_hinted() {
        let advice = drifted(
            "nika: w\npermits: { exec: true }\ntasks:\n  a:\n    infer: { prompt: hi, max_tokens: 10, model: \"mock/echo\" }\n",
        );
        assert!(
            advice.iter().any(|a| a.contains("`permits.exec: true`")),
            "exec true without any exec task is hinted"
        );
    }

    #[test]
    fn exec_true_with_an_exec_task_is_silent() {
        let advice = drifted(
            "nika: w\npermits: { exec: true }\ntasks:\n  a:\n    exec: { command: [\"echo\", \"hi\"] }\n",
        );
        assert!(
            !advice.iter().any(|a| a.contains("permits.exec")),
            "exec true with an exec task is silent"
        );
    }

    #[test]
    fn exec_false_is_a_posture_never_a_drift() {
        let advice = drifted(
            "nika: w\npermits: { exec: false }\ntasks:\n  a:\n    infer: { prompt: hi, max_tokens: 10, model: \"mock/echo\" }\n",
        );
        assert!(
            !advice.iter().any(|a| a.contains("permits.exec")),
            "exec false is a posture never a drift"
        );
    }

    #[test]
    fn exec_program_list_is_judged_per_entry() {
        // `cargo` is used · `make` is not — ONLY `make` is flagged.
        let advice = drifted(
            "nika: w\npermits: { exec: [\"cargo\", \"make\"] }\ntasks:\n  a:\n    exec: { command: [\"cargo\", \"build\"] }\n",
        );
        assert!(
            advice
                .iter()
                .any(|a| a.contains("`permits.exec` entry `make`")),
            "exec program list is judged per entry"
        );
        assert!(
            !advice.iter().any(|a| a.contains("entry `cargo`")),
            "exec program list is judged per entry"
        );
    }

    #[test]
    fn exec_program_list_with_no_exec_task_flags_every_entry() {
        let advice = drifted(
            "nika: w\npermits: { exec: [\"cargo\", \"make\"] }\ntasks:\n  a:\n    infer: { prompt: hi, max_tokens: 10, model: \"mock/echo\" }\n",
        );
        let exec_hints: Vec<&String> = advice
            .iter()
            .filter(|a| a.contains("`permits.exec` entry"))
            .collect();
        assert_eq!(
            exec_hints.len(),
            2,
            "exec program list with no exec task flags every entry"
        );
    }

    #[test]
    fn shell_form_exec_suppresses_per_entry_program_flags() {
        // a shell command's program set is opaque — no per-entry claim
        // (the form under an allowlist is the hard lane's business).
        let advice = drifted(
            "nika: w\npermits: { exec: [\"cargo\", \"make\"] }\ntasks:\n  a:\n    exec: { shell: \"cargo build && make test\" }\n",
        );
        assert!(
            !advice.iter().any(|a| a.contains("`permits.exec` entry")),
            "shell form exec suppresses per entry program flags"
        );
    }

    // ─── permits: tools ──────────────────────────────────────────────

    #[test]
    fn tools_entry_nothing_invokes_is_hinted() {
        let advice = drifted(
            "nika: w\npermits: { tools: [\"nika:read\", \"mcp:github/*\"] }\ntasks:\n  a:\n    invoke: { tool: \"nika:read\", args: { path: \"./x\" } }\n",
        );
        assert!(
            advice
                .iter()
                .any(|a| a.contains("`permits.tools` entry `mcp:github/*`")),
            "tools entry nothing invokes is hinted"
        );
        assert!(
            !advice.iter().any(|a| a.contains("entry `nika:read`")),
            "tools entry nothing invokes is hinted"
        );
    }

    /// Spec 02 §Harness images `draw:` · the image tool the engine serves a seat runs
    /// `nika:image_generate`: the grant that admits it (exact or glob) is used, while a grant
    /// nothing uses beside it is still named.
    #[test]
    fn a_draw_uses_the_image_generate_grant() {
        for grant in ["nika:image_generate", "nika:*"] {
            let advice = drifted(&format!(
                "nika: w\npermits: {{ tools: [\"{grant}\", \"nika:read\"] }}\ntasks:\n  a:\n    \
                 agent:\n      prompt: \"draw\"\n      images:\n        draw: {{ model: \
                 \"openai/gpt-image-2\" }}\n"
            ));
            assert!(
                !advice
                    .iter()
                    .any(|a| a.contains(&format!("`permits.tools` entry `{grant}`"))),
                "{grant}: {advice:?}"
            );
            assert!(
                advice
                    .iter()
                    .any(|a| a.contains("`permits.tools` entry `nika:read`")),
                "{grant}: {advice:?}"
            );
        }
    }

    #[test]
    fn agent_whitelist_suppresses_tools_entry_flags() {
        // the agent dispatches dynamically; a tools entry may exist to
        // cover its whitelist globs — glob ⊆ glob is undecidable.
        let advice = drifted(
            "nika: w\npermits: { tools: [\"mcp:github/*\"] }\ntasks:\n  a:\n    agent: { prompt: \"triage\", tools: [\"mcp:github/*\"], max_tokens_total: 1000, model: \"mock/echo\" }\n",
        );
        assert!(
            !advice.iter().any(|a| a.contains("`permits.tools` entry")),
            "agent whitelist suppresses tools entry flags"
        );
    }

    /// The qualification workflow of NIK-266 (2026-10-25 · P4): an `agent:` task the
    /// Codex seat runs beside two builtin consumers. `cp` and the fs grants are what the
    /// harness bridge judges its asks against — never "remove the entry" on a run that seats
    /// it, nor the net grant its fetches and web searches are settled by; tools stay judged
    /// (the bridge has no tools plane).
    const BRIDGED: &str = "nika: codex-image\nmodel: openai/gpt-6-sol\nRUN\
        permits:\n  fs:\n    read: [\"./out/codex-image.png\", \"./src/**\"]\n    \
        write: [\"./out/codex-image.png\"]\n  exec: [\"cp\", \"shasum\"]\n  \
        net: { http: [\"example.com\"] }\n  tools: [\"nika:read\", \"nika:write\"]\n\
        tasks:\n  draw:\n    agent:\n      prompt: \"copy the image to ./out\"\n      \
        max_turns: 6\n  digest:\n    after: { draw: success }\n    \
        exec: { command: [\"shasum\", \"-a\", \"256\", \"./out/codex-image.png\"] }\n  \
        measure:\n    after: { draw: success }\n    \
        invoke: { tool: \"nika:read\", args: { path: \"./out/codex-image.png\" } }\n";

    fn bridged(run: &str) -> RawWorkflow {
        let yaml = BRIDGED.replace("RUN", run);
        parse(&yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses")
    }

    #[test]
    fn a_harness_agent_keeps_the_exec_and_fs_grants_its_bridge_judges() {
        let declared = "run:\n  access:\n    via: codex\n    protocol: acp\n";
        let wf = bridged(declared);
        assert!(declares_harness_access(&wf));
        let advice = scan(&wf);
        for kept in [
            "`permits.exec` entry `cp`",
            "`permits.fs.",
            "`permits.net.http` entry `example.com`",
        ] {
            assert!(
                !advice.iter().any(|a| a.contains(kept)),
                "{kept}: the bridge judges this grant, so it is kept"
            );
        }
        let judged = "`permits.tools` entry `nika:write`";
        assert!(
            advice.iter().any(|a| a.contains(judged)),
            "{judged}: a grant no task uses still drifts"
        );
        // A profile declared alone selects `acp` (spec 01 §run): the same bridge judges it.
        let profiled = bridged("run:\n  access:\n    profile: brief\n");
        assert!(
            declares_harness_access(&profiled),
            "a profile alone selects acp"
        );
        // So is a task that selects its own ACP route.
        let own = BRIDGED.replace("RUN", "").replace(
            "      max_turns: 6\n",
            "      max_turns: 6\n      access: { via: codex, protocol: acp }\n",
        );
        let own = parse(&own, FileId::new(0), ParseMode::Strict).expect("fixture parses");
        assert!(declares_harness_access(&own), "a task's own route");
        assert!(scan(&own) == advice, "the same grants are kept and judged");
        // An undeclared route a machine plan seats is bridged by the caller.
        let plain = bridged("");
        assert!(!declares_harness_access(&plain));
        assert!(
            scan_bridged(&plain, true) == advice,
            "a harness agent keeps the exec, fs and net grants its bridge judges"
        );
    }

    /// The negative control: not bridged, the same body still proves `cp` dead —
    /// and a whitelisted agent is native-only, so it bridges nothing. A schema-bound
    /// agent is served by the seat (its final message validated), so it bridges.
    #[test]
    fn without_a_servable_harness_agent_the_exec_drift_stands() {
        let unseated = scan(&bridged(""));
        assert!(
            unseated
                .iter()
                .any(|a| a.contains("`permits.exec` entry `cp` admits a program no task runs")),
            "without a servable harness agent the exec drift stands"
        );
        for (body, servable) in [
            ("      tools: [\"nika:read\"]\n", false),
            ("      schema: { type: object }\n", true),
        ] {
            let yaml = BRIDGED.replace("RUN", "").replace(
                "      max_turns: 6\n",
                &format!("      max_turns: 6\n{body}"),
            );
            let wf = parse(&yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
            assert_eq!(
                scan_bridged(&wf, true)
                    .iter()
                    .any(|a| a.contains("`permits.exec` entry `cp`")),
                !servable,
                "{body}"
            );
        }
    }

    #[test]
    fn templated_tool_names_are_parse_refused_so_no_suppression_case_exists() {
        // The static tool set is complete BY CONSTRUCTION: the closed
        // `nika:`/`mcp:` grammar refuses a templated reference at parse
        // time. This pins WHY the tools/net/fs passes carry no
        // template-suppression arm — if the grammar ever loosens, this
        // test turns red and the suppression must be (re)added.
        let result = parse(
            "nika: w\nconst:\n  t: \"nika:read\"\ntasks:\n  a:\n    invoke: { tool: \"${{ const.t }}\" }\n",
            FileId::new(0),
            ParseMode::Strict,
        );
        assert!(
            result.is_err(),
            "templated tool reference must stay refused"
        );
    }

    // ─── permits: net ────────────────────────────────────────────────

    #[test]
    fn net_entry_matching_no_literal_host_is_hinted() {
        let advice = drifted(
            "nika: w\npermits:\n  net: { http: [\"api.example.com\", \"other.example.com\"] }\n  tools: [\"nika:fetch\"]\ntasks:\n  a:\n    invoke: { tool: \"nika:fetch\", args: { url: \"https://api.example.com/x\" } }\n",
        );
        assert!(
            advice
                .iter()
                .any(|a| a.contains("`permits.net.http` entry `other.example.com`")),
            "net entry matching no literal host is hinted"
        );
        assert!(
            !advice.iter().any(|a| a.contains("entry `api.example.com`")),
            "net entry matching no literal host is hinted"
        );
    }

    /// #2379 · a redirect leads where no URL says, and the run judges every hop by the permits: the
    /// hint never orders the removal of a host a redirect may reach. A fetch that declares
    /// `redirects:` and follows them silences it; one that follows by default gets the condition;
    /// only a body that follows none is told to remove the entry.
    #[test]
    fn a_host_a_redirect_may_reach_is_never_ordered_removed() {
        let body = |args: &str| {
            drifted(&format!(
                "nika: w\npermits:\n  net: {{ http: [\"www.example.com\", \"example.com\"] }}\n  tools: [\"nika:fetch\"]\ntasks:\n  a:\n    invoke: {{ tool: \"nika:fetch\", args: {{ url: \"https://www.example.com/\"{args} }} }}\n"
            ))
        };
        let net = |advice: Vec<String>| -> Vec<String> {
            let net = |a: &String| a.starts_with("`permits.net.http`");
            advice.into_iter().filter(net).collect()
        };
        for asked in [
            ", redirects: {}",
            ", redirects: { follow: true }",
            ", redirects: { max: 3 }",
        ] {
            assert_eq!(net(body(asked)), Vec::<String>::new(), "{asked}");
        }
        assert_eq!(
            net(body("")),
            [
                "`permits.net.http` entry `example.com` matches no host a URL of the body names — \
                 it is unused unless a redirect leads there (a call follows redirects by default, \
                 and the run judges every hop)"
            ]
        );
        for none in [", redirects: { follow: false }", ", redirects: { max: 0 }"] {
            assert_eq!(
                net(body(none)),
                [
                    "`permits.net.http` entry `example.com` matches no host the body reaches — \
                     remove the entry"
                ],
                "{none}"
            );
        }
    }

    #[test]
    fn net_entries_all_unused_when_no_net_effect_exists() {
        let advice = drifted(
            "nika: w\npermits:\n  net: { http: [\"api.example.com\"] }\n  tools: [\"nika:read\"]\ntasks:\n  a:\n    invoke: { tool: \"nika:read\", args: { path: \"./x\" } }\n",
        );
        assert!(
            advice
                .iter()
                .any(|a| a.contains("`permits.net.http` entry `api.example.com`")),
            "net entries all unused when no net effect exists"
        );
    }

    #[test]
    fn dynamic_url_suppresses_net_entry_flags() {
        let advice = drifted(
            "nika: w\nconst:\n  u: \"https://api.example.com/x\"\npermits:\n  net: { http: [\"other.example.com\"] }\n  tools: [\"nika:fetch\"]\ntasks:\n  a:\n    invoke: { tool: \"nika:fetch\", args: { url: \"${{ const.u }}\" } }\n",
        );
        assert!(
            !advice
                .iter()
                .any(|a| a.contains("`permits.net.http` entry")),
            "dynamic url suppresses net entry flags"
        );
    }

    #[test]
    fn an_exec_argv_url_counts_as_a_net_use() {
        // The D1 parity (run 5, 2026-07-29): the checker's exec net-fit
        // REFUSES this exact token undeclared — the drift pass must never
        // name the declared grant dead for the same token (F15: two
        // lanes, one judgment).
        let advice = drifted(
            "nika: w\npermits:\n  exec: [\"curl\"]\n  net: { http: [\"acme.test\"] }\ntasks:\n  crawl:\n    exec: { command: [\"curl\", \"-s\", \"https://acme.test\"] }\n",
        );
        assert!(
            !advice
                .iter()
                .any(|a| a.contains("`permits.net.http` entry")),
            "the exec argv URL is a use"
        );
    }

    #[test]
    fn a_shell_exec_or_dynamic_token_suppresses_net_entry_flags() {
        // No provable completeness: the shell form — and a leading
        // template that can expand to a whole URL — poison the host set
        // rather than order a load-bearing removal.
        let shell = drifted(
            "nika: w\npermits: { exec: true, net: { http: [\"acme.test\"] } }\ntasks:\n  crawl:\n    exec: { shell: \"curl https://acme.test\" }\n",
        );
        assert!(
            !shell.iter().any(|a| a.contains("`permits.net.http` entry")),
            "a shell line hides the host set"
        );
        let dynamic = drifted(
            "nika: w\nconst:\n  u: \"https://acme.test\"\npermits:\n  exec: [\"curl\"]\n  net: { http: [\"acme.test\"] }\ntasks:\n  crawl:\n    exec: { command: [\"curl\", \"${{ const.u }}\"] }\n",
        );
        assert!(
            !dynamic
                .iter()
                .any(|a| a.contains("`permits.net.http` entry")),
            "a leading template hides the host set"
        );
    }

    #[test]
    fn floor_dead_net_entry_is_not_drift_hinted() {
        // `10.0.0.8` can never take effect — the NIKA-SEC-005 escape
        // already names it (the hard lane); the drift hint must NOT
        // double-report the same entry.
        let wf = parse(
            "nika: w\npermits:\n  net: { http: [\"10.0.0.8\", \"api.example.com\"] }\n  tools: [\"nika:fetch\"]\ntasks:\n  a:\n    invoke: { tool: \"nika:fetch\", args: { url: \"https://api.example.com/x\" } }\n",
            FileId::new(0),
            ParseMode::Strict,
        )
        .expect("fixture parses");
        let report = nika_check::check(&wf);
        assert!(
            report
                .capability_escapes
                .iter()
                .any(|e| e.detail.contains("10.0.0.8")),
            "the floor-dead escape fires"
        );
        assert!(
            !scan(&wf).iter().any(|a| a.contains("10.0.0.8")),
            "no second report for the same entry"
        );
    }

    // ─── permits: fs ─────────────────────────────────────────────────

    #[test]
    fn fs_entries_are_judged_per_direction() {
        // read `./in/**` is used · write `./out/**` is not — ONLY the
        // write entry is flagged (a read use never covers a write grant).
        let advice = drifted(
            "nika: w\npermits:\n  fs: { read: [\"./in/**\"], write: [\"./out/**\"] }\n  tools: [\"nika:read\"]\ntasks:\n  a:\n    invoke: { tool: \"nika:read\", args: { path: \"./in/data.txt\" } }\n",
        );
        assert!(
            advice
                .iter()
                .any(|a| a.contains("`permits.fs.write` entry `./out/**`")),
            "fs entries are judged per direction"
        );
        assert!(
            !advice.iter().any(|a| a.contains("`permits.fs.read`")),
            "fs entries are judged per direction"
        );
    }

    #[test]
    fn fs_write_use_via_chart_sibling_counts() {
        // `compile_to: vega_lite` writes `out` AND its `.vl.json`
        // sibling — both literal writes (the fit pass's own law).
        let advice = drifted(
            "nika: w\npermits:\n  fs: { write: [\"./chart.svg\", \"./chart.vl.json\"] }\n  tools: [\"nika:chart\"]\ntasks:\n  a:\n    invoke: { tool: \"nika:chart\", args: { spec: { mark: \"line\" }, out: \"./chart.svg\", compile_to: \"vega_lite\" } }\n",
        );
        assert!(
            !advice.iter().any(|a| a.contains("`permits.fs.write`")),
            "fs write use via chart sibling counts"
        );
    }

    #[test]
    fn dynamic_path_suppresses_fs_entry_flags() {
        let advice = drifted(
            "nika: w\nconst:\n  p: \"./in/data.txt\"\npermits:\n  fs: { read: [\"./other/**\"] }\n  tools: [\"nika:read\"]\ntasks:\n  a:\n    invoke: { tool: \"nika:read\", args: { path: \"${{ const.p }}\" } }\n",
        );
        assert!(
            !advice.iter().any(|a| a.contains("`permits.fs.read` entry")),
            "dynamic path suppresses fs entry flags"
        );
    }

    /// Spec 02 §Vision inputs · a `vision:` file is a read: the grant that covers a literal
    /// path is used (never `remove the entry` advice that would refuse the run), an entry no
    /// file reaches is still dead, and a rendered path hides the read set (no claim).
    #[test]
    fn a_vision_file_uses_the_read_grant_that_covers_it() {
        let advice = drifted(
            "nika: w\npermits:\n  fs: { read: [\"./diagrams/**\", \"./other/**\"] }\ntasks:\n  look:\n    infer:\n      prompt: \"describe\"\n      vision:\n        - { source: file, path: \"./diagrams/flow.png\" }\n        - { source: url, url: \"https://example.com/x.png\" }\n",
        );
        assert!(
            !advice
                .iter()
                .any(|a| a.contains("`permits.fs.read` entry `./diagrams/**`")),
            "a vision file uses the read grant that covers it"
        );
        assert!(
            advice
                .iter()
                .any(|a| a.contains("`permits.fs.read` entry `./other/**`")),
            "a vision file uses the read grant that covers it"
        );
        let rendered = drifted(
            "nika: w\ninputs:\n  pic: { type: string, required: true }\npermits:\n  fs: { read: [\"./diagrams/**\"] }\ntasks:\n  look:\n    infer:\n      prompt: \"describe ${{ inputs.pic }}\"\n      vision:\n        - { source: file, path: \"${{ inputs.pic }}\" }\n",
        );
        assert!(
            !rendered
                .iter()
                .any(|a| a.contains("`permits.fs.read` entry")),
            "a vision file uses the read grant that covers it"
        );
    }

    /// Spec 02 §Harness images · a secret read only by `agent.images.save` is referenced:
    /// 0.125.1 advised `secrets.k` "is declared but never referenced — remove the declaration",
    /// which would leave the save path's reference unresolved.
    #[test]
    fn a_secret_read_only_by_images_save_is_referenced() {
        let advice = drifted(
            "nika: w\nsecrets:\n  k: { source: env, key: K }\ntasks:\n  draw:\n    agent:\n      \
             prompt: \"draw\"\n      images:\n        save: \"./out/${{ secrets.k }}.png\"\n",
        );
        assert!(
            !advice
                .iter()
                .any(|a| a.contains("`secrets.k` is declared but never referenced")),
            "a secret read only by images save is referenced"
        );
        let unread = drifted(
            "nika: w\nsecrets:\n  k: { source: env, key: K }\ntasks:\n  draw:\n    agent:\n      \
             prompt: \"draw\"\n      images:\n        save: \"./out/hero.png\"\n",
        );
        assert!(
            unread
                .iter()
                .any(|a| a.contains("`secrets.k` is declared but never referenced")),
            "a secret nothing reads is still unused"
        );
    }

    /// Spec 02 §Harness images · `agent.images.save` is a write: the grant that covers a literal
    /// path is used (0.125.1 advised "`permits.fs.write` entry `./out/**` matches no path the
    /// body writes — remove the entry", which would refuse the run's write), an entry no image
    /// reaches is still dead, and a rendered path hides the write set (no claim).
    #[test]
    fn an_images_save_path_uses_the_write_grant_that_covers_it() {
        let advice = drifted(
            "nika: w\npermits:\n  fs: { write: [\"./out/**\", \"./other/**\"] }\ntasks:\n  draw:\n    \
             agent:\n      prompt: \"draw\"\n      images:\n        save: \"./out/hero.png\"\n",
        );
        assert!(
            !advice
                .iter()
                .any(|a| a.contains("`permits.fs.write` entry `./out/**`")),
            "an images save path uses the write grant that covers it"
        );
        assert!(
            advice
                .iter()
                .any(|a| a.contains("`permits.fs.write` entry `./other/**`")),
            "an images save path uses the write grant that covers it"
        );
        // A grant that only an image after the first reaches is a use too: the check fits every
        // sibling, so removing it would refuse the save at check.
        let siblings = drifted(
            "nika: w\npermits:\n  fs: { write: [\"./out/hero.png\", \"./out/hero-*.png\"] }\ntasks:\n  \
             draw:\n    agent:\n      prompt: \"draw\"\n      images:\n        save: \
             \"./out/hero.png\"\n",
        );
        assert!(
            !siblings
                .iter()
                .any(|a| a.contains("`permits.fs.write` entry")),
            "an images save path uses the write grant that covers it"
        );
        let rendered = drifted(
            "nika: w\ninputs:\n  name: { type: string, required: true }\npermits:\n  fs: { write: \
             [\"./out/**\"] }\ntasks:\n  draw:\n    agent:\n      prompt: \"draw\"\n      images:\n        \
             save: \"./out/${{ inputs.name }}.png\"\n",
        );
        assert!(
            !rendered
                .iter()
                .any(|a| a.contains("`permits.fs.write` entry")),
            "an images save path uses the write grant that covers it"
        );
    }

    #[test]
    fn no_permits_block_means_no_permits_drift() {
        let advice = drifted("nika: w\ntasks:\n  a:\n    exec: { command: [\"echo\", \"hi\"] }\n");
        assert!(advice.is_empty(), "no permits block means no permits drift");
    }

    // ─── permits: fs — the opaque-exec + glob + multipart models ─────

    #[test]
    fn an_exec_task_poisons_both_fs_sets() {
        // The qr-lanes class (2026-07-29): grants an external binary needs
        // at run — argv literals carry no path semantics, so the hint must
        // NEVER order their removal.
        let advice = drifted(
            "nika: w\npermits:\n  fs: { read: [\"out/smart/**\"], write: [\"out/smart/**\"] }\n  exec: [\"qrt\"]\ntasks:\n  a:\n    exec: { command: [\"qrt\", \"smart\", \"--db\", \"out/smart/smartlink.db\"] }\n",
        );
        assert!(
            !advice.iter().any(|a| a.contains("`permits.fs.")),
            "an exec task poisons both fs sets"
        );
    }

    #[test]
    fn glob_walk_root_counts_as_a_read() {
        // A literal pattern's walk root IS a read: the `./hiring/**` entry
        // is used (silent), the `./other/**` entry is provably dead (flagged).
        let advice = drifted(
            "nika: w\npermits:\n  fs: { read: [\"./hiring/**\", \"./other/**\"] }\n  tools: [\"nika:glob\"]\ntasks:\n  a:\n    invoke: { tool: \"nika:glob\", args: { pattern: \"./hiring/inbox/*.md\" } }\n",
        );
        assert!(
            !advice
                .iter()
                .any(|a| a.contains("`permits.fs.read` entry `./hiring/**`")),
            "glob walk root counts as a read"
        );
        assert!(
            advice
                .iter()
                .any(|a| a.contains("`permits.fs.read` entry `./other/**`")),
            "glob walk root counts as a read"
        );
    }

    #[test]
    fn a_bare_directory_grant_covers_a_walk_inside_it() {
        // The fanout shape: `read: ["./items"]` + pattern `./items/*.md` —
        // the walk root IS the granted directory.
        let advice = drifted(
            "nika: w\npermits:\n  fs: { read: [\"./items\"] }\n  tools: [\"nika:glob\"]\ntasks:\n  a:\n    invoke: { tool: \"nika:glob\", args: { pattern: \"./items/*.md\" } }\n",
        );
        assert!(
            !advice.iter().any(|a| a.contains("`permits.fs.read` entry")),
            "a bare directory grant covers a walk inside it"
        );
    }

    #[test]
    fn dynamic_glob_pattern_poisons_the_read_set() {
        let advice = drifted(
            "nika: w\nconst:\n  src: \"./items\"\npermits:\n  fs: { read: [\"./items\"] }\n  tools: [\"nika:glob\"]\ntasks:\n  a:\n    invoke: { tool: \"nika:glob\", args: { pattern: \"${{ const.src }}/*.md\" } }\n",
        );
        assert!(
            !advice.iter().any(|a| a.contains("`permits.fs.read` entry")),
            "dynamic glob pattern poisons the read set"
        );
    }

    #[test]
    fn fetch_multipart_file_parts_count_as_reads() {
        // The file part's `path` is fs.read-gated at run (the defs
        // contract) — the `./data/**` entry is used; the text part is no fs.
        let advice = drifted(
            "nika: w\npermits:\n  fs: { read: [\"./data/**\"] }\n  tools: [\"nika:fetch\"]\n  net: { http: [\"api.example.com\"] }\ntasks:\n  a:\n    invoke: { tool: \"nika:fetch\", args: { url: \"https://api.example.com/up\", method: \"POST\", multipart: [{ name: \"file\", path: \"./data/report.csv\" }, { name: \"note\", value: \"hi\" }] } }\n",
        );
        assert!(
            !advice.iter().any(|a| a.contains("`permits.fs.read` entry")),
            "fetch multipart file parts count as reads"
        );
    }

    #[test]
    fn a_dynamic_multipart_part_poisons_the_read_set() {
        let advice = drifted(
            "nika: w\nconst:\n  p: \"./data/report.csv\"\npermits:\n  fs: { read: [\"./data/**\"] }\n  tools: [\"nika:fetch\"]\n  net: { http: [\"api.example.com\"] }\ntasks:\n  a:\n    invoke: { tool: \"nika:fetch\", args: { url: \"https://api.example.com/up\", method: \"POST\", multipart: [{ name: \"file\", path: \"${{ const.p }}\" }] } }\n",
        );
        assert!(
            !advice.iter().any(|a| a.contains("`permits.fs.read` entry")),
            "a dynamic multipart part poisons the read set"
        );
    }

    /// The gauntlet's C-D1 class, never repeated: every `nika:image_compose`
    /// input is a read the run needs, so the grant covering it is a use —
    /// the drift scan must not advise removing it. The sheet's write is a
    /// use of the write grant.
    #[test]
    fn image_compose_inputs_count_as_reads_and_out_as_a_write() {
        let advice = drifted(
            "nika: w\npermits:\n  tools: [\"nika:image_compose\"]\n  fs:\n    read: [\"./fx/**\"]\n    write: [\"./out/sheet.png\"]\ntasks:\n  a:\n    invoke: { tool: \"nika:image_compose\", args: { inputs: [\"./fx/a.png\", \"./fx/b.png\"], out: \"./out/sheet.png\" } }\n",
        );
        assert!(
            !advice.iter().any(|a| a.contains("`permits.fs.read` entry")),
            "the read the inputs need is never drift"
        );
        assert!(
            !advice
                .iter()
                .any(|a| a.contains("`permits.fs.write` entry")),
            "image compose inputs count as reads and out as a write"
        );
        // A read entry no input touches is still named.
        let spare = drifted(
            "nika: w\npermits:\n  tools: [\"nika:image_compose\"]\n  fs:\n    read: [\"./fx/**\", \"./private/**\"]\n    write: [\"./out/sheet.png\"]\ntasks:\n  a:\n    invoke: { tool: \"nika:image_compose\", args: { inputs: [\"./fx/a.png\"], out: \"./out/sheet.png\" } }\n",
        );
        assert!(
            spare.iter().any(|a| a.contains("`./private/**`")),
            "image compose inputs count as reads and out as a write"
        );
        assert!(
            !spare.iter().any(|a| a.contains("`./fx/**`")),
            "image compose inputs count as reads and out as a write"
        );
    }

    /// The files a media tool reads beside its `out` (`image_fx` `input`,
    /// `chart` `data.path`, `image_generate` `image`) are reads the run needs:
    /// the grant covering them is a use, never advice to remove it.
    #[test]
    fn a_media_read_beside_out_counts_as_a_read() {
        for (tool, args) in [
            (
                "nika:image_fx",
                "{ input: \"./in/a.png\", out: \"./out/b.png\", ops: [{ resize: { width: 32 } }] }",
            ),
            (
                "nika:chart",
                "{ data: { path: \"./in/rows.json\" }, chart: { type: bar, x: a, y: b }, out: \"./out/c.svg\" }",
            ),
            (
                "nika:image_generate",
                "{ provider: openai, mode: edit, image: \"./in/a.png\", prompt: \"sky\", output_dir: \"./out\" }",
            ),
        ] {
            let advice = drifted(&format!(
                "nika: w\npermits:\n  tools: [\"{tool}\"]\n  fs:\n    read: [\"./in/**\"]\n    write: [\"./out/**\"]\ntasks:\n  a:\n    invoke: {{ tool: \"{tool}\", args: {args} }}\n"
            ));
            assert!(
                !advice.iter().any(|a| a.contains("`permits.fs.read` entry")),
                "{tool}: the read the call needs is never drift: {advice:?}"
            );
        }
    }

    /// A templated input list hides the read set: no claim, never wrong.
    #[test]
    fn a_dynamic_image_compose_list_poisons_the_read_set() {
        let advice = drifted(
            "nika: w\nconst:\n  frames: [\"./frames/a.png\"]\npermits:\n  tools: [\"nika:image_compose\"]\n  fs:\n    read: [\"./frames/**\"]\n    write: [\"./out/sheet.png\"]\ntasks:\n  a:\n    invoke: { tool: \"nika:image_compose\", args: { inputs: \"${{ const.frames }}\", out: \"./out/sheet.png\" } }\n",
        );
        assert!(
            !advice.iter().any(|a| a.contains("`permits.fs.read` entry")),
            "a dynamic image compose list poisons the read set"
        );
    }

    /// A `multipart:` list the scan cannot read (a `${{ }}` template, or a
    /// part that is not an object) hides the files it sends: the read grant
    /// that may cover them is never named for removal.
    #[test]
    fn a_multipart_list_the_scan_cannot_read_poisons_the_read_set() {
        let advice = |multipart: &str| {
            drifted(&format!(
                "nika: w\nconst:\n  parts: []\n  part: x\npermits:\n  fs: {{ read: [\"./data/**\"] }}\n  tools: [\"nika:fetch\"]\n  net: {{ http: [\"api.example.com\"] }}\ntasks:\n  a:\n    invoke: {{ tool: \"nika:fetch\", args: {{ url: \"https://api.example.com/up\", method: \"POST\", multipart: {multipart} }} }}\n"
            ))
        };
        // A text part alone reads no file: the grant is named as unused.
        let text = advice("[{ name: note, value: hi }]");
        assert_eq!(
            text.iter()
                .filter(|a| a.contains("`permits.fs.read` entry") && a.contains("`./data/**`"))
                .count(),
            1,
            "a multipart list the scan cannot read poisons the read set"
        );
        for multipart in ["\"${{ const.parts }}\"", "[\"${{ const.part }}\"]"] {
            let hidden = advice(multipart);
            assert!(
                !hidden.iter().any(|a| a.contains("`permits.fs.read` entry")),
                "{multipart}: a multipart list the scan cannot read poisons the read set"
            );
        }
    }

    /// A `prompt: { file: }` is read under `permits.fs.read`: the drift scan
    /// told the author to remove that grant, and the check then refused the
    /// file (NIKA-SEC-004).
    #[test]
    fn a_project_file_is_a_use_of_the_read_grant() {
        let advice = drifted(
            "nika: w\nmodel: mock/echo\npermits:\n  fs: { read: [\"prompts/brief.md\", \"spare/**\"] }\ntasks:\n  brief:\n    infer: { prompt: { file: \"prompts/brief.md\" }, max_tokens: 10 }\noutputs:\n  b: ${{ tasks.brief.output }}\n",
        );
        let reads: Vec<&String> = advice
            .iter()
            .filter(|a| a.contains("`permits.fs.read` entry"))
            .collect();
        assert_eq!(reads.len(), 1, "a project file is a use of the read grant");
        assert!(
            reads[0].contains("`spare/**`"),
            "a project file is a use of the read grant"
        );
    }

    // ─── the composition bridge (NIK-273) ────────────────────────────

    const LOG_CHILD: &str = "nika: log\npermits: { exec: [\"git\"], fs: { read: [\"./repo/**\"] } }\ntasks:\n  log:\n    exec: { command: [\"git\", \"-C\", \"./repo\", \"log\"] }\noutputs:\n  text: { value: \"${{ tasks.log.output }}\", type: string }\n";

    /// A caller whose `git`, `./repo/**` and `docs.example.com` grants only
    /// its child uses, beside a `nika:glob` grant nothing uses.
    const CALLER: &str = "nika: caller\nconst: { spare: x }\npermits:\n  exec: [\"git\"]\n  fs: { read: [\"./repo/**\"] }\n  tools: [\"nika:jq\", \"nika:glob\"]\ntasks:\n  call:\n    invoke: { workflow: \"./log.nika\" }\n    returns: { object: { text: string } }\n  count:\n    with: { log: \"${{ tasks.call.output.text }}\" }\n    invoke: { tool: \"nika:jq\", args: { input: \"${{ with.log }}\", expression: \"length\" } }\n";

    fn composed_drift(caller: &str, child: &str) -> Vec<String> {
        let wf = parse(caller, FileId::new(0), ParseMode::Strict).expect("fixture parses");
        let report = nika_check::check_composed(&wf, "caller.nika", &mut |path| match path {
            "log.nika" => Ok(child.to_owned()),
            other => Err(format!("no fixture for {other}")),
        });
        scan_composed(&wf, false, &report.composed_calls)
    }

    #[test]
    fn a_grant_the_child_runs_on_is_never_dead() {
        let advice = composed_drift(CALLER, LOG_CHILD);
        assert!(
            !advice
                .iter()
                .any(|a| a.contains("`git`") || a.contains("./repo/**")),
            "the child's program and its subprocess's read are load-bearing"
        );
        assert!(
            advice.iter().any(|a| a.contains("`nika:glob`")),
            "a grant nothing uses still drifts"
        );
        assert!(
            advice.iter().any(|a| a.contains("`const.spare`")),
            "the declaration family is untouched"
        );
    }

    #[test]
    fn a_child_call_no_composed_check_resolved_silences_the_permits_drift() {
        let wf = parse(CALLER, FileId::new(0), ParseMode::Strict).expect("fixture parses");
        let advice = scan(&wf);
        assert!(
            !advice.iter().any(|a| a.contains("`permits.")),
            "an unread child may use any grant"
        );
        assert!(
            advice.iter().any(|a| a.contains("`const.spare`")),
            "a child call no composed check resolved silences the permits drift"
        );
        // The same file with no child call is judged per entry, as before.
        let flat = CALLER.replace(
            "  call:\n    invoke: { workflow: \"./log.nika\" }\n    returns: { object: { text: string } }\n",
            "",
        )
        .replace("\"${{ tasks.call.output.text }}\"", "\"x\"");
        let advice = drifted(&flat);
        assert!(
            advice.iter().any(|a| a.contains("`git`")),
            "no child, no hold"
        );
    }

    /// A child's subprocess reaches only what its own declared block grants
    /// (it runs under `child ∩ parent`): a caller entry outside that block is
    /// dead however opaque the subprocess is, and still drifts.
    #[test]
    fn a_grant_outside_the_childs_own_boundary_still_drifts() {
        let caller = "nika: caller\npermits:\n  exec: [\"git\"]\n  tools: [\"nika:glob\"]\n  net: { http: [\"unused.example.com\"] }\n  fs: { read: [\"./repo/**\", \"./secrets/**\"], write: [\"./out/**\"] }\ntasks:\n  call:\n    invoke: { workflow: \"./log.nika\" }\n    returns: { object: { text: string } }\noutputs:\n  log: ${{ tasks.call.output.text }}\n";
        let advice = composed_drift(caller, LOG_CHILD);
        for dead in [
            "entry `./secrets/**`",
            "entry `./out/**`",
            "entry `unused.example.com`",
            "entry `nika:glob`",
        ] {
            assert!(advice.iter().any(|a| a.contains(dead)), "`{dead}` is dead");
        }
        assert!(
            !advice
                .iter()
                .any(|a| a.contains("entry `git`") || a.contains("entry `./repo/**`")),
            "the child's program and read are held"
        );
    }
}
