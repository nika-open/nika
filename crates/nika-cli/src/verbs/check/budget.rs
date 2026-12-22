// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The ancestor `nika.yaml` `ceiling:` on `nika check`.
//!
//! `nika run` already walks up from CWD and fills `--max-cost-usd` from
//! that file (the ladder in `run::ceiling`). `nika check` priced the
//! workflow in isolation and printed « no total ceiling » / « cap it on
//! the run with --max-cost-usd » while the same tree already carried a
//! spend cap. The value is recorded in the post-run trace; this module
//! puts the same number on the pre-run surface, with its provenance
//! (#1050).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use nika_vocab::project::ProjectError;

use crate::display::theme::{Role, Theme};

/// A project-file ceiling that `nika run` from this CWD would honour.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct AmbientCeiling {
    pub usd: f64,
    pub path: PathBuf,
    pub line: Option<usize>,
    /// `path` as the walk's start reaches it (`nika.yaml`, `../nika.yaml`): the budget line names
    /// the file, not only its line (#2339).
    pub shown: String,
}

/// What the cwd can see: the ceiling that governs, the ancestor
/// `nika.yaml` this process may not read (#1547) — said, never refused —
/// and, when the workflow's own folder sits under another project file,
/// both files (#2339).
#[derive(Debug, Default)]
pub(super) struct Ambient {
    pub ceiling: Option<AmbientCeiling>,
    pub unreachable: Option<PathBuf>,
    pub elsewhere: Option<crate::verbs::run::ceiling::Elsewhere>,
}

/// Walk from `start` the same way `run::ceiling::ladder` does.
pub(super) fn at(start: &Path) -> Result<Ambient, ProjectError> {
    let found = nika_vocab::project::discover_reachable(start)?;
    let unreachable = found.unreachable.map(|(path, _)| path);
    let ceiling = found.found.and_then(|(path, project)| {
        let usd = project.ceiling?;
        let line = ceiling_line(&path);
        let shown = reached_from(start, &path);
        Some(AmbientCeiling {
            usd,
            path,
            line,
            shown,
        })
    });
    Ok(Ambient {
        ceiling,
        unreachable,
        elsewhere: None,
    })
}

/// The CWD door — identical start to `nika run` with no flag.
pub(super) fn from_cwd() -> Result<Ambient, ProjectError> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    at(&cwd)
}

/// [`from_cwd`] for `workflow`, which also names the project file its own folder sits under when
/// that is not the one a run from here takes (#2339).
///
/// # Errors
/// The project file that governs here, or the first one above the workflow or the working
/// directory that does not read or parse: `nika run` refuses the workflow under either.
pub(super) fn for_workflow(workflow: &str) -> Result<Ambient, ProjectError> {
    let mut ambient = from_cwd()?;
    refuse_unread_above(workflow)?;
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    ambient.elsewhere = crate::verbs::run::ceiling::elsewhere(&cwd, workflow);
    Ok(ambient)
}

/// Refuse the first project file the run of `workflow` cannot read. The run walks up from the
/// workflow's folder and from the working directory and reads every project file on the way
/// (ADR-157), so one that is not this folder's, or that sits above a valid one, stops it too.
fn refuse_unread_above(workflow: &str) -> Result<(), ProjectError> {
    let base = crate::verbs::workflow_base(workflow);
    let stores = nika_cli_host::oracle::withheld_stores(base);
    let Some((file, _)) = stores.unread() else {
        return Ok(());
    };
    // Read again as discovery reads it: the refusal then carries its path, its line and its fix.
    let folder = file.parent().unwrap_or(Path::new(""));
    nika_vocab::project::discover_for_folder(folder).map(|_| ())
}

/// `path` written from `start`: `nika.yaml` in it, `../nika.yaml` one folder up. The governing file
/// is found walking up from `start`, so it is always reached by climbing; any other path is shown
/// whole.
fn reached_from(start: &Path, path: &Path) -> String {
    let start = std::fs::canonicalize(start).unwrap_or_else(|_| start.to_path_buf());
    let file = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    start
        .ancestors()
        .enumerate()
        .find_map(|(up, folder)| {
            let rest = file.strip_prefix(folder).ok()?;
            Some(format!("{}{}", "../".repeat(up), rest.display()))
        })
        .unwrap_or_else(|| file.display().to_string())
}

/// Human footnote. Presence-gated: silence when no file governs spend.
pub(super) fn footnote(text: &mut String, theme: Theme, ambient: &Ambient) {
    if let Some(elsewhere) = &ambient.elsewhere {
        let _ = writeln!(
            text,
            " {} {}     [project] {}",
            theme.paint(Role::Accent, "↳"),
            theme.paint(Role::Strong, "HINT"),
            elsewhere.line(),
        );
    }
    if let Some(path) = &ambient.unreachable {
        let _ = writeln!(
            text,
            " {} {}     [project] `{}` is not readable from here — its ceiling: does not govern this check · a run caps with --max-cost-usd",
            theme.paint(Role::Accent, "↳"),
            theme.paint(Role::Strong, "HINT"),
            path.display(),
        );
    }
    let Some(c) = &ambient.ceiling else {
        return;
    };
    let where_ = provenance(c);
    let _ = writeln!(
        text,
        " {} {}   ${} ← {where_} · the run's spend cap when `--max-cost-usd` is omitted",
        theme.paint(Role::Accent, "↳"),
        theme.paint(Role::Strong, "BUDGET"),
        nika_display::vocab::usd(c.usd),
    );
}

/// Presence-gated `--json` object. `clean` does not read it.
pub(super) fn stamp_json(obj: &mut serde_json::Map<String, serde_json::Value>, ambient: &Ambient) {
    if let Some(elsewhere) = &ambient.elsewhere {
        let named = |path: &Option<PathBuf>| {
            path.as_ref()
                .map_or(serde_json::Value::Null, |p| p.display().to_string().into())
        };
        obj.insert(
            "project_elsewhere".to_owned(),
            serde_json::json!({
                "taken": named(&elsewhere.taken),
                "own": named(&elsewhere.own),
            }),
        );
    }
    if let Some(path) = &ambient.unreachable {
        obj.insert(
            "project_unreachable".to_owned(),
            serde_json::json!(path.display().to_string()),
        );
    }
    let Some(c) = &ambient.ceiling else {
        return;
    };
    let mut v = serde_json::json!({
        "max_cost_usd": c.usd,
        "source": c.path.display().to_string(),
        "via": "project",
    });
    if let Some(line) = c.line
        && let Some(o) = v.as_object_mut()
    {
        o.insert("line".to_owned(), serde_json::json!(line));
    }
    obj.insert("run_budget".to_owned(), v);
}

fn provenance(c: &AmbientCeiling) -> String {
    match c.line {
        Some(line) => format!("{}:{line}", c.shown),
        None => c.shown.clone(),
    }
}

/// 1-based line of the `ceiling:` key. Best-effort: the parser keeps
/// spans only on refusals, so a green file is re-read here.
fn ceiling_line(path: &Path) -> Option<usize> {
    let text = std::fs::read_to_string(path).ok()?;
    text.lines().enumerate().find_map(|(i, raw)| {
        let t = raw.trim_start();
        t.starts_with("ceiling:").then_some(i + 1)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // `set_current_dir` is process-global — so the lease is the CRATE's, not
    // this module's (#1192). The private `CWD_LOCK` that stood here excluded
    // only the tests below: `arm fire` took a different mutex and
    // `run --example` took none, so a test could hold this lock for its whole
    // body and still have the ground moved under it. Measured: these three
    // tests failed one CI run in four.

    fn fresh(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("nika-check-budget-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    #[test]
    fn an_ancestor_ceiling_is_the_ambient_budget() {
        let root = fresh("ancestor");
        let child = root.join("sub");
        std::fs::create_dir_all(&child).expect("mkdir");
        std::fs::write(root.join("nika.yaml"), "nika: proj\nceiling: 0.01\n").expect("seed");
        let c = at(&child)
            .expect("valid project")
            .ceiling
            .expect("walks up");
        assert_eq!(c.usd.to_bits(), 0.01f64.to_bits());
        assert_eq!(c.line, Some(2));
        assert!(c.path.ends_with("nika.yaml"), "{:?}", c.path);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_file_without_ceiling_is_silence() {
        let dir = fresh("none");
        std::fs::write(dir.join("nika.yaml"), "nika: proj\n").expect("seed");
        assert!(
            at(&dir).expect("valid project").ceiling.is_none(),
            "no ceiling → check stays silent"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_boundary_file_stops_the_walk() {
        // Same shape as the engine's own nika.yaml: a name and nothing
        // else, so a tempdir nested under /tmp cannot pick up a stray
        // ancestor ceiling.
        let dir = fresh("boundary");
        std::fs::write(dir.join("nika.yaml"), "nika: boundary\n").expect("seed");
        assert!(at(&dir).expect("valid boundary").ceiling.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_nearest_file_wins() {
        let root = fresh("nearest");
        let child = root.join("sub");
        std::fs::create_dir_all(&child).expect("mkdir");
        std::fs::write(root.join("nika.yaml"), "nika: root\nceiling: 9.99\n").expect("root");
        std::fs::write(child.join("nika.yaml"), "nika: leaf\nceiling: 0.25\n").expect("leaf");
        let c = at(&child).expect("valid project").ceiling.expect("leaf");
        assert_eq!(
            c.usd.to_bits(),
            0.25f64.to_bits(),
            "the first file on the walk governs"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_invalid_nearest_project_preserves_its_error_instead_of_inheriting() {
        let room = tempfile::tempdir().expect("room");
        let child = room.path().join("child");
        std::fs::create_dir(&child).expect("child");
        std::fs::write(room.path().join("nika.yaml"), "nika: root\nceiling: 0.50\n")
            .expect("ancestor");
        let path = child.join("nika.yaml");
        for yaml in [
            "nika: child\nceiling: 0\n",
            "nika: child\nceiling: -1\n",
            "nika: child\nceiling: \"0.01\"\n",
            "nika: child\nceiling: [\n",
        ] {
            std::fs::write(&path, yaml).expect("invalid nearest project");
            let expected = nika_vocab::project::parse(yaml).expect_err("parser refusal");
            let err = at(&child).expect_err("present invalid project is not absence");
            assert_eq!(err.path(), Some(path.as_path()));
            assert_eq!(err.kind(), expected.kind());
            assert_eq!(err.line(), expected.line());
            assert_eq!(err.detail(), expected.detail());
            assert_eq!(err.remedy(), expected.remedy());
        }
    }

    #[test]
    fn an_unreadable_nearest_project_is_not_absence() {
        let room = tempfile::tempdir().expect("room");
        let path = room.path().join("nika.yaml");
        std::fs::create_dir(&path).expect("directory in place of project");
        let err = at(room.path()).expect_err("unreadable project");
        assert_eq!(
            err.kind(),
            nika_vocab::project::ProjectErrorKind::Unreadable
        );
        assert_eq!(err.path(), Some(path.as_path()));
        assert_eq!(err.line(), None);
    }

    #[test]
    fn a_valid_bare_project_does_not_inherit_an_ancestor_ceiling() {
        let room = tempfile::tempdir().expect("room");
        let child = room.path().join("child");
        std::fs::create_dir(&child).expect("child");
        std::fs::write(room.path().join("nika.yaml"), "nika: root\nceiling: 0.50\n")
            .expect("ancestor");
        std::fs::write(child.join("nika.yaml"), "nika: child\n").expect("boundary");
        assert!(at(&child).expect("valid boundary").ceiling.is_none());
    }

    #[test]
    fn footnote_names_the_file_and_the_dollars() {
        let _lock = crate::cwd::hold();
        let dir = fresh("footnote");
        std::fs::write(dir.join("nika.yaml"), "nika: proj\nceiling: 0.01\n").expect("seed");
        let prev = std::env::current_dir().expect("cwd");
        std::env::set_current_dir(&dir).expect("chdir");
        let mut text = String::new();
        let ceiling = from_cwd().expect("valid project");
        footnote(&mut text, Theme::new(false, true, false), &ceiling);
        let _ = std::env::set_current_dir(prev);
        assert!(
            text.contains("BUDGET") && text.contains("0.0100") && text.contains("nika.yaml:2"),
            "{text}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_run_names_the_ancestor_ceiling() {
        let _lock = crate::cwd::hold();
        let dir = fresh("run");
        std::fs::write(dir.join("nika.yaml"), "nika: proj\nceiling: 0.01\n").expect("seed");
        std::fs::write(
            dir.join("wf.nika"),
            "nika: wf\ntasks:\n  t:\n    infer: { prompt: hi, max_tokens: 10, model: \"mock/echo\" }\n",
        )
        .expect("wf");
        let prev = std::env::current_dir().expect("cwd");
        std::env::set_current_dir(&dir).expect("chdir");
        let out = crate::verbs::check::run(
            "wf.nika",
            false,
            false,
            None,
            Theme::new(false, true, false),
        );
        let json =
            crate::verbs::check::run("wf.nika", true, false, None, Theme::new(false, true, false));
        let _ = std::env::set_current_dir(&prev);
        assert!(
            out.text.contains("BUDGET")
                && out.text.contains("0.0100")
                && out.text.contains("nika.yaml:2"),
            "{}",
            out.text
        );
        let v: serde_json::Value = serde_json::from_str(&json.text).expect("json");
        assert_eq!(v["run_budget"]["max_cost_usd"], 0.01, "{v}");
        assert_eq!(v["run_budget"]["line"], 2, "{v}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn json_is_presence_gated_and_carries_provenance() {
        let _lock = crate::cwd::hold();
        let dir = fresh("json");
        std::fs::write(dir.join("nika.yaml"), "nika: proj\nceiling: 0.01\n").expect("seed");
        let prev = std::env::current_dir().expect("cwd");
        std::env::set_current_dir(&dir).expect("chdir");
        let mut obj = serde_json::Map::new();
        let ceiling = from_cwd().expect("valid project");
        stamp_json(&mut obj, &ceiling);
        let _ = std::env::set_current_dir(&prev);
        let v = obj.get("run_budget").expect("present");
        assert_eq!(v["max_cost_usd"], 0.01);
        assert_eq!(v["via"], "project");
        assert_eq!(v["line"], 2);
        assert!(
            v["source"]
                .as_str()
                .is_some_and(|s| s.ends_with("nika.yaml")),
            "{v}"
        );
        let empty = fresh("json-empty");
        std::fs::write(empty.join("nika.yaml"), "nika: boundary\n").expect("boundary");
        std::env::set_current_dir(&empty).expect("chdir empty");
        let mut silent = serde_json::Map::new();
        let ceiling = from_cwd().expect("valid boundary");
        stamp_json(&mut silent, &ceiling);
        let _ = std::env::set_current_dir(prev);
        assert!(silent.is_empty(), "{silent:?}");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&empty);
    }

    /// The issue's own layout: `outer/nika.yaml` (ceiling 0.50) holds `outer/app/nika.yaml`
    /// (ceiling 0.01), and `outer/app/flows/one.nika` is checked from `outer/elsewhere`.
    fn nested_projects(tag: &str) -> PathBuf {
        let outer = fresh(tag);
        std::fs::create_dir_all(outer.join("app/flows")).expect("app");
        std::fs::create_dir_all(outer.join("elsewhere")).expect("elsewhere");
        std::fs::write(outer.join("nika.yaml"), "nika: outer\nceiling: 0.50\n").expect("outer");
        std::fs::write(outer.join("app/nika.yaml"), "nika: app\nceiling: 0.01\n").expect("app");
        std::fs::write(
            outer.join("app/flows/one.nika"),
            "nika: one\ntasks:\n  t:\n    infer: { prompt: hi, max_tokens: 10, model: \"mock/echo\" }\n",
        )
        .expect("workflow");
        std::fs::canonicalize(&outer).expect("canonical")
    }

    #[test]
    fn the_budget_line_names_an_ancestor_file_by_its_path() {
        let outer = nested_projects("ancestor-path");
        let ambient = at(&outer.join("elsewhere")).expect("valid project");
        let mut text = String::new();
        footnote(&mut text, Theme::new(false, true, false), &ambient);
        assert!(text.contains("← ../nika.yaml:2 ·"), "{text}");
        let ambient = at(&outer.join("app")).expect("valid project");
        let mut text = String::new();
        footnote(&mut text, Theme::new(false, true, false), &ambient);
        assert!(text.contains("← nika.yaml:2 ·"), "{text}");
        let _ = std::fs::remove_dir_all(&outer);
    }

    #[test]
    fn a_workflow_under_another_project_names_both_files() {
        let _lock = crate::cwd::hold();
        let outer = nested_projects("elsewhere");
        let prev = std::env::current_dir().expect("cwd");
        std::env::set_current_dir(outer.join("elsewhere")).expect("chdir");
        let away = for_workflow("../app/flows/one.nika").expect("valid projects");
        std::env::set_current_dir(outer.join("app")).expect("chdir");
        let home = for_workflow("flows/one.nika").expect("valid project");
        let _ = std::env::set_current_dir(prev);

        let elsewhere = away.elsewhere.clone().expect("two projects named");
        assert_eq!(elsewhere.taken, Some(outer.join("nika.yaml")));
        assert_eq!(elsewhere.own, Some(outer.join("app/nika.yaml")));
        let mut text = String::new();
        footnote(&mut text, Theme::new(false, true, false), &away);
        let hint = text
            .lines()
            .find(|l| l.contains("HINT"))
            .expect("a hint line");
        assert!(
            hint.contains(&outer.join("app/nika.yaml").display().to_string())
                && hint.contains(&outer.join("nika.yaml").display().to_string()),
            "{hint}"
        );
        let mut obj = serde_json::Map::new();
        stamp_json(&mut obj, &away);
        assert_eq!(
            obj["project_elsewhere"],
            serde_json::json!({
                "taken": outer.join("nika.yaml").display().to_string(),
                "own": outer.join("app/nika.yaml").display().to_string(),
            })
        );
        assert_eq!(home.elsewhere, None, "from its own project nothing is said");
        let _ = std::fs::remove_dir_all(&outer);
    }

    #[test]
    fn a_workflow_outside_any_project_names_the_one_a_run_takes() {
        let room = tempfile::tempdir().expect("room");
        let room = std::fs::canonicalize(room.path()).expect("canonical");
        let lone = tempfile::tempdir().expect("lone");
        std::fs::write(room.join("nika.yaml"), "nika: here\nceiling: 0.50\n").expect("here");
        let file = lone.path().join("free.nika");
        std::fs::write(&file, "nika: free\n").expect("workflow");
        let seen = crate::verbs::run::ceiling::elsewhere(&room, &file.display().to_string())
            .expect("named");
        assert_eq!(seen.taken, Some(room.join("nika.yaml")));
        assert_eq!(seen.own, None);
        assert!(
            seen.line().contains("outside the folder of"),
            "{}",
            seen.line()
        );
        let back = crate::verbs::run::ceiling::elsewhere(lone.path(), &file.display().to_string());
        assert_eq!(back, None, "no project on either walk: nothing to say");
    }
}
