// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use super::*;

#[test]
fn try_rehearsal_slug_reads_the_staged_room() {
    assert_eq!(
        try_rehearsal_slug("/tmp/nika-try-competitor-radar/competitor-radar.nika"),
        Some("competitor-radar")
    );
    assert_eq!(
        try_rehearsal_slug("/tmp/nika-try-01-hello/01-hello.nika"),
        Some("01-hello")
    );
    assert_eq!(
        try_rehearsal_slug("hello.nika"),
        None,
        "a workspace run is not a try rehearsal"
    );
    assert_eq!(
        try_own_file_line("competitor-radar"),
        "rehearsal · competitor-radar. read its source: nika try competitor-radar --source · explore authoring skeletons: nika compile --list"
    );
}

/// #1633 · a paused rehearsal teaches the try door it can take: the
/// card's `nika run --answer … FILE` named a discarded room. Both
/// answer shapes move, a nested slug keeps its `/`, and a workspace
/// run keeps the run door.
#[test]
fn a_paused_try_rehearsal_answers_on_the_try_door() {
    let theme = crate::Theme::new(false, false, false);
    let card = |events: Vec<nika_event::Event>| {
        let mut view = crate::RunView::new();
        for event in events {
            view.apply(&event);
        }
        crate::display::render::stream_summary(&view, &theme, &[])
    };
    let staged = "/tmp/nika-try-release-notes/release-notes.nika";
    let confirm = try_answer_door(staged, "summarize", "", card(crate::demo::paused())).join("\n");
    assert!(
        confirm.contains(
            "answer: nika try release-notes --answer summarize=true  \
             (true or yes · false or no)"
        ),
        "{confirm}"
    );
    assert!(
        !confirm.contains("nika run --answer") && !confirm.contains("FILE"),
        "{confirm}"
    );
    let input_gate = {
        use nika_types::resource::{KeyValue, Value};
        let mut events = crate::demo::paused();
        events.pop();
        events.push(
            crate::demo::bare_event(nika_event::EventKind::WorkflowPaused, 4400)
                .with_field(KeyValue::new("task", Value::String("approve".to_owned())))
                .with_field(KeyValue::new("mode", Value::String("input".to_owned()))),
        );
        events
    };
    let input = try_answer_door(staged, "approve", "", card(input_gate)).join("\n");
    assert!(
        input.contains("answer: nika try release-notes --answer approve=\"your answer\""),
        "{input}"
    );
    assert!(!input.contains("FILE"), "{input}");
    let nested = "/tmp/nika-try-snippets-weekly-radar/snippets-weekly-radar.nika";
    let nested = try_answer_door(nested, "summarize", "", card(crate::demo::paused())).join("\n");
    assert!(
        nested.contains("nika try snippets/weekly-radar --answer summarize=true"),
        "the slug the verb accepts, not the room's stem: {nested}"
    );
    let owned = try_answer_door("gate.nika", "summarize", "", card(crate::demo::paused()));
    assert_eq!(
        owned,
        card(crate::demo::paused()),
        "a workspace run keeps the run door"
    );
}

/// Review round 1 · `nika try release-notes --model self --var
/// announce=true` paused on `approve`, and its door dropped both flags:
/// pasted, it reran on the mock seat with `announce` back to false. The
/// door carries the try verb's own flags — `self` as typed, never the
/// resolved seat.
#[test]
fn the_try_door_carries_the_rehearsal_flags() {
    let carry = try_carry(
        Some("self"),
        None,
        &["announce=true".to_owned()],
        None,
        (&[], None),
    );
    assert_eq!(carry, " --var announce=true --model self");
    let theme = crate::Theme::new(false, false, false);
    let mut view = crate::RunView::new();
    for event in crate::demo::paused() {
        view.apply(&event);
    }
    let card = crate::display::render::stream_summary(&view, &theme, &[]);
    let door = try_answer_door(
        "/tmp/nika-try-release-notes/release-notes.nika",
        "summarize",
        &carry,
        card,
    )
    .join("\n");
    assert!(
        door.contains(
            "answer: nika try release-notes --var announce=true --model self \
             --answer summarize=true"
        ),
        "{door}"
    );
    let every = try_carry(
        Some("openai/gpt-5.2"),
        Some("api"),
        &["topic=two words".to_owned()],
        Some(0.05),
        (
            &["first=yes".to_owned()],
            Some(std::path::Path::new("t.ndjson")),
        ),
    );
    assert_eq!(
        every,
        " --var 'topic=two words' --model openai/gpt-5.2 --access api \
         --max-cost-usd 0.05 --resume t.ndjson --answer first=yes"
    );
    assert_eq!(try_carry(None, None, &[], None, (&[], None)), "");
    assert_eq!(
        super::super::epilogue::unsafe_to_paste(&format!("nika try x{every}")),
        None,
        "every carried word is paste-safe"
    );
}

#[test]
fn try_gate_request_is_none_when_neither_flag_is_set() {
    assert!(try_gate_request(&[], None, None).is_none());
}

#[test]
fn try_gate_request_preseeds_answers_without_a_trace() {
    let req =
        try_gate_request(&["approve=true".into()], None, None).expect("answers-only is a request");
    assert_eq!(req.answers, ["approve=true"]);
    assert!(req.trace.is_none(), "C01 one-pass gate has no --resume");
    assert!(req.from.is_none());
    assert!(req.compat.is_none());
    assert!(!req.allow_unverified);
}

#[test]
fn try_gate_request_pins_a_relative_resume_to_the_operator_cwd() {
    let cwd = std::path::Path::new("/tmp/op");
    let req = try_gate_request(&[], Some(std::path::Path::new("t.ndjson")), Some(cwd))
        .expect("resume is a request");
    assert_eq!(
        req.trace.as_deref(),
        Some(std::path::Path::new("/tmp/op/t.ndjson"))
    );
}

#[test]
fn try_gate_request_keeps_an_absolute_resume() {
    let abs = std::path::Path::new("/abs/t.ndjson");
    let req = try_gate_request(&[], Some(abs), Some(std::path::Path::new("/tmp/op")))
        .expect("resume is a request");
    assert_eq!(req.trace.as_deref(), Some(abs));
}

/// A failed verdict carrying one typed task error (the policy's input).
fn failed(code: &str, message: &str) -> RunVerdict {
    RunVerdict {
        code: exit::WORKFLOW,
        failure: Some(nika_runtime::TaskErrorRecord::new(code, message, false)),
        paused: None,
        trace: None,
        settled: true,
    }
}

/// The rescue-tip policy (pure · the heart of the UX decision) is
/// keyed on the failure KIND (#145): only an infer/provider failure
/// earns the mock-preview nudge; a missing program names the real
/// dependency instead of suggesting a model swap that cannot fix it.
#[test]
fn example_tip_keys_on_the_failure_kind() {
    let infer = failed("NIKA-INFER-001", "provider call failed: model not found");
    // FAIL on infer + no override + a local model → the right nudge.
    let tip = example_tip("01-hello", &infer, false, "ollama/llama3.1")
        .expect("the infer failure earns the mock-preview nudge");
    // V5: `try` rehearses on the mock model by default — the rescue
    // line is the bare command again, no `--model` flag to teach.
    assert!(tip.contains("nika try 01-hello"), "{tip}");
    // #1605 · the mock replaces the model, not the network.
    assert!(
        tip.contains("preview this example on the mock model"),
        "{tip}"
    );
    assert!(!tip.contains("offline"), "{tip}");
    // A clean run never needs the tip.
    let ok = RunVerdict::bare(exit::OK);
    assert!(example_tip("01-hello", &ok, false, "ollama/llama3.1").is_none());
    // The user already overrode the model · suggesting it again is noise.
    assert!(example_tip("01-hello", &infer, true, "ollama/llama3.1").is_none());
    // mock/echo needs no provider · a failure there is a real bug, not
    // a missing local model — so the mock-preview tip would mislead.
    assert!(example_tip("01-hello", &infer, false, "mock/echo").is_none());
    // No envelope model (a parse miss) · the nudge would mislead.
    assert!(example_tip("01-hello", &infer, false, "").is_none());
}

/// THE misdirection pin (#145 operator finding): an exec `program not
/// found` — even on an example that ALSO declares a model — must name
/// the missing program, never the mock-model swap.
#[test]
fn example_tip_exec_failure_names_the_program_not_the_model() {
    let exec = failed("NIKA-EXEC-002", "program not found: cargo test");
    let tip = example_tip("03-exec-pipeline", &exec, false, "ollama/llama3.1")
        .expect("the missing program earns its own tip");
    assert!(tip.contains("`cargo test`"), "{tip}");
    assert!(
        !tip.contains("mock/echo"),
        "no model swap for a missing binary: {tip}"
    );
    // #1605 · the shelf holds examples that fetch: none is
    // « offline-friendly » by being on it.
    assert!(
        tip.contains("install it, or browse the other examples → nika try"),
        "{tip}"
    );
    assert!(!tip.contains("offline"), "{tip}");
    // An unparseable exec message still teaches, generically.
    let vague = failed("NIKA-EXEC-002", "spawn refused");
    let tip = example_tip("03-exec-pipeline", &vague, false, "ollama/llama3.1")
        .expect("the exec class still explains itself");
    assert!(tip.contains("nika try"), "{tip}");
    assert!(!tip.contains("mock/echo"), "{tip}");
}

/// Failure classes neither a model swap nor an install would rescue
/// (builtin errors · workflow-level breaches with no failed record)
/// stay silent — a tip that cannot help is noise.
#[test]
fn example_tip_stays_silent_on_unrescuable_classes() {
    let builtin = failed("NIKA-BUILTIN-READ-001", "cannot read ./missing.json");
    assert!(example_tip("01-hello", &builtin, false, "ollama/llama3.1").is_none());
    // A workflow-level failure with no failed task record (typed-output
    // breach) carries nothing to key on — silence, not a guess.
    let bare_fail = RunVerdict::bare(exit::WORKFLOW);
    assert!(example_tip("01-hello", &bare_fail, false, "ollama/llama3.1").is_none());
}

/// A sandbox refusal must not invent a missing binary or exit status.
#[test]
fn example_tip_seatbelt_preserves_the_actual_cause() {
    let belt = failed(
        "NIKA-SEC-001",
        "command blocked: seatbelt refused the confined process (status 128)",
    );
    let git = example_tip("standup-digest", &belt, true, "mock/echo")
        .expect("C06 must teach even under --model");
    assert!(git.contains("`git`"), "{git}");
    assert!(git.contains("nika compile --list"), "{git}");
    assert!(!git.contains("has no"), "{git}");
    assert!(!git.contains("exit 127"), "{git}");
    assert!(!git.contains("empty log"), "{git}");
    assert!(example_tip("03-exec-pipeline", &belt, true, "mock/echo").is_none());
    assert!(example_tip("snippets/run", &belt, true, "mock/echo").is_none());
    assert!(
        example_tip("01-hello", &belt, true, "mock/echo").is_none(),
        "first-shelf jobs have no recover hint"
    );
}

fn parsed(yaml: &str) -> nika_schema::raw::RawWorkflow {
    nika_schema::parse(
        yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("fixture parses")
}

/// #1605 · the mock seat replaces the model, never the
/// network: the try card names every `permits.net.http` host, in the
/// declared order, and says nothing when no host is declared or the
/// seat is a real model.
#[test]
fn the_try_card_names_the_hosts_a_mock_rehearsal_reaches() {
    let fetch = parsed(
        "nika: two-hosts\npermits:\n  tools: [\"nika:fetch\"]\n  net: { http: [\"nika.sh\", \"docs.nika.sh\"] }\ntasks:\n  page:\n    invoke: { tool: \"nika:fetch\", args: { url: \"https://nika.sh\" } }\n",
    );
    assert_eq!(declared_hosts(&fetch), ["nika.sh", "docs.nika.sh"]);
    assert_eq!(
        try_reach_line(&fetch, Some("mock/echo")).as_deref(),
        Some("may reach: nika.sh · docs.nika.sh — the mock replaces the model, not the network")
    );
    assert_eq!(
        try_reach_line(&fetch, Some("ollama/qwen3")),
        None,
        "a real seat promises nothing offline"
    );
    assert_eq!(
        try_reach_line(&fetch, None),
        None,
        "`--model self` on a file with no model is no mock rehearsal"
    );

    let own_mock = parsed(
        "nika: own-mock\nmodel: mock/echo\npermits:\n  tools: [\"nika:fetch\"]\n  net: { http: [\"nika.sh\"] }\ntasks:\n  page:\n    invoke: { tool: \"nika:fetch\", args: { url: \"https://nika.sh\" } }\n",
    );
    assert_eq!(
        try_reach_line(&own_mock, None).as_deref(),
        Some("may reach: nika.sh — the mock replaces the model, not the network"),
        "`--model self` on a mock `model:` is still a mock rehearsal"
    );

    for quiet in [
        "nika: no-permits\ntasks:\n  t:\n    infer: { prompt: hi, max_tokens: 10 }\n",
        "nika: no-net\npermits:\n  tools: [\"nika:jq\"]\ntasks:\n  t:\n    infer: { prompt: hi, max_tokens: 10 }\n",
        "nika: empty-net\npermits:\n  net: { http: [] }\ntasks:\n  t:\n    infer: { prompt: hi, max_tokens: 10 }\n",
    ] {
        let wf = parsed(quiet);
        assert!(declared_hosts(&wf).is_empty(), "{quiet}");
        assert_eq!(try_reach_line(&wf, Some("mock/echo")), None, "{quiet}");
    }
}

/// A seat is the mock when the provider registry would run it on the mock: the provider
/// before the first `/` is read by catalogue id under any letter case, never by a
/// lowercase prefix. A provider whose name only starts with `mock`, a model named
/// `mock`, and a seat with no provider are not the mock.
#[test]
fn a_mock_seat_is_read_as_the_provider_registry_reads_it() {
    for mock in ["mock/echo", "Mock/echo", "MOCK/ECHO", "mOcK/anything"] {
        assert!(is_mock_seat(mock), "{mock}");
    }
    for real in [
        "ollama/qwen3",
        "ollama/mock",
        "mockery/echo",
        "mock",
        "Mock",
        "",
        "/echo",
        "openai/gpt-5.2",
    ] {
        assert!(!is_mock_seat(real), "{real}");
    }
    let fetch = parsed(
        "nika: cased\npermits:\n  tools: [\"nika:fetch\"]\n  net: { http: [\"nika.sh\"] }\ntasks:\n  page:\n    invoke: { tool: \"nika:fetch\", args: { url: \"https://nika.sh\" } }\n",
    );
    assert_eq!(
        try_reach_line(&fetch, Some("Mock/echo")).as_deref(),
        Some("may reach: nika.sh — the mock replaces the model, not the network"),
        "`--model Mock/echo` rehearses on the mock"
    );
    let own_mock = parsed(
        "nika: own-cased\nmodel: MOCK/echo\npermits:\n  tools: [\"nika:fetch\"]\n  net: { http: [\"nika.sh\"] }\ntasks:\n  page:\n    invoke: { tool: \"nika:fetch\", args: { url: \"https://nika.sh\" } }\n",
    );
    assert!(
        try_reach_line(&own_mock, None).is_some(),
        "`--model self` on a `MOCK/echo` model is a mock rehearsal"
    );
}

/// The same law over the shipped shelf: every embedded example's try
/// card names exactly its declared hosts under the default seat, and
/// the measured #1605 cases read what they reach.
#[test]
fn every_shelf_example_names_exactly_its_declared_hosts() {
    let seat = crate::verbs::examples::rehearsal_seat(None);
    let mut named = 0;
    for slug in nika_pack::example_slugs() {
        let yaml = nika_pack::example(&slug).expect("listed slug embeds");
        let wf = parsed(yaml);
        let hosts = declared_hosts(&wf);
        match try_reach_line(&wf, seat) {
            Some(line) => {
                named += 1;
                assert_eq!(
                    line,
                    format!(
                        "may reach: {} — the mock replaces the model, not the network",
                        hosts.join(" · ")
                    ),
                    "{slug}"
                );
            }
            None => assert!(hosts.is_empty(), "{slug} declares {hosts:?} but names none"),
        }
    }
    assert!(named > 0, "the shelf holds examples that fetch");
    for (slug, want) in [
        ("snippets/use-a-tool", "may reach: nika.sh"),
        ("snippets/weekly-radar", "may reach: hnrss.org"),
        (
            "ceo-monday-brief",
            "may reach: hn.algolia.com · hooks.slack.com",
        ),
    ] {
        let wf = parsed(nika_pack::example(slug).expect("measured example ships"));
        let line = try_reach_line(&wf, seat).expect("a fetching rehearsal names its hosts");
        assert!(line.starts_with(&format!("{want} — ")), "{slug}: {line}");
    }
    let hello = parsed(nika_pack::example("01-hello").expect("hello ships"));
    assert_eq!(
        try_reach_line(&hello, seat),
        None,
        "01-hello declares no host"
    );
}

/// #1593 · `model-bench` pins a model on each of its three asks, and the
/// mock seat replaced only the default model, so its rehearsal called all
/// three. On the default seat, or a mock seat typed under any letter case,
/// it is refused before any call, naming each pinned task and the door that
/// runs the file on those seats with the operator's other flags; a real seat
/// or `self` runs as asked.
#[test]
fn a_mock_rehearsal_refuses_the_tasks_that_pin_their_own_model() {
    let bench = nika_pack::example("model-bench").expect("model-bench ships");
    let self_carry = own_seat_carry(None, &[], Some(0.05), (&[], None));
    let want = |seat: &str| {
        format!(
            "nika try: `model-bench` cannot rehearse on {seat}: a task's own \
             `model:` outranks the rehearsal seat, so these tasks keep their own seat:\n  \
             ask_incumbent · ollama/qwen2.5:14b\n  \
             ask_challenger · ollama/llama3.2:3b\n  \
             ask_tiny · ollama/qwen2.5:0.5b\n\
             nothing ran. on those seats: nika try model-bench --model self \
             --max-cost-usd 0.05"
        )
    };
    for (flag, typed) in [
        (None, "mock/echo"),
        (Some("mock/echo"), "mock/echo"),
        (Some("Mock/echo"), "Mock/echo"),
        (Some("MOCK/qwen"), "MOCK/qwen"),
    ] {
        let seat = crate::verbs::examples::rehearsal_seat(flag);
        assert_eq!(
            pinned_seat_refusal("model-bench", bench, seat, &[], &self_carry),
            Some(want(typed)),
            "{flag:?}"
        );
    }
    let want = want("mock/echo");
    let want = want.as_str();
    assert_eq!(
        pinned_seat_refusal(
            "model-bench.nika",
            bench,
            Some("mock/echo"),
            &[],
            &self_carry
        )
        .as_deref(),
        Some(want),
        "the door names the slug the verb takes"
    );
    for real in [Some("self"), Some("ollama/qwen3")] {
        let seat = crate::verbs::examples::rehearsal_seat(real);
        assert_eq!(
            pinned_seat_refusal("model-bench", bench, seat, &[], &self_carry),
            None,
            "{real:?}"
        );
    }
    assert_eq!(
        super::super::epilogue::unsafe_to_paste(&format!("nika try model-bench{self_carry}")),
        None,
        "the door pastes"
    );
}

/// The refusal's door runs the file on its own seats, so it carries the
/// rehearsal's other flags and never `--access mock`: that pin serves the
/// mock seat only, and the door would be refused in turn. Any other pin
/// rides as typed.
#[test]
fn the_door_to_the_files_own_seats_drops_the_mock_access_pin() {
    let gate: (&[String], Option<&std::path::Path>) = (&[], None);
    let vars = ["topic=two words".to_owned()];
    assert_eq!(
        own_seat_carry(Some("mock"), &vars, Some(0.05), gate),
        " --var 'topic=two words' --model self --max-cost-usd 0.05"
    );
    assert_eq!(
        own_seat_carry(Some("mock"), &[], None, gate),
        " --model self"
    );
    for kept in ["local", "api", "ollama"] {
        assert_eq!(
            own_seat_carry(Some(kept), &[], None, gate),
            format!(" --model self --access {kept}"),
            "{kept}"
        );
    }
    let bench = nika_pack::example("model-bench").expect("model-bench ships");
    let door = own_seat_carry(Some("mock"), &[], None, gate);
    let refusal = pinned_seat_refusal("model-bench", bench, Some("mock/echo"), &[], &door)
        .expect("the mock seat refuses model-bench");
    assert!(
        refusal.ends_with("\nnothing ran. on those seats: nika try model-bench --model self"),
        "{refusal}"
    );
}

/// #1593 · which task `model:` a mock seat cannot stand in for: a real seat
/// written on an `infer:` or an `agent:` task, an expression whose default
/// is a real seat, and an expression nothing before the run decides. A task
/// with no `model:`, a mock one under any letter case, and an expression
/// whose declared default is a mock seat rehearse on it. An input the run
/// binds decides its expression both ways: a mock seat clears it, a real
/// one pins it. Each pinned task carries the seat known before the run, or
/// none when only the run decides it.
#[test]
fn only_a_task_model_the_mock_cannot_stand_in_for_is_pinned() {
    let no_vars = std::collections::BTreeMap::new();
    let seat = |s: &str| Some(s.to_owned());
    let wf = parsed(concat!(
        "nika: seats\n",
        "model: openai/gpt-5.2\n",
        "inputs:\n",
        "  rehearsal: { type: string, required: false, default: \"mock/echo\" }\n",
        "  live: { type: string, required: false, default: \"openai/gpt-5.2\" }\n",
        "  seat: { type: string }\n",
        "tasks:\n",
        "  envelope:\n",
        "    infer: { prompt: hi, max_tokens: 10 }\n",
        "  mocked:\n",
        "    infer: { prompt: hi, max_tokens: 10, model: mock/echo }\n",
        "  shouted:\n",
        "    infer: { prompt: hi, max_tokens: 10, model: MOCK/echo }\n",
        "  by_default:\n",
        "    infer: { prompt: hi, max_tokens: 10, model: '${{ inputs.rehearsal }}' }\n",
        "  pinned:\n",
        "    infer: { prompt: hi, max_tokens: 10, model: ollama/llama3.2 }\n",
        "  looped:\n",
        "    agent: { prompt: go, tools: [], model: openai/gpt-5.2 }\n",
        "  live_default:\n",
        "    infer: { prompt: hi, max_tokens: 10, model: '${{ inputs.live }}' }\n",
        "  bound_at_run:\n",
        "    infer: { prompt: hi, max_tokens: 10, model: '${{ inputs.seat }}' }\n",
    ));
    assert_eq!(
        pinned_seats(&wf, &no_vars),
        [
            ("pinned", "ollama/llama3.2", seat("ollama/llama3.2")),
            ("looped", "openai/gpt-5.2", seat("openai/gpt-5.2")),
            ("live_default", "${{ inputs.live }}", seat("openai/gpt-5.2")),
            ("bound_at_run", "${{ inputs.seat }}", None),
        ]
    );
    let bound = std::collections::BTreeMap::from([
        ("seat".to_owned(), serde_json::json!("Mock/echo")),
        ("rehearsal".to_owned(), serde_json::json!("openai/gpt-5.2")),
    ]);
    assert_eq!(
        pinned_seats(&wf, &bound),
        [
            (
                "by_default",
                "${{ inputs.rehearsal }}",
                seat("openai/gpt-5.2")
            ),
            ("pinned", "ollama/llama3.2", seat("ollama/llama3.2")),
            ("looped", "openai/gpt-5.2", seat("openai/gpt-5.2")),
            ("live_default", "${{ inputs.live }}", seat("openai/gpt-5.2")),
        ]
    );
    let unpinned = parsed(
        "nika: unpinned\nmodel: openai/gpt-5.2\ntasks:\n  a:\n    infer: { prompt: hi, max_tokens: 10 }\n  b:\n    infer: { prompt: hi, max_tokens: 10, model: mock/echo }\n  c:\n    agent: { prompt: go, tools: [], model: Mock/echo }\n",
    );
    assert_eq!(
        pinned_seats(&unpinned, &no_vars),
        Vec::<PinnedSeat<'_>>::new()
    );
}

/// The refusal says only what is known of each seat before the run: a seat
/// written as is, an expression with the seat it resolves to, and an
/// expression nothing before the run resolves, which could name any model,
/// as decided only at run.
#[test]
fn a_refusal_row_says_only_what_is_known_of_its_seat() {
    let yaml = concat!(
        "nika: rows\n",
        "inputs:\n",
        "  live: { type: string, required: false, default: \"openai/gpt-5.2\" }\n",
        "  seat: { type: string }\n",
        "tasks:\n",
        "  written:\n",
        "    infer: { prompt: hi, max_tokens: 10, model: ollama/llama3.2 }\n",
        "  resolved:\n",
        "    infer: { prompt: hi, max_tokens: 10, model: '${{ inputs.live }}' }\n",
        "  unbound:\n",
        "    infer: { prompt: hi, max_tokens: 10, model: '${{ inputs.seat }}' }\n",
    );
    assert_eq!(
        pinned_seat_refusal("rows", yaml, Some("mock/echo"), &[], "").as_deref(),
        Some(
            "nika try: `rows` cannot rehearse on mock/echo: a task's own `model:` \
             outranks the rehearsal seat, so these tasks keep their own seat:\n  \
             written · ollama/llama3.2\n  \
             resolved · ${{ inputs.live }} → openai/gpt-5.2\n  \
             unbound · ${{ inputs.seat }} → decided only at run\n\
             nothing ran. on those seats: nika try rows"
        )
    );
    let run_vars = ["seat=ollama/qwen3".to_owned()];
    let decided = pinned_seat_refusal("rows", yaml, Some("mock/echo"), &run_vars, "")
        .expect("a real seat bound by --var is refused");
    assert!(
        decided.contains("\n  unbound · ${{ inputs.seat }} → ollama/qwen3\n"),
        "a seat a --var decides prints with its expression: {decided}"
    );
    assert!(!decided.contains("decided only at run"), "{decided}");
}

/// #1593 · the refusal judges the `--var` pairs the run would bind:
/// `--var seat=mock/echo` clears the task that reads it, `--var
/// rehearsal=<real seat>` pins the task whose default was the mock, and a
/// pair the run cannot bind (malformed, or naming no input) is left to the
/// run's own refusal, which also comes before any call.
#[test]
fn a_bound_var_decides_the_seat_the_mock_rehearsal_judges() {
    let yaml = concat!(
        "nika: bound\n",
        "inputs:\n",
        "  rehearsal: { type: string, required: false, default: \"mock/echo\" }\n",
        "  seat: { type: string }\n",
        "tasks:\n",
        "  by_default:\n",
        "    infer: { prompt: hi, max_tokens: 10, model: '${{ inputs.rehearsal }}' }\n",
        "  bound_at_run:\n",
        "    infer: { prompt: hi, max_tokens: 10, model: '${{ inputs.seat }}' }\n",
    );
    let refusal = |pinned: &str| {
        format!(
            "nika try: `bound` cannot rehearse on mock/echo: a task's own `model:` \
             outranks the rehearsal seat, so these tasks keep their own seat:\n  {pinned}\n\
             nothing ran. on those seats: nika try bound"
        )
    };
    for (pairs, want) in [
        (
            vec![],
            Some(refusal(
                "bound_at_run · ${{ inputs.seat }} → decided only at run",
            )),
        ),
        (vec!["seat=mock/echo"], None),
        (vec!["seat=MOCK/echo"], None),
        (
            vec!["seat=mock/echo", "rehearsal=openai/gpt-5.2"],
            Some(refusal(
                "by_default · ${{ inputs.rehearsal }} → openai/gpt-5.2",
            )),
        ),
        (vec!["seat"], None),
        (vec!["ghost=mock/echo"], None),
    ] {
        let run_vars: Vec<String> = pairs.iter().map(|p| (*p).to_owned()).collect();
        assert_eq!(
            pinned_seat_refusal("bound", yaml, Some("mock/echo"), &run_vars, ""),
            want,
            "{pairs:?}"
        );
    }
}

/// #1593 over the shipped shelf: on the default seat, with the vars the
/// rehearsal itself supplies, `model-bench` is the one example whose tasks
/// name a seat the mock cannot stand in for, so no other rehearsal is
/// refused.
#[test]
fn model_bench_is_the_one_shipped_example_the_mock_seat_refuses() {
    let seat = crate::verbs::examples::rehearsal_seat(None);
    let refused: Vec<String> = nika_pack::example_slugs()
        .into_iter()
        .filter(|slug| {
            let yaml = nika_pack::example(slug).expect("listed slug embeds");
            let run_vars: Vec<String> = nika_onboard::rehearsal::supplied_vars(slug, &[]).collect();
            pinned_seat_refusal(slug, yaml, seat, &run_vars, "").is_some()
        })
        .collect();
    assert_eq!(refused, ["model-bench"]);
}

/// The pack slug a child `workflow:` target names, beside its parent's
/// file: `./x.nika` from `snippets/a` is `snippets/x`. `None` for a target
/// that leaves the parent's folder or is no `.nika` path (a pinned
/// registry reference): the shelf law then counts it as reached.
fn child_of(parent: &str, target: &str) -> Option<String> {
    let name = target
        .strip_prefix("./")
        .unwrap_or(target)
        .strip_suffix(".nika")?;
    if name.starts_with("../") || name.contains(':') {
        return None;
    }
    Some(match parent.rsplit_once('/') {
        Some((dir, _)) => format!("{dir}/{name}"),
        None => name.to_owned(),
    })
}

/// Whether a workflow left on its own seats (a child: the rehearsal seat
/// does not descend into it) calls a model the mock cannot stand in for:
/// a task's own `model:`, or the envelope's for an `infer:` or `agent:`
/// task that names none.
fn calls_a_real_seat(wf: &nika_schema::raw::RawWorkflow) -> bool {
    let none = std::collections::BTreeMap::new();
    let envelope_is_mock = wf
        .model
        .as_ref()
        .and_then(|m| nika_check::analyzer::resolve_model_expr(&m.value, wf, &none, None))
        .is_some_and(|m| is_mock_seat(&m));
    let leans_on_envelope = wf.tasks.iter().any(|task| match &task.value.action {
        nika_schema::raw::RawAction::Infer(action) => action.model.is_none(),
        nika_schema::raw::RawAction::Agent(action) => action.model.is_none(),
        _ => false,
    });
    !pinned_seats(wf, &none).is_empty() || (leans_on_envelope && !envelope_is_mock)
}

/// Whether a media tool's `args:` keep it on the mock provider: `provider:
/// mock`, or no provider and a `mock` model the provider is inferred from.
fn mock_media_args(args: Option<&serde_json::Value>) -> bool {
    let field = |key: &str| {
        args.and_then(|a| a.get(key))
            .and_then(serde_json::Value::as_str)
    };
    match field("provider") {
        Some(provider) => provider == "mock",
        None => field("model").is_some_and(|m| m.starts_with("mock")),
    }
}

/// What one walk of the shelf law finds: each call that reaches a model the
/// rehearsal does not judge, named by the trail of files that leads to it,
/// and the child and media calls walked.
#[derive(Default)]
struct Unjudged {
    reached: Vec<String>,
    children: usize,
    media: usize,
}

/// Walk the calls of `wf`, the file `slug` names, reached along `trail`,
/// that a rehearsal does not judge. A child workflow keeps its own seats
/// (the rehearsal seat does not descend), so each of its seats must be a
/// mock one, and the walk descends into it for the same scan, its own
/// children and media calls included. `seen` holds the slugs already
/// walked, so a cycle or a child called twice is walked once. A media tool
/// keeps its own provider, so each `nika:image_generate` or
/// `nika:tts_generate` call must stay on mock. `shelf` finds a child's
/// source by its slug; a child it cannot find counts as reached.
fn walk_unjudged(
    (slug, trail): (&str, &str),
    wf: &nika_schema::raw::RawWorkflow,
    shelf: &dyn Fn(&str) -> Option<&'static str>,
    seen: &mut std::collections::BTreeSet<String>,
    found: &mut Unjudged,
) {
    for task in &wf.tasks {
        let nika_schema::raw::RawAction::Invoke(call) = &task.value.action else {
            continue;
        };
        let id = &task.value.id.value;
        if let Some(target) = call.workflow() {
            found.children += 1;
            let child = child_of(slug, &target.value)
                .and_then(|name| shelf(&name).map(|source| (name, parsed(source))));
            let real = child
                .as_ref()
                .is_none_or(|(_, source)| calls_a_real_seat(source));
            if real {
                found
                    .reached
                    .push(format!("{trail} · {id} → {}", target.value));
            }
            if let Some((name, child)) = child
                && seen.insert(name.clone())
            {
                let trail = format!("{trail} › {name}");
                walk_unjudged((&name, &trail), &child, shelf, seen, found);
            }
        }
        if let Some(tool) = call.tool()
            && matches!(
                tool.value.as_str(),
                "nika:image_generate" | "nika:tts_generate"
            )
        {
            found.media += 1;
            if !mock_media_args(call.args.as_ref().map(|a| &a.value)) {
                found
                    .reached
                    .push(format!("{trail} · {id} → {}", tool.value));
            }
        }
    }
}

/// #1593 · what the rehearsal does not judge, held on the shipped shelf. A
/// try judges only its `infer:` and `agent:` task seats, so no shipped
/// example may reach a model another way, in its own file or in any child
/// it calls however deep ([`walk_unjudged`]). The shelf holds one child
/// call and three media calls today; a new one moves these counts once it
/// keeps the law.
#[test]
fn no_shipped_example_reaches_a_model_the_rehearsal_does_not_judge() {
    let mut found = Unjudged::default();
    for slug in nika_pack::example_slugs() {
        let wf = parsed(nika_pack::example(&slug).expect("listed slug embeds"));
        let mut seen = std::collections::BTreeSet::from([slug.clone()]);
        walk_unjudged(
            (&slug, &slug),
            &wf,
            &nika_pack::example,
            &mut seen,
            &mut found,
        );
    }
    assert_eq!(found.reached, Vec::<String>::new());
    assert_eq!(
        (found.children, found.media),
        (1, 3),
        "the shelf's child and media calls"
    );
}

/// The shelf law judges a child the way it judges its parent: a media call
/// on a real provider inside a child is reached, and so is a grandchild
/// that pins a real model, while a child that calls back up its own trail
/// is walked once.
#[test]
fn the_shelf_law_judges_what_a_child_calls() {
    fn nest(slug: &str) -> Option<&'static str> {
        match slug {
            "nest/child" => Some(concat!(
                "nika: child\n",
                "model: mock/echo\n",
                "tasks:\n",
                "  brief:\n",
                "    infer: { prompt: hi, max_tokens: 10 }\n",
                "  paint:\n",
                "    invoke: { tool: \"nika:image_generate\", args: { provider: openai, prompt: moth } }\n",
                "  deeper:\n",
                "    invoke: { workflow: \"./grandchild.nika\" }\n",
            )),
            "nest/grandchild" => Some(concat!(
                "nika: grandchild\n",
                "tasks:\n",
                "  ask:\n",
                "    infer: { prompt: hi, max_tokens: 10, model: openai/gpt-5.2 }\n",
                "  back:\n",
                "    invoke: { workflow: \"./child.nika\" }\n",
            )),
            _ => None,
        }
    }
    let parent =
        parsed("nika: parent\ntasks:\n  call:\n    invoke: { workflow: \"./child.nika\" }\n");
    let child = parsed(nest("nest/child").expect("the child fixture"));
    assert!(
        !calls_a_real_seat(&child),
        "the child's own seats are all mock: only its calls reach further"
    );
    let mut seen = std::collections::BTreeSet::from(["nest/parent".to_owned()]);
    let mut found = Unjudged::default();
    walk_unjudged(
        ("nest/parent", "nest/parent"),
        &parent,
        &nest,
        &mut seen,
        &mut found,
    );
    assert_eq!(
        found.reached,
        [
            "nest/parent › nest/child · paint → nika:image_generate",
            "nest/parent › nest/child · deeper → ./grandchild.nika",
        ]
    );
    assert_eq!(
        (found.children, found.media),
        (3, 1),
        "parent → child → grandchild → child again, walked once"
    );
}
