// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The model catalog half of the empty-tools profile.
//!
//! From codex-cli 0.174 a model's own catalog entry decides part of what
//! the model is shown, whatever the feature flags say. Measured on 0.174.0
//! (2026-12-05) with a local provider standing in for the model: under the
//! flags alone the listed models were still shown the code-mode `exec` and
//! `wait`, some a message tool, one `apply_patch`. Three settings of the
//! entry carry them. With the three neutral for every model, no tool was
//! shown and every tool call played at the router was answered
//! « unsupported call ».
//!
//! So on such a minor the profile hands the seat the catalog its own
//! binary ships, with those three settings neutral, and reads the catalog
//! in effect back before any prompt is sent. The catalog comes from the
//! binary and not from a refreshed listing: it is the object the measure
//! was taken on. An entry may carry only the keys the measured catalog
//! carried; any other key refuses the run, in the catalog shipped as in the
//! catalog in effect.

use std::path::Path;

use serde_json::Value;

use super::{CodexExec, InferGradeError, refused, tool_free, write_private};
use crate::offer::public_reason;

/// The settings of a catalog entry that put a tool in front of the model
/// by themselves: the tool mode (code-mode `exec`, `wait` and the nested
/// tools), the `apply_patch` variant, and the model's own extra tools.
const TOOL_SETTINGS: [&str; 3] = [
    "tool_mode",
    "apply_patch_tool_type",
    "experimental_supported_tools",
];

/// Every key an entry of the catalog codex-cli 0.174.0 ships carries
/// (2026-12-05). The catalog in effect under the profile prints a subset:
/// it leaves null fields out. A key outside this set is one the profile
/// was not measured with.
const MEASURED_KEYS: [&str; 42] = [
    "additional_speed_tiers",
    "apply_patch_tool_type",
    "availability_nux",
    "base_instructions",
    "comp_hash",
    "context_window",
    "default_reasoning_level",
    "default_reasoning_summary",
    "default_service_tier",
    "default_verbosity",
    "description",
    "display_name",
    "effective_context_window_percent",
    "experimental_supported_tools",
    "include_apps_usage_instructions",
    "include_plugin_usage_instructions",
    "include_skills_usage_instructions",
    "input_modalities",
    "max_context_window",
    "model_messages",
    "model_specialty",
    "multi_agent_reasoning_effort",
    "multi_agent_version",
    "node_repl_auto_review_required",
    "node_repl_disabled",
    "priority",
    "service_tiers",
    "shell_type",
    "slug",
    "support_verbosity",
    "supported_in_api",
    "supported_reasoning_levels",
    "supports_experimental_context",
    "supports_image_detail_original",
    "supports_reasoning_effort_updates",
    "supports_search_tool",
    "tool_mode",
    "truncation_policy",
    "upgrade",
    "use_responses_lite",
    "visibility",
    "web_search_tool_type",
];
/// `codex <profile> debug models --bundled`: the catalog the binary ships,
/// rendered with no refresh.
const RENDER_BUNDLED: [&str; 3] = ["debug", "models", "--bundled"];

/// `codex <profile> -c model_catalog_json=… debug models`: the catalog in
/// effect under the profile and the override the one-shot carries.
const RENDER_EFFECTIVE: [&str; 2] = ["debug", "models"];

/// The most a catalog rendering may weigh. The one 0.174.0 ships is under
/// one mebibyte.
const MAX_CATALOG_BYTES: usize = 16 * 1024 * 1024;

/// The catalog file, in a directory of the run that is not the seat's
/// working directory.
const FILE: &str = "model-catalog.json";

/// What was handed over: the `-c` value the one-shot must carry, and the
/// models whose entries were read back under it.
#[derive(Debug)]
pub(super) struct Handed {
    arg: String,
    slugs: Vec<String>,
}

impl Handed {
    /// The `-c` value that points the seat at the catalog file.
    pub(super) fn arg(&self) -> &str {
        &self.arg
    }

    /// Whether `slug` is a model whose entry was read back. A model the
    /// catalog does not list runs on an entry nobody read.
    pub(super) fn lists(&self, slug: &str) -> bool {
        self.slugs.iter().any(|listed| listed == slug)
    }
}

/// Hand the seat its own catalog with the tool settings neutral, and prove
/// it took. The file is written under `dir`, private to the seat; the
/// catalog in effect under it is then read back from the same binary and
/// judged. Nothing of the request has reached the binary when this
/// returns.
pub(super) async fn hand_over(codex: &CodexExec, dir: &Path) -> Result<Handed, InferGradeError> {
    let shipped = rendered(codex, None, &RENDER_BUNDLED).await?;
    let (bytes, slugs) = neutral(&shipped)?;
    let path = dir.join(FILE);
    write_private(&path, &bytes, "model catalog")?;
    let arg = config_arg(&path)?;
    let effective = rendered(codex, Some(&arg), &RENDER_EFFECTIVE).await?;
    judge(&effective, &slugs)?;
    Ok(Handed { arg, slugs })
}

/// One catalog rendering by the binary, under the profile's own arguments
/// and, when given, the catalog override.
async fn rendered(
    codex: &CodexExec,
    catalog: Option<&str>,
    tail: &[&str],
) -> Result<String, InferGradeError> {
    let what = tail.join(" ");
    let mut args = tool_free::args();
    if let Some(catalog) = catalog {
        args.extend(["-c".to_owned(), catalog.to_owned()]);
    }
    args.extend(tail.iter().map(|word| (*word).to_owned()));
    let output = codex.probe(&args, &what, MAX_CATALOG_BYTES).await?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr);
        let first = public_reason(&masked(said.trim().lines().next().unwrap_or_default()));
        return Err(not_effective(&format!(
            "`{what}` was refused by the binary ({first:?})"
        )));
    }
    String::from_utf8(output.stdout)
        .map_err(|_| not_effective(&format!("`{what}` did not answer UTF-8")))
}

/// The shortest run of token characters a quoted line keeps no longer.
const TOKEN_RUN: usize = 20;

/// `line` with every run of [`TOKEN_RUN`] or more token characters (ASCII
/// letters and digits, `_ + / = -`) replaced by `…`: what a binary prints
/// is quoted without a value that could be a key or a token.
fn masked(line: &str) -> String {
    fn flush(out: &mut String, run: &mut String) {
        if run.chars().count() >= TOKEN_RUN {
            out.push('…');
        } else {
            out.push_str(run);
        }
        run.clear();
    }
    let mut out = String::with_capacity(line.len());
    let mut run = String::new();
    for c in line.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '/' | '=' | '-') {
            run.push(c);
        } else {
            flush(&mut out, &mut run);
            out.push(c);
        }
    }
    flush(&mut out, &mut run);
    out
}

/// How many entries a refusal names before it counts the rest.
const NAMED: usize = 4;

/// The catalog `rendered` with the tool settings of every model neutral,
/// and the models it lists. Everything else in an entry is kept as the
/// binary wrote it. A rendering in which no model names one of the three
/// settings is refused: it is not the rendering the profile was measured
/// on, and a neutral reading of it afterwards would prove nothing.
pub(super) fn neutral(rendered: &str) -> Result<(Vec<u8>, Vec<String>), InferGradeError> {
    let mut catalog = parse(rendered, "the catalog the binary ships")?;
    unmeasured_keys(&mut catalog, "the catalog the binary ships")?;
    let mut slugs = Vec::new();
    let mut named_a_setting = false;
    for model in models_mut(&mut catalog)? {
        let entry = model.as_object_mut().ok_or_else(|| {
            unreadable("the catalog the binary ships", "a model is not an object")
        })?;
        let slug = entry
            .get("slug")
            .and_then(Value::as_str)
            .ok_or_else(|| unreadable("the catalog the binary ships", "a model has no slug"))?
            .to_owned();
        named_a_setting |= TOOL_SETTINGS
            .iter()
            .any(|setting| !is_neutral(entry.get(*setting)));
        entry.insert("tool_mode".to_owned(), Value::Null);
        entry.insert("apply_patch_tool_type".to_owned(), Value::Null);
        entry.insert(
            "experimental_supported_tools".to_owned(),
            Value::Array(Vec::new()),
        );
        slugs.push(slug);
    }
    if slugs.is_empty() {
        return Err(unreadable(
            "the catalog the binary ships",
            "it lists no model",
        ));
    }
    if !named_a_setting {
        return Err(unreadable(
            "the catalog the binary ships",
            "no model in it names a tool setting, so it is not the rendering this profile was \
             measured on",
        ));
    }
    let bytes = serde_json::to_vec(&catalog).map_err(|e| {
        unreadable(
            "the catalog the binary ships",
            &format!("it does not serialize: {e}"),
        )
    })?;
    Ok((bytes, slugs))
}

/// Judge the catalog in effect: it lists exactly the models that were
/// handed over, and no model keeps a tool setting. A catalog that was
/// refreshed, merged or ignored fails one of the two.
pub(super) fn judge(effective: &str, handed: &[String]) -> Result<(), InferGradeError> {
    let mut catalog = parse(effective, "the catalog in effect")?;
    unmeasured_keys(&mut catalog, "the catalog in effect")?;
    let mut seen = Vec::new();
    let mut live = Vec::new();
    for model in models_mut(&mut catalog)? {
        let slug = model
            .get("slug")
            .and_then(Value::as_str)
            .unwrap_or("<no slug>")
            .to_owned();
        for setting in TOOL_SETTINGS {
            if !is_neutral(model.get(setting)) {
                live.push(format!("{slug}.{setting}"));
            }
        }
        seen.push(slug);
    }
    if !live.is_empty() {
        return Err(not_effective(&format!(
            "the catalog in effect keeps {}",
            named(&live)
        )));
    }
    let mut wanted: Vec<&str> = handed.iter().map(String::as_str).collect();
    let mut found: Vec<&str> = seen.iter().map(String::as_str).collect();
    wanted.sort_unstable();
    found.sort_unstable();
    if wanted != found {
        let foreign: Vec<String> = found
            .iter()
            .filter(|slug| !wanted.contains(slug))
            .map(|slug| (*slug).to_owned())
            .collect();
        let detail = if foreign.is_empty() {
            format!(
                "it lists {} of the {} models handed over",
                found.len(),
                wanted.len()
            )
        } else {
            format!("it lists {} that was not handed over", named(&foreign))
        };
        return Err(not_effective(&format!(
            "the catalog in effect is not the one handed over: {detail}"
        )));
    }
    Ok(())
}

/// The `-c` value that points the seat at the catalog file: a TOML basic
/// string, which a JSON string is.
pub(super) fn config_arg(path: &Path) -> Result<String, InferGradeError> {
    let text = path.to_str().ok_or_else(|| {
        not_effective("the catalog file's path is not UTF-8, so it cannot be handed over")
    })?;
    Ok(format!(
        "model_catalog_json={}",
        Value::String(text.to_owned())
    ))
}

/// Refuse a catalog whose entries carry a key outside [`MEASURED_KEYS`],
/// naming the keys. An entry that is not an object is left to the reader
/// that needs its fields.
fn unmeasured_keys(catalog: &mut Value, what: &str) -> Result<(), InferGradeError> {
    let mut unmeasured: Vec<String> = Vec::new();
    for model in models_mut(catalog)?.iter() {
        let Some(entry) = model.as_object() else {
            continue;
        };
        for key in entry.keys() {
            if !MEASURED_KEYS.contains(&key.as_str()) && !unmeasured.contains(key) {
                unmeasured.push(key.clone());
            }
        }
    }
    if unmeasured.is_empty() {
        return Ok(());
    }
    unmeasured.sort_unstable();
    Err(not_effective(&format!(
        "{what} carries {}, which the profile of this minor was not measured with",
        named(&unmeasured)
    )))
}

/// Absent, null or an empty list: the three ways a setting says nothing.
fn is_neutral(setting: Option<&Value>) -> bool {
    match setting {
        None | Some(Value::Null) => true,
        Some(Value::Array(items)) => items.is_empty(),
        Some(_) => false,
    }
}

fn parse(rendered: &str, what: &str) -> Result<Value, InferGradeError> {
    serde_json::from_str(rendered).map_err(|_| unreadable(what, "it is not JSON"))
}

fn models_mut(catalog: &mut Value) -> Result<&mut Vec<Value>, InferGradeError> {
    catalog
        .get_mut("models")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| not_effective("the model catalog holds no `models` list"))
}

fn named(entries: &[String]) -> String {
    let shown = entries
        .iter()
        .take(NAMED)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    match entries.len().saturating_sub(NAMED) {
        0 => shown,
        more => format!("{shown} and {more} more"),
    }
}

fn unreadable(what: &str, why: &str) -> InferGradeError {
    not_effective(&format!("{what} cannot be read: {why}"))
}

fn not_effective(detail: &str) -> InferGradeError {
    refused(format!(
        "codex pre-execution empty-tools profile not effective: {detail}; no prompt is sent; \
         no provider fallback"
    ))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Two entries shaped like the ones 0.174.0 ships: one in code mode
    /// with extra tools, one with `apply_patch` alone.
    fn shipped() -> String {
        json!({"models": [
            {
                "slug": "gpt-a",
                "tool_mode": "code_mode_only",
                "apply_patch_tool_type": "freeform",
                "experimental_supported_tools": ["clock", "send_message_to_user_async"],
                "shell_type": "unified_exec",
                "use_responses_lite": true,
                "priority": 1,
            },
            {
                "slug": "gpt-b",
                "tool_mode": null,
                "apply_patch_tool_type": "freeform",
                "experimental_supported_tools": [],
                "shell_type": "unified_exec",
                "use_responses_lite": false,
                "priority": 2,
            },
        ]})
        .to_string()
    }

    fn handed() -> Vec<String> {
        vec!["gpt-a".to_owned(), "gpt-b".to_owned()]
    }

    #[test]
    fn every_tool_setting_is_made_neutral_and_nothing_else_moves() {
        let (bytes, slugs) = neutral(&shipped()).expect("the shipped catalog reads");
        assert_eq!(slugs, handed());
        let derived: Value = serde_json::from_slice(&bytes).expect("JSON");
        assert_eq!(
            derived,
            json!({"models": [
                {
                    "slug": "gpt-a",
                    "tool_mode": null,
                    "apply_patch_tool_type": null,
                    "experimental_supported_tools": [],
                    "shell_type": "unified_exec",
                    "use_responses_lite": true,
                    "priority": 1,
                },
                {
                    "slug": "gpt-b",
                    "tool_mode": null,
                    "apply_patch_tool_type": null,
                    "experimental_supported_tools": [],
                    "shell_type": "unified_exec",
                    "use_responses_lite": false,
                    "priority": 2,
                },
            ]})
        );
    }

    #[test]
    fn the_derived_catalog_passes_its_own_judge() {
        let (bytes, slugs) = neutral(&shipped()).expect("derive");
        let derived = String::from_utf8(bytes).expect("utf-8");
        judge(&derived, &slugs).expect("the catalog handed over is neutral");
    }

    /// A rendering that leaves a setting out says as little as one that
    /// writes it null: the CLI skips some null fields when it prints.
    #[test]
    fn a_setting_left_out_reads_neutral() {
        let effective = json!({"models": [{"slug": "gpt-a"}, {"slug": "gpt-b"}]}).to_string();
        judge(&effective, &handed()).expect("absent is neutral");
    }

    #[test]
    fn a_catalog_that_keeps_a_tool_setting_is_refused_by_name() {
        for (setting, value) in [
            ("tool_mode", json!("code_mode_only")),
            ("apply_patch_tool_type", json!("freeform")),
            ("experimental_supported_tools", json!(["clock"])),
            ("tool_mode", json!(true)),
        ] {
            let mut second = json!({"slug": "gpt-b"});
            second[setting] = value;
            let effective = json!({"models": [{"slug": "gpt-a"}, second]}).to_string();
            let refusal = judge(&effective, &handed())
                .expect_err("a live setting refuses")
                .to_string();
            assert!(
                refusal.contains(&format!("gpt-b.{setting}")),
                "{setting}: {refusal}"
            );
            assert!(refusal.contains("no prompt is sent"), "{refusal}");
        }
    }

    /// The shipped catalog itself is what the judge exists to refuse.
    #[test]
    fn the_shipped_catalog_is_refused_and_the_refusal_stays_short() {
        let many = json!({"models": (0..9).map(|n| json!({
            "slug": format!("gpt-{n}"),
            "tool_mode": "code_mode_only",
        })).collect::<Vec<_>>()})
        .to_string();
        let slugs: Vec<String> = (0..9).map(|n| format!("gpt-{n}")).collect();
        let refusal = judge(&many, &slugs).expect_err("refused").to_string();
        assert!(
            refusal.contains(
                "gpt-0.tool_mode, gpt-1.tool_mode, gpt-2.tool_mode, gpt-3.tool_mode and 5 more"
            ),
            "{refusal}"
        );
        let refusal = judge(&shipped(), &handed())
            .expect_err("refused")
            .to_string();
        assert!(refusal.contains("gpt-a.tool_mode"), "{refusal}");
    }

    /// A neutral catalog that is not the one handed over was refreshed or
    /// merged on the way: its models were never measured.
    #[test]
    fn a_neutral_catalog_with_other_models_is_refused() {
        let foreign =
            json!({"models": [{"slug": "gpt-a"}, {"slug": "gpt-b"}, {"slug": "gpt-new"}]})
                .to_string();
        let refusal = judge(&foreign, &handed()).expect_err("refused").to_string();
        assert!(
            refusal.contains("it lists gpt-new that was not handed over"),
            "{refusal}"
        );
        let fewer = json!({"models": [{"slug": "gpt-a"}]}).to_string();
        let refusal = judge(&fewer, &handed()).expect_err("refused").to_string();
        assert!(
            refusal.contains("it lists 1 of the 2 models handed over"),
            "{refusal}"
        );
    }

    #[test]
    fn a_rendering_that_is_not_a_catalog_is_refused() {
        for (rendered, why) in [
            ("not json", "it is not JSON"),
            ("[]", "no `models` list"),
            (r#"{"models": {}}"#, "no `models` list"),
            (r#"{"models": []}"#, "it lists no model"),
            (r#"{"models": [3]}"#, "a model is not an object"),
            (
                r#"{"models": [{"display_name": "x"}]}"#,
                "a model has no slug",
            ),
        ] {
            let refusal = neutral(rendered).expect_err(rendered).to_string();
            assert!(refusal.contains(why), "{rendered}: {refusal}");
            assert!(refusal.contains("no prompt is sent"), "{refusal}");
        }
        let refusal = judge("not json", &handed())
            .expect_err("refused")
            .to_string();
        assert!(
            refusal.contains("the catalog in effect cannot be read"),
            "{refusal}"
        );
        let refusal = judge(r#"{"models": []}"#, &handed())
            .expect_err("an empty catalog is not the one handed over")
            .to_string();
        assert!(
            refusal.contains("it lists 0 of the 2 models handed over"),
            "{refusal}"
        );
    }

    /// A shipped rendering in which no model names one of the settings is
    /// not the one the profile was measured on: neutral before and neutral
    /// after, the reading back would prove nothing.
    #[test]
    fn a_shipped_catalog_that_names_no_tool_setting_is_refused() {
        for rendered in [
            json!({"models": [{"slug": "gpt-a"}, {"slug": "gpt-b"}]}),
            json!({"models": [{
                "slug": "gpt-a",
                "tool_mode": null,
                "apply_patch_tool_type": null,
                "experimental_supported_tools": [],
            }]}),
        ] {
            let refusal = neutral(&rendered.to_string())
                .expect_err("no setting named")
                .to_string();
            assert!(
                refusal.contains("no model in it names a tool setting"),
                "{rendered}: {refusal}"
            );
            assert!(refusal.contains("no prompt is sent"), "{refusal}");
        }
    }

    /// A key the measured catalog did not carry refuses, in the catalog
    /// shipped as in the catalog in effect, by name and before anything
    /// else of the entry is judged.
    #[test]
    fn an_entry_key_the_profile_was_not_measured_with_is_refused() {
        let shipped = json!({"models": [
            {"slug": "gpt-a", "tool_mode": "code_mode_only", "web_tool_type": "hosted"},
            {"slug": "gpt-b", "tools": {"mode": "code_mode_only"}, "web_tool_type": "hosted"},
        ]})
        .to_string();
        let refusal = neutral(&shipped).expect_err("unmeasured keys").to_string();
        assert!(
            refusal.contains(
                "the catalog the binary ships carries tools, web_tool_type, which the profile \
                 of this minor was not measured with"
            ),
            "{refusal}"
        );
        assert!(refusal.contains("no prompt is sent"), "{refusal}");
        let effective = json!({"models": [
            {"slug": "gpt-a"},
            {"slug": "gpt-b", "web_tool_type": null},
        ]})
        .to_string();
        let refusal = judge(&effective, &handed())
            .expect_err("unmeasured key in effect")
            .to_string();
        assert!(
            refusal.contains("the catalog in effect carries web_tool_type"),
            "{refusal}"
        );
    }

    /// Every key of the measured catalog is admitted, the tool settings
    /// among them.
    #[test]
    fn every_measured_key_is_admitted() {
        let entry: serde_json::Map<String, Value> = MEASURED_KEYS
            .iter()
            .map(|key| ((*key).to_owned(), Value::Null))
            .chain([
                ("slug".to_owned(), json!("gpt-a")),
                ("tool_mode".to_owned(), json!("x")),
            ])
            .collect();
        let rendered = json!({"models": [entry]}).to_string();
        let (bytes, slugs) = neutral(&rendered).expect("measured keys only");
        assert_eq!(slugs, ["gpt-a"]);
        judge(&String::from_utf8(bytes).expect("utf-8"), &slugs).expect("neutral");
    }

    /// A quoted line keeps its words and loses every run that could be a
    /// key or a token; a run one character short of the bound stays.
    #[test]
    fn a_quoted_line_keeps_no_token_like_run() {
        assert_eq!(
            masked(
                "error: auth failed for sk-abcdefghijklmnopqrstuvwx with \
                 dGhpcyBpcyBhIGxvbmcgYmFzZTY0IHN0cmluZw== (abcdefghijklmnopqrs)"
            ),
            "error: auth failed for … with … (abcdefghijklmnopqrs)"
        );
        assert_eq!(
            public_reason(&masked("unrecognized subcommand 'models'")),
            "unrecognized subcommand 'models'"
        );
        assert_eq!(masked(""), "");
    }

    #[test]
    fn only_a_model_that_was_handed_over_is_listed() {
        let handed = Handed {
            arg: String::new(),
            slugs: handed(),
        };
        assert!(handed.lists("gpt-a") && handed.lists("gpt-b"));
        for other in ["gpt-c", "GPT-A", "gpt-a ", ""] {
            assert!(!handed.lists(other), "{other:?}");
        }
    }

    #[test]
    fn the_config_value_is_a_quoted_string_whatever_the_path_holds() {
        assert_eq!(
            config_arg(Path::new("/tmp/nika/catalog.json")).expect("utf-8"),
            r#"model_catalog_json="/tmp/nika/catalog.json""#
        );
        assert_eq!(
            config_arg(Path::new(r#"/tmp/a "b"\c/catalog.json"#)).expect("utf-8"),
            r#"model_catalog_json="/tmp/a \"b\"\\c/catalog.json""#
        );
    }
}
