// SPDX-License-Identifier: Apache-2.0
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

use crate::ToolWhitelist;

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
    /// `tools:` — the `nika:`/`mcp:` tool surface (an ordered list of id globs, a `!` line denies).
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

    /// Whether the declared `tools:` list grants the tool id `tool`.
    ///
    /// The list is read as an agent's `tools:` is (spec `02-verbs.md` §Tool
    /// whitelist · [`ToolWhitelist::of_grants`]): a `*` anywhere stops at `/`
    /// and at the namespace colon (`mcp:browser/*` · `mcp:*/read` · `nika:*`),
    /// a `**` crosses both (`nika:**` · `**`), a `!` line denies, and the last
    /// line that matches decides. A list of `!` lines alone grants nothing.
    #[must_use]
    pub fn allows_tool(&self, tool: &str) -> bool {
        self.tool_list().admits(tool)
    }

    /// Whether the declared `tools:` list grants every tool id that the agent
    /// whitelist entry `pattern`, read alone, may admit: one grant contains
    /// it, and no later `!` line takes back a tool of it that no later grant
    /// gives again. `nika:*` covers `nika:read`, `nika:r*` and `nika:*`, and
    /// `mcp:*/*` covers `mcp:files/*` and `mcp:*/read`; never `nika:**`,
    /// `nika:connectome/*` nor `mcp:files/**`.
    #[must_use]
    pub fn covers_tool_pattern(&self, pattern: &str) -> bool {
        self.tool_grants(&[pattern]) == [ToolGrant::Granted]
    }

    /// What the declared `tools:` list says of each entry of `asked`, an
    /// agent's `tools:` list or one tool id alone. A tool a later `!` entry of
    /// `asked` denies is not asked for, so `["nika:*", "!nika:write"]` fits the
    /// grants `["nika:*", "!nika:write"]` and `["nika:*"]` does not.
    #[must_use]
    pub fn tool_grants<S: AsRef<str>>(&self, asked: &[S]) -> Vec<ToolGrant<'_>> {
        let (granted, asked) = (self.tool_list(), ToolWhitelist::new(asked));
        let lines = self.tools.as_deref().unwrap_or_default();
        (granted.grants_each(&asked).into_iter())
            .map(|held| match held {
                Ok(()) => ToolGrant::Granted,
                Err(line) => (line.and_then(|at| lines.get(at)))
                    .map_or(ToolGrant::Outside, |line| ToolGrant::Denied(line)),
            })
            .collect()
    }

    /// The declared `tools:` list, compiled: an omitted one is the empty list.
    fn tool_list(&self) -> ToolWhitelist {
        ToolWhitelist::of_grants(self.tools.iter().flatten())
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

/// What the `tools:` list of a boundary says of an entry a workflow asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ToolGrant<'a> {
    /// It grants every tool the entry asks for; a `!` entry asks for none.
    Granted,
    /// This `!` line of it denies a tool the entry asks for: for one tool id,
    /// the line that decides it. A pure builtin, which needs no grant, is
    /// denied all the same (spec `01-envelope.md` §permits).
    Denied(&'a str),
    /// No line grants the entry whole, and none denies it.
    Outside,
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

/// Glob match for tool ids: one line of `permits.tools`, in the reading of spec `02-verbs.md`
/// §tool whitelist glob semantics. Public since v0.105.x (NEP-0002 v2.0's whitelist classification needs the ONE
/// matcher — a second spelling of the same rule would drift).
///
/// - A `*`, wherever it sits in the entry, matches any characters except `/` and the namespace
///   colon: `mcp:*/*` admits `mcp:files/read` but never `mcp:files/a/b`, and `nika:*` admits
///   `nika:read` but never `nika:connectome/recall`.
/// - A `**` matches any characters, `/` and the colon included: `nika:**` admits
///   `nika:connectome/recall`.
/// - Every other character, a `.` included, matches itself.
/// - A bare `*` admits every tool id, as a bare `**` does.
/// - A `!` line admits nothing: one line is not a list, whose order [`Permits::allows_tool`] reads.
#[must_use]
pub fn glob_matches(glob: &str, value: &str) -> bool {
    ToolWhitelist::of_grants([glob]).admits(value)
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
        assert!(glob_matches("mcp:files/files*", "mcp:files/filesx"));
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

    /// A `*` never crosses a `/`, so a server-name star never reaches another server's tools;
    /// a `**` crosses everything, as 02 reads it.
    #[test]
    fn a_star_never_reaches_another_servers_tools() {
        assert!(!glob_matches("mcp:browser*", "mcp:browser-evil/navigate"));
        assert!(!glob_matches("mcp:brow*", "mcp:browser-evil/x"));
        assert!(glob_matches("mcp:browser*", "mcp:browser"));
        assert!(!glob_matches("mcp:browser*", "mcp:browser/navigate"));
        assert!(glob_matches("mcp:browser**", "mcp:browser/navigate"));
        assert!(
            glob_matches("mcp:browser**", "mcp:browser-evil/navigate"),
            "a `**` crosses everything: one server's tools are `mcp:browser/*`"
        );
    }

    /// 02 §tool whitelist glob semantics, wherever the `*` sits: the conformance oracle's rows.
    #[test]
    fn a_star_anywhere_is_a_glob() {
        for (entry, id, admitted) in [
            ("mcp:*/*", "mcp:files/read", true),
            ("mcp:*/read", "mcp:files/read", true),
            ("mcp:f*s/read", "mcp:files/read", true),
            ("mcp:*/*", "mcp:files/a/b", false),
            ("mcp:files/re*", "mcp:files/read", true),
            ("mcp:files/re*", "mcp:files/remove", true),
            ("nika:image_*", "nika:image_generate", true),
            ("nika:*/recall", "nika:connectome/recall", true),
            ("nika:*/recall", "nika:a/b/recall", false),
            ("mcp:*", "mcp:files/read", false),
            ("nika*", "nika:read", false),
            ("mcp:f*s/re*d", "mcp:files/read", true),
            ("mcp:f*s/re*d", "mcp:files/reset", false),
        ] {
            assert_eq!(glob_matches(entry, id), admitted, "{entry} · {id}");
        }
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

    /// An agent glob fits a grant that contains it, wherever the stars of
    /// either sit; a `**` fits only a `**`.
    #[test]
    fn an_agent_glob_is_read_with_the_whitelist_reach() {
        let grants = |tools: &[&str]| {
            let mut p = Permits::new();
            p.tools = Some(tools.iter().map(|t| (*t).to_owned()).collect());
            p
        };
        for (grant, entry) in [
            ("nika:*", "nika:**l"),
            ("mcp:*", "mcp:**d"),
            ("nika:fx", "nika:f*"),
            ("mcp:files/*.read", "mcp:files/*"),
            ("mcp:*/read", "mcp:*/*"),
            ("mcp:files/*", "mcp:*/*"),
            ("mcp:*/*", "mcp:files/**"),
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
            ("nika:f*", "nika:f*"),
            ("mcp:files/*", "mcp:files/*.read"),
            ("mcp:*/*", "mcp:files/*"),
            ("mcp:*/*", "mcp:*/read"),
            ("mcp:*/read", "mcp:*/read"),
            ("mcp:*/read", "mcp:files/read"),
            ("*:*/*", "mcp:files/*"),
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

    /// Every idiom the spec teaches reads as it always did.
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
