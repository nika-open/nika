// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The questions the child workflows of a file ask (#2452). At the top level a question with no
//! `default:` pauses the run; inside a child it fails the call, and `--answer` names no task of
//! the caller. A file whose run always comes to such a question is not ready to run; any other
//! one gets a hint, which says before the run what fails and where to ask instead.

use nika_check::Hint;
use nika_display::render::escape_controls;
use nika_schema::raw::{RawAction, RawInvokeAction, RawInvokeTarget, RawTask, RawWorkflow};
use nika_schema::types::WhenGate;
use nika_service_execution::ReachedChild;

use super::refused_calls::{absorbs, always_made};

/// The code a child's question fails its call with.
const ASKED_IN_A_CHILD: &str = "NIKA-BUILTIN-PROMPT-001";

/// What the questions of the children of a file mean for its run.
pub(super) struct Asked {
    /// One per child call the run always makes and always loses to a question.
    pub(super) blockers: Vec<String>,
    /// One per other child that asks, on the task of the root its route starts with.
    pub(super) hints: Vec<Hint>,
}

/// Judge the questions of `children`, every child `wf` may reach.
pub(super) fn judge(wf: &RawWorkflow, children: &[ReachedChild]) -> Asked {
    let mut blocked = Vec::new();
    let blockers = (always_failing(wf, "", children).into_iter())
        .map(|(call, child, asks)| {
            blocked.push((call, child.path.as_str()));
            // The paths and the ids are the files' own words: no control character of theirs
            // reaches a terminal.
            escape_controls(&format!(
                "{ASKED_IN_A_CHILD} · task `{call}` calls a child that always asks a question \
                 (`{asks}` in `{}`), and this release does not pause a run for it: take it out of \
                 the child, or give it a `default:`, and ask it in this file, in a `nika:prompt` \
                 task before `{call}`, which then runs on the answer (`when:`)",
                child.path
            ))
            .into_owned()
        })
        .collect();
    let hints = (children.iter())
        .filter_map(|child| {
            let asks = questions(&child.workflow);
            // The route is written from the root down: `` `call` → ./child.nika · … ``.
            let (caller, _) = child.route.strip_prefix('`')?.split_once('`')?;
            if asks.is_empty() || blocked.contains(&(caller, child.path.as_str())) {
                return None;
            }
            let fails = if always_asks_once_called(wf, caller, child, children) {
                "fails"
            } else {
                "may fail"
            };
            let advice = format!(
                "child `{}` ({}) asks a question in {asks} (`nika:prompt`, no `default:`), and \
                 this release does not pause a run for a question its child asks: the call {fails} \
                 there ({ASKED_IN_A_CHILD}) and `--answer` cannot reach it. Take it out of the \
                 child, or give it a `default:`, and ask it in this file, in a `nika:prompt` task \
                 before `{caller}`: let `{caller}` run on the answer (`when:`), and pass it in \
                 `args:` when the child needs it.",
                child.path, child.route
            );
            Some(Hint::child_question(
                caller,
                escape_controls(&advice).into_owned(),
            ))
        })
        .collect();
    Asked { blockers, hints }
}

/// The child calls of `wf` that every run of it makes and loses to a question, each with the
/// child that asks and its asking task. `above` is the route `wf` itself was reached by. A call
/// with any `on_error:` is left out: its child may fail on a code it lists before it asks.
fn always_failing<'c>(
    wf: &'c RawWorkflow,
    above: &str,
    children: &'c [ReachedChild],
) -> Vec<(&'c str, &'c ReachedChild, &'c str)> {
    (always_made(wf).into_iter())
        .filter(|(task, _)| task.on_error.is_none())
        .filter_map(|(task, invoke)| {
            let RawInvokeTarget::Workflow(target) = &invoke.target else {
                return None;
            };
            let child = called(wf, above, &target.value, children)?;
            let (asking, asks) = always_asks(child, children)?;
            Some((task.id.value.as_str(), asking, asks))
        })
        .collect()
}

/// Whether every run of `child` comes to a question nobody can answer: its own, or one of a
/// child it calls. The child that asks, and the task that does.
fn always_asks<'c>(
    child: &'c ReachedChild,
    children: &'c [ReachedChild],
) -> Option<(&'c ReachedChild, &'c str)> {
    let own = (always_made(&child.workflow).into_iter())
        .find(|(task, invoke)| is_a_question(invoke) && !absorbs(task, ASKED_IN_A_CHILD));
    if let Some((task, _)) = own {
        return Some((child, task.id.value.as_str()));
    }
    // A route only grows on the way down, so the descent ends.
    (always_failing(&child.workflow, &child.route, children).first())
        .map(|(_, asking, asks)| (*asking, *asks))
}

/// Whether `child` always comes to its question once the task `caller` of `wf` makes its call.
fn always_asks_once_called(
    wf: &RawWorkflow,
    caller: &str,
    child: &ReachedChild,
    children: &[ReachedChild],
) -> bool {
    let first = (wf.tasks.iter())
        .find(|task| task.value.id.value == caller)
        .and_then(|task| called(wf, "", workflow_target(&task.value)?, children));
    first
        .and_then(|first| always_asks(first, children))
        .is_some_and(|(asking, _)| asking.path == child.path)
}

/// The child `target` names from `wf`, reached by the route `above`. A child is listed with one
/// route: any task of `wf` that writes the same target calls the same file.
fn called<'c>(
    wf: &RawWorkflow,
    above: &str,
    target: &str,
    children: &'c [ReachedChild],
) -> Option<&'c ReachedChild> {
    (wf.tasks.iter())
        .filter(|task| workflow_target(&task.value) == Some(target))
        .find_map(|task| {
            let hop = format!("`{}` → {target}", task.value.id.value);
            let route = if above.is_empty() {
                hop
            } else {
                format!("{above} · {hop}")
            };
            children.iter().find(|child| child.route == route)
        })
}

/// The child workflow a task calls, as it writes it.
fn workflow_target(task: &RawTask) -> Option<&str> {
    match &task.action {
        RawAction::Invoke(RawInvokeAction {
            target: RawInvokeTarget::Workflow(target),
            ..
        }) => Some(target.value.as_str()),
        _ => None,
    }
}

/// Whether `invoke` asks a person a question with no `default:` to answer it.
fn is_a_question(invoke: &RawInvokeAction) -> bool {
    let answered = (invoke.args.as_ref()).is_some_and(|args| args.value.get("default").is_some());
    !answered
        && invoke
            .tool()
            .is_some_and(|tool| tool.value == "nika:prompt")
}

/// The tasks of `wf` that ask a question with no `default:` and nothing to absorb its failure,
/// as written in a sentence; empty when there is none.
fn questions(wf: &RawWorkflow) -> String {
    let asks: Vec<String> = (wf.tasks.iter())
        .map(|task| &task.value)
        .filter(|task| {
            let RawAction::Invoke(invoke) = &task.action else {
                return false;
            };
            let off = (task.when.as_ref())
                .is_some_and(|when| matches!(when.value, WhenGate::Literal(false)));
            is_a_question(invoke) && !off && !absorbs(task, ASKED_IN_A_CHILD)
        })
        .map(|task| format!("`{}`", task.id.value))
        .collect();
    asks.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const CALL_MID: &str = "    invoke: { workflow: \"./mid.nika\" }\n";
    const CALL_ASK: &str = "    invoke: { workflow: \"./ask.nika\" }\n";
    const ASK: &str =
        "    invoke: { tool: \"nika:prompt\", args: { mode: confirm, message: \"Go on?\" } }\n";
    const READ: &str = "    invoke: { tool: \"nika:read\", args: { path: \"./a\" } }\n";

    fn parse(tasks: &str) -> RawWorkflow {
        nika_schema::parse(
            &format!("nika: w\ninputs:\n  go: {{ type: bool, default: true }}\ntasks:\n{tasks}"),
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses")
    }

    /// What is said of a file of these tasks, which may call `mid.nika` and `ask.nika`, of the
    /// tasks `mid` and `ask`.
    fn judged(root: &str, mid: &str, ask: &str) -> Asked {
        let wf = parse(root);
        let mut read = |path: &str| {
            let tasks = match path {
                "mid.nika" => mid,
                "ask.nika" => ask,
                _ => return Err(format!("no `{path}`")),
            };
            Ok(format!(
                "nika: c\ninputs:\n  go: {{ type: bool, default: true }}\ntasks:\n{tasks}"
            ))
        };
        let children = nika_service_execution::reached_children(&wf, "p.nika", &mut read);
        assert!(!children.is_empty(), "the premise: the children are read");
        judge(&wf, &children)
    }

    /// [`judged`] of a `call` to `mid`, whose `deeper` calls `ask`, each with these lines above.
    fn through_mid(call: &str, deeper: &str, ask: &str) -> Asked {
        judged(
            &format!("  call:\n{call}{CALL_MID}"),
            &format!("  deeper:\n{deeper}{CALL_ASK}"),
            &format!("  ask:\n{ask}"),
        )
    }

    /// A run that always comes to a child's question always fails there: not ready, and the hint
    /// gives way to the blocker, which says where to ask.
    #[test]
    fn a_child_that_always_asks_blocks_run_ready() {
        let blocker = |call: &str| {
            format!(
                "NIKA-BUILTIN-PROMPT-001 · task `{call}` calls a child that always asks a \
                 question (`ask` in `ask.nika`), and this release does not pause a run for it: \
                 take it out of the child, or give it a `default:`, and ask it in this file, in a \
                 `nika:prompt` task before `{call}`, which then runs on the answer (`when:`)"
            )
        };
        let direct = |call: &str| judged(call, "", &format!("  ask:\n{ASK}"));
        for (what, asked) in [
            ("one call down", direct(&format!("  call:\n{CALL_ASK}"))),
            ("two calls down", through_mid("", "", ASK)),
            (
                "a handler that does not cover the question's code",
                through_mid(
                    "",
                    "",
                    &format!("    on_error: {{ on_codes: [NIKA-SEC-004], recover: 1 }}\n{ASK}"),
                ),
            ),
        ] {
            assert_eq!(asked.blockers, [blocker("call")], "{what}");
            assert_eq!(asked.hints, Vec::<Hint>::new(), "{what}");
        }
        // The second call to a child is no less a call: the first one's failure is absorbed.
        let twice = direct(&format!(
            "  first:\n    on_error: {{ recover: {{}} }}\n{CALL_ASK}  second:\n{CALL_ASK}"
        ));
        assert_eq!(twice.blockers, [blocker("second")]);
        assert_eq!(twice.hints.len(), 1, "{:?}", twice.hints);
        assert_eq!(twice.hints[0].task, "first");
    }

    /// A run that can end without the question, or without losing its call, keeps the hint: the
    /// call « may fail » where the question itself is not certain, « fails » where it is.
    #[test]
    fn a_child_that_may_not_ask_keeps_its_hint_with_what_is_certain() {
        let gate = "    when: ${{ inputs.go == true }}\n";
        let recover = "    on_error: { recover: {} }\n";
        let other_code = "    on_error: { on_codes: [NIKA-SEC-004], recover: {} }\n";
        for (what, asked, fails) in [
            (
                "the question sits behind a `when:`",
                through_mid("", "", &format!("{gate}{ASK}")),
                "the call may fail there",
            ),
            (
                "the question comes after a task whose failure is skipped",
                judged(
                    &format!("  call:\n{CALL_ASK}"),
                    "",
                    &format!(
                        "  look:\n    on_error: {{ skip: true }}\n{READ}  ask:\n    after: {{ \
                         look: success }}\n{ASK}"
                    ),
                ),
                "the call may fail there",
            ),
            (
                "the call to the child that asks sits behind a `when:`",
                through_mid("", gate, ASK),
                "the call may fail there",
            ),
            (
                "the call to the child that asks is recovered",
                through_mid("", recover, ASK),
                "the call may fail there",
            ),
            (
                "the call sits behind a `when:`",
                through_mid(gate, "", ASK),
                "the call fails there",
            ),
            (
                "the call is recovered",
                through_mid(recover, "", ASK),
                "the call fails there",
            ),
            // Its child could fail on that code first, and the run then ends well.
            (
                "the call has a handler for another code",
                through_mid(other_code, "", ASK),
                "the call fails there",
            ),
        ] {
            assert_eq!(asked.blockers, Vec::<String>::new(), "{what}");
            let [hint] = asked.hints.as_slice() else {
                unreachable!("{what}, one hint: {:?}", asked.hints);
            };
            assert_eq!(
                (hint.kind, hint.task.as_str()),
                ("headless-prompt", "call"),
                "{what}"
            );
            assert!(hint.advice.contains(fails), "{what}: {}", hint.advice);
        }
    }

    #[test]
    fn a_question_below_a_call_is_said_on_the_calling_task_with_where_to_ask_it() {
        let asked = through_mid("", "", &format!("    when: ${{{{ inputs.go }}}}\n{ASK}"));
        let [hint] = asked.hints.as_slice() else {
            unreachable!("one hint, for the one child that asks: {:?}", asked.hints);
        };
        assert_eq!((hint.kind, hint.task.as_str()), ("headless-prompt", "call"));
        for part in [
            "child `ask.nika` (`call` → ./mid.nika · `deeper` → ./ask.nika) asks a question in \
             `ask`",
            "Take it out of the child, or give it a `default:`, and ask it in this file, in a \
             `nika:prompt` task before `call`",
            "let `call` run on the answer (`when:`), and pass it in `args:`",
        ] {
            assert!(hint.advice.contains(part), "{part}: {}", hint.advice);
        }
    }

    #[test]
    fn a_child_whose_question_never_fails_its_caller_adds_nothing() {
        for (what, ask) in [
            (
                "it has a default",
                "    invoke: { tool: \"nika:prompt\", args: { message: \"Go?\", default: false } }\n"
                    .to_owned(),
            ),
            (
                "its failure is absorbed",
                format!("    on_error: {{ recover: false }}\n{ASK}"),
            ),
            (
                "its failure is absorbed by its code",
                format!(
                    "    on_error: {{ on_codes: [NIKA-BUILTIN-PROMPT-001], recover: false }}\n{ASK}"
                ),
            ),
            ("it is switched off", format!("    when: false\n{ASK}")),
            (
                "it asks nothing",
                "    exec: { command: [\"true\"] }\n".to_owned(),
            ),
        ] {
            let asked = through_mid("", "", &ask);
            assert_eq!(asked.hints, Vec::<Hint>::new(), "{what}");
            assert_eq!(asked.blockers, Vec::<String>::new(), "{what}");
        }
    }
}
