// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A settings file that holds nothing (no byte, or blanks only) has
//! nothing to lose, and a host can leave one behind: every writer fills
//! it and calls that an update, since the file was there. Text a writer
//! cannot parse is the person's, however short: refused with its reason,
//! or handed back as a snippet, and byte-identical either way.

use serde_json::json;

use super::*;

/// A throwaway home and project, gone with the value.
struct Room {
    _keep: tempfile::TempDir,
    home: PathBuf,
    project: PathBuf,
}

impl Room {
    fn new() -> Self {
        let keep = tempfile::Builder::new()
            .prefix("nika-wire-empty-")
            .tempdir()
            .expect("room");
        let room = Self {
            home: keep.path().join("home"),
            project: keep.path().join("project"),
            _keep: keep,
        };
        for folder in [&room.home, &room.project] {
            std::fs::create_dir_all(folder).expect("folder");
        }
        room
    }

    /// Put `body` in the settings file of `target` and return its path.
    fn seed(&self, target: WireTarget, body: &str) -> PathBuf {
        let path = config_path(target, Some(&self.home), &self.project).expect("path");
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(&path, body).expect("seed");
        path
    }

    fn project(&self) -> &str {
        self.project.to_str().expect("utf8")
    }
}

/// What a writer does with the settings file of `target` once it holds
/// `body`, by name: the preview, then the run, with the bytes after each.
/// What a run wrote must read as wired, to the writer and to the probe.
fn wired_over(target: WireTarget, body: &str) -> [(Result<WireAction, String>, String); 2] {
    let room = Room::new();
    let path = room.seed(target, body);
    let outcomes = [true, false].map(|dry_run| {
        let action = wire_one(target, Some(&room.home), room.project(), dry_run);
        (action, std::fs::read_to_string(&path).expect("read"))
    });
    if outcomes[1].1 != body {
        let again = wire_one(target, Some(&room.home), room.project(), false);
        assert!(
            matches!(again, Ok(WireAction::Current(_))),
            "{}: {again:?}",
            target.id()
        );
        assert_eq!(reads(target, &path), (true, false), "{}", target.id());
    }
    outcomes
}

/// Every writer fills a file that holds nothing, JSON, JSONC, TOML and
/// YAML alike, in the preview and in the run.
#[test]
fn every_writer_fills_a_settings_file_that_holds_nothing() {
    for target in expand_target(WireTarget::All) {
        let id = target.id();
        for blank in ["", " \n\t\r\n"] {
            let [(plan, previewed), (done, written)] = wired_over(target, blank);
            assert!(
                matches!(plan, Ok(WireAction::Updated(_))),
                "{id} {blank:?}: {plan:?}"
            );
            assert_eq!(previewed, blank, "{id}: a preview never writes");
            assert!(
                matches!(done, Ok(WireAction::Updated(_))),
                "{id} {blank:?}: {done:?}"
            );
            assert_ne!(written, blank, "{id} {blank:?}: the run fills the file");
        }
    }
}

/// Text a writer cannot parse is still refused with its reason, or
/// handed back as a snippet by the writers that never rewrite a file
/// they cannot round-trip, and left byte-identical.
#[test]
fn every_writer_leaves_a_settings_file_it_cannot_parse() {
    const BROKEN: &str = "{\"theme\":";
    for target in expand_target(WireTarget::All) {
        let id = target.id();
        let refusal = match target {
            WireTarget::Codex | WireTarget::Grok => Some("malformed TOML"),
            WireTarget::Zed | WireTarget::Amp | WireTarget::Hermes => None,
            _ => Some("malformed JSON"),
        };
        for (action, after) in wired_over(target, BROKEN) {
            match refusal {
                Some(reason) => assert!(
                    action.as_ref().is_err_and(|why| why.contains(reason)),
                    "{id}: {action:?}"
                ),
                None => assert!(
                    matches!(action, Ok(WireAction::Manual(_))),
                    "{id}: {action:?}"
                ),
            }
            assert_eq!(after, BROKEN, "{id}: left as it is");
        }
    }
}

/// Under `detected` an empty settings file is a host that is there and
/// not wired yet, never a refusal: the preview plans its update, the run
/// writes it, exit OK both times.
#[test]
fn detected_fills_a_settings_file_that_holds_nothing() {
    let room = Room::new();
    let path = room.seed(WireTarget::Gemini, "");

    let plan = run_in(
        WireTarget::Detected,
        Some(&room.home),
        room.project(),
        WireOptions {
            dry_run: true,
            ..WireOptions::default()
        },
    );
    assert_eq!(plan.code, crate::output::exit::OK, "{plan:?}");
    assert_eq!(
        plan.text,
        format!(
            "dry-run · plan only · nothing written\n\
             + would update gemini: {}\n\
             → re-run without --dry-run to apply",
            path.display()
        )
    );
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "");

    let out = run_in(
        WireTarget::Detected,
        Some(&room.home),
        room.project(),
        WireOptions::default(),
    );
    assert_eq!(out.code, crate::output::exit::OK, "{out:?}");
    assert_eq!(out.text, format!("✔ updated gemini: {}", path.display()));
    assert_eq!(
        read_json(&path),
        Ok(json!({"mcpServers": {"nika": {"command": "nika", "args": ["mcp"]}}}))
    );
}
