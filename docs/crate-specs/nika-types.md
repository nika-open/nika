# Crate spec — `nika-types`

| | |
|---|---|
| Status | Phase 1 — admitted to workspace; **rename → `nika-core` planned in Phase D** (Foundation v0.81 lock) |
| Layer | L0 (PURE, zero I/O, zero async) |
| Sub-tier | L0-tier-0 — leaf crate, zero `nika-*` dependencies (per ADR-024 L0 sub-tiers) |
| Design | **Monolithic value-types crate** — all primitive domain values, IDs, hashes, budgets, traces, costs |
| LOC budget | ≤5,000 src (currently 2,862 — comfortable headroom) |
| File cap | ≤2,500 LOC each |
| Function cap | ≤100 lines each |
| Source on `main` (reference) | `tools/nika-core/src/{id,trust,hash,...}.rs` (~3,500 LOC scattered) |
| Crate version | tracks workspace |
| License | `Apache-2.0` |
| Edition | 2024 |
| Publish | `false` — foundation crate, never on crates.io (see ADR-017 + `feedback_publish_false_foundation_strategy.md`) |

---

## 1. Purpose

`nika-types` is **the leaf crate** of the Diamond architecture: every other crate
depends on it, and it depends on nothing in the `nika-*` namespace. It defines
the **value types** that flow through the entire engine — IDs, hashes,
trust levels, costs, budgets, retry policies, baggage, cancellation contexts,
and the schema-frame envelope.

The crate is intentionally **value-only** — no behavior beyond constructors,
accessors, serde derive, and a few small invariants checked at construction time.
Anything that touches I/O, async, or domain logic lives in higher layers.

Anchors the L0 sub-tier discipline (ADR-024): zero downstream `nika-*` deps,
maximally reusable, can be embedded in any future binary or extension crate.

**Renaming note**: this crate will be renamed `nika-core` during Phase D
of the Foundation v0.81 arc. The current name `nika-types` understates its
role — it is THE Nika core value layer. The rename is purely cosmetic; the
public API surface stays identical and is protected by `cargo public-api` +
`#[non_exhaustive]` ratchet.

---

## 2. Public API surface (16 modules)

Each module lives in its own file. All public types are `#[non_exhaustive]`
with `pub fn new(...)` constructors per Invariant #19.

```rust
// ── IDs (id.rs) ────────────────────────────────────────────────
pub struct RunId(/* private */);
pub struct EventId(/* private */);
pub struct CorrelationId(/* private */);
pub struct TraceId(/* private */);
pub struct SpanId(/* private */);
pub struct TaskId(pub String);          // P0: scheduled to private in Phase B.8
pub struct ToolCallId(pub String);      // P0: scheduled to private in Phase B.8

// ── Hashing (hash.rs) ──────────────────────────────────────────
pub struct Blake3Hash([u8; 32]);
pub struct ContentDigest { /* hash + algorithm */ }
pub struct BlobRef { /* digest + size */ }

// ── Trust (trust.rs) ───────────────────────────────────────────
#[non_exhaustive] pub enum TrustLevel { Untrusted, External, Internal, System }
impl TrustLevel { pub fn join(self, other: Self) -> Self; pub fn meet(self, other: Self) -> Self; }

// ── Cost (cost.rs) ─────────────────────────────────────────────
pub struct Cost { /* tokens_in/out, dollars, walltime_ms, trust */ }
#[non_exhaustive] pub enum UnpricedReason {   // the `cost_unpriced` WHY, wire = as_str()
    LocalModel, MockProvider, MissingCatalogPrice, ProviderDidNotReportUsage,
    SubscriptionQuota, UsageRejected,
}

// ── Token usage (token_usage.rs) ───────────────────────────────
pub struct TokenUsage { /* 18 fields: input/output/cached/reasoning × prompt/completion/tool */ }

// ── Budget (budget.rs) ─────────────────────────────────────────
pub enum BudgetDirective { Inherit, Override(Budget), None }
pub struct Budget { /* dollar/token/walltime caps */ }

// ── Cancellation (cancel.rs) ───────────────────────────────────
pub struct CancelCtx { /* one AtomicU8 (cancelled · begun) + the parent it derives from */ }
impl CancelCtx {
    pub fn new() -> Self; pub fn child(&self) -> Self;
    pub fn cancel(&self); pub fn is_cancelled(&self) -> bool;
    pub fn begin(&self) -> bool; pub fn cancel_begun(&self) -> bool;
}

// ── Baggage (baggage.rs) ───────────────────────────────────────
pub const MAX_ENTRIES: usize = 64;
pub const MAX_SIZE_BYTES: usize = 8192;
pub struct Baggage { /* W3C Baggage header */ }
pub struct BaggageEntry { /* key + value + metadata */ }

// ── Compression (compression.rs) ───────────────────────────────
pub struct CompressionPolicy { /* algorithm + level + threshold */ }

// ── Retry (retry.rs) ───────────────────────────────────────────
pub struct RetryPolicy { /* max_attempts + backoff + jitter */ }

// ── Resource (resource.rs) ─────────────────────────────────────
pub struct ResourceCaps { /* max_memory_mb + max_walltime_ms */ }

// ── Role (role.rs) ─────────────────────────────────────────────
#[non_exhaustive] pub enum Role { System, User, Assistant, Tool }

// ── Schema (schema.rs) ─────────────────────────────────────────
pub struct Span { /* line + column + offset */ }       // P0: #[non_exhaustive] in Phase B.8
pub struct Spanned<T> { value: T, span: Span }         // P0: PartialEq fix in Phase B.8
pub struct LineCol { line: u32, col: u32 }             // P0: #[non_exhaustive] in Phase B.8
pub struct Templatable { /* parsed template + raw */ } // P0: #[non_exhaustive] in Phase B.8

// ── Checkpoint (checkpoint.rs) ─────────────────────────────────
pub struct AgentCheckpoint { /* messages + state */ }
pub struct CheckpointMessage { /* role + content + tool_calls */ }
pub struct ToolCallRecord { /* id + name + args + result */ }

// ── Memory (memory.rs) ─────────────────────────────────────────
pub struct MemoryFrameRef { /* anchor for the 2.0 Connectome */ }
```

---

## 3. File layout

```
crates/nika-types/
  Cargo.toml
  src/
    lib.rs           (~80 LOC — pub mod + re-exports)
    baggage.rs       W3C Baggage header types
    budget.rs        Budget caps + BudgetDirective enum
    cancel.rs        CancelCtx (one atomic state · child contexts · begin / cancel_begun)
    checkpoint.rs    Agent checkpoint + tool-call records
    compression.rs   Compression policy
    cost.rs          Cost per request (tokens, dollars, walltime, trust)
    hash.rs          Blake3Hash, ContentDigest, BlobRef
    id.rs            All ID newtypes (RunId, EventId, …)
    memory.rs        MemoryFrameRef (the Connectome seam, 2.0 reservation)
    resource.rs      Resource caps
    retry.rs         Retry policy
    role.rs          Role enum (System/User/Assistant/Tool)
    schema.rs        Span, Spanned<T>, LineCol, Templatable
    token_usage.rs   18-field TokenUsage
    trust.rs         TrustLevel lattice (join/meet)
```

Total: **2,862 LOC** src across 16 files, all under the 1,500-LOC file cap.

---

## 4. Dependencies

```toml
[dependencies]
serde      = { workspace = true, optional = true }
serde_json = { workspace = true, optional = true }
uuid       = { workspace = true, optional = true }

[features]
default = ["serde"]
serde   = ["dep:serde", "dep:serde_json", "dep:uuid"]
```

Zero `nika-*` dependencies — true L0-tier-0 leaf.

---

## 5. Test plan

| Test location | Scope | Count |
|---|---|---|
| Inline `#[cfg(test)] mod tests` per file | constructor invariants, serde roundtrip, lattice properties | ~190 |
| `trust.rs` proptest | join/meet commutativity, idempotence, ordering | ~5 |
| `id.rs` proptest | ID format invariants, parse/serialize roundtrip | ~3 |
| `hash.rs` proptest | Blake3 deterministic, BlobRef equality | ~2 |

All inline. Run with `cargo test -p nika-types --lib`.

Currently **~200 tests** for nika-types alone (sums into the workspace 846).

---

## 6. Gate exemptions

- **Gate 7 (Benchmarks)**: Exempt. Pure value types with no hot path.
- **Gate 9 (Canary E2E)**: Exempt. No runtime to canary.

All other gates met.

---

## 7. Foundation v0.81 evolution

Phase D refactor (Foundation v0.81 lock) will:

1. **Rename** `nika-types` → `nika-core` (Cargo.toml, all `path = "../nika-types"` deps, all `use nika_types::` imports, all docs)
2. **Apply P0 fixes (Phase B.8)**:
   - `#[non_exhaustive]` on `Span`, `Spanned<T>`, `LineCol`, `Templatable`
   - Make inner field of `TaskId` and `ToolCallId` private (force constructor)
   - Fix `Spanned<T>` `PartialEq` to ignore span (or document why it doesn't)
3. **Extract** schema-related types (`Span`, `Spanned`, `LineCol`, `Templatable`) to a new sibling crate `nika-schema-ast` per ADR-022
4. **Reserve** memory-frame fields for the 2.0 Connectome (already done partially)

The rename + extraction is a single atomic Phase D commit — no interim state.

---

## 8. Actual metrics (post-admission)

| Metric | Value |
|---|---|
| Total LOC (src) | 2,862 |
| Files | 16 |
| Tests | ~200 (inline) |
| Mutation score | **measured 2026-12-21** on the whole crate · 1435/1461 viable caught over 1584 mutants (123 unviable) · 26 survivors, the ones listed in the Gate-5 exemption budget below · before that, 2026-12-04 · 1275/1307 viable caught over the 1416 mutants run locally (109 unviable) · the 1417th, `exec.rs:420:19 += → -=`, left out locally and caught by the nightly (1276/1308 with it) · 32 survivors that day · **26 since 2026-12-05**, when the exec floor's argv walks became iterators (`exec.rs` re-measured alone: 69 mutants, 63 caught, 6 unviable), each an equivalent or a non-terminating mutant |
| Clippy warnings | 0 |
| Doc warnings | 0 |
| Unwraps in src | 0 (test-only) |
| Forward-compat ratchet | `#[non_exhaustive]` on most enums; partial on structs (P0 fix in B.8) |

<!-- GATE5-EXEMPT: 26 -->
<!-- ^ SSOT for scripts/ci/check-mutation-floor.sh BUDGET mode: the number of
     survivors listed in the budget below, and nothing else. -->

### Gate-5 exemption budget (survivors ≤ 26 · two classes no lib-test can fail)

Measurement of 2026-12-04 (cargo-mutants 27.0.0): the crate holds 1401
mutants. 1400 were run locally: **1261/1293 viable caught**, 107 unviable, 32
survivors. The one left out is `exec.rs:420:19 += → -=`: under `find -L ../x`
it pushes start paths without bound, a memory hazard on a workstation. The
nightly reported it caught, so with its verdict the crate reads 1262/1294.
The 1400 ran in two parts, each `cargo mutants -p nika-types --timeout 10
-f <file> … -- --lib`: the 13 files this change touched (986 mutants: 901
caught, 30 survivors, 55 unviable) and the 22 others (414 mutants: 360
caught, 52 unviable, and the same 2 survivors the nightly read). The viable
count matches the nightly's 1206 plus the 88 viable mutants of code added
after it ran (`access/image_bytes.rs` and `net.rs`
`is_kept_connection_header`). The next full nightly confirms the crate-wide
figure.
Then #2034 added the `run.access` profile (`access/profile.rs` and the profile
in `access/selection.rs`); the same invocation on `access/profile.rs`,
`access/selection.rs` and `access.rs` read 99 mutants, 81 caught, 18 unviable
and no survivor, so the crate holds 1417 mutants (1275/1307 caught locally,
1276/1308 with the nightly's verdict) and the budget stays 32.

Then the exec floor's two argv walks, `interpreter_target` and
`find_delete_target`, moved from an index to an iterator (2026-12-05): each
step consumes what it reads, so the six `+= → *=` advances listed here until
then are gone, and so is `exec.rs:420:19 += → -=`, the start-path advance
that stepped back onto `-L`. That one was not budgeted: the nightly counted
it caught when the CI memory cap was reached first, and a timeout
otherwise, so the 2026-12-04 dispatched nightly read 33 survivors against
32. The budget
drops to 26. Measured on `exec.rs` alone (cargo-mutants 27.0.0, lib
tests, 10 s timeout): 69 mutants, 63 caught, 6 unviable, none missed and
none timed out.

The 2026-12-21 nightly read 44 survivors against 26 (28 missed, 16 timeouts):
the access adapter cards, the `fallback:` alternatives, the route selection and
the schema misfit had grown without a lib-test that tells 18 of their mutants
apart. Value-level tests now kill 17 of them. The other was a timeout: the
adapter card's `bounded` walked an index back to a character boundary, and now
asks `str::floor_char_boundary`, so there is no walk left to mutate. Measured
the same day over the whole crate with the gate's own script (cargo-mutants
27.1.0, 8 shards, summed): 1584 mutants, 1435 caught, 11 missed, 15 timeouts,
123 unviable. The 26 survivors were compared by name with the two lists below:
they are the same, and the budget stays 26.

The admission run (2026-06-10) read 213/219 with 6 survivors. The 2026-12-04
nightly read 1149/1206 with 57 survivors against that budget of 6: the exec
floor, the access cards, the media sniffer, the regex dialect and the cost
evidence had grown without a test that tells 31 of those mutants apart. Those
31 are now killed, by value-level tests named for the behaviour they pin (the
`find` option skips and expression start, `rm`'s `--recursive` abbreviations,
`.` and empty path segments, the PNG first chunk, the JPEG first scan and
empty segment, the edit distance behind the type-name hint, the cache-read
bound of a known estimate, the `Display` of `HarnessTransport` and
`SeatReadiness`, and others). Two of them were budgeted as equivalent until
then: the `civil_from_days` `z - 146_096` pair is unreachable through
`Timestamp`'s range, but the private function is pinned directly, and its
table now holds 0000-02-29 (`z = -1`), where both mutants answer 0000-03-00.

The survivors below fall in two classes no lib-test can fail. The budget
documents them and NOTHING else: a survivor outside this list is a real test
gap, so add the killer test, do not grow the budget. The gate counts
survivors, not identities, so this list is what a reviewer checks a changed
survivor set against.

1. **Equivalent mutants** (11): no input tells them apart.
   - `timestamp.rs` `> → >=` in the four saturating clamps: `69:33`
     (`Timestamp::from_unix_ms`) · `176:32` (`WallDuration::from_micros`) ·
     `187:32` (`from_millis`) · `198:30` (`from_secs`). At `v == max`, both
     branches yield `max`.
   - `types/parse.rs` `regex_dialect_violation`, the skips past a class
     opener: `161:19 += → *=` (past `[`) · `163:23 += → -=` and `+= → *=`
     (past `^`). Inside a class, `[` and `^` are ordinary members, so reading
     the opening `[` or the negating `^` once more as a member changes no
     verdict.
   - `net.rs:252:9 || → &&` in `v6_is_blocked` (`is_loopback() &&
     is_unspecified()`): `::1` and `::` still reach the `to_ipv4()` re-check,
     which reads them as `0.0.0.1` and `0.0.0.0`, both in `0.0.0.0/8`.
   - `net.rs:279:9 || → &&` in `v4_is_blocked` (`is_unspecified() &&
     is_broadcast()`): `0.0.0.0` is still refused by `o[0] == 0` and
     `255.255.255.255` by `o[0] >= 240`.
   - `types/mod.rs:241:36 < → <=` in `canon_num`: at `|m| = 2^53` exactly,
     `m as i64` and `{m}` print the same digits (an `f64` displays with no
     exponent and no `.0`).
   - `types/fit.rs:86:23 || → &&` in `is_integerish`: every JSON integer
     also passes the finite, zero-fraction `as_f64` branch below it.
2. **Non-terminating mutants** (15): cargo-mutants reports
   them as `timeout`, which this repo's floor script counts as survivors by
   design. Each makes at least one existing lib-test loop forever: an
   advance that no longer moves (`+= → *=` multiplies by 1, or keeps index 0
   at 0), one that steps back into a cycle (`+= → -=`, `+ → -`), or a
   scanner that hands back the position it was given. libtest waits for
   every test, so no failing assertion can end the run first. A unit test
   cannot assert termination; the timeout IS the detection.
   - regex dialect, `types/parse.rs` (9): `regex_dialect_violation` `133:15`
     (a class member), `142:19` (an escape), `147:23` (`(?:`) and `191:11`
     (the main advance), each `+= → *=` · `scan_brace_quantifier` replaced
     with `Ok(0)` and with `Ok(1)` (the caller re-reads from the start or
     from the same `{`) · `228:24 + → -` (`i - off` jumps back before the
     brace) · `brace_quantifier_end` `249:11` and `257:15 += → *=` (the digit
     loops).
   - image completeness, `access/image_bytes.rs` (6): `jpeg_complete`
     `98:16 += → *=` (fill bytes before a marker) · `scan_end` `139:16 += →
     -=` and `+= → *=` (a scan data byte), `143:38 += → -=` (a stuffed zero
     or a restart marker) and `144:24 += → -=` and `+= → *=` (a fill byte
     inside scan data).


---

## 9. Audit trail

| Date | Author | Change |
|---|---|---|
| 2026-04-13 | Phase 1 W1 | Initial admission to workspace as `nika-types`. **Gate 1 SPEC was skipped — corrected retroactively in Phase B.0 unblock-push (this doc).** |
| 2026-04-15 | S1-C | Added 23 L0 types (cost, id, trust, retry, budget, schema, hash, baggage, resource — see HANDOFF S1-C) |
| 2026-04-16 | Phase B.0 | `publish = false` lock added (commit `a4ed8c309`) |
| 2026-04-16 | Phase B.0 unblock | Spec written retroactively to satisfy Gate 1 + hygiene vector 6 |
| 2026-09-28 | B7 | Additive `UnpricedReason::UsageRejected` (`usage_rejected`, E17-F4): complete usage refused under a USD tariff was reported as `missing_catalog_price` |
| 2026-12-04 | Gate 5 | The 2026-12-04 nightly read 57 survivors against a budget of 6: 31 killed by value-level lib-tests; the other 26, with the 6 non-terminating mutants of the newer `access/image_bytes.rs`, make the 32 survivors (equivalent or non-terminating) listed by name in the §8 exemption budget |
| 2026-12-05 | Gate 5 | The exec floor's argv walks (`interpreter_target`, `find_delete_target`) move from an index to an iterator: the six non-terminating `exec.rs` mutants are gone, and the budget drops from 32 to 26. A test now pins that BSD `find -f` takes its operand as a start path |
| 2026-12-04 | Gate 5 | #2034's `run.access` profile measured (`access/profile.rs`, `access/selection.rs`, `access.rs`): 99 mutants, 81 caught, 18 unviable, no survivor; the budget stays 32. A test without `serde` now pins `SelectionEvidence::with_profile` |
| 2026-12-21 | Gate 5 | The 2026-12-21 nightly read 44 survivors against 26: 17 killed by value-level lib-tests (access, `fallback:`, selection, misfit), and one non-terminating mutant gone with the index walk of `access/adapter.rs` `bounded`. The whole crate re-measured: the 26 survivors are the budgeted ones, by name |
| Phase D (planned) | Foundation v0.81 | Rename → `nika-core`, extract schema-ast types, P0 ratchets |

🦋

## 10. Media constants shared by the image plane

`media::IMAGE_PROVIDERS` is the one list of the providers
`nika:image_generate` takes (`local`, `openai`, `gemini`, `xai`, `mock`): the
parser's `images.draw` check, the capability shape and the builtin read it.
Canon `builtins.yaml` `model_providers` owns the list; a pin test holds it.
`media::CONTAINED_READ_ARG` (`contained_max_bytes`) and
`media::ENGINE_DRAW_ARG` (`engine_draw`) are the engine-internal builtin
arguments the agent verb sends: a contained binary read, and a draw the
engine serves (no folder, no file, no manifest, the bytes returned).
