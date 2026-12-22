// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Public lookup API — thin wrappers over data module functions.
//!
//! All lookups return `Option`, not `NikaError`. The catalog answers
//! "is this known?", the caller decides if "unknown" is an error.

#[cfg(feature = "builtins-transforms")]
pub use crate::data::builtin_prices::{
    MediaPrice, builtin_media_default_model, builtin_media_price, builtin_media_provider,
    builtin_provider_floor_usd,
};
#[cfg(feature = "builtins-transforms")]
pub use crate::data::builtins::{find_builtin, is_known_builtin};
#[cfg(feature = "embeddings")]
pub use crate::data::generated::find_embedding;
#[cfg(feature = "mcp")]
pub use crate::data::generated::find_mcp_server;
#[cfg(feature = "providers")]
pub use crate::data::generated::{find_provider, model_facts};
#[cfg(all(feature = "mcp", feature = "serde"))]
pub use crate::data::mcp_prices::mcp_pricing_record;
#[cfg(feature = "mcp")]
pub use crate::data::mcp_prices::{
    MCP_PRICING_SCHEMA, MCP_TOOL_PRICES, McpToolPrice, find_mcp_tool_price, find_mcp_tool_price_at,
    mcp_price_row_refusal,
};
#[cfg(all(feature = "builtins-transforms", feature = "serde"))]
pub use crate::data::media_prices::media_pricing_record;
#[cfg(feature = "builtins-transforms")]
pub use crate::data::media_prices::{
    ImageRequest, ImageUsage, MEDIA_PRICING_AS_OF, MEDIA_PRICING_SCHEMA, MediaModel, MediaRate,
    MediaUnit, TokenAxis, find_media_model, media_rates,
};
#[cfg(feature = "capabilities")]
pub use crate::data::models::model_capabilities;
#[cfg(feature = "pricing")]
pub use crate::data::models::{
    estimate_cost, estimate_cost_for, estimate_cost_usage_for, find_pricing, find_pricing_for,
    find_pricing_scoped,
};
#[cfg(feature = "builtins-transforms")]
pub use crate::data::transforms::{find_transform, is_known_transform};
pub use crate::types::provider::validate_key_format;

/// How `model` (`<provider>/<name>`) answers (spec 02 §Decision models): the interface of the
/// catalog row whose nickname or wire is the name; for a model the catalog does not list, its
/// provider's interface when every model the catalog lists for that provider shares one; else
/// generative. A provider alias reads as its canonical id (`claude/…` is `anthropic/…`).
#[cfg(feature = "providers")]
#[must_use]
pub fn model_interface(model: &str) -> crate::types::ModelInterface {
    use crate::types::ModelInterface;
    let Some((provider, name)) = model.split_once('/') else {
        return ModelInterface::Generative;
    };
    let Some(row) = find_provider(provider) else {
        return ModelInterface::Generative;
    };
    interface_among(row.models, name)
}

/// How `name` answers beside the rows `models` a provider lists: its own row's interface, by
/// nickname or wire; with no row, the interface every row shares; else generative.
#[cfg(feature = "providers")]
fn interface_among(
    models: &[crate::types::ProviderModel],
    name: &str,
) -> crate::types::ModelInterface {
    use crate::types::ModelInterface;
    if let Some(listed) = models.iter().find(|m| m.id == name || m.model == name) {
        return listed.interface;
    }
    let mut interfaces = models.iter().map(|m| m.interface);
    match interfaces.next() {
        Some(first) if interfaces.all(|other| other == first) => first,
        _ => ModelInterface::Generative,
    }
}

/// Whether `model`'s provider is the rehearsal backend: the text before the first `/` (the whole
/// id when it has none) resolves to the catalog's `mock` row, in any letter case, through the
/// same lookup as the run's provider parse. `mock/echo` and `Mock/Echo` name the mock; a bare
/// `mock` is its provider alone, which the run refuses as a model id; `mockery/x` is not.
#[cfg(feature = "providers")]
#[must_use]
pub fn is_mock_model(model: &str) -> bool {
    let provider = model
        .split_once('/')
        .map_or(model, |(provider, _)| provider);
    find_provider(provider).is_some_and(|row| row.id == "mock")
}

/// Resolve a name that might be an MCP server alias or a package path.
///
/// If the name is a known MCP server id/alias, returns the npm package
/// identifier. If the server is remote-only or non-npm, returns `None`
/// (callers should use `find_mcp_server` for richer introspection).
/// If it looks like a package name (contains `/` or starts with `@`),
/// returns as-is (passthrough).
#[cfg(feature = "mcp")]
#[must_use]
pub fn resolve_mcp_name(name: &str) -> Option<String> {
    if name.starts_with('@') || name.contains('/') {
        return Some(name.to_string());
    }
    let server = find_mcp_server(name)?;
    server
        .packages
        .iter()
        .find(|p| matches!(p.registry_type, crate::types::RegistryType::Npm))
        .map(|p| p.identifier.to_string())
}

/// Check whether `name` resolves to a known MCP server id or alias
/// (case-insensitive).
#[cfg(feature = "mcp")]
#[must_use]
pub fn is_known_mcp_server(name: &str) -> bool {
    find_mcp_server(name).is_some()
}

// Tests reference `find_mcp_server`, `find_provider`, `resolve_mcp_name` —
// scope to the full catalog feature set.
#[cfg(all(test, feature = "mcp", feature = "providers"))]
mod tests {
    use super::*;

    /// Spec 02 §Decision models: a listed row says its interface; an unlisted model takes its
    /// provider's when every listed row shares one (`typesafe`), and is generative under a
    /// provider whose rows differ (`mock` lists `echo` and `decision`).
    #[test]
    fn model_interface_reads_the_row_then_the_provider() {
        use crate::types::ModelInterface::{Decision, Generative};
        assert_eq!(model_interface("typesafe/jev-1.14.0"), Decision);
        assert_eq!(model_interface("typesafe/jev-1.13.0"), Decision);
        assert_eq!(model_interface("typesafe/jev-1.15.0"), Decision);
        assert_eq!(model_interface("mock/decision"), Decision);
        assert_eq!(model_interface("mock/echo"), Generative);
        assert_eq!(model_interface("mock/anything"), Generative);
        assert_eq!(model_interface("anthropic/sonnet"), Generative);
        assert_eq!(model_interface("anthropic/claude-unlisted"), Generative);
        assert_eq!(model_interface("nowhere/model"), Generative);
        assert_eq!(model_interface("no-slash"), Generative);
    }

    /// The shipped catalog has no decision row whose nickname is not its wire, and none listed
    /// first under a provider whose rows differ, so these rows are written here.
    #[test]
    fn an_interface_is_read_by_nickname_or_wire_and_shared_only_when_every_row_agrees() {
        use crate::types::ModelInterface::{Decision, Generative};
        use crate::types::ProviderModel;
        let judge = ProviderModel::new("judge", "judge-2026", 1, 1).with_interface(Decision);
        let ranker = ProviderModel::new("ranker", "ranker-2026", 1, 1).with_interface(Decision);
        let writer = ProviderModel::new("writer", "writer-2026", 1, 1);

        let mixed = [judge, writer];
        assert_eq!(interface_among(&mixed, "judge"), Decision);
        assert_eq!(interface_among(&mixed, "judge-2026"), Decision);
        assert_eq!(interface_among(&mixed, "writer"), Generative);
        assert_eq!(interface_among(&mixed, "unlisted"), Generative);

        assert_eq!(interface_among(&[judge, ranker], "unlisted"), Decision);
        assert_eq!(interface_among(&[], "unlisted"), Generative);
    }

    #[test]
    fn resolve_mcp_name_alias() {
        let result = resolve_mcp_name("neo4j");
        assert_eq!(result, Some("@johnymontana/neo4j-mcp".to_string()));
    }

    #[test]
    fn resolve_mcp_name_package_passthrough_at_prefix() {
        let result = resolve_mcp_name("@scoped-pkg");
        assert_eq!(result, Some("@scoped-pkg".to_string()));
    }

    #[test]
    fn resolve_mcp_name_package_passthrough_slash() {
        let result = resolve_mcp_name("some-org/server");
        assert_eq!(result, Some("some-org/server".to_string()));
    }

    #[test]
    fn resolve_mcp_name_package_passthrough_both() {
        let result = resolve_mcp_name("@custom/server");
        assert_eq!(result, Some("@custom/server".to_string()));
    }

    #[test]
    fn resolve_mcp_name_unknown() {
        let result = resolve_mcp_name("nonexistent-server-xyz");
        assert_eq!(result, None);
    }

    #[test]
    fn provider_lookup() {
        assert!(find_provider("Anthropic").is_some());
        assert!(find_provider("claude").is_some());
    }

    /// B18 / issue 1306: `grok` is xAI's alias, never a sibling of groq.
    #[test]
    fn grok_alias_resolves_to_xai() {
        assert_eq!(find_provider("grok").map(|p| p.id), Some("xai"));
        assert_eq!(find_provider("xai").map(|p| p.id), Some("xai"));
    }

    /// The mock is the mock under any letter case, and only the mock.
    #[test]
    fn the_mock_is_the_mock_under_any_case() {
        for model in ["mock", "mock/echo", "Mock/echo", "MOCK/Echo"] {
            assert!(is_mock_model(model), "{model}");
        }
        for model in ["mockery/x", "openai/mock", "", "/mock", "ollama/llama3.2"] {
            assert!(!is_mock_model(model), "{model}");
        }
    }

    #[test]
    fn provider_unknown() {
        assert!(find_provider("not-a-provider").is_none());
    }

    #[test]
    fn local_servers_are_catalog_rows() {
        // The 2026-07-06 fill: the 5 local servers have a catalog face
        // (description · tags · seed models) — keyless by construction.
        for id in ["ollama", "lmstudio", "llamacpp", "localai", "vllm"] {
            let row = find_provider(id);
            assert!(row.is_some(), "{id} missing from the catalog");
            let row = row.expect("checked above");
            assert!(!row.requires_key, "{id} must be keyless");
            assert!(!row.models.is_empty(), "{id} needs a seed model");
        }
    }

    #[test]
    fn remote_only_server_has_no_npm_resolution() {
        // intercom is remote-only (streamable-http + OAuth, no npm package).
        let result = resolve_mcp_name("intercom");
        assert_eq!(result, None);
    }

    #[test]
    fn is_known_mcp_server_positive() {
        assert!(is_known_mcp_server("neo4j"));
        assert!(is_known_mcp_server("filesystem"));
    }

    #[test]
    fn is_known_mcp_server_negative() {
        assert!(!is_known_mcp_server("nonexistent"));
        assert!(!is_known_mcp_server(""));
    }
}
