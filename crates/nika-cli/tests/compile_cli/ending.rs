// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The last lines a person reads after `nika compile` (#2564, #2565): one next action, ready to
//! paste, and what the authoring used. A scripted loopback seat answers where a model is named;
//! elsewhere a synthetic key is present and never sent, and a shell script stands for an agent
//! application. No provider, credential store or paid call.

use super::{LoopbackSeat, command, result};
use serde_json::{Value, json};
use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

/// A sentence the built-in reader settles but for the model that writes the summary.
const SUMMARY: &str = "Read ./notes.md, summarize it, and write the summary to ./out/summary.md";
/// What a synthetic key holds: it must never be printed.
const KEY: &str = "synthetic-key-canary";

/// The local providers, each moved to a port nothing listens on: a model server of the machine
/// these tests run on is never asked.
const QUIET: [(&str, &str); 5] = [
    ("NIKA_OLLAMA_BASE_URL", "http://127.0.0.1:9"),
    ("NIKA_LMSTUDIO_BASE_URL", "http://127.0.0.1:9"),
    ("NIKA_LLAMACPP_BASE_URL", "http://127.0.0.1:9"),
    ("NIKA_LOCALAI_BASE_URL", "http://127.0.0.1:9"),
    ("NIKA_VLLM_BASE_URL", "http://127.0.0.1:9"),
];

/// `nika compile` with `args` in `room`, `env` beside the closed environment.
fn compile(room: &Path, env: &[(&str, &str)], args: &[&str]) -> Output {
    command(room)
        .envs(QUIET)
        .envs(env.iter().copied())
        .arg("compile")
        .args(args)
        .output()
        .expect("CLI")
}

fn screen(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The words `/bin/sh` reads in the one `nika compile …` command of `text`, after `nika`: what a
/// person who pastes it runs.
fn pasted(text: &str) -> Vec<String> {
    let taught: Vec<&str> = (text.lines())
        .filter_map(|line| {
            line.trim_start()
                .trim_start_matches("next · ")
                .strip_prefix("nika compile ")
        })
        .collect();
    assert_eq!(taught.len(), 1, "one command to paste: {text}");
    let read = Command::new("/bin/sh")
        .arg("-c")
        .arg(format!("printf '%s\\n' compile {}", taught[0]))
        .env_clear()
        .stdin(Stdio::null())
        .output()
        .expect("shell");
    assert!(read.status.success(), "sh refused {}", taught[0]);
    (String::from_utf8_lossy(&read.stdout).lines())
        .map(str::to_owned)
        .collect()
}

/// Neither useless ending of #2564 is the advice a sentence gets.
fn no_useless_advice(text: &str) {
    for gone in ["Choose an exact skeleton", "complete replacement request"] {
        assert!(!text.contains(gone), "`{gone}` in: {text}");
    }
}

#[test]
fn an_unread_sentence_ends_on_the_command_that_reads_it() {
    let room = tempfile::tempdir().expect("room");
    let env = [("DEEPSEEK_API_KEY", KEY)];
    // One clause the reader knows nothing of; several, one it cannot settle; a French one whose
    // apostrophe the shell must read back.
    for sentence in [
        "harmonise the tone of every reply",
        "Read ./a.md and do something clever with it, then write ./b.md",
        "J'ai un dossier de reçus dans ./in/recus, harmonise leur ton",
    ] {
        let out = compile(room.path(), &env, &[sentence, "out.nika"]);
        let text = screen(&out);
        assert_eq!(out.status.code(), Some(2), "{text}");
        no_useless_advice(&text);
        assert!(
            text.contains("I could not read this sentence without a model."),
            "{text}"
        );
        assert!(text.contains("billed to your DEEPSEEK_API_KEY"), "{text}");
        let sent = "What it is sent: this sentence. Then, to judge the workflow it wrote, ";
        assert!(text.contains(sent), "{text}");
        let words = [
            "compile",
            sentence,
            "out.nika",
            "--authoring-model",
            "deepseek/deepseek-v4-pro",
        ];
        assert_eq!(pasted(&text), words, "{text}");
        assert!(!text.contains(KEY), "a key is never printed: {text}");

        // The machine document keeps the clause, the question and the same next action.
        let json_out = compile(room.path(), &env, &[sentence, "out.nika", "--json"]);
        let doc = result(&json_out);
        assert_eq!(doc["diagnostics"][0]["target"], "intent", "{doc}");
        let next = &doc["next_action"];
        assert_eq!(next["kind"], "authoring_model", "{doc}");
        assert_eq!(next["authoring_model"], "deepseek/deepseek-v4-pro");
        let command = next["command"].as_str().expect("the command");
        assert_eq!(pasted(command), words, "{doc}");
        assert!(text.contains(command), "the screen shows it: {text}");
        assert!(!doc.to_string().contains(KEY));
    }
    assert_eq!(
        std::fs::read_dir(room.path()).expect("dir").count(),
        0,
        "nothing was written"
    );
}

#[test]
fn with_no_model_in_reach_one_line_says_how_to_get_one() {
    let room = tempfile::tempdir().expect("room");
    let sentence = "harmonise the tone of every reply";
    let out = compile(room.path(), &[], &[sentence]);
    let text = screen(&out);
    assert_eq!(out.status.code(), Some(2), "{text}");
    no_useless_advice(&text);
    let last = text.lines().last().expect("a last line");
    let ways = ["_API_KEY", "ollama/", "claude-code/default", "nika doctor"];
    for way in ways.iter().chain(&["--authoring-model"]) {
        assert!(last.contains(way), "`{way}` in the last line: {text}");
    }
    let doc = result(&compile(room.path(), &[], &[sentence, "--json"]));
    assert_eq!(doc["next_action"]["kind"], "authoring_model", "{doc}");
    assert_eq!(doc["next_action"]["command"], Value::Null, "{doc}");
    assert_eq!(doc["next_action"]["authoring_model"], Value::Null, "{doc}");
}

/// A name that is no skeleton is a typing slip, not a sentence: the list is the next action, and
/// the machine document carries none.
#[test]
fn one_unknown_word_still_names_the_list() {
    let room = tempfile::tempdir().expect("room");
    let env = [("DEEPSEEK_API_KEY", KEY)];
    let text = screen(&compile(room.path(), &env, &["chian"]));
    assert!(text.contains("nika compile --list"), "{text}");
    assert!(!text.contains("--authoring-model"), "{text}");
    let doc = result(&compile(room.path(), &env, &["chian", "--json"]));
    assert_eq!(doc.get("next_action"), None, "{doc}");
}

/// The runtime model is asked: the authoring model of this very command is the answer proposed,
/// with no request sent to propose it, and the pasted command writes the file (a judge this
/// round asks is the scripted seat).
#[test]
fn a_model_question_proposes_the_authoring_model_and_the_paste_writes_the_file() {
    let room = tempfile::tempdir().expect("room");
    let seat = LoopbackSeat::start(vec![
        r#"{"choice":"faithful"}"#.to_owned(),
        r#"{"choice":"carried"}"#.to_owned(),
    ]);
    let base = seat.base();
    let env = [("NIKA_VLLM_BASE_URL", base.as_str())];
    let model = "vllm/loopback-seat";
    let args = [SUMMARY, "out.nika", "--authoring-model", model];
    let out = compile(room.path(), &env, &args);
    let text = screen(&out);
    assert_eq!(out.status.code(), Some(2), "{text}");
    assert_eq!(seat.bodies(), Vec::<Value>::new(), "no request was sent");
    let proposed = "--answer 'model=\"vllm/loopback-seat\"' · the model this compile authors with";
    assert!(text.contains(proposed), "{text}");
    assert!(
        !text.contains("stays on this machine"),
        "a server put in a provider's place may send the data on: {text}"
    );
    let journey = format!(
        "your own endpoint for vllm at {base} on this machine · where that server sends task data is not known here"
    );
    assert!(text.contains(&journey), "where the data goes: {text}");
    assert!(!text.contains("JSON_LITERAL"), "{text}");
    no_useless_advice(&text);
    let words = pasted(&text);
    let words: Vec<&str> = words.iter().skip(1).map(String::as_str).collect();
    let out = compile(room.path(), &env, &words);
    let text = screen(&out);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(room.path().join("out.nika").exists(), "{text}");
    // The file names a local model, so the run is the next action; the ending keeps what the
    // check cannot say, that the endpoint is the person's own.
    let ending = format!("{journey}\nnext · nika run out.nika\n");
    assert!(text.ends_with(&ending), "{text}");
}

/// A cloud model: its line is the sentence `nika check` prints on the file, and once the file is
/// written the next action is that check, then the run. No authoring model is named, so neither
/// round holds a seat to call: the key is synthetic and nothing can be sent to its provider.
#[test]
fn a_cloud_model_says_the_data_leaves_and_the_next_action_is_the_check() {
    let room = tempfile::tempdir().expect("room");
    let env = [("DEEPSEEK_API_KEY", KEY)];
    let text = screen(&compile(room.path(), &env, &[SUMMARY, "out.nika"]));
    let proposed = "--answer 'model=\"deepseek/deepseek-flash\"' · a model this machine reaches";
    assert!(text.contains(proposed), "{text}");
    let journey = (text.lines())
        .find(|line| line.contains("task data leaves this machine"))
        .expect("where the data goes")
        .trim()
        .to_owned();
    assert!(journey.starts_with("cloud endpoint deepseek · "), "{text}");
    assert!(
        text.contains("per million tokens"),
        "the price before the yes: {text}"
    );
    let words = pasted(&text);
    assert!(!words.iter().any(|word| word == "--authoring-model"));
    let words: Vec<&str> = words.iter().skip(1).map(String::as_str).collect();
    let text = screen(&compile(room.path(), &env, &words));
    let ending: Vec<&str> = (text.lines())
        .skip_while(|line| !line.starts_with("next · "))
        .collect();
    assert_eq!(
        ending,
        ["next · nika check out.nika", "then · nika run out.nika"],
        "{text}"
    );
    let check = command(room.path())
        .envs(env)
        .args(["check", "out.nika"])
        .output()
        .expect("CLI");
    let judged = screen(&check);
    assert!(judged.contains(&journey), "`{journey}` in: {judged}");
}

/// A local provider the person put on another machine: `nika check` reads the file and cannot know
/// it, so the line on the data comes back once the file is written, before the run.
#[test]
fn a_written_file_says_again_that_its_data_leaves_by_a_moved_endpoint() {
    let room = tempfile::tempdir().expect("room");
    let ending = |base: &str| {
        let env = [("NIKA_OLLAMA_BASE_URL", base)];
        let answer = r#"model="ollama/qwen3.5:9b""#;
        let args = [SUMMARY, "out.nika", "--force", "--answer", answer];
        let text = screen(&compile(room.path(), &env, &args));
        let last: Vec<_> = text.lines().rev().take(2).map(str::to_owned).collect();
        assert_eq!(last[0], "next · nika run out.nika", "{text}");
        last[1].clone()
    };
    assert_eq!(
        ending("http://gpu.invalid:11434"),
        "your own endpoint for ollama at gpu.invalid:11434 · task data leaves this machine"
    );
    let here = ending("http://127.0.0.1:11434");
    assert!(!here.contains("task data"), "{here}");
}

/// A sketch refused, then its repair, its fills and the judge's two answers: one file is ready.
fn repaired() -> Vec<String> {
    vec![
        json!({"name": "greeting", "tasks": [], "questions": [], "gaps": [], "notes": ""})
            .to_string(),
        json!({"name": "greeting", "tasks": [{"id": "save", "verb": "invoke",
            "tool": "nika:write", "purpose": "save the greeting",
            "writes": ["./out/result.txt"]}],
            "questions": [], "gaps": [], "notes": "graph"})
        .to_string(),
        json!({"fills": [{"task": "save", "field": "args.content", "value": "hello"}],
            "notes": "fills"})
        .to_string(),
        r#"{"choice":"faithful"}"#.to_owned(),
        r#"{"choice":"carried"}"#.to_owned(),
    ]
}

/// An authoring that called a model ends with what it used; a round refused on the way to a file
/// that is ready stays in the machine document.
#[test]
fn an_authoring_ends_with_what_it_used_and_keeps_its_refused_rounds_off_the_screen() {
    let intent = "Write the greeting hello to ./out/result.txt.";
    let run = |extra: &[&str]| {
        let room = tempfile::tempdir().expect("room");
        let seat = LoopbackSeat::start(repaired());
        let base = seat.base();
        let mut args = vec![
            intent,
            "out.nika",
            "--authoring-model",
            "vllm/loopback-seat",
        ];
        args.extend(["--authoring-strategy", "sketch", "--authoring-timeout", "2"]);
        args.extend(["--hot-policy", "off"]);
        args.extend(extra);
        compile(room.path(), &[("NIKA_VLLM_BASE_URL", &base)], &args)
    };
    let doc = result(&run(&["--json"]));
    assert_eq!(doc["status"], "ready", "{doc}");
    let rounds = doc["provenance"]["decision"]["native"]["rounds"].to_string();
    assert!(rounds.contains("diagnostics"), "a refused round: {doc}");
    let calls = doc["provenance"]["authoring"]["calls"]
        .as_u64()
        .expect("calls");
    let text = screen(&run(&[]));
    assert!(!text.contains("round 0"), "{text}");
    assert!(!text.contains("refused"), "{text}");
    let used = format!(
        "authoring · vllm/loopback-seat · {calls} calls · {calls},000 input + 1,000 output tokens · unpriced"
    );
    assert_eq!(calls, 5, "{doc}");
    assert!(text.contains(&used), "`{used}` in: {text}");
    assert!(text.contains("next · nika run out.nika"), "{text}");
}

/// A compile that fails keeps its last refusal on screen, whole: each message of the last refused
/// round as the machine document holds it, never cut inside a word.
#[test]
fn a_failed_authoring_shows_its_last_refusal_whole() {
    let intent = "Review this customer request and harmonise the tone of the support reply";
    let answer = json!({"candidate": "not a workflow", "questions": [], "gaps": [], "notes": ""})
        .to_string();
    let run = |extra: &[&str]| {
        let room = tempfile::tempdir().expect("room");
        let seat = LoopbackSeat::start(vec![answer.clone()]);
        let base = seat.base();
        let mut args = vec![intent, "--authoring-model", "vllm/loopback-seat"];
        args.extend(["--authoring-timeout", "2"]);
        args.extend(extra);
        compile(room.path(), &[("NIKA_VLLM_BASE_URL", &base)], &args)
    };
    let doc = result(&run(&["--json"]));
    let rounds = doc["provenance"]["decision"]["native"]["rounds"]
        .as_array()
        .expect("rounds")
        .clone();
    let refused = (rounds.iter().rev())
        .find_map(|round| round["diagnostics"].as_array().filter(|d| !d.is_empty()))
        .expect("a refused round");
    let text = screen(&run(&[]));
    for diagnostic in refused {
        let whole = diagnostic["message"].as_str().expect("a message");
        let flat = whole.split_whitespace().collect::<Vec<_>>().join(" ");
        let shown = text.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(shown.contains(&flat), "`{whole}` whole in: {text}");
    }
    assert!(text.contains("authoring · vllm/loopback-seat · "), "{text}");
    no_useless_advice(&text);
}

/// The model question with nothing in reach shows what an answer looks like and how to get a
/// model; a plain text is asked for as one, never as the name of a syntax.
#[test]
fn a_question_with_no_model_in_reach_shows_an_answer_and_how_to_get_a_model() {
    let room = tempfile::tempdir().expect("room");
    let text = screen(&compile(room.path(), &[], &[SUMMARY, "out.nika"]));
    assert!(!text.contains("JSON_LITERAL"), "{text}");
    let shown =
        "a provider and its model, for example --answer 'model=\"deepseek/deepseek-flash\"'";
    assert!(text.contains(shown), "{text}");
    for way in ["_API_KEY", "ollama/", "claude-code/default", "nika doctor"] {
        assert!(text.contains(way), "`{way}`: {text}");
    }
    let doc = result(&compile(room.path(), &[], &["chain", "--json"]));
    let key = doc["questions"][0]["key"].as_str().expect("a question");
    let text = screen(&compile(room.path(), &[], &["chain"]));
    assert!(!text.contains("JSON_LITERAL"), "{text}");
    assert!(text.contains(&format!("--answer '{key}=")), "{text}");
}

/// The question of a send, and the one of a removal, show each of their two answers on one line,
/// as a shell takes it.
#[test]
fn a_send_and_a_removal_show_each_answer_once() {
    for (sentence, key) in [
        (
            "Read ./in/report.md and send it to https://hooks.acme.test/x.",
            "effect.send.approval",
        ),
        (
            "Read ./in/ids.csv and delete them from the CRM.",
            "effect.delete.approval",
        ),
    ] {
        let room = tempfile::tempdir().expect("room");
        let out = compile(room.path(), &[], &[sentence, "out.nika"]);
        let text = screen(&out);
        assert_eq!(out.status.code(), Some(2), "{text}");
        for word in ["human_first", "automatic"] {
            let answer = format!("--answer '{key}=\"{word}\"'");
            assert_eq!(text.matches(&answer).count(), 1, "{answer}: {text}");
        }
        assert_eq!(text.matches(&format!("{key}=")).count(), 2, "{text}");
    }
}

/// A model server on this machine: it lists `models`, whoever asks, and answers nothing else.
struct ModelServer(u16);

impl ModelServer {
    // The thread ends with the test process: it holds no state.
    #[allow(clippy::disallowed_methods)]
    fn start(models: &[&str]) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("address").port();
        let data: Vec<Value> = (models.iter())
            .map(|id| json!({"id": id, "object": "model"}))
            .collect();
        let list = json!({"object": "list", "data": data}).to_string();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut request = [0_u8; 4096];
                let read = stream.read(&mut request).unwrap_or(0);
                let (status, body) = if request[..read].starts_with(b"GET ") {
                    ("200 OK", list.as_str())
                } else {
                    ("500 Not a model call", "{}")
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        Self(port)
    }
}

/// A model that runs here is proposed before a key that is billed, and the key is still named.
#[test]
fn a_model_server_of_this_machine_reads_before_a_billed_key() {
    let room = tempfile::tempdir().expect("room");
    let server = ModelServer::start(&["nomic-embed-text", "gpt-oss:120b-cloud", "qwen3.5:9b"]);
    let base = format!("http://127.0.0.1:{}", server.0);
    let sentence = "harmonise the tone of every reply";
    let env = [
        ("NIKA_OLLAMA_BASE_URL", base.as_str()),
        ("DEEPSEEK_API_KEY", KEY),
    ];
    let text = screen(&compile(room.path(), &env, &[sentence]));
    assert_eq!(
        pasted(&text),
        [
            "compile",
            sentence,
            "--authoring-model",
            "ollama/qwen3.5:9b"
        ],
        "{text}"
    );
    let here = format!("served at 127.0.0.1:{} on this machine", server.0);
    assert!(text.contains(&here), "{text}");
    assert!(
        text.contains("Also here: deepseek/deepseek-v4-pro (billed to your DEEPSEEK_API_KEY · $"),
        "{text}"
    );
}

/// A shell script named `program` in `room/bin`, standing for an agent application.
#[cfg(unix)]
fn stand_in(room: &Path, program: &str, script: &str) -> String {
    use std::os::unix::fs::PermissionsExt as _;
    let bin = room.join("bin");
    std::fs::create_dir_all(&bin).expect("bin");
    let file = bin.join(program);
    std::fs::write(&file, format!("#!/bin/sh\n{script}\n")).expect("script");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).expect("mode");
    format!("{}:/usr/bin:/bin", bin.display())
}

/// An agent application whose ACP speaker is missing is named with its install line, never as a
/// command that would fail; named by the person anyway, the failure ends on that same line.
#[cfg(unix)]
#[test]
fn a_seat_without_its_adapter_is_shown_with_its_install_line() {
    let room = tempfile::tempdir().expect("room");
    let path = stand_in(room.path(), "claude", "exit 0");
    let env = [("PATH", path.as_str())];
    let sentence = "harmonise the tone of every reply";
    let text = screen(&compile(room.path(), &env, &[sentence]));
    let install = "npm i -g @agentclientprotocol/claude-agent-acp";
    assert!(text.contains(install), "{text}");
    assert!(!text.contains("  nika compile "), "no command: {text}");
    let named = [sentence, "--authoring-model", "claude-code/default"];
    let text = screen(&compile(room.path(), &env, &named));
    let last = text.lines().last().expect("a last line");
    assert!(last.starts_with("next · "), "{text}");
    assert!(last.contains(install), "{text}");
    assert!(!text.contains("1 call"), "nothing was sent: {text}");
}

/// A sign-in slower than a second is waited for, and seats are asked at the same time: two of them
/// cost the slowest one's wait, and the first is the command.
#[cfg(unix)]
#[test]
fn a_slow_sign_in_is_waited_for_beside_the_others() {
    let room = tempfile::tempdir().expect("room");
    let path = stand_in(room.path(), "claude", "sleep 1.5");
    stand_in(room.path(), "claude-agent-acp", "exit 1");
    stand_in(room.path(), "codex", "sleep 1.5");
    let env = [("PATH", path.as_str()), ("DEEPSEEK_API_KEY", KEY)];
    let sentence = "harmonise the tone of every reply";
    let text = screen(&compile(room.path(), &env, &[sentence]));
    assert!(!text.contains("not checked"), "{text}");
    let model = pasted(&text).pop().expect("a model");
    assert!(
        ["claude-code/default", "codex/default"].contains(&model.as_str()),
        "{text}"
    );
    for seat in ["Claude Code sign-in", "Codex sign-in"] {
        assert!(text.contains(seat), "`{seat}`: {text}");
    }
}

/// A sign-in that does not answer holds nothing back past the bound: the refusal says the seat was
/// not checked in time, in the machine document too, and a key that is set is the command.
#[cfg(unix)]
#[test]
fn a_sign_in_that_does_not_answer_is_said_not_checked_in_time() {
    let room = tempfile::tempdir().expect("room");
    let path = stand_in(room.path(), "claude", "sleep 25");
    stand_in(room.path(), "claude-agent-acp", "exit 1");
    let env = [("PATH", path.as_str()), ("DEEPSEEK_API_KEY", KEY)];
    let sentence = "harmonise the tone of every reply";
    let started = Instant::now();
    let doc = result(&compile(room.path(), &env, &[sentence, "--json"]));
    assert!(started.elapsed() < Duration::from_secs(15), "it waited");
    let next = &doc["next_action"];
    assert_eq!(next["authoring_model"], "deepseek/deepseek-v4-pro", "{doc}");
    let message = next["message"].as_str().expect("a message");
    let late = "Claude Code is installed and its sign-in was not checked in time (3 s)";
    assert!(message.contains(late), "{message}");
}

/// A destination that holds something is refused before a request is paid for, and the command
/// taught writes a free name.
#[test]
fn a_destination_that_exists_costs_no_request() {
    let room = tempfile::tempdir().expect("room");
    let kept = room.path().join("out.nika");
    std::fs::write(&kept, "mine").expect("a file");
    let sentence = "harmonise the tone of every reply";
    let env = [("DEEPSEEK_API_KEY", KEY)];
    let text = screen(&compile(room.path(), &env, &[sentence, "out.nika"]));
    let words = [
        "compile",
        sentence,
        "out-2.nika",
        "--authoring-model",
        "deepseek/deepseek-v4-pro",
    ];
    assert_eq!(pasted(&text), words, "{text}");
    assert!(
        text.contains("out.nika is already there, so the command writes out-2.nika"),
        "{text}"
    );
    let seat = LoopbackSeat::start(repaired());
    let base = seat.base();
    let env = [("NIKA_VLLM_BASE_URL", base.as_str())];
    let args = [
        sentence,
        "out.nika",
        "--authoring-model",
        "vllm/loopback-seat",
    ];
    let out = compile(room.path(), &env, &args);
    let refusal = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(out.status.code(), Some(3), "{refusal}");
    assert!(
        refusal.contains("destination exists; pass --force to overwrite"),
        "{refusal}"
    );
    assert_eq!(seat.bodies(), Vec::<Value>::new(), "no request was sent");
    assert_eq!(std::fs::read_to_string(&kept).expect("kept"), "mine");
}

/// The line that says what a model is sent, on the screen and in the machine document, for
/// `sentence` typed in `room` with a key set.
fn announced(room: &Path, sentence: &str) -> String {
    let env = [("DEEPSEEK_API_KEY", KEY)];
    let text = screen(&compile(room, &env, &[sentence]));
    let line = (text.lines())
        .find(|line| line.starts_with("What it is sent: "))
        .expect("the line on what is sent");
    let doc = result(&compile(room, &env, &[sentence, "--json"]));
    let message = doc["next_action"]["message"].as_str().expect("a message");
    assert!(message.contains(line), "{message}");
    line.to_owned()
}

/// Every request a scripted seat receives when it is given `sentence` and answers `script`.
fn received(room: &Path, sentence: &str, script: Vec<String>, extra: &[&str]) -> (String, String) {
    let seat = LoopbackSeat::start(script);
    let base = seat.base();
    let env = [("NIKA_VLLM_BASE_URL", base.as_str())];
    let mut args = vec![sentence, "--authoring-model", "vllm/loopback-seat"];
    args.extend(extra);
    let text = screen(&compile(room, &env, &args));
    (Value::from(seat.bodies()).to_string(), text)
}

/// Everything of the person's files that the request holds is announced before the yes: a file by
/// its name, a header or a key as a name, a cell as a short value. The sentence may be one clause
/// the reader records no plan of, name a folder, or a file that is elsewhere.
#[test]
fn what_a_model_is_sent_of_a_named_file_is_said() {
    let room = tempfile::tempdir().expect("room");
    for (path, text) in [
        (
            "clients.csv",
            "refclient,town,remarque\n1,Quimper,the first private row\n2,Quimper,the second private row\n3,Brest,the third private row\n",
        ),
        (
            "secret.json",
            r#"[{"villeport":"Morlaix"},{"villeport":"Morlaix"},{"villeport":"Roscoff"}]"#,
        ),
        (
            "salaries/alice-martin.csv",
            "personne,echelon\nzoe,Grade9\nemil,Grade9\nfred,Grade9\n",
        ),
        ("salaries/bruno-leroy.csv", ""),
        ("deep/tarifs.csv", "nomtarif,montant\n"),
    ] {
        let path = room.path().join(path);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("a folder");
        std::fs::write(path, text).expect("a file");
    }
    let columns = "the column names (a CSV's first line)";
    let (names, values) = (
        ["refclient", "remarque", "echelon", "nomtarif", "villeport"],
        "a few short values",
    );
    let cells = ["Quimper", "Brest", "Morlaix", "Roscoff", "Grade9"];
    let files = [
        "clients.csv",
        "secret.json",
        "alice-martin",
        "bruno-leroy",
        "deep/tarifs.csv",
    ];
    for (sentence, holds) in [
        (
            "harmonise the tone of ./clients.csv",
            &["remarque", "Quimper", "Brest"][..],
        ),
        (
            "Harmonise the towns of ./clients.csv",
            &["remarque", "Quimper"],
        ),
        (
            "Read ./clients.csv and harmonise the tone of every town into ./out/towns.md",
            &["Quimper"],
        ),
        (
            "harmonise the tone of ./secret.json",
            &["villeport", "Morlaix"],
        ),
        (
            "harmonise the tone of the files in ./salaries",
            &["alice-martin", "bruno-leroy", "Grade9"],
        ),
        (
            "harmonise the tone of tarifs.csv",
            &["deep/tarifs.csv", "nomtarif"],
        ),
        ("harmonise the tone of every reply", &[]),
    ] {
        let line = announced(room.path(), sentence);
        let (request, _) = received(room.path(), sentence, vec!["not a plan".to_owned()], &[]);
        for held in holds {
            assert!(request.contains(held), "`{held}` is sent for: {sentence}");
        }
        assert!(
            !request.contains("private row"),
            "no row is sent: {sentence}"
        );
        for file in files.iter().filter(|file| request.contains(**file)) {
            assert!(line.contains(file), "`{file}` is sent, unsaid: {line}");
        }
        let shape = line.contains(columns) || line.contains("the key names");
        for name in names.iter().filter(|name| request.contains(**name)) {
            assert!(shape, "`{name}` is sent, unsaid: {line}");
        }
        for cell in cells.iter().filter(|cell| request.contains(**cell)) {
            assert!(line.contains(values), "`{cell}` is sent, unsaid: {line}");
        }
    }
}

/// The judge of the workflow a model wrote reads a trial run of it: the rows of a named file leave
/// then, which the line says before the yes.
#[test]
fn the_text_a_trial_run_reads_is_sent_to_the_judge_and_said_before() {
    let room = tempfile::tempdir().expect("room");
    let rows = "refclient,remarque\n1,the first private row\n2,the second private row\n";
    std::fs::write(room.path().join("clients.csv"), rows).expect("a file");
    let sentence = "Read ./clients.csv and do something clever with it, then write ./copy.csv";
    let line = announced(room.path(), sentence);
    let copy = json!({"name": "copy", "tasks": [
        {"id": "read_source", "verb": "invoke", "tool": "nika:read", "purpose": "read_source",
         "reads": ["./clients.csv"]},
        {"id": "write_result", "verb": "invoke", "tool": "nika:write", "purpose": "write_result",
         "writes": ["./copy.csv"], "with": [{"name": "text", "from": "read_source"}]},
    ], "questions": [], "gaps": [], "notes": "read, write"});
    let script = [
        copy,
        json!({"fills": [], "notes": "no holes"}),
        json!({"choice": "faithful"}),
        json!({"choice": "carried"}),
    ];
    let script = script.iter().map(Value::to_string).collect();
    let extra = ["--authoring-strategy", "sketch", "--hot-policy", "off"];
    let (requests, text) = received(room.path(), sentence, script, &extra);
    assert!(requests.contains("the second private row"), "{text}");
    assert!(
        line.ends_with("Then, to judge the workflow it wrote, it can be sent the text of the files you name and of what a trial run here writes."),
        "{line}"
    );
}

/// A signed-in application stands for a provider with no key: what is said of its terms does not
/// change once the file is written.
#[cfg(unix)]
#[test]
fn a_seat_has_the_same_words_before_and_after_the_file_is_written() {
    let room = tempfile::tempdir().expect("room");
    let path = stand_in(room.path(), "claude", "exit 0");
    stand_in(room.path(), "claude-agent-acp", "exit 1");
    let env = [("PATH", path.as_str())];
    let text = screen(&compile(room.path(), &env, &[SUMMARY, "out.nika"]));
    let through =
        "seat claude-code · task data leaves this machine through the seat · its terms: unknown";
    assert!(text.contains(through), "{text}");
    let words = pasted(&text);
    let words: Vec<&str> = words.iter().skip(1).map(String::as_str).collect();
    let text = screen(&compile(room.path(), &env, &words));
    assert!(room.path().join("out.nika").exists(), "{text}");
    let ending = format!("{through}\nnext · nika check out.nika\nthen · nika run out.nika\n");
    assert!(text.ends_with(&ending), "{text}");
    assert!(!text.contains("training"), "the API's terms: {text}");
}

/// Two triggers for one workflow are the person's to settle whoever reads the sentence: no paid
/// command is proposed, and the ending is the same after a model has read it.
#[test]
fn a_sentence_with_two_triggers_proposes_no_paid_command() {
    let room = tempfile::tempdir().expect("room");
    let sentence =
        "Every Monday at 9, and every Friday, read ./a.md and harmonise its tone into ./b.md";
    let env = [("DEEPSEEK_API_KEY", KEY)];
    let out = compile(room.path(), &env, &[sentence, "out.nika"]);
    let text = screen(&out);
    assert_eq!(out.status.code(), Some(2), "{text}");
    assert!(text.contains("the request states two triggers"), "{text}");
    no_useless_advice(&text);
    assert!(!text.contains("--authoring-model"), "{text}");
    let last =
        "next · compile again with one of the two triggers in the sentence, or once for each";
    assert_eq!(text.lines().last(), Some(last), "{text}");
    let doc = result(&compile(room.path(), &env, &[sentence, "--json"]));
    assert_eq!(doc.get("next_action"), None, "{doc}");
}

/// A server that holds an embedding model alone reads nothing: the key that is set is the command,
/// and one line says why the server is not.
#[test]
fn a_server_that_only_embeds_leaves_a_key_its_place() {
    let room = tempfile::tempdir().expect("room");
    let server = ModelServer::start(&["all-minilm:latest"]);
    let base = format!("http://127.0.0.1:{}", server.0);
    let sentence = "harmonise the tone of every reply";
    let env = [
        ("NIKA_OLLAMA_BASE_URL", base.as_str()),
        ("DEEPSEEK_API_KEY", KEY),
    ];
    let said = format!(
        "Your ollama server at 127.0.0.1:{} lists only models that write no text (all-minilm:latest): none can read a sentence.",
        server.0
    );
    let text = screen(&compile(room.path(), &env, &[sentence]));
    let words = [
        "compile",
        sentence,
        "--authoring-model",
        "deepseek/deepseek-v4-pro",
    ];
    assert_eq!(pasted(&text), words, "{text}");
    assert!(text.contains(&said), "{text}");
    for asked in [sentence, SUMMARY] {
        let text = screen(&compile(room.path(), &env[..1], &[asked]));
        assert!(text.contains(&said), "{text}");
        assert!(!text.contains("ollama/all-minilm"), "{text}");
        assert!(!text.contains("nika compile "), "{text}");
    }
}

/// A call that got no answer ends on one thing to do: another key when it was refused, another
/// model when that one is not there, a payment when the account asks for one, the same command again
/// otherwise.
#[test]
fn a_failed_call_ends_on_one_next_step() {
    let last = |status: &str, model: &str, env: &str| {
        let room = tempfile::tempdir().expect("room");
        let seat = LoopbackSeat::start(vec![format!("status {status}")]);
        let base = format!("http://{}/v1/chat/completions", seat.base());
        let env = [(env, base.as_str()), ("DEEPSEEK_API_KEY", KEY)];
        let sentence = "harmonise the tone of every reply";
        let args = [sentence, "--authoring-model", model];
        let text = screen(&compile(room.path(), &env, &args));
        assert!(!text.contains(KEY), "{text}");
        assert!(!text.contains("/intelligence"), "a shell has none: {text}");
        text.lines().last().expect("a last line").to_owned()
    };
    assert_eq!(
        last("500", "vllm/loopback-seat", "NIKA_VLLM_BASE_URL"),
        "next · run the same command again; if it fails again, name another model with --authoring-model"
    );
    assert_eq!(
        last("404", "vllm/loopback-seat", "NIKA_VLLM_BASE_URL"),
        "next · vllm knows no vllm/loopback-seat: name one it serves with --authoring-model (nika catalog lists the models Nika knows)"
    );
    assert_eq!(
        last("402", "deepseek/deepseek-flash", "NIKA_DEEPSEEK_BASE_URL"),
        "next · the deepseek account refuses this call for payment: add credit or raise its limit, or name another model with --authoring-model"
    );
    assert_eq!(
        last("401", "deepseek/deepseek-flash", "NIKA_DEEPSEEK_BASE_URL"),
        "next · put a key deepseek accepts in DEEPSEEK_API_KEY and run the same command again, or name another model with --authoring-model"
    );
}

/// The calls counted are the ones that left: the one the limit refused here is not.
#[test]
fn a_call_the_limit_refused_is_not_counted() {
    let room = tempfile::tempdir().expect("room");
    let refused = json!({"candidate": "not a workflow", "questions": [], "gaps": [], "notes": ""});
    let seat = LoopbackSeat::start(vec![refused.to_string()]);
    let base = seat.base();
    let env = [("NIKA_VLLM_BASE_URL", base.as_str())];
    let intent = "Review this customer request and harmonise the tone of the support reply";
    let mut args = vec![intent, "--authoring-model", "vllm/loopback-seat"];
    args.extend(["--authoring-max-calls", "1"]);
    let out = compile(room.path(), &env, &[&args[..], &["--json"]].concat());
    let receipt = result(&out)["provenance"]["authoring"].clone();
    assert_eq!(seat.bodies().len(), 1, "{receipt}");
    assert_eq!(
        receipt["calls"], 2,
        "the refused call is counted: {receipt}"
    );
    let text = screen(&compile(room.path(), &env, &args));
    assert_eq!(seat.bodies().len(), 2, "{text}");
    assert!(
        text.contains("authoring · vllm/loopback-seat · 1 call · "),
        "{text}"
    );
}
