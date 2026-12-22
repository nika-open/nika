// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a seat turn stopped at the permission gate counts, through the whole runtime: one call
//! of unknown cost for each turn that asked, on the leg that ran it, whatever follows the ask
//! (a pause, a second gate in the wave, an authored recovery, a fan-out, a resume). Scripted
//! seats in disposable directories: no host program, no provider.

use std::collections::BTreeMap;

use futures_util::StreamExt as _;
use nika_kernel::tool_executor::ToolResult;

use super::*;
use crate::approval::{ApprovalTicket, PausedApproval, Released};
use crate::resume::{PriorSuccess, ResumePlan, fields};

/// What one session of the scripted seat plays after its confinement beat.
#[derive(Clone, Copy)]
enum Play {
    /// So many MCP tool approvals (the one ask a person answers), then the turn completes.
    Asks(usize),
    /// One MCP tool approval of this call, then the turn completes.
    AsksFor(&'static str),
    /// An answer chunk, then no further beat: a turn in flight until it is dropped.
    Hangs,
}

/// A seat that plays what `script` says of each session, from how many sessions were opened
/// before it and the session's prompt. It keeps the prompts it was sent and the verdicts its
/// asks were answered with.
struct ScriptedSeat {
    script: fn(usize, &str) -> Play,
    prompts: Mutex<Vec<String>>,
    verdicts: Arc<Mutex<Vec<PermissionDecision>>>,
}

impl ScriptedSeat {
    fn new(script: fn(usize, &str) -> Play) -> Arc<Self> {
        Arc::new(Self {
            script,
            prompts: Mutex::new(Vec::new()),
            verdicts: Arc::new(Mutex::new(Vec::new())),
        })
    }

    /// One MCP tool approval, its verdict kept.
    fn ask(&self) -> HarnessEvent {
        super::mcp_approval(Arc::clone(&self.verdicts))
    }
}

impl DynAgentBackend for ScriptedSeat {
    fn run_agent_boxed(
        &self,
        request: HarnessRequest,
    ) -> Pin<
        Box<dyn std::future::Future<Output = Result<HarnessEventStream, HarnessError>> + Send + '_>,
    > {
        let play = {
            // The task's own text: on a workflow with `permits:`, the boundary the agent is
            // told comes first (`nika_cap::seat_preamble`), then a blank line.
            let prompt = (request.prompt.split_once("\n\n"))
                .filter(|(told, _)| told.starts_with("Nika answers every permission"))
                .map_or(request.prompt.as_str(), |(_, task)| task)
                .to_owned();
            let mut prompts = self.prompts.lock().unwrap();
            let play = (self.script)(prompts.len(), &prompt);
            prompts.push(prompt);
            play
        };
        let confined = Ok(HarnessEvent::SessionConfined {
            mode: Some("read-only".to_owned()),
            selected: true,
            unasked: "Without asking, the harness reads any file".to_owned(),
        });
        let stream: HarnessEventStream = match play {
            Play::Asks(asks) => {
                let done = Ok(HarnessEvent::Completed {
                    outcome: Box::new(HarnessOutcome::new("written")),
                });
                let beats: Vec<_> = std::iter::once(confined)
                    .chain((0..asks).map(|_| Ok(self.ask())))
                    .chain([done])
                    .collect();
                Box::pin(futures_util::stream::iter(beats))
            }
            Play::AsksFor(call) => {
                let done = Ok(HarnessEvent::Completed {
                    outcome: Box::new(HarnessOutcome::new("written")),
                });
                let ask = super::mcp_approval_of(call, Arc::clone(&self.verdicts));
                Box::pin(futures_util::stream::iter([confined, Ok(ask), done]))
            }
            Play::Hangs => {
                let chunk = Ok(HarnessEvent::MessageChunk {
                    text: "drawing".to_owned(),
                });
                let beats = futures_util::stream::iter([confined, chunk]);
                Box::pin(beats.chain(futures_util::stream::pending()))
            }
        };
        Box::pin(async move { Ok(stream) })
    }
}

/// A disposable project named `name`.
fn world(name: &str) -> World {
    let base = std::env::temp_dir().join(format!(
        "nika-harness-gate-calls-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    World(std::fs::canonicalize(&base).unwrap())
}

/// Run `yaml` on `runtime`: the outcome and the journal.
async fn run_yaml(runtime: &Seated, yaml: &str) -> (RunOutcome, Vec<Event>) {
    let wf = nika_schema::parse(
        yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "{report:?}");
    let (mut stamper, mut sink) = (DeterministicStamper::new(), VecSink::new());
    let run = runtime.run(&wf, &report, &mut stamper, &mut sink);
    // A turn left in flight must be dropped with its batch: a run that waits for it fails here.
    let outcome = tokio::time::timeout(std::time::Duration::from_secs(30), run)
        .await
        .expect("the run ends")
        .expect("the run settles");
    (outcome, sink.into_events())
}

/// The resume plan a composer folds from a leg's journal: each completed task's hashes and
/// its output.
fn plan_from(journal: &[Event]) -> ResumePlan {
    let mut plan = ResumePlan::new();
    for done in journal
        .iter()
        .filter(|e| e.kind == EventKind::TaskCompleted)
    {
        let (Some(task), Some(def), Some(input), Some(output)) = (
            done.str_field("task"),
            done.str_field(fields::DEF_HASH),
            done.str_field(fields::INPUT_HASH),
            done.str_field(fields::OUTPUT),
        ) else {
            continue;
        };
        let output = serde_json::from_str(output).expect("a journaled output is JSON");
        plan.insert(
            task.to_owned(),
            PriorSuccess::new(def.to_owned(), input.to_owned(), output),
        );
    }
    plan
}

/// The trace ids of the legs a later one continues. The host that keeps a journal names it;
/// this harness keeps its frames in memory, unnamed.
const LEGS: [&str; 2] = [
    "01a1453ed89674a2808fb8f8ae95a872",
    "01a1454faaab7077bc1287282886951d",
];

/// The ticket a composer folds from the pause a leg's journal ends on, when that pause holds one.
pub(super) fn paused_from(journal: &[Event]) -> Option<PausedApproval> {
    let pause = (journal.iter()).find(|e| e.kind == EventKind::WorkflowPaused)?;
    let opening = (journal.iter()).find(|e| e.kind == EventKind::WorkflowStarted)?;
    let ticket = ApprovalTicket::new(
        pause.str_field("approval_shown_hash")?.to_owned(),
        pause.str_field("approval_nonce")?.to_owned(),
        pause.str_field("task")?.to_owned(),
        pause.int_field("approval_minted_at_ms")?,
        u32::try_from(pause.int_field("approval_ttl_seconds").unwrap_or(0)).ok()?,
    )
    .with_released((pause.str_field(fields::APPROVAL_RELEASED)).and_then(Released::from_json));
    Some(PausedApproval::new(ticket, opening.id.uuid.to_string()))
}

/// A leg of a gated run on `seat`, pausing on its gates: the first leg when it `continues`
/// nothing, else the leg a composer builds from the paused journal it continues, that
/// journal's completed tasks as its resume plan, the ticket it paused on, its run (the trace id
/// given) named as the one continued, and the person's yes bound to the task `draw`.
fn leg(world: &World, seat: &Arc<ScriptedSeat>, continues: Option<(&[Event], &str)>) -> Seated {
    // Any image the task sends its seat reads as the same small PNG, whatever its path.
    let png = serde_json::json!({ "bytes_base64": "iVBORw0KGgoAAAANSUhEUgAAAAgAAAAI" });
    let read = ToolResult::success("tc", "read").with_structured(png);
    let seated = runtime_on(&world.0, MockToolExecutor::new().enqueue_ok(read))
        .with_prompt_pause(true)
        .with_harness_backend(seat.clone(), "tape".into())
        .expect("the project holds the seat");
    let Some((journal, run)) = continues else {
        return seated;
    };
    let yes = BTreeMap::from([("draw".to_owned(), serde_json::Value::Bool(true))]);
    seated
        .with_resume_plan(plan_from(journal))
        .with_paused_approval(paused_from(journal))
        .with_resumed_from(Some(run.to_owned()))
        .with_prompt_answers(yes)
}

/// The run a leg's opening frame says it continues.
fn continued(journal: &[Event]) -> Option<&str> {
    (journal.iter())
        .find(|e| e.kind == EventKind::WorkflowStarted)
        .and_then(|opening| opening.str_field("resumed_from"))
}

/// `(priced_calls, unpriced_calls, cost_qualifier)` of the first `kind` frame of `journal`.
fn counted(journal: &[Event], kind: EventKind) -> (Option<i64>, Option<i64>, Option<&str>) {
    let frame = (journal.iter())
        .find(|e| e.kind == kind)
        .unwrap_or_else(|| panic!("no {kind:?} frame"));
    (
        frame.int_field("priced_calls"),
        frame.int_field("unpriced_calls"),
        frame.str_field("cost_qualifier"),
    )
}

/// One seat task.
const SOLO: &str = "nika: gated\nmodel: mock/echo\npermits: {}\ntasks:\n  draw:\n    agent:\n      \
                    prompt: \"write the report\"\n";

/// A seat task that asks nothing, then the one that asks, run after it.
const BRIEFED: &str = "nika: gated\nmodel: mock/echo\npermits: {}\ntasks:\n  brief:\n    agent:\n      \
                       prompt: \"write the brief\"\n  draw:\n    after: { brief: success }\n    \
                       agent:\n      prompt: \"write the report\"\n";

/// A run a gate split counts each turn once, and a resume seeds nothing from the leg it
/// continues. The first leg's `brief` turn completes and its `draw` turn pauses at the gate:
/// two calls. The second leg is the composer's resume of that journal: `brief` is a cache hit
/// and sends no prompt, and the leg's own ledger counts the one turn it ran, with neither the
/// paused turn nor the cached turn of the leg before.
#[tokio::test]
async fn a_leg_resumed_with_the_answer_counts_only_the_turn_it_ran() {
    let world = world("resumed");
    let seat = ScriptedSeat::new(|_, prompt| Play::Asks(usize::from(prompt.contains("report"))));
    let (paused, journal) = run_yaml(&leg(&world, &seat, None), BRIEFED).await;
    let gate = (paused.paused.as_ref()).unwrap_or_else(|| panic!("no pause: {journal:?}"));
    assert_eq!(gate.task, "draw");
    let resume = leg(&world, &seat, Some((&journal, LEGS[0])));
    let (answered, events) = run_yaml(&resume, BRIEFED).await;
    assert!(answered.ok && answered.paused.is_none(), "{events:?}");
    assert_eq!(answered.cache_hits, ["brief"], "the resume plan held");
    assert_eq!(
        (continued(&journal), continued(&events)),
        (None, Some(LEGS[0])),
        "the second leg names the run it continues"
    );
    assert_eq!(
        *seat.verdicts.lock().unwrap(),
        [PermissionDecision::AllowOnce],
        "the answer granted the resumed leg's ask"
    );
    assert_eq!(
        *seat.prompts.lock().unwrap(),
        ["write the brief", "write the report", "write the report"],
        "two turns on the first leg, the answered one alone on the second"
    );
    assert_eq!(
        (
            (paused.priced_calls, paused.unpriced_calls),
            (answered.priced_calls, answered.unpriced_calls)
        ),
        ((0, 2), (0, 1)),
        "each leg counts the turns it ran"
    );
    assert_eq!(
        counted(&journal, EventKind::WorkflowPaused),
        (Some(0), Some(2), Some("unpriced"))
    );
    assert_eq!(
        counted(&events, EventKind::WorkflowCompleted),
        (Some(0), Some(1), Some("unpriced"))
    );
}

/// A gate can stop the resumed leg too: the seat asks once more than the one answer grants.
/// Three legs, each the resume of the one before, each running one turn: the first two pause
/// with one call each, the third completes with one. No leg counts another's.
#[tokio::test]
async fn a_second_pause_on_the_resumed_leg_counts_one_call_a_leg() {
    let world = world("paused-twice");
    let seat = ScriptedSeat::new(|opened, _| Play::Asks([1, 2, 1][opened.min(2)]));
    let (first, one) = run_yaml(&leg(&world, &seat, None), SOLO).await;
    let (second, two) = run_yaml(&leg(&world, &seat, Some((&one, LEGS[0]))), SOLO).await;
    let (third, three) = run_yaml(&leg(&world, &seat, Some((&two, LEGS[1]))), SOLO).await;
    assert!(first.paused.is_some() && second.paused.is_some());
    assert!(third.ok && third.paused.is_none(), "{three:?}");
    assert_eq!(
        [continued(&one), continued(&two), continued(&three)],
        [None, Some(LEGS[0]), Some(LEGS[1])],
        "each leg after the first names the one it continues"
    );
    assert_eq!(
        *seat.verdicts.lock().unwrap(),
        [PermissionDecision::AllowOnce, PermissionDecision::AllowOnce],
        "one ask granted on each resumed leg, the second leg's other ask never answered"
    );
    assert_eq!(seat.prompts.lock().unwrap().len(), 3, "one session a leg");
    assert_eq!(
        [&first, &second, &third].map(|ran| (ran.priced_calls, ran.unpriced_calls)),
        [(0, 1), (0, 1), (0, 1)]
    );
    assert_eq!(
        [
            counted(&one, EventKind::WorkflowPaused),
            counted(&two, EventKind::WorkflowPaused),
            counted(&three, EventKind::WorkflowCompleted),
        ],
        [(Some(0), Some(1), Some("unpriced")); 3]
    );
}

/// Two seat tasks of one wave both ask outside their grants. The run pauses on the first; the
/// second is no pause of its own, so it settles failed and its frame names its call. Both
/// prompts went out: the pause frame counts two calls.
#[tokio::test]
async fn two_seat_gates_in_one_wave_count_two_calls_on_the_pause() {
    let world = world("two-gates");
    let seat = ScriptedSeat::new(|_, _| Play::Asks(1));
    let yaml = format!("{SOLO}  ink:\n    agent:\n      prompt: \"ink the report\"\n");
    let (outcome, events) = run_yaml(&leg(&world, &seat, None), &yaml).await;
    let gate = outcome.paused.as_ref().expect("the run pauses");
    assert_eq!(gate.task, "draw", "the wave's first gate is the pause");
    assert_eq!(seat.prompts.lock().unwrap().len(), 2, "both turns ran");
    let failed: Vec<_> = (events.iter())
        .filter(|e| e.kind == EventKind::TaskFailed)
        .map(|e| {
            (
                e.str_field("task"),
                e.str_field("cost_unpriced"),
                e.str_field("usage_source"),
            )
        })
        .collect();
    assert_eq!(
        failed,
        [(Some("ink"), Some("subscription_quota"), Some("unreported"))]
    );
    assert_eq!(
        outcome.records["ink"].error.as_ref().unwrap().code,
        "NIKA-1806"
    );
    assert_eq!(
        counted(&events, EventKind::WorkflowPaused),
        (Some(0), Some(2), Some("unpriced"))
    );
    assert_eq!((outcome.priced_calls, outcome.unpriced_calls), (0, 2));
}

/// An authored `on_error:` claims the gate's failure as it claims any other (one with no
/// `on_codes`, which cannot name this code): no pause, the task recovers with the authored
/// value. The turn that asked was still sent: the run counts its call, and the task's frame
/// names it.
#[tokio::test]
async fn a_gate_claimed_by_on_error_recovers_and_still_counts_its_call() {
    let world = world("claimed");
    let seat = ScriptedSeat::new(|_, _| Play::Asks(1));
    let yaml = SOLO.replace(
        "    agent:\n",
        "    on_error: { recover: \"no report\" }\n    agent:\n",
    );
    let (outcome, events) = run_yaml(&leg(&world, &seat, None), &yaml).await;
    assert!(outcome.ok && outcome.paused.is_none(), "{events:?}");
    let record = &outcome.records["draw"];
    assert_eq!(record.output, serde_json::json!("no report"));
    assert_eq!(
        record.recovered_from.as_ref().map(|e| e.code.as_str()),
        Some("NIKA-1806")
    );
    assert!(seat.verdicts.lock().unwrap().is_empty(), "nothing granted");
    let done = (events.iter())
        .find(|e| e.kind == EventKind::TaskCompleted)
        .expect("the recovered task's frame");
    assert_eq!(
        (done.str_field("task"), done.str_field("cost_unpriced")),
        (Some("draw"), Some("subscription_quota"))
    );
    assert_eq!(done.field("cost_usd"), None, "unknown is never a cost");
    assert_eq!(
        counted(&events, EventKind::WorkflowCompleted),
        (Some(0), Some(1), Some("unpriced"))
    );
    assert_eq!((outcome.priced_calls, outcome.unpriced_calls), (0, 1));
}

/// A fan-out over three items on a seat, every item run to its end (`fail_fast: false`): each
/// item's turn asks, each is one call, and the run pauses on the task with three counted.
#[tokio::test]
async fn a_gate_on_every_item_of_a_fan_out_counts_each_turn() {
    let world = world("fan-all");
    let seat = ScriptedSeat::new(|_, _| Play::Asks(1));
    let yaml = SOLO.replace(
        "    agent:\n      prompt: \"write the report\"\n",
        "    for_each: { items: [\"a\", \"b\", \"c\"], fail_fast: false }\n    agent:\n      \
         prompt: \"draw ${{ item }}\"\n",
    );
    let (outcome, events) = run_yaml(&leg(&world, &seat, None), &yaml).await;
    let gate = outcome.paused.as_ref().expect("the run pauses");
    assert_eq!(gate.task, "draw");
    assert_eq!(seat.prompts.lock().unwrap().len(), 3);
    assert_eq!(
        counted(&events, EventKind::WorkflowPaused),
        (Some(0), Some(3), Some("unpriced"))
    );
    assert_eq!((outcome.priced_calls, outcome.unpriced_calls), (0, 3));
}

/// The same fan-out under its default `fail_fast`, two sibling turns in flight when the third
/// item asks: the batch stops on that gate and drops the siblings. The turn that asked is
/// counted, once. The dropped turns were prompted too and leave no record: their calls are
/// not counted, the limit the usage guide states for a dispatch cut by `fail_fast`.
#[tokio::test]
async fn a_gate_in_a_fan_out_counts_its_turn_and_not_the_siblings_it_drops() {
    let world = world("fan-dropped");
    let seat = ScriptedSeat::new(|_, prompt| {
        if prompt == "draw c" {
            Play::Asks(1)
        } else {
            Play::Hangs
        }
    });
    let yaml = SOLO.replace(
        "    agent:\n      prompt: \"write the report\"\n",
        "    for_each: { items: [\"a\", \"b\", \"c\"] }\n    agent:\n      prompt: \"draw ${{ \
         item }}\"\n",
    );
    let (outcome, events) = run_yaml(&leg(&world, &seat, None), &yaml).await;
    let gate = outcome.paused.as_ref().expect("the run pauses");
    assert_eq!(gate.task, "draw");
    assert_eq!(
        *seat.prompts.lock().unwrap(),
        ["draw a", "draw b", "draw c"],
        "the three sessions were opened before the gate stopped the batch"
    );
    assert_eq!(
        counted(&events, EventKind::WorkflowPaused),
        (Some(0), Some(1), Some("unpriced"))
    );
    assert_eq!((outcome.priced_calls, outcome.unpriced_calls), (0, 1));
}

/// The seat asks for one call on the first leg and for another on every later one: the person
/// answered the first.
const OTHER_ASK: fn(usize, &str) -> Play = |opened, _| {
    Play::AsksFor(if opened == 0 {
        "server `docs`, tool `search`"
    } else {
        "server `deploy`, tool `release`"
    })
};

/// The yes given to one call never grants another. The resumed session asks for a call the
/// person was never shown: the run pauses again, on that call, and grants nothing. The yes is
/// not spent: the ticket it was given under still binds the call it named.
#[tokio::test]
async fn a_yes_to_one_call_never_grants_another() {
    let world = world("other-ask");
    let seat = ScriptedSeat::new(OTHER_ASK);
    let (first, one) = run_yaml(&leg(&world, &seat, None), SOLO).await;
    assert!(first.paused.is_some());
    let (second, two) = run_yaml(&leg(&world, &seat, Some((&one, LEGS[0]))), SOLO).await;
    assert!(
        seat.verdicts.lock().unwrap().is_empty(),
        "the other call was never granted"
    );
    let gate = (second.paused.as_ref()).unwrap_or_else(|| panic!("no second pause: {two:?}"));
    assert_eq!(
        gate.message.as_deref(),
        Some(
            "no tool named · execute: the harness's own MCP call server `deploy`, tool `release` · one call, \
             its arguments not known to Nika"
        )
    );
    assert_eq!(
        asked_again(&two),
        Some("this is not the call the answer was given to, so that answer was not used")
    );

    // Resumed again from the first leg, on a seat that asks what was answered: the yes binds.
    let same = ScriptedSeat::new(|_, _| Play::AsksFor("server `docs`, tool `search`"));
    let (third, three) = run_yaml(&leg(&world, &same, Some((&one, LEGS[0]))), SOLO).await;
    assert!(third.ok && third.paused.is_none(), "{three:?}");
    assert_eq!(
        *same.verdicts.lock().unwrap(),
        [PermissionDecision::AllowOnce]
    );
}

/// Why the pause a leg's journal ends on puts a question again.
fn asked_again(journal: &[Event]) -> Option<&str> {
    (journal.iter())
        .find(|e| e.kind == EventKind::WorkflowPaused)
        .and_then(|pause| pause.str_field("asked_again"))
}

/// The yes to an agent's call holds in the run it was given in, once, and whenever it comes: a
/// person may answer days later. A second resume of the same pause and another run's ticket each
/// grant nothing. The run pauses again on the same call and says why.
#[tokio::test]
async fn a_yes_to_a_call_counts_once_in_its_run_and_has_no_time_limit() {
    let world = world("held-ask");
    let asks: fn(usize, &str) -> Play = |_, _| Play::Asks(1);
    let (_, one) = run_yaml(&leg(&world, &ScriptedSeat::new(asks), None), SOLO).await;
    let pause = (one.iter()).find(|e| e.kind == EventKind::WorkflowPaused);
    let window = pause.expect("a pause").field("approval_ttl_seconds");
    assert!(
        window.is_none(),
        "the pause announces no window: {window:?}"
    );
    let ticket = || paused_from(&one).expect("the pause holds a ticket");
    let spent = ticket();
    let (again, mut late, mut foreign) = (spent.clone(), ticket(), ticket());
    late.ticket.minted_at_ms -= 30 * 24 * 3_600 * 1_000;
    foreign.trace_nonce = "another run".to_owned();
    let used = "the answer to this call was already used by another resume, so it was not used \
                again";
    for (paused, why) in [
        (spent, None),
        (again, Some(used)),
        (late, None),
        (
            foreign,
            Some("the answer was given in another run, so it was not used"),
        ),
    ] {
        let seat = ScriptedSeat::new(asks);
        let resume = leg(&world, &seat, Some((&one, LEGS[0]))).with_paused_approval(Some(paused));
        let (outcome, events) = run_yaml(&resume, SOLO).await;
        assert_eq!(outcome.paused.is_some(), why.is_some(), "{events:?}");
        assert_eq!(asked_again(&events), why);
        let granted = seat.verdicts.lock().unwrap().len();
        assert_eq!(granted, usize::from(why.is_none()), "{why:?}");
    }
}

/// The items of a `for_each:` each put the same call to a person, and the run pauses once, on
/// one of them: the question names the item and says how many items a yes covers. Answered,
/// every session gets its one call, and the run completes, over one item and over three.
#[tokio::test]
async fn a_yes_to_a_fan_out_lets_the_call_through_in_each_item() {
    for (name, items, sessions) in [
        ("one", "{ items: [\"a\"] }", 1_usize),
        ("three", "{ items: [\"a\", \"b\", \"c\"] }", 3),
        (
            "all",
            "{ items: [\"a\", \"b\", \"c\"], fail_fast: false }",
            3,
        ),
    ] {
        let world = world(&format!("fan-yes-{name}"));
        let agent = "    agent:\n      prompt: ";
        let each = format!("    for_each: {items}\n{agent}\"draw ${{{{ item }}}}\"\n");
        let yaml = SOLO.replace(&format!("{agent}\"write the report\"\n"), &each);
        let asks: fn(usize, &str) -> Play = |_, _| Play::Asks(1);
        let (first, one) = run_yaml(&leg(&world, &ScriptedSeat::new(asks), None), &yaml).await;
        let question = first
            .paused
            .as_ref()
            .and_then(|pause| pause.message.clone());
        let question = question.expect("the run pauses on a question");
        let covers = match sessions {
            1 => "· a yes lets one such call through in the one item of this list".to_owned(),
            many => {
                format!(
                    "· a yes lets one such call through in each of the {many} items of this list"
                )
            }
        };
        assert!(
            question.starts_with("for_each item [") && question.ends_with(&covers),
            "{question}"
        );
        let seat = ScriptedSeat::new(asks);
        let (second, two) = run_yaml(&leg(&world, &seat, Some((&one, LEGS[0]))), &yaml).await;
        assert!(second.ok && second.paused.is_none(), "{name}: {two:?}");
        assert_eq!(
            *seat.verdicts.lock().unwrap(),
            vec![PermissionDecision::AllowOnce; sessions]
        );
    }
}

/// [`SOLO`] once for each item of `list`, the text the file gives as its `for_each:`.
fn over(list: &str) -> String {
    let agent = "    agent:\n      prompt: ";
    let each = format!("    for_each: {{ items: {list} }}\n{agent}\"draw ${{{{ item }}}}\"\n");
    SOLO.replace(&format!("{agent}\"write the report\"\n"), &each)
}

/// The yes given to an agent's call holds for the task and the items the question was asked over.
/// The task edited, another image sent to it, its permits widened, another list or a longer one:
/// the call the person approved is not that one, so the run pauses again, lets nothing through and names what
/// changed. The answer to the new question lets the call through, in each item it was asked over.
#[tokio::test]
async fn a_yes_to_a_call_holds_for_the_task_and_the_items_it_was_asked_over() {
    let asks: fn(usize, &str) -> Play = |_, _| Play::Asks(1);
    let edited = "task `draw` was edited since the question was asked";
    let named = |names: &str| {
        let file = over("\"${{ const.names }}\"");
        file.replace(
            "tasks:\n",
            &format!("const: {{ names: {names} }}\ntasks:\n"),
        )
    };
    let sends = |image: &str| {
        let file = SOLO.replace("{}", "{ fs: { read: [\"./refs/**\"] } }");
        format!("{file}      vision: [{{ source: file, path: \"{image}\" }}]\n")
    };
    let sends_named = |image: &str| {
        let named = format!("const: {{ picture: \"{image}\" }}\ntasks:\n");
        sends("${{ const.picture }}").replace("tasks:\n", &named)
    };
    for (at, (asked, answered, why, sessions)) in [
        (
            SOLO.to_owned(),
            SOLO.replace("write the report", "delete every page"),
            edited,
            1,
        ),
        (sends("./refs/a.png"), sends("./refs/b.png"), edited, 1),
        (
            sends_named("./refs/a.png"),
            sends_named("./refs/b.png"),
            "`const.picture` has changed since the question was asked",
            1,
        ),
        (
            SOLO.to_owned(),
            SOLO.replace("permits: {}", "permits: { exec: true }"),
            "the permits task `draw` uses have changed since the question was asked",
            1,
        ),
        (over("[\"a\", \"b\"]"), over("[\"x\", \"y\"]"), edited, 2),
        (over("[\"a\"]"), over("[\"a\", \"b\", \"c\"]"), edited, 3),
        (
            named("[\"a\"]"),
            named("[\"a\", \"b\"]"),
            "`const.names` has changed and the items of task `draw` have changed since the question \
             was asked",
            2,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let world = world(&format!("asked-over-{at}"));
        let (_, one) = run_yaml(&leg(&world, &ScriptedSeat::new(asks), None), &asked).await;
        let seat = ScriptedSeat::new(asks);
        let resume = leg(&world, &seat, Some((&one, LEGS[0])));
        let (second, two) = run_yaml(&resume, &answered).await;
        let granted = seat.verdicts.lock().unwrap().len();
        assert_eq!(granted, 0, "{at}: a call nobody was asked about");
        assert!(second.paused.is_some(), "{at}: {two:?}");
        let said = asked_again(&two).expect("the pause says why");
        assert!(said.starts_with(why), "{at}: {said}");
        assert!(
            said.contains("must stay the same from the question to the answer"),
            "{at}: {said}"
        );

        let seat = ScriptedSeat::new(asks);
        let resume = leg(&world, &seat, Some((&two, LEGS[1])));
        let (third, three) = run_yaml(&resume, &answered).await;
        assert!(third.ok && third.paused.is_none(), "{at}: {three:?}");
        assert_eq!(
            *seat.verdicts.lock().unwrap(),
            vec![PermissionDecision::AllowOnce; sessions]
        );
    }
}

/// An answer that is neither a yes nor a no grants nothing, and the next pause says so.
#[tokio::test]
async fn an_answer_that_cannot_be_read_says_so() {
    let world = world("a-word");
    let asks: fn(usize, &str) -> Play = |_, _| Play::Asks(1);
    let (_, one) = run_yaml(&leg(&world, &ScriptedSeat::new(asks), None), SOLO).await;
    let seat = ScriptedSeat::new(asks);
    let unread = BTreeMap::from([("draw".to_owned(), serde_json::json!("sure"))]);
    let resume = leg(&world, &seat, Some((&one, LEGS[0]))).with_prompt_answers(unread);
    let (outcome, events) = run_yaml(&resume, SOLO).await;
    assert!(outcome.paused.is_some() && seat.verdicts.lock().unwrap().is_empty());
    assert_eq!(
        asked_again(&events),
        Some(
            "the answer given to this call is not a yes or a no (`true`, `false`, `yes` or \
             `no`), so it was not used"
        )
    );
}

/// One yes lets one call through, and a resumed session starts over: an agent that makes two
/// such calls pauses on its second one however often it is answered. The pause after a call was
/// let through says so, whether it is the same call or another, and says the way out.
#[tokio::test]
async fn an_agent_that_asks_twice_is_told_why_it_pauses_again() {
    let world = world("asks-twice");
    let twice = ScriptedSeat::new(|_, _| Play::Asks(2));
    let (first, one) = run_yaml(&leg(&world, &twice, None), SOLO).await;
    assert!(first.paused.is_some());
    assert_eq!(asked_again(&one), None, "the first question is new");
    let mut from = one;
    for round in 1..=2 {
        let (outcome, events) = run_yaml(&leg(&world, &twice, Some((&from, LEGS[0]))), SOLO).await;
        assert!(outcome.paused.is_some(), "round {round}");
        assert_eq!(twice.verdicts.lock().unwrap().len(), round, "one a leg");
        let why = asked_again(&events).expect("the pause says why");
        assert!(
            why.starts_with("this agent asked for this call a second time"),
            "{why}"
        );
        assert!(
            why.contains("split the work into two tasks") && why.contains("`permits:`"),
            "{why}"
        );
        from = events;
    }
}

/// An answer handed to a run nobody was asked in grants nothing: there is no question it could
/// have answered. The run pauses at the agent's first ask.
#[tokio::test]
async fn an_answer_with_no_paused_ask_grants_nothing() {
    let world = world("no-ask-yet");
    let seat = ScriptedSeat::new(|_, _| Play::Asks(1));
    let yes = BTreeMap::from([("draw".to_owned(), serde_json::Value::Bool(true))]);
    let fresh = leg(&world, &seat, None).with_prompt_answers(yes);
    let (outcome, events) = run_yaml(&fresh, SOLO).await;
    assert!(
        seat.verdicts.lock().unwrap().is_empty(),
        "an unasked yes granted a call"
    );
    let gate = (outcome.paused.as_ref()).unwrap_or_else(|| panic!("no pause: {events:?}"));
    assert_eq!(gate.task, "draw");
    let why = asked_again(&events).expect("the pause says the answer was not used");
    assert!(why.contains("matches no recorded question"), "{why}");
}
