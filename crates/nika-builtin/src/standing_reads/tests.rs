// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The inventory checks, the state machine and the halt latch, on values.

use super::*;

const ROOT: &str = "/project";

fn reads(mode: Mode) -> StandingReads {
    let files = BTreeMap::from([
        ("data/notes.txt".to_owned(), Entry::of(b"alpha\n")),
        ("data/deep/more.txt".to_owned(), Entry::of(b"beta\n")),
        ("out/state.json".to_owned(), Entry::of(b"{}")),
    ]);
    StandingReads::new(
        PathBuf::from(ROOT),
        &["./data/**".to_owned(), "out/**".to_owned()],
        files,
        ["out/state.json".to_owned()],
        mode,
    )
    .expect("the reach compiles")
}

fn refused(result: Result<(), FsError>) -> String {
    let error = result.expect_err("refused");
    let failure = world_changed_refusal(&error).expect("a world-changed refusal");
    assert_eq!(failure.code, WORLD_CHANGED_CODE);
    failure.message
}

#[test]
fn a_read_that_matches_the_inventory_passes_in_every_spelling() {
    let r = reads(Mode::Enforce);
    assert!(
        r.check_read(Path::new("data/notes.txt"), b"alpha\n")
            .is_ok()
    );
    assert!(
        r.check_read(Path::new("./data/notes.txt"), b"alpha\n")
            .is_ok()
    );
    assert!(
        r.check_read(Path::new("/project/data/notes.txt"), b"alpha\n")
            .is_ok()
    );
    assert!(
        r.check_read(Path::new("data/deep/../notes.txt"), b"alpha\n")
            .is_ok()
    );
    assert!(!r.is_broken());
}

#[test]
fn before_a_gate_a_mismatch_drops_the_record_and_the_gate_asks() {
    let r = reads(Mode::Enforce);
    assert!(
        r.check_read(Path::new("data/notes.txt"), b"changed\n")
            .is_ok()
    );
    assert!(r.is_broken());
    assert!(!r.try_pass(), "a dropped record lets no gate through");
    assert!(r.halted().is_none());
}

#[test]
fn after_a_gate_a_mismatch_refuses_and_latches_the_run() {
    let r = reads(Mode::Enforce);
    assert!(r.try_pass());
    let message = refused(r.check_read(Path::new("data/notes.txt"), b"changed\n"));
    assert!(message.starts_with("approval.world_changed · `data/notes.txt`: its bytes differ"));
    assert_eq!(
        r.halted(),
        Some("`data/notes.txt`: its bytes differ from the record's")
    );
    let latched = r.halt_refusal().expect("every later call refuses");
    assert_eq!(latched.code, WORLD_CHANGED_CODE);
    assert!(r.try_pass(), "a second gate finds the record passed");
}

#[test]
fn every_kind_of_difference_is_a_mismatch_with_its_reason() {
    type Check = Box<dyn Fn(&StandingReads) -> Result<(), FsError>>;
    let cases: [(&str, Check, &str); 7] = [
        (
            "a file the record does not hold",
            Box::new(|r| r.check_read(Path::new("data/new.txt"), b"x")),
            "the record holds no such file",
        ),
        (
            "another spelling of a held name",
            Box::new(|r| r.check_read(Path::new("Data/Notes.txt"), b"alpha\n")),
            "the record holds no such file",
        ),
        (
            "an alias outside the reach (a symlinked folder)",
            Box::new(|r| r.check_read(Path::new("docs/notes.txt"), b"alpha\n")),
            "the record holds no such file",
        ),
        (
            "a file outside the root",
            Box::new(|r| r.check_read(Path::new("/etc/hosts"), b"x")),
            "the record holds no such file",
        ),
        (
            "a new file found by exists",
            Box::new(|r| r.check_exists(Path::new("data/new.txt"), true)),
            "the record holds no such file",
        ),
        (
            "a held file gone",
            Box::new(|r| r.check_exists(Path::new("data/notes.txt"), false)),
            "a file the record holds is gone",
        ),
        (
            "an over-limit read of another size",
            Box::new(|r| r.check_over(Path::new("data/notes.txt"), 99)),
            "its size differs from the record's",
        ),
    ];
    for (name, check, reason) in cases {
        let r = reads(Mode::Enforce);
        assert!(r.try_pass());
        let message = refused(check(&r));
        assert!(message.ends_with(reason), "{name}: {message}");
        assert!(
            r.halted().is_some_and(|why| why.ends_with(reason)),
            "{name}"
        );
    }
}

#[test]
fn a_latched_run_refuses_even_a_read_that_agrees() {
    let r = reads(Mode::Enforce);
    assert!(r.try_pass());
    assert!(
        r.check_read(Path::new("data/notes.txt"), b"changed")
            .is_err()
    );
    let again = r.refuse_if_halted();
    assert!(again.is_err());
    assert!(world_changed_refusal(&again.unwrap_err()).is_some());
}

#[test]
fn a_folder_holding_only_state_exists_and_a_hidden_folder_is_never_walked() {
    let files = BTreeMap::from([
        ("data/notes.txt".to_owned(), Entry::of(b"alpha\n")),
        ("data/.cache/blob.txt".to_owned(), Entry::of(b"cached")),
    ]);
    let r = StandingReads::new(
        PathBuf::from(ROOT),
        &["data/**".to_owned(), "report/**".to_owned()],
        files,
        ["report/out.json".to_owned()],
        Mode::Enforce,
    )
    .expect("the reach compiles");
    assert!(r.try_pass());
    assert!(
        r.check_exists(Path::new("report"), true).is_ok(),
        "a folder holding only the run's own state"
    );
    assert!(
        r.check_glob(
            Path::new("data"),
            "**/*.txt",
            &[PathBuf::from("/project/data/notes.txt")]
        )
        .is_ok(),
        "the walker never enters `.cache`"
    );
    assert!(r.halted().is_none());
}

#[test]
fn what_agrees_is_never_judged_a_mismatch() {
    let r = reads(Mode::Enforce);
    assert!(r.try_pass());
    assert!(
        r.check_exists(Path::new("data"), true).is_ok(),
        "a held directory"
    );
    assert!(r.check_exists(Path::new("data/notes.txt"), true).is_ok());
    assert!(
        r.check_exists(Path::new("data/never.txt"), false).is_ok(),
        "an absent file the record does not hold either"
    );
    assert!(r.check_over(Path::new("data/notes.txt"), 6).is_ok());
    assert!(
        r.check_read(Path::new("out/state.json"), b"rewritten")
            .is_ok(),
        "the run's own state"
    );
    assert!(
        r.check_exists(Path::new("elsewhere/free.txt"), true)
            .is_ok(),
        "a probe outside the read reach (a read is judged wherever it lands)"
    );
    assert!(
        r.check_listing(
            Path::new("data"),
            &[PathBuf::from("data/notes.txt"), PathBuf::from("data/deep")]
        )
        .is_ok()
    );
    assert!(
        r.check_glob(
            Path::new("data"),
            "**/*.txt",
            &[
                PathBuf::from("/project/data/notes.txt"),
                PathBuf::from("/project/data/deep/more.txt")
            ]
        )
        .is_ok()
    );
    assert!(r.halted().is_none());
}

#[test]
fn a_listing_or_a_glob_with_a_new_or_missing_file_is_a_mismatch() {
    let r = reads(Mode::Enforce);
    assert!(r.try_pass());
    assert!(
        r.check_listing(
            Path::new("data"),
            &[
                PathBuf::from("data/notes.txt"),
                PathBuf::from("data/deep"),
                PathBuf::from("data/new.txt")
            ]
        )
        .is_err()
    );
    let r = reads(Mode::Enforce);
    assert!(r.try_pass());
    assert!(
        r.check_glob(
            Path::new("data"),
            "**/*.txt",
            &[PathBuf::from("/project/data/notes.txt")]
        )
        .is_err(),
        "a held file missing from the matches"
    );
}

#[test]
fn witness_mode_records_a_mismatch_and_refuses_nothing() {
    let r = reads(Mode::Witness);
    assert!(r.reads_matched());
    assert!(
        r.check_read(Path::new("data/notes.txt"), b"alpha\n")
            .is_ok()
    );
    assert!(r.reads_matched());
    assert!(r.try_pass());
    assert!(
        r.check_read(Path::new("data/notes.txt"), b"changed")
            .is_ok()
    );
    assert!(!r.reads_matched());
    assert!(r.halted().is_none());
}

#[test]
fn only_a_world_changed_io_error_is_read_back_as_one() {
    let other = FsError::Io {
        reason: "NIKA-SEC-010 · approval.rate_limited · x".to_owned(),
    };
    assert!(world_changed_refusal(&other).is_none());
    let unrelated = FsError::NotFound {
        path: "x".to_owned(),
    };
    assert!(world_changed_refusal(&unrelated).is_none());
}

#[test]
fn a_held_file_that_cannot_be_read_is_a_difference_and_another_is_not() {
    let r = reads(Mode::Enforce);
    assert!(
        r.check_failed(Path::new("data/never.txt")).is_ok(),
        "not held"
    );
    assert!(!r.is_broken());
    assert!(
        r.check_failed(Path::new("data/notes.txt")).is_ok(),
        "before a gate"
    );
    assert!(r.is_broken());
    let r = reads(Mode::Enforce);
    assert!(r.try_pass());
    let message = refused(r.check_failed(Path::new("data/notes.txt")));
    assert!(
        message.ends_with("a file or folder the record holds cannot be read"),
        "{message}"
    );
}
