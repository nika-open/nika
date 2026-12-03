// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Explicit stable-release updates. Only this verb consults the release endpoint.
//! The running executable determines ownership; other copies on PATH are never destinations.

// This host verb runs fixed-argv installer utilities outside any workflow.
// ShellExecutor owns workflow shell text and permits, and cannot pass the staged file descriptor to tar.
#![allow(clippy::disallowed_types)]

use crate::{
    binary_identity::{Installer, Places, parse_version_output, version_order},
    output::VerbOutput,
};
use sha2::{Digest, Sha256};
use std::{
    cmp::Ordering,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::Command,
};

const LATEST: &str = "https://api.github.com/repos/nika-open/nika/releases/latest";
const DOWNLOADS: &str = "https://github.com/nika-open/nika/releases/download";
const FORMULA: &str = "nika-open/tap/nika";

#[derive(Debug)]
enum Owner {
    Standalone,
    Brew { brew: PathBuf, keg: PathBuf },
    Nikaup { manager: PathBuf, launcher: PathBuf },
    Other(String),
}

impl Owner {
    fn label(&self) -> &str {
        match self {
            Self::Standalone => "standalone",
            Self::Brew { .. } => "Homebrew",
            Self::Nikaup { .. } => "nikaup release",
            Self::Other(label) => label,
        }
    }
}

fn is_proxy(launcher: &Path) -> bool {
    let mut prefix = Vec::new();
    fs::File::open(launcher)
        .and_then(|f| f.take(256).read_to_end(&mut prefix))
        .is_ok()
        && prefix
            .split(|b| *b == b'\n')
            .nth(1)
            .is_some_and(|line| line.starts_with(b"# nika channel proxy written by nikaup"))
}

fn owner(
    exe: &Path,
    invoked: &Path,
    home: &Path,
    cargo: Option<&Path>,
    channel: Option<&str>,
) -> Owner {
    let kind = Places::new(Some(home), cargo).installer(exe, exe);
    let local = home.join(".local/bin");
    let name = invoked
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    if invoked.parent() == Some(local.as_path()) && is_proxy(invoked) {
        if matches!(name, "nika" | "nika-release")
            && (name == "nika-release" || matches!(channel, None | Some("" | "release")))
        {
            return Owner::Nikaup {
                manager: local.join("nikaup"),
                launcher: invoked.to_owned(),
            };
        }
        return Owner::Other("nikaup development channel (see nikaup status)".into());
    }
    if kind == Installer::Homebrew
        && let Some(cellar) = exe
            .ancestors()
            .find(|p| p.file_name().is_some_and(|s| s == "Cellar"))
        && let (Some(prefix), Some(keg)) = (cellar.parent(), exe.ancestors().nth(2))
    {
        return Owner::Brew {
            brew: prefix.join("bin/brew"),
            keg: keg.to_owned(),
        };
    }
    if kind == Installer::InstallSh || (kind == Installer::Unknown && exe == local.join("nika")) {
        return Owner::Standalone;
    }
    Owner::Other(kind.as_str().into())
}

fn call(command: &mut Command) -> Result<(), String> {
    let status = command.status().map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "{} exited with {status}",
            command.get_program().to_string_lossy()
        ))
    }
}

fn stdout(command: &mut Command) -> Result<String, String> {
    let result = command.output().map_err(|e| e.to_string())?;
    if !result.status.success() {
        return Err(format!(
            "{}: {}",
            command.get_program().to_string_lossy(),
            String::from_utf8_lossy(&result.stderr).trim()
        ));
    }
    String::from_utf8(result.stdout).map_err(|e| e.to_string())
}

fn curl(url: &str, limit: &str) -> Command {
    let mut cmd = Command::new("curl");
    cmd.args([
        "-q",
        "--fail",
        "--silent",
        "--show-error",
        "--location",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--connect-timeout",
        "10",
        "--max-time",
        "180",
        "--max-filesize",
        limit,
        url,
    ]);
    cmd
}

fn published_tag(json: &serde_json::Value) -> Result<&str, String> {
    let version = json["tag_name"]
        .as_str()
        .and_then(|s| s.strip_prefix('v'))
        .filter(|s| {
            s.bytes().all(|b| b.is_ascii_digit() || b == b'.') && version_order(s, s).is_some()
        });
    if json["draft"] == false
        && json["prerelease"] == false
        && let Some(v) = version
    {
        return Ok(v);
    }
    Err("the release endpoint did not return a published stable tag".into())
}

fn asset_name(version: &str) -> Result<String, String> {
    let os = std::env::consts::OS;
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        _ => return Err("unsupported release architecture".into()),
    };
    if !matches!(os, "macos" | "linux") {
        return Err("no native release for this OS".into());
    }
    Ok(format!("nika-{os}-{arch}-{version}.tar.gz"))
}

fn checksum(manifest: &str, name: &str) -> Result<String, String> {
    let mut found = manifest.lines().filter_map(|line| {
        let mut words = line.split_whitespace();
        let digest = words.next()?;
        (words.next() == Some(name) && words.next().is_none()).then_some(digest)
    });
    let expected = found
        .next()
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| format!("no valid SHA-256 for {name}"))?;
    if found.next().is_some() {
        return Err(format!("duplicate SHA-256 for {name}"));
    }
    Ok(expected.to_ascii_lowercase())
}

fn verify_version(exe: &Path, version: &str) -> Result<(), String> {
    let output = stdout(Command::new(exe).arg("--version"))?;
    if parse_version_output(&output).is_some_and(|b| b.version == version) {
        Ok(())
    } else {
        Err(format!("{} did not report nika {version}", exe.display()))
    }
}

#[cfg(unix)]
fn install_archive(
    exe: &Path,
    archive: &Path,
    expected: &str,
    version: &str,
    original: &fs::File,
) -> Result<(), String> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let mut hash = Sha256::new();
    io::copy(
        &mut fs::File::open(archive).map_err(|e| e.to_string())?,
        &mut hash,
    )
    .map_err(|e| e.to_string())?;
    if format!("{:x}", hash.finalize()) != expected {
        return Err("release archive checksum mismatch".into());
    }
    let dir = exe.parent().ok_or("installation has no parent directory")?;
    let staged = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    call(
        Command::new("tar")
            .arg("-xOzf")
            .arg(archive)
            .arg("nika")
            .stdout(staged.reopen().map_err(|e| e.to_string())?),
    )?;
    staged
        .as_file()
        .set_permissions(fs::Permissions::from_mode(0o755))
        .map_err(|e| e.to_string())?;
    staged.as_file().sync_all().map_err(|e| e.to_string())?;
    let candidate = staged.into_temp_path();
    verify_version(&candidate, version)?;
    original
        .try_lock()
        .map_err(|e| format!("another update may be active: {e}"))?;
    let before = original.metadata().map_err(|e| e.to_string())?;
    let now = fs::symlink_metadata(exe).map_err(|e| e.to_string())?;
    if !now.is_file() || (now.dev(), now.ino()) != (before.dev(), before.ino()) {
        return Err("the destination changed during the update; run nika upgrade again".into());
    }
    candidate.persist(exe).map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(unix)]
fn standalone(exe: &Path, version: &str, original: &fs::File) -> Result<(), String> {
    let name = asset_name(version)?;
    let base = format!("{DOWNLOADS}/v{version}");
    let expected = checksum(
        &stdout(&mut curl(&format!("{base}/SHA256SUMS"), "1048576"))?,
        &name,
    )?;
    let archive = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
    call(
        curl(&format!("{base}/{name}"), "536870912")
            .arg("--output")
            .arg(archive.path()),
    )?;
    install_archive(exe, archive.path(), &expected, version, original)
}

fn apply(owner: &Owner, exe: &Path, version: &str, original: &fs::File) -> Result<(), String> {
    match owner {
        #[cfg(unix)]
        Owner::Standalone => standalone(exe, version, original),
        Owner::Brew { brew, keg } => {
            let prefix =
                PathBuf::from(stdout(Command::new(brew).args(["--prefix", FORMULA]))?.trim());
            if prefix.canonicalize().map_err(|e| e.to_string())? != *keg {
                return Err("the Homebrew formula does not own this binary".into());
            }
            call(Command::new(brew).args(["upgrade", FORMULA]))?;
            verify_version(&prefix.join("bin/nika"), version)
        }
        Owner::Nikaup { manager, launcher } => {
            call(Command::new(manager).args(["update", "release"]))?;
            verify_version(launcher, version)
        }
        _ => Err(format!(
            "{} is managed by {}. Update it through its source or package manager; use nika doctor --verbose to inspect PATH.",
            exe.display(),
            owner.label()
        )),
    }
}

fn upgrade(check: bool) -> Result<String, String> {
    let exe = std::env::current_exe()
        .and_then(fs::canonicalize)
        .map_err(|e| e.to_string())?;
    let original = fs::File::open(&exe).map_err(|e| e.to_string())?;
    let home = crate::probe::home_dir().ok_or("cannot identify the home directory")?;
    // Only the channel and installation directories are read; this verb needs no credentials.
    #[allow(clippy::disallowed_methods)]
    let (cargo, channel) = (
        std::env::var_os("CARGO_HOME").map(PathBuf::from),
        std::env::var("NIKA_CHANNEL").ok(),
    );
    let invoked = std::env::args_os()
        .next()
        .map(PathBuf::from)
        .unwrap_or_default();
    let owner = owner(&exe, &invoked, &home, cargo.as_deref(), channel.as_deref());
    let build = nika_runtime::engine_identity();
    let current = build.engine_version();
    let summary = format!(
        "nika {current} ({}) · {} · {}",
        build.build_sha(),
        exe.display(),
        owner.label()
    );
    if !check && matches!(owner, Owner::Other(_)) {
        return Err(format!(
            "{summary}\nUse this installation's package manager or rebuild the checkout. See nika doctor --verbose for the copies on PATH."
        ));
    }
    let json = stdout(&mut curl(LATEST, "4194304")).map_err(|e| format!("{summary}\n{e}"))?;
    let release = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    let next = published_tag(&release)?;
    let order =
        version_order(current, next).ok_or("cannot compare the running and published versions")?;
    if order != Ordering::Less {
        return Ok(format!(
            "{summary}\nLatest release: v{next}. This build is current or newer."
        ));
    }
    if check {
        return Ok(format!(
            "{summary}\nLatest release: v{next}. An update is available."
        ));
    }
    apply(&owner, &exe, next, &original)?;
    Ok(format!(
        "Updated {} to nika {next} ({})",
        exe.display(),
        owner.label()
    ))
}

/// Inspect or update the running installation.
#[must_use]
pub fn run(check: bool) -> VerbOutput {
    match upgrade(check) {
        Ok(s) => VerbOutput::ok(s),
        Err(e) => VerbOutput::env(format!("nika upgrade: {e}")),
    }
}

#[cfg(all(test, unix))]
#[path = "upgrade_tests.rs"]
mod tests;
