// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The launch refusal a budget owes (NIKA-1709), and the task it names: the one that adds most
//! to the figure ([`crate::cost`]). The words are [`crate::analyzer::floor_refusal_words`].

use nika_schema::raw::{RawAction, RawTask, RawWorkflow};

use crate::analyzer::{
    child_floor_words, floor_calls, floor_refusal_words, model_floor_words, tool_floor_words,
};
use crate::cost::{CostCeiling, TaskCost};

/// Which route of its [`TaskCost::routes`] a launch starts a task on, `None` when nothing
/// places it ([`CostCeiling::min_path_from`]).
type StartRoute<'a> = &'a dyn Fn(&TaskCost) -> Option<usize>;

/// `Some(refusal)` when the `--max-cost-usd` floor exceeds the budget —
/// pure, so the operator-facing gate is unit-testable. A floor AT the
/// budget passes (spending exactly the budget is not over it). The
/// budget floor is a launch gate of the same family as
/// required-input admission (refuse BEFORE any spend — descended
/// from the run verb's budget preflight 2026-07-22).
#[must_use]
pub fn floor_refusal(floor: f64, budget: f64) -> Option<String> {
    (floor > budget).then(|| floor_refusal_words(floor, budget, None))
}

impl CostCeiling {
    /// [`floor_refusal`], naming the task of `wf` that adds most to `floor`. `start` places the
    /// route each task starts on, as [`CostCeiling::min_path_from`] reads it; `None` when the
    /// models are not this budget's to pay (a run seated on a subscription).
    ///
    /// An `agent:` task's paid tools and a child's are on no launch floor of their own.
    #[must_use]
    pub fn floor_refusal_in(
        &self,
        wf: &RawWorkflow,
        floor: f64,
        budget: f64,
        start: Option<StartRoute<'_>>,
    ) -> Option<String> {
        // The one gate: a floor within the budget owes no words.
        floor_refusal(floor, budget)?;
        let declared = |id: &str| -> Option<&RawTask> {
            let mut tasks = wf.tasks.iter().map(|task| &task.value);
            tasks.find(|task| task.id.value == id)
        };
        let mut shares: Vec<(f64, (String, String))> = Vec::new();
        if let Some(start) = start {
            for cost in &self.tasks {
                let route = start(cost).and_then(|at| cost.routes.get(at));
                let model = route.or(cost.model.as_ref()).map(String::as_str);
                let (usd, limits) = (cost.start_usd(start), (cost.iterations, cost.max_tokens));
                let words = |task| (usd, model_floor_words(wf, task, limits, model, usd));
                shares.extend(declared(&cost.task).map(words));
            }
        }
        for call in &self.composed {
            let usd = call.min_path_total_usd;
            shares.push((usd, child_floor_words(&call.task, &call.target, usd)));
        }
        for call in &self.media {
            let direct = declared(&call.task).filter(
                |task| matches!(&task.action, RawAction::Invoke(invoke) if invoke.tool().is_some()),
            );
            if let (Some(task), Some(per_call)) = (direct, call.usd_per_call) {
                let calls = floor_calls(task);
                #[allow(clippy::cast_precision_loss)] // a literal list length is a task count
                let usd = per_call * calls as f64;
                shares.push((usd, tool_floor_words(&call.task, &call.tool, calls, usd)));
            }
        }
        for call in &self.mcp {
            let usd = call.floor_usd();
            let words = tool_floor_words(&call.task, &call.tool, call.floor_calls, usd);
            shares.push((usd, words));
        }
        // The first of the largest: a tie names the task the file declares first.
        let largest = (shares.into_iter().filter(|(usd, _)| *usd > 0.0))
            .reduce(|most, next| if next.0 > most.0 { next } else { most });
        Some(floor_refusal_words(
            floor,
            budget,
            largest.map(|(_, words)| words),
        ))
    }
}

#[cfg(test)]
mod tests {
    use nika_schema::{FileId, ParseMode, parse};

    use super::floor_refusal;
    use crate::{TaskCost, check};

    /// The refusal of `yaml` over a budget of a tenth of a cent, on the figure its check prices.
    fn refused(yaml: &str) -> String {
        let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses");
        let report = check(&wf);
        let calls = crate::analyzer::priced_builtin_floor(&wf);
        let floor = report.cost.min_path_total_usd + calls;
        let first = |_: &TaskCost| None;
        (report.cost)
            .floor_refusal_in(&wf, floor, 0.001, Some(&first))
            .expect("the floor is over the budget")
    }

    /// The figure of `n` output tokens of the priced model the fixtures name.
    fn tokens_usd(n: f64) -> String {
        let price = nika_catalog::find_pricing_scoped("deepseek", "deepseek-v4-pro")
            .expect("the fixture's model is priced")
            .output_per_million;
        let six = format!("{:.6}", n * price / 1_000_000.0);
        let (cents, small) = six.split_at(six.len() - 4);
        format!("${cents}{}", small.trim_end_matches('0'))
    }

    /// #2563 · the refusal says what its figure is, the exposure at the declared limits, then
    /// names the task that adds most to it, the limits it multiplies and what to lower. It
    /// said « unavoidable » of a run that would read three files.
    #[test]
    fn the_refusal_names_the_task_and_the_limits_that_make_its_figure() {
        let said = refused(
            "nika: floor-message\nmodel: deepseek/deepseek-v4-pro\npermits: { tools: [\"nika:glob\"], fs: { read: [\"./in/**\"] } }\ntasks:\n  files:\n    invoke: { tool: \"nika:glob\", args: { pattern: \"./in/*.txt\" } }\n  title:\n    infer: { max_tokens: 100, prompt: \"a title\" }\n  read:\n    with: { files: \"${{ tasks.files.output }}\" }\n    for_each: { items: \"${{ with.files }}\", max_items: 300 }\n    infer: { max_tokens: 2000, prompt: \"One word for ${{ item }}\" }\n",
        );
        assert_eq!(
            said,
            format!(
                "refusing to start: at its declared limits this workflow spends at least {} on its \
                 cheapest path, over --max-cost-usd $0.001 · its largest part is task `read`: up to \
                 300 items (max_items) × 2,000 output tokens (max_tokens) = {} · lower max_items or \
                 max_tokens to what the job needs, or raise the ceiling\n",
                tokens_usd(600_100.0),
                tokens_usd(600_000.0),
            )
        );
    }

    /// Only a limit the file declares is named, by its own field: a list the check counted has
    /// no `max_items` to lower, and an agent's bound is `max_tokens_total`.
    #[test]
    fn the_refusal_names_only_the_limits_the_file_declares() {
        let listed = refused(
            "nika: listed\nmodel: deepseek/deepseek-v4-pro\npermits: {}\ntasks:\n  ask:\n    for_each: { items: [a, b, c] }\n    infer: { max_tokens: 9000, prompt: hi }\n",
        );
        assert!(
            listed.contains("task `ask`: 3 items × 9,000 output tokens (max_tokens) = "),
            "{listed}"
        );
        assert!(
            listed.ends_with(" · lower max_tokens to what the job needs, or raise the ceiling\n"),
            "{listed}"
        );
        let agent = refused(
            "nika: agent\nmodel: deepseek/deepseek-v4-pro\npermits: { tools: [\"nika:read\"], fs: { read: [\"./in/**\"] } }\ntasks:\n  dig:\n    agent: { prompt: hi, tools: [\"nika:read\"], max_tokens_total: 40000 }\n",
        );
        assert!(
            agent.contains("task `dig`: 40,000 tokens (max_tokens_total) = "),
            "{agent}"
        );
        assert!(
            agent.contains(" · lower max_tokens_total to what"),
            "{agent}"
        );
    }

    /// A paid builtin that adds most to the figure is named with its calls.
    #[test]
    fn a_paid_builtin_is_named_with_its_calls() {
        let said = refused(
            "nika: cards\npermits: { tools: [\"nika:image_generate\"], fs: { write: [\"./out/**\"] } }\ntasks:\n  og:\n    for_each: { items: [a, b] }\n    invoke: { tool: \"nika:image_generate\", args: { provider: xai, prompt: a star, output_dir: ./out } }\n",
        );
        assert!(
            said.contains("its largest part is task `og`: 2 calls to nika:image_generate = $0.04"),
            "{said}"
        );
    }

    /// With no task to name, both figures and the way to see them stay.
    #[test]
    fn a_bare_refusal_keeps_both_figures() {
        assert_eq!(
            floor_refusal(0.72, 0.05).as_deref(),
            Some(
                "refusing to start: at its declared limits this workflow spends at least $0.72 on \
                 its cheapest path, over --max-cost-usd $0.05 · lower the limits `nika check` shows, or raise the \
                 ceiling\n"
            )
        );
        assert_eq!(floor_refusal(0.05, 0.05), None);
    }
}
