// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The seats of the child workflows a file calls (#2424). A parent that holds no seat of its own
//! was reported ready while a child it calls sat on a signed-out seat: the run started, spent the
//! first seat's turns, and only then failed the child with `NIKA-1800`. Each child the door
//! reads ([`nika_service_execution::reached_children`]) is judged here as `nika check` on that
//! child alone judges its access, under the same `--access` pin (a child run inherits it). A child
//! the run reaches on its success path blocks RUN READY; one reached only after an earlier task
//! failed is a warning.
//! Each signed-out seat carries the [`Action`] a person or an agent takes before anything is
//! spent: the seat's own sign-in command, which Nika never runs.

use nika_display::render::escape_controls;
use nika_error::traits::NikaErrorCode as _;
use nika_providers::ExecutionAccessPlan;
use nika_providers::probe::ProviderProbe;
use nika_service_execution::{ChildReach, ReachedChild};
use nika_types::access::{AccessClass, HarnessRuntime};
use serde_json::{Value, json};

/// One step that clears a blocker or a warning, in the shape an agent acts on:
/// `{"kind":"sign_in","seat":"codex","command":"codex login"}`. Nika never takes it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Action {
    /// What the step is: `sign_in`.
    pub kind: &'static str,
    /// The seat it is for (its `--access` token).
    pub seat: String,
    /// The command the person types.
    pub command: String,
}

impl Action {
    /// Sign in to `seat` with its own command, when the seat has one.
    fn sign_in(seat: &HarnessRuntime) -> Option<Self> {
        Some(Self {
            kind: "sign_in",
            seat: seat.id.to_owned(),
            command: seat.sign_in?.to_owned(),
        })
    }

    /// The machine row (`check --json` and `run --json` carry the same).
    #[must_use]
    pub fn json(&self) -> Value {
        json!({ "kind": self.kind, "seat": self.seat, "command": self.command })
    }
}

/// The machine rows of `actions`.
#[must_use]
pub fn action_rows(actions: &[Action]) -> Vec<Value> {
    actions.iter().map(Action::json).collect()
}

/// What the seats of a file's children say about its run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ChildAccess {
    /// A child the run reaches on its success path, whose access is not ready here: each one
    /// blocks RUN READY.
    pub blockers: Vec<String>,
    /// A child reached only after an earlier task failed, whose access is not ready here: said
    /// before the run, never blocking it.
    pub warnings: Vec<String>,
    /// One sign-in per signed-out seat, in the order the children name them.
    pub actions: Vec<Action>,
    /// The code the first blocked child is refused with on its own (`NIKA-1800` · `NIKA-1803`).
    pub code: Option<String>,
}

impl ChildAccess {
    /// Whether no child has anything to say.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.blockers.is_empty() && self.warnings.is_empty()
    }

    /// Why a run stops before its first task (#2424): its code, and the words every lane says.
    /// `None` when no child of its main path is blocked: a fallback only warns.
    #[must_use]
    pub fn refusal(&self) -> Option<(&str, String)> {
        let code = self.code.as_deref().filter(|_| !self.blockers.is_empty())?;
        let lines: Vec<&str> = (self.blockers.iter())
            .map(|line| line.strip_prefix("access: ").unwrap_or(line))
            .collect();
        Some((
            code,
            format!(
                "{code} · {} · the run stops before its first task: nothing was sent, nothing was \
                 spent",
                lines.join("\n")
            ),
        ))
    }

    /// The machine object: what is said, and the steps that clear it.
    #[must_use]
    pub fn json(&self) -> Value {
        json!({
            "blockers": self.blockers,
            "warnings": self.warnings,
            "actions": action_rows(&self.actions),
        })
    }

    /// The run's boot-manifest field (`access_children`, one compact JSON text): what the run's
    /// prologue says before its first task, for a reader of `run --json`. `None` when no child
    /// has anything to say.
    #[must_use]
    pub fn boot_field(&self) -> Option<(&'static str, nika_types::resource::Value)> {
        if self.is_empty() {
            return None;
        }
        Some((
            "access_children",
            nika_types::resource::Value::String(self.json().to_string()),
        ))
    }
}

/// Judge each of `children` on this machine under `access_pin`. `probes` gives this machine's
/// access rows, asked once and only when a child needs them (a child that calls no model and
/// declares no route is never probed for).
#[must_use]
pub fn child_access(
    children: &[ReachedChild],
    access_pin: Option<&str>,
    probes: impl FnOnce() -> Vec<ProviderProbe>,
) -> ChildAccess {
    let judged: Vec<&ReachedChild> = (children.iter())
        .filter(|child| super::needs_access_rows(&child.workflow, access_pin))
        .collect();
    if judged.is_empty() {
        return ChildAccess::default();
    }
    let probes = probes();
    let mut out = ChildAccess::default();
    for child in judged {
        judge_child(child, access_pin, &probes, &mut out);
    }
    out
}

/// Fold one child's access verdict into `out`, when it is not ready.
fn judge_child(
    child: &ReachedChild,
    access_pin: Option<&str>,
    probes: &[ProviderProbe],
    out: &mut ChildAccess,
) {
    let wf = &child.workflow;
    let report = nika_check::check(wf);
    let plan =
        nika_service_execution::access::resolve_plan_over(wf, &report, None, access_pin, probes);
    // The model-less task its run would refuse, as the parent's own verdict reads it.
    let modelless = nika_runtime::first_unseated_modelless_task(wf, &plan)
        .or_else(|| nika_service_execution::access::first_modelless_task(wf));
    let ask = crate::seat_advice::SeatAsk::new(wf, &report, None);
    let notes = crate::own_seat::notes(&ask, &plan, probes);
    let layers = crate::models_rung::verdict_layers_noted(&plan, true, &[], modelless, &notes);
    if layers.access_ready != Some(false) {
        return;
    }
    let why = (layers.blockers.iter())
        .find_map(|blocker| blocker.strip_prefix("access: "))
        .unwrap_or("no access path on this machine");
    let actions = signed_out(&plan, probes);
    let commands: Vec<String> = (actions.iter())
        .map(|action| format!("`{}`", action.command))
        .collect();
    let fix = if commands.is_empty() {
        String::new()
    } else {
        format!(" · sign in: {}", commands.join(" · "))
    };
    // The path, the route and the reason hold the workflow files' own words (a target, a `via`):
    // every surface prints this line, so its control and format characters are written as code
    // points here, once, and an escape sequence in a file never drives a terminal.
    let line = format!("child `{}` ({}) · {why}{fix}", child.path, child.route);
    let line = escape_controls(&line);
    if child.reach == ChildReach::OnFailure {
        out.warnings.push(format!(
            "{line} · the run reaches it only after an earlier task fails, and it fails there"
        ));
    } else {
        let refused = nika_runtime::plan_refusal(&plan)
            .or_else(|| nika_runtime::modelless_refusal(wf, &plan));
        let code = refused.map_or_else(|| "NIKA-1800".to_owned(), |e| e.nika_code().to_string());
        out.code.get_or_insert(code);
        out.blockers.push(format!("access: {line}"));
    }
    for action in actions {
        if !out.actions.contains(&action) {
            out.actions.push(action);
        }
    }
}

/// The sign-in of every seat `plan` was refused on because the seat is installed but signed
/// out, as this machine's rows say: the seat the pin names, the seat each refused route names
/// (the run's, or a task's own), and each seat a refused lane rejected. An admitted plan has
/// none: a seat it passed over is not its blocker.
#[must_use]
pub fn signed_out(plan: &ExecutionAccessPlan, probes: &[ProviderProbe]) -> Vec<Action> {
    if plan.is_admitted() {
        return Vec::new();
    }
    let named = (plan.all_routes())
        .filter(|route| !route.is_admitted())
        .flat_map(|route| {
            [
                route.requirement().and_then(|r| r.via.as_deref()),
                route.seat(),
            ]
        });
    let rejected = (plan.lanes())
        .filter_map(|lane| match lane.verdict {
            nika_providers::LaneVerdict::Refused(refusal) => Some(refusal.rejected.iter()),
            _ => None,
        })
        .flatten()
        .map(|rejection| Some(rejection.access.as_str()));
    let mut out: Vec<Action> = Vec::new();
    for id in std::iter::once(plan.pin.as_deref())
        .chain(named)
        .chain(rejected)
        .flatten()
    {
        let signed_out = (probes.iter()).any(|row| {
            row.id == id
                && row.readiness.access == AccessClass::Harness
                && (row.key_present || row.product_present)
                && !row.readiness.configured
        });
        let action = HarnessRuntime::lookup(id)
            .filter(|seat| seat.needs_account && signed_out)
            .and_then(|seat| Action::sign_in(&seat));
        if let Some(action) = action.filter(|action| !out.contains(action)) {
            out.push(action);
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn parse(src: &str) -> nika_schema::raw::RawWorkflow {
        nika_schema::parse(
            src,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses")
    }

    /// Codex installed (its CLI and its ACP speaker) but signed out; Antigravity signed in.
    fn rows() -> Vec<ProviderProbe> {
        vec![
            nika_providers::probe::harness_access_probe(
                "codex".to_owned(),
                vec!["openai".to_owned()],
                true,
                false,
                true,
            ),
            nika_providers::probe::harness_access_probe(
                "antigravity".to_owned(),
                vec!["antigravity".to_owned()],
                true,
                true,
                true,
            ),
        ]
    }

    const CODEX: &str = "nika: draw-codex\nmodel: openai/gpt-6-luna\nrun:\n  access: { via: codex, protocol: acp }\ntasks:\n  draw:\n    agent: { prompt: \"draw\" }\n";
    const AGY: &str = "nika: draw-agy\nmodel: gemini/gemini-4-hydrogen\nrun:\n  access: { via: antigravity, protocol: acp }\ntasks:\n  draw:\n    agent: { prompt: \"draw\" }\n";
    const BUILTIN: &str =
        "nika: plain\ntasks:\n  stamp:\n    invoke: { tool: \"nika:date\", args: {} }\n";

    /// The fallback idiom of a parent that asks Antigravity first and Codex when it fails.
    const PARENT: &str = r#"nika: quick-draw
tasks:
  agy:
    on_error: { skip: true }
    invoke: { workflow: "./draw-agy.nika" }
  why:
    with: { e: "${{ tasks.agy.error }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.e }}", expression: "." } }
  codex:
    with: { failed: "${{ tasks.why.output }}" }
    invoke: { workflow: "./draw-codex.nika" }
  stamp:
    invoke: { workflow: "./plain.nika" }
"#;

    fn children(parent: &str) -> Vec<ReachedChild> {
        let mut read = |path: &str| match path {
            "lib/draw-codex.nika" => Ok(CODEX.to_owned()),
            "lib/draw-agy.nika" => Ok(AGY.to_owned()),
            "lib/plain.nika" => Ok(BUILTIN.to_owned()),
            _ => Err(format!("no `{path}`")),
        };
        nika_service_execution::reached_children(&parse(parent), "lib/quick-draw.nika", &mut read)
    }

    #[test]
    fn a_signed_out_fallback_seat_is_a_warning_with_its_sign_in_action() {
        let access = child_access(&children(PARENT), None, rows);
        assert!(access.blockers.is_empty(), "{access:?}");
        assert!(access.refusal().is_none(), "a fallback never stops the run");
        assert_eq!(access.warnings.len(), 1, "{access:?}");
        let warning = &access.warnings[0];
        assert!(
            warning.starts_with(
                "child `lib/draw-codex.nika` (`codex` → ./draw-codex.nika) · declared access \
                 refused · "
            ),
            "{warning}"
        );
        assert!(
            warning.contains("Codex is installed but not signed in."),
            "{warning}"
        );
        assert!(
            warning.ends_with(
                " · sign in: `codex login` · the run reaches it only after an earlier task \
                 fails, and it fails there"
            ),
            "{warning}"
        );
        assert_eq!(
            action_rows(&access.actions),
            [json!({ "kind": "sign_in", "seat": "codex", "command": "codex login" })]
        );
    }

    /// A target may hold an escape sequence, a C1 control or a bidi override, even in a folder
    /// its `..` removes from the path: every line the fold builds writes them as code points,
    /// for the terminal, the JSON and the run's prologue alike.
    #[test]
    fn a_child_line_never_carries_a_raw_control_or_format_character() {
        let parent = "nika: p\ntasks:\n  ask:\n    invoke: { workflow: \"./x\\x1b[31mRED\\x07/../\\x9bJ\\u202e-codex.nika\" }\n";
        let mut asked = Vec::new();
        let mut read = |path: &str| {
            asked.push(path.to_owned());
            Ok(CODEX.to_owned())
        };
        let children =
            nika_service_execution::reached_children(&parse(parent), "lib/p.nika", &mut read);
        assert_eq!(
            asked,
            ["lib/\u{9b}J\u{202e}-codex.nika"],
            "the `..` removes one folder"
        );
        let access = child_access(&children, None, rows);
        assert_eq!(access.blockers.len(), 1, "{access:?}");
        let blocker = &access.blockers[0];
        assert!(
            !blocker
                .chars()
                .any(|c| c.is_control() || nika_display::render::is_format_char(c)),
            "{blocker:?}"
        );
        assert!(
            blocker.starts_with(
                "access: child `lib/\\u{9b}J\\u{202e}-codex.nika` (`ask` → \
                 ./x\\u{1b}[31mRED\\u{7}/../\\u{9b}J\\u{202e}-codex.nika) · "
            ),
            "{blocker}"
        );
        let (_, field) = access.boot_field().expect("the prologue says it");
        let nika_types::resource::Value::String(text) = field else {
            panic!("the field is one JSON text");
        };
        assert!(
            !text.contains('\u{1b}') && !text.contains('\u{9b}'),
            "{text}"
        );
    }

    #[test]
    fn a_signed_out_seat_on_the_success_path_blocks_and_names_child_seat_and_reason() {
        let main = PARENT.replace("./draw-agy.nika", "./draw-codex.nika");
        let access = child_access(&children(&main), None, rows);
        assert_eq!(access.blockers.len(), 1, "{access:?}");
        let blocker = &access.blockers[0];
        assert!(
            blocker
                .starts_with("access: child `lib/draw-codex.nika` (`agy` → ./draw-codex.nika) · "),
            "the route is the strongest one, the first seat's: {blocker}"
        );
        assert!(
            blocker.contains("Codex is installed but not signed in."),
            "{blocker}"
        );
        assert!(blocker.ends_with(" · sign in: `codex login`"), "{blocker}");
        assert!(
            access.warnings.is_empty(),
            "one child, one line: {access:?}"
        );
        assert_eq!(access.actions.len(), 1);
        let (code, words) = access.refusal().expect("the run stops on it");
        assert_eq!(code, "NIKA-1800");
        assert!(
            words.starts_with("NIKA-1800 · child `lib/draw-codex.nika`"),
            "{words}"
        );
        assert!(
            words.ends_with("nothing was sent, nothing was spent"),
            "{words}"
        );
        let field = access.boot_field().expect("the run's prologue says it");
        assert_eq!(field.0, "access_children");
    }

    #[test]
    fn ready_seats_and_children_that_dial_nothing_say_nothing_and_probe_nothing() {
        let all_ready = || {
            let mut rows = rows();
            rows[0] = nika_providers::probe::harness_access_probe(
                "codex".to_owned(),
                vec!["openai".to_owned()],
                true,
                true,
                true,
            );
            rows
        };
        let access = child_access(&children(PARENT), None, all_ready);
        assert_eq!(access, ChildAccess::default());
        assert!(access.boot_field().is_none());
        let only_builtins = "nika: p\ntasks:\n  s:\n    invoke: { workflow: \"./plain.nika\" }\n";
        let access = child_access(&children(only_builtins), None, || {
            panic!("a child that dials nothing is never probed for")
        });
        assert!(access.is_empty());
    }

    /// Only a plan refused on an installed, signed-out seat carries a sign-in: an admitted plan
    /// has nothing to clear, and a seat that is not installed needs installing, not signing in.
    #[test]
    fn only_a_plan_refused_on_a_signed_out_seat_carries_a_sign_in() {
        let wf = parse(CODEX);
        let report = nika_check::check(&wf);
        let plan = |rows: &[ProviderProbe]| {
            nika_service_execution::access::resolve_plan_over(&wf, &report, None, None, rows)
        };
        let refused = plan(&rows());
        assert!(!refused.is_admitted(), "{refused:?}");
        assert_eq!(
            signed_out(&refused, &rows()),
            [Action {
                kind: "sign_in",
                seat: "codex".to_owned(),
                command: "codex login".to_owned(),
            }]
        );
        let absent = plan(&rows()[1..]);
        assert!(!absent.is_admitted(), "{absent:?}");
        assert!(signed_out(&absent, &rows()[1..]).is_empty());
        let signed_in = [nika_providers::probe::harness_access_probe(
            "codex",
            vec!["openai".to_owned()],
            true,
            true,
            true,
        )];
        let admitted = plan(&signed_in);
        assert!(admitted.is_admitted(), "{admitted:?}");
        assert!(signed_out(&admitted, &signed_in).is_empty());
    }

    /// A child whose task selects its own seat is judged on that route: Codex signed out blocks
    /// the parent with the task named and its sign-in, though the child's run selects nothing.
    #[test]
    fn a_childs_task_on_its_own_signed_out_seat_blocks_with_its_sign_in() {
        let own = "nika: draw-own\nmodel: openai/gpt-6-luna\ntasks:\n  draw:\n    agent: { \
                   prompt: \"draw\", access: { via: codex, protocol: acp } }\n";
        let parent = "nika: p\ntasks:\n  s:\n    invoke: { workflow: \"./draw-own.nika\" }\n";
        let mut read = |path: &str| match path {
            "lib/draw-own.nika" => Ok(own.to_owned()),
            _ => Err(format!("no `{path}`")),
        };
        let children =
            nika_service_execution::reached_children(&parse(parent), "lib/p.nika", &mut read);
        let access = child_access(&children, None, rows);
        assert_eq!(access.blockers.len(), 1, "{access:?}");
        let blocker = &access.blockers[0];
        assert!(
            blocker.starts_with("access: child `lib/draw-own.nika` (`s` → ./draw-own.nika) · "),
            "{blocker}"
        );
        assert!(blocker.contains("task `draw`"), "{blocker}");
        assert!(
            blocker.contains("Codex is installed but not signed in."),
            "{blocker}"
        );
        assert!(blocker.ends_with(" · sign in: `codex login`"), "{blocker}");
        assert_eq!(
            action_rows(&access.actions),
            [json!({ "kind": "sign_in", "seat": "codex", "command": "codex login" })]
        );
        let wf = parse(own);
        let report = nika_check::check(&wf);
        let signed_in = [nika_providers::probe::harness_access_probe(
            "codex",
            vec!["openai".to_owned()],
            true,
            true,
            true,
        )];
        let plan =
            nika_service_execution::access::resolve_plan_over(&wf, &report, None, None, &signed_in);
        assert!(plan.is_admitted(), "{plan:?}");
        assert!(signed_out(&plan, &signed_in).is_empty());
    }

    /// The parent's verdict carries the fold on every machine face: a blocker turns ACCESS READY
    /// and RUN READY red on a file with no model of its own, a warning does not, and the sign-in
    /// rides `verdicts.actions` beside them.
    #[test]
    fn the_parent_verdict_folds_blockers_warnings_and_actions_into_its_json() {
        let parent = "nika: p\ntasks:\n  s:\n    invoke: { workflow: \"./c.nika\" }\n";
        let audit = |access: ChildAccess| {
            let mut audit = super::super::audit_source(
                parent,
                "p.nika",
                None,
                None,
                super::super::AuditOptions::default(),
            )
            .expect("the fixture parses");
            audit.verdict.fold_children(access);
            let json = super::super::audit_json(
                &audit.wf,
                &audit.report,
                &audit.skills,
                &audit.verdict,
                super::super::Lanes::default(),
            )
            .expect("serializes");
            (audit.verdict.layers.run_ready(), json["verdicts"].clone())
        };
        let action = Action::sign_in(&HarnessRuntime::CODEX).expect("codex signs in");
        let (ready, verdicts) = audit(ChildAccess::default());
        assert_eq!(ready, Some(true));
        assert!(verdicts.get("warnings").is_none() && verdicts.get("actions").is_none());
        let warned = ChildAccess {
            warnings: vec!["child `c.nika` · signed out".to_owned()],
            actions: vec![action.clone()],
            ..ChildAccess::default()
        };
        let (ready, verdicts) = audit(warned);
        assert_eq!(ready, Some(true), "a fallback never blocks: {verdicts}");
        assert_eq!(verdicts["warnings"], json!(["child `c.nika` · signed out"]));
        assert_eq!(
            verdicts["actions"],
            json!([{ "kind": "sign_in", "seat": "codex", "command": "codex login" }])
        );
        let blocked = ChildAccess {
            blockers: vec!["access: child `c.nika` · signed out".to_owned()],
            actions: vec![action],
            ..ChildAccess::default()
        };
        let (ready, verdicts) = audit(blocked);
        assert_eq!(ready, Some(false), "{verdicts}");
        assert_eq!(verdicts["access_ready"], json!(false));
        assert_eq!(verdicts["run_ready"], json!(false));
        assert_eq!(
            verdicts["blockers"],
            json!(["access: child `c.nika` · signed out"])
        );
        assert_eq!(verdicts["actions"][0]["command"], json!("codex login"));
    }
}
