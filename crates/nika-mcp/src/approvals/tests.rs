// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use std::path::PathBuf;

use serde_json::json;

use super::*;

/// A project with a registry naming `alpha` and `beta` and a lockfile pinning both, and the
/// operator's home beside it; removed on drop.
struct Project(PathBuf);

impl Project {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("nika-approvals-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("project/.nika")).unwrap();
        std::fs::create_dir_all(dir.join("home")).unwrap();
        let project = Self(std::fs::canonicalize(&dir).unwrap());
        project.registry(&json!({"mcp_servers_format": 1, "servers": {
            "alpha": {"command": "alpha-srv"}, "beta": {"command": "beta-srv"}}}));
        project.pins(&json!({"mcp_pins_format": 1, "servers": {
            "alpha": {"tools": {"a": 1}}, "beta": {"tools": {"b": 1}}}}));
        project
    }

    fn root(&self) -> PathBuf {
        self.0.join("project")
    }

    fn home(&self) -> GuardHome {
        GuardHome::at(&self.0.join("home")).unwrap()
    }

    fn registry(&self, value: &serde_json::Value) {
        std::fs::write(self.root().join(SERVERS_PATH), value.to_string()).unwrap();
    }

    fn pins(&self, value: &serde_json::Value) {
        std::fs::write(self.root().join(PINS_PATH), value.to_string()).unwrap();
    }

    fn read(&self, file: &str) -> Option<String> {
        read_state_file(&self.root().join(file)).unwrap()
    }

    /// The recorder `nika mcp approve` opens once it resolved its server from the registry.
    fn recorder(&self) -> Result<ApprovalRecorder, PinError> {
        let registry = ServerRegistry::read(&self.root()).unwrap();
        ApprovalRecorder::open(&self.root(), &self.home(), &registry)
    }

    /// Record `server` as `nika mcp approve` does (the pins are already written).
    fn approve(&self, server: &str) {
        self.recorder().unwrap().record(server, 1).unwrap();
    }

    /// What the approvals say about `server`, the two files read now.
    fn refusal(&self, server: &str) -> Option<String> {
        let (registry, pins) = (self.read(SERVERS_PATH), self.read(PINS_PATH));
        let home = self.home();
        Approvals::load(
            &self.root(),
            Some(&home),
            (registry.as_deref(), pins.as_deref()),
        )
        .refusal(server)
    }

    fn ledger(&self) -> ApprovedLedger {
        let folder = self
            .home()
            .existing(&self.root())
            .unwrap()
            .expect("a folder");
        folder.approved().unwrap().unwrap_or_default()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const NOT_RECORDED: &str = "no approval of it is on record for this project";

/// A JSON digest reads the canonical form: key order and spacing do not count, a value does.
#[test]
fn a_json_digest_reads_the_canonical_form() {
    let digest = |text: &str| json_digest(&serde_json::from_str(text).unwrap());
    let one = digest(r#"{"a": 1, "b": [true, null]}"#);
    assert_eq!(one, digest(r#"{ "b" : [ true , null ] , "a" : 1 }"#));
    assert_ne!(one, digest(r#"{"a": 2, "b": [true, null]}"#));
    let hex = one.strip_prefix("blake3:").expect("the algorithm named");
    assert_eq!(
        hex,
        blake3::hash(br#"{"a":1,"b":[true,null]}"#)
            .to_hex()
            .as_str()
    );
}

/// Each server's entry digests apart; the rest of the file digests once, whatever its spacing
/// or key order.
#[test]
fn a_file_digests_each_entry_apart_from_the_rest() {
    let one = FileDigests::of(Some(
        r#"{"v": 1, "servers": {"a": {"x": 1}, "b": {"y": 2}}}"#,
    ));
    let two = FileDigests::of(Some(
        r#"{ "servers" : { "b" : {"y": 3}, "a": {"x": 1} }, "v": 1 }"#,
    ));
    assert_eq!(one.digests("a"), two.digests("a"), "a's entry and the rest");
    assert_ne!(one.digests("b").entry, two.digests("b").entry);
    assert_eq!(one.digests("b").rest, two.digests("b").rest);
    assert_eq!(one.digests("ghost").entry, None);
    let other = FileDigests::of(Some(r#"{"v": 2, "servers": {"a": {"x": 1}}}"#));
    assert_ne!(one.digests("a").rest, other.digests("a").rest);
    assert_eq!(one.digests("a").entry, other.digests("a").entry);
    let missing = FileDigests::of(None);
    assert_eq!(
        missing,
        FileDigests::of(Some("{ not json")),
        "both digest as null"
    );
    assert_eq!(
        missing.digests("a").rest,
        json_digest(&serde_json::Value::Null)
    );
}

/// The read-only verdict the static doors ask: on record once approved, refused again once a
/// file changes, and refused with no home.
#[test]
fn the_read_only_verdict_follows_the_record() {
    let project = Project::new("unrecorded");
    let home = project.home();
    assert_eq!(
        unrecorded(&project.root(), Some(&home), "alpha").as_deref(),
        Some("no approval of it is on record for this project")
    );
    project.approve("alpha");
    assert_eq!(unrecorded(&project.root(), Some(&home), "alpha"), None);
    assert_eq!(
        unrecorded(&project.root(), None, "alpha").as_deref(),
        Some("the operator's home folder is not known")
    );
    project.pins(&json!({"mcp_pins_format": 1, "servers": {
        "alpha": {"tools": {"a": 2}}, "beta": {"tools": {"b": 1}}}}));
    assert_eq!(
        unrecorded(&project.root(), Some(&home), "alpha").as_deref(),
        Some("its entry in `.nika/mcp_pins.json` changed since it was approved")
    );
}

/// No known home, or no record, reaches no server; a library plane decides by the pins alone.
#[test]
fn nothing_on_record_reaches_no_server() {
    let project = Project::new("none");
    let none = Approvals::load(&project.root(), None, (None, None));
    assert_eq!(
        none.refusal("alpha").as_deref(),
        Some("the operator's home folder is not known")
    );
    assert_eq!(project.refusal("alpha").as_deref(), Some(NOT_RECORDED));
    assert!(
        project.home().existing(&project.root()).unwrap().is_none(),
        "reading creates nothing"
    );
    assert_eq!(Approvals::Pins.refusal("alpha"), None);
}

/// A recorded server is reached while its entries and the rest of both files stay as approved:
/// another server's entry may change, its own may not, and the rest refuses every server.
#[test]
fn a_recorded_server_is_reached_while_its_files_stay_as_approved() {
    let project = Project::new("recorded");
    project.approve("alpha");
    assert_eq!(project.refusal("alpha"), None);
    assert_eq!(project.refusal("beta").as_deref(), Some(NOT_RECORDED));

    project.registry(&json!({"mcp_servers_format": 1, "servers": {
        "alpha": {"command": "alpha-srv"}, "beta": {"command": "other-srv"}}}));
    assert_eq!(project.refusal("alpha"), None, "another server's entry");

    project.registry(&json!({"mcp_servers_format": 1, "servers": {
        "alpha": {"command": "alpha-srv", "args": ["--more"]}, "beta": {"command": "other-srv"}}}));
    assert_eq!(
        project.refusal("alpha").as_deref(),
        Some("its entry in `.nika/mcp_servers.json` changed since it was approved")
    );

    project.registry(&json!({"mcp_servers_format": 1, "servers": {
        "alpha": {"command": "alpha-srv"}, "beta": {"command": "beta-srv"}}}));
    assert_eq!(project.refusal("alpha"), None, "back as approved");
    project.pins(&json!({"mcp_pins_format": 1, "note": "added", "servers": {
        "alpha": {"tools": {"a": 1}}, "beta": {"tools": {"b": 1}}}}));
    assert_eq!(
        project.refusal("alpha").as_deref(),
        Some("`.nika/mcp_pins.json` changed outside the server entries since it was approved")
    );
}

/// A file whose node moved since the approval closes every server: a link in its place, or a
/// new hard link to it.
#[cfg(unix)]
#[test]
fn a_moved_state_file_reaches_no_server() {
    let project = Project::new("moved");
    project.approve("alpha");
    let registry = project.root().join(SERVERS_PATH);
    let copy = project.0.join("registry-copy.json");
    std::fs::copy(&registry, &copy).unwrap();
    std::fs::remove_file(&registry).unwrap();
    std::os::unix::fs::symlink(&copy, &registry).unwrap();
    assert_eq!(
        project.refusal("alpha").as_deref(),
        Some("`.nika/mcp_servers.json` was replaced since the last approval")
    );
    std::fs::remove_file(&registry).unwrap();
    std::fs::copy(&copy, &registry).unwrap();
    assert_eq!(project.refusal("alpha"), None, "a plain file again");
    std::fs::hard_link(project.root().join(PINS_PATH), project.0.join("pins-link")).unwrap();
    assert_eq!(
        project.refusal("alpha").as_deref(),
        Some("`.nika/mcp_pins.json` gained a hard link since the last approval")
    );
}

/// Recording keeps only the approvals that still match the files, and all of them are dropped
/// when a file's node moved; a record that does not read is replaced.
#[test]
fn recording_keeps_only_the_approvals_that_still_hold() {
    let project = Project::new("kept");
    project.approve("alpha");
    project.approve("beta");
    let servers = |p: &Project| p.ledger().servers.into_keys().collect::<Vec<_>>();
    assert_eq!(servers(&project), ["alpha", "beta"]);
    let approval = &project.ledger().servers["alpha"];
    assert_eq!(approval.approved_at, "1970-01-01T00:00:01Z");
    assert_eq!(
        project.ledger().files.keys().collect::<Vec<_>>(),
        [".nika/mcp_pins.json", ".nika/mcp_servers.json"]
    );

    project.registry(&json!({"mcp_servers_format": 1, "servers": {
        "alpha": {"command": "changed-srv"}, "beta": {"command": "beta-srv"}}}));
    project.approve("beta");
    assert_eq!(servers(&project), ["beta"], "alpha's entry changed");

    let folder = project.home().existing(&project.root()).unwrap().unwrap();
    std::fs::write(folder.path().join("approved.json"), "{ not json").unwrap();
    project.approve("alpha");
    assert_eq!(
        servers(&project),
        ["alpha"],
        "the unreadable record was replaced"
    );
}

/// A node moved since the last approval drops every approval but the one being recorded.
#[cfg(unix)]
#[test]
fn recording_after_a_moved_file_drops_every_other_approval() {
    let project = Project::new("cleared");
    project.approve("alpha");
    project.approve("beta");
    std::fs::hard_link(project.root().join(PINS_PATH), project.0.join("pins-link")).unwrap();
    project.approve("beta");
    let servers: Vec<String> = project.ledger().servers.into_keys().collect();
    assert_eq!(servers, ["beta"]);
    assert_eq!(project.ledger().files[PINS_PATH].names, 2);
}

/// A registry that no longer holds the text its server was resolved from records nothing: the
/// server's own entry changed, or anything else in the file. The folder's lock is taken only to
/// record, so a run refused meanwhile can hold its project file.
#[test]
fn a_registry_changed_while_approving_records_nothing() {
    for (tag, changed) in [
        (
            "raced-entry",
            json!({"mcp_servers_format": 1, "servers": {
                "alpha": {"command": "alpha-srv", "network": "allow"},
                "beta": {"command": "beta-srv"}}}),
        ),
        (
            "raced-rest",
            json!({"mcp_servers_format": 1, "servers": {
                "alpha": {"command": "alpha-srv"}, "beta": {"command": "other-srv"}}}),
        ),
    ] {
        let project = Project::new(tag);
        let recorder = project.recorder().unwrap();
        let folder = project.home().existing(&project.root()).unwrap().unwrap();
        drop(
            folder
                .lock()
                .expect("no lock is held while the server is contacted"),
        );
        project.registry(&changed);
        assert_eq!(
            recorder.record("alpha", 1),
            Err(PinError::Io {
                path: PathBuf::from(SERVERS_PATH),
                why: "it changed while `alpha` was approved: approve it again".to_owned(),
            }),
            "{tag}"
        );
        drop(recorder);
        assert_eq!(project.ledger(), ApprovedLedger::default(), "{tag}");
    }
}

/// A missing registry is a text too: one written while a server is approved records nothing.
#[test]
fn a_registry_written_while_approving_records_nothing() {
    let project = Project::new("raced-missing");
    std::fs::remove_file(project.root().join(SERVERS_PATH)).unwrap();
    let recorder = project.recorder().unwrap();
    project.registry(&json!({"mcp_servers_format": 1, "servers": {"alpha": {"command": "a"}}}));
    assert_eq!(
        recorder.record("alpha", 1),
        Err(PinError::Io {
            path: PathBuf::from(SERVERS_PATH),
            why: "it changed while `alpha` was approved: approve it again".to_owned(),
        })
    );
    assert_eq!(project.ledger(), ApprovedLedger::default());
}

/// A guard folder that cannot be reached refuses the recorder and every server, naming the
/// folder on the way and what is wrong with it.
#[test]
fn a_folder_that_cannot_be_reached_refuses_the_recorder_and_every_server() {
    let project = Project::new("blocked");
    project.approve("alpha");
    let guard = project.0.join("home/.nika");
    std::fs::rename(&guard, project.0.join("moved-aside")).unwrap();
    std::fs::write(&guard, "not a folder").unwrap();
    assert_eq!(
        project.recorder().map(|_| ()),
        Err(PinError::Io {
            path: PathBuf::from("~/.nika/guard"),
            why: "`~/.nika` is not a folder".to_owned(),
        })
    );
    assert_eq!(
        project.refusal("alpha").as_deref(),
        Some("its approval cannot be read: `~/.nika` is not a folder")
    );
}
