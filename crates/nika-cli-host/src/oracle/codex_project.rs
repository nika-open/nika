// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The `codex-project` hint (#2125): a run started here would open its Codex seat sessions over
//! ACP in this folder, and the seat refuses each of them.
//!
//! The seat does not open a session whose folder, or a parent up to the repository root, holds
//! a `.codex` entry: codex-acp trusts the folder a session opens in, and Codex would apply that
//! configuration outside Nika's judgment (`nika_harness::codex_project_config`). `nika run`
//! opens its seat sessions in the folder it started in, so the check judges the folder it was
//! started in with the same walk, before the run, and names the entries the run would name.
//!
//! The hint is advisory, never a refusal: the run judges again, on the folder and the
//! environment it actually has. It concerns ACP sessions only: an `agent:` task the plan seats
//! on Codex ([`nika_runtime::harness_agents`]), or an `infer:` task on the seat when the run is
//! held to `acp` (`protocol: acp`, or a named profile). The native `infer:` route (`codex exec`)
//! runs in a scratch folder of its own and ignores the project's configuration.
//!
//! Only a door that names the file and may read the filesystem composes the hint: `nika check`.

use std::path::Path;

use nika_check::CheckReport;
use nika_providers::plan::ExecutionAccessPlan;
use nika_schema::raw::{RawAction, RawWorkflow};
use nika_types::access::AccessProtocol;

/// The seat whose sessions the hint is about, as the plan and `run.access.via` name it.
const SEAT: &str = "codex";

/// The `codex-project` hint for `wf`, checked into `report` and planned as `plan`, judged on the
/// folder `launch` a run would start in: `Some` when the run would open a Codex seat session over
/// ACP and the seat would refuse a session opened in `launch`.
#[must_use]
pub fn codex_project_hint(
    wf: &RawWorkflow,
    report: &CheckReport,
    plan: &ExecutionAccessPlan,
    launch: &Path,
) -> Option<nika_check::Hint> {
    let agent =
        (nika_runtime::harness_agents(wf, report, plan).iter()).any(|(_, seat)| seat == SEAT);
    if !agent && !infer_over_acp(wf, report, plan) {
        return None;
    }
    let reason = refusal(launch)?;
    Some(nika_check::Hint::codex_project(format!(
        "a run started here (`{}`) opens its Codex seat sessions in this folder, and each would \
         be refused before its prompt: {reason}",
        launch.display()
    )))
}

/// Whether an `infer:` task rides the Codex seat over ACP: the run is held to `acp` (declared, or
/// selected by a named profile, as the run reads it), and the plan seats the task's model on
/// Codex, or the file names the seat (`run.access.via`), as [`nika_runtime::harness_agents`]
/// reads an `agent:` task's seat.
fn infer_over_acp(wf: &RawWorkflow, report: &CheckReport, plan: &ExecutionAccessPlan) -> bool {
    let Some(requirement) = nika_service_execution::access::declared_requirement(wf) else {
        return false;
    };
    if requirement.effective_protocol() != Some(AccessProtocol::Acp) {
        return false;
    }
    let declared = requirement.via.as_deref();
    (wf.tasks.iter())
        .filter(|task| matches!(task.value.action, RawAction::Infer(_)))
        .any(|task| {
            let id = &task.value.id.value;
            let model = (report.requirements.models.iter())
                .find(|req| req.tasks.contains(id))
                .map_or("", |req| req.model.as_str());
            plan.seat_for(model).or(declared) == Some(SEAT)
        })
}

/// The seat's refusal for a session opened in `launch`, judged under this process's
/// environment (the seat's own Codex home is not a project's).
#[cfg(feature = "access-harness")]
fn refusal(launch: &Path) -> Option<String> {
    let env = (std::env::vars_os())
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .collect();
    nika_harness::codex_project_config(launch, &env).err()
}

/// A build without the harness opens no seat session: there is nothing to refuse.
#[cfg(not(feature = "access-harness"))]
fn refusal(_launch: &Path) -> Option<String> {
    None
}
