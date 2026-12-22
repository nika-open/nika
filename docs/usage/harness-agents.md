# What `permits:` covers on a harness seat

An `agent:` task can run on an agent application you are signed into, a
**harness seat** (`run: { access: { via: codex, protocol: acp } }`,
`nika run --access codex`, or a seat the access plan discovers). The harness
then runs its **own** tools: its file edits, its shell, its fetches. Nika does
not execute them, so it cannot judge each one the way it judges an `exec:` task
or a `nika:*` builtin.

Nika holds the session with two levers, and `nika check` prints the result on
every such task as a `[harness]` hint (`nika explain harness`).

## What Nika enforces

**Before the prompt** (journaled as `permit_checked`, plane `agent`):

- The session works in the project the run was admitted for, never in the
  directory the Nika process happens to run from.
- Nika selects the harness's measured **asking** mode and reads it back from
  the harness's own answer (Gemini CLI only acknowledges the switch), or
  refuses to start. It never selects a mode that approves actions on its own
  (an auto-reviewer, accept-edits, full access, bypass, yolo). A mode change
  the harness reports during the turn ends the session (Gemini CLI reports one
  only as message text, which Nika does not read).
- Nika offers the harness no file or terminal methods. A harness that calls one
  anyway gets an error, never a fake success, and the refusal is journaled.
- Nika asks the harness to report a turn it could not complete as a failure
  (the `sessionFailure` extension, which codex-acp and claude-agent-acp
  implement). A rejected model or an exhausted retry limit then fails the task
  with the harness's own error, instead of returning that error as the answer.
  A failure the harness offers to retry is transient, so `retry:` may replay
  the task; one that asks you to sign in again reads as an expired sign-in;
  any other is final. None is a refusal of the access: the prompt was sent,
  and the harness reports what became of the turn. A harness without such a
  report still returns its error as text, and Nika does not read answer text
  to guess a failure. Antigravity sends no such report either: there, Nika
  reads a turn that did not run from its result ([A turn Antigravity does
  not run](#a-turn-antigravity-does-not-run)). [The code of a task that
  fails on a seat](#the-code-of-a-task-that-fails-on-a-seat) says what the
  task records.

**On every permission the harness asks** (journaled as `permit_checked`), Nika
settles what your `permits:` refuse first, then what they allow, and puts one
kind of ask alone to you:

- Inside your `permits:` grants: allowed once, never "allow always".
- Outside them, or not readable whole: refused, never paused. The harness is
  told no ("reject once", the first one-time refusal it offers, never "reject
  always") and goes on, and `permit_checked` says why. What happens next is the
  harness's: some refusal options let the agent go on without the action,
  others end the turn, which then fails `NIKA-INFER-001`. A harness that offers
  no one-time refusal is answered `cancelled`, the protocol's word for calling
  the turn off, so the turn may end there too.
- The one pause: an approval of one of the harness's own MCP tool calls, under
  a declared `permits:` block (an absent one grants nothing, so it is refused),
  which no grant settles (`permits.tools` names your workflow's MCP tools, not the
  harness's). The run pauses with a one-line question that shows the ask's tool
  and kind and the MCP server and tool it names, each by a name made of
  letters, digits, `_`, `-` and `.` (an approval that does not name both, or
  names either otherwise, is refused instead) (`NIKA-1806`). Answer with
  `nika run --resume <trace> --answer <task>=true` (or `false`). The harness is
  shut down at the pause; the resumed run starts the task again in a new
  session, and your answer decides its first such ask, once for the task: an
  attempt that `retry:` replays never reuses it.
- Paths are judged in your project's terms (`./out/**` matches the absolute path
  the harness names) and where the operating system will land: each path is
  walked from the root, component by component, through every symlink (a
  dangling one included) and every `..`. `out/link/../notes.md` with `out/link`
  pointing outside the project is judged outside, beside the link's target. A
  file the grants do not cover, an ask under no `permits:` block, and a path
  that cannot be resolved (a symlink loop, an unreadable directory) are refused.
  A move is judged at both its ends, named apart from its other paths: one
  that does not name both, or names one file as both, is refused. A relative
  path, and a search that names no folder, are refused with how to ask again
  (give an absolute path inside the project): the harness may resolve them from
  a folder Nika does not see, after a `cd` it ran without asking.
- Every command a seat asks to run in its own shell is refused, whatever else it
  asks (to leave Codex's sandbox, network access, a wider sandbox) and whatever
  `permits.exec` holds, `exec: true` included: that shell runs outside Nika's
  sandbox, and a program list cannot bound what its arguments reach.
  `permits.exec` is for workflow tasks (`nika:exec`), which run inside it, and
  `permit_checked` says to run the command as one and names what the permits
  allow instead.
- Before its first prompt, an `agent:` task on a seat is told, from the
  workflow's `permits:` alone, that its own shell runs no command, which files
  it may write, which files in the project it may read and search, which files
  outside the project it may read, and which web it may reach: the same rules
  the judge applies (a grant from a home folder, which admits nothing on a seat,
  is not told). `nika inspect` prints that text, and the session's first
  `permit_checked` record carries it word for word.
- A fetch of an http or https URL is answered by `permits.net.http` alone:
  allowed once when an entry names the URL's host exactly (read by the same
  parser `nika:fetch` connects with) and the SSRF floor admits it; refused
  otherwise. A host only `*` covers, a literal address included, is refused:
  the harness resolves it itself when it fetches, where the floor cannot hold
  it. Name the host, or bring the page into the workflow with `nika:fetch`,
  which holds the floor when it connects. A web search Claude Code runs
  through its provider reaches hosts no one names in advance, so only
  `net: { http: ["*"] }` allows it.
- A fetch whose host cannot be read (a `file:` URL, a URL with no scheme), any
  other ask for network access, and a widening of the harness's own sandbox
  are refused: no grant covers them.

## What `permits:` does not cover

What the selected mode lets the harness do **without asking** is not judged by
Nika, so `permits:` does not bound it. The tool calls the adapter reports are
recorded in the trace, asked or not ([Reading the trace](#reading-the-trace)),
but a record is not a decision:

| Seat (measured on) | Its default | Mode Nika holds | Still done without asking |
|---|---|---|---|
| `codex` (codex-acp 2.16.1, codex 0.178.0) | the mode your Codex configuration names (`agent-full-access` under `sandbox_mode = "danger-full-access"`), else `agent`: Codex's own reviewer approves | `read-only`: a read-only sandbox, every approval goes to Nika | reads any file; writes only its own `~/.codex` (generated images, session logs, state); runs any program inside its read-only sandbox, and runs its tools through a JavaScript "code mode"; calls its configured MCP tools marked `readOnlyHint: true` (not measured on this release, stated as on 1.13.1); opens pages with its hosted web tool, even under `permits: {}`, so untrusted web content reaches the model; starts every configured MCP server when the session begins; applies your global `~/.codex/AGENTS.md` and your Codex plugins. Every write asks: an edit (`apply_patch`) asks with its paths, which Nika judges against `permits.fs.write`; a command that writes, to the project or to `/tmp`, fails in the sandbox and asks to run outside it, which is refused. A write to `$TMPDIR` fails in the sandbox. Network stays off for its commands unless it asks. |
| `codex` (codex-acp 1.13.1, codex 0.156.1) | `agent`: Codex's own reviewer approves | `read-only`: every approval goes to Nika | reads any file; writes the project, `/tmp`, `$TMPDIR` and its own `~/.codex` (generated images, session logs, state); runs any program inside its own sandbox, and runs its tools through a JavaScript "code mode"; calls its configured MCP tools marked `readOnlyHint: true`, remote ones included, so a Codex MCP approval rarely reaches Nika; opens pages with its hosted web tool, even under `permits: {}`, so untrusted web content reaches the model; starts every configured MCP server when the session begins; applies your global `~/.codex/AGENTS.md` and your Codex plugins. This adapter has no read-only sandbox: **even with no `fs.write` grant, the project stays writable.** Network stays off for its commands unless it asks. |
| `claude-code` (claude-agent-acp 0.118.1, Claude Code 2.1.347, and 0.119.0, Claude Code 2.1.353) | your `permissions.defaultMode` (`auto` lets a classifier decide) | `default` ("Manual"): edits and commands ask | reads files in the project; runs commands Claude Code classifies as read-only (`ls` measured); fetches documentation hosts it pre-approves (not measured on these releases: `docs.anthropic.com` asked); applies a managed Claude Code policy when the machine has one. `bypassPermissions` is withheld, and your own Claude configuration is not loaded (see below). A read outside the project, a write, `curl`, a web search and a fetch ask. |
| `claude-code` (claude-agent-acp 0.81.1, Claude Code 2.1.280) | your `permissions.defaultMode` (`auto` lets a classifier decide) | `default` ("Manual"): edits and commands ask | reads files in the project; runs commands Claude Code classifies as read-only; fetches documentation hosts it pre-approves; applies a managed Claude Code policy when the machine has one. `bypassPermissions` is withheld, and your own Claude configuration is not loaded (see below). |
| `gemini-cli` (0.62.0) | `default`, or your `--approval-mode` / settings | `default` | reads files in the project (its file tools refuse paths outside it); runs shell commands it judges safe reads; Google web searches. |
| `qwen-code`, `kimi-code`, `opencode`, `copilot`, `grok-build`, `antigravity` | — | none: no mode is measured, so none is selected; a current mode that visibly approves on its own refuses the run | everything it does without asking. Nika judges only what it asks. |

Each measured row (`codex`, `claude-code` and `gemini-cli`) holds for the
adapter that names itself as the row's adapter in its `initialize` answer,
on the release the row names. The `codex` rows hold for an adapter that
answers `@agentclientprotocol/codex-acp`, and the 1.13.1 row also for one
that answers `codex-acp` (the older `@zed-industries/codex-acp` package,
which never had a 2.x), the `claude-code` row for
`@agentclientprotocol/claude-agent-acp` and the `gemini-cli` row for
`gemini-cli`. On another release of that same adapter that the seat still
accepts (the `codex` seat takes 0.16 through every 2.x release, the
`claude-code` seat 0.23 through every 0.x release, the `gemini-cli` seat
0.37 through every 0.x release), Nika applies the row of the same major
release: the `codex` seat's 2.x row for a 2.x release and its 1.x row for a
1.x release, the one row of the `claude-code` and `gemini-cli` seats for any
0.x release. It selects and reads back the same mode, refuses to start when
the adapter does not offer or keep it, and still reads a Codex command ask
as one that leaves its sandbox. A release of a major no row was measured on
gets no row, never the newest, and so does a `codex` session whose adapter
reports no release Nika can read, since its two rows differ. Its adapter's
name still keeps the hold: on a `codex` 0.x or 3.x release, or one with no
readable release, Nika selects and reads back `read-only`, the mode both
`codex` rows share, or refuses before the prompt when the adapter does not
offer or keep it, and a command ask still leaves the sandbox. What the
session states it does without asking is the unmeasured sentence, after one
naming the release no row holds, never a row's text. On the `claude-code`
and `gemini-cli` seats, a session whose adapter reports no release, or one
Nika cannot read, keeps the seat's one row. What it says changes: after the row's text, the `permit_checked`
record adds one sentence, for example "What the harness does without asking
was measured on claude-agent-acp 0.81.1; this session's adapter reports
release `0.112.0`, on which it was not measured." When the adapter does not
offer the mode or does not confirm it, the refusal before the prompt ends
with the same sentence. What the harness does without asking may differ on
that release.
`nika check` reads neither the installed adapter's name nor its release, so
its `[harness]` hint states the seat's newest row as it is, without that
sentence, whichever adapter is installed. On a seat measured on two releases
whose boundaries differ, the hint then names the newest one and says what
the older one does without asking: on the `codex` seat, `That is codex-acp
2.16.1; on codex-acp 1.13.1, also measured, …`, so a machine still on 1.13.1
is told that its project stays writable.

An adapter the seat admits under another name has no measured row and is
treated like the seats of the table's last line: no mode is selected, a
current mode that visibly approves on its own refuses the run, and Nika
judges only what it asks. On the `claude-code` seat, the deprecated
`@zed-industries/claude-agent-acp` package answers under its own name, so
its sessions run this way.

A release outside the accepted range is refused before any session. The
`codex` and `claude-code` seats judge the release the adapter reports in its
`initialize` answer, and their refusal names the accepted range and what to
install: the maintained package at the release recommended for the seat,
such as `@agentclientprotocol/codex-acp 2.16.1`; an answer that reports
no release is refused there too. The `gemini-cli` seat judges what
`gemini --version` prints: outside its range, the refusal names the range
and says that a version Nika has not read speaks a dialect it cannot judge,
with no release to install.

The `codex` seat's install lines name that same release. When Codex is
installed without its adapter, the message says
`npm i -g @agentclientprotocol/codex-acp@2.16.1`, and so does the install
pointer `nika doctor` prints for the seat. An install without a version gets
the package's latest release, which the seat runs as a carried release when
it is not 2.16.1. codex-acp 1.13.1 stays measured and admitted; its bundled
codex 0.156.1 does not list the current models (`gpt-6.3-astra` is served
from 2.16.1, whose codex is 0.178.0). The `claude-code` lines name no
release: on 2026-12-08, every release of its package is inside the seat's
range.

On the `claude-code` seat, claude-agent-acp 0.118.1, 0.119.0 and 0.81.1 are
measured, and `nika doctor` recommends 0.118.1. 0.119.0 (measured on
2026-12-22) does the same without asking and serves `agent:`, `infer:` and a
Session conversation, but it sends a thought only once it has ended. While
the model thinks, nothing reaches Nika: an `infer:` whose one thought lasts
longer than its `timeout:`, or any call silent for 300 seconds, ends there,
where 0.118.1 shows the thought as it is written and the call goes on. On
0.119.0, give an `infer:` at a high effort a longer `timeout:`. It lists the
same models as 0.118.1: neither lists Claude Opus 5.6 or Claude Sonnet 5.6.

On the `codex` and `claude-code` seats, when the adapter names itself as one
of the two rows' adapters, a model named for a run or for a Session
conversation is selected only through the session's model option and read
back, on every release of that adapter the seat accepts (on the `codex`
seat, the older `codex-acp` package included). A session that does not list
the model there refuses before the prompt, even when its older model list
names it: claude-agent-acp has no request to select from that list, and
codex-acp's sets the effort together with the model, in a request whose
answer Nika cannot read back. An adapter the seat admits under another name
keeps the older model list.

On every seat:

- An action Nika allows runs under the harness's own sandbox, not Nika's exec
  sandbox, so `permits.fs` and `permits.net` do not confine it. Nika judges the
  network access a harness asks for, not the connections an allowed command
  opens by itself: Codex keeps its sandboxed commands offline unless they ask,
  while a command Claude Code or Gemini CLI runs has the network the machine
  has.
- On every seat but `claude-code`, the harness's own configuration still
  applies: its permission rules, its hooks and the MCP servers it configures
  act without Nika's judgment unless they ask.

A `claude-code` session starts without your Claude configuration. Nika opens
it with the user, project and local settings files turned off, with no MCP
server, and with auto memory and claude.ai connectors off. So the session
loads none of these:

- what `~/.claude/settings.json`, `.claude/settings.json` and
  `.claude/settings.local.json` carry: permission rules (allow, ask and deny
  alike), sandbox settings, hooks and `env` entries;
- `CLAUDE.md` files, the project's auto memory, and the skills, agents and
  commands kept in a `.claude/` folder;
- your plugins, with their skills, agents and MCP servers;
- the MCP servers of `.mcp.json` and of your user settings, and your
  claude.ai connectors.

The agent keeps its built-in tools, judged by `permits:` through the asks
described above, and works from the task's `system:` and prompt. A task that
needs an instruction file says it in its prompt; a task that needs an MCP tool
calls it from the workflow (`invoke:` with `tool: "mcp:<server>/<tool>"`).

A rule that narrowed what Claude Code may do goes with the rest. A `deny` or
`ask` rule, or a sandbox setting, written in one of those three files no
longer applies to the session: a file such a rule kept Claude Code from
reading is read like any other file of the project, without an ask. A
restriction that must hold on this seat belongs in a managed policy, which
still applies.

Three things stay outside Nika's reach on this seat:

- A managed policy, installed on the machine or set by your organization,
  still applies, with whatever rules, hooks and servers it carries, and so
  do the plugins built into Claude Code.
- The global `~/.claude.json` is still read, and Claude Code still saves the
  session's transcript in its own configuration folder under your home
  (both move with `CLAUDE_CONFIG_DIR` when you set it).
- The adapter reads the settings files itself for four values: the mode a
  session starts in (Nika replaces it with `default`), the model of a task
  that names none, the models it offers and its default effort.

A task that names no model (or names `default`) runs on the one your Claude
settings name, or on Claude Code's default when they name none. Nika selects
that model itself before the prompt and reads it back, so the trace records
the model the session started on. A session that rejects that selection, or
does not keep the model until the prompt, ends before any prompt is sent. A
model the session moves to afterwards, during the turn, is recorded and
never refused: only a model the task names refuses the answer, under
`fallback: none`. Name a model on the task to choose it in the workflow.

A sign-in, a cloud provider switch, a proxy or a certificate bundle that
exists only in one of those settings files (an `apiKeyHelper`, or `env`
entries) is among what the session no longer loads. Sign in to Claude Code
itself, which keeps that sign-in outside those files. For a proxy or a
certificate bundle, set `HTTPS_PROXY`, `HTTP_PROXY`, `NO_PROXY` or
`NODE_EXTRA_CA_CERTS` in the environment Nika runs in: Nika hands those four
to the Claude Code seat (the three proxy names in lower case too), beside
`CLAUDE_CONFIG_DIR` and the few names every seat's process receives (`HOME`,
`PATH` and the like). It hands over no name shaped like a credential and no
cloud provider switch, so the seat runs on Claude Code's own sign-in. A
proxy address that carries a user and a password is handed over as you
wrote it.

A `codex` session does not open when it would see a project's Codex
configuration. codex-acp marks the directory of every session it opens as a
trusted project, and Codex then applies the `.codex` entry of that directory
and of each parent up to the repository root (the first directory whose
`.git` resolves; outside a repository, the directory alone): its
`config.toml`, with the MCP servers, permissions and hooks it may define, and
the rest of that folder. Nika looks for such an entry right before the
session's process would start, on every kind of session of the seat: an
`agent:` task, an ACP `infer:` turn, an authoring session, an offer listing
and a conversation. When it finds one, the session fails as a refusal that
`retry:` does not replay, and the message names each entry it found. The
task fails `NIKA-INFER-001`; an `agent:` task whose run declares its access,
and an ACP `infer:` turn always, record the class `refused` and the
diagnostic `NIKA-1805` in `error.details.access`. A `.codex` that is a link
counts as present, wherever it leads and even when it leads nowhere. Move
the entry out of the project. `nika run` opens an `agent:` task's session
in the directory it started in, so starting it in a directory outside the
repository is the other way out; the session then works in that directory.
Started in the same directory, `nika check` says it before the run, with the
`codex-project` hint, when the file it checks has an `agent:` task on this
seat. The other sessions of the seat (an ACP `infer:` turn, an authoring
session, an offer listing, a conversation) and the native `infer:` route
(`codex exec`) each work in a new directory of their own, in the temporary
directory (`TMPDIR`), readable by its owner only and removed when the call
ends: a project's entry is on their path only when `TMPDIR` lies inside
that project's repository.

- The seat is recognised in three forms: the `codex` row, a command whose
  file is named `codex-acp`, or a row that declares one of the names
  codex-acp reports at `initialize`.
- Your own Codex home (`CODEX_HOME`, or `~/.codex` when it is unset) is your
  user configuration, which applies to every session anyway: a session
  rooted in the directory that holds it is not refused for it, also when
  that directory is reached through a link, or when your home is itself a
  link into a checkout (a session in that checkout opens). A project's
  `.codex` that is a link to your home still counts. A home that is not
  an absolute path (a relative `CODEX_HOME` or `HOME`) exempts nothing.
- A scratch directory that Nika creates for a one-shot session or a
  conversation is judged like any directory; with the default temporary
  directory, no repository root sits above it.
- Nika finds the repository root by `.git`. A `.git` that does not resolve
  (a link that leads nowhere) does not end the walk: it goes on to the first
  `.git` that resolves or, when none does, to the outermost directory that
  holds one. A `project_root_markers` setting in your Codex configuration is
  not read.
- An entry that cannot be looked at (in a directory Nika may not search,
  for instance) counts too, named with the reason. A session directory
  named with `..` is refused, since the directories Codex would read cannot
  be judged from it (a temporary directory takes its name from `TMPDIR`);
  `.` parts are dropped.

The `initialize` probe that reads an adapter's name and release is not a
session: it starts in Nika's own directory and ends before any session
exists, so it is not looked at.

codex-acp also makes model calls of its own that are not in the run's
token counts or cost, and that it does not report as tool calls, so the trace
has no row for them:

- **The session title.** codex-acp 1.13.1, the release this seat is measured
  on, names each new session itself. After the session's first completed
  turn, it sends the text of that first prompt to a second model of the same
  Codex account (`gpt-5.6-luna` in that release), in a separate temporary
  thread. That thread starts without the seat's profile, on your own Codex
  configuration, in the session's directory. This release offers a client
  no way to set a title, so Nika cannot prevent that call; an `agent:` task
  on it says so once per session, in the `why` of its session-mode
  `permit_checked` row ([Reading the trace](#reading-the-trace)). The seat
  admits codex-acp 0.16 to 2.x for `agent:` tasks, exactly 1.13.1 or 2.16.1
  for ACP `infer:` turns and authoring, and exactly 1.13.1 for
  conversations (no conversation was measured on 2.16.1); the other
  releases in that range were not read for this.
- A release that lets a client set the title (`sessionCapabilities.title` in
  its `initialize` answer; codex-acp 2.12.0 and 2.16.1 do) receives
  `session/set_title` from Nika on the `codex` seat right after
  `session/new`, before any selection and before the first prompt. Every kind of session is titled but an offer listing, which gets
  no title. The title names the kind of session (`Nika agent`, `Nika infer`,
  `Nika authoring` or `Nika conversation`): never the prompt, the system
  text or a value. Nika waits for the answer up to the `initialize`
  deadline (30 seconds by default), or half the session's frame bound when
  that is shorter, and the session goes on whatever comes: an answer that
  arrives after the wait, a result or an error, is passed over. A
  conversation's opening record says what the adapter did (`title_call`:
  `accepted`; `refused` for an error answer; `unanswered` when no answer
  came in that time); an `agent:` task says the same in the `why` of its
  session-mode `permit_checked` row, and the other session kinds record
  nothing. By
  2.12.0's documentation, an accepted title stops the adapter's own title
  writes. The same documentation says Codex may refuse to title a session
  that has no first message yet: the record then says `refused`, and the
  adapter may still name the session from its first prompt. Neither was
  observed on a live seat. No other seat receives a title call, and neither
  does an adapter that does not advertise the capability.
- **Prompt suggestions.** Every session on the `codex` seat starts its
  adapter with `CODEX_ACP_PROMPT_SUGGESTIONS=false`. codex-acp 2.12.0 reads
  it to turn off the follow-up prompts it would otherwise generate with a
  further model call for a client that declares JetBrains' AIR extension,
  as Nika's `agent:`, `infer:` and authoring sessions do to receive typed
  turn failures. 1.13.1 does not read it and makes no such call. No other seat
  receives it.

What changed between codex-acp 1.x and 2.x, as the seat reads it. 2.x is a
rewrite over Codex's app server that still speaks ACP v1 and answers the
same `agentInfo.name`. Measured on 2.16.1 (codex 0.178.0) on 2026-12-17:

- **Its modes.** `read-only` is a read-only sandbox (on 1.13.1 it was a
  workspace sandbox), and a `workspace-write` mode joins `agent` and
  `agent-full-access`. A session starts in the mode your Codex configuration
  names. Nika still selects and reads back `read-only` before the prompt.
- **Its asks.** A permission ask carries no `kind`, and its title and reason
  ride under `_meta.jetbrains.air.permission`. Nika reads both places. On
  2.16.1, an ask that names no kind takes the kind its call was announced
  with (an ACP ask is an update of that call): a command ask still asks to
  leave the sandbox, and an edit ask is judged against `permits.fs.write`.
  A call announced as a thought (`think`, the one kind that needs no grant)
  passes no kind on: an ask to act is never read as a thought. From any
  other release or adapter, an ask that names no kind is judged as one:
  Nika cannot verify it, so it is refused.
- **Its images.** An `Image generation` call carries no `rawOutput`: its one
  image block (`data`, `mimeType`, and a `uri` naming Codex's own copy) is
  the image, and its `completed` status confirms it, on a 2.x release only.
  On 1.13.1 a completed call with no `rawOutput` confirms nothing and is
  refused. The image request's
  text, the revised prompt, is read from the call's text content, after the
  words `Revised prompt: `.
- **Its model, effort and speed.** The model option lists the account's
  current models (`gpt-6.3-astra` included), the effort is its own
  `reasoning_effort` option (`low` to `max`, `ultra`, and `persistent` on
  `gpt-6.3-astra`), and the speed is `fast-mode` under the category `speed`
  (`off`, `fast`, and `ultrafast` when the plan has it).
- **A spent quota.** It answers the prompt with ACP's `-32003`, naming the
  instant the quota comes back. Nika records it as on 1.13.1: a failed turn
  on a limit, `quota` with `resets_at` (in UTC) when the answer named it.
  The account's allowance itself (`quota/status`) is not read.

If a task must not write anything, or must not read outside the project, do
not rely on `permits:` alone on a harness seat: run it on an API or local model
(the native agent loop judges every tool call), or in a container or a
throwaway checkout.

## The code of a task that fails on a seat

A task that fails on a seat fails `NIKA-INFER-001`, on `agent:` and on
`infer:`, whether the workflow declares `run.access` or the seat was pinned at
launch. So does a task whose model is known only as it runs, when the seat
cannot run it then. It is the code `retry.on_codes` and `on_error.on_codes`
can name. A seat failure never gives a task the number `NIKA-1803`,
`NIKA-1804` or `NIKA-1805` as its code: they are diagnostics, which
`nika explain` describes. (A run refused before its first task is another
matter: it has no task, and its refusal carries the number itself. A task
that calls a child workflow refused that way fails with the child's
number.)

The task's record says which failure it was, at `error.details.access`, for
these failures:

- on `agent:` under a declared `run.access` or `run.reasoning`, every failure
  of the seat itself;
- on `infer:` under a declared `run.access.protocol: acp`, every failure of
  the seat's one-shot;
- on `infer:` over a seat's direct command, declared or pinned at launch,
  only a seat check that did not answer in time (`session`), and a typed
  answer Claude Code did not finish in the turns of its call (`turn_failed`,
  category `limit`; the message names the turn limit);
- under a declared `run.access` or `run.reasoning`, a task whose model is
  known only as it runs, when the seat cannot run it then (`unavailable`).

Every other failure carries no `details.access`, seat failures included: an
`agent:` seat failure without a declaration, and an `infer:` seat whose
direct command does not meet the task's grade or failed.

| Key | Value |
|---|---|
| `class` | `unavailable` (the adapter is absent, or the application refused the account: its sign-in is gone, or its plan or client is not served) · `session` (the session died, or a probe did not answer in time) · `refused` (the harness refused the request) · `selection` (the session does not offer, or did not confirm, the model, effort or tier the file asks for) · `turn_failed` (the harness served the turn and reported it as failed, or, on Antigravity, ended it as finished without running it) |
| `diagnostic` | `NIKA-1803`, `NIKA-1804` or `NIKA-1805` |
| `category` | on `turn_failed`: the harness's own word, `limit`, `request`, `service` or `access`; `unknown` for any other, and for a turn Antigravity did not run |
| `retry_offered` | on `turn_failed`: whether the harness offered to retry the turn; always true for a typed answer out of turns on a direct command, which asked for no tool. This is what makes the failure transient |
| `limit` | on a `limit` category only: `quota` (a spent usage quota, read on the Codex seat), `rate` (a rate limit, read on the Codex seat) or `unattributed` |
| `resets_at` | with `limit: quota` or `rate`, when the seat dated the reset: the instant the quota comes back or the rate limit lifts, RFC 3339 in UTC |
| `reset_zone` | with `resets_at`: the time zone the seat's wall-clock time was read in, an IANA name (`localtime` when the system names none) |

- A limit the harness reports does not say which limit it was. A turn limit,
  an exhausted quota or budget, a full context and a retry limit all arrive
  under the category `limit`, and the title beside it is the harness's
  prose, which Nika does not parse to find the cause. The message says so
  and quotes the title: `the harness reported a limit it reached and does not
  say which (turns, budget, context or retries); its report: "…"`. It never
  says the access was refused, and never names `max_turns` as the cause.
- A codex-acp 2.x seat that answers the prompt with ACP's quota error
  (`-32003`; 2.16.1 does on a spent usage quota, API-key budget, project or
  organization budget) leaves `limit: quota`, with `resets_at` when the
  error names the instant the quota comes back (its `resetsAt`, recorded in
  UTC, `reset_zone` `UTC`), and the message `the harness reported its usage
  quota is spent until <instant>; its report: "…"`. codex-acp 2.16.1 names
  that instant only once it has read the account's allowance: on a session
  that has not, its answer names none (observed on a live spent weekly
  quota, 2026-12-19), and Nika dates `resets_at` from Codex's own sentence
  instead (`… or try again at Dec 23rd, 2026 9:49 PM.`), read as the
  1.13.1 sentence below is: in the machine's time zone, which `reset_zone`
  names. From any other adapter
  or release, `-32003` is a refusal like any other code.
- codex-acp 1.13.1, the release the Codex seat was first measured on, is the
  other exception: a `limit` it reports as an `error` that offers no action is
  its spent usage quota, and nothing else. The record reads
  `limit: quota`, and the message `the harness reported its usage quota is
  spent until <instant>; its report: "…"`. Codex's own sentence ends with
  `try again at` and a time, which Nika reads to date `resets_at`:
  - Codex writes that time to the minute, so the quota can come back up to a
    minute after `resets_at`.
  - It writes it in the machine's time zone, so Nika reads it in the zone
    `/etc/localtime` names, never in a `TZ` Nika itself runs with.
  - A time with no date falls on the day the failure is read: a failure
    written just before local midnight and read just after dates its reset a
    day late.
  - A time a daylight-saving change repeats reads as the earlier of the two.
    One it skips, which Codex writes only from zone data that differs from
    the system's, reads with the offset in force before the change.
  - A sentence with no time (`Try again later.`) leaves `limit: quota`
    without `resets_at`.

  The task's code stays `NIKA-INFER-001` and the failure stays permanent.
- On the Codex seat (codex-acp 1.13.1 and 2.16.1), a `limit` the harness
  reports as an `error` that offers exactly `retry` is a rate limit: an HTTP
  429 Codex's own retries did not outlast (its report reads `exceeded retry
  limit, last status: 429 Too Many Requests`). The record reads `limit: rate`
  and the message `the harness reported a rate limit its own retries did not
  outlast, …`, never « does not say which ». Its reset is the time its title
  dates, else the reset the seat's own account snapshot (codex-acp 2.16.1
  sends it as `quota/status_update`) names for the spent allowance of the
  session's own model, else unknown. That allowance is the one codex-acp
  binds the model to: the pool named after the model, else the plan's
  `codex` pool. It comes back once each of its spent meters has, so the
  reset is the latest of theirs. Another model's spent pool, or the shared
  credits, never date it: when the model's own pool is not spent, or the
  session's model is unknown, the reset is unknown and the retry waits its
  own backoff.
- A retry after a seat limit is never blind. For `limit: rate` or
  `limit: quota`, the retry waits at least `backoff_ms` (full jitter never
  draws under it), and until the limit lifts when `resets_at` names when. A
  limit that lifts later than `backoff_max_ms` from now is not retried, and
  the message ends with `not retried: the seat's limit lifts at <instant>,
  later than the retry's longest wait (backoff_max_ms <n>)`.
- A plain `retry:` replays only a transient failure: the `session` class,
  and a `turn_failed` whose `retry_offered` is true.
- `retry.on_codes: [NIKA-INFER-001]` replays every class, a lost sign-in or
  a refused selection included, which no retry heals: each attempt fails the
  same way until `max_attempts`. This is also what the same list does on a
  seat pinned at launch and on an API model. A list cannot select by class.
  To act on one class, read `error.details.access.class` in a task that
  follows the failure (`on_error:`).
- In the trace, the failed task's frame keeps `access` and `access_id` (the
  seat the plan chose). It carries `access_refused`, with the `class` beside
  the seat and its words, for the classes `unavailable`, `session` (a session
  that died during the turn included), `refused` and `selection`, and for a
  `turn_failed` whose category is `access`; never for another failed turn. A
  task whose model is known only as it runs, when no seat can run it then,
  records the class `unavailable` without the row. Of the failures whose
  record names no class, an `infer:` seat whose direct command does not meet
  the task's grade or failed carries the row without a `class`; an `agent:`
  seat failure without a declaration carries none.
- A task a seat completed records the adapter its session ran on, in
  `access_adapter` beside `access` and `access_id`: `schema`
  (`nika/access-adapter@1`), then `name` and `version` as the application
  named itself when it answered `initialize` (`agentInfo`), each at most
  256 bytes (a longer one cut on a character and ending in `…`), and
  `null` for a member its answer did not carry. The key is absent when no
  answer to `initialize` was read, and on a failed task; an `agent:` task's
  `agent_session_opened` frame carries the same record once its session
  opened.
- The run's closing lines suggest a seat to pin only where a pin can change
  the outcome. They do not for a failed task whose record's class is
  `turn_failed` (a seat already ran it), nor for a seat failure when the file
  names its seat with `run.access.via` (another seat is refused by that
  declaration, and the same one changes nothing). A seat that was absent or
  signed out served nothing: its failure keeps the suggestion otherwise.

## Limits a task declares on a seat

A seat runs its own agent loop, so Nika sends a limit the task declares only
where the seat takes it as a session option. Nika never runs the task as if
the limit were not written: it sends the limit, or the run refuses the task
before anything is sent (`NIKA-465`, the field named), and `nika check` names
the same task as a blocker.

| Field | `claude-code` | Every other seat |
|---|---|---|
| `max_turns` | sent as the session's `maxTurns` | refused |
| `temperature` | refused | refused |
| `tools:` | refused | refused |

- On the `claude-code` seat, Nika sends `max_turns` with the session's other
  options when the session opens, as `maxTurns` (an option a client may set,
  as read in the source of claude-agent-acp 0.81.1). Claude Code counts the
  turns, not Nika.
- Measured on a live seat with claude-agent-acp 0.81.1 on 27 November 2026,
  in a workflow that declares `run.access`: limits of 1 and 2 stopped a task
  that needed three model requests, and a limit of 8 let it complete. The
  session reported each stopped turn as failed, in its own words
  (`Reached maximum number of turns (N)`, N being the limit sent), under the
  category `limit`. Not measured: a seat reached without a declared
  `run.access`, whether the count is per prompt or per session, any other
  release, and the deprecated package the seat still admits.
- A first turn that stops at the limit gets no schema repair prompt, and
  fails `NIKA-INFER-001`, whether or not the workflow declares `run.access`:
  - as a turn the application reports as failed (the case measured): a
    limit it does not attribute, its report quoted. Under a declared
    `run.access` the record holds `class: turn_failed`, `category: limit`
    and `limit: unattributed`;
  - with the stop reason `max_turn_requests`, a shape Nika handles but did
    not observe on a live seat: the one signal that names a turn limit, in
    its own words.

  A repair, when one is sent, is a second prompt of the same session under
  the same options; how Claude Code counts it against the limit is its own.
- The native agent loop fails an exhausted `max_turns` with
  `NIKA-AGENT-001`; a seat never does. On a seat a stop at the limit is
  `NIKA-INFER-001`, as above, because the application reports its turn limit
  and its budget limit in the same shape, and gives its retry limit the same
  stop reason: the stop does not say which limit was reached. A
  `retry.on_codes` or `on_error.on_codes` list written for `NIKA-AGENT-001`
  does not match a seat's stop; one that names `NIKA-INFER-001` does, with
  or without a declared `run.access`, and matches every other failure of the
  seat too.
- A task without `max_turns` sends no limit, and the session keeps Claude
  Code's own loop. The default of 10 turns is the native agent loop's, never
  a seat's.
- The limit follows the seat's id, not the name the adapter reports. On the
  `claude-code` seat it is sent to whichever adapter that seat started,
  including an older one the seat still admits (the deprecated
  `@zed-industries/claude-agent-acp`), whose source Nika has not read. An
  adapter you declare under another id is refused `max_turns`, even when it
  answers as Claude Code.
- Nika sends no seat a sampling temperature: drop `temperature:` or run the
  task on an API or local model.
- `max_tokens_total` is judged from the counts the application reports (see
  below); a seat that reports none leaves it unjudged
  (`token_ceiling: unjudged`).

A task's `timeout:` stops a seat's turn rather than dropping it. When the
timer fires, Nika sends the session one `session/cancel`, answers each
permission request still open with the protocol's `cancelled`, sends no
schema repair, and reads on for up to 5 seconds while the application ends
its turn. Then it closes the session if the application offers
`session/close`, waiting up to 2 seconds, and ends the session's process
group. The task still fails with its timeout (`NIKA-TIMEOUT-001`, never
retried), and its error keeps the text the turn had written, masked like
any other output, as `partial_output`, with the application's
`stop_reason` (`unanswered` when it did not end the turn in time). During
a schema repair, `partial_output` is the first answer and the error has no
`stop_reason`: it is the repair's own failure, which keeps that answer.
The close counts in the budget: a turn that ended just before the timeout,
whose session was still closing when the timer fired, fails with its
timeout too, and its whole answer is its `partial_output`. A seat task
therefore ends at most 8 seconds after its `timeout:`. Under `images:`,
the timeout also names at `images` each image the task had received, with
its `sha256`, `mime_type`, `size_bytes` and the `blob` of `.nika/blobs`
that holds its bytes: nothing is written at `save:`. A sibling's failure
under `fail_fast`, an operator's stop and a pause on a permission drop the
session at once and keep no text. A permission the application asks once
its session is closing, after the task's last turn, is never granted,
whatever the workflow's `permits:` allow.

The process group holds everything the application starts, unless a
process moves itself to a group of its own. With claude-agent-acp 0.81.1
and codex-acp 1.13.1, every process a stopped session had started was gone
after the run; those in groups of their own, such as Codex's shell and its
MCP servers, ended with their parent rather than with the group.

## Images and structured answers on a seat

An application such as Codex can generate images during an `agent:` turn.
Declare `images:` on the task to use them in the workflow:

```yaml
banner:
  agent:
    prompt: "Draw a 16:9 release banner, no text"
    images:
      save: ./out/release/banner.png   # optional
halftone:
  with:
    banner: ${{ tasks.banner.output.images[0].path }}
  invoke:
    tool: nika:image_fx
    args: { input: "${{ with.banner }}", out: ./out/release/banner-halftone.png, ops: [{ halftone: {} }] }
```

- `.output` becomes `{ message, images }`. `message` holds what `.output`
  would hold without `images:`. Each image carries `index` (from 0), `path`,
  `sha256`, `size_bytes`, `mime_type`, `width` and `height`.
- Only the bytes the application sent on **this task's own session** count.
  The application also reports a path where it kept a copy (Codex: a folder
  under `~/.codex/generated_images` that every session on the machine
  shares). Nika never opens that path and never lists it as an image, so a
  task cannot pick up another session's image. Do not ask the application to
  copy its image into the project; declare `save:` instead.
- With `save:`, Nika writes the received bytes at that path through
  `nika:write`, inside `permits.fs.write` (`NIKA-SEC-004` outside it). A
  second image lands at `banner-2.png`, a third at `banner-3.png`, up to four.
  A session that delivers a fifth image fails `NIKA-AGENT-007` before any file
  is written, on every seat; without `save:`, every image the session
  delivered is listed. Every path is judged before any file is written:
  `nika check` judges all four for a literal path (grant the directory,
  `./out/release/**`, or the four files `--infer-permits` lists), and the run
  judges the received ones before the first write. The written file has the
  digest of the received bytes. A task whose session delivered no image fails
  `NIKA-AGENT-007` instead of succeeding with no file. Its `partial_output`
  keeps the turn's whole text, every message on a line of its own, when the
  turn held several messages; otherwise its one message, or under `schema:`
  the object validated in it.
- A save is a write: two tasks that can run at the same time and save on one
  path, a `for_each` task that saves one path, or a save beside a
  `nika:write` of one of its files are refused (`NIKA-SEC-012`), like two
  `nika:write` tasks. Order them with `after:` or give each its own path.
- Each image's `mime_type` is read from its bytes, never from the type the
  application declared or a file's name. Under `save:`, the extension of the
  path names a type: `.png` a PNG, `.jpg` or `.jpeg` a JPEG, `.gif` a GIF and
  `.webp` a WebP, in any letter case. An image of another type fails
  `NIKA-INFER-006` before any file is written: a JPEG under `banner.png` is
  refused, so name the file `banner.jpg`. Nika never converts the bytes. A
  path with another extension, or none, names no type and is written as
  received. A delivery of a fifth image fails before the types are judged.
- Nika recognises the image tool of Codex, and reads the images Antigravity
  writes in its session's own folder ([Images on the Antigravity
  seat](#images-on-the-antigravity-seat)). On another application, `images:
  { save: }` receives nothing and fails `NIKA-AGENT-007`.
- `images:` belongs to a task on a seat. On an API or local model, `nika
  check` names it as a blocker and the run refuses it (`NIKA-465`): the
  engine's own loop gets its images from `nika:image_generate`.

The output of an `agent:` task on a seat is the turn's last message. A tool
call always starts a new message, and so does a chunk whose `messageId`
differs from the current message's, or a chunk with an id after chunks
without one; a chunk without an id stays in the current message, and the
chunks of one message are joined with nothing between them. An agent that
says `before`, writes a file, then says `after: written` gives the output
`after: written`. A blank last message is passed over for the last one that
is not blank, and a turn whose messages are all blank gives its whole text.
When the turn held several messages, the trace keeps its whole text beside
the value (`seat_transcript`, its first 64 KiB, cut after the run's secrets
in it are masked), each message on a line of its own: Nika places a line
break before a message unless the text before it already ends with one or
the message starts with one, so the example's whole text is `before` and
`after: written` on two lines. A turn of one message keeps no
`seat_transcript`. One turn may hold 4 MiB of text, those line breaks
included. Of a completed task's turn, a later task reads only the output
(`tasks.<id>.output`, `message` under `images:`); the earlier messages are
in the trace, at the task's `seat_transcript`. An agent whose earlier
messages hold what a later task needs must say it again in its last
message. A failed task a later task may read (`on_error:`) keeps the whole
text at `tasks.<id>.error.details.partial_output`, every message on a line
of its own, whenever the failure keeps the text received; a turn of one
message keeps that message there, or, for `NIKA-AGENT-007` under
`schema:`, the object validated in it.

The run masks each of its secrets in the turn's whole text also where a
line break stands inside it, as when an agent said a secret across two
messages, wherever the masked text goes: the `seat_transcript`, a failed
record's `partial_output` and the trace. The output of a task without
`schema:` is the last message alone, so it can begin with the end of a
secret the agent began in an earlier message: that end is masked in the
trace and in the outputs the run returns. A later task of the same workflow
receives the output as the agent gave it. An output made from it (a later
task's answer) keeps that end.

A turn ends the task only when the application says it finished
(`end_turn`). A turn cut at the model's output limit (`max_tokens`) fails
`NIKA-AGENT-006`. A refusal (`refusal`), the limit of model requests for the
turn (`max_turn_requests`: the task's `max_turns` when it was sent to the
`claude-code` seat, otherwise the application's own), a cancelled turn
(`cancelled`)
and a stop word Nika does not know fail `NIKA-INFER-001` with the reason
named. A turn ends `cancelled` when the application called it off, on its own
or after a refusal whose option ends the turn, or when it stopped on a request
Nika could only cancel because the application offered no way to refuse it
and go on; the task does not complete. Either way the text received, every
message of the turn on a line of its own, is kept at `partial_output`,
masked like every failed record, and the failure records what the
application reported about the turn, as the paragraph on failed tasks below
says. An ACP answer must name its stop reason: one that names none is
malformed and fails. A seat backend that reports no stop reasons at all
completes the task as before.

The task records what the application reported about the turn. The token
counts of its answer to the prompt ride as `tokens`, `tokens_in` and
`tokens_out`, with `usage_source: adapter_prompt_result`. `tokens` is the
completion count, as on an `infer:` task, so it equals `tokens_out`. An answer
that carries none (Codex sends `usage: null` on a turn that failed) leaves
`tokens` unknown and says `usage_source: unreported`, never 0. The context occupancy of its latest
`usage_update` rides as `context_used` and `context_size`. Claude's session
cost rides as `cost_estimate`: the application's own estimate, cumulative for
the session, with its currency and `billed: false`. Nika keeps a cost only
when its currency is three capital letters (`USD`) and its amount a finite
number of zero or more; any other cost is dropped, and the record shows none.
It is never `cost_usd`, no cost ceiling reads it, and an update that omits it
clears it. Counts too large to add up, in one turn or
across a turn and its repair, are recorded as unknown, never as a capped
number: the record then says `usage_source: unreported`, although the
application sent them. The model Claude reports having answered with is the
task's `model_reported` (source `adapter_usage_update`) and the selection
receipt's `responder`, beside the model the session confirmed. Under
`fallback: none`, only a reported model that is demonstrably another one
(another model line, version or release date) than the model the task named
refuses the answer (the `selection` class), as a model the application moved
during the turn does; a spelling Nika cannot place is only recorded, and a
task that named no model is never refused for a model that moved during the
turn. The counts are the application's word: Nika does not verify them, and
a subscription seat stays unpriced.

An `infer:` task on a seat over ACP records the counts its answers to the
prompt reported the same way: `tokens`, `tokens_in`, `tokens_out`,
`tokens_cache_read` and `tokens_reasoning` when reported, summed over a
schema repair's turns, with `usage_source: adapter_prompt_result`, and the
run's end card counts them. A seat that reported none records
`usage_source: unreported` and no `tokens`, and so does a task one of whose
turns (the first, or a repair) reported none: a sum that leaves out a turn
is never recorded as the adapter's report. A task whose `schema:` never
validated keeps on its failure the counts its turns reported, unpriced
(`cost_unpriced: subscription_quota`). Both measured Codex releases
(codex-acp 1.13.1 and 2.16.1) report them.

A task that fails after its prompt went out asked the seat on your
subscription, and its cost is unknown: the application may have failed
before its model answered. The run counts the call unpriced
(`cost_unpriced: subscription_quota`, and `access: harness` with
`billing: unknown` when the workflow declares no `run.access`), so the run's
report reads `unpriced (1 call)`, never `unmetered`. The failure records
what the application reported: the counts of its answer to the prompt as
`tokens_in`, `tokens_out`, `tokens_cache_read`, `tokens_cache_write` and
`tokens_reasoning` when reported (a failed record has no `tokens`),
`usage_source`, the stop reason it named, the context, the estimate and
`model_reported`. Claude Code sends its counts with the failure it reports
at its turn limit; a turn that reported none (an error answer, an
application that exited) records `usage_source: unreported` and no counts,
unknown rather than 0. A failed repair counts both prompts it reported as
one call. A task refused before any prompt went out counts no call. When
the application asks you to log in again (a lost sign-in), the rule is: a
lost sign-in counts no call unless the seat reported output with it; then
it keeps its counts and counts one call. A lost sign-in that reports a few
input tokens and no output counts no call. When a `schema:` repair's second
prompt meets a lost sign-in, the first prompt was answered: the failure
keeps that prompt's counts, with the second's when they show output, and
the run counts one call. A task cut by its `timeout:` counts the call of
its stopped turn the same way, with the counts the application reported
for it; when the timer fires before a schema repair reaches the
application, the first answer is that call, counted once, and when it
fires before the first prompt is written, no prompt is sent and no call is
counted. A task paused at the permission gate counts the call of the turn
that asked, with no counts: the `workflow_paused` frame carries it
(`unpriced_calls: 1`), and no surface reads the paused run as `unmetered`.
Each says it in its own words: the report `nika run` prints reads
`unpriced (1 call)`, and `nika trace outputs` ends its totals with
`≥ $0.00 (1 unpriced)`. The attempt that runs after your answer is a new
turn, counted by the resumed run: one call on each side of the gate, which
the result a conversational session shows adds up over the legs
(`cost · UNKNOWN · 2 unpriced call(s): a subscription seat draws quota, not
metered dollars · over its 2 legs, a gate split the run`). The paused task
has no frame of its own, so the paused leg's journal names no reason for
its call: read alone, that leg's cost line counts the call under the
general reason (`a route with no price table, or usage its provider did not
report (never free)`) unless another task of that leg names one, and the
seat's reason appears once a later leg's task frame names it. A task
dropped by a sibling's failure under `fail_fast` or by an operator's stop,
an item of a fan-out dropped when a sibling item pauses at its gate (the
pause counts the turn that asked), and a turn that did not come back
within the 8 seconds do not count their call yet, a known limit.

A `schema:` on such a task is validated by Nika: the prompt carries the
schema, the final message must contain a JSON value that satisfies it, and
the validated object becomes the output (`message` under `images:`). The
final message is the turn's last one, read as above, so narration before a
tool call is not parsed as the answer, and the trace keeps the whole text of
a turn of several messages (`seat_transcript`) as it does without a
`schema:`. A final
message that does not validate gets one repair prompt in the same session,
which still holds the agent's work: the prompt lists every violation and the
schema and asks for the final message only, and the trace shows it as an
`agent_nudge` with reason `schema_repair`. The repair is one more prompt on
your subscription and must fit the task's `max_tokens_total`: counts the
first turn reported at or over the ceiling refuse it (`NIKA-AGENT-002`), and
an application that reported no counts leaves the ceiling unjudged, which
the trace says (`token_ceiling: unjudged`). A repaired
message that still does not validate, a session the application closed
with its final message, or a repair turn that never answers (the
application exits, answers with an error or goes silent), fails
`NIKA-INFER-002`; the failure's `details` keep
the rejected message (`partial_output`) and its violations, each worded
without the value it judged or a key the message holds (an unexpected key
is counted against the names the schema allows, a path segment the schema
does not declare reads `*`) and at most 256 bytes long. An `on_error:`
recovery reads the whole message, its secrets masked as in every failed
task's record;
the trace keeps its first 64 KiB, cut after the run's secrets in it are
masked. A
new session never replays the work: `on_codes: [NIKA-INFER-002]` in a
`retry:` block is the way to ask for a fresh attempt.

An `infer:` task over ACP (`run.access.protocol: acp`) runs one tool-free
turn. It carries:

- `schema:`: the prompt carries the schema and Nika validates the answer. An
  answer that does not validate is never the output: Nika asks again in a
  new one-turn session that receives the earlier answer and the errors, up to
  the repair budget, then fails `NIKA-INFER-002`. Each repair is one more
  prompt on your subscription.
- `vision:` files, sent as ACP image blocks, when the application declares
  image prompts at `initialize` (codex-acp and claude-agent-acp do). An
  application that does not is refused before the session starts, and so is
  a file whose bytes do not start with a PNG, JPEG, GIF or WebP signature.
  As on an API route, a `vision:` file is a read inside `permits.fs.read`:
  `nika check` judges a literal path, and the run judges every path on its
  resolved form before the session starts (`NIKA-SEC-004` outside the
  boundary, `NIKA-AUTH-006` at check with no `permits:` block). A granted
  file that cannot be read fails with the read's own code
  (`NIKA-BUILTIN-READ-001` when no file is there, `-002` otherwise), and a
  secret in a vision entry is the `infer` leak (`NIKA-SEC-006`) unless its
  `egress:` sanctions `{ to: "infer" }`.

It cannot carry `temperature`, `max_tokens`, an enabled `thinking` budget or
a `vision:` URL (Nika does not fetch it). The run refuses those before
anything is sent (`NIKA-432`), and `nika check` names them as blockers instead
of reporting the file run-ready. On a seated task, `check` also stops
suggesting `max_tokens` or `max_tokens_total`.

A seat's direct command and its ACP adapter are two programs, each measured
on its own releases, so one can refuse an `infer:` where the other serves it.
When the direct command refuses (a `codex` release this `nika` did not
measure, for example), the refusal says what to write to ask the same seat
over ACP, if that route would admit this machine: the application is
installed, and its adapter is one of the exact releases `infer:` was measured
on (`codex-acp` 2.16.1, not 2.16.2). `nika doctor` says it on the seat's
`infer:` row by the same rule. Nika never changes route by itself.

## Asking a seat for its fast tier

A workflow can ask its seat how fast to serve, beside the model and the
effort:

```yaml
run:
  access:
    via: codex
    protocol: acp
    fallback: none
    service_tier: fast   # or: standard
  reasoning:
    effort: low
```

- `service_tier` takes two words, `standard` and `fast`. They are the
  language's words. Codex's own values (`on`, `off`, `priority`) are refused
  in the file.
- Leaving the key out is not `standard`: Nika then sends no speed selection,
  the session keeps its own tier, and the receipt records none.
- On the codex seat, Nika selects the model, the effort, the tier and the
  session mode in that order, and reads the whole selection back before the
  first prompt. On codex-acp 2.16.1, `fast` is sent as its `fast-mode: fast`
  (category `speed`), `standard` as `off`; on 1.13.1, as `fast-mode: on`
  (category `model_config`) and `off`.
- The session decides whether the selected model offers a fast tier. Codex
  lists the option only for a model that supports one. When the option is
  missing, or the read-back does not hold the value, the task fails
  `NIKA-INFER-001` before any prompt is sent, with the class `selection` in
  `error.details.access`. Nika never serves `fast` at the regular tier.
- Each binding was measured on its release, codex-acp 2.16.1 or 1.13.1, and
  is held for that release. Another release of the adapter refuses a declared
  tier until it is measured: install a measured release, or remove the key.
  On 2.16.1 a tier the plan does not offer is not listed; one selected on a
  model that does not offer it reads back `off`, which Nika refuses.
- Only an ACP session carries a tier. An API or local route, a seat with no
  measured speed control (claude-code today) and an `infer:` task outside
  `protocol: acp` are refused by `nika check` and by the run before task 1
  (`NIKA-1800`).
- A child workflow reads its own `run.access`. It does not inherit the
  parent's tier.
- A resumed run whose tier changed re-runs its `infer:` and `agent:` tasks.

What the receipt can and cannot say. Each such task's `access_selection`
gains a `service_tier` block:

```json
{
  "requested": "fast",
  "option": "fast-mode",
  "offered": ["off", "on"],
  "transmitted": "on",
  "configured": "on",
  "configured_source": "confirmed_selection",
  "turn": { "value": null, "evidence": "unknown" },
  "effective": { "value": null, "evidence": "unknown" }
}
```

`configured` is what the session reported after the selection. `turn` (the
tier carried on the turn) and `effective` (the tier that served it) read
`unknown`: no ACP answer names either. A configured `on` is not proof that a
given turn ran on the fast tier. Two things outside Nika's sight decide it:

- Codex applies a tier only while its own `fast_mode` feature is enabled
  (it is by default). Check it on the seat with `codex features list`.
- A fast tier uses more of your subscription's allowance per turn.

On a short answer the tier changes little: most of the time is session start
and time to first token. It shows on long outputs.

## Asking a seat what it offers

A run learns what its session offers on the way to its prompt, and says so
only when it refuses. `nika serve` can ask ahead, without a prompt, for a
workflow it serves:

```sh
curl -s http://127.0.0.1:8787/v1/access-offers/workflows/brief.nika \
  -H "Authorization: Bearer $(cat .nika/serve.token)"
```

`/health` lists `accessSessionOffer` when the server has this route. The
answer is a `nika/access-offer@1` document:

```json
{
  "schema": "nika/access-offer@1",
  "workflow": "workflows/brief.nika",
  "status": "read",
  "declared": { "via": "codex", "protocol": "acp", "fallback": "none", "effort": "low" },
  "prompts_sent": 0,
  "routes": [
    {
      "via": "codex", "protocol": "acp", "profile": "completion", "tasks": ["brief"],
      "status": "observed",
      "observed_at": "2026-11-10T17:00:00Z", "fresh_until": "2026-11-10T17:01:00Z",
      "adapter": { "name": "@agentclientprotocol/codex-acp", "version": "1.13.1" },
      "model": { "requested": "openai/gpt-5.5", "status": "confirmed", "current": "gpt-5.5",
                 "offered": ["gpt-5.4", "gpt-5.5"], "omitted": 0 },
      "effort": { "status": "offered", "option": "reasoning_effort",
                  "offered": ["low", "medium", "high"], "omitted": 0, "current": "medium" },
      "service_tier": { "status": "offered", "option": "fast-mode",
                        "offered": ["standard", "fast"], "omitted": 0, "current": "standard" }
    }
  ],
  "routes_omitted": 0
}
```

- The route is the file's. Nika asks only when the workflow declares
  `run.access.via` under `run.access.protocol: acp`. Any other workflow
  answers `"status": "not_applicable"` with the reason, and no session is
  opened. A request names a served workflow and nothing else.
- There is one row per session shape and model: `completion` for the models
  `infer:` tasks resolve to (the route's one-shot completion profile),
  `agent` for the models `agent:` tasks resolve to.
- Each session is opened as a run opens it, selects the file's model for
  that session only, lists what the session has for that model and ends. No
  effort, tier or mode is set and no prompt is sent, so an offer uses no
  turn of your subscription.
- `effort.offered` holds the exact values a run accepts on
  `run.reasoning.effort` for that model: no case folding and no alias.
  `effort.current` is what a run that declares no effort keeps on a session
  like this one. `service_tier.offered` holds the language's words
  (`standard`, `fast`), read through the adapter's measured speed option.
- A model the session does not list is `"status": "not_offered"`, with the
  models it does list in `offered`. Its efforts and tiers are then
  `unobserved`: they are never read from another model's configuration. The
  same holds for `legacy_list` (the session names the model only in its
  legacy model list) and `not_confirmed` (it answered another model). When
  the adapter names itself as the codex or claude-code row's adapter, a
  legacy list is never read: a model only it names is `not_offered`, as a
  run refuses it.
- The tiers are `unobserved`, with the reason, on an adapter or a release
  whose speed control is not measured (anything but codex-acp 2.16.1 and
  1.13.1 today).
- A session that gives no offer is a row with `"status": "unavailable"`, the
  engine's number for what a run would meet before its prompt (`NIKA-1803`
  the adapter cannot be started, ends before it answers or is outside its
  pin; `NIKA-1804` it started and did not answer in time, whichever step was
  slow, or its session died; `NIKA-1805` refused) and a reason. The wait is
  30 seconds unless `NIKA_HARNESS_PROBE_SECS` sets another, up to 600. A
  loaded machine is `NIKA-1804`: ask again. A task that meets the same failure
  records that number as its diagnostic, under the code `NIKA-INFER-001`.
- A row is an observation with a time. It is kept 60 seconds (15 when
  unavailable) and served again meanwhile, so a page that asks often opens a
  session rarely. One reading runs at a time; a ninth concurrent request
  answers `503 access_offer_busy`.

An offer authorizes nothing. A model, an effort or a tier can leave a seat
between the offer and the run: the run selects, reads back and refuses on
its own session exactly as before.

## `nika doctor --seats`

`nika serve` asks for one workflow's route. `nika doctor --seats` asks every
seat on this machine, with no workflow and no server:

```sh
nika doctor --seats              # every detected, signed-in seat
nika doctor --seats codex        # that seat alone
nika doctor --seats --json       # the nika/seat-offers@1 document
```

- It reads only the seats `nika doctor` shows as detected, in their pin and
  signed in. A seat whose sign-in check did not answer is not read.
- It opens one agent session per seat, all at once, names no model and
  ends each session before any prompt, within 30 seconds
  (`NIKA_HARNESS_PROBE_SECS` sets another wait, up to 600). No turn of your
  subscription is spent, but the application may keep the empty session in
  its own history. Plain `nika doctor` opens no session.
- Each row names the adapter and its release, the models the session lists
  with the current one marked (`current <id>` when the list does not hold
  it), then the efforts and service tiers of that current model. A list is
  bounded and says how many values it left out (`+N more`). An id that is
  not short printable ASCII is left out, and no control or format character
  from the adapter reaches the terminal or the JSON.
- The models are the adapter's own list, not every model the application
  behind it serves. When the adapter is older than the newest release this
  `nika` measured for the seat, the row is a warning whose fix names that
  release and the command that installs it, for example on codex-acp
  1.13.1: `npm i -g @agentclientprotocol/codex-acp@2.16.1`. On the `codex`
  seat the fix adds what each release serves: 2.16.1 serves `agent:` and
  `infer:`, and a Session conversation, measured only on 1.13.1, refuses on
  2.16.1 and stays on 1.13.1 until a newer release is measured for it. Plain
  `nika doctor` says the same on the seat's row, and a run whose model the
  session does not list ends its refusal with the same sentence. On the
  `claude-code` seat, an adapter older than the recommended 0.118.1 (the
  seat still accepts every release from 0.23) is told the same way to
  install 0.118.1.
- `--seats` refuses beside `--ping` and `--verbose`, and a build of `nika`
  without agent seats refuses `--seats` instead of running the plain doctor.

The `--json` document has one object per seat read, in a fixed order, not
the order the seats answer in. A seat that answered holds its lists; a seat
whose session gave no offer holds `error`, with the same engine numbers as
`nika serve` (`NIKA-1803` the adapter cannot be started, ends before it
answers or is outside its pin; `NIKA-1804` it did not answer in time, or its
session died; `NIKA-1805` refused):

```json
{
  "schema": "nika/seat-offers@1",
  "seats": [
    {
      "seat": "codex",
      "adapter": "@agentclientprotocol/codex-acp", "adapter_version": "1.13.1",
      "models": ["gpt-5.4", "gpt-5.5"], "models_omitted": 0, "current_model": "gpt-5.5",
      "effort": { "option": "reasoning_effort", "values": ["low", "medium", "high"],
                  "omitted": 0, "current": "medium" },
      "service_tier": { "option": "fast-mode", "tiers": ["standard", "fast"],
                        "current": "standard" }
    },
    {
      "seat": "copilot",
      "error": { "code": "NIKA-1804", "reason": "harness session failed: …" }
    }
  ]
}
```

The exit code follows one rule. Without a name the command exits 0, and a
seat that gave no offer is a warning row (with no ready seat, the document
holds `"seats": []`). A named seat whose session fails exits 3. The command
refuses, exit 3 and no session opened, when the named seat is unknown
(`NIKA-1802`), when it is not ready or the adapter registry does not load
(`NIKA-1803`). A refusal prints its reason on stderr, or with `--json` one
object on stdout:

```json
{ "schema": "nika/seat-offers@1",
  "error": { "code": "NIKA-1802", "reason": "no seat `nope` · the seats this binary knows: …" } }
```

What a seat offers now can change before a run, as with `nika serve`: the
run still selects, reads back and refuses on its own session.

## Notices a seat sends

A harness sometimes tells you something apart from its answer: a mode it
could not start in, a fallback it took, a configuration warning, a hook that
failed. Nika tells the harness it reads such session notices
(`clientCapabilities.session.notices`) on every session it opens for one
task or one request; a conversation kept open across turns does not say
so. A notice is never part of the task's output, of the message a `schema:`
judges or of `seat_transcript`. It splits no message and fails nothing,
whatever its severity.

An `agent:` task records its seat's notices on its terminal frame, whether it
completed, failed, was cancelled or was skipped by `on_error: skip`. A task
paused at its harness's gate never settles, so the `workflow_paused` frame
records them:

- `seat_notice_count`: at least how many notices arrived over the task's
  attempts. A turn surfaces its first 16 notices, and only the report of the
  attempt that completed the task counts those past them, so the count is a
  lower bound for an earlier attempt, a failed task, a `for_each` item and a
  recovery that waited on another task.
- `seat_notices`: the latest 32 notices, as a JSON array of
  `{"attempt", "iteration", "severity", "title", "description"}` objects in
  arrival order (`iteration`, the index of the item, only under `for_each`,
  the description only when the harness sent one). The severity is `info`,
  `warning`, `error` or `other`, the last for any other word, which is not
  kept.

Both fields are absent when no notice arrived. A task served from the cache
records none (its notices are on the frame of the run that ran it), nor does an
`on_finally` cleanup step.

The words are the harness's own, but for one thing. Claude Code puts its label
(such as `Stop says:` and a blank) before every line of a hook's message. When
every line of a notice's description that is not blank starts with the label its
title starts with, `<name> says: `, the name 1 to 80 UTF-16 units without a
colon (or with the label of the description's first line, which keeps it, when
the title has none), Nika takes the label off those lines before anything else,
and off a line that is only the label without its blank (an empty last line the
adapter trimmed). It does so for any seat's notice of that shape, not only a
hook's, so a secret on several lines of a hook's message is seen as written.
Nika keeps at most 4,096 bytes of a title and 16,384 of a description, the last
being `…`. The run then puts each on one line (control characters become spaces,
invisible characters such as direction overrides are removed), masks its secrets
in it, and only then cuts the title to 256 characters and the description to
1,000, the last being `…`. It masks every one of its secrets, as written or
JSON-escaped (serde_json's escaping), wherever it appears in a notice's words
once they are put on one line, whole, also when one secret holds or overlaps
another; from 8 bytes, in another letter case, percent-encoded or in base64; a
secret split between the title and the description at one of its blanks or line
breaks (claude-agent-acp puts the first line of a hook's text in the title and
the rest in the description); and the head, from 4 bytes, of a secret the byte
bound cut. A text the byte bound cut is one whose line ends with `…`: a text the
seat ended with its own `…` counts as cut. It does not see a head shorter than 4
bytes at that cut, a secret an adapter rewrote (in another encoding, its
markdown markers removed, wrapped inside a word), a secret another writer
escaped (`\u00e9` for `é`, an escaped `<`, `>`, `&` or `/`), a secret escaped
twice, a secret whose own lines each start with such a label (from any seat), or
a secret spread over two notices. Masking errs wide: a secret of one character
and a line break is that one character on one line, and masks that character
everywhere in notices; a title that ends with the first words of a secret is
masked when the description starts with the rest; a title that ends with `…`
lets a description that starts with the words after one of a secret's blanks be
masked as that secret's second part; and a description that is only `…` masks a
title that ends with a secret's first words, from 4 bytes.

After the task rows, the run prints each recorded notice, a skipped or paused
task's included, in the live view and in the plain summary, `warning` and
`error` in the warning colour, `info` and `other` in a quieter one. The plain
summary prints each line whole:

```text
  ⚠ ask · seat warning · Auto mode unavailable · The selected model does not support Auto mode; using Accept edits instead.
  · ask · seat info · Context compacted · Conversation compacted to fit the model's context window.
```

The live view repaints itself by counting lines, so it cuts each such line to
80 columns, the last being `…`, and a task id past 24 columns. A task prints at
most three such lines, then one saying how many more arrived and that the trace
lists at most 32, in fewer words in the live view:

```text
  · ask · at least 17 more seat notices arrived · the trace lists at most 32
  · ask · at least 17 more · the trace lists at most 32
```

The first is the plain summary's line, the second the live view's.

With ASCII output (`--ascii`, CI logs) the marks are `!` and `-`. A line that
would hold a control or invisible character, or words past those bounds, is not
printed: the display trusts no trace.

An `infer:` task over ACP, and the one-turn completions Nika's own workflow
authoring asks of a seat, read a notice apart from the answer but neither
record nor show it. A harness that cannot send notices apart, or a
conversation, gets its notices written in the answer text (claude-agent-acp
writes `**Title:** description` to a client that does not read notices), and
Nika does not try to recognise such a line, since an answer may start with
bold words.

## The Antigravity seat

`run: { access: { via: antigravity, protocol: acp } }` or `nika run --access
antigravity` runs an `agent:` task on Google Antigravity, through its own ACP
server (`agy acp`). The seat is reached by that pin alone. The model keeps
its provider's name (`gemini/<id>`), with the id as the session offers it
([Asking a seat what it offers](#asking-a-seat-what-it-offers)):
`antigravity` is a seat, not a model provider, and `nika check` refuses a
model named `antigravity/<id>`. Without the pin, a model named `gemini/…` is
never routed here: the Gemini CLI seat and the API keep that name.

- Nika accepts Antigravity 1.5 through every 1.x release (measured on
  1.5.22). An older `agy` has no `acp` subcommand and is refused before any
  session; `agy update` installs the current release.
- Measured on 1.5.22: the model and the `run.reasoning.effort` a file asks
  for are selected on the session, and the session confirms both. The effort
  levels Antigravity offers change with the model.
- The sign-in is Antigravity's own: `agy acp --login`. Antigravity has no
  local command that states it (`agy usage` asks its service), so Nika runs
  none and a check calls no service. Nika looks only for the file
  Antigravity's ACP server keeps once a sign-in method was used
  (`~/.gemini/antigravity-cli/cache/acp-auth-state.json`, written when `agy
  acp --login` ends), and never opens it. Without that file the seat reads
  as not signed in. With it, Antigravity itself says whether the sign-in
  still holds when the session opens: one that expired or was revoked fails
  the task as a lost sign-in (`class: unavailable` in the record of a
  declared access). Not measured: whether a sign-in made only inside the
  interactive application writes that file.
- No credential variable reaches the session, so the seat runs on that
  sign-in, never on an API key found in the environment. An account can be
  signed in and still not allowed to run a turn: the session opens, and its
  first turn fails as described below.
- No mode is measured on this seat, so it is a seat of the table's last line
  in [What `permits:` does not cover](#what-permits-does-not-cover): Nika
  selects no mode and judges only what Antigravity asks. Its `default` mode
  asks before edits and commands; a session whose current mode is
  `accept-edits` or `auto` is refused before the prompt.
- It is an `agent:` seat only. It has no one-shot for `infer:`, so a run
  that asks this seat for an `infer:` task is refused before its first
  task.
- When Antigravity draws, it sends no image on the session: Nika reads the
  image from the session's own folder ([Images on the Antigravity
  seat](#images-on-the-antigravity-seat)).

### Running a named agent on the Antigravity seat

An Antigravity custom agent can replace the default agent for a run.
`run.access.profile` names it:

```yaml
run:
  access:
    via: antigravity
    protocol: acp
    profile: draw
```

Nika starts Antigravity's ACP server as `agy acp --agent draw`, before the
session opens. When Antigravity finds a definition whose `name:` is `draw`,
the whole session runs that agent; when it finds none, it runs its default
agent (see below). A lean agent saves most of the default agent's tokens:
measured on 1.5.23, one short prompt took about 600 input tokens under a
custom agent and about 23,000 under the default one. Measured on Nika 0.128.0
with Antigravity 1.5.29, a draw took about 3,700 input tokens under a lean
agent and 72,000 to 96,000 under the default one (the same order on 1.5.24).
[Writing a lean agent](#writing-a-lean-agent) gives two complete definitions.

- The name is lowercase kebab-case that starts with a letter (`draw`,
  `image-brief`), a literal, and nothing else. `nika check` refuses any other
  shape, and a name never reaches the command line as an option of its own.
- With `protocol` omitted, a profile selects `acp`. Beside `protocol: api` it
  is refused at check.
- An `infer:` task cannot run beside a profile: its one-shot runs no named
  profile, so the run is refused before its first task. Put those steps in a
  child workflow that declares no profile, or make them `agent:` tasks.
- Only the Antigravity seat runs a named profile. On any other route
  (`codex`, `claude-code`, an API provider), the run is refused before its
  first task with `NIKA-1800`, naming `run.access.profile` and the name. The
  route's default agent never runs in its place.
- The agent's definition is Antigravity's own, and Nika never writes one.
  Antigravity reads it from the project's `.agents/agents/<file>.md` or
  `.agents/agents/<folder>/agent.md`. **It matches the `name:` in the file's
  header, not the file name.**
- **Antigravity does not refuse a name it does not know** (measured on 1.5.23
  and 1.5.24). When no definition carries that `name:`, even in a project
  with no definition at all, the session opens with no error and runs the
  default agent. Nika cannot see that: the session reports no agent. If
  in doubt, check the run's input-token count. A turn under the default agent
  counts about 23,000 input tokens for a one-line prompt, and a draw 72,000 to
  96,000.
- A profile is configuration, never a permission and never a safety
  boundary. `permits:` and each task's `tools:` bound the session exactly as
  they bound the default agent. A custom agent with fewer tools does not
  narrow what Nika allows, and a misspelled name runs the default agent with
  all its tools.
- The record keeps the name asked and the name sent, under `profile` in the
  task's `access_selection`: `requested` and `transmitted` hold the name,
  `option` holds `--agent`, and `configured` stays `null`. The record says the
  profile was requested, never that it was applied.
- The profile is part of the task's identity: a resume under another
  profile, or without one, runs the task again.

### Writing a lean agent

Antigravity's default agent brings its own components and every tool it
ships, and the seat counts that context as input tokens on every turn. A
definition that lists its tools and leaves the default components out is the
largest saving on this seat. Two keys of the definition's header do it.
Antigravity's own documentation does not describe them, so what follows is
measured, not specified:

- `tools:` lists the only tools the agent may call: `[generate_image]` for an
  agent that draws, `[]` for an agent that only writes text.
- `excludeDefaultComponents: true` leaves the default agent's components out
  of the session.

Measured on Nika 0.128.0 with the two definitions below:

| Turn | Agent | Input tokens | Antigravity |
|---|---|---|---|
| One draw | default agent | 72,000 to 96,000 | 1.5.29 (the same order on 1.5.24) |
| One draw | `draw` | about 3,700 | 1.5.29; on 1.5.32, 13 draws read 3,682 to 5,376 (median 3,723) |
| Judging one image | `director` | about 2,500 | 1.5.29; on 1.5.32, 13 turns read 2,497 to 2,541 |
| Writing prompts, no image | `director` | about 1,350 | 1.5.32, 4 turns read 1,322 to 1,350 |

Not measured: either key alone.

An agent that draws, saved as `.agents/agents/draw.md` in the project:

```markdown
---
name: draw
description: Draws one image with generate_image and reports in one sentence.
tools: [generate_image]
excludeDefaultComponents: true
---
You draw images. For each request, call generate_image exactly once. Its prompt is the request's
image description copied character for character: every line, the same words, capitals and
punctuation, nothing reworded, shortened or put before it. After it, add the sentence "No text."
unless the description asks for writing in the image. Set the aspect ratio in the tool's own
aspect-ratio setting, not in the prompt.

If generate_image reports a capacity, overload or 503 error, call it again, at most 3 calls in
total. Stop at once on a quota or 429 error, or on any other error.

Your final reply is one short sentence: "Image generated." when an image was saved, or the
generator's last error, verbatim.
```

Under this agent the session calls `generate_image` itself, with no
subagent: the trace records one tool call titled `Run generate_image`, and
the image request is read by the `antigravity.generate_image` recognizer
([What a seat says it asked its image tool](#what-a-seat-says-it-asked-its-image-tool)).
The 13 draws measured on 1.5.32 took 13 s to 25 s each. The image is still read from
the session's folder
([Images on the Antigravity seat](#images-on-the-antigravity-seat)), so
declare a `.jpg` path.

An agent that only writes text, for prompt writing and for judging a render,
saved as `.agents/agents/director.md`:

```markdown
---
name: director
description: Art director. Turns an image request into strong generation prompts and critiques renders. Never calls a tool.
tools: []
excludeDefaultComponents: true
---
You are a senior art director and prompt engineer for text-to-image models.

You do two jobs, and each request says which one:

- Rewrite an image request into prompts a generation model renders well: keep every concrete
  detail the person gave (subject, count, colours, words to show, setting), then add what the
  model needs and the request left open (composition and camera, light, palette, materials and
  texture, mood, rendering style). You never change the subject and never add text to the image
  unless the request asks for it.
- Critique one rendered image against its brief: look at the attached image itself, judge it
  honestly, and name concrete defects (missing or wrong elements, anatomy, artifacts, unwanted
  text, distortions) rather than general praise.

You never call a tool, never open, write or move a file, and never run a command. When the
request gives a JSON schema, your final message is one JSON value that satisfies it, with nothing
before or after it.
```

A workflow names each agent by the `name:` in its header, one per run:

```yaml
model: gemini/gemini-4-hydrogen
run:
  access:
    via: antigravity
    protocol: acp
    profile: draw
```

A run that uses both agents puts each in a workflow of its own (a child
workflow for the draws, say), since `run.access` holds one profile.

- A mistake in the header fails silently. A misspelled `name:`, a key
  Antigravity does not read, or a definition saved outside `.agents/agents/`
  runs the default agent, and the run still succeeds. Read `tokens_in` on the
  task's `task_completed` frame in the trace after the first run: a draw near
  3,700 ran the lean agent, one above 70,000 ran the default agent.
- `tools:` narrows what the agent asks for, never what Nika allows:
  `permits:` and each task's `tools:` still bound the session.
- The definition is the project's own file, and Nika never writes one.

### A turn Antigravity does not run

Antigravity does not report a turn it could not run. Measured on 1.5.22, an
account without a licence, an exhausted provider quota (429) and an
overloaded model (503) each ended the turn as finished (`end_turn`), with no
error and no failure report, after one message that is Antigravity's own
notice (`⚠ agent executor error: …`). Read as an answer, that notice would
become the task's output.

Nika reads such a turn from its result, never from its text. On this seat, a
turn that ends `end_turn` and whose result counts no token did not run: each
of the five turns measured that ran reported its counts (plain answers, the
second prompt of a session, turns that called a tool), and none of the four
that failed did. The task fails `NIKA-INFER-001` with the message `the
harness ended the turn as finished and counted no token for it, where a turn
it ran reports its counts, so the turn did not run; its text: "…"`, the
turn's text quoted on one line.

- Under a declared `run.access` or `run.reasoning`, the record holds `class:
  turn_failed`, `category: unknown` and `retry_offered: false`: Antigravity
  states neither a category nor a retry. A plain `retry:` therefore does not
  replay it, an overloaded model included; `retry.on_codes:
  [NIKA-INFER-001]` does.
- The text decides nothing. A turn that reports its counts is an answer
  whatever it says, and a turn without counts fails whatever it says.
- The rule follows the seat Nika started, whatever its server names itself:
  the seat accepts a release by its version, so a release that renames its
  server is still read. An adapter that names itself `Antigravity ACP
  Server` under another declared row is read too.
- The rule applies on every release of Antigravity the seat accepts. On a
  release other than 1.5.22, the message ends with the release measured and
  the one that answered.
- Not measured: a turn that fails after it produced text or called a tool.
  If Antigravity reports counts for it, Nika reads it as an answer.

### Images on the Antigravity seat

Measured on 1.5.22, Antigravity sends no image bytes on the session when it
draws. It writes the image in a folder that holds the files of that session
alone, `~/.gemini/antigravity-cli/brain/<session id>/` under the home its
process runs with, and names the file in its answer, by its absolute path
under that home. The task's text output keeps the answer as written, so a
trace, receipt or export you share can show the home folder's name. Nika
accepts a PNG, JPEG or WebP file there. Nine live draws on 1.5.22 produced JPEGs, prompts
that asked for a PNG included, so declare a `.jpg` path:

```yaml
boat:
  agent:
    prompt: "Draw a red paper boat on a calm sea"
    max_tokens_total: 200000
    images:
      save: ./out/boat.jpg   # a JPEG under .png fails NIKA-INFER-006
```

The seat reports the cached context it reads as input tokens, so a turn
that draws reports far more input than its prompt holds: the example's
ceiling of 200,000 tokens leaves room for it.

For a task that declares `images:` on this seat, Nika reads that folder,
never the answer's text, under this rule:

- **When.** Once the last turn has ended (a `schema:` repair turn included)
  and before the session closes, and only when every turn ran: a turn that
  failed, was stopped, ended otherwise than `end_turn`, or that Antigravity
  ended without counting it ([A turn Antigravity does not
  run](#a-turn-antigravity-does-not-run)) reads nothing, and the task keeps
  that turn's own code.
- **Which folder.** The session's id names the folder only when it is one
  plain path component: 1 to 128 bytes of ASCII letters, digits, `.`, `_`
  and `-`, and neither `.` nor `..`. Under `save:`, any other id fails the
  task `NIKA-AGENT-007` before the prompt is sent, so no turn is spent;
  without `save:`, the turn runs and the folder is not read. The folder is
  opened through real directories only: a symbolic link anywhere below the
  home refuses the read. A `.gemini` folder kept as a link, as a dotfiles
  manager may keep it, therefore refuses every read. So does a folder of
  more than 512 entries.
- **Which files.** Just before the prompt Nika lists the folder and notes
  the time; an absent folder lists as empty. After the turns, an entry is
  new when its name was not listed and its modification time is not earlier
  than the noted time, both in whole seconds. A file renamed into the folder
  keeps its old time: it is counted as stale and never opened. A subfolder,
  a symbolic link, any other node and a file with more than one link are
  skipped unopened.
- **Which bytes.** Each new file is opened relative to the folder, without
  following a link, and judged on the opened file. Only a whole PNG, JPEG
  or WebP of at most 6 MiB is an image: a file still being written (a JPEG
  with no end marker, say), a larger file and any other file are skipped.
  The bytes are kept as read, never converted. A file whose bytes are those
  of an image the session sent, or of a `vision:` reference sent with the
  prompt, is skipped too.
- **How many.** The new files are examined in the order of their times,
  then names. Without `save:`, Nika keeps at most four images and counts the
  files left as not examined, never opening them. Under `save:`, the read
  stops at the fifth image, which fails the task `NIKA-AGENT-007` before any
  file is written.
- **Fail closed.** A refused read, or a folder absent after the turns,
  gives no image: under `save:`, the task fails `NIKA-AGENT-007` and its
  message says why; without `save:`, `images` is empty.
- No `permits.fs.read` grant is needed or consulted, and no
  `permit_checked` frame is written for the read: the rule above is its
  boundary. `save:` writes inside `permits.fs.write` as on Codex.
- No other folder is opened. On Codex, where every session saves its images
  in one shared folder, Nika never opens it.

Image generation has a quota of its own. Measured on 1.5.23, `agy usage`
does not show it: its five-hour Gemini counter read 85% while every draw
was refused `RESOURCE_EXHAUSTED (HTTP 429)`. That quota resets at the
boundary of the five-hour window. A draw Antigravity refuses fails the task
with Antigravity's own message, and nothing is written.

### What a seat says it asked its image tool

When a seat draws, the text its image tool received is not the task's
prompt: Codex's image service rewrites it, and Antigravity's agent writes a
brief for its image subagent or a prompt for its image tool. Nika records
the text the seat reports for
such a call in the trace only, as one `agent_image_request_observed` frame
right after the call's row ([Reading the trace](#reading-the-trace)). It is
the seat's own report, never proof of what the image model received, and it
never enters the task's value (`.output`), so no later task's prompt
receives it. Only three calls are read so: on `codex`, the call titled
`Image generation` (its `revisedPrompt`, read from codex-acp's source and not
yet measured); on
`antigravity`, the call whose
raw input names `TypeName: "image-generator"` (its `Prompt`, measured on
1.5.22), and the call titled `Run generate_image` (its `Prompt` and its
`ImagePaths`, measured on 1.5.24 in a session opened with an agent profile,
where the agent calls its image tool itself). Codex reports the revised
prompt only when the call ends, and no reference image; Antigravity's
image tool may receive a prompt its agent rewrote, with the reference
images moved to `ImagePaths`: `verbatim` and `references` show both. Every
other call keeps its row alone, with the sizes of its raw input and output
and never their content. An image read from Antigravity's
folder names the request in `request_tool_call_id` when the attempt made
exactly one: it is the attempt's only request, which is not proof of which
call wrote the file. With none or several the field is `null`.

The recorded text is the seat's own, and it can hold anything the seat read.
Only the run's resolved secrets and its bound connections' credentials are
masked in it: as written and, from 8 bytes up, in another letter case,
percent-encoded or in base64. Any other encoding, or a credential the run never
resolved, stays in view. Review a trace before you share it.

A recorded image request counts as an effect, as an image does: the image
tool may already have drawn or billed. Once one is in the attempt's trace,
no `retry:` replays the task, `on_codes:` included, even when no image
arrived; the task fails with its own code and the request's frame stays.

## The OpenCode seat

OpenCode needs no account. On 8 December 2026, OpenCode 2.4.4 started with
an empty home and no key in its environment answered a session on its own
model (`opencode/big-pickle`, at a cost of 0) and called a tool of an HTTP
MCP server. So Nika looks for no sign-in on this seat: an installed
`opencode` (1.18 or later, 2.x included) is ready, and `nika doctor` says it
"needs no account · used only when named".

- Without an account, OpenCode answers on a free model, whose provider may
  use what it receives to improve it ([OpenCode's model
  page](https://opencode.ai/docs/console/models)). So Nika never picks this
  seat on its own: it runs only when you name it, with `run.access.via:
  opencode` or `--access opencode`. On this seat `nika check` takes a model
  named under `opencode/` (`opencode/big-pickle`), and OpenCode's own session
  accepts or refuses the name.
- `nika check` counts a declared seat a task goes through in its JOURNEY
  line and names it: the task data leaves the machine through the seat,
  under the seat's own terms, and a secret in a seated prompt flows to the
  seat. A file held to `protocol: acp`, or to a `profile:`, with no `via:`
  runs on a seat chosen at launch, and the row names it so. For a free model
  whose terms OpenCode's model page states, read on 12 December 2026
  (`opencode/big-pickle` among them: what it receives may be used to improve
  the model), the JOURNEY rung and `nika run`, before the first prompt,
  print that sentence with its source. For any other model the seat's terms
  read unknown. When every task on the seat names a local model, the row
  says the data goes through the seat to a local model: the seat still
  receives it, so a secret in its prompt still flows to the seat. A `mock`
  model the file names literally, or through a bare `${{ const.* }}`
  reference, never goes through a seat, since the run refuses a seat for it:
  its task is not the seat's. A model an input names stays on the seat,
  whatever its default, since a launch may name any model: its terms read
  unknown, and it never counts as a local model. A model the check cannot
  resolve stays on the seat too. A seat that only `--access` names, on a
  file that declares no access, is not in the file, and the JOURNEY line
  does not name it yet.
- `--access harness` and a plan that names no seat skip it. When OpenCode is
  the only ready seat, `--access harness` is refused and names
  `--access opencode`. The seat escape line and the readiness ladder of
  `nika doctor` leave it out too.
- Signing in to OpenCode, or giving it a provider in its own configuration,
  adds that account's models to the session. Nika reads neither: the engine
  passes the seat no key.
- If OpenCode refuses a session, its own answer decides, as on every seat:
  a refused account reads as one ([The code of a task that fails on a
  seat](#the-code-of-a-task-that-fails-on-a-seat)).

## Reading the trace

Each harness `agent:` task journals the frames below when it settles, after
its `task_retrying` frames and before its terminal frame (or, for a run paused
at an ask, its `workflow_paused` frame). They come in the order the adapter's
events arrived, each attempt's session first, then its session mode: a
decision, a refused call, a tool call's row and an image are interleaved as
they happened, not grouped by kind.
Each carries the attempt it came from, so a row is placed by its `attempt`,
never by the `task_retrying` frames before it:

- one `agent_session_opened` per session the attempt opened, on every seat,
  written when the application answered the opening with the session's id and
  before the first prompt. Its `harness_session` holds exactly two keys,
  `schema` (`nika/harness-session@1`) and `session_id`, the id the
  application gave (at most 256 bytes, a longer one cut and ending in `…`,
  each run secret in it masked). It names the session in the application's
  own records; Nika opens none of them for it. Beside it, `access_adapter`
  names the adapter the session runs on, as the application named itself
  when it answered `initialize`: the same record, byte for byte, that a
  completed task's frame carries, so a task that fails once its session
  opened still names its adapter there. An attempt refused before its
  session opened has none;
- one `permit_checked` with plane `agent`, gate `session mode · <mode>` and
  decision `confine` (the measured mode was selected) or `unmeasured` (the
  harness's own mode was only observed),
  whose `why` states what the harness still does without asking (on a
  release its row was not measured on, followed by the sentence naming the
  release measured and the one the adapter reports; on the `codex` seat, then
  what became of the session's title);
- one `permit_checked` per ask, with decision `allow`, `deny` (your answer) or
  `escalate` (paused for you). Its gate names what was judged: `mcp · <server
  or tool call>` for an MCP tool approval, `network · <target>` for a network
  ask, `sandbox · <widening>` for a sandbox widening (its `why` names the
  command the widening is for), `sandbox · command` for a Codex command that
  asks to leave its sandbox (the command and the reason in its `why`, whole up
  to 16 KiB, then its beginning and end around the bytes left out and their
  SHA-256),
  otherwise the ask's kind with its program or paths (an unresolvable path
  reads `<unresolved>`). When the ask names its tool call, the row carries
  that call's `tool_call_id`. A run paused on that question still journals the
  task's decisions, just before its `workflow_paused` frame, the paused one
  naming its call;
- one `permit_checked` with decision `deny` for each file or terminal method the
  harness called and Nika refused;
- one `agent_tool_call_observed` per tool call the adapter reported, asked or
  not, written when the call ends (`completed` or `failed`), or at the turn's
  end with the last status it reported (`pending` or `in_progress` for a call
  still open). Its `harness_tool_call` holds the call's id, kind, title and
  status, the first 8 paths it named and the count of the others, the size in
  bytes of its raw input and output (never their content), how many updates
  followed, and `asked`; an asked call joins its decision's row by `task`,
  `attempt`, `iteration` and `tool_call_id`. A title is kept up to 16 KiB as
  received, an id up to 256 bytes and a path up to 4 KiB; then the title and
  each path are put on one line (the id is not) and the run's secrets are
  masked in the id, the title and each path. In a title or a path, the head of
  a secret the 16 KiB or 4 KiB bound cut is masked from 4 bytes (a shorter
  head stays). An id has no such rule: an id past 256 bytes may keep the head
  of a secret its bound cut. Masking a short secret can also make two ids
  equal: with a secret `1`, `call_1` and `call_11` both read `call_***`, and a
  decision about either then joins both rows. Only then is a title past
  1 KiB cut to its longest head and tail of at most 512 bytes around the
  number of bytes left out (`title_cut: true`), with no digest. A token in a
  command line that the workflow never declared as a secret is not masked. A
  `think` call keeps its row but not its title (the thought): its `title` is
  empty and `title_bytes` keeps its size. A
  task records at most 256 rows across its attempts and items; past that, one
  last row carries `harness_tool_calls_not_recorded`, the number of rows left
  out (a call reported again after Nika stopped remembering it, past 65,536
  ended calls, counts again). In memory the bound is per item: Nika keeps up
  to 256 rows for each item of a `for_each` task until the items join, so a
  task of n items holds up to n × 256 while its trace keeps 256, always the
  same rows whichever item finished first. A call whose ask paused the run has
  no row, nor has any call still open then: the turn did not end, so the
  adapter's last statuses were never read; its decision still names it, and
  the calls that ended before the ask have their rows. A row the run's sink
  cannot read is written as `***`, never a call. The row is **the adapter's
  own report**, not something Nika observed or judged: a call the adapter does
  not report has no row, and `permits:` still decides only what is asked. In particular, an
  adapter's own start-up is not a tool call: on 29 November 2026, a codex-acp
  1.13.1 session whose prompt forbade every tool still started 55 processes
  (a login shell and its children, MCP servers, `git` fetches), and a
  claude-agent-acp 0.81.1 session 14, none of them in a row. The rows are not
  a list of every process a seat runs. No thought chunk, plan update or mode
  change of the session is recorded. The run's live view shows a task's
  latest 8 rows; the trace keeps every recorded one;
- one `agent_image_observed` per image: the digest and size of the received
  bytes, the local blob, the path the harness reported (never opened) and,
  under `images: { save: }`, the `saved_path` Nika wrote. `nika serve` lists
  that file among the run's artifacts with the received digest. An image
  read from Antigravity's session folder has `source: seat_session_folder`,
  no `tool_call_id`, `file_verified: true`, the `seat`, the file's name in
  the folder (`folder_entry`, each run secret in it masked), its time
  (`file_mtime_ms`) and `request_tool_call_id`, the id of the attempt's
  image request when it made exactly one, else `null`;
- one `agent_image_request_observed` right after the row of each call the
  seat's own recognizer reads as an image request ([What a seat says it
  asked its image tool](#what-a-seat-says-it-asked-its-image-tool)). Its
  `harness_image_request` (`nika/harness-image-request-observation@2`) holds
  the call's id (its row's), the `recognizer` (`codex.image_generation`,
  `antigravity.image_subagent` or `antigravity.generate_image`), the
  `prompt_role` (`revised_prompt`, `subagent_brief` or `tool_prompt`), the
  `prompt` the seat reported (empty when it reported none), its size as sent
  (`prompt_bytes`, `null` when none), `prompt_cut`, `in_sent_prompt`,
  `verbatim`, `matched_prefix_bytes`, the call's last `status`, and the
  `references`, `references_more` and `references_outside` of the reference
  images the call names. The text is kept up to 32 KiB as received, its `…`
  included, with `prompt_cut: true` when the bound cut it. An attempt records
  at most 256 KiB of request text: past it, a request keeps its size and
  `prompt` holds `…` alone, cut. The text is never put on one line, cut
  again or digested;
  each run secret in it is masked whatever its length, also across line
  feeds, and the head of one the bound cut from 4 bytes. `prompt_bytes` is
  the size as sent, so a masked record still shows the length of the text
  behind its masks. `in_sent_prompt` is `true` when the whole text, as the
  seat sent it, is not empty and appears unchanged in a prompt Nika sent on
  that session (the task's, or its `schema:` repair), judged before the
  bound and the mask. It is a plain substring test, so one sentence of the
  prompt with the rest dropped still passes it. `verbatim` is stricter: it
  is `true` only when the text's lines, trailing whitespace removed, are a
  run of whole consecutive lines of one sent prompt.
  A final line feed opens no further line, and a blank text is verbatim
  nowhere. `matched_prefix_bytes` is how much of the text one sent prompt
  holds, byte for byte, from the start of one of its lines, cut back to a
  character boundary (`null` when the call reported no text). Neither says
  the text was the image prompt the workflow meant. On
  `antigravity.generate_image`, `references` lists the reference images the
  call names (its raw input's `ImagePaths`) that lie in the session's
  working directory, relative to it, at most 16 of at most 512 bytes each,
  each run secret in them masked. `references_more` counts those it leaves
  out without counting them outside, among them every reference past the
  64th the call names or longer than 1,024 bytes, which is never judged nor
  read. `references_outside` counts the others: outside the directory, gone
  above it through a `..`, reached through a symbolic link below it (even
  one a later `..` steps back from, since the image tool resolves through
  it), behind a read that failed for another reason than the path's
  absence, or not a path. A path is judged lexically when the record is
  written, each component below the directory read without following a
  link; it is never opened, read or followed. The listed paths and the two
  counts add up to the references the call names. All three
  are `null` for a recognizer that reads no references, or a call whose raw
  input holds no `ImagePaths` list. A call with no row (past the task's
  256 rows, or open when a pause stopped the read) has no request. A record
  the run's sink cannot read is written as `***`;
- on the Antigravity seat, for a task that declares `images:`, one
  `agent_image_folder_read` per attempt whose session opened, before its
  images:
  `harness_image_folder` says whether the folder was read (`state: read`)
  or why not (`turn_not_run`, `session_id_refused`, `absent`, `linked`,
  `not_a_directory`, `unreadable`, `too_many_entries`), how many entries it
  listed, how many were new, stale, images or not examined, and the first
  16 skipped entries in name order with their reason (`skipped_more` counts
  the others). It never holds a path, the session's id or the home, and
  each run secret in an entry's name is masked. The seat's own answer can
  still name the folder's absolute path, home included, in the task's
  output, and a seat's image request records whatever text the seat wrote,
  masked only for the run's resolved secrets and bound credentials as
  written: review a trace before you share it;
- its terminal frame, or the `workflow_paused` frame when the run paused on
  it, with `seat_notice_count` and `seat_notices` when the seat sent notices
  ([Notices a seat sends](#notices-a-seat-sends)).
