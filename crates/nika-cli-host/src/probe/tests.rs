// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use super::*;

#[allow(clippy::disallowed_methods)]
fn temp_dir(name: &str) -> PathBuf {
    let base = std::env::var_os("CARGO_TARGET_TMPDIR").map_or_else(
        || {
            std::env::current_dir()
                .expect("current dir")
                .join("target")
                .join("tmp")
        },
        PathBuf::from,
    );
    let dir = base.join(format!("nika-probe-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

#[test]
fn manifest_version_reads_the_one_field() {
    let dir = temp_dir("manifest");
    let path = dir.join("plugin.json");
    std::fs::write(&path, r#"{"name":"nika","version":"0.106.0"}"#).expect("fixture");
    assert_eq!(manifest_version(&path).as_deref(), Some("0.106.0"));
    assert_eq!(manifest_version(&dir.join("absent.json")), None);
    std::fs::write(&path, "not json").expect("fixture");
    assert_eq!(manifest_version(&path), None, "unreadable is silence");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn claude_install_rung_is_the_json_of_record() {
    let dir = temp_dir("claude-install");
    std::fs::write(
        dir.join("installed_plugins.json"),
        r#"{"version":2,"plugins":{"nika@nika":[{"scope":"user","version":"0.105.0"}],
                "other@x":[{"version":"9.9.9"}]}}"#,
    )
    .expect("fixture");
    assert_eq!(
        claude_installed_version(&dir).as_deref(),
        Some("0.105.0"),
        "the ACTIVE entry, never another plugin's"
    );
    assert_eq!(claude_installed_version(&temp_dir("claude-empty")), None);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn codex_cache_picks_the_highest_version_numerically() {
    let dir = temp_dir("codex-cache");
    for d in ["0.9.0", "0.105.0", "0.104.2", "tmp", "0.105"] {
        std::fs::create_dir_all(dir.join(d)).expect("fixture dir");
    }
    // 0.9.0 > 0.105.0 lexically — numeric ordering is the assertion.
    assert_eq!(codex_cache_version(&dir).as_deref(), Some("0.105.0"));
    assert_eq!(codex_cache_version(&dir.join("absent")), None);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn train_differs_compares_trains_and_never_guesses() {
    assert!(train_differs("0.105.0", "0.106.1"));
    assert!(!train_differs("0.106.0", "0.106.1"), "patch is not a train");
    assert!(
        !train_differs("garbage", "0.106.1"),
        "unparseable = never guess"
    );
    assert!(!train_differs("0.106.0", ""), "either side");
}

#[test]
fn version_key_is_numeric_and_rejects_non_versions() {
    assert!(version_key("0.105.0") > version_key("0.9.0"));
    assert_eq!(
        version_key("0.105"),
        Some((0, 105, 0)),
        "missing patch reads 0"
    );
    assert_eq!(version_key("tmp"), None);
    assert_eq!(version_key("1"), None, "a version needs major.minor");
}

#[test]
fn iso_to_epoch_days_civil_math() {
    assert_eq!(iso_to_epoch_days("1970-01-01"), Some(0));
    assert_eq!(iso_to_epoch_days("1970-01-02"), Some(1));
    // The leap day: 2000-02-29 exists, 03-01 is exactly one later.
    let feb29 = iso_to_epoch_days("2000-02-29").expect("leap day");
    let mar01 = iso_to_epoch_days("2000-03-01").expect("march 1");
    assert_eq!(mar01 - feb29, 1);
    assert!(iso_to_epoch_days("2026-07-07").expect("modern date") > 20_000);
    for bad in ["2026-13-01", "2026-7-07", "garbage", ""] {
        assert_eq!(iso_to_epoch_days(bad), None, "{bad:?}");
    }
}

#[test]
fn snapshot_age_never_reads_the_future_as_stale() {
    let today = iso_to_epoch_days("2026-07-08");
    assert_eq!(snapshot_age_days("2026-07-07", today), Some(1));
    assert_eq!(snapshot_age_days("2026-07-08", today), Some(0));
    // Clock skew: a snapshot "from tomorrow" reads unknowable, never stale.
    assert_eq!(snapshot_age_days("2026-07-09", today), None);
    assert_eq!(snapshot_age_days("garbage", today), None);
    assert_eq!(snapshot_age_days("2026-07-07", None), None);
}

#[test]
fn the_real_probe_fills_pricing_from_the_vendored_snapshot() {
    // Derived counts (born-stale law): non-empty · providers ≥ the
    // cloud set · identity mirrors the catalog accessor.
    let p = pricing_probe();
    assert!(p.rules > 100, "got {}", p.rules);
    assert!(p.providers >= 5, "got {}", p.providers);
    assert_eq!(p.as_of, nika_catalog::pricing_snapshot().as_of);
    assert_eq!(p.sha, nika_catalog::pricing_snapshot().source_sha256_16);
}

// ── The adoption ladder (P0-21 · audit UX 2026-07-30) ──

use nika_providers::probe::{ExecutionLocus, ProviderReadiness};

/// One synthetic machine, rung ZERO: the registry's keyless engines
/// are CATALOG facts (always present, always "configured" — a keyless
/// seed needs nothing), never adoption. Detection needs an operator
/// signal: an override, bytes on disk, or an explicit `--ping`.
fn ladder_probe() -> Probe {
    let readiness = |configured, locus: ExecutionLocus| {
        ProviderReadiness::new(
            true,
            configured,
            None,
            None,
            false,
            locus,
            // Mirrors Profile::access_class on the synthetic machine.
            match locus {
                ExecutionLocus::Loopback | ExecutionLocus::Lan => {
                    nika_providers::probe::AccessClass::Local
                }
                _ => nika_providers::probe::AccessClass::Api,
            },
        )
    };
    Probe {
        version: "0.0.0-test".to_owned(),
        config_path: None,
        providers: vec![
            ProviderProbe::new(
                "ollama",
                false,
                false,
                "",
                true,
                readiness(true, ExecutionLocus::Loopback),
                "http://127.0.0.1:11434",
            ),
            ProviderProbe::new(
                "mistral",
                true,
                false,
                "MISTRAL_API_KEY",
                true,
                readiness(false, ExecutionLocus::Cloud),
                "https://api.mistral.ai/v1/chat/completions",
            ),
        ],
        clients: vec![],
        census: AccessCensus::default(),
        kits: vec![],
        clients_registry: RegistryCoverage::default(),
        image: ImageProbe::default(),
        tts: TtsProbe::default(),
        local_pings: vec![],
        pricing: PricingProbe::default(),
        retention: RetentionConfig::default(),
        retention_notes: vec![],
        models: ModelsProbe::default(),
        recorded_runs: 0,
        tracked_traces: None,
    }
}

/// One rung per fact — each transition is earned by exactly ONE new
/// observation, and no fact is ever claimed beyond its measurement.
#[test]
fn adoption_ladder_climbs_one_rung_per_fact() {
    let base = ladder_probe();
    // Installed — the catalog's keyless seed is NOT detection.
    assert_eq!(adoption_state(&base), AdoptionState::Installed);

    // KeyPresent — a cloud key is CONFIGURED, never « verified ».
    let mut keyed = base.clone();
    keyed.providers[1].key_present = true;
    keyed.providers[1].readiness.configured = true;
    assert_eq!(adoption_state(&keyed), AdoptionState::KeyPresent);

    // LocalDetected — an override moves the engine off its seed…
    let mut override_lan = base.clone();
    override_lan.providers[0].endpoint = "http://gpu.lan:11434".to_owned();
    override_lan.providers[0].readiness.execution_locus = ExecutionLocus::Lan;
    assert_eq!(adoption_state(&override_lan), AdoptionState::LocalDetected);
    // …or bytes on disk (a pulled GGUF)…
    let mut pulled = base.clone();
    pulled.models.count = 1;
    assert_eq!(adoption_state(&pulled), AdoptionState::LocalDetected);
    // …or a ping that found NOTHING (engaged, honestly unproven).
    let mut dead_ping = base.clone();
    dead_ping.local_pings = vec![(
        "ollama".to_owned(),
        "127.0.0.1:11434".to_owned(),
        PingState::Unreachable,
    )];
    assert_eq!(adoption_state(&dead_ping), AdoptionState::LocalDetected);

    // LocalReachable — ONLY an explicit --ping measurement proves it.
    let mut reachable = base.clone();
    reachable.local_pings = vec![(
        "ollama".to_owned(),
        "127.0.0.1:11434".to_owned(),
        PingState::Reachable(3),
    )];
    assert_eq!(adoption_state(&reachable), AdoptionState::LocalReachable);
    assert_eq!(
        AdoptionState::LocalDetected.metric(&dead_ping),
        "local probed · nothing listening"
    );

    // #1626 · a port that answers with a page, not an engine, is NO
    // reachable engine — the `--ping` row's verdict is the ladder's (JSON
    // `adoption_state` included), runs on record or not.
    let mut page = reachable.clone();
    page.providers[0].readiness.reachable = Some(false);
    assert_eq!(adoption_state(&page), AdoptionState::LocalDetected);
    assert_eq!(
        AdoptionState::LocalDetected.metric(&page),
        "local probed · no engine found"
    );
    let mut page_with_runs = page.clone();
    page_with_runs.recorded_runs = 2;
    assert_eq!(
        adoption_state(&page_with_runs),
        AdoptionState::LocalDetected
    );
    // An engine with no model list route (`nika model serve` · 404) still
    // stands: it answered as an API.
    let mut sidecar = reachable.clone();
    sidecar.providers[0].readiness.reachable = Some(true);
    assert_eq!(adoption_state(&sidecar), AdoptionState::LocalReachable);

    // RealReady — a live path AND runs on record (any lane earns
    // the path: a verified local endpoint, a configured cloud key,
    // or a ready seat · R4).
    let mut real_local = reachable.clone();
    real_local.recorded_runs = 2;
    assert_eq!(adoption_state(&real_local), AdoptionState::RealReady);
    let mut real_cloud = keyed.clone();
    real_cloud.recorded_runs = 1;
    assert_eq!(adoption_state(&real_cloud), AdoptionState::RealReady);
    // Runs ALONE prove nothing about today's path (the journal never
    // records the serving model — mock-vs-real is unknowable, so the
    // rung is not invented: no path today = the honest floor).
    let mut ran_once = base.clone();
    ran_once.recorded_runs = 3;
    assert_eq!(adoption_state(&ran_once), AdoptionState::Installed);
}

/// R4 — the seat rung the pre-census ladder could not see: a
/// signed-in harness seat (the census `seats_ready` lane) earns
/// `SeatReady` between `KeyPresent` and `RealReady`. Mutation pins:
/// emptying the lane drops the machine to the keyless floor, and a
/// seat + a key renders the SEAT (the sovereign order — the
/// operator's own plan outranks the metered key).
#[test]
fn the_seat_rung_is_earned_by_the_census_never_recomputed() {
    let base = ladder_probe();
    let seated = |p: &mut Probe| {
        p.census = AccessCensus::from_parts(
            &[],
            vec![nika_providers::census::SeatFact::new(
                "claude-code",
                vec!["anthropic".to_owned()],
                true,
                true,
                true,
            )],
        );
    };
    // SeatReady — the seat alone earns the rung.
    let mut seated_only = base.clone();
    seated(&mut seated_only);
    assert_eq!(adoption_state(&seated_only), AdoptionState::SeatReady);
    assert_eq!(
        seated_only.census.seat_escape().as_deref(),
        Some(
            "or use a seat present on this machine: `--access claude-code` (its login is judged at run)"
        )
    );
    // The seat OUTRANKS a configured cloud key.
    let mut both = seated_only.clone();
    both.providers[1].key_present = true;
    both.providers[1].readiness.configured = true;
    assert_eq!(adoption_state(&both), AdoptionState::SeatReady);
    // A ready seat + runs on record = the top rung (the seat is a
    // live path today).
    let mut real_seat = seated_only.clone();
    real_seat.recorded_runs = 1;
    assert_eq!(adoption_state(&real_seat), AdoptionState::RealReady);
    // The metric names the seat; the line owns its rung.
    let metric = AdoptionState::SeatReady.metric(&seated_only);
    assert!(
        metric.contains("claude-code") && metric.contains("present"),
        "{metric}"
    );
}

/// #1581 · #1585 — `seats_ready` carries a configured key too (the
/// machine lanes answer « can a run start here? »), but the seat RUNG
/// is a pin fact: a key alone climbs to `KeyPresent`, never
/// `SeatReady`, and the mirror prints the key.
#[test]
fn a_configured_key_rides_seats_ready_without_earning_the_seat_rung() {
    let mut keyed = ladder_probe();
    keyed.providers[1].key_present = true;
    keyed.providers[1].readiness.configured = true;
    keyed.census = AccessCensus::from_parts(&keyed.providers, vec![]);
    keyed.recorded_runs = 2;
    assert_eq!(keyed.census.seats_ready, ["mistral"]);
    assert_eq!(adoption_state(&keyed), AdoptionState::RealReady);
    assert!(
        AdoptionState::RealReady
            .metric(&keyed)
            .contains("path configured"),
        "a key is a path, never a seat"
    );
    keyed.recorded_runs = 0;
    assert_eq!(adoption_state(&keyed), AdoptionState::KeyPresent);
    let json = environment_json(&keyed);
    assert_eq!(json["seats_ready"][0], "mistral");
}

/// The enum is exhaustive over the ladder and every rung owns its
/// own label, metric and CTA — no two states render the same line.
#[test]
fn every_adoption_rung_renders_its_own_line() {
    let probe = ladder_probe();
    let mut lines = std::collections::BTreeSet::new();
    for state in [
        AdoptionState::Installed,
        AdoptionState::LocalDetected,
        AdoptionState::LocalReachable,
        AdoptionState::KeyPresent,
        AdoptionState::SeatReady,
        AdoptionState::RealReady,
    ] {
        assert!(!state.metric(&probe).is_empty(), "{state:?}");
        assert!(!state.cta().is_empty(), "{state:?}");
        assert!(lines.insert(state.as_str()), "labels are unique");
        assert!(lines.insert(state.cta()), "every rung owns its CTA");
    }
}

// ── Capability levels (P0-9 · audit UX 2026-07-30) + Hermes (H2) ──

/// One synthetic client row (wired or not).
fn client(id: &str, current: bool) -> ClientProbe {
    ClientProbe {
        id: id.to_owned(),
        path: format!("~/.{id}/config"),
        present: true,
        current,
        stale: false,
    }
}

fn versioned_kit(client: &str) -> KitProbe {
    KitProbe {
        client: client.to_owned(),
        version: "0.106.0".to_owned(),
        offered: None,
    }
}

#[test]
fn capability_ladder_never_calls_mcp_only_guarded() {
    // The audit's lie: every wired host read as one flat « wired ».
    // MCP alone is the oracle rung — the guard is EARNED by hooks,
    // never implied by the wire.
    let hermes = client("hermes", true);
    assert_eq!(hermes.capability(&[]), CapabilityLevel::OracleOnly);
    // A kit for ANOTHER host does not raise this one.
    assert_eq!(
        hermes.capability(&[versioned_kit("cursor")]),
        CapabilityLevel::OracleOnly
    );
    // Unwired is the floor, kit or no kit.
    assert_eq!(
        client("cursor", false).capability(&[versioned_kit("cursor")]),
        CapabilityLevel::OracleOnly
    );
    // A kit without hooks (the codex kit ships none) = authoring,
    // never guard.
    let codex = client("codex", true);
    assert_eq!(
        codex.capability(&[versioned_kit("codex")]),
        CapabilityLevel::AuthoringEnabled
    );
    // A kit WITH hooks (claude · cursor ship them in the same drop
    // as the manifest) earns the guard.
    let cursor = client("cursor", true);
    assert_eq!(
        cursor.capability(&[versioned_kit("cursor")]),
        CapabilityLevel::Guarded
    );
    let claude = client("claude", true);
    assert_eq!(
        claude.capability(&[versioned_kit("claude")]),
        CapabilityLevel::Guarded
    );
    // Every rung owns a machine token.
    assert_eq!(CapabilityLevel::OracleOnly.as_str(), "oracle-only");
    assert_eq!(
        CapabilityLevel::AuthoringEnabled.as_str(),
        "authoring-enabled"
    );
    assert_eq!(CapabilityLevel::Guarded.as_str(), "guarded");
    assert_eq!(
        CapabilityLevel::FullyIntegrated.as_str(),
        "fully-integrated"
    );
}

// ── The per-host runtime receipt (H5 · audit UX 2026-07-30) ──

#[test]
fn receipt_separates_verified_canaries_from_the_assumed_level() {
    // H5 — hermes wired MCP-only: the receipt says oracle-only,
    // names the missing rails (kit · hooks), prints the repair,
    // and NOTHING is assumed — the wire was parsed, not inferred.
    let hermes = client("hermes", true);
    let r = hermes.capability_receipt(&[]);
    assert_eq!(r.host, "hermes");
    assert_eq!(r.version, None);
    assert_eq!(r.surface, "mcp");
    assert_eq!(r.root.as_deref(), Some(hermes.path.as_str()));
    assert_eq!(r.components, ["mcp"]);
    assert_eq!(r.capability, "oracle-only");
    assert_eq!(r.canaries, ["config-parsed"]);
    assert!(
        r.missing_rails.iter().any(|rail| rail == "hooks"),
        "{:?}",
        r.missing_rails
    );
    assert_eq!(r.repair.as_deref(), Some("nika wire hermes"));
    assert!(!r.level_assumed);

    // cursor wired + kit: the hooks component rides on the STATIC
    // `kit_ships_hooks` table — the receipt must NAME the assumption
    // (canary + level_assumed), never render it as observed.
    let cursor = client("cursor", true);
    let r = cursor.capability_receipt(&[versioned_kit("cursor")]);
    assert_eq!(r.host, "cursor");
    assert_eq!(r.version.as_deref(), Some("0.106.0"));
    assert_eq!(r.surface, "hooks");
    assert_eq!(r.components, ["mcp", "kit", "hooks"]);
    assert_eq!(r.capability, "guarded");
    assert!(
        r.canaries
            .iter()
            .any(|canary| canary == "hooks-assumed-from-kit"),
        "{:?}",
        r.canaries
    );
    assert!(r.missing_rails.is_empty(), "{:?}", r.missing_rails);
    assert_eq!(r.repair, None);
    assert!(r.level_assumed, "the hooks claim is a table lookup");
    // UX107-04: the guard evidence rung is `declared` — a table
    // lookup, never `loaded` or `proven` until a live canary exists.
    assert_eq!(r.guard_evidence.as_deref(), Some("declared"));

    // codex wired + kit without hooks: authoring is EARNED (the
    // manifest is found), the missing guard rail is named, and the
    // level still rests on the static table (hooks absence is a
    // lookup, not an observation).
    let codex = client("codex", true);
    let r = codex.capability_receipt(&[versioned_kit("codex")]);
    assert_eq!(r.components, ["mcp", "kit"]);
    assert_eq!(r.capability, "authoring-enabled");
    assert_eq!(r.missing_rails, ["hooks"]);
    assert!(r.level_assumed);
    assert_eq!(r.guard_evidence, None, "no hooks — no guard rung at all");

    // An unwired host is BELOW the floor: no component, every rail
    // missing, the repair is the wire — and the receipt never lends
    // it the « oracle-only » rung it did not earn.
    let r = client("cursor", false).capability_receipt(&[]);
    assert_eq!(r.components, Vec::<String>::new());
    assert_eq!(r.surface, "none");
    assert_eq!(r.capability, "unwired");
    assert_eq!(r.missing_rails, ["mcp", "kit", "hooks"]);
    assert_eq!(r.repair.as_deref(), Some("nika wire cursor"));
    assert!(!r.level_assumed);
}

#[test]
fn hermes_yaml_probe_recognizes_the_wire_contract() {
    // H2 — Hermes is wireable (`nika wire hermes`) and proven, but
    // its config is YAML: the JSON probe cannot see it. Recognition
    // mirrors patch_hermes: a `nika:` server whose command line
    // names the binary.
    let dir = temp_dir("hermes");
    let path = dir.join("config.yaml");
    std::fs::write(
        &path,
        "mcp_servers:\n  nika:\n    command: nika\n    args: [mcp]\n    timeout: 120\n",
    )
    .expect("fixture");
    let p = hermes_probe(&path);
    assert!(p.present && p.current && !p.stale, "{p:?}");
    assert_eq!(p.id, "hermes");
    // A foreign config is present but NOT wired — never a guess.
    std::fs::write(
        &path,
        "# my hermes\nmodel: hermes-4\nmcp_servers:\n  other: { command: x }\n",
    )
    .expect("fixture");
    let p = hermes_probe(&path);
    assert!(p.present && !p.current, "{p:?}");
    // Absent is silence.
    let p = hermes_probe(&dir.join("absent.yaml"));
    assert!(!p.present && !p.current, "{p:?}");
    let _ = std::fs::remove_dir_all(dir);
}

/// `doctor` reports the hosts `nika wire detected` sees. A bare machine
/// keeps the six standing rows and nothing else; a client outside them
/// earns its row once its config is there, appended in row order.
#[test]
fn the_probe_reports_a_wire_only_host_once_its_config_is_there() {
    let home = temp_dir("rows-home");
    let work = temp_dir("rows-work");
    let ids = |rows: &[ClientProbe]| rows.iter().map(|r| r.id.clone()).collect::<Vec<_>>();

    let bare = client_probes_in(Some(&home), &work);
    assert_eq!(
        ids(&bare),
        ["cursor", "windsurf", "claude", "zed", "hermes", "vscode"],
        "no row for a host that is not on the machine"
    );
    assert!(
        bare.iter().all(|r| !r.present && !r.current && !r.stale),
        "{bare:?}"
    );

    let codex = home.join(".codex").join("config.toml");
    let gemini = home.join(".gemini").join("settings.json");
    let opencode = work.join("opencode.json");
    std::fs::create_dir_all(codex.parent().expect("parent")).expect("dir");
    std::fs::create_dir_all(gemini.parent().expect("parent")).expect("dir");
    std::fs::write(&codex, "[mcp_servers.other]\ncommand = \"x\"\n").expect("seed");
    std::fs::write(
        &gemini,
        r#"{"mcpServers":{"nika":{"command":"nika","args":["mcp"]}}}"#,
    )
    .expect("seed");
    std::fs::write(
        &opencode,
        r#"{"mcp":{"nika":{"type":"local","command":["nika","mcp"],"enabled":true}}}"#,
    )
    .expect("seed");

    let rows = client_probes_in(Some(&home), &work);
    assert_eq!(
        ids(&rows),
        [
            "cursor", "windsurf", "claude", "zed", "hermes", "vscode", "codex", "opencode",
            "gemini"
        ],
        "the standing rows keep their place, the rest is appended"
    );
    let row = |id: &str, path: &Path, current: bool| ClientProbe {
        id: id.to_owned(),
        path: path.display().to_string(),
        present: true,
        current,
        stale: false,
    };
    assert_eq!(rows[6], row("codex", &codex, false));
    assert_eq!(
        rows[7],
        row("opencode", &opencode, true),
        "a shape of its own is read by its own writer"
    );
    assert_eq!(rows[8], row("gemini", &gemini, true));
    let _ = std::fs::remove_dir_all(home);
    let _ = std::fs::remove_dir_all(work);
}

/// One meaning of « wired » on every row: a `nika` entry carrying the
/// args `wire` writes, whatever its `command` (a desktop application
/// does not inherit the shell's PATH, so its entry pins an absolute
/// binary) and whatever keys of its own it holds. Other args are not
/// wired; the old argv is stale.
#[test]
fn a_pinned_command_and_extra_keys_still_read_wired() {
    let home = temp_dir("pinned-home");
    let work = temp_dir("pinned-work");
    let path = crate::wire::config_path(crate::wire::WireTarget::ClaudeDesktop, Some(&home), &work)
        .expect("path");
    std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
    let row = || {
        client_probes_in(Some(&home), &work)
            .into_iter()
            .find(|r| r.id == "claude-desktop")
    };
    let read = |current: bool, stale: bool| {
        Some(ClientProbe {
            id: "claude-desktop".to_owned(),
            path: path.display().to_string(),
            present: true,
            current,
            stale,
        })
    };
    let cases = [
        (r#"["mcp"]"#, true, false),
        (r#"["mcp","--verbose"]"#, false, false),
        (r#"["mcp","serve","--stdio"]"#, false, true),
    ];
    for (args, current, stale) in cases {
        let body = format!(
            r#"{{"mcpServers":{{"nika":{{"command":"/opt/nika/bin/nika","args":{args},"env":{{"NIKA_HOME":"/data"}}}}}}}}"#
        );
        std::fs::write(&path, &body).expect("seed");
        assert_eq!(row(), read(current, stale), "{args}");
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            body,
            "a probe never writes"
        );
    }
    let _ = std::fs::remove_dir_all(home);
    let _ = std::fs::remove_dir_all(work);
}

/// A Codex config is TOML: the probe reads it current with the `nika`
/// server, stale with the old argv, unwired without it or when it does
/// not parse — and never changes a byte of it.
#[test]
fn a_codex_toml_probe_reads_current_stale_and_unwired() {
    let home = temp_dir("codex-home");
    let work = temp_dir("codex-work");
    let path = home.join(".codex").join("config.toml");
    std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
    let codex = || {
        client_probes_in(Some(&home), &work)
            .into_iter()
            .find(|r| r.id == "codex")
    };
    let read = |current: bool, stale: bool| {
        Some(ClientProbe {
            id: "codex".to_owned(),
            path: path.display().to_string(),
            present: true,
            current,
            stale,
        })
    };
    assert_eq!(codex(), None, "no config, no row");

    let cases = [
        ("[mcp_servers.other]\ncommand = \"x\"\n", false, false),
        (
            "[mcp_servers.nika]\ncommand = \"nika\"\nargs = [\"mcp\", \"serve\", \"--stdio\"]\n",
            false,
            true,
        ),
        (
            "# mine\n[mcp_servers.nika]\ncommand = \"nika\"\nargs = [\"mcp\"]\n",
            true,
            false,
        ),
        ("mcp_servers = [\n", false, false),
    ];
    for (body, current, stale) in cases {
        std::fs::write(&path, body).expect("seed");
        assert_eq!(codex(), read(current, stale), "{body}");
        assert_eq!(
            std::fs::read_to_string(&path).expect("read"),
            body,
            "a probe never writes"
        );
    }
    let _ = std::fs::remove_dir_all(home);
    let _ = std::fs::remove_dir_all(work);
}

/// A host whose nika plugin serves the oracle reads wired, at the file
/// where the plugin declares it: `doctor` sends nobody to `nika wire` for
/// a host `nika wire detected` leaves alone. Without the plugin the host
/// is there and not wired, as before, and an entry in the host's own file
/// keeps its own reading.
#[test]
fn a_host_its_plugin_serves_reads_wired_at_the_plugins_declaration() {
    use crate::wire::WireTarget;
    use crate::wire::plugin::planted;
    let hosts = [
        (
            WireTarget::Claude,
            "{\"numStartups\": 3}",
            "{\"mcpServers\": {\"nika\": {\"command\": \"nika\", \"args\": [\"mcp\", \"serve\", \"--stdio\"]}}}",
        ),
        (
            WireTarget::Codex,
            planted::CODEX_ENABLED,
            "[plugins.\"nika@nika\"]\nenabled = true\n\n[mcp_servers.nika]\ncommand = \"nika\"\nargs = [\"mcp\", \"serve\", \"--stdio\"]\n",
        ),
    ];
    for (target, bare, stale) in hosts {
        let id = target.id();
        let home = temp_dir(&format!("plugin-{id}-home"));
        let work = temp_dir(&format!("plugin-{id}-work"));
        let host = crate::wire::config_path(target, Some(&home), &work).expect("path");
        planted::write(&host, bare);
        let row = || {
            client_probes_in(Some(&home), &work)
                .into_iter()
                .find(|r| r.id == id)
        };
        let read = |path: &Path, current: bool, stale: bool| {
            Some(ClientProbe {
                id: id.clone(),
                path: path.display().to_string(),
                present: true,
                current,
                stale,
            })
        };
        assert_eq!(row(), read(&host, false, false), "{id}: no plugin");

        let declared = match target {
            WireTarget::Claude => planted::claude(&home),
            _ => planted::codex_cache(&home, "0.126.1"),
        };
        assert_eq!(row(), read(&declared, true, false), "{id}: served");
        assert_eq!(
            std::fs::read_to_string(&host).expect("read"),
            bare,
            "a probe never writes"
        );

        planted::write(&host, stale);
        assert_eq!(row(), read(&host, false, true), "{id}: its own stale entry");
        let _ = std::fs::remove_dir_all(home);
        let _ = std::fs::remove_dir_all(work);
    }
}

/// `doctor` reads settings from the home AND from the repository it is
/// run in, and a repository can ship anything at `./opencode.json`.
/// Whatever sits at a settings path (a directory, a FIFO, a link to
/// `/dev/zero` …), the read returns promptly: the host is there, and
/// not wired. One project row read by its writer, one standing home row,
/// and the YAML row.
fn doctor_reads_past(hazard: crate::detect::hazards::Hazard) {
    doctor_finds_unwired(&format!("{hazard:?}"), |path| hazard.plant(path).is_some());
}

/// Stage one thing at three settings paths with `plant` (false when this
/// machine cannot stage it) and hold the probe to "there, and not wired".
fn doctor_finds_unwired(staged: &str, plant: impl Fn(&Path) -> bool) {
    let home = temp_dir(&format!("hazard-{staged}-home"));
    let work = temp_dir(&format!("hazard-{staged}-work"));
    let rows = [
        ("opencode", work.join("opencode.json")),
        ("cursor", home.join(".cursor").join("mcp.json")),
        ("hermes", home.join(".hermes").join("config.yaml")),
    ];
    for (_, path) in &rows {
        if !plant(path) {
            return; // root reads through a 000 mode: nothing to stage
        }
    }
    let probes = {
        let (home, work) = (home.clone(), work.clone());
        crate::detect::hazards::promptly(move || client_probes_in(Some(&home), &work))
    };
    for (id, path) in &rows {
        assert_eq!(
            probes.iter().find(|probe| probe.id == *id),
            Some(&ClientProbe {
                id: (*id).to_owned(),
                path: path.display().to_string(),
                present: true,
                current: false,
                stale: false,
            }),
            "{staged}"
        );
    }
    let _ = std::fs::remove_dir_all(home);
    let _ = std::fs::remove_dir_all(work);
}

#[test]
fn doctor_reads_past_a_directory() {
    doctor_reads_past(crate::detect::hazards::Hazard::Directory);
}

/// An empty settings file is a settings file that holds nothing: a host
/// that is there and not wired, which `nika wire` then fills.
#[test]
fn doctor_reads_an_empty_settings_file_as_not_wired() {
    doctor_finds_unwired("Empty", |path| {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(path, "").expect("empty");
        true
    });
}

#[test]
fn doctor_reads_past_an_unreadable_file() {
    doctor_reads_past(crate::detect::hazards::Hazard::Unreadable);
}

#[test]
fn doctor_reads_past_a_file_that_is_not_text() {
    doctor_reads_past(crate::detect::hazards::Hazard::NotText);
}

#[test]
fn doctor_reads_past_a_link_to_dev_zero() {
    doctor_reads_past(crate::detect::hazards::Hazard::DevZeroLink);
}

#[test]
fn doctor_reads_past_a_fifo() {
    doctor_reads_past(crate::detect::hazards::Hazard::Fifo);
}

#[test]
fn doctor_reads_past_an_oversized_file() {
    doctor_reads_past(crate::detect::hazards::Hazard::Oversized);
}

#[test]
fn collect_offline_never_pings_and_never_binds_a_value() {
    // The default (welcome + doctor sans --ping) is fully offline:
    // zero ping observations, and the probe carries booleans/names
    // only — no field can hold a key VALUE by construction.
    let probe = collect(false);
    assert!(probe.local_pings.is_empty(), "offline = no ping rows");
    assert!(!probe.version.is_empty());
    assert!(
        probe.providers.iter().all(|p| !p.id.is_empty()),
        "provider rows are ids, not values"
    );
}

// ── The client registry (H6 · Q1 2026-07-31 — the binary consumes
// the vendored nika-plugins matrix) ──

#[test]
fn the_real_probe_derives_registry_coverage_from_the_vendored_matrix() {
    let probe = collect(false);
    let cov = &probe.clients_registry;
    assert!(
        cov.declared >= 27,
        "the matrix is 27+ clients, got {}",
        cov.declared
    );
    // Every wireable client is probed or honestly declared — and
    // the probed rows are a SUBSET of what the matrix wires (a
    // row the matrix drops leaves the probe list with it).
    assert_eq!(
        cov.probed + cov.declared_not_probed.len(),
        cov.wireable,
        "{cov:?}"
    );
    assert!(cov.probed >= 21, "every wire target is probed, got {cov:?}");
    for client in &probe.clients {
        assert!(
            clients_registry::registry_wires(&client.id),
            "probed {} is not matrix-claimed",
            client.id
        );
        assert!(
            !cov.declared_not_probed.contains(&client.id),
            "{} cannot be probed AND declared-not-probed",
            client.id
        );
    }
    // The kit lanes ride the same derivation.
    for kit in &probe.kits {
        assert!(
            clients_registry::registry_ships_kit(&kit.client),
            "kit {} is not a matrix class-A wire row",
            kit.client
        );
    }
}

#[test]
fn environment_json_carries_the_registry_lane() {
    let probe = collect(false);
    let env = environment_json(&probe);
    let lane = &env["clients_registry"];
    assert_eq!(
        lane["declared"].as_u64(),
        Some(probe.clients_registry.declared as u64)
    );
    assert_eq!(
        lane["probed"].as_u64(),
        Some(probe.clients_registry.probed as u64)
    );
    assert!(
        lane["declared_not_probed"].is_array(),
        "the not-probed are named, machine-readable: {lane}"
    );
}

/// A refusal that names the file's own `run.access` declaration earns no seat
/// escape. Under a declared route another seat is refused by that declaration
/// and the same seat changes nothing, so the tail would teach a dead end; the
/// witness already says what to edit. A missing credential keeps its tail.
#[test]
fn a_declared_route_refusal_earns_no_seat_escape() {
    let declared = "NIKA-1800 · `run.access.service_tier: fast` cannot ride the direct `codex` \
                    one-shot an `infer:` task uses here (nothing ran)";
    let missing_key = "NIKA-1800 · no credential for `openai` (set OPENAI_API_KEY)";
    assert!(declared_route_witness(declared));
    assert!(!declared_route_witness(missing_key));
    assert!(seat_escape_applies([missing_key]));
    assert!(!seat_escape_applies([declared]));
    assert!(
        !seat_escape_applies([missing_key, declared]),
        "one witness that names the declaration is enough"
    );
    assert!(
        !seat_escape_applies(["NIKA-AGENT-007 · the turn delivered no image"]),
        "only an auth-class witness earns the tail"
    );
}
