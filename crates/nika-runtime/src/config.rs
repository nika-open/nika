// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Composer-owned execution knobs (spec §2) — split out of `lib.rs` under
//! the ADR-023 1,500-LOC ceiling (the sandbox-root field pushed the root
//! module over).

use std::num::NonZeroUsize;

#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct RuntimeConfig {
    /// Composer-declared approval attribution; informational, never authority.
    pub approval_operator: Option<String>,
    /// Per-wave in-flight cap (`for_each` has its own `max_parallel`).
    /// `None` = wave-width (every wave member in flight at once).
    pub wave_parallelism: Option<NonZeroUsize>,
    /// Seed for the retry full-jitter PRNG — pure splitmix64 over
    /// `(seed, task, attempt)` · replay-stable by construction.
    pub jitter_seed: u64,
    /// Operator run budget (`--max-cost-usd`) over METERED spend. Once
    /// crossed, the run stops admitting new work: in-flight tasks
    /// complete and count, unstarted ones cancel, the run fails with
    /// NIKA-1704. `None` = no budget (the default). Unmetered work
    /// (local · mock · unpriced) can never trip it — the budget bounds
    /// what the ledger can SEE, said loudly at the preflight.
    pub max_cost_usd: Option<f64>,
    /// Live admission account supplied by the host after a fresh cost decision.
    /// Production composition attaches this SAME account to infer and agent.
    /// Receipts may be persisted; this handle must never be reconstructed from them.
    pub inference_admission: Option<nika_providers::InferenceAdmission>,
    /// The root relative `permits:` globs anchor at for the exec sandbox's
    /// absolute grants (ADR-095 Layer 6 — the SAME root the builtin
    /// `FsBoundary` canonicalizes against, so check≡run≡jail cannot drift).
    /// `None` = the process cwd at dispatch time.
    pub sandbox_root: Option<std::path::PathBuf>,
    /// The OS command-sandbox backend the composer selected for this run
    /// (`seatbelt` · `landlock` · `noop` — the `CommandSandbox::backend`
    /// name). Journaled on `workflow_started` so the evidence pack reads
    /// the run's confinement mode from the journal itself; `None` = the
    /// composer did not say (older composers — the pack reports it as
    /// unrecorded, never guessed).
    pub sandbox_backend: Option<String>,
    /// The sandbox policy the composer judged under (`auto` · `require` ·
    /// `off` — #889 · the ONE knob). Journaled on `workflow_started` so
    /// the confinement mode reads WITH its posture; `None` = unrecorded
    /// (older composers), never guessed.
    pub sandbox_policy: Option<String>,
    /// True when this run's `exec:` children proceed UNCONFINED with
    /// `permits:` declared under `NIKA_SANDBOX=off` (#889) — the witnessed
    /// waiver: journaled on `workflow_started` so a sealed trace SHOWS the
    /// operator chose it. `false` in every other posture. The opening frame
    /// also attests it for a run with an installed MCP plane whose servers
    /// start unconfined, read from `sandbox_backend` + `sandbox_policy` (the
    /// prologue's own half, whatever the workflow names).
    pub sandbox_waived: bool,
    /// The fingerprint of the project root this run belongs to (blake3 of
    /// the canonical root path · [`project_root_fingerprint`]): stamped on
    /// the opening frame so a trace can only be resumed from the project
    /// that wrote it (#1367).
    pub project_root_fingerprint: Option<String>,
    /// The host's write-origins ledger: what this run's `nika:write` and
    /// `nika:edit` created or changed, originals kept aside, so a failed
    /// run's teardown moves only what the run created. `None` = nothing
    /// recorded (the teardown then moves nothing it cannot place).
    pub write_origins: Option<std::sync::Arc<nika_builtin::WriteOrigins>>,
    /// The engine's record of closed runs' writes into the project's state folders (spec 10
    /// §The state folder): the builtin plane serves a state folder read only the bytes it
    /// holds, refuses a resumed run's write there, and adds a closed run's write. `None` = no
    /// record, so no state folder read is judged by one (a run with no project root).
    pub state_record: Option<std::sync::Arc<nika_builtin::StateRecord>>,
    /// The project roots the engine keeps a state record for: the jail of every program the run
    /// launches leaves each one's state folder out (spec 10 §The state folder). Empty = only the
    /// run root's.
    pub state_roots: Vec<std::path::PathBuf>,
    /// Why the project roots the engine keeps a state record for could not be listed whole: the
    /// run then starts no program, since a root left out would be a state folder left in reach.
    pub state_roots_refused: Option<String>,
    /// The reads of a run under a standing consent record (spec 10, standing consent (b)):
    /// the builtin plane judges every read against them, a gate passes on the record only
    /// while they agree, and the run stops at its next wave boundary once a read after a gate
    /// found the world the record bound changed. In witness (a run a record may later be
    /// granted from), a difference only clears `reads_matched`, and every terminal frame says
    /// it with the writes that landed. `None` = no record holds this run and none
    /// may be granted from it.
    pub standing_world: Option<nika_builtin::StandingWorld>,
    /// What the opening frame says of the world at admission (a run or arm leg a record may be
    /// granted from). `None` = nothing said.
    pub standing_admission: Option<crate::approval::standing::StandingAdmission>,
    /// The host's bound on the provider calls in flight ACROSS its runs
    /// (a resident serving many jobs). Every round-trip this run's
    /// providers send takes one slot first. `None` = only the run's own
    /// fan-out bounds its calls (`nika run`). Children of the run share
    /// the same gate.
    pub provider_gate: Option<std::sync::Arc<dyn nika_providers::ProviderCallGate>>,
}

/// The ONE fingerprint of a project root — blake3 of its canonical path —
/// computed by the composition root when it stamps a run and by the resume
/// door when it judges a trace. A root that cannot be canonicalized has no
/// fingerprint (an older trace's case: no claim, no refusal).
#[must_use]
pub fn project_root_fingerprint(root: &std::path::Path) -> Option<String> {
    let canonical = std::fs::canonicalize(root).ok()?; // seam-bypass-ok: the root's identity, read once at composition — the same path the CLI canonicalizes to judge a resume (#1367); no effect, no clock, no entropy
    Some(
        blake3::hash(canonical.to_string_lossy().as_bytes())
            .to_hex()
            .to_string(),
    )
}

impl RuntimeConfig {
    /// Construct (INV-019 · `new()` on every `#[non_exhaustive]` struct).
    #[must_use]
    pub fn new(wave_parallelism: Option<NonZeroUsize>, jitter_seed: u64) -> Self {
        Self {
            approval_operator: None,
            wave_parallelism,
            jitter_seed,
            max_cost_usd: None,
            inference_admission: None,
            sandbox_root: None,
            sandbox_backend: None,
            sandbox_policy: None,
            sandbox_waived: false,
            project_root_fingerprint: None,
            write_origins: None,
            state_record: None,
            state_roots: Vec::new(),
            state_roots_refused: None,
            standing_world: None,
            standing_admission: None,
            provider_gate: None,
        }
    }

    /// Bound this run's provider calls by the host's shared gate (builder —
    /// `new()` stays stable).
    #[must_use]
    pub fn with_provider_gate(
        mut self,
        gate: std::sync::Arc<dyn nika_providers::ProviderCallGate>,
    ) -> Self {
        self.provider_gate = Some(gate);
        self
    }

    /// Hold the run to a standing consent record's reads, or witness them (builder).
    #[must_use]
    pub fn with_standing_world(mut self, world: nika_builtin::StandingWorld) -> Self {
        self.standing_world = Some(world);
        self
    }

    /// Say on the opening frame what the world was at admission (builder).
    #[must_use]
    pub fn with_standing_admission(
        mut self,
        admission: crate::approval::standing::StandingAdmission,
    ) -> Self {
        self.standing_admission = Some(admission);
        self
    }

    /// Leave the state folder of each of `roots` out of every jail the run starts (builder).
    #[must_use]
    pub fn with_state_roots(mut self, roots: Vec<std::path::PathBuf>) -> Self {
        self.state_roots = roots;
        self
    }

    /// The project roots the engine keeps a state record for could not be listed (builder): the
    /// run starts no program, for `why`.
    #[must_use]
    pub fn with_state_roots_refused(mut self, why: String) -> Self {
        self.state_roots_refused = Some(why);
        self
    }

    /// Judge the run's state folder reads and writes against the engine's record (builder).
    #[must_use]
    pub fn with_state_record(mut self, record: std::sync::Arc<nika_builtin::StateRecord>) -> Self {
        self.state_record = Some(record);
        self
    }

    /// Record the run's write origins in the host's ledger (builder —
    /// `new()` stays stable).
    #[must_use]
    pub fn with_write_origins(
        mut self,
        origins: std::sync::Arc<nika_builtin::WriteOrigins>,
    ) -> Self {
        self.write_origins = Some(origins);
        self
    }

    /// Attach approval attribution without reading process state during execution.
    #[must_use]
    pub fn with_approval_operator(mut self, operator: String) -> Self {
        self.approval_operator = Some(operator);
        self
    }

    /// Bind the run to `root` (the project the sandbox admits).
    #[must_use]
    pub fn with_project_root(mut self, root: &std::path::Path) -> Self {
        self.project_root_fingerprint = project_root_fingerprint(root);
        self
    }

    /// Attach an operator run budget (builder — `new()` stays stable).
    #[must_use]
    pub fn with_max_cost_usd(mut self, budget: Option<f64>) -> Self {
        self.max_cost_usd = budget;
        self
    }

    /// Bind a host-approved account to the independently observed candidate and invocation.
    /// # Errors
    /// Stale candidate/invocation or unavailable account.
    pub fn with_inference_admission(
        mut self,
        account: &nika_providers::InferenceAdmission,
        candidate: &str,
        invocation: &str,
    ) -> Result<Self, nika_kernel::ai::provider::ProviderError> {
        self.inference_admission = Some(account.for_scope(candidate, invocation)?);
        Ok(self)
    }

    /// Pin the sandbox grants root (builder — the composer sets the launch
    /// cwd so a `cd` mid-process never re-anchors a boundary).
    #[must_use]
    pub fn with_sandbox_root(mut self, root: std::path::PathBuf) -> Self {
        self.sandbox_root = Some(root);
        self
    }

    /// Record the OS sandbox backend name for the journal (builder — the
    /// composer names the `CommandSandbox::backend` it selected so the
    /// evidence pack reads the run's confinement mode from the journal).
    #[must_use]
    pub fn with_sandbox_backend(mut self, backend: &str) -> Self {
        self.sandbox_backend = Some(backend.to_owned());
        self
    }

    /// Record the sandbox policy the composer judged under (builder —
    /// #889 · the journal attests the posture beside the backend).
    #[must_use]
    pub fn with_sandbox_policy(mut self, policy: &str) -> Self {
        self.sandbox_policy = Some(policy.to_owned());
        self
    }

    /// Mark the witnessed waiver (builder — #889: true ONLY when the run
    /// proceeds unconfined with `permits:` declared under
    /// `NIKA_SANDBOX=off`; the sealed trace shows the choice).
    #[must_use]
    pub fn with_sandbox_waived(mut self, waived: bool) -> Self {
        self.sandbox_waived = waived;
        self
    }
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self::new(None, 0)
    }
}
