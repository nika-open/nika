// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a run would refuse for where a path leads on this disk, said before it starts.
//!
//! The check reads no disk: a link on the way of a granted path, or a parent and a child that
//! spell one folder two ways, is settled where the run opens the file. A door that names the
//! folder a run would start in asks here, over the root and every child workflow it calls, with
//! the judgment the run makes. The answer is advice: the disk may change before the run, by one
//! of its own tasks included.

use std::path::Path;

use nika_cap::{FileGrants, FsPermits, Lineage, Permits};
use nika_check::Hint;
use nika_exec_runner::sandbox_spec::{
    boundary_under, grants_held_by, grants_on_disk, refused_place, spec_of_called,
};
use nika_runtime::child::MAX_RUN_DEPTH;
use nika_schema::raw::{RawAction, RawInvokeTarget, RawWorkflow};

/// The walk judges at most this many calls: past them a run says it itself.
const MAX_CALLS: usize = 256;

/// What the disk says of the file grants of a workflow, before a run.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct Places {
    /// One `permits` hint for each file a task names, and for the programs of each file with an
    /// `exec:` task, that a run would refuse for the place a grant or a path leads to.
    pub hints: Vec<Hint>,
    /// The file grants of the workflow itself that a path or a program needs on this disk
    /// although nothing in the body spells them, those a called workflow needs included. A scan
    /// for unused grants never names one of them.
    pub in_use: FsPermits,
}

/// What a run of `wf` started in `root` finds where its grants and its paths lead. The children
/// are read through `read`, from `logical`, the path of `wf`; the hints on a child stand on the
/// root's own calling task. A path the names alone refuse is the check's to say, and none is said
/// twice.
#[must_use]
pub fn places_of(
    wf: &RawWorkflow,
    logical: &str,
    root: &Path,
    read: &mut dyn FnMut(&str) -> Result<String, String>,
) -> Places {
    let home = crate::operator_home().map(|home| home.path().display().to_string());
    places_under(wf, logical, (root, home.as_deref()), read)
}

/// [`places_of`] for the home folder `home`.
fn places_under(
    wf: &RawWorkflow,
    logical: &str,
    (root, home): (&Path, Option<&str>),
    read: &mut dyn FnMut(&str) -> Result<String, String>,
) -> Places {
    let mut walk = Walk {
        root,
        home,
        read,
        calls: 0,
        found: Places::default(),
    };
    walk.file(wf, logical, &[], None);
    walk.found
}

struct Walk<'a> {
    root: &'a Path,
    home: Option<&'a str>,
    read: &'a mut dyn FnMut(&str) -> Result<String, String>,
    calls: usize,
    found: Places,
}

impl Walk<'_> {
    /// Judge `wf`, the file `name`, under the files that call it, then each file it calls. `at` is
    /// the root's task the call goes through.
    fn file(&mut self, wf: &RawWorkflow, name: &str, callers: &[FileGrants], at: Option<&str>) {
        let own = (wf.permits.as_ref()).map(|permits| permits.value.clone());
        let lineage = Lineage::new(
            FileGrants::new(name, own.unwrap_or_default()),
            callers.to_vec(),
        );
        self.programs(wf, &lineage, at);
        for need in nika_check::file_needs(wf) {
            let settled = std::iter::once(&lineage.own)
                .chain(&lineage.callers)
                .any(|file| (file.permits).names_hold(&need.path, need.written) == Some(false));
            if settled || runs_program(wf, &need.task) {
                continue;
            }
            let asked = (need.path.as_str(), need.written);
            let used = grants_on_disk(checked(&lineage), asked, self.root, self.home);
            let in_use = &mut self.found.in_use;
            if need.written {
                in_use.write.extend(used);
            } else {
                in_use.read.extend(used);
            }
            if let Some(said) = refused_place(&lineage, asked, self.root, self.home)
                .or_else(|| self.renamed(&need, &lineage))
            {
                // A state folder's own law has its own code, which a run says.
                let code = !nika_cap::names_state_folder(&need.path);
                self.say(at.unwrap_or(&need.task), &said, code);
            }
        }
        self.children(wf, name, &lineage, at);
    }

    /// What a run says of an image for a seat that every file grants, one of them by another name:
    /// the image is judged by the names of the boundary they share.
    fn renamed(&self, need: &nika_check::FileNeed, lineage: &Lineage) -> Option<String> {
        if !need.by_name {
            return None;
        }
        let own = &lineage.own.permits;
        let met = boundary_under(own, &lineage.callers, self.root, self.home);
        let file = (std::iter::once(&lineage.own).chain(&lineage.callers))
            .find(|file| !file.permits.allows_path(&need.path, false))
            .filter(|_| !met.allows_path(&need.path, false))?;
        Some(format!(
            "`{}` is an image for a seat, judged by the names of the grants, and `{}` names that \
             place another way in `permits.fs.read` · write the grant there as the task writes the \
             path",
            need.path, file.file
        ))
    }

    /// The jail of the file's programs, which opens the place every file grant leads to.
    fn programs(&mut self, wf: &RawWorkflow, lineage: &Lineage, at: Option<&str>) {
        let program = (wf.tasks.iter())
            .find(|task| matches!(task.value.action, RawAction::Exec(_)))
            .map(|task| task.value.id.value.as_str());
        let Some(program) = program else {
            return;
        };
        let own = &lineage.own.permits;
        let met = boundary_under(own, &lineage.callers, self.root, self.home);
        if !lineage.callers.is_empty() {
            let held = grants_held_by(checked(lineage), &met, self.root, self.home);
            self.found.in_use.read.extend(held.read);
            self.found.in_use.write.extend(held.write);
        }
        if let Err(refused) = spec_of_called(&met, self.root, self.home, Some(lineage)) {
            let said = format!("no program starts · {}", refused.said);
            self.say(at.unwrap_or(program), &said, true);
        }
    }

    fn children(&mut self, wf: &RawWorkflow, name: &str, lineage: &Lineage, at: Option<&str>) {
        let depth = u32::try_from(lineage.callers.len()).unwrap_or(u32::MAX);
        if depth >= MAX_RUN_DEPTH {
            return;
        }
        let mut callers = lineage.callers.clone();
        callers.push(lineage.own.clone());
        for task in &wf.tasks {
            let RawAction::Invoke(call) = &task.value.action else {
                continue;
            };
            let RawInvokeTarget::Workflow(target) = &call.target else {
                continue;
            };
            let Some(path) = beside(name, &target.value) else {
                continue;
            };
            self.calls += 1;
            if self.calls > MAX_CALLS || callers.iter().any(|file| file.file == path) {
                continue;
            }
            // A child nobody can read or parse is the composition check's to refuse.
            let parsed = (self.read)(&path).ok().and_then(|text| {
                let (file, mode) = (nika_schema::FileId::new(0), nika_schema::ParseMode::Strict);
                nika_schema::parse(&text, file, mode).ok()
            });
            if let Some(child) = parsed {
                self.file(&child, &path, &callers, at.or(Some(&task.value.id.value)));
            }
        }
    }

    /// The hint `said` on `task`; `by_grants` when it is the grants that refuse (`NIKA-SEC-004`).
    fn say(&mut self, task: &str, said: &str, by_grants: bool) {
        let code = if by_grants { " (NIKA-SEC-004)" } else { "" };
        let advice = format!("a run started here refuses this{code}: {said}");
        let hint = Hint::permits(task, advice);
        if !self.found.hints.contains(&hint) {
            self.found.hints.push(hint);
        }
    }
}

/// The grants of the checked file itself: the first above the others, or the only one.
fn checked(lineage: &Lineage) -> &Permits {
    &lineage.callers.first().unwrap_or(&lineage.own).permits
}

/// Whether the task `id` of `wf` runs a program, whose files its jail opens.
fn runs_program(wf: &RawWorkflow, id: &str) -> bool {
    (wf.tasks.iter())
        .any(|task| task.value.id.value == id && matches!(task.value.action, RawAction::Exec(_)))
}

/// The child `target` names from the folder of the file `from`, spelled as `from` is.
fn beside(from: &str, target: &str) -> Option<String> {
    if target.starts_with('/') || target.contains("${{") || target.starts_with("registry:") {
        return None;
    }
    let folder = from.rsplit_once('/').map_or("", |(folder, _)| folder);
    let absolute = from.starts_with('/');
    let path = if folder.is_empty() && !absolute {
        target.to_owned()
    } else {
        format!("{folder}/{target}")
    };
    let plain = nika_cap::lexically_normalize(&path);
    Some(plain.strip_prefix("./").unwrap_or(&plain).to_owned())
}

#[cfg(test)]
#[cfg(unix)]
mod tests;
