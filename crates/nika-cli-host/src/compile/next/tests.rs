// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a compile proposes over a stated machine: no environment, seat or key is read here.

use super::reach::moved;
use super::*;
use crate::compile::CompileCommand;
use clap::Parser as _;
use nika_onboard::compile::{AuthoringReceipt, CompileRequest, compile};
use nika_providers::SeatFact;
use nika_providers::probe::{AccessClass, ExecutionLocus, ModelListing, ProviderReadiness};

#[derive(clap::Parser)]
struct Typed {
    #[command(flatten)]
    command: CompileCommand,
}

fn typed(words: &[&str]) -> CompileCommand {
    Typed::parse_from([&["compile"][..], words].concat()).command
}

/// A provider's row at `endpoint`, its own when none is given.
fn row(
    id: &str,
    class: AccessClass,
    locus: ExecutionLocus,
    endpoint: Option<&str>,
) -> ProviderProbe {
    let readiness = ProviderReadiness::new(true, true, None, None, true, locus, class);
    let seed = nika_providers::profile::seed();
    let own = (seed.iter().find(|p| p.id == id)).map_or("", |p| p.base_url);
    let var = format!("{}_API_KEY", id.to_ascii_uppercase());
    let endpoint = endpoint.unwrap_or(own);
    ProviderProbe::new(id, true, true, var, true, readiness, endpoint)
}

/// The row of a provider whose key is set, at its own endpoint unless the operator moved it.
fn keyed(id: &str, endpoint: Option<&str>) -> ProviderProbe {
    let locus = endpoint.map_or(ExecutionLocus::Cloud, |_| ExecutionLocus::Remote);
    row(id, AccessClass::Api, locus, endpoint)
}

/// The row of a provider whose key is not set.
#[cfg(feature = "access-harness")]
fn unkeyed(id: &str) -> ProviderProbe {
    let mut probe = keyed(id, None);
    probe.key_present = false;
    probe.readiness.configured = false;
    probe
}

/// The row of a local provider whose server answered with the models it `lists`.
fn serving(id: &str, lists: &[&str]) -> ProviderProbe {
    let mut probe = row(id, AccessClass::Local, ExecutionLocus::Loopback, None);
    let mut listing = ModelListing::new("");
    listing.http_status = Some(200);
    listing.protocol_compatible = Some(true);
    listing.models = lists.iter().map(|name| (*name).to_owned()).collect();
    probe.readiness.model_listing = Some(listing);
    probe
}

/// An agent application signed in, with what authoring starts.
fn seat(id: &str, serves: &str) -> SeatFact {
    SeatFact::new(id, vec![serves.to_owned()], true, true, true)
}

fn claude_code() -> SeatFact {
    seat("claude-code", "anthropic")
}

fn reach(probes: Vec<ProviderProbe>, seats: Vec<SeatFact>) -> Reach {
    Reach {
        probes,
        seats,
        unchecked: Vec::new(),
    }
}

/// The models a machine reads a sentence with, in the order it proposes them.
fn named(reach: &Reach) -> Vec<String> {
    (reach.readers().into_iter())
        .map(|reader| reader.model)
        .collect()
}

/// A key reads with the strongest model it is set for, and says who pays and the catalogue's
/// price; a key that writes no workflow, or whose endpoint the operator moved, reads nothing.
#[test]
fn a_key_reads_with_its_strongest_model_at_its_price() {
    assert_eq!(named(&reach(Vec::new(), Vec::new())), Vec::<String>::new());
    let price = nika_catalog::find_pricing_for("deepseek/deepseek-v4-pro").expect("priced");
    assert_eq!(
        reach(vec![keyed("deepseek", None)], Vec::new()).readers(),
        [Reader {
            model: "deepseek/deepseek-v4-pro".to_owned(),
            who: format!(
                "billed to your DEEPSEEK_API_KEY · ${} in, ${} out per million tokens, list price",
                price.input_per_million, price.output_per_million
            ),
        }]
    );
    let row = nika_catalog::find_provider("anthropic").expect("a provider");
    assert_eq!(
        named(&reach(vec![keyed("anthropic", None)], Vec::new())),
        [format!("anthropic/{}", row.strongest_or_default().0)]
    );
    // A provider that answers questions only (a decision seat) writes no workflow.
    let both = vec![keyed("typesafe", None), keyed("deepseek", None)];
    assert_eq!(
        named(&reach(both, Vec::new())),
        ["deepseek/deepseek-v4-pro"]
    );
    // What a gateway in the provider's place serves is unknown: it is not proposed.
    let moved = keyed("deepseek", Some("https://gateway.example/v1"));
    assert_eq!(named(&reach(vec![moved], Vec::new())), Vec::<String>::new());
    // A price the catalogue does not hold is not « unpriced », which reads as free.
    let unheld = reach::list_price("deepseek/no-such-model");
    assert_eq!(unheld, "price not known here");
}

/// A seat that is signed in (in the order every default reads), then a server of this machine, come
/// before a key that is billed; a model a local server passes on to its own cloud comes last and
/// says so.
#[test]
fn what_is_here_reads_before_a_key_that_is_billed() {
    let ollama = serving(
        "ollama",
        &["nomic-embed-text", "gpt-oss:120b-cloud", "qwen3.5:9b"],
    );
    let all = reach(
        vec![keyed("deepseek", None), ollama],
        vec![seat("kimi-code", "moonshot"), claude_code()],
    );
    assert_eq!(
        named(&all),
        [
            "kimi-code/default",
            "claude-code/default",
            "ollama/qwen3.5:9b",
            "deepseek/deepseek-v4-pro"
        ]
    );
    let readers = all.readers();
    assert_eq!(
        readers[1].who,
        "through your Claude Code sign-in, whose plan or key pays"
    );
    assert_eq!(readers[2].who, "served at 127.0.0.1:11434 on this machine");
    let own = serving("ollama", &["a-model", "qwen3.5:4b"]);
    assert_eq!(named(&reach(vec![own], Vec::new())), ["ollama/qwen3.5:4b"]);
    let cloud = serving("ollama", &["gpt-oss:120b-cloud"]);
    let cloud = reach(vec![cloud, keyed("deepseek", None)], Vec::new());
    assert_eq!(
        named(&cloud),
        ["deepseek/deepseek-v4-pro", "ollama/gpt-oss:120b-cloud"]
    );
    assert_eq!(
        cloud.readers()[1].who,
        "served at 127.0.0.1:11434, which passes it on to its own cloud"
    );
    // A page on the port is no model server, and one server under two names is one reader.
    let mut page = serving("vllm", &["x"]);
    if let Some(listing) = &mut page.readiness.model_listing {
        listing.protocol_compatible = Some(false);
    }
    let shared = vec![
        page,
        serving("llamacpp", &["m"]),
        serving("localai", &["m"]),
    ];
    assert_eq!(named(&reach(shared, Vec::new())), ["llamacpp/m"]);
}

/// A model that only embeds, ranks or decides reads nothing, whatever family its name is of: a key
/// that is set keeps its place, and one line says what the server holds.
#[test]
fn a_server_that_holds_no_model_that_writes_is_said_and_never_proposed() {
    for name in [
        "all-minilm:latest",
        "bge-m3",
        "Nomic-Embed-Text",
        "snowflake-arctic-embed2",
        "someone/paraphrase-multilingual",
        "laya",
        "bge-reranker-v2-m3",
    ] {
        let beside = vec![serving("ollama", &[name]), keyed("deepseek", None)];
        let here = reach(beside, Vec::new());
        assert_eq!(named(&here), ["deepseek/deepseek-v4-pro"], "{name}");
        assert_eq!(
            here.unready(None),
            [format!(
                "Your ollama server at 127.0.0.1:11434 lists only models that write no text ({name}): none can read a sentence."
            )]
        );
        let alone = reach(vec![serving("ollama", &[name])], Vec::new());
        assert!(alone.runner().is_none(), "{name} runs no step");
        let chat = reach(vec![serving("ollama", &[name, "mistral"])], Vec::new());
        assert_eq!(named(&chat), ["ollama/mistral"], "{name}");
        assert_eq!(chat.unready(None), Vec::<String>::new(), "{name}");
    }
}

/// A seat that cannot answer is never the command: signed out it is not named, without its ACP
/// speaker it has its install line, and one whose sign-in did not answer in time is said not
/// checked, and proposed only when nothing surer is here.
#[test]
fn a_seat_that_is_not_ready_says_what_it_lacks() {
    let mut signed_out = claude_code();
    signed_out.signed_in = false;
    let out = reach(Vec::new(), vec![signed_out.clone()]);
    assert_eq!((named(&out), out.unready(None)), (Vec::new(), Vec::new()));
    let mut mute = claude_code();
    mute.adapter_present = false;
    let bare = reach(Vec::new(), vec![mute]);
    assert_eq!(named(&bare), Vec::<String>::new());
    let install = bare.unready(None);
    assert_eq!(install.len(), 1);
    assert!(
        install[0].contains("npm i -g @agentclientprotocol/claude-agent-acp"),
        "{install:?}"
    );
    let late = "not checked in time (3 s)";
    let unsure = Reach {
        probes: Vec::new(),
        seats: vec![signed_out],
        unchecked: vec![("claude-code".to_owned(), late.to_owned())],
    };
    assert_eq!(named(&unsure), Vec::<String>::new());
    let proposed = unsure.unsure().expect("proposed for want of a surer one");
    assert_eq!(proposed.model, "claude-code/default");
    assert!(proposed.who.ends_with(late), "{}", proposed.who);
    assert_eq!(
        unsure.unready(None),
        [format!(
            "Claude Code is installed and its sign-in was {late}: --authoring-model claude-code/default uses it."
        )]
    );
    assert_eq!(
        unsure.unready(Some("claude-code/default")),
        Vec::<String>::new()
    );
    // A sign-in file that cannot say whether the service still serves the account is no proof.
    let gemini = seat("gemini-cli", "gemini");
    let beside = reach(vec![keyed("deepseek", None)], vec![gemini]);
    assert_eq!(named(&beside), ["deepseek/deepseek-v4-pro"]);
    let line = beside.unready(None).concat();
    assert!(line.starts_with("Gemini CLI is installed"), "{line}");
    assert_eq!(
        beside.unsure().map(|reader| reader.model).as_deref(),
        Some("gemini-cli/default")
    );
    let away = row(
        "ollama",
        AccessClass::Local,
        ExecutionLocus::Remote,
        Some("http://gpu.invalid:11434/v1/chat/completions"),
    );
    assert_eq!(
        reach(vec![away], Vec::new()).unready(None),
        [
            "Your ollama server at gpu.invalid:11434 was not asked (that is no loopback address): name its model with --authoring-model ollama/<model>."
        ]
    );
}

/// The answer proposed to the model question is one a file can name, and its data line is the
/// check's: a seat's provider through that seat, or through its key when one is set.
#[cfg(feature = "access-harness")]
#[test]
fn the_runtime_model_says_where_its_data_goes() {
    let row = nika_catalog::find_provider("anthropic").expect("a provider");
    let own = format!("anthropic/{}", row.default_model);
    let seat_only = reach(Vec::new(), vec![claude_code()]);
    assert_eq!(
        terms(&seat_only, "claude-code/default"),
        (
            own.clone(),
            "seat claude-code · task data leaves this machine through the seat · its terms: unknown"
                .to_owned(),
            "price not known here".to_owned()
        )
    );
    let both = reach(vec![keyed("anthropic", None)], vec![claude_code()]);
    let (model, journey, price) = terms(&both, "claude-code/default");
    let cloud = "cloud endpoint anthropic · task data leaves this machine · retention ";
    assert_eq!(model, own);
    assert!(journey.starts_with(cloud), "{journey}");
    assert!(price.ends_with("per million tokens, list price"), "{price}");
    // With no authoring model named, a key runs its provider's default model, not the strongest
    // one that reads the sentence.
    let runner = |reach: &Reach| reach.runner().map(|runtime| runtime.model);
    assert_eq!(runner(&seat_only), Some(own.clone()));
    let key = reach(vec![keyed("anthropic", None)], Vec::new());
    assert_eq!(runner(&key), Some(own));
    assert_eq!(runner(&reach(Vec::new(), Vec::new())), None);
    // A seat this machine does not hold proposes nothing, nor one that answers no `infer:` step.
    assert!(both.runtime("codex/default").is_none());
    let kimi = reach(Vec::new(), vec![seat("kimi-code", "moonshot")]);
    assert!(kimi.runtime("kimi-code/default").is_none());
    assert_eq!(runner(&kimi), None);
}

/// A run takes a seat for a provider with no key: the seat's words are said before and after the
/// file is written, never the terms of the provider's own API.
#[cfg(feature = "access-harness")]
#[test]
fn a_provider_with_no_key_is_reached_through_the_seat_that_serves_it() {
    let own = "anthropic/claude-sonnet-4-6";
    let call = ModelEndpoint::resolved("a".to_owned(), own.to_owned());
    let through =
        "seat claude-code · task data leaves this machine through the seat · its terms: unknown";
    let mut late = reach(vec![unkeyed("anthropic")], vec![claude_code()]);
    let seated = || (through.to_owned(), false);
    assert_eq!(late.journey(&call, false), seated());
    assert_eq!(terms(&late, own).1, through);
    // Its sign-in could not be checked: with no key, a run has no other route.
    late.seats[0].signed_in = false;
    let (api, here) = late.journey(&call, false);
    assert!(api.starts_with("cloud endpoint anthropic · "), "{api}");
    assert!(!here);
    let why = "not checked in time (3 s)".to_owned();
    late.unchecked.push(("claude-code".to_owned(), why));
    assert_eq!(late.journey(&call, false), seated());
    // A key is taken before a seat nobody named.
    let both = reach(vec![keyed("anthropic", None)], vec![claude_code()]);
    assert_eq!(both.journey(&call, false).0, api);
    // A seat that answers no `infer:` step still drives an agent's loop.
    let kimi = reach(
        vec![unkeyed("moonshot")],
        vec![seat("kimi-code", "moonshot")],
    );
    let call = ModelEndpoint::resolved("a".to_owned(), "moonshot/kimi-k2.5".to_owned());
    assert!(kimi.journey(&call, true).0.starts_with("seat kimi-code · "));
    let step = kimi.journey(&call, false).0;
    assert!(step.starts_with("cloud endpoint moonshot · "), "{step}");
}

/// An agent's loop is told from a one-shot step by the file itself.
#[test]
fn a_task_is_an_agents_when_the_file_says_so() {
    let file = "nika: two\nmodel: mock/echo\npermits: {}\ntasks:\n  ask:\n    infer: { prompt: text, max_tokens: 64 }\n  look:\n    agent: { prompt: text, max_turns: 2 }\n";
    assert!(agent(file, "look"));
    assert!(!agent(file, "ask"));
    assert!(!agent("no workflow", "look"));
}

fn terms(reach: &Reach, author: &str) -> (String, String, String) {
    let runtime = reach.runtime(author).expect("a runtime model");
    let (journey, price) = reach.terms(&runtime);
    (runtime.model, journey, price)
}

/// « Stays on this machine » is said of a local provider at its own address alone. An endpoint the
/// person put in a provider's place says its address, and that a server here may send the data on.
#[test]
fn an_endpoint_the_person_moved_never_says_the_data_stays() {
    let own = |probes: Vec<ProviderProbe>, model: &str| {
        let (_, journey, price) = terms(&reach(probes, Vec::new()), model);
        (journey, price)
    };
    let local = |endpoint| {
        row(
            "ollama",
            AccessClass::Local,
            ExecutionLocus::Loopback,
            endpoint,
        )
    };
    let stays = (
        "local endpoint ollama · task data stays on this machine".to_owned(),
        "no price: your machine runs it".to_owned(),
    );
    for same in [None, Some("http://localhost:11434/v1/chat/completions")] {
        assert_eq!(own(vec![local(same)], "ollama/qwen3.5:9b"), stays);
    }
    let (journey, price) = own(vec![local(None)], "ollama/gpt-oss:120b-cloud");
    assert!(journey.ends_with("where task data ends is not known here"));
    assert_eq!(price, "price not known here");
    let unknown = "price not known here".to_owned();
    let gateway = "http://localhost:4000/v1/chat/completions";
    for (moved, model) in [
        (keyed("deepseek", Some(gateway)), "deepseek/deepseek-flash"),
        (local(Some(gateway)), "ollama/qwen3.5:9b"),
    ] {
        let provider = moved.id.clone();
        assert_eq!(
            own(vec![moved], model),
            (
                format!(
                    "your own endpoint for {provider} at localhost:4000 on this machine · where that server sends task data is not known here"
                ),
                unknown.clone()
            )
        );
    }
    let away = keyed("deepseek", Some("https://gateway.example/v1"));
    assert_eq!(
        moved(std::slice::from_ref(&away), "deepseek").as_deref(),
        Some("gateway.example")
    );
    assert_eq!(
        own(vec![away], "deepseek/deepseek-flash"),
        (
            "your own endpoint for deepseek at gateway.example · task data leaves this machine"
                .to_owned(),
            unknown
        )
    );
}

/// What is sent is read in the request: each file by its name, the shape its kind has, and values
/// only when one is there. A path that is absent was typed; any other goes by its name.
#[test]
fn what_is_sent_is_said_from_the_request() {
    let verdict = "Then, to judge the workflow it wrote, it can be sent the text of the files you name and of what a trial run here writes.";
    let said = |rows: Value| {
        let request = CompileRequest::create("harmonise the tone");
        sent(&request.with_knowledge(json!({"observed": rows})))
    };
    let none = sent(&CompileRequest::create("harmonise the tone"));
    let alone = format!("What it is sent: this sentence. {verdict}");
    assert_eq!(none, alone);
    assert_eq!(said(json!([{"path": "./a.csv", "state": "absent"}])), alone);
    let table = json!({"path": "./a.csv", "state": "observed", "kind": "csv",
        "columns": ["town"], "values": {"town": ["Quimper"]}});
    let keys = json!({"path": "./d/b.json", "state": "observed", "kind": "json",
        "columns": ["city"]});
    let blank = json!({"path": "./d/alice.csv", "state": "empty", "kind": "csv"});
    let shape = "the size and the kinds of values";
    for (rows, words) in [
        (
            json!([table]),
            format!(
                "and, from ./a.csv, the column names (a CSV's first line), a few short values, {shape}"
            ),
        ),
        (
            json!([keys, blank]),
            format!(
                "and, from ./d/b.json, the key names, {shape}; of ./d/alice.csv, the name alone"
            ),
        ),
        (
            json!([table, keys]),
            format!(
                "and, from ./a.csv, ./d/b.json, the column names (a CSV's first line) and the key names, a few short values, {shape}"
            ),
        ),
    ] {
        assert_eq!(
            said(rows),
            format!("What it is sent: this sentence {words}. {verdict}")
        );
    }
}

/// What an unread sentence ends on, for `words` typed on the machine `reach`.
fn unread(
    words: &[&str],
    out: &CompileOutcome,
    reach: &dyn Fn(Vec<ProviderProbe>) -> Reach,
) -> bool {
    let command = typed(words);
    let door = Door {
        args: &command.args,
        authority: &command.authority,
        request: &CompileRequest::create(words[0]),
        probes: &Vec::new,
        ask: reach,
    };
    Unread::of(out, &door).is_some()
}

/// A sentence goes to a model only when a model can settle it: a contradiction is the person's, a
/// change of a workflow in words needs a base saved with its record, and one word is a name.
#[test]
fn a_contradiction_a_change_and_a_name_are_never_sent_to_a_model() {
    let none: &dyn Fn(Vec<ProviderProbe>) -> Reach = &|_| Reach::default();
    let sentence = "harmonise the tone of every reply";
    let mut out = compile(&CompileRequest::create(sentence)).expect("compiles");
    assert!(unread(&[sentence], &out, none));
    let change = ["--base", "a.nika", "--change", sentence];
    assert!(!unread(&change, &out, none), "a change of a workflow");
    assert!(!unread(&["chian"], &out, none), "a slip on a name");
    // Scripts that put no space between words: one long word is a sentence.
    for whole in [
        "读取所有收据并制作表格",
        "領収書を読んで表を作る",
        "อ่านใบเสร็จทั้งหมดแล้วทำตาราง",
    ] {
        assert!(unread(&[whole], &out, none), "{whole}");
    }
    let mut theirs = out.diagnostics[0].clone();
    for kind in [DiagnosticKind::RequiresHuman, DiagnosticKind::Refused] {
        theirs.kind = kind;
        out.diagnostics.push(theirs.clone());
        assert!(!unread(&[sentence], &out, none), "the person's to settle");
        out.diagnostics.pop();
    }
}

/// Two triggers for one workflow stay after a model has read the request: no paid command is
/// proposed, and the last line is what settles it.
#[test]
fn two_triggers_are_settled_before_a_model_is_paid() {
    let none: &dyn Fn(Vec<ProviderProbe>) -> Reach = &|_| Reach::default();
    let sentence =
        "Every Monday at 9, and every Friday, read ./a.md and harmonise its tone into ./b.md";
    let request = CompileRequest::create(sentence);
    let out = compile(&request).expect("compiles");
    assert!(two_triggers(&out), "{:?}", out.diagnostics);
    assert!(!unread(&[sentence], &out, none));
    let command = typed(&[sentence]);
    let door = Door {
        args: &command.args,
        authority: &command.authority,
        request: &request,
        probes: &Vec::new,
        ask: none,
    };
    assert_eq!(
        closing(&out, &door, None).as_deref(),
        Some(
            "next · compile again with one of the two triggers in the sentence, or once for each\n"
        )
    );
}

/// The last line after a call that got no answer is one thing to do, and it fits the failure.
#[test]
fn a_call_that_failed_ends_on_one_thing_to_do() {
    let sentence = "harmonise the tone of every reply";
    let step =
        |model: &str, failure: &str, said: &str, reach: &dyn Fn(Vec<ProviderProbe>) -> Reach| {
            let mut out = compile(&CompileRequest::create(sentence)).expect("compiles");
            let mut receipt = AuthoringReceipt::new(model);
            receipt.context = vec![json!({"result": {"failure_kind": failure}})];
            out.provenance.authoring = Some(receipt);
            out.diagnostics[0].message = said.to_owned();
            let command = typed(&[sentence, "--authoring-model", model]);
            let door = Door {
                args: &command.args,
                authority: &command.authority,
                request: &CompileRequest::create(sentence),
                probes: &|| vec![keyed("deepseek", None)],
                ask: reach,
            };
            closing(&out, &door, None)
        };
    let nothing: &dyn Fn(Vec<ProviderProbe>) -> Reach = &|_| Reach::default();
    let again = Some("next · run the same command again; if it fails again, name another model with --authoring-model\n".to_owned());
    for failure in ["provider_error", "timeout"] {
        assert_eq!(step("deepseek/x", failure, "HTTP 500", nothing), again);
    }
    assert_eq!(
        step("deepseek/x", "provider_error", &format!("deepseek {KEY_REFUSED} (HTTP 401)"), nothing),
        Some("next · put a key deepseek accepts in DEEPSEEK_API_KEY and run the same command again, or name another model with --authoring-model\n".to_owned())
    );
    let absent = "provider endpoint or model not found (HTTP 404); the provider said: \"no\"";
    assert_eq!(
        step("deepseek/x", "provider_error", absent, nothing),
        Some("next · deepseek knows no deepseek/x: name one it serves with --authoring-model (nika catalog lists the models Nika knows)\n".to_owned())
    );
    for unpaid in [
        "provider quota exhausted (credit balance): top up the account (HTTP 402)",
        "the key's spending limit is reached: raise the key's limit (HTTP 402)",
    ] {
        assert_eq!(
            step("deepseek/x", "provider_error", unpaid, nothing),
            Some("next · the deepseek account refuses this call for payment: add credit or raise its limit, or name another model with --authoring-model\n".to_owned())
        );
    }
    let lacking: &dyn Fn(Vec<ProviderProbe>) -> Reach = &|_| {
        let mut seat = claude_code();
        seat.adapter_present = false;
        reach(Vec::new(), vec![seat])
    };
    let install = step(
        "claude-code/default",
        "provider_error",
        "cannot spawn",
        lacking,
    );
    assert!(
        install
            .as_ref()
            .is_some_and(|line| line.contains("npm i -g @agentclientprotocol/claude-agent-acp")),
        "{install:?}"
    );
    let out: &dyn Fn(Vec<ProviderProbe>) -> Reach = &|_| {
        let mut seat = claude_code();
        seat.signed_in = false;
        reach(Vec::new(), vec![seat])
    };
    let sign_in = step("claude-code/default", "provider_error", "no session", out);
    assert!(
        sign_in
            .as_ref()
            .is_some_and(|line| line.contains("Sign in to Claude Code itself")),
        "{sign_in:?}"
    );
}

/// The answer a question takes is shown by example, never as the name of a syntax.
#[test]
fn a_question_shows_the_answer_it_takes() {
    let out = compile(&CompileRequest::create("summarize ./a.md")).expect("compiles");
    let mut asked = out.questions.first().expect("a question").clone();
    asked.key = "const.path".to_owned();
    asked.options = Vec::new();
    for (kind, shown) in [
        (
            QuestionType::Text,
            "for example --answer 'const.path=\"your text\"'",
        ),
        (
            QuestionType::Literal,
            "for example --answer const.path=10 (a number, true or false), or --answer 'const.path=\"your text\"' for a text",
        ),
    ] {
        asked.answer_type = kind;
        assert_eq!(example(&asked), [shown]);
    }
}

/// The command taught is the one typed: every flag kept, an answer to the same question
/// replaced, a word a shell or the parser would read otherwise protected.
#[test]
fn the_command_taught_is_the_command_typed() {
    let again = |words: &[&str], flag: &str, value: &str| {
        let command = typed(words);
        let door = Door {
            args: &command.args,
            authority: &command.authority,
            request: &CompileRequest::create(words[0]),
            probes: &Vec::new,
            ask: &|_| Reach::default(),
        };
        door.again(flag, value)
    };
    let model = ["--authoring-model", "deepseek/deepseek-v4-pro"];
    assert_eq!(
        again(
            &["l'ami dit", "out.nika", "--force", "--json"],
            model[0],
            model[1]
        ),
        "nika compile 'l'\\''ami dit' out.nika --authoring-model deepseek/deepseek-v4-pro --force"
    );
    let mut words = vec!["draft it", "-o", "x.nika", "--answer", "model=\"a/b\""];
    words.extend(["--answer", "k=1", "--fresh", "--authoring-max-calls", "4"]);
    words.extend(["--authoring-strategy", "sketch", "--no-knowledge"]);
    words.extend(model);
    assert_eq!(
        again(&words, "--answer", "model=\"c/d\""),
        "nika compile 'draft it' --output x.nika --answer k=1 --authoring-model \
         deepseek/deepseek-v4-pro --authoring-strategy sketch --authoring-max-calls 4 --answer \
         'model=\"c/d\"' --no-knowledge"
    );
    let taught = again(&["--", "- list the files"], model[0], model[1]);
    assert_eq!(
        taught,
        "nika compile --authoring-model deepseek/deepseek-v4-pro -- '- list the files'"
    );
}

/// The last line of an authoring: what its provider reported, priced only where the catalogue's
/// price is the one paid.
#[test]
fn an_authoring_says_what_it_used() {
    let mut out = compile(&CompileRequest::create("hello")).expect("compiles");
    assert_eq!(used(&out), None, "no model was called");
    let model = "deepseek/deepseek-v4-pro";
    let said = |out: &mut CompileOutcome, calls, tokens: Option<(u64, u64)>, backend: Value| {
        let mut receipt = AuthoringReceipt::new(model);
        receipt.calls = calls;
        receipt.input_tokens = tokens.map(|t| t.0);
        receipt.output_tokens = tokens.map(|t| t.1);
        receipt.backend = Some(backend);
        out.provenance.authoring = Some(receipt);
        used(out)
    };
    let vendor = json!({"kind": "direct_api", "base_url_overridden": false});
    let price = nika_catalog::find_pricing_for(model).expect("priced");
    let paid = 0.041_230 * price.input_per_million + 0.008_112 * price.output_per_million;
    let tokens = Some((41_230, 8_112));
    let line = |calls: &str, rest: &str| Some(format!("authoring · {model} · {calls} · {rest}\n"));
    assert_eq!(
        said(&mut out, 3, tokens, vendor.clone()),
        line(
            "3 calls",
            &format!(
                "41,230 input + 8,112 output tokens · about ${} at list price",
                usd(paid)
            )
        )
    );
    assert_eq!(
        said(&mut out, 1, None, vendor.clone()),
        line("1 call", "tokens not reported · unpriced")
    );
    assert_eq!(said(&mut out, 0, None, vendor), None);
    // A call the limit refused here is in the receipt's count and never left.
    let limited = |sent: u64| json!({"kind": "acp_harness", "authority": {"invocations": {"allowed": 3, "sent": sent}}});
    let left = said(&mut out, 4, None, limited(3));
    assert_eq!(left, line("3 calls", "tokens not reported · unpriced"));
    assert_eq!(said(&mut out, 1, None, limited(0)), None);
    let unpriced = "41,230 input + 8,112 output tokens · unpriced";
    for backend in [
        json!({"kind": "direct_api", "base_url_overridden": true}),
        json!({"kind": "acp_harness"}),
    ] {
        assert_eq!(
            said(&mut out, 2, tokens, backend),
            line("2 calls", unpriced)
        );
    }
    let partial = json!({"kind": "direct_api", "base_url_overridden": false,
        "usage_complete": false});
    assert_eq!(
        said(&mut out, 2, Some((999, 1_000_000)), partial),
        line(
            "2 calls",
            "at least 999 input + 1,000,000 output tokens · unpriced"
        )
    );
}

/// The last refusal of a failed conversation, each message whole and the rest counted; an
/// accepted conversation has none to show.
#[test]
fn the_last_refusal_is_shown_whole() {
    let mut out = compile(&CompileRequest::create("harmonise the tone")).expect("compiles");
    let long = "a word no line cuts ".repeat(12);
    let messages: Vec<Value> = (0..7)
        .map(|n| json!({"message": format!("{n} {long}")}))
        .collect();
    out.provenance.decision = Some(json!({"native": {"accepted": false, "rounds": [
        {"round": 0, "diagnostics": [{"message": "an earlier refusal"}]},
        {"round": 1, "diagnostics": messages},
    ]}}));
    let text = match Talk::of(&out) {
        Talk::Refused(text) => text,
        Talk::Settled | Talk::Other => String::new(),
    };
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 6, "{text}");
    assert_eq!(lines[0], format!("refused · round 1 · 0 {long}"));
    assert_eq!(lines[5], "refused · round 1 · 2 more in --json");
    if let Some(decision) = &mut out.provenance.decision {
        decision["native"]["accepted"] = json!(true);
    }
    assert!(matches!(Talk::of(&out), Talk::Settled));
}
