// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The tools a body asks its boundary for, as the run asks: one list for each `invoke:`, each
//! agent's `tools:` whole, and the image builtin of each `images.draw`.
//!
//! A pure-compute builtin needs no grant (spec 01 §permits): it asks for none, and only a `!` line
//! that names it refuses it. What is pure is read as the run's own gate reads it, a call by its
//! arguments, an agent's entry by its name for every call.

use nika_cap::{Permits, ToolGrant};
use nika_schema::raw::{RawAction, RawAgentDraw, RawWorkflow};

/// One list of tools a task asks for: each entry in order, and whether it needs no grant.
pub(crate) struct ToolAsk<'a> {
    tools: Vec<&'a str>,
    exempt: Vec<bool>,
}

impl<'a> ToolAsk<'a> {
    fn one(tool: &'a str, exempt: bool) -> Self {
        Self {
            tools: vec![tool],
            exempt: vec![exempt],
        }
    }

    /// What `permits` says of each entry it refuses, in order.
    pub(crate) fn refused_by<'p>(&self, permits: &'p Permits) -> Vec<(&'a str, ToolGrant<'p>)> {
        (self.tools.iter().zip(&self.exempt))
            .zip(permits.tool_grants(&self.tools))
            .filter(|((_, exempt), held)| match held {
                ToolGrant::Granted => false,
                ToolGrant::Denied(_) => true,
                _ => !**exempt,
            })
            .map(|((tool, _), held)| (*tool, held))
            .collect()
    }
}

/// Every list of tools the tasks of `wf` ask for, in task order.
pub(crate) fn of(wf: &RawWorkflow) -> impl Iterator<Item = ToolAsk<'_>> {
    (wf.tasks.iter()).flat_map(|task| of_action(&task.value.action))
}

/// The lists of tools one action asks for.
pub(crate) fn of_action(action: &RawAction) -> Vec<ToolAsk<'_>> {
    match action {
        RawAction::Invoke(invoke) => (invoke.tool().into_iter())
            .map(|tool| {
                let args = invoke.args.as_ref().map(|args| &args.value);
                let exempt = nika_cap::is_pure_internal_call_proven(&tool.value, args);
                ToolAsk::one(&tool.value, exempt)
            })
            .collect(),
        RawAction::Agent(agent) => {
            let tools: Vec<&str> = agent.tools.iter().map(|t| t.value.as_str()).collect();
            let exempt = (tools.iter())
                .map(|tool| nika_cap::pure_internal_for_all_calls(tool))
                .collect();
            let draws = (agent.images.as_ref()).is_some_and(|images| images.value.draw.is_some());
            [ToolAsk { tools, exempt }]
                .into_iter()
                .chain(draws.then(|| ToolAsk::one(RawAgentDraw::TOOL, false)))
                .collect()
        }
        _ => Vec::new(),
    }
}
