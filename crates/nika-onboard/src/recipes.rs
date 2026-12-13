// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Project recipes — curated SETS over the embedded single-file
//! templates. A recipe never carries YAML of its own: every workflow it
//! scaffolds is an embedded template through the same `stamp` the `new`
//! wizard uses (id from the file name · model only where the skeleton
//! takes one), so the own-corpus law (#261 — a fresh scaffold audits
//! clean) is inherited, never re-proven here.

use std::path::Path;

use crate::bootstrap;

/// One project recipe: a name the wizard lists, a tagline, and the
/// `(template, destination, workflow-id)` rows it scaffolds under the
/// project dir. The id is EXPLICIT because the numbered teaching
/// filenames (`01-…`) would derive an id starting with a digit — and a
/// kebab workflow id must open on a letter (the schema's own law).
pub(crate) struct Recipe {
    pub name: &'static str,
    pub tagline: &'static str,
    pub workflows: &'static [(&'static str, &'static str, &'static str)],
}

/// The recipe register (wizard order — the agentic curriculum leads
/// because founding an agentic project is the verb's whole point;
/// `starter` keeps the one-bootstrap-workflow flow; `minimal` is the
/// briefs-only floor, today's `--yes` shape).
pub(crate) const RECIPES: [Recipe; 5] = [
    Recipe {
        name: "agentic",
        tagline: "learn the 4 patterns — chain · fan-out · gate · agent loop",
        workflows: &[
            ("chain", "workflows/01-hello-chain.nika", "hello-chain"),
            (
                "fanout",
                "workflows/02-parallel-fanout.nika",
                "parallel-fanout",
            ),
            ("gate-and-act", "workflows/03-gated-ship.nika", "gated-ship"),
            ("agent-loop", "workflows/04-agent-loop.nika", "agent-loop"),
        ],
    },
    Recipe {
        name: "starter",
        tagline: "one bootstrap workflow — the three-question flow",
        workflows: &[],
    },
    Recipe {
        name: "ship",
        tagline: "ship safely — human-gated release · docker report",
        workflows: &[
            (
                "human-gated-ship",
                "workflows/01-gated-release.nika",
                "gated-release",
            ),
            (
                "docker-report",
                "workflows/02-docker-report.nika",
                "docker-report",
            ),
        ],
    },
    Recipe {
        name: "content",
        tagline: "make content — website brief · media asset pack",
        workflows: &[
            (
                "website-brief",
                "workflows/01-website-brief.nika",
                "website-brief",
            ),
            (
                "media-asset-pack",
                "workflows/02-media-asset-pack.nika",
                "media-asset-pack",
            ),
        ],
    },
    Recipe {
        name: "minimal",
        tagline: "briefs only — no workflows",
        workflows: &[],
    },
];

/// Look a recipe up by name (the `--recipe` flag arrives as a clap
/// `ValueEnum` string; the wizard arrives with a menu index — both end
/// here).
pub(crate) fn recipe(name: &str) -> Option<&'static Recipe> {
    RECIPES.iter().find(|r| r.name == name)
}

/// Does any workflow in this recipe take the wizard's model answer
/// (a top-level `model:` line)? Decides whether the model question
/// fires at all — asking and not stamping would promise what the files
/// don't carry (the `new` wizard's own law).
pub(crate) fn takes_model(r: &Recipe) -> bool {
    r.workflows
        .iter()
        .any(|(tpl, _, _)| nika_pack::template(tpl).is_some_and(bootstrap::template_takes_model))
}

/// Materialize a recipe's workflows under `dir` — template VERBATIM
/// through `stamp` (id from the destination stem · model only where the
/// skeleton takes one) — plus the generated `workflows/README.md` index
/// (the curriculum's clear path: what each file teaches, in order, with
/// its check/run commands). An existing file is SKIPPED unless `force`;
/// a write failure is carried, never panicked.
pub(crate) fn scaffold(
    dir: &str,
    r: &Recipe,
    model: Option<&str>,
    force: bool,
) -> Vec<(String, ScaffoldStatus)> {
    let mut out: Vec<(String, ScaffoldStatus)> = r
        .workflows
        .iter()
        .map(|(tpl, rel, id)| {
            let dest = Path::new(dir).join(rel).to_string_lossy().into_owned();
            (
                dest.clone(),
                scaffold_one(dir, tpl, &dest, id, model, force),
            )
        })
        .collect();
    if !r.workflows.is_empty() {
        let dest = Path::new(dir)
            .join("workflows/README.md")
            .to_string_lossy()
            .into_owned();
        let status = lay(dir, &dest, force, || readme(dir, r));
        out.push((dest, status));
    }
    out
}

/// Write one scaffold file inside the project (`crate::confine`), unless
/// it is there and `force` is off. A link or a folder leading outside is a
/// refusal, carried like a write failure.
fn lay(dir: &str, dest: &str, force: bool, body: impl FnOnce() -> String) -> ScaffoldStatus {
    let (root, target) = (Path::new(dir), Path::new(dest));
    match crate::confine::occupied(root, target) {
        Err(e) => ScaffoldStatus::Failed(e.to_string()),
        Ok(true) if !force => ScaffoldStatus::Skipped,
        Ok(_) => match crate::confine::write(root, target, body().as_bytes()) {
            Ok(()) => ScaffoldStatus::Created,
            Err(e) => ScaffoldStatus::Failed(e.to_string()),
        },
    }
}

/// The curriculum index — GENERATED from the recipe table + each
/// template's own `# TEMPLATE ·` header (one source, marked generated),
/// with the run command each file laid under `dir` takes.
fn readme(dir: &str, r: &Recipe) -> String {
    let mut s = format!(
        "# workflows — the `{}` set\n\n> Scaffolded by `nika init` (generated — regenerate by re-running\n> `nika init --recipe {}` with `--force`). {}\n\nRead them in order — each file teaches one pattern; the `# SLOT:`\nlines are yours to fill.\n\n",
        r.name, r.name, r.tagline,
    );
    for (i, (tpl, rel, _)) in r.workflows.iter().enumerate() {
        let tag = nika_pack::template(tpl)
            .map(|b| crate::bootstrap::tagline(tpl, b))
            .unwrap_or_default();
        let file = rel.strip_prefix("workflows/").unwrap_or(rel);
        let run = index_run(dir, rel);
        let _ = std::fmt::Write::write_fmt(
            &mut s,
            format_args!(
                "## {} · {file}\n\n{tag}\n\n```sh\nnika check {rel}\n{run}\n```\n\n",
                i + 1,
            ),
        );
    }
    s.push_str("Every finding teaches: `nika explain NIKA-XXXX`. The full contract\nlives in `AGENTS.md` at the repo root.\n");
    s
}

/// The seat a plain `nika init` stamps on the lesson it founds around: the
/// offline rehearsal, which answers on any machine with no key and no
/// server. `nika compile hello` emits the same seat (#1644).
pub(crate) const REHEARSAL_SEAT: &str = "mock/echo";

/// Whether the workflow at `path` inside `root` names [`REHEARSAL_SEAT`]
/// as its own envelope `model:`, a literal. `--model mock/echo` replaces
/// that seat only, so on such a file it changes nothing. The file is read
/// as every read of the project is ([`crate::confine::read_text`]): bounded,
/// never waiting, never through a link at its name. A file that cannot be
/// read that way or parsed, names another seat, or templates its seat does
/// not qualify: the override still changes what it runs on.
pub(crate) fn own_seat_is_the_rehearsal(root: &Path, path: &Path) -> bool {
    crate::confine::read_text(root, path, crate::confine::READ_CAP)
        .ok()
        .flatten()
        .is_some_and(|source| {
            nika_schema::parse(
                &source,
                nika_schema::FileId::new(0),
                nika_schema::ParseMode::Lenient,
            )
            .is_ok_and(|wf| wf.model.is_some_and(|m| m.value == REHEARSAL_SEAT))
        })
}

/// The index's run command for the workflow laid at `rel` under `dir`, by
/// the rule of the init hand-off: bare when the file's own seat is
/// [`REHEARSAL_SEAT`] (see [`own_seat_is_the_rehearsal`]), with the
/// override otherwise. The index stays in the project, so its comment
/// says what the file was laid on, not what it holds later.
fn index_run(dir: &str, rel: &str) -> String {
    let root = Path::new(dir);
    if own_seat_is_the_rehearsal(root, &root.join(rel)) {
        format!(
            "nika run {rel}   # laid on {REHEARSAL_SEAT}, runs its own model: line; task model pins, tools and effects remain real"
        )
    } else {
        format!(
            "nika run {rel} --model {REHEARSAL_SEAT}   # simulated envelope inference; tools and effects remain real"
        )
    }
}

/// Materialize ONE embedded example under `dir` — VERBATIM (a lesson,
/// complete: no SLOTs, no stamp) — plus the single-entry generated
/// index. The same skip/force law as the recipe sets.
pub(crate) fn scaffold_example(
    dir: &str,
    slug: &str,
    force: bool,
) -> Vec<(String, ScaffoldStatus)> {
    scaffold_lesson(dir, slug, force, Lesson::Verbatim)
}

/// The founding lesson of a plain `nika init` (no `--example`, no
/// `--recipe`), stamped on [`REHEARSAL_SEAT`] so its first run answers on
/// this machine. `--example` keeps a lesson verbatim, its own seat included.
pub(crate) fn scaffold_founding(
    dir: &str,
    slug: &str,
    force: bool,
) -> Vec<(String, ScaffoldStatus)> {
    scaffold_lesson(dir, slug, force, Lesson::Rehearsal)
}

/// How an embedded lesson lands under `workflows/`.
#[derive(Clone, Copy)]
enum Lesson {
    /// `--example <slug>`: the pack's file, byte for byte.
    Verbatim,
    /// A plain `nika init`: the lesson on [`REHEARSAL_SEAT`].
    Rehearsal,
}

impl Lesson {
    /// The file laid at `rel` (project-relative) from the pack's `pack`.
    fn body(self, pack: &str, rel: &str) -> String {
        match self {
            Self::Verbatim => pack.to_owned(),
            Self::Rehearsal => rehearsal(pack, rel),
        }
    }

    /// The scripted command that lays this same file again.
    fn again(self, clean: &str) -> String {
        match self {
            Self::Verbatim => format!("nika init --example {clean}"),
            Self::Rehearsal => "nika init --yes".to_owned(),
        }
    }
}

/// The lesson lines that describe its seat, each by its opening words, and
/// the line that replaces each on [`REHEARSAL_SEAT`]. The answer line is
/// written out, not computed: it is what the mock returns for the prompt the
/// pack lesson ships (`mock(<model>) · <last user message>`), as
/// `--output json` prints it, and an end-to-end test of `nika init` runs
/// that command and compares.
const REHEARSAL_SAYS: [(&str, &str); 3] = [
    (
        "#   - `model:` ·",
        "#   - `model:` · the offline rehearsal · no API key, nothing leaves the machine",
    ),
    (
        "      # A short greeting on the ",
        "      # A short greeting on the offline rehearsal seat does not need a",
    ),
    (
        "#   → ",
        r#"#   → {"greeting":"mock(echo) · Say hello in French, in one short sentence."}"#,
    ),
];

/// The command lines that run the lesson, by opening words: each runs the
/// founded file at its own path, with the lesson's flags.
const RUN_LINES: [&str; 2] = ["# Run · nika run ", "#   nika run "];

/// A lesson on [`REHEARSAL_SEAT`], laid at `rel`, whose comments say what
/// this file is. Lines are matched by their opening words only, and each
/// matched line is replaced whole:
///
/// - the top-level `model:` line, stamped as every scaffold stamps one;
/// - the `# Needs ·` line and every `#   ` line right after it: the
///   paragraph that named the engine of the pack's seat;
/// - the [`REHEARSAL_SAYS`] lines: the `` `model:` `` bullet, the seat named
///   in the `max_tokens:` note and the example answer;
/// - the [`RUN_LINES`], whose first word after the opening is the pack's
///   path.
///
/// Every other line is copied as the lesson has it. The stamp reads no more
/// of a line than its opening words, so on its own it would replace a
/// reworded line and swallow a line added to that paragraph without a sound.
/// The founding witness is what notices: it holds the pack lesson's exact
/// lines for each replacement, requires each to occur once, and compares
/// every line of the founded file.
fn rehearsal(body: &str, rel: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut needs = false;
    for line in body.lines() {
        // The paragraph runs on in lines indented under its `#`.
        if needs && line.starts_with("#   ") {
            continue;
        }
        needs = line.starts_with("# Needs ·");
        if needs {
            out.push_str(
                "# Needs · nothing: `nika init` stamped the offline rehearsal (mocked\n\
                 #   inference · no key · no server). For a real model, put one that\n\
                 #   `nika catalog` lists on the `model:` line, then check this file again.",
            );
        } else if line.starts_with("model: ") {
            out.push_str(&bootstrap::model_line(REHEARSAL_SEAT));
        } else if let Some(says) = REHEARSAL_SAYS
            .iter()
            .find_map(|&(opening, says)| line.starts_with(opening).then_some(says))
        {
            out.push_str(says);
        } else if let Some((opening, rest)) = RUN_LINES
            .iter()
            .find_map(|&opening| line.strip_prefix(opening).map(|rest| (opening, rest)))
        {
            // The first word after the opening is the pack's path.
            out.push_str(opening);
            out.push_str(rel);
            if let Some((_, flags)) = rest.split_once(' ') {
                out.push(' ');
                out.push_str(flags);
            }
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

/// One embedded example under `dir`, laid as `lesson` says, its fixtures and
/// children beside it, plus the single-entry generated index.
fn scaffold_lesson(
    dir: &str,
    slug: &str,
    force: bool,
    lesson: Lesson,
) -> Vec<(String, ScaffoldStatus)> {
    let clean = slug.strip_suffix(".nika").unwrap_or(slug);
    let base = clean.rsplit('/').next().unwrap_or(clean);
    let rel = format!("workflows/{base}.nika");
    let dest = Path::new(dir).join(&rel).to_string_lossy().into_owned();
    let Some(body) = nika_pack::example(slug) else {
        return vec![(
            dest,
            ScaffoldStatus::Failed(format!(
                "unknown example `{slug}` — bare `nika try` names the embedded set"
            )),
        )];
    };
    let status = lay(dir, &dest, force, || lesson.body(body, &rel));
    // The lesson's companions, as `nika try` stages them: the fixtures its
    // runs read from the project root, the children it invokes beside it.
    // Adds only — a file already there is never overwritten.
    let ingredients = (!matches!(status, ScaffoldStatus::Failed(_)))
        .then(|| crate::fixtures::materialize_into(body, Path::new(&dest), Path::new(dir)));
    let mut out = vec![(dest, status)];
    match ingredients {
        Some(Ok(written)) => out.extend(
            written
                .iter()
                .map(|path| (path.to_string_lossy().into_owned(), ScaffoldStatus::Created)),
        ),
        Some(Err(e)) => out.push((
            Path::new(dir)
                .join("examples")
                .join("fixtures")
                .to_string_lossy()
                .into_owned(),
            ScaffoldStatus::Failed(e.to_string()),
        )),
        None => {}
    }
    let readme_dest = Path::new(dir)
        .join("workflows/README.md")
        .to_string_lossy()
        .into_owned();
    let readme_status = lay(dir, &readme_dest, force, || {
        let tag = crate::bootstrap::tagline(clean, body);
        let again = lesson.again(clean);
        let run = index_run(dir, &rel);
        format!(
            "# workflows — founded from an example\n\n> Scaffolded by `nika init` (generated — regenerate by re-running\n> `{again}` with `--force`).\n\n## {base}.nika\n\n{tag}\n\n```sh\nnika check {rel}\n{run}\n```\n\nEvery finding teaches: `nika explain NIKA-XXXX`. The full contract\nlives in `AGENTS.md` at the repo root.\n"
        )
    });
    out.push((readme_dest, readme_status));
    out
}

/// The per-file outcome the report speaks.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ScaffoldStatus {
    Created,
    Skipped,
    Failed(String),
}

fn scaffold_one(
    dir: &str,
    tpl: &str,
    dest: &str,
    id: &str,
    model: Option<&str>,
    force: bool,
) -> ScaffoldStatus {
    let Some(body) = nika_pack::template(tpl) else {
        // A recipe naming a template the pack doesn't carry is a table
        // bug — surfaced honestly, pinned by the own-corpus test below.
        return ScaffoldStatus::Failed(format!("unknown template `{tpl}`"));
    };
    lay(dir, dest, force, || {
        let stamp_model = model.filter(|_| bootstrap::template_takes_model(body));
        // A recipe file lives under `workflows/` and runs from the REPO
        // root — the skeleton's repo-root README default would miss in a
        // freshly founded (empty) directory, so the scaffold points it at
        // the index THIS scaffold writes: the curriculum's first run
        // summarizes its own curriculum, green in any directory `init`
        // just founded.
        bootstrap::stamp(body, id, stamp_model)
            .replace("\"./README.md\"", "\"./workflows/README.md\"")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every recipe workflow names a template the pack actually embeds —
    /// the table cannot rot silently when the pack set moves.
    #[test]
    fn every_recipe_template_exists_in_the_pack() {
        for r in &RECIPES {
            for (tpl, dest, id) in r.workflows {
                assert!(
                    nika_pack::template(tpl).is_some(),
                    "recipe `{}` names unknown template `{tpl}`",
                    r.name
                );
                assert!(
                    dest.starts_with("workflows/") && nika_source::is_canonical_program_path(dest),
                    "recipe `{}` dest `{dest}` breaks the layout law",
                    r.name
                );
                assert!(
                    id.chars().next().is_some_and(|c| c.is_ascii_lowercase()),
                    "recipe `{}` id `{id}` must open on a letter (kebab law)",
                    r.name
                );
            }
        }
    }

    /// The own-corpus law, inherited: every workflow every recipe can
    /// scaffold parses AND checks clean (stamped id · no model or the
    /// offline mock — exactly what the non-interactive path writes).
    #[test]
    fn every_recipe_scaffold_audits_clean() {
        for r in &RECIPES {
            let dir =
                std::env::temp_dir().join(format!("nika-recipe-{}-{}", r.name, std::process::id()));
            std::fs::remove_dir_all(&dir).ok();
            std::fs::create_dir_all(&dir).expect("mkdir");
            let out = scaffold(dir.to_str().expect("utf8"), r, None, false);
            let readme_rows = usize::from(!r.workflows.is_empty());
            assert_eq!(out.len(), r.workflows.len() + readme_rows);
            for (path, status) in &out {
                assert_eq!(*status, ScaffoldStatus::Created, "{path}");
                if path.ends_with("README.md") {
                    let body = std::fs::read_to_string(path).expect("written");
                    assert!(body.contains("generated"), "the index says what it is");
                    assert!(body.contains("nika check workflows/"), "{body}");
                    continue;
                }
                let body = std::fs::read_to_string(path).expect("written");
                let wf = nika_schema::parse(
                    &body,
                    nika_schema::FileId::new(0),
                    nika_schema::ParseMode::Strict,
                )
                .expect("recipe scaffold parses");
                // The own-corpus law as #1066 amended it: a fresh
                // scaffold may refuse for its OWN unfilled slots (the
                // invitation to fill them) and for nothing else.
                let report = nika_check::check(&wf);
                assert!(
                    report.is_clean()
                        || report.findings.iter().all(|f| f.kind == "slot")
                            && !report.slot_findings.is_empty(),
                    "{path}: a fresh recipe scaffold FAILS its own audit for something \
                     other than its unfilled slots (own-corpus law)"
                );
            }
            std::fs::remove_dir_all(&dir).ok();
        }
    }

    /// `nika init --example <slug>` founds a project its lesson can run in:
    /// for EVERY catalog entry, each fixture the body names lands under the
    /// project root, where its runs resolve `examples/fixtures/…`. A loop
    /// over the whole corpus, so the next fixture-reading job inherits the
    /// pin (0.123.0 founded 19 lessons whose first run could not read them).
    #[test]
    fn every_example_scaffold_takes_its_fixtures_along() {
        let mut fixture_lessons = 0;
        for slug in nika_pack::example_slugs() {
            let body = nika_pack::example(&slug).expect("catalog body");
            let dir = std::env::temp_dir().join(format!(
                "nika-example-scaffold-{}-{}",
                std::process::id(),
                slug.replace('/', "-")
            ));
            std::fs::remove_dir_all(&dir).ok();
            std::fs::create_dir_all(&dir).expect("mkdir");
            let rows = scaffold_example(dir.to_str().expect("utf8"), &slug, false);
            assert!(
                rows.iter().all(|(_, s)| *s == ScaffoldStatus::Created),
                "{slug}: {rows:?}"
            );
            let prefixes = crate::fixtures::fixture_prefixes(body);
            fixture_lessons += usize::from(!prefixes.is_empty());
            for p in &prefixes {
                assert!(
                    dir.join("examples").join("fixtures").join(p).exists(),
                    "{slug}: `examples/fixtures/{p}` is missing at the project root"
                );
            }
            std::fs::remove_dir_all(&dir).ok();
        }
        assert!(
            fixture_lessons >= 3,
            "the corpus carries fixture-reading jobs; the law must bite: {fixture_lessons}"
        );
    }

    /// A composition lesson founds with the child it invokes beside it
    /// (`workflow: "./10-compose-child.nika"` resolves from the parent's
    /// folder), reported as a created row; 0.123.0 founded it without the
    /// child and its own audit refused NIKA-COMP-001.
    #[test]
    fn a_compose_lesson_founds_with_its_child_beside_it() {
        let dir = std::env::temp_dir().join(format!("nika-example-child-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).expect("mkdir");
        let rows = scaffold_example(dir.to_str().expect("utf8"), "10-compose-pipeline", false);
        let child = dir.join("workflows").join("10-compose-child.nika");
        assert_eq!(
            std::fs::read_to_string(&child).expect("the child is beside its parent"),
            nika_pack::example("10-compose-child").expect("pack child"),
            "the child is the pack's lesson, verbatim"
        );
        assert!(
            rows.iter()
                .any(|(path, s)| Path::new(path) == child && *s == ScaffoldStatus::Created),
            "the child rides the report: {rows:?}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A lesson that only NAMES a child in a comment founds without it:
    /// `15-compose-self-check` cites `./10-compose-child.nika` in its
    /// header and invokes no workflow, so init writes the lesson and its
    /// index and nothing else (it used to write and audit the child).
    #[test]
    fn a_child_named_only_in_a_comment_is_not_founded() {
        let dir = std::env::temp_dir().join(format!("nika-example-comment-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).expect("mkdir");
        let rows = scaffold_example(dir.to_str().expect("utf8"), "15-compose-self-check", false);
        assert!(
            !dir.join("workflows").join("10-compose-child.nika").exists(),
            "no child file for a comment: {rows:?}"
        );
        let written: Vec<&str> = rows
            .iter()
            .filter_map(|(path, _)| Path::new(path).file_name()?.to_str())
            .collect();
        assert_eq!(
            written,
            ["15-compose-self-check.nika", "README.md"],
            "the lesson and its index, nothing more: {rows:?}"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Re-running a recipe skips what exists (the human keeps the hand).
    #[test]
    fn rerun_skips_existing_workflows() {
        let r = recipe("ship").expect("registered");
        let dir = std::env::temp_dir().join(format!("nika-recipe-rerun-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).expect("mkdir");
        let d = dir.to_str().expect("utf8");
        scaffold(d, r, None, false);
        let again = scaffold(d, r, None, false);
        assert!(again.iter().all(|(_, s)| *s == ScaffoldStatus::Skipped));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The model question only fires for recipes whose skeletons take a
    /// top-level model — and both kinds exist in the register.
    #[test]
    fn takes_model_splits_the_register() {
        let kinds: Vec<bool> = RECIPES.iter().map(takes_model).collect();
        assert!(kinds.contains(&true), "some recipe takes a model");
        assert!(
            !takes_model(recipe("minimal").expect("registered")),
            "minimal takes none"
        );
    }

    #[test]
    fn agentic_leads_and_covers_the_four_patterns() {
        assert_eq!(RECIPES[0].name, "agentic", "the curriculum leads");
        let templates: Vec<&str> = RECIPES[0].workflows.iter().map(|(t, _, _)| *t).collect();
        assert_eq!(
            templates,
            ["chain", "fanout", "gate-and-act", "agent-loop"],
            "chain → fan-out → gate → agent, the teaching order"
        );
    }
}
