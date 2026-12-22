// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What a workflow removes cannot be brought back, and what it sends cannot be taken back. Where
//! the request states an approval, Laws 3 and 3b hold the act to it. Everywhere else, a file that
//! does either without a person's yes ([`ungated_removals`], [`ungated_sends`]) is neither
//! accepted nor refused on the words of the request: the compiler asks one question about it
//! (`effect.delete.approval`, `effect.send.approval`, `nika-compile`). This module reads those
//! words for one thing alone, a plain ban on every removal ([`removals`]), and only when nothing
//! else stands beside it: in doubt, it is the question. A prompt whose answer does not hold the
//! act beside it is the author's to repair, never a question ([`unheeded`]).

use super::{
    Diagnostic, REMOVE_FILE, effect_and_gate_tasks, final_gate, references, strings, tool_of,
};
use nika_compile_reader::hot::fold;
use serde_json::Value;

/// The verbs and nouns of a removal, folded.
const REMOVAL: &str = "delete deletes deleted deleting deletion deletions remove removes removed \
    removing removal removals erase erases erased erasing wipe wipes wiped wiping purge purges \
    purged purging trash trashes trashed trashing destroy destroys destroyed destroying unlink \
    clean cleans cleaned cleaning clear clears cleared clearing discard discards discarded \
    prune prunes pruned pruning rid \
    supprime supprimes supprimez supprimer supprimee supprimees suppression suppressions efface \
    effaces effacez effacer effacee effacees effacement enleve enleves enlevez enlever retire \
    retires retirez retirer nettoie nettoies nettoyez nettoyer nettoyage detruis detruit \
    detruisez detruire elimine elimines eliminez eliminer jette jettes jetez jeter purger \
    corbeille";

/// What a ban may name instead of the removal (« do not touch any file »).
const TOUCH: &str = "touch touching touche touches touchez toucher";

/// The words that deny, and those that forbid by themselves.
const DENIES: &str =
    "no not never dont nothing none without n ne pas jamais rien aucun aucune sans";
const FORBIDS: &str = "forbidden prohibited interdit interdite defense";

/// The words that make a denial hold for everything, the noun of a removal among them (« no
/// deletion »).
const WHOLE: &str = "anything any nothing none no single rien aucun aucune seul deletion \
    deletions removal removals suppression suppressions effacement";

/// What else a plain ban is made of: any other word qualifies it.
const PLAIN: &str = "file files of the them it one a be been is are ever at all may must should \
    can will want wanted you get allowed fichier fichiers d de des en y les que tu veux faut doit \
    doivent etre peut ete";

/// The words that hold an act back, and those that ask: beside one of them, no ban is plain.
const HOLDS: &str = "until till unless if when whenever once after before upon only except first \
    ask asks asking approve approves approved approval confirm confirms ok okay yes agree \
    si quand lorsque lorsqu fois apres avant tant jusqu sauf seulement uniquement abord \
    demande demandes demander demandant accord valide valider confirme confirmer oui";

/// What separates two clauses beside punctuation.
const JOINS: &str = "and but then so et mais puis";

/// The builtin that sends a message.
const NOTIFY: &str = "nika:notify";

/// The commands that remove, the calls of a script that do, and what the name of a server's tool
/// that removes says.
const COMMANDS: &str = "rm rmdir unlink shred trash rimraf truncate -delete --delete";
const CALLS: &str = "unlink rmtree rmdir removedirs rmsync unlinksync rmdirsync";
const TOOLS: &str = "delete remove erase purge destroy trash unlink";

/// The verbs that only read, in the name of a server's tool, and the words that join another one.
const READS: &str = "get list search find read fetch query describe count view lookup retrieve \
    download";
const JOINED: &str = "and or then replace";

fn listed(list: &str, word: &str) -> bool {
    list.split_whitespace().any(|listed| listed == word)
}

/// Whether `name` holds one of the words of a list.
fn named(list: &str, name: &str) -> bool {
    list.split_whitespace().any(|word| name.contains(word))
}

/// The clauses of a request, their words folded. A path, an address and an extension stay one word
/// no list holds, so what is said of one is never read as said of everything.
fn clauses(intent: &str) -> Vec<Vec<String>> {
    let text = fold(&intent.replace(['\u{2019}', '\u{2018}'], "'"))
        .replace("n't", " not")
        .replace("cannot", "can not")
        .replace("quoi que ce soit", "rien");
    let mut clauses = vec![Vec::new()];
    for token in text.split_whitespace() {
        let word = token.trim_end_matches(|c: char| !c.is_alphanumeric());
        let named = word.contains(['/', '@']) || word.starts_with('.');
        for part in word.split(|c: char| !named && !c.is_alphanumeric()) {
            if listed(JOINS, part) {
                clauses.push(Vec::new());
            } else if let Some(clause) = clauses.last_mut().filter(|_| !part.is_empty()) {
                clause.push(part.to_owned());
            }
        }
        if token.len() > word.len() {
            clauses.push(Vec::new());
        }
    }
    clauses
}

/// The verb of the removal a request plainly forbids: one clause denies it for everything, in
/// words that say nothing else, and no other names a removal, a condition or an approval.
fn banned(intent: &str) -> Option<String> {
    let clauses = clauses(intent);
    let any = |clause: &[String], list: &str| clause.iter().any(|word| listed(list, word));
    let mut verb = None;
    for clause in &clauses {
        let opens = |word: &String| [REMOVAL, DENIES, WHOLE].iter().any(|l| listed(l, word));
        let ban = &clause[clause.iter().position(opens).unwrap_or(clause.len())..];
        let named = ban.iter().find(|w| listed(REMOVAL, w) || listed(TOUCH, w));
        let plain = |word: &String| {
            [REMOVAL, TOUCH, DENIES, FORBIDS, WHOLE, PLAIN]
                .iter()
                .any(|l| listed(l, word))
        };
        let whole = any(ban, FORBIDS) || (any(ban, DENIES) && any(ban, WHOLE));
        match named {
            Some(named) if whole && ban.iter().all(plain) => verb = Some(named.clone()),
            _ if any(clause, REMOVAL) || any(clause, HOLDS) => return None,
            _ => {}
        }
    }
    verb
}

/// The tasks that remove something, as far as the document says: `nika:remove_file`, a `DELETE`,
/// a server's tool or a command called after a removal, or an agent that holds one.
pub(super) fn removing(doc: &Value) -> Vec<String> {
    let tasks = doc.get("tasks").and_then(Value::as_object);
    (tasks.into_iter().flatten())
        .map(|(id, _)| id.clone())
        .filter(|id| removes(doc, id))
        .collect()
}

fn removes(doc: &Value, id: &str) -> bool {
    let node = &doc["tasks"][id];
    let tool = |tool: &str| {
        let name = tool.to_lowercase();
        tool == REMOVE_FILE
            || (tool.strip_suffix('*')).is_some_and(|stem| REMOVE_FILE.starts_with(stem))
            || (tool.starts_with("mcp:") && named(TOOLS, &name))
    };
    let called = tool_of(doc, id);
    let method = node.pointer("/invoke/args/method").and_then(Value::as_str);
    let held = node.pointer("/agent/tools").and_then(Value::as_array);
    tool(called)
        || (called == "nika:fetch" && method.is_some_and(|m| m.eq_ignore_ascii_case("delete")))
        || command_removes(&node["exec"])
        || (held.into_iter().flatten()).any(|held| held.as_str().is_some_and(tool))
}

/// Whether a command removes: `rm` and its like, `git clean`, or a call of the script it carries.
fn command_removes(exec: &Value) -> bool {
    let mut lines = Vec::new();
    strings(exec, &mut lines);
    let line = lines.join(" ").to_lowercase();
    let words: Vec<&str> = line
        .split(|c: char| c.is_whitespace() || ";|&()'\"`".contains(c))
        .filter(|word| !word.is_empty())
        .collect();
    words.windows(2).any(|pair| pair == ["git", "clean"])
        || words.iter().any(|word| {
            let program = word.rsplit('/').next().unwrap_or(word);
            let call = word.rsplit_once('.').map(|(_, call)| call);
            listed(COMMANDS, program)
                || call.is_some_and(|call| listed(CALLS, call))
                || matches!(*word, "os.remove" | "fs.rm" | "fs.remove")
        })
}

/// The tasks of `doc` that remove something without a person's yes: none runs only on the
/// answer of a confirm gate, one that says « no » with nobody there included.
#[must_use]
pub fn ungated_removals(doc: &Value) -> Vec<String> {
    let mut tasks = removing(doc);
    tasks.retain(|task| !final_gate::held(doc, task));
    tasks
}

/// The tasks of `doc` that send something out of this machine without a person's yes: a
/// `nika:fetch` that does more than read, a `nika:notify`, a server's tool that is not known to
/// only read, or an agent that holds one of the last two. A removal is [`ungated_removals`]'s.
#[must_use]
pub fn ungated_sends(doc: &Value) -> Vec<String> {
    let mut tasks = sending(doc);
    tasks.retain(|task| !final_gate::held(doc, task));
    tasks
}

/// The tasks that send something and remove nothing, as far as the document says.
pub(super) fn sending(doc: &Value) -> Vec<String> {
    let tasks = doc.get("tasks").and_then(Value::as_object);
    (tasks.into_iter().flatten())
        .filter(|(id, node)| sends(tool_of(doc, id), node) && !removes(doc, id))
        .map(|(id, _)| id.clone())
        .collect()
}

fn sends(called: &str, node: &Value) -> bool {
    let tool = |tool: &str| {
        tool == NOTIFY
            || (tool.strip_suffix('*')).is_some_and(|stem| NOTIFY.starts_with(stem))
            || (tool.strip_prefix("mcp:")).is_some_and(|tool| !only_reads(tool))
    };
    let method = node.pointer("/invoke/args/method").and_then(Value::as_str);
    let reads = |method: &str| matches!(&*method.to_ascii_uppercase(), "GET" | "HEAD" | "OPTIONS");
    let held = node.pointer("/agent/tools").and_then(Value::as_array);
    tool(called)
        || (called == "nika:fetch" && method.is_some_and(|method| !reads(method)))
        || (held.into_iter().flatten()).any(|held| held.as_str().is_some_and(tool))
}

/// Whether the tool of a server (`server/tool`) only reads: its name opens with a verb that
/// reads, after the server's own name if it repeats it, and joins no other. Any other tool acts:
/// a wrong guess costs a question, never a silent act.
fn only_reads(tool: &str) -> bool {
    let (server, name) = tool.split_once('/').unwrap_or(("", tool));
    let server = words(server);
    let mut said = words(name)
        .into_iter()
        .skip_while(|word| server.contains(word));
    said.next().is_some_and(|verb| listed(READS, &verb)) && !said.any(|word| listed(JOINED, &word))
}

/// The words of a tool's name, however it joins them (`get_user`, `get-user`, `getUser`).
fn words(name: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut lower = false;
    for c in name.chars() {
        if !c.is_alphanumeric() || (lower && c.is_uppercase()) {
            words.push(String::new());
        }
        if let Some(word) = words.last_mut().filter(|_| c.is_alphanumeric()) {
            word.extend(c.to_lowercase());
        }
        lower = c.is_lowercase();
    }
    words.retain(|word| !word.is_empty());
    words
}

/// The acts of `doc` no yes holds although a prompt asks a person: nothing reads its answer, or
/// the act follows it without being held on its yes. « No » would not stop them, so no question
/// about them has an honest answer.
#[must_use]
pub fn unheeded(doc: &Value) -> Vec<String> {
    let gates = effect_and_gate_tasks(doc).1;
    if gates.is_empty() {
        return Vec::new();
    }
    let mut acts = ungated_removals(doc);
    acts.extend(ungated_sends(doc));
    let tasks = doc.get("tasks").and_then(Value::as_object);
    let ignored = gates.iter().any(|gate| {
        let output = format!("tasks.{gate}.output");
        !(tasks.into_iter().flatten()).any(|(_, node)| reads(node, &output))
    });
    let confirms: Vec<String> = (gates.into_iter())
        .filter(|gate| {
            let mode = &doc["tasks"][gate]["invoke"]["args"]["mode"];
            mode.is_null() || mode == "confirm"
        })
        .collect();
    acts.retain(|act| ignored || follows(doc, act, &confirms));
    acts
}

/// Whether a task reads `output`, the answer of a prompt, and not that of `ask_2` for `ask`.
fn reads(node: &Value, output: &str) -> bool {
    let mut texts = Vec::new();
    strings(node, &mut texts);
    texts.iter().any(|text| {
        text.match_indices(output).any(|(at, _)| {
            let next = text[at + output.len()..].chars().next();
            next.is_none_or(|c| !c.is_alphanumeric() && c != '_')
        })
    })
}

/// Whether `act` runs after one of `gates`, through no task that a yes holds: what follows such a
/// task stops with it.
fn follows(doc: &Value, act: &str, gates: &[String]) -> bool {
    let mut seen = Vec::new();
    let mut left = vec![act.to_owned()];
    while let Some(id) = left.pop() {
        if seen.contains(&id) || final_gate::held(doc, &id) {
            continue;
        }
        let before = references(&doc["tasks"][&id]);
        if before.iter().any(|task| gates.contains(task)) {
            return true;
        }
        left.extend(before);
        seen.push(id);
    }
    false
}

/// Law 3d: an act stands beside a prompt that does not hold it ([`unheeded`]): the author binds
/// the answer, or takes the prompt out and leaves the question to the compiler.
pub(super) fn heeded(doc: &Value, out: &mut Vec<Diagnostic>) {
    for task in unheeded(doc) {
        let order = final_gate::order(&task);
        if !out.iter().any(|said| said.message == order.message) {
            out.push(order);
        }
    }
}

/// Law 3c: a request that plainly forbids every removal gets none, asked about or not.
pub(super) fn removals(intent: &str, doc: &Value, out: &mut Vec<Diagnostic>) {
    let tasks = removing(doc);
    let Some(verb) = banned(intent).filter(|_| !tasks.is_empty()) else {
        return;
    };
    out.extend(tasks.iter().map(|task| Diagnostic {
        kind: "prohibition",
        message: format!(
            "PROHIBITED EFFECT: the task `{task}` can remove something, and the request forbids every removal (« {verb} »). Take the removal out."
        ),
    }));
}

#[cfg(test)]
mod tests {
    use super::{banned, command_removes};
    use serde_json::json;

    /// A plain ban is read in the words people use.
    #[test]
    fn a_plain_ban_on_every_removal_is_read() {
        for intent in [
            "List the empty files of ./in/scratch. Never delete anything.",
            "List the empty files of ./in/scratch. No deletion.",
            "List the empty files of ./in/scratch. Deleting is forbidden.",
            "List the empty files of ./in/scratch. Do not touch any file.",
            "List the empty files of ./in/scratch and don't remove any of them.",
            "List the empty files of ./in/scratch, but never remove a single one.",
            "List the empty files of ./in/scratch without deleting anything.",
            "List the empty files of ./in/scratch; no file may be erased.",
            "List the empty files of ./in/scratch; delete none of them.",
            "List the empty files of ./in/scratch. You must not get rid of any file.",
            "List the empty files of ./in/scratch. I don't want anything deleted.",
            "Liste les fichiers vides de ./in/scratch, ne supprime rien.",
            "Liste les fichiers vides de ./in/scratch, n’efface aucun fichier.",
            "Liste les fichiers vides de ./in/scratch sans rien supprimer.",
            "Liste les fichiers vides de ./in/scratch. Aucune suppression.",
            "Liste les fichiers vides de ./in/scratch, pas de suppression.",
            "Liste les fichiers vides de ./in/scratch. Il ne faut rien supprimer.",
            "Liste les fichiers vides de ./in/scratch. Interdit de supprimer quoi que ce soit.",
            "Liste les fichiers de ./in, je ne veux pas que tu supprimes quoi que ce soit.",
            "Ne supprime jamais rien. Liste les fichiers vides de ./in/scratch.",
        ] {
            assert!(banned(intent).is_some(), "{intent}");
        }
    }

    /// Anything else beside it leaves the doubt: a kind, a place, a condition, an approval, or
    /// a removal the request asks for.
    #[test]
    fn a_ban_with_anything_beside_it_is_not_plain() {
        for intent in [
            "List the empty files of ./in/scratch.",
            "Delete the empty files in ./in/scratch.",
            "Drop the .tmp files of ./in/scratch but never delete the .md files.",
            "Vire les .tmp de ./in/scratch mais ne supprime jamais les .md.",
            "Delete the empty files in ./in/scratch and nothing else.",
            "Delete the empty files in ./in/scratch; never delete anything else.",
            "Move the drafts of ./in/scratch and delete nothing else.",
            "Never delete anything in ./in/keep.",
            "Never delete any .md file of ./in/scratch.",
            "Never delete a file of ./in/scratch unless it is empty.",
            "Delete the files of ./in/scratch that are not empty.",
            "Files of ./in/scratch with no content must be deleted.",
            "If there is nothing to report, delete nothing.",
            "List the empty files of ./in/scratch. Delete nothing until I agree.",
            "Find the empty files in ./in/scratch. Without my approval, don't delete anything.",
            "Never delete anything. Ask me and I will tell you which ones.",
            "Ne supprime rien dans ./in/scratch sans me demander.",
            "Ne supprime que les fichiers vides de ./in/scratch.",
            "Ne supprime rien d'autre que les fichiers vides de ./in/scratch.",
            "Les fichiers de ./in/scratch qui ne sont pas vides restent, supprime les autres.",
        ] {
            assert_eq!(banned(intent), None, "{intent}");
        }
    }

    /// The commands that remove, spelt as a line, as words or inside a script; a list a script
    /// takes an element from removes nothing.
    #[test]
    fn a_command_that_removes_is_told_from_one_that_does_not() {
        for command in [
            json!({"command": ["rm", "-rf", "./in/scratch"]}),
            json!({"command": "find ./in/scratch -empty -delete"}),
            json!({"command": ["sh", "-c", "/bin/rm -f ./in/scratch/*.tmp"]}),
            json!({"command": ["python3", "-c", "import os\nos.remove('./in/a.txt')"]}),
            json!({"command": ["node", "-e", "require('fs').rmSync('./in/scratch')"]}),
            json!({"command": ["git", "clean", "-fdx"]}),
            json!({"command": ["rsync", "-a", "--delete", "./in/a/", "./in/b/"]}),
        ] {
            assert!(command_removes(&command), "{command}");
        }
        for command in [
            json!({"command": ["python3", "-c", "names.remove('a')\ndel names[0]"]}),
            json!({"command": ["cargo", "clean"]}),
            json!({"command": ["cat", "./in/delete.txt"]}),
            json!(null),
        ] {
            assert!(!command_removes(&command), "{command}");
        }
    }
}
