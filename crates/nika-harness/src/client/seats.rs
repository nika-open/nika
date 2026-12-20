// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! Pure ACP model and mode projections: the selectors, the rule that keeps a legacy model
//! list from an option-only session (`legacy_list`) and the refusal of a model nothing
//! offers (`no_such_model`).
use nika_kernel::ai::harness::HarnessError;
use nika_types::access::HarnessBoundary;
use serde_json::Value;

use crate::authoring::acp::Profile;

/// The `category: "model"` config option, when advertised.
pub(super) fn model_option(config_options: Option<&Value>) -> Option<&Value> {
    config_options?
        .as_array()?
        .iter()
        .find(|o| o.get("category").and_then(Value::as_str) == Some("model"))
}

/// The model the session serves now: the option's current value, else the legacy list's.
pub(super) fn current_model(option: Option<&Value>, models: Option<&Value>) -> Option<String> {
    option
        .and_then(|o| o.get("currentValue"))
        .and_then(Value::as_str)
        .or_else(|| models?.get("currentModelId")?.as_str())
        .map(str::to_owned)
}

/// The model the caller wants: what follows the provider prefix, whole (`provider/name` keeps
/// `name`, `moonshot/kimi-code/k3.1-pro` keeps `kimi-code/k3.1-pro`, the id the Kimi Code seat
/// lists, #2454); `default` and an empty name leave the harness's own choice.
pub(super) fn wanted(requested: Option<&str>) -> Option<String> {
    let requested = requested?.trim();
    let name = requested
        .split_once('/')
        .map_or(requested, |(_, name)| name)
        .trim();
    (!name.is_empty() && !name.eq_ignore_ascii_case("default")).then(|| name.to_owned())
}

fn same(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// A match by the exact requested id first, since a session may advertise the qualified
/// `provider/name` verbatim; then by the name `wanted` keeps once the provider prefix alone is
/// removed (a seat whose ids carry their own prefix, `kimi-code/k3.1-pro`, #2454); then by its
/// last segment, the compatibility mapping. Each is tried only when the one before found
/// nothing, and only an id or a name the peer offered matches: nothing is guessed.
pub(super) fn exact_first<T>(
    requested: Option<&str>,
    wanted: &str,
    find: impl Fn(&str) -> Option<T>,
) -> Option<T> {
    let last = wanted.rsplit('/').next().unwrap_or(wanted);
    let mut tried: Vec<&str> = Vec::new();
    for id in requested.map(str::trim).into_iter().chain([wanted, last]) {
        if id.is_empty() || tried.iter().any(|seen| same(seen, id)) {
            continue;
        }
        tried.push(id);
        if let Some(found) = find(id) {
            return Some(found);
        }
    }
    None
}

/// Match only a value or display name the live peer offered. Model identifiers
/// are opaque: a family substring cannot authorize dropping a requested suffix.
/// Exact config choices remain preferred by the caller; otherwise an exact
/// legacy choice can carry the complete request through `session/set_model`.
fn choose<'a>(
    choices: impl Iterator<Item = &'a Value> + Clone,
    value_key: &str,
    wanted: &str,
) -> Option<&'a Value> {
    choices
        .clone()
        .find(|c| {
            c.get(value_key)
                .and_then(Value::as_str)
                .is_some_and(|v| same(v, wanted))
        })
        .or_else(|| {
            choices.into_iter().find(|c| {
                c.get("name")
                    .and_then(Value::as_str)
                    .is_some_and(|name| same(name, wanted))
            })
        })
}

/// A select option's choices with its groups flattened (ACP lets `options` be either flat
/// values or `{group, name, options}` groups, never mixed), in advertised order.
pub(super) fn choices(option: &Value) -> Vec<&Value> {
    let Some(items) = option.get("options").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .flat_map(|item| match item.get("options").and_then(Value::as_array) {
            Some(group) if item.get("group").is_some() => group.iter().collect::<Vec<_>>(),
            _ => vec![item],
        })
        .collect()
}

/// Every advertised value of a select option, verbatim, groups flattened.
pub(super) fn choice_values(option: &Value) -> Vec<String> {
    choices(option)
        .into_iter()
        .filter_map(|c| c.get("value").and_then(Value::as_str).map(str::to_owned))
        .collect()
}

/// The (config id, value) that names the wanted model among the option's choices, by value
/// or by display name.
pub(super) fn offered_option(option: Option<&Value>, wanted: &str) -> Option<(String, Value)> {
    let option = option?;
    let id = option.get("id")?.as_str()?.to_owned();
    let choice = choose(choices(option).into_iter(), "value", wanted)?;
    Some((id, choice.get("value")?.clone()))
}

/// Whether a session selects a named model only through its model option
/// (`HarnessBoundary::models_through_option`, on any release): by the row of the adapter's
/// reported name, else by the seat of the audited profile the session was admitted under (a
/// conversation records no name).
pub(super) fn option_only(agent_name: Option<&str>, profile: Option<Profile>) -> bool {
    let by_name = agent_name.and_then(HarnessBoundary::for_agent);
    let by_profile = profile.and_then(|profile| HarnessBoundary::for_seat(profile.seat()));
    by_name
        .or(by_profile)
        .is_some_and(|row| row.models_through_option)
}

/// The legacy model list a requested model may be selected from: the session's own, except
/// on a session that selects models through the model option only ([`option_only`]), where
/// a model the option does not offer is not offered at all.
pub(super) fn legacy_list(option_only: bool, models: Option<&Value>) -> Option<&Value> {
    if option_only { None } else { models }
}

/// The legacy list's `modelId` that names the wanted model, by id or by display name.
pub(super) fn offered_model(models: Option<&Value>, wanted: &str) -> Option<String> {
    choose(
        models?.get("availableModels")?.as_array()?.iter(),
        "modelId",
        wanted,
    )?
    .get("modelId")?
    .as_str()
    .map(str::to_owned)
}

/// Every model value the agent offers, in advertised order: the model option's choices,
/// then the legacy list's ids.
pub(super) fn offered_values(option: Option<&Value>, models: Option<&Value>) -> Vec<String> {
    let mut names: Vec<String> = option.map(choice_values).unwrap_or_default();
    if let Some(list) = models
        .and_then(|m| m.get("availableModels"))
        .and_then(Value::as_array)
    {
        names.extend(
            list.iter()
                .filter_map(|m| m.get("modelId").and_then(Value::as_str).map(str::to_owned)),
        );
    }
    names
}

/// The models the agent offers, on one bounded line for a failed turn's reason: at most
/// [`crate::offer::MAX_OFFERED_VALUES`] values, each a short graphic-ASCII token
/// ([`crate::offer::token`]), comma-separated, the rest counted, as the session offer carries
/// them. Empty when the agent offers none.
pub(super) fn offered_line(option: Option<&Value>, models: Option<&Value>) -> String {
    let listed = offered_values(option, models);
    if listed.is_empty() {
        return String::new();
    }
    let (kept, cut) = crate::offer::bounded(listed);
    let (names, omitted) = crate::offer::tokens(&kept, cut);
    match (names.is_empty(), omitted) {
        (true, _) => format!("{omitted} not shown"),
        (false, 0) => names.join(", "),
        (false, _) => format!("{} (+{omitted} more)", names.join(", ")),
    }
}

/// Every model the agent offers, for the refusal's teaching line.
pub(super) fn offered_names(option: Option<&Value>, models: Option<&Value>) -> String {
    let names = offered_values(option, models);
    if names.is_empty() {
        "(it advertises no model choice; `default` is its own)".to_owned()
    } else {
        names.join(" · ")
    }
}

/// The refusal of a requested model that neither the model option nor a usable legacy list
/// (`legacy`, from [`legacy_list`]) names, before any prompt. `listed`: the session sent a
/// legacy list, which the refusal says was not used when `legacy` set it aside. `adapter`: the
/// name and release the adapter reported on `initialize`; when its seat was measured on a newer
/// release, the refusal names it and the command that installs it, since the list is the
/// adapter's own (`HarnessBoundary::newer_release_hint`).
pub(super) fn no_such_model(
    wanted: &str,
    (option, legacy): (Option<&Value>, Option<&Value>),
    listed: bool,
    (agent, release): (Option<&str>, Option<&str>),
) -> HarnessError {
    let unused = if listed && legacy.is_none() {
        "; this adapter selects a model only through its session model option, so its legacy \
         model list is not used"
    } else {
        ""
    };
    let newer = agent
        .and_then(|agent| HarnessBoundary::newer_release_hint(agent, release))
        .map(|hint| format!("; {hint}"))
        .unwrap_or_default();
    HarnessError::Selection {
        reason: format!(
            "the harness offers no model `{wanted}` — it offers: {} (name one of these on \
             `model:`, or `default` for the harness's own choice){unused}{newer}",
            offered_names(option, legacy)
        ),
        selection: None,
    }
}

/// How a mode is set: the v1 config option when advertised, else the deprecated method.
pub(super) enum ModeDoor {
    Config { config_id: String, value: Value },
    Mode { mode_id: String },
}

/// Whether an advertised mode fits the intent (`read-only` → a plan / read-only mode).
fn fits(intent: &str, id: &str, name: &str) -> bool {
    let id = id.to_ascii_lowercase();
    let name = name.to_ascii_lowercase();
    match intent {
        "read-only" => {
            id.ends_with("plan")
                || id.contains("read-only")
                || id.contains("read_only")
                || name.contains("plan")
                || name.contains("read only")
                || name.contains("read-only")
        }
        other => id == other.to_ascii_lowercase() || name == other.to_ascii_lowercase(),
    }
}

/// The door to the mode that fits the intent, if the agent advertises one.
pub(super) fn mode_door(session: &super::wire::NewSessionResult, intent: &str) -> Option<ModeDoor> {
    let by_option = session
        .config_options
        .as_ref()
        .and_then(Value::as_array)
        .and_then(|options| {
            options
                .iter()
                .find(|o| o.get("category").and_then(Value::as_str) == Some("mode"))
        })
        .and_then(|option| {
            let id = option.get("id")?.as_str()?.to_owned();
            let choice = option.get("options")?.as_array()?.iter().find(|c| {
                fits(
                    intent,
                    c.get("value").and_then(Value::as_str).unwrap_or(""),
                    c.get("name").and_then(Value::as_str).unwrap_or(""),
                )
            })?;
            Some(ModeDoor::Config {
                config_id: id,
                value: choice.get("value")?.clone(),
            })
        });
    if by_option.is_some() {
        return by_option;
    }
    session
        .modes
        .as_ref()
        .and_then(|m| m.get("availableModes"))
        .and_then(Value::as_array)
        .and_then(|modes| {
            modes.iter().find(|m| {
                fits(
                    intent,
                    m.get("id").and_then(Value::as_str).unwrap_or(""),
                    m.get("name").and_then(Value::as_str).unwrap_or(""),
                )
            })
        })
        .and_then(|m| {
            m.get("id")?.as_str().map(|id| ModeDoor::Mode {
                mode_id: id.to_owned(),
            })
        })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A failed turn names the offered models on one bounded line: an entry that is no short
    /// graphic-ASCII token (a line break, a terminal escape, a space, more than 160 bytes) is
    /// never shown, at most 64 are kept (the overlong one is set aside before the 64 are
    /// taken), and the rest are counted; an agent that offers none gets no line.
    #[test]
    fn the_offered_models_of_a_failed_turn_fit_one_bounded_line() {
        let mut values: Vec<String> = ["bad\nline", "\u{1b}[31mred", "two words"]
            .map(str::to_owned)
            .to_vec();
        values.push("x".repeat(161));
        values.extend((0..70).map(|n| format!("m{n}")));
        let options: Vec<Value> = (values.iter())
            .map(|value| json!({"value": value, "name": value}))
            .collect();
        let option = json!({"id": "model", "category": "model", "currentValue": "m0",
            "options": options});
        let shown: Vec<String> = (0..61).map(|n| format!("m{n}")).collect();
        assert_eq!(
            offered_line(Some(&option), None),
            format!("{} (+13 more)", shown.join(", "))
        );
        let hostile = json!({"id": "model", "category": "model",
            "options": [{"value": "a\u{7}b"}, {"value": "c d"}]});
        assert_eq!(offered_line(Some(&hostile), None), "2 not shown");
        assert_eq!(offered_line(None, None), "");
    }

    /// A session advertising the qualified id verbatim (as value and display name, or as a legacy
    /// `modelId`) is matched by the exact request before the provider prefix is dropped; a session
    /// offering only the bare name still matches through the compatibility mapping; and a near
    /// name is never taken for the requested one.
    #[test]
    fn the_exact_advertised_id_is_matched_before_the_provider_prefix_is_dropped() {
        let qualified = json!({"id": "model", "currentValue": "openai/gpt-5.4",
            "options": [{"value": "openai/gpt-5.4", "name": "openai/gpt-5.4"},
                        {"value": "openai/gpt-5.5", "name": "openai/gpt-5.5"}]});
        let requested = Some("openai/gpt-5.5");
        let wanted = wanted(requested).expect("a model is asked");
        assert_eq!(wanted, "gpt-5.5");
        let option = |name: &str| offered_option(Some(&qualified), name);
        assert_eq!(
            exact_first(requested, &wanted, option).map(|(_, value)| value),
            Some(json!("openai/gpt-5.5"))
        );
        assert_eq!(
            option(&wanted),
            None,
            "the stripped name alone finds nothing here"
        );
        let legacy = json!({"currentModelId": "openai/gpt-5.4",
            "availableModels": [{"modelId": "openai/gpt-5.5", "name": "openai/gpt-5.5"}]});
        let model = |name: &str| offered_model(Some(&legacy), name);
        assert_eq!(
            exact_first(requested, &wanted, model).as_deref(),
            Some("openai/gpt-5.5")
        );
        let bare = json!({"id": "model", "options": [{"value": "gpt-5.5", "name": "GPT-5.5"}]});
        let bare_option = |name: &str| offered_option(Some(&bare), name);
        assert_eq!(
            exact_first(requested, &wanted, bare_option).map(|(_, value)| value),
            Some(json!("gpt-5.5")),
            "the compatibility mapping still holds"
        );
        let near = json!({"id": "model", "options": [{"value": "openai/gpt-5.5-mini"}]});
        let near_option = |name: &str| offered_option(Some(&near), name);
        assert_eq!(
            exact_first(requested, &wanted, near_option),
            None,
            "no guess"
        );
    }

    /// #2454 · a seat whose ids carry their own prefix (Kimi Code lists `kimi-code/k3.1-pro`):
    /// each listed id is selected when named after the provider, as `nika doctor --seats` lists
    /// it; the id as written is tried first and the prefix is removed only when that fails; a
    /// bare name the seat does not list is never guessed into one it does.
    #[test]
    fn each_id_a_seat_lists_with_its_own_prefix_can_be_selected() {
        let ids = [
            "kimi-code/kimi-for-coding",
            "kimi-code/k3.1-pro-highspeed",
            "kimi-code/k3",
            "kimi-code/k3.1-pro",
        ];
        let options: Vec<Value> = (ids.iter())
            .map(|id| json!({"value": id, "name": id.to_uppercase()}))
            .collect();
        let kimi = json!({"id": "model", "category": "model", "currentValue": ids[1],
            "options": options});
        let pick = |requested: &str| {
            let wanted = wanted(Some(requested))?;
            exact_first(Some(requested), &wanted, |name| {
                offered_option(Some(&kimi), name)
            })
            .and_then(|(_, value)| value.as_str().map(str::to_owned))
        };
        for id in ids {
            assert_eq!(pick(&format!("moonshot/{id}")).as_deref(), Some(id), "{id}");
            assert_eq!(pick(id).as_deref(), Some(id), "as written: {id}");
        }
        assert_eq!(
            wanted(Some("moonshot/kimi-code/k3.1-pro")).as_deref(),
            Some("kimi-code/k3.1-pro")
        );
        assert_eq!(wanted(Some("moonshot/default")), None);
        assert_eq!(pick("moonshot/k3.1-pro"), None, "no prefix is guessed");
        assert_eq!(pick("moonshot/kimi-k3.1-pro"), None);
    }
}
