// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A write the request spreads over a folder, one file per item (« one text file per guest in
//! ./out/welcome », « un fichier texte par invité dans ./out/accueil »). The folder is the
//! destination the request names: a `nika:write` under a `for_each:` that writes each item its
//! own file inside that folder carries it, as do several writes of distinct files there. One
//! file for the whole list does not, nor does a write anywhere else. That holds for what is
//! surely one file each: words that say « file », or an item of what the request reads. « One
//! summary per run », « un tableau trié par nom » or « un rapport par mail » may well be one
//! file, and one file or several in the folder both carry it.

use super::{
    Diagnostic, RESULT_CONTENT, asks_produced, carries_produced, effect_and_gate_tasks, own_state,
    read_texts, reads_item, strings, tool_of,
};
use crate::plan::{Effect, EffectPolicy, EffectVerb, Plan};
use nika_compile_reader::hot::fold;
use nika_compile_reader::paths::{self, PathShape};
use nika_compile_reader::trigger_words::{DAILY, HOURLY, MINUTELY, MONTHLY, WEEKLY};
use serde_json::Value;
use std::collections::BTreeSet;

/// The nouns that say what is written is a file, one at a time, folded.
const FILE: &str = "file document fichier";

/// The words that count what is written once.
const ONE: &str = "one a an 1 un une";

/// What makes a file one item's alone (« each note in its own file »).
const OWN: &str = "own separate propre distinct";

/// The words that spread over items.
const EACH: &str = "each every chaque";

/// The nouns that are a part of one file, never a file each (« one line per guest »).
const PARTS: &str = "line row entry section paragraph column bullet item total count sum average \
    ligne rangee entree paragraphe colonne puce total compte somme moyenne";

/// The nouns that time what is written, or say how it is sent: never an item of the input.
const NO_ITEM: &str = "run runs execution executions time times launch lancement passage fois mail \
    mails email emails courriel courriels courrier post sms slack telephone phone order ordre";

/// What may follow the noun « fichier » before what it is written for (« un fichier texte par
/// invité »); after any other word, « par » may say how or by whom (« un fichier trié par nom »).
const KINDS: &str = "texte text markdown md txt csv json html pdf word excel separe distinct propre \
    individuel";

/// What is written as a file of its own; anything else said per item is a measure or an order
/// (« a price per guest », « un tableau trié par nom »).
const OUTPUTS: &str = "note notes letter card invoice page report summary text pdf badge \
    certificate contract lettre carte facture fiche rapport resume texte attestation contrat";

/// The words that end the noun « one » counts (« a report with the total per country »).
const LINKS: &str = "with of the and in into to for from by avec de d du des le la les l et dans \
    en pour sur a";

fn listed(list: &str, word: Option<&String>) -> bool {
    word.is_some_and(|word| list.split_whitespace().any(|listed| listed == word))
}

/// The folder an effect writes one file per item in, when its words say so: « one … per
/// guest », « a file for each guest », « each guest in its own file ». An item that is a
/// period (« one report per week ») is a file per run, never one per item.
pub(super) fn folder(effect: &Effect) -> Option<String> {
    if effect.verb != EffectVerb::Write {
        return None;
    }
    let target = paths::literals(&effect.target);
    let [PathShape::Directory(folder)] = target.as_slice() else {
        return None;
    };
    let words = spoken(effect, folder);
    (0..words.len())
        .any(|at| spreads(&words, at))
        .then(|| folder.trim_end_matches('/').to_owned())
}

/// The words of an effect, folded; those of its path itself say nothing of what is written.
fn spoken(effect: &Effect, folder: &str) -> Vec<String> {
    let said = fold(&effect.evidence.replace(folder, " "));
    (said.split(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Whether the words leave no doubt that each item has its own file: they say « file » (« one
/// text file per guest », « a file for each guest », « each note in its own file »), or name what
/// is written for an item of what the request reads (« a welcome note per guest » of
/// `./in/guests.csv`).
/// Where they leave one, one file is no fault and neither are several.
fn sure(plan: &Plan, effect: &Effect, folder: &str) -> bool {
    let words = spoken(effect, folder);
    let word = |i: usize| words.get(i);
    (0..words.len())
        .filter(|at| spreads(&words, *at))
        .any(|at| {
            let Some(item) = word(at + 1).filter(|item| !listed(NO_ITEM, Some(item))) else {
                return false;
            };
            let file = |back: usize| at >= back && listed(FILE, word(at - back));
            listed(EACH, word(at))
                || file(1)
                || (file(2) && listed(KINDS, word(at - 1)))
                || (listed(OUTPUTS, word(at - 1))
                // « A price per guest list » is about the list.
                && word(at + 2).is_none_or(|next| listed(LINKS, Some(next)))
                && read_item(plan, item))
        })
}

/// Whether `item` is one of what the request reads: a part of a path it names and does not write
/// (`./in/guests.csv`), or what a step or the trigger goes through one by one (« each guest »).
fn read_item(plan: &Plan, item: &str) -> bool {
    let written: Vec<PathShape> = (plan.effects.iter())
        .flat_map(|e| paths::literals(&e.target))
        .collect();
    let steps = (plan.steps.iter()).flat_map(|step| [step.evidence.as_str(), step.detail.as_str()]);
    steps.chain(plan.trigger.as_deref()).any(|text| {
        let named = (paths::literals(text).into_iter())
            .filter(|path| !written.contains(path))
            .any(|path| {
                let (PathShape::File(path)
                | PathShape::Directory(path)
                | PathShape::Glob(path)
                | PathShape::Placeholder(path)) = path
                else {
                    return false;
                };
                (fold(&path).split(|c: char| !c.is_alphanumeric()))
                    .any(|part| part.len() > 2 && same_noun(item, part))
            });
        let folded = fold(text);
        let words: Vec<&str> = (folded.split(|c: char| !c.is_alphanumeric()))
            .filter(|w| !w.is_empty())
            .collect();
        named
            || (words.windows(2)).any(|pair| {
                EACH.split_whitespace().any(|each| each == pair[0]) && same_noun(item, pair[1])
            })
    })
}

/// Whether two folded nouns are one, in the singular or the plural (EN · FR).
fn same_noun(one: &str, other: &str) -> bool {
    let plural = |one: &str, many: &str| {
        (many.strip_prefix(one)).is_some_and(|end| matches!(end, "" | "s" | "es" | "x"))
            || (one.strip_suffix('y'))
                .zip(many.strip_suffix("ies"))
                .is_some_and(|(a, b)| a == b)
    };
    plural(one, other) || plural(other, one)
}

/// Whether the law of one file per item reads `effect`: it is surely that, or the candidate
/// already writes it in its folder, one file or several. Any other write into a folder keeps
/// the law of a file the request does not name.
pub(super) fn settled(plan: &Plan, doc: &Value, effect: &Effect) -> bool {
    folder(effect)
        .is_some_and(|folder| sure(plan, effect, &folder) || carried(plan, doc, effect, &folder))
}

/// Whether the word at `at` spreads what is written over items, one file each.
fn spreads(words: &[String], at: usize) -> bool {
    let word = |i: usize| words.get(i);
    let periods = [DAILY, WEEKLY, MONTHLY, HOURLY, MINUTELY];
    if word(at + 1).is_none_or(|item| periods.iter().any(|t| t.contains(&item.as_str()))) {
        return false;
    }
    // The noun phrase « one » opens right before `end`, no link word inside it.
    let one = |end: usize| {
        let noun = (words.iter().take(end).rev())
            .take_while(|w| !listed(ONE, Some(w)) && !listed(LINKS, Some(w)))
            .count();
        (1..=3).contains(&noun) && end > noun && listed(ONE, word(end - noun - 1))
    };
    let each = listed(EACH, word(at));
    // « one text file per guest », « une fiche par client ».
    let per =
        matches!(words[at].as_str(), "per" | "par") && one(at) && !listed(PARTS, word(at - 1));
    // « a file for each guest », « un fichier texte pour chaque invité ».
    let for_each = each
        && at > 1
        && matches!(words[at - 1].as_str(), "for" | "pour")
        && one(at - 1)
        && (words.iter().take(at - 1).rev().take(2)).any(|w| listed(FILE, Some(w)));
    // « each note in its own file », « chaque mot dans son propre fichier ».
    let own = each
        && (at..words.len()).any(|i| {
            // « Its own document number » is a number.
            let ends = |i: usize| word(i).is_none_or(|next| listed(LINKS, Some(next)));
            listed(OWN, word(i))
                && [i + 1, i + 2]
                    .iter()
                    .any(|k| listed(FILE, word(*k)) && ends(k + 1))
        });
    per || for_each || own
}

/// The writes of `plan` that surely spread one file per item over a folder and that the request
/// does not forbid. The deterministic assembler writes one file at one path: the strict HOT door
/// hands such a request to an author instead of asking which file should receive a folder.
pub fn files_per_item(plan: &Plan) -> impl Iterator<Item = &Effect> {
    let owed = |policy| !matches!(policy, EffectPolicy::Forbidden | EffectPolicy::Conflict);
    (plan.effects.iter())
        .filter(move |e| owed(e.policy) && folder(e).is_some_and(|folder| sure(plan, e, &folder)))
}

/// A path without its leading `./` and trailing `/`.
fn bare(path: &str) -> &str {
    path.trim_start_matches("./").trim_end_matches('/')
}

/// Whether `path` lies under `folder`, a leading `./` aside. The start of a path that stops at
/// the folder's own `/` does.
fn inside(folder: &str, path: &str) -> bool {
    !path.split('/').any(|part| part == "..")
        && (path.trim_start_matches("./"))
            .strip_prefix(bare(folder))
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Whether a write task of the candidate gives each item its own file inside `folder`: it runs
/// under a `for_each:`, its path reads the item, and that path starts inside the folder or,
/// computed whole, is held there by `permits.fs.write`.
fn carries(plan: &Plan, doc: &Value, task: &str, folder: &str) -> bool {
    let node = &doc["tasks"][task];
    if tool_of(doc, task) != "nika:write" || node.get("for_each").is_none_or(Value::is_null) {
        return false;
    }
    let argument = node.pointer("/invoke/args/path");
    if !read_texts(node, argument)
        .iter()
        .any(|text| reads_item(text))
    {
        return false;
    }
    let path = with_constants(doc, argument.and_then(Value::as_str).unwrap_or_default());
    let stem = path.split("${{").next().unwrap_or_default();
    if bare(stem).is_empty() {
        confined(plan, doc, folder)
    } else {
        inside(folder, stem)
    }
}

/// The path a write task outside any loop gives a file of `folder`: items the request lists
/// itself (« one file per language: English and French ») may have a task each.
fn listed_file(doc: &Value, task: &str, folder: &str) -> Option<String> {
    let node = &doc["tasks"][task];
    let looped = !node.get("for_each").is_none_or(Value::is_null);
    let path = with_constants(doc, node.pointer("/invoke/args/path")?.as_str()?);
    let stem = path.split("${{").next().unwrap_or_default();
    (tool_of(doc, task) == "nika:write" && !looped && inside(folder, stem)).then_some(path)
}

/// Whether a write task of the candidate writes for the items of `folder`, alone or with others.
pub(super) fn serves(plan: &Plan, doc: &Value, task: &str, folder: &str) -> bool {
    carries(plan, doc, task, folder) || listed_file(doc, task, folder).is_some()
}

/// The path argument with every `${{ const.<name> }}` replaced by its text.
fn with_constants(doc: &Value, path: &str) -> String {
    let mut out = String::new();
    let mut rest = path;
    while let Some((before, open)) = rest.split_once("${{") {
        out.push_str(before);
        let Some((expression, after)) = open.split_once("}}") else {
            out.push_str("${{");
            rest = open;
            break;
        };
        let constant = (expression.trim().strip_prefix("const."))
            .and_then(|name| doc["const"][name].as_str())
            .filter(|text| !text.is_empty());
        if let Some(text) = constant {
            out.push_str(text);
        } else {
            out.push_str("${{");
            out.push_str(expression);
            out.push_str("}}");
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Whether the candidate may write inside `folder`, and nowhere else but the files the request
/// names for its other writes and its own memory.
fn confined(plan: &Plan, doc: &Value, folder: &str) -> bool {
    let mut entries = Vec::new();
    strings(&doc["permits"]["fs"]["write"], &mut entries);
    let named: Vec<String> = (plan.effects.iter())
        .filter(|e| e.verb == EffectVerb::Write)
        .filter_map(|e| paths::single_file(&e.target))
        .collect();
    entries.iter().any(|entry| inside(folder, entry))
        && entries.iter().all(|entry| {
            inside(folder, entry)
                || own_state(doc, entry)
                || named.iter().any(|name| bare(name) == bare(entry))
        })
}

/// Whether the candidate writes `effect` in `folder`, holding the produced result the request
/// asks there: a file for each item, or, where the words leave a doubt, one file.
fn carried(plan: &Plan, doc: &Value, effect: &Effect, folder: &str) -> bool {
    let owes = asks_produced(plan, effect);
    let holds = |task: &&String| !owes || carries_produced(doc, task);
    let (effects, _) = effect_and_gate_tasks(doc);
    let writers: Vec<&String> = effects.iter().filter(holds).collect();
    let files: BTreeSet<String> = (writers.iter())
        .filter_map(|task| listed_file(doc, task, folder))
        .collect();
    let least = if sure(plan, effect, folder) { 2 } else { 1 };
    files.len() >= least || (writers.iter()).any(|task| carries(plan, doc, task, folder))
}

/// Each effect of `spread` no task carries, and, when the request asks a produced result there,
/// each whose files hold none.
pub(super) fn unwritten(plan: &Plan, doc: &Value, spread: &[&Effect], out: &mut Vec<Diagnostic>) {
    for (effect, folder) in (spread.iter()).filter_map(|e| Some((e, folder(e)?))) {
        if carried(plan, doc, effect, &folder) {
            continue;
        }
        let owes = asks_produced(plan, effect);
        let content = if owes { RESULT_CONTENT } else { "" };
        out.push(Diagnostic {
            kind: "destination",
            message: format!(
                "UNWRITTEN DESTINATION: the request asks for one file per item in `{folder}` (« {} ») and no `nika:write` task writes them. Write them with ONE `nika:write` under a `for_each:` over the items, its `path` computed for each item inside that folder (`{folder}/${{{{ item.<name> }}}}.<ext>`), and grant `{folder}/**` in `permits.fs.write`; never one file for all the items, never another folder.{content}",
                effect.evidence.trim()
            ),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{folder, sure};
    use crate::plan::EffectVerb;
    use nika_compile_reader::lexicon;

    /// The folder the write the reader reads in `intent` spreads one file per item over, and
    /// whether its words leave no doubt.
    fn read(intent: &str) -> Option<(String, bool)> {
        let plan = lexicon::read(&lexicon::fold_apostrophes(intent)).plan;
        let writes: Vec<_> = (plan.effects.iter())
            .filter(|e| e.verb == EffectVerb::Write)
            .collect();
        assert_eq!(writes.len(), 1, "{intent}: {:?}", plan.effects);
        let folder = folder(writes[0])?;
        let sure = sure(&plan, writes[0], &folder);
        Some((folder, sure))
    }

    #[test]
    fn one_file_per_item_in_a_folder_names_its_destination() {
        for (intent, named) in [
            (
                "Read ./in/guests.csv and write one text file per guest in ./out/welcome",
                "./out/welcome",
            ),
            (
                "Read ./in/guests.csv and write a file for each guest in ./out/welcome/",
                "./out/welcome",
            ),
            (
                "Read ./in/guests.csv and write a welcome note per guest in ./out/welcome",
                "./out/welcome",
            ),
            (
                "Read ./in/guests.csv, draft a note for each guest and save each note in its own file in ./out/welcome",
                "./out/welcome",
            ),
            (
                "Lis ./in/guests.csv et écris un fichier texte par invité dans ./out/accueil",
                "./out/accueil",
            ),
            (
                "Lis ./in/guests.csv et écris un fichier texte pour chaque invité dans ./out/accueil",
                "./out/accueil",
            ),
        ] {
            assert_eq!(read(intent), Some((named.to_owned(), true)), "{intent}");
        }
    }

    #[test]
    fn one_file_a_part_of_it_or_a_period_is_no_file_per_item() {
        for intent in [
            "Read ./in/guests.csv and write one summary per country to ./out/summary.md",
            "Read ./in/guests.csv and write the notes in ./out/welcome",
            "Read ./in/guests.csv and write one line per guest in ./out/welcome",
            "Read ./in/guests.csv and write a report with the total per country in ./out/reports",
            "Read ./in/guests.csv and write one report per week in ./out/reports",
            "Lis ./in/guests.csv et écris une ligne par invité dans ./out/accueil",
            "Lis ./in/guests.csv et écris un rapport avec le total par pays dans ./out/rapports",
        ] {
            assert_eq!(read(intent), None, "{intent}");
        }
    }

    /// The noun after « per » or « par » is a file's own only when it is an item of what the
    /// request reads: a run, a column, a sort, a sender or a way to send makes no file each.
    #[test]
    fn a_noun_that_is_no_item_of_the_input_leaves_a_doubt() {
        for intent in [
            "Read ./in/guests.csv and write one summary per run in ./out/reports",
            "Read ./in/guests.csv and write one file per run in ./out/reports",
            "Read ./in/guests.csv and write one summary per country in ./out/reports",
            "Read ./in/guests.csv and write a table sorted per country in ./out/reports",
            "Lis ./in/invites.csv et écris un rapport par mail dans ./out/rapports",
            "Lis ./in/invites.csv et écris un tableau trié par nom dans ./out/rapports",
            "Lis ./in/invites.csv et écris un fichier trié par nom dans ./out/rapports",
            "Lis ./in/noms.csv et écris un tableau trié par nom dans ./out/rapports",
            "Read ./in/guests.csv and write a price per guest list in ./out/reports",
            "Read ./in/guests.csv and write an average spend per guest in ./out/reports",
            "Read ./in/guests.csv and write a ranking per guest in ./out/reports",
            "Read ./in/guests.csv and write a table per guest in ./out/reports",
            "Read ./in/guests.csv and write a document that lists one drink per guest in ./out/reports",
            "Read ./in/guests.csv and write a report with each guest and its own document number in ./out/reports",
            "Lis ./in/invites.csv et écris un montant moyen par invité dans ./out/rapports",
            "Lis ./in/invites.csv et écris un fichier texte par ordre alphabétique dans ./out/rapports",
        ] {
            assert!(read(intent).is_none_or(|(_, sure)| !sure), "{intent}");
        }
        for intent in [
            "Read ./in/guests.csv and write one file per country in ./out/reports",
            "Read ./in/companies.csv and write one summary per company in ./out/reports",
            "Read ./in/list.csv, draft a note for each guest and write one note per guest in ./out/notes",
            "Lis ./in/invites.csv et écris une fiche par invité dans ./out/fiches",
        ] {
            assert!(read(intent).is_some_and(|(_, sure)| sure), "{intent}");
        }
    }
}
