// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Spec 10 §The values check can judge: a value known before the run is
//! judged at check exactly like a literal. A whole `${{ item }}` in the
//! argument that names a file builtin's target, in a `for_each` task whose
//! collection is a literal list or a `const` array of strings, is one path
//! per distinct element: `NIKA-SEC-004` outside a declared boundary,
//! `NIKA-AUTH-006` under an absent one, with the words of a literal path,
//! and `nika check --infer-permits` lists each one. Any other shape stays
//! the run's. The verdict is the literal's whatever a run would have made of
//! the element: a fan that recovers, or that a `when:` gates, is refused too.

use super::*;
use nika_schema::parser::{ParseMode, parse};
use nika_schema::source::FileId;

/// `nika:read` granted, and the files under `./data` to read.
const READ_DATA: &str = "permits:\n  tools: ['nika:read']\n  fs: { read: ['./data/**'] }\n";

/// What an inference says of a path it cannot pin.
const DYNAMIC_PATH: &str = "task `each` uses a dynamic path — `fs` cannot express 'any path'; \
                            add the resolved path(s) before running";

/// One task `each` that calls `tool` with `args`. `head` holds the blocks
/// before `tasks:` (each ending in a newline), `lines` the task's own lines
/// before its `invoke:` (each indented four spaces and ending in a newline).
fn task(tool: &str, head: &str, lines: &str, args: &str) -> RawWorkflow {
    let yaml = format!(
        "nika: known\n{head}tasks:\n  each:\n{lines}    \
         invoke: {{ tool: '{tool}', args: {{ {args} }} }}\n"
    );
    match parse(&yaml, FileId::new(0), ParseMode::Strict) {
        Ok(wf) => wf,
        Err(e) => panic!("the fixture must parse: {e}\n{yaml}"),
    }
}

/// The arguments of a call of `tool` whose target is `path`.
fn naming(tool: &str, path: &str) -> String {
    match tool {
        "nika:write" => format!("path: '{path}', content: x"),
        "nika:glob" => format!("pattern: '{path}'"),
        "nika:grep" => format!("path: '{path}', pattern: x"),
        "nika:chart" => {
            format!("data: [{{ x: 'a', y: 1 }}], chart: {{ type: bar, x: x, y: y }}, out: '{path}'")
        }
        "nika:image_fx" | "nika:image_compose" => format!("out: '{path}'"),
        "nika:image_generate" => format!("prompt: p, output_dir: '{path}'"),
        "nika:tts_generate" => format!("text: hi, output_dir: '{path}'"),
        _ => format!("path: '{path}'"),
    }
}

/// The task's `for_each:` line, from the inside of its block (`""` = none).
fn fanned(block: &str) -> String {
    if block.is_empty() {
        String::new()
    } else {
        format!("    for_each: {{ {block} }}\n")
    }
}

/// One task `each` that calls `tool` on `path`, over the `for_each` `block`.
fn calling(tool: &str, head: &str, block: &str, path: &str) -> RawWorkflow {
    task(tool, head, &fanned(block), &naming(tool, path))
}

/// A chart compiled to Vega-Lite into `out`: the run writes a second file,
/// the `.vl.json` beside it.
fn vega(head: &str, block: &str, out: &str) -> RawWorkflow {
    let args = format!("{}, compile_to: vega_lite", naming("nika:chart", out));
    task("nika:chart", head, &fanned(block), &args)
}

/// What the same file answers when that chart names each of `outs` as a
/// literal, in order.
fn vega_literals(head: &str, outs: &[&str]) -> Vec<CapabilityEscape> {
    (outs.iter())
        .flat_map(|out| scan_escapes(&vega(head, "", out)))
        .collect()
}

/// [`calling`] with `nika:read`.
fn reading(head: &str, block: &str, path: &str) -> RawWorkflow {
    calling("nika:read", head, block, path)
}

/// What the same file answers when the task names each of `paths` as a
/// literal, in order: the findings a known element must equal.
fn as_literals(tool: &str, head: &str, paths: &[&str]) -> Vec<CapabilityEscape> {
    (paths.iter())
        .flat_map(|path| scan_escapes(&calling(tool, head, "", path)))
        .collect()
}

fn codes(wf: &RawWorkflow) -> Vec<String> {
    (crate::check(wf).extra_conformance_codes().iter())
        .map(ToString::to_string)
        .collect()
}

fn owned(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

/// A `const` list one of whose files sits outside `permits.fs.read` is
/// refused at check, with the finding of that file written as a literal.
#[test]
fn a_const_list_naming_a_file_outside_the_read_grant_is_refused() {
    let head = format!("const: {{ files: ['./data/a.txt', './notes/b.txt'] }}\n{READ_DATA}");
    let wf = reading(&head, "items: '${{ const.files }}'", "${{ item }}");
    let found = scan_escapes(&wf);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!((found[0].task.as_str(), found[0].category), ("each", "fs"));
    assert!(!found[0].undeclared, "a declared block");
    assert!(!found[0].floor);
    assert_eq!(
        found,
        as_literals("nika:read", READ_DATA, &["./notes/b.txt"])
    );
    assert_eq!(codes(&wf), ["NIKA-SEC-004"]);
}

/// The same list inside the grant is clean, and the inference lists each
/// file with no note: its block, pasted, holds the run.
#[test]
fn a_const_list_inside_the_read_grant_is_clean_and_inferred_path_by_path() {
    let files = "const: { files: ['./data/b.txt', './data/a.txt'] }\n";
    let fan = "items: '${{ const.files }}'";
    let wf = reading(&format!("{files}{READ_DATA}"), fan, "${{ item }}");
    assert_eq!(scan_escapes(&wf), Vec::<CapabilityEscape>::new());
    assert_eq!(codes(&wf), Vec::<String>::new());

    let inferred = crate::permits_infer::infer(&wf);
    assert_eq!(inferred.notes, Vec::<String>::new());
    assert!(!inferred.partial.fs, "every path is known");
    let read = inferred.permits.fs.map(|fs| fs.read);
    assert_eq!(read, Some(owned(&["./data/a.txt", "./data/b.txt"])));

    // The round trip: the inferred entries, declared, admit every element.
    let exact =
        "permits:\n  tools: ['nika:read']\n  fs: { read: ['./data/a.txt', './data/b.txt'] }\n";
    let pasted = reading(&format!("{files}{exact}"), fan, "${{ item }}");
    assert_eq!(scan_escapes(&pasted), Vec::<CapabilityEscape>::new());
}

/// A literal `items:` list is known the same way.
#[test]
fn a_literal_items_list_outside_the_read_grant_is_refused() {
    let wf = reading(
        READ_DATA,
        "items: ['./data/a.txt', './other/b.txt']",
        "${{ item }}",
    );
    let found = scan_escapes(&wf);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(
        found,
        as_literals("nika:read", READ_DATA, &["./other/b.txt"])
    );
    assert_eq!(codes(&wf), ["NIKA-SEC-004"]);

    // An element may be one whole string constant.
    let head = format!("const: {{ other: './other/b.txt' }}\n{READ_DATA}");
    let through_const = reading(
        &head,
        "items: ['./data/a.txt', '${{ const.other }}']",
        "${{ item }}",
    );
    assert_eq!(scan_escapes(&through_const), found);
}

/// With no `permits:` block a known element escapes the zero boundary like
/// a literal path. The sentence names no path while it stays in the
/// workspace, so those elements share one finding; a path that leaves the
/// workspace is named, and has its own.
#[test]
fn with_no_permits_block_a_known_item_escapes_the_zero_boundary() {
    let wf = reading(
        "const: { files: ['./data/a.txt', './notes/b.txt'] }\n",
        "items: '${{ const.files }}'",
        "${{ item }}",
    );
    let found = scan_escapes(&wf);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!((found[0].task.as_str(), found[0].category), ("each", "fs"));
    assert!(found[0].undeclared, "absent block = zero authority");
    assert_eq!(found, as_literals("nika:read", "", &["./data/a.txt"]));
    assert_eq!(codes(&wf), ["NIKA-AUTH-006"]);

    let leaving = reading(
        "",
        "items: ['./data/a.txt', '/srv/one.txt', './notes/b.txt', '/srv/two.txt']",
        "${{ item }}",
    );
    assert_eq!(
        scan_escapes(&leaving),
        as_literals(
            "nika:read",
            "",
            &["./data/a.txt", "/srv/one.txt", "/srv/two.txt"]
        )
    );
}

/// Two elements that name one file are one finding; two files outside the
/// grant are two, in the order written.
#[test]
fn each_distinct_value_outside_the_grant_is_one_finding() {
    let wf = reading(
        READ_DATA,
        "items: ['./notes/b.txt', './data/a.txt', './notes/b.txt', './other/c.txt']",
        "${{ item }}",
    );
    let found = scan_escapes(&wf);
    assert_eq!(found.len(), 2, "{found:?}");
    assert_eq!(
        found,
        as_literals("nika:read", READ_DATA, &["./notes/b.txt", "./other/c.txt"])
    );
    assert_eq!(codes(&wf), ["NIKA-SEC-004", "NIKA-SEC-004"]);
}

/// The six file builtins judge a known element as they judge a literal: the
/// path for `nika:read`, `nika:grep`, `nika:write`, `nika:remove_file` and
/// `nika:edit` (a read and a write), the root it walks for `nika:glob`.
#[test]
fn every_file_builtin_judges_a_known_element_like_a_literal() {
    let head = "permits:\n  tools: ['nika:read', 'nika:grep', 'nika:glob', 'nika:write', \
                'nika:remove_file', 'nika:edit']\n  \
                fs: { read: ['./data/**'], write: ['./data/**'] }\n";
    for (tool, inside, outside, refusals) in [
        ("nika:read", "./data/a.txt", "./notes/b.txt", 1),
        ("nika:grep", "./data/a.txt", "./notes/b.txt", 1),
        ("nika:glob", "./data/*.txt", "./notes/*.md", 1),
        ("nika:write", "./data/a.txt", "./notes/b.txt", 1),
        ("nika:remove_file", "./data/a.txt", "./notes/b.txt", 1),
        ("nika:edit", "./data/a.txt", "./notes/b.txt", 2),
    ] {
        assert!(as_literals(tool, head, &[inside]).is_empty(), "{tool}");
        let outside_alone = as_literals(tool, head, &[outside]);
        assert_eq!(outside_alone.len(), refusals, "{tool}: {outside_alone:?}");
        let fan = format!("items: ['{inside}', '{outside}', '{outside}']");
        assert_eq!(
            scan_escapes(&calling(tool, head, &fan, "${{ item }}")),
            as_literals(tool, head, &[inside, outside]),
            "{tool}"
        );
    }
}

/// What is not known before the run stays the run's: nothing is refused at
/// check under a declared block, and the inference says the path is dynamic.
#[test]
fn a_shape_that_is_not_known_before_the_run_is_left_to_the_run() {
    let files = "const: { files: ['./notes/b.txt'], dir: './notes' }\n";
    let over_files = "items: '${{ const.files }}'";
    for (label, head, block, path) in [
        ("text around the island", files, over_files, "./${{ item }}"),
        (
            "the item's field",
            "",
            "items: [{ path: './notes/b.txt' }]",
            "${{ item.path }}",
        ),
        (
            "a collection a caller supplies",
            "inputs: { files: { type: { array: string }, default: ['./notes/b.txt'] } }\n",
            "items: '${{ inputs.files }}'",
            "${{ item }}",
        ),
        (
            "an element with text around its constant",
            files,
            "items: ['${{ const.dir }}/b.txt']",
            "${{ item }}",
        ),
        (
            "a collection longer than its cap",
            "const: { files: ['./notes/b.txt', './notes/c.txt'], dir: './notes' }\n",
            "items: '${{ const.files }}', max_items: 1",
            "${{ item }}",
        ),
    ] {
        let wf = reading(&format!("{head}{READ_DATA}"), block, path);
        assert_eq!(scan_escapes(&wf), Vec::<CapabilityEscape>::new(), "{label}");
        let inferred = crate::permits_infer::infer(&wf);
        assert_eq!(inferred.notes, [DYNAMIC_PATH], "{label}");
        assert!(inferred.partial.fs, "{label}");
    }
}

/// The item carried through a `with:` binding is not the whole `${{ item }}`.
#[test]
fn an_item_carried_through_a_with_binding_is_left_to_the_run() {
    let yaml = [
        "nika: known\nconst: { files: ['./notes/b.txt'] }\n",
        READ_DATA,
        "tasks:\n  each:\n    with: { file: '${{ item }}' }\n    \
         for_each: { items: '${{ const.files }}' }\n    \
         invoke: { tool: 'nika:read', args: { path: '${{ with.file }}' } }\n",
    ]
    .concat();
    let wf = parse(&yaml, FileId::new(0), ParseMode::Strict).expect("fixture");
    assert_eq!(scan_escapes(&wf), Vec::<CapabilityEscape>::new());
    assert_eq!(crate::permits_infer::infer(&wf).notes, [DYNAMIC_PATH]);
}

/// An element that leaves the workspace is noted and never written into the
/// block; the elements after it are still listed.
#[test]
fn the_inference_never_writes_a_known_element_that_leaves_the_workspace() {
    let wf = reading("", "items: ['/srv/one.txt', './data/a.txt']", "${{ item }}");
    let inferred = crate::permits_infer::infer(&wf);
    assert_eq!(inferred.notes.len(), 1, "{:?}", inferred.notes);
    assert!(
        inferred.notes[0].starts_with("task `each` reads or writes `/srv/one.txt` — that path"),
        "{:?}",
        inferred.notes
    );
    assert!(inferred.partial.fs);
    let read = inferred.permits.fs.map(|fs| fs.read);
    assert_eq!(read, Some(owned(&["./data/a.txt"])));
}

/// The five media writers judge a known element as they judge a literal: the
/// file an `out` names, the folder an `output_dir` names with what is under
/// it. The inference lists each one the same way.
#[test]
fn the_media_writers_judge_a_known_out_or_output_dir_like_a_literal() {
    let head = "permits:\n  tools: ['nika:chart', 'nika:image_fx', 'nika:image_compose', \
                'nika:image_generate', 'nika:tts_generate']\n  \
                fs: { write: ['./out/**'] }\n";
    // `under` is what an entry adds for a writer that fills a folder.
    for (tool, inside, outside, under) in [
        ("nika:chart", "./out/a.svg", "./tmp/b.svg", ""),
        ("nika:image_fx", "./out/a.png", "./tmp/b.png", ""),
        ("nika:image_compose", "./out/a.png", "./tmp/b.png", ""),
        ("nika:image_generate", "./out/a", "./tmp/b", "/**"),
        ("nika:tts_generate", "./out/a", "./tmp/b", "/**"),
    ] {
        let fan = format!("items: ['{inside}', '{outside}', '{outside}']");
        let found = scan_escapes(&calling(tool, head, &fan, "${{ item }}"));
        assert_eq!(found.len(), 1, "{tool}: {found:?}");
        assert_eq!(found, as_literals(tool, head, &[inside, outside]), "{tool}");

        let inferred = crate::permits_infer::infer(&calling(tool, "", &fan, "${{ item }}"));
        assert_eq!(inferred.notes, Vec::<String>::new(), "{tool}");
        assert!(!inferred.partial.fs, "{tool}");
        let write = inferred.permits.fs.map(|fs| fs.write);
        let entries = vec![format!("{inside}{under}"), format!("{outside}{under}")];
        assert_eq!(write, Some(entries), "{tool}");
    }
}

/// A chart compiled to Vega-Lite writes a second file beside each `out`.
/// Over a known list that sibling is judged beside each element, in the
/// order and the words of the same `out` written as a literal.
#[test]
fn a_chart_over_a_known_list_judges_the_sibling_of_each_out() {
    let tools = "permits:\n  tools: ['nika:chart']\n";
    let fan = "items: ['./out/a.svg', './out/b.svg']";
    let outs = ["./out/a.svg", "./out/b.svg"];

    // Each svg granted by name and no sibling: one finding per sibling.
    let svgs = format!("{tools}  fs: {{ write: ['./out/a.svg', './out/b.svg'] }}\n");
    let found = scan_escapes(&vega(&svgs, fan, "${{ item }}"));
    assert_eq!(found.len(), 2, "{found:?}");
    assert_eq!(
        found[0].detail,
        "`nika:chart` vega sibling `./out/a.vl.json` is outside permits.fs.write"
    );
    assert_eq!(found, vega_literals(&svgs, &outs));

    // No fs grant: the artifact then its sibling, element after element.
    let found = scan_escapes(&vega(tools, fan, "${{ item }}"));
    assert_eq!(found.len(), 4, "{found:?}");
    assert_eq!(found, vega_literals(tools, &outs));

    // The folder granted: both files of both elements are inside.
    let folder = format!("{tools}  fs: {{ write: ['./out/**'] }}\n");
    let clean = scan_escapes(&vega(&folder, fan, "${{ item }}"));
    assert_eq!(clean, Vec::<CapabilityEscape>::new());

    // An `out` behind one whole constant has its sibling judged the same way.
    let head =
        format!("const: {{ out: './out/a.svg' }}\n{tools}  fs: {{ write: ['./out/a.svg'] }}\n");
    let behind = scan_escapes(&vega(&head, "", "${{ const.out }}"));
    assert_eq!(behind.len(), 1, "{behind:?}");
    assert_eq!(behind, vega_literals(&head, &["./out/a.svg"]));
}

/// The inference lists both files of each known element and prints no note:
/// its block, pasted, holds every write of the run. An `out` it cannot pin,
/// or one that leaves the workspace, claims neither file.
#[test]
fn the_inference_lists_the_sibling_beside_each_known_out() {
    let fan = "items: ['./out/b.svg', './out/a.svg']";
    let inferred = crate::permits_infer::infer(&vega("", fan, "${{ item }}"));
    assert_eq!(inferred.notes, Vec::<String>::new());
    assert!(!inferred.partial.fs, "every path is known");
    let write = inferred.permits.fs.map(|fs| fs.write);
    let four = [
        "./out/a.svg",
        "./out/a.vl.json",
        "./out/b.svg",
        "./out/b.vl.json",
    ];
    assert_eq!(write, Some(owned(&four)));

    let exact = "permits:\n  tools: ['nika:chart']\n  fs: { write: ['./out/a.svg', \
                 './out/a.vl.json', './out/b.svg', './out/b.vl.json'] }\n";
    let pasted = scan_escapes(&vega(exact, fan, "${{ item }}"));
    assert_eq!(pasted, Vec::<CapabilityEscape>::new());

    let unknown = crate::permits_infer::infer(&vega("", fan, "./${{ item }}"));
    assert_eq!(unknown.notes, [DYNAMIC_PATH]);
    assert!(unknown.partial.fs);
    assert_eq!(unknown.permits.fs.map(|fs| fs.write), None);

    // An `out` that leaves the workspace is noted once, and neither of its
    // files is written into the block.
    let leaving = crate::permits_infer::infer(&vega("", "", "/srv/c.svg"));
    assert_eq!(leaving.notes.len(), 1, "{:?}", leaving.notes);
    assert!(leaving.partial.fs);
    assert_eq!(leaving.permits.fs.map(|fs| fs.write), None);
}

/// A fan that recovers a failed iteration, or that runs only when a gate
/// holds, is judged like the same task naming the file as a literal: the
/// element outside the grant is refused at check, whatever a run would have
/// made of it.
#[test]
fn a_fan_that_recovers_or_is_gated_is_refused_at_check_like_a_literal() {
    let fan = "    for_each: { items: ['./data/a.txt', './notes/b.txt'] }\n";
    let read = |head: &str, lines: &str, path: &str| {
        task("nika:read", head, lines, &naming("nika:read", path))
    };

    let recover = "    on_error:\n      recover: null\n";
    let recovering = read(READ_DATA, &format!("{fan}{recover}"), "${{ item }}");
    let found = scan_escapes(&recovering);
    assert_eq!(found.len(), 1, "{found:?}");
    let literal = read(READ_DATA, recover, "./notes/b.txt");
    assert_eq!(found, scan_escapes(&literal));
    assert_eq!(codes(&recovering), ["NIKA-SEC-004"]);

    let head = format!("inputs:\n  go: {{ type: bool, default: false }}\n{READ_DATA}");
    let gate = "    when: \"${{ inputs.go == true }}\"\n";
    let gated = read(&head, &format!("{gate}{fan}"), "${{ item }}");
    let found = scan_escapes(&gated);
    assert_eq!(found.len(), 1, "{found:?}");
    let literal = read(&head, gate, "./notes/b.txt");
    assert_eq!(found, scan_escapes(&literal));
    assert_eq!(codes(&gated), ["NIKA-SEC-004"]);
}

/// The graph's per-task projection is handed one task and never the file:
/// it lists each element of a literal `items:` list, and it cannot see a
/// `const:` block, so the same list behind a constant projects no path,
/// like a path behind a constant.
#[test]
fn the_task_projection_lists_a_literal_list_and_sees_no_constant() {
    let projected = |wf: &RawWorkflow| crate::permits_infer::task_permits(&wf.tasks[0].value);

    let fan = "items: ['./data/b.txt', './data/a.txt']";
    let literal = reading("", fan, "${{ item }}");
    assert_eq!(
        projected(&literal),
        [
            "fs.read: ./data/a.txt",
            "fs.read: ./data/b.txt",
            "tool: nika:read"
        ]
    );

    let consts = "const: { files: ['./data/b.txt', './data/a.txt'], one: './data/a.txt' }\n";
    let behind = reading(consts, "items: '${{ const.files }}'", "${{ item }}");
    assert_eq!(projected(&behind), ["tool: nika:read"]);
    let path_behind = reading(consts, "", "${{ const.one }}");
    assert_eq!(projected(&path_behind), ["tool: nika:read"]);
}
