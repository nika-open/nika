// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What Nika can hold a harness seat's `agent:` session to (NIK-266) — the ONE table the
//! client (which selects and reads back the mode) and `nika check` (which tells the author
//! what the boundary covers) both read, so the two can never drift.
//!
//! A harness runs its OWN tools. Nika's authority over it is two levers: the session mode it
//! selects before the prompt, and its answer to every permission the harness asks. A mode is
//! a row here only when it was MEASURED on a named adapter release (its source and its
//! `session/new` answer) to send its approvals to the client; a mode that approves on its own
//! (an auto-reviewer, accept-edits, full access, bypass, yolo) is never a row. What the
//! measured mode still leaves to the harness itself, without asking, is stated in the row —
//! Nika cannot see or judge it.
//!
//! A row is found by the adapter's reported name, and holds the releases it was measured on
//! ([`HarnessBoundary::releases`]). A session whose adapter reports another release keeps the
//! row's rule (the mode is selected and read back, a command ask on Codex still leaves its
//! sandbox), and every text that states what the harness does without asking says that it
//! was measured on another release ([`HarnessBoundary::for_release`]).

use alloc::borrow::ToOwned;
use alloc::format;
use alloc::string::String;
use core::fmt::Write as _;

use super::release::{AdapterRelease, major_of, reported_release, shown_release};

/// One measured confinement of a harness adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct HarnessBoundary {
    /// The seat token this adapter serves ([`super::HarnessRuntime::id`]).
    pub seat: &'static str,
    /// The `agentInfo.name` values the measurement holds for — the adapter's own report on
    /// `initialize`, never the command that spawned it.
    pub agents: &'static [&'static str],
    /// The adapter release the measurement was made on, as a person reads it.
    pub measured_on: &'static str,
    /// The adapter releases the measurement was made on, compared with the release the
    /// adapter reports on `initialize` (`agentInfo.version`).
    pub releases: &'static [AdapterRelease],
    /// The mode selected when the workflow grants no `fs.write`.
    pub read_only_mode: &'static str,
    /// The mode selected when the workflow grants `fs.write`.
    pub workspace_write_mode: &'static str,
    /// What the harness reads without asking, under the selected mode.
    pub reads_unasked: &'static str,
    /// Where it writes without asking, under the selected mode (`None`: every write asks).
    pub writes_unasked: Option<&'static str>,
    /// What it runs without asking, under the selected mode (`None`: every command asks).
    pub runs_unasked: Option<&'static str>,
    /// What it fetches without asking, under the selected mode (`None`: every fetch asks).
    pub fetches_unasked: Option<&'static str>,
    /// What it loads or applies on its own at every session, and what the client keeps it
    /// from loading (`None`: nothing measured).
    pub loads_unasked: Option<&'static str>,
    /// Whether the selected mode runs ordinary commands in the harness's own sandbox without
    /// asking, so a command it asks about asks to LEAVE that sandbox (NIK-274): the client
    /// sends such an ask as an escalation, which no grant answers, `exec: true` included.
    pub asked_command_leaves_sandbox: bool,
    /// Whether the client recognises this adapter's image tool, so an image the harness
    /// generates reaches the task with its bytes through `images:` (spec 02 §Harness images).
    /// Only a recognised tool's bytes are received; on another adapter `images: { save: }`
    /// can only end in `NIKA-AGENT-007`.
    pub delivers_images: bool,
    /// Whether the adapter selects a session's model only through its model configuration
    /// option. A model a task names that the option does not offer then refuses before the
    /// prompt: the client never falls back to the legacy `session/set_model` (each row says
    /// why), on any release of the adapter.
    pub models_through_option: bool,
}

/// A measured row as it holds for one session: the row found by the name the adapter
/// reported on `initialize`, and whether it was measured on the release it reported
/// ([`HarnessBoundary::for_release`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SessionBoundary {
    /// The row was measured on the reported release: its text stands as written.
    Measured(HarnessBoundary),
    /// The row was not measured on the reported release (another release, one the client
    /// cannot read, or none reported). Its rule holds unchanged, and its text is published
    /// with [`HarnessBoundary::carried_note`].
    Carried {
        /// The row of the adapter's name.
        row: HarnessBoundary,
        /// The release the adapter reported, as its own text, unfiltered. A blank text is
        /// recorded as `None`, like no release. Print it through
        /// [`HarnessBoundary::carried_note`] or [`SessionBoundary::note`], which repeat it in
        /// printable ASCII with no backtick, cut at 40 characters, the cut marked by `…`.
        reported: Option<String>,
    },
}

impl SessionBoundary {
    /// The row, measured or carried: its modes and its stricter readings hold either way.
    #[must_use]
    pub const fn row(&self) -> HarnessBoundary {
        match self {
            Self::Measured(row) | Self::Carried { row, .. } => *row,
        }
    }

    /// Whether the row was measured on the release the session's adapter reported.
    #[must_use]
    pub const fn is_measured(&self) -> bool {
        matches!(self, Self::Measured(_))
    }

    /// The sentence a carried session adds to what it states ([`HarnessBoundary::carried_note`]):
    /// the release measured and the one the adapter reports. `None` on a measured session.
    #[must_use]
    pub fn note(&self) -> Option<String> {
        match self {
            Self::Measured(_) => None,
            Self::Carried { row, reported } => Some(row.carried_note(reported.as_deref())),
        }
    }

    /// What the harness still does without asking, as the run's witness states it: the
    /// row's text ([`HarnessBoundary::unasked`]), followed on a carried session by the
    /// sentence that names both releases ([`Self::note`]).
    #[must_use]
    pub fn unasked(&self, writes_granted: bool) -> String {
        let text = self.row().unasked(writes_granted);
        match self.note() {
            Some(note) => format!("{text} {note}"),
            None => text,
        }
    }
}

impl HarnessBoundary {
    /// codex-acp 1.13.1 (it bundles codex 0.156.1). Its three modes, read from its source and
    /// its `session/new` answer: `read-only` ("Ask for approval": approval policy `on-request`,
    /// reviewed by the user — the client — over a `workspaceWrite` sandbox: the session root,
    /// `/tmp` and `$TMPDIR` writable, network off, reads unrestricted); `agent` (the adapter's
    /// DEFAULT, "Approve for me": the same sandbox, approvals reviewed by Codex's own
    /// auto-reviewer, so most never reach the client); `agent-full-access` (no sandbox, no
    /// approval at all). No mode is a read-only sandbox, so both confinements select
    /// `read-only`, the only mode whose every approval reaches Nika. In it, ordinary commands
    /// run sandboxed without asking, so a command ask is an escalation (`require_escalated`,
    /// the command as a shell STRING, the reason in `_meta.permission.description`): approved,
    /// it runs with no sandbox at all. A network approval is a command ask titled `<protocol>
    /// network access to <host>` (request `_meta.permission.title` `Allow network access?`),
    /// with `rawInput.url` only for http and https; `rawInput.additionalPermissions` asks to
    /// widen the sandbox. Measured with real Codex on 2026-10-26: without asking it also calls
    /// its MCP tools marked `readOnlyHint` (remote ones included), runs its tools through a
    /// JavaScript code mode, opens pages with its hosted web tool, writes its own `~/.codex`
    /// (images, session logs, state), starts every configured MCP server and applies the
    /// user's global `~/.codex/AGENTS.md` and Codex plugins.
    pub const CODEX_ACP: Self = Self {
        seat: "codex",
        agents: &["@agentclientprotocol/codex-acp", "codex-acp"],
        measured_on: "codex-acp 1.13.1",
        releases: &[AdapterRelease::new(1, 13, 1)],
        read_only_mode: "read-only",
        workspace_write_mode: "read-only",
        reads_unasked: "any file",
        writes_unasked: Some("the project, /tmp, $TMPDIR and its own ~/.codex"),
        runs_unasked: Some(
            "any program in its own sandbox, its tools through a JavaScript code mode and its \
             MCP tools marked readOnlyHint (remote ones included)",
        ),
        fetches_unasked: Some("pages with its hosted web tool, whose content reaches the model"),
        loads_unasked: Some(
            "starts every configured MCP server and applies your global ~/.codex/AGENTS.md \
             and Codex plugins",
        ),
        asked_command_leaves_sandbox: true,
        delivers_images: true,
        // Its legacy `session/set_model` sets the effort together with the model (each id it
        // lists is `model[effort]`) and answers nothing the client can read back.
        models_through_option: true,
    };

    /// codex-acp 2.16.1 (it bundles codex 0.178.0). A rewrite over Codex's app server, whose
    /// modes are read from its source (`AgentMode.ts`) and its `session/new` answer: `read-only`
    /// ("Read-only": approval policy `on-request`, reviewed by the user, which is the client,
    /// over a read-only sandbox with no network); `workspace-write` (the same approvals over a
    /// `workspaceWrite` sandbox: the session root, `/tmp` and `$TMPDIR`); `agent` (Codex's own
    /// auto-reviewer over that sandbox); `agent-full-access` (no sandbox, no approval); and any
    /// permission profile the user configured, as `permission-profile:<id>`. A session starts
    /// in the mode the user's configuration names (`agent-full-access` under
    /// `sandbox_mode = "danger-full-access"`), else `agent`. Both confinements select
    /// `read-only`, so every write asks: an edit asks with its paths, which Nika judges against
    /// `permits.fs`, and a command asks to leave the sandbox, which is refused. Measured with
    /// real Codex on 2026-12-17, the client answering every ask with a refusal: in `read-only`,
    /// `ls` and a read of a file outside the project ran without asking; a write to the project,
    /// to `/tmp` (by a command or by `apply_patch`) asked, and a refused ask cancelled the turn;
    /// a write to `$TMPDIR` failed in the sandbox; `curl` failed in the sandbox, then asked to
    /// run outside it; its hosted web tool opened a page without asking; an image it generated
    /// was saved under `~/.codex/generated_images`. Its model is shown a JavaScript code mode
    /// (`exec`, `wait`) by the model's own catalog entry. Not measured on this release and
    /// carried from 1.13.1 as the stricter reading: its MCP tools marked `readOnlyHint` run
    /// without asking, and every configured MCP server starts with the session.
    pub const CODEX_ACP_2: Self = Self {
        seat: "codex",
        agents: &["@agentclientprotocol/codex-acp"],
        measured_on: "codex-acp 2.16.1",
        releases: &[AdapterRelease::new(2, 16, 1)],
        read_only_mode: "read-only",
        workspace_write_mode: "read-only",
        reads_unasked: "any file",
        writes_unasked: Some("its own ~/.codex"),
        runs_unasked: Some(
            "any program in its own read-only sandbox, its tools through a JavaScript code mode \
             and its MCP tools marked readOnlyHint (remote ones included)",
        ),
        fetches_unasked: Some("pages with its hosted web tool, whose content reaches the model"),
        loads_unasked: Some(
            "starts every configured MCP server and applies your global ~/.codex/AGENTS.md \
             and Codex plugins",
        ),
        asked_command_leaves_sandbox: true,
        delivers_images: true,
        // Its legacy model list still names `model[effort]` ids; the option is the way in.
        models_through_option: true,
    };

    /// claude-agent-acp 0.118.1 (it bundles Claude Code 2.1.347). The modes of 0.81.1
    /// (`default`, `acceptEdits`, `plan`, `auto`; `bypassPermissions` only when the client leaves
    /// it reachable), and the same session options: `settingSources: []` and strict MCP reach
    /// Claude Code as `--setting-sources=` and `--strict-mcp-config`, read on its command line.
    /// Measured with real Claude Code on 2026-12-17 under `default`, the client refusing every
    /// ask: `ls -la` and a read of a file in the session root ran without asking; a read of
    /// `/etc/hosts`, a write in the root, `touch`, `curl`, a web search and a fetch asked, a
    /// fetch of `docs.anthropic.com` included. Its asks carry only what changed of the call
    /// (ACP: a `toolCall` is an update of the call it names): no `kind` and no paths, which the
    /// call's own announcements carry. Its model option names the newest model of a family by
    /// its alias only (`fable`, shown `Fable 5.2`), and its `_providers/models` names the model
    /// behind each one. Not measured on this release, so carried from 0.81.1 as the stricter
    /// reading: documentation hosts Claude Code pre-approves may be fetched without asking.
    pub const CLAUDE_AGENT_ACP_118: Self = Self {
        seat: "claude-code",
        agents: &["@agentclientprotocol/claude-agent-acp"],
        measured_on: "claude-agent-acp 0.118.1",
        releases: &[AdapterRelease::new(0, 118, 1)],
        read_only_mode: "default",
        workspace_write_mode: "default",
        reads_unasked: "files in the project",
        writes_unasked: None,
        runs_unasked: Some("shell commands Claude Code classifies as read-only"),
        fetches_unasked: Some("documentation hosts Claude Code pre-approves"),
        loads_unasked: Some(
            "applies a managed Claude Code policy when the machine has one, and runs a task \
             that names no model on the one your Claude settings name (your own permission \
             rules, allow, ask or deny, hooks, MCP servers, plugins, skills and memory files are \
             not loaded into the session)",
        ),
        asked_command_leaves_sandbox: false,
        delivers_images: false,
        // It has no `session/set_model` handler.
        models_through_option: true,
    };

    /// claude-agent-acp 0.119.0 (it bundles Claude Code 2.1.353). Measured beside 0.118.1 with
    /// real Claude Code on 2026-12-22, the same requests sent to both: the same modes, the same
    /// models and efforts listed, the same command line for each session, the same asks and the
    /// same calls run without asking, so its boundary is that row's. One thing differs, and it
    /// is why the seat recommends 0.118.1: this release sends a thought whole, when it ends, and
    /// nothing while it lasts, where 0.118.1 sends it as it is written. A call's silence
    /// allowance (300 s, or an `infer:`'s own `timeout:`) restarts on what the adapter sends, so
    /// one thought longer than it ends the call on this release and not on 0.118.1.
    pub const CLAUDE_AGENT_ACP_119: Self = Self {
        measured_on: "claude-agent-acp 0.119.0",
        releases: &[AdapterRelease::new(0, 119, 0)],
        ..Self::CLAUDE_AGENT_ACP_118
    };

    /// claude-agent-acp 0.81.1 (Claude Code 2.1.280). Its modes: `default` ("Manual": every
    /// edit and every non-read-only command asks), `acceptEdits`, `plan`, `auto` (a classifier
    /// decides, approvals rarely reach the client) and `bypassPermissions`. A session starts in
    /// the user's `permissions.defaultMode` (`auto` on a machine that set it), so `default` is
    /// selected and read back for both confinements — `plan` still lets an allowed write run.
    /// Reads in the session root, commands it classifies read-only and pre-approved
    /// documentation hosts proceed without asking; a command ask carries a shell STRING. The
    /// client opens the session with the user's, the project's and the local settings files
    /// turned off (`settingSources: []`), strict MCP naming no server, no plugin, skill or
    /// custom agent, auto memory and claude.ai connectors off: their permission rules (allow,
    /// ask and deny alike), sandbox settings, hooks, memory files and MCP servers are not
    /// loaded. Two inputs no option reaches are read regardless, a managed policy and the
    /// global `~/.claude.json`; the adapter also reads the settings files itself for the mode
    /// it starts in (replaced by `default`), the model of a task that names none, its model
    /// list and its default effort.
    pub const CLAUDE_AGENT_ACP: Self = Self {
        seat: "claude-code",
        agents: &["@agentclientprotocol/claude-agent-acp"],
        measured_on: "claude-agent-acp 0.81.1",
        releases: &[AdapterRelease::new(0, 81, 1)],
        read_only_mode: "default",
        workspace_write_mode: "default",
        reads_unasked: "files in the project",
        writes_unasked: None,
        runs_unasked: Some("shell commands Claude Code classifies as read-only"),
        fetches_unasked: Some("documentation hosts Claude Code pre-approves"),
        loads_unasked: Some(
            "applies a managed Claude Code policy when the machine has one, and runs a task \
             that names no model on the one your Claude settings name (your own permission \
             rules, allow, ask or deny, hooks, MCP servers, plugins, skills and memory files are \
             not loaded into the session)",
        ),
        asked_command_leaves_sandbox: false,
        delivers_images: false,
        // It has no `session/set_model` handler.
        models_through_option: true,
    };

    /// gemini-cli 0.62.0. Legacy modes only (`session/set_mode`, no mode config option):
    /// `default` (edits, shell commands and fetches ask), `autoEdit`, `yolo`, `plan`. Its file
    /// tools refuse every path outside the workspace; known-safe read commands inside it and
    /// Google web searches proceed without asking; an ask carries no `rawInput` (the command
    /// and the URL ride only its title).
    pub const GEMINI_CLI: Self = Self {
        seat: "gemini-cli",
        agents: &["gemini-cli"],
        measured_on: "gemini-cli 0.62.0",
        releases: &[AdapterRelease::new(0, 62, 0)],
        read_only_mode: "default",
        workspace_write_mode: "default",
        reads_unasked: "files in the project",
        writes_unasked: None,
        runs_unasked: Some("shell commands it judges safe reads in the project"),
        fetches_unasked: Some("Google web searches"),
        loads_unasked: None,
        asked_command_leaves_sandbox: false,
        delivers_images: false,
        // Its model selection was not measured: the legacy list stays a way in.
        models_through_option: false,
    };

    /// Every measured adapter, in the registry's order (gemini first · Anthropic last). The
    /// first row of one adapter is the release its seat recommends, and the one a seat names
    /// when no release is known; a newer release measured and not recommended follows it
    /// ([`Self::CLAUDE_AGENT_ACP_119`] says why).
    pub const MEASURED: [Self; 6] = [
        Self::GEMINI_CLI,
        Self::CODEX_ACP_2,
        Self::CODEX_ACP,
        Self::CLAUDE_AGENT_ACP_118,
        Self::CLAUDE_AGENT_ACP_119,
        Self::CLAUDE_AGENT_ACP,
    ];

    /// The measured boundary of the adapter that reported `agent_name` on `initialize`,
    /// whatever its release: its first row. Every row of one adapter states the same
    /// [`Self::asked_command_leaves_sandbox`], [`Self::delivers_images`] and
    /// [`Self::models_through_option`]. [`Self::for_release`] picks the row of a release.
    #[must_use]
    pub fn for_agent(agent_name: &str) -> Option<Self> {
        Self::MEASURED
            .into_iter()
            .find(|row| row.agents.contains(&agent_name))
    }

    /// The boundary of the adapter that reported `agent_name` and the release `reported` on
    /// `initialize`: measured when one of its rows was made on that release, carried otherwise.
    /// A carried session keeps the row of the same major release (its modes are that major's);
    /// a release whose major no row was measured on gets no row, and neither does a release
    /// the client cannot read, or none, on an adapter measured on more than one major (which
    /// one's modes it has is unknown). On an adapter measured on one major only, its first row
    /// is carried for a release the client cannot read, or none. `None`: no row for that name or
    /// that release, so the unmeasured rule applies; never the first row in place of a readable
    /// release's own.
    #[must_use]
    pub fn for_release(agent_name: &str, reported: Option<&str>) -> Option<SessionBoundary> {
        let rows = || {
            Self::MEASURED
                .into_iter()
                .filter(move |row| row.agents.contains(&agent_name))
        };
        let reported = reported_release(reported);
        if let Some(row) = reported.and_then(|release| rows().find(|row| row.measures(release))) {
            return Some(SessionBoundary::Measured(row));
        }
        let row = if let Some(major) = reported.and_then(major_of) {
            rows().find(|row| row.releases.iter().any(|r| r.major == major))?
        } else {
            // A release that cannot be read: an adapter measured on one major only is carried by
            // its first row (its rows share that major's modes); one measured on two majors gets
            // no row.
            let first = rows().next()?;
            let major = first.releases.first()?.major;
            let one_major = rows().all(|row| row.releases.iter().all(|r| r.major == major));
            if !one_major {
                return None;
            }
            first
        };
        Some(SessionBoundary::Carried {
            row,
            reported: reported.map(ToOwned::to_owned),
        })
    }

    /// Whether the row's release answers the AIR extension Nika declares on `initialize`
    /// (`_meta.jetbrains.air`), as measured on codex-acp 2.16.1: its permission asks name no
    /// `kind`, its image calls end with the image in the call's content and no `rawOutput`, and
    /// a request it cannot serve on a spent quota is answered with `-32003`. No other row's
    /// release does.
    #[must_use]
    pub fn answers_air(&self) -> bool {
        *self == Self::CODEX_ACP_2
    }

    /// Whether the row's release asks for a permission with no `kind`, each ask an update of
    /// the call it names (its `_meta.jetbrains.air.permission` presentation): measured on
    /// codex-acp 2.16.1 and claude-agent-acp 0.118.1 and 0.119.0, so on those releases an ask's
    /// kind is read from the call. A row whose release answers AIR otherwise is not implied.
    #[must_use]
    pub fn asks_without_kind(&self) -> bool {
        matches!(
            *self,
            Self::CODEX_ACP_2 | Self::CLAUDE_AGENT_ACP_118 | Self::CLAUDE_AGENT_ACP_119
        )
    }

    /// Whether the row was measured on the release an adapter reported, compared exactly
    /// with [`Self::releases`]: no range and no prefix.
    #[must_use]
    pub fn measures(&self, reported: &str) -> bool {
        AdapterRelease::measured_among(reported, self.releases)
    }

    /// The sentence a carried session adds to every text that states what the harness does
    /// without asking: the release the row was measured on, and the one the session's
    /// adapter reported (`None`, or an empty or blank text: it reported none), repeated in
    /// printable ASCII with no backtick, cut at 40 characters, the cut marked by `…`
    /// ([`super::shown_release`]).
    #[must_use]
    pub fn carried_note(&self, reported: Option<&str>) -> String {
        let session = match shown_release(reported) {
            Some(release) => format!(
                "this session's adapter reports release `{release}`, on which it was not measured"
            ),
            None => "this session's adapter reports no release, so it was not measured on \
                     the one it runs"
                .to_owned(),
        };
        format!(
            "What the harness does without asking was measured on {}; {session}.",
            self.measured_on
        )
    }

    /// The `nika check` advice for an `agent:` task on the seat `seat`. `nika check` reads no
    /// installed adapter, so it states the seat's newest row ([`Self::check_advice`]) and names
    /// the release that row was measured on when the seat holds an older measured row whose
    /// boundary reads otherwise, followed by what that older release does without asking, so a
    /// machine still running it is not told the narrower boundary (the Codex seat: 1.13.1's
    /// `read-only` leaves the project writable, 2.16.1's does not). `None` for a seat with no
    /// measured row.
    #[must_use]
    pub fn seat_check_advice(seat: &str, writes_granted: bool) -> Option<String> {
        let newest = Self::for_seat(seat)?;
        let mut advice = newest.check_advice(writes_granted);
        let older = Self::MEASURED.into_iter().filter(|row| {
            row.seat == seat
                && row.measured_on != newest.measured_on
                && (row.unasked_clause(writes_granted) != newest.unasked_clause(writes_granted)
                    || row.mode_for_writes(writes_granted)
                        != newest.mode_for_writes(writes_granted))
        });
        for row in older {
            let _ = write!(
                advice,
                " That is {}; on {}, also measured, it runs in mode `{}` and without asking it \
                 {}.",
                newest.measured_on,
                row.measured_on,
                row.mode_for_writes(writes_granted),
                row.unasked_clause(writes_granted)
            );
        }
        Some(advice)
    }

    /// The measured boundary of the seat `id` (`codex`): its first row, the release the seat
    /// recommends.
    #[must_use]
    pub fn for_seat(id: &str) -> Option<Self> {
        Self::MEASURED.into_iter().find(|row| row.seat == id)
    }

    /// The release recommended for the seat `seat` (its first row), when the adapter it runs
    /// reports an older one: `reported` is `(major, minor, patch)`, the patch `None` when only
    /// `major.minor` is known (then a release of the same `major.minor` is not called older).
    /// An adapter lists the models its own release knows, so an older one can hide models the
    /// application behind it serves. `None` on the recommended release or a later one, and on a
    /// seat with no measured row or no one scoped package to install.
    #[must_use]
    pub fn newer_release(seat: &str, reported: (u32, u32, Option<u32>)) -> Option<NewerRelease> {
        let row = Self::for_seat(seat)?;
        let mut scoped = row.agents.iter().filter(|name| name.starts_with('@'));
        let package = match (scoped.next(), scoped.next()) {
            (Some(package), None) => *package,
            _ => return None,
        };
        let newest = *row.releases.iter().max()?;
        let (major, minor, patch) = reported;
        let older = match (major, minor).cmp(&(newest.major, newest.minor)) {
            core::cmp::Ordering::Less => true,
            core::cmp::Ordering::Equal => patch.is_some_and(|patch| patch < newest.patch),
            core::cmp::Ordering::Greater => false,
        };
        older.then_some(NewerRelease {
            package,
            release: newest,
        })
    }

    /// The sentence that tells a person the adapter that reported `agent_name` and the release
    /// `reported` on `initialize` is older than the release recommended for its seat, and the
    /// command that installs that one: `None` when it is not older ([`Self::newer_release`]),
    /// when its release cannot be read, or when no row holds its name. The models a session
    /// lists are its adapter's, so this is the sentence a refused model and `nika doctor
    /// --seats` add.
    #[must_use]
    pub fn newer_release_hint(agent_name: &str, reported: Option<&str>) -> Option<String> {
        let row = Self::for_agent(agent_name)?;
        let release = AdapterRelease::parse(reported?)?;
        let newer = Self::newer_release(
            row.seat,
            (release.major, release.minor, Some(release.patch)),
        )?;
        Some(format!(
            "this seat's adapter is {agent_name} {release}, which lists only the models its own \
             release knows; {} {} is the release recommended for this engine: `{}`",
            newer.package,
            newer.release,
            newer.install()
        ))
    }

    /// The mode a confinement selects: no `fs.write` grant → [`Self::read_only_mode`].
    #[must_use]
    pub const fn mode_for_writes(&self, writes: bool) -> &'static str {
        if writes {
            self.workspace_write_mode
        } else {
            self.read_only_mode
        }
    }

    /// What the harness does without asking, in one clause: reads, writes (told against the
    /// workflow's own `fs.write`), runs, fetches, loads.
    fn unasked_clause(&self, writes_granted: bool) -> String {
        let mut clause = format!("reads {}", self.reads_unasked);
        if let Some(place) = self.writes_unasked {
            let scope = if writes_granted {
                "(not only the fs.write paths)"
            } else {
                "(the workflow grants no fs.write)"
            };
            let reach = if writes_granted { "anywhere in " } else { "" };
            clause.push_str("; writes ");
            clause.push_str(reach);
            clause.push_str(place);
            clause.push(' ');
            clause.push_str(scope);
        }
        if let Some(runs) = self.runs_unasked {
            clause.push_str("; runs ");
            clause.push_str(runs);
        }
        if let Some(fetches) = self.fetches_unasked {
            clause.push_str("; fetches ");
            clause.push_str(fetches);
        }
        if let Some(loads) = self.loads_unasked {
            clause.push_str("; ");
            clause.push_str(loads);
        }
        clause
    }

    /// What the harness still does without asking under the selected mode, as the run's
    /// witness states it (`permit_checked`, plane `agent`).
    #[must_use]
    pub fn unasked(&self, writes_granted: bool) -> String {
        format!(
            "Without asking, the harness {}: permits: does not bound that. {HARNESS_SHARED_RESIDUAL}",
            self.unasked_clause(writes_granted)
        )
    }

    /// The `nika check` advice for an `agent:` task this seat serves (one line, task-free so
    /// the renderer folds every task of one seat into one row with its site count), ending
    /// with [`HARNESS_IMAGES_ADVICE`] on an adapter that [`Self::delivers_images`].
    #[must_use]
    pub fn check_advice(&self, writes_granted: bool) -> String {
        let advice = format!(
            "an `agent:` task on {} runs in mode `{}`: Nika judges each approval it asks \
             (journaled permit_checked), but without asking it {} — permits: does not bound \
             that (`nika explain harness`)",
            self.seat,
            self.mode_for_writes(writes_granted),
            self.unasked_clause(writes_granted)
        );
        if self.delivers_images {
            format!("{advice}. {HARNESS_IMAGES_ADVICE}")
        } else {
            advice
        }
    }
}

/// The release recommended for a seat, newer than the one its adapter runs
/// ([`HarnessBoundary::newer_release`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct NewerRelease {
    /// The adapter's npm package, its scoped `agentInfo.name` (`@agentclientprotocol/codex-acp`).
    pub package: &'static str,
    /// The release recommended for the seat, one it was measured on.
    pub release: AdapterRelease,
}

impl NewerRelease {
    /// The command that installs it: `npm i -g <package>@<release>`.
    #[must_use]
    pub fn install(&self) -> String {
        format!("npm i -g {}@{}", self.package, self.release)
    }
}

/// How an image a seat generates reaches the workflow (spec 02 §Harness images): the bytes
/// this session sent, never a copy out of a folder the harness shares with other sessions.
/// Stated only for an adapter whose image tool the client recognises
/// ([`HarnessBoundary::delivers_images`]).
pub const HARNESS_IMAGES_ADVICE: &str = "An image it generates reaches the workflow through \
     `images: { save: <path> }`: Nika writes the bytes this session sent, never a file the \
     harness reports or a copy from its shared images folder.";

/// What holds on EVERY harness seat, measured or not (NIK-266): the residual beside each row.
pub const HARNESS_SHARED_RESIDUAL: &str = "Every command the harness asks to run is refused, \
     whatever else it asks (network access, a wider sandbox, leaving its own sandbox) and \
     whatever `permits.exec` holds: the harness is told no and the run goes on, as the agent was \
     told before its first prompt, and a workflow task (`nika:exec`) runs a command under the \
     permits. A fetch of an http or https URL is settled by `permits.net.http` alone: allowed \
     once when an entry names its host exactly and the SSRF floor admits it, refused otherwise; \
     a host only `*` covers is refused, since the harness resolves it itself; a web search \
     Claude Code runs through its provider is allowed only by the `*` entry. A file the grants \
     do not cover, a move that does not name both its ends apart, a fetch whose host cannot be \
     read, any other ask for network access or for a wider harness sandbox, and an ask Nika \
     cannot read whole are refused too. Only an approval of one of the harness's own MCP tool \
     calls that names its server and its tool pauses for the operator. An action Nika allows \
     once runs under the harness's own sandbox, not Nika's exec sandbox, so permits.fs and \
     permits.net do not confine it. Settings the harness loads on its own (its permission \
     rules, hooks and MCP servers) still apply: what they allow never asks.";

/// The marker an anchored ask location starts with when the client could not resolve the
/// file the harness's path reaches (a symlink loop, an unreadable component, a component that
/// is not a directory). The bridge's judge reads it as unverifiable, never as a path a grant
/// could admit, so the ask is refused (NIK-266). A real path that happens to start with it is
/// refused too: the collision is fail-closed.
pub const HARNESS_UNRESOLVED_PATH: &str = "<unresolved>";

/// What an unmeasured harness does under its own mode, in the engine's words: Nika selects
/// nothing and judges only the asks that reach it.
pub const UNMEASURED_HARNESS_UNASKED: &str = "No approval mode is measured for this harness: \
     Nika judges only the permissions it asks for, and whatever it reads, writes, runs or \
     fetches without asking stays outside the declared boundary.";

/// The `nika check` advice for an `agent:` task on a seat with no measured boundary.
#[must_use]
pub fn unmeasured_check_advice(seat: &str) -> String {
    format!(
        "an `agent:` task on {seat} runs in a mode Nika has not measured: Nika judges only the \
         permissions it asks for (journaled permit_checked); whatever it reads, writes, runs or \
         fetches unasked is outside permits: (`nika explain harness`)"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_measured_adapter_is_found_by_its_own_report_only() {
        assert_eq!(
            HarnessBoundary::for_agent("@agentclientprotocol/codex-acp"),
            Some(HarnessBoundary::CODEX_ACP_2),
            "the newest row of the maintained package"
        );
        assert_eq!(
            HarnessBoundary::for_agent("codex-acp"),
            Some(HarnessBoundary::CODEX_ACP),
            "the deprecated package answers its bare name, and had no 2.x"
        );
        assert_eq!(
            HarnessBoundary::for_agent("@agentclientprotocol/claude-agent-acp"),
            Some(HarnessBoundary::CLAUDE_AGENT_ACP_118),
            "the newest row of the maintained package"
        );
        assert_eq!(
            HarnessBoundary::for_agent("gemini-cli"),
            Some(HarnessBoundary::GEMINI_CLI)
        );
        for unmeasured in [
            "Codex",
            "Claude Agent",
            "@zed-industries/claude-agent-acp",
            "asking-harness",
        ] {
            assert_eq!(HarnessBoundary::for_agent(unmeasured), None, "{unmeasured}");
        }
        assert_eq!(
            HarnessBoundary::for_seat("codex"),
            Some(HarnessBoundary::CODEX_ACP_2),
            "a seat names the row of its recommended release"
        );
        assert_eq!(HarnessBoundary::for_seat("kimi-code"), None);
        for row in HarnessBoundary::MEASURED {
            assert!(
                super::super::HarnessRuntime::lookup(row.seat).is_some(),
                "{} is a shipped seat",
                row.seat
            );
        }
    }

    /// Every measured row selects the mode whose approvals reach the client, for both
    /// confinements: never an auto-reviewer, accept-edits, full access, bypass or yolo.
    #[test]
    fn every_measured_row_selects_an_asking_mode() {
        let selected: alloc::vec::Vec<(&str, &str, &str)> = HarnessBoundary::MEASURED
            .iter()
            .map(|row| (row.seat, row.read_only_mode, row.workspace_write_mode))
            .collect();
        assert_eq!(
            selected,
            [
                ("gemini-cli", "default", "default"),
                ("codex", "read-only", "read-only"),
                ("codex", "read-only", "read-only"),
                ("claude-code", "default", "default"),
                ("claude-code", "default", "default"),
                ("claude-code", "default", "default"),
            ]
        );
        for (_, read_only, write) in selected {
            for mode in [read_only, write] {
                let lower = mode.to_ascii_lowercase();
                for word in ["full", "bypass", "yolo", "auto", "accept", "agent", "plan"] {
                    assert!(!lower.contains(word), "{mode} is not an asking mode");
                }
            }
        }
    }

    /// The residual names what stays unbounded, and the no-write case says the project is
    /// still writable — the boundary a reader would otherwise believe.
    #[test]
    fn the_residual_states_what_permits_do_not_bound() {
        let codex = HarnessBoundary::CODEX_ACP;
        assert_eq!(
            codex.check_advice(false),
            "an `agent:` task on codex runs in mode `read-only`: Nika judges each approval it \
             asks (journaled permit_checked), but without asking it reads any file; writes the \
             project, /tmp, $TMPDIR and its own ~/.codex (the workflow grants no fs.write); runs \
             any program in its own sandbox, its tools through a JavaScript code mode and its \
             MCP tools marked readOnlyHint (remote ones included); fetches pages with its hosted \
             web tool, whose content reaches the model; starts every configured MCP server and \
             applies your global ~/.codex/AGENTS.md and Codex plugins — permits: does not bound \
             that (`nika explain harness`). An image it generates reaches the workflow through \
             `images: { save: <path> }`: Nika writes the bytes this session sent, never a file \
             the harness reports or a copy from its shared images folder."
        );
        assert!(codex.check_advice(true).contains(
            "writes anywhere in the project, /tmp, $TMPDIR and its own ~/.codex (not only the \
             fs.write paths)"
        ));
        let witness = codex.unasked(false);
        assert!(
            witness.starts_with("Without asking, the harness reads any file; "),
            "{witness}"
        );
        assert!(witness.ends_with(HARNESS_SHARED_RESIDUAL), "{witness}");
        let claude = HarnessBoundary::CLAUDE_AGENT_ACP.check_advice(true);
        assert!(claude.contains("in mode `default`"), "{claude}");
        assert!(
            !claude.contains("writes"),
            "every Claude Code edit asks: {claude}"
        );
        assert!(
            claude.contains("fetches documentation hosts Claude Code pre-approves"),
            "{claude}"
        );
        // The Claude Code seat is opened without the user's own configuration: the row says
        // what still applies, and the shared residual speaks only of settings a harness loads.
        assert!(
            claude.contains(
                "; applies a managed Claude Code policy when the machine has one, and runs a \
                 task that names no model on the one your Claude settings name (your own \
                 permission rules, allow, ask or deny, hooks, MCP servers, plugins, skills and \
                 memory files are not loaded into the session) — permits: does not bound that"
            ),
            "{claude}"
        );
        assert!(
            HARNESS_SHARED_RESIDUAL.ends_with(
                "Settings the harness loads on its own (its permission rules, hooks and MCP \
                 servers) still apply: what they allow never asks."
            ),
            "{HARNESS_SHARED_RESIDUAL}"
        );
        // NIK-274 · only the mode that runs ordinary commands sandboxed unasked turns every
        // command ask into an escalation.
        let escalating: alloc::vec::Vec<&str> = HarnessBoundary::MEASURED
            .iter()
            .filter(|row| row.asked_command_leaves_sandbox)
            .map(|row| row.seat)
            .collect();
        assert_eq!(escalating, ["codex", "codex"]);
        let unmeasured = unmeasured_check_advice("kimi-code");
        assert!(
            unmeasured.contains("on kimi-code runs in a mode Nika has not measured"),
            "{unmeasured}"
        );
        // B-D18 · the one way an image reaches the workflow, taught only where the client
        // recognises the adapter's image tool (Codex): elsewhere `images:` receives nothing.
        assert!(codex.check_advice(true).ends_with(HARNESS_IMAGES_ADVICE));
        let gemini = HarnessBoundary::GEMINI_CLI.check_advice(true);
        for advice in [claude, gemini, unmeasured] {
            assert!(!advice.contains("images:"), "{advice}");
        }
    }

    /// Every row names, as data, the releases its display string names, and only the two
    /// rows whose adapters serve no usable legacy model setter select models through the
    /// option alone.
    #[test]
    fn every_row_holds_the_releases_it_was_measured_on() {
        let releases: alloc::vec::Vec<(&str, &[AdapterRelease])> = HarnessBoundary::MEASURED
            .iter()
            .map(|row| (row.seat, row.releases))
            .collect();
        assert_eq!(
            releases,
            [
                ("gemini-cli", &[AdapterRelease::new(0, 62, 0)][..]),
                ("codex", &[AdapterRelease::new(2, 16, 1)][..]),
                ("codex", &[AdapterRelease::new(1, 13, 1)][..]),
                ("claude-code", &[AdapterRelease::new(0, 118, 1)][..]),
                ("claude-code", &[AdapterRelease::new(0, 119, 0)][..]),
                ("claude-code", &[AdapterRelease::new(0, 81, 1)][..]),
            ]
        );
        for row in HarnessBoundary::MEASURED {
            for release in row.releases {
                let shown = alloc::format!(" {release}");
                assert!(row.measured_on.contains(&shown), "{}", row.measured_on);
            }
        }
        let option_only: alloc::vec::Vec<&str> = HarnessBoundary::MEASURED
            .iter()
            .filter(|row| row.models_through_option)
            .map(|row| row.seat)
            .collect();
        assert_eq!(
            option_only,
            [
                "codex",
                "codex",
                "claude-code",
                "claude-code",
                "claude-code"
            ]
        );
        // The rows of one adapter state the same flags, so the newest row answers them for
        // every release of that adapter.
        for row in HarnessBoundary::MEASURED {
            let newest = row
                .agents
                .iter()
                .find_map(|name| HarnessBoundary::for_agent(name));
            let newest = newest.expect("a row of its own names");
            assert_eq!(
                (row.asked_command_leaves_sandbox, row.delivers_images),
                (newest.asked_command_leaves_sandbox, newest.delivers_images),
                "{}",
                row.measured_on
            );
            assert_eq!(row.models_through_option, newest.models_through_option);
        }
    }

    /// The lookup answers measured, carried or none from the reported name and release: a
    /// release the client cannot read, or none at all, is carried, never measured.
    #[test]
    fn a_session_is_measured_only_on_a_release_its_row_was_made_on() {
        let claude = "@agentclientprotocol/claude-agent-acp";
        let codex = "@agentclientprotocol/codex-acp";
        let measured = |name: &str, release: &str| {
            HarnessBoundary::for_release(name, Some(release)).map(|b| b.is_measured())
        };
        assert_eq!(
            HarnessBoundary::for_release(claude, Some("0.81.1")),
            Some(SessionBoundary::Measured(HarnessBoundary::CLAUDE_AGENT_ACP))
        );
        assert_eq!(
            HarnessBoundary::for_release(claude, Some("0.118.1")),
            Some(SessionBoundary::Measured(
                HarnessBoundary::CLAUDE_AGENT_ACP_118
            ))
        );
        assert_eq!(measured(claude, "0.119.0"), Some(true));
        // Every Claude row is of major 0: a release none was made on carries the first.
        for release in ["0.112.0", "0.81.2", "0.119.1", "0.120.0"] {
            assert_eq!(
                HarnessBoundary::for_release(claude, Some(release)),
                Some(SessionBoundary::Carried {
                    row: HarnessBoundary::CLAUDE_AGENT_ACP_118,
                    reported: Some(release.into()),
                }),
                "{release}"
            );
        }
        assert_eq!(measured(codex, "1.13.1"), Some(true));
        assert_eq!(
            HarnessBoundary::for_release(codex, Some("1.13.1")),
            Some(SessionBoundary::Measured(HarnessBoundary::CODEX_ACP))
        );
        assert_eq!(
            HarnessBoundary::for_release(codex, Some("2.16.1")),
            Some(SessionBoundary::Measured(HarnessBoundary::CODEX_ACP_2))
        );
        assert_eq!(measured("gemini-cli", "0.62.0"), Some(true));
        // A carried session keeps the row of its own major release: its modes are that major's.
        for (release, row) in [
            ("1.12.0", HarnessBoundary::CODEX_ACP),
            ("1.13.10", HarnessBoundary::CODEX_ACP),
            ("2.17.0", HarnessBoundary::CODEX_ACP_2),
            ("2.16.1-beta.1", HarnessBoundary::CODEX_ACP_2),
            ("2.0.0", HarnessBoundary::CODEX_ACP_2),
        ] {
            assert_eq!(
                HarnessBoundary::for_release(codex, Some(release)),
                Some(SessionBoundary::Carried {
                    row,
                    reported: Some(release.into()),
                }),
                "{release}"
            );
        }
        for (name, release) in [
            (codex, "1.12.0"),
            (codex, "1.13.10"),
            ("codex-acp", "1.12.0"),
            (claude, "0.81.0"),
            (claude, "v0.81.1"),
            (claude, "0.81.1-beta.1"),
            (claude, "nightly"),
            (claude, ""),
            ("gemini-cli", "0.62.1"),
        ] {
            assert_eq!(measured(name, release), Some(false), "{name} {release:?}");
        }
        for unmeasured in ["Codex", "Some Agent", "@zed-industries/claude-agent-acp"] {
            assert_eq!(
                HarnessBoundary::for_release(unmeasured, Some("0.81.1")),
                None
            );
        }
    }

    /// A release whose major no row was measured on gets no row, never the newest: a 0.x
    /// release the Codex seat still accepts would otherwise be told the 2.x read-only sandbox it
    /// does not have. So does a release that cannot be read, or none, on an adapter measured on
    /// two majors; an adapter with one row keeps it for such a release.
    #[test]
    fn a_release_of_another_major_gets_no_row_never_the_newest() {
        let codex = "@agentclientprotocol/codex-acp";
        for release in [
            Some("0.16.0"),
            Some("0.21.3"),
            Some("3.0.0"),
            Some("nightly"),
            None,
        ] {
            assert_eq!(
                HarnessBoundary::for_release(codex, release),
                None,
                "{release:?}"
            );
        }
        // The deprecated package never had a 2.x: its one row is 1.x, carried only on a 1.x
        // release, or on one the client cannot read.
        assert_eq!(
            HarnessBoundary::for_release("codex-acp", Some("2.16.1")),
            None
        );
        assert_eq!(
            HarnessBoundary::for_release("codex-acp", Some("0.16.0")),
            None
        );
        assert_eq!(
            HarnessBoundary::for_release("codex-acp", None),
            Some(SessionBoundary::Carried {
                row: HarnessBoundary::CODEX_ACP,
                reported: None,
            })
        );
        assert_eq!(
            HarnessBoundary::for_release("gemini-cli", None),
            Some(SessionBoundary::Carried {
                row: HarnessBoundary::GEMINI_CLI,
                reported: None,
            })
        );
    }

    /// A measured session publishes the row's text as written; a carried one keeps the same
    /// row (its modes and its stricter readings) and adds one sentence naming both releases.
    #[test]
    fn a_carried_session_names_the_release_measured_and_the_one_it_runs() {
        let row = HarnessBoundary::CLAUDE_AGENT_ACP_118;
        let measured = SessionBoundary::Measured(row);
        for writes in [false, true] {
            assert_eq!(measured.unasked(writes), row.unasked(writes));
        }
        let carried = HarnessBoundary::for_release(row.agents[0], Some("0.112.0"));
        let carried = carried.expect("a row for the name");
        assert_eq!(carried.row(), row, "the rule is the row's");
        let note = "What the harness does without asking was measured on claude-agent-acp \
                    0.118.1; this session's adapter reports release `0.112.0`, on which it was \
                    not measured.";
        assert_eq!(row.carried_note(Some("0.112.0")), note);
        assert_eq!(carried.note().as_deref(), Some(note));
        assert_eq!(measured.note(), None);
        assert_eq!(
            carried.unasked(true),
            alloc::format!("{} {note}", row.unasked(true))
        );
        let codex = HarnessBoundary::CODEX_ACP;
        let older = HarnessBoundary::for_release(codex.agents[0], Some("1.12.0"));
        let older = older.expect("a row for the name").row();
        assert!(
            older.asked_command_leaves_sandbox,
            "the stricter reading stays"
        );
        assert_eq!(older.mode_for_writes(true), "read-only");
        assert_eq!(
            codex.carried_note(None),
            "What the harness does without asking was measured on codex-acp 1.13.1; this \
             session's adapter reports no release, so it was not measured on the one it runs."
        );
        assert_eq!(
            codex.carried_note(Some("2.0\u{1b}[2J")),
            "What the harness does without asking was measured on codex-acp 1.13.1; this \
             session's adapter reports release `2.0?[2J`, on which it was not measured."
        );
        // A backtick cannot close the code span the release is printed in.
        assert_eq!(
            codex.carried_note(Some("1.12.0` and more")),
            "What the harness does without asking was measured on codex-acp 1.13.1; this \
             session's adapter reports release `1.12.0? and more`, on which it was not \
             measured."
        );
    }

    /// An adapter older than the release recommended for its seat is told which one to
    /// install and how; the recommended release, a later one, an unreadable one and an unmeasured
    /// adapter are told nothing.
    #[test]
    fn an_older_adapter_is_told_the_newest_measured_release_and_its_command() {
        let codex = "@agentclientprotocol/codex-acp";
        let newer = HarnessBoundary::newer_release("codex", (1, 13, Some(1))).expect("older");
        assert_eq!(newer.package, codex);
        assert_eq!(newer.release, AdapterRelease::new(2, 16, 1));
        assert_eq!(
            newer.install(),
            "npm i -g @agentclientprotocol/codex-acp@2.16.1"
        );
        assert_eq!(
            HarnessBoundary::newer_release_hint(codex, Some("1.13.1")).as_deref(),
            Some(
                "this seat's adapter is @agentclientprotocol/codex-acp 1.13.1, which lists only \
                 the models its own release knows; @agentclientprotocol/codex-acp 2.16.1 is the \
                 release recommended for this engine: `npm i -g \
                 @agentclientprotocol/codex-acp@2.16.1`"
            )
        );
        // The deprecated package is told the maintained one.
        let hint = HarnessBoundary::newer_release_hint("codex-acp", Some("0.16.0"));
        assert!(
            hint.is_some_and(|h| h.contains("`npm i -g @agentclientprotocol/codex-acp@2.16.1`"))
        );
        for (reported, older) in [
            ((2, 16, Some(0)), true),
            ((2, 15, None), true),
            ((2, 16, None), false),
            ((2, 16, Some(1)), false),
            ((2, 17, Some(0)), false),
            ((3, 0, Some(0)), false),
        ] {
            assert_eq!(
                HarnessBoundary::newer_release("codex", reported).is_some(),
                older,
                "{reported:?}"
            );
        }
        for reported in [
            Some("2.16.1"),
            Some("2.17.0"),
            Some("v1.13.1"),
            Some(""),
            None,
        ] {
            assert_eq!(
                HarnessBoundary::newer_release_hint(codex, reported),
                None,
                "{reported:?}"
            );
        }
        assert_eq!(
            HarnessBoundary::newer_release_hint("Some Agent", Some("0.1.0")),
            None
        );
        assert_eq!(
            HarnessBoundary::newer_release("kimi-code", (0, 1, None)),
            None
        );
        // A row that names no scoped package (gemini-cli) has no npm line to give.
        assert_eq!(
            HarnessBoundary::newer_release("gemini-cli", (0, 1, None)),
            None
        );
    }

    /// `nika check` reads no installed adapter: on the Codex seat it states the 2.16.1 row and
    /// what 1.13.1 does otherwise, so a machine still on 1.13.1 is not told that the project
    /// stays unwritten. A seat with one row states that row alone.
    #[test]
    fn a_seat_measured_on_two_releases_is_told_both() {
        for writes in [false, true] {
            let advice = HarnessBoundary::seat_check_advice("codex", writes).expect("measured");
            let newest = HarnessBoundary::CODEX_ACP_2.check_advice(writes);
            assert!(advice.starts_with(&newest), "{advice}");
            let older = HarnessBoundary::CODEX_ACP.unasked_clause(writes);
            assert_eq!(
                &advice[newest.len()..],
                alloc::format!(
                    " That is codex-acp 2.16.1; on codex-acp 1.13.1, also measured, it runs in \
                     mode `read-only` and without asking it {older}."
                )
            );
            assert!(older.contains("the project, /tmp, $TMPDIR and its own ~/.codex"));
        }
        // The Claude Code seat's two rows read the same: its newest one alone is stated.
        assert_eq!(
            HarnessBoundary::seat_check_advice("claude-code", true),
            Some(HarnessBoundary::CLAUDE_AGENT_ACP_118.check_advice(true))
        );
        assert_eq!(HarnessBoundary::seat_check_advice("kimi-code", true), None);
    }

    /// #2475: a Claude Code adapter older than 0.118.1 lists only the models its own release
    /// knows (0.81.1 lists no Fable 5.2), so its seat is told the release to install and the
    /// command; 0.118.1 and a later one are told nothing. 0.119.0 is measured and not
    /// recommended: no seat is told to install it, and one that runs it is not told to leave it.
    #[test]
    fn an_older_claude_code_adapter_is_told_to_install_the_measured_release() {
        let claude = "@agentclientprotocol/claude-agent-acp";
        assert_eq!(
            HarnessBoundary::newer_release_hint(claude, Some("0.81.1")).as_deref(),
            Some(
                "this seat's adapter is @agentclientprotocol/claude-agent-acp 0.81.1, which \
                 lists only the models its own release knows; \
                 @agentclientprotocol/claude-agent-acp 0.118.1 is the release recommended \
                 for this engine: `npm i -g @agentclientprotocol/claude-agent-acp@0.118.1`"
            )
        );
        let newer = HarnessBoundary::newer_release("claude-code", (0, 81, Some(1)));
        assert_eq!(
            newer.map(|newer| newer.install()).as_deref(),
            Some("npm i -g @agentclientprotocol/claude-agent-acp@0.118.1")
        );
        for reported in ["0.118.1", "0.118.2", "0.119.0", "0.120.0"]
            .map(Some)
            .into_iter()
            .chain([None])
        {
            assert_eq!(
                HarnessBoundary::newer_release_hint(claude, reported),
                None,
                "{reported:?}"
            );
        }
    }

    /// The 2.x row: its read-only sandbox leaves only Codex's own folder written without
    /// asking, and its commands run in that sandbox.
    #[test]
    fn the_codex_2_row_writes_only_its_own_folder_unasked() {
        let row = HarnessBoundary::CODEX_ACP_2;
        let advice = row.check_advice(false);
        assert!(
            advice.contains("on codex runs in mode `read-only`"),
            "{advice}"
        );
        assert!(
            advice.contains(
                "; writes its own ~/.codex (the workflow grants no fs.write); runs \
                             any program in its own read-only sandbox,"
            ),
            "{advice}"
        );
        assert!(advice.ends_with(HARNESS_IMAGES_ADVICE), "{advice}");
        assert!(
            row.check_advice(true)
                .contains("writes anywhere in its own ~/.codex (not only the fs.write paths)")
        );
        assert_eq!(row.agents, ["@agentclientprotocol/codex-acp"]);
    }

    /// An empty or blank release is no release: on an adapter measured on one major the session
    /// is carried with none by its newest row, and the sentence says the adapter reports none;
    /// on one measured on two majors it gets no row.
    #[test]
    fn an_empty_release_is_no_release() {
        let codex = HarnessBoundary::CODEX_ACP_2;
        let none = "What the harness does without asking was measured on codex-acp 2.16.1; this \
                    session's adapter reports no release, so it was not measured on the one it \
                    runs.";
        let claude = HarnessBoundary::CLAUDE_AGENT_ACP_118;
        for blank in ["", " ", "\t \n"] {
            assert_eq!(codex.carried_note(Some(blank)), none, "{blank:?}");
            assert_eq!(
                HarnessBoundary::for_release(claude.agents[0], Some(blank)),
                Some(SessionBoundary::Carried {
                    row: claude,
                    reported: None,
                }),
                "{blank:?}"
            );
            assert_eq!(
                HarnessBoundary::for_release(codex.agents[0], Some(blank)),
                None,
                "{blank:?}"
            );
        }
    }

    /// Only the measured releases whose asks name no `kind` are read from their call.
    #[test]
    fn only_the_releases_measured_asking_without_a_kind_are_read_from_their_call() {
        let without: alloc::vec::Vec<_> = (HarnessBoundary::MEASURED.into_iter())
            .filter(HarnessBoundary::asks_without_kind)
            .collect();
        assert_eq!(
            without,
            [
                HarnessBoundary::CODEX_ACP_2,
                HarnessBoundary::CLAUDE_AGENT_ACP_118,
                HarnessBoundary::CLAUDE_AGENT_ACP_119
            ]
        );
    }

    /// Only the codex-acp 2.x row answers the AIR extension the client declares.
    #[test]
    fn only_the_codex_2_row_answers_air() {
        let air: alloc::vec::Vec<_> = (HarnessBoundary::MEASURED.into_iter())
            .filter(HarnessBoundary::answers_air)
            .collect();
        assert_eq!(air, [HarnessBoundary::CODEX_ACP_2]);
    }
}
