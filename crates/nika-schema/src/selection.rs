// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Which access selection serves a task — the ONE answer (spec 01 §run · A
//! task's own route).
//!
//! An `infer:` or `agent:` task's `access:` takes the place of `run.access`
//! WHOLE: a key it leaves out is absent, never read from the run's. Its
//! `reasoning:` replaces `run.reasoning` the same way, and a task that writes
//! its own `access:` and no `reasoning:` asks for no effort, because the run's
//! is another route's native value. A task that writes neither is served by the
//! run's selection; a verb that calls no model by none.
//!
//! The check, the access plan, the run and the resume identity read this module
//! and derive nothing of their own. A `via:` an input picks has two readings:
//!
//! - [`Selection::requirement`] renders it over the run's inputs (the caller's
//!   value before the declared default) and is what a run executes;
//! - [`Selection::candidates`] lists one requirement per member of the closed
//!   choice, « as if it were written there », and is what `nika check` judges
//!   when no caller has picked yet.
//!
//! A selection may also list the alternatives that take its place when it serves nothing (its
//! `fallback:` list): [`Selection::alternatives`] gives each as a route of its own with the
//! model it names, and [`Selection::routes`] every route a check judges as if it were the
//! selection.

use std::collections::BTreeMap;

use nika_types::access::{AccessRequirement, SelectionSite};
use serde_json::Value;

use crate::raw::{RawAction, RawTask, RawWorkflow};
use crate::types::{AccessVia, RunAccess, RunReasoning, VarDecl};

/// The selection that serves one task, or the run's own ([`Selection::of_run`]).
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct Selection<'w> {
    access: Option<&'w RunAccess>,
    effort: Option<&'w str>,
    access_site: SelectionSite,
    effort_site: SelectionSite,
    wf: &'w RawWorkflow,
}

/// A `via:` whose input gives no route: the run has no value for it, or one the file's choice
/// does not offer. A run refuses it before any task; it never falls back to another route
/// (`NIKA-1800`, no access path).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, miette::Diagnostic)]
#[non_exhaustive]
pub enum UnpickedRoute {
    /// Neither the caller nor a default gives the input a value.
    #[error("`{field}` reads `inputs.{input}`, which has no value")]
    Unbound {
        /// The field as the file names it (`run.access.via` · `agent.access.via`).
        field: String,
        /// The input it reads.
        input: String,
    },
    /// The value is not a member of the choice the file declares.
    #[error(
        "`{field}` reads `inputs.{input}`, and {value} is not a route the file offers ({offered})"
    )]
    NotOffered {
        /// The field as the file names it.
        field: String,
        /// The input it reads.
        input: String,
        /// The value given, as JSON.
        value: String,
        /// The members of the choice, joined.
        offered: String,
    },
}

impl nika_error::traits::NikaErrorCode for UnpickedRoute {
    fn nika_code(&self) -> nika_error::codes::NikaCode {
        nika_error::codes::NIKA_1800
    }
}

impl<'w> Selection<'w> {
    /// The selection that serves `task` of `wf`. `None` for `exec:` and `invoke:`, which call no
    /// model (a child workflow reads its own file's). A model task always has one, which may
    /// declare nothing ([`Self::is_declared`]).
    #[must_use]
    pub fn of_task(wf: &'w RawWorkflow, task: &'w RawTask) -> Option<Self> {
        let site = match &task.action {
            RawAction::Infer(_) => SelectionSite::Infer,
            RawAction::Agent(_) => SelectionSite::Agent,
            RawAction::Exec(_) | RawAction::Invoke(_) => return None,
        };
        let run = Self::of_run(wf);
        let own_effort = (task.action.own_reasoning()).map(|r| r.effort.as_deref());
        Some(match (task.action.own_access(), own_effort) {
            (Some(access), effort) => Self {
                access: Some(&access.value),
                effort: effort.flatten(),
                access_site: site,
                effort_site: site,
                wf,
            },
            (None, Some(effort)) => Self {
                effort,
                effort_site: site,
                ..run
            },
            (None, None) => run,
        })
    }

    /// The run's own selection, as it serves every model task that writes none. Whether it
    /// serves any is the tasks' answer ([`Self::of_task`]).
    #[must_use]
    pub fn of_run(wf: &'w RawWorkflow) -> Self {
        let decl = wf.run.as_ref().map(|run| &run.value);
        Self {
            access: decl.and_then(|decl| decl.access.as_ref()),
            effort: decl
                .and_then(|decl| decl.reasoning.as_ref())
                .and_then(|r: &RunReasoning| r.effort.as_deref()),
            access_site: SelectionSite::Run,
            effort_site: SelectionSite::Run,
            wf,
        }
    }

    /// Whether the file selects anything for this task.
    #[must_use]
    pub const fn is_declared(&self) -> bool {
        self.access.is_some() || self.effort.is_some()
    }

    /// Whether the task selects its own ROUTE (`access:` beside its model): such a task is
    /// judged on its own, apart from the tasks the run's selection serves. A task that writes
    /// `reasoning:` alone keeps the run's route ([`Self::own_effort`]).
    #[must_use]
    pub const fn is_own(&self) -> bool {
        !matches!(self.access_site, SelectionSite::Run)
    }

    /// The effort a task asks of the RUN's route, with the block that wrote it, when it writes
    /// `reasoning:` and no `access:`: it rides the route the run's tasks ride and asks it for
    /// its own effort (`None` inside: no effort at all). `None` for every other selection.
    #[must_use]
    pub const fn own_effort(&self) -> Option<(Option<&'w str>, SelectionSite)> {
        match (self.access_site, self.effort_site) {
            (SelectionSite::Run, SelectionSite::Run) => None,
            (SelectionSite::Run, site) => Some((self.effort, site)),
            _ => None,
        }
    }

    /// Whether the task writes any part of its selection: its own route, or its own effort on
    /// the run's.
    #[must_use]
    pub const fn asks_its_own(&self) -> bool {
        self.is_own() || self.own_effort().is_some()
    }

    /// The input whose value picks the route, when `via:` reads one.
    #[must_use]
    pub fn input(&self) -> Option<&'w str> {
        self.access?.via.as_ref()?.input()
    }

    /// What the task asks of its route, the input its `via:` reads rendered over `inputs` (the
    /// values the caller gives) and then its declared default. `None` when nothing is declared:
    /// the engine's own resolution.
    ///
    /// # Errors
    /// [`UnpickedRoute`] when the input gives no route the file offers.
    pub fn requirement(
        &self,
        inputs: &BTreeMap<String, Value>,
    ) -> Result<Option<AccessRequirement>, UnpickedRoute> {
        let Some(name) = self.input() else {
            let via = self.access.and_then(|access| access.via.as_ref());
            return Ok(self.asking(via.and_then(AccessVia::route).map(str::to_owned)));
        };
        let field = format!("{}.access.via", self.access_site);
        let input = name.to_owned();
        let Some(value) = inputs.get(name).or_else(|| self.declared_default(name)) else {
            return Err(UnpickedRoute::Unbound { field, input });
        };
        let offered = self.members(name);
        match value.as_str().filter(|picked| offered.contains(picked)) {
            Some(picked) => Ok(self.asking(Some(picked.to_owned()))),
            None => Err(UnpickedRoute::NotOffered {
                field,
                input,
                value: value.to_string(),
                offered: offered.join(" · "),
            }),
        }
    }

    /// Every requirement a run can have here: the one a literal states, or one per member of the
    /// choice, in the file's order. Empty when nothing is declared, and for a choice over an
    /// input the file does not declare (the reference scan refuses that file).
    #[must_use]
    pub fn candidates(&self) -> Vec<AccessRequirement> {
        match self.input() {
            Some(name) => (self.members(name).into_iter())
                .filter_map(|member| self.asking(Some(member.to_owned())))
                .collect(),
            None => (self.requirement(&BTreeMap::new()).ok().flatten())
                .into_iter()
                .collect(),
        }
    }

    /// The alternatives of the selection's `fallback:` list, in order (spec 01 §run · Declared
    /// alternatives): each as the route it asks, written in the selection's block, and the
    /// model it names (`None`: the task's own). Empty when the file declares none.
    #[must_use]
    pub fn alternatives(&self) -> Vec<(AccessRequirement, Option<&'w str>)> {
        let Some(access) = self.access else {
            return Vec::new();
        };
        (access.alternatives.iter().enumerate())
            .map(|(at, alt)| (alt.requirement(self.access_site, at), alt.model.as_deref()))
            .collect()
    }

    /// Every route a check judges for this task « as if it were the selection »: each candidate
    /// ([`Self::candidates`]), then each alternative of its `fallback:` list. A run takes one at
    /// a time, in that order.
    #[must_use]
    pub fn routes(&self) -> Vec<AccessRequirement> {
        let mut routes = self.candidates();
        routes.extend(self.alternatives().into_iter().map(|(route, _)| route));
        routes
    }

    /// The declared selection over the route `via`.
    fn asking(&self, via: Option<String>) -> Option<AccessRequirement> {
        self.is_declared().then(|| {
            (self.access)
                .map_or_else(AccessRequirement::new, |access| access.requirement(via))
                .with_effort(self.effort.map(str::to_owned))
                .written_in(self.access_site, self.effort_site)
        })
    }

    /// The route ids the input `name` offers, as its closed choice lists them.
    fn members(&self, name: &str) -> Vec<&'w str> {
        let Some(VarDecl::Typed { r#type, .. }) = self.declaration(name) else {
            return Vec::new();
        };
        (r#type.value.get("enum").and_then(Value::as_array))
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect()
    }

    fn declared_default(&self, name: &str) -> Option<&'w Value> {
        match self.declaration(name)? {
            VarDecl::Untyped(value) => Some(value),
            VarDecl::Typed { default, .. } => default.as_ref(),
        }
    }

    fn declaration(&self, name: &str) -> Option<&'w VarDecl> {
        (self.wf.inputs.iter())
            .find(|(key, _)| key.value == name)
            .map(|(_, declared)| declared)
    }
}

/// What the task `task` of `wf` asks of its route in a run whose caller gave `inputs`: its own
/// selection whole, else the run's ([`Selection`]). `Ok(None)` for a task that calls no model
/// and for one the file selects nothing for.
///
/// # Errors
/// [`UnpickedRoute`] when the input its `via:` reads gives no route the file offers.
pub fn task_requirement(
    wf: &RawWorkflow,
    task: &RawTask,
    inputs: &BTreeMap<String, Value>,
) -> Result<Option<AccessRequirement>, UnpickedRoute> {
    Selection::of_task(wf, task).map_or(Ok(None), |selection| selection.requirement(inputs))
}

/// Every route a declared selection of the file can take for `task`, as [`Selection::candidates`]
/// lists them.
#[must_use]
pub fn task_candidates(wf: &RawWorkflow, task: &RawTask) -> Vec<AccessRequirement> {
    Selection::of_task(wf, task).map_or_else(Vec::new, |selection| selection.candidates())
}

/// Every route a check judges for `task`, its alternatives included ([`Selection::routes`]).
#[must_use]
pub fn task_routes(wf: &RawWorkflow, task: &RawTask) -> Vec<AccessRequirement> {
    Selection::of_task(wf, task).map_or_else(Vec::new, |selection| selection.routes())
}

#[cfg(test)]
mod tests;
