// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A program that writes its workflow file again at each launch, with a path of its own in it:
//! what the refusal of an answer tells it, and the paths that are no change for the gated task.

use super::{bound_leg, events_for, write_in};

/// A real folder of its own, empty.
fn room(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir()
        .join("nika-resume-e2e")
        .join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("the folder");
    dir.canonicalize().expect("a real folder")
}

/// A gate, then a note at `path`, under `writes`.
fn hosted(path: &str, writes: &[String]) -> String {
    let writes: Vec<String> = writes.iter().map(|grant| format!("\"{grant}\"")).collect();
    format!(
        r#"
nika: hosted
permits:
  fs: {{ write: [{}] }}
  tools: ["nika:prompt", "nika:write"]
tasks:
  approve:
    invoke:
      tool: "nika:prompt"
      args: {{ mode: "confirm", message: "Write the note?" }}
  note:
    with: {{ go: "${{{{ tasks.approve.output }}}}" }}
    when: "${{{{ with.go == true }}}}"
    invoke:
      tool: "nika:write"
      args: {{ path: "{path}", content: "the note", create_dirs: true }}
"#,
        writes.join(", ")
    )
}

const YES: [&str; 2] = ["--answer", "approve=true"];

/// The answer given over a file that renders another folder is refused, and the refusal says what
/// must stay the same and what such a program does. Doing it ends the run.
#[test]
fn the_refusal_tells_a_host_to_render_the_same_path_for_the_resume() {
    let dir = room("rendered-refusal");
    let render = |launch: usize| {
        let folder = dir.join(format!("runs/{launch}"));
        let grant = format!("{}/**", folder.display());
        let text = hosted(&format!("{}/note.txt", folder.display()), &[grant]);
        write_in(&dir, "gate.nika", &text);
    };
    render(1);
    let (code, one) = bound_leg(&dir, "gate.nika", &[]);
    assert_eq!(code, Some(4), "{one}");
    write_in(&dir, "one.ndjson", &one);
    render(2);
    let answer = [&["--resume", "one.ndjson"][..], &YES].concat();
    let (code, refused) = bound_leg(&dir, "gate.nika", &answer);
    assert_eq!(code, Some(1), "{refused}");
    assert!(
        refused.contains(
            "run the same command without `--answer` to be asked again. The file and the values it \
             renders must stay the same from the question to the answer: a program that renders a \
             path at each launch renders the same one for the resume"
        ),
        "{refused}"
    );
    assert!(events_for(&refused, "task_started", "note").is_empty());

    let (code, two) = bound_leg(&dir, "gate.nika", &["--resume", "one.ndjson"]);
    assert_eq!(code, Some(4), "{two}");
    write_in(&dir, "two.ndjson", &two);
    render(2);
    let answer = [&["--resume", "two.ndjson"][..], &YES].concat();
    let (code, done) = bound_leg(&dir, "gate.nika", &answer);
    assert_eq!(code, Some(0), "{done}");
    let note = std::fs::read_to_string(dir.join("runs/2/note.txt")).expect("the note");
    assert_eq!(note, "the note");
}

/// A grant on an absolute folder the gated task never writes in is no change, though the task
/// names its own path from the run's folder. One on the folder it writes in is a change.
#[test]
fn an_absolute_grant_counts_for_a_relative_path_only_where_it_holds_it() {
    let dir = room("rendered-permit");
    let folder = |name: &str| format!("{}/{name}", dir.display());
    for (at, (asked, answered, code)) in [
        (
            vec!["./out/**".to_owned(), folder("runs/1/**")],
            vec!["./out/**".to_owned(), folder("runs/2/**")],
            0,
        ),
        (
            vec!["./out/**".to_owned(), folder("out/**")],
            vec!["./out/**".to_owned(), folder("out/*.txt")],
            1,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        write_in(&dir, "gate.nika", &hosted("./out/note.txt", &asked));
        let (paused, one) = bound_leg(&dir, "gate.nika", &[]);
        assert_eq!(paused, Some(4), "{one}");
        let trace = format!("one-{at}.ndjson");
        write_in(&dir, &trace, &one);
        write_in(&dir, "gate.nika", &hosted("./out/note.txt", &answered));
        let answer = [&["--resume", trace.as_str()][..], &YES].concat();
        let (ended, done) = bound_leg(&dir, "gate.nika", &answer);
        assert_eq!(ended, Some(code), "{at}: {done}");
        let refused = done.contains("the permits task `note` uses have changed");
        assert_eq!(refused, code == 1, "{at}: {done}");
    }
}
