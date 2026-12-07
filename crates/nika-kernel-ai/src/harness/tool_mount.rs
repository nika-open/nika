// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The engine's own tool server, as one agent session mounts it (spec 02 §Harness images,
//! `draw:`): [`HarnessToolMount`]. The server is the engine's, reached on loopback with a bearer
//! the engine made for it; that bearer is the one secret this seam carries, never the
//! harness's own credential, and it is never rendered.

/// The engine's own MCP tool server mounted on one agent session: the name the agent sees it
/// by, the tools it serves, its loopback Streamable HTTP endpoint and the bearer it requires.
///
/// A backend that honours it names exactly this server when the session opens and answers a
/// permission ask about one of [`Self::tools`] itself, once; a backend whose session cannot
/// mount it refuses before the session opens, never opening one without it
/// ([`super::HarnessRequest::tool_mount`]).
///
/// The bearer reaches only the session that mounts the server: it is read through
/// [`Self::bearer()`] and left out of the `Debug` rendering, so no record, trace, event or error
/// built from a request holds it.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct HarnessToolMount {
    /// The MCP server name the agent sees (`nika`: Claude Code names a tool of it
    /// `mcp__nika__<tool>`).
    pub server: String,
    /// The names of the tools the server serves, as the agent calls them.
    pub tools: Vec<String>,
    /// The server's loopback Streamable HTTP endpoint (`http://127.0.0.1:<port>/mcp`).
    pub url: String,
    /// The bearer the server requires (see [`Self::bearer()`]).
    bearer: String,
}

impl HarnessToolMount {
    /// Construct (INV-019): the server `server` serving `tools` at `url`, behind `bearer`.
    #[must_use]
    pub fn new(
        server: impl Into<String>,
        tools: Vec<String>,
        url: impl Into<String>,
        bearer: impl Into<String>,
    ) -> Self {
        Self {
            server: server.into(),
            tools,
            url: url.into(),
            bearer: bearer.into(),
        }
    }

    /// The bearer the server requires, for the one header that carries it to the session. It
    /// belongs in no record, trace, event, error or log line.
    #[must_use]
    pub fn bearer(&self) -> &str {
        &self.bearer
    }
}

/// The server, its tools and its endpoint; the bearer is left out, which the rendering's
/// closing `..` says.
impl core::fmt::Debug for HarnessToolMount {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("HarnessToolMount")
            .field("server", &self.server)
            .field("tools", &self.tools)
            .field("url", &self.url)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY_TEXT: &str = "f3a9c1d07be24e6a9c55d1e08b7a4f21";

    fn mount() -> HarnessToolMount {
        let tools = vec!["draw_image".to_owned()];
        HarnessToolMount::new("nika", tools, "http://127.0.0.1:4242/mcp", KEY_TEXT)
    }

    /// The rendering names the server, its tools and its endpoint, and holds the bearer
    /// nowhere: neither alone nor inside a request that carries the mount.
    #[test]
    fn the_debug_rendering_never_holds_the_bearer() {
        let rendered = format!("{:?}", mount());
        assert_eq!(
            rendered,
            "HarnessToolMount { server: \"nika\", tools: [\"draw_image\"], \
             url: \"http://127.0.0.1:4242/mcp\", .. }"
        );
        let request = crate::harness::HarnessRequest::new("draw", "/tmp").with_tool_mount(mount());
        let carried = format!("{request:?}");
        assert!(carried.contains("tool_mount: Some(HarnessToolMount { server: \"nika\""));
        assert!(!carried.contains(KEY_TEXT));
        let pretty = format!("{request:#?}");
        assert!(!pretty.contains(KEY_TEXT));
    }

    /// The bearer is read whole, for the one header that carries it; two mounts that differ
    /// only by it are two mounts.
    #[test]
    fn the_bearer_is_read_whole_and_tells_two_mounts_apart() {
        // Compared, never printed: a failed equality would show the bearer.
        assert!(mount().bearer() == KEY_TEXT, "the bearer is read whole");
        let other = HarnessToolMount::new(
            "nika",
            vec!["draw_image".to_owned()],
            "http://127.0.0.1:4242/mcp",
            "another",
        );
        assert_ne!(mount(), other);
        let kept = mount();
        assert_eq!(kept.clone(), kept);
    }
}
