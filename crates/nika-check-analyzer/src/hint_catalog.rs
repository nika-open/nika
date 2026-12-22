// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Teach a hint identity — the token `nika check` prints in `[brackets]`.
//!
//! It descended from `nika-check` (`hints/catalog.rs`) at the 25k prod-LOC wall
//! (ADR-154, the ADR-110 pattern): `nika_check::hint_help` re-exports it, so
//! every caller keeps its path.
//!
//! A finding carries `code` (`NIKA-PARSE-019`). A hint carries `kind`
//! (`jq-as-map`) and sometimes a numbered `code` (`native-first/006`).
//! The renderer puts whichever it has in the same slot. `nika explain`
//! used to resolve codes only, so the next gesture after a HINT row
//! 404'd (#1038). This table is the other half of that slot.

/// Teaching text for a hint identity `nika check` prints in `[brackets]`.
/// `None` for a token that is not a hint — callers then try the error
/// registries.
#[must_use]
pub fn hint_help(token: &str) -> Option<&'static str> {
    ROWS.iter()
        .find(|(identity, _)| *identity == token)
        .map(|(_, help)| *help)
}

/// Closed set of identities the check renderer can put in the HINT
/// slot (`hint.code.unwrap_or(hint.kind)`). Adding a kind or a numbered
/// native-first rule without a row here is the defect this file exists
/// to close.
const ROWS: &[(&str, &str)] = &[
    (
        "cost",
        "an `infer:`/`agent:` task with no token bound — add `max_tokens:` \
         (or `max_tokens_total:`) and the cost report becomes a hard ceiling",
    ),
    (
        "envelope-model",
        "CLI `--model` replaces only the parent workflow's default model. \
         Infer/agent model pins and invoked child workflows keep their own \
         model selections; `--model mock/echo` does not make their calls or other effects offline",
    ),
    (
        "zero-cap",
        "a declared `max_tokens: 0` / `max_tokens_total: 0` is arithmetically \
         a $0 ceiling and a call no provider will honor — raise it or drop the field",
    ),
    (
        "thinking-budget",
        "a reasoning-capable model seated with `max_tokens` but no `thinking:` \
         — the reasoning share lives inside that budget, and a heavy think ends \
         in a paid blank (NIKA-INFER-004 at run). Declare `thinking:`",
    ),
    (
        "reasoning-cap",
        "a catalog-known reasoning seat (the envelope's, the task's, or a \
         `--model` override) under a legal but tight `max_tokens` (256 ≤ cap < \
         4096, and any cap under 4096 on Gemini 3) — the thinking trace is billed inside the cap, so a long think \
         truncates the visible answer: a `schema:` task fails NIKA-INFER-002, a \
         plain one is cut or blank (NIKA-INFER-004). Set `max_tokens: 4096` \
         (what `nika compile` emits for such a seat) or seat a no-think variant. \
         Advisory (`is_clean` ignores it)",
    ),
    (
        "thinking-not-sent",
        "a part of an `infer:` task's `thinking:` its route is not sent: the \
         switch where Nika carries none, a `budget_tokens` where Nika sends no \
         number of reasoning tokens, any of it on an agent application. The \
         model reasons as its provider sets it, inside `max_tokens`: give the \
         cap room for the reasoning and the answer, or run the task on a route \
         that takes it. Advisory: the file runs",
    ),
    (
        "dead-spend",
        "a pure `infer:` whose output nobody reads — every token it spends is \
         dead. Bind it, put it in `outputs:`, or delete the task",
    ),
    (
        "typing",
        "a task whose output is deeply referenced (`tasks.X.output.field`) \
         but declares no `schema:` / `output:` — declare a shape and the \
         dataflow typer starts proving those references",
    ),
    (
        "permits",
        "no `permits:` block, and the body is pure compute (F-O8 legal zero) \
         — declare `permits: {}` to state the zero explicitly",
    ),
    (
        "strictness",
        "an object schema admitting undeclared keys — close it \
         (`additionalProperties: false`) and the output shape is deterministic",
    ),
    (
        "schema-portability",
        "a schema keyword no provider grammar enforces — the check accepts it; \
         constrained decoding at run will not. Prefer keywords the catalog's \
         grammars actually apply",
    ),
    (
        "fetch-mode",
        "a fetch takes a page or an API answer as text (`mode: raw`) and a \
         `nika:jq` parses it by hand. `nika:fetch` returns that value itself: \
         `mode: jq` for the fields of a JSON API, `feed` for RSS or Atom \
         entries, `sitemap`, `links` or `metadata` for a page",
    ),
    (
        "redundant-gate",
        "`after: {x: terminal}` beside a value edge to `x` changes nothing \
         (edges compose by intersection). Tighten to `success` or drop the entry",
    ),
    (
        "retry-effects",
        "`retry:` on a task whose effects are not contracted as idempotent — \
         a second attempt can double a write or a send. Drop retry, or make \
         the effect safe to repeat (a keyless mutating `nika:fetch` is past \
         hinting: it is the `NIKA-SEC-016` refusal)",
    ),
    (
        "secrets-store",
        "a referenced `secrets.X` whose source is `vault`, withdrawn from the \
         contract (spec 01 §secrets) and resolved by no engine — check is green, \
         run fails NIKA-VAR-001. Use `source: env` or `source: file`",
    ),
    (
        "native-first",
        "an `exec:` whose literal command a stdlib builtin (or an MCP tool) \
         covers. The numbered rules `native-first/001..006` name the family \
         (http · file · data · media · helper · utility). Advisory unless \
         `nika check --native-strict`",
    ),
    (
        "native-first/001",
        "`exec:` of `curl`/`wget`/`xh`/`http(s)` (or an interpreter one-liner \
         around `fetch(`/`axios`) — use `nika:fetch` (`multipart:` · \
         `traverse:`). `nika check --native-strict` promotes this to a finding",
    ),
    (
        "native-first/002",
        "`exec:` of `cat`/`tee`/`cp`/`mv`/`mkdir`/`touch`/`head`/`tail`/`ls` \
         — use `nika:read` / `nika:write` (`create_dirs: true`) / `nika:glob`; \
         one file moves with `nika:read` (`binary: true`), `nika:write`, then \
         `nika:remove_file`. No builtin moves or copies a directory: that `mv` or \
         `cp` stays an `exec:`, its paths written as literals. \
         `nika check --native-strict` promotes this to a finding, that `exec:` included",
    ),
    (
        "native-first/003",
        "`exec:` of `jq`/`sed`/`awk` — use `nika:jq` (or an `extract:` binding) \
         for JSON, `nika:edit` for in-place literal file edits. \
         `nika check --native-strict` promotes this to a finding",
    ),
    (
        "native-first/004",
        "`exec:` of an image/speech provider endpoint — use \
         `nika:image_generate` / `nika:tts_generate`. \
         `nika check --native-strict` promotes this to a finding",
    ),
    (
        "native-first/005",
        "`exec:` of an interpreter (`node` · `python` · `sh` · …) running a \
         script file — inventory the helper (HTTP→fetch · files→read/write · \
         JSON→jq · a product API→MCP) and keep only a genuine subprocess. \
         `nika check --native-strict` promotes this to a finding",
    ),
    (
        "native-first/006",
        "a utility with an exact builtin: `sleep`→`nika:wait` (`duration:`) · \
         `date`→`nika:date` (`op:`) · `uuidgen`→`nika:uuid` · \
         `sha256sum`→`nika:hash` (`algo:`) · `yq`→`nika:convert` · \
         `grep`/`rg`/`ag`→`nika:grep` · `find`→`nika:glob`. Names the builtin \
         AND its argument shape. `nika check --native-strict` promotes this \
         to a finding",
    ),
    (
        "exec-json-capture",
        "`capture: structured` plus a binding that parses `.stdout | fromjson` \
         and no binding reads `exit_code`/`stderr` — for a JSON-producing \
         helper use `capture: stdout` so a non-zero exit fails as NIKA-EXEC-001 \
         instead of becoming data",
    ),
    (
        "exec-read-path",
        "`grep`/`rg`/`ag` names a literal path token. If that program opens \
         the path for reading, check `permits.fs.read` (OS ACLs can still \
         deny). `-e` patterns and other programs stay silent",
    ),
    (
        "exec-read-path/001",
        "a `grep`/`rg`/`ag` argv names a literal path. If the program opens \
         it for reading, check the cwd-resolved path against `permits.fs.read`. \
         Advisory (`is_clean` ignores it)",
    ),
    (
        "folder-grant",
        "a literal `mkdir` on a write grant's folder. `folder-grant/001`: the \
         grant is written without a trailing `/` (`out`) and does not say it \
         names a folder: write `out/`, and the folder is made before the command \
         starts; for a tool that must create the folder itself, grant the folder \
         that holds it. `folder-grant/002`: the engine makes the folder, so a \
         `mkdir` without `-p` stops at \"File exists\": drop it or use `mkdir -p`",
    ),
    (
        "folder-grant/001",
        "a `mkdir` argv or shell segment names the path of a bare write grant \
         under the run root (no `*`, no trailing `/`, holding no other grant). \
         Write the grant as `out/` and the folder is made before the command \
         starts, or grant the folder that holds it when the tool must create the \
         folder itself. Advisory (`is_clean` ignores it)",
    ),
    (
        "folder-grant/002",
        "a `mkdir` without `-p` names a folder a write grant names (`out/`, \
         `out/**`, `out` holding another grant), at no project path: on Linux \
         and macOS the engine makes it before the command runs, unless a link \
         stands above it, so the `mkdir` stops at \"File exists\". Drop it, or \
         use `mkdir -p`. Advisory (`is_clean` ignores it)",
    ),
    (
        "swallowed-exit",
        "`capture: structured` makes a non-zero exit DATA, not a failure, and \
         nothing reads `exit_code` — a failing command here reports success. \
         Read `exit_code` or switch capture",
    ),
    (
        "unwrapped-ref",
        "an `outputs:` value that spells a reference path without `${{ }}` \
         rides as the literal string (the run returns the path text, not the \
         value). Wrap it",
    ),
    (
        "envelope-output",
        "an `outputs:` binding referencing a bare `tasks.X` captures the whole \
         envelope (status · timestamps · output), so goldens drift. Bind \
         `tasks.X.output` for the value",
    ),
    (
        "agent-profile",
        "`run.access.profile` on the Antigravity seat names no agent definition in the \
         project: no `.agents/agents/<file>.md` or `.agents/agents/<folder>/agent.md` has that \
         `name:` in its header. Nika starts `agy acp --agent <name>`, and Antigravity does not \
         refuse a name it does not define: the session runs its default agent, with no error \
         and nothing on the session that says so. The one sign is the input-token count (about \
         23,000 a turn against about 600 under a lean custom agent, measured on Antigravity CLI \
         1.5.23). The check reads the project only: each definition's `name:` header line, no \
         symbolic link, at most 256 definitions. It does not look in the Antigravity home \
         folder, so the hint can name a profile that does run. Add the definition, or fix the \
         name. Advisory (`is_clean` ignores it), and the run is unchanged",
    ),
    (
        "codex-project",
        "a run of this file started here (`nika run` opens its seat sessions in the folder it \
         starts in) would open Codex seat sessions over ACP there (an `agent:` task the access \
         plan seats on Codex), and the seat refuses such a session: a `.codex` entry lies in \
         this folder or in a parent up to its repository root, codex-acp trusts the folder a \
         session opens in, and Codex would apply that configuration outside Nika's judgment. \
         The hint names the entries. Move the entry out of the project, or start `nika run` in \
         a folder outside the repository (the session then works in that folder). An `infer:` \
         task is not concerned, whatever its protocol: it works in a new folder of its own in \
         the temporary directory. Advisory (`is_clean` ignores it); the run judges again and still \
         refuses",
    ),
    (
        "harness",
        "an `agent:` task the access plan seats on a harness (`run.access` · `--access` · a \
         discovered seat) runs the harness's OWN tools. Nika holds the session in the measured \
         mode whose approvals reach it (codex-acp `read-only`, claude-agent-acp `default`, \
         gemini-cli `default`), never one that approves on its own, reads it back (or takes the \
         legacy acknowledgement) before the prompt or refuses, and judges every ask against \
         permits: — allowed once inside, refused outside them or when Nika cannot read it \
         whole (the agent goes on, told its boundary before its first prompt), each journaled \
         as permit_checked; a command for the seat's own shell is always refused (that shell \
         runs outside Nika's sandbox: a nika:exec task runs it under permits.exec), and the one \
         ask that pauses for you is an approval of one of the harness's own MCP tool calls \
         (NIKA-1806). Each measured mode holds for the adapter release its row names; on \
         another release the seat accepts, the run's permit_checked record says so. A path is \
         judged where the system lands, through every symlink and `..`; a fetch of an http or \
         https URL is allowed once when permits.net.http names its host exactly (never a \
         target the SSRF floor refuses, never a host `*` alone covers), a web search Claude \
         Code runs only under `net: { http: [\"*\"] }`; any other ask for network access or \
         for a wider harness sandbox is refused, `permits.exec: true` included. What the mode \
         lets the harness do WITHOUT asking stays \
         outside permits: (Codex reads any file; on codex-acp 1.13.1 it also writes the \
         project, /tmp and $TMPDIR in its own sandbox, while 2.16.1's `read-only` is a \
         read-only sandbox in which every write asks); an action Nika allows runs under the \
         harness's sandbox, not Nika's; Codex also calls its MCP tools marked readOnlyHint, opens \
         pages with its hosted web tool, writes its own ~/.codex, starts its configured MCP \
         servers and applies your global AGENTS.md and plugins, all unasked; a Claude Code \
         session is opened without your own permission rules (allow, ask or deny), hooks, MCP \
         servers, plugins, skills and memory files (a managed policy still applies, and a \
         task that names no model runs on the one your Claude settings name), and on every \
         other seat \
         the harness's own permission rules, hooks and MCP servers still apply. A seat with \
         no measured mode is judged on its asks alone. An image the harness generates reaches the \
         workflow through the task's `images:`: `.output.images` lists the bytes THIS \
         session sent (sha256, size, dimensions), and on Antigravity the images Nika reads \
         from that session's own folder once its turns ran (new whole PNG, JPEG or WebP files \
         of at most 6 MiB, through real directories only); `images: { save: <path> }` writes \
         them inside permits.fs.write, and fails NIKA-AGENT-007 on a fifth image and \
         NIKA-INFER-006 on bytes of another type than the path's extension names, before \
         any write (Antigravity draws JPEG: save to a .jpg path). A path the harness \
         reports, such as Codex's shared generated-images folder, is never opened, and a \
         save with no image received fails NIKA-AGENT-007. A `schema:` is validated by Nika \
         on the turn's last message: a miss gets one repair prompt in the same session when \
         the seat keeps it open, and a second miss fails NIKA-INFER-002",
    ),
    (
        "run-clock",
        "a task `timeout:` whose time source the envelope never names — the \
         deadline rides the ambient system clock. Declare `run: { clock: … }` \
         to pin the choice (F-P3)",
    ),
    (
        "analysis",
        "past the analysis task cap the width/pinch/blast read and the pair \
         scan of the write-write law are skipped (the O(n²) DoS floor) — the \
         skip is stated, never silent",
    ),
    (
        "consent",
        "an egress-capable descendant of a confirm-mode `nika:prompt` sits \
         behind a gate the checker cannot prove consumes the answer. The \
         proven non-affirmative route is NIKA-SEC-014; this hint is the \
         undecidable remainder. Teach `with: go` + `when:`",
    ),
    (
        "headless-prompt",
        "`nika:prompt` declares no `default:` — unattended (CI, an agent) \
         there is no answer. Declare the `default:` the unattended path \
         should take, or keep the gate attended-only",
    ),
    (
        "fail-open-consent",
        "`nika:prompt` carries `default: true` and the file has an effect — \
         unattended, the engine answers `true` and the effect fires with no \
         human (spec 06). `default: false` refuses; omitting `default:` parks",
    ),
    (
        "digit-string-enum",
        "a string enum of digits only — models emit JSON numbers (`3` not \
         `\"3\"`); constrained decoding can reject the call before Nika \
         stringifies. Prefer `type: integer` with a numeric enum. \
         A paid-run hint: `is_clean` stays green, `paid_ready` does not",
    ),
    (
        "glob-readme",
        "`nika:glob` of a markdown pattern whose last segment can match \
         `README.md`, in a file with an `infer:` or `agent:` task or a child \
         workflow call, includes a \
         README in the same directory — the infer classifies the table of \
         contents as a record. `exclude: \"**/README.md\"`. Where the check reads \
         the project's folder, it says so only when a README is there. A \
         paid-run hint: `is_clean` stays green, `paid_ready` does not",
    ),
    (
        "jq-as-map",
        "`nika:jq` binds `. as $name` then calls `map(` on the current value \
         — after a later construct that value is often a pair, not the bound \
         array. Write `($name | map(...))`. A paid-run hint: `is_clean` stays \
         green, `paid_ready` does not",
    ),
    (
        "jq-status-word",
        "a jq program over the records of `nika:inspect` (`view: records`) compares a \
         `.status` with a word the record never holds (`failed` · `succeeded` · `ok` · \
         `skip` · `canceled` · …). A record's status is one of success · failure · \
         skipped · cancelled, while the storyboard and the error lines say `failed`: \
         `==` on such a word never matches and `!=` always holds, so a report built on \
         it drops every failure without a word. Write the vocabulary's word. Read: a \
         `nika:jq` whose `input:` is that inspect task's output (or a path under it, \
         directly or through one `with:` binding) and an `extract:` binding on the \
         inspect task, where one side is a `.status` path and the other one plain \
         string. Silent on any other input, on a program that holds a `${{ }}` template, \
         on a program that may hold a `status` of its own (it writes or updates one, \
         computes a key, defines or loops a filter, rewrites entries, or reads a value \
         from outside its input), and on a `.status` read after a stage that reshapes the \
         records (an object built, `to_entries`, `add`, `INDEX`, a regex match or \
         replacement). Advisory (`is_clean` ignores it)",
    ),
    (
        "infer-as-law",
        "an `infer:` asks the model to name a belt/level/score — that is the \
         law, not a fact. Extract integer facts, then `nika:jq` or \
         `nika:decide`. A paid-run hint: `is_clean` stays green, `paid_ready` \
         does not",
    ),
    (
        "unproven-law",
        "`nika:jq` / `nika:decide` scores an infer extract and no \
         const-fixture `nika:assert` proves the law on known answers. \
         `is_clean` does not compile the law. A paid-run hint: `paid_ready` \
         is false until an assert pins it",
    ),
    (
        "assert-quarantine",
        "a `nika:write`/`nika:edit` that a `nika:assert` does not gate can \
         still write when the assert fails, and a failed run (any failed task) \
         moves each file such a writer created into `.nika/quarantine/<run>/`; \
         a file that existed before stays in place and a writer admitted by \
         `after:` on `failure`/`terminal`/`unwind` keeps its file, as does a \
         `nika:write` marked `keep_on_failure: true`. Gate the writer with \
         `after: { <assert>: success }` and the hint clears. A `nika:write` \
         that only creates its file, under the assert's own `when:` over the \
         same values, runs beside it and is not named",
    ),
    (
        "silent-literal",
        "a value that LOOKS like a reference and is not one — the mustache \
         island `{{ x }}` and the shell sigil `$name` pass through as literal \
         text; the one reference form is `${{ … }}`",
    ),
    (
        "unread-binding",
        "a value bound under `with:` that the task never reads: it reaches no \
         prompt, argument or guard, and the run says nothing. Read it as \
         `${{ with.<name> }}` where the task needs it, or leave it when the \
         binding is there to make the task wait: it holds an order that an \
         `after:` entry does not say exactly. Advisory (`is_clean` ignores it, \
         `--native-strict` too)",
    ),
    (
        "documentation-host",
        "a literal `nika:fetch`/`nika:notify` target on a documentation host \
         (`example.com` · `.test` · `.invalid` · RFC 2606/6761): the transport \
         never dials it, so that request fails once the boundary admits it — \
         point the task at a real host, or own the failure with `on_error:`",
    ),
    (
        "mcp-pins",
        "a call to an MCP server that is registered but not approved, to a \
         tool its approved pins do not hold, or to a server pinned in \
         `.nika/mcp_pins.json` whose approval is not on record for the project \
         — the run refuses it before any spawn (NIKA-MCP-006). Review the \
         server's tools, then `nika mcp approve <server>`. Advisory (`is_clean` \
         ignores it)",
    ),
    (
        "mcp-catalog",
        "a stdio MCP server whose `catalog` in `.nika/mcp_servers.json` names \
         an entry the engine's MCP catalog does not hold, by id or alias. Its \
         calls then read unpriced unless the engine runs the server local, and \
         a cost cap does not count such a call. Bind it to an entry \
         `nika catalog --mcp` lists, or remove the field. A remote server's \
         binding is refused instead (NIKA-MCP-007). Advisory (`is_clean` \
         ignores it)",
    ),
    (
        "mcp-roles",
        "an approved MCP tool with no declared role. A tool reads and sends on \
         its server, outside `permits:`, so the TRIFECTA row (NIKA-SEC-009) \
         cannot see a private read or an egress it performs: its verdict does \
         not cover that tool. Declare each tool once, when approving it: \
         `nika mcp approve <server> --reads-private <tool>` (returns data you \
         hold private) · `--sends-out <tool>` (can send data outside this \
         machine) · `--no-role <tool>` (neither). A role is kept while the \
         tool's definition is unchanged. Advisory (`is_clean` ignores it)",
    ),
    (
        "skipped-read",
        "a read that steps into the value of a task that can be skipped \
         (`tasks.X.output.field` · `size(tasks.X.output)` · `with.out.field` \
         past a `when:` that lets null through) — a skipped task's value reads \
         null and the step raises NIKA-VAR-001/006 at run. `with:` bindings run \
         BEFORE the task's own `when:`, so a guard there comes too late: bind \
         the whole `tasks.X.output`, test it (`when: ${{ with.out != null }}` \
         or `has(with.out.field)`), then read `with.out.field` in the verb. \
         Bind `tasks.X.status` and test `== 'success'` instead when untrusted \
         content must not choose the branch (`branch-steering`). \
         Advisory (`is_clean` ignores it)",
    ),
    (
        "output-and-error",
        "a task that binds both the output and the error of one task that can be \
         skipped (`tasks.X.output` beside `tasks.X.error`). The output admits a \
         success or a skip, the error a failure or a skip, and both must admit: \
         only a skipped X does, so the task is cancelled when X succeeds, and \
         the output it reads is null whenever it runs. To read whichever there \
         is, fold X: give it `group: x_outcome` and bind \
         `${{ group.x_outcome }}`, one record per member with its `status`, \
         `output` and `error`, whatever happened. When X cannot skip, no state \
         admits both and the task is refused (NIKA-DAG-006). Advisory \
         (`is_clean` ignores it)",
    ),
    (
        "fs-literal-chars",
        "a `permits.fs` entry that holds what a shell reads as a pattern: a `?`, \
         or a bracket pair with no space in it that holds a range (`[0-9]`), \
         opens with `!` or `^`, holds a POSIX class (`[[:digit:]]`) or is at most \
         three characters long (`[Rr]`). An entry has two wildcards: `*` (any \
         characters inside one name) and `**` (any number of folders). `?` and \
         `[`…`]` are read as the characters themselves, so `./[0-9]*/**` matches \
         a folder whose name starts with the text `[0-9]`, not with a digit. To \
         match a set of names write `*`, or one entry per name; a name that \
         really holds these characters is granted as written and needs no \
         change. A longer name in brackets (`[Group] Title`, `[2024-05] report`) \
         draws no hint. Advisory (`is_clean` ignores it)",
    ),
    (
        "branch-steering",
        "a task's `when:` reads, through a `with:` binding, the output of a \
         task that carries untrusted content (a fetch, an exec, an MCP result, \
         or a model answer that saw one), or the text its error quotes, while `permits:` grants private read, \
         untrusted ingress and external egress, and the task or one downstream \
         of it is an egress task. NIKA-SEC-009 judges content that reaches a \
         task's arguments, and a guard is not an argument: that law is silent \
         on the read, and whoever writes the content still chooses whether the \
         branch runs. A confirm gate upstream does not settle it by \
         standing there: the guard itself must test the answer. Bind a confirm \
         gate's answer and test it first (`with: { go: \"${{ tasks.ask.output \
         }}\" }` + `when: ${{ with.go == true && <content test> }}`): the \
         content can then only cancel what a person approved. Or drop one of \
         the three grants. Version 1 does not judge a guard that reads only \
         `inputs.*`, a guard inside a child workflow, a `for_each:` collection \
         or a status read, and it does not follow a refusal through a skipped \
         producer (`with.x != null` under a gated `x` is still named). Advisory \
         (`is_clean` ignores it)",
    ),
    (
        "classify-floor",
        "an `infer:` whose `classify.min_confidence` sits beside a generative model \
         (spec 02 §The confidence floor). A generative model answers `choice` alone and \
         reports no confidence, so every answer fails `NIKA-INFER-007` and the task's \
         failure path always runs. Ask a decision model (`typesafe/jev-1.14.0`), or drop \
         `min_confidence`. A floor on `mock/echo` is the offline way to rehearse the \
         fallback, and stays legal. Advisory (`is_clean` ignores it)",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_printed_jq_as_map_slot_has_a_teaching() {
        // #1038 · the measured case: check prints `[jq-as-map]`, explain 404'd.
        let help = hint_help("jq-as-map").expect("jq-as-map is a printed identity");
        assert!(help.contains("($name | map"), "{help}");
        assert!(help.contains("paid_ready"), "{help}");
    }

    #[test]
    fn a_numbered_native_first_rule_has_a_teaching() {
        let help = hint_help("native-first/006").expect("006 is a printed identity");
        assert!(help.contains("nika:wait"), "{help}");
        assert!(help.contains("duration:"), "{help}");
    }

    /// `nika explain native-first/002` gave `nika:read`/`nika:write`/
    /// `nika:glob` as the answer for every program of the rule, `mv` and
    /// `cp` of a folder included, which no builtin does. The whole row is
    /// pinned, word for word: a reworded teaching fails here.
    #[test]
    fn the_file_plumbing_teaching_claims_no_folder_move() {
        assert_eq!(
            hint_help("native-first/002"),
            Some(
                "`exec:` of `cat`/`tee`/`cp`/`mv`/`mkdir`/`touch`/`head`/`tail`/`ls` — use \
                 `nika:read` / `nika:write` (`create_dirs: true`) / `nika:glob`; one file moves \
                 with `nika:read` (`binary: true`), `nika:write`, then `nika:remove_file`. No \
                 builtin moves or copies a directory: that `mv` or `cp` stays an `exec:`, its \
                 paths written as literals. `nika check --native-strict` promotes this to a \
                 finding, that `exec:` included"
            )
        );
    }

    #[test]
    fn every_catalogued_identity_explains_and_unknown_stays_none() {
        assert!(hint_help("ghost-hint").is_none());
        assert!(hint_help("NIKA-PARSE-019").is_none());
        for (identity, help) in ROWS {
            assert_eq!(hint_help(identity), Some(*help), "{identity}");
            assert!(!help.is_empty(), "{identity} must teach something");
        }
        let identities: Vec<&str> = ROWS.iter().map(|(id, _)| *id).collect();
        assert!(identities.contains(&"jq-as-map"));
        assert!(identities.contains(&"native-first/001"));
        assert!(identities.contains(&"native-first/006"));
        let mut sorted = identities.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), identities.len(), "duplicate hint identities");
    }
}
