// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! #2031 · the `agent-profile` hint: a declared Antigravity profile no project definition
//! carries.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;

use nika_schema::ParseMode;
use nika_schema::raw::RawWorkflow;

use super::agent_profile::{agent_profile_hint, parse_header_name};

/// A one-task workflow whose `run.access` is `access`.
fn workflow(access: &str) -> RawWorkflow {
    let source = format!(
        "nika: w\nrun:\n  access: {access}\ntasks:\n  draw:\n    agent:\n      prompt: \"a crane\"\n"
    );
    nika_schema::parse(&source, nika_schema::FileId::new(0), ParseMode::Strict)
        .expect("the fixture parses")
}

/// A definition at `.agents/agents/<relative>` whose header says `name: <name>`.
fn definition(project: &Path, relative: &str, name: &str) {
    let path = project.join(".agents/agents").join(relative);
    std::fs::create_dir_all(path.parent().expect("a definition has a folder")).unwrap();
    std::fs::write(
        &path,
        format!("---\nname: {name}\ndescription: one image\n---\nDraw it.\n"),
    )
    .unwrap();
}

/// The name comes from the header only: the lines between a first `---` and the next.
#[test]
fn the_name_is_read_from_the_header_only() {
    assert_eq!(
        parse_header_name("---\nname: draw\ntools: [generate_image]\n---\nbody").as_deref(),
        Some("draw")
    );
    assert_eq!(
        parse_header_name("\u{feff}---\r\nname: \"draw\"\r\n---\r\n").as_deref(),
        Some("draw"),
        "a byte-order mark, CRLF lines and double quotes"
    );
    assert_eq!(
        parse_header_name("---\nname: 'draw'\n---\n").as_deref(),
        Some("draw")
    );
    assert_eq!(
        parse_header_name("---\ndescription: x\n---\nname: draw\n"),
        None,
        "a `name:` past the header"
    );
    assert_eq!(
        parse_header_name("---\nname: draw # the image agent\n---\n").as_deref(),
        Some("draw"),
        "a comment after the value"
    );
    assert_eq!(
        parse_header_name("---\nname: \"draw\"\t# quoted\n---\n").as_deref(),
        Some("draw"),
        "a comment after a quoted value"
    );
    assert_eq!(
        parse_header_name("---\nname: draw#2\n---\n").as_deref(),
        Some("draw#2"),
        "a `#` inside the value is no comment"
    );
    assert_eq!(parse_header_name("name: draw\n"), None, "no header");
    assert_eq!(parse_header_name(""), None);
}

/// #2031 · a declared profile no definition carries draws one workflow-level hint with no
/// code. Its advice in full: what was looked at, what was not, and the two repairs.
#[test]
fn a_profile_no_definition_carries_draws_the_hint() {
    let project = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(project.path().join(".agents/agents")).unwrap();
    let declared = workflow("{ via: antigravity, profile: draw }");
    let hint = agent_profile_hint(&declared, project.path(), None).expect("no definition");
    assert_eq!(
        (hint.kind, hint.task.as_str(), hint.code),
        ("agent-profile", "-", None)
    );
    assert_eq!(
        hint.advice,
        "`run.access.profile: draw` names no agent definition in this project: no \
         `.agents/agents/<file>.md` or `.agents/agents/<folder>/agent.md` has `name: draw` in its \
         header. Antigravity does not refuse a name it does not define: the session runs its \
         default agent with no error, and only the input-token count shows it (about 23,000 a \
         turn against about 600 under a lean custom agent, measured on Antigravity CLI 1.5.23). \
         A definition in the Antigravity home folder was not looked for. Add \
         `.agents/agents/draw.md` whose header says `name: draw`, or name a profile the project \
         defines. Advisory: the run is unchanged"
    );
}

/// Antigravity matches the header's `name:`, not the file name, in both places it reads: a
/// file named `draw.md` that says `name: sketch` defines `sketch`, and the hint lists it.
#[test]
fn a_definition_answers_to_its_header_name() {
    let declared = workflow("{ via: antigravity, profile: draw }");
    let project = tempfile::tempdir().unwrap();
    definition(project.path(), "draw.md", "sketch");
    let hint = agent_profile_hint(&declared, project.path(), None).expect("its header says sketch");
    assert!(
        hint.advice
            .contains("has `name: draw` in its header (it defines `sketch`). Antigravity"),
        "{}",
        hint.advice
    );
    definition(project.path(), "painter/agent.md", "draw");
    assert_eq!(
        agent_profile_hint(&declared, project.path(), None),
        None,
        "a folder's agent.md"
    );

    let other = tempfile::tempdir().unwrap();
    definition(other.path(), "lean.md", "draw");
    assert_eq!(
        agent_profile_hint(&declared, other.path(), None),
        None,
        "a file"
    );
}

/// A profile alone leaves the route to the plan, and only Antigravity runs one, so it is
/// judged. Another route refuses a profile itself, and no profile has nothing to judge.
#[test]
fn only_a_profile_on_the_antigravity_route_is_judged() {
    let project = tempfile::tempdir().unwrap();
    assert!(agent_profile_hint(&workflow("{ profile: draw }"), project.path(), None).is_some());
    assert_eq!(
        agent_profile_hint(
            &workflow("{ via: codex, profile: draw }"),
            project.path(),
            None
        ),
        None
    );
    assert_eq!(
        agent_profile_hint(&workflow("{ via: antigravity }"), project.path(), None),
        None
    );
    // `--access` outranks the file's route, as in the plan: a pin elsewhere is not Antigravity.
    let declared = workflow("{ profile: draw }");
    assert_eq!(
        agent_profile_hint(&declared, project.path(), Some("codex")),
        None
    );
    assert!(agent_profile_hint(&declared, project.path(), Some("antigravity")).is_some());
}

/// A project with no `.agents/agents/` says so; one the check cannot list is said to be
/// unread, never to define nothing.
#[test]
fn a_missing_folder_and_an_unread_one_say_what_was_seen() {
    let declared = workflow("{ via: antigravity, profile: draw }");
    let project = tempfile::tempdir().unwrap();
    let missing = agent_profile_hint(&declared, project.path(), None).expect("no folder");
    assert!(
        missing.advice.contains(
            "names no agent definition in this project: it has no `.agents/agents/` folder"
        ),
        "{}",
        missing.advice
    );
    // A file where the folder should be cannot be listed.
    std::fs::create_dir_all(project.path().join(".agents")).unwrap();
    std::fs::write(project.path().join(".agents/agents"), "not a folder").unwrap();
    let unread = agent_profile_hint(&declared, project.path(), None).expect("unread");
    assert!(
        unread.advice.starts_with(
            "`run.access.profile: draw` could not be judged: this project's `.agents/agents/` \
             folder could not be read"
        ),
        "{}",
        unread.advice
    );
}

/// Past 256 definitions the rest are not read, and the advice says so; a header name that is
/// not a profile name is counted, never printed.
#[test]
fn the_cap_and_foreign_names_are_stated() {
    let declared = workflow("{ via: antigravity, profile: draw }");
    let project = tempfile::tempdir().unwrap();
    for n in 0..256 {
        definition(project.path(), &format!("a{n:03}.md"), "Not A Profile");
    }
    // Sorted after the 256 above: never read.
    definition(project.path(), "z.md", "draw");
    let hint = agent_profile_hint(&declared, project.path(), None).expect("past the cap");
    assert!(
        hint.advice
            .contains("in its header (256 header names there are not profile names). Antigravity"),
        "{}",
        hint.advice
    );
    assert!(!hint.advice.contains("Not A Profile"), "{}", hint.advice);
    assert!(
        hint.advice
            .contains("was not looked for, nor a definition past the first 256 there. Add"),
        "{}",
        hint.advice
    );
}

/// Only regular files are read: a definition reached through a symbolic link is not, a header
/// name that is not a profile name is dropped, and another extension is not a definition.
#[cfg(unix)]
#[test]
fn links_other_files_and_foreign_names_define_nothing() {
    use super::agent_profile::defined_names;

    let project = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    definition(outside.path(), "real.md", "draw");
    definition(project.path(), "Upper.md", "Draw Agent");
    definition(project.path(), "notes.txt", "draw");
    let agents = project.path().join(".agents/agents");
    std::os::unix::fs::symlink(
        outside.path().join(".agents/agents/real.md"),
        agents.join("draw.md"),
    )
    .unwrap();
    std::os::unix::fs::symlink(outside.path().join(".agents/agents"), agents.join("linked"))
        .unwrap();
    let defined = defined_names(&agents);
    assert!(defined.names.is_empty(), "{defined:?}");
    assert_eq!(defined.foreign, 1, "`Draw Agent` is counted, not kept");
    assert!(!defined.capped);
}

/// A profile a task's own selection declares is judged as the run's is, and the hint names the
/// block that wrote it.
#[test]
fn a_tasks_own_profile_is_judged_and_named_where_it_is_written() {
    let project = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(project.path().join(".agents/agents")).unwrap();
    let source = "nika: w\ntasks:\n  draw:\n    agent:\n      prompt: \"a crane\"\n      access: \
                  { via: antigravity, profile: draw }\n";
    let own = nika_schema::parse(source, nika_schema::FileId::new(0), ParseMode::Strict)
        .expect("the fixture parses");
    let hint = agent_profile_hint(&own, project.path(), None).expect("no definition");
    assert!(
        hint.advice
            .starts_with("`agent.access.profile: draw` names no agent definition"),
        "{}",
        hint.advice
    );
}
