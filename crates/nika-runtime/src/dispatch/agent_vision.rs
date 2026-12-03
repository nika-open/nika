// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! `agent.vision:` (spec 02 §Reference images): the images an agent application on a seat
//! receives with the first prompt of its session.
//!
//! Once the task's lane is admitted, and before the session opens, the dispatch judges the
//! route, then reads and judges every file, in list order:
//!
//! 0. the entries render through the one `${{ }}` seam (a template error fails the task as
//!    any field's would);
//! 1. the route: the engine's own loop has no session to send images to, and a seat takes no
//!    `source: url` entry (Nika never fetches the image). Each is `NIKA-INFER-006`, before any
//!    file is read;
//! 2. no component between the project root and the file is a symbolic link (for a file
//!    outside the project, no component of its path is): `NIKA-FILE-001`, looked at without
//!    opening the file;
//! 3. the read itself, through `nika:read` under `permits.fs.read`, exactly as an `infer:`
//!    vision file is read (`dispatch/vision.rs`): one `permit_checked` frame per decision,
//!    `NIKA-SEC-004` outside the boundary, the read's own code when it fails;
//! 4. the limits: 6 MiB per file and 8 MiB per task (per item under `for_each`, since each
//!    item dispatches on its own), and a PNG, JPEG, GIF or WebP type read from the bytes;
//!    anything else is `NIKA-INFER-006`.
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

/// A request the route cannot carry as written: the engine's loop, a URL on a seat, a file
/// past a limit or of another type.
const ROUTE: &str = "NIKA-INFER-006";
/// A symbolic link on the way to the file.
const LINKED: &str = "NIKA-FILE-001";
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
    /// An `agent:` task's refusals before anything is sent, once its lane is admitted: the
    /// run-decided one first, then its `vision:` (module docs), whose images go on `input`
    /// when every entry may ride. `model` is the lane's model.
    pub(super) async fn pre_send(
        &self,
        input: &mut AgentInput,
        action: &RawAgentAction,
        scope: &Scope<'_>,
        model: &str,
        ctx: &DispatchCtx<'_>,
    ) -> Option<Dispatched> {
        if let Some(refused) = self.pre_send_refusal(model, "agent", ctx) {
            return Some(refused);
        }
        let seat = self.seat_for(model);
        match self.agent_vision(&action.vision, scope, seat, model).await {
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
    /// is the lane's model, which names the task's lane in a refusal.
    pub(super) async fn agent_vision(
        &self,
        items: &[Spanned<VisionInput>],
        scope: &Scope<'_>,
        seat: Option<&str>,
        model: &str,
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
                "`vision:` sends images with the first prompt of an agent application's \
                 session, and this task runs on the engine's own loop, which has no session to \
                 send them to: declare a seat (`run.access.protocol: acp`), or drop `vision:` \
                 (no file was read, nothing was sent)"
                    .to_owned(),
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
            if linked(&root, &path) {
                return Err(refused(
                    &note,
                    LINKED,
                    format!(
                        "a symbolic link sits between the project root and the `vision:` file \
                         `{label}`: the file is read under the project root, never through a \
                         link (nothing was read, nothing was sent)"
                    ),
                ));
            }
            let bytes = self.read_vision_file(&path, &note, true).await?;
            let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
            total = total.saturating_add(size);
            let past = if size > IMAGE_MAX_BYTES {
                Some(format!(
                    "`{label}` holds {size} bytes, past the {IMAGE_MAX_BYTES} one `vision:` \
                     image may hold"
                ))
            } else if total > VISION_MAX_TOTAL_BYTES {
                Some(format!(
                    "the `vision:` files read so far hold {total} bytes together, past the \
                     {VISION_MAX_TOTAL_BYTES} one task may send"
                ))
            } else {
                None
            };
            if let Some(past) = past {
                return Err(refused(&note, ROUTE, format!("{past}: nothing was sent")));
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

/// Whether a component on the way to the file is a symbolic link (module docs, step 2): below
/// the project root for a file inside it, from the filesystem root for any other. A relative
/// path resolves against the project root, as the builtin boundary resolves it; a `~` is a
/// name like any other there.
fn linked(root: &Path, path: &str) -> bool {
    let path = Path::new(path);
    let below = if path.is_absolute() {
        path.strip_prefix(root).ok()
    } else {
        Some(path)
    };
    if let Some(below) = below.filter(|below| contained(below).is_some()) {
        return walk(root, below);
    }
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    walk(Path::new("/"), &below_fs_root(&absolute))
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

/// An absolute path as a walk from the filesystem root. On macOS, `/var`, `/tmp` and `/etc`
/// are the system's own links into `/private`: the walk starts at their targets, as the fs
/// seam's own directory walk does, so they are never taken for a link the workflow placed.
fn below_fs_root(absolute: &Path) -> PathBuf {
    let below = absolute.strip_prefix("/").unwrap_or(absolute);
    #[cfg(target_os = "macos")]
    if let Some(Component::Normal(first)) = below.components().next()
        && matches!(first.to_str(), Some("var" | "tmp" | "etc"))
    {
        return Path::new("private").join(below);
    }
    below.to_path_buf()
}

/// Walk `relative` below `base` and say whether a component on the way is a symbolic link,
/// without following one and without opening the file (the fs seam's own look). A `..`
/// steps back only after the directory it leaves was looked at, so a link it would cross is
/// still seen. A base that cannot be opened, or a walk that climbs above it, names no link:
/// the read's own boundary judges that path.
fn walk(base: &Path, relative: &Path) -> bool {
    let Ok(dir) = nika_fs::OwnedDir::open(base) else {
        return false;
    };
    let mut walked = PathBuf::new();
    for component in relative.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(name) => walked.push(name),
            Component::ParentDir => {
                if dir.names_a_link(&walked) {
                    return true;
                }
                if !walked.pop() {
                    return false;
                }
            }
            Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    dir.names_a_link(&walked)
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
