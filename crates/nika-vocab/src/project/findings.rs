// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Every key a project file gets wrong, in one reading (#2443).
//!
//! [`parse`] stops at the first fault: that is all a run needs to refuse. A person or an agent
//! repairing the file needs the whole list, so this module walks the same document once more for
//! the two faults that are a matter of keys: a key outside its closed set, and a required key
//! that is absent. A value outside its law is still named one at a time, by the parser.

use marked_yaml::types::MarkedMappingNode;
use marked_yaml::{LoaderOptions, Node, parse_yaml_with_options};

use super::connections::{CONNECTION_KEYS, CREDENTIAL_KEYS, PRESENTATION_KEYS};
use super::parse::{ARM_ENTRY_KEYS, REGISTRY_KEYS, TRACES_KEYS, line_of, parse, unknown_key};
use super::{ProjectError, ProjectErrorKind, TOP_LEVEL_KEYS, is_kebab_id};

/// The keys a beat must carry, each with a value [`parse`] admits.
const REQUIRED_BEAT_KEYS: [(&str, &str); 4] = [
    ("workflow", "a.nika"),
    ("cadence", "\"TZ=UTC 0 8 * * *\""),
    ("plafond", "1.00"),
    ("manqué", "sauter"),
];

/// Every key-level fault of the project file `text`, with the parser's own first refusal, in the
/// file's order; empty exactly when [`parse`] admits the text. A text that does not load has the
/// one grammar fault: nothing after it can be read.
#[must_use]
pub fn refusals(text: &str) -> Vec<ProjectError> {
    let Err(first) = parse(text) else {
        return Vec::new();
    };
    // Any other fault means the text loaded once, under every bound the parser holds it to: only
    // then is it loaded again.
    if first.kind() == ProjectErrorKind::Grammar {
        return vec![first];
    }
    let options = LoaderOptions::default()
        .error_on_duplicate_keys(true)
        .prevent_coercion(true);
    let Ok(Node::Mapping(top)) = parse_yaml_with_options(0, text, options) else {
        return vec![first];
    };
    let mut found = Vec::new();
    unknown_keys(&top, TOP_LEVEL_KEYS, &mut found);
    if top.get_node("nika").is_none() {
        found.extend(worded_by_the_parser("ceiling: 1.00\n", Some(1)));
    }
    for (name, closed, required) in [
        ("traces", TRACES_KEYS, "keep"),
        ("registry", REGISTRY_KEYS, "floor"),
    ] {
        let Some(node @ Node::Mapping(block)) = top.get_node(name) else {
            continue;
        };
        unknown_keys(block, closed, &mut found);
        if block.get_node(required).is_none() {
            let sample = format!("nika: p\n{name}: {{}}\n");
            found.extend(worded_by_the_parser(&sample, line_of(node.span())));
        }
    }
    if let Some(Node::Sequence(beats)) = top.get_node("arm") {
        for beat in beats.iter() {
            beat_keys(beat, &mut found);
        }
    }
    if let Some(Node::Mapping(connections)) = top.get_node("connections") {
        for (name, connection) in connections.iter() {
            connection_keys(name.as_str(), connection, &mut found);
        }
    }
    if !found.contains(&first) {
        found.insert(0, first);
    }
    // Stable: two faults of one line keep the order they were met in.
    found.sort_by_key(ProjectError::line);
    found
}

/// Each key of `mapping` outside its closed set.
fn unknown_keys(mapping: &MarkedMappingNode, closed: &[&str], found: &mut Vec<ProjectError>) {
    for (key, _) in mapping.iter() {
        let name = key.as_str();
        if !closed.contains(&name) {
            found.push(unknown_key(name, closed, key.span()));
        }
    }
}

/// The unknown keys of one beat, and each required key it lacks.
fn beat_keys(beat: &Node, found: &mut Vec<ProjectError>) {
    let Node::Mapping(keys) = beat else { return };
    unknown_keys(keys, ARM_ENTRY_KEYS, found);
    for (absent, _) in REQUIRED_BEAT_KEYS {
        if keys.get_node(absent).is_some() {
            continue;
        }
        let others: Vec<String> = (REQUIRED_BEAT_KEYS.iter())
            .filter(|(key, _)| *key != absent)
            .map(|(key, value)| format!("{key}: {value}"))
            .collect();
        let sample = format!("nika: p\narm: [ {{ {} }} ]\n", others.join(", "));
        found.extend(worded_by_the_parser(&sample, line_of(beat.span())));
    }
}

/// The unknown keys of one connection and of the blocks inside it, and each required one it
/// lacks: `base_url`, `credential`, and at least one of `http` and `mcp`.
fn connection_keys(name: &str, connection: &Node, found: &mut Vec<ProjectError>) {
    let Node::Mapping(keys) = connection else {
        return;
    };
    unknown_keys(keys, CONNECTION_KEYS, found);
    for (block, closed) in [
        ("credential", CREDENTIAL_KEYS),
        ("http", PRESENTATION_KEYS),
        ("mcp", PRESENTATION_KEYS),
    ] {
        if let Some(Node::Mapping(block)) = keys.get_node(block) {
            unknown_keys(block, closed, found);
        }
    }
    // The parser's words quote the name: one it refuses is its fault to name, before any key.
    if !is_kebab_id(name) {
        return;
    }
    let (url, credential) = (
        "base_url: \"https://api.example.com\"",
        "credential: { source: env, key: K }",
    );
    let required: [(&[&str], String); 3] = [
        (&["base_url"], credential.to_owned()),
        (&["credential"], url.to_owned()),
        (&["http", "mcp"], format!("{url}, {credential}")),
    ];
    for (one_of, others) in required {
        if one_of.iter().all(|key| keys.get_node(key).is_none()) {
            let sample = format!("nika: p\nconnections: {{ {name}: {{ {others} }} }}\n");
            found.extend(worded_by_the_parser(&sample, line_of(connection.span())));
        }
    }
}

/// What the parser says of `sample`, a file whose only fault is an absent key, put at `line` of
/// the file being read: the words and the fix of each required key live in the parser alone.
fn worded_by_the_parser(sample: &str, line: Option<usize>) -> Option<ProjectError> {
    let said = parse(sample).err()?;
    Some(ProjectError::at(
        said.kind(),
        said.detail(),
        said.remedy(),
        line,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `(line, detail)` of every fault of `text`.
    fn faults(text: &str) -> Vec<(Option<usize>, String)> {
        (refusals(text).iter())
            .map(|fault| (fault.line(), fault.detail().to_owned()))
            .collect()
    }

    #[test]
    fn a_beat_without_two_required_keys_gets_both_in_one_reading() {
        let text = "nika: p\narm:\n  - workflow: w.nika\n    cadence: \"TZ=UTC 0 8 * * *\"\n";
        let got = refusals(text);
        let details: Vec<&str> = got.iter().map(ProjectError::detail).collect();
        assert_eq!(details.len(), 2, "{details:?}");
        assert!(
            details[0].starts_with("`plafond:` absent — "),
            "{details:?}"
        );
        assert!(details[1].starts_with("`manqué:` absent — "), "{details:?}");
        assert!(got[1].remedy().starts_with("manqué: rattraper"), "{got:?}");
        assert_eq!(got[0].line(), got[1].line(), "both sit on the beat");
        assert_eq!(
            Some(&got[0]),
            parse(text).err().as_ref(),
            "the parser's own"
        );
    }

    #[test]
    fn every_unknown_key_of_every_block_is_named_in_the_files_order() {
        let text = "\
nika: p
celing: 0.50
traces: { keep: 30d, depth: 2 }
registry: { flor: verified }
arm:
  - workflow: w.nika
    cadance: \"TZ=UTC 0 8 * * *\"
    plafond: 0.10
    manqué: sauter
connections:
  api:
    base_url: \"https://api.example.com/v1\"
    credential: { source: env, key: API_TOKEN, scope: all }
    http: { header: \"X-Api-Token\", name: x }
    header: { }
";
        let got = faults(text);
        let unknown = |line, key: &str| (Some(line), format!("unknown key `{key}`"));
        for fault in [
            unknown(2, "celing"),
            unknown(3, "depth"),
            unknown(4, "flor"),
            unknown(7, "cadance"),
            unknown(13, "scope"),
            unknown(14, "name"),
            unknown(15, "header"),
        ] {
            assert!(got.contains(&fault), "{fault:?} in {got:?}");
        }
        for absent in ["`registry:` carries no `floor` — ", "`cadence:` absent — "] {
            assert!(
                got.iter().any(|(_, detail)| detail.starts_with(absent)),
                "{absent} in {got:?}"
            );
        }
        assert!(got.is_sorted_by_key(|(line, _)| *line), "{got:?}");
        assert_eq!(got.len(), 9, "{got:?}");
    }

    /// A connection says every key it lacks at once, beside a key it should not hold, each in the
    /// parser's words; one whose name is refused says its name first.
    #[test]
    fn a_connection_names_every_required_key_it_lacks() {
        let named = |connection: &str| -> Vec<(Option<usize>, String)> {
            faults(&format!("nika: p\nconnections:\n  {connection}\n"))
        };
        let on = |detail: &str| (Some(3), format!("`connections.crm` {detail}"));
        let (url, credential, nowhere) = (
            on("has no `base_url:`"),
            on("has no `credential:`"),
            on("presents its credential nowhere"),
        );
        let both = [url.clone(), credential.clone(), nowhere.clone()];
        assert_eq!(named("crm: {}"), both);
        assert_eq!(
            named("crm: { foo: 1 }"),
            [&[(Some(3), "unknown key `foo`".to_owned())][..], &both].concat()
        );
        assert_eq!(
            named("crm: { base_url: \"https://a.example.com\" }"),
            [credential, nowhere.clone()]
        );
        assert_eq!(
            named("crm: { credential: { source: env, key: K }, http: { header: X-Key } }"),
            [url]
        );
        assert_eq!(
            named(
                "crm: { base_url: \"https://a.example.com\", credential: { source: env, key: K } }"
            ),
            [nowhere]
        );
        let bad_name = named("CRM: {}");
        assert!(
            matches!(bad_name.as_slice(), [(Some(3), one)] if one.starts_with("`connections.CRM` — ")),
            "{bad_name:?}"
        );
    }

    #[test]
    fn a_file_without_its_name_says_so_beside_its_other_faults() {
        let got = faults("ceiling: 0.50\ntrace: 1\n");
        assert_eq!(got.len(), 2, "{got:?}");
        assert!(got[0].1.starts_with("`nika:` absent"), "{got:?}");
        assert_eq!(got[1], (Some(2), "unknown key `trace`".to_owned()));
    }

    /// The parser's first refusal is always in the list, whatever its kind, and a text it admits
    /// has none.
    #[test]
    fn the_list_is_empty_exactly_when_the_parser_admits_and_holds_its_refusal_otherwise() {
        let sound = "nika: p\nceiling: 0.50\narm:\n  - { workflow: w.nika, cadence: \"TZ=UTC 0 8 * * *\", plafond: 1.00, manqué: sauter }\n";
        for text in ["", "# only a comment\n", "{}", sound] {
            assert!(parse(text).is_ok() && refusals(text).is_empty(), "{text:?}");
        }
        for text in [
            "nika: p\nceiling: \"0.50\"\nfoo: 1\n",
            "nika: v1\nfoo: 1\n",
            "nika: p\ntraces: {}\n",
            "nika: p\narm: 3\nfoo: 1\n",
            "nika: p\narm: [ 1 ]\n",
            "nika: p\nnika: q\n",
            "- a list\n",
            "nika: [\n",
            "nika: p\nconnections: { API: {} }\nfoo: 1\n",
        ] {
            let first = parse(text).expect_err(text);
            let got = refusals(text);
            assert!(got.contains(&first), "{text:?}: {got:?}");
            if text.contains("foo") {
                assert_eq!(got.len(), 2, "{text:?}: {got:?}");
            }
        }
    }
}
