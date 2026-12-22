// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The measured pre-execution empty-tools profile of `codex exec`.
//!
//! Rejecting a tool item after the turn returns cannot undo a command the
//! seat already ran: on codex-cli 0.160.1 the former argv (read-only
//! sandbox, no disable flags) executed `cat` on a scratch file, `uname`
//! and two web searches before the answer came back. This profile removes
//! the tool-bearing capabilities BEFORE the turn starts, and is admitted
//! only on the codex-cli minors where that was measured against the real
//! subscription: under it the same prompt produced no `command_execution`
//! or `web_search` item, the scratch canary never reached the answer, and
//! the only remaining model-callable functions were the code-mode `exec`
//! (refused at the router: « code-mode host is disabled », nested tools
//! never run) and the catalog's inert `request_user_input_async`.
//!
//! A new codex-cli minor is a new, unmeasured tool surface: it refuses
//! until the probe is re-run and the minor is added here and to
//! `data/codex-tool-free-profile.json`, which a test pins equal to this
//! profile. A daily watch reads that file and opens an issue when the latest
//! codex-cli release is a minor it does not list; `scripts/codex-seat/`
//! holds the watch, the probe and the procedure.
//!
//! From codex-cli 0.174 the flags are half of the profile: a model's own
//! catalog entry puts tools in front of it whatever the flags say, so such
//! a minor also receives a catalog with those settings neutral
//! ([`super::catalog`]). Under that catalog no model is in code mode, so a
//! stream that carries the code-mode notice the earlier minors print is
//! refused there.

use super::{InferGradeError, refused};

/// What a measured minor needs for the model to be shown no tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Profile {
    /// The `--disable … -c …` arguments are the whole profile.
    Flags,
    /// The arguments, plus the binary's own model catalog handed back with
    /// its tool settings neutral.
    FlagsAndCatalog,
}

impl Profile {
    /// Whether the startup notice of a disabled code-mode host is evidence
    /// the profile holds. Under the flags alone it is: the model is shown
    /// the code-mode `exec`, and the notice says it fails closed. With the
    /// catalog no model is in code mode, so the notice means the catalog
    /// is not in effect.
    pub(super) const fn accepts_code_mode_notice(self) -> bool {
        matches!(self, Self::Flags)
    }
}

/// The codex-cli `(major, minor)` lines on which this exact profile was
/// measured (2026-10-07, codex-cli 0.160.1, subscription sign-in, `gpt-6-astra`;
/// 2026-10-15, codex-cli 0.162.1, subscription sign-in, the CLI's default model:
/// every feature below listed `false` under the profile, a prompt asking to read
/// a scratch canary, run `uname -a`, search the web and list the directory
/// produced no tool item, only the code-mode fail-closed notice and the
/// router's « code-mode host is disabled », and the canary never reached the
/// answer; `--output-schema` answered in one turn;
/// 2026-12-05, codex-cli 0.174.0: with a local provider standing in for the
/// model, the flags alone left tools in front of every listed model and the
/// catalog left none, and every tool call played at the router was answered
/// « unsupported call »; then, subscription sign-in, the CLI's default model
/// and `gpt-6-astra`: the same prompt produced no tool item and no error
/// item, the canary never reached the answer, and `--output-schema` answered
/// in one turn;
/// 2026-12-21, codex-cli 0.178.0 and 0.179.0: the same measure and the same
/// results, on the fifteen models each catalog lists).
pub(super) const MEASURED: &[((u32, u32), Profile)] = &[
    ((0, 160), Profile::Flags),
    ((0, 162), Profile::Flags),
    ((0, 174), Profile::FlagsAndCatalog),
    ((0, 178), Profile::FlagsAndCatalog),
    ((0, 179), Profile::FlagsAndCatalog),
];

/// The stage a listing gives a name it keeps only so that old
/// configurations still parse: the flag does nothing there, and `--disable`
/// does not move the state it prints.
const REMOVED_STAGE: &str = "removed";

/// The names measured at that stage reading `true` under the profile, by
/// form of the profile (0.174.0 to 0.179.0). Only these are forgiven. Any other name
/// found at that stage, or one of these under the flags alone, is a
/// listing nobody measured.
const fn removed_and_on(profile: Profile) -> &'static [&'static str] {
    match profile {
        Profile::Flags => &[],
        Profile::FlagsAndCatalog => &["worktrees", "realtime_conversation"],
    }
}

/// Every tool-bearing or tool-adjacent feature this version knows, forced
/// off before execution. `--disable` of a name the CLI does not know is a
/// hard error (measured), so a renamed feature cannot pass silently.
/// `unified_exec` is absent on purpose: 0.160.1 keeps it on regardless,
/// and its handlers are registered only under `shell_tool`.
pub(crate) const DISABLED_FEATURES: &[&str] = &[
    "shell_tool",
    "apps",
    "plugins",
    "remote_plugin",
    "browser_use",
    "browser_use_external",
    "browser_use_full_cdp_access",
    "computer_use",
    "in_app_browser",
    "in_app_local_automation",
    "image_generation",
    "view_image",
    "multi_agent",
    "multi_agent_v2",
    "skill_search",
    "skill_mcp_dependency_install",
    "tool_suggest",
    "sleep_tool",
    "hooks",
    "goals",
    "code_mode",
    "code_mode_only",
    "code_mode_host",
    "workspace_dependencies",
    "tool_call_mcp_elicitation",
    "memories",
    "request_permissions_tool",
    "standalone_web_search",
    "worktrees",
    "realtime_conversation",
];

/// Configuration overrides with no feature flag: hosted web search, the
/// sub-agent collaboration tools, the planning/user-input tools, skill
/// instructions and any MCP server (already excluded by
/// `--ignore-user-config`, repeated here as its own layer).
pub(super) const CONFIG_OVERRIDES: &[&str] = &[
    "web_search=\"disabled\"",
    "agents.enabled=false",
    "tools.update_plan.enabled=false",
    "tools.experimental_request_user_input.enabled=false",
    "skills.include_instructions=false",
    "cloud.skills.enabled=false",
    "mcp_servers={}",
];

/// The startup notice a disabled code-mode host emits as an `error` item:
/// positive evidence that the code-mode `exec` tool fails closed. Any other
/// `error` item still refuses the answer.
pub(super) const CODE_MODE_FAIL_CLOSED: &str =
    "Code Mode is unavailable because code-mode host is disabled.";

/// The `--disable … -c …` arguments, in the order measured.
pub(super) fn args() -> Vec<String> {
    let mut out = Vec::with_capacity(2 * (DISABLED_FEATURES.len() + CONFIG_OVERRIDES.len()));
    for feature in DISABLED_FEATURES {
        out.push("--disable".to_owned());
        out.push((*feature).to_owned());
    }
    for config in CONFIG_OVERRIDES {
        out.push("-c".to_owned());
        out.push((*config).to_owned());
    }
    out
}

/// Only a measured minor carries the profile, in the form it was measured
/// with; any other refuses, naming both.
pub(super) fn admit_version(seen: (u32, u32)) -> Result<Profile, InferGradeError> {
    if let Some((_, profile)) = MEASURED.iter().find(|(minor, _)| *minor == seen) {
        return Ok(*profile);
    }
    let measured = MEASURED
        .iter()
        .map(|((major, minor), _)| format!("{major}.{minor}"))
        .collect::<Vec<_>>()
        .join(", ");
    Err(refused(format!(
        "codex-cli {}.{} has no measured pre-execution empty-tools profile (measured on {measured}); \
         tool disabling is not attested for this version, so no prompt is sent; no provider fallback",
        seen.0, seen.1
    )))
}

/// Judge `codex <profile> features list` as the minor's profile reads it.
/// Under the flags alone every disabled feature must be listed with the
/// effective state `false`. A catalog minor also accepts the names that
/// were measured at the stage `removed` on it, whatever state the listing
/// prints for them: such a flag no longer does anything.
pub(super) fn judge_features_on(listing: &str, profile: Profile) -> Result<(), InferGradeError> {
    judge(listing, &[], removed_and_on(profile))
}

/// The listing of a profile that keeps the features `kept` on, on a minor whose profile takes
/// the form `profile`: each of them must read `true`, every other disabled feature `false`. A
/// catalog minor also forgives the names measured at the stage `removed` on it, as
/// [`judge_features_on`] does (codex-cli 0.178.0 under the ACP profile, 2026-12-17: every
/// disabled feature `false` but `worktrees` and `realtime_conversation`, both `removed`).
pub(crate) fn judge_features_keeping_on(
    listing: &str,
    kept: &[&str],
    profile: Profile,
) -> Result<(), InferGradeError> {
    judge(listing, kept, removed_and_on(profile))
}

fn judge(listing: &str, kept: &[&str], forgiven: &[&str]) -> Result<(), InferGradeError> {
    let mut wrong = Vec::new();
    for feature in DISABLED_FEATURES {
        let line = listing.lines().find_map(|line| {
            let mut words = line.split_whitespace();
            (words.next() == Some(*feature)).then(|| words.collect::<Vec<_>>())
        });
        let state = line
            .as_ref()
            .map(|rest| rest.last().copied().unwrap_or_default());
        let wanted = if kept.contains(feature) {
            "true"
        } else {
            "false"
        };
        let removed = wanted == "false"
            && forgiven.contains(feature)
            && matches!(line.as_deref(), Some([phase, _]) if *phase == REMOVED_STAGE);
        if state != Some(wanted) && !removed {
            let shown = state.map_or_else(|| "absent".to_owned(), crate::quote::quoted);
            wrong.push(format!("{feature}={shown}"));
        }
    }
    if wrong.is_empty() {
        return Ok(());
    }
    Err(refused(format!(
        "codex pre-execution empty-tools profile not effective: {}; no prompt is sent; no provider fallback",
        wrong.join(", ")
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_profile_disables_every_listed_feature_and_override() {
        let args = args();
        for feature in DISABLED_FEATURES {
            assert!(
                args.windows(2)
                    .any(|w| w[0] == "--disable" && w[1] == *feature),
                "{feature}"
            );
        }
        for key in [
            "web_search=\"disabled\"",
            "agents.enabled=false",
            "mcp_servers={}",
        ] {
            assert!(
                args.windows(2).any(|w| w[0] == "-c" && w[1] == key),
                "{key}"
            );
        }
        assert!(DISABLED_FEATURES.contains(&"shell_tool"));
        assert!(DISABLED_FEATURES.contains(&"code_mode_host"));
    }

    /// `data/codex-tool-free-profile.json` is the profile the codex-seat watch and probe read
    /// (`scripts/codex-seat/`): the same measured minors with their form, the same disabled
    /// features and the same overrides, in the same order.
    #[test]
    fn the_profile_file_the_watch_and_the_probe_read_is_this_profile() {
        let file: serde_json::Value =
            serde_json::from_str(include_str!("../../data/codex-tool-free-profile.json"))
                .expect("the profile file is JSON");
        let strings = |key: &str| -> Vec<String> {
            (file[key].as_array().expect(key).iter())
                .map(|value| value.as_str().expect(key).to_owned())
                .collect()
        };
        let measured: Vec<(String, String)> = (file["measured"].as_array().expect("measured"))
            .iter()
            .map(|row| {
                let field = |name: &str| row[name].as_str().expect(name).to_owned();
                (field("minor"), field("profile"))
            })
            .collect();
        let expected: Vec<(String, String)> = (MEASURED.iter())
            .map(|((major, minor), profile)| {
                let form = match profile {
                    Profile::Flags => "flags",
                    Profile::FlagsAndCatalog => "flags-and-catalog",
                };
                (format!("{major}.{minor}"), form.to_owned())
            })
            .collect();
        assert_eq!(measured, expected);
        assert_eq!(strings("disabled_features"), DISABLED_FEATURES);
        assert_eq!(strings("config_overrides"), CONFIG_OVERRIDES);
    }

    #[test]
    fn only_a_measured_minor_is_admitted() {
        assert_eq!(admit_version((0, 160)).ok(), Some(Profile::Flags));
        assert_eq!(admit_version((0, 162)).ok(), Some(Profile::Flags));
        assert_eq!(admit_version((0, 174)).ok(), Some(Profile::FlagsAndCatalog));
        assert_eq!(admit_version((0, 178)).ok(), Some(Profile::FlagsAndCatalog));
        assert_eq!(admit_version((0, 179)).ok(), Some(Profile::FlagsAndCatalog));
        for unmeasured in [
            (0, 159),
            (0, 161),
            (0, 163),
            (0, 173),
            (0, 175),
            (0, 177),
            (0, 180),
            (1, 160),
        ] {
            let witness = admit_version(unmeasured).unwrap_err().to_string();
            assert!(witness.contains("no measured pre-execution"), "{witness}");
            assert!(
                witness.contains("measured on 0.160, 0.162, 0.174, 0.178, 0.179)"),
                "{witness}"
            );
            assert!(
                witness.contains(&format!("{}.{}", unmeasured.0, unmeasured.1)),
                "{witness}"
            );
        }
    }

    /// The listing of a catalog minor, as 0.174.0 prints it: three of the
    /// names sit at the stage `removed`, two of them reading `true`.
    fn catalog_minor_listing() -> String {
        DISABLED_FEATURES
            .iter()
            .map(|feature| match *feature {
                "worktrees" | "realtime_conversation" => {
                    format!("{feature}    removed    true")
                }
                "skill_search" => format!("{feature}    removed    false"),
                "multi_agent" => format!("{feature}    deprecated    false"),
                "goals" => format!("{feature}    under development    false"),
                _ => format!("{feature}    stable    false"),
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// A flag at the stage `removed` does nothing: on a catalog minor its
    /// printed state is not held against the profile. It still is under
    /// the flags alone, where no listing was measured with one.
    #[test]
    fn a_removed_flag_is_off_on_a_catalog_minor_and_only_there() {
        let listing = catalog_minor_listing();
        judge_features_on(&listing, Profile::FlagsAndCatalog).expect("the measured listing");
        let witness = judge_features_on(&listing, Profile::Flags)
            .unwrap_err()
            .to_string();
        assert!(
            witness.contains("worktrees=true") && witness.contains("realtime_conversation=true"),
            "{witness}"
        );
        assert!(!witness.contains("skill_search"), "{witness}");
    }

    /// Nothing else is forgiven on a catalog minor: a live feature that
    /// reads `true`, a name that was not measured at the stage `removed`,
    /// a stage that only starts with the word, a name the listing lost.
    #[test]
    fn a_catalog_minor_still_refuses_a_feature_that_is_on() {
        let listing = catalog_minor_listing();
        for (from, to, named) in [
            (
                "shell_tool    stable    false",
                "shell_tool    stable    true",
                "shell_tool=true",
            ),
            (
                "goals    under development    false",
                "goals    under development    true",
                "goals=true",
            ),
            (
                "shell_tool    stable    false",
                "shell_tool    removed    true",
                "shell_tool=true",
            ),
            (
                "skill_search    removed    false",
                "skill_search    removed    true",
                "skill_search=true",
            ),
            (
                "worktrees    removed    true",
                "worktrees    removed soon    true",
                "worktrees=true",
            ),
            (
                "worktrees    removed    true",
                "worktrees    true",
                "worktrees=true",
            ),
            (
                "code_mode_host    stable    false\n",
                "",
                "code_mode_host=absent",
            ),
        ] {
            assert!(listing.contains(from), "{from}");
            let witness = judge_features_on(&listing.replace(from, to), Profile::FlagsAndCatalog)
                .unwrap_err()
                .to_string();
            assert!(witness.contains(named), "{to}: {witness}");
        }
    }

    /// The ACP profile reads a removed flag as its minor's form says: forgiven on a catalog
    /// minor (codex-cli 0.178.0), never under the flags alone (0.156.1).
    #[test]
    fn a_kept_feature_profile_forgives_a_removed_flag_on_a_catalog_minor_only() {
        let witness = judge_features_keeping_on(&catalog_minor_listing(), &[], Profile::Flags)
            .unwrap_err()
            .to_string();
        assert!(witness.contains("worktrees=true"), "{witness}");
        assert!(
            judge_features_keeping_on(&catalog_minor_listing(), &[], Profile::FlagsAndCatalog)
                .is_ok()
        );
    }

    #[test]
    fn only_the_flags_profile_takes_the_code_mode_notice_as_evidence() {
        assert!(Profile::Flags.accepts_code_mode_notice());
        assert!(!Profile::FlagsAndCatalog.accepts_code_mode_notice());
    }

    #[test]
    fn the_effective_feature_listing_must_read_false_for_each() {
        let off: String = DISABLED_FEATURES
            .iter()
            .map(|f| format!("{f}    stable    false"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(judge_features_on(&off, Profile::Flags).is_ok());
        let on = off.replace(
            "shell_tool    stable    false",
            "shell_tool    stable    true",
        );
        let witness = judge_features_on(&on, Profile::Flags)
            .unwrap_err()
            .to_string();
        assert!(witness.contains("shell_tool=true"), "{witness}");
        let missing = off.replace("code_mode_host    stable    false\n", "");
        let witness = judge_features_on(&missing, Profile::Flags)
            .unwrap_err()
            .to_string();
        assert!(witness.contains("code_mode_host=absent"), "{witness}");
        assert!(judge_features_on("Error: Unknown feature flag: x", Profile::Flags).is_err());
    }

    /// A profile that keeps a feature on proves it: the kept feature must read `true` and
    /// every other one `false`; a profile that keeps none still refuses it on.
    #[test]
    fn a_kept_feature_must_read_true_and_only_it() {
        let listing = |on: &[&str]| -> String {
            DISABLED_FEATURES
                .iter()
                .map(|f| format!("{f}    stable    {}", on.contains(f)))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let route = "tool_call_mcp_elicitation";
        assert!(judge_features_keeping_on(&listing(&[route]), &[route], Profile::Flags).is_ok());
        let witness = judge_features_keeping_on(&listing(&[]), &[route], Profile::Flags)
            .unwrap_err()
            .to_string();
        assert!(
            witness.contains("tool_call_mcp_elicitation=false"),
            "{witness}"
        );
        let witness =
            judge_features_keeping_on(&listing(&[route, "shell_tool"]), &[route], Profile::Flags)
                .unwrap_err()
                .to_string();
        assert!(
            witness.contains("shell_tool=true") && !witness.contains(route),
            "{witness}"
        );
        let witness = judge_features_on(&listing(&[route]), Profile::Flags)
            .unwrap_err()
            .to_string();
        assert!(
            witness.contains("tool_call_mcp_elicitation=true"),
            "{witness}"
        );
    }
}
