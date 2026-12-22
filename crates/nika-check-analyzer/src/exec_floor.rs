// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The exec-floor finding (#605) — an argv-form `exec:` command the
//! runtime's exec floor WILL refuse is a `NIKA-SEC-001` FINDING at check,
//! not a green audit that dies at spawn.
//!
//! The predicate is [`nika_types::exec::argv_floor_refusal`] — the ONE the
//! runtime's pre-spawn refusal (`nika-exec-runner::blocklist::check_argv`)
//! judges with, so check ≡ run by construction (the
//! `net::host_in_allowlist` precedent: an L0 leaf both sides depend on).
//! This lane was born (P0-13 · 2026-07-30) as an advisory `exec-floor`
//! HINT over a hand-mirrored eval table with a textual keep-in-sync
//! ratchet — the mirror is deleted here: a duplicated predicate is the
//! drift class #605 names, and a hint cannot fail a file the run refuses
//! (the write-conflict precedent, F-P15: an error owns its repair, never
//! a hint).
//!
//! SCOPE (the honest mirror, never a lie in either direction):
//!
//! - **argv form only** — the shell form rides the joined-string
//!   blocklist, which judges the INTERPOLATED string at run time; a
//!   static claim there would predict a refusal the runtime does not
//!   apply verbatim. Silence.
//! - **literal argv only** — a `${{ }}` island in the program or any
//!   argument makes the positional parse unreliable: the runtime re-judges
//!   the resolved argv pre-spawn (`NIKA-SEC-001` there). No static claim.
//!
//! Both directions are pinned by this module's tests, and the cross-crate
//! agreement (`bash -c` · `sh -e` · the benign negative) is pinned against
//! the REAL runtime wrapper in `nika-exec-runner`'s
//! `check_and_run_agree_on_the_argv_floor`.

use nika_schema::raw::{RawAction, RawCommand, RawWorkflow};
use nika_types::exec::ArgvFloorRefusal;

/// The wire code of an argv-floor refusal (spec 05 — the same code the
/// run stamps on the `ShellError::Blocked` it would raise at spawn).
pub const EXEC_FLOOR_CODE: &str = "NIKA-SEC-001";

/// One argv-floor finding — the check-time twin of the runtime refusal.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct ExecFloorFinding {
    /// The offending task.
    pub task: String,
    /// The witness sentence (the refused program + the law it breaks).
    pub detail: String,
    /// The repair (a script file · a program the floor admits).
    pub fix: String,
}

impl ExecFloorFinding {
    /// The canonical spec code this finding stamps.
    #[must_use]
    pub fn wire_code(&self) -> &'static str {
        EXEC_FLOOR_CODE
    }
}

/// Scan every argv-form `exec:` task (and `on_finally` cleanups) for a
/// command the runtime's exec floor WILL refuse — one finding per task.
/// DAG-independent (a per-task syntactic judgment): runs even when
/// conformance fails, like the permits-fit lane.
#[must_use]
pub fn scan(wf: &RawWorkflow) -> Vec<ExecFloorFinding> {
    let mut out = Vec::new();
    for task in &wf.tasks {
        let id = task.value.id.value.as_str();
        push_exec_floor(&task.value.action, id, &mut out);
    }
    out
}

fn push_exec_floor(action: &RawAction, id: &str, out: &mut Vec<ExecFloorFinding>) {
    let RawAction::Exec(exec) = action else {
        return;
    };
    let RawCommand::Argv(parts) = &exec.command else {
        return; // the shell form rides the joined-string blocklist — no argv-floor claim
    };
    let mut elements = parts.iter().map(|p| p.value.as_str());
    let Some(program) = elements.next() else {
        return;
    };
    let args: Vec<&str> = elements.collect();
    // A `${{ }}` island anywhere makes the positional parse unreliable —
    // no static claim (the native-first precedent: a templated head makes
    // no claim; the runtime re-judges the resolved argv pre-spawn).
    if program.contains("${{") || args.iter().any(|a| a.contains("${{")) {
        return;
    }
    let Some(refusal) = nika_types::exec::argv_floor_refusal(program, &args) else {
        return;
    };
    let (detail, fix) = describe(&refusal);
    out.push(ExecFloorFinding {
        task: id.to_owned(),
        detail,
        fix,
    });
}

/// The witness + the repair, per refusal class. The fix only teaches a
/// route an author can WRITE (the N-6 law: `pre_validated` is the kernel's
/// internal wire flag, never authorable — name the script file instead).
fn describe(refusal: &ArgvFloorRefusal) -> (String, String) {
    match refusal {
        ArgvFloorRefusal::InterpreterEval { base } => (
            format!(
                "`{base}` with an inline-eval flag or subcommand is REFUSED at the exec \
                 floor (the runtime parses the argv positionally, per interpreter — this \
                 command never starts)"
            ),
            format!(
                "move the code into a script file and invoke `{base}` on the file; \
                 grant `{base}` in `permits.exec` and the script path in \
                 `permits.fs.read` (plus only the paths and effects the script needs); \
                 the script remains confined"
            ),
        ),
        ArgvFloorRefusal::DangerousProgram { base } => (
            format!(
                "program `{base}` is blocked at the exec floor (privilege escalation / \
                 system control / re-exec) — the run refuses it before spawn"
            ),
            String::from(
                "no permit opens the floor (the blocklist is always-on): call a program \
                 that is not on it",
            ),
        ),
        ArgvFloorRefusal::NetcatExec => (
            String::from(
                "`nc`/`ncat` with `-e`/`-c` (a reverse shell) is REFUSED at the exec \
                 floor — the command never starts",
            ),
            String::from("a listener needs no eval flag; a reverse shell has no workflow route"),
        ),
        ArgvFloorRefusal::DdRawDisk => (
            String::from(
                "`dd` with `if=`/`of=` (raw disk read/write) is REFUSED at the exec \
                 floor — the command never starts",
            ),
            String::from("use `nika:read`/`nika:write` under a declared fs boundary"),
        ),
        ArgvFloorRefusal::RecursiveDelete { base, target } => (
            format!(
                "`{base}` recursive delete of `{target}` is REFUSED at the exec floor: \
                 the target is absolute or leaves the working directory, and the \
                 command never starts"
            ),
            String::from(
                "name the path relative to the working directory, inside it (`cwd:` \
                 sets where the task runs), or remove one file with \
                 `nika:remove_file` under a `permits.fs.write` bound",
            ),
        ),
        // #[non_exhaustive] — a future refusal class still earns a finding;
        // the reason sentence is the one truth both surfaces quote.
        other => (other.reason(), String::from("the exec floor is always-on")),
    }
}
