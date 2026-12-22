// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A `delete` of files on this machine is carried by `nika:remove_file`, the one builtin that
//! removes a file: a candidate that lists a folder, asks, then removes what it found was refused
//! as dropping the delete it carries. The removal answers for files of this machine and nothing
//! else: a delete the request places elsewhere still needs a call that leaves the machine, and
//! an approval the request states gates the removal as it gates every other effect.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use nika_compile_fidelity::fidelity::{
    Diagnostic, laws, ungated_removals, ungated_sends, unheeded,
};
use nika_compile_reader::lexicon;
use serde_json::{Value, json};

const GATED: &str = "Find the empty files in ./in/scratch and delete them after I say yes.";
const FREE: &str = "Find the empty files in ./in/scratch and delete them.";
const YES: &str = "${{ with.approved == true }}";

/// The candidate that lists the folder, keeps the empty files, asks, and removes each one: the
/// shape an author writes for these requests.
fn removing() -> Value {
    json!({"nika": "empty-scratch-files",
        "const": {"folder_glob": "./in/scratch/*"},
        "permits": {"tools": ["nika:glob", "nika:read", "nika:jq", "nika:prompt", "nika:remove_file"],
            "fs": {"read": ["./in/scratch/**"], "write": ["./in/scratch/**"]}},
        "tasks": {
            "files": {"invoke": {"tool": "nika:glob", "args": {"pattern": "${{ const.folder_glob }}"}}},
            "texts": {"with": {"paths": "${{ tasks.files.output }}"},
                "for_each": {"items": "${{ with.paths }}"},
                "invoke": {"tool": "nika:read", "args": {"path": "${{ item }}"}}},
            "empties": {"with": {"paths": "${{ tasks.files.output }}", "texts": "${{ tasks.texts.output }}"},
                "invoke": {"tool": "nika:jq", "args": {
                    "input": {"paths": "${{ with.paths }}", "texts": "${{ with.texts }}"},
                    "expression": "[.paths, .texts] | transpose | map(select(.[1] == \"\") | .[0]) | {paths: ., count: length}"}}},
            "review": {"with": {"list": "${{ tasks.empties.output.paths }}", "count": "${{ tasks.empties.output.count }}"},
                "when": "${{ with.count > 0 }}",
                "invoke": {"tool": "nika:prompt", "args": {"message": "Delete ${{ with.list }}?"}}},
            "remove": {"with": {"list": "${{ tasks.empties.output.paths }}", "approved": "${{ tasks.review.output }}"},
                "when": YES,
                "for_each": {"items": "${{ with.list }}"},
                "invoke": {"tool": "nika:remove_file", "args": {"path": "${{ item }}"}}}}})
}

/// The same candidate without the tasks `dropped`.
fn without(dropped: &[&str]) -> Value {
    let mut doc = removing();
    let tasks = doc["tasks"].as_object_mut().unwrap();
    for id in dropped {
        assert!(tasks.remove(*id).is_some(), "{id}");
    }
    doc
}

/// The candidate that removes without asking.
fn ungated() -> Value {
    let mut doc = without(&["review"]);
    let remove = doc["tasks"]["remove"].as_object_mut().unwrap();
    remove.remove("when");
    remove["with"] = json!({"list": "${{ tasks.empties.output.paths }}"});
    doc
}

/// Every law's findings on `doc`, under the plan the reader makes of `intent`.
fn judged(intent: &str, doc: &Value) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let plan = lexicon::read(intent).plan;
    laws(intent, &plan, doc, &[], &[], &[], &mut out);
    out
}

/// The dropped effects among them.
fn dropped(intent: &str, doc: &Value) -> Vec<String> {
    (judged(intent, doc).into_iter())
        .filter(|d| d.message.starts_with("DROPPED EFFECT"))
        .map(|d| d.message)
        .collect()
}

/// The right candidate is accepted by every law, whatever language names the files.
#[test]
fn a_removal_carries_the_delete_of_local_files() {
    for intent in [
        GATED,
        "In ./in/scratch/, find the empty files, show me the list, and delete them only after I say yes.",
        "In ./in/scratch/, find the empty files, then delete the empty files after I say yes.",
        "Delete the empty files in ./in/scratch after I say yes.",
        "Dans ./in/scratch/, trouve les fichiers vides, montre-moi la liste et supprime-les seulement après mon accord.",
        "Supprime les fichiers vides de ./in/scratch après mon accord.",
        // The verb the reader leaves unread, the approval it keeps: the removal is the final
        // action the person approves.
        "Trova i file vuoti in ./in/scratch ed eliminali solo dopo il mio ok.",
    ] {
        assert_eq!(judged(intent, &removing()), Vec::new(), "{intent}");
    }
    // A delete no one asked to approve needs no gate, and one an author adds is no fault.
    assert_eq!(judged(FREE, &ungated()), Vec::new());
    assert_eq!(judged(FREE, &removing()), Vec::new());
}

/// No task removes anything: the delete is dropped, and the refusal names what carries it.
#[test]
fn a_local_delete_no_task_carries_is_still_dropped() {
    let listed = without(&["remove"]);
    for intent in [GATED, FREE] {
        let said = dropped(intent, &listed);
        assert_eq!(said.len(), 1, "{intent}: {said:?}");
        assert!(said[0].contains("`delete`"), "{}", said[0]);
        assert!(said[0].contains("`nika:remove_file`"), "{}", said[0]);
        assert!(said[0].contains("no `mcp:` tool"), "{}", said[0]);
    }
    // Another effect never hears of a removal.
    let sent = dropped(
        "Read ./in/scratch/a.md and send it to ops@acme.test.",
        &listed,
    );
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(!sent[0].contains("remove_file"), "{}", sent[0]);
}

/// What the request deletes elsewhere, a removal on this machine never carries; the call that
/// leaves the machine still does.
#[test]
fn a_local_removal_never_carries_a_delete_elsewhere() {
    for intent in [
        "Read ./in/scratch/ids.csv and delete each customer from the CRM.",
        "Read the files in ./in/scratch/ and delete the matching records on our API.",
        "List the files in ./in/scratch/ and delete them from our S3 bucket after I say yes.",
        "Read ./in/scratch/ids.csv and delete each customer with a DELETE to https://api.acme.test/customers.",
        "Lis ./in/scratch/clients.csv et supprime les clients inactifs du CRM.",
        "List the closed issues of our tracker and delete them after I say yes.",
    ] {
        let said = dropped(intent, &removing());
        assert_eq!(said.len(), 1, "{intent}: {said:?}");
        assert!(said[0].contains("`delete`"), "{}", said[0]);
        assert!(said[0].contains("no local file"), "{}", said[0]);
        let mut remote = removing();
        remote["tasks"]["purge"] = json!({"invoke": {"tool": "nika:fetch",
            "args": {"url": "https://api.acme.test/customers", "method": "DELETE"}}});
        assert_eq!(dropped(intent, &remote), Vec::<String>::new(), "{intent}");
    }
    // Nor does it carry another effect the request states.
    let said = dropped(
        "Read ./in/scratch/a.md, send it to ops@acme.test, then delete ./in/scratch/a.md.",
        &removing(),
    );
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("`send`"), "{}", said[0]);
}

/// The approval the request states gates the removal, by its own law: no gate, a gate the
/// removal ignores, or one it only waits for is refused.
#[test]
fn a_removal_waits_for_the_approval_the_request_states() {
    let mut ignored = removing();
    let remove = ignored["tasks"]["remove"].as_object_mut().unwrap();
    remove.remove("when");
    remove["with"] = json!({"list": "${{ tasks.empties.output.paths }}"});
    let mut waited = ignored.clone();
    waited["tasks"]["remove"]["after"] = json!({"review": "success"});
    for (case, doc) in [
        ("none", ungated()),
        ("ignored", ignored),
        ("waited", waited),
    ] {
        let found = judged(GATED, &doc);
        assert!(!found.is_empty(), "{case}");
        assert!(found.iter().any(|d| d.kind == "gate"), "{case}: {found:?}");
        assert_eq!(dropped(GATED, &doc), Vec::<String>::new(), "{case}");
    }
}

/// What the laws say of a gate on `doc`.
fn gates(intent: &str, doc: &Value) -> Vec<String> {
    (judged(intent, doc).into_iter())
        .filter(|d| d.kind == "gate")
        .map(|d| d.message)
        .collect()
}

/// Wherever and however the request asks for a person's word, for this effect or another, the
/// words are not what holds the removal: a file that removes with no gate is named for the
/// compiler's question, and the one that asks passes every law with nothing left to ask.
#[test]
fn a_removal_with_no_gate_is_named_whatever_the_request_says() {
    assert_eq!(ungated_removals(&ungated()), ["remove"]);
    assert_eq!(ungated_removals(&removing()), Vec::<String>::new());
    for intent in [
        FREE,
        "Ask me first, then delete the empty files in ./in/scratch.",
        "Find the empty files in ./in/scratch and delete them, but ask me first.",
        "Delete the empty files in ./in/scratch once Marie says yes.",
        "Delete the empty files in ./in/scratch unless I object.",
        "Delete the empty files in ./in/scratch and show me how many were deleted.",
        "Validate each file of ./in/scratch, then delete the empty ones.",
        "Clean ./in/scratch: find the empty files and delete them, then tell me how many.",
        "Delete the empty files in ./in/scratch, no need to ask me.",
        "Trouve les fichiers vides de ./in/scratch et supprime-les, mais demande-moi d’abord.",
        "Supprime les fichiers vides de ./in/scratch après l’accord de Marie.",
        "Supprime les fichiers vides de ./in/scratch, puis dis-moi combien.",
    ] {
        assert_eq!(judged(intent, &removing()), Vec::new(), "{intent}");
        assert_eq!(gates(intent, &ungated()), Vec::<String>::new(), "{intent}");
    }
    let mut ignored = removing();
    let remove = ignored["tasks"]["remove"].as_object_mut().unwrap();
    remove.remove("when");
    assert_eq!(ungated_removals(&ignored), ["remove"]);
    ignored["tasks"]["remove"]["when"] = json!("${{ with.approved != false }}");
    assert_eq!(ungated_removals(&ignored), ["remove"]);
}

/// What runs after a removal a person approves waits for that person too: its gate is no
/// invention, and a gate over anything else still is.
#[test]
fn what_follows_a_gated_removal_is_no_invented_gate() {
    let intent =
        "Delete the empty files in ./in/scratch, then write the list to ./out/removed.json.";
    let written = |from: &str| {
        json!({"with": {"list": "${{ tasks.empties.output.paths }}", "done": format!("${{{{ tasks.{from}.output }}}}")},
            "when": "${{ with.done != null }}",
            "invoke": {"tool": "nika:write", "args": {"path": "./out/removed.json", "content": "${{ with.list }}"}}})
    };
    let mut doc = removing();
    doc["tasks"]["note"] = written("remove");
    assert_eq!(gates(intent, &doc), Vec::<String>::new());
    doc["tasks"]["note"] = written("review");
    let said = gates(intent, &doc);
    assert_eq!(said.len(), 1, "{said:#?}");
    assert!(said[0].contains("`note`"), "{}", said[0]);
}

/// Whatever removes is named: a `DELETE`, a server's tool, a command, an agent that holds one.
/// Held on the yes, none is.
#[test]
fn every_way_to_remove_is_named() {
    for removal in [
        json!({"invoke": {"tool": "nika:fetch", "args": {"url": "https://api.acme.test/c", "method": "DELETE"}}}),
        json!({"invoke": {"tool": "mcp:crm/delete_customer", "args": {}}}),
        json!({"exec": {"command": ["rm", "-rf", "./in/scratch/old"]}}),
        json!({"agent": {"prompt": "Clean up.", "tools": ["nika:read", "nika:remove_file"]}}),
    ] {
        let mut doc = without(&["remove"]);
        doc["tasks"]["purge"] = removal.clone();
        assert_eq!(ungated_removals(&doc), ["purge"], "{removal}");
        assert_eq!(ungated_sends(&doc), Vec::<String>::new(), "{removal}");
        doc["tasks"]["purge"]["with"] = json!({"approved": "${{ tasks.review.output }}"});
        doc["tasks"]["purge"]["when"] = json!(YES);
        assert_eq!(ungated_removals(&doc), Vec::<String>::new(), "{removal}");
    }
}

/// The candidate that reads a report, asks, then posts it.
fn posting() -> Value {
    json!({"nika": "report",
        "tasks": {
            "read": {"invoke": {"tool": "nika:read", "args": {"path": "./in/report.md"}}},
            "review": {"with": {"text": "${{ tasks.read.output }}"},
                "invoke": {"tool": "nika:prompt", "args": {"message": "Send? ${{ with.text }}"}}},
            "post": {"with": {"text": "${{ tasks.read.output }}", "approved": "${{ tasks.review.output }}"},
                "when": YES,
                "invoke": {"tool": "nika:fetch", "args": {"url": "https://hooks.acme.test/x",
                    "method": "POST", "body": "${{ with.text }}"}}}}})
}

/// A gate over a send is never an invention, whatever the request says and in any language; a
/// send with none is named for the compiler's question.
#[test]
fn a_gate_over_a_send_is_never_invented() {
    for intent in [
        "Read ./in/report.md and send it to https://hooks.acme.test/x.",
        "Read ./in/report.md, let me review it, then send it to https://hooks.acme.test/x.",
        "Lis ./in/report.md et envoie-le à https://hooks.acme.test/x.",
        "Lee ./in/report.md y envíalo a https://hooks.acme.test/x.",
        "Lies ./in/report.md und sende es an https://hooks.acme.test/x.",
    ] {
        assert_eq!(gates(intent, &posting()), Vec::<String>::new(), "{intent}");
    }
    assert_eq!(ungated_sends(&posting()), Vec::<String>::new());
    let mut free = posting();
    free["tasks"].as_object_mut().unwrap().remove("review");
    let post = free["tasks"]["post"].as_object_mut().unwrap();
    post.remove("when");
    post["with"] = json!({"text": "${{ tasks.read.output }}"});
    assert_eq!(ungated_sends(&free), ["post"]);
    let method = |doc: &mut Value, method: &str| {
        doc["tasks"]["post"]["invoke"]["args"]["method"] = json!(method);
    };
    for reads in ["GET", "head"] {
        method(&mut free, reads);
        assert_eq!(ungated_sends(&free), Vec::<String>::new(), "{reads}");
    }
}

/// An act beside a prompt that does not hold it is the author's to repair, whatever the request
/// says: nothing reads the answer, or the act runs after it without waiting for a yes. An act that
/// follows one a person approves stops with it, and is asked about on its own.
#[test]
fn an_act_that_does_not_heed_its_prompt_is_refused() {
    let plain = "Read ./in/report.md and send it to https://hooks.acme.test/x.";
    let post = |with: Value, when: Option<&str>, after: Value| {
        let mut doc = posting();
        let post = doc["tasks"]["post"].as_object_mut().unwrap();
        post["with"] = with;
        post.remove("when");
        if let Some(when) = when {
            post.insert("when".to_owned(), json!(when));
        }
        post.insert("after".to_owned(), after);
        doc
    };
    let text = json!({"text": "${{ tasks.read.output }}"});
    let bound =
        json!({"text": "${{ tasks.read.output }}", "approved": "${{ tasks.review.output }}"});
    let defaulted = |answer: bool| {
        let mut doc = posting();
        doc["tasks"]["review"]["invoke"]["args"]["default"] = json!(answer);
        doc
    };
    for (case, doc) in [
        ("unread", post(text.clone(), None, json!({}))),
        ("waited", post(text, None, json!({"review": "success"}))),
        (
            "a no passes",
            post(bound, Some("${{ with.approved != false }}"), json!({})),
        ),
        ("answers yes itself", defaulted(true)),
    ] {
        assert_eq!(unheeded(&doc), ["post"], "{case}");
        let said = gates(plain, &doc);
        assert_eq!(said.len(), 1, "{case}: {said:#?}");
        assert!(
            said[0].starts_with("APPROVAL ORDER") && said[0].contains("`post`"),
            "{case}"
        );
    }
    // One that says « no » with nobody there sends nothing without a yes.
    let refusing = defaulted(false);
    assert_eq!(ungated_sends(&refusing), Vec::<String>::new());
    assert_eq!(gates(plain, &refusing), Vec::<String>::new());
    let mut after = posting();
    after["tasks"]["remove"] = json!({"after": {"post": "success"},
        "invoke": {"tool": "nika:remove_file", "args": {"path": "./in/report.md"}}});
    assert_eq!(ungated_removals(&after), ["remove"]);
    assert_eq!(unheeded(&after), Vec::<String>::new());
    // A prompt that asks for a value, and whose value is read, is no approval.
    let mut named = posting();
    named["tasks"]["review"]["invoke"]["args"] = json!({"message": "Title?", "mode": "input"});
    named["tasks"]["post"]
        .as_object_mut()
        .unwrap()
        .remove("when");
    assert_eq!(ungated_sends(&named), ["post"]);
    assert_eq!(unheeded(&named), Vec::<String>::new());
}

/// Names of tools published servers serve: one that opens with a verb that reads only reads, and
/// every other acts, whatever it handles and whoever serves it.
#[test]
fn a_servers_tool_acts_unless_its_verb_reads() {
    let acts = |tool: &str| {
        let doc = json!({"tasks": {"call": {"invoke": {"tool": tool, "args": {}}}}});
        ungated_sends(&doc) == ["call"]
    };
    for tool in [
        "line/push_text_message",
        "line/push_flex_message",
        "slack/conversations_add_message",
        "slack/slack_post_message",
        "gitlab/create_issue_note",
        "gitlab/bulk_publish_draft_notes",
        "zendesk/create_ticket",
        "github/create_pull_request",
        "github/add_issue_comment",
        "google-calendar/create-event",
        "postmark/sendEmailWithTemplate",
        "mail/draft_email",
        "whatsapp/send_file",
        // A verb that reads joined to one that acts, and a read that is a thing.
        "mail/search_and_reply",
        "db/find_or_create",
        "files/search_replace",
        "mail/mark_read",
        "mail/send_read_receipt",
    ] {
        assert!(acts(&format!("mcp:{tool}")), "{tool}");
    }
    for tool in [
        "line/get_message_quota",
        "mail/search_emails",
        "mail/read_email",
        "gmail/gmail_find_email",
        "google-calendar/calendar_list_events",
        "postmark/searchOutboundMessages",
        "ms-365/list-mail-messages",
        "github/get_review_comments",
        "forum/getForumPost",
        "postgres/query",
    ] {
        assert!(!acts(&format!("mcp:{tool}")), "{tool}");
    }
}

/// An agent that holds a tool that acts may use it: it asks as the task that calls one does.
#[test]
fn an_agent_that_can_send_is_named() {
    let agent = |tools: Value| {
        let doc = json!({"tasks": {"help": {"agent": {"prompt": "Help.", "tools": tools}}}});
        ungated_sends(&doc) == ["help"]
    };
    assert!(agent(json!(["nika:read", "nika:notify"])));
    assert!(agent(json!(["mcp:slack/post_message"])));
    assert!(agent(json!(["mcp:slack/*"])));
    assert!(!agent(json!([
        "nika:read",
        "nika:fetch",
        "mcp:slack/list_channels"
    ])));
}

/// A request that plainly forbids every removal gets none, gated or not.
#[test]
fn a_removal_the_request_forbids_is_refused() {
    for intent in [
        "List the empty files of ./in/scratch. Never delete anything.",
        "List the empty files of ./in/scratch. No deletion.",
        "Liste les fichiers vides de ./in/scratch. Il ne faut rien supprimer.",
        "Liste les fichiers vides de ./in/scratch, ne supprime rien.",
        "Liste les fichiers vides de ./in/scratch sans rien effacer.",
    ] {
        for doc in [ungated(), removing()] {
            let said: Vec<_> = (judged(intent, &doc).into_iter())
                .filter(|d| d.kind == "prohibition")
                .collect();
            assert_eq!(said.len(), 1, "{intent}: {said:?}");
            assert!(said[0].message.contains("`remove`"), "{}", said[0].message);
        }
        let listed: Vec<_> = (judged(intent, &without(&["review", "remove"])).into_iter())
            .filter(|d| d.kind == "prohibition")
            .collect();
        assert_eq!(listed, Vec::new(), "{intent}");
    }
}
