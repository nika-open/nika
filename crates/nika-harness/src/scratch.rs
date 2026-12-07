// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The folder a seat works in for one call or one session: new, empty, readable by its owner
//! only, and removed with the value that holds it.
//!
//! Every such folder of this crate comes from [`private`]: a one-shot (`codex exec`, the CLI
//! one-shots, an ACP `infer:` turn), an ACP authoring call, a session offer, a conversation,
//! and the folder that holds what a profile hands the seat. None is created with the system's
//! default permissions.

use std::io;
use std::path::Path;

/// A new folder named `prefix` and a random tail, in `parent` or else in the system temporary
/// directory (`TMPDIR`). On Unix it is created with mode 0700, which the umask can only narrow,
/// so it is readable by its owner only. It is made by one `mkdir`, which fails rather than
/// follow anything already at that name: the folder is new and empty, never a link. It is
/// removed, with what the seat left in it, when the returned value drops, which an error or a
/// cancelled call does too.
///
/// # Errors
///
/// The folder cannot be created.
pub(crate) fn private(prefix: &str, parent: Option<&Path>) -> io::Result<tempfile::TempDir> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(prefix);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    match parent {
        Some(parent) => builder.tempdir_in(parent),
        None => builder.tempdir(),
    }
}

#[cfg(test)]
mod tests;
