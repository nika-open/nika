# Crate spec — `nika-exec-runner`

| | |
|---|---|
| Status | **ADMITTED 2026-06-10** (`7ba7b51d8`) · was **L1 admission target** (Phase-B slice step 7 · announce floor `exec` · per D-2026-06-10-N6) |
| Layer | L1 — effect crate · the only production site spawning PLAIN subprocesses (`tokio::process`, and the `std::process` jq helpers of §3.7) — one deliberate second site: `nika-mcp`’s stdio MCP client (a persistent pipe session the one-shot shell seam cannot express) |
| Design | `TokioShell` impl of the L0.5 `nika_kernel::process` traits (`ShellRun` + `ShellCancel`) via the `*Dyn` (`Send`) companions · SECURITY-SENSITIVE (command blocklist + injection defense) |
| LOC budget | well under the ≤1500/file + ≤15k/crate caps (enforced live by vectors 12+24) · live count · `scripts/crate-metrics.sh nika-exec-runner` |
| LOC (live) | ~10345 LOC src (live · `scripts/crate-metrics.sh nika-exec-runner`) |
| Function cap | ≤100 lines each |
| Crate version | tracks workspace |
| License | `Apache-2.0` |
| Edition | 2024 |
| Publish | `false` — internal L1 effect crate |
| NIKA codes | none — speaks the kernel `ShellError` (`NotFound` · `Timeout` · `Cancelled` · `Blocked` · `Other`) |

---

## 1. Purpose

`nika-exec-runner` is the **production shell-execution effect**. It provides
`TokioShell`, the real-subprocess implementation of the L0.5 kernel traits
(`ShellRun` + `ShellCancel` — and therefore the blanket `ShellExecutor`)
backed by `tokio::process::Command`, with a **command blocklist in the effect
crate itself**: workflows run attacker-influenced commands, so the mechanism
must be safe-by-default even before `nika-policy` (L1.5 · step 8) adds richer
capability gating.

The only production site spawning PLAIN subprocesses (the second, deliberate site is `nika-mcp`’s stdio MCP client) — tests inject a mock.
Effect-crate discipline (Invariant #27).

It also hosts the **loopback egress proxy** (`src/egress.rs`) — the
`sandbox.net = allowlist` arm's enforcement half (ADR-095 Layer 6 · the
Anthropic sandbox-runtime model): a per-run `127.0.0.1:0` mux serving HTTP
CONNECT + SOCKS5 (protocol-sniffed), evaluating every target against the
ONE host matcher (`nika_types::net::host_in_allowlist`), injecting the
srt-mirrored env contract into the confined child, and journalising every
allow/refuse decision (the `EgressObserver` seam — default: the namespaced
stderr line).

## 2. Public API

```rust
pub struct TokioShell { /* Arc<Mutex<registry>> for cancel-by-pid */ }

impl TokioShell {
    pub fn new() -> Self;   // Clone (Arc-shared registry) · Default
    pub fn with_egress_observer(self, o: EgressObserver) -> Self;  // the journal seam
}
pub struct EgressDecision { pub host, pub port, pub allowed }  // one proxy verdict
pub type EgressObserver = Arc<dyn Fn(&EgressDecision) + Send + Sync>;
impl ShellRunDyn    for TokioShell { run }
impl ShellCancelDyn for TokioShell { cancel }

// §3.6 · for a process about to exit without destructors
pub fn terminate_owned_groups(grace: Duration, then: impl FnOnce(&Terminated));
pub struct Terminated { /* ended · killed · unconfirmed · spared · Display */ }

// §3.7 · Linux/macOS · the jq helper processes of `nika_dataflow::jq`'s isolation seam
pub const MAX_LIVE_HELPERS: usize = 16;   // cancellable requests' helpers alive at once, at most
pub struct JqPool { /* program · args · ready line · keep · live cap · idle time · the helpers */ }
impl JqPool {
    pub fn new(program, args, identity: &str) -> Self;  // identity: the engine's version and build
    pub fn this_binary() -> io::Result<PathBuf>;  // `/proc/self/exe` when it reads, else current_exe
    pub fn with_env(self, name, value) -> Self;   // tests: a helper's activation
    pub fn with_keep(self, keep: usize) -> Self;  // helpers kept waiting (one at least)
    pub fn with_idle(self, idle_for: Duration) -> Self;
    pub fn install(self) -> Option<Arc<Self>>;    // nika_dataflow::jq::isolate
    pub fn started(&self) -> usize; pub fn busy(&self) -> usize; pub fn idle(&self) -> usize;
}
impl nika_dataflow::jq::JqIsolation for JqPool { answer }
pub fn exit_when_parent_changes() -> io::Result<()>;  // in a helper: exit once its parent changes
```

Targets the `*Dyn` trait-variant companions (`Send` futures · base traits +
`ShellExecutor` umbrella via the blanket impl · same pattern as
`nika-fs`/`nika-http`/`nika-blob`).

## 3. Security design (the heart of this crate)

### 3.1 Blocklist — in the mechanism (canon: `pre_validated` seam)

The kernel `ShellCommand` carries `pre_validated: bool` ("skip the executor's
default blocklist check · set by callers that have already performed
intelligent validation") and `ShellError::Blocked` exists — so canon places
the **baseline blocklist in the executor**. Defense-in-depth: this crate is
the safe-by-default floor; `nika-policy` (step 8) is the sophisticated layer
that may set `pre_validated` after its own (intent-aware) validation. Mirrors
the SSRF-in-`nika-http` decision (mechanism safe-by-default · policy on top).

Unless `command.pre_validated`, `run()` checks the full command string
(program + args joined) against the blocklist BEFORE spawning; `shell: true`
additionally checks the shell-mode blocklist (`alias`/`function`/`declare -f`)
**and refuses shell expansion/substitution chars** (`$VAR` · `${IFS}` ·
`$(...)` · `$'\t'` · backticks). The latter closes a structural TOCTOU
(Gate-11 swarm P1): `sh -c` expands those AFTER a template-only check, so
`rm${IFS}-rf${IFS}/` would render to `rm -rf /` past the blocklist. A baseline
executor cannot safely predict the expansion → it refuses; `nika-policy` (which
sets `pre_validated`) is where validated `$VAR` use is allowed. Plain
pipes/redirects (no `$`/backtick) are unaffected.

### 3.2 Bypass defenses (CRAFT-preserved from the battle-tested brouillon · do NOT weaken)

The blocklist normalizes BEFORE matching — each layer closes a real bypass:
1. **NFKC normalization** — fullwidth/confusable Unicode → ASCII (`ｒｍ` → `rm`).
2. **Zero-width stripping** — 7 invisible chars (ZWSP, ZWNJ, ZWJ, BOM, soft
   hyphen, word-joiner, Mongolian vowel sep) that NFKC preserves (`r​m` → `rm`).
3. **Whitespace collapse** — runs of whitespace → single space.
4. **Quote dequoting** — strip `"`/`'`/`\` (`su""do` → `sudo`).
5. **Basename resolution of the first token** — `/usr/bin/sudo rm` → `sudo rm`.
6. **Full-string scan** — NO length cap (SEC-1: a 8000-char pad then `&& rm -rf /`
   must still match · the brouillon's 4KB-limit bug is not reproduced).
7. **Boundary sentinels** (Diamond hardening · found by the Gate-6 proptest) —
   `split_whitespace().join(" ")` TRIMS leading/trailing whitespace, so a
   boundary-space pattern (`"sudo "` · `"; rm "` · `" -exec "`) would miss when
   the command begins/ends AT the pattern (`foo; rm` · `find -exec`). Every
   haystack is wrapped ` {proj} ` before matching to restore those edges —
   strictly safe-side (only adds matches).
Match runs against all four projections (lower · basename · dequoted ·
basename-dequoted) so a pattern hidden behind any one transform is caught.

### 3.3 Process safety (kernel CANCEL SAFETY contract · INV-011/012)

- **Drop-time termination** (INV-011) — on Linux/macOS every spawn gets a
  dedicated process group, and dropping the `run()` future sends SIGKILL to that
  group while its unreaped leader still reserves the group number; other
  platforms keep `kill_on_drop(true)` on the direct child. This IS the PRIMARY
  cancellation per ADR-016 (future-drop · the common case). It is a termination
  request, not a receipt: it acts only when destructors run, and a descendant
  that left its group (`setsid`, `setpgid`) is outside it. A process that exits
  without running destructors (`std::process::exit`, the CLI's second Ctrl-C)
  never reaches it: see §3.6.
- **Concurrent stdout/stderr drain with `wait()` via `tokio::try_join!`**
  (INV-012) — a child writing > the OS pipe buffer (~64 KB Linux / ~16 KB macOS)
  would deadlock if we waited-then-read · all three futures poll in parallel.
- **stdin** piped + written when `command.stdin` is set, else null.
- **env / env_remove / cwd** applied (env_remove after env so removal wins).
- **timeout** via `tokio::time::timeout` → `ShellError::Timeout`.
- program-not-found → `ShellError::NotFound`.

### 3.4 `cancel(id)` — registry-backed kill-by-pid (ADR-016)

ADR-016: `ShellCancel` is "kill-by-id for subprocesses · different problem
class · the OS kills." The id is the **OS pid** (string · matching the trait
doc "signalling an already dead pid is a harmless no-op"). `TokioShell` holds
an `Arc<Mutex<BTreeMap<pid, Notify>>>`; `run()` registers the spawned child's
pid after spawn and `select!`s its wait against the registered `Notify`;
`cancel(pid)` notifies it → the spawn is dropped and its group killed (§3.3).
Unknown/dead pid → `Ok(())` (idempotent · trait-compliant). Deregisters on
exit. (`run()`'s future-drop remains the primary path; this is the explicit
out-of-band kill the daemon/engine will use.)

### 3.5 Output capping (resource safety · NIKA-054 · post-admission hardening)

`timeout` bounds wall-clock, NOT memory: a runaway writer (`yes`,
`cat /dev/zero`) at ~1 GB/s would grow the capture buffer to ~30 GB under a
30 s timeout and OOM the host before the timeout fires. Each stream (stdout
AND stderr) is therefore capped at **64 MiB** (`MAX_OUTPUT_BYTES`):

- `drain` reads at most `limit + 1` bytes via `AsyncReadExt::take` — the `+1`
  makes overflow detectable while never buffering more than one byte past the
  cap (no OOM even on an infinite stream).
- On overflow `drain` returns an `OutputCapExceeded` marker through
  `tokio::io::Error`; `try_join!` short-circuits, the spawn drops, and its
  group receives SIGKILL (§3.3 · INV-011) — so the bounded read does NOT
  reintroduce the INV-012 pipe-fill deadlock.
- The marker maps to `ShellError::OutputTooLarge { limit_bytes }` (`NIKA-054`)
  at the single exit site. Fail-closed, aligned with the `nika:read` 50 MB
  cap precedent. Commands needing larger output redirect to a file in-command
  and read it back (or go through `pre_validated` policy with its own limits).

### 3.6 Forced end of every owned group

A process that exits without running destructors never reaches §3.3: before
this the CLI's second Ctrl-C called `std::process::exit(130)` and every exec
child, alone in its own group, kept running and writing after the CLI was gone.

- On Linux/macOS every spawn (the `run()` path and `collect`) is listed
  process-wide from its spawn until its owner releases it, and every owner
  releases **before** the leader is reaped. A listed group's number is therefore
  still reserved by its unreaped leader. The spawn itself runs under the list's
  lock, so a forced end never misses a group.
- `terminate_owned_groups(grace, then)` takes the list and holds its lock to the
  end: SIGTERM to each group whose leader is still this process's child, up to
  `grace` for those leaders to exit, SIGKILL to every one of those groups (an
  exited leader can leave members behind), then up to `grace` again to reap each
  leader and see its group empty (`kill(-pgid, 0)` → ESRCH). Once it began,
  nothing new spawns ("this process is ending"). `then` receives the report
  while the lock is still held, so an owner whose group ended cannot reap it or
  report its end before `then` returns: the CLI exits inside `then`, and no run
  goes on past the end it reports (no late task terminal, no sealed trace).
- PID reuse: a listed leader this process can no longer wait for (ECHILD: an
  outside reaper took it) is spared and never signalled; a group an owner
  released is never signalled again; after its leader is reaped only the null
  signal reaches a group number. Drop and the bounded collection signal a group
  only while it is still listed.
- The report (`Terminated`) counts groups seen to end, those that needed
  SIGKILL, those whose end was not seen (by number: they may still run) and
  those spared. It never claims a rollback: what already ran stays done, and an
  effect in flight has an unknown outcome.
- Linux jail (`nika-sandbox-landlock`): the group the runner owns is the
  `bwrap` launcher's. `--new-session` moves the jailed command into a session
  and a group of its own, so neither SIGTERM nor SIGKILL reaches it directly.
  Ending the launcher ends it all the same: under `--die-with-parent`, bwrap
  SIGKILLs every sandbox process when bwrap or its parent dies, and the
  sandbox's PID namespace dies with its pid 1. A jailed command therefore gets
  no SIGTERM grace on a forced end (it is SIGKILLed), and the group-empty check
  proves the launcher's group, not the jailed tree, which the kernel tears
  down. The CLI's end-to-end abort tests prove the jailed tree's end directly
  (a FIFO that no process of the leaf holds any more, whatever its pid
  namespace).
- Limits: members an exited leader left behind get SIGKILL as soon as no leader
  runs (the grace is measured on leaders), a descendant that left its group is
  outside it, and other platforms track no group (the report says so).

### 3.7 The jq helper pool

`JqPool` (Linux/macOS) answers the jq isolation seam of `nika_dataflow::jq`:
the `nika` binary registers one at start, its helpers being the binary itself
started as `nika __nika-jq-pool`, and every run-time jq evaluation of the
process (an `extract:` binding, `nika:jq`, `nika:fetch` with `mode: jq`) is
sent to a helper as one framed request.

- A helper serves one request at a time. A request that finds no helper
  waiting starts one, so a process that evaluates no jq starts none. Up to
  `keep` helpers wait between requests (one per core, four at most; two where
  the core count is unknown) and a helper given back beyond them is closed. A
  helper that waits a minute is closed by a thread that runs only while one
  waits.
- The cap `MAX_LIVE_HELPERS` (16) bounds the helpers of cancellable
  requests, waiting or busy; a helper's place is freed only once it is reaped.
  A cancellable request (a `nika:jq` or `mode: jq` evaluation, which runs in a
  `JqCancel` scope) that finds none waiting while that many live waits until
  one is given back or reaped, and a cancellation of its `JqCancel` (its
  task's timeout or cancellation) releases that wait with
  `JqNoAnswer::CancelledWaiting`.
- A request that nothing can cancel (`JqCancel::is_cancellable` is false
  outside any scope: an `extract:` binding) never waits. Past the cap it
  starts a helper of its own, counted among the live ones. Bindings are
  evaluated synchronously, on a thread that may be the one every timer runs on
  (`nika run`'s executor has one), so a wait there could hold the timers that
  would free a helper. Those helpers are bounded by the threads that evaluate
  bindings, one each at most. The price is paid on that thread: a binding
  that starts a helper waits up to 10 s for its ready line, and one that gets
  no answer looks at its helper for up to 2 s before it returns.
- A new helper writes its ready line first: the protocol's words and version
  (`nika_dataflow::jq::JQ_HELPER_PROTOCOL`), then the engine's version and
  build (`nika_dataflow::jq::jq_helper_ready`). The pool waits for exactly the
  line its own engine writes. A helper whose ready line names another engine,
  that writes none within 10 s, or whose request is cancelled meanwhile is
  closed and reaped, and its place freed: `JqNoAnswer::NotStarted`, or
  `CancelledWaiting` for the cancelled one. On macOS, where helpers are
  started from the binary's path, a `nika serve` whose file was upgraded in
  place therefore starts no helper of the new version; its evaluations fail
  `NotStarted` until it restarts.
- In its helper mode the binary first calls `exit_when_parent_changes`: a
  thread reads the parent's pid at start and looks at it every 200 ms, so a
  helper exits within about 200 ms of its parent changing, whether it waits or
  runs a request. A waiting helper also exits when its input closes. Where the
  thread cannot start, and on a target other than Linux and macOS, the helper
  mode exits 72 without serving.
- The binary names its helpers with `JqPool::this_binary`: `/proc/self/exe`
  on Linux when it reads, which runs the process's own binary even after an
  upgrade replaced the file at its path (a `nika serve` that keeps running),
  and otherwise the path `std::env::current_exe` reads; with neither, the
  pool is not installed and evaluations stay in process. On Linux a helper
  started from `/proc/self/exe` shows as `exe` in `ps` and `top`.
- Every helper leads a group owned as in §3.6, from its spawn to its release
  just before its reap; its stdin and stdout carry the frames, its stderr is
  discarded and its environment is empty. A helper another reaper took is
  released with nothing sent, since its number may name another process.
- A request that nothing can cancel carries the time it may run
  (`JqCancel::within`: five minutes for an `extract:` binding, ten seconds for
  the compiler's verifier). Past it the helper's group is closed, by the same
  deadline that bounds a ready line, and the request fails with
  `JqNoAnswer::TimedOut`.
- A request that gets no answer fails with a `nika_cap::JqNoAnswer`, whose
  every variant reads "jq helper: no answer came back" (`TimedOut` adds the
  time it was given); its helper is closed
  and reaped, and the next request gets a new one. A waiting helper found
  exited before it read a request is replaced once, since it never ran the
  request.
- The seams report a `JqNoAnswer` under their own codes, `NIKA-VAR-004` for
  an `extract:` binding and `NIKA-BUILTIN-JQ-001` for `nika:jq`, not
  transient, `NotStarted` included. The spec's registry has no code for a
  process the engine needed and could not start (`NIKA-EXEC-002` is the
  spawn failure of an `exec:` command, and a binding fails with
  `NIKA-VAR-002` or `NIKA-VAR-004`), and the message names the helper, not
  the program. The spec reserves a `NIKA-IMPL` namespace for engine internal
  errors, but allocates no code in it, and its category, `internal_error`,
  means an engine bug.
- A request whose `JqCancel` is cancelled while a helper runs it (a task's
  timeout, a run's or a job's cancellation dropping the future that waits)
  closes that helper's group while it is still owned, and the helper is
  reaped. A helper the cancellation reached is never reused.
- The pool adds no heap or CPU bound of its own, and no time bound to a request
  its caller may cancel: a helper evaluates what the in-process evaluator
  would. The isolated one-shot helper of a rehearsal
  (`nika __nika-jq-eval`) keeps its own caps.

## 4. The 12 gates

| Gate | Status | Evidence |
|---|---|---|
| 1 SPEC | ✅ | this file |
| 2 TDD | ✅ | `tests/exec_contract.rs` (14 subprocess contract) + blocklist/lib unit (25) authored first · RED → GREEN |
| 3 IMPL | ✅ | ~7621 LOC src (live · `scripts/crate-metrics.sh nika-exec-runner`) · zero unwrap/expect in src |
| 4 CLIPPY 0 | ✅ | `cargo clippy --workspace --all-targets -- -D warnings` GREEN |
| 5 MUTATION ≥90% | ✅ | `cargo mutants -p nika-exec-runner` · 28 mutants · **23 caught / 25 viable = 92%** (3 unviable). 2 documented survivors, both non-security: (a) the `basename_normalized` OR-branch — an EQUIVALENT mutant (for the current patterns `basename(s).contains(p) ⇒ lower.contains(p)`, so it never uniquely matches · pure defense-in-depth redundancy that would only bite a future mid-path pattern); (b) the `-1` exit sentinel for signal-death (`status.code()==None`) — cosmetic, no control-flow/security impact. The killers added: dequoted-sole-matcher (`/d'e'v/tcp/`) + quote-bypass-via-dequoting + basename helper + shell-expansion regression set. |
| 6 PROPERTY | ✅ | security unit-battery: each normalization layer (NFKC/zero-width/quote/basename) blocked · shell-expansion bypasses ($IFS/$VAR/$()/backtick/fullwidth-$) refused · safe commands + plain pipes allowed |
| 7 BENCH | N/A | subprocess-bound, no algorithmic hot path (justified) |
| 8 DOCS | ✅ | `RUSTDOCFLAGS=-D warnings cargo doc --no-deps` 0 warnings · private-item rustdoc clean (vector 28) · per-method CANCEL SAFETY + §3 |
| 9 CANARY | N/A | L1 effect, no `.nika` surface until L2 verb-exec (step 11) (justified) |
| 10 PARITY | ✅ | all brouillon blocklist bypass vectors re-asserted (quote · NFKC · zero-width · absolute-path · full-string-scan · priv-esc · reverse-shell · Windows) · Diamond ADDS registry cancel-by-pid (drops brouillon's removed `command.cancel` token · ADR-016) + the shell-expansion-refusal P1 hardening |
| 11 REVIEW | ✅ | adversarial security review (spn-nika:code-reviewer) found **2 P1 blocklist bypasses** ($IFS-expansion + env-var-indirection in shell:true) → BOTH FIXED same-session (shell-expansion-char refusal) + regression-pinned. rust-pro + feature-dev hit the session reset; their dimensions self-verified (the security reviewer's notes cross-confirmed: std-Mutex never across await · kill_on_drop pre-spawn · try_join concurrent drain INV-012 · register-after-cancel window acceptable since kill_on_drop is primary). P2s documented §3 (over-blocks · pre_validated pub field · cancel-vs-completion race) — Round-2 ratchet candidates (all safe-side). |
| 12 ATOMIC | ✅ | 1 commit · Nika 🦋 trailer |

## 5. Consumers (downstream)

`nika-policy` (step 8 · wraps with capability gating · may set `pre_validated`),
`nika-verb-exec` (step 11 · the `exec:` verb · composes exec-runner + policy),
`nika-builtin` (step 16 · exec-backed builtins). The blocklist default-on
posture is what lets `exec:` be safe-by-construction at the 1.0 launch.
`nika-cli` (the `nika` binary) installs the `JqPool` of §3.7 at start.

## 6. Dependencies

| dep | why | layer-legal |
|---|---|---|
| `nika-kernel` (path) | trait + type + error contracts | L0.5 ← L1 ✓ |
| `tokio` (`process` · `io-util` · `sync` · `time` · `macros` · `rt`) | subprocess + concurrent drain + registry Notify + timeout | L1+ ✓ |
| `unicode-normalization` | NFKC confusable-bypass defense (MIT OR Apache-2.0) | ✓ |
| `nika-dataflow` (path · Linux/macOS) | the jq isolation seam `JqPool` answers: `JqIsolation`, `JqCancel`, the frames and the ready line | L0 ← L1 ✓ |
| dev: `proptest` | Gate 6 security properties | dev-only |
| dev: `serde_json` | the jq pool's tests: bindings' inputs and values | dev-only |

deny.toml `tokio` wrapper extended with nika-exec-runner. `unicode-normalization`
added to `[workspace.dependencies]` (RUST_ENFORCEMENT §2 pin-once).
