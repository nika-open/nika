// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `agent.vision:` (spec 02 §Reference images): the images an agent application on a seat
//! receives with the first prompt of its session.
//!
//! Once the task's lane is admitted, and before the session opens, the dispatch judges the
//! route, then judges and reads every file, in list order:
//!
//! 0. the entries render through the one `${{ }}` seam (a template error fails the task as
//!    any field's would);
//! 1. the route: the engine's own loop has no session to send images to, and a seat takes no
//!    `source: url` entry (Nika never fetches the image). Each is `NIKA-INFER-006`, before any
//!    file is read;
//! 2. the path against `permits.fs.read`, on its rendered text as `nika check` judges it: a
//!    path outside the grant is `NIKA-SEC-004`, witnessed by one `permit_checked` deny frame,
//!    and nothing is opened;
//! 3. the read, through `nika:read` under the same boundary on its canonical path (one
//!    `permit_checked` frame; `NIKA-SEC-004` when the path resolves outside the grant), as the
//!    fs seam's contained read ([`nika_builtin::file::CONTAINED_READ_ARG`]): every directory
//!    from the run's root to the file is opened without following a symbolic link (for a file
//!    outside the project, every directory from the filesystem root), so a link at any
//!    component is `NIKA-FILE-001`; only a regular file is read, and a FIFO is never waited on.
//!    A root that cannot be held keeps the read's own code (`NIKA-BUILTIN-READ-002`). A link
//!    refusal so applies only to a path the grant admits;
//! 4. the limits: 6 MiB per file, judged by the open file's size before its bytes are read and
//!    never reading past 6 MiB and one byte, and 8 MiB per task (per item under `for_each`,
//!    since each item dispatches on its own); then a PNG, JPEG, GIF or WebP type read from the
//!    bytes. Anything else is `NIKA-INFER-006`.
//!
//! An entry listed twice is read twice and counts twice. Each attempt of a `retry:` dispatches
//! again, so it reads and judges every file again. The verb receives the bytes and the record
//! of each image's `agent_vision_sent` frame, which the seat path writes once the seat has
//! advertised image prompts: a refused attempt writes none.

use std::path::{Component, Path, PathBuf};

use base64::Engine as _;
use nika_event::source_id::sha256_hex;
use nika_kernel::ai::harness::HarnessPromptImage;
use nika_kernel::ai::provider::{ProviderInferDyn, ProviderMeta};
use nika_kernel::ai::tool_defs::ToolDefinitionProviderDyn;
use nika_kernel::http::HttpPostDyn;
use nika_kernel::process::ShellRunDyn;
use nika_kernel::tool_executor::ToolExecuteDyn;
use nika_schema::Spanned;
use nika_schema::raw::{RawAgentAction, VisionInput};
use nika_types::media::{IMAGE_MAX_BYTES, ImageInfo, VISION_MAX_TOTAL_BYTES};
use nika_verb_agent::{AgentInput, AgentVisionImage};

use super::vision::Rendered;
use super::{DispatchCtx, Dispatched, FailedDispatch};
use crate::Runtime;
use crate::expr::Scope;
use crate::record::TaskErrorRecord;
use crate::witness::PermitWitness;

/// A request the route cannot carry as written: the engine's loop, a URL on a seat, a file
/// past a limit or of another type.
const ROUTE: &str = "NIKA-INFER-006";
/// The schema of one `vision_image` record.
const RECORD: &str = "nika/agent-vision-image@1";

impl<S, T, H, P, D, C> Runtime<S, T, H, P, D, C>
where
    S: ShellRunDyn + Sync,
    T: ToolExecuteDyn,
    H: HttpPostDyn + Send + Sync + 'static,
    P: ProviderInferDyn + ProviderMeta,
    D: ToolDefinitionProviderDyn,
{
    /// An `agent:` task's refusals before anything is sent, once its lane is admitted: a decision
    /// model, the run-decided one, then its `vision:` (module docs), whose images go on `input`
    /// when every entry may ride. `model` is the lane's model.
    pub(super) async fn pre_send(
        &self,
        input: &mut AgentInput,
        action: &RawAgentAction,
        scope: &Scope<'_>,
        model: &str,
        ctx: &DispatchCtx<'_>,
    ) -> Option<Dispatched> {
        // A decision model answers a bounded choice, never an agent loop (spec 02 §Decision models).
        if let Some(err) = super::classify::agent_refusal(model) {
            return Some(Dispatched::verb_err(format!("agent · {model}"), &err));
        }
        if let Some(refused) = self.pre_send_refusal(model, "agent", ctx) {
            return Some(refused);
        }
        let seat = self.seat_at(ctx.task, ctx.route, model);
        // The block a remedy names: the route in force of this task, else the run's.
        let field = (self.requirement_at(ctx.task, ctx.route)).map_or_else(
            || "run.access.protocol".to_owned(),
            |asked| asked.access_field("protocol"),
        );
        let at = (seat, model, field.as_str());
        match (self.agent_vision(&action.vision, scope, at, ctx.witness)).await {
            Ok(images) => {
                input.vision = images;
                None
            }
            Err(refused) => Some(*refused),
        }
    }
}

impl<S, T, H, P, D, C> Runtime<S, T, H, P, D, C>
where
    T: ToolExecuteDyn,
{
    /// The images an agent's `vision:` sends its seat (module docs), or the task's refusal.
    /// `seat` is the seat the lane gives the task, `None` for the engine's own loop; `model`
    /// is the lane's model, which names the task's lane in a refusal; `field` is the protocol key
    /// of the selection that serves the task, which a remedy names; `witness` takes the deny
    /// frame of a path outside the grant.
    pub(super) async fn agent_vision(
        &self,
        items: &[Spanned<VisionInput>],
        scope: &Scope<'_>,
        (seat, model, field): (Option<&str>, &str, &str),
        witness: &PermitWitness,
    ) -> Result<Vec<AgentVisionImage>, Box<Dispatched>> {
        if items.is_empty() {
            return Ok(Vec::new());
        }
        let note = format!("agent · {model}");
        let rendered = super::vision::render(items, scope, &note)?;
        if seat.is_none() {
            return Err(refused(
                &note,
                ROUTE,
                format!(
                    "`vision:` sends images with the first prompt of an agent application's \
                     session, and this task runs on the engine's own loop, which has no session \
                     to send them to: declare a seat (`{field}: acp`), or drop `vision:` (no \
                     file was read, nothing was sent)"
                ),
            ));
        }
        if rendered
            .iter()
            .any(|entry| matches!(entry, Rendered::Url(_)))
        {
            return Err(refused(
                &note,
                ROUTE,
                "a `vision:` `source: url` entry asks the seat's application to fetch the \
                 image, and Nika never fetches it: point the entry at a file inside \
                 `permits.fs.read`, or drop it (no file was read, nothing was sent)"
                    .to_owned(),
            ));
        }
        // The anchor of the run's relative paths: the builtin boundary's own.
        let root = (self.config.sandbox_root.clone())
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let mut total: u64 = 0;
        let mut images = Vec::with_capacity(rendered.len());
        for (index, entry) in rendered.into_iter().enumerate() {
            let Rendered::File(path) = entry else {
                continue;
            };
            let label = label(&root, &path);
            outside_the_grant(scope, &path, &note, witness)?;
            let bytes = self.seat_image(&path, &label, &note).await?;
            let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
            total = total.saturating_add(size);
            if total > VISION_MAX_TOTAL_BYTES {
                return Err(refused(
                    &note,
                    ROUTE,
                    format!(
                        "the `vision:` files read so far hold {total} bytes together, past the \
                         {VISION_MAX_TOTAL_BYTES} one task may send: nothing was sent"
                    ),
                ));
            }
            let Some(info) = nika_types::media::sniff(&bytes) else {
                return Err(refused(
                    &note,
                    ROUTE,
                    format!(
                        "`{label}` is not a PNG, JPEG, GIF or WebP image by its bytes (its \
                         extension is never read): nothing was sent"
                    ),
                ));
            };
            images.push(sent(index, &label, &bytes, info));
        }
        Ok(images)
    }

    /// One file's bytes through the contained `nika:read` (module docs, step 3), at most
    /// [`IMAGE_MAX_BYTES`] of them: a file past that is `NIKA-INFER-006`, its bytes unread.
    async fn seat_image(
        &self,
        path: &str,
        label: &str,
        note: &str,
    ) -> Result<Vec<u8>, Box<Dispatched>> {
        let read = self.invoke_read(path, note, Some(IMAGE_MAX_BYTES)).await?;
        if read.get("over").and_then(serde_json::Value::as_bool) == Some(true) {
            let len = (read.get("len").and_then(serde_json::Value::as_u64))
                .unwrap_or(IMAGE_MAX_BYTES.saturating_add(1));
            return Err(refused(
                note,
                ROUTE,
                format!(
                    "`{label}` holds at least {len} bytes, past the {IMAGE_MAX_BYTES} one \
                     `vision:` image may hold: nothing was sent"
                ),
            ));
        }
        super::vision::decoded(&read, path, note)
    }
}

/// The path against `permits.fs.read` on its rendered text (module docs, step 2), as `nika
/// check` judges a path: outside the grant, one `permit_checked` deny frame and
/// `NIKA-SEC-004`, before anything is opened. A path the grant admits writes no frame here:
/// its read writes the one frame of its canonical judgment.
fn outside_the_grant(
    scope: &Scope<'_>,
    path: &str,
    note: &str,
    witness: &PermitWitness,
) -> Result<(), Box<Dispatched>> {
    let permits = scope.permits();
    if permits.is_some_and(|permits| permits.allows_path(path, false)) {
        return Ok(());
    }
    let globs = (permits.and_then(|permits| permits.fs.as_ref())).map_or_else(
        || "[] (no `fs:` grant)".to_owned(),
        |fs| format!("{:?}", fs.read),
    );
    witness.record(
        "fs",
        format!("permits.fs.read {path}"),
        "deny",
        format!("the path is outside the declared permits.fs.read set {globs}"),
    );
    Err(Box::new(Dispatched::security_err(
        note,
        format!(
            "a `vision:` file is a read inside permits.fs.read, and an agent's `vision:` image \
             reaches the seat's application: `{path}` is outside the declared permits.fs.read \
             set {globs} (nothing was read, nothing was sent)"
        ),
    )))
}

/// The image block and the `vision_image` record of one file (spec 17 §Agent vision records):
/// the bytes unchanged, the type read from them, the size from the header when it is whole.
fn sent(index: usize, label: &str, bytes: &[u8], info: ImageInfo) -> AgentVisionImage {
    let mime = info.image_type.mime();
    let mut record = serde_json::Map::new();
    record.insert("schema".into(), RECORD.into());
    record.insert("index".into(), index.into());
    record.insert("path".into(), label.into());
    record.insert("sha256".into(), sha256_hex(bytes).into());
    record.insert("size_bytes".into(), bytes.len().into());
    record.insert("mime_type".into(), mime.into());
    if let Some((width, height)) = info.dimensions {
        record.insert("width".into(), width.into());
        record.insert("height".into(), height.into());
    }
    record.insert("block".into(), "image".into());
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    AgentVisionImage::new(
        HarnessPromptImage::new(mime, data),
        serde_json::Value::Object(record).to_string(),
    )
}

/// The path a record names (spec 17 §Agent vision records): for a file inside the project, its
/// path relative to the project root, as rendered and lexically normalized; for any other
/// file, its file name only. Never an absolute host path.
fn label(root: &Path, path: &str) -> String {
    let path = Path::new(path);
    let below = if path.is_absolute() {
        path.strip_prefix(root).ok()
    } else {
        Some(path)
    };
    let named = below
        .and_then(contained)
        .or_else(|| path.file_name().map(PathBuf::from));
    let parts: Vec<String> = (named.iter())
        .flat_map(|p| p.components())
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    parts.join("/")
}

/// `relative` without `.` and with each `..` folded, or `None` when it climbs above its base
/// or holds another kind of component.
fn contained(relative: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for component in relative.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(name) => out.push(name),
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(out)
}

/// The task's refusal before the session opens: never a provider call, never transient.
fn refused(note: &str, code: &str, detail: String) -> Box<Dispatched> {
    Box::new(Dispatched {
        note: note.to_owned(),
        result: Err(FailedDispatch::unspent(TaskErrorRecord::new(
            code.to_owned(),
            detail,
            false,
        ))),
    })
}
