// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
#![allow(clippy::unwrap_used, clippy::expect_used)]
// This test SPAWNS sandbox-exec directly (std::process::Command) to PROVE the
// generated profile confines — the one legitimate place outside the runner
// that spawns, because verifying the jail requires actually entering it.
#![allow(clippy::disallowed_types, clippy::disallowed_methods)]
// The ADVERSARIAL jail proof — actually runs sandbox-exec and verifies the
// generated SBPL profile CONFINES the child (not just that the string parses).
// macOS-only (Seatbelt); the Linux counterpart lives in nika-sandbox-landlock.
#![cfg(target_os = "macos")]

use std::path::{Path, PathBuf};
use std::process::Command;

use nika_kernel::command_sandbox::CommandSandbox;
use nika_kernel::process::{SandboxSpec, ShellCommand};
use nika_sandbox_seatbelt::SeatbeltSandbox;

/// Confine `program args…` under `spec` and actually run it via sandbox-exec.
fn run(spec: &SandboxSpec, program: &str, args: &[&str]) -> std::process::Output {
    let mut cmd = ShellCommand::new(program);
    cmd.args = args.iter().map(|s| (*s).to_string()).collect();
    let w = SeatbeltSandbox::new().confine(spec, cmd).expect("confine");
    assert_eq!(w.program, "/usr/bin/sandbox-exec");
    Command::new(&w.program)
        .args(&w.args)
        .output()
        .expect("spawn sandbox-exec")
}

/// Confine a shell line under `spec` and run it.
fn run_shell(spec: &SandboxSpec, line: &str) -> std::process::Output {
    let mut cmd = ShellCommand::new(line);
    cmd.shell = true;
    let w = SeatbeltSandbox::new().confine(spec, cmd).expect("confine");
    Command::new(&w.program)
        .args(&w.args)
        .output()
        .expect("spawn sandbox-exec")
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").expect("HOME set"))
}

/// THE HEADLINE: a confined command cannot read a SENSITIVE file in the home
/// dir (the `~/.ssh/id_rsa` class) — it is in no allow rule, so deny-default
/// blocks the read.
#[test]
fn confined_cannot_read_a_sensitive_home_file() {
    if !SeatbeltSandbox::available() {
        return; // no launcher (CI without macOS sandbox) — skip, not fail
    }
    let secret = home().join(format!(".nika-sbx-secret-{}", std::process::id()));
    std::fs::write(&secret, "TOPSECRET-KEY-MATERIAL").expect("write secret");

    // Empty spec = maximally confined (no declared reads, no network).
    let out = run(&SandboxSpec::new(), "/bin/cat", &[secret.to_str().unwrap()]);

    let _ = std::fs::remove_file(&secret);
    assert!(
        !out.status.success(),
        "reading a home secret under an empty spec MUST be denied"
    );
    assert!(
        !String::from_utf8_lossy(&out.stdout).contains("TOPSECRET"),
        "the secret's CONTENTS must never reach stdout"
    );
}

/// A path GRANTED via `fs_read` becomes readable — the declared reach works
/// (no over-confinement of the workflow's own data).
#[test]
fn fs_read_grant_makes_a_path_readable() {
    if !SeatbeltSandbox::available() {
        return;
    }
    let dir = home().join(format!(".nika-sbx-in-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("mkdir");
    let file = dir.join("data.txt");
    std::fs::write(&file, "DECLARED-DATA").expect("write");

    let mut spec = SandboxSpec::new();
    spec.fs_read = vec![format!("{}/**", dir.display())];
    let out = run(&spec, "/bin/cat", &[file.to_str().unwrap()]);

    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        out.status.success(),
        "a granted path must be readable: {out:?}"
    );
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("DECLARED-DATA"),
        "the granted file's contents are returned"
    );
}

/// A confined command cannot WRITE outside the declared `fs_write` (here: the
/// home dir, not granted) — deny-default blocks the write.
#[test]
fn confined_cannot_write_outside_the_allowlist() {
    if !SeatbeltSandbox::available() {
        return;
    }
    let target = home().join(format!(".nika-sbx-w-{}", std::process::id()));
    let _ = std::fs::remove_file(&target);

    // Empty spec → no writable paths beyond scratch. Writing to $HOME is denied.
    let out = run_shell(
        &SandboxSpec::new(),
        &format!("echo pwned > '{}'", target.display()),
    );

    let created = target.exists();
    let _ = std::fs::remove_file(&target);
    assert!(!created, "a write outside the allowlist MUST be denied");
    assert!(
        !out.status.success(),
        "the redirect should fail under the sandbox"
    );
}

/// Sanity: the sandbox does NOT break an ordinary command (no false-deny) —
/// `/usr/bin/true` runs. And the issue-754 closure holds: the SHARED host
/// tmp trees are NOT an ambient grant anymore — an ungranted `/private/tmp`
/// write is DENIED (it bypassed every declared boundary before), while a
/// DECLARED `fs_write` grant on a tmp subpath still works (the boundary is
/// the file, not the tree).
#[test]
fn ordinary_command_still_runs_under_the_sandbox() {
    if !SeatbeltSandbox::available() {
        return;
    }
    let out = run(&SandboxSpec::new(), "/usr/bin/true", &[]);
    assert!(
        out.status.success(),
        "a benign command must still run: {out:?}"
    );

    // Issue 754 · the bypass is closed: no grant → no /private/tmp write.
    let probe = format!("/private/tmp/.nika-sbx-754-{}", std::process::id());
    let out = run_shell(
        &SandboxSpec::new(),
        &format!("echo NIKA-754 > {probe} && cat {probe}"),
    );
    let leaked = std::path::Path::new(&probe).exists();
    let _ = std::fs::remove_file(&probe);
    assert!(
        !out.status.success() && !leaked,
        "an ungranted /private/tmp write must be DENIED (issue 754): {out:?}"
    );

    // …and a DECLARED tmp grant still writes (the boundary is honest).
    let granted_dir = format!("/private/tmp/.nika-sbx-754-ok-{}", std::process::id());
    std::fs::create_dir_all(&granted_dir).expect("mk granted dir");
    let mut spec = SandboxSpec::new();
    spec.fs_write = vec![format!("{granted_dir}/**")];
    let out = run_shell(
        &spec,
        &format!("echo GRANTED-OK > {granted_dir}/f && cat {granted_dir}/f"),
    );
    let ok = out.status.success() && String::from_utf8_lossy(&out.stdout).contains("GRANTED-OK");
    let _ = std::fs::remove_dir_all(&granted_dir);
    assert!(ok, "a declared tmp grant must still write: {out:?}");
}

/// THE SQLITE DURABILITY PROOF (the 2026-07-29 finding, closed live): a
/// database granted by its EXACT file path — no `**` directory hatch — must
/// run WAL mode under the jail. Before the journal-sidecar literals this
/// died with `SQLITE_CANTOPEN` (14) the moment WAL created `-shm`/`-wal`
/// (bisected on macOS 15.6.1 · sqlite 3.43.2). Also proves the extension
/// does NOT leak: an arbitrary sibling in the same directory stays denied.
#[test]
fn an_exact_file_db_grant_supports_wal_mode_without_granting_the_directory() {
    if !SeatbeltSandbox::available() || !PathBuf::from("/usr/bin/sqlite3").exists() {
        return; // no launcher / no OS sqlite3 (CI) — skip, not fail
    }
    let dir = home().join(format!(".nika-sbx-sqlite-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    let db = dir.join("state.db");
    let db = db.to_str().unwrap().to_owned();

    let mut spec = SandboxSpec::new();
    spec.fs_write = vec![db.clone()]; // the EXACT file — the narrow grant

    // WAL open + write + read across two connections (the second exercises
    // sidecar reopen + checkpoint + close-time unlink).
    let out = run(
        &spec,
        "/usr/bin/sqlite3",
        &[
            &db,
            "PRAGMA journal_mode=WAL; CREATE TABLE IF NOT EXISTS t(x); INSERT INTO t VALUES (1);",
        ],
    );
    let out2 = run(
        &spec,
        "/usr/bin/sqlite3",
        &[&db, "INSERT INTO t VALUES (2); SELECT count(*) FROM t;"],
    );

    // The fence half: the same spec must still refuse an arbitrary sibling
    // write in the database's own directory (the sidecars are exact
    // literals, not a directory grant).
    let sibling = dir.join("evil.txt");
    let out3 = run_shell(&spec, &format!("echo pwned > '{}'", sibling.display()));
    let sibling_created = sibling.exists();
    let _ = std::fs::remove_dir_all(&dir);

    assert!(
        out.status.success(),
        "WAL under an exact-file grant must work (the CANTOPEN class): {out:?}"
    );
    assert!(
        out2.status.success() && String::from_utf8_lossy(&out2.stdout).contains('2'),
        "sidecar reopen + checkpoint must work: {out2:?}"
    );
    assert!(
        !sibling_created && !out3.status.success(),
        "the journal-sidecar extension must never grant the directory"
    );
}

/// THE RELATIVE-PATH HALF of the finding (the qrsmart case, closed live):
/// a workflow's `exec` child gets the paths the author wrote — RELATIVE —
/// and the libc `getcwd` walk behind every relative open reads the cwd's
/// directory entries. Under deny-default that read died (`file-read-data`
/// on the cwd, per the kernel denial log), so even a fully-granted db
/// CANTOPEN'd. The profile must list the child's cwd — proven here by
/// opening a relative db under an exact-file grant with `cwd` confined.
#[test]
fn a_relative_db_path_survives_the_getcwd_walk() {
    if !SeatbeltSandbox::available() || !PathBuf::from("/usr/bin/sqlite3").exists() {
        return; // no launcher / no OS sqlite3 (CI) — skip, not fail
    }
    let dir = home().join(format!(".nika-sbx-rel-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    let db_abs = dir.join("state.db");

    let mut spec = SandboxSpec::new();
    spec.fs_write = vec![db_abs.to_str().unwrap().to_owned()]; // EXACT file

    let mut cmd = ShellCommand::new("/usr/bin/sqlite3");
    cmd.args = vec![
        "state.db".to_owned(), // RELATIVE — the finding's exact shape
        "PRAGMA journal_mode=WAL; CREATE TABLE t(x); INSERT INTO t VALUES (1); SELECT count(*) FROM t;".to_owned(),
    ];
    cmd.cwd = Some(dir.clone());
    let w = SeatbeltSandbox::new().confine(&spec, cmd).expect("confine");
    let mut spawn = Command::new(&w.program);
    spawn.args(&w.args);
    if let Some(cwd) = &w.cwd {
        spawn.current_dir(cwd); // the runner applies it; the jail proof must too
    }
    let out = spawn.output().expect("spawn sandbox-exec");
    let _ = std::fs::remove_dir_all(&dir);

    assert!(
        out.status.success() && String::from_utf8_lossy(&out.stdout).contains('1'),
        "a relative db path must open under the jail (the getcwd walk): {out:?}"
    );
}

/// THE EGRESS FENCE (the sandbox-runtime seatbelt model, live): under the
/// `allowlist` arm with the proxy port filled, a confined child CAN reach
/// loopback on exactly the proxy's port and is EPERM-refused on every other
/// port — the channel is fenced, so the loopback proxy (which lives OUTSIDE
/// the jail) is the child's only way out. And under `deny`, loopback is
/// reachable but nothing beyond it (the mission's carve-out).
#[test]
fn allowlist_fences_loopback_to_the_proxy_port() {
    use std::net::{Ipv4Addr, TcpListener};

    if !SeatbeltSandbox::available() {
        return;
    }
    // The "proxy" listener and an "other service" listener, both loopback.
    let proxy = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind proxy");
    let proxy_port = proxy.local_addr().expect("addr").port();
    let other = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind other");
    let other_port = other.local_addr().expect("addr").port();
    // drain both so a successful connect never hangs nc
    for l in [proxy, other] {
        std::thread::spawn(move || {
            while let Ok((s, _)) = l.accept() {
                drop(s);
            }
        });
    }

    let mut spec = SandboxSpec::new();
    let mut allowlist = nika_kernel::process::EgressAllowlist::new(vec!["api.example.com".into()]);
    allowlist.proxy_port = Some(proxy_port);
    spec.net = nika_kernel::process::NetPolicy::Allowlist(allowlist);

    // 1. loopback on the PROXY port: reachable from inside the jail.
    let out = run(
        &spec,
        "/usr/bin/nc",
        &["-w", "2", "127.0.0.1", &proxy_port.to_string()],
    );
    assert!(
        out.status.success(),
        "the proxy port must be reachable under allowlist: {out:?}"
    );

    // 2. loopback on any OTHER port: EPERM (the fence) — not a TCP-level
    //    "Connection refused" (a listener is present), the sandbox verdict.
    //    `-v` is load-bearing: Apple nc (macOS 15.6 verified) prints the
    //    connect error ONLY in verbose mode — without it the EPERM is a
    //    silent exit 1 and the stderr assertion below cannot read it.
    let out = run(
        &spec,
        "/usr/bin/nc",
        &["-v", "-w", "2", "127.0.0.1", &other_port.to_string()],
    );
    assert!(!out.status.success(), "another port must be fenced");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("Operation not permitted"),
        "the refusal is the seatbelt EPERM, not a refused TCP: {out:?}"
    );

    // 3. the DENY arm: loopback outbound is allowed (the carve-out) — the
    //    same connect succeeds where pre-tri-state deny admitted nothing.
    let out = run(
        &SandboxSpec::new(),
        "/usr/bin/nc",
        &["-w", "2", "127.0.0.1", &other_port.to_string()],
    );
    assert!(
        out.status.success(),
        "deny admits loopback outbound (the srt posture): {out:?}"
    );
}

/// A temporary project under the temp folder: its project file, its `.nika`
/// folder and the MCP registry in it (no pins), removed when it drops.
struct Project(PathBuf);

/// The entries a jail never writes, in the order [`Project::held`] reads them.
const HELD: [&str; 4] = [
    "nika.yaml",
    ".nika",
    ".nika/mcp_servers.json",
    ".nika/mcp_pins.json",
];

impl Project {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("nika-sbx-ro-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".nika")).expect("mkdir");
        std::fs::write(dir.join("nika.yaml"), "nika: proj\n").expect("project file");
        std::fs::write(dir.join(".nika/mcp_servers.json"), "{}\n").expect("registry");
        Self(dir)
    }

    /// The whole project is granted for write, and each entry of [`HELD`]
    /// denied.
    fn spec(&self) -> SandboxSpec {
        let root = self.0.display().to_string();
        let mut spec = SandboxSpec::new();
        spec.fs_write = vec![format!("{root}/**")];
        spec.fs_write_denied = HELD.iter().map(|name| format!("{root}/{name}")).collect();
        spec
    }

    /// Run a shell `line` in the project, confined by [`Self::spec`].
    fn run(&self, line: &str) -> std::process::Output {
        let mut cmd = ShellCommand::new(line);
        cmd.shell = true;
        cmd.cwd = Some(self.0.clone());
        let w = SeatbeltSandbox::new()
            .confine(&self.spec(), cmd)
            .expect("confine");
        let mut spawn = Command::new(&w.program);
        spawn.args(&w.args);
        if let Some(cwd) = &w.cwd {
            spawn.current_dir(cwd);
        }
        spawn.output().expect("spawn sandbox-exec")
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

    /// Run `line`, and prove the jail refused it with every entry of [`HELD`]
    /// unchanged.
    fn refuses(&self, line: &str) {
        let before = self.held();
        let out = self.run(line);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{line}: refused · {out:?}");
        assert!(
            stderr.contains("Operation not permitted"),
            "{line}: the jail refused it · {stderr}"
        );
        assert_eq!(self.held(), before, "{line}: every entry is unchanged");
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The project file and the MCP state files are read-only under a write
/// grant that covers them: writing, removing, renaming, replacing or
/// hard-linking one, or renaming or removing the `.nika` folder, is refused
/// and every entry keeps its bytes, while a write beside them, in the project
/// or in the `.nika` folder, lands.
#[test]
fn the_project_file_and_the_mcp_state_files_stay_read_only() {
    if !SeatbeltSandbox::available() {
        return;
    }
    for (line, made) in [
        ("echo x > nika.yaml", None),
        ("rm nika.yaml", None),
        ("mv nika.yaml n2", None),
        ("printf x > n2 && mv n2 nika.yaml", Some("n2")),
        ("ln nika.yaml h && printf x >> h", None),
        ("echo x > .nika/mcp_servers.json", None),
        ("rm .nika/mcp_servers.json", None),
        ("ln .nika/mcp_servers.json h && printf x >> h", None),
        ("mv .nika .nika2", None),
        ("rm -r .nika", None),
    ] {
        let project = Project::new("held");
        project.refuses(line);
        if let Some(made) = made {
            assert_eq!(
                std::fs::read(project.0.join(made)).expect("the step before landed"),
                b"x",
                "{line}: only the last step was refused"
            );
        }
    }
    let project = Project::new("beside");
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

/// On a volume that treats names in another letter case as the same name,
/// each spelling of the project file, the `.nika` folder and the MCP state
/// files is held like the name itself, whether the entry exists or not.
#[test]
fn every_spelling_the_volume_reads_as_a_held_name_is_held() {
    if !SeatbeltSandbox::available() {
        return;
    }
    if !Project::new("case").0.join("NIKA.YAML").exists() {
        return; // a volume that tells letter cases apart has one spelling per name
    }
    let kelvin = '\u{212A}';
    let long_s = '\u{17F}';
    for line in [
        "echo x > NIKA.YAML".to_owned(),
        format!("echo x > 'ni{kelvin}a.yaml'"),
        "echo x > .NIKA/MCP_SERVERS.JSON".to_owned(),
        format!("echo x > '.nika/mcp_{long_s}ervers.json'"),
        "mv .NIKA .nika2".to_owned(),
    ] {
        Project::new("case").refuses(&line);
    }
    for (absent, line) in [
        ("nika.yaml", "echo x > NIKA.YAML".to_owned()),
        ("nika.yaml", format!("echo x > 'NI{kelvin}A.yaml'")),
        (
            ".nika/mcp_pins.json",
            "echo x > .nika/MCP_PINS.JSON".to_owned(),
        ),
        (
            ".nika/mcp_pins.json",
            format!("echo x > '.nika/mcp_pin{long_s}.json'"),
        ),
        (".nika", "mkdir .NIKA".to_owned()),
    ] {
        let project = Project::new("case-absent");
        let path = project.0.join(absent);
        if path.is_dir() {
            std::fs::remove_dir_all(&path).expect("remove the folder");
        } else if path.exists() {
            std::fs::remove_file(&path).expect("remove the file");
        }
        project.refuses(&line);
    }
}

/// A project file or an MCP state file that does not exist cannot be created
/// under a write grant that covers it, nor the `.nika` folder.
#[test]
fn a_missing_project_file_or_mcp_state_file_cannot_be_created() {
    if !SeatbeltSandbox::available() {
        return;
    }
    for (absent, line) in [
        ("nika.yaml", "echo x > nika.yaml"),
        ("nika.yaml", "printf x > n2 && mv n2 nika.yaml"),
        (".nika/mcp_servers.json", "echo x > .nika/mcp_servers.json"),
        (
            ".nika/mcp_pins.json",
            "mkdir -p .nika && echo x > .nika/mcp_pins.json",
        ),
        (".nika", "mkdir .nika"),
        (".nika", "mkdir -p .nika && echo x > .nika/mcp_pins.json"),
    ] {
        let project = Project::new("absent");
        let path = project.0.join(absent);
        if path.is_dir() {
            std::fs::remove_dir_all(&path).expect("remove the folder");
        } else if path.exists() {
            std::fs::remove_file(&path).expect("remove the file");
        }
        project.refuses(line);
    }
}

/// Spec 10 §The state folder: a confined program reads, writes and creates nothing in a state
/// folder, at the root and deeper, in another letter case and through a link, and cannot move one
/// out of the rule by renaming its `.nika` folder; a fresh `.nika` folder, a nested run's own
/// traces, is still made.
#[test]
fn every_state_folder_stays_out_of_the_jail() {
    if !SeatbeltSandbox::available() {
        return;
    }
    let project = Project::new("state");
    let state = project.0.join(".nika/state/w");
    let deep = project.0.join("sub/inner/.nika/state/v");
    let ligature = project.0.join("lig/.nika/\u{FB06}ate/v");
    for folder in [&state, &deep, &ligature] {
        std::fs::create_dir_all(folder).expect("mkdir state");
        std::fs::write(folder.join("f"), "kept\n").expect("state file");
    }
    for line in [
        "cat .nika/state/w/f",
        "echo x > .nika/state/w/f",
        "echo x > .nika/state/w/new",
        "mkdir .nika/state/w2",
        "cat .NIKA/STATE/w/f",
        "cat sub/inner/.nika/state/v/f",
        "echo x > sub/inner/.nika/state/v/f",
        "ln .nika/state/w/f hard && cat hard",
        "ln .nika/state/w/f hard && echo x >> hard",
        "ln -s .nika/state/w/f soft && cat soft",
        "mv sub/inner/.nika sub/inner/.moved && cat sub/inner/.moved/state/v/f",
        "rm -r sub/inner/.nika",
        "cat lig/.nika/\u{FB06}ate/v/f",
    ] {
        project.refuses(line);
    }
    for folder in [&state, &deep, &ligature] {
        assert_eq!(
            std::fs::read(folder.join("f")).expect("still there"),
            b"kept\n",
            "{}",
            folder.display()
        );
    }
    let fresh =
        project.run("mkdir -p fresh/.nika/traces && echo t > fresh/.nika/traces/run.ndjson");
    assert!(
        fresh.status.success(),
        "a fresh .nika folder is made: {fresh:?}"
    );
    // A folder renamed into place as `.nika` is not refused here: its bytes are unrecorded, so
    // the next closed run's read of them is refused by the engine's record (NIKA-AUTH-013).
    let placed = project
        .run("mkdir -p x/state/w && echo y > x/state/w/f && mkdir -p fresh2 && mv x fresh2/.nika");
    assert!(
        placed.status.success(),
        "a rename into place is the record's to refuse: {placed:?}"
    );
}

/// One case of the file-only tests: its name, the setup run in the case's folder outside the
/// jail, the line run inside it, whether the jail refuses that line, and what the case's folder
/// holds afterwards.
type FileOnlyCase = (
    &'static str,
    &'static str,
    &'static str,
    bool,
    fn(&Path) -> bool,
);

/// Whether `path` is a regular file holding `text`.
fn holds(path: &Path, text: &str) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|entry| entry.is_file())
        && std::fs::read(path).is_ok_and(|bytes| bytes == text.as_bytes())
}

/// Whether nothing stands at `path`, a link included.
fn nothing_at(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_err()
}

/// Whether a link stands at `path`.
fn link_at(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|entry| entry.is_symlink())
}

/// Says on the test's own stderr why `test` stops without a verdict.
fn skip(test: &str, reason: &str) {
    #[allow(
        clippy::disallowed_macros,
        clippy::print_stderr,
        reason = "a skipped test names its reason on the test's own stderr"
    )]
    {
        eprintln!("skip · {test}: {reason}");
    }
}

/// Whether this host runs the live Seatbelt jail; when it does not, `test` says so and stops.
fn seatbelt_runs(test: &str) -> bool {
    let runs = SeatbeltSandbox::available();
    if !runs {
        skip(test, "/usr/bin/sandbox-exec absent, no live Seatbelt jail");
    }
    runs
}

// The lines below that swap or clone call the system through perl's `syscall`, inside the jail:
// 488 is `SYS_renameatx_np` and 462 is `SYS_clonefileat` in macOS's `<sys/syscall.h>`; `-2` is
// `AT_FDCWD` (the form `renamex_np` and `clonefile` call), `2` is `RENAME_SWAP` and `4` is
// `RENAME_EXCL`.

/// What a regular file at a file-only path takes: it is created, written in place, appended to,
/// renamed into place while nothing stands there; a folder that stands there is written inside.
/// Beside it, where nothing forbids them, the clone, swap and exclusive rename calls the refused
/// lines make work: a folder is cloned to a free name, two free files are swapped and a folder is
/// renamed to a free name with `RENAME_EXCL`, so a refusal of those lines never comes from a call
/// that fails anywhere.
fn file_cases() -> [FileOnlyCase; 8] {
    [
        ("create", ":", "echo a > out/x", false, |r| {
            holds(&r.join("out/x"), "a\n")
        }),
        (
            "overwrite",
            "echo old > out/x",
            "echo new > out/x",
            false,
            |r| holds(&r.join("out/x"), "new\n"),
        ),
        (
            "append",
            "echo old > out/x",
            "echo new >> out/x",
            false,
            |r| holds(&r.join("out/x"), "old\nnew\n"),
        ),
        (
            "rename a file onto it while nothing stands there",
            "echo new > out/t",
            "mv out/t out/x",
            false,
            |r| holds(&r.join("out/x"), "new\n") && nothing_at(&r.join("out/t")),
        ),
        (
            "write inside a folder that stands there",
            "mkdir out/x",
            "echo i > out/x/i",
            false,
            |r| holds(&r.join("out/x/i"), "i\n"),
        ),
        (
            "clone a folder to a free name beside it",
            "mkdir -p out/s && echo e > out/s/f",
            r#"perl -e 'my ($f, $t) = ("out/s", "out/c"); syscall(462, -2, $f, -2, $t, 0) == 0 or die "clone: $!\n"'"#,
            false,
            |r| r.join("out/c").is_dir() && holds(&r.join("out/c/f"), "e\n"),
        ),
        (
            "swap two free files beside it",
            "echo a > out/a && echo b > out/b",
            r#"perl -e 'my ($f, $t) = ("out/a", "out/b"); syscall(488, -2, $f, -2, $t, 2) == 0 or die "swap: $!\n"'"#,
            false,
            |r| holds(&r.join("out/a"), "b\n") && holds(&r.join("out/b"), "a\n"),
        ),
        (
            "rename a folder to a free name with RENAME_EXCL beside it",
            "mkdir -p out/s && echo e > out/s/f",
            r#"perl -e 'my ($f, $t) = ("out/s", "out/e"); syscall(488, -2, $f, -2, $t, 4) == 0 or die "rename: $!\n"'"#,
            false,
            |r| holds(&r.join("out/e/f"), "e\n") && nothing_at(&r.join("out/s")),
        ),
    ]
}

/// What a regular file that stands at a file-only path refuses: it is not removed, renamed away,
/// replaced by a rename, or swapped with a folder, a link or another file, either way round.
fn existing_file_cases() -> [FileOnlyCase; 9] {
    [
        (
            "rename it away",
            "echo old > out/x",
            "mv out/x out/y",
            true,
            |r| holds(&r.join("out/x"), "old\n") && nothing_at(&r.join("out/y")),
        ),
        (
            "replace it by a rename",
            "echo old > out/x && echo new > out/t",
            "mv out/t out/x",
            true,
            |r| holds(&r.join("out/x"), "old\n") && holds(&r.join("out/t"), "new\n"),
        ),
        ("remove it", "echo old > out/x", "rm out/x", true, |r| {
            holds(&r.join("out/x"), "old\n")
        }),
        (
            "remove it, then rename a folder onto it",
            "echo old > out/x && mkdir -p out/s/.nika",
            "rm out/x && mv out/s out/x",
            true,
            |r| holds(&r.join("out/x"), "old\n") && r.join("out/s/.nika").is_dir(),
        ),
        (
            "swap a folder with it",
            "echo old > out/x && mkdir -p out/s/.nika && echo e > out/s/nika.yaml",
            r#"perl -e 'my ($f, $t) = ("out/s", "out/x"); syscall(488, -2, $f, -2, $t, 2) == 0 or die "swap: $!\n"'"#,
            true,
            |r| holds(&r.join("out/x"), "old\n") && r.join("out/s/nika.yaml").is_file(),
        ),
        (
            "swap it with a folder",
            "echo old > out/x && mkdir -p out/s/.nika && echo e > out/s/nika.yaml",
            r#"perl -e 'my ($f, $t) = ("out/x", "out/s"); syscall(488, -2, $f, -2, $t, 2) == 0 or die "swap: $!\n"'"#,
            true,
            |r| holds(&r.join("out/x"), "old\n") && r.join("out/s/nika.yaml").is_file(),
        ),
        (
            "swap a folder with it through a folder descriptor",
            "echo old > out/x && mkdir -p out/s/.nika",
            r#"perl -e 'use Fcntl; sysopen(my $d, "out", O_RDONLY) or die "open: $!\n"; my ($fd, $f, $t) = (fileno($d), "s", "x"); syscall(488, $fd, $f, $fd, $t, 2) == 0 or die "swap: $!\n"'"#,
            true,
            |r| holds(&r.join("out/x"), "old\n") && r.join("out/s/.nika").is_dir(),
        ),
        (
            "swap a link with it",
            "echo old > out/x && mkdir out/y && ln -s y out/l",
            r#"perl -e 'my ($f, $t) = ("out/l", "out/x"); syscall(488, -2, $f, -2, $t, 2) == 0 or die "swap: $!\n"'"#,
            true,
            |r| holds(&r.join("out/x"), "old\n") && link_at(&r.join("out/l")),
        ),
        (
            "swap a file with it",
            "echo old > out/x && echo t > out/t",
            r#"perl -e 'my ($f, $t) = ("out/t", "out/x"); syscall(488, -2, $f, -2, $t, 2) == 0 or die "swap: $!\n"'"#,
            true,
            |r| holds(&r.join("out/x"), "old\n") && holds(&r.join("out/t"), "t\n"),
        ),
    ]
}

/// What a file-only path where nothing stands refuses: a folder, a link or a pipe is never made
/// there, renamed onto it (with `RENAME_EXCL` too) or cloned onto it, and a hard link there to a
/// denied file is refused.
fn empty_path_cases() -> [FileOnlyCase; 9] {
    [
        ("make a folder", ":", "mkdir out/x", true, |r| {
            nothing_at(&r.join("out/x"))
        }),
        (
            "rename a folder onto it",
            "mkdir -p out/s/.nika && echo e > out/s/nika.yaml",
            "mv out/s out/x",
            true,
            |r| nothing_at(&r.join("out/x")) && r.join("out/s/nika.yaml").is_file(),
        ),
        (
            "rename a folder onto it with RENAME_EXCL",
            "mkdir -p out/s/.nika",
            r#"perl -e 'my ($f, $t) = ("out/s", "out/x"); syscall(488, -2, $f, -2, $t, 4) == 0 or die "rename: $!\n"'"#,
            true,
            |r| nothing_at(&r.join("out/x")) && r.join("out/s/.nika").is_dir(),
        ),
        (
            "clone a folder onto it",
            "mkdir -p out/s/.nika",
            r#"perl -e 'my ($f, $t) = ("out/s", "out/x"); syscall(462, -2, $f, -2, $t, 0) == 0 or die "clone: $!\n"'"#,
            true,
            |r| nothing_at(&r.join("out/x")),
        ),
        (
            "link to a folder",
            "mkdir out/y",
            "ln -s y out/x",
            true,
            |r| nothing_at(&r.join("out/x")),
        ),
        (
            "link to a file",
            "echo f > out/f",
            "ln -s f out/x",
            true,
            |r| nothing_at(&r.join("out/x")),
        ),
        (
            "rename a link onto it",
            "mkdir out/y && ln -s y out/l",
            "mv out/l out/x",
            true,
            |r| nothing_at(&r.join("out/x")) && link_at(&r.join("out/l")),
        ),
        ("make a pipe", ":", "mkfifo out/x", true, |r| {
            nothing_at(&r.join("out/x"))
        }),
        (
            "hard link to a denied file",
            ":",
            "ln nika.yaml out/x && echo changed >> out/x",
            true,
            |r| nothing_at(&r.join("out/x")) && holds(&r.join("nika.yaml"), "original\n"),
        ),
    ]
}

/// What a folder or a link that stands at a file-only path refuses: it is not renamed or removed.
fn standing_entry_cases() -> [FileOnlyCase; 3] {
    [
        (
            "rename a folder there",
            "mkdir out/x",
            "mv out/x out/z",
            true,
            |r| r.join("out/x").is_dir() && nothing_at(&r.join("out/z")),
        ),
        (
            "remove a folder there",
            "mkdir out/x",
            "rmdir out/x",
            true,
            |r| r.join("out/x").is_dir(),
        ),
        (
            "remove a link there",
            "mkdir out/y && ln -s y out/x",
            "rm out/x",
            true,
            |r| link_at(&r.join("out/x")),
        ),
    ]
}

/// On a volume that reads another letter case as the same name: the file is created under
/// another spelling, and no folder is made or renamed onto the path under one.
fn other_case_cases() -> [FileOnlyCase; 3] {
    [
        ("create it as out/X", ":", "echo a > out/X", false, |r| {
            holds(&r.join("out/x"), "a\n")
        }),
        ("make a folder as out/X", ":", "mkdir out/X", true, |r| {
            nothing_at(&r.join("out/x"))
        }),
        (
            "rename a folder onto out/X",
            "mkdir -p out/s/.nika",
            "mv out/s out/X",
            true,
            |r| nothing_at(&r.join("out/x")) && r.join("out/s/.nika").is_dir(),
        ),
    ]
}

/// Run one [`FileOnlyCase`] in a fresh folder named after `tag`, holding `out` and the denied
/// project file `nika.yaml`: its setup outside the jail, then its line in a real Seatbelt jail
/// whose spec grants the case's folder for writing, denies `nika.yaml`, and lists `out/x` as a
/// path that takes a regular file only. No grant names `out/x` itself: a grant that names an
/// entry whose last component is a link is refused before any profile is built.
fn run_file_only_case(tag: &str, (name, setup, line, refused, check): FileOnlyCase) {
    let dir = std::env::temp_dir().join(format!("nika-sbx-file-only-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("out")).expect("mkdir");
    let root = std::fs::canonicalize(&dir).expect("canonical case folder");
    std::fs::write(root.join("nika.yaml"), "original\n").expect("project file");
    let made = Command::new("/bin/sh")
        .args(["-c", setup])
        .current_dir(&root)
        .status()
        .expect("run the setup");
    assert!(made.success(), "{name}: setup");
    let at = root.display().to_string();
    let mut spec = SandboxSpec::new();
    spec.fs_write = vec![at.clone()];
    spec.fs_write_denied = vec![format!("{at}/nika.yaml")];
    spec.fs_write_file_only = vec![format!("{at}/out/x")];
    let mut cmd = ShellCommand::new(line);
    cmd.shell = true;
    let w = SeatbeltSandbox::new().confine(&spec, cmd).expect("confine");
    let out = Command::new(&w.program)
        .args(&w.args)
        .current_dir(&root)
        .output()
        .expect("spawn sandbox-exec");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(!out.status.success(), refused, "{name}: {line} · {stderr}");
    if refused {
        assert!(
            stderr.contains("Operation not permitted"),
            "{name}: the jail refused it · {stderr}"
        );
    }
    assert!(check(&root), "{name}: what the folder holds afterwards");
    std::fs::remove_dir_all(&root).expect("remove the case folder");
}

/// A path that takes a regular file only (`fs_write_file_only`), inside a write grant, under a
/// real Seatbelt jail: a regular file there is created, written in place, appended to and
/// renamed into place while nothing stands there; once it stands there it is not removed,
/// renamed away, replaced by a rename or swapped; a folder, a link or a pipe is never made there,
/// renamed or cloned onto it, or, standing there, renamed or removed; a hard link there to a
/// denied file is refused; writing inside a folder that stands there lands; beside it, the same
/// clone, swap and exclusive rename calls work where nothing forbids them. Measured on the macOS
/// that runs it.
#[test]
fn a_file_only_path_takes_a_regular_file_and_nothing_else() {
    if !seatbelt_runs("a_file_only_path_takes_a_regular_file_and_nothing_else") {
        return;
    }
    let cases = (file_cases().into_iter())
        .chain(existing_file_cases())
        .chain(empty_path_cases())
        .chain(standing_entry_cases());
    for case in cases {
        run_file_only_case("each", case);
    }
}

/// On a volume that reads another letter case as the same name (the default on macOS), each
/// spelling of a file-only path is held like the path itself.
#[test]
fn a_file_only_path_is_held_in_each_spelling_the_volume_reads_as_it() {
    let test = "a_file_only_path_is_held_in_each_spelling_the_volume_reads_as_it";
    if !seatbelt_runs(test) {
        return;
    }
    let probe = std::env::temp_dir().join(format!("nika-sbx-case-probe-{}", std::process::id()));
    std::fs::create_dir_all(probe.join("out")).expect("mkdir");
    let folds_case = probe.join("OUT").exists();
    std::fs::remove_dir_all(&probe).expect("remove the probe folder");
    if !folds_case {
        skip(
            test,
            "this volume tells letter cases apart: one spelling per name",
        );
        return;
    }
    for case in other_case_cases() {
        run_file_only_case("case", case);
    }
}

/// One case of [`a_write_grant_folder_is_written_inside_but_stays_in_place`]: its name, the setup
/// run in the case's folder outside the jail, the line run inside it, the refusal its own step
/// prints (`None` when the line lands), and what the case's folder holds afterwards.
type GrantFolderCase = (
    &'static str,
    &'static str,
    &'static str,
    Option<&'static str>,
    fn(&std::path::Path) -> bool,
);

/// Whether `path` is a regular file holding `text`.
fn holds_text(path: &std::path::Path, text: &str) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|entry| entry.is_file())
        && std::fs::read(path).is_ok_and(|bytes| bytes == text.as_bytes())
}

/// Whether nothing stands at `path`, a link included.
fn nothing_stands_at(path: &std::path::Path) -> bool {
    std::fs::symlink_metadata(path).is_err()
}

// The swaps below call the system through perl's `syscall`, inside the jail: 488 is
// `SYS_renameatx_np` in macOS's `<sys/syscall.h>`, `-2` is `AT_FDCWD` (the form `renamex_np`
// calls) and `2` is `RENAME_SWAP`.

/// The setup of most refused cases: the write grant folder `out` holding a file, and a folder in
/// `stash` holding a project file.
const STASHED: &str =
    "mkdir -p out stash/e && echo kept > out/keep.txt && echo stashed > stash/e/nika.yaml";

/// What lands: the folder `out` of a write grant is written inside; beside it, in `stash`, the
/// swap, the renames and the removal the refused lines make work on folders that are no write
/// grant's own.
fn grant_folder_passes() -> [GrantFolderCase; 4] {
    [
        (
            "write inside it",
            "mkdir out stash",
            "echo new > out/new.txt",
            None,
            |r| holds_text(&r.join("out/new.txt"), "new\n"),
        ),
        (
            "swap two folders that are no write grant's own",
            "mkdir -p out stash/e stash/f && echo e > stash/e/a && echo f > stash/f/a",
            r#"perl -e 'my ($f, $t) = ("stash/e", "stash/f"); syscall(488, -2, $f, -2, $t, 2) == 0 or die "swap: $!\n"'"#,
            None,
            |r| holds_text(&r.join("stash/e/a"), "f\n") && holds_text(&r.join("stash/f/a"), "e\n"),
        ),
        (
            "rename a folder that is no write grant's own away, then another onto its name",
            "mkdir -p out stash/e stash/f && echo f > stash/f/a",
            r#"perl -e 'rename("stash/e", "stash/old") or die "rename: $!\n"; rename("stash/f", "stash/e") or die "rename onto: $!\n"'"#,
            None,
            |r| holds_text(&r.join("stash/e/a"), "f\n") && r.join("stash/old").is_dir(),
        ),
        (
            "remove a folder that is no write grant's own",
            "mkdir -p out stash/empty",
            r#"perl -e 'rmdir("stash/empty") or die "rmdir: $!\n"'"#,
            None,
            |r| nothing_stands_at(&r.join("stash/empty")),
        ),
    ]
}

/// What is refused: the folder `out` of a write grant is not swapped with a folder holding a
/// project file, either way round, renamed away or removed, no folder is renamed onto it, and its
/// project file is not written.
fn grant_folder_refusals() -> [GrantFolderCase; 6] {
    [
        (
            "write its project file",
            "mkdir out stash",
            "echo x > out/nika.yaml",
            Some("out/nika.yaml: Operation not permitted"),
            |r| nothing_stands_at(&r.join("out/nika.yaml")),
        ),
        (
            "swap a folder holding a project file with it",
            STASHED,
            r#"perl -e 'my ($f, $t) = ("stash/e", "out"); syscall(488, -2, $f, -2, $t, 2) == 0 or die "swap: $!\n"'"#,
            Some("swap: Operation not permitted"),
            |r| {
                nothing_stands_at(&r.join("out/nika.yaml"))
                    && holds_text(&r.join("out/keep.txt"), "kept\n")
            },
        ),
        (
            "swap it with a folder holding a project file",
            STASHED,
            r#"perl -e 'my ($f, $t) = ("out", "stash/e"); syscall(488, -2, $f, -2, $t, 2) == 0 or die "swap: $!\n"'"#,
            Some("swap: Operation not permitted"),
            |r| {
                nothing_stands_at(&r.join("out/nika.yaml"))
                    && holds_text(&r.join("out/keep.txt"), "kept\n")
            },
        ),
        (
            "rename it away, then a folder holding a project file onto it",
            STASHED,
            r#"perl -e 'rename("out", "stash/old") or die "rename: $!\n"; rename("stash/e", "out") or die "rename onto: $!\n"'"#,
            Some("rename: Operation not permitted"),
            |r| {
                nothing_stands_at(&r.join("out/nika.yaml"))
                    && holds_text(&r.join("out/keep.txt"), "kept\n")
                    && nothing_stands_at(&r.join("stash/old"))
            },
        ),
        (
            "rename a folder holding a project file onto it",
            "mkdir -p out stash/e && echo stashed > stash/e/nika.yaml",
            r#"perl -e 'rename("stash/e", "out") or die "rename onto: $!\n"'"#,
            Some("rename onto: Operation not permitted"),
            |r| {
                nothing_stands_at(&r.join("out/nika.yaml"))
                    && r.join("out").is_dir()
                    && holds_text(&r.join("stash/e/nika.yaml"), "stashed\n")
            },
        ),
        (
            "remove it",
            "mkdir out stash",
            r#"perl -e 'rmdir("out") or die "rmdir: $!\n"'"#,
            Some("rmdir: Operation not permitted"),
            |r| r.join("out").is_dir(),
        ),
    ]
}

/// Run one [`GrantFolderCase`] in a fresh folder: its setup outside the jail, then its line in a
/// real Seatbelt jail whose spec grants `out` and `stash` for writing and denies the project
/// paths of each ([`HELD`]), as an exec derivation does.
fn run_grant_folder_case((name, setup, line, refusal, check): GrantFolderCase) {
    let dir = std::env::temp_dir().join(format!("nika-sbx-grant-folder-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    let root = std::fs::canonicalize(&dir).expect("canonical case folder");
    let made = Command::new("/bin/sh")
        .args(["-c", setup])
        .current_dir(&root)
        .status()
        .expect("run the setup");
    assert!(made.success(), "{name}: setup");
    let at = root.display().to_string();
    let mut spec = SandboxSpec::new();
    spec.fs_write = vec![format!("{at}/out"), format!("{at}/stash")];
    for folder in ["out", "stash"] {
        for name in HELD {
            spec.fs_write_denied.push(format!("{at}/{folder}/{name}"));
        }
    }
    let mut cmd = ShellCommand::new(line);
    cmd.shell = true;
    let w = SeatbeltSandbox::new().confine(&spec, cmd).expect("confine");
    let out = Command::new(&w.program)
        .args(&w.args)
        .current_dir(&root)
        .output()
        .expect("spawn sandbox-exec");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        !out.status.success(),
        refusal.is_some(),
        "{name}: {line} · {stderr}"
    );
    if let Some(refusal) = refusal {
        assert!(
            stderr.contains(refusal),
            "{name}: the jail refused that step · {stderr}"
        );
    }
    assert!(check(&root), "{name}: what the folder holds afterwards");
    std::fs::remove_dir_all(&root).expect("remove the case folder");
}

/// The folder of a write grant, under a real Seatbelt jail, is written inside, but is not
/// removed, renamed or swapped as a whole, and no folder is renamed onto it; the same calls work
/// on a folder that is no write grant's own. Measured on the macOS that runs it.
#[test]
fn a_write_grant_folder_is_written_inside_but_stays_in_place() {
    if !SeatbeltSandbox::available() {
        #[allow(
            clippy::disallowed_macros,
            clippy::print_stderr,
            reason = "a skipped test names its reason on the test's own stderr"
        )]
        {
            eprintln!(
                "skip · a_write_grant_folder_is_written_inside_but_stays_in_place: \
                 /usr/bin/sandbox-exec absent, no live Seatbelt jail"
            );
        }
        return;
    }
    for case in grant_folder_passes()
        .into_iter()
        .chain(grant_folder_refusals())
    {
        run_grant_folder_case(case);
    }
}
