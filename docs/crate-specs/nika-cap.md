# Crate spec — `nika-cap`

| | |
|---|---|
| Status | **PLANNED** — Gate 1 (this document) authored 2026-07-03, prior to TDD. Target tag `v0.93.0` per `ROADMAP.md`. |
| Layer | L0 — pure, zero I/O, zero async |
| Design | A pure vocabulary + set-algebra crate: the declared capability boundary (`permits:`, spec `01-envelope.md` §permits) as data + the "fits" predicate over it. No AST types, no workflow coupling. |
| LOC budget | ≤600 src (target ~480), ≤800 hard cap — sized against the closest L0 sibling, `nika-event` (~462 LOC), not against `nika-schema` (a monolith by different design constraints, see §2) |
| File cap | ≤2,500 LOC each (max file here ~150 — well under) |
| Function cap | ≤100 lines each |
| Crate version | tracks workspace (`0.93.0` at admission) |
| License | `Apache-2.0` |
| Edition | 2024 |
| Publish | `false` — foundation crate, never on crates.io (ADR-017), same as `nika-schema`, `nika-event` |
| Extraction source | `crates/nika-schema/src/types/permits.rs` (171 LOC, moved) + the pure fragment of `crates/nika-schema/src/check/permits_fit.rs` (~120 LOC of the 828-LOC file, moved) |
| NIKA codes | **none** — see §7 |

---

## 1. Purpose

The current crate also owns pure builtin argument-shape checks. The
`fetch_response` module validates the closed single-fetch response policy
defined by `nika-spec stdlib/builtins-v0.1.md`: the checker defers unresolved
expressions while still checking literal siblings, and the builtin consumes
the strict resolved parser. A parsed status list grants no network authority.
The shared size bound and traverse exclusions live in `nika-types::net`.

`nika-cap` is the canonical home for the **declared capability boundary**
vocabulary — the `permits:` block (spec `01-envelope.md` §permits): the
workflow author's entire blast radius, declared in-file, as data (`Permits`,
`FsPermits`, `NetPermits`, `ExecPermit`), plus the **pure "fits" predicate**
over that data (`allows_exec` / `allows_program` / `allows_tool` /
`allows_host` / `allows_path`, and the set-algebra `union`/`intersect`
lattice operations over two boundaries).

It does **not** own:

- **The "escapes" diagnostic surface** (walking a `RawWorkflow`'s tasks,
  classifying each builtin's literal effect, producing `CapabilityEscape`
  findings with task ids / spans / machine-applicable fixes). That stays in
  `nika-schema::check::permits_fit` — it is inherently AST-coupled (needs
  `RawAction`, `RawInvokeAction`, `RawCommand`) and workflow-specific
  (diagnostic context), not a generic capability-token concept.
- **Runtime enforcement** (`nika-builtin::FsBoundary`, `nika-http::NetBoundary`).
  Both are I/O-resolved (symlink + `..` canonicalization against the real
  filesystem / DNS), a fundamentally different algorithm from the static
  lexical-only check `nika-cap` performs, and both are correctly already
  decoupled from the `Permits` type (they consume raw `Vec<String>` glob
  lists). What they share from here is pure: the walk of a grant's name over a
  disk the caller describes, and the words of a refusal (`grant_path.rs`, §3.3).
- **Capability *inference*** (`nika-schema::check::infer_permits` — synthesizing
  the tightest boundary from a workflow's observed effects). That module
  becomes a *consumer* of `nika-cap`'s types (it constructs a `Permits`
  value), not a thing `nika-cap` needs to know about.

### Why this crate exists now (not before)

Three call sites today independently reimplement fragments of the same
glob-matching algebra: `permits_fit.rs` (`host_allowed`/`path_allowed`),
`declass.rs` (its own private `host_glob_matches` + `host_within_permits`,
doc-commented "*mirrors the permits-fit host matcher — same semantics on
both sides*" — an unenforced parity claim), and the type definitions
themselves living inside the 15k-LOC `nika-schema` monolith with no
independent test surface. Per ROADMAP.md this is also explicitly the next
L0-completion crate (`0.93.0` — 40/42) ahead of `nika-pck-contracts` and
`nika-binding-types`, and the natural landing spot for the **future**
`nika-policy` (L2, design-locked per `crate-layer-registry.md`) to consume
the boundary vocabulary **without pulling in the whole parser** the way
`nika-runtime` currently must (it already depends on `nika-schema` for
`RawAction`/`RawCommand`, so this crate does not reduce *its* transitive
footprint — but `nika-policy` and any future capability-aware crate get a
genuinely tiny, dependency-light L0 leaf instead).

---

## 2. Layer + LOC budget + cap strategy

**Layer:** L0 — zero I/O, zero async, zero tokio. Verified identically to
`nika-schema`'s own L0 constraint (no `std::fs`, no `std::net`, no `tokio`).

**LOC budget:** ≤600 src (hard cap 800). This is **not** sized against
`nika-schema` (a 15k-LOC monolith with a different design mandate — see
`nika-schema.md` §2 "why 1 crate, not split"). It is sized against the
closest-shaped sibling, `nika-event` (~462 LOC: pure vocabulary + a handful
of predicate methods, zero AST coupling, zero I/O). `nika-cap` is smaller in
kind: 4 DTOs + ~9 predicate/algebra methods + 2 free glob helpers.

**Cap strategy if approaching 600:** there is no plausible growth path
inside this crate's scope (the vocabulary is closed by the spec's
`permits:` shape — `fs`/`net`/`exec`/`tools`, 4 categories, frozen). If a
5th category is ever added to the spec, it lands additively (new
`Option<T>` field on `#[non_exhaustive] Permits`, new `allows_*` method) —
no escape-hatch table needed, unlike `nika-schema`'s.

---

## 3. Public API surface

### 3.1 The declared boundary (`permits.rs` — moved verbatim from `nika-schema/src/types/permits.rs`)

```rust
/// The declared capability boundary (spec `01-envelope.md` §permits).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Permits {
    pub fs: Option<FsPermits>,
    pub net: Option<NetPermits>,
    pub exec: Option<ExecPermit>,
    pub tools: Option<Vec<String>>,
}

impl Permits {
    #[must_use] pub fn new() -> Self;                 // permits: {} — pure compute
    #[must_use] pub fn allows_exec(&self) -> bool;
    #[must_use] pub fn allows_program(&self, program: &str) -> bool;
    #[must_use] pub fn allows_tool(&self, tool: &str) -> bool;
    #[must_use] pub fn covers_tool_pattern(&self, pattern: &str) -> bool;
    #[must_use] pub fn tool_grants<S: AsRef<str>>(&self, asked: &[S]) -> Vec<ToolGrant<'_>>;
}

/// What the `tools:` list says of an entry a workflow asks for.
#[non_exhaustive]
pub enum ToolGrant<'a> { Granted, Denied(&'a str), Outside }

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct FsPermits {
    #[serde(default)] pub read: Vec<String>,
    #[serde(default)] pub write: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct NetPermits {
    #[serde(default)] pub http: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum ExecPermit { No, Any, Programs(Vec<String>) }

/// Tool-id glob match, the `permits.tools` reading of spec 02: a `*`
/// anywhere matches any characters except `/` and `:`, a `**` matches any
/// characters, the bare `*` admits every tool. The one tokenizer of the
/// agent whitelist (`ToolWhitelist`) reads each pattern.
#[must_use]
pub fn glob_matches(glob: &str, value: &str) -> bool;
```

**`tools` is an ordered list, read as an agent's `tools:`** (`ToolWhitelist::of_grants`, the
same matcher; only the bare `*` differs, which a grant reads as every tool): a `!` line denies,
the last line that matches decides, and a list of `!` lines alone grants nothing. `tool_grants`
answers for each entry of an agent's list or for one tool id: `Granted`, `Denied` with the `!`
line, or `Outside`. The check and the dispatch gate read `Denied` before the exemption of a
pure-compute builtin, which needs no grant and is denied all the same by a line that names it.

**Every derive is preserved byte-for-byte** from the current
`nika-schema` definition. This is load-bearing for §6 (the non-breaking
migration) — any drift in derives changes the `#[non_exhaustive]` /
`Serialize` surface and would show as a real `cargo public-api` diff
instead of a no-op re-export.

### 3.2 The "fits" predicate over literal atoms (`fit.rs` — NEW pub surface, logic moved from `nika-schema/src/check/permits_fit.rs` private fns)

```rust
impl Permits {
    /// Whether `host` matches the declared `permits.net.http` allowlist.
    /// Default-deny: an omitted `net` block forbids all hosts.
    #[must_use] pub fn allows_host(&self, host: &str) -> bool;

    /// Whether `path` matches the declared `permits.fs` allowlist for the
    /// direction (`write` selects `fs.write`, else `fs.read`). Default-deny:
    /// an omitted `fs` block forbids all paths. Traversal-safe: BOTH sides
    /// are lexically normalized (`.`/`..` folded) before comparison, so a
    /// `..` that climbs OUT of the glob's literal prefix does not
    /// string-match it. (This is the STATIC half only — the runtime
    /// canonicalize-then-confine check remains required for symlinks and
    /// `${{ }}`-built paths.)
    #[must_use] pub fn allows_path(&self, path: &str, write: bool) -> bool;
}

/// Gitignore-style path glob match — supports `**` (any number of
/// segments) and `*` (any run of characters within one segment, as many
/// times as the segment writes it). A one-segment pattern (`*`, `*.*`,
/// `v*`) never matches the parent segment `..`. `?` and `[`…`]` are
/// literal characters. Conservative: when in doubt it does NOT match.
#[must_use] pub fn path_glob_matches(glob: &str, path: &str) -> bool;

/// Fold `.`/`..` segments textually, preserving a leading `/` or `./`.
#[must_use] pub fn lexically_normalize(path: &str) -> String;
```

`allows_host` depends on `nika_types::net::host_glob_matches` — the **same**
matcher `nika-http` enforces at runtime (already a shared dependency
today; zero new coupling, preserves the existing "check-time and run-time
verdicts can't drift" guarantee documented in `permits_fit.rs`).

### 3.3 The lattice operations (`algebra.rs` — NEW)

```rust
impl Permits {
    /// The loosest boundary that admits everything either operand admits
    /// (join). Component-wise list union for `fs`/`net`/`tools`; where a
    /// `tools` list holds a `!` line the join may admit a tool one side denies;
    /// `exec` takes the more-permissive of the two tri-states
    /// (`No < Programs(A∪B) < Any`).
    #[must_use] pub fn union(&self, other: &Self) -> Self;

    /// A boundary that admits only what BOTH operands admit (meet). For the
    /// glob planes (`fs.read` · `fs.write` · `net.http` · `tools`) it keeps
    /// every pattern of either side that a pattern of the other side
    /// contains, at the narrower spelling; `env` and `exec` programs meet
    /// by exact name; `exec` takes the less-permissive of the two (`No`
    /// absorbs; `Programs(A) ∩ Programs(B)`; `Any ∩ X = X`).
    #[must_use] pub fn intersect(&self, other: &Self) -> Self;
}
```

**Containment (`subsume.rs`).** Each glob plane decides « every value the
narrow pattern admits is admitted by the wide one » in the reading of the
matcher it is enforced with: path globs as `glob_admits` walks them after
`lexically_normalize` (`./` and `//` folded, byte case, `*` within one
segment, `**` across any depth), hosts as `host_glob_matches` (ASCII case
folded, a leading `*.` subdomain wildcard), tool ids as `glob_matches` (a
`*` anywhere stopping at `:` and `/`, a `**` crossing both). A path pattern that leaves the
workspace (`path_leaves_workspace`: absolute, `~`/`$HOME`-anchored, climbing)
or names any `..` segment meets by exact spelling only: the run resolves it
against the host, the operator home or a symlink, which no lexical
comparison sees; two absolute patterns whose links are already followed
compare by name (`resolved_glob_contains`). Two patterns that overlap without
either containing the other (`*.csv` · `report*`) still meet to nothing.

Where either `tools` list holds a `!` line (`tool_whitelist/lists.rs`), the meet is one ordered
list: the side the other one holds whole, else each pattern both sides grant followed by the `!`
lines that take back a tool of it; then every `!` line that denies all it names, and one line for
each pure builtin either side denies. It is the same list in both orders.

The result is a sound under-approximation (`intersect(a,b).allows(x)` ⟹
`a.allows(x) && b.allows(x)`) and order-independent as a set. A composed call
uses it for the axes whose values are names: `net`, `tools`, `exec`, `env`.

**File grants are judged by place (`grant_path.rs`).** The words of a file
grant do not say where it leads, so the meet of two texts never decides what a
called workflow opens. The run keeps every file's own block (`Lineage`: the
child's `FileGrants`, then one per caller, the root's first) and judges the
place a path leads to, every link followed, against each of them: at each file
operation (`nika-builtin` `FsBoundary::under`) and for each grant a child's
`exec:` jail opens (`nika-exec-runner` `spec_of_called`). A child reaches a
place only where its own file and every file above it grant that place, whatever
the spelling of each: `/srv/data/**` in the parent holds `/srv/data/x.txt`,
`./data/x.txt` and, on macOS, `/private/tmp/…` where it says `/tmp/…`.

What a grant itself names (its identity, NEP-0009 law 1):

- a grant written relative to the project and staying in it names a place below
  the project root with no link followed (`named_place`): a linked folder on
  its way, which a cloned repository can carry, reaches nothing the grants do
  not name themselves. The project root may itself stand under a link.
- an absolute grant, a home-anchored one and one that climbs above the project
  (`../x`) keep their linked folders, since their author wrote the whole way;
  the last name stays as written. **Known limit:** a folder of such a grant
  replaced by a link after the grant was written moves the grant with it.
- a write replaces the link it is asked for, so it needs a grant of the link's
  own name beside one of the place the link leads to.

One function says where a path lands (`landing`): the place it reaches once each
folder it names and lacks is made, read name by name. A link is followed by its
own words where it stands, whether it leads somewhere yet or not, and a `..`
climbs from where the names before it lead. Every tool and every jail judges with
that one answer. A path it cannot follow to its end (links that turn in a circle,
a `..` out of a folder nobody may look into) names no place: it is refused, and a
grant that names one admits nothing. A program's grant whose own last name is a
link to nothing opens nothing, and no folder is made through it. The grants of a
program are judged again once the folders of its write grants are made, just
before it starts: where that link leads somewhere by then, the grant is judged
there. A write also makes the folders its path climbs out of (`new` in
`./new/../a.txt`): each lies in a folder a write grant names, as the folders on
the way to a file do, or the write is refused.

A grant whose name and place differ stands only where another grant of the same
access names that place. Two grants of a program never stand, whatever is
granted beside them, since the jail could not use them: a write grant with a
link on its way, and a grant of one file whose name is a link. They are written
as the place itself.

`PathRefusal` is the one sentence of every such refusal: what was asked, the
link and where it leads, the file that does not grant it, and what to do
(`Remedy`). It offers an entry only where that entry opens the place and nothing
wider. No entry is offered for:

- a place no grant opens (a `.nika/state` folder, the engine's own folder, the
  project's own Nika files for a program that writes), and a state folder whose
  way holds a link: the sentence names the link and where it leads;
- a place whose name a grant would read another way or would not show (`*`,
  `"`, a control character, an invisible one);
- a folder of keys, or the home folder whole, that a link leads to: the
  sentence names it and says to look at the link first.

Where a link of the project leads out of it, the sentence says to look at the
link before the entry it offers: a cloned repository can carry one. A walk and a
file named by its own bytes are offered the folder with all it holds (`/**`), and
a program with several refused grants is told each of them in one refusal.

**What the check says.** `names_hold` answers for a judge that reads no disk:
two spellings of one kind settle (`Some`), a grant of another kind that may
name the same place does not (`None`), and the composition lane refuses on
`Some(false)` alone for the files above. The child's own block is judged as the
child's own check judges it (`allows_path`), since a run starts no child that
check refuses. A file opened by the names of the boundary all the files share
(the script of an interpreter, an image shown to a seat) still needs one grant
inside the other. A door that knows the project folder adds, as advice, what a
run started there would refuse, and the entries in use there although nothing
spells them, which no scan then calls unused (`nika-service-execution`
`places_of`, `CheckReport::note_places`).

**Residual.** The judgment and the open are two steps on the host file plane: the
residual NEP-0009 law 6 declares stays as it is.

**Why ship these now with no wired caller** (FCI-001 "kernel traits
upfront, implementations deferred" spirit — already this codebase's own
pattern): `intersect` is exactly the ceiling-composition primitive a future
`nika-policy` (L2, design-locked) needs ("workflow declares X, operator
policy allows Y, effective = X∩Y") and `union` is the natural dual for
combining declared boundaries across included sub-workflows. Shipping
the pure algebra today, unwired, costs ~110 LOC and mirrors the
reservations this codebase already carries for `InferRequest`/`CatalogEntry`.
Wiring either into `nika-policy` is explicitly **out of scope** for this
admission.

### 3.4 The jq std shadows and their probe set (`expr.rs`)

`JQ_STD_SHADOWS` (`src/jq_std_shadows.jq`) is the one text every jq consumer
chains after jaq-json, beside `JQ_CLOCK_DEFS`: the `nika:jq` builtin, output
bindings, the static checker and the compile verifier. It holds the
runtime's corrections to jaq's std:

- `scan(re; flags)` and `scan(re)` are global, as jq defines them (jaq-std
  3.0.x yields the first match only), and a match of a regex with capture
  groups yields the array of the capture strings, as jq 1.7 does, where the
  whole match was yielded before.
- `IN(s)` and `IN(src; s)` are jq 1.7's membership tests, which jaq-std
  3.0.x does not define: `IN(s)` holds when the input is one output of `s`,
  `IN(src; s)` when one output of `src` is one output of `s`.
- `tonumber` emits exactly one finite number. A number operand is kept; a
  text is read with `fromjson` and must hold one JSON number. Empty or
  whitespace-only text, several values, non-numbers, NaN, `Infinity`,
  `-Infinity` and an overflowing text such as `1e400` fail. A non-finite
  value fails with `tonumber: not a finite number` before any predicate,
  comparison, sort, minimum, maximum or aggregate reads it, and the message
  prints no cell text. An explicit `try` or `?` still owns its skip policy.

Named limits: `fromjson` is unchanged and still reads NaN, the infinities and
overflowing decimals, and values a program computes (`infinite`, `1 / 0`,
`pow(10; 400)`) are not guarded. A text that is not JSON fails with the
reader's own message, which quotes the text; naming the field or column
belongs to the programs the typed compiler emits. jaq leaves out a capture
group that takes no part in a match, where jq yields `null` for it, so
`scan` yields fewer captures for such a match (`"a ab" | [scan("a(b)?")]` is
`["a",["b"]]` here and `[[null],["b"]]` in jq), and the whole match when no
group took part.

`JQ_STD_SHADOW_PROBES` (`src/jq_std_shadows_probes.json`) is data, not
behaviour: `shadows` lists each definition the text defines (`name/arity`),
and each probe holds a program, its input and either its one output or an
error text the consumer's refusal contains. The three evaluators run every
probe; the checker compiles every program and loads every shadow. Both are
additive constants, and the crate keeps no jaq dependency.

`jq_error_within_bound(message)` (`jq_error.rs`) is the bound a run keeps on
the message of a jq runtime error. jq quotes the value it failed on whole
(`cannot use <value> as string`), and a value has no bound: a message over 240
characters keeps its first 200 and its last 40, an ellipsis between them, and
states its length. The two evaluators of a run call it, the `nika:jq` builtin
and a task's `extract:` bindings; the compiler's verified transform, which
runs a program over the example its seat wrote, reports jq's message as it is.
The function reads text only, so the crate still keeps no jaq dependency.

`JqNoAnswer` (`jq_helper.rs`, `#[non_exhaustive]`) is the error of a jq
evaluation sent to a helper process that got no answer: no helper could start
(`NotStarted`), the helper closed its output before a whole answer
(`Closed`), it wrote bytes that are no answer (`Unreadable`), or the
evaluation was cancelled while a helper ran it (`Cancelled`) or before one
was free (`CancelledWaiting`), or one nothing can cancel still ran after the
time it was given (`TimedOut { seconds }`). Every variant displays the same
message, "jq helper: no answer came back", and `TimedOut` adds how long it was
given and where a longer program goes; the variants are for the code that
handles them. The seams report it under their own codes, `NIKA-VAR-004` for an
`extract:` binding and `NIKA-BUILTIN-JQ-001` for `nika:jq`. The pool that
produces it is `nika_exec_runner::JqPool`
([exec-runner](nika-exec-runner.md) §3.7); the crate keeps no process
dependency.

---

### 3.5 Task-bound filesystem arguments (0.123 compiler slice A2)

`unbound_fs_args(tool, args, reads, writes) -> Vec<String>` is a pure query over one
call and its task's stated reach. It returns findings for recognized, present filesystem
slots that do not match the appropriate read/write list; `edit.path` must match both.
Primary slots and directions come from `builtin_effect`; the same owner also checks
`image_fx.input`, each `image_compose.inputs[]` element, `chart.data.path`,
`image_generate.image`/`images[]`/`mask`, string `decide.bundle` and
`fetch.multipart[].path`. Present nonliteral, empty or malformed
recognized slots are findings rather than silently omitted. Inline chart rows, an inline
decision bundle and text multipart parts do not acquire filesystem meaning.

Matching folds one leading `./` and otherwise compares exact text. A glob slot is matched
as its stated pattern, and `output_dir` as the stated directory; this is not glob inclusion,
general lexical normalization, filesystem resolution or a permits query. The helper does
not independently enumerate the chart's derived `.vl.json` sibling; its existing derivation
remains `chart_vl_sibling`. Findings name rules/slots without repeating proposed path values.

`read_slot_paths(tool, args)` and `write_slot_paths(tool, args)` project the same slot list
(one private enumerator feeds all three) onto where one call may read or write a file:
each present slot becomes a `SlotPath::Literal { path, descends }` (a glob pattern as its
walk root, descending; `grep.path` and an `output_dir` descend), and a template, a
non-string, an empty string or a malformed read container becomes `SlotPath::Unknown`.
The read side adds the root a `grep` without `path` searches (`.`, descending); the
write side adds the chart's `.vl.json` sibling. The content-taint pass of `nika-check`
reads them for its file channel: a builtin read of a path an earlier tainted write may have
reached carries that content on (NIK-273 follow-up). Neither grants authority.

Before fills, the Sketch door in `nika-compile-cognition` uses `required_fs_directions` to
check unconditional read/write reach and `unbound_fs_args` to check graph-derived filesystem
arguments. After fills, it checks present recognized filesystem arguments again before
candidate serialization. Optional slots and inline data are not made mandatory.
This query neither grants authority nor changes `builtin_effect`, inference or runtime
enforcement. It is not a complete argument validator, an exhaustive census of runtime I/O,
or an interpretation of arbitrary MCP arguments. Required arguments, callable shapes,
Check, request fidelity and runtime admission retain their existing owners.

### 3.6 Regular file removal (`nika:remove_file`)

`builtin_effect("nika:remove_file")` is the exact-path filesystem write
`Fs { path_arg: "path", reads: false, writes: true, recursive: false,
walk_root: false }`, and the coarse effect vocabulary names it `write` +
`tools`: a read grant never covers it and no directory walk is implied. The
static shape rule refuses, before templating, a non-object argument set, a
non-string `path`, and a literal path that names no regular file (empty, a
trailing separator, a final `.` or `..`, a root or prefix without a file
name); a templated path is deferred to the runtime's identical raw-shape
check. The rule is lexical: wildcard-looking characters and a POSIX
backslash are ordinary name characters, and nothing is trimmed.

### 3.7 Composition reads (`nika:image_compose`)

`builtin_effect("nika:image_compose")` is the `out` write, like `image_fx` and
`chart`; `required_fs_directions` requires both a read and a write.
`secondary_read_slots(tool, args)` lists the read slots the single `path_arg`
leaves out, each as `(slot, value)`: every `inputs[k]` element of
`nika:image_compose`, and one `inputs` slot when the list is templated or
malformed, so a consumer never mistakes a hidden read set for an empty one.
Check, inference and the drift scan read this one list; `unbound_fs_args`
binds each element to the task's stated reads. Every other tool returns none.

### 3.8 The host synthesizer names (`system_voice.rs`)

`SYSTEM_VOICE_SAY` (`/usr/bin/say`), `SYSTEM_VOICE_ESPEAK` (`espeak-ng`),
`system_voice_program()` (the program a `provider: system` call starts on
this build's OS, or `None`) and `starts_system_voice(tool, args)` (a literal
`provider: system` on `nika:tts_generate`) are the one home for the names
the composition root probes and `nika check` prints. They grant nothing: the
builtin starts the program itself, never through `exec:` or `permits.exec`.

## 4. Module structure with LOC estimates

```
crates/nika-cap/
  Cargo.toml
  src/
    lib.rs          (~40 LOC  — crate docs, re-exports, no logic)
    permits.rs       (~200 LOC — Permits/FsPermits/NetPermits/ExecPermit
                                 + allows_exec/allows_program/allows_tool
                                 + glob_matches; moved from nika-schema)
    fit.rs            (~140 LOC — allows_host/allows_path
                                 + path_glob_matches/lexically_normalize;
                                 moved+generalized from permits_fit.rs)
    algebra.rs         (~110 LOC — union/intersect; NEW)
  tests/
    algebra_properties.rs   (~150 LOC — the proptest suite, §8)
```

LOC summary: ~490 src (within budget), tests separate per the Gate 2/6
convention already used by `nika-schema`.

---

## 5. Dependencies

```toml
[dependencies]
nika-types = { path = "../nika-types", version = "0.93.0" }  # host_glob_matches — shared with the nika-http runtime matcher, zero drift
serde      = { workspace = true, features = ["derive"] }

[dev-dependencies]
proptest   = { workspace = true }
serde_json = { workspace = true }   # serde round-trip regression (Permits ⇄ JSON)

[lints]
workspace = true
```

### L0 constraint verification

- Zero I/O: no `std::fs`, no `std::net`, no `tokio`.
- Zero async.
- `nika-types` is the foundation leaf (no deps) — a safe L0→L0(leaf)
  downward dependency, identical to `nika-schema`'s existing pattern.
- No `url` crate: `url_host()` (extracting a host from a builtin's literal
  URL arg) stays in `nika-schema` — it is inherently coupled to
  `RawInvokeAction`/`literal_arg` extraction, not a boundary-fits concept.

---

## 6. The migration (additive, zero breaking change)

**Constraint**: every existing caller must keep compiling and passing,
unmodified, unless explicitly migrated as a follow-up. The mechanism is a
**re-export at the identical module path**.

### Step 1 — scaffold `nika-cap`, move `permits.rs` verbatim

Add `"crates/nika-cap"` to workspace `members`, add `layers.nika-cap =
"L0"` to `Cargo.toml` (`docs/architecture/crate-layer-registry.md` L0
bracket gets a new entry). Move
`Permits`/`FsPermits`/`NetPermits`/`ExecPermit`/`glob_matches` into
`nika-cap/src/permits.rs` **byte-identical** (same derives, same doc
comments, only visibility of `glob_matches` widens `pub(crate)` → `pub`).
Port the 3 existing inline tests unmodified.

### Step 2 — add `fit.rs`

Move `host_allowed`/`path_allowed`/`path_glob_matches`/`lexically_normalize`
out of `nika-schema/src/check/permits_fit.rs`, generalize the two
`Permits`-taking private fns into public methods (`allows_host`,
`allows_path`), write **new** direct unit tests for them (today they are
only exercised indirectly through `scan_escapes(parse(yaml))` — this
extraction is the first time these functions get tested in isolation:
a net testing improvement, not just a move).

### Step 3 — add `algebra.rs` + the proptest suite (§8, NEW code)

### Step 4 — wire `nika-schema` as a thin re-exporter

```rust
// crates/nika-schema/src/types/permits.rs — AFTER
//! Re-exported from `nika-cap` (extracted — the canonical home for the
//! `permits:` capability-boundary vocabulary). Kept at this module path
//! so every existing `nika_schema::types::permits::*` / `crate::types::
//! Permits` import continues to resolve unchanged.
pub use nika_cap::{ExecPermit, FsPermits, NetPermits, Permits, glob_matches};
```

Add `nika-cap` to `nika-schema`'s `[dependencies]`. In
`check/permits_fit.rs`: delete the now-duplicated private
`host_allowed`/`path_allowed`/`path_glob_matches`/`lexically_normalize`,
replace their 2 call sites with `permits.allows_host(&host)` /
`permits.allows_path(&path, writes)`. **Every existing test in
`permits_fit.rs` (the `tests`, `fs_net_regression`, `argv_program_check`
modules) must pass unmodified** — the behavior-parity bar for the whole
migration. `check/infer_permits.rs` needs **no changes** (it already
imports via `crate::types::{…}`, which resolves through the re-export).

### Step 4b (optional, same-arc if time permits — else a follow-up commit)

`check/declass.rs` carries a **third**, doc-commented-as-parity-risk copy
of the host-glob algebra (`host_glob_matches` + `host_within_permits`).
Once `Permits::allows_host` exists, `host_within_permits` collapses to
`permits.is_none_or(|p| p.allows_host(host))` and the local fn is
deleted. **Not required** for this admission — if skipped, update
`declass.rs`'s "mirrors the permits-fit host matcher" comment to point at
`nika_cap::Permits::allows_host` so the parity claim stays truthful.

### Step 5 — `nika-runtime` (optional, deferred by default)

`task.rs`/`expr.rs`/`dispatch.rs` currently import via
`nika_schema::types` — this **continues to compile unchanged** after
Step 4. Migrating them to a direct `nika_cap` import is a pure
import-path cleanup, recommended as a **separate, later commit** to keep
this admission's diff scope-locked (1 crate = 1 commit).

### Step 6 — `nika-cli` (zero changes)

`crates/nika-cli/src/verbs/run/compose.rs` never explicitly imports the
`Permits` type name — field access only through `RawWorkflow.permits`.

### Step 7 — registry + status updates

`Cargo.toml` workspace `members` + `layers.nika-cap = "L0"`;
`docs/architecture/crate-layer-registry.md` L0 row; `.claude/CLAUDE.md`
auto-block via `scripts/refresh-status.sh` (crate count 39→40 — never
hand-edit the numbers).

### Verification (the acceptance bar)

```bash
cargo test --workspace --lib          # ALL prior nika-schema tests GREEN, unmodified
cargo clippy --workspace --all-targets -- -D warnings
cargo public-api --diff-git-checkouts main HEAD   # Permits surface shows as re-export, NOT removal
cargo semver-checks check-release      # clean — field/derive shapes byte-identical
```

---

## 7. Error codes — none needed

`Permits` and its full algebra (`allows_*`, `union`, `intersect`) are
**100% infallible**: every method returns `bool` or `Self`, never
`Result`. Verified against `nika-schema/src/error.rs`'s complete
`SchemaError` enum (`NIKA-280..329`) — there is no `BadPermits` variant
today, because malformed `permits:` YAML falls through the existing
generic parse-level paths, not inside the `Permits` type itself.

**Do not** reserve `Category::Sandbox` (`NIKA-750..799`, FCI-005) for
this crate — that range is earmarked for the *unrelated* future
WASM/Landlock/seccomp sandbox subsystem (`crate-layer-registry.md` L3
`nika-sandbox`). Conflating the two "capability" concepts (declared
workflow blast-radius vs OS-level sandbox enforcement) would be a real
doctrine violation, not a naming nicety.

If a future fallible constructor is ever added (e.g. `parse_strict` with
cross-field validation), request a **fresh** `Category` variant at that
time — explicitly deferred.

---

## 8. Proptest plan — the set-algebra laws (Gate 6)

### 8.1 Flagship law — the lattice ordering

```
∀ p1 p2: Permits, ∀ atom a:
    intersect(p1, p2).allows(a)  ⟹  p1.allows(a)  ⟹  union(p1, p2).allows(a)
                                  ⟹  p2.allows(a)  ⟹  union(p1, p2).allows(a)
```

held plane by plane (tools, hosts, paths read and write, programs, env)
by two families in `tests/algebra_properties.rs`: `intersect_is_sound`
carries the left implications and the `union_*_is_or` tests the right
ones.

### 8.2 Component lemmas

Paths are relative to `crates/nika-cap/`.

| Property fn | File | Law |
|---|---|---|
| `empty_denies_everything` | `tests/algebra_properties.rs` | `Permits::new()` (`permits: {}`, `exec` omitted) denies arbitrary tool, host, path, program and env atoms, and `allows_exec()` is false — the bottom element ⊥ |
| `union_with_empty_is_identity` | `tests/algebra_properties.rs` | `union(p, ⊥)` admits the same tools, hosts, programs and env keys as `p` |
| `any_exec_allows_all_programs` | `tests/algebra_properties.rs` | `ExecPermit::Any` ⇒ `allows_program(p)` and `allows_exec()` for arbitrary strings — the top element for the exec axis |
| `exact_patterns_admit_exactly_themselves` | `src/tool_whitelist/tests.rs` | a tool pattern with no `*` and no negation admits itself and refuses the same id one character longer |
| `the_tool_matcher_is_the_reading_of_02` | `src/subsume.rs` | a tool glob matches an id exactly when 02's reading does (`*` any run without `/` or `:`, `**` any run), against a slow reference over generated globs and ids |
| `generated_tool_containment_is_sound` | `src/subsume.rs` | `tool_glob_contains(wide, narrow)` and `glob_matches(narrow, id)` ⟹ `glob_matches(wide, id)`, over generated globs and ids |
| `union_tool_is_or`, `union_host_is_or`, `union_path_read_is_or`, `union_path_write_is_or`, `union_program_is_or`, `union_env_is_or`, `union_path_is_or_over_real_paths` | `tests/algebra_properties.rs` | `union(p1,p2).allows(a) == p1.allows(a) OR p2.allows(a)` on every plane, the last one over path-shaped atoms — the join |
| `a_meet_keeps_both_grants_and_every_denial`, `a_meet_of_lists_that_deny_has_one_spelling`, `a_meet_with_a_wider_side_loses_nothing`, `a_meet_stays_as_long_as_its_sides` | `src/tool_whitelist/lists/tests.rs` | over ordered `tools` lists with `!` lines: the meet admits only what both admit, denies each pure builtin either denies, is spelled the same in both orders, loses nothing against a wider side and never grows past its sides |
| `a_join_admits_what_either_side_admits` | `src/tool_whitelist/lists/tests.rs` | the join of two such lists admits every tool either admits |
| `a_list_that_fits_asks_for_nothing_refused` | `src/tool_whitelist/lists/tests.rs` | an agent's list whose entries are all `Granted` admits no tool `allows_tool` refuses, and for one tool id `Denied` names the line that decides it |
| `union_commutes` | `tests/algebra_properties.rs` | `union(p1,p2)` and `union(p2,p1)` admit the same tools and hosts |
| `intersect_is_sound` | `tests/algebra_properties.rs` | `intersect(p1,p2).allows(a)` ⟹ `p1.allows(a) AND p2.allows(a)` on every plane (sound; incomparable globs meet to nothing) — the meet |
| `intersect_admits_the_same_atoms_in_either_order` | `tests/algebra_properties.rs` | `intersect(p1,p2)` and `intersect(p2,p1)` admit the same atoms on every plane |
| `path_intersect_is_sound_over_glob_shaped_grants` | `tests/algebra_properties.rs` | the meet stays sound over glob-shaped path grants, read without a home (the check) and with one (the run) |
| `a_literal_admitted_by_the_other_sides_glob_survives_the_meet` | `tests/algebra_properties.rs` | a workspace literal one side admits through the other side's glob survives the meet, in both orders |

The path matcher's own properties live in `src/fit.rs`, and the
containment properties of each plane in `src/subsume.rs`.

No property test holds these laws yet: `ExecPermit::No` refusing every
program (the example test `exec_tristate` in `src/permits.rs` checks
only that `allows_exec()` is false), a list that gains an entry never
refusing an atom it admitted, and the idempotence of `union` and
`intersect`.

### 8.3 Explicitly deferred from property-testing (kept as example tests only)

Path-traversal lexical-normalization edge cases (`./out/../escape.txt`)
are **ported as example tests** (from `permits_fit.rs`'s
`fs_net_regression` module) rather than generalized into a path-algebra
generator — the existing example coverage is rich and precise, and a
sound arbitrary-path-with-traversal generator is a bigger investment than
this crate's scope justifies today (stretch goal, not a Gate-6 blocker).

---

## 9. Gate exemptions (justified)

| Gate | Status | Justification |
|---|---|---|
| 7 BENCHMARKS | **N/A** | pure value types, no hot path — identical justification to `nika-event`. The static-check surface this feeds is already benchmarked holistically at the `nika-schema` level (`benches/parse_bench.rs`). |
| 9 CANARY E2E | **N/A** | L0 types, no `.nika` runtime surface — identical justification to `nika-event`. |
| 10 PARITY LEGACY | **N/A (stronger than usual)** | No brouillon `nika-cap` equivalent — confirmed empirically. The `permits:` concept is **post-brouillon, CRAFT-fresh** (ADR-001): the legacy v0.79 engine had no capability-boundary block at all. Nothing to round-trip against. |

Gates 1-6, 8, 11, 12 apply in full, no exemptions. Gate 5 (mutation ≥90%)
should be a single pass given the crate's size (~490 LOC).

---

## 10. Consumers (downstream)

- **`nika-compile-cognition`** — the Sketch and fill phases call `unbound_fs_args` with
  each task’s own reads/writes; global permits do not substitute for that task binding.

- **`nika-schema`** (L0) — re-exports the types at the same module path
  (§6 Step 4); `check/permits_fit.rs` and `check/infer_permits.rs` become
  callers of the pure predicate instead of owning it. Its parser reads
  `builtin_invoke_refusal` to teach a builtin written as a task key or a
  scalar `invoke:` body: a builtin that needs the agent loop is taught as a
  tool of that loop, never as a standalone `invoke:`.
- **`nika-runtime`** (L3) — exec-sink `NIKA-SEC-004` enforcement;
  direct-import migration optional/deferred (§6 Step 5).
- **`nika-cli`** (L4) — field access only, zero changes.
- **Future `nika-policy`** (L2, design-locked) — the motivating consumer
  for `union`/`intersect`: composing a workflow's declared boundary with
  an operator-level ceiling policy without depending on the whole parser.

---

## 11. Audit trail

| Date | Author | Change |
|---|---|---|
| 2026-07-03 | Gate 1 (architect pass) | Initial spec. Extraction scope locked: the 4 permits DTOs + the pure fits predicate + the NEW union/intersect lattice. AST-coupled escapes diagnostics stay in `nika-schema`. Runtime enforcement untouched. Zero NIKA-CAP codes (infallible algebra). Non-breaking migration via same-path re-export. |
| 2026-10-09 | composition grant | `intersect` keeps a glob-plane pattern the other side contains (`subsume.rs`) instead of comparing spellings, so a child literal inside its parent's glob composes (`NIKA-COMP-002` false refusal) at check and at run alike. Workspace-leaving and `..` path patterns keep the exact-spelling meet. Public surface unchanged. |
| 2026-12-13 | spec upkeep | §8 names the property tests that exist, with their files, and lists the laws no property test holds yet. |

🦋


## ADR-027 fan-out consequence (extraction cost)

Extracting `nika-cap` adds a **4th** L0 sibling-dep to `nika-schema` (it now
depends on `nika-cap` for the permits vocabulary it used to define inline),
crossing the ADR-027 3-sibling-dep cap for that one crate. This is exempted at
`crates/nika-schema/Cargo.toml` (`# L0-DEP-FANOUT-EXEMPT`) because `nika-schema`
is the schema/parser/analyzer **assembler** — a legitimate high-fan-in point for
the workflow vocabulary leaves (types · error · catalog · cap). The exemption is
the conscious DAG decision ADR-027 requires; the alternative (keeping permits
inline) would deny `nika-policy`/runtime the lean, parser-free reuse that is the
whole reason to extract `nika-cap`.

The standalone-invoke context law is exported as `builtin_invoke_refusal`. Static checking, builtin discovery and the parser's teaching use it: `nika:done` and `nika:compose` require the agent loop, and a parse refusal never teaches either as a standalone `invoke:`. An absent refusal is not proof of valid arguments, permits or an installed unknown tool. Compose checks a draft; it does not spawn or run it.
