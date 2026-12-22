// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The showroom lane — `nika try <slug>`: stage the embedded
//! example, pre-display the source (the lesson before the tokens),
//! run it, and hand over the keys (split from `mod.rs` under the
//! 1500-line file law).

use super::{RenderMode, RunVerdict, exit, run_verdict};
use crate::Theme;

/// Stage the rehearsal room: the workflow and the ingredients it
/// reads, in a temp dir of their own, then ENTER it. Returns the
/// staged path, cwd lease and temporary-directory owner — the
/// isolation is what makes the storefront's « nothing written » a
/// fact (paths resolve from the RUN's working directory, so an
/// example that reads `examples/fixtures/x` must find it beside
/// itself, and its writes must land here, not in the operator's
/// folder). Split under the 100-line fn law.
///
/// The move is made through the crate's ONE cwd lease (#1192). This site had
/// NO guard at all — it was the third of three chdir sites and the only one
/// that took nothing, so it could move the ground under a budget test that was
/// dutifully holding its own (different) lock. The returned [`crate::cwd::Lease`]
/// IS the restore: dropping it puts the operator's session back, on every path
/// including a panic unwind.
fn stage_room(
    slug: &str,
    yaml: &str,
) -> Result<(std::path::PathBuf, crate::cwd::Lease, tempfile::TempDir), u8> {
    let stem = slug.strip_suffix(".nika").unwrap_or(slug).replace('/', "-");
    let scratch = tempfile::Builder::new()
        .prefix("nika-rehearsal-")
        .tempdir()
        .map_err(|e| {
            eprintln!("nika run: environment: cannot create rehearsal room: {e}");
            exit::ENV
        })?;
    let room = scratch.path().join(format!("nika-try-{stem}"));
    let path = room.join(format!("{stem}.nika"));
    if let Err(e) = std::fs::create_dir_all(&room).and_then(|()| std::fs::write(&path, yaml)) {
        eprintln!("nika run: environment: cannot stage example `{slug}`: {e}");
        return Err(exit::ENV);
    }
    if let Err(e) = nika_onboard::fixtures::materialize(yaml, &path) {
        eprintln!("nika run: environment: cannot stage the ingredients of `{slug}`: {e}");
        return Err(exit::ENV);
    }
    if let Err(e) = nika_onboard::rehearsal::stage(slug, &room) {
        eprintln!("nika run: environment: cannot stage rehearsal kit for `{slug}`: {e}");
        return Err(exit::ENV);
    }
    let lease = crate::cwd::enter(&room).map_err(|e| {
        eprintln!("nika run: environment: cannot enter the rehearsal room: {e}");
        exit::ENV
    })?;
    Ok((path, lease, scratch))
}

/// The staged try room is `…/nika-try-<stem>/<stem>.nika`.
/// Display uses this to name the rehearsal (C12 · UX-3) instead of a
/// path the sandbox is about to discard.
pub(super) fn try_rehearsal_slug(path: &str) -> Option<&str> {
    let path = std::path::Path::new(path);
    let parent = path.parent()?.file_name()?.to_str()?;
    let stem = parent.strip_prefix("nika-try-")?;
    let file = path.file_name()?.to_str()?;
    (file.strip_suffix(".nika") == Some(stem)).then_some(stem)
}

/// The slug `nika try` takes back for a staged room: the room's stem folds
/// a nested slug's `/` into `-` (`snippets/weekly-radar`), so the pack's
/// own list maps it back. `None` when no shipped example stages that stem.
pub(super) fn try_command_slug(stem: &str) -> Option<String> {
    if nika_pack::example(stem).is_some() {
        return Some(stem.to_owned());
    }
    nika_pack::example_slugs()
        .into_iter()
        .find(|slug| slug.replace('/', "-") == stem)
}

/// #1633 · the paused card under `nika try`. The room and its run are
/// discarded when the verb returns, so the card's `nika run FILE --resume
/// TRACE …` names files nobody can reach; `nika try <slug> --answer …`
/// pre-seeds the gate on a fresh rehearsal, the form that finishes it
/// (`nika try --help` · `--answer` without `--resume`). `carry` is the
/// rehearsal's own flags ([`try_carry`]): a door that dropped them would
/// rerun another rehearsal (the mock seat, the inputs' defaults). Rewrites
/// exactly the two answer shapes the card speaks for `task`; any other
/// line, and any run outside a try room, passes through unchanged.
pub(super) fn try_answer_door(
    path: &str,
    task: &str,
    carry: &str,
    lines: Vec<String>,
) -> Vec<String> {
    let Some(slug) = try_rehearsal_slug(path).and_then(try_command_slug) else {
        return lines;
    };
    let doors = [
        (
            format!("nika run FILE --resume TRACE --answer {task}=true"),
            format!("nika try {slug}{carry} --answer {task}=true"),
        ),
        (
            format!("nika run FILE --resume TRACE --answer {task}=\"your answer\""),
            format!("nika try {slug}{carry} --answer {task}=\"your answer\""),
        ),
    ];
    lines
        .into_iter()
        .map(|line| {
            doors
                .iter()
                .fold(line, |line, (run, try_door)| line.replace(run, try_door))
        })
        .collect()
}

/// The try verb's re-invocation flags (review round 1 · #1633), in the
/// try dialect and paste-safe, the way `nika run` threads `resume_carry`:
/// every `--var` and the RAW `--model` (`self` stays `self` — the resolved
/// seat reads as the mock default), the access pin, the cost ceiling, a
/// `--resume` trace and the answers already given. Display flags
/// (`--plain` · `--quiet` · `--no-progress`) change no outcome and stay
/// out, and so do the kit's supplied vars: the next `nika try` supplies
/// them itself.
fn try_carry(
    model_flag: Option<&str>,
    access_pin: Option<&str>,
    vars: &[String],
    max_cost_usd: Option<f64>,
    (answers, resume): (&[String], Option<&std::path::Path>),
) -> String {
    use nika_cli_host::output::sh_word;
    use std::fmt::Write as _;
    let mut carry = super::epilogue::resume_carry(vars, model_flag);
    // write! to a String is infallible.
    if let Some(access) = access_pin {
        let _ = write!(carry, " --access {}", sh_word(access));
    }
    if let Some(usd) = max_cost_usd {
        let _ = write!(carry, " --max-cost-usd {usd}");
    }
    if let Some(trace) = resume {
        let _ = write!(carry, " --resume {}", sh_word(&trace.to_string_lossy()));
    }
    for answer in answers {
        let _ = write!(carry, " --answer {}", sh_word(answer));
    }
    carry
}

/// UX-3 · every try card: how to own the file.
pub(super) fn try_own_file_line(slug: &str) -> String {
    format!(
        "rehearsal · {slug}. read its source: nika try {slug} --source · explore authoring \
         skeletons: nika compile --list"
    )
}

/// The hosts a workflow's `permits.net.http` lets it reach, as declared
/// (empty when the block or its `net:` category is absent).
pub(crate) fn declared_hosts(wf: &nika_schema::raw::RawWorkflow) -> &[String] {
    wf.permits
        .as_ref()
        .and_then(|permits| permits.value.net.as_ref())
        .map(|net| net.http.as_slice())
        .unwrap_or_default()
}

/// Whether a `provider/name` seat runs on the mock provider. The provider before the first
/// `/` is read the way the provider registry reads it, by catalogue id or alias under any
/// letter case, so `Mock/echo` is a mock seat as `mock/echo` is. A seat with no `/` names no
/// provider: the run refuses it before any call.
fn is_mock_seat(model: &str) -> bool {
    model
        .split_once('/')
        .is_some_and(|(provider, _)| nika_providers::canonical_provider(provider) == "mock")
}

/// #1605 · the try card's network line, printed before the run:
/// the mock seat replaces the model, never the network, so a rehearsal
/// whose `permits.net.http` names hosts says which ones it may reach.
/// `None` when the workflow declares no host or the seat is a real model
/// (`--model <provider/model>` · `self` on a real `model:`): nothing there
/// promises otherwise.
pub(super) fn try_reach_line(
    wf: &nika_schema::raw::RawWorkflow,
    model_override: Option<&str>,
) -> Option<String> {
    let hosts = declared_hosts(wf);
    let seat = model_override.or_else(|| wf.model.as_ref().map(|m| m.value.as_str()));
    if hosts.is_empty() || !seat.is_some_and(is_mock_seat) {
        return None;
    }
    Some(format!(
        "may reach: {} — the mock replaces the model, not the network",
        hosts.join(" · ")
    ))
}

/// Fold `try`'s `--answer` / `--resume` into the same request `run` builds.
/// Relative resume paths pin to the operator cwd BEFORE the rehearsal
/// room chdir, or a `--resume traces/t.ndjson` would look inside the temp
/// staging dir.
fn try_gate_request(
    answers: &[String],
    resume: Option<&std::path::Path>,
    operator_cwd: Option<&std::path::Path>,
) -> Option<nika_dap::resume::ResumeRequest> {
    if resume.is_none() && answers.is_empty() {
        return None;
    }
    Some(nika_dap::resume::ResumeRequest {
        trace: resume.map(|path| {
            if path.is_absolute() {
                path.to_path_buf()
            } else {
                operator_cwd.map_or_else(|| path.to_path_buf(), |cwd| cwd.join(path))
            }
        }),
        from: None,
        answers: answers.to_vec(),
        compat: None,
        allow_unverified: false,
    })
}

/// One task a mock seat cannot stand in for: its id, its `model:` as written,
/// and the seat that `model:` names before the run (`None` when only the run
/// decides it).
type PinnedSeat<'w> = (&'w str, &'w str, Option<String>);

/// #1593 · the tasks a mock seat cannot stand in for, in file order: an
/// `infer:` or `agent:` task whose own `model:` is not a mock seat. The
/// rehearsal seat replaces the workflow's default model only, and a task's
/// own `model:` keeps winning over it (the runtime's precedence), so each of
/// these keeps its own seat. A `model:` expression the run's bound inputs
/// (`overrides`: its `--var` pairs) or the file's own defaults and consts
/// resolve to a mock seat stays out; one only the run decides could name any
/// model, and counts.
#[must_use]
fn pinned_seats<'w>(
    wf: &'w nika_schema::raw::RawWorkflow,
    overrides: &std::collections::BTreeMap<String, serde_json::Value>,
) -> Vec<PinnedSeat<'w>> {
    wf.tasks
        .iter()
        .filter_map(|task| {
            let model = match &task.value.action {
                nika_schema::raw::RawAction::Infer(action) => action.model.as_ref(),
                nika_schema::raw::RawAction::Agent(action) => action.model.as_ref(),
                _ => None,
            }?;
            let seat = nika_check::analyzer::resolve_model_expr(
                &model.value,
                wf,
                overrides,
                Some(&task.value),
            );
            (!seat.as_deref().is_some_and(is_mock_seat)).then_some((
                task.value.id.value.as_str(),
                model.value.as_str(),
                seat,
            ))
        })
        .collect()
}

/// One row of the refusal: the task, then only what is known of its seat
/// before the run. A seat written as is prints alone, an expression prints
/// with the seat it resolves to, and an expression nothing before the run
/// resolves says so, since it could name any model.
fn pinned_row((task, model, seat): &PinnedSeat<'_>) -> String {
    match seat {
        Some(seat) if seat == model => format!("{task} · {seat}"),
        Some(seat) => format!("{task} · {model} → {seat}"),
        None => format!("{task} · {model} → decided only at run"),
    }
}

/// The flags the refusal's door carries to the file's own seats: the
/// rehearsal's own ([`try_carry`]) with `--model self`, less a `--access mock`
/// pin. That pin serves the mock seat only, so a door that kept it would be
/// refused in turn.
fn own_seat_carry(
    access_pin: Option<&str>,
    vars: &[String],
    max_cost_usd: Option<f64>,
    gate: (&[String], Option<&std::path::Path>),
) -> String {
    let mock = nika_types::access::AccessClass::Mock.as_str();
    let access_pin = access_pin.filter(|pin| *pin != mock);
    try_carry(Some("self"), access_pin, vars, max_cost_usd, gate)
}

/// #1593 · `nika try` promises no model call on a mock seat, and a task whose
/// own `model:` names a seat the mock cannot stand in for keeps it whatever
/// the seat. Such a rehearsal is refused before anything is staged or run:
/// the refusal names each of those tasks with what is known of its seat
/// ([`pinned_row`]), then the door that runs the file on those seats
/// (`self_carry`, from [`own_seat_carry`]). `run_vars` are the `--var` pairs
/// the run would bind (the operator's, then the rehearsal's own), so a bound
/// input decides a seat here as it would there. `None` when the seat is a real model
/// (`--model <provider/model>` · `self`), when no task names such a seat, or
/// when the file or a `--var` pair does not bind: the run refuses those
/// itself, before any call.
#[must_use]
fn pinned_seat_refusal(
    slug: &str,
    yaml: &str,
    model_override: Option<&str>,
    run_vars: &[String],
    self_carry: &str,
) -> Option<String> {
    use std::fmt::Write as _;
    let seat = model_override.filter(|m| is_mock_seat(m))?;
    let wf = nika_schema::parse(
        yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .ok()?;
    let overrides = super::inputs::parse_var_overrides(run_vars, &wf)
        .ok()?
        .values;
    let pinned = pinned_seats(&wf, &overrides);
    if pinned.is_empty() {
        return None;
    }
    let slug = slug.strip_suffix(".nika").unwrap_or(slug);
    let mut text = format!(
        "nika try: `{slug}` cannot rehearse on {seat}: a task's own `model:` outranks \
         the rehearsal seat, so these tasks keep their own seat:"
    );
    // write! to a String is infallible.
    for pinned in &pinned {
        let _ = write!(text, "\n  {}", pinned_row(pinned));
    }
    let _ = write!(
        text,
        "\nnothing ran. on those seats: nika try {slug}{self_carry}"
    );
    Some(text)
}

/// `nika try <slug>` — execute one EMBEDDED example through the real
/// runtime. The default seat is the mock model (zero keys · no model
/// call); every other effect stays real, so a step that fetches still
/// reaches its host and the try card names those hosts before the run
/// (#1605). Stages the embedded YAML to a temp file (the verb reads a
/// path) and runs it.
///
/// `model_override` — `Some(m)` (from `--model m`) swaps the example's
/// envelope model for `m` (so `--model mock/echo` previews with no model
/// call). A task's own `model:` keeps winning over the seat, so on a mock
/// seat an example whose `infer:` or `agent:` tasks name a seat the mock
/// cannot stand in for is refused before anything is staged, exit 3, naming
/// those tasks (#1593 · `pinned_seat_refusal`).
/// On a FAILED run with NO override, a rescue tip keyed on the
/// failure KIND is printed to stderr (#145: the mock-preview nudge for
/// infer/provider failures · the real missing dependency for an exec
/// `program not found`) · the original exit code is returned unchanged.
#[must_use]
#[allow(clippy::fn_params_excessive_bools)] // the run trio, verbatim (two switches)
pub fn example(
    slug: &str,
    model_flag: Option<&str>,
    access_pin: Option<&str>,
    vars: &[String],
    (quiet, no_progress): (bool, bool),
    max_cost_usd: Option<f64>,
    (answers, resume): (&[String], Option<&std::path::Path>),
    theme: Theme,
) -> u8 {
    // V5 seat law (RAMS-4): the raw --model flag resolves here — bare =
    // the mock rehearsal (no model call · other effects stay real) ·
    // `self` = the example's own seat.
    let model_override = crate::verbs::examples::rehearsal_seat(model_flag);
    let Some(yaml) = nika_pack::example(slug) else {
        eprintln!("unknown example `{slug}` — bare `nika try` names the embedded set");
        return exit::FILE;
    };
    let mut run_vars = vars.to_vec();
    run_vars.extend(nika_onboard::rehearsal::supplied_vars(slug, vars));
    // #1593 · a task's own `model:` outranks the mock seat: refused before any call.
    let self_carry = own_seat_carry(access_pin, vars, max_cost_usd, (answers, resume));
    if let Some(refusal) = pinned_seat_refusal(slug, yaml, model_override, &run_vars, &self_carry) {
        eprintln!("{refusal}");
        return exit::ENV;
    }
    // Pin `--resume` to the operator cwd before the room chdir.
    let operator_cwd = std::env::current_dir().ok();
    let resume_req = try_gate_request(answers, resume, operator_cwd.as_deref());
    let (path, room_lease, scratch) = match stage_room(slug, yaml) {
        Ok(pair) => pair,
        Err(code) => return code,
    };
    let (mode, theme) = example_mode(quiet, no_progress, theme);
    if mode == RenderMode::Live {
        example_predisplay(slug, yaml, theme);
    }
    let carry = try_carry(
        model_flag,
        access_pin,
        vars,
        max_cost_usd,
        (answers, resume),
    );
    let verdict = run_verdict(
        &path.to_string_lossy(),
        false,
        None,
        theme,
        mode,
        false,
        model_override,
        access_pin,
        super::inputs::InputBindings::Rehearsal(&run_vars, &carry),
        resume_req.as_ref(),
        // No run journal: the example is staged to a TEMP file — `.nika/
        // traces/` belongs to workspace runs (the same drive underneath,
        // deliberately disabled here). `--resume` still reads the path
        // the operator named (pinned to their cwd above).
        true,
        // Examples always run whole (tiny by design · no scoping surface).
        None,
        false,
        max_cost_usd,
        // An example runs a TEMP-staged file, not a workspace run — the
        // workspace's trace store is not this invocation's to collect.
        true,
        false, // examples are engine-staged content — unsigned-tolerant
        nika_cli_host::lane::RunHostOptions::default().with_door(nika_cli_host::lane::RunDoor::Try),
    );
    example_epilogue(
        slug,
        yaml,
        &verdict,
        model_override.is_some(),
        (mode, theme),
    );
    // Leave the room as we found it — the rehearsal is isolated, not
    // a relocation of the operator's session. Dropping the lease restores
    // the directory AND releases it for the next chdir site; the explicit
    // drop is here so the release is a readable step rather than an
    // end-of-scope accident.
    drop(room_lease);
    drop(scratch);
    verdict.code
}

/// What a finished rehearsal prints under its card, on stderr (stdout
/// contracts untouched): the rescue tip a failure earns, then the one
/// adoption line. Split from [`example`] under the 100-line fn law.
fn example_epilogue(
    slug: &str,
    yaml: &str,
    verdict: &RunVerdict,
    override_given: bool,
    (mode, theme): (RenderMode, Theme),
) {
    // The example's own envelope model — what we suggest overriding when a
    // run fails offline. A parse miss leaves it empty (the infer tip then
    // never fires · the run already surfaced the real finding).
    let model = example_model(yaml);
    if let Some(tip) = example_tip(slug, verdict, override_given, &model) {
        eprintln!("\n  {tip}");
    }
    // The showroom hands over the keys: a green run earns the ONE
    // adoption line (stderr — stdout contracts untouched).
    //
    // Plain is INCLUDED on purpose. It is the piped/CI default, which is
    // to say it is what an agent sees when it runs this for someone —
    // and the kit's whole premise is that an agent runs it for someone.
    // Gating on Live stripped the only next step exactly where the
    // reader had no other guidance (measured 2026-08-03, first-run
    // review: the TTY lane ends on "make it yours", the piped lane ended
    // on "not a real answer" and nothing else). Quiet stays out: it
    // promises the compact verdict card and errors, nothing more.
    if mode != RenderMode::Quiet {
        let clean = slug.strip_suffix(".nika").unwrap_or(slug);
        eprintln!(
            "\n  {}",
            crate::display::vocab::hint(theme, "rehearsal", &try_own_file_line(clean))
        );
    }
}

/// Live / plain / quiet plus the accent/heat pair the TTY lane needs.
fn example_mode(quiet: bool, no_progress: bool, mut theme: Theme) -> (RenderMode, Theme) {
    let mode = if quiet {
        RenderMode::Quiet
    } else if !no_progress && std::io::IsTerminal::is_terminal(&std::io::stdout()) {
        RenderMode::Live
    } else {
        RenderMode::Plain
    };
    theme.accents = mode == RenderMode::Live;
    theme.heat = theme.accents && theme.color && crate::verbs::truecolor_env();
    (mode, theme)
}

/// The pre-display (TTY only): the SOURCE before the run — an example
/// is a teaching artifact, and the lesson reads better before the
/// tokens than after. Dim-framed, verbatim (the comments ARE the
/// curriculum); pipes keep their exact bytes.
fn example_predisplay(slug: &str, yaml: &str, theme: Theme) {
    let file = format!("{}.nika", slug.strip_suffix(".nika").unwrap_or(slug));
    println!(
        "{} {} {}",
        theme.logo(),
        theme.paint(crate::display::theme::Role::Strong, &file),
        theme.paint(
            crate::display::theme::Role::Dim,
            "— the source, then the run"
        ),
    );
    // Trim the machine boilerplate (SPDX · schema modeline · their
    // trailing blank) — the lesson starts at the title comment.
    let mut started = false;
    for line in yaml.lines() {
        let t = line.trim_start_matches(['#', ' ']);
        if !started
            && (t.starts_with("SPDX") || t.starts_with("yaml-language-server") || t.is_empty())
        {
            continue;
        }
        started = true;
        println!(
            "  {} {line}",
            theme.paint(crate::display::theme::Role::Dim, "│")
        );
    }
    println!();
}

/// The example's envelope `model:` string (empty when the YAML has no
/// model or won't parse). Best-effort — drives only the mock-preview hint
/// decision, never the run itself.
fn example_model(yaml: &str) -> String {
    nika_schema::parse(
        yaml,
        nika_schema::FileId::new(0),
        nika_schema::ParseMode::Strict,
    )
    .ok()
    .and_then(|wf| wf.model.map(|m| m.value))
    .unwrap_or_default()
}

/// The rescue tip under a FAILED example, keyed on the failure KIND
/// (#145 · the exit code alone misdirected: an example that carries BOTH
/// a model and exec tasks used to earn the mock-model nudge on a missing
/// binary — a swap that cannot conjure the program). `None` = say
/// nothing: success · pause · pre-run refusals · an explicit `--model`
/// override · failure classes neither a model swap nor an install would
/// rescue. Pure · so the policy is unit-tested without staging or
/// running anything.
#[must_use]
fn example_tip(
    slug: &str,
    verdict: &RunVerdict,
    override_given: bool,
    model: &str,
) -> Option<String> {
    if verdict.code == exit::OK {
        return None;
    }
    let failure = verdict.failure.as_ref()?;
    // A confinement refusal does not establish that a tool is absent.
    // Keep the original finding and name only the example dependency.
    if failure.code == "NIKA-SEC-001"
        && let Some(hint) = nika_pack::try_recover_hint(slug)
    {
        let slug = slug.strip_suffix(".nika").unwrap_or(slug);
        return Some(format!(
            "tip: this example calls `{}` inside its declared sandbox; inspect the refusal above.\n        authoring skeletons: nika compile --list (example: {slug})",
            hint.missing
        ));
    }
    if override_given {
        return None;
    }
    // Infer/provider failures — the "no local model running" case: the
    // mock preview is the bare `nika try` (the funnel's highest-intent P0).
    // It replaces the model only, so the tip never promises « offline »
    // (#1605 · a step that fetches still reaches its host).
    if failure.code.starts_with("NIKA-INFER-") {
        if model.is_empty() || model == "mock/echo" {
            return None;
        }
        return Some(format!(
            "tip: no local model running? preview this example on the mock model →\n        nika try {slug}"
        ));
    }
    // A missing program — name the REAL dependency (the ✖ line above
    // carries the code; this states the way out).
    if failure.code == "NIKA-EXEC-002" {
        let program = failure
            .message
            .split("program not found: ")
            .nth(1)
            .map(str::trim)
            .filter(|p| !p.is_empty());
        return Some(match program {
            Some(p) => format!(
                "tip: this example shells out to `{p}` — not found on this machine;\n        install it, or browse the other examples → nika try"
            ),
            None => "tip: this example shells out to a program this machine does not \
                     have\n        (the ✖ line names it) — install it, or browse → nika try"
                .to_owned(),
        });
    }
    None
}

#[cfg(test)]
mod tests;
