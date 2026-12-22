# Crate spec — `nika-acp` (Gate 1)

| | |
|---|---|
| Status | **SPEC** (P3.1 · D-2026-08-04-N1) — Gate 1 authored 2026-08-05; implementation is P3.2, behind the `access-harness` cargo feature (default OFF). |
| Layer | **L1 effect** — async · one effect family (drive an external agent harness over ACP) · every OS reach behind the confined-spawn seam. |
| Design | The **harness access class** made real: `agent:` tasks execute on the user's OWN authenticated agent harness (gemini-cli · qwen-code · kimi-code · codex-acp · claude-agent-acp), driven through the official Agent Client Protocol — under nika authority (permits bridge), billed honestly (subscription ≠ free), behind an explicit opt-in. The harness owns auth; nika never holds a credential (A-3). |
| Name | `nika-acp` (the protocol is the crate's whole surface — the `nika-mcp` naming precedent). |
| LOC budget | ≤6k src (est. ~3.5k). ≤1500/file, ≤100/fn. |
| Deps | `agent-client-protocol = "=5.6.1"` (exact pin · see §2), the only normal dependency. dev: `nika-harness` (the client judged here), `nika-kernel`, `nika-types` and the other engine crates the e2e files drive, all by path · tokio `1` with its own feature list (no workspace dependency: the crate is its own workspace) · `futures-core` · `tokio-util` (compat) · `serde_json`. The fake agents live in `tests/` (§5). |
| Publish | `false` — engine-internal effect crate. |

## 1 · Why this crate exists (legitimacy is the design constraint)

Token-lifting is dead (the 01→04/2026 purge class); driving the vendor's own
harness through its official protocol is the one durable lane: the harness owns
its auth store, nika drives the session. ACP is the column — v1 stable, an
official Rust SDK, ~35 native agents, org-maintained adapters (`codex-acp`,
`claude-agent-acp`). MCP sampling was deprecated 2026-07-28 and is rejected.

The adapter process is engine INFRASTRUCTURE (like an HTTP socket), NOT a user
`exec:` — but strictly bounded (§4). No route ever changes a verb's meaning:
`agent:` ↔ harness is the natural pairing; `infer:` on a harness is P4's
evidence-gated question, refused here with a witness.

## 2 · Protocol pin (re-verified 2026-11-26 · primary sources)

- Crate `agent-client-protocol` **5.6.1** (released 2026-11-25 ·
  `agentclientprotocol/rust-sdk`), resolved in this crate's own lockfile
  with `agent-client-protocol-derive` 5.6.1 and `agent-client-protocol-schema`
  1.22.0, which the SDK pins exactly. The judge pins the SDK exactly too
  (`=5.6.1`): it enables a draft feature, and the SDK's 5.x migration notes
  say everything behind an `unstable_*` feature may change in a 5.x minor
  release. SDK version ≠ wire version: the judge
  speaks **stable protocol v1** through the SDK's `v1` module (`Agent.v1()`,
  `Client.v1()`, `agent_client_protocol::v1::schema`). Wire v2 sits behind the
  SDK's `unstable_protocol_v2` feature, which the judge does not enable.
- Verified on 2026-11-26. The SDK's release tag was read on GitHub: its
  changelog, the 5.x migration notes, its manifests and the sources of the
  `v1` module. Then, on the repository's toolchain (Rust 1.91.1):
  - `cargo update --manifest-path crates/nika-acp/Cargo.toml -p
    agent-client-protocol` moved three packages (the SDK and its derive crate
    from 2.0.0, the schema from 1.5.0) and removed 18 others, and `tempfile`
    now resolves `getrandom` 0.4.3 where it resolved 0.3.4 (both versions
    were already in the lock);
  - `NIKA_KEYCHAIN=off cargo test --locked -- --test-threads=1`, run in
    `crates/nika-acp` as CI runs it: the whole suite passes (34 cases that
    day);
  - `cargo clippy --locked --manifest-path crates/nika-acp/Cargo.toml
    --all-targets -- -D warnings`: no warning;
  - `cargo metadata --locked` through this manifest, `fuzz/Cargo.toml` and
    the root manifest: the root and fuzz lockfiles do not change.
- Features: the SDK has no default features, and the judge enables one,
  `unstable_end_turn_token_usage`, because the draft `usage` field of a
  `session/prompt` result exists only behind it and the turn usage cases
  write it. The SDK itself always turns on the schema's
  `unstable_proxy_chains`; no case depends on it. Stop reasons,
  `usage_update`, `session/cancel`, `session/close` and `fs/read_text_file`
  are stable v1 and need no feature. Neither `process` nor `stdio` is on:
  the SDK-facing cases connect over in-process pipes (the four e2e files
  spawn their python3 agents through the engine, not through the SDK).
- Earlier pin: 2.0.0 (2026-07-23, verified 2026-08-05). The move to 5.x
  renamed the entry points (`builder()` became `v1()`), the schema path
  (`schema::v1` became `v1::schema`) and the connection type's path
  (`ConnectionTo` became `v1::ConnectionTo`). The protocol version stays 1
  and the messages this judge exchanges keep their shape: the cases that
  existed before the bump pass on the new pin with only those renames.
- A per-version generated-schema diff gate, which would make a wire-v2
  stabilization fail loud at pin-bump time, is not built. This bump was
  checked by reading the SDK and schema changelogs between the two pins.
- SDK roles: Client · Agent · Proxy · Conductor. Nika implements the
  **Client** role only.
- The engine's client stays hand-written on wire v1 (`nika_harness::wire`):
  the SDK judges it from this workspace and is never linked into the engine.
  The SDK's own test agent is not a second judge: it is not published on
  crates.io and pulls in other crates (rmcp, http and more).

### §2bis · The `preserve_order` wall (found 2026-08-05 · the quarantine)

The official SDK requires `serde_json/preserve_order` — **every version
since 0.15.0** (sparse-index verified; wire-v1 stability only exists after).
Cargo feature unification is workspace-global: the moment the dep entered
the diamond graph, `serde_json::Value` flipped from sorted keys (BTreeMap)
to insertion order (IndexMap) across the WHOLE engine, and five
byte-attested goldens turned red (decision receipts · dispatcher receipts ·
urlencoded forms). Byte-attested surfaces are the product's honesty layer —
they can never depend on a vendor SDK's cosmetic feature choice.

**Structural consequence (in force)** · `crates/nika-acp` is a STANDALONE
workspace (root `exclude` + its own lockfile): the mock agent + SDK-side
conformance live there; the SDK's feature graph never unifies with the
engine's. The engine-side design is the OPERATOR'S GATE, two lanes:

- **Lane A (recommended · sovereign)** · the engine speaks wire v1 through a
  small hand-rolled JSON-RPC client (initialize · session/new · prompt ·
  update · cancel · request_permission — the Client role's narrow waist),
  and THIS harness proves conformance from the outside (the official SDK
  plays the agent against our client over in-process pipes).
  Anti-capture by construction; the official SDK stays the judge, never a
  link-time dependency.
- **Lane B (parallel · upstream)** · PR the SDK to feature-gate
  `preserve_order` (it is cosmetic for JSON-RPC). If accepted, Lane A's
  hand-rolled client can retire at a later major — evidence first.

## 3 · Public API (the seam, not the protocol)

```rust
/// One configured harness adapter — id · binary identity · version pin
/// range · per-adapter kill-switch. Ids are UNIQUE and never equal an
/// AccessClass wire string (`harness` as an id would make `--access
/// harness` ambiguous — refused at registry load · R-5d).
#[non_exhaustive]
pub struct HarnessAdapter { /* id, command, args, version_req, enabled */ }

/// A live ACP session on one adapter — serial by construction (one
/// in-flight prompt; the self-queue rides the session, the wave
/// scheduler stays untouched).
pub struct HarnessSession { /* connection, child: KillOnDrop, caps */ }

/// The kernel seam (P3.4 · lives in nika-kernel-ai, not here):
/// `AgentBackendDyn` — sibling of `ProviderInferDyn`, additive.
/// nika-acp provides the impl; nika-verb-agent consumes the trait.

/// Session lifecycle (the Client trait impl):
///   initialize(v1) → session/new { cwd, mcp_servers: [nika-mcp]? }
///   → session/prompt → session/update stream → session/cancel (a requested stop, §7quater)
///   → session/close (when advertised, §7quater).
/// Every update maps to existing task events (additive fields only).
```

Errors: `NikaErrorCode` one-voice · new rows in the **NIKA-1803..1849** span
(the access block · 1800-1802 taken): adapter-not-found · version-outside-pin ·
handshake-refused · session-died · update-overflow. Each teaches its fix line.
These numbers are what `nika_code()` returns and `nika explain` describes. A
task that fails on a seat never carries one as its code: its code is the
spec's `NIKA-INFER-001`, and under a declared `run.access` its record holds
the failure's class and the number at `error.details.access`.

## 4 · Confinement (the nika-mcp discipline, lifted — with ONE deliberate difference)

Lifted from `nika-mcp/src/client.rs:559-604` (the confined-spawn seam):
- OS confinement via the SAME sandbox `confine()` transform (ADR-095 Layer 6) ·
  a refusal is terminal · the receipt line prints once on live spawn.
- `KillOnDrop` child · piped stdio · bounded line reads (update-overflow
  refuses, never OOMs).
- Identity handshake: binary present + `--version` inside the adapter's pin
  range BEFORE initialize; a colliding binary name also proves its exact
  session subcommand through a bounded public help marker (`kimi acp --help`,
  not legacy `kimi --acp`) · controlled argv · no shell.

**The difference (A-3):** NO `apply_env_scrub` of the harness's own auth
store — the harness MUST read its own credentials; scrubbing its env would
break the whole legitimacy model. The child env is: the runner floor ∪ the
adapter's declared passthrough ∪ nothing of nika's secrets. An account variable
(`USER`, `LOGNAME`) the parent lacks takes the other one, or else the name of the
account the process runs as when the system names it. The Claude Code row
passes its config home and the machine's proxy and certificate bundle
(`HTTPS_PROXY`, `HTTP_PROXY`, `NO_PROXY`, their lower-case forms and
`NODE_EXTRA_CA_CERTS`): a session opened without the settings files (§6, 1bis)
no longer reads them from a settings `env` block. No cloud provider switch
crosses: a seat runs on the harness's own sign-in. Documented at the
spawn site; a negative test proves nika's own `NIKA_*_API_KEY` vars never
cross. Auth readiness reads no credential byte: it checks path metadata, obtains
a zero-read read-only handle so the OS applies UID/ACL policy, and requires the
managed-seat witness `credentials/kimi-code.json` (never another provider or
the distinct `mcp/` subtree). It honors `KIMI_CODE_HOME` and fails closed on
absent, empty, ambiguous, unreadable, swapped, or symlinked stores. This is a
configuration witness, not a token-validity claim: the first ACP session owns
expiry/parse judgment and must fail without any native-provider fallback.
A Command-auth row's login command (its exit code alone) has 30 s to answer:
valid checks were measured at 12 s and 25.8 s (2026-10-09), and the former
10 s read a signed-in seat as signed out. A check that does not answer in time,
or cannot run, is an unknown sign-in (`LoginCheck::Unanswered` · `Unreadable`,
carried as `login` on the probe facts), never signed out; admission still
requires an answer (`configured` stays fail-closed).

## 5 · The mock ACP agent (P3.3 · the load-bearing instrument)

Deterministic fake agents speaking wire v1, all in `tests/` and none a
helper bin: an in-process agent on the official SDK's agent role
(`mock_agent.rs` and the SDK-facing cases) and python3 agents the e2e files
spawn. Between them they script turns · permission requests inside AND
outside grants · usage reporting · cancel. Every e2e
below runs hermetic — zero network, zero real harness in CI. A gate proven
only against a real harness is not CI-provable (instrument law).

## 6 · Authority bridge (P3.6 · confused-deputy-free · NIK-266)

A harness runs its OWN tools: Nika serves it no filesystem and no terminal.
`initialize` advertises no `fs` and no `terminal` capability; its
`clientCapabilities._meta` carries one adapter extension, the Air
`sessionFailure` (`jetbrains.air`, version 1, NIK-275) that codex-acp 1.13.1 and
claude-agent-acp 0.81.1 both implement, so a turn the adapter could not complete
(a rejected model, a retry limit exhausted on 429) is reported as a typed
`sessionFailure` on the `session/prompt` result, and the client fails the call
with the adapter's title. On the agent path a turn whose prompt went out and
failed, this way or otherwise, first sends `HarnessEvent::TurnFailed` with what
it left, the `usage` claude-agent-acp sends beside its `sessionFailure`
included: the seat was asked and its cost is unknown. For a refused account (a
`login` failure, an error answer `-32000`: a lost sign-in, or a plan or client
the app does not serve) the rule is: a refused account counts no call unless
the seat reported output with it; then it keeps its counts and counts one
call, so the beat is sent with them, and otherwise none is sent.
Counts such as 3 tokens in and 0 out beside a typed failure show no output.
The adapter's actions classify the failure: `login` (`auth_required`) is the
refused account (`HarnessError::Unavailable`, in Nika's words), `retry` a
transient session failure, any other a refusal; codex-acp offers `retry` on a
429 retry exhaustion and on a rejected model, whose 400 it reports as a
`service` failure. This holds on `infer:` as on `agent:`. Without the extension
codex-acp returns that error as answer text and `end_turn`, which the client cannot
tell from an answer and never pattern-matches; claude-agent-acp rejects the prompt
with a JSON-RPC error instead. Antigravity's ACP server (measured on 1.5.22) ignores the
extension: a turn it could not run (no licence, a 429, a 503) is answered `end_turn` with no
`usage`, after one message that is its own notice, where every turn it ran carries `usage`.
The client reads that from the result, never from the text (`wire::unreported_failure`): on
the Antigravity seat, an `end_turn` result without `usage` is a failed turn
(`HarnessError::TurnFailed`, category unknown, no retry offered), on every release the seat's
pin admits, and its reason says so when the release is not the measured one. The seat is the
row the spawner started (`StartJudge` names it to every spawned session), whatever the server
names itself, so a release that renames it fails closed; an adapter that names itself
`Antigravity ACP Server` under another declared row is read the same. The prompt session also advertises session
notices (`clientCapabilities.session.notices: {}`), so it sends
`{"_meta":{"jetbrains":{"air":{"capabilities":["sessionFailure"],"version":1}}},"session":{"notices":{}}}`;
the conversation and the handshake probe send `{}`. An adapter told so sends a
notice as a `notice` update instead of answer text. The client reads it
leniently: its severity is `info`, `warning`, `error` or `other` (any other word,
never echoed), its title is kept as received and its description too, but for a
host's label: when every line of the description that is not blank starts with the
label the title starts with, `<name> says: `, the name 1 to 80 UTF-16 units without
a colon (as Claude Code puts before every line of a hook's message), or with the
description's first line's when the title has none (that line keeps it), the label
comes off those lines, and off a line that is only the label without its blank (an
empty last line the adapter trimmed), whatever seat sent the notice, and the words
are otherwise unchanged; both are bounded to 4 KiB and 16 KiB with a `…` marker, and
a notice whose title would show nothing (only control, whitespace or invisible
characters) is passed over. A notice that names another session than the one
`session/new` opened is not counted. On `agent:` each one is counted for its turn
(`HarnessOutcome::notices`) and the first 16 of a turn ride the stream as
`HarnessEvent::Notice`; past that bound a notice is counted without its texts being
read. The runtime masks the texts and puts them on the task's terminal frame, or on
the pause frame of a turn paused at its gate (`seat_notice_count`, `seat_notices`).
A one-shot profile accepts the kind as status and surfaces none. A notice never
enters the turn's text, never starts or splits a message, and fails nothing. An
agent → client call such as `fs/write_text_file` or `terminal/create` is answered
with a JSON-RPC error (`-32601`) and journaled as a `permit_checked` deny, never
an empty success the agent would read as served. Nika's authority over an
`agent:` session is two levers, both journaled as `permit_checked`.

**1 · Root and mode, settled before the prompt** (`nika_harness::client::confine`).
The session root is the admitted project, on the wire (`session/new.cwd`) and as
the adapter process's own cwd, never the host process's directory. The task's
`permits:` project to a confinement (`read-only` without an `fs.write` grant,
`workspace-write` with one), and the client selects the adapter's MEASURED asking
mode and reads it back from the session's own answer (the legacy
`session/set_mode` door answers no state: its success is the acknowledgement), or
refuses before any prompt. A mode that approves on its own is never selected; a `config_option_update`
or `current_mode_update` away from the held mode ends the session. The table is
`nika_types::access::HarnessBoundary` (one source for the client and `nika check`):

| Seat (measured on) | Adapter default | Mode Nika holds | What the harness still does without asking |
|---|---|---|---|
| codex (codex-acp 2.16.1 · codex 0.178.0) | the mode the user's Codex configuration names, else `agent` | `read-only` (approval `on-request`, reviewed by the client, over a `readOnly` sandbox with no network) | reads any file; writes only its own `~/.codex`; runs any program in that sandbox; an edit asks with its paths, a write by a command fails in the sandbox and asks to leave it; network off unless it asks. Its ask names no `kind` (on 2.16.1 itself the client takes the kind of the call the ask updates; from any other release an ask with no kind stays unverifiable) and carries its title and reason under `_meta.jetbrains.air.permission` |
| codex (codex-acp 1.13.1 · codex 0.156.1) | `agent` (Codex's auto-reviewer approves for the client) | `read-only` (approval `on-request`, reviewed by the client, over a `workspaceWrite` sandbox) | reads any file; writes the project, `/tmp` and `$TMPDIR`; runs any program in that sandbox; network off unless it asks. No mode is a read-only sandbox: without an `fs.write` grant the project stays writable |
| claude-code (claude-agent-acp 0.118.1 · Claude Code 2.1.347, and 0.119.0 · Claude Code 2.1.353) | the user's `permissions.defaultMode` (`auto`: a classifier decides) | `default` ("Manual": edits and non-read-only commands ask) | reads files in the project; runs commands it classifies read-only; fetches documentation hosts it pre-approves (carried from 0.81.1: `docs.anthropic.com` asked). A read outside the project, a write, `curl`, a web search and a fetch ask. Its ask names only what changed of the call: the client judges it on every fact the call's announcements stated (kind, tool, locations, raw-input paths, diff files, command, URL, query, sandbox widening, MCP marker) together with the ask's own. Announcements only add facts, and an ask never writes them. Each raw input is held to the keys its tool is measured to send (Claude Code 2.1.347's tool input types; codex-acp's shell calls, measured), at every depth. Where a call runs (`cwd`) and a glob are context, held inside the grants but never a target: a read or write that names no file is refused, and so are a relative path (the harness may resolve it from a folder Nika does not see, after a `cd` it ran unasked) and a search that names no folder, with the guidance to give an absolute path inside the project. A fact outside the ask's kind, two kinds, tools, commands, URLs or queries for one call, a call the session no longer follows, a path from a home folder, and anything the client cannot read whole make the ask refused; its record names the facts it was judged on, never the agent's own words. Its model option names the newest model of a family by its alias (`fable`, shown `Fable 5.2`), resolved through its `_providers/models` |
| claude-code (claude-agent-acp 0.81.1 · Claude Code 2.1.280) | the user's `permissions.defaultMode` (`auto`: a classifier decides) | `default` ("Manual": edits and non-read-only commands ask) | reads files in the project; runs commands it classifies read-only; fetches documentation hosts it pre-approves. `bypassPermissions` is withheld (`_meta.claudeCode.options.allowDangerouslySkipPermissions: false`); the session loads nothing of the user's or the project's Claude configuration (below); a managed policy still applies |
| gemini-cli (0.62.0) | `default`, or `--approval-mode` / settings | `default` (legacy `session/set_mode`: its success is the only acknowledgement; gemini-cli announces a later mode change only as message text, which Nika does not read) | reads files in the workspace (its file tools refuse paths outside it); runs shell commands it judges safe reads; Google web searches |
| qwen-code · kimi-code · opencode · copilot · grok-build · antigravity | — | none measured: nothing is selected; a current mode that visibly approves on its own (`auto`, `accept`, `full`, `yolo`, `bypass` …) refuses the session | everything it does without asking |

A row is found by the adapter's `agentInfo.name` and holds the releases it was measured on as
data (`HarnessBoundary::releases`); `HarnessBoundary::for_release` answers measured, carried or
none from the reported name and `agentInfo.version`. The name is matched exactly against the
row's `agents` (`@agentclientprotocol/codex-acp` for both codex rows, and `codex-acp`, which the
older `@zed-industries/codex-acp` answers, for the 1.13.1 row; `@agentclientprotocol/claude-agent-acp`;
`gemini-cli`). A name with several rows (codex) is measured on the row whose release it reports,
else carried on its row of the same major release; a release of a major no row was measured on,
and one it cannot read or none, gets no row, never the newest row. Such a session still holds
the mode its name's measured rows share (`read-only` for codex), selected and read back or
refused before the prompt, and its witness is the unmeasured text after a sentence naming the
release; a command ask on it still leaves the sandbox (`commands_escalate` follows the name).
A name with one row carries it for a release it cannot read, or none, and for any release of
that row's major. `ServiceTierBinding::for_release` picks a speed binding by the release, then its major,
else the newest row, which only names in its refusal the release it was measured on. A
seat's handshake judgment (`HarnessAdapter::answers_as`) admits more names than its row holds,
such as `Codex`, `Claude Agent` or the deprecated `@zed-industries/claude-agent-acp`, which
answers under its own name: such a session has no row and runs unmeasured (`unmeasured_mode`: no
mode selected, a current mode that visibly approves on its own refused). Each of the three
measured rows (codex, claude-code, gemini-cli) is carried on another release of the adapter it
names. A release that does not parse as `MAJOR.MINOR.PATCH` is carried, never measured, and an
empty or blank one is no release. A carried session (a release inside the registry pin that the
row was not measured on, or no release where no handshake judgment refuses one, as on
gemini-cli) gets the same rule: the same mode selected and read back or a refusal before the
prompt, the same `asked_command_leaves_sandbox`, the same session options. Its
`SessionConfined.unasked` (the `permit_checked` `why`) is the row's text followed by
`SessionBoundary::note`, one sentence: "What the harness does without asking was measured on
{measured_on}; this session's adapter reports release `{release}`, on which it was not
measured." (with no release: "...; this session's adapter reports no release, so it was not
measured on the one it runs."). The release is repeated as at most 40 printable ASCII characters
(any other character and a backtick read as `?`, a longer one ends with `…`). The two refusals
of the mode before the prompt that the row's selection makes, the adapter not offering the mode
or not confirming it, end with the same sentence. On the two seats judged at the handshake
(codex, claude-code), a release outside the pin is refused there, the refusal keeping its pin
text and adding "; install the release its boundary was measured on, " and the row's one scoped
package with its recommended release (`@agentclientprotocol/codex-acp 2.16.1`), or the row's
`measured_on` text when it names no scoped package. gemini-cli is judged on `gemini --version`
(`probe::judge_version`), whose refusal names the pin and no release to install. The pins are
claude-agent-acp 0.23 through 0.x, codex-acp 0.16 through 2.x (2.x measured on 2.16.1 on
2026-12-17) and gemini-cli 0.37 through 0.x. `initialize` carries `clientInfo` (`name` `nika`, `version` the engine's release)
on every path: the session, the conversation and the standalone probe.

On a row with `models_through_option` (codex and claude-code), a model the task names is
selected only through the session's model option and read back: the client never falls back to
the legacy `session/set_model` (claude-agent-acp has no handler for it; codex-acp's sets the
effort together with the model and answers nothing the client can read back), so a model the
option does not list refuses before the prompt, and an offer reports it `not_offered`. The rule
is decided by the reported name and, on a conversation, which records no name, by the audited
profile it was admitted under (both profiles are option-only rows). It holds on every release
the seat accepts of an adapter whose name the row holds, `codex-acp` (the older package)
included; an adapter the seat admits under another name has no row and keeps the fallback. Every
other row keeps the fallback.

**1bis · A Claude Code agent session loads only what Nika hands it**
(`nika_harness::authoring::acp::agent_meta`). `session/new` carries, in
`_meta.claudeCode.options`, the surface the one-shot and conversation profiles already send,
without the keys that close an agent's own loop and with two environment switches of its
own. The options follow the registry row (`claude-code`) and, for a row declared under
another id, the adapter that answers `initialize` as claude-agent-acp, the name the boundary
row is found by: the session a `permit_checked` row describes is the one that was opened.

The options:

| Option | Value | What it leaves out |
|---|---|---|
| `settingSources` | `[]` | the user, project and local settings files: their permission rules (allow, ask and deny), sandbox settings, hooks and `env`; `CLAUDE.md`; the skills, agents and commands of `.claude/`; the plugins those settings enable |
| `strictMcpConfig`, `mcpServers` | `true`, `{}` | every MCP server but the ones `session/new` names: `.mcp.json`, user settings, plugins |
| `plugins`, `skills`, `agents` | `[]`, `[]`, `{}` | what a client could hand the SDK itself: none is handed (installed plugins and the skills of `.claude/` are already left out by `settingSources`) |
| `env.CLAUDE_CODE_DISABLE_AUTO_MEMORY` | `"1"` | the project's auto memory, which `settingSources` does not control |
| `env.ENABLE_CLAUDEAI_MCP_SERVERS` | `"false"` | claude.ai connectors |
| `allowDangerouslySkipPermissions` | `false` | the `bypassPermissions` mode |

Never sent to an agent session: `tools` (it keeps its built-in tools, each judged through
its permission ask), `maxTurns` and `persistSession`. claude-agent-acp 0.81.1 spreads the
client's options over its own default (`settingSources: ["user", "project", "local"]`), so
each value replaces it. It then sets `cwd`, `permissionMode` and `canUseTool` itself,
recomputes `allowDangerouslySkipPermissions` (the client's `false` holds), drops `agent`, and
merges five keys where it replaces the others: `env` (the client's entries over its own
environment), `mcpServers` (with the servers of `session/new`), `extraArgs`,
`disallowedTools` and `hooks`. Outside these options: a managed policy, the plugins built
into Claude Code and the global `~/.claude.json` are read regardless, Claude Code saves the
session's transcript, and the adapter's own settings reader still takes four values from the
settings files: `permissions.defaultMode` (replaced by the held `default`), `model`, the
model list and the default effort. The CLI no longer reads `model`, and the adapter does not
send it a model it believes the CLI already read. So when the task names no model (or names
`default`), the client selects the model the session reports through its model option
(`session/set_config_option`) and reads it back before the prompt: the recorded model is the
one the session starts on. A session that does not confirm it is refused before the prompt,
one that rejects the selection fails there with the adapter's error, and a later answer of
the session's setup (effort, service tier, mode) that reports another model is refused
before the prompt too. The task asked for no model, so a model the agent moves during the
turn stays a recorded fact, where a move of a model the task named refuses the answer under
`fallback: none`. The hold rides every session this client opens on the adapter that names
itself claude-agent-acp: an `agent:` task, an `infer:` or authoring one-shot, the compile
seat. A conversation does not record the adapter's name and holds nothing; a model option
that states no current value, and a session that states its model only through the legacy
model list, get no request. The three profiles are built from one function, so their shared
keys cannot drift.

**2 · Every permission ask, judged against `permits:`** (`nika_cap::judge_harness_ask`).
An approval may happen only when the person sees everything that decides it, so the
order is fixed: what the grants refuse, then what they admit, then the one pause.

- refused first, whatever else the ask carries → the first `reject_once` the harness
  offers, in its order (`reject_always` NEVER), else `cancelled` · `permit_checked
  deny` · the run never pauses: a command (an argv, a command in prose, a command the
  client could not read as one, an escalated command, or an `execute` that is not one
  of the harness's own MCP tool approvals), refused on plane `exec` whatever it asks
  (network access, a wider sandbox, leaving the harness's own) and told to run as a
  `nika:exec` task; an ask the client could not read whole (`unverifiable`); one the
  client refuses as asked; a wider harness sandbox; network access beside no URL a
  grant judges; a fact beyond the ask's kind (a URL or a search on a non-fetch, files
  on a fetch or a think);
- inside a grant → `allow_once` (`allow_always` NEVER · the GOOSE_MODE=auto
  anti-pattern · A-5) · `permit_checked allow`; outside it → refused, as above: a file
  the grants leave out, an ask under absent `permits:`, a fetch whose host was not
  read, a host only `*` covers, a kind the judge does not know (`switch_mode`,
  `other`, none);
- the one pause → one of the harness's own MCP tool approvals (codex-acp: an
  `execute` with no command and `_meta.is_mcp_tool_approval: true`), which carries
  nothing else, under a declared `permits:` block (an absent one is zero authority:
  refused), on plane `tools`: no grant settles it, since `permits.tools` names
  the workflow's MCP tools, not the harness's. It is the EXISTING pause (NIKA-1806 ·
  exit 4 · `--resume --answer`): the ask is left unanswered and the session ends,
  its adapter's process group killed; `--resume --answer` runs the task again in a
  new session, where the bound answer decides the first such ask, once for the task:
  the verb reports it spent (`AgentEvent::GateAnswerSpent`) and the runtime never
  hands it to an attempt `retry:` replays · `permit_checked escalate`, journaled
  before the `workflow_paused` frame although the paused task never settles; the
  human gate is never answered by the engine. A bound answer `false` refuses it as
  above. Its question is the ask's tool and kind (one of the eight kinds the judge
  knows, else a fixed phrase) and the MCP server and tool it names, each by a
  name of ASCII letters, digits, `_`, `-` and `.`, at most 64 characters, never
  shaped like a key (codex-acp names the tool only in its own question, read in
  its measured form); an approval that does not name both so (a server alone,
  a tool not read whole, the generic elicitation marker, only its tool call's
  id) is unverifiable and refused;
- the paths an ask names are anchored on the session root (root-relative inside
  it, the vocabulary `permits.fs` is authored in; absolute outside it), and each
  path's physical identity is judged too (`nika_harness::client::anchor`): the raw
  path is walked from `/`, component by component, the resolved prefix kept
  canonical; a symlink is followed through `read_link`, relative to its parent,
  a dangling one included, at most 40 hops; a missing component starts a missing
  tail; `..` pops that tail, else the canonical prefix. `out/link/../x` with
  `out/link` pointing outside lands beside the link's target and is judged there.
  A walk that cannot complete (a loop, an unreadable component), that does not
  answer within the session's idle deadline, or that is not started (a
  session's reads, below) yields a `<unresolved>` location no grant admits,
  its marker naming why: the ask is refused, never judged on the raw `..` text.
  A move's two ends ride apart from its locations (`HarnessEscalation::source`,
  `destination`), each its call's targets placed on its own, never a context
  path; the judge requires both, different, each inside the write grants, and
  refuses a move that does not name both so;
- a record names only judged facts from closed sets: the kind from the eight the
  judge knows, an argv command by its program alone (the names of the variables it
  sets first, never their values, and no program for a first word a shell reads), a
  command in prose by the fixed phrase `a command in prose` (a shell splits it by its
  own quoting, so no part of it is named), a
  fetch's host as the WHATWG parser reads it (never a userinfo), network targets as
  the hosts they reach (a domain a command allows read as a host under `https`), a
  widening as a closed summary (`network`, how many paths it opens), every class of
  fact listed: an ask naming more than 8 of one class, or one longer than 256
  characters, is refused. The toolCall title is the agent's own text and is never
  shown; an ask whose program, variable or host is shaped like a key is refused;
- the facts are read from every structured signal the measured adapters emit:
  NETWORK access (`rawInput.url`; the toolCall title
  `<protocol> network access to <host>`, which a `socks5Tcp` or `socks5Udp`
  approval carries without any URL; the request `_meta.permission.title`
  `Allow network access?` with the content text `<protocol> access to <host>`;
  a `network.enabled` additional permission), a WIDER HARNESS SANDBOX
  (`rawInput.additionalPermissions`, the `rawInput.permissions` of codex-acp's
  `request_permissions` ask, each held to its measured keys at every depth;
  claude-agent-acp's `dangerouslyDisableSandbox: true`), a command under any key one
  rides (`command`, `cmd`, `script`) and in any shape. A call's top-level keys are
  ACP v1's; a known tool asks with its one kind (another is unverifiable), and a tool
  with no measured table is unverifiable whether or not the ask carries a raw input.

**What the bridge does not cover**, stated by `nika check` as the `[harness]`
hint and in [docs/usage/harness-agents.md](../usage/harness-agents.md): whatever
the held mode lets the harness do without asking (the table); an allowed action
runs under the harness's own sandbox, not Nika's exec sandbox, so `permits.fs` and
`permits.net` do not confine it, and the connections an allowed command opens by
itself are not asks (Codex keeps sandboxed commands offline; Claude Code and
Gemini CLI commands have the host's network); what Codex does on its own (its MCP
tools marked `readOnlyHint`, its hosted web tool, its `~/.codex`, the MCP servers it
starts and the user's global `AGENTS.md` and plugins it applies, measured on
2026-10-26); on every seat but Claude Code (1bis), the harness's own permission
rules, hooks and configured MCP servers
act without Nika's judgment unless they ask; an unmeasured seat is judged on its
asks alone. `NIKA-DRIFT-001` never calls the `permits.exec` or `permits.fs` grants
of such a run dead: the bridge judges asks against them.

Negative tests: `crates/nika-acp/tests/gate_e2e.rs` and `confine_e2e.rs` (real
spawned harness), `crates/nika-harness/src/client/confine/tests.rs` (scripted
peers), `crates/nika-runtime/src/tests/harness_confinement.rs` (the journal).

## 7 · Billing honesty (P3.9)

Harness rows emit `access=harness` · `billing=included_quota|extra_usage|unknown`
· `UnpricedReason::SubscriptionQuota` — never a fabricated $0 (A-6/A-7). The
ledger law is untouched (`unmetered never trips` · `ledger.rs:190`); the
epilogue speaks the quota line only when observable.

## 7bis · Visible thinking (2026-10-09)

Silence is the transport's signal only when the agent is genuinely silent. Measured on Claude
Code ACP authoring calls (`@agentclientprotocol/claude-agent-acp` 0.81.1, effort `max`): no
thought frame ever arrived, so a call that thought for minutes wrote only its answer chunks at
the end, and a call still thinking at the silence allowance was cut with nothing but one status
and one usage frame. The adapter writes `agent_thought_chunk` only for non-empty thinking
text, and recent models default the SDK's `thinking.display` to `omitted` (signature-only
blocks whose text is empty). Codex ACP streams its reasoning unchanged.

So every Claude Code session the engine opens, the audited one-shot profile (authoring,
`infer:`) and the `agent:` seat alike, sends `_meta.claudeCode.options.thinking =
{type: adaptive, display: summarized}` with `session/new`: the adapter spreads those options
over its defaults, and the SDK maps them to `--thinking adaptive --thinking-display
summarized`. Adaptive thinking is the SDK's default for the models that support it, so this
changes what is displayed, never the model, the effort, a budget or a tool; an agent session
carries it beside the options of §6 (1bis), and its own loop and tools stay its own. A
thinking option a caller already names is kept as given. Codex and every other adapter send
no options. Thought frames stay counted, never stored as text, and the 600 s silence
allowance and the frames that re-arm it are unchanged: a thought frame shows the adapter
wrote one, not what the model is doing. claude-agent-acp 0.119.0 holds a thought and writes it
whole when it ends, with no frame before it (measured on 2026-12-22: 98 s without one frame,
where 0.118.1 wrote 925 for the same prompt), so a thought longer than the allowance is cut
there: that release is admitted and not recommended. A thinking setting of the user's own Claude
Code configuration reaches neither profile (1bis). Whether every offered Claude model accepts
adaptive thinking is to be verified live on the integrated binary.

## 7ter · Persistent conversation profile (2026-10-09)

A Session conversation led by an ACP agent runs in one persistent agent session whose only tools
are Nika's own (`nika_harness::conversation`, opened by `SpawnedHarness::converse`). It sits
beside the one-shot profile, which is unchanged.

- **Once, then per entry.** `session/new` once per conversation, one `session/prompt` per user
  entry, request ids from 101; the agent keeps the history and runs its own loop until it answers.
  The session's root is a fresh scratch directory; the adapter's process group, the scratch and
  the driver end with the `Conversation` handle.
- **Closed surface, no turn limit.** Claude Code receives the one-shot's audited options without
  `maxTurns`: `tools: []`, `mcpServers: {}`, `strictMcpConfig: true`, `settingSources: []`, no
  plugins, skills or agents, `allowDangerouslySkipPermissions: false`, `persistSession: false` and
  summarized thinking. Its only MCP server is Nika's, mounted through `session/new`'s
  `mcpServers` (HTTP: `type`, `name`, `url` and an `Authorization` bearer header). Codex mounts
  Nika's server from its own configuration (`mcp_servers.<name>`, every other configured server
  disabled, every tool feature off, read back with `codex mcp list` before the spawn: exactly one
  server enabled, Nika's), reads the bearer from the environment variable the configuration
  names (`NIKA_MCP_BEARER`, never the configuration or a command line), and keeps the `read-only`
  mode applied and read back. A user server already named like Nika's refuses the conversation.
- **Admission and transport.** Only claude-agent-acp 0.81.1 and codex-acp 1.13.1 are admitted,
  judged on `initialize` as the one-shot judges them; claude-agent-acp 0.118.1 and 0.119.0 are
  admitted too, their MCP tool asks naming Nika's server and no tool read by the call's announcement
  (`conversation::claude_update_ask`); codex-acp 2.16.1 is admitted for one-shots only, no
  conversation having been measured on it. The transport follows the agent: HTTP when
  Claude Code advertises `agentCapabilities.mcpCapabilities.http` (Codex's configuration speaks
  Streamable HTTP) and Nika offers its endpoint, else Nika's stdio bridge when offered;
  otherwise the conversation is refused after `initialize`, before any session, and nothing falls
  back to the one-shot path. The opening record names the transport chosen, what the agent
  advertised, what was offered, the server and the selection applied; never the endpoint or the
  bearer.
- **Permissions.** Nika answers every `session/request_permission` itself: `allow_once` only when
  the call names one of the offered tools on Nika's server (`mcp__<server>__<tool>`, read from
  `_meta.claudeCode.toolName` or the call's `name`, the server Claude Code names beside it
  agreeing); anything else is rejected with the first `reject_once` offered, after which the
  agent goes on without it or the harness ends the turn, as that option does (`cancelled` when
  no such option is offered). `allow_always` and remembered rejections are never chosen. Each
  decision is a turn beat and lands in the turn record (`allowed` count, `denied` tool names,
  plain words only).
- **Turns and Stop.** A turn's beats are its answer and thought text, its tool frames (now
  expected activity) and the permission decisions, ending with its record: the closed end
  (`end_turn`, `max_tokens`, `max_turn_requests`, `refusal`, `cancelled`, `other`), the Stops
  received and whether `session/cancel` went out (once per turn, however many Stops), the
  permissions, the bounds and the activity of §7bis's records. An answer beat is the agent's chunk
  as sent, but a chunk that starts a new message after the turn's text (after a `tool_call`, or
  carrying a `messageId` the current message does not) begins with the line break that sets the
  message apart, unless that text already ends with one or the chunk starts with one (`\n` or
  `\r\n`): a turn's answer beats join into its text with each message on a line of its own, by
  the rule an `agent:` task's text follows. An empty chunk, a thought and a notice start no
  message, and the first chunk of each turn gets no line break. One turn runs at a time; a prompt
  sent mid-turn is refused on its own stream. The turn's silence allowance applies while no tool
  call is open (Nika's tool time is the Session's, bounded by its Stop), and again once Stop was
  sent; between turns there is no bound. A transport failure, an unreadable line or a turn that
  outlives its allowance ends the conversation.
- **Not yet.** `session/load` is not used: a reopened conversation starts a new session and the
  Session folds its context brief into the first prompt. The stdio bridge exists as a library
  (`nika_mcp::conversation::bridge`) but no CLI starts it yet (`nika mcp --session`), so an agent
  without HTTP MCP is refused. How codex-acp 1.13.1 presents a Nika tool call (whether it asks a
  permission, and under which name) and the real Claude adapter's frames are to be confirmed by a
  live probe.

## 7quater · A seat session stops cleanly (2026-11-29)

A task's `timeout:` used to drop a seat's attempt, and with it the session and the text the agent
had written. The one-turn client (`nika_harness::drive`) now has a requested stop, distinct from
dropping its stream, a close after its last turn, and every session child leads its own process
group.

- **The stop.** `HarnessRequest::stop` carries a `HarnessStop` (`nika-kernel-ai`), a cloneable
  request with its own waker. The client serves it from just before the first `session/prompt`
  it writes until it returns, holding the guard `HarnessStop::serve` returns (`HarnessServing`,
  released on drop); a backend that ignores the field serves nothing, and its caller drops the
  stream as before. A stop the client sees before that prompt is written sends no prompt: the
  session is closed when the agent can close one, and the stream fails with the client's own
  refusal (`HarnessError::Refused`), no turn having run and nothing counted; the agent verb reads
  it, as any failure under the asked stop before a prompt showed itself, as the attempt stopped
  before its turn, never as a refusal of the seat. Once the stop is
  asked during a turn, the client:
  - writes `session/cancel` for its session, once;
  - answers every `session/request_permission` still pending, and any asked after the stop, with
    the protocol's `cancelled` outcome, never through the refusal rule of §6 (no `reject_once` is
    chosen); a decision the engine made before the stop is written as made, so the journal and
    the wire agree, and a late reply for an ask already answered is never written;
  - reads on for at most `HarnessStop::TURN_BOUND` (**5 s**) until the prompt's answer: message
    chunks join the turn's text, other client calls are refused as before;
  - sends no follow-up prompt (no schema repair), reading the stop again just before it would
    write one: a repair the agent verb sent on the lane then never goes out, the terminal beat
    carries the first turn's very outcome, and the verb counts that turn once;
  - hands back the outcome with the agent's stop reason and the text received. An agent that
    does not answer within the bound, an error answer or the end of the pipe give the text so
    far and no stop reason.

  A dropped event stream is not a stop: `Drop` cannot wait, so the session ends at once with its
  process group.
- **The close.** After the session's last turn, and only when `initialize` advertised
  `agentCapabilities.sessionCapabilities.close` as an object, the client sends `session/close` for
  its session and waits at most `HarnessStop::CLOSE_BOUND` (**2 s**) for the answer, before it hands
  over the terminal beat and before the group ends. A refused, failed or unanswered close fails
  nothing. Just before it writes the close, the client sends `HarnessEvent::SessionClosing`: an ask
  the agent sends during the close is answered `cancelled` and the agent verb journals it as one
  that came after the turn; an ask any backend hands over after that beat is never judged against
  the grants nor granted. The agent verb reads each session to its terminal beat or its end, also
  for a task settled at its first turn's end (a `schema:` met at once, a turn that ended without
  completing), so the close comes before the stream, and the group, end. That wait is the backend's
  to bound: the kernel's `HarnessEvent::TurnEnded` contract has it end the stream within
  `HarnessStop::CLOSE_BOUND` once the lane is dropped, and the verb keeps no timer of its own. Only
  an agent session is closed: a one-shot (authoring, `infer:`) is judged within its call deadline,
  which a close would spend, and its group ends once its answer is read. The conversation driver of
  §7ter and its Stop are unchanged.
- **The grace.** `HarnessStop::GRACE` is `TURN_BOUND + CLOSE_BOUND` plus one second for the
  hand-back (**8 s**): the client measures its bounds from the moment its own task sees the stop,
  the runtime from the request. The runtime gives each task's attempts one stop and asks it when
  the task's `timeout:` expires. When no seat serves a turn (every other verb, a route that is
  not a seat, a seat still opening its session), the attempt is dropped at once, as before. When
  one does, the runtime polls the same attempt for at most the grace on the run's clock, then
  drops it. The task fails with its timeout either way (`NIKA-TIMEOUT-001`, the same message,
  never retried or backed off once the stop is asked, and an attempt that starts once it is
  asked, after a backoff the timer fired in, opens no session); a stopped seat turn adds
  `partial_output` (masked) and `stop_reason` to its details, and the counts it reported to the
  record, as one unpriced call; a stop during a schema repair keeps the first turn's message
  alone, with no `stop_reason` (the repair's own failure).
  The close counts in the budget: a turn that ended before the timer fired, its session still
  closing, fails the same way, with its stop reason (`end_turn`) and its whole text. So a seat
  task stopped at its `timeout:` ends at most 8 s after it.
- **The process group.** On Unix every session child (agent, one-shot, offer reading and
  conversation) is spawned as the leader of its own process group, and the whole group is sent
  `SIGKILL` when the session ends, however it ends: its stream reaches its end, is dropped, or
  fails. The group holds everything the adapter starts unless a process moves itself to a group
  of its own. With claude-agent-acp 0.81.1 and codex-acp 1.13.1, every process a stopped session
  had started was gone after the run; those in groups of their own (Codex's shell and its MCP
  servers) ended with their parent, not by the group kill. The crate supports Unix targets.
- **What the stop does not reach.** A sibling's failure under `fail_fast`, an operator's stop and
  a pause on an MCP tool approval (§6, 2) drop the session: the group ends at once, no
  `session/cancel` or `session/close` is sent and no text is kept.
- **Measured live, and read in the adapters' source.** With claude-agent-acp 0.81.1 and
  codex-acp 1.13.1, a stopped seat's `session/cancel` was answered within the turn bound: each
  turn ended with the adapter's own `cancelled` and kept its text, and the task ended about
  0.1 s after its `timeout:`. Whether `session/close` was sent and answered is not observed: no
  trace row records it, and the tests cover it against a scripted peer only. In their source,
  codex-acp 1.13.1 answers the cancel by interrupting the Codex turn, whose completion answers
  the prompt, and the close by interrupting and unsubscribing the thread; claude-agent-acp
  0.81.1 answers the cancel by interrupting its query and settling the turn `cancelled`, and
  the close by tearing the session down. Its own 30 s floor for a wedged query is longer than
  the turn bound: the client then hands the turn back without the agent's answer
  (`unanswered`), and the group ends the query's processes, which run in it. Both advertise
  `sessionCapabilities.close: {}`. The newer releases, neither admitted nor measured, move
  neither choice in their source: codex-acp 2.12.0 also aborts its own pending permission
  requests on a cancel, and its close waits for the prompt, stops the thread's background
  terminals and unsubscribes, which "only detaches" by its own comment; claude-agent-acp
  0.112.0 keeps the 30 s floor, and its close now waits up to 5 s for the turns it cancels to
  end, longer than the close bound only when the turn outlived the turn bound, and the client
  stops waiting at the close bound.

## 7quinquies · The tool calls a seat reports (2026-11-30)

The client follows every tool call an agent session's harness reports
(`client/tool_calls.rs`): a `tool_call` update creates one, the
`tool_call_update`s that share its `toolCallId` change it, and a permission
ask whose `toolCall` names it marks it asked. Each call is sent once (but for
the exception below) as `HarnessEvent::ToolCallObserved`, a kernel
`HarnessToolCall`, when it reaches `completed` or `failed`, or when the turn
ends (completed, stopped or failed, before `TurnFailed`) with the last status
it reported. When the reader drops the stream before the turn's end, as the
verb does when an ask pauses the run, none of the open calls reaches it. What
is kept is its
kind, title, status and paths, each bounded in bytes by the kernel, the
compact-JSON sizes of its raw input and output (never the values) and its
update count; its content, the plan and the thought updates are not read, and
a `think` call's row has an empty title (the kernel's `observation`). At most
256 calls are followed at once (a new call past it sends the oldest one as it
stands), and at most 65,536 ended calls are remembered, so an update after a
call's end sends nothing, with one exception: once 65,536 ended ids are
remembered, a call that ends is not, and a later update naming it reads as a
new call and sends it a second time. The ask's reply lane carries the call's id
(`PermissionReply::about`), so the verb's decision record names it. Only an
agent session's turn path follows calls; a one-shot completion profile and a
conversation read none of this. A call the adapter never reports, such as
the processes it starts for itself, has no row: the row is the adapter's own
report. On codex-acp, the session-mode witness also says what became of the
session's title (set, refused, unanswered, or not offered by the release).

## 7sexies · What a seat says it asked its image tool (2026-12-03)

Among the calls it follows, the client reads the ones the recognizer of the
session's route takes for a call that made an image
(`client/image_requests.rs`, spec 17 §Harness image requests). The recognizers
are closed and bound to the row the spawner launched (`StartJudge::adapter`),
never to what the adapter says of itself: on `codex`, the call titled
`Image generation` and its `rawOutput.revisedPrompt` (read from codex-acp's
source, not yet measured); on `antigravity`, the call whose `rawInput` names
`TypeName: "image-generator"` and its `Prompt` (measured on 1.5.22), and the
call titled `Run generate_image`, made by the seat's agent itself in a session
opened with an agent profile, its `Prompt` and its `ImagePaths` (measured on
1.5.24). The title alone decides the match a title names, read first on
`antigravity`, and the last raw value a call reports (its raw output on
`codex`, its raw input on `antigravity`) decides its text and its references,
whatever recognizer reads it. So the client keeps, for each call it follows,
what that last value said that a request could keep, and nothing else: its
text, judged whole and bounded as a request's, whether it names the image
subagent, and the references it names. A report that carries a title alone
changes none of it. The recognizer is decided once, when the call is sent,
from its last title and that state (`HarnessImageRequest::set_recognizer`): a
call retitled away from the image tool and back keeps its text, and a later
raw value that no longer names the image subagent leaves a call not titled for
the image tool with no request; one that carries no text empties it. Each
request is sent once, as `HarnessEvent::ImageRequestObserved` (a kernel
`HarnessImageRequest`), right after its call's `ToolCallObserved`, with the
call's last status. When the text is read it is judged, whole and as the seat
sent it, against every prompt the client sent on the session (the task's and
a `schema:` repair's); an empty text is in none. Then the kernel bounds it to
32 KiB, its `…` included, and the session records at most 256 KiB of request
text: past it, a request keeps its size and records `…` alone, cut. Every
other call keeps its row alone; a session on another route, a one-shot
completion profile and a conversation keep no prompt and read no request. An image read
from Antigravity's session folder names the request
(`HarnessFolderImage::request_tool_call_id`) when the session sent exactly one;
every request is sent by then, since each turn's end sends the calls still
open.

The client reads the filesystem to judge the image tool's references (spec
17 §Session paths), one of a session's reads (below). The session directory is the `cwd` the client sent
on `session/new`, when it is absolute; under a relative one every reference
counts outside. The client keeps the references as named while the call is
open, at most the first 64, a string longer than 1,024 bytes counted instead,
and judges them when the request is sent and its record written, on a
thread of its own within the session's idle deadline: each lexically, then
each of its components below the session directory, those a later `..`
drops included, read with `symlink_metadata`. A symbolic link, or a read
that fails for any reason but the path's absence, counts the reference
outside and stops its walk. Nothing above the session directory is read,
and no reference is ever opened, read or followed. When the walk does not
answer within the deadline (a mount that never answers), no path is listed,
and every reference it was to judge counts outside, those it had judged
already included.

Every blocking read of the filesystem a session makes runs the same way
(`client/walk.rs`). The reads are of two kinds: the session folder's reads
(its listing before the first prompt, its read after the last turn), and the
walks of paths the agent names (the walk that anchors an ask's paths, the
walk that judges an image request's references). Each read runs on a named
thread of its own, never on Tokio's blocking pool, whose started tasks a
runtime waits for as it shuts down, and is awaited within the session's idle
deadline. Past it nothing waits for that thread, neither the session nor the
runtime as it shuts down, and the read counts as one that failed: the folder
read reports `unreadable`, each path of an ask gives its `<unresolved>`
location and the ask is refused, a request's references count outside.

Each kind has its own stall and its own bound. Once a read of a kind did not
answer in time, the session starts no other read of that kind: each later
one fails the same way at once, so a session waits one deadline per kind at
most, two in all, and the other kind reads on. The process runs at most 16
folder reads and 48 walks of named paths at once, those past their deadline
included; past that, a read of that kind is not started and fails the same
way. An ask's marker says why its walk was not started.

## 8 · Non-goals (P3)

- No `infer:` on a harness (P4 · capability attestation first).
- No model selection — the resolver never picks a model (A-1/A-2 · H8).
- No new workflow YAML key · no spec change · no schema edit (through P5).
- No oauth flows (P5 · xAI device-flow pilot).
- No parallel harness sessions (serial self-queue; revisit on evidence).

## 9 · Gates plan

Gate 5 mutation ≥90% on the session state machine + the permission bridge ·
Gate 6 proptest on update-stream framing (bounded reads · interleaving) ·
Gate 9 canary = the mock-agent e2e (hermetic) · Gate 10 N/A (no legacy ACP) ·
admission ceremony full (new crate).

🦋

## 7septies · The engine's image tool (2026-12-05)

`DrawServer` (`draw_server.rs`) implements the kernel's `EngineToolServer`:
one MCP server per attempt of a task that declares `images.draw:`, named
`nika_draw_` and 16 lowercase hexadecimal digits from a version 4 UUID of its
own (never the bearer's), Streamable
HTTP on `127.0.0.1` at a port the system picks, behind a bearer drawn for
each attempt (two version 4 UUIDs from the system's generator, 244 random
bits) and compared in constant time (`subtle`). It runs on a thread of its
own (`nika-draw-server`), on a current-thread runtime of its own with its IO
and time drivers on, so it serves whatever runtime its caller runs on and
every start failure is a typed `HarnessError::Session`; a failed start shuts
that runtime down without waiting. It serves at most 8 connections at once
(the next waits in the listener's backlog) and answers one request per
connection, its head read within 5 s and the whole request within 30 s, a
16 KiB head and a 256 KiB body (a chunked body is refused). The head is judged before any byte of the body is
read, in order: a path other than `/mcp` is refused `404`, a `Host` or
`Origin` other than this loopback port `403`, a missing or wrong bearer
`401`, a method other than `POST` `405`. Once a connection is answered, what its
client still sends is read and dropped for up to 2 s (at most a body's
bound), so the refusal of a request whose body fits that bound is not lost
to a reset. It serves
`initialize`, `ping`, `tools/list` (the one tool, `draw_image`, its input
schema strict: `prompt` required, `size` `WxH` with edges 16 to 8192 or
`auto`, `references` 1 to 8 strings, nothing else) and `tools/call`. A call's
references are judged as session paths on a session read thread
(`client/walk.rs`, one walk of named paths); the call then reaches the
engine on a bounded lane and waits for its answer, which goes back as image
content and one line of text,
or as a tool error stating the rule. A call the engine drops unanswered, or
one after the attempt ended, is a tool error too. Dropping the session's
calls closes its stop lane: the accept loop, every connection, the runtime
and the thread end with it. The bearer is in no rendering, error or answer.
The crate's Tokio gains `net`, and the crate gains `uuid` and `subtle`
(workspace dependencies already in the graph) for it.

An ask is about the engine's own tool (`conversation::engine_tool_ask`) exactly
when its `toolCall` carries `_meta.claudeCode.mcpServer.name` equal to the
attempt's server name and `_meta.claudeCode.toolName` equal to
`mcp__<name>__draw_image`, the two keys claude-agent-acp 0.81.1 forwards on an
ask about an MCP tool (read from its source, not measured live); any other ask,
one without both included, is the bridge's. The looser `nika_tool` still
follows the calls a session reports, to hold its idle deadline off.
On an ask about the engine's own tool (`client/mount.rs`), the client answers
`allow_once` itself and sends `HarnessEvent::EngineToolAllowed` with the ask's
call id and the tool, before the call's row; the ask never reaches the bridge,
so no `PermissionAsked` beat of any kind is sent for it. A foreign ask is
unchanged. The client mounts the server on a `claude-code` session alone
(`HarnessRuntime::serves_engine_tools`); the runtime gives every other seat
no server, so such a seat refuses a draw before the first prompt.
