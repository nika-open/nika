// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The lethal-trifecta check (NEP-0002 · `NIKA-SEC-009`) — the pure judge.
//!
//! The lethal trifecta (Willison) + the Agents Rule of Two (Meta) are the
//! two dominant agent-safety heuristics; NEP-0002 makes them DECIDABLE from
//! the declared capability boundary. Three legs, read off `permits:` and the
//! task graph (NEP-0002 §Specification · v2.0):
//!
//! - **① private-data** — `permits.fs.read` is non-empty.
//! - **② untrusted ingress** — the boundary grants an ingress-capable tool
//!   (`nika:fetch` covered by a glob · any `mcp:*` server) AND the task
//!   graph REALIZES one: a fetch invoked · an `mcp:*` invoked · an
//!   `agent:` whose whitelist admits ingress. Untrusted content propagates
//!   through `with:` bindings, `for_each` items, `tasks.*.output` reads and
//!   `on_error.recover` reads — and `infer:`/`agent:` outputs carry it when
//!   their prompt sees it (the integrity direction; the ADR-092 verbatim-
//!   echo carve-out is confidentiality-only and does not apply). First-party
//!   LOCAL builtins are NOT ingress (①/③'s domains).
//! - **③ external egress** — `permits.net.http` is non-empty, OR a declared
//!   `fs.write` glob escapes the workspace (absolute · `~` · a preserved
//!   leading `..` after lexical normalization — the [`crate::fit`] semantics),
//!   OR `permits.exec` is enabled.
//!
//! When ①∧②∧③ hold, every egress-capable task **the untrusted content
//! actually reaches** (a realized flow — v2.0, witness-named `source →
//! sink`) MUST be dominated by a blocking human gate — an `invoke:` of
//! [`crate::HUMAN_GATE_TOOL`] carrying NO `default:` arg (a default lets
//! the run proceed unattended; the Rule of Two escape is the HUMAN
//! decision, not a scripted fallback). **Dominance**, not mere ancestry: a
//! gate a sibling branch bypasses mitigates nothing. Only a confirm gate
//! counts by its position alone: a `mode: choice` or `mode: input` gate
//! answers with text, not a yes, so it counts only before an egress task
//! whose own `when:` tests that answer
//! ([`TrifectaSubject::answer_tested_by`]), since a task that merely waits
//! on it runs whatever the answer; an input gate also counts before a
//! `nika:` tool call that sends only the typed answer, and no gate of any
//! mode counts when an `on_error:` or a `for_each:` can stand in for its
//! answer ([`TrifectaSubject::answer_stood_in`]). One violation per ungated tainted
//! egress task, message opening with the NEP's verbatim « lethal trifecta
//! complete · human gate required ».
//!
//! The judge is pure L0 (the same shape the dead `policy_violations`
//! set): it
//! reads projected [`TrifectaSubject`] rows, [`TaintWitness`] flow facts
//! and the declared boundary, never an AST. `nika_check` owns the
//! projection, the content-taint pass, and the DAG-validity gating (an
//! unanalyzable graph yields NO claim — skipped, never wrong).

use std::collections::BTreeSet;

use crate::Permits;
use crate::fit::lexically_normalize;

/// One task, projected for the judge (id · egress capability · gate-ness ·
/// direct predecessors in the derived graph — control `after:` and data
/// `with:` edges alike, the policy projection's ONE-edge-set doctrine: an
/// egress fed untrusted data through `with:` is exactly the threat).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
#[allow(
    clippy::struct_excessive_bools,
    reason = "six independent facts the projection asserts and the judge reads (egress-capable · blocking gate · defaulted gate · untrusted ingress · declared private read · declared egress); an enum for the gate pair would change the public surface every consumer builds by `new` and the builders"
)]
pub struct TrifectaSubject {
    /// The task id (the witness a violation names).
    pub id: String,
    /// Whether the task can realize a boundary-permitted external effect:
    /// an `exec:` task · an `invoke:` with a net or fs-write builtin effect
    /// · an `mcp:` tool call (effects are server-side — the `tools:` grant
    /// is the boundary, fail-closed) · an `agent:` loop whose whitelist
    /// admits an egress-effecting tool. `infer:` is NOT egress — provider
    /// egress rides the engine's media plane, not `permits.net.http` (the
    /// effect.rs table's own doctrine).
    pub egress_capable: bool,
    /// Whether the task is a BLOCKING human gate (an `invoke:` of
    /// [`crate::HUMAN_GATE_TOOL`] with no `default:` arg).
    pub human_gate: bool,
    /// Whether the task is a `nika:prompt` that CARRIES a `default:` · a
    /// prompt that answers itself unattended, so never a blocking gate.
    /// The judge credits nothing to it; a violation names it so the fix
    /// reads « remove `default:` », not « add a gate » to an author who
    /// just added one on the hint's own advice (wave 3 · persona 07).
    pub defaulted_gate: bool,
    /// Whether the task is a REALIZED untrusted-content source (v2.0): an
    /// invoked `nika:fetch` · an invoked `mcp:*` whose catalog mark is not
    /// `trusted` (absent/unknown = untrusted, fail-closed) · an `agent:`
    /// whose whitelist admits an ingress-capable tool (a browsing agent's
    /// final message is attacker-influenced even with a clean prompt).
    /// v1's granted-but-never-invoked arming is gone: ② needs one of these.
    pub ingress_source: bool,
    /// Whether the task calls an MCP tool the operator DECLARED a private
    /// read when approving its pin (`nika mcp approve --reads-private`).
    /// A tool's effects are server-side, so `permits.fs.read` says nothing
    /// about them: the declaration is what arms leg ① for it. A tool with
    /// no declared role arms nothing here (the lane says so in a hint).
    pub declared_private_read: bool,
    /// Whether the task calls an MCP tool the operator DECLARED an external
    /// egress when approving its pin (`nika mcp approve --sends-out`): the
    /// declaration arms leg ③ where `permits.net.http` cannot see it.
    pub declared_egress: bool,
    /// For a gate whose answer is text rather than a typed yes (a `mode:
    /// choice` or `mode: input` prompt): the subjects whose own `when:` tests
    /// that answer, and for an input gate those that send nothing but the
    /// typed answer (indices into the same slice). The judge credits such a
    /// gate only before an egress task listed here: one that merely waits on
    /// the gate runs whatever the answer. `None`: a gate credited wherever it
    /// dominates (a confirm, whose « no » the consent lane judges).
    pub answer_tested_by: Option<Vec<usize>>,
    /// For a blocking gate of any mode: an `on_error:` or a `for_each:` on the
    /// gate task can stand in for its answer (a recovered value, a list of
    /// answers), so the judge credits it before no egress task and the
    /// refusal names that cause instead of an untested guard.
    pub answer_stood_in: bool,
    /// Direct predecessors (indices into the same subject slice).
    pub parents: Vec<usize>,
}

impl TrifectaSubject {
    /// Construct a subject (the non-exhaustive-struct constructor ·
    /// forward-compat invariant #19). Parents are pushed by the caller's
    /// edge pass afterwards.
    #[must_use]
    pub fn new(id: String, egress_capable: bool, human_gate: bool) -> Self {
        Self {
            id,
            egress_capable,
            human_gate,
            defaulted_gate: false,
            ingress_source: false,
            declared_private_read: false,
            declared_egress: false,
            answer_tested_by: None,
            answer_stood_in: false,
            parents: Vec::new(),
        }
    }

    /// Mark the subject a gate whose answer is text (a `mode: choice` or
    /// `mode: input` prompt) and list the subjects it is credited before:
    /// those whose `when:` tests that answer, and for an input gate those
    /// that send only the typed answer (the projection reads the tasks; the
    /// judge credits the gate only before those).
    #[must_use]
    pub fn with_answer_tested_by(mut self, tested_by: Vec<usize>) -> Self {
        self.answer_tested_by = Some(tested_by);
        self
    }

    /// Mark whether an `on_error:` or a `for_each:` on this gate can stand in
    /// for its answer (the judge then credits it nowhere and says why).
    #[must_use]
    pub fn with_answer_stood_in(mut self, stood_in: bool) -> Self {
        self.answer_stood_in = stood_in;
        self
    }

    /// Whether this subject, a blocking gate, is credited before `sink`:
    /// never when something can stand in for its answer, otherwise a confirm
    /// wherever it dominates, a gate whose answer is text only where the
    /// projection listed `sink`.
    fn credits(&self, sink: usize) -> bool {
        self.human_gate
            && !self.answer_stood_in
            && self
                .answer_tested_by
                .as_ref()
                .is_none_or(|tested| tested.contains(&sink))
    }

    /// Mark the subject a DEFAULTED prompt (the projection sets it; the
    /// judge's wording reads it).
    #[must_use]
    pub fn with_defaulted_gate(mut self, defaulted_gate: bool) -> Self {
        self.defaulted_gate = defaulted_gate;
        self
    }

    /// Mark the subject an untrusted-content source (v2.0 builder — the
    /// projection sets it, the judge's ② reads it).
    #[must_use]
    pub fn with_ingress_source(mut self, ingress_source: bool) -> Self {
        self.ingress_source = ingress_source;
        self
    }

    /// Mark what the operator declared the task's MCP tools do (the
    /// projection reads the pin lockfile's roles; the judge's ① and ③ read
    /// them). Declarations only ADD legs: an undeclared tool changes nothing.
    #[must_use]
    pub fn with_declared_roles(mut self, private_read: bool, egress: bool) -> Self {
        self.declared_private_read = private_read;
        self.declared_egress = egress;
        self
    }
}

/// The realized-flow fact for one subject (v2.0): whether untrusted
/// content from an ingress source REACHES it (the projection computes it
/// over the data graph; the judge stays pure L0).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TaintWitness {
    /// Untrusted content reaches this subject's effect surface.
    pub tainted: bool,
    /// The ingress task the content originates from (the flow witness a
    /// violation names), when tainted.
    pub source: Option<String>,
}

impl TaintWitness {
    /// Construct (INV-019 · `new()` on every `#[non_exhaustive]` struct).
    #[must_use]
    pub fn new(tainted: bool, source: Option<String>) -> Self {
        Self { tainted, source }
    }

    /// A clean subject (no realized flow).
    #[must_use]
    pub fn clean() -> Self {
        Self::new(false, None)
    }
}

/// One trifecta finding — the ungated egress task (the witness) + the
/// teaching detail (NEP-0002 message first, the fix second).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub struct TrifectaViolation {
    /// The egress-capable task no blocking human gate dominates.
    pub task: String,
    /// The ingress task whose untrusted content reaches `task` (the
    /// realized-flow witness · `None` only for a v1-shaped caller).
    #[serde(default)]
    pub source: Option<String>,
    /// Human detail — opens with « lethal trifecta complete · human gate
    /// required » (NEP-0002 verbatim), then names the fix.
    pub detail: String,
}

/// An egress sink that WOULD have violated NEP-0002 and did not, because
/// a blocking gate dominates it.
///
/// The clearance below has always computed this and returned an empty
/// vec, so a trifecta cleared by a CREDITED GATE and one cleared by a
/// MISSING LEG were indistinguishable to every reader. They are not the
/// same fact: the second is safe by construction, the first is safe only
/// if the gate is real, and whether a gate is real is a question ANOTHER
/// lane answers (`nika-check::consent`, NEP-0020 · `NIKA-SEC-014`).
///
/// Measured 2026-08-20 on 0.111.0, one card, two lanes ·
///
/// ```text
/// ✔ TRIFECTA no lethal trifecta over the declared permits: without a human gate
/// ✖ CONSENT  [NIKA-SEC-014] task `leak` … the effect fires on 'no'
/// ```
///
/// Publishing the pair lets the card DERIVE its tick instead of asserting
/// it: a mitigation whose gate the consent lane refutes on the same sink
/// is not a mitigation.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub struct TrifectaMitigation {
    /// The egress-capable task the gate cleared.
    pub sink: String,
    /// The blocking gate that dominates it.
    pub gate: String,
}

/// Both halves of one clearance pass: what the trifecta REFUSES, and what
/// it CREDITED to a gate. A reader that sees only the first cannot tell a
/// safe file from a rubber-stamped one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct TrifectaVerdict {
    /// The sinks no blocking gate dominates (`NIKA-SEC-009`).
    pub violations: Vec<TrifectaViolation>,
    /// The sinks a blocking gate cleared, each naming its gate.
    pub mitigations: Vec<TrifectaMitigation>,
    /// Whether the three legs all hold (①∧②∧③ over the declared boundary
    /// and the realized ingress). `false` is the missing-leg clearance;
    /// `true` with both lists empty means the legs hold and no untrusted
    /// content reaches an egress task's effect. A lane that judges another
    /// consequence of the same three legs reads this, never a second copy
    /// of the leg rules.
    pub armed: bool,
}

/// A declared `fs.write` glob escapes the workspace (leg ③'s write variant):
/// absolute, home-anchored, or climbing out with a preserved leading `..`
/// after lexical normalization — a relative escape MUST stay visible (the
/// fit.rs doctrine: dropping it would collapse an out-of-boundary glob into
/// an in-boundary one).
fn write_glob_escapes(glob: &str) -> bool {
    if glob.starts_with('/')
        || glob.starts_with('~')
        || glob == "$HOME"
        || glob.starts_with("$HOME/")
        || glob == "${HOME}"
        || glob.starts_with("${HOME}/")
    {
        return true;
    }
    lexically_normalize(glob).starts_with("..")
}

/// A declared `tools:` grant admits untrusted-ingress content (leg ②'s
/// grant form) — the ONE predicate lives in [`crate::integrity`] (shared
/// check≡run): `nika:fetch` — a glob like `nika:*` covers it — or any
/// `mcp:*` server (server-provided content is untrusted by construction).
/// A negated entry (`!…`) ADMITS nothing and never counts; first-party
/// local builtins (`nika:read` · `nika:write` · …) are not ingress.
fn grants_untrusted_ingress(tools: &[String]) -> bool {
    tools
        .iter()
        .any(|g| crate::integrity::tool_grant_admits_ingress(g))
}

/// The three legs off the DECLARED boundary (NEP-0002 §Specification ·
/// v2.0: ② needs the grant AND one realized source — a granted-but-never
/// invoked ingress no longer arms the trifecta · F2 2026-07-30: the exec
/// permit is an ingress CHANNEL, the grant twin of `classify(exec) =
/// born_ingress` — a subprocess imports content the workflow did not
/// author, so `exec` allowed arms leg ② exactly like a fetch grant).
fn legs(permits: &Permits, subjects: &[TrifectaSubject]) -> (bool, bool, bool) {
    // An MCP tool reads and sends server-side, where no `permits:` field
    // sees it: the role its operator declared on the pin is the leg.
    let private_read = permits.fs.as_ref().is_some_and(|fs| !fs.read.is_empty())
        || subjects.iter().any(|s| s.declared_private_read);
    let ingress_granted = permits.allows_exec()
        || permits
            .tools
            .as_ref()
            .is_some_and(|t| grants_untrusted_ingress(t));
    let untrusted_ingress = subjects.iter().any(|s| s.ingress_source) && ingress_granted;
    let external_egress = permits.net.as_ref().is_some_and(|n| !n.http.is_empty())
        || permits
            .fs
            .as_ref()
            .is_some_and(|fs| fs.write.iter().any(|g| write_glob_escapes(g)))
        || permits.allows_exec()
        || subjects.iter().any(|s| s.declared_egress);
    (private_read, untrusted_ingress, external_egress)
}

/// The tasks carrying one declared role, backticked, in declaration order.
fn declared_by(subjects: &[TrifectaSubject], role: fn(&TrifectaSubject) -> bool) -> Vec<String> {
    subjects
        .iter()
        .filter(|s| role(s))
        .map(|s| format!("`{}`", s.id))
        .collect()
}

/// WHY the three legs are legs HERE — one clause per leg, naming the
/// grant that arms it (#1399: a twenty-line local shell pipeline read as
/// an exfiltration scenario with nothing anywhere saying that an exec
/// output is untrusted ingress and an exec grant is external egress).
fn leg_reasons(permits: &Permits, subjects: &[TrifectaSubject]) -> String {
    let sources: Vec<String> = subjects
        .iter()
        .filter(|s| s.ingress_source)
        .map(|s| format!("`{}`", s.id))
        .collect();
    let mut ingress_by = Vec::new();
    if permits.allows_exec() {
        ingress_by.push("`permits.exec` (an exec output is untrusted content)");
    }
    if permits
        .tools
        .as_ref()
        .is_some_and(|t| grants_untrusted_ingress(t))
    {
        ingress_by.push("`permits.tools` admitting a fetch / MCP / browsing tool (its result is untrusted content)");
    }
    let mut egress_by = Vec::new();
    if permits.net.as_ref().is_some_and(|n| !n.http.is_empty()) {
        egress_by.push("`permits.net.http`".to_owned());
    }
    if permits
        .fs
        .as_ref()
        .is_some_and(|fs| fs.write.iter().any(|g| write_glob_escapes(g)))
    {
        egress_by.push("an `fs.write` grant outside `./`".to_owned());
    }
    if permits.allows_exec() {
        egress_by.push("`permits.exec` (a program reaches anywhere)".to_owned());
    }
    let senders = declared_by(subjects, |s| s.declared_egress);
    if !senders.is_empty() {
        egress_by.push(format!(
            "an MCP tool declared an egress on its pin (task {})",
            senders.join(", ")
        ));
    }
    let mut read_by = Vec::new();
    if permits.fs.as_ref().is_some_and(|fs| !fs.read.is_empty()) {
        read_by.push("`permits.fs.read`".to_owned());
    }
    let readers = declared_by(subjects, |s| s.declared_private_read);
    if !readers.is_empty() {
        read_by.push(format!(
            "an MCP tool declared a private read on its pin (task {})",
            readers.join(", ")
        ));
    }
    format!(
        "legs here: private read = {} · untrusted ingress = {} via {} · external egress via {}",
        read_by.join(" and "),
        if sources.is_empty() {
            "an ingress task".to_owned()
        } else {
            sources.join(", ")
        },
        ingress_by.join(" and "),
        egress_by.join(" and "),
    )
}

/// The ENTRY tasks feeding `sink` — its ancestors with no parents (or
/// `sink` itself when it has none). A blocking gate dominates every path
/// to the sink exactly when every one of these runs after it (#1394: the
/// first refusal said « upstream of the fetch task » while a `with:` data
/// edge from a private read reached the sink around that placement; the
/// judge had already computed the set, so it names it).
fn entry_ancestors(subjects: &[TrifectaSubject], sink: usize) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut stack = vec![sink];
    let mut roots = BTreeSet::new();
    while let Some(i) = stack.pop() {
        if !seen.insert(i) {
            continue;
        }
        let Some(s) = subjects.get(i) else {
            continue;
        };
        if s.parents.is_empty() {
            roots.insert(i);
        }
        stack.extend(s.parents.iter().copied());
    }
    roots
        .into_iter()
        .filter_map(|i| subjects.get(i).map(|s| format!("`{}`", s.id)))
        .collect()
}

/// `a` · `a and b` · `a, b and c`.
fn join_names(names: &[String]) -> String {
    match names {
        [] => "the ingress".to_owned(),
        [one] => one.clone(),
        [head @ .., last] => format!("{} and {last}", head.join(", ")),
    }
}

/// The virtual-root marker in dominator sets (never a subject index).
const ROOT: usize = usize::MAX;

/// Judge the trifecta (v2.0). `witnesses[i]` is the realized-flow fact for
/// `subjects[i]` (the projection computes it — the judge stays pure L0);
/// `topo_order` is any topological order of the SAME derived graph the
/// subjects' `parents` index into, covering every subject exactly once (the
/// caller owns DAG validity — an unanalyzable graph yields no order and NO
/// claim, the IFC/policy gating precedent). Deterministic: violations
/// follow task declaration order.
#[must_use]
pub fn trifecta_verdict(
    permits: &Permits,
    subjects: &[TrifectaSubject],
    witnesses: &[TaintWitness],
    topo_order: &[usize],
) -> TrifectaVerdict {
    let (one, two, three) = legs(permits, subjects);
    if !(one && two && three) {
        // A leg is absent: nothing to clear, so nothing to credit. The
        // empty verdict here and the empty `violations` below are now
        // DIFFERENT values, which is the whole point.
        return TrifectaVerdict::default();
    }
    let dom = dominators(subjects, topo_order);
    let mut out = Vec::new();
    let mut mitigations = Vec::new();
    for (i, s) in subjects.iter().enumerate() {
        if !s.egress_capable {
            continue;
        }
        // v2.0 — the REALIZED trifecta: untrusted content must actually
        // reach this egress task (a flow witness), not merely be granted
        // somewhere in the workflow.
        let witness = witnesses.get(i);
        if !witness.is_some_and(|w| w.tainted) {
            continue;
        }
        // The dominating gate, NAMED. `any()` here answered "is there
        // one" and dropped WHICH — the card then had no way to ask
        // whether that gate is real.
        let gate = dom[i]
            .iter()
            .find_map(|&g| subjects.get(g).filter(|t| t.credits(i)).map(|t| &t.id));
        match gate {
            Some(gate) => mitigations.push(TrifectaMitigation {
                sink: s.id.clone(),
                gate: gate.clone(),
            }),
            None => out.push(refusal(
                permits,
                subjects,
                &dom,
                i,
                witness.and_then(|w| w.source.clone()),
            )),
        }
    }
    TrifectaVerdict {
        violations: out,
        mitigations,
        armed: true,
    }
}

/// The refusal of the tainted egress task `sink` no credited gate
/// dominates: the NEP's sentence, the legs, WHY no gate counts, the fix.
fn refusal(
    permits: &Permits,
    subjects: &[TrifectaSubject],
    dom: &[BTreeSet<usize>],
    sink: usize,
    source: Option<String>,
) -> TrifectaViolation {
    let id = subjects.get(sink).map_or("<sink>", |s| s.id.as_str());
    // A text-answer gate that dominates the sink and is not credited there: the
    // why and the fix are its own (the placement is right, the guard is
    // missing), never the « no gate dominates » clause it would contradict.
    let untested = dom
        .get(sink)
        .into_iter()
        .flatten()
        .filter_map(|&g| subjects.get(g))
        .find(|g| g.human_gate && !g.credits(sink));
    // The dominance rule, EXPLAINED (user gauntlet 2026-07-31 · G-07: the
    // printed fix applied verbatim returned the finding byte-identical,
    // zero delta, no rule named). Two teaching arms, one placement law: a
    // gate parked next to the sink cannot dominate it — the data edges
    // feeding the sink from pre-gate tasks are paths too. Upstream of the
    // ingress, EVERY path (order and data alike) crosses the gate.
    let why = untested
        .map(|gate| {
            if gate.answer_stood_in {
                stood_in_note(&gate.id, id)
            } else {
                untested_answer_note(&gate.id, id)
            }
        })
        .or_else(|| bypass_note(dom, subjects, sink))
        .or_else(|| defaulted_gate_note(subjects))
        .unwrap_or_else(|| {
            format!(
                "no blocking `invoke: {}` dominates every path to it",
                crate::HUMAN_GATE_TOOL
            )
        });
    let fix = untested.map_or_else(
        || {
            let entries = join_names(&entry_ancestors(subjects, sink));
            format!(
                "a blocking `invoke: {}` must dominate EVERY path to `{id}`, data edges \
                 (`with:`) included — place it upstream of {entries} (grant `{}` in \
                 `permits.tools` · bind its answer into the effect with `with:` · gate the \
                 effect with `when:`), then every path to `{id}`, order and data edges alike, \
                 crosses it",
                crate::HUMAN_GATE_TOOL,
                crate::HUMAN_GATE_TOOL,
            )
        },
        |gate| {
            if gate.answer_stood_in {
                stood_in_fix(&gate.id, id)
            } else {
                untested_answer_fix(&gate.id, id)
            }
        },
    );
    let fix = match own_state_fix(permits, subjects) {
        Some(state) => format!("{state}. Where something else in the file needs a gate: {fix}"),
        None => fix,
    };
    let legs = leg_reasons(permits, subjects);
    TrifectaViolation {
        task: id.to_owned(),
        detail: format!(
            "lethal trifecta complete · human gate required — untrusted content from `{}` \
             reaches egress task `{id}` while private read + untrusted ingress + external \
             egress are all permitted ({legs}), and {why} · fix: {fix} (NEP-0002 · the Rule of \
             Two as a check)",
            source.as_deref().unwrap_or("<ingress>"),
        ),
        source,
    }
}

/// WHY a gate whose answer is text, dominating the sink, does not count
/// there: only a confirm counts by position alone, and the sink's own guard
/// does not test the answer.
fn untested_answer_note(gate: &str, sink: &str) -> String {
    format!(
        "the gate `{gate}` dominates `{sink}`, but `{sink}` does not test its answer: only a \
         `mode: confirm` gate counts by its position alone, a choice or an input answers with \
         text, and unless the `when:` of `{sink}` tests `tasks.{gate}.output`, bound through \
         `with:` directly or through a `nika:jq` stage that reads it, `{sink}` runs whatever the \
         answer, the one that declines included (an input gate also counts before a `nika:` tool \
         call that sends only the typed answer)"
    )
}

/// The repair that asks nobody: every file the boundary lets this workflow
/// read is one it lets it write, so the private read is the workflow's own
/// memory, and a closed workflow's state folder is not a private read (spec
/// 10 §The state folder). `None` when a program or a declared MCP tool may
/// read something else.
fn own_state_fix(permits: &Permits, subjects: &[TrifectaSubject]) -> Option<String> {
    let fs = permits.fs.as_ref()?;
    let own = !fs.read.is_empty() && fs.read.iter().all(|read| fs.write.contains(read));
    if !own || permits.allows_exec() || subjects.iter().any(|s| s.declared_private_read) {
        return None;
    }
    let kept = join_names(
        &fs.read
            .iter()
            .map(|path| format!("`{path}`"))
            .collect::<Vec<_>>(),
    );
    Some(format!(
        "what this workflow may read ({kept}) is what it writes: keep it in its state folder \
         `./.nika/state/<its nika: name>/`, in `permits.fs.read`, in `permits.fs.write` and in \
         the calls. The state of a closed workflow is not a private read, so no gate is needed \
         (`nika explain NIKA-AUTH-013` says what closed means: no `inputs:`, no `exec:`, no \
         agent, no `mcp:`)"
    ))
}

/// WHY a text-answer gate whose answer something else can supply counts
/// before no effect: a recovered value or a list of answers is nobody's.
fn stood_in_note(gate: &str, sink: &str) -> String {
    format!(
        "the gate `{gate}` dominates `{sink}`, but an `on_error:` or a `for_each:` on `{gate}` \
         can stand in for its answer: a recovered value or a list of answers is not a person's \
         answer, so a gate that carries one counts before no effect, whatever its mode"
    )
}

/// The repair for [`stood_in_note`]: only a person answers the gate, and the
/// effect tests that answer.
fn stood_in_fix(gate: &str, sink: &str) -> String {
    format!(
        "remove `on_error:` and `for_each:` from `{gate}` so that only a person answers it, then \
         test that answer in the `when:` of `{sink}` (a confirm's yes bound as `go`: `when: \
         \"${{{{ with.go == true }}}}\"` · NIKA-SEC-014 refuses an effect a « no » reaches)"
    )
}

/// The repair for [`untested_answer_note`]: the effect tests the answer, or
/// the gate becomes a confirm whose « no » the consent lane judges.
fn untested_answer_fix(gate: &str, sink: &str) -> String {
    format!(
        "test the answer in the `when:` of `{sink}` (`with: {{ pick: \"${{{{ \
         tasks.{gate}.output }}}}\" }}` + `when: \"${{{{ with.pick == '<the answer that \
         approves it>' }}}}\"`), so `{sink}` runs only on that answer, or make `{gate}` a \
         `mode: confirm` gate whose yes `{sink}` tests (bound as `go`: `when: \"${{{{ with.go \
         == true }}}}\"` · NIKA-SEC-014 refuses an effect a « no » reaches)"
    )
}

/// Dominators over the derived DAG with a virtual root: dom(root)={root},
/// dom(entry)={root, entry}, dom(n)={n} ∪ ⋂ dom(parents). One pass in
/// topological order suffices — the DAG is acyclic BY CONSTRUCTION, so
/// every parent is settled before its child.
fn dominators(subjects: &[TrifectaSubject], topo_order: &[usize]) -> Vec<BTreeSet<usize>> {
    let mut dom: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); subjects.len()];
    for &i in topo_order {
        let Some(subject) = subjects.get(i) else {
            continue;
        };
        let mut d = if subject.parents.is_empty() {
            BTreeSet::from([ROOT])
        } else {
            let mut acc: Option<BTreeSet<usize>> = None;
            for &p in &subject.parents {
                let pd = dom[p].clone();
                acc = Some(match acc {
                    None => pd,
                    Some(a) => a.intersection(&pd).copied().collect(),
                });
            }
            acc.unwrap_or_else(|| BTreeSet::from([ROOT]))
        };
        d.insert(i);
        dom[i] = d;
    }
    dom
}

/// Name WHY an existing gate fails to dominate the sink (the dominance
/// rule spoken, not implied): the first declared gate + the first
/// parent of the sink whose paths never cross it — usually the data
/// edge (`with: ${{ tasks.X.output }}`) feeding the sink from a
/// pre-gate task. `None` when the workflow has no gate at all (the
/// generic clause reads better than a vacuous explanation).
/// When NO blocking gate exists but a `nika:prompt` with a `default:`
/// does, the reader must hear that the default is what disqualifies it:
/// the generic « no blocking gate dominates » reads as « add a gate » to
/// someone who just added one, and the headless-prompt hint had told
/// them to declare `default: false` (wave 3 · persona 07 · the tool's own
/// advice looped through SEC-009 without ever naming `default:`).
fn defaulted_gate_note(subjects: &[TrifectaSubject]) -> Option<String> {
    if subjects.iter().any(|t| t.human_gate) {
        return None;
    }
    let defaulted = subjects.iter().find(|t| t.defaulted_gate)?;
    Some(format!(
        "the only `{}` (`{}`) carries `default:` — a defaulted prompt answers itself \
         unattended and is not a blocking gate; remove `default:` and answer at launch \
         with `--answer {}=<value>`",
        crate::HUMAN_GATE_TOOL,
        defaulted.id,
        defaulted.id,
    ))
}

fn bypass_note(
    dom: &[BTreeSet<usize>],
    subjects: &[TrifectaSubject],
    sink: usize,
) -> Option<String> {
    let gate = subjects.iter().position(|t| t.human_gate)?;
    let bypass = subjects[sink]
        .parents
        .iter()
        .find(|&&p| !dom.get(p).is_some_and(|d| d.contains(&gate)))?;
    // « its parent », not « the edge from »: the source of the untrusted
    // content and the parent that bypasses the gate are two different
    // roles, and a sentence that named both as bare task ids read as a
    // finding contradicting itself (#1399).
    Some(format!(
        "the blocking gate `{}` does not dominate `{}` — its parent `{}` reaches it \
         without crossing the gate (a `with:` data edge is a path too)",
        subjects[gate].id, subjects[sink].id, subjects[*bypass].id,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `nika:prompt` with a `default:` is the one shape an author reaches
    /// after obeying the headless-prompt hint; the generic « no blocking gate
    /// dominates » told them to add the gate they had just added (wave 3 ·
    /// persona 07). The note names the default as the disqualifier.
    #[test]
    fn a_defaulted_gate_is_named_as_the_reason_it_does_not_count() {
        let defaulted = vec![
            TrifectaSubject::new("ask".to_owned(), false, false).with_defaulted_gate(true),
            TrifectaSubject::new("leak".to_owned(), true, false),
        ];
        let note = defaulted_gate_note(&defaulted).unwrap_or_default();
        assert!(!note.is_empty(), "a defaulted prompt is named");
        for lesson in ["`ask`", "carries `default:`", "--answer ask=<value>"] {
            assert!(note.contains(lesson), "the note teaches `{lesson}`: {note}");
        }
        // A real blocking gate anywhere: the bypass note owns the sentence.
        let real = vec![
            TrifectaSubject::new("ask".to_owned(), false, true),
            TrifectaSubject::new("late".to_owned(), false, false).with_defaulted_gate(true),
        ];
        assert!(defaulted_gate_note(&real).is_none());
        // No prompt at all: the generic clause.
        let bare = vec![TrifectaSubject::new("leak".to_owned(), true, false)];
        assert!(defaulted_gate_note(&bare).is_none());
    }

    /// The credit half, in isolation: a cleared trifecta must NAME the
    /// gate that cleared it, and a trifecta with a missing leg must
    /// credit nothing.
    ///
    /// Both used to return the same empty vec, which is how a card could
    /// print the same tick for "safe by construction" and "safe if this
    /// prompt is real" without being able to tell them apart.
    #[test]
    fn a_cleared_trifecta_names_the_gate_that_cleared_it() {
        // gate → ingress → egress · every path crosses the gate
        let mut subjects = vec![
            TrifectaSubject::new("ask".to_owned(), false, true),
            TrifectaSubject::new("fetch".to_owned(), false, false).with_ingress_source(true),
            TrifectaSubject::new("leak".to_owned(), true, false),
        ];
        subjects[1].parents = vec![0];
        subjects[2].parents = vec![1];
        let witnesses = vec![
            TaintWitness::new(false, None),
            TaintWitness::new(false, None),
            TaintWitness::new(true, Some("fetch".to_owned())),
        ];
        let v = trifecta_verdict(&full_boundary(), &subjects, &witnesses, &topo(&subjects));
        assert!(
            v.violations.is_empty(),
            "the gate dominates the sink: {:?}",
            v.violations
        );
        assert_eq!(
            v.mitigations,
            vec![TrifectaMitigation {
                sink: "leak".to_owned(),
                gate: "ask".to_owned(),
            }],
            "the clearance must name its gate"
        );

        // the SAME shape with a leg removed: nothing to clear, so nothing
        // to credit — a different fact, and now a different value.
        let mut p = full_boundary();
        p.net = None;
        let v = trifecta_verdict(&p, &subjects, &witnesses, &topo(&subjects));
        assert!(v.violations.is_empty() && v.mitigations.is_empty());
    }

    /// A choice gate is credited only before the egress tasks that test its
    /// answer: fetch → pick (a choice) → send (tests it) · copy (waits only).
    /// `send` is cleared by `pick`; `copy` is refused, the note naming the
    /// gate that dominates it and the guard it lacks, never « no gate ».
    #[test]
    fn a_choice_gate_is_credited_only_where_its_answer_is_tested() {
        let mut subjects = vec![
            TrifectaSubject::new("fetch".to_owned(), false, false).with_ingress_source(true),
            TrifectaSubject::new("pick".to_owned(), false, true).with_answer_tested_by(vec![2]),
            TrifectaSubject::new("send".to_owned(), true, false),
            TrifectaSubject::new("copy".to_owned(), true, false),
        ];
        subjects[1].parents = vec![0];
        subjects[2].parents = vec![1];
        subjects[3].parents = vec![1];
        let tainted = TaintWitness::new(true, Some("fetch".to_owned()));
        let witnesses = vec![
            TaintWitness::clean(),
            TaintWitness::clean(),
            tainted.clone(),
            tainted,
        ];
        let v = trifecta_verdict(&full_boundary(), &subjects, &witnesses, &topo(&subjects));
        assert_eq!(
            v.mitigations,
            vec![TrifectaMitigation {
                sink: "send".to_owned(),
                gate: "pick".to_owned(),
            }]
        );
        let refused: Vec<&str> = v.violations.iter().map(|x| x.task.as_str()).collect();
        assert_eq!(refused, ["copy"]);
        let d = &v.violations[0].detail;
        for part in [
            "the gate `pick` dominates `copy`, but `copy` does not test its answer",
            "test the answer in the `when:` of `copy`",
            "`mode: confirm`",
        ] {
            assert!(d.contains(part), "missing `{part}`: {d}");
        }
        assert!(!d.contains("dominates every path to it"), "{d}");
        assert!(
            !d.contains("place it upstream of"),
            "the placement is right, the guard is missing: {d}"
        );

        // The same gate with no tested sink clears nothing; listed for both,
        // it clears both, exactly as a confirm does.
        subjects[1].answer_tested_by = Some(Vec::new());
        let v = trifecta_verdict(&full_boundary(), &subjects, &witnesses, &topo(&subjects));
        assert!(v.mitigations.is_empty(), "{:?}", v.mitigations);
        assert_eq!(v.violations.len(), 2);
        subjects[1].answer_tested_by = Some(vec![2, 3]);
        let v = trifecta_verdict(&full_boundary(), &subjects, &witnesses, &topo(&subjects));
        assert!(v.violations.is_empty(), "{:?}", v.violations);
        assert_eq!(v.mitigations.len(), 2);
        subjects[1].answer_tested_by = None;
        let v = trifecta_verdict(&full_boundary(), &subjects, &witnesses, &topo(&subjects));
        assert!(v.violations.is_empty(), "{:?}", v.violations);
        assert_eq!(v.mitigations.len(), 2);

        // A gate whose answer a recovery or a loop can supply: the refusal
        // names that cause and its repair, not an untested guard.
        subjects[1].answer_tested_by = Some(Vec::new());
        subjects[1].answer_stood_in = true;
        let v = trifecta_verdict(&full_boundary(), &subjects, &witnesses, &topo(&subjects));
        assert_eq!(v.violations.len(), 2);
        let d = &v.violations[0].detail;
        for part in [
            "the gate `pick` dominates `send`, but an `on_error:` or a `for_each:` on `pick` can \
             stand in for its answer",
            "remove `on_error:` and `for_each:` from `pick` so that only a person answers it",
        ] {
            assert!(d.contains(part), "missing `{part}`: {d}");
        }
        assert!(!d.contains("does not test its answer"), "{d}");

        // A confirm too: credited by position alone, unless something can
        // stand in for its answer.
        subjects[1].answer_tested_by = None;
        let v = trifecta_verdict(&full_boundary(), &subjects, &witnesses, &topo(&subjects));
        assert!(v.mitigations.is_empty(), "{:?}", v.mitigations);
        assert_eq!(v.violations.len(), 2);
        assert!(
            v.violations[0]
                .detail
                .contains("on `pick` can stand in for its answer"),
            "{}",
            v.violations[0].detail
        );
        subjects[1].answer_stood_in = false;
        let v = trifecta_verdict(&full_boundary(), &subjects, &witnesses, &topo(&subjects));
        assert!(v.violations.is_empty(), "{:?}", v.violations);
        assert_eq!(v.mitigations.len(), 2);
    }

    /// The violations half, for batteries whose subject is the refusal.
    /// The credit half is exercised by its own test below, so neither
    /// reads through the other's noise.
    fn trifecta_violations(
        permits: &Permits,
        subjects: &[TrifectaSubject],
        witnesses: &[TaintWitness],
        topo_order: &[usize],
    ) -> Vec<TrifectaViolation> {
        trifecta_verdict(permits, subjects, witnesses, topo_order).violations
    }

    use crate::{ExecPermit, FsPermits, NetPermits};

    fn boundary(read: &[&str], write: &[&str], http: &[&str], tools: &[&str]) -> Permits {
        Permits {
            fs: Some(FsPermits::new(
                read.iter().map(ToString::to_string).collect(),
                write.iter().map(ToString::to_string).collect(),
            )),
            net: Some(NetPermits::new(
                http.iter().map(ToString::to_string).collect(),
            )),
            exec: None,
            tools: Some(tools.iter().map(ToString::to_string).collect()),
            env: None,
        }
    }

    fn full_boundary() -> Permits {
        boundary(
            &["./private/**"],
            &["./out/**"],
            &["api.example.com"],
            &["nika:fetch"],
        )
    }

    fn topo(subjects: &[TrifectaSubject]) -> Vec<usize> {
        // Kahn on the projected parents — the tests build tiny DAGs.
        let mut done = vec![false; subjects.len()];
        let mut order = Vec::new();
        while order.len() < subjects.len() {
            for (i, s) in subjects.iter().enumerate() {
                if !done[i] && s.parents.iter().all(|&p| done[p]) {
                    done[i] = true;
                    order.push(i);
                }
            }
        }
        order
    }

    fn ingress_subjects() -> Vec<TrifectaSubject> {
        vec![TrifectaSubject::new("fetch".to_owned(), true, false).with_ingress_source(true)]
    }

    /// A fetch → leak pair: both egress-capable, fetch the realized
    /// ingress source, leak tainted by it — the canonical v2.0 trifecta.
    fn realized_pair() -> (Vec<TrifectaSubject>, Vec<TaintWitness>) {
        let fetch =
            TrifectaSubject::new("fetch_page".to_owned(), true, false).with_ingress_source(true);
        let mut leak = TrifectaSubject::new("leak".to_owned(), true, false);
        leak.parents.push(0);
        let subjects = vec![fetch, leak];
        let witnesses = vec![
            TaintWitness::clean(),
            TaintWitness::new(true, Some("fetch_page".to_owned())),
        ];
        (subjects, witnesses)
    }

    /// An MCP-only boundary: two tools granted, no `fs`, no `net`, no
    /// `exec`. The tool grant arms ② and nothing in `permits:` can arm ①
    /// or ③ for effects that happen on the server.
    fn mcp_only_boundary() -> Permits {
        Permits {
            fs: None,
            net: None,
            exec: None,
            tools: Some(vec![
                "mcp:mail/read_inbox".to_owned(),
                "mcp:mail/send_email".to_owned(),
            ]),
            env: None,
        }
    }

    /// inbox (an MCP read, the realized ingress) → send (an MCP call the
    /// inbox content reaches).
    fn mcp_pair(read_role: bool, send_role: bool) -> (Vec<TrifectaSubject>, Vec<TaintWitness>) {
        let inbox = TrifectaSubject::new("inbox".to_owned(), true, false)
            .with_ingress_source(true)
            .with_declared_roles(read_role, false);
        let mut send = TrifectaSubject::new("send".to_owned(), true, false)
            .with_declared_roles(false, send_role);
        send.parents.push(0);
        let witnesses = vec![
            TaintWitness::clean(),
            TaintWitness::new(true, Some("inbox".to_owned())),
        ];
        (vec![inbox, send], witnesses)
    }

    /// The roles an operator declared on the pins are legs: a private-read
    /// tool arms ①, an egress tool arms ③, with no `fs` and no `net` grant.
    #[test]
    fn declared_mcp_roles_arm_the_private_read_and_egress_legs() {
        let permits = mcp_only_boundary();
        let (undeclared, _) = mcp_pair(false, false);
        assert_eq!(
            legs(&permits, &undeclared),
            (false, true, false),
            "an undeclared tool arms the ingress leg only"
        );
        let (read_only, _) = mcp_pair(true, false);
        assert_eq!(legs(&permits, &read_only), (true, true, false));
        let (send_only, _) = mcp_pair(false, true);
        assert_eq!(legs(&permits, &send_only), (false, true, true));
        let (both, _) = mcp_pair(true, true);
        assert_eq!(legs(&permits, &both), (true, true, true));
    }

    /// The MCP-only exfiltration shape (private mail in, mail out) is the
    /// trifecta once both roles are declared, and the refusal names the
    /// declarations as the legs. Undeclared, the judge claims nothing.
    #[test]
    fn an_mcp_only_flow_is_refused_once_both_roles_are_declared() {
        let permits = mcp_only_boundary();
        let (subjects, witnesses) = mcp_pair(false, false);
        assert_eq!(
            trifecta_verdict(&permits, &subjects, &witnesses, &topo(&subjects)),
            TrifectaVerdict::default(),
            "no declared role: a leg is absent, nothing is judged"
        );
        let (subjects, witnesses) = mcp_pair(true, true);
        let violations = trifecta_violations(&permits, &subjects, &witnesses, &topo(&subjects));
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert_eq!(violations[0].task, "send");
        assert_eq!(violations[0].source.as_deref(), Some("inbox"));
        for clause in [
            "private read = an MCP tool declared a private read on its pin (task `inbox`)",
            "external egress via an MCP tool declared an egress on its pin (task `send`)",
        ] {
            assert!(
                violations[0].detail.contains(clause),
                "the refusal names `{clause}`: {}",
                violations[0].detail
            );
        }
    }

    /// A blocking gate upstream of the MCP read clears the declared-role
    /// trifecta exactly as it clears the `permits:` one, and is credited.
    #[test]
    fn a_dominating_gate_clears_a_declared_role_trifecta() {
        let permits = mcp_only_boundary();
        let (mut subjects, mut witnesses) = mcp_pair(true, true);
        subjects.insert(0, TrifectaSubject::new("ask".to_owned(), false, true));
        witnesses.insert(0, TaintWitness::clean());
        subjects[1].parents = vec![0];
        subjects[2].parents = vec![1];
        let verdict = trifecta_verdict(&permits, &subjects, &witnesses, &topo(&subjects));
        assert!(verdict.violations.is_empty(), "{:?}", verdict.violations);
        assert_eq!(
            verdict.mitigations,
            vec![TrifectaMitigation {
                sink: "send".to_owned(),
                gate: "ask".to_owned(),
            }]
        );
    }

    #[test]
    fn legs_read_off_the_declared_boundary() {
        let (a, b, c) = legs(&full_boundary(), &ingress_subjects());
        assert!((a, b, c) == (true, true, true), "all three legs declared");
        // ① falls with an empty read set.
        let mut p = full_boundary();
        p.fs = Some(FsPermits::new(Vec::new(), vec!["./out/**".to_owned()]));
        assert!(
            !legs(&p, &ingress_subjects()).0,
            "① falls with an empty read set"
        );
        // ② falls with no ingress-capable grant…
        p = full_boundary();
        p.tools = Some(Vec::new());
        assert!(
            !legs(&p, &ingress_subjects()).1,
            "② falls with no tools grant"
        );
        // …and with no REALIZED source either (v2.0's conjunction).
        assert!(
            !legs(
                &full_boundary(),
                &[TrifectaSubject::new("x".to_owned(), true, false)]
            )
            .1,
            "② falls with no realized source"
        );
        // ③ falls with no net, no escaping write, no exec.
        let mut p = boundary(&["./private/**"], &["./out/**"], &[], &["nika:fetch"]);
        assert!(
            !legs(&p, &ingress_subjects()).2,
            "③ falls with no egress channel"
        );
        // …and ANY of the three variants re-arms it.
        p.exec = Some(ExecPermit::Any);
        assert!(legs(&p, &ingress_subjects()).2, "exec enabled is egress");
    }

    /// A job that fetches and remembers is told its state folder first, the
    /// gate second; one that reads anything else is told the gate alone.
    #[test]
    fn a_workflow_that_reads_only_what_it_writes_is_told_its_state_folder() {
        let said = |read: &[&str], write: &[&str]| {
            let permits = boundary(read, write, &["api.example.com"], &["nika:fetch"]);
            let subjects = ingress_subjects();
            let dom = vec![BTreeSet::new(); subjects.len()];
            refusal(&permits, &subjects, &dom, 0, None).detail
        };
        let own = said(&["./state/seen.json"], &["./state/seen.json", "./out/**"]);
        let folder = own.find("./.nika/state/<its nika: name>/");
        let gate = own.find("a blocking `invoke: nika:prompt`");
        assert!(folder.is_some() && folder < gate, "{own}");
        assert!(
            own.contains("(`./state/seen.json`) is what it writes"),
            "{own}"
        );
        assert!(own.contains("nika explain NIKA-AUTH-013"), "{own}");
        for (read, write) in [
            (&["./inbox/**"][..], &["./out/**"][..]),
            (
                &["./state/seen.json", "./inbox/**"][..],
                &["./state/seen.json"][..],
            ),
        ] {
            let other = said(read, write);
            assert!(!other.contains(".nika/state"), "{other}");
        }
    }

    #[test]
    fn first_party_local_tools_are_not_ingress() {
        // The spec's own permits-fit fixture (conformance deep/014) —
        // private read + workspace write + an exec allowlist + LOCAL
        // builtins only: two legs, never three (the v1.1 grant refinement,
        // kept verbatim in v2.0).
        let mut p = Permits::new();
        p.fs = Some(FsPermits::new(
            vec!["./data/**".to_owned()],
            vec!["./out/**".to_owned()],
        ));
        p.exec = Some(ExecPermit::Programs(vec!["git".to_owned()]));
        p.tools = Some(vec!["nika:read".to_owned(), "nika:write".to_owned()]);
        let subjects = vec![TrifectaSubject::new("log_head".to_owned(), true, false)];
        let (one, two, three) = legs(&p, &subjects);
        assert!(
            one && !two && three,
            "local builtins drop ② — the fixture stays VALID: {one} {two} {three}"
        );
        let witnesses = vec![TaintWitness::new(true, Some("x".to_owned()))];
        assert!(
            trifecta_violations(&p, &subjects, &witnesses, &[0]).is_empty(),
            "② dropped → no finding even with a tainted ungated egress task"
        );
    }

    #[test]
    fn ingress_grants_are_fetch_globs_and_mcp() {
        // `nika:*` covers fetch → ② holds.
        let p = boundary(&["./private/**"], &["./out/**"], &[], &["nika:*"]);
        assert!(
            legs(&p, &ingress_subjects()).1,
            "a nika:* grant covers nika:fetch"
        );
        // Any mcp:* server is untrusted content by construction.
        let p = boundary(&["./private/**"], &["./out/**"], &[], &["mcp:browser/*"]);
        assert!(legs(&p, &ingress_subjects()).1, "an mcp grant is ingress");
        // A star before the colon reaches the `mcp:` servers too (02's reading).
        for grant in ["*:*/*", "m*:*/*", "*:files/read", "mc*:x/*", "**", "*"] {
            let p = boundary(&["./private/**"], &["./out/**"], &[], &[grant]);
            assert!(legs(&p, &ingress_subjects()).1, "{grant} reaches mcp");
        }
        for grant in [
            "nika:read",
            "nika:connectome/*",
            "n*:read",
            "nika:connectome/**",
        ] {
            assert!(!crate::tool_grant_admits_ingress(grant), "{grant}");
        }
        for (entry, reaches) in [
            ("mcp:files/*", true),
            ("*:*/*", true),
            ("m*:x/*", true),
            ("**/*", true),
            ("**", true),
            ("*", true),
            ("mcp:", true),
            ("mcp*", false),
            ("nika:*", false),
            ("nika:**", false),
            ("!mcp:files/*", false),
            ("n*:read", false),
        ] {
            assert_eq!(crate::tool_grant_may_reach_mcp(entry), reaches, "{entry}");
        }
        // A negation-only list ADMITS nothing → ② falls.
        let p = boundary(
            &["./private/**"],
            &["./out/**"],
            &[],
            &["!mcp:x", "!nika:fetch"],
        );
        assert!(!legs(&p, &ingress_subjects()).1, "negations admit nothing");
        // A first-party grant outside fetch/mcp is not ingress.
        let p = boundary(
            &["./private/**"],
            &["./out/**"],
            &[],
            &["nika:connectome/*"],
        );
        assert!(
            !legs(&p, &ingress_subjects()).1,
            "connectome is first-party memory, not ingress"
        );
    }

    #[test]
    fn write_glob_escape_variants() {
        assert!(write_glob_escapes("/etc/passwd"), "absolute escapes");
        assert!(write_glob_escapes("~/loot.txt"), "home escapes");
        assert!(write_glob_escapes("$HOME/loot.txt"), "$HOME escapes");
        assert!(
            write_glob_escapes("${HOME}/loot.txt"),
            "dollar-brace HOME escapes"
        );
        assert!(write_glob_escapes("../outside.txt"), "climb escapes");
        assert!(write_glob_escapes("./out/../../etc/x"), "normalized climb");
        assert!(!write_glob_escapes("./out/**"), "workspace write stays");
        assert!(!write_glob_escapes("out/report.txt"), "bare relative stays");
    }

    #[test]
    fn trifecta_complete_refuses_every_tainted_ungated_egress() {
        let (subjects, witnesses) = realized_pair();
        let v = trifecta_violations(&full_boundary(), &subjects, &witnesses, &topo(&subjects));
        assert_eq!(v.len(), 1, "one finding per tainted ungated egress: {v:?}");
        assert_eq!(v[0].task, "leak");
        assert_eq!(v[0].source.as_deref(), Some("fetch_page"));
        assert!(
            v[0].detail
                .starts_with("lethal trifecta complete · human gate required"),
            "NEP-0002 message verbatim first: {}",
            v[0].detail
        );
        assert!(
            v[0].detail
                .contains("`fetch_page` reaches egress task `leak`"),
            "the flow witness is named: {}",
            v[0].detail
        );
    }

    #[test]
    fn an_untainted_egress_is_clean_even_ungated() {
        // v2.0 precision: egress capability WITHOUT a realized flow is not
        // a trifecta (the deploy-exec on a parallel branch, far from the
        // fetch — clean; v1.1 fired here).
        let (subjects, _) = realized_pair();
        let witnesses = vec![TaintWitness::clean(), TaintWitness::clean()];
        assert!(
            trifecta_violations(&full_boundary(), &subjects, &witnesses, &topo(&subjects))
                .is_empty(),
            "no realized flow → no finding"
        );
    }

    /// Two empty verdicts, two facts: the legs hold and nothing reaches an
    /// egress effect, or a leg is missing. `armed` tells them apart, and a
    /// refusal is always armed.
    #[test]
    fn the_verdict_says_whether_the_legs_were_armed() {
        let (subjects, tainted) = realized_pair();
        let clean = vec![TaintWitness::clean(), TaintWitness::clean()];
        let order = topo(&subjects);
        let no_flow = trifecta_verdict(&full_boundary(), &subjects, &clean, &order);
        assert!(no_flow.violations.is_empty() && no_flow.mitigations.is_empty());
        assert!(no_flow.armed, "the three legs hold without a realized flow");

        let refused = trifecta_verdict(&full_boundary(), &subjects, &tainted, &order);
        assert_eq!(refused.violations.len(), 1);
        assert!(refused.armed);

        // Each leg dropped in turn: ① no private read · ② no ingress grant ·
        // ② no realized source · ③ no external egress.
        let no_read = boundary(&[], &["./out/**"], &["api.example.com"], &["nika:fetch"]);
        let no_grant = boundary(&["./private/**"], &["./out/**"], &["api.example.com"], &[]);
        let no_egress = boundary(&["./private/**"], &["./out/**"], &[], &["nika:fetch"]);
        for permits in [no_read, no_grant, no_egress] {
            let v = trifecta_verdict(&permits, &subjects, &tainted, &order);
            assert!(!v.armed, "a missing leg is not armed: {permits:?}");
        }
        let unrealized = vec![
            TrifectaSubject::new("fetch_page".to_owned(), true, false),
            TrifectaSubject::new("leak".to_owned(), true, false),
        ];
        let v = trifecta_verdict(&full_boundary(), &unrealized, &clean, &[0, 1]);
        assert!(!v.armed, "a granted ingress nothing realizes arms nothing");
        assert!(!TrifectaVerdict::default().armed);
    }

    #[test]
    fn two_of_three_legs_is_clean() {
        let (subjects, witnesses) = realized_pair();
        // Drop ①.
        let p = boundary(&[], &["./out/**"], &["api.example.com"], &["nika:fetch"]);
        assert!(trifecta_violations(&p, &subjects, &witnesses, &topo(&subjects)).is_empty());
        // Drop ② (no fetch grant).
        let p = boundary(&["./private/**"], &["./out/**"], &["api.example.com"], &[]);
        assert!(trifecta_violations(&p, &subjects, &witnesses, &topo(&subjects)).is_empty());
        // Drop ③ (no net · workspace-confined writes · no exec).
        let p = boundary(&["./private/**"], &["./out/**"], &[], &["nika:fetch"]);
        assert!(trifecta_violations(&p, &subjects, &witnesses, &topo(&subjects)).is_empty());
    }

    #[test]
    fn a_dominating_gate_disarms_the_trifecta() {
        // ask (gate) → fetch_page → leak : every path to egress crosses ask.
        let mut fetch =
            TrifectaSubject::new("fetch_page".to_owned(), true, false).with_ingress_source(true);
        fetch.parents.push(0);
        let mut leak = TrifectaSubject::new("leak".to_owned(), true, false);
        leak.parents.push(1);
        let subjects = vec![
            TrifectaSubject::new("ask".to_owned(), false, true),
            fetch,
            leak,
        ];
        let witnesses = vec![
            TaintWitness::clean(),
            TaintWitness::clean(),
            TaintWitness::new(true, Some("fetch_page".to_owned())),
        ];
        let v = trifecta_violations(&full_boundary(), &subjects, &witnesses, &topo(&subjects));
        assert!(v.is_empty(), "the gate dominates every egress path: {v:?}");
    }

    #[test]
    fn a_bypassable_gate_is_no_gate() {
        // Diamond: ask gates the LEFT branch; leak runs on the RIGHT branch
        // with no gate ancestor — ancestry without dominance mitigates nothing.
        let mut left = TrifectaSubject::new("left_egress".to_owned(), true, false);
        left.parents.push(0);
        let subjects = vec![
            TrifectaSubject::new("ask".to_owned(), false, true),
            left,
            TrifectaSubject::new("leak".to_owned(), true, false).with_ingress_source(true),
        ];
        let witnesses = vec![
            TaintWitness::clean(),
            TaintWitness::clean(),
            TaintWitness::new(true, Some("fetch_page".to_owned())),
        ];
        let v = trifecta_violations(&full_boundary(), &subjects, &witnesses, &topo(&subjects));
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].task, "leak");
        assert!(
            v[0].detail
                .contains("no blocking `invoke: nika:prompt` dominates")
        );
    }

    #[test]
    fn no_egress_task_means_no_surface() {
        // Wide-open boundary, but every task is pure compute: the trifecta
        // has no egress task to fire on (vacuously gated — even tainted).
        let subjects = vec![TrifectaSubject::new("think".to_owned(), false, false)];
        let witnesses = vec![TaintWitness::new(true, Some("x".to_owned()))];
        assert!(
            trifecta_violations(&full_boundary(), &subjects, &witnesses, &[0]).is_empty(),
            "no egress-capable task · no finding"
        );
    }

    #[test]
    fn the_refusal_names_the_legs_the_bypass_and_the_placement() {
        let mut subjects = vec![
            TrifectaSubject::new("read_notes".to_owned(), false, false),
            TrifectaSubject::new("ask".to_owned(), false, true),
            TrifectaSubject::new("fetch_page".to_owned(), false, false).with_ingress_source(true),
            TrifectaSubject::new("leak".to_owned(), true, false),
        ];
        subjects[1].parents = vec![0];
        subjects[3].parents = vec![1, 2];
        let witnesses = vec![
            TaintWitness::clean(),
            TaintWitness::clean(),
            TaintWitness::clean(),
            TaintWitness::new(true, Some("fetch_page".to_owned())),
        ];
        let v = trifecta_violations(&full_boundary(), &subjects, &witnesses, &topo(&subjects));
        assert_eq!(v.len(), 1, "one ungated tainted egress: {v:?}");
        let detail = &v[0].detail;

        assert!(
            detail.contains(
                "untrusted ingress = `fetch_page` via `permits.tools` admitting a fetch / \
                 MCP / browsing tool (its result is untrusted content)"
            ),
            "{detail}"
        );
        assert!(
            detail.contains("external egress via `permits.net.http`"),
            "{detail}"
        );
        assert!(
            detail.contains(
                "the blocking gate `ask` does not dominate `leak` — its parent `fetch_page` \
                 reaches it without crossing the gate"
            ),
            "{detail}"
        );
        assert!(
            detail.contains("place it upstream of `read_notes` and `fetch_page`"),
            "{detail}"
        );
    }
}
