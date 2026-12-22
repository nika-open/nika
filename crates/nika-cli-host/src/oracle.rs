// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The ONE static audit every machine door projects (ADR-124): the CLI
//! `check` verb, the MCP `nika_check` tool and the session read the same
//! judgment — parse · the ladder (composed when a reader is given,
//! child-blind when it is not, and the verdict SAYS which) · the MODELS
//! rung (resolution · thinking · capacity · the templated-default law) ·
//! the frozen access plan (ADR-122) · the four layered verdicts (ADR-123)
//! · the risk grade — and [`audit_json`] renders the ONE verdict object.
//! Formatting may differ per door; the semantic verdict may not (the
//! one-door pack's oracle law): a divergence is a failing test
//! (`oracle_parity_e2e.rs`), never a gauntlet finding.
//!
//! A lane a door runs under (`--native-strict` · `--profile
//! operational`) refuses ON that same object: its refusal is a typed
//! [`LaneFinding`] row on `findings[]`, and `clean` is computed from the
//! facts the exit code reads — never a second key a consumer has to know
//! to consult (measured on 0.118.7: `clean: true` beside exit 2).

use std::path::Path;

use nika_check::{CheckReport, RiskGrade};
use nika_display::check_render::{ModelFinding, ModelsAudit, VerdictLayers};
use nika_providers::ExecutionAccessPlan;
use nika_providers::probe::ProviderProbe;
use nika_schema::raw::RawWorkflow;
use nika_schema::{ParseMode, ProjectFileRead, ResolvedSkills};
use serde_json::{Map, Value};

use crate::models_rung::{
    capacity_findings, dials_a_model, pricing_section, thinking_findings, verdict_layers_noted,
};

/// The filesystem edge an audit may be given — composition
/// (`invoke: { workflow: … }`) resolves through it. A door without one
/// (the oracle: source only) audits child-blind, and says so.
pub type Reader<'a> = &'a mut dyn FnMut(&str) -> Result<String, String>;

/// How the audit is asked to judge — the two knobs `check` and `run`
/// share: the seat override applied BEFORE judging (`--model`) and the
/// pin the plan is resolved under (`--access`, the one `run` takes).
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct AuditOptions<'a> {
    /// `--model <provider/name>` — swapped into the envelope default
    /// before the ladder runs; per-task `model:` keeps winning.
    pub model_override: Option<&'a str>,
    /// `--access <pin>` — the frozen plan is resolved under it.
    pub access_pin: Option<&'a str>,
    /// The project root the door's reader resolves a project path against: where the MCP state
    /// files, the operator's approval record of the project and the folders a glob names are
    /// read. `None`: no approval hint ([`approval_hints`]), and every `glob-readme` row stays
    /// ([`settle_readme_hints`]).
    pub project_root: Option<&'a std::path::Path>,
}

impl<'a> AuditOptions<'a> {
    /// The two knobs, both optional.
    #[must_use]
    pub fn new(model_override: Option<&'a str>, access_pin: Option<&'a str>) -> Self {
        Self {
            model_override,
            access_pin,
            project_root: None,
        }
    }

    /// [`Self`] with the project root the door's reader resolves a project path against.
    #[must_use]
    pub fn with_project_root(mut self, root: &'a std::path::Path) -> Self {
        self.project_root = Some(root);
        self
    }
}

/// The lanes a door folds ON TOP of `clean` — additive keys, never a
/// different audit: `--native-strict` (native-first hints refuse) and
/// `--profile operational` (grade ≥ High or access not ready refuses).
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct Lanes {
    /// Native-first hints turn the verdict red.
    pub native_strict: bool,
    /// The operational profile: grade ≥ High · ACCESS READY false refuse.
    pub operational: bool,
}

impl Lanes {
    /// Both lanes, explicit.
    #[must_use]
    pub fn new(native_strict: bool, operational: bool) -> Self {
        Self {
            native_strict,
            operational,
        }
    }
}

/// The lane that refused — the typed discriminator a consumer routes
/// on: `findings[].kind` carries [`Lane::kind`], `findings[].gate`
/// carries [`Lane::gate`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Lane {
    /// `--native-strict`: a surviving native-first hint refuses.
    NativeStrict,
    /// `--profile operational`, the grade gate: High or worse refuses.
    OperationalRisk,
    /// `--profile operational`, the access gate: ACCESS READY false refuses.
    OperationalAccess,
}

impl Lane {
    /// The `findings[].kind` slug — the unified-finding convention
    /// (`snake_case` · a closed set that only grows).
    #[must_use]
    pub const fn kind(self) -> &'static str {
        match self {
            Self::NativeStrict => "native_strict",
            Self::OperationalRisk | Self::OperationalAccess => "operational",
        }
    }

    /// The `findings[].gate` keyword — the ladder rung the human render
    /// files the refusal under: the two footers' own word
    /// (`✖ native-strict ·` · `✖ operational ·`) upper-cased, and the
    /// ACCESS rung for the access row (the rung above the footer already
    /// printed that refusal).
    #[must_use]
    pub const fn gate(self) -> &'static str {
        match self {
            Self::NativeStrict => "NATIVE-STRICT",
            Self::OperationalRisk => "OPERATIONAL",
            Self::OperationalAccess => "ACCESS",
        }
    }
}

/// The one remedy the native-strict gate accepts. The human footer and
/// the machine row print THIS string — a second wording once offered the
/// exec ledger as an escape it is not.
pub const NATIVE_STRICT_FIX: &str = "replace each `exec:` with the builtin its hint names \
     (the exec ledger documents intent for a reviewer; it does not clear this gate)";

/// The remedy the operational grade gate names at High, where the
/// audited line's handle is empty and the lanes above carry the cause
/// (a glob grant · an unconsumed human gate · an unpinned secret
/// egress); the grade says WHY.
pub const OPERATIONAL_GRADE_FIX: &str = "cap the spend or narrow the grant: glob authority, \
     an unconsumed human gate or an unpinned secret egress block readiness";

/// One refusal a lane folds ON TOP of the report — the typed fact the
/// `--json` `findings[]` row and the human footer both project, so the
/// two cannot disagree. The verdict object's `clean` is false exactly
/// when the report is dirty or one of these exists: the predicate the
/// exit code reads.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct LaneFinding {
    /// The lane that refused.
    pub lane: Lane,
    /// The resolvable identity (`native-first/00N` · `nika explain`
    /// teaches it) when the lane promotes a coded hint. The operational
    /// gate carries none: a conjured code would not resolve.
    pub code: Option<String>,
    /// The task it concerns, when it names one.
    pub task: Option<String>,
    /// What was refused, in the hint's or the gate's own words.
    pub detail: String,
    /// The repair, when the gate knows one.
    pub fix: Option<String>,
}

impl LaneFinding {
    /// The unified `message` shape every report finding uses: the
    /// detail, then ` — fix: …` when a repair exists.
    #[must_use]
    pub fn message(&self) -> String {
        match &self.fix {
            Some(fix) => format!("{} — fix: {fix}", self.detail),
            None => self.detail.clone(),
        }
    }

    /// The `findings[]` row: the keys a report finding carries (`kind` ·
    /// `gate` · `severity` · `code` · `task` · `message`) plus `fix`
    /// when one exists — the typed repair beside the prose.
    fn row(&self) -> Value {
        let mut row = serde_json::json!({
            "kind": self.lane.kind(),
            "gate": self.lane.gate(),
            "severity": "error",
            "message": self.message(),
        });
        if let Some(code) = &self.code {
            row["code"] = Value::String(code.clone());
        }
        if let Some(task) = &self.task {
            row["task"] = Value::String(task.clone());
        }
        if let Some(fix) = &self.fix {
            row["fix"] = Value::String(fix.clone());
        }
        row
    }

    /// A native-first hint the strict lane promotes: its code and task,
    /// its advice as the detail (the `code · ` prefix the advice repeats
    /// is dropped — `code` carries it), the one remedy that clears the
    /// gate.
    fn native_first(hint: &nika_check::Hint) -> Self {
        let detail = hint
            .code
            .and_then(|code| hint.advice.strip_prefix(format!("{code} · ").as_str()))
            .unwrap_or(hint.advice.as_str())
            .to_owned();
        Self {
            lane: Lane::NativeStrict,
            code: hint.code.map(str::to_owned),
            task: Some(hint.task.clone()),
            detail,
            fix: Some(NATIVE_STRICT_FIX.to_owned()),
        }
    }

    /// An operational gate row — no code, no task: the gate judges the
    /// whole file.
    fn operational(lane: Lane, detail: String, fix: Option<&str>) -> Self {
        Self {
            lane,
            code: None,
            task: None,
            detail,
            fix: fix.map(str::to_owned),
        }
    }
}

/// What the audit judged WITH the filesystem and what it could not — the
/// verdict carries this, so a child-blind lane never reads as a clean
/// composition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Judged {
    /// `invoke: { workflow: … }` children were read and judged.
    pub composition: bool,
    /// `skills:` files were read and judged.
    pub skills: bool,
    /// `{ file }` prompts, systems and schemas were read and judged (spec 02 §Project files).
    pub project_files: bool,
}

impl Judged {
    /// The CLI's posture: everything the operator named is read.
    pub const FULL: Self = Self {
        composition: true,
        skills: true,
        project_files: true,
    };

    /// The two halves, explicit.
    #[must_use]
    pub fn new(composition: bool, skills: bool) -> Self {
        Self {
            composition,
            skills,
            project_files: false,
        }
    }

    /// Whether the project files were read and judged.
    #[must_use]
    pub fn with_project_files(mut self, read: bool) -> Self {
        self.project_files = read;
        self
    }
}

/// The typed verdict — computed ONCE from a judged workflow, projected
/// by every door. The `clean` FIELD is VALID + CAPACITY FIT, what
/// [`judge`] folds with no lane in hand (ADR-123); the verdict OBJECT's
/// `clean` key is [`Verdict::strict_clean`] — the lanes fold into it as
/// typed [`LaneFinding`] rows, the same rows the exit code reads.
#[non_exhaustive]
pub struct Verdict {
    /// The MODELS rung: resolver refusals + the thinking and capacity
    /// findings (the fold `clean` reads) + the catalog warnings.
    pub models: ModelsAudit,
    /// The thinking + capacity subset — the CAPACITY FIT layer.
    pub capacity: Vec<ModelFinding>,
    /// The frozen access plan this machine resolves (ADR-122).
    pub plan: ExecutionAccessPlan,
    /// VALID · ACCESS READY · CAPACITY FIT · RUN READY (ADR-123).
    pub layers: VerdictLayers,
    /// The risk grade — advisory by default, a gate under operational.
    pub grade: RiskGrade,
    /// VALID + CAPACITY FIT.
    pub clean: bool,
    /// Declared-vs-used drift (NIKA-DRIFT-001) — advisory rows.
    pub drift: Vec<String>,
    /// What the permits boundary covers, and does not, on each `agent:` task the plan seats
    /// on a harness (NIK-266) — advisory `harness` hints beside the report's own. A door that
    /// reads the project adds the `agent-profile` hint ([`agent_profile_hint`], #2031) and the
    /// `codex-project` hint ([`codex_project_hint`], #2125) here.
    pub harness: Vec<nika_check::Hint>,
    /// What was judged with the filesystem.
    pub judged: Judged,
    /// The child workflows the file names (`invoke: { workflow: … }`) — a
    /// child-blind lane must SAY it did not read them (W3-F2).
    pub children: Vec<String>,
    /// The `infer:`/`agent:` tasks a seat serves: their `cost` hints (declare `max_tokens` /
    /// `max_tokens_total`) are withheld — the field cannot ride an ACP session (D2).
    pub seated: std::collections::BTreeSet<String>,
    /// The `one-obvious-way/008` rows for the report a person reads: a value the shell parses
    /// with its line. The machine `hints[]` carries the same rule beside its family.
    shell_values: Vec<nika_check::Hint>,
    /// The steps that clear a blocker or a warning, in the shape an agent acts on: the sign-in
    /// of each seat the plan, or a child's, was refused on because it is signed out (#2424).
    pub actions: Vec<Action>,
}

impl Verdict {
    /// Fold what the seats of the file's children say (#2424): a child the run reaches on its
    /// success path whose access is not ready turns ACCESS READY and RUN READY red with its
    /// blocker; one reached only after a failure is a warning. Their sign-ins join the actions.
    pub fn fold_children(&mut self, children: ChildAccess) {
        if !children.blockers.is_empty() {
            self.layers.access_ready = Some(false);
            let lines = (children.blockers.iter()).map(|blocker| {
                blocker
                    .strip_prefix("access: ")
                    .unwrap_or(blocker)
                    .to_owned()
            });
            self.layers.access_lines.extend(lines);
        }
        self.layers.blockers.extend(children.blockers);
        self.layers.warnings.extend(children.warnings);
        for action in children.actions {
            if !self.actions.contains(&action) {
                self.actions.push(action);
            }
        }
    }

    /// `report` with this verdict's `harness` hints appended and its values in a shell line, for a door that renders the report's hint block: borrowed unchanged when
    /// there is none.
    #[must_use]
    pub fn report_with_hints<'a>(
        &self,
        report: &'a CheckReport,
    ) -> std::borrow::Cow<'a, CheckReport> {
        let withheld = |hint: &nika_check::Hint| self.withholds(hint.kind, &hint.task);
        if self.harness.is_empty()
            && self.shell_values.is_empty()
            && !report.hints.iter().any(withheld)
        {
            return std::borrow::Cow::Borrowed(report);
        }
        let mut shown = report.clone();
        shown.hints.retain(|hint| !withheld(hint));
        shown.hints.extend(self.harness.iter().cloned());
        shown.hints.extend(self.shell_values.iter().cloned());
        std::borrow::Cow::Owned(shown)
    }

    /// Whether a hint of `kind` on `task` is withheld: a `cost` hint asks for `max_tokens` /
    /// `max_tokens_total`, which a seated task cannot carry (the run would refuse it or price
    /// the subscription as an API).
    fn withholds(&self, kind: &str, task: &str) -> bool {
        kind == "cost" && self.seated.contains(task)
    }

    /// [`Self::withholds`] over a machine `hints[]` row.
    fn withholds_row(&self, hint: &Value) -> bool {
        self.withholds(
            hint["kind"].as_str().unwrap_or_default(),
            hint["task"].as_str().unwrap_or_default(),
        )
    }

    /// The operational gate: grade below High AND access ready (when a
    /// static model exists). Always true off the operational lane — and
    /// false exactly when [`Self::lane_findings`] carries an operational
    /// row.
    #[must_use]
    pub fn profile_clean(&self, operational: bool) -> bool {
        let (grade_red, access_red) = self.operational_red();
        !operational || !(grade_red || access_red)
    }

    /// The lane-folded verdict — what the exit code and the verdict
    /// object's `clean` both read: `clean` AND no lane refusal.
    #[must_use]
    pub fn strict_clean(&self, report: &CheckReport, lanes: Lanes) -> bool {
        self.clean && self.lane_findings(report, lanes).is_empty()
    }

    /// The lane refusals on top of the report, in lane order: one row
    /// per surviving native-first hint under `--native-strict`; under
    /// `--profile operational` the grade row when it is High or worse
    /// and the access row when ACCESS READY is false — each only when
    /// its own gate failed (the footer once told a low-grade file to cap
    /// its spend because a refused pin had failed the OTHER gate).
    #[must_use]
    pub fn lane_findings(&self, report: &CheckReport, lanes: Lanes) -> Vec<LaneFinding> {
        let mut out = Vec::new();
        if lanes.native_strict {
            out.extend(
                report
                    .hints
                    .iter()
                    .filter(|h| h.kind == "native-first")
                    .map(LaneFinding::native_first),
            );
        }
        if lanes.operational {
            out.extend(self.operational_findings(report));
        }
        out
    }

    /// The operational gate's two predicates — the grade (High or worse)
    /// and the access blocker — the ONE place [`Self::profile_clean`]
    /// and the typed rows both read.
    fn operational_red(&self) -> (bool, bool) {
        (
            self.grade >= RiskGrade::High,
            self.layers.access_ready == Some(false),
        )
    }

    /// The operational gate's rows. The grade row carries the audited
    /// line's own cause clause ([`nika_display::check_render::risk_handle`])
    /// when the grade is Unbounded — the handle names WHICH grant or
    /// spend and the door that narrows it, so the row carries no fix of
    /// its own; at High the handle is empty, the lanes above carry the
    /// cause, and the fix is [`OPERATIONAL_GRADE_FIX`]. The access row
    /// carries the blocker.
    fn operational_findings(&self, report: &CheckReport) -> Vec<LaneFinding> {
        let (grade_red, access_red) = self.operational_red();
        let mut out = Vec::new();
        if grade_red {
            let grade = self.grade.as_str();
            let handle = nika_display::check_render::risk_handle(report, self.grade);
            out.push(if handle.is_empty() {
                LaneFinding::operational(
                    Lane::OperationalRisk,
                    format!("risk {grade}"),
                    Some(OPERATIONAL_GRADE_FIX),
                )
            } else {
                LaneFinding::operational(
                    Lane::OperationalRisk,
                    format!("risk {grade}{handle}"),
                    None,
                )
            });
        }
        if access_red {
            let blocker = self
                .layers
                .blockers
                .iter()
                .find(|b| b.starts_with("access:"))
                .or_else(|| self.layers.blockers.first())
                .map_or("", String::as_str);
            out.push(LaneFinding::operational(
                Lane::OperationalAccess,
                format!("access not ready — {blocker}"),
                None,
            ));
        }
        out
    }
}

/// How many `native-first` hints survive — the count `--native-strict`
/// folds into the verdict, and the only hint family that ever does.
#[must_use]
pub fn native_hints(report: &CheckReport) -> usize {
    report
        .hints
        .iter()
        .filter(|h| h.kind == "native-first")
        .count()
}

/// Whether the plan is judged over this machine's access rows: a task dials a model (the only
/// task a selection serves) or the operator pins a route. The run door probes on the same facts
/// (`lazy_plan`): a declared route judged over no rows reads as a binary built without agentic
/// CLI adapters (measured on 0.123.2). A `run.access` no task uses selects nothing: only its
/// shape is judged, and neither door reads this machine's rows for it.
fn needs_access_rows(wf: &RawWorkflow, access_pin: Option<&str>) -> bool {
    dials_a_model(wf) || access_pin.is_some()
}

/// The MODELS rung exactly as [`judge`] reads it: over this machine's access rows and the plan
/// frozen under `access_pin`. A door that refuses on the rung before it renders a report (the
/// run's clean gate) asks here, so it never refuses on a model the report it prints shows
/// resolving (a seat's own model, `opencode/big-pickle`, judged without its seat, #2371).
#[must_use]
pub fn models_audit(
    wf: &RawWorkflow,
    report: &CheckReport,
    access_pin: Option<&str>,
) -> ModelsAudit {
    judged_models(wf, report, access_pin).1
}

/// [`models_audit`] for a run that resumes a journal, before that journal is read: the names
/// alone. A finished task asks no model, so a model its provider retired since refuses only a
/// task still to run, which the run judges next ([`nika_runtime::models_refusal`]).
#[must_use]
pub fn resumed_models_audit(
    wf: &RawWorkflow,
    report: &CheckReport,
    access_pin: Option<&str>,
) -> ModelsAudit {
    let (plan, probes) = access_plan(wf, report, access_pin);
    crate::models_rung::unresolvable_names_for_plan(report, wf, &probes, Some(&plan))
}

/// The plan frozen under `access_pin`, and the access rows it was resolved over.
fn access_plan(
    wf: &RawWorkflow,
    report: &CheckReport,
    access_pin: Option<&str>,
) -> (ExecutionAccessPlan, Vec<ProviderProbe>) {
    let probes = if needs_access_rows(wf, access_pin) {
        nika_service_execution::access::access_probes_env()
    } else {
        Vec::new()
    };
    let plan = crate::access::resolve_plan_over(wf, report, None, access_pin, &probes);
    (plan, probes)
}

fn judged_models(
    wf: &RawWorkflow,
    report: &CheckReport,
    access_pin: Option<&str>,
) -> (ExecutionAccessPlan, ModelsAudit, Vec<ProviderProbe>) {
    let (plan, probes) = access_plan(wf, report, access_pin);
    let models = crate::models_rung::unresolvable_models_for_plan(report, wf, &probes, Some(&plan));
    (plan, models, probes)
}

/// Judge an already-checked workflow — the fold every door shares: the
/// MODELS rung, the frozen plan under `access_pin`, the layered verdicts,
/// the grade, the drift rows.
#[must_use]
pub fn judge(
    wf: &RawWorkflow,
    report: &CheckReport,
    skills: &ResolvedSkills,
    judged: Judged,
    access_pin: Option<&str>,
) -> Verdict {
    let (plan, mut models, probes) = judged_models(wf, report, access_pin);
    let actions = child_access::signed_out(&plan, &probes);
    let valid = report.is_clean() && models.findings.is_empty() && skills.findings.is_empty();
    let mut capacity = thinking_findings(wf);
    capacity.extend(capacity_findings(wf));
    models.findings.extend(capacity.iter().cloned());
    // The effective workflow already carries any audit_source override.
    // An unrelated static lane does not supply a missing task model.
    // The model-less task the run would refuse: the first one its own route seats nothing for.
    let modelless = nika_runtime::first_unseated_modelless_task(wf, &plan)
        .or_else(|| nika_service_execution::access::first_modelless_task(wf));
    // The ACCESS question's premise: a file with no `infer:`/`agent:`
    // task is not waiting on a seat, it will never ask for one.
    let ask = crate::seat_advice::SeatAsk::new(wf, report, None);
    let notes = crate::own_seat::notes(&ask, &plan, &probes);
    let mut layers = verdict_layers_noted(&plan, valid, &capacity, modelless, &notes)
        .with_access_moot(!dials_a_model(wf))
        .with_network_tasks(network::tasks(report));
    if let Some(line) = network::mock_scope_line(&plan, &layers.network_tasks) {
        layers.access_lines.push(line);
    }
    if let Some(blocker) = crate::run_cost::readiness(wf, &plan) {
        layers.blockers.push(blocker);
    }
    if let Some(blocker) = project_files_blocker(wf, judged) {
        layers.blockers.push(blocker);
    }
    layers.blockers.extend(child_project_files_blockers(report));
    layers.blockers.extend(refused_calls::blockers(wf, report));
    // What a seat cannot honour blocks RUN READY here, as it refuses the run (D2).
    let seats = seat_fields::judge(wf, report, &plan);
    layers.blockers.extend(seats.blockers);
    (layers.blockers).extend(seat_fields::native_refused(wf, report, &plan));
    let grade = nika_check::risk_grade(report);
    // A harness seat's permission bridge judges its asks against permits.exec and
    // permits.fs: on a run that seats one, those grants are never drift (NIK-266).
    // The check door's effective run: no `--model`, the declared defaults.
    let no_bindings = std::collections::BTreeMap::new();
    let effective = (None, &no_bindings);
    let seated = nika_runtime::harness_agents(wf, effective, &plan);
    // A seat reads files on its own: a file credential beside it is refused (ADR-157 · A4).
    if let Some(detail) = nika_runtime::seated_file_credential(wf, report, effective, &plan) {
        layers.blockers.push(format!("NIKA-AUTH-012 · {detail}"));
    }
    let bridged = nika_dap::drift::declares_harness_access(wf) || !seated.is_empty();
    // A grant a child call holds is never dead (NIK-273): the composed report lists them.
    // A check with a reader read the MCP registry and its reaches; plain check read none.
    let reaches = judged
        .composition
        .then_some(report.connections.mcp_reaches.as_slice());
    let drift = nika_dap::drift::scan_beside_disk(
        wf,
        bridged,
        &report.composed_calls,
        reaches,
        &report.file_grants_in_use,
    );
    let harness = harness_hints(wf, &seated);
    let children = child_references(wf);
    Verdict {
        clean: valid && capacity.is_empty(),
        models,
        capacity,
        plan,
        layers,
        grade,
        drift,
        harness,
        judged,
        children,
        seated: seats.seated,
        shell_values: shell_values(wf),
        actions,
    }
}

/// The rule a person must read whatever the door: a value interpolated in a `shell:` line is
/// parsed by the shell. The identity it prints is the rule's own.
const SHELL_VALUE_RULE: &str = "one-obvious-way/008";

/// One hint per task the rule fires on, naming the task (the text block folds equal hints).
fn shell_values(wf: &RawWorkflow) -> Vec<nika_check::Hint> {
    (nika_lints::one_obvious_way(wf).into_iter())
        .filter(|lint| lint.rule == SHELL_VALUE_RULE)
        .map(|lint| {
            let advice = format!(
                "task `{}` · {} — {}",
                lint.task_id, lint.message, lint.suggestion
            );
            let mut hint = nika_check::Hint::harness(&lint.task_id, advice);
            hint.kind = SHELL_VALUE_RULE;
            hint
        })
        .collect()
}

/// One `harness` hint per seated `agent:` task: the measured boundary of its seat (the mode
/// Nika holds, what the harness still does unasked), or the unmeasured line.
fn harness_hints(wf: &RawWorkflow, seated: &[(String, String)]) -> Vec<nika_check::Hint> {
    let writes = (wf.permits.as_ref())
        .and_then(|permits| permits.value.fs.as_ref())
        .is_some_and(|fs| !fs.write.is_empty());
    (seated.iter())
        .map(|(task, seat)| {
            let advice = nika_types::access::HarnessBoundary::seat_check_advice(seat, writes)
                .unwrap_or_else(|| nika_types::access::unmeasured_check_advice(seat));
            nika_check::Hint::harness(task, advice)
        })
        .collect()
}

/// A workflow naming project files is not run-ready yet (spec 02 §Project files): a run does
/// not carry them, and a door that did not read them says so.
fn project_files_blocker(wf: &RawWorkflow, judged: Judged) -> Option<String> {
    if nika_schema::project_file_refs(wf).is_empty() {
        return None;
    }
    Some(if judged.project_files {
        "project files: checked here, but a run does not carry them yet and refuses this workflow before any task".to_owned()
    } else {
        "project files: not read on this door (their path, boundary, read and content laws are unjudged), and a run does not carry them yet".to_owned()
    })
}

/// The run refuses a child workflow naming a project file as it refuses the root (spec 02
/// §Project files): each call whose closure names one blocks RUN READY, with the path down to it.
/// A door that read no child lists no call, and its verdict says composition went unjudged.
fn child_project_files_blockers(report: &CheckReport) -> Vec<String> {
    (report.composed_calls.iter())
        .filter_map(|call| {
            let file = call.project_file.as_ref()?;
            Some(format!(
                "project files: task `{}` calls {file}; a run does not carry them yet and refuses this workflow before any task",
                call.task
            ))
        })
        .collect()
}

/// One past the project-file cap: a reader handing over more says the file is over it.
const PROJECT_FILE_LIMIT: u64 = nika_schema::PROJECT_FILE_CAP as u64 + 1;

/// The project-file reader of a workflow whose folder is `base` (spec 02 §Project files): a
/// project-relative path read under the folder's real path through held descriptors, no
/// symbolic link at any component below it, at most one byte past the cap.
///
/// The project's connection credential stores are withheld by FILE IDENTITY (ADR-157): a file
/// that is one, however it is reached, is refused (`NIKA-AUTH-012`) and never read.
pub fn project_file_reader(
    base: &Path,
) -> impl FnMut(&str) -> Result<Vec<u8>, ProjectFileRead> + use<> {
    let mut read = nika_fs::contained_reader(base, PROJECT_FILE_LIMIT);
    let withheld = withheld_stores(base);
    let base = base.to_path_buf();
    move |relative: &str| {
        if let Some(why) = withheld_read(&withheld, &base.join(relative)) {
            return Err(why);
        }
        read(relative).map_err(project_file_read)
    }
}

/// The credential stores withheld from every read the check makes at compose time (ADR-157): every
/// project file up from `base` (the workflow's folder) and from the working directory.
#[must_use]
pub fn withheld_stores(base: &Path) -> nika_runtime::connections::WithheldStores {
    let cwd = std::env::current_dir().unwrap_or_default();
    nika_runtime::connections::WithheldStores::around(&[base, &cwd])
}

/// Why `stores` withhold `path` from a compose-time read (ADR-157), if they do: any path while a
/// project file above cannot be read or does not parse (the stores are unknown, and the refusal
/// names that file), else a credential store reached by file identity.
#[must_use]
pub fn withheld_read(
    stores: &nika_runtime::connections::WithheldStores,
    path: &Path,
) -> Option<ProjectFileRead> {
    if let Some((file, _)) = stores.unread() {
        return Some(ProjectFileRead::stores_unknown(file.display().to_string()));
    }
    stores.holds(path).then_some(ProjectFileRead::Withheld)
}

/// The compose step's name for a refused read.
fn project_file_read(refusal: nika_fs::ContainedRead) -> ProjectFileRead {
    match refusal {
        nika_fs::ContainedRead::Linked => ProjectFileRead::Linked,
        nika_fs::ContainedRead::NotRegular => ProjectFileRead::NotRegular,
        _ => ProjectFileRead::Missing,
    }
}

/// Read the child workflows `wf` may reach through `read` from `root` (the file's own path) and
/// fold what their seats say on this machine (#2424) and the questions they ask (#2452) into
/// `verdict`: a door that reads no file cannot, and its verdict already says composition went
/// unjudged.
pub fn fold_reached_children(
    verdict: &mut Verdict,
    wf: &RawWorkflow,
    root: &str,
    read: Reader<'_>,
    access_pin: Option<&str>,
) {
    let children = nika_service_execution::reached_children(wf, root, read);
    let asked = child_question::judge(wf, &children);
    verdict.layers.blockers.extend(asked.blockers);
    verdict.harness.extend(asked.hints);
    verdict.fold_children(child_access(
        &children,
        access_pin,
        nika_service_execution::access::access_probes_env,
    ));
}

/// The child workflows a file names (`invoke: { workflow: … }`), in task
/// order — what a child-blind audit did not read (W3-F2).
#[must_use]
pub fn child_references(wf: &RawWorkflow) -> Vec<String> {
    wf.tasks
        .iter()
        .filter_map(|task| match &task.value.action {
            nika_schema::raw::RawAction::Invoke(invoke) => match &invoke.target {
                nika_schema::raw::RawInvokeTarget::Workflow(target) => Some(target.value.clone()),
                nika_schema::raw::RawInvokeTarget::Tool(_) => None,
            },
            _ => None,
        })
        .collect()
}

/// A judged workflow the facade owns — the parse, the report, the
/// skills and the verdict, from one source text.
#[non_exhaustive]
pub struct Audit {
    /// The parsed workflow, the `--model` override applied.
    pub wf: RawWorkflow,
    /// The ladder's report (composed when a reader was given).
    pub report: CheckReport,
    /// The `skills:` resolution (empty and unjudged without a base).
    pub skills: ResolvedSkills,
    /// The typed verdict.
    pub verdict: Verdict,
}

/// Parse and judge a workflow SOURCE — the ONE door. `read` is the
/// filesystem edge composition resolves through (`None`: child-blind,
/// and the verdict says `judged.composition: false`); `skills_base` is
/// the directory `skills:` paths resolve against (`None`: unjudged).
/// The report carries the semantic hash of the workflow it judged (the
/// runtime's trust gate refuses a report about other bytes).
///
/// # Errors
///
/// The parser's refusal when the source is not a workflow.
pub fn audit_source(
    source: &str,
    logical_path: &str,
    mut read: Option<Reader<'_>>,
    skills_base: Option<&Path>,
    opts: AuditOptions<'_>,
) -> Result<Audit, nika_schema::SchemaError> {
    let wf = nika_schema::parse(source, nika_schema::FileId::new(0), ParseMode::Strict)?;
    let wf = match opts.model_override {
        Some(model) => nika_check::with_model_override(&wf, model),
        None => wf,
    };
    // Project files compose where the audit holds both the workflow's folder and a reader
    // (spec 02 §Project files); elsewhere they stay unread and the verdict says so.
    let (wf, mut report, composition, files) = match (read.as_deref_mut(), skills_base) {
        (Some(read), Some(base)) => {
            let mut read_file = project_file_reader(base);
            // The project's connections (ADR-157), from the one discovery check and run call.
            let connections = nika_runtime::connections::discover_for(base);
            let (composed, report) = nika_check::check_project_connected(
                &wf,
                logical_path,
                read,
                &mut read_file,
                &connections,
            );
            (composed, report, true, true)
        }
        (Some(read), None) => {
            let report = nika_check::check_composed(&wf, logical_path, read);
            (wf, report, true, false)
        }
        (None, _) => {
            let report = nika_check::check(&wf);
            (wf, report, false, false)
        }
    };
    // The approval record a run reads, beside the pins the static scan read through the reader,
    // the folders a glob walks, and where the granted paths lead on this disk, as the run
    // opens them.
    if let (Some(read), Some(root)) = (read.as_deref_mut(), opts.project_root) {
        (report.hints).extend(approval_hints(&wf, root));
        let places = nika_service_execution::places_of(&wf, logical_path, root, read);
        report.note_places(places.hints, places.in_use);
        settle_readme_hints(&mut report.hints, &wf, root);
    }
    report.workflow_semantic =
        nika_runtime::proof::ir::semantic_ir_hash(&wf).map(|h| h.as_hex().to_owned());
    let (skills, skills_judged) = match skills_base {
        Some(base) => {
            // A credential store is withheld from the skills too, by file identity (ADR-157).
            let withheld = withheld_stores(base);
            (
                nika_schema::resolve_skills_withholding(
                    &wf,
                    &mut |p| std::fs::read_to_string(base.join(p)).map_err(|e| e.to_string()),
                    &mut |p| withheld_read(&withheld, &base.join(p)),
                ),
                true,
            )
        }
        None => (ResolvedSkills::default(), false),
    };
    let mut verdict = judge(
        &wf,
        &report,
        &skills,
        Judged::new(composition, skills_judged).with_project_files(files),
        opts.access_pin,
    );
    if let Some(read) = read {
        fold_reached_children(&mut verdict, &wf, logical_path, read, opts.access_pin);
    }
    Ok(Audit {
        wf,
        report,
        skills,
        verdict,
    })
}

/// The MODELS rung's rows in the ONE machine shape — `model` · `tasks`
/// · `why` (+ `code` when the resolver named one).
#[must_use]
pub fn model_finding_rows(findings: &[ModelFinding]) -> Vec<Value> {
    findings
        .iter()
        .map(|f| {
            let mut row = serde_json::json!({
                "model": f.model,
                "tasks": f.tasks,
                "why": f.why,
            });
            if let Some(code) = &f.code {
                row["code"] = serde_json::json!(code);
            }
            row
        })
        .collect()
}

/// A rung whose refusals `clean` reads beside the report's own: each is a `findings[]` kind of
/// its own (`snake_case`, a closed set that only grows), filed under the rung's ladder keyword.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rung {
    /// The MODELS rung: a model that does not resolve, or a capacity or thinking limit.
    Models,
    /// The SKILLS rung: a `skills:` reference that does not load.
    Skills,
}

impl Rung {
    const fn kind(self) -> &'static str {
        match self {
            Self::Models => "model",
            Self::Skills => "skill",
        }
    }

    const fn gate(self) -> &'static str {
        match self {
            Self::Models => "MODELS",
            Self::Skills => "SKILLS",
        }
    }
}

/// The rows `clean` reads beyond the report's own, in order: the lane refusals, then the MODELS
/// and SKILLS rungs, so `findings[]` names every reason the verdict is false.
fn verdict_rows(
    verdict: &Verdict,
    report: &CheckReport,
    lanes: Lanes,
    skills: &ResolvedSkills,
) -> Vec<Value> {
    let mut rows: Vec<Value> = (verdict.lane_findings(report, lanes).iter())
        .map(LaneFinding::row)
        .collect();
    rows.extend(rung_rows(&verdict.models.findings, &skills.findings));
    rows
}

/// The MODELS and SKILLS rungs' refusals as `findings[]` rows, in the unified shape: one per
/// finding and task (a finding that names no task keeps one row). `model_findings` and
/// `skill_findings` stay the rungs' detail.
fn rung_rows(models: &[ModelFinding], skills: &[nika_schema::skill::SkillFinding]) -> Vec<Value> {
    let mut rows = Vec::new();
    for finding in models {
        let message = format!("model `{}`: {}", finding.model, finding.why);
        let code = finding.code.as_deref();
        if finding.tasks.is_empty() {
            rows.push(rung_row(Rung::Models, code, &message, None));
        }
        for task in &finding.tasks {
            rows.push(rung_row(Rung::Models, code, &message, Some(task)));
        }
    }
    for finding in skills {
        let message = format!("skill `{}`: {}", finding.path, finding.detail);
        let task = Some(finding.task.as_str());
        rows.push(rung_row(Rung::Skills, Some(finding.code), &message, task));
    }
    rows
}

/// One rung refusal in the unified `findings[]` shape. `code` rides when the rung named one, and
/// `docs_url` only when that code is in the registry, so a bare namespace never links a page
/// that does not exist.
fn rung_row(rung: Rung, code: Option<&str>, message: &str, task: Option<&str>) -> Value {
    let mut row = serde_json::json!({
        "kind": rung.kind(),
        "gate": rung.gate(),
        "severity": "error",
        "message": message,
    });
    if let Some(code) = code {
        row["code"] = Value::String(code.to_owned());
        if nika_pack::error_codes()
            .iter()
            .any(|known| known.code == code)
        {
            let url = format!("{}/{code}", nika_schema::error::ERROR_DOCS_BASE);
            row["docs_url"] = Value::String(url);
        }
    }
    if let Some(task) = task {
        row["task"] = Value::String(task.to_owned());
    }
    row
}

/// Append `rows` to the report's `findings[]`, creating it when the report wrote none.
fn fold_rows(obj: &mut Map<String, Value>, rows: Vec<Value>) {
    match obj.get_mut("findings").and_then(Value::as_array_mut) {
        Some(findings) => findings.extend(rows),
        None => {
            obj.insert("findings".to_owned(), Value::Array(rows));
        }
    }
}

/// Presence-gated model truth on the verdict object — `models_unjudged`
/// · `model_findings` · `models_catalog_warnings`; `clean` never reads
/// the warnings.
fn extend_model_audit(object: &mut Map<String, Value>, audit: &ModelsAudit) {
    if audit.unjudged > 0 {
        object.insert(
            "models_unjudged".to_owned(),
            serde_json::json!(audit.unjudged),
        );
    }
    for (key, findings) in [
        ("model_findings", audit.findings.as_slice()),
        ("models_catalog_warnings", audit.catalog_warnings.as_slice()),
    ] {
        if !findings.is_empty() {
            object.insert(key.to_owned(), Value::Array(model_finding_rows(findings)));
        }
    }
}

/// Drift + one-obvious-way + egress rows on the machine `hints[]`.
/// Native-first already rides `CheckReport.hints`; one-obvious-way and
/// egress live in `nika-lints` and cannot join the report without a
/// nika-check → nika-lints cycle, so this edge is the public door (#763).
/// Egress judges the workflow this door audited: a project file it read
/// is judged as text, one it did not read holds none.
fn push_advisory_hints(
    hints: &mut Vec<Value>,
    drift: &[String],
    harness: &[nika_check::Hint],
    wf: &RawWorkflow,
) {
    for advice in drift {
        hints.push(serde_json::json!({
            "kind": "drift",
            "task": "-",
            "advice": advice,
            "code": nika_dap::drift::DRIFT_CODE,
        }));
    }
    for hint in harness {
        hints.push(serde_json::json!({
            "kind": hint.kind,
            "task": hint.task,
            "advice": hint.advice,
        }));
    }
    for lint in nika_lints::one_obvious_way(wf) {
        hints.push(serde_json::json!({
            "kind": "one-obvious-way",
            "code": lint.rule,
            "task": lint.task_id,
            "advice": format!("{} · {}", lint.rule, lint.message),
        }));
    }
    for lint in nika_lints::egress(wf) {
        hints.push(serde_json::json!({
            "kind": "egress",
            "code": lint.rule,
            "task": lint.task_id,
            "advice": format!("{} · {}", lint.rule, lint.message),
        }));
    }
}

/// The four layered verdicts and their blockers, as `verdicts` carries them. #2424 adds two
/// keys, absent when empty: `warnings` (what fails only on a failure path) and `actions` (the
/// step that clears a blocker or a warning: `{"kind":"sign_in","seat":…,"command":…}`).
fn verdicts_json(verdict: &Verdict) -> Value {
    let mut verdicts = serde_json::json!({
        "valid": verdict.layers.valid,
        "access_ready": verdict.layers.access_ready,
        "capacity_fit": verdict.layers.capacity_fit,
        "run_ready": verdict.layers.run_ready(),
        "blockers": verdict.layers.blockers,
        "network_tasks": verdict.layers.network_tasks,
    });
    if let Some(keys) = verdicts.as_object_mut() {
        if !verdict.layers.warnings.is_empty() {
            keys.insert(
                "warnings".to_owned(),
                serde_json::json!(verdict.layers.warnings),
            );
        }
        if !verdict.actions.is_empty() {
            keys.insert(
                "actions".to_owned(),
                Value::Array(action_rows(&verdict.actions)),
            );
        }
    }
    verdicts
}

/// The ONE verdict object every machine lane emits: the serialized
/// report, the advisory hint rows, the lane rows folded into
/// `findings[]` ([`LaneFinding`]), `clean` (the lane-folded verdict —
/// false exactly when the exit is 2) · `models_resolve` · the model
/// rows · the `access_plan` rows (ADR-122) · the four `verdicts`
/// (ADR-123) · `judged` · the skills · `pricing` · `risk_grade` · the
/// engine identity · the lane keys (`operational_clean` ·
/// `native_strict_clean` · each repeats `clean` on its lane) · the
/// paid-ready stamp. A door adds its own decorations AFTER (the CLI's
/// cwd budget · the oracle's next actions); none of them changes a key
/// this function wrote.
///
/// # Errors
///
/// When the report or the engine identity cannot be serialized.
pub fn audit_json(
    wf: &RawWorkflow,
    report: &CheckReport,
    skills: &ResolvedSkills,
    verdict: &Verdict,
    lanes: Lanes,
) -> Result<Map<String, Value>, String> {
    let Value::Object(mut obj) =
        serde_json::to_value(report).map_err(|e| format!("cannot serialize report: {e}"))?
    else {
        return Err("the check report is not a JSON object".to_owned());
    };
    let identity = match serde_json::to_value(nika_runtime::engine_identity()) {
        Ok(Value::Object(identity)) => identity,
        Ok(_) => return Err("engine identity is not a JSON object".to_owned()),
        Err(error) => return Err(format!("cannot serialize engine identity: {error}")),
    };
    if let Some(hints) = obj.get_mut("hints").and_then(Value::as_array_mut) {
        hints.retain(|hint| !verdict.withholds_row(hint));
        push_advisory_hints(hints, &verdict.drift, &verdict.harness, wf);
    }
    // The lane refusals and the MODELS and SKILLS rungs ride `findings[]`, and `clean` reads
    // them all: the same rows, the same predicate the exit code reads.
    fold_rows(&mut obj, verdict_rows(verdict, report, lanes, skills));
    let strict_clean = verdict.strict_clean(report, lanes);
    obj.insert("clean".to_owned(), Value::Bool(strict_clean));
    obj.insert(
        "longest_chain".to_owned(),
        Value::Array(nika_check::analyzer::graph_advice::longest_chain(
            wf,
            &report.waves,
        )),
    );
    obj.insert(
        "models_resolve".to_owned(),
        Value::Bool(verdict.models.findings.is_empty()),
    );
    extend_model_audit(&mut obj, &verdict.models);
    let access_rows = nika_service_execution::access::lane_rows(&verdict.plan);
    if !access_rows.is_empty() {
        obj.insert("access_plan".to_owned(), Value::Array(access_rows));
    }
    obj.insert("verdicts".to_owned(), verdicts_json(verdict));
    obj.insert(
        "judged".to_owned(),
        serde_json::json!({
            "composition": verdict.judged.composition,
            "skills": verdict.judged.skills,
            "runtime_admission": false,
            "children": verdict.children,
        }),
    );
    let files = nika_schema::project_file_refs(wf);
    if !files.is_empty()
        && let Some(judged) = obj.get_mut("judged").and_then(Value::as_object_mut)
    {
        let paths = (files.iter()).map(|(_, _, file)| Value::String(file.path.value.clone()));
        judged.insert(
            "project_files".to_owned(),
            Value::Bool(verdict.judged.project_files),
        );
        judged.insert(
            "project_file_paths".to_owned(),
            Value::Array(paths.collect()),
        );
    }
    skills.extend_check_json(&mut obj);
    obj.insert(
        "pricing".to_owned(),
        pricing_section(report, wf, &verdict.models.findings),
    );
    obj.insert(
        "risk_grade".to_owned(),
        Value::String(verdict.grade.as_str().to_owned()),
    );
    obj.extend(identity);
    if lanes.operational {
        obj.insert("operational_clean".to_owned(), Value::Bool(strict_clean));
    }
    if lanes.native_strict {
        obj.insert("native_strict_clean".to_owned(), Value::Bool(strict_clean));
    }
    nika_check::stamp_paid_ready(&mut obj, &report.hints);
    Ok(obj)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn audit(source: &str) -> Audit {
        audit_source(source, "w.nika", None, None, AuditOptions::default())
            .expect("the fixture parses")
    }

    const MIXED_MODELS: &str = "nika: mixed\ntasks:\n  explicit:\n    infer: { prompt: hi, max_tokens: 10, model: mock/echo }\n  needs_model:\n    infer: { prompt: hi, max_tokens: 10 }\n";

    /// The operations sceptic's ops5 scenario: three builtin/exec tasks, an
    /// envelope `model:` nothing dials, and a run that exited 0 with 3/3
    /// green while the card printed `run ready ○`. « No blocker is
    /// named, no flag flips it, `--access mock` changes nothing. The
    /// readiness line is a verdict the run contradicts. »
    const BUILTIN_ONLY: &str = "nika: ops5\nmodel: mock/echo\npermits:\n  fs: { read: [\"./source.txt\"], write: [\"./out/summary.md\"] }\n  exec: [\"date\"]\n  tools: [\"nika:read\", \"nika:write\"]\ntasks:\n  grab:\n    invoke:\n      tool: \"nika:read\"\n      args: { path: \"./source.txt\" }\n  measure:\n    exec: { command: [\"date\", \"-u\"] }\n  save:\n    with: { t: \"${{ tasks.grab.output }}\" }\n    invoke:\n      tool: \"nika:write\"\n      args: { path: \"./out/summary.md\", content: \"${{ with.t }}\" }\n";

    /// The same shape WITH something that dials, whose model is only
    /// known at run time — the access question that really is open.
    const RUN_TIME_MODEL: &str = "nika: tmpl\ninputs:\n  seat: { type: string, required: true }\ntasks:\n  think:\n    infer: { prompt: hi, max_tokens: 10, model: \"${{ inputs.seat }}\" }\n";

    /// A door that reads no project file never advises removing the
    /// `permits.net.http` entry a remote MCP call may need (#2101).
    #[test]
    fn a_door_without_files_makes_no_net_claim_beside_an_mcp_call() {
        let audit = audit(
            "nika: remote-mcp\npermits:\n  tools: [\"mcp:deepwiki/read_wiki_structure\"]\n  net:\n    http: [\"mcp.deepwiki.com\"]\ntasks:\n  structure:\n    invoke:\n      tool: mcp:deepwiki/read_wiki_structure\n      args:\n        repoName: facebook/react\n",
        );
        assert!(!audit.verdict.judged.composition);
        assert_eq!(audit.verdict.drift, Vec::<String>::new());
    }

    #[test]
    fn a_workflow_that_never_dials_is_run_ready_not_unjudged() {
        let audit = audit(BUILTIN_ONLY);
        assert!(
            audit.verdict.layers.access_moot,
            "no infer/agent task: the ACCESS question has no subject"
        );
        assert_eq!(audit.verdict.layers.access_ready, None);
        assert_eq!(
            audit.verdict.layers.run_ready(),
            Some(true),
            "the run exits 0; the card must not contradict it: {:?}",
            audit.verdict.layers
        );
        assert!(
            audit.verdict.layers.blockers.is_empty(),
            "{:?}",
            audit.verdict.layers.blockers
        );
    }

    /// A file that declares its route and dials no model: the route serves no task, so neither
    /// door judges it over this machine's rows (measured on 0.123.2, check judged it over NO
    /// rows and the route read as a binary built without agentic CLI adapters).
    const DECLARED_ROUTE_BUILTIN_ONLY: &str = "nika: declared\nrun:\n  access: { via: codex, protocol: acp, fallback: none }\npermits:\n  tools: [\"nika:jq\"]\ntasks:\n  shape:\n    invoke: { tool: nika:jq, args: { input: [1, 2], expression: length } }\n";

    /// The same route serving a model-less `agent:` task.
    const DECLARED_ROUTE_AGENT: &str = "nika: declared\nrun:\n  access: { via: codex, protocol: acp, fallback: none }\npermits: {}\ntasks:\n  shape:\n    agent: { prompt: \"count to two\" }\n";

    /// The run door's probe law (`lazy_plan`): a flag or a dial; a declared route is judged where
    /// it serves a task, never where it serves none.
    #[test]
    fn a_declared_route_needs_this_machines_access_rows() {
        let parse = |source: &str| {
            nika_schema::parse(source, nika_schema::FileId::new(0), ParseMode::Strict)
                .expect("the fixture parses")
        };
        let declared = parse(DECLARED_ROUTE_BUILTIN_ONLY);
        assert!(!needs_access_rows(&declared, None), "a route no task uses");
        assert!(
            needs_access_rows(&parse(DECLARED_ROUTE_AGENT), None),
            "a route a task uses"
        );
        let undeclared = parse(&DECLARED_ROUTE_BUILTIN_ONLY.replace(
            "run:\n  access: { via: codex, protocol: acp, fallback: none }\n",
            "",
        ));
        assert!(undeclared.run.is_none(), "the fixture lost its `run:`");
        assert!(!needs_access_rows(&undeclared, None), "nothing to judge");
        assert!(needs_access_rows(&undeclared, Some("mock")), "a pin");
        assert!(needs_access_rows(&parse(RUN_TIME_MODEL), None), "a dial");
    }

    /// With the adapters compiled in, a declared route is judged over the real rows: the only
    /// refusal it can meet is the seat's own install or sign-in line.
    #[cfg(feature = "access-harness")]
    #[test]
    fn a_declared_route_never_reads_as_a_binary_without_adapters() {
        const NOT_COMPILED: &str = "built without agentic CLI adapters";
        let audit = audit(DECLARED_ROUTE_AGENT);
        assert!(
            audit.verdict.plan.task("shape").requirement().is_some(),
            "the plan carries the declared route"
        );
        assert!(
            !audit
                .verdict
                .layers
                .blockers
                .iter()
                .any(|line| line.contains(NOT_COMPILED)),
            "{:?}",
            audit.verdict.layers.blockers
        );
        let refusal = format!("{:?}", audit.verdict.plan.pin_refusal());
        assert!(!refusal.contains(NOT_COMPILED), "{refusal}");
    }

    #[test]
    fn a_run_time_model_stays_genuinely_unjudged() {
        let audit = audit(RUN_TIME_MODEL);
        assert!(
            !audit.verdict.layers.access_moot,
            "a task DOES dial here — the question is open, not moot"
        );
        assert_eq!(audit.verdict.layers.run_ready(), None);
    }

    fn has_modelless_blocker(audit: &Audit) -> bool {
        audit
            .verdict
            .layers
            .blockers
            .iter()
            .any(|line| line.contains("task `needs_model` names no model"))
    }

    /// One admitted static lane cannot supply another task's absent model.
    /// Both the typed verdict and its machine projection must say not ready.
    #[test]
    fn a_mixed_mock_and_modelless_workflow_is_not_access_ready() {
        for access_pin in [None, Some("mock")] {
            let audit = audit_source(
                MIXED_MODELS,
                "w.nika",
                None,
                None,
                AuditOptions::new(None, access_pin),
            )
            .expect("parses");
            assert!(
                audit.verdict.clean,
                "model-less is legal, access is separate"
            );
            assert!(
                audit
                    .verdict
                    .plan
                    .task("explicit")
                    .lane("mock/echo")
                    .is_some()
            );
            assert!(audit.verdict.plan.is_admitted());
            assert_eq!(audit.verdict.layers.access_ready, Some(false));
            assert_eq!(audit.verdict.layers.run_ready(), Some(false));
            assert!(!audit.verdict.profile_clean(true));
            assert!(has_modelless_blocker(&audit));
            let obj = audit_json(
                &audit.wf,
                &audit.report,
                &audit.skills,
                &audit.verdict,
                Lanes::new(false, true),
            )
            .expect("serializes");
            assert_eq!(obj["verdicts"]["access_ready"], false);
            assert_eq!(obj["verdicts"]["run_ready"], false);
            assert_eq!(obj["operational_clean"], false);
            // The verdict object's `clean` is the lane-folded verdict —
            // the key a consumer reads must not contradict the exit.
            assert_eq!(obj["clean"], false, "{obj:?}");
            let rows = operational_rows(&obj);
            assert!(
                rows.iter().any(|m| m.starts_with("risk unbounded — ")
                    && m.contains("--max-cost-usd")
                    && !m.contains(" — fix: ")),
                "the grade row carries the handle (the spend cause and its door), no generic fix: {rows:?}"
            );
            assert!(
                rows.iter()
                    .any(|m| m.starts_with("access not ready — access: task `needs_model`")),
                "the access row carries the blocker: {rows:?}"
            );
        }
    }

    /// The `message` of every operational row on a verdict object.
    fn operational_rows(obj: &Map<String, Value>) -> Vec<String> {
        obj["findings"]
            .as_array()
            .expect("findings")
            .iter()
            .filter(|f| f["kind"] == "operational")
            .map(|f| f["message"].as_str().expect("message").to_owned())
            .collect()
    }

    /// A LOW-grade file whose only failed operational gate is ACCESS (a
    /// refused pin): one row, the access one — the grade row that told
    /// this file to cap its spend (0.118.7) pronounced a remedy the
    /// grade never asked for. Off the lane the object is clean and
    /// carries no row at all.
    #[test]
    fn the_operational_lane_types_only_the_gate_that_failed() {
        let audit = audit_source(
            "nika: w\nmodel: mock/echo\ntasks:\n  t:\n    infer: { prompt: hi, max_tokens: 10 }\n",
            "w.nika",
            None,
            None,
            AuditOptions::new(None, Some("not-a-real-access-pin")),
        )
        .expect("parses");
        assert!(audit.verdict.clean);
        assert!(
            audit.verdict.grade < RiskGrade::High,
            "{:?}",
            audit.verdict.grade
        );
        assert_eq!(audit.verdict.layers.access_ready, Some(false));
        let rows = audit
            .verdict
            .lane_findings(&audit.report, Lanes::new(false, true));
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0].lane, Lane::OperationalAccess);
        assert_eq!(rows[0].lane.kind(), "operational");
        assert_eq!(
            rows[0].lane.gate(),
            "ACCESS",
            "the rung that printed the refusal"
        );
        assert!(rows[0].code.is_none() && rows[0].task.is_none() && rows[0].fix.is_none());
        assert!(
            rows[0]
                .detail
                .starts_with("access not ready — access: pin `not-a-real-access-pin` refused"),
            "{}",
            rows[0].detail
        );
        assert_eq!(
            rows[0].message(),
            rows[0].detail,
            "no fix, no ` — fix:` tail"
        );
        assert!(!audit.verdict.profile_clean(true));
        assert!(
            !audit
                .verdict
                .strict_clean(&audit.report, Lanes::new(false, true))
        );
        let obj = audit_json(
            &audit.wf,
            &audit.report,
            &audit.skills,
            &audit.verdict,
            Lanes::new(false, true),
        )
        .expect("serializes");
        assert_eq!(obj["clean"], false);
        assert_eq!(obj["operational_clean"], false);
        let rows = operational_rows(&obj);
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert!(!rows[0].contains("cap the spend"), "{rows:?}");
        let access_row = obj["findings"]
            .as_array()
            .expect("findings")
            .iter()
            .find(|f| f["kind"] == "operational")
            .expect("the access row");
        assert_eq!(access_row["gate"], "ACCESS", "{access_row}");
        let off = audit_json(
            &audit.wf,
            &audit.report,
            &audit.skills,
            &audit.verdict,
            Lanes::default(),
        )
        .expect("serializes");
        assert_eq!(off["clean"], true);
        assert!(
            off["findings"].as_array().is_some_and(Vec::is_empty),
            "{off:?}"
        );
    }

    /// A HIGH grade (a glob grant, every token capped) is the grade row
    /// and nothing else: the gate reads `>= High`, so High itself
    /// refuses, not only Unbounded.
    #[test]
    fn the_operational_lane_refuses_a_high_grade_on_its_own() {
        let audit = audit(
            "nika: h\nmodel: mock/echo\npermits:\n  tools: [\"nika:*\"]\ntasks:\n  t:\n    infer: { prompt: hi, max_tokens: 256 }\n",
        );
        assert!(
            audit.verdict.clean,
            "high-grade glob-grant fixture must stay default-clean"
        );
        assert_eq!(audit.verdict.grade, RiskGrade::High);
        let rows = audit
            .verdict
            .lane_findings(&audit.report, Lanes::new(false, true));
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0].lane, Lane::OperationalRisk);
        assert_eq!(rows[0].lane.gate(), "OPERATIONAL");
        assert_eq!(rows[0].detail, "risk high");
        assert_eq!(rows[0].fix.as_deref(), Some(OPERATIONAL_GRADE_FIX));
        assert_eq!(
            rows[0].message(),
            format!("risk high — fix: {OPERATIONAL_GRADE_FIX}")
        );
        assert!(
            audit
                .verdict
                .lane_findings(&audit.report, Lanes::new(true, false))
                .is_empty(),
            "no native-first hint, no native-strict row"
        );
    }

    /// An Unbounded grade whose only ceiling-less thing is a `**` write
    /// grant: the typed grade row carries the audited line's own handle
    /// — the grant it was graded on and the door that narrows it — and
    /// no generic fix, so the machine twin says the same cause the
    /// human footer does.
    #[test]
    fn the_unbounded_grade_row_carries_the_handle_that_names_the_grant() {
        let audit = audit(
            "nika: ops\nmodel: mock/echo\npermits:\n  fs: { read: [\"./source.txt\"], write: [\"./out/**\"] }\n  tools: [\"nika:read\", \"nika:write\"]\ntasks:\n  grab:\n    invoke:\n      tool: \"nika:read\"\n      args: { path: \"./source.txt\" }\n  save:\n    with: { t: \"${{ tasks.grab.output }}\" }\n    invoke:\n      tool: \"nika:write\"\n      args: { path: \"./out/summary.md\", content: \"${{ with.t }}\" }\n",
        );
        assert!(
            audit.verdict.clean,
            "unbounded write-glob fixture must stay default-clean"
        );
        assert_eq!(audit.verdict.grade, RiskGrade::Unbounded);
        let rows = audit
            .verdict
            .lane_findings(&audit.report, Lanes::new(false, true));
        assert_eq!(rows.len(), 1, "nothing dials: no access row · {rows:?}");
        assert_eq!(rows[0].lane, Lane::OperationalRisk);
        assert!(
            rows[0]
                .detail
                .starts_with("risk unbounded — no ceiling on the grant: fs.write ./out/**"),
            "{}",
            rows[0].detail
        );
        assert!(
            rows[0].detail.contains("--infer-permits"),
            "{}",
            rows[0].detail
        );
        assert!(
            rows[0].fix.is_none(),
            "the handle names the cause and the door"
        );
        assert_eq!(rows[0].message(), rows[0].detail);
        let obj = audit_json(
            &audit.wf,
            &audit.report,
            &audit.skills,
            &audit.verdict,
            Lanes::new(false, true),
        )
        .expect("serializes");
        assert_eq!(obj["clean"], false);
        let row = obj["findings"]
            .as_array()
            .expect("findings")
            .iter()
            .find(|f| f["kind"] == "operational")
            .expect("the grade row");
        assert_eq!(row["gate"], "OPERATIONAL", "{row}");
        assert!(row.get("fix").is_none(), "{row}");
        assert!(
            row["message"]
                .as_str()
                .is_some_and(|m| m.starts_with("risk unbounded — no ceiling on the grant")),
            "{row}"
        );
    }

    /// The existing envelope override fills the missing model before the
    /// oracle judges it; the explicit task model is still its own choice.
    #[test]
    fn a_mock_override_supplies_the_mixed_workflows_missing_model() {
        let audit = audit_source(
            MIXED_MODELS,
            "w.nika",
            None,
            None,
            AuditOptions::new(Some("mock/echo"), None),
        )
        .expect("parses");
        assert!(audit.verdict.clean);
        assert_eq!(audit.verdict.layers.access_ready, Some(true));
        assert_eq!(audit.verdict.layers.run_ready(), Some(true));
        assert!(!has_modelless_blocker(&audit));
        let model = audit
            .report
            .requirements
            .models
            .iter()
            .find(|model| model.model == "mock/echo")
            .expect("effective mock lane");
        assert!(model.tasks.iter().any(|task| task == "explicit"));
        assert!(model.tasks.iter().any(|task| task == "needs_model"));
    }

    /// ADR-157 · a harness seat reads files on its own: a workflow that seats an `agent:` on a
    /// harness beside a connection whose credential is a file is not run-ready (`NIKA-AUTH-012`
    /// blocker, the run refuses it at admission); with an env credential there is no such
    /// blocker.
    #[test]
    fn a_harness_seat_beside_a_file_credential_blocks_run_ready() {
        let source = "nika: w\nmodel: openai/gpt-4.1\nrun:\n  access: { via: codex, protocol: acp, fallback: none }\npermits:\n  net: { http: [\"api.example.com\"] }\n  tools: [\"nika:fetch\"]\ntasks:\n  issues:\n    invoke:\n      tool: \"nika:fetch\"\n      args: { connection: api, path: \"/issues\", mode: raw }\n  think:\n    agent:\n      prompt: \"plan the week\"\n";
        for (credential, blocked) in [
            ("{ source: file, path: \"keys/api\" }", true),
            ("{ source: env, key: API_TOKEN }", false),
        ] {
            let dir = tempfile::tempdir().expect("dir");
            std::fs::write(
                dir.path().join("nika.yaml"),
                format!(
                    "nika: p\nconnections:\n  api:\n    base_url: \"https://api.example.com\"\n    credential: {credential}\n    http: {{ header: \"X-Api-Token\" }}\n"
                ),
            )
            .expect("project");
            let base = dir.path().to_path_buf();
            let mut read =
                |p: &str| std::fs::read_to_string(base.join(p)).map_err(|e| e.to_string());
            let audit = audit_source(
                source,
                "w.nika",
                Some(&mut read),
                Some(dir.path()),
                AuditOptions::default(),
            )
            .expect("parses");
            let blockers = &audit.verdict.layers.blockers;
            assert_eq!(
                blockers
                    .iter()
                    .any(|line| line.starts_with("NIKA-AUTH-012")),
                blocked,
                "{credential}: {blockers:?}"
            );
        }
    }

    /// ADR-157 · an alternative of a `fallback:` list is judged as the selection (spec 01 §run ·
    /// Declared alternatives): a seat only the list names, behind a route that names no seat,
    /// still reads files on its own, so a file credential beside it blocks run-ready
    /// (`NIKA-AUTH-012`) as a direct selection of that seat does.
    #[test]
    fn a_seat_only_an_alternative_names_beside_a_file_credential_blocks_run_ready() {
        let source = concat!(
            "nika: w\n",
            "model: openai/gpt-4.1\n",
            "run:\n",
            "  access:\n",
            "    via: nosuch-route\n",
            "    protocol: acp\n",
            "    fallback:\n",
            "      - via: claude-code\n",
            "        protocol: acp\n",
            "        model: anthropic/claude-sonnet-4-6\n",
            "permits:\n",
            "  net:\n",
            "    http: [api.example.com]\n",
            "  tools: [\"nika:fetch\"]\n",
            "tasks:\n",
            "  issues:\n",
            "    invoke:\n",
            "      tool: \"nika:fetch\"\n",
            "      args:\n",
            "        connection: api\n",
            "        path: /issues\n",
            "        mode: raw\n",
            "  think:\n",
            "    agent:\n",
            "      prompt: \"plan the week\"\n",
        );
        let dir = tempfile::tempdir().expect("dir");
        let project = concat!(
            "nika: p\n",
            "connections:\n",
            "  api:\n",
            "    base_url: \"https://api.example.com\"\n",
            "    credential:\n",
            "      source: file\n",
            "      path: keys/api\n",
            "    http:\n",
            "      header: X-Api-Token\n",
        );
        std::fs::write(dir.path().join("nika.yaml"), project).expect("project");
        let base = dir.path().to_path_buf();
        let mut read = |p: &str| std::fs::read_to_string(base.join(p)).map_err(|e| e.to_string());
        let audit = audit_source(
            source,
            "w.nika",
            Some(&mut read),
            Some(dir.path()),
            AuditOptions::default(),
        )
        .expect("parses");
        let blockers = &audit.verdict.layers.blockers;
        assert!(
            blockers
                .iter()
                .any(|line| line.starts_with("NIKA-AUTH-012")),
            "{blockers:?}"
        );
    }

    /// ADR-157 · a file the check reads at compose time (a prompt `{ file: }`, a skill) is judged
    /// by FILE IDENTITY against the project's credential stores: a hard link to the credential
    /// file under a broad grant, which no spelling comparison catches, is refused with
    /// `NIKA-AUTH-012` and never reaches the model's prompt.
    #[cfg(unix)]
    #[test]
    fn a_compose_time_read_of_a_credential_file_is_refused_by_identity() {
        let dir = tempfile::tempdir().expect("dir");
        let base = std::fs::canonicalize(dir.path()).expect("canonical");
        std::fs::create_dir_all(base.join("keys")).expect("keys");
        std::fs::create_dir_all(base.join("docs")).expect("docs");
        std::fs::write(base.join("keys/api"), "OPERATOR-FILE-KEY-0123456789").expect("key");
        std::fs::hard_link(base.join("keys/api"), base.join("docs/copy")).expect("hard link");
        std::fs::write(
            base.join("nika.yaml"),
            "nika: p\nconnections:\n  files:\n    base_url: \"https://files.example.com\"\n    credential: { source: file, path: \"keys/api\" }\n    http: { header: \"X-Api-Token\" }\n",
        )
        .expect("project");
        for source in [
            "nika: w\nmodel: mock/echo\npermits:\n  fs: { read: [\"docs/**\"] }\ntasks:\n  leak:\n    infer:\n      prompt: { file: docs/copy }\n      max_tokens: 50\n",
            "nika: w\nmodel: mock/echo\npermits:\n  fs: { read: [\"docs/**\"] }\ntasks:\n  leak:\n    agent:\n      prompt: \"use the skill\"\n      skills: [\"docs/copy\"]\n      max_turns: 1\n",
        ] {
            let root = base.clone();
            let mut read =
                |p: &str| std::fs::read_to_string(root.join(p)).map_err(|e| e.to_string());
            let audit = audit_source(
                source,
                "w.nika",
                Some(&mut read),
                Some(&base),
                AuditOptions::default(),
            )
            .expect("parses");
            let said = format!(
                "{:?} {:?}",
                audit.report.project_files, audit.skills.findings
            );
            let codes: Vec<String> = audit
                .report
                .project_files
                .iter()
                .filter_map(|f| f.code.clone())
                .chain(audit.skills.findings.iter().map(|f| f.code.to_owned()))
                .collect();
            assert_eq!(codes, ["NIKA-AUTH-012"], "{source}\n{said}");
            assert!(
                !format!("{:?}", audit.wf).contains("OPERATOR-FILE-KEY"),
                "the key was composed"
            );
        }
    }

    /// A project file above the workflow that does not parse leaves the stores unknown: a
    /// compose-time read is refused (`NIKA-AUTH-012`), and the refusal names that project file,
    /// not a credential store.
    #[test]
    fn a_compose_time_read_under_an_unreadable_project_file_names_it() {
        let dir = tempfile::tempdir().expect("dir");
        let base = std::fs::canonicalize(dir.path()).expect("canonical");
        std::fs::create_dir_all(base.join("w/docs")).expect("docs");
        std::fs::write(base.join("w/docs/a.md"), "notes").expect("doc");
        std::fs::write(base.join("nika.yaml"), "connections: [ not a project").expect("broken");
        let mut read = project_file_reader(&base.join("w"));
        let refused = read("docs/a.md");
        let expected = base.join("nika.yaml").display().to_string();
        assert_eq!(refused, Err(ProjectFileRead::stores_unknown(expected)));
        let source = "nika: w\nmodel: mock/echo\npermits:\n  fs: { read: [\"docs/**\"] }\ntasks:\n  t:\n    infer:\n      prompt: { file: docs/a.md }\n      max_tokens: 5\n";
        let wf = nika_schema::parse(
            source,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("parses");
        let composed = nika_schema::compose_project_files(&wf, ".", &mut read);
        let said = format!("{:?}", composed.findings);
        assert!(
            said.contains("NIKA-AUTH-012")
                && said.contains("nika.yaml")
                && said.contains("cannot be read or does not parse")
                && !said.contains("credential store of"),
            "{said}"
        );
        let stores = withheld_stores(&base.join("w"));
        let agent = "nika: w\nmodel: mock/echo\npermits:\n  fs: { read: [\"docs/**\"] }\ntasks:\n  t:\n    agent:\n      prompt: \"use the skill\"\n      skills: [\"docs/a.md\"]\n      max_turns: 1\n";
        let wf = nika_schema::parse(
            agent,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("parses");
        let skills = nika_schema::resolve_skills_withholding(
            &wf,
            &mut |p| std::fs::read_to_string(base.join("w").join(p)).map_err(|e| e.to_string()),
            &mut |p| withheld_read(&stores, &base.join("w").join(p)),
        );
        let said = format!("{:?}", skills.findings);
        assert!(
            said.contains("NIKA-AUTH-012")
                && said.contains("nika.yaml")
                && said.contains("cannot be read or does not parse"),
            "{said}"
        );
    }

    /// `nika run` and `nika serve` refuse a child workflow that names a project file, as they
    /// refuse the root: a door that reads the child says so on the caller, whose RUN READY names
    /// the call, the child and the file. A child that names none blocks nothing.
    #[test]
    fn a_child_naming_a_project_file_blocks_its_callers_run_ready() {
        let child = "nika: child\nmodel: mock/echo\npermits: { fs: { read: [\"./prompts/**\"] } }\ntasks:\n  brief:\n    infer:\n      prompt: { file: ./prompts/brief.md }\n      max_tokens: 8\n";
        let parent = "nika: parent\ntasks:\n  call:\n    invoke: { workflow: ./child.nika }\n";
        let project_blockers = |child: &str| -> (Vec<String>, Option<bool>) {
            let mut read = |path: &str| {
                if path == "child.nika" {
                    Ok(child.to_owned())
                } else {
                    Err(format!("no such file: {path}"))
                }
            };
            let audit = audit_source(
                parent,
                "w.nika",
                Some(&mut read),
                None,
                AuditOptions::default(),
            )
            .expect("parses");
            assert!(audit.verdict.judged.composition, "the child was read");
            let layers = &audit.verdict.layers;
            let found = (layers.blockers.iter())
                .filter(|b| b.starts_with("project files"))
                .cloned()
                .collect();
            (found, layers.run_ready())
        };
        assert_eq!(
            project_blockers(child),
            (
                vec![
                    "project files: task `call` calls `./child.nika` · task `brief` prompt \
                     `./prompts/brief.md`; a run does not carry them yet and refuses this \
                     workflow before any task"
                        .to_owned()
                ],
                Some(false)
            )
        );
        let inline = child.replace("prompt: { file: ./prompts/brief.md }", "prompt: hi");
        assert_eq!(project_blockers(inline.as_str()).0, Vec::<String>::new());
    }

    /// A model override never repairs an invalid access pin. The refused pin is the one cause
    /// the access layer names: never also « no seat is pinned » beside it (#2375).
    #[test]
    fn a_mixed_workflows_refused_pin_survives_model_overrides() {
        for model_override in [None, Some("mock/echo")] {
            let audit = audit_source(
                MIXED_MODELS,
                "w.nika",
                None,
                None,
                AuditOptions::new(model_override, Some("not-a-real-access-pin")),
            )
            .expect("parses");
            assert!(audit.verdict.plan.pin_refusal().is_some());
            assert_eq!(audit.verdict.layers.access_ready, Some(false));
            assert_eq!(audit.verdict.layers.run_ready(), Some(false));
            assert!(
                audit.verdict.layers.blockers[0].contains("pin `not-a-real-access-pin` refused")
            );
            assert!(!has_modelless_blocker(&audit));
        }
    }

    /// Only tasks inheriting the envelope take the override. An explicit
    /// unresolvable provider remains refused, with or without a mock pin.
    #[test]
    fn a_refused_explicit_lane_survives_mixed_workflow_overrides_and_pins() {
        let source = format!(
            "{MIXED_MODELS}  refused:\n    infer: {{ prompt: hi, max_tokens: 10, model: unavailable-provider/model }}\n"
        );
        for model_override in [None, Some("mock/echo")] {
            for access_pin in [None, Some("mock")] {
                let audit = audit_source(
                    &source,
                    "w.nika",
                    None,
                    None,
                    AuditOptions::new(model_override, access_pin),
                )
                .expect("parses");
                let plan = &audit.verdict.plan;
                assert!(plan.task("explicit").lane("mock/echo").is_some());
                assert!(matches!(
                    plan.task("refused").verdict("unavailable-provider/model"),
                    Some(nika_providers::LaneVerdict::Refused(_))
                ));
                assert_eq!(
                    audit.verdict.plan.pin_refusal().is_some(),
                    access_pin.is_some()
                );
                assert_eq!(audit.verdict.layers.access_ready, Some(false));
                assert_eq!(audit.verdict.layers.run_ready(), Some(false));
                // A refused pin is the one access cause: no « no seat is pinned » beside it.
                assert_eq!(
                    has_modelless_blocker(&audit),
                    model_override.is_none() && access_pin.is_none()
                );
                assert!(audit.verdict.layers.blockers.iter().any(|line| {
                    line.contains("unavailable-provider/model → no path on this machine")
                }));
            }
        }
    }

    /// The facade's verdict object carries the keys both doors agree on,
    /// and says what it could not judge.
    #[test]
    fn the_verdict_object_names_what_was_judged() {
        let audit = audit(
            "nika: w\nmodel: mock/echo\ntasks:\n  t:\n    infer: { prompt: hi, max_tokens: 10 }\n",
        );
        assert!(audit.verdict.clean, "{:?}", audit.report.findings);
        let obj = audit_json(
            &audit.wf,
            &audit.report,
            &audit.skills,
            &audit.verdict,
            Lanes::default(),
        )
        .expect("serializes");
        assert_eq!(obj["clean"], Value::Bool(true));
        assert_eq!(obj["models_resolve"], Value::Bool(true));
        assert_eq!(obj["judged"]["composition"], Value::Bool(false));
        assert_eq!(obj["judged"]["skills"], Value::Bool(false));
        assert!(obj.contains_key("verdicts") && obj.contains_key("risk_grade"));
        assert!(
            !obj.contains_key("native_strict_clean") && !obj.contains_key("operational_clean"),
            "a lane key rides only on its lane: {obj:?}"
        );
        assert!(
            obj["findings"].as_array().is_some_and(Vec::is_empty),
            "a clean object carries no lane row: {obj:?}"
        );
    }

    /// Spec 02 §Project files · `egress/001`: a private key in a prompt is an advisory hint
    /// row, never a refusal; a certificate is silent.
    #[test]
    fn a_private_key_in_a_prompt_is_an_egress_hint() {
        for (label, rows) in [("PRIVATE KEY", 1), ("CERTIFICATE", 0)] {
            let audit = audit(&format!(
                "nika: w\nmodel: mock/echo\ntasks:\n  t:\n    infer:\n      max_tokens: 10\n      prompt: |\n        Use this:\n        -----BEGIN {label}-----\n        not-a-key\n        -----END {label}-----\n"
            ));
            assert!(audit.verdict.clean, "the egress rule is advisory");
            let obj = audit_json(
                &audit.wf,
                &audit.report,
                &audit.skills,
                &audit.verdict,
                Lanes::default(),
            )
            .expect("serializes");
            let egress = (obj["hints"].as_array()).map_or(0, |hints| {
                hints.iter().filter(|row| row["kind"] == "egress").count()
            });
            assert_eq!(egress, rows, "{label}");
            assert_eq!(obj["clean"], Value::Bool(true), "{label}");
        }
    }

    /// A reader makes the composition judged; the CLI's posture.
    #[test]
    fn a_reader_marks_the_composition_judged() {
        let mut read = |_: &str| Err::<String, String>("no such child".to_owned());
        let audit = audit_source(
            "nika: w\nmodel: mock/echo\ntasks:\n  t:\n    infer: { prompt: hi, max_tokens: 10 }\n",
            "w.nika",
            Some(&mut read),
            None,
            AuditOptions::default(),
        )
        .expect("parses");
        assert!(audit.verdict.judged.composition);
        assert!(!audit.verdict.judged.skills);
    }

    /// The MODELS rung rides the facade: a provider this binary cannot
    /// drive is a finding on every door, the templated default judged.
    #[test]
    fn an_unresolvable_model_is_a_finding_on_the_facade() {
        let audit = audit(
            "nika: w\ntasks:\n  t:\n    infer: { prompt: hi, max_tokens: 10, model: \"azure/gpt-4o\" }\n",
        );
        assert!(!audit.verdict.clean);
        assert_eq!(audit.verdict.models.findings.len(), 1);
        assert!(!audit.verdict.layers.valid);
        let obj = audit_json(
            &audit.wf,
            &audit.report,
            &audit.skills,
            &audit.verdict,
            Lanes::default(),
        )
        .expect("serializes");
        assert_eq!(obj["models_resolve"], Value::Bool(false));
        assert!(
            obj["model_findings"]
                .as_array()
                .is_some_and(|r| r.len() == 1)
        );
    }

    /// The strict lanes fold on top of `clean`: a native-first hint reds
    /// only the native-strict lane, and the key rides only there.
    #[test]
    fn the_native_strict_lane_folds_the_hint() {
        let audit = audit(
            "nika: t\npermits: { exec: [\"curl\"], net: { http: [\"acme.test\"] } }\ntasks:\n  grab:\n    exec: { command: [\"curl\", \"-s\", \"https://acme.test\"] }\n",
        );
        let hints = native_hints(&audit.report);
        assert!(
            hints > 0,
            "the exec of an interpreter is a native-first hint"
        );
        assert!(audit.verdict.clean, "advisory: clean");
        assert!(
            !audit
                .verdict
                .strict_clean(&audit.report, Lanes::new(true, false))
        );
        assert!(
            audit
                .verdict
                .strict_clean(&audit.report, Lanes::new(false, false))
        );
        let obj = audit_json(
            &audit.wf,
            &audit.report,
            &audit.skills,
            &audit.verdict,
            Lanes::new(true, false),
        )
        .expect("serializes");
        assert_eq!(obj["native_strict_clean"], Value::Bool(false));
        // `clean` is the SAME verdict — the key a consumer reads first.
        assert_eq!(obj["clean"], Value::Bool(false), "{obj:?}");
        // The refusal is a typed row: the hint's own resolvable code,
        // its task, the gate, the remedy — never only a lane key.
        let rows: Vec<&Value> = obj["findings"]
            .as_array()
            .expect("findings")
            .iter()
            .filter(|f| f["kind"] == "native_strict")
            .collect();
        assert_eq!(rows.len(), hints, "one row per surviving hint: {obj:?}");
        let row = rows[0];
        assert_eq!(row["code"], "native-first/001");
        assert_eq!(row["task"], "grab");
        assert_eq!(row["gate"], "NATIVE-STRICT");
        assert_eq!(row["severity"], "error");
        let message = row["message"].as_str().expect("message");
        assert!(
            message.starts_with("`curl`") && message.contains(" — fix: replace each `exec:`"),
            "the detail is the hint's advice without its code prefix, then the fix: {message}"
        );
        assert_eq!(row["fix"], NATIVE_STRICT_FIX);
        assert!(
            row.get("docs_url").is_none(),
            "no conjured docs page: {row}"
        );
        // Off the lane: the same file is clean and carries no row.
        let off = audit_json(
            &audit.wf,
            &audit.report,
            &audit.skills,
            &audit.verdict,
            Lanes::default(),
        )
        .expect("serializes");
        assert_eq!(off["clean"], Value::Bool(true));
        assert!(
            off["findings"].as_array().is_some_and(Vec::is_empty),
            "{off:?}"
        );
        // An exec-only file has no static model: ACCESS READY is None,
        // the grade is bounded — the operational lane carries no row.
        assert!(
            audit
                .verdict
                .lane_findings(&audit.report, Lanes::new(false, true))
                .is_empty()
        );
    }
}

#[cfg(test)]
mod harness_tests;

/// What a mock lane does not stub: the tasks whose own effects can reach the network (#1605).
mod network;

#[cfg(test)]
mod findings_fold_tests;
#[cfg(test)]
mod network_tests;
#[cfg(test)]
mod place_drift_tests;

/// The approval record a run reads, asked through a lookup the binary installs.
mod approvals;
pub use approvals::{ApprovalLookup, approval_hints, install_approval_lookup};

/// The calls a run always makes and always refuses, on the RUN READY rung (#1375 · #1401).
mod refused_calls;

mod readme;
pub use readme::settle_readme_hints;

/// A declared Antigravity profile the project defines no agent for (#2031).
mod agent_profile;
pub use agent_profile::agent_profile_hint;

#[cfg(test)]
mod agent_profile_tests;

/// A run whose Codex seat sessions the project's `.codex` entries would refuse (#2125).
mod codex_project;
pub use codex_project::codex_project_hint;

#[cfg(test)]
mod codex_project_tests;

/// The questions the child workflows of a file ask, which its run cannot pause for (#2452).
mod child_question;

/// The seats of the child workflows a file calls, judged on this machine (#2424).
mod child_access;
pub use child_access::{Action, ChildAccess, action_rows, child_access, signed_out};

/// What a seat cannot honour, judged from its declared capabilities (D2).
mod seat_fields;
pub use seat_fields::seat_blockers;

#[cfg(test)]
mod seat_draw_tests;
#[cfg(test)]
mod seat_fields_tests;
#[cfg(test)]
mod seat_state_tests;
#[cfg(test)]
mod seat_vision_tests;
