// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use std::path::{Component, Path};

use nika_execution::SnapshotLimits;
use nika_fs::OwnedDir;

use super::ServerError;

pub(crate) fn valid_workflow_name(value: &str) -> bool {
    let path = Path::new(value);
    value
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'.' | b'_' | b'-'))
        && !value.contains('\\')
        && nika_source::is_canonical_program_path(value)
        && !path.is_absolute()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(name) if !name.is_empty()))
}

/// The workflows under `root`, named `prefix/…` (#1369): the served
/// registry is walked from the `--workflows` directory and named from the
/// project root, so the names stay the ones a schedule declares.
pub(crate) fn list_workflows_under(
    root: &OwnedDir,
    prefix: &str,
    limits: SnapshotLimits,
) -> Result<Vec<String>, ServerError> {
    let mut workflows = Vec::new();
    collect(root, prefix, 0, limits, &mut workflows)?;
    workflows.sort();
    Ok(workflows)
}

/// The served registry's scope (#1369): the project-relative prefix of the
/// `--workflows` directory, which lies inside the resident's project root;
/// the listener exposes and schedules only what lives under it. `None` when
/// the two roots coincide, or when the resident was given no project root
/// (the served one is then its project).
///
/// # Errors
/// [`ServerError::WorkflowRootOutsideProject`] for a folder that is not in the
/// project, and [`ServerError::WorkflowRootUnnamed`] for one whose place or
/// name cannot be told: neither is ever read as the whole project.
pub(crate) fn registry_scope(
    resident: Option<&Path>,
    served: &Path,
) -> Result<Option<String>, ServerError> {
    let Some(resident) = resident else {
        return Ok(None);
    };
    let real = |path: &Path| {
        // An empty root is the folder the resident runs in.
        let path = if path.as_os_str().is_empty() {
            Path::new(".")
        } else {
            path
        };
        std::fs::canonicalize(path).map_err(|_| ServerError::WorkflowRootUnnamed)
    };
    let (resident, served) = (real(resident)?, real(served)?);
    let inside =
        (served.strip_prefix(&resident)).map_err(|_| ServerError::WorkflowRootOutsideProject)?;
    let parts = (inside.components())
        .map(|component| component.as_os_str().to_str())
        .collect::<Option<Vec<_>>>()
        .ok_or(ServerError::WorkflowRootUnnamed)?;
    Ok((!parts.is_empty()).then(|| parts.join("/")))
}

/// Whether `name` (project-relative) lies under the served registry's scope.
pub(crate) fn within_scope(scope: Option<&str>, name: &str) -> bool {
    scope.is_none_or(|prefix| name.starts_with(prefix) && name[prefix.len()..].starts_with('/'))
}

pub(crate) fn workflow_exists(root: &OwnedDir, name: &str) -> bool {
    if !valid_workflow_name(name) {
        return false;
    }
    root.open_relative(Path::new(name)).is_ok()
}

fn collect(
    dir: &OwnedDir,
    prefix: &str,
    depth: usize,
    limits: SnapshotLimits,
    out: &mut Vec<String>,
) -> Result<(), ServerError> {
    if out.len() >= limits.max_units() {
        return Ok(());
    }
    let mut names = dir
        .names()
        .map_err(|error| ServerError::WorkflowRoot(error.kind()))?;
    names.sort();
    for name in names {
        if out.len() >= limits.max_units() {
            break;
        }
        let relative = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        if nika_source::is_canonical_program_file_name(&name) {
            if dir.exists(&name).unwrap_or(false) {
                out.push(relative);
            }
            continue;
        }
        if depth >= limits.max_depth() {
            continue;
        }
        if let Ok(child) = dir.open_below(&[name.as_str()]) {
            collect(&child, &relative, depth.saturating_add(1), limits, out)?;
        }
    }
    Ok(())
}
