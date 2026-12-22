// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a task of an author's workflow acts on and where, in the words of a question: the path, the
//! address or the recipient it states, the files a list it goes through was made of, its command or
//! its tool, and, when it states none, what its permits let it reach. Never the name of a task,
//! which says nothing to the person asked, and never a secret.

use serde_json::Value;

use super::gate::{inner, leaves};

/// The arguments that say where a tool acts.
const STATED: [&str; 8] = [
    "path",
    "url",
    "target",
    "to",
    "channel",
    "recipient",
    "recipients",
    "email",
];

/// What `task` removes, after « removes ».
pub(super) fn removed(doc: &Value, task: &str) -> String {
    said(doc, task, "", "what the workflow does not name")
}

/// Where `task` sends and with what, after « sends ».
pub(super) fn sent(doc: &Value, task: &str) -> String {
    said(doc, task, "to ", "to an address the workflow does not name")
}

/// The words of a question about several acts: each said once, and never more than three.
pub(super) fn joined(said: Vec<String>) -> String {
    let mut acts: Vec<String> = Vec::new();
    for act in said {
        if !acts.contains(&act) {
            acts.push(act);
        }
    }
    if acts.len() > 3 {
        let more = acts.len() - 2;
        acts.truncate(2);
        acts.push(format!("{more} more"));
    }
    match acts.pop() {
        Some(last) if !acts.is_empty() => format!("{} and {last}", acts.join(", ")),
        last => last.unwrap_or_default(),
    }
}

/// The places `task` states, `to` before each, else what the workflow lets it reach, else
/// `nowhere`; and its command, its server's tool or its agent beside them.
fn said(doc: &Value, task: &str, to: &str, nowhere: &str) -> String {
    let node = &doc["tasks"][task];
    let args = &node["invoke"]["args"];
    let tool = node["invoke"]["tool"].as_str().unwrap_or_default();
    let stated = |key: &&&str| !(tool == "nika:notify" && **key == "channel");
    let mut places: Vec<String> = (STATED.iter().filter(stated))
        .flat_map(|key| leaves(&args[*key]))
        .flat_map(|text| read(doc, node, &text, 0))
        .collect();
    let with = means(doc, node);
    let known = tool.starts_with("mcp:") || node.get("exec").is_some();
    if places.is_empty() && !known {
        let files = to.is_empty() && tool != "nika:fetch";
        let permits = &doc["permits"];
        let reached = if files {
            &permits["fs"]["write"]
        } else {
            &permits["net"]["http"]
        };
        places = leaves(reached);
    }
    let named = |place: &String| {
        let files = if place.contains('*') { "files of " } else { "" };
        format!("{to}{files}`{place}`")
    };
    let mut said = vec![joined(places.iter().map(named).collect())];
    said.extend(with);
    said.retain(|part| !part.is_empty());
    if said.is_empty() {
        return nowhere.to_owned();
    }
    said.join(" ")
}

/// What a task acts with when that is no builtin: its command, its server's tool, an agent.
fn means(doc: &Value, node: &Value) -> Option<String> {
    let command = leaves(&node["exec"]["command"]).join(" ");
    let tool = node["invoke"]["tool"].as_str();
    if !command.is_empty() {
        // A script says less in a question than the program that runs it.
        let short = command.len() <= 80 && !command.contains('\n');
        let program = command.split_whitespace().next().unwrap_or_default();
        let shown = if short { &command } else { program };
        return Some(format!("with `{}`", filled(doc, shown)));
    }
    if node.get("agent").is_some() {
        return Some("with an agent".to_owned());
    }
    tool.filter(|tool| tool.starts_with("mcp:"))
        .map(|tool| format!("with `{tool}`"))
}

/// The places `text` names, read through the constants, the bindings and the loops it goes by: a
/// list made from the files of a folder names that folder's pattern. What only a run knows is
/// none, and so is a list made of anything else than file names.
fn read(doc: &Value, node: &Value, text: &str, depth: usize) -> Vec<String> {
    let path = |c: char| c.is_alphanumeric() || "._[]'\"".contains(c);
    let Some(expression) = inner(text).map(str::trim) else {
        let stated = filled(doc, text);
        let says = stated.chars().any(char::is_alphanumeric);
        return says.then_some(stated).into_iter().collect();
    };
    if depth > 12 || !expression.chars().all(path) {
        return Vec::new();
    }
    let through = |value: &Value, node: &Value| -> Vec<String> {
        (leaves(value).iter())
            .flat_map(|text| read(doc, node, text, depth + 1))
            .collect()
    };
    let mut names = expression.split(|c: char| !c.is_alphanumeric() && c != '_');
    let (root, name) = (names.next(), names.next().unwrap_or_default());
    match root {
        Some("const") => through(&doc["const"][name], node),
        Some("with") => through(&node["with"][name], node),
        Some("item") => through(looped(node), node),
        Some("tasks") => {
            let made = &doc["tasks"][name];
            let args = &made["invoke"]["args"];
            match made["invoke"]["tool"].as_str() {
                Some("nika:glob") => through(&args["pattern"], made),
                Some("nika:jq") => (leaves(&args["input"]).iter())
                    .filter(|text| inner(text).is_some())
                    .flat_map(|text| read(doc, made, text, depth + 1))
                    .collect(),
                _ => Vec::new(),
            }
        }
        _ => Vec::new(),
    }
}

/// What a task goes through, item by item.
fn looped(node: &Value) -> &Value {
    let each = &node["for_each"];
    each.get("items").unwrap_or(each)
}

/// `text` with its constants written in, and `…` for what only a run knows.
fn filled(doc: &Value, text: &str) -> String {
    let mut out = String::new();
    for (at, part) in text.split("${{").enumerate() {
        match part.split_once("}}").filter(|_| at > 0) {
            Some((expression, rest)) => {
                let name = expression.trim().strip_prefix("const.");
                let value = name.and_then(|name| doc["const"][name].as_str());
                let plain = value.filter(|value| !value.contains("${{"));
                out.push_str(plain.unwrap_or("…"));
                out.push_str(rest);
            }
            None => out.push_str(part),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{joined, removed, sent};
    use serde_json::{Value, json};

    /// A workflow that lists a folder, keeps some of its files, and does `node`.
    fn doc(node: &Value) -> Value {
        json!({"const": {"old": "./in/old.txt", "folder": "./in/scratch/*", "team": "#team",
                "hook": "https://hooks.acme.test/x"},
            "permits": {"fs": {"write": ["./in/scratch/**"]}, "net": {"http": ["api.acme.test"]}},
            "tasks": {
                "files": {"invoke": {"tool": "nika:glob", "args": {"pattern": "${{ const.folder }}"}}},
                "texts": {"with": {"paths": "${{ tasks.files.output }}"},
                    "for_each": {"items": "${{ with.paths }}"},
                    "invoke": {"tool": "nika:read", "args": {"path": "${{ item }}"}}},
                "empties": {"with": {"paths": "${{ tasks.files.output }}", "texts": "${{ tasks.texts.output }}"},
                    "invoke": {"tool": "nika:jq", "args": {"expression": ".paths",
                        "input": {"paths": "${{ with.paths }}", "texts": "${{ with.texts }}"}}}},
                "act": node}})
    }

    /// A removal is said by its path, the folder of its list, its address, its command or its
    /// tool; by what the workflow lets it reach when only a run knows more.
    #[test]
    fn a_removal_is_said_by_what_it_removes() {
        let file = |args: Value, with: &str| {
            json!({"with": {"list": with}, "for_each": {"items": "${{ with.list }}"},
                "invoke": {"tool": "nika:remove_file", "args": args}})
        };
        let item = json!({"path": "${{ item }}"});
        for (node, said) in [
            (
                json!({"invoke": {"tool": "nika:remove_file", "args": {"path": "./in/a.txt"}}}),
                "`./in/a.txt`",
            ),
            (
                json!({"invoke": {"tool": "nika:remove_file", "args": {"path": "${{ const.old }}"}}}),
                "`./in/old.txt`",
            ),
            (
                file(item.clone(), "${{ tasks.empties.output.paths }}"),
                "files of `./in/scratch/*`",
            ),
            (
                file(item, "${{ tasks.texts.output }}"),
                "files of `./in/scratch/**`",
            ),
            (file(json!({"path": "./in/${{ item }}"}), "x"), "`./in/…`"),
            (
                json!({"invoke": {"tool": "nika:fetch", "args": {"method": "DELETE",
                "url": "https://api.acme.test/c/${{ item }}?k=${{ secrets.K }}"}}}),
                "`https://api.acme.test/c/…?k=…`",
            ),
            (
                json!({"exec": {"command": ["rm", "-rf", "./in/old"]}}),
                "with `rm -rf ./in/old`",
            ),
            (
                json!({"exec": {"command": ["sh", "-c", "cd ./in\nrm old.txt"]}}),
                "with `sh`",
            ),
            (
                json!({"invoke": {"tool": "mcp:crm/delete_customer", "args": {"id": 4}}}),
                "with `mcp:crm/delete_customer`",
            ),
            (
                json!({"agent": {"prompt": "Clean up.", "tools": ["nika:remove_file"]}}),
                "files of `./in/scratch/**` with an agent",
            ),
        ] {
            assert_eq!(removed(&doc(&node), "act"), said);
        }
    }

    /// A send is said by where it goes: an address, a channel, a person, or the hosts it may reach.
    #[test]
    fn a_send_is_said_by_where_it_goes() {
        for (node, said) in [
            (
                json!({"invoke": {"tool": "nika:fetch", "args": {"method": "POST", "url": "${{ const.hook }}"}}}),
                "to `https://hooks.acme.test/x`",
            ),
            (
                json!({"invoke": {"tool": "nika:notify", "args": {"channel": "webhook", "target": "${{ secrets.HOOK }}"}}}),
                "to `api.acme.test`",
            ),
            (
                json!({"invoke": {"tool": "mcp:slack/post_message", "args": {"channel": "${{ const.team }}", "text": "Hello"}}}),
                "to `#team` with `mcp:slack/post_message`",
            ),
            (
                json!({"invoke": {"tool": "mcp:mail/send", "args": {"to": ["a@acme.test", "b@acme.test"]}}}),
                "to `a@acme.test` and to `b@acme.test` with `mcp:mail/send`",
            ),
            (
                json!({"invoke": {"tool": "mcp:desk/create_ticket", "args": {"title": "Hello"}}}),
                "with `mcp:desk/create_ticket`",
            ),
        ] {
            assert_eq!(sent(&doc(&node), "act"), said);
        }
        let nowhere = json!({"tasks": {"act": {"invoke": {"tool": "nika:notify"}}}});
        assert_eq!(
            sent(&nowhere, "act"),
            "to an address the workflow does not name"
        );
    }

    /// One place is said once, and many are counted.
    #[test]
    fn several_acts_are_said_in_one_question() {
        let said = |places: &[&str]| joined(places.iter().map(|&place| place.to_owned()).collect());
        assert_eq!(said(&["to `a`", "to `a`"]), "to `a`");
        assert_eq!(
            said(&["to `a`", "to `b`", "to `c`"]),
            "to `a`, to `b` and to `c`"
        );
        assert_eq!(
            said(&["to `a`", "to `b`", "to `c`", "to `d`"]),
            "to `a`, to `b` and 2 more"
        );
    }
}
