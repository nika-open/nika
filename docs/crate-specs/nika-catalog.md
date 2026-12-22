# Crate spec — `nika-catalog`

| | |
|---|---|
| Status | **Admitted** — Phase D Sessions 2a+2b+3 hardened (see `CHANGELOG.md` for live stats) |
| Layer | L0 (PURE, zero I/O, zero async) |
| Design | **Hybrid lookup** — phf+unicase (case-insensitive) + sorted arrays (case-sensitive) + TOML-driven rule table (capabilities) |
| LOC budget | ≤15,000 src (current: ~6,100) |
| File cap | ≤2,500 LOC each (current max: `build.rs` 1,264) |
| Function cap | ≤100 lines each |
| Crate version | tracks workspace |
| License | `Apache-2.0` |
| Edition | 2024 |

---

## 1. Purpose

`nika-catalog` provides **static, compile-time catalogs** for every known
entity the Nika workflow engine talks about: LLM providers (with per-model
token limits + api_dialect), MCP servers (multi-distribution: npm / pypi /
oci / cargo / mcpb / remote), builtin tools, pipe transforms, embedding
models, model capabilities (TOML-driven rule table), and model pricing.

Key design principles:

- **Lookups return `Option`, not `NikaError`**. The catalog answers "is
  this known?", the caller decides if "unknown" is an error.
- **Zero runtime I/O**. Every catalog is materialised at build time from
  `data/*.toml` into `&'static` slices + `phf::Map` indexes. Callers walk
  static memory, never touch the filesystem or the network.
- **Every public type is `#[non_exhaustive]`** with an explicit `pub fn
  new()` constructor (invariant #19), so adding fields in future sessions
  is not a breaking change for community-extension crates.

### Architectural decisions (locked)

**A. Case sensitivity** — per-catalog policy:

- Providers + MCP aliases → case-insensitive (phf + unicase, zero-alloc)
- Builtins + transforms → case-sensitive (engine-controlled, always
  lowercase)
- Model capabilities → case-insensitive ASCII on both provider and model
  strings (`eq_ignore_ascii_case`)

**B. Data source = TOML**, emitted to Rust at build time. Fails the build
on schema mismatch, FK violation, duplicate id, or unknown enum variant.
`@1.0` schemas: `nika/mcp-servers`, `nika/llm-providers`, `nika/embeddings`,
`nika/model-capabilities`.

**C. Lookup strategy = hybrid**:

- `phf::Map<UniCase<&'static str>, usize>` for providers, MCP servers,
  embeddings — O(1) case-insensitive lookup.
- Sorted `&[T]` + `binary_search` for builtins + transforms — O(log n)
  case-sensitive lookup.
- `&[Rule]` + first-match-wins merge for model capabilities — a
  TOML-driven rule table with 4 matcher kinds (`any | exact | exact_any |
  prefix_any`). Zero heap alloc, `<80 ns` per call on cache-hot path.
- 2-pass matching (exact then `contains()`) for pricing patterns, scoped
  per provider to prevent cross-provider collisions.

---

## 2. Public API surface

```rust
// ── Types (all #[non_exhaustive] with new() constructor) ───────────────

pub struct Provider {
    pub id, name, aliases, env_var, key_prefixes,
    pub default_model, cheap_model, requires_key, description,
    pub strongest: Option<StrongestModel>,   // @1.4 · None = no sourced claim
    pub models: &'static [ProviderModel],
    pub api_dialect: Option<&'static str>,   // Session 2a
    pub tags: &'static [Tag],
    pub extra_tags: &'static [&'static str],
}
pub struct ProviderModel { pub id, model, context_window_tokens, max_output_tokens }
// The model the provider's own documentation names as its most capable,
// with the page that says so and the day it was read. `Provider::
// strongest_or_default()` answers the model and whether a claim stood
// behind it; the export carries `strongest_model` and
// `strongest_model_as_of` (both `null` without a claim).
pub struct StrongestModel { pub model, source, as_of }

pub struct McpServer {
    pub id, aliases, title, description,
    pub packages: &'static [McpPackage],     // multi-distribution
    pub remotes: &'static [McpRemote],
    pub env_vars: &'static [EnvVarSpec],
    pub homepage: Option<&'static str>,
    pub category: Category, pricing: McpPricing, last_verified,
    pub tags: &'static [Tag], extra_tags: &'static [&'static str],
}
pub struct McpPackage { pub registry_type, identifier, version, transport, runner }
pub struct McpRemote  { pub transport, url, auth }
pub struct EnvVarSpec { pub name, key_prefixes, required, is_secret, description }
pub enum   McpPricing    { Free, Freemium, Paid }
pub enum   RegistryType  { Npm, Pypi, Oci, Cargo, Mcpb }
pub enum   Transport     { Stdio, StreamableHttp, Sse }
pub enum   AuthMode      { None, Bearer, OAuth }
pub enum   PyRunner      { Uvx, Pipx }
pub enum   Category      { /* 18 variants */ }

// The MCP shelf on the wire (`features = serde + mcp`): what
// `nika catalog --mcp --json` and the oracle's `nika_catalog { mcp: true }`
// emit. A separate envelope from `export::CatalogExport`, whose two
// top-level keys are locked: `{ catalog_version: 1, mcp_servers: [...] }`,
// every enum as its TOML word (`streamable-http`, `oauth`, `tool-hub`),
// env vars by name only.
pub fn mcp_export::mcp_shelf_export() -> McpShelfExport

pub struct Embedding {
    pub id, provider, model,
    pub dimensions, max_input_tokens, normalized_by_default,
    pub similarity: Similarity,
    pub input_per_million: f64,
    pub description,
    pub tags, extra_tags,
}
pub enum Similarity { Cosine, DotProduct, L2 }

pub struct Builtin      { pub name, category: BuiltinCategory }
pub enum  BuiltinCategory { Core, File, Data, DataSprint2, Introspection,
                            CostRecords, Agent, MediaAlwaysOn, MediaCore, MediaOptIn }

pub struct TransformDef    { pub name, arity, null_behavior, category }
pub enum  TransformArity   { Nullary, Unary, Variadic }
pub enum  NullBehavior     { Propagate, Fail }
pub enum  TransformCategory {
    String, Array, Aggregation, Numeric, Type, Logic, Introspection,
    Parametric, Query, StringTest, Url, Encoding, Jq, System, Escape,
}

pub struct ModelPricing { pub provider, model_pattern, input_per_million, output_per_million }
pub struct CostEstimate { pub usd, input_rate_per_million, output_rate_per_million, model, provider }
pub enum TokenLimitParam { MaxTokens, MaxCompletionTokens, MaxOutputTokens }
pub struct ModelCapabilities {
    pub token_limit_param,
    pub supports_temperature,
    pub supports_stop_sequences,
    pub reasoning,              // renamed from supports_thinking in Session 2a
    pub supports_vision,
}

pub enum Tag { /* 43 variants: capabilities, economics, deployment, domain, MCP permissioning */ }
pub struct ParseTagError      { pub input: String }
pub struct ParseCategoryError { pub input: String }

// ── Lookup (returns Option, never NikaError) ───────────────────────────
pub fn find_provider(name: &str) -> Option<&'static Provider>;   // phf+unicase O(1)
pub fn model_facts(provider: &str, model: &str) -> Option<&'static ModelFacts>; // @1.2 limits source, retirement floor
pub fn find_mcp_server(name: &str) -> Option<&'static McpServer>;// phf+unicase O(1)
pub fn resolve_mcp_name(name: &str) -> Option<String>;           // alias → npm pkg
pub fn is_known_mcp_server(name: &str) -> bool;
pub fn find_embedding(id: &str) -> Option<&'static Embedding>;   // phf+unicase O(1)
pub fn find_builtin(name: &str) -> Option<&'static Builtin>;     // binary_search O(log n)
pub fn is_known_builtin(name: &str) -> bool;
pub fn find_transform(name: &str) -> Option<&'static TransformDef>;
pub fn is_known_transform(name: &str) -> bool;

pub fn model_capabilities(provider: &str, model: &str) -> ModelCapabilities;
pub fn find_pricing(model: &str) -> Option<&'static ModelPricing>;                // 2-pass
pub fn find_pricing_scoped(provider: &str, model: &str) -> Option<&'static ModelPricing>;
pub fn estimate_cost(model: &str, input_tokens: u64, output_tokens: u64) -> Option<CostEstimate>;

// ── A model's output facts (providers + capabilities · 2026-10-11) ─────
pub fn model_output_limit(provider: &str, name: &str) -> Option<(u32, String)>; // limit + source
pub fn generated_cap(provider: &str, name: &str, base: u32, room: u32) -> u32;
pub fn output_caps(provider: &str, name: &str, room: u32) -> serde_json::Value;  // + serde

// ── Iteration ──────────────────────────────────────────────────────────
pub fn all_providers()   -> &'static [Provider];    // 21
pub fn all_mcp_servers() -> &'static [McpServer];   // 120
pub fn all_embeddings()  -> &'static [Embedding];
pub fn all_builtins()    -> &'static [Builtin];     // 63
pub fn all_transforms()  -> &'static [TransformDef];// 65
pub fn all_pricing()     -> &'static [ModelPricing];// 62

// ── Validation ─────────────────────────────────────────────────────────
pub fn validate_key_format(provider: &Provider, key: &str) -> bool;
pub fn validate_catalog_integrity() -> Vec<CatalogError>; // full-feature only

// ── Fuzzy suggest ──────────────────────────────────────────────────────
pub fn suggest(query: &str) -> Vec<Suggestion>;                   // Jaro-Winkler ≥ 0.7
pub fn suggest_in(query: &str, namespace: Namespace) -> Vec<Suggestion>;
pub struct Suggestion { pub name, namespace, score }
pub enum Namespace { Provider, McpServer, Embedding, Builtin, Transform }

// ── Error ──────────────────────────────────────────────────────────────
pub enum CatalogError { /* #[non_exhaustive] */ }
impl nika_error::NikaErrorCode for CatalogError;
```

---

## 3. Catalog entry counts (grep-verified)

| Catalog | Entries | Lookup | Case |
|---|---|---|---|
| Providers | **21** (7 cloud + 7 openai-compat + 5 enterprise + native + mock) | phf+unicase | insensitive |
| Provider aliases | merged into provider map (`claude→anthropic`, `gpt→openai`, `gcp→vertex`, …) | phf+unicase | insensitive |
| MCP servers | **120** (multi-distribution, each with a status: current, deprecated or restricted) | phf+unicase | insensitive |
| Embeddings | **13** (voyage, OpenAI, Cohere, Gemini families) | phf+unicase | insensitive |
| Builtins | **63** (across 10 categories) | sorted + binary_search | sensitive |
| Transforms | **65** (across 15 categories incl. Escape) | sorted + binary_search | sensitive |
| Pricing | **681** snapshot rows, plus the admitted tariffs | sorted + 2-pass match | N/A |
| Capability rules | **66** rules + 1 defaults | TOML + first-match-wins | insensitive (ASCII) |
| `Tag` variants | **43** | enum | N/A |

---

## 4. File layout

```
crates/nika-catalog/
├── Cargo.toml
├── COMMUNITY_EXTENSIONS.md       ← extension-author guide
├── build.rs                      (~1,264 LOC — MCP/providers/embeddings parse+emit)
├── build/
│   └── capabilities.rs           (~380 LOC — capabilities TOML codegen, split Session 2a)
├── data/
│   ├── mcp-servers.toml          ← per-entry last_verified · scripts/refresh-mcp-servers.sh
│   ├── llm-providers.toml        ← 21 providers + api_dialect
│   ├── embeddings.toml
│   └── model-capabilities.toml   ← 9 rules, @1.0 schema
└── src/
    ├── lib.rs                    ← public re-exports, feature-gated
    ├── error.rs                  ← CatalogError impl NikaErrorCode
    ├── lookup.rs                 ← public find_* API
    ├── output.rs                 ← a model's output facts (limit, generated cap, seat facts)
    ├── suggest.rs                ← Jaro-Winkler fuzzy match
    ├── validate.rs               ← cross-ref integrity (full-feature only)
    ├── data/
    │   ├── mod.rs
    │   ├── generated.rs          ← include!($OUT_DIR/{mcp_servers,providers,embeddings,model_capabilities}.rs)
    │   ├── models.rs             (~775 LOC — model_capabilities resolver + pricing catalog + parity harness)
    │   ├── builtins.rs
    │   ├── transforms.rs
    │   └── snapshots/            ← insta .snap files
    └── types/
        ├── mod.rs
        ├── capabilities.rs       ← CapPatch + Matcher + Rule (pub(crate))
        ├── category.rs           ← Category enum + ParseCategoryError
        ├── distribution.rs       ← McpPackage + McpRemote + EnvVarSpec + RegistryType + Transport + AuthMode + PyRunner
        ├── embedding.rs          ← Embedding + Similarity
        ├── mcp_server.rs         ← McpServer + McpPricing
        ├── model.rs              ← ModelCapabilities + TokenLimitParam + ModelPricing + CostEstimate
        ├── provider.rs           ← Provider + ProviderModel + validate_key_format
        ├── tags.rs               ← Tag (43 variants) + ParseTagError
        ├── transform.rs          ← TransformDef + TransformArity + NullBehavior + TransformCategory
        └── builtin.rs            ← Builtin + BuiltinCategory
```

**LOC totals (grep-verified)**:

- `src/**/*.rs` ≈ **4,350 LOC** (lib + error + lookup + suggest + validate + data/ + types/)
- `build.rs` + `build/capabilities.rs` ≈ **1,644 LOC**
- Largest source file: `src/data/models.rs` at **775 LOC** (well under 1,500 budget)

---

## 5. Cargo features

```toml
default = ["full", "serde"]
full    = ["mcp", "providers", "embeddings", "pricing", "capabilities", "builtins-transforms"]
minimal = []                     # types + Tag only, for community-extension crates
extension-author = ["minimal"]   # alias for DX
serde   = ["dep:serde"]

mcp                 = []
providers           = []
embeddings          = ["providers"]          # FK check
pricing             = ["providers"]          # find_pricing_scoped needs providers
capabilities        = ["providers"]          # resolver canonicalises via find_provider
builtins-transforms = []
```

Feature matrix is CI-gated (8 subsets always green).

---

## 6. Dependencies

```toml
[dependencies]
nika-error = { path = "../nika-error" }
phf        = { workspace = true }
unicase    = { workspace = true }
thiserror  = { workspace = true }
miette     = { workspace = true }
serde      = { workspace = true, optional = true }
strsim     = { workspace = true }  # Jaro-Winkler for suggest

[build-dependencies]
phf_codegen = "0.13"
phf_shared  = { version = "0.13", features = ["unicase"] }
toml        = "1.1"
serde       = { workspace = true, features = ["derive"] }
unicase     = { workspace = true }

[dev-dependencies]
insta      = { workspace = true }
proptest   = { workspace = true }
rstest     = { workspace = true }
serde_json = { workspace = true }
```

---

## 7. Test plan

| Test location | Scope | Count |
|---|---|---|
| `src/data/generated.rs` `#[cfg(test)] mod tests` | cross-catalog invariants (provider ↔ embedding FK, dual-role services, tag XOR) | ~22 |
| `src/data/models.rs` `#[cfg(test)]` | capabilities by (provider, model), pricing 2-pass, scoped pricing | ~25 |
| `src/data/models.rs::parity_tests` | **proptest 10 000 cases** + 26 spot-checks + insta snapshot vs extracted pre-Session-2a body (DELETE at the 1.0 launch — see module doc) | ~3 |
| `src/types/*` `#[cfg(test)]` | constructors, Copy/Send/Sync asserts, TOML roundtrip, Tag enum count=43 | ~20 |
| `src/suggest.rs` `#[cfg(test)]` | typo correction, case-insensitivity, namespace filtering | ~7 |
| `src/validate.rs` `#[cfg(test)]` | cross-ref integrity | ~6 |
| `src/lookup.rs` `#[cfg(test)]` | public API integration, unknown → None | ~7 |
| **Total current** | | **385** |

All unit tests inline (`#[cfg(test)] mod tests`), run with `cargo test --workspace --lib`.

---

## 8. Gate status (12 gates per Diamond discipline)

| Gate | Status | Note |
|---|---|---|
| 1. SPEC | ✅ | this document |
| 2. TDD | ✅ | RED→GREEN verified on Session 2a rename + rule table |
| 3. IMPL | ✅ | minimal, compiles clean, no `# TEMP` markers |
| 4. CLIPPY 0 | ✅ | `--workspace --all-targets -D warnings` |
| 5. MUTATION ≥ 90% | ✅ | **measured 2026-12-21** on the whole crate, the nightly's scope (`cargo mutants -p nika-catalog -- --lib`) · 759 mutants · 657 caught · 91 unviable · 11 missed · 0 timeouts · the 11 are listed with their reasons in the Gate 5 budget below. The 2026-06-10 measure covered only the hand-written logic files (60/62 viable caught) |
| 6. PROPERTY | ✅ | proptest 10 000 cases for capabilities parity |
| 7. BENCHMARKS | ⚠️ | **Exempt** — L0 static data, proptest + structural zero-alloc refactor is the regression guard. Criterion may be added in a future session when signal-to-noise matters. |
| 8. DOCS | ✅ | `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps` clean |
| 9. CANARY E2E | ⚠️ | **Exempt** — no runtime yet |
| 10. PARITY LEGACY | ✅ | proptest vs pre-Session-2a body at HEAD `1a29bd32f` |
| 11. REVIEW SWARM | ✅ | 3-agent pre-commit + 5-agent post-commit on Session 2a |
| 12. ATOMIC COMMIT | ✅ | Session 2a = 2 commits (feat + hardening), Nika 🦋 co-authored |

### Gate 5 budget — eleven survivors (2026-12-03)

<!-- GATE5-EXEMPT: 11 -->

The budget was 2, measured on 2026-06-10 over the hand-written logic files
with the data tables out of scope. The nightly runs the whole crate, where
34 mutants survived. Tests now kill 23 of them, and the budget rises to the
eleven left, deliberately. Three are equivalent. The other eight cannot be
killed through the shipped catalog: a test needs a seam that takes the
catalog or its rules as an argument.

Equivalent (3): no input tells the mutant apart.

1. `admission.rs` `InferenceTariff::reserve` `>` → `>=`. At a write rate
   equal to the input rate, the written-context reservation and the
   uncached one are the same amount, so either branch reserves it.
2. `types/capabilities_view.rs` `ModelCapabilitiesView::reasoning_efforts`
   → `Vec::leak(Vec::new())`. The replacement is the trait's default body,
   an empty slice.
3. `types/capabilities_view.rs` `ModelCapabilitiesView::reasoning_facts` →
   `Default::default()`. The replacement is the default body,
   `ReasoningFacts::default()`.

Not killable with the shipped catalog; needs a seam (8):

4. `validate.rs` `validate_catalog_integrity` → `vec![]`. It validates the
   static catalog, which is valid, so the real function also returns an
   empty list. A broken catalog would kill it, and none can reach the
   function today.
5. `validate.rs` `validate_provider_models` → `()`. Same reason.
6. to 8. `output.rs` `model_output_limit` `>` → `==`, `<` and `>=` in the
   capability-rule filter. No capability rule records `max_output_tokens`
   (all 66 are `None`), so the filter's closure never runs.
9. `output.rs` `model_output_limit` `>` → `>=` on the provider row's limit.
   The generator refuses `max_output_tokens = 0`, so the zero case it would
   change never exists.
10. and 11. `data/models.rs` `model_capabilities` match guard
    `d.eq_ignore_ascii_case(required)` → `true` and → `false`. All 66 rules
    have `api_dialect: None`, so the dialect guard is never evaluated.

The eight become testable without changing behaviour once the validators,
`model_output_limit` and the dialect match take the catalog or the rules
as an argument and are tested with synthetic ones. That would leave the
three equivalents. Not done yet.

The 2026-12-21 nightly read 31 survivors against 11: the model's stated
interface, the shelf's line reader and the catalogue export had grown without
a lib-test that tells 20 of their mutants apart. Tests now kill all 20.
`model_interface` hands its rows to a private `interface_among(models, name)`,
the seam a synthetic list of models needs; it answers as before. Measured the
same day over the whole crate with the gate's own script (cargo-mutants 27.1.0,
4 shards, summed): 759 mutants, 657 caught, 11 missed, 91 unviable. The eleven
are the ones listed above, by name.

`suggest.rs` `a_hit_list_is_ranked_in_bounded_time` ranks on its own
thread under a 5 s deadline and ends the test process when the deadline
passes, writing its line to the stderr handle itself, since libtest
captures `eprintln!` and `exit` drops what it captured. It must sort first
in its module: the nightly runs `cargo test` (`.cargo/mutants.toml` sets
no test tool), which starts tests in name order, and under nextest a hung
sibling holds the run until the slow timeout.

A survivor beyond these eleven (a real MISSED, a new timeout) → RED.

---

## 9. Actual metrics (HEAD post-hardening Session 2a)

| Metric | Value |
|---|---|
| Total src LOC | ~4,350 |
| Build-script LOC | 1,264 + 380 = 1,644 |
| Tests | **385** (was 369 pre-Session-2a) |
| Mutation score | TBD (Phase E2) |
| Clippy warnings | 0 |
| Doc warnings | 0 |
| `.unwrap()` / `.expect(` in prod src | 0 (all in tests) |
| `#[allow(dead_code)]` | 0 |
| `#[non_exhaustive]` public types without `new()` | 0 |
| Largest file | `build.rs` 1,264 LOC |
| Feature matrix | 8 subsets, all green |

---

## 10. Forward-compat — Session 2b outlook

Session 2b will extend `ModelCapabilities` with modalities, tokenizer,
and supported parameters — addressing shadow-zone Gate 2 (cross-provider
structured output parity). The `@1.0` schema stays: every new field
is additive via `Option<T>` + `#[serde(default)]`.

Planned additions:

- `input_modalities: &'static [Modality]` + `Modality` enum (`Text`,
  `Image`, `Audio`, `Video`, `Pdf`) in `src/types/modality.rs`
- `output_modalities: &'static [Modality]`
- `tokenizer: Option<TokenizerFamily>` (`Tiktoken*`, `Claude`, `Llama`,
  `Gemini`, `Mistral`) in `src/types/tokenizer.rs`
- `supported_parameters: &'static [ParamFlag]` (~15 variants incl.
  `ParallelToolCalls`) in `src/types/param_flag.rs`

Rules in `data/model-capabilities.toml` will grow from 9 to ~20.
`CapPatch` extends from 5 `Option<T>` fields to ~9. `emit_cap_patch`
already refactored to a one-line-per-field pattern (Session 2a
hardening) so growth is mechanical.

---

## 11. Audit trail

| Date | Author | Change |
|---|---|---|
| 2026-04-13 | Phase 1 S2 | Initial spec — 3 locked decisions from 8-agent research. |
| 2026-04-13 | Phase 1 S2 | Admitted to workspace. 3-agent review: all P0/P1 fixed. |
| 2026-04-14 | Phase D S1 | `Tag` enum + Cargo features + Shield XOR. |
| 2026-04-14 | Phase D S2a | **TOML-driven `model_capabilities`** + rename `supports_thinking`→`reasoning` + `api_dialect` field + `MaxOutputTokens` variant. Tests 369 → 381. Commits `8c5cb4866` + `e766a122c` (hardening). |
| 2026-04-14 | Phase D S2a post-hardening | 5-agent deep audit + 12 `new()` constructors + build.rs split under 1500 LOC + rustdoc Gate 8 green + emit_cap_patch helper refactor. Tests 381 → 385. |

🦋

## Exact inference admission tariffs

`data/inference-admission.toml` is a separately dated official-source catalog,
generated by `nika-catalog-codegen`, never a rewrite of models.dev provenance.
`InferenceTariff::new(provider, model, endpoint)` only accepts exact bindings;
there is no substring lookup, gateway nickname inference or free unpriced row.
`reserve(output)` prices full context at the maximum input/cache rate and the
explicit output cap. `price` uses checked integer nano-USD/token arithmetic;
cache is a subset of input and thinking is included in output. Integral rates
avoid downward quote rounding. Missing or invalid tariff axes are rejected by
codegen. A tariff marked `declared_free = true` must explicitly supply zero for
every required input, output and cached-input rate; without that declaration,
every required rate must be positive. A missing axis, a partly-zero tariff, a
model-name suffix or a models.dev zero-price row does not establish free
admission. The declared free tariff remains bound to its exact provider, model,
endpoint and qualified request shape, with a bounded output. The first rows use
peak DeepSeek rates observed 2026-09-24; no time
discount is inferred. Pricing can change externally: these are pinned admission
estimates, not authoritative invoices or a hard external charge guarantee.

## Reasoning-effort capability data

`ModelCapabilities.reasoning_efforts` lists the closed `ReasoningLevel` words
qualified for a model. Its default is empty, not inherited support from a
model name or generic reasoning flag. The exact `deepseek-v4-pro` and
`deepseek-flash` rules each list `low`, `high`, and `max` (each observed on its
own); historical aliases and gateway routes inherit neither qualification. The
provider adapter separately checks the exact
direct endpoint. Capability data alone proves neither account availability
nor a successful inference call or the server's internal reasoning effort.

## A model's output facts (added 2026-10-11)

`output.rs` answers what a caller needs before it sizes or writes a cap, from the records alone
(features `providers` and `capabilities`):

- `model_output_limit(provider, name)` is the output limit the catalog records, with where it
  is recorded: a capability rule's, else the provider row's for that exact model id. `None`
  when it records none; a route's own limit (an endpoint-bound tariff) is a run fact.
- `generated_cap(provider, name, base, room)` is the cap a caller generates: raised to `room`
  when a rule records the model as reasoning, never above the recorded limit.
- `output_caps(provider, name, room)` (feature `serde` too) is the JSON an authoring seat reads
  before it writes. Reasoning is `recorded` only when a rule records it (the catalog default is
  no evidence, so every other model is `unrecorded`). It lists the documented
  `run.reasoning.effort` levels and suggests `room` within the recorded limit. Whether thinking
  counts inside the cap stays `unknown`, and the route is resolved at run time.

They descended from `nika-compile`'s seat sizing, which keeps the room it generates and reads
them here; no record or rule changed.

## Reasoning facts

`ModelCapabilities.reasoning_facts` (`ReasoningFacts`, also read through
`ModelCapabilitiesView::reasoning_facts`) records three facts, each `None` when
no rule records it: `reasons_by_default` (the model reasons when the request
names no reasoning control), `counts_in_output_cap` (that reasoning is spent
inside the request's output cap, so a cap too small leaves no answer) and
`thinking_off` (`ThinkingOff`: how a `.nika` file turns it off on this engine,
`ByDefault`, `Disabled`, `BudgetZero`, `NotReached` or `Never`). A rule writes them as
`reasoning_facts = { by_default, in_output_cap, off }`; `[defaults]` records
none, so an unrecorded model stays unknown rather than assumed from its name
or its `reasoning` flag. `by_default = false` on a rule that does not set
`reasoning` records a model that cannot reason (2026-12-22): `nika check` refuses
`thinking: { enabled: true }` on such a model alone.

The rows recorded on 2026-10-10: DeepSeek `deepseek-flash` and
`deepseek-v4-pro` on the direct API (reasons, counted, `Disabled` since
2026-12-22: `thinking: { enabled: false }` is sent as the documented
`thinking: {type: disabled}`), `gemini-2.5-flash` on
the Gemini API (reasons, counted, `BudgetZero`), `gemini-2.5-pro` (reasons,
counted, `Never`: the API floor is 128) and Claude on Anthropic's API (does not
reason unless a budget asks, counted, `ByDefault`). The rows recorded on
2026-12-22: the six Gemini 3 text models on the Gemini API (reasons, counted,
`Never`: the lowest level is « near-off »; no level is sent, and `nika check`
hints their caps under 256 tokens where it refuses other reasoning seats) and
OpenAI's GPT-4 models, on Azure too (cannot reason). Two rules carry facts for
one provider ahead of a broader rule, `claude-on-anthropic` and
`gemini-2-5-flash-api`, and repeat its caps; a catalog test keeps them equal.
nika-providers tests pin `thinking_off` and `reasons_by_default` to what each
wire sends. Facts describe documented and observed behavior, not a guarantee
of a given call's reasoning.

`carries_thinking_switch(provider, name, enabled)` and
`carries_thinking_budget(provider)` say what a route is sent of a task's
`thinking:` (2026-12-22): the off switch where the provider documents one field
for every model it serves (DeepSeek, llama.cpp, Ollama) or the model's row
records `BudgetZero`, the on switch on DeepSeek alone, a budget on the Anthropic
routes and Gemini. A nika-providers test holds every wire's body to these two
answers, and the check's `thinking-not-sent` hint says the rest, so no part of
the block is dropped without a word: a model with no recorded reasoning is
unknown, and its line says that nothing is sent and that the model decides.
`typed_answer_thinking_budget(provider, name)` is the budget Gemini 2.5 is sent
unasked with a typed answer under `max_tokens`, unless the task asks to reason.

## Dated media prices (C-D3 · added 2026-10-27)

`data/media_prices.rs` is a hand-sourced table of the paid media models'
public rates, apart from the generated models.dev snapshot (which carries no
per-image or per-character rate). Every `MediaRate` row names its builtin,
provider, model id, `MediaUnit`, USD rate, official source page and the date
the page was read (`MEDIA_PRICING_AS_OF`); a row states only what its source
states. Three units: `Image { size, quality }` (one delivered image of a size
or resolution class at a quality, the admission floor and the bill of an
image response that reports no usage), `MillionCharacters` (speech, exact
from the text before the call) and `MillionTokens(TokenAxis)` (text input,
image input, image output, and text and thinking output where the page gives
one). `find_media_model(tool, provider, model)` returns the `MediaModel`
handle; `image_floor` picks the listed row of a request's size class and
quality, else the lowest listed over what the request leaves open (`quality:
auto`, an unlisted size), and `image_ceiling` the highest (what an image
whose response reports no usage is billed at); `image_usage_usd` bills each reported axis at its
rate and an unsplit remainder at the highest rate it could fall under, never
below; `speech_usd` is rate × characters. `builtin_media_price(tool,
provider, model)` classifies a call: `Unmetered` (local · mock · `system`),
`PerCall` (xAI, priced per image whatever the model), `Rated` (a model the
table lists; an absent `model:` is the provider's default,
`builtin_media_default_model`, kept equal to the builtin's by its tests) or
`Unknown` (any other paid model: unknown spend, never free).
`media_pricing_record()` (serde feature) is the table as the run's prologue
records it. The 2026-10-27 rows: `OpenAI` `gpt-image-2` (per image at
1024x1024, 1024x1536 and 1536x1024 for low, medium and high, and its token
rates), `gpt-image-2.5-sunburst` and `-flare` (token rates only), the five
Gemini image models (per image by resolution class and their token rates),
`tts-1` and `tts-1-hd` per character, and nine `ElevenLabs` model ids under
their page families. Unpriced on purpose: `gpt-4o-mini-tts` (no per-call
price, no usage in its response), `gpt-image-1.5` and `gpt-image-1-mini`
(shut down 2026-12-01). Prices change externally: the rows are dated
estimates for floors and bills, never a provider's invoice.
