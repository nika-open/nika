// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The one reading of `content_encoding:` and the algorithm each labelled
//! output form defines (builtins-v0.1.md §nika:hash).

use serde_json::json;

use super::{HashAlgorithm, HashContentEncoding, HashEncoding, base64_decode};

#[test]
fn base64_content_decodes_to_the_bytes_it_carries() {
    let decoded = HashContentEncoding::Base64.decode(&json!("YWJj"));
    assert_eq!(decoded, Ok(b"abc".to_vec()));
    assert_eq!(
        HashContentEncoding::Base64.decode(&json!("")),
        Ok(Vec::new())
    );
    assert_eq!(
        HashContentEncoding::Base64.decode(&json!("AP8=")),
        Ok(vec![0x00, 0xff])
    );
}

const NOT_A_BINARY_READ: &str = "an object under `content_encoding: base64` must be exactly the \
                                 `{bytes_base64, len}` value of a binary read";

#[test]
fn a_binary_read_value_decodes_when_its_len_is_its_byte_count() {
    let read = json!({"bytes_base64": "YWJj", "len": 3});
    assert_eq!(
        HashContentEncoding::Base64.decode(&read),
        Ok(b"abc".to_vec())
    );
    for (value, said) in [
        (
            json!({"bytes_base64": "YWJj", "len": 4}),
            "`len: 4` is not the 3 byte(s) `bytes_base64` decodes to",
        ),
        (
            json!({"bytes_base64": "YWJj", "len": 3.0}),
            NOT_A_BINARY_READ,
        ),
        (
            json!({"bytes_base64": "YWJj", "len": -3}),
            NOT_A_BINARY_READ,
        ),
        (json!({"bytes_base64": "YWJj"}), NOT_A_BINARY_READ),
        (
            json!({"bytes_base64": "YWJj", "len": 3, "mime": "x"}),
            NOT_A_BINARY_READ,
        ),
        (json!({"data": "YWJj", "len": 3}), NOT_A_BINARY_READ),
        (json!({"bytes_base64": 7, "len": 3}), NOT_A_BINARY_READ),
        (
            json!({"bytes_base64": "YWJ", "len": 2}),
            "base64 length must be a multiple of 4",
        ),
    ] {
        assert_eq!(
            HashContentEncoding::Base64.decode(&value),
            Err(said.to_owned()),
            "{value}"
        );
    }
}

#[test]
fn base64_refuses_what_is_not_standard_padded_base64_by_the_rule_it_breaks() {
    for (text, said) in [
        ("YWJ", "base64 length must be a multiple of 4"),
        ("YQ", "base64 length must be a multiple of 4"),
        ("YW=j", "malformed base64 padding"),
        ("Y===", "malformed base64 padding"),
        ("=YWJ", "malformed base64 padding"),
        // Same length as a valid quad: refused for the byte, not the length.
        ("YW j", "invalid base64 byte 0x20"),
        ("YWJ\n", "invalid base64 byte 0x0a"),
        ("YW-j", "invalid base64 byte 0x2d"),
        ("YW_j", "invalid base64 byte 0x5f"),
    ] {
        assert_eq!(
            HashContentEncoding::Base64.decode(&json!(text)),
            Err(said.to_owned()),
            "{text:?}"
        );
    }
}

#[test]
fn hex_content_decodes_either_case_and_refuses_the_rest_by_the_rule_it_breaks() {
    assert_eq!(
        HashContentEncoding::Hex.decode(&json!("616263")),
        Ok(b"abc".to_vec())
    );
    assert_eq!(
        HashContentEncoding::Hex.decode(&json!("00fFAa")),
        Ok(vec![0x00, 0xff, 0xaa])
    );
    assert_eq!(HashContentEncoding::Hex.decode(&json!("")), Ok(Vec::new()));
    for (text, said) in [
        ("61626", "hex content must have an even number of digits"),
        // Even lengths: refused for the digit, not the length.
        ("0x6162", "invalid hex byte 0x78"),
        ("6 16", "invalid hex byte 0x20"),
        ("6g", "invalid hex byte 0x67"),
        ("61-6", "invalid hex byte 0x2d"),
    ] {
        assert_eq!(
            HashContentEncoding::Hex.decode(&json!(text)),
            Err(said.to_owned()),
            "{text:?}"
        );
    }
}

#[test]
fn content_of_another_json_type_never_decodes() {
    let base64 = "`content:` under `content_encoding: base64` must be a base64 string or the \
                  `{bytes_base64, len}` value of a binary read";
    let hex = "`content:` under `content_encoding: hex` must be a string of hex digits";
    for value in [json!(3), json!(true), json!(null), json!(["YWJj"])] {
        assert_eq!(
            HashContentEncoding::Base64.decode(&value),
            Err(base64.to_owned()),
            "{value}"
        );
        assert_eq!(
            HashContentEncoding::Hex.decode(&value),
            Err(hex.to_owned()),
            "{value}"
        );
    }
    // An object is a binary read under base64 only.
    assert_eq!(
        HashContentEncoding::Hex.decode(&json!({"bytes_base64": "YWJj", "len": 3})),
        Err(hex.to_owned())
    );
}

#[test]
fn each_labelled_form_defines_exactly_its_standard_algorithms() {
    use HashAlgorithm::{Blake3, Sha256, Sha384, Sha512};
    for algo in HashAlgorithm::ALL {
        assert!(HashEncoding::Hex.defines(algo), "{algo:?}");
        assert!(HashEncoding::Base64.defines(algo), "{algo:?}");
    }
    let sri: Vec<_> = HashAlgorithm::ALL
        .into_iter()
        .filter(|algo| HashEncoding::Sri.defines(*algo))
        .collect();
    assert_eq!(sri, [Sha256, Sha384, Sha512]);
    let oci: Vec<_> = HashAlgorithm::ALL
        .into_iter()
        .filter(|algo| HashEncoding::Oci.defines(*algo))
        .collect();
    assert_eq!(oci, [Blake3, Sha256, Sha512]);
}

#[test]
fn every_choice_round_trips_through_its_spelling() {
    for algo in HashAlgorithm::ALL {
        assert_eq!(HashAlgorithm::parse(algo.as_str()), Some(algo));
    }
    for encoding in HashEncoding::ALL {
        assert_eq!(HashEncoding::parse(encoding.as_str()), Some(encoding));
    }
    for scheme in HashContentEncoding::ALL {
        assert_eq!(HashContentEncoding::parse(scheme.as_str()), Some(scheme));
    }
    assert_eq!(HashContentEncoding::parse("utf8"), None);
    assert_eq!(HashContentEncoding::parse("Base64"), None);
}

#[test]
fn the_shared_decoder_still_mirrors_a_padded_encoding() {
    assert_eq!(base64_decode("Zm9vYmFy"), Ok(b"foobar".to_vec()));
    assert_eq!(base64_decode("Zm9vYg=="), Ok(b"foob".to_vec()));
    assert_eq!(base64_decode("Zm9vYmE="), Ok(b"fooba".to_vec()));
}
