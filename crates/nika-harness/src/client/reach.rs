// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Everything a tool call states it reaches, and what its permission ask is judged with.
//!
//! An ACP permission ask is an update of the call it names: a field it leaves out is unchanged,
//! and claude-agent-acp 0.118.1 and codex-acp 2.16.1 ask with only what changed (measured
//! 2026-12-17). So an ask is never judged on its own words alone, nor on its call's alone. Each
//! announcement of a call (`tool_call`, `tool_call_update`) adds the facts it states to the
//! call's [`AskBasis`], which only grows: an update never removes a fact, and an ask never
//! writes into it. The ask is judged on the union of its own facts and that basis
//! ([`judged`]): every target and context path, command, URL, query, sandbox widening, network
//! target and MCP marker seen anywhere for that call. Which plane is the ask's own is its
//! kind's; the bridge's judge refuses any fact outside that plane
//! (`nika_cap::judge_harness_ask`). Any command, of any shape or count, marks the ask
//! ([`Judged::names_a_command`]).
//!
//! What cannot be read whole is refused, never a part of it judged: a call with a key ACP does
//! not define, a raw input that is not held to its one tool's measured keys (`schemas`: an
//! allowlist, at every depth), a tool with no measured table, a kind its tool never asks with, a
//! fact that is no text, a list member that is no word, a URL that names no scheme, an MCP name
//! outside a closed set of characters, a path from a home folder, a fact past its bound, two
//! tools, kinds, commands, URLs or queries for one call, a read, write or move that names no
//! file, a call the session no longer follows (judged on the ask's own facts, the reason
//! beside), and a call an earlier ask left unjudged (what it announced still marks it). A
//! relative path, and a search that names no folder, are refused with how to ask again: the
//! harness may resolve them from a folder Nika does not see.
//!
//! [`AskBasis`]: crate::client::reach::AskBasis
//! [`judged`]: crate::client::reach::judged
//! [`Judged::names_a_command`]: crate::client::reach::Judged::names_a_command

use serde_json::{Map, Value};

use crate::wire;

mod schemas;

/// The most facts of one class a call keeps; more makes it unreadable.
const MAX_FACTS: usize = 64;
/// The most bytes of one fact (a path, a URL, a query, a name); a longer one is unreadable.
const MAX_FACT_BYTES: usize = 4_096;
/// The most bytes of one command; a longer one is unreadable.
const MAX_COMMAND_BYTES: usize = 65_536;

/// The raw-input keys that name a file or folder the call acts on: its targets.
const TARGET_KEYS: [&str; 4] = ["file_path", "notebook_path", "path", "directory"];
/// The raw-input keys that name where a call runs (`workdir`: a Codex shell's folder): context,
/// held inside the grants but never a target.
const CONTEXT_KEYS: [&str; 2] = ["cwd", "workdir"];
/// The prefixes of a path from a home folder, which Nika never expands.
const HOME_PREFIXES: [&str; 3] = ["~", "$HOME", "${HOME}"];

/// The keys an announcement (`tool_call`, `tool_call_update`) or an ask's `toolCall` may hold,
/// as ACP v1 defines a tool call and its update (`@agentclientprotocol/sdk`'s v1 schema, the
/// one claude-agent-acp 0.118.1 bundles); any other key makes it unreadable.
const CALL_KEYS: [&str; 11] = [
    "sessionUpdate",
    "toolCallId",
    "title",
    "name",
    "kind",
    "status",
    "content",
    "locations",
    "rawInput",
    "rawOutput",
    "_meta",
];

/// The facts one announcement or ask states, or a call's union of them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Reach {
    /// The kinds it names.
    pub(super) kinds: Vec<String>,
    /// The tools it names (`_meta.claudeCode.toolName`, and ACP's `name`).
    pub(super) tools: Vec<String>,
    /// The files and folders it acts on: its locations, its diffs' files, its raw input's
    /// `file_path`, `notebook_path`, `path`, `directory` and `paths`.
    pub(super) targets: Vec<String>,
    /// Its raw input's patterns: text for a Grep, a path for a Glob when it is one (read when the
    /// ask is judged, by its tool).
    pub(super) patterns: Vec<String>,
    /// Its raw input's modes (a sub-agent's permission mode among them).
    pub(super) modes: Vec<String>,
    /// Where it runs, and a glob that is a path: held inside the grants, never a target.
    pub(super) context: Vec<String>,
    /// Its raw input's commands, each as compact JSON (prose a string, an argv a list).
    pub(super) commands: Vec<String>,
    /// Its raw input's URLs.
    pub(super) urls: Vec<String>,
    /// Its raw input's queries (a web search's).
    pub(super) queries: Vec<String>,
    /// The domains its raw input lets through (`allowed_domains`: a shell command's network).
    pub(super) domains: Vec<String>,
    /// The network targets its title names (`<protocol> network access to <host>`).
    pub(super) network: Vec<String>,
    /// The widenings of the harness's own sandbox its raw input asks.
    pub(super) widens: Vec<String>,
    /// The MCP servers or tools it names as the harness's own.
    pub(super) mcp: Vec<String>,
    /// Why it must be asked another way, with how (a glob with braces or an escape).
    pub(super) refusals: Vec<String>,
    /// The shape of each raw input it carried (every string `""`, number `0`, flag `false`), held
    /// to its tool's measured keys when an ask is judged.
    pub(super) shapes: Vec<Value>,
    /// Why it cannot be read whole, in words; the first reason found.
    pub(super) unreadable: Option<String>,
    /// Whether it names a command under any key one rides, of any shape, length or count, kept
    /// or not (one past its bound is not kept).
    pub(super) commanded: bool,
}

/// What a call announced, for its permission asks to be judged with: the union of every
/// announcement's facts ([`Reach`]), and whether an earlier ask about it was left unjudged.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct AskBasis {
    /// Every fact the call's announcements stated.
    pub(super) reach: Reach,
    /// An ask about the call could not be judged: its later asks are refused too.
    pub(super) conflicted: bool,
}

impl Reach {
    /// The facts `fields` (an announcement's or an ask's `toolCall`) states.
    pub(super) fn of(fields: &Value) -> Self {
        let mut reach = Self::default();
        let Some(keys) = fields.as_object() else {
            reach.unread("names a call that is no object");
            return reach;
        };
        if keys.keys().any(|key| !CALL_KEYS.contains(&key.as_str())) {
            reach.unread("names a key a tool call does not hold");
        }
        for key in ["toolCallId", "kind", "title", "status", "name"] {
            if keys
                .get(key)
                .is_some_and(|value| !value.is_null() && !value.is_string())
            {
                reach.unread(&format!("names a `{key}` that is no text"));
            }
        }
        if let Some(kind) = fields.get("kind").and_then(Value::as_str) {
            reach.note(Class::Kinds, kind);
        }
        // Both names a call may give its tool are read: two different ones are two tools.
        for named in [
            fields.pointer("/_meta/claudeCode/toolName"),
            fields.get("name"),
        ] {
            match named {
                None | Some(Value::Null) => {}
                Some(Value::String(tool)) => {
                    reach.note(Class::Tools, tool);
                    if tool.starts_with("mcp__") {
                        reach.mcp_name("tool", tool);
                    }
                }
                Some(_) => reach.unread("names a tool that is no text"),
            }
        }
        match fields.pointer("/_meta/claudeCode/mcpServer") {
            None | Some(Value::Null) => {}
            Some(Value::String(server)) => reach.mcp_name("server", server),
            Some(server) => match server.get("name").and_then(Value::as_str) {
                Some(name) => reach.mcp_name("server", name),
                None => reach.unread("names an MCP server in a shape Nika does not read"),
            },
        }
        reach.locations(fields.get("locations"));
        match fields.get("content") {
            None | Some(Value::Null | Value::Array(_)) => reach.diffs(fields.get("content")),
            Some(_) => reach.unread("names a content that is no list"),
        }
        if let Some(target) = wire::title_network(fields) {
            reach.note(Class::Network, &target);
        }
        if let Some(widens) = wire::sandbox_widening(fields) {
            reach.note(Class::Widens, &widens);
        }
        match fields.get("rawInput") {
            None | Some(Value::Null) => {}
            Some(raw @ Value::Object(fields)) => {
                reach.note_shape(raw);
                reach.raw(fields);
            }
            Some(_) => reach.unread("names a raw input that is no object"),
        }
        reach
    }

    /// Every fact of `other` added to these, each once; a class past its bound makes the union
    /// unreadable, and the first reason found is kept.
    pub(super) fn merge(&mut self, other: &Self) {
        let classes = [
            (Class::Kinds, &other.kinds),
            (Class::Tools, &other.tools),
            (Class::Targets, &other.targets),
            (Class::Patterns, &other.patterns),
            (Class::Modes, &other.modes),
            (Class::Context, &other.context),
            (Class::Commands, &other.commands),
            (Class::Urls, &other.urls),
            (Class::Queries, &other.queries),
            (Class::Domains, &other.domains),
            (Class::Network, &other.network),
            (Class::Widens, &other.widens),
            (Class::Mcp, &other.mcp),
            (Class::Refusals, &other.refusals),
        ];
        for (class, facts) in classes {
            for fact in facts {
                self.note(class, fact);
            }
        }
        for shape in &other.shapes {
            self.note_shape(shape);
        }
        if let Some(why) = &other.unreadable {
            self.unread(why);
        }
        self.commanded |= other.commanded;
    }

    /// The paths of `locations`, whole or none: each a target.
    fn locations(&mut self, locations: Option<&Value>) {
        match locations {
            None | Some(Value::Null) => {}
            Some(Value::Array(items)) => {
                for item in items {
                    match item.get("path").and_then(Value::as_str) {
                        Some(path) => self.path(Class::Targets, path),
                        None => self.unread("names a location that states no path"),
                    }
                }
            }
            Some(_) => self.unread("names locations that are no list"),
        }
    }

    /// The file every diff of `content` names (a Codex patch names a moved file's target only
    /// there), whole or none: each a target.
    fn diffs(&mut self, content: Option<&Value>) {
        let Some(blocks) = content.and_then(Value::as_array) else {
            return;
        };
        let diffs = blocks
            .iter()
            .filter(|block| block.get("type").and_then(Value::as_str) == Some("diff"));
        for block in diffs {
            match block.get("path").and_then(Value::as_str) {
                Some(path) => self.path(Class::Targets, path),
                None => self.unread("names a diff that states no path"),
            }
        }
    }

    /// The commands of a raw input. Any key a command rides (`command`, and the `cmd` and
    /// `script` other tools name) is a command: an ask carrying one is refused whatever its kind
    /// or marker says.
    fn commands(&mut self, raw: &Map<String, Value>) {
        for key in ["command", "cmd", "script"] {
            if raw.get(key).is_some_and(|value| !value.is_null()) {
                self.commanded = true;
            }
            match raw.get(key) {
                None | Some(Value::Null) => {}
                Some(Value::String(prose)) => {
                    self.note(Class::Commands, &Value::from(prose.as_str()).to_string());
                }
                Some(Value::Array(words))
                    if !words.is_empty() && words.iter().all(Value::is_string) =>
                {
                    self.note(Class::Commands, &Value::Array(words.clone()).to_string());
                }
                // A command of another shape: unreadable, and noted as no command can be read
                // out of it, so the ask still names one.
                Some(_) => {
                    self.unread("names a command that is neither prose nor a list of words");
                    self.note(Class::Commands, "{}");
                }
            }
        }
    }

    /// The facts of a raw input: its command, URL, query and domains, its targets and context.
    /// Which keys it may hold at all is its tool's ([`schemas::check`], when the ask is judged).
    fn raw(&mut self, raw: &Map<String, Value>) {
        self.commands(raw);
        for (key, class) in [("url", Class::Urls), ("query", Class::Queries)] {
            match raw.get(key) {
                None | Some(Value::Null) => {}
                // A URL names its scheme: any other text in its place is never read as one.
                Some(Value::String(url)) if key == "url" && !url.contains("://") => {
                    self.unread("names a URL that names no scheme");
                }
                Some(Value::String(text)) => self.note(class, text),
                Some(_) => self.unread(&format!("names a `{key}` that is no text")),
            }
        }
        for (keys, class) in [
            (&TARGET_KEYS[..], Class::Targets),
            (&CONTEXT_KEYS[..], Class::Context),
        ] {
            for key in keys {
                match raw.get(*key) {
                    None | Some(Value::Null) => {}
                    Some(Value::String(path)) => self.path(class, path),
                    Some(_) => self.unread(&format!("names a `{key}` that is no text")),
                }
            }
        }
        for (key, class) in [
            ("paths", Class::Targets),
            ("allowed_domains", Class::Domains),
        ] {
            match raw.get(key) {
                None | Some(Value::Null) => {}
                Some(Value::Array(items)) if items.iter().all(Value::is_string) => {
                    for item in items.iter().filter_map(Value::as_str) {
                        if class == Class::Targets {
                            self.path(class, item);
                        } else {
                            self.note(class, item);
                        }
                    }
                }
                Some(_) => self.unread(&format!("names `{key}` that are no list of text")),
            }
        }
        // A pattern is kept as text: whether it is a path is its tool's to say (a Glob's is, a
        // Grep's never). A glob that is a path is context; a glob of names filters only.
        for key in ["pattern", "mode"] {
            match raw.get(key) {
                None | Some(Value::Null) => {}
                Some(Value::String(text)) => {
                    let class = if key == "pattern" {
                        Class::Patterns
                    } else {
                        Class::Modes
                    };
                    self.note(class, text);
                }
                Some(_) => self.unread(&format!("names a `{key}` that is no text")),
            }
        }
        match raw.get("glob") {
            None | Some(Value::Null) => {}
            Some(Value::String(glob)) if !clean(glob) => {
                self.unread("names a glob with blanks around it or a control character");
            }
            Some(Value::String(glob)) => match unglobbable(glob) {
                Some(why) => self.note(Class::Refusals, &format!("names a glob {why}")),
                None if pathlike(glob) => self.path(Class::Context, &glob_root(glob)),
                None => {}
            },
            Some(_) => self.unread("names a `glob` that is no text"),
        }
        // An MCP elicitation counts by its presence, whatever the tool or the title says (a grant
        // asked of the harness's own sandbox is read so by `wire::sandbox_widening`).
        match raw.get("serverName") {
            None | Some(Value::Null) => {}
            Some(Value::String(_)) => match wire::mcp_server(raw) {
                Ok(named) => self.note(Class::Mcp, &named),
                Err(why) => self.unread(why),
            },
            Some(_) => self.unread("names a `serverName` that is no text"),
        }
        if raw.get("schema").is_some_and(|value| !value.is_null()) {
            self.note(Class::Mcp, wire::MCP_ELICITATION);
        }
    }

    /// Note one of the harness's own MCP servers or tools (`what`), by a name a question shows
    /// whole ([`wire::mcp_name`]); any other name makes the reach unreadable.
    fn mcp_name(&mut self, what: &str, name: &str) {
        match wire::mcp_name(name) {
            Some(name) => self.note(Class::Mcp, &format!("{what} `{name}`")),
            None => self.unread(&format!(
                "names an MCP {what} by a name Nika does not show whole"
            )),
        }
    }

    /// Note one path of `class`: a path from a home folder is never anchored as if relative, so
    /// it makes the reach unreadable.
    fn path(&mut self, class: Class, path: &str) {
        // A reason names what is wrong with a path, never the path's own words.
        if !clean(path) {
            self.unread("names a path with blanks around it or a control character");
            return;
        }
        if let Some(home) = HOME_PREFIXES.iter().find(|home| path.starts_with(*home)) {
            self.unread(&format!("names a path from a home folder (`{home}`…)"));
            return;
        }
        self.note(class, path);
    }

    /// Note the shape of one raw input, once.
    fn note_shape(&mut self, raw: &Value) {
        let shape = shape(raw);
        if self.shapes.contains(&shape) {
            return;
        }
        if self.shapes.len() < MAX_FACTS {
            self.shapes.push(shape);
            return;
        }
        self.unread("names more raw inputs than Nika keeps");
    }

    /// Note one fact of `class`, once; past its bound the reach is unreadable.
    fn note(&mut self, class: Class, fact: &str) {
        let max = if class == Class::Commands {
            MAX_COMMAND_BYTES
        } else {
            MAX_FACT_BYTES
        };
        if fact.len() > max {
            self.unread("names a fact longer than Nika keeps");
            return;
        }
        let list = self.list(class);
        if list.iter().any(|known| known == fact) {
            return;
        }
        if list.len() < MAX_FACTS {
            list.push(fact.to_owned());
            return;
        }
        self.unread("names more facts of one kind than Nika keeps");
    }

    /// Note why the reach cannot be read whole, unless a reason is already kept.
    fn unread(&mut self, why: &str) {
        if self.unreadable.is_none() {
            self.unreadable = Some(why.to_owned());
        }
    }

    fn list(&mut self, class: Class) -> &mut Vec<String> {
        match class {
            Class::Kinds => &mut self.kinds,
            Class::Tools => &mut self.tools,
            Class::Targets => &mut self.targets,
            Class::Patterns => &mut self.patterns,
            Class::Modes => &mut self.modes,
            Class::Context => &mut self.context,
            Class::Commands => &mut self.commands,
            Class::Urls => &mut self.urls,
            Class::Queries => &mut self.queries,
            Class::Domains => &mut self.domains,
            Class::Network => &mut self.network,
            Class::Widens => &mut self.widens,
            Class::Mcp => &mut self.mcp,
            Class::Refusals => &mut self.refusals,
        }
    }
}

/// Whether `text` reads as the path it spells: no blanks around it, no control or format
/// character (a NUL among them).
fn clean(text: &str) -> bool {
    // A line or paragraph separator (U+2028, U+2029) breaks a line as a newline does.
    text == text.trim()
        && !(text.chars()).any(|c| {
            c.is_control()
                || nika_types::text::is_format_char(c)
                || matches!(c, '\u{2028}' | '\u{2029}')
        })
}

/// Why a clean glob or Glob pattern names paths its text does not show, with how to ask again:
/// braces and escapes that expand (`{/etc,out}/*` reaches `/etc`), or a `..` after a wildcard,
/// which climbs from folders the text does not name (`*/../../x`). `None`: its text is the path
/// it names, a leading run of `..` included.
fn unglobbable(glob: &str) -> Option<String> {
    let again = "give each pattern separately, without braces, and any `..` before the first \
                 wildcard";
    if glob.contains(['{', '}', '\\']) {
        return Some(format!(
            "with braces or an escape, which Nika does not expand: {again}"
        ));
    }
    let mut segments = glob.split('/');
    let wild = |segment: &str| segment.contains(['*', '?', '[']);
    (segments.by_ref().any(wild) && segments.any(|segment| segment == ".."))
        .then(|| format!("climbing with `..` after a wildcard, which no path anchors: {again}"))
}

/// The folder a search's own glob (a Glob pattern, a Grep `glob` that is a path) reads from:
/// cut before its first segment holding a wildcard (`*`, `?`, `[`, as the search tools read
/// them), `.` when that is its first segment, `/` when it is the first of an absolute path. What
/// remains is a literal path, judged as the name it spells.
fn glob_root(glob: &str) -> String {
    let mut kept: Vec<&str> = Vec::new();
    for segment in glob.split('/') {
        if segment.contains(['*', '?', '[']) {
            break;
        }
        kept.push(segment);
    }
    match kept.join("/") {
        prefix if !prefix.is_empty() => prefix,
        _ if glob.starts_with('/') => "/".to_owned(),
        _ => ".".to_owned(),
    }
}
/// Whether a pattern or glob is a path: absolute, from a home folder, or climbing with `..`.
fn pathlike(text: &str) -> bool {
    text.starts_with('/')
        || text.contains("..")
        || HOME_PREFIXES.iter().any(|home| text.starts_with(home))
}

/// `value` with every string `""`, number `0` and flag `false`: what its keys and shapes are,
/// none of what it says.
fn shape(value: &Value) -> Value {
    match value {
        Value::String(_) => Value::from(""),
        Value::Number(_) => Value::from(0),
        Value::Bool(_) => Value::Bool(false),
        Value::Array(items) => Value::Array(items.iter().map(shape).collect()),
        Value::Object(fields) => Value::Object(
            (fields.iter())
                .map(|(key, value)| (key.clone(), shape(value)))
                .collect(),
        ),
        Value::Null => Value::Null,
    }
}

/// One class of facts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Kinds,
    Tools,
    Targets,
    Patterns,
    Modes,
    Context,
    Commands,
    Urls,
    Queries,
    Domains,
    Network,
    Widens,
    Mcp,
    Refusals,
}

/// What a permission ask is judged with: the union of its own facts and its call's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Judged {
    /// The kind it is judged as: its own, else, on a release measured asking without one, the
    /// one effect kind its call was announced with.
    pub(super) kind: Option<String>,
    /// Every target and context path the call and the ask named (a search that names no
    /// target is placed at the session root, `.`, and refused as relative).
    pub(super) locations: Vec<String>,
    /// The one command, as an argv.
    pub(super) command: Vec<String>,
    /// The one command, as prose.
    pub(super) command_prose: Option<String>,
    /// The one URL.
    pub(super) url: Option<String>,
    /// The one query of a Claude Code web search.
    pub(super) search: Option<String>,
    /// The sandbox widenings asked, joined.
    pub(super) widens: Option<String>,
    /// The network targets the titles name and a shell command's allowed domains, joined.
    pub(super) network: Option<String>,
    /// The harness's own MCP servers and tools named, joined.
    pub(super) mcp: Option<String>,
    /// Why no grant can judge the ask, in words.
    pub(super) unverifiable: Option<String>,
    /// Why the ask must be asked another way, with how: the harness is told no.
    pub(super) refusal: Option<String>,
    /// Whether the ask or its call names a command, of any shape or count: such an ask is
    /// refused, whether or not one command could be read out of it.
    pub(super) names_a_command: bool,
    /// A move's source and destination: its two targets, when it names exactly two (never a
    /// context path). `None`: no move, or one whose ends are not named so.
    pub(super) move_ends: Option<(String, String)>,
    /// The one tool it names, else none.
    pub(super) tool: Option<String>,
}

impl Judged {
    /// The one command, as the person reads it: the prose, or the argv's words.
    /// The question's head: the ask's tool and kind, each named ([`schemas::named`]).
    pub(super) fn head(&self) -> String {
        let tool =
            (self.tool.as_deref()).map_or_else(|| "no tool named".to_owned(), schemas::named);
        let kind = match self.kind.as_deref() {
            Some(kind) if KNOWN_KINDS.contains(&kind) => kind,
            Some(_) => "a kind Nika does not know",
            None => "no kind",
        };
        format!("{tool} · {kind}")
    }

    pub(super) fn command_text(&self) -> Option<String> {
        self.command_prose
            .clone()
            .or_else(|| (!self.command.is_empty()).then(|| self.command.join(" ")))
    }
}

/// Why an ask that names a relative path (or a search that names no folder) is refused, with
/// how to ask it again.
const RELATIVE: &str = "names a path that is not absolute, which the harness may resolve from a \
                        folder Nika does not see: give an absolute path inside the project (a \
                        search names its folder in `path`)";

/// The eight kinds the judge knows: a question names any other by a fixed phrase.
const KNOWN_KINDS: [&str; 8] = [
    "read", "edit", "delete", "move", "search", "execute", "think", "fetch",
];

/// The kinds no ask inherits from its call: a call that asks to act is no thought, and a thought
/// needs no grant; `other` maps to no grant.
const NOT_INHERITED: [&str; 2] = ["think", "other"];

/// The most tool or kind names a reason shows.
const MAX_NAMES_SHOWN: usize = 4;

/// The sub-agent permission modes measured safe: they ask as the session does.
const SAFE_MODES: [&str; 2] = ["default", "plan"];

/// Every sub-agent permission mode Claude Code 2.1.347 measures: a mode a reason names comes
/// from here, any other by a fixed phrase.
const KNOWN_MODES: [&str; 6] = [
    "default",
    "plan",
    "acceptEdits",
    "bypassPermissions",
    "dontAsk",
    "auto",
];

/// The kinds that act on files, which must name the file they act on.
const FILE_KINDS: [&str; 4] = ["read", "edit", "delete", "move"];

/// The adapter a session runs, as far as reading an ask goes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Seat {
    /// claude-agent-acp: it runs Claude Code's `WebSearch`, whose ask names a query and no URL.
    Claude,
    /// codex-acp: its calls name no tool ([`schemas::check`]).
    Codex,
    /// Any other adapter.
    #[default]
    Other,
}

/// What the session's adapter and the ask's id say about how an ask is read.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Gates {
    /// The adapter's release was measured asking with no kind: a kind-less ask takes its call's
    /// one effect kind.
    pub(super) inherit: bool,
    /// The adapter the session runs.
    pub(super) seat: Seat,
    /// The ask names its call by an id past the bound calls are kept under.
    pub(super) over_long: bool,
}

/// What the ask whose own facts are `own` is judged with, its call's basis being `basis`
/// (`None`: a call the session no longer follows), read as `gates` say.
pub(super) fn judged(own: &Reach, basis: Option<&AskBasis>, gates: Gates) -> Judged {
    // An ask about a call the session no longer follows is judged on its own facts, and cannot
    // be judged whole: the reason says why, and a command it names still marks it.
    let ended = basis.is_none();
    let basis = basis.cloned().unwrap_or_default();
    let mut union = basis.reach.clone();
    union.merge(own);
    let kind = own.kinds.first().cloned().or_else(|| {
        let [announced] = basis.reach.kinds.as_slice() else {
            return None;
        };
        (gates.inherit && !NOT_INHERITED.contains(&announced.as_str())).then(|| announced.clone())
    });
    let tool = union.tools.first().map(String::as_str);
    let unverifiable = if ended {
        Some("is about a call the session no longer follows (it ended or was let go)".to_owned())
    } else {
        unverifiable(&union, basis.conflicted, gates, kind.as_deref())
    };
    let (command, command_prose) = one_command(&union);
    let url = match union.urls.as_slice() {
        [one] => Some(one.clone()),
        _ => None,
    };
    let searching = gates.seat == Seat::Claude
        && kind.as_deref() == Some("fetch")
        && url.is_none()
        && tool == Some(wire::CLAUDE_WEB_SEARCH);
    let search = match union.queries.as_slice() {
        [query] if searching => Some(nika_kernel::ai::text::one_line(query)),
        _ => None,
    };
    // A shell command's allowed domains open the network for it.
    let mut network = union.network.clone();
    if tool == Some("Bash") {
        network.extend(union.domains.iter().cloned());
    }
    let move_ends = match (kind.as_deref(), union.targets.as_slice()) {
        (Some("move"), [source, destination]) => Some((source.clone(), destination.clone())),
        _ => None,
    };
    let joined = |facts: &[String]| (!facts.is_empty()).then(|| facts.join(" · "));
    let locations = locations(&union, kind.as_deref(), tool);
    // The harness may resolve a relative path from a folder Nika does not see (a `cd` it ran
    // unasked): only an absolute path is judged.
    let relative = locations.iter().any(|path| !path.starts_with('/'));
    let refusal = refusal(&union, tool).or_else(|| relative.then(|| RELATIVE.to_owned()));
    Judged {
        locations,
        kind,
        command,
        command_prose,
        names_a_command: union.commanded,
        move_ends,
        url,
        search,
        widens: joined(&widenings(&union, tool)),
        network: joined(&network),
        mcp: joined(&union.mcp),
        refusal,
        tool: tool.map(str::to_owned),
        unverifiable,
    }
}

/// The union's one command, as an argv or as prose. Two commands, or one of another shape, give
/// none here: the ask still names a command ([`Judged::names_a_command`]).
fn one_command(union: &Reach) -> (Vec<String>, Option<String>) {
    match union.commands.as_slice() {
        [one] => match serde_json::from_str::<Value>(one) {
            Ok(Value::String(prose)) => (Vec::new(), Some(prose)),
            Ok(Value::Array(words)) => (
                words
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect(),
                None,
            ),
            _ => (Vec::new(), None),
        },
        _ => (Vec::new(), None),
    }
}

/// Where the ask reaches: its targets; for a search that names none, the session root; a
/// Glob's pattern that is a path, cut to the folder it reads from and resolved under the call's
/// own path (a literal path, its brackets part of its name), as the tool resolves it; and where
/// it runs. A Grep's pattern is text.
fn locations(union: &Reach, kind: Option<&str>, tool: Option<&str>) -> Vec<String> {
    let mut locations = union.targets.clone();
    if kind == Some("search") && union.targets.is_empty() {
        locations.push(".".to_owned());
    }
    let globs = (union.patterns.iter()).filter(|pattern| tool == Some("Glob") && pathlike(pattern));
    let globs = globs.map(|pattern| {
        let root = glob_root(pattern);
        match union.targets.as_slice() {
            [base] if !root.starts_with('/') => format!("{}/{root}", base.trim_end_matches('/')),
            _ => root,
        }
    });
    for path in globs.chain(union.context.iter().cloned()) {
        if !locations.contains(&path) {
            locations.push(path);
        }
    }
    locations
}

/// The sandbox widenings the ask and its call state; a sub-agent call always widens (no grant
/// spawns one), a mode other than the measured safe ones named from a closed set.
fn widenings(union: &Reach, tool: Option<&str>) -> Vec<String> {
    let mut widens = union.widens.clone();
    if matches!(tool, Some("Agent" | "Task")) {
        widens.push("spawns a sub-agent".to_owned());
        let unsafe_modes = (union.modes.iter()).filter(|mode| !SAFE_MODES.contains(&mode.as_str()));
        widens.extend(unsafe_modes.map(|mode| {
            if KNOWN_MODES.contains(&mode.as_str()) {
                format!("a sub-agent in `{mode}` mode")
            } else {
                "a sub-agent in a mode Nika does not know".to_owned()
            }
        }));
    }
    widens
}

/// Why no grant can judge an ask whose union is `union`, `kind` being the kind it is judged as:
/// an over-long id, a call an earlier ask left unjudged, what cannot be read whole, two tools,
/// kinds, commands, URLs or queries, a raw input not held to its tool's measured keys, a read,
/// write or move that names no file. `None`: the grants can judge it.
/// Why the ask must be asked another way before it can be judged, with how: a glob or a Glob's
/// pattern that braces, escapes or climbs after a wildcard ([`unglobbable`]).
fn refusal(union: &Reach, tool: Option<&str>) -> Option<String> {
    let patterns = (union.patterns.iter()).filter(|_| tool == Some("Glob"));
    let glob = patterns
        .filter(|pattern| clean(pattern))
        .find_map(|p| unglobbable(p));
    (glob.map(|why| format!("names a pattern {why}"))).or_else(|| union.refusals.first().cloned())
}

fn unverifiable(
    union: &Reach,
    conflicted: bool,
    gates: Gates,
    kind: Option<&str>,
) -> Option<String> {
    if gates.over_long {
        return Some("names its call by an id past the bound Nika keeps".to_owned());
    }
    if conflicted {
        return Some("is about a call an earlier ask left unjudged".to_owned());
    }
    if let Some(why) = &union.unreadable {
        return Some(why.clone());
    }
    // Tool names and kinds carry nothing of the work, and are shown; commands, URLs and
    // queries may carry a token, and are counted only.
    for (facts, what) in [(&union.tools, "tool"), (&union.kinds, "kind")] {
        if facts.len() > 1 {
            let mut names: Vec<String> = (facts.iter().take(MAX_NAMES_SHOWN))
                .map(|name| schemas::named(name))
                .collect();
            if facts.len() > MAX_NAMES_SHOWN {
                names.push(format!("{} more", facts.len() - MAX_NAMES_SHOWN));
            }
            return Some(format!(
                "names more than one {what} ({})",
                names.join(" · ")
            ));
        }
    }
    let counted = [
        (&union.commands, "command", "commands"),
        (&union.urls, "URL", "URLs"),
        (&union.queries, "query", "queries"),
    ];
    if let Some((facts, one, many)) = counted.iter().find(|(facts, ..)| facts.len() > 1) {
        return Some(format!(
            "names more than one {one} ({} {many})",
            facts.len()
        ));
    }
    let tool = union.tools.first().map(String::as_str);
    let codex = gates.seat == Seat::Codex;
    // A tool is held to its table whether or not the ask carries a raw input, and asks with the
    // one kind its table names.
    if let Some(why) = tool.and_then(|tool| schemas::measured(tool, codex).err()) {
        return Some(why);
    }
    let bound = tool.and_then(schemas::kind_of);
    if bound.is_some() && kind.is_some() && bound != kind {
        return Some("names a kind its tool never asks with".to_owned());
    }
    let checked = |shape| schemas::check(tool, codex, shape).err();
    if let Some(why) = union.shapes.iter().find_map(checked) {
        return Some(why);
    }
    if tool == Some("Glob") {
        if union.patterns.iter().any(|pattern| !clean(pattern)) {
            return Some("names a pattern with blanks around it or a control character".to_owned());
        }
        let climbing = (union.patterns.iter()).any(|p| pathlike(p) && !p.starts_with('/'));
        if climbing && union.targets.len() > 1 {
            return Some("names a relative pattern beside more than one path".to_owned());
        }
    }
    let mut homes = (union.patterns.iter()).filter(|_| tool == Some("Glob"));
    if let Some(home) =
        homes.find_map(|pattern| HOME_PREFIXES.iter().find(|home| pattern.starts_with(*home)))
    {
        return Some(format!("names a path from a home folder (`{home}`…)"));
    }
    let names_no_file = kind.is_some_and(|kind| FILE_KINDS.contains(&kind));
    (names_no_file && union.targets.is_empty())
        .then(|| "names no file it reads or writes".to_owned())
}

#[cfg(test)]
mod tests;
