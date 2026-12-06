// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The catalog binding of an MCP server (ADR-159 · spec 02 §The cost of an
//! MCP call): the registry's additive `catalog` field names, by id or alias,
//! the catalog entry whose price the server's calls read. A price binds to
//! that entry, never to the server's registry name or to the alias a workflow
//! writes.
//!
//! - **Not identity.** The binding is neither pinned nor part of the
//!   lockfile identity: the approval of the server's whole registry entry
//!   holds it ([`crate::approvals`]), so a changed binding refuses that server
//!   (NIKA-MCP-006) until `nika mcp approve` records its entry again.
//! - **A remote server's binding is judged before any request**
//!   (NIKA-MCP-007): the bound entry must be one the engine's catalog holds,
//!   and its remote URLs must include the server's URL, each compared in its
//!   normal form. A paid server never reads as a free one. The rule is
//!   `nika_vocab::project::mcp_catalog_refusal`, which the check applies too.
//! - **A server the engine starts** may bind any entry: one the catalog does
//!   not hold prices nothing, so its calls read unpriced unless the engine
//!   runs the server local.

use nika_catalog::McpServer;

use crate::client::McpServerConfig;
use crate::pin::PinError;

#[cfg(test)]
pub(crate) mod test_catalog;
#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests;

/// How the engine finds a catalog entry by id or alias:
/// [`nika_catalog::find_mcp_server`] in production, a test catalog in the
/// tests.
pub(crate) type CatalogLookup = fn(&str) -> Option<&'static McpServer>;

/// The catalog entry `config` is bound to, `None` when it binds none or one
/// `lookup` does not hold.
pub(crate) fn bound_entry(
    config: &McpServerConfig,
    lookup: CatalogLookup,
) -> Option<&'static McpServer> {
    lookup(config.catalog.as_deref()?)
}

/// Why the catalog binding of the remote entry `config`, reached at `url` (a
/// URL the URL rules admitted), cannot price it, or `None` when it binds no
/// entry or one whose remote URLs include `url`.
pub(crate) fn catalog_refusal(
    config: &McpServerConfig,
    url: &url::Url,
    lookup: CatalogLookup,
) -> Option<String> {
    let id = config.catalog.as_deref()?;
    let remotes = lookup(id).map(remotes_of);
    nika_schema::types::project::mcp_catalog_refusal(id, url, remotes.as_deref())
}

/// Judge the catalog binding of the remote entry `config` at `url` before any
/// request, against the engine's catalog.
///
/// # Errors
///
/// [`PinError::Refused`] (NIKA-MCP-007) naming the rule the binding breaks.
pub(crate) fn vet_catalog(config: &McpServerConfig, url: &url::Url) -> Result<(), PinError> {
    match catalog_refusal(config, url, nika_catalog::find_mcp_server) {
        Some(why) => Err(PinError::Refused {
            server: config.name.clone(),
            why,
        }),
        None => Ok(()),
    }
}

/// The remote URL of `entry` that `url` is, written as the entry writes it:
/// the key a price row that holds for one remote URL is found by. Compared by
/// the one comparison [`catalog_refusal`] judges a binding by
/// (`nika_vocab::project::mcp_catalog_remote`).
pub(crate) fn remote_of(entry: &'static McpServer, url: &url::Url) -> Option<&'static str> {
    nika_schema::types::project::mcp_catalog_remote(url, &remotes_of(entry))
}

/// The remote URLs of `entry`, as the entry writes them.
fn remotes_of(entry: &'static McpServer) -> Vec<&'static str> {
    entry.remotes.iter().map(|remote| remote.url).collect()
}
