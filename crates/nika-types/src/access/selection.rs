// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The authored access selection — an `access:` block (route · protocol ·
//! fallback · service tier · profile) and a `reasoning.effort`, the run's or a
//! task's own — and the receipt of how one call carried it (requested · transmitted · configured · responder
//! attested or unknown). The requirement and the observation are separate
//! types, so a read-back is never mistaken for what the author asked.

use core::fmt;

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use alloc::vec::Vec;

use super::AccessClass;
use super::fallback::AccessAlternative;
use super::tier::{ServiceTier, ServiceTierEvidence};

/// `run.access.protocol` — HOW the engine talks to the route, apart from
/// WHICH route (`via`) and the model. `api`: a direct endpoint (a key · a
/// local server · the mock, on the same provider door); `acp`: an ACP
/// session with an agent application, whose adapter may launch its CLI.
/// A direct CLI one-shot is neither and never satisfies `acp`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
#[non_exhaustive]
pub enum AccessProtocol {
    /// A direct API endpoint.
    Api,
    /// An ACP session with an agent application.
    Acp,
}

impl AccessProtocol {
    /// Every protocol, in the order the teaching lines list them.
    pub const ALL: [Self; 2] = [Self::Api, Self::Acp];

    /// The `snake_case` wire form (the file's own word).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Api => "api",
            Self::Acp => "acp",
        }
    }

    /// The protocol an exact file word names; no other spelling is one.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.as_str() == word)
    }

    /// Whether a path class is reached over this protocol: `acp` only via
    /// an agent seat, `api` only via a key, local or mock path. OAuth has
    /// no adapter in this build, so neither claims it (fail closed).
    #[must_use]
    pub const fn admits(self, class: AccessClass) -> bool {
        match self {
            Self::Acp => matches!(class, AccessClass::Harness),
            Self::Api => matches!(
                class,
                AccessClass::Api | AccessClass::Local | AccessClass::Mock
            ),
        }
    }
}

impl fmt::Display for AccessProtocol {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// `run.access.fallback: none` — the word that keeps an explicit selection exact: a failure
/// refuses, never another route, protocol, model or effort. Omitted behaves as `none`. A list of
/// alternatives is the other form of the key ([`AccessRequirement::alternatives`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
#[non_exhaustive]
pub enum AccessFallback {
    /// No alternative, ever.
    None,
}

impl AccessFallback {
    /// The wire form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
        }
    }

    /// The fallback an exact file word names.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        (word == "none").then_some(Self::None)
    }
}

/// Where the file wrote a selection: the run's block, or a task's own, beside its `model:`
/// (spec 01 §A task's own route). It names the field in a refusal and nothing else: two sites
/// that ask the same thing share one identity and one receipt.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SelectionSite {
    /// `run.access` · `run.reasoning`: every model task that selects none of its own.
    #[default]
    Run,
    /// `infer.access` · `infer.reasoning`: that task alone.
    Infer,
    /// `agent.access` · `agent.reasoning`: that task alone.
    Agent,
}

impl SelectionSite {
    /// The block that holds the two keys, as a field path starts.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Run => "run",
            Self::Infer => "infer",
            Self::Agent => "agent",
        }
    }
}

impl fmt::Display for SelectionSite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The authored requirement — an `access:` block + a `reasoning.effort`, the
/// run's or a task's own, the file's words through resolution, dispatch,
/// receipts and resume. Never an observation (what a call sent and read back
/// is [`SelectionEvidence`]); the effort is the route's NATIVE value.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[non_exhaustive]
pub struct AccessRequirement {
    /// `run.access.via` — one route id (agent application or provider).
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub via: Option<alloc::string::String>,
    /// `run.access.protocol`.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub protocol: Option<AccessProtocol>,
    /// `run.access.fallback`, as authored (absent behaves as `none`).
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub fallback: Option<AccessFallback>,
    /// `run.reasoning.effort`, verbatim.
    #[cfg_attr(feature = "serde", serde(skip_serializing_if = "Option::is_none"))]
    pub effort: Option<alloc::string::String>,
    /// `run.access.service_tier`, as authored. Absent keeps the route's own
    /// default tier and leaves the identity and the receipt as they were.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub service_tier: Option<ServiceTier>,
    /// `run.access.profile`, verbatim: a named profile the selected agent application itself
    /// defines, run for the session in place of its default. Absent runs the application's
    /// default profile and leaves the identity and the receipt as they were. Declared with no
    /// `protocol`, it selects `acp` ([`Self::effective_protocol`]); the requirement still holds
    /// the author's words only.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub profile: Option<alloc::string::String>,
    /// Where the file wrote the `access:` block these keys come from. Names the field in a
    /// refusal; never recorded, never part of the identity.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub access_site: SelectionSite,
    /// Where the file wrote the `reasoning:` block the effort comes from, which may differ: a
    /// task that declares `reasoning:` alone keeps the run's route. Never recorded.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub effort_site: SelectionSite,
    /// `run.access.fallback` as a list: the alternatives that take this route's place, in
    /// order, when the route before served nothing (spec 01 §run · Declared alternatives).
    /// Empty when the file declares none, which leaves the identity and the receipt as they
    /// were.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Vec::is_empty")
    )]
    pub alternatives: Vec<AccessAlternative>,
    /// Which alternative of a list this requirement is, when it is one: its place among the
    /// alternatives, from `0`. Names the field in a refusal; never recorded.
    #[cfg_attr(feature = "serde", serde(skip))]
    pub alternative: Option<usize>,
}

impl AccessRequirement {
    /// An empty requirement (INV-019).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Where the file wrote each half of the selection.
    #[must_use]
    pub const fn written_in(mut self, access: SelectionSite, effort: SelectionSite) -> Self {
        self.access_site = access;
        self.effort_site = effort;
        self
    }

    /// The `access:` block as the file names it (`run.access` · `agent.access`).
    #[must_use]
    pub fn access_block(&self) -> alloc::string::String {
        alloc::format!("{}.access", self.access_site)
    }

    /// One key of the `access:` block as the file names it (`run.access.via`), inside its
    /// alternative when the requirement is one (`run.access.fallback[0].via`).
    #[must_use]
    pub fn access_field(&self, key: &str) -> alloc::string::String {
        match self.alternative {
            Some(at) => alloc::format!("{}.access.fallback[{at}].{key}", self.access_site),
            None => alloc::format!("{}.access.{key}", self.access_site),
        }
    }

    /// The effort as the file names it (`run.reasoning.effort`), inside its alternative when the
    /// requirement is one (`run.access.fallback[0].reasoning.effort`).
    #[must_use]
    pub fn effort_field(&self) -> alloc::string::String {
        match self.alternative {
            Some(at) => alloc::format!(
                "{}.access.fallback[{at}].reasoning.effort",
                self.access_site
            ),
            None => alloc::format!("{}.reasoning.effort", self.effort_site),
        }
    }

    /// The route id.
    #[must_use]
    pub fn with_via(mut self, via: Option<alloc::string::String>) -> Self {
        self.via = via;
        self
    }

    /// The protocol.
    #[must_use]
    pub const fn with_protocol(mut self, protocol: Option<AccessProtocol>) -> Self {
        self.protocol = protocol;
        self
    }

    /// The fallback, as authored.
    #[must_use]
    pub const fn with_fallback(mut self, fallback: Option<AccessFallback>) -> Self {
        self.fallback = fallback;
        self
    }

    /// The native reasoning effort.
    #[must_use]
    pub fn with_effort(mut self, effort: Option<alloc::string::String>) -> Self {
        self.effort = effort;
        self
    }

    /// The service tier, as authored.
    #[must_use]
    pub const fn with_service_tier(mut self, service_tier: Option<ServiceTier>) -> Self {
        self.service_tier = service_tier;
        self
    }

    /// The named profile, as authored.
    #[must_use]
    pub fn with_profile(mut self, profile: Option<alloc::string::String>) -> Self {
        self.profile = profile;
        self
    }

    /// The `fallback:` list, as authored.
    #[must_use]
    pub fn with_alternatives(mut self, alternatives: Vec<AccessAlternative>) -> Self {
        self.alternatives = alternatives;
        self
    }

    /// The route the alternative at `index` of this requirement's list asks
    /// ([`AccessAlternative::requirement`]), written in this requirement's `access:` block.
    #[must_use]
    pub fn alternative_route(&self, index: usize) -> Option<AccessRequirement> {
        (self.alternatives.get(index)).map(|alt| alt.requirement(self.access_site, index))
    }

    /// The protocol the run is held to: the declared one, else `acp` when a profile is declared
    /// (spec 01 §run · only an agent application reached over `acp` runs a named profile, so a
    /// profile with `protocol` omitted selects it), else none. Route resolution reads this; the
    /// receipt keeps [`Self::protocol`], the author's word.
    #[must_use]
    pub const fn effective_protocol(&self) -> Option<AccessProtocol> {
        match (self.protocol, &self.profile) {
            (Some(protocol), _) => Some(protocol),
            (None, Some(_)) => Some(AccessProtocol::Acp),
            (None, None) => None,
        }
    }

    /// Whether the requirement constrains the PATH (a route, a protocol, or a profile, which
    /// selects `acp`); an effort-only or tier-only requirement keeps today's resolution.
    #[must_use]
    pub const fn selects_path(&self) -> bool {
        self.via.is_some() || self.effective_protocol().is_some()
    }

    /// The behavior-bearing identity a resume key folds: route, protocol,
    /// service tier, profile and effort in a fixed order, absent dimensions
    /// omitted, so a requirement that declares no tier and no profile keeps
    /// the identity it had. A profile name is kebab-case, so it holds no `;`.
    /// The effort is the route's own free word and may hold a `;`, so it
    /// stays last: every part before it is a closed word or the `fallback:`
    /// list as one JSON array, which delimits itself, so no effort can spell
    /// another requirement's parts. `fallback: none` changes nothing a task
    /// produces; a list enters whole (spec 01 §run: a resume never reuses a
    /// result obtained under another list), and a file that declares none
    /// keeps the identity it had.
    #[must_use]
    pub fn identity(&self) -> alloc::string::String {
        let mut parts = alloc::vec::Vec::new();
        if let Some(via) = &self.via {
            parts.push(alloc::format!("via={via}"));
        }
        if let Some(protocol) = self.protocol {
            parts.push(alloc::format!("protocol={protocol}"));
        }
        if let Some(service_tier) = self.service_tier {
            parts.push(alloc::format!("service_tier={service_tier}"));
        }
        if let Some(profile) = &self.profile {
            parts.push(alloc::format!("profile={profile}"));
        }
        if !self.alternatives.is_empty() {
            parts.push(alloc::format!(
                "fallback={}",
                alternatives_identity(&self.alternatives)
            ));
        }
        if let Some(effort) = &self.effort {
            parts.push(alloc::format!("effort={effort}"));
        }
        parts.join(";")
    }

    /// The `access_requirement` receipt (absent fields omitted).
    #[cfg(feature = "serde")]
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_default()
    }
}

/// The `fallback:` list as one self-delimiting array: each alternative's words in a fixed order,
/// every free word (a model, an effort) quoted, so two lists share it only when they are equal.
fn alternatives_identity(alternatives: &[AccessAlternative]) -> alloc::string::String {
    let quoted = |word: &str| {
        let mut out = alloc::string::String::from("\"");
        for c in word.chars() {
            if matches!(c, '"' | '\\') {
                out.push('\\');
            }
            out.push(c);
        }
        out.push('"');
        out
    };
    let rows: Vec<alloc::string::String> = alternatives
        .iter()
        .map(|alt| {
            let fields = [
                Some(quoted(&alt.via)),
                alt.protocol.map(|p| quoted(p.as_str())),
                alt.service_tier.map(|t| quoted(t.as_str())),
                alt.profile.as_deref().map(quoted),
                alt.model.as_deref().map(quoted),
                alt.effort.as_deref().map(quoted),
            ];
            let cells: Vec<alloc::string::String> = fields
                .into_iter()
                .map(|cell| cell.unwrap_or_else(|| "null".into()))
                .collect();
            alloc::format!("[{}]", cells.join(","))
        })
        .collect();
    alloc::format!("[{}]", rows.join(","))
}

/// One dimension (model or effort) as one call carried it, the facts kept
/// apart; `None` is not applicable or not observed, never a copied fact.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[non_exhaustive]
pub struct SelectedValue {
    /// What the author or caller asked, verbatim.
    pub requested: Option<alloc::string::String>,
    /// The route's option or field it was sent through (ACP config id · API key).
    pub option: Option<alloc::string::String>,
    /// The exact value sent.
    pub transmitted: Option<alloc::string::String>,
    /// What the route reported current after the selection (ACP read-back).
    pub configured: Option<alloc::string::String>,
    /// How `configured` was learned (`session_config` ·
    /// `confirmed_selection` · `accepted_request`).
    pub configured_source: Option<alloc::string::String>,
}

impl SelectedValue {
    /// Nothing asked, sent or read (INV-019).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The requested value.
    #[must_use]
    pub fn requested(mut self, value: Option<alloc::string::String>) -> Self {
        self.requested = value;
        self
    }

    /// The option id and the exact value sent through it.
    #[must_use]
    pub fn transmitted(
        mut self,
        option: Option<alloc::string::String>,
        value: Option<alloc::string::String>,
    ) -> Self {
        self.option = option;
        self.transmitted = value;
        self
    }

    /// The read-back value and how it was learned.
    #[must_use]
    pub fn configured(
        mut self,
        value: Option<alloc::string::String>,
        source: Option<alloc::string::String>,
    ) -> Self {
        self.configured = value;
        self.configured_source = source;
        self
    }

    #[cfg(feature = "serde")]
    fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_default()
    }
}

/// What ONE call's selection became (the `access_selection` receipt): the
/// protocol travelled, model and effort facts, responder attested or unknown.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[non_exhaustive]
pub struct SelectionEvidence {
    /// The protocol the call travelled; `None` for a direct CLI one-shot.
    pub protocol: Option<AccessProtocol>,
    /// The model dimension.
    pub model: SelectedValue,
    /// The reasoning-effort dimension.
    pub effort: SelectedValue,
    /// The responder as the route named it in its answer; `None` is unknown
    /// (ACP names none), never the requested or configured model.
    pub responder: Option<alloc::string::String>,
    /// Where `responder` came from (`api_response` · `cli_reported`).
    pub responder_source: Option<alloc::string::String>,
    /// What the route moved mid-call (`model=<v>` · `effort=<v>` ·
    /// `service_tier=<v>`, in order).
    pub changed_mid_turn: alloc::vec::Vec<alloc::string::String>,
    /// The service-tier dimension, `Some` only when the file declared a
    /// tier: a call that asked for none records none, so its receipt keeps
    /// the shape it always had.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub service_tier: Option<ServiceTierEvidence>,
    /// The named-profile dimension, `Some` only when the file named a profile: the name
    /// requested, the route's own control it travelled through (a launch option or a session
    /// method), the name sent and the name the session reported, with how it was learned. A
    /// session that reports no profile leaves `configured` absent: the profile stays requested,
    /// never confirmed. A call that named none records none.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub profile: Option<SelectedValue>,
}

impl SelectionEvidence {
    /// The schema the receipt names.
    pub const SCHEMA: &'static str = "nika/access-selection@1";

    /// Evidence for a call over `protocol` (INV-019).
    #[must_use]
    pub fn new(protocol: Option<AccessProtocol>) -> Self {
        Self {
            protocol,
            ..Self::default()
        }
    }

    /// The model dimension.
    #[must_use]
    pub fn with_model(mut self, model: SelectedValue) -> Self {
        self.model = model;
        self
    }

    /// The effort dimension.
    #[must_use]
    pub fn with_effort(mut self, effort: SelectedValue) -> Self {
        self.effort = effort;
        self
    }

    /// The responder the route named, and where it came from.
    #[must_use]
    pub fn with_responder(
        mut self,
        model: Option<alloc::string::String>,
        source: &'static str,
    ) -> Self {
        self.responder_source = model.as_ref().map(|_| source.into());
        self.responder = model;
        self
    }

    /// Record what the route moved mid-call.
    #[must_use]
    pub fn with_changes(mut self, changes: alloc::vec::Vec<alloc::string::String>) -> Self {
        self.changed_mid_turn = changes;
        self
    }

    /// The service-tier dimension of a call whose file declared a tier
    /// (`None` for every other call: nothing is recorded).
    #[must_use]
    pub fn with_service_tier(mut self, service_tier: Option<ServiceTierEvidence>) -> Self {
        self.service_tier = service_tier;
        self
    }

    /// The named-profile dimension of a call whose file named a profile (`None` for every
    /// other call: nothing is recorded).
    #[must_use]
    pub fn with_profile(mut self, profile: Option<SelectedValue>) -> Self {
        self.profile = profile;
        self
    }

    /// The receipt (`responder.evidence` is `unknown` when absent;
    /// `changed_mid_turn` rides only when the route moved something,
    /// `service_tier` only when the file declared a tier, and `profile` only
    /// when it named a profile).
    #[cfg(feature = "serde")]
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        let mut row = serde_json::json!({
            "schema": Self::SCHEMA,
            "protocol": self.protocol.map(AccessProtocol::as_str),
            "model": self.model.to_json(),
            "effort": self.effort.to_json(),
            "responder": {
                "model": self.responder,
                "evidence": self.responder_source.as_deref().unwrap_or("unknown"),
            },
        });
        if let Some(object) = row.as_object_mut() {
            if !self.changed_mid_turn.is_empty() {
                object.insert(
                    "changed_mid_turn".into(),
                    serde_json::json!(self.changed_mid_turn),
                );
            }
            if let Some(service_tier) = &self.service_tier {
                object.insert("service_tier".into(), service_tier.to_json());
            }
            if let Some(profile) = &self.profile {
                object.insert("profile".into(), profile.to_json());
            }
        }
        row
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_protocol_vocabulary_is_closed_and_admits_by_class() {
        assert_eq!(AccessProtocol::parse("acp"), Some(AccessProtocol::Acp));
        assert_eq!(AccessProtocol::parse("api"), Some(AccessProtocol::Api));
        for word in ["ACP", "cli", "native", ""] {
            assert_eq!(AccessProtocol::parse(word), None, "{word}");
        }
        assert!(AccessProtocol::Acp.admits(AccessClass::Harness));
        assert!(!AccessProtocol::Acp.admits(AccessClass::Api));
        for class in [AccessClass::Api, AccessClass::Local, AccessClass::Mock] {
            assert!(AccessProtocol::Api.admits(class), "{class}");
        }
        assert!(!AccessProtocol::Api.admits(AccessClass::Harness));
        assert!(!AccessProtocol::Api.admits(AccessClass::Oauth));
        assert!(!AccessProtocol::Acp.admits(AccessClass::Oauth));
        assert_eq!(AccessFallback::parse("none"), Some(AccessFallback::None));
        assert_eq!(AccessFallback::parse("api"), None);
    }

    /// The fallback's wire form is the word the file writes, and it reads
    /// back to the same fallback.
    #[test]
    fn the_fallback_wire_form_is_the_file_word_and_reads_back() {
        assert_eq!(AccessFallback::None.as_str(), "none");
        assert_eq!(
            AccessFallback::parse(AccessFallback::None.as_str()),
            Some(AccessFallback::None)
        );
    }

    /// A route alone or a protocol alone constrains the path; neither, the
    /// resolution stays today's.
    #[test]
    fn a_route_alone_or_a_protocol_alone_selects_the_path() {
        let route_only = AccessRequirement::new().with_via(Some("codex".into()));
        assert!(route_only.selects_path());
        let protocol_only = AccessRequirement::new().with_protocol(Some(AccessProtocol::Api));
        assert!(protocol_only.selects_path());
        assert!(!AccessRequirement::new().selects_path());
    }

    #[test]
    fn the_requirement_keeps_a_stable_identity_without_its_fallback() {
        let req = AccessRequirement::new()
            .with_via(Some("codex".into()))
            .with_protocol(Some(AccessProtocol::Acp))
            .with_fallback(Some(AccessFallback::None))
            .with_effort(Some("ultra".into()));
        assert!(req.selects_path());
        assert_eq!(req.identity(), "via=codex;protocol=acp;effort=ultra");
        assert!(
            !AccessRequirement::new()
                .with_effort(Some("high".into()))
                .selects_path()
        );
    }

    /// An alternative asks its own route, never the declared one, and knows its place in the
    /// list; a place past the end asks nothing.
    #[test]
    fn an_alternative_route_is_the_one_written_at_its_place() {
        let declared = AccessRequirement::new()
            .with_via(Some("codex".into()))
            .written_in(SelectionSite::Infer, SelectionSite::Run)
            .with_alternatives(alloc::vec![
                AccessAlternative::new("claude-code").with_protocol(Some(AccessProtocol::Acp)),
                AccessAlternative::new("openrouter").with_protocol(Some(AccessProtocol::Api)),
            ]);
        let second = declared.alternative_route(1).expect("a second alternative");
        assert_eq!(second.via.as_deref(), Some("openrouter"));
        assert_eq!(second.protocol, Some(AccessProtocol::Api));
        assert_eq!(second.access_site, SelectionSite::Infer);
        assert_eq!(second.alternative, Some(1));
        assert_eq!(declared.alternative_route(2), None);
        assert_eq!(AccessRequirement::new().alternative_route(0), None);
    }

    #[cfg(feature = "serde")]
    #[test]
    fn the_requirement_receipt_names_only_the_authored_words() {
        let req = AccessRequirement::new()
            .with_via(Some("codex".into()))
            .with_protocol(Some(AccessProtocol::Acp))
            .with_fallback(Some(AccessFallback::None))
            .with_effort(Some("ultra".into()));
        assert_eq!(
            req.to_json(),
            serde_json::json!({"via":"codex","protocol":"acp","fallback":"none","effort":"ultra"})
        );
        let effort_only = AccessRequirement::new().with_effort(Some("high".into()));
        assert_eq!(effort_only.to_json(), serde_json::json!({"effort":"high"}));
    }

    /// A declared tier joins the identity last, and only when declared: every
    /// requirement written before the key existed keeps its exact identity.
    #[test]
    fn a_declared_tier_extends_the_identity_and_an_omitted_one_changes_nothing() {
        let base = AccessRequirement::new()
            .with_via(Some("codex".into()))
            .with_protocol(Some(AccessProtocol::Acp))
            .with_effort(Some("low".into()));
        assert_eq!(base.identity(), "via=codex;protocol=acp;effort=low");
        assert_eq!(
            base.clone().with_service_tier(None).identity(),
            "via=codex;protocol=acp;effort=low",
            "an omitted tier is not a part"
        );
        let fast = base.clone().with_service_tier(Some(ServiceTier::Fast));
        assert_eq!(
            fast.identity(),
            "via=codex;protocol=acp;service_tier=fast;effort=low"
        );
        let standard = base.with_service_tier(Some(ServiceTier::Standard));
        assert_eq!(
            standard.identity(),
            "via=codex;protocol=acp;service_tier=standard;effort=low"
        );
        assert_ne!(
            fast.identity(),
            standard.identity(),
            "the two words are two selections"
        );
        let alone = AccessRequirement::new().with_service_tier(Some(ServiceTier::Fast));
        assert_eq!(alone.identity(), "service_tier=fast");
        assert!(!alone.selects_path(), "a tier alone keeps today's route");
    }

    /// The effort is the route's free word and may hold a `;`. It closes the
    /// identity, so it cannot spell the tier part of another requirement.
    #[test]
    fn an_effort_cannot_spell_a_declared_tier() {
        let codex = || AccessRequirement::new().with_via(Some("codex".into()));
        let forged = codex().with_effort(Some("low;service_tier=fast".into()));
        let declared = codex()
            .with_effort(Some("low".into()))
            .with_service_tier(Some(ServiceTier::Fast));
        assert_eq!(forged.identity(), "via=codex;effort=low;service_tier=fast");
        assert_eq!(
            declared.identity(),
            "via=codex;service_tier=fast;effort=low"
        );
    }

    #[cfg(feature = "serde")]
    #[test]
    fn the_requirement_receipt_names_a_tier_only_when_declared() {
        let declared = AccessRequirement::new()
            .with_via(Some("codex".into()))
            .with_protocol(Some(AccessProtocol::Acp))
            .with_fallback(Some(AccessFallback::None))
            .with_effort(Some("low".into()))
            .with_service_tier(Some(ServiceTier::Fast));
        assert_eq!(
            declared.to_json(),
            serde_json::json!({"via":"codex","protocol":"acp","fallback":"none","effort":"low",
                "service_tier":"fast"})
        );
        // A receipt written before the key existed reads as no tier, and writes back unchanged.
        let old = serde_json::json!({"via":"codex","protocol":"acp","effort":"low"});
        let read: AccessRequirement = serde_json::from_value(old.clone()).expect("an old receipt");
        assert_eq!(read.service_tier, None);
        assert_eq!(read.to_json(), old);
    }

    #[cfg(feature = "serde")]
    #[test]
    fn the_call_receipt_carries_a_tier_record_only_for_a_declared_tier() {
        let plain = SelectionEvidence::new(Some(AccessProtocol::Acp));
        let mut keys: alloc::vec::Vec<_> = plain
            .to_json()
            .as_object()
            .expect("an object")
            .keys()
            .cloned()
            .collect();
        keys.sort();
        assert_eq!(
            keys,
            ["effort", "model", "protocol", "responder", "schema"],
            "no tier asked, no tier key"
        );
        let asked = plain.with_service_tier(Some(
            ServiceTierEvidence::new(ServiceTier::Fast)
                .offered(
                    Some("fast-mode".into()),
                    Some(vec!["on".into(), "off".into()]),
                )
                .transmitted(Some("on".into()))
                .configured(Some("on".into()), Some("confirmed_selection".into())),
        ));
        let json = asked.to_json();
        assert_eq!(
            json["schema"],
            SelectionEvidence::SCHEMA,
            "the name is kept"
        );
        assert_eq!(
            json["service_tier"],
            serde_json::json!({
                "requested": "fast",
                "option": "fast-mode",
                "offered": ["on", "off"],
                "transmitted": "on",
                "configured": "on",
                "configured_source": "confirmed_selection",
                "turn": {"value": null, "evidence": "unknown"},
                "effective": {"value": null, "evidence": "unknown"},
            })
        );
        // The existing dimensions are untouched by the new block.
        assert_eq!(
            json["effort"],
            serde_json::json!({"requested":null,"option":null,"transmitted":null,
                "configured":null,"configured_source":null})
        );
    }

    #[cfg(feature = "serde")]
    #[test]
    fn the_call_receipt_keeps_requested_sent_configured_and_responder_apart() {
        let acp = SelectionEvidence::new(Some(AccessProtocol::Acp)).with_effort(
            SelectedValue::new()
                .requested(Some("max".into()))
                .transmitted(Some("effort".into()), Some("max".into()))
                .configured(Some("max".into()), Some("confirmed_selection".into())),
        );
        let json = acp.to_json();
        assert_eq!(json["schema"], SelectionEvidence::SCHEMA);
        assert_eq!(json["protocol"], "acp");
        assert_eq!(
            json["effort"],
            serde_json::json!({"requested":"max","option":"effort","transmitted":"max",
                "configured":"max","configured_source":"confirmed_selection"})
        );
        assert_eq!(
            json["responder"],
            serde_json::json!({"model": null, "evidence": "unknown"})
        );
        assert!(
            json.get("changed_mid_turn").is_none(),
            "absent unless something moved"
        );
        let api = SelectionEvidence::new(Some(AccessProtocol::Api))
            .with_responder(Some("served-model".into()), "api_response")
            .with_changes(vec!["model=other".into()]);
        let json = api.to_json();
        assert_eq!(
            json["responder"],
            serde_json::json!({"model": "served-model", "evidence": "api_response"})
        );
        assert_eq!(json["changed_mid_turn"], serde_json::json!(["model=other"]));
        let unnamed = SelectionEvidence::new(None).with_responder(None, "api_response");
        assert_eq!(unnamed.to_json()["responder"]["evidence"], "unknown");
        // An absent fact stays a visible null, never omitted nor copied from another.
        let asked = SelectionEvidence::new(Some(AccessProtocol::Api))
            .with_model(SelectedValue::new().requested(Some("deepseek/deepseek-flash".into())));
        assert_eq!(
            asked.to_json()["model"],
            serde_json::json!({"requested":"deepseek/deepseek-flash","option":null,
                "transmitted":null,"configured":null,"configured_source":null})
        );
    }

    /// A declared profile joins the identity before the effort, and only when declared: a
    /// requirement that names none keeps the exact identity it had.
    #[test]
    fn a_declared_profile_extends_the_identity_and_an_omitted_one_changes_nothing() {
        let base = AccessRequirement::new()
            .with_via(Some("antigravity".into()))
            .with_protocol(Some(AccessProtocol::Acp))
            .with_effort(Some("low".into()));
        assert_eq!(base.identity(), "via=antigravity;protocol=acp;effort=low");
        assert_eq!(
            base.clone().with_profile(None).identity(),
            "via=antigravity;protocol=acp;effort=low",
            "an omitted profile is not a part"
        );
        let draw = base.clone().with_profile(Some("draw".into()));
        assert_eq!(
            draw.identity(),
            "via=antigravity;protocol=acp;profile=draw;effort=low"
        );
        let brief = base
            .with_service_tier(Some(ServiceTier::Fast))
            .with_profile(Some("brief".into()));
        assert_eq!(
            brief.identity(),
            "via=antigravity;protocol=acp;service_tier=fast;profile=brief;effort=low"
        );
        assert_ne!(
            draw.identity(),
            brief.identity(),
            "two names, two selections"
        );
        let forged = AccessRequirement::new()
            .with_via(Some("antigravity".into()))
            .with_effort(Some("low;profile=draw".into()));
        let named = AccessRequirement::new()
            .with_via(Some("antigravity".into()))
            .with_profile(Some("draw".into()))
            .with_effort(Some("low".into()));
        assert_ne!(
            forged.identity(),
            named.identity(),
            "an effort cannot spell a profile part"
        );
    }

    /// The site names the field in a refusal and enters nothing recorded: a task's own
    /// selection has the identity and the receipt the same words have under `run:`.
    #[test]
    fn the_site_names_the_field_and_never_enters_the_identity() {
        let run = AccessRequirement::new()
            .with_via(Some("codex".into()))
            .with_protocol(Some(AccessProtocol::Acp))
            .with_effort(Some("high".into()));
        assert_eq!(run.access_block(), "run.access");
        assert_eq!(run.access_field("via"), "run.access.via");
        assert_eq!(run.effort_field(), "run.reasoning.effort");
        let own = run
            .clone()
            .written_in(SelectionSite::Agent, SelectionSite::Agent);
        assert_eq!(own.access_field("profile"), "agent.access.profile");
        assert_eq!(own.effort_field(), "agent.reasoning.effort");
        assert_eq!(own.identity(), run.identity());
        let mixed = run
            .clone()
            .written_in(SelectionSite::Run, SelectionSite::Infer);
        assert_eq!(mixed.access_field("via"), "run.access.via");
        assert_eq!(mixed.effort_field(), "infer.reasoning.effort");
        #[cfg(feature = "serde")]
        assert_eq!(own.to_json(), run.to_json());
    }

    /// A profile alone selects `acp` for the route resolution, while the requirement keeps
    /// the author's words: the protocol stays unwritten.
    #[test]
    fn a_profile_alone_selects_acp_without_writing_the_protocol() {
        let alone = AccessRequirement::new().with_profile(Some("draw".into()));
        assert_eq!(alone.protocol, None, "the author wrote no protocol");
        assert_eq!(alone.effective_protocol(), Some(AccessProtocol::Acp));
        assert!(
            alone.selects_path(),
            "a profile selects acp, so it selects a path"
        );
        assert_eq!(alone.identity(), "profile=draw");
        let api = alone.clone().with_protocol(Some(AccessProtocol::Api));
        assert_eq!(
            api.effective_protocol(),
            Some(AccessProtocol::Api),
            "a declared protocol is never overridden (the parser refuses this pair)"
        );
        assert_eq!(AccessRequirement::new().effective_protocol(), None);
        assert_eq!(
            AccessRequirement::new()
                .with_effort(Some("high".into()))
                .effective_protocol(),
            None
        );
    }

    #[cfg(feature = "serde")]
    #[test]
    fn the_requirement_receipt_names_a_profile_only_when_declared() {
        let named = AccessRequirement::new()
            .with_via(Some("antigravity".into()))
            .with_profile(Some("draw".into()));
        assert_eq!(
            named.to_json(),
            serde_json::json!({"via":"antigravity","profile":"draw"}),
            "the author's words only: no protocol is added"
        );
        let read: AccessRequirement =
            serde_json::from_value(serde_json::json!({"via":"antigravity"})).expect("parses");
        assert_eq!(
            read.profile, None,
            "a record written before the key reads as none"
        );
    }

    #[cfg(feature = "serde")]
    #[test]
    fn the_call_receipt_carries_a_profile_record_only_for_a_named_profile() {
        let plain = SelectionEvidence::new(Some(AccessProtocol::Acp));
        assert!(
            plain.to_json().get("profile").is_none(),
            "no profile named, no key"
        );
        let launched = plain.with_profile(Some(
            SelectedValue::new()
                .requested(Some("draw".into()))
                .transmitted(Some("--agent".into()), Some("draw".into())),
        ));
        assert_eq!(
            launched.to_json()["profile"],
            serde_json::json!({"requested":"draw","option":"--agent","transmitted":"draw",
                "configured":null,"configured_source":null}),
            "a session that reports no profile leaves it requested, never confirmed"
        );
    }

    /// A call keeps the profile record it is given beside the dimensions it
    /// already carried, with or without the receipt's serde form; a call that
    /// named no profile keeps none.
    #[test]
    fn a_call_keeps_the_profile_record_it_is_given() {
        let record = SelectedValue::new()
            .requested(Some("draw".into()))
            .transmitted(Some("--agent".into()), Some("draw".into()));
        let launched =
            SelectionEvidence::new(Some(AccessProtocol::Acp)).with_profile(Some(record.clone()));
        assert_eq!(launched.profile, Some(record));
        assert_eq!(launched.protocol, Some(AccessProtocol::Acp));
        assert_eq!(
            SelectionEvidence::new(Some(AccessProtocol::Acp)).with_profile(None),
            SelectionEvidence::new(Some(AccessProtocol::Acp))
        );
    }
}
