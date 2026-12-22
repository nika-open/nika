// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The catalog wire projection — what `nika catalog --json` and the MCP
//! `nika_catalog` tool emit.
//!
//! The embedded provider catalog (providers · models · capabilities) is
//! typed and build-time generated, but until this module it left the
//! binary on no wire — every IDE/agent consumer re-bundled its own copy
//! and drifted generationally. This projection is the single machine
//! surface; clients paint it, never re-derive it.
//!
//! # Wire contract
//!
//! Versioned envelope: `catalog_version: 1`. Evolution is ADDITIVE-ONLY —
//! new fields may appear, existing fields never change meaning or
//! disappear within a version. Consumers must ignore unknown fields.
//!
//! Pricing is deliberately NOT part of this payload — rates live in the
//! feature-gated pricing catalog (TOML-externalised) and are never
//! hardcoded into client bundles.
//!
//! The structs serialize with `serde` only (no `Deserialize`): this is an
//! OUTPUT-ONLY projection. Wire consumers parse JSON; Rust consumers
//! (Olympus cockpit · future cortex overlays) read the typed views.

use serde::Serialize;

use crate::types::{JsonMode, Modality, Provider, ProviderModel, Tag};

/// Version marker of the `nika catalog --json` envelope. Additive-only.
pub const CATALOG_EXPORT_VERSION: u32 = 1;

/// The full catalog projection (`catalog_version` + every provider).
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct CatalogExport {
    /// Envelope version (see [`CATALOG_EXPORT_VERSION`]).
    pub catalog_version: u32,
    /// Every embedded provider, in catalog order.
    pub providers: Vec<ProviderExport>,
}

/// One provider entry of the wire projection.
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct ProviderExport {
    /// Canonical id (`"anthropic"`, always lowercase).
    pub id: &'static str,
    /// Human-readable name (`"Anthropic Claude"`).
    pub name: &'static str,
    /// Alternative names resolving to this provider (`["claude"]`).
    pub aliases: &'static [&'static str],
    /// Environment variable carrying the API key (`"ANTHROPIC_API_KEY"`).
    /// The NAME only — no surface here ever reads or emits the value.
    pub env_var: &'static str,
    /// Whether the provider needs an API key at all.
    pub requires_key: bool,
    /// Whether this provider runs locally (mirrors the `local` tag —
    /// sovereignty-relevant: local providers cost zero keys, zero network).
    pub local: bool,
    /// Default model (wire identifier) when the caller names none.
    pub default_model: &'static str,
    /// Cheap/fast model (wire identifier) for repair and cost-sensitive passes.
    pub cheap_model: &'static str,
    /// The model the provider's own documentation names as its most capable
    /// (wire identifier). `null` when no sourced claim is vendored: a caller
    /// that wants the strongest model then takes `default_model` and says so.
    pub strongest_model: Option<&'static str>,
    /// The day the provider's page behind `strongest_model` was read
    /// (`YYYY-MM-DD`), so a reader sees how old the claim is. `null` with it.
    pub strongest_model_as_of: Option<&'static str>,
    /// Short human description.
    pub description: &'static str,
    /// Wire-protocol dialect family (`"openai-chat"` · `"anthropic"` · …),
    /// `None` for bespoke protocols.
    pub api_dialect: Option<&'static str>,
    /// Whether a model of this provider RESOLVES in this build — `false`
    /// means the catalog knows the vendor and the engine carries no
    /// adapter, so `nika check` refuses at the MODELS rung with the same
    /// verb: *"provider `x` does not resolve in THIS binary"*.
    ///
    /// The word is the refusal rung's, on purpose. « wired » already
    /// names a DIFFERENT set one screen away — the run registry behind
    /// `nika_cli_host::machine_truth::MachineTruth::wired`, which
    /// excludes the `mock` test lane. Two sets, two words; a synonym
    /// here would re-create the very A-06 confusion that module exists
    /// to cure.
    ///
    /// Never typed and never readable here: the catalog is L0 data, the
    /// adapters are L1.5 code, and `nika_catalog::export` is gated off
    /// inside `nika-providers` — so the fact can only be STATED by the
    /// L4 surface that holds both. [`CatalogExport::with_resolvable`] is
    /// the ONLY path to `true`, and its one honest argument is
    /// `nika_providers::CANONICAL_IDS`.
    ///
    /// A projection built by [`catalog_export`] alone claims nothing —
    /// every row reads `false`. The two surfaces that emit this
    /// projection to a human or an agent (`nika catalog` · the MCP
    /// `nika_catalog` tool) are pinned to the adapter set by
    /// `nika-cli/tests/catalog_family.rs`.
    pub resolves: bool,
    /// Typed capability/deployment/economics tags, kebab-case.
    pub tags: Vec<&'static str>,
    /// Known models (nickname → wire id) with resolved capabilities. A model
    /// its provider retired is not one to offer, so it is left out.
    pub models: Vec<ModelExport>,
}

/// One model entry of a provider, with its resolved capabilities.
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct ModelExport {
    /// Short nickname used by workflows (`"sonnet"`, `"mini"`).
    pub id: &'static str,
    /// Wire identifier sent to the provider API.
    pub model: &'static str,
    /// Pasteable workflow id (`xai/grok-3`) — canonical provider + wire id.
    pub paste_id: String,
    /// `decision` for a model that answers a bounded choice natively and
    /// only an `infer:` with `classify:`; absent for a model that answers
    /// with text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interface: Option<&'static str>,
    /// Maximum context window in tokens (input + output combined).
    pub context_window_tokens: u32,
    /// Maximum tokens the model can emit in one response.
    pub max_output_tokens: u32,
    /// Capabilities resolved through the TOML rule table
    /// ([`crate::model_capabilities`]) against the WIRE identifier.
    pub capabilities: CapabilitiesExport,
}

/// The IDE-relevant capability slice of one model.
///
/// A deliberate SUBSET of [`crate::types::ModelCapabilities`] — the three
/// answers an authoring surface needs for hover/completion (can it see
/// images? does it reason? how strong is its JSON discipline?). More
/// fields arrive additively as consumers need them.
#[derive(Debug, Clone, Serialize)]
#[non_exhaustive]
pub struct CapabilitiesExport {
    /// Model exposes a reasoning / extended-thinking mode.
    pub reasoning: bool,
    /// Model accepts image input (vision).
    pub vision: bool,
    /// Structured-output discipline: `"unavailable"` · `"object"` ·
    /// `"schema"` · `null` when the rule table does not know.
    pub json_mode: Option<&'static str>,
}

impl ProviderExport {
    /// The human listing's model cell — pasteable ids, joined, so
    /// `nika catalog` prints `xai/grok-3` instead of only `2 models`
    /// (B18 / issue 1306).
    #[must_use]
    pub fn human_model_ids(&self) -> String {
        let mut ids: Vec<&str> = Vec::with_capacity(self.models.len());
        for model in &self.models {
            if !ids.contains(&model.paste_id.as_str()) {
                ids.push(model.paste_id.as_str());
            }
        }
        ids.join(" · ")
    }
}

impl CatalogExport {
    /// State which provider ids resolve in THIS build.
    ///
    /// The ONE setter of [`ProviderExport::resolves`] — there is no
    /// other path to `true`. The set arrives as a parameter because the
    /// fact lives one layer up (`nika_providers::CANONICAL_IDS`) and an
    /// L0 catalog cannot read it; a hand-maintained mirror of that list
    /// inside the catalog data would be the next drift.
    ///
    /// Ids absent from the catalog are ignored: the runtime carries
    /// engines the catalog data does not, and this projection speaks
    /// only about rows it has.
    #[must_use]
    pub fn with_resolvable(mut self, resolvable_ids: &[&str]) -> Self {
        for provider in &mut self.providers {
            provider.resolves = resolvable_ids.contains(&provider.id);
        }
        self
    }
}

/// Build the full catalog projection from the embedded catalogs.
///
/// Pure over compile-time data: zero I/O, zero network, deterministic
/// for a given binary. Capabilities are resolved per model through
/// [`crate::model_capabilities`] using the provider id + WIRE model id
/// (the rule table matches wire names, not nicknames).
///
/// Every row leaves here `resolves: false` — this function makes no
/// claim about what the engine can reach. A surface a human or an agent
/// reads chains [`CatalogExport::with_resolvable`] over the adapter
/// layer's own id list (`nika_providers::CANONICAL_IDS`) first.
#[must_use]
pub fn catalog_export() -> CatalogExport {
    CatalogExport {
        catalog_version: CATALOG_EXPORT_VERSION,
        providers: crate::all_providers().iter().map(provider_export).collect(),
    }
}

/// Project one provider entry (models resolved through the rule table).
fn provider_export(p: &Provider) -> ProviderExport {
    ProviderExport {
        id: p.id,
        name: p.name,
        aliases: p.aliases,
        env_var: p.env_var,
        requires_key: p.requires_key,
        local: p.tags.iter().any(|t| matches!(t, Tag::Local)),
        default_model: p.default_model,
        cheap_model: p.cheap_model,
        strongest_model: p.strongest.map(|s| s.model),
        strongest_model_as_of: p.strongest.map(|s| s.as_of),
        description: p.description,
        api_dialect: p.api_dialect,
        // No claim here — `with_resolvable` is the only setter.
        resolves: false,
        tags: p.tags.iter().map(|t| t.as_str()).collect(),
        models: (p.models.iter())
            .filter(|m| !is_retired(p.id, m.model))
            .map(|m| model_export(p.id, m))
            .collect(),
    }
}

/// A model its provider retired is recognised and refused, never offered.
fn is_retired(provider: &str, wire: &str) -> bool {
    crate::model_facts(provider, wire)
        .and_then(|facts| facts.lifecycle)
        .is_some_and(|life| life.retired)
}

/// Project one model entry — capabilities resolved against the WIRE id
/// (the rule table's matchers are written for wire names).
fn model_export(provider_id: &str, m: &ProviderModel) -> ModelExport {
    let caps = crate::model_capabilities(provider_id, m.model);
    ModelExport {
        id: m.id,
        model: m.model,
        paste_id: format!("{provider_id}/{}", m.model),
        interface: (!m.interface.is_generative()).then(|| m.interface.as_str()),
        context_window_tokens: m.context_window_tokens,
        max_output_tokens: m.max_output_tokens,
        capabilities: CapabilitiesExport {
            reasoning: caps.reasoning,
            vision: caps
                .input_modalities
                .iter()
                .any(|m| matches!(m, Modality::Image)),
            json_mode: caps.json_mode.map(JsonMode::as_str),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_is_versioned_and_total() {
        let export = catalog_export();
        assert_eq!(export.catalog_version, CATALOG_EXPORT_VERSION);
        assert_eq!(export.catalog_version, 1, "the locked v1 wire marker");
        assert_eq!(
            export.providers.len(),
            crate::all_providers().len(),
            "every embedded provider is projected — none filtered, none invented",
        );
        assert!(!export.providers.is_empty());
    }

    #[test]
    fn local_flag_mirrors_the_local_tag() {
        let export = catalog_export();
        assert!(
            export.providers.iter().any(|p| p.local),
            "the catalog ships local providers (ollama · lm studio · …)",
        );
        for p in &export.providers {
            let tagged = p.tags.contains(&"local");
            assert_eq!(
                p.local, tagged,
                "provider `{}`: the local flag must mirror the `local` tag",
                p.id,
            );
        }
    }

    #[test]
    fn every_model_carries_resolved_capabilities() {
        let export = catalog_export();
        let mut models_seen = 0usize;
        for p in &export.providers {
            for m in &p.models {
                models_seen += 1;
                assert!(
                    !m.id.is_empty(),
                    "provider `{}`: empty model nickname",
                    p.id
                );
                assert!(!m.model.is_empty(), "provider `{}`: empty wire id", p.id);
                if let Some(mode) = m.capabilities.json_mode {
                    assert!(
                        matches!(mode, "unavailable" | "object" | "schema"),
                        "provider `{}` model `{}`: json_mode `{mode}` outside the closed set",
                        p.id,
                        m.id,
                    );
                }
            }
        }
        assert!(models_seen > 0, "the catalog ships model entries");
        let all_models = || export.providers.iter().flat_map(|p| &p.models);
        assert!(
            all_models().any(|m| m.capabilities.vision),
            "at least one vision-capable model exists in the embedded catalog",
        );
        assert!(
            all_models().any(|m| m.capabilities.reasoning),
            "at least one reasoning model exists in the embedded catalog",
        );
    }

    /// #1579 — a provider tag is a claim about the LISTED models: a
    /// `vision` tag over a list with no image-capable model sent an
    /// author to `xai/grok-4` off the prose.
    #[test]
    fn a_vision_tagged_provider_lists_an_image_capable_model() {
        for p in &catalog_export().providers {
            if p.tags.contains(&"vision") {
                assert!(
                    p.models.iter().any(|m| m.capabilities.vision),
                    "provider `{}` is tagged vision but lists no image-capable model",
                    p.id
                );
            }
        }
    }

    /// #1737 · #2511: no listing offers a model its provider retired. Its row stays in the
    /// catalogue, so its name is still recognised.
    #[cfg(feature = "providers")]
    #[test]
    fn a_retired_model_is_recognised_and_never_offered() {
        let export = catalog_export();
        for (provider, wire) in [
            ("xai", "grok-3"),
            ("openai", "gpt-5-mini"),
            ("gemini", "gemini-2.5-flash"),
            ("gemini", "gemini-2.5-pro"),
            ("gemini", "gemini-4-argon"),
            ("openrouter", "stepfun/step-5-preview"),
            ("openrouter", "tencent/hy4-preview"),
        ] {
            let life = crate::model_facts(provider, wire)
                .and_then(|facts| facts.lifecycle)
                .expect("a recorded lifecycle");
            assert!(life.retired, "{provider}/{wire}");
            let row = (export.providers.iter())
                .find(|p| p.id == provider)
                .expect("the provider is listed");
            let offered = |name: &str| row.models.iter().any(|m| m.model == name);
            assert!(!offered(wire), "{provider}/{wire} is offered");
            assert!(offered(life.successor), "{provider}/{}", life.successor);
        }
    }

    /// B18 / issue 1306: the human cell prints pasteable ids (`xai/grok-4.7`),
    /// not only a count, and gpt-4o-mini has entered the openai row.
    #[test]
    fn human_model_ids_print_the_wire_names() {
        let export = catalog_export();
        let xai = export
            .providers
            .iter()
            .find(|p| p.id == "xai")
            .expect("xai");
        let ids = xai.human_model_ids();
        assert!(
            ids.contains("xai/grok-4.7"),
            "xai prints the pasteable id, not only a count: {ids}"
        );
        assert!(
            xai.models.iter().any(|m| m.paste_id == "xai/grok-4.7"),
            "JSON/API paste_id is xai/grok-4.7: {:?}",
            xai.models.iter().map(|m| &m.paste_id).collect::<Vec<_>>()
        );
        let openai = export
            .providers
            .iter()
            .find(|p| p.id == "openai")
            .expect("openai");
        assert!(
            openai.models.iter().any(|m| m.model == "gpt-4o-mini"),
            "gpt-4o-mini entered the openai catalog: {:?}",
            openai.models.iter().map(|m| m.model).collect::<Vec<_>>()
        );
        assert!(
            openai.human_model_ids().contains("gpt-4o-mini"),
            "{}",
            openai.human_model_ids()
        );
        let deepseek = export
            .providers
            .iter()
            .find(|provider| provider.id == "deepseek")
            .expect("deepseek");
        assert_eq!(
            deepseek
                .models
                .iter()
                .filter(|model| model.paste_id == "deepseek/deepseek-flash")
                .count(),
            2,
            "both aliases remain in the machine listing"
        );
        assert_eq!(
            deepseek
                .human_model_ids()
                .matches("deepseek/deepseek-flash")
                .count(),
            1,
            "the human listing names the aliased wire once"
        );
    }

    /// A row says how its model answers only when that is not with text.
    #[test]
    fn only_a_decision_model_states_its_interface() {
        let export = catalog_export();
        let stated = |paste_id: &str| {
            export
                .providers
                .iter()
                .flat_map(|p| &p.models)
                .find(|m| m.paste_id == paste_id)
                .map(|m| m.interface)
        };
        assert_eq!(stated("mock/decision"), Some(Some("decision")));
        assert_eq!(stated("typesafe/jev-1.14.0"), Some(Some("decision")));
        assert_eq!(stated("mock/echo"), Some(None));
        assert_eq!(stated("xai/grok-4.7"), Some(None));
    }

    /// A strongest model is a listed wire of its provider and travels with the
    /// day its page was read; a provider with no sourced claim emits `null`
    /// for both, never its default model under another name.
    #[test]
    fn the_strongest_model_is_a_listed_wire_with_its_date_or_null() {
        let value = serde_json::to_value(catalog_export()).expect("projection serializes");
        let providers = value["providers"].as_array().expect("providers is a list");
        let mut sourced = 0_usize;
        for provider in providers {
            let id = provider["id"].as_str().expect("id is a string");
            let strongest = &provider["strongest_model"];
            let as_of = &provider["strongest_model_as_of"];
            if strongest.is_null() {
                assert!(as_of.is_null(), "{id}: a date without a model");
                continue;
            }
            sourced += 1;
            let wires: Vec<&str> = provider["models"]
                .as_array()
                .expect("models is a list")
                .iter()
                .filter_map(|m| m["model"].as_str())
                .collect();
            let strongest = strongest.as_str().expect("a wire identifier");
            assert!(wires.contains(&strongest), "{id}: {strongest} not listed");
            let as_of = as_of.as_str().expect("a model without its date");
            assert_eq!(as_of.len(), 10, "{id}: {as_of} is not YYYY-MM-DD");
        }
        assert!(
            sourced > 0,
            "the embedded catalog vendors at least one claim"
        );

        let by_id = |id: &str| {
            providers
                .iter()
                .find(|p| p["id"] == id)
                .expect("the provider is embedded")
        };
        assert_eq!(by_id("anthropic")["strongest_model"], "claude-fable-5-2");
        assert_eq!(by_id("gemini")["strongest_model"], "gemini-4-carbon");
        assert_eq!(by_id("openai")["strongest_model"], "gpt-6.3-astra");
        assert_eq!(by_id("xai")["strongest_model"], "grok-4.7");
        assert_eq!(by_id("anthropic")["strongest_model_as_of"], "2026-12-22");
        assert!(
            by_id("ollama")["strongest_model"].is_null(),
            "a local runtime names no strongest model",
        );
    }

    #[test]
    fn wire_shape_is_the_locked_contract() {
        let export = catalog_export();
        let value = serde_json::to_value(&export).expect("projection serializes");
        let top = value.as_object().expect("top level is an object");
        assert_eq!(top.len(), 2, "v1 envelope carries exactly two keys");
        assert!(top.contains_key("catalog_version"));
        assert!(top.contains_key("providers"));

        let first = value["providers"][0]
            .as_object()
            .expect("provider entries are objects");
        for key in [
            "id",
            "name",
            "aliases",
            "env_var",
            "requires_key",
            "local",
            "default_model",
            "cheap_model",
            "strongest_model",
            "strongest_model_as_of",
            "description",
            "api_dialect",
            "resolves",
            "tags",
            "models",
        ] {
            assert!(first.contains_key(key), "provider entry missing `{key}`");
        }
        let model = first["models"][0]
            .as_object()
            .expect("model entries are objects");
        assert!(
            model.contains_key("paste_id"),
            "model entry missing paste_id (B18 pasteable id)"
        );
    }

    #[test]
    fn the_bare_projection_claims_nothing() {
        let export = catalog_export();
        assert!(
            export.providers.iter().all(|p| !p.resolves),
            "catalog_export() alone knows nothing about the adapter set",
        );
    }

    #[test]
    fn with_resolvable_marks_exactly_the_named_ids() {
        let all: Vec<&str> = catalog_export().providers.iter().map(|p| p.id).collect();
        let named = ["anthropic", "mock"];
        let export = catalog_export().with_resolvable(&named);
        for p in &export.providers {
            assert_eq!(
                p.resolves,
                named.contains(&p.id),
                "provider `{}`: resolves must mirror the named set",
                p.id,
            );
        }
        assert_eq!(
            export.providers.iter().filter(|p| p.resolves).count(),
            named.len(),
            "the resolving rows are exactly the named ones, in a catalog of {}",
            all.len(),
        );
    }

    #[test]
    fn an_id_the_catalog_does_not_carry_marks_nothing() {
        let export = catalog_export().with_resolvable(&["a-provider-no-catalog-row-names"]);
        assert!(
            export.providers.iter().all(|p| !p.resolves),
            "the projection speaks only about rows it has",
        );
    }

    #[test]
    fn a_second_call_replaces_the_claim_rather_than_accumulating() {
        // Chaining must not leave a stale `true` behind: the last call
        // IS the build's answer, or a re-annotation would silently keep
        // a provider marked runnable after it left the wire layer.
        let export = catalog_export()
            .with_resolvable(&["anthropic", "mock"])
            .with_resolvable(&["mock"]);
        let resolving: Vec<&str> = export
            .providers
            .iter()
            .filter(|p| p.resolves)
            .map(|p| p.id)
            .collect();
        assert_eq!(resolving, vec!["mock"]);
    }

    #[test]
    fn aliases_resolve_back_to_their_provider() {
        for p in catalog_export().providers {
            for alias in p.aliases {
                let resolved = crate::find_provider(alias).map(|r| r.id);
                assert_eq!(
                    resolved,
                    Some(p.id),
                    "alias `{alias}` must round-trip to provider `{}`",
                    p.id,
                );
            }
        }
    }

    #[test]
    fn mock_catalog_names_the_taught_echo_seat() {
        let export = catalog_export();
        let mock = export
            .providers
            .iter()
            .find(|provider| provider.id == "mock")
            .expect("the embedded catalog carries the mock provider");
        assert!(
            mock.models
                .iter()
                .any(|model| model.id == "echo" && model.model == "echo"),
            "mock/echo is taught by examples and must be discoverable in the catalog",
        );
    }
}
