// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The child workflows a run may reach through `invoke: { workflow: … }`, and how (#2424).
//!
//! A parent that holds no seat of its own still needs every seat its children ride: a child
//! whose seat is signed out fails when the run reaches it, after the tasks before it spent their
//! turns. This walk hands each child over with the route down to it and how the run reaches it,
//! read with the run's own resolution of a child's path (`resolve_logical`); a host
//! judges the child's seat on this machine and folds the answer into the parent's verdict.
//!
//! How a run reaches a call is read in the run where every task that runs succeeds, by the
//! GATE-v2 admission fold of the analyzer ([`nika_check::analyzer::settle::fold_settled`]): a
//! call that runs there is on the success path; one that does not runs only after something
//! failed (a fallback that binds `tasks.<id>.error`, an `after: { <id>: failure }`). A call
//! behind a `when:` expression may go either way: it is conditional, read as reached. A route is
//! as weak as its weakest call, and a child reached by several routes keeps the strongest. A
//! target the composition lane refuses (templated, a registry ref, absolute, unreadable, a
//! cycle) is left to that lane.

use std::collections::BTreeMap;

use nika_check::analyzer::settle::{S_SKIPPED, S_SUCCESS, fold_settled};
use nika_runtime::child::MAX_RUN_DEPTH;
use nika_schema::raw::{RawAction, RawInvokeTarget, RawWorkflow};
use nika_schema::types::WhenGate;

/// The walk reads at most this many distinct files, the composition lane's own bound.
const MAX_FILES: usize = 64;

/// How a run reaches a child workflow, read in the run where every task that runs succeeds.
/// Ordered from the strongest reach to the weakest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum ChildReach {
    /// Every call down to it runs when every task succeeds.
    Always,
    /// A call down to it waits on a `when:` the walk cannot decide (an input, an output, a
    /// status): read as reached.
    Conditional,
    /// A call down to it runs only after an earlier task failed: a fallback.
    OnFailure,
}

/// One child workflow a run may reach.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ReachedChild {
    /// The child's path, as the reader is asked for it.
    pub path: String,
    /// The calls down to it from the root: each calling task and the target it wrote
    /// (`` `draw` → ./lib/one.nika · `codex` → ./codex.nika ``).
    pub route: String,
    /// How the run reaches it, on its strongest route.
    pub reach: ChildReach,
    /// The child, parsed.
    pub workflow: RawWorkflow,
}

/// Every child workflow `wf` may reach, in path order, read through `read` from `root` (the
/// workflow's own path: a relative target resolves against the folder of the file that wrote
/// it, as the run resolves it). A child the reader cannot give or parse is not listed.
#[must_use]
pub fn reached_children(
    wf: &RawWorkflow,
    root: &str,
    read: &mut dyn FnMut(&str) -> Result<String, String>,
) -> Vec<ReachedChild> {
    let mut walk = Walk {
        read,
        parsed: BTreeMap::new(),
        found: BTreeMap::new(),
        stack: vec![root.to_owned()],
    };
    walk.calls_of(wf, root, "", ChildReach::Always);
    let Walk { parsed, found, .. } = walk;
    (found.into_iter())
        .filter_map(|(path, (reach, route))| {
            let workflow = parsed.get(&path)?.clone()?;
            Some(ReachedChild {
                path,
                route,
                reach,
                workflow,
            })
        })
        .collect()
}

/// The walk's state: the reader, every file it parsed (`None`: unreadable), every child found
/// with its strongest reach and route, and the files down to the one being read.
struct Walk<'r> {
    read: &'r mut dyn FnMut(&str) -> Result<String, String>,
    parsed: BTreeMap<String, Option<RawWorkflow>>,
    found: BTreeMap<String, (ChildReach, String)>,
    stack: Vec<String>,
}

impl Walk<'_> {
    /// Record every call of `wf` (read from `file`, reached as `reach` along `route`) and walk
    /// into each child, unless a route at least as strong already did.
    fn calls_of(&mut self, wf: &RawWorkflow, file: &str, route: &str, reach: ChildReach) {
        if self.stack.len() > usize::try_from(MAX_RUN_DEPTH).unwrap_or(usize::MAX) {
            return;
        }
        for (task, target, own) in calls(wf) {
            let Some(child) = child_path(file, target) else {
                continue;
            };
            let reach = reach.max(own);
            let known = self.found.get(&child).map(|(known, _)| *known);
            if self.stack.contains(&child) || known.is_some_and(|known| known <= reach) {
                continue;
            }
            let Some(parsed) = self.load(&child) else {
                continue;
            };
            let route = if route.is_empty() {
                format!("`{task}` → {target}")
            } else {
                format!("{route} · `{task}` → {target}")
            };
            self.found.insert(child.clone(), (reach, route.clone()));
            self.stack.push(child.clone());
            self.calls_of(&parsed, &child, &route, reach);
            self.stack.pop();
        }
    }

    /// Read and parse `path` once; `None` when the reader cannot give it, it does not parse,
    /// or the walk already read [`MAX_FILES`] files.
    fn load(&mut self, path: &str) -> Option<RawWorkflow> {
        if !self.parsed.contains_key(path) {
            if self.parsed.len() >= MAX_FILES {
                return None;
            }
            let parsed = (self.read)(path).ok().and_then(|text| {
                let id = nika_schema::FileId::new(0);
                nika_schema::parse(&text, id, nika_schema::ParseMode::Strict).ok()
            });
            self.parsed.insert(path.to_owned(), parsed);
        }
        self.parsed.get(path).cloned().flatten()
    }
}

/// The path of the child `target` names from `file`, as the run resolves it, keeping an absolute
/// parent absolute; `None` for a target the composition lane refuses.
fn child_path(file: &str, target: &str) -> Option<String> {
    if target.contains("${{") || target.starts_with("registry:") {
        return None;
    }
    let resolved = super::resolve_logical(file, target).ok()?;
    Some(if file.starts_with('/') {
        format!("/{resolved}")
    } else {
        resolved
    })
}

/// Every `invoke: { workflow: … }` call of `wf` that can run, with how the run reaches it. A
/// body the analyzer refuses is read as reaching every call (a verdict that cannot tell says
/// the strongest), and a call behind `when: false` never runs.
fn calls(wf: &RawWorkflow) -> Vec<(&str, &str, ChildReach)> {
    let gate = |n: usize| wf.tasks[n].value.when.as_ref().map(|w| &w.value);
    let world = nika_check::analyzer::analyze(wf).ok().map(|analyzed| {
        let admitted = |n: usize| match gate(n) {
            Some(WhenGate::Literal(false)) => S_SKIPPED,
            Some(WhenGate::Expr(_)) => S_SUCCESS | S_SKIPPED,
            _ => S_SUCCESS,
        };
        let tasks = wf.tasks.len();
        fold_settled(tasks, &analyzed.edges, &analyzed.topo_waves, None, admitted)
    });
    (wf.tasks.iter().enumerate())
        .filter_map(|(n, task)| {
            let RawAction::Invoke(invoke) = &task.value.action else {
                return None;
            };
            let RawInvokeTarget::Workflow(target) = &invoke.target else {
                return None;
            };
            if matches!(gate(n), Some(WhenGate::Literal(false))) {
                return None;
            }
            let reach = match world.as_ref().map(|w| w.of(n)) {
                None | Some(S_SUCCESS) => ChildReach::Always,
                Some(state) if state & S_SUCCESS == 0 => ChildReach::OnFailure,
                Some(_) => ChildReach::Conditional,
            };
            Some((task.value.id.value.as_str(), target.value.as_str(), reach))
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn parse(src: &str) -> RawWorkflow {
        nika_schema::parse(
            src,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses")
    }

    const SEAT: &str = "nika: seat\ntasks:\n  draw:\n    exec: { command: [\"true\"] }\n";

    /// The shape of a fallback: the first seat is asked, the second only when the first failed
    /// (through a task that binds its error), the third behind a `when:` on an input, and the
    /// last never.
    const ONE: &str = r#"nika: one
inputs:
  third: { type: bool, required: false, default: false }
tasks:
  first:
    on_error: { skip: true }
    invoke: { workflow: "./lib/first.nika" }
  why:
    with: { e: "${{ tasks.first.error }}" }
    invoke: { tool: "nika:jq", args: { input: "${{ with.e }}", expression: "." } }
  second:
    with: { failed: "${{ tasks.why.output }}" }
    invoke: { workflow: "./lib/second.nika" }
  third:
    when: ${{ inputs.third == true }}
    invoke: { workflow: "./lib/third.nika" }
  never:
    when: false
    invoke: { workflow: "./lib/never.nika" }
"#;

    /// Every child `root` reaches from `w/parent.nika`, over `ONE` at `w/one.nika` and a
    /// seat-shaped child under `w/lib/`, as `(path, reach, route)`.
    fn reached(root: &str) -> Vec<(String, ChildReach, String)> {
        let mut read = |path: &str| match path {
            "w/one.nika" => Ok(ONE.to_owned()),
            "w/lib/first.nika" | "w/lib/second.nika" | "w/lib/third.nika" | "w/lib/never.nika" => {
                Ok(SEAT.to_owned())
            }
            _ => Err(format!("no `{path}`")),
        };
        (reached_children(&parse(root), "w/parent.nika", &mut read).into_iter())
            .map(|child| (child.path, child.reach, child.route))
            .collect()
    }

    #[test]
    fn a_fallback_is_reached_on_failure_a_gated_call_conditionally_and_the_first_seat_always() {
        let root = "nika: parent\ntasks:\n  fan:\n    invoke: { workflow: \"./one.nika\" }\n";
        let hop = |path: &str, reach, route: &str| (path.to_owned(), reach, route.to_owned());
        assert_eq!(
            reached(root),
            [
                hop(
                    "w/lib/first.nika",
                    ChildReach::Always,
                    "`fan` → ./one.nika · `first` → ./lib/first.nika"
                ),
                hop(
                    "w/lib/second.nika",
                    ChildReach::OnFailure,
                    "`fan` → ./one.nika · `second` → ./lib/second.nika"
                ),
                hop(
                    "w/lib/third.nika",
                    ChildReach::Conditional,
                    "`fan` → ./one.nika · `third` → ./lib/third.nika"
                ),
                hop("w/one.nika", ChildReach::Always, "`fan` → ./one.nika"),
            ]
        );
    }

    /// A call made only after a failure makes everything below it a fallback, and a child
    /// reached both ways keeps its strongest route.
    #[test]
    fn a_route_is_as_weak_as_its_weakest_call_and_a_child_keeps_its_strongest_route() {
        let root = r#"nika: parent
tasks:
  main:
    invoke: { workflow: "./lib/first.nika" }
  rescue:
    after: { main: failure }
    invoke: { workflow: "./one.nika" }
"#;
        let got: BTreeMap<String, (ChildReach, String)> = (reached(root).into_iter())
            .map(|(path, reach, route)| (path, (reach, route)))
            .collect();
        let reach = |path: &str| got[path].0;
        assert_eq!(
            got["w/lib/first.nika"],
            (ChildReach::Always, "`main` → ./lib/first.nika".to_owned())
        );
        assert_eq!(reach("w/one.nika"), ChildReach::OnFailure);
        assert_eq!(reach("w/lib/second.nika"), ChildReach::OnFailure);
        assert_eq!(reach("w/lib/third.nika"), ChildReach::OnFailure);
        assert!(!got.contains_key("w/lib/never.nika"), "{got:?}");
    }

    /// A child the reader cannot give, a templated target, an absolute target and a cycle are the
    /// composition lane's: none of them is listed, and the walk ends.
    #[test]
    fn an_unreadable_templated_or_absolute_child_and_a_cycle_are_left_to_the_composition_lane() {
        let root = r#"nika: parent
inputs:
  which: { type: string, required: true }
tasks:
  gone:
    invoke: { workflow: "./gone.nika" }
  templated:
    invoke: { workflow: "${{ inputs.which }}" }
  absolute:
    invoke: { workflow: "/etc/w.nika" }
  again:
    invoke: { workflow: "./parent.nika" }
"#;
        let mut read = |path: &str| match path {
            "w/parent.nika" => Ok(root.to_owned()),
            _ => Err(format!("no `{path}`")),
        };
        assert!(reached_children(&parse(root), "w/parent.nika", &mut read).is_empty());
    }

    /// A parent named by an absolute path keeps its children absolute, so a reader of the
    /// filesystem finds them wherever the command runs.
    #[test]
    fn an_absolute_parent_keeps_its_children_absolute() {
        let root = "nika: parent\ntasks:\n  fan:\n    invoke: { workflow: \"./lib/first.nika\" }\n";
        let mut asked = Vec::new();
        let mut read = |path: &str| {
            asked.push(path.to_owned());
            Ok(SEAT.to_owned())
        };
        let got = reached_children(&parse(root), "/p/w/parent.nika", &mut read);
        assert_eq!(asked, ["/p/w/lib/first.nika"]);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].path, "/p/w/lib/first.nika");
    }
}
