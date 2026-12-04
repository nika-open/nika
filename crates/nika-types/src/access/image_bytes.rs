// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! What an image's bytes say of themselves beyond their type and size (spec 02 §Harness
//! images): whether a PNG, JPEG or WebP is whole, for the client that takes a seat's images from
//! its session folder; and the type a `save:` path's extension names, for the verb that judges
//! an image's bytes against it. The type and size an image's bytes declare are read by `sniff`
//! (`nika_types::media`), never here.

use crate::media::ImageType;

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// The type the extension of a `save:` path's last component names, as the media type it is
/// recorded under, whatever its letter case: `.png` PNG, `.jpg` and `.jpeg` JPEG, `.gif` GIF,
/// `.webp` WebP. Any other extension, or none (a name that only starts with a dot has none),
/// names no type.
#[must_use]
pub fn saved_image_mime(path: &str) -> Option<&'static str> {
    let file = path.rfind('/').map_or(path, |cut| &path[cut + 1..]);
    let extension = &file[file.rfind('.').filter(|&dot| dot > 0)? + 1..];
    [
        ("png", ImageType::Png),
        ("jpg", ImageType::Jpeg),
        ("jpeg", ImageType::Jpeg),
        ("gif", ImageType::Gif),
        ("webp", ImageType::Webp),
    ]
    .into_iter()
    .find(|(named, _)| extension.eq_ignore_ascii_case(named))
    .map(|(_, image_type)| image_type.mime())
}

/// Whether `bytes` are a whole PNG (its signature, then its chunks from `IHDR` to `IEND`), JPEG
/// (from its start marker to its end marker, with a frame header) or WebP (its RIFF size field
/// plus 8 is its length). A GIF, or bytes of no image type, are never whole here: the session
/// folder's rule takes these three types only.
#[must_use]
pub fn image_is_complete(bytes: &[u8]) -> bool {
    match ImageType::sniff(bytes) {
        Some(ImageType::Png) => png_complete(bytes),
        Some(ImageType::Jpeg) => jpeg_complete(bytes),
        Some(ImageType::Webp) => le_u32(bytes, 4)
            .and_then(|size| usize::try_from(size).ok()?.checked_add(8))
            .is_some_and(|whole| whole == bytes.len()),
        _ => false,
    }
}

/// A PNG's chunks walked from its whole signature: the first is `IHDR`, and `IEND` ends within
/// the bytes.
fn png_complete(bytes: &[u8]) -> bool {
    if !bytes.starts_with(PNG_SIGNATURE) {
        return false;
    }
    let mut at = PNG_SIGNATURE.len();
    let mut first = true;
    loop {
        let Some(length) = be_u32(bytes, at).and_then(|len| usize::try_from(len).ok()) else {
            return false;
        };
        let Some(kind) = bytes.get(at + 4..at + 8) else {
            return false;
        };
        if first && kind != b"IHDR" {
            return false;
        }
        first = false;
        // Length, type, data and CRC.
        let Some(end) = length
            .checked_add(at + 12)
            .filter(|&end| end <= bytes.len())
        else {
            return false;
        };
        if kind == b"IEND" {
            return true;
        }
        at = end;
    }
}

/// Whether a JPEG's segments, walked from its start marker, hold a frame header and reach its
/// end marker: a scan's entropy-coded data is skipped to the next marker (stuffed `FF 00` and
/// restart markers inside it). A walk that runs out of bytes, or meets a byte where a marker
/// belongs, did not end.
fn jpeg_complete(bytes: &[u8]) -> bool {
    if !bytes.starts_with(&[0xFF, 0xD8]) {
        return false;
    }
    let (mut at, mut framed) = (2, false);
    loop {
        if bytes.get(at) != Some(&0xFF) {
            return false;
        }
        // Fill bytes may precede a marker.
        while bytes.get(at + 1) == Some(&0xFF) {
            at += 1;
        }
        let Some(&marker) = bytes.get(at + 1) else {
            return false;
        };
        at += 2;
        match marker {
            0xD9 => return framed,
            0x01 | 0xD0..=0xD7 => continue,
            0x00 | 0xD8 => return false,
            _ => {}
        }
        let Some(length) = be_u16(bytes, at).map(usize::from).filter(|&len| len >= 2) else {
            return false;
        };
        let Some(end) = Some(at + length).filter(|&end| end <= bytes.len()) else {
            return false;
        };
        // A frame header holds its length, sample precision, height, width and component count.
        if is_frame_header(marker) && length >= 8 {
            framed = true;
        }
        at = end;
        if marker == 0xDA {
            let Some(next) = scan_end(bytes, at) else {
                return false;
            };
            at = next;
        }
    }
}

/// Whether `marker` opens a frame header: `SOF0` to `SOF15`, but not `DHT`, `JPG` or `DAC`.
const fn is_frame_header(marker: u8) -> bool {
    matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC)
}

/// Where the marker that follows a scan's entropy-coded data starting at `at` begins.
fn scan_end(bytes: &[u8], mut at: usize) -> Option<usize> {
    loop {
        if *bytes.get(at)? != 0xFF {
            at += 1;
            continue;
        }
        match *bytes.get(at + 1)? {
            0x00 | 0xD0..=0xD7 => at += 2,
            0xFF => at += 1,
            _ => return Some(at),
        }
    }
}

fn be_u16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn be_u32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn le_u32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    /// A 2×3 PNG: signature, `IHDR`, one `IDAT`, `IEND` (CRCs zeroed: never read).
    fn png() -> Vec<u8> {
        let mut bytes = PNG_SIGNATURE.to_vec();
        let mut chunk = |kind: &[u8], data: &[u8]| {
            bytes.extend_from_slice(&u32::try_from(data.len()).unwrap().to_be_bytes());
            bytes.extend_from_slice(kind);
            bytes.extend_from_slice(data);
            bytes.extend_from_slice(&[0; 4]);
        };
        let mut header = 2_u32.to_be_bytes().to_vec();
        header.extend_from_slice(&3_u32.to_be_bytes());
        header.extend_from_slice(&[8, 2, 0, 0, 0]);
        chunk(b"IHDR", &header);
        chunk(b"IDAT", &[1, 2, 3]);
        chunk(b"IEND", &[]);
        bytes
    }

    /// A 5×7 baseline JPEG: start marker, an `APP0`, a frame header, a scan whose data holds a
    /// stuffed `FF 00` and a restart marker, and its end marker.
    fn jpeg_bytes() -> Vec<u8> {
        let mut bytes = [0xFF_u8, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x4A, 0x46].to_vec();
        bytes.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x00, 0x07, 0x00, 0x05]);
        bytes.extend_from_slice(&[0x01, 0x01, 0x11, 0x00]);
        bytes.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00]);
        bytes.extend_from_slice(&[0x12, 0xFF, 0x00, 0x34, 0xFF, 0xD0, 0x56]);
        bytes.extend_from_slice(&[0xFF, 0xD9]);
        bytes
    }

    /// A lossless 9×4 WebP whose RIFF size is its length minus 8.
    fn webp() -> Vec<u8> {
        let mut bytes = b"RIFF\0\0\0\0WEBPVP8L".to_vec();
        bytes.extend_from_slice(&5_u32.to_le_bytes());
        let bits: u32 = 8 | (3 << 14);
        bytes.push(0x2F);
        bytes.extend_from_slice(&bits.to_le_bytes());
        let size = u32::try_from(bytes.len() - 8).unwrap();
        bytes[4..8].copy_from_slice(&size.to_le_bytes());
        bytes
    }

    #[test]
    fn only_a_whole_png_jpeg_or_webp_is_complete() {
        assert!(image_is_complete(&png()));
        assert!(image_is_complete(&jpeg_bytes()));
        assert!(image_is_complete(&webp()));
        let png = png();
        assert!(
            !image_is_complete(&png[..png.len() - 12]),
            "no IEND: a PNG still being written"
        );
        let jpeg = jpeg_bytes();
        assert!(
            !image_is_complete(&jpeg[..jpeg.len() - 2]),
            "no end marker: a JPEG still being written"
        );
        let no_frame: Vec<u8> = [&jpeg[..8], &jpeg[21..]].concat();
        assert!(!image_is_complete(&no_frame), "no frame header");
        let mut grown = webp();
        grown.push(0);
        assert!(
            !image_is_complete(&grown),
            "RIFF size + 8 is not the length"
        );
        assert!(
            !image_is_complete(b"GIF89a\x02\0\x03\0;"),
            "a GIF is no folder image"
        );
        assert!(!image_is_complete(b""));
    }

    // The pieces of `jpeg_bytes`, to rebuild it with one change.
    const SOI_APP0: [u8; 8] = [0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x4A, 0x46];
    const SOF0: [u8; 13] = [
        0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x00, 0x07, 0x00, 0x05, 0x01, 0x01, 0x11, 0x00,
    ];
    const SOS: [u8; 10] = [0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00];
    const SCAN_DATA: [u8; 7] = [0x12, 0xFF, 0x00, 0x34, 0xFF, 0xD0, 0x56];
    const EOI: [u8; 2] = [0xFF, 0xD9];

    /// `jpeg_bytes` with `extra` before its frame header, `frame` as that
    /// header and `data` as its scan data.
    fn jpeg_with(extra: &[u8], frame: &[u8], data: &[u8]) -> Vec<u8> {
        [&SOI_APP0[..], extra, frame, &SOS, data, &EOI].concat()
    }

    /// A whole JPEG may hold a fill byte before a marker, a standalone marker
    /// between segments, an empty segment (length 2), a frame header of the
    /// smallest length (8), and a fill byte before a stuffed `FF 00` in its
    /// scan data.
    #[test]
    fn a_whole_jpeg_may_hold_fill_bytes_standalone_markers_and_empty_segments() {
        assert_eq!(jpeg_with(&[], &SOF0, &SCAN_DATA), jpeg_bytes());
        let short_frame: [u8; 10] = [0xFF, 0xC0, 0x00, 0x08, 0x08, 0x00, 0x07, 0x00, 0x05, 0x01];
        for (case, bytes) in [
            ("a fill byte", jpeg_with(&[0xFF], &SOF0, &SCAN_DATA)),
            (
                "a standalone marker",
                jpeg_with(&[0xFF, 0xD3], &SOF0, &SCAN_DATA),
            ),
            (
                "an empty segment",
                jpeg_with(&[0xFF, 0xE1, 0x00, 0x02], &SOF0, &SCAN_DATA),
            ),
            (
                "a frame header of length 8",
                jpeg_with(&[], &short_frame, &SCAN_DATA),
            ),
            (
                "a fill byte, then FF 00",
                jpeg_with(&[], &SOF0, &[0x12, 0xFF, 0xFF, 0x00, 0x34]),
            ),
        ] {
            assert!(image_is_complete(&bytes), "{case}");
        }
    }

    /// A start marker or a stuffed zero where a marker belongs ends the walk:
    /// the bytes are not one whole image, whatever follows them.
    #[test]
    fn a_start_marker_or_a_zero_where_a_marker_belongs_is_never_whole() {
        for misplaced in [[0xFF_u8, 0xD8, 0x00, 0x02], [0xFF, 0x00, 0x00, 0x02]] {
            let bytes = jpeg_with(&misplaced, &SOF0, &SCAN_DATA);
            assert!(!image_is_complete(&bytes), "{misplaced:02X?}");
        }
    }

    #[test]
    fn a_save_path_names_a_type_by_its_extension_in_any_case() {
        assert_eq!(saved_image_mime("./out/a.png"), Some("image/png"));
        assert_eq!(saved_image_mime("./out/a.JPG"), Some("image/jpeg"));
        assert_eq!(saved_image_mime("a.Jpeg"), Some("image/jpeg"));
        assert_eq!(saved_image_mime("a.gif"), Some("image/gif"));
        assert_eq!(saved_image_mime("~/a.WebP"), Some("image/webp"));
        assert_eq!(saved_image_mime("./out.d/banner"), None);
        assert_eq!(saved_image_mime("./out/.png"), None);
        assert_eq!(saved_image_mime("a.tiff"), None);
    }
}
