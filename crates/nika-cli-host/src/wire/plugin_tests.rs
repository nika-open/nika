// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A host whose nika plugin already serves the oracle is current to
//! `detected`, which names the plugin's declaration and writes nothing. A
//! host named by hand is still written, and told. Every fact the reading
//! rests on is taken away in turn: without one of them the plan is the
//! one `wire` has always made.

use serde_json::json;

use super::plugin::planted;
use super::*;

/// The two hosts that start a plugin's MCP server on their own.
const HOSTS: [WireTarget; 2] = [WireTarget::Claude, WireTarget::Codex];

/// A Claude Code file with a life of its own and no server in it.
const CLAUDE_BARE: &str = r#"{"numStartups": 3}"#;

/// A kit that still declares the argv `wire` migrates away from.
const OLD_ARGV_KIT: &str =
    r#"{"mcpServers": {"nika": {"command": "nika", "args": ["mcp", "serve", "--stdio"]}}}"#;

/// A kit whose entry launches nothing.
const NO_COMMAND_KIT: &str = r#"{"mcpServers": {"nika": {"command": "", "args": ["mcp"]}}}"#;

const PLAN_HEAD: &str = "dry-run · plan only · nothing written";
const PLAN_TAIL: &str = "→ re-run without --dry-run to apply";

/// A throwaway home and project, gone with the value.
struct Machine {
    _keep: tempfile::TempDir,
    home: PathBuf,
    project: PathBuf,
}

impl Machine {
    fn new() -> Self {
        let keep = tempfile::Builder::new()
            .prefix("nika-wire-plugin-")
            .tempdir()
            .expect("machine");
        let machine = Self {
            home: keep.path().join("home"),
            project: keep.path().join("project"),
            _keep: keep,
        };
        for folder in [&machine.home, &machine.project] {
            std::fs::create_dir_all(folder).expect("folder");
        }
        machine
    }

    /// The file `wire` writes for `target`.
    fn path(&self, target: WireTarget) -> PathBuf {
        config_path(target, Some(&self.home), &self.project).expect("path")
    }

    /// Put `body` in the file `wire` writes for `target`.
    fn host(&self, target: WireTarget, body: &str) -> PathBuf {
        let path = self.path(target);
        planted::write(&path, body);
        path
    }

    /// Where the plugin declares the oracle for `target`, if it serves it.
    fn served(&self, target: WireTarget) -> Option<PathBuf> {
        plugin::serves(target, &self.path(target), Some(&self.home), &self.project)
    }

    fn wire(&self, target: WireTarget, dry_run: bool) -> VerbOutput {
        run_in(
            target,
            Some(&self.home),
            self.project.to_str().expect("utf8"),
            WireOptions {
                dry_run,
                ..WireOptions::default()
            },
        )
    }

    fn user_settings(&self) -> PathBuf {
        self.home.join(".claude").join("settings.json")
    }

    fn project_settings(&self, name: &str) -> PathBuf {
        self.project.join(".claude").join(name)
    }

    fn registry(&self) -> PathBuf {
        self.home
            .join(".claude")
            .join("plugins")
            .join("installed_plugins.json")
    }

    fn codex_cache(&self) -> PathBuf {
        self.home
            .join(".codex")
            .join("plugins")
            .join("cache")
            .join("nika")
            .join("nika")
    }
}

/// A machine where the plugin serves `target` and the host's own file
/// holds no entry: the machine, that file, and the plugin's declaration.
fn served_machine(target: WireTarget) -> (Machine, PathBuf, PathBuf) {
    let machine = Machine::new();
    let (host, declared) = match target {
        WireTarget::Claude => (
            machine.host(target, CLAUDE_BARE),
            planted::claude(&machine.home),
        ),
        WireTarget::Codex => (
            machine.host(target, planted::CODEX_ENABLED),
            planted::codex_cache(&machine.home, "0.126.1"),
        ),
        other => unreachable!("{other:?} has no plugin reading"),
    };
    (machine, host, declared)
}

fn plan_of(line: &str) -> String {
    format!("{PLAN_HEAD}\n{line}\n{PLAN_TAIL}")
}

fn enables(on: &Value) -> String {
    json!({"enabledPlugins": {"nika@nika": on}}).to_string()
}

/// `detected` plans the update it has always planned for `target`.
fn plans_the_update(machine: &Machine, target: WireTarget, why: &str) {
    let id = target.id();
    assert_eq!(machine.served(target), None, "{id}: {why}");
    let plan = machine.wire(WireTarget::Detected, true);
    assert_eq!(
        plan.text,
        plan_of(&format!(
            "+ would update {id}: {}",
            machine.path(target).display()
        )),
        "{id}: {why}"
    );
}

/// The plugin serves the host and the host's own file holds no entry:
/// `detected` reports it current, names the file where the plugin
/// declares the oracle, and writes nothing, in the preview and in the run.
#[test]
fn detected_leaves_a_host_its_plugin_serves() {
    for target in HOSTS {
        let id = target.id();
        let (machine, host, declared) = served_machine(target);
        let before = std::fs::read_to_string(&host).expect("read");
        assert_eq!(machine.served(target), Some(declared.clone()), "{id}");
        let line = format!(
            "· current {id}: served by the nika plugin ({})",
            declared.display()
        );

        let plan = machine.wire(WireTarget::Detected, true);
        assert_eq!(plan.code, crate::output::exit::OK, "{id}: {plan:?}");
        assert_eq!(plan.text, plan_of(&line), "{id}");

        let done = machine.wire(WireTarget::Detected, false);
        assert_eq!(done.code, crate::output::exit::OK, "{id}: {done:?}");
        assert_eq!(done.text, line, "{id}");
        assert_eq!(
            std::fs::read_to_string(&host).expect("read"),
            before,
            "{id}: nothing is written"
        );
    }
}

/// Without the plugin nothing changes: the host is planned, then written,
/// and reads wired from its own file.
#[test]
fn detected_still_wires_a_host_with_no_plugin() {
    let bare = [
        (WireTarget::Claude, CLAUDE_BARE),
        (WireTarget::Codex, "model = \"gpt\"\n"),
    ];
    for (target, body) in bare {
        let id = target.id();
        let machine = Machine::new();
        let host = machine.host(target, body);
        plans_the_update(&machine, target, "no plugin");

        let done = machine.wire(WireTarget::Detected, false);
        assert_eq!(done.code, crate::output::exit::OK, "{id}: {done:?}");
        assert_eq!(
            done.text,
            format!("✔ updated {id}: {}", host.display()),
            "{id}"
        );
        assert_eq!(reads(target, &host), (true, false), "{id}");
    }
}

/// A host a person names is wired as asked, and the verdict says the
/// plugin already serves it, in the preview and in the run. Once the
/// entry is there, the host's own file is what answers.
#[test]
fn a_host_named_by_hand_is_wired_and_told_the_plugin_serves_it() {
    for target in HOSTS {
        let id = target.id();
        let (machine, host, declared) = served_machine(target);
        let said = format!(
            "{id}: {} — the nika plugin already serves this server ({})",
            host.display(),
            declared.display()
        );

        let plan = machine.wire(target, true);
        assert_eq!(plan.code, crate::output::exit::OK, "{id}: {plan:?}");
        assert_eq!(
            plan.text,
            plan_of(&format!("+ would update {said}")),
            "{id}"
        );
        assert_eq!(machine.served(target), Some(declared), "{id}: a preview");

        let done = machine.wire(target, false);
        assert_eq!(done.code, crate::output::exit::OK, "{id}: {done:?}");
        assert_eq!(done.text, format!("✔ updated {said}"), "{id}");
        assert_eq!(reads(target, &host), (true, false), "{id}");

        assert_eq!(machine.served(target), None, "{id}: the entry answers");
        let again = machine.wire(WireTarget::Detected, true);
        assert_eq!(
            again.text,
            plan_of(&format!("· current {id}: {}", host.display())),
            "{id}"
        );
    }
    let (machine, host, _) = served_machine(WireTarget::Codex);
    let _ = machine.wire(WireTarget::Codex, false);
    let written = std::fs::read_to_string(&host).expect("read");
    assert!(
        written.starts_with(planted::CODEX_ENABLED),
        "the plugin table is kept as it was: {written}"
    );
}

/// An entry in the host's own file keeps its own reading, plugin or not:
/// ours is current at that file, the old argv is migrated, and an entry
/// that runs something else is rewritten with no word about the plugin.
#[test]
fn an_entry_in_the_host_file_keeps_its_own_reading() {
    let entries = [
        (r#"["mcp"]"#, "· current {host}"),
        (
            r#"["mcp", "serve", "--stdio"]"#,
            "+ would migrate {host} (`mcp serve --stdio` → `mcp`)",
        ),
        (r#"["serve"]"#, "+ would update {host}"),
    ];
    for target in HOSTS {
        let id = target.id();
        for (args, line) in entries {
            let (machine, host, _) = served_machine(target);
            let body = match target {
                WireTarget::Claude => format!(
                    r#"{{"numStartups": 3, "mcpServers": {{"nika": {{"command": "nika", "args": {args}}}}}}}"#
                ),
                _ => format!(
                    "{}\n[mcp_servers.nika]\ncommand = \"nika\"\nargs = {args}\n",
                    planted::CODEX_ENABLED
                ),
            };
            planted::write(&host, &body);
            assert_eq!(machine.served(target), None, "{id} {args}");
            let expected = line.replace("{host}", &format!("{id}: {}", host.display()));
            for door in [WireTarget::Detected, target] {
                let plan = machine.wire(door, true);
                assert_eq!(plan.text, plan_of(&expected), "{id} {args} {door:?}");
            }
        }
    }
}

/// A server table that is not one is the writer's to refuse, with the
/// plugin as without it: the host is skipped and left as it is.
#[test]
fn a_server_table_that_is_not_one_is_still_refused() {
    let broken = [
        (WireTarget::Claude, r#"{"mcpServers": "none"}"#.to_owned()),
        (
            WireTarget::Codex,
            format!("mcp_servers = \"none\"\n{}", planted::CODEX_ENABLED),
        ),
    ];
    for (target, body) in broken {
        let id = target.id();
        let (machine, host, _) = served_machine(target);
        planted::write(&host, &body);
        assert_eq!(machine.served(target), None, "{id}");
        let plan = machine.wire(WireTarget::Detected, true);
        assert_eq!(plan.code, crate::output::exit::ENV, "{id}: {plan:?}");
        assert!(
            plan.text.contains(&format!("✖ skipped {id}: ")),
            "{id}: {}",
            plan.text
        );
        assert_eq!(std::fs::read_to_string(&host).expect("read"), body, "{id}");
    }
}

/// Claude Code's `enabledPlugins` merges key by key: the project's local
/// settings decide before the project's, and the project's before the
/// user's. The highest file that names the plugin is the one that counts.
#[test]
fn claude_code_reads_the_highest_settings_file_that_names_the_plugin() {
    let (on, off) = (json!(true), json!(false));
    // (user, project, local) → served
    let cases = [
        (Some(&on), None, None, true),
        (Some(&off), None, None, false),
        (None, None, None, false),
        (None, Some(&on), None, true),
        (Some(&off), Some(&on), None, true),
        (Some(&on), Some(&off), None, false),
        (Some(&off), None, Some(&on), true),
        (Some(&on), Some(&on), Some(&off), false),
        (None, Some(&off), Some(&on), true),
    ];
    for (user, project, local, served) in cases {
        let (machine, _, declared) = served_machine(WireTarget::Claude);
        let silent = r#"{"enabledPlugins": {"other@market": true}}"#.to_owned();
        let said = |value: Option<&Value>| value.map_or(silent.clone(), enables);
        planted::write(&machine.user_settings(), &said(user));
        planted::write(&machine.project_settings("settings.json"), &said(project));
        planted::write(
            &machine.project_settings("settings.local.json"),
            &said(local),
        );
        assert_eq!(
            machine.served(WireTarget::Claude),
            served.then_some(declared),
            "user {user:?} · project {project:?} · local {local:?}"
        );
    }
}

/// Each fact the Claude Code reading rests on, taken away in turn. The
/// answer is no, and `detected` plans the update it has always planned.
#[test]
fn claude_code_is_not_served_once_a_fact_is_missing() {
    type Break = fn(&Machine, &Path);
    let cases: [(&str, Break); 12] = [
        ("no settings file is there", |machine, _| {
            std::fs::remove_file(machine.user_settings()).expect("remove");
        }),
        ("the user's settings do not read as JSON", |machine, _| {
            planted::write(&machine.user_settings(), r#"{"enabledPlugins": "#);
        }),
        ("the plugin is named with a word", |machine, _| {
            planted::write(&machine.user_settings(), &enables(&json!("yes")));
        }),
        (
            "a local file that does not read hides what it says",
            |machine, _| {
                planted::write(&machine.project_settings("settings.local.json"), "{");
            },
        ),
        ("no registry is there", |machine, _| {
            std::fs::remove_file(machine.registry()).expect("remove");
        }),
        (
            "the registry lists the plugin as one object",
            |machine, _| {
                let listed = json!({"plugins": {"nika@nika": {"scope": "user"}}});
                planted::write(&machine.registry(), &listed.to_string());
            },
        ),
        (
            "the install is a project's, not the user's",
            |machine, declared| {
                let install = declared.parent().expect("install").display().to_string();
                let listed = json!({"plugins": {"nika@nika": [
                    {"scope": "project", "projectPath": "/somewhere", "installPath": install},
                ]}});
                planted::write(&machine.registry(), &listed.to_string());
            },
        ),
        (
            "the install path is outside the plugins folder",
            |machine, _| {
                let install = machine.home.join("elsewhere");
                planted::write(&install.join(".mcp.json"), &planted::kit_declaration());
                let listed = json!({"plugins": {"nika@nika": [
                    {"scope": "user", "installPath": install.display().to_string()},
                ]}});
                planted::write(&machine.registry(), &listed.to_string());
            },
        ),
        (
            "the install path steps back out of the plugins folder",
            |machine, _| {
                let plugins = machine.home.join(".claude").join("plugins");
                planted::write(
                    &machine.home.join(".claude").join("out").join(".mcp.json"),
                    &planted::kit_declaration(),
                );
                let install = plugins.join("..").join("out");
                assert!(install.join(".mcp.json").exists(), "the file is reachable");
                let listed = json!({"plugins": {"nika@nika": [
                    {"scope": "user", "installPath": install.display().to_string()},
                ]}});
                planted::write(&machine.registry(), &listed.to_string());
            },
        ),
        ("the installed copy declares nothing", |_, declared| {
            std::fs::remove_file(declared).expect("remove");
        }),
        ("the installed copy declares the old argv", |_, declared| {
            planted::write(declared, OLD_ARGV_KIT);
        }),
        ("the installed copy names no command", |_, declared| {
            planted::write(declared, NO_COMMAND_KIT);
        }),
    ];
    for (why, take_away) in cases {
        let (machine, _, declared) = served_machine(WireTarget::Claude);
        take_away(&machine, &declared);
        plans_the_update(&machine, WireTarget::Claude, why);
    }
}

/// The same for Codex, whose one file says whether the plugin is enabled
/// and whose cache says what the next session loads.
#[test]
fn codex_is_not_served_once_a_fact_is_missing() {
    type Break = fn(&Machine, &Path);
    let cases: [(&str, Break); 6] = [
        ("the plugin is turned off", |machine, _| {
            let off = "[plugins.\"nika@nika\"]\nenabled = false\n";
            planted::write(&machine.path(WireTarget::Codex), off);
        }),
        ("no plugin table is there", |machine, _| {
            planted::write(&machine.path(WireTarget::Codex), "model = \"gpt\"\n");
        }),
        ("the table does not say enabled", |machine, _| {
            let quiet = "[plugins.\"nika@nika\"]\nrelease = \"x\"\n";
            planted::write(&machine.path(WireTarget::Codex), quiet);
        }),
        ("enabled is a word", |machine, _| {
            let word = "[plugins.\"nika@nika\"]\nenabled = \"true\"\n";
            planted::write(&machine.path(WireTarget::Codex), word);
        }),
        ("no copy is in the cache", |_, declared| {
            std::fs::remove_file(declared).expect("remove");
            std::fs::remove_dir(declared.parent().expect("version")).expect("remove");
        }),
        (
            "the copy the next session loads declares nothing",
            |machine, _| {
                planted::write(
                    &machine.codex_cache().join("0.127.0").join("README.md"),
                    "kit",
                );
            },
        ),
    ];
    for (why, take_away) in cases {
        let (machine, _, declared) = served_machine(WireTarget::Codex);
        take_away(&machine, &declared);
        plans_the_update(&machine, WireTarget::Codex, why);
    }
}

/// The Codex cache keeps one folder per version of the kit: the highest
/// is the one read, since it is the one the next session loads.
#[test]
fn codex_reads_the_highest_version_in_the_cache() {
    let (machine, _, older) = served_machine(WireTarget::Codex);
    let newer = planted::codex_cache(&machine.home, "0.127.0");
    assert_ne!(older, newer);
    assert_eq!(machine.served(WireTarget::Codex), Some(newer));
}

/// A host file that holds nothing, or servers of its own and none of
/// ours, is still a host the plugin serves.
#[test]
fn a_host_file_with_no_entry_of_ours_is_served() {
    for body in ["", r#"{"mcpServers": {"other": {"command": "x"}}}"#] {
        let (machine, host, declared) = served_machine(WireTarget::Claude);
        planted::write(&host, body);
        assert_eq!(
            machine.served(WireTarget::Claude),
            Some(declared),
            "{body:?}"
        );
    }
    let (machine, host, declared) = served_machine(WireTarget::Codex);
    let body = format!(
        "{}\n[mcp_servers.other]\ncommand = \"x\"\n",
        planted::CODEX_ENABLED
    );
    planted::write(&host, &body);
    assert_eq!(machine.served(WireTarget::Codex), Some(declared));
}

/// The reading is these two hosts' alone, and it needs a home: with both
/// plugins planted, no other host is served, and neither is one of the
/// two when the home is unknown.
#[test]
fn only_these_two_hosts_are_read_and_only_with_a_home() {
    let machine = Machine::new();
    machine.host(WireTarget::Claude, CLAUDE_BARE);
    machine.host(WireTarget::Codex, planted::CODEX_ENABLED);
    planted::claude(&machine.home);
    planted::codex_cache(&machine.home, "0.126.1");
    for target in expand_target(WireTarget::All) {
        let host = machine.path(target);
        let served = plugin::serves(target, &host, Some(&machine.home), &machine.project);
        assert_eq!(served.is_some(), HOSTS.contains(&target), "{}", target.id());
        assert_eq!(
            plugin::serves(target, &host, None, &machine.project),
            None,
            "{}: no home",
            target.id()
        );
    }
}

/// A host file that is a link leading out of the home is refused before
/// anything is read, plugin or not.
#[cfg(unix)]
#[test]
fn a_host_file_linked_out_of_the_home_is_still_refused() {
    let (machine, host, _) = served_machine(WireTarget::Claude);
    let outside = machine.home.parent().expect("top").join("outside.json");
    std::fs::write(&outside, CLAUDE_BARE).expect("outside");
    std::fs::remove_file(&host).expect("remove");
    std::os::unix::fs::symlink(&outside, &host).expect("link");

    let plan = machine.wire(WireTarget::Detected, true);
    assert_eq!(plan.code, crate::output::exit::ENV, "{plan:?}");
    assert!(plan.text.contains("✖ skipped claude: "), "{}", plan.text);
    assert!(!plan.text.contains("served by"), "{}", plan.text);
    assert_eq!(
        std::fs::read_to_string(&outside).expect("read"),
        CLAUDE_BARE
    );
}

/// The kit this repository ships declares the server the reading looks
/// for, in the file it looks in: `.mcp.json` at the plugin's root, which
/// the Codex manifest names and Claude Code reads when a manifest names
/// none.
#[test]
fn the_shipped_kit_declares_the_oracle_where_the_reading_looks() {
    let declaration: Value = serde_json::from_str(&planted::kit_declaration()).expect("json");
    assert_eq!(
        json_argv(&declaration, "mcpServers"),
        Some(("nika".to_owned(), vec!["mcp".to_owned()]))
    );
    let manifest = |folder: &str| -> Value {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join(".agents")
            .join("plugins")
            .join("nika")
            .join(folder)
            .join("plugin.json");
        serde_json::from_str(&std::fs::read_to_string(path).expect("manifest")).expect("json")
    };
    assert_eq!(
        manifest(".codex-plugin").get("mcpServers"),
        Some(&json!("./.mcp.json"))
    );
    assert_eq!(manifest(".claude-plugin").get("mcpServers"), None);
}
