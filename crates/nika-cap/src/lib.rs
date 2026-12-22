// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `nika-cap` — the declared capability boundary as pure data.
//!
//! The canonical home for the `permits:` block (spec `01-envelope.md`
//! §permits): a workflow's entire declared blast radius — filesystem, network,
//! shell, tools — as value types, plus the pure **fits** predicate over them
//! (`allows_exec` / `allows_program` / `allows_tool` / `allows_host` /
//! `allows_path`) and the **set-algebra** lattice (`union` / `intersect`).
//!
//! Layer **L0** — zero I/O, zero async. The static, lexical half of the
//! capability model: `nika check` reads it to flag escapes before a run; the
//! runtime (`nika-builtin`, `nika-http`) enforces the I/O-resolved half
//! (symlink + `..` canonicalization) separately. Both agree because the host
//! matcher is shared (`nika_types::net::host_glob_matches`).
//!
//! Extracted from `nika-schema` (the types were `nika_schema::types::permits`;
//! the fits predicate was private in its check module — `nika_check::permits_fit`
//! since the 2026-07-21 judgment split) so the
//! vocabulary lives in one dependency-light leaf that a future `nika-policy`
//! (or any capability-aware crate) can consume without pulling in the parser.

mod algebra;
mod effect;
mod effect_vocab;
pub mod env;
mod expr;
mod fetch_redirects;
mod fetch_response;
mod file_plumbing;
mod fit;
mod grammar;
mod grant_path;
mod harness_gate;
mod hash;
mod http_client;
mod integrity;
mod jq_bound;
mod jq_error;
mod jq_helper;
mod path_refusal;
mod permits;
mod seat_boundary;
mod shape;
pub mod sink;
mod state_folder;
mod subsume;
mod system_voice;
mod tool_whitelist;
mod trifecta;
mod witness;

// Public surface = the 4 capability types + their inherent methods (allows_* ·
// union · intersect · new) + the ONE lexical canonicalization (F-O1 PR-2 · the
// runtime re-gate's refusal messages print it). The glob matcher stays
// crate-internal: an L0 API is frozen forever — widening pub(crate)→pub later
// is additive, narrowing pub→pub(crate) would break. So the surface starts
// minimal (Gate-11 rust-pro + spn-nika L1).
// The fine-grained builtin effect table (boundary checking · inference) —
// extracted from nika-schema's permits_fit under the same 15k pressure as
// shape.rs; the coarse policy table (EffectClass) lives beside it.
pub use effect::{
    BuiltinEffect, PURE_INTERNAL_TOOLS, SlotPath, builtin_effect, builtin_egresses,
    chart_vl_sibling, glob_walk_root, is_pure_internal, is_pure_internal_call,
    is_pure_internal_call_proven, path_arguments, pure_internal_for_all_calls, read_slot_paths,
    required_fs_directions, secondary_read_slots, unbound_fs_args, write_slot_paths,
};
pub use env::{
    DANGEROUS_ENV_VARS, RUNNER_FLOOR_ENV_VARS, compose_child_env, is_dangerous_env_name,
};
// D-2026-08-11-N26 · the expression boundary — the natives every jq seam
// withholds, so « an expression sees only its input » is a property of the
// function set the compiler receives rather than a sentence in a document.
// NOT a permit route: `env` above governs a CHILD PROCESS, never an expression.
pub use expr::{
    JQ_CAPABILITY_POLICY, JQ_CLOCK_DEFS, JQ_ENGINE_NATIVES, JQ_RUN_START_VAR, JQ_STD_SHADOW_PROBES,
    JQ_STD_SHADOWS, JqCapability, JqCapabilityRule, JqClock, JqDisposition, JqSymbolKind,
    WITHHELD_JQ_NATIVES, WithheldNative, install_jq_definition, install_jq_native,
    is_withheld_jq_native, jq_capability_rule, withheld_jq_native, withheld_jq_policy_reason,
    withheld_jq_reason,
};
pub use file_plumbing::{
    FILE_PLUMBING_PROGRAMS, file_plumbing_computed_operand, file_plumbing_computed_shell,
    file_plumbing_host_escape, file_plumbing_host_escape_shell, file_plumbing_path_operands,
    file_plumbing_resolved_escape, file_plumbing_resolved_escape_shell, path_leaves_workspace,
    shell_expands,
};
pub use fit::{binds_proc, expand_home_grant, glob_admits, jail_prefix, lexically_normalize};
// The bound every jq seam checks before the program reaches jaq's recursive lexer and parser,
// and the refusal of the seam that stops an evaluation whose recursion spends its stack.
pub use jq_bound::{
    JqBound, JqEvalBound, MAX_JQ_PROGRAM_BYTES, MAX_JQ_PROGRAM_DEPTH, jq_program_bound,
};
// The bound every jq seam of a run keeps on the message of a runtime error, which quotes a value.
pub use jq_error::jq_error_within_bound;
// The error of a jq evaluation that got no answer from a helper process.
pub use jq_helper::JqNoAnswer;
// P3 B5 · the harness permission-bridge judge (the pure half — the
// wire facts' translation into the declared boundary's verdict).
pub use fetch_redirects::{
    FETCH_REDIRECTS_FIELDS, FetchRedirects, MAX_FETCH_REDIRECTS, fetch_redirects,
};
pub use fetch_response::{FETCH_RESPONSE_FIELDS, fetch_response_headers, fetch_response_statuses};
pub use grammar::{is_event_type, parse_go_duration, split_pattern_root};
// Where a file grant and a path really lead, a link on the way included, and the one sentence a
// file refusal says: read by the two enforcement arms and the check.
pub use grant_path::{
    FileGrants, Landing, Lineage, NamedPlace, PathLink, Standing, grant_spelling, landing,
    links_on, named_place, system_alias_expanded,
};
pub use harness_gate::{HarnessAskFacts, HarnessGate, judge_harness_ask};
pub use hash::{HashAlgorithm, HashContentEncoding, HashEncoding, base64_decode};
pub use http_client::HTTP_CLIENT_PROGRAMS;
pub use path_refusal::{PathRefusal, Remedy, undecided_path};
pub(crate) use seat_boundary::{admits_every_host, names_a_page_host};
pub use seat_boundary::{seat_alternatives, seat_preamble};
pub use sink::code_bearing_path_class;
pub use state_folder::{names_state_folder, own_state_entry, state_folder_admits};
// F-O1 PR-1 · the runtime integrity label (the Integ axis of RS-06's
// trifecta Value) + the shared untrusted-ingress source predicates
// (check≡run by construction).
pub use integrity::{
    Integrity, invoke_tool_is_ingress, tool_grant_admits_ingress, tool_grant_may_reach_mcp,
    whitelist_admits_ingress,
};
pub use permits::{ExecPermit, FsPermits, NetPermits, Permits, ToolGrant, glob_matches};
// W4 « the authority » (spec 10) — the effect vocabulary. The `policy:`
// block and its judge died with the 9-key envelope (2026-08-13); the
// three words below outlived it because the trifecta, the consent law,
// the approval tickets and the certificate all read them without ever
// reading a declaration.
pub use effect_vocab::{CertEffects, EffectClass, HUMAN_GATE_TOOL};
pub use shape::{CHART_KEYS, builtin_invoke_refusal, builtin_shape_findings};
pub use subsume::resolved_glob_contains;
pub use system_voice::{
    SYSTEM_VOICE_ESPEAK, SYSTEM_VOICE_SAY, starts_system_voice, system_voice_program,
};
// NEP-0002 · the lethal-trifecta judge (`NIKA-SEC-009`) — the pure
// leg-conjunction + path-dominance logic; the projection lives in
// `nika-schema::check::trifecta` (the PolicySubject / policy_violations split).
pub use trifecta::{
    TaintWitness, TrifectaMitigation, TrifectaSubject, TrifectaVerdict, TrifectaViolation,
    trifecta_verdict,
};
// The agent `tools:` whitelist matcher (spec 02): the runtime admits each
// agent tool call through it and the check reads what an agent can call
// through it, so both read one list the same way.
pub use tool_whitelist::ToolWhitelist;
// NEP-0007 · the permit-decision witness (descended from nika-runtime at
// the 15k wall · P3 B5 — the decision over a Permits boundary is
// capability-boundary data).
pub use witness::{PermitDecision, PermitWitness};
