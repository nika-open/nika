// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The file a plain `nika init` founds runs where it was founded: stamped
//! on the offline rehearsal, never on a local engine that may be absent,
//! and with no comment that asks for that engine (#1644).

use super::*;

fn stub_audit(path: &str) -> Outcome {
    Outcome::ok(format!("  ✔ audited (stub) ← {path}"))
}

fn stub_wire(client: &str, _dir: &str) -> Outcome {
    Outcome::ok(format!("{client}: wired (stub)"))
}

/// The models a workflow's tasks resolve to, as check reads them, once the
/// file has parsed and audited clean.
fn seats(source: &str) -> Vec<String> {
    let wf = nika_schema::parse(
        source,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .expect("the workflow parses");
    let report = nika_check::check(&wf);
    assert!(report.is_clean(), "the workflow audits clean:\n{source}");
    report
        .requirements
        .models
        .into_iter()
        .map(|m| m.model)
        .collect()
}

/// Every rewrite the founding stamp makes, in the order of the lesson: the
/// pack lesson's exact lines, then the founded file's exact lines in their
/// place. Nothing else of the lesson may change.
const REWRITES: &[(&[&str], &[&str])] = &[
    (
        &["#   - `model:` · one local model · no API key, nothing leaves the machine"],
        &["#   - `model:` · the offline rehearsal · no API key, nothing leaves the machine"],
    ),
    (
        &[
            "# Needs · ollama with a small model pulled · `ollama pull qwen2.5:0.5b`.",
            "#   This non-reasoning model is a smaller starting point; local speed depends",
            "#   on hardware and cold loading. Buffered local inference defaults to 300s.",
            "#   For a slower machine, add `timeout: 7m` to greet, next to `infer:`.",
            "#   No ollama? The dry twin runs anywhere, zero setup ·",
            "#   `nika run examples/01-hello.nika --model mock/echo`",
        ],
        &[
            "# Needs · nothing: `nika init` stamped the offline rehearsal (mocked",
            "#   inference · no key · no server). For a real model, put one that",
            "#   `nika catalog` lists on the `model:` line, then check this file again.",
        ],
    ),
    (
        &["# Run · nika run examples/01-hello.nika"],
        &["# Run · nika run workflows/01-hello.nika"],
    ),
    (
        &[
            "model: ollama/qwen2.5:0.5b   # small local model · zero key · mock/echo rehearses offline",
        ],
        &["model: mock/echo   # rehearsal · zero key · swap for any catalog seat"],
    ),
    (
        &["      # A short greeting on the small non-reasoning seat does not need a"],
        &["      # A short greeting on the offline rehearsal seat does not need a"],
    ),
    (
        &["#   nika run examples/01-hello.nika --output json"],
        &["#   nika run workflows/01-hello.nika --output json"],
    ),
    // What `mock/echo` answers for the lesson's prompt, `mock(<model>) ·`
    // and the last user message, as `--output json` prints it (one compact
    // object, the `·` unescaped). `init_authoring` runs the command above on
    // a founded project and compares this line with what the run prints.
    (
        &[r#"#   → {"greeting":"Bonjour !"}"#],
        &[r#"#   → {"greeting":"mock(echo) · Say hello in French, in one short sentence."}"#],
    ),
];

/// The founded file `lesson` must become: each [`REWRITES`] block, found
/// exactly once in the lesson as whole lines, replaced by its founded lines,
/// and every other line kept. A checkout with CRLF line ends reads as LF,
/// as the stamp reads it line by line.
fn founded_from(lesson: &str) -> Vec<String> {
    let whole = |lines: &[&str]| format!("\n{}\n", lines.join("\n"));
    let pack = format!("\n{}", lesson.replace("\r\n", "\n"));
    let mut expected = pack.clone();
    for &(from, to) in REWRITES {
        let block = whole(from);
        assert_eq!(
            pack.matches(&block).count(),
            1,
            "the pack lesson holds this block exactly once:{block}"
        );
        expected = expected.replacen(&block, &whole(to), 1);
    }
    expected.lines().skip(1).map(str::to_owned).collect()
}

/// `nika init --yes` founded `workflows/01-hello.nika` on
/// `ollama/qwen2.5:0.5b`, so its first run died NIKA-INFER-001 wherever no
/// Ollama answered. The founded file now carries the seat `nika compile
/// hello` emits, stamped as every scaffold stamps a seat: a bare `nika run`
/// of it needs no key, no server and no `--model` override. Its comments
/// match that seat and its own path, and every other line is the lesson's.
///
/// The comparison is whole: each rewrite's pack lines must occur once in
/// the lesson, and every line of the founded file must be the one the
/// rewrites predict. A renamed heading, a line the stamp swallows or misses,
/// or a reworded line it would replace silently, each fails here.
#[test]
fn a_plain_init_founds_the_hello_lesson_on_the_offline_rehearsal() {
    let tmp = std::env::temp_dir().join(format!("nika-init-rehearsal-{}", std::process::id()));
    std::fs::remove_dir_all(&tmp).ok();
    std::fs::create_dir_all(&tmp).expect("mkdir");
    let out = scripted_run(
        tmp.to_str().expect("utf8"),
        false,
        None,
        None,
        None,
        &[],
        &stub_audit,
        &stub_wire,
    );
    let founded = std::fs::read_to_string(tmp.join("workflows/01-hello.nika"));
    let index = std::fs::read_to_string(tmp.join("workflows/README.md"));
    std::fs::remove_dir_all(&tmp).ok();
    assert_eq!(out.code, codes::OK, "{}", out.text);
    let founded = founded.expect("the founded lesson");
    // The index names the command that lays this same file again: the
    // `--example` door would lay the pack's own seat instead.
    let index = index.expect("the workflows index");
    assert!(
        index.contains("`nika init --yes` with `--force`") && !index.contains("--example"),
        "{index}"
    );
    // It runs the file bare, as the hand-off and NIKA.md do.
    let runs: Vec<&str> = index
        .lines()
        .filter(|l| l.starts_with("nika run "))
        .collect();
    assert_eq!(
        runs,
        [
            "nika run workflows/01-hello.nika   # laid on mock/echo, runs its own model: line; task model pins, tools and effects remain real"
        ],
        "{index}"
    );

    let lesson = nika_pack::example(DEFAULT_EXAMPLE).expect("the pack lesson");
    assert_eq!(
        founded.lines().collect::<Vec<_>>(),
        founded_from(lesson),
        "every line of the founded file:\n{founded}"
    );

    assert_eq!(seats(&founded), [recipes::REHEARSAL_SEAT]);
    let compiled = nika_compile::compile(&nika_compile::CompileRequest::create("hello"))
        .expect("compile hello")
        .candidate
        .expect("a hello candidate");
    assert_eq!(
        seats(&compiled),
        seats(&founded),
        "init and compile hello stamp one seat"
    );
    // The `model:` line is the one every scaffold stamps for this seat.
    let stamped: Vec<&str> = founded
        .lines()
        .filter(|l| l.starts_with("model: "))
        .collect();
    assert_eq!(
        stamped,
        [crate::bootstrap::model_line(recipes::REHEARSAL_SEAT)]
    );
    // A stale line the lesson gains outside the rewritten blocks is copied
    // as it is: the words false on the rehearsal must not reach this file,
    // in any case, and neither may an override its bare run does not need.
    let lowered = founded.to_lowercase();
    for stale in [
        "ollama",
        "qwen",
        "local model",
        "non-reasoning",
        "examples/01-hello.nika",
        "bonjour",
        "--model",
    ] {
        assert!(
            !lowered.contains(stale),
            "`{stale}` is false on the rehearsal:\n{founded}"
        );
    }
}

/// The rule the hand-off and the `workflows/README.md` indexes share reads
/// a file's own envelope seat, a literal. A file on the rehearsal seat that
/// does not parse, a seat only an input default would make the rehearsal,
/// the lesson's own seat and a file that is not there all keep the
/// `--model` override.
#[test]
fn only_a_literal_rehearsal_seat_drops_the_override() {
    let lesson = nika_pack::example(DEFAULT_EXAMPLE).expect("the pack lesson");
    let pack_seat = lesson
        .lines()
        .find(|l| l.starts_with("model: "))
        .expect("the lesson's model line");
    let literal = lesson.replacen(pack_seat, "model: mock/echo", 1);
    let templated = lesson.replacen(
        pack_seat,
        "model: \"${{ inputs.seat }}\"\ninputs:\n  seat:\n    type: string\n    required: false\n    default: \"mock/echo\"",
        1,
    );
    let unparsable = literal.replacen("\npermits: {}\n", "\npermits: {\n", 1);
    // Each fixture reaches the branch it names.
    let seat_of = |source: &str| {
        nika_schema::parse(
            source,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Lenient,
        )
        .map(|wf| wf.model.map(|m| m.value))
    };
    assert_eq!(
        seat_of(&literal).expect("parses").as_deref(),
        Some("mock/echo")
    );
    assert_eq!(
        seat_of(&templated).expect("parses").as_deref(),
        Some("${{ inputs.seat }}")
    );
    assert!(seat_of(&unparsable).is_err(), "{unparsable}");

    let tmp = std::env::temp_dir().join(format!("nika-own-seat-{}", std::process::id()));
    std::fs::remove_dir_all(&tmp).ok();
    std::fs::create_dir_all(&tmp).expect("mkdir");
    let files = [
        ("literal.nika", literal.as_str()),
        ("templated.nika", templated.as_str()),
        ("unparsable.nika", unparsable.as_str()),
        ("lesson.nika", lesson),
    ];
    for (name, source) in files {
        std::fs::write(tmp.join(name), source).expect("write the fixture");
    }
    let verdicts: Vec<(&str, bool)> = files
        .iter()
        .map(|&(name, _)| {
            (
                name,
                recipes::own_seat_is_the_rehearsal(&tmp, &tmp.join(name)),
            )
        })
        .collect();
    let absent = recipes::own_seat_is_the_rehearsal(&tmp, &tmp.join("absent.nika"));
    std::fs::remove_dir_all(&tmp).ok();
    assert_eq!(
        verdicts,
        [
            ("literal.nika", true),
            ("templated.nika", false),
            ("unparsable.nika", false),
            ("lesson.nika", false),
        ]
    );
    assert!(!absent, "a file that is not there keeps the override");
}

/// A FIFO at `path`, made by the system's `mkfifo`.
#[cfg(unix)]
#[expect(
    clippy::disallowed_types,
    reason = "Create a FIFO fixture to verify the seat read never waits on one"
)]
fn fifo(path: &Path) {
    let made = std::process::Command::new("mkfifo")
        .arg(path)
        .status()
        .expect("mkfifo runs");
    assert!(made.success(), "mkfifo {}", path.display());
}

/// The seat is read as every read of the project is. A FIFO at the name is
/// refused at once, never waited on, and a link at the name that leads out
/// of the project is not followed, even to a file on the rehearsal seat:
/// both keep the override. The same file inside the project drops it.
#[cfg(unix)]
#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "A plain thread bounds the wait: a read that blocks on the FIFO fails the test instead of hanging it"
)]
fn the_seat_is_read_only_from_a_file_the_project_holds() {
    let lesson = nika_pack::example(DEFAULT_EXAMPLE).expect("the pack lesson");
    let pack_seat = lesson
        .lines()
        .find(|l| l.starts_with("model: "))
        .expect("the lesson's model line");
    let literal = lesson.replacen(pack_seat, "model: mock/echo", 1);

    let tmp = std::env::temp_dir().join(format!("nika-seat-confined-{}", std::process::id()));
    std::fs::remove_dir_all(&tmp).ok();
    let (project, outside) = (tmp.join("project"), tmp.join("outside"));
    std::fs::create_dir_all(project.join("workflows")).expect("mkdir the project");
    std::fs::create_dir_all(&outside).expect("mkdir outside");
    std::fs::write(outside.join("seat.nika"), &literal).expect("write outside");
    std::fs::write(project.join("workflows/plain.nika"), &literal).expect("write inside");
    std::os::unix::fs::symlink(
        outside.join("seat.nika"),
        project.join("workflows/linked.nika"),
    )
    .expect("link out");
    fifo(&project.join("workflows/pipe.nika"));

    let (tx, rx) = std::sync::mpsc::channel();
    let root = project.clone();
    std::thread::spawn(move || {
        let verdicts = ["plain.nika", "linked.nika", "pipe.nika"].map(|name| {
            recipes::own_seat_is_the_rehearsal(&root, &root.join("workflows").join(name))
        });
        tx.send(verdicts).ok();
    });
    let verdicts = rx.recv_timeout(std::time::Duration::from_secs(20));
    std::fs::remove_dir_all(&tmp).ok();
    assert_eq!(
        verdicts.expect("the seat read never waits on a FIFO"),
        [true, false, false],
        "plain, linked out, FIFO"
    );
}

/// Every `workflows/README.md` index runs each file as the hand-off would:
/// bare where the file's own seat is the rehearsal, with `--model
/// mock/echo` anywhere else. `--example 01-hello` keeps the lesson's own
/// local model; the agentic set holds files of both kinds.
#[test]
fn every_index_runs_each_file_as_the_hand_off_would() {
    let tmp = std::env::temp_dir().join(format!("nika-index-runs-{}", std::process::id()));
    std::fs::remove_dir_all(&tmp).ok();
    let (example, agentic) = (tmp.join("example"), tmp.join("agentic"));
    std::fs::create_dir_all(&example).expect("mkdir");
    std::fs::create_dir_all(&agentic).expect("mkdir");
    let example_rows =
        recipes::scaffold_example(example.to_str().expect("utf8"), DEFAULT_EXAMPLE, false);
    let agentic_rows = recipes::scaffold(
        agentic.to_str().expect("utf8"),
        recipes::recipe("agentic").expect("registered"),
        None,
        false,
    );
    let runs = |dir: &Path| -> Vec<String> {
        std::fs::read_to_string(dir.join("workflows/README.md"))
            .expect("the index")
            .lines()
            .filter(|l| l.starts_with("nika run "))
            .map(str::to_owned)
            .collect()
    };
    let (example_runs, agentic_runs) = (runs(&example), runs(&agentic));
    std::fs::remove_dir_all(&tmp).ok();
    for (path, status) in example_rows.iter().chain(&agentic_rows) {
        assert_eq!(*status, recipes::ScaffoldStatus::Created, "{path}");
    }
    let bare = |rel: &str| {
        format!(
            "nika run {rel}   # laid on mock/echo, runs its own model: line; task model pins, tools and effects remain real"
        )
    };
    let overridden = |rel: &str| {
        format!(
            "nika run {rel} --model mock/echo   # simulated envelope inference; tools and effects remain real"
        )
    };
    assert_eq!(example_runs, [overridden("workflows/01-hello.nika")]);
    assert_eq!(
        agentic_runs,
        [
            bare("workflows/01-hello-chain.nika"),
            bare("workflows/02-parallel-fanout.nika"),
            overridden("workflows/03-gated-ship.nika"),
            bare("workflows/04-agent-loop.nika"),
        ]
    );
}
