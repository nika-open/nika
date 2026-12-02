// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The hints of one `invoke:` action, in the order `scan_hints` prints
//! them. One call from the scan, so a new invoke hint adds a line here and
//! none to the scan.

use nika_schema::raw::{RawInvokeAction, RawTask};

use super::jq_as_map::push_jq_as_map_hint;
use super::{
    Hint, push_documentation_host_hint, push_fail_open_consent_hint, push_glob_readme_hint,
    push_headless_prompt_hint,
};
use crate::permits_fit::ConstStrings;

/// Every hint that reads the action of an `invoke:` task alone.
/// `gates_an_effect` says that the file holds a task that can act.
pub(super) fn push_invoke_hints(
    hints: &mut Vec<Hint>,
    task: &RawTask,
    action: &RawInvokeAction,
    consts: &ConstStrings,
    gates_an_effect: bool,
) {
    let id = task.id.value.as_str();
    push_documentation_host_hint(hints, id, action, consts, task.on_error.is_some());
    push_headless_prompt_hint(hints, id, action, gates_an_effect);
    push_fail_open_consent_hint(hints, id, action, gates_an_effect);
    push_glob_readme_hint(hints, id, action);
    push_jq_as_map_hint(hints, id, action);
}
