// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! A seat's images as task values (spec 02 §Harness images · `images:`).
//!
//! The harness path keeps the bytes of every image received on THIS task's own session
//! during this attempt ([`ReceivedImage`]); a path the harness only REPORTED is never one
//! of them and is never opened. Under `images:` the task's `.output` becomes
//! `{ message, images }`, and under `images: { save: <path> }` the engine writes each
//! received image through `nika:write` — the same `permits.fs.write` boundary every file
//! builtin meets, judged before any byte — then settles the image's trace observation with
//! the `saved_path` (`HarnessImageSaved`). A declared save with no received image fails
//! `NIKA-AGENT-007`, never a success with nothing written, its `partial_output` what the turn
//! gave (`whole_text`). The `message` is the task's value without `images:`: the turn's last
//! message, or the object a `schema:` validated in it.
//!
//! The images are those whose bytes the session delivered, then those the client read from the
//! seat's session folder, in that order. Each one's type is read from its bytes, never the type
//! declared with them or a file's name. Before any write a save judges, in order: a fifth image
//! (`NIKA-AGENT-007`: a save names at most four files), then each image's type against the type
//! the save path's extension names (`NIKA-INFER-006`: a JPEG under `.png` is never written).

use base64::Engine as _;
use nika_kernel::runtime::tool_executor::ToolExecuteDyn;
use nika_types::media::sniff;
use nika_verb_invoke::InvokeInput;
use sha2::Digest as _;

use crate::{AgentEvent, AgentImages, AgentObserver, AgentOutput, AgentValue, VerbAgentError};

/// One image whose bytes were received on the task's own harness session.
#[derive(Debug, Clone)]
pub(crate) struct ReceivedImage {
    /// The peer-local operation id: the observation this image settles.
    pub(crate) tool_call_id: String,
    /// The received bytes, exactly as decoded from the wire.
    pub(crate) bytes: bytes::Bytes,
    /// SHA-256 of [`Self::bytes`], lowercase hexadecimal.
    pub(crate) sha256: String,
    /// The media type read from the bytes (PNG, JPEG, GIF, WebP), `None` for bytes of none of
    /// these types.
    pub(crate) mime_type: Option<&'static str>,
}

impl ReceivedImage {
    /// The received image of an observation whose bytes were taken for storage.
    pub(crate) fn of(image: &nika_kernel::ai::harness::HarnessImage, bytes: bytes::Bytes) -> Self {
        Self {
            tool_call_id: image.tool_call_id.clone(),
            sha256: format!("{:x}", sha2::Sha256::digest(&bytes)),
            mime_type: sniff(&bytes).map(|info| info.image_type.mime()),
            bytes,
        }
    }

    /// Width and height from the image's header (PNG, JPEG, GIF, WebP), when it can be read.
    fn dimensions(&self) -> (Option<u32>, Option<u32>) {
        sniff(&self.bytes)
            .and_then(|info| info.dimensions)
            .map_or((None, None), |(width, height)| (Some(width), Some(height)))
    }
}

/// One finished harness turn: the shaped output, and the images whose bytes were received
/// on THIS session during this attempt — a path-only report is never one of them, only
/// counted.
#[derive(Debug)]
pub(crate) struct HarnessRun {
    /// The task's output, its final message validated against a `schema:`.
    pub(crate) output: AgentOutput,
    /// The received images, in the order the session delivered them.
    pub(crate) received: Vec<ReceivedImage>,
    /// Image observations that carried only a reported path (never opened).
    pub(crate) reported_only: usize,
    /// What the read of the seat's session folder found, on a route with one.
    pub(crate) folder: Option<nika_kernel::ai::harness::HarnessFolderRead>,
    /// On a task that declares `images.draw`, why the calls of the engine's image tool drew
    /// nothing, in the engine's own words (`None` when every call drew, or none was made).
    pub(crate) draws: Option<String>,
}

impl HarnessRun {
    pub(crate) fn new(
        output: AgentOutput,
        received: Vec<ReceivedImage>,
        reported_only: usize,
    ) -> Self {
        Self {
            output,
            received,
            reported_only,
            folder: None,
            draws: None,
        }
    }

    /// The run with what the read of its seat's session folder found.
    #[must_use]
    pub(crate) fn with_folder(
        mut self,
        folder: Option<nika_kernel::ai::harness::HarnessFolderRead>,
    ) -> Self {
        self.folder = folder;
        self
    }
}

/// A delivery under `save:` that holds a fifth image (spec 02 §Harness images): a save names at
/// most four files, the ones every check judged (the path, then `-2` to `-4`), so the task
/// fails `NIKA-AGENT-007` before any write, whoever delivered it (the session, whose client
/// counts no images, or a session folder) and whatever the images' types. The one place this
/// law is judged.
fn refuse_a_fifth_image(
    received: &[ReceivedImage],
    partial_output: impl FnOnce() -> String,
) -> Result<(), VerbAgentError> {
    if received.len() <= nika_types::access::MAX_HARNESS_IMAGES {
        return Ok(());
    }
    Err(VerbAgentError::ImageDelivery {
        reason: format!(
            "its session delivered {} images, more than the four a save writes (the path, then \
             `-2` to `-4`); nothing was written",
            received.len()
        ),
        partial_output: partial_output(),
        spend: Box::default(),
    })
}

/// Each image's type, read from its bytes, against the type the save path's extension names
/// (spec 02 §Harness images · `NIKA-INFER-006`): an image of another type, or of none, refuses
/// the delivery before any write. A path whose extension names no type judges none.
fn refuse_another_type(
    save: &str,
    received: &[ReceivedImage],
    partial_output: impl FnOnce() -> String,
) -> Result<(), VerbAgentError> {
    let Some(named) = nika_types::access::saved_image_mime(save) else {
        return Ok(());
    };
    let Some((index, image)) =
        (received.iter().enumerate()).find(|(_, image)| image.mime_type != Some(named))
    else {
        return Ok(());
    };
    Err(VerbAgentError::ImageType {
        path: nika_types::access::harness_image_path(save, index),
        named,
        found: image.mime_type,
        partial_output: partial_output(),
        spend: Box::default(),
    })
}

/// Every received image's path is judged against the declared `permits.fs.write` before the
/// first byte is written (spec 02 §Harness images): a sibling path the grant cannot hold while
/// it holds the first one (an exact-file grant, say, that has no room for `-2`) refuses the
/// whole delivery with `NIKA-SEC-004` and nothing written. The judge is the lexical fit
/// `nika check` and the harness permission bridge apply. A first path that fit cannot judge
/// (an absolute or home spelling) is left, with its siblings, to the write builtin's own
/// boundary, which judges each path on the resolved filesystem.
fn refuse_unheld_siblings(
    paths: &[String],
    permits: Option<&nika_schema::types::Permits>,
) -> Result<(), VerbAgentError> {
    let (Some(permits), Some(first)) = (permits, paths.first()) else {
        return Ok(());
    };
    if !permits.allows_path(first, true) {
        return Ok(());
    }
    match paths.iter().find(|path| !permits.allows_path(path, true)) {
        Some(_) => Err(VerbAgentError::SecurityBoundary {
            tool: "nika:write".to_owned(),
            code: "NIKA-SEC-004".to_owned(),
            spend: Box::default(),
        }),
        None => Ok(()),
    }
}

/// The turn's whole text, every message on a line of its own, as a failure keeps it: the seat's
/// transcript when the turn held several messages, otherwise its one `message` (text, or the
/// validated object as JSON).
fn whole_text(output: &AgentOutput, message: &serde_json::Value) -> String {
    match (
        output
            .seat
            .as_ref()
            .and_then(|seat| seat.transcript.as_ref()),
        message,
    ) {
        (Some(whole), _) => whole.clone(),
        (None, serde_json::Value::String(text)) => text.clone(),
        (None, other) => other.to_string(),
    }
}

/// Why the seat's image tool drew nothing, read from the turn's own text (the seat's words, as a
/// failure keeps them), or `None` when that text names no refusal Nika recognises.
///
/// Measured on Antigravity CLI 1.5.29 (16 December 2026): its image tool answers a spent quota
/// with `image generation quota exceeded … (ResourceExhausted, HTTP 429): You have exhausted your
/// capacity on this model. Your quota will reset after 3h19m2s.`, and a busy model with
/// `HTTP 503 … No capacity available`. The reset time is the seat's own estimate: a draw was
/// measured to succeed 75 s after a refusal that announced more than three hours, so it is
/// reported as said, never acted on.
pub(crate) fn image_tool_refusal(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let quota = [
        "resource_exhausted",
        "resourceexhausted",
        "http 429",
        "code 429",
        "quota exceeded",
    ]
    .iter()
    .any(|word| lower.contains(word));
    if quota {
        return Some(match reset_after(text) {
            Some(span) => format!(
                "its image tool refused to draw: the seat's image quota is spent (HTTP 429), and \
                 the seat says it resets after {span} (its own estimate; a draw may pass sooner)"
            ),
            None => "its image tool refused to draw: the seat's image quota is spent (HTTP 429)"
                .to_owned(),
        });
    }
    let capacity = ["http 503", "code 503", "no capacity available"]
        .iter()
        .any(|word| lower.contains(word));
    capacity.then(|| {
        "its image tool had no capacity to draw (HTTP 503): the seat is busy, and a later attempt \
         may draw"
            .to_owned()
    })
}

/// The span after `reset after ` in a refusal (`3h19m2s`), as the seat wrote it: ASCII digits
/// and unit letters only, at most 16 of them, so nothing else of the text rides along.
fn reset_after(text: &str) -> Option<&str> {
    const MARK: &str = "reset after ";
    let start = text.to_ascii_lowercase().find(MARK)? + MARK.len();
    let rest = text.get(start..)?;
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, 'd' | 'h' | 'm' | 's')))
        .unwrap_or(rest.len())
        .min(16);
    let span = rest.get(..end)?;
    span.starts_with(|c: char| c.is_ascii_digit())
        .then_some(span)
}

/// The message `.output` holds without `images:` (text, or the validated object).
fn message(value: &AgentValue) -> serde_json::Value {
    match value {
        AgentValue::Text(text) => serde_json::Value::String(text.clone()),
        AgentValue::Structured(value) => value.clone(),
    }
}

impl<P, T, D> crate::AgentVerb<P, T, D>
where
    T: ToolExecuteDyn,
{
    /// Make the received images the task's value and, under `save:`, write them (spec 02
    /// §Harness images). The output's message is kept whole; every path is the one written.
    ///
    /// # Errors
    ///
    /// `NIKA-AGENT-007` when `save:` is declared and no image bytes were received, or, before
    /// any write, when more than four were (a save names at most four files); `NIKA-INFER-006`,
    /// before any write, when an image's type is not the one the save path's extension names;
    /// the boundary's own `NIKA-SEC-004` when a path is outside `permits.fs.write`; the write's
    /// own code when the file cannot be written.
    pub(crate) async fn deliver_images(
        &self,
        request: &AgentImages,
        permits: Option<&nika_schema::types::Permits>,
        run: HarnessRun,
        observer: &dyn AgentObserver,
    ) -> Result<AgentOutput, VerbAgentError> {
        let HarnessRun {
            mut output,
            received,
            reported_only,
            folder,
            draws,
        } = run;
        let message = message(&output.output);
        if let Some(save) = &request.save {
            refuse_a_fifth_image(&received, || whole_text(&output, &message))?;
            if received.is_empty() {
                let partial_output = whole_text(&output, &message);
                return Err(VerbAgentError::NoImage {
                    refusal: image_tool_refusal(&partial_output),
                    reported: reported_only,
                    folder: folder.map(|read| read.state.why().to_owned()),
                    draws,
                    partial_output,
                    spend: Box::default(),
                });
            }
            refuse_another_type(save, &received, || whole_text(&output, &message))?;
        }
        let paths: Vec<String> = (request.save.iter())
            .flat_map(|save| {
                (0..received.len()).map(|index| nika_types::access::harness_image_path(save, index))
            })
            .collect();
        refuse_unheld_siblings(&paths, permits)?;
        let mut images = Vec::with_capacity(received.len());
        for (index, image) in received.iter().enumerate() {
            let path = match paths.get(index) {
                Some(path) => {
                    let path = path.clone();
                    self.write_image(&path, image).await?;
                    observer.on_event(&AgentEvent::HarnessImageSaved {
                        tool_call_id: image.tool_call_id.clone(),
                        path: path.clone(),
                    });
                    Some(path)
                }
                None => None,
            };
            let (width, height) = image.dimensions();
            images.push(serde_json::json!({
                "index": index,
                "path": path,
                "sha256": image.sha256,
                "size_bytes": image.bytes.len(),
                "mime_type": image.mime_type,
                "width": width,
                "height": height,
            }));
        }
        output.output =
            AgentValue::Structured(serde_json::json!({"message": message, "images": images}));
        Ok(output)
    }

    /// Write one received image through `nika:write`, under the workflow's file boundary.
    async fn write_image(&self, path: &str, image: &ReceivedImage) -> Result<(), VerbAgentError> {
        let mut call = InvokeInput::new("nika:write");
        call.args = serde_json::json!({
            "path": path,
            "content": {"bytes_base64": base64::engine::general_purpose::STANDARD.encode(&image.bytes)},
            "overwrite": true,
            "create_dirs": true,
        });
        let Err(error) = self.invoke.run(call).await else {
            return Ok(());
        };
        if let Some(code) = crate::security_boundary_code(&error) {
            return Err(VerbAgentError::SecurityBoundary {
                tool: "nika:write".to_owned(),
                code: code.to_owned(),
                spend: Box::default(),
            });
        }
        Err(VerbAgentError::ImageWrite {
            path: path.to_owned(),
            internal: nika_error::traits::NikaErrorCode::nika_code(&error),
            code: nika_error::traits::NikaErrorCode::spec_code(&error),
            detail: error.to_string(),
            spend: Box::default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The words Antigravity CLI 1.5.29 sent for a spent image quota (16 December 2026), the
    /// reset time kept as the seat wrote it.
    #[test]
    fn a_spent_image_quota_is_named_with_the_reset_the_seat_stated() {
        let said = "Encountered error in tool execution: image generation quota exceeded, try \
                    again later: transport error (ResourceExhausted, HTTP 429): You have \
                    exhausted your capacity on this model. Your quota will reset after 3h19m2s.: \
                    RESOURCE_EXHAUSTED (code 429)";
        assert_eq!(
            image_tool_refusal(said).as_deref(),
            Some(
                "its image tool refused to draw: the seat's image quota is spent (HTTP 429), and \
                 the seat says it resets after 3h19m2s (its own estimate; a draw may pass sooner)"
            )
        );
    }

    #[test]
    fn a_quota_refusal_without_a_reset_time_names_none() {
        assert_eq!(
            image_tool_refusal("RESOURCE_EXHAUSTED: quota exceeded").as_deref(),
            Some("its image tool refused to draw: the seat's image quota is spent (HTTP 429)")
        );
        assert_eq!(reset_after("Your quota will reset after soon."), None);
        assert_eq!(
            reset_after("reset after 12h30m0s and more"),
            Some("12h30m0s")
        );
    }

    #[test]
    fn a_busy_image_model_is_named_as_no_capacity() {
        let said = "generate_image failed: HTTP 503 Service Unavailable: No capacity available \
                    for model gemini-3.1-flash-image";
        assert!(image_tool_refusal(said).is_some_and(|why| {
            why.starts_with("its image tool had no capacity to draw (HTTP 503)")
        }),);
    }

    /// Only the refusal's own words count: a turn that drew nothing for another reason, or that
    /// merely mentions a number, names no cause.
    #[test]
    fn a_turn_that_names_no_refusal_gives_no_cause() {
        assert_eq!(image_tool_refusal("Image generated."), None);
        assert_eq!(
            image_tool_refusal("I drew 429 red boats and saved them."),
            None
        );
        assert_eq!(image_tool_refusal(""), None);
    }

    fn permits(write: &[&str]) -> nika_schema::types::Permits {
        let mut permits = nika_schema::types::Permits::new();
        permits.fs = Some(nika_schema::types::FsPermits::new(
            Vec::new(),
            write.iter().map(|w| (*w).to_owned()).collect(),
        ));
        permits
    }

    /// An exact-file grant holds the first image and not its `-2` sibling: refused before any
    /// write. A directory grant holds both; a first path the lexical fit cannot judge is the
    /// write builtin's to judge, and an undeclared block is the zero boundary's.
    #[test]
    fn a_sibling_the_grant_cannot_hold_refuses_before_any_write() {
        let two = ["./out/a.png".to_owned(), "./out/a-2.png".to_owned()];
        let refused = refuse_unheld_siblings(&two, Some(&permits(&["./out/a.png"])))
            .expect_err("no room for the sibling");
        assert!(
            matches!(&refused, VerbAgentError::SecurityBoundary { tool, code, .. }
                if tool == "nika:write" && code == "NIKA-SEC-004"),
            "{refused:?}"
        );
        assert!(refuse_unheld_siblings(&two, Some(&permits(&["./out/**"]))).is_ok());
        assert!(refuse_unheld_siblings(&two[..1], Some(&permits(&["./out/a.png"]))).is_ok());
        let absolute = [
            "/srv/p/out/a.png".to_owned(),
            "/srv/p/out/a-2.png".to_owned(),
        ];
        assert!(refuse_unheld_siblings(&absolute, Some(&permits(&["./out/a.png"]))).is_ok());
        assert!(refuse_unheld_siblings(&two, None).is_ok());
    }

    #[test]
    fn png_dimensions_come_from_the_header_and_other_bytes_have_none() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend_from_slice(&1254_u32.to_be_bytes());
        png.extend_from_slice(&941_u32.to_be_bytes());
        let image = ReceivedImage {
            tool_call_id: "ig-1".to_owned(),
            bytes: png.into(),
            sha256: String::new(),
            mime_type: Some("image/png"),
        };
        assert_eq!(image.dimensions(), (Some(1254), Some(941)));
        let jpeg = ReceivedImage {
            bytes: bytes::Bytes::from_static(&[0xFF, 0xD8, 0xFF, 0xE0]),
            ..image
        };
        assert_eq!(jpeg.dimensions(), (None, None));
    }
}
