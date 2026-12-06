// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The `permits:` block — the declared capability boundary.
//!
//! Per spec `01-envelope.md` §permits · the workflow's entire blast
//! radius, declared in-file. **F-O8 « absent = zero authority »
//! (NEP-0003)** — a MISSING block is the UNDECLARED zero: every effect
//! is refused (`NIKA-AUTH-006` at check · `NIKA-SEC-004` at run in
//! defense-in-depth) and only the always-on floors (SSRF · blocklist ·
//! masking) stay on top. `permits: {}` is the LEGAL declared zero — a
//! workflow provably limited to pure compute.
//! **Once present, every category is DEFAULT-DENY unless
//! listed**. Escapes are refused statically (`nika check`) and fail at
//! runtime with `NIKA-SEC-004` (`security_error` · never fed back to an
//! `agent:` model).

use serde::{Deserialize, Serialize};

/// The declared capability boundary (spec `01-envelope.md` §permits).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Permits {
    /// `fs:` — filesystem reach (path globs · gitignore-style).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fs: Option<FsPermits>,
    /// `net:` — network reach (host allowlist · the in-file SSRF boundary).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net: Option<NetPermits>,
    /// `exec:` — shell reach (`false` · `true` · a program allowlist).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exec: Option<ExecPermit>,
    /// `tools:` — the `nika:`/`mcp:` tool surface (id globs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<String>>,
    /// `env:` — engine environment names passed through to child processes
    /// (exact POSIX names · no globs · NEP-0005). Omitted or empty = no
    /// passthrough: a child sees the runner env floor plus the task's
    /// authored `env:` map, nothing else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<Vec<String>>,
}

impl Permits {
    /// An empty boundary — pure compute (no fs · no net · no exec · no tools).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether `exec:` tasks are allowed at all under this boundary.
    ///
    /// An omitted `exec:` category is default-deny (spec §permits).
    #[must_use]
    pub fn allows_exec(&self) -> bool {
        !matches!(self.exec, None | Some(ExecPermit::No))
    }

    /// Whether the argv program `program` is allowed under `exec:`.
    ///
    /// String-form commands have no single program — they are governed by
    /// [`Self::allows_exec`] + the engine blocklist floor.
    #[must_use]
    pub fn allows_program(&self, program: &str) -> bool {
        match &self.exec {
            None | Some(ExecPermit::No) => false,
            Some(ExecPermit::Any) => true,
            Some(ExecPermit::Programs(list)) => list.iter().any(|p| p == program),
        }
    }

    /// Whether the tool id `tool` matches the declared `tools:` globs.
    ///
    /// Glob semantics follow the agent-whitelist rules (spec `02-verbs.md`
    /// §tool whitelist glob semantics), read by [`glob_matches`]: an exact
    /// id, a trailing `*` that stops at `/` and at the namespace colon
    /// (`mcp:browser/*` · `nika:*`), or a trailing `**` that crosses both
    /// (`nika:**` · `**`).
    #[must_use]
    pub fn allows_tool(&self, tool: &str) -> bool {
        match &self.tools {
            None => false,
            Some(globs) => globs.iter().any(|g| glob_matches(g, tool)),
        }
    }

    /// Whether the declared `tools:` globs admit every tool id that the agent
    /// whitelist entry `pattern` may admit. A tool id reads as with
    /// [`Self::allows_tool`]. A glob is read with the whitelist's reach: a
    /// single trailing `*` widens within one name, and any other star (`**`,
    /// or a star inside the name) may cross a `/`. It fits only when one
    /// starred grant admits a name of that reach after the text before its
    /// first star: `nika:*` covers `nika:read`, `nika:r*` and `nika:f*`, never
    /// `nika:**`, `nika:**l` nor `nika:connectome/*`, and `nika:f*` covers no
    /// glob.
    #[must_use]
    pub fn covers_tool_pattern(&self, pattern: &str) -> bool {
        let Some(globs) = &self.tools else {
            return false;
        };
        let Some(star) = pattern.find('*') else {
            return globs.iter().any(|g| glob_matches(g, pattern));
        };
        let (prefix, stars) = pattern.split_at(star);
        let reach = if stars == "*" {
            format!("{prefix}x")
        } else {
            format!("{prefix}x/x")
        };
        // The grant's own text before its star must lead the entry's: a
        // grant `nika:x*` admits `nika:x` only, never every name `nika:*` may.
        globs.iter().any(|g| {
            g.ends_with('*')
                && prefix.starts_with(g.trim_end_matches('*'))
                && glob_matches(g, &reach)
        })
    }

    /// Whether the engine variable `name` is declared for child passthrough.
    ///
    /// Exact-name match (NEP-0005 · no globs). The dangerous-name floor
    /// still strips a granted dangerous name at the spawn site — such an
    /// entry is an inert dead grant, flagged at check (`NIKA-AUTH-009`).
    #[must_use]
    pub fn allows_env_key(&self, name: &str) -> bool {
        match &self.env {
            None => false,
            Some(names) => names.iter().any(|n| n == name),
        }
    }

    /// The declared `env:` passthrough names (empty when the category is
    /// omitted) — the spawn sites' input to the composed child environment.
    #[must_use]
    pub fn env_passthrough(&self) -> &[String] {
        self.env.as_deref().unwrap_or_default()
    }
}

/// `fs:` — declared filesystem reach.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct FsPermits {
    /// Readable path globs. Empty/omitted = no reads.
    #[serde(default)]
    pub read: Vec<String>,
    /// Writable path globs. Empty/omitted = no writes.
    #[serde(default)]
    pub write: Vec<String>,
}

impl FsPermits {
    /// Construct from read + write path-glob lists (the downstream-constructor
    /// non-exhaustive structs need · forward-compat invariant #19).
    #[must_use]
    pub fn new(read: Vec<String>, write: Vec<String>) -> Self {
        Self { read, write }
    }
}

/// `net:` — declared network reach.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct NetPermits {
    /// Allowed HTTP(S) hosts (globs ok · `*.github.com`). Tightens the
    /// engine SSRF floor · never loosens it.
    #[serde(default)]
    pub http: Vec<String>,
}

impl NetPermits {
    /// Construct from an http host allowlist.
    #[must_use]
    pub fn new(http: Vec<String>) -> Self {
        Self { http }
    }
}

/// `exec:` — declared shell reach (closed tri-state).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ExecPermit {
    /// `exec: false` — this workflow runs zero shells.
    No,
    /// `exec: true` — any command (still blocklist-gated by the engine).
    Any,
    /// `exec: ["git", "cargo"]` — only these argv program names
    /// (`command[0]` of the array form).
    Programs(Vec<String>),
}

// Spec wire form (`01-envelope.md` §permits): `exec:` is `false | true |
// [programs]`, NOT serde's default externally-tagged `"No" | {"Programs":…}`.
// The engine's own parse/render paths are hand-written; these impls make the
// public serde surface agree with the spec so any future consumer (a cache, a
// snapshot, `nika-policy`) reads/writes the same shape the author typed.
impl Serialize for ExecPermit {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        match self {
            ExecPermit::No => serializer.serialize_bool(false),
            ExecPermit::Any => serializer.serialize_bool(true),
            ExecPermit::Programs(programs) => programs.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for ExecPermit {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Wire {
            Toggle(bool),
            Programs(Vec<String>),
        }
        Ok(match Wire::deserialize(deserializer)? {
            Wire::Toggle(false) => ExecPermit::No,
            Wire::Toggle(true) => ExecPermit::Any,
            Wire::Programs(programs) => ExecPermit::Programs(programs),
        })
    }
}

/// The tool-id separators. A tool id is `nika:<name>` or
/// `mcp:<server>/<tool>`, so `:` and `/` are what divide one NAME from
/// the next. Hosts and paths are NOT matched here — they carry their own
/// matchers (`nika_types::net::host_glob_matches` · `fit::path_glob_matches`),
/// which is why this one may reason about tool-id shape.
const TOOL_SEGMENT_SEPARATORS: [char; 2] = [':', '/'];

/// Glob match for tool ids, the `permits.tools` reading of spec `02-verbs.md` §tool whitelist
/// glob semantics. Public since v0.105.x (NEP-0002 v2.0's whitelist classification needs the ONE
/// matcher — a second spelling of the same rule would drift).
///
/// - An entry with no trailing star admits exactly itself.
/// - `*` alone admits every tool id, and so does `**` alone.
/// - A trailing `*` matches any characters except `/` and the namespace colon: `nika:*` admits
///   `nika:read`, never `nika:connectome/recall`, and `mcp:*` admits no MCP tool.
/// - A trailing `**` crosses both: `nika:**` admits `nika:connectome/recall`.
///
/// Either star must also end on a name boundary: the prefix ends on `:`, `/` or a `.` the author
/// wrote (the dotted family `mcp:files/files.*`), or the tail is empty, or (for `**`) the tail
/// starts on a separator.
///
/// ⚠️ **The `*` used to be a bare `starts_with`, and that was a hole.** A
/// grant reads as a family (`mcp:browser*` — "the browser server"), so a
/// tail that crosses into a DIFFERENT name silently widened it:
///
/// ```text
/// mcp:browser*  admitted  mcp:browser-evil     ← a different server
/// mcp:brow*     admitted  mcp:browser-evil     ← and it need not even be close
/// ```
///
/// With the name boundary above, a grant can only widen INTO the thing it
/// named, never SIDEWAYS into a neighbour that merely shares a prefix.
#[must_use]
pub fn glob_matches(glob: &str, value: &str) -> bool {
    let (prefix, deep) = match glob.strip_suffix("**") {
        Some(prefix) => (prefix, true),
        None => match glob.strip_suffix('*') {
            Some(prefix) => (prefix, false),
            None => return glob == value,
        },
    };
    // `**` alone admits every tool. A bare `*` is kept as the "every tool"
    // grant until nika-open/nika-spec#463 decides.
    if prefix.is_empty() {
        return true;
    }
    let Some(rest) = value.strip_prefix(prefix) else {
        return false;
    };
    // A single `*` stops at `/` and at the namespace colon (02).
    if !deep && rest.contains(TOOL_SEGMENT_SEPARATORS) {
        return false;
    }
    // A prefix that already ends on a separator has named its boundary
    // explicitly. A prefix that ends on a `.` the author wrote names the
    // dotted family (`mcp:files/files.*` admits `files.read`): the tail
    // widens into that name.
    rest.is_empty()
        || prefix.ends_with(TOOL_SEGMENT_SEPARATORS)
        || prefix.ends_with('.')
        || rest.starts_with(TOOL_SEGMENT_SEPARATORS)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn default_deny_once_present() {
        let p = Permits::new(); // permits: {}
        assert!(!p.allows_exec(), "omitted exec = no shells");
        assert!(!p.allows_tool("nika:read"), "omitted tools = no tools");
        assert!(!p.allows_program("git"));
    }

    #[test]
    fn exec_tristate() {
        let mut p = Permits::new();
        p.exec = Some(ExecPermit::No);
        assert!(!p.allows_exec());
        p.exec = Some(ExecPermit::Any);
        assert!(p.allows_exec());
        assert!(p.allows_program("anything"));
        p.exec = Some(ExecPermit::Programs(vec!["git".into(), "cargo".into()]));
        assert!(p.allows_exec());
        assert!(p.allows_program("git"));
        assert!(!p.allows_program("rm"));
    }

    /// 02 §tool whitelist: `.` is an ordinary character, so a grant that ends on `.`
    /// names the dotted family and admits its members, never a neighbour.
    #[test]
    fn a_grant_ending_on_a_dot_admits_its_dotted_family() {
        assert!(glob_matches("mcp:files/files.*", "mcp:files/files.read"));
        assert!(!glob_matches("mcp:files/files.*", "mcp:files/read"));
        assert!(!glob_matches("mcp:files/files.*", "mcp:files/filesx.read"));
        assert!(glob_matches("mcp:files/*", "mcp:files/files.read"));
        assert!(!glob_matches("mcp:files/files*", "mcp:files/filesx"));
    }

    #[test]
    fn tool_globs() {
        let mut p = Permits::new();
        p.tools = Some(vec![
            "nika:read".into(),
            "mcp:browser/*".into(),
            "nika:connectome/*".into(),
        ]);
        assert!(p.allows_tool("nika:read"));
        assert!(!p.allows_tool("nika:write"));
        assert!(p.allows_tool("mcp:browser/navigate"));
        assert!(!p.allows_tool("mcp:postgres/query"));
        assert!(p.allows_tool("nika:connectome/recall"));
    }

    #[test]
    fn glob_star_matches_empty_tail() {
        // `nika:*` admits every builtin — including a bare prefix boundary.
        assert!(glob_matches("nika:*", "nika:read"));
        assert!(glob_matches("nika:*", "nika:"));
        assert!(!glob_matches("nika:*", "mcp:x/y"));
        // no-star = exact only
        assert!(glob_matches("a", "a"));
        assert!(!glob_matches("a", "ab"));
    }

    /// ⭐ A grant may widen INTO the name it wrote, never SIDEWAYS into a
    /// neighbour that merely shares a prefix. `starts_with` could not tell
    /// the two apart, so `mcp:browser*` — which reads as "the browser
    /// server" — admitted `mcp:browser-evil`.
    #[test]
    fn a_tail_never_crosses_into_a_different_name() {
        // THE HOLE, closed. Both of these read as the browser server.
        assert!(
            !glob_matches("mcp:browser*", "mcp:browser-evil"),
            "a neighbouring server must not ride a shared prefix"
        );
        assert!(
            !glob_matches("mcp:brow*", "mcp:browser-evil"),
            "and it need not even be a close prefix"
        );
        assert!(
            !glob_matches("mcp:browser*", "mcp:browser-evil/navigate"),
            "nor may its tools"
        );

        // The SAME name, however, still widens — that is what was meant —
        // up to the `/`, which a single `*` never crosses; `**` does.
        assert!(glob_matches("mcp:browser*", "mcp:browser"));
        assert!(!glob_matches("mcp:browser*", "mcp:browser/navigate"));
        assert!(glob_matches("mcp:browser**", "mcp:browser/navigate"));
        assert!(!glob_matches("mcp:browser**", "mcp:browser-evil/navigate"));
    }

    /// 02 §tool whitelist glob semantics, per form: `*` matches any characters except `/` and
    /// never crosses the namespace colon, `**` crosses both.
    #[test]
    fn a_star_stops_at_a_slash_and_two_stars_cross_it() {
        assert!(glob_matches("nika:*", "nika:read"));
        assert!(!glob_matches("nika:*", "nika:connectome/recall"));
        assert!(glob_matches("nika:connectome/*", "nika:connectome/recall"));
        assert!(glob_matches("**", "nika:connectome/recall"));
        assert!(glob_matches("nika:**", "nika:connectome/recall"));
        assert!(!glob_matches("nika:**", "mcp:files/read"));
        assert!(glob_matches("mcp:files/*", "mcp:files/files.read"));
        assert!(!glob_matches("mcp:*", "mcp:files/read"));
        assert!(glob_matches("mcp:**", "mcp:files/read"));
        assert!(
            !glob_matches("nika*", "nika:read"),
            "nor the namespace colon"
        );
        let mut p = Permits::new();
        p.tools = Some(vec!["nika:*".into()]);
        assert!(p.allows_tool("nika:read"));
        assert!(!p.allows_tool("nika:connectome/recall"));
    }

    /// An agent whitelist entry fits `permits.tools` only inside one grant,
    /// and a tool id reads as it does for an `invoke:`.
    #[test]
    fn an_agent_whitelist_entry_fits_only_inside_a_grant() {
        let mut p = Permits::new();
        p.tools = Some(vec!["nika:*".into(), "mcp:browser/*".into()]);
        for fits in [
            "nika:read",
            "nika:r*",
            "nika:*",
            "mcp:browser/navigate",
            "mcp:browser/*",
        ] {
            assert!(p.covers_tool_pattern(fits), "{fits}");
        }
        for wider in [
            "nika:**",
            "nika:connectome/*",
            "**",
            "mcp:*",
            "mcp:**",
            "mcp:browser/**",
        ] {
            assert!(!p.covers_tool_pattern(wider), "{wider}");
        }
        for id in [
            "nika:read",
            "nika:connectome/recall",
            "mcp:browser/navigate",
        ] {
            assert_eq!(p.covers_tool_pattern(id), p.allows_tool(id), "{id}");
        }
        assert!(!Permits::new().covers_tool_pattern("nika:read"));
    }

    /// A whitelist glob keeps its own reach: a star inside a name widens it,
    /// and a `**` anywhere may cross a `/`.
    #[test]
    fn an_agent_glob_is_read_with_the_whitelist_reach() {
        let grants = |tools: &[&str]| {
            let mut p = Permits::new();
            p.tools = Some(tools.iter().map(|t| (*t).to_owned()).collect());
            p
        };
        for (grant, entry) in [
            ("nika:f*", "nika:f*"),
            ("nika:*", "nika:**l"),
            ("mcp:*", "mcp:**d"),
            ("nika:fx", "nika:f*"),
            ("mcp:files/*", "mcp:files/*.read"),
            ("nika:x*", "nika:*"),
            ("mcp:x/*", "mcp:**"),
            ("mcp:files/files.x*", "mcp:files/files.*"),
        ] {
            assert!(
                !grants(&[grant]).covers_tool_pattern(entry),
                "{entry} beyond {grant}"
            );
        }
        for (grant, entry) in [
            ("nika:*", "nika:f*"),
            ("nika:**", "nika:**l"),
            ("mcp:**", "mcp:**d"),
            ("**", "mcp:files/*.read"),
        ] {
            assert!(
                grants(&[grant]).covers_tool_pattern(entry),
                "{entry} within {grant}"
            );
        }
    }

    /// Every idiom the spec teaches and the corpus writes puts the `*`
    /// after a separator already, so the boundary rule costs them nothing.
    #[test]
    fn the_taught_idioms_are_untouched() {
        assert!(glob_matches("mcp:browser/*", "mcp:browser/navigate"));
        assert!(glob_matches("nika:*", "nika:write"));
        assert!(glob_matches("nika:connectome/*", "nika:connectome/recall"));
        // `*` alone stays the deliberate everything-grant.
        assert!(glob_matches("*", "mcp:anything/at-all"));
        assert!(glob_matches("*", ""));
        // and a sibling namespace is still refused
        assert!(!glob_matches("mcp:browser/*", "mcp:postgres/query"));
    }

    #[test]
    fn exec_serde_speaks_the_spec_wire_form() {
        use serde_json::{from_str, json, to_value};
        // M2 (Gate-11): the tri-state serializes as `false | true | [programs]`
        // (spec 01-envelope §permits), NOT serde's default `"No" | {"Programs":…}`.
        assert_eq!(to_value(ExecPermit::No).unwrap(), json!(false));
        assert_eq!(to_value(ExecPermit::Any).unwrap(), json!(true));
        assert_eq!(
            to_value(ExecPermit::Programs(vec!["git".into(), "cargo".into()])).unwrap(),
            json!(["git", "cargo"])
        );
        assert_eq!(from_str::<ExecPermit>("false").unwrap(), ExecPermit::No);
        assert_eq!(from_str::<ExecPermit>("true").unwrap(), ExecPermit::Any);
        assert_eq!(
            from_str::<ExecPermit>(r#"["git"]"#).unwrap(),
            ExecPermit::Programs(vec!["git".into()])
        );
    }

    #[test]
    fn empty_permits_round_trips_as_braces() {
        use serde_json::{from_str, to_string};
        // `permits: {}` is pure compute — no explicit nulls in the wire form.
        assert_eq!(to_string(&Permits::new()).unwrap(), "{}");
        assert_eq!(from_str::<Permits>("{}").unwrap(), Permits::new());
        // a partial boundary round-trips field-for-field with absent = dropped.
        let mut p = Permits::new();
        p.exec = Some(ExecPermit::No);
        p.tools = Some(vec!["nika:read".into()]);
        let wire = to_string(&p).unwrap();
        assert_eq!(from_str::<Permits>(&wire).unwrap(), p);
        assert!(
            !wire.contains("null"),
            "skip_serializing_if drops absent categories"
        );
    }

    #[test]
    fn env_passthrough_returns_exactly_what_was_declared() {
        // The accessor the spawn sites read to compose a child environment
        // (NEP-0005). It had NO test, and cargo-mutants proved the cost:
        // three mutants survived here, returning an empty slice, a slice of
        // one empty name, and a slice naming "xyzzy" — a mutant able to
        // invent an environment name nobody declared, undetected. An
        // accessor on the authority boundary has to be pinned by VALUE.
        let mut p = Permits::new();
        assert!(
            p.env_passthrough().is_empty(),
            "an omitted env: category passes nothing through"
        );

        p.env = Some(vec!["HOME".into(), "TZ".into()]);
        assert_eq!(
            p.env_passthrough(),
            ["HOME".to_string(), "TZ".to_string()],
            "the accessor returns the declared names, in order, and nothing else"
        );

        p.env = Some(Vec::new());
        assert!(
            p.env_passthrough().is_empty(),
            "an explicitly empty env: is still nothing, not a default"
        );
    }
}
