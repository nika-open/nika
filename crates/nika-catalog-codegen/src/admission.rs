// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! Exact tariff bindings. Private generator; no runtime parser or IO.
use crate::CodegenError;
use serde::Deserialize;
use std::fmt::Write as _;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    schema: String,
    tariffs: Vec<Tariff>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Tariff {
    provider: String,
    billing_provider: String,
    currency: String,
    output_token_param: String,
    model: String,
    endpoints: Vec<String>,
    source: String,
    limits_source: String,
    route_source: String,
    as_of: String,
    source_sha256: String,
    limits_sha256: String,
    context_tokens: u64,
    max_output_tokens: u32,
    input_nano_per_token: u64,
    output_nano_per_token: u64,
    cached_nano_per_token: u64,
    /// A curated whole-request text tariff, never inferred from omitted rates.
    #[serde(default)]
    declared_free: bool,
    /// `@1.2`: the rate of input tokens written to the provider's cache, when
    /// the provider bills them apart. Absent: a call that wrote stays unknown.
    #[serde(default)]
    cache_write_nano_per_token: Option<u64>,
    /// `@1.2`: models the provider's own documentation names as served for
    /// `model` (a dated snapshot its replies report), each the same route.
    #[serde(default)]
    served_models: Vec<String>,
    /// `@1.3`: the most tokens this route can generate whatever the request
    /// names, when no request parameter bounds its reasoning (xAI): the
    /// reservation covers it at the output rate in place of the requested
    /// output. At least the output cap.
    #[serde(default)]
    generation_tokens: Option<u64>,
}

const SCHEMA: &str = "nika/inference-admission@1.3";
const MAX_RATE: u64 = 9_007_199_254_740_991;
pub(crate) fn generate(raw: &[u8]) -> Result<String, CodegenError> {
    let text = std::str::from_utf8(raw)
        .map_err(|e| CodegenError::schema_validation("admission", e.to_string()))?;
    let file: File = toml::from_str(text).map_err(|source| CodegenError::TomlParse {
        path: "inference-admission.toml".into(),
        source,
    })?;
    let mut out = String::from("static TARIFFS: &[InferenceTariff] = &[\n");
    if file.schema != SCHEMA {
        return Err(CodegenError::schema_validation(
            "admission",
            "unknown schema",
        ));
    }
    if !file.tariffs.iter().all(qualified) || !unambiguous(&file.tariffs) {
        return Err(CodegenError::schema_validation(
            "admission",
            "invalid or duplicate qualified tariff",
        ));
    }
    for r in file.tariffs {
        let cache_write = r.cache_write_nano_per_token.map_or_else(
            || "None".to_owned(),
            |n| format!("Some({})", integer_literal(n)),
        );
        let generation = r.generation_tokens.map_or_else(
            || "None".to_owned(),
            |n| format!("Some({})", integer_literal(n)),
        );
        writeln!(
            out,
            concat!(
                "InferenceTariff {{ provider: {:?}, billing_provider: {:?}, currency: {:?}, output_token_param: {:?}, model: {:?}, endpoints: &{:?}, ",
                "source: {:?}, limits_source: {:?}, route_source: {:?}, as_of: {:?}, source_sha256: {:?}, ",
                "limits_sha256: {:?}, context_tokens: {}, max_output_tokens: {}, served_models: &{:?}, ",
                "input: {}, output: {}, cached: {}, cache_write: {}, generation: {} }},"
            ),
            r.provider,
            r.billing_provider,
            r.currency,
            r.output_token_param,
            r.model,
            r.endpoints,
            r.source,
            r.limits_source,
            r.route_source,
            r.as_of,
            r.source_sha256,
            r.limits_sha256,
            integer_literal(r.context_tokens),
            integer_literal(u64::from(r.max_output_tokens)),
            r.served_models,
            integer_literal(r.input_nano_per_token),
            integer_literal(r.output_nano_per_token),
            integer_literal(r.cached_nano_per_token),
            cache_write,
            generation
        )
        .map_err(|error| CodegenError::schema_validation("admission", error.to_string()))?;
    }
    out.push_str("];\n");
    Ok(out)
}

/// One row's own laws: sourced, dated and hashed when USD, bounded, and priced
/// on every axis or declared free on every axis.
fn qualified(r: &Tariff) -> bool {
    !(r.provider.is_empty()
        || r.model.is_empty()
        || r.billing_provider.is_empty()
        || !matches!(r.currency.as_str(), "USD" | "EUR")
        || !matches!(
            r.output_token_param.as_str(),
            "max_tokens" | "max_completion_tokens"
        )
        || r.endpoints.is_empty()
        || r.endpoints
            .iter()
            .any(|e| !e.starts_with("https://") || e.contains(['?', '#']))
        || !r.source.starts_with("https://")
        || !r.limits_source.starts_with("https://")
        || !r.route_source.starts_with("https://")
        || r.as_of.len() != 10
        || [&r.source_sha256, &r.limits_sha256]
            .iter()
            .any(|s| !s.is_empty() && (s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit())))
        || (r.currency == "USD" && (r.source_sha256.is_empty() || r.limits_sha256.is_empty()))
        || r.context_tokens == 0
        || r.max_output_tokens == 0
        || !valid_rates(r)
        || r.cached_nano_per_token > r.input_nano_per_token
        || [
            r.input_nano_per_token,
            r.output_nano_per_token,
            r.cached_nano_per_token,
            r.cache_write_nano_per_token.unwrap_or(0),
        ]
        .iter()
        .any(|n| *n > MAX_RATE)
        || r.served_models.iter().any(|m| {
            m.is_empty() || *m == r.model || m.chars().any(|c| c.is_whitespace() || c.is_control())
        })
        || r.generation_tokens
            .is_some_and(|n| n < u64::from(r.max_output_tokens) || n > MAX_RATE))
}

fn valid_rates(tariff: &Tariff) -> bool {
    let rates = [
        tariff.input_nano_per_token,
        tariff.output_nano_per_token,
        tariff.cached_nano_per_token,
    ];
    if tariff.declared_free {
        // A free declaration names no write rate: it is free on every axis it names.
        rates.iter().all(|rate| *rate == 0) && tariff.cache_write_nano_per_token.is_none()
    } else {
        rates.iter().all(|rate| *rate > 0) && tariff.cache_write_nano_per_token != Some(0)
    }
}

/// Every model a provider's rows name, exact or served, belongs to one row: a
/// reply then identifies exactly one route.
fn unambiguous(tariffs: &[Tariff]) -> bool {
    let mut seen = std::collections::BTreeSet::new();
    tariffs.iter().all(|r| {
        std::iter::once(&r.model)
            .chain(&r.served_models)
            .all(|m| seen.insert((r.provider.as_str(), m.as_str())))
    })
}

/// Project exact first-party USD facts from their owning admission source.
/// The models.dev file and its historical identity remain untouched. Route
/// qualification is still required at execution; a catalog row is not a grant.
///
/// A snapshot row names its provider by the catalog id or one of its aliases
/// (models.dev ships Gemini under `google`). A tariffed model the snapshot
/// lacks (one newer than it) gains a row from its tariff, first in the table
/// so the contains-fallback never shadows it: every priced-model gate then
/// reads the one price the run settles at.
pub(crate) fn project_pricing(
    raw: &[u8],
    pricing: &mut crate::pricing::PricingFile,
    providers: &[crate::providers::ProviderEntry],
) -> Result<(), CodegenError> {
    generate(raw)?;
    let text = std::str::from_utf8(raw)
        .map_err(|e| CodegenError::schema_validation("admission", e.to_string()))?;
    let file: File = toml::from_str(text).map_err(|source| CodegenError::TomlParse {
        path: "inference-admission.toml".into(),
        source,
    })?;
    for t in file.tariffs {
        if t.currency != "USD" || t.provider != t.billing_provider {
            continue;
        }
        let names = provider_names(&t.provider, providers);
        // Qualified rates are integers below 2^53; validation above owns bounds.
        #[allow(clippy::cast_precision_loss)]
        let per_million = |nano: u64| nano as f64 / 1000.0;
        if let Some(row) = pricing
            .rules
            .iter_mut()
            .find(|r| names.contains(&r.provider.as_str()) && r.model_pattern == t.model)
        {
            row.input_per_million = per_million(t.input_nano_per_token);
            row.output_per_million = per_million(t.output_nano_per_token);
            row.cache_read_per_million = Some(per_million(t.cached_nano_per_token));
            // No write rate: a write is input to the snapshot math.
            row.cache_write_per_million = t.cache_write_nano_per_token.map(per_million);
            row.reasoning_tokens_per_million = None;
        } else {
            pricing.rules.insert(
                0,
                crate::pricing::PricingEntry {
                    provider: t.provider.clone(),
                    model_pattern: t.model.clone(),
                    input_per_million: per_million(t.input_nano_per_token),
                    output_per_million: per_million(t.output_nano_per_token),
                    cache_write_per_million: t.cache_write_nano_per_token.map(per_million),
                    cache_read_per_million: Some(per_million(t.cached_nano_per_token)),
                    image_per_million: None,
                    reasoning_tokens_per_million: None,
                    max_output_tokens: Some(t.max_output_tokens),
                    context_window_tokens: None,
                    open_weights: None,
                    status: None,
                    energy: None,
                    tokenizer: None,
                    determinism: None,
                },
            );
        }
    }
    Ok(())
}

/// The names a snapshot row may give `provider`: its catalog id and aliases.
fn provider_names<'a>(
    provider: &'a str,
    providers: &'a [crate::providers::ProviderEntry],
) -> Vec<&'a str> {
    let mut names = vec![provider];
    if let Some(entry) = providers.iter().find(|p| p.id == provider) {
        names.extend(entry.aliases.iter().map(String::as_str));
    }
    names
}

fn integer_literal(value: u64) -> String {
    let digits = value.to_string();
    let mut literal = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            literal.push('_');
        }
        literal.push(digit);
    }
    literal
}
#[cfg(test)]
mod tests {
    use super::*;
    const DATA: &[u8] = include_bytes!("../../nika-catalog/data/inference-admission.toml");
    #[test]
    fn exact_projection_replaces_stale_usd_and_never_projects_eur() {
        let raw = include_bytes!("../../nika-catalog/data/model-pricing.toml");
        let mut p = crate::pricing::parse_pricing_bytes(raw, std::path::Path::new("snapshot"))
            .expect("snapshot");
        let before = p
            .rules
            .iter()
            .find(|r| r.provider == "deepseek" && r.model_pattern == "deepseek-v4-pro")
            .expect("old")
            .input_per_million;
        assert!((before - 0.66).abs() < f64::EPSILON);
        let providers = crate::providers::parse_llm_providers_bytes(
            include_bytes!("../../nika-catalog/data/llm-providers.toml"),
            std::path::Path::new("providers"),
        )
        .expect("providers");
        project_pricing(DATA, &mut p, &providers).expect("projection");
        let row = p
            .rules
            .iter()
            .find(|r| r.provider == "deepseek" && r.model_pattern == "deepseek-v4-pro")
            .expect("projected");
        assert_eq!(
            (
                row.input_per_million,
                row.output_per_million,
                row.cache_read_per_million
            ),
            (1.32, 3.96, Some(0.044))
        );
        assert!(
            !p.rules
                .iter()
                .any(|r| r.provider == "openai" && r.model_pattern == "gpt-oss-120b")
        );
        // models.dev ships Gemini under `google`: the tariff projects through the alias.
        let pro = p
            .rules
            .iter()
            .find(|r| r.provider == "google" && r.model_pattern == "gemini-3.1-pro-preview")
            .expect("snapshot row");
        assert_eq!((pro.input_per_million, pro.output_per_million), (2.0, 12.0));
        // The snapshot prices Gemini 4 Argon under `google`: the tariff's dated $4/$20
        // owns that row, and no second row appears.
        let argon: Vec<_> = (p.rules.iter())
            .filter(|r| r.model_pattern == "gemini-4-argon")
            .collect();
        assert_eq!(argon.len(), 1, "one row");
        assert_eq!(
            (
                argon[0].provider.as_str(),
                argon[0].input_per_million,
                argon[0].output_per_million
            ),
            ("google", 4.0, 20.0)
        );
        // The four names DeepSeek serves through Flash, which no tariff admits, cost what
        // Flash's tariff projects: the pricing refresh reads their rate from that tariff.
        let flash = (p.rules.iter())
            .find(|r| r.provider == "deepseek" && r.model_pattern == "deepseek-flash")
            .expect("flash");
        let flash = (flash.input_per_million, flash.output_per_million);
        assert_eq!(flash, (0.3, 1.2), "flash's peak rate");
        for model in [
            "deepseek-v4-flash",
            "deepseek-v4-flash-vision-exp",
            "deepseek-chat",
            "deepseek-reasoner",
        ] {
            let row = (p.rules.iter())
                .find(|r| r.provider == "deepseek" && r.model_pattern == model)
                .expect(model);
            assert_eq!(
                (row.input_per_million, row.output_per_million),
                flash,
                "{model}"
            );
        }
        // A tariffed model the snapshot does not price gains its row, first in the table.
        let free = (p.rules.iter())
            .position(|r| {
                r.provider == "openrouter"
                    && r.model_pattern == "nvidia/nemotron-3-super-120b-a12b:free"
            })
            .expect("a row from the tariff");
        let row = &p.rules[free];
        assert_eq!((row.input_per_million, row.output_per_million), (0.0, 0.0));
        assert!(free < p.rules.len() / 2, "ahead of the snapshot rows");
    }
    #[test]
    fn dated_tariffs_emit_and_invalid_axes_refuse() {
        let out = generate(DATA).expect("tariffs");
        syn::parse_file(&out).expect("Rust");
        assert!(out.contains("input: 1_320"));
        assert!(out.contains("deepseek-v4-pro"));
        let text = std::str::from_utf8(DATA).expect("utf8");
        for bad in [
            text.replace("1320", "0"),
            text.replace("1320", "-1"),
            text.replace("1320", "nan"),
            text.replace("1320", "inf"),
            text.replace("input_nano_per_token", "unpriced_axis"),
            text.replace("1048576", "0"),
            text.replace("https://", "http://"),
        ] {
            assert!(generate(bad.as_bytes()).is_err());
        }
    }

    #[test]
    fn free_tariffs_require_an_explicit_complete_zero_declaration() {
        let text = std::str::from_utf8(DATA).expect("utf8");
        let out = generate(DATA).expect("curated tariffs");
        assert!(out.contains("nvidia/nemotron-3-super-120b-a12b:free"));
        assert!(out.contains("input: 0, output: 0, cached: 0"));
        for bad in [
            text.replace("declared_free = true", "declared_free = false"),
            text.replace("declared_free = true\n", ""),
            text.replace("input_nano_per_token = 0\n", "input_nano_per_token = 1\n"),
            text.replace("output_nano_per_token = 0\n", "output_nano_per_token = 1\n"),
            text.replace("cached_nano_per_token = 0\n", "cached_nano_per_token = 1\n"),
            text.replace("cached_nano_per_token = 0\n", ""),
        ] {
            assert!(generate(bad.as_bytes()).is_err(), "{bad}");
        }
        let free = text.rsplit("[[tariffs]]").next().expect("last tariff");
        assert!(generate(format!("{text}\n[[tariffs]]{free}").as_bytes()).is_err());
        let written = text.replace(
            "declared_free = true\n",
            "declared_free = true\ncache_write_nano_per_token = 0\n",
        );
        assert!(
            generate(written.as_bytes()).is_err(),
            "a free row names no write rate"
        );
    }

    /// `@1.2`: a row may name the dated models its replies report and a
    /// cache-write rate; a served model names one route only, never its own
    /// model or another row's, and a paid write rate is positive.
    #[test]
    fn served_models_and_a_cache_write_rate_emit_and_stay_unambiguous() {
        let text = std::str::from_utf8(DATA).expect("utf8");
        let pro = "cached_nano_per_token = 44\n";
        assert_eq!(text.matches(pro).count(), 1, "one anchor row");
        let row = |extra: &str| text.replace(pro, &format!("{pro}{extra}"));
        let out = generate(
            row("served_models = [\"deepseek-v4-pro-0813\"]\ncache_write_nano_per_token = 1650\n")
                .as_bytes(),
        )
        .expect("@1.2 row");
        syn::parse_file(&out).expect("Rust");
        assert!(
            out.contains("served_models: &[\"deepseek-v4-pro-0813\"]"),
            "the row's served model is emitted"
        );
        assert!(
            out.contains("cache_write: Some(1_650)"),
            "its cache-write rate is emitted"
        );
        assert!(
            out.contains("served_models: &[], input: 300"),
            "the other rows serve no model"
        );
        for bad in [
            row("served_models = [\"deepseek-v4-pro\"]\n"),
            row("served_models = [\"deepseek-flash\"]\n"),
            row("served_models = [\"\"]\n"),
            row("served_models = [\"deepseek v4\"]\n"),
            row("served_models = [\"a\", \"a\"]\n"),
            row("cache_write_nano_per_token = 0\n"),
            row("cache_write_nano_per_token = 9007199254740992\n"),
            row("generation_tokens = 9\n"),
            text.replace("inference-admission@1.3", "inference-admission@1.2"),
        ] {
            assert!(generate(bad.as_bytes()).is_err(), "{bad}");
        }
    }

    /// One qualified USD row naming every field a law reads. Each probe below breaks ONE law
    /// of `qualified` and keeps every other: a law dropped from the chain lets its probe through.
    const ROW: &str = concat!(
        "schema = \"nika/inference-admission@1.3\"\n",
        "[[tariffs]]\n",
        "provider = \"vendor\"\n",
        "billing_provider = \"vendor\"\n",
        "currency = \"USD\"\n",
        "output_token_param = \"max_tokens\"\n",
        "model = \"model-a\"\n",
        "endpoints = [\"https://api.vendor.example/v1/chat\"]\n",
        "source = \"https://vendor.example/pricing\"\n",
        "limits_source = \"https://vendor.example/limits\"\n",
        "route_source = \"https://vendor.example/route\"\n",
        "as_of = \"2026-12-03\"\n",
        "source_sha256 = \"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\"\n",
        "limits_sha256 = \"fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210\"\n",
        "context_tokens = 1000\n",
        "max_output_tokens = 100\n",
        "input_nano_per_token = 20\n",
        "output_nano_per_token = 30\n",
        "cached_nano_per_token = 10\n",
    );
    const LAST: &str = "cached_nano_per_token = 10\n";

    /// `ROW` with `from` (present exactly once) replaced by `to`.
    fn probe(from: &str, to: &str) -> String {
        assert_eq!(ROW.matches(from).count(), 1, "`{from}` names one place");
        ROW.replace(from, to)
    }

    /// `ROW` with `extra` lines appended to its tariff.
    fn with(extra: &str) -> String {
        probe(LAST, &format!("{LAST}{extra}"))
    }

    fn refused(source: &str) -> bool {
        matches!(
            generate(source.as_bytes()),
            Err(CodegenError::SchemaValidation { context, reason })
                if context == "admission" && reason == "invalid or duplicate qualified tariff"
        )
    }

    /// Only a USD row its own provider bills projects into the snapshot: a row another operator
    /// bills, or one priced in another currency, leaves the snapshot as it was.
    #[test]
    fn only_a_self_billed_usd_row_projects_into_the_snapshot() {
        type Row = (String, f64, f64, Option<f64>);
        let providers = crate::providers::parse_llm_providers_bytes(
            include_bytes!("../../nika-catalog/data/llm-providers.toml"),
            std::path::Path::new("providers"),
        )
        .expect("providers");
        let projected = |source: &str| -> Vec<Row> {
            let mut pricing = crate::pricing::parse_pricing_bytes(
                include_bytes!("../../nika-catalog/data/model-pricing.toml"),
                std::path::Path::new("snapshot"),
            )
            .expect("snapshot");
            project_pricing(source.as_bytes(), &mut pricing, &providers).expect("projection");
            let rows = pricing
                .rules
                .iter()
                .filter(|r| r.model_pattern == "model-a");
            rows.map(|r| {
                let rates = (r.input_per_million, r.output_per_million);
                (
                    r.provider.clone(),
                    rates.0,
                    rates.1,
                    r.cache_read_per_million,
                )
            })
            .collect()
        };
        let own: Vec<Row> = vec![("vendor".to_owned(), 0.02, 0.03, Some(0.01))];
        assert_eq!(projected(ROW), own);
        let none: Vec<Row> = Vec::new();
        let billed_elsewhere = probe("billing_provider = \"vendor\"", "billing_provider = \"x\"");
        assert_eq!(
            projected(&billed_elsewhere),
            none,
            "another operator bills it"
        );
        assert_eq!(projected(&probe("\"USD\"", "\"EUR\"")), none, "EUR");
    }

    #[test]
    fn the_probe_row_qualifies_and_emits_every_field() {
        let out = generate(ROW.as_bytes()).expect("the probe row qualifies");
        let row = concat!(
            "InferenceTariff { provider: \"vendor\", billing_provider: \"vendor\", ",
            "currency: \"USD\", output_token_param: \"max_tokens\", model: \"model-a\", ",
            "endpoints: &[\"https://api.vendor.example/v1/chat\"], ",
            "source: \"https://vendor.example/pricing\", ",
            "limits_source: \"https://vendor.example/limits\", ",
            "route_source: \"https://vendor.example/route\", as_of: \"2026-12-03\", ",
            "source_sha256: \"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\", ",
            "limits_sha256: \"fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210\", ",
            "context_tokens: 1_000, max_output_tokens: 100, served_models: &[], ",
            "input: 20, output: 30, cached: 10, cache_write: None, generation: None },",
        );
        assert_eq!(
            out,
            format!("static TARIFFS: &[InferenceTariff] = &[\n{row}\n];\n")
        );
    }

    /// Every identity, route, source, date and hash law refuses alone.
    #[test]
    fn each_route_law_refuses_a_row_that_breaks_only_it() {
        for (from, to) in [
            ("\nprovider = \"vendor\"", "\nprovider = \"\""),
            ("model = \"model-a\"", "model = \"\""),
            ("billing_provider = \"vendor\"", "billing_provider = \"\""),
            ("currency = \"USD\"", "currency = \"GBP\""),
            ("\"max_tokens\"", "\"max_output_tokens\""),
            ("[\"https://api.vendor.example/v1/chat\"]", "[]"),
            ("https://api.vendor", "http://api.vendor"),
            ("v1/chat\"", "v1/chat?x=1\""),
            ("v1/chat\"", "v1/chat#x\""),
            (
                "https://vendor.example/pricing",
                "http://vendor.example/pricing",
            ),
            (
                "https://vendor.example/limits",
                "http://vendor.example/limits",
            ),
            (
                "https://vendor.example/route",
                "http://vendor.example/route",
            ),
            ("\"2026-12-03\"", "\"2026-12-3\""),
            ("\"2026-12-03\"", "\"2026-12-031\""),
            // 48 hex digits, then 64 digits one of which is not hex, for each hash.
            ("\"0123456789abcdef", "\""),
            ("0123456789abcdef\"", "0123456789abcdeg\""),
            ("\"fedcba9876543210", "\""),
            ("fedcba9876543210\"", "fedcba987654321g\""),
        ] {
            assert!(refused(&probe(from, to)), "{from} -> {to}");
        }
        // A USD row needs both hashes; an EUR row may name neither.
        let blank = |s: &str| format!("{s} = \"\"");
        let hash = |s: &str| {
            ROW.lines()
                .find(|l| l.starts_with(s))
                .unwrap_or("")
                .to_owned()
        };
        for field in ["source_sha256", "limits_sha256"] {
            assert!(refused(&probe(&hash(field), &blank(field))), "{field}");
        }
        let eur = probe("\"USD\"", "\"EUR\"");
        let bare = eur
            .replace(&hash("source_sha256"), &blank("source_sha256"))
            .replace(&hash("limits_sha256"), &blank("limits_sha256"));
        assert!(generate(bare.as_bytes()).is_ok(), "EUR without hashes");
        assert!(refused(&bare.replace("\"EUR\"", "\"USD\"")), "USD without");
    }

    /// Every bound and rate law refuses alone, and each boundary it draws admits its edge.
    #[test]
    fn each_rate_law_refuses_alone_and_admits_its_boundary() {
        const MAX: u64 = 9_007_199_254_740_991;
        let over = MAX + 1;
        for (probe_no, bad) in [
            probe("context_tokens = 1000", "context_tokens = 0"),
            probe("max_output_tokens = 100", "max_output_tokens = 0"),
            probe("input_nano_per_token = 20", "input_nano_per_token = 0"),
            probe("output_nano_per_token = 30", "output_nano_per_token = 0"),
            probe(LAST, "cached_nano_per_token = 0\n"),
            probe(LAST, "cached_nano_per_token = 21\n"),
            probe(
                "input_nano_per_token = 20",
                &format!("input_nano_per_token = {over}"),
            ),
            probe(
                "output_nano_per_token = 30",
                &format!("output_nano_per_token = {over}"),
            ),
            with("cache_write_nano_per_token = 0\n"),
            with(&format!("cache_write_nano_per_token = {over}\n")),
            with("generation_tokens = 99\n"),
            with(&format!("generation_tokens = {over}\n")),
            with("served_models = [\"\"]\n"),
            with("served_models = [\"model-a\"]\n"),
            with("served_models = [\"model a\"]\n"),
            with("served_models = [\"model\\u0007a\"]\n"),
        ]
        .into_iter()
        .enumerate()
        {
            assert!(refused(&bad), "rate probe {probe_no} was admitted");
        }
        for (good, emitted) in [
            (probe(LAST, "cached_nano_per_token = 20\n"), "cached: 20,"),
            (
                probe(
                    "input_nano_per_token = 20",
                    &format!("input_nano_per_token = {MAX}"),
                ),
                "input: 9_007_199_254_740_991,",
            ),
            (
                probe(
                    "output_nano_per_token = 30",
                    &format!("output_nano_per_token = {MAX}"),
                ),
                "output: 9_007_199_254_740_991,",
            ),
            (
                with(&format!("cache_write_nano_per_token = {MAX}\n")),
                "cache_write: Some(9_007_199_254_740_991),",
            ),
            (with("generation_tokens = 100\n"), "generation: Some(100) }"),
            (
                with(&format!("generation_tokens = {MAX}\n")),
                "generation: Some(9_007_199_254_740_991) }",
            ),
            (
                with("served_models = [\"model-a-2026\"]\n"),
                "served_models: &[\"model-a-2026\"],",
            ),
            (
                probe("context_tokens = 1000", "context_tokens = 1"),
                "context_tokens: 1,",
            ),
        ] {
            let out = generate(good.as_bytes())
                .unwrap_or_else(|_| panic!("the probe that emits `{emitted}` was refused"));
            assert!(
                out.contains(emitted),
                "the generated tariff lacks `{emitted}`"
            );
        }
    }

    /// A declared-free row is zero on every axis and names no write rate; a paid row is
    /// positive on every axis and names no zero write rate.
    #[test]
    fn a_free_declaration_needs_every_axis_zero_and_no_write_rate() {
        let free = probe(
            "input_nano_per_token = 20\noutput_nano_per_token = 30\ncached_nano_per_token = 10\n",
            "input_nano_per_token = 0\noutput_nano_per_token = 0\ncached_nano_per_token = 0\n",
        );
        let declared = format!("{free}declared_free = true\n");
        let out = generate(declared.as_bytes()).expect("a complete-zero declaration");
        assert!(out.contains("input: 0, output: 0, cached: 0, cache_write: None,"));
        assert!(refused(&free), "zero rates without the declaration");
        assert!(refused(&format!(
            "{declared}cache_write_nano_per_token = 5\n"
        )));
        for axis in ["input", "output", "cached"] {
            let paid = declared.replace(
                &format!("{axis}_nano_per_token = 0"),
                &format!("{axis}_nano_per_token = 1"),
            );
            assert!(refused(&paid), "{axis} priced under a free declaration");
        }
        let written = generate(with("cache_write_nano_per_token = 1\n").as_bytes()).expect("paid");
        assert!(written.contains("cache_write: Some(1),"));
    }

    /// A row refused alone and a duplicate refused alone: each check stands on its own.
    #[test]
    fn a_route_names_one_row_of_its_provider() {
        let tariff = ROW.split_once("[[tariffs]]").map_or("", |(_, row)| row);
        let twin = format!("{ROW}[[tariffs]]{tariff}");
        assert!(refused(&twin), "the same model twice");
        let served = format!(
            "{ROW}[[tariffs]]{}",
            tariff.replace(
                "model = \"model-a\"",
                "model = \"model-b\"\nserved_models = [\"model-a\"]"
            )
        );
        assert!(refused(&served), "a served model naming another row");
        let elsewhere = format!("{ROW}[[tariffs]]{}", tariff.replace("vendor\"", "other\""));
        let out = generate(elsewhere.as_bytes()).expect("one model under two providers");
        assert_eq!(out.matches("model: \"model-a\"").count(), 2);
        let schema = probe("@1.3", "@1.2");
        assert!(matches!(
            generate(schema.as_bytes()),
            Err(CodegenError::SchemaValidation { context, reason })
                if context == "admission" && reason == "unknown schema"
        ));
    }
}
