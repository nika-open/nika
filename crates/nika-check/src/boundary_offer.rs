// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The tightest boundary, offered when the declared one is wider.
//!
//! Split out of `lib.rs` under the ADR-023 1,500-LOC ceiling — the
//! `retired.rs` / `lift.rs` / `for_each.rs` precedent. The hint and the
//! three guards that make it safe are one subject; they live together.

use crate::effective::EffectivePermits;
use crate::hints::Hint;
use std::collections::BTreeSet;

/// The tightest `fs` boundary the body needs, OFFERED when the declared
/// one is wider.
///
/// The engine already derives it. `--infer-permits` computes the minimal
/// block, the report carries it as `permits.needed`, and a green check
/// prints neither. So a file granting `read: ["./**"]` to reach one file
/// audits exactly like the file granting that one path — same PERMITS
/// line, same hints. Only the risk grade moves, one word, with no reason
/// beside it and no repair.
///
/// This hint is the repair. It never guesses: it compares the declared
/// set against the derived one and offers the derived one verbatim.
///
/// THE GUARD IS A TYPE, NOT CARE. It fires only when the derivation is
/// COMPLETE on every face. Measured 2026-08-20: a workflow with one
/// static read and one computed read derives `needed.fs.read` holding
/// the static path ALONE, with the dynamic one in a prose note. Offering
/// that as the tightest boundary would break the run — the worst thing a
/// hint can do. `PartialFaces` makes that case unreachable by type.
///
/// It also stays silent when the declared set does not COVER what the
/// body needs: that is an escape, and `capability_escapes` owns it. A
/// hint that fires on a file already refusing would be noise on top of a
/// finding.
/// Whether one grant already admits everything another admits — used to
/// drop an entry the offer would otherwise repeat under a broader one.
/// Conservative: only the `**` suffix form is folded, because that is the
/// one the derivation actually emits twice.
fn covers(broad: &str, narrow: &str) -> bool {
    broad
        .strip_suffix("/**")
        .is_some_and(|root| narrow.starts_with(&format!("{root}/")))
}

/// Drop every entry another entry in the same set already admits. The
/// derivation emits a walk root beside the literals under it, so folding
/// is what makes the offer PASTEABLE — and folding both sides is what
/// makes the comparison honest.
fn fold(set: &BTreeSet<String>) -> BTreeSet<String> {
    set.iter()
        .filter(|entry| {
            !set.iter()
                .any(|other| other != *entry && covers(other, entry))
        })
        .cloned()
        .collect()
}

/// The whole `permits` hint lane, and the affirmative statement it reads.
///
/// ONE call from `check`, which sits exactly at the 100-line function cap
/// with zero headroom — so this replaces the `legal_zero_hint` line rather
/// than adding beside it, and hands back the statement the report needs.
/// Two concerns, one lane: both answer « what does this file's boundary
/// look like », one when it is absent and one when it is too wide. It
/// reads the flow facts and the escapes the check computed: the report's
/// permits statement comes from one inference over the check's own flow
/// facts, and the certificate keeps its own
/// [`infer`](crate::permits_infer::infer).
pub(super) fn lane(
    wf: &nika_schema::raw::RawWorkflow,
    flow: &crate::flow::FlowFacts,
    escapes: &[crate::CapabilityEscape],
    judged: bool,
    hints: &mut Vec<Hint>,
) -> EffectivePermits {
    let escapes_empty = escapes.is_empty();
    let effective = crate::effective::collect(wf, flow);
    // A read the derivation cannot pin (a rendered `vision:` file or `nika:read`
    // path) is the run's to judge, so the body is not pure compute whatever the
    // escape scan saw (spec 02 §Vision inputs): no legal-zero claim then. The
    // check card's PERMITS rung reads the same predicate.
    // A project file (`prompt` / `system` / `schema` `{ file: }`) is read under
    // `permits.fs.read` (spec 02 §Project files): `permits: {}` would refuse it.
    let pure =
        effective.is_pure_compute(escapes_empty) && nika_schema::project_file_refs(wf).is_empty();
    crate::hints::legal_zero_hint(wf, pure, judged, hints);
    if judged && escapes_empty {
        offer_tightest(&effective, hints);
    }
    // An `exec:` host only the run resolves is named before it, unless `*` admits every host;
    // with no block, the zero-authority refusal owns the repair (no double-teaching).
    let silent = (effective.declared.as_ref()).is_none_or(|p| {
        (p.net.as_ref()).is_some_and(|net| net.http.iter().any(|entry| entry == "*"))
    });
    if !silent {
        for (task, note) in crate::permits_infer::exec_computed_hosts(wf, flow) {
            hints.push(crate::hints::hint("permits", &task, note));
        }
    }
    effective
}

/// How an offer to narrow one face of `permits.fs` opens.
fn opening(face: &str) -> String {
    format!("`permits.fs.{face}` is wider than the body needs")
}

/// Take back the offer to narrow `face`: on this disk the body needs an entry nothing in the file
/// spells, so the paths the file spells are not the tightest boundary it runs under.
pub(crate) fn withdraw(hints: &mut Vec<Hint>, face: &str) {
    let opening = opening(face);
    hints.retain(|hint| hint.kind != "permits" || !hint.advice.starts_with(&opening));
}

fn offer_tightest(permits: &EffectivePermits, hints: &mut Vec<Hint>) {
    if permits.partial.any() {
        return;
    }
    // AN EXEC MAKES THE FS DERIVATION UNKNOWABLE, not merely partial.
    // A subprocess reads whatever the OS lets it, and none of that is in
    // the file, so `needed.fs` describes the BUILTINS alone. Measured
    // 2026-08-20 on a real ledger workflow: it declares `read: ["./**"]`
    // with a comment saying why — without it the jail refuses to open the
    // very script the leg was told to launch (126) — and this hint, before
    // the guard, offered to narrow it to two paths. That advice breaks
    // every leg in the file.
    //
    // `partial` cannot express it: a literal argv IS pinnable, so the
    // inference is complete about what it models and silent about what a
    // shell does next. The honest posture is to say nothing at all while
    // any program can run.
    if !matches!(
        permits.needed.exec.as_ref(),
        None | Some(nika_cap::ExecPermit::No)
    ) {
        return;
    }
    let Some(declared) = permits.declared.as_ref() else {
        return;
    };
    let (Some(dfs), Some(nfs)) = (declared.fs.as_ref(), permits.needed.fs.as_ref()) else {
        return;
    };
    // BOTH SIDES NORMALIZE BEFORE THEY ARE COMPARED. The derivation emits
    // a leading `./` (the walk root's spelling) and authors write the bare
    // form, so `config/**` and `./config/**` are the same boundary in
    // two hands. Comparing the text lectured a file whose boundary was
    // already exact — measured on a real 16-task workflow, 2026-08-20.
    // A normalizer that stops short of its fixed point is how a gate
    // starts reporting a difference that is not one.
    let bare = |p: &String| p.strip_prefix("./").unwrap_or(p).to_owned();
    for (face, dset, nset) in [
        ("read", &dfs.read, &nfs.read),
        ("write", &dfs.write, &nfs.write),
    ] {
        let dnorm: BTreeSet<String> = dset.iter().map(bare).collect();
        let nnorm: BTreeSet<String> = nset.iter().map(bare).collect();
        // FOLD BOTH SIDES BEFORE COMPARING THEM. The derivation lists a
        // walk root AND every literal under it, so an author who wrote
        // exactly the roots still differs from it, entry for entry, while
        // describing the identical boundary. Comparing the unfolded sets
        // lectured a file that had just been narrowed to the offer's own
        // answer — the offer and the test have to speak the same shape.
        let dkept = fold(&dnorm);
        let nkept = fold(&nnorm);
        if nkept.is_empty() || dkept == nkept {
            continue;
        }
        // Every needed path must already fit the declared set. If one does
        // not, the file has an ESCAPE and the finding lane owns it.
        // The SAME predicate the boundary enforces at run, never a second
        // matcher: a coverage test that disagrees with the enforcement is
        // how a hint starts advising a file into a refusal.
        let is_write = face == "write";
        let covered = nset.iter().all(|need| declared.allows_path(need, is_write));
        if !covered {
            continue;
        }
        // The offer must be PASTEABLE. The derivation lists a walk root
        // and every literal under it, so `packages/**` arrives beside
        // `packages/app/docs/**` that it already covers. A
        // reader handed nine entries where four suffice reads noise, and
        // an offer nobody pastes teaches nothing.
        let tightest = nkept
            .iter()
            .map(|p| format!("{p:?}"))
            .collect::<Vec<_>>()
            .join(", ");
        hints.push(Hint {
            kind: "permits",
            code: None,
            task: "-".to_owned(),
            advice: format!(
                "{} — the tightest \
                 boundary this file can run under is `{face}: [{tightest}]`, derived \
                 from every literal path it reaches. `nika check --infer-permits` \
                 writes the whole block; the run enforces whatever you keep",
                opening(face)
            ),
        });
    }
}

#[cfg(test)]
mod tests {
    use crate::CheckReport;
    use crate::check;
    use nika_schema::parser::{ParseMode, parse};
    use nika_schema::source::FileId;

    fn check_yaml(yaml: &str) -> CheckReport {
        let wf = parse(yaml, FileId::new(0), ParseMode::Strict).expect("parse");
        check(&wf)
    }

    /// Spec 02 §Vision inputs · an `infer:` that names a `vision:` file reads it. A rendered
    /// path under an absent block can never be admitted (the zero boundary grants no read), so
    /// check refuses it (`NIKA-AUTH-006`) and never calls the body pure compute: the legal-zero
    /// hint's advice (`permits: {}`) would still refuse the read.
    #[test]
    fn a_rendered_vision_file_is_never_called_pure_compute() {
        let r = check_yaml(
            "nika: w\nmodel: mock/echo\ninputs:\n  pic: { type: string, required: true }\ntasks:\n  a:\n    infer:\n      prompt: \"hi\"\n      max_tokens: 5\n      vision:\n        - { source: file, path: \"${{ inputs.pic }}\" }\n",
        );
        assert!(!r.is_clean(), "the empty boundary admits no read");
        assert!(
            r.capability_escapes
                .iter()
                .any(|e| e.task == "a" && e.category == "fs" && e.undeclared),
            "a rendered vision file is never called pure compute"
        );
        assert!(!r.permits.is_pure_compute(r.capability_escapes.is_empty()));
        assert!(
            !r.hints
                .iter()
                .any(|h| h.kind == "permits" && h.advice.contains("pure compute")),
            "a rendered vision file is never called pure compute"
        );
        // The pure body keeps its hint.
        let pure = check_yaml(
            "nika: w\nmodel: mock/echo\ntasks:\n  a:\n    infer: { prompt: \"hi\", max_tokens: 5 }\n",
        );
        assert!(
            pure.hints
                .iter()
                .any(|h| h.kind == "permits" && h.advice.contains("pure compute")),
            "the pure body keeps its pure-compute hint"
        );
    }

    /// Issue 1597 · a plain check names the host of an `exec:` that only the run resolves, with
    /// the note `--infer-permits` prints for it, as a `permits` hint on its task: an HTTP client
    /// handed a computed URL, and a URL whose authority a template writes. The exec egress proxy
    /// admits only `permits.net.http`, so a check silent on that host read run-ready while the
    /// run refused it. A literal URL and a grant of every host need no hint, and with no block
    /// the zero-authority refusal owns the repair.
    #[test]
    fn an_exec_host_only_the_run_resolves_is_named_before_the_run() {
        let permits_hints = |net: &str, url: &str| -> Vec<(String, String)> {
            check_yaml(&format!(
                "nika: w\ninputs:\n  url: {{ type: string, required: true }}\npermits:\n  \
                 exec: [\"curl\"]\n{net}tasks:\n  get:\n    exec: {{ command: [\"curl\", \"-s\", \
                 \"{url}\"] }}\n"
            ))
            .hints
            .iter()
            .filter(|h| h.kind == "permits")
            .map(|h| (h.task.clone(), h.advice.clone()))
            .collect()
        };
        let client = "task `get` hands `curl` a computed argument and no literal URL — the host \
                      it reaches is resolved at run, and the exec egress proxy admits only \
                      `permits.net.http`; add that host before running";
        let authority = "task `get` runs a URL whose host is computed — `net.http` cannot \
                         express 'any host'; add the resolved host(s) before running";
        for net in ["", "  net: { http: [\"api.example.com\"] }\n"] {
            for (url, note) in [
                ("${{ inputs.url }}", client),
                ("https://${{ inputs.url }}/v1", authority),
            ] {
                assert_eq!(
                    permits_hints(net, url),
                    [("get".to_owned(), note.to_owned())],
                    "{net}{url}"
                );
            }
        }
        let none: Vec<(String, String)> = Vec::new();
        let literal = "  net: { http: [\"api.example.com\"] }\n";
        assert_eq!(
            permits_hints(literal, "https://api.example.com/v1"),
            none,
            "a literal host is judged by the fit lane, never hinted"
        );
        let every_host = "  net: { http: [\"*\"] }\n";
        assert_eq!(
            permits_hints(every_host, "${{ inputs.url }}"),
            none,
            "a grant of every host admits the host the run resolves"
        );
        let absent = check_yaml(
            "nika: w\ninputs:\n  url: { type: string, required: true }\ntasks:\n  get:\n    exec: { command: [\"curl\", \"${{ inputs.url }}\"] }\n",
        );
        assert!(!absent.is_clean(), "no block is zero authority");
        assert_eq!(
            absent.hints.iter().filter(|h| h.kind == "permits").count(),
            0,
            "the zero-authority refusal owns the repair"
        );
    }

    /// The tightest boundary is OFFERED when the declared one is wider,
    /// and the three cases where offering it would be WRONG stay silent.
    ///
    /// Every guard here was taught by a real file, not imagined:
    ///   · a computed path ⇒ the derivation is partial and `needed` is a
    ///     floor (`PartialFaces`)
    ///   · a MIXED body, one static read and one computed, derives the
    ///     static path ALONE — the offer would drop a real read
    ///   · any `exec` ⇒ a subprocess reads what the OS allows and none of
    ///     it is in the file (a real ledger workflow declares `./**`
    ///     precisely so its legs can open their own script)
    #[test]
    fn the_tightest_boundary_is_offered_only_when_it_is_knowable() {
        let hint_of = |yaml: &str| {
            check_yaml(yaml)
                .hints
                .iter()
                .find(|h| h.kind == "permits" && h.advice.contains("wider than the body needs"))
                .map(|h| h.advice.clone())
        };

        // WIDER than needed · offered, and the offer names the exact path.
        let wide = hint_of(
            r#"nika: w
permits:
  fs:
    read: ["./**"]
  tools: [nika:read]
tasks:
  a:
    invoke:
      tool: nika:read
      args: { path: "./data/a.txt" }
"#,
        )
        .expect("a wider grant is offered a tighter one");
        assert!(
            // the PATH, not its spelling: the offer normalizes the
            // derivation's leading `./` to the form authors write
            wide.contains("data/a.txt") && wide.contains("read:"),
            "the offer names the derived boundary"
        );

        // ALREADY tight · nothing to say.
        assert!(
            hint_of(
                r#"nika: w
permits:
  fs:
    read: ["./data/a.txt"]
  tools: [nika:read]
tasks:
  a:
    invoke:
      tool: nika:read
      args: { path: "./data/a.txt" }
"#
            )
            .is_none(),
            "an exact boundary is not lectured"
        );
    }

    /// …and the three shapes where offering it would be WRONG stay
    /// silent. Every guard was taught by a real file, not imagined.
    #[test]
    fn the_offer_is_silent_when_the_derivation_cannot_be_trusted() {
        let hint_of = |yaml: &str| {
            check_yaml(yaml)
                .hints
                .iter()
                .find(|h| h.kind == "permits" && h.advice.contains("wider than the body needs"))
                .map(|h| h.advice.clone())
        };

        // COMPUTED path · the derivation is partial, so it stays silent.
        assert!(
            hint_of(
                r#"nika: w
inputs:
  t:
    type: string
permits:
  fs:
    read: ["./**"]
  tools: [nika:read]
tasks:
  a:
    invoke:
      tool: nika:read
      args: { path: "${{ inputs.t }}" }
"#
            )
            .is_none(),
            "a computed path silences the offer"
        );

        // MIXED · the dangerous one. `needed` holds the static path ALONE,
        // so an offer built from it would drop a read the body performs.
        assert!(
            hint_of(
                r#"nika: w
inputs:
  t:
    type: string
permits:
  fs:
    read: ["./**"]
  tools: [nika:read]
tasks:
  a:
    invoke:
      tool: nika:read
      args: { path: "./data/a.txt" }
  b:
    invoke:
      tool: nika:read
      args: { path: "${{ inputs.t }}" }
"#
            )
            .is_none(),
            "one computed read among static ones silences the whole offer"
        );

        // ANY exec · a subprocess reads what the file cannot say. The
        // ledger workflow that declares `./**` for exactly this reason:
        // without it the jail refuses to open the script the leg launches.
        assert!(
            hint_of(
                r#"nika: w
permits:
  exec: ["bash"]
  fs:
    read: ["./**"]
  tools: [nika:read]
tasks:
  a:
    exec: { command: ["bash", "x.sh"] }
  b:
    invoke:
      tool: nika:read
      args: { path: "./data/a.txt" }
"#
            )
            .is_none(),
            "an exec makes the fs derivation unknowable, not merely partial"
        );
    }
}
