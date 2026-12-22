// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Whether a `delete` the request states is about files of this machine, which
//! `nika:remove_file` removes, or about something held elsewhere (« each customer from the
//! CRM », « the records on our API »), which only a call that leaves the machine removes. Read
//! from the person's words alone, never from the candidate: a local removal never stands for a
//! remote one, and words that settle neither are not read as local.

use crate::plan::{Effect, EffectPolicy, EffectVerb, Op, Plan, Step};
use nika_compile_reader::objects;
use nika_compile_reader::paths::{self, PathShape};

/// The words after which a phrase says where its object is (English, French, Spanish, Italian).
const PLACES: &str = "\
    from on in inside at via du dans sur depuis chez del desde dal dallo dalla dall dai dalle \
    nel nella nell sul sulla sull della dello dell";

/// The words that say where only before a determiner: « de la base », never « de plus de 30
/// jours », « en double » or « da eliminare ».
const OF: &str = "de di of en da";

/// The determiners between a place word and the place it names.
const DETERMINERS: &str = "\
    the our my your their its a an this that these those same each every both all le la les l \
    notre nos mon ma mes votre vos leur leurs son sa ses un une ce cet cette ces chaque tous \
    toutes el los las nuestro nuestra su sus mi mis cada una il lo i gli nostro nostra mio mia \
    ogni";

/// What follows a place word without naming another place than this machine: a folder, a list, a
/// disk, a back-reference, a manner or a moment. None is also a determiner.
const HERE: &str = "\
    folder folders directory directories subfolder subfolders list disk machine computer project \
    it them there place order once bulk parallel turn least end last yesterday today week month \
    year dossier dossiers sous-dossiers répertoire répertoires liste disque ordinateur projet \
    ordre fin semaine mois année carpeta carpetas directorio lista disco proyecto orden semana \
    año cartella cartelle elenco progetto ordine settimana mese anno";

/// Words that name something held elsewhere wherever they stand (« the remote files »).
const ELSEWHERE: &str = "\
    remote server cloud online bucket s3 crm api database website distant distants distante \
    distantes serveur remoto remotos servidor nube remoti";

/// What a request writes in capitals without naming a service or a person: kinds of file, days,
/// months, hours and an agreement.
const CAPITALS: &str = "\
    pdf csv tsv json jsonl xml html yaml toml md txt log tmp bak zip png jpg jpeg gif svg webp \
    doc docx xls xlsx ppt pptx mp3 mp4 wav readme monday tuesday wednesday thursday friday \
    saturday sunday january february march april may june july august september october november \
    december am pm utc gmt cet ok";

/// The nouns that say the object is a file.
const FILES: &str = "\
    file files document documents fichier fichiers archivo archivos fichero ficheros documento \
    documentos documenti";

/// What joins two objects of one delete.
const JOINS: &str = "and or then et ou puis y o e ed";

/// What opens the condition a delete waits for, once its path is said (« … in ./tmp once Marie
/// agrees »): who or what it names is no place.
const CONDITIONS: &str = "\
    once when whenever after if unless until before with as subject quand lorsque une dès après \
    si sauf sous avec avant par";

/// Back-references to several things that are no files by name: one file stated alone is none of
/// them (« read ./in/ids.csv and delete them » is about the ids).
const SEVERAL: &str = "\
    them these those ones texts contents results -les les textes contenus résultats -los -las \
    los las textos li testi risultati";

/// What is left of a folder once a part of it is kept, or the part a person picks or a word
/// alone says (« supprime les vides »).
const REST: &str =
    "others other rest empties autres reste ceux celles vides otros otras resto altri altre";

/// Whether `word` is one of the words of a list.
fn listed(words: &str, word: &str) -> bool {
    words.split_whitespace().any(|listed| listed == word)
}

/// The deletes of `plan` that remove files of this machine and that the request does not forbid.
/// No deterministic rule writes a removal: the strict HOT door hands such a request to an author
/// instead of asking which endpoint accepts it.
pub fn local_deletes<'a>(intent: &'a str, plan: &'a Plan) -> impl Iterator<Item = &'a Effect> {
    let owed = |policy| !matches!(policy, EffectPolicy::Forbidden | EffectPolicy::Conflict);
    (plan.effects.iter()).filter(move |e| owed(e.policy) && of_local_files(intent, e))
}

/// Whether `effect` is a delete of files on this machine: its clause names no other place and
/// carries no address, and it names the files itself ([`names_files`]), refers back to the files
/// of a path the request states (« them », « the file »), or names what the request found, before
/// asking for the delete, in a folder it states (« find the duplicates in ./in/drafts and delete
/// the duplicates »). The clause is read, not the reader's target alone: « delete the customers
/// listed in ./in/ids.csv » has that path for target.
pub(super) fn of_local_files(intent: &str, effect: &Effect) -> bool {
    if effect.verb != EffectVerb::Delete {
        return false;
    }
    // The clause after its verb, or the target when the verb holds it (« supprime-les »).
    let mut words: Vec<String> = tokens(&effect.evidence).into_iter().skip(1).collect();
    if words.is_empty() {
        words = tokens(&effect.target);
    }
    // The reader writes a typographic apostrophe straight.
    let written = intent.replace('\u{2019}', "'");
    let before = (written.split_once(effect.evidence.trim())).map_or("", |(before, _)| before);
    let found: Vec<String> = (tokens(before).into_iter())
        .filter(|word| paths::token(word).is_none())
        .collect();
    if words.iter().any(|word| addressed(word)) {
        return false;
    }
    let path = words.iter().position(|word| paths::token(word).is_some());
    let waits = |word: &String| listed(CONDITIONS, &word.to_lowercase());
    if let Some(end) = path.and_then(|at| Some(at + words[at..].iter().position(waits)?)) {
        words.truncate(end);
    }
    if words.iter().any(|word| elsewhere(word, &found)) {
        return false;
    }
    // « The reports from previous runs in ./out/old »: the folder is the place.
    let after = (words.iter())
        .rposition(|word| paths::token(word).is_some_and(|path| folder(&path)))
        .map_or(0, |at| at + 1);
    if placed_elsewhere(words.get(after..).unwrap_or_default()) {
        return false;
    }
    if words.iter().any(|word| paths::token(word).is_some()) {
        return names_files(&words);
    }
    let stated = paths::literals(intent);
    if stated.iter().any(folder) {
        let found = found.join(" ");
        let mut plan = Plan::default();
        plan.push_step(Step::new(Op::Search, found.clone(), found, Vec::new()));
        return words.iter().any(|word| listed(REST, word))
            || objects::carried(&effect.target, &plan);
    }
    let several = words.iter().any(|word| listed(SEVERAL, word));
    stated.len() > usize::from(several) && objects::carried(&effect.target, &Plan::default())
}

/// Whether a path holds files rather than names one.
fn folder(path: &PathShape) -> bool {
    matches!(path, PathShape::Directory(_) | PathShape::Glob(_))
}

/// Whether the words of a delete name files through a path of theirs: a folder they look in, a
/// file that is the object itself (« the report ./out/old.md »), or a file that lists the files
/// (« the files named in ./in/list.txt »). « The customers listed in ./in/ids.csv » and « the
/// rows of ./in/clients.csv » name no file to remove.
fn names_files(words: &[String]) -> bool {
    let place = |word: &str| listed(PLACES, word) || listed(OF, word);
    words.iter().enumerate().any(|(at, word)| {
        let Some(path) = paths::token(word) else {
            return false;
        };
        let lead: Vec<String> = (words.iter().take(at).map(|w| w.to_lowercase()))
            .filter(|w| !listed(DETERMINERS, w) && !listed(JOINS, w) && paths::token(w).is_none())
            .collect();
        let named = |lead: &[String]| lead.iter().any(|w| listed(FILES, w));
        // The word that leads to the path, « the file » before it aside.
        let close = lead.iter().rposition(|w| !listed(FILES, w));
        folder(&path)
            || match close {
                None => true,
                Some(leads) if place(&lead[leads]) => named(&lead[..leads]),
                Some(leads) => leads == 0,
            }
    })
}

/// The words of a phrase, their punctuation and elided articles off, as they are written.
fn tokens(phrase: &str) -> Vec<String> {
    (phrase.replace(['\u{2019}', '\''], " ").split_whitespace())
        .map(|w| w.trim_matches(|c: char| ",;:!?()[]«»\"`".contains(c)))
        .map(|w| w.trim_end_matches('.'))
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Whether one word is an address or one of [`ELSEWHERE`], wherever it stands.
fn addressed(word: &str) -> bool {
    word.contains("://")
        || (word.contains('@') && word.contains('.'))
        || listed(ELSEWHERE, &word.to_lowercase())
}

/// Whether one word names a service or a person in capitals (« the Notion files »): neither a
/// path, a time zone, one of [`CAPITALS`] nor a word `found` before the delete.
fn elsewhere(word: &str, found: &[String]) -> bool {
    word.chars().count() > 1
        && word.chars().any(char::is_uppercase)
        && !word.contains('/')
        && paths::token(word).is_none()
        && !listed(CAPITALS, word.to_lowercase().trim_end_matches('s'))
        && !found.iter().any(|seen| seen == word)
}

/// Whether the words place their object somewhere that is neither a path nor this machine.
fn placed_elsewhere(words: &[String]) -> bool {
    let lower: Vec<String> = words.iter().map(|word| word.to_lowercase()).collect();
    let article = |word: &String| listed(DETERMINERS, word);
    lower.iter().enumerate().any(|(at, word)| {
        let mut rest = lower.iter().skip(at + 1).peekable();
        let places =
            listed(PLACES, word) || (listed(OF, word) && rest.peek().is_some_and(|w| article(w)));
        places
            && rest.find(|next| !article(next)).is_some_and(|named| {
                !listed(HERE, named)
                    && !named.starts_with(|c: char| c.is_ascii_digit())
                    && paths::token(named).is_none()
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexicon;

    /// Whether the delete the reader reads in `intent`, its apostrophes folded as every door
    /// folds them, is about files of this machine.
    fn local(intent: &str) -> bool {
        let plan = lexicon::read(&lexicon::fold_apostrophes(intent)).plan;
        let delete = (plan.effects.iter()).find(|e| e.verb == EffectVerb::Delete);
        of_local_files(intent, delete.expect(intent))
    }

    /// Files of this machine: a path the delete names, the files of a stated path, or what the
    /// request finds in a stated folder, in four languages.
    #[test]
    fn a_delete_of_a_path_or_of_what_a_folder_holds_is_local() {
        for intent in [
            // The path is the object, or holds it.
            "Delete ./tmp/old.log.",
            "Delete the file ./tmp/old.log.",
            "Delete the report ./out/old.md and ./out/older.md.",
            "Summarize ./in/a.md into ./out/a.md then delete ./in/a.md once I agree.",
            "Delete the old backups in ./backups after I say yes.",
            "Delete the reports from previous runs in ./out/old after I say yes.",
            "Every Monday at 09:00 Europe/Paris, delete the files in ./tmp.",
            "Delete the files listed in ./in/list.txt after I say yes.",
            // Who a condition names is no place.
            "Delete the empty files in ./in/scratch once Marie says yes.",
            "Delete the empty files in ./in/scratch after getting the all-clear from me.",
            "Supprime les fichiers vides de ./in/essais après l'accord de Marie.",
            "Liste les fichiers vides de ./in/essais et supprime ceux que je coche.",
            "Valide chaque fichier de ./in/essais, puis supprime les vides.",
            "Supprime les fichiers vides de ./in/essais après mon accord.",
            // The files of a stated path.
            "Find the .tmp files in ./in/scratch and delete them after I say yes.",
            "In ./in/scratch/, delete the PDF files after I say yes.",
            "In ./in/scratch/, list the old files, then delete the files of that list.",
            "Go through ./in/scratch, keep the newest of each name and delete the others.",
            "Read ./in/a.txt, summarize it into ./out/a.md, then delete the file.",
            "Read the list in ./in/paths.txt and delete the files it names.",
            "Merge ./in/a.txt and ./in/b.txt into ./out/c.txt, then delete them.",
            "Dans ./in/essais/, trouve les fichiers de plus de 30 jours et supprime-les après mon accord.",
            // What the request found there.
            "In ./in/scratch/, find the duplicates and delete the duplicates.",
            "Dans ./in/essais/, repère les doublons, puis supprime les doublons du dossier.",
            "Busca los duplicados en ./in/pruebas/ y borra los duplicados.",
            "Trova i doppioni in ./in/prove/ ed elimina i doppioni della cartella.",
        ] {
            assert!(local(intent), "{intent}");
        }
    }

    /// Something held elsewhere, or that nothing in the request places: a file of this machine
    /// stated beside it, a list of ids or a folder, changes nothing.
    #[test]
    fn a_delete_placed_elsewhere_or_nowhere_is_not_local() {
        for intent in [
            "Read ./in/ids.csv and delete each customer from the CRM.",
            "Read ./in/customers/ and delete the customers of ./in/customers/ from our CRM.",
            "Read ./in/ids.csv and delete the matching records on our API.",
            "List the files in ./in/uploads/ and delete them from our S3 bucket.",
            "List the files in ./in/uploads/ and delete those files at https://files.acme.test/x.",
            "Lis ./in/clients.csv et supprime les clients inactifs du CRM.",
            "Liste ./in/fiches/ et supprime les fiches de la base.",
            "Liste ./in/fiches/ et supprime ces fiches de l’API.",
            "Read the ids in ./in/orders/ and delete the S3 files.",
            "Read the ids in ./in/orders/ and delete the Notion files.",
            "Compare ./in/site/ with our host and delete the remote files.",
            // The path is a list of what to delete, never the object.
            "Delete the customers listed in ./in/ids.csv.",
            "Delete the orders from the shop listed in ./in/ids.csv.",
            "Delete the customers in ./in/customers.csv from Shopify.",
            "Delete the customers using ./in/ids.csv.",
            "Delete the files listed in ./in/list.txt with a call to https://files.acme.test/x.",
            "Delete the rows with no email from ./in/clients.csv.",
            "Supprime les lignes sans email du fichier ./in/clients.csv.",
            // No word places it.
            "List the closed issues of our tracker and delete them.",
            "Read ./in/customers/ and delete each customer.",
            "Read ./in/customers.csv and delete the customers.",
            "Read ./in/ids.csv and delete them after I say yes.",
        ] {
            assert!(!local(intent), "{intent}");
        }
        // Another effect is never a removal.
        let words = ["./out/a.md", "send ./out/a.md"];
        let sent = Effect::new(
            EffectVerb::Send,
            words[0],
            words[1],
            EffectPolicy::Automatic,
        );
        assert!(!of_local_files(words[1], &sent));
    }
}
