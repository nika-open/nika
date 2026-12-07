// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! Images by their bytes: the type an image's leading bytes declare, the size its header
//! gives, and the caps every image path shares (spec 02 §Vision inputs · §Reference images ·
//! §Harness images).
//!
//! The type is read from the bytes only, never from a file name's extension or a media type
//! a peer declared. The size is read from the header when the header is whole: a header the
//! bytes cut short gives no size, never a guessed one. Pure and allocation-free.

/// The bytes one image may hold: a `vision:` file read for an agent, or an image a seat
/// delivered.
pub const IMAGE_MAX_BYTES: u64 = 6 * 1024 * 1024;

/// The bytes all of an agent task's `vision:` files may hold together, counted per task and,
/// under `for_each`, per item.
pub const VISION_MAX_TOTAL_BYTES: u64 = 8 * 1024 * 1024;

/// The entries an agent task's `vision:` list may hold.
pub const VISION_MAX_ENTRIES: usize = 8;

/// The providers `nika:image_generate` takes, in the order its error texts list them. The owner
/// is the builtin's registry row in canon `builtins.yaml` (`model_providers`); this is its one
/// copy in the engine, read by the parser of `images.draw`, the static argument check and the
/// builtin's own parser.
pub const IMAGE_PROVIDERS: &[&str] = &["local", "openai", "gemini", "xai", "mock"];

/// The argument of a contained binary read (`nika:read` with `binary: true`): the most bytes
/// the read takes, past which it reports only that the file is over and its size. The engine's
/// own reads of reference images use it (`vision:` · the references of a `draw_image` call).
pub const CONTAINED_READ_ARG: &str = "contained_max_bytes";

/// The argument the engine alone gives `nika:image_generate` when it serves a seat's
/// `draw_image` call (spec 02 §Harness images, `draw:`): an object whose optional `references`
/// lists the reference images the engine already read, each as base64 text. With it the builtin
/// writes no file and no manifest, takes no `output_dir`, and returns each image's bytes as
/// base64 text in its value.
pub const ENGINE_DRAW_ARG: &str = "engine_draw";

/// An image type Nika reads from bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ImageType {
    /// PNG (the 8-byte signature `\x89PNG\r\n\x1a\n`).
    Png,
    /// JPEG (`FF D8 FF`).
    Jpeg,
    /// GIF (`GIF87a` or `GIF89a`).
    Gif,
    /// WebP (`RIFF` … `WEBP`).
    Webp,
}

impl ImageType {
    /// The type the leading bytes declare, if they open with one of the four whole
    /// signatures: a prefix of one names no type.
    #[must_use]
    pub fn sniff(bytes: &[u8]) -> Option<Self> {
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Some(Self::Png);
        }
        if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            return Some(Self::Jpeg);
        }
        if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
            return Some(Self::Gif);
        }
        if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP".as_slice()) {
            return Some(Self::Webp);
        }
        None
    }

    /// The media type this image type is sent and recorded under.
    #[must_use]
    pub const fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
            Self::Webp => "image/webp",
        }
    }
}

/// What an image's bytes say about it: its type, and its width and height when the header
/// is whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct ImageInfo {
    /// The type the leading bytes declare.
    pub image_type: ImageType,
    /// `(width, height)` in pixels, from the header; `None` when the bytes cut the header
    /// short or it names a zero side.
    pub dimensions: Option<(u32, u32)>,
}

/// The type and size of an image's bytes, or `None` when they open with no image signature.
#[must_use]
pub fn sniff(bytes: &[u8]) -> Option<ImageInfo> {
    let image_type = ImageType::sniff(bytes)?;
    let dimensions = match image_type {
        ImageType::Png => png_dimensions(bytes),
        ImageType::Jpeg => jpeg_dimensions(bytes),
        ImageType::Gif => gif_dimensions(bytes),
        ImageType::Webp => webp_dimensions(bytes),
    }
    .filter(|&(w, h)| w > 0 && h > 0);
    Some(ImageInfo {
        image_type,
        dimensions,
    })
}

/// `IHDR`, the first chunk: width then height, big-endian.
fn png_dimensions(b: &[u8]) -> Option<(u32, u32)> {
    if !b.starts_with(b"\x89PNG\r\n\x1a\n") || b.get(12..16) != Some(b"IHDR".as_slice()) {
        return None;
    }
    Some((be32(b, 16)?, be32(b, 20)?))
}

/// The first frame header (`SOF0`…`SOF15`, but `DHT` C4, `JPG` C8 and `DAC` CC): height then
/// width, big-endian, after the segment length and the sample precision. Segments are walked
/// from the start marker; fill bytes and the standalone markers (`TEM`, `RST0`…`RST7`) carry
/// no length. A scan or an end before any frame header gives no size.
fn jpeg_dimensions(b: &[u8]) -> Option<(u32, u32)> {
    let mut at = 2usize;
    loop {
        if *b.get(at)? != 0xFF {
            return None;
        }
        while *b.get(at)? == 0xFF {
            at = at.checked_add(1)?;
        }
        let marker = *b.get(at)?;
        at = at.checked_add(1)?;
        match marker {
            0x01 | 0xD0..=0xD8 => continue,
            0xD9 | 0xDA => return None,
            _ => {}
        }
        let length = usize::from(be16(b, at)?);
        if length < 2 {
            return None;
        }
        if matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
            let height = be16(b, at.checked_add(3)?)?;
            let width = be16(b, at.checked_add(5)?)?;
            return Some((u32::from(width), u32::from(height)));
        }
        at = at.checked_add(length)?;
    }
}

/// The logical screen: width then height, little-endian, after `GIF87a` / `GIF89a`.
fn gif_dimensions(b: &[u8]) -> Option<(u32, u32)> {
    Some((u32::from(le16(b, 6)?), u32::from(le16(b, 8)?)))
}

/// The first chunk after `RIFF` … `WEBP`: `VP8 ` (lossy: the start code `9D 01 2A`, then
/// 14-bit width and height), `VP8L` (lossless: `0x2F`, then width-1 and height-1 in 14 bits
/// each) or `VP8X` (extended: the canvas width-1 and height-1 in 24 bits each).
fn webp_dimensions(b: &[u8]) -> Option<(u32, u32)> {
    match b.get(12..16)? {
        b"VP8 " => {
            if b.get(23..26)? != [0x9D, 0x01, 0x2A] {
                return None;
            }
            let width = le16(b, 26)? & 0x3FFF;
            let height = le16(b, 28)? & 0x3FFF;
            Some((u32::from(width), u32::from(height)))
        }
        b"VP8L" => {
            if *b.get(20)? != 0x2F {
                return None;
            }
            let bits = u32::from_le_bytes(b.get(21..25)?.try_into().ok()?);
            Some(((bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1))
        }
        b"VP8X" => Some((le24(b, 24)? + 1, le24(b, 27)? + 1)),
        _ => None,
    }
}

fn be16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        b.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
}

fn le16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        b.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
}

fn le24(b: &[u8], at: usize) -> Option<u32> {
    let [x, y, z]: [u8; 3] = b.get(at..at.checked_add(3)?)?.try_into().ok()?;
    Some(u32::from_le_bytes([x, y, z, 0]))
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    let bytes: [u8; 4] = b.get(at..at.checked_add(4)?)?.try_into().ok()?;
    Some(u32::from_be_bytes(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The one engine copy of the provider set `nika:image_generate` takes, pinned to canon
    /// `builtins.yaml` `model_providers` as written at the engine's spec pin.
    #[test]
    fn the_image_providers_are_the_ones_canon_names() {
        assert_eq!(
            IMAGE_PROVIDERS,
            ["local", "openai", "gemini", "xai", "mock"]
        );
    }

    fn dims(bytes: &[u8]) -> Option<(u32, u32)> {
        sniff(bytes).and_then(|info| info.dimensions)
    }

    /// A PNG whose `IHDR` names `w` by `h`.
    fn png(w: u32, h: u32) -> alloc::vec::Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        b.extend_from_slice(&w.to_be_bytes());
        b.extend_from_slice(&h.to_be_bytes());
        b.extend_from_slice(&[8, 6, 0, 0, 0]);
        b
    }

    /// A baseline JPEG: SOI, an APP0 segment, then a SOF0 naming `w` by `h`.
    fn jpeg(sof: u8, w: u16, h: u16) -> alloc::vec::Vec<u8> {
        let mut b = alloc::vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10];
        b.extend_from_slice(b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
        b.extend_from_slice(&[0xFF, sof, 0x00, 0x11, 0x08]);
        b.extend_from_slice(&h.to_be_bytes());
        b.extend_from_slice(&w.to_be_bytes());
        b.extend_from_slice(&[0x03, 0x01, 0x22, 0x00, 0x02, 0x11, 0x01, 0x03, 0x11, 0x01]);
        b.extend_from_slice(&[0xFF, 0xD9]);
        b
    }

    fn riff(chunk: [u8; 4], payload: &[u8]) -> alloc::vec::Vec<u8> {
        let mut b = b"RIFF\0\0\0\0WEBP".to_vec();
        b.extend_from_slice(&chunk);
        b.extend_from_slice(&u32::try_from(payload.len()).unwrap_or(0).to_le_bytes());
        b.extend_from_slice(payload);
        b
    }

    #[test]
    fn the_four_signatures_name_their_types_and_media_types() {
        let cases: [(&[u8], ImageType, &str); 5] = [
            (b"\x89PNG\r\n\x1a\n", ImageType::Png, "image/png"),
            (&[0xFF, 0xD8, 0xFF], ImageType::Jpeg, "image/jpeg"),
            (b"GIF87a", ImageType::Gif, "image/gif"),
            (b"GIF89a", ImageType::Gif, "image/gif"),
            (b"RIFF\0\0\0\0WEBP", ImageType::Webp, "image/webp"),
        ];
        for (bytes, ty, mime) in cases {
            assert_eq!(ImageType::sniff(bytes), Some(ty), "{bytes:?}");
            assert_eq!(ty.mime(), mime);
        }
    }

    #[test]
    fn bytes_without_a_signature_are_no_image() {
        for bytes in [
            b"".as_slice(),
            b"API_KEY=not-an-image\n",
            b"\x89PN",
            b"\x89PNG",
            b"\x89PNG then any text",
            b"\x89PNG\r\n\x1a",
            &[0xFF, 0xD8],
            b"GIF",
            b"GIF8",
            b"GIF88a",
            b"GIF8 then any text",
            b"RIFF\0\0\0\0WAVE",
            b"RIFF\0\0\0\0WEB",
        ] {
            assert_eq!(sniff(bytes), None, "{bytes:?}");
        }
    }

    #[test]
    fn a_png_gives_its_ihdr_size() {
        assert_eq!(dims(&png(640, 480)), Some((640, 480)));
    }

    /// `IHDR` must be the first chunk: a PNG that opens on another chunk keeps
    /// its type and gives no size, whatever bytes sit where `IHDR`'s would.
    #[test]
    fn a_png_whose_first_chunk_is_not_ihdr_gives_no_size() {
        let mut b = png(640, 480);
        b[12..16].copy_from_slice(b"IDAT");
        assert_eq!(
            sniff(&b),
            Some(ImageInfo {
                image_type: ImageType::Png,
                dimensions: None,
            })
        );
    }

    #[test]
    fn a_jpeg_gives_the_size_of_its_frame_header() {
        assert_eq!(dims(&jpeg(0xC0, 800, 600)), Some((800, 600)));
        assert_eq!(dims(&jpeg(0xC2, 3, 2)), Some((3, 2)), "progressive");
    }

    #[test]
    fn a_jpeg_skips_fill_bytes_and_standalone_markers_before_its_frame() {
        let mut b = alloc::vec![0xFF, 0xD8, 0xFF, 0xFF, 0xFF, 0x01, 0xFF, 0xD0];
        b.extend_from_slice(&jpeg(0xC1, 17, 9)[2..]);
        assert_eq!(dims(&b), Some((17, 9)));
    }

    #[test]
    fn a_jpeg_ignores_the_markers_that_are_not_frame_headers() {
        // C4 (Huffman table), C8 (reserved) and CC (arithmetic table) are no frame.
        for not_sof in [0xC4, 0xC8, 0xCC] {
            let mut b = alloc::vec![0xFF, 0xD8, 0xFF, not_sof, 0x00, 0x07, 0x08, 0, 9, 0, 9];
            b.extend_from_slice(&jpeg(0xC0, 5, 4)[2..]);
            assert_eq!(dims(&b), Some((5, 4)), "{not_sof:#x}");
        }
    }

    #[test]
    fn a_gif_gives_its_logical_screen_size() {
        let mut b = b"GIF89a".to_vec();
        b.extend_from_slice(&300u16.to_le_bytes());
        b.extend_from_slice(&200u16.to_le_bytes());
        b.extend_from_slice(&[0xF7, 0, 0]);
        assert_eq!(dims(&b), Some((300, 200)));
    }

    #[test]
    fn a_webp_gives_its_size_in_each_of_its_three_forms() {
        // Lossy: the frame tag, the start code, then 14-bit width and height.
        let mut vp8 = alloc::vec![0x30, 0x01, 0x00, 0x9D, 0x01, 0x2A];
        vp8.extend_from_slice(&(1024u16 | 0x4000).to_le_bytes());
        vp8.extend_from_slice(&768u16.to_le_bytes());
        assert_eq!(
            dims(&riff(*b"VP8 ", &vp8)),
            Some((1024, 768)),
            "the scale bits drop"
        );
        // Lossless: 0x2F, then width-1 and height-1 in 14 bits each.
        let bits: u32 = (99 - 1) | ((49 - 1) << 14);
        let mut lossless = alloc::vec![0x2F];
        lossless.extend_from_slice(&bits.to_le_bytes());
        assert_eq!(dims(&riff(*b"VP8L", &lossless)), Some((99, 49)));
        // Extended: flags, then the canvas width-1 and height-1 in 24 bits each.
        let mut vp8x = alloc::vec![0x10, 0, 0, 0];
        vp8x.extend_from_slice(&(4000u32 - 1).to_le_bytes()[..3]);
        vp8x.extend_from_slice(&(3000u32 - 1).to_le_bytes()[..3]);
        assert_eq!(dims(&riff(*b"VP8X", &vp8x)), Some((4000, 3000)));
    }

    /// A header the bytes cut short keeps the type and gives no size, at every cut.
    #[test]
    fn a_truncated_header_keeps_its_type_and_gives_no_size() {
        let mut gif = b"GIF89a".to_vec();
        gif.extend_from_slice(&[1, 0, 1, 0]);
        let mut vp8x = alloc::vec![0x10, 0, 0, 0];
        vp8x.extend_from_slice(&[1, 0, 0, 1, 0, 0]);
        let whole: [(alloc::vec::Vec<u8>, ImageType); 4] = [
            (png(2, 2), ImageType::Png),
            (jpeg(0xC0, 2, 2), ImageType::Jpeg),
            (gif, ImageType::Gif),
            (riff(*b"VP8X", &vp8x), ImageType::Webp),
        ];
        for (bytes, ty) in whole {
            assert!(dims(&bytes).is_some(), "{ty:?} whole");
            let header_end = match ty {
                ImageType::Png => 24,
                ImageType::Jpeg => 2 + 18 + 9,
                ImageType::Gif => 10,
                ImageType::Webp => 30,
            };
            for cut in 0..header_end {
                let info = sniff(&bytes[..cut]);
                assert_eq!(info.and_then(|i| i.dimensions), None, "{ty:?} cut at {cut}");
                if let Some(info) = info {
                    assert_eq!(info.image_type, ty, "{ty:?} cut at {cut}");
                }
            }
        }
    }

    #[test]
    fn a_jpeg_whose_scan_starts_before_any_frame_gives_no_size() {
        let b = [0xFF, 0xD8, 0xFF, 0xDA, 0x00, 0x08, 1, 1, 0, 0, 0x3F, 0];
        assert_eq!(dims(&b), None);
        assert_eq!(sniff(&b).map(|i| i.image_type), Some(ImageType::Jpeg));
    }

    /// The walk stops at the first scan: a frame header that follows it is
    /// not read as this image's size.
    #[test]
    fn a_jpeg_stops_at_its_first_scan_even_when_a_frame_header_follows() {
        let mut b = alloc::vec![0xFF, 0xD8, 0xFF, 0xDA, 0x00, 0x08, 1, 1, 0, 0, 0x3F, 0];
        b.extend_from_slice(&jpeg(0xC0, 3, 2)[2..]);
        assert_eq!(
            sniff(&b),
            Some(ImageInfo {
                image_type: ImageType::Jpeg,
                dimensions: None,
            })
        );
    }

    /// A segment's length counts its own two bytes: length 2 is an empty
    /// segment the walk steps over, a length under 2 ends the walk.
    #[test]
    fn an_empty_jpeg_segment_is_skipped_and_a_shorter_length_gives_no_size() {
        let mut empty = alloc::vec![0xFF, 0xD8, 0xFF, 0xE1, 0x00, 0x02];
        empty.extend_from_slice(&jpeg(0xC0, 5, 4)[2..]);
        assert_eq!(dims(&empty), Some((5, 4)));
        let mut short = alloc::vec![0xFF, 0xD8, 0xFF, 0xE1, 0x00, 0x01];
        short.extend_from_slice(&jpeg(0xC0, 5, 4)[2..]);
        assert_eq!(dims(&short), None);
    }

    #[test]
    fn a_zero_side_is_no_size() {
        assert_eq!(dims(&png(0, 10)), None);
        assert_eq!(
            dims(&jpeg(0xC0, 10, 0)),
            None,
            "a height defined later (DNL)"
        );
    }

    #[test]
    fn the_caps_hold_their_values() {
        assert_eq!(IMAGE_MAX_BYTES, 6 * 1024 * 1024);
        assert_eq!(VISION_MAX_TOTAL_BYTES, 8 * 1024 * 1024);
        assert_eq!(VISION_MAX_ENTRIES, 8);
    }
}
