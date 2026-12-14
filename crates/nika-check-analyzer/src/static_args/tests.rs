// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a check knows before the run: the elements of a `for_each`
//! collection ([`known_items`]) and the paths an argument can name
//! ([`judgeable_paths`]). A value known before the run is judged like a
//! literal; every other shape answers `None` and stays the run's.

use super::*;
use nika_schema::parser::{ParseMode, parse};
use nika_schema::raw::RawAction;
use nika_schema::source::FileId;

/// A one-task file: `head` holds the blocks before `tasks:` (each ending in a
/// newline), `block` the inside of the task's `for_each:` block, `path` the
/// `path` its `nika:read` is given. Every fixture names the judged task `each`.
fn fan(head: &str, block: &str, path: &str) -> String {
    format!(
        "nika: known\n{head}tasks:\n  each:\n    for_each: {{ {block} }}\n    \
         invoke: {{ tool: 'nika:read', args: {{ path: '{path}' }} }}\n"
    )
}

fn parsed(yaml: &str) -> RawWorkflow {
    parse(yaml, FileId::new(0), ParseMode::Strict).expect("fixture parses")
}

/// The task a fixture names `each`.
fn each(wf: &RawWorkflow) -> &RawTask {
    wf.tasks
        .iter()
        .map(|task| &task.value)
        .find(|task| task.id.value == "each")
        .expect("the fixture names its task `each`")
}

/// [`known_items`] of the task `each` of `yaml`.
fn items_of(yaml: &str) -> Option<Vec<String>> {
    let wf = parsed(yaml);
    known_items(&ConstStrings::of(&wf), each(&wf))
}

/// [`judgeable_paths`] of `args.<key>` in the task `each` of `yaml`, an invoke.
fn paths_of(yaml: &str, key: &str, walk_root: bool) -> Option<Vec<String>> {
    let wf = parsed(yaml);
    let task = each(&wf);
    let RawAction::Invoke(invoke) = &task.action else {
        panic!("the task `each` of the fixture is an invoke");
    };
    judgeable_paths(&ConstStrings::of(&wf), task, invoke, key, walk_root)
}

fn owned(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

const FILES: &str = "const: { files: ['./data/a.txt', './notes/b.txt'] }\n";
const OVER_FILES: &str = "items: '${{ const.files }}'";

#[test]
fn a_literal_list_of_strings_is_known_in_the_order_written() {
    assert_eq!(
        items_of(&fan(
            "",
            "items: ['./b.txt', './a.txt', './b.txt']",
            "${{ item }}"
        )),
        Some(owned(&["./b.txt", "./a.txt", "./b.txt"]))
    );
}

#[test]
fn a_const_array_of_strings_is_known() {
    assert_eq!(
        items_of(&fan(FILES, OVER_FILES, "${{ item }}")),
        Some(owned(&["./data/a.txt", "./notes/b.txt"]))
    );
    // A typed constant carries the same array in `value:`.
    assert_eq!(
        items_of(&fan(
            "const: { files: { type: { array: string }, value: ['./data/a.txt'] } }\n",
            OVER_FILES,
            "${{ item }}"
        )),
        Some(owned(&["./data/a.txt"]))
    );
}

#[test]
fn a_list_of_whole_const_islands_is_known_by_their_values() {
    assert_eq!(
        items_of(&fan(
            "const: { first: './data/a.txt', last: './data/z.txt' }\n",
            "items: ['${{ const.first }}', './data/m.txt', '${{ const.last }}']",
            "${{ item }}"
        )),
        Some(owned(&["./data/a.txt", "./data/m.txt", "./data/z.txt"]))
    );
}

#[test]
fn a_collection_a_caller_or_a_task_supplies_is_not_known() {
    // `inputs.*`, even with a default: the caller can replace it.
    assert_eq!(
        items_of(&fan(
            "inputs: { files: { type: { array: string }, default: ['./data/a.txt'] } }\n",
            "items: '${{ inputs.files }}'",
            "${{ item }}"
        )),
        None
    );
    // A task output, carried by a `with:` binding.
    assert_eq!(
        items_of(
            "nika: known\ntasks:\n  plan:\n    exec: { command: ['ls', './data'] }\n  \
             each:\n    with: { files: '${{ tasks.plan.output }}' }\n    \
             for_each: { items: '${{ with.files }}' }\n    \
             invoke: { tool: 'nika:read', args: { path: '${{ item }}' } }\n"
        ),
        None
    );
    // No `for_each` at all.
    assert_eq!(
        items_of(
            "nika: known\ntasks:\n  each:\n    \
             invoke: { tool: 'nika:read', args: { path: './data/a.txt' } }\n"
        ),
        None
    );
}

#[test]
fn a_list_with_one_element_of_another_form_is_not_known() {
    let head =
        "const: { dir: './data' }\ninputs: { extra: { type: string, default: './x.txt' } }\n";
    for items in [
        // not a string
        "items: ['./data/a.txt', 2]",
        // text around the island
        "items: ['./data/a.txt', '${{ const.dir }}/b.txt']",
        // an input, which a caller can replace
        "items: ['./data/a.txt', '${{ inputs.extra }}']",
    ] {
        assert_eq!(items_of(&fan(head, items, "${{ item }}")), None, "{items}");
    }
}

#[test]
fn a_const_that_is_not_an_array_of_plain_strings_is_not_a_known_collection() {
    // A string, and an array holding a number.
    for head in [
        "const: { files: './data/a.txt' }\n",
        "const: { files: ['./data/a.txt', 3] }\n",
    ] {
        assert_eq!(
            items_of(&fan(head, OVER_FILES, "${{ item }}")),
            None,
            "{head}"
        );
    }
    // An array one of whose strings holds a `${{` is not kept at all.
    assert!(ConstValue::of(&serde_json::json!(["./data/a.txt", "${{ inputs.f }}"])).is_none());
    assert!(matches!(
        ConstValue::of(&serde_json::json!(["./data/a.txt", "./data/b.txt"])),
        Some(ConstValue::Texts(texts)) if texts == ["./data/a.txt", "./data/b.txt"]
    ));
}

#[test]
fn a_collection_longer_than_max_items_is_left_to_the_run() {
    let capped = |cap: u32| {
        items_of(&fan(
            FILES,
            &format!("{OVER_FILES}, max_items: {cap}"),
            "${{ item }}",
        ))
    };
    assert_eq!(capped(1), None);
    assert_eq!(capped(2), Some(owned(&["./data/a.txt", "./notes/b.txt"])));
}

#[test]
fn a_literal_or_a_whole_const_names_one_path() {
    let one = |head: &str, path: &str| {
        paths_of(
            &format!(
                "nika: known\n{head}tasks:\n  each:\n    \
                 invoke: {{ tool: 'nika:read', args: {{ path: '{path}' }} }}\n"
            ),
            "path",
            false,
        )
    };
    assert_eq!(one("", "./data/a.txt"), Some(owned(&["./data/a.txt"])));
    assert_eq!(
        one("const: { src: './data/a.txt' }\n", "${{ const.src }}"),
        Some(owned(&["./data/a.txt"]))
    );
    // A const array is a collection, never one path.
    assert_eq!(one(FILES, "${{ const.files }}"), None);
    // `${{ item }}` outside a `for_each` task names nothing known.
    assert_eq!(one(FILES, "${{ item }}"), None);
}

#[test]
fn a_whole_item_names_each_known_element_once() {
    let items = "items: ['./data/a.txt', './notes/b.txt', './data/a.txt']";
    assert_eq!(
        paths_of(&fan("", items, "${{ item }}"), "path", false),
        Some(owned(&["./data/a.txt", "./notes/b.txt"]))
    );
    // The island may be written without its inner spaces.
    assert_eq!(
        paths_of(&fan("", items, "${{item}}"), "path", false),
        Some(owned(&["./data/a.txt", "./notes/b.txt"]))
    );
    assert_eq!(
        paths_of(&fan(FILES, OVER_FILES, "${{ item }}"), "path", false),
        Some(owned(&["./data/a.txt", "./notes/b.txt"]))
    );
}

#[test]
fn a_glob_pattern_is_judged_by_the_root_it_walks() {
    let yaml = "nika: known\ntasks:\n  each:\n    \
                for_each: { items: ['./src/**/*.rs', './src/*.md', './docs/**'] }\n    \
                invoke: { tool: 'nika:glob', args: { pattern: '${{ item }}' } }\n";
    assert_eq!(
        paths_of(yaml, "pattern", true),
        Some(owned(&["./src", "./docs"]))
    );
    assert_eq!(
        paths_of(yaml, "pattern", false),
        Some(owned(&["./src/**/*.rs", "./src/*.md", "./docs/**"]))
    );
}

#[test]
fn an_item_that_is_not_the_whole_argument_is_not_judged() {
    for path in [
        // text around the island
        "./data/${{ item }}",
        "${{ item }}.txt",
        " ${{ item }}",
        // a field of the item
        "${{ item.path }}",
        // the index
        "${{ index }}",
    ] {
        assert_eq!(
            paths_of(&fan(FILES, OVER_FILES, path), "path", false),
            None,
            "{path}"
        );
    }
}

#[test]
fn an_item_carried_through_a_with_binding_is_not_judged() {
    assert_eq!(
        paths_of(
            "nika: known\nconst: { files: ['./data/a.txt'] }\ntasks:\n  each:\n    \
             with: { file: '${{ item }}' }\n    \
             for_each: { items: '${{ const.files }}' }\n    \
             invoke: { tool: 'nika:read', args: { path: '${{ with.file }}' } }\n",
            "path",
            false
        ),
        None
    );
}

#[test]
fn a_collection_that_is_not_known_names_no_path() {
    // From `inputs.*`, default or not.
    assert_eq!(
        paths_of(
            &fan(
                "inputs: { files: { type: { array: string }, default: ['./data/a.txt'] } }\n",
                "items: '${{ inputs.files }}'",
                "${{ item }}"
            ),
            "path",
            false
        ),
        None
    );
    // Known, with no element: the run skips the task and nothing is named.
    let empty = fan("const: { files: [] }\n", OVER_FILES, "${{ item }}");
    assert_eq!(items_of(&empty), Some(Vec::new()));
    assert_eq!(paths_of(&empty, "path", false), None);
}
