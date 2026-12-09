// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The environment values a standing consent record that admits agents binds (spec 10, standing
//! consent (b)): those the run can read or pass on. A record keeps their names and one keyed
//! digest of their values, taken in the granting person's own process; a later run whose values
//! differ is not let through by it.
//!
//! The names are: each secret read from the environment (`secrets:` with `source: env`), the
//! variable of each connection whose credential is read from the environment, both rungs of the
//! key ladder of each provider the run's models resolve to and of each provider a media built-in
//! it may call reads, each name `permits.env` grants, and `HOME`. The program search path is not
//! bound. A workflow with a task on a seat is never opened to agents, so what a seat's
//! application is passed is not listed here.

use std::collections::BTreeSet;
use std::ffi::OsString;

use nika_providers::{ExecutionAccessPlan, LaneVerdict};
use nika_schema::raw::RawWorkflow;
use nika_schema::types::SecretSource;
use nika_vocab::project::ConnectionCredential;

/// The operator's home folder: bound for every record that admits agents.
const HOME: &str = "HOME";
/// The program search path: never bound (hosts change it).
const SEARCH_PATH: &str = "PATH";

/// The media built-ins that send, each with the providers whose keys it reads, by key ladder:
/// the provider's id and its conventional variable.
const MEDIA_KEYS: [(&str, &[(&str, &str)]); 2] = [
    (
        "nika:image_generate",
        &[
            ("openai", "OPENAI_API_KEY"),
            ("gemini", "GEMINI_API_KEY"),
            ("xai", "XAI_API_KEY"),
            ("image_local", "NIKA_IMAGE_LOCAL_API_KEY"),
        ],
    ),
    (
        "nika:tts_generate",
        &[
            ("openai", "OPENAI_API_KEY"),
            ("elevenlabs", "ELEVENLABS_API_KEY"),
            ("tts_local", "NIKA_TTS_LOCAL_API_KEY"),
        ],
    ),
];

/// The names of the environment values a run of `wf` can read or pass on, under its access
/// `plan` and the project's `connections`: sorted, each once, `PATH` never.
pub(crate) fn bound_names(
    wf: &RawWorkflow,
    plan: &ExecutionAccessPlan,
    connections: &nika_check::ConnectionMap,
) -> Vec<String> {
    let mut names = BTreeSet::from([HOME.to_owned()]);
    for (_, secret) in &wf.secrets {
        if secret.value.source == SecretSource::Env {
            names.insert(secret.value.key.clone());
        }
    }
    for name in connections.names() {
        if let Some(ConnectionCredential::Env { key }) =
            connections.get(name).map(|c| &c.credential)
        {
            names.insert(key.clone());
        }
    }
    let ladder = |names: &mut BTreeSet<String>, id: &str, conventional: &str| {
        names.insert(format!("NIKA_{}_API_KEY", id.to_uppercase()));
        if !conventional.is_empty() {
            names.insert(conventional.to_owned());
        }
    };
    for verdict in plan.lanes.values() {
        if let LaneVerdict::Admitted(lane) = verdict {
            let id = lane.plan.provider.as_str();
            let row = (nika_catalog::all_providers().iter()).find(|row| row.id == id);
            ladder(&mut names, id, row.map_or("", |row| row.env_var));
        }
    }
    if let Some(permits) = wf.permits.as_ref().map(|permits| &permits.value) {
        for (tool, keys) in MEDIA_KEYS {
            if permits.allows_tool(tool) {
                for (id, conventional) in keys {
                    ladder(&mut names, id, conventional);
                }
            }
        }
        names.extend(permits.env.iter().flatten().cloned());
    }
    names.remove(SEARCH_PATH);
    names.into_iter().collect()
}

/// The values `names` hold in `lookup`, as bytes, `None` for an unset one.
pub(crate) fn values_in(
    names: &[String],
    lookup: impl Fn(&str) -> Option<OsString>,
) -> Vec<(String, Option<Vec<u8>>)> {
    (names.iter())
        .map(|name| {
            let value = lookup(name).map(|value| value.as_encoded_bytes().to_vec());
            (name.clone(), value)
        })
        .collect()
}

/// The keyed digest of `names` as this process's environment holds them (the values are read by
/// name, hashed under `key` and dropped; none is printed).
pub(crate) fn digest(key: &[u8; 32], names: &[String]) -> String {
    #[allow(clippy::disallowed_methods)] // read by name, keyed, never printed
    fn lookup(name: &str) -> Option<OsString> {
        std::env::var_os(name)
    }
    nika_dap::consent::env_digest(key, &values_in(names, lookup))
}

/// Whether `names` can be written as the opening frame's `standing_env`: comma-joined, so no
/// name may hold a comma or be empty.
pub(crate) fn writable(names: &[String]) -> bool {
    (names.iter()).all(|name| !name.is_empty() && !name.contains(','))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn parsed(yaml: &str) -> RawWorkflow {
        nika_schema::parse(
            yaml,
            nika_schema::FileId::new(0),
            nika_schema::ParseMode::Strict,
        )
        .expect("fixture parses")
    }

    /// The secrets read from the environment, the names `permits.env` grants, the media
    /// built-ins' key ladders and `HOME` are bound; a file secret and `PATH` are not.
    #[test]
    fn the_bound_names_are_what_the_run_can_read_or_pass_on() {
        let wf = parsed(concat!(
            "nika: e\n",
            "secrets:\n",
            "  hook: { source: env, key: REPORT_HOOK }\n",
            "  token: { source: file, path: ./token.txt }\n",
            "permits:\n",
            "  tools: [\"nika:prompt\", \"nika:image_generate\"]\n",
            "  env: [\"LANG\", \"PATH\"]\n",
            "tasks:\n",
            "  ask:\n",
            "    invoke: { tool: \"nika:prompt\", args: { mode: confirm, message: \"go?\" } }\n",
        ));
        let names = bound_names(
            &wf,
            &ExecutionAccessPlan::default(),
            &nika_check::ConnectionMap::not_read(),
        );
        assert_eq!(
            names,
            [
                "GEMINI_API_KEY",
                "HOME",
                "LANG",
                "NIKA_GEMINI_API_KEY",
                "NIKA_IMAGE_LOCAL_API_KEY",
                "NIKA_OPENAI_API_KEY",
                "NIKA_XAI_API_KEY",
                "OPENAI_API_KEY",
                "REPORT_HOOK",
                "XAI_API_KEY",
            ]
        );
        assert!(writable(&names));
    }

    /// A workflow that reads nothing from the environment binds the home folder alone.
    #[test]
    fn a_workflow_that_reads_no_environment_binds_its_home() {
        let wf = parsed(concat!(
            "nika: h\n",
            "permits: { tools: [\"nika:prompt\"] }\n",
            "tasks:\n",
            "  ask:\n",
            "    invoke: { tool: \"nika:prompt\", args: { mode: confirm, message: \"go?\" } }\n",
        ));
        let names = bound_names(
            &wf,
            &ExecutionAccessPlan::default(),
            &nika_check::ConnectionMap::not_read(),
        );
        assert_eq!(names, ["HOME"]);
    }

    /// A connection whose credential is read from the environment binds its variable, a file
    /// credential binds none, and each model's provider binds both rungs of its key ladder.
    #[test]
    fn connections_and_model_providers_bind_their_keys() {
        use nika_providers::{LaneVerdict, ResolvedLane};
        use nika_types::access::{AccessClass, AccessPlan, BillingClass};
        let project = nika_vocab::project::parse(concat!(
            "nika: p\n",
            "connections:\n",
            "  api:\n",
            "    base_url: \"https://api.example.com/v1\"\n",
            "    credential: { source: env, key: API_TOKEN }\n",
            "    http: { header: \"X-Api-Token\" }\n",
            "  files:\n",
            "    base_url: \"https://files.example.com\"\n",
            "    credential: { source: file, path: ./keys/files }\n",
            "    http: { header: \"X-Api-Token\" }\n",
        ))
        .expect("project parses");
        let connections = nika_check::ConnectionMap::from_project("nika.yaml", &project);
        let lane = |model: &str, provider: &str| {
            let plan = AccessPlan::new(
                model,
                provider,
                "api",
                AccessClass::Api,
                BillingClass::Unknown,
                false,
                Vec::new(),
            );
            LaneVerdict::Admitted(ResolvedLane::new(plan, 1))
        };
        let plan = ExecutionAccessPlan::new(
            std::collections::BTreeMap::from([
                (
                    "anthropic/claude".to_owned(),
                    lane("anthropic/claude", "anthropic"),
                ),
                ("mock/echo".to_owned(), lane("mock/echo", "mock")),
            ]),
            None,
            None,
            None,
        );
        let wf = parsed(concat!(
            "nika: c\n",
            "permits: { tools: [\"nika:prompt\"] }\n",
            "tasks:\n",
            "  ask:\n",
            "    invoke: { tool: \"nika:prompt\", args: { mode: confirm, message: \"go?\" } }\n",
        ));
        assert_eq!(
            bound_names(&wf, &plan, &connections),
            [
                "ANTHROPIC_API_KEY",
                "API_TOKEN",
                "HOME",
                "NIKA_ANTHROPIC_API_KEY",
                "NIKA_MOCK_API_KEY",
            ]
        );
    }

    /// The values are read by name through the lookup; an unset one is absent, an empty one is
    /// not, and the digest follows each.
    #[test]
    fn the_values_are_read_by_name_and_their_digest_follows_them() {
        let names = vec!["HOME".to_owned(), "REPORT_HOOK".to_owned()];
        let env = |hook: Option<&'static str>| {
            move |name: &str| match name {
                "HOME" => Some(OsString::from("/home/a")),
                "REPORT_HOOK" => hook.map(OsString::from),
                _ => None,
            }
        };
        let set = values_in(&names, env(Some("https://hooks.example/a")));
        assert_eq!(
            set,
            [
                ("HOME".to_owned(), Some(b"/home/a".to_vec())),
                (
                    "REPORT_HOOK".to_owned(),
                    Some(b"https://hooks.example/a".to_vec())
                ),
            ]
        );
        let unset = values_in(&names, env(None));
        assert_eq!(unset[1], ("REPORT_HOOK".to_owned(), None));
        let empty = values_in(&names, env(Some("")));
        assert_eq!(empty[1], ("REPORT_HOOK".to_owned(), Some(Vec::new())));
        let key = [3; 32];
        let digests: BTreeSet<String> = [&set, &unset, &empty]
            .into_iter()
            .map(|values| nika_dap::consent::env_digest(&key, values))
            .collect();
        assert_eq!(digests.len(), 3, "each environment its own digest");
    }

    #[test]
    fn a_name_with_a_comma_cannot_be_written() {
        assert!(writable(&["HOME".to_owned()]));
        assert!(!writable(&["A,B".to_owned()]));
        assert!(!writable(&[String::new()]));
    }
}
