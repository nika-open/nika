// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The FROZEN execution-access plan (One Door · wave 1) — the route of every
//! model task resolved ONCE at composition, then CONSUMED, never re-derived:
//! the runtime seats from it and routes each task by its lane, the human
//! announce projects it, the boot manifest records it, the task terminal
//! stamps the lane that actually served.
//!
//! Before this module the same question was answered five times on one
//! run path (check · boot manifest · admission · announce · dispatch),
//! and the harness seat was gated on `--access` being TYPED — so an
//! unpinned run announced `→ codex (harness)` and then dialed the
//! provider API with whatever key sat in the environment. The law this
//! module makes structural: **resolve once · execute that exact plan
//! or refuse before task 1**. Run time may re-verify liveness; it never
//! re-plans (`nika_types::access::RejectionLayer::Liveness`).
//!
//! The plan answers for a TASK, never for a model: a task may select its own
//! route beside its `model:` (spec 01 §A task's own route), so two tasks on
//! one model can ride two routes, and « which seat serves this model » has no
//! one answer. [`ExecutionAccessPlan::task`] gives the one route of a task, a
//! [`RoutePlan`], and only a route can be asked about a model. Nothing on the
//! plan itself takes a model name: the rows it lists ([`PlanLane`]) are for a
//! reader to show, each saying which task it is for.

use std::collections::{BTreeMap, BTreeSet};

use nika_types::access::{AccessClass, AccessPlan, AccessRequirement};

use crate::probe::ProviderProbe;
use crate::resolve_access::{AccessRefusal, PinRefusal, VerbNeeds};

mod declared;
mod route;
mod walk;
pub use route::{LaneVerdict, ModelNeed, ResolvedLane, RoutePlan};
pub use walk::RouteWalk;

/// What one route is asked: the models and verbs of the tasks it serves, and the selection they
/// share. [`ExecutionAccessPlan::resolve`] judges it over this machine's rows.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RouteAsk {
    needs: Vec<ModelNeed>,
    verbs: VerbNeeds,
    asked: Asked,
    riders: Vec<Rider>,
    offered: std::collections::BTreeSet<String>,
    alternatives: Vec<(AccessRequirement, Option<String>)>,
}

/// A task that rides a route with an effort of its own ([`RouteAsk::ridden_by`]).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Rider {
    task: String,
    needs: Vec<ModelNeed>,
    verbs: VerbNeeds,
    effort: Option<String>,
    site: nika_types::access::SelectionSite,
}

/// The selection a [`RouteAsk`] carries.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Asked {
    /// The file selects nothing: the engine's own resolution.
    Nothing,
    /// One requirement, a literal's or the one an input picked.
    Exactly(Box<AccessRequirement>),
    /// An input picks the route and gave none the file offers: the witness. Never another route.
    Unpicked(String),
    /// A check, with no caller to pick: every member of the choice, and the one a run takes when
    /// its caller says nothing, when the input has a default.
    OneOf {
        members: Vec<AccessRequirement>,
        default: Option<usize>,
    },
}

impl RouteAsk {
    /// Tasks that read `needs` under `verbs` (a model-less task yields no need, and its verb
    /// still counts), whose file selects nothing.
    #[must_use]
    pub const fn new(needs: Vec<ModelNeed>, verbs: VerbNeeds) -> Self {
        Self {
            needs,
            verbs,
            asked: Asked::Nothing,
            riders: Vec::new(),
            offered: std::collections::BTreeSet::new(),
            alternatives: Vec::new(),
        }
    }

    /// The routes the selection's `fallback:` list declares, in order (spec 01 §run · Declared
    /// alternatives): each the route it asks and the model it names (`None`: the tasks' own).
    /// Each is resolved as a route of its own, never under the operator's `--access`, which is
    /// judged against the selection's own `via:`.
    #[must_use]
    pub fn with_alternatives(
        mut self,
        alternatives: Vec<(AccessRequirement, Option<String>)>,
    ) -> Self {
        self.alternatives = alternatives;
        self
    }

    /// Of these needs, `models` only a closed `model:` choice offers, which no run takes unless
    /// its inputs pick them: a check lists their lanes and refuses no route for them.
    #[must_use]
    pub fn offering(mut self, models: impl IntoIterator<Item = String>) -> Self {
        self.offered.extend(models);
        self
    }

    /// The same route also serves `task`, which writes `reasoning:` and no `access:` (spec 01
    /// §run): its models and verb (`tasks` · its [`RouteAsk::new`]) join the route's choice, so
    /// it rides the route the others ride, and it asks the route for `effort`, written in the
    /// block `site`, judged for its own models. `effort: None` asks for none.
    #[must_use]
    pub fn ridden_by(
        mut self,
        task: impl Into<String>,
        tasks: Self,
        (effort, site): (Option<String>, nika_types::access::SelectionSite),
    ) -> Self {
        self.riders.push(Rider {
            task: task.into(),
            needs: tasks.needs,
            verbs: tasks.verbs,
            effort,
            site,
        });
        self
    }

    /// Every model and verb the route serves: its own tasks' and its riders'.
    fn route_needs(&self) -> (Vec<ModelNeed>, VerbNeeds) {
        let mut needs = self.needs.clone();
        let mut verbs = self.verbs;
        for rider in &self.riders {
            for need in &rider.needs {
                match needs.iter_mut().find(|known| known.model == need.model) {
                    Some(known) => {
                        known.infer |= need.infer;
                        known.agent |= need.agent;
                    }
                    None => needs.push(need.clone()),
                }
            }
            verbs = VerbNeeds::new(
                verbs.infer || rider.verbs.infer,
                verbs.agent || rider.verbs.agent,
            );
        }
        (needs, verbs)
    }

    /// The same tasks under one declared selection (`None`: the file selects nothing).
    #[must_use]
    pub fn asking(mut self, requirement: Option<AccessRequirement>) -> Self {
        self.asked = requirement.map_or(Asked::Nothing, |asked| Asked::Exactly(Box::new(asked)));
        self
    }

    /// The same tasks under a selection whose input picked no route the file offers: refused at
    /// launch and at dispatch, with `witness` as the reason.
    #[must_use]
    pub fn unpicked(mut self, witness: impl Into<String>) -> Self {
        self.asked = Asked::Unpicked(witness.into());
        self
    }

    /// The same tasks under a choice no caller has picked from yet: `members` as if each were
    /// written there, and `default` the index of the one a run takes when its caller says
    /// nothing. For a check; a run asks for one route ([`ExecutionAccessPlan::is_settled`]).
    #[must_use]
    pub fn one_of(mut self, members: Vec<AccessRequirement>, default: Option<usize>) -> Self {
        self.asked = Asked::OneOf { members, default };
        self
    }
}

/// Every route one selection can take. A run has one. A check of a choice an input picks from has
/// one per member.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Routes {
    /// The route a run takes: the literal one, the one the caller's input picked, or the
    /// declared default's. The first member when nothing picks (`open`).
    taken: RoutePlan,
    /// The other members of the choice, in the file's order (a check only).
    others: Vec<RoutePlan>,
    /// No caller and no default: whichever member a caller picks.
    open: bool,
    /// The routes of the selection's `fallback:` list, in order: each takes the place of the
    /// route before it when that one served nothing.
    alternatives: Vec<RoutePlan>,
}

impl Routes {
    fn resolve(ask: &RouteAsk, probes: &[ProviderProbe], pin: Option<&str>) -> Self {
        let (needs, verbs) = ask.route_needs();
        let route = |asked: Option<&AccessRequirement>| {
            let scope = (ask.needs.as_slice(), ask.verbs);
            let mut route = RoutePlan::resolve((&needs, verbs), scope, probes, pin, asked);
            route.offered.clone_from(&ask.offered);
            route
        };
        let mut routes = match &ask.asked {
            Asked::Nothing => Self::of(route(None)),
            Asked::Exactly(asked) => Self::of(route(Some(asked))),
            Asked::Unpicked(witness) => return Self::of(RoutePlan::unpicked(pin, witness)),
            Asked::OneOf { members, default } => {
                let mut routes: Vec<RoutePlan> =
                    members.iter().map(|member| route(Some(member))).collect();
                let at = default.unwrap_or(0);
                if at >= routes.len() {
                    let witness = "the choice offers no route";
                    return Self::of(RoutePlan::unpicked(pin, witness));
                }
                Self {
                    taken: routes.remove(at),
                    others: routes,
                    open: default.is_none(),
                    alternatives: Vec::new(),
                }
            }
        };
        if !pin_names_another(pin, routes.taken.requirement.as_ref()) {
            routes.alternatives = (ask.alternatives.iter())
                .map(|(asked, model)| {
                    let needs = model.as_ref().map_or_else(
                        || needs.clone(),
                        |model| vec![ModelNeed::new(model.clone(), verbs.infer, verbs.agent)],
                    );
                    let scope = (needs.as_slice(), verbs);
                    RoutePlan::resolve(scope, scope, probes, None, Some(asked))
                })
                .collect();
            routes.name_every_route();
        }
        routes
    }

    /// A list none of whose routes a launch admits refuses the run as a single route does, its
    /// refusal naming each route and why (spec 01 §run · Declared alternatives, « At launch »;
    /// 17 §Routes tried): it rides the selection's own refusal, whose class, and so whose code,
    /// it keeps.
    fn name_every_route(&mut self) {
        let listed = std::iter::once(&self.taken).chain(&self.alternatives);
        if self.alternatives.is_empty() || listed.clone().any(RoutePlan::is_admitted) {
            return;
        }
        let named: Vec<String> = (listed.enumerate())
            .map(|(at, route)| {
                let place = match at {
                    0 => "the selection".to_owned(),
                    _ => format!("fallback[{}]", at - 1),
                };
                let why = refusal_words(route).unwrap_or_else(|| "refused".to_owned());
                format!("{place}: {why}")
            })
            .collect();
        let message = format!(
            "no route of the `fallback:` list can be admitted here (nothing ran) — {}",
            named.join(" · ")
        );
        self.taken.pin_refusal = Some(match self.taken.pin_refusal.take() {
            Some(refusal) => declared::reworded(refusal, |_| message.clone()),
            None => PinRefusal::NoPath { message },
        });
    }

    fn of(taken: RoutePlan) -> Self {
        Self {
            taken,
            ..Self::default()
        }
    }

    /// These routes as `rider` takes them, member for member. The alternatives ask their own
    /// effort, never the rider's, so they stay as they are.
    fn ridden(&self, rider: &Rider) -> Self {
        let ride = |route: &RoutePlan| {
            let scope = (rider.needs.as_slice(), rider.verbs);
            route.ridden(&rider.task, scope, (rider.effort.as_deref(), rider.site))
        };
        Self {
            taken: ride(&self.taken),
            others: self.others.iter().map(ride).collect(),
            open: self.open,
            alternatives: self.alternatives.clone(),
        }
    }

    fn all(&self) -> impl Iterator<Item = &RoutePlan> {
        std::iter::once(&self.taken).chain(&self.others)
    }

    /// Every route a task can take, each with the model it asks when it names its own: the
    /// members of a choice, then the alternatives of the selection's `fallback:` list with the
    /// `model:` each names (`None`: the task's). The one list every gate that judges a route
    /// reads (spec 01 §run · Declared alternatives: each is judged as if it were the selection).
    fn every(&self) -> impl Iterator<Item = (&RoutePlan, Option<&str>)> {
        let listed = (self.taken.requirement.as_ref())
            .map_or(&[][..], |asked| asked.alternatives.as_slice());
        let models = (0..self.alternatives.len())
            .map(move |at| listed.get(at).and_then(|alt| alt.model.as_deref()));
        (self.all().map(|route| (route, None))).chain(self.alternatives.iter().zip(models))
    }

    fn all_mut(&mut self) -> impl Iterator<Item = &mut RoutePlan> {
        std::iter::once(&mut self.taken)
            .chain(&mut self.others)
            .chain(&mut self.alternatives)
    }

    /// The route whose refusal stops a run: the one taken, or, while nothing picks, the first
    /// member once no member is admitted. With a `fallback:` list, a route a launch refuses for
    /// a class of « served nothing » hands over to the next ([`RoutePlan::launch_left`]), so the
    /// run is refused only when no route of the list is admitted before one that refuses for a
    /// reason the engine cannot class, or after the last.
    fn refused(&self) -> Option<&RoutePlan> {
        let admitted = if self.open {
            self.all().any(RoutePlan::is_admitted)
        } else {
            self.taken.is_admitted()
        };
        if admitted {
            return None;
        }
        if self.taken.launch_left().is_none() {
            return Some(&self.taken);
        }
        for alternative in &self.alternatives {
            if alternative.is_admitted() {
                return None;
            }
            if alternative.launch_left().is_none() {
                return Some(alternative);
            }
        }
        Some(&self.taken)
    }

    /// Whether the route a run takes is refused at launch and an alternative of its list takes
    /// its place ([`Self::refused`]): the refused route is then listed, never a blocker.
    fn rescued(&self) -> bool {
        !self.alternatives.is_empty() && !self.taken.is_admitted() && self.refused().is_none()
    }

    /// The route at `index` of the list: `0` the one a run takes, `i` the alternative `i - 1`.
    fn at(&self, index: usize) -> Option<&RoutePlan> {
        match index {
            0 => Some(&self.taken),
            _ => self.alternatives.get(index - 1),
        }
    }
}

/// What refuses `route`, in its own words: its pin or selection refusal, else the witnesses of its
/// first refused lane.
fn refusal_words(route: &RoutePlan) -> Option<String> {
    if let Some(refusal) = route.pin_refusal() {
        return Some(match refusal {
            PinRefusal::UnknownToken { message }
            | PinRefusal::PinUnsatisfied { message }
            | PinRefusal::NoPath { message }
            | PinRefusal::Unavailable { message } => message.clone(),
            // `#[non_exhaustive]` · a class this build does not know still refuses.
            _ => "refused".to_owned(),
        });
    }
    let (model, refused) = route.first_refused()?;
    let witnesses = refused.rejected.iter();
    Some(
        witnesses
            .map(nika_types::access::AccessRejection::witness_line)
            .fold(format!("`{model}` → no path"), |line, w| {
                format!("{line} · {w}")
            }),
    )
}

/// Whether the operator's `--access` names another route than the selection's own `via:`: the
/// flag is judged against that one route, and a flag that names an alternative or another route
/// refuses the run, so no alternative is resolved behind it (spec 01 §run · At launch).
fn pin_names_another(pin: Option<&str>, asked: Option<&AccessRequirement>) -> bool {
    match (pin, asked.and_then(|asked| asked.via.as_deref())) {
        (Some(flag), Some(via)) => flag != via,
        _ => false,
    }
}

/// The frozen plan for one execution attempt: one route for the tasks the run's selection
/// serves, and one for each task that selects its own.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ExecutionAccessPlan {
    /// The operator's `--access` pin, verbatim. It is the flag alone, so a child workflow never
    /// inherits its parent file's route.
    pub pin: Option<String>,
    /// The route of every task that selects none of its own.
    run: Routes,
    /// The tasks that select their own, in file order.
    own: Vec<(String, Routes)>,
}

/// One row of the plan, for a surface that lists its lanes: the model, the verdict, and the task
/// it is for when that task selects its own route.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct PlanLane<'p> {
    /// The task that selects this route for itself; `None` for the tasks the run's serves.
    pub task: Option<&'p str>,
    /// The requested `provider/name`.
    pub model: &'p str,
    /// The path admitted for it, or the refusal.
    pub verdict: &'p LaneVerdict,
    /// Whether a run takes this route. `false` for the other members of a choice a check lists,
    /// and for an alternative of a `fallback:` list, which a run reaches only when the route
    /// before it served nothing.
    pub taken: bool,
    /// The place of the route among the alternatives of its selection's `fallback:` list, from
    /// `0`; `None` for the selection itself.
    pub alternative: Option<usize>,
}

impl<'p> PlanLane<'p> {
    /// The admitted lane; `None` when no path serves it.
    #[must_use]
    pub const fn admitted(&self) -> Option<&'p ResolvedLane> {
        match self.verdict {
            LaneVerdict::Admitted(lane) => Some(lane),
            LaneVerdict::Refused(_) => None,
        }
    }

    /// How a line or a recorded lane names it: the model, and the task when the route is that
    /// task's own, so two routes of one model never share a name; an alternative's lane says
    /// which one it is.
    #[must_use]
    pub fn label(&self) -> String {
        let label = lane_label(self.model, self.task);
        match self.alternative {
            Some(at) => format!("{label} (fallback[{at}])"),
            None => label,
        }
    }
}

/// A route the plan holds and refuses whole (its pin or its selection), for a surface that lists
/// every route: the run's, a task's own, each member of a choice, each alternative of a
/// `fallback:` list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct RefusedRoute<'p> {
    /// The task that selects the route for itself; `None` for the run's.
    pub task: Option<&'p str>,
    /// Why the route is refused, its message naming the task when the route is its own.
    pub refusal: &'p PinRefusal,
    /// Whether a run takes this route ([`PlanLane::taken`]): its refusal blocks. An alternative
    /// of a `fallback:` list never does (spec 01 §run · Declared alternatives, « At launch »):
    /// it is named, as the route a run would pass.
    pub taken: bool,
    /// The route's place in its `fallback:` list: `0` the selection, `i` the alternative
    /// `fallback[i - 1]`; `None` for a route that declares no list.
    pub listed: Option<usize>,
}

/// How one lane is named where a model alone is not enough ([`PlanLane::label`]): a reader of a
/// recorded row names it the same way.
#[must_use]
pub fn lane_label(model: &str, task: Option<&str>) -> String {
    task.map_or_else(
        || model.to_owned(),
        |task| format!("{model} (task `{task}`)"),
    )
}

/// Why the plan is not runnable: the first route that refuses, the run's before a task's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PlanRefusal<'p> {
    /// The pin or the authored selection refuses the whole route (NIKA-1800..1803), its message
    /// naming the task when the route is that task's own.
    Pin(&'p PinRefusal),
    /// No path survived for one model of the route.
    Lane {
        /// The task that selects the route for itself.
        task: Option<&'p str>,
        /// The requested `provider/name`.
        model: &'p str,
        /// Every candidate with its witness.
        refusal: &'p AccessRefusal,
    },
}

impl ExecutionAccessPlan {
    /// A plan whose one route serves every task (INV-019) — tests and embedders that carry
    /// their own resolution; production plans come from [`Self::resolve`].
    #[must_use]
    pub fn new(
        lanes: BTreeMap<String, LaneVerdict>,
        pin: Option<String>,
        seat: Option<String>,
        pin_refusal: Option<PinRefusal>,
    ) -> Self {
        Self::of_run(RoutePlan::new(lanes, pin, seat, pin_refusal))
    }

    /// The same plan, the route of the tasks the run's selection serves resolved under the
    /// authored `requirement` (an embedder that carries its own resolution).
    #[must_use]
    pub fn with_requirement(mut self, requirement: Option<AccessRequirement>) -> Self {
        self.run.taken.requirement = requirement;
        self
    }

    fn of_run(run: RoutePlan) -> Self {
        Self {
            pin: run.pin.clone(),
            run: Routes::of(run),
            own: Vec::new(),
        }
    }

    /// Resolve the plan for one execution attempt — the ONE derivation. `run` is what the tasks
    /// the run's selection serves ask, `None` when it serves none: a `run.access` no task uses
    /// refuses nothing. `own` holds each task that selects its own route, which is judged on
    /// its own. `pin` is the operator's `--access`, judged against every selection that serves
    /// a task: one it contradicts refuses the run.
    #[must_use]
    pub fn resolve(
        run: Option<&RouteAsk>,
        own: &[(String, RouteAsk)],
        probes: &[ProviderProbe],
        pin: Option<&str>,
    ) -> Self {
        let idle = RouteAsk::new(Vec::new(), VerbNeeds::new(false, false));
        let run_routes = match run {
            Some(ask) => Routes::resolve(ask, probes, pin),
            // No model task at all: an explicit pin keeps its own judgment.
            None if own.is_empty() => Routes::resolve(&idle, probes, pin),
            None => Routes::default(),
        };
        // A task that asks the run's route for an effort of its own rides it: its entry is that
        // route as it takes it.
        let riders = (run.into_iter().flat_map(|ask| &ask.riders))
            .map(|rider| (rider.task.clone(), run_routes.ridden(rider)));
        let own: Vec<(String, Routes)> = (own.iter())
            .map(|(task, ask)| {
                let mut routes = Routes::resolve(ask, probes, pin);
                (routes.all_mut()).for_each(|route| route.name_task(task));
                (task.clone(), routes)
            })
            .chain(riders)
            .collect();
        let run = run_routes;
        Self {
            pin: pin.map(str::to_owned),
            run,
            own,
        }
    }

    /// The route that serves `task`: its own when it selects one, else the run's. The ONE door
    /// to a seat, a lane or a requirement.
    #[must_use]
    pub fn task(&self, task: &str) -> &RoutePlan {
        &self.routes(task).taken
    }

    /// The route `task` starts on: the first route of its `fallback:` list a launch admits, where
    /// [`RouteWalk::of`] stands before any dispatch, else [`Self::task`]. A task that names no
    /// model rides that route's seat or nothing.
    #[must_use]
    pub fn task_start(&self, task: &str) -> &RoutePlan {
        let at = RouteWalk::of(Some(self), task, None).route();
        self.task_route_at(task, at)
            .unwrap_or_else(|| self.task(task))
    }

    /// Every route `task` can take: one in a run, one per member where a check found a choice an
    /// input picks from, the one a run takes by default first, then each alternative of its
    /// `fallback:` list. A gate that judges a route judges each of them; one that judges a model
    /// on it reads [`Self::task_routes_with_models`].
    pub fn task_routes(&self, task: &str) -> impl Iterator<Item = &RoutePlan> {
        self.routes(task).every().map(|(route, _)| route)
    }

    /// [`Self::task_routes`], each route with the model it asks when it names its own (an
    /// alternative's `model:`); `None` asks the task's own.
    pub fn task_routes_with_models(
        &self,
        task: &str,
    ) -> impl Iterator<Item = (&RoutePlan, Option<&str>)> {
        self.routes(task).every()
    }

    /// The route at `index` of `task`'s list (spec 01 §run · Declared alternatives): `0` the
    /// selection a run takes ([`Self::task`]), `i` the alternative `i - 1` of its `fallback:`
    /// list. `None` past the last.
    #[must_use]
    pub fn task_route_at(&self, task: &str, index: usize) -> Option<&RoutePlan> {
        self.routes(task).at(index)
    }

    /// How many routes `task`'s list holds: `1` without a `fallback:` list.
    #[must_use]
    pub fn task_route_count(&self, task: &str) -> usize {
        1 + self.routes(task).alternatives.len()
    }

    /// Every route of the plan, for a reader that judges each one: the run's, then each task's
    /// own, every member of a choice included.
    pub fn all_routes(&self) -> impl Iterator<Item = &RoutePlan> {
        (self.every_routes()).flat_map(|(_, routes)| routes.every().map(|(route, _)| route))
    }

    fn routes(&self, task: &str) -> &Routes {
        (self.own.iter())
            .find(|(id, _)| id == task)
            .map_or(&self.run, |(_, routes)| routes)
    }

    /// The tasks whose own route this plan holds, in file order. A run refuses a plan whose list
    /// is not its file's: a plan resolved for another file would seat a task on another route.
    pub fn own_tasks(&self) -> impl Iterator<Item = &str> {
        self.own.iter().map(|(task, _)| task.as_str())
    }

    /// Whether every task has ONE route: `false` for a check's plan of a choice no caller has
    /// picked from, which no run may execute.
    #[must_use]
    pub fn is_settled(&self) -> bool {
        self.every_routes()
            .all(|(_, routes)| routes.others.is_empty() && !routes.open)
    }

    fn every_routes(&self) -> impl Iterator<Item = (Option<&str>, &Routes)> {
        std::iter::once((None, &self.run))
            .chain((self.own.iter()).map(|(task, routes)| (Some(task.as_str()), routes)))
    }

    /// Every lane of the plan, for a surface that lists them: the run's in model order, then each
    /// task's own, every member of a choice included.
    pub fn lanes(&self) -> impl Iterator<Item = PlanLane<'_>> {
        self.every_routes().flat_map(|(task, routes)| {
            let members = (routes.all().enumerate()).flat_map(move |(at, route)| {
                let taken = at == 0 && !routes.open && !routes.rescued();
                (route.lanes.iter()).map(move |(model, verdict)| PlanLane {
                    task,
                    model,
                    verdict,
                    taken: taken && !route.offered.contains(model),
                    alternative: None,
                })
            });
            let listed = (routes.alternatives.iter().enumerate()).flat_map(move |(at, route)| {
                (route.lanes.iter()).map(move |(model, verdict)| PlanLane {
                    task,
                    model,
                    verdict,
                    taken: false,
                    alternative: Some(at),
                })
            });
            members.chain(listed)
        })
    }

    /// Every route a refusal stops, each refusal once: the run's, then each task's own, every
    /// member of a choice and every alternative of a `fallback:` list included, so a surface
    /// names a route a launch would pass. A task that rides the run's route shares its refusal.
    #[must_use]
    pub fn refused_routes(&self) -> Vec<RefusedRoute<'_>> {
        let mut listed: Vec<RefusedRoute<'_>> = Vec::new();
        for (task, routes) in self.every_routes() {
            let list = !routes.alternatives.is_empty();
            let taken = (routes.all().enumerate()).map(|(at, route)| {
                let taken = at == 0 && !routes.open && !routes.rescued();
                (route, taken, (list && at == 0).then_some(0))
            });
            let alternatives = (routes.alternatives.iter().enumerate())
                .map(|(at, route)| (route, false, Some(at + 1)));
            for (route, taken, at) in taken.chain(alternatives) {
                let Some(refusal) = route.pin_refusal.as_ref() else {
                    continue;
                };
                match listed.iter_mut().find(|known| known.refusal == refusal) {
                    Some(known) => known.taken |= taken,
                    None => listed.push(RefusedRoute {
                        task,
                        refusal,
                        taken,
                        listed: at,
                    }),
                }
            }
        }
        listed
    }

    /// The lanes a path was admitted for ([`Self::lanes`]).
    pub fn admitted(&self) -> impl Iterator<Item = (PlanLane<'_>, &ResolvedLane)> {
        (self.lanes()).filter_map(|lane| Some((lane, lane.admitted()?)))
    }

    /// Every harness seat a run of this plan may spawn, each once, in the order its tasks name
    /// them: two routes are two seats, each serving its own tasks alone.
    #[must_use]
    pub fn seats(&self) -> Vec<&str> {
        let mut seen = BTreeSet::new();
        (self.every_routes())
            .flat_map(|(_, routes)| {
                std::iter::once(&routes.taken)
                    .chain(&routes.alternatives)
                    .filter_map(RoutePlan::seat)
            })
            .filter(|seat| seen.insert(*seat))
            .collect()
    }

    /// Whether an admitted lane serves `provider` (a canonical provider id,
    /// named by the lane's model prefix) on the API access class: the lane
    /// whose key the executing process itself reads.
    #[must_use]
    pub fn admits_api_lane(&self, provider: &str) -> bool {
        self.admitted().any(|(row, lane)| {
            row.model
                .split_once('/')
                .is_some_and(|(id, _)| crate::canonical_provider(id) == provider)
                && lane.plan.chosen == AccessClass::Api
        })
    }

    /// Every static model has an admitted path and no pin was refused, on every route a task of
    /// the run takes — the run may start. Anything else refuses before task 1.
    #[must_use]
    pub fn is_admitted(&self) -> bool {
        self.refusal().is_none()
    }

    /// The first refusal of the plan ([`PlanRefusal`]), `None` when it is admitted.
    #[must_use]
    pub fn refusal(&self) -> Option<PlanRefusal<'_>> {
        self.every_routes().find_map(|(task, routes)| {
            let route = routes.refused()?;
            match (&route.pin_refusal, route.first_refused()) {
                (Some(refusal), _) => Some(PlanRefusal::Pin(refusal)),
                (None, Some((model, refusal))) => Some(PlanRefusal::Lane {
                    task,
                    model,
                    refusal,
                }),
                (None, None) => None,
            }
        })
    }

    /// The pin or selection refusal the plan stops on, when that is what refuses it.
    #[must_use]
    pub fn pin_refusal(&self) -> Option<&PinRefusal> {
        match self.refusal()? {
            PlanRefusal::Pin(refusal) => Some(refusal),
            PlanRefusal::Lane { .. } => None,
        }
    }

    /// The decisions as `nika explain` reads them, one per lane a run takes
    /// (admitted plan · or the refusal with every witness).
    #[must_use]
    pub fn into_decisions(self) -> Vec<(String, Result<AccessPlan, AccessRefusal>)> {
        self.lanes()
            .map(|lane| {
                let decision = match lane.verdict {
                    LaneVerdict::Admitted(admitted) => Ok(admitted.plan.clone()),
                    LaneVerdict::Refused(refusal) => Err(refusal.clone()),
                };
                (lane.label(), decision)
            })
            .collect()
    }

    /// The same plan with its launch judgment dropped, for a trial whose runtime has no provider
    /// transport and no key: no lane and no refusal stops it at launch, and a model step fails
    /// where it stands, refused by the same route at its dispatch.
    #[must_use]
    pub fn without_launch_judgment(mut self) -> Self {
        let own = self.own.iter_mut().map(|(_, routes)| routes);
        for route in std::iter::once(&mut self.run)
            .chain(own)
            .flat_map(Routes::all_mut)
        {
            route.lanes.clear();
            route.pin_refusal = None;
        }
        self
    }
}

/// Resolve a plan whose one route serves every task. `needs` are the
/// EFFECTIVE models (a `--model` override already applied) with the verbs
/// that read each; templated models (`${{ }}`) are dispatch-time facts and
/// never appear in the plan.
#[must_use]
pub fn resolve_execution_plan(
    needs: &[ModelNeed],
    probes: &[ProviderProbe],
    pin: Option<&str>,
) -> ExecutionAccessPlan {
    let verbs = VerbNeeds::new(needs.iter().any(|n| n.infer), needs.iter().any(|n| n.agent));
    resolve_execution_plan_for(needs, probes, pin, verbs)
}

/// [`resolve_execution_plan`] with the verbs the WORKFLOW carries (W3-F1:
/// a model-less `infer:` task yields no model need, so the pin judge saw
/// no infer at all and blessed a seat whose product binary was gone).
#[must_use]
pub fn resolve_execution_plan_for(
    needs: &[ModelNeed],
    probes: &[ProviderProbe],
    pin: Option<&str>,
    verbs: VerbNeeds,
) -> ExecutionAccessPlan {
    resolve_execution_plan_declared(needs, probes, pin, verbs, None)
}

/// [`resolve_execution_plan_for`] under one authored selection that serves
/// every task. `None` (no `access:`/`reasoning:`) is the existing resolution,
/// byte-identical; `pin` is the operator's `--access` alone.
#[must_use]
pub fn resolve_execution_plan_declared(
    needs: &[ModelNeed],
    probes: &[ProviderProbe],
    pin: Option<&str>,
    verbs: VerbNeeds,
    requirement: Option<&AccessRequirement>,
) -> ExecutionAccessPlan {
    let asked = (needs, verbs);
    ExecutionAccessPlan::of_run(RoutePlan::resolve(asked, asked, probes, pin, requirement))
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests;
