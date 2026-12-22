// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! LLM provider catalog entry.
//!
//! Model information is *folded into* the provider (per the
//! `NIKA_PCK_FINAL_TYPES.md` decision): a `Model` is never first-class,
//! it lives as one entry inside a provider's `models` list. The caller
//! who wants "Claude Sonnet 4.5" grabs the provider and asks for the
//! `"sonnet"` model nickname.
//!
//! All entries are materialised by `build.rs` from `data/llm-providers.toml`
//! and embedded as `&'static [Provider]` at compile time — zero runtime
//! parse cost, O(1) case-insensitive lookup via the `PROVIDER_INDEX` phf.

/// A single model exposed by a provider, with budget metadata.
///
/// `id` is the short nickname used by workflows (`provider: anthropic,
/// model: sonnet`). `model` is the wire-level identifier sent to the
/// provider's API (`claude-sonnet-4-5-20250929`).
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct ProviderModel {
    /// Short nickname (e.g. `"sonnet"`, `"haiku"`, `"mini"`).
    pub id: &'static str,
    /// Wire identifier sent to the provider API.
    pub model: &'static str,
    /// Maximum context window in tokens (input + output combined).
    pub context_window_tokens: u32,
    /// Maximum tokens the model can emit in a single response.
    pub max_output_tokens: u32,
    /// How the model answers: with text, or with a bounded choice (spec 02 §Classification).
    #[cfg_attr(
        feature = "serde",
        serde(skip_serializing_if = "ModelInterface::is_generative")
    )]
    pub interface: ModelInterface,
}

impl ProviderModel {
    /// Explicit constructor — required because the struct is
    /// `#[non_exhaustive]` (invariant #19). The model answers with text.
    #[must_use]
    pub const fn new(
        id: &'static str,
        model: &'static str,
        context_window_tokens: u32,
        max_output_tokens: u32,
    ) -> Self {
        Self {
            id,
            model,
            context_window_tokens,
            max_output_tokens,
            interface: ModelInterface::Generative,
        }
    }

    /// The same model answering through `interface`.
    #[must_use]
    pub const fn with_interface(mut self, interface: ModelInterface) -> Self {
        self.interface = interface;
        self
    }
}

/// How a model answers (spec 02 §Classification · stdlib/providers §Model interfaces): a fact of
/// the catalog, recorded beside the model's limits.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum ModelInterface {
    /// The model answers with text: the contract every generative provider implements.
    #[default]
    Generative,
    /// The model answers a bounded choice natively and reports its probabilities: it answers
    /// only an `infer:` with `classify:`.
    Decision,
}

impl ModelInterface {
    /// Whether the model answers with text.
    #[must_use]
    pub const fn is_generative(&self) -> bool {
        matches!(self, Self::Generative)
    }

    /// The catalog's word: `generative` · `decision`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Generative => "generative",
            Self::Decision => "decision",
        }
    }
}

/// Sourced facts about one catalogued model (schema `@1.2`), keyed by its
/// provider id and wire id: where and when the row's two token limits were
/// read and, when the provider publishes one, its retirement floor. A wire
/// with no entry has curated limits with no recorded source.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct ModelFacts {
    /// Canonical provider id.
    pub provider: &'static str,
    /// Wire identifier sent to the provider API.
    pub model: &'static str,
    /// Where the row's token limits were read.
    pub limits_source: Option<&'static str>,
    /// The date `limits_source` was read (`YYYY-MM-DD`).
    pub limits_as_of: Option<&'static str>,
    /// The retirement floor the provider publishes for this model.
    pub lifecycle: Option<ModelLifecycle>,
}

impl ModelFacts {
    /// Explicit constructor — required because [`ModelFacts`] is
    /// `#[non_exhaustive]` (invariant #19).
    #[must_use]
    pub const fn new(
        provider: &'static str,
        model: &'static str,
        limits_source: Option<&'static str>,
        limits_as_of: Option<&'static str>,
        lifecycle: Option<ModelLifecycle>,
    ) -> Self {
        Self {
            provider,
            model,
            limits_source,
            limits_as_of,
            lifecycle,
        }
    }
}

/// A retirement floor a provider publishes: the model is not retired before
/// [`Self::retires_not_before`], and the provider names [`Self::successor`],
/// another wire of the same provider. A floor, never a retirement date, until
/// [`Self::retired`] says the provider retired the model; then
/// [`Self::redirects_to`] says whether another one answers its name. The
/// catalogue never switches a model on its own.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct ModelLifecycle {
    /// The earliest date the provider may retire the model (`YYYY-MM-DD`);
    /// for a retired one, the date it published, or the day its page was read
    /// when it published none.
    pub retires_not_before: &'static str,
    /// The wire the provider names as its successor.
    pub successor: &'static str,
    /// The provider's lifecycle page.
    pub source: &'static str,
    /// The date the page was read (`YYYY-MM-DD`).
    pub as_of: &'static str,
    /// The page says the provider retired the model: a call on its own route
    /// fails, or [`Self::redirects_to`] answers it.
    pub retired: bool,
    /// The wire that answers a retired model's name on the provider's own
    /// route, at that wire's price. `None` on a retired model: its call fails.
    pub redirects_to: Option<&'static str>,
}

impl ModelLifecycle {
    /// Explicit constructor — required because [`ModelLifecycle`] is
    /// `#[non_exhaustive]` (invariant #19). A floor: not retired.
    #[must_use]
    pub const fn new(
        retires_not_before: &'static str,
        successor: &'static str,
        source: &'static str,
        as_of: &'static str,
    ) -> Self {
        Self {
            retires_not_before,
            successor,
            source,
            as_of,
            retired: false,
            redirects_to: None,
        }
    }
}

/// A provider's sourced data-handling policy — THE sovereignty facts
/// (schema `@1.1`).
///
/// Vendored from primary sources (the provider's own policy pages), one
/// claim per field, with the citation riding in [`Self::source`]. The
/// whole table is optional on [`Provider`]: an absent policy means *no
/// sourced policy has been vendored*, and MUST NOT be read as "does not
/// train" or "retains nothing" — absence of the fact, never a fact.
///
/// # `trains` is a class, not a bool
///
/// Real policies do not collapse to yes/no: `"no"` · `"yes"` ·
/// `"opt-out"` (trains unless you act) · `"split"` (one answer for paid
/// traffic, another for free) · `"passthrough"` (aggregators — their
/// layer does not train but the routed-to provider decides). A bool
/// here would force a lie on three of the five classes.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct DataPolicy {
    /// Does the provider train on API traffic: `"no"` · `"yes"` ·
    /// `"opt-out"` · `"split"` · `"passthrough"` (closed set,
    /// build-time validated).
    pub trains: &'static str,
    /// Default retention of API payloads, as the policy states it —
    /// `"none"` · a day count like `"30"` · `"unspecified"`. Free text
    /// (never empty): retention wording varies too much to close yet.
    pub retention: &'static str,
    /// Zero-data-retention availability: `"yes"` · `"enterprise-only"` ·
    /// `"no"` · `"local"` (the question does not arise — nothing leaves
    /// the machine). Closed set, build-time validated.
    pub zdr: &'static str,
    /// Citation for the claims — policy URL and/or date. Never empty:
    /// a policy row without a source is refused by the generator.
    pub source: &'static str,
}

impl DataPolicy {
    /// Explicit constructor — required because [`DataPolicy`] is
    /// `#[non_exhaustive]` (invariant #19) and the generated static is
    /// const-constructed.
    #[must_use]
    pub const fn new(
        trains: &'static str,
        retention: &'static str,
        zdr: &'static str,
        source: &'static str,
    ) -> Self {
        Self {
            trains,
            retention,
            zdr,
            source,
        }
    }
}

/// The model a provider's own documentation names as its most capable
/// (schema `@1.4`), with the page that says so and the day it was read.
///
/// Optional on [`Provider`]: an absent claim means *no sourced claim has
/// been vendored*, and MUST NOT be read as "the default model is the
/// strongest". A caller that wants the strongest model and finds none
/// falls back to [`Provider::default_model`] and says so.
///
/// The claim is the provider's, read on [`Self::as_of`]: a provider that
/// ships a stronger model later makes this row stale until the snapshot
/// is refreshed, which the date lets a reader see.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct StrongestModel {
    /// Wire identifier, one of the provider's listed models (build-time
    /// validated).
    pub model: &'static str,
    /// The provider's own page that names the model (`https://`).
    pub source: &'static str,
    /// The day that page was read (`YYYY-MM-DD`).
    pub as_of: &'static str,
}

impl StrongestModel {
    /// Explicit constructor — required because [`StrongestModel`] is
    /// `#[non_exhaustive]` (invariant #19).
    #[must_use]
    pub const fn new(model: &'static str, source: &'static str, as_of: &'static str) -> Self {
        Self {
            model,
            source,
            as_of,
        }
    }
}

/// LLM provider catalog entry.
///
/// Generated into `$OUT_DIR/providers.rs` by the crate's `build.rs`
/// from `data/llm-providers.toml`. All fields are `&'static` — every
/// entry is embedded in the binary at compile time.
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Provider {
    /// Canonical id (e.g. `"anthropic"`, always lowercase).
    pub id: &'static str,
    /// Human-readable name (e.g. `"Anthropic Claude"`).
    pub name: &'static str,
    /// Alternative names that resolve to this provider (e.g. `["claude"]`).
    pub aliases: &'static [&'static str],
    /// Environment variable for the API key (e.g. `"ANTHROPIC_API_KEY"`).
    pub env_var: &'static str,
    /// Accepted key prefixes for format validation. Empty = no constraint.
    /// Multi-prefix supports providers like `OpenAI` (`sk-proj-` OR `sk-`).
    pub key_prefixes: &'static [&'static str],
    /// Default model (wire identifier) to use when the caller does not specify one.
    pub default_model: &'static str,
    /// Cheap / fast model (wire identifier) for repair passes and cost-sensitive tasks.
    pub cheap_model: &'static str,
    /// Whether this provider requires an API key to function.
    pub requires_key: bool,
    /// Short description of the provider.
    pub description: &'static str,
    /// Known models exposed by this provider (nickname → wire model).
    pub models: &'static [ProviderModel],
    /// Wire-protocol dialect this provider speaks at the HTTPS layer.
    ///
    /// Used by capability rules (see `data/model-capabilities.toml`) and
    /// future adapter-sharing to identify provider families that speak the
    /// same request/response schema — e.g. `openai-chat` covers `OpenAI`,
    /// `OpenRouter`, `Azure`, and the OpenAI-compat modes of `Mistral` /
    /// `Groq` / `xAI` / `DeepSeek`.
    ///
    /// Closed set, validated at build time:
    /// `"anthropic" | "openai-chat" | "openai-responses" | "gemini" |
    /// "cohere" | "ai21" | "bedrock" | "voyage" | "system-one" | "mock"`.
    /// `None` means bespoke / no known family (rare).
    ///
    /// Note: Session 2a capability rules scope by `providers` (exact id match)
    /// for parity with the legacy body. `api_dialect` is populated now so
    /// rules authored in Session 2b+ can switch to dialect scoping without a
    /// schema bump on `data/llm-providers.toml`.
    pub api_dialect: Option<&'static str>,
    /// Typed tags describing capabilities, deployment, and economics.
    /// Sorted + deduplicated (enforced by build.rs assertion).
    pub tags: &'static [crate::types::Tag],
    /// Community / vendor-specific tags not in the core [`Tag`](crate::types::Tag) enum.
    /// No validation — passthrough escape hatch for extension crates.
    ///
    /// # Safety (Gate 1 — nika serve input trust)
    ///
    /// These strings come from TOML authored by pck maintainers, NOT
    /// end-users. Never pass `extra_tags` values into template engines,
    /// prompts, or shell commands without treating them as untrusted.
    pub extra_tags: &'static [&'static str],
    /// Sourced data-handling policy (schema `@1.1`) — see [`DataPolicy`].
    /// `None` = no sourced policy vendored yet, which says NOTHING about
    /// what the provider does with your data.
    pub data_policy: Option<DataPolicy>,
    /// The model the provider names as its most capable (schema `@1.4`) —
    /// see [`StrongestModel`]. `None` = no sourced claim vendored yet.
    pub strongest: Option<StrongestModel>,
}

impl Provider {
    /// Explicit constructor — required because [`Provider`] is
    /// `#[non_exhaustive]` (invariant #19). Every field of the runtime
    /// representation must be supplied.
    ///
    /// Consumers generally do not construct [`Provider`] values: the
    /// catalog is generated by `build.rs` from
    /// `data/llm-providers.toml`. This constructor exists for
    /// community-extension crates that plug external providers into
    /// `CatalogOverlay`, and for in-crate test fixtures that cannot
    /// use struct-literal syntax once another crate consumes the type.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    // REASON: 14 fields reflect the real wire-protocol surface of an LLM
    // provider. A builder would split construction across many partial
    // states; for a static-compiled catalog record, a single call with
    // named arguments at the call site is clearer. The
    // `too_many_arguments` heuristic does not apply here.
    pub const fn new(
        id: &'static str,
        name: &'static str,
        aliases: &'static [&'static str],
        env_var: &'static str,
        key_prefixes: &'static [&'static str],
        default_model: &'static str,
        cheap_model: &'static str,
        requires_key: bool,
        description: &'static str,
        models: &'static [ProviderModel],
        api_dialect: Option<&'static str>,
        tags: &'static [crate::types::Tag],
        extra_tags: &'static [&'static str],
        data_policy: Option<DataPolicy>,
    ) -> Self {
        Self {
            id,
            name,
            aliases,
            env_var,
            key_prefixes,
            default_model,
            cheap_model,
            requires_key,
            description,
            models,
            api_dialect,
            tags,
            extra_tags,
            data_policy,
            strongest: None,
        }
    }

    /// The same entry with a sourced strongest-model claim. [`Self::new`]
    /// keeps its arguments, so an extension crate written before schema
    /// `@1.4` still compiles and carries no claim.
    #[must_use]
    pub const fn with_strongest(mut self, strongest: StrongestModel) -> Self {
        self.strongest = Some(strongest);
        self
    }

    /// The wire identifier to use when the caller asks for this provider's
    /// strongest model: the sourced claim, else the default model. The
    /// second value tells whether a sourced claim answered.
    #[must_use]
    pub const fn strongest_or_default(&self) -> (&'static str, bool) {
        match self.strongest {
            Some(strongest) => (strongest.model, true),
            None => (self.default_model, false),
        }
    }
}

/// Validate an API key format against a provider's declared prefixes.
///
/// Rules:
///   * empty key → `false`
///   * empty `key_prefixes` → any non-empty key is accepted
///   * otherwise, key must start with one of the declared prefixes
#[must_use]
pub fn validate_key_format(provider: &Provider, key: &str) -> bool {
    if key.is_empty() {
        return false;
    }
    if provider.key_prefixes.is_empty() {
        return true;
    }
    provider.key_prefixes.iter().any(|p| key.starts_with(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    const _: () = {
        const fn assert_copy_send_sync<T: Copy + Send + Sync>() {}
        const fn assert_send_sync<T: Send + Sync>() {}
        assert_copy_send_sync::<ProviderModel>();
        // Provider is intentionally not Copy — 10 pointer-width fields
        // (~160 bytes on 64-bit) make implicit memcpy a footgun when
        // passed by value. Always pass `&Provider`.
        assert_send_sync::<Provider>();
    };

    const SONNET_MODELS: &[ProviderModel] = &[ProviderModel {
        id: "sonnet",
        model: "claude-sonnet-4-5-20250929",
        context_window_tokens: 200_000,
        max_output_tokens: 8_192,
        interface: ModelInterface::Generative,
    }];

    fn anthropic_fixture() -> Provider {
        const PREFIXES: &[&str] = &["sk-ant-"];
        Provider {
            id: "anthropic",
            name: "Anthropic Claude",
            aliases: &["claude"],
            env_var: "ANTHROPIC_API_KEY",
            key_prefixes: PREFIXES,
            default_model: "claude-sonnet-4-5-20250929",
            cheap_model: "claude-sonnet-4-5-20250929",
            requires_key: true,
            description: "Claude models.",
            models: SONNET_MODELS,
            api_dialect: Some("anthropic"),
            tags: &[],
            extra_tags: &[],
            data_policy: None,
            strongest: None,
        }
    }

    /// The interface's word is the catalog's, and only a generative model answers with text.
    #[test]
    fn an_interface_has_the_catalogs_word_and_only_one_answers_with_text() {
        assert_eq!(ModelInterface::Generative.as_str(), "generative");
        assert_eq!(ModelInterface::Decision.as_str(), "decision");
        assert!(ModelInterface::Generative.is_generative());
        assert!(!ModelInterface::Decision.is_generative());
        assert_eq!(ModelInterface::default(), ModelInterface::Generative);
    }

    #[test]
    fn construct_provider_with_models() {
        let p = anthropic_fixture();
        assert_eq!(p.models.len(), 1);
        assert_eq!(p.models[0].id, "sonnet");
    }

    /// With no sourced claim the strongest model is the default one, and the
    /// answer says no claim stood behind it; a claim replaces it whole.
    #[test]
    fn the_strongest_model_is_the_sourced_claim_or_the_default_said_as_such() {
        let plain = anthropic_fixture();
        assert_eq!(plain.strongest, None);
        assert_eq!(
            plain.strongest_or_default(),
            ("claude-sonnet-4-5-20250929", false)
        );

        let claim = StrongestModel::new("claude-top", "https://example.com/models", "2026-12-19");
        let sourced = anthropic_fixture().with_strongest(claim);
        assert_eq!(sourced.strongest, Some(claim));
        assert_eq!(sourced.strongest_or_default(), ("claude-top", true));
        assert_eq!(sourced.default_model, plain.default_model);
        assert_eq!(sourced.cheap_model, plain.cheap_model);
    }

    #[test]
    fn validate_key_accepts_matching_single_prefix() {
        let p = anthropic_fixture();
        assert!(validate_key_format(&p, "sk-ant-abc"));
        assert!(!validate_key_format(&p, "sk-proj-abc"));
    }

    #[test]
    fn validate_key_accepts_any_of_disjunctive_prefixes() {
        const MULTI: &[&str] = &["sk-proj-", "sk-"];
        let p = Provider {
            id: "openai",
            name: "OpenAI",
            aliases: &[],
            env_var: "OPENAI_API_KEY",
            key_prefixes: MULTI,
            default_model: "gpt-4o",
            cheap_model: "gpt-4o",
            requires_key: true,
            description: "OpenAI.",
            models: &[],
            api_dialect: Some("openai-chat"),
            tags: &[],
            extra_tags: &[],
            data_policy: None,
            strongest: None,
        };
        assert!(validate_key_format(&p, "sk-proj-abc"));
        assert!(validate_key_format(&p, "sk-abc"));
        assert!(!validate_key_format(&p, "pk-abc"));
    }

    #[test]
    fn validate_key_rejects_empty_key() {
        assert!(!validate_key_format(&anthropic_fixture(), ""));
    }

    #[test]
    fn provider_model_new_builds_all_fields() {
        let m = ProviderModel::new("sonnet", "claude-sonnet-4-5-20250929", 200_000, 8_192);
        assert_eq!(m.id, "sonnet");
        assert_eq!(m.model, "claude-sonnet-4-5-20250929");
        assert_eq!(m.context_window_tokens, 200_000);
        assert_eq!(m.max_output_tokens, 8_192);
    }

    #[test]
    fn provider_new_builds_all_fields_including_api_dialect() {
        const PREFIXES: &[&str] = &["sk-ant-"];
        let p = Provider::new(
            "anthropic",
            "Anthropic Claude",
            &["claude"],
            "ANTHROPIC_API_KEY",
            PREFIXES,
            "claude-sonnet-4-5-20250929",
            "claude-haiku-4-5-20251001",
            true,
            "Claude models.",
            SONNET_MODELS,
            Some("anthropic"),
            &[],
            &[],
            None,
        );
        assert_eq!(p.id, "anthropic");
        assert_eq!(p.aliases, &["claude"]);
        assert_eq!(p.api_dialect, Some("anthropic"));
        assert_eq!(p.models.len(), 1);
        assert_eq!(p.data_policy, None);
    }

    #[test]
    fn validate_key_accepts_any_when_no_prefixes_declared() {
        let p = Provider {
            id: "mistral",
            name: "Mistral",
            aliases: &[],
            env_var: "MISTRAL_API_KEY",
            key_prefixes: &[],
            default_model: "mistral-large-latest",
            cheap_model: "mistral-large-latest",
            requires_key: true,
            description: "Mistral.",
            models: &[],
            api_dialect: Some("openai-chat"),
            tags: &[],
            extra_tags: &[],
            data_policy: None,
            strongest: None,
        };
        assert!(validate_key_format(&p, "any-format"));
        assert!(!validate_key_format(&p, ""));
    }

    #[test]
    fn data_policy_new_builds_all_fields() {
        const P: DataPolicy = DataPolicy::new(
            "no",
            "none",
            "local",
            "local runtime · no egress by construction",
        );
        assert_eq!(P.trains, "no");
        assert_eq!(P.retention, "none");
        assert_eq!(P.zdr, "local");
        assert_eq!(P.source, "local runtime · no egress by construction");
    }

    #[test]
    fn provider_carries_optional_data_policy() {
        // Presence and absence are two different facts: a fixture with a
        // vendored policy exposes it; the default fixture stays None and
        // must never read as an implicit "does not train".
        let mut p = anthropic_fixture();
        assert_eq!(p.data_policy, None, "no policy vendored by default");
        p.data_policy = Some(DataPolicy::new(
            "no",
            "30",
            "enterprise-only",
            "policy page",
        ));
        let dp = p.data_policy.expect("vendored");
        assert_eq!(dp.trains, "no");
        assert_eq!(dp.zdr, "enterprise-only");
    }
}
