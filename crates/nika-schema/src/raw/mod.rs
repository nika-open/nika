// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Raw AST types — the direct output of YAML parsing.
//!
//! Raw types preserve source spans for error reporting and do NOT perform
//! semantic validation. They are fed to the analyzer which produces
//! `AnalyzedWorkflow` types.

pub mod action;
pub mod task;
pub mod workflow;

pub use action::{
    Classify, ClassifyOptions, DRAW_MAX_IMAGES, ProjectFileRef, RawAction, RawAgentAction,
    RawAgentDraw, RawAgentImages, RawCommand, RawExecAction, RawInferAction, RawInvokeAction,
    RawInvokeTarget, Thinking, VisionInput,
};
pub use task::{ForEachValue, LiftEntry, LiftLaw, RawTask};
pub use workflow::RawWorkflow;
