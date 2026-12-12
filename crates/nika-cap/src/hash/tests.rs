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

#[test]
fn a_binary_read_value_decodes_when_its_len_is_its_byte_count() {
    let read = json!({"bytes_base64": "YWJj", "len": 3});
    assert_eq!(
        HashContentEncoding::Base64.decode(&read),
        Ok(b"abc".to_vec())
    );
    for (value, why) in [
        (json!({"bytes_base64": "YWJj", "len": 4}), "len disagrees"),
        (
            json!({"bytes_base64": "YWJj", "len": 3.0}),
            "len is not an integer",
        ),
        (
            json!({"bytes_base64": "YWJj", "len": -3}),
            "len is negative",
        ),
        (json!({"bytes_base64": "YWJj"}), "len missing"),
        (
            json!({"bytes_base64": "YWJj", "len": 3, "mime": "x"}),
            "an extra member",
        ),
        (json!({"data": "YWJj", "len": 3}), "another member name"),
        (
            json!({"bytes_base64": 7, "len": 3}),
            "bytes_base64 is not a string",
        ),
        (
            json!({"bytes_base64": "YWJ", "len": 2}),
            "bytes_base64 does not decode",
        ),
    ] {
        assert!(
            HashContentEncoding::Base64.decode(&value).is_err(),
            "{why}: {value}"
        );
    }
}

#[test]
fn a_len_mismatch_names_both_counts() {
    assert_eq!(
        HashContentEncoding::Base64.decode(&json!({"bytes_base64": "YWJj", "len": 4})),
        Err("`len: 4` is not the 3 byte(s) `bytes_base64` decodes to".to_owned())
    );
}

#[test]
fn base64_refuses_what_is_not_standard_padded_base64() {
    for text in [
        "YWJ", "YW=j", "YWJj\n", "YWJj ", "YW-j", "YW_j", "YQ", "Y===", "=YWJ",
    ] {
        assert!(
            HashContentEncoding::Base64.decode(&json!(text)).is_err(),
            "{text:?}"
        );
    }
}

#[test]
fn hex_content_decodes_either_case_and_refuses_the_rest() {
    assert_eq!(
        HashContentEncoding::Hex.decode(&json!("616263")),
        Ok(b"abc".to_vec())
    );
    assert_eq!(
        HashContentEncoding::Hex.decode(&json!("00fFAa")),
        Ok(vec![0x00, 0xff, 0xaa])
    );
    assert_eq!(HashContentEncoding::Hex.decode(&json!("")), Ok(Vec::new()));
    for text in ["61626", "0x6162", "61 62", "6g", "61-62"] {
        assert!(
            HashContentEncoding::Hex.decode(&json!(text)).is_err(),
            "{text:?}"
        );
    }
}

#[test]
fn content_of_another_json_type_never_decodes() {
    for value in [json!(3), json!(true), json!(null), json!(["YWJj"])] {
        assert!(
            HashContentEncoding::Base64.decode(&value).is_err(),
            "{value}"
        );
        assert!(HashContentEncoding::Hex.decode(&value).is_err(), "{value}");
    }
    // An object is a binary read under base64 only.
    assert!(
        HashContentEncoding::Hex
            .decode(&json!({"bytes_base64": "YWJj", "len": 3}))
            .is_err()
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
