// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use super::*;

/// What an answer releases, over `covers` and `not_covered`, with `write` done.
fn over(covers: &[(&str, &str)], not_covered: &[&str]) -> Released {
    let covers = (covers.iter())
        .map(|(name, digest)| ((*name).to_owned(), (*digest).to_owned()))
        .collect();
    let names = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
    let tasks = (names(&["mail"]), names(&["write"]));
    released(covers, names(not_covered), tasks)
}

const ASKED: [(&str, &str); 12] = [
    ("const.to", "a"),
    ("inputs.text", "b"),
    ("question", "c"),
    ("secrets.key", "d"),
    ("tasks.mail", "e"),
    ("tasks.mail.access", "h"),
    ("tasks.mail.items", "l"),
    ("tasks.mail.model", "i"),
    ("tasks.mail.permits", "f"),
    ("tasks.mail.skills", "j"),
    ("tasks.mail.workflow", "k"),
    ("tasks.draft.output", "g"),
];

/// Each change is said in the words of the file, and a person reads what moved, not its digest.
#[test]
fn a_change_is_said_in_the_words_of_the_file() {
    let asked = over(&ASKED, &["secrets.key.value"]);
    let moved = |names: &[&str]| {
        let mut now = ASKED;
        for (_, digest) in now.iter_mut().filter(|(name, _)| names.contains(name)) {
            *digest = "moved";
        }
        changed(&asked, &over(&now, &["secrets.key.value"]))
    };
    assert_eq!(moved(&[]), None);
    for (name, said) in [
        ("const.to", "`const.to` has changed"),
        ("inputs.text", "`inputs.text` has changed"),
        ("question", "the question has changed"),
        ("secrets.key", "`secrets.key` has changed"),
        ("tasks.mail", "task `mail` was edited"),
        ("tasks.mail.access", "the access of task `mail` has changed"),
        ("tasks.mail.items", "the items of task `mail` have changed"),
        ("tasks.mail.model", "the model of task `mail` has changed"),
        ("tasks.mail.skills", "a skill of task `mail` was edited"),
        (
            "tasks.mail.workflow",
            "the workflow task `mail` calls was edited",
        ),
        (
            "tasks.mail.permits",
            "the permits task `mail` uses have changed",
        ),
        (
            "tasks.draft.output",
            "the output of task `draft` has changed",
        ),
    ] {
        assert_eq!(moved(&[name]).as_deref(), Some(said), "{name}");
    }
    let edited = moved(&[
        "tasks.mail",
        "tasks.mail.items",
        "tasks.mail.permits",
        "const.to",
    ]);
    let said = "`const.to` has changed and task `mail` was edited";
    assert_eq!(edited.as_deref(), Some(said));
    let all: Vec<&str> = ASKED.iter().map(|(name, _)| *name).collect();
    let all = moved(&all).expect("everything moved");
    assert!(all.ends_with(" and 6 more have changed"), "{all}");
}

/// The tasks an answer lets run a second time are told from the others, and read back.
#[test]
fn a_task_that_ran_once_is_told_apart() {
    let once = over(&[], &[]).having_run(&["mail".to_owned(), "write".to_owned()].into());
    assert_eq!(
        once.value()["ran_before"],
        json!(["mail"]),
        "`write` is done"
    );
    assert_eq!(Released::from_json(&once.to_json()), Some(once.clone()));
    assert!(over(&[], &[]).ran_before().is_empty());
    assert_eq!(changed(&over(&[], &[]), &once), None, "it is no change");
}

/// A name the ticket never named, and one it covered that no longer reads, are changes; a name
/// it listed as not covered, and one the gated tasks read no more, are none.
#[test]
fn a_name_the_ticket_did_not_bind_is_a_change_unless_it_said_so() {
    let asked = over(
        &[("tasks.mail", "a"), ("const.to", "b")],
        &["tasks.x.output"],
    );
    let now =
        |covers: &[(&str, &str)], not_covered: &[&str]| changed(&asked, &over(covers, not_covered));
    let mail = ("tasks.mail", "a");
    assert_eq!(now(&[mail], &[]), None, "`const.to` is read no more");
    assert_eq!(
        now(&[mail, ("tasks.x.output", "c")], &[]),
        None,
        "it said so"
    );
    let added = [mail, ("tasks.wire", "c"), ("tasks.wire.permits", "d")];
    let said = "task `wire` was added";
    assert_eq!(now(&added, &[]).as_deref(), Some(said));
    let again = now(&[mail, ("tasks.write", "c")], &[]);
    let said = "task `write`, already done, has changed";
    assert_eq!(again.as_deref(), Some(said));
    let unread = now(&[mail], &["const.to"]);
    assert_eq!(unread.as_deref(), Some("`const.to` has changed"));
}
