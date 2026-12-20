// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Frame DTOs — a captured image and the pixel geometry it is read in.
//!
//! `ai::vision::VisionModel` reads a [`Frame`] and answers in [`Rect`]
//! coordinates, so both stay here. The screen-capture trait that once
//! produced frames, its error enum and its effect crate were removed
//! (ADR-161) because nothing implemented or called them; a future need adds
//! them back additively, and their codes NIKA-1000..1099 stay reserved.
//!
//! `bytes::Bytes` zero-copy RGBA8 frame payloads · `serde` derives on every
//! DTO so a frame crosses a process boundary without re-encoding.

use bytes::Bytes;
use serde::{Deserialize, Serialize};

/// Stable display identifier — opaque integer assigned by the host OS.
///
/// Hash + Eq + Ord enable use as a key in maps + sorted iteration.
/// `#[non_exhaustive]` on the tuple-struct keeps the field private to
/// the constructor + accessor while preserving forward-compat on the
/// inner-type ratchet (per Invariant #19 + Gate 12).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[non_exhaustive]
pub struct DisplayId(pub u32);

impl DisplayId {
    /// Construct a display identifier from an OS-assigned integer.
    ///
    /// Per Invariant #19 · every `#[non_exhaustive]` struct ships a `new()`
    /// constructor so downstream code can mint ids from OS display handles —
    /// `#[non_exhaustive]` otherwise forbids external tuple-struct construction
    /// even though the inner field is `pub`-readable.
    #[must_use]
    pub const fn new(id: u32) -> Self {
        Self(id)
    }
}

/// Rectangular region in physical-pixel coordinates.
///
/// Origin top-left (cohérent macOS Quartz + Windows GDI · NOT OpenGL
/// bottom-left). Names a region of a [`Frame`]: a text region's box, or a
/// vision model's bounding box once converted to whole pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Rect {
    /// X offset from display origin (top-left).
    pub x: i32,
    /// Y offset from display origin (top-left).
    pub y: i32,
    /// Width in physical pixels.
    pub width: u32,
    /// Height in physical pixels.
    pub height: u32,
}

impl Rect {
    /// Construct a new rectangle.
    #[must_use]
    pub fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

/// Captured frame — zero-copy RGBA8 payload + frame metadata.
///
/// `pixels: bytes::Bytes` is the canonical zero-copy carrier per
/// BLUEPRINT §5 · arc-shared + cheap clone + serde via the workspace
/// `bytes = { features = ["serde"] }` feature flip (sprint plan §7
/// Risks). Frame DTO ships across IPC + projection + cockpit without
/// re-encoding.
///
/// `PartialEq` only (no `Eq`) because `scale_factor: f32` lacks total
/// equality. Frame comparison in tests + integration uses structural
/// `==` which is sufficient for the projection-layer diff semantics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Frame {
    /// Frame width in physical pixels.
    pub width: u32,
    /// Frame height in physical pixels.
    pub height: u32,
    /// DPI scale factor of the source display at capture.
    pub scale_factor: f32,
    /// Zero-copy RGBA8 pixel buffer · `width * height * 4` bytes.
    pub pixels: Bytes,
    /// Source display identifier.
    pub display_id: DisplayId,
    /// Monotonic capture timestamp (nanoseconds since UNIX epoch).
    ///
    /// Nanoseconds are the kernel's timestamp canon (EC-4 ratchet
    /// 2026-05-14). Sub-ms precision matches the Rust
    /// `std::time::Instant::as_nanos` idiom and avoids ms-vs-ns conversion
    /// drift at the IPC boundary.
    pub captured_at_ns: u64,
}

impl Frame {
    /// Construct a new frame.
    ///
    /// Per Invariant #19 · ergonomic constructor for `#[non_exhaustive]`.
    /// Callers SHOULD pre-size `pixels` to `width * height * 4` · this
    /// constructor does NOT validate the invariant at runtime (zero-cost
    /// L0.5 discipline · validation belongs in L1 impls).
    #[must_use]
    pub fn new(
        width: u32,
        height: u32,
        scale_factor: f32,
        pixels: Bytes,
        display_id: DisplayId,
        captured_at_ns: u64,
    ) -> Self {
        Self {
            width,
            height,
            scale_factor,
            pixels,
            display_id,
            captured_at_ns,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frame DTO round-trips through serde JSON · proves the `bytes`
    /// workspace flip (sprint plan §7 Risks) is wired correctly.
    #[test]
    fn frame_dto_serialize_roundtrip() {
        let frame = Frame::new(
            1920,
            1080,
            1.0,
            Bytes::from_static(&[0u8; 16]),
            DisplayId(0),
            1000,
        );
        let json = serde_json::to_string(&frame).expect("serialize frame");
        let back: Frame = serde_json::from_str(&json).expect("deserialize frame");
        assert_eq!(back, frame);
    }

    /// `DisplayId` is `Hash` + `Eq` · usable as map key.
    ///
    /// Uses `BTreeMap` instead of `HashMap` per workspace `clippy.toml`
    /// `disallowed-types` (`HashMap` → `rustc_hash::FxHashMap` for prod
    /// · `BTreeMap` is fine for tests · zero new dep).
    #[test]
    fn display_id_hash_eq() {
        use std::collections::BTreeMap;
        let mut m: BTreeMap<DisplayId, &'static str> = BTreeMap::new();
        m.insert(DisplayId(0), "primary");
        m.insert(DisplayId(1), "secondary");
        assert_eq!(m.get(&DisplayId(0)), Some(&"primary"));
        assert_eq!(m.get(&DisplayId(1)), Some(&"secondary"));
        assert_eq!(DisplayId(0), DisplayId(0));
        assert_ne!(DisplayId(0), DisplayId(1));
    }

    /// `DisplayId::new` constructs (Invariant #19 · const constructor · lets
    /// external L1 impls mint ids past the `#[non_exhaustive]` ratchet).
    #[test]
    fn display_id_new_constructs() {
        const ID: DisplayId = DisplayId::new(42);
        assert_eq!(ID.0, 42);
        assert_eq!(DisplayId::new(0), DisplayId(0));
    }

    /// Rect constructor round-trips fields.
    #[test]
    fn rect_new_fields() {
        let r = Rect::new(10, 20, 800, 600);
        assert_eq!(r.x, 10);
        assert_eq!(r.y, 20);
        assert_eq!(r.width, 800);
        assert_eq!(r.height, 600);
    }

    /// All public DTOs are Send + Sync (cohérent CANCEL SAFETY · types
    /// cross task boundaries in async impls).
    #[test]
    fn dtos_are_send_sync() {
        fn _assert<T: Send + Sync>() {}
        _assert::<DisplayId>();
        _assert::<Rect>();
        _assert::<Frame>();
    }

    /// EC-4 ratchet · Frame uses `captured_at_ns` (nanoseconds since UNIX
    /// epoch) as the canonical timestamp field name · zero shim · zero
    /// `captured_at_ms` alias.
    #[test]
    fn frame_uses_captured_at_ns_canonical_field_name() {
        let frame = Frame::new(
            1920,
            1080,
            1.0,
            Bytes::from_static(&[0u8; 16]),
            DisplayId(0),
            1_700_000_000_000_000_000_u64, // ns since UNIX epoch
        );
        assert_eq!(frame.captured_at_ns, 1_700_000_000_000_000_000_u64);
    }
}
