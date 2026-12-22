// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! LLM providers catalog codegen — TOML schema, validation, Rust emission.
//!
//! Lifted from `nika-catalog/build.rs`. `ProviderEntry` is `pub` so the
//! capabilities + embeddings codegen modules can pass it as the FK
//! validation input.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::Path;

use serde::Deserialize;

use crate::emit::{opt_rstr, rstr, str_slice_expr, write_str_slice};
use crate::error::CodegenError;
use crate::schema::{LLM_PROVIDERS_SCHEMA, assert_schema};
use crate::tags::{tags_slice_expr, validate_tags};

// ─── TOML schema types ───────────────────────────────────────────────────

#[derive(Deserialize, Debug)]
#[non_exhaustive]
pub struct LlmProvidersFile {
    pub schema: String,
    pub providers: Vec<ProviderEntry>,
}

/// A single LLM provider entry. Public so capabilities + embeddings
/// codegen can pass it as the FK validation input.
#[derive(Deserialize, Debug)]
#[non_exhaustive]
pub struct ProviderEntry {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub env_var: String,
    #[serde(default)]
    pub key_prefixes: Vec<String>,
    pub default_model: String,
    pub cheap_model: String,
    pub requires_key: bool,
    pub description: String,
    #[serde(default)]
    pub models: Vec<ProviderModelEntry>,
    /// Wire-protocol family — closed set: `anthropic` / `openai-chat` /
    /// `openai-responses` / `gemini` / `cohere` / `ai21` / `bedrock` /
    /// `voyage` / `mock`. Validated at parse time.
    #[serde(default)]
    pub api_dialect: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub extra_tags: Vec<String>,
    /// Sourced data-handling policy (schema `@1.1`). Absent = no sourced
    /// policy vendored — never an implicit "does not train".
    #[serde(default)]
    pub data_policy: Option<DataPolicyEntry>,
    /// The model the provider's own documentation names as its most capable
    /// (schema `@1.4`). Absent = no sourced claim vendored — never "the
    /// default model is the strongest".
    #[serde(default)]
    pub strongest: Option<StrongestEntry>,
}

/// The model a provider names as its most capable, with where and when that
/// was read (schema `@1.4`). Every field REQUIRED once the table is present:
/// a ranking without the provider's own page behind it is a guess, and the
/// date is what lets a reader see the claim age.
#[derive(Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct StrongestEntry {
    /// Wire identifier; must appear in the provider's models list.
    pub model: String,
    /// The provider's own page that names the model (`https://`).
    pub source: String,
    /// The day that page was read (`YYYY-MM-DD`).
    pub as_of: String,
}

/// One `[[providers.models]]` row. `deny_unknown_fields`: a typo'd fact
/// key fails the build instead of silently vanishing.
#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct ProviderModelEntry {
    pub id: String,
    pub model: String,
    pub context_window_tokens: u32,
    pub max_output_tokens: u32,
    /// Where the two token limits were read (schema `@1.2`); arrives with
    /// `as_of`. Absent = curated limits with no recorded source.
    #[serde(default)]
    pub limits_source: Option<String>,
    /// The date `limits_source` was read (`YYYY-MM-DD`).
    #[serde(default)]
    pub as_of: Option<String>,
    /// The retirement floor the provider publishes for this model.
    #[serde(default)]
    pub lifecycle: Option<LifecycleEntry>,
    /// How the model answers (schema `@1.3`): `generative` (text, the default when absent) or
    /// `decision` (a bounded choice answered natively · spec 02 §Classification).
    #[serde(default)]
    pub interface: Option<String>,
}

/// A published retirement floor (schema `@1.2`): the provider retires the
/// model not before `retires_not_before` and names `successor`, another
/// wire of the same provider. A floor, never a retirement date, unless
/// `retired` says the provider retired the model (schema `@1.5`).
#[derive(Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct LifecycleEntry {
    pub retires_not_before: String,
    pub successor: String,
    pub source: String,
    pub as_of: String,
    /// The page read on `as_of` says the provider retired the model (schema
    /// `@1.5`). Absent = a floor only.
    #[serde(default)]
    pub retired: bool,
    /// The wire that answers a retired model's name, when the page says so
    /// (schema `@1.5`). Absent on a retired model = its calls fail.
    #[serde(default)]
    pub redirects_to: Option<String>,
}

/// One sourced data-handling policy (schema `@1.1`) — the sovereignty
/// facts. Every field REQUIRED once the table is present: a policy claim
/// without its source is exactly the class of confident guess this
/// catalog refuses, and `deny_unknown_fields` makes a typo'd key fail
/// the build instead of silently vanishing.
#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct DataPolicyEntry {
    /// Training class — closed set: `no` / `yes` / `opt-out` / `split` /
    /// `passthrough`. A bool cannot say "trains unless you act" (Mistral),
    /// "paid no · free yes" (Google) or "depends on routing" (aggregators).
    pub trains: String,
    /// Default retention as the policy states it (`none` · `30` ·
    /// `unspecified`). Free text, never empty — the wording varies too
    /// much across providers to close the set yet.
    pub retention: String,
    /// Zero-data-retention availability — closed set: `yes` /
    /// `enterprise-only` / `no` / `local`.
    pub zdr: String,
    /// Citation for the claims (policy URL and/or date). Never empty.
    pub source: String,
}

// ─── Public codegen entry ────────────────────────────────────────────────

/// Parse + validate `llm-providers.toml` bytes.
pub fn parse_llm_providers_bytes(
    raw: &[u8],
    path: &Path,
) -> Result<Vec<ProviderEntry>, CodegenError> {
    let raw_str = std::str::from_utf8(raw).map_err(|e| CodegenError::SchemaValidation {
        context: path.display().to_string(),
        reason: format!("file is not valid UTF-8: {e}"),
    })?;
    let file: LlmProvidersFile =
        toml::from_str(raw_str).map_err(|source| CodegenError::TomlParse {
            path: path.to_path_buf(),
            source,
        })?;

    assert_schema(LLM_PROVIDERS_SCHEMA, &file.schema, path)?;

    validate_providers(&file.providers, path)?;
    Ok(file.providers)
}

/// Codegen entry — parse TOML bytes + emit Rust source.
pub fn codegen_providers(toml_bytes: &[u8]) -> Result<String, CodegenError> {
    let synthetic = Path::new("<bytes>:llm-providers.toml");
    let providers = parse_llm_providers_bytes(toml_bytes, synthetic)?;
    Ok(generate_providers_rs(&providers))
}

// ─── Validation ──────────────────────────────────────────────────────────

fn validate_providers(providers: &[ProviderEntry], path: &Path) -> Result<(), CodegenError> {
    let ctx = path.display().to_string();
    let mut seen_keys: HashSet<String> = HashSet::new();
    for p in providers {
        validate_one_provider(p, &ctx, &mut seen_keys)?;
    }
    Ok(())
}

fn validate_one_provider(
    p: &ProviderEntry,
    ctx: &str,
    seen_keys: &mut HashSet<String>,
) -> Result<(), CodegenError> {
    assert_ascii_key("provider id", &p.id).map_err(|r| CodegenError::schema_validation(ctx, r))?;
    if !seen_keys.insert(p.id.to_ascii_lowercase()) {
        return Err(CodegenError::schema_validation(
            ctx,
            format!("duplicate provider id (case-insensitive): {:?}", p.id),
        ));
    }
    for a in &p.aliases {
        assert_ascii_key("provider alias", a)
            .map_err(|r| CodegenError::schema_validation(ctx, r))?;
        if !seen_keys.insert(a.to_ascii_lowercase()) {
            return Err(CodegenError::schema_validation(
                ctx,
                format!(
                    "provider {:?}: alias {a:?} collides with an existing id or alias (case-insensitive)",
                    p.id
                ),
            ));
        }
    }
    validate_tags(&p.tags, &p.id).map_err(|r| CodegenError::schema_validation(ctx, r))?;

    if p.requires_key && p.env_var.is_empty() {
        return Err(CodegenError::schema_validation(
            ctx,
            format!(
                "provider {:?}: requires_key=true but env_var is empty",
                p.id
            ),
        ));
    }

    if let Some(dialect) = p.api_dialect.as_deref() {
        validate_api_dialect(dialect, &p.id)
            .map_err(|r| CodegenError::schema_validation(ctx, r))?;
    }

    if let Some(dp) = p.data_policy.as_ref() {
        validate_data_policy(dp, &p.id).map_err(|r| CodegenError::schema_validation(ctx, r))?;
    }

    if p.models.is_empty() {
        return Err(CodegenError::schema_validation(
            ctx,
            format!(
                "provider {:?}: models list is empty (at least one model required)",
                p.id
            ),
        ));
    }

    let seen_wires = validate_provider_models(p, ctx)?;
    crate::model_facts::validate(p, ctx)?;

    if !seen_wires.contains(&p.default_model) {
        return Err(CodegenError::schema_validation(
            ctx,
            format!(
                "provider {:?}: default_model {:?} not in models list",
                p.id, p.default_model
            ),
        ));
    }
    if !seen_wires.contains(&p.cheap_model) {
        return Err(CodegenError::schema_validation(
            ctx,
            format!(
                "provider {:?}: cheap_model {:?} not in models list",
                p.id, p.cheap_model
            ),
        ));
    }
    if let Some(strongest) = p.strongest.as_ref() {
        validate_strongest(strongest, &p.id, &p.models)
            .map_err(|r| CodegenError::schema_validation(ctx, r))?;
    }
    Ok(())
}

/// A strongest-model claim names a wire of this provider, cites an `https://`
/// page and carries the day that page was read. It never names a model with
/// a published retirement floor: a provider that names a successor for a
/// model no longer ranks that model first, so the claim is re-read instead.
pub(crate) fn validate_strongest(
    strongest: &StrongestEntry,
    provider_id: &str,
    models: &[ProviderModelEntry],
) -> Result<(), String> {
    let mut rows = models
        .iter()
        .filter(|m| m.model == strongest.model)
        .peekable();
    if rows.peek().is_none() {
        return Err(format!(
            "provider {provider_id:?}: strongest.model {:?} not in models list",
            strongest.model
        ));
    }
    if rows.any(|m| m.lifecycle.is_some()) {
        return Err(format!(
            "provider {provider_id:?}: strongest.model {:?} carries a retirement floor; \
             re-read the provider's page and name the model it ranks first",
            strongest.model
        ));
    }
    if !strongest.source.starts_with("https://") || !crate::pricing::is_iso_date(&strongest.as_of) {
        return Err(format!(
            "provider {provider_id:?}: strongest.source must be https:// and as_of YYYY-MM-DD"
        ));
    }
    Ok(())
}

/// Nicknames are unique per provider. Two nicknames may name one wire only
/// as aliases of the same model: with identical token limits.
fn validate_provider_models(p: &ProviderEntry, ctx: &str) -> Result<HashSet<String>, CodegenError> {
    let mut seen_nicks: HashSet<String> = HashSet::new();
    let mut seen_wires: HashSet<String> = HashSet::new();
    for (i, m) in p.models.iter().enumerate() {
        if !seen_nicks.insert(m.id.clone()) {
            return Err(CodegenError::schema_validation(
                ctx,
                format!("provider {:?}: duplicate model nickname {:?}", p.id, m.id),
            ));
        }
        if m.model.is_empty() {
            return Err(CodegenError::schema_validation(
                ctx,
                format!(
                    "provider {:?}: model {:?} has empty wire identifier",
                    p.id, m.id
                ),
            ));
        }
        if !seen_wires.insert(m.model.clone())
            && p.models[..i].iter().any(|other| {
                other.model == m.model
                    && (other.context_window_tokens, other.max_output_tokens)
                        != (m.context_window_tokens, m.max_output_tokens)
            })
        {
            return Err(CodegenError::schema_validation(
                ctx,
                format!(
                    "provider {:?}: model wire {:?} named twice with different token limits",
                    p.id, m.model
                ),
            ));
        }
        if m.context_window_tokens == 0 || m.max_output_tokens == 0 {
            return Err(CodegenError::schema_validation(
                ctx,
                format!("provider {:?}: model {:?} has zero token limit", p.id, m.id),
            ));
        }
        if let Some(interface) = m.interface.as_deref()
            && !matches!(interface, "generative" | "decision")
        {
            return Err(CodegenError::schema_validation(
                ctx,
                format!(
                    "provider {:?}: model {:?}: interface must be generative or decision \
                     (got {interface:?})",
                    p.id, m.id
                ),
            ));
        }
    }
    Ok(seen_wires)
}

/// A vendored policy must arrive whole. `trains` and `zdr` are OUR
/// classification vocabularies (closed sets — growing them is a schema
/// decision, so validation cannot break a data refresh); `retention`
/// stays free text; `source` is the non-negotiable citation.
pub(crate) fn validate_data_policy(dp: &DataPolicyEntry, provider_id: &str) -> Result<(), String> {
    const TRAINS: &[&str] = &["no", "yes", "opt-out", "split", "passthrough"];
    const ZDR: &[&str] = &["yes", "enterprise-only", "no", "local"];
    if !TRAINS.contains(&dp.trains.as_str()) {
        return Err(format!(
            "provider {provider_id:?}: data_policy.trains must be one of \
             no / yes / opt-out / split / passthrough (got {:?})",
            dp.trains
        ));
    }
    if !ZDR.contains(&dp.zdr.as_str()) {
        return Err(format!(
            "provider {provider_id:?}: data_policy.zdr must be one of \
             yes / enterprise-only / no / local (got {:?})",
            dp.zdr
        ));
    }
    if dp.retention.trim().is_empty() {
        return Err(format!(
            "provider {provider_id:?}: data_policy.retention must not be empty \
             — write \"unspecified\" when the policy does not say"
        ));
    }
    if dp.source.trim().is_empty() {
        return Err(format!(
            "provider {provider_id:?}: data_policy.source must not be empty — \
             a policy claim without a citation is not a fact; omit the table instead"
        ));
    }
    Ok(())
}

/// Closed set of wire-protocol dialects. Synced with `Provider::api_dialect`
/// docs in `nika-catalog`.
pub(crate) fn validate_api_dialect(dialect: &str, provider_id: &str) -> Result<(), String> {
    match dialect {
        "anthropic" | "openai-chat" | "openai-responses" | "gemini" | "cohere" | "ai21"
        | "bedrock" | "voyage" | "system-one" | "mock" => Ok(()),
        _ => Err(format!(
            "provider {provider_id:?}: unknown api_dialect {dialect:?} — \
             must be one of anthropic / openai-chat / openai-responses / gemini / \
             cohere / ai21 / bedrock / voyage / system-one / mock"
        )),
    }
}

fn assert_ascii_key(kind: &str, s: &str) -> Result<(), String> {
    if !s.is_ascii() {
        return Err(format!(
            "{kind} {s:?} contains non-ASCII characters (ASCII-only ids/aliases required for case-insensitive phf lookup)"
        ));
    }
    if s.is_empty() {
        return Err(format!("{kind} is empty"));
    }
    Ok(())
}

// ─── Rust source emission ────────────────────────────────────────────────

#[must_use]
pub(crate) fn generate_providers_rs(providers: &[ProviderEntry]) -> String {
    let mut out = String::with_capacity(8_192);
    let _ = writeln!(
        out,
        "// GENERATED by build.rs from data/llm-providers.toml. DO NOT EDIT."
    );
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "pub static ALL_PROVIDERS: &[crate::types::Provider] = &["
    );

    for p in providers {
        emit_provider(&mut out, p);
    }

    let _ = writeln!(out, "];");
    let _ = writeln!(out);

    let mut builder = phf_codegen::Map::<unicase::UniCase<&str>>::new();
    let entries: Vec<(String, String)> = {
        let mut v = Vec::new();
        for (i, p) in providers.iter().enumerate() {
            v.push((p.id.clone(), i.to_string()));
            for a in &p.aliases {
                v.push((a.clone(), i.to_string()));
            }
        }
        v
    };
    for (k, v) in &entries {
        builder.entry(unicase::UniCase::ascii(k.as_str()), v.as_str());
    }
    let _ = writeln!(
        out,
        "pub static PROVIDER_INDEX: phf::Map<unicase::UniCase<&'static str>, usize> = {};",
        builder.build()
    );
    crate::model_facts::emit(&mut out, providers);

    out
}

fn emit_provider(out: &mut String, p: &ProviderEntry) {
    let _ = writeln!(out, "    crate::types::Provider {{");
    let _ = writeln!(out, "        id: {},", rstr(&p.id));
    let _ = writeln!(out, "        name: {},", rstr(&p.name));
    write_str_slice(out, "aliases", &p.aliases, 8);
    let _ = writeln!(out, "        env_var: {},", rstr(&p.env_var));
    let _ = writeln!(
        out,
        "        key_prefixes: {},",
        str_slice_expr(&p.key_prefixes)
    );
    let _ = writeln!(out, "        default_model: {},", rstr(&p.default_model));
    let _ = writeln!(out, "        cheap_model: {},", rstr(&p.cheap_model));
    let _ = writeln!(out, "        requires_key: {},", p.requires_key);
    let _ = writeln!(out, "        description: {},", rstr(&p.description));
    write_models(out, &p.models);
    let _ = writeln!(
        out,
        "        api_dialect: {},",
        opt_rstr(p.api_dialect.as_deref())
    );
    let _ = writeln!(out, "        tags: {},", tags_slice_expr(&p.tags));
    let _ = writeln!(
        out,
        "        extra_tags: {},",
        str_slice_expr(&p.extra_tags)
    );
    let _ = writeln!(
        out,
        "        data_policy: {},",
        data_policy_expr(p.data_policy.as_ref())
    );
    let _ = writeln!(
        out,
        "        strongest: {},",
        strongest_expr(p.strongest.as_ref())
    );
    let _ = writeln!(out, "    }},");
}

/// `Option<StrongestEntry>` as Rust source. `None` stays `None`: a provider
/// with no sourced claim must never reach the binary with a strongest model.
fn strongest_expr(strongest: Option<&StrongestEntry>) -> String {
    match strongest {
        Some(s) => format!(
            "Some(crate::types::StrongestModel {{ model: {}, source: {}, as_of: {} }})",
            rstr(&s.model),
            rstr(&s.source),
            rstr(&s.as_of),
        ),
        None => "None".to_string(),
    }
}

/// `Option<DataPolicyEntry>` as Rust source. `None` stays `None` — a
/// provider without a vendored policy must never reach the binary as an
/// implicit "does not train".
fn data_policy_expr(dp: Option<&DataPolicyEntry>) -> String {
    match dp {
        Some(dp) => format!(
            "Some(crate::types::DataPolicy {{ trains: {}, retention: {}, \
             zdr: {}, source: {} }})",
            rstr(&dp.trains),
            rstr(&dp.retention),
            rstr(&dp.zdr),
            rstr(&dp.source),
        ),
        None => "None".to_string(),
    }
}

fn write_models(out: &mut String, models: &[ProviderModelEntry]) {
    if models.is_empty() {
        let _ = writeln!(out, "        models: &[],");
        return;
    }
    let _ = writeln!(out, "        models: &[");
    for m in models {
        let _ = writeln!(out, "            crate::types::ProviderModel {{");
        let _ = writeln!(out, "                id: {},", rstr(&m.id));
        let _ = writeln!(out, "                model: {},", rstr(&m.model));
        let _ = writeln!(
            out,
            "                context_window_tokens: {},",
            m.context_window_tokens
        );
        let _ = writeln!(
            out,
            "                max_output_tokens: {},",
            m.max_output_tokens
        );
        let interface = if m.interface.as_deref() == Some("decision") {
            "Decision"
        } else {
            "Generative"
        };
        let _ = writeln!(
            out,
            "                interface: crate::types::ModelInterface::{interface},"
        );
        let _ = writeln!(out, "            }},");
    }
    let _ = writeln!(out, "        ],");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, model: &str, context: u32, output: u32) -> ProviderModelEntry {
        ProviderModelEntry {
            id: id.to_string(),
            model: model.to_string(),
            context_window_tokens: context,
            max_output_tokens: output,
            limits_source: None,
            as_of: None,
            lifecycle: None,
            interface: None,
        }
    }

    fn sourced(mut m: ProviderModelEntry) -> ProviderModelEntry {
        m.limits_source = Some("https://docs.example/models".to_string());
        m.as_of = Some("2026-10-12".to_string());
        m
    }

    fn retiring(mut m: ProviderModelEntry, successor: &str) -> ProviderModelEntry {
        m.lifecycle = Some(LifecycleEntry {
            retires_not_before: "2026-10-15".to_string(),
            successor: successor.to_string(),
            source: "https://docs.example/deprecations".to_string(),
            as_of: "2026-10-12".to_string(),
            retired: false,
            redirects_to: None,
        });
        m
    }

    fn retired(m: ProviderModelEntry, successor: &str) -> ProviderModelEntry {
        let mut m = retiring(m, successor);
        if let Some(life) = &mut m.lifecycle {
            life.retired = true;
        }
        m
    }

    /// Two nicknames may alias one wire with identical limits; different
    /// limits on one wire are a contradiction the build refuses.
    #[test]
    fn an_alias_nickname_shares_its_wire_only_with_identical_limits() {
        let mut p = fixture_provider();
        p.models.push(row("alias", "demo-large", 200_000, 8192));
        assert!(validate_providers(&[p], Path::new("/x")).is_ok());
        let mut p = fixture_provider();
        p.models.push(row("alias", "demo-large", 100_000, 8192));
        let msg = format!("{}", validate_providers(&[p], Path::new("/x")).unwrap_err());
        assert!(msg.contains("different token limits"), "got: {msg}");
    }

    /// `@1.2` facts arrive whole and sourced, a successor is another wire of
    /// the provider, and two rows of one wire never disagree.
    #[test]
    fn model_facts_arrive_whole_sourced_and_consistent() {
        let ok = |models: Vec<ProviderModelEntry>| {
            let mut p = fixture_provider();
            p.models = models;
            validate_providers(&[p], Path::new("/x"))
        };
        let base = || row("large", "demo-large", 200_000, 8192);
        let next = || row("next", "demo-next", 1_000_000, 128_000);
        assert!(ok(vec![sourced(base()), next()]).is_ok());
        assert!(ok(vec![retiring(sourced(base()), "demo-next"), next()]).is_ok());
        let mut half = base();
        half.limits_source = Some("https://docs.example/models".to_string());
        assert!(ok(vec![half, next()]).is_err(), "source without date");
        let mut plain = sourced(base());
        plain.limits_source = Some("http://docs.example/models".to_string());
        assert!(ok(vec![plain, next()]).is_err(), "not https");
        let mut undated = sourced(base());
        undated.as_of = Some("12 Oct 2026".to_string());
        assert!(ok(vec![undated, next()]).is_err(), "not YYYY-MM-DD");
        assert!(
            ok(vec![retiring(base(), "demo-absent"), next()]).is_err(),
            "unknown successor"
        );
        assert!(
            ok(vec![retiring(base(), "demo-large"), next()]).is_err(),
            "self successor"
        );
        let mut other = sourced(row("alias", "demo-large", 200_000, 8192));
        other.as_of = Some("2026-10-13".to_string());
        assert!(
            ok(vec![sourced(base()), other, next()]).is_err(),
            "conflicting facts on one wire"
        );
        assert!(
            ok(vec![
                base(),
                sourced(row("alias", "demo-large", 200_000, 8192))
            ])
            .is_ok(),
            "one silent row beside a sourced one"
        );
    }

    /// `@1.5`: a retired model is never the default or the cheap model of its provider, and both
    /// the successor it names and the wire that answers its name are models the provider still
    /// serves: the words that name them must be ones an author can follow. Only a retired model
    /// is answered by another.
    #[test]
    fn a_retired_model_is_no_default_and_names_a_served_successor() {
        let check = |models: Vec<ProviderModelEntry>, default: &str, cheap: &str| {
            let mut p = fixture_provider();
            p.models = models;
            p.default_model = default.to_string();
            p.cheap_model = cheap.to_string();
            validate_providers(&[p], Path::new("/x")).map_err(|e| e.to_string())
        };
        let old = || row("large", "demo-large", 200_000, 8192);
        let next = || row("next", "demo-next", 1_000_000, 128_000);
        let last = || row("last", "demo-last", 1_000_000, 128_000);
        let gone = || retired(old(), "demo-next");
        assert!(check(vec![gone(), next()], "demo-next", "demo-next").is_ok());
        for (default, cheap) in [("demo-large", "demo-next"), ("demo-next", "demo-large")] {
            let err = check(vec![gone(), next()], default, cheap).expect_err("retired default");
            assert!(err.contains("names a retired model"), "{err}");
        }
        let chained = vec![gone(), retired(next(), "demo-last"), last()];
        let err = check(chained, "demo-last", "demo-last").expect_err("retired successor");
        assert!(err.contains("is retired too"), "{err}");
        let answered = |mut m: ProviderModelEntry, by: &str| {
            if let Some(life) = &mut m.lifecycle {
                life.redirects_to = Some(by.to_string());
            }
            m
        };
        let redirected = vec![answered(gone(), "demo-next"), next()];
        assert!(check(redirected, "demo-next", "demo-next").is_ok());
        for (row, words) in [
            (
                answered(gone(), "demo-nowhere"),
                "names no model of this provider",
            ),
            (answered(gone(), "demo-large"), "is retired too"),
            (
                answered(retiring(old(), "demo-next"), "demo-next"),
                "is not retired",
            ),
        ] {
            let err = check(vec![row, next()], "demo-next", "demo-next").expect_err(words);
            assert!(err.contains(words), "{err}");
        }
        // A floor alone keeps its model callable, so it may stay a default.
        let floor = vec![retiring(old(), "demo-next"), next()];
        assert!(check(floor, "demo-large", "demo-next").is_ok());
    }

    /// Each lifecycle law refuses alone: a malformed retirement date, a malformed reading date,
    /// a source that is not HTTPS.
    #[test]
    fn each_lifecycle_law_refuses_a_row_that_breaks_only_it() {
        let check = |retires: &str, as_of: &str, source: &str| {
            let mut p = fixture_provider();
            let mut m = row("large", "demo-large", 200_000, 8192);
            m.lifecycle = Some(LifecycleEntry {
                retires_not_before: retires.to_string(),
                successor: "demo-next".to_string(),
                source: source.to_string(),
                as_of: as_of.to_string(),
                retired: false,
                redirects_to: None,
            });
            p.models = vec![m, row("next", "demo-next", 1_000_000, 128_000)];
            validate_providers(&[p], Path::new("/x")).map_err(|e| e.to_string())
        };
        let https = "https://docs.example/deprecations";
        assert!(check("2026-10-15", "2026-10-12", https).is_ok());
        for (retires, as_of, source, what) in [
            ("15 Oct 2026", "2026-10-12", https, "retirement date"),
            ("2026-10-15", "2026-10", https, "reading date"),
            (
                "2026-10-15",
                "2026-10-12",
                "http://docs.example/x",
                "source",
            ),
        ] {
            let err = check(retires, as_of, source).expect_err(what);
            let law = "lifecycle dates must be YYYY-MM-DD and its source https://";
            assert!(err.contains(law), "{what}: {err}");
        }
    }

    /// A silent row of a wire never hides a disagreement between its sourced rows, wherever
    /// the silent row sits; sourced rows that agree pass around it.
    #[test]
    fn a_silent_row_never_hides_conflicting_facts_on_its_wire() {
        let check = |models: Vec<ProviderModelEntry>| {
            let mut p = fixture_provider();
            p.models = models;
            validate_providers(&[p], Path::new("/x")).map_err(|e| e.to_string())
        };
        let silent = |id: &str| row(id, "demo-large", 200_000, 8192);
        let read = |id: &str, as_of: &str| {
            let mut m = sourced(silent(id));
            m.as_of = Some(as_of.to_string());
            m
        };
        let (day, other) = ("2026-10-12", "2026-10-13");
        for models in [
            vec![read("large", day), silent("alias"), read("third", other)],
            vec![silent("large"), read("alias", day), read("third", other)],
        ] {
            let err = check(models).expect_err("conflicting facts on one wire");
            assert!(
                err.contains("carries different facts on another row"),
                "{err}"
            );
        }
        let agreeing = vec![read("large", day), silent("alias"), read("third", day)];
        assert_eq!(check(agreeing), Ok(()));
    }

    /// The facts table names each sourced wire once, in catalogue order; a
    /// catalogue without facts emits an empty table.
    #[test]
    fn model_facts_emit_one_entry_per_sourced_wire() {
        let mut p = fixture_provider();
        p.models = vec![
            retiring(
                sourced(row("large", "demo-large", 200_000, 8192)),
                "demo-next",
            ),
            sourced(row("alias", "demo-large", 200_000, 8192)),
            row("next", "demo-next", 1_000_000, 128_000),
        ];
        let out = generate_providers_rs(&[p]);
        assert_eq!(
            out.matches("crate::types::ModelFacts {").count(),
            1,
            "{out}"
        );
        assert!(out.contains("limits_as_of: Some(\"2026-10-12\")"), "{out}");
        assert!(out.contains("successor: \"demo-next\""), "{out}");
        let empty = generate_providers_rs(&[fixture_provider()]);
        assert!(
            empty.ends_with("pub static MODEL_FACTS: &[crate::types::ModelFacts] = &[\n];\n"),
            "{empty}"
        );
    }

    fn fixture_provider() -> ProviderEntry {
        ProviderEntry {
            id: "demo".to_string(),
            name: "Demo".to_string(),
            aliases: vec![],
            env_var: "DEMO_API_KEY".to_string(),
            key_prefixes: vec!["sk-demo-".to_string()],
            default_model: "demo-large".to_string(),
            cheap_model: "demo-large".to_string(),
            requires_key: true,
            description: "Demo provider".to_string(),
            models: vec![row("large", "demo-large", 200_000, 8192)],
            api_dialect: Some("openai-chat".to_string()),
            tags: vec!["fast".to_string()],
            extra_tags: vec![],
            data_policy: None,
            strongest: None,
        }
    }

    fn fixture_policy() -> DataPolicyEntry {
        DataPolicyEntry {
            trains: "no".to_string(),
            retention: "none".to_string(),
            zdr: "local".to_string(),
            source: "local runtime · no egress by construction".to_string(),
        }
    }

    #[test]
    fn validate_api_dialect_closed_set() {
        for ok in [
            "anthropic",
            "openai-chat",
            "openai-responses",
            "gemini",
            "cohere",
            "ai21",
            "bedrock",
            "voyage",
            "mock",
        ] {
            assert!(validate_api_dialect(ok, "p").is_ok());
        }
        assert!(validate_api_dialect("nope", "p").is_err());
    }

    #[test]
    fn validate_providers_empty_models_rejected() {
        let mut p = fixture_provider();
        p.models.clear();
        let err = validate_providers(&[p], Path::new("/x")).unwrap_err();
        let msg = format!("{err}");
        assert!(msg.contains("models list is empty"), "got: {msg}");
    }

    #[test]
    fn validate_providers_default_model_must_exist() {
        let mut p = fixture_provider();
        p.default_model = "nonexistent".to_string();
        let err = validate_providers(&[p], Path::new("/x")).unwrap_err();
        let msg = format!("{err}");
        assert!(msg.contains("default_model"), "got: {msg}");
    }

    #[test]
    fn validate_providers_cheap_model_must_exist() {
        let mut p = fixture_provider();
        p.cheap_model = "nonexistent".to_string();
        let err = validate_providers(&[p], Path::new("/x")).unwrap_err();
        let msg = format!("{err}");
        assert!(msg.contains("cheap_model"), "got: {msg}");
    }

    #[test]
    fn validate_providers_zero_token_limit_rejected() {
        let mut p = fixture_provider();
        p.models[0].context_window_tokens = 0;
        let err = validate_providers(&[p], Path::new("/x")).unwrap_err();
        let msg = format!("{err}");
        assert!(msg.contains("zero token limit"), "got: {msg}");
    }

    #[test]
    fn validate_providers_duplicate_model_nickname_rejected() {
        let mut p = fixture_provider();
        p.models.push(row("large", "demo-other", 100_000, 4096)); // duplicate nickname
        let err = validate_providers(&[p], Path::new("/x")).unwrap_err();
        let msg = format!("{err}");
        assert!(msg.contains("duplicate model nickname"), "got: {msg}");
    }

    #[test]
    fn validate_providers_duplicate_id_case_insensitive() {
        let p1 = fixture_provider();
        let mut p2 = fixture_provider();
        p2.id = "DEMO".to_string();
        let err = validate_providers(&[p1, p2], Path::new("/x")).unwrap_err();
        let msg = format!("{err}");
        assert!(msg.contains("duplicate provider id"), "got: {msg}");
    }

    #[test]
    fn validate_providers_alias_collides_with_id() {
        let mut p1 = fixture_provider();
        p1.aliases = vec!["demo2".to_string()];
        let mut p2 = fixture_provider();
        p2.id = "demo2".to_string();
        let err = validate_providers(&[p1, p2], Path::new("/x")).unwrap_err();
        let msg = format!("{err}");
        // alias inserted first, then id collides
        assert!(
            msg.contains("duplicate provider id") || msg.contains("collides"),
            "got: {msg}"
        );
    }

    #[test]
    fn validate_providers_requires_key_needs_env_var() {
        let mut p = fixture_provider();
        p.env_var.clear();
        let err = validate_providers(&[p], Path::new("/x")).unwrap_err();
        let msg = format!("{err}");
        assert!(msg.contains("env_var is empty"), "got: {msg}");
    }

    #[test]
    fn generate_emits_canonical_static_names() {
        let s = generate_providers_rs(&[fixture_provider()]);
        assert!(s.contains("pub static ALL_PROVIDERS"));
        assert!(s.contains("pub static PROVIDER_INDEX"));
        assert!(s.contains("crate::types::Provider"));
        assert!(s.contains("crate::types::ProviderModel"));
    }

    #[test]
    fn idempotent_emission_providers() {
        let p = fixture_provider();
        let a = generate_providers_rs(&[fixture_provider()]);
        let b = generate_providers_rs(&[p]);
        assert_eq!(a, b);
    }

    // ─── Mutation-kill arc 2026-06-11 (vector 39 · 47-survivor sweep) ────────

    #[test]
    fn assert_ascii_key_rejects_non_ascii_and_empty() {
        assert!(assert_ascii_key("id", "ok-id").is_ok());
        assert!(assert_ascii_key("id", "café").is_err());
        assert!(assert_ascii_key("id", "").is_err());
    }

    // ── @1.1 data_policy ───────────────────────────────────────────

    #[test]
    fn generate_emits_data_policy_some_and_none() {
        let mut p = fixture_provider();
        p.data_policy = Some(fixture_policy());
        let s = generate_providers_rs(&[p]);
        assert!(
            s.contains(
                "data_policy: Some(crate::types::DataPolicy { trains: \"no\", \
                 retention: \"none\", zdr: \"local\", \
                 source: \"local runtime · no egress by construction\" })"
            ),
            "got: {s}"
        );
        // The None path: an unvendored provider must never read as a policy.
        let s = generate_providers_rs(&[fixture_provider()]);
        assert!(s.contains("data_policy: None"), "got: {s}");
    }

    #[test]
    fn validate_data_policy_trains_closed_set() {
        for good in ["no", "yes", "opt-out", "split", "passthrough"] {
            let mut dp = fixture_policy();
            dp.trains = good.to_string();
            validate_data_policy(&dp, "p").unwrap_or_else(|err| panic!("{good:?}: {err}"));
        }
        // A bool spelling is the load-bearing rejection: three of the five
        // real-world classes cannot be said in true/false.
        for bad in ["true", "false", "sometimes", ""] {
            let mut dp = fixture_policy();
            dp.trains = bad.to_string();
            let err = validate_data_policy(&dp, "p").unwrap_err();
            assert!(err.contains("data_policy.trains"), "{bad:?}: {err}");
        }
    }

    #[test]
    fn validate_data_policy_zdr_closed_set() {
        for good in ["yes", "enterprise-only", "no", "local"] {
            let mut dp = fixture_policy();
            dp.zdr = good.to_string();
            validate_data_policy(&dp, "p").unwrap_or_else(|err| panic!("{good:?}: {err}"));
        }
        let mut dp = fixture_policy();
        dp.zdr = "maybe".to_string();
        let err = validate_data_policy(&dp, "p").unwrap_err();
        assert!(err.contains("data_policy.zdr"), "{err}");
    }

    #[test]
    fn validate_data_policy_requires_retention_and_source() {
        let mut dp = fixture_policy();
        dp.retention = " ".to_string();
        let err = validate_data_policy(&dp, "p").unwrap_err();
        assert!(err.contains("retention"), "{err}");

        let mut dp = fixture_policy();
        dp.source = String::new();
        let err = validate_data_policy(&dp, "p").unwrap_err();
        assert!(err.contains("source"), "{err}");
    }

    #[test]
    fn validate_providers_accepts_vendored_policy() {
        let mut p = fixture_provider();
        p.data_policy = Some(fixture_policy());
        validate_providers(&[p], Path::new("/x")).expect("sourced policy must validate");
    }

    // ── @1.4 strongest ─────────────────────────────────────────────

    fn fixture_strongest(model: &str, source: &str, as_of: &str) -> StrongestEntry {
        StrongestEntry {
            model: model.to_string(),
            source: source.to_string(),
            as_of: as_of.to_string(),
        }
    }

    /// Each law of a strongest claim refuses alone: a wire the provider does
    /// not list, a page that is not `https://`, a day that is not a date. A
    /// whole claim passes.
    #[test]
    fn each_strongest_law_refuses_a_claim_that_breaks_only_it() {
        let page = "https://example.com/models";
        let refusal = |claim: StrongestEntry| {
            let mut p = fixture_provider();
            p.strongest = Some(claim);
            validate_providers(&[p], Path::new("/x")).map_err(|e| format!("{e}"))
        };

        assert_eq!(
            refusal(fixture_strongest("demo-large", page, "2026-12-19")),
            Ok(())
        );

        let unlisted = refusal(fixture_strongest("demo-huge", page, "2026-12-19"))
            .expect_err("a wire the provider does not list");
        assert!(
            unlisted.contains("strongest.model \"demo-huge\" not in models list"),
            "got: {unlisted}"
        );

        // A model the provider is retiring is never its strongest one.
        let mut p = fixture_provider();
        p.models = vec![
            retiring(row("large", "demo-large", 200_000, 8192), "demo-next"),
            row("next", "demo-next", 1_000_000, 128_000),
        ];
        p.strongest = Some(fixture_strongest("demo-large", page, "2026-12-19"));
        let retiring_claim = validate_providers(std::slice::from_ref(&p), Path::new("/x"))
            .expect_err("a claim on a retiring model")
            .to_string();
        assert!(
            retiring_claim.contains("strongest.model \"demo-large\" carries a retirement floor"),
            "got: {retiring_claim}"
        );
        p.strongest = Some(fixture_strongest("demo-next", page, "2026-12-19"));
        validate_providers(&[p], Path::new("/x")).expect("its successor may be claimed");

        let law = "strongest.source must be https:// and as_of YYYY-MM-DD";
        for (source, as_of) in [
            ("http://example.com/models", "2026-12-19"),
            ("the provider said so", "2026-12-19"),
            (page, "19 December 2026"),
            (page, "2026-13-01"),
            (page, ""),
        ] {
            let msg = refusal(fixture_strongest("demo-large", source, as_of))
                .expect_err("a claim without its page or its day");
            assert!(msg.contains(law), "{source} · {as_of} gave: {msg}");
        }
    }

    /// A claim reaches the generated source whole; its absence stays `None`,
    /// so a provider nobody sourced never reads as having a strongest model.
    #[test]
    fn generate_emits_strongest_some_and_none() {
        let mut p = fixture_provider();
        p.strongest = Some(fixture_strongest(
            "demo-large",
            "https://example.com/models",
            "2026-12-19",
        ));
        let s = generate_providers_rs(&[p]);
        assert!(
            s.contains(
                "strongest: Some(crate::types::StrongestModel { model: \"demo-large\", \
                 source: \"https://example.com/models\", as_of: \"2026-12-19\" })"
            ),
            "got: {s}"
        );
        let s = generate_providers_rs(&[fixture_provider()]);
        assert!(s.contains("strongest: None"), "got: {s}");
        assert!(!s.contains("StrongestModel"), "got: {s}");
    }

    /// An unknown key inside the table fails the parse: a typo never drops a
    /// claim silently.
    #[test]
    fn a_strongest_table_with_an_unknown_key_is_refused() {
        let parsed: Result<StrongestEntry, _> = toml::from_str(
            "model = \"m\"\nsource = \"https://example.com\"\nas_of = \"2026-12-19\"\nurl = \"x\"\n",
        );
        let msg = parsed.expect_err("unknown key").to_string();
        assert!(msg.contains("unknown field `url`"), "got: {msg}");
    }
}
