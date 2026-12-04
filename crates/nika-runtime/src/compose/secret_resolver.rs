// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Injected production resolver for authored `secrets:` stores.

use crate::{SecretResolveError, WorkflowSecretResolver};
use nika_schema::types::{SecretRef, SecretSource};

/// The production workflow-`secrets:` resolver — the `env` + `file` stores
/// (MINOR-B). This is the composition root's sanctioned secret-store
/// boundary; the runtime core never reads env/files itself.
///
/// A resolved value is returned directly to the in-memory `secrets`
/// namespace and is never logged here.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct EnvFileSecretResolver;

impl WorkflowSecretResolver for EnvFileSecretResolver {
    fn resolve(&self, name: &str, reference: &SecretRef) -> Result<String, SecretResolveError> {
        self.resolve_withholding(name, reference, &|_| false)
    }

    /// A `file` store is opened once; the identity `fstat` gives for that handle is judged
    /// against `withheld`, then the value is read from the same handle.
    fn resolve_withholding(
        &self,
        name: &str,
        reference: &SecretRef,
        withheld: &dyn Fn((u64, u64)) -> bool,
    ) -> Result<String, SecretResolveError> {
        let miss = |reason: &str| SecretResolveError {
            name: name.to_owned(),
            reason: reason.to_owned(),
        };
        match reference.source {
            SecretSource::Env => {
                #[allow(clippy::disallowed_methods)]
                let value = std::env::var(&reference.key)
                    .map_err(|_| miss(&format!("env var `{}` is not set", reference.key)))?;
                if value.is_empty() {
                    return Err(miss(&format!("env var `{}` is empty", reference.key)));
                }
                Ok(value)
            }
            SecretSource::File => {
                let raw = read_judged(&reference.key, withheld).map_err(|why| miss(&why))?;
                let value = raw.trim_end_matches(['\n', '\r']).to_owned();
                if value.is_empty() {
                    return Err(miss(&format!("file `{}` is empty", reference.key)));
                }
                Ok(value)
            }
            SecretSource::Vault => Err(miss("`vault` secrets are not yet runtime-resolvable")),
        }
    }
}

/// Open the `file` store at `path` once, judge the identity `fstat` gives for that handle against
/// `withheld` (ADR-157), then read the value from the same handle. Why it was not read, as text.
fn read_judged(path: &str, withheld: &dyn Fn((u64, u64)) -> bool) -> Result<String, String> {
    let opened = std::fs::File::open(path); // seam-bypass-ok: the injected resolver IS the sanctioned store boundary (MINOR-B · runtime cores never read files)
    let mut file = opened.map_err(|error| format!("file `{path}` unreadable: {error}"))?;
    #[cfg(unix)]
    {
        let identity = nika_fs::handle_identity(&file)
            .map_err(|error| format!("file `{path}` unreadable: {error}"))?;
        if identity.is_some_and(withheld) {
            return Err(format!(
                "file `{path}` opened the credential file of a project connection, which no \
                 workflow reads"
            ));
        }
    }
    #[cfg(not(unix))]
    let _ = withheld;
    let mut raw = String::new();
    std::io::Read::read_to_string(&mut file, &mut raw)
        .map_err(|error| format!("file `{path}` unreadable: {error}"))?;
    Ok(raw)
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    /// ADR-157 · the production resolver judges the file it OPENED: an identity the run
    /// withholds is refused and its value never read; any other file reads as before.
    #[cfg(unix)]
    #[test]
    fn a_file_store_whose_open_is_withheld_is_never_read() {
        use std::os::unix::fs::MetadataExt as _;
        let path = std::env::temp_dir().join(format!("nika-judged-secret-{}", std::process::id()));
        std::fs::write(&path, "operator-key\n").expect("write");
        let meta = std::fs::metadata(&path).expect("meta");
        let identity = (meta.dev(), meta.ino());
        let reference = SecretRef::new(SecretSource::File, path.display().to_string());
        let refused =
            EnvFileSecretResolver.resolve_withholding("k", &reference, &|id| id == identity);
        // No resolved value is ever printed, even by a failing assertion.
        let said = refused
            .err()
            .map(|error| error.to_string())
            .unwrap_or_default();
        assert!(
            !said.is_empty() && !said.contains("operator-key"),
            "a withheld file store is refused without its value"
        );
        let read = EnvFileSecretResolver.resolve_withholding("k", &reference, &|_| false);
        assert!(
            read.ok().as_deref() == Some("operator-key"),
            "any other file store is read"
        );
        let _ = std::fs::remove_file(&path);
    }
}
