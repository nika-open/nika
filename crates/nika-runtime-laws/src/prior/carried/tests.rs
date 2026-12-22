// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use super::*;

fn plan() -> ResumePlan {
    let released = crate::approval::released(
        [("tasks.send".to_owned(), "d1".to_owned())].into(),
        ["secrets.key.value".to_owned()].into(),
        (["send".to_owned()].into(), ["draft".to_owned()].into()),
    );
    let failure = TaskErrorRecord::detailed(
        "NIKA-X-001",
        "the server said no",
        true,
        Some(json!({ "status_code": 503 })),
    );
    let mark = PriorRecovery::new(failure, 3)
        .with_def_hash_core(Some("core".to_owned()))
        .with_recover_identity(Some("identity".to_owned()))
        .with_rows(vec![1, 4], Some("[{},{}]".to_owned()))
        .with_output_held(false)
        .with_recipe(2);
    [
        (
            "gate",
            PriorSuccess::new("d".to_owned(), "i".to_owned(), json!(true))
                .with_approval_shown_hash(Some("shown".to_owned()))
                .with_approval_released(Some(released)),
        ),
        (
            "asked",
            PriorSuccess::new("d".to_owned(), "i".to_owned(), json!("yes")).into_withdrawn(),
        ),
        (
            "recovered",
            PriorSuccess::new("d".to_owned(), "i".to_owned(), json!([1, null]))
                .with_recovery(Some(mark.clone())),
        ),
        (
            "failed",
            PriorSuccess::new("d".to_owned(), "i".to_owned(), Value::Null)
                .with_recovery(Some(mark.into_failed())),
        ),
    ]
    .into_iter()
    .map(|(task, prior)| (task.to_owned(), prior))
    .collect()
}

/// Every fact a record holds reads back from the text a frame carries.
#[test]
fn a_carried_record_reads_back_whole() {
    let plan = plan();
    let [(_, names), (_, records)] = &carried(&plan, &|_| false)[..] else {
        panic!("the names, then the records");
    };
    assert_eq!(names, r#"["asked","failed","gate","recovered"]"#);
    let read = read_carried(records);
    assert_eq!(format!("{read:?}"), format!("{plan:?}"));
}

/// Every finished task is named. A record whose text leaks a secret stays out, and its task is
/// named all the same: the next leg knows it ran.
#[test]
fn a_task_whose_record_stays_out_is_still_named() {
    let plan = plan();
    let kept = carried(&plan, &|text| text.contains("yes"));
    let field = |key| (kept.iter()).find_map(|(at, text)| (*at == key).then_some(text.as_str()));
    let names = read_carried_tasks(field(fields::CARRIED_TASKS).expect("the names"));
    assert_eq!(names, ["asked", "failed", "gate", "recovered"]);
    let records = read_carried(field(fields::CARRIED).expect("three records"));
    let records: Vec<String> = records.into_keys().collect();
    assert_eq!(records, ["failed", "gate", "recovered"]);

    let none = carried(&plan, &|_| true);
    assert_eq!(
        none.iter().map(|(key, _)| *key).collect::<Vec<_>>(),
        [fields::CARRIED_TASKS]
    );
    assert!(carried(&ResumePlan::new(), &|_| false).is_empty());
    for text in ["", "{}", "[1]"] {
        assert!(read_carried_tasks(text).is_empty(), "{text}");
    }
}

/// A secret is sought in the values a record holds: what its task returned, the error a recovery
/// repaired, its rows. A short one that stands in a digest, a count or a name keeps no record out.
#[test]
fn a_secret_is_sought_in_the_values_of_a_record_alone() {
    let kept = |secret: &str| {
        let frame = carried(&plan(), &|text| text.contains(secret));
        let records =
            (frame.iter()).find_map(|(key, text)| (*key == fields::CARRIED).then_some(text));
        let records = records.map(|text| read_carried(text)).unwrap_or_default();
        records.into_keys().collect::<Vec<_>>().join(" ")
    };
    // In digests (`d`, `i`, `d1`, `shown`, `core`, `identity`) and in names (`def_hash`, `send`).
    for elsewhere in ["d1", "shown", "core", "identity", "def_hash", "send"] {
        assert_eq!(
            kept(elsewhere),
            "asked failed gate recovered",
            "{elsewhere}"
        );
    }
    assert_eq!(kept("yes"), "failed gate recovered", "an output");
    assert_eq!(kept("the server said no"), "asked gate", "a repaired error");
    assert_eq!(kept("503"), "asked gate", "its details");
    assert_eq!(kept("[{},{}]"), "asked gate", "its rows");
}

/// A row this engine cannot read is no record, and it costs no other row.
#[test]
fn a_row_that_does_not_read_back_is_left_out() {
    let text = r#"{"a":{"def_hash":"d"},"b":{"def_hash":"d","input_hash":"i","output":1},
                   "c":{"def_hash":"d","input_hash":"i","output":1,"recovery":{}}}"#;
    assert_eq!(read_carried(text).into_keys().collect::<Vec<_>>(), ["b"]);
    for text in ["", "[]", "null", "{"] {
        assert!(read_carried(text).is_empty(), "{text}");
    }
}
