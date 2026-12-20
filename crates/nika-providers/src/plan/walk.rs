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
    /// What each route asks, as the record names it, by index.
    asked: Vec<(Option<AccessRequirement>, Option<String>)>,
    /// Whether the launch admitted each route, and the class of its refusal.
    admitted: Vec<(bool, Option<RouteLeft>)>,
}

impl RouteWalk {
    /// The walk of the task `id` over the routes `plan` holds for it, standing on its first
    /// usable route; `task_model` is the model the task asks, as written. Without a plan, or
    /// without a list, it stays on route `0` and records nothing.
    #[must_use]
    pub fn of(plan: Option<&ExecutionAccessPlan>, id: &str, task_model: Option<&str>) -> Self {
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
            ..Self::default()
        };
        for at in 0..count {
            let route = plan.task_route_at(id, at);
            let model = match (at.checked_sub(1), &listed) {
                (Some(i), Some(listed)) => (listed.get(i))
                    .and_then(|alt| alt.model.clone())
                    .or_else(|| task_model.map(str::to_owned)),
                _ => task_model.map(str::to_owned),
            };
            walk.asked
                .push((route.and_then(|r| r.requirement().cloned()), model));
            walk.admitted.push(route.map_or((false, None), |route| {
                (route.is_admitted(), route.launch_left())
            }));
        }
        walk.keep_rehearsals();
        walk.at = walk.first_usable(0).unwrap_or(0);
        walk
    }

    /// A selection that rehearses (the mock backend, by its model or its route) never hands its
    /// task to a route that is not a rehearsal: a rehearsal spends nothing and reaches no one,
    /// and a real route behind it would do both. The list stops at the first such alternative.
    fn keep_rehearsals(&mut self) {
        let rehearses = |(asked, model): &(Option<AccessRequirement>, Option<String>)| {
            model.as_deref().is_some_and(nika_catalog::is_mock_model)
                || (asked.as_ref()).is_some_and(|asked| asked.via.as_deref() == Some("mock"))
        };
        if !self.asked.first().is_some_and(rehearses) {
            return;
        }
        let reach = 1
            + (self.asked.iter().skip(1))
                .take_while(|route| rehearses(route))
                .count();
        self.count = reach;
        self.asked.truncate(reach);
        self.admitted.truncate(reach);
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
        let mut at = from;
        let mut passed = Vec::new();
        while at < self.count {
            let (admitted, left) = self.admitted.get(at).copied().unwrap_or((false, None));
            let skip = match (admitted, left) {
                (true, _) if at > 0 && self.equals_selection(at) => {
                    Some((RouteLeft::SameRoute, RouteLeftAt::Skipped))
                }
                (false, Some(class)) => Some((class, RouteLeftAt::Launch)),
                _ => None,
            };
            let Some((class, when)) = skip else {
                self.tried.extend(passed);
                return Some(at);
            };
            passed.push(self.entry(at).left(class, when));
            at += 1;
        }
        None
    }

    /// Whether the alternative at `at` asks exactly what the rendered selection asks (spec 01
    /// §run · Never the same route twice): route, protocol, model, profile, tier and effort.
    fn equals_selection(&self, at: usize) -> bool {
        let words = |index: usize| {
            let (asked, model) = self.asked.get(index)?;
            let asked = asked.as_ref()?;
            Some((
                asked.via.clone(),
                asked.effective_protocol(),
                model.clone(),
                asked.profile.clone(),
                asked.service_tier,
                asked.effort.clone(),
            ))
        };
        words(0).is_some() && words(0) == words(at)
    }

    /// The record's entry for the route at `at`, as requested.
    fn entry(&self, at: usize) -> RouteTried {
        let (asked, model) = self.asked.get(at).cloned().unwrap_or_default();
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

    /// Hand the task to the next route, once `retry:` allows no further attempt on the route in
    /// force: only when every attempt on it served nothing and a route is left. `true` when the
    /// next route is now in force.
    pub fn hand_over(&mut self) -> bool {
        let Some((class, when)) = self.nothing.filter(|_| self.count > 0) else {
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
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic)]
mod tests;
