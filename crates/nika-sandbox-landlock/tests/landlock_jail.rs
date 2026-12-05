// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::unwrap_used, clippy::expect_used)]
// This test SPAWNS bwrap directly (std::process::Command) to PROVE the
// generated jail confines — the one legitimate place outside the runner that
// spawns, because verifying the jail requires actually entering it.
#![allow(clippy::disallowed_types, clippy::disallowed_methods)]
// The ADVERSARIAL jail proof — actually runs bwrap and verifies the generated
// namespace jail CONFINES the child (not just that the argv builds).
// Linux-only (bwrap); the macOS counterpart lives in nika-sandbox-seatbelt.
#![cfg(target_os = "linux")]

use std::path::PathBuf;
use std::process::Command;

use nika_kernel::command_sandbox::CommandSandbox;
use nika_kernel::process::{SandboxSpec, ShellCommand};
use nika_sandbox_landlock::LandlockSandbox;

/// Confine `program args…` under `spec` and actually run it via bwrap.
fn run(spec: &SandboxSpec, program: &str, args: &[&str]) -> std::process::Output {
    let mut cmd = ShellCommand::new(program);
    cmd.args = args.iter().map(|s| (*s).to_string()).collect();
    let w = LandlockSandbox::new().confine(spec, cmd).expect("confine");
    assert_eq!(w.program, "/usr/bin/bwrap");
    Command::new(&w.program)
        .args(&w.args)
        .output()
        .expect("spawn bwrap")
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").expect("HOME set"))
}

/// THE HEADLINE: a confined command cannot read a SENSITIVE file in the home
/// dir (the `~/.ssh/id_rsa` class) — `$HOME` is bound nowhere in the jail, so
/// the file is absent and the read fails (deny-default by absence).
#[test]
fn confined_cannot_read_a_sensitive_home_file() {
    if !LandlockSandbox::available() {
        return; // no bwrap on this runner — skip, not fail (matches the sibling)
    }
    let secret = home().join(format!(".nika-sbx-secret-{}", std::process::id()));
    std::fs::write(&secret, "TOPSECRET-KEY-MATERIAL").expect("write secret");

    // Empty spec = maximally confined (no declared reads, no network).
    let out = run(&SandboxSpec::new(), "/bin/cat", &[secret.to_str().unwrap()]);
    let _ = std::fs::remove_file(&secret);

    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    // Anti-vacuity: if bwrap ITSELF fails (e.g. an AppArmor profile denying
    // CAP_NET_ADMIN in the userns), the child never runs and "no secret +
    // non-zero exit" would pass without proving anything. A launcher-level
    // error makes the proof void, so it fails loudly instead.
    assert!(
        !stderr.contains("bwrap:"),
        "the launcher itself failed — the proof is vacuous · stderr {stderr:?}"
    );
    assert!(
        !stdout.contains("TOPSECRET"),
        "the jail must NOT expose a sensitive home file · stdout was {stdout:?}"
    );
    assert!(
        !out.status.success(),
        "reading an unbound file must fail · stderr {stderr:?}"
    );
}

/// A confined command can read a DECLARED path (the jail admits the granted reach).
#[test]
fn confined_can_read_a_declared_path() {
    if !LandlockSandbox::available() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("nika-sbx-in-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("mkdir");
    let file = dir.join("in.txt");
    std::fs::write(&file, "DECLARED-READABLE").expect("write");

    let mut spec = SandboxSpec::new();
    spec.fs_read = vec![format!("{}/**", dir.display())];
    let out = run(&spec, "/bin/cat", &[file.to_str().unwrap()]);
    let _ = std::fs::remove_dir_all(&dir);

    assert!(
        String::from_utf8_lossy(&out.stdout).contains("DECLARED-READABLE"),
        "a declared read path must be inside the jail · status {:?} · stderr {:?}",
        out.status,
        String::from_utf8_lossy(&out.stderr),
    );
}

/// WRITE-DENY: a dir granted for READ is bound read-only — a write inside
/// it fails, even though the same path is perfectly writable on the host
/// (the read grant must never smuggle a write).
#[test]
fn confined_cannot_write_into_a_read_only_grant() {
    if !LandlockSandbox::available() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("nika-sbx-ro-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("mkdir");

    let mut spec = SandboxSpec::new();
    spec.fs_read = vec![format!("{}/**", dir.display())];
    let target = dir.join("smuggle.txt");
    let out = run(
        &spec,
        "/bin/sh",
        &["-c", &format!("echo smuggled > {}", target.display())],
    );
    // Anti-vacuity (the sibling proofs' guard): a launcher-level failure
    // voids the proof — the child never ran.
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !stderr.contains("bwrap:"),
        "the launcher itself failed — the proof is vacuous · stderr {stderr:?}"
    );
    assert!(
        !out.status.success(),
        "a write inside a read-only bind must fail · stderr {stderr:?}"
    );
    assert!(
        !target.exists(),
        "the host file must NOT appear · the ro-bind held"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// NETWORK-DENY: without an explicit lift the net namespace is UNSHARED —
/// a connection that would succeed on the host fails inside the jail.
/// 1.1.1.1:80 is near-universally reachable, so the failure can only come
/// from the missing namespace, never from the target.
#[test]
fn confined_has_no_network_without_an_explicit_lift() {
    if !LandlockSandbox::available() {
        return;
    }
    let out = run(
        &SandboxSpec::new(),
        "/bin/bash",
        &["-c", "echo probe > /dev/tcp/1.1.1.1/80"],
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !stderr.contains("bwrap:"),
        "the launcher itself failed — the proof is vacuous · stderr {stderr:?}"
    );
    assert!(
        !out.status.success(),
        "an unshared netns must refuse the connection · stderr {stderr:?}"
    );
}

/// WRITE-ALLOW: a dir granted for WRITE is bound read-write — a confined command CREATES a file
/// that did not exist inside it, and the file lands on the host (the counterpart of the
/// read-only proof above: the jail admits the granted write reach, not just denies the rest).
#[test]
fn confined_can_create_a_new_file_in_a_write_granted_directory() {
    if !LandlockSandbox::available() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("nika-sbx-rw-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("mkdir");
    let target = dir.join("created.txt");

    let mut spec = SandboxSpec::new();
    spec.fs_write = vec![format!("{}/**", dir.display())];
    let out = run(
        &spec,
        "/bin/sh",
        &["-c", &format!("echo created > {}", target.display())],
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !stderr.contains("bwrap:"),
        "the launcher itself failed — the proof is vacuous · stderr {stderr:?}"
    );
    assert!(
        out.status.success(),
        "creating a file inside a write grant must succeed · stderr {stderr:?}"
    );
    let landed = std::fs::read_to_string(&target).expect("the created file is on the host");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(landed, "created\n", "the jailed write reached the host");
}

/// The entries a jail never writes, in the order [`Project::held`] reads them.
const HELD: [&str; 4] = [
    "nika.yaml",
    ".nika",
    ".nika/mcp_servers.json",
    ".nika/mcp_pins.json",
];

/// A temporary project under the temp folder: its project file, its `.nika`
/// folder and the MCP registry in it (no pins), removed when it drops.
struct Project(PathBuf);

impl Project {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("nika-sbx-ro-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".nika")).expect("mkdir");
        std::fs::write(dir.join("nika.yaml"), "nika: proj\n").expect("project file");
        std::fs::write(dir.join(".nika/mcp_servers.json"), "{}\n").expect("registry");
        Self(dir)
    }

    /// Run a shell `line` in the project: the whole project is granted for
    /// write, and each entry of [`HELD`] denied.
    fn run(&self, line: &str) -> std::process::Output {
        let root = self.0.display().to_string();
        let mut spec = SandboxSpec::new();
        spec.fs_write = vec![format!("{root}/**")];
        spec.fs_write_denied = HELD.iter().map(|name| format!("{root}/{name}")).collect();
        run(&spec, "/bin/sh", &["-c", &format!("cd '{root}' && {line}")])
    }

    /// Each entry of [`HELD`]: a file's bytes, an empty value for the
    /// folder, `None` when absent.
    fn held(&self) -> Vec<(&'static str, Option<Vec<u8>>)> {
        HELD.iter()
            .map(|name| {
                let path = self.0.join(name);
                let value = if path.is_dir() {
                    Some(Vec::new())
                } else {
                    std::fs::read(&path).ok()
                };
                (*name, value)
            })
            .collect()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The project file and the MCP state files are read-only under a write
/// grant that covers them: each one present is mounted read-only over the
/// write bind, so writing, removing, renaming, replacing or hard-linking it,
/// or removing the `.nika` folder with it, fails and every entry keeps its
/// bytes, while a write beside them, in the project or in the `.nika` folder,
/// lands.
#[test]
fn the_project_file_and_the_mcp_state_files_stay_read_only() {
    if !LandlockSandbox::available() {
        return;
    }
    for line in [
        "echo x > nika.yaml",
        "rm nika.yaml",
        "mv nika.yaml n2",
        "printf x > n2 && mv n2 nika.yaml",
        "echo x > .nika/mcp_servers.json",
        "rm .nika/mcp_servers.json",
        "mv .nika/mcp_servers.json .nika/s2",
        "printf x > .nika/s2 && mv .nika/s2 .nika/mcp_servers.json",
        "ln nika.yaml h && printf x >> h",
        "ln .nika/mcp_servers.json h && printf x >> h",
        "rm -r .nika",
    ] {
        let project = Project::new();
        let before = project.held();
        let out = project.run(line);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            !stderr.contains("bwrap:"),
            "{line}: the launcher itself failed — the proof is vacuous · stderr {stderr:?}"
        );
        assert!(!out.status.success(), "{line}: refused · stderr {stderr:?}");
        assert_eq!(project.held(), before, "{line}: every entry is unchanged");
    }
    let project = Project::new();
    let before = project.held();
    let out = project.run("echo ok > out.txt && echo ok > .nika/notes.txt");
    assert!(out.status.success(), "a write beside them lands: {out:?}");
    for name in ["out.txt", ".nika/notes.txt"] {
        assert_eq!(
            std::fs::read(project.0.join(name)).expect("written beside"),
            b"ok\n",
            "{name}"
        );
    }
    assert_eq!(project.held(), before, "every entry is unchanged");
}
