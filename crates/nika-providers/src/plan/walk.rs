// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The routes of a task's `fallback:` list, walked in order by its attempts (spec 01 §run ·
//! Declared alternatives), and the record of each route it reached (spec 17 §Routes tried).
//!
//! - The task starts at the first route a launch admitted: a route the launch refused for a
//!   class of « served nothing » is recorded `at: launch` and passed, and so is an alternative
//!   equal to the selection its input rendered (`same_route`, `at: skipped`).
//! - `retry:` stays on the route in force. The next route takes over once `retry:` allows no
//!   further attempt on it, and only when every attempt on it served nothing (the dispatch
//!   says which, [`RouteWalk::attempt_failed`]). Any other failure fails the task on the
//!   route in force, with that route's code.
//! - The record ends with the route that served, or the route the task failed on: `left` is
//!   null there unless every route served nothing. A route never reached has no entry. A task
//!   whose route declares no list records nothing.
//! - Each route the task left once it dispatched on it keeps its own receipt, apart
//!   ([`crate::stamp::route_receipt`]): the route in force is the terminal frame's own.

use nika_types::access::{AccessRequirement, RouteLeft, RouteLeftAt, RouteTried};

use super::ExecutionAccessPlan;

/// One task's walk over the routes of its list, read by its attempts.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct RouteWalk {
    /// The routes of the list, the selection first; `0` without a list.
    count: usize,
    /// The route in force.
    at: usize,
    /// The routes reached, in order.
    tried: Vec<RouteTried>,
    /// Every attempt on the route in force served nothing, and the class of the last; `None`
    /// once one did not, and before the first.
    nothing: Option<(RouteLeft, RouteLeftAt)>,
    /// How many attempts ran on the route in force.
    attempts: u32,
    /// What each route asks, by index.
    asked: Vec<Option<AccessRequirement>>,
    /// The model each route is asked, as the run resolves it (an alternative's own, else the
    /// task's effective one, a render's once it decides it): the record names it. `None` where
    /// only a render decides it and none has yet.
    effective: Vec<Option<String>>,
    /// Whether each route names a `model:` of its own: the model its attempt rides is then the
    /// route's, never the task's, and decides nothing for the other routes.
    own: Vec<bool>,
    /// Whether the task's effective model is known, so a rehearsal is judged on it; until it
    /// is, no route takes the place of another (fail closed).
    decided: bool,
    /// Whether the launch admitted each route, and the class of its refusal.
    admitted: Vec<(bool, Option<RouteLeft>)>,
    /// The receipt of each route left once the task dispatched on it, in order.
    receipts: Vec<serde_json::Value>,
}

impl RouteWalk {
    /// The walk of the task `id` over the routes `plan` holds for it, standing on its first
    /// usable route: a route a launch refused is passed whether or not the task's model is
    /// decided yet, since nothing ran on it. `effective` is the model the run resolves for the
    /// task before any dispatch (its own `model:`, the operator's `--model` or the envelope's,
    /// inputs and defaults applied), `None` when only a render decides it: until a render says
    /// ([`Self::rendered`]), no route takes the place of another once the task started on it.
    /// Without a plan, or without a list, it stays on route `0` and records nothing.
    #[must_use]
    pub fn of(plan: Option<&ExecutionAccessPlan>, id: &str, effective: Option<&str>) -> Self {
        let Some(plan) = plan else {
            return Self::default();
        };
        let count = plan.task_route_count(id);
        if count < 2 {
            return Self::default();
        }
        let listed = (plan.task(id).requirement()).map(|req| req.alternatives.clone());
        let mut walk = Self {
            count,
            decided: effective.is_some(),
            ..Self::default()
        };
        for at in 0..count {
            let route = plan.task_route_at(id, at);
            let own = (at.checked_sub(1).zip(listed.as_ref()))
                .and_then(|(i, listed)| listed.get(i))
                .and_then(|alt| alt.model.clone());
            walk.asked
                .push(route.and_then(|r| r.requirement().cloned()));
            walk.own.push(own.is_some());
            walk.effective
                .push(own.or_else(|| effective.map(str::to_owned)));
            walk.admitted.push(route.map_or((false, None), |route| {
                (route.is_admitted(), route.launch_left())
            }));
        }
        walk.keep_rehearsals();
        walk.at = walk.first_usable(0).unwrap_or(0);
        walk
    }

    /// The model a render gave the route in force, read before any route takes its place: it
    /// decides the task's effective model where only a render could, and a rehearsal is judged
    /// on it. A render that names none leaves the walk undecided, and nothing hands over. On a
    /// route that names its own `model:` the attempt rode that model, not the task's: it
    /// decides nothing, and the walk stays as it was.
    pub fn rendered(&mut self, model: Option<&str>) {
        let own = self.own.get(self.at).copied().unwrap_or(false);
        let Some(model) = model.filter(|_| !self.decided && !own && self.count > 0) else {
            return;
        };
        for effective in &mut self.effective {
            effective.get_or_insert_with(|| model.to_owned());
        }
        self.decided = true;
        self.keep_rehearsals();
    }

    /// A selection that rehearses (the mock backend, by its effective model or its route)
    /// never hands its task to a route that is not a rehearsal: a rehearsal spends nothing and
    /// reaches no one, and a real route behind it would do both. The list stops at the first
    /// such alternative. Its route is judged at once, its model once it is known.
    fn keep_rehearsals(&mut self) {
        let rehearses = |at: usize| {
            let mock = self.effective.get(at).and_then(Option::as_deref);
            let via = (self.asked.get(at)).and_then(|asked| asked.as_ref()?.via.as_deref());
            mock.is_some_and(nika_catalog::is_mock_model) || via == Some("mock")
        };
        if !rehearses(0) {
            return;
        }
        let reach = 1 + (1..self.count).take_while(|&at| rehearses(at)).count();
        self.count = reach;
        self.asked.truncate(reach);
        self.effective.truncate(reach);
        self.own.truncate(reach);
        self.admitted.truncate(reach);
    }

    /// The effective model of the route that takes the place of the route in force when it
    /// hands over (`Some`), for the cap a handover judges first: `None` when nothing would hand
    /// over (a failure that served something, an undecided model, no route left).
    #[must_use]
    pub fn next_model(&self) -> Option<Option<&str>> {
        if self.count == 0 || !self.decided || self.nothing.is_none() {
            return None;
        }
        let (next, _) = self.scan(self.at + 1);
        next.map(|at| self.effective.get(at).and_then(Option::as_deref))
    }

    /// The route in force, as a dispatch context carries it.
    #[must_use]
    pub const fn route(&self) -> usize {
        self.at
    }

    /// The first route from `from` a task may start on, recording each one passed: refused at
    /// launch for a class, or an alternative equal to the rendered selection. `None` when none
    /// is left; a route refused for no class is started on, and its dispatch fails it.
    fn first_usable(&mut self, from: usize) -> Option<usize> {
        let (next, passed) = self.scan(from);
        if next.is_some() {
            self.tried.extend(passed);
        }
        next
    }

    /// [`Self::first_usable`] without recording: the route found, and the entries of the
    /// routes passed on the way.
    fn scan(&self, from: usize) -> (Option<usize>, Vec<RouteTried>) {
        let mut passed = Vec::new();
        for at in from..self.count {
            let (admitted, left) = self.admitted.get(at).copied().unwrap_or((false, None));
            let skip = match (admitted, left) {
                (true, _) if at > 0 && self.equals_selection(at) => {
                    Some((RouteLeft::SameRoute, RouteLeftAt::Skipped))
                }
                (false, Some(class)) => Some((class, RouteLeftAt::Launch)),
                _ => None,
            };
            let Some((class, when)) = skip else {
                return (Some(at), passed);
            };
            passed.push(self.entry(at).left(class, when));
        }
        (None, passed)
    }

    /// Whether the alternative at `at` asks exactly what the rendered selection asks (spec 01
    /// §run · Never the same route twice): route, protocol, model, profile, tier and effort.
    fn equals_selection(&self, at: usize) -> bool {
        let words = |index: usize| {
            let asked = self.asked.get(index)?.as_ref()?;
            let model = self.effective.get(index).cloned().flatten();
            Some((
                asked.via.clone(),
                asked.effective_protocol(),
                model,
                asked.profile.clone(),
                asked.service_tier,
                asked.effort.clone(),
            ))
        };
        words(0).is_some() && words(0) == words(at)
    }

    /// The record's entry for the route at `at`, as requested: the model a render gave it
    /// included, once one did.
    fn entry(&self, at: usize) -> RouteTried {
        let asked = self.asked.get(at).cloned().flatten();
        let model = self.effective.get(at).cloned().flatten();
        let via = asked.as_ref().and_then(|asked| asked.via.clone());
        let protocol = asked
            .as_ref()
            .and_then(AccessRequirement::effective_protocol);
        RouteTried::new(at, via, protocol, model)
    }

    /// One attempt on the route in force failed; `served` is its class when it served nothing.
    /// Returns how many attempts the route in force has run, this one included: the count
    /// `retry:` judges (spec 05 · it counts the attempts on that route).
    pub fn attempt_failed(&mut self, served: Option<(RouteLeft, RouteLeftAt)>) -> u32 {
        self.nothing = match (self.attempts, self.nothing) {
            (0, _) | (_, Some(_)) => served,
            (_, None) => None,
        };
        self.attempts = self.attempts.saturating_add(1);
        self.attempts
    }

    /// [`Self::hand_over`], keeping the receipt of the route left: the lane its last attempt
    /// rode and a seat's typed refusal, when it had either.
    pub fn hand_over_with(
        &mut self,
        (lane, refused): (
            Option<&nika_types::access::AccessPlan>,
            Option<&nika_types::access::AccessRefused>,
        ),
    ) -> bool {
        let at = self.at;
        let handed = self.hand_over();
        if handed && (lane.is_some() || refused.is_some()) {
            (self.receipts).push(crate::stamp::route_receipt(at, lane, refused));
        }
        handed
    }

    /// The route in force keeps the task whatever its failure served (a handover the cost cap
    /// refuses, spec 01 §run · When none does): the record leaves it with no class.
    pub const fn stays(&mut self) {
        self.nothing = None;
    }

    /// Hand the task to the next route, once `retry:` allows no further attempt on the route in
    /// force: only when every attempt on it served nothing and a route is left. `true` when the
    /// next route is now in force.
    pub fn hand_over(&mut self) -> bool {
        let Some((class, when)) = self.nothing.filter(|_| self.count > 0 && self.decided) else {
            return false;
        };
        let left = self.entry(self.at).left(class, when);
        let kept = self.tried.len();
        self.tried.push(left);
        let Some(next) = self.first_usable(self.at + 1) else {
            self.tried.truncate(kept);
            return false;
        };
        self.at = next;
        self.nothing = None;
        self.attempts = 0;
        true
    }

    /// The route in force served the task on `lane`, the lane its attempt rode: its model
    /// decides the task's effective model where only a render could ([`Self::rendered`]: never
    /// on a route that names its own), so the record names the model asked of the route that
    /// served (spec 17 §Routes tried, `model`).
    pub fn served_on(&mut self, lane: Option<&nika_types::access::AccessPlan>) {
        self.rendered(lane.map(|lane| lane.model.as_str()));
        self.served();
    }

    /// The route in force served the task.
    pub fn served(&mut self) {
        if self.count > 0 {
            self.tried.push(self.entry(self.at));
        }
    }

    /// The task settled on the route in force without being served: `left` names its class
    /// only when it served nothing too (the last route of the list), and is null for a failure
    /// that never hands over, a timeout among them.
    pub fn failed(&mut self) {
        if self.count == 0 || self.tried.last().is_some_and(|last| last.index == self.at) {
            return;
        }
        let entry = self.entry(self.at);
        self.tried.push(match self.nothing {
            Some((class, when)) => entry.left(class, when),
            None => entry,
        });
    }

    /// The task settled outside its attempts (its `timeout:`, a stop): the route in force is
    /// the one it failed on, its outcome unknown, so `left` is null.
    pub fn unsettled(&mut self) {
        if self.count == 0 || self.tried.last().is_some_and(|last| last.index == self.at) {
            return;
        }
        self.tried.push(self.entry(self.at));
    }

    /// The record a terminal frame carries (`routes_tried`), `None` without a list.
    #[must_use]
    pub fn record(&self) -> Option<String> {
        (self.count > 0).then(|| RouteTried::record(&self.tried))
    }

    /// The receipts of the routes left once dispatched on (`route_receipts`): one compact JSON
    /// array as text, `None` when no route was.
    #[must_use]
    pub fn receipts(&self) -> Option<String> {
        (!self.receipts.is_empty())
            .then(|| serde_json::Value::from(self.receipts.clone()).to_string())
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic)]
mod tests;
