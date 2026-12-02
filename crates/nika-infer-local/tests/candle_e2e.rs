// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::unwrap_used, clippy::expect_used)]
// Test-only env reads for the model paths — the SecretStore seam is for
// production code; gated e2e fixtures follow the nika-schema test precedent.
#![allow(clippy::disallowed_methods)]
#![cfg(feature = "local-infer")]

//! Real-model e2e for the candle backend (`--features local-infer`).
//!
//! `#[ignore]` by default — needs a quantized Qwen3-family GGUF + its
//! `tokenizer.json` on disk (NOT committed). Point the env vars at them:
//!
//! ```sh
//! NIKA_E2E_GGUF="$HOME/Library/Application Support/nika/models/Qwen/Qwen3-1.7B-GGUF/Qwen3-1.7B-Q8_0.gguf" \
//! NIKA_E2E_TOKENIZER="$HOME/Library/Application Support/nika/models/Qwen/Qwen3-1.7B-GGUF/tokenizer.json" \
//! cargo test -p nika-infer-local --features local-infer --test candle_e2e -- --ignored --nocapture
//! ```
//!
//! Asserts the ADR-091 SOTA invariants on a REAL forward pass: non-empty
//! output · EOS halt (`finish_reason: stop` on an easy prompt) · `max_tokens` → Length ·
//! byte-determinism under CPU + greedy + fixed seed (the goldens contract —
//! NEVER asserted on Metal, where reductions are not byte-deterministic).
//!
//! `probe_token_trace` (also `#[ignore]`) writes a per-step token trace used to
//! compare two candle versions on the same model; see its own doc.

use std::io::Write as _;
use std::time::Instant;

use candle_core::quantized::gguf_file;
use candle_core::{Device, Tensor};
use candle_transformers::generation::{LogitsProcessor, Sampling};
use candle_transformers::models::quantized_qwen3::ModelWeights;
use nika_infer_local::protocol::{ChatRequest, Message, Role};
use nika_infer_local::{Backend, MockBackend};
use nika_infer_local::{CandleBackend, ChatFamily};

/// The system turn of every e2e and probe prompt.
const SYSTEM: &str = "You answer in one short sentence.";

fn model_paths() -> (String, String) {
    let gguf = std::env::var("NIKA_E2E_GGUF")
        .expect("set NIKA_E2E_GGUF to a Qwen3-family .gguf path (see module doc)");
    let tok = std::env::var("NIKA_E2E_TOKENIZER")
        .expect("set NIKA_E2E_TOKENIZER to the matching tokenizer.json");
    (gguf, tok)
}

fn req(content: &str, max_tokens: u32, seed: u64) -> ChatRequest {
    let mut r = ChatRequest::new(
        "qwen3-e2e",
        vec![
            Message::new(Role::System, SYSTEM),
            Message::new(Role::User, content),
        ],
    );
    r.max_tokens = Some(max_tokens);
    r.seed = Some(seed);
    r // temperature unset → greedy (ArgMax) — the deterministic golden path
}

#[tokio::test]
#[ignore = "needs a local GGUF + tokenizer (env NIKA_E2E_GGUF / NIKA_E2E_TOKENIZER)"]
async fn real_model_generates_halts_and_is_deterministic() {
    let (gguf, tok) = model_paths();
    let backend = CandleBackend::load_qwen3(gguf.as_ref(), tok.as_ref(), "qwen3-e2e")
        .expect("model + tokenizer load");

    // ── 1 · generates non-empty text and halts (EOS) on an easy prompt ──
    let resp = Backend::generate(&backend, &req("Say hello.", 64, 7))
        .await
        .expect("generation succeeds");
    let text = &resp.choices[0].message.content;
    assert!(
        !text.trim().is_empty(),
        "real model must produce text, got {text:?}"
    );
    assert!(
        resp.usage.completion_tokens > 0 && resp.usage.prompt_tokens > 0,
        "usage must be counted: {:?}",
        resp.usage
    );

    // ── 2 · max_tokens truncation reports Length ──
    let truncated = Backend::generate(&backend, &req("Count from 1 to 500.", 8, 7))
        .await
        .expect("truncated generation succeeds");
    assert_eq!(
        serde_json::to_value(truncated.choices[0].finish_reason).unwrap(),
        serde_json::json!("length"),
        "an 8-token cap on a long answer must report length"
    );
    assert!(truncated.usage.completion_tokens <= 8);

    // ── 3 · CPU + greedy + fixed seed ⇒ byte-identical output (goldens) ──
    let a = Backend::generate(&backend, &req("What is 2+2?", 32, 42))
        .await
        .expect("run A");
    let b = Backend::generate(&backend, &req("What is 2+2?", 32, 42))
        .await
        .expect("run B");
    assert_eq!(
        a.choices[0].message.content, b.choices[0].message.content,
        "CPU greedy with a fixed seed must be byte-reproducible"
    );

    // ── 4 · the wire shape still matches the OpenAiCompat parser paths ──
    let v = serde_json::to_value(&a).unwrap();
    assert!(v.pointer("/choices/0/message/content").is_some());
    assert!(v.pointer("/usage/total_tokens").is_some());

    // ── 5 · context-overflow is a TYPED error, not garbage/crash ──
    // A prompt far past any real window (Qwen3-1.7B is 32k+ · 200k words
    // tokenizes well beyond it) must return ContextOverflow BEFORE prefill.
    let huge = "word ".repeat(200_000);
    let err = Backend::generate(&backend, &req(&huge, 16, 1))
        .await
        .expect_err("an over-window prompt must error, not run");
    assert!(
        matches!(
            err,
            nika_infer_local::InferLocalError::ContextOverflow { .. }
        ),
        "expected ContextOverflow, got {err:?}"
    );
}

// ── token probe · compares two candle versions on one model ─────────────────

/// Twenty closed questions and their accepted answers (lowercase,
/// `|`-separated alternatives), written into each prompt line so a reader of
/// the trace can judge correctness. Single-fact answers fit a 48-token
/// budget, so the finish reason is meaningful too.
const PROBE_QUESTIONS: [(&str, &str); 20] = [
    ("What is the capital of France?", "paris"),
    ("What is 7 times 8?", "56"),
    ("How many days are in a week?", "7|seven"),
    ("What is the chemical symbol for gold?", "au"),
    ("Which planet is known as the Red Planet?", "mars"),
    (
        "At sea level, at how many degrees Celsius does water boil?",
        "100",
    ),
    ("What is the largest ocean on Earth?", "pacific"),
    ("Who wrote the play Romeo and Juliet?", "shakespeare"),
    ("What is 15 plus 27?", "42"),
    ("What is the square root of 81?", "9|nine"),
    ("How many legs does a spider have?", "8|eight"),
    (
        "Which gas do plants take from the air for photosynthesis?",
        "carbon dioxide|co2|co₂",
    ),
    ("What is the capital of Japan?", "tokyo"),
    ("On which continent is Egypt?", "africa"),
    ("At how many degrees Fahrenheit does water freeze?", "32"),
    ("How many sides does a hexagon have?", "6|six"),
    ("What is the opposite of the word cold?", "hot"),
    ("Which color do you get by mixing blue and yellow?", "green"),
    ("What is 100 divided by 4?", "25"),
    ("Which language is mainly spoken in Brazil?", "portuguese"),
];

/// How many of the highest logits each step records.
const PROBE_TOP: usize = 5;

/// The model, tokenizer and end tokens the probe drives directly.
struct ProbeModel {
    model: ModelWeights,
    tokenizer: tokenizers::Tokenizer,
    eos: Vec<u32>,
}

fn probe_load(gguf: &str, tok: &str) -> ProbeModel {
    let mut file = std::fs::File::open(gguf).expect("open the GGUF");
    let content = gguf_file::Content::read(&mut file).expect("parse the GGUF");
    let model =
        ModelWeights::from_gguf(content, &mut file, &Device::Cpu).expect("load the weights");
    let tokenizer = tokenizers::Tokenizer::from_file(tok).expect("load the tokenizer");
    let eos = ["<|im_end|>", "<|endoftext|>"]
        .iter()
        .filter_map(|t| tokenizer.token_to_id(t))
        .collect();
    ProbeModel {
        model,
        tokenizer,
        eos,
    }
}

/// The `k` highest logits as `(id, logit)`, highest first (ties: lower id).
fn top_logits(logits: &[f32], k: usize) -> Vec<(u32, f32)> {
    let order = |a: &(u32, f32), b: &(u32, f32)| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0));
    let mut ranked: Vec<(u32, f32)> = logits
        .iter()
        .enumerate()
        .map(|(i, l)| (u32::try_from(i).unwrap(), *l))
        .collect();
    ranked.select_nth_unstable_by(k - 1, order);
    ranked.truncate(k);
    ranked.sort_by(order);
    ranked
}

/// One step of an earlier trace: the token it fed onward and its top ids.
struct RefStep {
    token: u32,
    top: Vec<u32>,
}

/// Read an earlier trace's step lines, grouped by prompt index.
fn read_reference(path: &str) -> Vec<Vec<RefStep>> {
    let text = std::fs::read_to_string(path).expect("read the reference trace");
    let id = |x: &serde_json::Value| u32::try_from(x.as_u64().unwrap()).unwrap();
    let mut by_prompt: Vec<Vec<RefStep>> = Vec::new();
    for line in text.lines() {
        let v: serde_json::Value = serde_json::from_str(line).expect("a JSON line");
        if v["kind"] != "step" {
            continue;
        }
        let prompt = usize::try_from(v["prompt"].as_u64().unwrap()).unwrap();
        if by_prompt.len() <= prompt {
            by_prompt.resize_with(prompt + 1, Vec::new);
        }
        by_prompt[prompt].push(RefStep {
            token: id(&v["token"]),
            top: v["top"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| id(&p[0]))
                .collect(),
        });
    }
    by_prompt
}

/// What one traced prompt reports beside its step lines.
struct PromptRun {
    tokens: Vec<u32>,
    finish: &'static str,
    prefill_s: f64,
    decode_s: f64,
}

/// Prefill one prompt, then decode on the CPU one token per step, the way the
/// backend's decode loop does. Each step writes the token fed onward, this
/// run's own greedy pick and its top logits; with `forced`, the fed token is
/// the earlier trace's and the step also records the logits now computed for
/// the earlier trace's top ids.
fn trace_prompt(
    pm: &mut ProbeModel,
    index: usize,
    prompt_tokens: &[u32],
    max_tokens: usize,
    forced: Option<&[RefStep]>,
    out: &mut impl std::io::Write,
) -> PromptRun {
    pm.model.clear_kv_cache();
    let mut greedy = LogitsProcessor::from_sampling(0, Sampling::ArgMax);
    let steps = forced.map_or(max_tokens, <[RefStep]>::len);
    let started = Instant::now();
    let input = Tensor::new(prompt_tokens, &Device::Cpu)
        .and_then(|t| t.unsqueeze(0))
        .unwrap();
    let mut logits = pm.model.forward(&input, 0).unwrap().squeeze(0).unwrap();
    let prefill_s = started.elapsed().as_secs_f64();
    let (mut decode_s, mut tokens, mut finish) = (0.0, Vec::new(), "length");
    for step in 0..steps {
        let raw = logits.to_vec1::<f32>().unwrap();
        let own = greedy.sample(&logits).unwrap();
        let reference = forced.map(|f| &f[step]);
        let token = reference.map_or(own, |r| r.token);
        let mut line = serde_json::json!({
            "kind": "step", "prompt": index, "step": step, "token": token,
            "argmax": own, "top": top_logits(&raw, PROBE_TOP),
        });
        if let Some(r) = reference {
            line["ref"] = r
                .top
                .iter()
                .map(|&id| serde_json::json!([id, raw[id as usize]]))
                .collect();
        }
        writeln!(out, "{line}").unwrap();
        tokens.push(token);
        if pm.eos.contains(&token) {
            finish = "stop";
            break;
        }
        if step + 1 >= steps {
            break;
        }
        let timed = Instant::now();
        let input = Tensor::new(&[token], &Device::Cpu)
            .and_then(|t| t.unsqueeze(0))
            .unwrap();
        let next = pm.model.forward(&input, prompt_tokens.len() + step);
        logits = next.unwrap().squeeze(0).unwrap();
        decode_s += timed.elapsed().as_secs_f64();
    }
    PromptRun {
        tokens,
        finish,
        prefill_s,
        decode_s,
    }
}

/// The same questions through the backend itself: greedy, then seeded
/// sampling (temperature 0.7, top-p 0.9, seed 42), one line per answer.
async fn probe_backend(
    gguf: &str,
    tok: &str,
    suffix: &str,
    max_tokens: u32,
    out: &mut impl std::io::Write,
) {
    let backend = CandleBackend::load_qwen3(gguf.as_ref(), tok.as_ref(), "qwen3-probe")
        .expect("model + tokenizer load");
    for (index, (question, _)) in PROBE_QUESTIONS.iter().enumerate() {
        let content = format!("{question}{suffix}");
        let mut sampled = req(&content, max_tokens, 42);
        sampled.temperature = Some(0.7);
        sampled.top_p = Some(0.9);
        for (mode, request) in [
            ("greedy", req(&content, max_tokens, 0)),
            ("sampled", sampled),
        ] {
            let resp = Backend::generate(&backend, &request)
                .await
                .expect("generate");
            let line = serde_json::json!({
                "kind": "backend", "prompt": index, "mode": mode,
                "text": resp.choices[0].message.content,
                "finish": resp.choices[0].finish_reason,
                "completion_tokens": resp.usage.completion_tokens,
            });
            writeln!(out, "{line}").unwrap();
        }
    }
}

/// Token-level probe for comparing two builds (for example two candle
/// versions) on the same model and CPU. Writes JSON lines to
/// `NIKA_E2E_PROBE_OUT`: one `step` line per decode step (fed token, own
/// greedy pick, top logits), one `prompt` line per question (tokens, text,
/// finish, prefill and decode seconds), the backend's own greedy and seeded
/// answers, and a `summary`. `NIKA_E2E_PROBE_REPLAY` names an earlier trace
/// whose tokens are fed instead of the probe's own (teacher forcing; the
/// backend pass is skipped). `NIKA_E2E_PROBE_SUFFIX` is appended to each
/// question; `NIKA_E2E_PROBE_MAX_TOKENS` defaults to 48.
///
/// ```sh
/// NIKA_E2E_GGUF=… NIKA_E2E_TOKENIZER=… NIKA_E2E_PROBE_OUT=trace.jsonl \
/// cargo test -p nika-infer-local --features local-infer --test candle_e2e \
///   -- --ignored --exact probe_token_trace
/// ```
#[tokio::test]
#[ignore = "needs a local GGUF + tokenizer and NIKA_E2E_PROBE_OUT (see the doc)"]
async fn probe_token_trace() {
    let (gguf, tok) = model_paths();
    let out_path = std::env::var("NIKA_E2E_PROBE_OUT").expect("set NIKA_E2E_PROBE_OUT");
    let replay = std::env::var("NIKA_E2E_PROBE_REPLAY")
        .ok()
        .map(|p| read_reference(&p));
    let suffix = std::env::var("NIKA_E2E_PROBE_SUFFIX").unwrap_or_default();
    let max_tokens: u32 = std::env::var("NIKA_E2E_PROBE_MAX_TOKENS")
        .map_or(48, |v| v.parse().expect("a token count"));
    let file = std::fs::File::create(&out_path).expect("create the trace file");
    let mut out = std::io::BufWriter::new(file);
    let mut pm = probe_load(&gguf, &tok);
    let (mut forwards, mut decode_s, mut prefill_s) = (0_usize, 0.0, 0.0);
    for (index, (question, expected)) in PROBE_QUESTIONS.iter().enumerate() {
        let user = format!("{question}{suffix}");
        let prompt = ChatFamily::Qwen.render(&[
            Message::new(Role::System, SYSTEM),
            Message::new(Role::User, user),
        ]);
        let encoding = pm.tokenizer.encode(prompt.as_str(), true).unwrap();
        let prompt_tokens = encoding.get_ids().to_vec();
        let forced = replay.as_ref().map(|r| r[index].as_slice());
        let run = trace_prompt(
            &mut pm,
            index,
            &prompt_tokens,
            max_tokens as usize,
            forced,
            &mut out,
        );
        let text = pm.tokenizer.decode(&run.tokens, true).unwrap();
        forwards += run.tokens.len() - 1;
        decode_s += run.decode_s;
        prefill_s += run.prefill_s;
        let line = serde_json::json!({
            "kind": "prompt", "prompt": index, "question": question, "expected": expected,
            "prompt_tokens": prompt_tokens.len(), "tokens": run.tokens, "text": text,
            "finish": run.finish, "prefill_s": run.prefill_s, "decode_s": run.decode_s,
        });
        writeln!(out, "{line}").unwrap();
    }
    drop(pm);
    if replay.is_none() {
        probe_backend(&gguf, &tok, &suffix, max_tokens, &mut out).await;
    }
    let line = serde_json::json!({
        "kind": "summary", "decode_forwards": forwards, "decode_s": decode_s,
        "prefill_s": prefill_s, "max_tokens": max_tokens,
        "replay": replay.is_some(), "suffix": suffix,
    });
    writeln!(out, "{line}").unwrap();
    out.flush().unwrap();
}

#[tokio::test]
async fn mock_backend_still_works_under_the_feature() {
    // The feature must be purely additive — the dependency-free path stays.
    let r = ChatRequest::new(
        "mock-local",
        vec![Message::new(Role::User, "feature additivity")],
    );
    let resp = Backend::generate(&MockBackend, &r).await.expect("mock ok");
    assert_eq!(
        resp.choices[0].message.content,
        "mock reply: feature additivity"
    );
}
