// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! The probe deadline: a probe that does not answer inside it is unanswered, NIKA-1804 and
//! transient (a loaded machine), never the absent adapter a retry cannot heal; a program that
//! cannot be found or started stays NIKA-1803 and final. Each slow probe is a real program that
//! sleeps; the clock is paused, so the 30 s deadline passes at once and is read exactly.
use super::*;
use nika_error::traits::NikaErrorCode as _;

/// What every unanswered probe says to do about its wait (#2507).
const REMEDY: &str = "`NIKA_HARNESS_PROBE_SECS` sets this wait, up to 600 seconds";

/// The probe of the bundled codex that never answers.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Hangs {
    /// `codex --version`, the profile's first probe.
    Version,
    /// `codex mcp list`, the listing after it; `--version` names a measured minor at once.
    Listing,
}

/// The measured npm layout (`<package>/dist/index.js` beside its bundled
/// `<package>/node_modules/@openai/codex/bin/codex.js`) around a codex whose probe `hangs`
/// never answers, with the bundled program's `mode`. Its entry point, and the file its
/// `mcp list` creates as it starts (so a test knows the version probe is behind it).
fn sleeping_codex(dir: &std::path::Path, mode: u32, hangs: Hangs) -> (String, std::path::PathBuf) {
    let entry = dir.join("codex-acp/dist/index.js");
    std::fs::create_dir_all(entry.parent().expect("dist")).expect("dist");
    std::fs::write(&entry, "// the adapter's entry point").expect("entry");
    let codex = dir.join("codex-acp/node_modules/@openai/codex/bin/codex.js");
    std::fs::create_dir_all(codex.parent().expect("bin")).expect("bin");
    let started = dir.join("listing-started");
    let version = match hangs {
        Hangs::Version => "exec sleep 600",
        Hangs::Listing => "echo \"codex-cli 0.156.1\"",
    };
    let script = format!(
        "#!/bin/sh\ncase \" $* \" in\n  *\" mcp list \"*) : > '{}'; exec sleep 600 ;;\n  \
         \" --version \") {version} ;;\nesac\nexit 0\n",
        started.display()
    );
    crate::fake_program::write(&codex, &script, mode);
    (entry.to_string_lossy().into_owned(), started)
}

/// The deadline's own class, code and words, and that it passed exactly at the deadline.
fn unanswered(error: &HarnessError, started: tokio::time::Instant) -> String {
    let waited = started.elapsed();
    assert!(
        waited >= crate::probe::deadline()
            && waited < crate::probe::deadline() + std::time::Duration::from_secs(1),
        "cut at the 30 s probe deadline: {waited:?}"
    );
    assert!(error.is_transient(), "a plain retry: replays it: {error:?}");
    assert_eq!(error.nika_code().to_string(), "NIKA-1804");
    let HarnessError::Session { reason } = error else {
        panic!("an unanswered probe, got {error:?}")
    };
    reason.clone()
}

/// The absent or unstartable program's class: final, NIKA-1803.
fn unavailable(error: &HarnessError) -> String {
    assert!(!error.is_transient(), "no retry heals it: {error:?}");
    assert_eq!(error.nika_code().to_string(), "NIKA-1803");
    let HarnessError::Unavailable { reason } = error else {
        panic!("an unavailable adapter, got {error:?}")
    };
    reason.clone()
}

/// The Codex profile listing that misses the deadline on a loaded machine is unanswered:
/// `codex --version` answers, `codex mcp list` never does, and the deadline cuts the listing.
#[tokio::test(start_paused = true)]
async fn a_codex_profile_listing_past_the_deadline_is_unanswered_and_transient() {
    let dir = tempfile::tempdir().expect("dir");
    let (entry, listing) = sleeping_codex(dir.path(), 0o755, Hangs::Listing);
    let harness = SpawnedHarness::new(HarnessAdapter::new("codex", entry).expect("id"));
    let started = tokio::time::Instant::now();
    let profile = harness.codex_profile_env(None);
    tokio::pin!(profile);
    // The version probe is a real process that answers on the wall clock, and a paused clock
    // jumps to the next deadline whenever the runtime has nothing to run: left alone, it could
    // cut `--version` before the answer is read. The runtime is kept busy (a task that keeps
    // yielding holds the clock) until the listing has started, so the deadline cuts the probe
    // that never answers, and only that one.
    while !listing.exists() {
        tokio::select! {
            biased;
            settled = &mut profile => panic!("settled before its listing started: {settled:?}"),
            () = tokio::task::yield_now() => {}
        }
    }
    let error = profile.await.expect_err("the listing never answers");
    let reason = unanswered(&error, started);
    assert!(
        reason.starts_with("adapter `codex`: codex mcp list `"),
        "{reason}"
    );
    assert!(
        reason.ends_with(&format!(
            "codex.js -c features.plugins=false mcp list --json` did not answer in 30s; {REMEDY}"
        )),
        "{reason}"
    );
}

/// The bundled codex's version, the profile's first probe (its minor decides the profile's
/// form), that never answers is unanswered too, in its own words.
#[tokio::test(start_paused = true)]
async fn a_codex_version_probe_past_the_deadline_is_unanswered_and_transient() {
    let dir = tempfile::tempdir().expect("dir");
    let (entry, listing) = sleeping_codex(dir.path(), 0o755, Hangs::Version);
    let harness = SpawnedHarness::new(HarnessAdapter::new("codex", entry).expect("id"));
    let started = tokio::time::Instant::now();
    let error = (harness.codex_profile_env(None))
        .await
        .expect_err("the version never answers");
    let reason = unanswered(&error, started);
    assert!(
        reason.starts_with("adapter `codex`: codex --version `"),
        "{reason}"
    );
    assert!(
        reason.ends_with(&format!(
            "codex.js --version` did not answer in 30s; {REMEDY}"
        )),
        "{reason}"
    );
    assert!(
        !listing.exists(),
        "no listing runs after an unanswered version"
    );
}

/// A version probe and the standalone `initialize` handshake that never answer are unanswered
/// too, in their own words.
#[tokio::test(start_paused = true)]
async fn a_version_probe_and_a_handshake_past_the_deadline_are_unanswered() {
    let silent = || vec!["-c".to_owned(), "exec sleep 600".to_owned()];
    let pin = crate::probe::VersionPin::new((0, 16), 1);
    let version = HarnessAdapter::new("slow", "/bin/sh")
        .expect("id")
        .with_version_args(silent())
        .with_version_pin(pin.clone());
    let started = tokio::time::Instant::now();
    let error = (SpawnedHarness::new(version).probe_version())
        .await
        .expect_err("--version never answers");
    assert_eq!(
        unanswered(&error, started),
        format!(
            "adapter `slow`: version probe `/bin/sh -c exec sleep 600` did not answer in 30s; \
             {REMEDY}"
        )
    );
    let handshake = HarnessAdapter::new("slow", "/bin/sh")
        .expect("id")
        .with_args(silent())
        .with_handshake_probe()
        .with_version_pin(pin);
    let started = tokio::time::Instant::now();
    let error = (SpawnedHarness::new(handshake).probe_version())
        .await
        .expect_err("initialize never answers");
    assert_eq!(
        unanswered(&error, started),
        format!("adapter `slow`: the initialize handshake did not answer in 30s; {REMEDY}")
    );
}

/// What cannot be found or started stays unavailable and final: an adapter that is not there,
/// a bundled codex that cannot be executed, a version probe whose program is absent.
#[tokio::test]
async fn a_program_that_cannot_be_found_or_started_stays_unavailable() {
    let absent = HarnessAdapter::new("codex", "/nonexistent/nika-codex-acp-2026").expect("id");
    let error = (SpawnedHarness::new(absent).codex_profile_env(None))
        .await
        .expect_err("no adapter");
    assert_eq!(
        unavailable(&error),
        "`/nonexistent/nika-codex-acp-2026` is not on the adapter PATH"
    );
    let dir = tempfile::tempdir().expect("dir");
    let (entry, _) = sleeping_codex(dir.path(), 0o644, Hangs::Listing);
    let error = (SpawnedHarness::new(HarnessAdapter::new("codex", entry).expect("id")))
        .codex_profile_env(None)
        .await
        .expect_err("the bundled codex cannot start");
    let reason = unavailable(&error);
    assert!(
        reason.starts_with("adapter `codex`: cannot start codex --version `"),
        "{reason}"
    );
    let version = HarnessAdapter::new("ghost", "/nonexistent/nika-ghost-2026")
        .expect("id")
        .with_version_pin(crate::probe::VersionPin::new((0, 16), 1));
    let error = (SpawnedHarness::new(version).probe_version())
        .await
        .expect_err("no binary");
    let reason = unavailable(&error);
    assert!(
        reason.starts_with(
            "adapter `ghost`: cannot start version probe `/nonexistent/nika-ghost-2026 --version`"
        ),
        "{reason}"
    );
}

/// NIK-385 · a seat lives as long as its run and proves its adapter once: an unanswered proof
/// is not kept (the next session proves again), the first good proof is kept for every later
/// session, by the seat and its clones. The probe logs each answer it gives.
#[tokio::test(start_paused = true)]
async fn a_good_proof_is_kept_for_the_run_and_an_unanswered_one_is_not() {
    let dir = tempfile::tempdir().expect("dir");
    let (log, ready) = (dir.path().join("answers.log"), dir.path().join("ready"));
    let script = format!(
        "if [ -f '{ready}' ]; then echo answered >> '{log}'; echo 'codex-acp 0.16.2'; \
         else exec sleep 600; fi",
        ready = ready.display(),
        log = log.display()
    );
    let seat = SpawnedHarness::new(
        HarnessAdapter::new("codex", "/bin/sh")
            .expect("id")
            .with_version_args(vec!["-c".to_owned(), script])
            .with_version_pin(crate::probe::VersionPin::new((0, 16), 1)),
    );
    let answers = || std::fs::read_to_string(&log).map_or(0, |text| text.lines().count());
    let started = tokio::time::Instant::now();
    let error = seat
        .prove()
        .await
        .map(|_| ())
        .expect_err("the first probe never answers");
    unanswered(&error, started);
    // The machine answers now, in real time.
    tokio::time::resume();
    std::fs::write(&ready, "").expect("ready");
    let (start, env) = seat
        .prove()
        .await
        .expect("the unanswered proof was not kept");
    // A row proven before the spawn lends no judgment of `initialize`; the session is still
    // told which row it runs.
    let start = start.expect("every spawned session is told its row");
    assert!(!start.judges() && start.adapter() == seat.adapter.id && env.is_empty());
    assert_eq!(answers(), 1);
    let clone = seat.clone();
    for kept in [&seat, &clone, &seat] {
        kept.prove().await.expect("kept");
    }
    assert_eq!(
        answers(),
        1,
        "one good proof serves every later session of the run"
    );
}

/// NIK-385 review · sessions that start together on one seat run one proof: the others wait
/// for it and reuse it, where each one probed the adapter on its own. The probe logs each
/// answer it gives, and takes a second to give it.
#[tokio::test]
async fn sessions_that_start_together_run_one_proof() {
    let dir = tempfile::tempdir().expect("dir");
    let log = dir.path().join("answers.log");
    let script = format!(
        "echo answered >> '{log}'; sleep 1; echo 'codex-acp 0.16.2'",
        log = log.display()
    );
    let seat = SpawnedHarness::new(
        HarnessAdapter::new("codex", "/bin/sh")
            .expect("id")
            .with_version_args(vec!["-c".to_owned(), script])
            .with_version_pin(crate::probe::VersionPin::new((0, 16), 1)),
    );
    let clone = seat.clone();
    let (first, second, third) = tokio::join!(seat.prove(), clone.prove(), seat.prove());
    for proof in [first, second, third] {
        proof.expect("proven");
    }
    let answers = std::fs::read_to_string(&log).map_or(0, |text| text.lines().count());
    assert_eq!(
        answers, 1,
        "one proof serves the sessions that waited for it"
    );
}

/// NIK-385 review · a call that waited for another session's proof, which failed and kept
/// nothing, and whose deadline passed meanwhile, runs no proof of its own: it spawns nothing,
/// probe included, and says its deadline passed. The probe logs each answer it gives, takes a
/// second to give it, and answers a version outside the pin.
#[tokio::test]
async fn a_call_spent_while_it_waited_for_a_proof_probes_nothing() {
    let dir = tempfile::tempdir().expect("dir");
    let log = dir.path().join("answers.log");
    let script = format!(
        "echo answered >> '{log}'; sleep 1; echo 'codex-acp 9.9.9'",
        log = log.display()
    );
    let seat = SpawnedHarness::new(
        HarnessAdapter::new("codex", "/bin/sh")
            .expect("id")
            .with_version_args(vec!["-c".to_owned(), script])
            .with_version_pin(crate::probe::VersionPin::new((0, 16), 1)),
    );
    let clone = seat.clone();
    let call = (
        Deadline::start(std::time::Duration::from_millis(200)),
        crate::authoring::acp::Progress::default(),
    );
    let (first, waited) = tokio::join!(seat.prove(), clone.prove_against(None, Some(&call)));
    let refused = first
        .map(|_| ())
        .expect_err("the version is outside the pin");
    assert!(
        refused
            .to_string()
            .contains("version 9.9 is outside the pin"),
        "the first proof refuses the version it read: {refused}"
    );
    let passed = waited
        .map(|_| ())
        .expect_err("the waiting call's deadline passed");
    assert!(
        matches!(&passed, HarnessError::Session { reason } if reason.contains("deadline passed")),
        "{passed:?}"
    );
    let answers = std::fs::read_to_string(&log).map_or(0, |text| text.lines().count());
    assert_eq!(answers, 1, "the spent call ran no probe of its own");
}
