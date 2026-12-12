// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The closed argument choices for `nika:hash` (stdlib §Data), and the one
//! reading of the bytes a `content:` carries under `content_encoding:`.
//! Shared by literal judgment, runtime parsing and model-facing schemas, so
//! `nika check` and the run can never disagree on what decodes.

/// A content digest algorithm supported by `nika:hash`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum HashAlgorithm {
    /// BLAKE3, the default content digest.
    #[default]
    Blake3,
    /// SHA-256.
    Sha256,
    /// SHA-384.
    Sha384,
    /// SHA-512.
    Sha512,
}

impl HashAlgorithm {
    /// Every supported algorithm, in schema order.
    pub const ALL: [Self; 4] = [Self::Blake3, Self::Sha256, Self::Sha384, Self::Sha512];

    /// The exact, case-sensitive argument spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Blake3 => "blake3",
            Self::Sha256 => "sha256",
            Self::Sha384 => "sha384",
            Self::Sha512 => "sha512",
        }
    }

    /// Parse an explicit choice; omission is handled by the caller.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|choice| choice.as_str() == value)
    }
}

/// The digest output encoding supported by `nika:hash`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum HashEncoding {
    /// Lowercase hexadecimal, the default encoding.
    #[default]
    Hex,
    /// Standard padded base64.
    Base64,
    /// W3C Subresource Integrity, `<algo>-<standard padded base64>`.
    Sri,
    /// OCI image-spec digest, `<algo>:<lowercase hexadecimal>`.
    Oci,
}

impl HashEncoding {
    /// Every supported encoding, in schema order.
    pub const ALL: [Self; 4] = [Self::Hex, Self::Base64, Self::Sri, Self::Oci];

    /// The exact, case-sensitive argument spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hex => "hex",
            Self::Base64 => "base64",
            Self::Sri => "sri",
            Self::Oci => "oci",
        }
    }

    /// Parse an explicit choice; omission is handled by the caller.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|choice| choice.as_str() == value)
    }

    /// Whether this output form can carry a digest made with `algo`. A bare
    /// digest carries any; a form that names the algorithm carries only the
    /// ones its standard defines: SRI has `sha256`, `sha384` and `sha512`,
    /// OCI registers `sha256`, `sha512` and `blake3` (256-bit output).
    #[must_use]
    pub const fn defines(self, algo: HashAlgorithm) -> bool {
        match self {
            Self::Hex | Self::Base64 => true,
            Self::Sri => matches!(
                algo,
                HashAlgorithm::Sha256 | HashAlgorithm::Sha384 | HashAlgorithm::Sha512
            ),
            Self::Oci => matches!(
                algo,
                HashAlgorithm::Sha256 | HashAlgorithm::Sha512 | HashAlgorithm::Blake3
            ),
        }
    }
}

/// How `content:` carries the bytes to digest when it carries bytes, not
/// text. Absent, `nika:hash` digests a string's UTF-8 and any other value's
/// compact JSON, as it always has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum HashContentEncoding {
    /// Standard padded base64 (RFC 4648 §4), or the `{bytes_base64, len}`
    /// value a binary read returns.
    Base64,
    /// An even run of hexadecimal digits, either case, no prefix.
    Hex,
}

impl HashContentEncoding {
    /// Every supported content encoding, in schema order.
    pub const ALL: [Self; 2] = [Self::Base64, Self::Hex];

    /// The exact, case-sensitive argument spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Base64 => "base64",
            Self::Hex => "hex",
        }
    }

    /// Parse an explicit choice; omission is handled by the caller.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|choice| choice.as_str() == value)
    }

    /// The bytes `content` carries under this encoding. The error names what
    /// did not decode; it never echoes the content, which may be large or
    /// private.
    ///
    /// # Errors
    ///
    /// A value of another JSON type, a string that does not decode, an
    /// object that is not exactly a binary read's `{bytes_base64, len}`, or
    /// a `len` that is not the decoded byte count.
    pub fn decode(self, content: &serde_json::Value) -> Result<Vec<u8>, String> {
        match (self, content) {
            (Self::Base64, serde_json::Value::String(text)) => base64_decode(text),
            (Self::Base64, serde_json::Value::Object(map)) => binary_read_bytes(map),
            (Self::Hex, serde_json::Value::String(text)) => hex_decode(text),
            (Self::Base64, _) => Err("`content:` under `content_encoding: base64` must be a \
                 base64 string or the `{bytes_base64, len}` value of a binary read"
                .to_owned()),
            (Self::Hex, _) => Err(
                "`content:` under `content_encoding: hex` must be a string of hex digits"
                    .to_owned(),
            ),
        }
    }
}

/// A binary read's value: exactly `bytes_base64` and `len`, the length
/// equal to the decoded bytes, so a value that is not what a read returned
/// is never digested as if it were.
fn binary_read_bytes(map: &serde_json::Map<String, serde_json::Value>) -> Result<Vec<u8>, String> {
    let shape = "an object under `content_encoding: base64` must be exactly the \
                 `{bytes_base64, len}` value of a binary read";
    if map.len() != 2 {
        return Err(shape.to_owned());
    }
    let (Some(serde_json::Value::String(text)), Some(len)) = (
        map.get("bytes_base64"),
        map.get("len").and_then(serde_json::Value::as_u64),
    ) else {
        return Err(shape.to_owned());
    };
    let bytes = base64_decode(text)?;
    if u64::try_from(bytes.len()).ok() != Some(len) {
        return Err(format!(
            "`len: {len}` is not the {} byte(s) `bytes_base64` decodes to",
            bytes.len()
        ));
    }
    Ok(bytes)
}

/// Standard base64 decode (RFC 4648 §4) — strict: the canonical alphabet,
/// `=` padding only at the end, no whitespace, a length that is a multiple
/// of 4. The empty string is zero bytes. Shared with `nika:write`, whose
/// input is a binary read's own encoding, and with `nika:hash`.
///
/// # Errors
///
/// A byte outside the alphabet, a length that is not a multiple of 4, or
/// padding anywhere but the last one or two bytes.
pub fn base64_decode(text: &str) -> Result<Vec<u8>, String> {
    fn val(c: u8) -> Result<u32, String> {
        match c {
            b'A'..=b'Z' => Ok(u32::from(c - b'A')),
            b'a'..=b'z' => Ok(u32::from(c - b'a') + 26),
            b'0'..=b'9' => Ok(u32::from(c - b'0') + 52),
            b'+' => Ok(62),
            b'/' => Ok(63),
            other => Err(format!("invalid base64 byte 0x{other:02x}")),
        }
    }
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return Err("base64 length must be a multiple of 4".to_owned());
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for (i, quad) in bytes.chunks_exact(4).enumerate() {
        let last = (i + 1) * 4 == bytes.len();
        // 4-byte window — a bytecount dep for this is the lint's blind
        // spot, not ours.
        #[allow(clippy::naive_bytecount)]
        let pads = quad.iter().filter(|&&c| c == b'=').count();
        // `=` is legal only as the final 1-2 bytes of the final quad.
        let pads_ok = match pads {
            0 => true,
            1 => last && quad[3] == b'=',
            2 => last && quad[2] == b'=' && quad[3] == b'=',
            _ => false,
        };
        if !pads_ok {
            return Err("malformed base64 padding".to_owned());
        }
        // MUTATION (equivalent): `|` vs `^` — the four 6-bit values land
        // on DISJOINT bit ranges (<<18, <<12, <<6, <<0), so OR and XOR
        // pack identically (the encoder's documented mirror class).
        let n = (val(quad[0])? << 18)
            | (val(quad[1])? << 12)
            | (if pads >= 2 { 0 } else { val(quad[2])? << 6 })
            | (if pads >= 1 { 0 } else { val(quad[3])? });
        #[allow(clippy::cast_possible_truncation)] // each shift isolates one byte
        {
            out.push((n >> 16) as u8);
            if pads < 2 {
                out.push((n >> 8) as u8);
            }
            if pads < 1 {
                out.push(n as u8);
            }
        }
    }
    Ok(out)
}

/// Hexadecimal decode: an even number of digits, either case, no `0x`
/// prefix and no separator. The empty string is zero bytes.
fn hex_decode(text: &str) -> Result<Vec<u8>, String> {
    fn nibble(c: u8) -> Result<u8, String> {
        match c {
            b'0'..=b'9' => Ok(c - b'0'),
            b'a'..=b'f' => Ok(c - b'a' + 10),
            b'A'..=b'F' => Ok(c - b'A' + 10),
            other => Err(format!("invalid hex byte 0x{other:02x}")),
        }
    }
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return Err("hex content must have an even number of digits".to_owned());
    }
    bytes
        .chunks_exact(2)
        .map(|pair| Ok((nibble(pair[0])? << 4) | nibble(pair[1])?))
        .collect()
}

#[cfg(test)]
mod tests;
