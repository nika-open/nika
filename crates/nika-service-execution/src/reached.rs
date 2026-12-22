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
//! How a run reaches a call is read in the run where every task that runs succeeds
//! ([`nika_check::analyzer::status_gate::success_world`], the graph and the gates the check
//! already judges): a call that runs there is on the main path; one that does not runs only after
//! something did not succeed, a fallback, whether an edge says so (`tasks.<id>.error`, `after: {
//! <id>: failure }`) or a `when:` on a status does. What the inputs already decide is decided
//! first ([`nika_runtime::KnownValues`]), so a run does not count a child its own inputs rule
//! out. A `when:` nobody can decide keeps its call on the main path: on a doubt, a child is read
//! as reached, never as a fallback. A route is as weak as its weakest call, and a child reached by
//! several routes keeps the strongest. A target the composition lane refuses (templated, a
//! registry ref, absolute, unreadable, a cycle) is left to that lane.

use std::collections::{BTreeMap, BTreeSet};

use nika_check::analyzer::settle::S_SUCCESS;
use nika_check::analyzer::status_gate::success_world;
use nika_runtime::KnownValues;
use nika_runtime::child::MAX_RUN_DEPTH;
use nika_schema::raw::{RawAction, RawInvokeTarget, RawWorkflow};
use serde_json::Value;

/// The walk reads at most this many distinct files, the composition lane's own bound.
const MAX_FILES: usize = 64;

/// And makes at most this many visits, a file called with other values being another one.
const MAX_VISITS: usize = 4096;

/// And keeps at most this many bytes of routes and visit keys across all its visits: past them it
/// walks no further, as past the depth or the file count.
const MAX_WALK_BYTES: usize = 1 << 20;

/// How a run reaches a child workflow, read in the run where every task that runs succeeds.
/// Ordered from the strongest reach to the weakest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum ChildReach {
    /// Every call down to it runs when every task succeeds.
    Always,
    /// A call down to it waits on a `when:` nobody can decide yet (an input at check, an
    /// output), or goes over a collection that may be empty: read as reached.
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
    reached_with(wf, root, read, &KnownValues::of_file(wf), &BTreeSet::new())
}

/// [`reached_children`] of a run that binds `known`, whose tasks in `served` a journal already
/// answers: a resumed run makes none of their calls again.
pub(crate) fn reached_with(
    wf: &RawWorkflow,
    root: &str,
    read: &mut dyn FnMut(&str) -> Result<String, String>,
    known: &KnownValues,
    served: &BTreeSet<String>,
) -> Vec<ReachedChild> {
    // The root as its children are named, so a child that calls it back is the cycle it is.
    let (above, name) = plain(root);
    let mut walk = Walk {
        read,
        parsed: BTreeMap::new(),
        found: BTreeMap::new(),
        visits: BTreeSet::new(),
        kept: 0,
        stack: vec![format!("{above}{name}")],
    };
    let from = Hop {
        file: root,
        route: "",
        reach: ChildReach::Always,
        known,
    };
    walk.calls_of(wf, &from, served);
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

/// Where the walk stands: the file being read, the route down to it, how it is reached and what
/// is known of its inputs.
struct Hop<'a> {
    file: &'a str,
    route: &'a str,
    reach: ChildReach,
    known: &'a KnownValues,
}

/// The walk's state: the reader, every file it parsed (`None`: unreadable), every child found
/// with its strongest reach and route, and the files down to the one being read.
struct Walk<'r> {
    read: &'r mut dyn FnMut(&str) -> Result<String, String>,
    parsed: BTreeMap<String, Option<RawWorkflow>>,
    found: BTreeMap<String, (ChildReach, String)>,
    visits: BTreeSet<(String, ChildReach, String)>,
    kept: usize,
    stack: Vec<String>,
}

impl Walk<'_> {
    /// Record every call of `wf` but those of the tasks `served`, and walk into each child
    /// unless the same file was already read as reached, with the same values known.
    fn calls_of(&mut self, wf: &RawWorkflow, from: &Hop<'_>, served: &BTreeSet<String>) {
        if self.stack.len() > usize::try_from(MAX_RUN_DEPTH).unwrap_or(usize::MAX) {
            return;
        }
        for call in calls(wf, from.known) {
            let Some(child) = child_path(from.file, call.target) else {
                continue;
            };
            if served.contains(call.task) || self.stack.contains(&child) {
                continue;
            }
            let Some(parsed) = self.load(&child) else {
                continue;
            };
            let reach = from.reach.max(call.reach);
            let known = from.known.of_call(&parsed, call.args);
            let route = if from.route.is_empty() {
                format!("`{}` → {}", call.task, call.target)
            } else {
                format!("{} · `{}` → {}", from.route, call.task, call.target)
            };
            let key = known.key();
            let cost = child.len() + route.len() + key.len();
            if self.visits.len() >= MAX_VISITS || self.kept.saturating_add(cost) > MAX_WALK_BYTES {
                return;
            }
            if !self.visits.insert((child.clone(), reach, key)) {
                continue;
            }
            self.kept += cost;
            let stronger = (self.found.get(&child)).is_none_or(|(known, _)| reach < *known);
            if stronger {
                self.found.insert(child.clone(), (reach, route.clone()));
            }
            self.stack.push(child.clone());
            let next = Hop {
                file: &child,
                route: &route,
                reach,
                known: &known,
            };
            self.calls_of(&parsed, &next, &BTreeSet::new());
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
    let (above, file) = plain(file);
    let resolved = super::resolve_logical(&file, target).ok()?;
    Some(format!("{above}{resolved}"))
}

/// `path` with its `.` and `..` read out, as the composition lane names a file, and what stays
/// in front of it: `/` of an absolute path, one `../` per folder above the reader's own.
/// `resolve_logical` drops a `..` of the parent, so `../flows/parent.nika` would lose its
/// children.
fn plain(path: &str) -> (String, String) {
    let mut above = String::from(if path.starts_with('/') { "/" } else { "" });
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() && above != "/" {
                    above.push_str("../");
                }
            }
            part => parts.push(part),
        }
    }
    (above, parts.join("/"))
}

/// One `invoke: { workflow: … }` call that can run, and how the run reaches it.
struct Call<'w> {
    task: &'w str,
    target: &'w str,
    args: Option<&'w Value>,
    reach: ChildReach,
}

/// Every child call of `wf` that can run under what is `known`. A body the analyzer refuses is
/// read as reaching every call (a verdict that cannot tell says the strongest), and a call whose
/// `when:` is already known closed never runs.
fn calls<'w>(wf: &'w RawWorkflow, known: &KnownValues) -> Vec<Call<'w>> {
    let decided = |n: usize| wf.tasks.get(n).and_then(|task| known.gate(&task.value));
    let world = nika_check::analyzer::analyze(wf)
        .ok()
        .map(|analyzed| success_world(wf, &analyzed.edges, &analyzed.topo_waves, &decided));
    (wf.tasks.iter().enumerate())
        .filter_map(|(n, task)| {
            let RawAction::Invoke(invoke) = &task.value.action else {
                return None;
            };
            let RawInvokeTarget::Workflow(target) = &invoke.target else {
                return None;
            };
            if decided(n) == Some(false) {
                return None;
            }
            let reach = match world.as_ref().map(|w| w.of(n)) {
                None | Some(S_SUCCESS) => ChildReach::Always,
                Some(state) if state & S_SUCCESS == 0 => ChildReach::OnFailure,
                Some(_) => ChildReach::Conditional,
            };
            Some(Call {
                task: task.value.id.value.as_str(),
                target: target.value.as_str(),
                args: invoke.args.as_ref().map(|args| &args.value),
                reach,
            })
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
  third: { type: bool, required: true }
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

    fn read_fixture(path: &str) -> Result<String, String> {
        match path {
            "w/one.nika" => Ok(ONE.to_owned()),
            "w/lib/first.nika" | "w/lib/second.nika" | "w/lib/third.nika" | "w/lib/never.nika" => {
                Ok(SEAT.to_owned())
            }
            _ => Err(format!("no `{path}`")),
        }
    }

    /// Every child `root` reaches from `w/parent.nika`, over `ONE` at `w/one.nika` and a
    /// seat-shaped child under `w/lib/`, as `(path, reach, route)`.
    fn reached(root: &str) -> Vec<(String, ChildReach, String)> {
        (reached_children(&parse(root), "w/parent.nika", &mut read_fixture).into_iter())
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

    /// A parent called from another folder keeps its children, each named from the caller's
    /// folder, and one that calls the parent back is still a cycle.
    #[test]
    fn a_parent_named_through_a_folder_above_keeps_its_children() {
        let root = "nika: parent\ntasks:\n  fan:\n    invoke: { workflow: \"./lib/first.nika\" }\n";
        let back = "nika: first\ntasks:\n  again:\n    invoke: { workflow: \"../parent.nika\" }\n";
        for (parent, child) in [
            ("../flows/parent.nika", "../flows/lib/first.nika"),
            ("../../parent.nika", "../../lib/first.nika"),
            ("/a/b/../flows/parent.nika", "/a/flows/lib/first.nika"),
            ("./b/../flows/parent.nika", "flows/lib/first.nika"),
        ] {
            let mut asked = Vec::new();
            let mut read = |path: &str| {
                asked.push(path.to_owned());
                Ok(back.to_owned())
            };
            let got = reached_children(&parse(root), parent, &mut read);
            let paths: Vec<&str> = got.iter().map(|found| found.path.as_str()).collect();
            assert_eq!(paths, [child], "{parent}");
            assert_eq!(asked, [child], "{parent}");
        }
    }

    /// A child only one input picks: a check cannot rule it out, a run whose inputs do, through
    /// the arguments of a call too, never counts it, and a resumed run skips what it has.
    #[test]
    fn a_run_does_not_count_a_child_its_inputs_or_its_journal_rule_out() {
        let root = r#"nika: parent
inputs:
  third: { type: bool, required: true }
tasks:
  fan:
    invoke: { workflow: "./one.nika", args: { third: "${{ inputs.third }}" } }
  other:
    when: ${{ inputs.third == true }}
    invoke: { workflow: "./lib/second.nika" }
"#;
        let wf = parse(root);
        let paths = |known: &KnownValues, served: &[&str]| -> Vec<(String, ChildReach)> {
            let served = served.iter().map(|id| (*id).to_owned()).collect();
            (reached_with(&wf, "w/parent.nika", &mut read_fixture, known, &served).into_iter())
                .map(|child| (child.path, child.reach))
                .collect()
        };
        let hop = |path: &str, reach| (path.to_owned(), reach);
        let run = |third: bool| {
            KnownValues::of_run(&wf, &BTreeMap::from([("third".to_owned(), third.into())]))
        };
        let first = hop("w/lib/first.nika", ChildReach::Always);
        let one = hop("w/one.nika", ChildReach::Always);
        assert_eq!(
            paths(&KnownValues::of_file(&wf), &[]),
            [
                first.clone(),
                hop("w/lib/second.nika", ChildReach::Conditional),
                hop("w/lib/third.nika", ChildReach::Conditional),
                one.clone(),
            ]
        );
        assert_eq!(
            paths(&run(false), &[]),
            [
                first.clone(),
                hop("w/lib/second.nika", ChildReach::OnFailure),
                one.clone(),
            ]
        );
        assert_eq!(
            paths(&run(true), &["other"]),
            [
                first,
                hop("w/lib/second.nika", ChildReach::OnFailure),
                hop("w/lib/third.nika", ChildReach::Always),
                one,
            ]
        );
    }

    /// A fallback written as a `when:` on the first seat's status is one, as the edge form is.
    #[test]
    fn a_when_on_a_failed_status_is_a_fallback() {
        let root = r#"nika: parent
tasks:
  main:
    on_error: { skip: true }
    invoke: { workflow: "./lib/first.nika" }
  rescue:
    with: { s: "${{ tasks.main.status }}" }
    when: ${{ with.s != 'success' }}
    invoke: { workflow: "./lib/second.nika" }
"#;
        let got: Vec<_> = (reached(root).into_iter())
            .map(|(path, reach, _)| (path, reach))
            .collect();
        assert_eq!(
            got,
            [
                ("w/lib/first.nika".to_owned(), ChildReach::Always),
                ("w/lib/second.nika".to_owned(), ChildReach::OnFailure),
            ]
        );
    }

    /// An argument that doubles its input at every call, through two levels of invoke with a
    /// fan-out of 32 calls at each, stays bounded: the walk ends at once, the value is kept while
    /// it fits and dropped once it does not, and the child it cannot decide stays on the main path.
    #[test]
    fn an_amplifying_argument_through_two_levels_of_invoke_stays_bounded() {
        use std::fmt::Write as _;
        let twice = "${{ inputs.v }}${{ inputs.v }}";
        let calls = |to: &str| -> String {
            let mut out = String::new();
            for n in 0..32 {
                let _ = write!(
                    out,
                    "  c{n}:\n    invoke: {{ workflow: \"{to}\", args: {{ v: \"{twice}\" }} }}\n"
                );
            }
            out
        };
        let head = "inputs:\n  v: { type: string, required: true }\ntasks:\n";
        let (one, two) = (
            format!("nika: one\n{head}{}", calls("./two.nika")),
            format!("nika: two\n{head}{}", calls("./leaf.nika")),
        );
        let leaf = format!(
            "nika: leaf\n{head}  seat:\n    when: ${{{{ inputs.v == 'codex' }}}}\n    invoke: {{ workflow: \"./seat.nika\" }}\n"
        );
        let mut read = |path: &str| match path {
            "w/one.nika" => Ok(one.clone()),
            "w/two.nika" => Ok(two.clone()),
            "w/leaf.nika" => Ok(leaf.clone()),
            "w/seat.nika" => Ok(SEAT.to_owned()),
            _ => Err(format!("no `{path}`")),
        };
        let wf = parse(&format!("nika: parent\n{head}{}", calls("./one.nika")));
        // Kept at the first level (about 600 bytes), past the cap at the second (about 1,200).
        let input = "x".repeat(300);
        let known = KnownValues::of_run(&wf, &BTreeMap::from([("v".to_owned(), input.into())]));
        let started = std::time::Instant::now();
        let got = reached_with(&wf, "w/parent.nika", &mut read, &known, &BTreeSet::new());
        let spent = started.elapsed();
        assert!(spent < std::time::Duration::from_secs(5), "{spent:?}");
        let paths: Vec<&str> = got.iter().map(|child| child.path.as_str()).collect();
        assert_eq!(
            paths,
            ["w/leaf.nika", "w/one.nika", "w/seat.nika", "w/two.nika"]
        );
        let seat = &got[2];
        assert_eq!(
            seat.reach,
            ChildReach::Conditional,
            "the value was not kept, so not decided"
        );
    }
}
