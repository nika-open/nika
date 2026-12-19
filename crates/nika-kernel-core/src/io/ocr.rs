// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The text-region DTO — text read from a frame, with its box.
//!
//! `ai::vision::VisionResponse` carries [`TextRegion`]s, so the DTO stays
//! here. The OCR engine trait that once produced them, its error enum and
//! its effect crate were removed (ADR-161) because nothing implemented or
//! called them; a future need adds them back additively, and their codes
//! NIKA-1100..1199 stay reserved.
//!
//! `TextRegion::bbox` reuses the frame's [`Rect`], so text boxes and vision
//! boxes share one pixel geometry.

use crate::io::screen::Rect;
use serde::{Deserialize, Serialize};

/// Text region extracted from a frame.
///
/// `confidence` is a probability score in `[0.0, 1.0]` reported by the
/// underlying OCR engine · L1 impls SHOULD clamp out-of-range upstream
/// values before constructing this DTO. `language` follows BCP-47 (e.g.
/// "en" · "fr-FR" · "zh-Hans") when the engine can detect script ·
/// `None` when the engine is single-language or detection failed.
///
/// `PartialEq` only (no `Eq`) because `confidence: f32` lacks total
/// equality. Structural `==` is sufficient for the projection-layer
/// diff semantics + integration test assertions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct TextRegion {
    /// Recognized text content (UTF-8 · engine-decoded).
    pub text: String,
    /// Bounding box in physical-pixel coordinates relative to the
    /// source frame (top-left origin · cohérent `io::screen::Rect`).
    pub bbox: Rect,
    /// Engine confidence score in `[0.0, 1.0]`.
    pub confidence: f32,
    /// BCP-47 language tag · `None` when undetectable.
    pub language: Option<String>,
}

impl TextRegion {
    /// Construct a new text-region record.
    ///
    /// Per Invariant #19 · every `#[non_exhaustive]` struct ships a
    /// `new()` constructor so downstream code never field-literals.
    #[must_use]
    pub fn new(text: String, bbox: Rect, confidence: f32, language: Option<String>) -> Self {
        Self {
            text,
            bbox,
            confidence,
            language,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `TextRegion` DTO round-trips through serde JSON · proves the
    /// shared `Rect` reuse (M1.1 cross-PR dep) is wired correctly.
    #[test]
    fn text_region_serde_roundtrip() {
        let region = TextRegion::new(
            "hello".to_string(),
            Rect::new(10, 20, 100, 30),
            0.95,
            Some("en".to_string()),
        );
        let json = serde_json::to_string(&region).expect("serialize text region");
        let back: TextRegion = serde_json::from_str(&json).expect("deserialize text region");
        assert_eq!(back, region);
    }

    /// `TextRegion::language = None` path round-trips · proves the
    /// `Option<String>` branch is wired (engines without language
    /// detection produce `None`).
    #[test]
    fn text_region_confidence_default_optional_language() {
        let region = TextRegion::new("world".to_string(), Rect::new(0, 0, 1, 1), 0.0, None);
        assert_eq!(region.language, None);
        assert!((region.confidence - 0.0).abs() < f32::EPSILON);
        let json = serde_json::to_string(&region).expect("serialize none-language");
        let back: TextRegion = serde_json::from_str(&json).expect("deserialize none-language");
        assert_eq!(back, region);
    }

    /// `TextRegion` is Send + Sync · cohérent CANCEL SAFETY (DTO
    /// crosses task boundaries in async L1 impls).
    #[test]
    fn text_region_send_sync() {
        fn _assert<T: Send + Sync>() {}
        _assert::<TextRegion>();
    }

    /// `TextRegion::bbox` reuses canonical `io::screen::Rect` ·
    /// structural compatibility check (single canonical geometry type).
    #[test]
    fn text_region_bbox_shares_screen_rect() {
        let rect = Rect::new(5, 10, 200, 50);
        let region = TextRegion::new("shared".to_string(), rect, 0.8, None);
        assert_eq!(region.bbox.x, 5);
        assert_eq!(region.bbox.y, 10);
        assert_eq!(region.bbox.width, 200);
        assert_eq!(region.bbox.height, 50);
    }
}
