// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>
//! Bounded terminal image observations. No filesystem or network access lives here.
use std::collections::{BTreeMap, BTreeSet};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use nika_kernel::ai::harness::{HarnessError, HarnessImage};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

// The adapter duplicates base64 in content and rawOutput; its 18 MiB wire bound
// leaves room for both copies of this 8 MiB total. Receipts carry metadata only.
const MAX_BASE64_TOTAL: usize = 8 * 1024 * 1024;
// How many image operations one turn may carry. How many images a save admits is not the
// client's to judge: the verb refuses a delivery of a fifth image to a save (`NIKA-AGENT-007`,
// spec 02 §Harness images), and without `save:` every received image is the task's.
const MAX_TRACKED: usize = 16;
const MAX_PATH: usize = 4096;

#[derive(Default)]
pub(crate) struct MediaState {
    tracked: BTreeSet<String>,
    images: BTreeMap<String, HarnessImage>,
    encoded: usize,
    /// Whether the session's adapter release answers the AIR extension (codex-acp 2.x): only
    /// there does a completed image call confirm itself with no `rawOutput`.
    air: bool,
}
/// The update's tool-call id when it can name an image: 1 to 256 bytes and no control character.
/// A folder image's local key starts with NUL (`crate::session_folder`), so a seat can never name
/// its own call after one and bind its bytes to the file the folder read keeps under that key.
fn call_id(update: &Value) -> Option<&str> {
    update["toolCallId"]
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control))
}
impl MediaState {
    /// Read the session's image calls as its adapter release reports them: `air` when it answers
    /// the AIR extension the client declares (`HarnessBoundary::answers_air`).
    pub(crate) fn answering_air(&mut self, air: bool) {
        self.air = air;
    }
    pub(crate) fn starting(&self, update: &Value) -> Option<String> {
        let id = call_id(update)?;
        (update["sessionUpdate"] == "tool_call"
            && update["title"] == "Image generation"
            && !self.tracked.contains(id))
        .then(|| id.to_owned())
    }
    pub(crate) fn images(&self) -> Vec<HarnessImage> {
        self.images.values().cloned().collect()
    }
    /// A possibly effectful image operation must not be automatically replayed after wire loss.
    pub(crate) fn no_replay(&self, error: HarnessError) -> HarnessError {
        if self.tracked.is_empty() {
            return error;
        }
        refusal(format!(
            "{error}; image activity was observed, no automatic replay; inspect the receipt"
        ))
    }
    pub(crate) fn check_stop(&self, stop: &str) -> Result<(), HarnessError> {
        if !self.tracked.is_empty()
            && (stop != "end_turn" || self.images.len() != self.tracked.len())
        {
            return Err(refusal(format!(
                "image turn ended as `{stop}` without a complete result for every observed image operation"
            )));
        }
        Ok(())
    }
    pub(crate) fn observe(&mut self, update: &Value) -> Result<Option<HarnessImage>, HarnessError> {
        let kind = update["sessionUpdate"].as_str().unwrap_or_default();
        if !matches!(kind, "tool_call" | "tool_call_update") {
            return Ok(None);
        }
        let Some(id) = call_id(update) else {
            return Ok(None);
        };
        // Codex publishes this exact tool title at start (and in self-contained replay updates).
        // A random image in another tool's response never becomes generated-image evidence.
        if kind == "tool_call" && update["title"] == "Image generation" {
            if self.tracked.len() >= MAX_TRACKED && !self.tracked.contains(id) {
                return Err(refusal("too many image operations in one harness turn"));
            }
            self.tracked.insert(id.to_owned());
        }
        if !self.tracked.contains(id) {
            return Ok(None);
        }
        match update["status"].as_str() {
            Some("failed") => return Err(refusal("the harness reported image generation failed")),
            Some("completed") => {}
            _ => return Ok(None),
        }
        // codex-acp 1.13.1 confirms the image in `rawOutput`; 2.16.1 sends a client that
        // declares the AIR extension its tool call contract instead, with no `rawOutput` at
        // all: on that release the call's own `completed` status is the confirmation, and the
        // image is the one the call's content carries (`air_result`). From any other release,
        // a call with no `rawOutput` confirms nothing.
        let (air, unconfirmed);
        let raw = match update.get("rawOutput") {
            Some(raw) => raw,
            None if self.air => {
                air = air_result(update.get("content"))?;
                &air
            }
            None => {
                unconfirmed = Value::Null;
                &unconfirmed
            }
        };
        if raw["status"] != "completed" {
            return Err(refusal(
                "image completion is unconfirmed by the harness result",
            ));
        }
        let bytes = raw["result"].as_str().map_or(0, str::len);
        // The receive bound is the bytes the turn's images carry together; the tracked-operation
        // bound caps how many images and path-only reports a turn may carry. A new image is judged
        // against it before its bytes are decoded, so one that would cross it is never held twice;
        // a replay of a known id is compared below and counts nothing new.
        if !self.images.contains_key(id) && bytes > MAX_BASE64_TOTAL.saturating_sub(self.encoded) {
            return Err(refusal(
                "image receipt exceeds 8 MiB of base64; nothing was truncated",
            ));
        }
        let image = image_of(id, raw, update.get("content"))?;
        if let Some(previous) = self.images.get(id) {
            return if previous == &image {
                Ok(None)
            } else {
                Err(refusal("conflicting image result for the same tool call"))
            };
        }
        self.encoded += bytes;
        self.images.insert(id.to_owned(), image.clone());
        Ok(Some(image))
    }
}
/// The result a completed image call reports under the AIR tool call contract (codex-acp
/// 2.16.1, `ImageGenerationReporter`), in the shape `rawOutput` gives it on 1.13.1: the bytes
/// and the saved path of its one image block (`{type: image, data, mimeType, uri}`), or the
/// path of its one `resource_link` when the image was saved without bytes. Its text block (the
/// revised prompt) is no result. Two results, or a result of another type, are refused: they
/// are not the call's one image.
fn air_result(content: Option<&Value>) -> Result<Value, HarnessError> {
    let blocks = content
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let mut results = (blocks.iter())
        .filter_map(|block| block.get("content"))
        .filter(|inner| inner["type"] != "text");
    let first = results.next();
    if results.next().is_some() {
        return Err(refusal(
            "image result carries more than one image or link; nothing was kept",
        ));
    }
    Ok(match first {
        None => serde_json::json!({"status": "completed"}),
        Some(image) if image["type"] == "image" => serde_json::json!({
            "status": "completed",
            "result": image.get("data").cloned().unwrap_or(Value::Null),
            "savedPath": image.get("uri").cloned().unwrap_or(Value::Null),
        }),
        Some(link) if link["type"] == "resource_link" => serde_json::json!({
            "status": "completed",
            "savedPath": link.get("uri").cloned().unwrap_or(Value::Null),
        }),
        Some(_) => {
            return Err(refusal(
                "image result is neither an image nor a link to one; nothing was kept",
            ));
        }
    })
}

fn refusal(reason: impl Into<String>) -> HarnessError {
    HarnessError::Refused {
        reason: reason.into(),
    }
}
fn image_of(id: &str, raw: &Value, content: Option<&Value>) -> Result<HarnessImage, HarnessError> {
    let mut image = HarnessImage::new(id);
    image.reported_saved_path = match raw.get("savedPath").filter(|v| !v.is_null()) {
        None => None,
        Some(value) => Some(
            value
                .as_str()
                .filter(|p| {
                    !p.is_empty() && p.len() <= MAX_PATH && !p.chars().any(char::is_control)
                })
                .ok_or_else(|| refusal("invalid reported image path; no file was opened"))?
                .to_owned(),
        ),
    };
    let data = match raw.get("result") {
        None => "",
        Some(Value::String(data)) => data.as_str(),
        Some(_) => return Err(refusal("image result payload is not a string")),
    };
    if data.is_empty() {
        if image.reported_saved_path.is_none() {
            return Err(refusal(
                "image result contains neither bytes nor a reported path",
            ));
        }
        if content
            .and_then(Value::as_array)
            .is_some_and(|blocks| blocks.iter().any(|b| b["content"]["type"] == "image"))
        {
            return Err(refusal(
                "path-only result contradicts its attached image content",
            ));
        }
        return Ok(image);
    }
    if data.len() > MAX_BASE64_TOTAL {
        return Err(refusal(
            "image exceeds the 8 MiB base64 receipt bound; nothing was truncated",
        ));
    }
    let blocks = content
        .and_then(Value::as_array)
        .ok_or_else(|| refusal("image result has no matching ACP image content"))?;
    let mut payloads = blocks
        .iter()
        .filter_map(|b| b.get("content"))
        .filter(|b| b["type"] == "image");
    let block = payloads
        .next()
        .ok_or_else(|| refusal("image result has no matching ACP image content"))?;
    if payloads.next().is_some() || block["mimeType"] != "image/png" || block["data"] != data {
        return Err(refusal(
            "image payload/MIME disagrees with its reported native PNG result",
        ));
    }
    if block
        .get("uri")
        .is_some_and(|uri| uri.as_str() != image.reported_saved_path.as_deref())
    {
        return Err(refusal(
            "image content URI contradicts the reported saved path",
        ));
    }
    let decoded = STANDARD
        .decode(data)
        .map_err(|_| refusal("image data is not valid base64"))?;
    // Header evidence only: never claim that this is a fully decoded raster or a verified file.
    if decoded.len() < 24
        || !decoded.starts_with(b"\x89PNG\r\n\x1a\n")
        || decoded[12..16] != *b"IHDR"
        || decoded[16..20] == [0; 4]
        || decoded[20..24] == [0; 4]
    {
        return Err(refusal(
            "image bytes do not contain a PNG header with nonzero dimensions",
        ));
    }
    image.mime_type = Some("image/png".into());
    image.sha256 = Some(format!("{:x}", Sha256::digest(&decoded)));
    image.received_bytes = Some(decoded.len() as u64);
    image.data = Some(decoded.into());
    Ok(image)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAusB9Wl6lmYAAAAASUVORK5CYII=";
    fn complete() -> Value {
        json!({"sessionUpdate":"tool_call","toolCallId":"im-1","title":"Image generation","status":"completed",
            "rawOutput":{"status":"completed","result":PNG,"savedPath":"/outside/project/result.png"},
            "content":[{"type":"content","content":{"type":"image","mimeType":"image/png","data":PNG}}]})
    }
    #[test]
    fn retains_bytes_and_reported_path_without_opening_it() {
        let mut state = MediaState::default();
        let image = state.observe(&complete()).unwrap().unwrap();
        assert_eq!(
            image.data.as_deref(),
            Some(STANDARD.decode(PNG).unwrap().as_slice())
        );
        assert_eq!(
            image.reported_saved_path.as_deref(),
            Some("/outside/project/result.png")
        );
        assert_eq!(image.observation()["file_verified"], false);
        assert!(image.sha256.is_some());
        assert!(state.observe(&complete()).unwrap().is_none());
    }
    #[test]
    fn unrelated_stale_failed_conflicting_and_malformed_results_never_become_images() {
        let mut foreign = complete();
        foreign["title"] = json!("Read image");
        assert!(MediaState::default().observe(&foreign).unwrap().is_none());
        for (field, value) in [
            ("status", json!("failed")),
            ("rawOutput", json!({"status":"incomplete","result":PNG})),
        ] {
            let mut bad = complete();
            bad[field] = value;
            assert!(MediaState::default().observe(&bad).is_err());
        }
        let mut bad = complete();
        bad["content"][0]["content"]["data"] = json!("different");
        assert!(MediaState::default().observe(&bad).is_err());
        let mut bad = complete();
        bad["rawOutput"]["result"] = json!("PHN2Zy8+");
        bad["content"][0]["content"]["data"] = json!("PHN2Zy8+");
        assert!(
            MediaState::default().observe(&bad).is_err(),
            "SVG never qualifies as a PNG"
        );
        let mut state = MediaState::default();
        state.observe(&complete()).unwrap();
        let mut different = complete();
        different["rawOutput"]["savedPath"] = json!("changed.png");
        assert!(state.observe(&different).is_err());
        assert!(state.check_stop("cancelled").is_err());
        assert!(
            !state
                .no_replay(HarnessError::Session {
                    reason: "EOF".into()
                })
                .is_transient()
        );
    }
    /// codex-acp 2.16.1's AIR tool call contract, as a live image turn sent it (2026-12-17):
    /// no `rawOutput`, the revised prompt as text, the image as one content block whose `uri`
    /// is the copy Codex saved. Its bytes and that path are kept as 1.13.1's are.
    fn air_complete() -> Value {
        json!({"sessionUpdate":"tool_call_update","toolCallId":"exec-im","status":"completed",
            "content":[
                {"type":"content","content":{"type":"text","text":"Revised prompt: a red circle"}},
                {"type":"content","content":{"type":"image","data":PNG,"mimeType":"image/png",
                    "uri":"/home/u/.codex/generated_images/s/exec-im.png"}}]})
    }
    fn air_start() -> Value {
        json!({"sessionUpdate":"tool_call","toolCallId":"exec-im","kind":"other",
            "title":"Image generation","status":"in_progress"})
    }
    /// The state of a session whose adapter release answers the AIR extension.
    fn air_state() -> MediaState {
        let mut state = MediaState::default();
        state.answering_air(true);
        state
    }
    #[test]
    fn the_air_contract_delivers_the_bytes_of_its_one_image_block() {
        let mut state = air_state();
        assert_eq!(state.starting(&air_start()).as_deref(), Some("exec-im"));
        assert!(state.observe(&air_start()).unwrap().is_none());
        let image = state.observe(&air_complete()).unwrap().unwrap();
        assert_eq!(
            image.data.as_deref(),
            Some(STANDARD.decode(PNG).unwrap().as_slice())
        );
        assert_eq!(
            image.reported_saved_path.as_deref(),
            Some("/home/u/.codex/generated_images/s/exec-im.png")
        );
        assert_eq!(image.mime_type.as_deref(), Some("image/png"));
        assert!(state.check_stop("end_turn").is_ok());
        // A link alone is a path-only report, with no bytes.
        let mut state = air_state();
        state.observe(&air_start()).unwrap();
        let mut link = air_complete();
        link["content"][1]["content"] =
            json!({"type":"resource_link","name":"p.png","uri":"/home/u/p.png"});
        let image = state.observe(&link).unwrap().unwrap();
        assert!(image.data.is_none());
        assert_eq!(image.reported_saved_path.as_deref(), Some("/home/u/p.png"));
    }
    #[test]
    fn the_air_contract_refuses_what_is_not_one_png_image() {
        let refused = |update: Value| {
            let mut state = air_state();
            state.observe(&air_start()).unwrap();
            match state.observe(&update) {
                Err(HarnessError::Refused { reason }) => reason,
                other => panic!("a refusal, not {other:?}"),
            }
        };
        let mut two = air_complete();
        let block = two["content"][1].clone();
        two["content"].as_array_mut().unwrap().push(block);
        assert_eq!(
            refused(two),
            "image result carries more than one image or link; nothing was kept",
            "two images are not the call's one image"
        );
        let mut nothing = air_complete();
        nothing["content"] = json!([{"type":"content","content":{"type":"text","text":"x"}}]);
        assert_eq!(
            refused(nothing),
            "image result contains neither bytes nor a reported path"
        );
        let mut svg = air_complete();
        svg["content"][1]["content"]["data"] = json!("PHN2Zy8+");
        assert_eq!(
            refused(svg),
            "image bytes do not contain a PNG header with nonzero dimensions",
            "SVG never qualifies as a PNG"
        );
        let mut mime = air_complete();
        mime["content"][1]["content"]["mimeType"] = json!("image/jpeg");
        assert_eq!(
            refused(mime),
            "image payload/MIME disagrees with its reported native PNG result"
        );
        let mut other = air_complete();
        other["content"][1]["content"] = json!({"type":"audio","data":"AAAA"});
        assert_eq!(
            refused(other),
            "image result is neither an image nor a link to one; nothing was kept"
        );
        let mut failed = air_complete();
        failed["status"] = json!("failed");
        assert_eq!(
            refused(failed),
            "the harness reported image generation failed"
        );
        // An untracked call never becomes an image, whatever it carries.
        assert!(air_state().observe(&air_complete()).unwrap().is_none());
    }
    /// A release that does not answer the AIR extension (codex-acp 1.13.1) confirms an image in
    /// `rawOutput`: a completed call without one is refused, whatever its content carries.
    #[test]
    fn without_the_air_contract_a_call_with_no_raw_output_confirms_nothing() {
        let mut state = MediaState::default();
        state.observe(&air_start()).unwrap();
        let refused = state.observe(&air_complete());
        assert!(
            matches!(&refused, Err(HarnessError::Refused { reason })
                if reason == "image completion is unconfirmed by the harness result"),
            "{refused:?}"
        );
        assert!(state.images().is_empty());
    }
    #[test]
    fn an_id_holding_a_control_character_never_names_an_image() {
        // The first is a folder image's own local key (`crate::session_folder`).
        for id in ["\u{0}session-folder-image-0", "im\u{1b}-1", "im-1\n"] {
            let mut forged = complete();
            forged["toolCallId"] = json!(id);
            let mut state = MediaState::default();
            assert_eq!(state.starting(&forged), None, "{id:?}");
            assert!(state.observe(&forged).unwrap().is_none(), "{id:?}");
            assert!(state.tracked.is_empty(), "{id:?}");
            assert!(state.images.is_empty(), "{id:?}");
            assert_eq!(state.encoded, 0, "{id:?}");
            assert!(state.check_stop("end_turn").is_ok(), "{id:?}");
        }
    }
    #[test]
    fn bounded_path_only_reports_stay_unverified_and_have_no_fabricated_bytes() {
        let mut value = complete();
        value["rawOutput"]["result"] = json!("");
        value["content"] = json!([]);
        let image = MediaState::default().observe(&value).unwrap().unwrap();
        assert!(image.data.is_none());
        assert!(image.sha256.is_none());
        assert!(image.mime_type.is_none());
        value["rawOutput"]["savedPath"] = json!("x".repeat(MAX_PATH + 1));
        assert!(MediaState::default().observe(&value).is_err());
        let mut large = complete();
        large["rawOutput"]["result"] = json!("A".repeat(MAX_BASE64_TOTAL + 1));
        assert!(MediaState::default().observe(&large).is_err());
    }
    /// Spec 02 §Harness images · the client counts no images: a fifth, and more, are received
    /// and delivered as the first four were, beside path-only reports, so the verb's one law
    /// judges them (`NIKA-AGENT-007` for a delivery of a fifth image to a save, and every image
    /// the task's without `save:`). The tracked-operation bound still caps a turn's image calls.
    #[test]
    fn the_client_delivers_every_received_image_for_the_verb_to_count() {
        let call = |id: &str, bytes: bool| {
            let mut value = complete();
            value["toolCallId"] = json!(id);
            if !bytes {
                value["rawOutput"]["result"] = json!("");
                value["content"] = json!([]);
            }
            value
        };
        let mut state = MediaState::default();
        for n in 0..4 {
            let image = state
                .observe(&call(&format!("im-path-{n}"), false))
                .unwrap()
                .unwrap();
            assert!(image.data.is_none(), "a reported path carries no bytes");
        }
        for n in 0..MAX_TRACKED - 4 {
            let image = state.observe(&call(&format!("im-{n}"), true)).unwrap();
            assert!(
                image.is_some_and(|i| i.data.is_some()),
                "received image {n} is delivered, the fifth and later included"
            );
        }
        let received = state.images().iter().filter(|i| i.data.is_some()).count();
        assert_eq!(received, MAX_TRACKED - 4);
        let refused = state.observe(&call("im-past-the-bound", true)).unwrap_err();
        assert!(
            refused.to_string().contains("too many image operations"),
            "{refused}"
        );
    }

    #[test]
    fn base64_budget_is_inclusive_aggregate_and_never_decodes_invalid_data() {
        let mut bytes = vec![0; MAX_BASE64_TOTAL / 4 * 3];
        let header = STANDARD.decode(PNG).unwrap();
        bytes[..header.len()].copy_from_slice(&header);
        let data = STANDARD.encode(&bytes);
        assert_eq!(data.len(), MAX_BASE64_TOTAL);
        let mut limit = complete();
        limit["rawOutput"]["result"] = json!(data);
        limit["content"][0]["content"]["data"] = limit["rawOutput"]["result"].clone();
        let mut state = MediaState::default();
        let image = state.observe(&limit).unwrap().unwrap();
        assert_eq!(image.received_bytes, Some(bytes.len() as u64));
        assert!(
            image.observation().to_string().len() < 1024,
            "receipt never inlines bytes"
        );
        let mut extra = complete();
        extra["toolCallId"] = json!("im-2");
        assert!(
            state
                .observe(&extra)
                .unwrap_err()
                .to_string()
                .contains("8 MiB")
        );
        // The bound is judged before any decoding: a block one byte past what the turn has left is
        // refused for its size, never decoded. Its bytes are not base64 at all, so had it been
        // decoded first the refusal would name base64 instead.
        let mut turn = MediaState::default();
        turn.observe(&complete()).unwrap().unwrap();
        let held = turn.encoded;
        let over = "%".repeat(MAX_BASE64_TOTAL - held + 1);
        let mut crossing = complete();
        crossing["toolCallId"] = json!("im-2");
        crossing["rawOutput"]["result"] = json!(over);
        crossing["content"][0]["content"]["data"] = json!(over);
        let refused = turn.observe(&crossing).unwrap_err().to_string();
        assert!(refused.contains("8 MiB"), "{refused}");
        assert!(!refused.contains("base64 receipt bound") && !refused.contains("not valid base64"));
        assert_eq!(
            turn.encoded, held,
            "the refused block adds nothing to what the turn holds"
        );
        assert_eq!(turn.images.len(), 1);
        let mut bad = complete();
        bad["rawOutput"]["result"] = json!("%%%%");
        bad["content"][0]["content"]["data"] = json!("%%%%");
        assert!(
            MediaState::default()
                .observe(&bad)
                .unwrap_err()
                .to_string()
                .contains("base64")
        );
    }
}
