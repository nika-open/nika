// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use super::*;
use nika_schema::parser::{ParseMode, parse};
use nika_schema::source::FileId;

fn fixture(
    declarations: &str,
    argv: &[&str],
    cwd: Option<&str>,
    hosts: &[&str],
    reads: &[&str],
) -> RawWorkflow {
    let argv = serde_json::json!(argv);
    let hosts = serde_json::json!(hosts);
    let reads = serde_json::json!(reads);
    let cwd = cwd.map_or_else(String::new, |c| {
        format!("      cwd: {}\n", serde_json::json!(c))
    });
    let yaml = format!(
        "nika: static-operands\n{declarations}\npermits:\n  exec: [curl, bash, cat, echo]\n  net: {{http: {hosts}}}\n  fs: {{read: {reads}}}\ntasks:\n  work:\n    exec:\n      command: {argv}\n{cwd}"
    );
    parse(&yaml, FileId::new(0), ParseMode::Strict).expect("valid static operand fixture")
}

fn one_escape(wf: &RawWorkflow, category: &str, operand: &str) -> CapabilityEscape {
    let found = scan_escapes(wf);
    assert_eq!(found.len(), 1, "exactly one known effect: {found:?}");
    assert_eq!(found[0].category, category);
    assert!(found[0].detail.contains(operand), "{found:?}");
    assert!(!found[0].floor && !found[0].undeclared);
    found[0].clone()
}

#[test]
fn literal_and_const_urls_have_the_same_declared_boundary_verdict() {
    let url = "https://outside.example.com/data";
    let literal = one_escape(
        &fixture("", &["curl", url], None, &[], &[]),
        "net",
        "outside.example.com",
    );
    for declarations in [
        "const: {url: 'https://outside.example.com/data'}",
        "const: {url: {type: string, value: 'https://outside.example.com/data'}}",
    ] {
        for operand in [
            "${{ const.url }}",
            "${{ const['url'] }}",
            "${{ const[\"url\"] }}",
        ] {
            let denied = fixture(declarations, &["curl", operand], None, &[], &[]);
            assert_eq!(one_escape(&denied, "net", "outside.example.com"), literal);
            let admitted = fixture(
                declarations,
                &["curl", operand],
                None,
                &["outside.example.com"],
                &[],
            );
            assert!(scan_escapes(&admitted).is_empty());
        }
    }
    assert!(
        scan_escapes(&fixture(
            "",
            &["curl", url],
            None,
            &["outside.example.com"],
            &[]
        ))
        .is_empty()
    );
}

#[test]
fn a_known_url_is_judged_independently_of_other_dynamic_arguments() {
    let wf = fixture(
        "const: {url: 'https://outside.example.com/data'}\ninputs: {arg: {type: string}}",
        &["curl", "${{ const.url }}", "${{ inputs.arg }}"],
        None,
        &[],
        &[],
    );
    one_escape(&wf, "net", "outside.example.com");
}

#[test]
fn url_inputs_and_non_bare_expressions_are_never_substituted() {
    let declarations = "const: {url: 'https://outside.example.com/data', number: 7}\ninputs: {url: {type: string, default: 'https://outside.example.com/data'}}";
    for operand in [
        "${{ inputs.url }}",
        "${{ inputs['url'] }}",
        "${{ const.missing }}",
        "${{ const.number }}",
        "prefix${{ const.url }}",
        "${{ const.url + '/x' }}",
        "${{ const.url.field }}",
        " ${{ const.url }}",
        "${{ const.url }} ",
    ] {
        let wf = fixture(declarations, &["curl", operand], None, &[], &[]);
        assert!(
            scan_escapes(&wf).is_empty(),
            "unknown URL stays unknown: {operand}"
        );
    }
}

#[test]
fn literal_and_const_scripts_use_the_same_literal_working_directory() {
    for (cwd, path) in [(None, "job.sh"), (Some("scripts"), "scripts/job.sh")] {
        let literal = one_escape(&fixture("", &["bash", "job.sh"], cwd, &[], &[]), "fs", path);
        for declarations in [
            "const: {program: bash, script: job.sh}",
            "const: {program: {type: string, value: bash}, script: {type: string, value: job.sh}}",
        ] {
            for program in ["bash", "${{ const.program }}"] {
                for operand in ["job.sh", "${{ const.script }}", "${{ const['script'] }}"] {
                    let denied = fixture(declarations, &[program, operand], cwd, &[], &[]);
                    assert_eq!(one_escape(&denied, "fs", path), literal);
                    let admitted = fixture(declarations, &[program, operand], cwd, &[], &[path]);
                    assert!(scan_escapes(&admitted).is_empty());
                }
            }
        }
    }
}

#[test]
fn script_inputs_and_unknown_expressions_stay_unknown() {
    let declarations =
        "const: {script: job.sh, number: 7}\ninputs: {script: {type: string, default: job.sh}}";
    for operand in [
        "${{ inputs.script }}",
        "${{ inputs['script'] }}",
        "${{ const.missing }}",
        "${{ const.number }}",
        "prefix${{ const.script }}",
        "${{ const.script + '.sh' }}",
        "${{ const.script.field }}",
        " ${{ const.script }}",
        "${{ const.script }} ",
    ] {
        let wf = fixture(declarations, &["bash", operand], Some("scripts"), &[], &[]);
        assert!(
            scan_escapes(&wf).is_empty(),
            "unknown script stays unknown: {operand}"
        );
    }
}

#[test]
fn computed_cwd_stays_unknown_except_for_an_absolute_script() {
    let declarations =
        "const: {script: job.sh, cwd: scripts}\ninputs: {cwd: {type: string, default: scripts}}";
    for cwd in ["${{ const.cwd }}", "${{ inputs.cwd }}"] {
        let wf = fixture(
            declarations,
            &["bash", "${{ const.script }}"],
            Some(cwd),
            &[],
            &[],
        );
        assert!(scan_escapes(&wf).is_empty());
        let absolute = fixture(
            "const: {script: /opt/scripts/job.sh, cwd: scripts}\ninputs: {cwd: {type: string, default: scripts}}",
            &["bash", "${{ const.script }}"],
            Some(cwd),
            &[],
            &[],
        );
        one_escape(&absolute, "fs", "/opt/scripts/job.sh");
    }
}

#[test]
fn unknown_later_arguments_and_non_interpreters_keep_their_existing_scope() {
    let declarations = "const: {script: job.sh}\ninputs: {arg: {type: string}}";
    let dynamic = fixture(
        declarations,
        &["bash", "${{ const.script }}", "${{ inputs.arg }}"],
        None,
        &[],
        &[],
    );
    assert!(scan_escapes(&dynamic).is_empty());
    let echo = fixture(
        declarations,
        &["echo", "${{ const.script }}"],
        None,
        &[],
        &[],
    );
    assert!(scan_escapes(&echo).is_empty());
}

#[test]
fn known_plumbing_operands_keep_host_and_workspace_reads_distinct() {
    let workspace = fixture(
        "const: {path: README.md}",
        &["cat", "${{ const.path }}"],
        None,
        &[],
        &[],
    );
    assert!(scan_escapes(&workspace).is_empty());
    let denied = fixture(
        "const: {path: /etc/passwd}",
        &["cat", "${{ const.path }}"],
        None,
        &[],
        &[],
    );
    one_escape(&denied, "fs", "/etc/passwd");
    let admitted = fixture(
        "const: {path: /etc/passwd}",
        &["cat", "${{ const.path }}"],
        None,
        &[],
        &["/etc/passwd"],
    );
    assert!(scan_escapes(&admitted).is_empty());
    let dynamic = fixture(
        "inputs: {path: {type: string, default: README.md}}",
        &["cat", "${{ inputs.path }}"],
        None,
        &[],
        &[],
    );
    let found = scan_escapes(&dynamic);
    assert_eq!(
        found.len(),
        1,
        "computed plumbing policy is retained: {found:?}"
    );
    assert_eq!(found[0].category, "fs");
}

#[test]
fn shell_text_is_not_expanded_as_array_arguments() {
    for (command, count) in [
        ("curl ${{ const.url }}", 0),
        ("curl https://outside.example.com/data", 1),
    ] {
        let yaml = format!(
            "nika: shell-scope\nconst: {{url: 'https://outside.example.com/data'}}\npermits: {{exec: true}}\ntasks:\n  work:\n    exec: {{shell: {}}}\n",
            serde_json::json!(command)
        );
        let wf = parse(&yaml, FileId::new(0), ParseMode::Strict).expect("shell fixture");
        assert_eq!(scan_escapes(&wf).len(), count);
    }
}

#[test]
fn script_inference_reads_the_same_known_operands_as_fit() {
    for program in ["bash", "${{ const.program }}"] {
        let mut wf = fixture(
            "const: {program: bash, script: job.sh}",
            &[program, "${{ const.script }}"],
            Some("scripts"),
            &[],
            &[],
        );
        let inferred = crate::permits_infer::infer(&wf);
        assert_eq!(
            inferred.permits.exec,
            Some(ExecPermit::Programs(vec!["bash".to_owned()]))
        );
        assert!(inferred.permits.jail_admits_read("scripts/job.sh"));
        assert!(!inferred.partial.exec);
        wf.permits.as_mut().expect("fixture declares permits").value = inferred.permits;
        assert!(scan_escapes(&wf).is_empty());
    }
}

#[test]
fn input_program_inference_retains_its_conservative_unknown_boundary() {
    let wf = fixture(
        "inputs: {program: {type: string, default: bash}, script: {type: string, default: job.sh}}",
        &["${{ inputs.program }}", "${{ inputs.script }}"],
        Some("scripts"),
        &[],
        &[],
    );
    let inferred = crate::permits_infer::infer(&wf);
    assert_eq!(inferred.permits.exec, Some(ExecPermit::Any));
    assert!(inferred.partial.exec);
    assert!(!inferred.permits.jail_admits_read("scripts/job.sh"));
}

#[test]
fn a_literal_url_prefix_with_a_dynamic_query_keeps_its_existing_host_check() {
    let wf = fixture(
        "inputs: {query: {type: string}}",
        &[
            "curl",
            "https://outside.example.com/data?q=${{ inputs.query }}",
        ],
        None,
        &[],
        &[],
    );
    one_escape(&wf, "net", "outside.example.com");
}

/// Issue 1597 · WHATWG admits `$`, `{` and `}` in a domain, so a template
/// written without spaces parses as (part of) the host itself. That host is
/// computed, the run's verdict, never an entry to ask for; a literal host
/// beside a templated userinfo is still judged.
#[test]
fn a_computed_authority_is_never_named_as_a_host() {
    for operand in [
        "https://${{inputs.host}}/data",
        "https://api.${{inputs.host}}/data",
        "https://outside.example.com${{inputs.host}}/data",
    ] {
        let wf = fixture(
            "inputs: {host: {type: string}}",
            &["curl", operand],
            None,
            &[],
            &[],
        );
        assert!(
            scan_escapes(&wf).is_empty(),
            "a computed host stays unknown: {operand}"
        );
    }
    let pinned = fixture(
        "inputs: {pw: {type: string}}",
        &["curl", "https://u:${{inputs.pw}}@outside.example.com/data"],
        None,
        &[],
        &[],
    );
    one_escape(&pinned, "net", "outside.example.com");
}

#[test]
fn unresolved_arguments_are_retained_in_place_without_a_placeholder() {
    let wf = fixture(
        "const: {script: job.sh}\ninputs: {flag: {type: string, default: '-n'}}",
        &["bash", "${{ inputs.flag }}", "${{ const.script }}"],
        Some("scripts"),
        &[],
        &[],
    );
    let RawAction::Exec(action) = &wf.tasks[0].value.action else {
        panic!("fixture uses exec");
    };
    let consts = ConstStrings::of(&wf);
    assert_eq!(
        resolve_const_argv(&action.command, &consts).map(Iterator::collect::<Vec<_>>),
        Some(vec!["bash", "${{ inputs.flag }}", "job.sh"]),
    );
    assert!(scan_escapes(&wf).is_empty());
}

/// One `exec:` task `work` under `permits.exec` and `permits.fs`.
fn operand_wf(exec: &str, fs: &str, body: &str) -> RawWorkflow {
    let yaml = format!(
        "nika: folded-operands\ninputs: {{tool: {{type: string, default: cat}}}}\npermits:\n  exec: {exec}\n  fs: {fs}\ntasks:\n  work:\n    exec:\n      {body}\n"
    );
    parse(&yaml, FileId::new(0), ParseMode::Strict).expect("valid folded-operand fixture")
}

/// The words as a `command:` list, under a program allowlist.
fn operand_argv(fs: &str, words: &[&str]) -> RawWorkflow {
    operand_wf(
        "[cat, tee]",
        fs,
        &format!("command: {}", serde_json::json!(words)),
    )
}

/// The same words as one `shell:` line, which `exec: true` alone admits.
fn operand_shell(fs: &str, words: &[&str]) -> RawWorkflow {
    operand_wf(
        "true",
        fs,
        &format!("shell: {}", serde_json::json!(words.join(" "))),
    )
}

/// The one finding of each form of `words` names `operand` and the read
/// side, and offers no entry.
fn assert_operand_refused(fs: &str, words: &[&str], operand: &str) {
    for (tool, wf) in [
        (words[0], operand_argv(fs, words)),
        ("shell", operand_shell(fs, words)),
    ] {
        let found = scan_escapes(&wf);
        assert_eq!(found.len(), 1, "{tool} {words:?} under {fs}: {found:?}");
        assert_eq!(found[0].task, "work");
        assert_eq!(found[0].category, "fs");
        let names =
            format!("`{tool}` requested path `{operand}` does not match permits.fs.read lexically");
        assert!(
            found[0].detail.starts_with(&names),
            "{tool} {words:?} under {fs}: {found:?}"
        );
        assert_eq!(found[0].fix, None, "no entry is offered for a path outside");
    }
}

/// A path operand of a file command is folded before it is judged: the
/// finding is about the path the operand names, in the argv form and on a
/// shell line, and an operand that folds inside a grant raises none. A grant
/// on a folder above the workspace stops at that folder.
#[test]
fn a_file_command_operand_is_judged_on_the_path_it_names() {
    // (permits.fs, the command, the operand the finding names)
    let refused: &[(&str, &[&str], &str)] = &[
        (
            "{read: ['/srv/data/**']}",
            &["cat", "/srv/data/../other/notes.txt"],
            "/srv/data/../other/notes.txt",
        ),
        (
            "{read: ['/srv/data/**']}",
            &["cat", "/srv/data/sub/../../other/notes.txt"],
            "/srv/data/sub/../../other/notes.txt",
        ),
        (
            "{read: ['data/**']}",
            &["cat", "data/../../x"],
            "data/../../x",
        ),
        ("{read: ['./a/**']}", &["cat", "./a/../../x"], "./a/../../x"),
        ("{read: ['..']}", &["cat", "../../x"], "../../x"),
        (
            "{read: ['../**']}",
            &["cat", "a/../../../x"],
            "a/../../../x",
        ),
        (
            "{read: ['../shared/**']}",
            &["cat", "../shared/../../x"],
            "../shared/../../x",
        ),
        // The run door refuses this one too
        // (`a_relative_operand_is_judged_under_the_working_directory`).
        ("{read: ['../**']}", &["cat", "../../x"], "../../x"),
        // `/**` binds no folder for an exec child, so check admits nothing
        // under it. The run door reads the entry with the matcher and
        // admits the path
        // (`a_root_entry_admits_every_absolute_path_at_the_door`).
        (
            "{read: ['/**']}",
            &["cat", "/srv/data/notes.txt"],
            "/srv/data/notes.txt",
        ),
    ];
    for (fs, words, operand) in refused {
        assert_operand_refused(fs, words, operand);
    }
    // Admitted at check. The run door admits the first two as well
    // (`nika-exec-runner`, `exec_contract.rs`: an absolute operand, and a
    // relative one judged under the working directory). It REFUSES the
    // last two: an entry without a wildcard is one path for the run door,
    // and the folder with what is under it for this lane, which reads the
    // entry as the jail of an exec child does. Those two rows are verdicts
    // of check alone (`an_entry_without_a_wildcard_is_one_path_for_the_door`
    // pins the run side).
    let admitted: &[(&str, &[&str])] = &[
        (
            "{read: ['/srv/data/**']}",
            &["cat", "/srv/data/sub/../notes.txt"],
        ),
        ("{read: ['../shared/**']}", &["cat", "../shared/a/../b.txt"]),
        ("{read: ['..']}", &["cat", "../x"]),
        ("{read: ['/srv/data']}", &["cat", "/srv/data/notes.txt"]),
    ];
    for (fs, words) in admitted {
        for wf in [operand_argv(fs, words), operand_shell(fs, words)] {
            let found = scan_escapes(&wf);
            assert!(found.is_empty(), "{words:?} under {fs}: {found:?}");
        }
    }
    // A computed program is the run's verdict: this lane says nothing of
    // its operands, and the run gate judges the resolved argv.
    let computed = operand_wf(
        "true",
        "{read: ['/srv/data/**']}",
        &format!(
            "command: {}",
            serde_json::json!(["${{ inputs.tool }}", "/srv/data/../other/notes.txt"])
        ),
    );
    assert!(scan_escapes(&computed).is_empty());
}

/// On a `shell:` line a word of a file command is judged as the shell reads
/// it, its quotes and backslashes gone, and the command word is read the
/// same way. The finding names the word as written. A quoted name with a
/// space is admitted where it was before.
#[test]
fn a_shell_word_is_judged_as_the_shell_reads_it() {
    let in_tree = "{read: ['./in/**']}";
    let data = "{read: ['/srv/data/**']}";
    // (fs, line, the word the finding names)
    let refused: &[(&str, &str, &str)] = &[
        (in_tree, "cat a/'..'/'..'/x", "a/'..'/'..'/x"),
        (in_tree, "cat a/\"..\"/\"..\"/x", "a/\"..\"/\"..\"/x"),
        (in_tree, "cat a/.\\./.\\./x", "a/.\\./.\\./x"),
        (
            data,
            "cat /srv/data/'..'/other/notes.txt",
            "/srv/data/'..'/other/notes.txt",
        ),
        (
            data,
            "cat /srv/data/\"..\"/other/notes.txt",
            "/srv/data/\"..\"/other/notes.txt",
        ),
        (
            data,
            "cat /srv/data/.\\./other/notes.txt",
            "/srv/data/.\\./other/notes.txt",
        ),
        (data, "c'a't /srv/other/notes.txt", "/srv/other/notes.txt"),
        (data, "c\\at /srv/other/notes.txt", "/srv/other/notes.txt"),
    ];
    // Every row is read, and the rows that differ are named together. A
    // word that leaves the tree and one that names a host path are told in
    // two forms: the first is the whole finding, the second its opening.
    let mut wrong: Vec<String> = Vec::new();
    for (fs, line, word) in refused {
        let found = scan_escapes(&operand_shell(fs, &[line]));
        let names = if word.starts_with('/') {
            format!("`shell` requested path `{word}` does not match permits.fs.read lexically")
        } else {
            format!(
                "`shell` path `{word}` is outside permits.fs.read — keep the path inside the \
                 declared fs.read (./in/**); widening permits.fs.read to admit it is a \
                 deliberate operator choice, never the default repair (`nika check \
                 --infer-permits` re-derives the boundary out loud)"
            )
        };
        let agrees = found.len() == 1
            && found[0].task == "work"
            && found[0].category == "fs"
            && found[0].detail.starts_with(&names);
        if !agrees {
            wrong.push(format!(
                "{line:?} under {fs}: one finding expected, got {found:?}"
            ));
        }
    }
    let admitted: &[(&str, &str)] = &[
        (in_tree, "cat 'my file.txt'"),
        (data, "cat '/srv/data/my file.txt'"),
        (data, "cat \"/srv/data/notes.txt\""),
        (data, "cat /srv/data/it\\'s.txt"),
    ];
    for (fs, line) in admitted {
        let found = scan_escapes(&operand_shell(fs, &[line]));
        if !found.is_empty() {
            wrong.push(format!(
                "{line:?} under {fs}: no finding expected, got {found:?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A line continuation is joined before the line is read: a backslash and
/// the newline after it are gone when the shell reads its words, and the
/// finding names the word the shell reads. The line as written is judged
/// too, so a command continued over two lines keeps the verdict it had,
/// and a continuation after the command word leaves one command.
#[test]
fn a_line_continuation_is_joined_before_the_line_is_read() {
    let in_tree = "{read: ['./in/**']}";
    let data = "{read: ['/srv/data/**']}";
    let no_match = |word: &str| {
        format!("`shell` requested path `{word}` does not match permits.fs.read lexically")
    };
    // (fs, line, how the one finding opens)
    let refused: Vec<(&str, &str, String)> = vec![
        (in_tree, "cat a/..\\\n/../x", no_match("a/../../x")),
        (in_tree, "cat a/.\\\n./.\\\n./x", no_match("a/../../x")),
        (in_tree, "cat a/.\\\r\n./.\\\r\n./x", no_match("a/../../x")),
        (
            data,
            "cat /srv/data/sub/..\\\n/../other/notes.txt",
            no_match("/srv/data/sub/../../other/notes.txt"),
        ),
        (
            data,
            "cat /srv/data/sub/.\\\n./.\\\n./other/notes.txt",
            no_match("/srv/data/sub/../../other/notes.txt"),
        ),
        (
            data,
            "cat \\\n/srv/other/notes.txt",
            no_match("/srv/other/notes.txt"),
        ),
        (
            data,
            "c\\\nat /srv/other/notes.txt",
            no_match("/srv/other/notes.txt"),
        ),
        // The verdict it had: the line as written holds a lone backslash,
        // a word the read side is asked about.
        (in_tree, "cat a.txt \\\nb.txt", no_match("\\")),
    ];
    // Every row is read, and the rows that differ are named together.
    let mut wrong: Vec<String> = Vec::new();
    for (fs, line, opens) in &refused {
        let found = scan_escapes(&operand_shell(fs, &[line]));
        let agrees = found.len() == 1
            && found[0].task == "work"
            && found[0].category == "fs"
            && found[0].detail.starts_with(opens.as_str());
        if !agrees {
            wrong.push(format!(
                "{line:?} under {fs}: one finding expected, got {found:?}"
            ));
        }
    }
    let admitted: &[(&str, &str)] = &[
        ("{read: ['./**']}", "cat a.txt \\\nb.txt"),
        (
            "{read: ['./**', '/srv/data/**']}",
            "cat \\\n/srv/data/notes.txt",
        ),
        (
            "{read: ['./**', '/srv/data/**']}",
            "cat /srv/data/sub/.\\\n./notes.txt",
        ),
    ];
    for (fs, line) in admitted {
        let found = scan_escapes(&operand_shell(fs, &[line]));
        if !found.is_empty() {
            wrong.push(format!(
                "{line:?} under {fs}: no finding expected, got {found:?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// For an exec child this lane asks the read side only. A file command
/// whose operand sits under a host grant on the write side is refused here,
/// inside the granted folder as well as outside it, and the finding names
/// `permits.fs.read`. The run door asks both sides and lets the first row
/// through. The rows pin that difference between the two; they say nothing
/// of how an operand is folded.
#[test]
fn a_file_command_operand_is_asked_of_the_read_side_at_check() {
    let fs = "{read: ['/srv/data/**'], write: ['/srv/out/**']}";
    for operand in ["/srv/out/notes.txt", "/srv/out/../other/notes.txt"] {
        assert_operand_refused(fs, &["tee", operand], operand);
    }
    // The read side admits the same command on its own folder.
    for wf in [
        operand_argv(fs, &["tee", "/srv/data/notes.txt"]),
        operand_shell(fs, &["tee", "/srv/data/notes.txt"]),
    ] {
        assert!(scan_escapes(&wf).is_empty());
    }
}

/// Check refuses a computed operand of a file command unless
/// `permits.fs.read` already admits the host's account file to an exec
/// child: under such a boundary the operand is left to the run. The SEC-004
/// lesson states that condition, and these rows are it. `/**` is not such a
/// boundary: the jail binds no folder for it, so it opens nothing to a
/// child.
#[test]
fn a_computed_operand_is_left_to_the_run_only_when_the_host_is_already_open() {
    let computed = |fs: &str| operand_argv(fs, &["cat", "${{ inputs.tool }}"]);
    for closed in [
        "{read: ['/srv/data/**']}",
        "{read: ['./in/**']}",
        "{read: ['/usr/**']}",
        "{read: ['/**']}",
        "{read: ['./in/**'], write: ['/etc/**']}",
    ] {
        let refused = one_escape(&computed(closed), "fs", "`cat` is a file command");
        assert_eq!(refused.detail, computed_operand_refusal("cat"), "{closed}");
    }
    for open in [
        "{read: ['/etc/**']}",
        "{read: ['/etc/passwd']}",
        "{read: ['/etc']}",
    ] {
        assert!(scan_escapes(&computed(open)).is_empty(), "{open}");
    }
}

/// `native-first/002` leaves a folder rename to an `exec:` and says how to
/// write it: both paths literal, and in a `command:` argv each may be one
/// whole `const` reference. This lane judges exactly those. It refuses any
/// other templated operand, the `mv` an author writes first, and asks for a
/// literal: the hint printed beside that refusal asks for the same thing.
#[test]
fn the_exec_a_folder_move_keeps_is_the_one_this_lane_judges() {
    let wf = |grant: &str, command: String| {
        let yaml = format!(
            "nika: w\nconst: {{ a: old, b: new, from: ./old, to: ./new }}\npermits:\n  exec: {grant}\ntasks:\n  t:\n    exec:\n      {command}\n"
        );
        parse(&yaml, FileId::new(0), ParseMode::Strict).expect("valid folder-move fixture")
    };
    let argv = |argv: [&str; 3]| wf("[mv]", format!("command: {}", serde_json::json!(argv)));
    // a shell line is admitted by `exec: true` alone, never by a program list
    let shell = |line: &str| wf("true", format!("shell: {}", serde_json::json!(line)));
    for (form, admitted) in [
        ("literal argv", argv(["mv", "./old dir", "./new dir"])),
        (
            "whole const argv",
            argv(["mv", "${{ const.from }}", "${{ const.to }}"]),
        ),
        ("literal shell line", shell("mv ./old ./new")),
    ] {
        let found = scan_escapes(&admitted);
        assert!(found.is_empty(), "{form} is judged and admitted: {found:?}");
    }
    let templated = argv(["mv", "./${{ const.a }}", "./${{ const.b }}"]);
    let refused = one_escape(&templated, "fs", "`mv` is a file command");
    assert_eq!(refused.detail, computed_operand_refusal("mv"));
    // a shell line resolves no const: there only a literal is judged
    let on_a_line = one_escape(
        &shell("mv ${{ const.from }} ${{ const.to }}"),
        "fs",
        "this `shell:` line",
    );
    assert_eq!(on_a_line.detail, COMPUTED_SHELL_REFUSAL);
    // The hint printed beside that refusal is the one a literal `mv` gets,
    // and it is this text, word for word: a reworded hint fails here.
    let advice_of = |wf: &RawWorkflow| {
        let hints: Vec<_> = crate::native_first::scan(wf)
            .into_iter()
            .filter(|h| h.kind == "native-first")
            .collect();
        assert_eq!(hints.len(), 1, "{hints:?}");
        hints[0].advice.clone()
    };
    let advice = advice_of(&templated);
    assert_eq!(
        advice,
        advice_of(&argv(["mv", "./old dir", "./new dir"])),
        "one advice for `mv`, whatever its operands"
    );
    assert_eq!(
        advice,
        "native-first/002 · `mv` moves a path — one FILE moves natively, `nika:read` (`binary: \
         true`) then `nika:write` then `nika:remove_file`, inside the permits.fs boundary (no \
         subprocess); no builtin moves or renames a DIRECTORY, so a folder rename stays an \
         `exec:` — write its paths as literals (a `command:` argv also takes one whole `${{ \
         const.name }}` per path): `nika check` judges those, and refuses any other templated \
         operand when permits.fs grants no host read; under `--native-strict` that `exec:` \
         still fails, and a row in the exec ledger records the intent without clearing it",
        "the hint asks for what the refusal asks for"
    );
}

/// The refusal a computed operand of a file command gets in a `command:`
/// list, whole: what check refuses, why, and the two ways out.
fn computed_operand_refusal(program: &str) -> String {
    format!(
        "`{program}` is a file command, and check reads each of its operands as a path the \
         command opens: one operand is computed, so check cannot judge it and refuses the task \
         before the run, wherever the path would point. Write that operand as a literal, or as \
         one whole `${{{{ const.name }}}}`: check reads both (`nika explain NIKA-SEC-004`)"
    )
}

/// The same refusal on a `shell:` line, where no constant is resolved.
const COMPUTED_SHELL_REFUSAL: &str = "this `shell:` line runs a file command with a computed \
     operand, and check reads each operand of a file command as a path the command opens: it \
     cannot judge that one and refuses the task before the run, wherever the path would point. \
     Write that operand as a literal, or move the command to a `command:` list and write it as \
     one whole `${{ const.name }}`: check reads both (`nika explain NIKA-SEC-004`)";

/// A copy of the files a jq task planned, every path inside `permits.fs`.
/// `GRANT` and `BODY` are replaced per row.
const PLANNED_COPY: &str = "\
nika: planned-copy
const: { src: ./in/a.txt, dst: ./out/a.txt }
permits:
  tools: [\"nika:jq\"]
  exec: GRANT
  fs: { read: [\"./in/**\"], write: [\"./out/**\"] }
tasks:
  plan:
    invoke: { tool: \"nika:jq\", args: { input: null, expression: '[{src: \"./in/a.txt\", dst: \"./out/a.txt\"}]' } }
  copy:
    with: { files: \"${{ tasks.plan.output }}\" }
    for_each: { items: \"${{ with.files }}\" }
    exec: BODY
";

/// A computed operand of a file command is refused at check wherever it
/// would point, and the refusal says so, with the two ways that keep the
/// `exec:`. The message used to name a host path the run would refuse,
/// about operands that all sat inside `permits.fs`. The rule is unchanged:
/// only the words are pinned here, whole.
#[test]
fn a_computed_operand_of_a_file_command_is_refused_with_its_two_ways_out() {
    let planned = |grant: &str, body: &str| {
        let yaml = PLANNED_COPY.replace("GRANT", grant).replace("BODY", body);
        parse(&yaml, FileId::new(0), ParseMode::Strict).expect("valid planned-copy fixture")
    };
    let list = |words: &[&str]| format!("{{ command: {} }}", serde_json::json!(words));
    let line = |text: &str| format!("{{ shell: {} }}", serde_json::json!(text));

    let copy = planned("[cp]", &list(&["cp", "${{ item.src }}", "${{ item.dst }}"]));
    let refused = one_escape(&copy, "fs", "`cp` is a file command");
    assert_eq!(refused.task, "copy");
    assert_eq!(refused.detail, computed_operand_refusal("cp"));
    assert_eq!(refused.fix, None);

    // Every file command gets it, under its own name. The SEC-004 lesson
    // (`nika-error`, `codes.rs`) prints this list: the two move together.
    let mut commands = nika_cap::FILE_PLUMBING_PROGRAMS.to_vec();
    commands.sort_unstable();
    assert_eq!(
        commands,
        [
            "cat", "cp", "head", "ls", "mkdir", "mv", "tail", "tee", "touch"
        ],
        "the SEC-004 lesson names these nine"
    );
    for program in commands {
        let one = planned(
            &format!("[{program}]"),
            &list(&[program, "${{ item.src }}"]),
        );
        let refused = one_escape(&one, "fs", "is a file command");
        assert_eq!(refused.detail, computed_operand_refusal(program));
    }

    // On a shell line the refusal names the line, and a whole constant is
    // not a way out there: a shell line resolves none.
    for text in [
        "cp ${{ item.src }} ${{ item.dst }}",
        "cp ${{ const.src }} ${{ const.dst }}",
    ] {
        let refused = one_escape(&planned("true", &line(text)), "fs", "this `shell:` line");
        assert_eq!(refused.detail, COMPUTED_SHELL_REFUSAL, "{text}");
    }

    // The two ways out, and the literal line: check reads each and is silent.
    for (way, admitted) in [
        (
            "literal operands",
            planned("[cp]", &list(&["cp", "./in/a.txt", "./out/a.txt"])),
        ),
        (
            "one whole constant per operand",
            planned(
                "[cp]",
                &list(&["cp", "${{ const.src }}", "${{ const.dst }}"]),
            ),
        ),
        (
            "a literal shell line",
            planned("true", &line("cp ./in/a.txt ./out/a.txt")),
        ),
    ] {
        let found = scan_escapes(&admitted);
        assert!(found.is_empty(), "{way}: {found:?}");
    }

    // Any other program keeps its computed operands for the run.
    let other = planned(
        "[cwebp]",
        &list(&["cwebp", "${{ item.src }}", "-o", "${{ item.dst }}"]),
    );
    assert!(scan_escapes(&other).is_empty());
}
